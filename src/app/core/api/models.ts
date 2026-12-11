// TypeScript mirrors of the serialized (camelCase) Rust types in src-tauri/src.

export type ItemId = number;

export interface FieldError {
  field: string;
  message: string;
}

export interface CommandError {
  code: string;
  message: string;
  fields?: FieldError[];
}

export function isCommandError(value: unknown): value is CommandError {
  return (
    typeof value === 'object' &&
    value !== null &&
    typeof (value as CommandError).code === 'string' &&
    typeof (value as CommandError).message === 'string'
  );
}

export function errorMessage(value: unknown): string {
  if (isCommandError(value)) return value.message;
  if (value instanceof Error) return value.message;
  return String(value);
}

export type TargetKind = 'tvEpisode' | 'movie' | 'animeEpisode' | 'animeMovie';

export type MediaKind =
  | { type: 'tvEpisode'; show: string; season: number; episodes: number[] }
  | { type: 'movie'; title: string; year: number | null }
  | { type: 'animeEpisode'; show: string; episode: string }
  | { type: 'animeMovie'; title: string };

export interface AnimeFileInfo {
  romaji: string;
  english: string;
  epno: string;
  episodeEnglish: string;
  groupName: string;
  source: string;
  videoResolution: string;
  videoCodec: string;
  crc32: string;
}

export interface OfflineExtras {
  title: string;
  thumbnail: string | null;
  malId: number | null;
  anidbId: number | null;
  totalEpisodes: number;
}

export interface FileHashes {
  size: number;
  ed2k: string;
  crc32: string;
}

export type AniDbReason = 'disabled' | 'loginRequired' | 'notFound' | 'cancelled' | 'error';

export type ProcessingStatus =
  | { state: 'queued' }
  | { state: 'hashing'; progress: number }
  | { state: 'lookingUp' }
  | { state: 'ready' }
  | { state: 'needsAniDbData'; reason: AniDbReason; message: string }
  | { state: 'needsAttention'; issue: string }
  | { state: 'moving' }
  | { state: 'done' }
  | { state: 'failed'; error: string };

export type StatusState = ProcessingStatus['state'];

export type PlanIssue =
  | { type: 'missingLibraryPath'; kind: TargetKind }
  | { type: 'needsAniDbData' }
  | { type: 'subtitleCollision'; target: string }
  | { type: 'targetExists'; path: string }
  | { type: 'duplicateTarget'; path: string; other: ItemId }
  | { type: 'sameAsSource' };

export type NodeKind =
  | 'tvShow'
  | 'season'
  | 'episode'
  | 'animeShow'
  | 'animeEpisode'
  | 'movie'
  | 'animeMovie'
  | 'subtitle';

export interface ItemDetails {
  kind: MediaKind;
  animeInfo: AnimeFileInfo | null;
  extras: OfflineExtras | null;
  hashes: FileHashes | null;
  droppedSubtitles: string[];
  /** Current file stem (custom name if renamed, else the source file stem). */
  stem: string;
}

/** What a rename applies to: the single item or its whole group (show). */
export type RenameScope = 'item' | 'group';

export interface SubtitleDetails {
  path: string;
  language: string;
  languageName: string;
  unknownLanguage: boolean;
  dropped: boolean;
}

export interface TreeNode {
  id: string;
  kind: NodeKind;
  label: string;
  itemId: ItemId | null;
  itemIds: ItemId[];
  status: ProcessingStatus | null;
  source: string | null;
  destination: string | null;
  issues: PlanIssue[];
  errors: string[];
  canRename: boolean;
  item: ItemDetails | null;
  subtitle: SubtitleDetails | null;
  children: TreeNode[];
}

export interface TreeCounts {
  total: number;
  processing: number;
  ready: number;
  needsAniDbData: number;
  needsAttention: number;
  done: number;
  failed: number;
  actionable: number;
}

export interface TreeSnapshot {
  roots: TreeNode[];
  counts: TreeCounts;
  applying: boolean;
}

export interface PathError {
  path: string;
  message: string;
}

export interface AddSummary {
  added: number;
  subtitlesAttached: number;
  unattachedSubtitles: string[];
  skippedUnsupported: number;
  /** Subtitles not in the preferred subtitle languages (not added). */
  skippedSubtitleLanguages: number;
  duplicates: number;
  errors: PathError[];
}

export interface ChangeTypeParams {
  show?: string;
  title?: string;
  season?: number;
  episode?: string;
  year?: number;
}

export interface SubtitleMove {
  source: string;
  destination: string;
  language: string;
}

export interface PlanEntry {
  itemId: ItemId;
  label: string;
  status: ProcessingStatus;
  source: string;
  destination: string | null;
  subtitleMoves: SubtitleMove[];
  droppedSubtitles: string[];
  issues: PlanIssue[];
  issueMessages: string[];
  willApply: boolean;
}

export interface PlanPreview {
  entries: PlanEntry[];
  actionable: number;
  blocked: number;
  copyFiles: boolean;
}

export interface ItemOutcome {
  id: ItemId;
  reason: string;
}

export interface ApplyResult {
  moved: number;
  copied: number;
  skipped: ItemOutcome[];
  failed: ItemOutcome[];
  warnings: ItemOutcome[];
}

export type SubtitleDuplicateSelection = 'none' | 'largest' | 'smallest';
export type AnimeState = 'unknown' | 'internal' | 'external' | 'deleted' | 'remote';
export type Theme = 'system' | 'light' | 'dark';

export interface Settings {
  tvPath: string | null;
  moviesPath: string | null;
  animePath: string | null;
  animeMoviesPath: string | null;
  copyFiles: boolean;
  searchSimilarFolders: boolean;
  threads: number;
  preferredSubtitleLanguages: string[];
  subtitleDuplicateSelection: SubtitleDuplicateSelection;
  anidbEnabled: boolean;
  anidbAutoAddToMylist: boolean;
  anidbAutoAddAfterLookup: boolean;
  anidbSetAsWatched: boolean;
  anidbMylistState: AnimeState;
  anidbClientName: string;
  anidbClientVersion: number;
  anidbServer: string;
  anidbPort: number;
  anidbLocalPort: number;
  anidbUsername: string | null;
  malEnabled: boolean;
  offlineDbAutoUpdate: boolean;
  theme: Theme;
}

export type AniDbConnState = 'disabled' | 'loggedOut' | 'ready' | 'loggingIn' | 'loggedIn' | 'loginRequired';

export interface AniDbStatus {
  enabled: boolean;
  username: string | null;
  state: AniDbConnState;
  message: string | null;
  passwordAvailable: boolean;
}

export interface LoginResult {
  status: AniDbStatus;
  remembered: boolean;
  requeued: number;
}

export interface MalStatusInfo {
  enabled: boolean;
  connected: boolean;
  loggingIn: boolean;
}

export interface CredentialsStatus {
  keyringAvailable: boolean;
  anidbSaved: boolean;
  malConnected: boolean;
}

export type OfflineDbState = 'notLoaded' | 'loading' | 'downloading' | 'ready' | 'error';

export interface OfflineDbStatus {
  state: OfflineDbState;
  entries: number;
  message: string | null;
  path: string | null;
}

export interface MyListResult {
  added: number;
  failed: ItemOutcome[];
}

// Events
export type ProgressPhase = 'hashing' | 'copying';

export interface ItemProgress {
  id: ItemId;
  phase: ProgressPhase;
  progress: number;
}

export interface ApplyProgress {
  done: number;
  total: number;
  current: string | null;
}

export interface LoginRequired {
  reason: 'missingCredentials' | 'authFailed';
  message: string;
}

export interface Notification {
  level: 'info' | 'warning' | 'error';
  message: string;
}

export const EVENTS = {
  treeChanged: 'tree-changed',
  itemProgress: 'item-progress',
  applyProgress: 'apply-progress',
  anidbLoginRequired: 'anidb-login-required',
  anidbStatus: 'anidb-status',
  malStatus: 'mal-status',
  offlineDbStatus: 'offline-db-status',
  notification: 'notification',
} as const;
