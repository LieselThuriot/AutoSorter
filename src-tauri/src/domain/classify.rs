use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use serde::Serialize;

use super::file_stem;
use super::media::MediaKind;

pub const VIDEO_EXTENSIONS: &[&str] = &[
    "avi", "wmv", "mov", "qt", "mkv", "mp4", "avchd", "flv", "swf", "m4v", "webm", "ts",
];
pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "sub", "vtt"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    Video,
    Subtitle,
    Other,
}

pub fn file_type(path: &Path) -> FileType {
    let Some(ext) = path.extension().map(|e| e.to_string_lossy()) else {
        return FileType::Other;
    };
    let is = |list: &[&str]| list.iter().any(|x| x.eq_ignore_ascii_case(&ext));
    if is(VIDEO_EXTENSIONS) {
        FileType::Video
    } else if is(SUBTITLE_EXTENSIONS) {
        FileType::Subtitle
    } else {
        FileType::Other
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Confidence {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    pub kind: MediaKind,
    pub confidence: Confidence,
}

type Matcher = fn(&str) -> Option<Classification>;

/// Tried in order; the first match wins.
const MATCHERS: &[Matcher] = &[
    match_renamed_anime_episode,
    match_renamed_anime_movie,
    match_fansub_anime,
    match_tv,
    match_movie_with_year,
];

pub fn classify(path: &Path) -> Classification {
    let stem = file_stem(path);
    MATCHERS
        .iter()
        .find_map(|m| m(&stem))
        .unwrap_or_else(|| fallback(&stem))
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static regex must compile")
}

fn cap<'a>(c: &Captures<'a>, name: &str) -> &'a str {
    c.name(name).map_or("", |m| m.as_str())
}

/// Dots/underscores → spaces, collapse whitespace, trim separators.
pub fn clean_name(raw: &str) -> String {
    let replaced = raw.replace(['.', '_'], " ");
    let collapsed = replaced.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '-' | '(' | '[' | ','))
        .to_string()
}

const EPISODE_TOKEN: &str = r"\d+(?:\.\d+)?|(?:OP|ED|NCOP|NCED|[SCTPO])\d+";

static RENAMED_EPISODE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?<aniName>.+) - (?<aniEpisode>\d+|(?:OP|ED|[SCTPO])\d+) - (?<title>.+?) (?<group>\[.*\])(?<source>\[.*\])(?<resolution>\[.*\])(?<encoding>\[.*\])(?<crc32>\[.*\])$",
    )
});

/// Files already renamed by AutoSorter: `Show - 01 - Title [grp][src][res][codec][crc]`.
pub fn match_renamed_anime_episode(stem: &str) -> Option<Classification> {
    if stem.starts_with('[') {
        return None;
    }
    let c = RENAMED_EPISODE.captures(stem)?;
    Some(Classification {
        kind: MediaKind::AnimeEpisode {
            show: cap(&c, "aniName").replace('.', " ").trim().to_string(),
            episode: cap(&c, "aniEpisode").to_string(),
        },
        confidence: Confidence::High,
    })
}

static RENAMED_MOVIE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?<title>.+) (?<group>\[.*\])(?<source>\[.*\])(?<resolution>\[.*\])(?<encoding>\[.*\])(?<crc32>\[.*\])$",
    )
});

/// Anime movies already renamed by AutoSorter: `Title [grp][src][res][codec][crc]`.
pub fn match_renamed_anime_movie(stem: &str) -> Option<Classification> {
    if stem.starts_with('[') {
        return None;
    }
    let c = RENAMED_MOVIE.captures(stem)?;
    Some(Classification {
        kind: MediaKind::AnimeMovie {
            title: cap(&c, "title").replace('.', " ").trim().to_string(),
        },
        confidence: Confidence::High,
    })
}

static FANSUB: LazyLock<Regex> = LazyLock::new(|| {
    re(&format!(
        r"(?i)^\[(?<group>[^\]]+)\]\s*(?<name>.+?)\s+-\s+(?<ep>{EPISODE_TOKEN})(?:v\d+)?(?:\s*(?:\[[^\]]*\]|\([^)]*\)))*(?:\s.*)?$"
    ))
});

/// `[Group] Name - 01v2 [1080p][ABCD1234]`.
pub fn match_fansub_anime(stem: &str) -> Option<Classification> {
    let normalized = stem.replace('_', " ");
    let c = FANSUB.captures(&normalized)?;
    let show = clean_name(cap(&c, "name"));
    if show.is_empty() {
        return None;
    }
    Some(Classification {
        kind: MediaKind::AnimeEpisode {
            show,
            episode: cap(&c, "ep").to_uppercase(),
        },
        confidence: Confidence::High,
    })
}

static TV_SXXEYY: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?i)(?:^|[\s._\-\[\(])S(?<season>\d{1,2})[\s._]?E(?<ep>\d{1,3})(?<more>(?:[\s._]?-?[\s._]?E\d{1,3}|-\d{1,3}(?:[^\dpi]|$))*)",
    )
});
static TV_MORE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(-)?\s*E?(\d{1,3})"));
static TV_NXNN: LazyLock<Regex> = LazyLock::new(|| {
    re(r"(?i)(?:^|[\s._\-\[\(])(?<season>\d{1,2})x(?<ep>\d{2,3})(?:$|[\s._\-\]\)])")
});

/// `Show.S01E02`, `Show S01E01E02`, `Show S01E01-E03`, `Show 1x02`.
pub fn match_tv(stem: &str) -> Option<Classification> {
    let (c, more) = if let Some(c) = TV_SXXEYY.captures(stem) {
        let more = cap(&c, "more").to_string();
        (c, more)
    } else {
        (TV_NXNN.captures(stem)?, String::new())
    };
    let whole = c.get(0)?;
    let season: u32 = cap(&c, "season").parse().ok()?;
    let first: u32 = cap(&c, "ep").parse().ok()?;

    let mut episodes = vec![first];
    for m in TV_MORE.captures_iter(&more) {
        let Some(n) = m.get(2).and_then(|n| n.as_str().parse::<u32>().ok()) else {
            continue;
        };
        let last = episodes.last().copied().unwrap_or(first);
        if m.get(1).is_some() && n > last && n - last <= 50 {
            episodes.extend(last + 1..=n);
        } else if !episodes.contains(&n) {
            episodes.push(n);
        }
    }

    let show = clean_name(&stem[..whole.start()]);
    if show.is_empty() {
        return None;
    }
    Some(Classification {
        kind: MediaKind::TvEpisode {
            show,
            season,
            episodes,
        },
        confidence: Confidence::High,
    })
}

static MOVIE_YEAR: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?<name>.+)[\s._\-\(\[]+(?<year>(?:19|20)\d{2})(?:$|[\s._\-\)\]])"));

/// `Name (1999)`, `Name.2010.1080p` – the last plausible year wins.
pub fn match_movie_with_year(stem: &str) -> Option<Classification> {
    let c = MOVIE_YEAR.captures(stem)?;
    let title = clean_name(cap(&c, "name"));
    if title.is_empty() {
        return None;
    }
    Some(Classification {
        kind: MediaKind::Movie {
            title,
            year: cap(&c, "year").parse().ok(),
        },
        confidence: Confidence::Medium,
    })
}

fn fallback(stem: &str) -> Classification {
    Classification {
        kind: MediaKind::Movie {
            title: stem.to_string(),
            year: None,
        },
        confidence: Confidence::Low,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn classify_name(name: &str) -> Classification {
        classify(&PathBuf::from("in").join(name))
    }

    fn tv(show: &str, season: u32, episodes: &[u32]) -> MediaKind {
        MediaKind::TvEpisode {
            show: show.into(),
            season,
            episodes: episodes.to_vec(),
        }
    }

    fn anime(show: &str, episode: &str) -> MediaKind {
        MediaKind::AnimeEpisode {
            show: show.into(),
            episode: episode.into(),
        }
    }

    fn movie(title: &str, year: Option<u16>) -> MediaKind {
        MediaKind::Movie {
            title: title.into(),
            year,
        }
    }

    #[test]
    fn file_types() {
        assert_eq!(file_type(Path::new("a.MKV")), FileType::Video);
        assert_eq!(file_type(Path::new("a.m4v")), FileType::Video);
        assert_eq!(file_type(Path::new("a.srt")), FileType::Subtitle);
        assert_eq!(file_type(Path::new("a.ASS")), FileType::Subtitle);
        assert_eq!(file_type(Path::new("a.nfo")), FileType::Other);
        assert_eq!(file_type(Path::new("noext")), FileType::Other);
    }

    #[test]
    fn renamed_anime_episode() {
        let c = match_renamed_anime_episode(
            "Shingeki no Kyojin - 01 - To You, 2,000 Years From Now [HorribleSubs][TV][1920x1080][H264][a1b2c3d4]",
        )
        .expect("match");
        assert_eq!(c.kind, anime("Shingeki no Kyojin", "01"));
        let c = match_renamed_anime_episode("Show - S1 - Recap [G][DVD][640x480][XviD][deadbeef]")
            .expect("special");
        assert_eq!(c.kind, anime("Show", "S1"));
        assert!(match_renamed_anime_episode("Show - 01 - Title").is_none());
        assert!(match_renamed_anime_episode("[G] Show - 01 - T [a][b][c][d][e]").is_none());
    }

    #[test]
    fn renamed_anime_movie() {
        let c =
            match_renamed_anime_movie("Kimi no Na wa. [Group][Blu-ray][1920x1080][HEVC][0a1b2c3d]")
                .expect("match");
        assert_eq!(
            c.kind,
            MediaKind::AnimeMovie {
                title: "Kimi no Na wa".into()
            }
        );
        assert!(match_renamed_anime_movie("Movie [1080p]").is_none());
    }

    #[test]
    fn fansub_variants() {
        let cases = [
            (
                "[HorribleSubs] One Piece - 1000 [1080p]",
                "One Piece",
                "1000",
            ),
            (
                "[SubsPlease] Jujutsu Kaisen - 01 (1080p) [ABCD1234]",
                "Jujutsu Kaisen",
                "01",
            ),
            (
                "[Erai-raws] Spy x Family - 12v2 [720p][Multiple Subtitle]",
                "Spy x Family",
                "12",
            ),
            ("[Group] Show Name - 12.5 [BD 1080p]", "Show Name", "12.5"),
            (
                "[Coalgirls]_Clannad_-_05_(1920x1080_Blu-Ray_FLAC)_[1A2B3C4D]",
                "Clannad",
                "05",
            ),
            ("[Group] Show - S1 [720p]", "Show", "S1"),
            ("[Group] Show - op1", "Show", "OP1"),
            (
                "[Group] Re Zero - Starting Life - 03 (BD 1080p)",
                "Re Zero - Starting Life",
                "03",
            ),
            ("[Judas] Vinland Saga - 24", "Vinland Saga", "24"),
        ];
        for (name, show, ep) in cases {
            let c = classify_name(&format!("{name}.mkv"));
            assert_eq!(c.kind, anime(show, ep), "{name}");
            assert_eq!(c.confidence, Confidence::High);
        }
    }

    #[test]
    fn tv_variants() {
        let cases: &[(&str, MediaKind)] = &[
            (
                "The.Office.US.S02E03.720p.HDTV.x264",
                tv("The Office US", 2, &[3]),
            ),
            (
                "Breaking_Bad_S05E14_Ozymandias",
                tv("Breaking Bad", 5, &[14]),
            ),
            (
                "Game of Thrones - S08E06 - The Iron Throne",
                tv("Game of Thrones", 8, &[6]),
            ),
            ("show.name.s1e2", tv("show name", 1, &[2])),
            ("Friends.S01E01E02.DVDRip", tv("Friends", 1, &[1, 2])),
            ("Friends.S01E01-E03.DVDRip", tv("Friends", 1, &[1, 2, 3])),
            ("Friends S01E16-17", tv("Friends", 1, &[16, 17])),
            (
                "Doctor.Who.2005.S10E01.1080p",
                tv("Doctor Who 2005", 10, &[1]),
            ),
            ("Firefly 1x02 The Train Job", tv("Firefly", 1, &[2])),
            ("Lost.4x013.HDTV", tv("Lost", 4, &[13])),
            ("Show (2019) [S02E10]", tv("Show (2019)", 2, &[10])),
        ];
        for (name, kind) in cases {
            assert_eq!(&classify_name(&format!("{name}.mkv")).kind, kind, "{name}");
        }
    }

    #[test]
    fn tv_rejects_resolution_and_missing_show() {
        assert!(match_tv("Movie.1920x1080").is_none());
        assert!(match_tv("S01E01").is_none());
    }

    #[test]
    fn movies() {
        let cases: &[(&str, MediaKind)] = &[
            (
                "The.Matrix.1999.1080p.BluRay.x264",
                movie("The Matrix", Some(1999)),
            ),
            ("Inception (2010)", movie("Inception", Some(2010))),
            (
                "Blade Runner 2049 (2017) [1080p]",
                movie("Blade Runner 2049", Some(2017)),
            ),
            (
                "2001 A Space Odyssey 1968",
                movie("2001 A Space Odyssey", Some(1968)),
            ),
            ("Parasite_2019", movie("Parasite", Some(2019))),
        ];
        for (name, kind) in cases {
            let c = classify_name(&format!("{name}.mp4"));
            assert_eq!(&c.kind, kind, "{name}");
            assert_eq!(c.confidence, Confidence::Medium);
        }
    }

    #[test]
    fn fallback_uses_stem() {
        for name in ["Home Video", "1999", "clip.final"] {
            let c = classify_name(&format!("{name}.avi"));
            assert_eq!(c.kind, movie(name, None), "{name}");
            assert_eq!(c.confidence, Confidence::Low);
        }
    }

    #[test]
    fn clean_name_rules() {
        assert_eq!(clean_name(" The.Show_Name -"), "The Show Name");
        assert_eq!(clean_name("a..b"), "a b");
    }
}
