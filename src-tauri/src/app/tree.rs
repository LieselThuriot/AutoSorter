//! Serializable tree projection of the session for the UI.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use serde::Serialize;

use super::state::{AppState, ItemEntry, OfflineExtras, ProcessingStatus};
use crate::domain::media::{AnimeFileInfo, ItemId, MediaKind};
use crate::domain::plan::{plan, PlanIssue, PlannedMove};
use crate::hashing::FileHashes;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum NodeKind {
    TvShow,
    Season,
    Episode,
    AnimeShow,
    AnimeEpisode,
    Movie,
    AnimeMovie,
    Subtitle,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetails {
    pub kind: MediaKind,
    pub anime_info: Option<AnimeFileInfo>,
    pub extras: Option<OfflineExtras>,
    pub hashes: Option<FileHashes>,
    pub dropped_subtitles: Vec<PathBuf>,
    /// Current file stem (custom stem if renamed, else the source file stem).
    pub stem: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleDetails {
    pub path: PathBuf,
    pub language: String,
    pub language_name: String,
    pub unknown_language: bool,
    /// Discarded by duplicate selection; stays where it is.
    pub dropped: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeNode {
    /// Stable node id: `tv:<key>`, `tv:<key>:s<nn>`, `anime:<key>`, `item:<id>`, `sub:<id>:<n>`.
    pub id: String,
    pub kind: NodeKind,
    pub label: String,
    /// Media item for episode/movie/subtitle nodes.
    pub item_id: Option<ItemId>,
    /// All media items at or below this node.
    pub item_ids: Vec<ItemId>,
    pub status: Option<ProcessingStatus>,
    pub source: Option<PathBuf>,
    pub destination: Option<PathBuf>,
    pub issues: Vec<PlanIssue>,
    pub errors: Vec<String>,
    pub can_rename: bool,
    pub item: Option<ItemDetails>,
    pub subtitle: Option<SubtitleDetails>,
    pub children: Vec<TreeNode>,
}

impl TreeNode {
    fn group(id: String, kind: NodeKind, label: String) -> Self {
        Self {
            id,
            kind,
            label,
            item_id: None,
            item_ids: Vec::new(),
            status: None,
            source: None,
            destination: None,
            issues: Vec::new(),
            errors: Vec::new(),
            can_rename: false,
            item: None,
            subtitle: None,
            children: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeCounts {
    pub total: usize,
    pub processing: usize,
    pub ready: usize,
    pub needs_anidb_data: usize,
    pub needs_attention: usize,
    pub done: usize,
    pub failed: usize,
    /// Items an apply would act on now.
    pub actionable: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TreeSnapshot {
    pub roots: Vec<TreeNode>,
    pub counts: TreeCounts,
    pub applying: bool,
}

/// Name used to group anime: AniDB title when known, otherwise the parsed show name.
pub fn anime_group_name(entry: &ItemEntry) -> String {
    entry
        .item
        .anime_info
        .as_ref()
        .map(|i| i.preferred_title().to_string())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| entry.item.kind.primary_name().to_string())
}

pub fn group_key(name: &str) -> String {
    name.trim().to_lowercase()
}

pub fn can_rename(entry: &ItemEntry) -> bool {
    entry.status != ProcessingStatus::Done
        && !(entry.item.kind.is_anime() && entry.item.anime_info.is_some())
}

/// Natural-ish sort key for anime episode numbers: numeric first, then specials by text.
fn episode_sort_key(ep: &str) -> (u8, u64, String) {
    match ep.trim().parse::<f64>() {
        Ok(n) if n >= 0.0 => (0, (n * 1000.0) as u64, String::new()),
        _ => (1, 0, ep.to_lowercase()),
    }
}

pub fn is_actionable(entry: &ItemEntry, planned: Option<&PlannedMove>) -> bool {
    matches!(
        entry.status,
        ProcessingStatus::Ready | ProcessingStatus::Failed { .. }
    ) && planned.is_some_and(PlannedMove::is_actionable)
}

/// Position of each item in the order the UI list shows them (top to bottom).
pub fn display_order(entries: &[ItemEntry], planned: &[PlannedMove]) -> HashMap<ItemId, usize> {
    let tree = build_tree(entries, planned, false);
    let mut order = HashMap::new();
    let mut stack: Vec<&TreeNode> = tree.roots.iter().rev().collect();
    while let Some(node) = stack.pop() {
        if let Some(id) = node.item_id {
            let next = order.len();
            order.entry(id).or_insert(next);
        }
        stack.extend(node.children.iter().rev());
    }
    order
}

/// Sorts jobs by display position; ids missing from `order` go last, in id order.
pub fn sort_by_display_order(jobs: &mut [(ItemId, u64)], order: &HashMap<ItemId, usize>) {
    jobs.sort_by_key(|(id, _)| (order.get(id).copied().unwrap_or(usize::MAX), *id));
}

pub fn build_tree(entries: &[ItemEntry], planned: &[PlannedMove], applying: bool) -> TreeSnapshot {
    let plan_for = |id: ItemId| planned.iter().find(|p| p.item_id == id);
    let mut counts = TreeCounts {
        total: entries.len(),
        ..Default::default()
    };

    // key -> (label, seasons: season -> episodes)
    let mut tv: BTreeMap<String, (String, BTreeMap<u32, Vec<&ItemEntry>>)> = BTreeMap::new();
    let mut anime: BTreeMap<String, (String, Vec<&ItemEntry>)> = BTreeMap::new();
    let mut movies: Vec<&ItemEntry> = Vec::new();

    for e in entries {
        match &e.status {
            s if s.is_busy() => counts.processing += 1,
            ProcessingStatus::Ready => counts.ready += 1,
            ProcessingStatus::NeedsAniDbData { .. } => counts.needs_anidb_data += 1,
            ProcessingStatus::NeedsAttention { .. } => counts.needs_attention += 1,
            ProcessingStatus::Done => counts.done += 1,
            ProcessingStatus::Failed { .. } => counts.failed += 1,
            _ => {}
        }
        if is_actionable(e, plan_for(e.item.id)) {
            counts.actionable += 1;
        }
        match &e.item.kind {
            MediaKind::TvEpisode { show, season, .. } => {
                tv.entry(group_key(show))
                    .or_insert_with(|| (show.clone(), BTreeMap::new()))
                    .1
                    .entry(*season)
                    .or_default()
                    .push(e);
            }
            MediaKind::AnimeEpisode { .. } => {
                let name = anime_group_name(e);
                anime
                    .entry(group_key(&name))
                    .or_insert_with(|| (name, Vec::new()))
                    .1
                    .push(e);
            }
            MediaKind::Movie { .. } | MediaKind::AnimeMovie { .. } => movies.push(e),
        }
    }

    let mut roots = Vec::new();

    for (key, (label, seasons)) in tv {
        let mut show = TreeNode::group(format!("tv:{key}"), NodeKind::TvShow, label);
        for (season, mut eps) in seasons {
            eps.sort_by_key(|e| match &e.item.kind {
                MediaKind::TvEpisode { episodes, .. } => (episodes.clone(), e.item.id),
                _ => (Vec::new(), e.item.id),
            });
            let mut node = TreeNode::group(
                format!("tv:{key}:s{season:02}"),
                NodeKind::Season,
                format!("Season {season:02}"),
            );
            node.children = eps
                .iter()
                .map(|e| item_node(e, NodeKind::Episode, plan_for(e.item.id)))
                .collect();
            node.item_ids = eps.iter().map(|e| e.item.id).collect();
            node.can_rename = true;
            show.item_ids.extend(&node.item_ids);
            show.children.push(node);
        }
        show.can_rename = true;
        roots.push(show);
    }

    for (key, (label, mut eps)) in anime {
        eps.sort_by_key(|e| {
            let ep = e
                .item
                .anime_info
                .as_ref()
                .map(|i| i.epno.clone())
                .unwrap_or_else(|| match &e.item.kind {
                    MediaKind::AnimeEpisode { episode, .. } => episode.clone(),
                    _ => String::new(),
                });
            (episode_sort_key(&ep), e.item.id)
        });
        let mut show = TreeNode::group(format!("anime:{key}"), NodeKind::AnimeShow, label);
        show.can_rename = eps.iter().all(|e| can_rename(e));
        show.item_ids = eps.iter().map(|e| e.item.id).collect();
        show.children = eps
            .iter()
            .map(|e| item_node(e, NodeKind::AnimeEpisode, plan_for(e.item.id)))
            .collect();
        roots.push(show);
    }

    movies.sort_by_key(|e| (e.item.display_name.to_lowercase(), e.item.id));
    for e in movies {
        let kind = if e.item.kind.is_anime() {
            NodeKind::AnimeMovie
        } else {
            NodeKind::Movie
        };
        roots.push(item_node(e, kind, plan_for(e.item.id)));
    }

    roots.sort_by_key(|n| {
        let order = match n.kind {
            NodeKind::TvShow => 0,
            NodeKind::AnimeShow => 1,
            NodeKind::Movie => 2,
            _ => 3,
        };
        (order, n.label.to_lowercase(), n.id.clone())
    });

    TreeSnapshot {
        roots,
        counts,
        applying,
    }
}

fn item_label(e: &ItemEntry) -> String {
    match (&e.item.kind, &e.item.anime_info) {
        (MediaKind::AnimeEpisode { .. }, Some(i)) if !i.episode_english.is_empty() => {
            format!("{} - {}", i.epno, i.episode_english)
        }
        (MediaKind::AnimeEpisode { .. }, Some(i)) => i.epno.clone(),
        (MediaKind::AnimeMovie { .. }, Some(i)) => i.preferred_title().to_string(),
        _ => e.item.display_name.clone(),
    }
}

fn item_node(e: &ItemEntry, kind: NodeKind, planned: Option<&PlannedMove>) -> TreeNode {
    let id = e.item.id;
    let dropped: Vec<PathBuf> = planned
        .map(|p| p.dropped_subtitles.clone())
        .unwrap_or_default();
    let show_plan = e.status != ProcessingStatus::Done;
    let children = e
        .item
        .subtitles
        .iter()
        .enumerate()
        .map(|(n, s)| {
            let destination = if show_plan {
                planned.and_then(|p| {
                    p.subtitle_moves
                        .iter()
                        .find(|m| m.source == s.path)
                        .map(|m| m.destination.clone())
                })
            } else {
                e.applied_subtitles
                    .iter()
                    .find(|(from, _)| *from == s.path)
                    .map(|(_, to)| to.clone())
            };
            let mut node = TreeNode::group(
                format!("sub:{id}:{n}"),
                NodeKind::Subtitle,
                s.path
                    .file_name()
                    .map(|f| f.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
            node.item_id = Some(id);
            node.source = Some(s.path.clone());
            node.destination = destination;
            node.subtitle = Some(SubtitleDetails {
                path: s.path.clone(),
                language: s.language.clone(),
                language_name: s.language_name.clone(),
                unknown_language: s.unknown_language,
                dropped: dropped.contains(&s.path),
            });
            node
        })
        .collect();

    // While moving, the destination is our own in-progress write, not a conflict.
    let show_issues = show_plan && e.status != ProcessingStatus::Moving;
    TreeNode {
        id: format!("item:{id}"),
        kind,
        label: item_label(e),
        item_id: Some(id),
        item_ids: vec![id],
        status: Some(e.status.clone()),
        source: Some(e.item.path.clone()),
        destination: if show_plan {
            planned.and_then(|p| p.destination.clone())
        } else {
            e.applied_destination.clone()
        },
        issues: planned
            .filter(|_| show_issues)
            .map(|p| p.issues.clone())
            .unwrap_or_default(),
        errors: e.errors.clone(),
        can_rename: can_rename(e),
        item: Some(ItemDetails {
            kind: e.item.kind.clone(),
            anime_info: e.item.anime_info.clone(),
            extras: e.extras.clone(),
            hashes: e.hashes.clone(),
            dropped_subtitles: dropped,
            stem: e
                .item
                .custom_stem
                .clone()
                .unwrap_or_else(|| crate::domain::file_stem(&e.item.path)),
        }),
        subtitle: None,
        children,
    }
}

impl AppState {
    /// Clones the items and plans them (touches the filesystem; call off the UI thread).
    pub(crate) fn snapshot_with_plan(&self) -> (Vec<ItemEntry>, Vec<PlannedMove>) {
        let entries: Vec<ItemEntry> = self.session().items.values().cloned().collect();
        let settings = self.settings();
        let items: Vec<_> = entries
            .iter()
            .filter(|e| e.status != ProcessingStatus::Done)
            .map(|e| e.item.clone())
            .collect();
        let planned = plan(&items, &settings, &*self.fs_probe);
        (entries, planned)
    }

    pub fn get_tree(&self) -> TreeSnapshot {
        let (entries, planned) = self.snapshot_with_plan();
        build_tree(
            &entries,
            &planned,
            self.applying.load(std::sync::atomic::Ordering::Relaxed),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::domain::media::MediaItem;
    use crate::domain::subtitle::SubtitleFile;

    fn anime_ep(id: ItemId, episode: &str) -> ItemEntry {
        ItemEntry::new(MediaItem::new(
            id,
            PathBuf::from("in").join(format!("Show - {episode}.mkv")),
            MediaKind::AnimeEpisode {
                show: "Show".into(),
                episode: episode.into(),
            },
        ))
    }

    #[test]
    fn display_order_follows_tree_order_and_ignores_subtitles() {
        let mut ep1 = anime_ep(2, "1");
        ep1.item.subtitles.push(SubtitleFile::new(
            PathBuf::from("in").join("Show - 1.srt"),
            1,
        ));
        let entries = [anime_ep(1, "3"), ep1, anime_ep(3, "2")];
        let order = display_order(&entries, &[]);
        assert_eq!(order.len(), 3);
        assert!(order[&2] < order[&3]);
        assert!(order[&3] < order[&1]);
        assert_eq!([order[&2], order[&3], order[&1]], [0, 1, 2]);
    }

    #[test]
    fn sort_puts_unknown_ids_last_in_id_order() {
        let order = HashMap::from([(5, 1), (9, 0)]);
        let mut jobs = vec![(7, 1), (5, 2), (3, 3), (9, 4), (1, 5)];
        sort_by_display_order(&mut jobs, &order);
        assert_eq!(jobs, vec![(9, 4), (5, 2), (1, 5), (3, 3), (7, 1)]);
    }
}
