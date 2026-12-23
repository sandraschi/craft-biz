//! craft-host: share one craft database with a small team.
//!
//! One host process owns the craft's SQLite file and is its only writer. Team
//! members call the craft's own tools over HTTP (`POST /cmd`) with a per-user
//! token; roles decide what they may call. Crafts implement [`HostApp`], the
//! same shape as their MCP `ToolHost`.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod admin;
pub mod app;
pub mod client;
mod client_sign_in;
pub mod net;
mod password;
pub mod people;
mod people_admin;
pub mod server;
mod sign_in;
pub mod smoke;
pub mod tokens;
pub mod users;

pub use app::{conflict, parse_conflict, Conflict, HostApp};
pub use net::{check_bind, check_private_bind};
pub use server::{bootstrap_owner, serve, serve_people, HostConfig, ServerHandle};
pub use smoke::smoke;

/// Errors raised by the host itself (not by the craft's tools).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HostError {
    #[error("refused bind address: {0}")]
    Bind(String),
    #[error("io error: {0}")]
    Io(String),
    #[error("database error: {0}")]
    Db(String),
    #[error("not authenticated")]
    Auth,
    #[error("not allowed")]
    Forbidden,
    #[error("invalid: {0}")]
    Invalid(String),
}

impl From<std::io::Error> for HostError {
    fn from(e: std::io::Error) -> Self {
        HostError::Io(e.to_string())
    }
}
