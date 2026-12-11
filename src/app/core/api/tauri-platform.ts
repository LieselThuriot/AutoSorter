import { InjectionToken } from '@angular/core';
import { getVersion } from '@tauri-apps/api/app';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { open } from '@tauri-apps/plugin-dialog';
import { openPath, openUrl, revealItemInDir } from '@tauri-apps/plugin-opener';

export type Unlisten = () => void;

export type DragDropPayload =
  | { type: 'enter'; paths: string[] }
  | { type: 'over' }
  | { type: 'drop'; paths: string[] }
  | { type: 'leave' };

export interface OpenDialogOptions {
  multiple?: boolean;
  directory?: boolean;
  title?: string;
  filters?: { name: string; extensions: string[] }[];
}

/** Everything the UI needs from Tauri, behind one token so tests can swap in fakes. */
export interface TauriPlatform {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<Unlisten>;
  onDragDrop(handler: (payload: DragDropPayload) => void): Promise<Unlisten>;
  /** Returns the selected paths (empty when cancelled). */
  openDialog(options: OpenDialogOptions): Promise<string[]>;
  openPath(path: string): Promise<void>;
  revealItemInDir(path: string): Promise<void>;
  openUrl(url: string): Promise<void>;
  getVersion(): Promise<string>;
  minimizeWindow(): Promise<void>;
  toggleMaximizeWindow(): Promise<void>;
  closeWindow(): Promise<void>;
  isWindowMaximized(): Promise<boolean>;
  onWindowResized(handler: () => void): Promise<Unlisten>;
}

export const tauriPlatform: TauriPlatform = {
  invoke: (command, args) => invoke(command, args),
  listen: (event, handler) => listen(event, (e) => handler(e.payload as never)),
  onDragDrop: (handler) =>
    getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      handler(p.type === 'enter' || p.type === 'drop' ? { type: p.type, paths: p.paths } : { type: p.type });
    }),
  openDialog: async (options) => {
    const result = await open(options);
    if (result === null) return [];
    return Array.isArray(result) ? result : [result];
  },
  openPath: (path) => openPath(path),
  revealItemInDir: (path) => revealItemInDir(path),
  openUrl: (url) => openUrl(url),
  getVersion: () => getVersion(),
  minimizeWindow: () => getCurrentWindow().minimize(),
  toggleMaximizeWindow: () => getCurrentWindow().toggleMaximize(),
  closeWindow: () => getCurrentWindow().close(),
  isWindowMaximized: () => getCurrentWindow().isMaximized(),
  onWindowResized: (handler) => getCurrentWindow().onResized(() => handler()),
};

export const TAURI = new InjectionToken<TauriPlatform>('TAURI', {
  providedIn: 'root',
  factory: () => tauriPlatform,
});
