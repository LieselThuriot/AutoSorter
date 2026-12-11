import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { form, FormField } from '@angular/forms/signals';
import { UiField } from './field';
import { UiTagInput } from './tag-input';

describe('UiTagInput', () => {
  @Component({
    imports: [UiField, UiTagInput, FormField],
    template: `
      <ui-field label="Languages" hint="Only these are kept">
        <ui-tag-input [options]="options" [formField]="f.langs" placeholder="Add language" />
      </ui-field>
    `,
  })
  class Host {
    readonly options = [
      { value: 'en', label: 'English (en)' },
      { value: 'ja', label: 'Japanese (ja)' },
      { value: 'nl', label: 'Dutch (nl)' },
      { value: 'de', label: 'German (de)' },
    ];
    readonly model = signal({ langs: ['en'] });
    readonly f = form(this.model);
  }

  async function setup() {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    const input = el.querySelector<HTMLInputElement>('input[role=combobox]')!;
    const langs = () => fixture.componentInstance.model().langs;
    const type = async (text: string) => {
      input.value = text;
      input.dispatchEvent(new Event('input'));
      await fixture.whenStable();
    };
    const key = async (k: string) => {
      input.dispatchEvent(new KeyboardEvent('keydown', { key: k, cancelable: true }));
      await fixture.whenStable();
    };
    const options = () => [...document.querySelectorAll<HTMLElement>('[role=option]')];
    return { fixture, el, input, langs, type, key, options };
  }

  it('renders tags with labels, remove buttons and field association', async () => {
    const { el, input } = await setup();
    expect(el.querySelector('.ui-tag')!.textContent).toContain('English (en)');
    expect(el.querySelector('.ui-tag button')!.getAttribute('aria-label')).toBe(
      'Remove English (en)',
    );
    expect(el.querySelector('label')!.htmlFor).toBe(input.id);
    expect(input.getAttribute('aria-describedby')).toBe(el.querySelector('.ui-field__hint')!.id);
  });

  it('filters suggestions by typing and excludes chosen values', async () => {
    const { input, type, options } = await setup();
    await type('e');
    expect(input.getAttribute('aria-expanded')).toBe('true');
    expect(options().map((o) => o.textContent!.trim())).toEqual(['Japanese (ja)', 'German (de)']);
    await type('ger');
    expect(options().map((o) => o.textContent!.trim())).toEqual(['German (de)']);
  });

  it('adds with arrows + Enter and removes the last tag with Backspace', async () => {
    const { input, type, key, langs, options } = await setup();
    await type('');
    await key('ArrowDown');
    expect(input.getAttribute('aria-activedescendant')).toBe(options()[1].id);
    expect(options()[1].getAttribute('aria-selected')).toBe('true');
    await key('Enter');
    expect(langs()).toEqual(['en', 'nl']);
    expect(input.value).toBe('');
    await key('Backspace');
    expect(langs()).toEqual(['en']);
  });

  it('adds an exact typed code and ignores unknown values', async () => {
    const { type, key, langs } = await setup();
    await type('DE');
    await key('Enter');
    expect(langs()).toEqual(['en', 'de']);
    await type('xx');
    await key('Enter');
    expect(langs()).toEqual(['en', 'de']);
  });

  it('adds on option mousedown and removes via the remove button', async () => {
    const { fixture, el, type, langs, options } = await setup();
    await type('ja');
    options()[0].dispatchEvent(new MouseEvent('mousedown', { cancelable: true }));
    await fixture.whenStable();
    expect(langs()).toEqual(['en', 'ja']);
    el.querySelector<HTMLButtonElement>('.ui-tag button')!.click();
    await fixture.whenStable();
    expect(langs()).toEqual(['ja']);
  });

  it('closes suggestions on Escape', async () => {
    const { input, type, key } = await setup();
    await type('d');
    expect(input.getAttribute('aria-expanded')).toBe('true');
    await key('Escape');
    expect(input.getAttribute('aria-expanded')).toBe('false');
  });
});
