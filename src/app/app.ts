import { DOCUMENT } from '@angular/common';
import { Component, DestroyRef, computed, effect, inject, signal } from '@angular/core';
import { Router, RouterLink, RouterOutlet } from '@angular/router';
import { Theme } from './core/api/models';
import { TAURI, Unlisten } from './core/api/tauri-platform';
import { EventsService } from './core/events.service';
import { SettingsService } from './core/settings.service';
import { Icon } from './shared/icon';
import { UiDialog, UiIconButton, UiTooltip } from './shared/ui';

export function applyTheme(root: HTMLElement, theme: Theme): void {
  root.classList.remove('theme-light', 'theme-dark');
  if (theme !== 'system') root.classList.add(`theme-${theme}`);
  root.style.colorScheme = theme === 'system' ? 'light dark' : theme;
}

@Component({
  imports: [UiIconButton, UiTooltip, RouterOutlet, RouterLink, Icon],
  selector: 'app-root',
  styleUrl: './app.scss',
  templateUrl: './app.html',
})
export class App {
  private readonly dialog = inject(UiDialog);
  private readonly events = inject(EventsService);
  private readonly settings = inject(SettingsService);
  private readonly router = inject(Router);
  private readonly tauri = inject(TAURI);
  protected readonly title = 'AutoSorter';
  protected readonly theme = computed(() => this.settings.settings()?.theme ?? 'system');
  protected readonly maximized = signal(false);

  constructor() {
    const root = inject(DOCUMENT).documentElement;
    effect(() => applyTheme(root, this.theme()));
    void this.events.start();
    this.settings.load().catch(() => undefined);
    this.trackMaximized();
  }

  protected minimize(): void {
    void this.tauri.minimizeWindow();
  }

  protected toggleMaximize(): void {
    void this.tauri.toggleMaximizeWindow();
  }

  protected close(): void {
    void this.tauri.closeWindow();
  }

  private trackMaximized(): void {
    let unlisten: Unlisten | null = null;
    let destroyed = false;
    inject(DestroyRef).onDestroy(() => {
      destroyed = true;
      unlisten?.();
    });
    const refresh = (): Promise<void> =>
      this.tauri
        .isWindowMaximized()
        .then((m) => this.maximized.set(m))
        .catch(() => undefined);
    void refresh();
    this.tauri
      .onWindowResized(() => void refresh())
      .then((u) => {
        if (destroyed) u();
        else unlisten = u;
      })
      .catch(() => undefined);
  }

  protected isSettings(): boolean {
    return this.router.url.startsWith('/settings');
  }

  protected async openAbout(): Promise<void> {
    const { AboutDialog } = await import('./features/about/about-dialog');
    this.dialog.open(AboutDialog, { width: '520px' });
  }
}
