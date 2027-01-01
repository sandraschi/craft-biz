//! The entry in Codex' `config.toml`.
//!
//! The file is read as TOML, not searched as text: the same server can be written as
//! `[mcp_servers.x]`, `[mcp_servers."x"]`, in an inline table or in dotted keys. A spelling
//! that is missed gets a second definition, and Codex then refuses the whole file.

use std::fs;
use std::path::Path;
use std::time::SystemTime;

use toml_edit::{Array, DocumentMut, InlineTable, Item, Key, Table, TableLike, Value};

use super::{
    atomic_write_with_backup, nothing_to_remove, ClientKind, EntryStatus, ServerEntry, SetupAction,
    SetupOptions, SetupOutcome,
};

const SERVERS: &str = "mcp_servers";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Found {
    Nothing,
    /// Exactly the entry setup would write.
    Same,
    /// Our options with another program path, and nothing of the user's.
    OldPath,
    Custom,
}

fn args_value(entry: &ServerEntry) -> Value {
    Value::Array(entry.args.iter().map(String::as_str).collect::<Array>())
}

/// `None` when the file is not TOML, or `mcp_servers` in it is not a table.
fn parse(raw: &str) -> Option<DocumentMut> {
    let doc: DocumentMut = raw.parse().ok()?;
    doc.get(SERVERS)
        .is_none_or(Item::is_table_like)
        .then_some(doc)
}

fn find(doc: &DocumentMut, entry: &ServerEntry) -> Found {
    let Some(item) = doc
        .get(SERVERS)
        .and_then(Item::as_table_like)
        .and_then(|servers| servers.get(&entry.server_name))
    else {
        return Found::Nothing;
    };
    let Some(table) = item.as_table_like() else {
        return Found::Custom;
    };
    let command = table.get("command").and_then(Item::as_str);
    let same_args = table
        .get("args")
        .and_then(Item::as_array)
        .is_some_and(|have| {
            have.len() == entry.args.len()
                && have
                    .iter()
                    .zip(&entry.args)
                    .all(|(a, b)| a.as_str() == Some(b))
        });
    match command {
        Some(command) if same_args && table.len() == 2 => {
            if command == entry.command {
                Found::Same
            } else {
                Found::OldPath
            }
        }
        _ => Found::Custom,
    }
}

pub(super) fn status(raw: &str, entry: &ServerEntry) -> EntryStatus {
    match parse(raw).map(|doc| find(&doc, entry)) {
        None => EntryStatus::Unparseable,
        Some(Found::Nothing) => EntryStatus::NotConfigured,
        Some(Found::Same) => EntryStatus::Connected,
        Some(Found::OldPath | Found::Custom) => EntryStatus::Custom,
    }
}

fn servers_mut(doc: &mut DocumentMut) -> Option<&mut dyn TableLike> {
    doc.get_mut(SERVERS).and_then(Item::as_table_like_mut)
}

/// `toml_edit` writes LF. A file with CRLF throughout gets it back; in a mixed one that would
/// change the text inside multi-line strings.
fn rendered(doc: &DocumentMut, raw: &str) -> String {
    let text = doc.to_string();
    let crlf = raw.matches("\r\n").count();
    if crlf > 0 && crlf == raw.matches('\n').count() {
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    } else {
        text
    }
}

/// The file with our entry added. Nothing that is there changes, unless the servers are in an
/// inline table, which cannot be extended from outside.
fn added(raw: &str, mut doc: DocumentMut, entry: &ServerEntry) -> String {
    let inline = doc.get(SERVERS).is_some_and(Item::is_inline_table);
    if inline {
        if let Some(servers) = servers_mut(&mut doc) {
            let mut table = InlineTable::new();
            table.insert("command", entry.command.as_str().into());
            table.insert("args", args_value(entry));
            servers.insert(&entry.server_name, Item::Value(table.into()));
        }
        return rendered(&doc, raw);
    }
    let block = format!(
        "[{SERVERS}.{}]\ncommand = {}\nargs = {}\n",
        Key::new(&entry.server_name),
        Value::from(entry.command.as_str()),
        args_value(entry)
    );
    let block = if raw.contains("\r\n") {
        block.replace('\n', "\r\n")
    } else {
        block
    };
    let eol = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let before = raw.trim_end();
    if before.is_empty() {
        block
    } else {
        format!("{before}{eol}{eol}{block}")
    }
}

/// The file with our entry in place of the one that is there.
fn replaced(raw: &str, mut doc: DocumentMut, entry: &ServerEntry, found: Found) -> String {
    let table = servers_mut(&mut doc)
        .and_then(|servers| servers.get_mut(&entry.server_name))
        .map(|item| {
            if !item.is_table_like() {
                *item = Item::Value(InlineTable::new().into());
            }
            item
        });
    if let Some(item) = table {
        if let Some(table) = item.as_table_mut() {
            table.set_implicit(false);
        }
        if let Some(table) = item.as_table_like_mut() {
            let command = Value::from(entry.command.as_str());
            match table.get_mut("command").and_then(Item::as_value_mut) {
                Some(old) if found == Found::OldPath => {
                    let decor = old.decor().clone();
                    *old = command;
                    *old.decor_mut() = decor;
                }
                _ => {
                    table.clear();
                    table.insert("command", Item::Value(command));
                    table.insert("args", Item::Value(args_value(entry)));
                }
            }
        }
    }
    rendered(&doc, raw)
}

/// The file without our entry. Comments above its table stay: the first table of a file also holds
/// the comments at the top of the file.
fn removed(raw: &str, mut doc: DocumentMut, name: &str) -> String {
    let mut mark = " #craft-setup-removes-this-line".to_string();
    while raw.contains(&mark) {
        mark.push('-');
    }
    let Some(servers) = servers_mut(&mut doc) else {
        return rendered(&doc, raw);
    };
    match servers.get_mut(name).and_then(Item::as_table_mut) {
        Some(table) if !table.is_dotted() => {
            mark_for_removal(table, &mark);
            rendered(&doc, raw)
                .split_inclusive('\n')
                .filter(|line| !line.trim_end().ends_with(&mark))
                .collect()
        }
        _ => {
            servers.remove(name);
            rendered(&doc, raw)
        }
    }
}

fn mark_for_removal(table: &mut Table, mark: &str) {
    table.clear();
    table.set_implicit(false);
    let decor = table.decor_mut();
    let only_blank = decor
        .prefix()
        .and_then(|p| p.as_str())
        .is_none_or(|p| p.trim().is_empty());
    if only_blank {
        decor.set_prefix("");
    }
    decor.set_suffix(mark);
}

pub(super) fn apply(
    path: &Path,
    entry: &ServerEntry,
    opts: &SetupOptions,
    stamp_before: Option<(u64, SystemTime)>,
) -> Result<SetupOutcome, String> {
    let done = |action, detail: String| {
        Ok(SetupOutcome {
            client: ClientKind::Codex.id(),
            config_path: path.to_path_buf(),
            action,
            detail,
        })
    };
    let raw = if path.exists() {
        fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
    } else {
        String::new()
    };
    let Some(doc) = parse(&raw) else {
        if nothing_to_remove(&raw, entry, opts) {
            return done(SetupAction::Unchanged, "entry not present".into());
        }
        return done(
            SetupAction::SkippedUnparseable,
            "existing TOML could not be parsed; left untouched".into(),
        );
    };
    let found = find(&doc, entry);
    let header = format!("[{SERVERS}.{}]", entry.server_name);
    match found {
        Found::Nothing if opts.remove => {
            return done(SetupAction::Unchanged, "entry not present".into())
        }
        Found::Same if !opts.remove => {
            return done(SetupAction::Unchanged, "already configured".into())
        }
        Found::Custom if !opts.force => {
            let what = if opts.remove { "remove" } else { "overwrite" };
            return done(
                SetupAction::SkippedCustom,
                format!("custom Codex TOML section preserved (pass --force to {what})"),
            );
        }
        _ => {}
    }
    let (action, detail) = match (opts.remove, opts.dry_run, found) {
        (true, true, _) => (
            SetupAction::DryRunRemove,
            "would remove TOML section".to_string(),
        ),
        (true, false, _) => (SetupAction::Removed, "removed TOML section".to_string()),
        (false, true, Found::Nothing) => (SetupAction::DryRunAdd, format!("would write {header}")),
        (false, true, _) => (SetupAction::DryRunUpdate, format!("would write {header}")),
        (false, false, Found::Nothing) => (SetupAction::Added, format!("wrote {header}")),
        (false, false, _) => (SetupAction::UpdatedPath, format!("wrote {header}")),
    };
    if opts.dry_run {
        return done(action, detail);
    }

    let next = match (opts.remove, found) {
        (true, _) => removed(&raw, doc, &entry.server_name),
        (false, Found::Nothing) => added(&raw, doc, entry),
        (false, _) => replaced(&raw, doc, entry, found),
    };
    // Codex refuses a file with a fault in it, and then all servers are gone.
    let expected = if opts.remove {
        Found::Nothing
    } else {
        Found::Same
    };
    if parse(&next).map(|doc| find(&doc, entry)) != Some(expected) {
        return Err(format!(
            "{}: the change would not give a valid file; left untouched",
            path.display()
        ));
    }
    atomic_write_with_backup(path, next.as_bytes(), stamp_before)?;
    done(action, detail)
}
