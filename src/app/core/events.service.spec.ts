import { TestBed } from '@angular/core/testing';
import { UiToast } from '../shared/ui';
import { FakeTauri } from '../testing/fake-tauri';
import { episode, snapshot } from '../testing/fixtures';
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
});
