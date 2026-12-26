# Mute, leave and stop at once Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A mute, a leave and a "stop sharing" take effect on this device the moment they are made, whatever the call is waiting for.

**Architecture:** Today one loop per call does the work and hears the presses, and it hears nothing while it awaits the network. Three things move out of it. The mute goes to a switch that outlives any one track, driven by a small task that awaits nothing but changes (Tasks 1 to 3). The end of the call cancels whatever the loop awaits (Task 4). Each camera, screen and application sound carries a stop ticket from the press that started it, and the stream itself obeys that ticket (Task 5). The loop keeps the bookkeeping: slots, state, notices.

**Tech Stack:** Rust, tokio (`watch`, `JoinSet`, `select!`), the vendored LiveKit SDK (`core/vendor/livekit`, not changed), GPUI desktop client.

**Spec:** `.superpowers/voice-quality-2026-12-25/mute-delay-investigation.md` in the release worktree (`/home/thim/Repositories/dilla/.claude/worktrees/signal-design/`; not in git). It was made by reading at `d72889df8`; nothing was measured. What it found:

| In flight in the call's loop | What waits | How long | What gets out |
|---|---|---|---|
| Camera or screen start, stop, quality change, or a share ending by itself | every mute | up to 325 s for an unanswered request, no limit while the gateway is down, plus 10 s and any reconnect for each publish | **everything said, while the UI and the others show "muted"** |
| Republish after a lifted server mute | every mute | about 10 s for each refused try, plus any reconnect | practically nothing: there is no sender meanwhile |
| The join | every mute | until the join returns | at most a moment, between the feeder's start and the first pass |
| Device switch, or a reconnect alone | nothing | none | nothing |
| The client's publisher queue, in front of the loop | every mute | no fixed bound | what is said meanwhile |
| Any of the first two rows | Leave, Move to | as above | microphone, camera, screen and application sound go on |
| Any of the first two rows | the room ended by someone else | as above | nobody hears it, but capture goes on here |
| Any of the first two rows | stop screen, stop camera, stop application sound | as above | the stream goes on, or goes live first |

Muting by capture time (`Mute::covers`) does not help: it stamps the moment the switch flips, not the press.

Paths used below:

- `S` = `clients/desktop/dilla-desktop/src/screens/voice/session.rs`
- `R` = `clients/desktop/dilla-media/src/room.rs`
- `V` = `clients/desktop/dilla-client/src/features/voice.rs`

Line numbers are those of `d72889df8`. They move as tasks land, so find the named item, not the number.

## Global Constraints

- A late unmute is acceptable. A late mute, a late leave or a late stop is not.
- A local unmute never undoes a moderator's mute.
- No change to the wire, the server, or any on-screen text. The vendored SDK is not patched, and `REPUBLISH_WAIT` stays.
- Nothing logged names a person, device, channel, app or window. Log codes only.
- A `LocalAudioTrack` mute spawns a task, so it is called only inside the call's tokio runtime, never from the UI thread.
- Tests assert on the switch at the audio path, on frames at the feeder, or on whether the capture is alive. They never sleep to let something happen; a polling helper with a deadline (`wait` in `tests/share.rs`) is fine.
- Builds, from the clone's root: `CARGO_TARGET_DIR=/home/thim/Repositories/dilla/.claude/worktrees/signal-design/target CARGO_BUILD_JOBS=2 nice -n 19 cargo … --locked`. Written below as `cargo …`.
- An implementer runs only the tests named in their task. CI runs the rest.
- Before each commit: `cargo fmt --all --check` and `cargo clippy -p <touched crate> --all-targets --locked -- -D warnings`.
- Git: `git add <paths>`, then `git commit -s --only <paths> -F <message file>`, with the attribution trailers of the implementer's own session. No `add -A`, stash, amend, rebase, `--no-verify` or push.
- A temporary change made to prove a test is reverted before the commit.

## Review Focus

1. **A republish that ends after the person unmuted leaves them silent**, because the new track was made muted. Task 1: `an_unmute_made_while_a_track_is_published_is_on_it_once_attached`.
2. **Unmuting under a moderator's mute** opens the microphone, because the press is now heard ahead of the state. Task 2: `a_local_unmute_does_not_open_a_moderators_mute`; Task 3 repeats it with the ask: `an_ask_never_opens_a_moderators_mute`.
3. **Leave during a camera start, then join another call.** The old call's late answer marks the camera as on in the new one, and the next camera press then asks for no slot. Task 4: `a_share_answered_after_the_leave_changes_nothing`.
4. **Camera on, off, on again in quick succession.** The old stop kills the new camera, or the first start comes back. Task 5: `a_start_after_a_stop_is_not_stopped_by_it` and `a_stop_sent_before_its_start_was_taken_up_still_stops_it`.
5. **Stop pressed while a quality change is in flight.** The new track begins by sending the last picture again (`first_picture`, `R:1356`), after the stop. Task 5: `a_stop_during_a_publish_sends_no_picture`.

## Order

| Task | Must follow | May run beside |
|---|---|---|
| 1. The mute switch | none | Task 3 part A |
| 2. The follower | 1, 3A if it was started | none |
| 3. The press does not wait (A: client, B: desktop) | A: none. B: 2 and A | A beside 1. B beside 5A |
| 4. Leaving | 2 | none |
| 5. Stops (A: media crate, B: desktop) | A: 1 and 4. B: A and 3B | A beside 3B |

Tasks 1 and 2 close the leak and can ship alone. The pairs named above touch different files. They share one target directory, so their builds take turns.

If only some tasks ship, the last one that does also runs "Closing" (end of Task 5) with the bullets of the tasks that shipped.

---

### Task 1: A mute switch that outlives any one track

**Why:** `Call::set_muted` needs a `Call`, so nothing can mute during a join, and a track being published is not reachable until its publish returns.

**Files:**
- Modify: `R` (`CallOptions` 100-187; `Call::local` and `Call::muted` 1395ff; speaker open 1599; `Mute::new` 1652; `publish_mic_track` 1724; `publish_mic` 1774; `republish_microphone` 1869; `set_muted` 2011; `set_deafened` 2126; `Mute` 2994; test module list 5379-5383)
- Modify: `clients/desktop/dilla-media/src/lib.rs` (export), `clients/desktop/dilla-media/examples/call-peer.rs` (`muted` at 411)
- Modify: `S`, only the three places that set `muted` in `CallOptions` (1981, 1986, 2037), to keep it compiling
- Test: create `clients/desktop/dilla-media/src/room/switch_tests.rs`; modify `clients/desktop/dilla-media/tests/call.rs`

**Interfaces:**
- Consumes: `Mute` (private, unchanged), `PlayoutSink::set_deafened(&self, bool)`.
- Produces:

```rust
/// The call's mute and deafen, held outside the call so that nothing the call awaits can hold them back.
#[derive(Clone)]
pub struct MuteSwitch(/* Arc: the feeder's Arc<Mute>, and a Mutex over { deafened, track, speaker } */);
impl MuteSwitch {
    pub fn new(muted: bool, deafened: bool) -> Self;
    pub fn set_muted(&self, muted: bool);       // the feeder's Mute first, then the attached track
    pub fn set_deafened(&self, deafened: bool);
    pub fn is_muted(&self) -> bool;             // what the feeder obeys
    fn attach_track(&self, track: LocalAudioTrack); // brings the track to the state as it is now, both ways
    fn attach_speaker(&self, sink: PlayoutSink);
}
// CallOptions::muted: bool  becomes  CallOptions::switch: MuteSwitch (default: open)
```

`Call::set_muted`, `is_muted` and `set_deafened` keep their signatures and delegate.

- [ ] **Step 1: Write the failing unit tests** in `switch_tests.rs`, with the track and source made as `Sent::new` in `late_tests.rs` makes them, inside a runtime:
  - `a_mute_made_while_a_track_is_published_is_on_it_once_attached`: open switch, make a track, `set_muted(true)`, attach. The track and the switch are muted.
  - `an_unmute_made_while_a_track_is_published_is_on_it_once_attached`: start muted with a muted track, `set_muted(false)`, attach. Neither is muted.
  - `a_mute_with_no_track_covers_the_feeders_frames`: nothing attached, `set_muted(true)`. The feeder's `Mute::covers(Some(now))` is true.
  - `a_deafen_before_the_speaker_is_there_applies_when_it_is`: `set_deafened(true)`, attach a `PlayoutSink`, push a loud frame. `mix` gives silence (read as in the test at `R:4158`).
- [ ] **Step 2: Run** `cargo test -p dilla-media --lib switch_tests --locked`. Expected: does not compile, `MuteSwitch` is missing.
- [ ] **Step 3: Implement.** One mutex serialises `set_*` and `attach_*` and is held over synchronous calls only. `publish_mic_track` keeps its mute-before-publish step and attaches as its last step on success, which covers the first publish and the republish. Attach the speaker as soon as it opens. The feeder gets the switch's `Arc<Mute>`, so `feed_pcm` does not change. `Call::local` then needs only the source.
- [ ] **Step 4: Run** the same command, and `cargo test -p dilla-media --lib late_tests --locked`. Expected: PASS.
- [ ] **Step 5: Add the live test** `a_mute_during_a_pending_republish_is_on_the_new_track` to `tests/call.rs`, ignored and set up like `a_revoked_and_restored_microphone_is_published_again` (Alice sends 440 Hz, Bob listens):
  1. Revoke, and wait for Bob's quiet edge.
  2. Poll `republish_microphone()` until it is pending, call `set_muted(true)`, and assert `is_muted()` while it is still pending.
  3. Grant again and republish until it succeeds.
  4. Send Bob `listen`, take the time, unmute, and wait until Bob hears Alice. No audible edge from Alice is stamped before the unmute.
- [ ] **Step 6: Run** `cargo test -p dilla-media --test call --locked -- --ignored --exact a_mute_during_a_pending_republish_is_on_the_new_track`. Expected: PASS. It guards the new behaviour; it was not red first, because the switch did not exist.
- [ ] **Step 7: Commit:** `dilla-media: the mute is a switch of its own, which every microphone track follows`

### Task 2: The follower mutes; the loop does not

**Why:** the loop applies a mute only at the top of a pass (`S:2149-2152`), and every `await` in the loop delays that pass. This task closes the leak.

**Files:**
- Modify: `S` (`CallMic` 183-230; `MicApplied::pass` 233-308 and its comment 252-254; `MediaSession` fields 1034-1066 and `start_inner` 1200-1270 for the hook; `Ctx` 1573; `in_call` 1954-2152; the comment at 2153-2155; the test doubles at 4708, 4781 and 4892)
- Modify: `V` (the test hold in `set_share`, 1430; its field beside `leave_hold`, 117)
- Test: `S`, `clients/desktop/dilla-desktop/tests/share.rs`

**Interfaces:**
- Consumes: `MuteSwitch` and `CallOptions::switch` (Task 1); `pub fn mic_want(prefs: &Prefs, s: &AppState) -> (bool, bool)` (`S:313`), unchanged.
- Produces:

```rust
/// Applies `(muted, deafened)` on every change and awaits nothing else. Once no state can come any more it applies
/// `(true, true)` and returns.
async fn follow_mute(states: watch::Receiver<Arc<AppState>>, prefs: Prefs, apply: impl FnMut((bool, bool)));
// MicApplied::pass loses `want`; CallMic loses set_muted and set_deafened.
#[cfg(feature = "test-hooks")]
impl MediaSession { pub fn mic_muted(&self) -> Option<bool>; }   // the current call's switch; the last call's after it
#[cfg(feature = "testing")]
impl Voice { pub fn hold_next_share(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>); } // as hold_next_leave, V:998
```

- [ ] **Step 1: Add the two test hooks**, with `mic_muted` reading the switch the call was given.
- [ ] **Step 2: Write the failing tests** in `tests/share.rs`, ignored like their neighbours. Each presses with the share request held and asserts **before** it releases the hold:
  - `a_mute_closes_the_microphone_while_a_camera_start_waits`: join, `hold_next_share()`, `press_camera`, wait for "reached", `set_muted(true)`, then `wait` on `mic_muted() == Some(true)`.
  - `letting_go_of_push_to_talk_closes_it_while_a_camera_start_waits`: push-to-talk mode, `set_ptt_held(true)`, the same hold, `set_ptt_held(false)`.
  - `a_deafen_closes_it_while_a_camera_stop_waits`: camera up, hold the stop's request, `set_deafened(true)`.
- [ ] **Step 3: Run** `cargo test -p dilla-desktop --test share --locked -- --ignored --exact a_mute_closes_the_microphone_while_a_camera_start_waits` (then the other two names). Expected: FAIL at `wait` ("… never"), because the loop is still inside the held request. This run is the proof of the bug; keep its output for the report.
- [ ] **Step 4: Write the failing unit tests** in `S`. `apply` sends into a channel the test reads:
  - `the_follower_applies_every_mute`: one state change each for self mute, deafen, push to talk let go, and a moderator's mute. Assert each received pair.
  - `a_local_unmute_does_not_open_a_moderators_mute`: a state with both mutes; clear `self_mute`, then set `self_deaf`. The value received for the deafen, and every one before it, is muted.
  - `the_follower_ends_closed`: drop the state's sender. The last value is `(true, true)`.
- [ ] **Step 5: Implement.** In `in_call`, build the switch from `mic_want` and spawn `follow_mute` on a `tokio::task::JoinSet` that `in_call` owns, **before** the join. A dropped `JoinSet` aborts its tasks, which covers every return. The same switch goes to every `CallOptions` of this call: the join, its withheld retry and the listen-only join. A voice settings change republishes the state (the loop relies on this today), so the follower also hears a change to push to talk. `own_gate` and `regrant` stay as they are.
- [ ] **Step 6: Adjust the old tests.** `a_pending_microphone_switch_never_holds_a_mute_or_a_leave` (`S:4743`) loses its mute half, which the follower's tests now hold, and becomes `a_pending_microphone_switch_never_holds_a_leave`. The other doubles lose the two methods.
- [ ] **Step 7: Run** `cargo test -p dilla-desktop --lib screens::voice::session --locked` and the three tests of Step 3. Expected: PASS.
- [ ] **Step 8: Commit:** `desktop: a mute, a deafen or a released key closes the microphone at once, whatever the call waits for`

### Task 3: The press does not wait for the publisher

**Why:** a press reaches the state through the client's publisher queue, and the publisher awaits core reads first (`client.rs:3033`). The follower must hear the press itself.

**Files:**
- Part A: modify `V` (`Runtime` 102; `set_muted` 1285; `set_deafened` 1314; `set_ptt_held` 1326; tests 1720)
- Part B: modify `S` (`follow_mute`, its call in `in_call`, its tests)

**Interfaces:**
- Consumes: `follow_mute` (Task 2), `pub fn mic_open(s: &AppState, ptt_mode: bool) -> bool` (`S:321`).
- Produces:

```rust
/// What the person last asked of the microphone, told the moment they ask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MicAsk { pub muted: bool, pub deafened: bool, pub ptt_held: bool }
impl Voice { pub fn mic_ask(&self) -> watch::Receiver<MicAsk>; }
async fn follow_mute(states: watch::Receiver<Arc<AppState>>, asks: watch::Receiver<MicAsk>, prefs: Prefs,
    apply: impl FnMut((bool, bool)));
```

**The rule:** closed if the published state closes it **or** the same state with the ask's three fields in place of its own closes it. Open only when both are open. The deafen follows the same rule.

- [ ] **Step 1 (A): Write the failing tests** in `V`:
  - `a_mute_is_asked_while_the_publisher_is_busy`: `hold_publisher()`, `set_muted(true)`. `mic_ask().borrow().muted` is true while the snapshot's `self_mute` is still false. The same for a deafen and for push to talk.
  - `a_refused_unmute_asks_nothing`: a moderator-muted state with the ask muted; `set_muted(false)`. The ask is unchanged.
- [ ] **Step 2 (A): Run** `cargo test -p dilla-client --lib features::voice --locked`. Expected: does not compile, `mic_ask` is missing.
- [ ] **Step 3 (A): Implement.** The `watch::Sender<MicAsk>` lives in `Runtime`. Each setter updates it after its own refusal check and before it publishes; `set_muted(false)` also clears `deafened`, as its state change does. These three setters are the only writers of the three state fields outside tests and fixtures, so the ask cannot be left behind. Run Step 2 again: PASS.
- [ ] **Step 4 (A): Commit:** `dilla-client: what is asked of the microphone is told at the press`
- [ ] **Step 5 (B): Write the failing tests** in `S`:
  - `an_ask_closes_the_microphone_before_the_state_says_so`: only the ask changes; the next value is muted.
  - `an_unmute_waits_for_the_state`: ask and state muted. Clear the ask: nothing opens. Clear the state: it opens.
  - `an_ask_never_opens_a_moderators_mute`: the state has a server mute, the ask is all open; every value is muted.
- [ ] **Step 6 (B): Run** `cargo test -p dilla-desktop --lib screens::voice::session --locked`. Expected: does not compile, `follow_mute` takes no asks.
- [ ] **Step 7 (B): Implement** the rule above; select on both receivers. Run Step 6 again: PASS.
- [ ] **Step 8 (B): Commit:** `desktop: a mute no longer waits for the client's publisher`

### Task 4: Leaving stops capture at once

**Why:** the loop learns of a leave, a move or the room's end only between its waits (`links.changed()` `S:2214`, `room_end.changed()` in the same `select!`). `Call::leave` also lets the microphone's device go only after the room has closed (`R:2735`).

**Is one more `select!` branch enough?** For stopping, yes; for cleaning up, no. The outer `select!` (`S:2454-2458`) already drops the loop when its window goes, with whatever it awaits. The end of the call joins that branch, and the awaited work needs no cancellation of its own. By reading, dropping it leaves this:

- **A publish in flight never completes on this device.** Its future is dropped, and with it the only handle to the camera or screen source, or the application sound's capture, which starts only after the publish. A video or application sound feeder is spawned only after the publish returned, so there is nothing to send. What the SFU already accepted goes when the room is closed just after, and `CallMedia::close` refuses to seal any frame from the end of the media on.
- **`Voice::set_share` goes on**, because it runs as a task of the client. It then publishes its share into a state the leave has already reset (`V:1450`). This must be fixed here.
- **A source still opening** is not told to give up: `Opens` has no `Drop`, so a system picker stays open. This must be fixed here.
- **The microphone's device** stays open until the room is closed. This must be fixed here.

**Files:**
- Modify: `S` (`Opens` 2755; the `room_end` arm; the outer `select!` 2454; the teardown to 2486)
- Modify: `V` (`set_share` 1430)
- Modify: `R` (`MuteSwitch`; `end_media` 2728; `leave` 2735; `Drop for Call` 2752), `clients/desktop/dilla-media/src/capture.rs` (`Mic` 90, its `Drop` 531)
- Test: `S`, `V`, `clients/desktop/dilla-media/src/room/switch_tests.rs`, `clients/desktop/dilla-media/src/room/late_tests.rs`, `clients/desktop/dilla-desktop/tests/share.rs`

**Interfaces:**
- Consumes: `MuteSwitch` (Task 1), the follower's `JoinSet`, `mic_muted` and `hold_next_share` (Task 2), `superseded(links, call_id)` (`S:2560`), `Call::ended() -> watch::Receiver<Option<RoomEnd>>`.
- Produces:

```rust
impl MuteSwitch { pub fn close(&self); }  // muted for good: a later set_muted(false) does nothing
impl capture::Mic { pub fn stop(&self); } // tells the worker to close its stream; does not wait, works with other holders alive
/// Why a call's loop ended.
enum CallOver { SessionClosed, Superseded, Room(Option<RoomEnd>), Loop }
/// Runs `session` until the call is over, and drops it then with whatever it awaits. Biased in the enum's order.
async fn until_over(closed: watch::Receiver<()>, links: watch::Receiver<Option<Arc<MediaLink>>>, call_id: [u8; 16],
    room_end: watch::Receiver<Option<RoomEnd>>, session: impl Future<Output = ()>) -> CallOver;
/// Places an answered share, only while `call` is still the call this device is in.
fn place_share(s: &mut AppState, call: [u8; 16], share: LocalShare);
```

- [ ] **Step 1: Write the failing unit tests:**
  - `S`, `a_leave_a_move_and_a_room_end_cancel_what_the_loop_awaits`: `session` never ends and owns a drop guard. Three cases: the link becomes `None`, the link becomes another call's, `room_end` is set. Each returns its `CallOver`, and the guard is dropped.
  - `S`, `a_dropped_opens_withdraws_every_open`: start an open whose factory waits for `cancelled()`, drop `Opens`; the factory sees the cancel.
  - `V`, `a_share_answered_after_the_leave_changes_nothing`: `place_share` for call A on a state that is idle, then on one in call B. `voice.share` stays the default. In call A it is set.
  - `switch_tests.rs`, `a_closed_switch_never_opens`: `close()`, `set_muted(false)`; still muted.
  - `late_tests.rs`, `a_stopped_microphone_closes_its_stream_while_another_holder_lives`: the fake host's stream reports its drop on a channel; keep a second `Arc<Mic>`, call `stop()`, receive the drop.
- [ ] **Step 2: Write the failing live test** `a_leave_stops_the_capture_while_a_camera_start_waits` in `tests/share.rs`, ignored: Alice shares her screen (`alice_shares`), `hold_next_share()`, `press_camera`, wait for "reached", then `voice().leave()`. Before the release, `wait` for `rec.alive() == 0` and `mic_muted() == Some(true)`. Release, await the leave's answer, and assert the share state is off.
- [ ] **Step 3: Run** `cargo test -p dilla-desktop --test share --locked -- --ignored --exact a_leave_stops_the_capture_while_a_camera_start_waits`. Expected: FAIL at `wait` ("… never"). The unit tests do not compile yet.
- [ ] **Step 4: Implement.**
  - Move the `room_end` arm from the loop to `until_over`. On `CallOver::Room`, log the code and call `ctx.voice.lost(link.call_id, code)` as the arm did, a closed channel still meaning `E_DISCONNECTED`. On `Superseded`, call nothing: the leave has done it.
  - The loop's `links.changed()` arm goes; `until_over` covers it.
  - Right after `until_over`: close the switch and abort the follower, then the teardown as today.
  - `Call::end_media` closes the switch and calls `Mic::stop` before the shares stop. `leave` and `Drop` go through the same two steps. The `Mic` itself, whose drop joins a thread, is still dropped where it is today.
  - `Drop for Opens` withdraws every pending open.
  - `set_share`'s publish goes through `place_share`, its `stream_stopped`/`stream_started` calls included.
- [ ] **Step 5: Check the late slot.** If `ShareCall` is granted after the leave, find what frees it on the server (start at `leases.release` in `internal/api/callgrants.go:355,378`, which free it when the device is out of the room or cut from it) and write the answer in the report. If nothing does, stop and report it; do not add a request.
- [ ] **Step 6: Run** `cargo test -p dilla-desktop --lib screens::voice::session --locked`, `cargo test -p dilla-client --lib features::voice --locked`, `cargo test -p dilla-media --lib room:: --locked`, and the test of Step 3. Expected: PASS.
- [ ] **Step 7: Commit:** `desktop: leaving a call stops the microphone, camera and screen at once, whatever the call waits for`

### Task 5: A stop wins over a start

**Why:** a stop is a queued command (`S:2374`). Behind a wait it does nothing, and a start in flight goes live first. Only the camera has an early flag (`CameraStop`, `S:3130`).

**Is the camera's flag the right shape?** No, for two reasons:

- It is one bit, cleared when the loop takes a start up (`S:2513`). Press camera on and off while the loop is busy: the loop takes up the start and clears the flag. If the camera opens before the queued stop is read, it is published.
- It is read only between the steps of a start, so it does nothing for a running stream.

**The one rule:** every start takes a ticket at its press. A stop makes every earlier ticket of its kind stopped, at the press, and never a later one. **The stream itself carries its ticket**, so no loop stands between the press and the stream:

- a stopped source gives no more frames and lets its capture go, in flight or running;
- a publish that returns with a stopped ticket unpublishes the track before any frame is sent;
- the loop's queued stop command still does the bookkeeping (slot, state) when it gets there.

**Files:**
- Part A: create `clients/desktop/dilla-media/src/stop.rs`; modify `clients/desktop/dilla-media/src/lib.rs`, `clients/desktop/dilla-media/src/capture_source.rs` (trait 140), `R` (`EndOfShare` 951; `feed` 1329; `publish_shared_tapped` 2426; `publish_app_audio` 2550; `feed_app_audio` 3108), `clients/desktop/dilla-media/examples/call-peer.rs` (540)
- Part B: modify `S` (`Command` 338; `share`, `share_screen`, `window_sound` and `app_audio` 1366ff; `Ctx::camera_stop` 1583; `handle_command` 2490; `Opens::start`; `StartSound` and `AppSoundSlot` 2849-2962; `app_audio` 2976; `publish_share` 3058; `CameraStop` to `release_camera_slot` 3130-3290; camera tests 5137-5460)
- Test: `stop.rs`, `R`, `S`, `clients/desktop/dilla-desktop/tests/share.rs`

**Interfaces:**
- Consumes: `hold_next_share` (Task 2), `until_over` and `Drop for Opens` (Task 4).
- Produces:

```rust
// dilla-media/src/stop.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream { Camera, Screen, AppSound }
/// The stops pressed so far, one counter for each stream.
#[derive(Clone, Default)]
pub struct Stops(/* Arc<[watch::Sender<u64>; 3]> */);
impl Stops {
    pub fn press(&self, stream: Stream);              // synchronous, from any thread
    pub fn ticket(&self, stream: Stream) -> StopTicket;
}
#[derive(Clone, Debug)]
pub struct StopTicket(/* the counter as it was at the start's press, and its receiver */);
impl StopTicket {
    pub fn never() -> Self;                           // tests and the example
    pub fn stopped(&self) -> bool;
    pub async fn pressed(&self);                      // resolves once stopped; never if its Stops is gone unpressed
}
/// `source` until its ticket is stopped: then `pull` answers `Ended` and the inner source is dropped at once, also
/// while nothing pulls it.
pub struct Stoppable(/* .. */);
impl Stoppable {
    pub fn new(source: Box<dyn CaptureSource>, ticket: StopTicket, runtime: &tokio::runtime::Handle) -> Self;
}
// CaptureSource gains: fn ticket(&self) -> Option<StopTicket> { None }
// Call::publish_app_audio(&self, source: &AppSource, ticket: StopTicket) -> Result<String, MediaError>

// session.rs: the ticket travels with the start.
// Command::Share gains Option<StopTicket> (None for a stop). ShareScreen gains `ticket` and `sound_ticket`.
// WindowSound and AppAudio gain Option<StopTicket> beside their source. StartSound::sound: Option<(AppSource, StopTicket)>.
// CameraSteps becomes ShareSteps, used by the camera and the screen; its `stopped()` reads the start's ticket.
```

What presses what:

| The person | Pressed | Ticket taken |
|---|---|---|
| Camera off | Camera | none |
| Stop sharing the screen | Screen and AppSound | none |
| No sound | AppSound | none |
| Another application's sound | AppSound | AppSound, after the press |
| Camera on, share the screen, Change | none | Camera, or Screen and AppSound |

"Change" keeps the old share until the new one is up, as today.

- [ ] **Step 1 (A): Write the failing tests:**
  - `stop.rs`, `a_start_after_a_stop_is_not_stopped_by_it`: ticket 1, press, ticket 2. Only ticket 1 is stopped. Press again: both are.
  - `stop.rs`, `a_stop_is_of_its_own_stream`: a camera stop leaves the screen's ticket alone.
  - `stop.rs`, `a_stopped_source_gives_no_frame_and_lets_its_capture_go`: a source that reports its drop on a channel, wrapped. Press without pulling: the drop is received, and the next `pull` is `Ended`.
  - `R`, `a_stop_during_a_publish_sends_no_picture`: put what `publish_shared_tapped` does after its publish returns into a function that decides whether a feeder starts. With a stopped ticket and a last picture in `resend`, it starts none and sends none.
  - `R`, `a_stopped_application_sound_sends_no_more`: the frame loop of `feed_app_audio`, apart from its LiveKit clean-up, with frames waiting and the ticket pressed. It returns having handed over none.
  - `R`, `a_stopped_share_does_not_report_its_end`: the decision `EndOfShare::end` makes before it sends on `ended`. A source that ended by itself reports; a stopped one does not.
- [ ] **Step 2 (A): Run** `cargo test -p dilla-media --lib stop --locked`. Expected: does not compile, `stop` is missing.
- [ ] **Step 3 (A): Implement.**
  - `Stoppable` holds the inner source in a shared slot. A task on `runtime` awaits `pressed()`, empties the slot and wakes `arrivals`; it is aborted when the wrapper goes. `pull` checks `stopped()` first, so not one frame is taken after the press, even if that task has not run yet.
  - `feed` selects on `pressed()` beside `paced`, so an idle share ends without waiting for its next pull.
  - After `publish_track` returns: stopped means unpublish and `Err(MediaError::Closed)`, before `first_picture` and before a feeder. `publish_app_audio` does the same before its capture starts.
  - A stopped stream does not report on `shares_ended` or `app_audio_ended`: the queued stop command does the bookkeeping. A late end report would otherwise take the sound of a newer start (`AppSoundSlot::ended`) or show "shared without sound".
- [ ] **Step 4 (A): Run** `cargo test -p dilla-media --lib stop --locked` and `cargo test -p dilla-media --lib pacing --locked`. Expected: PASS. **Commit:** `dilla-media: a camera, a screen and an application's sound stop themselves at the press`
- [ ] **Step 5 (B): Write the failing unit tests** in `S`. The camera tests at 5343-5480 stay, with the `Steps` double's flag replaced by a ticket; the four that are about a stop also run for the screen:
  - `a_stop_while_the_slot_is_asked_publishes_nothing`, `a_stop_before_a_refused_slot_shows_no_notice`, `a_stop_while_it_publishes_unpublishes_it_at_once`, `a_start_stopped_before_its_first_frame_asks_for_no_slot`: today's camera tests, renamed, each for both kinds.
  - `a_stop_sent_before_its_start_was_taken_up_still_stops_it`: on a recording session, `share(Camera, true)` then `share(Camera, false)`. The recorded start's ticket is stopped before anything read it.
  - `a_stop_withdraws_an_open_while_the_loop_is_busy`: start an open whose factory waits for `cancelled()` and press the stop, without calling `withdraw`. The factory sees the cancel.
  - `no_sound_pressed_while_the_share_opens_publishes_none`: `AppSoundSlot` with a start whose sound ticket is stopped; `opened(token)` answers `Act::Unpublish`.
- [ ] **Step 6 (B): Write the failing live tests** in `tests/share.rs`, ignored:
  - `a_running_screen_share_stops_while_a_camera_start_waits`: Alice shares, `hold_next_share()`, `press_camera`, wait for "reached", stop the screen share. Before the release, `wait` for the screen's source to be dropped (`Recorder` counts alive sources by kind for this). Release: the camera comes up and the screen stays off.
  - `a_screen_stopped_while_its_slot_is_asked_never_goes_live`: hold, start a share, wait for "reached", stop it, wait for `rec.alive() == 0`, release. The share state ends off and `session.local_videos()` never holds a screen.
- [ ] **Step 7 (B): Run** `cargo test -p dilla-desktop --test share --locked -- --ignored --exact <name>` for both. Expected: FAIL at `wait` ("… never").
- [ ] **Step 8 (B): Implement.** `MediaSession` owns the `Stops` and presses before it queues. Tickets are taken in the `MediaSession` methods, never in the loop. `Opens::start` wraps what the factory answers in `Stoppable` and also sets the open's cancel flag on `pressed()`. The screen goes up the same way as the camera, through `ShareSteps`; its `preview` step only holds the source, since the screen shows nothing before its publish. Its sound flag and the "without sound" notice stay as they are. `CameraStop` goes.
- [ ] **Step 9 (B): Run** `cargo test -p dilla-desktop --lib screens::voice --locked`, `cargo test -p dilla-desktop --test voice --test share --locked` (not the ignored ones: some match on `Command::Share` and `AppAudio`) and the two tests of Step 7. Expected: PASS. **Commit:** `desktop: stopping a camera, a screen share or its sound wins over everything the call waits for`

**Closing**

- [ ] **Step 10: Release note.** Create `docs/releases/desktop/0.2.0-alpha.50.md` in the shape of `0.2.0-alpha.49.md`: the heading, the line on server versions, the bullets, "Please check", and `Wire: 10`. Leave out the bullets of tasks that do not ship:
  - **Mute.** (Tasks 1 to 3) A mute, a deafen or letting go of push to talk now closes the microphone at once. Before, while a camera or a screen share was starting or stopping, you could still be heard for as long as that took, although the app already showed you as muted.
  - **Leaving a call.** (Task 4) Leave and Move to stop your microphone, camera and screen at once, also while a share is starting. So does being removed from a call.
  - **Stopping a share.** (Task 5) Stopping the camera, the screen share or its sound takes effect at once. One that you stop while it is still starting is no longer shown to the others.
  - Please check: with another person listening, press **camera** and then **mute** right away. They hear nothing after the mute.
- [ ] **Step 11: User guide.** Read these places in `docs/user/voice.md` and change a sentence only if it is untrue after this work: "Mute is enforced from the first frame" (188), the camera button (351-356), "a stop always applies at once" (436). As read for this plan, all three become true and need no change.
- [ ] **Step 12: Run** `npm run check:release-notes`, `npm run check:docs` and `npm run check:ci`. Expected: PASS. **Commit:** `Docs: the notes for desktop 0.2.0-alpha.50`. The version bump and the tag belong to the release, not to this plan.

## What no test here shows

- That no sealed voice packet leaves between a mute and the end of a slow publish on a real network. The tests show the switch and what the feeder does with it, not both on a wire.
- The 10 s refusal of a republish, and all of this during a real reconnect.
- The order of a press and a frame already handed to the encoder: at most the one frame in hand still goes.
