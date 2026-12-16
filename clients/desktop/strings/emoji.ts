// Emoji and spoilers in message text (2026-12-16-emoji-and-link-previews-design.md §§ 3 and 4): a hidden spoiler's name and
// its stand-in in every preview, and the two tooltips of a custom emoji that shows as `:name:`.
export const emoji = {
  // What a previewed or spoken body says in place of hidden text (a reply line, a notification, a search hit, read-aloud).
  'emoji.spoiler': 'spoiler',
  // The accessible name of a hidden spoiler in a message.
  'emoji.spoiler.hidden': 'spoiler, hidden, press Enter to reveal',
  // A custom emoji that cannot be shown reads as `:name:`, with one of these as its tooltip.
  'emoji.fallback.elsewhere': 'Custom emoji from another server',
  'emoji.fallback.removed': 'This emoji was removed',
};
