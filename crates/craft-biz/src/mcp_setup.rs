//! Atomic MCP client configuration manager (`mcp setup` + GUI Connect AI Assistants).
//!
//! Discovers installed AI clients (Antigravity, Claude Desktop including MSIX Store
//! installs, Claude Code, Cursor, OpenCode, Codex, Gemini CLI, Windsurf, VS Code,
//! Copilot CLI, Zed) and atomically writes or removes one craft server entry while
//! preserving all other servers, custom user edits, and timestamped `.bak` backups.

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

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
    /// Server key name (e.g. `"devcraft"` or `"devcraft-live"`).
    pub server_name: String,
    /// Full path to the MCP server executable.
    pub command: String,
    /// Arguments passed to the executable (e.g. `["--mcp"]` or `["--mcp", "--connect", "127.0.0.1:11259"]`).
    pub args: Vec<String>,
}

/// Current state of a discovered client configuration target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum EntryStatus {
    /// Config directory exists and our exact entry is installed.
    Connected,
    /// An entry with our server name exists, but points to another path or custom args.
    Custom,
    /// Client is installed, but our server entry is not configured yet.
    NotConfigured,
    /// Existing config file could not be parsed cleanly (left untouched).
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
            let installed = path.exists() || path.parent().is_some_and(Path::is_dir);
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

/// Apply setup (add, refresh path, or remove) to one specific client config path.
pub fn apply_to_file(
    kind: ClientKind,
    path: &Path,
    entry: &ServerEntry,
    opts: &SetupOptions,
) -> Result<SetupOutcome, String> {
    let stamp_before = file_stamp(path);
    let outcome = match kind {
        ClientKind::Codex => apply_toml_file(path, entry, opts, stamp_before)?,
        _ => apply_json_file(kind, path, entry, opts, stamp_before)?,
    };
    Ok(outcome)
}

/// Run setup across all discovered clients (or one named client).
pub fn run_setup(
    entry: &ServerEntry,
    filter: Option<ClientKind>,
    opts: &SetupOptions,
) -> Vec<Result<SetupOutcome, String>> {
    let targets = discover_clients(entry);
    targets
        .into_iter()
        .filter(|t| filter.is_none_or(|f| f == t.client))
        .map(|t| apply_to_file(t.client, &t.config_path, entry, opts))
        .collect()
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
        _ => json!({
            "command": entry.command,
            "args": entry.args
        }),
    }
}

fn matches_managed_args(kind: ClientKind, existing: &Value, desired: &ServerEntry) -> bool {
    match kind {
        ClientKind::OpenCode => {
            let Some(arr) = existing.get("command").and_then(Value::as_array) else {
                return false;
            };
            let strs: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
            strs.get(1..).is_some_and(|rest| {
                rest.len() == desired.args.len()
                    && rest.iter().zip(&desired.args).all(|(a, b)| a == b)
            })
        }
        ClientKind::Zed => {
            let args = existing
                .get("command")
                .and_then(|c| c.get("args"))
                .and_then(Value::as_array);
            args.is_some_and(|arr| {
                arr.len() == desired.args.len()
                    && arr
                        .iter()
                        .filter_map(Value::as_str)
                        .zip(&desired.args)
                        .all(|(a, b)| a == b)
            })
        }
        _ => {
            let args = existing.get("args").and_then(Value::as_array);
            args.is_some_and(|arr| {
                arr.len() == desired.args.len()
                    && arr
                        .iter()
                        .filter_map(Value::as_str)
                        .zip(&desired.args)
                        .all(|(a, b)| a == b)
            })
        }
    }
}

fn inspect_status(kind: ClientKind, path: &Path, entry: &ServerEntry) -> EntryStatus {
    if !path.exists() {
        return EntryStatus::NotConfigured;
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return EntryStatus::Unparseable;
    };
    if kind == ClientKind::Codex {
        let header = format!("[mcp_servers.{}]", entry.server_name);
        if !raw.contains(&header) {
            return EntryStatus::NotConfigured;
        }
        let expected_cmd = format!("command = {}", toml_escape(&entry.command));
        return if raw.contains(&expected_cmd) {
            EntryStatus::Connected
        } else {
            EntryStatus::Custom
        };
    }
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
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

fn apply_json_file(
    kind: ClientKind,
    path: &Path,
    entry: &ServerEntry,
    opts: &SetupOptions,
    stamp_before: Option<(u64, SystemTime)>,
) -> Result<SetupOutcome, String> {
    let mut root = if path.exists() {
        let raw = fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        match serde_json::from_str::<Value>(&raw) {
            Ok(v) if v.is_object() => v,
            _ => {
                return Ok(SetupOutcome {
                    client: kind.id(),
                    config_path: path.to_path_buf(),
                    action: SetupAction::SkippedUnparseable,
                    detail: "existing JSON could not be parsed; left untouched".into(),
                });
            }
        }
    } else {
        json!({})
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
                if !opts.force && *cur != desired && !matches_managed_args(kind, cur, entry) =>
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
            Some(ref cur) if !opts.force && !matches_managed_args(kind, cur, entry) => (
                SetupAction::SkippedCustom,
                "custom user arguments preserved (pass --force to overwrite)".into(),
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

fn apply_toml_file(
    path: &Path,
    entry: &ServerEntry,
    opts: &SetupOptions,
    stamp_before: Option<(u64, SystemTime)>,
) -> Result<SetupOutcome, String> {
    let raw = if path.exists() {
        fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
    } else {
        String::new()
    };
    let header = format!("[mcp_servers.{}]", entry.server_name);
    let args_toml: Vec<String> = entry.args.iter().map(|a| toml_escape(a)).collect();
    let block = format!(
        "{header}\ncommand = {}\nargs = [{}]\n",
        toml_escape(&entry.command),
        args_toml.join(", ")
    );

    let (before, existing, after) = split_toml_section(&raw, &header);
    if opts.remove {
        if existing.is_none() {
            return Ok(SetupOutcome {
                client: ClientKind::Codex.id(),
                config_path: path.to_path_buf(),
                action: SetupAction::Unchanged,
                detail: "entry not present".into(),
            });
        }
        if opts.dry_run {
            return Ok(SetupOutcome {
                client: ClientKind::Codex.id(),
                config_path: path.to_path_buf(),
                action: SetupAction::DryRunRemove,
                detail: "would remove TOML section".into(),
            });
        }
        let updated = format!("{}{}", before.trim_end(), after);
        atomic_write_with_backup(path, updated.as_bytes(), stamp_before)?;
        return Ok(SetupOutcome {
            client: ClientKind::Codex.id(),
            config_path: path.to_path_buf(),
            action: SetupAction::Removed,
            detail: "removed TOML section".into(),
        });
    }

    if existing.is_some_and(|cur| cur.trim() == block.trim()) {
        return Ok(SetupOutcome {
            client: ClientKind::Codex.id(),
            config_path: path.to_path_buf(),
            action: SetupAction::Unchanged,
            detail: "already configured".into(),
        });
    }
    let is_update = existing.is_some();
    if opts.dry_run {
        return Ok(SetupOutcome {
            client: ClientKind::Codex.id(),
            config_path: path.to_path_buf(),
            action: if is_update {
                SetupAction::DryRunUpdate
            } else {
                SetupAction::DryRunAdd
            },
            detail: format!("would write {header}"),
        });
    }
    let mut next = String::new();
    if !before.trim().is_empty() {
        next.push_str(before.trim_end());
        next.push_str("\n\n");
    }
    next.push_str(&block);
    if !after.trim().is_empty() {
        next.push('\n');
        next.push_str(after.trim_start());
    }
    atomic_write_with_backup(path, next.as_bytes(), stamp_before)?;
    Ok(SetupOutcome {
        client: ClientKind::Codex.id(),
        config_path: path.to_path_buf(),
        action: if is_update {
            SetupAction::UpdatedPath
        } else {
            SetupAction::Added
        },
        detail: format!("wrote {header}"),
    })
}

fn split_toml_section<'a>(raw: &'a str, header: &str) -> (&'a str, Option<&'a str>, &'a str) {
    let mut start = None;
    let mut offset = 0usize;
    for line in raw.split_inclusive('\n') {
        if line.trim() == header {
            start = Some(offset);
            break;
        }
        offset += line.len();
    }
    let Some(sec_start) = start else {
        return (raw, None, "");
    };
    let tail = raw.get(sec_start..).unwrap_or("");
    let mut sec_len = 0usize;
    for (idx, line) in tail.split_inclusive('\n').enumerate() {
        if idx > 0 && line.trim_start().starts_with('[') {
            break;
        }
        sec_len += line.len();
    }
    let before = raw.get(..sec_start).unwrap_or("");
    let existing = raw.get(sec_start..sec_start + sec_len);
    let after = raw.get(sec_start + sec_len..).unwrap_or("");
    (before, existing, after)
}

fn toml_escape(s: &str) -> String {
    let escaped = s.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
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
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
    }
    if path.exists() {
        let bak = PathBuf::from(format!("{}.bak", path.display()));
        fs::copy(path, &bak).map_err(|e| format!("backup {}: {e}", bak.display()))?;
    }
    let tmp = PathBuf::from(format!("{}.tmp-{}", path.display(), std::process::id()));
    fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
    if let Err(e) = fs::rename(&tmp, path) {
        // On Windows `rename` can fail if destination exists; replace via copy+remove.
        if fs::copy(&tmp, path).is_ok() {
            let _ = fs::remove_file(&tmp);
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
        return Err(format!("replace {}: {e}", path.display()));
    }
    Ok(())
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
        ClientKind::Antigravity => vec![home
            .join(".gemini")
            .join("antigravity")
            .join("mcp_config.json")],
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
        ClientKind::Windsurf => vec![home
            .join(".codeium")
            .join("windsurf")
            .join("mcp_config.json")],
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
            // Microsoft Store (MSIX) Claude Desktop folders on Windows.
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
    fn json_setup_preserves_other_servers_and_custom_entries() {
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
        // Dry-run does not modify file
        let dry = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &entry,
            &SetupOptions {
                dry_run: true,
                ..SetupOptions::default()
            },
        )
        .unwrap();
        assert_eq!(dry.action, SetupAction::DryRunAdd);

        // Real add writes entry + .bak and keeps `other`
        let add = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &entry,
            &SetupOptions::default(),
        )
        .unwrap();
        assert_eq!(add.action, SetupAction::Added);
        assert!(PathBuf::from(format!("{}.bak", cfg.display())).exists());
        let parsed: Value = serde_json::from_str(&fs::read_to_string(&cfg).unwrap()).unwrap();
        assert_eq!(parsed["mcpServers"]["other"]["command"], "other.exe");
        assert_eq!(
            parsed["mcpServers"]["devcraft"]["command"],
            r"C:\Apps\devcraft-mcp.exe"
        );

        // Second run is idempotent
        let idem = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &entry,
            &SetupOptions::default(),
        )
        .unwrap();
        assert_eq!(idem.action, SetupAction::Unchanged);

        // Path refresh works when args match
        let moved = ServerEntry {
            command: r"D:\Moved\devcraft-mcp.exe".into(),
            ..entry.clone()
        };
        let upd = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &moved,
            &SetupOptions::default(),
        )
        .unwrap();
        assert_eq!(upd.action, SetupAction::UpdatedPath);

        // Custom user args are preserved unless --force
        fs::write(
            &cfg,
            r#"{"mcpServers":{"devcraft":{"command":"D:\\Moved\\devcraft-mcp.exe","args":["--mcp","--compact"]}}}"#,
        )
        .unwrap();
        let kept = apply_to_file(
            ClientKind::Antigravity,
            &cfg,
            &moved,
            &SetupOptions::default(),
        )
        .unwrap();
        assert_eq!(kept.action, SetupAction::SkippedCustom);

        // OpenCode shape uses `mcp.<name>.type = "local"`
        let oc = dir.join("opencode.json");
        let oc_res =
            apply_to_file(ClientKind::OpenCode, &oc, &moved, &SetupOptions::default()).unwrap();
        assert_eq!(oc_res.action, SetupAction::Added);
        let oc_json: Value = serde_json::from_str(&fs::read_to_string(&oc).unwrap()).unwrap();
        assert_eq!(oc_json["mcp"]["devcraft"]["type"], "local");
        assert_eq!(
            oc_json["mcp"]["devcraft"]["command"][0],
            r"D:\Moved\devcraft-mcp.exe"
        );

        // Codex TOML upsert + remove
        let codex = dir.join("config.toml");
        let cx =
            apply_to_file(ClientKind::Codex, &codex, &moved, &SetupOptions::default()).unwrap();
        assert_eq!(cx.action, SetupAction::Added);
        assert!(fs::read_to_string(&codex)
            .unwrap()
            .contains("[mcp_servers.devcraft]"));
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
        assert!(!fs::read_to_string(&codex)
            .unwrap()
            .contains("[mcp_servers.devcraft]"));

        let _ = fs::remove_dir_all(&dir);
    }
}
