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
//!
//! Security & correctness invariants:
//! - [`ToolHost::pre_call_check`] (e.g. path confinement) runs BEFORE any live
//!   GUI forwarding so `--root` cannot be bypassed by bridging.
//! - [`ToolHost::is_local_only`] tools (e.g. SEP-1865 dashboards or MCP-only
//!   helpers) always execute locally in the MCP process even when bridged.
//! - Application errors (`ControlError::App`) never drop the GUI bridge and
//!   never double-execute the tool in headless fallback.

use crate::control::{ControlClient, ControlError, ControlRequest};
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

    fn is_read_only_tool(&self, name: &str) -> bool {
        self.headless
            .tools()
            .iter()
            .find(|t| t["name"].as_str() == Some(name))
            .is_some_and(|t| t["annotations"]["readOnlyHint"].as_bool() == Some(true))
    }

    fn call_bridged(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        // Enforce local policy / confinement BEFORE any live GUI forwarding.
        self.headless.pre_call_check(name, args)?;

        // MCP-only or SEP-1865 tools always stay on the local host.
        if self.headless.is_local_only(name) {
            return self.headless.call(name, args);
        }

        self.try_connect_if_eligible();
        if let Some(ref mut cli) = self.client {
            match cli.request("tools.call", json!({ "name": name, "arguments": args })) {
                Ok(v) => return Ok(v),
                Err(ControlError::App(msg)) => {
                    // Application-level rejection: keep the live bridge connected and
                    // NEVER double-execute in headless fallback.
                    return Err(msg);
                }
                Err(ControlError::Transport(msg)) => {
                    // Dead socket: drop so subsequent calls can reconnect after GUI restart.
                    self.client = None;
                    if matches!(self.mode, ConnectMode::Bridged { .. }) {
                        return Err(msg);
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
        if !self.is_read_only_tool(name) {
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
    fn pre_call_check(&self, name: &str, args: &Value) -> Result<(), String> {
        self.headless.pre_call_check(name, args)
    }
    fn is_local_only(&self, name: &str) -> bool {
        self.headless.is_local_only(name)
    }
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.call_bridged(name, args)
    }
    fn call_rich(&mut self, name: &str, args: &Value, opts: &ServerOptions) -> ToolOutput {
        if let Err(e) = self.headless.pre_call_check(name, args) {
            return ToolOutput::error_text(e);
        }
        if self.headless.is_local_only(name) {
            return self.headless.call_rich(name, args, opts);
        }
        self.try_connect_if_eligible();
        if self.client.is_some() || matches!(self.mode, ConnectMode::Bridged { .. }) {
            match self.call_bridged(name, args) {
                Ok(v) => ToolOutput::json_value(&v, opts.compact_json, opts.structured_content),
                Err(e) => ToolOutput::error_text(e),
            }
        } else {
            if !self.is_read_only_tool(name) {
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
    fn is_dynamic_resource(&self, uri: &str) -> bool {
        self.headless.is_dynamic_resource(uri)
    }
    fn revision(&self) -> u64 {
        self.headless.revision()
    }
    fn revision_mut(&mut self) -> u64 {
        self.try_connect_if_eligible();
        if let Some(ref mut cli) = self.client {
            match cli.request("document.revision", json!({})) {
                Ok(v) => {
                    if let Some(rev) = v["revision"].as_u64() {
                        return rev;
                    }
                }
                Err(ControlError::Transport(_)) => {
                    self.client = None;
                }
                Err(ControlError::App(_)) => {}
            }
        }
        self.headless.revision_mut()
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    struct DemoHost {
        origin: &'static str,
        headless_calls: Arc<AtomicUsize>,
    }
    impl ToolHost for DemoHost {
        fn server_name(&self) -> &str {
            "demo-craft"
        }
        fn server_version(&self) -> &str {
            "0.1.0"
        }
        fn tools(&self) -> Vec<Value> {
            vec![
                tool_with_effect(
                    "demo_where",
                    "Where",
                    "Report execution plane",
                    json!({ "type": "object", "properties": {} }),
                    ToolEffect::ReadOnly,
                ),
                tool_with_effect(
                    "demo_fail",
                    "Fail",
                    "Always fails on GUI",
                    json!({ "type": "object", "properties": {} }),
                    ToolEffect::Edits,
                ),
                tool_with_effect(
                    "demo_dashboard",
                    "Dashboard",
                    "SEP-1865 local dashboard",
                    json!({ "type": "object", "properties": {} }),
                    ToolEffect::ReadOnly,
                ),
            ]
        }
        fn pre_call_check(&self, _name: &str, args: &Value) -> Result<(), String> {
            if args["path"].as_str() == Some("/forbidden") {
                return Err("path outside --root".into());
            }
            Ok(())
        }
        fn is_local_only(&self, name: &str) -> bool {
            name == "demo_dashboard"
        }
        fn call(&mut self, _name: &str, _args: &Value) -> Result<Value, String> {
            self.headless_calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!({ "origin": self.origin }))
        }
        fn call_rich(&mut self, name: &str, _args: &Value, _opts: &ServerOptions) -> ToolOutput {
            if name == "demo_dashboard" {
                return ToolOutput {
                    content: vec![json!({ "type": "text", "text": "local-dashboard-rich" })],
                    structured_content: Some(json!({ "local_ui": true })),
                    is_error: false,
                };
            }
            ToolOutput::json_value(&json!({ "origin": self.origin }), false, false)
        }
    }

    #[test]
    fn auto_bridge_preserves_confinement_local_only_app_errors_and_revision() {
        let dir = std::env::temp_dir().join(format!("craft-ctrl-auto-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let headless_calls = Arc::new(AtomicUsize::new(0));
        let mut bridge = LiveBridge::new(
            DemoHost {
                origin: "headless",
                headless_calls: Arc::clone(&headless_calls),
            },
            ConnectMode::Auto {
                control_dir: dir.clone(),
            },
        );
        // Before GUI starts -> runs headless
        assert_eq!(
            bridge.call("demo_where", &json!({})).unwrap()["origin"],
            "headless"
        );
        assert_eq!(headless_calls.load(Ordering::SeqCst), 1);

        // Now GUI starts with ControlServer
        let woken = Arc::new(AtomicBool::new(false));
        let woken_ref = Arc::clone(&woken);
        let gui_calls = Arc::new(AtomicUsize::new(0));
        let gui_calls_ref = Arc::clone(&gui_calls);
        let srv = ControlServer::start("demo-craft", "0.1.0", dir.clone(), 0, move || {
            woken_ref.store(true, Ordering::SeqCst);
        })
        .unwrap();

        let done = Arc::new(AtomicBool::new(false));
        let done_loop = Arc::clone(&done);
        let gui_thread = std::thread::spawn(move || {
            while !done_loop.load(Ordering::SeqCst) {
                for req in srv.poll_requests() {
                    let gc = Arc::clone(&gui_calls_ref);
                    dispatch_control_request(
                        req,
                        Vec::new,
                        move |name, _args| {
                            gc.fetch_add(1, Ordering::SeqCst);
                            if name == "demo_fail" {
                                Err("validation rejected in GUI".into())
                            } else {
                                Ok(json!({ "origin": "live-gui" }))
                            }
                        },
                        42,
                    );
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            drop(srv);
        });

        // 1. Auto-upgrades to live GUI
        let res = bridge.call("demo_where", &json!({})).unwrap();
        assert_eq!(res["origin"], "live-gui");
        assert!(woken.load(Ordering::SeqCst));

        // 2. revision_mut queries live GUI revision (42, not headless 0)
        assert_eq!(bridge.revision_mut(), 42);

        // 3. pre_call_check blocks BEFORE forwarding to GUI
        let gui_before = gui_calls.load(Ordering::SeqCst);
        let err = bridge
            .call("demo_where", &json!({ "path": "/forbidden" }))
            .unwrap_err();
        assert!(err.contains("outside --root"));
        assert_eq!(gui_calls.load(Ordering::SeqCst), gui_before);

        // 4. App error from GUI does NOT drop bridge and does NOT double-execute headless
        let headless_before = headless_calls.load(Ordering::SeqCst);
        let err = bridge.call("demo_fail", &json!({})).unwrap_err();
        assert_eq!(err, "validation rejected in GUI");
        assert_eq!(headless_calls.load(Ordering::SeqCst), headless_before);
        assert_eq!(bridge.active_plane(), "app");

        // 5. Local-only SEP-1865 dashboard still runs locally via call_rich while bridged!
        let gui_before_dash = gui_calls.load(Ordering::SeqCst);
        let dash = bridge.call_rich("demo_dashboard", &json!({}), &ServerOptions::default());
        assert!(!dash.is_error);
        assert_eq!(dash.content[0]["text"], "local-dashboard-rich");
        assert_eq!(gui_calls.load(Ordering::SeqCst), gui_before_dash);

        // Bad token is refused
        let rec = crate::control::read_connection(&dir).unwrap();
        let addr = SocketAddr::from(([127, 0, 0, 1], rec.port));
        assert!(ControlClient::connect(addr, "wrong-token").is_err());

        done.store(true, Ordering::SeqCst);
        let _ = gui_thread.join();
        let _ = fs::remove_dir_all(&dir);
    }
}
