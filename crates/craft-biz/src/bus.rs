//! File event bus between back-office craft apps (outbox/inbox/ack).
//!
//! Layout under the bus root (default `%LOCALAPPDATA%\craft-biz\bus`, override
//! with `CRAFT_BIZ_BUS`):
//!
//! ```text
//! <root>/<app>/inbox/<id>.json    waiting events
//! <root>/<app>/done/<id>.json     acknowledged
//! <root>/<app>/failed/<id>.json   rejected, with "error" added
//! ```
//!
//! No daemon: a target app consumes its inbox only when asked (`inbox drain`).
//! Writes are atomic (temp file + rename) so a reader never sees half an event.

use crate::{BizError, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// Largest serialized event accepted, in bytes.
pub const MAX_EVENT_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// Version of the event format. Files written before this field existed
    /// read as version 1.
    #[serde(default = "first_version")]
    pub version: u32,
    pub id: String,
    pub kind: String,
    pub source: String,
    pub target: String,
    pub created: String,
    pub payload: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The event format this library writes, and the newest it reads.
pub const EVENT_VERSION: u32 = 1;

fn first_version() -> u32 {
    1
}

/// A new event id: a UUID version 7, so ids sort by the time they were made.
/// Apps that write event files themselves use this instead of a random UUID.
pub fn new_event_id() -> String {
    uuid::Uuid::now_v7().to_string()
}

/// SQL for the table in which an app keeps the ids of events it has applied.
/// See [`Bus::drain_once`].
pub const APPLIED_EVENTS_TABLE: &str = "CREATE TABLE IF NOT EXISTS bus_applied_events (
    event_id TEXT PRIMARY KEY,
    applied_at TEXT NOT NULL
)";

/// What one [`Bus::drain_once`] run did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DrainReport {
    /// Events applied in this run.
    pub applied: usize,
    /// Events that had been applied before and were only acknowledged now.
    pub repeated: usize,
    /// Events rejected, with the reason kept in `failed/`.
    pub rejected: usize,
    /// Ids that could not be moved out of the inbox. They stay pending and
    /// are settled by the next run without being applied again.
    pub unsettled: Vec<String>,
}

/// App names and event kinds: lower-case ASCII, digits, `-`, `.`, `_`, 1-64
/// chars, no leading dot. Keeps every path component inside the bus root.
pub fn validate_name(s: &str) -> Result<()> {
    let ok = !s.is_empty()
        && s.len() <= 64
        && !s.starts_with('.')
        && s.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
        });
    if ok {
        Ok(())
    } else {
        Err(BizError::Invalid(format!("bad bus name {s:?}")))
    }
}

fn validate_id(s: &str) -> Result<()> {
    let ok = s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(BizError::Invalid(format!("bad event id {s:?}")))
    }
}

pub struct Bus {
    root: PathBuf,
}

impl Bus {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Bus { root: root.into() }
    }

    /// `CRAFT_BIZ_BUS`, else `%LOCALAPPDATA%\craft-biz\bus`, else `./craft-biz-bus`.
    pub fn default_root() -> PathBuf {
        if let Ok(p) = std::env::var("CRAFT_BIZ_BUS") {
            if !p.trim().is_empty() {
                return PathBuf::from(p);
            }
        }
        if let Ok(p) = std::env::var("LOCALAPPDATA") {
            if !p.trim().is_empty() {
                return Path::new(&p).join("craft-biz").join("bus");
            }
        }
        PathBuf::from("craft-biz-bus")
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn dir(&self, app: &str, sub: &str) -> Result<PathBuf> {
        validate_name(app)?;
        Ok(self.root.join(app).join(sub))
    }

    /// Write an event into `target`'s inbox. Returns the event.
    pub fn emit(&self, source: &str, target: &str, kind: &str, payload: Value) -> Result<Event> {
        validate_name(source)?;
        validate_name(kind)?;
        let event = Event {
            version: EVENT_VERSION,
            id: new_event_id(),
            kind: kind.to_string(),
            source: source.to_string(),
            target: target.to_string(),
            created: chrono::Utc::now().to_rfc3339(),
            payload,
            error: None,
        };
        let bytes = serde_json::to_vec_pretty(&event)?;
        if bytes.len() > MAX_EVENT_BYTES {
            return Err(BizError::Invalid("event payload too large".into()));
        }
        let inbox = self.dir(target, "inbox")?;
        fs::create_dir_all(&inbox)?;
        write_atomic(&inbox, &event.id, &bytes)?;
        Ok(event)
    }

    /// Waiting events for `app`, oldest first by their `created` time, then by
    /// id. The time decides, so events from a sender with random ids are still
    /// handled in the order they were written.
    /// Unreadable or oversized files are moved to `failed/` rather than blocking the queue,
    /// and so are events in a newer format than this library reads.
    pub fn pending(&self, app: &str) -> Result<Vec<Event>> {
        let inbox = self.dir(app, "inbox")?;
        if !inbox.exists() {
            return Ok(Vec::new());
        }
        let mut names: Vec<String> = fs::read_dir(&inbox)?
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".json"))
            .collect();
        names.sort();
        let mut out = Vec::new();
        for name in names {
            let path = inbox.join(&name);
            let parsed = fs::metadata(&path)
                .map_err(BizError::from)
                .and_then(|m| {
                    if m.len() as usize > MAX_EVENT_BYTES {
                        Err(BizError::Invalid("event file too large".into()))
                    } else {
                        Ok(())
                    }
                })
                .and_then(|_| fs::read(&path).map_err(BizError::from))
                .and_then(|b| serde_json::from_slice::<Event>(&b).map_err(BizError::from));
            match parsed {
                Ok(ev) if validate_id(&ev.id).is_ok() && format!("{}.json", ev.id) == name => {
                    if ev.version > EVENT_VERSION {
                        let why = format!(
                            "event format {} is newer than this app reads ({EVENT_VERSION}); update the app, then retry",
                            ev.version
                        );
                        self.reject(app, &ev.id, &why)?;
                    } else {
                        out.push(ev)
                    }
                }
                Ok(_) | Err(_) => {
                    let failed = self.dir(app, "failed")?;
                    fs::create_dir_all(&failed)?;
                    fs::rename(&path, failed.join(&name))?;
                }
            }
        }
        out.sort_by(|a, b| (written_at(a), &a.id).cmp(&(written_at(b), &b.id)));
        Ok(out)
    }

    /// Handles every waiting event of `app` at most once, also when an
    /// earlier run applied an event and then could not acknowledge it, or when
    /// two programs drain the same inbox.
    ///
    /// `already_applied(id)` says whether the app has applied this event
    /// before. `apply(event)` applies it and returns `Err(reason)` to reject
    /// it. The guarantee rests on one rule for the app: `apply` records the
    /// event id in the same database transaction as its changes (table
    /// [`APPLIED_EVENTS_TABLE`]), so "applied" and "recorded" cannot differ.
    pub fn drain_once(
        &self,
        app: &str,
        already_applied: impl Fn(&str) -> std::result::Result<bool, String>,
        mut apply: impl FnMut(&Event) -> std::result::Result<(), String>,
    ) -> Result<DrainReport> {
        let mut report = DrainReport::default();
        for ev in self.pending(app)? {
            let seen = already_applied(&ev.id).map_err(BizError::Invalid)?;
            let outcome = if seen { Ok(()) } else { apply(&ev) };
            let settled = match &outcome {
                Ok(()) => self.ack(app, &ev.id),
                Err(reason) => self.reject(app, &ev.id, reason),
            };
            match (outcome, seen) {
                (Ok(()), true) => report.repeated += 1,
                (Ok(()), false) => report.applied += 1,
                (Err(_), _) => report.rejected += 1,
            }
            if settled.is_err() {
                report.unsettled.push(ev.id);
            }
        }
        Ok(report)
    }

    /// Mark an event handled.
    pub fn ack(&self, app: &str, id: &str) -> Result<()> {
        validate_id(id)?;
        let from = self.dir(app, "inbox")?.join(format!("{id}.json"));
        let done = self.dir(app, "done")?;
        fs::create_dir_all(&done)?;
        fs::rename(from, done.join(format!("{id}.json")))?;
        Ok(())
    }

    /// Mark an event rejected, recording why.
    pub fn reject(&self, app: &str, id: &str, reason: &str) -> Result<()> {
        validate_id(id)?;
        let from = self.dir(app, "inbox")?.join(format!("{id}.json"));
        let bytes = fs::read(&from)?;
        let mut ev: Event = serde_json::from_slice(&bytes)?;
        ev.error = Some(reason.chars().take(2000).collect());
        let failed = self.dir(app, "failed")?;
        fs::create_dir_all(&failed)?;
        write_atomic(&failed, id, &serde_json::to_vec_pretty(&ev)?)?;
        fs::remove_file(from)?;
        Ok(())
    }

    /// Events of `app` in one state, newest first, at most `limit`.
    /// Unreadable files are skipped (pending() quarantines them).
    pub fn history(&self, app: &str, state: EventState, limit: usize) -> Result<Vec<Event>> {
        read_events(&self.dir(app, state.dir())?, limit)
    }

    /// Events that `source` sent to any app, with their state at the target,
    /// newest first, at most `limit`. This is how a sender sees whether the
    /// other app applied or rejected what it sent.
    pub fn outgoing(&self, source: &str, limit: usize) -> Result<Vec<(Event, EventState)>> {
        validate_name(source)?;
        let mut out = Vec::new();
        if !self.root.exists() {
            return Ok(out);
        }
        for entry in fs::read_dir(&self.root)?.filter_map(|e| e.ok()) {
            let Ok(app) = entry.file_name().into_string() else {
                continue;
            };
            if validate_name(&app).is_err() || !entry.path().is_dir() {
                continue;
            }
            for state in [EventState::Pending, EventState::Done, EventState::Failed] {
                for ev in read_events(&self.dir(&app, state.dir())?, usize::MAX)? {
                    if ev.source == source {
                        out.push((ev, state));
                    }
                }
            }
        }
        out.sort_by(|a, b| b.0.id.cmp(&a.0.id));
        out.truncate(limit);
        Ok(out)
    }

    /// Put a rejected event back into the inbox (error cleared) to try again.
    pub fn retry(&self, app: &str, id: &str) -> Result<()> {
        validate_id(id)?;
        let from = self.dir(app, "failed")?.join(format!("{id}.json"));
        let mut ev: Event = serde_json::from_slice(&fs::read(&from)?)?;
        ev.error = None;
        let inbox = self.dir(app, "inbox")?;
        fs::create_dir_all(&inbox)?;
        write_atomic(&inbox, id, &serde_json::to_vec_pretty(&ev)?)?;
        fs::remove_file(from)?;
        Ok(())
    }
}

/// Where an event sits at its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventState {
    Pending,
    Done,
    Failed,
}

impl EventState {
    fn dir(self) -> &'static str {
        match self {
            EventState::Pending => "inbox",
            EventState::Done => "done",
            EventState::Failed => "failed",
        }
    }
}

/// When the event was written; an unreadable time sorts first.
fn written_at(ev: &Event) -> chrono::DateTime<chrono::FixedOffset> {
    chrono::DateTime::parse_from_rfc3339(&ev.created).unwrap_or_default()
}

fn read_events(dir: &Path, limit: usize) -> Result<Vec<Event>> {
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut names: Vec<String> = fs::read_dir(dir)?
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".json") && !n.starts_with('.'))
        .collect();
    names.sort_by(|a, b| b.cmp(a));
    let mut out = Vec::new();
    for name in names {
        if out.len() >= limit {
            break;
        }
        let path = dir.join(&name);
        let small = fs::metadata(&path).is_ok_and(|m| m.len() as usize <= MAX_EVENT_BYTES);
        if !small {
            continue;
        }
        if let Some(ev) = fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Event>(&b).ok())
        {
            out.push(ev);
        }
    }
    Ok(out)
}

fn write_atomic(dir: &Path, id: &str, bytes: &[u8]) -> Result<()> {
    let tmp = dir.join(format!(".{id}.tmp"));
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, dir.join(format!("{id}.json")))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn temp_bus(tag: &str) -> Bus {
        let dir =
            std::env::temp_dir().join(format!("craft-biz-bus-test-{tag}-{}", uuid::Uuid::now_v7()));
        Bus::new(dir)
    }

    #[test]
    fn emit_pending_ack_roundtrip() {
        let bus = temp_bus("rt");
        let a = bus
            .emit(
                "assetcraft",
                "buchcraft",
                "asset.depreciation_due",
                json!({"amount_cents": 133_333}),
            )
            .unwrap();
        let b = bus
            .emit(
                "assetcraft",
                "buchcraft",
                "asset.depreciation_due",
                json!({"amount_cents": 1}),
            )
            .unwrap();
        let pending = bus.pending("buchcraft").unwrap();
        assert_eq!(
            pending.iter().map(|e| e.id.clone()).collect::<Vec<_>>(),
            vec![a.id.clone(), b.id.clone()]
        );
        bus.ack("buchcraft", &a.id).unwrap();
        bus.reject("buchcraft", &b.id, "account 7000 closed")
            .unwrap();
        assert!(bus.pending("buchcraft").unwrap().is_empty());
        let failed = bus
            .root()
            .join("buchcraft")
            .join("failed")
            .join(format!("{}.json", b.id));
        let ev: Event = serde_json::from_slice(&fs::read(failed).unwrap()).unwrap();
        assert_eq!(ev.error.as_deref(), Some("account 7000 closed"));
        let _ = fs::remove_dir_all(bus.root());
    }

    /// An event file as another app would write it by hand.
    fn write_event(bus: &Bus, app: &str, id: &str, created: &str, extra: Value) {
        let inbox = bus.root().join(app).join("inbox");
        fs::create_dir_all(&inbox).unwrap();
        let mut ev = json!({ "id": id, "kind": "sale", "source": "smbcraft",
            "target": app, "created": created, "payload": {} });
        if let (Some(obj), Some(more)) = (ev.as_object_mut(), extra.as_object()) {
            obj.extend(more.clone());
        }
        fs::write(inbox.join(format!("{id}.json")), ev.to_string()).unwrap();
    }

    #[test]
    fn an_event_replayed_after_a_lost_acknowledgement_is_applied_once() {
        let bus = temp_bus("once");
        let ev = bus
            .emit(
                "shopcraft",
                "stockcraft",
                "channel.sale_committed",
                json!({}),
            )
            .unwrap();
        let inbox_file = bus
            .root()
            .join("stockcraft")
            .join("inbox")
            .join(format!("{}.json", ev.id));
        let copy = fs::read(&inbox_file).unwrap();

        let applied = std::cell::RefCell::new(Vec::<String>::new());
        let drain = || {
            bus.drain_once(
                "stockcraft",
                |id| Ok(applied.borrow().iter().any(|a| a == id)),
                |e| {
                    applied.borrow_mut().push(e.id.clone());
                    Ok(())
                },
            )
            .unwrap()
        };
        assert_eq!(drain().applied, 1);
        // The acknowledgement was lost: the event is in the inbox again.
        fs::write(&inbox_file, &copy).unwrap();
        let second = drain();
        assert_eq!((second.applied, second.repeated), (0, 1));
        assert_eq!(applied.borrow().len(), 1);
        assert!(bus.pending("stockcraft").unwrap().is_empty());
        let _ = fs::remove_dir_all(bus.root());
    }

    #[test]
    fn a_rejected_event_is_not_recorded_as_applied() {
        let bus = temp_bus("reject");
        bus.emit("shopcraft", "stockcraft", "sale", json!({}))
            .unwrap();
        let report = bus
            .drain_once("stockcraft", |_| Ok(false), |_| Err("no such SKU".into()))
            .unwrap();
        assert_eq!((report.applied, report.rejected), (0, 1));
        let failed = bus.history("stockcraft", EventState::Failed, 5).unwrap();
        assert_eq!(failed[0].error.as_deref(), Some("no such SKU"));
        let _ = fs::remove_dir_all(bus.root());
    }

    #[test]
    fn events_with_random_ids_are_handled_in_the_order_they_were_written() {
        let bus = temp_bus("order");
        // The later event has the id that sorts first.
        write_event(
            &bus,
            "stockcraft",
            "00000000-0000-4000-8000-000000000001",
            "2026-12-23T10:00:05+00:00",
            json!({}),
        );
        write_event(
            &bus,
            "stockcraft",
            "ffffffff-ffff-4fff-8fff-ffffffffffff",
            "2026-12-23T10:00:01.5+00:00",
            json!({}),
        );
        let pending = bus.pending("stockcraft").unwrap();
        assert!(pending[0].created < pending[1].created);
        assert_eq!(pending[0].version, 1, "a file without the field");
        let _ = fs::remove_dir_all(bus.root());
    }

    #[test]
    fn an_event_in_a_newer_format_is_set_aside_with_a_reason() {
        let bus = temp_bus("newer");
        let id = "018f0000-0000-7000-8000-000000000001";
        write_event(
            &bus,
            "stockcraft",
            id,
            "2026-12-23T10:00:00+00:00",
            json!({ "version": EVENT_VERSION + 1 }),
        );
        assert!(bus.pending("stockcraft").unwrap().is_empty());
        let failed = bus.history("stockcraft", EventState::Failed, 5).unwrap();
        assert_eq!(failed[0].id, id);
        assert!(failed[0].error.is_some());
        let _ = fs::remove_dir_all(bus.root());
    }

    #[test]
    fn history_outgoing_and_retry() {
        let bus = temp_bus("hist");
        let a = bus
            .emit("deskcraft", "taskcraft", "ticket.escalated", json!({}))
            .unwrap();
        let b = bus
            .emit("deskcraft", "gaincraft", "signal.negative", json!({}))
            .unwrap();
        let c = bus
            .emit("contractcraft", "gaincraft", "contract.executed", json!({}))
            .unwrap();
        bus.ack("taskcraft", &a.id).unwrap();
        bus.reject("gaincraft", &b.id, "no account").unwrap();
        let out = bus.outgoing("deskcraft", 10).unwrap();
        assert_eq!(out.len(), 2, "only deskcraft's events");
        assert_eq!(
            (out[0].0.id.clone(), out[0].1),
            (b.id.clone(), EventState::Failed),
            "newest first"
        );
        assert_eq!(out[1].1, EventState::Done);
        assert_eq!(
            bus.history("gaincraft", EventState::Failed, 10).unwrap()[0]
                .error
                .as_deref(),
            Some("no account")
        );
        assert_eq!(
            bus.history("gaincraft", EventState::Pending, 10).unwrap()[0].id,
            c.id
        );
        bus.retry("gaincraft", &b.id).unwrap();
        let pending = bus.pending("gaincraft").unwrap();
        assert_eq!(pending.len(), 2);
        assert!(pending.iter().all(|e| e.error.is_none()));
        assert!(bus
            .history("gaincraft", EventState::Failed, 10)
            .unwrap()
            .is_empty());
        assert!(bus.retry("gaincraft", "../x").is_err());
        assert!(Bus::new(bus.root().join("nothing"))
            .outgoing("deskcraft", 5)
            .unwrap()
            .is_empty());
        let _ = fs::remove_dir_all(bus.root());
    }

    #[test]
    fn hostile_names_rejected() {
        let bus = temp_bus("hostile");
        for bad in ["..", "../x", "a/b", "A", "", ".hidden", "c:\\x"] {
            assert!(
                bus.emit("assetcraft", bad, "k", json!({})).is_err(),
                "{bad:?}"
            );
        }
        assert!(bus.ack("buchcraft", "../../etc/passwd").is_err());
        assert!(bus.pending("..").is_err());
    }

    #[test]
    fn junk_files_are_quarantined_not_fatal() {
        let bus = temp_bus("junk");
        let inbox = bus.root().join("taskcraft").join("inbox");
        fs::create_dir_all(&inbox).unwrap();
        fs::write(inbox.join("garbage.json"), b"{not json").unwrap();
        let ok = bus
            .emit(
                "deskcraft",
                "taskcraft",
                "ticket.escalated",
                json!({"ticket": 7}),
            )
            .unwrap();
        let pending = bus.pending("taskcraft").unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending.first().map(|e| e.id.clone()), Some(ok.id));
        assert!(bus
            .root()
            .join("taskcraft")
            .join("failed")
            .join("garbage.json")
            .exists());
        let _ = fs::remove_dir_all(bus.root());
    }
}
