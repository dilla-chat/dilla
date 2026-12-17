# dilla

> **Not audited. Not for production.** dilla is under construction. Nothing here has had an
> independent security review, and the project makes no end-to-end encryption claim until one is
> published. Run it only to develop it.

**dilla is a self-hosted chat, built on MLS, for a group that runs its own server.** Status: alpha.

- [Download the desktop app](docs/user/desktop.md) (alpha for Linux, macOS and Windows), then
  [get started](docs/user/getting-started.md)
- [Self-host a server](docs/deploy/README.md)
- [Contribute](CONTRIBUTING.md), under the [Code of Conduct](CODE_OF_CONDUCT.md)
- [Report a vulnerability](SECURITY.md)

dilla is an open-source, self-hosted alternative to Discord, for a group that wants to leave Discord and
host its own place to talk: servers with text channels and drop-in voice, DMs, roles and permissions,
screen share and bots, with end-to-end encryption as the silent default. An instance is one Go binary,
`dillad`, that serves the HTTP API, the WebSocket gateway, the MLS delivery service, the LiveKit media
server, the TURN relay and the download page for the desktop app, on SQLite or Postgres. Anyone who can run one process on a
machine their group can reach can host it.

![The desktop app: Mira's view of Midgard Crew, with the channels random and general, a conversation in #general
and the members](docs/user/screenshots/gpui-shell-conversation.png)

## What works today

As of the Signal redesign, wave B (unreleased, 2026-10-31), on top of the web3.12 release (2026-10-22).

| Part | State |
|---|---|
| The server, `dillad` | Accounts and devices, servers (communities in the API), text channels, DMs, roles, permissions and channel overwrites, kicks and bans, invites, attachments (blobs), reports, encrypted backup objects; `dillad init`, `serve`, `doctor`, `backup`, `restore` and `admin`; TLS by ACME (TLS-ALPN, DNS or IP) or behind a proxy. Install script (systemd, no Docker), systemd unit and Proxmox helper; no container image: see the [operator guide](docs/deploy/README.md). |
| Message text selection (unreleased, 2026-12-07) | Drag over message text to select it, double-click for a word, triple-click for a line and Shift+click to extend; a drag can run across messages. Control+C (⌘+C, or Edit → Copy on macOS) copies the selection; across messages each one gets an "Author, time" line first, with the day when the messages span days, and a table copies with tabs between cells. Selecting alone copies nothing, and the Linux middle-click paste is not offered. Right-click or Shift+F10 on a message opens its menu with **copy** and **copy text**. Escape closes an open menu or edit first, then clears a selection; in the message log the next Escape reaches the message box, and in the thread pane it closes the thread. The thread pane's messages select, copy and have the same menu, and a selection stays in its pane. A message shows a focus ring only when the keyboard reached it, and a thread's messages are one Tab stop. The box over a reaction that shows who reacted is larger and easier to read. |
| No browser client (unreleased, 2026-11-26) | `dillad` no longer serves the browser client. Every old client address (`/`, `/welcome`, `/c/…`) goes to the Download Dilla page at `/download`, the invite page at `/i/<code>` offers "Open Dilla desktop" and a download link, and signing in through OIDC from a browser is refused ("sign in from Dilla desktop"; the desktop sign-in is unchanged). The `--desktop-downloads` flag is deprecated and does nothing. The API, the gateway, webhooks and `/download` are unchanged. |
| CI by product (unreleased, 2026-12-09) | A pull request runs only the checks for what it changes. A desktop change starts no Go job, and a server change starts no Mac or Windows build. The two required checks are `server-ok` and `desktop-gpui-ok`. The browser client's CI jobs and the `desktop-ci.yml` workflow are gone; `clients/desktop/reference/web-client/` is a frozen reference that nothing builds, kept for the Rust tests. See `CONTRIBUTING.md` and `docs/dev/ci-local.md`. |
| Releases by product (unreleased, 2026-12-09) | The server and the desktop app now have their own tags (`server-v0.2.2`, `desktop-v0.2.0-alpha.37`; `v0.1.0-gpui17` and `desktop-gpui-v0.2.0-alpha.28` are the last in the old form), their own notes (`docs/releases/server/` and `docs/releases/desktop/`, each stating its `Wire:` line) and their own workflows. A server release no longer starts the desktop signing workflow. The update feeds are served from the `gh-pages` branch at the same addresses, with the current desktop feed at `desktop/desktop-alpha.json`. See [RELEASING.md](RELEASING.md). |
| Encrypted calls, at the protocol and media level | Voice, camera and screen share through the in-process LiveKit SFU and TURN relay, with every media frame encrypted end to end (SFrame keys from MLS), driven by the media package `packages/media`. The desktop app uses it for voice channels and calls. |
| Voice overlay (unreleased, 2026-12-15) | A small watch-only panel over games and other apps shows who is speaking in your call, while Dilla isn't in front. Settings → Voice → Overlay turns it on and picks a corner. Works on KDE Plasma, Hyprland and Sway (Wayland), Windows over windowed or borderless games, and macOS; not GNOME or X11. See [Who's speaking, over your game](docs/user/voice.md#whos-speaking-over-your-game). |
| The Signal look (wave A, v0.1.0-signal1) | The app is redrawn on the Signal design (docs/design/signal): a dark, blue-accented theme (`signal`, the default; light and high contrast stay), JetBrains Mono with the server name in DM Serif, and Lucide icons. A top bar holds the wordmark, "Search or jump to…" (Control/⌘+K, also Control+/) with channels, people, settings, actions and messages in one list, the reminders bell (due count, Due and Upcoming tabs) and settings (the call and your ping show in the call panel at the bottom left, not up here). The rail is 56 px with the `@` home tile; the channel list (244 px) shows the server name, "3 online · 5 in voice", categories, voice channels with their people (LIVE, camera, muted, playback only) and AFK last; the user panel shows your custom status, or "in harbour" during a call. The channel header has **Threads** and **Members** with the count; pins, edit channel, mute and notifications are in the channel row's menu (right-click, long press or Shift+F10), a DM's call in the DM row's menu. Messages group per person, with reactions, replies, a thread chip ("3 replies · last 20:33"), highlighted code blocks with Copy, and Glenn's "started music" card; the composer has attach, emoji, GIF and a code block button. The voice stage focuses a screen over a filmstrip with each person's ping, has a Grid view, the now-playing bar and a share picker (source, resolution, frame rate, system audio, an upload estimate, Go live). Settings is one full-screen workspace: You (Profile, Sign-in, Devices, Notifications, Voice, Keyboard, plus Appearance, Privacy and Diagnostics) and the server's sections (Overview, Roles with a permission editor, Invites, Bot with its capabilities, Music and more). Phones got Home, Activity and You tabs at the prototype's sizes (the phone app was removed on 2026-11-26). Deploy notes are in the [release notes](docs/deploy/releases/v0.1.0-signal1.md). Where the older notes below describe the earlier layout (a 72 px rail, header icons for pins and search, a gear in the user panel, search scopes, a **sound from** list, 44 px phone controls), this row is the current one. |
| Signal wave B (v0.1.0-signal2) | Commands have a grouped list and inline chips; private results show Working, Done, Failed or, for a cancelled kick or ban, Not confirmed. Sign-in supports passkey autofill and six-digit code boxes; signup follows six steps with Save as file for the recovery key and, in the phone app (since removed), backup codes behind Show. New or changed passwords need 12 characters; existing shorter passwords still sign in. Voice adds your own menu and an AFK page with Go AFK and Come back. Polls use the Signal dialog and card, count distinct voters and let only an uncertain answer retry. Threads opened the last or most recently active thread directly, in channels and, from signal3, in direct messages and group direct messages; since desktop-v0.2.0-alpha.30 it opens the channel's thread list instead (latest reply first, unread threads bold, Escape back to the list), and a channel's member list and its count show only the people who can see the channel. Upload toasts, attachment cards, code toolbars, the phone app's sheets (since removed), settings and status menus use the Signal styling. See the [release notes](docs/deploy/releases/v0.1.0-signal2.md) for server changes and deploy order. |
| Bot v2 (v0.1.0-bot2, unreleased, 2026-11-09) | A command is one sealed request to the Bot and its answer comes straight back on the socket the app already has: the picker's list is on the device, nothing polls, and the Bot's health is a real command sent through the server every minute. The Bot ships with `dillad` and runs as its own sandboxed child process, with no separate service. It joins only the text channels an admin marks as **Bot channels** and posts only there. Incoming webhooks (`POST /hooks/<id>/<secret>`, JSON `{"text": …}`) post into a Bot channel through the Bot. Greyed commands in the picker say why ("Mark a channel as a Bot channel first", "The Bot is offline since 06:24"). The app talks to the server over the WebSocket for everything after sign-in (wire 6): older apps are told "Update dilla to continue". AutoModeration is removed; warnings, timeouts, kicks, bans and the moderation log stay. See the [release notes](docs/deploy/releases/v0.1.0-bot2.md) for the upgrade order. |
| Client changes (v0.1.0-bot2.4, desktop 0.1.0-beta.5) | The call card and Now playing stay visible inside a voice channel, and the animated signal bars are gone. A private Bot reply goes away a minute after it finishes (not while working or offering Retry; hovering or focusing it pauses the countdown). The Bot card has a ⋯ button with Rename, Refresh status and Disable. Message times are always 24-hour (20:27); dates and other times follow the system region. The desktop app shares a screen or window through a thumbnail picker on macOS, Windows and Linux X11 (Wayland keeps the system picker). A device that loses voice to another of your devices says "Voice moved to your other device." and does not rejoin. The poll form stays open when the Bot's command list refreshes. On the server, `bot music playback ended` carries `detail=` and a track that ends normally is not counted as failed, and repeated failed checks for new messages mark the Bot degraded in `dillad doctor`. No schema or wire change. See the [server notes](docs/deploy/releases/v0.1.0-bot2.4.md) and [desktop notes](docs/deploy/releases/desktop-v0.1.0-beta.5.md). |
| Accounts, servers and calls (web3.12, 2026-10-22) | A new instance starts with the bootstrap invite: the first person signs up and starts a server ("new server"), which comes with a text and a voice channel called general. Whoever manages channels adds more, and every member who may invite makes invite links with an expiry and a number of uses (server settings → invites), so a group gets from an empty instance to talking without the HTTP API. Sign-up is six steps with a required second factor (an authenticator app or a passkey, plus backup codes); another device signs in with the password, the second factor and the recovery key, and Settings → Devices lists, renames and removes devices. Roles and private channels, slow mode, announcement channels, threads, the member list with profiles, the AFK channel, polls and a call code are all there. The details are in [Getting started](docs/user/getting-started.md) and [Voice, calls and media files](docs/user/voice.md). |

![Server settings → Invites for Midgard Crew: Expires after and Uses, Make invite link, and one active link with
Revoke](docs/user/screenshots/server-settings-invites.png)

![Step 3 of 6 of the sign-up: the recovery key, shown once, with Print and Save as file](docs/user/screenshots/gpui-onboarding-recovery-key.png)

![Settings → Devices with two devices of one account: this device, Dilla on Linux, with Sign out, and Ada's laptop with
Remove](docs/user/screenshots/user-settings-devices-named.png)

![Settings → Sign-in: the password, an authenticator app, a passkey and backup codes (8 of 10 left)](docs/user/screenshots/user-settings-sign-in.png)

![A conversation in #general with the message toolbar on Mira's message](docs/user/screenshots/messages-conversation-actions.png)

![The voice channel Lounge with five people listed under it, Ada's tile on the stage, and the call controls](docs/user/screenshots/voice-stage-group.png)

![The member list with Björn's profile card open](docs/user/screenshots/members-profile-card-native.png)

![The call panel in the sidebar: the link bars, "Voice connected" over "Lounge · 3 ms", noise suppression and leave,
camera and share screen, above Ada's user panel with mute and deafen](docs/user/screenshots/voice-dock.png)

### The native desktop client (GPUI)

As of desktop alpha.39 (2026-12-14, `desktop-v0.2.0-alpha.39`). The Rust/GPUI desktop client in `clients/desktop`. It replaces the Electron
app, which is discontinued at `desktop-v0.1.0-beta.5` (installed copies get no further updates). Alpha releases
(`desktop-v0.2.0-alpha.N`; up to alpha.28, `desktop-gpui-v0.2.0-alpha.N`) carry Linux packages (AppImage, tar.gz, deb, rpm and an AUR recipe; the packages
replace an installed beta.5, [how to install it](docs/user/desktop.md#install-the-linux-alpha)), a signed and
notarized Mac app (Apple silicon) and Windows through the [Microsoft Store](https://apps.microsoft.com/detail/9MVL8G660SP7)
(until the Store listing is live, the release notes say when, install the setup file from the release page;
[install on macOS and Windows](docs/user/desktop.md#install-on-macos-and-windows)). From the first signed alpha on
it checks for updates itself (an AppImage, the Mac app and the Windows install update in place; a package says a new
version is available).
It draws the Signal design at pixel parity with the Electron app on Linux (macOS and Windows tolerances are still being
measured). What works today, screen by screen:

| Screen | State |
|---|---|
| Shell | The server rail, the channel list with categories you can fold (a Bot channel and a slow-mode channel say so on their row, and a private channel shows a lock after its name; in a channel's permissions each role or member row opens with a chevron; text and announcement channel names are lowercase slugs, made as you type), the user panel (it shows idle when the server auto-idles you; click your name for your status: online, idle, do not disturb, invisible; do not disturb holds the notifications; mute and deafen beside it), the channel header and the members aside, with a splitter between panes (widths and folded categories are kept per instance). Back and forward through the places you have been (Alt+Left, Alt+Right), the previous and next channel (Alt+Up, Alt+Down), Control/⌘+, for your settings. The boot screen, "dilla could not start" with a Try again action, a device the instance no longer accepts or whose stored key is gone explained, with Forget or Reset after a confirmation, and the offline and "this instance needs a newer app" banners. |
| Messages | Markdown (from alpha.18 also headings, bullet and numbered lists, tables and `[text](address)` links; from alpha.20 a wide table scrolls sideways with Shift+wheel or its scrollbar while the wheel scrolls the log) and code blocks, mentions with a list as you type, edit (Up in an empty composer edits your newest message) and delete of your own messages, pin and unpin (a failed delete or pin says why in a toast), a draft kept per channel, a failed send with its reason and retry or discard, the typing signal, slow-mode and announcement-channel notices, the timed-out notice, Page Up and Page Down in the log. Links open on a click and have Open link and Copy link on right-click (from the keyboard: Tab to the link, Enter, Shift+F10 or the menu key); a code block's Copy copies the code. A member allowed to manage messages removes someone else's message for everyone, with a reason. Load earlier in channels and direct messages. Catching up: a "New messages" divider, **Jump to first unread** (Shift+Page Up), **Mark unread** in the message menu (thread replies too), and replies to your messages count as mentions. Read state follows you to your other devices when sync is on (see the Sync row), and stays per device otherwise. Author names take their role colour, and the app animates as the Electron app did (honouring Appearance → Motion and the system's reduced-motion setting); toasts show. |
| Threads | The reply line, the reply bar, the thread pane with its own composer, the reply count on the root (Escape closes the pane). Slash commands and polls work in threads; a long thread has Load earlier (desktop only). |
| Reactions | The reaction bar, the emoji grid from the composer and from the message toolbar, and who reacted: a tooltip on a reaction names up to three people, you first, then "and N others" (from alpha.18). |
| Attachments | The tray, file cards, the image grid, the lightbox, drag and drop, the GIF picker (GIFs keep their GIF label and round corners) and saving a file. Audio plays inline (MP3, AAC, Vorbis, Opus, FLAC, WAV); so does video (WebM and MP4 with VP8, VP9, AV1, and H.264 except on macOS), with play, pause, seek, volume, full screen and the ⋮ menu (download, playback speed, picture in picture); a video it cannot decode opens in the system player. |
| Direct messages and trust | The Home list of DMs, the DM picker, DM conversations (with an empty state on Home), trust alerts when a contact's identity changes (a banner with a shield and Mark as verified), the safety-number comparison, and Settings → Privacy (one state per row: Verified, Not compared yet, Identity changed). Unread dots on direct messages, cleared when you open one; names sort by your system's language. Group direct messages: choose several people in the picker (up to 25, you included; the members are fixed when it is made). Blocking, per device: a blocked person's calls never ring, their messages do not notify or count, a 1:1 direct message with them leaves the list, and they are not told; Settings → Privacy lists blocked people. The `@` tile counts unread mentions across servers and direct messages and opens the mentions inbox. |
| Members, roles and moderation | The members aside, the profile card and the person menu (message, mention, profile, edit roles, copy username, compare safety numbers, kick, ban) as your permissions allow, the moderation dialogs, and the Roles, Self roles, Members, Bans and Moderation log sections of the server settings. Voice moderation: a member allowed to mute members server-mutes or server-deafens someone until undone, and one allowed to move members moves them to another voice channel (the AFK channel included) or disconnects them; the server enforces it and the Moderation log records it. |
| Server settings | Overview (name and AFK timeout, saved together; a dirty-draft guard on leaving; a section whose permission you lose falls back to one you still have), Channels, GIFs, Invites, Welcome, Join roles and Danger zone, only the sections your permissions allow. Welcome messages (channel and text, with Reload), ban details, and check boxes the size of the Electron app's. |
| User settings | Profile, Devices (rename, remove a device with the recovery key, sign out), Appearance, Keyboard (the shortcut table, with Change and Reset for mute, deafen and push to talk, and the "Shortcuts work in other apps" switch), Privacy, Sign-in (password, authenticator app, passkeys, backup codes, each behind "Confirm it is you"), Notifications, Voice and Diagnostics. The bio field resizes. |
| Voice, rings and AFK | Join and leave voice channels, the people under a channel, the call panel, the stage with a tile per person (a person's camera or screen share is drawn when they send one; a focused tile has Grid and full screen), the person menu on a tile and on a person listed under the channel in the sidebar (right-click, Shift+F10 or the menu key: a person's or a stream's volume, applied to what you hear, Mute for me, profile, message, copy username; your own: mute, deafen, Move to another voice channel, leave), your own camera (Linux, Windows, macOS) and screen or window share from one dialog, **Share your screen**, opened by the call bar's Share and the call panel's share screen alike: Windows and Screens tabs with live thumbnails, "Sound others hear" (a window brings its own sound; a screen shares none unless you pick All apps, Linux only for now, or one application playing now; Linux, Windows 10 2004 or newer, macOS 14.2 or newer), the quality from the button at its bottom left, and a button that names what it shares ("Share Valheim"); on Wayland the same dialog sets the sound and quality, then Continue opens the system's own picker. While you share, the bar reads "Sharing Valheim", turns red to **Stop sharing** under the pointer or the keyboard's focus and stops in one press, and its arrow opens **Your share** (the live picture, Change, the sound, the quality applied at once, Stop sharing); your own share tile says "Sharing without sound" with Add sound when it has none, the call panel with the link bars, "Connecting…" and "Voice connected", the ping, the rates and the loss in its details, noise suppression and camera and share screen, mute and deafen (Ctrl+Shift+M, Ctrl+Shift+D), the voice gate the settings describe (between words the call sends nothing, and keyboard clicks and fan noise stay out because Dilla listens for a voice as well as loudness; a settings change applies to the live call, and a microphone switch never holds up mute or leave), mute, deafen and push to talk keys you can rebind in Settings → Keyboard (push to talk takes any key that does not type text, alone or with modifiers; a chord Dilla already uses is refused with the reason), the "Shortcuts work in other apps" switch (off by default; X11, Windows, macOS and, through the desktop's GlobalShortcuts portal, Wayland on KDE Plasma 5.27+, GNOME 48+ and Hyprland), the PTT tag on the mute button, Return to call in Settings, joining with no speaker or microphone (listening, as the Electron app did), DM calls with the incoming-ring banner (Enter answers, Escape declines), blocked calls and the comparison they offer, and the AFK channel's view, its row in the sidebar listing who is away, and the move notice (it clears when you join a call, come back, close it or after 10 seconds). A voice channel's row menu has join or leave call, the call code, Edit channel and Copy link; the AFK channel's has Edit channel and Copy link. Calls are end-to-end encrypted. The call panel holds now playing and stays on the call's own stage, its status opens the call (the top bar has no call indicator), a new share from someone else takes focus on the stage (yours does not) and your own reads "Your screen", and the film strip scrolls. A shared window brings its application's sound (looked for during 20 seconds). The soundboard: a third button on the call panel in a server's call opens the server's short sounds (up to 48, each at most 10 seconds), end-to-end encrypted like messages; anyone with Use soundboard plays one for the room (everyone hears it, the player's ring lights, a server mute stops it), favourites sit on top, your own volume slider is yours alone, and a holder of Manage sounds adds a sound (MP3, OGG, WAV or FLAC, trimmed and levelled in a dialog) or removes one from the tile's menu (its uploader may too). | 
| Voice settings | Input and output devices and volumes, the microphone test (it plays you back through the same voice gate a call uses) with its sensitivity meter, the input mode and the push-to-talk key (rebound in Settings → Keyboard, with Change and Reset), noise suppression, echo cancellation, automatic gain, and the join, leave and ring sounds. |
| Bot | The `/` command picker with named fields (a blinking cursor in the field you type in) and greyed commands, private results, poll cards, reminders; in the server settings, the Bot section (its card with Restart and a menu to rename, refresh or disable the Bot, capabilities, health, Bot channels, webhooks, each change behind "Confirm it is you") and the Music section (which roles may DJ), with the Now playing row in the call panel. Every built-in command runs, in channels and threads (an uncertain one reopens its draft); the poll form, scheduled announcements and role panels (`/rolepanel create`) open from the message box; the Bot's "started music" message has a now-playing card and the voice stage a now-playing bar. A channel row's menu sets its notify mode and has Edit channel. |
| Notifications | The settings rows: the mode for the selected server and its @everyone switch, desktop notifications on this device, and, under Sounds, a switch for the join and leave ticks of a call and one for the ring (silent in do not disturb). Messages, mentions and rings raise operating-system notifications (a ring with Answer and Decline); a click opens the conversation. Rings and messages notify from the tray with every window closed, and after a start at login. On Linux an ended ring's notification is withdrawn and a newer message in a conversation replaces the earlier one. |
| Sync | Settings → Sync (off until you turn it on with your recovery key; a one-time line on each device suggests it): read markers for channels and threads, the block list, safety-number verifications, notification and mute settings (each server's and channel's mode, mutes, the @everyone switch, the sounds), density and motion, and the push to talk, mute and deafen keys follow you to your other devices, usually within a minute. The server keeps them in a form it cannot read. Audio and video devices, the window layout, "Shortcuts work in other apps", start at login and the theme stay on each device. The row shows "Synced {when}" with **Sync now**, or "Sync didn’t finish. It’ll try again." See [Getting started](docs/user/getting-started.md#sync). |
| History backup | From desktop alpha.14. Your devices keep your message history in an encrypted backup on your instance, so a new device that signs in with your recovery key gets it back. Each device with Sync on backs up its own messages in the background, about once a day or sooner when there is a lot; a device with Sync off does not. On a new device "Restoring your history" shows a count after sign-in (newest messages first) and you can keep using the app. Restored messages never count as unread. A piece that cannot be restored is reported once ("Some of your history couldn’t be restored."). A deleted message stays deleted. With Sync on, Settings → Sync has a **History backup** row, with "{used} of {quota} used" once your device knows the limit (2 GiB per person by default, set by the instance). See [Getting started](docs/user/getting-started.md#history-backup-and-a-new-device). |
| History for new members | From desktop alpha.15 (server v0.1.0-gpui15, wire 7: every desktop and the Bot must update). Someone who gains a channel gets its recent past, sent by a member's device and shown with "Shared by {name}"; while it arrives the channel says "Getting earlier messages…", and a stretch that was not shared reads "Some earlier messages weren’t shared". Each text channel has **History for new members** in its editor: Off, Last 7 days, Last 30 days or All (30 days for a new channel and for every channel that existed at the upgrade). A new **Share history** permission, held by the owner and administrators, says whose devices share; they must be online. A direct message shares only when everyone in it turns on the switch under the DM list in the Home sidebar. See [Getting started](docs/user/getting-started.md#history-for-new-members). |
| Profile pictures and server icons | From desktop alpha.41 (server v0.4.0, wire 9: every desktop and the Bot must update). Settings → Profile has a **Profile picture** field: **Change** (or drop an image onto the avatar), then crop it by dragging or with the arrow keys, zoom with + and − or the slider, and **Save**; **Remove** appears once a picture is set. The row says "Preparing…", "Uploading…" and "Sharing…" while it saves. PNG, JPEG, WebP or GIF up to 10 MB; an animated picture may be up to 1024 × 1024, 300 frames and 15 seconds, plays when you hover over it (always in the profile card and the settings preview) and shows its first frame under Reduce Motion. Server settings → Overview has a **Server icon** row for people with Manage server; the icon shows on the server rail and in the server header. Pictures are seen by people who share a server with you and by people in a DM where you have sent a message; strangers never see them, and Bots never show one. They are encrypted, and the server stores them without being able to see them. A new device shows your own picture from your backup when Sync is on. See [Getting started](docs/user/getting-started.md#profile). |
| Channel access | From alpha.18, who can access a channel is a row of chips (a role with its member count, a person, "Owner and admins · always"), in the new-channel dialog and in a channel's edit view, where changes wait for Save; an Except row hides a channel from a role or person, and the allow, default and deny grid sits under Advanced permissions. |
| Releases channel | From server v0.1.0-gpui16 and desktop alpha.18. Server settings → Channels turns on a channel where the Bot posts the newest dilla server and desktop release notes, once each, and where nobody else can post. Needs the Bot (upgraded with `dillad`) and `[releases] feed_url` left on; see the [deploy README](docs/deploy/README.md#the-releases-channel). |
| Search | The palette (Control/⌘+K or Ctrl+/) with Channels, People, Settings, Messages and Actions. Messages are found in this device's own history (including what it restored from your backup); the query never leaves the device. A result older than what is shown jumps to it. |
| Diagnostics | Settings → Diagnostics: the connection, the slowest requests and the last 20 error codes, with Copy codes (codes only, nothing of your content). A log file for bug reports ([where it is](docs/user/desktop.md#logs); no content, keys or tokens). |
| Onboarding | Sign-up with an invite (the account, the recovery key shown once), the second factor set-up, the done step, sign-in on a new device with the recovery key, a passkey or the instance's identity provider (in the system app), create server, create channel (private from birth with the roles that may see it, or an announcement channel with the roles that may post), join by invite and the invite link. |
| Second factor | Required for every account: the forced-factor screen, set-up of an authenticator app or a passkey, backup codes, and the step-up dialog. |
| Several instances | One window and one client per instance, and the "Dilla - your instances" window to connect by address, join by invite, open or remove an instance (up to 32). |
| Tray and background | The tray icon with your open instances, "Start Dilla at login" and "Quit Dilla"; closing the last window keeps Dilla running in the tray; the count of your @mentions and unread direct messages in the tray's tooltip, the macOS dock and the Linux launcher; start at login opens no window. On macOS, the Dilla, Edit, View and Window menus. |

![The desktop app: Midgard Crew, #general](docs/user/screenshots/gpui-shell-conversation.png)

## What is not there yet

As of 2026-11-09, for the Bot:

- Automoderation. Bot v2 removed it, and its stored settings were deleted on upgrade. Manual moderation (warn,
  timeout, kick, ban, the moderation log) is unchanged.
- Outgoing integrations: a command that calls an admin's URL (for example `/weather`). Incoming webhooks exist.
- Marking Bot channels for you. After the upgrade no channel is a Bot channel until an admin marks it, and the
  features that post (welcome messages, announcements, role panels, polls, the music card) wait for one.
- Music from anywhere but YouTube.
- Compatibility with older apps. Wire 6 refuses them all.

As of 2026-12-14, for the soundboard:

- Renaming a sound or giving it a new icon: remove it and add it again.

As of 2026-10-22, in the client:

- Server-checked permissions: who may send is checked only by members' apps in this version, and so are pins and
  @everyone. The role view is not verified by the group: a bad host could hide pins and @everyone or show members
  different role views, though it cannot read or change messages. One permission, manage nicknames, has no effect yet
  (no route changes another member's nickname).
- Enhanced noise suppression comparable to Krisp. DeepFilterNet3 was evaluated as a local experiment and not qualified.
- Native iPhone and Android apps (planned, no date yet) and push notifications on phones. The recovery key adds another device
  or phone with the account password; it does not restore messages sent before that device joined.
- A dedicated operator command that resets an account's recovery data, which the recovery-data warning asks for.
  (`dillad admin user reset-factors` resets a person's second factor, not their recovery data; `dillad admin device
  revoke --all` signs every device of a person out, for a person who lost them all, and does not touch the recovery data.)
- The bio, the status message and device names are stored readable by the server, not end-to-end encrypted.
- Showing an invite link again after it was made: by design, an invite link is visible once, when it is made, because the
  server keeps only a fingerprint. Revoke the link and make a new one.
- Voice on a phone: there is no phone app yet.
- On Windows, a shared screen or window may send the call's own sound back (an echo) on some setups; share a window that is not playing the call.
- Ringing while dilla is closed, and answering from the notification itself.
- Link previews and custom emoji; files over 25 MB.
- Notifications stop when the app is closed.
- Comparing safety numbers with someone you share no conversation with ("Open a conversation with
  this person to compare numbers."), and scanning the QR code (it is shown for reading only). Privacy shows no date for a verification, and a verification made on one device
  carries over to your others only when sync is on. Privacy's note that a changed
  contact left a conversation is lost after a restart (the contact still shows as changed).
- Sync of anything beyond the Sync row (audio devices, the window layout and the theme stay per device), and server-readable channels.
- Changing your own identity key keeps the other devices working only if they sign in again: a device left on the
  old key shows the "different identity" warning and must be enrolled again.
- More than one running copy of the app per device: a second copy waits and shows nothing of the conversation until you move
  the app to it.

For the native desktop preview:

- The first install is by hand from the alpha release (Linux AppImage, tar.gz, deb, rpm or AUR recipe; macOS
  DMG; Windows: the [Microsoft Store](https://apps.microsoft.com/detail/9MVL8G660SP7), and until that listing is live,
  the setup file from the release page, not code-signed). Clicking a `dilla://invite` link opens it in the
  app: the deb, rpm and Arch packages register the `dilla:` scheme, as do the macOS and Windows packages (an AppImage
  only through an integration tool such as AppImageLauncher; the tar.gz does not).
- Shortcuts in other apps on a Wayland desktop without the GlobalShortcuts portal: the switch is unavailable there and says why.
- Sound with a whole-screen share, except from an application you choose before it starts. Sound from outside a shared window's process tree is not found automatically.
- Shortcuts in other apps follow your current keyboard layout on X11, Windows and macOS. A key your layout lacks falls back to the US key position, and if neither works the row says "This key isn’t on your current keyboard layout". If that US key is taken by a shortcut bound by character, the row says "Another shortcut uses this key on your current keyboard layout".

The native [desktop client](docs/user/desktop.md) has Linux alpha releases and is built from
source on macOS and Windows; the Electron app is discontinued at `desktop-v0.1.0-beta.5`. Native iPhone and Android apps are planned, with no date yet. There is no
published security review or published capacity report yet.

## Run it

The [operator guide](docs/deploy/README.md) covers the install script (`deploy/install.sh`, a native systemd install and the one supported way to run dillad, attached to every release), the systemd units and the Proxmox
helper, the TLS modes, the TURN relay and LiveKit settings, backup and restore, and operating the required
second factor (resetting a person's factors, passkey settings behind a proxy).

## Use it

[Getting started](docs/user/getting-started.md) is for the first person on a new instance (starting a server,
inviting people, adding channels) and for a person with an invite: the sign-up, what the
app keeps, the app and its keyboard, slow mode, announcement channels and threads, saying more (edits, reactions, replies,
pins, mentions, images and files), comparing safety numbers, search, settings, typing and a second copy of the app, and the
known limits. [Voice, calls and media files](docs/user/voice.md) covers voice channels, the stage, DM calls and ringing,
camera and screen share, push to talk, the call code, AFK channels, sounds, and audio and video files.
[Bot commands](docs/user/bot-commands.md) explains the command picker, named fields, private results, Bot channels, greyed commands, webhooks, polls, and reminders. [Music](docs/user/music.md) covers setup and playback. Server settings (Signal): **roles** edits a role in place beside the role list, and who may DJ is its **Control music (DJ)** permission, checked per voice channel (roles the bot had approved as DJs keep it after the upgrade); **invites** can make links that never expire or have no use limit, for people who may manage the server; **bot** has a switch for each part of the bot, including Polls and Reminders (off stops only making new ones), and the bot's card with its version and **Restart**; **music** sets the default volume and how long the bot stays in voice with nothing playing.

## Repository layout

| Path | What |
|---|---|
| `protocol/` | Normative protocol documents and conformance test vectors (Apache-2.0) |
| `packages/protocol-vectors` | TypeScript reference implementation that generates the vectors (Apache-2.0) |
| `clients/desktop` | The native Rust/GPUI desktop client (alpha releases for Linux, macOS and Windows) |
| `docs/superpowers/specs` | Product and system design specifications |
| `docs/superpowers/plans` | Implementation plans |
| `docs/design` | Design brief, and the Signal design reference in `docs/design/signal` (the current design) |
| `docs/deploy` | The operator guide |
| `docs/user` | The user guide and its screenshots |

## Licence

Server and clients: AGPL-3.0-or-later (`LICENSE`). Protocol documents, test vectors and SDK
libraries: Apache-2.0 (`LICENSE-APACHE`). Contributions are accepted under the Developer
Certificate of Origin (`DCO`): sign off every commit with `git commit -s`.
