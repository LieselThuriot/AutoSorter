//! Thin Tauri command wrappers over [`AppState`].

use std::sync::Arc;

use tauri::State;

use super::error::CommandError;
use super::mover::ApplyResult;
use super::service::{
    AddSummary, ChangeTypeParams, CredentialsStatus, LoginResult, MalStatusInfo, MyListResult,
    PlanPreview, RenameScope,
};
use super::state::{AniDbStatus, AppState, OfflineDbStatus};
use super::tree::TreeSnapshot;
use crate::domain::media::{ItemId, TargetKind};
use crate::settings::Settings;

type Cmd<T> = Result<T, CommandError>;
type App<'a> = State<'a, Arc<AppState>>;

#[tauri::command]
pub fn ping() -> &'static str {
    "pong"
}

#[tauri::command]
pub async fn add_paths(state: App<'_>, paths: Vec<String>) -> Cmd<AddSummary> {
    state.add_paths(paths).await
}

#[tauri::command]
pub async fn remove_items(state: App<'_>, ids: Vec<ItemId>) -> Cmd<usize> {
    Ok(state.remove_items(&ids))
}

#[tauri::command]
pub async fn clear_done(state: App<'_>) -> Cmd<usize> {
    Ok(state.clear_done())
}

#[tauri::command]
pub async fn change_type(
    state: App<'_>,
    ids: Vec<ItemId>,
    target: TargetKind,
    params: Option<ChangeTypeParams>,
) -> Cmd<()> {
    state.change_type(&ids, target, &params.unwrap_or_default())
}

#[tauri::command]
pub async fn rename(
    state: App<'_>,
    id: ItemId,
    name: String,
    scope: Option<RenameScope>,
) -> Cmd<()> {
    state.rename(id, &name, scope.unwrap_or_default())
}

#[tauri::command]
pub async fn attach_subtitles(state: App<'_>, id: ItemId, paths: Vec<String>) -> Cmd<AddSummary> {
    let state = Arc::clone(&state);
    tokio::task::spawn_blocking(move || state.attach_subtitle_paths(id, &paths)).await?
}

#[tauri::command]
pub async fn detach_subtitle(state: App<'_>, id: ItemId, subtitle_path: String) -> Cmd<()> {
    state.detach_subtitle(id, &subtitle_path)
}

#[tauri::command]
pub async fn retry_lookup(state: App<'_>, ids: Vec<ItemId>) -> Cmd<usize> {
    Ok(state.retry_lookup(&ids))
}

#[tauri::command]
pub async fn get_tree(state: App<'_>) -> Cmd<TreeSnapshot> {
    let state = Arc::clone(&state);
    Ok(tokio::task::spawn_blocking(move || state.get_tree()).await?)
}

#[tauri::command]
pub async fn preview_plan(state: App<'_>, ids: Option<Vec<ItemId>>) -> Cmd<PlanPreview> {
    let state = Arc::clone(&state);
    Ok(tokio::task::spawn_blocking(move || state.preview_plan(ids.as_deref())).await?)
}

#[tauri::command]
pub async fn apply(state: App<'_>, ids: Option<Vec<ItemId>>) -> Cmd<ApplyResult> {
    state.apply(ids).await
}

#[tauri::command]
pub async fn cancel(state: App<'_>, ids: Option<Vec<ItemId>>) -> Cmd<usize> {
    Ok(state.cancel(ids.as_deref()))
}

#[tauri::command]
pub async fn get_settings(state: App<'_>) -> Cmd<Settings> {
    Ok(state.settings())
}

#[tauri::command]
pub async fn save_settings(state: App<'_>, settings: Settings) -> Cmd<Settings> {
    state.save_settings(settings).await
}

#[tauri::command]
pub async fn anidb_login(
    state: App<'_>,
    username: String,
    password: String,
    remember: bool,
) -> Cmd<LoginResult> {
    state.anidb_login(username, password, remember).await
}

#[tauri::command]
pub async fn anidb_logout(state: App<'_>) -> Cmd<AniDbStatus> {
    Ok(state.anidb_logout().await)
}

#[tauri::command]
pub async fn anidb_status(state: App<'_>) -> Cmd<AniDbStatus> {
    Ok(state.anidb_status())
}

#[tauri::command]
pub async fn mal_login(state: App<'_>) -> Cmd<MalStatusInfo> {
    state.mal_login().await
}

#[tauri::command]
pub async fn mal_cancel_login(state: App<'_>) -> Cmd<bool> {
    Ok(state.mal_cancel_login())
}

#[tauri::command]
pub async fn mal_logout(state: App<'_>) -> Cmd<MalStatusInfo> {
    Ok(state.mal_logout().await)
}

#[tauri::command]
pub async fn mal_status(state: App<'_>) -> Cmd<MalStatusInfo> {
    Ok(state.mal_status().await)
}

#[tauri::command]
pub async fn credentials_status(state: App<'_>) -> Cmd<CredentialsStatus> {
    Ok(state.credentials_status().await)
}

#[tauri::command]
pub async fn offline_db_status(state: App<'_>) -> Cmd<OfflineDbStatus> {
    Ok(state.offline_db_status())
}

#[tauri::command]
pub async fn update_offline_db(state: App<'_>) -> Cmd<OfflineDbStatus> {
    state.update_offline_db().await
}

#[tauri::command]
pub async fn mylist_add(state: App<'_>, ids: Vec<ItemId>, watched: bool) -> Cmd<MyListResult> {
    Ok(state.mylist_add(&ids, watched).await)
}
