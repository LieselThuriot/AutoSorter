import { ChangeDetectionStrategy, Component, computed, input } from '@angular/core';

/** Linear progress bar; `value` 0–100, or `null` for indeterminate. */
@Component({
  selector: 'ui-progress',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: {
    class: 'ui-progress',
    role: 'progressbar',
    'aria-valuemin': '0',
    'aria-valuemax': '100',
    '[attr.aria-valuenow]': 'clamped()',
    '[attr.aria-label]': 'ariaLabel() || null',
    '[class.ui-progress--indeterminate]': 'clamped() === null',
  },
  template: `<div class="ui-progress__bar" [style.width.%]="clamped() ?? 100"></div>`,
  styles: `
    :host {
      position: relative;
      display: block;
      height: 4px;
      overflow: hidden;
      border-radius: 2px;
      background: var(--as-neutral-subtle);
    }
    .ui-progress__bar {
      height: 100%;
      border-radius: inherit;
      background: var(--as-accent);
      transition: width 200ms ease;
    }
    :host(.ui-progress--indeterminate) .ui-progress__bar {
      width: 40% !important;
      animation: ui-progress-slide 1.2s ease-in-out infinite;
    }
    @keyframes ui-progress-slide {
      from {
        transform: translateX(-100%);
      }
      to {
        transform: translateX(250%);
      }
    }
    @media (prefers-reduced-motion: reduce) {
      :host(.ui-progress--indeterminate) .ui-progress__bar {
        animation-duration: 3s;
      }
    }
  `,
})
export class UiProgress {
  readonly value = input<number | null>(null);
  readonly ariaLabel = input<string>('', { alias: 'aria-label' });
  protected readonly clamped = computed(() => {
    const v = this.value();
    return v === null || Number.isNaN(v) ? null : Math.round(Math.min(100, Math.max(0, v)));
  });
}
