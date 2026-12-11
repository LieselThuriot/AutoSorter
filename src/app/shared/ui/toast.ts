import { createGlobalPositionStrategy, createOverlayRef, OverlayRef } from '@angular/cdk/overlay';
import { ComponentPortal } from '@angular/cdk/portal';
import { NgTemplateOutlet } from '@angular/common';
import {
  ChangeDetectionStrategy,
  Component,
  computed,
  inject,
  Injectable,
  Injector,
  signal,
} from '@angular/core';
import { Observable, Subject } from 'rxjs';
import { Icon } from '../icon';

export type UiToastTone = 'neutral' | 'success' | 'warn' | 'danger';

export interface UiToastOptions {
  /** Label of an optional action button. */
  action?: string;
  /** Auto-dismiss after this many ms; `0` keeps the toast until dismissed. Default 5000. */
  duration?: number;
  tone?: UiToastTone;
}

/** Handle to a shown toast. */
export class UiToastRef {
  private readonly actionSubject = new Subject<void>();
  private readonly dismissedSubject = new Subject<{ dismissedByAction: boolean }>();
  /** Emits once when the action button is clicked. */
  readonly onAction: Observable<void> = this.actionSubject.asObservable();
  /** Emits once when the toast goes away (timeout, close button, action or `dismiss()`). */
  readonly afterDismissed = this.dismissedSubject.asObservable();

  constructor(
    readonly id: number,
    readonly message: string,
    readonly options: UiToastOptions,
    private readonly remove: (ref: UiToastRef) => void,
  ) {}

  dismiss(): void {
    this.finish(false);
  }

  /** @internal */
  triggerAction(): void {
    this.actionSubject.next();
    this.finish(true);
  }

  private finish(byAction: boolean): void {
    if (this.actionSubject.closed) return;
    this.remove(this);
    this.actionSubject.complete();
    this.dismissedSubject.next({ dismissedByAction: byAction });
    this.dismissedSubject.complete();
  }
}

/** Shows transient notifications at the bottom center. */
@Injectable({ providedIn: 'root' })
export class UiToast {
  private readonly injector = inject(Injector);
  private overlay?: OverlayRef;
  private nextId = 0;
  readonly toasts = signal<readonly UiToastRef[]>([]);

  show(message: string, options: UiToastOptions = {}): UiToastRef {
    this.ensureOverlay();
    const ref = new UiToastRef(this.nextId++, message, options, (r) => {
      clearTimeout(timer);
      this.toasts.update((list) => list.filter((t) => t !== r));
    });
    const duration = options.duration ?? 5000;
    const timer = duration > 0 ? setTimeout(() => ref.dismiss(), duration) : undefined;
    this.toasts.update((list) => [...list.slice(-3), ref]);
    return ref;
  }

  dismissAll(): void {
    for (const t of this.toasts()) t.dismiss();
  }

  private ensureOverlay(): void {
    if (this.overlay) return;
    this.overlay = createOverlayRef(this.injector, {
      positionStrategy: createGlobalPositionStrategy(this.injector)
        .centerHorizontally()
        .bottom('24px'),
      panelClass: 'ui-toast-overlay',
    });
    this.overlay.attach(new ComponentPortal(UiToastStack, null, this.injector));
  }
}

@Component({
  selector: 'ui-toast-stack',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [Icon, NgTemplateOutlet],
  template: `
    <div class="stack" role="status" aria-live="polite">
      @for (t of polite(); track t.id) {
        <ng-container *ngTemplateOutlet="toast; context: { $implicit: t }" />
      }
    </div>
    <div class="stack" role="alert" aria-live="assertive">
      @for (t of assertive(); track t.id) {
        <ng-container *ngTemplateOutlet="toast; context: { $implicit: t }" />
      }
    </div>
    <ng-template #toast let-t>
      <div class="toast" [class]="'tone-' + (t.options.tone ?? 'neutral')">
        <span class="message">{{ t.message }}</span>
        @if (t.options.action) {
          <button type="button" class="action" (click)="t.triggerAction()">
            {{ t.options.action }}
          </button>
        }
        <button type="button" class="close" aria-label="Dismiss" (click)="t.dismiss()">
          <app-icon name="close" [size]="16" />
        </button>
      </div>
    </ng-template>
  `,
  styles: `
    :host {
      display: flex;
      flex-direction: column;
      gap: var(--as-space-2);
      font-family: var(--as-font);
    }
    .stack {
      display: flex;
      flex-direction: column;
      gap: var(--as-space-2);
    }
    .toast {
      display: flex;
      align-items: center;
      gap: var(--as-space-3);
      min-width: 280px;
      max-width: min(560px, calc(100vw - 32px));
      padding: var(--as-space-2) var(--as-space-2) var(--as-space-2) var(--as-space-4);
      border-left: 3px solid var(--as-border-strong);
      border-radius: var(--as-radius);
      background: var(--as-surface-raised);
      box-shadow: var(--as-shadow);
      color: var(--as-text);
      font-size: var(--as-font-size);
    }
    .tone-success {
      border-left-color: var(--as-success);
    }
    .tone-warn {
      border-left-color: var(--as-warn);
    }
    .tone-danger {
      border-left-color: var(--as-danger);
    }
    .message {
      flex: 1;
    }
    .action,
    .close {
      display: inline-flex;
      align-items: center;
      height: 28px;
      padding: 0 var(--as-space-2);
      border: 0;
      border-radius: var(--as-radius-sm);
      background: transparent;
      cursor: pointer;
      &:hover {
        background: var(--as-surface-hover);
      }
    }
    .action {
      color: var(--as-accent);
      font-weight: 600;
    }
    .close {
      color: var(--as-text-muted);
    }
  `,
})
export class UiToastStack {
  private readonly service = inject(UiToast);
  protected readonly polite = computed(() =>
    this.service.toasts().filter((t) => t.options.tone !== 'danger'),
  );
  protected readonly assertive = computed(() =>
    this.service.toasts().filter((t) => t.options.tone === 'danger'),
  );
}
