import { FieldError, Settings } from '../../core/api/models';
import { LANGUAGES } from './languages';

/** Form model: nullable strings become '' so text inputs can bind to them. */
export interface SettingsModel extends Omit<Settings, 'tvPath' | 'moviesPath' | 'animePath' | 'animeMoviesPath' | 'anidbUsername'> {
  tvPath: string;
  moviesPath: string;
  animePath: string;
  animeMoviesPath: string;
  anidbUsername: string;
}

export const PATH_FIELDS = ['tvPath', 'moviesPath', 'animePath', 'animeMoviesPath'] as const;
export type PathField = (typeof PATH_FIELDS)[number];

export function toModel(s: Settings): SettingsModel {
  return {
    ...s,
    tvPath: s.tvPath ?? '',
    moviesPath: s.moviesPath ?? '',
    animePath: s.animePath ?? '',
    animeMoviesPath: s.animeMoviesPath ?? '',
    anidbUsername: s.anidbUsername ?? '',
  };
}

const orNull = (v: string) => (v.trim() === '' ? null : v.trim());

export function toSettings(m: SettingsModel): Settings {
  return {
    ...m,
    tvPath: orNull(m.tvPath),
    moviesPath: orNull(m.moviesPath),
    animePath: orNull(m.animePath),
    animeMoviesPath: orNull(m.animeMoviesPath),
    anidbUsername: orNull(m.anidbUsername),
    threads: Number(m.threads),
    anidbClientVersion: Number(m.anidbClientVersion),
    anidbPort: Number(m.anidbPort),
    anidbLocalPort: Number(m.anidbLocalPort),
  };
}

/** Windows drive/UNC or POSIX absolute path. */
export function isAbsolutePath(p: string): boolean {
  return /^([a-zA-Z]:[\\/]|\\\\|\/)/.test(p);
}

export function unknownLanguages(codes: readonly string[]): string[] {
  return codes.filter((c) => !LANGUAGES.some((l) => l.code === c));
}

/** Splits backend field errors into those the form knows and the rest. */
export function partitionFieldErrors(
  errors: readonly FieldError[],
  known: ReadonlySet<string>,
): { mapped: FieldError[]; unmapped: FieldError[] } {
  return {
    mapped: errors.filter((e) => known.has(e.field)),
    unmapped: errors.filter((e) => !known.has(e.field)),
  };
}

/** Which settings section (sidebar index) holds a field, to reveal it after a failed save. */
export const FIELD_TABS: Record<string, number> = {
  tvPath: 0,
  moviesPath: 0,
  animePath: 0,
  animeMoviesPath: 0,
  copyFiles: 1,
  searchSimilarFolders: 1,
  threads: 1,
  preferredSubtitleLanguages: 2,
  subtitleDuplicateSelection: 2,
  anidbEnabled: 3,
  anidbAutoAddToMylist: 3,
  anidbAutoAddAfterLookup: 3,
  anidbSetAsWatched: 3,
  anidbMylistState: 3,
  offlineDbAutoUpdate: 3,
  anidbClientName: 3,
  anidbClientVersion: 3,
  anidbServer: 3,
  anidbPort: 3,
  anidbLocalPort: 3,
  anidbUsername: 4,
  malEnabled: 4,
  theme: 5,
};
