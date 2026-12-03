//! Client-side token storage in the OS credential store (Windows Credential
//! Manager). One entry per craft and host URL; the raw token never touches a
//! settings file.

use crate::HostError;

const SERVICE_PREFIX: &str = "craft-host";

fn service(app: &str) -> String {
    format!("{SERVICE_PREFIX}:{app}")
}

#[cfg(windows)]
fn ensure_store() -> Result<(), HostError> {
    static INIT: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    INIT.get_or_init(|| {
        let store = windows_native_keyring_store::Store::new().map_err(|e| e.to_string())?;
        keyring_core::set_default_store(store);
        Ok(())
    })
    .clone()
    .map_err(HostError::Io)
}

#[cfg(not(windows))]
fn ensure_store() -> Result<(), HostError> {
    Err(HostError::Invalid(
        "token storage is only wired for Windows Credential Manager".into(),
    ))
}

fn entry(app: &str, server_url: &str) -> Result<keyring_core::Entry, HostError> {
    ensure_store()?;
    keyring_core::Entry::new(&service(app), server_url).map_err(|e| HostError::Io(e.to_string()))
}

pub fn save_token(app: &str, server_url: &str, token: &str) -> Result<(), HostError> {
    entry(app, server_url)?
        .set_password(token)
        .map_err(|e| HostError::Io(e.to_string()))
}

pub fn load_token(app: &str, server_url: &str) -> Result<Option<String>, HostError> {
    match entry(app, server_url)?.get_password() {
        Ok(t) => Ok(Some(t)),
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(e) => Err(HostError::Io(e.to_string())),
    }
}

pub fn delete_token(app: &str, server_url: &str) -> Result<(), HostError> {
    match entry(app, server_url)?.delete_credential() {
        Ok(()) | Err(keyring_core::Error::NoEntry) => Ok(()),
        Err(e) => Err(HostError::Io(e.to_string())),
    }
}
