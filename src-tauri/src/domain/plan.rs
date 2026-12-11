use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::media::{ItemId, MediaItem, MediaKind, TargetKind};
use super::naming::{destination, library_root, sanitize_component, NamingIssue};
use super::subtitle::select_subtitles;
use super::{dotted_extension, path_key, paths_equal};
use crate::settings::Settings;

/// Read-only filesystem queries used by planning. I/O errors are treated as "absent".
pub trait FsProbe {
    fn exists(&self, path: &Path) -> bool;
    /// Names of the immediate subdirectories of `dir`.
    fn list_dirs(&self, dir: &Path) -> Vec<String>;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RealFs;

impl FsProbe for RealFs {
    fn exists(&self, path: &Path) -> bool {
        path.try_exists().unwrap_or(false)
    }

    fn list_dirs(&self, dir: &Path) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }
}

/// In-memory filesystem for tests.
#[derive(Debug, Default, Clone)]
pub struct FakeFs {
    files: Vec<PathBuf>,
    dirs: HashMap<String, Vec<String>>,
}

impl FakeFs {
    pub fn with_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.files.push(path.into());
        self
    }

    pub fn with_dirs(mut self, parent: &Path, names: &[&str]) -> Self {
        self.dirs
            .entry(path_key(parent))
            .or_default()
            .extend(names.iter().map(|n| n.to_string()));
        self
    }
}

impl FsProbe for FakeFs {
    fn exists(&self, path: &Path) -> bool {
        self.files.iter().any(|f| paths_equal(f, path))
    }

    fn list_dirs(&self, dir: &Path) -> Vec<String> {
        self.dirs.get(&path_key(dir)).cloned().unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PlanIssue {
    MissingLibraryPath { kind: TargetKind },
    NeedsAniDbData,
    SubtitleCollision { target: String },
    TargetExists { path: PathBuf },
    DuplicateTarget { path: PathBuf, other: ItemId },
    SameAsSource,
}

impl PlanIssue {
    /// Issues that prevent the item from being applied. `SameAsSource` is a no-op instead.
    pub fn is_blocking(&self) -> bool {
        !matches!(self, PlanIssue::SameAsSource)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleMove {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub language: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedMove {
    pub item_id: ItemId,
    pub source: PathBuf,
    pub destination: Option<PathBuf>,
    pub subtitle_moves: Vec<SubtitleMove>,
    /// Subtitles discarded by duplicate selection (left in place).
    pub dropped_subtitles: Vec<PathBuf>,
    pub issues: Vec<PlanIssue>,
}

impl PlannedMove {
    pub fn is_actionable(&self) -> bool {
        self.destination.is_some() && self.issues.is_empty()
    }
}

/// Legacy similar-folder key: drop `'`, `` ` ``, `_`, `-`, whitespace; case-fold.
pub fn similar_key(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '\'' | '`' | '_' | '-') && !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

struct SimilarFolders<'a> {
    fs: &'a dyn FsProbe,
    by_root: HashMap<String, HashMap<String, String>>,
}

impl SimilarFolders<'_> {
    fn find(&mut self, root: &Path, show: &str) -> Option<String> {
        let fs = self.fs;
        let index = self.by_root.entry(path_key(root)).or_insert_with(|| {
            let mut map = HashMap::new();
            for name in fs.list_dirs(root) {
                map.entry(similar_key(&name)).or_insert(name);
            }
            map
        });
        index.get(&similar_key(&sanitize_component(show))).cloned()
    }
}

pub fn plan(items: &[MediaItem], settings: &Settings, fs: &dyn FsProbe) -> Vec<PlannedMove> {
    let mut similar = SimilarFolders {
        fs,
        by_root: HashMap::new(),
    };
    let mut moves: Vec<PlannedMove> = items
        .iter()
        .map(|item| plan_item(item, settings, fs, &mut similar))
        .collect();
    flag_duplicates(&mut moves);
    moves
}

fn plan_item(
    item: &MediaItem,
    settings: &Settings,
    fs: &dyn FsProbe,
    similar: &mut SimilarFolders<'_>,
) -> PlannedMove {
    let mut planned = PlannedMove {
        item_id: item.id,
        source: item.path.clone(),
        destination: None,
        subtitle_moves: Vec::new(),
        dropped_subtitles: Vec::new(),
        issues: Vec::new(),
    };

    let folder_override = match &item.kind {
        MediaKind::TvEpisode { show, .. } if settings.search_similar_folders => {
            library_root(settings, TargetKind::TvEpisode).and_then(|root| similar.find(root, show))
        }
        _ => None,
    };

    let dest = match destination(item, settings, folder_override.as_deref()) {
        Ok(d) => d,
        Err(NamingIssue::MissingLibraryPath { kind }) => {
            planned.issues.push(PlanIssue::MissingLibraryPath { kind });
            return planned;
        }
        Err(NamingIssue::NeedsAniDbData) => {
            planned.issues.push(PlanIssue::NeedsAniDbData);
            return planned;
        }
    };
    let dest_path = dest.path();

    let same = paths_equal(&dest_path, &item.path);
    if same {
        planned.issues.push(PlanIssue::SameAsSource);
    } else if fs.exists(&dest_path) {
        planned.issues.push(PlanIssue::TargetExists {
            path: dest_path.clone(),
        });
    }

    let selection = select_subtitles(
        &item.subtitles,
        &dest.stem,
        settings.subtitle_duplicate_selection,
    );
    for target in selection.collisions {
        planned.issues.push(PlanIssue::SubtitleCollision { target });
    }
    for (index, stem) in selection.kept {
        let Some(sub) = item.subtitles.get(index) else {
            continue;
        };
        let sub_dest = dest.dir.join(format!(
            "{}{}",
            sanitize_component(&stem),
            dotted_extension(&sub.path)
        ));
        if !paths_equal(&sub_dest, &sub.path) && fs.exists(&sub_dest) {
            planned.issues.push(PlanIssue::TargetExists {
                path: sub_dest.clone(),
            });
        }
        planned.subtitle_moves.push(SubtitleMove {
            source: sub.path.clone(),
            destination: sub_dest,
            language: sub.language.clone(),
        });
    }
    planned.dropped_subtitles = selection
        .dropped
        .into_iter()
        .filter_map(|i| item.subtitles.get(i).map(|s| s.path.clone()))
        .collect();

    planned.destination = Some(dest_path);
    planned
}

/// Flags every pair of items whose video or subtitle destinations coincide.
fn flag_duplicates(moves: &mut [PlannedMove]) {
    let mut owners: HashMap<String, (usize, PathBuf)> = HashMap::new();
    let mut found: Vec<(usize, PlanIssue)> = Vec::new();

    for (i, m) in moves.iter().enumerate() {
        let targets = m
            .destination
            .iter()
            .chain(m.subtitle_moves.iter().map(|s| &s.destination));
        for target in targets {
            match owners.get(&path_key(target)) {
                Some((j, path)) if *j != i => {
                    found.push((
                        i,
                        PlanIssue::DuplicateTarget {
                            path: path.clone(),
                            other: moves[*j].item_id,
                        },
                    ));
                    found.push((
                        *j,
                        PlanIssue::DuplicateTarget {
                            path: path.clone(),
                            other: m.item_id,
                        },
                    ));
                }
                Some(_) => {}
                None => {
                    owners.insert(path_key(target), (i, target.clone()));
                }
            }
        }
    }

    for (i, issue) in found {
        if let Some(m) = moves.get_mut(i) {
            if !m.issues.contains(&issue) {
                m.issues.push(issue);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::media::AnimeFileInfo;
    use crate::domain::subtitle::SubtitleFile;
    use crate::settings::SubtitleDuplicateSelection;

    fn root(name: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("D:\\{name}"))
        } else {
            PathBuf::from(format!("/{name}"))
        }
    }

    fn settings() -> Settings {
        Settings {
            tv_path: Some(root("TV")),
            movies_path: Some(root("Movies")),
            anime_path: Some(root("Anime")),
            anime_movies_path: Some(root("AnimeMovies")),
            search_similar_folders: true,
            ..Settings::default()
        }
    }

    fn tv(id: ItemId, file: &str, show: &str) -> MediaItem {
        MediaItem::new(
            id,
            root("in").join(file),
            MediaKind::TvEpisode {
                show: show.into(),
                season: 1,
                episodes: vec![1],
            },
        )
    }

    #[test]
    fn similar_key_matches_legacy() {
        assert_eq!(similar_key("Grey's Anatomy"), "greysanatomy");
        assert_eq!(similar_key("greys_anatomy"), "greysanatomy");
        assert_eq!(similar_key("Spider-Man `x`"), "spidermanx");
    }

    #[test]
    fn similar_folder_is_reused() {
        let fs = FakeFs::default().with_dirs(&root("TV"), &["Grey's Anatomy", "Other"]);
        let items = [tv(1, "Greys.Anatomy.S01E01.mkv", "Greys Anatomy")];
        let p = plan(&items, &settings(), &fs);
        assert_eq!(
            p[0].destination,
            Some(
                root("TV")
                    .join("Grey's Anatomy")
                    .join("Season 01")
                    .join("Greys.Anatomy.S01E01.mkv")
            )
        );
        assert!(p[0].is_actionable());

        let off = Settings {
            search_similar_folders: false,
            ..settings()
        };
        let p = plan(&items, &off, &fs);
        assert!(p[0]
            .destination
            .as_ref()
            .is_some_and(|d| d.starts_with(root("TV").join("Greys Anatomy"))));
    }

    #[test]
    fn similar_folder_listing_is_cached() {
        use std::cell::Cell;
        struct Counting(Cell<usize>);
        impl FsProbe for Counting {
            fn exists(&self, _: &Path) -> bool {
                false
            }
            fn list_dirs(&self, _: &Path) -> Vec<String> {
                self.0.set(self.0.get() + 1);
                vec!["Show".into()]
            }
        }
        let fs = Counting(Cell::new(0));
        let items = [tv(1, "a.mkv", "show"), tv(2, "b.mkv", "SHOW")];
        let p = plan(&items, &settings(), &fs);
        assert_eq!(fs.0.get(), 1);
        assert!(p.iter().all(|m| m
            .destination
            .as_ref()
            .is_some_and(|d| d.starts_with(root("TV").join("Show")))));
    }

    #[test]
    fn issues_are_reported() {
        let anime = MediaItem::new(
            1,
            root("in").join("x.mkv"),
            MediaKind::AnimeEpisode {
                show: "x".into(),
                episode: "01".into(),
            },
        );
        let movie = MediaItem::new(
            2,
            root("in").join("m.mkv"),
            MediaKind::Movie {
                title: "M".into(),
                year: None,
            },
        );
        let exists = tv(3, "exists.mkv", "Show");
        let same = MediaItem::new(
            4,
            root("Movies").join("Same").join("same.mkv"),
            MediaKind::Movie {
                title: "Same".into(),
                year: None,
            },
        );
        let fs = FakeFs::default()
            .with_file(root("TV").join("Show").join("Season 01").join("exists.mkv"));
        let s = Settings {
            movies_path: None,
            ..settings()
        };
        let p = plan(&[anime, movie.clone(), exists, same.clone()], &s, &fs);
        assert_eq!(p[0].issues, [PlanIssue::NeedsAniDbData]);
        assert_eq!(p[0].destination, None);
        assert_eq!(
            p[1].issues,
            [PlanIssue::MissingLibraryPath {
                kind: TargetKind::Movie
            }]
        );
        assert!(matches!(p[2].issues[..], [PlanIssue::TargetExists { .. }]));

        let p = plan(&[same], &settings(), &fs);
        assert_eq!(p[0].issues, [PlanIssue::SameAsSource]);
        assert!(!p[0].is_actionable());
        assert!(!p[0].issues[0].is_blocking());
    }

    #[test]
    fn duplicate_targets_flag_both_items() {
        let a = tv(1, "ep.mkv", "Show");
        let mut b = a.clone();
        b.id = 2;
        b.path = root("other").join("ep.mkv");
        let c = tv(3, "unique.mkv", "Show");
        let p = plan(&[a, b, c], &settings(), &FakeFs::default());
        assert!(matches!(
            p[0].issues[..],
            [PlanIssue::DuplicateTarget { other: 2, .. }]
        ));
        assert!(matches!(
            p[1].issues[..],
            [PlanIssue::DuplicateTarget { other: 1, .. }]
        ));
        assert!(p[2].issues.is_empty());
    }

    #[test]
    fn anime_with_subtitles() {
        let mut item = MediaItem::new(
            7,
            root("in").join("[G] Show - 01.mkv"),
            MediaKind::AnimeEpisode {
                show: "Show".into(),
                episode: "01".into(),
            },
        );
        item.subtitles = vec![
            SubtitleFile::new(root("in").join("[G] Show - 01.eng.srt"), 100),
            SubtitleFile::new(root("in").join("[G] Show - 01.en.ass"), 50),
            SubtitleFile::new(root("in").join("[G] Show - 01.en.srt"), 10),
        ];
        item.set_anime_info(AnimeFileInfo {
            romaji: "Show".into(),
            english: "Show EN".into(),
            epno: "1".into(),
            episode_english: "Pilot".into(),
            group_name: "G".into(),
            source: "Web".into(),
            video_resolution: "1280x720".into(),
            video_codec: "H264/AVC".into(),
            crc32: "0badf00d".into(),
        });

        let blocked = plan(std::slice::from_ref(&item), &settings(), &FakeFs::default());
        assert_eq!(
            blocked[0].issues,
            [PlanIssue::SubtitleCollision {
                target: "Show - 01 - Pilot [G][Web][1280x720][H264][0badf00d].en".into()
            }]
        );

        let largest = Settings {
            subtitle_duplicate_selection: SubtitleDuplicateSelection::Largest,
            ..settings()
        };
        let p = plan(&[item], &largest, &FakeFs::default());
        assert!(p[0].is_actionable());
        let dir = root("Anime").join("Show");
        assert_eq!(
            p[0].destination,
            Some(dir.join("Show - 01 - Pilot [G][Web][1280x720][H264][0badf00d].mkv"))
        );
        assert_eq!(
            p[0].subtitle_moves,
            [SubtitleMove {
                source: root("in").join("[G] Show - 01.eng.srt"),
                destination: dir
                    .join("Show - 01 - Pilot [G][Web][1280x720][H264][0badf00d].en.srt"),
                language: "en".into(),
            }]
        );
        assert_eq!(p[0].dropped_subtitles.len(), 2);
    }
}
