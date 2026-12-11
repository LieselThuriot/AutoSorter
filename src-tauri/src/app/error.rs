use serde::Serialize;

use crate::anidb::AniDbError;
use crate::domain::media::ItemId;
use crate::mal::MalError;
use crate::offline_db::OfflineDbError;
use crate::settings::{FieldError, SettingsError};

/// Error returned by every command. Messages never contain secrets.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<FieldError>,
}

impl CommandError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            fields: Vec::new(),
        }
    }

    pub fn not_found(id: ItemId) -> Self {
        Self::new("notFound", format!("item {id} does not exist"))
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new("invalidArgument", message)
    }

    pub fn validation(fields: Vec<FieldError>) -> Self {
        Self {
            code: "validation".into(),
            message: "settings are invalid".into(),
            fields,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("internal", message)
    }
}

impl std::fmt::Display for CommandError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for CommandError {}

impl From<AniDbError> for CommandError {
    fn from(e: AniDbError) -> Self {
        let code = match e {
            AniDbError::AuthFailed => "anidbAuthFailed",
            AniDbError::MissingUsername | AniDbError::MissingPassword => "anidbMissingCredentials",
            AniDbError::Banned(_) | AniDbError::ClientBanned(_) => "anidbBanned",
            AniDbError::Timeout | AniDbError::Io(_) => "anidbNetwork",
            _ => "anidb",
        };
        Self::new(code, e.to_string())
    }
}

impl From<MalError> for CommandError {
    fn from(e: MalError) -> Self {
        let code = match e {
            MalError::Cancelled => "malCancelled",
            MalError::NotAuthenticated | MalError::ReauthRequired => "malNotAuthenticated",
            MalError::CallbackTimeout => "malTimeout",
            _ => "mal",
        };
        Self::new(code, e.to_string())
    }
}

impl From<SettingsError> for CommandError {
    fn from(e: SettingsError) -> Self {
        Self::new("settings", e.to_string())
    }
}

impl From<OfflineDbError> for CommandError {
    fn from(e: OfflineDbError) -> Self {
        Self::new("offlineDb", e.to_string())
    }
}

impl From<tokio::task::JoinError> for CommandError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::internal(format!("background task failed: {e}"))
    }
}
