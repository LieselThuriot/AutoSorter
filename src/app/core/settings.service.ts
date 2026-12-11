import { inject, Service, signal } from '@angular/core';
import { Settings } from './api/models';
import { TauriApi } from './api/tauri-api';

/** Holds the last loaded/saved settings for app-wide consumers (theme, copy vs move). */
@Service()
export class SettingsService {
  private readonly api = inject(TauriApi);
  readonly settings = signal<Settings | null>(null);

  async load(): Promise<Settings> {
    const s = await this.api.getSettings();
    this.settings.set(s);
    return s;
  }

  /** Rejects with the backend `CommandError` (code "validation" carries field errors). */
  async save(settings: Settings): Promise<Settings> {
    const saved = await this.api.saveSettings(settings);
    this.settings.set(saved);
    return saved;
  }
}
