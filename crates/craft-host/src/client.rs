//! How a craft's UI, CLI and MCP talk to the data: locally or through a host.
//!
//! Both sinks give the same results for the same calls, so a craft writes its
//! screens once against [`CommandSink`] and `--server <url>` only swaps the sink.

use crate::app::{parse_conflict, Conflict, HostApp};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::client_sign_in::{direct, private_base, Failure};
pub use crate::client_sign_in::{join, sign_in, sign_out, JoinFailure, SignInFailure};

#[derive(Debug, Clone, PartialEq)]
pub enum SinkError {
    /// Missing, unknown, rotated or disabled token.
    Unauthorized,
    /// The role does not allow this call.
    Forbidden,
    /// The record changed since it was read.
    Conflict(Conflict),
    /// The host cannot be reached and has not seen the call. The UI goes
    /// read-only.
    Offline(String),
    /// The call was sent and no answer came: it may or may not have been
    /// carried out. Read the current state; do not send it again unasked.
    Unknown(String),
    /// The tool refused the call (bad input, unknown tool, business rule).
    Tool(String),
    /// Anything else: malformed reply, host-side failure.
    Protocol(String),
}

impl std::fmt::Display for SinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SinkError::Unauthorized => write!(
                f,
                "not signed in to the host (token missing or no longer valid)"
            ),
            SinkError::Forbidden => write!(f, "your role does not allow this"),
            SinkError::Conflict(c) => write!(f, "changed by {}, reload", c.changed_by),
            SinkError::Offline(e) => write!(f, "host not reachable: {e}"),
            SinkError::Unknown(e) => write!(
                f,
                "no answer from the host, the change may or may not be saved: {e}"
            ),
            SinkError::Tool(e) => write!(f, "{e}"),
            SinkError::Protocol(e) => write!(f, "host error: {e}"),
        }
    }
}

impl std::error::Error for SinkError {}

pub trait CommandSink {
    fn call(&mut self, tool: &str, args: &Value) -> Result<Value, SinkError>;
    /// History newer than `since` and the last id seen. Remote sinks wait up to
    /// `wait_s` seconds for something new; the local sink answers at once.
    fn events_since(&mut self, since: i64, wait_s: u64) -> Result<(Vec<Value>, i64), SinkError>;
    fn is_remote(&self) -> bool;
    /// `local` or the host URL, for status bars.
    fn label(&self) -> String;
}

/// Direct calls into the craft, as one actor. The default mode.
pub struct LocalSink<A: HostApp> {
    pub app: A,
    pub actor: String,
}

fn map_tool_err(e: String) -> SinkError {
    match parse_conflict(&e) {
        Some(c) => SinkError::Conflict(c),
        None => SinkError::Tool(e),
    }
}

fn last_id(events: &[Value], since: i64) -> i64 {
    events
        .iter()
        .filter_map(|e| e["id"].as_i64())
        .max()
        .unwrap_or(since)
}

impl<A: HostApp> CommandSink for LocalSink<A> {
    fn call(&mut self, tool: &str, args: &Value) -> Result<Value, SinkError> {
        let tool = craft_biz::mcp::normalize_tool_name(tool);
        self.app
            .call(&self.actor, &tool, args)
            .map_err(map_tool_err)
    }

    fn events_since(&mut self, since: i64, _wait_s: u64) -> Result<(Vec<Value>, i64), SinkError> {
        let evs = self
            .app
            .events_since(since, crate::server::EVENTS_PAGE)
            .map_err(SinkError::Tool)?;
        let last = last_id(&evs, since);
        Ok((evs, last))
    }

    fn is_remote(&self) -> bool {
        false
    }

    fn label(&self) -> String {
        "local".into()
    }
}

/// Calls through a craft-host over HTTP.
pub struct RemoteSink {
    /// As the user gave it, for the status bar.
    label: String,
    base: String,
    token: String,
    agent: ureq::Agent,
}

/// The body of a call, which notes when it is taken for sending.
struct Watched {
    data: std::io::Cursor<Vec<u8>>,
    taken: Arc<AtomicBool>,
}

impl std::io::Read for Watched {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.taken.store(true, Ordering::Relaxed);
        self.data.read(buf)
    }
}

/// Send a call. [`SinkError::Offline`] when the host cannot have got it,
/// [`SinkError::Unknown`] when it may have.
pub(crate) fn send_json(
    req: ureq::RequestBuilder<ureq::typestate::WithBody>,
    body: &Value,
) -> Result<ureq::http::Response<ureq::Body>, SinkError> {
    let data = body.to_string().into_bytes();
    let taken = Arc::new(AtomicBool::new(false));
    let req = req
        .header("Content-Type", "application/json")
        .header("Content-Length", data.len());
    let body = Watched {
        data: std::io::Cursor::new(data),
        taken: taken.clone(),
    };
    req.send(ureq::SendBody::from_owned_reader(body))
        .map_err(|e| {
            if taken.load(Ordering::Relaxed) {
                SinkError::Unknown(e.to_string())
            } else {
                SinkError::Offline(e.to_string())
            }
        })
}

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

impl RemoteSink {
    /// `token` is a user's token or the session key of a signed-in person. A
    /// session key is only sent over https, on this PC or inside Tailscale.
    pub fn new(base_url: &str, token: &str) -> Result<Self, SinkError> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        if !(base.starts_with("http://") || base.starts_with("https://")) {
            return Err(SinkError::Protocol(format!(
                "host URL must start with http:// or https://, got {base_url:?}"
            )));
        }
        let label = base.clone();
        let (base, config) = if token.starts_with(crate::people::SESSION_PREFIX) {
            let base = private_base(&base).map_err(|e| match e {
                Failure::Offline(e) => SinkError::Offline(e),
                Failure::Other(e) => SinkError::Protocol(e),
            })?;
            let config = direct(&base);
            (base, config)
        } else {
            (base, ureq::Agent::config_builder())
        };
        let agent: ureq::Agent = config
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .build()
            .into();
        Ok(RemoteSink {
            label,
            base,
            token: token.to_string(),
            agent,
        })
    }

    fn auth(&self) -> String {
        format!("Bearer {}", self.token)
    }
}

fn decode(mut resp: ureq::http::Response<ureq::Body>) -> Result<Value, SinkError> {
    let status = resp.status().as_u16();
    let body: Value = resp.body_mut().read_json().or_else(|e| match status {
        // Done, but the answer broke off: not the same as an empty result.
        200 => Err(SinkError::Unknown(e.to_string())),
        _ => Ok(json!({ "error": format!("HTTP {status}") })),
    })?;
    let error = || {
        body["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {status}"))
    };
    match status {
        200 => Ok(body),
        401 => Err(SinkError::Unauthorized),
        403 => Err(SinkError::Forbidden),
        409 => {
            let c = &body["conflict"];
            Err(SinkError::Conflict(Conflict {
                current: c["current"].clone(),
                changed_by: c["changed_by"].as_str().unwrap_or("").to_string(),
            }))
        }
        404 | 422 => Err(SinkError::Tool(error())),
        _ => Err(SinkError::Protocol(error())),
    }
}

impl CommandSink for RemoteSink {
    fn call(&mut self, tool: &str, args: &Value) -> Result<Value, SinkError> {
        let req = self
            .agent
            .post(format!("{}/cmd", self.base))
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .build()
            .header("Authorization", self.auth());
        let resp = send_json(req, &json!({ "tool": tool, "args": args }))?;
        let body = decode(resp)?;
        Ok(body.get("result").cloned().unwrap_or(Value::Null))
    }

    fn events_since(&mut self, since: i64, wait_s: u64) -> Result<(Vec<Value>, i64), SinkError> {
        let wait_s = wait_s.min(crate::server::MAX_WAIT_S);
        let resp = self
            .agent
            .get(format!("{}/events", self.base))
            .config()
            .timeout_global(Some(Duration::from_secs(wait_s + 5)))
            .build()
            .query("since", since.to_string())
            .query("wait", wait_s.to_string())
            .header("Authorization", self.auth())
            .call()
            .map_err(|e| SinkError::Offline(e.to_string()))?;
        let body = decode(resp).map_err(|e| match e {
            // Reading changes nothing, so there is nothing to be unsure of.
            SinkError::Unknown(e) => SinkError::Offline(e),
            other => other,
        })?;
        let evs = body["events"].as_array().cloned().unwrap_or_default();
        let last = body["last_id"].as_i64().unwrap_or(since);
        Ok((evs, last))
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn label(&self) -> String {
        self.label.clone()
    }
}
