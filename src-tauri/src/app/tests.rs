use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::FutureExt;
use tempfile::TempDir;

use super::error::CommandError;
use super::events::{self, EventSink};
use super::mover::{is_cross_device, transfer_file, MoveError, Transfer};
use super::service::{ChangeTypeParams, RenameScope};
use super::services::{AniDbApi, FileOps, LayeredSecrets, MalApi, OfflineDbProvider, StdFileOps};
use super::state::{AniDbConnState, AniDbReason, AppDeps, AppState, ProcessingStatus};
use super::tree::NodeKind;
use crate::anidb::{AniDbError, FileInfo, MyListAddOutcome};
use crate::domain::media::{ItemId, MediaKind, TargetKind};
use crate::domain::plan::{PlanIssue, RealFs};
use crate::hashing::Hasher;
use crate::mal::{MalError, MalStatus, UrlOpener};
use crate::offline_db::{LoadPhase, OfflineDb, OfflineDbError};
use crate::secrets::{InMemorySecretStore, SecretKey, SecretStore};
use crate::settings::Settings;

// ---------- fakes ----------

#[derive(Default)]
struct Recorder(Mutex<Vec<(String, serde_json::Value)>>);

impl EventSink for Recorder {
    fn emit(&self, event: &'static str, payload: serde_json::Value) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((event.to_string(), payload));
    }
}

impl Recorder {
    fn count(&self, name: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(n, _)| n == name)
            .count()
    }
    fn all(&self) -> Vec<(String, serde_json::Value)> {
        self.0.lock().unwrap().clone()
    }
}

struct FakeAniDb {
    secrets: Arc<dyn SecretStore>,
    files: Mutex<HashMap<String, FileInfo>>,
    lookups: AtomicUsize,
    mylist: Mutex<Vec<(String, bool)>>,
    hang: AtomicBool,
    logged_out: AtomicUsize,
}

impl FakeAniDb {
    fn check_auth(&self) -> Result<(), AniDbError> {
        match self.secrets.get(SecretKey::AnidbPassword) {
            Ok(Some(p)) if p == "good" || p == FAKE_PASSWORD => Ok(()),
            Ok(Some(_)) => Err(AniDbError::AuthFailed),
            _ => Err(AniDbError::MissingPassword),
        }
    }
}

impl AniDbApi for FakeAniDb {
    fn login<'a>(&'a self, _: &'a Settings) -> BoxFuture<'a, Result<(), AniDbError>> {
        async move { self.check_auth() }.boxed()
    }

    fn file_info<'a>(
        &'a self,
        _: &'a Settings,
        _size: u64,
        ed2k: &'a str,
    ) -> BoxFuture<'a, Result<FileInfo, AniDbError>> {
        async move {
            self.lookups.fetch_add(1, Ordering::SeqCst);
            if self.hang.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
            self.check_auth()?;
            self.files
                .lock()
                .unwrap()
                .get(ed2k)
                .cloned()
                .ok_or(AniDbError::NotFound)
        }
        .boxed()
    }

    fn mylist_add<'a>(
        &'a self,
        _: &'a Settings,
        _size: u64,
        ed2k: &'a str,
        viewed: bool,
        _update: bool,
    ) -> BoxFuture<'a, Result<MyListAddOutcome, AniDbError>> {
        async move {
            self.check_auth()?;
            self.mylist.lock().unwrap().push((ed2k.to_string(), viewed));
            Ok(MyListAddOutcome::Added { lid: 1 })
        }
        .boxed()
    }

    fn logout(&self) -> BoxFuture<'_, ()> {
        self.logged_out.fetch_add(1, Ordering::SeqCst);
        async {}.boxed()
    }
}

type MalUpdate = (u64, Option<u32>, Option<MalStatus>);

#[derive(Default)]
struct FakeMal {
    authenticated: AtomicBool,
    updates: Mutex<Vec<MalUpdate>>,
}

impl MalApi for FakeMal {
    fn login<'a>(
        &'a self,
        opener: &'a dyn UrlOpener,
        cancel: BoxFuture<'a, ()>,
    ) -> BoxFuture<'a, Result<(), MalError>> {
        async move {
            opener
                .open("https://myanimelist.net/v1/oauth2/authorize")
                .map_err(MalError::Opener)?;
            cancel.await;
            Err(MalError::Cancelled)
        }
        .boxed()
    }
    fn logout(&self) -> BoxFuture<'_, ()> {
        self.authenticated.store(false, Ordering::SeqCst);
        async {}.boxed()
    }
    fn is_authenticated(&self) -> BoxFuture<'_, bool> {
        let v = self.authenticated.load(Ordering::SeqCst);
        async move { v }.boxed()
    }
    fn update_status(
        &self,
        anime_id: u64,
        watched: Option<u32>,
        status: Option<MalStatus>,
    ) -> BoxFuture<'_, Result<(), MalError>> {
        self.updates
            .lock()
            .unwrap()
            .push((anime_id, watched, status));
        async { Ok(()) }.boxed()
    }
}

struct FakeOffline(Option<Arc<OfflineDb>>);

impl OfflineDbProvider for FakeOffline {
    fn load<'a>(
        &'a self,
        _: &'a Settings,
        _: bool,
        progress: &'a (dyn Fn(LoadPhase) + Sync),
    ) -> BoxFuture<'a, Result<Arc<OfflineDb>, OfflineDbError>> {
        progress(LoadPhase::Loading);
        let r = self.0.clone().ok_or(OfflineDbError::NotAvailable);
        async move { r }.boxed()
    }
    fn local_path(&self) -> Option<PathBuf> {
        None
    }
}

/// Reports a download (when `download`) before loading, like a real first-run update.
struct ScriptedOffline {
    db: Arc<OfflineDb>,
    download: bool,
}

impl OfflineDbProvider for ScriptedOffline {
    fn load<'a>(
        &'a self,
        _: &'a Settings,
        _: bool,
        progress: &'a (dyn Fn(LoadPhase) + Sync),
    ) -> BoxFuture<'a, Result<Arc<OfflineDb>, OfflineDbError>> {
        if self.download {
            progress(LoadPhase::Downloading);
        }
        progress(LoadPhase::Loading);
        let db = self.db.clone();
        async move { Ok(db) }.boxed()
    }
    fn local_path(&self) -> Option<PathBuf> {
        None
    }
}

/// Holds every load until `release`, then succeeds or (when `fail`) fails.
struct GatedOffline {
    gate: tokio::sync::Semaphore,
    fail: AtomicBool,
    db: Arc<OfflineDb>,
}

impl GatedOffline {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            gate: tokio::sync::Semaphore::new(0),
            fail: AtomicBool::new(false),
            db: Arc::new(OfflineDb::from_json(OFFLINE_JSON.as_bytes()).unwrap()),
        })
    }
    fn release(&self) {
        self.gate.add_permits(1000);
    }
}

impl OfflineDbProvider for GatedOffline {
    fn load<'a>(
        &'a self,
        _: &'a Settings,
        _: bool,
        progress: &'a (dyn Fn(LoadPhase) + Sync),
    ) -> BoxFuture<'a, Result<Arc<OfflineDb>, OfflineDbError>> {
        progress(LoadPhase::Loading);
        async move {
            let _permit = self.gate.acquire().await;
            if self.fail.load(Ordering::SeqCst) {
                Err(OfflineDbError::NotAvailable)
            } else {
                Ok(self.db.clone())
            }
        }
        .boxed()
    }
    fn local_path(&self) -> Option<PathBuf> {
        None
    }
}

struct CrossDeviceOps;

impl FileOps for CrossDeviceOps {
    fn hard_link(&self, _: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(if cfg!(windows) {
            17
        } else {
            18
        }))
    }
}

/// Simulates another process creating the target right before the move.
struct RacingOps;

impl FileOps for RacingOps {
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::write(to, b"racer")?;
        std::fs::hard_link(from, to)
    }
}

/// Records every link attempt, then delegates to the real filesystem.
#[derive(Default)]
struct RecordingOps(Mutex<Vec<PathBuf>>);

impl FileOps for RecordingOps {
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.0.lock().unwrap().push(to.to_path_buf());
        std::fs::hard_link(from, to)
    }
}

struct Harness {
    state: Arc<AppState>,
    events: Arc<Recorder>,
    anidb: Arc<FakeAniDb>,
    mal: Arc<FakeMal>,
    dir: TempDir,
}

const OFFLINE_JSON: &str = r#"{"data":[
  {"title":"Cowboy Bebop","sources":["https://anidb.net/anime/23","https://myanimelist.net/anime/1"],
   "episodes":2,"thumbnail":"https://cdn.example/bebop.jpg"},
  {"title":"Local Show","sources":["https://myanimelist.net/anime/99"],"episodes":12}
]}"#;

struct Opts {
    persistent: Arc<dyn SecretStore>,
    file_ops: Arc<dyn FileOps>,
    settings: Box<dyn Fn(&Path) -> Settings>,
    offline: Option<Arc<dyn OfflineDbProvider>>,
}

impl Default for Opts {
    fn default() -> Self {
        Self {
            persistent: Arc::new(InMemorySecretStore::default()),
            file_ops: Arc::new(StdFileOps),
            settings: Box::new(base_settings),
            offline: None,
        }
    }
}

fn base_settings(root: &Path) -> Settings {
    Settings {
        tv_path: Some(root.join("lib").join("TV")),
        movies_path: Some(root.join("lib").join("Movies")),
        anime_path: Some(root.join("lib").join("Anime")),
        anime_movies_path: Some(root.join("lib").join("AnimeMovies")),
        threads: 2,
        anidb_enabled: false,
        anidb_auto_add_to_mylist: false,
        anidb_set_as_watched: false,
        mal_enabled: false,
        offline_db_auto_update: false,
        ..Settings::default()
    }
}

fn harness_with(opts: Opts) -> Harness {
    let dir = TempDir::new().unwrap();
    let root = crate::app::scan::canonical(dir.path()).unwrap();
    std::fs::create_dir_all(root.join("in")).unwrap();
    let secrets = Arc::new(LayeredSecrets::new(opts.persistent));
    let events = Arc::new(Recorder::default());
    let anidb = Arc::new(FakeAniDb {
        secrets: secrets.clone(),
        files: Mutex::default(),
        lookups: AtomicUsize::new(0),
        mylist: Mutex::default(),
        hang: AtomicBool::new(false),
        logged_out: AtomicUsize::new(0),
    });
    let mal = Arc::new(FakeMal::default());
    let db = OfflineDb::from_json(OFFLINE_JSON.as_bytes()).unwrap();
    let opener = |url: &str| -> Result<(), String> {
        assert!(url.starts_with("https://myanimelist.net/"));
        Ok(())
    };
    let state = AppState::new(AppDeps {
        settings: (opts.settings)(&root),
        settings_store: None,
        secrets,
        events: events.clone(),
        anidb: anidb.clone(),
        mal: mal.clone(),
        offline: opts
            .offline
            .unwrap_or_else(|| Arc::new(FakeOffline(Some(Arc::new(db))))),
        file_ops: opts.file_ops,
        fs_probe: Arc::new(RealFs),
        opener: Arc::new(opener),
    });
    Harness {
        state,
        events,
        anidb,
        mal,
        dir,
    }
}

fn harness() -> Harness {
    harness_with(Opts::default())
}

impl Harness {
    fn root(&self) -> PathBuf {
        crate::app::scan::canonical(self.dir.path()).unwrap()
    }

    fn file(&self, rel: &str, content: &[u8]) -> PathBuf {
        let p = self.root().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, content).unwrap();
        p
    }

    async fn add(&self, paths: &[&Path]) -> super::service::AddSummary {
        self.state
            .add_paths(
                paths
                    .iter()
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect(),
            )
            .await
            .unwrap()
    }

    fn id_of(&self, file_name: &str) -> ItemId {
        let s = self.state.session();
        s.items
            .values()
            .find(|e| e.item.path.file_name().unwrap().to_string_lossy() == file_name)
            .map(|e| e.item.id)
            .unwrap_or_else(|| panic!("no item {file_name}"))
    }

    fn status(&self, id: ItemId) -> ProcessingStatus {
        self.state.session().items[&id].status.clone()
    }

    async fn wait_for(&self, id: ItemId, pred: impl Fn(&ProcessingStatus) -> bool) {
        for _ in 0..500 {
            if pred(&self.status(id)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("timed out; status = {:?}", self.status(id));
    }

    fn register_anidb(&self, content: &[u8], info: FileInfo) {
        let mut h = Hasher::new();
        h.update(content);
        let hashes = h.finish();
        self.anidb.files.lock().unwrap().insert(hashes.ed2k, info);
    }

    async fn enable_anidb(&self) {
        let mut s = self.state.settings();
        s.anidb_enabled = true;
        s.anidb_username = Some("user".into());
        self.state.save_settings(s).await.unwrap();
    }
}

fn bebop_info(epno: &str) -> FileInfo {
    FileInfo {
        fid: 10,
        aid: 23,
        eid: 5,
        romaji_name: "Cowboy Bebop".into(),
        english_name: "Cowboy Bebop".into(),
        epno: epno.into(),
        episode_english: "Asteroid Blues".into(),
        group_name: "Grp".into(),
        source: "DVD".into(),
        video_resolution: "640x480".into(),
        video_codec: "H264/AVC".into(),
        anime_total_episodes: Some(26),
        ..FileInfo::default()
    }
}

// ---------- support for CLI tests ----------

pub(crate) const FAKE_PASSWORD: &str = "s3cr3t-PW-123";
pub(crate) const FAKE_MAL_TOKEN: &str = "t0k3n-MAL-456";

/// Fake AniDB/MAL handles for asserting list updates from outside this module.
pub(crate) struct CliFakes {
    anidb: Arc<FakeAniDb>,
    mal: Arc<FakeMal>,
    events: Arc<Recorder>,
    offline: Arc<GatedOffline>,
}

impl CliFakes {
    /// Makes the offline anime database load succeed now.
    pub(crate) fn release_offline(&self) {
        self.offline.release();
    }
    /// Makes the offline anime database load fail now.
    pub(crate) fn fail_offline(&self) {
        self.offline.fail.store(true, Ordering::SeqCst);
        self.offline.release();
    }
    /// Releases the offline anime database load after `delay`.
    pub(crate) fn release_offline_after(&self, delay: Duration) {
        let offline = self.offline.clone();
        tokio::spawn(async move {
            tokio::time::sleep(delay).await;
            offline.release();
        });
    }
    /// Registers a file whose anime has no entry in the offline database.
    pub(crate) fn register_unknown_anime(&self, content: &[u8]) {
        let mut h = Hasher::new();
        h.update(content);
        self.anidb.files.lock().unwrap().insert(
            h.finish().ed2k,
            FileInfo {
                aid: 777,
                romaji_name: "Unknown Show".into(),
                english_name: "Unknown Show".into(),
                ..bebop_info("01")
            },
        );
    }
    pub(crate) fn register_bebop(&self, content: &[u8], epno: &str) {
        let mut h = Hasher::new();
        h.update(content);
        self.anidb
            .files
            .lock()
            .unwrap()
            .insert(h.finish().ed2k, bebop_info(epno));
    }
    pub(crate) fn mylist_adds(&self) -> usize {
        self.anidb.mylist.lock().unwrap().len()
    }
    pub(crate) fn mal_updates(&self) -> usize {
        self.mal.updates.lock().unwrap().len()
    }
    pub(crate) fn events_json(&self) -> String {
        serde_json::to_string(&self.events.all()).unwrap()
    }
}

/// Test dependencies with fake services; credentials are stored as if remembered by the GUI.
/// The offline database load stays pending until `release_offline`/`fail_offline`.
pub(crate) fn cli_deps(settings: Settings, credentials: bool) -> (AppDeps, CliFakes) {
    let persistent = Arc::new(InMemorySecretStore::default());
    if credentials {
        persistent
            .set(SecretKey::AnidbPassword, FAKE_PASSWORD)
            .unwrap();
        persistent.set(SecretKey::MalToken, FAKE_MAL_TOKEN).unwrap();
    }
    let secrets = Arc::new(LayeredSecrets::new(persistent));
    let events = Arc::new(Recorder::default());
    let anidb = Arc::new(FakeAniDb {
        secrets: secrets.clone(),
        files: Mutex::default(),
        lookups: AtomicUsize::new(0),
        mylist: Mutex::default(),
        hang: AtomicBool::new(false),
        logged_out: AtomicUsize::new(0),
    });
    let mal = Arc::new(FakeMal::default());
    mal.authenticated.store(credentials, Ordering::SeqCst);
    let offline = GatedOffline::new();
    let opener = |_: &str| -> Result<(), String> { Err("no browser".into()) };
    let deps = AppDeps {
        settings,
        settings_store: None,
        secrets,
        events: events.clone(),
        anidb: anidb.clone(),
        mal: mal.clone(),
        offline: offline.clone(),
        file_ops: Arc::new(StdFileOps),
        fs_probe: Arc::new(RealFs),
        opener: Arc::new(opener),
    };
    (
        deps,
        CliFakes {
            anidb,
            mal,
            events,
            offline,
        },
    )
}

pub(crate) fn cli_base_settings(root: &Path) -> Settings {
    base_settings(root)
}

// ---------- add / tree / change type ----------

#[tokio::test]
async fn add_paths_mixed_files_folders_unsupported_duplicates() {
    let h = harness();
    let ep = h.file("in/Show.S01E01.mkv", b"a");
    h.file("in/Show.S01E01.en.srt", b"sub");
    h.file("in/nested/deeper/Movie.2001.mp4", b"m");
    h.file("in/nested/readme.nfo", b"x");
    let orphan = h.file("other/lonely.srt", b"s");
    let missing = h.root().join("in").join("missing.mkv");

    let s = h.add(&[&h.root().join("in"), &ep, &missing, &orphan]).await;
    assert_eq!(s.added, 2);
    assert_eq!(s.subtitles_attached, 1);
    assert_eq!(s.unattached_subtitles.len(), 1);
    assert_eq!(s.skipped_unsupported, 1);
    assert_eq!(s.duplicates, 1, "file also inside the dropped folder");
    assert_eq!(s.errors.len(), 1);

    let again = h.add(&[&h.root().join("in")]).await;
    assert_eq!(again.added, 0);
    assert_eq!(again.duplicates, 3, "two videos + attached subtitle");
    assert_eq!(h.state.session().items.len(), 2);
}

#[tokio::test]
async fn tree_groups_case_insensitively_and_sorts() {
    let h = harness();
    let a = h.file("in/Show.S01E02.mkv", b"a");
    let b = h.file("in/show.S01E01.mkv", b"b");
    let c = h.file("in/Show.S02E01.mkv", b"c");
    h.file("in/Show.S01E02.en.srt", b"s");
    let m = h.file("in/Zed (1999).mkv", b"m");
    let m2 = h.file("in/Alpha (2000).mkv", b"m2");
    h.add(&[&a, &b, &c, &m, &m2, &h.root().join("in/Show.S01E02.en.srt")])
        .await;

    let tree = h.state.get_tree();
    let kinds: Vec<_> = tree.roots.iter().map(|n| n.kind).collect();
    assert_eq!(kinds, [NodeKind::TvShow, NodeKind::Movie, NodeKind::Movie]);
    assert_eq!(tree.roots[1].label, "Alpha (2000)");
    let show = &tree.roots[0];
    assert_eq!(show.item_ids.len(), 3);
    assert_eq!(show.children.len(), 2);
    assert_eq!(show.children[0].label, "Season 01");
    let s1 = &show.children[0].children;
    assert_eq!(s1.len(), 2);
    assert!(s1[0].source.as_ref().unwrap().ends_with("show.S01E01.mkv"));
    assert_eq!(s1[1].children.len(), 1);
    assert_eq!(s1[1].children[0].kind, NodeKind::Subtitle);
    assert!(s1[1].children[0]
        .destination
        .as_ref()
        .unwrap()
        .ends_with("Show.S01E02.en.srt"));
    assert!(s1[0].destination.is_some());
    assert_eq!(tree.counts.total, 5);
    assert_eq!(tree.counts.actionable, 5);
    serde_json::to_value(&tree).unwrap();
}

#[tokio::test]
async fn change_type_round_trips_and_bulk() {
    let h = harness();
    let a = h.file("in/Show.S01E03.mkv", b"a");
    let b = h.file("in/Show.S01E04.mkv", b"b");
    h.add(&[&a, &b]).await;
    let (ia, ib) = (h.id_of("Show.S01E03.mkv"), h.id_of("Show.S01E04.mkv"));

    h.state
        .change_type(&[ia, ib], TargetKind::Movie, &ChangeTypeParams::default())
        .unwrap();
    assert!(matches!(
        h.state.session().items[&ia].item.kind,
        MediaKind::Movie { .. }
    ));
    h.state
        .change_type(
            &[ia],
            TargetKind::TvEpisode,
            &ChangeTypeParams {
                show: Some("Other".into()),
                season: Some(2),
                episode: Some("5-6".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        h.state.session().items[&ia].item.kind,
        MediaKind::TvEpisode {
            show: "Other".into(),
            season: 2,
            episodes: vec![5, 6]
        }
    );

    // To anime with AniDB disabled: offline info only, ends as NeedsAniDbData.
    h.state
        .change_type(
            &[ib],
            TargetKind::AnimeEpisode,
            &ChangeTypeParams {
                show: Some("Local Show".into()),
                episode: Some("04".into()),
                ..Default::default()
            },
        )
        .unwrap();
    h.wait_for(ib, |s| {
        matches!(
            s,
            ProcessingStatus::NeedsAniDbData {
                reason: AniDbReason::Disabled,
                ..
            }
        )
    })
    .await;
    for _ in 0..100 {
        if h.state.session().items[&ib].extras.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let extras = h.state.session().items[&ib].extras.clone().unwrap();
    assert_eq!(extras.mal_id, Some(99));
    assert_eq!(extras.total_episodes, 12);
    assert_eq!(h.anidb.lookups.load(Ordering::SeqCst), 0);

    let err = h
        .state
        .change_type(&[999], TargetKind::Movie, &ChangeTypeParams::default())
        .unwrap_err();
    assert_eq!(err.code, "notFound");
    let err = h
        .state
        .change_type(
            &[ia],
            TargetKind::TvEpisode,
            &ChangeTypeParams {
                episode: Some("x".into()),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert_eq!(err.code, "invalidArgument");
}

#[tokio::test]
async fn rename_rules() {
    let h = harness();
    let a = h.file("in/Show.S01E01.mkv", b"a");
    let b = h.file("in/SHOW.S01E02.mkv", b"b");
    h.add(&[&a, &b]).await;
    let ia = h.id_of("Show.S01E01.mkv");
    h.state
        .rename(ia, "Better Name", RenameScope::Group)
        .unwrap();
    let names: Vec<String> = h
        .state
        .session()
        .items
        .values()
        .map(|e| e.item.kind.primary_name().to_string())
        .collect();
    assert_eq!(names, ["Better Name", "Better Name"]);
    assert_eq!(
        h.state
            .rename(ia, "  ", RenameScope::Group)
            .unwrap_err()
            .code,
        "invalidArgument"
    );

    h.state.session().items.get_mut(&ia).unwrap().item.kind = MediaKind::AnimeEpisode {
        show: "X".into(),
        episode: "01".into(),
    };
    h.state
        .session()
        .items
        .get_mut(&ia)
        .unwrap()
        .item
        .set_anime_info(Default::default());
    assert_eq!(
        h.state
            .rename(ia, "Y", RenameScope::Group)
            .unwrap_err()
            .code,
        "notRenamable"
    );
}

#[tokio::test]
async fn rename_single_tv_episode_sets_file_stem_and_subtitles_follow() {
    let h = harness();
    let a = h.file("in/Show.S01E01.mkv", b"a");
    let b = h.file("in/Show.S01E02.mkv", b"b");
    let s = h.file("in/Show.S01E01.en.srt", b"s");
    h.add(&[&a, &b, &s]).await;
    let ia = h.id_of("Show.S01E01.mkv");
    h.state
        .rename(ia, "Pilot: Part 1", RenameScope::Item)
        .unwrap();
    {
        let session = h.state.session();
        assert_eq!(
            session.items[&ia].item.custom_stem.as_deref(),
            Some("Pilot: Part 1")
        );
        assert!(session
            .items
            .values()
            .all(|e| e.item.kind.primary_name() == "Show"));
    }
    let tree = h.state.get_tree();
    let ep = &tree.roots[0].children[0].children[0];
    assert!(ep.can_rename);
    assert!(tree.roots[0].children[0].can_rename);
    assert_eq!(ep.item.as_ref().unwrap().stem, "Pilot: Part 1");

    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 2, "{r:?}");
    let dir = h.root().join("lib/TV/Show/Season 01");
    assert!(dir.join("Pilot  Part 1.mkv").is_file());
    assert!(dir.join("Pilot  Part 1.en.srt").is_file());
    assert!(dir.join("Show.S01E02.mkv").is_file());
}

#[tokio::test]
async fn preferred_subtitle_languages_filter_intake() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            preferred_subtitle_languages: vec!["en".into()],
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.file("in/Show.S01E01.mkv", b"v");
    h.file("in/Show.S01E01.en.srt", b"en");
    h.file("in/Show.S01E01.nl.srt", b"nl");
    h.file("in/Show.S01E01.srt", b"und");
    let s = h.add(&[&h.root().join("in")]).await;
    assert_eq!(s.subtitles_attached, 1);
    assert_eq!(s.skipped_subtitle_languages, 2);
    assert!(s.unattached_subtitles.is_empty());
    let id = h.id_of("Show.S01E01.mkv");
    let langs: Vec<String> = h.state.session().items[&id]
        .item
        .subtitles
        .iter()
        .map(|s| s.language.clone())
        .collect();
    assert_eq!(langs, ["en"]);

    let de = h.file("x/other.de.srt", b"de");
    let r = h
        .state
        .attach_subtitle_paths(id, &[de.to_string_lossy().into_owned()])
        .unwrap();
    assert_eq!(r.subtitles_attached, 0);
    assert_eq!(r.skipped_subtitle_languages, 1);
}

#[tokio::test]
async fn undetermined_language_listed_in_preferences_is_kept() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            preferred_subtitle_languages: vec!["en".into(), "und".into()],
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.file("in/Show.S01E01.mkv", b"v");
    h.file("in/Show.S01E01.en.srt", b"en");
    h.file("in/Show.S01E01.nl.srt", b"nl");
    h.file("in/Show.S01E01.srt", b"und");
    let s = h.add(&[&h.root().join("in")]).await;
    assert_eq!(s.subtitles_attached, 2);
    assert_eq!(s.skipped_subtitle_languages, 1);
    assert!(s.unattached_subtitles.is_empty());
    let id = h.id_of("Show.S01E01.mkv");
    let mut langs: Vec<String> = h.state.session().items[&id]
        .item
        .subtitles
        .iter()
        .map(|s| s.language.clone())
        .collect();
    langs.sort();
    assert_eq!(langs, ["en", "und"]);
}

#[tokio::test]
async fn undetermined_subtitles_must_match_video_stem_when_und_preferred() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            preferred_subtitle_languages: vec!["en".into(), "und".into()],
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.file("in/X.mkv", b"v");
    h.file("in/X.srt", b"und");
    h.file("in/X.und.srt", b"und");
    h.file("in/Subs/English.srt", b"en");
    h.file("in/random.srt", b"und");
    let s = h.add(&[&h.root().join("in")]).await;
    assert_eq!(s.subtitles_attached, 3);
    assert_eq!(s.skipped_subtitle_languages, 1);
    assert!(s.unattached_subtitles.is_empty());
    let id = h.id_of("X.mkv");
    let session = h.state.session();
    let mut targets: Vec<String> = session.items[&id]
        .item
        .subtitles
        .iter()
        .map(|s| s.target_stem("X"))
        .collect();
    targets.sort();
    assert_eq!(targets, ["X", "X.en", "X.und"]);
}

#[tokio::test]
async fn empty_preferred_subtitle_languages_accept_all() {
    let h = harness();
    h.file("in/Show.S01E01.mkv", b"v");
    h.file("in/Show.S01E01.en.srt", b"en");
    h.file("in/Show.S01E01.nl.srt", b"nl");
    h.file("in/Show.S01E01.srt", b"und");
    let s = h.add(&[&h.root().join("in")]).await;
    assert_eq!(s.subtitles_attached, 3);
    assert_eq!(s.skipped_subtitle_languages, 0);
}

#[tokio::test]
async fn auto_add_after_lookup_updates_lists_once() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            anidb_auto_add_after_lookup: true,
            anidb_auto_add_to_mylist: true,
            anidb_set_as_watched: true,
            mal_enabled: true,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.mal.authenticated.store(true, Ordering::SeqCst);
    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    let c = b"episode one".to_vec();
    h.register_anidb(&c, bebop_info("01"));
    h.file("in/[G] Cowboy Bebop - 01.mkv", &c);
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of("[G] Cowboy Bebop - 01.mkv");
    h.wait_for(id, |s| *s == ProcessingStatus::Ready).await;
    for _ in 0..200 {
        if h.state.session().items[&id].added_to_mylist && !h.mal.updates.lock().unwrap().is_empty()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 1);
    assert_eq!(
        h.mal.updates.lock().unwrap().clone(),
        [(1, Some(1), Some(MalStatus::Watching))]
    );

    // Moving afterwards does not add again.
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1, "{r:?}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 1);
    assert_eq!(h.mal.updates.lock().unwrap().len(), 1);

    // Manual "Set as watched" re-sends and updates MAL again.
    let m = h.state.mylist_add(&[id], true).await;
    assert_eq!(m.added, 1, "{m:?}");
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 2);
    assert_eq!(h.mal.updates.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn wait_for_background_covers_post_move_list_updates() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            anidb_auto_add_to_mylist: true,
            anidb_set_as_watched: true,
            mal_enabled: true,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.mal.authenticated.store(true, Ordering::SeqCst);
    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    let c = b"episode one".to_vec();
    h.register_anidb(&c, bebop_info("01"));
    h.file("in/[G] Cowboy Bebop - 01.mkv", &c);
    h.add(&[&h.root().join("in")]).await;
    h.state.wait_until_idle().await;
    h.state.wait_for_background().await;
    assert!(h.anidb.mylist.lock().unwrap().is_empty());

    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1, "{r:?}");
    h.state.wait_for_background().await;
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 1);
    assert_eq!(
        h.mal.updates.lock().unwrap().clone(),
        [(1, Some(1), Some(MalStatus::Watching))]
    );
    assert_eq!(h.state.background.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn manual_mylist_updates_mal_without_anidb() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            mal_enabled: true,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.mal.authenticated.store(true, Ordering::SeqCst);
    h.file("in/[G] Cowboy Bebop - 01.mkv", b"x");
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of("[G] Cowboy Bebop - 01.mkv");
    for _ in 0..200 {
        if h.state.session().items[&id]
            .extras
            .as_ref()
            .is_some_and(|x| x.mal_id.is_some())
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    h.state
        .session()
        .items
        .get_mut(&id)
        .unwrap()
        .item
        .set_anime_info(crate::domain::media::AnimeFileInfo {
            epno: "1".into(),
            romaji: "Cowboy Bebop".into(),
            ..Default::default()
        });
    let m = h.state.mylist_add(&[id], true).await;
    assert_eq!(m.added, 1, "{m:?}");
    assert!(h.anidb.mylist.lock().unwrap().is_empty());
    assert_eq!(
        h.mal.updates.lock().unwrap().clone(),
        [(1, Some(1), Some(MalStatus::Watching))]
    );

    // Not connected and AniDB disabled: reported as a failure.
    h.mal.authenticated.store(false, Ordering::SeqCst);
    let m = h.state.mylist_add(&[id], true).await;
    assert_eq!(m.added, 0);
    assert_eq!(m.failed.len(), 1);
}

#[tokio::test]
async fn attach_and_detach_subtitles() {
    let h = harness();
    let v = h.file("in/a/Movie (2000).mkv", b"v");
    let sub = h.file("elsewhere/whatever.en.srt", b"s");
    h.add(&[&v]).await;
    let id = h.id_of("Movie (2000).mkv");
    let r = h
        .state
        .attach_subtitle_paths(
            id,
            &[
                sub.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            ],
        )
        .unwrap();
    assert_eq!(r.subtitles_attached, 1);
    assert_eq!(r.skipped_unsupported, 1);
    assert_eq!(h.state.session().items[&id].item.subtitles.len(), 1);
    h.state.detach_subtitle(id, &sub.to_string_lossy()).unwrap();
    assert!(h.state.session().items[&id].item.subtitles.is_empty());
    assert!(h.state.detach_subtitle(id, &sub.to_string_lossy()).is_err());
}

// ---------- planning / apply ----------

#[tokio::test]
async fn tree_hides_target_exists_while_item_is_moving() {
    let h = harness();
    let m = h.file("in/Film (2001).mkv", b"m");
    h.add(&[&m]).await;
    let entry = h.state.preview_plan(None).entries.remove(0);
    let dest = entry.destination.expect("destination");
    std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
    std::fs::write(&dest, b"partial").unwrap();

    let issues = |h: &Harness| h.state.get_tree().roots[0].issues.clone();
    assert!(matches!(issues(&h)[..], [PlanIssue::TargetExists { .. }]));

    h.state
        .session()
        .items
        .get_mut(&entry.item_id)
        .unwrap()
        .status = ProcessingStatus::Moving;
    let node = h.state.get_tree().roots[0].clone();
    assert!(node.issues.is_empty());
    assert_eq!(node.destination.as_deref(), Some(dest.as_path()));
}

#[tokio::test]
async fn preview_plan_surfaces_issues() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            movies_path: None,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    let m = h.file("in/Film (2001).mkv", b"m");
    let a = h.file("in/x/Show.S01E01.mkv", b"a");
    let b = h.file("in/y/Show.S01E01.mkv", b"b");
    h.add(&[&m, &a, &b]).await;
    let p = h.state.preview_plan(None);
    assert_eq!(p.actionable, 0);
    assert_eq!(p.blocked, 3);
    let film = p.entries.iter().find(|e| e.source == m).unwrap();
    assert!(matches!(
        film.issues[..],
        [PlanIssue::MissingLibraryPath {
            kind: TargetKind::Movie
        }]
    ));
    assert!(film.issue_messages[0].contains("library"));
    assert!(p
        .entries
        .iter()
        .filter(|e| e.source != m)
        .all(|e| matches!(e.issues[..], [PlanIssue::DuplicateTarget { .. }])));

    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 0);
    assert_eq!(r.skipped.len(), 3);
    assert!(m.exists());
}

#[tokio::test]
async fn apply_moves_with_subtitles_and_skips_needs_anidb() {
    let h = harness();
    let v = h.file("in/Show.S01E01.mkv", b"video");
    let s = h.file("in/Show.S01E01.eng.srt", b"sub");
    let anime = h.file("in/[G] Some Anime - 01 [720p].mkv", b"anime");
    h.add(&[&h.root().join("in")]).await;
    let aid = h.id_of("[G] Some Anime - 01 [720p].mkv");
    h.wait_for(aid, |s| {
        matches!(s, ProcessingStatus::NeedsAniDbData { .. })
    })
    .await;

    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1);
    assert_eq!(r.copied, 0);
    assert!(r.failed.is_empty());
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].id, aid);
    assert!(r.skipped[0].reason.contains("AniDB"));

    let dest_dir = h.root().join("lib/TV/Show/Season 01");
    assert!(dest_dir.join("Show.S01E01.mkv").is_file());
    assert!(
        dest_dir.join("Show.S01E01.en.srt").is_file(),
        "subtitle renamed"
    );
    assert!(!v.exists() && !s.exists());
    assert!(anime.exists());
    let vid = h.id_of("Show.S01E01.mkv");
    assert_eq!(h.status(vid), ProcessingStatus::Done);
    assert!(h.events.count(events::APPLY_PROGRESS) >= 2);

    assert_eq!(h.state.clear_done(), 1);
    assert_eq!(h.state.session().items.len(), 1);
}

#[tokio::test]
async fn copy_mode_keeps_source_and_target_exists_is_skipped() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            copy_files: true,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    let v = h.file("in/Movie A (2000).mkv", b"aaaa");
    let w = h.file("in/Movie B (2001).mkv", b"bbbb");
    h.file("lib/Movies/Movie B/Movie B (2001).mkv", b"existing");
    h.add(&[&v, &w]).await;
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.copied, 1);
    assert_eq!(r.moved, 0);
    assert!(v.exists());
    assert!(h
        .root()
        .join("lib/Movies/Movie A/Movie A (2000).mkv")
        .is_file());
    assert_eq!(r.skipped.len(), 1);
    assert!(r.skipped[0].reason.contains("target exists"));
    assert_eq!(
        std::fs::read(h.root().join("lib/Movies/Movie B/Movie B (2001).mkv")).unwrap(),
        b"existing"
    );
}

fn find_item_node(nodes: &[super::tree::TreeNode], id: ItemId) -> Option<super::tree::TreeNode> {
    for n in nodes {
        if n.id == format!("item:{id}") {
            return Some(n.clone());
        }
        if let Some(found) = find_item_node(&n.children, id) {
            return Some(found);
        }
    }
    None
}

#[tokio::test]
async fn tree_shows_new_paths_after_move_apply() {
    let h = harness();
    let v = h.file("in/Show.S01E01.mkv", b"video");
    h.file("in/Show.S01E01.eng.srt", b"sub");
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of("Show.S01E01.mkv");
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1);

    let dest_dir = h.root().join("lib/TV/Show/Season 01");
    let node = find_item_node(&h.state.get_tree().roots, id).expect("item node");
    assert_eq!(node.status, Some(ProcessingStatus::Done));
    assert_eq!(
        node.source.as_deref(),
        Some(dest_dir.join("Show.S01E01.mkv").as_path())
    );
    assert!(node.destination.is_none());
    assert_eq!(node.children.len(), 1);
    let sub = &node.children[0];
    assert_eq!(
        sub.source.as_deref(),
        Some(dest_dir.join("Show.S01E01.en.srt").as_path())
    );
    assert!(sub.destination.is_none());
    assert!(!v.exists());
}

#[tokio::test]
async fn tree_shows_copy_destination_after_copy_apply() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            copy_files: true,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    let v = h.file("in/Show.S01E01.mkv", b"video");
    let s = h.file("in/Show.S01E01.eng.srt", b"sub");
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of("Show.S01E01.mkv");
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.copied, 1);

    let dest_dir = h.root().join("lib/TV/Show/Season 01");
    let node = find_item_node(&h.state.get_tree().roots, id).expect("item node");
    assert_eq!(node.status, Some(ProcessingStatus::Done));
    assert_eq!(node.source.as_deref(), Some(v.as_path()));
    assert_eq!(
        node.destination.as_deref(),
        Some(dest_dir.join("Show.S01E01.mkv").as_path())
    );
    let sub = &node.children[0];
    assert_eq!(sub.source.as_deref(), Some(s.as_path()));
    assert_eq!(
        sub.destination.as_deref(),
        Some(dest_dir.join("Show.S01E01.en.srt").as_path())
    );
}

#[tokio::test]
async fn preview_plan_scoped_to_ids_keeps_cross_item_conflicts() {
    let h = harness();
    let m = h.file("in/Film (2001).mkv", b"m");
    let a = h.file("in/x/Show.S01E01.mkv", b"a");
    let b = h.file("in/y/Show.S01E01.mkv", b"b");
    h.add(&[&m, &a, &b]).await;
    let ids = |p: &std::path::Path| {
        h.state
            .session()
            .items
            .values()
            .find(|e| e.item.path == p)
            .unwrap()
            .item
            .id
    };
    let (mid, aid) = (ids(&m), ids(&a));

    let p = h.state.preview_plan(Some(&[aid]));
    assert_eq!(p.entries.len(), 1);
    assert_eq!(p.entries[0].item_id, aid);
    assert_eq!((p.actionable, p.blocked), (0, 1));
    assert!(matches!(
        p.entries[0].issues[..],
        [PlanIssue::DuplicateTarget { .. }]
    ));

    let p = h.state.preview_plan(Some(&[mid]));
    assert_eq!(p.entries.len(), 1);
    assert_eq!(p.entries[0].item_id, mid);
    assert_eq!((p.actionable, p.blocked), (1, 0));

    let p = h.state.preview_plan(None);
    assert_eq!(p.entries.len(), 3);
    assert_eq!((p.actionable, p.blocked), (1, 2));
}

#[tokio::test]
async fn apply_with_ids_only_moves_selected() {
    let h = harness();
    let a = h.file("in/Movie A (2000).mkv", b"a");
    let b = h.file("in/Movie B (2001).mkv", b"b");
    h.add(&[&a, &b]).await;
    let aid = h.id_of("Movie A (2000).mkv");
    let bid = h.id_of("Movie B (2001).mkv");
    let r = h.state.apply(Some(vec![aid])).await.unwrap();
    assert_eq!(r.moved, 1);
    assert!(!a.exists());
    assert!(h
        .root()
        .join("lib/Movies/Movie A/Movie A (2000).mkv")
        .is_file());
    assert_eq!(h.status(aid), ProcessingStatus::Done);
    assert!(b.exists());
    assert_eq!(h.status(bid), ProcessingStatus::Ready);
    assert_eq!(h.state.session().items[&bid].item.path, b);
}

#[tokio::test]
async fn cross_device_apply_falls_back_to_copy_and_delete() {
    let h = harness_with(Opts {
        file_ops: Arc::new(CrossDeviceOps),
        ..Opts::default()
    });
    let content = vec![7u8; 3 * 1024 * 1024 + 5];
    let v = h.file("in/Big (2010).mkv", &content);
    h.add(&[&v]).await;
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1, "{r:?}");
    assert!(!v.exists());
    let dest = h.root().join("lib/Movies/Big/Big (2010).mkv");
    assert_eq!(std::fs::read(&dest).unwrap(), content);
    assert!(h.events.count(events::ITEM_PROGRESS) >= 2);
}

#[test]
fn transfer_file_rules() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.bin");
    std::fs::write(&src, b"hello").unwrap();
    let existing = dir.path().join("b.bin");
    std::fs::write(&existing, b"keep").unwrap();

    let err = transfer_file(&StdFileOps, &src, &existing, false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(err, MoveError::TargetExists(_)));
    assert_eq!(std::fs::read(&existing).unwrap(), b"keep");

    let dst = dir.path().join("x/y/c.bin");
    let t = transfer_file(&CrossDeviceOps, &src, &dst, false, &mut |_, _| {}).unwrap();
    assert_eq!(t, Transfer::CopiedAndDeleted);
    assert!(!src.exists());
    assert_eq!(std::fs::read(&dst).unwrap(), b"hello");

    let copy = dir.path().join("copy.bin");
    let t = transfer_file(&CrossDeviceOps, &dst, &copy, true, &mut |_, _| {}).unwrap();
    assert_eq!(t, Transfer::Copied);
    assert!(dst.exists() && copy.exists());

    struct Unsupported;
    impl FileOps for Unsupported {
        fn hard_link(&self, _: &Path, _: &Path) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::Unsupported, "no links"))
        }
    }
    let z = dir.path().join("z.bin");
    let t = transfer_file(&Unsupported, &copy, &z, false, &mut |_, _| {}).unwrap();
    assert_eq!(t, Transfer::CopiedAndDeleted);
    assert!(!copy.exists());
    assert_eq!(std::fs::read(&z).unwrap(), b"hello");

    struct Broken;
    impl FileOps for Broken {
        fn hard_link(&self, _: &Path, _: &Path) -> io::Result<()> {
            Err(io::Error::new(io::ErrorKind::InvalidInput, "nope"))
        }
    }
    let err = transfer_file(
        &Broken,
        &z,
        &dir.path().join("w.bin"),
        false,
        &mut |_, _| {},
    )
    .unwrap_err();
    assert!(matches!(err, MoveError::Io { op: "move", .. }));
    assert!(z.exists());
    assert!(!dir.path().join("w.bin").exists());

    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let err = transfer_file(
        &StdFileOps,
        &sub,
        &dir.path().join("sub2"),
        false,
        &mut |_, _| {},
    )
    .unwrap_err();
    assert!(matches!(err, MoveError::Io { op: "move", .. }));
    assert!(sub.is_dir());
}

#[test]
fn permission_denied_link_is_not_treated_as_unsupported() {
    struct Denied;
    impl FileOps for Denied {
        fn hard_link(&self, _: &Path, _: &Path) -> io::Result<()> {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        }
    }
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.bin");
    std::fs::write(&src, b"hello").unwrap();
    let dst = dir.path().join("b.bin");
    let err = transfer_file(&Denied, &src, &dst, false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(err, MoveError::Io { op: "move", .. }));
    assert!(src.exists());
    assert!(!dst.exists());
}

#[test]
fn same_file_destination_is_a_no_op() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.bin");
    std::fs::write(&src, b"hello").unwrap();
    let t = transfer_file(&StdFileOps, &src, &src, false, &mut |_, _| {}).unwrap();
    assert_eq!(t, Transfer::Unchanged);
    if cfg!(windows) {
        // Case-only difference on a case-insensitive filesystem: left alone.
        let upper = dir.path().join("A.BIN");
        let t = transfer_file(&StdFileOps, &src, &upper, false, &mut |_, _| {}).unwrap();
        assert_eq!(t, Transfer::Unchanged);
    }
    assert_eq!(std::fs::read(&src).unwrap(), b"hello");
}

#[test]
fn failed_source_delete_after_copy_removes_the_copy() {
    let dir = TempDir::new().unwrap();
    let src_dir = dir.path().join("src");
    std::fs::create_dir(&src_dir).unwrap();
    let src = src_dir.join("a.bin");
    std::fs::write(&src, b"hello").unwrap();
    let dst = dir.path().join("out/b.bin");

    #[cfg(windows)]
    let _hold = {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ only: reading works, deleting fails.
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&src)
            .unwrap()
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&src_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    }

    let result = transfer_file(&CrossDeviceOps, &src, &dst, false, &mut |_, _| {});

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&src_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        if result.is_ok() {
            // Running as root: permissions are not enforced.
            return;
        }
    }
    assert!(
        matches!(result, Err(MoveError::DeleteSource { .. })),
        "{result:?}"
    );
    assert!(src.exists());
    assert!(!dst.exists(), "copy must be removed");
}

#[test]
fn move_is_atomic_no_replace() {
    let dir = TempDir::new().unwrap();
    let src = dir.path().join("a.bin");
    std::fs::write(&src, b"hello").unwrap();

    let raced = dir.path().join("raced.bin");
    let err = transfer_file(&RacingOps, &src, &raced, false, &mut |_, _| {}).unwrap_err();
    assert!(matches!(err, MoveError::TargetExists(_)));
    assert_eq!(std::fs::read(&raced).unwrap(), b"racer");
    assert_eq!(std::fs::read(&src).unwrap(), b"hello");

    let dst = dir.path().join("d/b.bin");
    let t = transfer_file(&StdFileOps, &src, &dst, false, &mut |_, _| {}).unwrap();
    assert_eq!(t, Transfer::Renamed);
    assert!(!src.exists());
    assert_eq!(std::fs::read(&dst).unwrap(), b"hello");
}

#[tokio::test]
async fn apply_race_fails_item_without_overwriting() {
    let h = harness_with(Opts {
        file_ops: Arc::new(RacingOps),
        ..Opts::default()
    });
    let v = h.file("in/Movie A (2000).mkv", b"aaaa");
    h.add(&[&v]).await;
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 0);
    assert_eq!(r.failed.len(), 1);
    assert!(r.failed[0].reason.contains("target already exists"));
    assert_eq!(std::fs::read(&v).unwrap(), b"aaaa");
    assert_eq!(
        std::fs::read(h.root().join("lib/Movies/Movie A/Movie A (2000).mkv")).unwrap(),
        b"racer"
    );
}

#[tokio::test]
async fn subtitles_use_no_replace_move() {
    let ops = Arc::new(RecordingOps::default());
    let h = harness_with(Opts {
        file_ops: ops.clone(),
        ..Opts::default()
    });
    let v = h.file("in/Show.S01E01.mkv", b"video");
    let s = h.file("in/Show.S01E01.eng.srt", b"sub");
    h.add(&[&h.root().join("in")]).await;
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1);
    assert!(!v.exists() && !s.exists());
    let linked = ops.0.lock().unwrap().clone();
    let dest_dir = h.root().join("lib/TV/Show/Season 01");
    assert!(linked.contains(&dest_dir.join("Show.S01E01.mkv")));
    assert!(linked.contains(&dest_dir.join("Show.S01E01.en.srt")));
}

#[tokio::test]
async fn apply_runs_jobs_in_tree_order() {
    let ops = Arc::new(RecordingOps::default());
    let h = harness_with(Opts {
        file_ops: ops.clone(),
        ..Opts::default()
    });
    let e3 = h.file("in/Show.S01E03.mkv", b"3");
    let e1 = h.file("in/Show.S01E01.mkv", b"1");
    let e2 = h.file("in/Show.S01E02.mkv", b"2");
    h.add(&[&e3]).await;
    h.add(&[&e1]).await;
    h.add(&[&e2]).await;
    assert!(h.id_of("Show.S01E03.mkv") < h.id_of("Show.S01E01.mkv"));
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 3);
    let dest_dir = h.root().join("lib/TV/Show/Season 01");
    let expected: Vec<PathBuf> = ["Show.S01E01.mkv", "Show.S01E02.mkv", "Show.S01E03.mkv"]
        .iter()
        .map(|n| dest_dir.join(n))
        .collect();
    assert_eq!(*ops.0.lock().unwrap(), expected);
}

/// Blocks the link whose target name contains `name` until the test releases it.
struct GatedLinkOps {
    name: &'static str,
    barrier: std::sync::Barrier,
}

impl FileOps for GatedLinkOps {
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        if to.to_string_lossy().contains(self.name) {
            self.barrier.wait();
            self.barrier.wait();
        }
        std::fs::hard_link(from, to)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn apply_commits_each_item_before_the_next_transfer() {
    let ops = Arc::new(GatedLinkOps {
        name: "S01E02",
        barrier: std::sync::Barrier::new(2),
    });
    let h = harness_with(Opts {
        file_ops: ops.clone(),
        ..Opts::default()
    });
    h.file("in/Show.S01E01.mkv", b"1");
    h.file("in/Show.S01E02.mkv", b"2");
    h.add(&[&h.root().join("in")]).await;
    let id1 = h.id_of("Show.S01E01.mkv");
    let id2 = h.id_of("Show.S01E02.mkv");

    let state = h.state.clone();
    let apply = tokio::spawn(async move { state.apply(None).await });
    let gate = ops.clone();
    tokio::task::spawn_blocking(move || gate.barrier.wait())
        .await
        .unwrap();

    {
        let session = h.state.session();
        let first = &session.items[&id1];
        assert_eq!(first.status, ProcessingStatus::Done);
        assert_eq!(
            first.item.path,
            h.root().join("lib/TV/Show/Season 01/Show.S01E01.mkv")
        );
        assert_eq!(session.items[&id2].status, ProcessingStatus::Moving);
    }

    let gate = ops.clone();
    tokio::task::spawn_blocking(move || gate.barrier.wait())
        .await
        .unwrap();
    let r = apply.await.unwrap().unwrap();
    assert_eq!(r.moved, 2);
    assert_eq!(h.status(id2), ProcessingStatus::Done);
}

#[test]
fn cross_device_detection() {
    assert!(is_cross_device(&io::Error::from_raw_os_error(
        if cfg!(windows) { 17 } else { 18 }
    )));
    assert!(is_cross_device(&io::Error::from(
        io::ErrorKind::CrossesDevices
    )));
    assert!(!is_cross_device(&io::Error::from(io::ErrorKind::NotFound)));
}

// ---------- AniDB / login / cancel ----------

#[tokio::test]
async fn login_required_then_login_requeues_and_post_actions_run() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            anidb_auto_add_to_mylist: true,
            anidb_set_as_watched: true,
            mal_enabled: true,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.mal.authenticated.store(true, Ordering::SeqCst);
    let c1 = b"episode one".to_vec();
    let c2 = b"episode two".to_vec();
    h.register_anidb(&c1, bebop_info("01"));
    h.register_anidb(&c2, bebop_info("02"));
    h.file("in/[G] Cowboy Bebop - 01.mkv", &c1);
    h.file("in/[G] Cowboy Bebop - 02.mkv", &c2);
    h.add(&[&h.root().join("in")]).await;
    let i1 = h.id_of("[G] Cowboy Bebop - 01.mkv");
    let i2 = h.id_of("[G] Cowboy Bebop - 02.mkv");
    for id in [i1, i2] {
        h.wait_for(id, |s| {
            matches!(
                s,
                ProcessingStatus::NeedsAniDbData {
                    reason: AniDbReason::LoginRequired,
                    ..
                }
            )
        })
        .await;
    }
    assert_eq!(h.events.count(events::ANIDB_LOGIN_REQUIRED), 1);
    assert!(h.state.session().items[&i1].hashes.is_some());

    // Wrong password: error, password forgotten, nothing re-queued.
    let err = h
        .state
        .anidb_login("user".into(), "bad".into(), false)
        .await
        .unwrap_err();
    assert_eq!(err.code, "anidbAuthFailed");
    assert!(!err.message.contains("bad"));
    assert!(!h.state.anidb_status().password_available);

    let r = h
        .state
        .anidb_login("user".into(), "good".into(), true)
        .await
        .unwrap();
    assert!(r.remembered);
    assert_eq!(r.requeued, 2);
    for id in [i1, i2] {
        h.wait_for(id, |s| *s == ProcessingStatus::Ready).await;
    }
    let tree = h.state.get_tree();
    let show = &tree.roots[0];
    assert_eq!(show.kind, NodeKind::AnimeShow);
    assert_eq!(show.label, "Cowboy Bebop");
    assert!(!show.children[0].can_rename);
    let extras = show.children[0]
        .item
        .as_ref()
        .unwrap()
        .extras
        .clone()
        .unwrap();
    assert_eq!(extras.mal_id, Some(1));
    assert_eq!(
        extras.thumbnail.as_deref(),
        Some("https://cdn.example/bebop.jpg")
    );

    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 2, "{r:?}");
    let dir = h.root().join("lib/Anime/Cowboy Bebop");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);

    for _ in 0..200 {
        if h.mal.updates.lock().unwrap().len() == 2 && h.anidb.mylist.lock().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(h
        .anidb
        .mylist
        .lock()
        .unwrap()
        .iter()
        .all(|(_, viewed)| *viewed));
    let mut updates = h.mal.updates.lock().unwrap().clone();
    updates.sort_by_key(|u| u.1);
    assert_eq!(
        updates,
        [
            (1, Some(1), Some(MalStatus::Watching)),
            (1, Some(2), Some(MalStatus::Completed))
        ]
    );

    // Manual MyList add for processed items.
    let m = h.state.mylist_add(&[i1, 999], false).await;
    assert_eq!(m.added, 1);
    assert_eq!(m.failed.len(), 1);

    // No secret ever appears in emitted events.
    let all = serde_json::to_string(&h.events.all()).unwrap();
    assert!(!all.contains("good"));

    h.state.shutdown().await;
    assert!(h.anidb.logged_out.load(Ordering::SeqCst) >= 1);
}

#[tokio::test]
async fn anidb_status_ready_until_signed_in() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    assert_eq!(h.state.anidb_status().state, AniDbConnState::LoggedOut);

    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    let status = h.state.anidb_status();
    assert_eq!(status.state, AniDbConnState::Ready);
    assert!(status.password_available);

    let r = h
        .state
        .anidb_login("user".into(), "good".into(), false)
        .await
        .unwrap();
    assert_eq!(r.status.state, AniDbConnState::LoggedIn);
    assert_eq!(h.state.anidb_status().state, AniDbConnState::LoggedIn);
}

#[tokio::test]
async fn anidb_status_logged_out_without_saved_password() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    let status = h.state.anidb_status();
    assert_eq!(status.state, AniDbConnState::LoggedOut);
    assert!(!status.password_available);
}

#[tokio::test]
async fn anidb_status_disabled_ignores_saved_password() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: false,
            anidb_username: Some("user".into()),
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    assert_eq!(h.state.anidb_status().state, AniDbConnState::Disabled);
}

#[tokio::test]
async fn not_found_and_retry() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    let c = b"unknown file".to_vec();
    h.file("in/[G] Cowboy Bebop - 03.mkv", &c);
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of("[G] Cowboy Bebop - 03.mkv");
    h.wait_for(id, |s| {
        matches!(
            s,
            ProcessingStatus::NeedsAniDbData {
                reason: AniDbReason::NotFound,
                ..
            }
        )
    })
    .await;
    // Offline extras by title even without AniDB data.
    assert_eq!(
        h.state.session().items[&id]
            .extras
            .as_ref()
            .and_then(|x| x.mal_id),
        Some(1)
    );
    h.register_anidb(&c, bebop_info("03"));
    assert_eq!(h.state.retry_lookup(&[id]), 1);
    h.wait_for(id, |s| *s == ProcessingStatus::Ready).await;
    assert_eq!(h.anidb.lookups.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn anidb_identified_anime_missing_from_db_never_uses_file_name() {
    let h = harness_with(Opts {
        settings: Box::new(|root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            mal_enabled: true,
            ..base_settings(root)
        }),
        ..Opts::default()
    });
    h.mal.authenticated.store(true, Ordering::SeqCst);
    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    let c = b"unknown anime".to_vec();
    h.register_anidb(
        &c,
        FileInfo {
            aid: 777,
            romaji_name: "Unknown Show".into(),
            english_name: "Unknown Show".into(),
            ..bebop_info("01")
        },
    );
    h.file("in/[G] Cowboy Bebop - 01.mkv", &c);
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of("[G] Cowboy Bebop - 01.mkv");
    h.wait_for(id, |s| *s == ProcessingStatus::Ready).await;
    assert_eq!(
        h.state.session().items[&id]
            .extras
            .as_ref()
            .and_then(|x| x.mal_id),
        None
    );

    let err = h.state.mal_update_item(id).await.unwrap_err();
    assert!(err.contains("no MyAnimeList match"), "{err}");
    assert!(h.mal.updates.lock().unwrap().is_empty());
    assert!(h.state.session().items[&id]
        .errors
        .iter()
        .any(|e| e.contains("no MyAnimeList match")));
}

#[tokio::test]
async fn cancel_stops_lookup() {
    let h = harness();
    h.anidb.hang.store(true, Ordering::SeqCst);
    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    h.enable_anidb().await;
    h.file("in/[G] Cowboy Bebop - 05.mkv", b"five");
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of("[G] Cowboy Bebop - 05.mkv");
    h.wait_for(id, |s| *s == ProcessingStatus::LookingUp).await;
    assert_eq!(h.state.cancel(Some(&[id])), 1);
    assert!(matches!(
        h.status(id),
        ProcessingStatus::NeedsAniDbData {
            reason: AniDbReason::Cancelled,
            ..
        }
    ));
    // The lane is released: a second item can be looked up after the hang is lifted.
    h.anidb.hang.store(false, Ordering::SeqCst);
    let c = b"six".to_vec();
    h.register_anidb(&c, bebop_info("06"));
    h.file("in2/[G] Cowboy Bebop - 06.mkv", &c);
    h.add(&[&h.root().join("in2")]).await;
    let id6 = h.id_of("[G] Cowboy Bebop - 06.mkv");
    h.wait_for(id6, |s| *s == ProcessingStatus::Ready).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(matches!(
        h.status(id),
        ProcessingStatus::NeedsAniDbData { .. }
    ));
}

#[tokio::test]
async fn keyring_unavailable_is_reported_not_fatal() {
    let h = harness_with(Opts {
        persistent: Arc::new(InMemorySecretStore::unavailable()),
        ..Opts::default()
    });
    let r = h
        .state
        .anidb_login("user".into(), "good".into(), true)
        .await
        .unwrap();
    assert!(!r.remembered);
    assert!(h.events.count(events::NOTIFICATION) >= 1);
    let c = h.state.credentials_status().await;
    assert!(!c.keyring_available);
    assert!(!c.anidb_saved);
    assert!(h.state.anidb_status().password_available);
}

#[tokio::test]
async fn settings_validation_and_mal_cancel() {
    let h = harness();
    let mut s = h.state.settings();
    s.threads = 0;
    s.tv_path = Some(PathBuf::from("relative"));
    let err: CommandError = h.state.save_settings(s).await.unwrap_err();
    assert_eq!(err.code, "validation");
    let fields: Vec<_> = err.fields.iter().map(|f| f.field).collect();
    assert!(fields.contains(&"threads") && fields.contains(&"tvPath"));

    let state = h.state.clone();
    let login = tokio::spawn(async move { state.mal_login().await });
    for _ in 0..100 {
        if h.state.mal_status().await.logging_in {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(h.state.mal_cancel_login());
    let err = login.await.unwrap().unwrap_err();
    assert_eq!(err.code, "malCancelled");
    assert!(!h.state.mal_status().await.logging_in);
}

#[tokio::test]
async fn offline_db_downloading_only_during_download() {
    let db = Arc::new(OfflineDb::from_json(OFFLINE_JSON.as_bytes()).unwrap());
    let states = |h: &Harness| -> Vec<String> {
        h.events
            .all()
            .into_iter()
            .filter(|(name, _)| name == super::events::OFFLINE_DB_STATUS)
            .map(|(_, payload)| payload["state"].as_str().unwrap_or_default().to_string())
            .collect()
    };

    let h = harness_with(Opts {
        offline: Some(Arc::new(ScriptedOffline {
            db: db.clone(),
            download: true,
        })),
        ..Opts::default()
    });
    h.state.load_offline_db(true).await.unwrap();
    assert_eq!(states(&h), ["loading", "downloading", "loading", "ready"]);
    assert_eq!(
        h.state.offline_db_status().state,
        crate::app::state::OfflineDbState::Ready
    );

    let h = harness_with(Opts {
        offline: Some(Arc::new(ScriptedOffline {
            db,
            download: false,
        })),
        ..Opts::default()
    });
    h.state.load_offline_db(false).await.unwrap();
    assert_eq!(states(&h), ["loading", "loading", "ready"]);
}

// ---------- MAL updates waiting for the offline DB ----------

fn mal_harness(offline: &Arc<GatedOffline>, after_lookup: bool, mal: bool) -> Harness {
    let h = harness_with(Opts {
        settings: Box::new(move |root| Settings {
            anidb_enabled: true,
            anidb_username: Some("user".into()),
            anidb_auto_add_after_lookup: after_lookup,
            anidb_auto_add_to_mylist: true,
            mal_enabled: mal,
            ..base_settings(root)
        }),
        offline: Some(offline.clone()),
        ..Opts::default()
    });
    h.mal.authenticated.store(true, Ordering::SeqCst);
    h.state
        .secrets
        .set_session_only(SecretKey::AnidbPassword, "good")
        .unwrap();
    h
}

async fn add_looked_up(h: &Harness, info: FileInfo) -> ItemId {
    let name = format!("[G] {} - 01.mkv", info.romaji_name);
    let c = b"episode one".to_vec();
    h.register_anidb(&c, info);
    h.file(&format!("in/{name}"), &c);
    h.add(&[&h.root().join("in")]).await;
    let id = h.id_of(&name);
    h.wait_for(id, |s| *s == ProcessingStatus::Ready).await;
    id
}

fn item_errors(h: &Harness, id: ItemId) -> Vec<String> {
    h.state.session().items[&id].errors.clone()
}

#[tokio::test]
async fn after_lookup_mal_update_waits_for_offline_db() {
    let offline = GatedOffline::new();
    let h = mal_harness(&offline, true, true);
    let id = add_looked_up(&h, bebop_info("01")).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(h.mal.updates.lock().unwrap().is_empty());
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 1);

    offline.release();
    h.state.wait_for_background().await;
    assert_eq!(
        h.mal.updates.lock().unwrap().clone(),
        [(1, Some(1), Some(MalStatus::Watching))]
    );
    assert!(item_errors(&h, id).is_empty());
    assert!(h.state.session().items[&id].mal_updated);
}

#[tokio::test]
async fn post_move_mal_update_waits_for_offline_db() {
    let offline = GatedOffline::new();
    let h = mal_harness(&offline, false, true);
    let id = add_looked_up(&h, bebop_info("01")).await;
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1, "{r:?}");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(h.mal.updates.lock().unwrap().is_empty());

    offline.release();
    h.state.wait_for_background().await;
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 1);
    assert_eq!(
        h.mal.updates.lock().unwrap().clone(),
        [(1, Some(1), Some(MalStatus::Watching))]
    );
    assert!(item_errors(&h, id).is_empty());
}

#[tokio::test]
async fn offline_db_failure_is_reported_on_mal_update() {
    let offline = GatedOffline::new();
    offline.fail.store(true, Ordering::SeqCst);
    offline.release();
    let h = mal_harness(&offline, true, true);
    let id = add_looked_up(&h, bebop_info("01")).await;
    h.state.wait_for_background().await;
    assert!(h.mal.updates.lock().unwrap().is_empty());
    let errors = item_errors(&h, id);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("MyAnimeList update skipped: offline database unavailable"),
        "{errors:?}"
    );
}

#[tokio::test]
async fn offline_db_wait_times_out() {
    let offline = GatedOffline::new();
    let h = mal_harness(&offline, true, true);
    *super::state::lock(&h.state.offline_wait) = Duration::from_millis(100);
    let id = add_looked_up(&h, bebop_info("01")).await;
    h.state.wait_for_background().await;
    assert!(h.mal.updates.lock().unwrap().is_empty());
    let errors = item_errors(&h, id);
    assert!(
        errors.len() == 1 && errors[0].contains("timed out"),
        "{errors:?}"
    );
}

#[tokio::test]
async fn post_move_retries_failed_after_lookup_mal_update() {
    let offline = GatedOffline::new();
    offline.release();
    let h = mal_harness(&offline, true, true);
    h.mal.authenticated.store(false, Ordering::SeqCst);
    let id = add_looked_up(&h, bebop_info("01")).await;
    h.state.wait_for_background().await;
    assert_eq!(
        item_errors(&h, id),
        ["MyAnimeList update skipped: not logged in to MyAnimeList"]
    );
    assert!(h.state.session().items[&id].added_to_mylist);
    assert!(!h.state.session().items[&id].mal_updated);

    h.mal.authenticated.store(true, Ordering::SeqCst);
    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1, "{r:?}");
    h.state.wait_for_background().await;
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 1);
    assert_eq!(
        h.mal.updates.lock().unwrap().clone(),
        [(1, Some(1), Some(MalStatus::Watching))]
    );
}

#[tokio::test]
async fn mal_update_reports_missing_match_and_non_numeric_episode() {
    let offline = GatedOffline::new();
    offline.release();
    let h = mal_harness(&offline, true, true);
    let id = add_looked_up(
        &h,
        FileInfo {
            aid: 777,
            romaji_name: "Unknown Show".into(),
            english_name: "Unknown Show".into(),
            ..bebop_info("01")
        },
    )
    .await;
    h.state.wait_for_background().await;
    assert_eq!(
        item_errors(&h, id),
        ["MyAnimeList update skipped: no MyAnimeList match for \"Unknown Show\""]
    );

    let offline = GatedOffline::new();
    offline.release();
    let h = mal_harness(&offline, true, true);
    let id = add_looked_up(&h, bebop_info("S1")).await;
    h.state.wait_for_background().await;
    assert_eq!(
        item_errors(&h, id),
        ["MyAnimeList update skipped: episode number \"S1\" is not numeric"]
    );
    assert!(h.mal.updates.lock().unwrap().is_empty());
}

#[tokio::test]
async fn manual_mylist_waits_for_offline_db_for_mal() {
    let offline = GatedOffline::new();
    let h = mal_harness(&offline, false, true);
    let id = add_looked_up(&h, bebop_info("01")).await;
    let release = {
        let offline = offline.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(100)).await;
            offline.release();
        }
    };
    let ids = [id];
    let (m, ()) = tokio::join!(h.state.mylist_add(&ids, true), release);
    assert_eq!(m.added, 1, "{m:?}");
    assert_eq!(
        h.mal.updates.lock().unwrap().clone(),
        [(1, Some(1), Some(MalStatus::Watching))]
    );

    h.mal.authenticated.store(false, Ordering::SeqCst);
    let m = h.state.mylist_add(&[id], true).await;
    assert_eq!(m.added, 0);
    assert_eq!(
        m.failed[0].reason,
        "MyAnimeList update skipped: not logged in to MyAnimeList"
    );
}

#[tokio::test]
async fn mal_disabled_does_not_wait_for_offline_db() {
    let offline = GatedOffline::new();
    let h = mal_harness(&offline, true, false);
    let id = add_looked_up(&h, bebop_info("01")).await;
    tokio::time::timeout(Duration::from_secs(5), h.state.wait_for_background())
        .await
        .unwrap();
    assert_eq!(h.anidb.mylist.lock().unwrap().len(), 1);

    let r = h.state.apply(None).await.unwrap();
    assert_eq!(r.moved, 1, "{r:?}");
    tokio::time::timeout(Duration::from_secs(5), h.state.wait_for_background())
        .await
        .unwrap();
    assert!(h.mal.updates.lock().unwrap().is_empty());
    assert!(item_errors(&h, id).is_empty());
}
