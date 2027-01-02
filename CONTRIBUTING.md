# Contributing to dilla

## Sign-off

Every commit must carry a `Signed-off-by:` line (`git commit -s`), which certifies the Developer
Certificate of Origin in `DCO`. There is no contributor licence agreement and there will not be one.

Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md). Report security problems
privately, as [SECURITY.md](SECURITY.md) describes, never in a public issue.

## Cryptography rule

dilla uses only published standards, implemented in public code: MLS (RFC 9420), the RFC 9605
SFrame shape for media frames, HKDF-SHA256, HMAC-SHA256, SHA-256, AES-128-GCM, AES-256-GCM (the
protocol/06 header objects and protocol/04 attachments), Ed25519, X25519.
A pull request that introduces a construction not defined in one of those documents, or a
"simplified" variant of one, is closed without review. Ask first in an issue if you think an
exception is needed.

## Rust toolchain

The repository pins its Rust toolchain in `rust-toolchain.toml`. That file is a **rustup**
feature: a distribution-packaged `cargo` ignores it without printing anything at all, so a
contributor on such a machine builds with whatever their package manager last installed while
believing the pin applies. Run `scripts/doctor-rust.sh` to find out; it exits non-zero and lists
what is missing.

Install a user-scoped rustup once, without touching the system compiler:

```sh
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
  | sh -s -- -y --no-modify-path --default-toolchain none --profile minimal
~/.cargo/bin/rustup toolchain install 1.100.1 --profile minimal \
  --component clippy --component rustfmt \
  --target wasm32-unknown-unknown --target wasm32-wasip1
```

Then put `~/.cargo/bin` at the front of your `PATH`. That makes `cargo` and `rustc` rustup proxies
for every project on the machine, not only this one; it is the intended effect, and
`rustup self uninstall` reverses all of it. Nothing under `/usr` is modified, so a
distribution-packaged Rust keeps working if you remove the `PATH` entry.

Build with `npm run cargo -- <args>` (or run `npm run target:cap` after plain cargo): it sweeps the build output a newer
build superseded, so `target/` stays small. That covers cargo's unit directories under `target/debug/build/<package>/`
(the layout since Rust 1.100; a workspace library keeps its three newest) and the `target/debug/deps` files of the
layout before. It never touches the native crates' artifacts, so nothing expensive rebuilds. What is pinned and why is
in `docs/dev/testing.md`, "Keeping target/ small".

## Protocol changes

`protocol/` is normative. A change to any document there needs, in the same pull request:
1. a bump of the affected version integer (`e2ee_version`, `media_version` or the wire version),
2. regenerated vectors (`npm run vectors`) with the diff explained,
3. a note in `protocol/07-versioning.md` describing the compatibility window.

## JavaScript and TypeScript

The product has no JavaScript but one page: the server and the Bot are Go, the core and the desktop app are Rust. The
JavaScript and TypeScript in the repository is otherwise tooling, and Node 24 (`.nvmrc`) runs it as it is. There is no
compiler: Node strips the types from a `.ts` file when it runs it. Only the sign-in page is built. Tests use `node:test`.

| Where | What it is | Why it exists |
| --- | --- | --- |
| `scripts/*.mjs` | the documentation and CI checks, the generators, the packaging and release helpers | CI, the releases and `npm run ci:local` run them |
| `packages/protocol-vectors` | a second implementation of the wire formats, in TypeScript, with its own tests | it generates `protocol/vectors`, which the Rust and Go implementations are tested against, so an error in one of them shows |
| `clients/desktop/strings`, `clients/desktop/design` | the desktop app's strings and design tokens, as `.ts` data with tests | `scripts/gen-gpui-strings.mjs` and `scripts/gen-gpui-tokens.mjs` write the app's Rust tables from them |
| `internal/desktopauth/browser` | the page the system's browser shows for a passkey or identity-provider sign-in | WebAuthn needs a page of the instance's own origin. `scripts/build-desktop-auth.mjs` bundles it into `browser.js`, which `dillad` embeds; `npm run check:desktop-auth` holds the two together and `npm run test:desktop-auth` tests the page |
| `internal/releasefeed/testdata/gen.mjs` | writes the signed feeds a Go test reads | run by hand, when the feed format changes |
| `docs/design` | the browser scripts of the design prototypes | reference only: the prototypes are opened in a browser by hand, and Node runs none of it |
| `experiments/gpui-pixel-proof` | the reference renderer of an old experiment, with its own `package.json` | the one place that still uses Playwright. Only `gpui-proofs.yml` runs it, and only when started by hand |

The root `package.json` has two dependencies: `esbuild`, which bundles the sign-in page, and `js-yaml`, with which the
workflow checker and some script tests read YAML. `packages/protocol-vectors` has none. The jobs of `desktop-gpui.yml`
install no npm package, and `npm run check:ci` keeps it so. The release jobs install none either: `npm run test:ci-check`
walks the imports of every script that a job without an `npm ci` runs, and fails when one imports a package.

Nothing checks the types: neither `typescript` nor `@types/node` is installed, so an editor may report Node's own
modules as unknown; run the tests to know whether a `.ts` file is right.

## Documentation

The README's "What works today" and "What is not there yet", the user guide in `docs/user/` and its
screenshots describe what a person can do with the code at `main`, with a date. Every plan's closing task
brings them up to date in the same pull request:

1. update the README's "What works today" table and "What is not there yet" list, and their date;
2. update `docs/user/` for every screen, string or limit the plan changed (quote the strings from
   `clients/desktop/strings/en.ts`);
3. re-shoot the screenshots from the desktop app: `npm run docs:shots:desktop` (`scripts/docs-shots-desktop.mjs`).
   Add a shot to its manifest when the plan adds a screen worth showing. `npm run check:docs-shots` verifies every doc
   image is linked and made. The script is not part of CI.

The operator guide, `docs/deploy/README.md`, is updated by the task that changes what an operator runs or
configures.

## Commits

Conventional commits: `feat:`, `fix:`, `docs:`, `test:`, `refactor:`, `chore:`, `ci:`.

## Continuous integration

CI is two workflows, one per product, and each reports one required check:

- `server` (`.github/workflows/server.yml`, check `server-ok`): the Go server, the Rust core checks, the docs gates, the
  CI scripts' own tests, the installer and Bot operation scripts that a release ships, and the release build.
- `desktop-gpui` (`.github/workflows/desktop-gpui.yml`, check `desktop-gpui-ok`): the desktop app on Linux, macOS and
  Windows, and the desktop media call tests (`dilla-media`'s live tests).

Both checks are required on a pull request. A desktop change never waits for Go jobs, and a server change never starts a
Mac or Windows build. The browser client is gone: there is no web job, and no `desktop-ci.yml`.
The JavaScript that is left has no job of its own ([below](#javascript-and-typescript)).

`npm run ci:local` runs the server workflow, and the desktop app's Linux commands as one job, on your machine, reading
the jobs from the workflow files, so a failure shows up before the push. `npm run ci:local -- --changed` runs only the
jobs your branch's diff touches, which is what the pull request template asks for (a server-only diff skips the desktop
job); `npm run ci:local -- --doctor` checks the prerequisites (Docker for Postgres and the Rust toolchain among
them). If you cannot run some of it, say which parts in the pull request. See `docs/dev/ci-local.md`.

A pull request runs only the parts of CI it touches. Each workflow's `changes` job
(`scripts/ci-areas.mjs`, which holds the path table and has its own tests) reads the changed paths and sets one output
per area:

| Area | Paths | Also turns on |
| --- | --- | --- |
| docs | `docs/**`, any `*.md`, `LICENSE*`, `DCO`, `.superpowers/**` | nothing: only server's `docs` job and each workflow's check run (the docs, brief and copy checks and their tests, the docs screenshots, the private-reference guard and `check:ci`) |
| server | `internal/**`, `cmd/**`, `go.mod`, `go.sum`, `sqlc*`, `deploy/**`, two desktop files that Go tests read (`clients/desktop/design/tokens.css`, the tray icon), `protocol/*.md` (a Go test parses the route tables) | nothing: a server change does not start the desktop jobs |
| desktop | `clients/desktop/**`, `experiments/**`, `docs/design/flows/**` (the strings tests compare them) | nothing: a desktop change runs no Go job |
| shared | `core/**` (Markdown included: a vendored crate compiles its README), `testkit/**`, `protocol/**` (except `*.md`, which counts as server), `Cargo.*`, `package*.json`, the toolchain files, the protocol vectors | server, desktop |
| server-contract | every Go package under `internal/`, `cmd/dilla-testhost/**`, `go.mod`, `go.sum` | the server jobs, plus only the desktop workflow's Linux client shard (the desktop client's tests against the real server); never the Mac or Windows jobs |
| text | the profile-text generator, its tables and its rule (`internal/auth/profile_*`) | the server-scripts step that regenerates them |
| bot | the Bot's own paths: `internal/bot/**`, `internal/botsupervisor/**`, `internal/permbits/**`, `cmd/dillabot/**`, its helper crate `core/dilla-bot-core/**`, the test host's Bot side (`cmd/dilla-testhost/bot*.go`, `cmd/dilla-testhost/releases_feed*.go`, `clients/desktop/dilla-client/src/testing/host/**`) and the Bot's suites (`tests/bot.rs`, `tests/bot_admin.rs` and `tests/releases.rs` of `dilla-client`, `tests/bot.rs` and `tests/bot_admin.rs` of `dilla-desktop`) | only the desktop workflow's two Linux Bot shards, in a pull request too. It gates no job, and each path keeps the area it has above |
| ci | `.github/**`, `scripts/**` | every area but `bot` |

What that means in practice:

- A desktop-only pull request runs the desktop workflow and no Go job.
- A Go change under `internal/**`, `cmd/dilla-testhost`, `go.mod` or `go.sum` runs the server jobs and only the Linux
  client shard of the desktop workflow.
- A change under `core/` runs both workflows in full.
- A change to the Bot (the `bot` row) runs what its paths ran before and the two Linux Bot shards, estimated at 30 to 44
  minutes each: one runs the suites that need a live Bot or server, the other the app's own automation suites. No other
  pull request runs them, not even one that changes CI itself or one whose diff cannot be read; a push to main always
  runs both. A Bot change beside a path no rule names still runs them.
- A push to main runs every server area, and so does any run whose diff cannot be computed or touches a path no rule names. The desktop workflow narrows it from the last green main push run
  (`scripts/ci-push-base.mjs`), so a server-only merge after a green desktop state starts no Mac or Windows job. A main
  push always runs the two Bot shards, and a push that a green pull request run already covered (same tree) runs only those. When no green base is found, everything runs.

A gate tests `!= 'false'`, so a missing output runs the job.
Skipped jobs count as passed for required checks. Each `*-ok` job needs every other job of its workflow and passes only
when every one of them ended `success` or `skipped` and at least one succeeded. Every other result fails the check:
`failure`, `cancelled`, an empty value, a word GitHub adds later, and `abandoned`, which GitHub reports for a job that
never got a runner (its documentation lists four results, and `abandoned` is not one of them). The nightly report
applies the same rule (`conclusionOf` in `scripts/ci-nightly-issue.mjs`), and `npm run check:ci` holds both workflows
and the script to it. No container image is built or published. A new
job belongs to one workflow (`REQUIRED_JOBS` in `scripts/check-ci-workflow.mjs`) and needs `needs: changes`, an
`if:`, an entry in that workflow's `JOB_GATES`, and a place in the workflow's completion needs (server jobs go in `server-work-complete`, desktop-gpui jobs in `desktop-gpui-ok`'s `needs`);
`npm run check:ci` enforces them. A new test or build that reads a file from another area needs a path rule: a guard test in
`scripts/ci-areas.test.mjs` scans the sources for such reads. A new test in `internal/api`, `internal/ds` or
`internal/dillad` that runs on both engines needs no CI change: `go-postgres` runs every test there that reads `DILLA_TEST_PG`, itself or through a helper in
the package's test files (see `docs/dev/testing.md`).

The old browser client is gone, and no copy of it is kept: git history has it. The desktop client's Rust tests read the
server's own source instead: `protocol/socket-routes.json` for the routes (`protocol/README.md` § Socket route manifest)
and `internal/gateway/frame.go` for the gateway's ops. A server change that adds a route or an op therefore needs a row
in the client's table, or in the test's list of what the app does not use.

The server workflow has a `ci-watchdog` job (`scripts/ci-watchdog.py`). It cancels the run at the first failed job, so a broken
build does not keep the other jobs busy. The watchdog ignores a job that GitHub never gave a runner. It fails open: when its own API
calls fail, it stops watching with a warning and never cancels a run. "desktop sign" has its own small watcher in the same
script, the `starved-watchdog` job: it cancels the run only when its Mac or Windows build never got a runner.

`scripts/retry-on.mjs` retries a command, at most three attempts, only when its output matches a known network error.
It wraps `go mod download` in every Go job (`server-release.yml` included) and the macOS notarization staple in the native
desktop build (a retry notarizes again, so only the Apple service errors qualify). Evidence uploads run only when the
evidence exists.

`ci-rerun-starved.yml` re-runs the starved jobs of a `server` or `desktop-gpui` run, again after each attempt that starves,
up to attempt 40 and within 24 hours of the run's creation (once for a fork's pull request). It acts only on a run that concluded `failure`, when at least
one job never got a runner and no job really failed. A run with a real failure is never re-run, nor is one that a newer
commit or run has replaced, nor one whose branch is gone. A starved "desktop sign" run is not re-run but dispatched
afresh, at most 20 times for a tag ([RELEASING.md](RELEASING.md#when-a-desktop-run-fails)). A job that never got a runner fails the workflow's required
check, so the check is red between two attempts, and stays red after the last one until you re-run the job by hand.

### Dependency updates

Dependabot (`.github/dependabot.yml`) checks daily and opens at most one grouped pull request per ecosystem: Cargo, Go
modules, npm (the root's two packages, plus `experiments/gpui-pixel-proof`) and GitHub Actions. Major versions come in
a separate group per ecosystem, so a breaking major never holds back the minor and patch updates.

Every action in `.github` is pinned as `uses: owner/repo@<commit> # vX`: the full 40-digit commit, with its version behind
it. Dependabot rewrites both. `npm run check:ci` fails on a tag, a short commit or a missing version, and when one action
has two commits, so an update by hand changes every place at once (`grep -rn 'owner/repo' .github`). No script holds an
action's commit, so an update changes workflow files only. One exception: a new major of `upload-artifact` or
`download-artifact` also needs `ARTIFACT_MAJORS` in `scripts/check-ci-workflow.mjs`, after a look at whether the two still
fit each other. The check cannot tell whether a commit really is the version named behind it. When you review an update,
compare the two: `gh api repos/<owner>/<repo>/commits/<tag> --jq .sha`.

Dependabot does not touch `rust-toolchain.toml`. `rust-toolchain-bump.yml` reads the latest stable Rust daily and, when it
is newer than `channel`, keeps one issue open, "deps: Rust toolchain <ver>", which says what to change. It opens no pull
request: `GITHUB_TOKEN` may create no branch in this repository. It closes the issue once `main` has the new version.

The vendored forks in `core/vendor` (and the crates `[patch.crates-io]` replaces) are in the `ignore` list of the Cargo entry
and move by hand: check them against upstream once a month. Each patch and its reason is in `core/vendor/README.md`.

A release needs a green run of its own workflow on the tagged commit's tree. For `server-release.yml` that is a `server` run that
is a push to `main`, never a pull request run (`scripts/server-release-gate.mjs`, which waits up to 150
minutes for the commit's `server` run while it is still queued or in progress). The desktop client's tag workflow needs a
green nightly- or release-tier `desktop-gpui` run on the tree, dispatches one itself when there is none, and refuses
while a `ci-nightly` issue is open. The tiers and the recovery for a refused gate are in `docs/dev/testing.md`.
A `v*` tag on a main commit from before this change runs that commit's own `server-release.yml`, which has no server gate.

Release notes are written by hand, one file per release and product: `docs/releases/server/<version>.md` and
`docs/releases/desktop/<version>.md`, where `<version>` is the tag without its prefix (`0.2.0`, `0.2.0-alpha.29`).
`server-release.yml` uses the server file as the release body when it exists (a tag from before the split uses
`docs/deploy/releases/<tag>.md`); `desktop-release.yml` refuses a tag with no desktop file. Each file has exactly one
`Wire: <N>` line, and the newest of each product must name the wire the code speaks (`npm run check:release-notes`).
Desktop notes also need a `## What's new` section, the Microsoft Store listing's text: 2 to 4 lines for users, with no
ids and no wire talk.
Tags, gates, signing, the Pages feeds and recovery are in [RELEASING.md](RELEASING.md). Checklist for the notes:

- If `deploy/dilla.service` (or the copies `install.sh` and `install-bot.sh` embed) changed since the previous tag, say
  so, say what the change trades, and say that `install.sh --upgrade` and `install-bot.sh --upgrade` of the release
  must both run: only `install-bot.sh` rewrites `dilla.service`, and `install.sh` alone leaves the old unit.
