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
  // The tile menu (Jonas, 2026-12-13).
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
