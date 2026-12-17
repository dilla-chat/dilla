# Share sound without asking — plan

> For agentic workers: REQUIRED SUB-SKILL: superpowers:subagent-driven-development. Steps use `- [ ]`.

**Goal:** sharing a window carries that app's sound automatically, sharing a screen carries every app's sound except
dilla's own, and the share picker has no Sound row.

**Why:** Jonas (2026-12-16), on the picker with "Path of Exile 2" selected and nothing chosen under Sound: "why do we need
the sound picker? If the app has sound it should share it". He had to choose `PathOfExileSteam.exe` by hand; the
default ("Others hear this window's app, if it plays") is invisible and, for a Proton game, may not find the stream at
all (the window's process is Wine's; the audio stream's application is the game's `.exe`).

**Spec:** this plan (small change; Jonas's words above are the requirement). It replaces #37's sound row
(2026-12-04) in the picker; #37's in-call "Sharing without sound / Add sound" caption stays as the override.

## Global Constraints

- Linux only changes behaviour; where application audio does not exist (macOS, Windows paths that lack it) nothing
  changes except the row's removal.
- Never capture dilla's own playback (alpha.37 echo fix): the screen case excludes every stream of this process.
- Never log a pid, window title or application name (existing `sound_code` rule).
- Every share starts fresh (review I4): nothing about a sound choice is remembered past a share.

## Task 1: Automatic share sound and no picker row

**Files:** `clients/desktop/dilla-desktop-ui/src/components/share_picker/mod.rs` (drop `SoundRow` from the picker),
`clients/desktop/dilla-desktop/src/screens/share_picker/**` (the window → application lookup),
`clients/desktop/dilla-desktop/src/screens/voice/mod.rs` (`ShareSound`, the share start), `clients/desktop/dilla-media/src/app_audio*`
(matching, and a "all except own" source), `clients/desktop/dilla-desktop/src/strings.rs`, tests beside each.

- [ ] **Window match, Proton included.** The lookup that turns the shared window into an `AppSource` matches, in order:
  (1) the window's pid or any process in its process tree (parent chain and children) against the audio streams' pids;
  (2) when the window belongs to Wine/Proton (its process or an ancestor is `wine*`, `wineserver`, `proton` or under a
  Steam `reaper`), any stream whose process is a Wine process in the same process tree/session — that is how
  `PathOfExileSteam.exe` is found. A test feeds a fake process table and stream list for a Proton game and asserts the
  match; another that an unrelated Firefox stream is never matched.
- [ ] **Late streams.** A game that starts playing after the share began is picked up: the lookup re-runs when the
  stream list changes while the share has no sound (`ShareSound::Unset`/`Window(None)`), until it finds one. Test.
- [ ] **Screen share.** Sharing a whole screen carries every application's sound except this process's own streams (an
  "all but own" source); no choice is asked. Test at the `dilla-media` level that own streams are excluded.
- [ ] **Picker.** Remove the Sound row and its note; Share never waits for a sound choice. Update the picker's tests and
  any parity fixture that shows the row (Task 10 of the emoji batch regenerates goldens; mark affected goldens in the
  report).
- [ ] **Override stays.** The in-call caption keeps "Sharing without sound · Add sound" when nothing was found, and
  the own-share menu can still pick another app or No sound. Existing tests stay green.
- [ ] Commit: "desktop: a shared window or screen brings its sound without asking".

Verification: the share-picker and voice unit tests, `dilla-media` app-audio tests, the automation tests that open the
picker, clippy `-D warnings`, fmt.
