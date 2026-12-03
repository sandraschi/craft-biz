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
