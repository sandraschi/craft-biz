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

use std::net::{SocketAddr, ToSocketAddrs};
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

/// Strict check that an HTTP `Host` header value names a loopback host
/// (`localhost`, `127.x.x.x`, or `[::1]`) with an optional valid `:PORT` and no
/// scheme, path, userinfo (`@`), or trailing characters.
pub fn is_loopback_host(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.bytes().any(|b| {
            b.is_ascii_whitespace() || matches!(b, b'/' | b'\\' | b'@' | b'?' | b'#' | b'<' | b'>')
        })
    {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix('[') {
        let Some((ip_str, after)) = rest.split_once(']') else {
            return false;
        };
        if let Some(port_str) = after.strip_prefix(':') {
            if port_str.is_empty() || port_str.parse::<u16>().is_err() {
                return false;
            }
        } else if !after.is_empty() {
            return false;
        }
        return ip_str
            .parse::<std::net::Ipv6Addr>()
            .is_ok_and(|ip| ip.is_loopback());
    }
    let host = if let Some((h, port_str)) = trimmed.split_once(':') {
        if port_str.is_empty() || port_str.parse::<u16>().is_err() {
            return false;
        }
        h
    } else {
        trimmed
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    host.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Strict check that an HTTP `Origin` header value has an `http://` or `https://`
/// scheme, a loopback authority (`localhost`, `127.x.x.x`, or `[::1]`, optional
/// `:PORT`), and no userinfo (`@`), path, query, or fragment.
pub fn is_loopback_origin(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some((scheme, authority)) = trimmed.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    is_loopback_host(authority)
}

/// True if `raw` is a valid loopback `Host` header or `Origin` header value.
pub fn is_loopback_host_header(raw: &str) -> bool {
    is_loopback_host(raw) || is_loopback_origin(raw)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_host_validation_rejects_smuggling_and_spoofing() {
        for good in [
            "localhost",
            "LOCALHOST:8765",
            "127.0.0.1",
            "127.0.0.1:8765",
            "127.42.0.1:80",
            "[::1]",
            "[::1]:8765",
        ] {
            assert!(is_loopback_host(good), "expected valid host: {good}");
        }
        for bad in [
            "",
            "http://localhost",
            "localhost/foo",
            "localhost@evil.com",
            "evil.com",
            "localhost.evil.com",
            "0.0.0.0:8765",
            "[::1]evil.com",
            "[::1]:99999",
            "[::1]:",
            "localhost:",
            "localhost:abc",
            "localhost:80:80",
            "::1",
            "127.0.0.1:80/mcp",
            "localhost?x=1",
            "localhost#frag",
        ] {
            assert!(!is_loopback_host(bad), "expected rejected host: {bad}");
        }
    }

    #[test]
    fn loopback_origin_validation_requires_http_scheme_and_clean_authority() {
        for good in [
            "http://localhost",
            "http://localhost:8765",
            "https://127.0.0.1:8765",
            "http://[::1]:8765",
            "HTTPS://LOCALHOST",
        ] {
            assert!(is_loopback_origin(good), "expected valid origin: {good}");
        }
        for bad in [
            "",
            "null",
            "localhost:8765",
            "http://localhost@evil.com",
            "https://localhost.evil.com",
            "http://[::1]evil.com",
            "javascript://localhost",
            "ftp://localhost:21",
            "http://localhost/path",
            "http://localhost?a=1",
            "http://localhost#frag",
            "http://0.0.0.0:8765",
            "http://192.168.1.5:8765",
        ] {
            assert!(!is_loopback_origin(bad), "expected rejected origin: {bad}");
        }
    }
}
