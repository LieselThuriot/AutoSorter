import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { FormControl, ReactiveFormsModule } from '@angular/forms';
import { form, FormField } from '@angular/forms/signals';
import { UiButton, UiIconButton } from './button';
import { UiField } from './field';
import { UiInput } from './input';
import { UiSelect } from './select';

describe('UiButton / UiIconButton', () => {
  @Component({
    imports: [UiButton, UiIconButton],
    template: `
      <button uiButton>Default</button>
      <button uiButton="primary" size="sm">Save</button>
      <a uiButton="ghost" href="#x">Link</a>
      <button uiIconButton aria-label="Remove">x</button>
    `,
  })
  class Host {}

  it('applies variant and size classes', async () => {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const [def, primary, link, icon] = fixture.nativeElement.querySelectorAll(
      '.ui-button',
    ) as HTMLElement[];
    expect(def.className).toContain('ui-button--secondary');
    expect(def.className).toContain('ui-button--md');
    expect(primary.className).toContain('ui-button--primary');
    expect(primary.className).toContain('ui-button--sm');
    expect(link.className).toContain('ui-button--ghost');
    expect(icon.classList).toContain('ui-icon-button');
    expect(icon.getAttribute('aria-label')).toBe('Remove');
  });
});

describe('UiField + UiInput', () => {
  @Component({
    imports: [UiField, UiInput, ReactiveFormsModule],
    template: `
      <ui-field label="Name" [hint]="hint()" [error]="error()">
        <input uiInput [formControl]="ctrl" />
      </ui-field>
    `,
  })
  class Host {
    readonly hint = signal<string | null>('Your name');
    readonly error = signal<string | null>(null);
    readonly ctrl = new FormControl('a');
  }

  it('associates label, hint and error with the input', async () => {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    const input = el.querySelector('input')!;
    const label = el.querySelector('label')!;
    expect(label.textContent).toBe('Name');
    expect(label.htmlFor).toBe(input.id);
    expect(input.id).toBeTruthy();
    const hint = el.querySelector('.ui-field__hint')!;
    expect(input.getAttribute('aria-describedby')).toBe(hint.id);
    expect(input.hasAttribute('aria-invalid')).toBe(false);

    fixture.componentInstance.error.set('Required');
    await fixture.whenStable();
    const error = el.querySelector('.ui-field__error')!;
    expect(error.textContent).toBe('Required');
    expect(el.querySelector('.ui-field__hint')).toBeNull();
    expect(input.getAttribute('aria-describedby')).toBe(error.id);
    expect(input.getAttribute('aria-invalid')).toBe('true');
  });

  it('keeps the reactive form value flow', async () => {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const input = fixture.nativeElement.querySelector('input') as HTMLInputElement;
    expect(input.value).toBe('a');
    input.value = 'b';
    input.dispatchEvent(new Event('input'));
    expect(fixture.componentInstance.ctrl.value).toBe('b');
  });
});

describe('UiSelect', () => {
  const options = [
    { value: 'none', label: 'Keep all' },
    { value: 'largest', label: 'Keep the largest' },
    { value: 'smallest', label: 'Keep the smallest' },
  ];

  @Component({
    imports: [UiField, UiSelect, FormField],
    template: `
      <ui-field label="Duplicates">
        <ui-select [options]="options" [formField]="f.mode" />
      </ui-field>
    `,
  })
  class SignalHost {
    readonly options = options;
    readonly model = signal({ mode: 'largest' });
    readonly f = form(this.model);
  }

  it('works with signal forms in both directions and is labelled', async () => {
    const fixture = TestBed.createComponent(SignalHost);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    const select = el.querySelector('select')!;
    expect(el.querySelector('label')!.htmlFor).toBe(select.id);
    expect(select.options[select.selectedIndex].textContent?.trim()).toBe('Keep the largest');

    select.value = '2';
    select.dispatchEvent(new Event('change'));
    expect(fixture.componentInstance.model().mode).toBe('smallest');

    fixture.componentInstance.model.set({ mode: 'none' });
    await fixture.whenStable();
    expect(select.options[select.selectedIndex].textContent?.trim()).toBe('Keep all');
  });

  @Component({
    imports: [UiSelect, ReactiveFormsModule],
    template: `<ui-select aria-label="Number" [options]="options" [formControl]="ctrl" />`,
  })
  class ReactiveHost {
    readonly options = [
      { value: 1, label: 'One' },
      { value: 2, label: 'Two' },
    ];
    readonly ctrl = new FormControl(2);
  }

  it('supports non-string values and disabling with reactive forms', async () => {
    const fixture = TestBed.createComponent(ReactiveHost);
    await fixture.whenStable();
    const select = fixture.nativeElement.querySelector('select') as HTMLSelectElement;
    expect(select.getAttribute('aria-label')).toBe('Number');
    expect(select.options[select.selectedIndex].textContent?.trim()).toBe('Two');
    select.value = '0';
    select.dispatchEvent(new Event('change'));
    expect(fixture.componentInstance.ctrl.value).toBe(1);
    fixture.componentInstance.ctrl.disable();
    await fixture.whenStable();
    expect(select.disabled).toBe(true);
  });
});
