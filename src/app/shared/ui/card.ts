import { ChangeDetectionStrategy, Component, contentChild, Directive, input } from '@angular/core';

/** Marks the actions slot of `ui-card` (top-right of the header). */
@Directive({ selector: '[uiCardActions]', host: { class: 'ui-card-actions' } })
export class UiCardActions {}

/** Bordered surface section with an optional heading and actions: `<ui-card heading="...">`. */
@Component({
  selector: 'ui-card',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'ui-card' },
  template: `
    @if (heading() || actions()) {
      <header class="ui-card__header">
        @if (heading()) {
          <h3 class="ui-card__title">{{ heading() }}</h3>
        }
        <ng-content select="[uiCardActions]" />
      </header>
    }
    <div class="ui-card__body"><ng-content /></div>
  `,
  styles: `
    :host {
      display: block;
      border: 1px solid var(--as-border);
      border-radius: var(--as-radius);
      background: var(--as-surface);
    }
    .ui-card__header {
      display: flex;
      align-items: center;
      gap: var(--as-space-2);
      min-height: 40px;
      padding: var(--as-space-2) var(--as-space-4);
      border-bottom: 1px solid var(--as-border);
    }
    .ui-card__title {
      flex: 1;
      margin: 0;
      font-size: var(--as-font-size-body);
      font-weight: 600;
    }
    .ui-card__body {
      padding: var(--as-space-4);
    }
  `,
})
export class UiCard {
  readonly heading = input<string>();
  protected readonly actions = contentChild(UiCardActions);
}
