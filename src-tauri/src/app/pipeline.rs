//! Background processing: hashing pool, AniDB lookups, offline DB enrichment, MAL updates.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

use super::events::{self, ItemProgress, Level, LoginRequired, LoginRequiredReason, Phase};
use super::state::{
    lock, spawn, AniDbConnState, AniDbIds, AniDbReason, AniDbStatus, AppState, ItemEntry,
    OfflineDbState, OfflineDbStatus, OfflineExtras, ProcessingStatus,
};
use super::tree::{display_order, sort_by_display_order};
use crate::anidb::AniDbError;
use crate::domain::media::ItemId;
use crate::hashing::{hash_file, CancelToken, HashError};
use crate::mal::status_for_episode;
use crate::offline_db::{LoadPhase, OfflineDb};
use crate::secrets::SecretKey;

async fn cancelled(token: &CancelToken) {
    while !token.is_cancelled() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

enum LookupOutcome {
    Found,
    Stop,
}

impl AppState {
    /// (Re)starts processing for anime items that are not already busy or done.
    pub(crate) fn enqueue(&self, ids: &[ItemId]) -> usize {
        let Some(this) = self.arc() else { return 0 };
        let mut jobs = Vec::new();
        {
            let mut session = self.session();
            for id in ids {
                let Some(entry) = session.items.get_mut(id) else {
                    continue;
                };
                if !entry.item.kind.is_anime()
                    || entry.status.is_busy()
                    || entry.status == ProcessingStatus::Done
                {
                    continue;
                }
                entry.invalidate();
                entry.status = ProcessingStatus::Queued;
                jobs.push((*id, entry.generation));
            }
        }
        if jobs.is_empty() {
            return 0;
        }
        self.sort_jobs_for_display(&mut jobs);
        self.ensure_offline_db();
        let n = jobs.len();
        for (id, generation) in jobs {
            let this = this.clone();
            let guard = this.background_guard();
            spawn(async move {
                let _guard = guard;
                this.process(id, generation).await
            });
        }
        self.tree_changed();
        n
    }

    /// Starts processing for freshly added items (already `Queued`).
    pub(crate) fn start_new(&self, ids: &[ItemId]) {
        let Some(this) = self.arc() else { return };
        let mut jobs: Vec<(ItemId, u64)> = {
            let session = self.session();
            ids.iter()
                .filter_map(|id| session.items.get(id).map(|e| (*id, e)))
                .filter(|(_, e)| e.status == ProcessingStatus::Queued)
                .map(|(id, e)| (id, e.generation))
                .collect()
        };
        if jobs.is_empty() {
            return;
        }
        self.sort_jobs_for_display(&mut jobs);
        self.ensure_offline_db();
        for (id, generation) in jobs {
            let this = this.clone();
            let guard = this.background_guard();
            spawn(async move {
                let _guard = guard;
                this.process(id, generation).await
            });
        }
    }

    /// Sorts background jobs into the order the UI list shows them.
    fn sort_jobs_for_display(&self, jobs: &mut [(ItemId, u64)]) {
        let entries: Vec<_> = self.session().items.values().cloned().collect();
        let order = display_order(&entries, &[]);
        sort_by_display_order(jobs, &order);
    }

    async fn process(self: Arc<Self>, id: ItemId, generation: u64) {
        let settings = self.settings();
        let Some((path, hashes, token)) = self.update_item(id, generation, |e| {
            (e.item.path.clone(), e.hashes.clone(), e.cancel.clone())
        }) else {
            return;
        };
        self.enrich_item(id);

        if !settings.anidb_enabled {
            self.update_item(id, generation, |e| {
                e.status =
                    ProcessingStatus::needs_anidb(AniDbReason::Disabled, "AniDB is disabled");
            });
            return;
        }

        let hashes = match hashes {
            Some(h) => h,
            None => {
                let slots = lock(&self.hash_slots).clone();
                let permit = tokio::select! {
                    p = slots.acquire_owned() => p,
                    () = cancelled(&token) => return,
                };
                let Ok(_permit) = permit else {
                    tracing::error!("hash semaphore closed");
                    return;
                };
                if token.is_cancelled()
                    || self
                        .update_item(id, generation, |e| {
                            e.status = ProcessingStatus::Hashing { progress: 0.0 }
                        })
                        .is_none()
                {
                    return;
                }
                let weak = self.this.clone();
                let progress = move |done: u64, total: u64| {
                    if let Some(s) = weak.upgrade() {
                        s.on_hash_progress(id, generation, done, total);
                    }
                };
                match hash_file(path.clone(), token.clone(), progress).await {
                    Ok(h) => {
                        let stored = self.update_item(id, generation, |e| {
                            e.hashes = Some(h.clone());
                        });
                        if stored.is_none() {
                            return;
                        }
                        h
                    }
                    Err(HashError::Cancelled) => return,
                    Err(e) => {
                        tracing::warn!(id, error = %e, "hashing failed");
                        self.update_item(id, generation, |entry| {
                            entry.status = ProcessingStatus::Failed {
                                error: e.to_string(),
                            };
                        });
                        return;
                    }
                }
            }
        };

        let lane = tokio::select! {
            g = self.anidb_lane.lock() => g,
            () = cancelled(&token) => return,
        };
        if self.anidb_blocked() {
            drop(lane);
            self.update_item(id, generation, |e| {
                e.status = ProcessingStatus::needs_anidb(
                    AniDbReason::LoginRequired,
                    "Log in to AniDB to look up this file",
                );
            });
            self.request_login(LoginRequiredReason::MissingCredentials, None);
            return;
        }
        if self
            .update_item(id, generation, |e| e.status = ProcessingStatus::LookingUp)
            .is_none()
        {
            return;
        }
        let result = tokio::select! {
            r = self.anidb.file_info(&settings, hashes.size, &hashes.ed2k) => r,
            () = cancelled(&token) => return,
        };
        drop(lane);
        if let LookupOutcome::Found = self.handle_lookup(id, generation, result, &hashes.crc32) {
            self.enrich_item(id);
            let settings = self.settings();
            if settings.anidb_enabled && settings.anidb_auto_add_after_lookup {
                let _ = self
                    .auto_add_to_lists(id, settings.anidb_set_as_watched)
                    .await;
            }
        }
    }

    /// Legacy `AnimeFile.AddToMyList` for automatic paths: adds to AniDB MyList once (tracked
    /// by `added_to_mylist`, when enabled) and then updates MAL once (tracked by `mal_updated`).
    pub(crate) async fn auto_add_to_lists(&self, id: ItemId, watched: bool) -> Result<(), String> {
        let Some((added, mal_done)) = self
            .session()
            .items
            .get(&id)
            .map(|e| (e.added_to_mylist, e.mal_updated))
        else {
            return Ok(());
        };
        let settings = self.settings();
        if !added {
            if settings.anidb_enabled {
                self.mylist_add_item(id, watched, watched).await?;
            }
            if let Some(e) = self.session().items.get_mut(&id) {
                e.added_to_mylist = true;
            }
        }
        if settings.mal_enabled && !mal_done {
            self.mal_update_item(id).await?;
        }
        Ok(())
    }

    /// True when the item can be sent to AniDB MyList (enabled, looked up and hashed).
    pub(crate) fn mylist_applicable(&self, id: ItemId) -> bool {
        self.settings().anidb_enabled
            && self
                .session()
                .items
                .get(&id)
                .is_some_and(|e| e.item.anime_info.is_some() && e.hashes.is_some())
    }

    fn handle_lookup(
        &self,
        id: ItemId,
        generation: u64,
        result: Result<crate::anidb::FileInfo, AniDbError>,
        crc32: &str,
    ) -> LookupOutcome {
        match result {
            Ok(info) => {
                self.set_anidb_state(AniDbConnState::LoggedIn, None);
                self.update_item(id, generation, |e| {
                    e.item.set_anime_info(info.to_anime_file_info(crc32));
                    e.anidb = Some(AniDbIds {
                        fid: info.fid,
                        aid: info.aid,
                        eid: info.eid,
                        total_episodes: info.anime_total_episodes,
                    });
                    e.status = ProcessingStatus::Ready;
                });
                LookupOutcome::Found
            }
            Err(AniDbError::NotFound) => {
                self.update_item(id, generation, |e| {
                    e.status = ProcessingStatus::needs_anidb(
                        AniDbReason::NotFound,
                        "File not found on AniDB",
                    );
                });
                LookupOutcome::Stop
            }
            Err(
                err @ (AniDbError::AuthFailed
                | AniDbError::MissingUsername
                | AniDbError::MissingPassword
                | AniDbError::Secret(_)),
            ) => {
                let reason = if err == AniDbError::AuthFailed {
                    LoginRequiredReason::AuthFailed
                } else {
                    LoginRequiredReason::MissingCredentials
                };
                tracing::info!(id, error = %err, "AniDB login required");
                self.update_item(id, generation, |e| {
                    e.status =
                        ProcessingStatus::needs_anidb(AniDbReason::LoginRequired, err.to_string());
                });
                self.block_anidb(reason, err.to_string());
                LookupOutcome::Stop
            }
            Err(err) => {
                tracing::warn!(id, error = %err, "AniDB lookup failed");
                if matches!(
                    err,
                    AniDbError::Banned(_)
                        | AniDbError::ClientBanned(_)
                        | AniDbError::ClientOutdated
                ) {
                    self.notify(Level::Error, err.to_string());
                }
                self.update_item(id, generation, |e| {
                    e.status = ProcessingStatus::needs_anidb(AniDbReason::Error, err.to_string());
                });
                LookupOutcome::Stop
            }
        }
    }

    fn on_hash_progress(&self, id: ItemId, generation: u64, done: u64, total: u64) {
        let progress = if total == 0 {
            1.0
        } else {
            (done as f64 / total as f64) as f32
        };
        let updated = {
            let mut session = self.session();
            match session.items.get_mut(&id) {
                Some(e) if e.generation == generation => {
                    e.status = ProcessingStatus::Hashing { progress };
                    true
                }
                _ => false,
            }
        };
        if updated {
            events::emit(
                &*self.events,
                events::ITEM_PROGRESS,
                &ItemProgress {
                    id,
                    phase: Phase::Hashing,
                    progress,
                },
            );
        }
    }

    /// Cancels processing for `ids` (all items when `None`) and any running apply (`None` only).
    pub fn cancel(&self, ids: Option<&[ItemId]>) -> usize {
        if ids.is_none() {
            self.apply_cancel.store(true, Ordering::Relaxed);
        }
        let mut n = 0;
        {
            let mut session = self.session();
            for (id, entry) in session.items.iter_mut() {
                if ids.is_some_and(|ids| !ids.contains(id)) {
                    continue;
                }
                if matches!(
                    entry.status,
                    ProcessingStatus::Queued
                        | ProcessingStatus::Hashing { .. }
                        | ProcessingStatus::LookingUp
                ) {
                    entry.invalidate();
                    entry.status =
                        ProcessingStatus::needs_anidb(AniDbReason::Cancelled, "Cancelled");
                    n += 1;
                }
            }
        }
        if n > 0 {
            self.tree_changed();
        }
        n
    }

    // ---- AniDB login state ----

    pub(crate) fn anidb_blocked(&self) -> bool {
        lock(&self.anidb_rt).blocked
    }

    fn block_anidb(&self, reason: LoginRequiredReason, message: String) {
        {
            let mut rt = lock(&self.anidb_rt);
            rt.blocked = true;
            rt.state = AniDbConnState::LoginRequired;
            rt.message = Some(message.clone());
        }
        self.emit_anidb_status();
        self.request_login(reason, Some(message));
    }

    /// Emits `anidb-login-required` once until the next login/logout/retry.
    pub(crate) fn request_login(&self, reason: LoginRequiredReason, message: Option<String>) {
        let first = {
            let mut rt = lock(&self.anidb_rt);
            !std::mem::replace(&mut rt.prompted, true)
        };
        if first {
            events::emit(
                &*self.events,
                events::ANIDB_LOGIN_REQUIRED,
                &LoginRequired {
                    reason,
                    message: message.unwrap_or_else(|| "AniDB login required".into()),
                },
            );
        }
    }

    pub(crate) fn set_anidb_state(&self, state: AniDbConnState, message: Option<String>) {
        let changed = {
            let mut rt = lock(&self.anidb_rt);
            let changed = rt.state != state || rt.message != message;
            rt.state = state;
            rt.message = message;
            if state == AniDbConnState::LoggedIn {
                rt.blocked = false;
                rt.prompted = false;
            }
            changed
        };
        if changed {
            self.emit_anidb_status();
        }
    }

    pub(crate) fn reset_anidb_block(&self) {
        let mut rt = lock(&self.anidb_rt);
        rt.blocked = false;
        rt.prompted = false;
    }

    pub fn anidb_status(&self) -> AniDbStatus {
        let settings = self.settings();
        let rt = lock(&self.anidb_rt).clone();
        let password_available = self.secrets.has(SecretKey::AnidbPassword);
        let has_username = settings
            .anidb_username
            .as_deref()
            .is_some_and(|u| !u.trim().is_empty());
        let state = if !settings.anidb_enabled {
            AniDbConnState::Disabled
        } else if rt.state == AniDbConnState::LoggedOut && has_username && password_available {
            AniDbConnState::Ready
        } else {
            rt.state
        };
        AniDbStatus {
            enabled: settings.anidb_enabled,
            username: settings.anidb_username.clone(),
            state,
            message: rt.message,
            password_available,
        }
    }

    pub(crate) fn emit_anidb_status(&self) {
        events::emit(&*self.events, events::ANIDB_STATUS, &self.anidb_status());
    }

    /// Re-queues anime items waiting for login (or for AniDB to be enabled).
    pub(crate) fn requeue_waiting_for_login(&self) -> usize {
        let ids: Vec<ItemId> = self
            .session()
            .items
            .iter()
            .filter(|(_, e)| {
                matches!(
                    e.status,
                    ProcessingStatus::NeedsAniDbData {
                        reason: AniDbReason::LoginRequired | AniDbReason::Disabled,
                        ..
                    }
                )
            })
            .map(|(id, _)| *id)
            .collect();
        self.enqueue(&ids)
    }

    // ---- Offline database ----

    pub(crate) fn ensure_offline_db(&self) {
        {
            let mut rt = lock(&self.offline_rt);
            if rt.state != OfflineDbState::NotLoaded {
                return;
            }
            rt.state = OfflineDbState::Loading;
        }
        self.emit_offline_status();
        let Some(this) = self.arc() else { return };
        spawn(async move {
            let _ = this.load_offline_db(false).await;
        });
    }

    pub(crate) async fn load_offline_db(&self, force: bool) -> Result<(), String> {
        {
            lock(&self.offline_rt).state = OfflineDbState::Loading;
        }
        self.emit_offline_status();
        let settings = self.settings();
        let progress = |phase: LoadPhase| {
            let state = match phase {
                LoadPhase::Downloading => OfflineDbState::Downloading,
                LoadPhase::Loading => OfflineDbState::Loading,
            };
            lock(&self.offline_rt).state = state;
            self.emit_offline_status();
        };
        let result = self.offline.load(&settings, force, &progress).await;
        let outcome = {
            let mut rt = lock(&self.offline_rt);
            match result {
                Ok(db) => {
                    rt.state = OfflineDbState::Ready;
                    rt.message = None;
                    rt.db = Some(db);
                    Ok(())
                }
                Err(e) => {
                    tracing::warn!(error = %e, "offline database unavailable");
                    // Keep a previously loaded copy usable.
                    rt.state = if rt.db.is_some() {
                        OfflineDbState::Ready
                    } else {
                        OfflineDbState::Error
                    };
                    rt.message = Some(e.to_string());
                    Err(e.to_string())
                }
            }
        };
        self.offline_done.notify_waiters();
        self.emit_offline_status();
        if outcome.is_ok() {
            let ids: Vec<ItemId> = self.session().items.keys().copied().collect();
            for id in ids {
                self.enrich_item(id);
            }
        }
        outcome
    }

    /// Waits (up to `limit`) for the offline DB, starting the load if it hasn't been started.
    /// During a forced reload, waits for it and falls back to the previously loaded copy.
    pub(crate) async fn wait_offline_db(&self, limit: Duration) -> Result<Arc<OfflineDb>, String> {
        let deadline = tokio::time::Instant::now() + limit;
        loop {
            let notified = self.offline_done.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.shutting_down.load(Ordering::SeqCst) {
                return Err("shutting down".into());
            }
            let state = {
                let rt = lock(&self.offline_rt);
                match (rt.state, &rt.db) {
                    (OfflineDbState::Ready, Some(db)) => return Ok(db.clone()),
                    (OfflineDbState::Error, _) | (OfflineDbState::Ready, None) => {
                        return Err(format!(
                            "offline database unavailable: {}",
                            rt.message.as_deref().unwrap_or("unknown error")
                        ));
                    }
                    (state, _) => state,
                }
            };
            if state == OfflineDbState::NotLoaded {
                self.ensure_offline_db();
                continue;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return lock(&self.offline_rt).db.clone().ok_or_else(|| {
                    format!(
                        "timed out after {}s waiting for the offline database",
                        limit.as_secs()
                    )
                });
            }
        }
    }

    pub fn offline_db_status(&self) -> OfflineDbStatus {
        let rt = lock(&self.offline_rt);
        OfflineDbStatus {
            state: rt.state,
            entries: rt.db.as_ref().map_or(0, |d| d.len()),
            message: rt.message.clone(),
            path: self.offline.local_path(),
        }
    }

    fn emit_offline_status(&self) {
        events::emit(
            &*self.events,
            events::OFFLINE_DB_STATUS,
            &self.offline_db_status(),
        );
    }

    /// Fills offline-DB extras for an anime item (by AniDB aid if known, else by title).
    pub(crate) fn enrich_item(&self, id: ItemId) {
        let Some(db) = lock(&self.offline_rt).db.clone() else {
            return;
        };
        let changed = {
            let mut session = self.session();
            let Some(entry) = session.items.get_mut(&id) else {
                return;
            };
            if !entry.item.kind.is_anime() {
                return;
            }
            let extras = lookup_extras(&db, entry);
            let changed = entry.extras != extras;
            entry.extras = extras;
            changed
        };
        if changed {
            self.tree_changed();
        }
    }

    // ---- Post-apply actions ----

    /// Adds an item to AniDB MyList; errors are recorded on the item.
    pub(crate) async fn mylist_add_item(
        &self,
        id: ItemId,
        viewed: bool,
        update_existing: bool,
    ) -> Result<(), String> {
        let settings = self.settings();
        let hashes = {
            let session = self.session();
            let entry = session.items.get(&id).ok_or("item no longer exists")?;
            if entry.item.anime_info.is_none() {
                return Err("item has no AniDB data".into());
            }
            entry.hashes.clone().ok_or("item has not been hashed")?
        };
        if !settings.anidb_enabled {
            return Err("AniDB is disabled".into());
        }
        let result = {
            let _lane = self.anidb_lane.lock().await;
            self.anidb
                .mylist_add(
                    &settings,
                    hashes.size,
                    &hashes.ed2k,
                    viewed,
                    update_existing,
                )
                .await
        };
        match result {
            Ok(outcome) => {
                tracing::info!(id, ?outcome, "MyList updated");
                Ok(())
            }
            Err(e) => {
                let msg = format!("MyList add failed: {e}");
                self.record_error(id, msg.clone());
                if matches!(
                    e,
                    AniDbError::AuthFailed
                        | AniDbError::MissingPassword
                        | AniDbError::MissingUsername
                ) {
                    self.block_anidb(LoginRequiredReason::MissingCredentials, e.to_string());
                }
                Err(msg)
            }
        }
    }

    /// Legacy MAL rule: last episode → completed, otherwise watching with the episode count.
    /// Waits for the offline DB (source of the MAL id). Returns `Ok(false)` when MAL is
    /// disabled or no status change is needed; reasons for skipping are recorded on the item.
    pub(crate) async fn mal_update_item(&self, id: ItemId) -> Result<bool, String> {
        if !self.settings().mal_enabled {
            return Ok(false);
        }
        let epno = {
            let session = self.session();
            let entry = session.items.get(&id).ok_or("item no longer exists")?;
            if !entry.item.kind.is_anime() {
                return Err("item is not anime".into());
            }
            entry
                .item
                .anime_info
                .as_ref()
                .map(|i| i.epno.clone())
                .unwrap_or_default()
        };
        let Ok(episode) = epno.trim().parse::<u32>() else {
            return Err(self.mal_skipped(
                id,
                if epno.trim().is_empty() {
                    "episode number is unknown".into()
                } else {
                    format!("episode number \"{}\" is not numeric", epno.trim())
                },
            ));
        };
        let limit = *lock(&self.offline_wait);
        if let Err(e) = self.wait_offline_db(limit).await {
            return Err(self.mal_skipped(id, e));
        }
        self.enrich_item(id);
        let (mal_id, total, title) = {
            let session = self.session();
            let entry = session.items.get(&id).ok_or("item no longer exists")?;
            let mal_id = entry.extras.as_ref().and_then(|x| x.mal_id);
            let total = entry
                .extras
                .as_ref()
                .map(|x| x.total_episodes)
                .filter(|t| *t > 0)
                .or_else(|| entry.anidb.and_then(|a| a.total_episodes))
                .unwrap_or(0);
            let title = entry
                .item
                .anime_info
                .as_ref()
                .map(|i| i.romaji.clone())
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_else(|| entry.item.kind.primary_name().to_string());
            (mal_id, total, title)
        };
        let Some(mal_id) = mal_id else {
            return Err(self.mal_skipped(id, format!("no MyAnimeList match for \"{title}\"")));
        };
        let Some(status) = status_for_episode(episode, total) else {
            self.set_mal_updated(id);
            return Ok(false);
        };
        if !self.mal.is_authenticated().await {
            return Err(self.mal_skipped(id, "not logged in to MyAnimeList".into()));
        }
        match self
            .mal
            .update_status(u64::from(mal_id), Some(episode), Some(status))
            .await
        {
            Ok(()) => {
                self.set_mal_updated(id);
                Ok(true)
            }
            Err(e) => {
                let msg = format!("MyAnimeList update failed: {e}");
                self.record_error(id, msg.clone());
                self.emit_mal_status().await;
                Err(msg)
            }
        }
    }

    fn mal_skipped(&self, id: ItemId, reason: String) -> String {
        let msg = format!("MyAnimeList update skipped: {reason}");
        self.record_error(id, msg.clone());
        msg
    }

    fn set_mal_updated(&self, id: ItemId) {
        if let Some(e) = self.session().items.get_mut(&id) {
            e.mal_updated = true;
        }
    }

    pub(crate) fn record_error(&self, id: ItemId, message: String) {
        if let Some(e) = self.session().items.get_mut(&id) {
            e.errors.push(message.clone());
        }
        self.notify(Level::Warning, message);
        self.tree_changed();
    }

    pub(crate) async fn emit_mal_status(&self) {
        let status = self.mal_status().await;
        events::emit(&*self.events, events::MAL_STATUS, &status);
    }
}

fn lookup_extras(db: &OfflineDb, entry: &ItemEntry) -> Option<OfflineExtras> {
    let by_aid = entry
        .anidb
        .and_then(|a| u32::try_from(a.aid).ok())
        .and_then(|aid| db.find_by_anidb_id(aid));
    let found = by_aid.or_else(|| {
        let info = entry.item.anime_info.as_ref();
        let anidb_identified = info.is_some() || entry.anidb.is_some();
        let file_title = (!anidb_identified).then(|| entry.item.kind.primary_name());
        [
            info.map(|i| i.romaji.as_str()),
            info.map(|i| i.english.as_str()),
            file_title,
        ]
        .into_iter()
        .flatten()
        .filter(|t| !t.trim().is_empty())
        .find_map(|t| db.find_by_title(t))
    })?;
    Some(OfflineExtras {
        title: found.title.clone(),
        thumbnail: found.thumbnail.clone().or_else(|| found.picture.clone()),
        mal_id: found.mal_id(),
        anidb_id: found.anidb_id(),
        total_episodes: found.episodes,
    })
}
