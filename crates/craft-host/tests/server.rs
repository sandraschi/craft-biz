#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use craft_host::users::Role;
use serde_json::{json, Value};
use support::{cmd, get, Harness};

#[test]
fn health_needs_no_token() {
    let h = Harness::start(&[]);
    let (s, b) = get(&h.url, "/health", None);
    assert_eq!(s, 200);
    assert_eq!(b["ok"], true);
    assert_eq!(b["app"], "notes");
}

#[test]
fn cmd_requires_token() {
    let h = Harness::start(&[]);
    assert_eq!(cmd(&h.url, None, "notes_list", json!({})).0, 401);
    let wrong = format!("ch_{}", "a".repeat(64));
    let (s, b) = cmd(&h.url, Some(&wrong), "notes_list", json!({}));
    assert_eq!(s, 401);
    assert!(!b.to_string().contains(&wrong));
    assert_eq!(get(&h.url, "/tools", None).0, 401);
}

#[test]
fn tools_list_includes_host_tools() {
    let h = Harness::start(&[]);
    let (s, b) = get(&h.url, "/tools", Some(h.token("joe.mocky")));
    assert_eq!(s, 200);
    let names: Vec<&str> = b["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert!(names.contains(&"notes_put"));
    assert!(names.contains(&"host_user_list"));
}

#[test]
fn viewer_read_only() {
    let h = Harness::start(&[("vera", Role::Viewer)]);
    let t = h.token("vera");
    assert_eq!(cmd(&h.url, Some(t), "notes_list", json!({})).0, 200);
    let (s, b) = cmd(&h.url, Some(t), "notes_put", json!({"id": 1, "text": "x"}));
    assert_eq!(s, 403);
    assert_eq!(b["ok"], false);
}

#[test]
fn member_cannot_admin() {
    let h = Harness::start(&[("alice", Role::Member)]);
    assert_eq!(
        cmd(&h.url, Some(h.token("alice")), "host_user_list", json!({})).0,
        403
    );
    let (s, b) = cmd(
        &h.url,
        Some(h.token("joe.mocky")),
        "host_user_list",
        json!({}),
    );
    assert_eq!(s, 200);
    assert_eq!(b["result"]["users"].as_array().unwrap().len(), 2);
    assert!(!b.to_string().contains("token"));
}

#[test]
fn actor_is_user() {
    let h = Harness::start(&[("alice", Role::Member)]);
    let (s, _) = cmd(
        &h.url,
        Some(h.token("alice")),
        "notes_put",
        json!({"id": 1, "text": "hi"}),
    );
    assert_eq!(s, 200);
    let (_, b) = cmd(&h.url, Some(h.token("alice")), "notes_list", json!({}));
    assert_eq!(b["result"]["notes"][0]["last_actor"], "user:alice");
}

#[test]
fn stale_version_conflicts() {
    let h = Harness::start(&[("alice", Role::Member), ("bob", Role::Member)]);
    let (s, _) = cmd(
        &h.url,
        Some(h.token("alice")),
        "notes_put",
        json!({"id": 1, "text": "v1"}),
    );
    assert_eq!(s, 200);
    // Both now hold version 1.
    let (s, _) = cmd(
        &h.url,
        Some(h.token("alice")),
        "notes_put",
        json!({"id": 1, "text": "alice", "version": 1}),
    );
    assert_eq!(s, 200);
    let (s, b) = cmd(
        &h.url,
        Some(h.token("bob")),
        "notes_put",
        json!({"id": 1, "text": "bob", "version": 1}),
    );
    assert_eq!(s, 409);
    assert_eq!(b["conflict"]["changed_by"], "user:alice");
    assert_eq!(b["conflict"]["current"]["version"], 2);
    assert_eq!(b["conflict"]["current"]["text"], "alice");
}

#[test]
fn panic_is_500_and_recovers() {
    let h = Harness::start(&[]);
    let t = h.token("joe.mocky");
    let (s, b) = cmd(&h.url, Some(t), "notes_boom", json!({}));
    assert_eq!(s, 500);
    assert_eq!(b["error"], "internal error");
    assert_eq!(cmd(&h.url, Some(t), "notes_list", json!({})).0, 200);
    assert_eq!(
        cmd(
            &h.url,
            Some(t),
            "notes_put",
            json!({"id": 2, "text": "after"})
        )
        .0,
        200
    );
}

#[test]
fn oversized_body_413() {
    let h = Harness::start(&[]);
    let big = "x".repeat(4 * 1024 * 1024 + 1);
    let (s, _) = cmd(
        &h.url,
        Some(h.token("joe.mocky")),
        "notes_put",
        json!({"id": 1, "text": big}),
    );
    assert_eq!(s, 413);
}

#[test]
fn unknown_tool_404() {
    let h = Harness::start(&[]);
    assert_eq!(
        cmd(&h.url, Some(h.token("joe.mocky")), "notes_nope", json!({})).0,
        404
    );
}

#[test]
fn dotted_name_accepted() {
    let h = Harness::start(&[]);
    let (s, b) = cmd(&h.url, Some(h.token("joe.mocky")), "notes.list", json!({}));
    assert_eq!(s, 200);
    assert!(b["result"]["notes"].is_array());
}

#[test]
fn malformed_request_400() {
    let h = Harness::start(&[]);
    let mut resp = support::agent()
        .post(format!("{}/cmd", h.url))
        .header("Authorization", format!("Bearer {}", h.token("joe.mocky")))
        .header("Content-Type", "application/json")
        .send("{not json")
        .unwrap();
    assert_eq!(resp.status().as_u16(), 400);
    let b: Value = resp.body_mut().read_json().unwrap();
    assert_eq!(b["ok"], false);
}

fn put(h: &Harness, user: &str, id: i64, text: &str) {
    let (s, b) = cmd(
        &h.url,
        Some(h.token(user)),
        "notes_put",
        json!({"id": id, "text": text}),
    );
    assert_eq!(s, 200, "{b}");
}

#[test]
fn events_since_returns_newer() {
    let h = Harness::start(&[]);
    put(&h, "joe.mocky", 1, "a");
    put(&h, "joe.mocky", 2, "b");
    let (s, b) = get(&h.url, "/events?since=0&wait=0", Some(h.token("joe.mocky")));
    assert_eq!(s, 200);
    assert_eq!(b["events"].as_array().unwrap().len(), 2);
    assert_eq!(b["last_id"], 2);
    let (_, b) = get(&h.url, "/events?since=1&wait=0", Some(h.token("joe.mocky")));
    assert_eq!(b["events"].as_array().unwrap().len(), 1);
    assert_eq!(get(&h.url, "/events?since=0", None).0, 401);
}

#[test]
fn long_poll_wakes_on_write() {
    let h = Harness::start(&[("vera", Role::Viewer)]);
    let url = h.url.clone();
    let tok = h.token("vera").to_string();
    let poller = std::thread::spawn(move || {
        let t0 = std::time::Instant::now();
        let (s, b) = get(&url, "/events?since=0&wait=10", Some(&tok));
        (s, b, t0.elapsed())
    });
    std::thread::sleep(std::time::Duration::from_millis(300));
    put(&h, "joe.mocky", 1, "wake");
    let (s, b, took) = poller.join().unwrap();
    assert_eq!(s, 200);
    assert_eq!(b["events"].as_array().unwrap().len(), 1);
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

#[test]
fn long_poll_times_out_empty() {
    let h = Harness::start(&[]);
    let t0 = std::time::Instant::now();
    let (s, b) = get(&h.url, "/events?since=0&wait=1", Some(h.token("joe.mocky")));
    let took = t0.elapsed();
    assert_eq!(s, 200);
    assert_eq!(b["events"], json!([]));
    assert_eq!(b["last_id"], 0);
    assert!(
        took >= std::time::Duration::from_millis(900) && took < std::time::Duration::from_secs(3),
        "{took:?}"
    );
}

#[test]
fn wait_capped_at_30() {
    let h = Harness::start(&[]);
    put(&h, "joe.mocky", 1, "x");
    let (_, b) = get(
        &h.url,
        "/events?since=0&wait=999",
        Some(h.token("joe.mocky")),
    );
    assert_eq!(b["wait_s"], 30);
}

#[test]
fn admin_flow() {
    let h = Harness::start(&[]);
    let owner = h.token("joe.mocky");
    let (s, b) = cmd(
        &h.url,
        Some(owner),
        "host_user_create",
        json!({"name": "bob", "role": "member"}),
    );
    assert_eq!(s, 200, "{b}");
    let bob = b["result"]["token"].as_str().unwrap().to_string();
    assert_eq!(b["result"]["user"]["role"], "member");
    assert_eq!(cmd(&h.url, Some(&bob), "notes_list", json!({})).0, 200);

    let (_, b) = cmd(
        &h.url,
        Some(owner),
        "host_token_rotate",
        json!({"name": "bob"}),
    );
    let bob2 = b["result"]["token"].as_str().unwrap().to_string();
    assert_eq!(cmd(&h.url, Some(&bob), "notes_list", json!({})).0, 401);
    assert_eq!(cmd(&h.url, Some(&bob2), "notes_list", json!({})).0, 200);

    let (s, _) = cmd(
        &h.url,
        Some(owner),
        "host_user_role",
        json!({"name": "bob", "role": "viewer"}),
    );
    assert_eq!(s, 200);
    assert_eq!(
        cmd(
            &h.url,
            Some(&bob2),
            "notes_put",
            json!({"id": 1, "text": "x"})
        )
        .0,
        403
    );

    let (s, _) = cmd(
        &h.url,
        Some(owner),
        "host_user_disable",
        json!({"name": "bob", "disabled": true}),
    );
    assert_eq!(s, 200);
    assert_eq!(cmd(&h.url, Some(&bob2), "notes_list", json!({})).0, 401);

    let (s, b) = cmd(
        &h.url,
        Some(owner),
        "host_user_disable",
        json!({"name": "joe.mocky", "disabled": true}),
    );
    assert_eq!(s, 422);
    assert!(b["error"].as_str().unwrap().contains("last owner"));

    let (_, b) = cmd(
        &h.url,
        Some(owner),
        "host_user_create",
        json!({"name": "bot", "role": "member", "agent": true}),
    );
    let bot = b["result"]["token"].as_str().unwrap().to_string();
    cmd(
        &h.url,
        Some(&bot),
        "notes_put",
        json!({"id": 9, "text": "auto"}),
    );
    let (_, b) = cmd(&h.url, Some(owner), "notes_list", json!({}));
    assert_eq!(b["result"]["notes"][0]["last_actor"], "agent:bot");

    let (_, b) = cmd(&h.url, Some(owner), "host_status", json!({}));
    assert_eq!(b["result"]["users"], 3);
}

#[test]
fn backup_writes_file() {
    let h = Harness::start(&[]);
    put(&h, "joe.mocky", 1, "keep");
    let (s, b) = cmd(&h.url, Some(h.token("joe.mocky")), "host_backup", json!({}));
    assert_eq!(s, 200, "{b}");
    let p = std::path::PathBuf::from(b["result"]["path"].as_str().unwrap());
    assert!(p.exists());
    assert!(p.starts_with(h.dir.path().join("data").join("backups")));
    let (_, b2) = cmd(&h.url, Some(h.token("joe.mocky")), "host_backup", json!({}));
    assert_ne!(
        b["result"]["path"], b2["result"]["path"],
        "second backup must not overwrite the first"
    );
}

#[test]
fn audit_export_jsonl() {
    let h = Harness::start(&[]);
    for i in 1..=3 {
        put(&h, "joe.mocky", i, "x");
    }
    let (s, b) = cmd(
        &h.url,
        Some(h.token("joe.mocky")),
        "host_audit_export",
        json!({}),
    );
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["result"]["count"], 3);
    let text = std::fs::read_to_string(b["result"]["path"].as_str().unwrap()).unwrap();
    assert_eq!(text.lines().count(), 3);
    for l in text.lines() {
        serde_json::from_str::<Value>(l).unwrap();
    }
    let (_, b) = cmd(
        &h.url,
        Some(h.token("joe.mocky")),
        "host_audit_export",
        json!({"since": 2}),
    );
    assert_eq!(b["result"]["count"], 1);
}
