# dilla for iPhone and Android: design handoff

For: Claude Design. From: the owner (dilla's author). State described: the desktop app at commit `5c5099f9c`, 2026-12-25.

This document and the images listed in part 7 are everything you get. You never need to open the code.
Where each statement comes from is in the appendix, `sources.md`. It is for the owner, not for you.
How to read it:
- Text in “curly quotes” is the exact text the desktop app shows today. `{name}` in a quote is a blank the app fills in.
- *No text today* means the app says nothing there. Please propose the words.
- *Undrawn* means a text was written, but no screen shows it. Do not take it for a finished feature.
- Statements come in three kinds:
  - **[decided]**: settled by the owner.
  - **[recommended]**: proposed by the people who plan the build. Draw it that way. The owner sees each one and may overrule it.
  - **[open]**: nobody has settled it. If it is in the list in 7.3, the owner decides, and you draw the recommended answer. If not, it is yours.
- [S01] and so on point to the screenshots in part 7.
- *Must* and *should* are used as such in part 5.

Six words you need:
- An **instance** is one installation of dilla, at its own web address, run by a person: the **host**.
- A **server** is a community on an instance, with channels and members. One instance can hold many servers.
- A **DM** is a direct message, with one person or a group of up to 25.
- A **safety number** is a row of digits that two people can compare to be sure that nobody sits between them. It stays the same when a person gets a new phone, because the recovery key brings the same identity along. If it changes, something is wrong until the two have compared again (4.6).
- **Sync**, a switch per device: “Your settings, read positions, blocks and verifications follow you to your other devices.”
- **History backup**: “Your messages are backed up, so a new device can restore them. Only your recovery key opens the backup.” It works while sync is on.

## 1. What this is
### 1.1 dilla in short
dilla is a self-hosted chat and voice app in the manner of Discord. A friend group runs its own instance. Messages, files and calls are end-to-end encrypted: the host cannot read or hear them.
Today there is one app, for desktop computers (Linux, macOS, Windows). Its look is called **Signal**. There was a phone version of a web app in October and November. It has been removed. It taught a few things (6.1), and nothing of it is left to restyle.

### 1.2 Who uses it
- **A gaming friend group that lives in voice all evening.** They know each other. They joke, post pictures and links, and drop in and out of a voice channel.
- **The self-hoster**, who runs the instance for them and cares about how it is made.

On the desktop, dilla is open for hours. On a phone it is opened for seconds, many times a day.

### 1.3 What the phone apps are for
1. Know that someone wrote or called, and answer from anywhere.
2. Join the voice channel from the sofa, the kitchen or the bus.
3. Watch what a friend is sharing.
4. Send a photo that is already on the phone.

A phone is a second device for most people. Some will have only a phone. Both must work.

### 1.4 What the phone apps are, technically
- **[decided, 2026-12-25, by the owner]** Two native apps that share the encryption core with the desktop; everything else is written for each platform. That means Swift and SwiftUI on iPhone, Kotlin and Jetpack Compose on Android.
- **[decided, 2026-11-05]** One app holds several instances. How that looks is open (Q3).
- **[recommended]** Two apps, one product. Draw one design, and call out where the platforms differ: navigation, back, sheets, system controls, fonts. Where a platform habit is strong, it wins over sameness.
- **[recommended]** The first version (**v1**) holds what the table says. It goes to friends first. A later **store version** adds what the stores demand; blocks that belong to it say so.

| In v1, as recommended | Not in v1, as recommended |
|---|---|
| Create an account, join by an invite link. Sign in, add the phone as a device | Sharing the phone's screen |
| Servers, channels, DMs | Receiving a share from another app (the first follow-up: draw it last, if at all). Sending camera video (the second: **design it, marked "later"**) |
| Read and write messages: replies, reactions, edits, deletes, mentions, emoji, link previews | Soundboard |
| View attachments, send photos and files | Music controls |
| Threads | Moderation tools beyond report and block |
| Unread marks and an activity list | Creating a server, and administering one |
| Search | Role editing |
| Member list and profiles, block, report | Seasonal effects |
| Notifications and settings | |
| Voice channels: talk, mute, deafen, audio route, who is there | |
| DM calls that ring | |
| Watching a screen share or a camera | |

**[open]** The extent of v1 is not confirmed. **The owner was told a smaller cut: text channels, DMs, notifications and joining voice.** What the table adds, such as watching shares and deep settings, is new to them. Accounts made on the phone and joining by invite are in it because a friend who has only a phone must be able to join. That is **[recommended]**, not decided. If calls prove too hard on a phone, the advice is to ship v1 without them. So keep voice, calls and watching as parts that can be lifted out without redrawing the rest.

### 1.5 The desktop's design principles
- **Terminal feel.** One monospaced typeface almost everywhere, thin lines, small uppercase labels, a `›` prompt in the message field, a blinking caret by the brand.
- **Keyboard first.** Every action has a key or can be reached with keys.
- **Dense but calm.** Much on screen, little of it shouting. Dark ground, few colours.
- **Encryption is silent.** No padlocks, no shields on messages, no "encrypted" badges. Security shows up only when the person has to do something. Two small locks on the desktop mean something else and may stay: a private channel, and a person a moderator has muted.
- **Each colour has one job.** Blue is you and your selection. Green is live. Yellow wants attention. Red has failed or stops something. Never two on one control.
- **A tool's voice.** Plain verbs, sentence case, no marketing and no soothing. An error says what happened and what to do. An empty screen invites an action.
- **People are circles, bots are rounded squares.**

The owner's taste, from earlier design rounds: the design must feel made for this product. Generic app mockups and re-coloured versions of other chat apps have been turned down. Look for restraint, exact spacing and real states.

### 1.6 What carries to a phone, and what cannot
| Principle | On a phone |
|---|---|
| Colours and their jobs; silent encryption | Carry as they are |
| Voice of the text | Carries, in shorter sentences |
| Monospaced type | Carries in part: long messages on a narrow screen fit few characters per line (Q9) |
| Density | Must be rethought: a finger needs more room than a pointer (Q10) |
| Hover | Does not exist. The message toolbar, tooltips, the names behind a reaction and the time beside a follow-up message all hide behind hover today |
| Right-click | Does not exist. Calls in DMs, mute, pins and volume all hide behind it today |
| Keyboard first | Cannot carry. **What replaces it is a question for you (Q8).** The aim behind it stays: the common actions take one move, and it is always clear where you are |
| Several panes at once | Cannot carry. The desktop shows servers, channels, messages and members side by side [S01] |

## 2. The design language as built
### 2.1 Colours
There is **one theme, and it is dark**. No light theme exists. An older plan named light and high-contrast themes; the setting was removed. A phone still has to follow the system's contrast setting (4.14).
On a phone people expect the app to follow the system. Whether dilla gets a light theme is **[open]** (Q11, 7.3).

| Role | Value | Used for |
|---|---|---|
| Ground | `#08090B` | The conversation |
| Ground 2 | `#0B0D10` | Side panes, bars |
| Surface | `#0D1014` | Cards, the message field |
| Surface 2, surface high | `#0F1216`, `#171B22` | Menus and raised parts; selected and pressed rows |
| Hover | `#14171C` | Pointer over a row; server tiles at rest |
| Hairline, hairline 2 | `#1A1D23`, `#232831` | Lines between panes; card borders |
| Control edge, edge | `#2A303A`, `#5C636E` | Buttons; strong borders |
| Text | `#E4E8EE` | Names, titles |
| Text, body | `#D5DAE1` | Message text |
| Text, strong; text 2 | `#B9BFC8`, `#8C939E` | Secondary labels; secondary text |
| Text 3 | `#767D89` | Quiet text, idle channels |
| Text 4 | `#5C636E` | **Decoration only.** Too weak for words that matter |
| Accent | `#5AA8E6` | You, selection, links, main buttons |
| Accent 2, ink on accent, brand | `#8CC4F0`, `#03121E`, `#005799` | Lighter accent; text on an accent button; the D tile and the caret |
| Danger | `#FF6E6E` | Errors, leave, mic off, LIVE |
| Warn and mention | `#FFD16A` | Mentions of you, warnings, idle |
| Soft tints | accent at 12 %, danger at 10 %, warn at 5 % | Tinted backgrounds; warn for a message that mentions you |
| Live, live text | `#7CFF8E`, `#9EF5AC` | Speaking, connected, answer, online; words on a green tint |
| Scrim | `rgba(3,4,6,.6)` | Behind dialogs and sheets |
| Toast, stage tile | `#141820`, `#0E1116` | Short messages; a person in a call |

Text meets a contrast of 4.5:1, except the quiet time beside a message, which uses Text 4. On a phone, give the time a colour that can be read. Borders of controls are dimmer than the usual 3:1; the owner chose that for this look on the desktop. On a phone in sunlight it may not hold. Say so if you think it does not.

### 2.2 Type
- **JetBrains Mono** for everything. Weights 400, 600 and 700.
- **DM Serif Display, italic**, for the name of the server and the title of the DM list. Nothing else.
- Small labels are uppercase and spaced (0.08 to 0.12 em).

| Step | Size (px) | Used for |
|---|---|---|
| Micro | 10 | Uppercase labels |
| Extra small | 11 | Brand, times |
| Interface | 12 to 12.5 | Buttons, names |
| Body | 13 to 13.5 | Message text, fields |
| Medium, card title | 14, 15 | Larger rows; dialogs |
| Large, welcome | 17, 18 | Titles; start of a channel |
| Server name | 19, serif italic | Head of the channel list |
| Heading | 20 to 22 | Settings pages, sign-in |

These sizes are for a screen at arm's length. They are too small for a phone. Please propose a phone scale. In October, text fields were 16 on phones, because a browser zooms in on smaller ones. A native app does not, but 16 is still a good floor.

### 2.3 Spacing, shape and depth
- Message rows: two densities, “Regular” and “Compact”. Regular uses a 32 avatar, 6 above and below, 14 between groups. Compact uses a 28 avatar, 4 above and below, 8 between groups.
- Row heights on the desktop: channel 28, person in a voice channel 26, DM 44. For a phone, the October design had **44, 36 and 52** for the same three rows.
- Bars: header 44, voice and user panel 64, server rail 56 with 38 tiles.
- Corners: tags 3, small controls 4, rows 5, buttons and fields 6, cards 8, menus 9, dialogs 10 to 12, tiles 14, pills full. **A phone sheet has 16 on its top corners**; this value exists and is unused today.
- Shadows, three steps: `0 8 20` at 40 %, `0 20 50` at 55 %, `0 30 80` at 65 %, all black.
- Focus ring: 2 px accent, tight on the box.

### 2.4 Motion
- One curve: `cubic-bezier(.16, 1, .3, 1)`. Fast start, soft landing.
- Press 120 ms, hover 140, popover 200, toast 220, dialog 240, stage 260, side pane 280, message arriving 380, badge pop 450.
- Loops: a pulse of 2 s for live things, a caret blink of 1 s.
- With reduced motion, things appear at once and loops stand still.

### 2.5 Components that exist
| Component | What it is | See |
|---|---|---|
| Server tile | Circle; a rounded square with an accent ring when selected. Yellow count for mentions | [S02] |
| Channel row | Sign, name, “{n} new” in accent or @ and a count in yellow; a 2 px accent bar when selected | [S03] [S40] |
| Category, day line, new-messages line | Label and a thin line; a category also folds | [S03] [S24] |
| Person under a voice channel | Small avatar with a green ring while speaking, then signs for LIVE, mic off, sound off | [S50] |
| Message | Avatar, name in the role's colour, time, text; follow-ups without avatar | [S01] |
| Message toolbar | React, reply, thread, more; on hover | [S19] |
| Menu | Small list of actions, danger last | [S20] |
| Message field | Prompt, text, send; under it attach, emoji, GIF (in DMs here), code | [S01] [S37] |
| Reaction chip | Emoji and count; accent edge when yours | [S26] |
| Emoji picker | Search, skin tone, categories, recent, the server's own | [S27] |
| Picture and file cards | Up to 10 in one message | [S28] |
| Link preview | Site, title, text, small picture, a line at the left | [S31] |
| Thread chip | “{count} replies” and “last {time}” | [S33] |
| Profile card | Colour band, avatar, name, actions | [S44] |
| Dialog | Title, body, buttons at the bottom right | [S23] [S35] |
| Banner | One line under the top bar, with a colour edge and at most one button | [S04] [S05] [S38] |
| Voice panel | Signal bars, state, place, leave; then camera, share, soundboard | [S52] |
| Stage tile | 16:9, avatar or video, name at the bottom left | [S50] [S51] |
| Call bar | Mute, Deafen, Camera, Share, Leave | [S49] |
| Settings card | Rows with a title, a hint and one control | [S41] [S62] |
| Switch, pick-one row, slider, text field, checkbox | Standard controls in dilla's look | [S41] [S62] |
| Step card | Used for sign-in and sign-up, with step marks | [S08] |

### 2.6 What a phone needs that has no component today
There is no design for any of these. Each belongs on the component sheet (part 8).

- Bottom navigation, or what you choose instead (Q1)
- Phone header with back, title and at most two actions
- Bottom sheet: small, half and full height, with a list of actions or a form
- Swipe actions, and a long-press menu for a message, a channel, a person and a server
- Pull to refresh, if you want it. New messages arrive by themselves; decide if the gesture has a use
- Ways in to photos, camera and files
- Media viewer: zoom, swipe to the next, swipe down to close, save, share
- Share sheet target: send a photo or link from another app into dilla (after v1, E4)
- Call screen for a DM call and for a voice channel, and a small bar for a call that goes on while you read
- Picture in picture for a watched share
- Audio route picker: phone, speaker, headset, Bluetooth
- Permission explainer, shown before the system's own question
- Notifications as the system draws them: one, a group, and a call
- App icon and launch screen

## 3. Screens for v1
Each block has the same four parts:
- **Shows and does**: what the screen is for.
- **Desktop today**: what exists, with its exact words.
- **States**: what needs a drawing beyond the normal case.
- **On a phone**: what is different.

**Every list needs these states**, so they are not repeated below: empty, loading, offline with old content, error, one item, hundreds of items, a very long name, no permission.
Long names are real: a username may be 32 characters, and server and channel names can be longer than a phone is wide.
The app is in English only. Right-to-left layout is out of scope.

### A. First run and sign-in
#### A1. First start: which instance?
- **Shows and does**: the person gives the address of an instance, or an invite link. A phone will often get here by tapping an invite in another app.
- **Desktop today**: a small window with “Your people.” “Your instance.” and “Connect to the Dilla address your community uses. Your account and conversations stay with that instance.” Fields “Instance address” and “Invite link”; buttons “Connect” and “Join”. Under it “Your instances”, or “An instance you connect to will appear here.” An unknown address asks “Connect to {host}?” and “Only continue if you recognize this address.” No screenshot exists.
- **States**: checking the address; “Could not connect. Enter a complete HTTPS instance address, then try again.”; a bad invite: “Could not join. Paste a complete invite link, such as https://chat.example.com/i/code, then try again.”; opened from an invite link (for a person who is already signed in, see C4).
- **On a phone**: typing an address is slow and error-prone. An invite link should be the main road. On Android 17 an instance at home may need the local network permission first (A5).

#### A2. Sign in
- **Shows and does**: username and password, then a second factor. Every account has a second factor: a code from an authenticator app, or a passkey.
- **Desktop today**: dilla draws the fields itself, in a step card: “Sign in to {instance}”, “Use your Dilla username and password.” [S08], then “Enter your code”, “Six digits from your authenticator app.” [S09]. Other ways: “Sign in with a passkey”, “Use a backup code”, “Sign in with your identity provider”. Only the passkey and the identity provider open the browser: “Waiting for your passkey…”, “Finish signing in in your browser…”.
- **[recommended] for phones: the same split.**
  - *Username, password and code* are typed in the app. Why: the desktop does it, it works with every instance, and it needs no new web page. The system can fill in the password and the code.
  - *A passkey or an identity provider* opens the instance's own page in the system's sign-in sheet. Why: an iPhone app can only use passkeys itself for addresses fixed when the app was built, and dilla instances live at any address. An identity provider has its own page in any case.
- **The way back**: the page exists and today ends by sending the person back to the desktop app. It gets phone words, and then brings the dilla app forward by itself. Please design our screen before the sheet, the last page in the sheet, and the return.
- **States**: waiting for the sheet; the person closed the sheet; “That username and password did not work.”; “That code did not work. Sign in again with a fresh code.”; “Too many sign-in attempts. Try again in {seconds} s.”; “The connection dropped. Check it and try again.”
- **Second factor still missing** (an older account): sign-in stops at “Add a second factor”, “Your account needs a second factor before you can continue. {instance} asks every account for one.” It then goes on as steps 4 to 6 of A3.
- **Dead ends**, where trying again does not help. Each needs a way out:
  - “This account has no recovery data on {instance}. It was created before recovery existed, and its first device has not been online since. Open it there first.”
  - “That passkey belongs to another account.” and “{instance} does not know this passkey. It may belong to another account or another server.”
  - On an iPhone, an instance without a publicly trusted certificate cannot use the sheet, so no passkey there. Password and code still work. *No text today.*
- **On a phone**: the authenticator app is often on the same phone. Leaving to fetch the code and coming back must lose nothing.

#### A3. Create an account
- **[recommended]** In v1 (1.4). The order is the desktop's.
- **Shows and does**: join with an invite, choose a name and password, save the recovery key, add a second factor, save the backup codes.
- **Desktop today**: six steps, “New account · step {n} of {total}”:
  1. “Join with an invite”, “Paste the link someone sent you.” [S12]
  2. “Create your account”, with the hint “at least 12 characters” [S13]
  3. “Save your recovery key”, “Shown once. You need it to add another device.” Thirteen groups of four characters, “Print”, “Save as file”, and a tick box “I saved my recovery key somewhere safe” [S14]
  4. “Add a second factor”: “Authenticator app” or “Passkey” [S15]
  5. “Enter your code”, with a square code to scan and the “Setup key” beside it [S16]
  6. “You’re in”, “Your account is ready.”, ten backup codes and “I saved my backup codes somewhere safe” [S17]
- **Terms**: *nothing today.* Google Play wants a person to accept terms before they can post. It belongs to the **store version**. **[open]** Whose terms: the app's, the host's or both. Draw one step for it, before the account is made.
- **States**: “{instance} is not taking new accounts”; “This invite is expired, used up or unknown. Ask for a new one.”; “That username is taken. Try another.”; “Use at least 12 characters.”; the connection drops in the middle.
- **On a phone**: a phone cannot scan its own screen, so step 5 needs another way (open the authenticator app, or copy the key). Printing is rare; saving to files is not. **The recovery key gets no copy button, and the app never keeps it.** That is a fixed rule. The passkey hint “Touch ID, Windows Hello or a security key” is for computers; propose phone words.

#### A4. Welcome in
- **Shows and does**: the first look at the servers, or at nothing.
- **Desktop today**: “You are not in a server yet”, “Start a server and invite your friends, or join one with an invite someone sent you.”, buttons “Start a server” and “Join a server” [S07].
- **States**: old messages still on their way: “Restoring your history”, “{done} of {total}” [S18]; then “Your history is restored.” or “Some of your history couldn’t be restored.”
- **On a phone**: only “Join a server”, and the line from C4 about making one; both sentences above need new words, because they offer to start a server. Restoring may take minutes on a mobile network. Show it without blocking the app.

#### A5. Permission explainers
- **Shows and does**: one short screen or sheet before each system question. It says what the permission is for and what works without it.
- **Desktop today**: no screen. The system asks directly. On macOS the system's question carries “Dilla uses your microphone in encrypted calls.” and “Dilla uses your camera when you enable video in a call.”
- **Needed for**: notifications; microphone (the first time you join voice or answer a call); camera (taking a photo or video to send; scanning a code or sending video later); photos (saving; picking goes through the system and needs no question); local network (newer Android, for an instance at home).
- **Builders to confirm, Android only**: Bluetooth, for a headset in a call; full-screen calls, so that a ring can fill a locked screen. Draw both explainers; one may fall away.
- **States**: before asking; refused once; refused for good, with the way to the system's settings.
- **On a phone**: ask at the moment of use, never all at the start. Notifications are asked for when the first conversation is open, not before.

### B. Adding the phone to an account
#### B1. Type the recovery key
- **Shows and does**: a new device proves itself with the 52-character recovery key. Without it the phone cannot read anything.
- **Desktop today**: “Add this device”, “This device is new. Paste your recovery key to read your conversations here.”, a counter “{n} of 52 characters”, the button “Add device”, then “Adding this device to your account…” [S10]. The key is echoed below the field in groups of four.
- **States**: “A recovery key has 52 characters.”; “This is not the recovery key of this account. Check every character.”; “That looks like a backup code, not the recovery key. This step needs the 52-character recovery key you saved when you created the account.”; “This account already has as many devices as {instance} allows. Remove one in Settings on another device first.”; “Adding this device took longer than 5 minutes, so the sign-in ran out. Sign in again.”
- **On a phone**: this is the hardest moment in the app. **[recommended]** It is the way in for v1. Help with pasting, with filling from a password manager, with reading the key from paper through the system's text scanner, with groups of four, with seeing which group is wrong, and with leaving the app and coming back.

#### B2. Add the phone with a code (later)
- **What people expect**: a signed-in desktop shows a square code, the phone scans it, and the phone is added without typing.
- **What is on paper is different**: the **new** device shows the code and the signed-in one scans it. Both show the same digits to compare. **The recovery key is still typed, on the signed-in device**, because no device keeps the key that lets another one in.
- **Desktop today**: nothing. No app has either version.
- **[open]** Three points, none decided. (1) The direction: a desktop often has no camera, so the phone should scan. That is a change to how pairing works. (2) No typing: a signed-in device could then let others in by itself, so a stolen computer could too. That is a security decision. (3) When: **[recommended]** after v1.
- **States**: camera refused; code too old; digits do not match; the other device went offline; done.
- **On a phone**: design the recovery key (B1) as the whole way in. Draw the expected version here as one later screen, marked "later, not decided". Sign-in must not depend on it.

#### B3. Done
- **Desktop today**: “You’re in”, “This device is now one of your devices.”, “Open Dilla” [S11].
- **On a phone**: a good place to say that history is on its way (A4). The question about notifications waits for the first conversation (A5).

### C. Home and navigation
#### C1. Servers and channels
- **Shows and does**: which servers I am in, what is new in each, and the channels of one.
- **Desktop today**: a rail of server tiles at the left, with a tile for DMs and a tile for mentions on top [S02]. Beside it the channel list: the server's name in serif, “{n} online”, “{n} in voice”, categories that fold, channels, voice channels with their people under them [S03]. An unread channel is brighter and says “{n} new”; a mention is a yellow @ with a number [S40]. The AFK row is always last.
- **States**: “You are not in a server yet”; a server with one channel; a server with a hundred; a folded category with unread channels in it (they stay visible); a private channel; a channel in “slow mode”; you were removed: “You are no longer in {server}.” with “Dismiss” [S05].
- **On a phone**: rail and list do not fit beside a conversation. How they nest is Q2.

#### C2. Actions on a channel or a server
- **Shows and does**: “Mark as read”, “Mute”, how much to notify, “Pinned messages”, “Copy link”; for a server also leaving it.
- **Desktop today**: a right-click menu. The choice has four values: “Notify: default”, “Notify: all messages”, “Notify: mentions only”, “Notify: nothing”. The default is mentions for channels and everything for DMs. On a server: “Mute server” and the same choice.
- **Leaving a server, today**: a row in the server's settings, “Leave {server}”, “You can rejoin with a new invite.” Then “Leave {server}?”, “You leave every channel and call of {server}. To come back you need an invite.”, “Leave”. If it fails: “Could not leave ({code}). Try again.” The owner cannot: “You own {server}, so you cannot leave it. Hand it to another member or delete it.” In v1 a phone can neither hand a server over nor delete it, so tell the owner to do it in the desktop app.
- **States**: muted; a choice that differs from the server's; leaving: asked, under way, failed, refused to the owner.
- **On a phone**: long press, a sheet, or an info screen for the channel (Q12).

#### C3. Several instances
- **Shows and does**: a person may have accounts on more than one instance, and one app holds them all **[decided, 2026-11-05]**.
- **Desktop today**: **one window per instance.** Accounts and conversations never mix. There is no combined inbox and no switcher inside a window. Up to 32 instances. Only the number on the app icon adds them up.
- **States**: one instance (most people: hide all of this); several; one of them unreachable while others work; adding one; “Remove this instance?”
- **On a phone**: there are no windows, so the desktop gives no answer to how it looks. This is Q3. A notification must make clear which instance it is from, when there is more than one.

#### C4. Add or join a server
- **Shows and does**: “Add a server”, then “Join a server” or “New server” [S06].
- **An invite link opened while signed in, today**: the window of that instance comes forward with “Join a server” filled in, “A server invite, as a code or a link.”, and the person presses “Join”. The dialog does not say which server it is. For an instance the app does not know: “Connect to {host}?” (A1).
- **States**: “Joining…”; “This invite is expired, used up or unknown.”; “This server does not let your account join.” (also what a banned person sees); “This invite is for the instance, not for a server. Ask for a server invite.”; “That is not an invite code.”; “Could not join ({code}). Try again.”; already a member (today the server simply opens); signed out of that instance; several instances.
- **On a phone**: joining by an invite link is in v1, for a new account (A3) and for one that exists. **[recommended]** Creating a server is not in v1: a server is created and administered in the desktop app, and the phone joins by invite. So there is no “New server” here. Where a person would look for it, one quiet line says that a new server is made in the desktop app. *No text today.*

### D. A channel
#### D1. The conversation
- **Shows and does**: read messages, oldest at the top, newest by the thumb.
- **Desktop today** [S01]: header with name, “Threads” and the number of members. Messages from one person within 7 minutes are grouped. Lines for “today” and “yesterday”, and “New messages” [S24]. On scrolling up: “viewing older messages” and “jump to present”; on opening: “Jump to first unread”. Older messages come with a button, “Load earlier”, 100 at a time.
- **States**: start of a channel, “Welcome to #{channel}”; “loading messages…”; “waiting for the connection…”, the only thing a server channel shows after a start without a connection. That is the rule (4.1); “nothing here yet.”; on a new device “nothing here yet. Messages sent before this device joined are not shown.”
- **On a phone**: loading older messages should follow the finger, not a button. Opening from a notification must land on that message (I3).

#### D2. States of a message
| State | Desktop today |
|---|---|
| On its way | “sending…” |
| Failed | “not sent”, with “retry” and “discard” |
| Changed | “edited”, “pinned” |
| Gone | “message deleted” |
| Mentions you | Yellow tint and bar, your name as a yellow chip |
| Reply | The message it answers above it, in one line. “the original message was deleted” if gone |
| Cannot be opened | “This message could not be read on this device.” |
| From a blocked person | “Blocked message — show” |
| Shared by a member with a newcomer | “Shared by {name}”; “Some earlier messages weren’t shared”; “Getting earlier messages…” [S25] |
| Spoiler | A bar over the words; click to show [S32] |
| Restored from the person's own backup | No visible mark. Only screen readers hear “From your archive” |

A message written offline waits and is sent when the connection returns. The only sign is “sending…”. On a phone this happens daily, so consider a clearer waiting state.

#### D3. Actions on a message
- **Shows and does**: react, reply, reply in thread, copy text, mark unread, pin; on your own: edit, delete; on others: **report** (H2).
- **Desktop today**: four buttons on hover [S19] and a right-click menu [S20]. Deleting asks “Delete this message?”, “It is removed for everyone in this conversation, with its reactions and files. Copies someone already saved stay with them. This cannot be undone.”
- **Missing today**: report. It is in no menu.
- **States**: your own message; someone else's; a message not yet sent; a reader who may not write or react; text selected.
- **On a phone**: reply and react are the two that must be quick. Which gesture does what is Q12.

#### D4. Reactions
- **Desktop today**: chips with a count under the message. Hover shows “{who} reacted with {emoji}” [S26].
- **States**: one; twenty different; an emoji of the server's own; yours.
- **On a phone**: hover is gone. Find a way to see who reacted.

#### D5. Pictures, video, sound and files
- **Desktop today**: pictures in a grid, other files as cards with name, size and save [S28]. A viewer with “Save”, “Close”, “Previous image”, “Next image” [S29]. Sound and video play in place [S30].
- **States**: blurred preview, then sharp; loading; “This file is no longer available.”; “Dilla cannot play this file.”; “too large to open here”.
- **On a phone**: pinch to zoom, swipe between pictures, save to photos, share to another app, and **report** (H2; *nothing today*). On mobile data, a picture over 10 MB should not load by itself; the desktop also stops there.

#### D6. Link previews
- **Desktop today**: a card with site, title, text and picture [S31]. The **sender's** device fetches it, and it travels inside the encrypted message. It is off until the person turns it on: “Show a preview of links you write. Dilla opens the page from this device, so the site sees your IP address. Nobody else fetches it.”
- **States**: being fetched while writing; “Remove preview”; a card without a picture; a very long title.
- **On a phone**: reading previews costs nothing in privacy. The switch is only about links you write.

#### D7. Pinned messages
- **Desktop today**: a dialog, “Pinned in #{channel}”, with “Go to message” and “Unpin” [S23]. Empty: “Nothing is pinned here yet.”
- **On a phone**: reading pins is enough for v1.

### E. Writing
#### E1. The message field
- **Shows and does**: write, attach, add an emoji, send.
- **Desktop today**: a prompt sign, the words “Message” and the channel's name, a send button; under it attach, emoji, GIF and code block. Return sends; Shift and Return makes a new line. Drafts are kept per channel on the device.
- **States**:
  - Replying: “Replying to {name}” with a way to cancel
  - Editing: today inside the message, with “escape to cancel · enter to save” [S21]
  - Long: near the limit, “{n} left”, then “{n} bytes over the limit”. The limit is about 4,000 letters, fewer with emoji; "bytes" says nothing to a reader, so propose better
  - Slow mode: “Slow mode is on. You can send again in {time}.”
  - Not allowed: “Only some people can post in #{name}.” or “You cannot send messages in #{name}.”
  - Timed out: “You cannot post messages in this community until {time}.”
  - Paused for safety: “{name}’s safety number changed. Compare before sending.” [S38]
  - Someone else writes: “{name} is typing…”, “Several people are typing…”
- **On a phone**: Return makes a new line on most phone keyboards, so send needs its own button. Say what stays visible with the keyboard open. Commands that start with `/` exist on the desktop [S34]; they may work by typing, without their own design in v1.

#### E2. Mentions, channels and emoji while typing
- **Desktop today**: typing `@` lists people [S22]; the list also offers “everyone in this channel”. `#` lists channels, `:` lists emoji. The full picker has search, skin tones, recent and the server's own emoji [S27].
- **On a phone**: the list sits between the text and the keyboard and must not hide the text. The system keyboard has emoji already; the picker is needed for the server's own.

#### E3. Sending photos and files
- **Shows and does**: pick from photos, take a photo, pick a file.
- **Desktop today**: “Attach files (25 MB each)”, at most 10 in a message. “Files over 25 MB can’t be sent”; “A message carries at most 10 files.”; “Waiting for uploads to finish”. A file's card says “reading”, “preparing”, “uploading”, then its size. A picture's card has no words, only a thin line that fills in four steps, red when it failed; only a file's card then says why, with “failed ({code})” or “Over 25 MB”.
- **States**: one photo; ten; one too large; one failed, with a way to remove it; camera refused; upload paused because the app went to the background; no connection.
- **On a phone**: photos and videos are often over 25 MB. The app must say so before a long wait, and offer something: a smaller version, or a clear no. **[open]** Whether photos are made smaller by default (7.3). The place where a photo was taken, and other hidden details, are always removed before sending **[recommended]**. No switch and no question. If you want to say it where a photo is picked, one quiet line is enough.

#### E4. Sharing into dilla from another app (not in v1)
- **The first follow-up after v1. Draw it last, if at all.** Nothing in v1 may depend on it.
- **Desktop today**: nothing.
- **Shows and does**: choose where to send (recent DMs and channels, search), add a line of text, send.
- **States**: not signed in; the phone has not been unlocked since it was restarted; offline; several instances.

### F. A thread
- **Shows and does**: replies to one message, apart from the channel.
- **Desktop today**: a pane at the right, titled “Thread”, with the first message, “{count} replies”, and a field “Reply in thread” [S33]. That field has no attach or emoji button, but typing `@` and `/` works in it. “No replies yet.” A list of threads is behind “Threads” in the header; empty: “No threads yet”, “Reply to a message in a thread and it shows up here.”
- **States**: “The message that started this thread cannot be shown here.”
- **On a phone**: a pushed screen or a tall sheet. The October design used a sheet. Say how a person sees which channel they are in and gets back to the message.

### G. Direct messages, activity and search
#### G1. The DM list
- **Desktop today**: “Direct messages”, “{n} online”, “{n} conversations”; rows with avatar, name, a second line, a blue dot for unread and a count for mentions [S36]. The second line is the person's status text, or their @handle if they have none; for a group, its members' names. **The last message is not shown.** Empty: “No direct messages yet”; beside it “Pick a conversation or start one”, “Direct messages stay between you and the people in them.”
- **States**: one-to-one; group; muted; a call going on in it; a blocked person (their DM leaves the list).
- **On a phone**: people expect the last line and its time in this list. The phone holds the messages, so it can show them. That is a new row; please draw it.

#### G2. Start a DM
- **Desktop today**: “Message someone”, “Pick a member of this server.”, tick several and “Start group” [S35]. “A group holds up to {max} people, you included.” A group's members are fixed once it is made. With nobody to write to: “No one else is in this server yet. Invite people first, then message them here.”
- **On a phone**: you can only write to people you share a server with. There is no friends list.

#### G3. A DM
- **Desktop today**: as a channel, with the person's name, handle and status in the header [S37]. “This is the start of your conversation.” **The header has no call button**; a call is started from a right-click menu in the list, or with a key.
- **On a phone**: calling must be visible in the conversation. A GIF button exists here today, behind a notice that searches are not end-to-end encrypted; GIFs are not in the list for v1, as recommended.
- **A switch in the conversation, today** under the DM list: “Share this conversation’s history with people added later”, “History is shared only if everyone here turns this on.” On a phone it belongs in the conversation's info. States: off; on for you but not for everyone; on for everyone.

#### G4. Activity
- **Desktop today**: a list titled “Activity” with **mentions only**: who, where and “mentioned you: {text}”, a dot when unread, “Show older mentions” [S39]. Empty: “Nothing new. Mentions and direct messages show up here.” That sentence promises more than the list holds: unread DMs are not in it unless they mention you.
- **States**: a mention in a channel you can no longer see; a deleted message; “Direct message” as the place.
- **On a phone**: the October design had one list with mentions, unread DMs, channels with something new, and reminders. **[open]** What goes in (Q4). While it loads the desktop says nothing; draw that state.

#### G5. Search
- **Desktop today**: one field for all, “Search channels, people and messages” [S42]. Groups “Channels”, “People”, “Settings”, “Messages”, “Actions”. Messages are searched from two characters. “Searches messages held on this device”. *Why:* the host cannot read messages, so it cannot search them.
- **States**: “Searching your messages”; “Nothing on this device matches “{query}”.”; “That message is no longer available”; a new phone with little history, where a search misses what the desktop would find.
- **On a phone**: search inside one channel is done today with a key, or by typing `in:#channel`. Neither fits thumbs; propose a filter. A single DM cannot be searched alone today.

### H. People, blocking and reporting
#### H1. Members and profile
- **Desktop today**: the list groups people by role, then online, offline and bots [S43]. “Loading members…”. A press opens the profile card: picture, name, handle, status, bio, roles; “Message” and small icons for comparing safety numbers and for “Block” [S44]. States of a person: “online”, “idle”, “do not disturb”, “offline”; you can also choose “invisible”.
- **Your own status, today**: a menu on your panel at the bottom of the sidebar, with those four choices and the current one ticked. If it fails: “Could not change your status. Try again.” On a phone it needs a home and a small sheet; say there what “do not disturb” does: no notification reaches the phone, **and no call rings** (I2).
- **States**: yourself; a bot; the server's owner (a crown); no bio; ten roles; blocked; a person who left.
- **On a phone**: a list screen and a profile sheet. Add **Report**, **Call** and mute. **Report from a profile**: the host accepts only messages today, so this entry can only lead to choosing one of the person's messages. **[open]** Whether a person can be reported (7.3).

#### H2. Report
- **Store rule: must exist, and be reachable from every message and every picture.**
- **Desktop today**: nothing. The host can already receive a report. Another handoff covers it for the desktop and is waiting for its design.
- **What a report is today**: the one message as sent, with its files' names, small previews and the keys that open them. Your name and the time go with it. It carries **no reason and no note**, and no other message. Only the people who run the instance read it; the moderators of the server do not. The reported person is not told, but if they help run the instance they can see it, and who sent it.
- **A limit that needs words, in DMs and groups only**: there the host accepts a report only while it still holds the message. That is about a minute when everyone in it is online, and at most 30 days. The app finds out only when it asks. **So in a DM a refusal is common**, and it needs a next step, such as “Block”. In a server channel an old message can be reported.
- **States**: explain what is sent, and that this one message leaves the encryption by your choice; sending; sent; this message can no longer be reported (DMs and groups only); the message was deleted in the meantime, so there is nothing left to send; refused for another reason; offline.
- **On a phone**: offer “Block” in the same place. Only sending a report is on the phone. Reports are read on the desktop, by the people who run the instance; draw no list of reports. Where they are read, and whether a server's moderators may read them too, are open questions of the desktop's own moderation handoff, and may change the sentence about who reads a report.

#### H3. Block
- **Desktop today**: “Block” in a person's profile and menu, not in a message's menu. No question is asked first. “{name} is blocked.” Their messages fold to “Blocked message — show”. In Settings: “Blocked people can’t ring you, and their messages don’t notify you or count as unread. They are not told. This list is kept on this device only.” [S45], or “You haven’t blocked anyone.”
- **Unblocking today**: “Unblock” in the same places and in the list in Settings, no question asked, “{name} is unblocked.” Their DM comes back. If the list cannot be read: “This device could not read your blocked list, so no blocks apply right now. Restart Dilla to read it again.”
- **Two things to know**: a blocked person is still heard in a voice channel until you mute them for yourself. And the last sentence of that text is out of date: with sync on, blocks follow you to your other devices.
- **On a phone**: reachable from a message, a profile, a DM and an incoming call. On an iPhone a blocked person's DM may still cause a notification without names at first (I1), so do not promise silence there.

#### H4. Contact the host
- **Store rule: there must be a way to reach the people responsible.**
- **Desktop today**: nothing, and the instance has no field where a host could put an address. Several errors say to ask the host, and none says how.
- **Needed**, for the store version: one row in About or in the instance's details, and a state for a host who has given no contact.

### I. Notifications
#### I1. A notification
- **[decided, November]** A phone notification says **who and where, never the text of the message**. *Why:* it lies open on a locked screen, and the phone cannot always read the message in time. What passes Apple's or Google's service is encrypted, so they see neither the name nor the place.
- **Desktop today is different**: it shows the sender, the channel as “#{channel} · {server}”, and up to 200 characters of the message.
- **An iPhone needs Apple's permission to hide a notification.** It is not there yet, and may take weeks or be refused. Until it is given:
  - *Channels do not notify on a closed iPhone.* They notify for mentions only, unless changed, and the host cannot know who is mentioned. The phone would have to look, and hide the rest. So **an @mention in a channel may not reach a closed iPhone**. **[recommended]** iPhones notify for DMs and calls only.
  - *A DM that should be silent still shows*, because you muted it or blocked the person. **[recommended]** It then says "New message", without a name or a place. The owner has yet to confirm this (7.3). *No text today.* The same words serve later, for a channel message the phone could not read in time.
- **So please draw a notice for iPhone** that says so: "a mention in a channel may not reach this phone while dilla is closed", in your words. Show it once after notifications are allowed, and as a line in the settings (I2). *No text today.* Draw channel and mention notifications for Android first; the iPhone may get them later.
- **Needed drawings**: a DM; "New message" without names (iPhone); a message and a mention in a channel; several from one place, grouped; a missed call; after a restart, before the first unlock, when the phone cannot know who it was (a neutral text, *no text today*; the working words are "New activity"); two instances.
- **On a phone**: the system draws the notification. You choose the icon, the title, one line, the grouping and the actions. An answer from the notification itself is possible in principle; **[open]** (7.3). 
- **A phone does not notify for everything. Do not promise it.** While the person is active on another device, and for up to ten minutes after, a message sends no notification to the phone, and none comes later either. The phone shows it when opened. Calls still ring. Under “do not disturb” nothing comes, calls included. A notification read elsewhere goes away only when the app is opened.

#### I2. Notification settings
- **Desktop today** [S41]: per server “Notify me for”: “All”, “Mentions” or “Nothing” (channels start at mentions, DMs at everything); “@everyone and @here”; “Desktop notifications” with the hint “Only while Dilla is running”. Per channel in its menu, and “Mute”. Status “do not disturb” stops notifications and the ring sound; a call still shows its banner in an open window. When refused: “Blocked by the system. Allow notifications for Dilla in the system settings.”
- **On a phone**: sounds, badges and priority are partly set in the system. Link there; do not copy it. On Android without Google's services, notifications may need a permanent notice or a battery exception; that needs an honest explainer.
- **Do not disturb on a phone**: no notification at all, **calls included**. It is one status for the whole account, so setting it on the desktop silences the phone too. Show on this page when it is on, and how to end it.
- **Must**: the app works without notifications.

#### I3. After the tap, and while the app is open
- **Tapped, today**: the window comes forward and opens the conversation. If the target is gone it says nothing of its own; search has the only words for it, “That message is no longer available”.
- **States**: the message was deleted; you lost the channel, or were removed from the server; that instance is signed out (4.4) or needs an update (4.3); not connected yet, so the message has not arrived.
- **A message elsewhere while dilla is open, today**: the same system notification, unless that conversation is on screen. On a phone choose between a small line at the top, only a mark on the tab, or nothing. It must never cover the message field.

### J. Voice channels
#### J1. Before joining
- **Desktop today**: **one click opens the channel, and does not join.** It shows who is there: “Nobody is here yet”, “{name} is here” or “{names} are here”, and a green “Join voice” [S48]. A double-click, or a small phone sign on the row, joins at once.
- **States**: empty; full: “This voice is full.”; gone: “That voice channel is gone, or you can no longer see it.”; held back: “{name}’s safety number changed. Compare safety numbers in Privacy before joining.” [S53]; a device that fails the check: “A device in this voice failed the identity check. Joining is paused until it is removed.”; failed: “Could not join voice. Try again.”; already in a call elsewhere.
- **Some mobile networks block calls.** Whether a call then gets through depends on how the instance is set up. The app must say so plainly, not only "try again". *No text today.*
- **On a phone**: keep the two steps. Joining by accident opens a microphone. The microphone question comes here the first time.

#### J2. In the channel
- **Shows and does**: who is there, who speaks, mute, deafen, audio route, leave.
- **Desktop today**: a stage of tiles [S50] [S51], a bar with “Mute”, “Deafen”, “Camera”, “Share”, “Leave” [S49], and a panel in the sidebar that stays with you: “Connecting…”, “Voice connected”, “Weak connection”, “Bad connection”, “Call paused” [S52]. A speaking person has a green ring. Words on a tile: “connecting”, “not heard yet”, “unverified stream”.
- **A person's menu in a call**: “User volume” from 0 to 200 %, “Mute for me”, “Profile”, “Message”, “Block”.
- **States**:
  - One, two, five and twenty people
  - Muted; deafened
  - **Muted or deafened by a moderator**: “Muted by a moderator”, “Deafened by a moderator”. The words replace the button's own, and pressing it only says them again. Others see a small lock by the name
  - No microphone: “No microphone found. You can listen.” or “The microphone could not be connected. You can listen.”
  - “The microphone is blocked. You can listen; allow Dilla to use the microphone in the system settings to talk.”
  - Paused: “{name}’s safety number changed, so this call is paused for you: nothing you say is sent and nothing is played. Compare safety numbers in Privacy to continue, or wait until {name} leaves.”
  - A device not checked yet: “A device in this call could not be checked yet, so this call is paused for you: nothing you say is sent and nothing is played. It continues once the check is done.”
  - Moved by a moderator: “A moderator moved you to {room}.” Disconnected by one: “A moderator disconnected you.” Removed from the server: “You are no longer in {server}.”
  - Taken over: “Voice moved to your other device.” Away: “You went AFK on another device.”
  - Reconnecting after a tunnel or a change from Wi-Fi to mobile data. Only a screen reader is told today: “Rejoining {where}. This can take up to 30 seconds.”
  - Interrupted by an ordinary phone call
  - **Lost for good, or the call was closed: the desktop says nothing.** The panel goes and a sound plays. Texts exist but are undrawn. Please design these two, and phone versions of the moderator's
- **On a phone**: Camera comes later; leave room for it. Share and soundboard are not in v1, as recommended. Add the audio route. Phones are never moved to AFK: “After {minutes} minutes without transmitting in voice, a computer is moved here. Phones are never moved.” [S54]

#### J3. While doing something else
- **Shows and does**: the call goes on while you read, while you use another app and while the phone is locked.
- **Desktop today**: the panel stays in the sidebar on every screen; a settings page shows “Return to call”.
- **Needed**: something small inside the app (Q5); the ongoing notification on Android with mute and leave; what a locked iPhone shows (**[recommended]** a voice channel does not use the system's call screen there, so how to mute on a locked iPhone is a question for you); how it looks with the keyboard open.
- **On a phone**: the system shows its own sign that the microphone is on. Do not fight it.

### K. DM calls
#### K1. An incoming call
- **[recommended], and so today**: only DM calls ring. **Voice channels never ring.** *Why:* on an iPhone the platform leaves no choice. Every call wake-up must show a call screen at once, or the system stops delivering them, so only a real call may use it. On Android it is dilla's own choice, to keep both the same.
- **[recommended]** iPhone uses the system's own call screen, and dilla's calls stay out of the phone's own list of calls. Android uses the system's call notification and a full-screen call.
- **Desktop today**: a banner, “{name} is calling”, with “answer” and “decline” [S55]. A ring lasts 30 seconds. If you are in another call: “{name} is calling. Answering leaves {where}.”
- **States**: phone locked; phone in use; dilla open; already in a voice channel; already in an ordinary phone call; the caller gives up; answered on the desktop; a group call; a muted DM (today a banner without sound).
- **Do not disturb silences rings too.** A closed phone does not ring and shows nothing. With dilla open, today's desktop shows the banner without a sound; do the same. For what is left afterwards, see K4.
- **Harder states.** On an iPhone the call screen has already appeared when the app finds these out, so each needs an ending:
  - The microphone was never allowed, or is refused, and the phone is locked. The question cannot be asked there; say what the caller hears and what you see
  - The caller's safety number changed. The desktop drops the ring and says nothing
  - The instance needs an update (4.3) or you are signed out of it (4.4)
  - No connection: it stops by itself after 30 seconds
  - The caller is blocked. It must end at once; it may flash for a moment
- **On a phone**: the system draws most of it (Q14). Today a ring reaches only a device where dilla is running, so all of this is new.

#### K2. Calling
- **Desktop today**: “ringing {names}”, “{name} declined.”, “No answer.”, “{names} not rung: called too recently.” (one person can ring another once in 15 seconds). There is no ringing tone for the caller.
- **States**: ringing; declined; no answer; not rung; the other person's device is offline.
- **On a phone**: starting a call needs a visible button (G3).

#### K3. In a DM call
- **Desktop today**: tiles sit above the conversation, and the text stays usable below. No screenshot exists.
- **On a phone**: one-to-one is mostly a held-to-the-ear call: the screen goes dark by the cheek and the controls must be findable without looking. Show how a person gets from the call to the text and back.

#### K4. After
- **Missed calls: nothing today.** The desktop leaves no trace of a call nobody answered. A phone needs one: a notification, and perhaps a line in the DM. **[open]** Whether the DM keeps a line for each call (7.3). Under “do not disturb” a closed phone is told nothing, and today nothing keeps the call for later; only such a line could.

### L. Watching a share or a camera
- **Shows and does**: see a friend's screen in a voice channel or DM call. Mostly games and mostly wide pictures.
- **Desktop today**: the share takes the stage, others in a strip below; “{name} · screen”, a LIVE tag, the quality such as 1080p60, and an eye with the number watching [S56]. “Grid” and full screen. Its sound has its own “Stream volume”. A crossed-out speaker means the share has no sound.
- **States**: starting; a poor connection; lower quality than sent; no sound; the sharer stopped; two shares at once; a camera held upright.
- **On a phone**: upright, a wide picture is a thin band; turned, it fills the screen. Design both, with controls that hide. People will want to zoom to read text. Mobile data matters: **[open]** whether video starts by itself on mobile data (7.3). Picture in picture is Q6.

### M. Settings
- **Desktop today**: a full-window page with a list at the left: “Account”, “App”, “Privacy & safety” and “Support”, plus “Search settings”. Choices save at once with a quiet “Saved”; text fields wait for a Save.
- **On a phone**: a list that leads to pages. “Keyboard” falls away.

| Page | Desktop today | On a phone |
|---|---|---|
| Profile | Picture, “Display name”, “Status message”, “Bio”; “Name, status and bio are stored readable by the host, unlike messages.” [S57] | Same. Picture from photos or camera |
| Sign-in | “Password”, “Second factors”, “Backup codes” with “{count} of 10 left” [S58]. The pages behind it are below | Same. A passkey opens the system sheet (A2) |
| Devices & sync | “This device”, “Other devices”, “Rename”, “Remove”; “Removing a device signs it out everywhere and needs your recovery key.” “Sync” and “History backup” [S59] [S60] | Same |
| Sign out | Needs the recovery key: “This device is removed from your account and its data here is cleared. You can sign in again later with your password and recovery key. Enter the key to confirm.” [S61] | Same rule. Typing 52 characters to leave is hard; say how you would ease it |
| **Delete account** | **Nothing, no text.** The instance can already do it when the person asks for it themselves, just after signing in; no app or page offers it. The username stays taken. What becomes of a server the person owns is not settled: the code that deletes an account does nothing about it | Two screens, for two versions. **v1**: a row "Delete account" that says what goes and what stays, then opens the instance's own page, where it is done; and the return to an app that is signed out. That page has to be built. **Store version** (store rule): the whole flow in the app: explain, confirm who it is, done; and "you own a server" (hand it over first, or refused: **builders to say**) |
| Notifications | I2 | I2 |
| Voice & audio | Devices, volumes, “Microphone test”, “Input mode”, “Noise suppression”, “Call sounds”, “Ring for calls” [S62] | Fewer: noise suppression, sounds, ring. The system picks the microphone |
| Appearance | “Density”; “Animations” with “Match system”, “Reduce”, “Full” (no current screenshot) | Theme only if there is one. Text size comes from the system |
| Privacy | “Blocked people”, link previews, GIFs in DMs [S45] | Same |
| Safety numbers | “Verified” or “Not compared yet” per person, “Compare” [S46] [S47] | Same, with scanning (4.6) |
| About & updates | Version, updates | Version, the instance and its host's contact (H4), licences. The store does updates |
| Storage | Only the backup on the instance, once it is full: “{used} of {quota} used”. Nothing about this device | **New page**: how much dilla uses on the phone, and freeing it (4.7) |
| Diagnostics | Connection and error codes to copy [S63] | Same, small |

**Pages behind these, today:**
- **Confirm it is you**, before any change to sign-in: “Confirm it is you”, “Type your password to change how you sign in.”, or a code or passkey. “That password did not work.”; “That took too long. Confirm it is you again.”
- **Change password**: “Change your password”, “Current password”, “New password”, “New password again”, “Signing in on a new device will ask for the new password. Devices that are already set up do not ask again.” Then “Password changed.” Errors: “The two passwords do not match.”, “Use at least 12 characters.” An account without one: “Set a password”.
- **Second factors**: “Add authenticator app” and “Add passkey”, as in A3. Removing asks “Remove the authenticator app?” or “Remove {name}?”, “You can no longer sign in on a new device with it. Devices that are already set up keep working.” The last one stays: “This is your only second factor. Add another one before you remove it.”
- **Backup codes**: “Make new backup codes?”, “Your old backup codes stop working at once.”, then “Your new backup codes”. When none are left: “No backup codes left. Make new ones so you are not locked out.”
- **Rename a device**: “Device name”, with “The server can read this, like your display name.” and a Save button.

Your status is not in Settings; see H1.

### N. Errors and system screens
- **Starting**: “Starting Dilla”. Then “Dilla could not start”, with a code, “Reload”, and a way to another instance.
- **This phone was removed**: see 4.4.
- **Saved data cannot be opened**: “This device can no longer open its saved data”, with “Reset this device”. On a phone it might also follow moving to a new phone from a backup; nobody has tested that.
- **App older than its data**: “This version of Dilla is too old for the data saved on this device”. The text under it names two version numbers, and today both always read 0. Do not copy that line.
- **An action failed**: “That did not work ({code}). Try again.” and “Couldn’t reach the server. Try again.”

## 4. States shared by many screens
Draw each once, as a pattern, and show it on one or two screens.

### 4.1 Offline and reconnecting
Today: a line at the top, “Offline. Reconnecting…” or “Connecting to {node}…” [S04]. You can write; it is sent later. What can be **read** differs:
- **DMs** stay readable, always.
- **A server channel** that was on screen stays readable too. But when the app **starts** without a connection, server channels show “waiting for the connection…” and no messages. *Why:* the app first asks whether a moderator removed any of them, so that nobody sees a removed message again. With a connection it takes a second or two.

Phones start apps afresh many times a day, often without a network, so **draw that state**: a channel you know, with nothing in it yet; the same when the connection is slow; and the moment the messages come in. **This is the rule**, the owner's "privacy first" decision for the desktop carried over to phones: a removed message never comes back. The owner may still change it (7.3); keeping it is **[recommended]**. The other way would show what the phone holds and take removed messages away once connected. Design for the rule.
On a phone this is an everyday event, not an alarm. A lift or a tunnel must not make the screen jump.

### 4.2 Catching up
A phone that was asleep fetches what it missed when it is opened, conversation by conversation. This can take some seconds.
*No text today.* Show that the list is not yet up to date without blocking it.
A phone unused for 90 days is taken out of its conversations by the host. It stays on the account and rejoins by itself when it is opened. Nobody has to add it again. Messages from more than 30 days back come only from the person's own backup, if there is one; say so where they are missing.

### 4.3 The two version messages
App and instance must speak the same version. There is no overlap today, and the version changed several times this autumn. People **will** see these.

- App too old: “This server needs a newer client. Update the app.” or “Update Dilla to continue” with “Update”. On a phone: a button to the store. The update may not be in the store yet. The desktop has words for that: “No update is ready for this app yet. Try again later.”
- Instance too old: “This server needs an update before this app can connect. Ask its admin.” The person can do nothing but wait or tell the host.

With several instances, one may be blocked while the others work. DMs should stay readable. Server channels cannot be checked for removed messages then, so by the rule in 4.1 they show the waiting state after a start. There, say that the update is what they wait for.

### 4.4 Signed out from elsewhere
Today: “This device was signed out”, “Your account no longer accepts this device. Ask the host if you did not expect this. To start over here, forget this device.”, with “Forget this device”.

### 4.5 No permission in the system
Refused notifications, microphone, camera or photos: say what still works, and offer the way to the system's settings.
Today: texts for notifications (I2) and the microphone (J2). *No text today* for the camera, for photos, or for the local network.

### 4.6 Trust: when something about a person's keys changed
Normally nothing is shown. Three levels exist:

1. **Quiet.** Settings lists people as “Verified”, “Not compared yet” or “Safety number changed” [S46].
2. **Compare.** A dialog with 12 blocks of five digits, “Copy number”, “Show QR code”, a tick box “Yes, all 12 blocks match”, then “Mark as verified” [S47]. The desktop shows a square code and **nothing can scan it**. A phone has a camera: two people side by side could scan. **[open]** Whether scanning is in v1 (7.3).
3. **Stop.** “{name}’s safety number changed. Compare before sending.” at the top of the DM; sending is paused until you compare [S38]. In voice, joining or hearing is paused (J1, J2). About your own account: “A device that is not on your device list is using your account in some conversations. Sending is paused there. Remove it in Devices.” or “A device using your account under a different identity is in some of your conversations. Sending is paused there. Open Devices and remove any device you don’t recognise.”, both with “Open devices”. And one with **nothing to compare**: “This contact’s safety number changed, but no device list shows the new key, so there is nothing to compare yet. Sending is paused where their changed device is a member until it’s removed.” Draw all of these.

Two honest gaps: the words “First seen here — not verified” are undrawn. So is the warning that the account's stored recovery data is wrong: the recovery key then fails, and nothing says why.
A new phone does not cause this: signing in with the recovery key keeps the same identity. No step in the app gives a person a new one. So treat it as a warning, not as routine. The words should say what to do, compare in person or in another way you trust, without accusing the friend.

### 4.7 Low storage
*Nothing today.* The desktop has no screen for a full disk. A phone needs: saving failed; how much dilla uses, by instance; what can be freed, and what freeing it costs (old files are fetched again, old messages may not come back).

### 4.8 The keyboard is open
The message field sits on the keyboard. The bottom navigation goes away. Show it with a reply, a mention list and three attachments, on the smallest phone you support.

### 4.9 Turned sideways
Needed for watching and for pictures. **[recommended]** Everything else may stay upright, but must not break on a phone held sideways or a small split window on Android.

### 4.10 Large text
iPhone and Android let people enlarge text, some to more than double. Show the channel list, a conversation, the call screen and a settings page at the largest size. Rows grow; names wrap or shorten; buttons never lose their words. The desktop follows no system text size.

### 4.11 Dark and light
Today dark only (2.1, Q11). The system's own parts (sheets, pickers, notifications) follow the phone, so a dark app will meet light sheets.

### 4.12 Reduced motion
Today: “Match system”, “Reduce” or “Full”. Give each new movement its still version.

### 4.13 Screen readers
The desktop gives every control a role and a name, marks headings, and speaks changes: “Connecting to {where}.”, “Voice connected.”, “Microphone muted.”, “You left {where}.” Keys can be read aloud group by group (“Read the recovery key aloud”).
On a phone: give the reading order of a message, one action list per message instead of hidden gestures, and what is spoken when a person joins or a call drops. Every gesture needs a visible or spoken twin.

### 4.14 Increased contrast
iPhone and Android each have a system setting for more contrast. **The phone apps follow it from the first version**, with no switch of their own. Today the desktop has nothing: one set of colours, and it does not read the system's setting.
Say what changes when it is on. A start:
- Text 3 and Text 4 step up to Text 2 or brighter, the time beside a message included.
- Borders of controls, cards and fields reach at least 3:1. Hairlines between panes become visible lines.
- The soft tints (a mention, a selected row, a warning) get an edge or a mark, so that they do not hang on a faint colour.
- Text over a picture or a video gets a solid ground.

Colours keep their jobs. Show a conversation with a mention, a selected row and the message field.

## 5. Platform rules, in plain words
### 5.1 Rules that shape screens
| # | Rule | Why | Weight |
|---|---|---|---|
| R1 | On an iPhone, a **passkey** for an instance is used in the system's sign-in sheet | The app itself can only use passkeys for addresses fixed when it was built. Password and code need no sheet (A2) | Must |
| R2 | An iPhone wake-up for a call always shows a call screen, at once | Apple stops delivering them otherwise | Must |
| R3 | So voice channels never ring, and in v1 they send no notification at all | A ring there would show a call screen for every person who joins | iPhone: must not ring. The rest as recommended |
| R4 | The app is fully usable without notifications | Apple does not allow making them a condition | Must |
| R5 | Notifications carry nothing private | Same rule, and dilla's own promise | Must |
| R6 | An iPhone has about 30 seconds and little memory to prepare a notification, and may hide one only with Apple's permission | Sometimes it can only show a neutral text. Until the permission is given, channels stay silent on a closed iPhone, so a mention may not arrive, and a DM that should be hidden shows as "New message" without names (I1) | Must |
| R7 | After a restart, before the first unlock, nothing saved can be read | The phone's storage is still locked. Notifications are neutral ("New activity") | Must |
| R8 | Report and block are reachable from what people post | Both stores demand it for apps with content from users | Must |
| R8b | There is a way to filter or hide such content, and a published contact | Apple demands it | Must, for the store version on iPhone |
| R8c | A person accepts terms before posting | Google Play demands it (A3) | Must, for the store version on Google Play |
| R9 | The account can be deleted inside the app. For Google Play also from a web page | Both stores demand it | Must, for the store version. Until then the app opens the instance's page (M) |
| R10 | On Android, a call must begin while the app is on screen, or from the call notification | Android does not let an app open the microphone from the background | Must |
| R11 | On Android, a call in progress has a permanent notification | It is how the microphone stays on | Must; builders to confirm the details |
| R12 | Android asks for screen capture each time, in its own dialog | The system's rule. It matters when sharing arrives | Must, later |
| R13 | iPhones older than iOS 27 need a system sheet to share the whole screen | The app alone cannot see other apps there | Must, later |
| R14 | An app built for Android 17 must ask before it may reach the home network. Older builds need not | An instance at home cannot be reached without it | Must, from that build on |
| R15 | An Android phone without Google's services needs another push app, a permanent notice or a battery exception to get messages | The system puts apps to sleep. Google Play limits who may ask for the exception, so only outside that store | Must, if such phones are supported **[open]** |

### 5.2 Habits of each platform
These are conventions, from general knowledge. **The builders check them** before the design is final.

| Topic | iPhone | Android | Weight |
|---|---|---|---|
| Back | Swipe from the left edge; a back button at the top left | The system's back gesture from either edge, with a preview of where it leads | Should |
| Edges | Keep clear of the island, the round corners and the home bar | Draw behind the status and navigation bars | Should |
| Finger size | 44 × 44 pt | 48 × 48 dp | Must, by dilla's own rule |
| Sheets | Detents: half and full height, pulled down to close | Bottom sheet; back closes it | Should |
| Long press | Preview with a menu | Menu or selection mode | Should |
| Pickers for photos, files, sharing | The system's | The system's | Should |
| Switches, date and time | The system's shapes in dilla's colours | The system's shapes in dilla's colours | Should |
| Notifications | Grouped by conversation | Grouped by conversation; the person can set each kind in the system | Should |
| Text size | Follows the system | Follows the system | Must, by dilla's own rule |
| Icon | One shape, also in dark and tinted versions | A foreground and a background that the system masks; a one-colour version | Should |

**Behaviour is specified once, and built twice.** Your design and its words are the contract that both apps are built and tested against. Where the prototype leaves behaviour open, two apps will each fill the gap, and may do it differently. So make states and edge cases explicit: what happens on failure, when empty, while waiting, on back, and when something changes under the person's finger. Where the platforms should differ on purpose, say so.

A navigation bar on edge swipes takes the same gesture as "swipe a message to reply". Check that they do not collide.

### 5.3 Fixed by dilla
- No locks, shields or claims about encryption, outside the places in 4.6. **Must.** (For the two locks that mean something else, see 1.5.)
- People round, bots square with round corners. **Must.**
- Colours keep their jobs (1.5). **Must.**
- A state is never shown by colour alone. **Must.**
- Text contrast of 4.5:1 or better. **Must.**
- In v1 the phone has all rights a member has, and no tools for the server's administration. **Should**, as recommended.

## 6. Questions for you
Please answer each with a drawing or a sentence. Where the answer is the owner's, say what you recommend and why.

### 6.1 Structure
**Q1. How does a person move around the app?**
"Home" is the first screen after the app opens: your servers with their channels, and your DMs where they have no tab of their own. "You" holds your own profile, your status and the settings.
Choices: (a) bottom tabs for Home, Activity and You, with DMs inside Home; (b) four tabs: Servers, DMs, Activity, You; (c) a drawer from the left; (d) something better. **Today:** October started with (b), which the owner had asked for, and changed to (a) some days later. The owner still prefers bottom tabs, so (c) needs a strong reason. In both, the tabs went away inside a conversation.

**Q2. How do servers and channels nest on a narrow screen?**
Choices: (a) the rail of servers stays beside the channel list, and a conversation covers both; (b) a server list, then a channel list, then the conversation; (c) one list of all servers with their channels folded; (d) a switcher at the top. **Today:** the desktop shows rail and list side by side. October used (a), with a 56-wide rail.

**Q3. How do several instances appear?** That one app holds several is decided. The look is yours.
Choices: (a) all servers of all instances in one rail, with a small mark; (b) a switcher, one instance at a time; (c) separate groups in one list. **Today:** one window for each, and nothing mixes. Whatever you choose, a person must never write from the wrong account.

**Q4. What belongs in Activity?**
Choices: (a) mentions only, as today; (b) mentions and unread DMs; (c) also channels with something new, missed calls and reminders; (d) no such screen, and DMs and mentions sorted into Home. **Today:** (a), with an empty text that promises (b).

### 6.2 Voice
**Q5. Where does a voice channel live while you read text?**
Choices: (a) a bar above the tabs or the message field; (b) a small bubble that can be moved; (c) only the system's own sign and the notification; (d) a mix. **Today:** a panel that stays in the sidebar. October had a bar above the tabs. It must show mute at a glance.

**Q6. Where does a watched share go when you leave its screen?**
Choices: (a) picture in picture inside and outside the app; (b) inside only; (c) it stops, and the voice goes on. **Today:** the desktop has no such thing for shares.

**Q7. What does the voice channel look like: tiles or a list?**
Choices: (a) tiles as on the desktop; (b) a list of people with rings, tiles only for video; (c) by number of people. **Today:** 16:9 tiles. Five of them on an upright phone are small.

### 6.3 Character
**Q8. What replaces "keyboard first"?**
Choices: (a) gestures as shortcuts; (b) everything common within reach of the thumb; (c) a quick switcher as on the desktop, one pull or press away; (d) another idea. **Today:** the desktop has one field, “Search or jump to…”, that goes anywhere.

**Q9. How much of the terminal survives?**
Choices: (a) monospaced for everything; (b) monospaced for the interface and a proportional typeface for messages; (c) the system typeface, and monospaced only for labels, times and code. **Today:** (a). A line of 13 px mono on a 390-wide phone holds about 40 characters. Also say if the prompt, the caret and the uppercase labels stay.

**Q10. How dense is a conversation?**
Choices: (a) one density; (b) two, as on the desktop; (c) one that follows the text size. And: is the time always shown, shown on a tap, or shown on a sideways pull? **Today:** time in a column at the left, which October hid on phones.

**Q11. Dark only, or light too?**
Choices: (a) dark only, also when the phone is light; (b) a light theme, for phones only; (c) a light theme for all of dilla; (d) dark, with a brighter variant for sunlight. **Today:** dark only. The owner decides; show what light could look like on one screen if you recommend it.

**Q12. Which gesture does what?**
Choices for a message: swipe to reply; double-tap to react; tap for actions (October); long press for actions. For a row in a list: swipe for read and mute; long press for a menu. **Today:** hover and right-click. Give one table for both platforms, with the visible twin of each gesture.

**Q13. How far may the two apps differ?**
Choices: (a) same layout, system back and sheets only; (b) each with its platform's navigation bar and controls in dilla's colours; (c) two layouts from one component sheet. **Today:** the desktop looks the same on three systems, apart from window buttons and menus.

### 6.4 Calls
**Q14. What may the incoming call show?** The system draws most of the locked screen. You choose the name, one picture or icon, and little else. Choices for the name line: (a) the person; (b) the person and the name dilla; (c) for a group, the caller or the group. Say also what our own screen looks like the moment after answering. **Today:** “{name} is calling”.

**Q15. One call screen or two?**
Choices: (a) DM calls and voice channels share one screen; (b) a DM call looks like a phone call and a voice channel like a room. **Today:** a stage for channels, and tiles above the text for DMs.

### 6.5 Particular moments
**Q16. How does a person enter 52 characters on a phone?**
Choices: (a) one field with groups; (b) 13 small fields; (c) scan or photograph the saved key; (d) filled from a password manager. The app may fill the key in, but never offers to copy or keep it. This is the way in for v1. Adding the phone with a code comes later and is not decided (B2). **Today:** one field and an echo in groups.

**Q17. How does report look when it carries no reason, and in a DM is often refused?**
Choices: (a) one confirmation with the message shown; (b) the same with block beside it. And in a DM: does the app offer block first, and what does it say when the report comes too late? Whether a report may carry a reason is the owner's question (7.3). **Today:** nothing in the app, and no reason accepted by the host.

**Q18. What does the DM list show under a name?**
Choices: (a) the last message and its time; (b) the person's status text; (c) the last message, and the status only on the avatar. **Today:** (b).

**Q19. What is the app icon, and what is seen while the app starts?**
Choices: (a) the desktop icon as it is; (b) the same idea redrawn flat; (c) something new. **Today:** a white D and a pale blue caret on a blue tile with a dark lower edge [S64]. The systems cut their own shapes, so that edge will not survive. In the app the brand is a smaller D tile, the word DILLA and a blinking caret.

**Q20. What do the notifications look like in the list?**
Choices for one from a channel: (a) person as title, place below; (b) place as title, person below; (c) number of new messages by place. For a DM: person only.
And on an iPhone at first (I1): what does "New message" without names look like, so that it does not seem broken? And where does the app say that a mention in a channel may not reach a closed iPhone?
Today, with the message text: “#{channel} · {server}” as the title in a channel, the person in a DM.

## 7. Limits of this task
### 7.1 Out of scope
- Everything in the right column of the table in 1.4, except sending camera video, which you design marked "later", and receiving a share (E4), drawn last if at all
- Reading and handling reports, which happens on the desktop
- Bot commands, polls, GIF search and reminders as designs of their own. Their messages can appear in a channel; they may look plain
- Changes to the desktop app
- The web page of dilla, except the last step of a passkey or identity provider sign-in (A2) and the page for deleting an account (M), which should look like it belongs
- Right-to-left layouts and other languages

### 7.2 What will be asked next
Receiving a share from another app, then sending camera video, then sharing the phone's screen, soundboard, moderation, server administration, tablets and foldables, widgets and live activities, watches and cars. You need not design them. Do not choose anything that shuts them out.

### 7.3 Decisions that are the owner's
Do not settle these in the design. Draw the recommended answer, and name the other where it would change a drawing. Where none is marked, draw the first choice, unless the block itself says what to draw.

| Open | Choices |
|---|---|
| Which platform comes first | **[recommended]** iPhone, with Android one step behind; both at once; Android after |
| The extent of v1 | The table in 1.4 (new to the owner); the smaller cut they were told |
| Calls in v1 | All of J, K and L; without watching; none at first, if calls prove too hard |
| Server channels after a start without a connection (4.1) | The rule: they wait until checked, as on the desktop. **[recommended]** to keep it; or readable at once, and a removed message can be seen again until connected |
| What an iPhone shows for a notification it may not hide (I1) | **[recommended]** "New message", without a name or place; the phone tells its host which conversations are muted or blocked, and those stay silent; no iPhone notifications until Apple gives the permission |
| Sign-in (A2) | **[recommended]** Fields in the app, the sheet for passkey and identity provider; everything on the instance's page |
| Adding a phone with a code (B2) | **[recommended]** The recovery key in v1, a code later; which device scans; whether the key is still typed |
| A reason in a report (H2) | None, as today; a reason or note, which needs work on the host |
| Terms to accept (A3) | None; the app's; the host's |
| How it is given out | **[recommended]** Friends first through test programs, stores later |
| Android without Google's services | Supported; not in v1 |
| Oldest systems | **[recommended]** iOS 18 and Android 9 |
| Contact for the host | A new field on the instance; a fixed web page |
| How a call rings on iPhone, and the phone's own call list (K1) | **[recommended]** The system's call screen, with dilla's calls kept out of the list; the same, with calls in the list; no system call screen, so no ringing screen on a locked iPhone |
| A light theme (Q11) | **[recommended]** Dark only in v1; light too |
| Making photos smaller (E3) | **[recommended]** Sent as they are, and a smaller version offered when one is over 25 MB; always smaller; always as they are |
| Reporting a person (H1) | **[recommended]** Messages only, as the host takes them today; a person too, which needs work on the host |
| Answering from a notification (I1) | **[recommended]** Not in v1: a tap opens the conversation; an answer field in the notification |
| A line in the DM for a missed call (K4) | **[recommended]** Not in v1, only the notification; a line, which needs work beyond the phone |
| Video on mobile data (L) | **[recommended]** Starts after a tap; starts by itself |
| Scanning a safety number (4.6) | **[recommended]** After v1, comparing by eye until then; in v1 |

### 7.4 The images you get
All show test data: invented people, servers and messages. None is from a phone. The owner sends the files along with this document. The paths are from the top of the project.

| # | Path | Shows | # | Path | Shows |
|---|---|---|---|---|---|
| S01 | `docs/user/screenshots/gpui-shell-conversation.png` | The whole window: rail, channels, conversation, members | S33 | `docs/user/screenshots/gpui-thread-open.png` | A thread beside its channel |
| S02 | `docs/user/screenshots/shell-rail-icons.png` | Server tiles with and without a picture | S34 | `docs/user/screenshots/threads-command-list.png` | The command list, in a thread |
| S03 | `docs/user/screenshots/shell-categories.png` | A channel list with categories and voice channels | S35 | `docs/user/screenshots/dms-picker-group.png` | Starting a group DM |
| S04 | `docs/user/screenshots/shell-reconnecting.png` | The offline line | S36 | `docs/user/screenshots/dms-home.png` | The DM list |
| S05 | `docs/user/screenshots/shell-removed.png` | Removed from a server | S37 | `docs/user/screenshots/dms-conversation.png` | A DM |
| S06 | `docs/user/screenshots/create-rail-menu.png` | Add a server | S38 | `docs/user/screenshots/dms-identity-changed.png` | A changed safety number stops sending |
| S07 | `docs/user/screenshots/create-empty.png` | An account in no server | S39 | `docs/user/screenshots/activity-inbox.png` | Activity |
| S08 | `docs/user/screenshots/sign-in-form.png` | Sign-in, name and password | S40 | `docs/user/screenshots/notify-unread-badge.png` | An unread channel |
| S09 | `docs/user/screenshots/sign-in-factor.png` | Sign-in, the code | S41 | `docs/user/screenshots/notify-settings.png` | Settings, notifications, refused by the system |
| S10 | `docs/user/screenshots/sign-in-key.png` | Sign-in, the recovery key | S42 | `docs/user/screenshots/gpui-search.png` | Search |
| S11 | `docs/user/screenshots/sign-in-done.png` | Sign-in, done | S43 | `docs/user/screenshots/members-pictures.png` | Members with pictures, and people in voice |
| S12 | `docs/user/screenshots/sign-in-welcome.png` | New account, the invite | S44 | `docs/user/screenshots/members-profile-card-native.png` | A profile card |
| S13 | `docs/user/screenshots/onboarding-identity.png` | New account, name and password | S45 | `docs/user/screenshots/user-settings-privacy-blocked.png` | Blocked people |
| S14 | `docs/user/screenshots/gpui-onboarding-recovery-key.png` | New account, the recovery key | S46 | `docs/user/screenshots/privacy-section.png` | Settings, safety numbers |
| S15 | `docs/user/screenshots/factor-choose.png` | New account, choose a second factor | S47 | `docs/user/screenshots/privacy-compare.png` | Comparing safety numbers |
| S16 | `docs/user/screenshots/factor-app.png` | New account, set up the authenticator app | S48 | `docs/design/voice-room-handoff/shots/voice-channel-not-joined.png` | A voice channel before joining |
| S17 | `docs/user/screenshots/onboarding-done.png` | New account, done, with backup codes | S49 | `docs/user/screenshots/gpui-voice-stage.png` | In a voice channel, alone |
| S18 | `docs/user/screenshots/onboarding-restoring.png` | History being restored | S50 | `docs/user/screenshots/voice-stage-group.png` | Five people under the channel, with their signs |
| S19 | `docs/user/screenshots/messages-conversation-actions.png` | The toolbar on a message | S51 | `docs/design/voice-room-handoff/shots/stage-tile-states.png` | Five tiles, with the words on them |
| S20 | `docs/design/moderation-handoff/shots/message-menu.png` | The menu of a message | S52 | `docs/user/screenshots/voice-dock.png` | The voice panel, close up |
| S21 | `docs/user/screenshots/messages-edit.png` | Editing a message | S53 | `docs/user/screenshots/voice-join-blocked.png` | Joining held back by a safety number |
| S22 | `docs/user/screenshots/messages-mention.png` | The list while typing a mention | S54 | `docs/user/screenshots/ring-afk.png` | The AFK page |
| S23 | `docs/user/screenshots/messages-pins.png` | Pinned messages | S55 | `docs/user/screenshots/ring-banner.png` | An incoming call |
| S24 | `docs/user/screenshots/messages-new-divider.png` | The line above new messages | S56 | `docs/user/screenshots/share-watching-count.png` | Watching a screen share |
| S25 | `docs/user/screenshots/messages-shared-history.png` | Messages shared with a newcomer | S57 | `docs/user/screenshots/user-settings-profile-picture.png` | Settings, profile |
| S26 | `docs/user/screenshots/reactions-who-reacted.png` | Who reacted | S58 | `docs/user/screenshots/user-settings-sign-in.png` | Settings, sign-in |
| S27 | `docs/user/screenshots/emoji-picker.png` | The emoji picker | S59 | `docs/user/screenshots/user-settings-devices-named.png` | Settings, devices, sync off |
| S28 | `docs/user/screenshots/attachments-cards.png` | A picture and a file | S60 | `docs/user/screenshots/user-settings-sync-on.png` | Settings, devices, sync on |
| S29 | `docs/user/screenshots/attachments-lightbox.png` | The picture viewer | S61 | `docs/user/screenshots/user-settings-devices-sign-out-named.png` | Signing out, with the recovery key |
| S30 | `docs/user/screenshots/attachments-media-player.png` | A sound file | S62 | `docs/user/screenshots/voice-settings-section.png` | Settings, voice and audio |
| S31 | `docs/user/screenshots/link-preview-card.png` | Link previews, with and without a picture | S63 | `docs/user/screenshots/diagnostics-section.png` | Settings, diagnostics |
| S32 | `docs/user/screenshots/spoiler-hidden.png` | Hidden spoilers | S64 | `clients/desktop/assets/brand/icon.png` | The desktop app icon |

The settings pictures show an older version number. One of them shows the app under the name of a browser, which is left over from the removed web app. Where a picture and the text differ, the text is right.

## 8. What to deliver
1. **A clickable prototype of v1 for both platforms**, at one size each:
   - iPhone: 390 × 844 pt
   - Android: 412 × 915 dp. If time runs out, Android may be still pictures, shown only where it differs from iPhone
2. **These paths must be clickable from start to end:**
   - First start from an invite link, create an account, first look at the server
   - First start, sign in, type the recovery key, first look at Home
   - A notification, the message, a reply, back to Home
   - A photo from the phone into a DM
   - A voice channel: open, join, read text elsewhere, come back, leave
   - An incoming DM call on a locked phone: answer, speak, end
   - A share: watch upright, turn the phone, leave it running small
   - Report a message and block its author
   - Delete the account, twice: by the instance's page (v1), and inside the app (store version)
3. **Dark only**, as the desktop has only dark. Add light for one screen if you recommend it in Q11.
4. **The states** in part 3 and part 4, as still pictures where a click makes no sense. Name each after its block, for example J2 paused. Leave no behaviour open: both apps are built from this (5.2).
5. **A component sheet** with everything in 2.6 and the phone versions of 2.5: sizes, all states, both platforms where they differ.
6. **New values** for anything not in part 2: type scale, spacing, sheet heights, motion. Keep the names of what exists; list what you add and what you change.
7. **The largest text size** for four screens (4.10), and one screen on a small phone, 360 wide. **One screen with increased contrast** (4.14): the conversation.
8. **All new words**, as a table: where it stands, the text, the longest value it must hold. They are proposals. The app's own list of texts remains the source.
9. **Camera sending**, marked "later": the button, your own picture, switching between the two cameras.
10. **Answers to Q1 to Q20**, one or two sentences each, and anything in this document you think is wrong.
