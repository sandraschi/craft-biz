//! The routes of people sign-in: `POST /join`, `POST /sign-in`,
//! `POST /sign-out`. The log gets the route and the status, nothing else.

use crate::app::HostApp;
use crate::people::SignInError;
use crate::server::{bearer, lock, reply, Shared};
use crate::HostError;
use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

type Reply = (u16, Value);

const MAX_WAITING: usize = 16;
const MAX_WAITING_PER_ADDRESS: usize = 4;

/// Passwords are hashed one at a time. Only so many sign-ins may wait for
/// that, and fewer from one address, so that no single PC takes all places.
#[derive(Default)]
pub(crate) struct Places(Mutex<HashMap<IpAddr, usize>>);

struct Place {
    places: Arc<Places>,
    from: IpAddr,
}

impl Places {
    fn take(self: &Arc<Self>, from: IpAddr) -> Option<Place> {
        let mut taken = lock(&self.0);
        let here = taken.get(&from).copied().unwrap_or(0);
        if here >= MAX_WAITING_PER_ADDRESS || taken.values().sum::<usize>() >= MAX_WAITING {
            return None;
        }
        taken.insert(from, here + 1);
        Some(Place {
            places: self.clone(),
            from,
        })
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut taken = lock(&self.places.0);
        match taken.get_mut(&self.from) {
            Some(n) if *n > 1 => *n -= 1,
            _ => {
                taken.remove(&self.from);
            }
        }
    }
}

pub(crate) fn routes<A: HostApp>() -> Router<Arc<Shared<A>>> {
    Router::new()
        .route("/join", post(join::<A>))
        .route("/sign-in", post(sign_in::<A>))
        .route("/sign-out", post(sign_out::<A>))
}

fn refused(status: u16, reason: &str, text: &str) -> Reply {
    (
        status,
        json!({ "ok": false, "reason": reason, "error": text }),
    )
}

fn internal(e: &dyn std::fmt::Display) -> Reply {
    eprintln!("[craft-host] sign-in: {e}");
    refused(500, "internal", "internal error")
}

/// The body's string fields. The message never repeats what was sent.
fn fields<const N: usize>(body: &[u8], names: [&str; N]) -> Result<[String; N], Reply> {
    let bad = || refused(400, "bad_request", "the request is not complete");
    let body: Value = serde_json::from_slice(body).map_err(|_| bad())?;
    let mut out = [const { String::new() }; N];
    for (slot, name) in out.iter_mut().zip(names) {
        *slot = body[name].as_str().ok_or_else(bad)?.to_string();
    }
    Ok(out)
}

/// Run a sign-in step off the async threads. With `from`, it needs one of the
/// [`Places`].
async fn run<A: HostApp>(
    s: Arc<Shared<A>>,
    route: &str,
    from: Option<IpAddr>,
    step: impl FnOnce(&Shared<A>) -> Result<Value, Reply> + Send + 'static,
) -> Response {
    let place = from.map(|ip| s.places.take(ip));
    let (status, body) = match place {
        Some(None) => refused(503, "busy", "too many people are signing in; try again"),
        place => {
            let done = tokio::task::spawn_blocking(move || {
                let _place = place;
                step(&s)
            });
            match done.await {
                Ok(Ok(v)) => (200, v),
                Ok(Err(r)) => r,
                Err(_) => refused(500, "internal", "internal error"),
            }
        }
    };
    eprintln!("[craft-host] POST {route} status={status}");
    reply(status, body)
}

async fn join<A: HostApp>(
    State(s): State<Arc<Shared<A>>>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    run(s, "/join", Some(from.ip()), move |s| {
        let [code, password, device] = fields(&body, ["code", "password", "device"])?;
        let refuse = |e: HostError| match e {
            HostError::Auth => refused(
                401,
                "invalid_code",
                "this invitation is not valid: it was used, is older than a day or has a typing error",
            ),
            HostError::Invalid(text) => refused(422, "not_accepted", &text),
            other => internal(&other),
        };
        // One at a time, so parallel guesses are all counted. The store
        // itself is free while the password is hashed.
        let _one = lock(&s.signing_in);
        let now = Utc::now();
        let attempt = lock(&s.people)
            .begin_join(&code, &password, &device, now)
            .map_err(refuse)?;
        let proof = attempt.work(&password).map_err(refuse)?;
        let joined = lock(&s.people)
            .finish_join(attempt, proof, now)
            .map_err(refuse)?;
        Ok(json!({
            "ok": true,
            "name": joined.name,
            "device_key": joined.device_key,
            "approved": joined.approved,
        }))
    })
    .await
}

async fn sign_in<A: HostApp>(
    State(s): State<Arc<Shared<A>>>,
    ConnectInfo(from): ConnectInfo<SocketAddr>,
    body: Bytes,
) -> Response {
    run(s, "/sign-in", Some(from.ip()), move |s| {
        let [name, password, device_key] = fields(&body, ["name", "password", "device_key"])?;
        let refuse = |e: SignInError| {
            let text = e.to_string();
            match e {
                SignInError::Refused => refused(401, "refused", &text),
                SignInError::DeviceWaiting => refused(403, "device_waiting", &text),
                SignInError::Blocked { until } => (
                    429,
                    json!({ "ok": false, "reason": "blocked", "until": until, "error": text }),
                ),
                SignInError::Store(e) => internal(&e),
            }
        };
        let _one = lock(&s.signing_in);
        let now = Utc::now();
        let attempt = lock(&s.people)
            .begin_sign_in(&name, &device_key, now)
            .map_err(refuse)?;
        let ok = attempt.work(&password).map_err(refuse)?;
        let session = lock(&s.people)
            .finish_sign_in(attempt, ok, now)
            .map_err(refuse)?;
        Ok(json!({
            "ok": true,
            "session": session.key,
            "expires": session.expires,
            "role": session.role,
        }))
    })
    .await
}

async fn sign_out<A: HostApp>(State(s): State<Arc<Shared<A>>>, headers: HeaderMap) -> Response {
    let key = bearer(&headers).unwrap_or_default();
    run(s, "/sign-out", None, move |s| {
        lock(&s.people).sign_out(&key).map_err(|e| internal(&e))?;
        Ok(json!({ "ok": true }))
    })
    .await
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn one_address_cannot_take_all_places() {
        let places = Arc::new(Places::default());
        let ip = |n: u8| IpAddr::from([100, 64, 0, n]);
        let mut held: Vec<Place> = std::iter::from_fn(|| places.take(ip(1))).collect();
        assert!(places.take(ip(2)).is_some(), "others still get in");
        held.pop();
        assert!(places.take(ip(1)).is_some(), "a place comes free again");
        drop(held);
        let all: Vec<Place> = (0..=255).filter_map(|n| places.take(ip(n))).collect();
        assert!(all.len() < 256, "there is a limit for everybody together");
    }
}
