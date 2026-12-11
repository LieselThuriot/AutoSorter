import { Component, computed, inject, input } from '@angular/core';
import { ApplyProgress, ItemId, TreeCounts, TreeNode } from '../../core/api/models';
import { ConnectedPosition } from '@angular/cdk/overlay';
import { Icon } from '../../shared/icon';
import { UI_MENU, UiButton, UiProgress } from '../../shared/ui';
import { QueueActions } from './queue-actions';
import { actionLabel } from './queue-format';
import { mylistItemIds, selectedItemIds } from './tree-model';

/** What the primary button acts on: the selection when there is one, else everything actionable. */
export function applyScope(selected: readonly ItemId[], actionable: number): { ids: ItemId[] | undefined; count: number } {
  return selected.length ? { ids: [...selected], count: selected.length } : { ids: undefined, count: actionable };
}

@Component({
  selector: 'app-action-bar',
  imports: [UiButton, UiProgress, UI_MENU, Icon],
  template: `
    @if (applying()) {
      <div class="progress" role="status">
        <div class="progress-text">
          @if (applyProgress(); as p) {
            <span>{{ copyFiles() ? 'Copying' : 'Moving' }} {{ p.done }} of {{ p.total }}</span>
            @if (p.current) {
              <span class="current" [title]="p.current">{{ p.current }}</span>
            }
          } @else {
            Working.
          }
        </div>
        <ui-progress [value]="applyProgress() ? percent() : null" aria-label="Apply progress" />
      </div>
      <button uiButton="secondary" size="sm" type="button" (click)="cancel()">Cancel</button>
    } @else {
      <button uiButton="ghost" size="sm" type="button" (click)="clearDone()" [disabled]="counts().done === 0">
        <app-icon name="clearAll" [size]="16" />
        Clear done
      </button>
      <span class="spacer"></span>
      <div class="split">
        <button uiButton="primary" class="primary" type="button" [disabled]="scope().count === 0" (click)="apply()">
          <app-icon name="move" [size]="16" />
          {{ label() }}
        </button>
        <button
          uiButton="primary"
          class="dropdown"
          type="button"
          aria-label="More apply options"
          [cdkMenuTriggerFor]="more"
          [cdkMenuPosition]="menuPositions"
        >
          <app-icon name="dropDown" [size]="18" />
        </button>
      </div>
      <ng-template #more>
        <div uiMenu>
          <button uiMenuItem type="button" (triggered)="mylist(false)" [disabled]="mylistIds().length === 0">
            <app-icon name="playlistAdd" [size]="16" />
            <span>Add to MyList</span>
          </button>
          <button uiMenuItem type="button" (triggered)="mylist(true)" [disabled]="mylistIds().length === 0">
            <app-icon name="visibility" [size]="16" />
            <span>Set as watched</span>
          </button>
          <button uiMenuItem type="button" (triggered)="preview()">
            <app-icon name="list" [size]="16" />
            <span>Preview plan</span>
          </button>
        </div>
      </ng-template>
    }
  `,
  styleUrl: './action-bar.scss',
  host: { role: 'region', 'aria-label': 'Apply' },
})
export class ActionBar {
  private readonly actions = inject(QueueActions);
  protected readonly menuPositions: ConnectedPosition[] = [
    { originX: 'end', originY: 'top', overlayX: 'end', overlayY: 'bottom', offsetY: -4 },
    { originX: 'end', originY: 'bottom', overlayX: 'end', overlayY: 'top', offsetY: 4 },
  ];

  readonly roots = input.required<readonly TreeNode[]>();
  readonly selectedNodes = input<readonly TreeNode[]>([]);
  readonly counts = input.required<TreeCounts>();
  readonly copyFiles = input(false);
  readonly applying = input(false);
  readonly applyProgress = input<ApplyProgress | null>(null);

  readonly scope = computed(() => applyScope(selectedItemIds(this.selectedNodes()), this.counts().actionable));
  readonly label = computed(() => actionLabel(this.copyFiles(), this.scope().count));
  readonly mylistIds = computed(() =>
    mylistItemIds(this.selectedNodes().length ? this.selectedNodes() : this.roots()),
  );
  protected readonly percent = computed(() => {
    const p = this.applyProgress();
    return p && p.total > 0 ? Math.round((p.done / p.total) * 100) : 0;
  });

  apply(): void {
    void this.actions.apply(this.scope().ids);
  }
  cancel(): void {
    void this.actions.cancel();
  }
  clearDone(): void {
    void this.actions.clearDone();
  }
  mylist(watched: boolean): void {
    void this.actions.mylistAdd(this.mylistIds(), watched);
  }
  preview(): void {
    void this.actions.previewPlan(this.scope().ids);
  }
}
