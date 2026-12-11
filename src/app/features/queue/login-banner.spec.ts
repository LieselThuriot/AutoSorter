import { TestBed } from '@angular/core/testing';
import { FakeTauri } from '../../testing/fake-tauri';
import { TAURI } from '../../core/api/tauri-platform';
import { EventsService } from '../../core/events.service';
import { LoginBanner } from './login-banner';

const status = { enabled: true, username: 'me', state: 'loggedIn', message: null, passwordAvailable: true };

describe('LoginBanner', () => {
  async function setup() {
    const fake = new FakeTauri();
    TestBed.configureTestingModule({ providers: [{ provide: TAURI, useValue: fake }] });
    const events = TestBed.inject(EventsService);
    const fixture = TestBed.createComponent(LoginBanner);
    await fixture.whenStable();
    return { fake, events, fixture, el: fixture.nativeElement as HTMLElement, banner: fixture.componentInstance };
  }

  it('is hidden until the backend asks for a login, and can be dismissed', async () => {
    const { events, fixture, el } = await setup();
    expect(el.querySelector('section')).toBeNull();
    events.loginRequired.set({ reason: 'missingCredentials', message: '' });
    await fixture.whenStable();
    expect(el.querySelector('section[role=region]')).not.toBeNull();
    el.querySelector<HTMLButtonElement>('button[aria-label="Dismiss AniDB login"]')?.click();
    await fixture.whenStable();
    expect(el.querySelector('section')).toBeNull();
  });

  it('shows authFailed reason and validates required fields without calling the backend', async () => {
    const { events, fixture, el, banner, fake } = await setup();
    events.loginRequired.set({ reason: 'authFailed', message: 'Wrong password' });
    await fixture.whenStable();
    expect(el.textContent).toContain('Login failed: Wrong password');
    expect(await banner.login()).toBe(false);
    expect(fake.calls).toEqual([]);
  });

  it('logs in and hides on success', async () => {
    const { events, fixture, el, banner, fake } = await setup();
    fake.responses['anidb_login'] = () => ({ status, remembered: true, requeued: 2 });
    events.loginRequired.set({ reason: 'missingCredentials', message: '' });
    banner.model.set({ username: ' me ', password: 'pw', remember: false });
    await banner.login();
    await fixture.whenStable();
    expect(fake.calls).toEqual([{ command: 'anidb_login', args: { username: 'me', password: 'pw', remember: false } }]);
    expect(events.loginRequired()).toBeNull();
    expect(events.anidbStatus()?.state).toBe('loggedIn');
    expect(el.querySelector('section')).toBeNull();
  });

  it('keeps the banner and shows the error on failure', async () => {
    const { events, fixture, el, banner, fake } = await setup();
    fake.responses['anidb_login'] = () => Promise.reject({ code: 'authFailed', message: 'Bad credentials' });
    events.loginRequired.set({ reason: 'missingCredentials', message: '' });
    banner.model.set({ username: 'me', password: 'pw', remember: true });
    await banner.login();
    await fixture.whenStable();
    expect(el.querySelector('[role=alert]')?.textContent).toContain('Bad credentials');
    expect(events.loginRequired()).not.toBeNull();
  });
});
