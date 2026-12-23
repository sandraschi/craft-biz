//! How a craft's UI, CLI and MCP talk to the data: locally or through a host.
//!
//! Both sinks give the same results for the same calls, so a craft writes its
//! screens once against [`CommandSink`] and `--server <url>` only swaps the sink.

use crate::app::{parse_conflict, Conflict, HostApp};
use serde_json::{json, Value};
use std::time::Duration;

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
    base: String,
    token: String,
    agent: ureq::Agent,
}

/// Whether a failed call can have reached the host.
pub(crate) fn send_error(e: ureq::Error) -> SinkError {
    use std::io::ErrorKind;
    use ureq::{Error, Timeout};
    let never_sent = match &e {
        Error::HostNotFound | Error::ConnectionFailed | Error::BadUri(_) | Error::Tls(_) => true,
        Error::Timeout(t) => matches!(t, Timeout::Resolve | Timeout::Connect),
        Error::Io(io) => io.kind() == ErrorKind::ConnectionRefused,
        _ => false,
    };
    if never_sent {
        SinkError::Offline(e.to_string())
    } else {
        SinkError::Unknown(e.to_string())
    }
}

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

impl RemoteSink {
    pub fn new(base_url: &str, token: &str) -> Result<Self, SinkError> {
        let base = base_url.trim().trim_end_matches('/').to_string();
        if !(base.starts_with("http://") || base.starts_with("https://")) {
            return Err(SinkError::Protocol(format!(
                "host URL must start with http:// or https://, got {base_url:?}"
            )));
        }
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .build()
            .into();
        Ok(RemoteSink {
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
    let body: Value = resp
        .body_mut()
        .read_json()
        .unwrap_or_else(|_| json!({ "error": format!("HTTP {status}") }));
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
        let resp = self
            .agent
            .post(format!("{}/cmd", self.base))
            .config()
            .timeout_global(Some(CALL_TIMEOUT))
            .build()
            .header("Authorization", self.auth())
            .send_json(json!({ "tool": tool, "args": args }))
            .map_err(send_error)?;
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
        let body = decode(resp)?;
        let evs = body["events"].as_array().cloned().unwrap_or_default();
        let last = body["last_id"].as_i64().unwrap_or(since);
        Ok((evs, last))
    }

    fn is_remote(&self) -> bool {
        true
    }

    fn label(&self) -> String {
        self.base.clone()
    }
}
