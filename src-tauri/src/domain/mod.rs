pub mod classify;
pub mod media;
pub mod naming;
pub mod plan;
pub mod subtitle;

use std::path::Path;

/// Comparison key for paths: case-insensitive with normalized separators on Windows,
/// exact elsewhere.
pub fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else {
        s.into_owned()
    }
}

pub fn paths_equal(a: &Path, b: &Path) -> bool {
    path_key(a) == path_key(b)
}

/// True if `path` equals `ancestor` or lies beneath it (component-wise, platform case rules).
pub fn path_is_within(path: &Path, ancestor: &Path) -> bool {
    let mut p = path.components();
    for a in ancestor.components() {
        match p.next() {
            Some(c) if component_eq(c.as_os_str(), a.as_os_str()) => {}
            _ => return false,
        }
    }
    true
}

fn component_eq(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> bool {
    if cfg!(windows) {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

pub(crate) fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Extension including the leading dot, original case, or empty.
pub(crate) fn dotted_extension(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn within() {
        let base = PathBuf::from("media").join("show");
        assert!(path_is_within(&base.join("Subs"), &base));
        assert!(path_is_within(&base, &base));
        assert!(!path_is_within(
            &PathBuf::from("media").join("showx"),
            &base
        ));
        assert!(!path_is_within(&PathBuf::from("media"), &base));
    }

    #[test]
    fn case_rules() {
        let a = PathBuf::from("Media").join("A.mkv");
        let b = PathBuf::from("media").join("a.mkv");
        assert_eq!(paths_equal(&a, &b), cfg!(windows));
        assert!(paths_equal(&a, &a));
    }

    #[test]
    fn stem_and_ext() {
        let p = PathBuf::from("dir").join("Show.S01E01.MKV");
        assert_eq!(file_stem(&p), "Show.S01E01");
        assert_eq!(dotted_extension(&p), ".MKV");
        assert_eq!(dotted_extension(&PathBuf::from("noext")), "");
    }
}
