#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod support;

#[test]
fn smoke_passes_on_notes_app() {
    let r = craft_host::smoke(support::NotesApp::default()).unwrap();
    assert_eq!(r["ok"], true, "{r}");
    let checks = r["checks"].as_array().unwrap();
    assert_eq!(checks.len(), 5, "{r}");
    assert!(checks.iter().all(|c| c["ok"] == true), "{r}");
}
