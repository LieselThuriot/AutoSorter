use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::media::ItemId;
use super::{file_stem, path_is_within, paths_equal};

use crate::settings::SubtitleDuplicateSelection;

pub const UNDETERMINED: &str = "und";

const SEPARATORS: [char; 4] = ['.', '_', '-', ' '];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Language {
    pub name: &'static str,
    pub iso1: &'static str,
    pub iso2t: &'static str,
    pub iso2b: &'static str,
}

const fn lang(
    name: &'static str,
    iso1: &'static str,
    iso2t: &'static str,
    iso2b: &'static str,
) -> Language {
    Language {
        name,
        iso1,
        iso2t,
        iso2b,
    }
}

pub const LANGUAGES: &[Language] = &[
    lang("English", "en", "eng", "eng"),
    lang("Japanese", "ja", "jpn", "jpn"),
    lang("Dutch", "nl", "nld", "dut"),
    lang("German", "de", "deu", "ger"),
    lang("French", "fr", "fra", "fre"),
    lang("Spanish", "es", "spa", "spa"),
    lang("Portuguese", "pt", "por", "por"),
    lang("Italian", "it", "ita", "ita"),
    lang("Russian", "ru", "rus", "rus"),
    lang("Chinese", "zh", "zho", "chi"),
    lang("Korean", "ko", "kor", "kor"),
    lang("Arabic", "ar", "ara", "ara"),
    lang("Hindi", "hi", "hin", "hin"),
    lang("Polish", "pl", "pol", "pol"),
    lang("Swedish", "sv", "swe", "swe"),
    lang("Norwegian", "no", "nor", "nor"),
    lang("Norwegian Bokmal", "nb", "nob", "nob"),
    lang("Norwegian Nynorsk", "nn", "nno", "nno"),
    lang("Danish", "da", "dan", "dan"),
    lang("Finnish", "fi", "fin", "fin"),
    lang("Icelandic", "is", "isl", "ice"),
    lang("Greek", "el", "ell", "gre"),
    lang("Turkish", "tr", "tur", "tur"),
    lang("Hebrew", "he", "heb", "heb"),
    lang("Czech", "cs", "ces", "cze"),
    lang("Slovak", "sk", "slk", "slo"),
    lang("Slovenian", "sl", "slv", "slv"),
    lang("Hungarian", "hu", "hun", "hun"),
    lang("Romanian", "ro", "ron", "rum"),
    lang("Bulgarian", "bg", "bul", "bul"),
    lang("Croatian", "hr", "hrv", "hrv"),
    lang("Serbian", "sr", "srp", "srp"),
    lang("Bosnian", "bs", "bos", "bos"),
    lang("Macedonian", "mk", "mkd", "mac"),
    lang("Albanian", "sq", "sqi", "alb"),
    lang("Ukrainian", "uk", "ukr", "ukr"),
    lang("Belarusian", "be", "bel", "bel"),
    lang("Lithuanian", "lt", "lit", "lit"),
    lang("Latvian", "lv", "lav", "lav"),
    lang("Estonian", "et", "est", "est"),
    lang("Thai", "th", "tha", "tha"),
    lang("Vietnamese", "vi", "vie", "vie"),
    lang("Indonesian", "id", "ind", "ind"),
    lang("Malay", "ms", "msa", "may"),
    lang("Filipino", "tl", "tgl", "tgl"),
    lang("Persian", "fa", "fas", "per"),
    lang("Urdu", "ur", "urd", "urd"),
    lang("Bengali", "bn", "ben", "ben"),
    lang("Tamil", "ta", "tam", "tam"),
    lang("Telugu", "te", "tel", "tel"),
    lang("Catalan", "ca", "cat", "cat"),
    lang("Basque", "eu", "eus", "baq"),
    lang("Galician", "gl", "glg", "glg"),
    lang("Welsh", "cy", "cym", "wel"),
    lang("Irish", "ga", "gle", "gle"),
    lang("Afrikaans", "af", "afr", "afr"),
    lang("Swahili", "sw", "swa", "swa"),
    lang("Georgian", "ka", "kat", "geo"),
    lang("Armenian", "hy", "hye", "arm"),
];

pub fn find_language(token: &str) -> Option<&'static Language> {
    if token.is_empty() || !token.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    LANGUAGES.iter().find(|l| match token.len() {
        2 => l.iso1.eq_ignore_ascii_case(token),
        3 => l.iso2t.eq_ignore_ascii_case(token) || l.iso2b.eq_ignore_ascii_case(token),
        _ => l.name.eq_ignore_ascii_case(token),
    })
}

pub fn is_known_iso639_1(code: &str) -> bool {
    code.len() == 2 && find_language(code).is_some()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleFile {
    pub path: PathBuf,
    pub size: u64,
    /// ISO 639-1 code, or "und" when unknown.
    pub language: String,
    pub language_name: String,
    pub unknown_language: bool,
}

impl SubtitleFile {
    pub fn new(path: PathBuf, size: u64) -> Self {
        let detected = detect_language(&file_stem(&path));
        Self {
            path,
            size,
            language: detected.map_or(UNDETERMINED, |l| l.iso1).to_string(),
            language_name: detected.map_or("Unknown", |l| l.name).to_string(),
            unknown_language: detected.is_none(),
        }
    }

    pub fn set_language(&mut self, language: &'static Language) {
        self.language = language.iso1.to_string();
        self.language_name = language.name.to_string();
        self.unknown_language = false;
    }

    /// Legacy `PreferedSubs`: with a non-empty preference list only subtitles in one of those
    /// languages are recognised. Unknown-language subtitles (`und`) match only when
    /// `und` itself is in the list.
    pub fn is_preferred(&self, preferred: &[String]) -> bool {
        preferred.is_empty()
            || preferred
                .iter()
                .any(|l| l.eq_ignore_ascii_case(&self.language))
    }

    /// Legacy `Renamed`: `<video stem>.<lang2>` (without extension). Unknown-language
    /// subtitles keep `.und` only when their own stem already ends in `und`; otherwise
    /// they take the bare video stem.
    pub fn target_stem(&self, video_stem: &str) -> String {
        if self.unknown_language {
            let own = file_stem(&self.path);
            let tagged = own
                .rsplit(SEPARATORS)
                .next()
                .is_some_and(|t| t.eq_ignore_ascii_case(UNDETERMINED));
            return if tagged {
                format!("{video_stem}.{UNDETERMINED}")
            } else {
                video_stem.to_string()
            };
        }
        format!("{video_stem}.{}", self.language)
    }

    /// True when the subtitle stem is the video stem, optionally followed by `.und`
    /// (or `_und`, `-und`, ` und`). Case-insensitive.
    pub fn matches_video_stem(&self, video_stem: &str) -> bool {
        let own = file_stem(&self.path);
        if own.eq_ignore_ascii_case(video_stem) {
            return true;
        }
        own.get(..video_stem.len())
            .is_some_and(|head| head.eq_ignore_ascii_case(video_stem))
            && own
                .get(video_stem.len()..)
                .and_then(|rest| rest.strip_prefix(SEPARATORS))
                .is_some_and(|tag| tag.eq_ignore_ascii_case(UNDETERMINED))
    }
}

/// Language from the last stem token (split on `.`, `_`, `-`, space). Falls back to the
/// second-to-last token to handle `Movie.en.forced`. A stem without separators is looked
/// up as a whole (`en`, `ger`, `English`).
pub fn detect_language(stem: &str) -> Option<&'static Language> {
    let mut tokens = stem.rsplit(SEPARATORS);
    let last = tokens.next()?;
    if last.len() == stem.len() {
        return find_language(stem);
    }
    find_language(last).or_else(|| tokens.next().and_then(find_language))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoRef<'a> {
    pub id: ItemId,
    pub path: &'a Path,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Attachment {
    pub attached: Vec<(ItemId, SubtitleFile)>,
    pub unattached: Vec<SubtitleFile>,
}

/// Attach subtitles to videos. A subtitle must live in the video's directory or a
/// subdirectory of it. Preference: the unique video whose stem is the longest prefix of
/// the subtitle stem; otherwise the only related video. Ambiguous → unattached.
pub fn attach_subtitles(videos: &[VideoRef<'_>], subtitles: Vec<SubtitleFile>) -> Attachment {
    let mut result = Attachment::default();
    for sub in subtitles {
        match pick_video(videos, &sub.path) {
            Some(id) => result.attached.push((id, sub)),
            None => result.unattached.push(sub),
        }
    }
    result
}

fn pick_video(videos: &[VideoRef<'_>], sub_path: &Path) -> Option<ItemId> {
    let sub_dir = sub_path.parent()?;
    let sub_stem = file_stem(sub_path).to_lowercase();
    let related: Vec<&VideoRef<'_>> = videos
        .iter()
        .filter(|v| v.path.parent().is_some_and(|d| path_is_within(sub_dir, d)))
        .collect();

    let mut best: Option<(usize, ItemId)> = None;
    let mut tie = false;
    for v in &related {
        let stem = file_stem(v.path).to_lowercase();
        if !stem.is_empty() && sub_stem.starts_with(&stem) {
            match best {
                Some((len, _)) if len == stem.len() => tie = true,
                Some((len, _)) if len > stem.len() => {}
                _ => {
                    best = Some((stem.len(), v.id));
                    tie = false;
                }
            }
        }
    }
    if let Some((_, id)) = best {
        return (!tie).then_some(id);
    }

    match related.as_slice() {
        [only] => Some(only.id),
        _ => {
            // Prefer a unique video in exactly the same directory over ones further up.
            let same: Vec<_> = related
                .iter()
                .filter(|v| v.path.parent().is_some_and(|d| paths_equal(d, sub_dir)))
                .collect();
            match same.as_slice() {
                [only] => Some(only.id),
                _ => None,
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubtitleSelection {
    /// Indices into the input slice that will be moved, with their target stem.
    pub kept: Vec<(usize, String)>,
    /// Indices removed by duplicate resolution.
    pub dropped: Vec<usize>,
    /// Target stems still colliding (only with `SubtitleDuplicateSelection::None`).
    pub collisions: Vec<String>,
}

/// Legacy `PlayableFile.Refresh`: group by target stem; Largest/Smallest keep one per
/// group (first wins on equal size), None keeps all and reports the collision.
pub fn select_subtitles(
    subtitles: &[SubtitleFile],
    video_stem: &str,
    selection: SubtitleDuplicateSelection,
) -> SubtitleSelection {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    for (i, sub) in subtitles.iter().enumerate() {
        let target = sub.target_stem(video_stem);
        let g = *index.entry(target.clone()).or_insert_with(|| {
            groups.push((target, Vec::new()));
            groups.len() - 1
        });
        groups[g].1.push(i);
    }

    let mut out = SubtitleSelection::default();
    for (target, members) in groups {
        if members.len() == 1 {
            out.kept.push((members[0], target));
            continue;
        }
        let winner = match selection {
            SubtitleDuplicateSelection::None => None,
            SubtitleDuplicateSelection::Largest => members.iter().copied().reduce(|a, b| {
                if subtitles[b].size > subtitles[a].size {
                    b
                } else {
                    a
                }
            }),
            SubtitleDuplicateSelection::Smallest => members.iter().copied().reduce(|a, b| {
                if subtitles[b].size < subtitles[a].size {
                    b
                } else {
                    a
                }
            }),
        };
        match winner {
            Some(w) => {
                out.kept.push((w, target));
                out.dropped.extend(members.into_iter().filter(|&m| m != w));
            }
            None => {
                out.kept
                    .extend(members.into_iter().map(|m| (m, target.clone())));
                out.collisions.push(target);
            }
        }
    }
    out.kept.sort_by_key(|(i, _)| *i);
    out.dropped.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub(name: &str, size: u64) -> SubtitleFile {
        SubtitleFile::new(PathBuf::from("v").join(name), size)
    }

    #[test]
    fn table_is_consistent() {
        assert!(LANGUAGES.len() >= 40);
        for l in LANGUAGES {
            assert_eq!(l.iso1.len(), 2);
            assert_eq!(l.iso2t.len(), 3);
            assert_eq!(l.iso2b.len(), 3);
        }
    }

    #[test]
    fn detects_codes_and_names() {
        let cases = [
            ("Movie.en", "en"),
            ("Movie.EN", "en"),
            ("Movie_eng", "en"),
            ("Movie-dut", "nl"),
            ("Movie nld", "nl"),
            ("Movie.ger", "de"),
            ("Movie.deu", "de"),
            ("Movie.French", "fr"),
            ("Movie.JAPANESE", "ja"),
            ("Show.S01E01.pt", "pt"),
            ("Movie.en.forced", "en"),
            ("Movie.chi", "zh"),
        ];
        for (stem, code) in cases {
            assert_eq!(detect_language(stem).map(|l| l.iso1), Some(code), "{stem}");
        }
    }

    #[test]
    fn unknown_language_is_und() {
        for name in [
            "Movie.srt",
            "Movie.xx.srt",
            "Movie.klingon.srt",
            ".srt",
            "a.12.srt",
        ] {
            let s = sub(name, 1);
            assert!(s.unknown_language, "{name}");
            assert_eq!(s.language, "und");
        }
        assert!(!sub("Movie.en.srt", 1).unknown_language);
        assert!(!sub("en.srt", 1).unknown_language);
        assert!(is_known_iso639_1("EN"));
        assert!(!is_known_iso639_1("eng"));
    }

    #[test]
    fn detects_bare_and_three_letter_and_full_names() {
        let cases = [
            ("ara", "ar"),
            ("Brazilian.por", "pt"),
            ("bul", "bg"),
            ("Canadian.fre", "fr"),
            ("cze", "cs"),
            ("dan", "da"),
            ("dut", "nl"),
            ("English", "en"),
            ("Estonia.est", "et"),
            ("European.fre", "fr"),
            ("European.por", "pt"),
            ("European.spa", "es"),
            ("fin", "fi"),
            ("ger", "de"),
            ("gre", "el"),
            ("hin", "hi"),
            ("hrv", "hr"),
            ("hun", "hu"),
            ("ice", "is"),
            ("ita", "it"),
            ("jpn", "ja"),
            ("Latin American.spa", "es"),
            ("lav", "lv"),
            ("lit", "lt"),
            ("nno", "nn"),
            ("pol", "pl"),
            ("rum", "ro"),
            ("SDH.eng", "en"),
            ("slo", "sk"),
            ("slv", "sl"),
            ("swe", "sv"),
            ("tha", "th"),
            ("tur", "tr"),
            ("ukr", "uk"),
            ("en", "en"),
        ];
        for (stem, code) in cases {
            assert_eq!(detect_language(stem).map(|l| l.iso1), Some(code), "{stem}");
        }
    }

    #[test]
    fn target_stem_keeps_und_only_when_tagged() {
        let video = "Movie";
        assert_eq!(sub("Movie.srt", 1).target_stem(video), "Movie");
        assert_eq!(sub("Movie.und.srt", 1).target_stem(video), "Movie.und");
        assert_eq!(sub("Movie.en.srt", 1).target_stem(video), "Movie.en");
    }

    #[test]
    fn matches_video_stem_allows_und_suffix() {
        let video = "Show.S01E01";
        assert!(sub("Show.S01E01.srt", 1).matches_video_stem(video));
        assert!(sub("show.s01e01.SRT", 1).matches_video_stem(video));
        assert!(sub("Show.S01E01.und.srt", 1).matches_video_stem(video));
        assert!(sub("Show.S01E01.UND.srt", 1).matches_video_stem(video));
        assert!(sub("Show.S01E01_und.srt", 1).matches_video_stem(video));
        assert!(sub("Show.S01E01-und.srt", 1).matches_video_stem(video));
        assert!(sub("Show.S01E01 und.srt", 1).matches_video_stem(video));
        assert!(!sub("Show.S01E01.und.en.srt", 1).matches_video_stem(video));
        assert!(!sub("Show.S01E01x.srt", 1).matches_video_stem(video));
        assert!(!sub("Show.S01E01und.srt", 1).matches_video_stem(video));
        assert!(!sub("Show.S01E02.und.srt", 1).matches_video_stem(video));
        assert!(!sub("random.srt", 1).matches_video_stem(video));
    }

    #[test]
    fn preferred_list_matches_undetermined_only_when_listed() {
        let list = |codes: &[&str]| codes.iter().map(|c| c.to_string()).collect::<Vec<_>>();
        let unknown = sub("Movie.srt", 1);
        let english = sub("Movie.en.srt", 1);

        assert!(unknown.is_preferred(&[]));
        assert!(english.is_preferred(&[]));

        assert!(unknown.is_preferred(&list(&["und"])));
        assert!(!english.is_preferred(&list(&["und"])));

        assert!(unknown.is_preferred(&list(&["en", "und"])));
        assert!(english.is_preferred(&list(&["en", "und"])));

        assert!(!unknown.is_preferred(&list(&["en"])));
        assert!(english.is_preferred(&list(&["en"])));
        assert!(!english.is_preferred(&list(&["nl"])));
    }

    #[test]
    fn attach_by_prefix_then_directory() {
        let a = PathBuf::from("d").join("Show.S01E01.mkv");
        let b = PathBuf::from("d").join("Show.S01E02.mkv");
        let c = PathBuf::from("other").join("Movie.mkv");
        let videos = [
            VideoRef { id: 1, path: &a },
            VideoRef { id: 2, path: &b },
            VideoRef { id: 3, path: &c },
        ];
        let subs = vec![
            SubtitleFile::new(PathBuf::from("d").join("Show.S01E02.en.srt"), 1),
            SubtitleFile::new(
                PathBuf::from("d").join("Subs").join("Show.S01E01.nl.srt"),
                1,
            ),
            SubtitleFile::new(PathBuf::from("other").join("Subs").join("English.srt"), 1),
            SubtitleFile::new(PathBuf::from("d").join("random.en.srt"), 1),
            SubtitleFile::new(PathBuf::from("elsewhere").join("Movie.en.srt"), 1),
        ];
        let r = attach_subtitles(&videos, subs);
        let ids: Vec<_> = r
            .attached
            .iter()
            .map(|(id, s)| (*id, file_stem(&s.path)))
            .collect();
        assert_eq!(
            ids,
            [
                (2, "Show.S01E02.en".to_string()),
                (1, "Show.S01E01.nl".to_string()),
                (3, "English".to_string())
            ]
        );
        assert_eq!(r.unattached.len(), 2);
    }

    #[test]
    fn longest_prefix_wins() {
        let a = PathBuf::from("d").join("Movie.mkv");
        let b = PathBuf::from("d").join("Movie 2.mkv");
        let videos = [VideoRef { id: 1, path: &a }, VideoRef { id: 2, path: &b }];
        let r = attach_subtitles(
            &videos,
            vec![SubtitleFile::new(
                PathBuf::from("d").join("Movie 2.en.srt"),
                1,
            )],
        );
        assert_eq!(r.attached[0].0, 2);
    }

    #[test]
    fn duplicate_selection() {
        let subs = vec![
            sub("a.en.srt", 10),
            sub("b.eng.srt", 30),
            sub("c.nl.srt", 5),
            sub("d.English.srt", 20),
        ];
        let largest = select_subtitles(&subs, "Video", SubtitleDuplicateSelection::Largest);
        assert_eq!(
            largest.kept,
            [(1, "Video.en".to_string()), (2, "Video.nl".to_string())]
        );
        assert_eq!(largest.dropped, [0, 3]);
        assert!(largest.collisions.is_empty());

        let smallest = select_subtitles(&subs, "Video", SubtitleDuplicateSelection::Smallest);
        assert_eq!(smallest.kept[0], (0, "Video.en".to_string()));
        assert_eq!(smallest.dropped, [1, 3]);

        let none = select_subtitles(&subs, "Video", SubtitleDuplicateSelection::None);
        assert_eq!(none.kept.len(), 4);
        assert!(none.dropped.is_empty());
        assert_eq!(none.collisions, ["Video.en"]);
    }
}
