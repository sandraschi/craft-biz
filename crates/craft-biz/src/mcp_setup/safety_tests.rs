//! What setup must not break in a user's client files.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("craft-mcp-safe-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::write(&path, text).unwrap();
        path
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn entry() -> ServerEntry {
    ServerEntry {
        server_name: "devcraft".into(),
        command: r"C:\New\devcraft-mcp.exe".into(),
        args: vec!["--allow-path".into(), r"D:\ok".into()],
    }
}

const ADD: SetupOptions = SetupOptions {
    dry_run: false,
    force: false,
    remove: false,
};
const FORCE: SetupOptions = SetupOptions { force: true, ..ADD };
const REMOVE: SetupOptions = SetupOptions {
    remove: true,
    ..ADD
};

fn run(kind: ClientKind, path: &Path, opts: &SetupOptions) -> SetupAction {
    apply_to_file(kind, path, &entry(), opts).unwrap().action
}

fn codex(path: &Path, opts: &SetupOptions) -> (SetupAction, String) {
    let action = run(ClientKind::Codex, path, opts);
    (action, fs::read_to_string(path).unwrap())
}

/// The file as Codex reads it: a second definition of the server is a parse error.
fn read_toml(text: &str) -> toml_edit::DocumentMut {
    text.parse().unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn command(text: &str, server: &str) -> String {
    let doc = read_toml(text);
    doc["mcp_servers"][server]["command"]
        .as_str()
        .unwrap_or_else(|| panic!("{server} has no command\n{text}"))
        .to_string()
}

const OLD: &str = "command = 'C:\\Old\\devcraft-mcp.exe'\nargs = ['--allow-path', 'D:\\ok']\n";

#[test]
fn codex_entry_is_found_however_its_name_is_written() {
    let p = Place::new("quoted");
    for header in [
        "[mcp_servers.\"devcraft\"]",
        "[mcp_servers.'devcraft']",
        "[\"mcp_servers\".devcraft]",
        "[ mcp_servers . devcraft ]",
    ] {
        let path = p.file("config.toml", &format!("model = \"x\"\n\n{header}\n{OLD}"));
        let (action, text) = codex(&path, &ADD);
        assert_eq!(action, SetupAction::UpdatedPath, "{header}");
        assert_eq!(command(&text, "devcraft"), entry().command);
        assert_eq!(codex(&path, &ADD).0, SetupAction::Unchanged, "{header}");

        let (action, text) = codex(&path, &REMOVE);
        assert_eq!(action, SetupAction::Removed, "{header}");
        assert!(!text.contains("devcraft"), "{text}");
        assert_eq!(read_toml(&text)["model"].as_str(), Some("x"));
    }
}

#[test]
fn codex_servers_in_an_inline_table_stay_valid() {
    let p = Place::new("inline");
    let path = p.file(
        "config.toml",
        "mcp_servers = { other = { command = \"keep\" } }\n\n[tui]\ntheme = \"dark\"\n",
    );
    let (action, text) = codex(&path, &ADD);
    assert_eq!(action, SetupAction::Added);
    assert_eq!(command(&text, "devcraft"), entry().command);
    assert_eq!(command(&text, "other"), "keep");

    let (action, text) = codex(&path, &REMOVE);
    assert_eq!(action, SetupAction::Removed);
    assert!(!text.contains("devcraft"), "{text}");
    assert_eq!(command(&text, "other"), "keep");
    assert_eq!(read_toml(&text)["tui"]["theme"].as_str(), Some("dark"));
}

#[test]
fn codex_entry_in_dotted_keys_is_replaced_not_doubled() {
    let p = Place::new("dotted");
    let path = p.file(
        "config.toml",
        "mcp_servers.devcraft.command = \"old\"\nmcp_servers.other.command = \"keep\"\n",
    );
    assert_eq!(codex(&path, &ADD).0, SetupAction::SkippedCustom);
    let (action, text) = codex(&path, &FORCE);
    assert_eq!(action, SetupAction::UpdatedPath);
    assert_eq!(command(&text, "devcraft"), entry().command);
    assert_eq!(command(&text, "other"), "keep");

    // Another server in dotted keys, ours not there yet.
    let path = p.file("config.toml", "mcp_servers.other.command = \"keep\"\n");
    let (action, text) = codex(&path, &ADD);
    assert_eq!(action, SetupAction::Added);
    assert_eq!(command(&text, "devcraft"), entry().command);
    assert_eq!(command(&text, "other"), "keep");
}

#[test]
fn codex_force_replaces_the_subtables_too() {
    let p = Place::new("subtables");
    for raw in [
        "[mcp_servers.devcraft]\ncommand = \"old\"\n\n[mcp_servers.devcraft.env]\nKEY = \"v\"\n",
        "[mcp_servers.devcraft.env]\nKEY = \"v\"\n",
    ] {
        let path = p.file("config.toml", &format!("{raw}\n[last]\nx = 1\n"));
        assert_eq!(codex(&path, &ADD).0, SetupAction::SkippedCustom);
        let (action, text) = codex(&path, &FORCE);
        assert_eq!(action, SetupAction::UpdatedPath);
        assert!(!text.contains("KEY"), "{text}");
        assert_eq!(command(&text, "devcraft"), entry().command);
        assert_eq!(read_toml(&text)["last"]["x"].as_integer(), Some(1));
    }
}

#[test]
fn codex_comments_and_line_ends_stay() {
    let p = Place::new("comments");
    let raw = format!(
        "# my settings\n\n[mcp_servers.devcraft] # mine\n{OLD}\n# about b\n[b]\nx = 1 # one\n# the end\n"
    )
    .replace('\n', "\r\n");
    let path = p.file("config.toml", &raw);
    let (action, text) = codex(&path, &ADD);
    assert_eq!(action, SetupAction::UpdatedPath);
    for kept in ["# my settings", "# mine", "# about b", "# one", "# the end"] {
        assert!(text.contains(kept), "{kept} lost: {text}");
    }
    let (_, text) = codex(&path, &REMOVE);
    for kept in ["# my settings", "# about b", "# one", "# the end"] {
        assert!(text.contains(kept), "{kept} lost: {text}");
    }
    assert!(!text.replace("\r\n", "").contains('\n'), "{text:?}");

    // Adding leaves what is there exactly as it was.
    let path = p.file("config.toml", "# only a comment\n");
    let (_, text) = codex(&path, &ADD);
    assert!(text.starts_with("# only a comment\n"), "{text}");
}

#[test]
fn codex_text_of_the_user_keeps_its_value() {
    let p = Place::new("values");
    // Mixed line ends, and text that looks like the mark `removed` uses.
    let ours = format!("[mcp_servers.devcraft]\n{OLD}");
    for (user, value) in [
        ("a = \"\"\"x\ny\n\"\"\"\r\n", "x\ny\n"),
        (
            "a = '''x #craft-setup-removes-this-line\ny'''\n",
            "x #craft-setup-removes-this-line\ny",
        ),
    ] {
        for (raw, opts) in [
            (user.to_string(), &ADD),
            (format!("{user}{ours}"), &ADD),
            (format!("{user}{ours}"), &REMOVE),
        ] {
            let path = p.file("config.toml", &raw);
            let (_, text) = codex(&path, opts);
            assert_eq!(read_toml(&text)["a"].as_str(), Some(value), "{raw:?}");
        }
    }
}

#[test]
fn codex_file_that_is_not_understood_stays_untouched() {
    let p = Place::new("broken");
    for raw in [
        "[mcp_servers.devcraft\ncommand = 1\n",
        "mcp_servers = 3\n",
        "[[mcp_servers]]\nname = \"x\"\n",
    ] {
        let path = p.file("config.toml", raw);
        for opts in [&ADD, &FORCE] {
            let (action, text) = codex(&path, opts);
            assert_eq!(action, SetupAction::SkippedUnparseable, "{raw}");
            assert_eq!(text, raw);
        }
    }
}

#[test]
fn nothing_to_remove_in_a_file_that_does_not_name_the_server() {
    let p = Place::new("unread");
    for (kind, name, ours, other) in [
        (
            ClientKind::Codex,
            "config.toml",
            "[mcp_servers.devcraft\n",
            "a = [\n",
        ),
        (
            ClientKind::Cursor,
            "mcp.json",
            "{ \"mcpServers\": { \"devcraft\": {} }, // x\n}",
            "{ // x\n}",
        ),
    ] {
        for (raw, expected) in [
            (ours, SetupAction::SkippedUnparseable),
            (other, SetupAction::Unchanged),
        ] {
            let path = p.file(name, raw);
            assert_eq!(run(kind, &path, &REMOVE), expected, "{raw}");
            assert_eq!(fs::read_to_string(&path).unwrap(), raw);
        }
        // Adding needs a file that can be read.
        let path = p.file(name, other);
        assert_eq!(run(kind, &path, &ADD), SetupAction::SkippedUnparseable);
    }
}

#[test]
fn a_commented_file_is_skipped_only_when_it_would_change() {
    let p = Place::new("jsonc");
    let raw = "{\n  // mine\n  \"servers\": {}\n}\n";
    let path = p.file("mcp.json", raw);
    assert_eq!(
        run(ClientKind::VsCode, &path, &REMOVE),
        SetupAction::Unchanged
    );
    assert_eq!(
        run(ClientKind::VsCode, &path, &ADD),
        SetupAction::SkippedCustom
    );
    let dry = SetupOptions {
        dry_run: true,
        ..ADD
    };
    assert_eq!(
        run(ClientKind::VsCode, &path, &dry),
        SetupAction::SkippedCustom
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), raw);
    assert_eq!(run(ClientKind::VsCode, &path, &FORCE), SetupAction::Added);

    let same = format!("// mine\n{}", fs::read_to_string(&path).unwrap());
    let path = p.file("mcp.json", &same);
    assert_eq!(run(ClientKind::VsCode, &path, &ADD), SetupAction::Unchanged);
}

#[test]
fn every_change_keeps_its_own_backup() {
    let p = Place::new("backups");
    let path = p.file("mcp.json", "{\"first\": 1}\n");
    for n in 0..4 {
        let entry = ServerEntry {
            server_name: format!("craft-{n}"),
            ..entry()
        };
        apply_to_file(ClientKind::Cursor, &path, &entry, &ADD).unwrap();
    }
    let backups: Vec<String> = fs::read_dir(&p.0)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
        .map(|e| fs::read_to_string(e.path()).unwrap())
        .collect();
    assert_eq!(backups.len(), 4);
    assert!(backups.iter().any(|b| b == "{\"first\": 1}\n"));
}

#[test]
fn the_message_says_what_force_overwrites() {
    let text = left_unchanged(&["cursor".into(), "zed".into()]);
    for part in ["cursor, zed", "--force", "folder lock", "comments"] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[cfg(unix)]
#[test]
fn a_private_file_stays_private() {
    use std::os::unix::fs::PermissionsExt;
    let p = Place::new("mode");
    for (name, kind, text) in [
        ("mcp.json", ClientKind::Cursor, "{}"),
        ("config.toml", ClientKind::Codex, "a = 1\n"),
    ] {
        for mode in [0o600, 0o640] {
            let path = p.file(name, text);
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
            assert_eq!(run(kind, &path, &ADD), SetupAction::Added);
            for found in fs::read_dir(&p.0).unwrap().flatten() {
                let have = found.metadata().unwrap().permissions().mode() & 0o777;
                assert_eq!(have, mode, "{}", found.path().display());
                fs::remove_file(found.path()).unwrap();
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn a_linked_file_stays_a_link() {
    let p = Place::new("link");
    let real = p.0.join("dotfiles");
    fs::create_dir_all(&real).unwrap();
    fs::write(real.join("mcp.json"), "{}").unwrap();
    let link = p.0.join("mcp.json");
    std::os::unix::fs::symlink(real.join("mcp.json"), &link).unwrap();
    assert_eq!(run(ClientKind::Cursor, &link, &ADD), SetupAction::Added);
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert!(fs::read_to_string(real.join("mcp.json"))
        .unwrap()
        .contains("devcraft"));

    // The folder of the link may be open to others, the one of the file is not.
    let backups = |dir: &Path| {
        fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".bak"))
            .count()
    };
    assert_eq!((backups(&p.0), backups(&real)), (0, 1));

    // A link to nowhere is an error, not a new file in its place.
    fs::remove_file(real.join("mcp.json")).unwrap();
    assert!(apply_to_file(ClientKind::Cursor, &link, &entry(), &ADD).is_err());
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
}

/// Needs the right to give files away, so it only says something when run as root.
#[cfg(unix)]
#[test]
fn a_file_keeps_its_owner() {
    use std::os::unix::fs::{chown, MetadataExt};
    let p = Place::new("owner");
    let path = p.file("mcp.json", "{}");
    if chown(&path, Some(12345), Some(12346)).is_err() {
        return;
    }
    assert_eq!(run(ClientKind::Cursor, &path, &ADD), SetupAction::Added);
    for found in fs::read_dir(&p.0).unwrap().flatten() {
        let meta = found.metadata().unwrap();
        assert_eq!((meta.uid(), meta.gid()), (12345, 12346), "{found:?}");
    }
}
