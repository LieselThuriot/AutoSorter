import { TestBed } from '@angular/core/testing';
import { UiToast } from '../../shared/ui';
import { FakeTauri } from '../../testing/fake-tauri';
import { sampleRoots, snapshot } from '../../testing/fixtures';
import { TAURI } from '../../core/api/tauri-platform';
import { ActionBar, applyScope } from './action-bar';
import { QueueActions } from './queue-actions';
import { actionLabel, addSummaryMessage } from './queue-format';

describe('action bar logic', () => {
  it('labels Move vs Copy with pluralised counts', () => {
    expect(actionLabel(false, 1)).toBe('Move 1 file');
    expect(actionLabel(true, 3)).toBe('Copy 3 files');
    expect(actionLabel(false, 0)).toBe('Move 0 files');
  });

  it('applies the selection when present, else everything actionable', () => {
    expect(applyScope([4, 5], 9)).toEqual({ ids: [4, 5], count: 2 });
    expect(applyScope([], 9)).toEqual({ ids: undefined, count: 9 });
  });

  it('summarises add results', () => {
    expect(
      addSummaryMessage({
        added: 2,
        subtitlesAttached: 0,
        unattachedSubtitles: ['x'],
        skippedUnsupported: 1,
        skippedSubtitleLanguages: 0,
        duplicates: 3,
        errors: [],
      }),
    ).toBe('Added 2, skipped 1 unsupported, 3 duplicates, 1 unmatched subtitle');
    expect(
      addSummaryMessage({
        added: 1,
        subtitlesAttached: 1,
        unattachedSubtitles: [],
        skippedUnsupported: 0,
        skippedSubtitleLanguages: 2,
        duplicates: 0,
        errors: [],
      }),
    ).toBe('Added 1, 1 subtitle attached, skipped 0 unsupported, 2 subtitles skipped (not a preferred language), 0 duplicates');
  });
});

describe('ActionBar', () => {
  it('uses the selection, copy mode and calls apply with selected ids', async () => {
    const actions = { apply: vi.fn(), cancel: vi.fn() };
    TestBed.configureTestingModule({ providers: [{ provide: QueueActions, useValue: actions }] });
    const fixture = TestBed.createComponent(ActionBar);
    const roots = sampleRoots();
    fixture.componentRef.setInput('roots', roots);
    fixture.componentRef.setInput('counts', snapshot().counts);
    await fixture.whenStable();
    expect(fixture.componentInstance.label()).toBe('Move 3 files');
    fixture.componentRef.setInput('copyFiles', true);
    fixture.componentRef.setInput('selectedNodes', [roots[1]]);
    await fixture.whenStable();
    const button = (fixture.nativeElement as HTMLElement).querySelector<HTMLButtonElement>('button.primary');
    expect(button?.textContent).toContain('Copy 1 file');
    button?.click();
    expect(actions.apply).toHaveBeenCalledWith([3]);
  });

  it('previews the plan for the same scope the Move button applies', async () => {
    const actions = { apply: vi.fn(), cancel: vi.fn(), previewPlan: vi.fn() };
    TestBed.configureTestingModule({ providers: [{ provide: QueueActions, useValue: actions }] });
    const fixture = TestBed.createComponent(ActionBar);
    const roots = sampleRoots();
    fixture.componentRef.setInput('roots', roots);
    fixture.componentRef.setInput('counts', snapshot().counts);
    await fixture.whenStable();
    fixture.componentInstance.preview();
    expect(actions.previewPlan).toHaveBeenLastCalledWith(undefined);
    fixture.componentRef.setInput('selectedNodes', [roots[1]]);
    await fixture.whenStable();
    fixture.componentInstance.preview();
    expect(actions.previewPlan).toHaveBeenLastCalledWith([3]);
  });

  it('shows progress and Cancel while applying', async () => {
    const actions = { apply: vi.fn(), cancel: vi.fn() };
    TestBed.configureTestingModule({ providers: [{ provide: QueueActions, useValue: actions }] });
    const fixture = TestBed.createComponent(ActionBar);
    fixture.componentRef.setInput('roots', []);
    fixture.componentRef.setInput('counts', snapshot().counts);
    fixture.componentRef.setInput('applying', true);
    fixture.componentRef.setInput('applyProgress', { done: 1, total: 4, current: 'C:\\a.mkv' });
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    expect(el.textContent).toContain('Moving 1 of 4');
    el.querySelector('button')?.click();
    expect(actions.cancel).toHaveBeenCalled();
  });
});

describe('QueueActions', () => {
  it('adds dropped paths in one batch and reports the summary', async () => {
    const fake = new FakeTauri();
    fake.responses['add_paths'] = () => ({
      added: 2,
      subtitlesAttached: 1,
      unattachedSubtitles: [],
      skippedUnsupported: 0,
      skippedSubtitleLanguages: 0,
      duplicates: 0,
      errors: [],
    });
    const toast = { show: vi.fn() };
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: fake },
        { provide: UiToast, useValue: toast },
      ],
    });
    await TestBed.inject(QueueActions).addPaths(['C:\\a', 'C:\\b.mkv']);
    expect(fake.calls).toEqual([{ command: 'add_paths', args: { paths: ['C:\\a', 'C:\\b.mkv'] } }]);
    expect(toast.show.mock.calls[0][0]).toContain('Added 2');
  });

  it('shows backend errors as a toast', async () => {
    const fake = new FakeTauri();
    fake.responses['clear_done'] = () => Promise.reject({ code: 'x', message: 'nope' });
    const toast = { show: vi.fn() };
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: fake },
        { provide: UiToast, useValue: toast },
      ],
    });
    await TestBed.inject(QueueActions).clearDone();
    expect(toast.show.mock.calls[0][0]).toBe('Could not clear: nope');
  });
});
