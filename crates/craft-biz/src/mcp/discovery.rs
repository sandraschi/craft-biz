//! Token-budgeted command discovery (`find_commands`, `describe_command`,
//! `call_command`) for `--compact` / core tool mode.

use crate::mcp::schema::{compact_signature, strict_object};
use crate::mcp::{tool_with_effect, ToolEffect};
use serde_json::{json, Value};

pub const TOOL_FIND_COMMANDS: &str = "find_commands";
pub const TOOL_DESCRIBE_COMMAND: &str = "describe_command";
pub const TOOL_CALL_COMMAND: &str = "call_command";
pub const TOOL_BATCH: &str = "batch";

const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 25;
const DOC_PREVIEW_CHARS: usize = 400;

/// Built-in discovery & batch meta-tool descriptors.
pub fn meta_tools() -> Vec<Value> {
    vec![
        tool_with_effect(
            TOOL_FIND_COMMANDS,
            "Find commands",
            "Search the full command catalog by keywords and return ranked matches with compact typed parameter signatures.",
            strict_object(
                json!({
                    "query": { "type": "string", "description": "Search words matching tool names, descriptions, or argument names." },
                    "limit": { "type": "integer", "description": "Maximum matches to return (default 5, max 25)." },
                    "detail": { "type": "boolean", "description": "Return full parameter descriptions instead of 400-char previews." }
                }),
                &["query"],
            ),
            ToolEffect::ReadOnly,
        ),
        tool_with_effect(
            TOOL_DESCRIBE_COMMAND,
            "Describe command",
            "Return one command's documentation, compact typed input signature, annotations, and optional full JSON Schema.",
            strict_object(
                json!({
                    "id": { "type": "string", "description": "Tool name (underscore or dotted form)." },
                    "schemas": { "type": "boolean", "description": "Include the full inputSchema JSON object (default false)." }
                }),
                &["id"],
            ),
            ToolEffect::ReadOnly,
        ),
        tool_with_effect(
            TOOL_CALL_COMMAND,
            "Call command",
            "Validate arguments strictly against a command's schema and execute it (reaches all commands, including those hidden in compact mode).",
            strict_object(
                json!({
                    "id": { "type": "string", "description": "Tool name (underscore or dotted form)." },
                    "params": { "type": "object", "description": "Command arguments object." }
                }),
                &["id"],
            ),
            ToolEffect::Files,
        ),
        tool_with_effect(
            TOOL_BATCH,
            "Run command batch",
            "Run multiple commands in sequence with preflight validation, optional dry_run simulation, checkpoint rollback on failure when supported, and per-step timings.",
            strict_object(
                json!({
                    "commands": {
                        "type": "array",
                        "description": "Ordered list of {command, params?} steps.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "command": { "type": "string" },
                                "params": { "type": "object" }
                            },
                            "required": ["command"]
                        }
                    },
                    "dry_run": { "type": "boolean", "description": "Validate and simulate without persisting changes (default false)." },
                    "rollback": { "type": "boolean", "description": "Restore pre-batch checkpoint on failure when the app supports checkpoints (default true)." },
                    "stop_on_error": { "type": "boolean", "description": "Stop at the first failing step (default true)." },
                    "timings": { "type": "boolean", "description": "Include per-step duration in milliseconds (default false)." }
                }),
                &["commands"],
            ),
            ToolEffect::Files,
        ),
    ]
}

/// True if `name` is one of the built-in discovery/batch meta-tools.
pub fn is_meta_tool(name: &str) -> bool {
    matches!(
        name,
        TOOL_FIND_COMMANDS | TOOL_DESCRIBE_COMMAND | TOOL_CALL_COMMAND | TOOL_BATCH
    )
}

/// Execute `find_commands` against the complete catalog `all_tools`.
pub fn run_find(all_tools: &[Value], args: &Value) -> Result<Value, String> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| "find_commands requires string `query`".to_string())?;
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).clamp(1, MAX_LIMIT))
        .unwrap_or(DEFAULT_LIMIT);
    let detail = args.get("detail").and_then(Value::as_bool).unwrap_or(false);

    let tokens: Vec<String> = query
        .split(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_ascii_lowercase())
        .collect();

    let mut scored: Vec<(usize, &Value)> = Vec::new();
    for tool in all_tools {
        let name = tool["name"].as_str().unwrap_or("");
        let desc = tool["description"].as_str().unwrap_or("");
        let title = tool["title"].as_str().unwrap_or("");
        let prop_text = param_docs(tool);

        let score = if tokens.is_empty() {
            1
        } else {
            let name_l = name.to_ascii_lowercase();
            let title_l = title.to_ascii_lowercase();
            let desc_l = desc.to_ascii_lowercase();
            let prop_l = prop_text.to_ascii_lowercase();
            let mut s = 0usize;
            for tok in &tokens {
                if name_l == *tok {
                    s += 40;
                } else if name_l.contains(tok.as_str()) {
                    s += 15;
                }
                if title_l.contains(tok.as_str()) {
                    s += 8;
                }
                if desc_l.contains(tok.as_str()) {
                    s += 5;
                }
                if prop_l.contains(tok.as_str()) {
                    s += 3;
                }
            }
            s
        };
        if score > 0 {
            scored.push((score, tool));
        }
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1["name"].as_str().cmp(&b.1["name"].as_str()))
    });

    let total = scored.len();
    let matches: Vec<Value> = scored
        .into_iter()
        .take(limit)
        .map(|(_, t)| {
            let doc_full = format_doc(t);
            let doc = if detail || doc_full.chars().count() <= DOC_PREVIEW_CHARS {
                doc_full
            } else {
                let mut truncated: String = doc_full.chars().take(DOC_PREVIEW_CHARS).collect();
                truncated.push_str("...");
                truncated
            };
            json!({
                "id": t["name"],
                "description": t["description"],
                "input": compact_signature(&t["inputSchema"]),
                "read_only": t["annotations"]["readOnlyHint"].as_bool().unwrap_or(false),
                "doc": doc
            })
        })
        .collect();

    Ok(json!({
        "query": query,
        "total": total,
        "returned": matches.len(),
        "matches": matches
    }))
}

/// Execute `describe_command` against `all_tools`.
pub fn run_describe(all_tools: &[Value], args: &Value) -> Result<Value, String> {
    let raw_id = args
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| "describe_command requires string `id`".to_string())?;
    let id = crate::mcp::normalize_tool_name(raw_id);
    let include_schemas = args
        .get("schemas")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let def = all_tools
        .iter()
        .find(|t| t["name"].as_str() == Some(id.as_str()))
        .ok_or_else(|| format!("unknown command `{id}`"))?;

    let mut out = json!({
        "id": def["name"],
        "description": def["description"],
        "input": compact_signature(&def["inputSchema"]),
        "params": param_map(def),
    });
    if let Some(ann) = def.get("annotations") {
        out["annotations"] = ann.clone();
    }
    if include_schemas {
        out["inputSchema"] = def["inputSchema"].clone();
    }
    Ok(out)
}

fn param_docs(tool: &Value) -> String {
    let Some(props) = tool["inputSchema"]["properties"].as_object() else {
        return String::new();
    };
    props
        .iter()
        .map(|(k, v)| {
            let d = v["description"].as_str().unwrap_or("");
            format!("{k}: {d}")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn format_doc(tool: &Value) -> String {
    let desc = tool["description"].as_str().unwrap_or("");
    let p = param_docs(tool);
    if p.is_empty() {
        desc.to_string()
    } else {
        format!("{desc} | params: {p}")
    }
}

fn param_map(tool: &Value) -> Value {
    let Some(props) = tool["inputSchema"]["properties"].as_object() else {
        return json!({});
    };
    let required: Vec<&str> = tool["inputSchema"]["required"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut map = serde_json::Map::new();
    for (k, v) in props {
        map.insert(
            k.clone(),
            json!({
                "type": v.get("type").cloned().unwrap_or(json!("any")),
                "required": required.contains(&k.as_str()),
                "description": v.get("description").and_then(Value::as_str).unwrap_or("")
            }),
        );
    }
    Value::Object(map)
}
