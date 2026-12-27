import { TestBed } from '@angular/core/testing';
import { UiToast } from '../shared/ui';
import { FakeTauri } from '../testing/fake-tauri';
import { episode, snapshot, subtitle } from '../testing/fixtures';
import { ItemId } from './api/models';
import { TAURI } from './api/tauri-platform';
import { EventsService } from './events.service';

describe('EventsService', () => {
  let fake: FakeTauri;
  let service: EventsService;
  let toast: { show: ReturnType<typeof vi.fn> };

  beforeEach(async () => {
    fake = new FakeTauri();
    fake.responses['get_tree'] = () => snapshot([]);
    toast = { show: vi.fn() };
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: fake },
        { provide: UiToast, useValue: toast },
      ],
    });
    service = TestBed.inject(EventsService);
    await service.start();
  });

  it('loads the initial tree and follows tree-changed', () => {
    expect(service.tree()?.roots).toEqual([]);
    const s = snapshot();
    fake.emit('tree-changed', s);
    expect(service.tree()).toBe(s);
  });

  it('tracks per-item progress and drops it once the item is no longer busy', () => {
    fake.emit('tree-changed', snapshot([episode(1, {}, { state: 'hashing', progress: 0 })]));
    fake.emit('item-progress', { id: 1, phase: 'hashing', progress: 0.5 });
    expect(service.progress().get(1)?.progress).toBe(0.5);
    fake.emit('tree-changed', snapshot([episode(1)]));
    expect(service.progress().has(1)).toBe(false);
  });

  it('maps status events to signals', () => {
    fake.emit('apply-progress', { done: 1, total: 2, current: 'x' });
    fake.emit('mal-status', { enabled: true, connected: true, loggingIn: false });
    fake.emit('offline-db-status', { state: 'ready', entries: 5, message: null, path: null });
    fake.emit('anidb-login-required', { reason: 'authFailed', message: 'bad' });
    expect(service.applyProgress()?.done).toBe(1);
    expect(service.malStatus()?.connected).toBe(true);
    expect(service.offlineDbStatus()?.entries).toBe(5);
    expect(service.loginRequired()?.reason).toBe('authFailed');

    fake.emit('anidb-status', { enabled: true, username: 'u', state: 'loggedIn', message: null, passwordAvailable: true });
    expect(service.anidbStatus()?.state).toBe('loggedIn');
    expect(service.loginRequired()).toBeNull();
  });

  it('shows notifications as toasts', () => {
    fake.emit('notification', { level: 'error', message: 'Boom' });
    expect(toast.show).toHaveBeenCalledWith('Boom', expect.objectContaining({ action: 'Dismiss', tone: 'danger', duration: 0 }));
  });

  it('unlistens everything on stop', () => {
    service.stop();
    expect(fake.unlistened.length).toBe(8);
    fake.emit('tree-changed', snapshot());
    expect(service.tree()?.roots).toEqual([]);
  });

  it('keeps run ids for the whole copy/move run and clears them when nothing moves', () => {
    const moving = (id: ItemId) => episode(id, {}, { state: 'moving' });
    expect(service.runIds().size).toBe(0);

    fake.emit('tree-changed', snapshot([moving(1), moving(2), episode(3, {}, { state: 'ready' })]));
    expect([...service.runIds()]).toEqual([1, 2]);

    fake.emit('tree-changed', snapshot([episode(1, {}, { state: 'done' }), moving(2), episode(3, {}, { state: 'ready' })]));
    expect([...service.runIds()]).toEqual([1, 2]);

    const before = service.runIds();
    fake.emit('tree-changed', snapshot([episode(1, {}, { state: 'done' }), moving(2), episode(3, {}, { state: 'ready' })], true));
    expect(service.runIds()).toBe(before);

    fake.emit('tree-changed', snapshot([episode(1, {}, { state: 'done' }), episode(2, {}, { state: 'failed', error: 'x' })]));
    expect(service.runIds().size).toBe(0);

    fake.emit('tree-changed', snapshot([moving(4), episode(1, {}, { state: 'done' })]));
    expect([...service.runIds()]).toEqual([4]);
  });

  it('ignores subtitles and items outside a run', () => {
    fake.emit('tree-changed', snapshot([episode(1, { children: [subtitle(1, 0)] }, { state: 'moving' })]));
    expect([...service.runIds()]).toEqual([1]);
  });
});
