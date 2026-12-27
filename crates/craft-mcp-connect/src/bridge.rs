//! Seamless Auto / Bridged / Headless [`ToolHost`] bridge over [`crate::control`].
//!
//! Mirrors SolidCraft's three connection modes:
//! - [`ConnectMode::Auto`]: probes `connection.json` on each call; bridges live
//!   to the running desktop GUI when available, falls back to headless in-process
//!   execution otherwise, and upgrades to the GUI automatically before any
//!   mutating work happens in headless mode.
//! - [`ConnectMode::Bridged`]: targets an explicit `HOST:PORT` (reads its token
//!   file or explicit token). Stays alive even before the GUI launches and
//!   reconnects automatically after a GUI restart.
//! - [`ConnectMode::Headless`]: always executes in-process without probing the GUI.

use crate::control::{ControlClient, ControlRequest};
use craft_biz::mcp::{CompletionRef, ServerOptions, ToolHost, ToolOutput};
use serde_json::{json, Value};
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;

/// How an MCP server resolves GUI vs headless execution.
#[derive(Debug, Clone)]
pub enum ConnectMode {
    /// Discover a running GUI via `control_dir/connection.json`, else headless.
    Auto { control_dir: PathBuf },
    /// Always bridge to an explicit loopback address (tolerates GUI starting later).
    Bridged {
        addr: SocketAddr,
        control_dir: Option<PathBuf>,
        explicit_token: Option<String>,
    },
    /// Force in-process headless execution.
    Headless,
}

/// Wraps a headless [`ToolHost`] with optional transparent live GUI bridging.
pub struct LiveBridge<H: ToolHost> {
    headless: H,
    mode: ConnectMode,
    client: Option<ControlClient>,
    headless_mutated: bool,
}

impl<H: ToolHost> LiveBridge<H> {
    pub fn new(headless: H, mode: ConnectMode) -> Self {
        Self {
            headless,
            mode,
            client: None,
            headless_mutated: false,
        }
    }

    pub fn headless(&self) -> &H {
        &self.headless
    }

    pub fn headless_mut(&mut self) -> &mut H {
        &mut self.headless
    }

    /// Current execution plane (`"app"` when connected to live GUI, else `"headless"`).
    pub fn active_plane(&mut self) -> &'static str {
        self.try_connect_if_eligible();
        if self.client.is_some() {
            "app"
        } else {
            "headless"
        }
    }

    fn try_connect_if_eligible(&mut self) {
        if self.client.is_some() {
            return;
        }
        match &self.mode {
            ConnectMode::Headless => {}
            ConnectMode::Auto { control_dir } => {
                if !self.headless_mutated {
                    if let Ok(cli) = ControlClient::discover(control_dir) {
                        self.client = Some(cli);
                    }
                }
            }
            ConnectMode::Bridged {
                addr,
                control_dir,
                explicit_token,
            } => {
                let token = explicit_token.clone().or_else(|| {
                    control_dir.as_ref().and_then(|dir| {
                        fs::read_to_string(dir.join(format!("port-{}.token", addr.port())))
                            .ok()
                            .map(|s| s.trim().to_string())
                    })
                });
                if let Some(tok) = token {
                    if let Ok(cli) = ControlClient::connect(*addr, &tok) {
                        self.client = Some(cli);
                    }
                }
            }
        }
    }

    fn call_bridged(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.try_connect_if_eligible();
        if let Some(ref mut cli) = self.client {
            match cli.request("tools.call", json!({ "name": name, "arguments": args })) {
                Ok(v) => return Ok(v),
                Err(e) => {
                    // Drop dead connection so next call can reconnect after GUI restart.
                    self.client = None;
                    if matches!(self.mode, ConnectMode::Bridged { .. }) {
                        return Err(e);
                    }
                }
            }
        }
        if let ConnectMode::Bridged { addr, .. } = &self.mode {
            return Err(format!(
                "no {} app is listening at {addr} (start it with --control {} or enable AI agent control in Preferences)",
                self.headless.server_name(),
                addr.port()
            ));
        }
        // Track whether headless state diverged so Auto stops trying to silently switch mid-edit.
        let is_ro = self
            .headless
            .tools()
            .iter()
            .find(|t| t["name"].as_str() == Some(name))
            .is_some_and(|t| t["annotations"]["readOnlyHint"].as_bool() == Some(true));
        if !is_ro {
            self.headless_mutated = true;
        }
        self.headless.call(name, args)
    }
}

impl<H: ToolHost> ToolHost for LiveBridge<H> {
    fn server_name(&self) -> &str {
        self.headless.server_name()
    }
    fn server_version(&self) -> &str {
        self.headless.server_version()
    }
    fn server_title(&self) -> Option<&str> {
        self.headless.server_title()
    }
    fn instructions(&self) -> Option<String> {
        self.headless.instructions()
    }
    fn tools(&self) -> Vec<Value> {
        self.headless.tools()
    }
    fn core_tool_names(&self) -> Vec<&str> {
        self.headless.core_tool_names()
    }
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.call_bridged(name, args)
    }
    fn call_rich(&mut self, name: &str, args: &Value, opts: &ServerOptions) -> ToolOutput {
        // If bridged to a live GUI, execute remotely; otherwise allow full rich output locally.
        self.try_connect_if_eligible();
        if self.client.is_some() || matches!(self.mode, ConnectMode::Bridged { .. }) {
            match self.call_bridged(name, args) {
                Ok(v) => ToolOutput::json_value(&v, opts.compact_json, opts.structured_content),
                Err(e) => ToolOutput::error_text(e),
            }
        } else {
            let is_ro = self
                .headless
                .tools()
                .iter()
                .find(|t| t["name"].as_str() == Some(name))
                .is_some_and(|t| t["annotations"]["readOnlyHint"].as_bool() == Some(true));
            if !is_ro {
                self.headless_mutated = true;
            }
            self.headless.call_rich(name, args, opts)
        }
    }
    fn resources(&self) -> Vec<Value> {
        self.headless.resources()
    }
    fn resource_templates(&self) -> Vec<Value> {
        self.headless.resource_templates()
    }
    fn read_resource(&self, uri: &str) -> Result<Vec<Value>, String> {
        self.headless.read_resource(uri)
    }
    fn resource_exists(&self, uri: &str) -> bool {
        self.headless.resource_exists(uri)
    }
    fn revision(&self) -> u64 {
        self.headless.revision()
    }
    fn prompts(&self) -> Vec<Value> {
        self.headless.prompts()
    }
    fn get_prompt(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.headless.get_prompt(name, args)
    }
    fn complete(&mut self, r: CompletionRef<'_>, arg: &str, val: &str) -> Vec<String> {
        self.headless.complete(r, arg, val)
    }
    fn checkpoint(&mut self) -> Result<Option<Value>, String> {
        self.headless.checkpoint()
    }
    fn restore_checkpoint(&mut self, token: Value) -> Result<(), String> {
        self.headless.restore_checkpoint(token)
    }
}

/// Standard GUI-side dispatcher for a [`ControlRequest`] against a tool callback.
pub fn dispatch_control_request(
    req: ControlRequest,
    tools_fn: impl FnOnce() -> Vec<Value>,
    call_fn: impl FnOnce(&str, &Value) -> Result<Value, String>,
    revision: u64,
) {
    let result = match req.method.as_str() {
        "tools.list" => Ok(json!({ "tools": tools_fn() })),
        "tools.call" => {
            let name = req.params["name"].as_str().unwrap_or("");
            let args = req
                .params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            call_fn(name, &args)
        }
        "document.revision" => Ok(json!({ "revision": revision })),
        other => Err(format!("unknown control method `{other}`")),
    };
    req.answer(result);
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::control::ControlServer;
    use craft_biz::mcp::{tool_with_effect, ToolEffect};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    struct DemoHost {
        origin: &'static str,
    }
    impl ToolHost for DemoHost {
        fn server_name(&self) -> &str {
            "demo-craft"
        }
        fn server_version(&self) -> &str {
            "0.1.0"
        }
        fn tools(&self) -> Vec<Value> {
            vec![tool_with_effect(
                "demo_where",
                "Where",
                "Report execution plane",
                json!({ "type": "object", "properties": {} }),
                ToolEffect::ReadOnly,
            )]
        }
        fn call(&mut self, _name: &str, _args: &Value) -> Result<Value, String> {
            Ok(json!({ "origin": self.origin }))
        }
    }

    #[test]
    fn auto_mode_starts_headless_then_upgrades_to_live_gui() {
        let dir = std::env::temp_dir().join(format!("craft-ctrl-auto-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let mut bridge = LiveBridge::new(
            DemoHost { origin: "headless" },
            ConnectMode::Auto {
                control_dir: dir.clone(),
            },
        );
        // Before GUI starts -> runs headless
        assert_eq!(
            bridge.call("demo_where", &json!({})).unwrap()["origin"],
            "headless"
        );

        // Now GUI starts with ControlServer
        let woken = Arc::new(AtomicBool::new(false));
        let woken_ref = Arc::clone(&woken);
        let srv = ControlServer::start("demo-craft", "0.1.0", dir.clone(), 0, move || {
            woken_ref.store(true, Ordering::SeqCst);
        })
        .unwrap();

        // Spawn a mock GUI loop draining ControlServer
        let done = Arc::new(AtomicBool::new(false));
        let done_loop = Arc::clone(&done);
        let gui_thread = std::thread::spawn(move || {
            while !done_loop.load(Ordering::SeqCst) {
                for req in srv.poll_requests() {
                    dispatch_control_request(
                        req,
                        Vec::new,
                        |_name, _args| Ok(json!({ "origin": "live-gui" })),
                        42,
                    );
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            drop(srv);
        });

        // Next call auto-upgrades to the live GUI!
        let res = bridge.call("demo_where", &json!({})).unwrap();
        assert_eq!(res["origin"], "live-gui");
        assert!(woken.load(Ordering::SeqCst));

        // Bad token is refused
        let rec = crate::control::read_connection(&dir).unwrap();
        let addr = SocketAddr::from(([127, 0, 0, 1], rec.port));
        assert!(ControlClient::connect(addr, "wrong-token").is_err());

        done.store(true, Ordering::SeqCst);
        let _ = gui_thread.join();
        let _ = fs::remove_dir_all(&dir);
    }
}
