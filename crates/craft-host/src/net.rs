//! Bind policy: localhost by default, LAN or Tailscale on request, never public.

use crate::HostError;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

const ALLOWED: &str =
    "localhost, LAN (10/8, 172.16/12, 192.168/16) or Tailscale (100.64/10, fd7a:115c:a1e0::/48)";

/// 100.64.0.0/10: carrier-grade NAT, used by Tailscale.
fn v4_tailscale(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    o[0] == 100 && (o[1] & 0xC0) == 64
}

fn v4_allowed(ip: Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || v4_tailscale(ip)
}

fn v6_allowed(ip: Ipv6Addr) -> bool {
    // fc00::/7: unique local addresses (Tailscale uses fd7a:115c:a1e0::/48).
    let ula = (ip.segments()[0] & 0xFE00) == 0xFC00;
    if let Some(v4) = ip.to_ipv4_mapped() {
        return v4_allowed(v4);
    }
    ip.is_loopback() || ula
}

/// Refuse wildcard and public addresses before a socket is opened.
pub fn check_bind(addr: SocketAddr) -> Result<(), HostError> {
    let ip = addr.ip();
    let allowed = !ip.is_unspecified()
        && match ip {
            IpAddr::V4(v4) => v4_allowed(v4),
            IpAddr::V6(v6) => v6_allowed(v6),
        };
    if allowed {
        Ok(())
    } else {
        Err(HostError::Bind(format!(
            "{ip} is not allowed; bind to {ALLOWED}. Public and wildcard addresses are refused."
        )))
    }
}

/// Only this PC and Tailscale, whose connections are encrypted: for traffic
/// with passwords in it.
pub fn check_private_bind(addr: SocketAddr) -> Result<(), HostError> {
    let v4 = |ip: Ipv4Addr| ip.is_loopback() || v4_tailscale(ip);
    let allowed = match addr.ip() {
        IpAddr::V4(ip) => v4(ip),
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => v4(ip),
            None => ip.is_loopback() || ip.segments()[..3] == [0xFD7A, 0x115C, 0xA1E0],
        },
    };
    if allowed {
        Ok(())
    } else {
        Err(HostError::Bind(format!(
            "{} is not allowed; use localhost or this PC's Tailscale address (100.64/10, fd7a:115c:a1e0::/48). Passwords would cross any other network unencrypted.",
            addr.ip()
        )))
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;
    use crate::HostError;

    fn ok(s: &str) {
        assert!(
            check_bind(s.parse().unwrap()).is_ok(),
            "{s} should be allowed"
        );
    }

    fn refused(s: &str) {
        match check_bind(s.parse().unwrap()) {
            Err(HostError::Bind(msg)) => assert!(
                msg.contains("localhost, LAN (10/8, 172.16/12, 192.168/16) or Tailscale (100.64/10, fd7a:115c:a1e0::/48)"),
                "{msg}"
            ),
            other => panic!("{s} should be refused, got {other:?}"),
        }
    }

    #[test]
    fn bind_policy() {
        for s in [
            "127.0.0.1:1",
            "[::1]:1",
            "192.168.1.5:1",
            "10.0.0.2:1",
            "172.16.4.4:1",
            "100.101.102.103:1",
            "[fd7a:115c:a1e0::1]:1",
        ] {
            ok(s);
        }
        for s in [
            "0.0.0.0:1",
            "[::]:1",
            "8.8.8.8:1",
            "172.32.0.1:1",
            "100.128.0.1:1",
            "[2001:db8::1]:1",
        ] {
            refused(s);
        }
    }
}
