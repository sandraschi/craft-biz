//! People sign-in over real HTTP.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

use craft_host::client::{join, sign_in, sign_out, CommandSink, RemoteSink, SignInFailure};
use craft_host::client::{JoinFailure, SinkError};
use craft_host::people::{bootstrap_person, Session};
use craft_host::{serve_people, HostConfig, HostError, ServerHandle};
use serde_json::{json, Value};
use support::{cmd, get, NotesApp};

const PW: &str = "correct horse battery";

struct Team {
    _handle: ServerHandle,
    _dir: tempfile::TempDir,
    users_db: std::path::PathBuf,
    url: String,
    bootstrap: String,
    joe_device: String,
    joe: Session,
}

fn config(dir: &tempfile::TempDir, bind: &str) -> HostConfig {
    HostConfig {
        bind: bind.parse().unwrap(),
        users_db: dir.path().join("users.db"),
        data_dir: dir.path().join("data"),
    }
}

fn team() -> Team {
    let dir = tempfile::tempdir().unwrap();
    let cfg = config(&dir, "127.0.0.1:0");
    let users_db = cfg.users_db.clone();
    let code = bootstrap_person(&users_db, "joe", "ceo").unwrap().unwrap();
    let handle = serve_people(NotesApp::default(), cfg).unwrap();
    let url = format!("http://{}", handle.local_addr);
    let joined = join(&url, &code, PW, "Office PC").unwrap();
    let joe = sign_in(&url, "joe", PW, &joined.device_key).unwrap();
    Team {
        _handle: handle,
        _dir: dir,
        users_db,
        url,
        bootstrap: code,
        joe_device: joined.device_key,
        joe,
    }
}

impl Team {
    fn owner(&self, tool: &str, args: Value) -> (u16, Value) {
        cmd(&self.url, Some(&self.joe.key), tool, args)
    }

    fn device_of(&self, name: &str) -> i64 {
        let (_, b) = self.owner("host_device_list", json!({}));
        let all = b["result"]["devices"].as_array().unwrap().clone();
        all.iter().rfind(|d| d["person"] == name).unwrap()["id"]
            .as_i64()
            .unwrap()
    }

    /// Invite, join, approve and sign in.
    fn member(&self, name: &str, role: &str) -> Session {
        let (s, b) = self.owner("host_person_invite", json!({"name": name, "role": role}));
        assert_eq!(s, 200, "{b}");
        let code = b["result"]["code"].as_str().unwrap();
        let joined = join(&self.url, code, PW, "Laptop").unwrap();
        assert!(!joined.approved);
        assert_eq!(
            sign_in(&self.url, name, PW, &joined.device_key),
            Err(SignInFailure::DeviceWaiting)
        );
        let id = self.device_of(name);
        assert_eq!(self.owner("host_device_approve", json!({"id": id})).0, 200);
        sign_in(&self.url, name, PW, &joined.device_key).unwrap()
    }
}

#[test]
fn the_craft_receives_the_role_from_the_server_not_from_the_request() {
    let t = team();
    let anna = t.member("anna", "ops");
    let claims = json!({"role": "ceo", "name": "joe", "caller": {"role": "ceo"}});
    let (s, b) = cmd(&t.url, Some(&anna.key), "notes_whoami", claims);
    assert_eq!(s, 200, "{b}");
    assert_eq!(b["result"], json!({"name": "anna", "role": "ops"}));
    assert_eq!(anna.role, "ops");
    // A changed role counts for the session that is already open.
    let change = json!({"name": "anna", "role": "ceo"});
    assert_eq!(t.owner("host_person_role", change).0, 200);
    let (_, b) = cmd(&t.url, Some(&anna.key), "notes_whoami", json!({}));
    assert_eq!(b["result"]["role"], "ceo");
}

#[test]
fn only_owners_may_use_the_people_tools() {
    let t = team();
    let anna = t.member("anna", "ceo");
    for (tool, args) in [
        ("host_person_invite", json!({"name": "eve", "role": "ceo"})),
        ("host_person_reset", json!({"name": "joe"})),
        (
            "host_person_role",
            json!({"name": "anna", "role": "ceo", "owner": true}),
        ),
        ("host_device_invite", json!({"name": "joe"})),
        ("host_device_list", json!({})),
        ("host_device_approve", json!({"id": 1})),
        ("host_device_lock", json!({"id": 1})),
        ("host_agent_create", json!({"name": "bot", "role": "ceo"})),
    ] {
        assert_eq!(cmd(&t.url, Some(&anna.key), tool, args).0, 403, "{tool}");
        assert_eq!(cmd(&t.url, None, tool, json!({})).0, 401, "{tool}");
    }
}

#[test]
fn a_persons_old_token_is_refused_under_people_sign_in() {
    let t = team();
    let mut store = craft_host::users::UserStore::open(&t.users_db).unwrap();
    let (_, token) = store
        .create("old", craft_host::users::Role::Owner, false)
        .unwrap();
    assert_eq!(cmd(&t.url, Some(&token), "notes_list", json!({})).0, 401);
    assert_eq!(get(&t.url, "/tools", Some(&token)).0, 401);
    assert_eq!(get(&t.url, "/events", Some(&token)).0, 401);
    // Nor can a new one be made.
    for tool in ["host_user_create", "host_user_role"] {
        let args = json!({"name": "x", "role": "owner"});
        assert_eq!(t.owner(tool, args).0, 404, "{tool}");
    }
    assert_eq!(t.owner("host_token_rotate", json!({"name": "joe"})).0, 422);
}

#[test]
fn an_agent_token_still_works_with_its_role() {
    let t = team();
    let (s, b) = t.owner("host_agent_create", json!({"name": "bot", "role": "ops"}));
    assert_eq!(s, 200, "{b}");
    let token = b["result"]["token"].as_str().unwrap().to_string();
    let (_, b) = cmd(&t.url, Some(&token), "notes_whoami", json!({}));
    assert_eq!(b["result"], json!({"name": "bot", "role": "ops"}));
    assert_eq!(cmd(&t.url, Some(&token), "host_status", json!({})).0, 403);
    let promote = json!({"name": "bot", "role": "ceo", "owner": true});
    assert_eq!(t.owner("host_person_role", promote).0, 422);
}

#[test]
fn a_locked_device_is_refused_on_its_next_call() {
    let t = team();
    let anna = t.member("anna", "ops");
    let mut sink = RemoteSink::new(&t.url, &anna.key).unwrap();
    assert!(sink.call("notes_list", &json!({})).is_ok());
    let id = t.device_of("anna");
    assert_eq!(t.owner("host_device_lock", json!({"id": id})).0, 200);
    assert_eq!(
        sink.call("notes_list", &json!({})),
        Err(SinkError::Unauthorized)
    );
    assert_eq!(sink.events_since(0, 0), Err(SinkError::Unauthorized));
}

#[test]
fn an_unknown_role_is_refused() {
    let t = team();
    for tool in ["host_person_invite", "host_agent_create"] {
        let (s, b) = t.owner(tool, json!({"name": "eve", "role": "root"}));
        assert_eq!(s, 422, "{tool}: {b}");
        assert!(b["error"].as_str().unwrap().contains("ceo"), "{b}");
    }
    let change = json!({"name": "joe", "role": "root"});
    assert_eq!(t.owner("host_person_role", change).0, 422);
}

#[test]
fn refusals_say_what_the_person_can_do() {
    let t = team();
    assert_eq!(
        join(&t.url, "0000-0000", PW, "PC"),
        Err(JoinFailure::InvalidCode)
    );
    let (_, b) = t.owner("host_device_invite", json!({"name": "joe"}));
    let code = b["result"]["code"].as_str().unwrap();
    assert!(matches!(
        join(&t.url, code, "not the password", "PC"),
        Err(JoinFailure::NotAccepted(_))
    ));
    for _ in 0..5 {
        assert_eq!(
            sign_in(&t.url, "joe", "not the password", &t.joe_device),
            Err(SignInFailure::Refused)
        );
    }
    let blocked = sign_in(&t.url, "joe", PW, &t.joe_device);
    let Err(SignInFailure::Blocked { until }) = blocked else {
        panic!("{blocked:?}");
    };
    assert!(until > chrono::Utc::now());
    // The session that is open goes on.
    assert_eq!(t.owner("notes_list", json!({})).0, 200);
}

#[test]
fn a_signed_out_session_is_over() {
    let t = team();
    sign_out(&t.url, &t.joe.key).unwrap();
    assert_eq!(t.owner("notes_list", json!({})).0, 401);
}

#[test]
fn an_office_network_address_is_refused_under_people_sign_in() {
    let dir = tempfile::tempdir().unwrap();
    for bind in ["192.168.1.5:0", "10.0.0.2:0", "0.0.0.0:0", "8.8.8.8:0"] {
        assert!(
            matches!(
                serve_people(NotesApp::default(), config(&dir, bind)),
                Err(HostError::Bind(_))
            ),
            "{bind}"
        );
    }
}

#[test]
fn a_password_is_not_sent_unencrypted_over_the_office_network() {
    // Refused before anything is sent, so these need no server.
    for url in ["http://192.168.1.5:9", "http://8.8.8.8:9"] {
        assert!(
            matches!(
                sign_in(url, "joe", PW, "cd_x"),
                Err(SignInFailure::Other(m)) if m.contains("Tailscale")
            ),
            "{url}"
        );
        assert!(matches!(
            join(url, "0", PW, "PC"),
            Err(JoinFailure::Other(m)) if m.contains("Tailscale")
        ));
    }
}

#[test]
fn without_people_sign_in_the_routes_are_not_there() {
    let h = support::Harness::start(&[]);
    assert!(matches!(
        sign_in(&h.url, "joe.mocky", PW, "cd_x"),
        Err(SignInFailure::Other(_))
    ));
    let owner = Some(h.token("joe.mocky"));
    let invite = json!({"name": "eve", "role": "ceo"});
    assert_eq!(cmd(&h.url, owner, "host_person_invite", invite).0, 404);
}

/// Four at a time, as many as one address may have waiting.
#[test]
fn guessing_in_parallel_gives_no_extra_guesses() {
    let t = team();
    let mut refused = 0;
    for _ in 0..3 {
        let round: Vec<_> = std::thread::scope(|s| {
            let guesses: Vec<_> = (0..4)
                .map(|_| s.spawn(|| sign_in(&t.url, "joe", "not the password", &t.joe_device)))
                .collect();
            guesses.into_iter().map(|g| g.join().unwrap()).collect()
        });
        refused += round
            .iter()
            .filter(|r| **r == Err(SignInFailure::Refused))
            .count();
    }
    assert_eq!(refused, 5);
}

#[test]
fn a_locked_device_gets_nothing_from_a_poll_that_was_open() {
    let t = team();
    let anna = t.member("anna", "ops");
    let id = t.device_of("anna");
    let mut sink = RemoteSink::new(&t.url, &anna.key).unwrap();
    let poll = std::thread::spawn(move || sink.events_since(0, 20));
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert!(!poll.is_finished(), "the poll waits for a change");
    assert_eq!(t.owner("host_device_lock", json!({"id": id})).0, 200);
    let put = json!({"id": 1, "text": "after the lock"});
    assert_eq!(t.owner("notes_put", put).0, 200);
    assert_eq!(poll.join().unwrap(), Err(SinkError::Unauthorized));
}

#[test]
fn a_change_waiting_in_line_is_dropped_when_its_device_is_locked() {
    let t = team();
    let anna = t.member("anna", "ops");
    let id = t.device_of("anna");
    let pause = || std::thread::sleep(std::time::Duration::from_millis(250));
    let put = json!({"id": 1, "text": "too late"});
    let status = std::thread::scope(|s| {
        s.spawn(|| t.owner("notes_whoami", json!({"hold_ms": 1500})));
        pause();
        let late = s.spawn(|| cmd(&t.url, Some(&anna.key), "notes_put", put).0);
        pause();
        assert_eq!(t.owner("host_device_lock", json!({"id": id})).0, 200);
        assert!(!late.is_finished(), "the change is still waiting");
        late.join().unwrap()
    });
    assert_eq!(status, 401);
}

#[test]
fn an_agent_that_was_an_owner_may_not_use_the_owner_tools() {
    let t = team();
    let mut store = craft_host::users::UserStore::open(&t.users_db).unwrap();
    let (_, token) = store
        .create("bot", craft_host::users::Role::Owner, true)
        .unwrap();
    assert_eq!(cmd(&t.url, Some(&token), "notes_list", json!({})).0, 200);
    assert_eq!(
        cmd(&t.url, Some(&token), "host_device_list", json!({})).0,
        403
    );
}

#[test]
fn an_owner_cannot_lock_themselves_out() {
    let t = team();
    let id = t.device_of("joe");
    assert_eq!(t.owner("host_device_lock", json!({"id": id})).0, 422);
    let disable = json!({"name": "joe", "disabled": true});
    assert_eq!(t.owner("host_user_disable", disable).0, 422);
    let resign = json!({"name": "joe", "role": "ops", "owner": false});
    assert_eq!(t.owner("host_person_role", resign).0, 422);
    let (_, b) = t.owner("notes_whoami", json!({}));
    assert_eq!(b["result"]["role"], "ceo");
}

#[test]
fn a_session_key_is_not_sent_unencrypted_over_the_office_network() {
    let sink = RemoteSink::new("http://192.168.1.5:9", "cs_x");
    assert!(matches!(sink, Err(SinkError::Protocol(m)) if m.contains("Tailscale")));
    // A token host in the office network works as it did.
    assert!(RemoteSink::new("http://192.168.1.5:9", "ch_x").is_ok());
}

/// The whole sign-in with a proxy set, which would read all of it.
#[test]
fn a_proxy_does_not_get_the_password_or_the_session() {
    let proxy = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    proxy.set_nonblocking(true).unwrap();
    let url = format!("http://{}", proxy.local_addr().unwrap());
    let mut child = std::process::Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "a_whole_sign_in", "--ignored"]);
    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
        child.env(name, &url).env(name.to_lowercase(), &url);
    }
    child.env_remove("NO_PROXY").env_remove("no_proxy");
    let mut child = child
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let mut asked = false;
    let status = loop {
        asked |= proxy.accept().is_ok();
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(!asked, "the proxy was used");
    assert!(status.success());
}

/// Runs [`a_whole_sign_in`] in a process of its own and reads its log.
#[test]
fn the_request_log_has_no_secret() {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_whole_sign_in", "--ignored", "--nocapture"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let log = String::from_utf8_lossy(&out.stderr);
    let shown = String::from_utf8_lossy(&out.stdout);
    assert!(log.contains("/sign-in"), "the log was read: {log}");
    let secrets: Vec<&str> = shown
        .lines()
        .filter_map(|l| l.split_once("SECRET ").map(|(_, s)| s.trim()))
        .collect();
    assert_eq!(secrets.len(), 7);
    for s in secrets {
        assert!(!log.contains(s), "a secret is in the log");
    }
}

#[test]
#[ignore = "run by the_request_log_has_no_secret"]
fn a_whole_sign_in() {
    let t = team();
    let (_, b) = t.owner("host_device_invite", json!({"name": "joe"}));
    let code = b["result"]["code"].as_str().unwrap().to_string();
    let _ = join(&t.url, &code, "a wrong password", "PC");
    let _ = sign_in(&t.url, "joe", "a wrong password", &t.joe_device);
    let bot = json!({"name": "bot", "role": "ops"});
    let (_, b) = t.owner("host_agent_create", bot);
    let token = b["result"]["token"].as_str().unwrap();
    let mut sink = RemoteSink::new(&t.url, &t.joe.key).unwrap();
    sink.call("notes_list", &json!({})).unwrap();
    println!();
    for s in [
        PW,
        "a wrong password",
        code.as_str(),
        &t.bootstrap,
        &t.joe_device,
        &t.joe.key,
        token,
    ] {
        println!("SECRET {s}");
    }
}
