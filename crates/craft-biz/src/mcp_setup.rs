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
use std::time::{SystemTime, UNIX_EPOCH};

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
        ClientKind::Codex => apply_toml_file(path, entry, opts, stamp_before),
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
        let header = format!("[mcp_servers.{}]", entry.server_name);
        let (_, existing, _) = split_toml_section_tree(&raw, &header, &entry.server_name);
        let Some(sec) = existing else {
            return EntryStatus::NotConfigured;
        };
        let desired = codex_block(entry);
        return if sec.trim() == desired.trim() {
            EntryStatus::Connected
        } else {
            EntryStatus::Custom
        };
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

    if had_comments && !opts.force {
        return Ok(SetupOutcome {
            client: kind.id(),
            config_path: path.to_path_buf(),
            action: SetupAction::SkippedCustom,
            detail: "JSONC comments present; left untouched to avoid stripping comments (pass --force to rewrite)".into(),
        });
    }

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

fn codex_block(entry: &ServerEntry) -> String {
    let header = format!("[mcp_servers.{}]", entry.server_name);
    let args_toml: Vec<String> = entry.args.iter().map(|a| toml_escape(a)).collect();
    format!(
        "{header}\ncommand = {}\nargs = [{}]\n",
        toml_escape(&entry.command),
        args_toml.join(", ")
    )
}

/// True if an extracted Codex TOML section contains ONLY our managed `command` + `args`
/// keys (no custom `env`, subtables, or modified args).
fn is_managed_codex_section(sec: &str, entry: &ServerEntry) -> bool {
    let expected_args = format!(
        "args = [{}]",
        entry
            .args
            .iter()
            .map(|a| toml_escape(a))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut saw_header = false;
    let mut saw_cmd = false;
    let mut saw_args = false;
    for raw_line in sec.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !saw_header && line == format!("[mcp_servers.{}]", entry.server_name) {
            saw_header = true;
            continue;
        }
        if line.starts_with("command = ") && !saw_cmd {
            saw_cmd = true;
            continue;
        }
        if line == expected_args && !saw_args {
            saw_args = true;
            continue;
        }
        // Any extra key (env, startup_timeout_sec, subtable, different args) -> custom!
        return false;
    }
    saw_header && saw_cmd && saw_args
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
    let block = codex_block(entry);
    let (before, existing, after) = split_toml_section_tree(&raw, &header, &entry.server_name);

    if opts.remove {
        let Some(cur) = existing else {
            return Ok(SetupOutcome {
                client: ClientKind::Codex.id(),
                config_path: path.to_path_buf(),
                action: SetupAction::Unchanged,
                detail: "entry not present".into(),
            });
        };
        if !opts.force && cur.trim() != block.trim() && !is_managed_codex_section(cur, entry) {
            return Ok(SetupOutcome {
                client: ClientKind::Codex.id(),
                config_path: path.to_path_buf(),
                action: SetupAction::SkippedCustom,
                detail: "custom Codex TOML section preserved (pass --force to remove)".into(),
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
        let b = before.trim_end();
        let a = after.trim_start();
        let updated = match (b.is_empty(), a.is_empty()) {
            (true, true) => String::new(),
            (false, true) => format!("{b}\n"),
            (true, false) => format!("{a}\n"),
            (false, false) => format!("{b}\n\n{a}"),
        };
        atomic_write_with_backup(path, updated.as_bytes(), stamp_before)?;
        return Ok(SetupOutcome {
            client: ClientKind::Codex.id(),
            config_path: path.to_path_buf(),
            action: SetupAction::Removed,
            detail: "removed TOML section".into(),
        });
    }

    if let Some(cur) = existing {
        if cur.trim() == block.trim() {
            return Ok(SetupOutcome {
                client: ClientKind::Codex.id(),
                config_path: path.to_path_buf(),
                action: SetupAction::Unchanged,
                detail: "already configured".into(),
            });
        }
        if !opts.force && !is_managed_codex_section(cur, entry) {
            return Ok(SetupOutcome {
                client: ClientKind::Codex.id(),
                config_path: path.to_path_buf(),
                action: SetupAction::SkippedCustom,
                detail: "custom Codex TOML section preserved (pass --force to overwrite)".into(),
            });
        }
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

/// Extract `[mcp_servers.<name>]` plus any immediately following child subtables
/// `[mcp_servers.<name>.*]`, tracking multiline string / bracket state so lines
fn strip_toml_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else {
            match b {
                b'"' => in_double = true,
                b'\'' => in_single = true,
                b'#' => return line[..i].trim(),
                _ => {}
            }
        }
        i += 1;
    }
    line.trim()
}

/// inside arrays or triple-quoted strings are never mistaken for table headers.
fn split_toml_section_tree<'a>(
    raw: &'a str,
    header: &str,
    server_name: &str,
) -> (&'a str, Option<&'a str>, &'a str) {
    let sub_prefix = format!("[mcp_servers.{server_name}.");
    let mut start = None;
    let mut offset = 0usize;
    let mut in_triple = false;
    let mut bracket_depth: i32 = 0;

    for line in raw.split_inclusive('\n') {
        let trimmed = line.trim();
        let code = strip_toml_line_comment(trimmed);
        if !in_triple && bracket_depth == 0 && code == header {
            start = Some(offset);
            break;
        }
        update_toml_scan_state(trimmed, &mut in_triple, &mut bracket_depth);
        offset += line.len();
    }
    let Some(sec_start) = start else {
        return (raw, None, "");
    };

    let tail = raw.get(sec_start..).unwrap_or("");
    let mut sec_len = 0usize;
    in_triple = false;
    bracket_depth = 0;
    for (idx, line) in tail.split_inclusive('\n').enumerate() {
        let trimmed = line.trim();
        let code = strip_toml_line_comment(trimmed);
        if idx > 0
            && !in_triple
            && bracket_depth == 0
            && code.starts_with('[')
            && code.ends_with(']')
            && !code.starts_with(&sub_prefix)
        {
            break;
        }
        update_toml_scan_state(trimmed, &mut in_triple, &mut bracket_depth);
        sec_len += line.len();
    }
    let before = raw.get(..sec_start).unwrap_or("");
    let existing = raw.get(sec_start..sec_start + sec_len);
    let after = raw.get(sec_start + sec_len..).unwrap_or("");
    (before, existing, after)
}

fn update_toml_scan_state(trimmed: &str, in_triple: &mut bool, bracket_depth: &mut i32) {
    if trimmed.contains("\"\"\"") || trimmed.contains("'''") {
        let count = trimmed.matches("\"\"\"").count() + trimmed.matches("'''").count();
        if count % 2 == 1 {
            *in_triple = !*in_triple;
        }
        return;
    }
    if *in_triple || trimmed.starts_with('#') {
        return;
    }
    let code = strip_toml_line_comment(trimmed);
    if code.starts_with('[') && code.ends_with(']') {
        return;
    }
    let mut in_str = false;
    let mut esc = false;
    for ch in trimmed.chars() {
        if in_str {
            if esc {
                esc = false;
            } else if ch == '\\' {
                esc = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '#' => break,
            '[' => *bracket_depth += 1,
            ']' => *bracket_depth = (*bracket_depth - 1).max(0),
            _ => {}
        }
    }
}

fn toml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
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
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if path.exists() {
        let bak = PathBuf::from(format!("{}.{ts}.bak", path.display()));
        fs::copy(path, &bak).map_err(|e| format!("backup {}: {e}", bak.display()))?;
    }
    let tmp = PathBuf::from(format!(
        "{}.tmp-{}-{ts}",
        path.display(),
        std::process::id()
    ));
    fs::write(&tmp, bytes).map_err(|e| format!("write {}: {e}", tmp.display()))?;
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
