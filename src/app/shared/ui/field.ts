import {
  ChangeDetectionStrategy,
  Component,
  computed,
  contentChild,
  input,
  Signal,
} from '@angular/core';

let nextId = 0;
/** Generates a document-unique id for `ui` components. */
export function uiId(prefix: string): string {
  return `${prefix}-${nextId++}`;
}

/** Implemented by controls that can be projected into `ui-field` (label `for`, describedby). */
export abstract class UiFieldControl {
  abstract readonly controlId: Signal<string>;
}

/**
 * Labelled form field wrapper. Projects one control (`input[uiInput]`, `ui-select`,
 * `ui-tag-input`, ...) and wires the label, hint and error to it.
 */
@Component({
  selector: 'ui-field',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'ui-field', '[class.ui-field--invalid]': '!!error()' },
  template: `
    @if (label()) {
      <label class="ui-field__label" [id]="labelId" [attr.for]="control()?.controlId()">{{
        label()
      }}</label>
    }
    <div class="ui-field__control"><ng-content /></div>
    @if (error()) {
      <div class="ui-field__error" [id]="errorId">{{ error() }}</div>
    } @else if (hint()) {
      <div class="ui-field__hint" [id]="hintId">{{ hint() }}</div>
    }
  `,
  styles: `
    :host {
      display: flex;
      flex-direction: column;
      gap: var(--as-space-1);
      min-width: 0;
    }
    .ui-field__label {
      color: var(--as-text-secondary);
      font-size: var(--as-font-size-sm);
      font-weight: 500;
    }
    .ui-field__hint,
    .ui-field__error {
      font-size: var(--as-font-size-sm);
      color: var(--as-text-muted);
    }
    .ui-field__error {
      color: var(--as-danger);
    }
  `,
})
export class UiField {
  readonly label = input<string>();
  readonly hint = input<string | null>();
  /** Error message; when set it replaces the hint and marks the control invalid. */
  readonly error = input<string | null>();

  protected readonly control = contentChild(UiFieldControl);
  readonly labelId = uiId('ui-field-label');
  readonly hintId = uiId('ui-field-hint');
  readonly errorId = uiId('ui-field-error');

  /** Value for the control's `aria-describedby`. */
  readonly describedBy = computed(() =>
    this.error() ? this.errorId : this.hint() ? this.hintId : null,
  );
  readonly invalid = computed(() => !!this.error());
}
