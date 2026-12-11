import { inject, Service, signal } from '@angular/core';
import { firstValueFrom } from 'rxjs';
import { AddSummary, ApplyResult, ChangeTypeParams, errorMessage, ItemId, ItemOutcome, TargetKind, TreeNode } from '../../core/api/models';
import { TauriApi } from '../../core/api/tauri-api';
import { TAURI } from '../../core/api/tauri-platform';
import { addSummaryMessage, plural } from './queue-format';
import { indexNodes, MyListState, planRemoval, renameTarget } from './tree-model';
import { EventsService } from '../../core/events.service';
import { UiDialog, UiToast } from '../../shared/ui';

export const SUBTITLE_EXTENSIONS = ['srt', 'ass', 'ssa', 'sub', 'vtt'];

/** Queue commands with user feedback (toasts/dialogs). Dialog components are loaded lazily. */
@Service()
export class QueueActions {
  private readonly api = inject(TauriApi);
  private readonly tauri = inject(TAURI);
  private readonly toasts = inject(UiToast);
  private readonly dialog = inject(UiDialog);
  private readonly events = inject(EventsService);
  private readonly mylistState = signal<MyListState | null>(null);
  /** Items of the MyList run in progress (null when idle). */
  readonly mylistRun = this.mylistState.asReadonly();

  private toast(message: string, error = false): void {
    this.toasts.show(message, { action: 'Dismiss', duration: error ? 0 : 5000, tone: error ? 'danger' : 'neutral' });
  }

  private async run<T>(action: () => Promise<T>, failure: string): Promise<T | undefined> {
    try {
      return await action();
    } catch (e) {
      this.toast(`${failure}: ${errorMessage(e)}`, true);
      return undefined;
    }
  }

  private reportAdd(summary: AddSummary | undefined): void {
    if (summary) this.toast(addSummaryMessage(summary), summary.errors.length > 0);
  }

  async addPaths(paths: string[]): Promise<void> {
    if (paths.length === 0) return;
    this.reportAdd(await this.run(() => this.api.addPaths(paths), 'Could not add files'));
  }

  async addFiles(): Promise<void> {
    const paths = await this.run(() => this.tauri.openDialog({ multiple: true, title: 'Add files' }), 'Could not open the file picker');
    if (paths) await this.addPaths(paths);
  }

  async addFolders(): Promise<void> {
    const paths = await this.run(
      () => this.tauri.openDialog({ multiple: true, directory: true, title: 'Add folders' }),
      'Could not open the folder picker',
    );
    if (paths) await this.addPaths(paths);
  }

  async remove(nodes: readonly TreeNode[]): Promise<void> {
    const plan = planRemoval(nodes);
    if (plan.itemIds.length) await this.run(() => this.api.removeItems(plan.itemIds), 'Could not remove items');
    for (const s of plan.subtitles) {
      await this.run(() => this.api.detachSubtitle(s.itemId, s.path), 'Could not detach subtitle');
    }
  }

  async rename(node: TreeNode): Promise<void> {
    const id = node.itemId ?? node.itemIds[0];
    if (!node.canRename || id === undefined) return;
    const current = renameTarget(node);
    const { RenameDialog } = await import('./dialogs/rename-dialog');
    const ref = this.dialog.open(RenameDialog, { data: current, width: '440px' });
    const name: unknown = await firstValueFrom(ref.closed);
    if (typeof name !== 'string' || name.trim() === '' || name.trim() === current.name) return;
    // Show/season nodes rename the whole show; a TV episode node renames just that file.
    await this.run(() => this.api.rename(id, name.trim(), current.scope), 'Could not rename');
  }

  async changeType(ids: ItemId[], target: TargetKind, nodes: readonly TreeNode[]): Promise<void> {
    if (ids.length === 0) return;
    if (target === 'tvEpisode') {
      const { TvEpisodeDialog, prefillTvEpisode } = await import('./dialogs/tv-episode-dialog');
      const ref = this.dialog.open<InstanceType<typeof TvEpisodeDialog>, unknown, ChangeTypeParams>(TvEpisodeDialog, { data: prefillTvEpisode(nodes), width: '440px' });
      const params = await firstValueFrom(ref.closed);
      if (!params) return;
      await this.run(() => this.api.changeType(ids, target, params), 'Could not change type');
      return;
    }
    await this.run(() => this.api.changeType(ids, target), 'Could not change type');
  }

  async attachSubtitles(itemId: ItemId): Promise<void> {
    const paths = await this.run(
      () =>
        this.tauri.openDialog({
          multiple: true,
          title: 'Add subtitles',
          filters: [{ name: 'Subtitles', extensions: SUBTITLE_EXTENSIONS }],
        }),
      'Could not open the file picker',
    );
    if (!paths?.length) return;
    this.reportAdd(await this.run(() => this.api.attachSubtitles(itemId, paths), 'Could not add subtitles'));
  }

  async retry(ids: ItemId[]): Promise<void> {
    if (ids.length === 0) return;
    const n = await this.run(() => this.api.retryLookup(ids), 'Could not retry');
    if (n !== undefined) this.toast(`Retrying ${plural(n, 'item')}`);
  }

  async mylistAdd(ids: ItemId[], watched: boolean): Promise<void> {
    if (ids.length === 0) {
      this.toast('No anime with AniDB data to add');
      return;
    }
    let added = 0;
    const failed: ItemOutcome[] = [];
    this.mylistState.set({ ids: new Set(ids), done: new Set() });
    try {
      for (const id of ids) {
        try {
          const r = await this.api.mylistAdd([id], watched);
          added += r.added;
          failed.push(...r.failed);
        } catch (e) {
          failed.push({ id, reason: errorMessage(e) });
        }
        this.mylistState.update((s) => (s ? { ...s, done: new Set([...s.done, id]) } : s));
      }
    } finally {
      this.mylistState.set(null);
    }
    const failedText = failed.length ? `, ${failed.length} failed (${failed.map((f) => f.reason).join('; ')})` : '';
    this.toast(`${watched ? 'Marked as watched' : 'Added to MyList'}: ${added}${failedText}`, failed.length > 0);
  }

  async openFile(path: string | null): Promise<void> {
    if (path) await this.run(() => this.tauri.openPath(path), 'Could not open file');
  }

  async reveal(path: string | null): Promise<void> {
    if (path) await this.run(() => this.tauri.revealItemInDir(path), 'Could not show in folder');
  }

  async clearDone(): Promise<void> {
    const n = await this.run(() => this.api.clearDone(), 'Could not clear');
    if (n !== undefined) this.toast(`Cleared ${plural(n, 'item')}`);
  }

  async apply(ids?: ItemId[]): Promise<ApplyResult | undefined> {
    const result = await this.run(() => this.api.apply(ids), 'Apply failed');
    if (!result) return undefined;
    const problems = result.failed.length + result.skipped.length + result.warnings.length;
    if (problems === 0) {
      this.toast(`Moved ${result.moved}, copied ${result.copied}`);
    } else {
      const { ApplyResultDialog } = await import('./dialogs/apply-result-dialog');
      const labels: Record<ItemId, string> = {};
      for (const n of indexNodes(this.events.tree()?.roots ?? []).values()) {
        if (n.itemId !== null && n.kind !== 'subtitle') labels[n.itemId] = n.label;
      }
      this.dialog.open(ApplyResultDialog, { data: { result, labels }, width: '640px' });
    }
    return result;
  }

  async cancel(): Promise<void> {
    await this.run(() => this.api.cancel(), 'Could not cancel');
  }

  async previewPlan(ids?: ItemId[]): Promise<void> {
    const preview = await this.run(() => this.api.previewPlan(ids), 'Could not build the plan');
    if (!preview) return;
    const { PlanPreviewDialog } = await import('./dialogs/plan-preview-dialog');
    this.dialog.open(PlanPreviewDialog, { data: preview, width: '900px' });
  }
}
