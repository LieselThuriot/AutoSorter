import { CdkMenu, CdkMenuItem } from '@angular/cdk/menu';
import { Directive, input } from '@angular/core';

/**
 * Styled CDK menu panel. Put it inside an `<ng-template>` referenced by `[cdkMenuTriggerFor]`
 * or `[cdkContextMenuTriggerFor]`.
 */
@Directive({
  selector: '[uiMenu]',
  hostDirectives: [CdkMenu],
  host: { class: 'ui-menu' },
})
export class UiMenu {}

/**
 * Styled CDK menu item. `[disabled]` keeps the item focusable but inert, `(triggered)` fires on
 * click/Enter/Space. Add `[cdkMenuTriggerFor]` to open a submenu.
 */
@Directive({
  selector: '[uiMenuItem]',
  hostDirectives: [
    {
      directive: CdkMenuItem,
      inputs: ['cdkMenuItemDisabled: disabled'],
      outputs: ['cdkMenuItemTriggered: triggered'],
    },
  ],
  host: {
    class: 'ui-menu-item',
    '[class.ui-menu-item--danger]': 'tone() === "danger"',
  },
})
export class UiMenuItem {
  readonly tone = input<'default' | 'danger'>('default');
}

/** Separator between menu item groups. */
@Directive({
  selector: '[uiMenuDivider]',
  host: { class: 'ui-menu-divider', role: 'separator' },
})
export class UiMenuDivider {}
