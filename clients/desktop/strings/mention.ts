// Flow 09 (docs/design/flows/09-roles-and-private-channels.md): roles and private channels copy. Keys: mention.*
export const mention = {
  'mention.role': '@{name}',
  'mention.role.secondary': 'role',
  // A message preview names a person it cannot resolve this, never the id inside the mention markup.
  'mention.unknownUser': '@unknown user',
  // A `<#id>` channel link whose channel the reader cannot see: never the name, never the id.
  'channel.unknown': '#unknown',
  // What a screen reader says for a `<#id>` pill the reader may open.
  'channel.pill.a11y': 'channel {name}',
  // What a screen reader says for an `@person` pill or an author name that opens the person's profile card.
  'mention.person.a11y': '{name}, open profile',
} as const;
