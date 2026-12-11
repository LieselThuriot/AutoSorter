import { Component, inject } from '@angular/core';
import { ApplyResult, ItemId } from '../../../core/api/models';
import { Icon } from '../../../shared/icon';
import { UI_DIALOG_DATA, UiBadge, UiButton, UiDialogActions, UiDialogClose, UiDialogContent, UiDialogHeader } from '../../../shared/ui';

export interface ApplyResultData {
  result: ApplyResult;
  labels: Record<ItemId, string>;
}

@Component({
  selector: 'app-apply-result-dialog',
  imports: [UiDialogHeader, UiDialogContent, UiDialogActions, UiDialogClose, UiButton, UiBadge, Icon],
  template: `
    <ui-dialog-header>Finished with problems</ui-dialog-header>
    <ui-dialog-content>
      <p class="summary">
        Moved {{ data.result.moved }}, copied {{ data.result.copied }}, skipped {{ data.result.skipped.length }}, failed {{ data.result.failed.length }}.
      </p>
      @for (g of groups; track g.title) {
        @if (g.items.length) {
          <details class="group" [open]="g.title === 'Failed'">
            <summary>
              <app-icon class="chevron" name="chevronRight" [size]="16" />
              <span class="group-title">{{ g.title }}</span>
              <ui-badge [tone]="g.tone">{{ g.items.length }}</ui-badge>
            </summary>
            <ul class="reasons">
              @for (o of g.items; track $index) {
                <li><strong>{{ data.labels[o.id] ?? 'Item ' + o.id }}</strong>: {{ o.reason }}</li>
              }
            </ul>
          </details>
        }
      }
    </ui-dialog-content>
    <ui-dialog-actions>
      <button uiButton="primary" uiDialogClose>Close</button>
    </ui-dialog-actions>
  `,
  styleUrl: './dialogs.scss',
})
export class ApplyResultDialog {
  protected readonly data = inject<ApplyResultData>(UI_DIALOG_DATA);
  protected readonly groups = [
    { title: 'Failed', tone: 'danger' as const, items: this.data.result.failed },
    { title: 'Skipped', tone: 'neutral' as const, items: this.data.result.skipped },
    { title: 'Warnings', tone: 'warn' as const, items: this.data.result.warnings },
  ];
}
