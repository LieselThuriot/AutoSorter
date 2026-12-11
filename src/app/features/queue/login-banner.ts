import { Component, computed, inject, signal } from '@angular/core';
import { FieldTree, form, FormField, submit, validate } from '@angular/forms/signals';
import { errorMessage } from '../../core/api/models';
import { TauriApi } from '../../core/api/tauri-api';
import { EventsService } from '../../core/events.service';
import { SettingsService } from '../../core/settings.service';
import { Icon } from '../../shared/icon';
import { UiButton, UiCheckbox, UiField, UiIconButton, UiInput } from '../../shared/ui';

const notBlank = (message: string) => ({ value }: { value: () => string }) =>
  value().trim() ? undefined : { kind: 'required', message };

/** Non-modal AniDB login prompt shown when the backend asks for credentials. */
@Component({
  selector: 'app-login-banner',
  imports: [FormField, UiButton, UiIconButton, UiCheckbox, UiField, UiInput, Icon],
  template: `
    @if (request(); as req) {
      <section class="banner" role="region" aria-labelledby="anidb-login-title">
        <div class="head">
          <app-icon class="lead" name="info" [size]="18" />
          <div class="text">
            <h2 id="anidb-login-title">Log in to AniDB</h2>
            <p>
              {{ req.reason === 'authFailed' ? 'Login failed: ' + req.message : 'Anime lookups are waiting for AniDB credentials.' }}
            </p>
          </div>
          <button uiIconButton size="sm" type="button" aria-label="Dismiss AniDB login" (click)="dismiss()">
            <app-icon name="close" [size]="16" />
          </button>
        </div>
        <form class="fields" (submit)="login($event)" novalidate>
          <ui-field label="Username" [error]="errorOf(f.username)">
            <input uiInput [formField]="f.username" autocomplete="username" />
          </ui-field>
          <ui-field label="Password" [error]="errorOf(f.password)">
            <input uiInput type="password" [formField]="f.password" autocomplete="current-password" />
          </ui-field>
          <ui-checkbox [formField]="f.remember">Remember</ui-checkbox>
          <button uiButton="primary" type="submit" [disabled]="busy()">{{ busy() ? 'Logging in.' : 'Log in' }}</button>
        </form>
        @if (error(); as err) {
          <p class="error" role="alert">{{ err }}</p>
        }
      </section>
    }
  `,
  styleUrl: './login-banner.scss',
})
export class LoginBanner {
  private readonly api = inject(TauriApi);
  private readonly events = inject(EventsService);
  private readonly settings = inject(SettingsService);

  protected readonly request = computed(() => this.events.loginRequired());
  protected readonly busy = signal(false);
  protected readonly error = signal<string | null>(null);
  readonly model = signal({
    username: this.settings.settings()?.anidbUsername ?? '',
    password: '',
    remember: true,
  });
  readonly f = form(this.model, (p) => {
    validate(p.username, notBlank('Username is required'));
    validate(p.password, notBlank('Password is required'));
  });

  protected errorOf(field: FieldTree<string>): string | null {
    const state = field();
    return state.touched() ? (state.errors()[0]?.message ?? null) : null;
  }

  dismiss(): void {
    this.events.loginRequired.set(null);
    this.error.set(null);
  }

  login(event?: Event): Promise<boolean> {
    event?.preventDefault();
    return submit(this.f, async () => {
      const { username, password, remember } = this.model();
      this.busy.set(true);
      this.error.set(null);
      try {
        const result = await this.api.anidbLogin(username.trim(), password, remember);
        this.events.setAniDbStatus(result.status);
        this.events.loginRequired.set(null);
        this.model.update((m) => ({ ...m, password: '' }));
      } catch (e) {
        this.error.set(errorMessage(e));
      } finally {
        this.busy.set(false);
      }
      return undefined;
    });
  }
}
