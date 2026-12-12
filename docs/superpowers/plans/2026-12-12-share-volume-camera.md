# Stream volume you can see, and a camera that opens fast — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** fix two problems Jonas reported on 2026-12-12:
- The right-click menu with a share's "Stream volume" slider opens hidden behind the full-screen tile view.
- Pressing Camera takes seconds before anything shows.

**Architecture:**
- **Stream volume:** the per-person stream volume already exists, end to end. It's the `Setting::StreamVolume` map, applied as the `{device}:stream` gain, and the right-click menu has its slider. Two things hide it:
  - In the full-screen tile view, the menu draws underneath: the menu's layer has priority 2, the full-screen view has priority 6.
  - The hover and focus controls flow 06 specifies were never ported to GPUI.
  This plan fixes the layer and builds those controls on the existing setting.
- **Camera:** first measure, then remove the cost.
  - The likely cause is libwebrtc's V4L2 capability probe, `GetBestMatchedCapability`, which runs on every open. Reading the device list on every press and waiting for the first frame add to it.
  - The self-view also only starts after the server's slot request and LiveKit's publish.
  - A second press during the wait restarts the open instead of cancelling it.

**Tech Stack:** Rust; GPUI (vendored); `dilla-media` (libwebrtc via the vendored `webrtc-sys`, `dilla_camera.cpp`); LiveKit.

**Specs:**
- Stream volume: the "stream volume and mute" row of `docs/design/flows/06-voice.md` (line 32) is the binding design, and the right-click menu stays as it is.
- Camera: no spec change. The flow 06 states for camera full, refused and failed keep their copy.
- Evidence: `/tmp/claude-1000/s/733882895697/scratchpad/inv-share-volume.md` and `inv-camera-slow.md`.

**Runs on:** branch `feat/voice-panel`, after the voice-panel plan's Task 8, in one PR, as Jonas's fewer-PRs rule asks. It ships in the same release.

## Global Constraints

> The stream-volume and controls lines below describe the dropped Task 2 and do not apply. Review Focus 2 is void, and Review Focus 1 covers only the menu.

- **The volume setting:**
  - Stream volume is the existing per-user `Setting::StreamVolume { user, percent }`, 0 to 200, in this device's voice settings.
  - There is no new storage and no per-share key.
  - Mute is stream volume 0, and unmute restores the last value. That is the existing `menu::toggle_mute_for_me` behaviour.
- **The controls:**
  - The hover and focus range steps in 10s, as flow 06 says. The menu's slider keeps its existing step of 1.
  - The mute toggle is 40px, named `voice.streamMute`, uses `aria-pressed` semantics, and is accent-outlined while pressed. Its label never swaps.
  - The glyph is `volume-2`, and `volume-x` while pressed.
  - The range is named `voice.streamVolume`.
  - The controls show only on a **remote** screen tile **with sound**. The sharer's own tile never shows them, and a tile without sound keeps its no-sound mark instead.
  - A muted stream never shows the no-sound mark.
  - The controls show on hover and while keyboard focus is inside the tile. They are reachable by Tab in the tile's order, and Escape leaves them.
  - Use these strings if they exist in the strings sources; add them with the web's wording otherwise.
- **Deafen and pause:** both still hold the stream back. The controls change only the stored level.
- **Camera privacy:** a timing log line carries durations only. No device names, paths or ids.
- **Behaviour that stays:**
  - The camera is not published until the instance grants the share slot, as today. Only the local preview may start before that.
  - A refused slot (`voice.sharersFull`) stops the preview and shows the existing notice.
- **Code rules:** no `px(<digit>)` in `screens/`; use tokens. Run cargo with `CARGO_BUILD_JOBS=2`, `TMPDIR=/home/thim/.cache/dg`, one command at a time.

## Review Focus

1. **Stream controls and the full-screen view:** the menu and the hover controls both work in the full-screen tile view, which is exactly where the bug hid.
2. **A share that gains or loses sound mid-call:** the controls appear and go without a stale hover state.
3. **Camera pressed twice quickly:** the second press cancels the opening camera, and the camera ends up off.
4. **Camera refused by the instance** (sharers full) while the preview already shows: the preview stops and the notice says why.
5. **No camera, or a camera that is busy elsewhere:** the existing failure notice still shows within the open's timeout, and the button doesn't stay in its opening state.

---

### Task 1: The tile menu opens above the full-screen view

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/menu.rs:892` (the menu's deferred priority)
- Test: `clients/desktop/dilla-desktop/tests/voice.rs`

- [ ] **Step 1: Write the failing test.** Add `the_tile_menu_opens_over_a_full_screen_share`:
  - put a remote share tile in full screen (`toggle_tile_fullscreen`);
  - right-click it;
  - assert that the menu's "Stream volume" slider (its a11y name `callStage.menu.streamVolume`) is hit-testable at its own bounds' centre, meaning the menu is on top. Use the repo's existing hit-test helper in `tests/voice.rs`, if there is one; otherwise use whatever check the other overlay tests use.
- [ ] **Step 2: Run it.** It fails: the full-screen view occludes the menu.
- [ ] **Step 3: Fix the menu's layer.** Give the menu a priority above the full-screen view's 6. Use a named constant shared by both sites, so the order is explicit and can't drift again. Check the other deferred layers that must stay above the menu, such as tooltips and the toast, and keep their order.
- [ ] **Step 4: Run the voice tests.** They pass.
- [ ] **Step 5: Commit.**

### Task 2: (dropped)

Jonas, 2026-12-12: "Right-click only". The stream volume stays in the tile's right-click menu, and there are no hover
controls. Task 1 is the whole stream-volume fix.

### Task 3: Measure the camera open, then make it fast

**Files:**
- Modify: `clients/desktop/dilla-media/src/sources/camera.rs` (`open`: the timing line, device-list reuse)
- Modify: `core/vendor/webrtc-sys/src/dilla_camera.cpp:384-402` (Linux: no capability probe)
- Modify: `clients/desktop/dilla-desktop/src/screens/voice/session.rs` (`Opens::start` and `publish_share`: an opening state, cancel on a second press, the preview before the slot)
- Modify: `clients/desktop/dilla-media/src/room.rs:573,1903` (the self-view fed from the source, not from the publish feeder)
- Test: `clients/desktop/dilla-media/tests/capture.rs:236` (hardware, skips without a camera); session unit tests

- [ ] **Step 1: Measure first.**
  - Add one `debug`-level line in `camera::open`: `camera open: devices {}ms open {}ms start {}ms first-frame {}ms`, with durations only.
  - Add one in `publish_share`: `camera publish: slot {}ms publish {}ms`.
  - Run the hardware test, `cargo test -p dilla-media --test capture -- --ignored camera`. This machine has a USB webcam. Record the before numbers in the report. If the probe is not the big cost, say so and fix what the numbers show instead. The numbers decide the next steps.
- [ ] **Step 2: Write the failing tests:**
  - **Hardware:** the existing camera test asserts the first frame within 1500 ms of `open`.
  - **Session:**
    - `a_second_camera_press_while_opening_cancels`: the camera ends off and no second open starts.
    - `the_camera_button_shows_opening_until_the_first_frame`.
    - `the_self_view_shows_before_the_slot_is_granted`.
    - `a_refused_slot_stops_the_preview_and_says_sharers_full`.
- [ ] **Step 3: Remove the measured costs:**
  - On Linux, `start()` calls `StartCapture(wanted)` without `GetBestMatchedCapability`, and the actual size is read from the first frame. Other platforms keep the probe.
  - Reuse the device list from the last enumeration when the chosen device is still listed. Re-enumerate on a failed open.
  - Feed the self-view from the open source as soon as the first frame arrives, then request the slot and publish in the background.
- [ ] **Step 4: Run them.** The hardware test, `dilla-media`, and the session and voice tests pass. Record the after numbers next to the before numbers.
- [ ] **Step 5: Notes.** Add a line to the release notes in progress: "Camera opens in about N ms instead of M ms", with the measured numbers.
- [ ] **Step 6: Commit.**

### Task 4: The threads pane fills its column (Jonas, 2026-12-12, screenshots)

**The bug:** the threads pane is a fixed 340px, but its column, `shell-aside`, takes the shared aside width (224 to 448px,
resizable, clamped by the window). A wider column leaves a gap to the right of the pane; a narrower one pushes the pane
past the window edge, where its text is cut off. The members pane fills its column and doesn't have this bug. Evidence:
`/tmp/claude-1000/s/733882895697/scratchpad/inv-thread-pane-width.md`.

**Files:**
- Modify: `clients/desktop/dilla-desktop-ui/src/components/threads/pane.rs:205-206,302-303` (`.flex_none().w(width())`
  becomes `size_full()`), and `pane.rs:41` (`width()` goes, or becomes the column's width)
- Modify: `clients/desktop/dilla-desktop/src/screens/shell.rs:~1927`, which publishes `panes.aside` next to
  `reactions::set_log_width`, and `shell.rs:2297-2306`, which adds `overflow_hidden()` to `shell-aside`
- Modify: `clients/desktop/dilla-desktop/src/screens/threads/view.rs:715,1583,1819,2277` (wrap at the published aside
  width, not 340)
- Test: `clients/desktop/dilla-desktop/tests/threads.rs`

- [ ] **Step 1: Write the failing test** `the_threads_pane_fills_its_column_at_every_aside_width`. Use the `pane-open`
  fixture, click `thread-chip`, then:
  - focus `splitter-aside` and press End (448px): `thread-close`'s right edge is at the window's right edge minus the
    pane's padding;
  - press Home (224px): `thread-close`'s right edge is no further right than the window's;
  - at both widths, the pane's bounds equal the aside column's.
  Do the same for the thread list ("No threads yet") and for an open thread.
- [ ] **Step 2: Run it.** It fails: about 108px short at 448, about 116px past the edge at 224.
- [ ] **Step 3: Fix the widths.** The pane takes `size_full()`, the shell publishes the aside width, and the thread
  view's wrap widths read it. `shell-aside` clips.
- [ ] **Step 4: Run the tests.** The threads tests and the parity goldens pass. Re-bless only the goldens that show the
  threads pane, and view each one.
- [ ] **Step 5: Commit.**

### Task 5: A release post shows its title once

**The bug:** the Bot posts the release title ("Dilla desktop X", set at `desktop-release.yml:321`) and then the notes.
The notes start with the curated file's own `# dilla desktop X` heading, so the title shows twice: in the post and on the
GitHub release page.

**Files:**
- Modify: `scripts/desktop-gpui-release-notes.mjs`: drop the curated file's first line when it is a level-1 heading.
- Test: that script's existing test file, or a new `scripts/desktop-gpui-release-notes.test.mjs`.
- Check: the server's release notes path in `server-release.yml`. If it has the same doubling, fix it the same way.

- [ ] **Step 1: Write the failing test.** A curated file that starts with `# dilla desktop 0.2.0-alpha.99` gives
  notes with no level-1 heading; the second line onward stays byte for byte. A file without a leading heading is
  unchanged.
- [ ] **Step 2: Run it.** It fails.
- [ ] **Step 3: Implement it.**
- [ ] **Step 4: Run `node --test scripts/*.test.mjs` and `npm run check:release-notes`.** They pass.
- [ ] **Step 5: Commit.**

### Task 6: The history flake's test

Root cause, from `/tmp/claude-1000/s/733882895697/scratchpad/inv-history-flake.md`:
- The test's clock jump of 601s trips the gateway's liveness sweep, which closes every socket with a code that can't
  be resumed.
- Eir's READY then unparks the NOT_CLAIMANT envelope, and the envelope is checked again. Up to 3 checks are allowed.
- The product is correct: the claimant check comes before any download.

- [ ] **Step 1: Make it fail every time.** In `clients/desktop/dilla-client/tests/history.rs`, after `lapsed_share`,
  call `ready_again(&g.e)` and wait until NOT_CLAIMANT is 2. The old assertion now fails every time.
- [ ] **Step 2: Fix the assertion.** In `an_envelope_from_a_non_claimant_is_ignored`, NOT_CLAIMANT is the only key,
  and its count is between 1 and 3. Keep `parts_fetched() == 0` and the nothing-shared checks. Update `lapsed_share`'s
  doc comment to say the clock jump closes every socket.
- [ ] **Step 3: Run the history tests with `--ignored`, then commit.**

### Task 7: The AFK page shows the server's current timeout (Jonas, 2026-12-12, screenshots)

**The bug:** Server settings is set to 15m, but the AFK page still says "After 60 minutes without transmitting…". The
client holds two copies of the AFK settings:
- `server_admin.afk`, which a save updates (`dilla-client/src/features/server_admin.rs:1427-1435`);
- `ring.afk`, the snapshot the AFK page reads (`ring.rs:1609-1640`). It is read again only on READY, through
  `afk_stale` (`client.rs:2565`).

So the page shows the old timeout until a reconnect.

**Files:**
- Modify: `clients/desktop/dilla-client/src/features/server_admin.rs` (the save marks the AFK snapshot stale, or
  patches its timeout)
- Possibly modify: `dilla-client/src/features/ring.rs`, and the gateway-event handling, if the instance announces a
  change of AFK settings to members (find out in Step 1)
- Test: `clients/desktop/dilla-client/src/client/tests.rs` (`ring.afk` pattern at ~1556), plus a dillad test in
  `dilla-client/tests/` if other members are affected

- [ ] **Step 1: Find out how members learn of a change.** Check whether the instance announces a change of AFK
  settings to the community's members:
  - **Server:** `internal/api/afk.go` (`WithAFKNotify` / `StructureNotifier`) and the AFK settings handler.
  - **Client:** whether that event is handled.
  Record the answer in the report. If no event exists, other members see the new timeout only on reconnect. Rule on
  whether to add one; that may need a server change, which must stay compatible with old clients.
- [ ] **Step 2: Write the failing tests:**
  - `saving_the_afk_timeout_updates_the_afk_page`: the admin's own snapshot shows the new timeout right after the
    save, with no reconnect.
  - If Step 1 finds an event: `a_member_sees_a_changed_afk_timeout` (dillad).
- [ ] **Step 3: Run them.** They fail.
- [ ] **Step 4: Fix it.**
  - After a successful save, patch `ring.afk[community]`'s timeout in the same publish, or mark it `afk_stale` and
    reload. Patching is preferred, so there's no flicker.
  - Handle the event for other members, if one exists.
- [ ] **Step 5: Run `dilla-client`'s tests, the ring and afk_row tests, and `cargo test --test afk_row`.** They pass.
  Commit.
