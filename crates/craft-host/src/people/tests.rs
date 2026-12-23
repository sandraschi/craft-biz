//! What only shows between the steps of a sign-in.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

const PW: &str = "correct horse battery";

#[test]
fn a_device_locked_while_the_password_is_checked_gets_no_session() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = People::open(&dir.path().join("users.db")).unwrap();
    let now = Utc::now();
    let code = p.invite("joe", Role::Owner, "ceo", now).unwrap();
    p.join(&code, PW, "Office PC", now).unwrap();
    let code = p.invite("anna", Role::Member, "ops", now).unwrap();
    let anna = p.join(&code, PW, "Laptop", now).unwrap().device_key;
    let id = p.devices().unwrap().last().unwrap().id;
    p.approve_device(id).unwrap();

    let attempt = p.begin_sign_in("anna", &anna, now).unwrap();
    p.lock_device(id).unwrap();
    let late = p.finish_sign_in(attempt, true, now);
    assert_eq!(late, Err(SignInError::Refused));

    let attempt = p.begin_sign_in("anna", &anna, now);
    assert!(attempt.unwrap().device.is_none(), "locked");
    p.approve_device(id).unwrap();
    let attempt = p.begin_sign_in("anna", &anna, now).unwrap();
    p.set_disabled("anna", true).unwrap();
    let late = p.finish_sign_in(attempt, true, now);
    assert_eq!(late, Err(SignInError::Refused));
}

/// An early answer would tell a stranger which names and devices exist.
#[test]
fn an_unknown_name_or_device_still_goes_to_the_password_check() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = People::open(&dir.path().join("users.db")).unwrap();
    let now = Utc::now();
    let code = p.invite("joe", Role::Owner, "ceo", now).unwrap();
    let joe = p.join(&code, PW, "Office PC", now).unwrap().device_key;
    for (name, device) in [("nobody", joe.as_str()), ("joe", "cd_x")] {
        let attempt = p.begin_sign_in(name, device, now).unwrap();
        assert_eq!(attempt.work(PW), Ok(false));
    }
}
