import { ItemProgress, TreeNode } from '../../core/api/models';
import { episode, node, sampleRoots, subtitle } from '../../testing/fixtures';
import {
  activityProgress,
  clearSelection,
  clickSelect,
  emptySelection,
  fileTarget,
  flattenVisible,
  moveFocus,
  neighbour,
  parentIndex,
  planRemoval,
  pruneSelection,
  renameTarget,
  selectAll,
  selectedItemIds,
  toggleSelect,
} from './tree-model';

describe('tree-model', () => {
  const roots = sampleRoots();
  const order = flattenVisible(roots, new Set()).map((f) => f.node.id);

  it('flattens expanded trees depth-first with ARIA metadata', () => {
    const flat = flattenVisible(roots, new Set());
    expect(order).toEqual(['tv:show', 'tv:show:s01', 'item:1', 'sub:1:0', 'item:2', 'item:3']);
    expect(flat[0]).toMatchObject({ level: 1, expandable: true, expanded: true, posInSet: 1, setSize: 2 });
    expect(flat[3]).toMatchObject({ level: 4, parentId: 'item:1', expandable: false });
  });

  it('hides children of collapsed nodes', () => {
    const ids = flattenVisible(roots, new Set(['tv:show:s01'])).map((f) => f.node.id);
    expect(ids).toEqual(['tv:show', 'tv:show:s01', 'item:3']);
  });

  it('plain click selects one, ctrl toggles, shift selects a range', () => {
    let s = clickSelect(emptySelection, order, 'item:1');
    expect([...s.selected]).toEqual(['item:1']);
    s = clickSelect(s, order, 'item:3', { ctrl: true });
    expect([...s.selected]).toEqual(['item:1', 'item:3']);
    s = clickSelect(s, order, 'item:3', { ctrl: true });
    expect([...s.selected]).toEqual(['item:1']);
    s = clickSelect(clickSelect(emptySelection, order, 'tv:show:s01'), order, 'item:2', { shift: true });
    expect([...s.selected]).toEqual(['tv:show:s01', 'item:1', 'sub:1:0', 'item:2']);
    // range upwards keeps the anchor
    s = clickSelect(s, order, 'tv:show', { shift: true });
    expect([...s.selected]).toEqual(['tv:show', 'tv:show:s01']);
  });

  it('keyboard: arrows select, shift extends, ctrl only moves focus, space toggles', () => {
    let s = clickSelect(emptySelection, order, 'item:1');
    s = moveFocus(s, order, neighbour(order, 'item:1', 1) as string);
    expect([...s.selected]).toEqual(['sub:1:0']);
    s = moveFocus(s, order, 'item:2', { shift: true });
    expect([...s.selected]).toEqual(['sub:1:0', 'item:2']);
    s = moveFocus(s, order, 'item:3', { ctrl: true });
    expect(s.focus).toBe('item:3');
    expect(s.selected.has('item:3')).toBe(false);
    s = toggleSelect(s, 'item:3');
    expect(s.selected.has('item:3')).toBe(true);
    expect(selectAll(s, order).selected.size).toBe(order.length);
    expect(neighbour(order, 'item:3', 1)).toBe('item:3');
    expect(neighbour(order, null, 1)).toBe('tv:show');
  });

  it('prunes ids that disappeared', () => {
    const s = clickSelect(clickSelect(emptySelection, order, 'item:1'), order, 'item:9', { ctrl: true });
    const pruned = pruneSelection(s, new Set(order), order);
    expect([...pruned.selected]).toEqual(['item:1']);
    expect(pruned.focus).toBe('tv:show');
  });

  it('resolves removal: groups expand to items, subtitles detach unless their item goes too', () => {
    const [show, movie] = roots;
    const season = show.children[0];
    const sub = season.children[0].children[0];
    expect(planRemoval([sub, movie])).toEqual({ itemIds: [3], subtitles: [{ itemId: 1, path: 'C:\\in\\ep1.0.srt' }] });
    expect(planRemoval([season, sub])).toEqual({ itemIds: [1, 2], subtitles: [] });
    expect(selectedItemIds([show, movie])).toEqual([1, 2, 3]);
  });

  it('rename target: file stem for TV episodes, show for groups, title for movies', () => {
    const [show, movie] = roots;
    expect(renameTarget(show.children[0].children[0])).toEqual({ what: 'file', name: 'ep1', scope: 'item' });
    expect(renameTarget(movie)).toEqual({ what: 'title', name: 'Movie', scope: 'item' });
    expect(renameTarget(show)).toEqual({ what: 'show', name: 'Show', scope: 'group' });
    expect(renameTarget(show.children[0])).toEqual({ what: 'show', name: 'Show', scope: 'group' });
  });

  it('clears the selection but keeps focus', () => {
    const s = clickSelect(clickSelect(emptySelection, order, 'item:1'), order, 'item:3', { ctrl: true });
    const cleared = clearSelection(s);
    expect(cleared.selected.size).toBe(0);
    expect(cleared.anchor).toBeNull();
    expect(cleared.focus).toBe('item:3');
  });

  describe('fileTarget', () => {
    const doneCopy = episode(4, { source: 'C:\\in\\ep4.mkv', destination: 'C:\\lib\\ep4.mkv' }, { state: 'done' });
    const doneMove = episode(5, { source: 'C:\\lib\\ep5.mkv', destination: null }, { state: 'done' });
    const planned = episode(6, { source: 'C:\\in\\ep6.mkv', destination: 'C:\\lib\\ep6.mkv' }, { state: 'ready' });
    const doneOwner = (sub: TreeNode, source: string, destination: string | null): [TreeNode, TreeNode] => {
      const owner = episode(7, { children: [sub] }, { state: 'done' });
      return [owner, { ...sub, source, destination }];
    };

    it('opens the copy for a Done item in copy mode', () => {
      expect(fileTarget(doneCopy)).toBe('C:\\lib\\ep4.mkv');
    });

    it('opens the new path for a Done item in move mode', () => {
      expect(fileTarget(doneMove)).toBe('C:\\lib\\ep5.mkv');
    });

    it('ignores the planned destination of an item that is not Done', () => {
      expect(fileTarget(planned)).toBe('C:\\in\\ep6.mkv');
    });

    it('returns null for nodes without a file', () => {
      expect(fileTarget(node('tv:show', 'tvShow'))).toBeNull();
    });

    it('subtitles follow their owning item: copy when Done, source otherwise', () => {
      const sub = subtitle(7, 0);
      const [doneSubOwner, copiedSub] = doneOwner({ ...sub, destination: 'C:\\lib\\ep7.0.srt' }, 'C:\\in\\ep7.0.srt', 'C:\\lib\\ep7.0.srt');
      expect(fileTarget(copiedSub, doneSubOwner)).toBe('C:\\lib\\ep7.0.srt');

      const [readyOwner, readySub] = doneOwner({ ...sub, destination: 'C:\\lib\\ep7.0.srt' }, 'C:\\in\\ep7.0.srt', 'C:\\lib\\ep7.0.srt');
      readyOwner.status = { state: 'ready' };
      expect(fileTarget(readySub, readyOwner)).toBe('C:\\in\\ep7.0.srt');
    });

    it('subtitles without an owner use their own source', () => {
      expect(fileTarget(subtitle(8, 0))).toBe('C:\\in\\ep8.0.srt');
    });
  });

  it('maps each node to its parent', () => {
    const parents = parentIndex(roots);
    expect(parents.get('item:1')?.id).toBe('tv:show:s01');
    expect(parents.get('sub:1:0')?.id).toBe('item:1');
    expect(parents.has('tv:show')).toBe(false);
  });

  describe('activityProgress', () => {
    const none = new Map<number, ItemProgress>();
    const hashing = (id: number, progress: number) => episode(id, {}, { state: 'hashing', progress });
    const moving = (id: number) => episode(id, {}, { state: 'moving' });
    const live = (id: number, phase: 'hashing' | 'copying', progress: number): ItemProgress => ({ id, phase, progress });

    it('averages hashing: queued counts 0, live progress beats status, other states count 1', () => {
      const nodes = [episode(1, {}, { state: 'queued' }), hashing(2, 0.2), episode(3, {}, { state: 'ready' })];
      expect(activityProgress(nodes, none)).toEqual({ label: 'Hashing', progress: (0 + 0.2 + 1) / 3 });
      const withLive = new Map([[2, live(2, 'hashing', 0.8)]]);
      expect(activityProgress(nodes, withLive)?.progress).toBeCloseTo((0 + 0.8 + 1) / 3);
    });

    it('moving uses live progress (missing counts 0) and labels Copying only for copy phase', () => {
      const nodes = [moving(1), moving(2)];
      expect(activityProgress(nodes, new Map([[1, live(1, 'copying', 0.5)]]))).toEqual({ label: 'Copying', progress: 0.25 });
      expect(activityProgress(nodes, new Map([[1, live(1, 'hashing', 1)]]))).toEqual({ label: 'Moving', progress: 0.5 });
      expect(activityProgress(nodes, none)).toEqual({ label: 'Moving', progress: 0 });
    });

    it('precedence: moving beats hashing beats MyList', () => {
      const mylist = { ids: new Set([9]), done: new Set<number>() };
      const nodes = [moving(1), hashing(2, 0.5), episode(9, {}, { state: 'ready' })];
      expect(activityProgress(nodes, none, mylist)?.label).toBe('Moving');
      expect(activityProgress([hashing(2, 0.5), episode(9, {}, { state: 'ready' })], none, mylist)?.label).toBe('Hashing');
    });

    it('MyList fraction counts in-run items that are done', () => {
      const mylist = { ids: new Set([1, 2, 3]), done: new Set([1]) };
      const nodes = [episode(1, {}, { state: 'ready' }), episode(2, {}, { state: 'ready' }), episode(4, {}, { state: 'ready' })];
      expect(activityProgress(nodes, none, mylist)).toEqual({ label: 'MyList', progress: 0.5 });
      expect(activityProgress(nodes, none, null)).toBeNull();
    });

    it('returns null when idle and ignores subtitles and duplicates', () => {
      expect(activityProgress(sampleRoots(), none)).toBeNull();
      const dup = [episode(1, {}, { state: 'queued' }), episode(1, {}, { state: 'queued' })];
      expect(activityProgress([...dup, subtitle(1, 0)], none)?.progress).toBe(0);
      const subOnly = [subtitle(5, 0)];
      expect(activityProgress(subOnly, none)).toBeNull();
    });

    it('holds progress while a run file finishes, counting finished run files as complete', () => {
      const run = new Set([1, 2, 3, 4]);
      const done = (id: number) => episode(id, {}, { state: 'done' });
      expect(activityProgress([done(1), moving(2), moving(3), moving(4)], none, null, run)?.progress).toBe(0.25);
      expect(activityProgress([done(1), done(2), moving(3), moving(4)], none, null, run)?.progress).toBe(0.5);
      expect(activityProgress([done(1), done(2), moving(3), moving(4)], new Map([[3, live(3, 'copying', 0.5)]]), null, run)?.progress).toBe(
        0.625,
      );
    });

    it('counts failed run files as processed and ignores files outside the run', () => {
      const run = new Set([1, 2]);
      const failed = episode(1, {}, { state: 'failed', error: 'x' });
      expect(activityProgress([failed, moving(2)], none, null, run)?.progress).toBe(0.5);
      expect(activityProgress([episode(9, {}, { state: 'done' }), moving(2)], none, null, run)?.progress).toBe(0);
      expect(activityProgress([episode(9, {}, { state: 'done' }), moving(2)], new Map([[2, live(2, 'copying', 1)]]), null, run)?.progress).toBe(
        1,
      );
    });

    it('a new run starts from zero and ignores files from an earlier run', () => {
      expect(activityProgress([episode(1, {}, { state: 'done' }), moving(5)], none, null, new Set())?.progress).toBe(0);
      expect(activityProgress([episode(1, {}, { state: 'done' }), moving(5)], none, null, new Set([5]))?.progress).toBe(0);
    });

    it('shows nothing for run files when nothing is moving', () => {
      const run = new Set([1, 2]);
      expect(activityProgress([episode(1, {}, { state: 'done' }), episode(2, {}, { state: 'ready' })], none, null, run)).toBeNull();
    });
  });
});
