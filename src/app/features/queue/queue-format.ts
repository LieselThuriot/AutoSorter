import { AddSummary, NodeKind, PlanIssue, ProcessingStatus, TargetKind } from '../../core/api/models';
import { IconName } from '../../shared/icon';

export const KIND_LABELS: Record<NodeKind, string> = {
  tvShow: 'TV show',
  season: 'Season',
  episode: 'TV episode',
  animeShow: 'Anime',
  animeEpisode: 'Anime episode',
  movie: 'Movie',
  animeMovie: 'Anime movie',
  subtitle: 'Subtitle',
};

export const KIND_ICONS: Record<NodeKind, IconName> = {
  tvShow: 'tv',
  season: 'folder',
  episode: 'play',
  animeShow: 'star',
  animeEpisode: 'play',
  movie: 'movie',
  animeMovie: 'star',
  subtitle: 'subtitles',
};

export const TARGET_LABELS: Record<TargetKind, string> = {
  tvEpisode: 'TV episode',
  movie: 'Movie',
  animeEpisode: 'Anime episode',
  animeMovie: 'Anime movie',
};

export type StatusTone = 'neutral' | 'busy' | 'ok' | 'warn' | 'error';

export function statusLabel(status: ProcessingStatus): string {
  switch (status.state) {
    case 'queued':
      return 'Queued';
    case 'hashing':
      return 'Hashing';
    case 'lookingUp':
      return 'Looking up';
    case 'ready':
      return 'Ready';
    case 'needsAniDbData':
      return 'Needs AniDB data';
    case 'needsAttention':
      return 'Needs attention';
    case 'moving':
      return 'Moving';
    case 'done':
      return 'Done';
    case 'failed':
      return 'Failed';
  }
}

export function statusTone(status: ProcessingStatus): StatusTone {
  switch (status.state) {
    case 'ready':
    case 'done':
      return 'ok';
    case 'needsAniDbData':
    case 'needsAttention':
      return 'warn';
    case 'failed':
      return 'error';
    case 'queued':
      return 'neutral';
    default:
      return 'busy';
  }
}

export function statusDetail(status: ProcessingStatus): string | null {
  switch (status.state) {
    case 'needsAniDbData':
      return status.message;
    case 'needsAttention':
      return status.issue;
    case 'failed':
      return status.error;
    default:
      return null;
  }
}

export function issueLabel(issue: PlanIssue): string {
  switch (issue.type) {
    case 'missingLibraryPath':
      return `No ${TARGET_LABELS[issue.kind]} library folder set`;
    case 'needsAniDbData':
      return 'Needs AniDB data';
    case 'subtitleCollision':
      return `Subtitle collision: ${issue.target}`;
    case 'targetExists':
      return `Target already exists: ${issue.path}`;
    case 'duplicateTarget':
      return `Another item has the same target: ${issue.path}`;
    case 'sameAsSource':
      return 'Already in place';
  }
}

export function plural(n: number, one: string, many = `${one}s`): string {
  return `${n} ${n === 1 ? one : many}`;
}

export function actionLabel(copyFiles: boolean, count: number): string {
  return `${copyFiles ? 'Copy' : 'Move'} ${plural(count, 'file')}`;
}

export function addSummaryMessage(s: AddSummary): string {
  const parts = [`Added ${s.added}`];
  if (s.subtitlesAttached) parts.push(`${plural(s.subtitlesAttached, 'subtitle')} attached`);
  parts.push(`skipped ${s.skippedUnsupported} unsupported`);
  if (s.skippedSubtitleLanguages) parts.push(`${plural(s.skippedSubtitleLanguages, 'subtitle')} skipped (not a preferred language)`);
  parts.push(plural(s.duplicates, 'duplicate'));
  if (s.unattachedSubtitles.length) parts.push(`${plural(s.unattachedSubtitles.length, 'unmatched subtitle')}`);
  if (s.errors.length) parts.push(plural(s.errors.length, 'error'));
  return parts.join(', ');
}
