use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde::Serialize;

use super::media::{AnimeFileInfo, MediaItem, MediaKind, TargetKind};
use super::{dotted_extension, file_stem};
use crate::settings::Settings;

pub const MAX_COMPONENT_LEN: usize = 200;

static ILLEGAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[\\":/*|<>?]"#).expect("static regex must compile"));
static WHITESPACE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s+").expect("static regex must compile"));

/// Legacy `LocalFile.ReplaceIllegalCharacters`: each of `\ " : / * | < > ?` becomes a space.
pub fn replace_illegal_characters(name: &str) -> String {
    ILLEGAL.replace_all(name, " ").into_owned()
}

/// Legacy `AnimeFile.ResolveSafeName` (plus backslash): backtick → apostrophe, illegal
/// characters → space, whitespace collapsed, trimmed.
pub fn safe_name(name: &str) -> String {
    let name = name.replace('`', "'");
    let name = ILLEGAL.replace_all(&name, " ");
    WHITESPACE.replace_all(&name, " ").trim().to_string()
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// Makes a single path component portable: illegal/control characters → space, trailing
/// dots/spaces trimmed, Windows reserved names suffixed with `_`, length capped.
pub fn sanitize_component(name: &str) -> String {
    let replaced: String = replace_illegal_characters(name)
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut out: String = replaced
        .trim_start()
        .chars()
        .take(MAX_COMPONENT_LEN)
        .collect();
    out.truncate(out.trim_end_matches(['.', ' ']).len());
    if out.is_empty() {
        return "_".to_string();
    }
    let base_len = out.find('.').unwrap_or(out.len());
    if RESERVED
        .iter()
        .any(|r| r.eq_ignore_ascii_case(out[..base_len].trim_end()))
    {
        out.insert(base_len, '_');
    }
    out
}

/// Legacy `spl_epno ?? epno.ToString("D2")`: numeric episode numbers are zero-padded to
/// two digits, anything else ("S1", "C2") is kept verbatim.
pub fn format_epno(epno: &str) -> String {
    let trimmed = epno.trim();
    match trimmed.parse::<u32>() {
        Ok(n) => format!("{n:02}"),
        Err(_) => trimmed.to_string(),
    }
}

fn vcodec_first(codec: &str) -> &str {
    codec.split('/').next().unwrap_or_default()
}

pub fn anime_show_folder(info: &AnimeFileInfo) -> String {
    safe_name(info.preferred_title())
}

pub fn anime_episode_stem(info: &AnimeFileInfo) -> String {
    replace_illegal_characters(&format!(
        "{} - {} - {} [{}][{}][{}][{}][{}]",
        anime_show_folder(info),
        format_epno(&info.epno),
        info.episode_english,
        info.group_name,
        info.source,
        info.video_resolution,
        vcodec_first(&info.video_codec),
        info.crc32,
    ))
}

pub fn anime_movie_stem(info: &AnimeFileInfo) -> String {
    replace_illegal_characters(&format!(
        "{} [{}][{}][{}][{}][{}]",
        info.preferred_title(),
        info.group_name,
        info.source,
        info.video_resolution,
        vcodec_first(&info.video_codec),
        info.crc32,
    ))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Destination {
    pub dir: PathBuf,
    /// Final file stem; subtitles derive their names from it.
    pub stem: String,
    pub extension: String,
}

impl Destination {
    pub fn path(&self) -> PathBuf {
        self.dir.join(format!("{}{}", self.stem, self.extension))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum NamingIssue {
    MissingLibraryPath { kind: TargetKind },
    NeedsAniDbData,
}

pub fn library_root(settings: &Settings, kind: TargetKind) -> Option<&Path> {
    let p = match kind {
        TargetKind::TvEpisode => &settings.tv_path,
        TargetKind::Movie => &settings.movies_path,
        TargetKind::AnimeEpisode => &settings.anime_path,
        TargetKind::AnimeMovie => &settings.anime_movies_path,
    };
    p.as_deref().filter(|p| !p.as_os_str().is_empty())
}

/// Computes the destination. `tv_show_folder` overrides the TV show folder name
/// (used by similar-folder search).
pub fn destination(
    item: &MediaItem,
    settings: &Settings,
    tv_show_folder: Option<&str>,
) -> Result<Destination, NamingIssue> {
    let target = item.kind.target();
    if target.is_anime() && item.anime_info.is_none() {
        return Err(NamingIssue::NeedsAniDbData);
    }
    let root =
        library_root(settings, target).ok_or(NamingIssue::MissingLibraryPath { kind: target })?;
    let extension = dotted_extension(&item.path);
    let original_stem = sanitize_component(&file_stem(&item.path));

    let (dir, stem) = match (&item.kind, &item.anime_info) {
        (MediaKind::TvEpisode { show, season, .. }, _) => {
            let folder =
                tv_show_folder.map_or_else(|| sanitize_component(show), sanitize_component);
            (
                root.join(folder).join(format!("Season {season:02}")),
                item.custom_stem
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map_or(original_stem, |s| {
                        sanitize_component(&replace_illegal_characters(s))
                    }),
            )
        }
        (MediaKind::Movie { title, .. }, _) => {
            (root.join(sanitize_component(title)), original_stem)
        }
        (MediaKind::AnimeEpisode { .. }, Some(info)) => (
            root.join(sanitize_component(&anime_show_folder(info))),
            sanitize_component(&anime_episode_stem(info)),
        ),
        (MediaKind::AnimeMovie { .. }, Some(info)) => (
            root.join(sanitize_component(&safe_name(info.preferred_title()))),
            sanitize_component(&anime_movie_stem(info)),
        ),
        (MediaKind::AnimeEpisode { .. } | MediaKind::AnimeMovie { .. }, None) => {
            return Err(NamingIssue::NeedsAniDbData)
        }
    };
    Ok(Destination {
        dir,
        stem,
        extension,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::media::MediaItem;

    fn info() -> AnimeFileInfo {
        AnimeFileInfo {
            romaji: "Shingeki no Kyojin".into(),
            english: "Attack on Titan".into(),
            epno: "1".into(),
            episode_english: "To You, 2,000 Years From Now".into(),
            group_name: "HorribleSubs".into(),
            source: "TV".into(),
            video_resolution: "1920x1080".into(),
            video_codec: "H264/AVC".into(),
            crc32: "a1b2c3d4".into(),
        }
    }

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
            ..Settings::default()
        }
    }

    #[test]
    fn safe_name_golden() {
        assert_eq!(safe_name("Fate/stay night"), "Fate stay night");
        assert_eq!(safe_name("Re:Zero  `Kara`"), "Re Zero 'Kara'");
        assert_eq!(safe_name(" What?! <Test> | \"Q\" * "), "What ! Test Q");
        assert_eq!(safe_name("a\\b"), "a b");
    }

    #[test]
    fn replace_illegal_golden() {
        assert_eq!(replace_illegal_characters("a:b/c"), "a b c");
        assert_eq!(replace_illegal_characters("x  ?y"), "x   y");
        assert_eq!(replace_illegal_characters("`ok`"), "`ok`");
    }

    #[test]
    fn epno_formatting() {
        assert_eq!(format_epno("1"), "01");
        assert_eq!(format_epno("01"), "01");
        assert_eq!(format_epno("123"), "123");
        assert_eq!(format_epno("S1"), "S1");
        assert_eq!(format_epno("C2"), "C2");
    }

    #[test]
    fn anime_episode_golden() {
        assert_eq!(
            anime_episode_stem(&info()),
            "Shingeki no Kyojin - 01 - To You, 2,000 Years From Now [HorribleSubs][TV][1920x1080][H264][a1b2c3d4]"
        );
        let mut i = info();
        i.romaji = String::new();
        i.epno = "S2".into();
        i.episode_english = "Recap: Part 1/2".into();
        i.video_codec = "HEVC".into();
        assert_eq!(
            anime_episode_stem(&i),
            "Attack on Titan - S2 - Recap  Part 1 2 [HorribleSubs][TV][1920x1080][HEVC][a1b2c3d4]"
        );
        assert_eq!(anime_show_folder(&i), "Attack on Titan");
    }

    #[test]
    fn anime_movie_golden() {
        let mut i = info();
        i.romaji = "Kimi no Na wa.".into();
        assert_eq!(
            anime_movie_stem(&i),
            "Kimi no Na wa. [HorribleSubs][TV][1920x1080][H264][a1b2c3d4]"
        );
    }

    #[test]
    fn destinations() {
        let s = settings();
        let tv = MediaItem::new(
            1,
            root("in").join("The.Office.S02E03.mkv"),
            MediaKind::TvEpisode {
                show: "The Office".into(),
                season: 2,
                episodes: vec![3],
            },
        );
        assert_eq!(
            destination(&tv, &s, None).expect("tv").path(),
            root("TV")
                .join("The Office")
                .join("Season 02")
                .join("The.Office.S02E03.mkv")
        );
        assert_eq!(
            destination(&tv, &s, Some("the office")).expect("tv").dir,
            root("TV").join("the office").join("Season 02")
        );
        let mut renamed = tv.clone();
        renamed.custom_stem = Some("Pilot: Part 1?".into());
        assert_eq!(
            destination(&renamed, &s, None).expect("tv").path(),
            root("TV")
                .join("The Office")
                .join("Season 02")
                .join("Pilot  Part 1.mkv")
        );

        let movie = MediaItem::new(
            2,
            root("in").join("The.Matrix.1999.mp4"),
            MediaKind::Movie {
                title: "The Matrix".into(),
                year: Some(1999),
            },
        );
        assert_eq!(
            destination(&movie, &s, None).expect("movie").path(),
            root("Movies")
                .join("The Matrix")
                .join("The.Matrix.1999.mp4")
        );

        let mut ep = MediaItem::new(
            3,
            root("in").join("x.mkv"),
            MediaKind::AnimeEpisode {
                show: "x".into(),
                episode: "01".into(),
            },
        );
        assert_eq!(destination(&ep, &s, None), Err(NamingIssue::NeedsAniDbData));
        ep.set_anime_info(info());
        let d = destination(&ep, &s, None).expect("anime");
        assert_eq!(d.dir, root("Anime").join("Shingeki no Kyojin"));
        assert_eq!(d.extension, ".mkv");

        let mut mv = MediaItem::new(
            4,
            root("in").join("y.mkv"),
            MediaKind::AnimeMovie { title: "y".into() },
        );
        let mut i = info();
        i.romaji = "Movie: The Sequel?".into();
        mv.set_anime_info(i);
        let d = destination(&mv, &s, None).expect("anime movie");
        assert_eq!(d.dir, root("AnimeMovies").join("Movie The Sequel"));
        assert_eq!(
            d.stem,
            "Movie  The Sequel  [HorribleSubs][TV][1920x1080][H264][a1b2c3d4]"
        );

        let no_paths = Settings::default();
        assert_eq!(
            destination(&movie, &no_paths, None),
            Err(NamingIssue::MissingLibraryPath {
                kind: TargetKind::Movie
            })
        );
    }

    #[test]
    fn component_sanitizing() {
        assert_eq!(sanitize_component("Name. . "), "Name");
        assert_eq!(sanitize_component("CON"), "CON_");
        assert_eq!(sanitize_component("nul.txt"), "nul_.txt");
        assert_eq!(sanitize_component("Console"), "Console");
        assert_eq!(sanitize_component("..."), "_");
        assert_eq!(sanitize_component("a\tb"), "a b");
        let long = "x".repeat(300);
        assert_eq!(sanitize_component(&long).chars().count(), MAX_COMPONENT_LEN);
    }
}
