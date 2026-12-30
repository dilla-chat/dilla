# What the iPhone builds for task 11 (voice channels and watching), after Android's

Read the files for tasks 6 to 10 first: all of their rules hold here. This file grows with the parts of the task: (a) before joining, the room and its two sheets; then the room's banners and ends, watching, and the voice elsewhere in the app. Nothing here was run on a Mac.

**The first version's room (`RoomV1`) has none of the tools marked later:** no chat, sounds, share or camera of one's own. The boards `VoiceRoom:people=*` draw those tools; the phones draw the room of the first version, and the two pairs are held as showing the same. The room's text chat is later (`VoiceRoom:sheet=chat`, `RoomChat`), and with it the line about how long its lines are kept; it is not built here.

## (a) Before joining, the room, its sheets

`VoicePreview`, `J-1.1`, `J-1.2`, `J-2.1`, `J-2.2`; `VoiceRoom:people=1` to `14`, `Room1`, `Room2`, `Room5`, `Room14`, `RoomV1`, `VoiceRoom:tools=none`, `VoiceRoom:sheet=none`; the sound output (`VoiceRoom:sheet=output`, `RoomOutput`), a person's menu (`VoiceRoom:sheet=person`, `RoomPerson`); the largest text (`410-2.2`).

### Types (`chat.dilla.voice`)
- `VoicePreviewState(id, room, server, people, door)`. `Door`: `open(leaves?, failed)`, `joining`, `full(here, max)`, `heldBack(TrustStop)`, `networkBlocks(instance)`, `gone`. `PreviewAction`: `back`, `join`, `compare`, `tryAgain`, `contactHost`.
- `RoomState(id, room, server, people, ping?, dock, sheet?)`. `RoomSheet`: `outputs([Output])`, `personMenu(person, volume, mutedForMe)`. `RoomAction`: `back`, `dock(DockAction)`, `pickOutput(id)`, `openPerson(id)`, `volume(id, percent)`, `muteForMe(id, on)`, `profile(id)`, `message(id)`, `block(id)`, `closeSheet`.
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
- **A person's menu**, for somebody else in this call: face, name, "@bjorn · muted"; "User volume" from 0 to 200 %; "Mute for me"; Profile, Message, Block. **User volume and Mute for me are only offered for a person in a call**, never for somebody in none. One's own menu has only Profile.
- The sound output: task 6's sheet.

### What a reader has
- Before joining: the header, then the room with who is here as one stop, each person a stop, Join and the sentence below it.
- In the room: the header with the connection as one stop, the count, each person as "Björn · muted", and the dock's four buttons; the sound output says where it goes ("Sound output: Speaker. Change").

### What the view-model owes these screens
- The person among `people`, marked muted when the dock is: what the dock says and what the person's own face says are the same.
- `idle` as the instance says. `ping` while connected, else null.
- The door as the engine has it; `open(leaves)` when another call goes on.

### What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| Who is in a voice channel | `state/voice.rs` `VoiceState::calls` by channel, `VoiceCall::participants` (`VoiceParticipant { user_id, device_id, flags, own }`) | |
| Who speaks | `VoiceState::speaking` by device | |
| Join, Leave | `Voice::join(channel)`, `Voice::leave()` | |
| Mute, Deafen | `Voice::set_muted`, `set_deafened`; `VoiceState::self_mute`, `self_deaf` | |
| "Voice connected · 24 ms" | `OwnCall::ping_ms` | |
| Full | not said by the engine on main | `full` never comes |
| A person's number changed, a device failed the check | `OwnCall::changed_user`, `OwnCall::code` | |
| The network blocks calls | not said | `networkBlocks` never comes |
| Gone, failed | `OwnCall::error`, `code` | |
| Idle | not said | `idle` false |
| User volume, Mute for me | kept by the desktop's own screens, not in `dilla-client` | the phone keeps them itself, by person |
| Where the sound goes | not in `dilla-client`: the phone's own | the phone's own list |
