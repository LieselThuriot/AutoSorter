import { TestBed } from '@angular/core/testing';
import { provideRouter } from '@angular/router';
import { App, applyTheme } from './app';
import { TAURI } from './core/api/tauri-platform';
import { FakeTauri } from './testing/fake-tauri';
import { snapshot } from './testing/fixtures';

describe('App', () => {
  let fake: FakeTauri;

  beforeEach(async () => {
    fake = new FakeTauri();
    fake.responses['get_tree'] = () => snapshot([]);
    fake.responses['get_settings'] = () => ({ theme: 'dark', copyFiles: false });
    await TestBed.configureTestingModule({
      imports: [App],
      providers: [provideRouter([]), { provide: TAURI, useValue: fake }],
    }).compileComponents();
  });

  it('renders the toolbar with title and accessible buttons', async () => {
    const fixture = TestBed.createComponent(App);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    expect(el.querySelector('header.app-header')?.textContent).toContain('AutoSorter');
    expect(el.querySelector('[aria-label="Settings"]')).not.toBeNull();
    expect(el.querySelector('[aria-label="About AutoSorter"]')).not.toBeNull();
  });

  it('starts listening to events and applies the saved theme', async () => {
    const fixture = TestBed.createComponent(App);
    await fixture.whenStable();
    expect(fake.handlers.has('tree-changed')).toBe(true);
    expect(document.documentElement.classList.contains('theme-dark')).toBe(true);
  });

  it('window buttons call the platform', async () => {
    const fixture = TestBed.createComponent(App);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    for (const label of ['Minimize', 'Maximize', 'Close']) {
      el.querySelector<HTMLButtonElement>(`button[aria-label="${label}"]`)!.click();
    }
    expect(fake.windowCalls).toEqual(['minimize', 'toggleMaximize', 'close']);
  });

  it('maximize button follows window state and stops listening on destroy', async () => {
    const fixture = TestBed.createComponent(App);
    await fixture.whenStable();
    const el = fixture.nativeElement as HTMLElement;
    expect(el.querySelector('[aria-label="Maximize"] path')!.getAttribute('d')).toContain('M4 4h16v16');
    fake.maximized = true;
    fake.resizedHandler!();
    await fixture.whenStable();
    fixture.detectChanges();
    expect(el.querySelector('[aria-label="Maximize"]')).toBeNull();
    expect(el.querySelector('[aria-label="Restore"] path')!.getAttribute('d')).toContain('M8 4h12v12');
    fixture.destroy();
    expect(fake.resizedHandler).toBeNull();
  });

  it('applyTheme toggles classes and color-scheme', () => {
    const root = document.createElement('html');
    applyTheme(root, 'light');
    expect(root.className).toBe('theme-light');
    expect(root.style.colorScheme).toBe('light');
    applyTheme(root, 'system');
    expect(root.className).toBe('');
  });
});
