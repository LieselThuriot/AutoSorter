import { DragDropPayload, TauriPlatform, Unlisten } from '../core/api/tauri-platform';

type Handler = (payload: unknown) => void;

/** In-memory TauriPlatform for unit tests. */
export class FakeTauri implements TauriPlatform {
  readonly calls: { command: string; args?: Record<string, unknown> }[] = [];
  readonly handlers = new Map<string, Handler[]>();
  dragDropHandler: ((p: DragDropPayload) => void) | null = null;
  unlistened: string[] = [];
  responses: Record<string, (args?: Record<string, unknown>) => unknown> = {};
  dialogResult: string[] = [];
  opened: string[] = [];
  revealed: string[] = [];
  urls: string[] = [];
  windowCalls: string[] = [];
  maximized = false;
  resizedHandler: (() => void) | null = null;

  async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    this.calls.push({ command, args });
    const r = this.responses[command];
    if (!r) return null as T;
    return (await r(args)) as T;
  }

  async listen<T>(event: string, handler: (payload: T) => void): Promise<Unlisten> {
    const list = this.handlers.get(event) ?? [];
    list.push(handler as Handler);
    this.handlers.set(event, list);
    return () => {
      this.unlistened.push(event);
      this.handlers.set(event, (this.handlers.get(event) ?? []).filter((h) => h !== handler));
    };
  }

  emit(event: string, payload: unknown): void {
    for (const h of this.handlers.get(event) ?? []) h(payload);
  }

  async onDragDrop(handler: (payload: DragDropPayload) => void): Promise<Unlisten> {
    this.dragDropHandler = handler;
    return () => (this.dragDropHandler = null);
  }

  async openDialog(): Promise<string[]> {
    return this.dialogResult;
  }
  async openPath(path: string): Promise<void> {
    this.opened.push(path);
  }
  async revealItemInDir(path: string): Promise<void> {
    this.revealed.push(path);
  }
  async openUrl(url: string): Promise<void> {
    this.urls.push(url);
  }
  async getVersion(): Promise<string> {
    return '1.2.3';
  }
  async minimizeWindow(): Promise<void> {
    this.windowCalls.push('minimize');
  }
  async toggleMaximizeWindow(): Promise<void> {
    this.windowCalls.push('toggleMaximize');
  }
  async closeWindow(): Promise<void> {
    this.windowCalls.push('close');
  }
  async isWindowMaximized(): Promise<boolean> {
    return this.maximized;
  }
  async onWindowResized(handler: () => void): Promise<Unlisten> {
    this.resizedHandler = handler;
    return () => (this.resizedHandler = null);
  }

  commands(): string[] {
    return this.calls.map((c) => c.command);
  }
}
