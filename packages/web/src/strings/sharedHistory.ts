// Part C wave 4 (shared history, Task 27): the copy for new members getting recent history from an existing member, and the
// per-channel and per-conversation sharing settings. strings.rs is generated from en.ts, so the desktop table gets all of it.
export const sharedHistory = {
  'history.sharedBy': 'Shared by {name}',
  'history.gap': 'Some earlier messages weren’t shared',
  'history.attachmentExpired': 'This file is no longer available. Shared files are kept for a limited time.',
  'history.loading': 'Getting earlier messages…',
  'history.setting': 'History for new members',
  'history.setting.off': 'Off',
  'history.setting.7': 'Last 7 days',
  'history.setting.30': 'Last 30 days',
  'history.setting.all': 'All',
  'history.setting.hint': 'New members see this much history, checked against the server’s fingerprints.',
  'history.dmOptIn': 'Share this conversation’s history with people added later',
  'history.dmOptIn.hint': 'History is shared only if everyone here turns this on.',
  'history.optInOn': '{name} turned on sharing history',
  'history.optInOff': '{name} turned off sharing history',
} as const;
