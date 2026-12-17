// The native desktop app's updater (GPUI release plan Task 14b): the tray and application-menu rows and the
// notifications after a check the person asked for. Rows and the two notification texts are beta.5's main-process copy
// (`packages/desktop/src/main.ts`, `update.ts` at tag desktop-v0.1.0-beta.5); the rest is new copy for Jonas's approval. The Store rows are live from alpha.42, when the Store listing went live
// (`listed: true` in packaging/windows/store-identity.json).
export const desktopUpdate = {
  'desktop.update.check': 'Check for updates',
  'desktop.update.checking': 'Checking for updates…',
  'desktop.update.retry': 'Update failed — retry',
  'desktop.update.restart': 'Restart to update',
  'desktop.update.available': 'Dilla {version} is available. Update using your package manager.',
  'desktop.update.packageManager': 'Update using your package manager',
  'desktop.update.upToDate': 'Dilla is up to date.',
  'desktop.update.failedTitle': 'Could not update Dilla',
  'desktop.update.error.install': 'The update could not be installed. Check for updates to retry.',
  // New copy: a copy the updater does not replace, and why a check failed.
  'desktop.update.availableDownload': 'Dilla {version} is available. Download it from the release page.',
  'desktop.update.releasePage': 'Open the release page',
  'desktop.update.error.network': 'Dilla could not reach the update server. Try again later.',
  'desktop.update.error.invalid': 'The update did not pass its checks, so Dilla did not install it.',
  // New copy, Windows Store plan Task 2: the Store package's "Start Dilla at login" when Windows
  // Settings (or a policy) holds the startup task, so Dilla cannot change it.
  'desktop.autostart.windowsSettings': 'Turn this on in Windows Settings › Apps › Startup.',
  // New copy, Windows Store plan Task 3: the Store package's one update row, and an installer copy
  // after the move to the Store (the notice at each launch and its tray row).
  'desktop.update.store': 'Updates come from the Microsoft Store',
  'desktop.update.moved.title': 'Dilla for Windows moved to the Microsoft Store',
  'desktop.update.moved.body':
    'This copy no longer updates. Get Dilla from the Microsoft Store to keep getting updates. The Store app signs in as a new device.',
  'desktop.update.moved.row': 'Get Dilla from the Microsoft Store',
};
