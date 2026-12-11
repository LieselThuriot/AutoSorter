//! AniDB UDP API client.
//!
//! Note: the UDP API is plaintext (including the AUTH password). The optional `ENCRYPT`
//! command is intentionally not implemented.

pub mod client;
pub mod protocol;
pub mod rate_limit;

pub use client::{AniDbClient, AniDbConfig, AniDbTimings};
pub use protocol::{FileInfo, MyListAddOutcome};
pub use rate_limit::{RateLimitConfig, RateLimiter};

use thiserror::Error;

/// Error messages never contain credentials or session keys.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum AniDbError {
    #[error("AniDB login failed (wrong username or password)")]
    AuthFailed,
    #[error("banned by AniDB: {0}")]
    Banned(String),
    #[error("AniDB client version is outdated")]
    ClientOutdated,
    #[error("AniDB client is banned: {0}")]
    ClientBanned(String),
    #[error("AniDB rejected the request (illegal input or access denied)")]
    IllegalInput,
    #[error("AniDB access denied")]
    AccessDenied,
    #[error("AniDB did not recognise the command")]
    UnknownCommand,
    #[error("AniDB session could not be established")]
    InvalidSession,
    #[error("file not found on AniDB")]
    NotFound,
    #[error("AniDB did not respond in time")]
    Timeout,
    #[error("AniDB server error {code}: {message}")]
    Server { code: u16, message: String },
    #[error("unexpected AniDB response {code}: {message}")]
    Unexpected { code: u16, message: String },
    #[error("malformed AniDB response: {0}")]
    Parse(String),
    #[error("network error: {0}")]
    Io(String),
    #[error("AniDB username is not configured")]
    MissingUsername,
    #[error("AniDB password is not stored")]
    MissingPassword,
    #[error("credential storage error: {0}")]
    Secret(String),
    #[error("AniDB client has been shut down")]
    Shutdown,
}
