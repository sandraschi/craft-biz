//! Invitations, devices, passwords and sessions, without the network.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use chrono::{DateTime, Duration, TimeZone, Utc};
use craft_host::people::{recover_owner, People, SignInError};
use craft_host::users::{Role, UserStore};
use craft_host::HostError;
use std::path::PathBuf;

const PW: &str = "correct horse battery";
const PW2: &str = "another long password";

fn t0() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 23, 12, 0, 0).unwrap()
}

struct Fixture {
    _dir: tempfile::TempDir,
    path: PathBuf,
    p: People,
    /// Device key of the owner `joe`, approved as the first one.
    joe: String,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("users.db");
    let mut p = People::open(&path).unwrap();
    let code = p.invite("joe", Role::Owner, "ceo", t0()).unwrap();
    let joined = p.join(&code, PW, "Office PC", t0()).unwrap();
    assert!(joined.approved, "the first owner has nobody to ask");
    Fixture {
        _dir: dir,
        path,
        p,
        joe: joined.device_key,
    }
}

impl Fixture {
    /// Invite and join `name`; returns the device key and the device id.
    fn join(&mut self, name: &str, approve: bool) -> (String, i64) {
        let code = self.p.invite(name, Role::Member, "ops", t0()).unwrap();
        let joined = self.p.join(&code, PW2, "Laptop", t0()).unwrap();
        assert!(!joined.approved);
        let id = self.device_of(name);
        if approve {
            self.p.approve_device(id).unwrap();
        }
        (joined.device_key, id)
    }

    fn device_of(&self, name: &str) -> i64 {
        let all = self.p.devices().unwrap();
        all.iter().rfind(|d| d.person == name).unwrap().id
    }
}

#[test]
fn an_invitation_works_once_and_only_for_a_day() {
    let mut f = fixture();
    let code = f.p.invite("anna", Role::Member, "ops", t0()).unwrap();
    let late = t0() + Duration::hours(24);
    assert_eq!(f.p.join(&code, PW2, "PC", late), Err(HostError::Auth));
    let code = f.p.invite("anna", Role::Member, "ops", t0()).unwrap();
    // Typed by hand: spaces, no dashes, capitals.
    let typed = format!(" {} ", code.replace('-', " ").to_uppercase());
    let in_time = late - Duration::seconds(1);
    assert_eq!(f.p.join(&typed, PW2, "PC", in_time).unwrap().name, "anna");
    assert_eq!(f.p.join(&code, PW2, "PC", in_time), Err(HostError::Auth));
}

#[test]
fn a_newer_invitation_replaces_the_older_one() {
    let mut f = fixture();
    let old = f.p.invite("anna", Role::Member, "ops", t0()).unwrap();
    let new = f.p.invite("anna", Role::Member, "hr", t0()).unwrap();
    assert_eq!(f.p.join(&old, PW2, "PC", t0()), Err(HostError::Auth));
    f.p.join(&new, PW2, "PC", t0()).unwrap();
    assert!(
        f.p.invite("anna", Role::Member, "ceo", t0()).is_err(),
        "an invitation cannot replace a person"
    );
}

#[test]
fn a_weak_password_does_not_use_up_the_invitation() {
    let mut f = fixture();
    let code = f.p.invite("anna", Role::Member, "ops", t0()).unwrap();
    for (password, device) in [("short", "PC"), (PW2, " "), (PW2, "a\nb")] {
        assert!(matches!(
            f.p.join(&code, password, device, t0()),
            Err(HostError::Invalid(_))
        ));
    }
    assert!(f.p.join(&code, PW2, "PC", t0()).is_ok());
}

#[test]
fn a_new_device_waits_for_approval() {
    let mut f = fixture();
    let (key, id) = f.join("anna", false);
    assert_eq!(
        f.p.sign_in("anna", PW2, &key, t0()),
        Err(SignInError::DeviceWaiting)
    );
    // Without the password nobody learns that the device is known.
    assert_eq!(
        f.p.sign_in("anna", PW, &key, t0()),
        Err(SignInError::Refused)
    );
    f.p.approve_device(id).unwrap();
    let s = f.p.sign_in("anna", PW2, &key, t0()).unwrap();
    let caller = f.p.caller(&s.key, t0()).unwrap().unwrap();
    assert_eq!(
        (caller.name.as_str(), caller.role.as_str()),
        ("anna", "ops")
    );
    assert_eq!(caller.device, Some(id));
    assert_eq!(caller.actor(), "user:anna");
}

#[test]
fn unknown_person_wrong_password_and_unknown_device_look_the_same() {
    let mut f = fixture();
    let (anna, _) = f.join("anna", true);
    let joe = f.joe.clone();
    let unknown = format!("cd_{}", "0".repeat(64));
    for (name, password, device) in [
        ("nobody", PW, joe.as_str()),
        ("joe", PW2, joe.as_str()),
        ("joe", PW, unknown.as_str()),
        ("joe", PW, ""),
        // The right password on somebody else's device.
        ("joe", PW, anna.as_str()),
    ] {
        assert_eq!(
            f.p.sign_in(name, password, device, t0()),
            Err(SignInError::Refused),
            "{name}"
        );
    }
}

#[test]
fn five_wrong_passwords_block_that_device_for_15_minutes_and_no_other() {
    let mut f = fixture();
    let (anna, _) = f.join("anna", true);
    let code = f.p.invite_device("anna", t0()).unwrap();
    let other = f.p.join(&code, PW2, "Home PC", t0()).unwrap().device_key;
    f.p.approve_device(f.device_of("anna")).unwrap();
    for _ in 0..5 {
        assert_eq!(
            f.p.sign_in("anna", PW, &anna, t0()),
            Err(SignInError::Refused)
        );
    }
    let until = t0() + Duration::minutes(15);
    assert_eq!(
        f.p.sign_in("anna", PW2, &anna, t0()),
        Err(SignInError::Blocked { until })
    );
    assert!(f.p.sign_in("anna", PW2, &other, t0()).is_ok());
    assert!(f.p.sign_in("anna", PW2, &anna, until).is_ok());
}

#[test]
fn a_stranger_without_the_device_cannot_block_a_person() {
    let mut f = fixture();
    let joe = f.joe.clone();
    for _ in 0..6 {
        assert_eq!(
            f.p.sign_in("joe", "guess guess guess", "cd_x", t0()),
            Err(SignInError::Refused)
        );
    }
    assert!(f.p.sign_in("joe", PW, &joe, t0()).is_ok());
}

#[test]
fn locking_a_device_ends_its_session_at_once() {
    let mut f = fixture();
    let (anna, id) = f.join("anna", true);
    let s = f.p.sign_in("anna", PW2, &anna, t0()).unwrap();
    f.p.lock_device(id).unwrap();
    assert_eq!(f.p.caller(&s.key, t0()).unwrap(), None);
    assert_eq!(
        f.p.sign_in("anna", PW2, &anna, t0()),
        Err(SignInError::Refused)
    );
    // Approving again lets the device back in, but not the old session.
    f.p.approve_device(id).unwrap();
    assert_eq!(f.p.caller(&s.key, t0()).unwrap(), None);
    assert!(f.p.sign_in("anna", PW2, &anna, t0()).is_ok());
}

#[test]
fn a_disabled_person_is_out_at_once_and_a_role_change_counts_at_once() {
    let mut f = fixture();
    let (anna, _) = f.join("anna", true);
    let s = f.p.sign_in("anna", PW2, &anna, t0()).unwrap();
    f.p.set_app_role("anna", "hr").unwrap();
    assert_eq!(f.p.caller(&s.key, t0()).unwrap().unwrap().role, "hr");
    f.p.users_mut().set_disabled("anna", true).unwrap();
    assert_eq!(f.p.caller(&s.key, t0()).unwrap(), None);
    assert_eq!(
        f.p.sign_in("anna", PW2, &anna, t0()),
        Err(SignInError::Refused)
    );
    f.p.users_mut().set_disabled("anna", false).unwrap();
    assert_eq!(f.p.caller(&s.key, t0()).unwrap(), None);
}

#[test]
fn a_session_ends_after_12_hours_or_on_sign_out() {
    let mut f = fixture();
    let joe = f.joe.clone();
    let s = f.p.sign_in("joe", PW, &joe, t0()).unwrap();
    assert_eq!(s.expires, t0() + Duration::hours(12));
    let last = s.expires - Duration::seconds(1);
    assert!(f.p.caller(&s.key, last).unwrap().is_some());
    assert_eq!(f.p.caller(&s.key, s.expires).unwrap(), None);
    let s = f.p.sign_in("joe", PW, &joe, t0()).unwrap();
    f.p.sign_out(&s.key).unwrap();
    assert_eq!(f.p.caller(&s.key, t0()).unwrap(), None);
}

#[test]
fn a_second_device_needs_a_code_and_the_password() {
    let mut f = fixture();
    let code = f.p.invite_device("joe", t0()).unwrap();
    assert!(matches!(
        f.p.join(&code, PW2, "Laptop", t0()),
        Err(HostError::Invalid(_))
    ));
    let joined = f.p.join(&code, PW, "Laptop", t0()).unwrap();
    assert!(!joined.approved, "joe approves it from the first device");
    let old = f.joe.clone();
    assert!(f.p.sign_in("joe", PW, &old, t0()).is_ok());
    // Five wrong passwords use up a code.
    let code = f.p.invite_device("joe", t0()).unwrap();
    for _ in 0..5 {
        assert!(f.p.join(&code, PW2, "Laptop", t0()).is_err());
    }
    assert_eq!(f.p.join(&code, PW, "Laptop", t0()), Err(HostError::Auth));
}

#[test]
fn a_reset_sets_a_new_password_and_ends_the_sessions() {
    let mut f = fixture();
    let (anna, _) = f.join("anna", true);
    let s = f.p.sign_in("anna", PW2, &anna, t0()).unwrap();
    let code = f.p.invite_reset("anna", t0()).unwrap();
    assert!(f.p.caller(&s.key, t0()).unwrap().is_some());
    f.p.join(&code, "a third long password", "Laptop", t0())
        .unwrap();
    assert_eq!(f.p.caller(&s.key, t0()).unwrap(), None);
    assert_eq!(
        f.p.sign_in("anna", PW2, &anna, t0()),
        Err(SignInError::Refused)
    );
    assert!(f
        .p
        .sign_in("anna", "a third long password", &anna, t0())
        .is_ok());
    assert!(f.p.invite_reset("nobody", t0()).is_err());
}

#[test]
fn no_secret_is_readable_in_the_users_file() {
    let mut f = fixture();
    let joe = f.joe.clone();
    let open_code = f.p.invite("anna", Role::Member, "ops", t0()).unwrap();
    let s = f.p.sign_in("joe", PW, &joe, t0()).unwrap();
    let mut bytes = Vec::new();
    for ext in ["", "-wal"] {
        let file = PathBuf::from(format!("{}{ext}", f.path.display()));
        bytes.extend(std::fs::read(file).unwrap_or_default());
    }
    let holds = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(holds("Office PC"), "the search looks at the real content");
    for secret in [
        PW,
        joe.trim_start_matches("cd_"),
        s.key.trim_start_matches("cs_"),
        &open_code,
        &open_code.replace('-', ""),
    ] {
        assert!(!holds(secret));
    }
}

#[test]
fn a_users_file_from_v0_3_10_opens_and_its_tokens_still_work() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("users.db");
    // The table exactly as v0.3.10 made it, with a user holding "ch_00..".
    let token = format!("ch_{}", "0".repeat(64));
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(
        "CREATE TABLE users (
             id INTEGER PRIMARY KEY,
             name TEXT NOT NULL UNIQUE,
             role TEXT NOT NULL CHECK (role IN ('owner','member','viewer')),
             token_sha256 TEXT NOT NULL UNIQUE,
             disabled INTEGER NOT NULL DEFAULT 0,
             is_agent INTEGER NOT NULL DEFAULT 0,
             created_at TEXT NOT NULL
         );",
    )
    .unwrap();
    use sha2::Digest;
    let hash = hex::encode(sha2::Sha256::digest(token.as_bytes()));
    old.execute(
        "INSERT INTO users (name, role, token_sha256, created_at) VALUES ('joe', 'owner', ?1, '')",
        [hash],
    )
    .unwrap();
    drop(old);
    for _ in 0..2 {
        let store = UserStore::open(&path).unwrap();
        let joe = store.authenticate(&token).unwrap().unwrap();
        assert_eq!((joe.name.as_str(), joe.app_role.as_str()), ("joe", ""));
    }
}

#[test]
fn an_agent_gets_a_role_but_no_invitation() {
    let mut f = fixture();
    let token = f.p.create_agent("bot", "viewer").unwrap();
    let user = f.p.users().authenticate(&token).unwrap().unwrap();
    assert!(user.is_agent);
    assert_eq!(
        (user.role, user.app_role.as_str()),
        (Role::Member, "viewer")
    );
    assert!(f.p.invite_reset("bot", t0()).is_err());
    assert!(f.p.invite_device("bot", t0()).is_err());
}

/// Somebody who can sign in must be left to approve devices.
#[test]
fn the_last_owner_who_can_sign_in_cannot_be_shut_out() {
    let mut f = fixture();
    let joe_pc = f.device_of("joe");
    // An owner whose device still waits can approve nobody.
    let code = f.p.invite("anna", Role::Owner, "ceo", t0()).unwrap();
    f.p.join(&code, PW2, "Laptop", t0()).unwrap();
    assert!(f.p.lock_device(joe_pc).is_err());
    assert!(f.p.set_disabled("joe", true).is_err());
    assert!(f.p.set_role("joe", Role::Member).is_err());
    let joe = f.joe.clone();
    let s = f.p.sign_in("joe", PW, &joe, t0()).unwrap();
    let caller = f.p.caller(&s.key, t0()).unwrap().unwrap();
    assert_eq!(caller.host_role, Role::Owner);
    // Once she can sign in, he may go.
    f.p.approve_device(f.device_of("anna")).unwrap();
    f.p.lock_device(joe_pc).unwrap();
    assert_eq!(f.p.caller(&s.key, t0()), Ok(None));
    f.p.set_disabled("joe", true).unwrap();
}

#[test]
fn an_owner_who_lost_everything_gets_back_in_from_the_server() {
    let mut f = fixture();
    let joe = f.joe.clone();
    let old = f.p.sign_in("joe", PW, &joe, t0()).unwrap();
    let code = recover_owner(&f.path, "joe", "ceo").unwrap();
    let now = Utc::now();
    let joined = f.p.join(&code, PW2, "New PC", now).unwrap();
    assert!(joined.approved);
    assert!(f.p.sign_in("joe", PW2, &joined.device_key, now).is_ok());
    // The old password is worth nothing on the lost PC, nor is its session.
    assert_eq!(f.p.caller(&old.key, t0()), Ok(None));
    assert_eq!(f.p.sign_in("joe", PW, &joe, now), Err(SignInError::Refused));
    // An agent never becomes an owner this way.
    f.p.create_agent("bot", "ops").unwrap();
    assert!(recover_owner(&f.path, "bot", "ceo").is_err());
}

/// A store that had only tokens has no owner who could invite anyone.
#[test]
fn a_token_store_gets_its_first_owner_from_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("users.db");
    let mut store = UserStore::open(&path).unwrap();
    store.create("joe", Role::Owner, false).unwrap();
    let code = recover_owner(&path, "joe", "ceo").unwrap();
    let mut p = People::open(&path).unwrap();
    let now = Utc::now();
    let joined = p.join(&code, PW, "Office PC", now).unwrap();
    let s = p.sign_in("joe", PW, &joined.device_key, now).unwrap();
    assert_eq!(s.role, "ceo");
}
