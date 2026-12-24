# Music in chat

Enable the bot's Music capability in **Server settings → Bot**. Who may DJ is a
role permission: **Control music (DJ)**, under **Music** in a role's permissions.
Owners and administrators always can. The bot needs permission to connect and speak
in the voice channel. YouTube needs the host's yt-dlp playback tools. Its row in
**Server settings → Music** says whether they were found ("yt-dlp found on the host · playback ready") with **Check again**.

To let another member control music without making them an administrator:

1. Under **Server settings → Roles**, pick a role (or **New role**) and switch on
   **Control music (DJ)**. It saves at once.
2. Give that role to the member.

**Server settings → Music** lists the roles that have Control music ("Roles with
Control music: DJ. Owners and admins always can.") and **Edit in Roles** opens the
first of them.

The permission is checked for the voice channel you are in, with that channel's
permission settings: a channel can switch **Control music (DJ)** off for a role (or
on for one person) in that channel only. A DJ also needs **View channels** in that
voice channel: someone who cannot see the channel cannot control its music.

Control music is an ordinary permission, like the others in a role. Anyone who may
manage roles can give it to a role below their own highest role, or switch it on for
a role or a person in one channel's permission settings, as they can with any
permission they hold themselves. Servers that had approved DJ roles under the
old Music page keep them: on upgrade, every role the server's bot had approved got
**Control music (DJ)**.

The Music page also sets two defaults for the bot (people who manage the server
change them; they save as you pick them):

- **Default volume** (25, 50, 75 or 100, "For new sessions"): a track started while
  nothing plays or waits starts at this volume. A DJ can still change the volume.
- **Leave voice when idle** (5m, 15m or 30m): once nothing has played for this long
  (after Stop or Pause, or when the queue ends), the bot leaves the voice channel:
  it disconnects from the call, as it does when its connection ends any other way,
  and drops off the channel's list of people in voice. The next play brings it back.

The page also lists **Last 20 music starts**: how long each took from the command to the first sound, for
example "640 ms". A start that needed a first lookup of the track says "1180 ms, first lookup". A track that is
queued next, or one you played a moment ago, starts faster.

Each track plays to its very end, and the next queued track follows right after it with no gap, even when it takes a moment to start; skipping to the next track has no gap either. Starting `/play` again and again stays
fast, and `/stop` goes through the first time.

New installations start at volume 50 and 15 minutes. An instance that already saved its settings keeps them.

Join a voice channel and open the command picker by typing `/` at the start of a
community message. Choose a music command and fill its named fields, such as the
search query or URL for `play`. The composer validates required arguments and
permissions before sending. The complete music command list is in
[Bot commands](bot-commands.md).

Music results are private to the requester. Playback itself is heard in the
voice channel. One thing is public: when your `/play` starts the music, the bot
posts "{you} started music in {voice channel}" in the channel where you ran it, if that channel is a
[Bot channel](bot-commands.md#bot-channels), with a live player card (title, who asked for it, progress, and the queue under
**Up next**). In any other channel the music still plays and no card is posted. Everyone in that channel sees it. The card follows that track and
shows it finished once another plays or the bot leaves voice. The bot posts it
only for the person whose track just started, at most once a minute, and only in
a channel where that person may post. Queuing more tracks, pausing, skipping and
the other commands stay private.

In the desktop app the "started music" message carries a now-playing card under it: the track, a progress bar, pause,
skip and stop, the volume and "Up next". When another track plays, the card turns into "played this in {channel}".

![The now-playing card under the Bot's message](screenshots/gpui-music-card.png)

While you are in the voice channel with the bot, the same player sits in your
voice panel and, in the desktop app, in a bar at the top of the voice stage.

![The voice stage with the now-playing bar](screenshots/gpui-music-stage.png) Its controls work for DJs, owners
and administrators who are in that voice channel; anyone else sees a note saying
why. Commands target the voice channel the requester joined. Playback changes
require **Control music (DJ)** in that voice channel (owners and administrators have
it), and presence in that voice channel. The bot needs permission to connect and speak. Polls, reminders, and
other command results follow their own visibility rules in [Bot commands](bot-commands.md).

Typing `/play` or another slash expression into an ordinary message does not run
it. Use the command picker; to post slash text literally, choose **Send as text**
or prefix it with `//`. Edits, history replay, and bot-authored messages never run
music actions. Existing pending informational replies can still be recovered after
a bot restart, but old text commands are not resumed.

The bot's voice connection is for audio output only. It cannot subscribe to
people's microphone or screen-share tracks; the voice list labels it
**playback only**. This restriction is enforced by the server as well as the
music publisher.

Pause keeps your place: the Bot holds the YouTube stream, and play continues from the same second. After 10 minutes
paused, the Bot leaves the stream, and play continues from where you paused, just a few seconds slower. Stop releases the audio stream
and its provider resources. The Bot can
remain silently in the voice channel so the next track does not disconnect and
rejoin, for the **Leave voice when idle** time at most. This connection lasts at most
30 minutes and ends when the Bot is disabled or the channel is removed. A server disconnect stops playback; use a new playback
command to request a fresh connection.

When a call ends while a track is playing, the Bot leaves that track paused where it was and does not start the next
one by itself. Play it again when you want it.

## When the Bot can't play

If you ask for music and the Bot can't play it, it tells you why. The usual reasons: the voice channel is private and
the Bot is not a member of it, or the Bot is not allowed to join or speak there. The reply says what to change: add the
Bot to the private channel, or give it permission to connect and speak in the channel. Only you see that reply.

When the Bot is in the call but has no player there, the dock says "{bot}’s player is not available right now". If you
use a music control then, you get the notice "{bot} isn't playing music here." The dock text stays until the Bot starts
playing here again; dilla does not keep asking the Bot in the meantime.
