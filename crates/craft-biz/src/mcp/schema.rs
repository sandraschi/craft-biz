//! MCP tool/prompt schema validation, quoted-boolean coercion, typo hints, and
//! compact signature formatting for command discovery.

use serde_json::{json, Map, Value};

/// How strictly `tools/call` arguments are validated against the tool's `inputSchema`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ParamCheck {
    /// Skip schema checks (legacy compatible; `call_command` and `batch` still check).
    #[default]
    Off,
    /// Run the tool and attach schema mismatches under `param_warnings`.
    Warn,
    /// Refuse mismatched calls before executing the tool.
    Strict,
}

impl ParamCheck {
    /// Parse `"off"`, `"warn"`, or `"strict"` (case-insensitive).
    pub fn parse(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "off" => Ok(Self::Off),
            "warn" => Ok(Self::Warn),
            "strict" => Ok(Self::Strict),
            other => Err(format!(
                "invalid --param-check '{other}': expected off, warn, or strict"
            )),
        }
    }
}

/// Coerce `"true"` / `"false"` strings (any case, trimmed) into JSON booleans for
/// schema properties typed strictly as `"boolean"` (and NOT also accepting `"string"`).
/// Refuses misleading strings like `"yes"` or `"1"` on pure-boolean properties.
pub fn coerce_quoted_booleans(schema: &Value, args: &Value) -> Result<Value, String> {
    let Some(obj) = args.as_object() else {
        return Ok(args.clone());
    };
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(args.clone());
    };
    let mut out = Map::with_capacity(obj.len());
    for (k, v) in obj {
        let Some(prop) = props.get(k) else {
            out.insert(k.clone(), v.clone());
            continue;
        };
        // Only coerce when property accepts boolean and does NOT also accept string.
        if accepts_type(prop, "boolean") && !accepts_type(prop, "string") {
            if let Some(s) = v.as_str() {
                let lower = s.trim().to_ascii_lowercase();
                if lower == "true" {
                    out.insert(k.clone(), Value::Bool(true));
                    continue;
                }
                if lower == "false" {
                    out.insert(k.clone(), Value::Bool(false));
                    continue;
                }
                return Err(format!(
                    "`{k}` must be true or false (got string {v}); example: {{\"{k}\": false}}"
                ));
            }
        }
        out.insert(k.clone(), v.clone());
    }
    Ok(Value::Object(out))
}

fn accepts_type(prop: &Value, target: &str) -> bool {
    if let Some(alts) = prop.get("anyOf").and_then(Value::as_array) {
        return alts.iter().any(|alt| accepts_type(alt, target));
    }
    match prop.get("type") {
        Some(Value::String(t)) => t == target,
        Some(Value::Array(ts)) => ts.iter().filter_map(Value::as_str).any(|t| t == target),
        _ => false,
    }
}

fn type_matches(t: &str, v: &Value) -> bool {
    match t {
        "string" => v.is_string(),
        "number" => v.is_number(),
        "integer" => v.is_i64() || v.is_u64(),
        "boolean" => v.is_boolean(),
        "array" => v.is_array(),
        "object" => v.is_object(),
        "null" => v.is_null(),
        _ => true,
    }
}

/// Evaluate whether `v` satisfies a single JSON Schema property node (including
/// `type`, `enum`, `const`, and recursive `anyOf` branches).
fn matches_schema_node(prop: &Value, v: &Value) -> bool {
    if let Some(alts) = prop.get("anyOf").and_then(Value::as_array) {
        if !alts.is_empty() {
            return alts.iter().any(|alt| matches_schema_node(alt, v));
        }
    }
    if let Some(c) = prop.get("const") {
        if v != c {
            return false;
        }
    }
    if let Some(allowed) = prop.get("enum").and_then(Value::as_array) {
        if !allowed.contains(v) {
            return false;
        }
    }
    match prop.get("type") {
        Some(Value::String(t)) => type_matches(t, v),
        Some(Value::Array(ts)) => ts
            .iter()
            .filter_map(Value::as_str)
            .any(|t| type_matches(t, v)),
        _ => true,
    }
}

/// Small Levenshtein distance for `"did you mean ...?"` hints on misspelled keys.
fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut curr = vec![0usize; b.len() + 1];
    for (i, &ca) in a.iter().enumerate() {
        if let Some(slot) = curr.first_mut() {
            *slot = i + 1;
        }
        for (j, &cb) in b.iter().enumerate() {
            let cost = usize::from(ca != cb);
            let del = prev
                .get(j + 1)
                .copied()
                .unwrap_or(usize::MAX)
                .saturating_add(1);
            let ins = curr.get(j).copied().unwrap_or(usize::MAX).saturating_add(1);
            let sub = prev
                .get(j)
                .copied()
                .unwrap_or(usize::MAX)
                .saturating_add(cost);
            if let Some(slot) = curr.get_mut(j + 1) {
                *slot = del.min(ins).min(sub);
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev.last().copied().unwrap_or(usize::MAX)
}

fn closest_key<'a>(needle: &str, valid: &[&'a str]) -> Option<&'a str> {
    let lower = needle.to_ascii_lowercase();
    valid
        .iter()
        .filter_map(|&cand| {
            let d = edit_distance(&lower, &cand.to_ascii_lowercase());
            (d <= 2 && d < cand.len().max(2)).then_some((d, cand))
        })
        .min_by_key(|(d, _)| *d)
        .map(|(_, cand)| cand)
}

/// Validate `args` against `tool_def["inputSchema"]` (top-level required keys,
/// unknown keys with typo suggestions, JSON types, `anyOf`, `const`, and `enum`).
/// Returns a list of human-readable issues (empty = valid).
pub fn validate_tool_args(tool_def: &Value, args: &Value) -> Vec<String> {
    let name = tool_def["name"].as_str().unwrap_or("tool");
    let schema = &tool_def["inputSchema"];
    let Some(obj) = args.as_object() else {
        return vec![format!("{name}: arguments must be a JSON object")];
    };
    let mut issues = Vec::new();
    if let Some(req) = schema.get("required").and_then(Value::as_array) {
        for r in req.iter().filter_map(Value::as_str) {
            if obj.get(r).is_none_or(Value::is_null) {
                issues.push(format!("{name}: missing required argument `{r}`"));
            }
        }
    }
    let props = schema.get("properties").and_then(Value::as_object);
    let additional_schema = schema.get("additionalProperties");
    let allow_extra = match additional_schema {
        Some(Value::Bool(b)) => *b,
        Some(Value::Object(_)) => true,
        _ => false,
    };
    let valid_keys: Vec<&str> = props
        .map(|p| p.keys().map(String::as_str).collect())
        .unwrap_or_default();

    for (k, v) in obj {
        let Some(prop) = props.and_then(|p| p.get(k)) else {
            if !allow_extra {
                let short_k: String = k.chars().take(64).collect();
                if let Some(hint) = closest_key(&short_k, &valid_keys) {
                    issues.push(format!(
                        "{name}: unknown argument `{short_k}`; did you mean `{hint}`?"
                    ));
                } else {
                    let list = if valid_keys.is_empty() {
                        "none".to_string()
                    } else {
                        valid_keys.join(", ")
                    };
                    issues.push(format!(
                        "{name}: unknown argument `{short_k}`; valid arguments: {list}"
                    ));
                }
            } else if let Some(extra_sub) = additional_schema.filter(|s| s.is_object()) {
                if !v.is_null() && !matches_schema_node(extra_sub, v) {
                    issues.push(format!(
                        "{name}: extra argument `{k}` does not match additionalProperties schema"
                    ));
                }
            }
            continue;
        };
        if v.is_null() {
            continue;
        }
        if !matches_schema_node(prop, v) {
            issues.push(format!(
                "{name}: argument `{k}` must match {}",
                short_type(prop)
            ));
        }
    }
    issues
}

/// Validate `prompts/get` arguments against the declared prompt definition.
pub fn validate_prompt_args(prompts: &[Value], name: &str, args: &Value) -> Result<(), String> {
    let def = prompts
        .iter()
        .find(|p| p["name"].as_str() == Some(name))
        .ok_or_else(|| format!("unknown prompt `{name}`"))?;
    let declared = def
        .get("arguments")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let Some(obj) = args.as_object() else {
        return Err(format!("{name}: arguments must be a JSON object"));
    };
    for req in declared
        .iter()
        .filter(|d| d.get("required").and_then(Value::as_bool) == Some(true))
        .filter_map(|d| d.get("name").and_then(Value::as_str))
    {
        if !obj.contains_key(req) {
            return Err(format!("{name}: missing required argument `{req}`"));
        }
    }
    for (k, v) in obj {
        if !declared
            .iter()
            .any(|d| d.get("name").and_then(Value::as_str) == Some(k.as_str()))
        {
            let valid: Vec<&str> = declared
                .iter()
                .filter_map(|d| d.get("name").and_then(Value::as_str))
                .collect();
            let list = if valid.is_empty() {
                "none".to_string()
            } else {
                valid.join(", ")
            };
            return Err(format!(
                "{name}: unknown argument `{k}`; valid arguments: {list}"
            ));
        }
        if !v.is_string() {
            return Err(format!("{name}: argument `{k}` must be a string"));
        }
    }
    Ok(())
}

/// Format a tool's `inputSchema` into a compact one-line signature such as
/// `{repo: str, limit?: int, mode?: "fast"|"full"}` for discovery replies.
pub fn compact_signature(schema: &Value) -> String {
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return "{}".to_string();
    };
    if props.is_empty() {
        return "{}".to_string();
    }
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut parts = Vec::with_capacity(props.len());
    for (k, prop) in props {
        let opt = if required.contains(&k.as_str()) {
            ""
        } else {
            "?"
        };
        let ty = short_type(prop);
        parts.push(format!("{k}{opt}: {ty}"));
    }
    format!("{{{}}}", parts.join(", "))
}

fn short_type(prop: &Value) -> String {
    if let Some(c) = prop.get("const") {
        return match c.as_str() {
            Some(s) => format!("\"{s}\""),
            None => c.to_string(),
        };
    }
    if let Some(allowed) = prop.get("enum").and_then(Value::as_array) {
        let items: Vec<String> = allowed
            .iter()
            .take(6)
            .map(|v| match v.as_str() {
                Some(s) => format!("\"{s}\""),
                None => v.to_string(),
            })
            .collect();
        if !items.is_empty() {
            return items.join("|");
        }
    }
    if let Some(alts) = prop.get("anyOf").and_then(Value::as_array) {
        let items: Vec<String> = alts.iter().map(short_type).collect();
        return items.join(" | ");
    }
    match prop.get("type").and_then(Value::as_str) {
        Some("string") => "str".into(),
        Some("integer") => "int".into(),
        Some("number") => "num".into(),
        Some("boolean") => "bool".into(),
        Some("object") => "obj".into(),
        Some("array") => {
            let item = prop
                .get("items")
                .map(short_type)
                .unwrap_or_else(|| "any".into());
            format!("{item}[]")
        }
        Some(other) => other.into(),
        None => "any".into(),
    }
}

/// Build a JSON Schema object helper with `additionalProperties: false`.
pub fn strict_object(props: Value, required: &[&str]) -> Value {
    let mut obj = json!({
        "type": "object",
        "properties": props,
        "additionalProperties": false
    });
    if !required.is_empty() {
        obj["required"] = json!(required);
    }
    obj
}
