import { ChangeDetectionStrategy, Component, input } from '@angular/core';

export type UiBadgeTone = 'neutral' | 'accent' | 'success' | 'warn' | 'danger';

/** Small status label: `<ui-badge tone="success">Done</ui-badge>`. */
@Component({
  selector: 'ui-badge',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { '[class]': '"ui-badge ui-badge--" + tone()' },
  template: `<ng-content />`,
  styles: `
    :host {
      --ui-badge-fg: var(--as-text-secondary);
      --ui-badge-bg: var(--as-neutral-subtle);
      display: inline-flex;
      align-items: center;
      gap: var(--as-space-1);
      height: 20px;
      padding: 0 6px;
      border-radius: var(--as-radius-sm);
      background: var(--ui-badge-bg);
      color: var(--ui-badge-fg);
      font-size: var(--as-font-size-xs);
      font-weight: 500;
      line-height: 1;
      white-space: nowrap;
    }
    :host(.ui-badge--accent) {
      --ui-badge-fg: var(--as-accent);
      --ui-badge-bg: var(--as-accent-subtle);
    }
    :host(.ui-badge--success) {
      --ui-badge-fg: var(--as-success);
      --ui-badge-bg: var(--as-success-subtle);
    }
    :host(.ui-badge--warn) {
      --ui-badge-fg: var(--as-warn);
      --ui-badge-bg: var(--as-warn-subtle);
    }
    :host(.ui-badge--danger) {
      --ui-badge-fg: var(--as-danger);
      --ui-badge-bg: var(--as-danger-subtle);
    }
  `,
})
export class UiBadge {
  readonly tone = input<UiBadgeTone>('neutral');
}
