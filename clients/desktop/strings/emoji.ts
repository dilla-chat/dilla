// Emoji and spoilers in message text (2026-12-16-emoji-and-link-previews-design.md §§ 3 and 4): a hidden spoiler's name and
// its stand-in in every preview, the two tooltips of a custom emoji that shows as `:name:`, and the emoji picker.
export const emoji = {
  // What a previewed or spoken body says in place of hidden text (a reply line, a notification, a search hit, read-aloud).
  'emoji.spoiler': 'spoiler',
  // The accessible name of a hidden spoiler in a message.
  'emoji.spoiler.hidden': 'spoiler, hidden, press Enter to reveal',
  // A custom emoji that cannot be shown reads as `:name:`, with one of these as its tooltip.
  'emoji.fallback.elsewhere': 'Custom emoji from another server',
  'emoji.fallback.removed': 'This emoji was removed',

  // The picker (§ 5): its name, the search field, the empty result, the count a search announces and the skin-tone choice.
  'emoji.picker.label': 'Pick an emoji',
  'emoji.picker.search': 'Search emoji',
  'emoji.picker.empty': 'No emoji found',
  'emoji.picker.count': '{n} emoji',
  'emoji.picker.tone': 'Skin tone',
  'emoji.tone.none': 'No skin tone',
  'emoji.tone.1': 'Light',
  'emoji.tone.2': 'Medium-light',
  'emoji.tone.3': 'Medium',
  'emoji.tone.4': 'Medium-dark',
  'emoji.tone.5': 'Dark',
  // A cell's name when its emoji takes a tone: "thumbs up: medium-light skin tone" ({tone} is lower-cased).
  'emoji.toned': '{name}: {tone} skin tone',
  // A cell's name for a custom emoji of the server.
  'emoji.custom': 'custom emoji {name}',
  // The category bar's buttons and the grid's headings.
  'emoji.category.recent': 'Recent',
  'emoji.category.custom': 'Server emoji',
  'emoji.category.smileys': 'Smileys and emotion',
  'emoji.category.people': 'People and body',
  'emoji.category.animals': 'Animals and nature',
  'emoji.category.food': 'Food and drink',
  'emoji.category.travel': 'Travel and places',
  'emoji.category.activities': 'Activities',
  'emoji.category.objects': 'Objects',
  'emoji.category.symbols': 'Symbols',
  'emoji.category.flags': 'Flags',
  // The composer's `:shortcode` list: its name for a screen reader and its title.
  'emoji.suggestions': 'Emoji',
  // Server settings > Emoji (§ 4, custom emoji): the section, the count, the buttons, the add dialog and the lines it shows.
  'emoji.section': 'Emoji',
  'emoji.count': '{n} of 250',
  'emoji.hint': 'Members use these in messages and reactions in this server only. A PNG, JPEG, WebP or GIF image up to 2 MB.',
  'emoji.empty': 'This server has no custom emoji yet.',
  'emoji.add': 'Add emoji',
  'emoji.remove': 'Remove',
  'emoji.removeLabel': 'Remove :{name}:',
  'emoji.removeConfirm': 'Remove :{name}:? Messages that use it will show its name instead.',
  'emoji.removeBusy': 'Removing...',
  // Said aloud when an add or a remove lands.
  'emoji.added': 'Added :{name}:',
  'emoji.removedDone': 'Removed :{name}:',
  'emoji.dialog.title': 'Add emoji',
  'emoji.dialog.name': 'Name',
  'emoji.dialog.hint': 'Members type it between colons.',
  'emoji.dialog.save': 'Save',
  'emoji.dialog.saving': 'Saving...',
  'emoji.dialog.cancel': 'Cancel',
  'emoji.dialog.reading': 'Reading the image...',
  'emoji.dialog.preview': 'Preview at 20, 28 and 48 pixels',
  'emoji.dialog.pickAnother': 'Choose another image',
  // The add's lines: what the picture, the name or the server refused.
  'emoji.error.badName': 'Use 2 to 32 letters, digits or underscores.',
  'emoji.error.taken': 'This server already has an emoji with that name.',
  'emoji.error.limit': 'This server has 250 emoji. Remove one to add another.',
  'emoji.error.format': 'Use a PNG, JPEG, WebP or GIF image.',
  'emoji.error.tooLarge': 'That image is over 2 MB.',
  'emoji.error.pixels': 'That image is too big. Use one up to 1024 × 1024.',
  'emoji.error.frames': 'That animation has more than 120 frames.',
  'emoji.error.long': 'That animation is longer than 10 seconds.',
  'emoji.error.animatedTooLarge': "That animation can't be made small enough. Try a shorter one.",
  'emoji.error.offline': "You're offline. Try again when you're connected.",
  'emoji.error.forbidden': "You can no longer change this server's emoji.",
  'emoji.error.failed': "That didn't work. Try again.",
};
