//! Session-level operations behind the Tauri commands.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use super::error::CommandError;
use super::events::{self, Level};
use super::mover::describe_issue;
use super::scan::{canonical, scan_paths, PathError};
use super::state::{
    lock, AniDbConnState, AniDbStatus, AppState, ItemEntry, OfflineDbStatus, ProcessingStatus,
};
use super::tree::{anime_group_name, can_rename, group_key, is_actionable};
use crate::domain::classify::{classify, file_type, FileType};
use crate::domain::media::{
    change_kind, ChangeKindParams, ItemId, MediaItem, MediaKind, TargetKind,
};
use crate::domain::plan::{PlanIssue, SubtitleMove};
use crate::domain::subtitle::{attach_subtitles, SubtitleFile, VideoRef, UNDETERMINED};
use crate::domain::{file_stem, path_key};
use crate::secrets::SecretKey;
use crate::settings::Settings;

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddSummary {
    /// Videos added.
    pub added: usize,
    pub subtitles_attached: usize,
    /// Subtitles with no matching video (not added).
    pub unattached_subtitles: Vec<PathBuf>,
    pub skipped_unsupported: usize,
    /// Subtitles not in the preferred subtitle languages (not added).
    pub skipped_subtitle_languages: usize,
    pub duplicates: usize,
    pub errors: Vec<PathError>,
}

/// What a rename applies to: the item's group (show) or the single item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RenameScope {
    Item,
    #[default]
    Group,
}

/// Parameters for `change_type`; `show`/`title` both set the name.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeTypeParams {
    pub show: Option<String>,
    pub title: Option<String>,
    pub season: Option<u32>,
    /// TV: "3", "3,4" or "3-5"; anime: kept as written ("01", "S1").
    pub episode: Option<String>,
    pub year: Option<u16>,
}

impl ChangeTypeParams {
    fn to_domain(&self, target: TargetKind) -> Result<ChangeKindParams, CommandError> {
        let episodes = match (&self.episode, target) {
            (Some(ep), TargetKind::TvEpisode) if !ep.trim().is_empty() => {
                Some(parse_episode_list(ep)?)
            }
            _ => None,
        };
        Ok(ChangeKindParams {
            name: self.show.clone().or_else(|| self.title.clone()),
            season: self.season,
            episodes,
            episode: self
                .episode
                .clone()
                .filter(|_| target == TargetKind::AnimeEpisode),
            year: self.year,
        })
    }
}

fn parse_episode_list(s: &str) -> Result<Vec<u32>, CommandError> {
    let bad = || CommandError::invalid(format!("invalid episode list '{s}'"));
    let mut out = Vec::new();
    for part in s.split(',') {
        let part = part.trim();
        if let Some((a, b)) = part.split_once('-') {
            let a: u32 = a.trim().parse().map_err(|_| bad())?;
            let b: u32 = b.trim().parse().map_err(|_| bad())?;
            if b < a || b - a > 100 {
                return Err(bad());
            }
            out.extend(a..=b);
        } else {
            out.push(part.parse().map_err(|_| bad())?);
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub item_id: ItemId,
    pub label: String,
    pub status: ProcessingStatus,
    pub source: PathBuf,
    pub destination: Option<PathBuf>,
    pub subtitle_moves: Vec<SubtitleMove>,
    pub dropped_subtitles: Vec<PathBuf>,
    pub issues: Vec<PlanIssue>,
    /// Human-readable issue descriptions.
    pub issue_messages: Vec<String>,
    pub will_apply: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanPreview {
    pub entries: Vec<PlanEntry>,
    pub actionable: usize,
    pub blocked: usize,
    pub copy_files: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MalStatusInfo {
    pub enabled: bool,
    pub connected: bool,
    pub logging_in: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CredentialsStatus {
    pub keyring_available: bool,
    pub anidb_saved: bool,
    pub mal_connected: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginResult {
    pub status: AniDbStatus,
    /// False when the password could only be kept for this session.
    pub remembered: bool,
    pub requeued: usize,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MyListResult {
    pub added: usize,
    pub failed: Vec<super::mover::ItemOutcome>,
}

impl AppState {
    // ---- Items ----

    pub async fn add_paths(&self, paths: Vec<String>) -> Result<AddSummary, CommandError> {
        let preferred = self.settings().preferred_subtitle_languages;
        let paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let scan = tokio::task::spawn_blocking(move || scan_paths(&paths)).await?;
        let mut summary = AddSummary {
            skipped_unsupported: scan.unsupported,
            errors: scan.errors,
            ..Default::default()
        };
        let mut new_ids = Vec::new();
        {
            let mut session = self.session();
            let mut seen = std::collections::HashSet::new();
            for video in scan.videos {
                let key = path_key(&video);
                if session.contains_path_key(&key) || !seen.insert(key) {
                    summary.duplicates += 1;
                    continue;
                }
                let id = self.ids.next_id();
                let kind = classify(&video).kind;
                session
                    .items
                    .insert(id, ItemEntry::new(MediaItem::new(id, video, kind)));
                new_ids.push(id);
            }
            let mut subs = Vec::new();
            for (path, size) in scan.subtitles {
                let key = path_key(&path);
                if session.contains_path_key(&key) || !seen.insert(key) {
                    summary.duplicates += 1;
                    continue;
                }
                let sub = SubtitleFile::new(path, size);
                if !sub.is_preferred(&preferred) {
                    summary.skipped_subtitle_languages += 1;
                    continue;
                }
                subs.push(sub);
            }
            let attachment = {
                let videos: Vec<VideoRef<'_>> = session
                    .items
                    .values()
                    .filter(|e| e.status != ProcessingStatus::Done)
                    .map(|e| VideoRef {
                        id: e.item.id,
                        path: &e.item.path,
                    })
                    .collect();
                attach_subtitles(&videos, subs)
            };
            let strict_und = preferred
                .iter()
                .any(|l| l.eq_ignore_ascii_case(UNDETERMINED));
            let mut attached = 0;
            for (id, sub) in attachment.attached {
                if let Some(e) = session.items.get_mut(&id) {
                    if strict_und
                        && sub.unknown_language
                        && !sub.matches_video_stem(&file_stem(&e.item.path))
                    {
                        summary.skipped_subtitle_languages += 1;
                        continue;
                    }
                    e.item.subtitles.push(sub);
                    attached += 1;
                }
            }
            summary.subtitles_attached = attached;
            let mut unattached = Vec::new();
            for sub in attachment.unattached {
                if strict_und && sub.unknown_language {
                    summary.skipped_subtitle_languages += 1;
                } else {
                    unattached.push(sub.path);
                }
            }
            summary.unattached_subtitles = unattached;
        }
        summary.added = new_ids.len();
        tracing::info!(
            added = summary.added,
            unsupported = summary.skipped_unsupported,
            duplicates = summary.duplicates,
            errors = summary.errors.len(),
            "paths added"
        );
        self.start_new(&new_ids);
        self.tree_changed();
        Ok(summary)
    }

    pub fn remove_items(&self, ids: &[ItemId]) -> usize {
        let n = {
            let mut session = self.session();
            ids.iter()
                .filter_map(|id| session.items.remove(id))
                .map(|mut e| e.invalidate())
                .count()
        };
        self.tree_changed();
        n
    }

    pub fn clear_done(&self) -> usize {
        let n = {
            let mut session = self.session();
            let before = session.items.len();
            session
                .items
                .retain(|_, e| e.status != ProcessingStatus::Done);
            before - session.items.len()
        };
        self.tree_changed();
        n
    }

    pub fn change_type(
        &self,
        ids: &[ItemId],
        target: TargetKind,
        params: &ChangeTypeParams,
    ) -> Result<(), CommandError> {
        let domain_params = params.to_domain(target)?;
        let mut requeue = Vec::new();
        {
            let mut session = self.session();
            for id in ids {
                let entry = session.items.get(id).ok_or(CommandError::not_found(*id))?;
                if matches!(
                    entry.status,
                    ProcessingStatus::Moving | ProcessingStatus::Done
                ) {
                    return Err(CommandError::new(
                        "invalidState",
                        format!("item {id} has already been moved"),
                    ));
                }
            }
            for id in ids {
                let Some(entry) = session.items.get_mut(id) else {
                    continue;
                };
                entry.invalidate();
                change_kind(&mut entry.item, target, domain_params.clone());
                entry.anidb = None;
                entry.extras = None;
                entry.added_to_mylist = false;
                entry.mal_updated = false;
                entry.status = if target.is_anime() {
                    requeue.push(*id);
                    ProcessingStatus::needs_anidb(
                        super::state::AniDbReason::Error,
                        "Pending lookup",
                    )
                } else {
                    ProcessingStatus::Ready
                };
            }
        }
        self.enqueue(&requeue);
        self.tree_changed();
        Ok(())
    }

    /// Renames a TV show (all its episodes), a movie title, or an anime show/movie that has
    /// no AniDB data (legacy `CanUpdateName`). With [`RenameScope::Item`] on a TV episode only
    /// that episode's file name is changed (legacy `TvShowEpisode.ReadableName`).
    pub fn rename(&self, id: ItemId, name: &str, scope: RenameScope) -> Result<(), CommandError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(CommandError::invalid("name must not be empty"));
        }
        let mut touched = Vec::new();
        {
            let mut session = self.session();
            let entry = session
                .items
                .get_mut(&id)
                .ok_or(CommandError::not_found(id))?;
            if !can_rename(entry) {
                return Err(CommandError::new(
                    "notRenamable",
                    "this item's name comes from AniDB or it has already been moved",
                ));
            }
            if scope == RenameScope::Item && matches!(entry.item.kind, MediaKind::TvEpisode { .. })
            {
                if entry.status == ProcessingStatus::Moving {
                    return Err(CommandError::new("invalidState", "item is being moved"));
                }
                entry.item.custom_stem = Some(name.to_string());
                drop(session);
                self.tree_changed();
                return Ok(());
            }
            let entry = &*entry;
            let kind = entry.item.kind.clone();
            let group = match &kind {
                MediaKind::AnimeEpisode { .. } => Some(group_key(&anime_group_name(entry))),
                MediaKind::TvEpisode { show, .. } => Some(group_key(show)),
                _ => None,
            };
            for e in session.items.values_mut() {
                let same = match (&kind, &e.item.kind) {
                    (MediaKind::TvEpisode { .. }, MediaKind::TvEpisode { show, .. }) => {
                        group.as_deref() == Some(group_key(show).as_str())
                    }
                    (MediaKind::AnimeEpisode { .. }, MediaKind::AnimeEpisode { .. }) => {
                        can_rename(e)
                            && group.as_deref() == Some(group_key(&anime_group_name(e)).as_str())
                    }
                    _ => e.item.id == id,
                };
                if !same
                    || e.status == ProcessingStatus::Done
                    || e.status == ProcessingStatus::Moving
                {
                    continue;
                }
                match &mut e.item.kind {
                    MediaKind::TvEpisode { show, .. } | MediaKind::AnimeEpisode { show, .. } => {
                        *show = name.to_string()
                    }
                    MediaKind::Movie { title, .. } | MediaKind::AnimeMovie { title } => {
                        *title = name.to_string()
                    }
                }
                e.item.display_name = e.item.kind.display_name();
                touched.push(e.item.id);
            }
        }
        for id in touched {
            self.enrich_item(id);
        }
        self.tree_changed();
        Ok(())
    }

    pub fn attach_subtitle_paths(
        &self,
        id: ItemId,
        paths: &[String],
    ) -> Result<AddSummary, CommandError> {
        let mut summary = AddSummary::default();
        let preferred = self.settings().preferred_subtitle_languages;
        let mut subs = Vec::new();
        for raw in paths {
            let raw = PathBuf::from(raw);
            let path = match canonical(&raw) {
                Ok(p) => p,
                Err(e) => {
                    summary.errors.push(PathError {
                        path: raw,
                        message: e.to_string(),
                    });
                    continue;
                }
            };
            if file_type(&path) != FileType::Subtitle {
                summary.skipped_unsupported += 1;
                continue;
            }
            match std::fs::metadata(&path) {
                Ok(m) if m.is_file() => {
                    let sub = SubtitleFile::new(path, m.len());
                    if sub.is_preferred(&preferred) {
                        subs.push(sub);
                    } else {
                        summary.skipped_subtitle_languages += 1;
                    }
                }
                Ok(_) => summary.skipped_unsupported += 1,
                Err(e) => summary.errors.push(PathError {
                    path,
                    message: e.to_string(),
                }),
            }
        }
        {
            let mut session = self.session();
            let entry = session.items.get(&id).ok_or(CommandError::not_found(id))?;
            if entry.status == ProcessingStatus::Done || entry.status == ProcessingStatus::Moving {
                return Err(CommandError::new(
                    "invalidState",
                    "item has already been moved",
                ));
            }
            for sub in subs {
                let key = path_key(&sub.path);
                if session.items.contains_key(&id)
                    && session.items[&id]
                        .item
                        .subtitles
                        .iter()
                        .any(|s| path_key(&s.path) == key)
                {
                    summary.duplicates += 1;
                    continue;
                }
                if session
                    .items
                    .values()
                    .any(|e| path_key(&e.item.path) == key)
                {
                    summary.duplicates += 1;
                    continue;
                }
                // A subtitle belongs to one video: detach it from any other item.
                for e in session.items.values_mut() {
                    e.item.subtitles.retain(|s| path_key(&s.path) != key);
                }
                if let Some(e) = session.items.get_mut(&id) {
                    e.item.subtitles.push(sub);
                    summary.subtitles_attached += 1;
                }
            }
        }
        self.tree_changed();
        Ok(summary)
    }

    pub fn detach_subtitle(&self, id: ItemId, subtitle_path: &str) -> Result<(), CommandError> {
        let key = path_key(Path::new(subtitle_path));
        {
            let mut session = self.session();
            let entry = session
                .items
                .get_mut(&id)
                .ok_or(CommandError::not_found(id))?;
            let before = entry.item.subtitles.len();
            entry.item.subtitles.retain(|s| path_key(&s.path) != key);
            if entry.item.subtitles.len() == before {
                return Err(CommandError::invalid(
                    "subtitle is not attached to this item",
                ));
            }
        }
        self.tree_changed();
        Ok(())
    }

    pub fn retry_lookup(&self, ids: &[ItemId]) -> usize {
        self.reset_anidb_block();
        self.enqueue(ids)
    }

    /// Plans every pending item (so cross-item conflicts are found) but reports only `ids`
    /// (or everything when `None`).
    pub fn preview_plan(&self, ids: Option<&[ItemId]>) -> PlanPreview {
        let (entries, planned) = self.snapshot_with_plan();
        let mut preview = PlanPreview {
            entries: Vec::new(),
            actionable: 0,
            blocked: 0,
            copy_files: self.settings().copy_files,
        };
        for p in planned {
            if ids.is_some_and(|ids| !ids.contains(&p.item_id)) {
                continue;
            }
            let Some(e) = entries.iter().find(|e| e.item.id == p.item_id) else {
                continue;
            };
            let will_apply = is_actionable(e, Some(&p));
            if will_apply {
                preview.actionable += 1;
            } else {
                preview.blocked += 1;
            }
            preview.entries.push(PlanEntry {
                item_id: p.item_id,
                label: e.item.display_name.clone(),
                status: e.status.clone(),
                issue_messages: p.issues.iter().map(describe_issue).collect(),
                source: p.source,
                destination: p.destination,
                subtitle_moves: p.subtitle_moves,
                dropped_subtitles: p.dropped_subtitles,
                issues: p.issues,
                will_apply,
            });
        }
        preview
    }

    // ---- Settings ----

    /// Validates, saves and installs settings; returns the previous settings.
    fn persist_settings(&self, new: &Settings) -> Result<Settings, CommandError> {
        let errors = new.validate();
        if !errors.is_empty() {
            return Err(CommandError::validation(errors));
        }
        if let Some(store) = &self.settings_store {
            store.save(new)?;
        }
        let mut guard = self.settings.write().unwrap_or_else(|e| e.into_inner());
        Ok(std::mem::replace(&mut *guard, new.clone()))
    }

    pub async fn save_settings(&self, new: Settings) -> Result<Settings, CommandError> {
        let old = self.persist_settings(&new)?;
        if old.threads != new.threads {
            *lock(&self.hash_slots) =
                Arc::new(tokio::sync::Semaphore::new(usize::from(new.threads.max(1))));
        }
        let anidb_changed = old.anidb_enabled != new.anidb_enabled
            || old.anidb_username != new.anidb_username
            || old.anidb_server != new.anidb_server
            || old.anidb_port != new.anidb_port
            || old.anidb_local_port != new.anidb_local_port;
        if anidb_changed {
            self.reset_anidb_block();
            if !new.anidb_enabled {
                self.anidb.logout().await;
                self.set_anidb_state(AniDbConnState::Disabled, None);
            } else {
                self.set_anidb_state(AniDbConnState::LoggedOut, None);
                self.requeue_waiting_for_login();
            }
        }
        if !old.mal_enabled && new.mal_enabled || old.mal_enabled && !new.mal_enabled {
            self.emit_mal_status().await;
        }
        self.tree_changed();
        Ok(new)
    }

    // ---- AniDB ----

    pub async fn anidb_login(
        &self,
        username: String,
        password: String,
        remember: bool,
    ) -> Result<LoginResult, CommandError> {
        let username = username.trim().to_string();
        if username.is_empty() || password.is_empty() {
            return Err(CommandError::invalid("username and password are required"));
        }
        let mut settings = self.settings();
        settings.anidb_username = Some(username);
        settings.anidb_enabled = true;
        // Install settings without the usual side effects: re-queuing happens after login.
        self.persist_settings(&settings)?;
        self.reset_anidb_block();
        self.tree_changed();

        let remembered = if remember {
            self.secrets
                .set_remembered(SecretKey::AnidbPassword, &password)
                .map_err(|e| CommandError::new("credentials", e.to_string()))?
        } else {
            self.secrets
                .set_session_only(SecretKey::AnidbPassword, &password)
                .map_err(|e| CommandError::new("credentials", e.to_string()))?;
            false
        };
        if remember && !remembered {
            self.notify(
                Level::Warning,
                "Secure credential storage is unavailable; your AniDB password will not be remembered after restart.",
            );
        }
        drop(password);

        self.set_anidb_state(AniDbConnState::LoggingIn, None);
        let result = {
            let _lane = self.anidb_lane.lock().await;
            self.anidb.login(&settings).await
        };
        match result {
            Ok(()) => {
                self.set_anidb_state(AniDbConnState::LoggedIn, None);
                let requeued = self.requeue_waiting_for_login();
                Ok(LoginResult {
                    status: self.anidb_status(),
                    remembered,
                    requeued,
                })
            }
            Err(e) => {
                tracing::info!(error = %e, "AniDB login failed");
                if e == crate::anidb::AniDbError::AuthFailed {
                    self.secrets.forget(SecretKey::AnidbPassword);
                }
                self.set_anidb_state(AniDbConnState::LoginRequired, Some(e.to_string()));
                Err(e.into())
            }
        }
    }

    pub async fn anidb_logout(&self) -> AniDbStatus {
        self.anidb.logout().await;
        self.secrets.forget(SecretKey::AnidbPassword);
        self.reset_anidb_block();
        let state = if self.settings().anidb_enabled {
            AniDbConnState::LoggedOut
        } else {
            AniDbConnState::Disabled
        };
        self.set_anidb_state(state, None);
        self.anidb_status()
    }

    /// Manual "Add to MyList" / "Set as watched": always (re)sends to AniDB, then updates MAL
    /// like legacy `AnimeFile.AddToMyList`.
    pub async fn mylist_add(&self, ids: &[ItemId], watched: bool) -> MyListResult {
        let mut result = MyListResult::default();
        let mal = self.settings().mal_enabled;
        for id in ids {
            let outcome = if self.mylist_applicable(*id) {
                match self.mylist_add_item(*id, watched, true).await {
                    Ok(()) => {
                        if let Some(e) = self.session().items.get_mut(id) {
                            e.added_to_mylist = true;
                        }
                        if mal {
                            self.mal_update_item(*id).await.map(|_| ())
                        } else {
                            Ok(())
                        }
                    }
                    Err(reason) => Err(reason),
                }
            } else if mal {
                // AniDB can't be used; MAL alone (reasons it can't run are recorded on the item).
                self.mal_update_item(*id).await.map(|_| ())
            } else {
                // Report why AniDB could not be used.
                self.mylist_add_item(*id, watched, true).await
            };
            match outcome {
                Ok(()) => result.added += 1,
                Err(reason) => result
                    .failed
                    .push(super::mover::ItemOutcome { id: *id, reason }),
            }
        }
        result
    }

    // ---- MAL ----

    pub async fn mal_status(&self) -> MalStatusInfo {
        MalStatusInfo {
            enabled: self.settings().mal_enabled,
            connected: self.mal.is_authenticated().await,
            logging_in: lock(&self.mal_login_cancel).is_some(),
        }
    }

    pub async fn mal_login(&self) -> Result<MalStatusInfo, CommandError> {
        let rx = {
            let mut slot = lock(&self.mal_login_cancel);
            if slot.is_some() {
                return Err(CommandError::new(
                    "busy",
                    "a MyAnimeList login is already in progress",
                ));
            }
            let (tx, rx) = oneshot::channel();
            *slot = Some(tx);
            rx
        };
        self.emit_mal_status().await;
        let cancel = async move {
            if rx.await.is_err() {
                std::future::pending::<()>().await;
            }
        }
        .boxed();
        let result = self.mal.login(&*self.opener, cancel).await;
        lock(&self.mal_login_cancel).take();
        self.emit_mal_status().await;
        result?;
        if !self.settings().mal_enabled {
            let mut s = self.settings();
            s.mal_enabled = true;
            self.save_settings(s).await?;
        }
        Ok(self.mal_status().await)
    }

    pub fn mal_cancel_login(&self) -> bool {
        match lock(&self.mal_login_cancel).take() {
            Some(tx) => tx.send(()).is_ok(),
            None => false,
        }
    }

    pub async fn mal_logout(&self) -> MalStatusInfo {
        self.mal.logout().await;
        self.emit_mal_status().await;
        self.mal_status().await
    }

    pub async fn credentials_status(&self) -> CredentialsStatus {
        let remembered = self.secrets.is_remembered(SecretKey::AnidbPassword);
        CredentialsStatus {
            keyring_available: remembered.is_some(),
            anidb_saved: remembered.unwrap_or(false),
            mal_connected: self.mal.is_authenticated().await,
        }
    }

    // ---- Offline DB ----

    pub async fn update_offline_db(&self) -> Result<OfflineDbStatus, CommandError> {
        self.load_offline_db(true)
            .await
            .map_err(|m| CommandError::new("offlineDb", m))?;
        Ok(self.offline_db_status())
    }

    // ---- Lifecycle ----

    /// Cancels work and logs out of AniDB. Safe to call more than once.
    pub async fn shutdown(&self) {
        if self.shutting_down.swap(true, Ordering::SeqCst) {
            return;
        }
        self.background_done.notify_waiters();
        self.offline_done.notify_waiters();
        self.cancel(None);
        self.mal_cancel_login();
        self.anidb.logout().await;
        self.tree_notify.notify_one();
        events::emit(&*self.events, events::ANIDB_STATUS, &self.anidb_status());
    }
}
