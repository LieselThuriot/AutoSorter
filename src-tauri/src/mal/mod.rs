//! MyAnimeList API v2 client with OAuth2 (authorization code + plain PKCE).

pub mod api;
pub mod oauth;

#[cfg(test)]
mod test_server;

pub use api::{status_for_episode, AnimeStatus, MalClient, MalStatus, MyListStatus};
pub use oauth::{OAuthConfig, Token, UrlOpener};

use thiserror::Error;

/// Error messages never contain tokens or authorization codes.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum MalError {
    #[error("MyAnimeList authorization is required")]
    NotAuthenticated,
    #[error("MyAnimeList authorization expired, please log in again")]
    ReauthRequired,
    #[error("MyAnimeList login was denied: {0}")]
    AuthorizationDenied(String),
    #[error("MyAnimeList login response did not match the request (state mismatch)")]
    StateMismatch,
    #[error("timed out waiting for MyAnimeList login")]
    CallbackTimeout,
    #[error("MyAnimeList login was cancelled")]
    Cancelled,
    #[error("could not open the browser: {0}")]
    Opener(String),
    #[error("MyAnimeList request failed with status {status}: {message}")]
    Status { status: u16, message: String },
    #[error("network error: {0}")]
    Http(String),
    #[error("i/o error: {0}")]
    Io(String),
    #[error("unexpected MyAnimeList response: {0}")]
    Parse(String),
}

impl From<reqwest::Error> for MalError {
    fn from(e: reqwest::Error) -> Self {
        MalError::Http(e.without_url().to_string())
    }
}
