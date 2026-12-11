import { TestBed } from '@angular/core/testing';
import { MyListResult } from '../../core/api/models';
import { TauriApi } from '../../core/api/tauri-api';
import { TAURI } from '../../core/api/tauri-platform';
import { UiToast } from '../../shared/ui';
import { FakeTauri } from '../../testing/fake-tauri';
import { QueueActions } from './queue-actions';

describe('QueueActions MyList', () => {
  let api: { mylistAdd: ReturnType<typeof vi.fn> };
  let toast: { show: ReturnType<typeof vi.fn> };

  function setup() {
    TestBed.configureTestingModule({
      providers: [
        { provide: TAURI, useValue: new FakeTauri() },
        { provide: TauriApi, useValue: api },
        { provide: UiToast, useValue: toast },
      ],
    });
    return TestBed.inject(QueueActions);
  }

  beforeEach(() => {
    api = { mylistAdd: vi.fn() };
    toast = { show: vi.fn() };
  });

  it('adds items one at a time, in order, and reports the combined result', async () => {
    api.mylistAdd.mockImplementation(async (ids: number[]): Promise<MyListResult> => ({ added: ids.length, failed: [] }));
    const actions = setup();
    await actions.mylistAdd([4, 5, 6], false);
    expect(api.mylistAdd.mock.calls).toEqual([
      [[4], false],
      [[5], false],
      [[6], false],
    ]);
    expect(toast.show).toHaveBeenCalledWith('Added to MyList: 3', expect.objectContaining({ tone: 'neutral' }));
  });

  it('exposes progress while running and clears it afterwards', async () => {
    const actions = setup();
    const seen: string[] = [];
    api.mylistAdd.mockImplementation(async (ids: number[]): Promise<MyListResult> => {
      seen.push(JSON.stringify([...(actions.mylistRun()?.done ?? [])]));
      return { added: ids.length, failed: [] };
    });
    await actions.mylistAdd([1, 2], true);
    expect(seen).toEqual(['[]', '[1]']);
    expect(actions.mylistRun()).toBeNull();
  });

  it('records a thrown call as a failure and keeps going', async () => {
    api.mylistAdd
      .mockResolvedValueOnce({ added: 1, failed: [] })
      .mockRejectedValueOnce(new Error('AniDB banned'))
      .mockResolvedValueOnce({ added: 1, failed: [{ id: 3, reason: 'not found' }] });
    const actions = setup();
    await actions.mylistAdd([1, 2, 3], false);
    expect(api.mylistAdd).toHaveBeenCalledTimes(3);
    expect(toast.show).toHaveBeenCalledWith(
      'Added to MyList: 2, 2 failed (AniDB banned; not found)',
      expect.objectContaining({ tone: 'danger' }),
    );
    expect(actions.mylistRun()).toBeNull();
  });

  it('clears the run state even when every call fails', async () => {
    api.mylistAdd.mockRejectedValue(new Error('offline'));
    const actions = setup();
    await actions.mylistAdd([7], true);
    expect(toast.show).toHaveBeenCalledWith('Marked as watched: 0, 1 failed (offline)', expect.objectContaining({ tone: 'danger' }));
    expect(actions.mylistRun()).toBeNull();
  });

  it('toasts and skips the API when there are no ids', async () => {
    const actions = setup();
    await actions.mylistAdd([], false);
    expect(api.mylistAdd).not.toHaveBeenCalled();
    expect(toast.show).toHaveBeenCalledWith('No anime with AniDB data to add', expect.anything());
  });
});
