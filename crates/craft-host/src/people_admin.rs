//! Owner-only tools for people sign-in: invite, roles, devices, agents.

use crate::admin::str_arg;
use crate::app::HostApp;
use crate::server::{lock, Shared};
use crate::users::Role;
use chrono::Utc;
use craft_biz::mcp::tool;
use serde_json::{json, Value};

/// Tools of token sign-in that would make or change a person's token.
pub(crate) const TOKEN_ONLY: [&str; 2] = ["host_user_create", "host_user_role"];

pub(crate) fn tools(app_roles: &[&str]) -> Vec<Value> {
    let name = json!({ "name": { "type": "string" } });
    let id = json!({ "id": { "type": "integer" } });
    let role = json!({ "type": "string", "enum": app_roles });
    vec![
        tool(
            "host_person_invite",
            "Invite a new person. Returns a code, shown once, valid once and for a day. An owner can also manage people and devices.",
            json!({ "name": { "type": "string" }, "role": role, "owner": { "type": "boolean" } }),
            &["name", "role"],
        ),
        tool(
            "host_person_reset",
            "A code with which a person sets a new password. Their open sessions end when it is used.",
            name.clone(),
            &["name"],
        ),
        tool(
            "host_person_role",
            "Change a person's or agent's role, and whether a person is an owner. The last owner stays one.",
            json!({ "name": { "type": "string" }, "role": role, "owner": { "type": "boolean" } }),
            &["name", "role"],
        ),
        tool(
            "host_device_invite",
            "A code with which a person adds one more device. They also need their password.",
            name,
            &["name"],
        ),
        tool(
            "host_device_list",
            "List devices: person, name, approved, locked, last sign-in.",
            json!({}),
            &[],
        ),
        tool(
            "host_device_approve",
            "Let a waiting or locked device sign in.",
            id.clone(),
            &["id"],
        ),
        tool(
            "host_device_lock",
            "Shut a device out. Its open sessions end at once. The last device of the last owner stays.",
            id,
            &["id"],
        ),
        tool(
            "host_agent_create",
            "Create an AI agent with a role. Returns its token once.",
            json!({ "name": { "type": "string" }, "role": role }),
            &["name", "role"],
        ),
    ]
}

fn role_of<'a, A>(s: &Shared<A>, args: &'a Value) -> Result<&'a str, String> {
    let role = str_arg(args, "role")?;
    if s.app_roles.contains(&role) {
        Ok(role)
    } else {
        Err(format!("role: use one of {}", s.app_roles.join(", ")))
    }
}

fn id_arg(args: &Value) -> Result<i64, String> {
    args["id"].as_i64().ok_or_else(|| "id is required".into())
}

/// `None` when `tool` is not one of [`tools`].
pub(crate) fn call<A: HostApp>(
    s: &Shared<A>,
    tool: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    let e = |e: crate::HostError| e.to_string();
    let now = Utc::now();
    let run = || -> Result<Value, String> {
        match tool {
            "host_person_invite" => {
                let role = role_of(s, args)?;
                let host_role = if args["owner"] == true {
                    Role::Owner
                } else {
                    Role::Member
                };
                let name = str_arg(args, "name")?;
                let code = lock(&s.people)
                    .invite(name, host_role, role, now)
                    .map_err(e)?;
                Ok(json!({ "name": name, "code": code }))
            }
            "host_person_reset" => {
                let name = str_arg(args, "name")?;
                let code = lock(&s.people).invite_reset(name, now).map_err(e)?;
                Ok(json!({ "name": name, "code": code }))
            }
            "host_device_invite" => {
                let name = str_arg(args, "name")?;
                let code = lock(&s.people).invite_device(name, now).map_err(e)?;
                Ok(json!({ "name": name, "code": code }))
            }
            "host_person_role" => {
                let role = role_of(s, args)?;
                let name = str_arg(args, "name")?;
                let mut people = lock(&s.people);
                let user = people.users().get(name).map_err(e)?;
                if let Some(owner) = args.get("owner").and_then(Value::as_bool) {
                    if user.is_agent && owner {
                        return Err("an agent cannot be an owner".into());
                    }
                    let host_role = if owner { Role::Owner } else { Role::Member };
                    people.set_role(name, host_role).map_err(e)?;
                }
                people.set_app_role(name, role).map_err(e)?;
                Ok(json!({ "name": name, "role": role }))
            }
            "host_device_list" => {
                let devices = lock(&s.people).devices().map_err(e)?;
                Ok(json!({ "devices": devices }))
            }
            "host_device_approve" => {
                let id = id_arg(args)?;
                lock(&s.people).approve_device(id).map_err(e)?;
                Ok(json!({ "id": id, "approved": true }))
            }
            "host_device_lock" => {
                let id = id_arg(args)?;
                lock(&s.people).lock_device(id).map_err(e)?;
                Ok(json!({ "id": id, "locked": true }))
            }
            _ => {
                let role = role_of(s, args)?;
                let name = str_arg(args, "name")?;
                let token = lock(&s.people).create_agent(name, role).map_err(e)?;
                Ok(json!({ "name": name, "role": role, "token": token }))
            }
        }
    };
    let known = [
        "host_person_invite",
        "host_person_reset",
        "host_person_role",
        "host_device_invite",
        "host_device_list",
        "host_device_approve",
        "host_device_lock",
        "host_agent_create",
    ];
    known.contains(&tool).then(run)
}
