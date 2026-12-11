import {
  ChangeDetectionStrategy,
  Component,
  computed,
  forwardRef,
  inject,
  input,
  signal,
} from '@angular/core';
import { ControlValueAccessor, NG_VALUE_ACCESSOR } from '@angular/forms';
import { UiField, UiFieldControl, uiId } from './field';

export interface UiOption<T = string> {
  value: T;
  label: string;
  disabled?: boolean;
}

/** Styled native `<select>` over arbitrary option values (ControlValueAccessor). */
@Component({
  selector: 'ui-select',
  changeDetection: ChangeDetectionStrategy.OnPush,
  providers: [
    { provide: NG_VALUE_ACCESSOR, useExisting: forwardRef(() => UiSelect), multi: true },
    { provide: UiFieldControl, useExisting: forwardRef(() => UiSelect) },
  ],
  host: { class: 'ui-select' },
  template: `
    <select
      class="ui-input"
      [id]="controlId()"
      [disabled]="disabled()"
      [attr.aria-label]="ariaLabel() || null"
      [attr.aria-describedby]="field?.describedBy()"
      [attr.aria-invalid]="field?.invalid() ? 'true' : null"
      (change)="onSelect($event)"
      (blur)="onTouched()"
    >
      @if (placeholder() !== undefined && selectedIndex() < 0) {
        <option value="" disabled selected>{{ placeholder() }}</option>
      }
      @for (o of options(); track $index) {
        <option [value]="$index" [disabled]="!!o.disabled" [selected]="$index === selectedIndex()">
          {{ o.label }}
        </option>
      }
    </select>
  `,
  styles: `
    :host {
      display: block;
      min-width: 0;
    }
  `,
})
export class UiSelect<T = unknown> extends UiFieldControl implements ControlValueAccessor {
  protected readonly field = inject(UiField, { optional: true });
  readonly options = input<readonly UiOption<T>[]>([]);
  readonly placeholder = input<string>();
  readonly ariaLabel = input<string>('', { alias: 'aria-label' });
  readonly id = input<string>();

  private readonly autoId = uiId('ui-select');
  readonly controlId = computed(() => this.id() || this.autoId);
  readonly current = signal<T | null>(null);
  readonly disabled = signal(false);
  protected readonly selectedIndex = computed(() =>
    this.options().findIndex((o) => Object.is(o.value, this.current())),
  );

  private onChange: (v: T) => void = () => undefined;
  protected onTouched: () => void = () => undefined;

  protected onSelect(event: Event): void {
    const option = this.options()[Number((event.target as HTMLSelectElement).value)];
    if (!option) return;
    this.current.set(option.value);
    this.onChange(option.value);
  }

  writeValue(value: T | null): void {
    this.current.set(value);
  }
  registerOnChange(fn: (v: T) => void): void {
    this.onChange = fn;
  }
  registerOnTouched(fn: () => void): void {
    this.onTouched = fn;
  }
  setDisabledState(disabled: boolean): void {
    this.disabled.set(disabled);
  }
}
