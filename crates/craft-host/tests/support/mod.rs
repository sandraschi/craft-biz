//! NotesApp: an in-memory toy craft used to test craft-host.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_host::{conflict, HostApp};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Default)]
pub struct NotesApp {
    notes: BTreeMap<i64, Value>,
    events: Vec<Value>,
}

impl HostApp for NotesApp {
    fn name(&self) -> &str {
        "notes"
    }
    fn version(&self) -> &str {
        "0.0.1"
    }
    fn tools(&self) -> Vec<Value> {
        vec![
            craft_biz::mcp::tool("notes_list", "List notes", json!({}), &[]),
            craft_biz::mcp::tool(
                "notes_put",
                "Create (version 0) or update a note",
                json!({ "id": {"type": "integer"}, "text": {"type": "string"}, "version": {"type": "integer"} }),
                &["id", "text"],
            ),
            craft_biz::mcp::tool("notes_boom", "Panics", json!({}), &[]),
        ]
    }
    fn is_read_only(&self, tool: &str) -> bool {
        tool == "notes_list"
    }
    fn call(&mut self, actor: &str, tool: &str, args: &Value) -> Result<Value, String> {
        match tool {
            "notes_list" => Ok(json!({ "notes": self.notes.values().cloned().collect::<Vec<_>>() })),
            "notes_put" => {
                let id = args["id"].as_i64().ok_or("id required")?;
                let text = args["text"].as_str().ok_or("text required")?;
                let version = args["version"].as_i64().unwrap_or(0);
                let current = self.notes.get(&id).cloned();
                let have = current.as_ref().and_then(|n| n["version"].as_i64()).unwrap_or(0);
                if have != version {
                    let cur = current.unwrap_or(Value::Null);
                    let by = cur["last_actor"].as_str().unwrap_or("").to_string();
                    return Err(conflict(cur, &by));
                }
                let note = json!({ "id": id, "text": text, "version": have + 1, "last_actor": actor });
                self.notes.insert(id, note.clone());
                let eid = self.events.len() as i64 + 1;
                self.events.push(json!({ "id": eid, "kind": "note.put", "note": id, "actor": actor }));
                Ok(note)
            }
            "notes_boom" => panic!("boom"),
            other => Err(format!("unknown tool {other}")),
        }
    }
    fn events_since(&mut self, since: i64, limit: usize) -> Result<Vec<Value>, String> {
        Ok(self
            .events
            .iter()
            .filter(|e| e["id"].as_i64().unwrap_or(0) > since)
            .take(limit)
            .cloned()
            .collect())
    }
    fn backup_to(&mut self, dest: &Path) -> Result<(), String> {
        std::fs::write(dest, serde_json::to_vec(&self.notes.values().collect::<Vec<_>>()).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())
    }
}
