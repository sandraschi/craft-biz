//! The routes of people sign-in: `POST /join`, `POST /sign-in`,
//! `POST /sign-out`. The log gets the route and the status, nothing else.

use crate::app::HostApp;
use crate::people::SignInError;
use crate::server::{bearer, lock, reply, Shared};
use crate::HostError;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::post;
use axum::Router;
use chrono::Utc;
use serde_json::{json, Value};
use std::sync::Arc;

type Reply = (u16, Value);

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

/// Run a sign-in step off the async threads. Only a few may wait at a time,
/// so a flood of them cannot take the threads the other calls need.
async fn run<A: HostApp>(
    s: Arc<Shared<A>>,
    route: &str,
    step: impl FnOnce(&Shared<A>) -> Result<Value, Reply> + Send + 'static,
) -> Response {
    let (status, body) = match s.waiting.clone().try_acquire_owned() {
        Err(_) => refused(503, "busy", "too many people are signing in; try again"),
        Ok(permit) => {
            let done = tokio::task::spawn_blocking(move || {
                let _permit = permit;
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

async fn join<A: HostApp>(State(s): State<Arc<Shared<A>>>, body: Bytes) -> Response {
    run(s, "/join", move |s| {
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

async fn sign_in<A: HostApp>(State(s): State<Arc<Shared<A>>>, body: Bytes) -> Response {
    run(s, "/sign-in", move |s| {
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
    run(s, "/sign-out", move |s| {
        lock(&s.people).sign_out(&key).map_err(|e| internal(&e))?;
        Ok(json!({ "ok": true }))
    })
    .await
}
