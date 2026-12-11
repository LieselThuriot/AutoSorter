import { DialogRef } from '@angular/cdk/dialog';
import { TestBed } from '@angular/core/testing';
import { TAURI } from '../../core/api/tauri-platform';
import { FakeTauri } from '../../testing/fake-tauri';
import { AboutDialog } from './about-dialog';

describe('AboutDialog', () => {
  let fake: FakeTauri;

  beforeEach(() => {
    fake = new FakeTauri();
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: fake },
        { provide: DialogRef, useValue: { close: () => undefined } },
      ],
    });
  });

  it('renders the version, ordered steps, credits and header without link buttons', async () => {
    const fixture = TestBed.createComponent(AboutDialog);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;

    expect(el.querySelector('ui-dialog-header')!.textContent!.trim()).toBe('AutoSorter');
    expect(el.querySelector('ui-badge')!.textContent!.trim()).toBe('1.2.3');

    const steps = Array.from(el.querySelectorAll('ol.steps > li'));
    expect(steps.map((s) => s.querySelector('strong')!.textContent)).toEqual(['Drop', 'Identify', 'Sorted']);

    expect(el.querySelector('.credits')!.textContent).toBe('Powered by AniDB · MyAnimeList · anime-offline-database');
    expect(el.querySelector('button:not([uiDialogClose])')).toBeNull();
    expect(el.querySelectorAll('a').length).toBe(0);
    expect(fake.urls).toEqual([]);
  });
});
