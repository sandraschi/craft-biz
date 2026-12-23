//! What a craft implements to be hosted, and the conflict convention.

use crate::people::Caller;
use serde_json::{json, Value};
use std::path::Path;

/// A craft that can be served by craft-host. Same shape as the craft's MCP
/// `ToolHost`, plus the actor, the change feed and backups.
pub trait HostApp: Send + 'static {
    fn name(&self) -> &str;
    fn version(&self) -> &str;
    /// Tool descriptors, the same list the craft's MCP server returns.
    fn tools(&self) -> Vec<Value>;
    /// True when the tool never writes. Viewers may call only these.
    fn is_read_only(&self, tool: &str) -> bool;
    /// Run a tool as `actor` (`user:<name>` or `agent:<name>`). A stale record
    /// version must be reported with [`conflict`].
    fn call(&mut self, actor: &str, tool: &str, args: &Value) -> Result<Value, String>;
    /// Run a tool for `caller`. A craft with roles decides here what the
    /// caller may do; the role comes from the host, never from `args`.
    fn call_as(&mut self, caller: &Caller, tool: &str, args: &Value) -> Result<Value, String> {
        self.call(&caller.actor(), tool, args)
    }
    /// History for `caller`, who may not be allowed to see all of it.
    fn events_since_as(
        &mut self,
        _caller: &Caller,
        since: i64,
        limit: usize,
    ) -> Result<Vec<Value>, String> {
        self.events_since(since, limit)
    }
    /// The craft's own roles, needed for [`crate::serve_people`].
    fn app_roles(&self) -> Vec<&'static str> {
        Vec::new()
    }
    /// History rows newer than `since`, ascending, each with an integer `id`.
    fn events_since(&mut self, since: i64, limit: usize) -> Result<Vec<Value>, String>;
    /// Write a consistent copy of the database to `dest`.
    fn backup_to(&mut self, dest: &Path) -> Result<(), String>;
}

/// A write refused because the record changed since the caller read it.
#[derive(Debug, Clone, PartialEq)]
pub struct Conflict {
    pub current: Value,
    pub changed_by: String,
}

/// Error string a craft returns for a stale version. The host turns it into
/// HTTP 409 with the current state.
pub fn conflict(current: Value, changed_by: &str) -> String {
    json!({ "conflict": { "current": current, "changed_by": changed_by } }).to_string()
}

/// Recognise an error string made by [`conflict`].
pub fn parse_conflict(err: &str) -> Option<Conflict> {
    let v: Value = serde_json::from_str(err).ok()?;
    let c = v.get("conflict")?;
    Some(Conflict {
        current: c.get("current")?.clone(),
        changed_by: c.get("changed_by")?.as_str()?.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conflict_roundtrips() {
        let err = conflict(json!({"id": 1, "version": 3}), "user:joe");
        assert_eq!(
            parse_conflict(&err),
            Some(Conflict {
                current: json!({"id": 1, "version": 3}),
                changed_by: "user:joe".into()
            })
        );
        assert_eq!(parse_conflict("plain error"), None);
        assert_eq!(parse_conflict("{\"x\":1}"), None);
    }
}
