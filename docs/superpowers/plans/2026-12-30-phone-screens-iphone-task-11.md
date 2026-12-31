# What the iPhone builds for task 11 (voice channels and watching), after Android's

Read the files for tasks 6 to 10 first: all of their rules hold here. This file grows with the parts of the task: (a) before joining, the room and its two sheets; then the room's banners and ends, watching, and the voice elsewhere in the app. Nothing here was run on a Mac.

**The first version's room (`RoomV1`) has none of the tools marked later:** no chat, sounds, share or camera of one's own. The boards `VoiceRoom:people=*` draw those tools; the phones draw the room of the first version, and the two pairs are held as showing the same. The room's text chat is later (`VoiceRoom:sheet=chat`, `RoomChat`), and with it the line about how long its lines are kept; it is not built here.

## (a) Before joining, the room, its sheets

`VoicePreview`, `J-1.1`, `J-1.2`, `J-2.1`, `J-2.2`; `VoiceRoom:people=1` to `14`, `Room1`, `Room2`, `Room5`, `Room14`, `RoomV1`, `VoiceRoom:tools=none`, `VoiceRoom:sheet=none`; the sound output (`VoiceRoom:sheet=output`, `RoomOutput`), a person's menu (`VoiceRoom:sheet=person`, `RoomPerson`); the largest text (`410-2.2`).

### Types (`chat.dilla.voice`)
- `VoicePreviewState(id, room, server, people?, door)`. **`people` is null until the voice list has come**, and then nothing is said of who is here: not "Nobody is here yet", which is only for a list that came empty. `Door`: `open(leaves?, failed)`, `joining`, `full(here, max)`, `heldBack(TrustStop)`, `networkBlocks(instance)`, `gone`. `PreviewAction`: `back`, `join`, `compare`, `tryAgain`, `contactHost`.
- `RoomState(id, room, server, people, ping?, connected, dock, sheet?)`. **`connected` from the call's phase**: "Voice connected · 24 ms" with a ping, "Voice connected" while the ping is not known yet, "Not connected" only when it is not connected. **One's own face takes its microphone and headset from `dock`**, so the face and the dock never differ. `RoomSheet`: `outputs([Output])`, `personMenu(person, volume, mutedForMe)`. `RoomAction`: `back`, `dock(DockAction)`, `pickOutput(id)`, `openPerson(id)`, `volume(id, percent)`, `muteForMe(id, on)`, `profile(id)`, `message(id)`, `block(id)`, `closeSheet`.
- `VoicePerson` (task 6) gets `idle`: a moon on the face and "idle" as the word.

### What it looks like
- **Before joining:** the header "Lounge" with "voice channel · Midgard Crew"; up to three faces that overlap, or a dashed ring with the speaker for nobody; the room's name and who is here ("Mira is here", "Mira and Björn are here", "Mira, Sam and Björn are here", with more "Mira, Sam and 3 others are here", or "Nobody is here yet"); while one can join, the people as rows with what they do (speaking, sharing a screen, muted, deafened). At the end "Join voice" in green, or "Join voice · leaves Harbour" where joining ends another call, and below it that opening sends nothing.
  - Full: "This voice is full." in the place of who is here, Join off, and "12 of 12 are here. A place opens when someone leaves."
  - A person's number changed: the warning with Compare, Join off. A device failed the check (any other stop): "A device in this voice failed the identity check. Joining is paused until it is removed.", no button.
  - The network blocks calls: the warning with what to do, "Try again" and "Contact the host" in the place of Join.
  - Gone: "That voice channel is gone, or you can no longer see it." and "Back to Midgard Crew".
  - Failed: "Could not join voice. Try again." under Join, in red.
- **The room:** the header "Lounge" with the signal and "Voice connected · 24 ms" in green (without a connection "Not connected"), and "5 here" at the right. The people in a grid whose faces get smaller as more come (task 6's `roomAvatar`), each with its word. Alone: "Nobody else is here yet." The dock: Mute, Deafen, the sound output, Leave.
- **From a text factor of 1.5 the people are a list**, one row each (`410-2.2`). **Leave is always there:** the dock stays at the end at every size, on a small phone and on its side; only a sheet covers it, and it is there again when the sheet goes.
- **A person's menu**, for somebody else in this call: face, name, "@bjorn · muted"; "User volume" from 0 to 200 %; "Mute for me"; Profile, Message, Block. **User volume and Mute for me are only offered for a person in a call**, never for somebody in none: a person who leaves the call while their menu is open keeps Profile, Message and Block only. One's own menu has only Profile.
- The sound output: task 6's sheet.

### What a reader has
- Before joining: the header, then the room with who is here as one stop, each person a stop, Join and the sentence below it.
- In the room: the header with the connection as one stop, the count, each person as "Björn · muted", and the dock's four buttons; the sound output says where it goes ("Sound output: Speaker. Change").

### What the view-model owes these screens
- `connected` from `OwnCall`'s phase; `ping` from `OwnCall::ping_ms`, null until one is measured.
- `idle` as the instance says.
- **A call that is joined but paused** (`OwnCall::paused`: nothing is sent or played) is no connected call to the page: part (b) draws it, with "Call paused" in the header and the banner that says why.
- The door as the engine has it; `open(leaves)` when another call goes on.

### What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| Who is in a voice channel | `state/voice.rs` `VoiceState::calls` by channel, `VoiceCall::participants` (`VoiceParticipant { user_id, device_id, flags, own }`) | |
| Who speaks | `VoiceState::speaking` by device | |
| Join, Leave | `Voice::join(channel)`, `Voice::leave()` | |
| Mute, Deafen | `Voice::set_muted`, `set_deafened`; `VoiceState::self_mute`, `self_deaf` | |
| Connected, and "24 ms" | `OwnCall::phase`; `OwnCall::ping_ms`, `None` until measured | "Voice connected" without a number |
| Full | not said by the engine on main | `full` never comes |
| A person's number changed, a device failed the check | `OwnCall::error`: the `E_*` code of the last join that failed, or while in the call the one its newest epoch was refused with (`OwnCall::paused`). `E_UMK_CHANGED` with `OwnCall::changed_user` is `PersonChanged`; every other code `LeafFailed`, as in task 10. (`OwnCall::code` is the call's safety code, not this.) | |
| The network blocks calls | not said | `networkBlocks` never comes |
| Gone, failed | `OwnCall::error` | |
| Idle | not said | `idle` false |
| User volume, Mute for me | kept by the desktop's own screens, not in `dilla-client` | the phone keeps them itself, by person |
| Where the sound goes | not in `dilla-client`: the phone's own | the phone's own list |

## (b) The room's banners, its ends, and what it says by itself

`VoiceRoom:banner=*` (14 and none), `J-3.1` to `J-5.3`, `VoiceRoom:ended=*` (5 and none), `RoomMoved`, `RoomEnded`, `RoomLeft`. `RoomWeak` and `RoomRejoin` draw a share on the stage and come with watching.

### Types
- `RoomState.banner?`: `sharingRuns(by, quality, watchers)`, `shareStarted(by, quality)`, `shareOnMobileData(by)`, `shareEnded(by)`, `sharerLeft(by)`, `weak(ping)`, `rejoining`, `moved(back?)`, `mutedByModerator`, `noMicrophone`, `microphoneBlocked`, `pausedSafetyNumber(name)`, `pausedUncheckedDevice`, `onHoldForPhoneCall`. One at a time, under the header.
- `RoomState.end?`: `lost` (the connection dropped: the only end with Rejoin), `closed`, `takenOver(device)`, `disconnected`, `removed`, and **`over`, for a reason the engine does not give:** "This call has ended" and "This phone is no longer in Lounge and sends nothing. The others may still be there.", which claim none, and Close only.
- `RoomAction`: `watch`, `goBack`, `openSettings`, `compare`; `rejoin`, `moveBack`, `close`.

### What it looks like
- Each banner with the boards' words and button: Watch for the three of a share; "Back to Lounge" after a move, **only with a room the engine gives** (`moved(back)`; without one there is no button, and the engine on main gives none, so there is none yet); Settings for a blocked microphone; Compare for a changed number. Weak, rejoining, a blocked microphone and the three pauses are warnings; the rest are news. A moved room is the room one is in now (AFK), with its people.
- **The header's line follows the call:** "Voice connected · 24 ms" (or without the number); "Weak connection · 180 ms" in the warning's colour; "Connecting…" while rejoining; **"Call paused" for a joined but paused call** (a changed number, a device not checked yet, or a phone call): nothing is sent or played then; "Not connected" when it is over.
- **An end has no dock:** the header says "Not connected" without a count; a ring with the hang-up sign, the title and why; Rejoin (lost) or "Move it back to this phone" (taken over) as the main button; Close, or Dismiss after a removal from the server. Nobody of the room is shown, and the dock goes.
- Leave stays in every banner's state.

### What it says by itself (T-413)
- "{name} joined." and "{name} left." while five are here at most, before and after; with more, nothing. Several at once in one line.
- **Nothing is told while the call is not connected, rejoining or paused,** and the first list after that is where it begins again: nobody "joined" after a rejoin.
- One's own microphone: "Microphone muted." and "Microphone on." as the person presses it, also while the call is paused; **a microphone that is lost or refused says only its banner,** also when the dock goes off a drawing before the banner comes (only muted and on are told, never off).
- **Nothing else of anybody:** not who speaks, nor who is muted or deafened, as the boards say nothing of it. The banners are live regions of their own.

### What the view-model owes this screen
- One banner at a time, by what matters most to the person now: a pause and the microphone before a share.
- `pausedSafetyNumber(name)` from `OwnCall::paused` with `E_UMK_CHANGED` and `changed_user`; `pausedUncheckedDevice` for every other paused code; `onHoldForPhoneCall` from the phone's own audio session.
- `end` from the call's end; after `close` the page goes.

### What the engine gives today, and what is open
| The page shows | The engine has it | Until then |
|---|---|---|
| A paused call, and why | `OwnCall::paused`, `OwnCall::error`, `changed_user` | |
| Weak, rejoining | the call's phase and `OwnCall::loss_pct`, `ping_ms` | `weak` never comes; rejoining from the phase |
| Who shares, and how | `VoiceState::screen_streams`, `share_settings` (`ShareSetting { height, fps }`), `watching` | |
| A share on mobile data | the phone's own network | |
| Moved by a moderator | `features/ring.rs` `AfkRead { reason, moved_to }`: reason 4 with the room moved to | |
| Disconnected by a moderator, removed from the server, the call closed for everyone, taken over by another device | not given as such by `dilla-client` on main | `end` is `over`, never `lost`: Rejoin only where the connection dropped |
| Muted by a moderator | `Voice::set_muted`'s refusal `E_MODERATOR_MUTED` | |
| No microphone, microphone blocked | `VoiceNotice::MicLost`, `VoiceNotice::MicDenied`; the phone's own permission | |
| A phone call | the phone's own audio session | |

## (c) Watching

`VoiceRoom:stage=*`, `VoiceRoom:pic=*`, `VoiceRoom:selfcam=off`, `RoomStarted`, `RoomData`, `RoomWatch`, `RoomTwo`, `RoomShareCam`, `RoomCam`, `RoomWeak`, `RoomRejoin`, `L-1.1`, `L-1.2`, `L-2.1`, and on its side `RoomWide:*` and `RoomWideZoom`.

### Types
- `RoomState.stage`: `none`, or `watching(tiles, onStage, volume, controls, zoom)`; `tiles` are task 6's `StageTileState`, the one on the stage by `onStage`. `RoomAction`: `onStage(StageAction)`, `pick(id)`, `zoom(level)`, `upright`, and `watch` from (b).
- **Nothing is watched until a tap.** A share that starts is offered by a banner (`RoomStarted`, `RoomData`); `watch` comes only from its button.

### What it looks like
- Upright (`RoomWatch`): the picture across the width (task 6's `StageTile`, controls shown and hidden by a tap); with more than one, the shares and cameras side by side, the one on the stage marked and the others "tap to watch"; under it the stream's volume, or that it has no sound, and "Stop watching"; the people in one row that scrolls, as a list with the largest letters; the dock with Leave.
- The way back while watching says what it does: "Back to Midgard Crew. The call goes on and the share stays, small"; in the call without a share "Back to Midgard Crew. The call goes on".
- **On its side** the picture fills the phone. Over it, while shown: "Back to the room, upright", whose share it is, its quality, how many watch, "Stop watching"; below the microphone, who speaks, the stream's volume, zoom (1× or 2×, named "Zoom in" and "Zoom out" for a reader) and "Make it small and keep watching". Hidden, a reader still finds "Show or hide the controls on the picture". The board's chat beside the picture is later. Leave is not drawn there, as on the board: it is in the room upright.
- Zoom draws the picture larger, and nothing of it leaves the phone for a reader. **Zoomed, a finger moves it, no further than its edge;** at 1× it stands in the middle.
- An upright camera (`L-2.1`) is drawn across the stage as every camera is; on the design list. Who shares a camera has no "CAM" mark in the row of people yet; on the design list too.

### Rules
- **Who watches is never told or logged:** only how many, as a number the picture shows; a change of it is not announced.
- **Only the stage is watched.** The tiles beside it draw no live picture: whose it is, a sign for a screen or a camera, and "tap to watch"; they are not in the set of what is watched, and nobody is counted as watching them.
- **While a share is watched the system keeps no picture of it among the recent apps.** Android: `setRecentsScreenshotEnabled(false)` from Android 13 (API 33), and below 13 `FLAG_SECURE` as the fallback, both only while watching and lifted after (`WatchCover`, `recentsCover`). **Every view that draws a share's frames holds the cover itself:** the stage, the wide stage and the small picture over other pages all draw through the one `SharePicture`, which holds it, so no caller can forget it. From the stage to the small picture the cover stays on: it is lifted only a moment after the last one goes, if none came. **A share's frame is a type of its own** (`ShareFrame`, not a picture reference): nothing hands it to the ordinary picture source, so nothing but `SharePicture` can draw it. **Below Android 13 the window's FLAG_SECURE has one owner,** `SecureWindow`, holding a set of reasons (a secret page, a watched share): it sets the flag with the first and lifts it only once none is left, so leaving a share never uncovers an open recovery key, and the other way round. It keeps only the reasons, by a weak key: a window that is let go is collected. **Any dialog or popup window (a bottom sheet in its own window, say) that shows a secret or a share goes through `SecureWindow` with its own window too.** No other code names the window's cover (`FLAG_SECURE`, `securePolicy`, `setSecure`, `setRecentsScreenshotEnabled`): the check of the sources refuses it outside `SecureWindow` and `WatchCover`. On the iPhone the same holds for its cover: one owner with reasons, the secret pages' and the share's. iPhone: a cover view on resign-active while watching. **The person's own screenshots are not blocked otherwise:** no FLAG_SECURE for the whole app. A setting to hide the app in the app switcher for messages, off by default, is on the design list.
- **Whether the call is paused is the room's own** (`paused`), apart from its banner: another banner may stand while it lasts, and the header ("Call paused") and the wide view read the flag, never which banner is shown.
- **On its side, a stopped call leaves the wide view for the room:** paused (a changed safety number, an unchecked device, a phone call), rejoining or not connected, the room is drawn as upright, with its banner, its button (Compare) and the header's state, whatever the controls were.
- **The small picture stays inside the app.** No picture-in-picture of the system: `enterPictureInPictureMode`, `PictureInPictureParams` and `supportsPictureInPicture` are refused by the check of the sources.
- **A share's picture comes only from the engine's frames,** through the app's picture source. The app keeps none of it, takes no picture of it, and puts none of it into a notification.

### What the view-model owes this screen
- `watching` only after `watch`; `stop` ends it; `pick` puts another on the stage; the volume of the stage's sound by stream.
- Turning the phone keeps what is watched and the microphone as they were.

### What the engine gives today, and what is open
| The page shows | The engine has it | Until then |
|---|---|---|
| Who shares, and what | `VoiceState::screen_streams`, `LocalShare` of others by `sfu_remotes` | |
| Quality | `share_settings` (`ShareSetting { height, fps }`) | |
| How many watch | `VoiceState::watching` (`WatchedSet`), counted, never named | |
| The picture | the call's media frames | |
| A share without sound | `VoiceNotice::ShareWithoutSound` | |
| The stream's volume | kept by the desktop's own screens | the phone keeps it itself |

## (d) The call elsewhere in the app, walks 5 and 7

`HomeVoice`, `ChannelVoice`, `HomePip`, `J-6.2` and `J-6.3`; walk 5 (a voice channel opened, joined, text read elsewhere, back, left) and walk 7 (a share watched upright, the phone turned, left running small). `J-6.1` (the lock screen) is the iPhone's own system page and waits for its builders.

### Types
- `HomeState.callBar?` (task 6's `CallBar`), `callLost: CallLost?` (`CallLost(room, dropped)`: the call of a voice channel ended while the person was elsewhere; `dropped` only where the connection was lost), `small: StageTileState?` (what is watched, small). `HomeAction.Rejoin`, `OpenStage`, `StopWatching`, and `OnCall(Open | Mute | Unmute | Leave)`.
- `ConversationState.callBar?`, `ConversationAction.OnCall(…)` as before.

### What it looks like
- **Home in a call** (`HomeVoice`): the channel the person is in stands out (the raised ground and a line of the accent at its start) and says "4 in voice · you"; the person is among those listed, "you"; the server's count of those in voice counts them. Above the tabs the call's bar: "Voice connected", "Lounge · Midgard Crew", Mute and Leave voice.
- **A channel in a call** (`ChannelVoice`): the bar above the field; with little room, task 6's one line under the header.
- **While writing** (`J-6.2`): with the keyboard up the bar goes into the header: a pill with the signal and where ("Lounge"), which leads back to the call, and the microphone (Mute or Unmute). They take the place of the header's own buttons (Call, info, threads); Leave waits for the keyboard to go. Without the keyboard it is the bar again. **Where little is left above the keyboard** (task 9's short window, under 500 points), the header may go, and the call stays task 6's one line at the top, as before.
- **A lost call** (`J-6.3`): in the bar's place a warning, "You are no longer in Lounge: the connection was lost.", with Rejoin. Rejoin brings the bar back as the call comes; the person is not listed in the channel until then. **Any other end** (one the engine does not name, as the room's `over`) is said neutrally, "You are no longer in Lounge.", as news, never as a lost connection, and offers no Rejoin.
- **The share, small** (`HomePip`): task 6's floating picture, over the list at the bottom end, above the call's bar, never over the bar or the tabs: the list ends with room enough that its last rows can be brought out from under it. As wide as the board has it where there is room, else at most half the list's width and a third of its height. A tap leads back to the room with it on the stage; the cross stops watching, and the call goes on.

### What a reader has
- Home: the rows, then the small picture ("Sam’s screen, live. Back to the room", then "Stop watching. The call goes on"), then the bar ("Voice connected in Lounge. Return to the call", Mute, Leave voice), then the tabs. Lost: the warning, then Rejoin.
- While writing: Back, the person or channel, the pill ("Lounge, call. Leave is in the call.": Leave is not beside it, so its name says where it is), Mute or Unmute, the messages, the field.
- Muted reads muted everywhere: the bar's and the header's button say "Unmute" and send Unmute.

### Rules
- **The small picture is a watched share**: it draws only through `SharePicture` and holds the cover (part c). It is the app's own, inside the app: no picture-in-picture of the system.
- **A share is watched only while its picture is drawn.** On a page without the small picture (a channel, a conversation, settings) it leaves the watched set the engine counts, and it comes back as the person returns to Home or the room. `WatchCover(watched = …)` tells the set of drawn frames as it changes; from the stage to the small picture the same share is never let go in between. **In the background nothing is watched:** at ON_STOP (in a pocket, behind another app) the set is told empty, so nothing streams, and at ON_START the drawn set is told again. The cover stays on across that, as that is when the system takes its picture. iPhone: the same at did-enter-background and will-enter-foreground.
- The walks: 5 keeps the call while the person goes from the room to Home, to a channel and back by the bar; Leave ends it. 7 keeps the share through the turn of the phone, and going small keeps watching.

### What the view-model owes these screens
- The bar's state as the call's (connected, muted, rejoining); `callLost` when the call ends while the person is not in the room, `dropped` only for a lost connection; cleared by Rejoin, by joining any other voice channel, or by leaving the server.
- The watched set as `WatchCover` tells it: what is drawn, not what was once opened.
- `small` while the person watches and has left the room by "Make it small" or the way back; cleared by Stop watching or by the share ending.

### What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| The call's bar, where and its state | `OwnCall::phase`, the call's channel; `VoiceState::self_mute` | |
| Mute, Unmute, Leave from the bar | `Voice::set_muted`, `Voice::leave()` | |
| Who is in a voice channel, the person among them | `VoiceState::calls` by channel, `VoiceParticipant { own }` | |
| The call lost while elsewhere | the call's phase going from in the call to none without a leave | the phone keeps `callLost` itself |
| Rejoin | `Voice::join(channel)` | |
| The share, small | the same frames as the stage, `VoiceState::watching` | |
| The watched set as drawn | `VoiceState::watching` (`WatchedSet`), set by the phone from what it draws | |
