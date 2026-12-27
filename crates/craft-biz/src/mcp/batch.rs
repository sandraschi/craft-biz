//! Transactional multi-step `batch` execution with preflight validation,
//! optional `dry_run`, optional host checkpoint rollback, timings, and
//! `notifications/progress` emission.

use crate::mcp::discovery::is_meta_tool;
use crate::mcp::schema::{coerce_quoted_booleans, validate_tool_args};
use crate::mcp::{find_tool_def, normalize_tool_name, ToolHost};
use serde_json::{json, Value};
use std::time::Instant;

const MAX_BATCH_STEPS: usize = 256;

/// Progress notification emitted during a `batch` when the caller supplied `_meta.progressToken`.
pub fn progress_notification(token: &Value, progress: usize, total: usize, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "method": "notifications/progress",
        "params": {
            "progressToken": token,
            "progress": progress,
            "total": total,
            "message": message
        }
    })
}

struct ParsedStep {
    command: String,
    params: Value,
    read_only: bool,
}

/// Execute a `batch` call against `host` using `all_tools` for preflight validation.
/// Returns `(result_json, is_error, emitted_progress_notifications)`.
/// When `on_progress` is supplied, notifications are pushed incrementally as each step runs.
pub fn run_batch<H: ToolHost>(
    host: &mut H,
    all_tools: &[Value],
    args: &Value,
    progress_token: Option<&Value>,
    mut on_progress: Option<&mut dyn FnMut(Value)>,
) -> (Value, bool, Vec<Value>) {
    let mut progress_out = Vec::new();
    let mut emit_progress = |notif: Value| {
        if let Some(sink) = on_progress.as_deref_mut() {
            sink(notif);
        } else {
            progress_out.push(notif);
        }
    };

    let Some(steps_val) = args.get("commands").and_then(Value::as_array) else {
        return (
            json!({ "error": "batch requires array `commands`" }),
            true,
            progress_out,
        );
    };
    if steps_val.is_empty() {
        return (
            json!({ "error": "batch `commands` must not be empty" }),
            true,
            progress_out,
        );
    }
    if steps_val.len() > MAX_BATCH_STEPS {
        return (
            json!({ "error": format!("batch exceeds maximum of {MAX_BATCH_STEPS} steps") }),
            true,
            progress_out,
        );
    }

    let dry_run = args
        .get("dry_run")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let rollback = args
        .get("rollback")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let stop_on_error = args
        .get("stop_on_error")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let timings = args
        .get("timings")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    if dry_run && !rollback {
        return (
            json!({ "error": "dry_run cannot be combined with rollback: false" }),
            true,
            progress_out,
        );
    }

    // Preflight: resolve every step, validate schemas, check recursion / dry_run safety.
    let mut parsed = Vec::with_capacity(steps_val.len());
    let mut has_mutating = false;
    for (idx, step) in steps_val.iter().enumerate() {
        let Some(raw_cmd) = step.get("command").and_then(Value::as_str) else {
            return (
                json!({ "error": format!("batch step {idx} missing string `command`") }),
                true,
                progress_out,
            );
        };
        let norm = normalize_tool_name(raw_cmd);
        if is_meta_tool(&norm) {
            return (
                json!({ "error": format!("batch step {idx}: `{norm}` cannot be nested inside a batch") }),
                true,
                progress_out,
            );
        }
        let Some(def) = find_tool_def(all_tools, raw_cmd) else {
            return (
                json!({ "error": format!("batch step {idx}: unknown command `{raw_cmd}`") }),
                true,
                progress_out,
            );
        };
        let cmd = def["name"].as_str().unwrap_or(raw_cmd).to_string();
        let raw_params = match step.get("params") {
            None | Some(Value::Null) => json!({}),
            Some(v) => v.clone(),
        };
        let coerced = match coerce_quoted_booleans(&def["inputSchema"], &raw_params) {
            Ok(v) => v,
            Err(e) => {
                return (
                    json!({ "error": format!("batch step {idx} ({cmd}): {e}") }),
                    true,
                    progress_out,
                );
            }
        };
        let issues = validate_tool_args(def, &coerced);
        if !issues.is_empty() {
            return (
                json!({
                    "error": format!("batch step {idx} ({cmd}) failed preflight validation"),
                    "issues": issues
                }),
                true,
                progress_out,
            );
        }
        if let Err(e) = host.pre_call_check(&cmd, &coerced) {
            return (
                json!({ "error": format!("batch step {idx} ({cmd}): {e}") }),
                true,
                progress_out,
            );
        }
        let read_only = def["annotations"]["readOnlyHint"]
            .as_bool()
            .unwrap_or(false);
        if !read_only {
            has_mutating = true;
        }
        parsed.push(ParsedStep {
            command: cmd,
            params: coerced,
            read_only,
        });
    }

    // Take a host checkpoint before running if rollback or dry_run needs one.
    let checkpoint = if (rollback || dry_run) && has_mutating {
        match host.checkpoint() {
            Ok(token) => token,
            Err(e) => {
                return (
                    json!({ "error": format!("batch checkpoint failed: {e}") }),
                    true,
                    progress_out,
                );
            }
        }
    } else {
        None
    };

    if dry_run && has_mutating && checkpoint.is_none() {
        let mutating: Vec<&str> = parsed
            .iter()
            .filter(|s| !s.read_only)
            .map(|s| s.command.as_str())
            .collect();
        return (
            json!({
                "ok": false,
                "dry_run": true,
                "preflight_ok": true,
                "error": format!(
                    "dry_run refused: this server does not support checkpoint rollback for mutating step(s): {}",
                    mutating.join(", ")
                ),
                "mutating_steps": mutating
            }),
            true,
            progress_out,
        );
    }

    let t_start = Instant::now();
    let total = parsed.len();
    let mut results = Vec::new();
    let mut step_timings = Vec::new();
    let mut applied = Vec::new();
    let mut failed: Option<Value> = None;
    let mut mutating_attempted = false;

    for (idx, step) in parsed.iter().enumerate() {
        if let Some(tok) = progress_token {
            emit_progress(progress_notification(tok, idx, total, &step.command));
        }
        if !step.read_only {
            mutating_attempted = true;
        }
        let t_step = Instant::now();
        match host.call(&step.command, &step.params) {
            Ok(val) => {
                let ms = t_step.elapsed().as_millis() as u64;
                if timings {
                    step_timings.push(json!({ "index": idx, "command": step.command, "ms": ms }));
                }
                applied.push(idx);
                results.push(json!({
                    "index": idx,
                    "command": step.command,
                    "ok": true,
                    "result": val
                }));
            }
            Err(err) => {
                let ms = t_step.elapsed().as_millis() as u64;
                if timings {
                    step_timings.push(json!({ "index": idx, "command": step.command, "ms": ms }));
                }
                failed = Some(json!({
                    "index": idx,
                    "command": step.command,
                    "error": err
                }));
                results.push(json!({
                    "index": idx,
                    "command": step.command,
                    "ok": false,
                    "error": err
                }));
                if stop_on_error {
                    break;
                }
            }
        }
    }

    if let Some(tok) = progress_token {
        emit_progress(progress_notification(tok, results.len(), total, "complete"));
    }

    let mut rolled_back = false;
    let mut restore_error: Option<String> = None;
    let should_restore = dry_run || (failed.is_some() && rollback);
    if should_restore {
        if let Some(cp) = checkpoint {
            match host.restore_checkpoint(cp) {
                Ok(()) => rolled_back = true,
                Err(e) => restore_error = Some(e),
            }
        } else if !mutating_attempted {
            // Only claim rolled_back when no mutating step was ever attempted.
            rolled_back = true;
        }
    }

    let not_run: Vec<usize> = (results.len()..total).collect();
    let is_error = failed.is_some() || restore_error.is_some();
    let mut out = json!({
        "ok": !is_error,
        "completed": results.len(),
        "total": total,
        "applied": applied,
        "not_run": not_run,
        "results": results,
    });
    if dry_run {
        out["dry_run"] = json!(true);
        out["rolled_back"] = json!(rolled_back);
    } else if failed.is_some() {
        out["rolled_back"] = json!(rolled_back);
    }
    if let Some(f) = failed {
        out["failed"] = f;
    }
    if let Some(e) = restore_error {
        out["restore_error"] = json!(e);
    }
    if timings {
        out["timings"] = json!(step_timings);
        out["total_ms"] = json!(t_start.elapsed().as_millis() as u64);
    }
    (out, is_error, progress_out)
}
