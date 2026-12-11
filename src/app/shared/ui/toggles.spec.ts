import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { FormControl, ReactiveFormsModule } from '@angular/forms';
import { form, FormField } from '@angular/forms/signals';
import { UiCheckbox } from './checkbox';
import { UiSwitch } from './switch';

const key = (el: Element, k: string) =>
  el.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));

describe('UiSwitch', () => {
  @Component({
    imports: [UiSwitch, FormField],
    template: `<ui-switch [formField]="f.enabled">Look up anime</ui-switch>`,
  })
  class Host {
    readonly model = signal({ enabled: false });
    readonly f = form(this.model);
  }

  async function setup() {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    return { fixture, el, sw: el.querySelector<HTMLButtonElement>('[role=switch]')! };
  }

  it('renders an accessible switch labelled by its content', async () => {
    const { el, sw } = await setup();
    expect(sw.getAttribute('aria-checked')).toBe('false');
    expect(el.querySelector('label')!.htmlFor).toBe(sw.id);
    expect(el.querySelector('label')!.textContent).toBe('Look up anime');
  });

  it('toggles on click, Space and Enter and writes the form value', async () => {
    const { fixture, sw } = await setup();
    sw.click();
    await fixture.whenStable();
    expect(fixture.componentInstance.model().enabled).toBe(true);
    expect(sw.getAttribute('aria-checked')).toBe('true');
    key(sw, ' ');
    await fixture.whenStable();
    expect(fixture.componentInstance.model().enabled).toBe(false);
    key(sw, 'Enter');
    await fixture.whenStable();
    expect(fixture.componentInstance.model().enabled).toBe(true);
  });

  it('reflects model changes', async () => {
    const { fixture, sw } = await setup();
    fixture.componentInstance.model.set({ enabled: true });
    await fixture.whenStable();
    expect(sw.getAttribute('aria-checked')).toBe('true');
  });
});

describe('UiCheckbox', () => {
  @Component({
    imports: [UiCheckbox, ReactiveFormsModule],
    template: `<ui-checkbox [formControl]="ctrl">Remember</ui-checkbox>`,
  })
  class Host {
    readonly ctrl = new FormControl(true);
  }

  async function setup() {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    return { fixture, el, box: el.querySelector<HTMLButtonElement>('[role=checkbox]')! };
  }

  it('renders the control value', async () => {
    const { box, el } = await setup();
    expect(box.getAttribute('aria-checked')).toBe('true');
    expect(el.querySelector('label')!.htmlFor).toBe(box.id);
  });

  it('toggles with Space (not Enter) and on click', async () => {
    const { fixture, box } = await setup();
    key(box, ' ');
    expect(fixture.componentInstance.ctrl.value).toBe(false);
    key(box, 'Enter');
    expect(fixture.componentInstance.ctrl.value).toBe(false);
    box.click();
    await fixture.whenStable();
    expect(fixture.componentInstance.ctrl.value).toBe(true);
    expect(box.getAttribute('aria-checked')).toBe('true');
  });

  it('is disabled with the control', async () => {
    const { fixture, box } = await setup();
    fixture.componentInstance.ctrl.disable();
    await fixture.whenStable();
    expect(box.disabled).toBe(true);
    key(box, ' ');
    expect(fixture.componentInstance.ctrl.value).toBe(true);
  });
});
