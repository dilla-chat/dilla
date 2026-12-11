// Flow 09 (docs/design/flows/09-roles-and-private-channels.md): roles and private channels copy. Keys: mention.*
export const mention = {
  'mention.role': '@{name}',
  'mention.role.secondary': 'role',
  // A message preview names a person it cannot resolve this, never the id inside the mention markup.
  'mention.unknownUser': '@unknown user',
  // A `<#id>` channel link whose channel the reader cannot see: never the name, never the id.
  'channel.unknown': '#unknown',
} as const;
