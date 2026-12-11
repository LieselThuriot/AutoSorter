import { ChangeDetectionStrategy, Component, forwardRef, input, signal } from '@angular/core';
import { ControlValueAccessor, NG_VALUE_ACCESSOR } from '@angular/forms';
import { uiId } from './field';

/** Boolean on/off switch (`role="switch"`, ControlValueAccessor). Projected content is the label. */
@Component({
  selector: 'ui-switch',
  changeDetection: ChangeDetectionStrategy.OnPush,
  providers: [{ provide: NG_VALUE_ACCESSOR, useExisting: forwardRef(() => UiSwitch), multi: true }],
  host: { class: 'ui-switch', '[class.ui-switch--disabled]': 'disabled()' },
  template: `
    <button
      type="button"
      role="switch"
      class="ui-switch__track"
      [id]="id"
      [attr.aria-checked]="on()"
      [attr.aria-label]="ariaLabel() || null"
      [attr.aria-describedby]="describedBy() || null"
      [disabled]="disabled()"
      (click)="toggle()"
      (keydown.enter)="$event.preventDefault(); toggle()"
      (keydown.space)="$event.preventDefault(); toggle()"
      (blur)="onTouched()"
    >
      <span class="ui-switch__thumb"></span>
    </button>
    <label class="ui-switch__label" [for]="id"><ng-content /></label>
  `,
  styles: `
    :host {
      display: inline-flex;
      align-items: center;
      gap: var(--as-space-2);
      font-size: var(--as-font-size);
      color: var(--as-text);
    }
    .ui-switch__track {
      position: relative;
      flex: none;
      width: 32px;
      height: 18px;
      padding: 0;
      border: 1px solid var(--as-border-strong);
      border-radius: 9px;
      background: var(--as-surface-active);
      cursor: pointer;
      transition:
        background-color var(--as-transition),
        border-color var(--as-transition);
    }
    .ui-switch__thumb {
      position: absolute;
      top: 2px;
      left: 2px;
      width: 12px;
      height: 12px;
      border-radius: 50%;
      background: var(--as-text-secondary);
      transition:
        transform var(--as-transition),
        background-color var(--as-transition);
    }
    .ui-switch__track[aria-checked='true'] {
      border-color: var(--as-accent);
      background: var(--as-accent);
      .ui-switch__thumb {
        transform: translateX(14px);
        background: var(--as-accent-text);
      }
    }
    .ui-switch__label {
      cursor: pointer;
      &:empty {
        display: none;
      }
    }
    :host(.ui-switch--disabled) {
      opacity: 0.5;
      .ui-switch__track,
      .ui-switch__label {
        cursor: default;
      }
    }
  `,
})
export class UiSwitch implements ControlValueAccessor {
  readonly ariaLabel = input<string>('', { alias: 'aria-label' });
  readonly describedBy = input<string>('');
  protected readonly id = uiId('ui-switch');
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
