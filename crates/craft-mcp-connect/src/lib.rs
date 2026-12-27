//! Loopback-only MCP Streamable HTTP (`--http`) and authenticated live GUI
//! control bridge (`--control` / `--connect` / Auto) for fleet craft apps.
//!
//! Zero async runtime or web framework bloat: built on `std::net` + `getrandom`
//! + `serde_json` so every craft app (CLI, MCP, or egui desktop) can link it
//!   with minimal compile time and `#![forbid(unsafe_code)]`.
#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::todo,
    clippy::unimplemented
)]

pub mod bridge;
pub mod control;
pub mod http;

use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::PathBuf;

/// Generate `byte_len` OS-entropy random bytes encoded as lowercase hex.
pub fn random_hex(byte_len: usize) -> Result<String, String> {
    let mut buf = vec![0u8; byte_len];
    getrandom::fill(&mut buf).map_err(|e| format!("OS RNG failure: {e}"))?;
    Ok(hex::encode(buf))
}

/// Constant-time string comparison (prevents timing leaks on Bearer/control tokens).
pub fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Parse and enforce a strictly loopback socket address (`127.0.0.1:PORT`,
/// `[::1]:PORT`, or `localhost:PORT`). Non-loopback binds (`0.0.0.0`, `[::]`,
/// LAN IPs) are refused before any socket opens.
pub fn parse_loopback_addr(raw: &str) -> Result<SocketAddr, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("bind address must not be empty".into());
    }
    if let Ok(sa) = trimmed.parse::<SocketAddr>() {
        if sa.ip().is_loopback() {
            return Ok(sa);
        }
        return Err(format!(
            "refused non-loopback bind address `{trimmed}` (only 127.0.0.1, [::1], or localhost allowed)"
        ));
    }
    let (host, port_str) = trimmed
        .rsplit_once(':')
        .ok_or_else(|| format!("expected HOST:PORT, got `{trimmed}`"))?;
    if !host.eq_ignore_ascii_case("localhost") {
        return Err(format!(
            "refused non-loopback host `{host}` (only 127.0.0.1, [::1], or localhost allowed)"
        ));
    }
    let port: u16 = port_str
        .parse()
        .map_err(|_| format!("invalid port in `{trimmed}`"))?;
    let resolved = ("127.0.0.1", port)
        .to_socket_addrs()
        .map_err(|e| format!("resolve `{trimmed}`: {e}"))?
        .find(|sa| sa.ip().is_loopback())
        .ok_or_else(|| format!("could not resolve loopback address for `{trimmed}`"))?;
    Ok(resolved)
}

/// True if an HTTP `Host` or `Origin` header value names a loopback host.
pub fn is_loopback_host_header(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Strip scheme for Origin headers (`http://127.0.0.1:8765`).
    let without_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    // Strip optional path.
    let authority = without_scheme.split('/').next().unwrap_or("");
    let host = if let Some(rest) = authority.strip_prefix('[') {
        rest.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Default per-user control directory for an app (`%LOCALAPPDATA%\<app>\control` on Windows).
pub fn default_control_dir(app_id: &str) -> Option<PathBuf> {
    if let Some(lad) = std::env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(lad).join(app_id).join("control"));
    }
    if let Some(xdg) = std::env::var_os("XDG_STATE_HOME") {
        return Some(PathBuf::from(xdg).join(app_id).join("control"));
    }
    std::env::var_os("HOME").map(|h| {
        PathBuf::from(h)
            .join(".local")
            .join("state")
            .join(app_id)
            .join("control")
    })
}
