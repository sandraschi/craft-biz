//! NotesApp: an in-memory toy craft used to test craft-host.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use craft_host::people::Caller;
use craft_host::{conflict, HostApp};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

/// A running host on 127.0.0.1 with a NotesApp and named users.
pub struct Harness {
    pub handle: Option<craft_host::ServerHandle>,
    pub url: String,
    pub tokens: std::collections::HashMap<String, String>,
    pub dir: tempfile::TempDir,
}

impl Harness {
    /// Owner `joe.mocky` plus the given extra users.
    pub fn start(extra: &[(&str, craft_host::users::Role)]) -> Harness {
        let dir = tempfile::tempdir().unwrap();
        let users_db = dir.path().join("notes.users.db");
        let mut tokens = std::collections::HashMap::new();
        let owner = craft_host::bootstrap_owner(&users_db, "joe.mocky")
            .unwrap()
            .unwrap();
        tokens.insert("joe.mocky".to_string(), owner);
        {
            let mut store = craft_host::users::UserStore::open(&users_db).unwrap();
            for (name, role) in extra {
                let (_, t) = store.create(name, *role, false).unwrap();
                tokens.insert(name.to_string(), t);
            }
        }
        let cfg = craft_host::HostConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            users_db,
            data_dir: dir.path().join("data"),
        };
        let handle = craft_host::serve(NotesApp::default(), cfg).unwrap();
        let url = format!("http://{}", handle.local_addr);
        Harness {
            handle: Some(handle),
            url,
            tokens,
            dir,
        }
    }

    pub fn token(&self, user: &str) -> &str {
        &self.tokens[user]
    }

    pub fn stop(&mut self) {
        if let Some(h) = self.handle.take() {
            h.shutdown().unwrap();
        }
    }
}

pub fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .into()
}

/// POST /cmd as `token` (None = no header). Returns status and JSON body.
pub fn cmd(url: &str, token: Option<&str>, tool: &str, args: Value) -> (u16, Value) {
    let mut req = agent().post(format!("{url}/cmd"));
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let mut resp = req
        .send_json(json!({ "tool": tool, "args": args }))
        .unwrap();
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_json::<Value>().unwrap_or(Value::Null);
    (status, body)
}

pub fn get(url: &str, path: &str, token: Option<&str>) -> (u16, Value) {
    let mut req = agent().get(format!("{url}{path}"));
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let mut resp = req.call().unwrap();
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_json::<Value>().unwrap_or(Value::Null);
    (status, body)
}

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
            craft_biz::mcp::tool("notes_whoami", "Who is calling", json!({}), &[]),
            craft_biz::mcp::tool("notes_boom", "Panics", json!({}), &[]),
        ]
    }
    fn is_read_only(&self, tool: &str) -> bool {
        matches!(tool, "notes_list" | "notes_whoami")
    }
    fn app_roles(&self) -> Vec<&'static str> {
        vec!["ceo", "ops"]
    }
    fn call_as(&mut self, caller: &Caller, tool: &str, args: &Value) -> Result<Value, String> {
        if tool == "notes_whoami" {
            // Keeps the craft busy, as a long command would.
            let ms = args["hold_ms"].as_u64().unwrap_or(0);
            std::thread::sleep(std::time::Duration::from_millis(ms));
            return Ok(json!({ "name": caller.name, "role": caller.role }));
        }
        self.call(&caller.actor(), tool, args)
    }
    fn call(&mut self, actor: &str, tool: &str, args: &Value) -> Result<Value, String> {
        match tool {
            "notes_list" => {
                Ok(json!({ "notes": self.notes.values().cloned().collect::<Vec<_>>() }))
            }
            "notes_put" => {
                let id = args["id"].as_i64().ok_or("id required")?;
                let text = args["text"].as_str().ok_or("text required")?;
                let version = args["version"].as_i64().unwrap_or(0);
                let current = self.notes.get(&id).cloned();
                let have = current
                    .as_ref()
                    .and_then(|n| n["version"].as_i64())
                    .unwrap_or(0);
                if have != version {
                    let cur = current.unwrap_or(Value::Null);
                    let by = cur["last_actor"].as_str().unwrap_or("").to_string();
                    return Err(conflict(cur, &by));
                }
                let note =
                    json!({ "id": id, "text": text, "version": have + 1, "last_actor": actor });
                self.notes.insert(id, note.clone());
                let eid = self.events.len() as i64 + 1;
                self.events
                    .push(json!({ "id": eid, "kind": "note.put", "note": id, "actor": actor }));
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
        std::fs::write(
            dest,
            serde_json::to_vec(&self.notes.values().collect::<Vec<_>>())
                .map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())
    }
}
