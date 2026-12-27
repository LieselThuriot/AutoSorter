import { ItemId, ItemProgress, RenameScope, TreeNode } from '../../core/api/models';

export interface FlatNode {
  node: TreeNode;
  /** 1-based, for aria-level. */
  level: number;
  parentId: string | null;
  expandable: boolean;
  expanded: boolean;
  posInSet: number;
  setSize: number;
}

/** Depth-first list of the rows currently visible given the collapsed node ids. */
export function flattenVisible(roots: readonly TreeNode[], collapsed: ReadonlySet<string>): FlatNode[] {
  const out: FlatNode[] = [];
  const walk = (nodes: readonly TreeNode[], level: number, parentId: string | null) => {
    nodes.forEach((node, i) => {
      const expandable = node.children.length > 0;
      const expanded = expandable && !collapsed.has(node.id);
      out.push({ node, level, parentId, expandable, expanded, posInSet: i + 1, setSize: nodes.length });
      if (expanded) walk(node.children, level + 1, node.id);
    });
  };
  walk(roots, 1, null);
  return out;
}

/** Map of every node id in the tree (visible or not). */
export function indexNodes(roots: readonly TreeNode[]): Map<string, TreeNode> {
  const map = new Map<string, TreeNode>();
  const walk = (nodes: readonly TreeNode[]) => {
    for (const n of nodes) {
      map.set(n.id, n);
      walk(n.children);
    }
  };
  walk(roots);
  return map;
}

export interface SelectionState {
  selected: ReadonlySet<string>;
  /** Start of a Shift range. */
  anchor: string | null;
  /** Row with keyboard focus (roving tabindex). */
  focus: string | null;
}

export const emptySelection: SelectionState = { selected: new Set(), anchor: null, focus: null };

/** Drops the selection but keeps keyboard focus on its row. */
export function clearSelection(state: SelectionState): SelectionState {
  return { ...emptySelection, focus: state.focus };
}

export interface ClickModifiers {
  ctrl?: boolean;
  shift?: boolean;
}

function range(order: readonly string[], a: string, b: string): string[] {
  const i = order.indexOf(a);
  const j = order.indexOf(b);
  if (i < 0 || j < 0) return [b];
  return order.slice(Math.min(i, j), Math.max(i, j) + 1);
}

/** Click semantics: plain = single, Ctrl = toggle, Shift = range from anchor (Ctrl+Shift adds the range). */
export function clickSelect(
  state: SelectionState,
  order: readonly string[],
  id: string,
  mods: ClickModifiers = {},
): SelectionState {
  if (mods.shift && state.anchor) {
    const ids = range(order, state.anchor, id);
    const selected = mods.ctrl ? new Set([...state.selected, ...ids]) : new Set(ids);
    return { selected, anchor: state.anchor, focus: id };
  }
  if (mods.ctrl) {
    const selected = new Set(state.selected);
    if (selected.has(id)) selected.delete(id);
    else selected.add(id);
    return { selected, anchor: id, focus: id };
  }
  return { selected: new Set([id]), anchor: id, focus: id };
}

export function toggleSelect(state: SelectionState, id: string): SelectionState {
  return clickSelect(state, [], id, { ctrl: true });
}

/** Arrow navigation: plain moves+selects, Shift extends, Ctrl only moves focus. */
export function moveFocus(
  state: SelectionState,
  order: readonly string[],
  target: string,
  mods: ClickModifiers = {},
): SelectionState {
  if (mods.ctrl && !mods.shift) return { ...state, focus: target };
  return clickSelect(state, order, target, { shift: mods.shift });
}

export function selectAll(state: SelectionState, order: readonly string[]): SelectionState {
  return { selected: new Set(order), anchor: state.anchor ?? order[0] ?? null, focus: state.focus ?? order[0] ?? null };
}

/** Drops ids that no longer exist; moves focus to a surviving row. */
export function pruneSelection(state: SelectionState, existing: ReadonlySet<string>, order: readonly string[]): SelectionState {
  const selected = new Set([...state.selected].filter((id) => existing.has(id)));
  const anchor = state.anchor && existing.has(state.anchor) ? state.anchor : null;
  let focus = state.focus && order.includes(state.focus) ? state.focus : null;
  focus ??= order[0] ?? null;
  if (selected.size === state.selected.size && anchor === state.anchor && focus === state.focus) return state;
  return { selected, anchor, focus };
}

export function neighbour(order: readonly string[], id: string | null, delta: number): string | null {
  if (order.length === 0) return null;
  if (id === null) return order[0];
  const i = order.indexOf(id);
  if (i < 0) return order[0];
  return order[Math.max(0, Math.min(order.length - 1, i + delta))];
}

export interface RemovalPlan {
  itemIds: ItemId[];
  subtitles: { itemId: ItemId; path: string }[];
}

/** Items to remove for the selected nodes; subtitles are detached unless their item is removed too. */
export function planRemoval(nodes: readonly TreeNode[]): RemovalPlan {
  const items = new Set<ItemId>();
  for (const n of nodes) if (n.kind !== 'subtitle') n.itemIds.forEach((id) => items.add(id));
  const subtitles = nodes
    .filter((n) => n.kind === 'subtitle' && n.itemId !== null && n.subtitle && !items.has(n.itemId))
    .map((n) => ({ itemId: n.itemId as ItemId, path: (n.subtitle as { path: string }).path }));
  return { itemIds: [...items], subtitles };
}

/** Media item ids covered by the selected nodes (groups expand to all their items; subtitles are ignored). */
export function selectedItemIds(nodes: readonly TreeNode[]): ItemId[] {
  return planRemoval(nodes).itemIds;
}

export function isFileNode(node: TreeNode): boolean {
  return node.source !== null && node.source !== '';
}

/** Map of every node id to its parent node (roots are absent). */
export function parentIndex(roots: readonly TreeNode[]): Map<string, TreeNode> {
  const map = new Map<string, TreeNode>();
  const walk = (nodes: readonly TreeNode[], parent: TreeNode | null) => {
    for (const n of nodes) {
      if (parent) map.set(n.id, parent);
      walk(n.children, n);
    }
  };
  walk(roots, null);
  return map;
}

/**
 * File to open or reveal. A Done item's copy lives at `destination` (copy mode); in move mode
 * `source` is already the new path. Planned destinations of unfinished items are never used.
 * Subtitles carry no status, so they follow their owning item (`owner`).
 */
export function fileTarget(node: TreeNode, owner: TreeNode | null = null): string | null {
  const status = node.kind === 'subtitle' ? owner?.status : node.status;
  if (status?.state === 'done' && node.destination) return node.destination;
  return isFileNode(node) ? node.source : null;
}

export interface RenameTarget {
  /** What is being renamed ("show", "title", or a single episode "file" name). */
  what: 'show' | 'title' | 'file';
  name: string;
  /** "group" renames the whole show; "item" only the selected episode/movie. */
  scope: RenameScope;
}

function firstItem(node: TreeNode): TreeNode | undefined {
  if (node.item) return node;
  for (const c of node.children) {
    const found = firstItem(c);
    if (found) return found;
  }
  return undefined;
}

/**
 * Current editable name: the file stem for a TV episode, the show name for anime episodes
 * and show/season nodes, else the title.
 */
export function renameTarget(node: TreeNode): RenameTarget {
  const kind = node.item?.kind;
  if (kind?.type === 'tvEpisode') return { what: 'file', name: node.item?.stem ?? node.label, scope: 'item' };
  if (kind?.type === 'animeEpisode') return { what: 'show', name: kind.show, scope: 'group' };
  if (kind?.type === 'movie' || kind?.type === 'animeMovie') return { what: 'title', name: kind.title, scope: 'item' };
  const inner = firstItem(node)?.item?.kind;
  if (inner?.type === 'tvEpisode' || inner?.type === 'animeEpisode') return { what: 'show', name: inner.show, scope: 'group' };
  return { what: node.kind === 'tvShow' || node.kind === 'animeShow' ? 'show' : 'title', name: node.label, scope: 'group' };
}

/** First item thumbnail at or below the node, depth-first (used as a series poster). */
export function firstThumbnail(node: TreeNode): string | null {
  const own = node.item?.extras?.thumbnail;
  if (own) return own;
  for (const c of node.children) {
    const found = firstThumbnail(c);
    if (found) return found;
  }
  return null;
}

/** Poster for a row: anime series use the first episode thumbnail, anime movies their own; never episodes. */
export function posterFor(node: TreeNode): string | null {
  if (node.kind === 'animeShow') return firstThumbnail(node);
  if (node.kind === 'animeMovie') return node.item?.extras?.thumbnail ?? null;
  return null;
}

/** Leaf media nodes (episodes/movies) at or below the given nodes. */
export function mediaNodes(nodes: readonly TreeNode[]): TreeNode[] {
  const out = new Map<string, TreeNode>();
  const walk = (n: TreeNode) => {
    if (n.kind === 'subtitle') return;
    if (n.item) out.set(n.id, n);
    n.children.forEach(walk);
  };
  nodes.forEach(walk);
  return [...out.values()];
}

/** Anime items with AniDB data, eligible for MyList. */
export function mylistItemIds(nodes: readonly TreeNode[]): ItemId[] {
  return mediaNodes(nodes)
    .filter((n) => n.item?.animeInfo && (n.kind === 'animeEpisode' || n.kind === 'animeMovie') && n.itemId !== null)
    .map((n) => n.itemId as ItemId);
}

export interface ActivityProgress {
  label: string;
  /** Fraction 0..1. */
  progress: number;
}

export interface MyListState {
  ids: ReadonlySet<ItemId>;
  done: ReadonlySet<ItemId>;
}

/**
 * Aggregated progress for group rows. Moving beats hashing beats MyList; media items are
 * deduplicated by item id and subtitles are ignored. While items are moving, the average covers
 * the moving items and the run's items that already finished (counted as complete), so the bar
 * does not fall back when one file finishes. `runIds` is the current copy/move run.
 */
export function activityProgress(
  nodes: readonly TreeNode[],
  live: ReadonlyMap<ItemId, ItemProgress>,
  mylist: MyListState | null = null,
  runIds: ReadonlySet<ItemId> = new Set(),
): ActivityProgress | null {
  const items = new Map<ItemId, TreeNode>();
  const walk = (n: TreeNode) => {
    if (n.kind !== 'subtitle' && n.itemId !== null && n.status && !items.has(n.itemId)) items.set(n.itemId, n);
    n.children.forEach(walk);
  };
  nodes.forEach(walk);
  const media = [...items.entries()];
  const clamp = (v: number) => Math.max(0, Math.min(1, v));

  const moving = media.filter(([, n]) => n.status?.state === 'moving');
  if (moving.length > 0) {
    const scope = media.filter(([id, n]) => n.status?.state === 'moving' || runIds.has(id));
    const sum = scope.reduce((acc, [id, n]) => {
      if (n.status?.state !== 'moving') return acc + 1;
      return acc + (live.get(id)?.progress ?? 0);
    }, 0);
    const copying = moving.some(([id]) => live.get(id)?.phase === 'copying');
    return { label: copying ? 'Copying' : 'Moving', progress: clamp(sum / scope.length) };
  }

  if (media.some(([, n]) => n.status?.state === 'queued' || n.status?.state === 'hashing')) {
    const sum = media.reduce((acc, [id, n]) => {
      const status = n.status;
      if (status?.state === 'queued') return acc;
      if (status?.state === 'hashing') {
        const l = live.get(id);
        return acc + clamp(l?.phase === 'hashing' ? l.progress : status.progress);
      }
      return acc + 1;
    }, 0);
    return { label: 'Hashing', progress: clamp(sum / media.length) };
  }

  const inRun = mylist ? media.filter(([id]) => mylist.ids.has(id)) : [];
  if (mylist && inRun.length > 0) {
    const done = inRun.filter(([id]) => mylist.done.has(id)).length;
    return { label: 'MyList', progress: clamp(done / inRun.length) };
  }
  return null;
}

export function retryableItemIds(nodes: readonly TreeNode[]): ItemId[] {
  return mediaNodes(nodes)
    .filter((n) => n.status?.state === 'needsAniDbData' || n.status?.state === 'failed')
    .map((n) => n.itemId as ItemId);
}
