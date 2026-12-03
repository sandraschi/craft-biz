//! The HTTP host: `GET /health`, `GET /tools`, `POST /cmd`.
//!
//! The craft runs under a std mutex inside `spawn_blocking`, so crafts stay
//! synchronous and tokio never leaves this crate. A poisoned mutex (a craft
//! tool panicked) is recovered: the request that panicked gets 500, the next
//! one runs normally.

use crate::app::{parse_conflict, HostApp};
use crate::net::check_bind;
use crate::users::{Role, User, UserStore};
use crate::HostError;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use craft_biz::mcp::{normalize_tool_name, tool};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Largest request body accepted (same fence as the MCP stdio loop).
pub const MAX_BODY_BYTES: usize = craft_biz::mcp::MAX_LINE_BYTES;

pub struct HostConfig {
    pub bind: SocketAddr,
    /// Users and token hashes; a SQLite file of its own next to the craft DB.
    pub users_db: PathBuf,
    /// Backups and audit exports go below this directory.
    pub data_dir: PathBuf,
}

/// A running host. Dropping it stops the server too.
pub struct ServerHandle {
    pub local_addr: SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ServerHandle {
    /// Stop accepting, drop open connections (long-polls included) and join.
    pub fn shutdown(mut self) -> Result<(), HostError> {
        self.stop_inner()
    }

    fn stop_inner(&mut self) -> Result<(), HostError> {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        if let Some(t) = self.thread.take() {
            t.join()
                .map_err(|_| HostError::Io("host thread panicked".into()))?;
        }
        Ok(())
    }
}

impl Drop for ServerHandle {
    fn drop(&mut self) {
        let _ = self.stop_inner();
    }
}

pub(crate) struct Shared<A> {
    pub(crate) app: Mutex<A>,
    pub(crate) users: Mutex<UserStore>,
    pub(crate) app_name: String,
    pub(crate) app_version: String,
    pub(crate) app_tools: Vec<Value>,
    pub(crate) bind: SocketAddr,
    pub(crate) started: Instant,
    pub(crate) data_dir: PathBuf,
    pub(crate) notify: tokio::sync::Notify,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Create the first owner when the users store is empty. Returns the raw
/// token (shown once) or `None` when users already exist.
pub fn bootstrap_owner(users_db: &Path, name: &str) -> Result<Option<String>, HostError> {
    let mut store = UserStore::open(users_db)?;
    if !store.is_empty()? {
        return Ok(None);
    }
    let (_, token) = store.create(name, Role::Owner, false)?;
    Ok(Some(token))
}

/// Start serving `app`. Returns once the socket is listening.
pub fn serve<A: HostApp>(app: A, cfg: HostConfig) -> Result<ServerHandle, HostError> {
    check_bind(cfg.bind)?;
    std::fs::create_dir_all(&cfg.data_dir)?;
    let users = UserStore::open(&cfg.users_db)?;
    let listener = std::net::TcpListener::bind(cfg.bind)?;
    listener.set_nonblocking(true)?;
    let local_addr = listener.local_addr()?;
    let shared = Arc::new(Shared {
        app_name: app.name().to_string(),
        app_version: app.version().to_string(),
        app_tools: app.tools(),
        app: Mutex::new(app),
        users: Mutex::new(users),
        bind: local_addr,
        started: Instant::now(),
        data_dir: cfg.data_dir,
        notify: tokio::sync::Notify::new(),
    });
    let router = router(shared);
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("craft-host-worker")
        .enable_io()
        .enable_time()
        .build()?;
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("craft-host".into())
        .spawn(move || {
            rt.block_on(async move {
                let listener = match tokio::net::TcpListener::from_std(listener) {
                    Ok(l) => l,
                    Err(e) => {
                        eprintln!("[craft-host] listener: {e}");
                        return;
                    }
                };
                let server = tokio::spawn(async move {
                    if let Err(e) = axum::serve(listener, router).await {
                        eprintln!("[craft-host] server: {e}");
                    }
                });
                let _ = rx.await;
                server.abort();
            });
            // Drops every connection task, long-polls included.
            rt.shutdown_timeout(Duration::from_millis(200));
        })?;
    eprintln!("[craft-host] serving on http://{local_addr}");
    Ok(ServerHandle {
        local_addr,
        stop: Some(tx),
        thread: Some(thread),
    })
}

fn router<A: HostApp>(shared: Arc<Shared<A>>) -> Router {
    Router::new()
        .route("/health", get(health::<A>))
        .route("/tools", get(tools::<A>))
        .route("/cmd", post(cmd::<A>))
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(shared)
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| t.trim().to_string())
}

fn err(status: u16, msg: &str) -> (u16, Value) {
    (status, json!({ "ok": false, "error": msg }))
}

fn reply(status: u16, body: Value) -> Response {
    let code = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (code, Json(body)).into_response()
}

pub(crate) fn authenticate<A>(s: &Shared<A>, token: Option<&str>) -> Result<User, (u16, Value)> {
    let Some(token) = token else {
        return Err(err(401, "missing or unknown token"));
    };
    match lock(&s.users).authenticate(token) {
        Ok(Some(u)) => Ok(u),
        Ok(None) => Err(err(401, "missing or unknown token")),
        Err(e) => {
            eprintln!("[craft-host] users: {e}");
            Err(err(500, "internal error"))
        }
    }
}

async fn health<A: HostApp>(State(s): State<Arc<Shared<A>>>) -> Response {
    reply(
        200,
        json!({ "app": s.app_name, "version": s.app_version, "ok": true }),
    )
}

async fn tools<A: HostApp>(State(s): State<Arc<Shared<A>>>, headers: HeaderMap) -> Response {
    let token = bearer(&headers);
    let s2 = s.clone();
    let res = tokio::task::spawn_blocking(move || {
        authenticate(&s2, token.as_deref())?;
        let mut all = s2.app_tools.clone();
        all.extend(host_tools());
        Ok::<Value, (u16, Value)>(json!({ "tools": all }))
    })
    .await;
    match res {
        Ok(Ok(v)) => reply(200, v),
        Ok(Err((st, v))) => reply(st, v),
        Err(_) => reply(500, json!({ "ok": false, "error": "internal error" })),
    }
}

async fn cmd<A: HostApp>(
    State(s): State<Arc<Shared<A>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let started = Instant::now();
    let token = bearer(&headers);
    let s2 = s.clone();
    let res = tokio::task::spawn_blocking(move || handle_cmd(&s2, token.as_deref(), &body)).await;
    let (status, body, who, tool) = match res {
        Ok(x) => x,
        Err(_) => (
            500,
            json!({ "ok": false, "error": "internal error" }),
            "?".to_string(),
            "?".to_string(),
        ),
    };
    eprintln!(
        "[craft-host] POST /cmd {tool} user={who} status={status} {}ms",
        started.elapsed().as_millis()
    );
    reply(status, body)
}

/// Runs on a blocking thread. Returns (status, body, user name, tool name).
fn handle_cmd<A: HostApp>(
    s: &Shared<A>,
    token: Option<&str>,
    body: &[u8],
) -> (u16, Value, String, String) {
    let user = match authenticate(s, token) {
        Ok(u) => u,
        Err((st, v)) => return (st, v, "-".into(), "-".into()),
    };
    let who = user.name.clone();
    let (st, v, tool) = run_cmd(s, &user, body);
    (st, v, who, tool)
}

fn run_cmd<A: HostApp>(s: &Shared<A>, user: &User, body: &[u8]) -> (u16, Value, String) {
    let req: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(_) => {
            let (st, v) = err(400, "body must be JSON {\"tool\": str, \"args\": object}");
            return (st, v, "-".into());
        }
    };
    let Some(raw_tool) = req.get("tool").and_then(Value::as_str) else {
        let (st, v) = err(400, "body needs \"tool\"");
        return (st, v, "-".into());
    };
    let tool = normalize_tool_name(raw_tool);
    let args = req.get("args").cloned().unwrap_or_else(|| json!({}));
    if !args.is_object() {
        let (st, v) = err(400, "\"args\" must be an object");
        return (st, v, tool);
    }
    let (st, v) = if tool.starts_with("host_") {
        if !host_tools()
            .iter()
            .any(|t| t["name"].as_str() == Some(tool.as_str()))
        {
            err(404, &format!("unknown tool {tool}"))
        } else if user.role != Role::Owner {
            err(403, "only owners may use host tools")
        } else {
            match crate::admin::call(s, &tool, &args) {
                Ok(v) => (200, json!({ "ok": true, "result": v })),
                Err(e) => err(422, &e),
            }
        }
    } else if !s
        .app_tools
        .iter()
        .any(|t| t["name"].as_str() == Some(tool.as_str()))
    {
        err(404, &format!("unknown tool {tool}"))
    } else {
        call_app(s, user, &tool, &args)
    };
    (st, v, tool)
}

fn call_app<A: HostApp>(s: &Shared<A>, user: &User, tool: &str, args: &Value) -> (u16, Value) {
    let mut app = lock(&s.app);
    let read_only = app.is_read_only(tool);
    if user.role == Role::Viewer && !read_only {
        return err(403, "viewers may only read");
    }
    let result = app.call(&user.actor(), tool, args);
    drop(app);
    match result {
        Ok(v) => {
            if !read_only {
                s.notify.notify_waiters();
            }
            (200, json!({ "ok": true, "result": v }))
        }
        Err(e) => match parse_conflict(&e) {
            Some(c) => (
                409,
                json!({ "ok": false, "conflict": { "current": c.current, "changed_by": c.changed_by } }),
            ),
            None => err(422, &e),
        },
    }
}

/// Descriptors of the owner-only host tools.
pub fn host_tools() -> Vec<Value> {
    vec![
        tool(
            "host_status",
            "Host status: app, version, users, bind address, uptime.",
            json!({}),
            &[],
        ),
        tool(
            "host_user_list",
            "List users with role and state (never tokens).",
            json!({}),
            &[],
        ),
    ]
}
