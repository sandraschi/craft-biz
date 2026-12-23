//! Owner-only `host_*` tools, called through `POST /cmd`.

use crate::app::HostApp;
use crate::server::{lock, Shared, SignInRule, EVENTS_PAGE};
use crate::users::Role;
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{key} is required"))
}

fn role_arg(args: &Value) -> Result<Role, String> {
    str_arg(args, "role")?
        .parse()
        .map_err(|e: crate::HostError| e.to_string())
}

/// `<dir>/<app>-<YYYYMMDD-HHMMSS>[-n].<ext>`, never an existing file.
fn fresh_path(dir: &Path, app: &str, ext: &str) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    for n in 0..1000 {
        let name = if n == 0 {
            format!("{app}-{stamp}.{ext}")
        } else {
            format!("{app}-{stamp}-{n}.{ext}")
        };
        let p = dir.join(name);
        if !p.exists() {
            return Ok(p);
        }
    }
    Err("too many files with the same timestamp".into())
}

pub(crate) fn call<A: HostApp>(s: &Shared<A>, tool: &str, args: &Value) -> Result<Value, String> {
    let e = |e: crate::HostError| e.to_string();
    if s.rule == SignInRule::People {
        if let Some(result) = crate::people_admin::call(s, tool, args) {
            return result;
        }
    }
    match tool {
        "host_status" => {
            let users = lock(&s.people).users().list().map_err(e)?;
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
            let users = lock(&s.people).users().list().map_err(e)?;
            Ok(json!({ "users": users }))
        }
        "host_user_create" => {
            let name = str_arg(args, "name")?;
            let role = role_arg(args)?;
            let agent = args.get("agent").and_then(Value::as_bool).unwrap_or(false);
            let (user, token) = lock(&s.people)
                .users_mut()
                .create(name, role, agent)
                .map_err(e)?;
            Ok(json!({ "user": user, "token": token }))
        }
        "host_user_role" => {
            let name = str_arg(args, "name")?;
            lock(&s.people)
                .users_mut()
                .set_role(name, role_arg(args)?)
                .map_err(e)?;
            Ok(json!({ "name": name, "role": role_arg(args)?.as_str() }))
        }
        "host_user_disable" => {
            let name = str_arg(args, "name")?;
            let disabled = args
                .get("disabled")
                .and_then(Value::as_bool)
                .ok_or("disabled is required")?;
            let mut people = lock(&s.people);
            match s.rule {
                SignInRule::People => people.set_disabled(name, disabled),
                SignInRule::Tokens => people.users_mut().set_disabled(name, disabled),
            }
            .map_err(e)?;
            Ok(json!({ "name": name, "disabled": disabled }))
        }
        "host_token_rotate" => {
            let name = str_arg(args, "name")?;
            let is_agent = lock(&s.people).users().get(name).map_err(e)?.is_agent;
            if s.rule == SignInRule::People && !is_agent {
                return Err(format!("{name} signs in with a password and has no token"));
            }
            let token = lock(&s.people).users_mut().rotate(name).map_err(e)?;
            Ok(json!({ "name": name, "token": token }))
        }
        "host_backup" => {
            let path = fresh_path(&s.data_dir.join("backups"), &s.app_name, "db")?;
            lock(&s.app).backup_to(&path)?;
            Ok(json!({ "path": path.display().to_string() }))
        }
        "host_audit_export" => {
            let mut since = args
                .get("since")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .max(0);
            let path = fresh_path(&s.data_dir.join("audit"), &s.app_name, "jsonl")?;
            let mut out =
                std::io::BufWriter::new(std::fs::File::create(&path).map_err(|e| e.to_string())?);
            let mut count = 0u64;
            loop {
                let page = lock(&s.app).events_since(since, EVENTS_PAGE)?;
                for ev in &page {
                    writeln!(out, "{ev}").map_err(|e| e.to_string())?;
                    count += 1;
                }
                match page.last().and_then(|ev| ev["id"].as_i64()) {
                    Some(id) if page.len() == EVENTS_PAGE && id > since => since = id,
                    _ => break,
                }
            }
            out.flush().map_err(|e| e.to_string())?;
            Ok(json!({ "path": path.display().to_string(), "count": count }))
        }
        other => Err(format!("unknown host tool {other}")),
    }
}
