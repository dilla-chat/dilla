# dilla desktop: voice room handoff

For: Claude Design. From: Jonas (dilla's author). State described: `main` after PR #310 (merge `f65b66a7c`, 2026-12-24), corrected on 2026-12-25 against branch `fix/winter-followups` at `34694ba56`. The latest release, desktop alpha.48, has the same surfaces.
This document and the images in `shots/` are everything you get. It is self-contained; where it names a source file it is only citing evidence, you never need to open it. Where the code did not settle something, it says "not established".

**There is no verbatim ask from Jonas for this one.** The settings handoff opened with his own sentence; this one opens with three problems, each with its evidence. Treat the three problems as the brief.

---

## 1. Purpose and the problems

dilla is a self-hosted, end-to-end encrypted, Discord-like chat app. The desktop app (Rust, GPUI; Linux, macOS, Windows) is the only client. Its look is called **Signal**: terminal/mono feel (JetBrains Mono everywhere, a serif italic only for server names), dark first, keyboard first, dense but calm, encryption kept silent.

"The voice room" here is everything a person sees while a server's voice channel is open or while they are in its call: the **stage** in the main column, the voice channel's row and its people in the sidebar, the **voice panel** above the user panel, and the **soundboard** that opens from it.

### 1.1 The three problems

**P1. The members panel, and the button that toggles it, disappear in a voice channel.**

* Evidence, a user's report: GitHub issue #302, "Members panel unavailable in voice channels" (open). In the reporter's words: "The server's Members panel is available in text channels, but disappears when switching to a voice channel. The button to toggle the panel is also missing." Expected: "The Members panel should be accessible from both text and voice channels, so users can see who is online without switching channels."
* Evidence, the code: a text channel's main column is a header (with **Threads** and **Members**), the message log and the composer, and the shell draws an aside beside it. For a voice channel the stage takes the whole main column in their place, the shell asks for no aside ("a voice channel's stage (and the AFK page) has no aside beside it"), and the stage's own title bar has no controls (`screens/shell.rs`, `screens/voice/mod.rs`).
* What a person in a call cannot do: see who else is in the server (online, offline, by role), or open the card of anyone who is not on the stage, without leaving the stage. For the people who *are* on the stage a card is reachable today: a tile's person menu has **Profile**, which opens the same member card under the tile. A right-click opens that menu; so does Shift+F10 or the Menu key while the focus is on the stage or on a control in it, for the selected tile (2.6 says what is wrong with that route). The people listed under the channel in the sidebar have the menu too, without Profile.
* Compare `shots/text-channel-members-aside.png` with `shots/voice-channel-no-aside.png`: same server, same call.

**P2. A voice channel has no text of its own beside the stage.**

* Evidence: Discord shows a chat with each voice channel (general knowledge, not from dilla). In dilla, opening a voice channel draws the stage in place of the log, with no composer (`screens/shell.rs`). The stage's person menu leaves out **Mention** for that reason: "only with an open composer, which the stage has none of" (`screens/voice/menu.rs`).
* What it costs: the people in a call have nowhere to drop a link. They open a text channel, which replaces the stage (the call goes on, the voice panel stays), post there, and come back.
* **This is a question for you, not a decision:** should the aside that brings back the members also carry the channel's text, and if so, how? Section 4.2 and questions Q3 to Q5 hold the options.
* One fact you need for it. A voice channel has no message history today, and the two candidate audiences already differ: a text channel's messages are for every member who can see the channel and are there when they come back; a call is shared only among the devices that are in it right now (`protocol/01-groups.md`). So "the text of a voice channel" must pick an audience, and the pick is visible: who can read it, and whether it is still there for someone who joins later.

**P3. A soundboard sound cannot be renamed or given a new icon after it is added.**

* Evidence: the README's "What is not there yet" lists it: "Renaming a sound or giving it a new icon: remove it and add it again."
* Evidence, the code: a sound's name and icon are set in one place, the **Add sound** dialog. A sound's tile menu has **Favourite** / **Unfavourite**, **Preview** and **Remove sound**, nothing else (`screens/soundboard/picker.rs`, `screens/soundboard/add.rs`). There is no manage view anywhere else: Server Settings has no section for sounds.
* What the workaround costs: the clip has to be found, trimmed and levelled again, and stars are kept per sound (`screens/soundboard/mod.rs`), so the sound added again starts without anyone's star (inferred from how stars are keyed, not tested).
* What stands in the way: there is no edit operation for a sound, in the app or on the host. A sound can only be added and removed; its name and icon are sealed in one record together with the clip's key, signed by the device that added it (`protocol/04-envelope-and-franking.md`, `internal/api/assets.go`). So whichever option you choose for P3 needs new work below the UI.

### 1.2 Constraints that must survive

| # | Constraint | Detail |
|---|---|---|
| C1 | **Keyboard first** | Every control reachable by Tab / Shift+Tab and arrow keys. Lists are one tab stop with roving focus (Up/Down, Home/End; Enter opens). Anything on a right-click menu also opens with Shift+F10 and the Menu key. Today the members aside has no shortcut of its own; its only control is the header button. A redesign must not make a mouse-only path. |
| C2 | **Focus rings** | A 2 px `--accent` ring hugging the box (no offset) on every focusable element. Never removed; a selected state is never colour alone (the selected stage tile is a 2 px `--accent` edge; a pressed toggle reports "pressed"). |
| C3 | **Screen-reader names** | Every control has a name, quoted in part 2. Regions are named: "servers", "channels", "voice controls", "call controls", "your account"; the stage is a region named by the channel. Status that changes is a polite live region; errors are alerts. |
| C4 | **Signal tokens** | Colours, type, spacing, radii and motion only from Appendix A. No new colour without a written argument. |
| C5 | **Encryption stays invisible** | No padlocks, no "encrypted" badges. In the voice room cryptography shows only where a person has to act: the trust words on a tile ("connecting", "not heard yet", "unverified stream") and the pause and block notices about a changed safety number. Keep those, add none. (Two things outside this brief also show it: the connection statistics name the encryption in one row, and the box of a direct-message call has a "call code", digits to compare aloud. The voice room has no call code; do not add one.) |
| C6 | **WCAG 2.2 AA** | 4.5:1 text, 3:1 for interactive boundaries (`--edge`), 24 px minimum targets. One existing gap: a soundboard tile's star and preview controls are 18 px (the same two actions are also in the tile's menu and on the `f` key). `--fg-4` is decorative only. |
| C7 | **Reduced motion** | With reduced motion every entrance, stagger, pulse and sweep is off: tiles and the panel appear at once, the speaking bars stand still at full height, the soundboard's progress line is not drawn. Design each motion with its still state. |
| C8 | **The stage owns the main column** | In a voice channel the main column is the stage and nothing else: title bar, notice, now-playing bar, tiles, call bar. The shell keeps the main column at 384 px or more by narrowing the panes (2.1); the smallest window is 900 x 600. Whatever sits beside the stage must leave it usable at that size. |
| C9 | **A share can go large** | Focus (one tile large, the rest in a strip) and full screen (the window goes full screen and draws the tile alone, over everything; Esc returns). Someone else's new share takes the focus by itself once; your own never does. Whatever sits beside the stage must say what it does in both. |
| C10 | **The call follows you** | The voice panel is in the sidebar on every screen while in a call, the call's own stage included. Leaving the stage for a text channel never leaves the call. Mute and deafen are always in the user panel. |
| C11 | **One popover at a time from the panel** | The soundboard, the connection statistics and "Your share" take turns: opening one closes the others. |
| C12 | **Who is watching stays inside the call** | A share's tile shows an eye and a count, and the names on hover or focus, to the people in the call; the sharer never counts on their own share. The sets travel only among the call's devices, never to the media server, and are never logged (`screens/voice/watching.rs`). Nothing outside the call, and no list of server members, may show who is watching. |
| C13 | **The overlay stays watch-only** | A small panel over other apps that lists who is speaking, only while no dilla window is in front. No buttons, no input, not in the accessibility tree. Anyone who sees the person's whole screen sees it. Nothing new goes into it. |
| C14 | **A list shows only who may see the channel** | The members aside of a text channel lists the people who can see that channel, and the header's count is the same number. While roles are loading it says "Loading members…", never the whole roster. The same rule must hold beside a private voice channel. |
| C15 | **Permission-limited actions** | A card or menu offers only what the person may do (Edit roles, Warn, Timeout, Kick, Ban, Server mute, Move to). The soundboard: **Use soundboard** (per channel) to play, **Manage sounds** to add or remove any sound; the uploader may remove their own. A moderator's lock replaces a control's word ("Muted by a moderator") and the press does nothing. |
| C16 | **Soundboard limits** | 48 sounds per server, 10 seconds each, a name of 1 to 24 characters that no other sound on the server has (ignoring case), one of 24 icons. Sounds can arrive late: "Sounds are on their way. They arrive when another member is online." |

### 1.3 What is out of scope

Settings (Voice & audio, Roles, everything in the settings frame), onboarding and sign-in, phones (the app has no phone layout), and the call's media behaviour: codecs, the voice gate, noise suppression, share quality, the share dialog, the numbers in the connection statistics. Also out: calls in direct messages (they use a compact box over the conversation, not the stage), the AFK channel's page, the music Bot's commands, the seasonal effects, a light theme. The rail and the top bar are context only.

---

## 2. The current state

Sizes are logical px. Colours are tokens from Appendix A. Quoted strings are what the screen shows or what a screen reader hears. Icons are Lucide 1.57 outlines (24 px grid, 2 px stroke, round caps).

### 2.1 The shell's columns

The window is a 44 px top bar over four columns (`screens/shell.rs`, `components/shell/panes.rs`):

| Column | Width | Fill | Holds | Keyboard and name |
|---|---|---|---|---|
| **Rail** | 56 px, fixed | `bg-2` | 38 px tiles: direct messages, `@` (mentions), a rule, one per server (the open one a rounded square in `accent`, ringed), a dashed `+` | One tab stop, Up/Down, Home/End, Enter. Region "servers" |
| **Sidebar** | 244 px; drag between 192 and 384 | `bg-2`, hairline at its right | The server's name (serif italic, 19 px) over "{n} online · {n} in voice" (10.5 px); the channel list (28 px rows); pinned at the foot: the **voice panel** (95 px, only in a call) over the **user panel** (64 px) | The list is one tab stop with roving focus. Region "channels" |
| **Main** | The rest | `bg` | A text channel: 44 px header, the log, the composer. A voice channel: the **stage**, alone | Main region, unnamed |
| **Aside** | Members 232 px, a thread 340 px; drag between 224 and 448; plus a 1 px hairline at its left | `bg-2` | The members list, or the thread pane. One at a time: an open thread hides the members | Complementary region, unnamed |

* **Splitters.** The sidebar's edge and the aside's edge are focusable separators, "resize the channel list" and "resize the side panel": a 24 px hit area on a 1 px line that turns `accent` on hover, focus or drag. Left/Right move 16 px (64 with Shift), Home/End go to the limits, Enter or a double-click resets. Widths are remembered. The aside's splitter exists only in a window of 1024 px or more.
* **Clamps.** The sidebar is placed first and the aside takes what is left; both are narrowed, down to their minimums, so the main column keeps 384 px. In a window under 1024 px only the aside is narrowed, so at the smallest sizes the main column goes under 384 px. The aside is always a column beside the main column, at every width: it never floats over it, and nothing closes it when the window narrows.
* **What that gives** (derived from the clamp rules, not measured): in a 1280 px window the main column is 980 px without an aside and 747 px with the members aside; at 1024 px, 491 px with it; at the 900 px minimum the aside narrows to 224 px and the main column is 375 px.
* **Open state.** The members aside starts open in every window and is not remembered across restarts (it is kept per window, in memory).

### 2.2 The header of a text channel, and the Members button

![A text channel with the members aside open, during a call](shots/text-channel-members-aside.png)

A 44 px bar on `bg` with a hairline under it, padded 20 px left and 10 px right (`screens/header.rs`): a 14 px `#` in `fg-3`, the channel's name (13.5 px / 700, `fg`; it is the page's level 1 heading), and at the right two buttons 2 px apart.

| Button | Shows | Name | Behaviour |
|---|---|---|---|
| **Threads** | messages glyph + "Threads" | "Threads" | Lists the channel's threads in the aside, or closes what is shown |
| **Members** | people glyph + the count, no word | "Members, {n}" | Opens or closes the members aside. With a thread open it closes the thread and shows the members. Tooltip "Members" above the button after 400 ms |

Both are 28 px high, padded 0 8 px, radius 6, a 14 px glyph 6 px before an 11 px label; `fg-2` with no fill, `fg` on hover; while its aside is open the button is `accent` on `accent-soft` and reports pressed. Each is a tab stop. `shots/text-channel-aside-closed.png` shows the aside closed.

### 2.3 The members aside, as it is in a text channel

Source: `components/members/mod.rs`, `screens/members/mod.rs`. It lists the people who can see the open channel (C14).

* **Head.** A 44 px bar with a hairline under it: "Members" (12 px / 700, `fg`) and a 32 px close button (15 px `x` in `fg-2`, radius 6, `hover` fill), named "close members". It does the same as the header's button.
* **Sections**, 8 px inside the pane, in this order, empty ones not drawn: one per *hoisted* role (a role set to list its members apart), highest first; "online" (everyone else who is not offline); "bots"; "offline". Names sort alphabetically inside a section.
* **Section heading.** "{TITLE} — {n}" in capitals, 10 px / 600, tracking 0.12em, `fg-3`; 10 px above, 4 px below. A role's heading takes the role's colour (when it keeps 4.5:1 on `surface` and `surface-2`) and a 3 x 10 px bar in it. The section is a group named "{title} — {n}".
* **Row.** 44 px, padded 0 8 px, 10 px gap, radius 6. A 28 px avatar with a presence dot (a Bot's is a rounded square in `brand`). Line 1: the name, 12.5 px, in its top coloured role or `fg`; a crown (11 px, `warn`) for the owner; a "BOT" tag (9 px / 700, `accent-2` on `accent-chip`, radius 3). Line 2, 10.5 px `fg-3`: the person's custom status, else the presence word ("online", "idle", "do not disturb", "offline"); your own row shows the presence word only. Offline rows are dimmed (0.8) with the avatar desaturated. **A row does not say whether the person is in a voice channel.**
* **States.** Hover and "its card is open": `hover` fill. Loading: "Loading members…" (12 px, `fg-3`). Empty: "No one else is in this server yet." There is no error state: a list that cannot be loaded stays on "Loading members…" while the app tries again, and nothing says that it failed.
* **Keyboard.** The whole list is one tab stop: Up/Down, Home/End. Enter opens the row's card beside the row. Shift+F10 or the Menu key opens the person menu under the row. Esc closes an open card or menu.
* **Pointer.** A click opens the card by the pointer and a second click on the same row closes it; a right-click opens the person menu.
* **Names.** A row is a button, "{name}, {status}", expanded while its card is open.

### 2.4 The member card and the person menu

![The member card, opened from a row of the aside](shots/member-card.png)

**The card** (`components/members/mod.rs`): 300 px wide, `surface-2`, a 1 px `control-edge-field` edge, radius 12, the `profile` shadow; it enters over 260 ms. Top to bottom: a 56 px band in the person's avatar hue; a 56 px avatar over the band's edge with a 4 px `surface-2` ring; the name (15 px / 700, wraps) with the owner's crown; "@username · status" (11 px, `fg-2`); the bio (12 px, `fg-strong`, at most 128 px high, then it scrolls); role chips (10.5 px `fg-chip`, a 6 px dot in the role's colour, radius 4); then one row of actions: **Message** (34 px, `accent-ink` on `accent`, takes the free width) and 34 px square glyph buttons with a `control-edge-field` edge: "Compare safety numbers", "edit roles", "Block" or "Unblock", and "Undo server mute" / "Undo server deafen" when they apply. Moderation is not on the card.

* **Placement.** 14 px right of the pointer (left of it when there is no room), 24 px above it, 8 px from the window's edges, never taller than the window less 16 px. Opened with Enter it sits beside the row.
* **Keyboard.** Focus moves into the card, to its first button; Tab stays inside; Esc closes it and focus goes back to the row. A 28 px close `x`, named "close", shows only while it has keyboard focus. The card is not modal: push to talk and the window's shortcuts go on working under it. A press outside closes it.
* The same card opens from a message's author or a mention, over the whole window, with the aside closed too.

**The person menu** from a row (`shots/member-row-menu.png`): 236 px wide, named "actions for {name}". A head (avatar, name, @username), then Profile, Message, Mention (only where a composer is open, never for yourself), Copy username, Edit roles (with the permission), Block; then, after a rule and in `danger`, what the viewer may use of "Warn member", "Text timeout", "Kick {name}", "Ban {name}".

### 2.5 A voice channel in the sidebar

Source: `screens/channel_list.rs`, `screens/voice/mod.rs`.

* **The row** is a 28 px list row: a 14 px speaker glyph, the name, the number of people at the right. One click opens the channel (its stage, not joined yet); a double-click joins; on hover a 28 px phone button, "join voice", joins. While this device is in its call the name is `fg`, the glyph is `ok` (`accent`, as on any open row, while its stage is open), and a reader hears "{name}, connected".
* **The people** are listed under the row, 26 px each, indented 30 px: an 18 px avatar (an `ok` ring while speaking), the name (12 px, `fg-strong`), a Bot's "playback only" tag; at the right a camera glyph, a "LIVE" tag while sharing, and the mute and deafen glyphs (12 px, `danger`; a lock before them when a moderator set them).
* **Keyboard.** Right on the voice row enters its people, Up/Down move, Left goes back; Shift+F10 or the Menu key opens a person's menu (the stage's menu of 2.6, without Profile). Each person is a button named with their state: "Ada, muted, deafened".

### 2.6 The stage

![The same server with its voice channel open: no aside, no Members button](shots/voice-channel-no-aside.png)

Opening a voice channel puts the stage in the main column (`screens/voice/mod.rs`). It is a region named by the channel, on `bg`, top to bottom:

1. **Title bar**, 44 px with a hairline under it, padded 20 / 10 px: a 14 px speaker glyph (`fg-3`), the channel's name (13.5 px / 700, `fg`) and a topic (12 px, `fg-2`): "{n} in voice" once joined, "voice channel" before. **It has no buttons.** This is where a text channel has Threads and Members.
2. **Notice**, only when there is one: a strip for a paused or blocked call (`shots/stage-paused.png`) or a short notice.
3. **Body**, padded 14 px: the music Bot's now-playing bar when it plays (`shots/stage-now-playing.png`), then the tiles.
4. **Call bar**, 64 px, only while in the call (2.7).

**Before joining** (`shots/voice-channel-not-joined.png`) the body is a preview, centred: the faces of who is there (48 px, overlapping by 10 px, an `ok` ring on whoever speaks), the channel's name (16 px / 700), "Nobody is here yet" / "{name} is here" / "{names} are here" (12 px, `fg-2`) and **Join voice** (40 px high, radius 8, `ok-ink` on `ok`, 12.5 px / 700, a 15 px phone glyph; named "join voice"). When joining is held by a changed safety number the button is not drawn and the notice says why.

**Tiles** (`shots/stage-five-people.png`, `shots/stage-tile-states.png`).

* **Who has one.** This device, each other device in the call (a person on two devices has two), and one more per screen share. (In `stage-five-people`, `stage-tile-states` and `stage-paused` Sam is marked LIVE in the sidebar without a share tile: the made-up data of those frames, not how the app behaves.) Shares come first, then people in the call's order.
* **Grid.** 16:9 tiles, centred, wrapping, 10 px apart. One or two tiles are 46 % of the stage wide (at most 560 px), three or four 46 % (at most 420 px), five or more 31.5 % (at most 340 px). **The grid does not scroll and its tiles do not shrink further:** when there are more rows than fit the height, the rest is cut off (read from the layout code, not seen in a frame). A narrower stage makes the tiles smaller, since their width is a share of it. The film strip does scroll.
* **A tile.** Radius 10, `stage-tile` fill, a 1 px `hairline` edge; while its person speaks a 1 px `ok` edge at 0.6; the keyboard's selection a 2 px `accent` edge. Without a picture it shows the avatar: 64 px in the grid, 120 px when focused, 40 px in the strip.
* **Caption**, a chip 8 px in from the bottom left: 22 px high, radius 5, `scrim-caption`, its parts 6 px apart: the "LIVE" tag on a share; mute and deafen glyphs (12 px, `danger`); a no-sound glyph on a share without sound; the name (11 px / 600, `fg`): "{name}", "{name} (you)", "{name} · screen" or "Your screen"; a Bot's "playback only" tag; three `ok` bars that bounce while the person speaks; and a trust word when there is one: "connecting", "? not heard yet", "! unverified stream" (`warn`).
* **Corner.** Top right, 9.5 px `fg-3`: your own tile says what your microphone sends ("opus 48k"). A share shows its quality badge ("1080p60", or "1080p60 · now 720p15" when you get less) and an eye with the number watching; the names show on hover or focus (C12, `shots/stage-share-watchers.png`).
* **Your own view.** Your tile is "{name} (you)" and shows your own camera, mirrored, when it is on. Your own share is a second tile, "Your screen"; without sound its caption has a no-sound glyph, "Sharing without sound" (`warn`) and **Add sound** (`accent`). On a narrow tile the words give way first, then the title; at the strip's size only the glyph and Add sound are whole (`shots/stage-own-share.png`).

**Focus and full screen** (`shots/stage-share-focused.png`).

* A click on a tile, or Enter/Space on the selected one, focuses it: it is drawn large (16:9, as high as the body) over a **film strip** of the others, 188 px wide each, centred, scrolling sideways when they do not fit. Its caption moves to the top left (24 px, 11.5 px text, `scrim-tile`), its stat to the bottom right.
* The focused tile has two tools at its top right, 4 px apart, `fg-strong` on `scrim-tile`, radius 6: **Grid** (28 px high, a 13 px glyph and "Grid", 11 px; back to the grid) and **full screen** (28 x 28, a 14 px glyph, `accent` while on). Both are tab stops with tooltips.
* A second click, or Esc, goes back to the grid. A double-click on a tile with a picture goes full screen: the window goes full screen and only that tile is drawn, on black; Esc returns.
* Someone else's new share takes the focus by itself, once, unless the person already chose a focus in this call. Your own share never takes it.

**Keyboard.** The stage takes the focus as a whole: a press on a tile gives it. **Tab does not reach it:** Tab stops only at controls inside the stage (such as Grid, full screen, Add sound and the call bar), and while one of them has the focus nothing shows which tile is selected. Without a pointer there is only a detour, which nothing on screen gives away: on one of those controls, Shift+F10 or the Menu key opens the selected tile's person menu, and closing that menu with Esc puts the focus on the stage. (Read from the code, not tried in the running app: `screens/voice/mod.rs:4829-4851`, `screens/voice/menu.rs:434-437`.) That falls short of C1 today. With the focus on the stage, arrows move the selection between tiles, Enter or Space focuses the selected tile, Esc returns to the grid, Shift+F10 or the Menu key opens the selected tile's person menu. **Names.** A share's tile is a group named like "Sam’s screen, 1080p 60 frames per second, 2 watching". A person's tile has no name of its own on the stage: how a screen reader learns which tile is selected is not established; the named list of who is in the call is the one under the channel in the sidebar (2.5).

**The person menu of a tile** (`shots/stage-person-menu.png`), 236 px wide, "actions for {name}", a head with the avatar, the name and "in {room}". On someone else's person tile: "User volume" (a slider, 0 to 200 %), Profile, Message, "Mute for me", "Copy username", Block, and a moderator's Server mute, Server deafen, Move to and Disconnect. On someone else's share only three: "Stream volume" (the same slider), "Mute for me" and "Copy username". On your own: Mute and Deafen with their shortcuts, Profile, "Move to" the server's other voice channels with their counts, "Leave voice". **Profile opens the member card of 2.4 under the tile.** There is no Mention and no Edit roles here.

### 2.7 The stage's call bar

A 64 px bar at the foot of the stage, `bg-2` with a hairline over it, padded 10 x 16 px; a region named "call controls".

* **Left:** a 6 px `ok` dot and the channel's name (12 px / 600), and under it the link line (10.5 px, `fg-3`), such as "3 ms · ↑ 2 ↓ 56 kb/s".
* **Right**, 6 px apart, each 40 px high, at least 44 px wide, radius 7, a 16 px glyph, a word (11.5 px) and for the first two a keycap (10 px, at 0.6):

| Control | Name | Looks |
|---|---|---|
| Mute | "Mute" / "Unmute"; "Muted by a moderator" when locked | `fg` on `surface-tile`, `hairline-2` edge; on: `danger` on `danger-soft`, `danger-border` edge. Keycap Ctrl⇧M (⌘⇧M on macOS) |
| Deafen | "Deafen" / "Undeafen"; "Deafened by a moderator" | As Mute. Keycap Ctrl⇧D |
| Camera | "Camera", pressed while on | On: `accent-ink` on `accent`; dimmed while the camera starts |
| Share | "Share" | Opens the share dialog. While sharing it is two parts on `accent`: "Sharing {name}" (164 to 240 px), which turns `danger` and reads "Stop sharing" under the pointer or keyboard focus and is named "Stop sharing {name}"; and a 30 px arrow, "Your share" |
| Leave | "Leave" | `danger-ink` on `danger`, 700, 8 px further away |

Below a **window** width of 1240 px the words and keycaps are not drawn and only the glyphs show (Leave keeps its word). The rule reads the window, not the stage's own width.

### 2.8 The voice panel and the user panel

![The voice panel above the user panel](shots/voice-panel.png)

**The voice panel** (`screens/voice/panel.rs`) is in the sidebar from the moment a join starts until the call is left, on every screen. A region named "voice controls": as wide as the sidebar, `surface`, no radius, a hairline over it, 95 px high (1 + 10 + 34 + 8 + 32 + 10), 8 px at the sides.

* **Status row, 34 px.**
  * The **signal bars**: three 3 px bars (5, 9, 13 px high) in `ok`, `warn`, `danger` or `track-off`, inside a 24 px button named "Connection details". Hover or focus shows Ping, Upload, Download and Packet loss with "Press for more"; a press opens the connection statistics above the panel.
  * The **status block**, a button named "open the call in {where}" that goes to the stage: a label (12 px / 600) over the place line (10.5 px, `fg-2`, "{place} · {ping}"). The label is "Connecting…" (`warn`), "Voice connected" (`ok`), "Weak connection" (`warn`), "Bad connection" (`danger`) or "Call paused" (`warn`); the bars say the same, so colour is never the only signal.
  * Two 28 px icon buttons, 2 px apart: "noise suppression" (`accent` glyph while on, reports pressed) and "leave" (`danger` glyph).
* **Action row, 32 px**, equal shares 6 px apart, radius 6, a 16 px glyph: "camera", "share screen" and, only in a server's call, "soundboard" (disabled while deafened). Off: `fg-strong` on `surface-hi`, `hover-action` and `fg` under the pointer. On: `accent` on `accent-soft`. Each reports pressed and has a tooltip with its name.
* When the music Bot plays, a compact now-playing row sits on top of the panel.
* **Popovers** hang from the panel, one at a time (C11): the soundboard (2.9), the connection statistics, and "Your share".
* **Motion.** The panel grows in over 380 ms and its two rows fade in after it; the first time a call connects "Connecting…" swaps to "Voice connected", the bars pop one after the other, and a 1 px `ok` line sweeps the top hairline (900 ms); the panel leaves in 220 ms. With reduced motion none of it.
* **Spoken**, once each: "Connecting to {where}.", "Voice connected.", "Weak connection.", "Bad connection.", "Call paused."

**The user panel** under it (`screens/user_panel.rs`), 64 px, `bg-2`, a region named "your account": a 30 px avatar with its presence dot and, while you speak, a ring; the name (12 px / 600) over a line (10.5 px, `fg-3`) that reads "in {channel}" during a call; pressing the block opens the status menu. At the right two 30 px buttons with 16 px glyphs, "mute" and "deafen": `fg-2` at rest, `danger` on `danger-soft` while on, tooltips with Ctrl+Shift+M and Ctrl+Shift+D, and a "PTT" tag on mute when push to talk is the input mode. Mute and deafen are here in a call and out of one; the voice panel has neither.

### 2.9 The soundboard

![The soundboard's picker, open from the voice panel](shots/soundboard-picker.png)

Source: `screens/soundboard/`. The third button of the voice panel opens the picker: 380 px wide, 8 px above the panel and 8 px in from the sidebar's left edge, so it reaches over the main column. `surface-2`, a 1 px `card-edge` edge, radius 10, shadow 2, 10 px padding, 12 px between its parts; a dialog named "soundboard". Esc or a press outside closes it and focus returns to the button.

* **Search**, 30 px, `bg-2`, radius 6, placeholder "Search sounds"; it has the focus when the picker opens.
* **Sections**, each a 10 px capital label (`fg-2`, tracking 0.12em) over a grid: "Favourites" (hidden when there are none), then the server's name with every sound by name. A favourite shows in both. The list scrolls past about six rows.
* **A tile.** Two to a row, 6 px apart, 34 px high, padded 0 8 px, radius 6: a 14 px icon, the name (11 px, cut with "…"), and a 10 px `warn` star on a favourite. `fg-body` on `surface-hi`; `hover-action` under the pointer; the playing sound is `accent-2` on `accent-soft` with an `accent` edge and a 2 px progress line along its foot. On hover or keyboard selection two 18 px controls take the star's place: the star toggle ("favourite") and "preview" (plays to you alone).
* **A tile's states.** Playing; unavailable ("This sound can’t be played.", dimmed); not allowed ("You can’t play sounds in this channel.", dimmed); a notice line in `warn` under the grid: "Wait a moment before playing another sound." or "You can’t play sounds right now.", for 3 s.
* **A press can be refused although every tile looks usable.** The host refuses a second sound within 3 s of your last one in the call, and any sound from someone a moderator has muted or who is in a timeout; the app learns it from the answer and shows the notice line. Beforehand it only disables the soundboard button while you are deafened, and dims the tiles when you lack the permission in this channel.
* **Keyboard.** The grid is one tab stop. Arrows move (two to a row, across the two sections), Home/End jump, Enter or Space plays, a second press stops, `f` stars, Shift+F10 or the Menu key opens the tile's menu. **Names.** A tile is a button "play {name}" or "stop {name}"; the grid is named "soundboard".
* **A tile's menu** (right-click too): "Favourite" or "Unfavourite", "Preview", and, for the uploader and holders of Manage sounds, after a rule and in `danger`, "Remove sound". Remove asks: "Remove {name}?", "It is removed for everyone in {server}. This can’t be undone.", Cancel, "Remove sound". **There is no Rename and no Change icon.**
* **Footer**, over a hairline: a speaker glyph, the "Soundboard volume" slider (0 to 100 %, yours alone), its value, and, for holders of Manage sounds, **Add sound** (28 px, ghost). At 48 sounds it is disabled and a line reads "48 of 48 sounds. Remove one to add another."
* **Empty** (`shots/soundboard-empty.png`): a 40 px tile with the grid glyph, "No sounds yet", "Add a short clip and anyone in a call here can play it for the room.", and a primary **Add sound** for holders of Manage sounds. That is all it holds: no search, and no footer, so no volume slider and no second Add sound. While sounds are still arriving the first line is "Sounds are on their way. They arrive when another member is online."

**Where a sound gets its name and icon: the Add sound dialog** (`shots/soundboard-add-dialog.png`), 400 px wide, "Add sound", "Everyone in {server} can play it in a call." Step 1: a dashed drop area ("Drop an audio file here", "Choose file") and "MP3, OGG, WAV or FLAC. You trim it to 10 seconds or less in the next step." Step 2: the file's row with "Replace"; a 76 px waveform with two handles (arrows move 0.1 s, 1 s with Shift); a play button, the range and "{length} s of 10 s"; then one row with the two fields this problem is about:

* the **icon button**, 34 px square, `bg-2`, named "Choose an icon"; Enter, Space or Down opens a popover of the 24 icons, eight to a row in 30 px cells (arrows move, Enter picks, Esc closes; the chosen one is `accent` on `accent-soft`);
* the **name field**, 34 px, 13 px text, filled from the file's name, with a counter "{n} / 24"; a taken name says "There is already a sound called {name}."

Under them: "Levelled to voice loudness when added." Buttons: Cancel and a primary "Add sound" ("Adding…" while it works, then a toast "Added {name}").

---

## 3. Things worth knowing before you draw

Facts that follow from part 2 and bear on all three problems. They are observations, not requests.

1. **The stage already has chrome on two sides.** On the stage a person sees the voice panel (camera, share, soundboard, leave), the user panel (mute, deafen) and the call bar (mute, deafen, camera, share, leave) at once. Jonas decided on 2026-12-12 that the voice panel stays visible on the call's own stage. An aside would be a third side.
2. **The people in the call are already listed twice:** as tiles and as rows under the channel in the sidebar. A members list beside the stage would show them a third time, while the people *not* in the call are shown nowhere. That second group is the missing information.
3. **The stage's title bar is empty at the right,** exactly where a text channel has Threads and Members.
4. **A members row carries no voice state.** It cannot say "in Lounge", muted or sharing; the sidebar's rows and the tiles can.
5. **Width is already tight with a focused share.** In a 1280 px window with five people the film strip overflows and scrolls (`shots/stage-share-focused.png`); a 233 px column takes that from the stage. The call bar's words depend on the window's width (1240 px), not on the stage's.
6. **Overlays come from both sides.** The soundboard (380 px) reaches over the stage from the left. The member card (300 px) opens by the pointer, so from a column at the right it opens leftwards over the stage.
7. **A sound has no home but its tile.** Who added a sound, and how long it is, is shown nowhere after it is added; the tile's menu is the only place a per-sound action can live today.

## 4. Options, not decisions

Argue for your own where it is better. Each problem may also be answered with "leave it".

### 4.1 P1, members beside the stage

* **A. The same aside, the same button.** The stage's title bar gets the Members button (and its count); the aside is the text channel's list, a column at the right of the stage. Smallest step, one behaviour to learn; costs the stage 233 px and repeats the call's people.
* **B. A call-first aside.** Beside a stage the list leads with the people in this call and what they are doing, then the rest of the server by role and presence. Answers "who is here and who is not" in one place; it is a second kind of members list to keep consistent with the first.
* **C. No column.** A button in the title bar or the call bar opens the members as a panel over the stage that closes with Esc or a press outside. Keeps every pixel of the stage; breaks today's rule that the aside is always a column (2.1).

### 4.2 P2, text beside the stage

* **A. No text.** The aside is members only; the answer to P2 is a faster way to a text channel and back (the voice panel's status block already returns to the stage).
* **B. The voice channel has its own text.** Persistent, for every member who can see the channel, with history, like a text channel that happens to live beside a stage.
* **C. A view of an existing text channel.** The aside shows a text channel of the server (one paired with the voice channel, or the one last read). Nothing new exists; the question is which channel and who chooses.
* **D. Text that lives with the call.** Only the people in the call see it, and it is gone when the call ends: a place for a link, not an archive.

For B, C and D say where the composer sits, whether Members and text share the aside (tabs, a split, a switch), what an unread mark on a voice channel's row would mean, and what the Threads button means there.

### 4.3 P3, editing a sound

* **A. In the picker, from the tile's menu.** "Edit sound" opens the add dialog's second step without the file row: the icon button and the name field, as they are.
* **B. On the tile itself.** Rename in place (F2 or the menu), and the tile's icon opens the 24-icon popover. No dialog; more states on a 34 px tile.
* **C. A list in Server Settings.** A Sounds section with every sound, its icon, name, length and uploader, edited and removed there. Settings are out of scope to redesign, so for C sketch only the row and say where the picker links to it.

## 5. Open questions

Each needs an answer in your return; the options are a start, not a limit.

| # | Question | Options |
|---|---|---|
| Q1 | **Where does the aside sit when a share is focused, and when it is full screen?** | (a) It stays a column and the focused tile and strip share the rest. (b) It closes when a tile takes the focus and returns with the grid. (c) It stays in focus and is hidden in full screen, which stays "the tile alone". (d) In full screen it can be called up over the picture |
| Q2 | **Does the aside close by itself in a narrow window, and at what width?** | (a) Never, as beside a text channel today (the stage would be 375 px wide at the 900 px minimum). (b) It closes under a named width, for example 1024 px (where the splitter goes) or 1240 px (where the call bar loses its words). (c) Under that width it floats over the stage instead, which the shell does not do today |
| Q3 | **Does the text of a voice channel exist as a separate thing, or is it a view of a text channel, or neither?** | 4.2 B, C, D or A |
| Q4 | **If there is text, who can read it and what traces does it leave?** | Everyone who can see the channel, or only the people in the call; kept, or gone with the call; an unread mark on the voice row or none; notifications or none; found by search or not |
| Q5 | **How do Members and text share one aside?** | Two tabs in the aside's head; text with a members strip above it; two buttons in the title bar that swap the aside, as Threads and Members do today; never both |
| Q6 | **Is the aside's open state one switch for the window, or the stage's own?** | (a) One, as today: open in a text channel means open beside the stage. (b) The stage remembers its own, closed until asked for |
| Q7 | **What does the list beside a stage contain?** | (a) The same list as a text channel. (b) The people in this call first, with their voice state, then the rest. And for either: should a row say that a person is in a voice channel, which no row does today? |
| Q8 | **Where is the toggle, and what is its key?** | In the stage's title bar (where a text channel has it); in the call bar; in the voice panel. No shortcut opens the aside today: propose one or say why not |
| Q9 | **How does a manager edit a sound: inline in the picker, or in Server Settings?** | 4.3 A, B or C |
| Q10 | **Who may edit a sound, and what of it?** | Holders of Manage sounds only, or the uploader too (as with Remove). The name and icon only, or the clip's trim as well |
| Q11 | **May anything give way when the stage gets narrow?** | Nothing changes; the call bar drops its words by the stage's width instead of the window's; the aside or the film strip gives way first |

## 6. What Claude Design should return

1. **HTML prototypes in the style of the existing Signal ones** (`docs/design/signal/voice-panel/soundboard.html` and `states.html` are the nearest relatives: JetBrains Mono, the token CSS variables, dark). One self-contained file per problem area, for example `voice-room.html` (the stage with whatever sits beside it) and `sound-edit.html`. Keyboard operable: real Tab order, roving lists, Esc, focus rings.
2. **Every state, not only the happy path.** Jonas rejects generic mockups and reskins; a good return shows:
   * empty: one person alone in a call; nobody else in the server; no text yet; no sounds;
   * loading: "Loading members…"; "Sounds are on their way. They arrive when another member is online.";
   * error: a list that could not load (there is no such state today, design it); a rename refused because the name is taken, the permission is gone, or the device is offline;
   * the narrow window: 900 x 600, 1024 px and each side of 1240 px;
   * the stage's own states with the aside present: not joined, the grid with two and with eight people (and what happens when the tiles no longer fit, 2.6), a focused share, full screen, a paused call, the music bar;
   * permissions: a member, a moderator and the owner; for sounds a holder of Manage sounds, the uploader and neither; a private voice channel whose list is short;
   * long names (a 60-character display name, a 24-character sound name) and reduced motion.
3. **A keyboard map:** tab order, roving stops, any new shortcut, and where focus goes when the aside, a card or an editor opens and closes.
4. **A screen-reader name for every new control and region,** in the app's voice: lowercase names on icon buttons ("close members", "join voice"), sentence case for words drawn on buttons.
5. **Tokens only** (Appendix A). Any new colour, size or radius comes with what it is for, why no token works, and its contrast numbers.
6. **Copy:** every new or changed string, old and new. Sentence case, no marketing tone, "Dilla" capitalised in UI copy.
7. **An answer to each of Q1 to Q11,** and for P2 a plain yes or no first.
8. **A one-page rationale:** which problem each change answers, and what you chose not to do.

Do not design: settings, a phone layout, a light theme, changes to how a call sounds or connects, or anything that shows encryption beyond C5.

---

## Appendix A. Signal tokens

Source of truth: `clients/desktop/design/tokens.ts` (it generates `tokens.css` and the app's token module), checked for this handoff on 2026-12-24. Names are CSS custom properties without the leading `--`. Dark is the only theme.

**Corrected against the settings handoff's appendix:** `scrim` is `rgba(3,4,6,.6)` (it said an `rgba(8,9,11,.6)` family); `control-edge` is `#2A303A` with two siblings, `control-edge-field` `#252A33` and `control-edge-key` `#3A404A` (it said a `#232831` family); a settings row is at least 58 px with 13 / 16 px padding (it said 56 px and 10 / 16); and the type scale, radii, shadows and motion below list the steps it left out.

### A.1 Colour

| token | value | use here |
|---|---|---|
| `bg` | `#08090B` | main column, the stage |
| `bg-2` | `#0B0D10` | rail, sidebar, top bar, members aside, call bar, user panel |
| `surface` (= `bg-3`) | `#0D1014` | the voice panel, cards |
| `surface-2` | `#0F1216` | menus, dialogs, the member card, the soundboard picker |
| `surface-hi` | `#171B22` | open row, panel action buttons, sound tiles |
| `surface-tile` | `#11151A` | call bar buttons at rest |
| `stage-tile` | `#0E1116` | a stage tile's fill |
| `hover` / `hover-hi` / `hover-action` | `#14171C` / `#1A1E25` / `#1F242C` | row hover / user panel buttons / action buttons and sound tiles |
| `hairline` / `hairline-2` | `#1A1D23` / `#232831` | dividers, tile edge / decorative control borders |
| `edge` | `#5C636E` | interactive boundaries that need 3:1 |
| `control-edge` / `-field` / `-key` | `#2A303A` / `#252A33` / `#3A404A` | button, field and keycap borders |
| `card-edge` | `#252A33` | popover and picker edge |
| `track-off` | `#2A303A` | an unlit signal bar, a toggle's off track |
| `fg` | `#E4E8EE` | primary text |
| `fg-body` / `fg-strong` / `fg-chip` | `#D5DAE1` / `#B9BFC8` / `#C9CED6` | message body, sound names / strong secondary / chips, card glyphs |
| `fg-2` | `#8C939E` | secondary text, idle icons |
| `fg-3` | `#767D89` | muted labels, status lines |
| `fg-4` | `#5C636E` | decorative only |
| `accent` (= `fg-link`) | `#5AA8E6` | selection, focus ring, pressed, primary buttons |
| `accent-2` / `accent-ink` | `#8CC4F0` / `#03121E` | accent text on tints / text on accent |
| `accent-soft` / `-chip` / `-ring` | `rgba(90,168,230,.12)` / `.16` / `.15` | pressed fill / the BOT tag / a selected sound tile's edge |
| `brand` / `brand-ink` | `#005799` / `#FFFFFF` | a Bot's avatar, the D tile |
| `ok` / `ok-ink` | `#7CFF8E` / `#06150A` | live, speaking, connected, Join voice / text on `ok` |
| `ok-edge` / `ok-edge-share` | `rgba(124,255,142,.7)` / `.55` | speaking edges |
| `danger` / `danger-ink` / `danger-hover` | `#FF6E6E` / `#1A0606` / `#FF8585` | muted, deafened, leave, destructive |
| `danger-soft` / `danger-border` | `rgba(255,110,110,.1)` / `.45` | a muted control's fill / its edge |
| `warn` | `#FFD16A` | connecting, weak, paused, the crown, a favourite's star |
| `scrim` / `scrim-tile` / `scrim-caption` | `rgba(3,4,6,.6)` / `rgba(8,9,11,.82)` / `rgba(8,9,11,.8)` | behind dialogs / a focused tile's caption and tools / a grid tile's caption |

Text pairs that hold 4.5:1: `fg` and `fg-2` on `bg`, `bg-2`, `surface`, `surface-2` and `surface-hi`; `fg-3` on `bg`, `bg-2`, `surface` and `surface-2` (not on `surface-hi`); `fg-strong` on `surface-2`; `ok` on `bg-2` and `surface`; `warn` and `danger` on `bg` and `surface`; each ink on its colour. Boundaries that hold 3:1: `accent` on `bg` and `bg-2`; `edge` on `bg`, `surface` and `surface-2`; `fg-2` and `fg-strong` on `surface-hi`; `ok` on `bg-2`. The three `control-edge` borders are the prototype's exact values and are exempt from 3:1 by Jonas's decision of 2026-10-27; use `edge` where a boundary must be seen to work the control.

### A.2 Type

**JetBrains Mono** for all UI; **DM Serif Display Italic** only for server names. Weights: 700 display, 600 label, 400 body and button words. Capital labels track 0.12em (0.08em on small tags).

| token | px | use here |
|---|---|---|
| `text-face` | 34 | initials on a focused tile's 120 px avatar |
| `text-xl` / `text-heading` | 22 / 20 | not used in the voice room / titles in settings |
| `text-title` | 19 | the server's name; initials on a tile's 64 px avatar |
| `text-welcome` / `text-lg` | 18 / 17 | the log's welcome / initials on the card's avatar |
| `text-preview` | 16 | the room's name before joining |
| `text-card` | 15 | the member card's name |
| `text-md` | 14 | "No sounds yet" |
| `text-base` | 13.5 | the channel's name in a header and the stage's title bar |
| `text-input` | 13 | field text |
| `text-sm` | 12.5 | a member row's name, Join voice |
| `text-ui` | 12 | the panel's label, topics, notes, the bar's room name |
| `text-btn` | 11.5 | call bar words, a focused caption, the sound search |
| `text-xs` | 11 | tile captions, sound names, header buttons, the card's sub line |
| `text-meta` | 10.5 | status lines, the place line, counts, role chips |
| `text-micro` | 10 | section headings, the LIVE tag, keycaps |
| `text-chip` / `text-badge` | 9.5 / 9 | a tile's corner stat / the BOT and PTT tags |
| smaller | 8.5 to 6.5 | initials on 14 to 22 px avatars |

### A.3 Sizes, as built

| what | value |
|---|---|
| window | at least 900 x 600 |
| rail / sidebar / aside | 56 / 244 (192 to 384) / members 232, thread 340 (224 to 448) |
| bars | top bar, channel header, stage title, aside head: 44; call bar and user panel: 64; voice panel: 95 |
| rows | list row 28; a person under a voice channel 26; a member row 44; 1 px between list rows |
| stage | 14 px padding, 10 px between tiles, film-strip tiles 188 wide, all tiles 16:9 |
| controls | call bar buttons 40 high and at least 44 wide; panel action row 32; icon buttons 28 and 30; header buttons 28; signal-bars button 24 |
| popovers | member card 300; person menu 236; soundboard picker 380, its tiles 34 high; add dialog 400 |
| avatars | 18 voice row, 28 member row, 30 user panel, 40 strip tile, 48 preview, 56 card, 64 tile, 120 focused tile |
| overlay | rows 240 wide, 4 px apart, 16 px from the chosen corner, at most 8 rows |
| focus ring | 2 px `accent`, hugging the box |

### A.4 Radii

`r-tag` 3, `r-sm` 4, `r-row` 5, `r-md` 6 (buttons, rows, fields, sound tiles), `r-seg` 7 (call bar buttons, card actions), `r-lg` 8 (Join voice), `r-menu` 9, `r-xl` 10 (a stage tile, the picker), `r-xxl` 12 (the member card), `r-tile` 14 (defined; no stage tile uses it), `r-sheet` 16, `r-pill` and `r-avatar` 999, `r-bot` 6.

### A.5 Shadow and motion

Shadows: s1 `0 8px 20px rgba(0,0,0,.4)`; s2 `0 20px 50px rgba(0,0,0,.55)` (the picker); s3 `0 30px 80px rgba(0,0,0,.65)`; menu `0 18px 48px rgba(0,0,0,.6)`; popover `0 20px 50px rgba(0,0,0,.6)`; profile `0 24px 60px rgba(0,0,0,.6)` (the member card); toast `0 12px 30px rgba(0,0,0,.5)`.

Motion, in ms, easing `cubic-bezier(.16,1,.3,1)`: press 120, hover 140, fast 150, scrim 160, rise 180, popover 200, normal 220, dialog 240, profile 260, modal 260, slow 300, focus-in 360 (the preview and a focused tile's face), enter 380 (a tile entering, each 60 ms after the one before, up to the fifth), dock 380 in and 220 out (the voice panel), badge 450, beat 520 (the speaking bars), dock-edge 900, flash 1400. Two tokens exist that the app does not use yet: `aside` 280 and `stage` 260; today the aside opens and closes at once. Under reduced motion all of it is off (C7).

---

## Appendix B. Shot index

All shots are frames of the real app on Linux with seeded fixtures: the user is "Ada", the servers "Midgard Crew" and "Harbour", the people Björn, Lin, Mira, Sam, Ola, Eva and Kai, the music Bot "Glenn". Every name and message is made up; the colour bars are a test pattern standing in for a camera or a screen. Frames are 2560 x 1600 (a 1280 x 800 window at scale 2) unless noted.

They are the repository's reference frames for its screen tests (`clients/desktop/parity/references/linux/native/`), the same frames `npm run docs:shots:desktop` copies into the user docs; `voice-panel.png` is cropped from one. They were not shot again for this handoff. The tests compare the app's own render with these files; the last fully green run on `main` was 2026-12-23 (`e47fdd64d`), and since then the surfaces shown changed only by PR #301, which restores the voice panel's Leave icon as these frames already show it.

| file | shows |
|---|---|
| `shots/text-channel-members-aside.png` | #general of Midgard Crew with the members aside open (Members pressed, count 3; sections ONLINE and OFFLINE), while Ada is in the call in Lounge: the voice panel and "in Lounge" in the sidebar |
| `shots/text-channel-aside-closed.png` | A text channel with the aside closed: Threads and Members at rest in the header |
| `shots/voice-channel-no-aside.png` | The same server with Lounge open: the stage, one person alone ("Ada (you)", "opus 48k"), the title bar with no buttons, no aside; the call bar with words and keycaps |
| `shots/voice-channel-not-joined.png` | 2880 x 1800. Lounge open before joining: the faces, "Mira and Björn are here", Join voice; no call bar, no voice panel |
| `shots/stage-five-people.png` | Five tiles in the grid (Sam is LIVE in the sidebar only: made-up data), Mira speaking (the `ok` edge and bars), mute and deafen glyphs in captions and in the sidebar's rows |
| `shots/stage-tile-states.png` | The trust words on tiles: "not heard yet", "unverified stream", "connecting" |
| `shots/stage-share-focused.png` | Sam's share focused: LIVE caption, Grid and full screen tools, the quality badge "1080p60" and the eye with 2 (the next frame has 3: each has its own made-up data), the film strip running out of the stage at the right |
| `shots/stage-share-watchers.png` | Sam's share again, with the pointer on the eye: the watchers' names (Mira, Björn, Lin) over the count, 3 |
| `shots/stage-own-share.png` | Ada sharing: the call bar's "Sharing your screen" with its arrow, her own share tile in the strip, its title cut short beside the no-sound glyph and Add sound, the panel's share button on |
| `shots/stage-paused.png` | A paused call: the notice with "Compare safety numbers", "Call paused" in the voice panel |
| `shots/stage-person-menu.png` | 2880 x 1800. Ada's own tile focused, with her person menu: Mute, Deafen, Profile, Move to, Leave voice |
| `shots/stage-now-playing.png` | The music Bot playing: the now-playing bar at the top of the stage, the compact row on the voice panel, Glenn's "playback only" row |
| `shots/voice-panel.png` | 496 x 352, cropped. The voice panel ("Voice connected", "Lounge · 3 ms", noise suppression, leave; camera, share screen, soundboard) over the user panel ("in Lounge", mute, deafen) |
| `shots/member-card.png` | The member card opened from Björn's row of the aside: Message, Compare safety numbers, edit roles, Block |
| `shots/member-row-menu.png` | The person menu of a row of the aside, with the moderation items in red |
| `shots/soundboard-picker.png` | The soundboard open over the stage in Harbour: search, Favourites, the server's sounds, the volume at 80 %, Add sound |
| `shots/soundboard-empty.png` | The soundboard with no sounds: "No sounds yet" and a primary Add sound |
| `shots/soundboard-add-dialog.png` | The Add sound dialog's second step: the file row, the trimmed waveform, the icon button and the name field ("8 / 24") |

**No frame exists** for these, so they are described in words only: your own camera on your own tile (2.6); a tile shown full screen (2.6); the members aside while loading or empty (2.3); the soundboard's tile menu and its Remove dialog (2.9); a window narrower than 1280 px (2.1). The reference set has no fixture that draws them at this size, and nothing new was built to shoot them.

The existing Signal prototypes are your style reference for HTML: `docs/design/signal/prototype/Dilla Signal Prototype.dc.html` (the whole app, from the retired web client; it predates the voice panel and the soundboard) and `docs/design/signal/voice-panel/` (the voice panel, its states, the soundboard and the add dialog).
