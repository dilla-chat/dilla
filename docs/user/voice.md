# Voice, calls and media files

This page continues [Getting started](getting-started.md). It describes voice channels, calls in direct messages,
camera and screen share, push to talk, sounds, AFK channels, and audio and video files in the desktop app (updated
2026-12-25). Every quoted line is the text the screen shows; `{name}` stands for a person's display name (or
username), and `{where}` for the voice channel or the direct message the call is in.

Voice works in the desktop app, one window per instance, and needs a microphone only to talk: without one you can still
listen.

## Join and leave a voice channel

![Ada alone in the voice channel Lounge of Midgard Crew: her name under Lounge in the channel list, her tile "Ada
(you)" on the stage, the call panel above her user panel, and Mute, Deafen, Camera, Share and Leave along the
bottom](screenshots/gpui-voice-stage.png)

A server's voice channels sit in the channel list among its text channels, in the server's order, each with a speaker
icon ([One channel list](getting-started.md#one-channel-list)). A new server starts with one called general, and its
owner can add more with the **+** at the top of the list ([Add a channel](getting-started.md#add-a-channel)); here the
voice channel is Lounge. While people are in one, it shows how many are in it, and the people are listed under it, one line
each, with the same small icons the tiles have ([the participant icons](#the-participant-icons)). People who joined
the server after you opened the app are shown by name too.

One click on a voice channel opens it and shows who is there ("Nobody is here yet", "{name} is here"). To join, press
**Join voice** there, double-click the channel in the list, or press the phone icon its row shows under the pointer.
The row of the channel you are in has no join icon and no coloured speaker: its name turns bold and the screen reader
adds "connected". The call panel above your user panel grows in, says "Connecting…" over the channel name, then "Voice
connected" over the channel name and your ping, and a screen reader hears "You joined {where}." Each person in the
call has a tile with their name and their state.

**Leave**, in the call panel or in the stage's call bar, leaves the call ("You left {where}."). If you were the only
one left in the call, leaving ends it. If you join again right after leaving, the call panel can stay at "Connecting…"
for up to 30 seconds while the instance finishes your earlier leave; a screen reader hears "Rejoining {where}. This
can take up to 30 seconds." Leaving puts focus back on the voice channel's row in the list.

### The participant icons

Small icons say what a person is doing. Muted is a crossed-out microphone and deafened is crossed-out headphones, both
in red. Someone who is deafened is muted too, so they show both side by side. The icons have no visible word: a screen
reader hears "muted" and "deafened". On a tile they stand before the name. Under a channel in the list they stand at
the right, in line with the channel row's count, after a camera icon for someone whose camera is on and a LIVE tag for
someone who shares their screen. A person with no icon is unmuted.

Three states keep their words, because they are about trust and what you can hear:

| The tile says | What it means |
|---|---|
| "connecting" | They are joining; nothing of theirs is played yet |
| "not heard yet" | They are in the call, and nothing from their device has been checked yet. It is not shown for someone who is muted or deafened and sends no camera or screen: their device sends nothing to check, so you see only the muted (or deafened) icon. Nor is it shown for a music Bot, which is playback only and sends nothing while it plays nothing |
| "unverified stream" | Something arrives in their name that is not one of the call's devices; nothing of it is shown or played |

A music Bot has a **playback only** tag after its name, in the channel list and on its tile, and a blue square avatar.
Whoever is speaking has a green ring around their avatar in the list; on the stage their tile has a green edge and
three small moving bars after the name.

**Speaking lights within a beat.** The app reads the level of the audio it plays (and, for yourself, of your own
microphone) and lights the ring as soon as someone speaks, without waiting for the instance to say so. Your own light
comes on almost at once and goes dark about half a second after you stop. It shows only while your microphone is
really sending: never while you are muted or paused, or while push to talk is up, and nobody's ring lights while the
call is paused for you. The ring lights at 0 % too, from the audio dilla decodes (the same as while you are deafened),
even though nothing plays.

**Any sound from a microphone lights the ring.** A ring lights whenever sound from someone's microphone reaches you,
even background noise, a cough or a short sound, and it still lights while you are deafened. Screen-share sound does not
light anyone's ring: only microphones do.

Each person's menu has **User volume**: right-click their tile or their line in the list ([Your voice
menu](#your-voice-menu)). It changes how loud that person is for you only, from 0 % to 200 %; 100 % is the volume they
arrive at. While it is not 100 %, their tile shows the value. A screen share's tile has **Stream volume** in its menu.
Your own tile has no volume.

### The call panel

![The call panel in the sidebar while Ada reads #general: the link bars, "Voice connected" over "Lounge · 3 ms",
noise suppression and leave, and the camera and share screen buttons, above Ada's user panel ("in Lounge") with mute
and deafen](screenshots/voice-dock.png)

While you are in a call, the call panel sits above your user panel, on every screen, the call's own stage included. On
the stage the call bar and its own Now playing bar stay as they are, so the panel and the call bar both show. When
music from the Bot plays, its compact Now playing row sits on top of the panel, with its title, time and the pause and
skip buttons. The top bar has no call indicator.

The panel's top row shows the connection as three bars and a label over a line with the place and your ping:

| The label says | What it means |
|---|---|
| "Connecting…" | The call is joining or rejoining; the line has the place alone, and the bars stand amber |
| "Voice connected" | The call is in and the link is good (under 150 ms, and no more than 5 % of packets lost); the bars are green |
| "Weak connection" | 150 to 300 ms; amber |
| "Bad connection" | Over 300 ms, or more than 5 % of packets lost; red |
| "Call paused" | A person's identity changed and the call is paused for you |

The line under the label is "{place} · {ping}", such as "Lounge · 24 ms". Before
the first reading the ping is left out, with no "— ms". The colour is never the only signal: the label says the same, and
a screen reader hears the label changes once each ("Connecting to {where}.", "Voice connected.", "Weak connection.",
"Bad connection.", "Call paused."), never the ping as it changes. On the call's own stage, "Call paused." is left to the
stage's own notice.

The three bars are a button, **Connection details**. Point at it, or Tab to it, and a few details show: **Ping**,
**Upload**, **Download** and **Packet loss**, then "Press for more". The rates are in kb/s, read every two seconds on
your own device and never sent to the server. Escape hides them. Press the bars (or Tab to them and press Enter or
Space) to open **Connection**, the statistics, above the panel. Press the label, or Tab to it and press Enter or Space,
to go back to the call: the voice channel's stage, or the direct message of a DM call; on the call's own stage that does
nothing more than focus it. Settings → Diagnostics shows the connection too.

![Connection with a good link, open above the call panel: the Good pill, ping 3 ms, jitter 1 ms and packet loss 0.0 %,
the flat 60-second ping graph, the audio rows, and the route through media.example.org, direct over UDP, end to end,
12 min and 0 reconnects](screenshots/voice-connection-stats.png)

**Connection** shows, from the top:

- a pill, "Good", "Weak", "Bad", "Connecting" or "Paused", which follows the panel's own label;
- **Ping**, **Jitter** and **Packet loss**. Whatever is over its limit turns amber, or red when it is bad;
- a graph of your ping for the last 60 seconds, with its lowest, average and highest. It shows the last minute even
  right after you open it, and it scrolls smoothly while new readings arrive;
- one sentence when something is off, saying what it means and what to try;
- **Audio**: what you send (codec, sample rate and rate), what you receive, the packets lost on the way out, and the
  noise suppression mode;
- **Your share** (and **Your camera**), while you share or have the camera on: the size and frame rate, the codec and
  bitrate, and what holds it back;
- **Route**: the media server, the path to it ("Direct" or "Relayed", over UDP, TCP or TLS), the encryption, and how
  long you have been in the call and how many times the link reconnected. "Frames that could not be decrypted" shows
  only when there were some.

The numbers are measured on your device. Ping and Packet loss show the panel's own two-second values; the graph and
the rest update once a second while the statistics are open. The minute before you opened them comes from the panel's
two-second readings. Copy and the statistics send nothing to the server. Apart from them, during every call the app
tells your server about every 10 seconds how the connection does: the ping, the packet loss, whether it is direct or
relayed, and how many frames it encrypted and could not decrypt, with no address, for the admin's diagnostics. **Copy
statistics**, the copy icon at the top, puts the numbers on the clipboard as text for a bug report: it has no names,
and it does include the media server's host. Copy marks the older two-second readings with "(earlier: every 2 s)", and
a gap of more than 5 seconds is never filled in with made-up readings. A media server given as an IP address shows "—"
and is not copied. Escape, the close button, pressing the bars again or pressing outside closes it. If you move to a
different channel the statistics stay open and show the new call's numbers. The statistics, the soundboard and **Your
share** take turns: opening one closes the others, and while **Your share** is open at the panel it covers the bars,
so open the statistics after closing it.

To the right of the status are two icon buttons. **Noise suppression** switches noise suppression off, and back to the
mode you last used (Lightweight if you had none); the mode itself is chosen in Settings → Voice & audio, and the
button is pressed while noise suppression is on. **Leave** leaves the call. Below them, **camera** and **share
screen** each take half the row; they start and stop your camera and your screen share, the same way the call bar on
the stage does. The panel has no microphone meter: the level of your microphone is in Settings → Voice & audio. It has
no mute or deafen either: those are in the user panel under it, which is always there ([the user
panel](getting-started.md#the-user-panel)). It stays on screen while you read other channels, so you can leave from
anywhere. Point at an icon, or reach it with Tab and the arrow keys, and its name shows above it; Escape hides the
name again.

With reduced motion the panel appears and goes at once, with no stagger and no bars popping, and the bars stand still.

The stage has a call bar of its own along the bottom. On the left it names the channel, with your ping and your rates;
on the right are **Mute**, **Deafen**, **Camera**, **Share** and **Leave**. Its mute and deafen are the same ones as
in the user panel, shown again where your hands are. On a wide stage each button has its word, and Mute and Deafen
show their shortcut; where the stage is narrow the others are icons and **Leave** keeps its word, and where it is
narrower still **Leave** is an icon too, and at the least width only Mute and Leave are left: the sidebar still has the
others. What counts is the room the stage has beside an open side panel, not the window.

### The stage

![Ada's own tile focused on the stage in Lounge, with Grid and full screen in its corner and "opus
48k"](screenshots/voice-stage-focused.png)

The stage has one tile for each camera or screen, in the size that fits the room it has. A person has one tile for
themself (their camera,
or their initials without one), and, while they share, one more for the screen, named "{name} · screen" with a LIVE
tag. With no one sharing it is a grid. When there are more people than fit, the grid scrolls, and a line at its foot
says how many are left ("4 more below"): scroll, or use the arrow keys, to get to them.

- **Focus.** Click a tile to make it large; the others sit in a strip below it. Click it again, or press Escape, for
  the grid.
- **A new screen share** from someone else comes to the front on its own, when no tile is focused. It happens once
  for a share: if you unfocus it, it stays a tile. Your own share does not take the focus when you start it, and a share someone starts while another tile is
  focused does not take over.
- **Full screen** for one tile: the button in the top right corner of the large tile, beside **Grid**, or a
  double-click on a picture. Escape leaves it.
- Nothing restarts when you change the focus: the pictures keep playing.
- **In a tile's corner:** your own tile shows what your microphone sends ("opus 48k"), and a screen its quality, like
  `1080p60` ([Quality and who is watching](#sharing-your-screen)). Another person's camera shows nothing there.
- **Your own share** is named "Your screen". A new share from someone else takes the focus on its own; yours does not
  take it from what you are watching. The film strip of the other tiles scrolls when they do not fit, and it scrolls to show the tile you select.

With the keyboard the tiles are one Tab stop:

| Key | What it does |
|---|---|
| Arrow keys | Move between the tiles; in the strip under a large tile, Arrow Left and Arrow Right |
| Home, End | Go to the first and the last tile |
| Enter or Space | Makes the tile large; again, back to the grid |
| Shift+F10 or the Menu key | Opens the person's menu under the tile ([Your voice menu](#your-voice-menu)) |
| Escape | Closes an open menu, leaves full screen, or takes a large tile back to the grid |

### Members beside the stage

![Ada and Mira in the call in Lounge, with the members open beside the stage: "In Lounge" with Mira and Ada, then Helm,
Online, Bots and Offline, and a speaker on Björn's row, who is in Upstairs](screenshots/voice-stage-members.png)

**Members**, at the right of the stage's title, opens the server's member list beside the call. The number on it is how
many people can see the channel. Control/⌘+Shift+P does the same, from a voice or a text channel, unless you chose that
key for Mute, Deafen or push to talk.

- **The first section is the call**: "In Lounge", with everybody who is in it. Nobody is listed twice; the people who
  are not in it follow as in a text channel, by role, online and offline. It works before you join too.
- **The marks on a row** are those of the channel list: a green ring for who is speaking, a crossed-out microphone or
  headphones, a lock when a moderator did it, and LIVE while they share. A small speaker says that somebody is in another
  voice channel; point at it, or let a screen reader read the row, for which one.
- **A row** opens the person's profile card with a click or Enter, and their menu with right-click, Shift+F10 or the Menu
  key, the same menu as on their tile. The list is one Tab stop: the arrows, Home and End move in it.
- **When the list cannot be read**, the people in the call stay, and under them it says "Couldn’t load the rest of the
  server." Dilla keeps trying; **Try again** asks at once.
- **In a narrow window** (under 1024 points) the list closes once by itself, so that the stage keeps its room. You can
  open it again there.
- Making a tile large leaves the list open. Full screen shows the picture alone, and the list is back after it.
- The stage remembers its list apart from the text channels': there it starts closed.

### The call's chat

![Five people in the call in Lounge, with Chat open beside the stage: the note that only people in the call, and the Bot,
see it, a few lines, and the field "Message the call"](screenshots/call-chat.png)

**Chat**, beside Members in the stage's title, opens a chat for the people in the call, for the link or the word that is
hard to say aloud. Control/⌘+Shift+T does the same. Chat and Members take turns in the same place.

- **Who sees it.** The people who are in the call when a line is sent, and the Bot when it plays music there. Lines are
  end-to-end encrypted, like the call.
- **It is gone when the call ends** for you. The apps keep the lines in memory only, and they are gone from them when the
  call ends: they are in no history, no search and no notification, and no other device of yours shows them later. When
  you leave and come back, the chat is empty. So it is when dilla loses the call and joins it again by itself.
- **The server** holds the lines sealed, without a key to read them. From server 0.7.0, the messages in a voice room's
  chat are deleted from the server when the call ends. On an older server they can stay for up to 30 days.
- **Who joins later** sees what is written from then on, and "Messages sent before you joined are not shown."
- **Not promised:** anybody in the call can copy a line or take a picture of the screen.
- **Everybody needs a new enough app.** Somebody whose app does not have the chat yet does not see the lines, and gets no
  hint that there are any. If you are not answered, say it aloud.
- **Writing.** Enter sends, Shift+Enter makes a new line. A line holds up to 640 bytes, about 640 plain letters; accented
  letters and emoji take more. Over that it says "That is too long for the call’s chat."
- **When a line does not go.** It stays with "Not sent." and **Send again**. "This may not have been sent." means that
  dilla got no answer: the others may have it, and sending it again does not show it twice. A line that was not taken
  within 30 seconds is not sent later by itself.
- **While you are muted** you can write. In a **timeout** you can read, but not write: the field says until when.
- **While the chat is closed** a dot on the button says that there are new lines, and a triangle that one of yours may not
  have been sent. There is no sound.
- **With a screen reader** the lines that arrive while the chat is open are read out with the writer's name. While it is
  closed you hear how many are new.
- Lines of people you blocked are folded into one row, as in a text channel.
- In a direct message's call there is no such chat: you have the conversation.

An open voice channel's call setup that nobody has used for 10 minutes is renewed by the instance the next time
someone joins. You do not have to do anything.

## Mute, deafen and push to talk

There is one **mute** and one **deafen** at the bottom left, in the user panel, in a call and out of one. **mute**
turns your microphone off ("Microphone muted.") and, pressed again, on ("Microphone on."). **deafen** turns off
everything you hear, and mutes you too ("Sound off."); pressed again, it turns it back on ("Sound on."). These buttons
keep their names: while one is on its icon changes (a crossed-out microphone, crossed-out headphones) and is drawn in
red with a line under it, and a screen reader says "pressed". The stage's call bar has a copy of each.

**Mute is enforced from the first frame.** A call you join muted starts with the microphone closed, and a mute you
press while the call is still starting takes effect at the press: nothing of you is sent before the call is up.

Outside a call the two buttons set how your next call starts, and this device keeps them: press **mute** and you join
muted (pressed again, you do not); press **deafen** and you join deafened. If you were muted when you left a call, you
join muted. If you join deafened, pressing **deafen** again turns your sound back on and brings back the mute there was
before: if you were not muted, the others hear you.

Closing the app leaves the call; the others see you leave. Join again to come back.

| Key | What it does |
|---|---|
| Control/⌘+Shift+M | Mutes or unmutes, from anywhere in the app, in a call or out of one |
| Control/⌘+Shift+D | Deafens or undeafens, from anywhere in the app, in a call or out of one |
| Control/⌘+Shift+P | Opens or closes the members beside the stage or the conversation, unless you chose that key for Mute, Deafen or push to talk |
| Control/⌘+Shift+T | Opens or closes the call's chat beside the stage, and the threads beside a text channel, unless you chose that key for Mute, Deafen or push to talk |
| Arrow Left, Arrow Right, Home, End | Move between the buttons of the call panel, the user panel or the stage's controls |

Control or ⌘ works on every system. There are no single-key shortcuts. Settings → Keyboard lists them under **Voice
keys**, with **Change** and **Reset** on mute and deafen. Push to talk's key is shown there too, with a **Voice & audio**
button: it is set in Settings → Voice & audio, with its release delay.

### Rebinding the keys

In **Settings → Keyboard**, press **Change** beside **Mute** or **Deafen** (for push to talk, **Change** beside **Push
to talk key** in Settings → Voice & audio, below); the row says "Press a key…" (Escape or **Cancel** leaves it as it was), and you press the chord you want. **Reset** goes back to the default.
Mute, deafen and push to talk take any key that does not type text, alone or with modifiers, such as F5 or Insert. A key
that types a character, a letter, a digit or punctuation such as - or § included, works only held with Control, Alt or
⌘ (Shift alone is not enough; on a Mac only Control or ⌘, since Option with a key types a character, as AltGr does on
Windows), so a shortcut never takes a key you type with, in Dilla or in another app. A chord Dilla
already uses, text editing such as Control+C included, is refused with the reason. The mute and deafen keys belong to
this device; the push-to-talk key is kept for the instance.

A key set before this rule that types text (- or §, for example) no longer works: its row says "Your key … types text,
so it no longer works", mute and deafen use their default key meanwhile and push to talk has none, until you press
**Change** or **Reset**.

### Shortcuts in other apps

By default these keys work while Dilla has focus. Turn on **Shortcuts work in other apps** in Settings → Keyboard and
they work while another window has focus too. The switch is kept per device and is off by default.

- **Linux with X11, Windows and macOS:** Dilla observes the keys; it does not take them from the app in front. On macOS
  the first time asks for Input Monitoring, with the line "Allow Dilla in System Settings → Privacy & Security → Input
  Monitoring". On Windows a key another program sends (an AutoHotkey script, a mouse's own utility) counts like one you
  press, as in Discord, so a program that sends the bound key can trigger it; a key sent by a program with fewer rights
  than Dilla (such as a browser's sandboxed page process) does not.
- **Linux with Wayland:** Dilla uses the desktop's own service for shortcuts, the GlobalShortcuts portal (KDE Plasma
  5.27 or newer, GNOME 48 or newer, Hyprland). The desktop shows its own dialog, and asks again only when you change a
  binding. Where the portal is missing the switch is unavailable, and says why.

With the switch off, a push-to-talk key held when the window loses focus is released; with it on, it stays held until
you let go.

If you talk softly, or use a quiet laptop microphone and others can't hear you, set a manual sensitivity: in
Settings → Voice & audio, turn off **Set sensitivity automatically** and drag the line lower. Or use push to talk.

When push to talk is on, the mute button in the user panel carries a small "PTT" tag.

**Voice activity** is the default: the microphone sends while your voice is over the sensitivity line (below). To use
**push to talk** instead:

1. Open **Settings → Voice & audio**, and under "Input mode" choose "Push to talk". The microphone closes at once.
2. Next to "Push to talk key", press **Change** (Settings → Keyboard shows this key and opens this row). The row says
   "Press a key…" with **Cancel** (Escape cancels too).
3. Press the key. Any key that does not type text works, alone or with modifiers, such as Pause, Scroll Lock, F13 to
   F24, Control+Space or Alt+F5. A key that types a character (a letter, a digit, or punctuation such as - or §) works
   only held with Control, Alt or ⌘ (on a Mac Control or ⌘); Shift alone is not enough. A chord Dilla already uses, including text editing such
   as Control+C, is refused with the reason. Insert works too, but screen readers use it as their own key, so it is not
   suggested.

There is no key until you set one ("No key set"). Hold it to talk. With [Shortcuts work in other
apps](#shortcuts-in-other-apps) off it works while the Dilla window has focus and no text field does. With the switch
on it works from any window, a Dilla text field included; the key never types there, since a key that types text is
refused. **Release delay** (0 to 1000 ms, 200 ms unless you change it) keeps sending that long after you let go, so
word endings are not cut; pressing the key again within the delay keeps the microphone open, and **mute** closes it at
once.

![Settings → Voice & audio: the input and output devices with their volumes, the mic test with Let’s check, its meter and threshold line, Set sensitivity automatically, and Input mode](screenshots/voice-settings-section.png)

Settings → Voice & audio has these groups:

- **Devices**: **Input device** and **Output device** ("System default" unless you pick one), each with its **Volume**
  (0 to 200 %, 100 % unless you change it). The input volume is applied on this device before your voice is encrypted;
  the output volume scales everyone you hear. Right under Output volume is **App sounds volume** (0 to 100 %, 100 % unless
  you change it): it sets how loud dilla's own sounds are (call sounds, the ring, holiday sounds and the About tune). It does
  not change people's voices, screen-share sound or the soundboard. Each device keeps its own setting. A call plays on the output device you picked: change it during a call and
  the sound moves at once. If that device cannot be opened, the call plays on System default and says "Your speaker
  could not be opened. Dilla is using System default." On Linux, Input device and Output device list what your
  desktop's sound settings list (PipeWire or PulseAudio), by the same names. System default follows the default you set
  there, even during a call. Without PipeWire or PulseAudio, Dilla lists one entry per sound card. If a device you
  picked is unplugged, Dilla says which one ("Your microphone was disconnected. Dilla switched to System default.", or
  the same for your speaker), in a call and during Let’s check, and uses System default. If the sound server restarts,
  Dilla goes back to the device you picked, or to the same System default device, and says nothing. If it fails again
  within five seconds, Dilla does not try it again: it uses System default and says so.
- **Microphone**: **Let’s check** plays your microphone back to you live for up to ten seconds, through the same chain a
  call sends (echo cancellation and automatic gain, noise suppression, input volume and the sensitivity gate), on the
  output device you chose; wear headphones, or your speakers feed back into the microphone. Nothing is recorded or
  uploaded, and **Stop testing**, the ten seconds, leaving the screen or changing a device releases the microphone. The
  meter shows your level in 50 segments; the white line is the **sensitivity threshold**: dilla sends your voice only
  while the level is over it. The pill says "Not testing", "You’re being heard" or "Too quiet to send", with the level and
  the threshold in dB beside it. With **Set sensitivity automatically** on (the default), dilla puts the line 18 dB over
  your room's noise (between −38 and −30 dB) and keeps it there as the room changes. A voice quieter than −38 dB is cut.
  The automatic line is stricter than before: speech from across the room or from another room, and steady background
  noise, no longer get through. If you talk softly and others can't hear you, turn it off and set the sensitivity yourself, or use push to talk.
  Turn it off to drag the line yourself, or move it with the arrow keys (1 dB) and Page Up and Page Down (10 dB). A
  voice under the line is not sent at all: while the gate is closed (and while you are muted) nothing leaves your
  device but a small keep-alive now and then, and the others hear silence. Keyboard clicks, fans and other noise are not
  sent while you are not speaking: dilla listens for a voice (on your device; nothing leaves it) as well as for
  loudness. The gate opens on the first word (a short look-ahead keeps the word's start, which now begins about 20 ms later
  than before) and stays open 400 ms after you stop, so soft word endings are not cut (a soft, trailing-off voice keeps it open for up to 800 ms after your last clear speech; sooner, 400 ms, once nothing sounds like a voice). The test plays you back the same way a call sends. Settings
  never opens the microphone except during Let’s check, and Let’s check is not available during a call. **Input mode**
  is **Voice activity** or **Push to talk** (above), with the push-to-talk key and its release delay. Push to talk turns
  the sensitivity gate off: the key decides.
- **Processing**: **Noise suppression** has **Automatic** (beta), **Lightweight** and **Off**. Lightweight uses RNNoise
  locally and remains the default, including existing On preferences; Automatic picks the best processor this device can
  run and falls back to RNNoise. The screen shows the effective processor and explains a fallback during a call. Off sends
  the raw microphone. **Echo cancellation** ("Stops your speakers from feeding back into the mic") and **Automatic gain
  control** ("Evens out loud and quiet speech") are on unless you turn them off; a switch the system cannot apply is not
  shown. A change during a call applies at once: the microphone is captured again on the same connection, and the
  others notice nothing but the difference.
- **Sounds**: **Call sounds** ("A sound when someone joins or leaves your call, or starts or stops a share or camera"),
  **Ring for calls** ("Silent while your status is do not disturb"), **Seasonal sounds** (see "Sounds" below) and
  **Seasonal effects** (see "Seasonal effects" below). Call
  sounds and Ring for calls moved here from Notifications.
- **Overlay**: **Show who’s speaking over other apps** and its **Corner**, off until you turn it on (see "Who's
  speaking, over your game" below).

## Who's speaking, over your game

![Two people speaking, Ada and Mira, shown as a small panel over another app: each has their avatar with a green ring
and their name](screenshots/voice-overlay.png)

The overlay is a small panel that shows who is speaking in your call while you play a game or use another app. It is
watch-only: it has no buttons and takes no input, so you mute, deafen or leave from Dilla itself.

It shows the people who are speaking the same way the voice list does: their avatar with the green speaking ring, and
their name. It has no level bars. Someone who talks from two devices shows once. Up to 8 people fit; if more are
speaking, the last row reads "+N" with how many more there are. A row fades out about half a second after the person
stops speaking.

It shows only while you are in a call, the setting is on, and no Dilla window is in front. A Dilla window is the main
window, the server manager or a picture-in-picture video. It hides the moment you focus any Dilla window, when you leave
the call, and when you turn the setting off.

It is off until you turn it on, and the setting belongs to this device: turning it on on one computer does not turn it on
on another. To turn it on, open **Settings → Voice & audio** and find **Overlay**. Switch on **Show who’s speaking over other apps**, then
pick a corner under **Corner**: Top left (the default), Top right, Bottom left or Bottom right. The help line under the
switch says: "Shows over games and other apps while you’re in a call and Dilla isn’t in front. Anyone who sees your whole
screen, in a stream or a screen share, sees it too." So if you are about to share your whole screen, turn the overlay
off first.

![Settings → Voice & audio scrolled down: Processing, Sounds with Call sounds, Ring for calls, Seasonal sounds and Seasonal effects on, then Overlay with the switch Show who’s speaking over other apps on ("Saved") and Corner set to Top left](screenshots/voice-settings-overlay.png)

Where it works:

- **Linux**: on KDE Plasma, Hyprland and Sway, in a Wayland session. It does not work on GNOME, because GNOME does not
  let apps draw over other windows, and it does not work in an X11 session. Where it is not available, the switch says
  why: "Not available on this desktop: it doesn’t let apps draw over other windows (GNOME doesn’t). KDE Plasma, Hyprland
  and Sway do." or "Not available in an X11 session. Log in to a Wayland session to use it."
- **Windows**: over windowed and borderless games. It does not show over a game in exclusive fullscreen.
- **macOS**: over other apps, including apps in full screen.

## Camera and screen

**camera** sends your camera to everyone in the call, and pressed again ends it; it and **share screen** are in the
call panel as well as in the stage's call bar, and turn blue while they are on. Your own tile shows what you send:
your camera, mirrored as a mirror shows you (the others see it the right way round). The camera button turns on as
soon as you press it, dimmed until your camera's first picture, which takes about half a second on a USB webcam; your
own tile shows the camera from that first picture while the others are still being connected to it. Pressed again
while it is still starting, it stops the camera.

### Sharing your screen

**Share** on the call bar and **share screen** in the call panel open the same dialog, **Share your screen**. It opens
on the **Windows** tab, with **Screens** beside it; each tab says how many it holds, and each window or screen is a tile
with a live thumbnail and its name. Choose a tile with the pointer or the arrow keys. Until you do, the main button
reads **Choose what to share** and cannot be pressed.

![The share dialog with nothing selected: the Windows tab, No sound, and Choose what to share](screenshots/share-dialog-nothing.png)

Below the tiles, **Sound others hear** is a row of choices, one always picked:

- **A window** shares its own sound: "Valheim’s sound" is picked, with **No sound** beside it. The button reads
  **Share Valheim** and starts the share at once.
- **A screen** shares no sound unless you pick an application: **No sound** is picked, then **All apps** (Linux only for now)
  and each application playing sound now. The button reads **Share** and the screen's name.

Dilla never shares its own call audio, and never your microphone or another audio input.

![A window selected: its sound is on and Share Valheim starts the share](screenshots/share-dialog-window.png)

![A screen selected with All apps chosen as the sound](screenshots/share-dialog-screen.png)

The button at the bottom left shows the quality, "1080p · 30 fps". It opens **Resolution** (720p, 1080p, 1440p or
Source: your screen's or window's own size, a larger one scaled down to fit 4K) and **Frame rate** (15, 30 or 60), with
what the share will send, like "About 4.5 Mb/s up". Dilla remembers your choice for the next share. The stream is never
above the server's share cap (8 Mb/s unless the server's operator changed it; a share also sends a small
lower-quality copy on top). Above 9 Mb/s, which only Source and 1440p at 60 fps can ask for, and only a server whose
cap its operator raised can send, the line turns amber and warns that your link may drop frames. Escape closes the
quality first, then the dialog; **Cancel** closes it without sharing.

![The quality, opened from the button at the bottom left](screenshots/share-dialog-quality.png)

On Linux with Wayland the system picks the window or screen: the dialog says "Your system picks the
window or screen" and has no tiles: set the sound and the quality, then **Continue**, and the system's own dialog opens
next. The system does not tell Dilla which window you pick, so the sound row lists **All apps** and the applications playing now. Cancelling either dialog shares nothing.

Cancelling the screen, window or camera picker (the system's own, or dilla's) shows no notice: nothing is shared, and
the call stays as it was. If a share or a camera does not open for another reason, a notice says why: press **Share**
or **camera** again, or pick something else.

![Where the system picks: sound and quality first, then Continue](screenshots/share-system-picks.png)

While you share, the bar's control turns blue and reads "Sharing Valheim" ("Sharing your screen" where the system
picked). Under the pointer, or with the keyboard's focus, it turns red and reads **Stop sharing**, at the same width so
nothing in the bar moves; one press stops the share, and the control goes back to **Share**. Its tooltip is always
"Stop sharing Valheim".

![The bar under the pointer while sharing: Stop sharing, with its tooltip above](screenshots/share-bar-stop.png)

The small arrow beside it (and **share screen** in the call panel while you share) opens **Your share**: the live
picture of what you send, its name with **Change** (the dialog again, to share something else), the sound others hear,
the quality (changes apply at once, without stopping the share) and **Stop sharing**.

![Your share: the live picture, Change, the sound, the quality and Stop sharing](screenshots/share-your-share.png)

**Quality and who is watching.** Every screen-share tile shows the quality shared, like `1080p60`, in a small badge. When
the person watching gets less than was shared, because their link or their window is smaller, the badge says what they
get now: `1080p60 · now 720p15`. Beside it are an eye and a count of everyone watching, you included, though never the
sharer on their own share. Point at the count, or Tab to it, to see the names. "Watching" means the share is on their
screen and the window is not minimised.

![A share tile with its quality badge, 1080p60](screenshots/share-badge.png)

![A tile whose badge reads 1080p60 · now 720p15](screenshots/share-badge-lower.png)

![The eye and the count of people watching](screenshots/share-watching-count.png)

![Pointing at the count lists the people watching](screenshots/share-watching-list.png)

A share at 60 fps reaches the people watching at 60 fps, and a new video picture redraws only the video, so the rest of
the app stays smooth while a share or a camera plays.

A share is its own tile, "{name} · screen", beside the person's own tile, so with the camera and a share both on, a
person has two tiles ([The stage](#the-stage)). Your own share tile says "Sharing without sound", with **Add sound**,
when it has none. A window share looks for its application's sound for 20 seconds, and sound that a separate
program makes is not found automatically. If a share has no sound, Dilla tells the person sharing and shows a
crossed-out speaker on the screen tile for everyone watching. Each person's stream also gets its own volume and mute.

A Share or camera press right after you join a call or move to another one is no longer lost, a stop always applies at
once, and leaving the call cancels a share press that had not started yet. The preview of your own share is shown at
full resolution; the others always saw the full stream.

If too many people already show a camera or a screen: "Too many people are sharing. Try again when someone stops."
A camera refused this way leaves your own tile too, and its button turns off.

## Calls in direct messages

In a direct message (or a group direct message), right-click the conversation in the list: its menu has **call** when
nobody is in a call there, and **join call** when someone is. Control/⌘+Shift+Enter does the same for the open one.
**call** joins the call and rings the others. The call's box over the conversation says "ringing {names}" while it
rings, "{name} declined." when someone declines, and "No answer." when every ring ended without an answer. The call
goes on until you leave it. There is no ringback tone. During the call the tiles sit above the conversation, which
stays usable below them, in the compact grid of the call box (no focus, strip or full-screen buttons: those are for
the stage of a voice channel). In a direct message's call the call panel and what is said name it "the call with
{name}": "in the call with {name}", "You joined the call with {name}."

![Mira is calling: the ring banner with answer and decline above Ada's #general](screenshots/ring-banner.png)

A ring shows as a banner at the top of the app, "{name} is calling", with **answer** and **decline**, and the ring
sound. With the keyboard, Tab from the start of the main area reaches **answer** and **decline** first. A ring:

- lasts 30 seconds from when it arrives on your device, and ends earlier when you answer or decline on any of your
  devices, or when the call ends;
- reaches only a device where dilla is running. With dilla closed there is no ring; the call is still there to
  join from the direct message;
- shows a desktop notification, "{name} is calling", "Open Dilla to answer.", only while no window of that server is
  in front and only if you turned notifications on. It has **Answer** and **Decline** where your system shows buttons
  on notifications;
- of a muted direct message shows the banner only: no sound and no notification;
- while you are already in a call says "{name} is calling. Answering leaves {where}." and plays nothing.

The same person rings you at most once every 15 seconds (and 20 times an hour); a call they start more often still
opens, it just does not ring you, and the call's box says "{names} not rung: called too recently." instead of
"ringing {names}". In a group direct message, each person is rung on their own.

## The call code

**call code** shows a code of 6 groups of 5 digits. In a voice channel it is in the channel's menu, below; in a direct
message's call it is at the top of the call's box, closed at first. It says: "The code changes whenever someone joins
or leaves. Read it aloud: if every screen shows the same code, everyone is hearing the same set of devices." Escape
closes it. It is the one thing to compare during a call; comparing safety numbers with each person (Settings → Safety
numbers) is still how you know who they are.

### A voice channel's menu

Right-click a voice channel in the list (or press Shift+F10 or the Menu key on it) for its menu. It has **join call**
or, while you are in it, **leave call** and **call code**, then **Edit channel** for people who manage channels and
**Copy link**. The AFK channel's menu has **Edit channel** and **Copy link** only.

### Your voice menu

A person in a call has one menu, wherever you open it: on their tile, on their line under the voice channel, or on their
row in the member list. Open it with right-click, Shift+F10 or the Menu key. In the channel list, the people
under a voice channel have it even while you read a text channel: right-click a person, or press Arrow
Right on the voice channel to reach its people (Arrow Up and Down move between them, Arrow Left goes back) and press
Shift+F10 or the Menu key. Only a person who is away, on their line under the AFK channel, has none. Your own menu offers
**Mute**, **Deafen** (with their keyboard shortcuts), **Profile**, **Move to** with channel counts, and **Leave voice**. Mute and Deafen change to their undo actions while active. Other people’s
menus offer **User volume**, Profile, Message, **Mute for me** (checked while muted), Copy username and **Block**, and
what a moderator may do ([Moderating voice](#moderating-voice)). User volume and Mute for me are there for anyone who is
in a call, also one that you are not in: you can turn somebody down before you join.

## AFK channels

Every server has a channel called "AFK". It is made with the server, and a server's owner or anyone who manages
channels can rename it and move it into a category (it always stays the very last row of the whole channel list, below every category, and folding a category never hides it), but nobody can delete it.

Being in the AFK channel means having no voice connection. Nobody joins a call there: it uses no microphone, no
camera and no media server, and nobody hears anything. The channel instead lists the people who are **away**. Its
row has no join icon when you point at it.

![The AFK channel of Midgard Crew open: "Nobody is away", the idle timeout and Go AFK](screenshots/ring-afk.png)

- **The away list.** Each person who is away is listed under the AFK row with the word "away", with a count beside AFK.
  Opening the AFK channel shows “Nobody is away”, “{name} is away” or “{names} are away”.
- **Go AFK.** Click the AFK row to open it, then press **Go AFK**. You leave your call and are listed as
  away. It then says “You are away” and explains the server’s idle timeout.
- **After the inactive timeout**, a computer that has not transmitted in a voice channel for the server's AFK time is
  disconnected from the call and listed as away, and the app says "Moved to {channel} for inactivity". Only your own
  speech counts: moving the mouse or typing in Dilla does not hold it off, and being muted means you transmit nothing.
  The notice goes away when you join a call, come back, press **Dismiss notice**, or after 10 seconds with the window
  in front. If a moderator moved you, it stays up through the join the move makes. Quiet listening counts as idle, and
  activity on another of your devices does not count. You stay online while you are in a call; only the move to AFK
  follows your voice. The owner or a manager sets the timeout (1, 5, 15, 30 minutes or 1 hour) in server settings →
  overview ([Run your server](getting-started.md#run-your-server)). A new timeout shows on the AFK page at once, for
  everyone in the server.
- **Another device takes over voice.** If you join voice on a second device while this one is in a call, the one that
  lost the call says "Voice moved to your other device." It stays calm and does not rejoin by itself; join again
  to take the call back. In a direct message's call no line says why: the call panel just goes.
- **On another device.** If you choose AFK on one device, your other devices leave their calls and say "You went AFK
  on another device."
- **When your connection drops.** A short drop, such as a Wi-Fi blip, is picked up again by itself. If the connection
  does not come back (the lid closed, the Wi-Fi gone), the call ends on this computer: the call panel goes, and you
  join again yourself.
- **Come back** opens the last text channel where you may send, if one is available. Joining a voice channel,
  sending a message or typing in that server clears your away status. Closing the app on every device
  also removes you from the list, 30 seconds later; a restart or a short network drop keeps you away. **Come back** does not rejoin your old call.

## Moderating voice

Two permissions, given in a role ([What each permission does](getting-started.md#what-each-permission-does)
lists the others), let a moderator act on someone in a voice channel. A channel's own settings change each of them
in a different way
([Moderation permissions in a channel](getting-started.md#moderation-permissions-in-a-channel)). They apply to
community voice channels only, not to calls in direct messages.

- **mute members** (from a role, for the whole server) gives **Server mute** and **Server deafen** in a person's
  menu. A server deafen also mutes. Both also stop the person's screen-share audio; their picture and camera stay. The
  server enforces it: changing the app does not get around it. It lasts until someone undoes it with **Undo server
  mute** or **Undo server deafen**, also from the person's profile card, and it survives leaving and rejoining the
  channel (and the server). A channel's settings cannot give this permission. They can take it away: while the person
  sits in a voice channel you can see that denies it to you, you can neither mute nor unmute them.
- **move members** (in both channels) gives **Move to** a channel in the person's menu, the AFK channel included (they
  are then shown as away), and **Disconnect**, which needs it only in the channel the person is in. A channel's
  settings can deny or allow it in that channel, **Move to** lists the channels where you hold it, and nobody moves
  people in or out of a voice channel they cannot see.
- **The person's side.** A server-muted person's microphone button says "Muted by a moderator" and cannot be toggled.
  They are told "A moderator moved you to {room}." or "A moderator disconnected you."; a moved app lands in the new
  channel by itself.
- **Markers.** The voice list shows a lock badge on a person a moderator muted or deafened ("Muted by a moderator",
  "Deafened by a moderator").
- **Limits.** You can act only on someone whose highest role ranks below yours, and never on the server's owner. The
  Bot can be muted, deafened and disconnected, but not moved. When a server mute of the Bot is undone while it plays,
  it stays silent for the rest of that track and plays again from the next one.
- **The log.** **Load voice actions** in **Moderation log**, in the server settings, lists every action (it needs the
  Bot installed; anyone who may **view audit log** sees it). Every action is also in the instance's audit log.

![The voice channel list with a lock badge on a person a moderator muted](screenshots/voice-moderated-markers.png)

## Soundboard

A server keeps a set of short sounds that anyone in a call there can play for the room. Press the **soundboard**
button, the third one under the call panel's camera and share buttons, to open the picker. It shows in a call in a
server's voice channel, not in a direct-message call, and it is off while you are deafened (you would not hear what you
play).

![The soundboard open over a call: favourites, the server's sounds, the volume and Add sound](screenshots/soundboard.png)

- **Playing and stopping.** Press a sound's tile to play it, or move with the arrow keys and press Enter or Space.
  Everyone in the call hears it, you too. Press the tile again to stop it. A sound plays for its length, and the
  ring round the player's avatar lights for that long on every device the player has in the call. Playing a second
  sound replaces your first. After a play you wait a moment before the next ("Wait a moment before playing another
  sound.").
- **Favourites.** Press the star on a tile, or `f` on it, to favourite a sound. Your favourites sit on top in their own
  section and stay in their place among the server's sounds. Both show the sounds two to a row; a name too long for its
  tile ends in "…". They are yours alone and follow you to your other devices.
- **Your volume.** The slider at the bottom sets how loud the soundboard is for you, and only for you.
- **Preview.** A hovered tile has a preview control that plays the sound to you alone.
- **Adding a sound.** Press **Add sound** and choose an MP3, OGG, WAV or FLAC file, or drop one on the dialog (a file
  of at most 50 MB and 10 minutes). Trim it to 10 seconds or less by dragging the two handles on the waveform (or with
  the arrow keys: 0.1 seconds a press, 1 second with Shift), pick an icon and give it a name of 1 to 24 characters
  that no other sound on the server has (capital letters do not make it a different name). The play button previews your
  selection to you alone. dilla levels the sound to voice loudness when it is added.

  ![The add dialog with a trimmed selection, an icon and a name](screenshots/add-sound.png)

- **Editing a sound.** Right-click its tile and choose **Edit sound**, or select the tile with the arrow keys and press
  F2. Give it a new name, a new icon or both, and press **Save** or Enter. Everyone on the server sees the change, and
  everyone's favourites stay. The clip stays as it is: to change the clip, add the sound again. The dialog shows how
  long the clip is and who added it, and its play button previews it to you alone. The name follows the same rules as
  when you add a sound.

  ![The Edit sound dialog with the clip, the icon and the name](screenshots/edit-sound.png)

  If the change cannot be saved, the dialog stays open and says why. When someone else changed the sound a moment
  before you, their name and icon take the place of what you entered, so you can look before you save over it: enter
  yours again. If the call ends while you edit, the dialog stays open when something in it is not saved yet, and you can
  still save it. The same goes for a file you chose in **Add sound**. **Edit sound** needs server
  v0.7.0 or newer; on an older one it is not in the menu. Someone with an older app keeps seeing the old name.
- **Who may do what.** Two permissions in the server's roles, both on for everyone at first. **Use soundboard** lets a
  person play sounds; it is set per channel, like Speak. **Manage sounds** lets a person add sounds, and edit and
  remove any sound. A sound's uploader can also edit and remove their own. Nobody can while they are under a timeout.
- **Removing a sound.** Right-click a tile, or press Shift+F10 on it, for its menu: Favourite, Preview, Edit
  sound and **Remove sound**, which asks you to confirm ("It is removed for everyone in {server}. This can’t be undone.").
- **The limit.** A server holds 48 sounds. At 48 the picker says so, and **Add sound** is off until someone removes one.
- **Sounds are on their way.** The sounds are end-to-end encrypted: the server stores them but cannot play them, and
  the keys travel between members. When you join a server or open dilla after a while, the picker may say "Sounds are on their way. They arrive when
  another member is online." and fill up when another member's dilla answers.
- **Muted, deafened or timed out.** A moderator's server mute or server deafen stops your sounds: one that is already
  playing stops at once, and you cannot play another until it is lifted. A member under a timeout cannot play, add,
  edit or remove sounds, their own included.

## Sounds

dilla makes a few short sounds of its own: one when you or someone else joins the call you are in, another when you or
someone else leaves it, one when someone in the call, you included, starts or stops a screen share or a camera, and the ring (a short double ping every 2 seconds while a ring lasts). They are on by default.
When you move straight from one voice channel into another (you pick the other channel, or a moderator moves you),
you hear the join only; if that join fails or never starts, you hear the leave instead. A connection that drops for a
moment and resumes makes no sound, and neither does a call that restarts into the same channel after the connection
gave up. If it is not restarted, you hear the leave. They never play for your mute or deafen, nor for your other devices or the
people already in a call when you join it, nor while you are deafened. A muted direct message rings without sound, and
so does every ring while your status is do not disturb. The share and camera sounds are silent while you are deafened or have **Call sounds** off. The Bot joins and leaves without a sound. The sounds play on
the speaker chosen in Settings → Voice & audio; if that speaker is no longer there, they play on the system's default speaker.

To turn them off, open **Settings → Voice & audio**. Under **Sounds**, switch off **Call sounds** (joins, leaves, shares
and cameras), **Ring for calls**, or both.

### Seasonal sounds

Four sounds have a new default set: someone joins, someone leaves, a share starts, a camera turns on. On a few days a
year they play holiday versions instead:

- New Year, 31 December and 1 January;
- Valentine’s Day, 14 February;
- April Fools’, 1 April;
- Easter, Good Friday to Easter Monday;
- Walpurgis Night, 30 April;
- Midsummer, Midsummer Eve (the Friday between 19 and 25 June) and the day after;
- Halloween, 31 October;
- Lucia, 13 December;
- Christmas, 24 to 26 December;
- Dilla’s birthday, 23 September.

When two fall on the same day, the one-day holiday plays: April Fools’ inside Easter, for example. Dilla’s birthday
comes before any other.

The first time you are at Dilla during a holiday, a toast says so, for example "Christmas sounds are on until 26 Dec.",
with **Turn off**. It plays no sound and does not take the focus; Tab reaches **Turn off**. You see it once per
holiday, and not at all while seasonal sounds or "Call sounds" are off.

To switch them off, use **Turn off** in the toast or the **Seasonal sounds** switch in **Settings → Voice & audio**,
under Sounds. It is off for this holiday (or, between holidays, the next one), then comes back on by itself; the row
says when, for example "Off for this holiday. On again from 7 Jan.". Winter counts as a holiday for the switch, so
turning sounds off in December lasts until 6 January. The ring, and the sounds for stopping a share or
a camera, are the same all year.

### Seasonal effects

From 1 December to 6 January Dilla snows a little (see "In December Dilla snows a little" in Getting started). The
**Seasonal effects** switch in **Settings → Voice & audio**, under Sounds, turns that off. It is on unless you turn it
off, and it is kept per device. Turning it off lasts until the season ends (or, between seasons, the next one), then it
comes back on by itself; the row says when, for example "Off for this holiday. On again from 7 Jan.". Its hint, while it
is on, reads "Winter: 1 December – 6 January.". Seasonal sounds have their own switch.

## Audio and video files

![Björn's bridge-shanty.wav (188 KB) in #general, with play bridge-shanty.wav and
save](screenshots/attachments-media-player.png)

Audio and video files of these types play in the conversation: audio as MP3, MP4 or M4A, AAC, Ogg, Opus, WebM, WAV
or FLAC, and video as MP4, WebM or Ogg. Press **play {name}** ("loading" while it downloads): the app's own
player shows and you start it yourself; nothing plays on its own. A video shows no picture until you play it (there
are no preview frames), and there are no captions. Every other type, and a file over 25 MB, is a card with **save**.

"Dilla cannot play this file." means the app does not know how to play what is inside: **save** it and play it with
another program.

## When voice stops or pauses

### A contact's safety number changed

![The voice channel Lounge with Mira and Björn in it: "Mira’s safety number changed. Compare safety numbers in Privacy
before joining." with compare safety numbers, and no join button](screenshots/voice-join-blocked.png)

If someone in the call has a changed safety number that you have not compared yet, the join is refused before anything
is sent: "{name}’s safety number changed. Compare safety numbers in Privacy before joining." **Compare safety
numbers**, next to it, opens the comparison. Compare the number with them (Settings → Safety numbers, [Contacts and
safety numbers](getting-started.md#contacts-and-safety-numbers)); once you have verified them, **Join voice** is
offered again straight away.

If the safety number of someone changes while you are in the call, the call pauses for you: "{name}’s safety number
changed, so this call is paused for you: nothing you say is sent and nothing is played. Compare safety numbers in
Privacy to continue, or wait until {name} leaves." The call panel says "Call paused" and **Compare safety numbers**
opens the comparison. Nothing you say is sent and nothing is played until you verify them or they leave; then the call
continues for you. The call goes on for the others.

If a device in the call cannot be checked yet (its owner's device list could not be read), the call holds for you the
same way: "A device in this call could not be checked yet, so this call is paused for you: nothing you say is sent and
nothing is played. It continues once the check is done." It continues by itself once the check succeeds.

### A device failed the check

If a device in the call is not on its owner's signed device list, you leave at once: "A device in this voice failed
the identity check, so you left. Joining stays paused until it is removed." Before you join, the same says "A device
in this voice failed the identity check. Joining is paused until it is removed." A call in a direct message is also
refused while sending in that direct message is paused. When only the call's own setup held the device (nothing in the
channel itself is paused), **Join voice** shows again and the notice says "… so you left. You can try to join again."
(or, before you join, "A device in this voice failed the identity check. You can try to join again."); a new join
checks every device again.

### Other messages

| The app shows | What it means and what to do |
|---|---|
| "The microphone is blocked. You can listen; allow Dilla to use the microphone in the system settings to talk." | The system has refused the microphone to dilla. Allow it in the system's privacy settings, then leave and join again |
| "No microphone found. You can listen." | Connect a microphone, then leave and join again |
| "The microphone could not be connected. You can listen." | The microphone is there but could not be used; leave and join again, or pick another input device |
| "Voice is open in another Dilla window." | Voice runs in one window at a time: use the window that has it, or close it |
| "This voice is full." | The call has as many people as the instance allows |
| "Could not join voice. Try again." | Join again |
| "That voice channel is gone, or you can no longer see it." | The channel was deleted, or your access to it ended, before you joined. There is nothing to join there; pick another channel. After the notice the channel list is read again, so a deleted channel leaves it |
| "{bot} isn't playing music here." | A music control reached a Bot that is not playing in this call (the notice shows the Bot's name where it says {bot}). Start something first, then try the control again |
| "Voice moved to your other device." | You joined voice on another of your devices, and this one gave it up. It does not rejoin; join again to take it back |

A call can also end without your leaving it. The call panel then goes and you hear the leave sound. If someone removed
you from the server, a banner says "You are no longer in {server}." If the connection did not come back or the call was
closed, no line says why: join again if you can still open the channel.

If your connection drops while only the Bot is in the call with you, you can't get back into that call: the Bot can't
let you back in, so the server ends the call first. That usually takes about a minute. It can take up to about three
minutes when your old connection keeps trying to come back. Meanwhile a join waits about 30 seconds, then says "Could
not join voice. Try again."; try again. Once the call has ended, joining starts a fresh one. Start the music again
afterwards if you want it. If you press **Leave** yourself with only the Bot left, the call ends at once and you can
join again straight away.

### You see people speaking but hear nothing

Check that you are not deafened, the output device in Settings → Voice & audio, and the person's volume in their menu
([Your voice menu](#your-voice-menu)). If that does not help, ask the person to leave and join again.

## Known limits

- No voice on a phone: there is no phone app yet.
- Shortcuts in other apps are unavailable on a Wayland desktop that has no service for them (the GlobalShortcuts
  portal).
- Shortcuts in other apps follow your current keyboard layout on X11, Windows and macOS. A key your layout lacks falls back to the US key position, and if neither works the row says "This key isn’t on your current keyboard layout". If that US key is taken by a shortcut bound by character, the row says "Another shortcut uses this key on your current keyboard layout".
- No ring while dilla is closed.
- No preview frames and no captions for videos; only the listed types play.
- Blocking a person ([Blocking](getting-started.md#blocking)) stops their calls ringing, but in a voice channel you
  share you still hear them until you use **Mute for me**, and unblocking does not undo that mute.
- A moderator's server mute and deafen work in community voice channels only, not in direct-message calls.
- Sounds cannot be renamed, or given a new icon, yet: remove one and add it again.
- The overlay does not run on GNOME or in an X11 session, and on Windows it does not show over exclusive fullscreen games.
