//! The client side of people sign-in. The session key a sign-in returns is
//! the token for [`crate::client::RemoteSink`].

use crate::client::{send_error, SinkError, CONNECT_TIMEOUT};
use crate::net::check_private_bind;
use crate::people::{Joined, Session};
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::net::ToSocketAddrs;
use std::time::Duration;

/// Hashing the password takes a moment, and others may be ahead.
const TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JoinFailure {
    #[error(
        "this invitation is not valid: it was used, is older than a day or has a typing error"
    )]
    InvalidCode,
    /// The password or device name; the invitation is still valid.
    #[error("{0}")]
    NotAccepted(String),
    #[error("server not reachable: {0}")]
    Offline(String),
    #[error("{0}")]
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignInFailure {
    #[error("name, password or device is not right")]
    Refused,
    #[error("an owner has to approve this device first")]
    DeviceWaiting,
    #[error("too many wrong passwords; blocked until {until}")]
    Blocked { until: DateTime<Utc> },
    #[error("server not reachable: {0}")]
    Offline(String),
    #[error("{0}")]
    Other(String),
}

enum Failure {
    Offline(String),
    Other(String),
}

impl From<Failure> for JoinFailure {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Offline(e) => JoinFailure::Offline(e),
            Failure::Other(e) => JoinFailure::Other(e),
        }
    }
}

impl From<Failure> for SignInFailure {
    fn from(f: Failure) -> Self {
        match f {
            Failure::Offline(e) => SignInFailure::Offline(e),
            Failure::Other(e) => SignInFailure::Other(e),
        }
    }
}

/// `http://` is fine on this PC and inside Tailscale, which encrypts. Over
/// any other network a password would be readable on the way.
fn check_route(url: &str) -> Result<(), Failure> {
    let uri: ureq::http::Uri = url
        .parse()
        .map_err(|_| Failure::Other(format!("{url:?} is not a server address")))?;
    let host = uri.host().unwrap_or_default();
    match uri.scheme_str() {
        Some("https") if !host.is_empty() => return Ok(()),
        Some("http") if !host.is_empty() => {}
        _ => {
            return Err(Failure::Other(
                "the server address must start with http:// or https://".into(),
            ))
        }
    }
    let bare = host.trim_start_matches('[').trim_end_matches(']');
    let addresses = (bare, uri.port_u16().unwrap_or(80))
        .to_socket_addrs()
        .map_err(|e| Failure::Offline(e.to_string()))?;
    for a in addresses {
        check_private_bind(a).map_err(|_| {
            Failure::Other(format!(
                "{host} is not a Tailscale address and the connection is not encrypted, so the password was not sent"
            ))
        })?;
    }
    Ok(())
}

fn post(
    url: &str,
    route: &str,
    token: Option<&str>,
    body: &Value,
) -> Result<(u16, Value), Failure> {
    let base = url.trim().trim_end_matches('/');
    check_route(base)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_global(Some(TIMEOUT))
        .build()
        .into();
    let mut req = agent.post(format!("{base}{route}"));
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let mut resp = req.send_json(body).map_err(|e| match send_error(e) {
        SinkError::Offline(e) => Failure::Offline(e),
        other => Failure::Other(other.to_string()),
    })?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_json().unwrap_or(Value::Null);
    Ok((status, body))
}

fn other(status: u16, body: &Value) -> Failure {
    match status {
        404 => Failure::Other("this server has no sign-in for people".into()),
        _ => Failure::Other(
            body["error"]
                .as_str()
                .map_or_else(|| format!("HTTP {status}"), str::to_string),
        ),
    }
}

fn text(body: &Value, key: &str) -> Result<String, Failure> {
    body[key]
        .as_str()
        .map(str::to_string)
        .ok_or_else(|| Failure::Other("the server's answer is not complete".into()))
}

/// Use an invitation. Keep `device_key` in the credential store
/// ([`crate::tokens::save_token`]).
pub fn join(
    url: &str,
    code: &str,
    password: &str,
    device_name: &str,
) -> Result<Joined, JoinFailure> {
    let body = json!({ "code": code, "password": password, "device": device_name });
    let (status, body) = post(url, "/join", None, &body)?;
    match (status, body["reason"].as_str()) {
        (200, _) => Ok(Joined {
            name: text(&body, "name")?,
            device_key: text(&body, "device_key")?,
            approved: body["approved"] == true,
        }),
        (_, Some("invalid_code")) => Err(JoinFailure::InvalidCode),
        (_, Some("not_accepted")) => Err(JoinFailure::NotAccepted(text(&body, "error")?)),
        _ => Err(other(status, &body).into()),
    }
}

pub fn sign_in(
    url: &str,
    name: &str,
    password: &str,
    device_key: &str,
) -> Result<Session, SignInFailure> {
    let body = json!({ "name": name, "password": password, "device_key": device_key });
    let (status, body) = post(url, "/sign-in", None, &body)?;
    let when = |key: &str| -> Result<DateTime<Utc>, Failure> {
        text(&body, key)?
            .parse()
            .map_err(|_| Failure::Other("the server's answer has no valid time".into()))
    };
    match (status, body["reason"].as_str()) {
        (200, _) => Ok(Session {
            key: text(&body, "session")?,
            expires: when("expires")?,
            role: text(&body, "role")?,
        }),
        (_, Some("refused")) => Err(SignInFailure::Refused),
        (_, Some("device_waiting")) => Err(SignInFailure::DeviceWaiting),
        (_, Some("blocked")) => Err(SignInFailure::Blocked {
            until: when("until")?,
        }),
        _ => Err(other(status, &body).into()),
    }
}

pub fn sign_out(url: &str, session_key: &str) -> Result<(), SignInFailure> {
    match post(url, "/sign-out", Some(session_key), &json!({}))? {
        (200, _) => Ok(()),
        (status, body) => Err(other(status, &body).into()),
    }
}
