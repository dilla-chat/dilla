# I5 on the owner's iPhone: voice checks

What the owner checks on their own iPhone, with a cable build of `feat/phone-voice` (Debug, their team's signing). The builders
install it only when the owner asks, and run nothing on the phone: no logs, no screenshots, no commands. Every step is **[owner]**.
A real call needs two sides: the phone, and a desktop app or a second device in the same voice channel.

The build: the engine from `clients/phone-engine/build-ios.sh` with voice, which now links only the libwebrtc fetched and checked by
its pinned SHA-256 (`scripts/lib/pinned-libwebrtc.sh`). The app's Release check (`clients/ios/scripts/check-release.sh`) passes on it.

## The call

1. Join a voice channel from its row. The system asks for the microphone once: allow it. The room opens, the lock screen and the
   Dynamic Island show the call (CallKit), and the other side hears the phone.
2. Mute and unmute from the room's dock, then from the lock screen's call controls. Each side shows what the other did, and the
   other side hears the change.
3. Deafen, then undeafen. While deafened, nothing of the room is heard and the microphone is closed.
4. Leave from the dock. The call ends on the lock screen too, and the microphone indicator (the orange dot) goes out.

## M4: CallKit takes the audio session away during a call (R1 review)

The engine only **mutes** when CallKit deactivates the call's audio session: its media streams stay open. So check what the phone
does through an interruption, and whether anything is heard or sent while it lasts.

1. In a call, unmuted, have a normal phone call (or FaceTime audio) come in, and answer it, holding the Dilla call.
   - While the other call is up, the Dilla room hears nothing from the phone (the engine muted) and the phone plays nothing from
     the room.
   - Note whether the orange microphone dot stays on for Dilla while the other call has the microphone. Streams stay open, so it
     may. Write down what is seen: this is what M4 asks.
2. End the other call. The Dilla call comes back by itself: the room hears the phone again, and the dock shows the mute state as
   it was before (unmuted).
3. The same while muted before the interruption: after it, the phone is still muted.
4. The same while deafened: after it, still deafened, microphone closed.
5. Decline the incoming call instead. The Dilla call goes on with no gap longer than the ring.

## The first call and the App Store region (R1's M6)

Only on a phone where Dilla was never run since it was installed: the first call may wait up to 2 s for StoreKit's storefront before
it starts. In a region other than China's it is a CallKit call (as above). Nothing to check in China's unless such a phone is at hand.

## What to report

For each numbered step: as written, or what happened instead. For M4 step 1, whether the orange dot stayed on during the other call.
No screenshots or recordings are needed. Nothing of the call's sound, the room's name or anyone's name goes into the report.
