// Flow 12 (docs/design/flows/12-phone-shell.md): navigation copy. Keys: nav.*
export const nav = {
  'nav.tab.dms': 'DMs',
  'nav.channel.menuOf': '{name} menu',
  'nav.call.open': 'open the call in {where}',
  'nav.link.offline': 'Offline. Reconnecting…',
  'nav.link.connecting': 'Connecting to {node}…',
  'nav.link.unconfirmed': 'Showing the last known servers and channels. {node} has not confirmed them.',
  'nav.link.unconfirmedRead': 'You can read; sending waits.',
  'nav.link.unconfirmedField': 'Sending waits until {node} answers.',
  'nav.link.unconfirmedFieldLabel': 'Message field. Sending waits until {node} answers.',
} as const;
