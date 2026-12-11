import { Routes } from '@angular/router';

export const routes: Routes = [
  { path: '', title: 'AutoSorter', loadComponent: () => import('./features/queue/queue-page').then((m) => m.QueuePage) },
  {
    path: 'settings',
    title: 'Settings – AutoSorter',
    loadComponent: () => import('./features/settings/settings-page').then((m) => m.SettingsPage),
  },
  { path: '**', redirectTo: '' },
];
