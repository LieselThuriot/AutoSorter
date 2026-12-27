import { DestroyRef, inject, Service, signal } from '@angular/core';
import {
  AniDbStatus,
  ApplyProgress,
  errorMessage,
  EVENTS,
  ItemId,
  ItemProgress,
  LoginRequired,
  MalStatusInfo,
  Notification,
  OfflineDbStatus,
  TreeSnapshot,
} from './api/models';
import { TauriApi } from './api/tauri-api';
import { TAURI, Unlisten } from './api/tauri-platform';
import { UiToast, UiToastTone } from '../shared/ui';

/** Turns backend events into signals. Call `start()` once (the app shell does). */
@Service()
export class EventsService {
  private readonly tauri = inject(TAURI);
  private readonly api = inject(TauriApi);
  private readonly toast = inject(UiToast);
  private unlisteners: Unlisten[] = [];
  private started = false;

  readonly tree = signal<TreeSnapshot | null>(null);
  readonly progress = signal<ReadonlyMap<ItemId, ItemProgress>>(new Map());
  /** Items of the current copy/move run: every item seen `moving` since the last run ended. */
  private readonly runIdsState = signal<ReadonlySet<ItemId>>(new Set());
  readonly runIds = this.runIdsState.asReadonly();
  readonly applyProgress = signal<ApplyProgress | null>(null);
  readonly anidbStatus = signal<AniDbStatus | null>(null);
  readonly malStatus = signal<MalStatusInfo | null>(null);
  readonly offlineDbStatus = signal<OfflineDbStatus | null>(null);
  /** Latest unresolved AniDB login request; cleared on successful login or dismissal. */
  readonly loginRequired = signal<LoginRequired | null>(null);

  constructor() {
    inject(DestroyRef).onDestroy(() => this.stop());
  }

  async start(): Promise<void> {
    if (this.started) return;
    this.started = true;
    const subscriptions = [
      this.on<TreeSnapshot>(EVENTS.treeChanged, (t) => this.setTree(t)),
      this.on<ItemProgress>(EVENTS.itemProgress, (p) =>
        this.progress.update((m) => new Map(m).set(p.id, p)),
      ),
      this.on<ApplyProgress>(EVENTS.applyProgress, (p) => this.applyProgress.set(p)),
      this.on<LoginRequired>(EVENTS.anidbLoginRequired, (p) => this.loginRequired.set(p)),
      this.on<AniDbStatus>(EVENTS.anidbStatus, (s) => this.setAniDbStatus(s)),
      this.on<MalStatusInfo>(EVENTS.malStatus, (s) => this.malStatus.set(s)),
      this.on<OfflineDbStatus>(EVENTS.offlineDbStatus, (s) => this.offlineDbStatus.set(s)),
      this.on<Notification>(EVENTS.notification, (n) => this.notify(n)),
    ];
    const results = await Promise.allSettled(subscriptions);
    for (const r of results) {
      if (r.status === 'fulfilled') {
        if (this.started) this.unlisteners.push(r.value);
        else r.value();
      }
    }
    try {
      this.setTree(await this.api.getTree());
    } catch (e) {
      this.toast.show(`Could not load the queue: ${errorMessage(e)}`, { action: 'Dismiss', tone: 'danger', duration: 0 });
    }
  }

  stop(): void {
    this.started = false;
    for (const u of this.unlisteners) u();
    this.unlisteners = [];
  }

  setTree(tree: TreeSnapshot): void {
    this.tree.set(tree);
    if (!tree.applying) this.applyProgress.set(null);
    // Drop progress for items that are no longer hashing/moving.
    const busy = new Set<ItemId>();
    const moving = new Set<ItemId>();
    const walk = (nodes: TreeSnapshot['roots']) => {
      for (const n of nodes) {
        const s = n.status?.state;
        if (n.itemId !== null && (s === 'hashing' || s === 'moving')) busy.add(n.itemId);
        if (n.itemId !== null && s === 'moving') moving.add(n.itemId);
        walk(n.children);
      }
    };
    walk(tree.roots);
    this.updateRunIds(moving);
    const current = this.progress();
    if ([...current.keys()].some((id) => !busy.has(id))) {
      this.progress.set(new Map([...current].filter(([id]) => busy.has(id))));
    }
  }

  setAniDbStatus(status: AniDbStatus): void {
    this.anidbStatus.set(status);
    if (status.state === 'loggedIn' || status.state === 'ready' || status.state === 'disabled') this.loginRequired.set(null);
  }

  private updateRunIds(moving: ReadonlySet<ItemId>): void {
    const run = this.runIdsState();
    if (moving.size === 0) {
      if (run.size > 0) this.runIdsState.set(new Set());
      return;
    }
    if ([...moving].every((id) => run.has(id))) return;
    this.runIdsState.set(new Set([...run, ...moving]));
  }

  private on<T>(event: string, handler: (payload: T) => void): Promise<Unlisten> {
    return this.tauri.listen<T>(event, handler);
  }

  private notify(n: Notification): void {
    this.toast.show(n.message, {
      action: 'Dismiss',
      duration: n.level === 'error' ? 0 : 6000,
      tone: NOTIFICATION_TONES[n.level],
    });
  }
}

const NOTIFICATION_TONES: Record<Notification['level'], UiToastTone> = {
  info: 'neutral',
  warning: 'warn',
  error: 'danger',
};
