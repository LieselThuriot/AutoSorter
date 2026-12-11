//! manami-project anime-offline-database: download, staleness and indexed lookup.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use directories::ProjectDirs;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::AsyncWriteExt;

use crate::settings::Settings;

pub const DB_FILE_NAME: &str = "anime-offline-database-minified.json";
pub const META_FILE_NAME: &str = "anime-offline-database.meta.json";
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/manami-project/anime-offline-database/releases/latest";
pub const STALE_AFTER: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// Limit for the offline DB download and for MAL updates waiting on the DB to load.
pub const OFFLINE_DB_TIMEOUT: Duration = Duration::from_secs(2 * 60);
const USER_AGENT: &str = concat!("AutoSorter/", env!("CARGO_PKG_VERSION"));

#[derive(Debug, Error)]
pub enum OfflineDbError {
    #[error("no data directory available on this platform")]
    NoDataDir,
    #[error("offline database is not downloaded and automatic updates are disabled")]
    NotAvailable,
    #[error("I/O error on {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("HTTP request failed: {0}")]
    Http(String),
    #[error("latest release has no '{DB_FILE_NAME}' asset")]
    AssetNotFound,
    #[error("invalid release metadata: {0}")]
    InvalidRelease(String),
    #[error("offline database {path} is not valid: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("background task failed: {0}")]
    Task(String),
}

fn io_err(path: &Path) -> impl FnOnce(std::io::Error) -> OfflineDbError {
    let path = path.to_path_buf();
    move |source| OfflineDbError::Io { path, source }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub url: String,
    pub updated_at: SystemTime,
}

/// What the database load is currently doing, reported through a progress hook.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadPhase {
    Downloading,
    Loading,
}

/// Sidecar stored next to the database; times are unix seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Meta {
    /// `updated_at` of the installed release asset.
    updated_at: u64,
    /// When the release source was last consulted.
    last_checked: u64,
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// HTTP side of the updater; abstracted so tests do not hit the network.
pub trait ReleaseSource: Send + Sync {
    fn latest_asset(&self) -> impl Future<Output = Result<ReleaseAsset, OfflineDbError>> + Send;
    /// Writes the asset to `dest` (which is created/truncated).
    fn download(
        &self,
        asset: &ReleaseAsset,
        dest: &Path,
    ) -> impl Future<Output = Result<(), OfflineDbError>> + Send;
}

#[derive(Deserialize)]
struct GhRelease {
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct GhAsset {
    browser_download_url: String,
    updated_at: String,
}

fn pick_asset(release_json: &[u8]) -> Result<ReleaseAsset, OfflineDbError> {
    let release: GhRelease = serde_json::from_slice(release_json)
        .map_err(|e| OfflineDbError::InvalidRelease(e.to_string()))?;
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.browser_download_url.ends_with(DB_FILE_NAME))
        .ok_or(OfflineDbError::AssetNotFound)?;
    let updated_at = parse_rfc3339_utc(&asset.updated_at).ok_or_else(|| {
        OfflineDbError::InvalidRelease(format!("bad updated_at '{}'", asset.updated_at))
    })?;
    Ok(ReleaseAsset {
        url: asset.browser_download_url,
        updated_at,
    })
}

/// Parses GitHub's `YYYY-MM-DDTHH:MM:SSZ` timestamps.
fn parse_rfc3339_utc(s: &str) -> Option<SystemTime> {
    let s = s.strip_suffix('Z')?;
    let (date, time) = s.split_once('T')?;
    let mut d = date.splitn(3, '-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time = time.split('.').next()?;
    let mut t = time.splitn(3, ':').map(|p| p.parse::<i64>().ok());
    let (hh, mm, ss) = (t.next()??, t.next()??, t.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let secs = u64::try_from(days * 86_400 + hh * 3600 + mm * 60 + ss).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

/// Real GitHub-backed source.
#[derive(Debug, Clone)]
pub struct GithubSource {
    client: reqwest::Client,
}

impl GithubSource {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }
}

fn http_err(e: reqwest::Error) -> OfflineDbError {
    OfflineDbError::Http(e.without_url().to_string())
}

impl ReleaseSource for GithubSource {
    async fn latest_asset(&self) -> Result<ReleaseAsset, OfflineDbError> {
        let body = self
            .client
            .get(LATEST_RELEASE_URL)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(http_err)?
            .bytes()
            .await
            .map_err(http_err)?;
        pick_asset(&body)
    }

    async fn download(&self, asset: &ReleaseAsset, dest: &Path) -> Result<(), OfflineDbError> {
        let resp = self
            .client
            .get(&asset.url)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(http_err)?;
        let mut file = tokio::fs::File::create(dest).await.map_err(io_err(dest))?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(http_err)?;
            file.write_all(&chunk).await.map_err(io_err(dest))?;
        }
        file.flush().await.map_err(io_err(dest))?;
        file.sync_all().await.map_err(io_err(dest))?;
        Ok(())
    }
}

/// Location of the database file.
#[derive(Debug, Clone)]
pub struct DbLocation {
    dir: PathBuf,
}

impl DbLocation {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn with_default_dir() -> Result<Self, OfflineDbError> {
        ProjectDirs::from("net", "autosorter", "AutoSorter")
            .map(|d| Self::new(d.data_dir()))
            .ok_or(OfflineDbError::NoDataDir)
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join(DB_FILE_NAME)
    }

    fn tmp_path(&self) -> PathBuf {
        self.dir.join(format!("{DB_FILE_NAME}.tmp"))
    }

    fn meta_path(&self) -> PathBuf {
        self.dir.join(META_FILE_NAME)
    }

    fn modified(&self) -> Option<SystemTime> {
        std::fs::metadata(self.path())
            .and_then(|m| m.modified())
            .ok()
    }

    pub fn exists(&self) -> bool {
        self.path().is_file()
    }

    fn read_meta(&self) -> Option<Meta> {
        let bytes = std::fs::read(self.meta_path()).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    async fn write_meta(&self, meta: Meta) -> Result<(), OfflineDbError> {
        let path = self.meta_path();
        let tmp = self.dir.join(format!("{META_FILE_NAME}.tmp"));
        let bytes =
            serde_json::to_vec(&meta).map_err(|e| io_err(&path)(std::io::Error::other(e)))?;
        tokio::fs::create_dir_all(&self.dir)
            .await
            .map_err(io_err(&self.dir))?;
        tokio::fs::write(&tmp, &bytes).await.map_err(io_err(&tmp))?;
        if let Err(e) = tokio::fs::rename(&tmp, &path).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(io_err(&path)(e));
        }
        Ok(())
    }

    /// When the release source was last consulted; file mtime for copies without metadata.
    fn last_checked(&self) -> Option<SystemTime> {
        match self.read_meta() {
            Some(m) => Some(UNIX_EPOCH + Duration::from_secs(m.last_checked)),
            None => self.modified(),
        }
    }

    /// Release time of the installed copy; file mtime for copies without metadata.
    fn installed_updated_at(&self) -> Option<u64> {
        if !self.exists() {
            return None;
        }
        match self.read_meta() {
            Some(m) => Some(m.updated_at),
            None => self.modified().map(unix_secs),
        }
    }

    /// Missing, or last checked more than 7 days ago.
    pub fn is_stale(&self) -> bool {
        self.is_stale_at(SystemTime::now())
    }

    fn is_stale_at(&self, now: SystemTime) -> bool {
        match self.last_checked() {
            None => true,
            Some(t) => now.duration_since(t).is_ok_and(|age| age > STALE_AFTER),
        }
    }

    /// Downloads the latest database unless the installed release is at least as new as the asset.
    /// Returns `true` when a new file was downloaded.
    pub async fn update<S: ReleaseSource>(
        &self,
        source: &S,
        progress: &(dyn Fn(LoadPhase) + Sync),
    ) -> Result<bool, OfflineDbError> {
        let asset = source.latest_asset().await?;
        let asset_secs = unix_secs(asset.updated_at);
        let now = unix_secs(SystemTime::now());
        let path = self.path();

        if let Some(installed) = self.installed_updated_at() {
            if installed >= asset_secs {
                self.write_meta(Meta {
                    updated_at: installed,
                    last_checked: now,
                })
                .await?;
                return Ok(false);
            }
        }

        tokio::fs::create_dir_all(&self.dir)
            .await
            .map_err(io_err(&self.dir))?;
        let tmp = self.tmp_path();
        progress(LoadPhase::Downloading);
        if let Err(e) = source.download(&asset, &tmp).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(e);
        }
        if let Err(e) = tokio::fs::rename(&tmp, &path).await {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(io_err(&path)(e));
        }
        self.write_meta(Meta {
            updated_at: asset_secs,
            last_checked: now,
        })
        .await?;
        tracing::info!("downloaded anime-offline-database");
        Ok(true)
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimeSeason {
    #[serde(default)]
    pub season: Option<String>,
    #[serde(default)]
    pub year: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub title: String,
    #[serde(default)]
    pub synonyms: Vec<String>,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub episodes: u32,
    #[serde(default, rename = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub anime_season: Option<AnimeSeason>,
    #[serde(default)]
    pub picture: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
}

fn source_id(sources: &[String], prefix: &str) -> Option<u32> {
    sources.iter().find_map(|s| {
        let rest = s.strip_prefix(prefix)?;
        rest.trim_end_matches('/').parse().ok()
    })
}

const ANIDB_PREFIX: &str = "https://anidb.net/anime/";
const MAL_PREFIX: &str = "https://myanimelist.net/anime/";

impl Entry {
    pub fn anidb_id(&self) -> Option<u32> {
        source_id(&self.sources, ANIDB_PREFIX)
    }

    pub fn mal_id(&self) -> Option<u32> {
        source_id(&self.sources, MAL_PREFIX)
    }
}

#[derive(Deserialize)]
struct DbFile {
    #[serde(default)]
    data: Vec<Entry>,
}

/// Lowercases, replaces non-alphanumerics with spaces and collapses whitespace.
pub fn normalize_title(s: &str) -> String {
    let mapped: String = s
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Debug, Default)]
pub struct OfflineDb {
    entries: Vec<Entry>,
    by_anidb: HashMap<u32, usize>,
    by_mal: HashMap<u32, usize>,
    by_title: HashMap<String, Vec<usize>>,
    by_synonym: HashMap<String, Vec<usize>>,
}

impl OfflineDb {
    pub fn from_entries(entries: Vec<Entry>) -> Self {
        let mut db = OfflineDb::default();
        for (i, e) in entries.iter().enumerate() {
            if let Some(id) = e.anidb_id() {
                db.by_anidb.entry(id).or_insert(i);
            }
            if let Some(id) = e.mal_id() {
                db.by_mal.entry(id).or_insert(i);
            }
            let key = normalize_title(&e.title);
            if !key.is_empty() {
                db.by_title.entry(key).or_default().push(i);
            }
            for syn in &e.synonyms {
                let key = normalize_title(syn);
                if !key.is_empty() {
                    let v = db.by_synonym.entry(key).or_default();
                    if v.last() != Some(&i) {
                        v.push(i);
                    }
                }
            }
        }
        db.entries = entries;
        db
    }

    pub fn from_json(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        let file: DbFile = serde_json::from_slice(bytes)?;
        Ok(Self::from_entries(file.data))
    }

    pub fn load_file_blocking(path: &Path) -> Result<Self, OfflineDbError> {
        let bytes = std::fs::read(path).map_err(io_err(path))?;
        Self::from_json(&bytes).map_err(|source| OfflineDbError::Parse {
            path: path.to_path_buf(),
            source,
        })
    }

    pub async fn load_file(path: PathBuf) -> Result<Arc<Self>, OfflineDbError> {
        tokio::task::spawn_blocking(move || Self::load_file_blocking(&path).map(Arc::new))
            .await
            .map_err(|e| OfflineDbError::Task(e.to_string()))?
    }

    /// Ensures a local copy exists (downloading when `force`, or when missing/stale and
    /// `settings.offline_db_auto_update`), then loads it off the async runtime.
    /// A failed automatic refresh of an existing file falls back to the local copy.
    /// `progress` is told when a download starts and when the local file is being parsed.
    pub async fn load_or_download<S: ReleaseSource>(
        settings: &Settings,
        source: &S,
        location: &DbLocation,
        force: bool,
        progress: &(dyn Fn(LoadPhase) + Sync),
    ) -> Result<Arc<Self>, OfflineDbError> {
        if force {
            location.update(source, progress).await?;
        } else if !location.exists() {
            if !settings.offline_db_auto_update {
                return Err(OfflineDbError::NotAvailable);
            }
            location.update(source, progress).await?;
        } else if settings.offline_db_auto_update && location.is_stale() {
            if let Err(e) = location.update(source, progress).await {
                tracing::warn!("offline database refresh failed, using local copy: {e}");
            }
        }
        progress(LoadPhase::Loading);
        Self::load_file(location.path()).await
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn find_by_anidb_id(&self, id: u32) -> Option<&Entry> {
        self.by_anidb.get(&id).map(|&i| &self.entries[i])
    }

    pub fn find_by_mal_id(&self, id: u32) -> Option<&Entry> {
        self.by_mal.get(&id).map(|&i| &self.entries[i])
    }

    /// Exact normalized match on main titles first, then synonyms; returns the first hit.
    pub fn find_by_title(&self, title: &str) -> Option<&Entry> {
        let key = normalize_title(title);
        self.by_title
            .get(&key)
            .or_else(|| self.by_synonym.get(&key))
            .and_then(|v| v.first())
            .map(|&i| &self.entries[i])
    }

    /// All entries matching the normalized title or a synonym (titles first).
    pub fn find_all_by_title(&self, title: &str) -> Vec<&Entry> {
        let key = normalize_title(title);
        let mut out: Vec<usize> = self.by_title.get(&key).cloned().unwrap_or_default();
        for &i in self.by_synonym.get(&key).into_iter().flatten() {
            if !out.contains(&i) {
                out.push(i);
            }
        }
        out.into_iter().map(|i| &self.entries[i]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    const FIXTURE: &str = include_str!("../tests/fixtures/offline_db_small.json");

    fn no_progress(_: LoadPhase) {}

    struct FakeSource {
        updated_at: SystemTime,
        body: Vec<u8>,
        asset_calls: AtomicUsize,
        downloads: AtomicUsize,
        fail: bool,
    }

    impl FakeSource {
        fn new(updated_at: SystemTime) -> Self {
            Self {
                updated_at,
                body: FIXTURE.as_bytes().to_vec(),
                asset_calls: AtomicUsize::new(0),
                downloads: AtomicUsize::new(0),
                fail: false,
            }
        }
    }

    impl ReleaseSource for FakeSource {
        async fn latest_asset(&self) -> Result<ReleaseAsset, OfflineDbError> {
            self.asset_calls.fetch_add(1, Ordering::SeqCst);
            if self.fail {
                return Err(OfflineDbError::Http("offline".into()));
            }
            Ok(ReleaseAsset {
                url: format!("https://example.invalid/{DB_FILE_NAME}"),
                updated_at: self.updated_at,
            })
        }

        async fn download(&self, _: &ReleaseAsset, dest: &Path) -> Result<(), OfflineDbError> {
            self.downloads.fetch_add(1, Ordering::SeqCst);
            tokio::fs::write(dest, &self.body)
                .await
                .map_err(io_err(dest))
        }
    }

    fn db() -> OfflineDb {
        OfflineDb::from_json(FIXTURE.as_bytes()).expect("fixture")
    }

    #[test]
    fn normalizes_titles() {
        assert_eq!(normalize_title("  Re:Zero  -  Kara! "), "re zero kara");
        assert_eq!(normalize_title("Ōkami_Kakushi"), "ōkami kakushi");
        assert_eq!(normalize_title("!!!"), "");
    }

    #[test]
    fn parses_and_indexes() {
        let db = db();
        assert_eq!(db.len(), 3);
        let e = db.find_by_anidb_id(69).expect("anidb");
        assert_eq!(e.title, "One Piece");
        assert_eq!(e.mal_id(), Some(21));
        assert_eq!(e.anidb_id(), Some(69));
        assert_eq!(e.kind.as_deref(), Some("TV"));
        assert_eq!(e.anime_season.as_ref().and_then(|s| s.year), Some(1999));
        assert_eq!(
            db.find_by_mal_id(21).map(|e| e.title.as_str()),
            Some("One Piece")
        );
        assert!(db.find_by_mal_id(999_999).is_none());
        // Entry without optional fields.
        let bare = db.find_by_title("bare entry").expect("bare");
        assert_eq!(bare.episodes, 0);
        assert!(bare.picture.is_none());
    }

    #[test]
    fn title_lookup_prefers_main_title() {
        let db = db();
        assert_eq!(
            db.find_by_title("one-piece!").map(|e| e.title.as_str()),
            Some("One Piece")
        );
        // "Shared Name" is the main title of one entry and a synonym of another.
        assert_eq!(
            db.find_by_title("shared name").map(|e| e.title.as_str()),
            Some("Shared Name")
        );
        assert_eq!(
            db.find_by_title("WAN PIISU").map(|e| e.title.as_str()),
            Some("One Piece")
        );
        assert_eq!(db.find_all_by_title("shared name").len(), 2);
        assert!(db.find_by_title("nothing").is_none());
    }

    #[test]
    fn picks_minified_asset() {
        let json = format!(
            r#"{{"tag_name":"x","assets":[
              {{"browser_download_url":"https://h/{DB_FILE_NAME}.zst","updated_at":"2026-01-01T00:00:00Z"}},
              {{"browser_download_url":"https://h/{DB_FILE_NAME}","updated_at":"2026-04-07T15:39:57Z"}}]}}"#
        );
        let a = pick_asset(json.as_bytes()).expect("asset");
        assert!(a.url.ends_with(DB_FILE_NAME));
        assert_eq!(
            a.updated_at,
            UNIX_EPOCH + Duration::from_secs(1_775_576_397)
        );
        let none = r#"{"assets":[{"browser_download_url":"https://h/a.json.zst","updated_at":"2026-01-01T00:00:00Z"}]}"#;
        assert!(matches!(
            pick_asset(none.as_bytes()),
            Err(OfflineDbError::AssetNotFound)
        ));
        assert!(matches!(
            pick_asset(b"\"not a release\""),
            Err(OfflineDbError::InvalidRelease(_))
        ));
    }

    #[test]
    fn parses_timestamps() {
        assert_eq!(parse_rfc3339_utc("1970-01-01T00:00:00Z"), Some(UNIX_EPOCH));
        assert_eq!(
            parse_rfc3339_utc("2000-03-01T00:00:01Z"),
            Some(UNIX_EPOCH + Duration::from_secs(951_868_801))
        );
        assert!(parse_rfc3339_utc("2000-13-01T00:00:00Z").is_none());
        assert!(parse_rfc3339_utc("garbage").is_none());
    }

    #[tokio::test]
    async fn download_skip_and_staleness() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loc = DbLocation::new(dir.path().join("data"));
        assert!(loc.is_stale());

        let src = FakeSource::new(SystemTime::now() - Duration::from_secs(60));
        assert!(loc.update(&src, &no_progress).await.expect("update"));
        assert!(loc.exists());
        assert!(!loc.tmp_path().exists());
        assert!(!loc.is_stale());
        assert!(loc.is_stale_at(SystemTime::now() + STALE_AFTER + Duration::from_secs(60)));

        // Local file is newer than the asset: no download.
        assert!(!loc.update(&src, &no_progress).await.expect("update"));
        assert_eq!(src.downloads.load(Ordering::SeqCst), 1);

        // Newer asset: downloads again.
        let newer = FakeSource::new(SystemTime::now() + Duration::from_secs(3600));
        assert!(loc.update(&newer, &no_progress).await.expect("update"));
    }

    #[tokio::test]
    async fn restart_reuses_installed_copy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let settings = Settings::default();
        let src = FakeSource::new(SystemTime::now() - Duration::from_secs(60));
        OfflineDb::load_or_download(
            &settings,
            &src,
            &DbLocation::new(dir.path()),
            false,
            &no_progress,
        )
        .await
        .expect("first run");
        assert_eq!(src.downloads.load(Ordering::SeqCst), 1);
        assert_eq!(src.asset_calls.load(Ordering::SeqCst), 1);

        // Simulated restart: a fresh location on the same directory.
        let db = OfflineDb::load_or_download(
            &settings,
            &src,
            &DbLocation::new(dir.path()),
            false,
            &no_progress,
        )
        .await
        .expect("second run");
        assert_eq!(db.len(), 3);
        assert_eq!(src.downloads.load(Ordering::SeqCst), 1);
        assert_eq!(src.asset_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn same_release_is_not_downloaded_again() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loc = DbLocation::new(dir.path());
        let src = FakeSource::new(SystemTime::now() - Duration::from_secs(60));
        assert!(loc.update(&src, &no_progress).await.expect("first"));
        assert!(!loc.update(&src, &no_progress).await.expect("forced check"));
        assert_eq!(src.asset_calls.load(Ordering::SeqCst), 2);
        assert_eq!(src.downloads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn legacy_copy_without_meta_is_reused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loc = DbLocation::new(dir.path());
        std::fs::write(loc.path(), FIXTURE).expect("write");
        let settings = Settings::default();

        // Fresh mtime: no network at all.
        let src = FakeSource::new(SystemTime::now() - Duration::from_secs(60));
        let db = OfflineDb::load_or_download(&settings, &src, &loc, false, &no_progress)
            .await
            .expect("legacy");
        assert_eq!(db.len(), 3);
        assert_eq!(src.asset_calls.load(Ordering::SeqCst), 0);
        assert_eq!(src.downloads.load(Ordering::SeqCst), 0);

        // Old mtime and an asset no newer than the file: metadata is written, nothing downloaded.
        let old = SystemTime::now() - STALE_AFTER - Duration::from_secs(3600);
        std::fs::OpenOptions::new()
            .write(true)
            .open(loc.path())
            .and_then(|f| f.set_modified(old))
            .expect("mtime");
        let src = FakeSource::new(old - Duration::from_secs(60));
        OfflineDb::load_or_download(&settings, &src, &loc, false, &no_progress)
            .await
            .expect("legacy stale");
        assert_eq!(src.asset_calls.load(Ordering::SeqCst), 1);
        assert_eq!(src.downloads.load(Ordering::SeqCst), 0);
        assert!(loc.meta_path().is_file());
        assert!(!loc.is_stale());
    }

    #[tokio::test]
    async fn progress_reports_download_only_when_downloading() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loc = DbLocation::new(dir.path());
        let phases = Mutex::new(Vec::new());
        let record = |p: LoadPhase| phases.lock().unwrap().push(p);
        let settings = Settings::default();
        let src = FakeSource::new(SystemTime::now() - Duration::from_secs(60));

        OfflineDb::load_or_download(&settings, &src, &loc, false, &record)
            .await
            .expect("download");
        assert_eq!(
            std::mem::take(&mut *phases.lock().unwrap()),
            [LoadPhase::Downloading, LoadPhase::Loading]
        );

        OfflineDb::load_or_download(&settings, &src, &loc, false, &record)
            .await
            .expect("cached");
        assert_eq!(
            std::mem::take(&mut *phases.lock().unwrap()),
            [LoadPhase::Loading]
        );
    }

    #[tokio::test]
    async fn load_or_download_respects_settings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let loc = DbLocation::new(dir.path());
        let src = FakeSource::new(UNIX_EPOCH);
        let off = Settings {
            offline_db_auto_update: false,
            ..Settings::default()
        };
        assert!(matches!(
            OfflineDb::load_or_download(&off, &src, &loc, false, &no_progress).await,
            Err(OfflineDbError::NotAvailable)
        ));

        let db = OfflineDb::load_or_download(&off, &src, &loc, true, &no_progress)
            .await
            .expect("forced");
        assert_eq!(db.len(), 3);

        // Fresh file + failing source: no network needed.
        let failing = FakeSource {
            fail: true,
            ..FakeSource::new(UNIX_EPOCH)
        };
        let db =
            OfflineDb::load_or_download(&Settings::default(), &failing, &loc, false, &no_progress)
                .await
                .expect("cached");
        assert_eq!(db.len(), 3);
        assert!(
            OfflineDb::load_or_download(&off, &failing, &loc, true, &no_progress)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn download_failure_leaves_no_tmp() {
        struct Broken;
        impl ReleaseSource for Broken {
            async fn latest_asset(&self) -> Result<ReleaseAsset, OfflineDbError> {
                Ok(ReleaseAsset {
                    url: String::new(),
                    updated_at: SystemTime::now(),
                })
            }
            async fn download(&self, _: &ReleaseAsset, dest: &Path) -> Result<(), OfflineDbError> {
                tokio::fs::write(dest, b"partial")
                    .await
                    .map_err(io_err(dest))?;
                Err(OfflineDbError::Http("reset".into()))
            }
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let loc = DbLocation::new(dir.path());
        assert!(loc.update(&Broken, &no_progress).await.is_err());
        assert!(!loc.tmp_path().exists());
        assert!(!loc.exists());
        assert!(!loc.meta_path().exists());
    }

    #[tokio::test]
    async fn corrupt_file_is_parse_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join(DB_FILE_NAME);
        std::fs::write(&path, "{nope").expect("write");
        assert!(matches!(
            OfflineDb::load_file(path).await,
            Err(OfflineDbError::Parse { .. })
        ));
    }
}
