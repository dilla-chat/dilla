# What the iPhone builds for task 12 (DM calls), after Android's

Read the files for tasks 6 to 11 first: all of their rules hold here. Nothing here was run on a Mac.

Ids: `Call:start=live`, `ringing`, `ended`, `noanswer`, `declined`, `notrung`, `offline`; `Calling`, `K-3.1` to `K-3.3`, `K-4.1` (the same states on other boards, held as showing the same); `K-2.2` (answered, the microphone never allowed); `410-1.3` (the largest text); `DMInCall` (the conversation during the call). Walk 6 from the moment our screen opens. **The ringing of a call that comes is the system's** (`CallIncoming`, `CallSystem`, `K-1.*`, `K-2.1`, `J-6.1` on the iPhone; `AN3-2.*` on Android): it comes with calls (M4), and nothing of it is built here.

## Types (`chat.dilla.call`)
- `CallState(id, people, title, phase, dock, sheet?, micMissing)`. `id`: the conversation. `people`: the others, one or a group; `title`: the person's or the group's name. `micMissing`: with the microphone off, the phone has none (rather than Dilla may not use it).
- **The call's bar knows its conversation by id**: `CallPlace.dm(id, title)`. The conversation of the call is the one whose id is the bar's, never one whose name is the title: two people may have one name, and a DM's title need not be the name shown.
- `CallPhase`: `ringing` (calling: the others' devices ring for up to 30 seconds; the caller hears no ringing tone), `live(time, speaking)`, `ended(time)`, `noAnswer`, `declined`, `notRung` (one person rings another once in 15 seconds), `offline`. `isOver` for the last five.
- The dock is the voice channel's `DockState` (microphone, where the sound goes); `sheet` is the sound output (`outputs(list)`).
- `CallAction`: `mute`, `unmute`, `openSettings` (the microphone is off for Dilla), `chooseOutput`, `pickOutput(id)`, `closeSheet`, `message` (to the conversation; the call goes on; the arrow at the top does the same), `end`, `callAgain`, `backToConversation`.

## What it looks like
- At the top "‹ Conversation", named "To the conversation with Mira. The call goes on", while the call rings or goes on; when it is over nothing is there.
- The face, large (`roomAvatar1`); speaking, with its ring; a group side by side, smaller (not on a board: on the design list). Under it the name (`callName`) and how it goes: "ringing Mira", "speaking", "hears nothing from you" (in the colour of a warning, when the microphone is off), "Call ended · 00:42", "No answer.", "Mira declined.", "Mira not rung: called too recently.", "Mira’s devices are offline. Nothing rang.". The name and that line are one stop.
- A pill: "Voice connected · 00:42" with the signal while it goes on, "Rings for up to 30 seconds" while it rings.
- Above the dock one quiet line: "The call goes on while you read the conversation or lock the phone." or, ringing, "You hear no ringing tone. Mira’s devices are ringing."
- **The dock: Mute bottom left, where the sound goes ("Sound output: Earpiece. Change"), Message, and End bottom right**, as in a voice channel, to be found without looking. With the largest letters they are two rows of two, each with its sign and word side by side (`410-1.3`).
- **The microphone never allowed** (`K-2.2`): the call connects, listening only: the voice channel's banner "The microphone is blocked. …" with Settings, "hears nothing from you" under the name, and "Mic off" in the dock, which leads to the settings too. **No microphone at all** (`micMissing`): the voice room's "No microphone found. You can listen.", as news, without Settings, and "Mic off" does nothing, as the settings do not help.
- Over: the face, what happened, and "Back to the conversation"; "Call again" above it after no answer, declined and offline (not after it ended, nor after not rung).
- All but the dock scrolls; the dock stays.
- **The conversation during the call** (`DMInCall`): the header says "in a call with you" in green and offers no second way to call (only the conversation's info); the bar above the field ("Voice connected" / "Call with Mira · 00:58", Mute, End the call), whose name is "Voice connected, call with Mira. Return to the call", leads back.

## What a reader has
- Live: the way to the conversation, "Mira · speaking", "Voice connected · 00:42", the quiet line, Mute, "Sound output: Earpiece. Change", Message, End.
- **The time is not told each second**: it is in the pill, read when a reader comes to it; no live region holds it.
- **End is taken once**: a second tap before the screen changes does nothing. **An End tapped while it rings ends the call** even if it was answered at that moment: the view-model leaves the call it finds, ringing or just answered, and never keeps one going after End.

## Rules
- **Nothing of a call is on the lock screen or in a notification of ours before M4.** When it comes, a ringing call shows only what the boards show: "Dilla Audio" and the person's (or the group's) name, never a message's text and never the caller's picture. The check of the sources refuses the lock-screen, notification and system-call names until then. Android: `setShowWhenLocked`, `setTurnScreenOn`, `requestDismissKeyguard`, `FLAG_SHOW_WHEN_LOCKED`, `FLAG_TURN_SCREEN_ON`, `FLAG_DISMISS_KEYGUARD`, `setFullScreenIntent`, `NotificationCompat`, `NotificationManager`, `Notification.Builder`, `CallStyle`, `ConnectionService`, `TelecomManager`, `PhoneAccount`, `androidx.core.telecom`, `startForeground`, `RemoteViews`, `setLockscreenVisibility`, `VISIBILITY_PUBLIC`, and the manifest's `showWhenLocked`, `turnScreenOn` and `showOnLockScreen`. iPhone: `UNUserNotificationCenter`, `UNMutableNotificationContent`, every `CX…` name of CallKit (`CXProvider`, `CXProviderConfiguration`, `CXCallController`, `CXCallUpdate`), `PKPushRegistry`, `ActivityKit`, `registerForRemoteNotifications`.
- **A share or a camera in a call** draws only through `SharePicture` (a `ShareFrame` cannot be drawn otherwise) and holds the cover, as in task 11. The boards draw no share in a DM call yet; on the design list.
- **Nothing about who called is logged**: the shell logs nothing (the check of the sources), and every state prints kinds and lengths only (`CallState` prints its title and people as lengths).

## What the view-model owes this screen
- The phase as the call's, and the time as it goes ("00:42"), changed at most once a second.
- `end` only once: after it, the phase changes to `ended(time)`.
- Message and the arrow open the conversation with the call's bar; the bar opens this screen again.
- The microphone off (`Mic.off`) when Dilla may not use it: the call goes on, listening only.

## What the engine gives today, and what is open
By the names in `dilla-client` on main.

| The page shows | The engine has it | Until then |
|---|---|---|
| Calling, ringing | `state/ring.rs` `Outgoing { channel, ringing }`; `RING` (30 s) | |
| Live, and its time | `OwnCall::phase`; the time counted by the phone from the phase going live | |
| Speaking | `VoiceState::speaking` by device | |
| No answer | `Outgoing::expired` with nobody else in the call | |
| Declined | `Outgoing::declined` | |
| Not rung | `Outgoing::not_rung` (the instance's pair rule) | |
| Cancel while ringing (End) | `features/ring.rs` `Ring::cancel` | |
| Offline | not given as such | `offline` never comes |
| Mute, End | `Voice::set_muted`, `Voice::leave()` | |
| The microphone refused | `VoiceNotice::MicDenied`; the phone's own permission | |
| No microphone | `VoiceNotice::MicLost` | |
| Where the sound goes | the phone's own audio routes | |
| The incoming ring, the lock screen | `IncomingRing` (`caller_name`, `busy`, `quiet`) and `ring_notification` reach the desktop; on the phone with M4 | nothing of ours |
