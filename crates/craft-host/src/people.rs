//! Sign-in for people: one-time invitations, approved devices, passwords and
//! sessions that end. Kept in the users database next to [`UserStore`].
//!
//! Signing in takes the password and the key of a device an owner approved.
//! The database holds scrypt hashes of passwords and SHA-256 hashes of the
//! random keys and codes, never the secrets themselves.
//!
//! Hashing a password takes a fraction of a second on purpose. The `begin_*`
//! and `finish_*` steps let the server do it without holding the store.

use crate::users::{hash, random_hex, validate_name, Role, User, UserStore};
use crate::HostError;
use chrono::{DateTime, Duration, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

/// Prefix of a session key, the bearer token of a signed-in person.
pub const SESSION_PREFIX: &str = "cs_";
const DEVICE_PREFIX: &str = "cd_";

pub const MIN_PASSWORD_CHARS: usize = 12;
const MAX_PASSWORD_BYTES: usize = 1024;
const MAX_DEVICE_NAME_CHARS: usize = 64;
const INVITATION_HOURS: i64 = 24;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A new person.
    Person,
    /// A new password for a person.
    Reset,
    /// One more device; the person's password is needed as well.
    Device,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::Person => "person",
            Kind::Reset => "reset",
            Kind::Device => "device",
        }
    }
}

fn db(e: rusqlite::Error) -> HostError {
    HostError::Db(e.to_string())
}

fn time(secs: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(secs, 0).unwrap_or(DateTime::UNIX_EPOCH)
}

pub(crate) fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS invitations (
             code_sha256 TEXT PRIMARY KEY,
             kind TEXT NOT NULL CHECK (kind IN ('person','reset','device')),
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

/// A salted password hash. The cost is fixed: 64 MiB, twice.
#[derive(Clone)]
struct PasswordHash {
    salt: Vec<u8>,
    hash: Vec<u8>,
}

impl PasswordHash {
    fn compute(password: &str, salt: &[u8]) -> Result<Vec<u8>, HostError> {
        let failed = |_| HostError::Invalid("password hashing failed".into());
        let cost =
            scrypt::Params::new(16, 8, 2).map_err(|_| HostError::Invalid("scrypt cost".into()))?;
        let mut out = vec![0u8; 32];
        scrypt::scrypt(password.as_bytes(), salt, &cost, &mut out).map_err(failed)?;
        Ok(out)
    }

    fn new(password: &str) -> Result<Self, HostError> {
        let mut salt = vec![0u8; 16];
        getrandom::fill(&mut salt).map_err(|e| HostError::Io(format!("random: {e}")))?;
        let hash = Self::compute(password, &salt)?;
        Ok(PasswordHash { salt, hash })
    }

    /// Never matches, and takes as long as a real one.
    fn nobody() -> Self {
        PasswordHash {
            salt: vec![0; 16],
            hash: Vec::new(),
        }
    }

    fn matches(&self, password: &str) -> Result<bool, HostError> {
        let got = Self::compute(password, &self.salt)?;
        let differing = got
            .iter()
            .zip(&self.hash)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        Ok(got.len() == self.hash.len() && differing == 0)
    }
}

/// A code as typed: spaces, dashes and capitals do not matter.
fn normalise_code(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn check_new_password(password: &str) -> Result<(), HostError> {
    if password.chars().count() < MIN_PASSWORD_CHARS || password.len() > MAX_PASSWORD_BYTES {
        return Err(HostError::Invalid(format!(
            "the password needs at least {MIN_PASSWORD_CHARS} characters"
        )));
    }
    Ok(())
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
    New(Vec<u8>, Vec<u8>),
    Known(bool),
}

impl JoinAttempt {
    /// The slow part: hash the new password or check the existing one.
    pub(crate) fn work(&self, password: &str) -> Result<JoinProof, HostError> {
        match &self.current {
            Some(current) => Ok(JoinProof::Known(current.matches(password)?)),
            None => PasswordHash::new(password).map(|p| JoinProof::New(p.salt, p.hash)),
        }
    }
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
        // An over-long password is hashed like any other, cut short: it can
        // match nothing, because none that long can be set.
        let mut end = password.len().min(MAX_PASSWORD_BYTES + 1);
        while !password.is_char_boundary(end) {
            end -= 1;
        }
        Ok(self.password.matches(&password[..end])?)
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
        if inv.kind == Kind::Person {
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
                "SELECT id, role, disabled FROM users WHERE name = ?1",
                [&inv.name],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(db)?;
        if disabled {
            return Err(HostError::Auth);
        }
        if let JoinProof::New(salt, hash) = proof {
            tx.execute(
                "INSERT OR REPLACE INTO passwords (user_id, salt, hash) VALUES (?1, ?2, ?3)",
                params![user_id, salt, hash],
            )
            .map_err(db)?;
            tx.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])
                .map_err(db)?;
        }
        // The first owner has nobody who could approve the device.
        let owners_with_device: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM devices d JOIN users u ON u.id = d.user_id
                 WHERE u.role = 'owner' AND u.disabled = 0 AND d.approved = 1 AND d.locked = 0",
                [],
                |r| r.get(0),
            )
            .map_err(db)?;
        let approved = role == Role::Owner.as_str() && owners_with_device == 0;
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
        tx.execute(
            "INSERT INTO sessions (key_sha256, user_id, device_id, expires_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![hash(&key), device.user_id, device.id, expires.timestamp()],
        )
        .map_err(db)?;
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
        self.change_device(id, "UPDATE devices SET locked = 1 WHERE id = ?1")?;
        self.store
            .conn
            .execute("DELETE FROM sessions WHERE device_id = ?1", [id])
            .map(|_| ())
            .map_err(db)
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
