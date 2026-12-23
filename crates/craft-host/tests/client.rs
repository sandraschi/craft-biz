#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use craft_host::client::{CommandSink, LocalSink, RemoteSink, SinkError};
use craft_host::users::Role;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use support::{Harness, NotesApp};

fn script(sink: &mut dyn CommandSink) -> Vec<Value> {
    vec![
        sink.call("notes_put", &json!({"id": 1, "text": "a"}))
            .unwrap(),
        sink.call("notes_put", &json!({"id": 1, "text": "b", "version": 1}))
            .unwrap(),
        sink.call("notes_list", &json!({})).unwrap(),
        json!(sink.events_since(0, 0).unwrap().1),
    ]
}

#[test]
fn local_and_remote_agree() {
    let h = Harness::start(&[]);
    let mut local = LocalSink {
        app: NotesApp::default(),
        actor: "user:joe.mocky".into(),
    };
    let mut remote = RemoteSink::new(&h.url, h.token("joe.mocky")).unwrap();
    assert!(!local.is_remote());
    assert!(remote.is_remote());
    assert_eq!(remote.label(), h.url);
    assert_eq!(script(&mut local), script(&mut remote));
}

#[test]
fn remote_maps_errors() {
    let h = Harness::start(&[("vera", Role::Viewer), ("alice", Role::Member)]);
    let bad = format!("ch_{}", "b".repeat(64));
    let mut nobody = RemoteSink::new(&h.url, &bad).unwrap();
    assert!(matches!(
        nobody.call("notes_list", &json!({})),
        Err(SinkError::Unauthorized)
    ));

    let mut vera = RemoteSink::new(&h.url, h.token("vera")).unwrap();
    assert!(matches!(
        vera.call("notes_put", &json!({"id": 1, "text": "x"})),
        Err(SinkError::Forbidden)
    ));

    let mut alice = RemoteSink::new(&h.url, h.token("alice")).unwrap();
    alice
        .call("notes_put", &json!({"id": 1, "text": "x"}))
        .unwrap();
    match alice.call("notes_put", &json!({"id": 1, "text": "y", "version": 0})) {
        Err(SinkError::Conflict(c)) => {
            assert_eq!(c.changed_by, "user:alice");
            assert_eq!(c.current["version"], 1);
        }
        other => panic!("expected conflict, got {other:?}"),
    }
    assert!(matches!(
        alice.call("notes_put", &json!({"text": "no id"})),
        Err(SinkError::Tool(_))
    ));
    assert!(matches!(
        alice.call("notes_nope", &json!({})),
        Err(SinkError::Tool(_))
    ));
    assert!(matches!(
        alice.call("notes_boom", &json!({})),
        Err(SinkError::Protocol(_))
    ));
}

#[test]
fn local_maps_conflict() {
    let mut local = LocalSink {
        app: NotesApp::default(),
        actor: "user:joe.mocky".into(),
    };
    local
        .call("notes_put", &json!({"id": 1, "text": "a"}))
        .unwrap();
    assert!(matches!(
        local.call("notes_put", &json!({"id": 1, "text": "b", "version": 0})),
        Err(SinkError::Conflict(_))
    ));
    assert!(matches!(
        local.call("notes_put", &json!({})),
        Err(SinkError::Tool(_))
    ));
}

#[test]
fn rejects_non_http_url() {
    assert!(matches!(
        RemoteSink::new("ftp://x", "t"),
        Err(SinkError::Protocol(_))
    ));
    assert!(matches!(
        RemoteSink::new("localhost:1", "t"),
        Err(SinkError::Protocol(_))
    ));
}

#[test]
fn host_gone_is_offline() {
    let mut h = Harness::start(&[]);
    let url = h.url.clone();
    let tok = h.token("joe.mocky").to_string();
    let poller = std::thread::spawn(move || {
        let mut s = RemoteSink::new(&url, &tok).unwrap();
        let t0 = Instant::now();
        let r = s.events_since(0, 10);
        (r, t0.elapsed())
    });
    std::thread::sleep(Duration::from_millis(300));
    h.stop();
    let (r, took) = poller.join().unwrap();
    assert!(matches!(r, Err(SinkError::Offline(_))), "{r:?}");
    assert!(took < Duration::from_secs(15), "{took:?}");

    let mut s = RemoteSink::new(&h.url, h.token("joe.mocky")).unwrap();
    let t0 = Instant::now();
    assert!(matches!(
        s.call("notes_list", &json!({})),
        Err(SinkError::Offline(_))
    ));
    assert!(t0.elapsed() < Duration::from_secs(4), "{:?}", t0.elapsed());
}

#[test]
#[ignore = "touches the real Windows Credential Manager"]
fn tokens_roundtrip() {
    use craft_host::tokens::{delete_token, load_token, save_token};
    let url = "http://127.0.0.1:59999";
    save_token("craft-host-test", url, "ch_test").unwrap();
    assert_eq!(
        load_token("craft-host-test", url).unwrap().as_deref(),
        Some("ch_test")
    );
    delete_token("craft-host-test", url).unwrap();
    assert_eq!(load_token("craft-host-test", url).unwrap(), None);
}

/// A host that takes the call and goes away without an answer.
#[test]
fn a_connection_cut_after_sending_is_unknown_not_offline() {
    use std::io::Read;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let host = std::thread::spawn(move || {
        listener.set_nonblocking(false).unwrap();
        let (mut conn, _) = listener.accept().unwrap();
        let mut buf = [0u8; 4096];
        let _ = conn.read(&mut buf);
        drop(conn);
        // Nothing may come a second time.
        listener.set_nonblocking(true).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        listener.accept().is_ok()
    });
    let mut sink = RemoteSink::new(&url, "ch_x").unwrap();
    let r = sink.call("notes_put", &json!({"id": 1, "text": "a"}));
    assert!(matches!(r, Err(SinkError::Unknown(_))), "{r:?}");
    assert!(!host.join().unwrap(), "the call was sent twice");
}

/// Nothing left this PC, so nobody has to look whether it was saved.
#[test]
fn a_call_that_never_left_is_offline() {
    let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let closed = format!("http://{}", gone.local_addr().unwrap());
    drop(gone);
    for url in ["http://no-such-host.invalid:9", &closed] {
        let mut sink = RemoteSink::new(url, "ch_x").unwrap();
        let r = sink.call("notes_put", &json!({"id": 1, "text": "a"}));
        assert!(matches!(r, Err(SinkError::Offline(_))), "{url}: {r:?}");
    }
}

/// The head of the answer arrived, the rest did not.
#[test]
fn half_an_answer_is_not_a_success() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let host = std::thread::spawn(move || {
        let (mut conn, _) = listener.accept().unwrap();
        let mut got = Vec::new();
        while !String::from_utf8_lossy(&got).contains("notes_put") {
            let mut buf = [0u8; 4096];
            let n = conn.read(&mut buf).unwrap();
            got.extend_from_slice(&buf[..n]);
        }
        let half = b"HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n{\"ok\"";
        conn.write_all(half).unwrap();
    });
    let mut sink = RemoteSink::new(&url, "ch_x").unwrap();
    let r = sink.call("notes_put", &json!({"id": 1, "text": "a"}));
    assert!(matches!(r, Err(SinkError::Unknown(_))), "{r:?}");
    host.join().unwrap();
}
