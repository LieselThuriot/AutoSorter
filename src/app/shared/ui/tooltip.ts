import { AriaDescriber } from '@angular/cdk/a11y';
import {
  ConnectedPosition,
  createFlexibleConnectedPositionStrategy,
  createOverlayRef,
  createRepositionScrollStrategy,
  OverlayRef,
} from '@angular/cdk/overlay';
import { ComponentPortal } from '@angular/cdk/portal';
import {
  ChangeDetectionStrategy,
  Component,
  Directive,
  effect,
  ElementRef,
  inject,
  Injector,
  input,
  OnDestroy,
  signal,
} from '@angular/core';

export type UiTooltipPosition = 'above' | 'below' | 'left' | 'right';

const POSITIONS: Record<UiTooltipPosition, ConnectedPosition[]> = {
  above: [
    { originX: 'center', originY: 'top', overlayX: 'center', overlayY: 'bottom', offsetY: -6 },
    { originX: 'center', originY: 'bottom', overlayX: 'center', overlayY: 'top', offsetY: 6 },
  ],
  below: [
    { originX: 'center', originY: 'bottom', overlayX: 'center', overlayY: 'top', offsetY: 6 },
    { originX: 'center', originY: 'top', overlayX: 'center', overlayY: 'bottom', offsetY: -6 },
  ],
  left: [
    { originX: 'start', originY: 'center', overlayX: 'end', overlayY: 'center', offsetX: -6 },
    { originX: 'end', originY: 'center', overlayX: 'start', overlayY: 'center', offsetX: 6 },
  ],
  right: [
    { originX: 'end', originY: 'center', overlayX: 'start', overlayY: 'center', offsetX: 6 },
    { originX: 'start', originY: 'center', overlayX: 'end', overlayY: 'center', offsetX: -6 },
  ],
};

@Component({
  selector: 'ui-tooltip-panel',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'ui-tooltip', 'aria-hidden': 'true' },
  template: `{{ text() }}`,
})
export class UiTooltipPanel {
  readonly text = signal('');
}

/**
 * Text tooltip shown on hover/focus after a delay: `<button [uiTooltip]="'Rename'">`.
 * The text is also exposed to assistive tech via `aria-describedby`.
 */
@Directive({
  selector: '[uiTooltip]',
  host: {
    '(mouseenter)': 'scheduleShow(delay())',
    '(mouseleave)': 'hide()',
    '(focusin)': 'scheduleShow(focusDelay)',
    '(focusout)': 'hide()',
    '(keydown.escape)': 'hide()',
    '(mousedown)': 'hide()',
  },
})
export class UiTooltip implements OnDestroy {
  readonly text = input<string | null | undefined>('', { alias: 'uiTooltip' });
  readonly position = input<UiTooltipPosition>('below', { alias: 'uiTooltipPosition' });
  readonly disabled = input(false, { alias: 'uiTooltipDisabled' });
  /** Hover delay in ms. */
  readonly delay = input(500, { alias: 'uiTooltipDelay' });
  protected readonly focusDelay = 300;

  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly injector = inject(Injector);
  private readonly describer = inject(AriaDescriber);
  private overlay?: OverlayRef;
  private timer?: ReturnType<typeof setTimeout>;
  private described = '';

  constructor() {
    effect(() => {
      const text = this.disabled() ? '' : (this.text() ?? '');
      if (this.described) this.describer.removeDescription(this.host.nativeElement, this.described);
      this.described = text;
      if (text) this.describer.describe(this.host.nativeElement, text);
      if (!text) this.hide();
    });
  }

  protected scheduleShow(delay: number): void {
    clearTimeout(this.timer);
    if (!this.described) return;
    this.timer = setTimeout(() => this.show(), delay);
  }

  show(): void {
    const text = this.described;
    if (!text) return;
    if (!this.overlay) {
      this.overlay = createOverlayRef(this.injector, {
        positionStrategy: createFlexibleConnectedPositionStrategy(this.injector, this.host)
          .withPositions(POSITIONS[this.position()])
          .withFlexibleDimensions(false)
          .withViewportMargin(8),
        scrollStrategy: createRepositionScrollStrategy(this.injector),
        panelClass: 'ui-tooltip-pane',
      });
    }
    if (!this.overlay.hasAttached()) {
      const ref = this.overlay.attach(new ComponentPortal(UiTooltipPanel, null, this.injector));
      ref.instance.text.set(text);
      ref.changeDetectorRef.detectChanges();
    }
  }

  hide(): void {
    clearTimeout(this.timer);
    if (this.overlay?.hasAttached()) this.overlay.detach();
  }

  ngOnDestroy(): void {
    clearTimeout(this.timer);
    this.overlay?.dispose();
    if (this.described) this.describer.removeDescription(this.host.nativeElement, this.described);
  }
}
