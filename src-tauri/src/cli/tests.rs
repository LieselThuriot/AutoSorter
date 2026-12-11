use std::ffi::OsString;
use std::path::{Path, PathBuf};

use tempfile::TempDir;

use super::*;
use crate::app::tests::{cli_base_settings, cli_deps, CliFakes, FAKE_MAL_TOKEN, FAKE_PASSWORD};
use crate::domain::media::TargetKind;
use crate::settings::Settings;

fn args(list: &[&str]) -> SortArgs {
    parse_args(std::iter::once("autosorter").chain(list.iter().copied())).unwrap()
}

#[test]
fn parses_every_flag() {
    let a = args(&["sort", "x", "--move", "-v"]);
    assert_eq!(a.copy_override(), Some(false));
    assert_eq!(a.log_filter(), "info");
    assert!(!a.dry_run && !a.json && !a.no_anidb && !a.no_mylist);

    let a = args(&["sort", "x", "--copy", "-vv", "--dry-run", "--json"]);
    assert_eq!(a.copy_override(), Some(true));
    assert_eq!(a.log_filter(), "debug");
    assert!(a.dry_run && a.json);
    assert_eq!(args(&["sort", "x", "-vvv"]).log_filter(), "trace");
    assert_eq!(args(&["sort", "x", "--quiet"]).log_filter(), "error");
    let a = args(&["sort", "x", "--no-anidb", "--no-mylist"]);
    assert!(a.no_anidb && a.no_mylist);

    for (name, kind) in [
        ("movie", TargetKind::Movie),
        ("tv", TargetKind::TvEpisode),
        ("anime", TargetKind::AnimeEpisode),
    ] {
        let a = args(&["sort", "x", "--type", name]);
        assert_eq!(a.media_type.map(MediaType::target), Some(kind));
    }
}

#[test]
fn parse_args_exit_codes() {
    let code = |list: &[&str]| {
        parse_args(std::iter::once("autosorter").chain(list.iter().copied())).unwrap_err()
    };
    assert_eq!(code(&["sort"]), EXIT_USAGE);
    assert_eq!(code(&["sort", "x", "--copy", "--move"]), EXIT_USAGE);
    assert_eq!(code(&["sort", "x", "--type", "music"]), EXIT_USAGE);
    assert_eq!(code(&["sort", "x", "--bogus"]), EXIT_USAGE);
    assert_eq!(code(&["sort", "--library-tv", "X", "file"]), EXIT_USAGE);
    assert_eq!(code(&["frobnicate"]), EXIT_USAGE);
    assert_eq!(code(&["--help"]), EXIT_OK);
    assert_eq!(code(&["sort", "--help"]), EXIT_OK);
    assert_eq!(code(&["--version"]), EXIT_OK);
    assert_eq!(code(&["-V"]), EXIT_OK);
}

#[test]
fn cli_invocation_detection() {
    for a in ["sort", "--help", "-h", "--version", "-V"] {
        assert!(is_cli_invocation(Some(&OsString::from(a))), "{a}");
    }
    assert!(!is_cli_invocation(None));
    for a in ["", "Sort", "sorted", "--sort", "C:\\file.mkv", "-v"] {
        assert!(!is_cli_invocation(Some(&OsString::from(a))), "{a}");
    }
}

// ---------- end to end ----------

struct Env {
    _dir: TempDir,
    root: PathBuf,
}

impl Env {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let root = crate::app::scan::canonical(dir.path()).unwrap();
        std::fs::create_dir_all(root.join("in")).unwrap();
        Self { _dir: dir, root }
    }

    fn file(&self, rel: &str, content: &[u8]) -> PathBuf {
        let p = self.root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, content).unwrap();
        p
    }

    fn lib(&self, name: &str) -> PathBuf {
        self.root.join("lib").join(name)
    }

    fn settings(&self) -> Settings {
        cli_base_settings(&self.root)
    }
}

struct Output {
    code: i32,
    out: String,
    err: String,
}

async fn run(settings: Settings, credentials: bool, list: &[&str]) -> (Output, CliFakes) {
    run_with(settings, credentials, list, |_| {}).await
}

async fn run_with(
    settings: Settings,
    credentials: bool,
    list: &[&str],
    setup: impl FnOnce(&CliFakes),
) -> (Output, CliFakes) {
    run_offline(settings, credentials, list, setup, Offline::Ready).await
}

#[derive(Clone, Copy, PartialEq)]
enum Offline {
    Ready,
    Slow,
    Failing,
}

async fn run_offline(
    settings: Settings,
    credentials: bool,
    list: &[&str],
    setup: impl FnOnce(&CliFakes),
    offline: Offline,
) -> (Output, CliFakes) {
    let (deps, fakes) = cli_deps(settings, credentials);
    setup(&fakes);
    match offline {
        Offline::Ready => fakes.release_offline(),
        Offline::Slow => fakes.release_offline_after(std::time::Duration::from_millis(300)),
        Offline::Failing => fakes.fail_offline(),
    }
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = tokio::time::timeout(
        std::time::Duration::from_secs(30),
        run_sort(args(list), deps, &mut out, &mut err),
    )
    .await
    .expect("run_sort hung");
    let o = Output {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    };
    for secret in [FAKE_PASSWORD, FAKE_MAL_TOKEN] {
        assert!(!o.out.contains(secret), "secret in stdout: {}", o.out);
        assert!(!o.err.contains(secret), "secret in stderr: {}", o.err);
        assert!(!fakes.events_json().contains(secret), "secret in events");
    }
    (o, fakes)
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn files_in(dir: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &mut out);
    out
}

const MOVIE: &str = "in/Inception.2010.1080p.mkv";
const TV: &str = "in/Some.Show.S01E02.mkv";
const ANIME: &str = "in/[G] Cowboy Bebop - 01.mkv";

#[tokio::test]
async fn dry_run_json_changes_nothing() {
    let env = Env::new();
    let src = env.file(MOVIE, b"movie");
    let movies = env.root.join("custom-movies");
    let mut settings = env.settings();
    settings.movies_path = Some(movies.clone());
    let (o, _) = run(settings, true, &["sort", &s(&src), "--dry-run", "--json"]).await;
    assert_eq!(o.code, EXIT_OK, "{}", o.err);
    assert!(src.exists());
    assert!(files_in(&movies).is_empty());
    let v: serde_json::Value = serde_json::from_str(&o.out).unwrap();
    let entries = v["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["willApply"], true);
    let dst = PathBuf::from(entries[0]["destination"].as_str().unwrap());
    assert!(dst.starts_with(&movies), "{dst:?}");
    assert!(dst.to_string_lossy().contains("Inception"), "{dst:?}");
}

#[tokio::test]
async fn real_move() {
    let env = Env::new();
    let src = env.file(MOVIE, b"movie");
    let (o, _) = run(env.settings(), true, &["sort", &s(&src), "--move"]).await;
    assert_eq!(o.code, EXIT_OK, "{}", o.err);
    assert!(!src.exists());
    let moved = files_in(&env.lib("Movies"));
    assert_eq!(moved.len(), 1);
    assert_eq!(std::fs::read(&moved[0]).unwrap(), b"movie");
    assert!(o.out.contains("Moved 1,"), "{}", o.out);
}

#[tokio::test]
async fn real_copy() {
    let env = Env::new();
    let src = env.file(MOVIE, b"movie");
    let (o, _) = run(env.settings(), true, &["sort", &s(&src), "--copy"]).await;
    assert_eq!(o.code, EXIT_OK, "{}", o.err);
    assert!(src.exists());
    assert_eq!(files_in(&env.lib("Movies")).len(), 1);
    assert!(o.out.contains("copied 1"), "{}", o.out);
}

#[tokio::test]
async fn missing_library_folder() {
    let env = Env::new();
    let tv = env.file(TV, b"tv");
    let mut settings = env.settings();
    settings.tv_path = None;
    let (o, _) = run(settings.clone(), true, &["sort", &s(&tv), "--move"]).await;
    assert_eq!(o.code, EXIT_NOTHING_APPLIED, "{}\n{}", o.out, o.err);
    assert!(o.out.contains("SKIP"), "{}", o.out);
    assert!(tv.exists());

    let movie = env.file(MOVIE, b"movie");
    let (o, _) = run(
        settings,
        true,
        &["sort", &s(&env.root.join("in")), "--move"],
    )
    .await;
    assert_eq!(o.code, EXIT_PARTIAL, "{}\n{}", o.out, o.err);
    assert!(tv.exists() && !movie.exists());
}

#[tokio::test]
async fn anime_without_credentials_is_skipped() {
    let env = Env::new();
    let anime = env.file(ANIME, b"episode one");
    let mut settings = env.settings();
    settings.anidb_enabled = true;
    settings.anidb_username = Some("user".into());
    let (o, _) = run(settings.clone(), false, &["sort", &s(&anime), "--move"]).await;
    assert_eq!(o.code, EXIT_NOTHING_APPLIED, "{}\n{}", o.out, o.err);
    assert!(o.out.contains("SKIP"), "{}", o.out);
    assert!(anime.exists());

    let movie = env.file(MOVIE, b"movie");
    let (o, _) = run(
        settings,
        false,
        &["sort", &s(&env.root.join("in")), "--move"],
    )
    .await;
    assert_eq!(o.code, EXIT_PARTIAL, "{}\n{}", o.out, o.err);
    assert!(anime.exists() && !movie.exists());
}

#[tokio::test]
async fn invalid_settings_is_usage_error() {
    let env = Env::new();
    let src = env.file(MOVIE, b"movie");
    let mut settings = env.settings();
    settings.movies_path = Some(PathBuf::from("relative\\dir"));
    let (o, _) = run(settings, true, &["sort", &s(&src)]).await;
    assert_eq!(o.code, EXIT_USAGE);
    assert!(o.err.contains("moviesPath"), "{}", o.err);
    assert!(src.exists());
}

fn list_settings(env: &Env) -> Settings {
    Settings {
        anidb_enabled: true,
        anidb_username: Some("user".into()),
        anidb_auto_add_to_mylist: true,
        anidb_set_as_watched: true,
        mal_enabled: true,
        ..env.settings()
    }
}

#[tokio::test]
async fn mylist_and_mal_updated_after_real_move() {
    let content = b"episode one";
    let register = |f: &CliFakes| f.register_bebop(content, "01");

    let env = Env::new();
    let src = env.file(ANIME, content);
    let (o, fakes) = run_with(
        list_settings(&env),
        true,
        &["sort", &s(&src), "--move"],
        register,
    )
    .await;
    assert_eq!(o.code, EXIT_OK, "{}\n{}", o.out, o.err);
    assert!(!src.exists());
    assert_eq!(fakes.mylist_adds(), 1);
    assert_eq!(fakes.mal_updates(), 1);

    for flag in ["--no-mylist", "--dry-run"] {
        let env = Env::new();
        let src = env.file(ANIME, content);
        let (o, fakes) = run_with(
            list_settings(&env),
            true,
            &["sort", &s(&src), "--move", flag],
            register,
        )
        .await;
        assert_eq!(o.code, EXIT_OK, "{flag}: {}\n{}", o.out, o.err);
        assert_eq!(src.exists(), flag == "--dry-run");
        assert_eq!(fakes.mylist_adds(), 0, "{flag}");
        assert_eq!(fakes.mal_updates(), 0, "{flag}");
    }
}

#[tokio::test]
async fn existing_target_is_skipped() {
    let env = Env::new();
    let src = env.file(MOVIE, b"new");
    let (o, _) = run(
        env.settings(),
        true,
        &["sort", &s(&src), "--dry-run", "--json"],
    )
    .await;
    let v: serde_json::Value = serde_json::from_str(&o.out).unwrap();
    let dst = PathBuf::from(v["entries"][0]["destination"].as_str().unwrap());
    std::fs::create_dir_all(dst.parent().unwrap()).unwrap();
    std::fs::write(&dst, b"old").unwrap();

    let (o, _) = run(env.settings(), true, &["sort", &s(&src), "--move"]).await;
    assert_eq!(o.code, EXIT_NOTHING_APPLIED, "{}\n{}", o.out, o.err);
    assert!(src.exists());
    assert_eq!(std::fs::read(&dst).unwrap(), b"old");
}

const EPISODE: &[u8] = b"episode one";

fn bebop(f: &CliFakes) {
    f.register_bebop(EPISODE, "01");
}

#[tokio::test]
async fn mal_update_waits_for_slow_offline_db() {
    let env = Env::new();
    let src = env.file(ANIME, EPISODE);
    let (o, fakes) = run_offline(
        list_settings(&env),
        true,
        &["sort", &s(&src), "--move"],
        bebop,
        Offline::Slow,
    )
    .await;
    assert_eq!(o.code, EXIT_OK, "{}\n{}", o.out, o.err);
    assert!(!src.exists());
    assert_eq!(fakes.mylist_adds(), 1);
    assert_eq!(fakes.mal_updates(), 1);
    assert!(!o.err.contains("WARNING"), "{}", o.err);
    assert!(o.out.contains("list warnings 0"), "{}", o.out);
}

#[tokio::test]
async fn failing_offline_db_exits_with_list_warning() {
    let env = Env::new();
    let src = env.file(ANIME, EPISODE);
    let (o, fakes) = run_offline(
        list_settings(&env),
        true,
        &["sort", &s(&src), "--move"],
        bebop,
        Offline::Failing,
    )
    .await;
    assert_eq!(o.code, EXIT_LIST_UPDATES, "{}\n{}", o.out, o.err);
    assert!(!src.exists());
    assert_eq!(fakes.mylist_adds(), 1);
    assert_eq!(fakes.mal_updates(), 0);
    assert!(
        o.err.contains("WARNING") && o.err.contains("MyAnimeList update skipped"),
        "{}",
        o.err
    );
    assert!(o.out.contains("list warnings 1"), "{}", o.out);

    let env = Env::new();
    let src = env.file(ANIME, EPISODE);
    let (o, _) = run_offline(
        list_settings(&env),
        true,
        &["sort", &s(&src), "--move", "--json"],
        bebop,
        Offline::Failing,
    )
    .await;
    assert_eq!(o.code, EXIT_LIST_UPDATES, "{}\n{}", o.out, o.err);
    let v: serde_json::Value = serde_json::from_str(&o.out).unwrap();
    assert!(v["plan"].is_object() && v["result"].is_object(), "{v}");
    let w = v["listWarnings"].as_array().unwrap();
    assert_eq!(w.len(), 1, "{v}");
    assert!(w[0]["itemId"].is_number(), "{v}");
    assert!(
        w[0]["source"].as_str().unwrap().contains("Cowboy Bebop"),
        "{v}"
    );
    assert!(
        w[0]["message"]
            .as_str()
            .unwrap()
            .starts_with("MyAnimeList update skipped"),
        "{v}"
    );
}

#[tokio::test]
async fn missing_mal_match_exits_with_list_warning() {
    let env = Env::new();
    let src = env.file(ANIME, EPISODE);
    let (o, fakes) = run_with(
        list_settings(&env),
        true,
        &["sort", &s(&src), "--move"],
        |f| f.register_unknown_anime(EPISODE),
    )
    .await;
    assert_eq!(o.code, EXIT_LIST_UPDATES, "{}\n{}", o.out, o.err);
    assert!(!src.exists());
    assert_eq!(fakes.mal_updates(), 0);
    assert!(o.err.contains("no MyAnimeList match"), "{}", o.err);
}

#[tokio::test]
async fn partial_run_beats_list_warning() {
    let env = Env::new();
    let anime = env.file(ANIME, EPISODE);
    let tv = env.file(TV, b"tv");
    let mut settings = list_settings(&env);
    settings.tv_path = None;
    let (o, _) = run_offline(
        settings,
        true,
        &["sort", &s(&env.root.join("in")), "--move"],
        bebop,
        Offline::Failing,
    )
    .await;
    assert_eq!(o.code, EXIT_PARTIAL, "{}\n{}", o.out, o.err);
    assert!(!anime.exists() && tv.exists());
    assert!(o.err.contains("MyAnimeList update skipped"), "{}", o.err);
}

#[tokio::test]
async fn dry_run_and_no_mylist_never_report_list_warnings() {
    for flag in ["--no-mylist", "--dry-run"] {
        let env = Env::new();
        let src = env.file(ANIME, EPISODE);
        let (o, fakes) = run_offline(
            list_settings(&env),
            true,
            &["sort", &s(&src), "--move", flag],
            bebop,
            Offline::Failing,
        )
        .await;
        assert_eq!(o.code, EXIT_OK, "{flag}: {}\n{}", o.out, o.err);
        assert!(!o.err.contains("WARNING"), "{flag}: {}", o.err);
        assert_eq!(fakes.mylist_adds() + fakes.mal_updates(), 0, "{flag}");
    }
}
