import { Component, computed, DestroyRef, inject, signal, viewChild } from '@angular/core';
import { TAURI, DragDropPayload, Unlisten } from '../../core/api/tauri-platform';
import { EventsService } from '../../core/events.service';
import { SettingsService } from '../../core/settings.service';
import { Icon } from '../../shared/icon';
import { UiBadge, UiButton, UiIconButton, UiProgress } from '../../shared/ui';
import { ActionBar } from './action-bar';
import { LoginBanner } from './login-banner';
import { QueueActions } from './queue-actions';
import { QueueTree } from './queue-tree';
import { activityProgress, clearSelection, emptySelection, SelectionState } from './tree-model';

@Component({
  selector: 'app-queue-page',
  imports: [UiButton, UiIconButton, UiBadge, UiProgress, Icon, ActionBar, LoginBanner, QueueTree],
  templateUrl: './queue-page.html',
  styleUrl: './queue-page.scss',
})
export class QueuePage {
  private readonly tauri = inject(TAURI);
  protected readonly events = inject(EventsService);
  protected readonly actions = inject(QueueActions);
  private readonly settings = inject(SettingsService);

  readonly dragging = signal(false);
  readonly selection = signal<SelectionState>(emptySelection);
  protected readonly tree = viewChild(QueueTree);

  protected readonly snapshot = this.events.tree;
  protected readonly roots = computed(() => this.snapshot()?.roots ?? []);
  protected readonly counts = computed(() => this.snapshot()?.counts);
  protected readonly activity = computed(() => {
    const a = activityProgress(this.roots(), this.events.progress(), this.actions.mylistRun(), this.events.runIds());
    return a ? { label: a.label, percent: Math.round(a.progress * 100) } : null;
  });
  protected readonly copyFiles = computed(() => this.settings.settings()?.copyFiles ?? false);
  protected readonly selectedNodes = computed(() => this.tree()?.selectedNodes() ?? []);

  clearSelection(): void {
    this.selection.set(clearSelection(this.selection()));
  }

  constructor() {
    let unlisten: Unlisten | null = null;
    let destroyed = false;
    this.tauri
      .onDragDrop((p) => this.handleDragDrop(p))
      .then((u) => (destroyed ? u() : (unlisten = u)))
      .catch(() => undefined);
    inject(DestroyRef).onDestroy(() => {
      destroyed = true;
      unlisten?.();
    });
  }

  handleDragDrop(payload: DragDropPayload): void {
    switch (payload.type) {
      case 'enter':
      case 'over':
        this.dragging.set(true);
        break;
      case 'leave':
        this.dragging.set(false);
        break;
      case 'drop':
        this.dragging.set(false);
        void this.actions.addPaths(payload.paths);
        break;
    }
  }
}
