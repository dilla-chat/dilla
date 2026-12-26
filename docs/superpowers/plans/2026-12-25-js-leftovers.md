# JS leftovers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The repository's JavaScript footprint matches what is really needed: no unused compiler, no hand-mirrored copy of the removed web client, no Electron code in the server's sign-in page, no browser install in CI that nothing uses.

**Architecture:** Node stays, because the CI and release scripts, the protocol vector generator (an independent second implementation of the wire formats) and the sign-in page's build need it. What goes is everything that only looks needed. Tests that read the kept copy of the web client are pointed at the real authority (the Go server's source or `protocol/`), or at a literal in the test where the web client was the only source. Dependencies leave `package.json` in one last task, so the parallel tasks never touch the lock file.

**Tech Stack:** Node 24 (`.nvmrc`, type stripping), `node:test`, Go, Rust, esbuild (kept).

**Spec:** the scout report `.superpowers/sdd/2026-12-25-small-client-wins/task-6-scout.md` (read it; it gives file:line for every claim below). Jonas asked on 2026-12-25 why Electron, TypeScript and JS dependencies are still in the repo.

## Global Constraints

- Branch `fix/winter-followups`, the shared tree. The rules in `.superpowers/sdd/takeover-2026-12-25.md` bind every task: no private builds of core, client or desktop crates; `CARGO_BUILD_JOBS=2 TMPDIR=/home/thim/.cache/dg npm run cargo -- … --locked`; one git command per shell call; `git add <paths>` then `git commit -s --only <paths> -F <message file>`; no push.
- **Only Task 5 edits `package.json`, `packages/protocol-vectors/package.json` dependencies, `package-lock.json` and `.github/dependabot.yml`.** Tasks 1 to 4 leave dependencies listed even when their last importer is gone.
- No behaviour of the product changes, with one exception named in Task 3 (dead Electron code leaves the sign-in page; the page a browser shows must work exactly as before).
- A check that is removed is replaced by a stronger or equal one, or the plan names it as dropped with the reason. Nothing is deleted "because it is old" while a test, a script or a workflow still reads it.
- Strings and design tokens stay `.ts` files: Node runs them by type stripping and converting them drops no dependency.
- `esbuild`, `js-yaml` and the Node scripts stay.
- Documents say what is true after the change: `CONTRIBUTING.md`, `docs/dev/testing.md`, `clients/desktop/README.md`, comments in generators.
- Logging and secrets rules of the project apply unchanged.

## Review Focus

- A route the Go server serves that the Rust client's table does not know, or knows with the wrong transport: the new route test must fail for it (Task 1).
- A gateway op the server can send that the Rust client does not route: the new op test must fail for it (Task 1).
- The sign-in page in a real browser after the Electron code is gone: passkey sign-in, the password + TOTP path, the hand-back to the desktop app (Task 3).
- The Linux render tests after the Chromium install step is gone: fonts and system libraries they got from `--with-deps` (Task 4).
- The protocol vectors: every assertion the vitest files made is still made, and the regenerate-and-diff steps still run (Task 2).

---

### Task 1: Tests read the real authority, the web-client copy goes

**Files:**
- Create: `protocol/socket-routes.json`
- Delete: `protocol/socket-routes.ts`, `clients/desktop/reference/web-client/` (all 15 files), `clients/desktop/dilla-client/tests/support/dump-routes.mjs`, `clients/desktop/dilla-client/tests/support/dump-ops.mjs`
- Modify: `scripts/check-socket-routes.mjs` (+ its test), `internal/dillad/socket_routes_manifest_test.go`, `internal/bot/client/socket_routes.go` (comment only), `clients/desktop/dilla-client/tests/http.rs`, `clients/desktop/dilla-client/src/sync/route.rs` (its test), `clients/desktop/dilla-client/tests/gateway.rs`, `clients/desktop/dilla-desktop/src/router.rs` (its test), `clients/desktop/dilla-desktop-ui/src/metrics.rs` (its test), every comment that names `socket-routes.ts` or `reference/web-client`, `CONTRIBUTING.md:137-138`, `scripts/check-ci-workflow.mjs` and `package.json` scripts only where they name a moved path.

**Interfaces:**
- Produces: `protocol/socket-routes.json` = `{ "socket": [{"method","pattern"}…], "httpOnly": […], "preGateway": […] }`, the three lists of today's file in the same order, with the file's leading comment moved to `protocol/README.md` or the protocol document that describes socket routes (JSON has no comments).

- [ ] **Step 1: the manifest becomes data.** Convert the three lists by script, check the counts match, delete `socketRouteFor` (no caller) and the broken `import type … from './client'`. Point `check-socket-routes.mjs` and the Go test at the JSON. Run `npm run check:socket-routes`, `node --test scripts/check-socket-routes.test.mjs`, `go test ./internal/dillad/ -run 'SocketRoute|HTTPOnly|BotRuntimeRoutes'`: all pass, and each fails when one entry is removed from the JSON (show it once, restore).
- [ ] **Step 2: the route test.** Replace `route_table_matches_ts` in `tests/http.rs` with `route_table_matches_the_server_manifest`: every entry of `routes::TABLE` has its method and path (in the manifest's `{name}` pattern form) in exactly one of `socket` (then `transport == Transport::Socket`) or `httpOnly` (then `Transport::Http`); every `socket` entry the app uses is in the table. Routes the desktop app deliberately does not call (Bot runtime, admin tools it has no screen for) are listed by pattern in the test with one reason each; an unlisted manifest route missing from the table fails. First show it failing: remove one table entry's manifest line in a scratch copy of the JSON passed by env var or by a unit-level helper, not by editing the tree. What the old test also compared (body kind, auth, max body, ok statuses) was a comparison with the hand-edited copy; it is dropped, and the report says so.
- [ ] **Step 3: the op test.** `route_table_covers_ts_ops` in `src/sync/route.rs` read the op numbers the web client dispatched on. Find the authority for gateway ops in the Go source (the op constants in `internal/gateway`) and for which of them the server sends to an app; the test becomes `route_table_covers_the_servers_ops` and reads that source the way the old one read TypeScript. If no machine-readable authority exists for "sent to an app", check in the dumper's present output as a plain list beside the test, sorted, with a comment that it is the set at 2026-12-25 and how to extend it; say which you did and why.
- [ ] **Step 4: the three small readers.** `tests/gateway.rs:142-170` (literal lines of `gateway.ts`), `router.rs:620-640` (settings section ids), `metrics.rs:327` (`opacity: 0.4` in `Button.css`): each asserted that the Rust port matched the web client. Where the Go source or `protocol/` holds the fact, read that; otherwise the test keeps the literal value itself with a comment naming the design source (the settings handoff, the Signal tokens), or is deleted when it would only compare the code with itself. One line per test in the report.
- [ ] **Step 5: delete the copy and the two dumpers**, fix every reference (`git grep -n "reference/web-client\|socket-routes.ts\|dump-routes\|dump-ops"` returns only history under `docs/superpowers/` and `docs/releases/`). `CONTRIBUTING.md` says what is true now.
- [ ] **Step 6: run** `cargo test -p dilla-client --test http --test gateway --locked`, `cargo test -p dilla-client --lib --locked route`, `cargo test -p dilla-desktop --lib --locked router`, `cargo test -p dilla-desktop-ui --lib --locked metrics`, clippy `-D warnings` for the three crates, `npm run check:ci`, `npm run test:ci-check`, `npm run check:docs`, `npm run check:private-refs`.
- [ ] **Step 7: commit** in two commits: manifest + Go + script; Rust tests + deletion + documents.

### Task 2: Protocol vector tests on `node:test`

**Files:**
- Modify: the 13 `packages/protocol-vectors/src/*.test.ts`, `packages/protocol-vectors/package.json` (the `test` script only), `.github/workflows/server.yml:120` only if the command changes, `scripts/ci-local-plan.mjs` if it mirrors that step.
- Delete: `packages/protocol-vectors/vitest.config.ts`, `packages/protocol-vectors/tsconfig.json` (nothing runs it; it fails with 38 errors today).

- [ ] **Step 1:** record what runs today: `npm test -w @dilla/protocol-vectors` → number of files, tests and assertions (count `expect(` per file into the report).
- [ ] **Step 2:** convert each file to `node:test` + `node:assert/strict`, one for one: `describe`/`it` kept, `expect(a).toEqual(b)` → `assert.deepStrictEqual(a, b)`, `toBe` → `assert.strictEqual`, `toThrow` → `assert.throws` with the same matcher, `rejects` → `assert.rejects`. No assertion is dropped or weakened; a vitest matcher with no exact equivalent is written out by hand. The `test` script becomes `node --test "src/**/*.test.ts"` (or the form Node 24 needs; `npm test -w @dilla/protocol-vectors` stays the command).
- [ ] **Step 3:** same number of tests pass as in Step 1; break one vector expectation by hand and see the matching test fail; restore. `npm run vectors -w @dilla/protocol-vectors` still regenerates byte-identical JSON (`git status --short protocol/vectors` empty).
- [ ] **Step 4:** commit.

### Task 3: The sign-in page loses its Electron bridge

**Files:**
- Modify: `internal/desktopauth/browser/webauthn.ts`, `internal/desktopauth/browser/desktop-auth-browser.ts`, `internal/desktopauth/browser.js` (rebuilt), tests under `internal/desktopauth/`.
- Delete: `internal/desktopauth/browser/desktop.ts`, `notify.ts`, `desktop-contract.ts` if nothing live imports them after the change.

- [ ] **Step 1:** trace what the page does today when `globalThis.dillaDesktop` is absent (every browser, since Electron is gone): that path is the behaviour to keep, exactly. List every branch that runs only when the bridge exists.
- [ ] **Step 2:** remove those branches and the three modules; keep every user-visible string, every request, every error path of the bridge-absent path byte for byte in behaviour. If `desktop-contract.ts` carries a type or constant the live code needs, move just that into the file that uses it (and drop its import of `clients/desktop/design/tokens.ts`).
- [ ] **Step 3:** `npm run check:desktop-auth` after `node scripts/build-desktop-auth.mjs` (the byte check passes on the rebuilt file); `go test ./internal/desktopauth/...`; `grep -c dillaDesktop internal/desktopauth/browser.js` is 0. Report the size before and after.
- [ ] **Step 4:** the real flow, if a test drives it (search `internal/desktopauth` and `clients/desktop/dilla-desktop/tests` for a test that loads the page): run it. If none does, say so plainly: the page is then proven only by its Go tests and by reading, and the report lists the manual check for Jonas (sign in to the desktop app with a passkey and with password + TOTP).
- [ ] **Step 5:** commit.

### Task 4: The dead web shooter and CI's Chromium

Runs after Task 1 (both edit `scripts/check-ci-workflow.mjs`).

**Files:**
- Modify: `clients/desktop/parity/shoot.mjs` (keep only what `--check` needs, or move that check into an existing script and delete the file), `clients/desktop/dilla-desktop/examples/parity_world/main.rs:95-104`, `.github/workflows/desktop-gpui.yml:476-484`, `scripts/check-ci-workflow.mjs:546-551,1379-1386` (+ tests), `scripts/ci-local-plan.mjs:117-118`, `docs/dev/testing.md`.
- Delete: `clients/desktop/parity/references/linux/attachments/video-player/shot.mjs`, `docs/design/signal/parity/{shoot,judge,shoot.test}.mjs` and any other file that only the web shooter used.

- [ ] **Step 1:** prove the step is dead: no test launches a browser (`git grep -n "chromium\|playwright" -- clients .github scripts`), and find what `playwright install --with-deps chromium` installs on the runner that the Linux render and screenshot tests could depend on (fonts, `libnss`, `libgbm`…): compare with the job's own apt list (`scripts/desktop-gpui-linux-deps*`). If the render tests need a font or library that only arrives through `--with-deps`, add it to the job's own dependency list by name; the report lists them.
- [ ] **Step 2:** remove the step, its pin in the checker and its mirror in `ci-local-plan`; remove the shooter's dead code and `parity_world`'s dead assertion (if the whole example is unreachable, delete the example and its `Cargo.toml` entry).
- [ ] **Step 3:** `npm run check:ci`, `npm run test:ci-check`, `cargo build -p dilla-desktop --examples --locked` only if an example changed, `npm run check:docs`.
- [ ] **Step 4:** commit. The first CI run on the pull request is the proof for the render tests; the report says which job to watch.

### Task 5: Dependencies leave, documents say what is true

Runs last.

**Files:** `package.json`, `packages/protocol-vectors/package.json`, `package-lock.json`, `.github/dependabot.yml:78-80`, `scripts/gen-gpui-strings.mjs` (comments, and so the header of `clients/desktop/dilla-desktop/src/strings.rs`), `clients/desktop/strings/en.ts:1`, `.gitignore:25-26`, `CONTRIBUTING.md`, `docs/dev/testing.md`, `README.md` (the development section).

- [ ] **Step 1:** for each of `typescript` (and its `overrides` entry), `typescript-api`, `@types/node`, `vitest` (and `@vitest/mocker` in `overrides`), `playwright`: `git grep` shows no importer and no script or workflow invokes it. One that still has a user stays, and the report says who.
- [ ] **Step 2:** remove them, run `npm install` once, then `npm ci` in a scratch copy of the two `package.json` files and the lock to prove the lock is consistent. Record `package-lock.json` entries and `du -sh node_modules` before and after.
- [ ] **Step 3:** every npm script still works: `npm run check:ci`, `test:ci-check`, `check:docs`, `check:private-refs`, `check:desktop-auth`, `check:socket-routes`, `npm test -w @dilla/protocol-vectors`, `node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts`, `node scripts/gen-gpui-strings.mjs --check` (or its check form).
- [ ] **Step 4:** comments and documents: the strings are "the desktop app's strings", not the web client's; `CONTRIBUTING.md` and `docs/dev/testing.md` describe the JS that is left and why (scripts, the vector generator, the sign-in page's build). Regenerate `strings.rs` if its header changes and check nothing else in it moved.
- [ ] **Step 5:** commit.

### Task 6: The test host loses its parity-world code

Added 2026-12-25 after Task 4: with the web shooter and `parity_world` gone, the test host's parity routes and two host launchers have no caller (confirmed by Task 4's review: `task-4-review.md`, "Leftover").

**Files:**
- Delete: `cmd/dilla-testhost/parity_calls.go`, `parity_calls_test.go`, `parity_fixture.go`, `parity_fixture_test.go` (460 lines), and their wiring in `cmd/dilla-testhost/main.go` (the `/debug/parity/*` routes and whatever flags or fields exist only for them).
- Modify: `clients/desktop/dilla-client/src/testing/host.rs`: remove `start_host_with_sfu`, `start_bot_host_with_web` and the `Sfu::Parity` variant with the code only it reaches; fix the comment at `clients/desktop/dilla-desktop/tests/soundboard_e2e.rs:163` that names `start_host_with_sfu`.
- Keep: the `-web-root` flag and its test (`web_root_test.go`): the music and call test hosts use it. Keep everything named `parity_fixture` in the desktop crate's tests and the `dilla_parity` crate: those are the native golden screens, a different thing.

- [ ] **Step 1:** prove each item dead before deleting: `git grep -n` for every exported name, route path (`/debug/parity`), flag and environment variable the four Go files and the two Rust functions define, across `*.go`, `*.rs`, `*.mjs`, `*.sh`, workflows and docs (outside `docs/superpowers`, `docs/releases`). A name with a live caller stays, with its smallest dependency set, and the report says who calls it.
- [ ] **Step 2:** delete; then remove what the deletion orphans (helpers, imports, struct fields, flags, constants used only by the deleted code), one level at a time, until `go vet -tags dilla_testhost ./cmd/dilla-testhost/` and `golangci-lint` are clean with no unused warnings.
- [ ] **Step 3:** `go build -tags dilla_testhost ./cmd/dilla-testhost`, `go test -tags dilla_testhost ./cmd/dilla-testhost/ -count=1`, `gofmt -l`.
- [ ] **Step 4:** Rust: `cargo check -p dilla-client --features testing --all-targets --locked` and `cargo check -p dilla-desktop --all-targets --locked` (shared target, 2 jobs), clippy `-D warnings` on both with the features CI uses. No test may be deleted that tests anything other than the removed code.
- [ ] **Step 5:** documents that describe the test host's routes or launchers (`docs/dev/testing.md`, `clients/desktop/README.md`, `protocol/` if any names `/debug/parity`): say what is true now. `npm run check:docs`, `check:private-refs`, `check:ci`.
- [ ] **Step 6:** commit (Go and Rust separately).
