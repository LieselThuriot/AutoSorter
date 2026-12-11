import { Component, inject, signal, viewChild } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import {
  UI_DIALOG_DATA,
  UiDialog,
  UiDialogActions,
  UiDialogClose,
  UiDialogContent,
  UiDialogHeader,
  UiDialogRef,
} from './dialog';
import { CdkContextMenuTrigger, UI_MENU } from './index';
import { UiToast } from './toast';
import { UiTooltip } from './tooltip';

const flush = () => new Promise((r) => setTimeout(r));

afterEach(() => {
  TestBed.inject(UiDialog).closeAll();
  document.querySelectorAll('.cdk-overlay-container').forEach((c) => (c.innerHTML = ''));
});

describe('UiDialog', () => {
  @Component({
    imports: [UiDialogHeader, UiDialogContent, UiDialogActions, UiDialogClose],
    template: `
      <ui-dialog-header>Rename</ui-dialog-header>
      <ui-dialog-content>Old: {{ data.name }}</ui-dialog-content>
      <ui-dialog-actions>
        <button uiDialogClose>Cancel</button>
        <button [uiDialogClose]="'new-name'">Save</button>
      </ui-dialog-actions>
    `,
  })
  class RenameDialog {
    readonly data = inject<{ name: string }>(UI_DIALOG_DATA);
    readonly ref = inject(UiDialogRef);
  }

  it('opens with data, is labelled by its header and closes with a result', async () => {
    const ref = TestBed.inject(UiDialog).open(RenameDialog, { data: { name: 'a.mkv' } });
    const results: unknown[] = [];
    ref.closed.subscribe((r) => results.push(r));
    await flush();
    const container = document.querySelector('.ui-dialog-panel [role=dialog]')!;
    expect(container).toBeTruthy();
    expect(container.textContent).toContain('Old: a.mkv');
    const title = container.querySelector('h2')!;
    expect(container.getAttribute('aria-labelledby')).toBe(title.id);
    expect(document.querySelector('.ui-dialog-backdrop')).toBeTruthy();

    const save = [...container.querySelectorAll('button')].find((b) => b.textContent === 'Save')!;
    expect(save.type).toBe('button');
    save.click();
    await flush();
    expect(results).toEqual(['new-name']);
    expect(document.querySelector('.ui-dialog-panel')).toBeNull();
  });

  it('closes with undefined from a plain uiDialogClose', async () => {
    const ref = TestBed.inject(UiDialog).open(RenameDialog, { data: { name: 'x' } });
    let result: unknown = 'unset';
    ref.closed.subscribe((r) => (result = r));
    await flush();
    document.querySelector<HTMLButtonElement>('.ui-dialog-panel button')!.click();
    expect(result).toBeUndefined();
  });
});

describe('UiToast', () => {
  it('shows a message with an action and reports the click', async () => {
    const toast = TestBed.inject(UiToast);
    const ref = toast.show('Moved 3 files', { action: 'Undo', duration: 0 });
    const action = vi.fn();
    const dismissed = vi.fn();
    ref.onAction.subscribe(action);
    ref.afterDismissed.subscribe(dismissed);
    await flush();
    const region = document.querySelector('ui-toast-stack [aria-live=polite]')!;
    expect(region.textContent).toContain('Moved 3 files');
    const undo = [...region.querySelectorAll('button')].find(
      (b) => b.textContent?.trim() === 'Undo',
    )!;
    undo.click();
    await flush();
    expect(action).toHaveBeenCalledTimes(1);
    expect(dismissed).toHaveBeenCalledWith({ dismissedByAction: true });
    expect(toast.toasts()).toEqual([]);
  });

  it('announces errors assertively and auto-dismisses', async () => {
    vi.useFakeTimers();
    try {
      const toast = TestBed.inject(UiToast);
      toast.show('Failed', { tone: 'danger', duration: 1000 });
      TestBed.tick();
      expect(document.querySelector('ui-toast-stack [aria-live=assertive]')!.textContent).toContain(
        'Failed',
      );
      vi.advanceTimersByTime(1000);
      expect(toast.toasts()).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe('UiMenu', () => {
  @Component({
    imports: [UI_MENU],
    template: `
      <button type="button" [cdkMenuTriggerFor]="menu">More</button>
      <div class="area" [cdkContextMenuTriggerFor]="menu">Area</div>
      <ng-template #menu>
        <div uiMenu aria-label="Item actions">
          <button uiMenuItem (triggered)="renamed.set(true)">Rename</button>
          <button uiMenuItem [disabled]="true">Disabled</button>
          <div uiMenuDivider></div>
          <button uiMenuItem [cdkMenuTriggerFor]="typeMenu">Change type</button>
        </div>
      </ng-template>
      <ng-template #typeMenu>
        <div uiMenu aria-label="Change type">
          <button uiMenuItem>Movie</button>
        </div>
      </ng-template>
    `,
  })
  class Host {
    readonly renamed = signal(false);
    readonly context = viewChild.required(CdkContextMenuTrigger);
  }

  async function setup() {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    return { fixture, el: fixture.nativeElement as HTMLElement };
  }
  const menus = () => [...document.querySelectorAll<HTMLElement>('.ui-menu[role=menu]')];

  it('opens from a trigger button, renders styled items and triggers actions', async () => {
    const { fixture, el } = await setup();
    const trigger = el.querySelector('button')!;
    trigger.click();
    await fixture.whenStable();
    expect(trigger.getAttribute('aria-expanded')).toBe('true');
    const [menu] = menus();
    expect(menu.getAttribute('aria-label')).toBe('Item actions');
    const items = menu.querySelectorAll<HTMLElement>('.ui-menu-item[role=menuitem]');
    expect(items.length).toBe(3);
    expect(items[1].getAttribute('aria-disabled')).toBe('true');
    expect(menu.querySelector('[role=separator]')).toBeTruthy();
    items[0].click();
    await fixture.whenStable();
    expect(fixture.componentInstance.renamed()).toBe(true);
    expect(menus().length).toBe(0);
  });

  it('opens a submenu', async () => {
    const { fixture, el } = await setup();
    el.querySelector('button')!.click();
    await fixture.whenStable();
    const sub = [...menus()[0].querySelectorAll<HTMLElement>('[role=menuitem]')].at(-1)!;
    expect(sub.getAttribute('aria-haspopup')).toBe('menu');
    sub.click();
    await fixture.whenStable();
    expect(menus().map((m) => m.getAttribute('aria-label'))).toEqual([
      'Item actions',
      'Change type',
    ]);
  });

  it('opens as a context menu on right click and programmatically at a position', async () => {
    const { fixture, el } = await setup();
    el.querySelector('.area')!.dispatchEvent(
      new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: 10, clientY: 20 }),
    );
    await fixture.whenStable();
    expect(menus().length).toBe(1);
    fixture.componentInstance.context().close();
    await fixture.whenStable();
    expect(menus().length).toBe(0);
    fixture.componentInstance.context().open({ x: 50, y: 60 });
    await fixture.whenStable();
    expect(menus().length).toBe(1);
  });
});

describe('UiTooltip', () => {
  @Component({
    imports: [UiTooltip],
    template: `<button type="button" [uiTooltip]="text()" [uiTooltipDelay]="0">Btn</button>`,
  })
  class Host {
    readonly text = signal('Rename file');
  }

  it('describes the host and shows on hover/focus, hides on leave/Escape', async () => {
    const fixture = TestBed.createComponent(Host);
    await fixture.whenStable();
    const button = fixture.nativeElement.querySelector('button') as HTMLButtonElement;
    const describedBy = button.getAttribute('aria-describedby')!;
    expect(document.getElementById(describedBy)?.textContent).toBe('Rename file');

    button.dispatchEvent(new MouseEvent('mouseenter'));
    await flush();
    expect(document.querySelector('.ui-tooltip')?.textContent).toBe('Rename file');
    button.dispatchEvent(new MouseEvent('mouseleave'));
    expect(document.querySelector('.ui-tooltip')).toBeNull();

    button.dispatchEvent(new FocusEvent('focusin'));
    await new Promise((r) => setTimeout(r, 320));
    expect(document.querySelector('.ui-tooltip')).toBeTruthy();
    button.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(document.querySelector('.ui-tooltip')).toBeNull();
  });
});
