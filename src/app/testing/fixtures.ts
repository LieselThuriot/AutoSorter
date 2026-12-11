import { ItemId, NodeKind, ProcessingStatus, TreeNode, TreeSnapshot } from '../core/api/models';

export function node(id: string, kind: NodeKind, extra: Partial<TreeNode> = {}): TreeNode {
  return {
    id,
    kind,
    label: id,
    itemId: null,
    itemIds: [],
    status: null,
    source: null,
    destination: null,
    issues: [],
    errors: [],
    canRename: false,
    item: null,
    subtitle: null,
    children: [],
    ...extra,
  };
}

export function episode(id: ItemId, extra: Partial<TreeNode> = {}, status: ProcessingStatus = { state: 'ready' }): TreeNode {
  return node(`item:${id}`, 'episode', {
    label: `Episode ${id}`,
    itemId: id,
    itemIds: [id],
    status,
    source: `C:\\in\\ep${id}.mkv`,
    canRename: true,
    item: {
      kind: { type: 'tvEpisode', show: 'Show', season: 1, episodes: [id] },
      animeInfo: null,
      extras: null,
      hashes: null,
      droppedSubtitles: [],
      stem: `ep${id}`,
    },
    ...extra,
  });
}

export function subtitle(itemId: ItemId, n: number): TreeNode {
  const path = `C:\\in\\ep${itemId}.${n}.srt`;
  return node(`sub:${itemId}:${n}`, 'subtitle', {
    itemId,
    source: path,
    subtitle: { path, language: 'en', languageName: 'English', unknownLanguage: false, dropped: false },
  });
}

/** tv:show > season > [ep1 (+sub), ep2], plus movie 3. */
export function sampleRoots(): TreeNode[] {
  const ep1 = episode(1, { children: [subtitle(1, 0)] });
  const ep2 = episode(2);
  const season = node('tv:show:s01', 'season', { itemIds: [1, 2], canRename: true, children: [ep1, ep2] });
  const show = node('tv:show', 'tvShow', { label: 'Show', itemIds: [1, 2], canRename: true, children: [season] });
  const movie = node('item:3', 'movie', {
    label: 'Movie',
    itemId: 3,
    itemIds: [3],
    status: { state: 'ready' },
    source: 'C:\\in\\movie.mkv',
    item: { kind: { type: 'movie', title: 'Movie', year: 1999 }, animeInfo: null, extras: null, hashes: null, droppedSubtitles: [], stem: 'movie' },
  });
  return [show, movie];
}

export function snapshot(roots: TreeNode[] = sampleRoots(), applying = false): TreeSnapshot {
  return {
    roots,
    counts: { total: 3, processing: 0, ready: 3, needsAniDbData: 0, needsAttention: 0, done: 0, failed: 0, actionable: 3 },
    applying,
  };
}
