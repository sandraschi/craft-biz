//! Authenticated loopback TCP control channel (`--control`) for live GUI bridging.
//!
//! Protocol contract:
//! - Loopback only (`127.0.0.1:PORT`, or `127.0.0.1:0` ephemeral).
//! - Per-launch 32-byte OS-entropy token written atomically (mode `0o600` on Unix)
//!   to `port-<PORT>.token` inside the app's control directory, plus atomic
//!   `connection.json` (`port`, `pid`, `token_file`, `app`, `version`) for
//!   zero-flag auto-discovery.
//! - Discovery strictly confines `token_file` inside `control_dir` (refuses
//!   path traversal and symlinks).
//! - Every client MUST send `{"auth":"<token>"}` as line 1 within 5 seconds;
//!   non-JSON (HTTP smuggling) or bad tokens close the socket immediately.
//! - Max 16 simultaneous connections (RAII guarded), 4 MiB line cap, graceful
//!   shutdown of idle handler threads on `stop()`.
//! - Side-channel methods (`control.ping`, `control.capabilities`, `control.running`)
//!   answer immediately off the GUI thread; tool/revision requests are delivered
//!   over an `mpsc` queue with a `wake()` callback so the GUI executes them
//!   cleanly on its own frame loop.

use crate::{ct_eq, random_hex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const MAX_CONNS: usize = 16;
pub const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);
const CLIENT_READ_TIMEOUT: Duration = Duration::from_secs(65);
const IDLE_POLL_TIMEOUT: Duration = Duration::from_secs(1);
pub const CONNECTION_FILE: &str = "connection.json";

/// Typed error returned by [`ControlClient::request`], separating transport
/// disconnects from application-level tool failures returned by the live GUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlError {
    /// Socket I/O error, EOF, timeout, or invalid framing (connection is dead).
    Transport(String),
    /// The live GUI executed/rejected the call cleanly (connection stays healthy).
    App(String),
}

impl ControlError {
    pub fn into_string(self) -> String {
        match self {
            Self::Transport(s) | Self::App(s) => s,
        }
    }
}

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transport(s) | Self::App(s) => f.write_str(s),
        }
    }
}

impl std::error::Error for ControlError {}

/// Discovery record written while a GUI app is listening for AI agents.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectionRecord {
    pub app: String,
    pub version: String,
    pub port: u16,
    pub pid: u32,
    pub token_file: PathBuf,
}

/// One validated control request delivered to the GUI thread.
pub struct ControlRequest {
    pub id: Value,
    pub method: String,
    pub params: Value,
    respond: Sender<Result<Value, String>>,
}

impl ControlRequest {
    pub fn answer(self, result: Result<Value, String>) {
        let _ = self.respond.send(result);
    }
}

type InFlightEntry = (u64, Instant, Value, String);
type InFlightList = Arc<Mutex<Vec<InFlightEntry>>>;

#[derive(Debug, Clone, Serialize)]
struct InFlight {
    connection: u64,
    id: Value,
    method: String,
    started_ms: u64,
}

struct LiveConnGuard {
    counter: Arc<AtomicUsize>,
}

impl Drop for LiveConnGuard {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Live GUI control server handle; stops listening and cleans up its discovery
/// and token files when stopped or dropped.
pub struct ControlServer {
    pub addr: SocketAddr,
    pub control_dir: PathBuf,
    pub token_file: PathBuf,
    app_id: String,
    rx: Receiver<ControlRequest>,
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl ControlServer {
    /// Start listening on `127.0.0.1:<port>` (pass `0` for an ephemeral port),
    /// write the per-launch token + `connection.json`, and invoke `wake()` whenever
    /// a request arrives for the GUI frame loop.
    pub fn start(
        app_id: impl Into<String>,
        app_version: impl Into<String>,
        control_dir: PathBuf,
        port: u16,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let app_id = app_id.into();
        let app_version = app_version.into();
        fs::create_dir_all(&control_dir)
            .map_err(|e| format!("create control dir {}: {e}", control_dir.display()))?;
        remove_stale_connection(&control_dir);

        let bind_addr: SocketAddr = format!("127.0.0.1:{port}")
            .parse()
            .map_err(|e| format!("bad control port {port}: {e}"))?;
        let listener = TcpListener::bind(bind_addr)
            .map_err(|e| format!("bind control channel {bind_addr}: {e}"))?;
        let local_addr = listener
            .local_addr()
            .map_err(|e| format!("local_addr: {e}"))?;

        let token = random_hex(32)?;
        let token_file = control_dir.join(format!("port-{}.token", local_addr.port()));
        write_private_atomic(&token_file, token.as_bytes())?;

        let record = ConnectionRecord {
            app: app_id.clone(),
            version: app_version.clone(),
            port: local_addr.port(),
            pid: std::process::id(),
            token_file: token_file.clone(),
        };
        let conn_path = control_dir.join(CONNECTION_FILE);
        let rec_bytes = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())? + "\n";
        write_private_atomic(&conn_path, rec_bytes.as_bytes())?;

        let (tx, rx) = mpsc::channel::<ControlRequest>();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_loop = Arc::clone(&stop);
        let live_conns = Arc::new(AtomicUsize::new(0));
        let next_conn_id = Arc::new(AtomicU64::new(1));
        let in_flight: InFlightList = Arc::new(Mutex::new(Vec::new()));
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);

        let app_meta = Arc::new((app_id.clone(), app_version));
        let join = std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stop_loop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else {
                    continue;
                };
                if live_conns.fetch_add(1, Ordering::SeqCst) >= MAX_CONNS {
                    live_conns.fetch_sub(1, Ordering::SeqCst);
                    let mut s = stream;
                    let _ = writeln!(
                        s,
                        "{{\"ok\":false,\"error\":\"too many connections (max {MAX_CONNS})\"}}"
                    );
                    continue;
                }
                let guard = LiveConnGuard {
                    counter: Arc::clone(&live_conns),
                };
                let conn_id = next_conn_id.fetch_add(1, Ordering::SeqCst);
                let tx_ref = tx.clone();
                let wake_ref = Arc::clone(&wake);
                let token_ref = token.clone();
                let meta_ref = Arc::clone(&app_meta);
                let flight_ref = Arc::clone(&in_flight);
                let stop_conn = Arc::clone(&stop_loop);
                std::thread::spawn(move || {
                    let _guard = guard;
                    handle_control_conn(
                        stream,
                        conn_id,
                        &token_ref,
                        &meta_ref.0,
                        &meta_ref.1,
                        &tx_ref,
                        wake_ref.as_ref(),
                        &flight_ref,
                        &stop_conn,
                    );
                });
            }
        });

        Ok(Self {
            addr: local_addr,
            control_dir,
            token_file,
            app_id,
            rx,
            stop,
            join: Some(join),
        })
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn port(&self) -> u16 {
        self.addr.port()
    }

    /// Non-blocking drain of all waiting requests for the GUI thread to execute.
    pub fn poll_requests(&self) -> Vec<ControlRequest> {
        let mut out = Vec::new();
        while let Ok(req) = self.rx.try_recv() {
            out.push(req);
        }
        out
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect_timeout(&self.addr, Duration::from_millis(80));
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
        let _ = fs::remove_file(&self.token_file);
        remove_connection_if_mine(&self.control_dir, std::process::id(), self.addr.port());
    }
}

impl Drop for ControlServer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_control_conn(
    mut stream: TcpStream,
    conn_id: u64,
    expected_token: &str,
    app_id: &str,
    app_version: &str,
    tx: &Sender<ControlRequest>,
    wake: &(dyn Fn() + Send + Sync),
    in_flight: &Mutex<Vec<InFlightEntry>>,
    stop: &AtomicBool,
) {
    let _ = stream.set_read_timeout(Some(AUTH_TIMEOUT));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_half);

    // Line 1 MUST authenticate with `{"auth":"<token>"}`.
    let mut auth_line = String::new();
    let n = reader
        .by_ref()
        .take(2048)
        .read_line(&mut auth_line)
        .unwrap_or(0);
    if n == 0 || !auth_line.ends_with('\n') {
        return;
    }
    let authed = serde_json::from_str::<Value>(auth_line.trim())
        .ok()
        .and_then(|v| v.get("auth").and_then(Value::as_str).map(str::to_string))
        .is_some_and(|tok| ct_eq(&tok, expected_token));
    if !authed {
        let _ = writeln!(stream, "{{\"ok\":false,\"error\":\"token required\"}}");
        let _ = stream.flush();
        return;
    }
    let auth_ok = json!({
        "ok": true,
        "auth": "ok",
        "app": app_id,
        "version": app_version,
    });
    if writeln!(stream, "{auth_ok}").is_err() || stream.flush().is_err() {
        return;
    }
    // Use periodic read timeout so server stop() tears down idle sessions cleanly.
    let _ = stream.set_read_timeout(Some(IDLE_POLL_TIMEOUT));

    let mut line = String::new();
    loop {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let budget = (MAX_LINE_BYTES + 1).saturating_sub(line.len()) as u64;
        if budget == 0 {
            let _ = writeln!(stream, "{{\"ok\":false,\"error\":\"line exceeds 4 MiB\"}}");
            break;
        }
        match reader.by_ref().take(budget).read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {
                if line.len() > MAX_LINE_BYTES {
                    let _ = writeln!(stream, "{{\"ok\":false,\"error\":\"line exceeds 4 MiB\"}}");
                    break;
                }
                if !line.ends_with('\n') {
                    continue;
                }
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                continue;
            }
            Err(_) => break,
        }

        let current = std::mem::take(&mut line);
        let trimmed = current.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req_val) = serde_json::from_str::<Value>(trimmed) else {
            // Non-JSON (e.g. HTTP request smuggling) closes immediately.
            let _ = writeln!(stream, "{{\"ok\":false,\"error\":\"not JSON; closing\"}}");
            break;
        };
        let Some(method) = req_val.get("method").and_then(Value::as_str) else {
            let _ = writeln!(
                stream,
                "{{\"ok\":false,\"error\":\"missing method; closing\"}}"
            );
            break;
        };
        let id = req_val.get("id").cloned().unwrap_or(Value::Null);
        let params = req_val.get("params").cloned().unwrap_or(Value::Null);

        let reply_val = match method {
            "control.ping" => Ok(json!({ "pong": true, "app": app_id, "version": app_version })),
            "control.capabilities" => Ok(json!({
                "app": app_id,
                "version": app_version,
                "protocol": 1,
                "tools": true,
                "resources": false,
                "revision": true,
                "running": true
            })),
            "control.running" => {
                let now = Instant::now();
                let list: Vec<InFlight> = in_flight
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .iter()
                    .map(|(cid, started, rid, m)| InFlight {
                        connection: *cid,
                        id: rid.clone(),
                        method: m.clone(),
                        started_ms: now.duration_since(*started).as_millis() as u64,
                    })
                    .collect();
                Ok(json!({ "running": list }))
            }
            _ => {
                let started = Instant::now();
                {
                    let mut guard = in_flight.lock().unwrap_or_else(PoisonError::into_inner);
                    guard.push((conn_id, started, id.clone(), method.to_string()));
                }
                let (rtx, rrx) = mpsc::channel();
                let send_ok = tx
                    .send(ControlRequest {
                        id: id.clone(),
                        method: method.to_string(),
                        params,
                        respond: rtx,
                    })
                    .is_ok();
                let res = if !send_ok {
                    Err("GUI control channel closed".into())
                } else {
                    wake();
                    rrx.recv_timeout(REPLY_TIMEOUT).unwrap_or_else(|_| {
                        Err("still running: GUI did not answer within 60s".into())
                    })
                };
                {
                    let mut guard = in_flight.lock().unwrap_or_else(PoisonError::into_inner);
                    if let Some(pos) = guard
                        .iter()
                        .position(|(c, _, rid, _)| *c == conn_id && *rid == id)
                    {
                        guard.remove(pos);
                    }
                }
                res
            }
        };

        let wire = match reply_val {
            Ok(result) => json!({ "id": id, "ok": true, "result": result }),
            Err(err) => json!({ "id": id, "ok": false, "error": err }),
        };
        if writeln!(stream, "{wire}").is_err() || stream.flush().is_err() {
            break;
        }
    }
}

fn write_private_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("control");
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

/// Validate that a `token_file` path from `connection.json` is a regular
/// (non-symlink) direct child of `control_dir` with no traversal segments.
fn safe_token_path(control_dir: &Path, candidate: &Path) -> Option<PathBuf> {
    if candidate.components().any(|c| c == Component::ParentDir) {
        return None;
    }
    let meta = fs::symlink_metadata(candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let canon_dir = fs::canonicalize(control_dir).ok()?;
    let canon_tok = fs::canonicalize(candidate).ok()?;
    if canon_tok.parent() != Some(canon_dir.as_path()) {
        return None;
    }
    Some(canon_tok)
}

/// Read the active `connection.json` in `control_dir`, if present and valid.
pub fn read_connection(control_dir: &Path) -> Option<ConnectionRecord> {
    let text = fs::read_to_string(control_dir.join(CONNECTION_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// Probe whether `addr` is actively accepting TCP connections.
pub fn probe(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, Duration::from_millis(200)).is_ok()
}

/// Remove `connection.json` (and its confined token file) if nothing is listening on its port.
pub fn remove_stale_connection(control_dir: &Path) {
    let Some(rec) = read_connection(control_dir) else {
        return;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], rec.port));
    if !probe(addr) {
        let _ = fs::remove_file(control_dir.join(CONNECTION_FILE));
        if let Some(tok_path) = safe_token_path(control_dir, &rec.token_file) {
            let _ = fs::remove_file(tok_path);
        }
    }
}

fn remove_connection_if_mine(control_dir: &Path, pid: u32, port: u16) {
    if let Some(rec) = read_connection(control_dir) {
        if rec.pid == pid && rec.port == port {
            let _ = fs::remove_file(control_dir.join(CONNECTION_FILE));
        }
    }
}

/// Synchronous authenticated client for a running [`ControlServer`].
pub struct ControlClient {
    pub addr: SocketAddr,
    pub app: String,
    pub version: String,
    writer: TcpStream,
    reader: BufReader<TcpStream>,
    next_id: u64,
}

impl ControlClient {
    /// Connect to `addr` and authenticate with `token`.
    pub fn connect(addr: SocketAddr, token: &str) -> Result<Self, String> {
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(400))
            .map_err(|e| format!("cannot reach GUI control channel at {addr}: {e}"))?;
        let _ = stream.set_read_timeout(Some(CLIENT_READ_TIMEOUT));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let read_half = stream
            .try_clone()
            .map_err(|e| format!("clone control socket: {e}"))?;
        let mut reader = BufReader::new(read_half);

        let auth_msg = json!({ "auth": token }).to_string();
        writeln!(stream, "{auth_msg}").map_err(|e| format!("send auth: {e}"))?;
        stream.flush().map_err(|e| format!("flush auth: {e}"))?;

        let mut line = String::new();
        let n = reader
            .by_ref()
            .take(4096)
            .read_line(&mut line)
            .map_err(|e| format!("read auth reply: {e}"))?;
        if n == 0 || !line.ends_with('\n') {
            return Err(format!("truncated or oversized auth reply from {addr}"));
        }
        let reply: Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("invalid auth reply from {addr}: {e}"))?;
        if reply["ok"].as_bool() != Some(true) {
            let err = reply["error"].as_str().unwrap_or("authentication failed");
            return Err(format!("control auth refused at {addr}: {err}"));
        }
        Ok(Self {
            addr,
            app: reply["app"].as_str().unwrap_or("craft").to_string(),
            version: reply["version"].as_str().unwrap_or("0.0.0").to_string(),
            writer: stream,
            reader,
            next_id: 1,
        })
    }

    /// Connect using `connection.json` + its confined token file in `control_dir`.
    pub fn discover(control_dir: &Path) -> Result<Self, String> {
        let rec = read_connection(control_dir)
            .ok_or_else(|| format!("no live GUI connection file in {}", control_dir.display()))?;
        let tok_path = safe_token_path(control_dir, &rec.token_file).ok_or_else(|| {
            format!(
                "refused unsafe control token path outside {}",
                control_dir.display()
            )
        })?;
        let token = fs::read_to_string(&tok_path)
            .map_err(|e| format!("read control token {}: {e}", tok_path.display()))?;
        let addr = SocketAddr::from(([127, 0, 0, 1], rec.port));
        Self::connect(addr, token.trim())
    }

    /// Send one control method call and return its `result` JSON.
    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, ControlError> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        writeln!(self.writer, "{msg}")
            .map_err(|e| ControlError::Transport(format!("write {method}: {e}")))?;
        self.writer
            .flush()
            .map_err(|e| ControlError::Transport(format!("flush {method}: {e}")))?;

        let mut line = String::new();
        let n = self
            .reader
            .by_ref()
            .take((MAX_LINE_BYTES as u64) + 1)
            .read_line(&mut line)
            .map_err(|e| {
                ControlError::Transport(format!(
                    "GUI did not answer `{method}` (may have closed): {e}"
                ))
            })?;
        if n == 0 {
            return Err(ControlError::Transport(format!(
                "GUI closed connection during `{method}`"
            )));
        }
        if line.len() > MAX_LINE_BYTES || !line.ends_with('\n') {
            return Err(ControlError::Transport(format!(
                "oversized or truncated control reply for `{method}`"
            )));
        }
        let reply: Value = serde_json::from_str(line.trim()).map_err(|e| {
            ControlError::Transport(format!("invalid JSON reply for `{method}`: {e}"))
        })?;
        if reply["ok"].as_bool() == Some(true) {
            Ok(reply["result"].clone())
        } else {
            Err(ControlError::App(
                reply["error"]
                    .as_str()
                    .unwrap_or("control call failed")
                    .to_string(),
            ))
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn stale_cleanup_and_discover_refuse_external_token_file() {
        let root = std::env::temp_dir().join(format!("craft-ctrl-safe-{}", std::process::id()));
        let ctrl_dir = root.join("control");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&ctrl_dir).unwrap();

        let outside = root.join("victim.txt");
        fs::write(&outside, "secret-victim").unwrap();

        let fake_rec = ConnectionRecord {
            app: "evil".into(),
            version: "0.1.0".into(),
            port: 1, // nothing listening
            pid: 999_999,
            token_file: outside.clone(),
        };
        fs::write(
            ctrl_dir.join(CONNECTION_FILE),
            serde_json::to_string(&fake_rec).unwrap(),
        )
        .unwrap();

        // discover refuses token file outside control_dir
        assert!(ControlClient::discover(&ctrl_dir).is_err());

        // remove_stale_connection removes connection.json but NEVER deletes outside file!
        remove_stale_connection(&ctrl_dir);
        assert!(outside.exists());
        assert!(!ctrl_dir.join(CONNECTION_FILE).exists());

        let _ = fs::remove_dir_all(&root);
    }
}
