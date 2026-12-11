import { Component, inject, signal } from '@angular/core';
import { FieldTree, form, FormField, min, required, submit, validate } from '@angular/forms/signals';
import { ChangeTypeParams, TreeNode } from '../../../core/api/models';
import { mediaNodes } from '../tree-model';
import { UI_DIALOG_DATA, UiButton, UiDialogActions, UiDialogContent, UiDialogHeader, UiDialogRef, UiField, UiInput } from '../../../shared/ui';

export interface TvEpisodeModel {
  show: string;
  season: number;
  episode: string;
}

const EPISODES = /^\s*\d+(\s*-\s*\d+)?(\s*,\s*\d+(\s*-\s*\d+)?)*\s*$/;

/** Best-effort defaults from the first selected media item. */
export function prefillTvEpisode(nodes: readonly TreeNode[]): TvEpisodeModel {
  const kind = mediaNodes(nodes)[0]?.item?.kind;
  switch (kind?.type) {
    case 'tvEpisode':
      return { show: kind.show, season: kind.season, episode: kind.episodes.join(', ') };
    case 'animeEpisode':
      return { show: kind.show, season: 1, episode: /^\d+$/.test(kind.episode) ? String(Number(kind.episode)) : '' };
    case 'movie':
    case 'animeMovie':
      return { show: kind.title, season: 1, episode: '' };
    default:
      return { show: nodes[0]?.label ?? '', season: 1, episode: '' };
  }
}

export function toChangeTypeParams(m: TvEpisodeModel): ChangeTypeParams {
  const params: ChangeTypeParams = { show: m.show.trim(), season: m.season };
  if (m.episode.trim()) params.episode = m.episode.trim();
  return params;
}

@Component({
  selector: 'app-tv-episode-dialog',
  imports: [UiDialogHeader, UiDialogContent, UiDialogActions, UiButton, UiField, UiInput, FormField],
  template: `
    <ui-dialog-header>Change to TV episode</ui-dialog-header>
    <form (submit)="save($event)" novalidate>
      <ui-dialog-content class="fields">
        <ui-field label="Show" [error]="errorOf(f.show)">
          <input uiInput [formField]="f.show" autocomplete="off" />
        </ui-field>
        <div class="row">
          <ui-field label="Season" [error]="errorOf(f.season)">
            <input uiInput type="number" [formField]="f.season" />
          </ui-field>
          <ui-field label="Episode(s)" hint="e.g. 3, 1-2 or 4, 5" [error]="errorOf(f.episode)">
            <input uiInput [formField]="f.episode" autocomplete="off" />
          </ui-field>
        </div>
      </ui-dialog-content>
      <ui-dialog-actions>
        <button uiButton="secondary" type="button" (click)="ref.close()">Cancel</button>
        <button uiButton="primary" type="submit">Apply</button>
      </ui-dialog-actions>
    </form>
  `,
  styles: `
    .fields {
      display: flex;
      flex-direction: column;
      gap: var(--as-space-3);
    }
    .row {
      display: flex;
      gap: var(--as-space-3);
    }
    .row ui-field {
      flex: 1;
    }
  `,
})
export class TvEpisodeDialog {
  protected readonly ref = inject<UiDialogRef<ChangeTypeParams, TvEpisodeDialog>>(UiDialogRef);
  protected readonly model = signal<TvEpisodeModel>(inject<TvEpisodeModel>(UI_DIALOG_DATA));
  protected readonly f = form(this.model, (p) => {
    validate(p.show, ({ value }) => (value().trim() ? undefined : { kind: 'required', message: 'Show is required' }));
    required(p.season, { message: 'Season is required' });
    min(p.season, 0, { message: 'Season must be 0 or higher' });
    validate(p.episode, ({ value }) =>
      value().trim() === '' || EPISODES.test(value()) ? undefined : { kind: 'pattern', message: 'Use numbers, ranges (1-2) or lists (1, 2)' },
    );
  });

  protected errorOf<T>(field: FieldTree<T>): string | null {
    const state = field();
    return state.touched() ? (state.errors()[0]?.message ?? null) : null;
  }

  protected save(event: Event): void {
    event.preventDefault();
    void submit(this.f, async () => {
      this.ref.close(toChangeTypeParams(this.model()));
      return undefined;
    });
  }
}
