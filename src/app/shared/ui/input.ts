import { computed, Directive, forwardRef, inject, input } from '@angular/core';
import { UiField, UiFieldControl, uiId } from './field';

/**
 * Styles a native `<input>`, `<textarea>` or `<select>`. Inside `ui-field` it is labelled and
 * described automatically. Works with `[formField]`, `formControl` and `ngModel` unchanged.
 */
@Directive({
  selector: 'input[uiInput], textarea[uiInput], select[uiInput]',
  providers: [{ provide: UiFieldControl, useExisting: forwardRef(() => UiInput) }],
  host: {
    class: 'ui-input',
    '[id]': 'controlId()',
    '[attr.aria-describedby]': 'field?.describedBy()',
    '[attr.aria-invalid]': 'field?.invalid() ? "true" : null',
  },
})
export class UiInput extends UiFieldControl {
  protected readonly field = inject(UiField, { optional: true });
  readonly id = input<string>();
  private readonly autoId = uiId('ui-input');
  readonly controlId = computed(() => this.id() || this.autoId);
}
