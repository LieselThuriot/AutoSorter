use serde::Serialize;

use crate::domain::media::ItemId;

pub const TREE_CHANGED: &str = "tree-changed";
pub const ITEM_PROGRESS: &str = "item-progress";
pub const APPLY_PROGRESS: &str = "apply-progress";
pub const ANIDB_LOGIN_REQUIRED: &str = "anidb-login-required";
pub const ANIDB_STATUS: &str = "anidb-status";
pub const MAL_STATUS: &str = "mal-status";
pub const OFFLINE_DB_STATUS: &str = "offline-db-status";
pub const NOTIFICATION: &str = "notification";

/// Destination for backend → UI events (Tauri in the app, a recorder in tests).
pub trait EventSink: Send + Sync {
    fn emit(&self, event: &'static str, payload: serde_json::Value);
}

pub fn emit<T: Serialize>(sink: &dyn EventSink, event: &'static str, payload: &T) {
    match serde_json::to_value(payload) {
        Ok(v) => sink.emit(event, v),
        Err(e) => tracing::error!(event, error = %e, "failed to serialize event payload"),
    }
}

#[derive(Debug, Default)]
pub struct NullSink;

impl EventSink for NullSink {
    fn emit(&self, _: &'static str, _: serde_json::Value) {}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Hashing,
    Copying,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemProgress {
    pub id: ItemId,
    pub phase: Phase,
    /// 0.0 ..= 1.0
    pub progress: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyProgress {
    pub done: usize,
    pub total: usize,
    pub current: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LoginRequiredReason {
    MissingCredentials,
    AuthFailed,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequired {
    pub reason: LoginRequiredReason,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Level {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub level: Level,
    pub message: String,
}
