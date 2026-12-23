//! The HTTP host: `GET /health`, `GET /tools`, `POST /cmd`.
//!
//! The craft runs under a std mutex inside `spawn_blocking`, so crafts stay
//! synchronous and tokio never leaves this crate. A poisoned mutex (a craft
//! tool panicked) is recovered: the request that panicked gets 500, the next
//! one runs normally.

use crate::app::{parse_conflict, HostApp};
use crate::net::{check_bind, check_private_bind};
use crate::people::{Caller, People, SESSION_PREFIX};
use crate::users::{Role, UserStore};
use crate::HostError;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State};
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
/// Longest a `GET /events` long-poll waits.
pub const MAX_WAIT_S: u64 = 30;
/// Events returned per `GET /events` call.
pub const EVENTS_PAGE: usize = 500;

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

/// Who may call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SignInRule {
    /// Everyone has a token ([`serve`]).
    Tokens,
    /// People sign in; only agents have tokens ([`serve_people`]).
    People,
}

pub(crate) struct Shared<A> {
    pub(crate) app: Mutex<A>,
    pub(crate) people: Mutex<People>,
    pub(crate) rule: SignInRule,
    /// Held for a whole sign-in or join: one password is hashed at a time.
    pub(crate) signing_in: Mutex<()>,
    pub(crate) places: Arc<crate::sign_in::Places>,
    pub(crate) app_roles: Vec<&'static str>,
    pub(crate) app_name: String,
    pub(crate) app_version: String,
    pub(crate) app_tools: Vec<Value>,
    pub(crate) bind: SocketAddr,
    pub(crate) started: Instant,
    pub(crate) data_dir: PathBuf,
    pub(crate) notify: tokio::sync::Notify,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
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
    start(app, cfg, SignInRule::Tokens)
}

/// Like [`serve`], but people sign in with a password on an approved device
/// (see [`crate::people`]); only agents use tokens. The craft gets the role
/// of each caller through [`HostApp::call_as`]. Listens on this PC or a
/// Tailscale address only, because the connection itself is not encrypted.
pub fn serve_people<A: HostApp>(app: A, cfg: HostConfig) -> Result<ServerHandle, HostError> {
    check_private_bind(cfg.bind)?;
    if app.app_roles().is_empty() {
        return Err(HostError::Invalid(format!(
            "{} has no roles to give people",
            app.name()
        )));
    }
    start(app, cfg, SignInRule::People)
}

fn start<A: HostApp>(app: A, cfg: HostConfig, rule: SignInRule) -> Result<ServerHandle, HostError> {
    std::fs::create_dir_all(&cfg.data_dir)?;
    let people = People::open(&cfg.users_db)?;
    let listener = std::net::TcpListener::bind(cfg.bind)?;
    listener.set_nonblocking(true)?;
    let local_addr = listener.local_addr()?;
    let shared = Arc::new(Shared {
        app_name: app.name().to_string(),
        app_version: app.version().to_string(),
        app_tools: app.tools(),
        app_roles: app.app_roles(),
        app: Mutex::new(app),
        people: Mutex::new(people),
        rule,
        signing_in: Mutex::new(()),
        places: Arc::default(),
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
                    if let Err(e) = axum::serve(
                        listener,
                        router.into_make_service_with_connect_info::<SocketAddr>(),
                    )
                    .await
                    {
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
    let mut router = Router::new()
        .route("/health", get(health::<A>))
        .route("/tools", get(tools::<A>))
        .route("/cmd", post(cmd::<A>))
        .route("/events", get(events::<A>));
    if shared.rule == SignInRule::People {
        router = router.merge(crate::sign_in::routes());
    }
    router
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES))
        .with_state(shared)
}

pub(crate) fn bearer(headers: &HeaderMap) -> Option<String> {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(|t| t.trim().to_string())
}

fn err(status: u16, msg: &str) -> (u16, Value) {
    (status, json!({ "ok": false, "error": msg }))
}

pub(crate) fn reply(status: u16, body: Value) -> Response {
    let code = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (code, Json(body)).into_response()
}

pub(crate) fn authenticate<A>(s: &Shared<A>, token: Option<&str>) -> Result<Caller, (u16, Value)> {
    let Some(token) = token else {
        return Err(err(401, "missing or unknown token"));
    };
    let people = lock(&s.people);
    let found = if s.rule == SignInRule::People && token.starts_with(SESSION_PREFIX) {
        people.caller(token, chrono::Utc::now())
    } else {
        people.users().authenticate(token).map(|user| {
            user.filter(|u| s.rule == SignInRule::Tokens || u.is_agent)
                .map(|u| Caller::new(u, None))
        })
    };
    match found {
        Ok(Some(caller)) => Ok(caller),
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
        all.extend(tools_of(&s2));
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

#[derive(serde::Deserialize)]
struct EventsQuery {
    since: Option<i64>,
    wait: Option<u64>,
}

fn last_id(events: &[Value], since: i64) -> i64 {
    events
        .iter()
        .filter_map(|e| e["id"].as_i64())
        .max()
        .unwrap_or(since)
}

/// Asks who is calling each time: a poll can be open for half a minute.
async fn fetch_events<A: HostApp>(
    s: &Arc<Shared<A>>,
    token: Option<String>,
    since: i64,
) -> Result<Vec<Value>, (u16, Value)> {
    let s2 = s.clone();
    let fetched = tokio::task::spawn_blocking(move || {
        let mut app = lock(&s2.app);
        let caller = authenticate(&s2, token.as_deref())?;
        app.events_since_as(&caller, since, EVENTS_PAGE)
            .map_err(|e| err(422, &e))
    });
    fetched
        .await
        .unwrap_or_else(|_| Err(err(500, "internal error")))
}

/// `GET /events?since=<id>&wait=<s>`: history newer than `since`; when there
/// is none, waits for the next write or `wait` seconds (capped at 30).
async fn events<A: HostApp>(
    State(s): State<Arc<Shared<A>>>,
    headers: HeaderMap,
    Query(q): Query<EventsQuery>,
) -> Response {
    let token = bearer(&headers);
    let since = q.since.unwrap_or(0).max(0);
    let wait_s = q.wait.unwrap_or(0).min(MAX_WAIT_S);
    // Register for the wake-up before reading, so a write between the read
    // and the wait is not missed.
    let mut notified = std::pin::pin!(s.notify.notified());
    notified.as_mut().enable();
    let mut evs = match fetch_events(&s, token.clone(), since).await {
        Ok(v) => v,
        Err((st, v)) => return reply(st, v),
    };
    if evs.is_empty() && wait_s > 0 {
        let _ = tokio::time::timeout(Duration::from_secs(wait_s), notified).await;
        evs = match fetch_events(&s, token, since).await {
            Ok(v) => v,
            Err((st, v)) => return reply(st, v),
        };
    }
    let last = last_id(&evs, since);
    reply(
        200,
        json!({ "events": evs, "last_id": last, "wait_s": wait_s }),
    )
}

/// Runs on a blocking thread. Returns (status, body, user name, tool name).
fn handle_cmd<A: HostApp>(
    s: &Shared<A>,
    token: Option<&str>,
    body: &[u8],
) -> (u16, Value, String, String) {
    let caller = match authenticate(s, token) {
        Ok(c) => c,
        Err((st, v)) => return (st, v, "-".into(), "-".into()),
    };
    let who = caller.name.clone();
    let (st, v, tool) = run_cmd(s, token, &caller, body);
    (st, v, who, tool)
}

fn run_cmd<A: HostApp>(
    s: &Shared<A>,
    token: Option<&str>,
    caller: &Caller,
    body: &[u8],
) -> (u16, Value, String) {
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
        if !tools_of(s)
            .iter()
            .any(|t| t["name"].as_str() == Some(tool.as_str()))
        {
            err(404, &format!("unknown tool {tool}"))
        } else if caller.host_role != Role::Owner
            || (s.rule == SignInRule::People && caller.is_agent)
        {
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
        call_app(s, token, &tool, &args)
    };
    (st, v, tool)
}

fn call_app<A: HostApp>(
    s: &Shared<A>,
    token: Option<&str>,
    tool: &str,
    args: &Value,
) -> (u16, Value) {
    let mut app = lock(&s.app);
    // Asked again, because the wait for the craft can be long and the caller
    // may have been locked out meanwhile.
    let caller = match authenticate(s, token) {
        Ok(c) => c,
        Err(refused) => return refused,
    };
    let read_only = app.is_read_only(tool);
    if caller.host_role == Role::Viewer && !read_only {
        return err(403, "viewers may only read");
    }
    let result = app.call_as(&caller, tool, args);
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

/// The owner-only tools this host has under its sign-in rule.
fn tools_of<A>(s: &Shared<A>) -> Vec<Value> {
    let mut all = host_tools();
    if s.rule == SignInRule::People {
        all.retain(|t| {
            !crate::people_admin::TOKEN_ONLY.contains(&t["name"].as_str().unwrap_or_default())
        });
        all.extend(crate::people_admin::tools(&s.app_roles));
    }
    all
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
        tool(
            "host_user_create",
            "Create a user (owner, member or viewer; agent=true for an AI agent). Returns the token once.",
            json!({
                "name": { "type": "string" },
                "role": { "type": "string", "enum": ["owner", "member", "viewer"] },
                "agent": { "type": "boolean" }
            }),
            &["name", "role"],
        ),
        tool(
            "host_user_role",
            "Change a user's role. The last owner cannot be demoted.",
            json!({ "name": { "type": "string" }, "role": { "type": "string", "enum": ["owner", "member", "viewer"] } }),
            &["name", "role"],
        ),
        tool(
            "host_user_disable",
            "Disable or re-enable a user. The last owner cannot be disabled.",
            json!({ "name": { "type": "string" }, "disabled": { "type": "boolean" } }),
            &["name", "disabled"],
        ),
        tool(
            "host_token_rotate",
            "Issue a new token for a user; the old one stops working. Returns the token once.",
            json!({ "name": { "type": "string" } }),
            &["name"],
        ),
        tool(
            "host_backup",
            "Write a consistent copy of the craft database to data_dir/backups.",
            json!({}),
            &[],
        ),
        tool(
            "host_audit_export",
            "Write the history since an event id as JSON lines to data_dir/audit.",
            json!({ "since": { "type": "integer" } }),
            &[],
        ),
    ]
}
