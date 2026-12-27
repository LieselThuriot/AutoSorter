import { TestBed } from '@angular/core/testing';
import { ProcessingStatus, TreeNode } from '../../core/api/models';
import { episode, node, sampleRoots, subtitle } from '../../testing/fixtures';
import { QueueActions } from './queue-actions';
import { QueueTree } from './queue-tree';

describe('QueueTree', () => {
  let actions: Record<string, ReturnType<typeof vi.fn>>;

  async function setup() {
    actions = {
      remove: vi.fn(),
      rename: vi.fn(),
      openFile: vi.fn(),
      changeType: vi.fn(),
      retry: vi.fn(),
    };
    TestBed.configureTestingModule({ providers: [{ provide: QueueActions, useValue: actions }] });
    const fixture = TestBed.createComponent(QueueTree);
    fixture.componentRef.setInput('roots', sampleRoots());
    await fixture.whenStable();
    return { fixture, tree: fixture.componentInstance, el: fixture.nativeElement as HTMLElement };
  }

  const key = (k: string, mods: Partial<KeyboardEvent> = {}) => ({ key: k, ctrlKey: false, shiftKey: false, metaKey: false, ...mods });

  it('renders an ARIA tree with levels and expanded state', async () => {
    const { el } = await setup();
    const tree = el.querySelector('[role=tree]');
    expect(tree?.getAttribute('aria-multiselectable')).toBe('true');
    const items = el.querySelectorAll('[role=treeitem]');
    expect(items.length).toBe(6);
    expect(items[0].getAttribute('aria-level')).toBe('1');
    expect(items[0].getAttribute('aria-expanded')).toBe('true');
    expect(items[3].getAttribute('aria-level')).toBe('4');
    expect(items[3].hasAttribute('aria-expanded')).toBe(false);
    expect(items[0].getAttribute('tabindex')).toBe('0');
    expect(items[1].getAttribute('tabindex')).toBe('-1');
  });

  it('click, ctrl+click and shift+click update aria-selected', async () => {
    const { fixture, el } = await setup();
    const items = () => el.querySelectorAll<HTMLElement>('[role=treeitem]');
    items()[2].dispatchEvent(new MouseEvent('click', { bubbles: true }));
    items()[5].dispatchEvent(new MouseEvent('click', { bubbles: true, ctrlKey: true }));
    await fixture.whenStable();
    expect([...items()].map((i) => i.getAttribute('aria-selected'))).toEqual(['false', 'false', 'true', 'false', 'false', 'true']);
    items()[4].dispatchEvent(new MouseEvent('click', { bubbles: true, shiftKey: true }));
    await fixture.whenStable();
    expect(fixture.componentInstance.selectedItemIds()).toEqual([2, 3]);
  });

  it('arrow keys move and collapse/expand; collapse survives new snapshots', async () => {
    const { fixture, tree } = await setup();
    tree.handleKey(key('ArrowDown'));
    expect(tree.focusId()).toBe('tv:show:s01');
    tree.handleKey(key('ArrowLeft')); // collapse season
    expect(tree.rows().map((r) => r.node.id)).toEqual(['tv:show', 'tv:show:s01', 'item:3']);
    fixture.componentRef.setInput('roots', sampleRoots());
    await fixture.whenStable();
    expect(tree.rows().length).toBe(3);
    tree.handleKey(key('ArrowRight')); // expand
    expect(tree.rows().length).toBe(6);
    tree.handleKey(key('ArrowLeft')); // collapse again
    tree.handleKey(key('ArrowLeft')); // to parent
    expect(tree.focusId()).toBe('tv:show');
    tree.handleKey(key('End'));
    expect(tree.focusId()).toBe('item:3');
    tree.handleKey(key('ArrowUp', { shiftKey: true }));
    expect([...tree.selection().selected]).toEqual(['tv:show:s01', 'item:3']);
  });

  it('Space toggles, Ctrl+A selects all', async () => {
    const { tree } = await setup();
    tree.handleKey(key(' '));
    expect(tree.selection().selected.has('tv:show')).toBe(true);
    tree.handleKey(key(' '));
    expect(tree.selection().selected.has('tv:show')).toBe(false);
    tree.handleKey(key('a', { ctrlKey: true }));
    expect(tree.selection().selected.size).toBe(6);
  });

  it('Delete removes the selected nodes', async () => {
    const { tree } = await setup();
    tree.handleKey(key('End'));
    expect(tree.handleKey(key('Delete'))).toBe(true);
    expect(actions['remove']).toHaveBeenCalledWith([expect.objectContaining({ id: 'item:3' })]);
  });

  it('F2 renames only a single renamable selection', async () => {
    const { tree } = await setup();
    tree.handleKey(key('End')); // movie: canRename false
    tree.handleKey(key('F2'));
    expect(actions['rename']).not.toHaveBeenCalled();
    tree.handleKey(key('Home'));
    tree.handleKey(key('F2'));
    expect(actions['rename']).toHaveBeenCalledWith(expect.objectContaining({ id: 'tv:show' }));
    tree.handleKey(key('ArrowDown', { shiftKey: true }));
    actions['rename'].mockClear();
    tree.handleKey(key('F2'));
    expect(actions['rename']).not.toHaveBeenCalled();
  });

  it('shows a poster only on the anime series row, using the first descendant thumbnail', async () => {
    const { fixture, el } = await setup();
    const extras = (thumbnail: string | null) => ({ title: 'Anime', thumbnail, malId: null, anidbId: null, totalEpisodes: 2 });
    const ep = (id: number, thumbnail: string | null) =>
      episode(id, {
        kind: 'animeEpisode',
        item: {
          kind: { type: 'animeEpisode', show: 'Anime', episode: String(id) },
          animeInfo: null,
          extras: extras(thumbnail),
          hashes: null,
          droppedSubtitles: [],
          stem: `ep${id}`,
        },
      } as Partial<TreeNode>);
    const series = node('anime:show', 'animeShow', {
      label: 'Anime',
      itemIds: [7, 8, 9],
      children: [ep(7, null), ep(8, 'https://img/first.jpg'), ep(9, 'https://img/second.jpg')],
    });
    fixture.componentRef.setInput('roots', [series]);
    await fixture.whenStable();
    const rows = el.querySelectorAll<HTMLElement>('[role=treeitem]');
    expect(rows.length).toBe(4);
    const posters = el.querySelectorAll<HTMLImageElement>('img.poster');
    expect(posters.length).toBe(1);
    expect(rows[0].querySelector('img.poster')?.getAttribute('src')).toBe('https://img/first.jpg');
    expect(posters[0].getAttribute('referrerpolicy')).toBe('no-referrer');
    for (const r of [...rows].slice(1)) {
      expect(r.querySelector('img')).toBeNull();
      expect(r.querySelector('app-icon.kind-icon')).not.toBeNull();
    }
  });

  it('shows a poster on anime movie rows from their own thumbnail', async () => {
    const { fixture, el } = await setup();
    const movie = (id: number, kind: 'animeMovie' | 'movie', thumbnail: string | null) =>
      episode(id, {
        kind,
        item: {
          kind: { type: kind, title: `Movie ${id}` },
          animeInfo: null,
          extras: { title: `Movie ${id}`, thumbnail, malId: null, anidbId: null, totalEpisodes: 1 },
          hashes: null,
          droppedSubtitles: [],
          stem: `movie${id}`,
        },
      } as Partial<TreeNode>);
    fixture.componentRef.setInput('roots', [movie(1, 'animeMovie', 'https://img/movie.jpg'), movie(2, 'movie', 'https://img/other.jpg')]);
    await fixture.whenStable();
    const rows = el.querySelectorAll<HTMLElement>('[role=treeitem]');
    expect(rows.length).toBe(2);
    expect(rows[0].querySelector('img.poster')?.getAttribute('src')).toBe('https://img/movie.jpg');
    expect(rows[1].querySelector('img')).toBeNull();
  });

  it('opens the context menu at the focused row via Shift+F10', async () => {
    const { fixture, tree } = await setup();
    tree.handleKey(key('Home'));
    expect(tree.handleKey(key('F10', { shiftKey: true }))).toBe(true);
    await fixture.whenStable();
    const menu = document.querySelector('[role=menu]');
    expect(menu?.textContent).toContain('Rename');
    expect(menu?.textContent).toContain('Remove');
  });

  it('Enter and double-click open file nodes', async () => {
    const { fixture, tree, el } = await setup();
    tree.handleKey(key('End'));
    tree.handleKey(key('Enter'));
    expect(actions['openFile']).toHaveBeenCalledWith('C:\\in\\movie.mkv');
    el.querySelectorAll<HTMLElement>('[role=treeitem]')[0].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    await fixture.whenStable();
    expect(actions['openFile']).toHaveBeenCalledTimes(1);
  });

  it('opens the copy of a Done item and its subtitle, not the original', async () => {
    const { fixture, tree, el } = await setup();
    const copied = episode(4, { source: 'C:\\in\\ep4.mkv', destination: 'C:\\lib\\ep4.mkv' }, { state: 'done' });
    const copiedSub = { ...subtitle(4, 0), destination: 'C:\\lib\\ep4.0.srt' };
    const withSub = { ...copied, children: [copiedSub] };
    fixture.componentRef.setInput('roots', [withSub]);
    await fixture.whenStable();
    tree.handleKey(key('Home'));
    tree.handleKey(key('Enter'));
    expect(actions['openFile']).toHaveBeenLastCalledWith('C:\\lib\\ep4.mkv');
    tree.handleKey(key('ArrowDown'));
    tree.handleKey(key('Enter'));
    expect(actions['openFile']).toHaveBeenLastCalledWith('C:\\lib\\ep4.0.srt');
    el.querySelectorAll<HTMLElement>('[role=treeitem]')[0].dispatchEvent(new MouseEvent('dblclick', { bubbles: true }));
    expect(actions['openFile']).toHaveBeenLastCalledWith('C:\\lib\\ep4.mkv');
  });

  it('Escape clears a selection and is unhandled when nothing is selected', async () => {
    const { tree } = await setup();
    expect(tree.handleKey(key('Escape'))).toBe(false);
    tree.handleKey(key('End'));
    expect(tree.handleKey(key('Escape'))).toBe(true);
    expect(tree.selection().selected.size).toBe(0);
    expect(tree.focusId()).toBe('item:3');
  });

  it('clicking empty space clears the selection, clicking a row does not', async () => {
    const { fixture, el, tree } = await setup();
    el.querySelectorAll<HTMLElement>('[role=treeitem]')[2].click();
    await fixture.whenStable();
    expect(tree.selection().selected.size).toBe(1);
    el.querySelector<HTMLElement>('.tree')?.click();
    await fixture.whenStable();
    expect(tree.selection().selected.size).toBe(0);
  });

  it('group rows show aggregated hashing progress; media rows keep their own status', async () => {
    const { fixture, el } = await setup();
    const anime = (id: number, status: ProcessingStatus) => episode(id, { kind: 'animeEpisode' }, status);
    const series = node('anime:show', 'animeShow', {
      label: 'Anime',
      itemIds: [7, 8],
      children: [anime(7, { state: 'hashing', progress: 0.5 }), anime(8, { state: 'queued' })],
    });
    fixture.componentRef.setInput('roots', [series]);
    await fixture.whenStable();
    const rows = el.querySelectorAll<HTMLElement>('[role=treeitem]');
    expect(rows[0].querySelector('.status')?.textContent).toContain('Hashing');
    expect(rows[0].querySelector('.status')?.textContent).toContain('25%');
    expect(rows[1].querySelector('.status')?.textContent).toContain('Hashing');
    expect(rows[1].querySelector('.status')?.textContent).toContain('50%');
    expect(rows[2].querySelector('.status')?.textContent).toContain('Queued');
    expect(rows[2].querySelector('.status')?.textContent).not.toContain('%');
  });

  it('tvShow group shows Moving while its items move, using live progress', async () => {
    const { fixture, el } = await setup();
    const show = node('tv:show', 'tvShow', {
      label: 'Show',
      itemIds: [1, 2],
      children: [episode(1, {}, { state: 'moving' }), episode(2, {}, { state: 'moving' })],
    });
    fixture.componentRef.setInput('roots', [show]);
    fixture.componentRef.setInput('progress', new Map([[1, { id: 1, phase: 'copying', progress: 0.6 }]]));
    await fixture.whenStable();
    const status = el.querySelector('[role=treeitem] .status')?.textContent ?? '';
    expect(status).toContain('Copying');
    expect(status).toContain('30%');
  });

  it('anime show group shows MyList progress while its items are being added', async () => {
    const { fixture, el } = await setup();
    const anime = (id: number) => episode(id, { kind: 'animeEpisode' });
    const series = node('anime:show', 'animeShow', { label: 'Anime', itemIds: [7, 8, 9], children: [anime(7), anime(8), anime(9)] });
    fixture.componentRef.setInput('roots', [series]);
    fixture.componentRef.setInput('mylistRun', { ids: new Set([7, 8, 9]), done: new Set([7]) });
    await fixture.whenStable();
    const status = el.querySelector('[role=treeitem] .status')?.textContent ?? '';
    expect(status).toContain('MyList');
    expect(status).toContain('33%');
  });

  it('group row holds progress while a run file finishes', async () => {
    const { fixture, el } = await setup();
    const show = (children: TreeNode[]) => node('tv:show', 'tvShow', { label: 'Show', itemIds: [1, 2, 3, 4], children });
    const moving = (id: number) => episode(id, {}, { state: 'moving' });
    const runIds = new Set([1, 2, 3, 4]);
    fixture.componentRef.setInput('roots', [show([moving(1), moving(2), moving(3), moving(4)])]);
    fixture.componentRef.setInput('runIds', runIds);
    fixture.componentRef.setInput('progress', new Map([[1, { id: 1, phase: 'copying', progress: 1 }]]));
    await fixture.whenStable();
    expect(el.querySelector('[role=treeitem] .status')?.textContent).toContain('25%');

    fixture.componentRef.setInput('roots', [show([episode(1, {}, { state: 'done' }), moving(2), moving(3), moving(4)])]);
    fixture.componentRef.setInput('progress', new Map());
    await fixture.whenStable();
    const status = el.querySelector('[role=treeitem] .status')?.textContent ?? '';
    expect(status).toContain('Moving');
    expect(status).toContain('25%');
  });

  it('group row ignores files that are not part of the run', async () => {
    const { fixture, el } = await setup();
    const show = node('tv:show', 'tvShow', {
      label: 'Show',
      itemIds: [1, 2],
      children: [episode(1, {}, { state: 'done' }), episode(2, {}, { state: 'moving' })],
    });
    fixture.componentRef.setInput('roots', [show]);
    fixture.componentRef.setInput('runIds', new Set([2]));
    await fixture.whenStable();
    expect(el.querySelector('[role=treeitem] .status')?.textContent).toContain('0%');
  });
});
