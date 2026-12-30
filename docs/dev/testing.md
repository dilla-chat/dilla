# Testing: the CI tiers and the release gate

Which checks run when, what each tier proves, and how a release finds a run it can trust. The design and its reasons are
in `docs/superpowers/specs/2026-11-18-ci-speed-design.md`; where that differs from this page, the workflows and
`scripts/server-release-gate.mjs` are right. `docs/dev/ci-local.md` covers running the CI jobs on your machine.

## The three tiers of desktop-gpui

`.github/workflows/desktop-gpui.yml` is one workflow with one `TIER` value. Every run is titled `desktop-gpui [<tier>]`
(`run-name`), and the release gate reads the tier from that title.

| Tier | When it runs | What it runs |
|---|---|---|
| `pr` | every pull request, narrowed by product area: the desktop jobs run for a desktop or shared change (`clients/desktop/**`, `core/**`, the Cargo files), and a Go change under `internal/**` runs only the Linux client shard (see `CONTRIBUTING.md`); a push to `main`, narrowed from the last green `main` push run (`scripts/ci-push-base.mjs`) and not repeated when a green PR run already proved the tree (see below). A main push always runs the two Bot shards | all Linux legs except the two Bot shards, which a pull request runs only when it changes the Bot; Windows build, unit tests, clippy and `gpui-win-package`; macOS build, `cargo test`, clippy and `gpui-mac-package` |
| `nightly` | `schedule` at 03:17 UTC (`17 3 * * *`) on `main`, or `workflow_dispatch` with `tier=nightly` | the `pr` tier plus the macOS call tests, the macOS parity screens, the two Linux Bot shards, the macOS VideoToolbox decode and the core's test with 4,097 leaves (Linux client shard, minutes long) |
| `release` | `workflow_dispatch` with `tier=release`, started by the release gate on a tag | the same set as nightly, on the tagged commit, without the Bot shards when main's push run on the tree has both green or running (the gate counts those jobs) |

The first four extra checks are moved out of the `pr` tier, not weakened: their assertions are the same in every tier. In the
`pr` tier the Bot shards are absent from the job matrix, so nothing builds or starts for them. The workflow's tier
conditions are pinned by `scripts/check-ci-workflow.mjs`.

One pull request does run the Bot shards: one that changes the Bot. The `bot` area of `scripts/ci-areas.mjs` is the
Bot's own paths (`internal/bot/**`, `internal/botsupervisor/**`, `internal/permbits/**`, `cmd/dillabot/**`, `core/dilla-bot-core/**`, the test
host's Bot side and the Bot's suites; the table in `CONTRIBUTING.md` lists them), and it adds those shards to the
pull request and nothing else. Until 2026-12-24 a change to the Bot was first tested by the push to `main`, after it had
merged. No other area turns `bot` on, `ci` included, and neither does a diff that cannot be read; `npm run check:ci`
holds `gpuiLinuxShards` to that.

The Bot shards are two jobs, always listed together (`BOT_SHARDS` in `scripts/ci-areas.mjs`):

- `gpui-linux-x64-bot` builds the test host and the Bot. It runs the `dilla-client` suites that need them, the ignored
  tests of the app's automation suites, and nine of those suites in full.
- `gpui-linux-x64-bot-app` builds neither. It runs the lint of the automation build and every other automation suite of
  `dilla-desktop`, with its library, binary and doc tests.

They were one shard until 2026-12-25, which took 57 to 80 minutes of a 90-minute limit in the runs of 23 and 24 December.
From those runs' times each of the two is estimated at 30 to 44 minutes. A new test file in
`clients/desktop/dilla-desktop/tests/` must be named in exactly one of the two steps: `npm run check:ci` says so, and the
shorter shard is the place for it.

The share frame-rate budgets (`a_60_fps_share_reaches_the_viewer_at_60_fps` and
`a_30_fps_share_reaches_the_viewer_at_30_fps`, in the Linux `desktop` shard) run in every tier with the same
assertions, each in its own `cargo test` call, the 30 fps one first. What a miss does differs:

- The 30 fps budget gates the nightly: a miss fails the step in the `nightly` tier. The step fails at its end, not at
  the miss: the 60 fps budget and the suites after it still run, so a red night reports on them too. In the `pr` and
  `release` tiers a miss is a `Share frame rate` warning on the run.
- The 60 fps budget is a `Share frame rate` warning in every tier. Its figure depends on the runner's CPU: on the shared
  runner it missed in 7 of the 8 nightly-tier runs of 20 to 24 December 2026, while the 30 fps budget held in all of
  them. The test's numbers are in the job's log on every run, met or missed (`--show-output`), so a real regression
  shows when you compare nights.

What each tier proves:

- `pr`: the change builds, passes the unit tests and lints on Linux, Windows and macOS. It says nothing about calls,
  parity screens, Bot behaviour or hardware video decode. A pull request that changes the Bot also proves the Bot
  shards' suites.
- `nightly` and `release`: the full set on one tree. Only these may release a desktop build. Because the nightly runs
  on `main`, it also keeps `main`'s sccache scope warm for the PR runs that read it.

Media coverage is the Rust `dilla-media` live tests (`clients/desktop/dilla-media/tests/`: real calls
through dilla-testhost's in-process LiveKit SFU, with every frame end-to-end encrypted). They run in the
`media` shard of the Linux job, in the `pr` tier too. There is no browser media suite any more.

`server.yml` has no tiers. It runs every area on every push to `main`, with no skip. The browser client and its
`desktop-ci.yml` workflow are gone: the two required checks are `server-ok` and `desktop-gpui-ok`.

### The golden screens

`clients/desktop/parity` compares what the app draws with a reference picture. A test loads a screen fixture
(`parity/fixtures/`), the app's automation build draws it headless (on the Linux runner through Mesa's software Vulkan driver, on your machine through its own), and
the harness compares the frame, and for most screens the text, with `parity/references/linux/`. Almost every reference is
a golden the app itself drew (`references/linux/native/`), blessed with `DILLA_PARITY_BLESS=1` and looked at by eye. A few
are frames of the removed web client: they are frozen, and nothing can shoot them again. No test launches a browser, and
`npm run check:ci` refuses a CI or release workflow that installs one. (`gpui-proofs.yml`, an experiment started by hand, does.)

The app embeds its own text faces, but an emoji and the katakana in the command list's `/shrug` row come from the
system's fonts. The Linux shards (`gpui-linux-x64-…`) install those by name (`GPUI_RENDER_FONTS` in `scripts/check-ci-workflow.mjs`) and
leave out IPA Mincho, which apt would add as a recommendation. The `gpui-linux-x64` job draws many of the same goldens with
the runner image's own fonts only. If a golden fails only on the runner, on a glyph or on where a line is cut, compare the
two jobs first: a golden that passes in `gpui-linux-x64` and fails in a shard points at the fonts.

### The Node tests

What JavaScript is left, and why, is in `CONTRIBUTING.md` ("JavaScript and TypeScript"). Node runs every test itself, the
`.ts` ones too, and there is nothing to compile.

| Command | What it tests | CI job |
|---|---|---|
| `npm run test:ci-check` | the CI, release and packaging scripts | `docs`, on every change |
| `npm run test:docs-check`, `test:brief-check`, `test:copy-check`, `test:store-identity` | the documentation checks and the Store identity | `docs` |
| `npm run test:bot-ops-check`, `test:socket-routes-check` | the Bot operation and socket route checks | `server-scripts` |
| `npm run test:desktop-auth` | the desktop app's browser sign-in page, on a stub browser. The script in `package.json` holds the exact number of tests | `server-scripts` |
| `npm test -w @dilla/protocol-vectors` | the protocol vector generator. Its runner names every test file and holds the exact number of tests (`COUNT` in `src/run-tests.ts`). Both count with `scripts/run-counted-tests.mjs`, because `node --test` alone passes an emptied file or a skipped test | `server-scripts` |
| `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts` | the app's strings and design tokens | `gpui-linux-x64` |
| `node --test scripts/gen-gpui-strings.test.mjs` (and `gen-gpui-tokens`, `behaviour-gates`, `check-log-privacy`) | the generated Rust tables are current, the behaviour gates, the log privacy rule | `gpui-linux-x64`, `gpui-win-x64`, `gpui-mac-arm64` |

### The Postgres legs of the Go tests

Some Go tests run on both engines: on SQLite always, and on Postgres when `DILLA_TEST_PG` names a server.
`go-postgres` is the one job that sets it. It runs `internal/store` and `internal/ops` whole and, of `internal/api`,
`internal/ds` and `internal/dillad`, every test that reads `DILLA_TEST_PG`, itself or through a helper in the package's
test files (`policyEngines` and the like). `scripts/go-shard.mjs` finds those tests in the source (`testsReading`), so a
new test that calls such a helper runs its Postgres leg with no list to edit. `go-api`, `go-ds` and `go` run those
packages without the variable, so a leg that `go-postgres` does not run would run nowhere. Until 2026-12-24 the job named its `internal/api` tests by one `-run`
pattern of name fragments, and 105 of the 119 tests with a Postgres leg were not in it.

`npm run check:ci` keeps the reading honest: in those three packages' test files the variable's name must be a string inside
the function that reads it. A constant or a package variable that holds the name is refused, and so is a package variable
that holds a function reading it, or a reading in `init` or `TestMain`: a test behind one of those would not be found.
And at least one test of each must read it. One of the API tests builds the Bot's native helper with `cargo`, under
a five-minute limit of its own; `go-postgres` builds it in a step before the tests, so a slow cold build does not use that
limit up. The job has three shards; its times in `scripts/go-shard-timings.json` are estimates
until a run with every leg has been measured.

A test that reads the variable in any other package fails `scripts/go-shard.test.mjs`: add its package to the
`go-postgres` set, or its Postgres leg runs in no job. Nine tests of `internal/ds` and `internal/dillad` ran that way
until 2026-12-25.

### What a required check requires

Each workflow ends in one job that needs the others: `server-ok` needs every other job of `server.yml`, and
`desktop-gpui-ok` every job of `desktop-gpui.yml` but `nightly-report`. The check passes only when every needed job
ended `success` or `skipped` and at least one succeeded. A skip is by design: an area the change does not touch, or a
`main` push that a pull request run already proved.

Every other result fails the check: `failure`, `cancelled`, an empty value, a word GitHub adds later, and `abandoned`.
GitHub reports `abandoned` to the job that needs one which never got a runner, while its API lists that job as
`cancelled`; the documentation of `needs.<job>.result` lists four results, and `abandoned` is not one of them. Until
2026-12-24 the checks failed on `failure` and `cancelled` only, so a pull request could go green with a Mac job that
never ran.

Both workflows carry the rule as the same step (jq over `toJSON(needs)`, no checkout). The nightly report applies it
to its own needs, which are the same jobs and `desktop-gpui-ok` itself (`conclusionOf` in
`scripts/ci-nightly-issue.mjs`), and `npm run check:ci` holds all three to the same two words. The step reads the
needs as one JSON object: text that is an array, or two objects, fails it, as it fails in the report script.
`ci-rerun-starved.yml` re-runs a run whose only damage is jobs that never got a runner, up to attempt 40 (about 10 hours
when each attempt starves) and within 24 hours; after that the check stays red until someone re-runs the job by hand. A
fork's pull request gets one re-run. A nightly that only starved opens no tracking issue and adds no comment while a
re-run follows; when `ci-rerun-starved` gives up, the issue says so. A real failure is told as before. The `[release]` run that the release gate dispatches is
not re-run by it, but by the gate itself, for as long as the gate can wait (340 minutes): GitHub starts no workflow when a run that `GITHUB_TOKEN` created ends.

### A main push that repeats a PR run

A push to `main` runs the `pr` tier again unless a green PR run already proved the same tree. `check-tree`
(`scripts/ci-same-tree.mjs`) decides, and the job `same-tree` that follows it is named `same-tree: skipped` (or
`same-tree: ran`). The other jobs skip themselves only when it is the skipped one, which happens only when:

- a `pull_request` run of this workflow into `main`, from this repository, concluded success and ran every desktop
  job (`COVERING_JOBS` in `scripts/ci-same-tree.mjs`; a run that skipped one by area proves nothing for the push);
- that run's head contained `main`'s previous commit (so the PR was up to date); and
- its tree equals the pushed commit's tree.

Any error, missing field or unexpected answer means "not covered". An uncovered push is not run in full: it is narrowed from the last green main push run
(`scripts/ci-push-base.mjs`), and every area runs only when no green base is found. A covered push skips everything except the two Bot shards, which still run. A skipped run concludes
success but proves nothing: the release gate never counts a run with a `same-tree: skipped` job.

### Rust compile cache

Every Rust job in CI uses sccache (`SCCACHE_GHA_ENABLED`, `RUSTC_WRAPPER=sccache`) and prints its stats at the end. The
release and sign builds do not: they stay clean and `--locked`.

The Linux dependency step in desktop-gpui CI bounds its apt fetch (`DILLA_APT_FETCH_TIMEOUT=600`, with retries;
`scripts/ci-apt-install.sh`). The release and proof installs have no bound.

## Keeping target/ small

Run cargo as `npm run cargo -- <args>` (for example `npm run cargo -- test --locked -p dilla-core`). It runs `cargo` as
it is, passes the exit code through, then sweeps `target/` and applies the cap, and prints one `target sweep+cap` line. If you
run plain cargo instead, run `npm run target:cap` afterwards. ci:local sweeps by itself, when a job that ran cargo finishes
and no other job is inside cargo.

- Since Rust 1.100 cargo writes each build unit to its own directory, `target/debug/build/<package>/<hash>/`. Its
  `fingerprint/` files name the unit (`lib-dilla_core`, `test-integration-test-voice`) and its `out/` holds what rustc
  wrote (`voice-<hash>`, `libdilla_core-<hash>.rlib`). One package has many units: its lib, each bin, each integration
  test, its build script. The sweep and the cap read this layout, and the `target/debug/deps` files that a toolchain
  before 1.100 left.
- The sweep removes only superseded output: `target/debug/incremental`, and an older hash of the same stem when a
  newer one exists. In `build/<package>/` that is the whole unit directory of a test, bin or example, or of a workspace
  crate's lib. In `deps` it is a test or bin executable, its `.d` file, or a workspace crate's rlib/rmeta. The newest of
  every stem stays. A check and a build don't supersede each other, and neither do a package's lib and its tests.
- A workspace crate's lib keeps its three newest unit directories, builds and checks counted apart. Several agents
  build different feature sets in one tree, each under its own hash, and with one kept they would rebuild each other's
  libraries. A test, bin or example keeps one, because nothing is built from it.
- After the sweep the cap applies (`DILLA_TARGET_CAP_GB`, default 120; 0 turns both off), oldest first. It takes the
  unit directories of tests, bins and examples, whole, and the files of `deps` and `examples`. It takes no library's
  unit directory that the sweep left: cargo rebuilds everything built from a library that was rebuilt, and runs the
  build script again when that library is a build-dependency. So `target/` can stay over the cap, and then the log
  line ends with `still over the cap: no test, bin or example is left to take, and the cap takes no library unit`.
  When unfinished builds less than a day old are among what is left (see below), the line names them instead:
  `still over the cap: no finished test, bin or example is left to take, 3 unfinished ones changed in the last 24 hours and wait, and the cap takes no library unit`.
- Pinned, never swept or capped, so a sweep never makes you rebuild native code: every build script's output (its unit
  directories, and the `target/*/build/<crate>-<hash>/` dirs of the layout before 1.100); the unit directories and deps
  artifacts of webrtc-sys, livekit*, libwebrtc, opus*, ring, aws-lc*, openssl*, libyuv* and deepfilter*, and of any
  crate whose build script's output is over 100 MB; `target/ci-local` and `target/release`. A unit directory of a
  workspace package is pinned by its package only (the vendored livekit, a crate with a big build script): a test
  named `ring` is the speaking ring, not the ring crate. A file of `deps` has no package to ask, so its name decides.
- A unit directory whose build didn't finish is never swept. When a unit's source changes, cargo rebuilds it in place
  under the same hash: it empties `fingerprint/<kind>-<target>` first and writes the 16 characters back only when the
  build succeeded. So a unit is finished when that file holds them, not when it is there. Below, an unfinished unit is
  one that finished before and whose rebuild is in flight, failed or was interrupted. Anything that can't be read with
  certainty stays too: a link, a directory not laid out as above, or a unit whose first build never finished, which
  lacks the `.json` file that names it.
- Such a unit protects itself and nothing more. It supersedes nothing, and it isn't one of the three a library keeps.
  It doesn't pin its package either, however big it is: the rest of the package is swept and capped as usual.
- The cap takes an unfinished unit in one case: it is a test's, a bin's or an example's, and nothing in its directory
  has changed for 24 hours. A failed build leaves its unit unfinished, and with it units that were to be built after
  it, each still holding the executable of its last build. If that hash is never built again they would stay for
  good. After a day they are leftovers, and they go before any finished executable, because cargo rebuilds an
  unfinished unit whatever it holds. An unfinished library's unit, an unfinished build script's and a unit that can't
  be read, one whose first build never finished among them, are never taken.
- Neither runs while a cargo or rustc is building under the repo, and that is checked before `target/` is read. They
  check again before every batch of removals (`incremental` whole, the superseded files of `deps` together, one unit
  directory, or one file the cap takes) and stop when a cargo has started. The log line then ends with
  `stopped: cargo started`; its counts are what went before, and the next run does the rest.
- On Linux the check reads `/proc`, which says whose a cargo is. Where there is no `/proc` (macOS) it asks
  `ps -A -o comm=` instead. That list has no working directory, so a cargo or rustc anywhere on the machine counts.
  If `ps` can't be run or fails, the sweep and the cap are skipped as if a cargo were running; on Windows, which has
  no `ps`, that is always. The log line then says
  `skipped, cargo is running or it is not: cannot tell, the process table could not be read`.
- The disk is btrfs with zstd compression, so file sizes (st_blocks) overstate the real disk use by about 3x. The cap
  compares those logical bytes, and the log line says so. The line counts files and unit directories apart:
  `swept 0 files and 54 unit directories, capped 0 files and 79 unit directories`.
- For agents: build with `npm run cargo -- <args>`, or run `npm run target:cap` after plain cargo; never `cargo clean`.

## A red nightly

A red nightly is loud and blocks releases until it is green again. The `nightly-report` job
(`scripts/ci-nightly-issue.mjs`) runs after every other job of a nightly run on `main` (not a branch dispatch, and not a cancelled run):

- if the run was red, it opens the issue `nightly desktop-gpui red` (label `ci-nightly`) or, when that issue is
  already open, comments on it. Both link the run;
- if the run was green, it closes the issue.

Green is the required check's rule: every job ended `success` or `skipped`, and at least one succeeded. So a failed job,
a cancelled one, one that never got a runner (`abandoned`) and a missed 30 fps share budget each make the nightly red.
A missed 60 fps share budget does not.

Whoever is on duty fixes a red nightly the same day (CI is fail-fast). The next green nightly closes the issue; the
gate stays shut while it is open.

## The release gate

`scripts/server-release-gate.mjs` re-derives everything from the GitHub API and never trusts a tag's name. A run
counts for a tag when its head commit's tree equals the tagged commit's tree.

### Desktop (`desktop-v*`, and `desktop-gpui-v*` before the split)

`desktop-release.yml` runs the gate with `--workflow=desktop-gpui` and `RELEASE_TAG` set:

1. It refuses while an open issue labelled `ci-nightly` exists.
2. It passes on the newest green `desktop-gpui.yml` run on the tag's tree titled `desktop-gpui [nightly]` or
   `desktop-gpui [release]`. A `[pr]` run never counts, and neither does any run with a `same-tree: skipped` job.
   The run must also prove the Bot suites: with both of its own Bot jobs green (`gpui-linux-x64-bot` and
   `gpui-linux-x64-bot-app`), or through main's push run on the same tree, whose two green Bot jobs count for it (a
   `same-tree: skipped` push still runs those shards, and its Bot jobs count). One green job of the two proves nothing,
   and jobs of two runs never add up. A later merge does not cancel these jobs once main's run has started
   ([Merging while a release gate waits](#merging-while-a-release-gate-waits)). While a push job is still running the gate waits for it; when one is red or
   missing, the run does not count. A push run alone never passes the gate.
3. If such a run is queued or in progress, it waits for it. Otherwise it dispatches `desktop-gpui.yml` on the tag with
   `tier=release` and follows that run: green passes; anything else, `cancelled` included, refuses. The dispatch sets
   `bot=false` while main's push run on the tree has both Bot jobs green or running, so the release run skips the Bot
   shards, and `bot=true` otherwise. A release run green without the Bot shards then needs main's two push Bot jobs to
   go green; if one goes red, the gate refuses, and you run `desktop-release.yml` by hand from the tag, whose dispatch
   then runs both Bot shards itself. The one exception to "anything else refuses" is a run that failed only
   because a job never got a runner (no runner, no steps, cancelled; the rule is `scripts/ci-rerun-starved.mjs`): the
   gate re-runs the failed jobs, keeps following the same run and does so again after every attempt that only starved. Any
   real failure refuses.
4. It waits at most 150 minutes in total, or 340 once it has re-run a starved run. That is the most one GitHub-hosted
   job allows (6 hours), room for some 20 starved attempts, so the limit of 40 attempts is not reached here. It then
   checks the issue again before it passes.

The gate reads the jobs of every attempt of a run, and refuses when it cannot get them all. GitHub needs about 0.15 s a
job and answers 502 after 10 s, so every script lists jobs through `listJobs` in `scripts/ci-rerun-starved.mjs`: 30 a
page, then 10 and 5 after a failure, with longer waits in between. A list that does not add up is read again after 8 s,
three times in all, and then refused; so is an empty one, unless the run may just have been queued.
`scripts/ci-watchdog.py` cannot import it and starts at 50 a page, so that it sees a running server run in one answer. A
run of 40 attempts (600 jobs) takes 20 pages, about a minute and a half.

`desktop-sign.yml` re-checks the same rule through `scripts/desktop-gpui-gate.mjs` but has no `RELEASE_TAG`, so it
never dispatches. It waits for a qualifying run that is queued or in progress only until its own job's 75-minute
timeout (`timeout-minutes` on the `gate` job); the script's 150-minute bound applies to the release workflow's gate,
whose `tag` job has no shorter timeout. The bound is the same 150 minutes in both gates; the sign gate's 75-minute job timeout cuts it short. With no qualifying run it refuses. In practice the sign run starts only after
the release run succeeded, so the release-tier run it needs is normally already green.

A release therefore costs one full Mac run on the tagged tree. When the tag's tree was already proved by a nightly (a
tag cut right after a green nightly, with no change in between), it costs nothing extra.

### Server (`server-v*`, and `v*` before the split)

`server-release.yml` needs a green `server.yml` run on the tag's tree that is a push to `main`. A
`pull_request` run never counts, even on the same tree: a PR run may skip areas, the `main` push runs every one. While
only such a run is queued or in progress, the gate polls every 30 seconds, up to 150 minutes. It refuses at once when the
tree has no run at all or its run concluded anything but success.

A green run of one workflow never satisfies the other workflow's gate.

### Merging while a release gate waits

A push to `main` never cancels a run of `server` or `desktop-gpui` on `main` that has started; a new commit of a pull
request still cancels that pull request's older run. Each workflow runs one push to `main` at a time and GitHub keeps
only the newest one waiting. So when three merges come close together, the second one's run is replaced before it
starts and ends `cancelled`.

- **Desktop:** nothing to do. A run that has not started has no Bot jobs, so the gate dispatches its release run with
  `bot=true`. When main's Bot jobs are already listed, their run has started and the next merge leaves it alone.
- **Server:** the gate needs the tagged commit's own `server` run. It waits while that run waits, and refuses when a later
  merge replaced it. So merge nothing between the tag and the start of that run (`RELEASING.md`, "Cut a release").
- **A re-run counts as a push.** A re-run of an older `main` run by hand joins as the newest waiting run and replaces a
  newer commit's run that waits. Before you re-run one, check that no `main` run of that workflow is `pending`. This
  follows from GitHub's rule for the group; nobody has seen it happen. `ci-rerun-starved` leaves a run alone once `main`
  has a newer commit or run. So when the tagged commit's `server` run starved and something was merged after it, re-run
  that run yourself.

The cost: a run that a later merge used to cancel now runs to its end, so a merge right after another waits for it, often
an hour or more. It never starts more than one push run's Mac jobs at a time.

### When the gate refuses

| Refusal | What to do |
|---|---|
| an open `ci-nightly` issue | fix the nightly, or run `desktop-gpui` with `tier=nightly` by hand on `main` and let it go green; the issue closes |
| the dispatched `[release]` run failed or was cancelled, so the release workflow's `tag` job refused | a re-run only helps for a flake (a job that never got a runner is already re-run by the gate, for up to 340 minutes): run `desktop-release.yml` again by hand (`workflow_dispatch`, "Use workflow from" the tag itself, and the `tag` input set to the same tag; the input is required), which dispatches a new `[release]` run. A real fix is a new commit, so it needs a new tag |
| the 150-minute bound (340 after a starved run) expired | desktop: re-run `desktop-release.yml` on the tag; it finds the in-progress or green `[release]` run. Server: when the tagged commit's `server` run is green, re-run the failed jobs of "server release". The 150 minutes include the time that run waited for the one before it |
| the sign workflow's gate found no qualifying run (a release run made a draft, but the tree has no green nightly or release run, or the nightly turned red meanwhile) | the sign gate refuses a re-run (attempt 1 only). Green the tree first (fix the nightly, or run `desktop-gpui` with `tier=release` on the tag), then dispatch desktop sign on main for the same tag and release run (`gh workflow run desktop-sign.yml --ref main -f tag=<tag> -f release_run=<desktop release run id>`); the draft stays. Deleting the draft (`gh release delete <tag> --yes`, keeping the tag) and running `desktop-release.yml` by hand as in the row above also works: its success starts a fresh sign run (`RELEASING.md`, "When a desktop run fails") |
| a "desktop sign" job never got a runner ("The job was not acquired by Runner of type hosted") | nothing at first, while the run's `attach` job has not succeeded: ci-rerun-starved dispatches one fresh "desktop sign" on `main` for the same tag and release run, and the draft stays. When the job was a build, the run's `starved-watchdog` job cancels the run, usually within a minute or two, so the fresh one need not wait for the other build. Dispatch nothing by hand while a sign run for the tag is unfinished. If a build of the fresh run starves too, the next follows by itself, at most 20 for a tag and within 24 hours of the green release run. After that: `gh workflow run desktop-sign.yml --ref main -f tag=<tag> -f release_run=<desktop release run id>`. Once `attach` has succeeded (the starved job is `publish`, `store-submit` or `feed`) ci-rerun-starved dispatches nothing and re-runs nothing: re-run the failed jobs yourself, `gh run rerun <desktop sign run id> --failed`, never all jobs (`RELEASING.md`, "When a desktop run fails") |
| a server tag on a `main` commit whose `server` run was cancelled | first see why. A run that `ci-watchdog` stops after a failed job also ends `cancelled`, and `gh run view` marks a failed job and a cancelled one alike, so list the jobs that really failed: `gh run view <run id> --json jobs --jq '.jobs[] \| select(.name != "server-ok") \| select(.conclusion == "failure" or any(.steps[]; .conclusion == "failure")) \| .name'`. If it prints a name, treat the run as a failure, not as a cancelled run. A real one needs a new commit and the next version. If nothing failed (a later merge replaced the run while it waited, or someone cancelled it), re-run that commit's `server` run (`gh run rerun <run id>`), wait until it is green, then re-run the failed jobs of "server release". A re-run waits its turn like a push, and the next merge can replace it again. Untried for a run replaced before it started |
| no run on the tree for a server tag | the tag is not on a `main` commit that ran `server.yml`; tag a `main` commit whose push run is green, or re-run that commit's `server` run (`server.yml` has no dispatch trigger) |
