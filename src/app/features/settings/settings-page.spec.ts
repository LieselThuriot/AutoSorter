import { TestBed } from '@angular/core/testing';
import { provideRouter } from '@angular/router';
import { Settings } from '../../core/api/models';
import { TAURI } from '../../core/api/tauri-platform';
import { EventsService } from '../../core/events.service';
import { UiToast } from '../../shared/ui';
import { FakeTauri } from '../../testing/fake-tauri';
import { SettingsPage } from './settings-page';
import { isAbsolutePath, partitionFieldErrors, toModel, toSettings, unknownLanguages } from './settings-model';

const settings: Settings = {
  tvPath: 'C:\\TV',
  moviesPath: null,
  animePath: null,
  animeMoviesPath: null,
  copyFiles: false,
  searchSimilarFolders: true,
  threads: 4,
  preferredSubtitleLanguages: ['en'],
  subtitleDuplicateSelection: 'none',
  anidbEnabled: false,
  anidbAutoAddToMylist: false,
  anidbAutoAddAfterLookup: false,
  anidbSetAsWatched: false,
  anidbMylistState: 'internal',
  anidbClientName: 'anidbmini',
  anidbClientVersion: 1,
  anidbServer: 'api.anidb.net',
  anidbPort: 9000,
  anidbLocalPort: 9001,
  anidbUsername: null,
  malEnabled: false,
  offlineDbAutoUpdate: true,
  theme: 'system',
};

describe('settings-model', () => {
  it('round-trips nullable paths through the form model', () => {
    const m = toModel(settings);
    expect(m.moviesPath).toBe('');
    expect(toSettings({ ...m, animePath: '  ' })).toEqual(settings);
  });

  it('validates paths and languages', () => {
    expect(isAbsolutePath('C:\\x')).toBe(true);
    expect(isAbsolutePath('\\\\nas\\x')).toBe(true);
    expect(isAbsolutePath('/mnt/x')).toBe(true);
    expect(isAbsolutePath('relative')).toBe(false);
    expect(unknownLanguages(['en', 'xx'])).toEqual(['xx']);
    expect(unknownLanguages(['en', 'und'])).toEqual([]);
  });

  it('partitions server field errors', () => {
    const r = partitionFieldErrors(
      [
        { field: 'threads', message: 'a' },
        { field: 'mystery', message: 'b' },
      ],
      new Set(['threads']),
    );
    expect(r.mapped.map((e) => e.field)).toEqual(['threads']);
    expect(r.unmapped.map((e) => e.field)).toEqual(['mystery']);
  });
});

describe('SettingsPage', () => {
  async function setup() {
    const fake = new FakeTauri();
    fake.responses['get_settings'] = () => settings;
    fake.responses['credentials_status'] = () => ({ keyringAvailable: false, anidbSaved: false, malConnected: false });
    const toast = { show: vi.fn() };
    TestBed.configureTestingModule({
      providers: [provideRouter([]), { provide: TAURI, useValue: fake }, { provide: UiToast, useValue: toast }],
    });
    const fixture = TestBed.createComponent(SettingsPage);
    const page = fixture.componentInstance;
    await page.load();
    await fixture.whenStable();
    return { fake, fixture, page, toast };
  }

  it('loads settings into the form', async () => {
    const { page } = await setup();
    expect(page.model().tvPath).toBe('C:\\TV');
    expect(page.loaded()).toBe(true);
  });

  it('blocks invalid input client-side and reveals the tab', async () => {
    const { page, fake } = await setup();
    page.model.update((m) => ({ ...m, threads: 20, anidbEnabled: true, anidbUsername: '' }));
    expect(page.f.threads().errors()[0]?.message).toBe('Must be between 1 and 16');
    expect(page.f.anidbUsername().errors()[0]?.message).toBe('Required when AniDB is enabled');
    page.model.update((m) => ({ ...m, tvPath: 'relative' }));
    expect(page.f.tvPath().errors()[0]?.message).toBe('Path must be absolute');
    expect(await page.save()).toBe(false);
    expect(fake.commands()).not.toContain('save_settings');
    expect(page.selectedTab()).toBe(0);
  });

  it('maps backend validation errors onto fields', async () => {
    const { page, fake, toast } = await setup();
    fake.responses['save_settings'] = () =>
      Promise.reject({
        code: 'validation',
        message: 'invalid settings',
        fields: [
          { field: 'anidbServer', message: 'Server unreachable' },
          { field: 'other', message: 'Odd' },
        ],
      });
    expect(await page.save()).toBe(false);
    expect(page.f.anidbServer().errors().map((e) => e.message)).toContain('Server unreachable');
    expect(page.selectedTab()).toBe(3);
    expect(toast.show).toHaveBeenCalledWith('other: Odd', expect.objectContaining({ tone: 'danger' }));
  });

  it('saves valid settings', async () => {
    const { page, fake } = await setup();
    fake.responses['save_settings'] = (args) => (args as { settings: Settings }).settings;
    page.model.update((m) => ({ ...m, copyFiles: true }));
    expect(await page.save()).toBe(true);
    const saved = fake.calls.find((c) => c.command === 'save_settings')?.args?.['settings'] as Settings;
    expect(saved.copyFiles).toBe(true);
    expect(saved.moviesPath).toBeNull();
  });

  it('manages languages and warns when the keyring is unavailable', async () => {
    const { page, fixture } = await setup();
    page.addLanguage('NL');
    page.addLanguage('nl');
    page.removeLanguage('en');
    expect(page.model().preferredSubtitleLanguages).toEqual(['nl']);
    page.addLanguage('und');
    expect(page.model().preferredSubtitleLanguages).toEqual(['nl', 'und']);
    expect(page.f.preferredSubtitleLanguages().errors()).toEqual([]);
    page.selectedTab.set(4);
    await fixture.whenStable();
    expect((fixture.nativeElement as HTMLElement).textContent).toContain("Credentials can't be saved on this system");
  });

  it('switches sections with arrow keys, Home and End in the sidebar', async () => {
    const { page, fixture } = await setup();
    const el = fixture.nativeElement as HTMLElement;
    const tabs = () => [...el.querySelectorAll<HTMLElement>('[role=tab]')];
    expect(tabs().map((t) => t.textContent?.trim())).toEqual(['Library', 'Behaviour', 'Subtitles', 'Anime', 'Accounts', 'Appearance']);
    expect(tabs()[0].getAttribute('aria-selected')).toBe('true');
    expect(tabs()[0].tabIndex).toBe(0);
    expect(tabs()[1].tabIndex).toBe(-1);
    const nav = () => el.querySelector<HTMLElement>('[role=tab][aria-selected=true]')!;
    const press = async (key: string) => {
      nav().dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true }));
      await fixture.whenStable();
    };
    await press('ArrowDown');
    expect(page.selectedTab()).toBe(1);
    expect(document.activeElement).toBe(tabs()[1]);
    expect(el.querySelector('.section-title')?.textContent).toBe('Behaviour');
    await press('ArrowUp');
    await press('ArrowUp');
    expect(page.selectedTab()).toBe(5);
    await press('Home');
    expect(page.selectedTab()).toBe(0);
    await press('End');
    expect(page.selectedTab()).toBe(5);
    expect(el.querySelector('[role=tabpanel]')?.getAttribute('aria-labelledby')).toBe('settings-tab-appearance');
  });

  it('shows the save bar only when there are unsaved changes, and keeps edits across sections', async () => {
    const { page, fixture } = await setup();
    const el = fixture.nativeElement as HTMLElement;
    expect(el.querySelector('.save-bar')).toBeNull();
    page.f.copyFiles().value.set(true);
    page.f.copyFiles().markAsDirty();
    page.selectSection(3);
    await fixture.whenStable();
    page.selectSection(1);
    await fixture.whenStable();
    expect(page.model().copyFiles).toBe(true);
    expect(el.querySelector('.save-bar')?.textContent).toContain('Unsaved changes');
    page.cancel();
    await fixture.whenStable();
    expect(page.model().copyFiles).toBe(false);
    expect(el.querySelector('.save-bar')).toBeNull();
  });

  it('shows the offline database download status and disables updating meanwhile', async () => {
    const { page, fixture } = await setup();
    TestBed.inject(EventsService).offlineDbStatus.set({ state: 'downloading', entries: 0, message: null, path: null });
    page.selectSection(3);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    expect(el.querySelector('.offline-status')?.textContent?.trim()).toBe('Downloading…');
    const update = [...el.querySelectorAll('button')].find((b) => b.textContent?.includes('Update now'));
    expect(update?.disabled).toBe(true);
    TestBed.inject(EventsService).offlineDbStatus.set({ state: 'error', entries: 0, message: 'offline', path: null });
    await fixture.whenStable();
    expect(el.querySelector('.offline-status')?.textContent?.trim()).toBe('Error');
    expect(el.textContent).toContain('offline');
    expect(update?.disabled).toBe(false);
  });

  it('shows account status badges', async () => {
    const { page, fixture } = await setup();
    page.selectSection(4);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    const badge = (card: string) => el.querySelector(`.${card} .account-status`)?.textContent?.trim();
    expect(badge('account-anidb')).toBe('Not connected');
    expect(badge('account-mal')).toBe('Not connected');
    TestBed.inject(EventsService).malStatus.set({ enabled: true, connected: true, loggingIn: false });
    TestBed.inject(EventsService).setAniDbStatus({ enabled: true, username: 'me', state: 'loggedIn', message: null, passwordAvailable: true });
    await fixture.whenStable();
    expect(badge('account-anidb')).toBe('Logged in');
    expect(badge('account-mal')).toBe('Connected');
    expect(el.querySelector('.account-mal ui-badge')?.className).toContain('ui-badge--success');
  });

  it('shows Ready with a compact summary, and expands the form on Change account', async () => {
    const { page, fixture } = await setup();
    page.selectSection(4);
    TestBed.inject(EventsService).setAniDbStatus({ enabled: true, username: 'me', state: 'ready', message: null, passwordAvailable: true });
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    const card = () => el.querySelector('.account-anidb') as HTMLElement;
    const button = (label: string) => [...card().querySelectorAll('button')].find((b) => b.textContent?.trim() === label);
    expect(card().querySelector('.account-status')?.textContent?.trim()).toBe('Ready');
    expect(card().textContent).toContain('Signs in automatically when needed');
    expect(card().querySelector('.account-summary')?.textContent).toContain('me');
    expect(card().querySelector('input[autocomplete=username]')).toBeNull();

    button('Change account')?.click();
    await fixture.whenStable();
    expect(card().querySelector('.account-summary')).toBeNull();
    const username = card().querySelector('input[autocomplete=username]');
    expect(username).not.toBeNull();
    expect(document.activeElement).toBe(username);
    expect(button('Log out')?.disabled).toBe(false);

    button('Cancel')?.click();
    await fixture.whenStable();
    expect(card().querySelector('.account-summary')).not.toBeNull();
    expect(card().querySelector('input[autocomplete=username]')).toBeNull();
  });

  it('logs out from the compact summary', async () => {
    const { page, fixture, fake } = await setup();
    fake.responses['anidb_logout'] = () => ({ enabled: true, username: 'me', state: 'loggedOut', message: null, passwordAvailable: false });
    page.selectSection(4);
    TestBed.inject(EventsService).setAniDbStatus({ enabled: true, username: 'me', state: 'loggedIn', message: null, passwordAvailable: true });
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    const logout = [...el.querySelectorAll<HTMLButtonElement>('.account-summary button')].find((b) => b.textContent?.trim() === 'Log out');
    logout?.click();
    await fixture.whenStable();
    expect(fake.commands()).toContain('anidb_logout');
  });
});
