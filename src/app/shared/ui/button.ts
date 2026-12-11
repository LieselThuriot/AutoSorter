import { Directive, input } from '@angular/core';

export type UiButtonVariant = 'primary' | 'secondary' | 'ghost' | 'danger';
export type UiButtonSize = 'sm' | 'md';

const variant = (v: UiButtonVariant | '') => v || 'secondary';

/** Flat text button: `<button uiButton="primary" size="sm">`. Defaults to `secondary`/`md`. */
@Directive({
  selector: 'button[uiButton], a[uiButton]',
  host: {
    class: 'ui-button',
    '[class]': '"ui-button--" + variant() + " ui-button--" + size()',
  },
})
export class UiButton {
  readonly variant = input<UiButtonVariant, UiButtonVariant | ''>('secondary', {
    alias: 'uiButton',
    transform: variant,
  });
  readonly size = input<UiButtonSize>('md');
}

/** Square icon-only button: `<button uiIconButton aria-label="Remove">`. Defaults to `ghost`. */
@Directive({
  selector: 'button[uiIconButton], a[uiIconButton]',
  host: {
    class: 'ui-button ui-icon-button',
    '[class]': '"ui-button--" + variant() + " ui-button--" + size()',
    '[attr.aria-label]': 'ariaLabel()',
  },
})
export class UiIconButton {
  readonly variant = input<UiButtonVariant, UiButtonVariant | ''>('ghost', {
    alias: 'uiIconButton',
    transform: (v: UiButtonVariant | '') => v || 'ghost',
  });
  readonly size = input<UiButtonSize>('md');
  /** Required accessible name; icon-only buttons have no text. */
  readonly ariaLabel = input.required<string>({ alias: 'aria-label' });
}
