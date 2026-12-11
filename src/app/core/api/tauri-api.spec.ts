import { TestBed } from '@angular/core/testing';
import { FakeTauri } from '../../testing/fake-tauri';
import { TauriApi } from './tauri-api';
import { TAURI } from './tauri-platform';

describe('TauriApi', () => {
  let fake: FakeTauri;
  let api: TauriApi;

  beforeEach(() => {
    fake = new FakeTauri();
    TestBed.configureTestingModule({ providers: [{ provide: TAURI, useValue: fake }] });
    api = TestBed.inject(TauriApi);
  });

  it('passes camelCase args to the snake_case commands', async () => {
    await api.addPaths(['a', 'b']);
    await api.changeType([1, 2], 'tvEpisode', { show: 'X', season: 2, episode: '3' });
    await api.rename(4, 'Name', 'item');
    await api.detachSubtitle(5, 'C:\\s.srt');
    await api.apply();
    await api.apply([7]);
    await api.cancel();
    await api.anidbLogin('u', 'p', true);
    await api.mylistAdd([8], true);
    await api.saveSettings({ theme: 'dark' } as never);
    expect(fake.calls).toEqual([
      { command: 'add_paths', args: { paths: ['a', 'b'] } },
      { command: 'change_type', args: { ids: [1, 2], target: 'tvEpisode', params: { show: 'X', season: 2, episode: '3' } } },
      { command: 'rename', args: { id: 4, name: 'Name', scope: 'item' } },
      { command: 'detach_subtitle', args: { id: 5, subtitlePath: 'C:\\s.srt' } },
      { command: 'apply', args: { ids: null } },
      { command: 'apply', args: { ids: [7] } },
      { command: 'cancel', args: { ids: null } },
      { command: 'anidb_login', args: { username: 'u', password: 'p', remember: true } },
      { command: 'mylist_add', args: { ids: [8], watched: true } },
      { command: 'save_settings', args: { settings: { theme: 'dark' } } },
    ]);
  });

  it('covers argument-less commands', async () => {
    await Promise.all([
      api.ping(),
      api.clearDone(),
      api.getTree(),
      api.previewPlan(),
      api.getSettings(),
      api.anidbLogout(),
      api.anidbStatus(),
      api.malLogin(),
      api.malCancelLogin(),
      api.malLogout(),
      api.malStatus(),
      api.credentialsStatus(),
      api.offlineDbStatus(),
      api.updateOfflineDb(),
    ]);
    expect(fake.commands()).toEqual([
      'ping',
      'clear_done',
      'get_tree',
      'preview_plan',
      'get_settings',
      'anidb_logout',
      'anidb_status',
      'mal_login',
      'mal_cancel_login',
      'mal_logout',
      'mal_status',
      'credentials_status',
      'offline_db_status',
      'update_offline_db',
    ]);
  });

  it('returns results and propagates CommandError rejections', async () => {
    fake.responses['ping'] = () => 'pong';
    fake.responses['rename'] = () => Promise.reject({ code: 'notRenamable', message: 'nope' });
    await expect(api.ping()).resolves.toBe('pong');
    await expect(api.rename(1, 'x', 'group')).rejects.toEqual({ code: 'notRenamable', message: 'nope' });
  });
});
