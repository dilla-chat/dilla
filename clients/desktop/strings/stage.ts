export const stage = {
  'stage.screen': '{name}’s screen',
  'stage.fullscreen': 'full screen',
  // Signal task 8 (README §5.6), the prototype's copy and case: the focused tile's Grid, the call bar's words, its stats line,
  // the tiles' own and bot names, and the not-joined preview.
  'callStage.grid': 'Grid',
  'callStage.bar.mute': 'Mute',
  'callStage.bar.unmute': 'Unmute',
  'callStage.bar.deafen': 'Deafen',
  'callStage.bar.undeafen': 'Undeafen',
  'callStage.bar.camera': 'Camera',
  'callStage.bar.share': 'Share',
  'callStage.bar.stopShare': 'Stop sharing',
  'callStage.bar.leave': 'Leave',
  'callStage.tile.you': '{name} (you)',
  'callStage.tile.bot': '{name} · playback only',
  // Desktop polish 1 (§5.6): a share tile's caption, beside its LIVE tag.
  'callStage.screenOf': '{name} · screen',
  // Ruling (the prototype's copy): your own share's caption.
  'callStage.screenYours': 'Your screen',
  'callStage.preview.join': 'Join voice',
  'callStage.preview.one': '{name} is here',
  'callStage.preview.many': '{names} are here',
  'callStage.preview.and': ' and ',
  'callStage.preview.nobody': 'Nobody is here yet',
  // Fix round 1 (Jonas): the person menu of a voice occupant or a stage tile, and the call code in a voice row's menu.
  'callStage.menu.label': 'actions for {name}',
  'callStage.menu.where': 'in {room}',
  'callStage.menu.volume': 'User volume',
  'callStage.menu.streamVolume': 'Stream volume',
  'callStage.menu.value': '{n}%',
  'callStage.menu.muteForMe': 'Mute for me',
  'callStage.menu.copy': 'Copy username',
  'callStage.menu.copied': '@{name} copied',
  // Wave B task 4: your own menu in a call (the prototype's): Mute and Deafen are the call bar's words with their shortcuts.
  'callStage.menu.moveTo': 'Move to',
  'callStage.menu.leave': 'Leave voice',
  'callStage.menu.moved': 'You moved to {room}',
  // Task 8c (README §5.6): the share dialog and the live share's quality menu.
  'callStage.share.title': 'Share your screen',
  'callStage.share.quality': 'Stream quality',
  // The share dialog's quality button: the setting it holds.
  'callStage.share.qualityLabel': '{res} · {fps} fps',
  'callStage.share.source': 'Source',
  'callStage.share.resolution': 'Resolution',
  'callStage.share.frameRate': 'Frame rate',
  'callStage.share.estimate': 'About {mbps} Mb/s up',
  'callStage.share.estimateHeavy': 'About {mbps} Mb/s up · may drop frames on your link',
  // The desktop's screen-share picker (ScreenSourcePicker; beta.5's screen-picker-page.tsx copy). Its title is
  // callStage.share.title.
  'callStage.share.pickerScreens': 'Screens',
  'callStage.share.pickerWindows': 'Windows',
  'callStage.share.pickerCancel': 'Cancel',
  'callStage.share.pickerEmpty': 'Nothing to share here',
  // Desktop polish 1 (#37): your own share sends no sound, on its tile; Add sound opens "Your share" (its sound
  // pills). Where application audio does not exist, only the line, with no action.
  'callStage.share.noSound': 'Sharing without sound',
  'callStage.share.addSound': 'Add sound',
  'callStage.share.soundUnsupported': 'This system can’t share an app’s sound',
  // Share flow (docs/superpowers/specs/2026-12-16-share-flow-design.md): one dialog for both share buttons. The sound
  // others hear is always chosen: a window brings its own (selected), a screen none unless an app is picked.
  'callStage.share.soundLabel': 'Sound others hear',
  'callStage.share.soundNone': 'No sound',
  'callStage.share.soundAll': 'All apps',
  'callStage.share.soundOf': '{name}’s sound',
  'callStage.share.soundNothing': 'Pick a window or a screen first. Dilla’s own call audio is never shared.',
  'callStage.share.soundOfWindow': 'Others hear what {app} plays. Dilla’s own call audio is never shared.',
  'callStage.share.soundOfScreen': 'A screen is shared without sound unless you pick an app. Dilla’s own call audio is never shared.',
  'callStage.share.choose': 'Choose what to share',
  'callStage.share.shareName': 'Share {name}',
  'callStage.share.continue': 'Continue',
  'callStage.share.sharingName': 'Sharing {name}',
  'callStage.share.stopName': 'Stop sharing {name}',
  'callStage.share.stoppedName': 'Stopped sharing {name}',
  // Where the system's own dialog picks the source (the portal): Dilla never learns its name.
  'callStage.share.yourScreen': 'your screen',
  'callStage.share.systemTitle': 'Your system picks the window or screen',
  'callStage.share.systemBody': 'On this desktop the choice is made in the system’s own dialog, which opens next. Set the sound and quality here first.',
  'callStage.share.systemSound': 'The system does not tell Dilla which window you pick, so choose the app whose sound others hear.',
  // macOS without Screen Recording: the grid's place says so, with a way there.
  'callStage.share.openSettings': 'Open System Settings',
  // The live share's own popover.
  'callStage.share.yours': 'Your share',
  'callStage.share.change': 'Change',
  // share-stop.html: its quality section's heading, a frame rate's segment, and the line under them.
  'callStage.share.yoursQuality': 'Quality',
  'callStage.share.fps': '{fps} fps',
  'callStage.share.estimateAtOnce': '{estimate}. Changes apply at once.',
  // share.html: the share dialog's quality popover says the choice is kept.
  'callStage.share.estimateRemembers': '{estimate}. Dilla remembers this for next time.',
  // Tile stats (the prototype's): the own microphone's codec and rate (a screen's quality is its badge's, below).
  'callStage.stat.codec': '{codec} {khz}k',
  // Fix round 1: another person's ping, as their own device publishes it.
  'callStage.stat.ping': '{ms} ms',
  // Share quality badge (Jonas 2026-12-16, "Both", "Always on the tile"): a screen share's quality as shared, plus what
  // this device gets when that is lower; and the same, spoken, in the share tile's accessible name.
  'callStage.badge.quality': '{height}p{fps}',
  'callStage.badge.now': '{setting} · now {live}',
  'callStage.badge.spoken': '{height}p {fps} frames per second',
  'callStage.badge.spokenLowered': '{setting}, lowered',
  'callStage.tile.screenQuality': '{screen}, {quality}',
  // Share quality badge Task 3 (Jonas 2026-12-16, "show how many is watching the stream like discord"): the count beside
  // the badge, spoken; the list of watchers past its eighth row; the share tile's accessible name with the count.
  'callStage.watching.spoken': '{count} watching',
  'callStage.watching.more': '+{count} more',
  'callStage.tile.screenWatching': '{screen}, {watching}',
  // Task 8b (README §6.6): the music player (NowPlaying), the prototype's copy. 'music.blocked.dj' is today's DJ rule (the
  // "Control music" role permission is wave C), worded like the /play refusal.
  'music.error.operation-unavailable': "{bot} couldn't do that right now. Try again.",
  'music.error.unavailable': "{bot} couldn't load that track. Try again or try another link.",
  'music.error.not-found': "{bot} isn't playing music here.",
  'music.error.conflict': 'The player changed. Try again.',
  'music.error.unconfirmed': "The track didn't start. Try again.",
  'music.error.transport': "Couldn't reach {bot}. Check your connection and try again.",
  'music.error.stale': 'The player is out of date. Try again in a moment.',
  // The dock's row while the Bot is in the call but its player could not be read (Jonas 2026-12-04): pause and skip stay.
  'music.unavailable': '{bot}’s player is not available right now',
  'music.region': 'Music player',
  'music.playing': 'Now playing',
  'music.paused': 'Paused',
  'music.stopped': 'Stopped',
  'music.idle': 'Nothing playing',
  'music.idleIn': '{bot} is idle in {room}. /play starts the next one.',
  'music.left': '{bot} left voice',
  // Fix round 2: an announced track that is no longer the one playing, and a room this viewer cannot see.
  'music.finished': 'Finished',
  'music.ended': '{bot} played this in {room}',
  'music.someRoom': 'a voice channel',
  // Fix round 1 (Jonas 2026-10-28): Glenn's public message where /play ran, the prototype's copy.
  'music.started': '{name} started music in {room}',
  'music.play': 'Play',
  'music.pause': 'Pause',
  'music.skip': 'Skip',
  'music.stop': 'Stop',
  'music.position': 'Playback position',
  'music.positionValue': '{pos} of {dur}',
  'music.queue': 'Up next · {n}',
  'music.upNext': '{n} up next',
  'music.volume': '{n}%',
  'music.volumeName': 'Volume',
  'music.queueList': 'Queue',
  'music.meta': '{source} · requested by {name} · {room}',
  'music.metaNoRequester': '{source} · {room}',
  'music.source.youtube': 'YouTube',
  'music.blocked.join': 'Join {room} to control playback',
  'music.blocked.dj': 'A DJ, owner, or administrator must control music in this voice channel.',
};
