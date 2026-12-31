# Voice room: the design that came back, 2026-12-25

The answer of Claude Design to the brief one folder up. `canvas/` holds its 27 files as they came, unedited; `SHA256SUMS` has their hashes. Start with `Spec-Rationale`, `Spec-Copy`, `Spec-Keyboard` and `Spec-Names`.

## Decided

- Text beside the stage is D of the brief: it lives with the call. Only the people in the call see it, and it is gone when the call ends.
- Everything else is built as drawn. The two shortcuts give way to a person's own.
- Order: Members beside the stage, then Edit sound, then call chat.
- A sound's edit is kept by the host, sealed, beside the sound's reference. Someone in a text timeout writes nothing into a call's chat, and the host sees to it. A line has at most 640 bytes, and a device sends at most four in ten seconds.

## Built

- Members beside the stage (`Main`, `S-Eight`, `S-NotJoined`, `S-Full`, the `N-` boards with Members, `States-Members`, `States-Menus`): Part 1 of the plan, in the desktop draft `docs/releases/drafts/desktop/voice-members.md`. Mention in the person's menu waits for the call's chat.
- Edit sound: Part 2, in the drafts `edit-sound.md`.

The plan is `docs/superpowers/plans/2026-12-25-voice-room.md`.
