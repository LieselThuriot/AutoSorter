use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::subtitle::{is_known_iso639_1, UNDETERMINED};

pub const MIN_THREADS: u8 = 1;
pub const MAX_THREADS: u8 = 16;

/// Matches legacy `AutoSorter.Common.SubtitleDuplicateSelection` (DoNothing = 0, Largest = 1, Smallest = 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SubtitleDuplicateSelection {
    #[default]
    None = 0,
    Largest = 1,
    Smallest = 2,
}

/// AniDB MyList storage state; discriminants match legacy `AnimeState` and the AniDB `state` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnimeState {
    Unknown = 0,
    #[default]
    Internal = 1,
    External = 2,
    Deleted = 3,
    Remote = 4,
}

impl AnimeState {
    pub fn code(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub tv_path: Option<PathBuf>,
    pub movies_path: Option<PathBuf>,
    pub anime_path: Option<PathBuf>,
    pub anime_movies_path: Option<PathBuf>,
    pub copy_files: bool,
    pub search_similar_folders: bool,
    pub threads: u8,
    pub preferred_subtitle_languages: Vec<String>,
    pub subtitle_duplicate_selection: SubtitleDuplicateSelection,
    pub anidb_enabled: bool,
    /// Legacy `AddToMyList`: add anime to MyList after moving.
    pub anidb_auto_add_to_mylist: bool,
    /// Legacy `AutoAddToMyList`: add anime to MyList right after lookup, without moving.
    pub anidb_auto_add_after_lookup: bool,
    pub anidb_set_as_watched: bool,
    pub anidb_mylist_state: AnimeState,
    pub anidb_client_name: String,
    pub anidb_client_version: u32,
    pub anidb_server: String,
    pub anidb_port: u16,
    pub anidb_local_port: u16,
    pub anidb_username: Option<String>,
    pub mal_enabled: bool,
    pub offline_db_auto_update: bool,
    pub theme: Theme,
}

/// Legacy `TypedConfig.Threads` default.
pub fn default_threads() -> u8 {
    1
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            tv_path: None,
            movies_path: None,
            anime_path: None,
            anime_movies_path: None,
            copy_files: false,
            search_similar_folders: false,
            threads: default_threads(),
            preferred_subtitle_languages: Vec::new(),
            subtitle_duplicate_selection: SubtitleDuplicateSelection::None,
            anidb_enabled: false,
            anidb_auto_add_to_mylist: true,
            anidb_auto_add_after_lookup: false,
            anidb_set_as_watched: true,
            anidb_mylist_state: AnimeState::Internal,
            anidb_client_name: "anidbmini".to_string(),
            anidb_client_version: 1,
            anidb_server: "api.anidb.net".to_string(),
            anidb_port: 9000,
            anidb_local_port: 9001,
            anidb_username: None,
            mal_enabled: true,
            offline_db_auto_update: true,
            theme: Theme::System,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FieldError {
    pub field: &'static str,
    pub message: String,
}

impl FieldError {
    fn new(field: &'static str, message: impl Into<String>) -> Self {
        Self {
            field,
            message: message.into(),
        }
    }
}

impl Settings {
    /// Field names in the returned errors use the serialized (camelCase) names.
    pub fn validate(&self) -> Vec<FieldError> {
        let mut errors = Vec::new();

        for (field, path) in [
            ("tvPath", &self.tv_path),
            ("moviesPath", &self.movies_path),
            ("animePath", &self.anime_path),
            ("animeMoviesPath", &self.anime_movies_path),
        ] {
            if let Some(path) = path {
                if path.as_os_str().is_empty() {
                    errors.push(FieldError::new(field, "Path must not be empty"));
                } else if !path.is_absolute() {
                    errors.push(FieldError::new(field, "Path must be absolute"));
                }
            }
        }

        if !(MIN_THREADS..=MAX_THREADS).contains(&self.threads) {
            errors.push(FieldError::new(
                "threads",
                format!("Must be between {MIN_THREADS} and {MAX_THREADS}"),
            ));
        }

        for lang in &self.preferred_subtitle_languages {
            if !lang.eq_ignore_ascii_case(UNDETERMINED) && !is_known_iso639_1(lang) {
                errors.push(FieldError::new(
                    "preferredSubtitleLanguages",
                    format!("Unknown ISO 639-1 language code '{lang}'"),
                ));
            }
        }

        if self.anidb_client_name.trim().is_empty() {
            errors.push(FieldError::new("anidbClientName", "Must not be empty"));
        }
        if self.anidb_server.trim().is_empty() {
            errors.push(FieldError::new("anidbServer", "Must not be empty"));
        }
        if self.anidb_port == 0 {
            errors.push(FieldError::new("anidbPort", "Must be between 1 and 65535"));
        }
        if self.anidb_local_port == 0 {
            errors.push(FieldError::new(
                "anidbLocalPort",
                "Must be between 1 and 65535",
            ));
        }
        if self.anidb_enabled
            && self
                .anidb_username
                .as_deref()
                .is_none_or(|u| u.trim().is_empty())
        {
            errors.push(FieldError::new(
                "anidbUsername",
                "Required when AniDB is enabled",
            ));
        }

        errors
    }
}

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error("no configuration directory available on this platform")]
    NoConfigDir,
    #[error("failed to access settings file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("settings file {path} is not valid JSON: {source}")]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("failed to serialize settings: {0}")]
    Serialize(#[source] serde_json::Error),
}

#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn default_path() -> Result<PathBuf, SettingsError> {
        ProjectDirs::from("net", "autosorter", "AutoSorter")
            .map(|dirs| dirs.config_dir().join("settings.json"))
            .ok_or(SettingsError::NoConfigDir)
    }

    pub fn with_default_path() -> Result<Self, SettingsError> {
        Self::default_path().map(Self::new)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Returns defaults when the file does not exist yet.
    pub fn load(&self) -> Result<Settings, SettingsError> {
        let data = match fs::read(&self.path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(source) => {
                return Err(SettingsError::Io {
                    path: self.path.clone(),
                    source,
                })
            }
        };
        serde_json::from_slice(&data).map_err(|source| SettingsError::Parse {
            path: self.path.clone(),
            source,
        })
    }

    /// Writes to a sibling temp file, flushes it, then renames it over the target.
    pub fn save(&self, settings: &Settings) -> Result<(), SettingsError> {
        let json = serde_json::to_vec_pretty(settings).map_err(SettingsError::Serialize)?;
        let io_err = |path: &Path| {
            let path = path.to_path_buf();
            move |source| SettingsError::Io { path, source }
        };

        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent).map_err(io_err(parent))?;
        }

        let mut tmp_name = self.path.as_os_str().to_owned();
        tmp_name.push(".tmp");
        let tmp = PathBuf::from(tmp_name);

        let write = || -> std::io::Result<()> {
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&json)?;
            file.sync_all()
        };
        if let Err(source) = write() {
            let _ = fs::remove_file(&tmp);
            return Err(SettingsError::Io { path: tmp, source });
        }
        fs::rename(&tmp, &self.path).map_err(|source| {
            let _ = fs::remove_file(&tmp);
            SettingsError::Io {
                path: self.path.clone(),
                source,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn abs(p: &str) -> PathBuf {
        if cfg!(windows) {
            PathBuf::from(format!("C:\\{p}"))
        } else {
            PathBuf::from(format!("/{p}"))
        }
    }

    #[test]
    fn defaults_match_brief() {
        let s = Settings::default();
        assert_eq!(s.anidb_client_name, "anidbmini");
        assert_eq!(s.anidb_client_version, 1);
        assert_eq!(s.anidb_server, "api.anidb.net");
        assert_eq!(s.anidb_port, 9000);
        assert_eq!(s.anidb_local_port, 9001);
        assert!(s.offline_db_auto_update);
        // Legacy TypedConfig defaults.
        assert_eq!(s.threads, 1);
        assert!(!s.copy_files);
        assert!(!s.search_similar_folders);
        assert!(s.anidb_auto_add_to_mylist);
        assert!(!s.anidb_auto_add_after_lookup);
        assert!(s.anidb_set_as_watched);
        assert_eq!(s.anidb_mylist_state, AnimeState::Internal);
        assert!(s.mal_enabled);
        assert_eq!(s.theme, Theme::System);
        assert!(s.validate().is_empty());
    }

    #[test]
    fn legacy_enum_values() {
        assert_eq!(SubtitleDuplicateSelection::None as u8, 0);
        assert_eq!(SubtitleDuplicateSelection::Largest as u8, 1);
        assert_eq!(SubtitleDuplicateSelection::Smallest as u8, 2);
        assert_eq!(AnimeState::Unknown.code(), 0);
        assert_eq!(AnimeState::Internal.code(), 1);
        assert_eq!(AnimeState::External.code(), 2);
        assert_eq!(AnimeState::Deleted.code(), 3);
        assert_eq!(AnimeState::Remote.code(), 4);
    }

    #[test]
    fn missing_and_unknown_fields_are_tolerated() {
        let s: Settings =
            serde_json::from_str(r#"{"copyFiles":true,"somethingNew":42,"theme":"dark"}"#)
                .expect("parse");
        assert!(s.copy_files);
        assert_eq!(s.theme, Theme::Dark);
        assert_eq!(s.anidb_port, 9000);
    }

    #[test]
    fn validation_accepts_undetermined_language() {
        let s = Settings {
            preferred_subtitle_languages: vec!["en".into(), "und".into(), "UND".into()],
            ..Settings::default()
        };
        assert!(s.validate().is_empty());
    }

    #[test]
    fn validation_reports_field_errors() {
        let s = Settings {
            threads: 0,
            tv_path: Some(PathBuf::from("relative/tv")),
            preferred_subtitle_languages: vec!["en".into(), "xx".into()],
            anidb_enabled: true,
            anidb_port: 0,
            anidb_client_name: " ".into(),
            ..Settings::default()
        };
        let fields: Vec<_> = s.validate().into_iter().map(|e| e.field).collect();
        assert_eq!(
            fields,
            [
                "tvPath",
                "threads",
                "preferredSubtitleLanguages",
                "anidbClientName",
                "anidbPort",
                "anidbUsername"
            ]
        );

        let s = Settings {
            threads: 17,
            ..Settings::default()
        };
        assert_eq!(s.validate()[0].field, "threads");
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = SettingsStore::new(dir.path().join("nested").join("settings.json"));
        assert_eq!(store.load().expect("load"), Settings::default());

        let s = Settings {
            tv_path: Some(abs("tv")),
            preferred_subtitle_languages: vec!["en".into(), "nl".into()],
            subtitle_duplicate_selection: SubtitleDuplicateSelection::Largest,
            anidb_username: Some("user".into()),
            ..Settings::default()
        };
        store.save(&s).expect("save");
        store.save(&s).expect("overwrite");
        assert_eq!(store.load().expect("load"), s);
        let entries: Vec<_> = fs::read_dir(store.path().parent().expect("parent"))
            .expect("read_dir")
            .collect();
        assert_eq!(entries.len(), 1, "temp file must not be left behind");
    }

    #[test]
    fn corrupt_file_is_parse_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("settings.json");
        fs::write(&path, "{not json").expect("write");
        assert!(matches!(
            SettingsStore::new(path).load(),
            Err(SettingsError::Parse { .. })
        ));
    }
}
