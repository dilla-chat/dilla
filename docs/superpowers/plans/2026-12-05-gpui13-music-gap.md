# gpui13: gapless Bot music between tracks, plus Homelab follow-ups

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`)
> syntax.

**Goal:** When one queued track ends, or a person skips it, the next track continues on the same stream. Today the Bot
publishes a new stream, which leaves about 1.7 s of silence plus a re-subscribe. The batch also clears the small
follow-ups from the gpui12 deploy.

**Architecture:** The Bot's music Pool (`internal/bot/music/livekit`) holds the live stream from the moment an advance or
skip begins until the next track joins or fails, bounded in time. The next track joins with `keyTo` and the stream's
feed switches, so `bot music track switch` is logged.

**Tech Stack:** Go (dillad Bot runtime), LiveKit server SDK, SFrame (E2EE), POSIX sh installer docs.

**Spec:** none written. This is a bug fix to the shipped #214 design (commit 05c6400c0, "bot: queued tracks play
through one stream"), whose intent is the spec: queued tracks play through one stream. Root cause was investigated on
2026-12-05 from live CT 144 evidence; findings are summarised in Task 1.

## Global Constraints

- Flakes are bugs: no sleeps, retries or raised timeouts in tests. Use fake clocks and explicit synchronisation.
- E2EE:
  - SFrame counters never repeat.
  - A held stream's silent frames go out under the current epoch only.
  - An epoch change or a member removal during a hold ends the hold or rekeys before any further frame.
  - Never log item ids, titles, URLs, queries, names or keys.
- Commit with `git commit --only <paths>`, never `git add -A`. One cargo or go build at a time.
- Before pushing, run `npm run ci:local -- --changed --keep-going`.
- User docs and release notes are part of the batch.

## Review Focus

1. A hold that never ends (the next start hangs or panics) leaves an empty publication. It must time out (bound: 3 s)
   and unpublish.
2. Epoch change during a hold: silent frames under a stale epoch after a member is removed.
3. Skip during a hold, and stop/leave during a hold: no double unpublish, no leaked reference, no counter reuse.
4. Two advances in quick succession (skip, skip): at most one hold, refs balanced.
5. The Bot is alone, or the call ends during a hold: the hold ends with the call, with no publish into a dead room.

---

### Task 1: The Pool holds the live stream across an advance or skip (opus build, opus review)

**Root cause** (file:line from the investigation at e067159fc):
- `supervisor.advanceOnInputEnd` (supervisor.go:1198-1221) starts the next track while the old one's queued tail plays.
  The tail is at most 1 s (provider queue of 50 × 20 ms samples, music_runtime.go:529).
- The next start takes its stream reference only at `pool.go:414-417`. By then it has already run call_token,
  call_fields, provider_check, provider_pcm and encoder (session.go:277-334), and call_catch_up, media_epoch,
  counter_reserve, room_connect and waitSlot (pool.go:323-375). That took 1.74 s live.
- Meanwhile the tail drains, and `monitorPooled` → `finish` → `unpublish` → `releaseStream` drops the references to 0
  and unpublishes (stream.go:249-263). `joinStream` then finds no stream and calls `newStream`.
- Skip (supervisor.go:532-541, `closePlaybackLocked` 1301-1316) closes the old playback before starting the next, so
  every skip republishes too.

**Files:**
- Modify: `internal/bot/music/livekit/pool.go`, `internal/bot/music/livekit/stream.go`,
  `internal/bot/music/supervisor.go`
- Test: `internal/bot/music/livekit/pool_drain_test.go`, `internal/bot/music/supervisor_drain_test.go`

**Interfaces:**
- Produces: on the Pool, a hold the supervisor takes before `advanceLocked` and before a skip's close, released when
  the next start joins the stream, fails, or times out after 3 s, or when the call or epoch ends. The builder picks the
  exact name and signature; record it in the report.
- While a hold is live, `releaseStream` keeps the stream published. The empty feed sends encrypted silent frames, as
  05c6400c0 already does between tracks.

- [ ] **Step 1: Red tests**
  - `TestNextTrackSlowerThanTheTailKeepsOneStream`: track A's feed drains fully (A's `Done()` closes) before B's start
    returns. Make B's start slow with a blocking `OptionsFor` or `CatchUp`. Assert `publishCount() == 1`, 0
    unpublishes before B attaches, exactly one `bot music track switch` line, and SFrame counters strictly increasing
    across A's last frame, the silent frames and B's first frame.
  - `TestSkipKeepsTheStream`: skip with a next track queued. One publication, one switch line with `cut=true`.
  - `TestAHoldWhoseStartNeverJoinsUnpublishesAfterItsBound`: fake clock; B's start blocks past 3 s. The stream
    unpublishes, refs return to 0, and no frame is sent after the unpublish.
  - `TestAnEpochChangeDuringAHoldSendsNothingUnderTheOldEpoch`: an epoch watch event during a hold ends the hold, or
    rekeys before the next silent frame. Assert no frame under the old epoch after the change.
  - `TestAFailedStartReleasesTheHold`: B's start errors, then the stream unpublishes and refs return to 0.
  - Review Focus 3 to 5: skip then skip, stop during a hold, call end during a hold. Refs balance and nothing is
    published into a dead room.
- [ ] **Step 2: Run** `go test ./internal/bot/music/... -run 'Hold|Tail|Skip|Epoch|FailedStart' -race -count=3`.
  Expected: the new tests FAIL, with 2 publications and no switch line.
- [ ] **Step 3: Implement the hold.** Take it at the start of the advance or skip. Release it on join, failure, the 3 s
  bound, call end or epoch end. The joining start's `keyTo` keeps rekeying before it attaches.
- [ ] **Step 4: Run** the Step 2 command, then `go test -race ./internal/bot/...` and `go vet ./internal/bot/...`.
  Expected: PASS.
- [ ] **Step 5: Update the Rust e2e.** `bot_next_queued_track_gap_is_under_150_ms` (dilla-media/tests/call.rs:480)
  gets a slow-start variant if its harness allows one. If not, say so in the report.
- [ ] **Step 6: Commit** `bot: a queued or skipped track continues on the same stream when its start is slower than the
  tail`.

### Task 2: A clean helper shutdown is not an error (sonnet build, sonnet review)

**Files:** `internal/bot/helper/client.go:486`, `internal/bot/helper/close_reason_test.go`.

- [ ] Red test: a close with reason `shutdown` and exit status 0 logs `bot native helper closed` at INFO. Every other
  reason or non-zero exit still logs at ERROR.
- [ ] Implement the level choice. Run `go test -race ./internal/bot/helper/`.
- [ ] Commit `bot: a clean helper shutdown logs at info`.

### Task 3: Docs and CI follow-ups (sonnet build, sonnet review)

- [ ] `docs/deploy/releases/v0.1.0-gpui12.md`: `dilla-bot-core` and `dilla_core_wasi.wasm` change bytes in gpui12,
  even though the Bot's source is unchanged, so their `.prev` files are real rollbacks again.
- [ ] Deploy docs: the database copy is taken only before a migration (`<db.path>.pre-migration-<unix time>`); an
  upgrade with no migration takes none. Find and correct any line that implies a fresh backup always precedes the
  running version (grep `docs/deploy` for backup).
- [ ] ci:local: the `go vet`, `golangci-lint` and `govulncheck` lanes use `scripts/go-shard.mjs` `moduleRoots()`, not
  `./...` (scripts/ci-local-plan.mjs:49, 55, 56). Make the same change in `.github/workflows/server.yml` lines 298,
  501 and 515, and keep `scripts/check-ci-workflow.mjs` consistent. Run `node --test scripts/` and the
  `check:ci-workflow` script.
- [ ] Commit each separately.

### Task 5: Opening a DM marks it read (sonnet build, sonnet review)

Jonas, live on 2026-12-05: "reading PMs dont mark them as read". After he opens and reads a DM, both the unread
badge/count and the bold row stay.

**Root cause** (desktop only, since #173):
- `focus_dm` (clients/desktop/dilla-desktop/src/screens/shell.rs ~713-729) never calls `client.focus(Some(dm))`, unlike
  `focus_channel` (~702). So `Update::Focus` → `read_focused` → `read_to_head` → `core.mark_read` never runs for a DM.
- `Route::Dms` and `Route::Dm` never call `focus(None)` / refocus either. The server channel opened last stays focused,
  so its new messages are marked read without being seen.

**Files:** `clients/desktop/dilla-desktop/src/screens/shell.rs`; tests in `clients/desktop/dilla-desktop/tests/` (the
`notify.rs` / `dms.rs` automation style).

- [ ] Red tests:
  - Opening a DM (`navigate(Route::Dm(dm))`) clears its unread: `unread_of(dm) == 0` and the home DM badge count is 0.
  - With the DM open, a new message from the peer stays at 0 unread.
  - On the DM list (`Route::Dms`), and after leaving a server channel for a DM, a new message in that previously open
    channel counts as 1 unread.
  - Drive these through the shell's real navigation, not by calling `client.focus` / `mark_read` from the test.
- [ ] Fix:
  - `focus_dm` calls `client.focus(Some(dm))` the way `focus_channel` does.
  - Every route that shows no conversation (`Route::Dms`, and any other such route) calls `client.focus(None)`, as
    `Route::Activity` already does.
  - Prefer one place where every route change sets focus.
- [ ] Run the new tests and the desktop shell/notify/dms suites (`--features automation`), with narrow cargo targets and
  `CARGO_BUILD_JOBS=2`, then clippy.
- [ ] Commit `desktop: opening a DM marks it read, and a list with no conversation open focuses none`.

### Task 6: The slash-command argument field shows its caret (sonnet build, sonnet review)

Jonas, live on 2026-12-05, with a screenshot: after `/play`, the `query-or-url` argument chip shows the typed text
("asfda") but no input marker (caret).

**Files:** `clients/desktop/dilla-desktop/src/screens/commands/chips.rs`. Compare how `screens/composer.rs` and
`screens/messages/composing.rs` draw the caret.

- [ ] Find why the active argument chip draws no caret. For example: the chip renders its text as a label rather than
  a focused input, the caret is drawn only for the main composer, or the caret's colour matches the chip's background.
- [ ] Red test: the active argument chip draws a caret at the end of its text, and at the cursor position after
  left-arrow. Use the a11y/probe tree or a native golden of the `/play` chip with text, whichever the crate already
  uses for the composer caret.
- [ ] Fix:
  - The caret blinks like the composer's.
  - It uses the composer's caret colour, which contrasts with the chip (WCAG 1.4.11, 3:1).
  - It respects reduced motion as the composer does.
- [ ] Re-bless only the goldens this changes, and prove each diff is only the caret.
- [ ] Commit `desktop: a command's argument chip shows its caret`.

### Task 7: Voice activity sends nothing between words, as the web app did (opus build, opus review)

Jonas, live on 2026-12-05: "we hear noise from the keyboards without the other person lighting up as sending. We
shouldnt send all the time … We need to fix it properly. It worked before in the web version."

Both people run alpha.12 in voice activity mode. Keyboard clicks and constant background get through, unchanged since
before alpha.12.

**Root cause** (investigated at the tag `desktop-gpui-v0.2.0-alpha.12`):
- alpha.12 ported only the web client's *level* gate (`dilla-media/src/gate.rs`), whose auto line is floor + 15 dB,
  holding 300 ms. Real key clicks are over that line, and typing faster than every 300 ms keeps it open, so the room
  goes out between clicks too.
- The web client's primary gate was **RNNoise's voice probability**: `packages/media/src/audio/gate.ts` `VoiceGate`
  opens at ≥ 0.6, stays while ≥ 0.3, and closes after 300 ms under 0.3. It runs on every frame with a 20 ms onset delay
  (`rnnoise-worklet.ts:141-164`, `onset-gate.ts`), with the level gate in series after it (`DillaInputStage`).
  - It ran in voice activity whatever the noise setting, and failed closed until the model loaded.
  - For Enhanced it used `lookahead-gate.ts`.
- The desktop has no counterpart.
- T7's tests used clicks 5 dB *under* the line (room.rs ~3530, tests/call.rs ~1410), so they could not see this.

**Files:**
- `clients/desktop/dilla-media/src/gate.rs`, `noise.rs`, `capture.rs` and `room.rs` (`InputStage`).
- `Cargo.toml` / `Cargo.lock`: add `nnnoiseless`, the pure-Rust RNNoise port (BSD-3), for the per-frame voice
  probability.
- Tests in `dilla-media/src/` (gate tests) and `dilla-media/tests/call.rs`.

- [ ] Red tests, through the production path (`call_options(VoiceValues::default())`, `Mic::Pcm` through the same
  `Feeder`/`InputStage` as a device):
  - Room noise at −60 dB, plus key clicks every 120 ms: 2-3 ms impulses peaking near −10 dBFS, i.e. **over** the level
    line. The receiver gets ≥ 95 % empty/DTX frames and no decoded audio with content.
  - Then a voiced speech recording (a short test fixture, not a sine): it is sent, and resumes within the onset delay
    plus one frame.
  - A unit test of the same clicks through `Feeder::frame`.
  - Fail closed: before the voice model is ready, voice activity sends nothing.
  - Push to talk still bypasses every gate.
- [ ] Implement the web `VoiceGate` (0.6 / 0.3 / 300 ms, 20 ms onset delay) ahead of the existing level gate, in
  series, with the same values as `gate.ts` / `onset-gate.ts`, cited in comments. The voice probability runs in voice
  activity for every noise setting:
  - **Lightweight/Off:** after the libwebrtc suppressor.
  - **Enhanced (DeepFilterNet):** on the raw frame with the lookahead behaviour of `lookahead-gate.ts`.
  - Resample to RNNoise's 48 kHz/480-sample frames as needed. No allocation per frame on the audio thread.
- [ ] The own speaking indicator stays as it is unless a test shows it lit while the gate is closed. Never log audio
  content.
- [ ] Run the dilla-media tests and the call e2e (narrow targets, `CARGO_BUILD_JOBS=2`), then clippy and `cargo deny`
  (or the repo's licence check) for the new crate.
- [ ] Commit `media: voice activity gates on speech, as the web app did, so key clicks and the room are not sent`.

### Task 8: Dialogs show one Cancel, and their hints wrap (sonnet build, sonnet review)

Jonas, live on 2026-12-05, with a screenshot of Server settings → Channels → New category. The dialog has two Cancel
buttons, and its hint ("Up to 100 characters … A category groups ch…") runs past the dialog's right edge.

**Cause, read at HEAD:**
- `category_dialog` (screens/server_settings/body/draw.rs ~1060-1111) passes `t("admin.cancel")` to `Dialog::new` as
  its built-in first footer button (dialog.rs ~97, 431-456), and *also* adds its own `category-cancel` footer button.
- Its `TextField` has `.hint(...)` but no `.hint_width(...)`. text_field.rs ~217 says a dialog body must pass the
  field's width so the hint and note wrap.

**Files:** `screens/server_settings/body/draw.rs`, plus any other dialog call site with the same faults.

- [ ] Audit all `Dialog::new` call sites (about 46 in `dilla-desktop/src`) for:
  - (a) an extra Cancel/close footer button that duplicates the built-in one;
  - (b) a `TextField`/textarea with a hint or note but no `hint_width` inside a dialog body.
  - List them in the report.
- [ ] Red tests:
  - The category dialog has exactly one button labelled Cancel (a11y/probe tree).
  - Its hint's bounds lie inside the dialog panel, so it wraps: use `debug_bounds`, as dialog.rs's tall-dialog test
    does.
  - Add the same for any other dialog the audit finds.
- [ ] Fix:
  - Remove the duplicate buttons. Keep the built-in one, and give it the busy guard the custom one had (closing is
    refused while busy), if the built-in one lacks it.
  - Pass `hint_width` from the dialog's body width.
- [ ] Re-bless the affected goldens only, proving each diff is the removed button or the wrapped hint.
- [ ] Commit `desktop: dialogs show one Cancel, and a field's hint wraps inside the dialog`.

### Task 9: Private channels carry a lock in the list; access rows open with a chevron (sonnet build, opus review)

Jonas, live on 2026-12-05, sent screenshots. `#jimbo's-guns` is private but looks like `#general` in the list. Its
"Who has settings here" rows (@everyone, op, randy) draw `[ ]` boxes, which reads as "everyone has access".

Investigated: there is **no leak**. Private means an @everyone overwrite denying view_channel, and the server enforces
it (internal/api/perm.go:166-214, channels.go:1056-1069, 1219-1243). The faults are desktop UI only.

Jonas's decisions:
- a lock in the **channel list only**, not the header;
- rows with a **chevron only**.

**Cause and files:**
- The rows use `.pressed(shown)` (screens/server_settings/body/draw.rs ~816). That is the toggle API, and
  `dilla-desktop-ui/src/components/button.rs:292-297` always draws `[ ]`/`[x]`.
  - Web (`packages/web/src/screens/admin/ChannelPermissions.tsx:222`) used `aria-expanded` with no mark.
  - `select.rs:172` shows the expanded pattern already in the UI crate.
- The list has no private state:
  - `dilla-client/src/state/channels.rs:36-50` has no field, and `screens/channel_list.rs` ignores overwrites.
  - `is_private` exists in `features/server_admin.rs:110`.
  - Overwrites load only in settings (`server_admin.rs:1442`), but the server lets any member read the overwrites of
    channels they can see (`roles.go:361`).

- [ ] Red tests:
  - A Button with a new expanded state sets the a11y expanded flag and draws no `[ ]`/`[x]`.
  - The permission rows contain no `[ ]`/`[x]`, show a chevron (right when collapsed, down when open), and opening
    @everyone shows View channel = Deny.
  - A channel whose @everyone overwrite denies view draws a 12 px lock after its name in the channel list, with the
    accessible name "private". A public channel draws none.
  - The lock appears without opening settings: from a fresh login, and after another admin makes a channel private.
- [ ] Implement:
  - `Button::expanded(bool)`: chevron, a11y expanded, no mark. Use it at draw.rs ~816.
  - A `private: bool` on the client `Channel` state, derived with `is_private` from the overwrites. Load them when a
    server opens and keep them current on the overwrite events the client already receives (find them; if none
    exist, refresh on channel update events).
  - The lock goes in `channel_list.rs`, using the icon set's lock (`dilla-icons` lock glyph), in muted colour.
  - It is not added to the header.
  - Never log channel names or ids.
- [ ] Re-bless only the affected goldens, proving each diff is the lock or the chevron.
- [ ] Commit `desktop: a private channel shows a lock, and access rows open with a chevron`.

### Task 10: Text-channel names are slugs (sonnet build, sonnet review)

Jonas, live on 2026-12-05, asked "should channel names really have ' in them?" He chose **slug text channels**.

**Rule:**
- A text channel's name is lowercased, and runs of whitespace become `-`.
- Only Unicode letters, digits, `-` and `_` are kept; everything else is dropped. So "Jimbo's Guns" becomes
  `jimbos-guns`.
- Leading and trailing `-` are trimmed, and repeated `-` collapse to one.
- The name is applied **live while typing** in the create and rename fields, so the person sees what they will get.
- Voice channels and categories stay free text.
- Existing names are left as they are; a rename of an old channel slugs the new name.

**Scope:** desktop client only (create channel, rename/edit channel); the server is unchanged.

**Files:** a pure `slug_channel_name(&str) -> String` in dilla-client (next to the other channel helpers), used by the
create-channel flow (`create.channel.*`) and the edit dialog (screens/server_settings/body/draw.rs and its state).

- [ ] Red tests:
  - Unit: "Jimbo's Guns" → `jimbos-guns`; "  a  b  " → `a-b`; "--x--" → `x`; "Café_2" → `café_2`; an emoji-only name
    → empty, which is refused with the existing empty-name error.
  - Create and rename of a text channel send the slug.
  - A voice channel or category keeps "Jimbo's Pond".
- [ ] Implement:
  - Apply the slug to the field's value on input, so the caret stays at the end.
  - The name hint says what happens, e.g. "Lowercase letters, numbers, - and _. Spaces become -." (strings.rs).
  - Never log names.
- [ ] Commit `desktop: text-channel names are lowercase slugs, as you type`.

### Task 11: A voice channel's right-click menu has the channel's actions (sonnet build, sonnet review)

Jonas, live on 2026-12-05, with a screenshot: "right clicking a voice channel doesnt give the context menu to change
stuff?" Right-clicking Stark's Pond, while he is in its call, shows only "call code".

**Cause:** `menu_items` (screens/shell.rs ~1130-1140) is copied from the web `rowMenu`. A voice row (kind 1) gets only
the call code while this device is in its call, and nothing otherwise. The AFK row and categories get nothing.

**Ruling (controller):** mirror the text row's layout.
- **Voice row** (all of these only when the item applies):
  1. Join call, or Leave call.
  2. Call code, when in the call.
  3. Separator, then Mute and the notify modes, if the client keeps notify settings for voice channels (skip if it
     doesn't).
  4. Separator, then Edit channel for managers (`can_manage_channels`) and Copy link.
- **AFK row:** Edit channel for managers (only its name is editable, as the server enforces).
- **Category row:** Edit category for managers, if the edit dialog supports categories; otherwise none.
- A row whose menu would be empty opens none, as today.

**Files:** `screens/shell.rs` (`menu_items`, `choose`), and the shell tests near ~3369.

- [ ] Red tests:
  - A manager's voice row outside its call lists Join call, Edit channel and Copy link.
  - Inside the call it lists Leave call and Call code first.
  - A non-manager's list has no Edit.
  - The AFK row lists Edit channel for a manager.
  - Choosing Edit opens the same edit dialog the text row opens.
- [ ] Implement, reusing the existing handlers for the voice row's join and leave, `edit` and `link`.
- [ ] Commit `desktop: a voice channel's menu joins, leaves, edits and copies its link`.

### Task 12: The AFK-move notice goes away (sonnet build, sonnet review)

Jonas, live on 2026-12-05, with a screenshot asked "why is this still here?". The call stage shows an info line
"You went AFK on another device." long after the event.

**Cause:**
- `RingState::afk_notice` is set when an AFK read announces a move (dilla-client features/ring.rs ~1638-1642). Only
  `dismiss_afk_notice` (~1680) clears it, and **nothing calls it**.
- So any move notice (reasons 2 "elsewhere", 3 "taken over", 4 "moderator moved", 5 "disconnected", and the default
  "moved for inactivity") stays on the stage forever. The doc comment says "shows once".

**Behaviour, controller's ruling, matching "shows once":**
- The notice clears when this device joins any call, and when the person comes back from AFK.
- It also clears when the person dismisses it (a close button on the line, keyboard reachable, with an accessible
  name).
- It also clears on its own after 10 s, using the app clock, not a sleep.
- Find what the web app did (packages/web or packages/client: search `afkNotice` / `afk.elsewhere`) and match it if it
  differs. Report what you found.

**Files:** `dilla-client/src/features/ring.rs`, the voice stage notice (`dilla-desktop/src/screens/voice/mod.rs`
~7480-7520, `stage_notice`), and `screens/ring/mod.rs` `afk_moved`.

- [ ] Red tests:
  - After a notice, joining a call clears it.
  - Coming back clears it.
  - The dismiss button clears it.
  - It expires after 10 s on a test clock.
  - A new move after a clear shows again, with its seq bumped.
- [ ] Implement it with the existing clock (`self.clock` in the shell / client tick), with no sleeps.
- [ ] Commit `desktop: an AFK move's notice clears on join, return, dismiss or after ten seconds`.

### Task 4: Release notes, user docs, ci:local, push (controller)

- [ ] `docs/deploy/releases/v0.1.0-gpui13.md`, with no migration. The desktop is unchanged unless other work joins.
- [ ] `docs/user` on the Bot: songs play back to back with no gap, including on skip.
- [ ] Whole-branch review (opus) with Review Focus 1 to 5, then one fix wave.
- [ ] ci:local, push, PR, merge, tag `v0.1.0-gpui13`, release, tell Homelab.
- [ ] **Needs Jonas:** queue two YouTube tracks with the Bot and listen across the change. Expect no gap, and skip with
  no gap.
