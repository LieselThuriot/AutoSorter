import { Component, inject } from '@angular/core';
import { PlanPreview } from '../../../core/api/models';
import { UI_DIALOG_DATA, UiBadge, UiButton, UiDialogActions, UiDialogClose, UiDialogContent, UiDialogHeader } from '../../../shared/ui';
import { plural, statusLabel } from '../queue-format';

@Component({
  selector: 'app-plan-preview-dialog',
  imports: [UiDialogHeader, UiDialogContent, UiDialogActions, UiDialogClose, UiButton, UiBadge],
  template: `
    <ui-dialog-header>Plan preview</ui-dialog-header>
    <ui-dialog-content>
      <p class="summary">
        {{ plural(data.actionable, 'file') }} will be {{ data.copyFiles ? 'copied' : 'moved' }},
        {{ data.blocked }} blocked.
      </p>
      @if (data.entries.length === 0) {
        <p>The queue is empty.</p>
      }
      <ul class="entries">
        @for (e of data.entries; track e.itemId) {
          <li [class.will-apply]="e.willApply">
            <div class="head">
              <strong>{{ e.label }}</strong>
              <ui-badge [tone]="e.willApply ? 'accent' : 'neutral'">{{ e.willApply ? 'Will apply' : statusLabel(e.status) }}</ui-badge>
            </div>
            <div class="path"><span class="sr">From </span>{{ e.source }}</div>
            <div class="path"><span aria-hidden="true">→ </span><span class="sr">To </span>{{ e.destination ?? 'No destination' }}</div>
            @for (s of e.subtitleMoves; track s.source) {
              <div class="path sub">{{ s.language }}: {{ s.source }} <span aria-hidden="true">→</span><span class="sr">to</span> {{ s.destination }}</div>
            }
            @if (e.droppedSubtitles.length) {
              <div class="note">{{ plural(e.droppedSubtitles.length, 'subtitle') }} left in place (duplicate)</div>
            }
            @for (m of e.issueMessages; track $index) {
              <div class="issue">{{ m }}</div>
            }
          </li>
        }
      </ul>
    </ui-dialog-content>
    <ui-dialog-actions>
      <button uiButton="primary" uiDialogClose>Close</button>
    </ui-dialog-actions>
  `,
  styleUrl: './dialogs.scss',
})
export class PlanPreviewDialog {
  protected readonly data = inject<PlanPreview>(UI_DIALOG_DATA);
  protected readonly plural = plural;
  protected readonly statusLabel = statusLabel;
}
