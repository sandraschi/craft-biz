//! Loopback-only MCP Streamable HTTP transport (`--http`).
//!
//! Security & protocol contract (aligned with SolidCraft):
//! - Loopback bind only (`127.0.0.1`, `[::1]`, `localhost`).
//! - Mandatory constant-time `Authorization: Bearer <token>` on every request.
//!   Explicit token via `--http-token-file` or env var; otherwise OS-entropy
//!   32-byte hex token written ONLY to `--http-info-file` (never stderr).
//! - DNS-rebinding defense: strict loopback `Host` (mandatory on HTTP/1.1) and
//!   strict loopback `Origin` (when present) -> `403 Forbidden`.
//! - Bounded concurrency (`MAX_HTTP_CONNS`), header/body deadlines, strict line
//!   framing (rejects truncated/duplicate/smuggled framing headers).
//! - `POST /mcp` (up to 16 MiB): `initialize` mints an isolated `Mcp-Session-Id`
//!   (up to 256 sessions with 24h / LRU eviction and per-session `SessionSnapshot`);
//!   notifications -> `202 Accepted`; requests -> `200 OK` (`application/json`, or
//!   `text/event-stream` when `Accept` includes SSE and either SSE-only is requested
//!   or server-initiated notifications were produced); strict FIFO serialization
//!   over the shared [`craft_biz::mcp::Server`].
//! - `DELETE /mcp` closes that `Mcp-Session-Id` (`204 No Content`).
//! - `GET /mcp` returns `405 Method Not Allowed` (`Allow: POST, DELETE`).

use crate::{ct_eq, is_loopback_host, is_loopback_origin, parse_loopback_addr, random_hex};
use craft_biz::mcp::{Server, SessionSnapshot, ToolHost, SUPPORTED_PROTOCOL_VERSIONS};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const MAX_HTTP_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SESSIONS: usize = 256;
pub const MAX_HTTP_CONNS: usize = 32;
const MAX_HEADER_LINE_BYTES: usize = 8192;
const SESSION_IDLE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const HEADER_DEADLINE: Duration = Duration::from_secs(15);
const BODY_DEADLINE: Duration = Duration::from_secs(30);
/// 8 MiB worker thread stack prevents Windows 1 MiB default-stack overflows
/// on large debug-build MCP dispatchers (e.g. makercraft-mcp).
const HTTP_THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Configuration for [`spawn_http`].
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
        if let Some(ref info_path) = self.info_file {
            let _ = fs::remove_file(info_path);
        }
    }

    /// Block until the server exits (for CLI `--http` foreground mode).
    pub fn wait(mut self) {
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
        if let Some(ref info_path) = self.info_file {
            let _ = fs::remove_file(info_path);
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
    snapshot: SessionSnapshot,
}

struct SharedState<H: ToolHost> {
    server: Mutex<Server<H>>,
    sessions: Mutex<HashMap<String, SessionState>>,
    token: String,
}

struct ConnGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for ConnGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

enum LineRead {
    Line(String),
    TooLong,
    EofOrErr,
}

/// Resolve Bearer token from explicit token file or environment variable.
pub fn resolve_token(token_file: Option<&Path>, env_var: &str) -> Result<Option<String>, String> {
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
        write_private_atomic(info_path, text.as_bytes())?;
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
    let active_conns = Arc::new(AtomicUsize::new(0));

    let join = std::thread::Builder::new()
        .name("craft-mcp-http-accept".into())
        .stack_size(HTTP_THREAD_STACK_BYTES)
        .spawn(move || {
            for incoming in listener.incoming() {
                if stop_loop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    continue;
                };
                if active_conns.fetch_add(1, Ordering::SeqCst) >= MAX_HTTP_CONNS {
                    active_conns.fetch_sub(1, Ordering::SeqCst);
                    let _ = write_response(
                        &mut stream,
                        503,
                        "Service Unavailable",
                        &[],
                        "application/json",
                        b"{\"error\":\"too many concurrent HTTP connections\"}",
                    );
                    continue;
                }
                let guard = ConnGuard {
                    counter: Arc::clone(&active_conns),
                };
                let st = Arc::clone(&state);
                let spawn_res = std::thread::Builder::new()
                    .name("craft-mcp-http-worker".into())
                    .stack_size(HTTP_THREAD_STACK_BYTES)
                    .spawn(move || {
                        let _guard = guard;
                        handle_connection(stream, st);
                    });
                if spawn_res.is_err() {
                    // guard already dropped above if moved, or dropped on error
                }
            }
        })
        .map_err(|e| format!("spawn HTTP accept thread: {e}"))?;

    Ok(RunningHttp {
        addr: local_addr,
        url,
        info_file: config.info_file,
        stop,
        join: Some(join),
    })
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("http-info");
    let suffix = random_hex(6).unwrap_or_else(|_| "tmp".into());
    let tmp = parent.join(format!(".{stem}.{}.{suffix}.tmp", std::process::id()));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let write_res = (|| -> std::io::Result<()> {
        let mut f = opts.open(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", path.display()));
    }

    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(format!("replace {}: {e}", path.display()));
        }
    }
    Ok(())
}

fn read_bounded_line(reader: &mut BufReader<TcpStream>, max_len: usize) -> LineRead {
    let mut line = String::new();
    match reader
        .by_ref()
        .take((max_len as u64) + 1)
        .read_line(&mut line)
    {
        Ok(0) | Err(_) => LineRead::EofOrErr,
        Ok(_) => {
            if !line.ends_with('\n') {
                if line.len() > max_len {
                    LineRead::TooLong
                } else {
                    LineRead::EofOrErr
                }
            } else if line.len() > max_len {
                LineRead::TooLong
            } else {
                LineRead::Line(line)
            }
        }
    }
}

fn is_single_value_header(name: &str) -> bool {
    matches!(
        name,
        "host"
            | "origin"
            | "content-length"
            | "authorization"
            | "mcp-session-id"
            | "mcp-protocol-version"
    )
}

fn handle_connection<H: ToolHost>(mut stream: TcpStream, state: Arc<SharedState<H>>) {
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);
    let header_deadline = Instant::now() + HEADER_DEADLINE;

    let request_line = match read_bounded_line(&mut reader, MAX_HEADER_LINE_BYTES) {
        LineRead::Line(l) => l,
        LineRead::TooLong => {
            let _ = write_response(
                &mut stream,
                414,
                "URI Too Long",
                &[],
                "application/json",
                b"{\"error\":\"request line too long\"}",
            );
            return;
        }
        LineRead::EofOrErr => return,
    };
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() != 3 || !parts[2].starts_with("HTTP/") {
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
    let method = parts[0];
    let raw_target = parts[1];
    let http_version = parts[2];
    let path = raw_target.split('?').next().unwrap_or(raw_target);

    let mut headers: HashMap<String, String> = HashMap::new();
    let mut header_count = 0usize;
    loop {
        if Instant::now() > header_deadline {
            let _ = write_response(
                &mut stream,
                408,
                "Request Timeout",
                &[],
                "application/json",
                b"{\"error\":\"header read timeout\"}",
            );
            return;
        }
        let line = match read_bounded_line(&mut reader, MAX_HEADER_LINE_BYTES) {
            LineRead::Line(l) => l,
            LineRead::TooLong => {
                let _ = write_response(
                    &mut stream,
                    431,
                    "Request Header Fields Too Large",
                    &[],
                    "application/json",
                    b"{\"error\":\"header line too long\"}",
                );
                return;
            }
            LineRead::EofOrErr => {
                let _ = write_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    &[],
                    "application/json",
                    b"{\"error\":\"truncated HTTP headers\"}",
                );
                return;
            }
        };
        let trimmed = line.trim_end_matches(['\r', '\n']);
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
        let Some((raw_k, raw_v)) = trimmed.split_once(':') else {
            let _ = write_response(
                &mut stream,
                400,
                "Bad Request",
                &[],
                "application/json",
                b"{\"error\":\"malformed header line\"}",
            );
            return;
        };
        if raw_k.is_empty() || raw_k.bytes().any(|b| b.is_ascii_whitespace()) {
            let _ = write_response(
                &mut stream,
                400,
                "Bad Request",
                &[],
                "application/json",
                b"{\"error\":\"invalid header name\"}",
            );
            return;
        }
        let key = raw_k.to_ascii_lowercase();
        let val = raw_v.trim().to_string();
        if let Some(existing) = headers.get_mut(&key) {
            if is_single_value_header(&key) {
                let _ = write_response(
                    &mut stream,
                    400,
                    "Bad Request",
                    &[],
                    "application/json",
                    b"{\"error\":\"duplicate singleton header\"}",
                );
                return;
            }
            existing.push_str(", ");
            existing.push_str(&val);
        } else {
            headers.insert(key, val);
        }
    }

    // DNS-rebinding defense: Host is mandatory on HTTP/1.1 and MUST be strictly loopback.
    match headers.get("host") {
        Some(host) => {
            if !is_loopback_host(host) {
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
        None if http_version == "HTTP/1.1" => {
            let _ = write_response(
                &mut stream,
                400,
                "Bad Request",
                &[],
                "application/json",
                b"{\"error\":\"missing Host header\"}",
            );
            return;
        }
        None => {}
    }

    // Origin (when present) MUST be strictly http(s)://loopback[:port].
    if let Some(origin) = headers.get("origin") {
        if !is_loopback_origin(origin) {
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

    // Refuse Transfer-Encoding (request smuggling fence).
    if headers.contains_key("transfer-encoding") {
        if headers.contains_key("content-length") {
            let _ = write_response(
                &mut stream,
                400,
                "Bad Request",
                &[],
                "application/json",
                b"{\"error\":\"conflicting Transfer-Encoding and Content-Length\"}",
            );
        } else {
            let _ = write_response(
                &mut stream,
                501,
                "Not Implemented",
                &[],
                "application/json",
                b"{\"error\":\"Transfer-Encoding is not supported\"}",
            );
        }
        return;
    }

    // Mandatory Bearer authentication (constant time, case-insensitive scheme).
    let auth_ok = headers
        .get("authorization")
        .and_then(|v| v.split_once(' '))
        .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
        .is_some_and(|(_, tok)| ct_eq(tok.trim(), &state.token));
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

    // Validate MCP-Protocol-Version header when provided.
    if let Some(ver) = headers.get("mcp-protocol-version") {
        if !SUPPORTED_PROTOCOL_VERSIONS.contains(&ver.as_str()) {
            let _ = write_response(
                &mut stream,
                400,
                "Bad Request",
                &[],
                "application/json",
                b"{\"error\":\"unsupported MCP-Protocol-Version header\"}",
            );
            return;
        }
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
    let Some(raw_len) = headers.get("content-length") else {
        let _ = write_response(
            stream,
            411,
            "Length Required",
            &[],
            "application/json",
            b"{\"error\":\"missing Content-Length\"}",
        );
        return;
    };
    if raw_len.is_empty() || !raw_len.bytes().all(|b| b.is_ascii_digit()) {
        let _ = write_response(
            stream,
            400,
            "Bad Request",
            &[],
            "application/json",
            b"{\"error\":\"invalid Content-Length\"}",
        );
        return;
    }
    let Ok(content_len) = raw_len.parse::<usize>() else {
        let _ = write_response(
            stream,
            413,
            "Payload Too Large",
            &[],
            "application/json",
            b"{\"error\":\"body exceeds 16 MiB\"}",
        );
        return;
    };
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

    // Incremental bounded read prevents pre-allocating 16 MiB on a fake Content-Length.
    let mut body = Vec::with_capacity(content_len.min(64 * 1024));
    let body_deadline = Instant::now() + BODY_DEADLINE;
    let mut remaining = content_len;
    let mut chunk = [0u8; 8192];
    while remaining > 0 {
        if Instant::now() > body_deadline {
            let _ = write_response(
                stream,
                408,
                "Request Timeout",
                &[],
                "application/json",
                b"{\"error\":\"request body timeout\"}",
            );
            return;
        }
        let want = remaining.min(chunk.len());
        match reader.read(&mut chunk[..want]) {
            Ok(0) | Err(_) => {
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
            Ok(n) => {
                body.extend_from_slice(&chunk[..n]);
                remaining -= n;
            }
        }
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
    let has_request_id = req.get("id").is_some_and(|id| !id.is_null());
    let is_initialize_request = rpc_method == "initialize" && has_request_id;

    let (reply, notifs, proto_ver, new_session_id) = if is_initialize_request {
        let (reply, notifs, proto_ver, snap) = {
            let mut srv = state.server.lock().unwrap_or_else(PoisonError::into_inner);
            let mut snap = SessionSnapshot {
                last_revision: srv.host_mut().revision_mut(),
                ..SessionSnapshot::default()
            };
            srv.swap_session(&mut snap);
            let reply = srv.handle_value(&req);
            let notifs = srv.drain_notifications();
            let ver = srv.negotiated_version().to_string();
            srv.swap_session(&mut snap);
            (reply, notifs, ver, snap)
        };
        let minted = if reply.as_ref().is_some_and(|r| r.get("error").is_none()) {
            match create_session(&state.sessions, snap) {
                Ok(sid) => Some(sid),
                Err(_) => {
                    let _ = write_response(
                        stream,
                        500,
                        "Internal Server Error",
                        &[],
                        "application/json",
                        b"{\"error\":\"internal server error\"}",
                    );
                    return;
                }
            }
        } else {
            None
        };
        (reply, notifs, proto_ver, minted)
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
        if !session_is_live(&state.sessions, sid) {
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
        // Strict FIFO serialization over the shared Server<H>, with per-session snapshot isolation.
        let mut srv = state.server.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(mut snap) = take_session_snapshot(&state.sessions, sid) else {
            drop(srv);
            let _ = write_response(
                stream,
                404,
                "Not Found",
                &[],
                "application/json",
                b"{\"error\":\"session not found or expired; call initialize again\"}",
            );
            return;
        };
        srv.swap_session(&mut snap);
        let reply = srv.handle_value(&req);
        let notifs = srv.drain_notifications();
        let ver = srv.negotiated_version().to_string();
        srv.swap_session(&mut snap);
        restore_session_snapshot(&state.sessions, sid, snap);
        (reply, notifs, ver, None)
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

    let accepts_sse = headers
        .get("accept")
        .is_some_and(|a| a.to_ascii_lowercase().contains("text/event-stream"));
    let accepts_json = headers
        .get("accept")
        .is_some_and(|a| a.to_ascii_lowercase().contains("application/json"));
    let use_sse = accepts_sse && (!accepts_json || !notifs.is_empty());

    if use_sse {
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

fn create_session(
    sessions: &Mutex<HashMap<String, SessionState>>,
    snapshot: SessionSnapshot,
) -> Result<String, String> {
    let sid = random_hex(24)?;
    let now = Instant::now();
    let mut map = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    if map.len() >= MAX_SESSIONS {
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
    map.insert(
        sid.clone(),
        SessionState {
            last_used: now,
            snapshot,
        },
    );
    Ok(sid)
}

fn session_is_live(sessions: &Mutex<HashMap<String, SessionState>>, sid: &str) -> bool {
    let mut map = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    if let Some(st) = map.get(sid) {
        if now.duration_since(st.last_used) >= SESSION_IDLE_TTL {
            map.remove(sid);
            return false;
        }
        return true;
    }
    false
}

fn take_session_snapshot(
    sessions: &Mutex<HashMap<String, SessionState>>,
    sid: &str,
) -> Option<SessionSnapshot> {
    let mut map = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    let now = Instant::now();
    let st = map.get_mut(sid)?;
    if now.duration_since(st.last_used) >= SESSION_IDLE_TTL {
        map.remove(sid);
        return None;
    }
    st.last_used = now;
    Some(std::mem::take(&mut st.snapshot))
}

fn restore_session_snapshot(
    sessions: &Mutex<HashMap<String, SessionState>>,
    sid: &str,
    snapshot: SessionSnapshot,
) {
    let mut map = sessions.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(st) = map.get_mut(sid) {
        st.snapshot = snapshot;
        st.last_used = Instant::now();
    }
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

    struct PingHost {
        rev: u64,
    }
    impl ToolHost for PingHost {
        fn server_name(&self) -> &str {
            "http-test"
        }
        fn server_version(&self) -> &str {
            "0.1.0"
        }
        fn tools(&self) -> Vec<Value> {
            vec![
                tool(
                    "ping_echo",
                    "Echo",
                    json!({ "msg": { "type": "string" } }),
                    &[],
                ),
                tool("bump_rev", "Advance revision", json!({}), &[]),
            ]
        }
        fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
            if name == "bump_rev" {
                self.rev += 1;
                return Ok(json!({ "rev": self.rev }));
            }
            Ok(json!({ "echo": args["msg"] }))
        }
        fn resources(&self) -> Vec<Value> {
            vec![json!({
                "uri": "test://state",
                "name": "state",
                "mimeType": "application/json"
            })]
        }
        fn read_resource(&self, uri: &str) -> Result<Vec<Value>, String> {
            if uri == "test://state" {
                Ok(vec![json!({ "uri": uri, "text": format!("{}", self.rev) })])
            } else {
                Err(format!("unknown {uri}"))
            }
        }
        fn revision(&self) -> u64 {
            self.rev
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
            Server::new(PingHost { rev: 0 }, ServerOptions::default()),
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
            Server::new(PingHost { rev: 0 }, ServerOptions::default()),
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

        // 403 on non-loopback Origin (DNS rebinding guard) and userinfo spoofing
        for bad_origin in [
            "https://evil.example",
            "http://localhost@evil.example",
            "javascript://localhost",
        ] {
            let (st, _, _) = raw_http(
                running.addr,
                &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nOrigin: {bad_origin}\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\n\r\n{{}}", running.addr),
            );
            assert_eq!(st, 403, "expected 403 for Origin {bad_origin}");
        }

        // 400 on missing Host header in HTTP/1.1
        let (st, _, _) = raw_http(
            running.addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\n\r\n{{}}"
            ),
        );
        assert_eq!(st, 400);

        // 400 on duplicate Host header
        let (st, _, _) = raw_http(
            running.addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {}\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nContent-Length: 2\r\n\r\n{{}}",
                running.addr, running.addr
            ),
        );
        assert_eq!(st, 400);

        // 501 on Transfer-Encoding
        let (st, _, _) = raw_http(
            running.addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
                running.addr
            ),
        );
        assert_eq!(st, 501);

        // 400 on unsupported MCP-Protocol-Version header
        let (st, _, _) = raw_http(
            running.addr,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: BEARER {token}\r\nMCP-Protocol-Version: 1999-01-01\r\nContent-Length: 2\r\n\r\n{{}}",
                running.addr
            ),
        );
        assert_eq!(st, 400);

        // 405 on GET /mcp (and case-insensitive BEARER works)
        let (st, hdrs, _) = raw_http(
            running.addr,
            &format!(
                "GET /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: BEARER {token}\r\n\r\n",
                running.addr
            ),
        );
        assert_eq!(st, 405);
        assert_eq!(hdrs.get("allow").map(String::as_str), Some("POST, DELETE"));

        // Session A negotiates 2025-06-18; Session B negotiates 2026-07-28 (isolated snapshots!)
        let init_a = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#;
        let (st, hdrs_a, _) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_a}", running.addr, init_a.len()),
        );
        assert_eq!(st, 200);
        let sid_a = hdrs_a.get("mcp-session-id").unwrap().clone();
        assert_eq!(
            hdrs_a.get("mcp-protocol-version").map(String::as_str),
            Some("2025-06-18")
        );

        let init_b = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2026-07-28"}}"#;
        let (st, hdrs_b, _) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_b}", running.addr, init_b.len()),
        );
        assert_eq!(st, 200);
        let sid_b = hdrs_b.get("mcp-session-id").unwrap().clone();
        assert_eq!(
            hdrs_b.get("mcp-protocol-version").map(String::as_str),
            Some("2026-07-28")
        );

        // Session A keeps 2025-06-18 even after Session B initialized!
        let sub_a = r#"{"jsonrpc":"2.0","id":2,"method":"resources/subscribe","params":{"uri":"test://state"}}"#;
        let (st, hdrs, _) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid_a}\r\nContent-Length: {}\r\n\r\n{sub_a}", running.addr, sub_a.len()),
        );
        assert_eq!(st, 200);
        assert_eq!(
            hdrs.get("mcp-protocol-version").map(String::as_str),
            Some("2025-06-18")
        );

        // Dual Accept (application/json, text/event-stream) upgrades to SSE when notifications exist!
        let bump = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"bump_rev","arguments":{}}}"#;
        let (st, hdrs, body) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid_a}\r\nAccept: application/json, text/event-stream\r\nContent-Length: {}\r\n\r\n{bump}", running.addr, bump.len()),
        );
        assert_eq!(st, 200);
        assert_eq!(
            hdrs.get("content-type").map(String::as_str),
            Some("text/event-stream")
        );
        assert!(body.contains("notifications/resources/updated"));
        assert!(body.contains("test://state"));

        // Notification returns 202 Accepted
        let notif = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        let (st, _, _) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid_b}\r\nContent-Length: {}\r\n\r\n{notif}", running.addr, notif.len()),
        );
        assert_eq!(st, 202);

        // DELETE closes session A, subsequent call returns 404 while session B remains live
        let (st, _, _) = raw_http(
            running.addr,
            &format!("DELETE /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid_a}\r\n\r\n", running.addr),
        );
        assert_eq!(st, 204);

        let call_body = r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"ping_echo","arguments":{"msg":"hi"}}}"#;
        let (st, _, _) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid_a}\r\nContent-Length: {}\r\n\r\n{call_body}", running.addr, call_body.len()),
        );
        assert_eq!(st, 404);

        let (st, _, body) = raw_http(
            running.addr,
            &format!("POST /mcp HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {token}\r\nMcp-Session-Id: {sid_b}\r\nContent-Length: {}\r\n\r\n{call_body}", running.addr, call_body.len()),
        );
        assert_eq!(st, 200);
        assert!(body.contains("hi"));

        // Stopping removes info_file cleanly
        running.stop();
        assert!(!info_path.exists());
    }
}
