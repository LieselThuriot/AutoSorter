import { CdkDialogContainer, Dialog, DIALOG_DATA, DialogRef } from '@angular/cdk/dialog';
import { ComponentType } from '@angular/cdk/portal';
import {
  ChangeDetectionStrategy,
  Component,
  Directive,
  inject,
  Injectable,
  input,
  OnDestroy,
  OnInit,
} from '@angular/core';
import { uiId } from './field';

/** Injection token for the `data` passed to `UiDialog.open` (like `MAT_DIALOG_DATA`). */
export const UI_DIALOG_DATA = DIALOG_DATA;

/** Reference to an open dialog; `closed` emits the result once. */
export { DialogRef as UiDialogRef } from '@angular/cdk/dialog';

export interface UiDialogConfig<D> {
  data?: D;
  /** CSS width, default `480px`; always capped to the viewport. */
  width?: string;
  /** Prevent Escape/backdrop click from closing. */
  disableClose?: boolean;
  /** Accessible name when the dialog has no `ui-dialog-header`. */
  ariaLabel?: string;
  role?: 'dialog' | 'alertdialog';
}

/** Opens modal dialogs on top of a dimmed backdrop (wraps `@angular/cdk/dialog`). */
@Injectable({ providedIn: 'root' })
export class UiDialog {
  private readonly dialog = inject(Dialog);

  open<C, D = unknown, R = unknown>(
    component: ComponentType<C>,
    config: UiDialogConfig<D> = {},
  ): DialogRef<R, C> {
    return this.dialog.open<R, D, C>(component, {
      data: config.data,
      width: config.width ?? '480px',
      maxWidth: 'calc(100vw - 32px)',
      disableClose: config.disableClose,
      ariaLabel: config.ariaLabel,
      role: config.role ?? 'dialog',
      panelClass: 'ui-dialog-panel',
      backdropClass: 'ui-dialog-backdrop',
      autoFocus: 'first-tabbable',
      restoreFocus: true,
    });
  }

  closeAll(): void {
    this.dialog.closeAll();
  }
}

/** Dialog title; labels the dialog via `aria-labelledby`. */
@Component({
  selector: 'ui-dialog-header',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'ui-dialog-header' },
  template: `<h2 class="ui-dialog-header__title" [id]="id"><ng-content /></h2>
    <ng-content select="[uiDialogHeaderActions]" />`,
  styles: `
    :host {
      display: flex;
      align-items: center;
      gap: var(--as-space-2);
      padding: var(--as-space-4) var(--as-space-5) var(--as-space-2);
    }
    .ui-dialog-header__title {
      flex: 1;
      margin: 0;
      font-size: var(--as-font-size-lg);
      font-weight: 600;
      line-height: 1.3;
    }
  `,
})
export class UiDialogHeader implements OnInit, OnDestroy {
  protected readonly id = uiId('ui-dialog-title');
  private readonly container = inject(DialogRef, { optional: true })?.containerInstance as
    CdkDialogContainer | undefined;

  ngOnInit(): void {
    // Deferred so the container exists before it is labelled.
    queueMicrotask(() => this.container?._addAriaLabelledBy?.(this.id));
  }
  ngOnDestroy(): void {
    this.container?._removeAriaLabelledBy?.(this.id);
  }
}

/** Scrollable dialog body. */
@Component({
  selector: 'ui-dialog-content',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'ui-dialog-content' },
  template: `<ng-content />`,
  styles: `
    :host {
      display: block;
      flex: 1 1 auto;
      min-height: 0;
      padding: var(--as-space-2) var(--as-space-5) var(--as-space-4);
      overflow: auto;
      color: var(--as-text-secondary);
    }
  `,
})
export class UiDialogContent {}

/** Right-aligned dialog footer for buttons. */
@Component({
  selector: 'ui-dialog-actions',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'ui-dialog-actions' },
  template: `<ng-content />`,
  styles: `
    :host {
      display: flex;
      justify-content: flex-end;
      align-items: center;
      gap: var(--as-space-2);
      padding: var(--as-space-3) var(--as-space-5) var(--as-space-4);
      border-top: 1px solid var(--as-border);
    }
  `,
})
export class UiDialogActions {}

/** Closes the surrounding dialog with an optional result: `<button [uiDialogClose]="true">`. */
@Directive({
  selector: '[uiDialogClose]',
  host: { '(click)': 'close()', '[attr.type]': 'type()' },
})
export class UiDialogClose {
  private readonly ref = inject(DialogRef);
  readonly result = input<unknown>(undefined, { alias: 'uiDialogClose' });
  readonly type = input<string>('button');

  protected close(): void {
    this.ref.close(this.result() === '' ? undefined : this.result());
  }
}
