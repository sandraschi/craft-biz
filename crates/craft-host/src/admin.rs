//! Owner-only `host_*` tools, called through `POST /cmd`.

use crate::app::HostApp;
use crate::server::Shared;
use serde_json::{json, Value};

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn call<A: HostApp>(s: &Shared<A>, tool: &str, _args: &Value) -> Result<Value, String> {
    match tool {
        "host_status" => {
            let users = lock(&s.users).list().map_err(|e| e.to_string())?;
            Ok(json!({
                "app": s.app_name,
                "version": s.app_version,
                "users": users.len(),
                "bind": s.bind.to_string(),
                "uptime_s": s.started.elapsed().as_secs(),
                "data_dir": s.data_dir.display().to_string(),
            }))
        }
        "host_user_list" => {
            let users = lock(&s.users).list().map_err(|e| e.to_string())?;
            Ok(json!({ "users": users }))
        }
        other => Err(format!("unknown host tool {other}")),
    }
}
