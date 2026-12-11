//! Expands dropped paths into video and subtitle files.

use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::domain::classify::{file_type, FileType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathError {
    pub path: PathBuf,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct ScanResult {
    pub videos: Vec<PathBuf>,
    /// Path and size.
    pub subtitles: Vec<(PathBuf, u64)>,
    pub unsupported: usize,
    pub errors: Vec<PathError>,
}

/// Canonical absolute path without the Windows verbatim prefix.
pub fn canonical(path: &Path) -> std::io::Result<PathBuf> {
    let c = std::fs::canonicalize(path)?;
    Ok(strip_verbatim(c))
}

fn strip_verbatim(p: PathBuf) -> PathBuf {
    if cfg!(windows) {
        let s = p.to_string_lossy();
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    p
}

/// Scans files and folders (recursively). Symlinked directories are not followed.
pub fn scan_paths(paths: &[PathBuf]) -> ScanResult {
    let mut result = ScanResult::default();
    for raw in paths {
        let path = match canonical(raw) {
            Ok(p) => p,
            Err(e) => {
                result.errors.push(PathError {
                    path: raw.clone(),
                    message: e.to_string(),
                });
                continue;
            }
        };
        if path.is_dir() {
            walk(&path, &mut result);
        } else {
            add_file(&path, &mut result);
        }
    }
    result
}

fn walk(root: &Path, result: &mut ScanResult) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let entries = match std::fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) => {
                result.errors.push(PathError {
                    path: dir.clone(),
                    message: e.to_string(),
                });
                continue;
            }
        };
        let mut children: Vec<PathBuf> = Vec::new();
        for entry in entries {
            match entry {
                Ok(e) => children.push(e.path()),
                Err(e) => result.errors.push(PathError {
                    path: dir.clone(),
                    message: e.to_string(),
                }),
            }
        }
        children.sort();
        let mut subdirs = Vec::new();
        for child in children {
            match std::fs::symlink_metadata(&child) {
                Ok(m) if m.is_dir() => subdirs.push(child),
                Ok(m) if m.file_type().is_symlink() => {
                    if child.is_file() {
                        add_file(&child, result);
                    }
                }
                Ok(_) => add_file(&child, result),
                Err(e) => result.errors.push(PathError {
                    path: child,
                    message: e.to_string(),
                }),
            }
        }
        // Reversed so the stack pops subfolders in sorted order.
        stack.extend(subdirs.into_iter().rev());
    }
}

fn add_file(path: &Path, result: &mut ScanResult) {
    match file_type(path) {
        FileType::Video => result.videos.push(path.to_path_buf()),
        FileType::Subtitle => match std::fs::metadata(path) {
            Ok(m) => result.subtitles.push((path.to_path_buf(), m.len())),
            Err(e) => result.errors.push(PathError {
                path: path.to_path_buf(),
                message: e.to_string(),
            }),
        },
        FileType::Other => result.unsupported += 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walk_visits_files_then_subfolders_in_sorted_order() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for sub in ["S3", "S1", "S2", "S1/Extra"] {
            std::fs::create_dir_all(root.join(sub)).unwrap();
        }
        for f in [
            "b.mkv",
            "a.mkv",
            "S1/x.mkv",
            "S1/Extra/e.mkv",
            "S2/y.mkv",
            "S3/z.mkv",
        ] {
            std::fs::write(root.join(f), b"").unwrap();
        }
        let mut result = ScanResult::default();
        walk(root, &mut result);
        let names: Vec<String> = result
            .videos
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            ["a.mkv", "b.mkv", "x.mkv", "e.mkv", "y.mkv", "z.mkv"]
        );
    }
}
