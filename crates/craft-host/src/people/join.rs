//! Invitation codes and what they let a person do.

use super::{db, owners_who_can_sign_in, Joined, People, DEVICE_PREFIX, MAX_WRONG_PASSWORDS};
use crate::password::{check_new_password, PasswordHash};
use crate::users::{hash, random_hex, validate_name, Role};
use crate::HostError;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, OptionalExtension};
use std::path::Path;

const MAX_DEVICE_NAME_CHARS: usize = 64;
const INVITATION_HOURS: i64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A new person.
    Person,
    /// A new password for a person.
    Reset,
    /// One more device; the person's password is needed as well.
    Device,
    /// A way back in for an owner, made on the server PC only.
    Recover,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Person => "person",
            Kind::Reset => "reset",
            Kind::Device => "device",
            Kind::Recover => "recover",
        }
    }
}

/// A code as typed: spaces, dashes and capitals do not matter.
fn normalise_code(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn check_device_name(name: &str) -> Result<String, HostError> {
    let name = name.trim();
    let ok = (1..=MAX_DEVICE_NAME_CHARS).contains(&name.chars().count())
        && !name.chars().any(char::is_control);
    if ok {
        Ok(name.to_string())
    } else {
        Err(HostError::Invalid(format!(
            "the device needs a name of 1 to {MAX_DEVICE_NAME_CHARS} characters"
        )))
    }
}

struct Invitation {
    code_sha256: String,
    kind: Kind,
    name: String,
    host_role: Role,
    app_role: String,
}

/// A checked invitation, before the slow password work.
pub(crate) struct JoinAttempt {
    invitation: Invitation,
    device_name: String,
    /// The password this person already has ([`Kind::Device`]).
    current: Option<PasswordHash>,
}

pub(crate) enum JoinProof {
    New(PasswordHash),
    Known(bool),
}

impl JoinAttempt {
    /// The slow part: hash the new password or check the existing one.
    pub(crate) fn work(&self, password: &str) -> Result<JoinProof, HostError> {
        match &self.current {
            Some(current) => Ok(JoinProof::Known(current.matches(password)?)),
            None => PasswordHash::new(password).map(JoinProof::New),
        }
    }
}

impl People {
    /// Invite a new person. Returns the code: shown once, valid for a day.
    pub fn invite(
        &mut self,
        name: &str,
        host_role: Role,
        app_role: &str,
        now: DateTime<Utc>,
    ) -> Result<String, HostError> {
        validate_name(name)?;
        if self.store.find(name)?.is_some() {
            return Err(HostError::Invalid(format!("user {name:?} already exists")));
        }
        self.new_code(Kind::Person, name, host_role, app_role, now)
    }

    /// A code with which a person sets a new password on a new device.
    pub fn invite_reset(&mut self, name: &str, now: DateTime<Utc>) -> Result<String, HostError> {
        let user = self.person(name)?;
        self.new_code(Kind::Reset, name, user.role, &user.app_role, now)
    }

    /// A code with which a person adds one more device.
    pub fn invite_device(&mut self, name: &str, now: DateTime<Utc>) -> Result<String, HostError> {
        let user = self.person(name)?;
        self.new_code(Kind::Device, name, user.role, &user.app_role, now)
    }

    fn new_code(
        &mut self,
        kind: Kind,
        name: &str,
        host_role: Role,
        app_role: &str,
        now: DateTime<Utc>,
    ) -> Result<String, HostError> {
        let raw = random_hex::<12>()?;
        let expires = (now + Duration::hours(INVITATION_HOURS)).timestamp();
        let tx = self.store.conn.transaction().map_err(db)?;
        tx.execute(
            "DELETE FROM invitations WHERE expires_at <= ?1 OR (name = ?2 AND kind = ?3)",
            params![now.timestamp(), name, kind.as_str()],
        )
        .map_err(db)?;
        tx.execute(
            "INSERT INTO invitations (code_sha256, kind, name, host_role, app_role, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                hash(&raw),
                kind.as_str(),
                name,
                host_role.as_str(),
                app_role,
                expires
            ],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        let groups: Vec<String> = raw
            .as_bytes()
            .chunks(4)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect();
        Ok(groups.join("-"))
    }

    /// Use an invitation: `HostError::Auth` when the code is wrong, used or
    /// expired. The code stays valid when the password or device name is not
    /// acceptable.
    pub fn join(
        &mut self,
        code: &str,
        password: &str,
        device_name: &str,
        now: DateTime<Utc>,
    ) -> Result<Joined, HostError> {
        let attempt = self.begin_join(code, password, device_name, now)?;
        let proof = attempt.work(password)?;
        self.finish_join(attempt, proof, now)
    }

    pub(crate) fn begin_join(
        &self,
        code: &str,
        password: &str,
        device_name: &str,
        now: DateTime<Utc>,
    ) -> Result<JoinAttempt, HostError> {
        let code_sha256 = hash(&normalise_code(code));
        let row = self
            .store
            .conn
            .query_row(
                "SELECT kind, name, host_role, app_role FROM invitations
                 WHERE code_sha256 = ?1 AND expires_at > ?2",
                params![code_sha256, now.timestamp()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(db)?;
        let (kind, name, host_role, app_role) = row.ok_or(HostError::Auth)?;
        let kind = match kind.as_str() {
            "person" => Kind::Person,
            "reset" => Kind::Reset,
            "recover" => Kind::Recover,
            _ => Kind::Device,
        };
        let device_name = check_device_name(device_name)?;
        let current = if kind == Kind::Device {
            let user = self.person(&name)?;
            Some(self.password_of(user.id)?)
        } else {
            check_new_password(password)?;
            None
        };
        Ok(JoinAttempt {
            invitation: Invitation {
                code_sha256,
                kind,
                name,
                host_role: host_role.parse()?,
                app_role,
            },
            device_name,
            current,
        })
    }

    pub(crate) fn finish_join(
        &mut self,
        attempt: JoinAttempt,
        proof: JoinProof,
        now: DateTime<Utc>,
    ) -> Result<Joined, HostError> {
        let inv = attempt.invitation;
        let device_key = format!("{DEVICE_PREFIX}{}", random_hex::<32>()?);
        let tx = self.store.conn.transaction().map_err(db)?;
        if matches!(proof, JoinProof::Known(false)) {
            tx.execute(
                "UPDATE invitations SET wrong = wrong + 1 WHERE code_sha256 = ?1",
                [&inv.code_sha256],
            )
            .map_err(db)?;
            tx.execute(
                "DELETE FROM invitations WHERE wrong >= ?1",
                [MAX_WRONG_PASSWORDS],
            )
            .map_err(db)?;
            tx.commit().map_err(db)?;
            return Err(HostError::Invalid("the password is not right".into()));
        }
        let used = tx
            .execute(
                "DELETE FROM invitations WHERE code_sha256 = ?1",
                [&inv.code_sha256],
            )
            .map_err(db)?;
        if used != 1 {
            return Err(HostError::Auth);
        }
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM users WHERE name = ?1)",
                [&inv.name],
                |r| r.get(0),
            )
            .map_err(db)?;
        if inv.kind == Kind::Recover && exists {
            tx.execute(
                "UPDATE users SET role = 'owner', app_role = ?1, disabled = 0
                 WHERE name = ?2 AND is_agent = 0",
                params![inv.app_role, inv.name],
            )
            .map_err(db)?;
        } else if matches!(inv.kind, Kind::Person | Kind::Recover) {
            // People have no token; the column needs one, so it gets the
            // hash of a value nobody ever sees.
            tx.execute(
                "INSERT INTO users (name, role, app_role, token_sha256, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    inv.name,
                    inv.host_role.as_str(),
                    inv.app_role,
                    hash(&random_hex::<32>()?),
                    now.to_rfc3339()
                ],
            )
            .map_err(|e| {
                HostError::Invalid(format!("user {:?} could not be created: {e}", inv.name))
            })?;
        }
        let (user_id, role, disabled): (i64, String, bool) = tx
            .query_row(
                "SELECT id, role, disabled FROM users WHERE name = ?1 AND is_agent = 0",
                [&inv.name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(db)?;
        if disabled {
            return Err(HostError::Auth);
        }
        if let JoinProof::New(new) = proof {
            tx.execute(
                "INSERT OR REPLACE INTO passwords (user_id, salt, hash) VALUES (?1, ?2, ?3)",
                params![user_id, new.salt, new.hash],
            )
            .map_err(db)?;
            tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])
                .map_err(db)?;
        }
        // With no owner who can sign in, nobody could approve the device.
        let approved = role == Role::Owner.as_str()
            && (inv.kind == Kind::Recover || owners_who_can_sign_in(&tx)? == 0);
        tx.execute(
            "INSERT INTO devices (user_id, name, key_sha256, approved, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                user_id,
                attempt.device_name,
                hash(&device_key),
                approved,
                now.timestamp()
            ],
        )
        .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok(Joined {
            name: inv.name,
            device_key,
            approved,
        })
    }
}

/// The code for the first owner, as long as nobody has joined yet. `None`
/// when there are users already.
pub fn bootstrap_person(
    users_db: &Path,
    name: &str,
    app_role: &str,
) -> Result<Option<String>, HostError> {
    let mut people = People::open(users_db)?;
    if !people.store.is_empty()? {
        return Ok(None);
    }
    people
        .invite(name, Role::Owner, app_role, Utc::now())
        .map(Some)
}

/// A code for the server PC, for when no owner can sign in any more (device
/// lost, password forgotten) or a store so far had only tokens. Whoever uses
/// it sets a new password, is an owner and has the device approved at once.
/// Never offer this over the network.
pub fn recover_owner(users_db: &Path, name: &str, app_role: &str) -> Result<String, HostError> {
    let mut people = People::open(users_db)?;
    validate_name(name)?;
    if people.store.find(name)?.is_some() {
        people.person(name)?;
    }
    people.new_code(Kind::Recover, name, Role::Owner, app_role, Utc::now())
}
