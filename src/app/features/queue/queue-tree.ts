import { Component, computed, inject, input, model, signal, viewChild } from '@angular/core';
import { ItemId, ItemProgress, ProcessingStatus, TargetKind, TreeNode } from '../../core/api/models';
import { Icon } from '../../shared/icon';
import { CdkContextMenuTrigger, UI_MENU, UiBadge, UiBadgeTone, UiButton, UiIconButton, UiProgress, UiTooltip } from '../../shared/ui';
import { QueueActions } from './queue-actions';
import {
  issueLabel,
  KIND_ICONS,
  KIND_LABELS,
  plural,
  statusDetail,
  statusLabel,
  TARGET_LABELS,
} from './queue-format';
import {
  activityProgress,
  clearSelection,
  clickSelect,
  emptySelection,
  FlatNode,
  fileTarget,
  posterFor,
  flattenVisible,
  indexNodes,
  isFileNode,
  mediaNodes,
  moveFocus,
  mylistItemIds,
  MyListState,
  neighbour,
  parentIndex,
  retryableItemIds,
  selectAll,
  selectedItemIds,
  SelectionState,
  toggleSelect,
} from './tree-model';

export interface RowView extends FlatNode {
  domId: string;
  icon: (typeof KIND_ICONS)[keyof typeof KIND_ICONS];
  kindLabel: string;
  group: boolean;
  /** Poster for anime series rows (first episode thumbnail) and anime movie rows (own thumbnail). */
  poster: string | null;
  /** Muted item count shown next to group labels. */
  count: string | null;
  statusLabel: string | null;
  statusTone: UiBadgeTone;
  statusDetail: string | null;
  progress: number | null;
  progressLabel: string | null;
  issues: string[];
  secondary: string | null;
}

const TARGETS: TargetKind[] = ['tvEpisode', 'movie', 'animeEpisode', 'animeMovie'];

@Component({
  selector: 'app-queue-tree',
  imports: [Icon, UiButton, UiIconButton, UiBadge, UiProgress, UiTooltip, UI_MENU],
  templateUrl: './queue-tree.html',
  styleUrl: './queue-tree.scss',
  host: { '(click)': 'onHostClick($event)' },
})
export class QueueTree {
  private readonly actions = inject(QueueActions);

  readonly roots = input.required<readonly TreeNode[]>();
  readonly progress = input<ReadonlyMap<ItemId, ItemProgress>>(new Map());
  readonly mylistRun = input<MyListState | null>(null);
  readonly runIds = input<ReadonlySet<ItemId>>(new Set());
  readonly selection = model<SelectionState>(emptySelection);

  /** User-collapsed node ids; kept across snapshots (everything else is expanded). */
  readonly collapsed = signal<ReadonlySet<string>>(new Set());

  private readonly menuTrigger = viewChild.required(CdkContextMenuTrigger);
  protected readonly targets = TARGETS;
  protected readonly targetLabels = TARGET_LABELS;

  readonly index = computed(() => indexNodes(this.roots()));
  readonly parents = computed(() => parentIndex(this.roots()));
  readonly rows = computed<RowView[]>(() => {
    const progress = this.progress();
    const mylist = this.mylistRun();
    const runIds = this.runIds();
    return flattenVisible(this.roots(), this.collapsed()).map((f) => toRow(f, progress, mylist, runIds));
  });
  readonly order = computed(() => this.rows().map((r) => r.node.id));
  readonly focusId = computed(() => {
    const f = this.selection().focus;
    return f !== null && this.order().includes(f) ? f : (this.order()[0] ?? null);
  });
  readonly selectedNodes = computed(() => {
    const index = this.index();
    return [...this.selection().selected].map((id) => index.get(id)).filter((n): n is TreeNode => !!n);
  });
  protected readonly selectedSet = computed(() => new Set(this.selectedNodes().map((n) => n.id)));
  readonly selectedItemIds = computed(() => selectedItemIds(this.selectedNodes()));

  // Context menu state for the current selection.
  protected readonly single = computed(() => (this.selectedNodes().length === 1 ? this.selectedNodes()[0] : null));
  protected readonly singleMedia = computed(() => {
    const s = this.single();
    return s && s.kind !== 'subtitle' && s.itemId !== null ? s : null;
  });
  protected readonly singleFile = computed(() => {
    const s = this.single();
    return s && isFileNode(s) ? s : null;
  });
  protected readonly hasMedia = computed(() => mediaNodes(this.selectedNodes()).length > 0);
  protected readonly retryIds = computed(() => retryableItemIds(this.selectedNodes()));
  protected readonly mylistIds = computed(() => mylistItemIds(this.selectedNodes()));

  // --- mouse ---

  protected onRowClick(event: MouseEvent, row: RowView): void {
    this.selection.set(
      clickSelect(this.selection(), this.order(), row.node.id, { ctrl: event.ctrlKey || event.metaKey, shift: event.shiftKey }),
    );
    this.focusRow(row.node.id);
  }

  protected onToggleClick(event: MouseEvent, row: RowView): void {
    event.stopPropagation();
    this.toggleExpanded(row.node.id);
  }

  protected onRowDblClick(row: RowView): void {
    const path = this.targetOf(row.node);
    if (path) void this.actions.openFile(path);
  }

  protected onHostClick(event: MouseEvent): void {
    if (!(event.target as Element).closest('[role=treeitem]')) this.selection.set(clearSelection(this.selection()));
  }

  protected onContextMenu(event: MouseEvent, row: RowView): void {
    event.preventDefault();
    if (!this.selection().selected.has(row.node.id)) {
      this.selection.set(clickSelect(this.selection(), this.order(), row.node.id));
    }
    this.focusRow(row.node.id);
    this.openMenuAt(event.clientX, event.clientY);
  }

  protected onMoreClick(event: MouseEvent, row: RowView): void {
    event.stopPropagation();
    if (!this.selection().selected.has(row.node.id)) {
      this.selection.set(clickSelect(this.selection(), this.order(), row.node.id));
    }
    const rect = (event.currentTarget as HTMLElement).getBoundingClientRect();
    this.openMenuAt(rect.left, rect.bottom);
  }

  // --- keyboard ---

  /** Returns true when the key was handled. */
  handleKey(event: Pick<KeyboardEvent, 'key' | 'ctrlKey' | 'shiftKey' | 'metaKey'>): boolean {
    const order = this.order();
    const focus = this.focusId();
    const ctrl = event.ctrlKey || event.metaKey;
    const mods = { ctrl, shift: event.shiftKey };
    const row = this.rows().find((r) => r.node.id === focus);
    const go = (target: string | null) => {
      if (target === null) return;
      this.selection.set(moveFocus({ ...this.selection(), focus }, order, target, mods));
      this.focusRow(target);
    };
    switch (event.key) {
      case 'ArrowDown':
        go(neighbour(order, focus, 1));
        return true;
      case 'ArrowUp':
        go(neighbour(order, focus, -1));
        return true;
      case 'Home':
        go(order[0] ?? null);
        return true;
      case 'End':
        go(order[order.length - 1] ?? null);
        return true;
      case 'ArrowRight':
        if (row?.expandable && !row.expanded) this.toggleExpanded(row.node.id);
        else if (row?.expanded) go(neighbour(order, focus, 1));
        return true;
      case 'ArrowLeft':
        if (row?.expanded) this.toggleExpanded(row.node.id);
        else if (row?.parentId) go(row.parentId);
        return true;
      case ' ':
        if (focus !== null) {
          this.selection.set(
            event.shiftKey ? clickSelect(this.selection(), order, focus, { shift: true }) : toggleSelect(this.selection(), focus),
          );
        }
        return true;
      case 'Enter': {
        const path = row ? this.targetOf(row.node) : null;
        if (path) void this.actions.openFile(path);
        return true;
      }
      case 'Escape':
        if (this.selection().selected.size === 0) return false;
        this.selection.set(clearSelection(this.selection()));
        return true;
      case 'Delete':
        this.removeSelected();
        return true;
      case 'F2':
        this.renameSelected();
        return true;
      case 'a':
      case 'A':
        if (!ctrl) return false;
        this.selection.set(selectAll(this.selection(), order));
        return true;
      case 'ContextMenu':
        this.openMenuForFocus();
        return true;
      case 'F10':
        if (!event.shiftKey) return false;
        this.openMenuForFocus();
        return true;
      default:
        return false;
    }
  }

  protected onKeydown(event: KeyboardEvent): void {
    if (this.handleKey(event)) event.preventDefault();
  }

  // --- commands ---

  removeSelected(): void {
    const nodes = this.selectedNodes();
    if (nodes.length) void this.actions.remove(nodes);
  }

  renameSelected(): void {
    const node = this.single();
    if (node?.canRename) void this.actions.rename(node);
  }

  toggleExpanded(id: string): void {
    this.collapsed.update((c) => {
      const next = new Set(c);
      if (next.has(id)) next.delete(id);
      else next.add(id);
      return next;
    });
  }

  expandAll(): void {
    this.collapsed.set(new Set());
  }

  collapseAll(): void {
    this.collapsed.set(new Set([...this.index().values()].filter((n) => n.children.length).map((n) => n.id)));
  }

  protected changeType(target: TargetKind): void {
    void this.actions.changeType(this.selectedItemIds(), target, this.selectedNodes());
  }
  protected rename(): void {
    this.renameSelected();
  }
  protected addSubtitles(): void {
    const n = this.singleMedia();
    if (n?.itemId != null) void this.actions.attachSubtitles(n.itemId);
  }
  protected retry(): void {
    void this.actions.retry(this.retryIds());
  }
  protected mylist(watched: boolean): void {
    void this.actions.mylistAdd(this.mylistIds(), watched);
  }
  protected openFile(): void {
    const node = this.singleFile();
    if (node) void this.actions.openFile(this.targetOf(node));
  }
  protected reveal(): void {
    const node = this.singleFile();
    if (node) void this.actions.reveal(this.targetOf(node));
  }
  protected targetOf(node: TreeNode): string | null {
    return fileTarget(node, this.parents().get(node.id) ?? null);
  }
  protected retryRow(event: MouseEvent, row: RowView): void {
    event.stopPropagation();
    if (row.node.itemId !== null) void this.actions.retry([row.node.itemId]);
  }

  openMenuForFocus(): void {
    const id = this.focusId();
    if (id === null) return;
    if (!this.selection().selected.has(id)) this.selection.set(clickSelect(this.selection(), this.order(), id));
    const el = document.getElementById(domId(id));
    const rect = el?.getBoundingClientRect();
    this.openMenuAt(rect ? rect.left + 48 : 0, rect ? rect.bottom : 0);
  }

  private openMenuAt(x: number, y: number): void {
    if (this.selectedNodes().length === 0) return;
    const trigger = this.menuTrigger();
    trigger.close();
    trigger.open({ x, y });
  }

  focusRow(id: string): void {
    const el = document.getElementById(domId(id));
    el?.focus();
    el?.scrollIntoView?.({ block: 'nearest' });
  }

  protected readonly plural = plural;
}

export function domId(nodeId: string): string {
  return `node-${nodeId}`;
}

const STATUS_BADGE_TONES: Record<ProcessingStatus['state'], UiBadgeTone> = {
  queued: 'neutral',
  hashing: 'neutral',
  lookingUp: 'neutral',
  ready: 'accent',
  needsAniDbData: 'warn',
  needsAttention: 'warn',
  moving: 'neutral',
  done: 'success',
  failed: 'danger',
};

function toRow(
  f: FlatNode,
  progressMap: ReadonlyMap<ItemId, ItemProgress>,
  mylist: MyListState | null,
  runIds: ReadonlySet<ItemId>,
): RowView {
  const n = f.node;
  const status = n.status;
  const live = n.itemId !== null && n.kind !== 'subtitle' ? progressMap.get(n.itemId) : undefined;
  const group = !n.item && !n.subtitle;
  let progress: number | null = null;
  let progressLabel: string | null = null;
  if (status?.state === 'hashing') {
    progress = live?.phase === 'hashing' ? live.progress : status.progress;
    progressLabel = 'Hashing';
  } else if (status?.state === 'moving' && live) {
    progress = live.progress;
    progressLabel = live.phase === 'copying' ? 'Copying' : 'Moving';
  }
  let statusText = status ? statusLabel(status) : null;
  let tone: UiBadgeTone = status ? STATUS_BADGE_TONES[status.state] : 'neutral';
  let detail = status ? statusDetail(status) : null;
  if (group) {
    const activity = activityProgress([n], progressMap, mylist, runIds);
    if (activity) {
      progress = activity.progress;
      progressLabel = activity.label;
      statusText = activity.label;
      tone = 'neutral';
      detail = null;
    }
  }
  const issues = [...n.issues.map(issueLabel), ...n.errors];
  let secondary: string | null = null;
  if (n.subtitle) {
    secondary = n.subtitle.unknownLanguage ? 'Unknown language' : n.subtitle.languageName;
    if (n.subtitle.dropped) secondary += ' · duplicate, stays in place';
  }
  return {
    ...f,
    domId: domId(n.id),
    icon: KIND_ICONS[n.kind],
    kindLabel: KIND_LABELS[n.kind],
    group,
    poster: posterFor(n),
    count: group ? plural(n.itemIds.length, 'item') : null,
    statusLabel: statusText,
    statusTone: tone,
    statusDetail: detail,
    progress: progress === null ? null : Math.round(Math.max(0, Math.min(1, progress)) * 100),
    progressLabel,
    issues,
    secondary,
  };
}

