use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, Weak};
use std::time::Duration;

use serde::Serialize;
use tokio::sync::{oneshot, Notify, Semaphore};

use super::events::{self, EventSink, Level, Notification};
use super::services::{AniDbApi, FileOps, LayeredSecrets, MalApi, OfflineDbProvider};
use crate::domain::media::{IdGenerator, ItemId, MediaItem};
use crate::domain::path_key;
use crate::domain::plan::FsProbe;
use crate::hashing::{CancelToken, FileHashes};
use crate::mal::UrlOpener;
use crate::offline_db::{OfflineDb, OFFLINE_DB_TIMEOUT};
use crate::settings::{Settings, SettingsStore};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AniDbReason {
    /// AniDB is disabled in settings.
    Disabled,
    /// Credentials are missing or were rejected.
    LoginRequired,
    /// The file is unknown to AniDB.
    NotFound,
    Cancelled,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ProcessingStatus {
    Queued,
    Hashing {
        progress: f32,
    },
    LookingUp,
    Ready,
    NeedsAniDbData {
        reason: AniDbReason,
        message: String,
    },
    NeedsAttention {
        issue: String,
    },
    Moving,
    Done,
    Failed {
        error: String,
    },
}

impl ProcessingStatus {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Hashing { .. } | Self::LookingUp | Self::Moving
        )
    }

    pub fn needs_anidb(reason: AniDbReason, message: impl Into<String>) -> Self {
        Self::NeedsAniDbData {
            reason,
            message: message.into(),
        }
    }
}

/// Anime metadata from the offline database.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineExtras {
    pub title: String,
    pub thumbnail: Option<String>,
    pub mal_id: Option<u32>,
    pub anidb_id: Option<u32>,
    /// 0 when unknown.
    pub total_episodes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AniDbIds {
    pub fid: u64,
    pub aid: u64,
    pub eid: u64,
    pub total_episodes: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct ItemEntry {
    pub item: MediaItem,
    pub status: ProcessingStatus,
    pub hashes: Option<FileHashes>,
    pub anidb: Option<AniDbIds>,
    pub extras: Option<OfflineExtras>,
    /// Non-fatal errors (MyList/MAL updates, subtitle moves), newest last.
    pub errors: Vec<String>,
    /// Legacy `AddedToMyList`: the automatic AniDB MyList update has been done.
    pub added_to_mylist: bool,
    /// The MyAnimeList update has been done (or was not needed).
    pub mal_updated: bool,
    pub cancel: CancelToken,
    /// Bumped whenever queued work for this item becomes stale (cancel, type change, retry).
    pub generation: u64,
    /// Where the last copy-mode apply put the file (`None` after a move or before applying).
    pub applied_destination: Option<PathBuf>,
    /// Subtitle `(source, copy)` pairs from the last copy-mode apply.
    pub applied_subtitles: Vec<(PathBuf, PathBuf)>,
}

impl ItemEntry {
    pub fn new(item: MediaItem) -> Self {
        let status = if item.kind.is_anime() {
            ProcessingStatus::Queued
        } else {
            ProcessingStatus::Ready
        };
        Self {
            item,
            status,
            hashes: None,
            anidb: None,
            extras: None,
            errors: Vec::new(),
            added_to_mylist: false,
            mal_updated: false,
            cancel: CancelToken::new(),
            generation: 0,
            applied_destination: None,
            applied_subtitles: Vec::new(),
        }
    }

    /// Cancels in-flight work and invalidates its results.
    pub fn invalidate(&mut self) {
        self.cancel.cancel();
        self.cancel = CancelToken::new();
        self.generation += 1;
    }
}

#[derive(Debug, Default)]
pub struct Session {
    pub items: BTreeMap<ItemId, ItemEntry>,
}

impl Session {
    /// True if a video or subtitle with this path key is already in the session.
    pub fn contains_path_key(&self, key: &str) -> bool {
        self.items.values().any(|e| {
            path_key(&e.item.path) == key
                || e.item.subtitles.iter().any(|s| path_key(&s.path) == key)
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AniDbConnState {
    Disabled,
    LoggedOut,
    /// Not signed in yet, but credentials are saved and login happens on the next lookup.
    Ready,
    LoggingIn,
    LoggedIn,
    LoginRequired,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AniDbStatus {
    pub enabled: bool,
    pub username: Option<String>,
    pub state: AniDbConnState,
    pub message: Option<String>,
    pub password_available: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct AniDbRuntime {
    pub state: AniDbConnState,
    pub message: Option<String>,
    /// Set after an auth failure so queued lookups don't hammer AniDB with bad credentials.
    pub blocked: bool,
    pub prompted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OfflineDbState {
    NotLoaded,
    Loading,
    Downloading,
    Ready,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OfflineDbStatus {
    pub state: OfflineDbState,
    pub entries: usize,
    pub message: Option<String>,
    pub path: Option<PathBuf>,
}

pub(crate) struct OfflineRuntime {
    pub state: OfflineDbState,
    pub message: Option<String>,
    pub db: Option<Arc<OfflineDb>>,
}

/// Everything [`AppState::new`] needs; tests swap in fakes.
pub struct AppDeps {
    pub settings: Settings,
    pub settings_store: Option<SettingsStore>,
    pub secrets: Arc<LayeredSecrets>,
    pub events: Arc<dyn EventSink>,
    pub anidb: Arc<dyn AniDbApi>,
    pub mal: Arc<dyn MalApi>,
    pub offline: Arc<dyn OfflineDbProvider>,
    pub file_ops: Arc<dyn FileOps>,
    pub fs_probe: Arc<dyn FsProbe + Send + Sync>,
    pub opener: Arc<dyn UrlOpener>,
}

pub struct AppState {
    pub(crate) settings: RwLock<Settings>,
    pub(crate) settings_store: Option<SettingsStore>,
    pub(crate) secrets: Arc<LayeredSecrets>,
    pub(crate) session: Mutex<Session>,
    pub(crate) ids: IdGenerator,
    pub(crate) events: Arc<dyn EventSink>,
    pub(crate) anidb: Arc<dyn AniDbApi>,
    pub(crate) mal: Arc<dyn MalApi>,
    pub(crate) offline: Arc<dyn OfflineDbProvider>,
    pub(crate) file_ops: Arc<dyn FileOps>,
    pub(crate) fs_probe: Arc<dyn FsProbe + Send + Sync>,
    pub(crate) opener: Arc<dyn UrlOpener>,
    pub(crate) hash_slots: Mutex<Arc<Semaphore>>,
    /// Serialises AniDB requests issued by the pipeline (the client also rate limits).
    pub(crate) anidb_lane: tokio::sync::Mutex<()>,
    pub(crate) anidb_rt: Mutex<AniDbRuntime>,
    pub(crate) offline_rt: Mutex<OfflineRuntime>,
    /// Signalled whenever an offline DB load finishes (and on shutdown).
    pub(crate) offline_done: Notify,
    /// How long MAL updates wait for the offline DB.
    pub(crate) offline_wait: Mutex<Duration>,
    pub(crate) mal_login_cancel: Mutex<Option<oneshot::Sender<()>>>,
    pub(crate) applying: AtomicBool,
    pub(crate) apply_cancel: AtomicBool,
    pub(crate) tree_notify: Notify,
    pub(crate) shutting_down: AtomicBool,
    /// Detached tasks (list updates, item processing) that have not finished yet.
    pub(crate) background: AtomicUsize,
    pub(crate) background_done: Notify,
    pub(crate) this: Weak<AppState>,
}

/// Locks a mutex, recovering the data if a previous holder panicked.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl AppState {
    pub fn new(deps: AppDeps) -> Arc<Self> {
        let threads = usize::from(deps.settings.threads.max(1));
        let anidb_state = if deps.settings.anidb_enabled {
            AniDbConnState::LoggedOut
        } else {
            AniDbConnState::Disabled
        };
        Arc::new_cyclic(|this| Self {
            settings: RwLock::new(deps.settings),
            settings_store: deps.settings_store,
            secrets: deps.secrets,
            session: Mutex::new(Session::default()),
            ids: IdGenerator::default(),
            events: deps.events,
            anidb: deps.anidb,
            mal: deps.mal,
            offline: deps.offline,
            file_ops: deps.file_ops,
            fs_probe: deps.fs_probe,
            opener: deps.opener,
            hash_slots: Mutex::new(Arc::new(Semaphore::new(threads))),
            anidb_lane: tokio::sync::Mutex::new(()),
            anidb_rt: Mutex::new(AniDbRuntime {
                state: anidb_state,
                message: None,
                blocked: false,
                prompted: false,
            }),
            offline_rt: Mutex::new(OfflineRuntime {
                state: OfflineDbState::NotLoaded,
                message: None,
                db: None,
            }),
            offline_done: Notify::new(),
            offline_wait: Mutex::new(OFFLINE_DB_TIMEOUT),
            mal_login_cancel: Mutex::new(None),
            applying: AtomicBool::new(false),
            apply_cancel: AtomicBool::new(false),
            tree_notify: Notify::new(),
            shutting_down: AtomicBool::new(false),
            background: AtomicUsize::new(0),
            background_done: Notify::new(),
            this: this.clone(),
        })
    }

    pub fn settings(&self) -> Settings {
        self.settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn session(&self) -> MutexGuard<'_, Session> {
        lock(&self.session)
    }

    pub(crate) fn arc(&self) -> Option<Arc<Self>> {
        self.this.upgrade()
    }

    /// Requests a debounced `tree-changed` event.
    pub(crate) fn tree_changed(&self) {
        self.tree_notify.notify_one();
    }

    pub(crate) fn notify(&self, level: Level, message: impl Into<String>) {
        events::emit(
            &*self.events,
            events::NOTIFICATION,
            &Notification {
                level,
                message: message.into(),
            },
        );
    }

    /// Runs `f` on the item if it still has generation `generation`, then marks the tree dirty.
    pub(crate) fn update_item<R>(
        &self,
        id: ItemId,
        generation: u64,
        f: impl FnOnce(&mut ItemEntry) -> R,
    ) -> Option<R> {
        let r = {
            let mut session = self.session();
            let entry = session.items.get_mut(&id)?;
            if entry.generation != generation {
                return None;
            }
            f(entry)
        };
        self.tree_changed();
        Some(r)
    }

    pub(crate) fn is_shutting_down(&self) -> bool {
        self.shutting_down.load(Ordering::Relaxed)
    }

    /// Waits until no item is queued, hashing, looking up or moving.
    pub async fn wait_until_idle(&self) {
        loop {
            let busy = self.session().items.values().any(|e| e.status.is_busy());
            if !busy || self.is_shutting_down() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }

    /// Marks a detached task as running until the guard is dropped.
    pub(crate) fn background_guard(self: &Arc<Self>) -> BackgroundGuard {
        self.background.fetch_add(1, Ordering::SeqCst);
        BackgroundGuard(self.clone())
    }

    /// Waits until all detached tasks (e.g. post-move MyList/MAL updates) have finished,
    /// or shutdown has been requested. Bounded by the AniDB/MAL client timeouts and
    /// the offline DB wait.
    pub async fn wait_for_background(&self) {
        loop {
            let notified = self.background_done.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.background.load(Ordering::SeqCst) == 0 || self.is_shutting_down() {
                return;
            }
            notified.await;
        }
    }

    /// Emits the tree snapshot at most every ~100 ms while changes keep arriving.
    /// Runs until the app shuts down.
    pub async fn run_tree_emitter(this: Weak<Self>) {
        loop {
            let notified = match this.upgrade() {
                Some(s) => {
                    let s2 = s.clone();
                    async move { s2.tree_notify.notified().await }
                }
                None => return,
            };
            notified.await;
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let Some(state) = this.upgrade() else { return };
            if state.is_shutting_down() {
                return;
            }
            let snapshot = {
                let s = state.clone();
                tokio::task::spawn_blocking(move || s.get_tree()).await
            };
            match snapshot {
                Ok(tree) => events::emit(&*state.events, events::TREE_CHANGED, &tree),
                Err(e) => tracing::error!(error = %e, "tree snapshot task failed"),
            }
        }
    }
}

pub(crate) struct BackgroundGuard(Arc<AppState>);

impl Drop for BackgroundGuard {
    fn drop(&mut self) {
        if self.0.background.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.background_done.notify_waiters();
        }
    }
}

/// Spawns on the current Tokio runtime, or Tauri's runtime when called outside one.
pub(crate) fn spawn<F>(fut: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(h) => {
            h.spawn(fut);
        }
        Err(_) => {
            tauri::async_runtime::spawn(fut);
        }
    }
}
