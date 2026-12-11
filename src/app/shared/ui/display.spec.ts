import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { UiBadge } from './badge';
import { UiCard, UiCardActions } from './card';
import { UiProgress } from './progress';

describe('UiProgress', () => {
  @Component({
    imports: [UiProgress],
    template: `<ui-progress aria-label="Moving" [value]="value()" />`,
  })
  class Host {
    readonly value = signal<number | null>(42.4);
  }

  it('renders determinate and indeterminate progressbars', async () => {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const bar = fixture.nativeElement.querySelector('[role=progressbar]') as HTMLElement;
    expect(bar.getAttribute('aria-label')).toBe('Moving');
    expect(bar.getAttribute('aria-valuenow')).toBe('42');
    expect(bar.getAttribute('aria-valuemax')).toBe('100');
    fixture.componentInstance.value.set(null);
    await fixture.whenStable();
    expect(bar.hasAttribute('aria-valuenow')).toBe(false);
    expect(bar.classList).toContain('ui-progress--indeterminate');
  });
});

describe('UiBadge', () => {
  @Component({
    imports: [UiBadge],
    template: `<ui-badge>Plain</ui-badge><ui-badge tone="danger">Failed</ui-badge>`,
  })
  class Host {}

  it('applies tones', async () => {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const [plain, failed] = fixture.nativeElement.querySelectorAll('ui-badge') as HTMLElement[];
    expect(plain.classList).toContain('ui-badge--neutral');
    expect(failed.classList).toContain('ui-badge--danger');
    expect(failed.textContent).toBe('Failed');
  });
});

describe('UiCard', () => {
  @Component({
    imports: [UiCard, UiCardActions],
    template: `
      <ui-card heading="AniDB"><button uiCardActions type="button">Log in</button>Body</ui-card>
      <ui-card>Only body</ui-card>
    `,
  })
  class Host {}

  it('renders heading and actions only when given', async () => {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const [withHeader, plain] = fixture.nativeElement.querySelectorAll('ui-card') as HTMLElement[];
    expect(withHeader.querySelector('h3')!.textContent).toBe('AniDB');
    expect(withHeader.querySelector('header .ui-card-actions')!.textContent).toBe('Log in');
    expect(withHeader.querySelector('.ui-card__body')!.textContent).toBe('Body');
    expect(plain.querySelector('header')).toBeNull();
  });
});
