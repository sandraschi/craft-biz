//! Shared MCP `2026-07-28`..`2024-11-05` server machinery for all fleet craft apps.
//!
//! Invariants (RUST_ARTCRAFT_STANDARD gate 4):
//! - stdout carries only line-delimited JSON-RPC; diagnostics go to stderr.
//! - Notifications (no `id`) never get a response; explicit `id: null` gets `-32600`.
//! - Oversized lines are consumed in bounded space without OOMing.
//! - Backwards-compatible with every existing [`ToolHost`] implementation: all
//!   new protocol hooks have safe defaults.

pub mod batch;
pub mod discovery;
pub mod schema;

pub use schema::ParamCheck;

use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, Write};

pub const PROTOCOL_VERSION: &str = "2026-07-28";
/// Versions this server negotiates on `initialize`.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    PROTOCOL_VERSION,
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];
/// Longest request line accepted (hostile-input fence).
pub const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;
/// Maximum concurrent resource subscriptions per session.
pub const MAX_SUBSCRIPTIONS: usize = 256;
/// Maximum suggestions returned by `completion/complete` (MCP limit).
pub const MAX_COMPLETIONS: usize = 100;
/// Bounded ring size for recorded `notifications/cancelled` request IDs.
const MAX_CANCELLED_IDS: usize = 256;

/// What a tool may do, mapped directly onto MCP tool annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolEffect {
    /// Only inspects state; safe to auto-approve.
    ReadOnly,
    /// Mutates in-memory or local app state (reversible or scoped).
    Edits,
    /// Replaces state destructively (e.g. reset / delete / close).
    Replaces,
    /// Reads/writes external files, processes, or network resources.
    Files,
}

/// Which tools `tools/list` advertises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolMode {
    /// Advertise the full tool catalog (legacy default for manifest parity).
    #[default]
    All,
    /// Advertise only compact core tools (`find_commands`, `describe_command`,
    /// `call_command`, `batch`, plus `ToolHost::core_tool_names()`); all other
    /// tools remain directly callable by name or through `call_command`.
    Core,
}

/// Server runtime flags controlling validation, compactness, and output shape.
#[derive(Debug, Clone, Default)]
pub struct ServerOptions {
    pub param_check: ParamCheck,
    pub tool_mode: ToolMode,
    /// Emit `structuredContent` alongside text content on every tool result.
    pub structured_content: bool,
    /// Compact (single-line) JSON inside text content blocks instead of pretty-printed.
    pub compact_json: bool,
    /// Expose `find_commands`, `describe_command`, `call_command`, and `batch` in `tools/list`
    /// even when `tool_mode` is `ToolMode::All`. (Always callable by name when enabled.)
    pub expose_meta_tools: bool,
    /// Reject non-string / non-integer request IDs with `-32600`.
    pub strict_request_ids: bool,
}

/// Reference target for `completion/complete`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionRef<'a> {
    Prompt(&'a str),
    Resource(&'a str),
}

/// Rich return envelope for [`ToolHost::call_rich`] supporting text, PNG image
/// blocks, structuredContent, and SEP-1865 MCP App payloads.
#[derive(Debug, Clone)]
pub struct ToolOutput {
    pub content: Vec<Value>,
    pub structured_content: Option<Value>,
    pub is_error: bool,
}

impl ToolOutput {
    pub fn json_value(value: &Value, compact: bool, include_structured: bool) -> Self {
        let text = if compact {
            value.to_string()
        } else {
            serde_json::to_string_pretty(value).unwrap_or_else(|e| e.to_string())
        };
        let structured = if include_structured {
            Some(if value.is_object() {
                value.clone()
            } else {
                json!({ "result": value })
            })
        } else {
            None
        };
        Self {
            content: vec![json!({ "type": "text", "text": text })],
            structured_content: structured,
            is_error: false,
        }
    }

    pub fn error_text(msg: impl Into<String>) -> Self {
        Self {
            content: vec![
                json!({ "type": "text", "text": json!({ "error": msg.into() }).to_string() }),
            ],
            structured_content: None,
            is_error: true,
        }
    }

    /// Return a PNG (or other MIME) image block paired with a caption text block.
    pub fn image(bytes: &[u8], mime_type: &str, caption: impl Into<String>) -> Self {
        Self {
            content: vec![
                json!({ "type": "image", "data": base64_encode(bytes), "mimeType": mime_type }),
                json!({ "type": "text", "text": caption.into() }),
            ],
            structured_content: None,
            is_error: false,
        }
    }

    /// Convert directly into an MCP `tools/call` result object.
    pub fn into_mcp_result(self) -> Value {
        let mut out = json!({
            "content": self.content,
            "isError": self.is_error,
        });
        if let Some(sc) = self.structured_content {
            out["structuredContent"] = sc;
        }
        out
    }
}

/// What an app implements to be served over MCP.
pub trait ToolHost {
    fn server_name(&self) -> &str;
    fn server_version(&self) -> &str;
    /// Optional human-readable server title (`serverInfo.title`).
    fn server_title(&self) -> Option<&str> {
        None
    }
    /// Usage instructions sent to clients on `initialize`.
    fn instructions(&self) -> Option<String> {
        None
    }
    /// Full tool catalog (`name`, `description`, `inputSchema`, optional `annotations`).
    fn tools(&self) -> Vec<Value>;
    /// Tool names kept in `tools/list` when running in [`ToolMode::Core`] alongside
    /// `find_commands`, `describe_command`, `call_command`, and `batch`.
    fn core_tool_names(&self) -> Vec<&str> {
        Vec::new()
    }
    /// Optional pre-call policy / path-confinement guard evaluated before execution
    /// (including before forwarding across a live GUI bridge).
    fn pre_call_check(&self, _name: &str, _args: &Value) -> Result<(), String> {
        Ok(())
    }
    /// True if `name` must always run locally in the MCP process (e.g. SEP-1865
    /// dashboard or MCP-only tools not implemented by a live GUI window).
    fn is_local_only(&self, _name: &str) -> bool {
        false
    }
    /// Run a tool. `Ok` becomes JSON text; `Err` becomes `isError: true`.
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String>;
    /// Optional rich execution path (for SEP-1865 dashboards, image blocks, or custom
    /// `structuredContent`). Defaults to delegating to [`ToolHost::call`].
    fn call_rich(&mut self, name: &str, args: &Value, opts: &ServerOptions) -> ToolOutput {
        match self.call(name, args) {
            Ok(v) => ToolOutput::json_value(&v, opts.compact_json, opts.structured_content),
            Err(e) => ToolOutput::error_text(e),
        }
    }
    /// Static MCP resources (`uri`, `name`, `description`, `mimeType`).
    fn resources(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Dynamic MCP resource templates (`uriTemplate`, `name`, `description`, `mimeType`).
    fn resource_templates(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Read a resource by URI. Return `Err(msg)` for unknown URI (`-32002`).
    fn read_resource(&self, uri: &str) -> Result<Vec<Value>, String> {
        Err(format!("unknown resource: {uri}"))
    }
    /// True if `uri` is a valid subscribable resource on this host.
    fn resource_exists(&self, uri: &str) -> bool {
        self.resources()
            .iter()
            .any(|r| r["uri"].as_str() == Some(uri))
            || self.read_resource(uri).is_ok()
    }
    /// True if `uri` represents mutable state that should receive
    /// `notifications/resources/updated` when [`ToolHost::revision`] advances.
    fn is_dynamic_resource(&self, uri: &str) -> bool {
        !uri.starts_with("skill://") && !uri.starts_with("ui://")
    }
    /// Monotonic state revision for `resources/subscribe` change notifications.
    fn revision(&self) -> u64 {
        0
    }
    /// Mutable revision probe (allows live GUI bridges to query `document.revision`).
    fn revision_mut(&mut self) -> u64 {
        self.revision()
    }
    /// Workflow prompts (`name`, `description`, `arguments`).
    fn prompts(&self) -> Vec<Value> {
        Vec::new()
    }
    /// Resolve a prompt by name with validated string arguments.
    fn get_prompt(&mut self, name: &str, _args: &Value) -> Result<Value, String> {
        Err(format!("unknown prompt: {name}"))
    }
    /// Argument autocompletion for prompts and resource templates.
    fn complete(&mut self, _reference: CompletionRef<'_>, _arg: &str, _value: &str) -> Vec<String> {
        Vec::new()
    }
    /// Optional pre-batch checkpoint for transactional `batch` rollback / `dry_run`.
    fn checkpoint(&mut self) -> Result<Option<Value>, String> {
        Ok(None)
    }
    /// Restore a checkpoint returned by [`ToolHost::checkpoint`].
    fn restore_checkpoint(&mut self, _token: Value) -> Result<(), String> {
        Err("checkpoints are not supported by this server".into())
    }
}

/// Build a basic tool descriptor (legacy compatible).
pub fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties,
            "required": required,
        }
    })
}

/// Build an annotated tool descriptor (`title`, `inputSchema`, and MCP `annotations`).
pub fn tool_with_effect(
    name: &str,
    title: &str,
    description: &str,
    input_schema: Value,
    effect: ToolEffect,
) -> Value {
    let (read_only, destructive, open_world) = match effect {
        ToolEffect::ReadOnly => (true, false, false),
        ToolEffect::Edits => (false, false, false),
        ToolEffect::Replaces => (false, true, false),
        ToolEffect::Files => (false, true, true),
    };
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "title": title,
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": read_only,
            "openWorldHint": open_world
        }
    })
}

/// Stamp MCP `annotations` onto an existing tool descriptor JSON object.
pub fn annotate_tool(mut def: Value, effect: ToolEffect) -> Value {
    let (read_only, destructive, open_world) = match effect {
        ToolEffect::ReadOnly => (true, false, false),
        ToolEffect::Edits => (false, false, false),
        ToolEffect::Replaces => (false, true, false),
        ToolEffect::Files => (false, true, true),
    };
    let title = def["title"]
        .as_str()
        .or_else(|| def["name"].as_str())
        .unwrap_or("tool")
        .to_string();
    def["annotations"] = json!({
        "title": title,
        "readOnlyHint": read_only,
        "destructiveHint": destructive,
        "idempotentHint": read_only,
        "openWorldHint": open_world
    });
    def
}

/// Per-session MCP protocol state (allows multi-session transports like Streamable HTTP
/// to isolate negotiated protocol versions and resource subscriptions per client).
#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    pub initialized: bool,
    pub negotiated_version: String,
    pub subscriptions: HashSet<String>,
    pub last_revision: u64,
}

impl Default for SessionSnapshot {
    fn default() -> Self {
        Self {
            initialized: false,
            negotiated_version: PROTOCOL_VERSION.to_string(),
            subscriptions: HashSet::new(),
            last_revision: 0,
        }
    }
}

/// Stateful MCP server wrapping a [`ToolHost`] with subscriptions, revision
/// tracking, discovery/batch meta-tools, and out-of-band notifications.
pub struct Server<H: ToolHost> {
    host: H,
    options: ServerOptions,
    initialized: bool,
    negotiated_version: String,
    subscriptions: HashSet<String>,
    last_revision: u64,
    cancelled_ids: VecDeque<String>,
    outbox: Vec<Value>,
}

impl<H: ToolHost> Server<H> {
    pub fn new(mut host: H, options: ServerOptions) -> Self {
        let rev = host.revision_mut();
        Self {
            host,
            options,
            initialized: false,
            negotiated_version: PROTOCOL_VERSION.to_string(),
            subscriptions: HashSet::new(),
            last_revision: rev,
            cancelled_ids: VecDeque::new(),
            outbox: Vec::new(),
        }
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    pub fn options(&self) -> &ServerOptions {
        &self.options
    }

    pub fn negotiated_version(&self) -> &str {
        &self.negotiated_version
    }

    pub fn is_initialized(&self) -> bool {
        self.initialized
    }

    /// Swap the active per-client session state (used by Streamable HTTP to keep
    /// each `Mcp-Session-Id` isolated from other clients on the same warm host).
    pub fn swap_session(&mut self, next: &mut SessionSnapshot) {
        std::mem::swap(&mut self.initialized, &mut next.initialized);
        std::mem::swap(&mut self.negotiated_version, &mut next.negotiated_version);
        std::mem::swap(&mut self.subscriptions, &mut next.subscriptions);
        std::mem::swap(&mut self.last_revision, &mut next.last_revision);
    }

    /// Take all queued server-initiated notifications (`notifications/progress`,
    /// `notifications/resources/updated`, `notifications/resources/list_changed`).
    pub fn drain_notifications(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.outbox)
    }

    /// Observe whether the host's revision moved and queue resource notifications.
    pub fn check_revision_change(&mut self) {
        let now = self.host.revision_mut();
        if now != self.last_revision {
            self.last_revision = now;
            if self.initialized || !self.subscriptions.is_empty() {
                self.outbox.push(json!({
                    "jsonrpc": "2.0",
                    "method": "notifications/resources/list_changed"
                }));
            }
            if !self.subscriptions.is_empty() {
                let mut uris: Vec<String> = self.subscriptions.iter().cloned().collect();
                uris.sort();
                for uri in uris {
                    if self.host.is_dynamic_resource(&uri) {
                        self.outbox.push(json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/resources/updated",
                            "params": { "uri": uri }
                        }));
                    }
                }
            }
        }
    }

    /// Handle one JSON-RPC line. Returns the response JSON (or `None` for notifications).
    pub fn handle_line(&mut self, line: &str) -> Option<Value> {
        self.handle_line_streaming(line, None)
    }

    /// Handle one JSON-RPC line with an optional live notification sink (for incremental stdio progress).
    pub fn handle_line_streaming(
        &mut self,
        line: &str,
        on_progress: Option<&mut dyn FnMut(Value)>,
    ) -> Option<Value> {
        let trimmed = line.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.len() > MAX_LINE_BYTES {
            return Some(error_response(Value::Null, -32600, "request too large"));
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(_) => return Some(error_response(Value::Null, -32700, "parse error")),
        };
        self.handle_value_streaming(&req, on_progress)
    }

    /// Handle one parsed JSON-RPC message object.
    pub fn handle_value(&mut self, req: &Value) -> Option<Value> {
        self.handle_value_streaming(req, None)
    }

    /// Handle one parsed JSON-RPC message with an optional streaming progress sink.
    pub fn handle_value_streaming(
        &mut self,
        req: &Value,
        on_progress: Option<&mut dyn FnMut(Value)>,
    ) -> Option<Value> {
        if !req.is_object() {
            return Some(error_response(
                Value::Null,
                -32600,
                "request must be a JSON object",
            ));
        }
        if req.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(error_response(
                Value::Null,
                -32600,
                "`jsonrpc` must be \"2.0\"",
            ));
        }
        let Some(method) = req.get("method").and_then(Value::as_str) else {
            return Some(error_response(
                req.get("id").cloned().unwrap_or(Value::Null),
                -32600,
                "missing string `method`",
            ));
        };
        let params = req.get("params").cloned().unwrap_or(Value::Null);

        let id = match req.get("id") {
            None => {
                self.handle_notification(method, &params);
                return None;
            }
            // MCP forbids `id: null` on requests; never silently drop it as a notification.
            Some(Value::Null) => {
                return Some(error_response(
                    Value::Null,
                    -32600,
                    "`id` must be a string or integer, not null",
                ));
            }
            Some(v) => {
                if self.options.strict_request_ids && !(v.is_string() || v.is_i64() || v.is_u64()) {
                    return Some(error_response(
                        Value::Null,
                        -32600,
                        "`id` must be a string or integer",
                    ));
                }
                v.clone()
            }
        };

        let resp = match method {
            "initialize" => self.handle_initialize(id, &params),
            "ping" => ok_response(id, json!({})),
            "tools/list" => ok_response(id, json!({ "tools": self.listed_tools() })),
            "tools/call" => self.handle_tool_call(id, &params, on_progress),
            "resources/list" => ok_response(id, json!({ "resources": self.host.resources() })),
            "resources/templates/list" => ok_response(
                id,
                json!({ "resourceTemplates": self.host.resource_templates() }),
            ),
            "resources/read" => self.handle_resource_read(id, &params),
            "resources/subscribe" => self.handle_subscribe(id, &params, true),
            "resources/unsubscribe" => self.handle_subscribe(id, &params, false),
            "prompts/list" => ok_response(id, json!({ "prompts": self.host.prompts() })),
            "prompts/get" => self.handle_prompt_get(id, &params),
            "completion/complete" => self.handle_complete(id, &params),
            other => error_response(id, -32601, &format!("method not found: {other}")),
        };
        self.check_revision_change();
        Some(resp)
    }

    fn handle_notification(&mut self, method: &str, params: &Value) {
        match method {
            "notifications/initialized" => self.initialized = true,
            "notifications/cancelled" => {
                if let Some(req_id) = params.get("requestId") {
                    if self.cancelled_ids.len() >= MAX_CANCELLED_IDS {
                        self.cancelled_ids.pop_front();
                    }
                    self.cancelled_ids.push_back(req_id.to_string());
                }
            }
            _ => {}
        }
    }

    fn handle_initialize(&mut self, id: Value, params: &Value) -> Value {
        let mut caps = json!({ "tools": { "listChanged": false } });
        let has_res =
            !self.host.resources().is_empty() || !self.host.resource_templates().is_empty();
        if has_res {
            caps["resources"] = json!({ "subscribe": true, "listChanged": true });
        }
        let has_prompts = !self.host.prompts().is_empty();
        if has_prompts {
            caps["prompts"] = json!({ "listChanged": false });
        }
        if has_prompts || !self.host.resource_templates().is_empty() {
            caps["completions"] = json!({});
        }
        let version = params
            .get("protocolVersion")
            .and_then(Value::as_str)
            .filter(|v| SUPPORTED_PROTOCOL_VERSIONS.contains(v))
            .unwrap_or(PROTOCOL_VERSION);
        self.negotiated_version = version.to_string();

        let mut server_info = json!({
            "name": self.host.server_name(),
            "version": self.host.server_version()
        });
        if let Some(title) = self.host.server_title() {
            server_info["title"] = json!(title);
        }
        let mut result = json!({
            "protocolVersion": version,
            "capabilities": caps,
            "serverInfo": server_info
        });
        if let Some(instr) = self.host.instructions() {
            result["instructions"] = json!(instr);
        }
        ok_response(id, result)
    }

    fn listed_tools(&self) -> Vec<Value> {
        let all = self.host.tools();
        match self.options.tool_mode {
            ToolMode::All => {
                if !self.options.expose_meta_tools {
                    return all;
                }
                let mut out = all;
                for m in discovery::meta_tools() {
                    if !out.iter().any(|t| t["name"] == m["name"]) {
                        out.push(m);
                    }
                }
                out
            }
            ToolMode::Core => {
                let mut out = discovery::meta_tools();
                let keep = self.host.core_tool_names();
                for t in all {
                    if let Some(n) = t["name"].as_str() {
                        if keep.contains(&n) && !out.iter().any(|x| x["name"] == n) {
                            out.push(t);
                        }
                    }
                }
                out
            }
        }
    }

    fn validate_meta_args(&self, meta_name: &str, raw_args: &Value) -> Result<Value, String> {
        let metas = discovery::meta_tools();
        let Some(def) = metas.iter().find(|t| t["name"].as_str() == Some(meta_name)) else {
            return Ok(raw_args.clone());
        };
        let coerced = schema::coerce_quoted_booleans(&def["inputSchema"], raw_args)?;
        let issues = schema::validate_tool_args(def, &coerced);
        if !issues.is_empty() {
            return Err(issues.join("; "));
        }
        Ok(coerced)
    }

    fn handle_tool_call(
        &mut self,
        id: Value,
        params: &Value,
        on_progress: Option<&mut dyn FnMut(Value)>,
    ) -> Value {
        let Some(raw_name) = params.get("name").and_then(Value::as_str) else {
            return error_response(id, -32602, "tools/call needs params.name");
        };
        let name = normalize_tool_name(raw_name);
        let raw_args = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v) => v.clone(),
        };
        if !raw_args.is_object() {
            return error_response(id, -32602, "arguments must be an object");
        }
        let progress_token = params
            .get("_meta")
            .and_then(|m| m.get("progressToken"))
            .cloned();

        let all_tools = self.host.tools();
        if discovery::is_meta_tool(&name) {
            let meta_args = match self.validate_meta_args(&name, &raw_args) {
                Ok(v) => v,
                Err(e) => return ok_response(id, ToolOutput::error_text(e).into_mcp_result()),
            };
            match name.as_str() {
                discovery::TOOL_FIND_COMMANDS => {
                    return match discovery::run_find(&all_tools, &meta_args) {
                        Ok(v) => ok_response(
                            id,
                            ToolOutput::json_value(
                                &v,
                                self.options.compact_json,
                                self.options.structured_content,
                            )
                            .into_mcp_result(),
                        ),
                        Err(e) => ok_response(id, ToolOutput::error_text(e).into_mcp_result()),
                    };
                }
                discovery::TOOL_DESCRIBE_COMMAND => {
                    return match discovery::run_describe(&all_tools, &meta_args) {
                        Ok(v) => ok_response(
                            id,
                            ToolOutput::json_value(
                                &v,
                                self.options.compact_json,
                                self.options.structured_content,
                            )
                            .into_mcp_result(),
                        ),
                        Err(e) => ok_response(id, ToolOutput::error_text(e).into_mcp_result()),
                    };
                }
                discovery::TOOL_CALL_COMMAND => {
                    let Some(target_raw) = meta_args.get("id").and_then(Value::as_str) else {
                        return ok_response(
                            id,
                            ToolOutput::error_text("call_command requires string `id`")
                                .into_mcp_result(),
                        );
                    };
                    let Some(def) = find_tool_def(&all_tools, target_raw) else {
                        return ok_response(
                            id,
                            ToolOutput::error_text(format!("unknown command `{target_raw}`"))
                                .into_mcp_result(),
                        );
                    };
                    let canonical = def["name"].as_str().unwrap_or(target_raw).to_string();
                    let target_params = match meta_args.get("params") {
                        None | Some(Value::Null) => json!({}),
                        Some(v) => v.clone(),
                    };
                    return self.dispatch_host_tool(
                        id,
                        &all_tools,
                        &canonical,
                        &target_params,
                        ParamCheck::Strict,
                    );
                }
                discovery::TOOL_BATCH => {
                    let (val, is_err, progress) = batch::run_batch(
                        &mut self.host,
                        &all_tools,
                        &meta_args,
                        progress_token.as_ref(),
                        on_progress,
                    );
                    self.outbox.extend(progress);
                    let mut out = ToolOutput::json_value(
                        &val,
                        self.options.compact_json,
                        self.options.structured_content,
                    );
                    out.is_error = is_err;
                    return ok_response(id, out.into_mcp_result());
                }
                _ => {}
            }
        }

        self.dispatch_host_tool(
            id,
            &all_tools,
            raw_name,
            &raw_args,
            self.options.param_check,
        )
    }

    fn dispatch_host_tool(
        &mut self,
        id: Value,
        all_tools: &[Value],
        raw_name: &str,
        raw_args: &Value,
        check_mode: ParamCheck,
    ) -> Value {
        let Some(def) = find_tool_def(all_tools, raw_name) else {
            return error_response(id, -32602, &format!("unknown tool {raw_name}"));
        };
        let canonical = def["name"].as_str().unwrap_or(raw_name);
        let coerced = match schema::coerce_quoted_booleans(&def["inputSchema"], raw_args) {
            Ok(v) => v,
            Err(e) => return ok_response(id, ToolOutput::error_text(e).into_mcp_result()),
        };
        let mut warnings = Vec::new();
        match check_mode {
            ParamCheck::Off => {}
            ParamCheck::Strict => {
                let issues = schema::validate_tool_args(def, &coerced);
                if !issues.is_empty() {
                    return ok_response(
                        id,
                        ToolOutput::error_text(issues.join("; ")).into_mcp_result(),
                    );
                }
            }
            ParamCheck::Warn => {
                warnings = schema::validate_tool_args(def, &coerced);
            }
        }
        if let Err(e) = self.host.pre_call_check(canonical, &coerced) {
            return ok_response(id, ToolOutput::error_text(e).into_mcp_result());
        }
        let mut output = self.host.call_rich(canonical, &coerced, &self.options);
        if !warnings.is_empty() {
            output.content.push(json!({
                "type": "text",
                "text": json!({ "param_warnings": warnings }).to_string()
            }));
        }
        ok_response(id, output.into_mcp_result())
    }

    fn handle_resource_read(&self, id: Value, params: &Value) -> Value {
        let Some(uri) = params.get("uri").and_then(Value::as_str) else {
            return error_response(id, -32602, "resources/read needs params.uri");
        };
        match self.host.read_resource(uri) {
            Ok(contents) => ok_response(id, json!({ "contents": contents })),
            Err(msg) => error_response(id, -32002, &msg),
        }
    }

    fn handle_subscribe(&mut self, id: Value, params: &Value, subscribe: bool) -> Value {
        let Some(uri) = params
            .get("uri")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return error_response(
                id,
                -32602,
                "subscription requires non-empty string params.uri",
            );
        };
        if subscribe {
            if !self.host.resource_exists(uri) {
                return error_response(id, -32002, &format!("resource not found: {uri}"));
            }
            if !self.subscriptions.contains(uri) && self.subscriptions.len() >= MAX_SUBSCRIPTIONS {
                return error_response(
                    id,
                    -32602,
                    &format!("subscription limit ({MAX_SUBSCRIPTIONS}) reached"),
                );
            }
            self.subscriptions.insert(uri.to_string());
        } else {
            // Unsubscribe always removes even if a dynamic resource disappeared.
            self.subscriptions.remove(uri);
        }
        ok_response(id, json!({}))
    }

    fn handle_prompt_get(&mut self, id: Value, params: &Value) -> Value {
        let Some(name) = params.get("name").and_then(Value::as_str) else {
            return error_response(id, -32602, "prompts/get needs params.name");
        };
        let args = match params.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(v) => v.clone(),
        };
        let prompts = self.host.prompts();
        if let Err(e) = schema::validate_prompt_args(&prompts, name, &args) {
            return error_response(id, -32602, &e);
        }
        match self.host.get_prompt(name, &args) {
            Ok(res) => ok_response(id, res),
            Err(e) => error_response(id, -32603, &e),
        }
    }

    fn handle_complete(&mut self, id: Value, params: &Value) -> Value {
        let r = params.get("ref").unwrap_or(&Value::Null);
        let reference = match (
            r.get("type").and_then(Value::as_str),
            r.get("name").and_then(Value::as_str),
            r.get("uri").and_then(Value::as_str),
        ) {
            (Some("ref/prompt"), Some(name), _) => {
                if !self
                    .host
                    .prompts()
                    .iter()
                    .any(|p| p["name"].as_str() == Some(name))
                {
                    return error_response(id, -32602, &format!("unknown prompt `{name}`"));
                }
                CompletionRef::Prompt(name)
            }
            (Some("ref/resource"), _, Some(uri)) => CompletionRef::Resource(uri),
            _ => {
                return error_response(
                    id,
                    -32602,
                    "`ref` must be {type: \"ref/prompt\", name} or {type: \"ref/resource\", uri}",
                );
            }
        };
        let arg = params.get("argument");
        let (Some(arg_name), Some(val)) = (
            arg.and_then(|a| a.get("name")).and_then(Value::as_str),
            arg.and_then(|a| a.get("value")).and_then(Value::as_str),
        ) else {
            return error_response(id, -32602, "`argument` must have string `name` and `value`");
        };
        let mut values = self.host.complete(reference, arg_name, val);
        let total = values.len();
        values.truncate(MAX_COMPLETIONS);
        ok_response(
            id,
            json!({
                "completion": {
                    "values": values,
                    "total": total,
                    "hasMore": total > MAX_COMPLETIONS
                }
            }),
        )
    }

    /// Serve newline-delimited JSON-RPC in bounded memory until `reader` closes.
    /// Streams `notifications/progress` incrementally during `batch` execution.
    pub fn serve_io<R: BufRead, W: Write>(
        &mut self,
        mut reader: R,
        mut writer: W,
    ) -> std::io::Result<()> {
        eprintln!(
            "[{}] MCP {PROTOCOL_VERSION} stdio ready",
            self.host.server_name()
        );
        while let Some(incoming) = read_bounded_line(&mut reader, MAX_LINE_BYTES)? {
            let mut stream_err: Option<std::io::Error> = None;
            let reply = match incoming {
                BoundedLine::Line(line) => {
                    let mut sink = |notif: Value| {
                        if stream_err.is_none() {
                            if let Err(e) = write_json_line(&mut writer, &notif) {
                                stream_err = Some(e);
                            }
                        }
                    };
                    self.handle_line_streaming(&line, Some(&mut sink))
                }
                BoundedLine::Refused(err_val) => Some(err_val),
            };
            if let Some(e) = stream_err {
                return Err(e);
            }
            let notifs = self.drain_notifications();
            for n in notifs {
                write_json_line(&mut writer, &n)?;
            }
            if let Some(resp) = reply {
                write_json_line(&mut writer, &resp)?;
            }
        }
        Ok(())
    }

    /// Serve on the process's real stdin/stdout.
    pub fn serve_stdio(&mut self) -> std::io::Result<()> {
        let stdin = std::io::stdin();
        let stdout = std::io::stdout();
        self.serve_io(stdin.lock(), stdout.lock())
    }
}

enum BoundedLine {
    Line(String),
    Refused(Value),
}

fn read_bounded_line(
    input: &mut impl BufRead,
    max_line: usize,
) -> std::io::Result<Option<BoundedLine>> {
    let mut buf = Vec::new();
    let mut oversized = false;
    let mut received = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            break;
        }
        let count = chunk
            .iter()
            .position(|&b| b == b'\n')
            .map_or(chunk.len(), |i| i + 1);
        let has_nl = chunk.get(count.saturating_sub(1)) == Some(&b'\n');
        let content_len = count.saturating_sub(usize::from(has_nl));
        if !oversized {
            if buf.len().saturating_add(content_len) > max_line {
                oversized = true;
                buf.clear();
            } else if let Some(slice) = chunk.get(..content_len) {
                buf.extend_from_slice(slice);
            }
        }
        input.consume(count);
        received = true;
        if has_nl {
            break;
        }
    }
    if !received {
        return Ok(None);
    }
    if oversized {
        return Ok(Some(BoundedLine::Refused(error_response(
            Value::Null,
            -32600,
            "request too large",
        ))));
    }
    match String::from_utf8(buf) {
        Ok(s) => Ok(Some(BoundedLine::Line(s))),
        Err(_) => Ok(Some(BoundedLine::Refused(error_response(
            Value::Null,
            -32700,
            "parse error: input is not UTF-8",
        )))),
    }
}

fn write_json_line<W: Write>(writer: &mut W, value: &Value) -> std::io::Result<()> {
    let s = serde_json::to_string(value).unwrap_or_else(|e| {
        format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":null,\"error\":{{\"code\":-32603,\"message\":\"{e}\"}}}}"
        )
    });
    writer.write_all(s.as_bytes())?;
    writer.write_all(b"\n")?;
    writer.flush()
}

/// Standard RFC 4648 base64 encoder (zero extra dependencies).
pub fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk.first().copied().unwrap_or(0);
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        for (i, shift) in [18u32, 12, 6, 0].into_iter().enumerate() {
            if i <= chunk.len() {
                let idx = ((n >> shift) & 63) as usize;
                if let Some(&ch) = TABLE.get(idx) {
                    out.push(char::from(ch));
                }
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Markdown reference of a tool catalog for `docs/TOOLS.md`.
pub fn tools_markdown(app: &str, tools: &[Value]) -> String {
    let cell = |s: &str| s.replace('|', "\\|").replace('\n', " ");
    let mut out = format!(
        "# {app} MCP tools\n\nGenerated by `{app} tools --markdown`. Do not edit by hand: a test fails when this file\nis out of date. Every tool is also a CLI verb (`{app} --help`). Dotted names (`app.verb`) are accepted.\n\n| Tool | What it does | Required | Optional |\n|---|---|---|---|\n"
    );
    for t in tools {
        let name = t["name"].as_str().unwrap_or("?");
        let props = t["inputSchema"]["properties"].as_object();
        let required: Vec<&str> = t["inputSchema"]["required"]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let optional: Vec<&str> = props
            .map(|p| {
                p.keys()
                    .map(String::as_str)
                    .filter(|k| !required.contains(k))
                    .collect()
            })
            .unwrap_or_default();
        let list = |v: &[&str]| {
            if v.is_empty() {
                "-".to_string()
            } else {
                v.iter()
                    .map(|k| format!("`{k}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        };
        out.push_str(&format!(
            "| `{name}` | {} | {} | {} |\n",
            cell(t["description"].as_str().unwrap_or("")),
            list(&required),
            list(&optional)
        ));
    }
    out
}

/// True when a committed docs file equals freshly generated text (line endings ignored).
pub fn docs_in_sync(committed: &str, generated: &str) -> bool {
    committed.replace("\r\n", "\n").trim_end() == generated.replace("\r\n", "\n").trim_end()
}

/// `buch.entry_book` -> `buch_entry_book`.
pub fn normalize_tool_name(name: &str) -> String {
    name.replace('.', "_")
}

/// Locate a tool descriptor by exact name first, then by normalized alias
/// (`.` -> `_`) so both underscore-canonical back-office crafts and
/// dot-canonical crafts (e.g. `giscraft` `layer.list`) dispatch cleanly.
pub(crate) fn find_tool_def<'a>(all_tools: &'a [Value], raw_name: &str) -> Option<&'a Value> {
    let trimmed = raw_name.trim();
    if let Some(exact) = all_tools
        .iter()
        .find(|t| t["name"].as_str() == Some(trimmed))
    {
        return Some(exact);
    }
    let norm = normalize_tool_name(trimmed);
    all_tools.iter().find(|t| {
        t["name"]
            .as_str()
            .is_some_and(|n| n == norm || normalize_tool_name(n) == norm)
    })
}

fn error_response(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn ok_response(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

struct RefHost<'a, H>(&'a mut H);
impl<H: ToolHost> ToolHost for RefHost<'_, H> {
    fn server_name(&self) -> &str {
        self.0.server_name()
    }
    fn server_version(&self) -> &str {
        self.0.server_version()
    }
    fn server_title(&self) -> Option<&str> {
        self.0.server_title()
    }
    fn instructions(&self) -> Option<String> {
        self.0.instructions()
    }
    fn tools(&self) -> Vec<Value> {
        self.0.tools()
    }
    fn core_tool_names(&self) -> Vec<&str> {
        self.0.core_tool_names()
    }
    fn pre_call_check(&self, name: &str, args: &Value) -> Result<(), String> {
        self.0.pre_call_check(name, args)
    }
    fn is_local_only(&self, name: &str) -> bool {
        self.0.is_local_only(name)
    }
    fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.0.call(name, args)
    }
    fn call_rich(&mut self, name: &str, args: &Value, opts: &ServerOptions) -> ToolOutput {
        self.0.call_rich(name, args, opts)
    }
    fn resources(&self) -> Vec<Value> {
        self.0.resources()
    }
    fn resource_templates(&self) -> Vec<Value> {
        self.0.resource_templates()
    }
    fn read_resource(&self, uri: &str) -> Result<Vec<Value>, String> {
        self.0.read_resource(uri)
    }
    fn resource_exists(&self, uri: &str) -> bool {
        self.0.resource_exists(uri)
    }
    fn is_dynamic_resource(&self, uri: &str) -> bool {
        self.0.is_dynamic_resource(uri)
    }
    fn revision(&self) -> u64 {
        self.0.revision()
    }
    fn revision_mut(&mut self) -> u64 {
        self.0.revision_mut()
    }
    fn prompts(&self) -> Vec<Value> {
        self.0.prompts()
    }
    fn get_prompt(&mut self, name: &str, args: &Value) -> Result<Value, String> {
        self.0.get_prompt(name, args)
    }
    fn complete(&mut self, r: CompletionRef<'_>, a: &str, v: &str) -> Vec<String> {
        self.0.complete(r, a, v)
    }
    fn checkpoint(&mut self) -> Result<Option<Value>, String> {
        self.0.checkpoint()
    }
    fn restore_checkpoint(&mut self, token: Value) -> Result<(), String> {
        self.0.restore_checkpoint(token)
    }
}

/// Legacy stateless helper: handle one request line against `host`.
pub fn handle_line<H: ToolHost>(host: &mut H, line: &str) -> Option<Value> {
    let mut srv = Server::new(RefHost(host), ServerOptions::default());
    srv.handle_line(line)
}

/// Legacy helper: serve `host` on `reader`/`writer` with default options.
pub fn run_stdio<H: ToolHost, R: BufRead, W: Write>(
    host: &mut H,
    reader: R,
    writer: W,
) -> std::io::Result<()> {
    let mut srv = Server::new(RefHost(host), ServerOptions::default());
    srv.serve_io(reader, writer)
}

/// Convenience: serve on the process's real stdin/stdout with default options.
pub fn serve_stdio<H: ToolHost>(host: &mut H) -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    run_stdio(host, stdin.lock(), stdout.lock())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct MockHost {
        count: i64,
        rev: u64,
        allow_cp: bool,
    }

    impl ToolHost for MockHost {
        fn server_name(&self) -> &str {
            "mock-craft"
        }
        fn server_version(&self) -> &str {
            "0.1.0"
        }
        fn instructions(&self) -> Option<String> {
            Some("Use find_commands first.".into())
        }
        fn tools(&self) -> Vec<Value> {
            vec![
                tool_with_effect(
                    "mock_get",
                    "Get count",
                    "Read the current counter",
                    schema::strict_object(json!({ "verbose": { "type": "boolean" } }), &[]),
                    ToolEffect::ReadOnly,
                ),
                tool_with_effect(
                    "mock_add",
                    "Add delta",
                    "Add integer delta to counter",
                    schema::strict_object(json!({ "delta": { "type": "integer" } }), &["delta"]),
                    ToolEffect::Edits,
                ),
                tool_with_effect(
                    "mock_fail",
                    "Always fail",
                    "Returns an error",
                    schema::strict_object(json!({}), &[]),
                    ToolEffect::Edits,
                ),
            ]
        }
        fn core_tool_names(&self) -> Vec<&str> {
            vec!["mock_get"]
        }
        fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
            match name {
                "mock_get" => Ok(json!({ "count": self.count, "verbose": args["verbose"] })),
                "mock_add" => {
                    let d = args["delta"].as_i64().ok_or("delta must be int")?;
                    self.count += d;
                    self.rev += 1;
                    Ok(json!({ "count": self.count }))
                }
                _ => Err("boom".into()),
            }
        }
        fn resources(&self) -> Vec<Value> {
            vec![json!({ "uri": "mock://state", "name": "State", "mimeType": "application/json" })]
        }
        fn resource_templates(&self) -> Vec<Value> {
            vec![
                json!({ "uriTemplate": "mock://item/{id}", "name": "Item", "mimeType": "application/json" }),
            ]
        }
        fn read_resource(&self, uri: &str) -> Result<Vec<Value>, String> {
            if uri == "mock://state" {
                Ok(vec![
                    json!({ "uri": uri, "mimeType": "application/json", "text": json!({"count": self.count}).to_string() }),
                ])
            } else {
                Err(format!("unknown resource: {uri}"))
            }
        }
        fn revision(&self) -> u64 {
            self.rev
        }
        fn prompts(&self) -> Vec<Value> {
            vec![json!({
                "name": "inspect",
                "description": "Inspect a target",
                "arguments": [{ "name": "target", "required": true }]
            })]
        }
        fn get_prompt(&mut self, name: &str, args: &Value) -> Result<Value, String> {
            Ok(json!({
                "description": name,
                "messages": [{ "role": "user", "content": { "type": "text", "text": format!("Inspect {}", args["target"].as_str().unwrap_or("")) } }]
            }))
        }
        fn complete(&mut self, _r: CompletionRef<'_>, _arg: &str, value: &str) -> Vec<String> {
            ["alpha", "beta", "alphabet"]
                .into_iter()
                .filter(|s| s.starts_with(value))
                .map(str::to_string)
                .collect()
        }
        fn checkpoint(&mut self) -> Result<Option<Value>, String> {
            if !self.allow_cp {
                return Ok(None);
            }
            Ok(Some(json!({ "count": self.count, "rev": self.rev })))
        }
        fn restore_checkpoint(&mut self, token: Value) -> Result<(), String> {
            self.count = token["count"].as_i64().unwrap_or(0);
            self.rev = token["rev"].as_u64().unwrap_or(0);
            Ok(())
        }
    }

    #[test]
    fn schema_validation_typo_quoted_bools_and_null_args() {
        let mut srv = Server::new(
            MockHost::default(),
            ServerOptions {
                param_check: ParamCheck::Strict,
                ..ServerOptions::default()
            },
        );
        // Quoted boolean works
        let ok = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"mock_get","arguments":{"verbose":"true"}}}"#)
            .unwrap();
        assert_eq!(ok["result"]["isError"], false);
        assert!(ok["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("\"verbose\": true"));

        // Explicit arguments: null normalizes to {}
        let null_args = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"mock_get","arguments":null}}"#)
            .unwrap();
        assert_eq!(null_args["result"]["isError"], false);

        // Explicit id: null returns -32600 instead of silently dropping
        let null_id = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#)
            .unwrap();
        assert_eq!(null_id["error"]["code"], -32600);

        // Typo suggests closest key
        let typo = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"mock_add","arguments":{"delat":5}}}"#)
            .unwrap();
        assert_eq!(typo["result"]["isError"], true);
        assert!(typo["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("did you mean `delta`"));
    }

    #[test]
    fn batch_quoted_dry_run_and_honest_rollback_flag() {
        // Without checkpoint support: dry_run: "true" MUST coerce to true and refuse mutating steps!
        let mut srv = Server::new(MockHost::default(), ServerOptions::default());
        let dry_quoted = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"batch","arguments":{"commands":[{"command":"mock_add","params":{"delta":10}}],"dry_run":"true"}}}"#)
            .unwrap();
        assert_eq!(dry_quoted["result"]["isError"], true);
        assert_eq!(srv.host().count, 0, "quoted dry_run must NOT mutate live");

        // Failing mutating step without checkpoint must report rolled_back: false (never true!)
        let fail_no_cp = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"batch","arguments":{"commands":[{"command":"mock_fail"}]}}}"#)
            .unwrap();
        let body: Value =
            serde_json::from_str(fail_no_cp["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["rolled_back"], false);

        // With checkpoint support: dry_run and failure both roll back cleanly
        let mut srv2 = Server::new(
            MockHost {
                allow_cp: true,
                ..MockHost::default()
            },
            ServerOptions::default(),
        );
        let dry = srv2
            .handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"batch","arguments":{"commands":[{"command":"mock_add","params":{"delta":10}},{"command":"mock_get"}],"dry_run":"true","timings":true},"_meta":{"progressToken":"p1"}}}"#)
            .unwrap();
        assert_eq!(dry["result"]["isError"], false);
        assert_eq!(srv2.host().count, 0);
        assert!(srv2
            .drain_notifications()
            .iter()
            .any(|n| n["method"] == "notifications/progress"));
    }

    #[test]
    fn call_command_unknown_tool_is_tool_error_and_unsubscribe_works_on_gone_uri() {
        let mut srv = Server::new(MockHost::default(), ServerOptions::default());
        let missing = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"call_command","arguments":{"id":"no_such_tool"}}}"#)
            .unwrap();
        assert_eq!(missing["result"]["isError"], true);

        // Unsubscribe never fails with -32002 even for an unknown/gone URI
        let unsub = srv
            .handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"resources/unsubscribe","params":{"uri":"mock://deleted"}}"#)
            .unwrap();
        assert!(unsub.get("error").is_none());
    }

    #[test]
    fn subscriptions_prompts_and_completions() {
        let mut srv = Server::new(MockHost::default(), ServerOptions::default());
        let init = srv.handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}"#).unwrap();
        assert_eq!(
            init["result"]["capabilities"]["resources"]["subscribe"],
            true
        );
        assert!(init["result"]["capabilities"]["completions"].is_object());
        assert_eq!(init["result"]["instructions"], "Use find_commands first.");

        let sub = srv.handle_line(r#"{"jsonrpc":"2.0","id":2,"method":"resources/subscribe","params":{"uri":"mock://state"}}"#).unwrap();
        assert!(sub.get("error").is_none());

        let _ = srv.handle_line(r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"mock_add","arguments":{"delta":2}}}"#).unwrap();
        let notifs = srv.drain_notifications();
        assert!(notifs
            .iter()
            .any(|n| n["method"] == "notifications/resources/updated"
                && n["params"]["uri"] == "mock://state"));

        let comp = srv.handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"completion/complete","params":{"ref":{"type":"ref/prompt","name":"inspect"},"argument":{"name":"target","value":"al"}}}"#).unwrap();
        assert_eq!(
            comp["result"]["completion"]["values"],
            json!(["alpha", "alphabet"])
        );
    }

    #[test]
    fn legacy_helpers_remain_compatible() {
        let mut host = MockHost::default();
        let init = handle_line(
            &mut host,
            "\u{feff}{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}",
        )
        .unwrap();
        assert_eq!(init["result"]["protocolVersion"], PROTOCOL_VERSION);
        assert!(handle_line(
            &mut host,
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":1}}"#
        )
        .is_none());
    }

    #[test]
    fn dot_canonical_tool_names_dispatch_describe_call_and_batch() {
        struct DotHost;
        impl ToolHost for DotHost {
            fn server_name(&self) -> &str {
                "dot-test"
            }
            fn server_version(&self) -> &str {
                "0.1.0"
            }
            fn tools(&self) -> Vec<Value> {
                vec![tool_with_effect(
                    "layer.list",
                    "List Layers",
                    "List map layers",
                    json!({ "type": "object", "properties": { "all": { "type": "boolean" } } }),
                    ToolEffect::ReadOnly,
                )]
            }
            fn call(&mut self, name: &str, args: &Value) -> Result<Value, String> {
                if name == "layer.list" {
                    Ok(json!({ "called": name, "all": args["all"] }))
                } else {
                    Err(format!("unexpected name {name}"))
                }
            }
        }

        let mut srv = Server::new(DotHost, ServerOptions::default());
        // Direct dot call
        let direct = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"layer.list","arguments":{"all":true}}}"#,
            )
            .unwrap();
        assert_eq!(direct["result"]["isError"], false);
        assert!(direct["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("layer.list"));

        // Underscore alias resolves to canonical `layer.list`
        let alias = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"layer_list","arguments":{}}}"#,
            )
            .unwrap();
        assert_eq!(alias["result"]["isError"], false);
        assert!(alias["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("layer.list"));

        // describe_command, call_command, and batch all work with dot-canonical tools
        let desc = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"describe_command","arguments":{"id":"layer.list"}}}"#,
            )
            .unwrap();
        assert_eq!(desc["result"]["isError"], false);
        assert!(desc["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("layer.list"));

        let cc = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"call_command","arguments":{"id":"layer.list","params":{"all":false}}}}"#,
            )
            .unwrap();
        assert_eq!(cc["result"]["isError"], false);

        let batch = srv
            .handle_line(
                r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"batch","arguments":{"commands":[{"command":"layer.list","params":{"all":true}}],"dry_run":true}}}"#,
            )
            .unwrap();
        assert_eq!(batch["result"]["isError"], false);
    }
}
