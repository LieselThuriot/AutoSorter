use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use super::file_stem;
use super::subtitle::SubtitleFile;

pub type ItemId = u64;

/// Hands out process-unique, monotonically increasing item ids.
#[derive(Debug, Default)]
pub struct IdGenerator {
    next: AtomicU64,
}

impl IdGenerator {
    pub fn next_id(&self) -> ItemId {
        self.next.fetch_add(1, Ordering::Relaxed) + 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum MediaKind {
    TvEpisode {
        show: String,
        season: u32,
        episodes: Vec<u32>,
    },
    Movie {
        title: String,
        year: Option<u16>,
    },
    /// `episode` is kept as written ("01", "12.5", "S1", "OP1").
    AnimeEpisode {
        show: String,
        episode: String,
    },
    AnimeMovie {
        title: String,
    },
}

impl MediaKind {
    pub fn target(&self) -> TargetKind {
        match self {
            MediaKind::TvEpisode { .. } => TargetKind::TvEpisode,
            MediaKind::Movie { .. } => TargetKind::Movie,
            MediaKind::AnimeEpisode { .. } => TargetKind::AnimeEpisode,
            MediaKind::AnimeMovie { .. } => TargetKind::AnimeMovie,
        }
    }

    pub fn is_anime(&self) -> bool {
        self.target().is_anime()
    }

    /// Show name or title.
    pub fn primary_name(&self) -> &str {
        match self {
            MediaKind::TvEpisode { show, .. } | MediaKind::AnimeEpisode { show, .. } => show,
            MediaKind::Movie { title, .. } | MediaKind::AnimeMovie { title } => title,
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            MediaKind::TvEpisode {
                show,
                season,
                episodes,
            } => {
                let eps: String = episodes.iter().map(|e| format!("E{e:02}")).collect();
                format!("{show} S{season:02}{eps}")
            }
            MediaKind::Movie {
                title,
                year: Some(y),
            } => format!("{title} ({y})"),
            MediaKind::Movie { title, year: None } => title.clone(),
            MediaKind::AnimeEpisode { show, episode } => format!("{show} - {episode}"),
            MediaKind::AnimeMovie { title } => title.clone(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TargetKind {
    TvEpisode,
    Movie,
    AnimeEpisode,
    AnimeMovie,
}

impl TargetKind {
    pub fn is_anime(self) -> bool {
        matches!(self, TargetKind::AnimeEpisode | TargetKind::AnimeMovie)
    }
}

/// AniDB-derived data needed for anime naming. `crc32` is lowercase hex, as the
/// legacy hasher produced (`b.ToString("x2")`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AnimeFileInfo {
    pub romaji: String,
    pub english: String,
    /// As returned by AniDB, e.g. "01", "1", "S1".
    pub epno: String,
    pub episode_english: String,
    pub group_name: String,
    pub source: String,
    pub video_resolution: String,
    pub video_codec: String,
    pub crc32: String,
}

impl AnimeFileInfo {
    /// Romaji title if present, otherwise English.
    pub fn preferred_title(&self) -> &str {
        if self.romaji.is_empty() {
            &self.english
        } else {
            &self.romaji
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ItemStatus {
    Ready,
    NeedsAniDbData,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaItem {
    pub id: ItemId,
    pub path: PathBuf,
    pub kind: MediaKind,
    pub display_name: String,
    pub subtitles: Vec<SubtitleFile>,
    pub anime_info: Option<AnimeFileInfo>,
    pub status: ItemStatus,
    /// User-chosen file stem for a TV episode (legacy `ReadableName`); `None` keeps the original.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_stem: Option<String>,
}

impl MediaItem {
    pub fn new(id: ItemId, path: PathBuf, kind: MediaKind) -> Self {
        let status = initial_status(&kind);
        Self {
            id,
            path,
            display_name: kind.display_name(),
            kind,
            subtitles: Vec::new(),
            anime_info: None,
            status,
            custom_stem: None,
        }
    }

    pub fn set_anime_info(&mut self, info: AnimeFileInfo) {
        self.anime_info = Some(info);
        self.status = ItemStatus::Ready;
    }
}

fn initial_status(kind: &MediaKind) -> ItemStatus {
    if kind.is_anime() {
        ItemStatus::NeedsAniDbData
    } else {
        ItemStatus::Ready
    }
}

/// Optional overrides for [`change_kind`]; absent values are derived from the current kind.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ChangeKindParams {
    /// Show name (TV/anime episode) or title (movie/anime movie).
    pub name: Option<String>,
    pub season: Option<u32>,
    pub episodes: Option<Vec<u32>>,
    pub episode: Option<String>,
    pub year: Option<u16>,
}

/// Converts an item to any kind, keeping path and subtitles. Anime targets drop
/// any AniDB info and require a fresh lookup.
pub fn change_kind(item: &mut MediaItem, target: TargetKind, params: ChangeKindParams) {
    let current = &item.kind;
    let name = params
        .name
        .filter(|n| !n.trim().is_empty())
        .map(|n| n.trim().to_string())
        .unwrap_or_else(|| {
            let n = current.primary_name().trim();
            if n.is_empty() {
                file_stem(&item.path)
            } else {
                n.to_string()
            }
        });

    let new_kind = match target {
        TargetKind::TvEpisode => {
            let (cur_season, cur_eps) = match current {
                MediaKind::TvEpisode {
                    season, episodes, ..
                } => (*season, episodes.clone()),
                MediaKind::AnimeEpisode { episode, .. } => (
                    1,
                    episode
                        .parse::<f32>()
                        .ok()
                        .map(|e| e as u32)
                        .into_iter()
                        .collect(),
                ),
                _ => (1, Vec::new()),
            };
            let mut episodes = params.episodes.unwrap_or(cur_eps);
            if episodes.is_empty() {
                episodes.push(1);
            }
            MediaKind::TvEpisode {
                show: name,
                season: params.season.unwrap_or(cur_season),
                episodes,
            }
        }
        TargetKind::Movie => {
            let cur_year = match current {
                MediaKind::Movie { year, .. } => *year,
                _ => None,
            };
            MediaKind::Movie {
                title: name,
                year: params.year.or(cur_year),
            }
        }
        TargetKind::AnimeEpisode => {
            let cur_episode = match current {
                MediaKind::AnimeEpisode { episode, .. } => episode.clone(),
                MediaKind::TvEpisode { episodes, .. } => episodes
                    .first()
                    .map(|e| format!("{e:02}"))
                    .unwrap_or_else(|| "01".to_string()),
                _ => "01".to_string(),
            };
            MediaKind::AnimeEpisode {
                show: name,
                episode: params
                    .episode
                    .filter(|e| !e.trim().is_empty())
                    .map(|e| e.trim().to_string())
                    .unwrap_or(cur_episode),
            }
        }
        TargetKind::AnimeMovie => MediaKind::AnimeMovie { title: name },
    };

    item.display_name = new_kind.display_name();
    item.status = initial_status(&new_kind);
    item.kind = new_kind;
    item.anime_info = None;
    if target != TargetKind::TvEpisode {
        item.custom_stem = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::subtitle::SubtitleFile;

    const ALL: [TargetKind; 4] = [
        TargetKind::TvEpisode,
        TargetKind::Movie,
        TargetKind::AnimeEpisode,
        TargetKind::AnimeMovie,
    ];

    fn sample(kind: TargetKind) -> MediaItem {
        let k = match kind {
            TargetKind::TvEpisode => MediaKind::TvEpisode {
                show: "Show".into(),
                season: 2,
                episodes: vec![5, 6],
            },
            TargetKind::Movie => MediaKind::Movie {
                title: "Show".into(),
                year: Some(1999),
            },
            TargetKind::AnimeEpisode => MediaKind::AnimeEpisode {
                show: "Show".into(),
                episode: "07".into(),
            },
            TargetKind::AnimeMovie => MediaKind::AnimeMovie {
                title: "Show".into(),
            },
        };
        let mut item = MediaItem::new(1, PathBuf::from("in").join("file.mkv"), k);
        item.subtitles.push(SubtitleFile::new(
            PathBuf::from("in").join("file.en.srt"),
            10,
        ));
        if kind.is_anime() {
            item.set_anime_info(AnimeFileInfo::default());
        }
        item
    }

    #[test]
    fn all_twelve_directions_preserve_path_and_subtitles() {
        for from in ALL {
            for to in ALL {
                if from == to {
                    continue;
                }
                let mut item = sample(from);
                let before = item.clone();
                change_kind(&mut item, to, ChangeKindParams::default());
                assert_eq!(item.kind.target(), to, "{from:?} -> {to:?}");
                assert_eq!(item.path, before.path);
                assert_eq!(item.subtitles, before.subtitles);
                assert_eq!(item.kind.primary_name(), "Show");
                assert_eq!(item.anime_info, None);
                let expected = if to.is_anime() {
                    ItemStatus::NeedsAniDbData
                } else {
                    ItemStatus::Ready
                };
                assert_eq!(item.status, expected);
                assert_eq!(item.display_name, item.kind.display_name());
            }
        }
    }

    #[test]
    fn tv_defaults_derived_from_current() {
        let mut item = sample(TargetKind::AnimeEpisode);
        change_kind(
            &mut item,
            TargetKind::TvEpisode,
            ChangeKindParams::default(),
        );
        assert_eq!(
            item.kind,
            MediaKind::TvEpisode {
                show: "Show".into(),
                season: 1,
                episodes: vec![7]
            }
        );

        let mut item = sample(TargetKind::Movie);
        change_kind(
            &mut item,
            TargetKind::TvEpisode,
            ChangeKindParams {
                name: Some("Other".into()),
                season: Some(3),
                ..Default::default()
            },
        );
        assert_eq!(
            item.kind,
            MediaKind::TvEpisode {
                show: "Other".into(),
                season: 3,
                episodes: vec![1]
            }
        );
    }

    #[test]
    fn tv_to_anime_episode_uses_first_episode() {
        let mut item = sample(TargetKind::TvEpisode);
        change_kind(
            &mut item,
            TargetKind::AnimeEpisode,
            ChangeKindParams::default(),
        );
        assert_eq!(
            item.kind,
            MediaKind::AnimeEpisode {
                show: "Show".into(),
                episode: "05".into()
            }
        );
    }

    #[test]
    fn same_kind_change_resets_anime_info() {
        let mut item = sample(TargetKind::AnimeMovie);
        assert_eq!(item.status, ItemStatus::Ready);
        change_kind(
            &mut item,
            TargetKind::AnimeMovie,
            ChangeKindParams::default(),
        );
        assert_eq!(item.status, ItemStatus::NeedsAniDbData);
    }

    #[test]
    fn ids_increment() {
        let g = IdGenerator::default();
        assert_eq!(g.next_id(), 1);
        assert_eq!(g.next_id(), 2);
    }
}
