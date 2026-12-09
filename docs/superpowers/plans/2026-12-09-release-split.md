# Release Split Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the server and the desktop app their own CI, tags, notes, signing and Pages folders inside the one repository, remove the old web client, and cross over with two bridge releases so no installed app or dillad breaks.

**Architecture:**
- One product area map (`scripts/ci-areas.mjs`) gates both CI workflows. `server.yml` and `desktop-gpui.yml` are always triggered and each reports one required check (`server-ok`, `desktop-gpui-ok`).
- Everything the GPUI app, the Go tests and the Rust tests read from `packages/*` moves first. Then the web client and `desktop-ci.yml` go.
- Phase B makes every tag parser accept both the old and the new formats. It adds a signed format-2 desktop feed whose entries carry their own `tag`, and moves Pages to a `gh-pages` branch where each release workflow commits only its own folder. The release workflows are renamed per product.
- Two bridge releases under the old tag formats (`v0.1.0-gpui17`, `desktop-gpui-v0.2.0-alpha.28`) carry the tolerance into the field before any new-format tag exists.

**Tech Stack:** GitHub Actions, Node 24 (`node:test`, built-in TypeScript type stripping), Go 1.27, Rust 2024 (GPUI desktop), Ed25519 signed feeds, GitHub Pages (branch source).

**Spec:** `docs/superpowers/specs/2026-12-09-release-split-design.md` (approved by Jonas; its "Decisions" and "Bridge releases" sections are binding). Recon with every consumer, parser and name dependency, all with file:line: `docs/superpowers/specs/2026-12-09-release-split-recon.md`. Read both before any task.

**Execution:** subagent-driven: one fresh implementer per task, then a fresh reviewer per task, and a whole-branch review per PR.

**Branches and PRs:**
- **PR A** (Tasks 1–5) on `feat/release-split`, the branch that holds the spec and this plan.
- **PR B** (Tasks 6–11) on `feat/release-split-b`, cut from main after PR A merges.

Tasks 1–5 are ordered so that every step leaves `npm run check:ci` passing. The moves come first and the deletion second, so nothing reads a deleted file. The area map is rewritten once, after the web areas are gone.

## Global Constraints

- **Flakes are bugs.** No sleeps, retries or raised timeouts in tests. Wait on conditions. The existing live-site poll in the Pages verify step is a deploy check, not a test, and stays as it is.
- **Privacy.** Never log E2EE content, keys, ids, device names, paths or URLs.
  - Feed and tag errors carry entry indexes and kinds, never tag text or a URL. `releasefeed`'s errors already follow this (`entry %d`).
  - A skipped feed entry is counted, never named.
- **Build environment:**
  - Prefix every cargo command with `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=2 AWS_LC_SYS_USE_SYSTEM=0`.
  - Run one cargo command at a time.
  - Check `df -h /home` first.
  - After a build: `rm -rf target/debug/incremental; find target/debug/deps -mmin +360 -delete`.
- **Commits:**
  - `git add <paths>`, then `git commit -s --only <paths>`. Never `git add -A`, never `git stash`.
  - Subject prefixes: `ci:`, `desktop:`, `server:`, `release:`, `docs:`.
  - Trailers: `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>` and `Claude-Session: https://claude.ai/code/session_012Nny5K2B969mk49QX3XSXG`.
- **Before push:** `npm run ci:local`, or `npm run ci:local -- --only <job>` for the jobs a task touched. The controller runs the full suite before each PR push.
- **User docs and WCAG every iteration.**
  - README "what works", `docs/user/` and `docs/dev/` are updated in Tasks 5 and 10.
  - No screen changes in this plan, so no screenshots are re-shot.
  - `cargo test -p dilla-desktop --test a11y` passes unchanged.
- **The desktop release tag equals the Cargo version.** Strip `desktop-gpui-v` or `desktop-v` from the tag and the result must equal `clients/desktop/dilla-desktop/Cargo.toml`'s `version`. The gate refuses anything else.
- **Feed URLs are byte-identical before and after:**
  - `https://dilla-chat.github.io/dilla/gpui-alpha/desktop-gpui-alpha.json`
  - `https://dilla-chat.github.io/dilla/beta/desktop-beta.json`
  - `https://dilla-chat.github.io/dilla/releases/releases.json`
  - The same holds for each URL's `.sig`, and for `beta/appcast-arm64.xml`.
- **The signing key and dillad's pinned key do not change** (`clients/desktop/release-trust.json`).
- **Tags:**
  - New formats: `server-vX.Y.Z` (the first is `server-v0.2.0`) and `desktop-vX.Y.Z-alpha.N` (the first is `desktop-v0.2.0-alpha.29`).
  - Old formats, still accepted everywhere: `v0.1.0-*`, `desktop-gpui-v0.2.0-alpha.N`.
  - `desktop-v0.1.0-beta.5` (Electron) is never a GPUI desktop release.
- **Existing tests stay unchanged** unless a task names them. A test that reads a moved file changes only its path.

## Review Focus

1. **A gpui17 dillad reads a releases feed that lists a tag no rule knows** (a future `mobile-v1.0.0`, or an unknown `kind`). It skips that entry and still lists the rest. The order, duplicate and size checks still hold across the skipped entry. Pinned in Task 6: `TestVerifySkipsUnknownTagsAndKeepsTheRest` and `TestVerifyOrderHoldsAcrossASkippedEntry`.
2. **The running post and the published post of `server-v0.2.0` are one release.** dillad's version is `0.2.0`, its running post's tag is `server-v0.2.0` (not `v0.2.0`), and the P20 dedupe still holds. Pinned in Task 6: `TestServerTagFollowsTheVersionLine` and `TestRunningPostOfANewFormatReleaseDedupesWithItsFeedEntry`.
3. **A signed format-2 desktop feed whose `tag` does not name its `version`** (`tag: desktop-v0.2.0-alpha.30`, `version: 0.2.0-alpha.29`). The updater and `/download/<platform>` both refuse it, so a signed typo can never send a download to another release. Pinned in Task 7: `a_tag_that_does_not_name_the_version_is_refused` (Rust), `TestFormat2TagMustNameItsVersion` (Go) and `build refuses a tag that is not the version's` (node).
4. **A gh-pages commit by one product changes only its own folder.** `beta/`, `.nojekyll` and the other product's folder stay byte for byte, and a folder outside the owned list is refused. Pinned in Task 9: `commitFolder leaves every other path byte for byte` and `commitFolder refuses a folder no workflow owns`.
5. **A main push that a green pull-request run covered still runs the Bot shard.** `same-tree` skips the PR-tier jobs, but `gpui-linux-x64-bot` runs, so a release tag never finds a Bot failure first (the alpha.24 failure mode). Pinned in Task 3 (`gpuiLinuxShards`) and Task 4: `the Bot shard runs alone on a main push that same-tree skips`.

---

## Phase A: CI split and the old web client removed (PR A)

### Task 1: Move what the desktop, Go and Rust tests read out of `packages/`

Suggested model: **sonnet**.

**The move map.** These are exact destinations. Use `git mv`, so history follows the files.

| From | To |
|---|---|
| `packages/web/src/strings/en.ts`, every non-test `.ts` that `en.ts` imports (transitively), `settingsEditing.ts`, `desktopOverrides.ts` | `clients/desktop/strings/` (same file names) |
| `packages/web/src/strings/strings.flow08…17.test.ts`, and the `en`-table and flow parts of `strings.test.ts` | `clients/desktop/strings/*.test.ts`, ported to `node:test` |
| `packages/design-tokens/src/{tokens,css,contrast,build,index}.ts` and their three `*.test.ts` | `clients/desktop/design/` (tests ported to `node:test`) |
| `packages/design-tokens/dist/tokens.css` | `clients/desktop/design/tokens.css` |
| `packages/ui/src/Icon/icons.ts` | `clients/desktop/design/icons.ts` |
| `packages/ui/src/Button/Button.css` | `clients/desktop/reference/web-client/Button.css` |
| `packages/web/src/settings/registry.ts` | `clients/desktop/reference/web-client/settings-registry.ts` |
| `packages/client-core/src/{gateway/gateway.ts, gateway/frames.ts, worker/controller.ts, http/routes.ts, http/negotiate-session.ts}` and every non-test `packages/client-core/src/sync/*.ts` | `clients/desktop/reference/web-client/client-core/<same relative path>` |
| `packages/client-core/src/http/socket-routes.ts` | `protocol/socket-routes.ts` |
| `packages/web/src/{desktop-auth-browser.ts, webauthn.ts}` and the files they import transitively (`desktop.ts`, `desktop-contract.ts`, the type-only `notify.ts`) | `internal/desktopauth/browser/` |

- `reference/web-client/` holds frozen copies of the retired web client. The tests that compared Rust to the live TS now compare it to these copies.
- `strings.test.ts` tests the web's `t()` and `format*` runtime, and those tests are not ported. Port only the assertions on the `en` table, the flow docs and `FORBIDDEN`. `strings/index.ts` is not moved.

**Files:**
- Modify the readers:
  - `scripts/gen-gpui-strings.mjs:34,36,40,185,186`; `scripts/gen-gpui-tokens.mjs:61-62` and the source path in its generated header.
  - `scripts/check-ui-copy.mjs:15,19`: `ROOTS = ['clients/desktop/strings']`, `ALLOWED_FILES = ['clients/desktop/strings/privacy.ts']`. Retarget `scripts/check-ui-copy.test.mjs` the same way.
  - `scripts/build-desktop-auth.mjs:4`: the entry becomes `internal/desktopauth/browser/desktop-auth-browser.ts`.
  - `scripts/check-socket-routes.mjs:21`; `internal/dillad/socket_routes_manifest_test.go:18`.
  - `internal/api/invites_test.go:893`; `internal/desktopauth/style_test.go:45`.
  - `clients/desktop/dilla-desktop-ui/src/tokens.rs:457` (in the generator's template); `clients/desktop/dilla-desktop-ui/src/metrics.rs:285,328`.
  - `clients/desktop/dilla-desktop/src/router.rs:562`; `clients/desktop/dilla-client/tests/gateway.rs:146`.
  - `clients/desktop/dilla-client/tests/support/dump-routes.mjs:30-33`, which also reads `protocol/socket-routes.ts` for `transport`; `clients/desktop/dilla-client/tests/support/dump-ops.mjs:13`.
  - `clients/desktop/parity/shoot.mjs:34`.
- Regenerate:
  - `clients/desktop/dilla-desktop/src/strings.rs` (header line only);
  - `clients/desktop/dilla-desktop-ui/src/tokens.rs` (header and the `include_str!` path only);
  - `internal/desktopauth/browser.js` (esbuild's module path comments change).
- `clients/desktop/design/build.ts` writes `clients/desktop/design/tokens.css`.
- Test:
  - `scripts/gen-gpui-strings.test.mjs` and `scripts/gen-gpui-tokens.test.mjs` (unchanged).
  - New `clients/desktop/strings/*.test.ts` and `clients/desktop/design/*.test.ts`.

**Interfaces:**
- Produces, for Tasks 2–4:
  - The paths in the table above.
  - The test command `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts`. Name it `DESKTOP_NODE_TESTS` in Task 4's pins.
- Nothing outside `packages/` reads `packages/{client-core,core-wasm,design-tokens,ui,web}` after this task, except the web client's own files and `desktop-ci.yml`, which Task 2 deletes.

- [ ] **Step 1: Port the tests first.**
  - Write `clients/desktop/strings/strings.flow08.test.ts` … `strings.flow17.test.ts` and `clients/desktop/strings/strings.test.ts`.
  - Keep every test name and assertion. Replace `vitest`'s `describe/it` with `node:test`'s, and `expect(a, m).toBe(b)` / `toEqual` with `assert.strictEqual(a, b, m)` / `assert.deepStrictEqual`. Drop the `// @vitest-environment` lines.
  - Doc paths resolve from the new location: `new URL('../../../docs/design/flows/08-server-admin.md', import.meta.url)`.
  - Port the three design-token tests the same way.
- [ ] **Step 2: Run** `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts`. Expected: FAIL, because `en.ts` and `tokens.ts` are not there yet.
- [ ] **Step 3: Move** every file in the table with `git mv`, then repoint every reader in **Files**. Run `node scripts/gen-gpui-strings.mjs`, `node scripts/gen-gpui-tokens.mjs`, `node clients/desktop/design/build.ts` and `node scripts/build-desktop-auth.mjs`.
- [ ] **Step 4: Verify**, one command at a time:
  - `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts scripts/gen-gpui-strings.test.mjs scripts/gen-gpui-tokens.test.mjs scripts/check-ui-copy.test.mjs`: PASS.
  - `npm run check:copy && npm run check:socket-routes && npm run check:desktop-auth`: PASS.
  - `git diff --stat -- clients/desktop/dilla-desktop/src/strings.rs`: 1 line changed (the header).
  - `go test ./internal/api -run TestLandingTokensMatchSignal`, `go test ./internal/desktopauth -run TestAppCSSTokensMatchDesignTokens` (it must run, not skip: check `-v`) and `go test ./internal/dillad -run TestSocketRouteManifestMatchesTheMux`: PASS.
  - `cargo test -p dilla-desktop-ui --lib`; `cargo test -p dilla-desktop --lib sections_match_the_web_registry`; `cargo test -p dilla-client --test http route_table_matches_ts`; `cargo test -p dilla-client --lib route_table_covers_ts_ops`; `cargo test -p dilla-client --test gateway negotiation_preferences_are_gateway_ts`; `cargo test -p dilla-parity --test screen shooters_agree_on_fixture`: PASS.
- [ ] **Step 5: Commit** `desktop: move the strings, tokens, icons and test references out of the web client` (only the moved and edited paths).

### Task 2: Remove the old web client and `desktop-ci.yml`

Suggested model: **opus**. The task is mostly deletion, but a missed consumer breaks CI unseen.

**Rulings:**
- **Keep:** `packages/media`, `packages/protocol-vectors`, `testkit/`, `e2e/media/**`, `e2e/package.json`, `e2e/tsconfig.json`, `e2e/playwright.media.config.ts`, and the `e2e/unit/*` tests that `e2e/media` or `clients/desktop` reach (`media-fixtures` at least).
- **Delete:**
  - `packages/{client-core,core-wasm,design-tokens,ui,web}` (what Task 1 left), and `core/dilla-core-wasm/spike/`.
  - From `e2e/`: `web/`, `tests/`, `spikes/`, `probe/`, `voice/`, `playwright.config.ts`, `playwright.core.config.ts`, `playwright.probe.config.ts`, and the `e2e/unit/*` tests that import `packages/web` or `e2e/web`.
  - `cmd/dillabot/testdata/control_latency_client.ts`, which nothing references.
  - `.github/workflows/desktop-ci.yml`, `eslint.config.js` and `experiments/noise/`.
  - Scripts: `check-css-vars`, `write-manifest`, `check-wasm-size`, `e2e-test-tools`, `test-workspaces`, `noise-build` and `noise-identity`, each with its `.test.mjs`.
- **Coverage dropped with `desktop-ci.yml`:** `dilla-core-wasm`'s wasm32 tests and clippy, and `packages/media`'s vitest, typecheck and schema check. The media shard still builds that wasm and drives the web peer end to end (`desktop_and_web_in_one_call`). This drop is listed as a question for Jonas. Do not add new jobs for it.
- **Root `package.json`:**
  - `workspaces`: `["packages/media", "packages/protocol-vectors", "e2e"]`.
  - `devDependencies`: `js-yaml` 4.3.2, and `typescript`, `esbuild` and `playwright`, each pinned exactly to the version `package-lock.json` resolves today (read it with `npm ls typescript esbuild playwright` before deleting anything). No `eslint*` or `typescript-eslint`.
  - `overrides`: keep only the entries whose package is still in the tree after `npm install`.
  - `scripts`: drop `lint`, `check:css`, `test:css-check`, `typecheck`, `typecheck:e2e`, `noise:*`, `test:wasm-size-check` and `test:manifest-writer`. `test` keeps its chain minus `check:css`, `node scripts/test-workspaces.mjs` and `npm run lint`. `test:ci-check` drops the deleted test files.
- **Moved off `desktop-ci.yml`'s `node` job**, into `server.yml`:
  - `npm run test:ci-check` becomes a step of the always-on `docs` job.
  - `npm run check:desktop-auth` becomes a step of `server-scripts`.
  - The UCD cache and `profile-text tables are current` become steps of `server-scripts`, each with step-level `if: needs.changes.outputs.text != 'false'`.
- **Other edits:**
  - `scripts/gen-profile-text-tables.mjs:3,213` stops writing `packages/client-core/src/profile-tables.ts`.
  - `scripts/check-bot-operations.mjs:19` drops the client half (`KNOWN_OPERATIONS` of `utilities.ts`), and its test drops the matching cases.
  - `server.yml` `go-native`: delete the `npm ci` step and its stale comment (`:342-349`), but only if `git grep -nE "esbuild|node_modules|npx" -- 'cmd/**/*_test.go' 'internal/**/*_test.go'` finds no test that needs them. Otherwise keep the step and fix the comment.

**Files:**
- Delete: the list above.
- Modify:
  - `package.json`, `package-lock.json` (by `npm install`), `.gitignore:10,32,33,37-39`, `.gitleaks.toml:18`.
  - `.github/workflows/server.yml` (`docs`, `server-scripts`, `go-native`).
  - `.github/workflows/ci-rerun-starved.yml:8`: `workflows: [server, desktop-gpui]`.
  - `scripts/ci-rerun-starved.mjs:19`: `AGGREGATE_JOBS = ['server-ok', 'desktop-gpui-ok', 'ci-watchdog']`.
  - `scripts/ci-areas.mjs`: remove `WORKFLOWS.desktop` and `JOB_GATES.desktop` only. The area map itself is Task 3's.
  - `scripts/check-ci-workflow.mjs`: remove `REQUIRED_JOBS.desktop`, `BROWSER_WEB_JOBS`, `WEB_SHARDS`, `MIN_BROWSER_WEB_TIMEOUT`, `UI_SHOTS_2C`, `UI_SHOTS_3`, `checkDesktopCiWorkflow` and its call, the desktop-ci entries of `REQUIRED_STEPS` (`:170-178,225-232,252,256,272,287,292,302-309`) and `'desktop-ci.yml'` from `SCCACHE_CI_FILES`. Update `checkRerunStarvedWorkflow` (`:2341-2344`) to the two workflows.
  - `scripts/ci-local-plan.mjs`: remove `JOB_MAP.desktop` and the web port blocks (`:161` and their users).
  - `scripts/ci-local.mjs`, wherever it names the removed jobs.
  - `scripts/behaviour-gates.mjs:17` (the comment only).
  - The comment-only mentions the recon lists in A2(b) and A4: reword each so it names no deleted path.
- Test:
  - `scripts/check-ci-workflow.test.mjs`, `scripts/ci-areas.test.mjs`, `scripts/ci-local.test.mjs`, `scripts/ci-local-plan.test.mjs` (if present), `scripts/ci-rerun-starved.test.mjs` and `scripts/check-bot-operations.test.mjs`: remove the cases of deleted jobs and files, and add the two below.

**Interfaces:**
- Consumes: Task 1's paths.
- Produces:
  - `WORKFLOWS` holds only `server`.
  - `REQUIRED_JOBS` holds only `server` until Task 4 adds `'desktop-gpui'`.
  - `AGGREGATE_JOBS` names `desktop-gpui-ok`, which Task 4 creates.

- [ ] **Step 1: Inventory.** Before deleting, run `git grep -nE "packages/(client-core|core-wasm|design-tokens|ui|web)\b|e2e/(web|tests|spikes|probe|voice|unit)\b|core-wasm/spike|desktop-ci\.yml|desktop-ok" -- . ':!docs/superpowers' ':!docs/deploy/releases' ':!docs/design' ':!docs/spikes' ':!packages' ':!e2e/web' ':!e2e/tests'`. Save the list in the task report. Every hit is either deleted or edited in this task, or in Task 5 for docs.
- [ ] **Step 2: Write the failing tests.**
  - In `scripts/check-ci-workflow.test.mjs`, add `the CI workflows are server and desktop-gpui only`. It asserts that `Object.keys(WORKFLOWS)` deep-equals `['server']`, that `existsSync('.github/workflows/desktop-ci.yml')` is false, and that `checkRerunStarvedWorkflow(REPO_ROOT)` reports `[]` with `workflows: [server, desktop-gpui]`.
  - In `scripts/ci-rerun-starved.test.mjs`, assert that `AGGREGATE_JOBS` deep-equals `['server-ok', 'desktop-gpui-ok', 'ci-watchdog']`.
- [ ] **Step 3: Run** `node --test scripts/check-ci-workflow.test.mjs scripts/ci-rerun-starved.test.mjs`. Expected: FAIL.
- [ ] **Step 4: Delete and edit** as ruled. Then run `npm install` and commit the new lockfile.
- [ ] **Step 5: Verify:**
  - `npm ci`: succeeds.
  - Step 1's `git grep`: no hits outside `docs/` (Task 5 fixes docs).
  - `npm run test:ci-check && npm run check:ci && npm test`: PASS.
  - `node -e "require('typescript'); require('esbuild'); require('playwright')"`: exits 0.
  - `cargo test -p dilla-client --test http route_table_matches_ts`: PASS, because the `typescript` package is now a root devDependency.
  - `npm run ci:local -- --only docs,server-scripts`: PASS.
- [ ] **Step 6: Commit** `ci: remove the old web client and desktop-ci.yml`. Stage the deletions with `git rm`, add the edited paths, and commit them all with `--only`.

### Task 3: The product area map and `server.yml` gating

Suggested model: **sonnet**.

**The map** (`scripts/ci-areas.mjs`):
- `AREAS = ['server', 'shared', 'desktop', 'server-contract', 'text']`. `code` stays the any-code output. `go`, `core`, `web` and `e2e` are gone: `go` becomes `server`, `core` becomes `shared`.
- `DOC_RULES`:
  - `docs/design/flows/**` → `['desktop']`, because the flow tests from Task 1 read them.
  - `protocol/*.md` → `['shared']`. The spec puts `protocol/**` in both products.
  - `core/**` → `['shared']`.
- `PATH_RULES`:
  - `ci`: `.github/**`, `scripts/**`.
  - `server`: `internal/**`, `cmd/**`, `go.mod`, `go.sum`, `sqlc*`, `deploy/**`, `.golangci.yml`. Two desktop files are server too, because Go tests read them: `clients/desktop/assets/brand/tray.png` and `clients/desktop/design/tokens.css`.
  - `shared`: `core/**`, `testkit/**`, `protocol/**`, `Cargo.*`, `rust-toolchain.toml`, `deny.toml`, `.cargo/**`, `package.json`, `package-lock.json`, `.nvmrc`, `packages/protocol-vectors/**`.
  - `desktop`: `clients/desktop/**`, `packages/media/**`, `e2e/**`.
  - `server-contract` (wire-facing; `cmd/dilla-testhost` links all of these): `internal/api/**`, `internal/auth/**`, `internal/gateway/**`, `internal/ds/**`, `internal/sfu/**`, `internal/cborx/**`, `internal/bot/protocol/**`, `internal/mlswasi/**`, `internal/desktopauth/**`, `internal/dillad/**`, `internal/server/**`, `internal/releasefeed/**`, `internal/desktopdownload/**`, `cmd/dilla-testhost/**`, `cmd/dilla-tlsproxy/**`.
  - `text`: `internal/auth/profile_tables.go`, `internal/auth/profile_text.go`, `internal/auth/testdata/rgi-zwj-sequences.txt`.
- `FORCES`: `ci` → every area; `shared` → `['server', 'desktop']`; every other area → `[]`.
- `JOB_GATES.server`:
  - `server-scripts`, `rust-native` and `rust-wasi` → `['server', 'shared']`. They were `['code']`, so a desktop-only PR ran them.
  - `vectors` and `deny` → `['shared']`.
  - Every `go*` job → `['server']`.
- `JOB_GATES['desktop-gpui']`: `gpui`, `gpui-mac-package` and `gpui-win-package` → `['desktop']`. `gpui-linux` is gated through `linux_shards` (Task 4), not through `gateExpression`.

**Files:**
- Modify:
  - `scripts/ci-areas.mjs`: the tables, the module comment and `reachableOutputs`' fallback list (`'core/x.rs'`, `'clients/desktop/x.rs'`, …). The CLI also writes `linux_shards=<JSON>`.
  - `.github/workflows/server.yml`: the `changes` job's outputs become the new names, and every gated job's `if:` becomes `gateExpression('server', job)`.
  - `scripts/ci-local.mjs` / `scripts/ci-local-plan.mjs` wherever they spell the old area names (`changedOutputs`, `everything`).
- Test: `scripts/ci-areas.test.mjs`. Rewrite every case that names an old area. Keep each case's intent; the expected sets use the new names.

**Interfaces:**
- Produces:
  - `export const AREAS` (above).
  - `export function gpuiLinuxShards(eventName: string, outputs: Record<string, boolean>): string[]`:
    - any event but `pull_request` → `['client', 'bot', 'desktop', 'media']`;
    - a pull request with `desktop` → `['client', 'desktop', 'media']`;
    - otherwise, with `server-contract` → `['client']` (the integration shard: `dilla-client`'s real-server suites);
    - otherwise `[]`.
  - The `changes` step output `linux_shards` is `JSON.stringify(gpuiLinuxShards(...))`.
  - `JOB_GATES['desktop-gpui']`, for Task 4.

- [ ] **Step 1: Write the failing tests** in `scripts/ci-areas.test.mjs`:

```js
test('a desktop-only PR runs no server job', () => {
  const outputs = areasFor(['clients/desktop/dilla-desktop/src/app.rs']);
  assert.deepEqual(outputs, { server: false, shared: false, desktop: true, 'server-contract': false, text: false, code: true });
  assert.deepEqual(ranJobs('server', outputs), []);
  assert.deepEqual(ranJobs('desktop-gpui', outputs).sort(), ['gpui', 'gpui-mac-package', 'gpui-win-package']);
});
test('a server-only PR runs no desktop job, and a wire-facing one only the Linux integration shard', () => {
  const store = areasFor(['internal/store/sqlite/messages.go']);
  assert.deepEqual(ranJobs('desktop-gpui', store), []);
  assert.deepEqual(gpuiLinuxShards('pull_request', store), []);
  const api = areasFor(['internal/api/messages.go']);
  assert.deepEqual(ranJobs('desktop-gpui', api), []);
  assert.deepEqual(gpuiLinuxShards('pull_request', api), ['client']);
  assert.ok(ranJobs('server', api).includes('go-api'));
});
test('core/, protocol/, Cargo.lock and rust-toolchain.toml run both products', () => {
  for (const file of ['core/dilla-core/src/lib.rs', 'protocol/vectors/x.json', 'protocol/02-delivery-service.md', 'Cargo.lock', 'rust-toolchain.toml']) {
    const outputs = areasFor([file]);
    assert.ok(outputs.server && outputs.desktop && outputs.shared, file);
    assert.deepEqual(gpuiLinuxShards('pull_request', outputs), ['client', 'desktop', 'media'], file);
  }
});
test('the Bot shard runs on every event but a pull request', () => {
  for (const event of ['push', 'schedule', 'workflow_dispatch']) assert.deepEqual(gpuiLinuxShards(event, areasFor(null)), ['client', 'bot', 'desktop', 'media']);
});
test('no product path is unknown', () => {
  for (const file of trackedFiles()) assert.ok(!classifyFile(file).unknown, file);
});
```

- [ ] **Step 2: Run** `node --test scripts/ci-areas.test.mjs`. Expected: FAIL (`gpuiLinuxShards` is not exported, and `desktop` is not an area).
- [ ] **Step 3: Implement** the tables and `gpuiLinuxShards` in `scripts/ci-areas.mjs`, and regate `server.yml`. Every `if:` must be exactly `gateExpression('server', job)`, and `check:ci` enforces that.
- [ ] **Step 4: Run** `node --test scripts/ci-areas.test.mjs scripts/check-ci-workflow.test.mjs scripts/ci-local.test.mjs && npm run check:ci`. Expected: PASS. `check:ci` may still report `desktop-gpui.yml` until Task 4; it must report nothing about `server.yml`.
- [ ] **Step 5: Commit** `ci: one product area map; server.yml runs only for server and shared changes`.

### Task 4: `desktop-gpui.yml` gated by area, with `desktop-gpui-ok` and the Bot shard on main pushes

Suggested model: **opus**. These are CI semantics, and a wrong expression silently skips a release gate.

**The workflow:**
- **Triggers.** `on.push` keeps `branches: [main]` with no `paths`. `on.pull_request` has no `paths`. The workflow must always report its check. `schedule` and `workflow_dispatch` stay.
- **New job `changes`.** It is a copy of `server.yml`'s `changes` job, with the outputs `desktop`, `shared`, `server-contract`, `code` and `linux_shards`. It needs nothing.
- **Roots** (`gpui`, `gpui-mac-package`, `gpui-win-package`):
  - `needs: [changes, same-tree]`
  - `if: ${{ !cancelled() && needs.same-tree.outputs.skip != 'true' && (<gateExpression('desktop-gpui', job)>) }}`
- **`gpui-linux`:**
  - `needs: [changes, same-tree]`
  - `if: ${{ !cancelled() && needs.changes.outputs.linux_shards != '[]' && (needs.same-tree.outputs.skip != 'true' || github.event_name == 'push') }}`
  - `strategy.matrix.shard: ${{ fromJSON(needs.same-tree.outputs.skip == 'true' && '["bot"]' || needs.changes.outputs.linux_shards) }}`
  - The effect: a covered main push runs only `gpui-linux-x64-bot`, an uncovered one runs all four shards, and a PR runs what its areas need.
- **New job `desktop-gpui-ok`**, the same shape as `server-ok`:
  - `needs`: every other job but `nightly-report`.
  - `if: always()`.
  - One step `if: contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled')` that runs `exit 1`, then `echo ok`.
  - `nightly-report` keeps needing every other job, `desktop-gpui-ok` included.
- **Header comment.** Replace the `desktop-ci.yml` sentence (`:3-4`) with the tiers and the area gating.

**Files:**
- Modify: `.github/workflows/desktop-gpui.yml` (`:1-127`, `:334-345`, and new jobs at the end before `nightly-report`).
- Modify `scripts/check-ci-workflow.mjs`:
  - `REQUIRED_JOBS['desktop-gpui']`: `['check-tree', 'same-tree', 'changes', 'gpui', 'gpui-linux', 'gpui-mac-package', 'gpui-win-package', 'desktop-gpui-ok', 'nightly-report']`, checked inside `checkDesktopGpuiWorkflow`: exactly these jobs.
  - `GPUI_SHARDS` (`:1631`) becomes the matrix expression above. Add `GPUI_LINUX_IF` and `gpuiRootIf(job)`.
  - `sameTreeProblems`: roots need `[changes, same-tree]`. `changes` is exempt from the reach rule, like `check-tree`.
  - `gpuiTierProblems`: the triggers must have no `paths` or `paths-ignore`.
  - A `desktop-gpui-ok` check mirroring `server-ok`'s (`:929-941`): job-level `if: always()`, needs every job but `nightly-report`, and the failure step. The `if: always()` FORBIDDEN exemption (`:854`) extends to this job only.
  - `GPUI_PINNED_STEPS`: add `DESKTOP_NODE_TESTS` (Task 1's command) to the `gpui` job's freshness steps, right after the strings test. Add the step to the workflow.
- Test: `scripts/check-ci-workflow.test.mjs` and `scripts/ci-same-tree.test.mjs` (if it pins roots).

**Interfaces:**
- Consumes: `gateExpression`, `JOB_GATES['desktop-gpui']` and `gpuiLinuxShards` from Task 3; `DESKTOP_NODE_TESTS` from Task 1.
- Produces:
  - The required check `desktop-gpui-ok`, for the ruleset in Task 5.
  - The job display name `gpui-linux-x64-bot`, which is unchanged.
  - The run-name `desktop-gpui [<tier>]`, which is unchanged, so `server-release-gate.mjs` `ACCEPTED_TITLES` still match.

- [ ] **Step 1: Write the failing tests** in `scripts/check-ci-workflow.test.mjs`, beside the existing `inJob`/`gpuiTierProblems` cases:
  - `the Bot shard runs alone on a main push that same-tree skips`. Parse the workflow and assert that `jobs['gpui-linux'].strategy.matrix.shard` equals the pinned expression and `jobs['gpui-linux'].if` equals `GPUI_LINUX_IF`. Either one changed through `inJob` is reported. The `push` clause and the `'["bot"]'` literal are what keep the Bot shard on a covered main push.
  - `desktop-gpui triggers on every change and always reports desktop-gpui-ok`. A `paths:` under `pull_request` is reported. A `desktop-gpui-ok` without `if: always()` is reported. A `desktop-gpui-ok` missing a need is reported.
  - `a desktop-gpui root runs only for its areas`. Replacing `gpui`'s `if` with `SAME_TREE_IF` alone is reported.
- [ ] **Step 2: Run** `node --test scripts/check-ci-workflow.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement** the workflow and the checks.
- [ ] **Step 4: Run** `node --test scripts/check-ci-workflow.test.mjs scripts/ci-same-tree.test.mjs scripts/ci-areas.test.mjs && npm run check:ci`. Expected: PASS, and `check:ci` reports `[]`.
- [ ] **Step 5: Commit** `ci: desktop-gpui runs by product area, reports desktop-gpui-ok, and runs the Bot shard on main pushes`.

### Task 5: ci:local, docs, and landing PR A

Suggested model: **sonnet** for the code and docs. The landing steps are the controller's.

**Files:**
- Modify `scripts/ci-local-plan.mjs`:
  - `EXTRA_JOBS['desktop-gpui'].script` adds `DESKTOP_NODE_TESTS` after the strings test.
  - `EXTRA_JOBS['desktop-gpui'].areas = ['desktop']`.
  - New `export function extraRuns(id: string, outputs: Record<string, boolean>): boolean`: true when the extra has no `areas`, or when one of its areas is not `false`.
- Modify `scripts/ci-local.mjs`: `--changed` and the full run select an extra only when `extraRuns(id, outputs)`.
- Test: `scripts/ci-local.test.mjs`, with `a desktop-only diff runs desktop-gpui locally and a server-only diff does not`.
- Docs:
  - `CONTRIBUTING.md:58,72-76,94,96,113,119` (the CI section: two workflows, two checks, the area map and what each PR runs).
  - `docs/dev/testing.md:9,29,70-112`; `docs/dev/ci-local.md:3-4,42`.
  - `README.md` "what works": the browser client is gone; the desktop app and dillad remain.
  - `clients/desktop/README.md:11`; `clients/desktop/OWNERSHIP.md:103`.
  - Every remaining doc hit of Task 2's inventory outside `docs/superpowers`, `docs/deploy/releases`, `docs/design` and `docs/spikes`.

- [ ] **Step 1: Write the failing test.** `extraRuns('desktop-gpui', areasFor(['internal/store/x.go']))` is false, `extraRuns('desktop-gpui', areasFor(['clients/desktop/x.rs']))` is true, and `extraRuns('codeql', areasFor(['internal/store/x.go']))` is true.
- [ ] **Step 2: Run** `node --test scripts/ci-local.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement**, and update the docs.
- [ ] **Step 4: Verify:**
  - `node --test scripts/ci-local.test.mjs && npm run check:docs && npm run check:docs-shots && npm run check:private-refs`: PASS.
  - The full `npm run ci:local` (controller): PASS.
- [ ] **Step 5: Commit** `docs: CI by product; the browser client is gone`.
- [ ] **Step 6: Land PR A (controller).**
  - Push and open PR A. Act on the first failing job.
  - Check on GitHub:
    - a throwaway desktop-only commit shows no Go jobs, and `server-ok` passes;
    - a throwaway server-only commit (`internal/store`) shows no Mac or Windows jobs;
    - a `core/` commit runs both.
  - Then revert the throwaway commits.
  - When PR A is green with `desktop-gpui-ok` reported, record ruleset 25709839 (`gh api repos/dilla-chat/dilla/rulesets/25709839`). Replace its `required_status_checks` with `server-ok` and `desktop-gpui-ok` (integration_id 15368), record it again, then merge.
  - After the merge, delete the branch remotely and locally.

---

## Phase B: tags, feeds, Pages, notes and decoupled releases (PR B)

Cut `feat/release-split-b` from main after PR A merges.

### Task 6: The server accepts both tag formats (Go, installers)

Suggested model: **opus**.

**Files:**
- Modify `internal/releasefeed/feed.go`:
  - `:62-65`: server tags are `^(?:v|server-v)<version>$`. Desktop tags are `^desktop-gpui-v<version>$`, or `^desktop-v<version>$` with a version at or above `0.2.0`, so Electron's `desktop-v0.1.0-beta.5` is never a desktop entry.
  - `:156-166`: an entry whose `kind` is unknown, or whose tag matches no pattern of its kind, is **skipped** instead of failing. The canonical-bytes, size, duplicate-tag, title, body, date and order rules still apply to every entry, skipped ones included. The order rule compares each entry with the one before it in the document, not in the output.
  - The doc comments.
- Create the function `ServerTag` in `internal/releasefeed/tags.go` (see **Interfaces**).
- Modify `internal/api/release_posts.go:39,155,226,249`: the running post's tag is `releasefeed.ServerTag(version)`.
- Modify `deploy/install.sh:370-378`, `deploy/install-bot.sh:100` and `deploy/proxmox-lxc.sh:197`: accept `v[0-9]*` and `server-v[0-9]*`. The message becomes `--version must be a release tag such as server-v0.2.0 or v0.1.0`.
- Modify `cmd/dillad/main.go:17-21` (doc: the tag without its `v` or `server-v`).
- Test:
  - `internal/releasefeed/feed_test.go`, with new fixtures through `internal/releasefeed/testdata/gen.mjs:25-49` (regenerate `testdata/releases.json`);
  - `internal/api/release_posts_test.go`;
  - `deploy/install_test.sh` (beside `:1074-1099`) and `deploy/proxmox_test.go:58`.

**Interfaces:**
- Produces:
  - `func ServerTag(version string) string`. It returns `"v"+version` when the version's major is 0 and its minor below 2, and `"server-v"+version` otherwise. An unparsable version gets `"server-v"+version`.
  - The new `releasefeed` tag rules, which Task 8's `releases-feed.mjs` `KINDS` mirrors exactly.
  - Verify's contract (doc comment): skipped entries are absent from `Feed.Releases` and are not logged by name.

- [ ] **Step 1: Write the failing tests:**
  - `TestVerifySkipsUnknownTagsAndKeepsTheRest`. A signed feed lists `server-v0.2.0`, `mobile-v1.0.0` with kind `server`, an entry with kind `mobile`, and `desktop-gpui-v0.2.0-alpha.28`. Verify returns 2 releases, `server-v0.2.0` and `desktop-gpui-v0.2.0-alpha.28`, and no error.
  - `TestVerifyOrderHoldsAcrossASkippedEntry`. An out-of-order pair separated by a skipped entry still fails with the "newest first" error.
  - `TestVerifyNeverListsElectronBetaAsDesktop`. `desktop-v0.1.0-beta.5` with kind `desktop` is skipped.
  - `TestServerTagFollowsTheVersionLine`. `0.1.0-gpui17` gives `v0.1.0-gpui17`, `0.2.0` gives `server-v0.2.0`, and `1.0.0` gives `server-v1.0.0`.
  - `TestRunningPostOfANewFormatReleaseDedupesWithItsFeedEntry`. A dillad running `0.2.0` queues `server-v0.2.0`, and the feed's `server-v0.2.0` entry adds no second running post.
  - In `install_test.sh`: `--version server-v0.2.0` downloads `releases/download/server-v0.2.0/dillad-linux-amd64`, and `--version desktop-v0.2.0-alpha.29` dies.
- [ ] **Step 2: Run** `go test ./internal/releasefeed ./internal/api -run 'TestVerify|TestServerTag|TestRunningPost'` and `bash deploy/install_test.sh`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Verify:**
  - `go test ./internal/releasefeed ./internal/api ./deploy ./cmd/dilla-testhost`: PASS.
  - `bash deploy/install_test.sh && bash deploy/install_bot_test.sh`: PASS.
  - `cargo test -p dilla-client --test releases -- --ignored`: PASS. Its fixtures (`tests/releases.rs:98,103,282`) keep old tags, which are still valid.
- [ ] **Step 5: Commit** `server: accept server-v and desktop-v tags, and skip a feed entry no rule knows`.

### Task 7: The format-2 desktop feed carries its own tag (signer, updater, download page)

Suggested model: **opus**. The task is about a signed-feed trust boundary.

**The format.**
- New URL: `https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json` (and `.sig`). It is the Pages folder `desktop/`.
- The document, in this key order: `{ format: 2, channel: "alpha", version, tag, publishedAt, expiresAt, assets }`.
  - `tag` is `desktop-gpui-v<version>` or `desktop-v<version>`.
  - Assets, validity and the key are format 1's.
- A format-1 reader refuses format 2, and a format-2 reader refuses format 1. That is the domain separation, and both readers stay strict.
- The old `gpui-alpha/desktop-gpui-alpha.json` (format 1) is written only by a release whose tag starts with `desktop-gpui-v`. That makes alpha.28 the last release it points at (Task 9).

**Files:**
- Modify `scripts/desktop-gpui-feed.mjs`:
  - `build(assetsDir, version, channel, { privateKey, trust, now, format = 1, tag })`. Format 2 requires `tag` and refuses one that is not `desktop-gpui-v${version}` or `desktop-v${version}`.
  - `verify(json, sig, trust, { channel, now, format = 1 })`.
  - `feedName`/`feedUrl` take the format: format 2 gives `desktop/desktop-${channel}.json`.
  - The CLI: `build <assetsDir> <version> <outDir> [--tag <tag>]`. With `--tag` it writes both formats when the tag starts with `desktop-gpui-v`, and only format 2 otherwise.
- Modify `clients/desktop/dilla-desktop/src/updater/feed.rs`:
  - `Document` gains `tag`. `verify` requires `format == 2` and a tag that names the version.
  - `Release` and `Update` gain `pub tag: String`.
  - `Update::url()` is `format!("{RELEASES}/download/{}/{}", self.tag, self.asset.name)`, with `pub const RELEASES: &str = "https://github.com/dilla-chat/dilla/releases"`. `DOWNLOAD_BASE` is removed.
  - The test helper `doc()` writes format 2.
- Modify `clients/desktop/dilla-desktop/src/updater/mod.rs:50,59,436,715-716`:
  - `FEED_URL` is the new URL.
  - The release page is `format!("{}/tag/{}", feed::RELEASES, update.tag)`, and `RELEASE_PAGE` is removed.
  - The pin test checks the new suffix `/desktop/desktop-alpha.json`.
- Modify `internal/desktopdownload/download.go`:
  - `Channel` gains `Format int`.
  - `GPUIAlpha` gets `Format: 2` and the new `FeedURL`. `Beta` stays format 1 with its `TagPrefix`.
  - `Feed` keeps the verified tag. `AssetURL` uses `downloadBase + tag + "/" + name` for format 2, and `TagPrefix` only for format 1.
  - Verify rejects a format-2 tag that does not name the version.
- Test:
  - `scripts/desktop-gpui-feed.test.mjs`;
  - `feed.rs` unit tests, including the moved `:568` URL test;
  - `internal/desktopdownload/{channel_test.go,gpui_feed_verify_test.go,download_test.go}`, with a regenerated fixture through the existing `gpui_feed_fixture_test.go` helper.

**Interfaces:**
- Produces, for Task 9:
  - `feedName(channel, format)`, and the file names `desktop-gpui-alpha.json` (format 1) and `desktop-alpha.json` (format 2).
  - `build(..., { format: 2, tag })`.
  - The CLI writes `<outDir>/desktop-alpha.json{,.sig}`, plus `<outDir>/desktop-gpui-alpha.json{,.sig}` when the tag is old-format.

- [ ] **Step 1: Write the failing tests:**
  - Rust `a_format_2_feed_downloads_from_its_tag`. Version `0.2.0-alpha.29` with tag `desktop-v0.2.0-alpha.29` gives the URL `https://github.com/dilla-chat/dilla/releases/download/desktop-v0.2.0-alpha.29/dilla-0.2.0-alpha.29-linux-x64.AppImage`.
  - Rust `a_tag_that_does_not_name_the_version_is_refused`. Version `0.2.0-alpha.29` with tag `desktop-v0.2.0-alpha.30`, or `desktop-v0.1.0-beta.5`, gives `Err(FeedError::Document)`.
  - Rust `a_format_1_feed_is_refused_by_the_new_reader`.
  - Go `TestFormat2TagMustNameItsVersion` and `TestFormat2AssetURLUsesTheFeedTag`.
  - Go `TestBetaStaysFormat1`: Beta's `AssetURL` is unchanged.
  - node `build refuses a tag that is not the version's`, and `an old-format tag writes both feeds, a new-format tag only the format-2 feed`.
- [ ] **Step 2: Run** `cargo test -p dilla-desktop --lib updater`, `go test ./internal/desktopdownload` and `node --test scripts/desktop-gpui-feed.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Verify:**
  - Step 2's commands: PASS.
  - `cargo clippy -p dilla-desktop --all-targets --locked -- -D warnings`: PASS.
  - `cargo test -p dilla-desktop --test a11y`: PASS.
- [ ] **Step 5: Commit** `release: a format-2 desktop feed whose signed entries carry their tag`.

### Task 8: Per-product release workflows, and release tooling for both tag formats

Suggested model: **opus**.

**Renames** (`git mv`, then edit):
- `release.yml` → `server-release.yml`, `name: server release`.
  - Triggers: `tags: ['v*', 'server-v*']`.
  - The `tag` job accepts `v[0-9]*` and `server-v[0-9]*`. `version` strips whichever prefix matched. `prerelease` is `true` exactly when the version contains `-`.
  - Dry run: a version of the form `0.0.0-dryrun.<n>` creates the GitHub release as a draft and stops. Nothing is published, so the releases feed lists nothing new.
  - The `releases-feed` job (`:279-290`), which started desktop signing, is deleted.
- `desktop-gpui-release.yml` → `desktop-release.yml`, `name: desktop release`.
  - Triggers: `tags: ['desktop-gpui-v*', 'desktop-v*']`.
  - The tag step (`:70`) accepts `^(desktop-gpui-v|desktop-v)(X.Y.Z-alpha.N)$`. It refuses a version below `0.2.0`, except the dry-run version `0.0.0-alpha.0`, and only under `desktop-gpui-v`: `desktop-v*` tags cannot be deleted under the ruleset.
  - The step outputs `tag`, so later steps use the tag instead of rebuilding it from a prefix.
- `desktop-gpui-sign.yml` → `desktop-sign.yml`, `name: desktop sign`.
  - `workflow_run.workflows: ['desktop release']`.
  - The `releases_only` dispatch input, `releases-gate` and `releases-sign` are deleted; Task 9 moves them.
  - The `WORKFLOW_REF` (`:462`) becomes `…/desktop-sign.yml@refs/heads/main`.

**Release scripts:**
- `scripts/desktop-gpui-gate.mjs:39-42,131,142,145,215`:
  - `SIGN_WORKFLOW = '.github/workflows/desktop-sign.yml'`, `RELEASE_WORKFLOW = '.github/workflows/desktop-release.yml'`, `RELEASE_WORKFLOW_NAME = 'desktop release'`.
  - `TAG` is the two-prefix pattern, with the 0.2.0 floor and the dry-run exception, and it returns `{ tag, version }`.
  - The version must equal the Cargo version.
- `scripts/releases-feed.mjs:9-11,73,152-153,216`:
  - `KINDS` mirrors Task 6 exactly.
  - `PROVENANCE` gives each kind a list: server `[{ file: 'release.yml', job: 'release' }, { file: 'server-release.yml', job: 'release' }]`, desktop `[{ file: 'desktop-gpui-release.yml', job: null }, { file: 'desktop-release.yml', job: null }]`. A release is vetted when any entry's run is green for its tag and commit, so old releases still vet.
- `scripts/server-release-notes.mjs:73`: `previousServerRelease` accepts `^(v|server-v)\d`.
- `scripts/desktop-gpui-release-notes.mjs:12,70,85`: the previous tag is the highest version at or above `0.2.0` among `desktop-gpui-v*` and `desktop-v*` tags. Compare versions, never the tag strings.
- `scripts/desktop-gpui-aur.mjs:24,53`: the source URL takes the tag as an argument.
- `scripts/server-release-gate.mjs`: no change. The `server.yml` and `desktop-gpui.yml` names stay.

**Name dependencies (recon section C):**
- `scripts/check-ci-workflow.mjs`:
  - `RELEASE_*` (`:1083-1167`): the file name, the tag pins `:1096-1105` and the removed `RELEASES_FEED_STEP` (`:1087-1092`). Add a pin that `server-release.yml` starts no workflow: no `gh workflow run` line.
  - `GPUI_RELEASE_*` (`:1890-1937`, `:1938`, `:1957`) and `GPUI_SIGN_*` (`:2064-2190`, `:2191`, `:2209-2211`): the `releases-gate`/`releases-sign` jobs go, and `GPUI_SIGN_JOBS` loses them.
  - `:837`, `:1814` (the loop list), `:2023` and `SCCACHE_CLEAN_FILES` (`:2397`).
- `testkit/tests/release_features.rs:128-129`.
- The comments in `scripts/install-ci-tool.sh:56`, `scripts/desktop-gpui-smoke-linux.sh:3` and `scripts/desktop-gpui-pages.mjs:8,295`.

**Files:** the workflows, scripts and tests above. Tests:
- `scripts/{desktop-gpui-gate,releases-feed,server-release-notes,desktop-gpui-release-notes,desktop-gpui-aur,check-ci-workflow}.test.mjs`;
- `cargo test -p dilla-testkit --test release_features`.

**Interfaces:**
- Consumes: Task 6's tag rules; Task 7's `feedName` and its CLI `--tag`.
- Produces, for Tasks 9–11:
  - The workflow names `server release` and `desktop sign` (`releases-feed.yml` watches both).
  - The `desktop-release.yml` tag-job outputs `tag`, `version` and `sha`. `desktop-sign.yml`'s `gate` passes `tag` on to the `sign` job, which runs `desktop-gpui-feed.mjs build … --tag "$TAG"`.

- [ ] **Step 1: Write the failing tests:**
  - `kindOf` returns `{ kind: 'server', version: '0.2.0' }` for `server-v0.2.0` and `{ kind: 'desktop', version: '0.2.0-alpha.29' }` for `desktop-v0.2.0-alpha.29`. It returns null for `desktop-v0.1.0-beta.5`.
  - `vet accepts a release made by either the old or the renamed workflow`.
  - The gate's `TAG`:
    - accepts `desktop-gpui-v0.2.0-alpha.28`, `desktop-v0.2.0-alpha.29` and `desktop-gpui-v0.0.0-alpha.0`;
    - refuses `desktop-v0.1.0-alpha.3`, `desktop-v0.0.0-alpha.0` and `desktop-v0.2.0-beta.1`.
  - `previousServerRelease` picks `v0.1.0-gpui17` before `server-v0.2.0` and `server-v0.2.0` before `server-v0.2.1`.
  - The desktop previous tag is `desktop-gpui-v0.2.0-alpha.28` for `desktop-v0.2.0-alpha.29`.
  - `check-ci-workflow`: `server-release.yml must start no other workflow` (a `gh workflow run` line is reported), and `the server tag job reads a server-v tag as a release, not a prerelease` (the pinned step text).
- [ ] **Step 2: Run** `node --test scripts/desktop-gpui-gate.test.mjs scripts/releases-feed.test.mjs scripts/server-release-notes.test.mjs scripts/desktop-gpui-release-notes.test.mjs scripts/desktop-gpui-aur.test.mjs scripts/check-ci-workflow.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Verify:**
  - Step 2's command: PASS.
  - `npm run check:ci`: `[]`.
  - `cargo test -p dilla-testkit --test release_features`: PASS.
- [ ] **Step 5: Commit** `release: server-release.yml, desktop-release.yml and desktop-sign.yml; both tag formats; no server-to-desktop dispatch`.

### Task 9: Pages from a `gh-pages` branch, one folder per workflow, and a shared releases-feed workflow

Suggested model: **opus**.

**Rulings:**
- **Folder ownership on `gh-pages`.** Seeded once with the live site byte for byte, plus `.nojekyll`. That file stops a branch build from running Jekyll, which would hide files and rewrite nothing we own.

  | Folder | Owner |
  |---|---|
  | `beta/` | nobody (frozen) |
  | `gpui-alpha/` | `desktop-sign.yml`, only for a `desktop-gpui-v` tag (frozen after alpha.28) |
  | `desktop/` | `desktop-sign.yml` |
  | `releases/` | `releases-feed.yml` |

- **New `.github/workflows/releases-feed.yml`** (`name: releases feed`):
  - It rebuilds and signs `releases.json` after either product's release. It is shared, not a desktop workflow, so a server release starts no desktop workflow.
  - Triggers: `workflow_run: { workflows: ['server release', 'desktop sign'], types: [completed] }` and `workflow_dispatch` (recovery).
  - Job `sign`: `environment: desktop-release`, the key's main-only environment. It runs only for a `success` conclusion, or a dispatch on main whose `GITHUB_WORKFLOW_REF` is main's file. Its steps are the old `releases-sign` steps, unchanged (fetch and vet with no key, sign with no network, verify).
  - Job `pages`: commits `releases/`. The "keep a live feed signed later" rule of `desktop-gpui-pages.mjs` stays.
- **Every job that pushes to `gh-pages`:**
  - `concurrency: { group: pages, cancel-in-progress: false }`;
  - `permissions: contents: write`, and no `environment: github-pages`;
  - it checks out `gh-pages` into `$RUNNER_TEMP/pages`, runs `pages-branch.mjs commit`, pushes with `git push origin HEAD:gh-pages` (never `--force`), then runs the existing live verify for its own files.
- **`desktop-sign.yml` `feed` job:** downloads the signed feeds from `sign`, then commits `desktop/`, and also `gpui-alpha/` when the tag starts with `desktop-gpui-v`. `upload-pages-artifact` and `deploy-pages` go.
- **`scripts/desktop-gpui-pages.mjs`:** `build` and `build-releases` (whole-site builds) are deleted. `fetchLive`, `checkBeta`, `checkLiveGpui`, `verify` and `checkTruth` stay, and `verify` checks only the files its caller built.

**Files:**
- Create:
  - `scripts/pages-branch.mjs` and `scripts/pages-branch.test.mjs` (added to `test:ci-check`);
  - `.github/workflows/releases-feed.yml`.
- Modify:
  - `.github/workflows/desktop-sign.yml` (the `feed` job);
  - `scripts/desktop-gpui-pages.mjs` and its test;
  - `scripts/check-ci-workflow.mjs`: a new `checkReleasesFeedWorkflow(root)` pins the triggers, the environment, the one key step and the concurrency group. `GPUI_SIGN_STEPS.feed` gets the branch-commit steps, `GPUI_FEED_PAGES_ARTIFACT` goes, and `GPUI_SIGN_ENVIRONMENTS.feed` goes. Every job with `git push origin HEAD:gh-pages` must have `concurrency.group: pages`.
  - its test, and `scripts/ci-local-plan.mjs` if it lists workflows.

**Interfaces:**
- Consumes: Task 7's `feedName` and file names; Task 8's workflow names.
- Produces:
  - `export const OWNED_FOLDERS = ['gpui-alpha', 'desktop', 'releases']`
  - `export const SEED_FILES`: `BETA_FILES`, `gpuiFiles('alpha')` and `['releases/releases.json', 'releases/releases.json.sig']`.
  - `export async function seed(outDir, { fetchImpl, trust, now }): Promise<string[]>`. It fetches `SEED_FILES` from `SITE`, checks them (`checkBeta`, `checkLiveGpui`, the releases `verify`), writes them byte for byte plus an empty `.nojekyll`, and returns the paths written.
  - `export function commitFolder({ repoDir, folder, fromDir, message, git = execFileSync }): { changed: boolean }`. It replaces `repoDir/<folder>/` with exactly the files of `fromDir`. It refuses a folder outside `OWNED_FOLDERS`. Before committing, it refuses any staged path outside `<folder>/`. An unchanged folder commits nothing.
  - The CLI: `pages-branch.mjs seed <outDir>` and `pages-branch.mjs commit <repoDir> <folder> <fromDir> <message>`.

- [ ] **Step 1: Write the failing tests** in `scripts/pages-branch.test.mjs`. Use a temporary git repository seeded with `beta/x`, `gpui-alpha/y`, `releases/z` and `.nojekyll`.
  - `commitFolder leaves every other path byte for byte`: after committing `desktop/`, `git diff --name-only HEAD~1` lists only `desktop/…`.
  - `commitFolder refuses a folder no workflow owns`: `beta` and `.` throw.
  - `commitFolder removes a file the new build no longer has`.
  - `an unchanged folder makes no commit`.
  - `seed writes the seven live files and .nojekyll, and refuses a bad beta signature`, with fake fetches.
  - In `check-ci-workflow.test.mjs`:
    - `every job that pushes gh-pages is in the pages concurrency group`;
    - `releases-feed signs on either product's release and nothing else holds the key outside desktop-sign's sign job`.
- [ ] **Step 2: Run** `node --test scripts/pages-branch.test.mjs scripts/desktop-gpui-pages.test.mjs scripts/check-ci-workflow.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Verify:**
  - Step 2's command and `npm run check:ci`: PASS.
  - `node scripts/pages-branch.mjs seed "$(mktemp -d)"` against the live site writes 8 files, and `sha256sum` of each equals `curl -fsS` of its URL.
- [ ] **Step 5: Commit** `release: Pages from gh-pages, one folder per workflow; releases-feed.yml re-signs releases.json for both products`.

### Task 10: Release notes per product with a checked wire line; RELEASING.md; docs

Suggested model: **sonnet**.

**Rulings:**
- **Notes paths.** New releases use `docs/releases/server/<version>.md` and `docs/releases/desktop/<version>.md`. `<version>` is the tag without its prefix (`0.1.0-gpui17.md`, `0.2.0-alpha.28.md`). `docs/deploy/releases/` stays as it is, for old tags.
  - `server-release.yml` reads `docs/releases/server/<version>.md` first, then `docs/deploy/releases/<tag>.md`.
  - `desktop-release.yml` requires `docs/releases/desktop/<version>.md`, except for the dry-run version. The GitHub notes are that file, then `desktop-gpui-release-notes.mjs`' generated change list.
- **The wire line.** Every file under `docs/releases/{server,desktop}/` has exactly one line matching `^Wire: (\d+)$`.
  - In the newest file of each product (by semver), N must equal `WireVersion` in `internal/auth/session.go` and `WIRE_VERSION` in `core/dilla-core/src/lib.rs`, and those two must be equal.
  - Older files keep the wire they shipped.

**Files:**
- Create:
  - `scripts/check-release-notes.mjs` with `export function wireVersions(root): { go: number, rust: number }` and `export function notesProblems(root): string[]`;
  - `scripts/check-release-notes.test.mjs` (added to `test:ci-check`).
- Modify:
  - `package.json`: `"check:release-notes": "node scripts/server-release-notes.mjs check && node scripts/check-release-notes.mjs"`.
  - `scripts/server-release-notes.mjs`: `RELEASES` also lints `docs/releases/server`.
  - The notes steps of `.github/workflows/server-release.yml` and `.github/workflows/desktop-release.yml`.
  - `scripts/desktop-gpui-release-notes.mjs`: `releaseNotes(version, { subjects, previousTag, curated })`, with the curated text first.
  - `scripts/check-ci-workflow.mjs` pins.
- Create `RELEASING.md` at the root, with one section for the server and one for the desktop:
  - tags, notes, the wire line, gates, signing, Pages folders, dry runs and recovery;
  - it absorbs `clients/desktop/RELEASING.md`, which is deleted, and every link to it is repointed.
- Docs:
  - `CONTRIBUTING.md:127-132`; `docs/deploy/README.md:386-394,425,433,503,617` (release notes and channels, and the new feed URL beside the frozen ones);
  - `docs/user/desktop.md:4,9,124,453` (tag names and where updates come from); `docs/dev/testing.md:70,96,108-112`; `README.md:62-64,157`.

- [ ] **Step 1: Write the failing tests** in `scripts/check-release-notes.test.mjs`, on temporary trees:
  - `the newest notes of each product must state the current wire`: `Wire: 6` in the newest server file is reported, and `Wire: 6` in an older file is not.
  - `a notes file without exactly one Wire line is reported`.
  - `the Go and Rust wire versions must agree`.
  - In `desktop-gpui-release-notes.test.mjs`: `the curated notes come before the change list`.
- [ ] **Step 2: Run** `node --test scripts/check-release-notes.test.mjs scripts/desktop-gpui-release-notes.test.mjs`. Expected: FAIL.
- [ ] **Step 3: Implement.** Write RELEASING.md and the docs.
- [ ] **Step 4: Verify:** `npm run check:release-notes && npm run check:ci && npm run check:docs && npm run check:private-refs`. Expected: PASS.
- [ ] **Step 5: Commit** `release: notes per product with a checked wire line; RELEASING.md`.

### Task 11: The bridge releases, and landing PR B

Suggested model: **sonnet** for Step 1. The rest is the controller's, in this order.

**Files:**
- Modify the desktop crates' `version` to `0.2.0-alpha.28`: `clients/desktop/dilla-desktop/Cargo.toml:3`, and every other crate or package file the current alpha bump touches (`git show 1425feb37 --stat` lists them), plus `Cargo.lock`.
- Create:
  - `docs/releases/server/0.1.0-gpui17.md`: the tolerance, the new feed reader, the tag formats, "self-hosters on gpui16 or older lose the releases channel once `server-v0.2.0` is listed: upgrade to gpui17", and `Wire: 7`.
  - `docs/releases/desktop/0.2.0-alpha.28.md`: the bridge, "updates now come from the new feed", and `Wire: 7`.
  - `docs/releases/server/0.2.0.md`: the first `server-v` release, with the same binaries, the new tag format and `Wire: 7`.

- [ ] **Step 1: Bump and write the notes.** Run `npm run check:release-notes` and `cargo test -p dilla-desktop --lib`. Expected: PASS. Commit `release: desktop 0.2.0-alpha.28 and the bridge notes`.
- [ ] **Step 2: Land PR B (controller).**
  - Run the full `npm run ci:local`, push, open PR B, and act on the first failing job.
  - Merge when green, then delete the branch remotely and locally.
- [ ] **Step 3: Switch Pages (controller, with Jonas's approval of the setting).** The full commands are the landing steps in `.superpowers/sdd/2026-12-09-release-split/task-9-report.md`.
  - `node scripts/pages-branch.mjs seed "$S"` into a new directory. Push it as the orphan branch `gh-pages` **with the controller's own credentials**, before any update ruleset exists, then add its first ruleset (`deletion`, `non_fast_forward`, no bypass).
  - **Deploy key** (Jonas, 2026-12-09): `ssh-keygen -t ed25519 -N ''` into a temporary directory, add the public half as a deploy key **with write access** (`gh repo deploy-key add ... --allow-write`), set the private half as the `desktop-release` environment secret `GH_PAGES_DEPLOY_KEY`, and delete the local private key. Both pushing jobs (`desktop-sign.yml` `feed`, `releases-feed.yml` `pages`) push only with it, holding `contents: read`.
  - Record `curl -fsS` sha256 of the three feed URLs, their `.sig` files and `beta/appcast-arm64.xml`.
  - **Before the switch**, let the `github-pages` environment deploy from the branch (final review C1): `gh api -X POST repos/dilla-chat/dilla/environments/github-pages/deployment-branch-policies -f name=gh-pages -f type=branch`. Without it every Pages build from `gh-pages` is refused.
  - `gh api -X PUT repos/dilla-chat/dilla/pages -f build_type=legacy -f 'source[branch]=gh-pages' -f 'source[path]=/'`.
  - When the Pages build finishes, `curl` again. Every hash must be identical (fix any difference with the controller's own credentials, still possible here).
  - **Lock the branch:** the second ruleset "gh-pages: only the deploy key updates" (`creation`, `update`), whose only bypass is deploy keys. Read it back with `gh api repos/dilla-chat/dilla/rulesets/<id> --jq .bypass_actors` and confirm exactly one actor, `DeployKey`. `gh api repos/dilla-chat/dilla/rules/branches/gh-pages --jq '[.[].type] | sort'` must print `["creation","deletion","non_fast_forward","update"]`. Two rulesets, because a bypass lifts every rule of its ruleset: the key may update the branch but never delete or force-push it.
- [ ] **Step 4: Server dry run (controller), before the ruleset update.**
  - Push `v0.0.0-dryrun.0` (the old `v` form: `server-release.yml` maps it from the version `0.0.0-dryrun.0`; a `server-v` version is 0.2.0 or later). Expect a green `server release` run that leaves a draft, and a `releases feed` run whose `releases/` commit lists no new entry.
  - No desktop dry run (final review I3): it needs Cargo at `0.0.0-alpha.0` on a `main` commit, and the merge commit is alpha.28. The alpha.28 release in Step 6 is the end-to-end proof.
  - Delete the draft and the tag.
- [ ] **Step 5: Release-tag ruleset (controller; approved).** Record ruleset 26690617, then add `refs/tags/server-v*` and `refs/tags/desktop-gpui-v*` to its include list and `refs/tags/v0.0.0-dryrun.*` and `refs/tags/desktop-gpui-v0.0.0-alpha.0` to its exclude list (the two dry-run tags stay deletable), and record it again. Then, because the write deploy key can push any ref, add the ruleset "tags: only admins create" on **all** tags (`~ALL`, not only the release patterns), with the rule `creation` and the bypass `{"actor_id":5,"actor_type":"RepositoryRole","bypass_mode":"always"}` (the repository admin role), in a ruleset of its own so the admin bypass never lifts 26690617's deletion rule. Read it back with `gh api repos/dilla-chat/dilla/rulesets/<id> --jq .bypass_actors` and confirm exactly one actor, the RepositoryRole 5 (admin). The dry-run tags in Step 4 are pushed by an admin, so that ruleset may come before or after them. Then (controller ruling DK-c), so a leaked write deploy key cannot push a branch whose workflows read repo-level secrets, add the ruleset "branches: only people create and update": target `branch`, include `~ALL`, exclude `refs/heads/main` and `refs/heads/gh-pages`, rules `creation` and `update`, bypass RepositoryRole 2 (maintain), 4 (write) and 5 (admin), each `bypass_mode` "always". Read it back with `gh api repos/dilla-chat/dilla/rulesets/<id> --jq .bypass_actors` and confirm exactly those three. No bot or workflow pushes branches today; a future one needs its own bypass entry. The command is in RELEASING.md, "Setting up the Pages branch (once)".
- [ ] **Step 6: Desktop bridge first** (final review M6), so gpui17's `/download` finds the new feed at once.
  - Tag `desktop-gpui-v0.2.0-alpha.28` on the PR B merge commit. Expect `desktop release`, then `desktop sign`, then `releases feed`.
  - Both `gpui-alpha/desktop-gpui-alpha.json` (format 1) and `desktop/desktop-alpha.json` (format 2, tag `desktop-gpui-v0.2.0-alpha.28`) verify.
  - An installed alpha.27 updates to alpha.28 through the updater.
- [ ] **Step 7: Server bridge.**
  - Tag `v0.1.0-gpui17` on the same commit. Expect a green `server release`, then a `releases feed` run.
  - `releases.json` lists `v0.1.0-gpui17` and `desktop-gpui-v0.2.0-alpha.28`, and its URL is unchanged.
- [ ] **Step 8: Homelab.** Tell the Homelab session to upgrade CT 144 to `v0.1.0-gpui17`. Confirm three things:
  - the doctor is clean;
  - the releases channel shows gpui17 and alpha.28;
  - `/download/<platform>` redirects to the alpha.28 assets.
- [ ] **Step 9: First new server tag.** Tag `server-v0.2.0` on the same commit. Its notes are `docs/releases/server/0.2.0.md`. CT 144's releases channel shows `server-v0.2.0` once, with no second running post.
- [ ] **Step 10: Remaining.** `desktop-v0.2.0-alpha.29` is the next desktop batch's release (it needs a Cargo bump PR), so it is not part of this plan. It is the first run that re-signs the frozen `gpui-alpha/` feed (final review I4): watch its `sign` and `feed` jobs keep alpha.28 there with fresh dates. Save the outcome with `/claude-obsidian:save`.
