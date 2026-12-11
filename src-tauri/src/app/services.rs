//! External collaborators behind traits so the application layer can be tested with fakes.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures_util::future::BoxFuture;
use futures_util::FutureExt;

use crate::anidb::{AniDbClient, AniDbConfig, AniDbError, FileInfo, MyListAddOutcome};
use crate::mal::{MalClient, MalError, MalStatus, UrlOpener};
use crate::offline_db::{DbLocation, GithubSource, LoadPhase, OfflineDb, OfflineDbError};
use crate::secrets::{InMemorySecretStore, SecretError, SecretKey, SecretStore};
use crate::settings::Settings;

pub trait AniDbApi: Send + Sync {
    /// Authenticates with a fresh connection built from `settings`.
    fn login<'a>(&'a self, settings: &'a Settings) -> BoxFuture<'a, Result<(), AniDbError>>;
    fn file_info<'a>(
        &'a self,
        settings: &'a Settings,
        size: u64,
        ed2k: &'a str,
    ) -> BoxFuture<'a, Result<FileInfo, AniDbError>>;
    /// Uses `settings.anidb_mylist_state` as the MyList state.
    fn mylist_add<'a>(
        &'a self,
        settings: &'a Settings,
        size: u64,
        ed2k: &'a str,
        viewed: bool,
        update_existing: bool,
    ) -> BoxFuture<'a, Result<MyListAddOutcome, AniDbError>>;
    /// Logs out (if logged in) and drops the connection.
    fn logout(&self) -> BoxFuture<'_, ()>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ClientKey {
    server: String,
    port: u16,
    local_port: u16,
    client_name: String,
    client_version: u32,
    username: Option<String>,
}

impl ClientKey {
    fn from_settings(s: &Settings) -> Self {
        Self {
            server: s.anidb_server.clone(),
            port: s.anidb_port,
            local_port: s.anidb_local_port,
            client_name: s.anidb_client_name.clone(),
            client_version: s.anidb_client_version,
            username: s.anidb_username.clone(),
        }
    }
}

/// Lazily connected [`AniDbClient`], reconnected when the relevant settings change.
pub struct RealAniDb {
    secrets: Arc<dyn SecretStore>,
    client: tokio::sync::Mutex<Option<(ClientKey, Arc<AniDbClient>)>>,
}

impl RealAniDb {
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self {
            secrets,
            client: tokio::sync::Mutex::new(None),
        }
    }

    async fn client(&self, settings: &Settings) -> Result<Arc<AniDbClient>, AniDbError> {
        let key = ClientKey::from_settings(settings);
        let mut guard = self.client.lock().await;
        if let Some((k, c)) = guard.as_ref() {
            if *k == key {
                return Ok(c.clone());
            }
        }
        if let Some((_, old)) = guard.take() {
            old.shutdown().await;
        }
        let client = Arc::new(
            AniDbClient::connect(AniDbConfig::from_settings(settings), self.secrets.clone())
                .await?,
        );
        *guard = Some((key, client.clone()));
        Ok(client)
    }
}

impl AniDbApi for RealAniDb {
    fn login<'a>(&'a self, settings: &'a Settings) -> BoxFuture<'a, Result<(), AniDbError>> {
        async move {
            self.logout().await;
            self.client(settings).await?.login().await
        }
        .boxed()
    }

    fn file_info<'a>(
        &'a self,
        settings: &'a Settings,
        size: u64,
        ed2k: &'a str,
    ) -> BoxFuture<'a, Result<FileInfo, AniDbError>> {
        async move { self.client(settings).await?.file_info(size, ed2k).await }.boxed()
    }

    fn mylist_add<'a>(
        &'a self,
        settings: &'a Settings,
        size: u64,
        ed2k: &'a str,
        viewed: bool,
        update_existing: bool,
    ) -> BoxFuture<'a, Result<MyListAddOutcome, AniDbError>> {
        async move {
            self.client(settings)
                .await?
                .mylist_add(
                    size,
                    ed2k,
                    settings.anidb_mylist_state,
                    viewed,
                    update_existing,
                )
                .await
        }
        .boxed()
    }

    fn logout(&self) -> BoxFuture<'_, ()> {
        async move {
            let old = self.client.lock().await.take();
            if let Some((_, client)) = old {
                client.shutdown().await;
            }
        }
        .boxed()
    }
}

pub trait MalApi: Send + Sync {
    fn login<'a>(
        &'a self,
        opener: &'a dyn UrlOpener,
        cancel: BoxFuture<'a, ()>,
    ) -> BoxFuture<'a, Result<(), MalError>>;
    fn logout(&self) -> BoxFuture<'_, ()>;
    fn is_authenticated(&self) -> BoxFuture<'_, bool>;
    fn update_status(
        &self,
        anime_id: u64,
        watched_episodes: Option<u32>,
        status: Option<MalStatus>,
    ) -> BoxFuture<'_, Result<(), MalError>>;
}

impl MalApi for MalClient {
    fn login<'a>(
        &'a self,
        opener: &'a dyn UrlOpener,
        cancel: BoxFuture<'a, ()>,
    ) -> BoxFuture<'a, Result<(), MalError>> {
        MalClient::login(self, opener, cancel).boxed()
    }

    fn logout(&self) -> BoxFuture<'_, ()> {
        MalClient::logout(self).boxed()
    }

    fn is_authenticated(&self) -> BoxFuture<'_, bool> {
        MalClient::is_authenticated(self).boxed()
    }

    fn update_status(
        &self,
        anime_id: u64,
        watched_episodes: Option<u32>,
        status: Option<MalStatus>,
    ) -> BoxFuture<'_, Result<(), MalError>> {
        async move {
            self.update_my_list_status(anime_id, watched_episodes, status)
                .await
                .map(|_| ())
        }
        .boxed()
    }
}

pub trait OfflineDbProvider: Send + Sync {
    /// Loads the database, downloading it when `force` or when missing/stale and
    /// auto-update is enabled. `progress` reports downloading vs. loading the local file.
    fn load<'a>(
        &'a self,
        settings: &'a Settings,
        force: bool,
        progress: &'a (dyn Fn(LoadPhase) + Sync),
    ) -> BoxFuture<'a, Result<Arc<OfflineDb>, OfflineDbError>>;
    fn local_path(&self) -> Option<PathBuf>;
}

pub struct RealOfflineDb {
    location: Option<DbLocation>,
    source: GithubSource,
}

impl RealOfflineDb {
    pub fn new() -> Self {
        let location = DbLocation::with_default_dir()
            .inspect_err(|e| tracing::warn!(error = %e, "offline database location unavailable"))
            .ok();
        let client = reqwest::Client::builder()
            .timeout(crate::offline_db::OFFLINE_DB_TIMEOUT)
            .build()
            .unwrap_or_else(|e| {
                tracing::warn!(error = %e, "offline database HTTP client setup failed; no timeout");
                reqwest::Client::new()
            });
        Self {
            location,
            source: GithubSource::new(client),
        }
    }
}

impl Default for RealOfflineDb {
    fn default() -> Self {
        Self::new()
    }
}

impl OfflineDbProvider for RealOfflineDb {
    fn load<'a>(
        &'a self,
        settings: &'a Settings,
        force: bool,
        progress: &'a (dyn Fn(LoadPhase) + Sync),
    ) -> BoxFuture<'a, Result<Arc<OfflineDb>, OfflineDbError>> {
        async move {
            let location = self.location.as_ref().ok_or(OfflineDbError::NoDataDir)?;
            OfflineDb::load_or_download(settings, &self.source, location, force, progress).await
        }
        .boxed()
    }

    fn local_path(&self) -> Option<PathBuf> {
        self.location.as_ref().map(DbLocation::path)
    }
}

/// Filesystem mutation primitives the mover cannot verify without real devices.
pub trait FileOps: Send + Sync {
    /// Creates `to` as a new link to `from`; must fail with `AlreadyExists` if `to` exists.
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct StdFileOps;

impl FileOps for StdFileOps {
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::hard_link(from, to)
    }
}

/// Session (in-memory) secrets layered over the persistent store. Reads prefer the session
/// layer; when the persistent store is unavailable writes fall back to the session layer so
/// the app keeps working, but nothing is remembered across restarts.
pub struct LayeredSecrets {
    persistent: Arc<dyn SecretStore>,
    session: InMemorySecretStore,
}

impl LayeredSecrets {
    pub fn new(persistent: Arc<dyn SecretStore>) -> Self {
        Self {
            persistent,
            session: InMemorySecretStore::default(),
        }
    }

    /// Keeps the secret for this session only and removes any remembered copy.
    pub fn set_session_only(&self, key: SecretKey, value: &str) -> Result<(), SecretError> {
        self.session.set(key, value)?;
        if let Err(e) = self.persistent.delete(key) {
            tracing::debug!(key = key.as_str(), error = %e, "could not delete remembered secret");
        }
        Ok(())
    }

    /// Returns `Ok(true)` when remembered, `Ok(false)` when only kept for this session.
    pub fn set_remembered(&self, key: SecretKey, value: &str) -> Result<bool, SecretError> {
        match self.persistent.set(key, value) {
            Ok(()) => {
                self.session.delete(key)?;
                Ok(true)
            }
            Err(e) => {
                tracing::warn!(key = key.as_str(), error = %e, "secret not remembered; kept for this session only");
                self.session.set(key, value)?;
                Ok(false)
            }
        }
    }

    pub fn forget(&self, key: SecretKey) {
        if let Err(e) = self.session.delete(key) {
            tracing::debug!(error = %e, "session secret delete failed");
        }
        if let Err(e) = self.persistent.delete(key) {
            tracing::warn!(key = key.as_str(), error = %e, "could not delete remembered secret");
        }
    }

    /// `None` when the persistent store is unavailable.
    pub fn is_remembered(&self, key: SecretKey) -> Option<bool> {
        match self.persistent.get(key) {
            Ok(v) => Some(v.is_some()),
            Err(_) => None,
        }
    }

    pub fn has(&self, key: SecretKey) -> bool {
        matches!(self.get(key), Ok(Some(v)) if !v.is_empty())
    }
}

impl SecretStore for LayeredSecrets {
    fn get(&self, key: SecretKey) -> Result<Option<String>, SecretError> {
        if let Some(v) = self.session.get(key)? {
            return Ok(Some(v));
        }
        match self.persistent.get(key) {
            Err(SecretError::Unavailable(_)) => Ok(None),
            other => other,
        }
    }

    fn set(&self, key: SecretKey, value: &str) -> Result<(), SecretError> {
        self.set_remembered(key, value).map(|_| ())
    }

    fn delete(&self, key: SecretKey) -> Result<(), SecretError> {
        self.forget(key);
        Ok(())
    }
}
