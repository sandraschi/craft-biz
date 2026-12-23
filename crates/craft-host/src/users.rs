//! Users, roles and tokens, kept in a SQLite file of their own next to the
//! craft database. Only SHA-256 hashes of tokens are stored.

use crate::HostError;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;
use std::str::FromStr;

const TOKEN_PREFIX: &str = "ch_";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Member,
    Viewer,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Member => "member",
            Role::Viewer => "viewer",
        }
    }
}

impl FromStr for Role {
    type Err = HostError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "owner" => Ok(Role::Owner),
            "member" => Ok(Role::Member),
            "viewer" => Ok(Role::Viewer),
            other => Err(HostError::Invalid(format!(
                "role {other:?}: use owner, member or viewer"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub role: Role,
    pub disabled: bool,
    pub is_agent: bool,
    /// The craft's own role, as text this crate does not interpret. Empty for
    /// users made without one.
    pub app_role: String,
}

impl User {
    /// The history actor the craft records: `user:<name>` or `agent:<name>`.
    pub fn actor(&self) -> String {
        if self.is_agent {
            format!("agent:{}", self.name)
        } else {
            format!("user:{}", self.name)
        }
    }
}

pub struct UserStore {
    pub(crate) conn: Connection,
}

fn db(e: rusqlite::Error) -> HostError {
    HostError::Db(e.to_string())
}

pub(crate) fn hash(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}

pub(crate) fn random_hex<const N: usize>() -> Result<String, HostError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|e| HostError::Io(format!("random: {e}")))?;
    Ok(hex::encode(bytes))
}

fn new_token() -> Result<String, HostError> {
    Ok(format!("{TOKEN_PREFIX}{}", random_hex::<32>()?))
}

pub(crate) fn validate_name(name: &str) -> Result<(), HostError> {
    let ok = (1..=32).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"._-".contains(&b))
        && !name.starts_with('.');
    if ok {
        Ok(())
    } else {
        Err(HostError::Invalid(format!(
            "user name {name:?}: 1-32 characters from a-z, 0-9, '.', '_', '-'"
        )))
    }
}

type UserRow = (i64, String, String, bool, bool, String);

fn row_to_user(r: &rusqlite::Row<'_>) -> rusqlite::Result<UserRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
    ))
}

fn to_user(t: UserRow) -> Result<User, HostError> {
    Ok(User {
        id: t.0,
        name: t.1,
        role: t.2.parse()?,
        disabled: t.3,
        is_agent: t.4,
        app_role: t.5,
    })
}

/// Files made before the craft roles have no `app_role` column.
fn add_app_role(conn: &mut Connection) -> rusqlite::Result<()> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let there: i64 = tx.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('users') WHERE name = 'app_role'",
        [],
        |r| r.get(0),
    )?;
    if there == 0 {
        tx.execute_batch("ALTER TABLE users ADD COLUMN app_role TEXT NOT NULL DEFAULT ''")?;
    }
    tx.commit()
}

impl UserStore {
    pub fn open(path: &Path) -> Result<Self, HostError> {
        let mut conn = Connection::open(path).map_err(db)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE IF NOT EXISTS users (
                 id INTEGER PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE,
                 role TEXT NOT NULL CHECK (role IN ('owner','member','viewer')),
                 token_sha256 TEXT NOT NULL UNIQUE,
                 disabled INTEGER NOT NULL DEFAULT 0,
                 is_agent INTEGER NOT NULL DEFAULT 0,
                 created_at TEXT NOT NULL
             );",
        )
        .map_err(db)?;
        add_app_role(&mut conn).map_err(db)?;
        crate::people::create_tables(&conn).map_err(db)?;
        Ok(UserStore { conn })
    }

    pub fn is_empty(&self) -> Result<bool, HostError> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
            .map_err(db)?;
        Ok(n == 0)
    }

    /// Create a user. Returns the raw token: shown once, never stored.
    pub fn create(
        &mut self,
        name: &str,
        role: Role,
        is_agent: bool,
    ) -> Result<(User, String), HostError> {
        validate_name(name)?;
        let token = new_token()?;
        let now = chrono::Utc::now().to_rfc3339();
        self.conn
            .execute(
                "INSERT INTO users (name, role, token_sha256, is_agent, created_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, role.as_str(), hash(&token), is_agent, now],
            )
            .map_err(|e| match e {
                rusqlite::Error::SqliteFailure(f, _)
                    if f.code == rusqlite::ErrorCode::ConstraintViolation =>
                {
                    HostError::Invalid(format!("user {name:?} already exists"))
                }
                other => db(other),
            })?;
        let user = self.get(name)?;
        Ok((user, token))
    }

    pub(crate) fn get(&self, name: &str) -> Result<User, HostError> {
        self.find(name)?
            .ok_or_else(|| HostError::Invalid(format!("no user {name:?}")))
    }

    pub(crate) fn find(&self, name: &str) -> Result<Option<User>, HostError> {
        self.conn
            .query_row(
                "SELECT id, name, role, disabled, is_agent, app_role FROM users WHERE name = ?1",
                [name],
                row_to_user,
            )
            .optional()
            .map_err(db)?
            .map(to_user)
            .transpose()
    }

    /// The enabled user holding this token, if any.
    pub fn authenticate(&self, raw_token: &str) -> Result<Option<User>, HostError> {
        if !raw_token.starts_with(TOKEN_PREFIX) || raw_token.len() != 67 {
            return Ok(None);
        }
        let t = self
            .conn
            .query_row(
                "SELECT id, name, role, disabled, is_agent, app_role FROM users WHERE token_sha256 = ?1 AND disabled = 0",
                [hash(raw_token)],
                row_to_user,
            )
            .optional()
            .map_err(db)?;
        t.map(to_user).transpose()
    }

    pub fn rotate(&mut self, name: &str) -> Result<String, HostError> {
        self.get(name)?;
        let token = new_token()?;
        self.conn
            .execute(
                "UPDATE users SET token_sha256 = ?1 WHERE name = ?2",
                params![hash(&token), name],
            )
            .map_err(db)?;
        Ok(token)
    }

    fn other_active_owners(&self, name: &str) -> Result<i64, HostError> {
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM users WHERE role = 'owner' AND disabled = 0 AND name <> ?1",
                [name],
                |r| r.get(0),
            )
            .map_err(db)
    }

    fn guard_last_owner(&self, user: &User) -> Result<(), HostError> {
        if user.role == Role::Owner && !user.disabled && self.other_active_owners(&user.name)? == 0
        {
            return Err(HostError::Invalid(format!(
                "{} is the last owner; make someone else owner first",
                user.name
            )));
        }
        Ok(())
    }

    pub fn set_disabled(&mut self, name: &str, disabled: bool) -> Result<(), HostError> {
        let user = self.get(name)?;
        if disabled {
            self.guard_last_owner(&user)?;
        }
        self.conn
            .execute(
                "UPDATE users SET disabled = ?1 WHERE name = ?2",
                params![disabled, name],
            )
            .map_err(db)?;
        if disabled {
            self.conn
                .execute("DELETE FROM sessions WHERE user_id = ?1", [user.id])
                .map_err(db)?;
        }
        Ok(())
    }

    pub fn set_role(&mut self, name: &str, role: Role) -> Result<(), HostError> {
        let user = self.get(name)?;
        if role != Role::Owner {
            self.guard_last_owner(&user)?;
        }
        self.conn
            .execute(
                "UPDATE users SET role = ?1 WHERE name = ?2",
                params![role.as_str(), name],
            )
            .map_err(db)?;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<User>, HostError> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, role, disabled, is_agent, app_role FROM users ORDER BY name")
            .map_err(db)?;
        let rows = stmt.query_map([], row_to_user).map_err(db)?;
        rows.map(|r| r.map_err(db).and_then(to_user)).collect()
    }
}

#[cfg(test)]
#[allow(clippy::panic)]
mod tests {
    use super::*;
    use crate::HostError;

    fn store() -> (tempfile::TempDir, UserStore) {
        let dir = tempfile::tempdir().unwrap();
        let s = UserStore::open(&dir.path().join("users.db")).unwrap();
        (dir, s)
    }

    #[test]
    fn create_and_authenticate() {
        let (_d, mut s) = store();
        assert!(s.is_empty().unwrap());
        let (u, tok) = s.create("joe.mocky", Role::Owner, false).unwrap();
        assert!(tok.starts_with("ch_"));
        assert_eq!(tok.len(), 67);
        assert_eq!(s.authenticate(&tok).unwrap().map(|x| x.id), Some(u.id));
        let fake = format!("ch_{}", "0".repeat(64));
        assert!(s.authenticate(&fake).unwrap().is_none());
        assert!(!s.is_empty().unwrap());
    }

    #[test]
    fn raw_token_not_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("users.db");
        let tok = {
            let mut s = UserStore::open(&path).unwrap();
            s.create("joe.mocky", Role::Owner, false).unwrap().1
        };
        let bytes = std::fs::read(&path).unwrap();
        let raw = tok.trim_start_matches("ch_").as_bytes();
        assert!(!bytes.windows(raw.len()).any(|w| w == raw));
    }

    #[test]
    fn rotate_invalidates_old() {
        let (_d, mut s) = store();
        let (_, old) = s.create("joe.mocky", Role::Owner, false).unwrap();
        let new = s.rotate("joe.mocky").unwrap();
        assert!(s.authenticate(&old).unwrap().is_none());
        assert_eq!(
            s.authenticate(&new).unwrap().map(|u| u.name),
            Some("joe.mocky".into())
        );
    }

    #[test]
    fn disabled_cannot_authenticate() {
        let (_d, mut s) = store();
        s.create("joe.mocky", Role::Owner, false).unwrap();
        let (_, tok) = s.create("hannes", Role::Member, false).unwrap();
        s.set_disabled("hannes", true).unwrap();
        assert!(s.authenticate(&tok).unwrap().is_none());
        s.set_disabled("hannes", false).unwrap();
        assert!(s.authenticate(&tok).unwrap().is_some());
    }

    #[test]
    fn last_owner_protected() {
        let (_d, mut s) = store();
        s.create("joe.mocky", Role::Owner, false).unwrap();
        for r in [
            s.set_disabled("joe.mocky", true),
            s.set_role("joe.mocky", Role::Member),
        ] {
            match r {
                Err(HostError::Invalid(m)) => assert!(m.contains("last owner"), "{m}"),
                other => panic!("expected last owner error, got {other:?}"),
            }
        }
        s.create("hannes", Role::Owner, false).unwrap();
        assert!(s.set_role("joe.mocky", Role::Viewer).is_ok());
        assert_eq!(s.list().unwrap().len(), 2);
    }

    #[test]
    fn names_validated() {
        let (_d, mut s) = store();
        for bad in ["", "a b", "Joe", &"x".repeat(33), "../x"] {
            assert!(
                matches!(
                    s.create(bad, Role::Member, false),
                    Err(HostError::Invalid(_))
                ),
                "{bad:?} should be refused"
            );
        }
        assert!(
            s.create("bot-1.x_y", Role::Member, true)
                .unwrap()
                .0
                .is_agent
        );
        assert!(
            s.create("bot-1.x_y", Role::Member, true).is_err(),
            "duplicate name"
        );
    }

    #[test]
    fn role_parses_lowercase() {
        assert_eq!("viewer".parse::<Role>().unwrap(), Role::Viewer);
        assert!("admin".parse::<Role>().is_err());
        assert_eq!(Role::Member.as_str(), "member");
    }
}
