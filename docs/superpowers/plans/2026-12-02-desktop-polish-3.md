# Desktop Polish 3 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close batch 2's follow-ups: GIF and viewer memory stays inside one 256 MB budget in every window, the Bot never
stalls its feed on a welcome or loses a committed /play, the two timing flakes say why they failed, release notes
describe the files that shipped, and the media suite is shielded from host network flaps. No new features. One branch,
one PR.

**Architecture:** One stall rule (Linux PSI totals plus the test process's major faults over the measurement window),
written twice (a Rust helper in dilla-media's test support, a Go helper in the youtube test package), each printing
`INCONCLUSIVE <test name>: <evidence>`, appending it to `$DILLA_INCONCLUSIVE_FILE` and failing the test only under
`GITHUB_ACTIONS=true`; ci:local collects those files into its summary. GIF cards and the lightbox become holders of one
"held for display" budget with per-window sightings. The Bot's welcome sends through a no-wait copy of the send
coordinator, and the Supervisor keeps a resume-owed mark. A Node script turns two SHA256SUMS into the release's
byte-identity section. ci:local runs browser-media's test steps through `nsenter` into one loopback-only namespace.

**Tech Stack:** Rust 2024 (GPUI, dilla-media integration tests), Go (Bot service, music Supervisor, youtube resolver
tests), Python (`sandbox_worker.py`, only if the root cause is there), Node ESM scripts (`node:test`), GitHub Actions
YAML, util-linux `unshare`/`nsenter`, iproute2 `ip`, systemd user scopes.

**Spec:** `docs/superpowers/specs/2026-12-02-desktop-polish-3-design.md` (approved by Jonas 2026-12-02; binding).

## Global Constraints

- Branch `feat/desktop-polish-3`, one PR. It already carries `d143083a3` (the gpui7 notes correction): keep it, and
  name it in the PR body. Execution is subagent-driven, two builders in parallel lanes on disjoint files (lane table).
- **Flakes are bugs.** No retries, no raised timeouts or thresholds, no sleeps in tests. "Inconclusive" is a
  classification with printed evidence, never a silent pass. The 150 ms threshold and the 11 s window of
  `bot_next_queued_track_gap_is_under_150_ms` stay; `JSC_START_TIMEOUT` stays 5.0.
- **Marker format** (T1, T3, T2 read it): exactly `INCONCLUSIVE <test name>: <evidence>` on one line, `<test name>` the
  bare test function name, `<evidence>` starting `host stalled: `. The helpers fail the test when
  `GITHUB_ACTIONS == "true"` and pass otherwise. They never look at `CI`: ci:local sets `CI=true` (my ruling; the spec
  names both variables, but only `GITHUB_ACTIONS` tells GitHub from ci:local).
- **Every task has a test that fails without its fix.** Run it and see it fail before implementing.
- **Never log** E2EE content, drafts, names, keys, chords, pixels, window titles, track titles or welcome text. Bot logs
  carry ids, counts and outcome codes only.
- **No new user-visible strings.** If one becomes necessary, stop and ask Jonas with AskUserQuestion.
- **Build env:** `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`. One cargo command at a time,
  never chained or backgrounded within a task; lanes share `target/` and cargo's lock serialises them. After each build
  or test run delete `target/debug/incremental`. Never `cargo clean`.
- **Real-server media tests** (T1) need, once per session, from the repo root:
  `cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked`,
  `go build -o target/dilla-testhost ./cmd/dilla-testhost`, `go build -tags dilla_testhost -o target/dillabot ./cmd/dillabot`,
  `cargo build -p dilla-bot-core --release --locked`, ffmpeg on PATH, and
  `export DILLA_TESTHOST="$PWD/target/dilla-testhost" DILLA_CORE_WASI="$PWD/target/wasm32-wasip1/release/dilla_core_wasi.wasm"`
  (as `EXTRA_JOBS['desktop-gpui']` in `scripts/ci-local-plan.mjs` does). The G3 tests run alone:
  `cargo test -p dilla-media --test call --locked -- --ignored --exact --test-threads=1 <name>`.
- **Measurements** (T1, T3 step 1) never run while the other lane builds: the controller schedules them beside a
  node-only or review step. Memory squeeze = the test in its own scope,
  `systemd-run --user --scope -p MemoryHigh=<n>M -p MemorySwapMax=infinity -- <command>`, never a machine-wide hog. CPU
  load = `stress-ng --cpu $(nproc) --timeout <n>s` (or one `yes >/dev/null` per core). Build first, outside the scope.
- **Format:** `rustfmt --edition 2024 <your files>`, `gofmt -w <your files>`; nothing else. Each builder formats and
  stages only its own files.
- **Git:** plain, separate git commands (the worktree guard refuses chained ones). `git commit -s` with the session's
  attribution trailers. No push before T11.
- **Review tiers:** opus builds and reviews T6 (Bot send path) and T7 (Supervisor race), and reviews T4 and T5 (memory
  release). Sonnet builds and reviews the rest; T9 gets a haiku build. T11's docs: haiku build, sonnet review; the
  whole-branch review is opus.
- `npm run ci:local -- --changed` green before the push (T11).

## Review Focus

1. **A stall outside the window, or a slow idle host.** A stall that ended before the window started, or a 160 ms gap on
   an idle host, must still fail the test, not turn inconclusive (T1 `idle_calibration_samples_are_never_stalls`, and the
   per-run window in T1 step 4; T3 copies the same vectors).
2. **ci:local looks like GitHub.** ci:local sets `CI=true` and `GITHUB_*` variables, and a developer's shell may carry
   `GITHUB_ACTIONS`. A marker under ci:local must pass and land in the summary (T2
   `ci_local_never_tells_a_test_it_runs_on_github`; T1/T3 helper tests with `on_github = false`).
3. **A lightbox neighbour the channel still plays.** Stepping away from, or budget-evicting, a neighbour that is also a
   playing GIF card must not stop the card or release its decode (T5
   `a_neighbour_the_channel_still_plays_keeps_its_decode`).
4. **A /pause committed after the /play.** While a resume is owed, a later committed pause, stop or skip wins; the owed
   resume never revives it, and a metadata-only adoption never starts audio (T7
   `TestALaterCommittedPauseClearsTheOwedResume`, `TestAnOwedResumeNeverStartsAudioWithoutItsHandOff`).
5. **The "previous release" lookup.** Drafts, `desktop-gpui-v*`/`desktop-v*` tags and this tag itself are never the
   previous release; a previous release without SHA256SUMS fails the release, it does not publish without the section
   (T8 `the previous release is the newest published server release of any series`,
   `a previous release without SHA256SUMS fails closed`).

## Lanes and models

| Task | Lane | Builder | Review | Runs beside |
|---|---|---|---|---|
| T1 Stall rule (Rust) and #214 | A | sonnet | sonnet | T2 |
| T2 ci:local collects inconclusive markers | B | sonnet | sonnet | T1 |
| T4 GIF sightings per window, a landing never evicts itself | A | opus | opus | T6 |
| T6 Bot welcome never waits on the feed | B | opus | opus | T4 |
| T5 Lightbox holds current and neighbours, in the budget | A | opus | opus | T7 |
| T7 A committed /play resume is never lost | B | opus | opus | T5 |
| T8 Release notes: generated byte-identity section and lint | A | sonnet | sonnet | T10 |
| T10 ci:local runs browser-media in a loopback namespace | B | sonnet | sonnet | T8 |
| T9 Digest-mutation audit | A | haiku | sonnet | T3 |
| T3 Flake: `TestAKilledSolverFallsBackAndIsStartedAgain` | B | sonnet | sonnet | T9 |
| T11 Docs, gpui8 notes draft, review, ci:local, push | controller | haiku docs, opus review | — | — |

Waves: (1) T1 ‖ T2, (2) T4 ‖ T6, (3) T5 ‖ T7, (4) T8 ‖ T10, (5) T9 ‖ T3, (6) T11.

File sets per lane are disjoint: lane A owns `clients/desktop/dilla-media/tests/**`,
`clients/desktop/dilla-desktop/src/screens/attachments/**`, `scripts/server-release-notes*`, `scripts/testdata/**`,
`scripts/check-ci-workflow.mjs`, `.github/workflows/release.yml`, `.github/workflows/server.yml`, `package.json`,
`docs/deploy/README.md`, `core/dilla-core/tests/client_identity.rs`. Lane B owns `scripts/ci-local*.mjs`,
`scripts/ci-local.test.mjs`, `docs/dev/ci-local.md`, `internal/bot/service/**`, `cmd/dillabot/**`,
`internal/bot/music/**` (supervisor and youtube). T3 runs last in lane B because it copies T1's calibrated rule; T4
precedes T5 (same files); T2 precedes T10 (same files).

---

### Task 1: The stall rule (Rust) and #214

**Files:**
- Create: `clients/desktop/dilla-media/tests/support/stall.rs`
- Modify: `clients/desktop/dilla-media/tests/call.rs` (`mod support` at ~939 gains `pub mod stall;`;
  `bot_next_queued_track_gap_is_under_150_ms` at ~462–567)
- Test: unit tests inside `support/stall.rs` (they run in the `call` test binary without `--ignored`)

**Interfaces:**
- Produces (T3 mirrors these in Go, same names in snake/camel case and the same vectors):
  - `pub struct HostSample { pub memory_some_total_us: u64, pub io_some_total_us: u64, pub memory_some_avg10: f64,
    pub io_some_avg10: f64, pub major_faults: u64 }`
  - `pub fn sample() -> Option<HostSample>`: reads `/proc/pressure/memory`, `/proc/pressure/io` (the `some` line) and
    `/proc/self/stat` field 12. `None` off Linux or without PSI; the caller then behaves as today.
  - `pub fn parse_psi(text: &str) -> Option<(f64, u64)>` (`some` avg10, `some` total) and
    `pub fn parse_major_faults(stat: &str) -> Option<u64>` (fields counted after the last `)`).
  - `pub struct Stall { pub memory_us: u64, pub io_us: u64, pub major_faults: u64 }` with
    `pub fn evidence(&self) -> String` = `host stalled: memory PSI total +{memory_us} µs, io PSI total +{io_us} µs, major faults +{major_faults} during the window`.
  - `pub fn stalled(before: &HostSample, after: &HostSample) -> Option<Stall>`: the rule (constants from step 1).
  - `pub fn report(test: &str, evidence: &str, sink: Option<&std::path::Path>, on_github: bool) -> Result<(), String>`:
    writes the marker line with `std::io::stdout().write_all` (libtest does not capture that, so it reaches the log of a
    passing test), appends it to `sink`, and answers `Err(marker)` when `on_github`.
  - `pub fn inconclusive(test: &str, evidence: &str)`: `report` with `DILLA_INCONCLUSIVE_FILE` and
    `GITHUB_ACTIONS == "true"`; panics with the marker on `Err`.
  - `pub const STALL_VECTORS: &[(u64, u64, u64, bool)]`: `(Δmemory µs, Δio µs, Δmajor faults, stalled)`, the
    calibration samples of step 1.

- [ ] **Step 1: Reproduce and measure.** Build the test binary first (`cargo test -p dilla-media --test call --no-run
  --locked`). Run the gap test N=5 idle and N=5 in a `MemoryHigh` scope tight enough that the test's processes swap.
  Each run's eprinted line already gives the gap; around each GAP_RUNS window record by hand (a throwaway local patch,
  not committed) the PSI `some` avg10/total deltas for memory and io and `/proc/self/stat` major faults. Record
  "k of N runs ≥ 150 ms" for both conditions.
  - The outcome sets the rule. Choose the simplest pure function of `(before, after)` that classifies every squeezed
    run with a gap ≥ 150 ms as stalled and every idle run as not (a threshold on Δtotals and Δmajor faults is the
    expected shape).
  - **If the numbers cannot separate them** (an idle run over 150 ms, or a squeezed failing run with no PSI or fault
    signal), stop. Report the table to the controller. Do not pick a rule, do not touch the Bot's playout path.
- [ ] **Step 2: Write the failing tests** in `support/stall.rs`:
  - `psi_some_line_is_read`: `parse_psi("some avg10=1.50 avg60=0.20 avg300=0.00 total=123456\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=99\n") == Some((1.5, 123456))`; `parse_psi("garbage") == None`.
  - `major_faults_are_field_12`: `parse_major_faults("1234 (a b) S 1 2 3 4 5 6 7 8 99 0 0") == Some(99)`.
  - `stalled_calibration_samples_are_stalls` and `idle_calibration_samples_are_never_stalls`: every `STALL_VECTORS` row
    classifies as its `bool` through `stalled` (build the two samples from the deltas).
  - `the_marker_is_one_line_and_passes_off_github`: `report("t", "host stalled: x", Some(tmp), false)` is `Ok`, and the
    file holds exactly `INCONCLUSIVE t: host stalled: x\n`.
  - `the_marker_fails_on_github`: with `on_github = true` the answer is `Err("INCONCLUSIVE t: host stalled: x")`.
- [ ] **Step 3: Run them and see them fail** (`cargo test -p dilla-media --test call --locked stall::`), then implement
  `stall.rs`. A comment above `stalled` records the step 1 table (conditions, N, k, the deltas) and why the thresholds
  sit where they do.
- [ ] **Step 4: Wire the gap test.** Take `sample()` right after `started` is read and again after the 11 s wait, per
  GAP_RUNS iteration. A run whose window `stalled` is left out of the gap assertion and of `record("next-track-gap")`
  (its gap is still eprinted). The other assertions (the next track started, 440 Hz, the queued span) stay for every
  run: the spec waives only the gap. If any run stalled, call `inconclusive("bot_next_queued_track_gap_is_under_150_ms",
  …)` once at the end, with each stalled run's index and evidence joined by `; `. Clean runs keep `gap < 150.0`.
- [ ] **Step 5: Run the tests and see them pass.** `stall::` passes. Repeat step 1's two conditions for the "after"
  numbers: idle 0 of 5 failures; squeezed 0 of 5 failures, each stalled run printing one marker line.
- [ ] **Step 6: Commit** (`media: the next-track gap test reports a host stall as inconclusive, with evidence (#214)`).
  In the report give the "Closes #214" evidence (the two tables); do not comment on the issue.

### Task 2: ci:local collects inconclusive markers

**Files:**
- Modify: `scripts/ci-local-plan.mjs` (new pure `inconclusiveMarkers`, `inconclusiveSection`),
  `scripts/ci-local-fs.mjs` (`SCRUBBED_ENV` gains `GITHUB_ACTIONS`), `scripts/ci-local.mjs` (`Runner.runJob`,
  `runExtraScript`, `finish`, `summary`), `docs/dev/ci-local.md` ("The job environment", "Output")
- Test: `scripts/ci-local.test.mjs`

**Interfaces:**
- Consumes: the marker format and `DILLA_INCONCLUSIVE_FILE` (Global Constraints).
- Produces:
  - `export function inconclusiveMarkers(text) -> { test: string, evidence: string }[]`: lines matching
    `^INCONCLUSIVE (\S+): (.+)$`, in order, duplicates removed.
  - `export function inconclusiveSection(rows) -> string[]` where `rows` is `[jobId, markers][]`: empty when no job has
    one; otherwise `inconclusive (passed locally, fails on GitHub):` followed by `  <job>  <test>: <evidence>` lines.
  - Every job (workflow and extra) runs with `DILLA_INCONCLUSIVE_FILE=target/ci-local/inconclusive/<job>.txt`
    (absolute, removed before the job starts). `finish` reads it into `state.inconclusive`, so `summary.json` carries it
    per job. `summary.txt` and the printed table get `inconclusiveSection` after the table. A job's result is unchanged.
  - `runExtraScript` passes `{ ...process.env }` minus `GITHUB_ACTIONS`, plus the file variable.

- [ ] **Step 1: Write the failing tests.**
  - `inconclusive_markers_are_read_one_per_line`: `"INCONCLUSIVE a: host stalled: x\nnoise\nINCONCLUSIVE a: host stalled: x\nINCONCLUSIVE TestB: host stalled: y\n"`
    gives `[{test:'a',evidence:'host stalled: x'},{test:'TestB',evidence:'host stalled: y'}]`; `"xINCONCLUSIVE a: b"`
    gives `[]`.
  - `the_summary_lists_inconclusive_tests`: `inconclusiveSection([['desktop-gpui',[{test:'a',evidence:'host stalled: x'}]],['go-1',[]]])`
    deep-equals the header line plus `'  desktop-gpui  a: host stalled: x'`; with no markers it is `[]`.
  - `ci_local_never_tells_a_test_it_runs_on_github`: `scrubEnv({ GITHUB_ACTIONS: 'true', HOME: '/h' })` has no
    `GITHUB_ACTIONS` and keeps `HOME`.
- [ ] **Step 2: Run them and see them fail** (`node --test scripts/ci-local.test.mjs`).
- [ ] **Step 3: Implement,** and document the file variable, the `GITHUB_ACTIONS` rule and the summary section in
  `docs/dev/ci-local.md`.
- [ ] **Step 4: Run the tests and see them pass,** plus `npm run check:ci`. Smoke: `npm run ci:local -- --dry-run --only
  go` still lists its steps.
- [ ] **Step 5: Commit** (`ci: ci:local lists inconclusive tests with their evidence`).

### Task 3: Flake: `TestAKilledSolverFallsBackAndIsStartedAgain`

**Files:**
- Create: `internal/bot/music/youtube/stall_test.go` (the Go helper: test-only, linux reads guarded by `runtime.GOOS`)
- Modify: `internal/bot/music/youtube/warm_jsc_test.go:188-203`, and only if step 2 names them,
  `internal/bot/music/youtube/sandbox_worker.py` (`JscServer.ensure` ~333–372) or `warm.go`
- Test: `go test ./internal/bot/music/youtube -run 'TestAKilledSolverFallsBackAndIsStartedAgain|Stall' -count=1`

**Interfaces:**
- Consumes: T1's rule constants and `STALL_VECTORS`, copied verbatim (same thresholds, same rows).
- Produces (test package `youtube`):
  - `type hostSample struct { memorySomeTotalUS, ioSomeTotalUS uint64; memorySomeAvg10, ioSomeAvg10 float64; majorFaults uint64 }`
  - `func sampleHost() (hostSample, bool)`, `func parsePSI(text string) (avg10 float64, total uint64, ok bool)`,
    `func parseMajorFaults(stat string) (uint64, bool)`
  - `func hostStalled(before, after hostSample) (evidence string, stalled bool)`: the same rule and evidence text as
    T1's `Stall::evidence`.
  - `func reportInconclusive(t *testing.T, evidence string, sink string, onGitHub bool)`: prints the marker to stdout
    (shown under `-v`), appends it to `sink` when non-empty, and calls `t.Fatal(marker)` when `onGitHub`. Callers pass
    `os.Getenv("DILLA_INCONCLUSIVE_FILE")` and `os.Getenv("GITHUB_ACTIONS") == "true"`. `go test` hides a passing
    test's output in package-list mode, so the file is how ci:local sees it.

- [ ] **Step 1: Reproduce.** Run `go test ./internal/bot/music/youtube -run '^TestAKilledSolverFallsBackAndIsStartedAgain$' -count=1`
  N=20 under CPU load and N=20 in a `MemoryHigh` scope, and record k/20 each, with which lookup failed and the title it
  got. For each failure, note when node's `init` answered relative to `JSC_START_TIMEOUT`, and when `failed_at` was set
  relative to the "after" lookup (a throwaway local print of monotonic times, no titles or ids; removed before commit).
  - **Host stall** (failures only with the squeeze, init late because the process stalled): go to step 2a.
  - **Our code** (for example the 5 s backoff measured from the wrong moment, or the "after" lookup racing the restart):
    go to step 2b.
  - **Both:** do 2b, then 2a.
  - **0 of 40, or a cause outside both:** stop and report the counts and traces. Change nothing.
- [ ] **Step 2a (stall): Write the failing helper tests** in `stall_test.go`: `TestStallPSILineIsRead`,
  `TestStallMajorFaultsAreField12`, `TestStallCalibrationVectors` (T1's rows, same verdicts),
  `TestStallMarkerPassesOffGitHub` (the sink holds exactly `INCONCLUSIVE TestX: host stalled: x\n`). Run them and see
  them fail, then implement. Wrap the test's three lookups in one window. If it stalled, call `reportInconclusive` and
  assert nothing. Otherwise keep the three exact assertions. The test collects each lookup's result before asserting,
  so a stall is classified before any `t.Fatalf`.
- [ ] **Step 2b (code): Write the failing test** that drives the interleaving you found with no sleeps (for example a
  worker-level test that holds node's `init` past its deadline through the fake solver, then checks when the next lookup
  may start a solver). Run it and see it fail, then fix the cause. A test-side fix may only replace a race with a wait
  on the event it means.
- [ ] **Step 3: Run the tests and see them pass.** Repeat step 1 for the "after" counts in the same conditions: no
  failures. Stalled runs pass with a marker.
- [ ] **Step 4: Commit** (`bot: the killed-solver test <root cause>`). Report the before/after tables.

### Task 4: GIF sightings per window; a landing never evicts itself

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/attachments/ui.rs` (`GifCard`, `GifPlay`, `set_gif_visible`,
  `gif_seen`, `gifs_frame_done`, `gifs_off_screen`, `gif_frames`, `fit_playing_budget`, `land_image`, `window_closed`),
  `clients/desktop/dilla-desktop/src/screens/attachments/mod.rs` (`gif_visibility` ~148: pass the window)
- Test: unit tests in `attachments/ui.rs`; `cargo test -p dilla-desktop --features automation --test attachments`

**Interfaces:**
- Produces:
  - `GifCard` replaces `window: WindowId` and `seen: bool` with `windows: SmallVec<[(WindowId, bool); 2]>` or a small
    map (builder's shape), meaning "the windows that drew it, and whether each saw it this frame". `last_seen` and
    `evicted` stay per card.
  - `gifs_frame_done(window, cx)`: drops `window`'s entry for each card it did not see. It lets a card go (as
    `Holder::Card`, and `gif_plays[..].visible = false`) only when no window entry is left.
  - **Ruling (visibility):** `set_gif_visible(key: CardKey, window: WindowId, visible: bool, cx) -> bool`. A card is
    visible while any window shows it at least half, so two windows no longer flip it every frame. The spec's "per
    (card, window)" covers this flag too. `GifPlay` keeps the per-window flags; `may_play` reads "any".
  - `fn fit_playing_budget(landed: Option<ImageKey>, cx)`: `land_image` passes the whole key it landed and first sets
    that card's `last_seen` to a fresh tick (seen at landing). The victim search skips `landed`. **Ruling:** a GIF that
    alone exceeds the budget still plays after its own landing; the next fit may evict it as the oldest.
  - `window_closed` drops that window's entries the same way.

- [ ] **Step 1: Write the failing tests.**
  - `a_gif_two_windows_show_stays_while_either_sees_it`: windows 1 and 2 both see A in frame 1 (A lands at 4 MB). In
    frame 2 only window 2 sees it. After `gifs_frame_done(w1)` A is still ready and `released_count()` is unchanged. In
    frame 3 neither sees it. `gifs_frame_done(w1)` keeps it, and `gifs_frame_done(w2)` releases it once.
  - `a_gif_two_windows_show_does_not_flip_visible`: `set_gif_visible(card, w1, true)`, then
    `set_gif_visible(card, w2, false)`. `may_play` stays true and the second call answers false (no change).
  - `closing_one_window_keeps_the_gif_the_other_shows`: `window_closed(w1)` with A seen by both keeps A ready.
  - `a_gif_that_lands_into_a_full_budget_plays_and_the_oldest_other_goes`: A and B (120 MB each) are seen in frames 1–3.
    C is opened by `gif_frames` in frame 1 and seen in no later frame until it lands. C lands at 100 MB: C is ready, A
    is released (the oldest other), and B is ready.
  - `a_single_gif_over_the_budget_is_not_evicted_by_its_own_landing`: C lands at 300 MB with nothing else held, and C
    is ready.
  - The existing tests (`a_gif_scrolled_off_lets_go_of_its_frames`, `the_playing_budget_evicts_the_least_recently_visible`,
    `the_lightbox_keeps_a_gif_its_card_let_go`, `a_posted_gif_plays_while_half_visible_for_five_minutes`, …) keep
    passing, updated only for the new `set_gif_visible` argument.
- [ ] **Step 2: Run them and see them fail** (`cargo test -p dilla-desktop --lib screens::attachments`).
- [ ] **Step 3: Implement.** Comments name the per-window rule and the landing rule.
- [ ] **Step 4: Run the tests and see them pass,** plus `cargo test -p dilla-desktop --features automation --test
  attachments` without blessing.
- [ ] **Step 5: Commit** (`desktop: a GIF shown in two windows keeps playing, and a landing GIF never evicts itself`).

### Task 5: The lightbox holds the current picture and its neighbours, inside the budget

**Files:**
- Modify: `clients/desktop/dilla-desktop/src/screens/attachments/ui.rs` (`GIF_BYTES_PLAYING`, `fit_playing_budget`,
  `step_lightbox`, `close_lightbox`, `let_go_lightbox`, new `lightbox_showing`), `.../attachments/mod.rs`
  (`lightbox_overlay` ~1013–1035)
- Test: unit tests in `attachments/ui.rs`; `cargo test -p dilla-desktop --features automation --test attachments`

**Interfaces:**
- Consumes: T4's `fit_playing_budget(landed, cx)` and per-window `GifCard`.
- Produces:
  - `pub const DISPLAY_BYTES_HELD: u64 = 256 * 1024 * 1024;` replaces `GIF_BYTES_PLAYING`. It covers the decoded bytes of
    every whole picture with a holder: playing cards and the lightbox, stills and GIFs alike. Thumbnails keep
    `THUMB_BYTES_KEPT`.
  - `pub fn lightbox_showing(keys: &[ImageKey], at: usize, cx: &mut App)`: holds `keys[at]` as `Holder::Lightbox` and
    records it as `AttachmentsUi::lightbox_current: Option<ImageKey>`. It lets go (as `Holder::Lightbox`) of every
    lightbox hold outside `keys[at-1..=at+1]`. `lightbox_overlay` calls it on each draw instead of `hold_whole`.
  - **Ruling (prefetch neighbours; controller, from Jonas's reason "so arrowing stays instant"):** `lightbox_showing`
    holds and opens `keys[at]` first, then `keys[at-1]` and `keys[at+1]` (where they exist) as `Holder::Lightbox`, so a
    step lands on an already-ready picture. Neighbours are opened only after the current picture is requested, and a
    neighbour the budget can't fit is not opened (it is the first victim anyway).
  - `fit_display_budget(landed: Option<ImageKey>, cx)` (the renamed fit) picks victims in this order: lightbox
    neighbours (let go as `Lightbox`), then cards by `last_seen` (T4's rule), then nothing. It never picks
    `lightbox_current`. Each candidate is tried once per fit, since a neighbour that is also a card keeps its bytes. When
    the current picture alone exceeds the budget it still shows, and everything else is let go.
  - A drawn fixture (`client: None`) behaves as today: its unheld pictures go at close (`sweep_unheld`). No golden
    changes.

- [ ] **Step 1: Write the failing tests.**
  - `the_lightbox_keeps_only_the_current_picture_and_its_neighbours`: five whole keys, `lightbox_showing` at 0, 1, 2, 3,
    each landing 10 MB. Keys 0 and 1 are released, and 2, 3 and 4 stay ready.
  - `showing_a_picture_opens_its_neighbours`: `lightbox_showing` at 2 of five requests keys 2, then 1 and 3, and
    nothing else; at 0 it requests 0 and 1 only.
  - `stepping_to_a_ready_neighbour_opens_nothing_new_for_it`: after showing 2 and landing 1–3, stepping to 3 does not
    call `ensure_image` for 3 (its slot stays `Ready`); it requests 4 and releases 1.
  - `a_neighbour_the_budget_cannot_fit_is_not_opened`: with cards playing at 250 MB and the current picture at
    10 MB, the neighbours are not requested.
  - `viewer_pictures_count_toward_the_budget`: cards A and B are playing at 100 MB. Neighbour N (50 MB) is held, then
    current L lands at 100 MB. N is let go first, then A, and B and L stay.
  - `the_current_picture_always_shows_even_over_the_budget`: L lands at 300 MB with a card and a neighbour held. L is
    ready, and the card and the neighbour are let go.
  - `a_neighbour_the_channel_still_plays_keeps_its_decode` (Review Focus 3): N is held as Card and Lightbox. Stepping two
    away lets go of the lightbox hold, and N stays ready with no release.
  - `the_lightbox_keeps_a_gif_its_card_let_go` and `forget_owner_drops_the_holds_and_sizes` keep passing.
- [ ] **Step 2: Run them and see them fail** (`cargo test -p dilla-desktop --lib screens::attachments`).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run the tests and see them pass,** plus `cargo test -p dilla-desktop --features automation --test
  attachments` and `--test messages` without blessing.
- [ ] **Step 5: Commit** (`desktop: the lightbox holds its picture and neighbours inside the 256 MB display budget`).

### Task 6: The Bot's welcome never waits on the feed

**Files:**
- Modify: `internal/bot/service/send.go` (`SendCoordinator` gains `noSettle bool`; `prepareSettled` ~119–155; new
  `WithoutSettleWait`), `internal/bot/service/welcome_runtime.go` (`WelcomeSender.SendWelcome` ~114–131)
- Test: `internal/bot/service/send_settle_test.go`, `internal/bot/service/welcome_runtime_test.go`;
  `cmd/dillabot/feed_welcome_retry_test.go` keeps passing

**Interfaces:**
- Produces:
  - `func (s *SendCoordinator) WithoutSettleWait() *SendCoordinator`: a copy whose sends stop at the first busy refusal
    (helper status 6) with `fmt.Errorf("%w: %w", ErrGroupBusy, err)`. Nothing is sealed or posted, and the journal keeps
    the attempt (prepareSettled's doc). Every other caller keeps the 45 s `sendSettleWait`.
  - `WelcomeSender.SendWelcome` sends through `s.Coordinator.WithoutSettleWait()`, and maps `errors.Is(err,
    ErrGroupBusy)` to `fmt.Errorf("%w: %w", err, welcome.ErrRetryLater)`. The worker returns it unchanged, `runWelcome`
    puts the episode in `welcomeRetries`, and `ChannelGroup` kicks it. No change in `cmd/dillabot`.

- [ ] **Step 1: Write the failing tests.**
  - `TestANoSettleSendReturnsBusyAtOnce` (send_settle_test.go): `c.settleWait = time.Hour`, with a native that refuses
    busy forever. `c.WithoutSettleWait().send(ctx, s, in)` returns `errors.Is(err, ErrGroupBusy)` within a 2 s context,
    with one prepare and `s.posts == 0`. `c` itself still waits (its `settleWait` is untouched).
  - `TestABusyWelcomeGroupDefersWithoutWaiting` (welcome_runtime_test.go): `SendWelcome` through a coordinator with a
    1 h settle wait and a busy native returns `errors.Is(err, welcome.ErrRetryLater)` within 2 s. If `SendWelcome`'s
    `*client.Session` cannot be faked before `PrepareSend`, test the mapping through an unexported
    `send func(context.Context, SendInput) (protocol.SendReceipt, error)` seam on `WelcomeSender` (nil means the
    coordinator) and say so in the report.
  - `TestABusyWelcomeIsSentOnceWhenItsGroupSettles`: the first `SendWelcome` is busy, then the native stops refusing.
    The second `SendWelcome` with the same request posts once, and both prepares carry the same `AttemptID`.
  - The existing `TestSendWaitsOutTransientHelperRefusalsAndSendsTheSameAttempt` and
    `TestChannelGroupCommitKicksDeferredWelcome` keep passing.
- [ ] **Step 2: Run them and see them fail** (`go test ./internal/bot/service -run 'NoSettle|BusyWelcome' -count=1`).
- [ ] **Step 3: Implement.** Log only `"bot send group busy"` with no ids beyond what `prepareSettled` logs today.
- [ ] **Step 4: Run the tests and see them pass,** plus `go test -race ./internal/bot/service ./cmd/dillabot
  ./internal/bot/community/welcome`.
- [ ] **Step 5: Commit** (`bot: a welcome into a busy group joins the retry set instead of holding the feed`).

### Task 7: A committed /play resume is never lost to a Supervisor save

**Files:**
- Modify: `internal/bot/music/supervisor.go` (`Supervisor` gains `resumeOwed uint64`; `adoptLocked` ~585–612;
  `ApplyPersistedSnapshot` ~485–570; the Supervisor-only saves at ~443 `applyLocked`, ~994 `advanceLocked`, ~1113
  `pauseLocked`, ~1139 `EmptyRoom`, as the reproduction shows)
- Create: `internal/bot/music/supervisor_resume_owed_test.go` (package `music_test`, reusing `supervisorNative`,
  `supervisorStore`, `supervisorStarter`, `reviewSupervisorWithStore`)

**Interfaces:**
- Produces: no exported change. Inside the Supervisor:
  1. `adoptLocked(stored, R)` with `!stored.Paused`, the same current track, and a local pause sets `resumeOwed = R`.
  2. While a resume is owed, a Supervisor-only save never writes `Paused = true` for that track over R.
  3. `ApplyPersistedSnapshot(committed, R, startPlayback=true)` with `resumeOwed == R` and a newer stored revision that
     came only from Supervisor saves runs the start path on the current state.
  4. Adopting or applying a committed pause, stop, skip or a changed current clears the mark. The mark never starts
     audio by itself: a restored or metadata-only adoption stays silent. After the hand-off, the stored `Paused` matches
     whether something plays.

- [ ] **Step 1: Reproduce with a deterministic test** `TestACommittedPlayResumeSurvivesAnAdoptAndASupervisorSave`.
  Drive the interleaving by direct calls and the Supervisor's injectable timers (`afterFunc`, `pauseAfter`,
  `prefetchAfter`), with no sleeps:
  1. Track `a` is queued, resumed, then paused locally (revision P).
  2. "/play" commits `music.Apply(P, OpResume)` through `store.Save` (revision R).
  3. `s.RefreshState` adopts R and keeps the local pause.
  4. The Supervisor saves on its own (R+1). Use whichever Supervisor-only save production can make here; try the pause
     timer and an advance first.
  5. `s.ApplyPersistedSnapshot(ctx, committed, R, true)`.

  Assert: no error, `!s.State().Paused`, the track plays (one start, or the paused playback resumed), and the store's
  latest revision has `Paused == false`. Run `go test ./internal/bot/music -run ResumeSurvives -count=1` and see it
  fail.
  - **If it fails on another path** (a conflict from `ApplyPersistedSnapshot`, `SchedulePersistedSnapshot`, a
    different save), keep the test and choose the fix's shape from that path. The outcome is fixed: a committed /play
    resume is never lost to a Supervisor save.
  - **If no interleaving loses the resume,** stop and report the interleavings tried. Change no code.
- [ ] **Step 2: Write the guard tests** and see the first fail or pass as today's code dictates (record which):
  - `TestALaterCommittedPauseClearsTheOwedResume`: after
    steps 1–3, a committed /pause (R+1) is adopted, then the late hand-off for R arrives. The track stays paused, with
    no start.
  - `TestAnOwedResumeNeverStartsAudioWithoutItsHandOff`: after steps 1–4 with no hand-off, `starter.starts` is empty.
- [ ] **Step 3: Implement** the mark as in Interfaces. A comment by the field names the race and the test.
- [ ] **Step 4: Run the tests and see them pass,** plus `go test -race ./internal/bot/music/... ./cmd/dillabot`.
- [ ] **Step 5: Commit** (`bot: a committed /play resume survives an adopt and a Supervisor save`).

### Task 8: Release notes: a generated byte-identity section, and a lint

**Files:**
- Create: `scripts/server-release-notes.mjs`, `scripts/server-release-notes.test.mjs`,
  `scripts/testdata/server-release-notes/previous.SHA256SUMS`, `.../current.SHA256SUMS` (fake hashes, real asset names)
- Modify: `.github/workflows/release.yml` (the `release` job: a node setup, and a new step between "Assets and
  SHA256SUMS" and "Create the GitHub release"; the create step's notes), `scripts/check-ci-workflow.mjs`
  (`RELEASE_STEPS.release` ~1123–1141 gains the new step's lines), `.github/workflows/server.yml` (docs job ~73: `npm
  run check:release-notes`), `package.json` (`check:release-notes`; `test:ci-check` gains the new test),
  `docs/deploy/README.md` ("Release notes checklist" ~1269–1274: the byte-identity item becomes "generated by the
  release workflow; never write it by hand")
- Test: `node --test scripts/server-release-notes.test.mjs`, `node --test scripts/check-ci-workflow.test.mjs`

**Interfaces:**
- Produces (in `scripts/server-release-notes.mjs`, the conventions of `desktop-gpui-release-notes.mjs`: pure exports
  plus a guarded `main`):
  - `export function parseSums(text) -> Map<string, string>`: `<64 hex>  <name>` lines. It throws on any other line.
  - `export const ROLLBACK = { 'dillad-linux-amd64': 'dillad.prev', 'dillad-linux-arm64': 'dillad.prev', 'dillabot-linux-amd64': 'dillabot.prev', 'dillabot-linux-arm64': 'dillabot.prev', 'dilla-bot-core-linux-amd64': 'dilla-bot-core.prev', 'dilla-bot-core-linux-arm64': 'dilla-bot-core.prev', 'dilla_core_wasi.wasm': 'dilla_core_wasi.wasm.prev' }`.
    The installers have no rollback file (`deploy/install.sh:843-845`, `deploy/install-bot.sh:832-840`).
  - `export function compareSums(previous, current) -> { asset, status }[]`, with `status` one of `'changed' |
    'byte-identical' | 'new' | 'removed'`. Rows follow `current`'s order, then the removed ones.
  - `export function byteIdentitySection(previousTag, rows) -> string`: a `## Files changed since <tag>` heading and one
    row per asset with its status. The rollback meaning is "`<x>.prev` is a real rollback" (changed), "`<x>.prev` is a
    no-op" (byte-identical), "no rollback file" (installers) or "nothing to roll back to" (new). The layout is the
    builder's. With `previousTag === null`, every asset is new under `## Files in this first release`.
  - `export function previousServerRelease(releases, tag) -> string | null`. `releases` is `gh release list --json
    tagName,isDraft,publishedAt` output. It returns the newest by `publishedAt` among non-draft tags matching
    `^v\d`, never `tag`.
  - `export function notesBody(repoNotes, section) -> string`: `repoNotes` (or `''`) then a blank line and the section.
  - `export const HISTORIC_NOTES`: the 46 file names in `docs/deploy/releases/` at `d143083a3` (`git ls-tree
    --name-only d143083a3 docs/deploy/releases/`). **Ruling:** "a tag after v0.1.0-gpui7" means every notes file not in
    that frozen list. The release series do not sort into one order, so a list is the only exact cut.
  - `export function byteIdentityProblems(root) -> string[]`: each non-historic `docs/deploy/releases/*.md` whose text
    matches `/byte[- ]identical/i`, named with its first line number.
  - CLI: `check` (lint; exit 1 with the problems) and `section --tag T --previous P|none --previous-sums F --sums F
    [--notes F] --out F`.
- release.yml, `release` job:
  - `actions/setup-node` at the SHA the CI workflows pin, with `node-version-file: .nvmrc` and no `cache:` (the release
    check refuses caches).
  - New step "Byte-identity section from the previous release's SHA256SUMS" (env `GH_TOKEN: ${{ github.token }}`,
    `TAG`):
    1. `node scripts/server-release-notes.mjs check`.
    2. `gh release list --exclude-drafts --limit 100 --json tagName,isDraft,publishedAt`, piped into the script's
       previous-release choice.
    3. `gh release download "$PREV" --pattern SHA256SUMS --dir "$RUNNER_TEMP/prev"`. A missing file fails the step
       (fail closed).
    4. `section … --out "$RUNNER_TEMP/notes.md"`.
  - The create step: `notes=(--notes-file "$RUNNER_TEMP/notes.md")` when `docs/deploy/releases/$TAG.md` exists (the
    section is already appended), else `notes=(--generate-notes --notes-file "$RUNNER_TEMP/notes.md")`. GitHub puts a
    given body before the generated notes. **Ruling:** in the fallback the section comes first.

- [ ] **Step 1: Write the failing tests** (`node:test`, named as below):
  - `parses SHA256SUMS lines and refuses a malformed one`.
  - `an identical hash is byte-identical and its .prev is a no-op` (the wasm core row of the fixtures).
  - `a changed hash is changed and its .prev is a real rollback` (dillad).
  - `an asset only in this release is new; one only in the previous is removed`.
  - `installers have no rollback file`.
  - `the previous release is the newest published server release of any series`: a draft newer than all, a
    `desktop-gpui-v0.2.0-alpha.7`, `v0.1.0-gpui7`, `v0.1.0-bot2.3` (older) and this tag give `v0.1.0-gpui7`.
  - `with no previous release every asset is new`.
  - `the section follows the repository notes`.
  - `a notes file after gpui7 that says byte-identical fails`; `gpui7 and older notes are history` (a temp root with
    `v0.1.0-gpui7.md` saying it passes); `the real tree passes` (`byteIdentityProblems(ROOT)` is `[]`).
  - `a previous release without SHA256SUMS fails closed`: `section` with a missing `--previous-sums` file exits non-zero
    (spawned CLI).
  - In `check-ci-workflow.test.mjs`: the real release.yml still passes `checkReleaseWorkflow`, and one without the new
    step fails with "is missing".
- [ ] **Step 2: Run them and see them fail.**
- [ ] **Step 3: Implement** the script, the workflow steps, `RELEASE_STEPS`, the npm scripts, the docs job line and the
  README checklist item.
- [ ] **Step 4: Run the tests and see them pass,** plus `npm run check:ci`, `npm run check:release-notes`, `npm run
  test:ci-check` and `npm run check:private-refs`. Dry run: `node scripts/server-release-notes.mjs section --tag
  v0.1.0-gpui8 --previous v0.1.0-gpui7 --previous-sums scripts/testdata/server-release-notes/previous.SHA256SUMS
  --sums scripts/testdata/server-release-notes/current.SHA256SUMS --out /dev/stdout`. Paste its output in the report.
- [ ] **Step 5: Commit** (`release: generate the byte-identity section from the previous release's SHA256SUMS`).

### Task 9: Digest-mutation audit

**Files:**
- Modify: `core/dilla-core/tests/client_identity.rs:2773-2776`
  (`recovery_key_check_is_the_form_check_of_enrol_complete`)

**Interfaces:**
- **Ruling on the two sites:**
  - The last-character site (`last.replace_range(51.., "Z")`) becomes the Crockford character whose value is the
    original's XOR 1. It is always in the alphabet, always differs, and always sets a payload bit in the four zero bits.
  - The first-character site tests "a character outside the alphabet", so it keeps `U` (outside Crockford, so it can
    never equal the original). The spec's "same alphabet" would remove what that case tests.
  - Each site gets `assert_ne!(mutated, rk_text, "the mutation changes the key")`.
  - No other file.

- [ ] **Step 1: Negative control.** Temporarily make each mutation a no-op (write the original character back) and see
  the new `assert_ne!` fail: `cargo test -p dilla-core --all-features --test client_identity --locked --
  recovery_key_check_is_the_form_check_of_enrol_complete`. Revert the no-op.
- [ ] **Step 2: Implement** the mutations above.
- [ ] **Step 3: Run the test and see it pass.**
- [ ] **Step 4: Commit** (`core: the recovery-key form test's mutations always change the key`).

### Task 10: ci:local runs browser-media in a loopback-only namespace

**Files:**
- Modify: `scripts/ci-local-plan.mjs` (`JOB_MAP.desktop['browser-media']` gains
  `netnsFrom: 'sh scripts/ci-audio-server.sh'`; new pure `netnsStepIndexes`, `nsWrap`, `loopbackNamespaceProblem`;
  `workflowMirrorProblems` checks `netnsFrom`), `scripts/ci-local.mjs` (`runJob`: start and stop the namespace holder;
  `runStep`/`spawnLogged` wrap; `checkPrereq` `audio` runs `pactl info` inside; `TOOL_HINTS` and `requiredTools` gain
  `unshare`, `nsenter`, `ip`), `docs/dev/ci-local.md` (mapping table row, "Prerequisites")
- Test: `scripts/ci-local.test.mjs`
- Unchanged: `.github/workflows/desktop-ci.yml` (GitHub CI keeps its steps)

**Interfaces:**
- Consumes: T2's Runner changes (same files, earlier wave).
- Produces:
  - `export function netnsStepIndexes(job, info) -> Set<number>`: the indexes of steps from the one whose `run` equals
    `info.netnsFrom` to the job's end. Empty when `info.netnsFrom` is unset.
  - `export function nsWrap(cmd, args, holderPid) -> [string, string[]]` = `['nsenter', ['--target', String(pid),
    '--user', '--net', '--', cmd, ...args]]`. Under `--stress`, `taskset` stays outermost.
  - `export function loopbackNamespaceProblem(result) -> string | null`. `result` is a `spawnSync` result of `unshare
    --user --map-root-user --net -- sh -c 'ip link set lo up'`. It returns null on status 0. Otherwise the message says
    unprivileged user namespaces are unavailable and names `kernel.unprivileged_userns_clone`,
    `user.max_user_namespaces` and `kernel.apparmor_restrict_unprivileged_userns`, plus the stderr.
  - The holder: `unshare --user --map-root-user --net -- sh -c 'ip link set lo up && echo ready && exec sleep
    infinity'`, spawned detached once per browser-media run when the first in-namespace step starts. ci:local waits for
    `ready` and kills it in the job's cleanups. A failed probe fails the job with `loopbackNamespaceProblem`'s text. It
    never runs the job unshielded.
  - **Ruling (scope of "the whole job"):** the namespace spans the audio-server step, the media suite and the AV1 codec
    spec (the three the spec lists) and the steps after them. The earlier setup steps (`go mod download`, tool installs,
    `playwright install`, `wasm-pack build`) need the network and run outside. Vite, testhost, LiveKit and Chromium all
    start inside, from the suite's own config.
  - The fixed-ports machine lock stays as it is.

- [ ] **Step 1: Prove the suite runs inside.** By hand: `unshare --user --map-root-user --net -- sh -c 'ip link set lo
  up && ip -o link && pactl info && DILLA_TESTKIT=$PWD/artifacts/dilla-testkit npm run test:e2e:media -w @dilla/e2e'`
  after a normal `npm run ci:local -- --only browser-media` has built the prerequisites. `ip -o link` lists only `lo`,
  and the suite is green.
  - **If it is not green inside** (Chromium refusing uid 0, an SFU external-IP lookup, the audio socket), stop and
    report what failed. Do not add flags or skips to the suite. Playwright's default `chromiumSandbox: false` is
    expected to cover uid 0.
- [ ] **Step 2: Write the failing tests.**
  - `browser_media_runs_its_suites_in_one_loopback_namespace`: for the real browser-media job, the run scripts at
    `netnsStepIndexes` include `npm run test:e2e:media -w @dilla/e2e` and the `unsupported-sfu-codec.spec.ts` command,
    and the audio prerequisite step. They exclude the `go mod download`, `wasm-pack build` and `npx playwright install`
    steps.
  - `ns_wrap_enters_the_holder_s_namespaces`: `nsWrap('bash', ['-eo','pipefail','f.sh'], 42)` deep-equals
    `['nsenter', ['--target','42','--user','--net','--','bash','-eo','pipefail','f.sh']]`.
  - `a_missing_user_namespace_names_the_sysctls`: `loopbackNamespaceProblem({ status: 1, stderr: 'unshare: Operation not permitted' })`
    contains all three sysctl names and the stderr; status 0 gives null.
  - `the_namespace_start_step_must_exist`: `localMirrorProblems(edit('desktop', '      - run: sh scripts/ci-audio-server.sh\n', ''))`
    has a problem naming `browser-media` and `netnsFrom`.
- [ ] **Step 3: Run them and see them fail** (`node --test scripts/ci-local.test.mjs`), then implement.
- [ ] **Step 4: Run the tests and see them pass,** plus `npm run check:ci` and `git diff --exit-code
  .github/workflows/desktop-ci.yml`. Then run `npm run ci:local -- --only browser-media`: PASS, and its log shows the
  namespace start and each wrapped step.
- [ ] **Step 5: Commit** (`ci: ci:local runs the media suites in a loopback-only network namespace`).

### Task 11: Docs, the gpui8 notes draft, review, ci:local and push (controller)

- [ ] **Step 1 (haiku): User docs,** only where a person sees a change:
  - `docs/user/getting-started.md` (~206–210, the features that post) and `docs/user/bot-commands.md` (~49): a welcome
    into a channel that is busy at that moment is posted a few seconds later, once the channel settles, and never
    twice.
  - `docs/user/desktop.md` (~81–83, GIFs): a GIF open in two windows plays in both. The lightbox only if stepping back
    two or more pictures now shows the loading state briefly; check the running app first.
  - `README.md` "what works": no row expected to change; confirm with a grep for "welcome" and "GIF".
  - Developer docs were done in T2, T8 and T10. Run `npm run check:docs`, `npm run check:docs-shots` and `npm run
    check:private-refs`. No screenshot changes are expected (`npm run docs:shots:desktop` only if a shown screen
    changed).
- [ ] **Step 2: Release notes draft** `docs/deploy/releases/v0.1.0-gpui8.md`, in gpui7's shape:
  - "Before you upgrade" (confirm from the diff: no setting, schema or wire change).
  - "Bot welcomes no longer hold the Bot's event stream".
  - "A /play right after a pause resumes".
  - "Release notes list which files changed" (the generated section below the notes, and what a `.prev` no-op means).
  - "## Desktop alpha.8" (GIFs in two windows, the lightbox budget).
  - No sentence about byte identity: the release workflow appends that section. `npm run check:release-notes` passes.
  - The PR body says that `d143083a3` (the gpui7 notes correction) is on this branch.
- [ ] **Step 3: "Needs Jonas" manual checks,** listed in the PR body:
  1. Open one GIF channel in two windows. Both play; memory stays level while scrolling one of them.
  2. Step through a message with ten or more pictures in the lightbox, and watch memory in the system monitor. It
     levels off.
  3. `/pause`, then `/play` within a second, a few times. Music resumes every time.
  4. During `npm run ci:local -- --only browser-media`, toggle Wi-Fi. The job stays green.
- [ ] **Step 4: Whole-branch review** (opus) against this plan and the spec, with the Review Focus list in hand. One fix
  wave.
- [ ] **Step 5: Run `npm run ci:local -- --changed`** and see it go green. Its summary's inconclusive section is
  expected to be empty on this machine when idle. Delete `target/debug/incremental`. Push and open the PR against
  `main`. Act on the first failing CI job at once. Do not comment on #214; the PR body says "Closes #214" with T1's
  evidence.
