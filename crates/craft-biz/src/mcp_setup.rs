//! Atomic MCP client configuration manager (`mcp setup` + GUI Connect AI Assistants).
//!
//! Discovers installed AI clients (Antigravity, Claude Desktop including MSIX Store
//! installs, Claude Code, Cursor, OpenCode, Codex, Gemini CLI, Windsurf, VS Code,
//! Copilot CLI, Zed) and atomically writes or removes one craft server entry while
//! preserving all other servers, custom user edits, and timestamped `.bak` backups.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::confine::plain;

mod codex;

/// Supported MCP client identifiers (`--client <id>`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ClientKind {
    Antigravity,
    ClaudeDesktop,
    ClaudeCode,
    Cursor,
    OpenCode,
    Codex,
    GeminiCli,
    Windsurf,
    VsCode,
    Copilot,
    Zed,
}

impl ClientKind {
    pub const ALL: [ClientKind; 11] = [
        ClientKind::Antigravity,
        ClientKind::ClaudeDesktop,
        ClientKind::ClaudeCode,
        ClientKind::Cursor,
        ClientKind::OpenCode,
        ClientKind::Codex,
        ClientKind::GeminiCli,
        ClientKind::Windsurf,
        ClientKind::VsCode,
        ClientKind::Copilot,
        ClientKind::Zed,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Antigravity => "antigravity",
            Self::ClaudeDesktop => "claude-desktop",
            Self::ClaudeCode => "claude-code",
            Self::Cursor => "cursor",
            Self::OpenCode => "opencode",
            Self::Codex => "codex",
            Self::GeminiCli => "gemini",
            Self::Windsurf => "windsurf",
            Self::VsCode => "vscode",
            Self::Copilot => "copilot",
            Self::Zed => "zed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Antigravity => "Antigravity",
            Self::ClaudeDesktop => "Claude Desktop",
            Self::ClaudeCode => "Claude Code",
            Self::Cursor => "Cursor",
            Self::OpenCode => "OpenCode",
            Self::Codex => "Codex",
            Self::GeminiCli => "Gemini CLI",
            Self::Windsurf => "Windsurf",
            Self::VsCode => "VS Code",
            Self::Copilot => "GitHub Copilot CLI",
            Self::Zed => "Zed",
        }
    }

    pub fn parse(s: &str) -> Result<Self, String> {
        let lower = s.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|c| c.id() == lower)
            .ok_or_else(|| {
                let valid: Vec<&str> = Self::ALL.into_iter().map(Self::id).collect();
                format!(
                    "unknown client `{s}`; expected one of: {}",
                    valid.join(", ")
                )
            })
    }
}

/// The craft MCP server entry to install into clients.
#[derive(Debug, Clone)]
pub struct ServerEntry {
    pub server_name: String,
    pub command: String,
    pub args: Vec<String>,
}

/// Current state of a discovered client configuration target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum EntryStatus {
    Connected,
    Custom,
    NotConfigured,
    Unparseable,
}

#[derive(Debug, Clone, Serialize)]
pub struct ClientTarget {
    pub client: ClientKind,
    pub id: &'static str,
    pub label: &'static str,
    pub config_path: PathBuf,
    pub status: EntryStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum SetupAction {
    Added,
    UpdatedPath,
    Removed,
    Unchanged,
    SkippedCustom,
    SkippedUnparseable,
    DryRunAdd,
    DryRunUpdate,
    DryRunRemove,
}

#[derive(Debug, Clone, Serialize)]
pub struct SetupOutcome {
    pub client: &'static str,
    pub config_path: PathBuf,
    pub action: SetupAction,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct SetupOptions {
    pub dry_run: bool,
    pub force: bool,
    pub remove: bool,
}

/// Discover installed client config locations on this machine and inspect their status.
pub fn discover_clients(entry: &ServerEntry) -> Vec<ClientTarget> {
    let mut targets = Vec::new();
    for kind in ClientKind::ALL {
        for path in candidate_paths(kind) {
            let installed = is_client_installed(kind, &path);
            if !installed {
                continue;
            }
            let status = inspect_status(kind, &path, entry);
            targets.push(ClientTarget {
                client: kind,
                id: kind.id(),
                label: kind.label(),
                config_path: path,
                status,
            });
        }
    }
    targets
}

fn is_client_installed(kind: ClientKind, path: &Path) -> bool {
    if path.exists() {
        return true;
    }
    if kind == ClientKind::ClaudeCode {
        // `~/.claude.json` lives directly in `$HOME`; require `~/.claude/` to exist so we
        // never create an orphan `~/.claude.json` on PCs without Claude Code.
        return path
            .parent()
            .is_some_and(|home| home.join(".claude").is_dir());
    }
    path.parent().is_some_and(Path::is_dir)
}

/// Apply setup (add, refresh path, or remove) to one specific client config path.
pub fn apply_to_file(
    kind: ClientKind,
    path: &Path,
    entry: &ServerEntry,
    opts: &SetupOptions,
) -> Result<SetupOutcome, String> {
    let stamp_before = file_stamp(path);
    match kind {
        ClientKind::Codex => codex::apply(path, entry, opts, stamp_before),
        _ => apply_json_file(kind, path, entry, opts, stamp_before),
    }
}

/// Run setup across all discovered clients (or one named client).
pub fn run_setup(
    entry: &ServerEntry,
    filter: Option<ClientKind>,
    opts: &SetupOptions,
) -> Vec<Result<SetupOutcome, String>> {
    discover_clients(entry)
        .into_iter()
        .filter(|t| filter.is_none_or(|f| f == t.client))
        .map(|t| apply_to_file(t.client, &t.config_path, entry, opts))
        .collect()
}

/// What to tell the user about the entries setup did not change.
pub fn left_unchanged(left: &[String]) -> String {
    format!(
        "not changed: {} (reasons above). Where --force is offered, it replaces the whole entry, \
         with its folder lock and your own additions, and can drop the comments in that file; \
         a backup is kept. Use --client to limit it to one client.",
        left.join(", ")
    )
}

/// Render a copy-paste JSON snippet for manual MCP client setup.
pub fn manual_snippet(entry: &ServerEntry) -> String {
    let obj = json!({
        "mcpServers": {
            entry.server_name.clone(): {
                "command": entry.command,
                "args": entry.args
            }
        }
    });
    serde_json::to_string_pretty(&obj).unwrap_or_else(|_| obj.to_string())
}

fn root_key(kind: ClientKind) -> &'static str {
    match kind {
        ClientKind::OpenCode => "mcp",
        ClientKind::Zed => "context_servers",
        ClientKind::VsCode => "servers",
        _ => "mcpServers",
    }
}

fn entry_json(kind: ClientKind, entry: &ServerEntry) -> Value {
    match kind {
        ClientKind::OpenCode => {
            let mut cmd = Vec::with_capacity(entry.args.len() + 1);
            cmd.push(entry.command.clone());
            cmd.extend(entry.args.iter().cloned());
            json!({ "type": "local", "command": cmd, "enabled": true })
        }
        ClientKind::Zed => json!({
            "command": { "path": entry.command, "args": entry.args }
        }),
        ClientKind::VsCode => json!({
            "type": "stdio",
            "command": entry.command,
            "args": entry.args
        }),
        _ => json!({
            "command": entry.command,
            "args": entry.args
        }),
    }
}

/// Strict check that `existing` contains ONLY our managed keys and exact managed args
/// (preserving any entry where the user added `env`, `disabled`, `alwaysAllow`, `cwd`, etc.).
fn matches_managed_entry(kind: ClientKind, existing: &Value, desired: &ServerEntry) -> bool {
    let Some(obj) = existing.as_object() else {
        return false;
    };
    let eq_args = |arr: &[Value]| -> bool {
        arr.len() == desired.args.len()
            && arr
                .iter()
                .zip(&desired.args)
                .all(|(v, expected)| v.as_str() == Some(expected.as_str()))
    };
    match kind {
        ClientKind::OpenCode => {
            if obj.len() != 3
                || obj.get("type").and_then(Value::as_str) != Some("local")
                || obj.get("enabled").and_then(Value::as_bool) != Some(true)
            {
                return false;
            }
            let Some(arr) = obj.get("command").and_then(Value::as_array) else {
                return false;
            };
            arr.first().and_then(Value::as_str).is_some() && arr.get(1..).is_some_and(eq_args)
        }
        ClientKind::Zed => {
            if obj.len() != 1 {
                return false;
            }
            let Some(cmd) = obj.get("command").and_then(Value::as_object) else {
                return false;
            };
            if cmd.len() != 2 || cmd.get("path").and_then(Value::as_str).is_none() {
                return false;
            }
            cmd.get("args")
                .and_then(Value::as_array)
                .is_some_and(|a| eq_args(a))
        }
        ClientKind::VsCode => {
            let valid_len = (obj.len() == 3
                && obj.get("type").and_then(Value::as_str) == Some("stdio"))
                || obj.len() == 2;
            if !valid_len || obj.get("command").and_then(Value::as_str).is_none() {
                return false;
            }
            obj.get("args")
                .and_then(Value::as_array)
                .is_some_and(|a| eq_args(a))
        }
        _ => {
            if obj.len() != 2 || obj.get("command").and_then(Value::as_str).is_none() {
                return false;
            }
            obj.get("args")
                .and_then(Value::as_array)
                .is_some_and(|a| eq_args(a))
        }
    }
}

/// Strip `//` line comments, `/* */` block comments, and trailing commas for JSONC reading.
fn strip_jsonc(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    let mut in_str = false;
    let mut esc = false;
    while i < chars.len() {
        let ch = chars.get(i).copied().unwrap_or('\0');
        if in_str {
            out.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if ch == '"' {
            in_str = true;
            out.push(ch);
            i += 1;
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'/') {
            i += 2;
            while i < chars.len() && chars.get(i) != Some(&'\n') {
                i += 1;
            }
            continue;
        }
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len()
                && !(chars.get(i) == Some(&'*') && chars.get(i + 1) == Some(&'/'))
            {
                i += 1;
            }
            i = (i + 2).min(chars.len());
            continue;
        }
        out.push(ch);
        i += 1;
    }
    // Strip trailing commas before `}` or `]`.
    let mut cleaned = String::with_capacity(out.len());
    let oc: Vec<char> = out.chars().collect();
    let mut j = 0;
    in_str = false;
    esc = false;
    while j < oc.len() {
        let ch = oc.get(j).copied().unwrap_or('\0');
        if in_str {
            cleaned.push(ch);
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            j += 1;
            continue;
        }
        if ch == '"' {
            in_str = true;
            cleaned.push(ch);
            j += 1;
            continue;
        }
        if ch == ',' {
            let mut k = j + 1;
            while k < oc.len() && oc.get(k).is_some_and(|c| c.is_whitespace()) {
                k += 1;
            }
            if matches!(oc.get(k), Some('}' | ']')) {
                j += 1;
                continue;
            }
        }
        cleaned.push(ch);
        j += 1;
    }
    cleaned
}

fn parse_client_json(kind: ClientKind, raw: &str) -> Option<(Value, bool)> {
    if let Ok(v) = serde_json::from_str::<Value>(raw) {
        return v.is_object().then_some((v, false));
    }
    if matches!(
        kind,
        ClientKind::VsCode | ClientKind::Zed | ClientKind::OpenCode
    ) {
        let stripped = strip_jsonc(raw);
        if let Ok(v) = serde_json::from_str::<Value>(&stripped) {
            return v.is_object().then_some((v, true));
        }
    }
    None
}

fn inspect_status(kind: ClientKind, path: &Path, entry: &ServerEntry) -> EntryStatus {
    if !path.exists() {
        return EntryStatus::NotConfigured;
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return EntryStatus::Unparseable;
    };
    if kind == ClientKind::Codex {
        return codex::status(&raw, entry);
    }
    let Some((val, _had_comments)) = parse_client_json(kind, &raw) else {
        return EntryStatus::Unparseable;
    };
    let Some(existing) = val
        .get(root_key(kind))
        .and_then(|m| m.get(&entry.server_name))
    else {
        return EntryStatus::NotConfigured;
    };
    if *existing == entry_json(kind, entry) {
        EntryStatus::Connected
    } else {
        EntryStatus::Custom
    }
}

/// For a file that cannot be read as what it should be: without our name in it, there is
/// nothing of ours to remove, and that is no failure.
fn nothing_to_remove(raw: &str, entry: &ServerEntry, opts: &SetupOptions) -> bool {
    opts.remove && !raw.contains(&entry.server_name)
}

fn apply_json_file(
    kind: ClientKind,
    path: &Path,
    entry: &ServerEntry,
    opts: &SetupOptions,
    stamp_before: Option<(u64, SystemTime)>,
) -> Result<SetupOutcome, String> {
    let (mut root, had_comments) = if path.exists() {
        let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        match parse_client_json(kind, &raw) {
            Some(pair) => pair,
            None if nothing_to_remove(&raw, entry, opts) => {
                return Ok(SetupOutcome {
                    client: kind.id(),
                    config_path: path.to_path_buf(),
                    action: SetupAction::Unchanged,
                    detail: "entry not present".into(),
                });
            }
            None => {
                return Ok(SetupOutcome {
                    client: kind.id(),
                    config_path: path.to_path_buf(),
                    action: SetupAction::SkippedUnparseable,
                    detail: "existing JSON could not be parsed; left untouched".into(),
                });
            }
        }
    } else {
        (json!({}), false)
    };

    let rk = root_key(kind);
    let desired = entry_json(kind, entry);
    let existing = root
        .get(rk)
        .and_then(|m| m.get(&entry.server_name))
        .cloned();

    let (action, detail, should_write) = if opts.remove {
        match existing {
            None => (SetupAction::Unchanged, "entry not present".into(), false),
            Some(ref cur)
                if !opts.force && *cur != desired && !matches_managed_entry(kind, cur, entry) =>
            {
                (
                    SetupAction::SkippedCustom,
                    "custom user entry preserved (pass --force to remove)".into(),
                    false,
                )
            }
            Some(_) => {
                if let Some(map) = root.get_mut(rk).and_then(Value::as_object_mut) {
                    map.remove(&entry.server_name);
                }
                if opts.dry_run {
                    (
                        SetupAction::DryRunRemove,
                        "would remove entry".into(),
                        false,
                    )
                } else {
                    (SetupAction::Removed, "removed entry".into(), true)
                }
            }
        }
    } else {
        match existing {
            Some(ref cur) if *cur == desired => {
                (SetupAction::Unchanged, "already configured".into(), false)
            }
            Some(ref cur) if !opts.force && !matches_managed_entry(kind, cur, entry) => (
                SetupAction::SkippedCustom,
                "custom user fields/arguments preserved (pass --force to overwrite)".into(),
                false,
            ),
            prev => {
                let is_update = prev.is_some();
                if root.get(rk).and_then(Value::as_object).is_none() {
                    root[rk] = Value::Object(Map::new());
                }
                if let Some(map) = root.get_mut(rk).and_then(Value::as_object_mut) {
                    map.insert(entry.server_name.clone(), desired);
                }
                if opts.dry_run {
                    let act = if is_update {
                        SetupAction::DryRunUpdate
                    } else {
                        SetupAction::DryRunAdd
                    };
                    (act, format!("would write `{}`", entry.server_name), false)
                } else {
                    let act = if is_update {
                        SetupAction::UpdatedPath
                    } else {
                        SetupAction::Added
                    };
                    (act, format!("wrote `{}`", entry.server_name), true)
                }
            }
        }
    };

    let changes = !matches!(action, SetupAction::Unchanged | SetupAction::SkippedCustom);
    if had_comments && !opts.force && changes {
        return Ok(SetupOutcome {
            client: kind.id(),
            config_path: path.to_path_buf(),
            action: SetupAction::SkippedCustom,
            detail: "JSONC comments present; left untouched to avoid stripping comments (pass --force to rewrite)".into(),
        });
    }

    if should_write {
        let serialized = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())? + "\n";
        atomic_write_with_backup(path, serialized.as_bytes(), stamp_before)?;
    }

    Ok(SetupOutcome {
        client: kind.id(),
        config_path: path.to_path_buf(),
        action,
        detail,
    })
}

fn file_stamp(path: &Path) -> Option<(u64, SystemTime)> {
    let meta = fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    Some((meta.len(), mtime))
}

fn atomic_write_with_backup(
    path: &Path,
    bytes: &[u8],
    stamp_before: Option<(u64, SystemTime)>,
) -> Result<(), String> {
    if file_stamp(path) != stamp_before {
        return Err(format!(
            "refused stale edit: {} changed on disk while preparing update",
            path.display()
        ));
    }
    // A linked file (dotfiles) is changed where it is, the link stays. Its backup goes
    // there too: the folder of the link may be open to others.
    let linked = fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink());
    let target = if linked {
        plain(
            path.canonicalize()
                .map_err(|e| format!("{} is a link: {e}", path.display()))?,
        )
    } else {
        path.to_path_buf()
    };
    let path = target.as_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if path.exists() {
        // Two changes within a second must not share a backup: the original would be lost.
        let bak = (0..)
            .map(|n| match n {
                0 => PathBuf::from(format!("{}.{ts}.bak", path.display())),
                n => PathBuf::from(format!("{}.{ts}-{n}.bak", path.display())),
            })
            .find(|bak| !bak.exists())
            .ok_or("no free backup name")?;
        fs::read(path)
            .and_then(|old| write_as_private_as(&bak, &old, path))
            .map_err(|e| format!("backup {}: {e}", bak.display()))?;
    }
    let tmp = PathBuf::from(format!(
        "{}.tmp-{}-{ts}",
        path.display(),
        std::process::id()
    ));
    if let Err(e) = write_as_private_as(&tmp, bytes, path) {
        let _ = fs::remove_file(&tmp);
        return Err(format!("write {}: {e}", tmp.display()));
    }
    if let Err(e) = fs::rename(&tmp, path) {
        // On Windows, `rename` fails if destination exists; remove destination only after
        // backup succeeded, then rename the staged temp file cleanly.
        if path.exists() {
            let swap = PathBuf::from(format!(
                "{}.old-{}-{ts}",
                path.display(),
                std::process::id()
            ));
            if fs::rename(path, &swap).is_ok() {
                if fs::rename(&tmp, path).is_ok() {
                    let _ = fs::remove_file(&swap);
                    return Ok(());
                }
                let _ = fs::rename(&swap, path);
            }
        }
        let _ = fs::remove_file(&tmp);
        return Err(format!("replace {}: {e}", path.display()));
    }
    Ok(())
}

/// Write a new file that no one can read who cannot read `model`. Client files hold keys.
fn write_as_private_as(new: &Path, bytes: &[u8], model: &Path) -> std::io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{fchown, MetadataExt, OpenOptionsExt, PermissionsExt};
        if let Ok(like) = fs::metadata(model) {
            let mut file = options.mode(0o600).open(new)?;
            file.write_all(bytes)?;
            let made = file.metadata()?;
            let mut mode = like.mode() & 0o7777;
            // Run with sudo, the file must stay its owner's.
            if (made.uid(), made.gid()) != (like.uid(), like.gid())
                && fchown(&file, Some(like.uid()), Some(like.gid())).is_err()
                && made.gid() != like.gid()
                && fchown(&file, None, Some(like.gid())).is_err()
            {
                // Another group must not get the rights of the old one.
                mode &= !0o070;
            }
            return file.set_permissions(fs::Permissions::from_mode(mode));
        }
    }
    #[cfg(not(unix))]
    let _ = model;
    options.open(new)?.write_all(bytes)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
}

fn candidate_paths(kind: ClientKind) -> Vec<PathBuf> {
    let Some(home) = home_dir() else {
        return Vec::new();
    };
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let local_appdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));

    match kind {
        ClientKind::Antigravity => {
            vec![home
                .join(".gemini")
                .join("antigravity")
                .join("mcp_config.json")]
        }
        ClientKind::ClaudeCode => vec![home.join(".claude.json")],
        ClientKind::Cursor => vec![home.join(".cursor").join("mcp.json")],
        ClientKind::OpenCode => vec![xdg.join("opencode").join("opencode.json")],
        ClientKind::Codex => {
            let base = std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|| home.join(".codex"));
            vec![base.join("config.toml")]
        }
        ClientKind::GeminiCli => vec![home.join(".gemini").join("settings.json")],
        ClientKind::Windsurf => {
            vec![home
                .join(".codeium")
                .join("windsurf")
                .join("mcp_config.json")]
        }
        ClientKind::Copilot => vec![home.join(".copilot").join("mcp-config.json")],
        ClientKind::VsCode => {
            let mut out = Vec::new();
            if let Some(ad) = &appdata {
                out.push(ad.join("Code").join("User").join("mcp.json"));
            } else {
                out.push(xdg.join("Code").join("User").join("mcp.json"));
            }
            out
        }
        ClientKind::Zed => {
            let mut out = Vec::new();
            if let Some(ad) = &appdata {
                out.push(ad.join("Zed").join("settings.json"));
            }
            out.push(xdg.join("zed").join("settings.json"));
            out
        }
        ClientKind::ClaudeDesktop => {
            let mut out = Vec::new();
            if let Some(ad) = &appdata {
                out.push(ad.join("Claude").join("claude_desktop_config.json"));
            } else {
                out.push(
                    home.join("Library")
                        .join("Application Support")
                        .join("Claude")
                        .join("claude_desktop_config.json"),
                );
                out.push(xdg.join("Claude").join("claude_desktop_config.json"));
            }
            if let Some(lad) = &local_appdata {
                if let Ok(rd) = fs::read_dir(lad.join("Packages")) {
                    for ent in rd.flatten() {
                        let name = ent.file_name().to_string_lossy().to_string();
                        if name.starts_with("Claude_") {
                            out.push(
                                ent.path()
                                    .join("LocalCache")
                                    .join("Roaming")
                                    .join("Claude")
                                    .join("claude_desktop_config.json"),
                            );
                        }
                    }
                }
                if let Ok(rd) = fs::read_dir(lad.join("Claude-Data")) {
                    for ent in rd.flatten() {
                        let name = ent.file_name().to_string_lossy().to_string();
                        if name.starts_with("claude_") {
                            out.push(ent.path().join("claude_desktop_config.json"));
                        }
                    }
                }
            }
            out
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn json_setup_preserves_custom_fields_and_rejects_non_string_args() {
        let dir = std::env::temp_dir().join(format!("craft-mcp-setup-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("mcp_config.json");
        fs::write(
            &cfg,
            r#"{"mcpServers":{"other":{"command":"other.exe","args":[]}}}"#,
        )
        .unwrap();

        let entry = ServerEntry {
            server_name: "devcraft".into(),
            command: r"C:\Apps\devcraft-mcp.exe".into(),
            args: vec!["--mcp".into()],
        };
        let add = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &entry,
            &SetupOptions::default(),
        )
        .unwrap();
        assert_eq!(add.action, SetupAction::Added);
        // Timestamped backup exists
        assert!(fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".bak")));

        // Custom `env` key MUST be preserved without --force
        fs::write(
            &cfg,
            r#"{"mcpServers":{"devcraft":{"command":"C:\\Apps\\devcraft-mcp.exe","args":["--mcp"],"env":{"FOO":"1"}}}}"#,
        )
        .unwrap();
        let moved = ServerEntry {
            command: r"D:\Moved\devcraft-mcp.exe".into(),
            ..entry.clone()
        };
        let kept = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &moved,
            &SetupOptions::default(),
        )
        .unwrap();
        assert_eq!(kept.action, SetupAction::SkippedCustom);

        // Non-string args (`[42]`) must NOT falsely match `["--mcp"]`
        fs::write(
            &cfg,
            r#"{"mcpServers":{"devcraft":{"command":"C:\\Apps\\devcraft-mcp.exe","args":[42]}}}"#,
        )
        .unwrap();
        let bad_args = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &moved,
            &SetupOptions::default(),
        )
        .unwrap();
        assert_eq!(bad_args.action, SetupAction::SkippedCustom);

        // VS Code writes `"type": "stdio"`
        let vs = dir.join("mcp.json");
        apply_to_file(ClientKind::VsCode, &vs, &moved, &SetupOptions::default()).unwrap();
        let vs_val: Value = serde_json::from_str(&fs::read_to_string(&vs).unwrap()).unwrap();
        assert_eq!(vs_val["servers"]["devcraft"]["type"], "stdio");

        // Codex TOML: removal between two sections keeps valid newline separation!
        let codex = dir.join("config.toml");
        fs::write(
            &codex,
            "[other]\nfoo = 1\n\n[mcp_servers.devcraft]\ncommand = \"D:\\\\Moved\\\\devcraft-mcp.exe\"\nargs = [\"--mcp\"]\n\n[mcp_servers.next]\ncommand = \"x\"\n",
        )
        .unwrap();
        let rm = apply_to_file(
            ClientKind::Codex,
            &codex,
            &moved,
            &SetupOptions {
                remove: true,
                ..SetupOptions::default()
            },
        )
        .unwrap();
        assert_eq!(rm.action, SetupAction::Removed);
        let after_rm = fs::read_to_string(&codex).unwrap();
        assert!(
            after_rm.contains("foo = 1\n\n[mcp_servers.next]"),
            "TOML must keep blank line separator: {after_rm:?}"
        );

        // Custom Codex section (extra env subtable) is preserved without --force
        fs::write(
            &codex,
            "[mcp_servers.devcraft]\ncommand = \"D:\\\\Moved\\\\devcraft-mcp.exe\"\nargs = [\"--mcp\"]\n\n[mcp_servers.devcraft.env]\nKEY = \"v\"\n",
        )
        .unwrap();
        let kept_cx =
            apply_to_file(ClientKind::Codex, &codex, &entry, &SetupOptions::default()).unwrap();
        assert_eq!(kept_cx.action, SetupAction::SkippedCustom);

        // Following TOML header with trailing `# comment` is NOT swallowed under --force!
        fs::write(
            &codex,
            "[mcp_servers.devcraft]\ncommand = \"D:\\\\Old\\\\devcraft-mcp.exe\"\nargs = [\"--mcp\"]\n\n[mcp_servers.other] # user comment\ncommand = \"keep-me\"\n",
        )
        .unwrap();
        let forced = apply_to_file(
            ClientKind::Codex,
            &codex,
            &entry,
            &SetupOptions {
                force: true,
                ..SetupOptions::default()
            },
        )
        .unwrap();
        assert_eq!(forced.action, SetupAction::UpdatedPath);
        let after_force = fs::read_to_string(&codex).unwrap();
        assert!(
            after_force.contains("[mcp_servers.other] # user comment\ncommand = \"keep-me\""),
            "following commented section must survive --force: {after_force:?}"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod safety_tests;
