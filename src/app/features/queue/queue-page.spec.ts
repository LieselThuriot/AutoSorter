import { TestBed } from '@angular/core/testing';
import { FakeTauri } from '../../testing/fake-tauri';
import { episode, snapshot } from '../../testing/fixtures';
import { TAURI } from '../../core/api/tauri-platform';
import { ItemId, ProcessingStatus, TreeNode } from '../../core/api/models';
import { EventsService } from '../../core/events.service';
import { QueueActions } from './queue-actions';
import { QueuePage } from './queue-page';
import { MyListState } from './tree-model';

describe('QueuePage selection', () => {
  it('clears the selection from the toolbar button', async () => {
    const fake = new FakeTauri();
    fake.responses['get_tree'] = () => snapshot();
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: fake },
        { provide: QueueActions, useValue: { addPaths: vi.fn(), addFiles: vi.fn(), addFolders: vi.fn(), mylistRun: () => null } },
      ],
    });
    const fixture = TestBed.createComponent(QueuePage);
    const el = fixture.nativeElement as HTMLElement;
    TestBed.inject(EventsService).setTree(snapshot());
    await fixture.whenStable();
    expect(el.querySelector('button[aria-label="Clear selection"]')).toBeNull();

    el.querySelector<HTMLElement>('[role=treeitem]')?.click();
    await fixture.whenStable();
    expect(el.querySelector('.selection-count')?.textContent).toContain('1 selected');

    el.querySelector<HTMLButtonElement>('button[aria-label="Clear selection"]')?.click();
    await fixture.whenStable();
    expect(fixture.componentInstance.selection().selected.size).toBe(0);
    expect(el.querySelector('button[aria-label="Clear selection"]')).toBeNull();
  });
});

describe('QueuePage drag & drop', () => {
  it('shows the overlay while dragging and adds all dropped paths as one batch', async () => {
    const fake = new FakeTauri();
    const actions = { addPaths: vi.fn(), addFiles: vi.fn(), addFolders: vi.fn(), mylistRun: () => null };
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: fake },
        { provide: QueueActions, useValue: actions },
      ],
    });
    const fixture = TestBed.createComponent(QueuePage);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    expect(el.textContent).toContain('Drop files or folders here');
    expect(fake.dragDropHandler).not.toBeNull();

    fake.dragDropHandler?.({ type: 'enter', paths: ['C:\\a'] });
    await fixture.whenStable();
    expect(el.querySelector('.drop-overlay')).not.toBeNull();
    fake.dragDropHandler?.({ type: 'leave' });
    await fixture.whenStable();
    expect(el.querySelector('.drop-overlay')).toBeNull();

    fake.dragDropHandler?.({ type: 'over' });
    fake.dragDropHandler?.({ type: 'drop', paths: ['C:\\folder', 'C:\\file.mkv'] });
    await fixture.whenStable();
    expect(el.querySelector('.drop-overlay')).toBeNull();
    expect(actions.addPaths).toHaveBeenCalledExactlyOnceWith(['C:\\folder', 'C:\\file.mkv']);

    fixture.destroy();
    expect(fake.dragDropHandler).toBeNull();
    expect(TestBed.inject(EventsService)).toBeTruthy();
  });
});

describe('QueuePage activity indicator', () => {
  async function setup(roots: TreeNode[], mylist: MyListState | null = null) {
    const fake = new FakeTauri();
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: fake },
        { provide: QueueActions, useValue: { addPaths: vi.fn(), addFiles: vi.fn(), addFolders: vi.fn(), mylistRun: () => mylist } },
      ],
    });
    const fixture = TestBed.createComponent(QueuePage);
    TestBed.inject(EventsService).setTree(snapshot(roots));
    await fixture.whenStable();
    return { fixture, el: fixture.nativeElement as HTMLElement, events: TestBed.inject(EventsService) };
  }

  const item = (id: ItemId, status: ProcessingStatus) => episode(id, {}, status);

  it('shows hashing progress across items', async () => {
    const { el } = await setup([item(1, { state: 'hashing', progress: 0.5 }), item(2, { state: 'ready' })]);
    expect(el.querySelector('.activity')?.textContent).toContain('Hashing 75%');
    expect(el.querySelector('.activity ui-progress')?.getAttribute('aria-label')).toBe('Hashing progress');
  });

  it('shows moving progress from live copy updates', async () => {
    const { fixture, el, events } = await setup([item(1, { state: 'moving' }), item(2, { state: 'moving' })]);
    expect(el.querySelector('.activity')?.textContent).toContain('Moving 0%');

    events.progress.set(new Map([[1, { id: 1, phase: 'copying', progress: 0.5 }]]));
    await fixture.whenStable();
    expect(el.querySelector('.activity')?.textContent).toContain('Copying 25%');
  });

  it('shows MyList progress during a run', async () => {
    const mylist = { ids: new Set<ItemId>([1, 2, 3, 4]), done: new Set<ItemId>([1]) };
    const { el } = await setup(
      [item(1, { state: 'ready' }), item(2, { state: 'ready' }), item(3, { state: 'ready' }), item(4, { state: 'ready' })],
      mylist,
    );
    expect(el.querySelector('.activity')?.textContent).toContain('MyList 25%');
  });

  it('is absent when idle', async () => {
    const { el } = await setup([item(1, { state: 'ready' })]);
    expect(el.querySelector('.activity')).toBeNull();
  });

  it('holds the bar when a file finishes and resets for the next run', async () => {
    const { fixture, el, events } = await setup([1, 2, 3, 4].map((id) => item(id, { state: 'moving' })));
    expect(el.querySelector('.activity')?.textContent).toContain('Moving 0%');

    events.setTree(snapshot([item(1, { state: 'done' }), item(2, { state: 'moving' }), item(3, { state: 'moving' }), item(4, { state: 'moving' })]));
    await fixture.whenStable();
    expect(el.querySelector('.activity')?.textContent).toContain('Moving 25%');

    events.setTree(snapshot([item(1, { state: 'done' }), item(2, { state: 'done' }), item(3, { state: 'moving' }), item(4, { state: 'moving' })]));
    events.progress.set(new Map([[3, { id: 3, phase: 'copying', progress: 0.5 }]]));
    await fixture.whenStable();
    expect(el.querySelector('.activity')?.textContent).toContain('Copying 63%');

    events.setTree(snapshot([item(1, { state: 'done' }), item(2, { state: 'done' }), item(3, { state: 'done' }), item(4, { state: 'done' })]));
    await fixture.whenStable();
    expect(el.querySelector('.activity')).toBeNull();

    events.setTree(snapshot([item(1, { state: 'done' }), item(5, { state: 'moving' })]));
    await fixture.whenStable();
    expect(el.querySelector('.activity')?.textContent).toContain('Moving 0%');
  });
});
