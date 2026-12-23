//! Password rules and hashing (scrypt).

use crate::HostError;

pub const MIN_PASSWORD_CHARS: usize = 12;
const MAX_PASSWORD_BYTES: usize = 1024;

/// A salted password hash. The cost is fixed: 64 MiB, twice.
pub(crate) struct PasswordHash {
    pub(crate) salt: Vec<u8>,
    pub(crate) hash: Vec<u8>,
}

impl PasswordHash {
    fn compute(password: &str, salt: &[u8]) -> Result<Vec<u8>, HostError> {
        // A longer one can match nothing, since none that long can be set.
        let bytes = password.as_bytes();
        let bytes = &bytes[..bytes.len().min(MAX_PASSWORD_BYTES + 1)];
        let failed = |_| HostError::Invalid("password hashing failed".into());
        let cost =
            scrypt::Params::new(16, 8, 2).map_err(|_| HostError::Invalid("scrypt cost".into()))?;
        let mut out = vec![0u8; 32];
        scrypt::scrypt(bytes, salt, &cost, &mut out).map_err(failed)?;
        Ok(out)
    }

    pub(crate) fn new(password: &str) -> Result<Self, HostError> {
        let mut salt = vec![0u8; 16];
        getrandom::fill(&mut salt).map_err(|e| HostError::Io(format!("random: {e}")))?;
        let hash = Self::compute(password, &salt)?;
        Ok(PasswordHash { salt, hash })
    }

    /// Never matches, and takes as long as a real one.
    pub(crate) fn nobody() -> Self {
        PasswordHash {
            salt: vec![0; 16],
            hash: Vec::new(),
        }
    }

    pub(crate) fn matches(&self, password: &str) -> Result<bool, HostError> {
        let got = Self::compute(password, &self.salt)?;
        let differing = got
            .iter()
            .zip(&self.hash)
            .fold(0u8, |acc, (a, b)| acc | (a ^ b));
        Ok(got.len() == self.hash.len() && differing == 0)
    }
}

pub(crate) fn check_new_password(password: &str) -> Result<(), HostError> {
    if password.chars().count() < MIN_PASSWORD_CHARS || password.len() > MAX_PASSWORD_BYTES {
        return Err(HostError::Invalid(format!(
            "the password needs at least {MIN_PASSWORD_CHARS} characters"
        )));
    }
    Ok(())
}
