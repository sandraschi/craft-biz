//! Authenticated loopback TCP control channel (`--control`) for live GUI bridging.
//!
//! Protocol contract:
//! - Loopback only (`127.0.0.1:PORT`, or `127.0.0.1:0` ephemeral).
//! - Per-launch 32-byte OS-entropy token written to `port-<PORT>.token` inside
//!   the app's control directory, plus `connection.json` (`port`, `pid`,
//!   `token_file`, `app`, `version`) for zero-flag auto-discovery.
//! - Every client MUST send `{"auth":"<token>"}` as line 1 within 5 seconds;
//!   non-JSON (HTTP smuggling) or bad tokens close the socket immediately.
//! - Max 16 simultaneous connections, 4 MiB line cap.
//! - Side-channel methods (`control.ping`, `control.capabilities`, `control.running`)
//!   answer immediately off the GUI thread; tool/resource/revision requests are
//!   delivered over an `mpsc` queue with a `wake()` callback so the GUI executes
//!   them cleanly on its own frame loop.

use crate::{ct_eq, random_hex};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

pub const MAX_CONNS: usize = 16;
pub const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const REPLY_TIMEOUT: Duration = Duration::from_secs(60);
pub const CONNECTION_FILE: &str = "connection.json";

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
        write_token_file(&token_file, &token)?;

        let record = ConnectionRecord {
            app: app_id.clone(),
            version: app_version.clone(),
            port: local_addr.port(),
            pid: std::process::id(),
            token_file: token_file.clone(),
        };
        let conn_path = control_dir.join(CONNECTION_FILE);
        let rec_bytes = serde_json::to_string_pretty(&record).map_err(|e| e.to_string())? + "\n";
        fs::write(&conn_path, rec_bytes)
            .map_err(|e| format!("write {}: {e}", conn_path.display()))?;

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
                let conn_id = next_conn_id.fetch_add(1, Ordering::SeqCst);
                let live_ref = Arc::clone(&live_conns);
                let tx_ref = tx.clone();
                let wake_ref = Arc::clone(&wake);
                let token_ref = token.clone();
                let meta_ref = Arc::clone(&app_meta);
                let flight_ref = Arc::clone(&in_flight);
                std::thread::spawn(move || {
                    handle_control_conn(
                        stream,
                        conn_id,
                        &token_ref,
                        &meta_ref.0,
                        &meta_ref.1,
                        &tx_ref,
                        wake_ref.as_ref(),
                        &flight_ref,
                    );
                    live_ref.fetch_sub(1, Ordering::SeqCst);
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
    if n == 0 {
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
    if writeln!(
        stream,
        "{{\"ok\":true,\"auth\":\"ok\",\"app\":\"{app_id}\",\"version\":\"{app_version}\"}}"
    )
    .is_err()
    {
        return;
    }
    let _ = stream.flush();
    // Clear short auth timeout for persistent control session.
    let _ = stream.set_read_timeout(None);

    loop {
        let mut line = String::new();
        let read_res = reader
            .by_ref()
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_line(&mut line);
        match read_res {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.len() > MAX_LINE_BYTES {
            let _ = writeln!(stream, "{{\"ok\":false,\"error\":\"line exceeds 4 MiB\"}}");
            break;
        }
        let trimmed = line.trim();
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
                "resources": true,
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

fn write_token_file(path: &Path, token: &str) -> Result<(), String> {
    fs::write(path, token).map_err(|e| format!("write token {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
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

/// Remove `connection.json` (and its token file) if nothing is listening on its port.
pub fn remove_stale_connection(control_dir: &Path) {
    let Some(rec) = read_connection(control_dir) else {
        return;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], rec.port));
    if !probe(addr) {
        let _ = fs::remove_file(control_dir.join(CONNECTION_FILE));
        let _ = fs::remove_file(&rec.token_file);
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
        let _ = stream.set_read_timeout(Some(REPLY_TIMEOUT));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let read_half = stream
            .try_clone()
            .map_err(|e| format!("clone control socket: {e}"))?;
        let mut reader = BufReader::new(read_half);

        let auth_msg = json!({ "auth": token }).to_string();
        writeln!(stream, "{auth_msg}").map_err(|e| format!("send auth: {e}"))?;
        stream.flush().map_err(|e| format!("flush auth: {e}"))?;

        let mut line = String::new();
        reader
            .read_line(&mut line)
            .map_err(|e| format!("read auth reply: {e}"))?;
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

    /// Connect using `connection.json` + its token file in `control_dir`.
    pub fn discover(control_dir: &Path) -> Result<Self, String> {
        let rec = read_connection(control_dir)
            .ok_or_else(|| format!("no live GUI connection file in {}", control_dir.display()))?;
        let token = fs::read_to_string(&rec.token_file)
            .map_err(|e| format!("read control token {}: {e}", rec.token_file.display()))?;
        let addr = SocketAddr::from(([127, 0, 0, 1], rec.port));
        Self::connect(addr, token.trim())
    }

    /// Send one control method call and return its `result` JSON.
    pub fn request(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let msg = json!({ "id": id, "method": method, "params": params }).to_string();
        writeln!(self.writer, "{msg}").map_err(|e| format!("write {method}: {e}"))?;
        self.writer
            .flush()
            .map_err(|e| format!("flush {method}: {e}"))?;

        let mut line = String::new();
        let n = self
            .reader
            .read_line(&mut line)
            .map_err(|e| format!("GUI did not answer `{method}` (may have closed): {e}"))?;
        if n == 0 {
            return Err(format!("GUI closed connection during `{method}`"));
        }
        let reply: Value = serde_json::from_str(line.trim())
            .map_err(|e| format!("invalid JSON reply for `{method}`: {e}"))?;
        if reply["ok"].as_bool() == Some(true) {
            Ok(reply["result"].clone())
        } else {
            Err(reply["error"]
                .as_str()
                .unwrap_or("control call failed")
                .to_string())
        }
    }
}
