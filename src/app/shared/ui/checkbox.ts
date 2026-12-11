import { ChangeDetectionStrategy, Component, forwardRef, input, signal } from '@angular/core';
import { ControlValueAccessor, NG_VALUE_ACCESSOR } from '@angular/forms';
import { uiId } from './field';

/** Checkbox (`role="checkbox"`, ControlValueAccessor). Projected content is the label. */
@Component({
  selector: 'ui-checkbox',
  changeDetection: ChangeDetectionStrategy.OnPush,
  providers: [
    { provide: NG_VALUE_ACCESSOR, useExisting: forwardRef(() => UiCheckbox), multi: true },
  ],
  host: { class: 'ui-checkbox', '[class.ui-checkbox--disabled]': 'disabled()' },
  template: `
    <button
      type="button"
      role="checkbox"
      class="ui-checkbox__box"
      [id]="id"
      [attr.aria-checked]="on()"
      [attr.aria-label]="ariaLabel() || null"
      [attr.aria-describedby]="describedBy() || null"
      [disabled]="disabled()"
      (click)="toggle()"
      (keydown.space)="$event.preventDefault(); toggle()"
      (keydown.enter)="$event.preventDefault()"
      (blur)="onTouched()"
    >
      <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true" focusable="false">
        <path d="M3.5 8.5l3 3 6-7" fill="none" stroke="currentColor" stroke-width="2" />
      </svg>
    </button>
    <label class="ui-checkbox__label" [for]="id"><ng-content /></label>
  `,
  styles: `
    :host {
      display: inline-flex;
      align-items: center;
      gap: var(--as-space-2);
      font-size: var(--as-font-size);
      color: var(--as-text);
    }
    .ui-checkbox__box {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      flex: none;
      width: 16px;
      height: 16px;
      padding: 0;
      border: 1px solid var(--as-border-strong);
      border-radius: var(--as-radius-sm);
      background: var(--as-surface);
      color: transparent;
      cursor: pointer;
      transition:
        background-color var(--as-transition),
        border-color var(--as-transition);
    }
    .ui-checkbox__box[aria-checked='true'] {
      border-color: var(--as-accent);
      background: var(--as-accent);
      color: var(--as-accent-text);
    }
    .ui-checkbox__label {
      cursor: pointer;
      &:empty {
        display: none;
      }
    }
    :host(.ui-checkbox--disabled) {
      opacity: 0.5;
      .ui-checkbox__box,
      .ui-checkbox__label {
        cursor: default;
      }
    }
  `,
})
export class UiCheckbox implements ControlValueAccessor {
  readonly ariaLabel = input<string>('', { alias: 'aria-label' });
  readonly describedBy = input<string>('');
  protected readonly id = uiId('ui-checkbox');
  readonly on = signal(false);
  readonly disabled = signal(false);

  private onChange: (v: boolean) => void = () => undefined;
  protected onTouched: () => void = () => undefined;

  toggle(): void {
    if (this.disabled()) return;
    this.on.update((v) => !v);
    this.onChange(this.on());
  }

  writeValue(value: boolean | null): void {
    this.on.set(!!value);
  }
  registerOnChange(fn: (v: boolean) => void): void {
    this.onChange = fn;
  }
  registerOnTouched(fn: () => void): void {
    this.onTouched = fn;
  }
  setDisabledState(disabled: boolean): void {
    this.disabled.set(disabled);
  }
}
