import { afterNextRender, Component, computed, ElementRef, inject, Injector, signal, viewChild } from '@angular/core';
import { form, FormField, max, min, required, submit, validate, ValidationError } from '@angular/forms/signals';
import {
  AnimeState,
  CredentialsStatus,
  errorMessage,
  isCommandError,
  OfflineDbStatus,
  Settings,
  SubtitleDuplicateSelection,
  Theme,
} from '../../core/api/models';
import { TauriApi } from '../../core/api/tauri-api';
import { TAURI } from '../../core/api/tauri-platform';
import { EventsService } from '../../core/events.service';
import { SettingsService } from '../../core/settings.service';
import { Icon } from '../../shared/icon';
import {
  UiBadge,
  UiBadgeTone,
  UiButton,
  UiCard,
  UiCardActions,
  UiField,
  UiInput,
  UiOption,
  UiSelect,
  UiSwitch,
  UiTagInput,
  UiToast,
  UiTooltip,
} from '../../shared/ui';
import { LANGUAGES } from './languages';
import {
  FIELD_TABS,
  isAbsolutePath,
  PATH_FIELDS,
  PathField,
  partitionFieldErrors,
  SettingsModel,
  toModel,
  toSettings,
  unknownLanguages,
} from './settings-model';

const blank = (v: string) => v.trim() === '';

const DEFAULTS: Settings = {
  tvPath: null,
  moviesPath: null,
  animePath: null,
  animeMoviesPath: null,
  copyFiles: false,
  searchSimilarFolders: false,
  threads: 1,
  preferredSubtitleLanguages: [],
  subtitleDuplicateSelection: 'none',
  anidbEnabled: false,
  anidbAutoAddToMylist: true,
  anidbAutoAddAfterLookup: false,
  anidbSetAsWatched: true,
  anidbMylistState: 'internal',
  anidbClientName: 'anidbmini',
  anidbClientVersion: 1,
  anidbServer: 'api.anidb.net',
  anidbPort: 9000,
  anidbLocalPort: 9001,
  anidbUsername: null,
  malEnabled: true,
  offlineDbAutoUpdate: true,
  theme: 'system',
};

export interface SettingsSection {
  id: string;
  label: string;
  description: string;
}

/** Sidebar sections; indices match `FIELD_TABS`. */
export const SECTIONS: readonly SettingsSection[] = [
  { id: 'library', label: 'Library', description: 'Where sorted files go. Leave a folder empty to skip that type.' },
  { id: 'behaviour', label: 'Behaviour', description: 'How files are moved and hashed.' },
  { id: 'subtitles', label: 'Subtitles', description: 'Which subtitle files are kept alongside your media.' },
  { id: 'anime', label: 'Anime', description: 'AniDB lookups, MyList updates and the offline anime database.' },
  { id: 'accounts', label: 'Accounts', description: 'Sign in to AniDB and MyAnimeList.' },
  { id: 'appearance', label: 'Appearance', description: 'How the app looks.' },
];

export interface OfflineDbView {
  label: string;
  tone: UiBadgeTone;
  busy: boolean;
}

export function offlineDbView(db: OfflineDbStatus | null | undefined): OfflineDbView {
  switch (db?.state) {
    case 'ready':
      return { label: 'Ready', tone: 'success', busy: false };
    case 'loading':
      return { label: 'Loading…', tone: 'accent', busy: true };
    case 'downloading':
      return { label: 'Downloading…', tone: 'accent', busy: true };
    case 'error':
      return { label: 'Error', tone: 'danger', busy: false };
    case 'notLoaded':
      return { label: 'Not loaded', tone: 'neutral', busy: false };
    default:
      return { label: 'Status unknown', tone: 'neutral', busy: false };
  }
}

@Component({
  selector: 'app-settings-page',
  imports: [
    FormField,
    Icon,
    UiBadge,
    UiButton,
    UiCard,
    UiCardActions,
    UiField,
    UiInput,
    UiSelect,
    UiSwitch,
    UiTagInput,
    UiTooltip,
  ],
  templateUrl: './settings-page.html',
  styleUrl: './settings-page.scss',
})
export class SettingsPage {
  private readonly api = inject(TauriApi);
  private readonly tauri = inject(TAURI);
  private readonly settingsService = inject(SettingsService);
  protected readonly events = inject(EventsService);
  private readonly toast = inject(UiToast);

  readonly loaded = signal(false);
  readonly saving = signal(false);
  /** Index of the active sidebar section. */
  readonly selectedTab = signal(0);
  protected readonly sections = SECTIONS;
  protected readonly section = computed(() => SECTIONS[this.selectedTab()]);

  /** Last loaded/saved settings, restored by "Cancel". */
  private savedModel: SettingsModel = toModel(DEFAULTS);
  readonly model = signal<SettingsModel>(toModel(DEFAULTS));
  readonly f = form(this.model, (p) => {
    for (const key of PATH_FIELDS) {
      validate(p[key], ({ value }) =>
        blank(value()) || isAbsolutePath(value().trim()) ? undefined : { kind: 'absolute', message: 'Path must be absolute' },
      );
    }
    required(p.threads, { message: 'Required' });
    min(p.threads, 1, { message: 'Must be between 1 and 16' });
    max(p.threads, 16, { message: 'Must be between 1 and 16' });
    validate(p.preferredSubtitleLanguages, ({ value }) => {
      const bad = unknownLanguages(value());
      return bad.length ? { kind: 'language', message: `Unknown language code: ${bad.join(', ')}` } : undefined;
    });
    validate(p.anidbClientName, ({ value }) => (blank(value()) ? { kind: 'required', message: 'Must not be empty' } : undefined));
    validate(p.anidbServer, ({ value }) => (blank(value()) ? { kind: 'required', message: 'Must not be empty' } : undefined));
    required(p.anidbClientVersion, { message: 'Required' });
    min(p.anidbClientVersion, 0, { message: 'Must be 0 or higher' });
    for (const port of [p.anidbPort, p.anidbLocalPort]) {
      required(port, { message: 'Required' });
      min(port, 1, { message: 'Must be between 1 and 65535' });
      max(port, 65535, { message: 'Must be between 1 and 65535' });
    }
    validate(p.anidbUsername, ({ value, valueOf }) =>
      valueOf(p.anidbEnabled) && blank(value()) ? { kind: 'required', message: 'Required when AniDB is enabled' } : undefined,
    );
  });
  /** Unsaved edits exist (drives the sticky save bar). */
  readonly dirty = computed(() => this.f().dirty());

  protected readonly pathFields: { key: PathField; label: string }[] = [
    { key: 'tvPath', label: 'TV shows folder' },
    { key: 'moviesPath', label: 'Movies folder' },
    { key: 'animePath', label: 'Anime folder' },
    { key: 'animeMoviesPath', label: 'Anime movies folder' },
  ];
  protected readonly mylistStates: UiOption<AnimeState>[] = [
    { value: 'unknown', label: 'Unknown' },
    { value: 'internal', label: 'Internal storage (HDD)' },
    { value: 'external', label: 'External storage (CD/DVD/…)' },
    { value: 'deleted', label: 'Deleted' },
    { value: 'remote', label: 'Remote storage (NAS/cloud)' },
  ];
  protected readonly duplicateOptions: UiOption<SubtitleDuplicateSelection>[] = [
    { value: 'none', label: 'Keep all' },
    { value: 'largest', label: 'Keep the largest' },
    { value: 'smallest', label: 'Keep the smallest' },
  ];
  protected readonly themeOptions: UiOption<Theme>[] = [
    { value: 'system', label: 'System' },
    { value: 'light', label: 'Light' },
    { value: 'dark', label: 'Dark' },
  ];
  protected readonly languageOptions: UiOption[] = LANGUAGES.map((l) => ({ value: l.code, label: `${l.name} (${l.code})` }));

  // Accounts
  readonly anidbPassword = signal('');
  /** Account-only options, not part of the saved settings. */
  readonly accountModel = signal({ remember: true });
  readonly accountForm = form(this.accountModel);
  readonly anidbRemember = computed(() => this.accountModel().remember);
  readonly anidbBusy = signal(false);
  readonly anidbError = signal<string | null>(null);
  /** Shows the login form while signed in, after "Change account". */
  readonly anidbEditing = signal(false);
  private readonly anidbUsernameInput = viewChild<ElementRef<HTMLInputElement>>('anidbUsernameInput');
  private readonly injector = inject(Injector);
  readonly credentials = signal<CredentialsStatus | null>(null);
  protected readonly anidb = this.events.anidbStatus;
  protected readonly anidbSignedIn = computed(() => {
    const state = this.anidb()?.state;
    return state === 'ready' || state === 'loggedIn';
  });
  protected readonly mal = this.events.malStatus;
  protected readonly offlineDb = this.events.offlineDbStatus;
  readonly offlineBusy = signal(false);
  protected readonly offlineView = computed(() => offlineDbView(this.offlineDb()));

  protected readonly anidbBadge = computed<{ label: string; tone: UiBadgeTone }>(() => {
    switch (this.anidb()?.state) {
      case 'loggedIn':
        return { label: 'Logged in', tone: 'success' };
      case 'ready':
        return { label: 'Ready', tone: 'accent' };
      case 'loggingIn':
        return { label: 'Logging in…', tone: 'accent' };
      case 'loginRequired':
        return { label: 'Login required', tone: 'warn' };
      case 'disabled':
        return { label: 'Disabled', tone: 'neutral' };
      default:
        return { label: 'Not connected', tone: 'neutral' };
    }
  });
  protected readonly malBadge = computed<{ label: string; tone: UiBadgeTone }>(() => {
    const m = this.mal();
    if (m?.loggingIn) return { label: 'Connecting…', tone: 'accent' };
    if (m?.connected) return { label: 'Connected', tone: 'success' };
    return { label: 'Not connected', tone: 'neutral' };
  });

  constructor() {
    void this.load();
  }

  async load(): Promise<void> {
    try {
      const s = await this.settingsService.load();
      this.applySaved(toModel(s));
      this.loaded.set(true);
    } catch (e) {
      this.toast.show(`Could not load settings: ${errorMessage(e)}`, { tone: 'danger', duration: 0 });
    }
    const [anidb, mal, creds, offline] = await Promise.allSettled([
      this.api.anidbStatus(),
      this.api.malStatus(),
      this.api.credentialsStatus(),
      this.api.offlineDbStatus(),
    ]);
    if (anidb.status === 'fulfilled' && anidb.value) this.events.setAniDbStatus(anidb.value);
    if (mal.status === 'fulfilled' && mal.value) this.events.malStatus.set(mal.value);
    if (creds.status === 'fulfilled' && creds.value) this.credentials.set(creds.value);
    if (offline.status === 'fulfilled' && offline.value) this.events.offlineDbStatus.set(offline.value);
  }

  private applySaved(m: SettingsModel): void {
    this.savedModel = m;
    this.model.set(m);
    this.f().reset();
  }

  save(event?: Event): Promise<boolean> {
    event?.preventDefault();
    return submit(this.f, {
      action: async () => {
        this.saving.set(true);
        try {
          const saved = await this.settingsService.save(toSettings(this.model()));
          this.applySaved(toModel(saved));
          this.toast.show('Settings saved', { tone: 'success', duration: 3000 });
          return undefined;
        } catch (e) {
          return this.mapServerError(e);
        } finally {
          this.saving.set(false);
        }
      },
      onInvalid: () => this.revealFirstError(),
    });
  }

  /** Maps backend validation errors onto fields; anything else becomes a toast. */
  private mapServerError(e: unknown): ValidationError.WithFieldTree[] | undefined {
    if (!isCommandError(e) || e.code !== 'validation' || !e.fields?.length) {
      this.toast.show(`Could not save settings: ${errorMessage(e)}`, { tone: 'danger', duration: 0 });
      return undefined;
    }
    const known = new Set(Object.keys(this.model()));
    const { mapped, unmapped } = partitionFieldErrors(e.fields, known);
    if (unmapped.length) {
      this.toast.show(unmapped.map((u) => `${u.field}: ${u.message}`).join('; '), { tone: 'danger', duration: 0 });
    }
    const first = mapped[0];
    if (first) this.selectedTab.set(FIELD_TABS[first.field] ?? 0);
    const fields = this.f as unknown as Record<string, ValidationError.WithFieldTree['fieldTree']>;
    return mapped.map((m) => ({ kind: 'server', message: m.message, fieldTree: fields[m.field] }));
  }

  private revealFirstError(): void {
    const errors = this.f().errorSummary();
    const fields = this.f as unknown as Record<string, unknown>;
    const tabs = errors
      .map((err) => Object.keys(fields).find((k) => fields[k] === err.fieldTree))
      .map((k) => (k === undefined ? undefined : FIELD_TABS[k]))
      .filter((t): t is number => t !== undefined);
    if (tabs.length) this.selectedTab.set(Math.min(...tabs));
  }

  /** Discards unsaved edits. */
  cancel(): void {
    this.model.set(this.savedModel);
    this.f().reset();
  }

  // --- sidebar ---

  selectSection(index: number, focus = false): void {
    const i = (index + SECTIONS.length) % SECTIONS.length;
    this.selectedTab.set(i);
    if (focus) document.getElementById(`settings-tab-${SECTIONS[i].id}`)?.focus();
  }

  onNavKeydown(event: KeyboardEvent): void {
    const i = this.selectedTab();
    const next =
      event.key === 'ArrowDown'
        ? i + 1
        : event.key === 'ArrowUp'
          ? i - 1
          : event.key === 'Home'
            ? 0
            : event.key === 'End'
              ? SECTIONS.length - 1
              : null;
    if (next === null) return;
    event.preventDefault();
    this.selectSection(next, true);
  }

  async browse(key: PathField): Promise<void> {
    try {
      const [path] = await this.tauri.openDialog({ directory: true, multiple: false, title: 'Choose folder' });
      if (path) {
        this.f[key]().value.set(path);
        this.f[key]().markAsDirty();
      }
    } catch (e) {
      this.toast.show(`Could not open the folder picker: ${errorMessage(e)}`, { tone: 'danger' });
    }
  }

  addLanguage(code: string): void {
    const c = code.trim().toLowerCase();
    if (!c) return;
    this.f.preferredSubtitleLanguages().value.update((list) => (list.includes(c) ? list : [...list, c]));
    this.f.preferredSubtitleLanguages().markAsDirty();
  }

  removeLanguage(code: string): void {
    this.f.preferredSubtitleLanguages().value.update((list) => list.filter((l) => l !== code));
    this.f.preferredSubtitleLanguages().markAsDirty();
  }

  // --- accounts ---

  changeAniDbAccount(): void {
    this.anidbEditing.set(true);
    afterNextRender(() => this.anidbUsernameInput()?.nativeElement.focus(), { injector: this.injector });
  }

  cancelAniDbAccountChange(): void {
    this.anidbEditing.set(false);
    this.anidbPassword.set('');
    this.anidbError.set(null);
  }

  async anidbLogin(): Promise<void> {
    const username = this.model().anidbUsername.trim();
    if (!username || !this.anidbPassword()) {
      this.anidbError.set('Enter your AniDB username and password');
      return;
    }
    this.anidbBusy.set(true);
    this.anidbError.set(null);
    try {
      const r = await this.api.anidbLogin(username, this.anidbPassword(), this.anidbRemember());
      this.events.setAniDbStatus(r.status);
      this.anidbPassword.set('');
      this.anidbEditing.set(false);
      this.toast.show(`Logged in to AniDB${r.remembered ? ' (saved)' : ''}${r.requeued ? `, retrying ${r.requeued} items` : ''}`, {
        tone: 'success',
        duration: 4000,
      });
      this.credentials.set(await this.api.credentialsStatus());
    } catch (e) {
      this.anidbError.set(errorMessage(e));
    } finally {
      this.anidbBusy.set(false);
    }
  }

  async anidbLogout(): Promise<void> {
    await this.guard(async () => {
      this.events.setAniDbStatus(await this.api.anidbLogout());
      this.credentials.set(await this.api.credentialsStatus());
    });
  }

  async malConnect(): Promise<void> {
    await this.guard(async () => this.events.malStatus.set(await this.api.malLogin()));
  }

  async malCancel(): Promise<void> {
    await this.guard(async () => {
      await this.api.malCancelLogin();
      this.events.malStatus.set(await this.api.malStatus());
    });
  }

  async malDisconnect(): Promise<void> {
    await this.guard(async () => this.events.malStatus.set(await this.api.malLogout()));
  }

  async updateOfflineDb(): Promise<void> {
    this.offlineBusy.set(true);
    await this.guard(async () => this.events.offlineDbStatus.set(await this.api.updateOfflineDb()));
    this.offlineBusy.set(false);
  }

  private async guard(action: () => Promise<unknown>): Promise<void> {
    try {
      await action();
    } catch (e) {
      this.toast.show(errorMessage(e), { tone: 'danger' });
    }
  }
}
