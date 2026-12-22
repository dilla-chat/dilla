# After-reset batch: four live bugs and the App sounds volume

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** fix four bugs Jonas hit live on desktop alpha.45 / server 0.5.1, and add his App sounds volume slider.

**Architecture:** one branch, `fix/after-reset-batch`, with one commit series per task and one PR. The root causes come from four
read-only investigations, kept in the git-ignored `.superpowers/after-reset/` (`history.md`, `voice.md`, `snow.md`, `bot.md`). Each
task names the sections of its report to read. Each report has file:line evidence, so read the cited code rather than guessing.

**Tech stack:** Rust (GPUI desktop `clients/desktop/*`, `dilla-media`, the sync engine in `dilla-client`), and Go (`internal/bot`).

**Spec:** there's no design doc. The authority is Jonas's words and answers (2026-12-20 and 2026-12-21, quoted below), plus the
reports. Rulings are in `.superpowers/seasonal-effects/plan.md`.

## Global constraints

- **Logging:** never log E2EE content, keys, ids, device names, paths, URLs, titles, app names or who is speaking. A log line holds
  status codes and counts only.
- **Release:** no version bumps, release notes or tags. Jonas holds releases until he says go.
- **Git:**
  - Commit with `git add <paths>` then `git commit -s --only <paths> -F <msgfile>`, with these trailers:
    `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and
    `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`.
  - Never use `add -A`, stash, amend, rebase or `--no-verify`.
  - No compound shell commands. Write message files under `/home/thim/.cache/dg/`.
- **Building and testing:**
  - Builds use `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- <cmd> --locked`.
  - Run only the tests of the files you touched. CI runs the rest. Run `cargo fmt` on your own files.
  - After building, prune `target/*/incremental`.
- **Copy:** user-visible strings live in `dilla-desktop/src/strings.rs`. Use plain, short English.
- **Worktree:** never touch anything outside `/home/thim/Repositories/dilla`.

## Review focus

1. **Locked-channel catch-up must not loop.** A group whose catch-up keeps failing (a permanent 403, or one that left state 2)
   must stop retrying, or back off to 5 min. It must never spin.
2. **The ring must not stick on.** After a closed gate, DTX comfort noise or packet-loss concealment (PLC) must stay under
   `RING_RMS`, or every ring stays lit (voice.md D).
3. **The stricter gate must not clip normal speech.** `speech_frames()` at 0 dB must still be sent at ≥ 25 % of frames, the
   existing bar.
4. **Snow piles on dialogs:**
   - a popover opened inside a dialog must be above the dialog's pile;
   - the pile must disappear with its dialog (no orphan pile).
5. **App sounds volume at 0 % is silent everywhere:** cues, the ring, and the About theme both outside and inside a call.

---

### Task 1: Locked-channel backlog: retry until read (opus)

Read `history.md` in full. Jonas, 2026-12-20: members who had the app closed saw no history in a locked channel until a new
message arrived.

**Files:**
- `clients/desktop/dilla-client/src/sync/mod.rs` (the ready loop at about lines 945-970, `catch_up_ended` at about 1174-1280,
  `apply_hook` at about 1296-1377, `open_row` and `open_channel` at about 2116 and 3533);
- `src/client.rs` (`read_faults`);
- `src/sync/tests.rs`;
- `tests/sync.rs`.

**Changes:** make fixes 1-4 from history.md §3. Leave out the optional fix 5.
- A per-group "backlog owed" mark, retried on a backoff of 5 s doubling to 5 min, cancelled on stop. It's cleared only when a
  catch-up ends `Read` or the group leaves state 2.
- A heal-check failure other than 404 is logged as `status`/`code` only, and arms the retry.
- The heal-state `next_seq` is the target: a group still below it after a catch-up stays owed.
- A removal-feed failure in `apply_hook` no longer stops the catch-up. The rest of the pages are read, and the group is reported to
  the `RemovalGate` as transient, so its timeline stays hidden until the feed is read. That keeps the privacy rule. The apply-time
  feed read gets its own trust retry.
- Opening an active channel calls `request_catch_up`.

**Tests:**
- [ ] `sync::tests::a_failed_heal_check_is_retried_without_a_new_frame`: a scripted server answers the first heal-state with 503
  and counts message reads. A second heal and catch-up must run within the backoff. Fails before the fix.
- [ ] `sync::tests::a_failed_catch_up_page_is_retried`: the same, with a 503 on the first `messages` page.
- [ ] `sync::tests::a_group_that_left_is_not_retried`: once the group is out of state 2, no further reads (Review focus 1).
- [ ] `tests/sync.rs::a_locked_channel_backlog_shows_after_restart_without_a_new_message` (ignored, needs dillad):
  - Setup: a and b share an open channel and a private channel b can see (see `tests/members.rs:702`).
  - Drop b's `Client`, a posts 3 messages in each, then b restarts on the same store.
  - Arm the new `read_faults::fail_next_catch_up(device, group, 1)` for the private group.
  - Assert `bodies_from` both channels equals the 3 messages within 20 s, with no further post.
- [ ] A variant of the above with `fail_next_feed_reads_with(private, 2, 503, "E_UNAVAILABLE")` instead.

### Task 2: The ring follows the audio played (opus)

Read voice.md part A and part C tests 7-10. Jonas: "people are sending audio without being lit up with a green ring, this
cannot happen." The cases were a dishwasher and a short burst.

**Changes:** make fixes A.4 steps 1-6 and step 8.
- A post-gain, per-stream level is taken in `PlayoutSink::mix`, real-time safe with atomics only.
- A `RingDetector` per device in `dilla-media` takes the max over the device's streams. It turns on at the first 10 ms frame
  ≥ `RING_RMS = 0.001` (-60 dBFS), and turns off after `RING_HOLD_MS = 300` with every stream under the line.
- It's published as `Call::remote_speaking()`, a `watch<BTreeSet<device>>` that changes on edges only.
- Playout and ring are gated on the same verified check. A device that stops being verified loses its ring at once.
- The desktop reads `remote_speaking()`. The remote `Speaking`/`SpeakingDetector` is removed.
- The own ring uses the same rule on the sent 10 ms frames.
- Screen-share audio lights the person's ring. That's Jonas's rule: "any audio played from a participant".
- Step 7, the roster race, is accepted and documented in a code comment. No change.

**Tests:** voice.md C items 7, 8, 9 and 10, with those exact names.
- [ ] If `dtx_silence_decodes_under_ring_rms` fails at 0.001, set `RING_RMS` to 0.002 and note it in the report.

### Task 3: A stricter voice gate (opus)

Read voice.md part B and part C tests 1-6. Jonas: "we could hear another member when he was out in the kitchen."

**Changes:** make B.4 items 1-6, with these values:
- **Level gate:** measured before NS and AGC2. Split the APM: module A is HPF + AEC3, where the level is tapped; module B is NS +
  AGC2. The level is carried as `MicFrame::level_db`.
  - Ruling: if the vendored `webrtc-sys` can't run two APMs, cap AGC2 instead (`max_gain_db` 15,
    `max_output_noise_level_dbfs` -60). Record that in the report.
- **Floor:** the 20th percentile of frame dB over 3 s, rising at most 3 dB/s, falling at once.
- **Line:** `AUTO_MARGIN_DB = 18`, clamped to [-55, -30].
- **Attack:** opens on 2 of the last 3 frames, with the lookahead one frame longer.
- **Holds:** `HOLD_MS = 200`.
- **Voice gate:**
  - `OPEN_AT = 0.85` and `CLOSE_AT = 0.5`;
  - it closes after 400 ms with no frame ≥ `OPEN_AT`;
  - `VOICE_HOLD_MS = 200` and `ONSET_FRAMES = 3`.
- **Unchanged:** B.4 item 7 (NS strength) and manual mode.

**Tests:**
- [ ] voice.md C items 1-6, with those exact names.
- [ ] Item 4's live-chain feeder.
- [ ] The existing `speech_frames()` ≥ 25 % bar still passes (Review focus 3).

Task 3 runs after Task 2 lands, because both touch `room.rs`.

### Task 4: Snow under every overlay; piles stay on dialogs (sonnet)

Read `snow.md`. Jonas: "the popup is not over the fallen snow". On 2026-12-21 he answered **"Keep piles on dialogs"**.

**Changes:**
- Make fix A, the tree-level snow canvas between the video layer and `top`, and delete `EFFECTS_PRIORITY`. Every overlay and the
  toast are then above the falling snow.
- **Ruling:** the dialog and popover piles (`LedgeKind::Dialog` and `Popover`) stay. Each is painted by that overlay's own ledge
  element, inside the overlay's deferred subtree, as its last child. The pile then paints above its overlay's box, and a popover
  opened later (higher priority) paints above that pile.
- The falling flakes and the layer-0 piles are painted by the tree-level canvas only. The overlay piles' heights come from the same
  store the layer simulates. Only who paints a pile changes.
- Snow.md fix B is **not** done: the ledges with `layer > 0` stay.

**Tests:**
- [ ] `effects.rs::snow_is_painted_under_every_overlay`: use the paint-order probe from snow.md "Tests", covering the stats popover,
  a dialog, an action menu, the palette and the toast.
- [ ] `effects.rs::a_dialogs_pile_paints_above_the_dialog`.
- [ ] `effects.rs::a_popover_inside_a_dialog_is_above_the_dialogs_pile` (Review focus 4).
- [ ] `effects.rs::a_closed_dialog_leaves_no_pile`.
- [ ] The existing picture and occluder tests listed in snow.md still pass.

### Task 5: The music Bot says why it can't play (sonnet, Go; runs in parallel with the Rust tasks)

Read `bot.md`.

**Changes:**
- In `music_interactions.go` `handle` (the lookup at about l.231 and its twin at about l.538), a 404 `*client.APIError` from
  `CurrentCall` returns `Status: interactionStatusUnavailable` with a `Note`, logged as `reason=channel_not_visible`.
- A Bot that can see the channel but lacks Connect or Speak gets its own `Note`, with `Status: interactionStatusForbidden`. Split
  `CanUse`'s bool, or check `BotCanSpeak` first.
- Exact texts:
  - "I can't play in this channel because I'm not a member of it. Add me to this private channel with permission to view, connect
    and speak, then try /play again."
  - "I can see this channel but I'm not allowed to join or speak in its call. Give me the Connect and Speak permissions here, then
    try again."
- Any other error still maps to status 9 / 500.

**Tests:**
- [ ] bot.md "Tests": the fault-table case (404 → status 5 with the first note), the `callErr` field on the fake, the
  dispatcher's note-as-body test, and a Connect/Speak case giving the second note.
- Run `go test ./internal/bot/...`, which is the touched package and fast.

### Task 6: App sounds volume (sonnet)

Jonas, 2026-12-20:
- "Can we make a volume controller for it? Like 'internal' sounds"
- It covers **all app sounds**: call cues, the ring, seasonal sets and the About theme. Not voices, streams or the soundboard.
- The slider goes in **Voice & audio, under Output volume**.
- It's stored **per device**.
- Ruling: the default is 100 %.

**Files:**
- `dilla-client/src/features/voice_prefs/values.rs`: a new key `APP_SOUNDS_VOLUME = "voice.appSoundsVolume"`, with an
  `app_sounds_volume` percent from 0 to 100, default 100, and a `Setting::AppSoundsVolume`, all following `OUTPUT_VOLUME`. It must
  not be added to `sync::is_synced`.
- `dilla-desktop/src/screens/voice_settings/sounds.rs`:
  - `pub fn set_app_volume(percent: u8)`, stored in a global `AtomicU32` (f32 bits, linear `percent / 100`);
  - applied to every sample `Mixer::next_frame` outputs (cue + loop) and to `SharedLoop::take`, the About theme in a call.
- `section.rs`: a row `voice-app-sounds-volume` right after `voice-output-volume`, with a `volume_slider` from 0 to 100 and a
  `"{n}%"` label. Its strings are `settingsRedesign.voice.appSoundsVolume` = "App sounds volume" and
  `settingsRedesign.voice.appSoundsVolumeHint` = "Call sounds, the ring, holiday sounds and the About tune. Not people's voices or
  the soundboard."
- `search/settings_index.rs`: add the new row.
- Startup applies the saved value before any sound plays. A slider change applies live.

**Tests:**
- [ ] `sounds.rs`:
  - `the_app_volume_scales_cues_and_the_loop`: at 50 %, a cue's peak is half (±1);
  - `zero_app_volume_is_silent` (Review focus 5);
  - `the_app_volume_scales_the_loop_in_a_call`, through `SharedLoop::take`.
- [ ] `values.rs`: `app_sounds_volume_defaults_to_100_and_is_not_synced`.
- [ ] `dilla-desktop/tests/voice_settings.rs` (or the settings test file that has the output-volume row): the row exists right after
  Output volume, and moving it calls `set_app_volume`.

### Task 7: Docs (haiku)

- [ ] `docs/user`: describe the App sounds volume row next to Output volume. Note that the ring now lights for any sound someone
  sends, and that the automatic sensitivity is stricter, with manual sensitivity or push-to-talk for quiet speakers.
- [ ] Add one README "what works" line for the App sounds volume.
- No release notes: those are written at release time.
