//! Sign-in for people: one-time invitations, approved devices, passwords and
//! sessions that end. Kept in the users database next to [`UserStore`].
//!
//! Signing in takes the password and the key of a device an owner approved.
//! The database holds scrypt hashes of passwords and SHA-256 hashes of the
//! random keys and codes, never the secrets themselves.
//!
//! Hashing a password takes a fraction of a second on purpose. The `begin_*`
//! and `finish_*` steps let the server do it without holding the store.

use crate::password::PasswordHash;
pub use crate::password::MIN_PASSWORD_CHARS;
use crate::users::{hash, random_hex, Role, User, UserStore};
use crate::HostError;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

mod join;
#[cfg(test)]
mod tests;

pub use join::{bootstrap_person, recover_owner};

/// Prefix of a session key, the bearer token of a signed-in person.
pub const SESSION_PREFIX: &str = "cs_";
const DEVICE_PREFIX: &str = "cd_";

const SESSION_HOURS: i64 = 12;
const BLOCK_MINUTES: i64 = 15;
const MAX_WRONG_PASSWORDS: i64 = 5;

/// Who is calling, as the server knows it. A craft decides from this what
/// the call may do, never from the call's arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Caller {
    pub name: String,
    /// The craft's own role for this caller; empty without people sign-in.
    pub role: String,
    pub host_role: Role,
    pub device: Option<i64>,
    pub is_agent: bool,
}

impl Caller {
    pub(crate) fn new(user: User, device: Option<i64>) -> Caller {
        Caller {
            name: user.name,
            role: user.app_role,
            host_role: user.role,
            device,
            is_agent: user.is_agent,
        }
    }

    /// The history actor: `user:<name>` or `agent:<name>`.
    pub fn actor(&self) -> String {
        let kind = if self.is_agent { "agent" } else { "user" };
        format!("{kind}:{}", self.name)
    }
}

/// A device after joining. `device_key` is shown once and belongs in the
/// device's credential store.
#[derive(Clone, PartialEq, Eq)]
pub struct Joined {
    pub name: String,
    pub device_key: String,
    /// False: an owner has to approve the device first.
    pub approved: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Session {
    pub key: String,
    pub expires: DateTime<Utc>,
    pub role: String,
}

// The keys must not reach a log through `{:?}`.
impl std::fmt::Debug for Joined {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Joined({}, approved: {})", self.name, self.approved)
    }
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Session({}, until {})", self.role, self.expires)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    /// Unknown name, wrong password, unknown or locked device: on purpose
    /// not told apart.
    #[error("name, password or device is not right")]
    Refused,
    #[error("an owner has to approve this device first")]
    DeviceWaiting,
    #[error("too many wrong passwords; blocked until {until}")]
    Blocked { until: DateTime<Utc> },
    #[error("{0}")]
    Store(String),
}

impl From<HostError> for SignInError {
    fn from(e: HostError) -> Self {
        SignInError::Store(e.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Device {
    pub id: i64,
    pub person: String,
    pub name: String,
    pub approved: bool,
    pub locked: bool,
    pub created_at: DateTime<Utc>,
    pub last_seen: Option<DateTime<Utc>>,
}

fn db(e: rusqlite::Error) -> HostError {
    HostError::Db(e.to_string())
}

fn time(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap_or(DateTime::UNIX_EPOCH)
}

/// Owners with a password and a device that is approved and not locked.
fn owners_who_can_sign_in(conn: &Connection) -> Result<i64, HostError> {
    conn.query_row(
        "SELECT COUNT(DISTINCT u.id) FROM users u
         JOIN passwords p ON p.user_id = u.id
         JOIN devices d ON d.user_id = u.id
         WHERE u.role = 'owner' AND u.disabled = 0 AND u.is_agent = 0
           AND d.approved = 1 AND d.locked = 0",
        [],
        |r| r.get(0),
    )
    .map_err(db)
}

pub(crate) fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS invitations (
             code_sha256 TEXT PRIMARY KEY,
             kind TEXT NOT NULL CHECK (kind IN ('person','reset','device','recover')),
             name TEXT NOT NULL,
             host_role TEXT NOT NULL,
             app_role TEXT NOT NULL,
             wrong INTEGER NOT NULL DEFAULT 0,
             expires_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS passwords (
             user_id INTEGER PRIMARY KEY REFERENCES users(id),
             salt BLOB NOT NULL,
             hash BLOB NOT NULL
         );
         CREATE TABLE IF NOT EXISTS devices (
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             user_id INTEGER NOT NULL REFERENCES users(id),
             name TEXT NOT NULL,
             key_sha256 TEXT NOT NULL UNIQUE,
             approved INTEGER NOT NULL DEFAULT 0,
             locked INTEGER NOT NULL DEFAULT 0,
             wrong INTEGER NOT NULL DEFAULT 0,
             blocked_until INTEGER NOT NULL DEFAULT 0,
             created_at INTEGER NOT NULL,
             last_seen INTEGER
         );
         CREATE TABLE IF NOT EXISTS sessions (
             key_sha256 TEXT PRIMARY KEY,
             user_id INTEGER NOT NULL REFERENCES users(id),
             device_id INTEGER NOT NULL REFERENCES devices(id),
             expires_at INTEGER NOT NULL
         );",
    )
}

struct KnownDevice {
    id: i64,
    user_id: i64,
    approved: bool,
    app_role: String,
}

/// A sign-in before the slow password work.
pub(crate) struct SignInAttempt {
    device: Option<KnownDevice>,
    password: PasswordHash,
}

impl SignInAttempt {
    pub(crate) fn work(&self, password: &str) -> Result<bool, SignInError> {
        Ok(self.password.matches(password)?)
    }
}

pub struct People {
    store: UserStore,
}

impl People {
    pub fn open(path: &Path) -> Result<Self, HostError> {
        Ok(People {
            store: UserStore::open(path)?,
        })
    }

    pub fn users(&self) -> &UserStore {
        &self.store
    }

    pub fn users_mut(&mut self) -> &mut UserStore {
        &mut self.store
    }

    /// A person by name; agents have tokens and take no part in sign-in.
    fn person(&self, name: &str) -> Result<User, HostError> {
        let user = self.store.get(name)?;
        if user.is_agent {
            return Err(HostError::Invalid(format!(
                "{name} is an agent and uses a token"
            )));
        }
        Ok(user)
    }

    fn password_of(&self, user_id: i64) -> Result<PasswordHash, HostError> {
        let found = self
            .store
            .conn
            .query_row(
                "SELECT salt, hash FROM passwords WHERE user_id = ?1",
                [user_id],
                |r| {
                    Ok(PasswordHash {
                        salt: r.get(0)?,
                        hash: r.get(1)?,
                    })
                },
            )
            .optional()
            .map_err(db)?;
        Ok(found.unwrap_or_else(PasswordHash::nobody))
    }

    pub fn sign_in(
        &mut self,
        name: &str,
        password: &str,
        device_key: &str,
        now: DateTime<Utc>,
    ) -> Result<Session, SignInError> {
        let attempt = self.begin_sign_in(name, device_key, now)?;
        let ok = attempt.work(password)?;
        self.finish_sign_in(attempt, ok, now)
    }

    /// Look the device up. An unknown one still gives an attempt, which
    /// costs the same time and fails.
    pub(crate) fn begin_sign_in(
        &self,
        name: &str,
        device_key: &str,
        now: DateTime<Utc>,
    ) -> Result<SignInAttempt, SignInError> {
        let found = self
            .store
            .conn
            .query_row(
                "SELECT d.id, d.user_id, d.approved, u.app_role, d.blocked_until
                 FROM devices d JOIN users u ON u.id = d.user_id
                 WHERE d.key_sha256 = ?1 AND u.name = ?2
                   AND d.locked = 0 AND u.disabled = 0",
                params![hash(device_key), name],
                |r| {
                    let device = KnownDevice {
                        id: r.get(0)?,
                        user_id: r.get(1)?,
                        approved: r.get(2)?,
                        app_role: r.get(3)?,
                    };
                    Ok((device, r.get::<_, i64>(4)?))
                },
            )
            .optional()
            .map_err(db)?;
        let Some((device, blocked_until)) = found else {
            return Ok(SignInAttempt {
                device: None,
                password: PasswordHash::nobody(),
            });
        };
        if blocked_until > now.timestamp() {
            return Err(SignInError::Blocked {
                until: time(blocked_until),
            });
        }
        let password = self.password_of(device.user_id)?;
        Ok(SignInAttempt {
            device: Some(device),
            password,
        })
    }

    pub(crate) fn finish_sign_in(
        &mut self,
        attempt: SignInAttempt,
        password_ok: bool,
        now: DateTime<Utc>,
    ) -> Result<Session, SignInError> {
        let Some(device) = attempt.device else {
            return Err(SignInError::Refused);
        };
        if !password_ok {
            self.count_wrong_password(device.id, now)?;
            return Err(SignInError::Refused);
        }
        if !device.approved {
            return Err(SignInError::DeviceWaiting);
        }
        let key = format!("{SESSION_PREFIX}{}", random_hex::<32>()?);
        let expires = time((now + Duration::hours(SESSION_HOURS)).timestamp());
        let tx = self.store.conn.transaction().map_err(db)?;
        tx.execute(
            "UPDATE devices SET wrong = 0, last_seen = ?1 WHERE id = ?2",
            params![now.timestamp(), device.id],
        )
        .map_err(db)?;
        tx.execute(
            "DELETE FROM sessions WHERE expires_at <= ?1",
            [now.timestamp()],
        )
        .map_err(db)?;
        // An owner may have locked the device or disabled the person while the
        // password was being checked.
        let added = tx
            .execute(
                "INSERT INTO sessions (key_sha256, user_id, device_id, expires_at)
                 SELECT ?1, u.id, d.id, ?2 FROM devices d JOIN users u ON u.id = d.user_id
                 WHERE d.id = ?3 AND d.approved = 1 AND d.locked = 0 AND u.disabled = 0",
                params![hash(&key), expires.timestamp(), device.id],
            )
            .map_err(db)?;
        if added != 1 {
            return Err(SignInError::Refused);
        }
        tx.commit().map_err(db)?;
        Ok(Session {
            key,
            expires,
            role: device.app_role,
        })
    }

    fn count_wrong_password(&mut self, device: i64, now: DateTime<Utc>) -> Result<(), HostError> {
        let until = (now + Duration::minutes(BLOCK_MINUTES)).timestamp();
        self.store
            .conn
            .execute(
                "UPDATE devices SET
                     blocked_until = CASE WHEN wrong + 1 >= ?1 THEN ?2 ELSE blocked_until END,
                     wrong = CASE WHEN wrong + 1 >= ?1 THEN 0 ELSE wrong + 1 END
                 WHERE id = ?3",
                params![MAX_WRONG_PASSWORDS, until, device],
            )
            .map(|_| ())
            .map_err(db)
    }

    /// Who holds this session, as of now: a disabled person, a locked device
    /// or a changed role counts at once.
    pub fn caller(
        &self,
        session_key: &str,
        now: DateTime<Utc>,
    ) -> Result<Option<Caller>, HostError> {
        if !session_key.starts_with(SESSION_PREFIX) {
            return Ok(None);
        }
        let row = self
            .store
            .conn
            .query_row(
                "SELECT u.name, d.id FROM sessions s
                 JOIN users u ON u.id = s.user_id
                 JOIN devices d ON d.id = s.device_id
                 WHERE s.key_sha256 = ?1 AND s.expires_at > ?2
                   AND u.disabled = 0 AND d.approved = 1 AND d.locked = 0",
                params![hash(session_key), now.timestamp()],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
            )
            .optional()
            .map_err(db)?;
        let Some((name, device)) = row else {
            return Ok(None);
        };
        Ok(Some(Caller::new(self.store.get(&name)?, Some(device))))
    }

    pub fn sign_out(&mut self, session_key: &str) -> Result<(), HostError> {
        self.store
            .conn
            .execute(
                "DELETE FROM sessions WHERE key_sha256 = ?1",
                [hash(session_key)],
            )
            .map(|_| ())
            .map_err(db)
    }

    pub fn devices(&self) -> Result<Vec<Device>, HostError> {
        let mut stmt = self
            .store
            .conn
            .prepare(
                "SELECT d.id, u.name, d.name, d.approved, d.locked, d.created_at, d.last_seen
                 FROM devices d JOIN users u ON u.id = d.user_id ORDER BY d.id",
            )
            .map_err(db)?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Device {
                    id: r.get(0)?,
                    person: r.get(1)?,
                    name: r.get(2)?,
                    approved: r.get(3)?,
                    locked: r.get(4)?,
                    created_at: time(r.get(5)?),
                    last_seen: r.get::<_, Option<i64>>(6)?.map(time),
                })
            })
            .map_err(db)?;
        rows.map(|r| r.map_err(db)).collect()
    }

    fn change_device(&self, id: i64, sql: &str) -> Result<(), HostError> {
        match self.store.conn.execute(sql, [id]).map_err(db)? {
            0 => Err(HostError::Invalid(format!("no device {id}"))),
            _ => Ok(()),
        }
    }

    /// Let a waiting or locked device sign in.
    pub fn approve_device(&mut self, id: i64) -> Result<(), HostError> {
        self.change_device(
            id,
            "UPDATE devices SET approved = 1, locked = 0 WHERE id = ?1",
        )
    }

    /// Shut a device out and end its sessions.
    pub fn lock_device(&mut self, id: i64) -> Result<(), HostError> {
        self.change_keeping_an_owner(|tx| {
            tx.execute("DELETE FROM sessions WHERE device_id = ?1", [id])?;
            tx.execute("UPDATE devices SET locked = 1 WHERE id = ?1", [id])
        })
    }

    /// Disabling ends the person's sessions.
    pub fn set_disabled(&mut self, name: &str, disabled: bool) -> Result<(), HostError> {
        let user = self.store.get(name)?;
        self.change_keeping_an_owner(|tx| {
            if disabled {
                tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user.id])?;
            }
            tx.execute(
                "UPDATE users SET disabled = ?1 WHERE id = ?2",
                params![disabled, user.id],
            )
        })
    }

    pub fn set_role(&mut self, name: &str, role: Role) -> Result<(), HostError> {
        let user = self.person(name)?;
        self.change_keeping_an_owner(|tx| {
            tx.execute(
                "UPDATE users SET role = ?1 WHERE id = ?2",
                params![role.as_str(), user.id],
            )
        })
    }

    /// Undo the change when afterwards no owner can sign in: then nobody
    /// could approve a device or invite anyone.
    fn change_keeping_an_owner(
        &mut self,
        change: impl FnOnce(&Connection) -> rusqlite::Result<usize>,
    ) -> Result<(), HostError> {
        let tx = self.store.conn.transaction().map_err(db)?;
        let before = owners_who_can_sign_in(&tx)?;
        if change(&tx).map_err(db)? == 0 {
            return Err(HostError::Invalid(
                "there is no such device or person".into(),
            ));
        }
        if before > 0 && owners_who_can_sign_in(&tx)? == 0 {
            return Err(HostError::Invalid(
                "no other owner could sign in; first make someone else owner and approve their device"
                    .into(),
            ));
        }
        tx.commit().map_err(db)
    }

    pub fn set_app_role(&mut self, name: &str, role: &str) -> Result<(), HostError> {
        self.store.get(name)?;
        self.store
            .conn
            .execute(
                "UPDATE users SET app_role = ?1 WHERE name = ?2",
                params![role, name],
            )
            .map(|_| ())
            .map_err(db)
    }

    /// An AI agent: a token instead of a device and password, never an owner.
    pub fn create_agent(&mut self, name: &str, app_role: &str) -> Result<String, HostError> {
        let (_, token) = self.store.create(name, Role::Member, true)?;
        self.set_app_role(name, app_role)?;
        Ok(token)
    }
}
