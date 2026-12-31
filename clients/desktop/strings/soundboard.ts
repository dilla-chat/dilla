// Soundboard (2026-12-13): the voice panel's third button, its picker, the add dialog, the tile menu and the remove
// dialog (interface spec 2026-12-12-soundboard-design.md; the menu and remove copy is Jonas's, plan Task 10).
export const soundboard = {
  // The picker.
  'soundboard.name': 'soundboard',
  'soundboard.search': 'Search sounds',
  'soundboard.favourites': 'Favourites',
  'soundboard.volume': 'Soundboard volume',
  'soundboard.add': 'Add sound',
  // The empty state.
  'soundboard.empty': 'No sounds yet',
  'soundboard.emptyBody': 'Add a short clip and anyone in a call here can play it for the room.',
  'soundboard.arriving': 'Sounds are on their way. They arrive when another member is online.',
  // Tiles.
  'soundboard.play': 'play {name}',
  'soundboard.stop': 'stop {name}',
  'soundboard.preview': 'preview',
  'soundboard.star': 'favourite',
  'soundboard.denied': 'You can’t play sounds in this channel.',
  'soundboard.unavailable': 'This sound can’t be played.',
  // Press notices, under the grid for 3 s.
  'soundboard.cooldown': 'Wait a moment before playing another sound.',
  'soundboard.forbidden': 'You can’t play sounds right now.',
  // The add dialog: choosing a file.
  'soundboard.add.title': 'Add sound',
  'soundboard.add.lead': 'Everyone in {server} can play it in a call.',
  'soundboard.add.drop': 'Drop an audio file here',
  'soundboard.add.choose': 'Choose file',
  'soundboard.add.formats': 'MP3, OGG, WAV or FLAC. You trim it to 10 seconds or less in the next step.',
  'soundboard.add.unreadable': 'This file can’t be read as audio.',
  'soundboard.add.replace': 'Replace',
  // The add dialog: trim, icon and name.
  'soundboard.add.range': '{start} – {end}',
  'soundboard.add.length': '{length} s of 10 s',
  'soundboard.add.start': 'start',
  'soundboard.add.end': 'end',
  'soundboard.add.playSelection': 'Play the selection',
  'soundboard.add.icon': 'Choose an icon',
  'soundboard.add.icons': 'icons',
  'soundboard.add.name': 'Name',
  'soundboard.add.taken': 'There is already a sound called {name}.',
  'soundboard.add.levelled': 'Levelled to voice loudness when added.',
  'soundboard.add.tooLong': 'Shorten the selection to 10 seconds or less.',
  // Adding.
  'soundboard.add.adding': 'Adding…',
  'soundboard.add.added': 'Added {name}',
  'soundboard.add.limit': 'This server already has 48 sounds.',
  'soundboard.add.tooLarge': 'This sound is too large to add.',
  'soundboard.add.forbidden': 'You can no longer add sounds here.',
  // Final review I2: this device's clock ran ahead when it signed in, so every other member would refuse the sound.
  'soundboard.add.clock': 'This device’s clock was ahead when it signed in, so the sound wasn’t added. Check the clock, then try again later.',
  'soundboard.add.cancel': 'Cancel',
  'soundboard.add.cap': '48 of 48 sounds. Remove one to add another.',
  // The edit dialog (voice room handoff, Sound-Edit and Sound-Refusals).
  'soundboard.edit.title': 'Edit sound',
  'soundboard.edit.lead': 'Everyone in {server} sees the new name and icon.',
  'soundboard.edit.length': '{length} s',
  'soundboard.edit.clip': '{length} s · added by {name}',
  'soundboard.edit.hint': 'The clip stays as it is. To change the clip, add the sound again.',
  'soundboard.edit.empty': 'Give the sound a name.',
  'soundboard.edit.cancel': 'Cancel',
  'soundboard.edit.save': 'Save',
  'soundboard.edit.saving': 'Saving…',
  'soundboard.edit.retry': 'Try again',
  'soundboard.edit.close': 'Close',
  'soundboard.edit.saved': 'Saved {name}',
  // Why a sound was not saved.
  'soundboard.edit.offline': 'You’re offline. Nothing was changed.',
  'soundboard.edit.timedOut': 'You can’t edit sounds while you’re timed out. Nothing was changed.',
  'soundboard.edit.forbidden': 'You can no longer edit sounds in {server}.',
  'soundboard.edit.removedBy': '{name} removed this sound.',
  'soundboard.edit.removed': 'This sound was removed.',
  'soundboard.edit.changedBy': '{name} just changed this sound. The fields now show that change.',
  // A person whose name this device does not know, as {name} in the two lines about a change.
  'soundboard.edit.somebody': 'Somebody',
  // Their name for the sound arrived while the person was typing: what was typed stays.
  'soundboard.edit.changedUnder': '{name} just changed this sound. It’s called {sound} now. Save to use yours instead.',
  'soundboard.edit.unsure': 'Dilla can’t tell if the sound was saved. Try again.',
  'soundboard.edit.failed': 'The sound couldn’t be saved. Try again.',
  // The tile menu (Jonas, 2026-12-13; "Edit sound" and the menu's name from the voice room handoff).
  'soundboard.menu.label': 'actions for {name}',
  'soundboard.menu.edit': 'Edit sound',
  'soundboard.menu.favourite': 'Favourite',
  'soundboard.menu.unfavourite': 'Unfavourite',
  'soundboard.menu.preview': 'Preview',
  'soundboard.menu.remove': 'Remove sound',
  // The remove dialog (Jonas, 2026-12-13).
  'soundboard.remove.title': 'Remove {name}?',
  'soundboard.remove.body': 'It is removed for everyone in {server}. This can’t be undone.',
  'soundboard.remove.cancel': 'Cancel',
  'soundboard.remove.confirm': 'Remove sound',
  'soundboard.remove.removed': 'Removed {name}',
  // Task 10 M1: a removal the server refused (403), in the tone of soundboard.add.forbidden.
  'soundboard.remove.forbidden': 'You can no longer remove this sound.',
};
