// Part C wave 2 (account sync, Task 9): the Settings → Sync copy, the turn-on banner and the per-device note. strings.rs is
// generated from en.ts, so the desktop sorted table gets all of it in one go.
export const sync = {
  'sync.section': 'Sync',
  'sync.intro': 'Your settings, read positions, blocks and verifications follow you to your other devices.',
  'sync.off': 'Sync is off on this device.',
  'sync.turnOn': 'Turn on sync',
  'sync.keyPrompt': 'Enter your recovery key once to turn on sync on this device.',
  'sync.on': 'Synced {when}',
  'sync.syncing': 'Syncing…',
  'sync.failed': 'Sync didn’t finish. It’ll try again.',
  'sync.now': 'Sync now',
  'sync.banner': 'Turn on sync to keep your settings the same on every device.',
  'sync.bannerDismiss': 'Not now',
  'sync.perDevice': 'Audio devices, window layout and system-wide shortcuts stay on this device.',
  // Task 10 (ruling R23): a mute or deafen key from another device that another shortcut here already uses.
  'sync.muteKeyRefused': 'Your mute key from another device is already used here, so this device keeps its own.',
  'sync.deafenKeyRefused': 'Your deafen key from another device is already used here, so this device keeps its own.',
  'sync.keysRefused': 'Your mute and deafen keys from another device are already used here, so this device keeps its own.',
  // Part C wave 3 (history archive, Task 16): the Settings → Sync block for the encrypted history backup.
  'sync.archive': 'History backup',
  'sync.archiveIntro': 'Your messages are backed up, so a new device can restore them. Only your recovery key opens the backup.',
  'sync.archiveUsage': '{used} of {quota} used',
} as const;
