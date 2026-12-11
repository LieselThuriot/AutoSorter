//! Applies planned moves: no-replace link+unlink move, cross-device copy fallback, copy mode, subtitles.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use serde::Serialize;
use thiserror::Error;

use super::error::CommandError;
use super::events::{self, ApplyProgress, ItemProgress, Phase};
use super::services::FileOps;
use super::state::{AppState, ProcessingStatus};
use crate::domain::media::{ItemId, MediaItem};
use crate::domain::plan::{plan, PlanIssue, PlannedMove};

const COPY_BUFFER: usize = 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MoveError {
    #[error("target already exists: {0}")]
    TargetExists(PathBuf),
    #[error("{op} failed for {path}: {message}")]
    Io {
        op: &'static str,
        path: PathBuf,
        message: String,
    },
    #[error("copy verification failed for {path}: expected {expected} bytes, found {actual}")]
    VerifyFailed {
        path: PathBuf,
        expected: u64,
        actual: u64,
    },
    #[error("could not delete the source {path} after copying (the copy was removed): {message}")]
    DeleteSource { path: PathBuf, message: String },
}

fn io_err(op: &'static str, path: &Path) -> impl FnOnce(io::Error) -> MoveError {
    let path = path.to_path_buf();
    move |e| MoveError::Io {
        op,
        path,
        message: e.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transfer {
    Renamed,
    /// Cross-device move: copied, verified, source deleted.
    CopiedAndDeleted,
    Copied,
    /// Destination is the source file itself; nothing was done.
    Unchanged,
}

/// EXDEV on Unix, ERROR_NOT_SAME_DEVICE on Windows.
pub fn is_cross_device(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::CrossesDevices {
        return true;
    }
    match e.raw_os_error() {
        Some(code) if cfg!(windows) => code == 17,
        Some(code) => code == 18,
        None => false,
    }
}

/// Moves (or copies) one file without ever overwriting. `progress(done, total)` is
/// called during copies.
pub fn transfer_file(
    ops: &dyn FileOps,
    src: &Path,
    dst: &Path,
    copy: bool,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Transfer, MoveError> {
    let meta = std::fs::metadata(src).map_err(io_err("read metadata", src))?;
    if !meta.is_file() {
        return Err(io_err("move", src)(io::Error::other("not a regular file")));
    }
    if dst.try_exists().map_err(io_err("check", dst))? {
        if is_same_file(src, dst) {
            // Destination resolves to the source itself (e.g. differs only in letter case on a
            // case-insensitive filesystem). Case-only renames are deliberately not attempted:
            // treated as a no-op, like legacy's OrdinalIgnoreCase comparison.
            return Ok(Transfer::Unchanged);
        }
        return Err(MoveError::TargetExists(dst.to_path_buf()));
    }
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent).map_err(io_err("create directory", parent))?;
    }
    if copy {
        copy_new(src, dst, progress)?;
        return Ok(Transfer::Copied);
    }
    match move_no_replace(ops, src, dst) {
        Ok(()) => Ok(Transfer::Renamed),
        Err(MoveFailure::LinkUnavailable) => {
            copy_new(src, dst, progress)?;
            if let Err(e) = std::fs::remove_file(src) {
                // Never leave a duplicate behind: undo the copy and fail the item.
                if let Err(undo) = std::fs::remove_file(dst) {
                    tracing::warn!(path = %dst.display(), error = %undo, "could not remove copy after failed move");
                }
                return Err(MoveError::DeleteSource {
                    path: src.to_path_buf(),
                    message: e.to_string(),
                });
            }
            Ok(Transfer::CopiedAndDeleted)
        }
        Err(MoveFailure::Error(e)) => Err(e),
    }
}

/// True when both paths resolve to the same existing file.
fn is_same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

enum MoveFailure {
    /// Hard links are unsupported here (other volume, FAT/exFAT, some shares): copy instead.
    LinkUnavailable,
    Error(MoveError),
}

/// Hard links cannot be created for this pair: cross-device or unsupported filesystem.
/// Permission errors are real failures and are not treated as "unsupported".
fn is_link_unavailable(e: &io::Error) -> bool {
    if is_cross_device(e) || e.kind() == io::ErrorKind::Unsupported {
        return true;
    }
    // Windows: ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED; Unix: ENOTSUP/EOPNOTSUPP (95), EMLINK (31).
    matches!(
        e.raw_os_error(),
        Some(code) if (cfg!(windows) && (code == 1 || code == 50))
            || (!cfg!(windows) && matches!(code, 31 | 95))
    )
}

/// Atomic no-overwrite move of a single file: link `dst` (fails if it exists), then
/// unlink `src`. If `src` cannot be removed the new link is removed again.
fn move_no_replace(ops: &dyn FileOps, src: &Path, dst: &Path) -> Result<(), MoveFailure> {
    match ops.hard_link(src, dst) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return Err(MoveFailure::Error(MoveError::TargetExists(
                dst.to_path_buf(),
            )))
        }
        Err(e) if is_link_unavailable(&e) => return Err(MoveFailure::LinkUnavailable),
        Err(e) => return Err(MoveFailure::Error(io_err("move", src)(e))),
    }
    if let Err(e) = std::fs::remove_file(src) {
        if let Err(undo) = std::fs::remove_file(dst) {
            tracing::warn!(path = %dst.display(), error = %undo, "could not remove link after failed move");
        }
        return Err(MoveFailure::Error(io_err("move", src)(e)));
    }
    Ok(())
}

/// Chunked copy into a new file (fails if it exists); verifies size; removes partial output.
pub fn copy_new(
    src: &Path,
    dst: &Path,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<u64, MoveError> {
    let mut input = File::open(src).map_err(io_err("open", src))?;
    let total = input
        .metadata()
        .map_err(io_err("read metadata", src))?
        .len();
    let mut output = match OpenOptions::new().write(true).create_new(true).open(dst) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            return Err(MoveError::TargetExists(dst.to_path_buf()))
        }
        Err(e) => return Err(io_err("create", dst)(e)),
    };
    let result = (|| {
        let mut buf = vec![0u8; COPY_BUFFER];
        let mut done = 0u64;
        let mut last = Instant::now();
        progress(0, total);
        loop {
            let n = match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(io_err("read", src)(e)),
            };
            output.write_all(&buf[..n]).map_err(io_err("write", dst))?;
            done += n as u64;
            if last.elapsed() >= PROGRESS_INTERVAL {
                progress(done, total);
                last = Instant::now();
            }
        }
        output.flush().map_err(io_err("write", dst))?;
        output.sync_all().map_err(io_err("sync", dst))?;
        let actual = std::fs::metadata(dst).map_err(io_err("verify", dst))?.len();
        if actual != total {
            return Err(MoveError::VerifyFailed {
                path: dst.to_path_buf(),
                expected: total,
                actual,
            });
        }
        progress(total, total);
        Ok(total)
    })();
    if result.is_err() {
        drop(output);
        if let Err(e) = std::fs::remove_file(dst) {
            tracing::warn!(path = %dst.display(), error = %e, "could not remove partial copy");
        }
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemOutcome {
    pub id: ItemId,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyResult {
    pub moved: usize,
    pub copied: usize,
    pub skipped: Vec<ItemOutcome>,
    pub failed: Vec<ItemOutcome>,
    /// Applied items with a problem (e.g. a subtitle could not be moved).
    pub warnings: Vec<ItemOutcome>,
}

pub fn describe_issue(issue: &PlanIssue) -> String {
    match issue {
        PlanIssue::MissingLibraryPath { kind } => format!("no library folder set for {kind:?}"),
        PlanIssue::NeedsAniDbData => "needs AniDB data".into(),
        PlanIssue::SubtitleCollision { target } => format!("subtitle name collision: {target}"),
        PlanIssue::TargetExists { path } => format!("target exists: {}", path.display()),
        PlanIssue::DuplicateTarget { path, other } => {
            format!("same target as item {other}: {}", path.display())
        }
        PlanIssue::SameAsSource => "already at its destination".into(),
    }
}

struct Job {
    id: ItemId,
    label: String,
    is_anime: bool,
    planned: PlannedMove,
}

enum JobResult {
    Applied {
        transfer: Transfer,
        destination: PathBuf,
        moved_subs: Vec<(PathBuf, PathBuf)>,
        sub_errors: Vec<String>,
    },
    Failed(String),
    Cancelled,
}

struct ApplyGuard<'a>(&'a AppState);

impl Drop for ApplyGuard<'_> {
    fn drop(&mut self) {
        self.0.applying.store(false, Ordering::SeqCst);
    }
}

impl AppState {
    /// Plans and applies the given (or all) items. Blocking issues are skipped, never fatal.
    pub async fn apply(&self, ids: Option<Vec<ItemId>>) -> Result<ApplyResult, CommandError> {
        if self.applying.swap(true, Ordering::SeqCst) {
            return Err(CommandError::new("busy", "an apply is already running"));
        }
        let _guard = ApplyGuard(self);
        self.apply_cancel.store(false, Ordering::SeqCst);
        let this = self
            .arc()
            .ok_or_else(|| CommandError::internal("application is shutting down"))?;
        let settings = self.settings();
        let mut result = ApplyResult::default();

        // Select candidates under the lock; plan outside it.
        let (items, candidates): (Vec<MediaItem>, Vec<ItemId>) = {
            let session = self.session();
            let wanted: Vec<ItemId> = match &ids {
                Some(ids) => ids.clone(),
                None => session.items.keys().copied().collect(),
            };
            let mut candidates = Vec::new();
            for id in wanted {
                let Some(e) = session.items.get(&id) else {
                    result.skipped.push(ItemOutcome {
                        id,
                        reason: "item does not exist".into(),
                    });
                    continue;
                };
                let reason = match &e.status {
                    ProcessingStatus::Ready | ProcessingStatus::Failed { .. } => None,
                    ProcessingStatus::Done => {
                        if ids.is_none() {
                            continue;
                        }
                        Some("already done".to_string())
                    }
                    ProcessingStatus::NeedsAniDbData { message, .. } => {
                        Some(format!("needs AniDB data ({message})"))
                    }
                    ProcessingStatus::NeedsAttention { issue } => {
                        Some(format!("needs attention: {issue}"))
                    }
                    s if s.is_busy() => Some("still processing".to_string()),
                    _ => Some("not ready".to_string()),
                };
                match reason {
                    Some(reason) => result.skipped.push(ItemOutcome { id, reason }),
                    None => candidates.push(id),
                }
            }
            let items = session
                .items
                .values()
                .filter(|e| e.status != ProcessingStatus::Done)
                .map(|e| e.item.clone())
                .collect();
            (items, candidates)
        };

        let probe = self.fs_probe.clone();
        let plan_settings = settings.clone();
        let planned =
            tokio::task::spawn_blocking(move || plan(&items, &plan_settings, &*probe)).await?;

        let mut jobs = Vec::new();
        {
            let mut session = self.session();
            for id in candidates {
                let Some(p) = planned.iter().find(|p| p.item_id == id) else {
                    continue;
                };
                let blocking: Vec<String> = p
                    .issues
                    .iter()
                    .filter(|i| i.is_blocking())
                    .map(describe_issue)
                    .collect();
                if !blocking.is_empty() {
                    result.skipped.push(ItemOutcome {
                        id,
                        reason: blocking.join("; "),
                    });
                    continue;
                }
                if p.destination.is_none() || p.issues.contains(&PlanIssue::SameAsSource) {
                    result.skipped.push(ItemOutcome {
                        id,
                        reason: describe_issue(&PlanIssue::SameAsSource),
                    });
                    continue;
                }
                let Some(entry) = session.items.get_mut(&id) else {
                    continue;
                };
                entry.status = ProcessingStatus::Moving;
                jobs.push(Job {
                    id,
                    label: entry.item.display_name.clone(),
                    is_anime: entry.item.kind.is_anime(),
                    planned: p.clone(),
                });
            }
        }
        self.tree_changed();

        let copy = settings.copy_files;
        let runner = this.clone();
        let outcomes = tokio::task::spawn_blocking(move || runner.run_jobs(jobs, copy)).await?;

        let mut post = Vec::new();
        {
            let mut session = self.session();
            for (job_id, is_anime, outcome) in outcomes {
                let Some(entry) = session.items.get_mut(&job_id) else {
                    continue;
                };
                match outcome {
                    JobResult::Applied {
                        transfer,
                        destination,
                        moved_subs,
                        sub_errors,
                    } => {
                        if transfer == Transfer::Unchanged {
                            entry.status = ProcessingStatus::Ready;
                            result.skipped.push(ItemOutcome {
                                id: job_id,
                                reason: describe_issue(&PlanIssue::SameAsSource),
                            });
                            continue;
                        }
                        if transfer == Transfer::Copied {
                            result.copied += 1;
                            entry.applied_destination = Some(destination);
                            entry.applied_subtitles = moved_subs;
                        } else {
                            result.moved += 1;
                            entry.applied_destination = None;
                            entry.applied_subtitles.clear();
                            entry.item.path = destination;
                            for (from, to) in moved_subs {
                                if let Some(s) =
                                    entry.item.subtitles.iter_mut().find(|s| s.path == from)
                                {
                                    s.path = to;
                                }
                            }
                        }
                        if sub_errors.is_empty() {
                            entry.status = ProcessingStatus::Done;
                        } else {
                            let issue = sub_errors.join("; ");
                            entry.errors.extend(sub_errors);
                            entry.status = ProcessingStatus::NeedsAttention {
                                issue: issue.clone(),
                            };
                            result.warnings.push(ItemOutcome {
                                id: job_id,
                                reason: issue,
                            });
                        }
                        if is_anime {
                            post.push(job_id);
                        }
                    }
                    JobResult::Failed(error) => {
                        tracing::warn!(id = job_id, %error, "apply failed");
                        entry.status = ProcessingStatus::Failed {
                            error: error.clone(),
                        };
                        result.failed.push(ItemOutcome {
                            id: job_id,
                            reason: error,
                        });
                    }
                    JobResult::Cancelled => {
                        entry.status = ProcessingStatus::Ready;
                        result.skipped.push(ItemOutcome {
                            id: job_id,
                            reason: "cancelled".into(),
                        });
                    }
                }
            }
        }
        self.tree_changed();

        let auto_mylist = settings.anidb_enabled && settings.anidb_auto_add_to_mylist;
        let mal = settings.mal_enabled;
        if !post.is_empty() && (auto_mylist || mal) {
            let watched = settings.anidb_set_as_watched;
            let guard = this.background_guard();
            super::state::spawn(async move {
                let _guard = guard;
                for id in post {
                    // Parts already handled after lookup are skipped.
                    let Some((added, mal_done)) = this
                        .session()
                        .items
                        .get(&id)
                        .map(|e| (e.added_to_mylist, e.mal_updated))
                    else {
                        continue;
                    };
                    if auto_mylist
                        && !added
                        && this.mylist_add_item(id, watched, watched).await.is_ok()
                    {
                        if let Some(e) = this.session().items.get_mut(&id) {
                            e.added_to_mylist = true;
                        }
                    }
                    if mal && !mal_done {
                        let _ = this.mal_update_item(id).await;
                    }
                }
            });
        }
        Ok(result)
    }

    fn run_jobs(&self, jobs: Vec<Job>, copy: bool) -> Vec<(ItemId, bool, JobResult)> {
        let total = jobs.len();
        let mut out = Vec::with_capacity(total);
        for (done, job) in jobs.into_iter().enumerate() {
            events::emit(
                &*self.events,
                events::APPLY_PROGRESS,
                &ApplyProgress {
                    done,
                    total,
                    current: Some(job.label.clone()),
                },
            );
            if self.apply_cancel.load(Ordering::Relaxed) || self.is_shutting_down() {
                out.push((job.id, job.is_anime, JobResult::Cancelled));
                continue;
            }
            let id = job.id;
            let mut progress = |d: u64, t: u64| {
                let progress = if t == 0 {
                    1.0
                } else {
                    (d as f64 / t as f64) as f32
                };
                events::emit(
                    &*self.events,
                    events::ITEM_PROGRESS,
                    &ItemProgress {
                        id,
                        phase: Phase::Copying,
                        progress,
                    },
                );
            };
            out.push((
                job.id,
                job.is_anime,
                execute_job(&*self.file_ops, &job.planned, copy, &mut progress),
            ));
        }
        events::emit(
            &*self.events,
            events::APPLY_PROGRESS,
            &ApplyProgress {
                done: total,
                total,
                current: None,
            },
        );
        out
    }
}

fn execute_job(
    ops: &dyn FileOps,
    planned: &PlannedMove,
    copy: bool,
    progress: &mut dyn FnMut(u64, u64),
) -> JobResult {
    let Some(destination) = planned.destination.clone() else {
        return JobResult::Failed("no destination".into());
    };
    let transfer = match transfer_file(ops, &planned.source, &destination, copy, progress) {
        Ok(t) => t,
        Err(e) => return JobResult::Failed(e.to_string()),
    };
    let mut moved_subs = Vec::new();
    let mut sub_errors = Vec::new();
    let subs: &[_] = if transfer == Transfer::Unchanged {
        &[]
    } else {
        &planned.subtitle_moves
    };
    for sub in subs {
        match transfer_file(ops, &sub.source, &sub.destination, copy, &mut |_, _| {}) {
            Ok(_) => moved_subs.push((sub.source.clone(), sub.destination.clone())),
            Err(e) => sub_errors.push(format!("subtitle {}: {e}", sub.source.display())),
        }
    }
    JobResult::Applied {
        transfer,
        destination,
        moved_subs,
        sub_errors,
    }
}
