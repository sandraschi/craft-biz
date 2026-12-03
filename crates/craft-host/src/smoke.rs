//! `<craft> serve --smoke`: start a throwaway host and check it answers.

use crate::app::HostApp;
use crate::client::{CommandSink, RemoteSink};
use crate::server::{bootstrap_owner, serve, HostConfig};
use crate::HostError;
use serde_json::{json, Value};

fn check(name: &str, result: Result<String, String>) -> Value {
    match result {
        Ok(detail) => json!({ "check": name, "ok": true, "detail": detail }),
        Err(e) => json!({ "check": name, "ok": false, "detail": e }),
    }
}

fn get_json(agent: &ureq::Agent, url: &str, token: Option<&str>) -> Result<(u16, Value), String> {
    let mut req = agent.get(url);
    if let Some(t) = token {
        req = req.header("Authorization", format!("Bearer {t}"));
    }
    let mut resp = req.call().map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .read_json::<Value>()
        .map_err(|e| e.to_string())?;
    Ok((status, body))
}

/// Runs the app behind a host on 127.0.0.1 (random port, throwaway users DB)
/// and checks health, tools, one read-only tool, host_status and shutdown.
pub fn smoke<A: HostApp>(app: A) -> Result<Value, HostError> {
    let read_only_tool = app
        .tools()
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_string))
        .find(|n| app.is_read_only(n));
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("craft-host-smoke-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let users_db = dir.join("smoke.users.db");
    let token = bootstrap_owner(&users_db, "smoke")?
        .ok_or_else(|| HostError::Invalid("fresh users store was not empty".into()))?;
    let handle = serve(
        app,
        HostConfig {
            bind: "127.0.0.1:0"
                .parse()
                .map_err(|e: std::net::AddrParseError| HostError::Invalid(e.to_string()))?,
            users_db,
            data_dir: dir.join("data"),
        },
    )?;
    let base = format!("http://{}", handle.local_addr);
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();

    let mut checks = vec![
        check(
            "health",
            get_json(&agent, &format!("{base}/health"), None).and_then(|(s, b)| {
                if s == 200 && b["ok"] == true {
                    Ok(format!("{} {}", b["app"], b["version"]))
                } else {
                    Err(format!("HTTP {s}"))
                }
            }),
        ),
        check(
            "tools",
            get_json(&agent, &format!("{base}/tools"), Some(&token)).and_then(|(s, b)| {
                let n = b["tools"].as_array().map(Vec::len).unwrap_or(0);
                if s == 200 && n > 0 {
                    Ok(format!("{n} tools"))
                } else {
                    Err(format!("HTTP {s}, {n} tools"))
                }
            }),
        ),
    ];
    let mut sink = RemoteSink::new(&base, &token).map_err(|e| HostError::Invalid(e.to_string()))?;
    checks.push(check(
        "read_only_tool",
        match &read_only_tool {
            Some(t) => sink
                .call(t, &json!({}))
                .map(|_| t.clone())
                .map_err(|e| format!("{t}: {e}")),
            None => Ok("skipped: the app has no read-only tool".into()),
        },
    ));
    checks.push(check(
        "host_status",
        sink.call("host_status", &json!({}))
            .map(|v| format!("uptime {}s", v["uptime_s"]))
            .map_err(|e| e.to_string()),
    ));
    checks.push(check(
        "shutdown",
        handle
            .shutdown()
            .map(|()| "stopped".to_string())
            .map_err(|e| e.to_string()),
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let ok = checks.iter().all(|c| c["ok"] == true);
    Ok(json!({ "ok": ok, "checks": checks }))
}
