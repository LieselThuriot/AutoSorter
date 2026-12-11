import { Component, inject, signal } from '@angular/core';
import { form, FormField, submit, validate } from '@angular/forms/signals';
import { UI_DIALOG_DATA, UiButton, UiDialogActions, UiDialogContent, UiDialogHeader, UiDialogRef, UiField, UiInput } from '../../../shared/ui';
import { RenameTarget } from '../tree-model';

@Component({
  selector: 'app-rename-dialog',
  imports: [UiDialogHeader, UiDialogContent, UiDialogActions, UiButton, UiField, UiInput, FormField],
  template: `
    <ui-dialog-header>{{ data.what === 'show' ? 'Rename show' : data.what === 'file' ? 'Rename episode' : 'Rename' }}</ui-dialog-header>
    <form (submit)="save($event)" novalidate>
      <ui-dialog-content>
        <ui-field
          [label]="data.what === 'show' ? 'Show name' : data.what === 'file' ? 'File name' : 'Title'"
          [error]="f.name().invalid() && f.name().touched() ? 'A name is required' : null"
        >
          <input uiInput [formField]="f.name" cdkFocusInitial autocomplete="off" />
        </ui-field>
      </ui-dialog-content>
      <ui-dialog-actions>
        <button uiButton="secondary" type="button" (click)="ref.close()">Cancel</button>
        <button uiButton="primary" type="submit">Rename</button>
      </ui-dialog-actions>
    </form>
  `,
})
export class RenameDialog {
  protected readonly data = inject<RenameTarget>(UI_DIALOG_DATA);
  protected readonly ref = inject<UiDialogRef<string, RenameDialog>>(UiDialogRef);
  protected readonly model = signal({ name: this.data.name });
  protected readonly f = form(this.model, (p) => {
    validate(p.name, ({ value }) => (value().trim() ? undefined : { kind: 'required', message: 'A name is required' }));
  });

  protected save(event: Event): void {
    event.preventDefault();
    void submit(this.f, async () => {
      this.ref.close(this.model().name.trim());
      return undefined;
    });
  }
}
