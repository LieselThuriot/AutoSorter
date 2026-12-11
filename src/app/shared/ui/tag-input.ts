import { CdkConnectedOverlay, CdkOverlayOrigin, ConnectedPosition } from '@angular/cdk/overlay';
import {
  ChangeDetectionStrategy,
  Component,
  computed,
  ElementRef,
  forwardRef,
  inject,
  input,
  signal,
  viewChild,
} from '@angular/core';
import { ControlValueAccessor, NG_VALUE_ACCESSOR } from '@angular/forms';
import { Icon } from '../icon';
import { UiField, UiFieldControl, uiId } from './field';
import { UiOption } from './select';

const POSITIONS: ConnectedPosition[] = [
  { originX: 'start', originY: 'bottom', overlayX: 'start', overlayY: 'top', offsetY: 4 },
  { originX: 'start', originY: 'top', overlayX: 'start', overlayY: 'bottom', offsetY: -4 },
];

/**
 * Tag/chip input over `string[]` with autocomplete suggestions (ControlValueAccessor).
 * Type to filter, ArrowUp/Down to choose, Enter to add, Backspace on an empty input removes the
 * last tag, Escape closes the suggestions.
 */
@Component({
  selector: 'ui-tag-input',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [CdkConnectedOverlay, CdkOverlayOrigin, Icon],
  providers: [
    { provide: NG_VALUE_ACCESSOR, useExisting: forwardRef(() => UiTagInput), multi: true },
    { provide: UiFieldControl, useExisting: forwardRef(() => UiTagInput) },
  ],
  host: {
    class: 'ui-tag-input',
    '[class.ui-tag-input--disabled]': 'disabled()',
    '[class.ui-tag-input--invalid]': 'field?.invalid()',
  },
  template: `
    <div class="ui-tag-input__box" cdkOverlayOrigin #origin="cdkOverlayOrigin">
      @if (tags().length) {
        <ul class="ui-tag-input__tags" [attr.aria-label]="ariaLabel() || null">
          @for (tag of tags(); track tag) {
            <li class="ui-tag">
              <span>{{ labelFor(tag) }}</span>
              <button
                type="button"
                class="ui-tag__remove"
                [attr.aria-label]="'Remove ' + labelFor(tag)"
                [disabled]="disabled()"
                (click)="remove(tag)"
              >
                <app-icon name="close" [size]="14" />
              </button>
            </li>
          }
        </ul>
      }
      <input
        #input
        class="ui-tag-input__input"
        role="combobox"
        aria-autocomplete="list"
        autocomplete="off"
        spellcheck="false"
        [id]="controlId()"
        [placeholder]="placeholder()"
        [disabled]="disabled()"
        [value]="query()"
        [attr.aria-label]="ariaLabel() || null"
        [attr.aria-describedby]="field?.describedBy()"
        [attr.aria-invalid]="field?.invalid() ? 'true' : null"
        [attr.aria-expanded]="showList()"
        [attr.aria-controls]="showList() ? listId : null"
        [attr.aria-activedescendant]="showList() && active() >= 0 ? optionId(active()) : null"
        (input)="onInput($event)"
        (keydown)="onKeydown($event)"
        (focus)="openList()"
        (click)="openList()"
        (blur)="onBlur()"
      />
    </div>
    <ng-template
      cdkConnectedOverlay
      [cdkConnectedOverlayOrigin]="origin"
      [cdkConnectedOverlayOpen]="showList()"
      [cdkConnectedOverlayPositions]="positions"
      [cdkConnectedOverlayWidth]="overlayWidth()"
      (overlayOutsideClick)="open.set(false)"
      (detach)="open.set(false)"
    >
      <ul class="ui-listbox" role="listbox" [id]="listId" [attr.aria-label]="ariaLabel() || null">
        @for (o of suggestions(); track o.value; let i = $index) {
          <li
            role="option"
            class="ui-listbox__option"
            [id]="optionId(i)"
            [class.ui-listbox__option--active]="i === active()"
            [attr.aria-selected]="i === active()"
            (mousedown)="$event.preventDefault(); add(o.value)"
          >
            {{ o.label }}
          </li>
        }
      </ul>
    </ng-template>
  `,
  styles: `
    :host {
      display: block;
      min-width: 0;
    }
    .ui-tag-input__box {
      box-sizing: border-box;
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: var(--as-space-1);
      min-height: var(--as-control-height);
      padding: 3px var(--as-space-1);
      border: 1px solid var(--as-border);
      border-radius: var(--as-radius);
      background: var(--as-surface);
      cursor: text;
      transition: border-color var(--as-transition);
      &:hover {
        border-color: var(--as-border-strong);
      }
      &:focus-within {
        border-color: var(--as-accent);
        box-shadow: 0 0 0 1px var(--as-accent);
      }
    }
    :host(.ui-tag-input--invalid) .ui-tag-input__box {
      border-color: var(--as-danger);
    }
    :host(.ui-tag-input--disabled) .ui-tag-input__box {
      opacity: 0.5;
      cursor: not-allowed;
    }
    .ui-tag-input__tags {
      display: contents;
      list-style: none;
    }
    .ui-tag {
      display: inline-flex;
      align-items: center;
      gap: 2px;
      height: 22px;
      padding: 0 2px 0 var(--as-space-2);
      border-radius: var(--as-radius-sm);
      background: var(--as-neutral-subtle);
      color: var(--as-text);
      font-size: var(--as-font-size-sm);
    }
    .ui-tag__remove {
      display: inline-flex;
      align-items: center;
      justify-content: center;
      width: 18px;
      height: 18px;
      padding: 0;
      border: 0;
      border-radius: 3px;
      background: transparent;
      color: var(--as-text-muted);
      cursor: pointer;
      &:hover {
        background: var(--as-surface-hover);
        color: var(--as-text);
      }
    }
    .ui-tag-input__input {
      flex: 1;
      min-width: 120px;
      height: 24px;
      padding: 0 var(--as-space-1);
      border: 0;
      background: transparent;
      color: var(--as-text);
      font-size: var(--as-font-size);
      outline: none;
      &::placeholder {
        color: var(--as-text-muted);
      }
    }
  `,
})
export class UiTagInput extends UiFieldControl implements ControlValueAccessor {
  protected readonly field = inject(UiField, { optional: true });
  readonly options = input<readonly UiOption[]>([]);
  readonly placeholder = input('');
  readonly ariaLabel = input<string>('', { alias: 'aria-label' });
  /** Allow adding typed values that are not in `options` (Enter). */
  readonly allowCustom = input(false);
  /** Normalizes typed values before matching/adding (default: trim + lower-case). */
  readonly normalize = input<(v: string) => string>((v) => v.trim().toLowerCase());
  readonly id = input<string>();

  private readonly autoId = uiId('ui-tag-input');
  readonly controlId = computed(() => this.id() || this.autoId);
  protected readonly listId = uiId('ui-tag-listbox');
  protected readonly positions = POSITIONS;

  readonly tags = signal<readonly string[]>([]);
  readonly query = signal('');
  readonly open = signal(false);
  readonly active = signal(0);
  readonly disabled = signal(false);

  private readonly inputEl = viewChild.required<ElementRef<HTMLInputElement>>('input');
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  protected readonly overlayWidth = signal(0);

  readonly suggestions = computed(() => {
    const q = this.query().trim().toLowerCase();
    const chosen = new Set(this.tags());
    return this.options().filter(
      (o) =>
        !chosen.has(o.value) &&
        (!q || o.value.toLowerCase().startsWith(q) || o.label.toLowerCase().includes(q)),
    );
  });
  protected readonly showList = computed(
    () => this.open() && !this.disabled() && this.suggestions().length > 0,
  );

  private onChange: (v: string[]) => void = () => undefined;
  private onTouched: () => void = () => undefined;

  protected optionId(i: number): string {
    return `${this.listId}-${i}`;
  }

  labelFor(value: string): string {
    return this.options().find((o) => o.value === value)?.label ?? value;
  }

  add(value: string): void {
    if (!value || this.tags().includes(value)) return this.clearQuery();
    this.tags.update((t) => [...t, value]);
    this.onChange([...this.tags()]);
    this.clearQuery();
  }

  remove(value: string): void {
    this.tags.update((t) => t.filter((v) => v !== value));
    this.onChange([...this.tags()]);
    this.inputEl().nativeElement.focus();
  }

  protected onInput(event: Event): void {
    this.query.set((event.target as HTMLInputElement).value);
    this.active.set(0);
    this.openList();
  }

  protected onKeydown(event: KeyboardEvent): void {
    const count = this.suggestions().length;
    switch (event.key) {
      case 'ArrowDown':
        event.preventDefault();
        if (!this.showList()) return this.openList();
        this.active.set(count ? (this.active() + 1) % count : 0);
        break;
      case 'ArrowUp':
        event.preventDefault();
        if (!this.showList()) return this.openList();
        this.active.set(count ? (this.active() - 1 + count) % count : 0);
        break;
      case 'Enter':
      case 'Tab': {
        const typed = this.normalize()(this.query());
        if (event.key === 'Tab' && !typed) return;
        const exact = this.options().find(
          (o) => o.value.toLowerCase() === typed || o.label.toLowerCase() === typed,
        );
        const choice = this.showList() ? this.suggestions()[this.active()]?.value : undefined;
        const value = exact?.value ?? choice ?? (this.allowCustom() ? typed : '');
        if (!value) return;
        event.preventDefault();
        this.add(value);
        break;
      }
      case 'Escape':
        if (this.showList()) {
          event.preventDefault();
          event.stopPropagation();
          this.open.set(false);
        }
        break;
      case 'Backspace': {
        const last = this.tags().at(-1);
        if (!this.query() && last !== undefined) {
          event.preventDefault();
          this.remove(last);
        }
        break;
      }
    }
  }

  protected onBlur(): void {
    this.open.set(false);
    this.onTouched();
  }

  protected openList(): void {
    this.overlayWidth.set(this.host.nativeElement.getBoundingClientRect().width || 240);
    this.open.set(true);
  }

  private clearQuery(): void {
    this.query.set('');
    this.inputEl().nativeElement.value = '';
    this.active.set(0);
  }

  writeValue(value: readonly string[] | null): void {
    this.tags.set([...(value ?? [])]);
  }
  registerOnChange(fn: (v: string[]) => void): void {
    this.onChange = fn;
  }
  registerOnTouched(fn: () => void): void {
    this.onTouched = fn;
  }
  setDisabledState(disabled: boolean): void {
    this.disabled.set(disabled);
  }
}
