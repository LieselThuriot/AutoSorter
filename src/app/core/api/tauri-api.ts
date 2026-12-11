import { inject, Service } from '@angular/core';
import {
  AddSummary,
  AniDbStatus,
  ApplyResult,
  ChangeTypeParams,
  CredentialsStatus,
  ItemId,
  LoginResult,
  MalStatusInfo,
  MyListResult,
  OfflineDbStatus,
  PlanPreview,
  RenameScope,
  Settings,
  TargetKind,
  TreeSnapshot,
} from './models';
import { TAURI } from './tauri-platform';

/** Typed wrappers around the backend commands. Rejections carry a `CommandError`. */
@Service()
export class TauriApi {
  private readonly tauri = inject(TAURI);

  private call<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    return this.tauri.invoke<T>(command, args);
  }

  ping() {
    return this.call<string>('ping');
  }
  addPaths(paths: string[]) {
    return this.call<AddSummary>('add_paths', { paths });
  }
  removeItems(ids: ItemId[]) {
    return this.call<number>('remove_items', { ids });
  }
  clearDone() {
    return this.call<number>('clear_done');
  }
  changeType(ids: ItemId[], target: TargetKind, params?: ChangeTypeParams) {
    return this.call<null>('change_type', { ids, target, params: params ?? null });
  }
  rename(id: ItemId, name: string, scope: RenameScope) {
    return this.call<null>('rename', { id, name, scope });
  }
  attachSubtitles(id: ItemId, paths: string[]) {
    return this.call<AddSummary>('attach_subtitles', { id, paths });
  }
  detachSubtitle(id: ItemId, subtitlePath: string) {
    return this.call<null>('detach_subtitle', { id, subtitlePath });
  }
  retryLookup(ids: ItemId[]) {
    return this.call<number>('retry_lookup', { ids });
  }
  getTree() {
    return this.call<TreeSnapshot>('get_tree');
  }
  previewPlan(ids?: ItemId[]) {
    return this.call<PlanPreview>('preview_plan', { ids: ids ?? null });
  }
  apply(ids?: ItemId[]) {
    return this.call<ApplyResult>('apply', { ids: ids ?? null });
  }
  cancel(ids?: ItemId[]) {
    return this.call<number>('cancel', { ids: ids ?? null });
  }
  getSettings() {
    return this.call<Settings>('get_settings');
  }
  saveSettings(settings: Settings) {
    return this.call<Settings>('save_settings', { settings });
  }
  anidbLogin(username: string, password: string, remember: boolean) {
    return this.call<LoginResult>('anidb_login', { username, password, remember });
  }
  anidbLogout() {
    return this.call<AniDbStatus>('anidb_logout');
  }
  anidbStatus() {
    return this.call<AniDbStatus>('anidb_status');
  }
  malLogin() {
    return this.call<MalStatusInfo>('mal_login');
  }
  malCancelLogin() {
    return this.call<boolean>('mal_cancel_login');
  }
  malLogout() {
    return this.call<MalStatusInfo>('mal_logout');
  }
  malStatus() {
    return this.call<MalStatusInfo>('mal_status');
  }
  credentialsStatus() {
    return this.call<CredentialsStatus>('credentials_status');
  }
  offlineDbStatus() {
    return this.call<OfflineDbStatus>('offline_db_status');
  }
  updateOfflineDb() {
    return this.call<OfflineDbStatus>('update_offline_db');
  }
  mylistAdd(ids: ItemId[], watched: boolean) {
    return this.call<MyListResult>('mylist_add', { ids, watched });
  }
}
