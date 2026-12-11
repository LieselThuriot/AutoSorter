import { Component, inject, signal } from '@angular/core';
import { TAURI } from '../../core/api/tauri-platform';
import { Icon, IconName } from '../../shared/icon';
import { UiBadge, UiButton, UiDialogActions, UiDialogClose, UiDialogContent, UiDialogHeader } from '../../shared/ui';

interface Step {
  icon: IconName;
  label: string;
  description: string;
}

const STEPS: readonly Step[] = [
  { icon: 'upload', label: 'Drop', description: 'Files & folders' },
  { icon: 'label', label: 'Identify', description: 'Filenames, AniDB, offline DB' },
  { icon: 'folderOpen', label: 'Sorted', description: 'Moved into your library' },
];

@Component({
  selector: 'app-about-dialog',
  imports: [UiDialogHeader, UiDialogContent, UiDialogActions, UiDialogClose, UiButton, UiBadge, Icon],
  template: `
    <ui-dialog-header>AutoSorter</ui-dialog-header>
    <ui-dialog-content>
      <div class="hero">
        <div class="tile">
          <app-icon name="move" [size]="48" />
        </div>
        <p class="name" aria-hidden="true">AutoSorter</p>
        <ui-badge>{{ version() ?? '…' }}</ui-badge>
        <p class="tagline">Sorts your movies, TV shows and anime into clean, organized folders.</p>
      </div>

      <h3 class="section-title">How it works</h3>
      <ol class="steps">
        @for (step of steps; track step.label; let i = $index) {
          <li [style.animation-delay]="i * 120 + 'ms'">
            <app-icon [name]="step.icon" [size]="22" />
            <strong>{{ step.label }}</strong>
            <span class="step-text">{{ step.description }}</span>
            @if (!$last) {
              <app-icon class="arrow" name="chevronRight" [size]="18" />
            }
          </li>
        }
      </ol>

      <p class="credits">Powered by AniDB · MyAnimeList · anime-offline-database</p>
    </ui-dialog-content>
    <ui-dialog-actions>
      <button uiButton="primary" uiDialogClose>Close</button>
    </ui-dialog-actions>
  `,
  styles: `
    .hero {
      display: flex;
      flex-direction: column;
      align-items: center;
      gap: var(--as-space-2);
      padding: var(--as-space-2) 0 var(--as-space-4);
      text-align: center;
    }
    .tile {
      display: grid;
      place-items: center;
      width: 84px;
      height: 84px;
      border-radius: var(--as-radius);
      color: var(--as-accent);
      background: var(--as-accent-subtle);
      box-shadow: 0 0 24px var(--as-accent-subtle), 0 0 0 1px var(--as-border);
    }
    .name {
      margin: var(--as-space-1) 0 0;
      color: var(--as-text);
      font-size: var(--as-font-size-xl);
      font-weight: 600;
      line-height: 1.2;
    }
    .tagline {
      margin: 0;
      max-width: 360px;
      line-height: 1.5;
    }
    .section-title {
      margin: 0 0 var(--as-space-2);
      color: var(--as-text-muted);
      font-size: var(--as-font-size-sm);
      font-weight: 600;
      text-transform: uppercase;
      letter-spacing: 0.04em;
    }
    .steps {
      display: grid;
      grid-template-columns: repeat(3, 1fr);
      gap: var(--as-space-2);
      margin: 0;
      padding: 0;
      list-style: none;
    }
    .steps li {
      position: relative;
      display: flex;
      flex-direction: column;
      align-items: flex-start;
      gap: var(--as-space-1);
      padding: var(--as-space-3);
      border-radius: var(--as-radius);
      background: var(--as-surface-raised);
      box-shadow: 0 0 0 1px var(--as-border);
      animation: step-in 360ms ease-out both;
    }
    .steps li > app-icon:first-child {
      color: var(--as-accent);
    }
    .steps strong {
      color: var(--as-text);
      font-size: var(--as-font-size);
      font-weight: 600;
    }
    .step-text {
      color: var(--as-text-muted);
      font-size: var(--as-font-size-sm);
      line-height: 1.4;
    }
    .arrow {
      position: absolute;
      top: 50%;
      right: calc(var(--as-space-2) * -1 - 6px);
      translate: 0 -50%;
      color: var(--as-text-muted);
    }
    .credits {
      margin: var(--as-space-4) 0 0;
      color: var(--as-text-muted);
      font-size: var(--as-font-size-sm);
      text-align: center;
    }
    @keyframes step-in {
      from {
        opacity: 0;
        transform: translateY(6px);
      }
      to {
        opacity: 1;
        transform: none;
      }
    }
    @media (prefers-reduced-motion: reduce) {
      .steps li {
        animation: none;
      }
    }
  `,
})
export class AboutDialog {
  private readonly tauri = inject(TAURI);
  protected readonly version = signal<string | null>(null);
  protected readonly steps = STEPS;

  constructor() {
    this.tauri
      .getVersion()
      .then((v) => this.version.set(v))
      .catch(() => this.version.set('unknown'));
  }
}
