# Desktop polish batch 3: design

Date: 2026-12-02. Loop: "make the application better than Discord", direction "Polish what exists". Jonas chose
"Polish batch 3" after batch 2 shipped as server v0.1.0-gpui7 and desktop 0.2.0-alpha.7 (#215, #216).

## Intent

Batch 2 left a list of follow-ups: GIF memory edge cases, Bot stalls and races, flaky tests whose causes were
found but not fixed, and a release-notes sentence that was wrong because a person wrote it from intent instead
of from the built files. Batch 3 fixes them, so that memory stays inside its budget in every window and viewer,
the Bot never stalls its event stream or loses a /play, flaky tests say why they failed, and release notes
describe the files that actually shipped. No new features.

**Goals.** Each item behaves as described, with a test that fails without the fix.
**Non-goals.** New features; the web client (deprecated); Discord gaps.
**Anti-goals.**
- A "fix" that hides a failure: no retries, no raised timeouts, no sleeps in tests. Jonas: flakes are bugs.
- A test that passes because it skipped the part that could fail, without saying so.
- Release notes that a person can get wrong.

## Approaches considered

- **#214:** (A) a Bot-only 250 ms playout prefill: more latency on /pause and /skip, and it doesn't make the
  test pass, since the test measures before the playout ring; (B) a NetEq minimum delay through a vendored
  webrtc-sys patch: heavy to carry; (C) detect host stalls and report inconclusive with evidence. **Jonas: C.**
- **Release notes:** generate the byte-identity section in CI, or keep it hand-written and fail the release on
  a mismatch. **Jonas: generate.**
- **Lightbox:** keep only the current picture, or the current picture and its neighbours. **Jonas: neighbours.**
- **Media tests:** serve pages from memory (covers page loads only, not signalling or media), or a loopback-only
  network namespace (covers everything, Linux only). **Jonas: namespace.**
- **Bot welcome:** no settle wait for welcomes, with the existing retry set; or run each welcome on its own
  goroutine (unbounded concurrency, ordering harder to reason about). **My call: no wait plus retry set.**
- **Supervisor race:** adopt keeps a "resume owed" mark; or the hand-off re-applies a resume over
  Supervisor-only saves. **My call: the resume-owed mark**, after a reproducing test.

## Items and decisions

### 1. #214 Bot music gap under host stalls (Jonas: "Detect host stalls"; amended to "Evidence on failure")

> **Amendment 2026-12-02 (Jonas: "Evidence on failure").** Calibration failed: squeezing the test's own cgroup
> (systemd-run MemoryHigh 400M/150M) gave 0 ms gaps in all 10 runs, 100M broke call setup and 60M hung, and
> machine-wide PSI on this host is dominated by other sessions (idle windows up to 1.7 s). With no data to set a
> rule from, there is **no "inconclusive" classification yet**: the test keeps failing on a gap over 150 ms, and
> its failure message prints the evidence for the window — its own cgroup's memory and io pressure
> (`/proc/self/cgroup` → `memory.pressure`, `io.pressure` totals), its process's major faults, and the longest
> scheduling stall seen in the window. The next real failure supplies the data to calibrate a rule later. Item 5
> follows the same rule. The ci:local marker plumbing (Task 2) stays in place, unused until a rule exists.
> The text below describes the original decision and is superseded where it conflicts.

**Today.** `bot_next_queued_track_gap_is_under_150_ms` (clients/desktop/dilla-media/tests/call.rs) measures the
silent gap at a track switch at the decoder output (`edge_of`, dilla-media/src/room.rs). Under heavy swapping
the gap reaches 90–301 ms. Batch 2's deep dive ruled out renegotiation, the jitter buffer, the SFU and the
detector; the lead is whole-process stalls of 112–128 ms. A longer playout buffer would not change what the
test measures (edges are taken before the ring), and cannot help a stalled process.

**Decision.**
- The test samples host stall evidence for the length of its measurement window: Linux PSI
  (`/proc/pressure/memory` and `/proc/pressure/io`, the `some avg10`/`total` counters) and its own process's
  major page faults (`/proc/self/stat` field 12), before and after the window.
- If a stall overlapped the window, the test reports **inconclusive** with the evidence ("host stalled: memory
  PSI total +N µs, major faults +M during the window") and does not assert the gap. Otherwise the 150 ms
  threshold and the 11 s window apply exactly as today.
- "Stalled" is a fixed rule in code, chosen by the builder from measurements on this machine, and recorded with
  its reasoning in the test. It must classify batch 2's failing runs (swap-heavy) as stalled and idle runs as not.
- An inconclusive result is a passing test plus one marker line `INCONCLUSIVE <test name>: <evidence>` on stdout.
  (Jonas, builder-check round: "Warn, fail on GitHub".)
  - **ci:local:** the job passes; its `summary.txt`/`summary.json` list each inconclusive test with the evidence.
  - **GitHub CI:** a marker fails the job, with the evidence in the log (`CI=true` / `GITHUB_ACTIONS=true`), because
    GitHub's runners should not stall and one that does is a finding.
- **Calibration** (Jonas: "Squeeze the test's cgroup"): the builder reproduces swapping by running the test in
  its own `systemd-run --user --scope -p MemoryHigh=…` scope, so only the test's processes are pushed into swap,
  records PSI and major-fault numbers for stalled and idle runs, and sets the rule from those. No machine-wide
  memory hog. The measurements and the rule's reasoning go in a comment by the rule.
- On non-Linux hosts (no PSI) the test behaves as today.
- #214 closes with this change and the evidence; the Bot playout path is not changed.

### 2. GIF memory edge cases (desktop, dilla-desktop/src/screens/attachments)

Batch 2's rule stays: a GIF plays only while at least half visible, within a shared 256 MB budget.

- **(a) Two windows on one channel.** Today `gif_cards` records one window per card; whichever window drew last
  owns it, and `gifs_frame_done` drops the decode when that window didn't see the card, even though the other
  window still shows it, so it flaps. **Decision:** sightings are recorded per (card, window); a card's decode
  is let go only when no window saw it this frame. (Builder's call on the data shape.)
- **(b) A newly landed GIF evicts itself.** Today the eviction victim is the card seen longest ago, and a
  loading card's last sighting dates from the frame that opened it, so when the budget is full it evicts
  itself. **Decision:** a card that just landed counts as seen at landing; eviction never picks it in the same
  fit. If the budget still cannot fit it, the oldest other card goes.
- **(c) Lightbox (Jonas: "Current + neighbours").** Today every picture shown in the full-screen viewer is held
  until it closes, outside the budget. **Decision:** while open, the viewer holds at most the current picture and
  the one before and after it; stepping releases anything else. Viewer pictures count toward the 256 MB budget.
  If the budget forces a choice, the current picture wins over GIF cards in the channel (it is what the person
  is looking at); neighbours are the first to go. (My calls below.)
  - The budget becomes "decoded bytes the app holds for display": playing GIF cards plus the viewer's pictures,
    stills and GIFs alike.
  - The current picture always shows, even if it alone exceeds 256 MB; then nothing else is held.
  - Viewer and card share one decode. Releasing the viewer's hold on a neighbour stops nothing the channel still
    shows: the decode lives while any holder holds it.

### 3. Bot welcome stalls the event stream

**Today.** A welcome on a live join runs inside the Bot's feed consumer (`cmd/dillabot/feed.go` →
`feed_handlers.go` `joined` → `runWelcome`). If the welcome channel's group turns busy between the busy check
and the send, `SendCoordinator.prepareSettled` waits up to 45 s (`sendSettleWait`) on the feed goroutine, and
every later event and ack waits behind it.
**Decision (builder's pick, recorded here):** the send coordinator takes a per-caller settle wait. The welcome
path uses no wait: a busy group maps to the existing "retry later" result, and the welcome joins the existing
retry set that is kicked when that channel group commits. Other Bot sends keep the 45 s wait. The welcome is
still sent exactly once (existing receipt), and never before the member can read the channel.

### 4. Bot music: a committed /play resume lost to an adopt pause

**Today (likely path, to be pinned by a reproducing test first).** /play commits revision R unpaused; before
the hand-off applies it, the Supervisor adopts R but keeps its local "paused" for the same track, then saves
R+1 still paused; the hand-off `ApplyPersistedSnapshot(R, start)` sees a newer revision and returns a conflict,
so the resume is lost and the player stays paused.
**Decision:** first a test that reproduces it deterministically (no sleeps; drive the interleaving). Then the
fix: adopting a stored state whose committed `Paused` is false marks a resume as owed even when the local
state was paused, so a later Supervisor save cannot persist the stale pause over the committed resume.
(Builder may choose the shape if the test shows a different path; the outcome is fixed: a committed /play
resume is never lost to a Supervisor save.)

### 5. Flaky test: music/youtube `TestAKilledSolverFallsBackAndIsStartedAgain`

**Today.** It depends on node starting and answering `init` within `JSC_START_TIMEOUT` = 5 s, twice; a slow
start falls back to yt-dlp's own node and fails the exact-title assertion, and a failed start sets a 5 s
backoff so the next lookup doesn't retry.
**Decision:** root-cause it like #214. Raising the timeout is not a fix. If the cause is a host stall, the test
uses the same stall detection as item 1 and reports inconclusive with evidence; if the cause is in our code
(e.g. the backoff starting from the wrong moment, or the test's "after" lookup racing the restart), fix that.
The stall-detection helper is shared between Go and Rust only by rule, not by code (each language its own
small helper, same rule).

### 6. Release notes say which files changed (Jonas: "Generate it in CI")

**Today.** `docs/deploy/releases/<tag>.md` carries a hand-written sentence about which server artifacts are
byte-identical to the previous release; gpui7's was wrong (it said the wasm core changed; it hadn't).
**Decision.**
- The server release workflow (`.github/workflows/release.yml`), after "Assets and SHA256SUMS" and before
  "Create the GitHub release", downloads the previous release's `SHA256SUMS` and writes a generated section into
  the notes it publishes: for each artifact, **changed** or **byte-identical** to the previous release, and what
  that means for its `.prev` rollback file (a real rollback, or a no-op).
- "Previous release" is the most recent published (non-draft) server release before this tag, of any series,
  because that is what `install.sh --upgrade` upgrades from. (My call.)
- Artifacts new in this release are listed as **new**; artifacts dropped are listed as **removed**.
- The section is added whether the notes come from `docs/deploy/releases/$TAG.md` or from the
  `--generate-notes` fallback. (My call.)
- Hand-written notes stop describing byte identity. A lint (in the release workflow and in ci:local's docs check)
  fails if a release notes file for a tag after v0.1.0-gpui7 mentions "byte-identical" anywhere (the generated
  section lives only in the published body, never in the repo). Older notes files are history and are not
  edited, except gpui7's correction below. (My call.)
- Desktop releases are out of scope (their notes are already generated by `scripts/desktop-gpui-release-notes.mjs`).
- The gpui7 notes correction already made by hand (repo copy, commit d143083a3) ships in this batch's PR.

### 7. Digest-mutation audit (from Homelab's finding)

**Today.** No test swaps the first two hex characters. Most negative controls XOR a byte (never a no-op). Two
in `client_identity.rs` (~2773, ~2776) set a fixed character on a fixed key; deterministic today, but a no-op if
that character were already there.
**Decision (my call on scope):** change those two to a mutation that always differs (replace the character with
a different one of the same alphabet), with an assert at each of the two sites that the mutated value differs
from the original. Every other mutation found is already never a no-op; no repo-wide sweep.

### 8. Media tests shielded from host network flaps (Jonas: "Loopback-only namespace")

**Today.** The browser media suite (`npm run test:e2e:media`, ci:local job `browser-media`) talks to a Vite dev
server, dilla-testhost and LiveKit over loopback, but Chromium still sees host network changes and aborts
(`ERR_NETWORK_CHANGED`) when this machine's network flaps.
**Decision.**
- ci:local runs the media suite inside an unprivileged user + network namespace with only loopback up
  (`unshare --user --map-root-user --net`, then `ip link set lo up`), so no host interface change reaches it.
- The whole browser-media job runs in one namespace: the audio server (`ci-audio-server.sh`), the media suite
  and the codec spec, with Vite, testhost, LiveKit and Chromium all started inside it. (My call.)
- It is a ci:local runner-level wrapper on that job, not a change to `desktop-ci.yml`'s steps; the workflow
  parity check stays green, and the wrapper is listed among ci:local's documented local-only behaviours.
- If unprivileged user namespaces are unavailable, ci:local fails that job with a clear message naming the
  sysctl, rather than silently running unshielded.
- GitHub CI is unchanged (its runners don't flap).
- Finding what flaps this host's network is out of scope.

## Constraints

- Flakes are bugs: no retries, raised timeouts or sleeps (item 1 and 5's "inconclusive" is a classification with
  printed evidence, never a silent pass).
- Never log E2EE content, drafts, names, keys, chords, pixels or window titles.
- ci:local before push; one PR for the whole batch (fewer PRs); user docs updated only where behaviour a person
  sees changed (lightbox memory, no visible change expected; Bot welcome timing).
- Opus reviews for the Bot send path and the Supervisor race (protocol/authz-adjacent).

## Left to the builder

The data shapes for per-window sightings; the exact PSI rule (from measurements); the section format of the
generated release-notes block; the namespace wrapper's shape inside ci:local.
