import { CdkContextMenuTrigger, CdkMenuTrigger } from '@angular/cdk/menu';
import { UiMenu, UiMenuDivider, UiMenuItem } from './menu';

export * from './badge';
export * from './button';
export * from './card';
export * from './checkbox';
export * from './dialog';
export * from './field';
export * from './input';
export * from './menu';
export * from './progress';
export * from './select';
export * from './switch';
export * from './tag-input';
export * from './toast';
export * from './tooltip';

export { CdkContextMenuTrigger, CdkMenuTrigger } from '@angular/cdk/menu';

/** Everything needed for menus: triggers (button + context menu), panel, items, divider. */
export const UI_MENU = [
  CdkMenuTrigger,
  CdkContextMenuTrigger,
  UiMenu,
  UiMenuItem,
  UiMenuDivider,
] as const;
