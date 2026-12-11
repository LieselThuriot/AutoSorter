use std::collections::HashMap;
use std::io::Write;

use serde::Serialize;

use super::args::SortArgs;
use super::{EXIT_LIST_UPDATES, EXIT_NOTHING_APPLIED, EXIT_OK, EXIT_PARTIAL, EXIT_USAGE};
use crate::app::events::{self, EventSink};
use crate::app::mover::ApplyResult;
use crate::app::service::{ChangeTypeParams, PlanEntry, PlanPreview};
use crate::app::state::ProcessingStatus;
use crate::app::{AppDeps, AppState};
use crate::domain::media::ItemId;
use crate::settings::Settings;

/// Forwards notifications and login prompts to stderr; everything else is ignored.
#[derive(Debug, Default)]
pub struct StderrEvents;

impl EventSink for StderrEvents {
    fn emit(&self, event: &'static str, payload: serde_json::Value) {
        if let Some(line) = event_line(event, &payload) {
            eprintln!("{line}");
        }
    }
}

pub fn event_line(event: &str, payload: &serde_json::Value) -> Option<String> {
    let message = payload
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("");
    match event {
        events::NOTIFICATION => {
            let level = payload
                .get("level")
                .and_then(|l| l.as_str())
                .unwrap_or("info");
            Some(format!("{level}: {message}"))
        }
        events::ANIDB_LOGIN_REQUIRED => Some(format!("AniDB login required: {message}")),
        _ => None,
    }
}

/// Applies the command-line overrides to the loaded settings (in memory only).
pub fn apply_overrides(args: &SortArgs, s: &mut Settings) {
    if let Some(copy) = args.copy_override() {
        s.copy_files = copy;
    }
    if args.no_anidb {
        s.anidb_enabled = false;
    }
    if args.no_mylist || args.dry_run {
        s.anidb_auto_add_to_mylist = false;
        s.anidb_auto_add_after_lookup = false;
        s.mal_enabled = false;
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct JsonApplyOutput<'a> {
    plan: &'a PlanPreview,
    result: &'a ApplyResult,
    list_warnings: &'a [ListWarning],
}

/// A MyList / MyAnimeList update problem recorded on an item during this run.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListWarning {
    pub item_id: ItemId,
    pub source: String,
    pub message: String,
}

const MYLIST_PREFIX: &str = "MyList ";
const MAL_PREFIX: &str = "MyAnimeList ";

fn entry_reason(e: &PlanEntry) -> String {
    if !e.issue_messages.is_empty() {
        return e.issue_messages.join("; ");
    }
    match &e.status {
        ProcessingStatus::NeedsAniDbData { message, .. } => message.clone(),
        ProcessingStatus::NeedsAttention { issue } => issue.clone(),
        ProcessingStatus::Failed { error } => error.clone(),
        ProcessingStatus::Done => "already done".into(),
        other => format!("{other:?}"),
    }
}

fn print_plan(out: &mut dyn Write, plan: &PlanPreview) -> std::io::Result<()> {
    for e in &plan.entries {
        match (&e.destination, e.will_apply) {
            (Some(dst), true) => {
                writeln!(out, "{} -> {}", e.source.display(), dst.display())?;
                for sub in &e.subtitle_moves {
                    writeln!(out, "  + {}", sub.destination.display())?;
                }
            }
            _ => writeln!(out, "SKIP {}: {}", e.source.display(), entry_reason(e))?,
        }
    }
    Ok(())
}

fn error_counts(state: &AppState) -> HashMap<ItemId, usize> {
    state
        .session()
        .items
        .iter()
        .map(|(id, e)| (*id, e.errors.len()))
        .collect()
}

/// MyList/MAL item errors recorded outside `apply` itself: list updates after lookup (unless a
/// later post-move retry succeeded) and the post-move MyList/MAL updates.
fn list_update_errors(
    state: &AppState,
    before_apply: &HashMap<ItemId, usize>,
    after_apply: &HashMap<ItemId, usize>,
    source_of: impl Fn(ItemId) -> String,
) -> Vec<ListWarning> {
    let session = state.session();
    let mut ids: Vec<_> = session.items.keys().copied().collect();
    ids.sort_unstable();
    let mut out = Vec::new();
    for id in ids {
        let e = &session.items[&id];
        let before = before_apply
            .get(&id)
            .copied()
            .unwrap_or(0)
            .min(e.errors.len());
        let after = after_apply
            .get(&id)
            .copied()
            .unwrap_or(0)
            .clamp(before, e.errors.len());
        let earlier = e.errors[..before].iter().filter(|m| {
            (m.starts_with(MYLIST_PREFIX) && !e.added_to_mylist)
                || (m.starts_with(MAL_PREFIX) && !e.mal_updated)
        });
        let later = e.errors[after..]
            .iter()
            .filter(|m| m.starts_with(MYLIST_PREFIX) || m.starts_with(MAL_PREFIX));
        for msg in earlier.chain(later) {
            out.push(ListWarning {
                item_id: id,
                source: source_of(id),
                message: msg.clone(),
            });
        }
    }
    out
}

fn dry_run_exit(plan: &PlanPreview, path_errors: usize) -> i32 {
    exit_code(plan.actionable, plan.blocked + path_errors)
}

fn exit_code(applied: usize, problems: usize) -> i32 {
    match (applied, problems) {
        (_, 0) => EXIT_OK,
        (0, _) => EXIT_NOTHING_APPLIED,
        _ => EXIT_PARTIAL,
    }
}

/// Like [`exit_code`], but a fully applied run with list warnings yields `EXIT_LIST_UPDATES`.
fn apply_exit_code(applied: usize, problems: usize, list_warnings: usize) -> i32 {
    match exit_code(applied, problems) {
        EXIT_OK if list_warnings > 0 => EXIT_LIST_UPDATES,
        code => code,
    }
}

/// Runs `sort` with the given dependencies. Must be called inside a Tokio runtime.
pub async fn run_sort(
    args: SortArgs,
    mut deps: AppDeps,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    deps.settings_store = None;
    apply_overrides(&args, &mut deps.settings);
    let errors = deps.settings.validate();
    if !errors.is_empty() {
        for e in errors {
            let _ = writeln!(err, "error: invalid setting {}: {}", e.field, e.message);
        }
        return EXIT_USAGE;
    }

    let state = AppState::new(deps);
    let code = sort_with_state(&args, &state, out, err).await;
    state.shutdown().await;
    let _ = out.flush();
    code
}

async fn sort_with_state(
    args: &SortArgs,
    state: &AppState,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let paths = args
        .paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let summary = match state.add_paths(paths).await {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            return EXIT_USAGE;
        }
    };
    for e in &summary.errors {
        let _ = writeln!(err, "error: {}: {}", e.path.display(), e.message);
    }
    for p in &summary.unattached_subtitles {
        let _ = writeln!(err, "warning: no video found for subtitle {}", p.display());
    }

    if let Some(t) = args.media_type {
        let ids: Vec<_> = state.session().items.keys().copied().collect();
        if let Err(e) = state.change_type(&ids, t.target(), &ChangeTypeParams::default()) {
            let _ = writeln!(err, "error: {e}");
            return EXIT_USAGE;
        }
    }

    state.wait_until_idle().await;
    state.wait_for_background().await;
    let errors_before_apply = error_counts(state);
    let plan = state.preview_plan(None);
    let path_errors = summary.errors.len();

    if args.dry_run {
        if args.json {
            if let Err(e) = serde_json::to_writer_pretty(&mut *out, &plan) {
                let _ = writeln!(err, "error: {e}");
            }
            let _ = writeln!(out);
        } else {
            let _ = print_plan(out, &plan);
            let _ = writeln!(
                out,
                "Dry run: {} to {}, {} skipped",
                plan.actionable,
                if plan.copy_files { "copy" } else { "move" },
                plan.blocked
            );
        }
        return dry_run_exit(&plan, path_errors);
    }

    if !args.json {
        let _ = print_plan(out, &plan);
    }
    let result = match state.apply(None).await {
        Ok(r) => r,
        Err(e) => {
            let _ = writeln!(err, "error: {e}");
            return EXIT_NOTHING_APPLIED;
        }
    };
    let errors_after_apply = error_counts(state);
    state.wait_for_background().await;

    let labels: HashMap<_, _> = plan
        .entries
        .iter()
        .map(|e| (e.item_id, e.source.display().to_string()))
        .collect();
    let name = |id| {
        labels
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("item {id}"))
    };
    let list_warnings = list_update_errors(state, &errors_before_apply, &errors_after_apply, name);
    for w in &list_warnings {
        let _ = writeln!(err, "WARNING {}: {}", w.source, w.message);
    }

    if args.json {
        let json = JsonApplyOutput {
            plan: &plan,
            result: &result,
            list_warnings: &list_warnings,
        };
        if let Err(e) = serde_json::to_writer_pretty(&mut *out, &json) {
            let _ = writeln!(err, "error: {e}");
        }
        let _ = writeln!(out);
    } else {
        for f in &result.failed {
            let _ = writeln!(out, "FAILED {}: {}", name(f.id), f.reason);
        }
        for w in &result.warnings {
            let _ = writeln!(out, "WARNING {}: {}", name(w.id), w.reason);
        }
        let _ = writeln!(
            out,
            "Moved {}, copied {}, skipped {}, failed {}, warnings {}, list warnings {}",
            result.moved,
            result.copied,
            result.skipped.len(),
            result.failed.len(),
            result.warnings.len(),
            list_warnings.len()
        );
    }

    apply_exit_code(
        result.moved + result.copied,
        result.skipped.len() + result.failed.len() + path_errors,
        list_warnings.len(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_codes() {
        assert_eq!(exit_code(0, 0), EXIT_OK);
        assert_eq!(exit_code(3, 0), EXIT_OK);
        assert_eq!(exit_code(2, 1), EXIT_PARTIAL);
        assert_eq!(exit_code(0, 2), EXIT_NOTHING_APPLIED);
        assert_eq!(apply_exit_code(1, 0, 0), EXIT_OK);
        assert_eq!(apply_exit_code(1, 0, 1), EXIT_LIST_UPDATES);
        assert_eq!(apply_exit_code(1, 1, 1), EXIT_PARTIAL);
        assert_eq!(apply_exit_code(0, 1, 1), EXIT_NOTHING_APPLIED);
    }

    #[test]
    fn dry_run_disables_list_updates() {
        let args = SortArgs {
            dry_run: true,
            move_files: true,
            ..Default::default()
        };
        let mut s = Settings {
            anidb_auto_add_to_mylist: true,
            anidb_auto_add_after_lookup: true,
            mal_enabled: true,
            copy_files: true,
            ..Default::default()
        };
        apply_overrides(&args, &mut s);
        assert!(!s.anidb_auto_add_to_mylist && !s.anidb_auto_add_after_lookup && !s.mal_enabled);
        assert!(!s.copy_files);
    }
}
