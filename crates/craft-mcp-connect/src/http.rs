//! Loopback-only MCP Streamable HTTP transport (`--http`).
//!
//! Security & protocol contract (aligned with SolidCraft):
//! - Loopback bind only (`127.0.0.1`, `[::1]`, `localhost`).
//! - Mandatory constant-time `Authorization: Bearer <token>` on every request.
//!   Explicit token via `--http-token-file` or env var; otherwise OS-entropy
//!   32-byte hex token written ONLY to `--http-info-file` (never stderr).
//! - DNS-rebinding defense: non-loopback `Host` or `Origin` -> `403 Forbidden`.
//! - `POST /mcp` (up to 16 MiB): `initialize` mints `Mcp-Session-Id` (up to
//!   256 sessions with 24h / LRU eviction); notifications -> `202 Accepted`;
//!   requests -> `200 OK` (`application/json` or `text/event-stream` when
//!   `Accept` requests SSE only); strict FIFO serialization over the shared
//!   [`craft_biz::mcp::Server`].
//! - `DELETE /mcp` closes that `Mcp-Session-Id` (`204 No Content`).
//! - `GET /mcp` returns `405 Method Not Allowed` (`Allow: POST, DELETE`).

use crate::{ct_eq, is_loopback_host_header, parse_loopback_addr, random_hex};
use craft_biz::mcp::{Server, ToolHost};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SESSIONS: usize = 256;
const SESSION_IDLE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

/// Configuration for [`HttpMcpServer`].
#[derive(Debug, Clone)]
pub struct HttpConfig {
    /// Loopback bind address (`127.0.0.1:8765`, `127.0.0.1:0`, `[::1]:8765`).
    pub bind: String,
    /// Explicit Bearer token (from `--http-token-file` or env var).
    /// When `None`, a 32-byte CSPRNG hex token is generated and `info_file` is required.
    pub token: Option<String>,
    /// Path where `{"url", "token", "pid"}` metadata is written.
    pub info_file: Option<PathBuf>,
}

/// Running handle for a loopback MCP Streamable HTTP server.
pub struct RunningHttp {
    pub addr: SocketAddr,
    pub url: String,
    pub info_file: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl RunningHttp {
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(100));
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }

    /// Block until the server exits (for CLI `--http` foreground mode).
    pub fn wait(mut self) {
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for RunningHttp {
    fn drop(&mut self) {
        self.stop();
    }
}

struct SessionState {
    last_used: Instant,
}

struct SharedState<H: ToolHost> {
    server: Mutex<Server<H>>,
    sessions: Mutex<HashMap<String, SessionState>>,
    token: String,
}

/// Resolve Bearer token from explicit token, token file, or environment variable.
pub fn resolve_token(
    token_file: Option<&std::path::Path>,
    env_var: &str,
) -> Result<Option<String>, String> {
    if let Some(path) = token_file {
        let raw = fs::read_to_string(path)
            .map_err(|e| format!("read --http-token-file {}: {e}", path.display()))?;
        let tok = raw.trim().to_string();
        if tok.is_empty() {
            return Err(format!("--http-token-file {} is empty", path.display()));
        }
        return Ok(Some(tok));
    }
    if let Ok(val) = std::env::var(env_var) {
        let tok = val.trim().to_string();
        if !tok.is_empty() {
            return Ok(Some(tok));
        }
    }
    Ok(None)
}

/// Start a loopback MCP Streamable HTTP server in a background thread.
pub fn spawn_http<H: ToolHost + Send + 'static>(
    server: Server<H>,
    config: HttpConfig,
) -> Result<RunningHttp, String> {
    let bind_addr = parse_loopback_addr(&config.bind)?;
    let (token, generated) = match config.token {
        Some(t) if !t.trim().is_empty() => (t.trim().to_string(), false),
        _ => {
            if config.info_file.is_none() {
                return Err(
                    "generated HTTP Bearer token requires --http-info-file (or supply --http-token-file / env token)"
                        .into(),
                );
            }
            (random_hex(32)?, true)
        }
    };

    let listener =
        TcpListener::bind(bind_addr).map_err(|e| format!("bind loopback HTTP {bind_addr}: {e}"))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| format!("local_addr: {e}"))?;
    let url = format!("http://{local_addr}/mcp");

    if let Some(ref info_path) = config.info_file {
        if let Some(parent) = info_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("create dir {}: {e}", parent.display()))?;
            }
        }
        let info = json!({
            "url": url,
            "token": token,
            "pid": std::process::id()
        });
        let text = serde_json::to_string_pretty(&info).map_err(|e| e.to_string())? + "\n";
        write_private_file(info_path, text.as_bytes())?;
    }

    // Never print generated tokens to stderr (clients capture stderr logs).
    if let Some(ref info_path) = config.info_file {
        eprintln!(
            "[craft-mcp-http] Streamable HTTP ready at {url} (metadata: {})",
            info_path.display()
        );
    } else if !generated {
        eprintln!("[craft-mcp-http] Streamable HTTP ready at {url} (explicit Bearer token)");
    }

    let state = Arc::new(SharedState {
        server: Mutex::new(server),
        sessions: Mutex::new(HashMap::new()),
        token,
    });
    let stop = Arc::new(AtomicBool::new(false));
    let stop_loop = Arc::clone(&stop);

    let join = std::thread::spawn(move || {
        for incoming in listener.incoming() {
            if stop_loop.load(Ordering::SeqCst) {
                break;
            }
            let Ok(stream) = incoming else {
                continue;
            };
            let st = Arc::clone(&state);
            std::thread::spawn(move || handle_connection(stream, st));
        }
    });

    Ok(RunningHttp {
        addr: local_addr,
        url,
        info_file: config.info_file,
        stop,
        join: Some(join),
    })
}

fn write_private_file(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn handle_connection<H: ToolHost>(mut stream: TcpStream, state: Arc<SharedState<H>>) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);

    let mut request_line = String::new();
    if reader
        .by_ref()
        .take(8192)
        .read_line(&mut request_line)
        .unwrap_or(0)
        == 0
    {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        let _ = write_response(
            &mut stream,
            400,
            "Bad Request",
            &[],
            "application/json",
            b"{\"error\":\"malformed request line\"}",
        );
        return;
    }
    let method = parts.first().copied().unwrap_or("");
    let raw_target = parts.get(1).copied().unwrap_or("");
    let path = raw_target.split('?').next().unwrap_or(raw_target);

    let mut headers: HashMap<String, String> = HashMap::new();
    let mut header_count = 0usize;
    loop {
        let mut line = String::new();
        if reader.by_ref().take(8192).read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > 128 {
            let _ = write_response(
                &mut stream,
                431,
                "Request Header Fields Too Large",
                &[],
                "application/json",
                b"{\"error\":\"too many headers\"}",
            );
            return;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    // DNS-rebinding defense: Host (when present) and Origin (when present) MUST be loopback.
    if let Some(host) = headers.get("host") {
        if !is_loopback_host_header(host) {
            let _ = write_response(
                &mut stream,
                403,
                "Forbidden",
                &[],
                "application/json",
                b"{\"error\":\"non-loopback Host header refused\"}",
            );
            return;
        }
    }
    if let Some(origin) = headers.get("origin") {
        if !is_loopback_host_header(origin) {
            let _ = write_response(
                &mut stream,
                403,
                "Forbidden",
                &[],
                "application/json",
                b"{\"error\":\"non-loopback Origin header refused\"}",
            );
            return;
        }
    }

    // Mandatory Bearer authentication (constant time).
    let auth_ok = headers
        .get("authorization")
        .and_then(|v| {
            v.strip_prefix("Bearer ")
                .or_else(|| v.strip_prefix("bearer "))
        })
        .is_some_and(|tok| ct_eq(tok.trim(), &state.token));
    if !auth_ok {
        let _ = write_response(
            &mut stream,
            401,
            "Unauthorized",
            &[("WWW-Authenticate", "Bearer")],
            "application/json",
            b"{\"error\":\"unauthorized\"}",
        );
        return;
    }

    if path != "/mcp" {
        let _ = write_response(
            &mut stream,
            404,
            "Not Found",
            &[],
            "application/json",
            b"{\"error\":\"not found; use /mcp\"}",
        );
        return;
    }

    match method {
        "GET" => {
            let _ = write_response(
                &mut stream,
                405,
                "Method Not Allowed",
                &[("Allow", "POST, DELETE")],
                "application/json",
                b"{\"error\":\"server does not push unsolicited SSE streams on GET /mcp\"}",
            );
        }
        "DELETE" => {
            let Some(sid) = headers.get("mcp-session-id") else {
                let _ = write_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    &[],
                    "application/json",
                    b"{\"error\":\"missing Mcp-Session-Id\"}",
                );
                return;
            };
            let removed = state
                .sessions
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(sid)
                .is_some();
            if removed {
                let _ = write_response(&mut stream, 204, "No Content", &[], "text/plain", b"");
            } else {
                let _ = write_response(
                    &mut stream,
                    404,
                    "Not Found",
                    &[],
                    "application/json",
                    b"{\"error\":\"unknown or ended session\"}",
                );
            }
        }
        "POST" => handle_post(&mut stream, &mut reader, &headers, &state),
        _ => {
            let _ = write_response(
                &mut stream,
                405,
                "Method Not Allowed",
                &[("Allow", "POST, DELETE")],
                "application/json",
                b"{\"error\":\"method not allowed\"}",
            );
        }
    }
}

fn handle_post<H: ToolHost>(
    stream: &mut TcpStream,
    reader: &mut BufReader<TcpStream>,
    headers: &HashMap<String, String>,
    state: &Arc<SharedState<H>>,
) {
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(0);
    if content_len > MAX_HTTP_BODY_BYTES {
        let _ = write_response(
            stream,
            413,
            "Payload Too Large",
            &[],
            "application/json",
            b"{\"error\":\"body exceeds 16 MiB\"}",
        );
        return;
    }
    let mut body = vec![0u8; content_len];
    if content_len > 0 && reader.read_exact(&mut body).is_err() {
        let _ = write_response(
            stream,
            400,
            "Bad Request",
            &[],
            "application/json",
            b"{\"error\":\"incomplete request body\"}",
        );
        return;
    }
    let Ok(req) = serde_json::from_slice::<Value>(&body) else {
        let _ = write_response(
            stream,
            400,
            "Bad Request",
            &[],
            "application/json",
            b"{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{\"code\":-32700,\"message\":\"parse error\"}}",
        );
        return;
    };

    let rpc_method = req.get("method").and_then(Value::as_str).unwrap_or("");
    let is_initialize = rpc_method == "initialize";

    let mut new_session_id: Option<String> = None;
    if is_initialize {
        match create_session(&state.sessions) {
            Ok(sid) => new_session_id = Some(sid),
            Err(e) => {
                let msg = json!({ "error": e }).to_string();
                let _ = write_response(
                    stream,
                    500,
                    "Internal Server Error",
                    &[],
                    "application/json",
                    msg.as_bytes(),
                );
                return;
            }
        }
    } else {
        let Some(sid) = headers.get("mcp-session-id") else {
            let _ = write_response(
                stream,
                400,
                "Bad Request",
                &[],
                "application/json",
                b"{\"error\":\"missing Mcp-Session-Id header; call initialize first\"}",
            );
            return;
        };
        if !touch_session(&state.sessions, sid) {
            let _ = write_response(
                stream,
                404,
                "Not Found",
                &[],
                "application/json",
                b"{\"error\":\"session not found or expired; call initialize again\"}",
            );
            return;
        }
    }

    // Strict FIFO serialization over the shared Server<H>.
    let (reply, notifs, proto_ver) = {
        let mut srv = state.server.lock().unwrap_or_else(PoisonError::into_inner);
        let reply = srv.handle_value(&req);
        let notifs = srv.drain_notifications();
        let ver = srv.negotiated_version().to_string();
        (reply, notifs, ver)
    };

    let mut extra_headers: Vec<(&str, String)> = vec![("MCP-Protocol-Version", proto_ver)];
    if let Some(ref sid) = new_session_id {
        extra_headers.push(("Mcp-Session-Id", sid.clone()));
    }
    let header_refs: Vec<(&str, &str)> = extra_headers
        .iter()
        .map(|(k, v)| (*k, v.as_str()))
        .collect();

    let Some(resp_val) = reply else {
        let _ = write_response(
            stream,
            202,
            "Accepted",
            &header_refs,
            "application/json",
            b"",
        );
        return;
    };

    let wants_sse_only = headers.get("accept").is_some_and(|a| {
        let lower = a.to_ascii_lowercase();
        lower.contains("text/event-stream") && !lower.contains("application/json")
    });

    if wants_sse_only {
        let mut sse = String::new();
        for n in notifs {
            sse.push_str("event: message\ndata: ");
            sse.push_str(&n.to_string());
            sse.push_str("\n\n");
        }
        sse.push_str("event: message\ndata: ");
        sse.push_str(&resp_val.to_string());
        sse.push_str("\n\n");
        let _ = write_response(
            stream,
            200,
            "OK",
            &header_refs,
            "text/event-stream",
            sse.as_bytes(),
        );
    } else {
        let bytes = resp_val.to_string();
        let _ = write_response(
            stream,
            200,
            "OK",
            &header_refs,
            "application/json; charset=utf-8",
            bytes.as_bytes(),
        );
    }
}

fn create_session(sessions: &Mutex<HashMap<String, SessionState>>) -> Result<String, String> {
    let sid = random_hex(24)?;
    let now = Instant::now();
    let mut map = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    if map.len() >= MAX_SESSIONS {
        // Evict sessions unused for 24h first, else the single least-recently-used seat.
        map.retain(|_, s| now.duration_since(s.last_used) < SESSION_IDLE_TTL);
        if map.len() >= MAX_SESSIONS {
            if let Some(oldest_key) = map
                .iter()
                .min_by_key(|(_, s)| s.last_used)
                .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
        }
    }
    map.insert(sid.clone(), SessionState { last_used: now });
    Ok(sid)
}

fn touch_session(sessions: &Mutex<HashMap<String, SessionState>>, sid: &str) -> bool {
    let mut map = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if let Some(st) = map.get_mut(sid) {
        if now.duration_since(st.last_used) >= SESSION_IDLE_TTL {
            map.remove(sid);
            return false;
        }
        st.last_used = now;
        return true;
    }
    false
}

fn write_response(
    stream: &mut TcpStream,
    code: u16,
    reason: &str,
    extra: &[(&str, &str)],
    content_type: &str,
    body: &[u8],
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use craft_biz::mcp::{tool, ServerOptions};

    struct PingHost;
    impl ToolHost for PingHost {
        fn server_name(&self) -> &str {
            "http-test"
        }
        fn server_version(&self) -> &str {
            "0.1.0"
        }
        fn tools(&self) -> Vec<Value> {
            vec![tool(
                "ping_echo",
                "Echo",
                json!({ "msg": { "type": "string" } }),
                &[],
            )]
        }
        fn call(&mut self, _name: &str, args: &Value) -> Result<Value, String> {
            Ok(json!({ "echo": args["msg"] }))
        }
    }

    fn raw_http(addr: SocketAddr, req: &str) -> (u16, HashMap<String, String>, String) {
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        s.flush().unwrap();
        let mut buf = String::new();
        s.read_to_string(&mut buf).unwrap();
        let (head, body) = buf.split_once("\r\n\r\n").unwrap();
        let mut lines = head.lines();
        let status: u16 = lines
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let mut hdrs = HashMap::new();
        for l in lines {
            if let Some((k, v)) = l.split_once(':') {
                hdrs.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }
        (status, hdrs, body.to_string())
    }

    #[test]
    fn streamable_http_security_and_session_lifecycle() {
        // Non-loopback refused at startup
        assert!(spawn_http(
            Server::new(PingHost, ServerOptions::default()),
            HttpConfig {
                bind: "0.0.0.0:8765".into(),
                token: Some("t".into()),
                info_file: None
            }
        )
        .is_err());

        let info_path =
            std::env::temp_dir().join(format!("craft-http-info-{}.json", std::process::id()));
        let mut running = spawn_http(
            Server::new(PingHost, ServerOptions::default()),
            HttpConfig {
                bind: "127.0.0.1:0".into(),
                token: None,
                info_file: Some(info_path.clone()),
            },
        )
        .unwrap();

        let meta: Value = serde_json::from_str(&fs::read_to_string(&info_path).unwrap()).unwrap();
        let token = meta["token"].as_str().unwrap().to_string();
        assert_eq!(token.len(), 64);

        // 401 without Bearer token
        let (st, _, _) = raw_http(
            running.addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {}\r\nContent-Length: 2\r\n\r\n{{}}",
                running.addr
            ),
        );
        assert_eq!(st, 401);

        // 403 on non-loopback Origin (DNS rebinding guard)
        let (st, _, _) = raw_http(running.addr, &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nOrigin: https://evil.example\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\n\r\n{{}}", running.addr));
        assert_eq!(st, 403);

        // 405 on GET /mcp
        let (st, hdrs, _) = raw_http(
            running.addr,
            &format!(
                "GET /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\n\r\n",
                running.addr
            ),
        );
        assert_eq!(st, 405);
        assert_eq!(hdrs.get("allow").map(String::as_str), Some("POST, DELETE"));

        // Initialize creates Mcp-Session-Id
        let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
        let (st, hdrs, body) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_body}", running.addr, init_body.len()),
        );
        assert_eq!(st, 200);
        let sid = hdrs.get("mcp-session-id").unwrap().clone();
        assert!(body.contains("http-test"));

        // Notification returns 202 Accepted
        let notif = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let (st, _, _) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{notif}", running.addr, notif.len()),
        );
        assert_eq!(st, 202);

        // SSE Accept returns text/event-stream frame
        let call_body = r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"ping_echo","arguments":{"msg":"hi"}}}"#;
        let (st, hdrs, body) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nAccept: text/event-stream\r\nContent-Length: {}\r\n\r\n{call_body}", running.addr, call_body.len()),
        );
        assert_eq!(st, 200);
        assert_eq!(
            hdrs.get("content-type").map(String::as_str),
            Some("text/event-stream")
        );
        assert!(body.contains("data: ") && body.contains("hi"));

        // DELETE closes session, subsequent call returns 404
        let (st, _, _) = raw_http(
            running.addr,
            &format!("DELETE /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\n\r\n", running.addr),
        );
        assert_eq!(st, 204);

        let (st, _, _) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{call_body}", running.addr, call_body.len()),
        );
        assert_eq!(st, 404);

        running.stop();
        let _ = fs::remove_file(&info_path);
    }
}
