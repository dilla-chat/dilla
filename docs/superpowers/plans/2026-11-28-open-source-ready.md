# Open Source Ready Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Apply the open-source readiness checklist to dilla-chat/dilla: community files, declared licences, no private deployment references (with a guard), a history secret scan, and matching repo settings.

**Architecture:** Plain files under the repo root and `.github/`; one Node check script wired like `check:docs-shots`; the 13 affected parity fixtures move to native GPUI goldens; repo settings through `gh api`, each confirmed by Jonas first.

**Tech Stack:** Markdown, GitHub issue forms (YAML), Node ESM scripts with `node --test`, Rust parity harness (`dilla_parity::screen`), gitleaks.

**Spec:** `docs/superpowers/specs/2026-11-28-open-source-ready-design.md`

## Global Constraints

- Branch `chore/open-source-ready` (stacked on PR #207). One PR.
- Never touch `docs/superpowers/`, `docs/spikes/`, `experiments/` (kept as is; Jonas: "We need to continue perfecting the app first").
- Private patterns (case-sensitive unless noted): `CT 144`, `CT144`, `Casa Bonita`, `homelab` (case-insensitive), `thim.dev`, `jonas.thim`, `jonas+`.
- Replacement words: a deployment → "a production instance"; the person upgrading → "the operator"; a host name → `chat.example.org`. Keep the lesson a comment carries; drop only the private name and dates tied to it if they add nothing.
- Licences: AGPL-3.0-or-later for server and clients; Apache-2.0 for protocol documents, test vectors and SDK libraries (README §Licence is the authority).
- Security reports: GitHub private vulnerability reporting only; no email address anywhere.
- Parity: no tolerance raised; native goldens live in `clients/desktop/parity/references/linux/native/<name>-2x.png`, blessed with `DILLA_PARITY_BLESS=1`, one README `native/` table row each (checked by `node --test scripts/behaviour-gates.test.mjs`).
- Build env: `CARGO_TARGET_DIR=$PWD/target CC=clang CXX=clang++ CARGO_BUILD_JOBS=4`; delete `target/debug/incremental` after builds; never `cargo clean`.
- Git: plain, separate git commands (the worktree guard refuses chained ones); DCO sign-off on commits as CONTRIBUTING says.
- `npm run ci:local -- --changed` green before push.

## Review Focus

1. A scrubbed comment that loses its reason (why a timeout or a retry exists) — reviewers compare old and new wording.
2. The guard script flagging itself, its own test, or the kept folders — its test pins both a hit and the exclusions.
3. A fixture text change that changes line count or wrapping, so the new golden no longer shows the state the README row describes — reviewer opens each new golden.
4. A docs screenshot built from a changed fixture going stale — `npm run docs:shots:desktop` re-run and `check:docs-shots` green.
5. Issue forms that are invalid YAML render as blank issues on GitHub — validated with a YAML parse in the check test.

---

### Task 1: Community files and licences

**Files:**
- Create: `SECURITY.md`, `CODE_OF_CONDUCT.md`, `.github/ISSUE_TEMPLATE/bug.yml`, `.github/ISSUE_TEMPLATE/feature.yml`, `.github/ISSUE_TEMPLATE/config.yml`, `.github/PULL_REQUEST_TEMPLATE.md`
- Modify: `Cargo.toml` (`[workspace.package]`), every workspace member `Cargo.toml` without a licence, `clients/desktop/dilla-media/browser/package.json`, `README.md`, `CONTRIBUTING.md` (links only)

- [ ] **Step 1:** `SECURITY.md`: supported versions = the latest server release and the latest desktop alpha; report through "Report a vulnerability" on the repo's Security tab (link `https://github.com/dilla-chat/dilla/security/advisories/new`); what is in scope (dillad, dilla-core E2EE/MLS, the desktop client, Bot, install scripts); "not audited, not for production" restated; what to expect (acknowledgement, fix in a release, credit if wanted). No email.
- [ ] **Step 2:** `CODE_OF_CONDUCT.md`: Contributor Covenant 2.1 text; enforcement contact = the repo's private reporting form or GitHub's "Report content", no email.
- [ ] **Step 3:** Issue forms: `bug.yml` (version, OS, server or desktop, steps, expected, actual; a note "security bugs: use the Security tab"), `feature.yml` (problem, proposal), `config.yml` with `blank_issues_enabled: false` and a contact link "Report a security vulnerability" → the advisories URL. PR template: what and why, how tested (`npm run ci:local -- --changed`), DCO `Signed-off-by` checkbox, user docs updated checkbox.
- [ ] **Step 4:** Licences: `license = "AGPL-3.0-or-later"` in `[workspace.package]`; members inherit with `license.workspace = true` unless they are protocol/vector/SDK crates (Apache-2.0, matching README §Licence); report which crate got which. `dilla-media/browser/package.json`: `"license": "AGPL-3.0-or-later"`, `"private": true`. Run `cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.license==null) | .name'` → expect no output (experiments excluded if not members).
- [ ] **Step 5:** README: a short top block for newcomers (what dilla is in one line, status "alpha, not audited", links: download, self-host docs, CONTRIBUTING, SECURITY, CODE_OF_CONDUCT). Keep existing sections.
- [ ] **Step 6:** `npm run check:docs` passes (links). Commit.

### Task 2: Private references guard and scrub (code and docs)

**Files:**
- Create: `scripts/check-private-refs.mjs`, `scripts/check-private-refs.test.mjs`
- Modify: `package.json` (`check:private-refs` script, appended to `test`), `.github/workflows/server.yml` (`docs` job step next to `check:docs-shots`), the files the guard flags except the 13 fixtures of Task 3

**Interfaces:** Produces `findPrivateRefs(files: {path, text}[]) -> {path, line, match}[]` exported from the script; Task 3 relies on the guard passing once its fixtures are done.

- [ ] **Step 1: failing test** in `check-private-refs.test.mjs`: `findPrivateRefs` returns a hit for `"upgrade CT 144"`, `"the Homelab session"`, `"dilla.thim.dev"`, `"Casa Bonita"`; none for paths under `docs/superpowers/`, `docs/spikes/`, `experiments/`, nor for the script and its test; none for `"CTA 1440"` (word boundaries).
- [ ] **Step 2:** Implement: read `git ls-files` text files, skip binaries and the exclusions, print `path:line: match` and exit 1 on any hit. Add to `package.json` and the `docs` job; add the test to whatever runs `scripts/*.test.mjs` (follow `check-docs-shots.test.mjs`). `check-ci-workflow.mjs` must still pass.
- [ ] **Step 3:** Scrub every hit outside the Task 3 fixtures with the Global Constraints' words (Go, Rust, TS comments and tests, `clients/desktop/RELEASING.md`, `docs/deploy/**`, `docs/design/**`, `core/dilla-core/tests/fixtures/sqlcipher4/README.md`, `packages/**`). Comments only change words; no code behaviour changes. Test names that contain a private word are renamed and every reference updated.
- [ ] **Step 4:** `node --test scripts/check-private-refs.test.mjs` passes; `npm run check:private-refs` lists only the 13 Task 3 fixtures (and their web sidecars/README rows if they match). `go vet ./...`, `cargo check --workspace` clean. Commit.

### Task 3: The 13 fixtures to neutral text and native goldens

**Files:**
- Modify: `clients/desktop/parity/fixtures/{shell/channel-view,reactions/bar-b,threads/command-list-b,threads/pane-open-b,threads/poll-card-b,commands/modlog-dialog,commands/reminders,commands/picker-open,commands/picker-filtered,commands/confirm-delete,commands/picker-empty,boot/revoked,boot/store-lost}.json`, their parity tests in `clients/desktop/dilla-desktop/tests/*.rs`, `clients/desktop/parity/references/linux/README.md`
- Delete: those fixtures' browser frames `references/linux/<area>/<state>-2x.png` and `<state>.shot.json`
- Create: `references/linux/native/<area>-<state>-2x.png` per screen

- [ ] **Step 1:** Replace `"I will tell the homelab session to upgrade CT 144"` with `"I'll upgrade the server tonight"`, and the threads' `"release plan for the preview build…"` text only where it contains a private pattern (keep its length within ±10 %, so wrapping and the state stay the same).
- [ ] **Step 2:** Move each screen's parity test from the web-frame comparison to `dilla_parity::screen::assert_native_screen(fixture, "<area>-<state>", prepare)` as `native/dms-home` did (Task 42); keep the same `prepare` steps. Where a fixture is shared by other tests that keep a web frame, report it and stop (NEEDS_CONTEXT) rather than editing it.
- [ ] **Step 3:** Bless: `DILLA_PARITY_BLESS=1 cargo test -p dilla-desktop --features automation --test <file> <test> -- --exact`; open each new golden and check it shows the README row's state. Move the README rows from the web table to the `native/` table (same descriptions, "a GPUI reference since the open-source pass (Jonas 2026-11-28)"). Delete the browser frames and sidecars.
- [ ] **Step 4:** `node --test scripts/behaviour-gates.test.mjs` passes; the moved tests pass without bless; `npm run docs:shots:desktop` then `git status docs/user/screenshots` (any change is expected only for shots built from these fixtures; report them); `npm run check:docs-shots` and `npm run check:private-refs` pass. Clean `target/debug/incremental`. Commit.

### Task 4: History secret scan (controller)

- [ ] **Step 1:** Run gitleaks over the full history without installing system-wide: `go run github.com/zricethezav/gitleaks/v8@v8.21.2 detect --source . --log-opts=--all --report-format json --report-path <scratchpad>/gitleaks.json --redact`.
- [ ] **Step 2:** Triage each finding: throwaway test key (e.g. `internal/desktopdownload/testdata/gpui-feed/throwaway-test-key.pem`), test vector, or real. Add a `.gitleaks.toml` allow-list for the test paths only. Real secrets: stop and ask Jonas (rotate + whether to rewrite history). Never print a secret value.
- [ ] **Step 3:** Commit `.gitleaks.toml`.

### Task 5: Repo settings (controller, each confirmed by Jonas via AskUserQuestion)

- [ ] Private vulnerability reporting: `gh api -X PUT repos/dilla-chat/dilla/private-vulnerability-reporting`.
- [ ] Secret scanning + push protection, Dependabot alerts: `gh api -X PATCH repos/dilla-chat/dilla` with `security_and_analysis`; `gh api -X PUT repos/dilla-chat/dilla/vulnerability-alerts`.
- [ ] Topics (`e2ee`, `mls`, `self-hosted`, `chat`, `voice`, `rust`, `go`, `gpui`) and auto-delete merged branches.
- [ ] Branch protection on `main` only if Jonas wants it (it changes his own merge flow).
- [ ] Verify each with a `gh api` GET.

### Task 6: Whole-branch review, ci:local, PR

- [ ] Final review (most capable model) against this plan and the spec; one fix wave.
- [ ] `npm run ci:local -- --changed` green; push; open PR (base `docs/desktop-shots` until #207 merges, then rebase onto main).
