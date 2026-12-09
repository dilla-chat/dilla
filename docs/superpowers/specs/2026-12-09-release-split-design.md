# Separate server and desktop test and release flows (one repo)

## Context

Jonas: "we really need to separate and improve the release flows and repo for server and client". He has four problems: slow and noisy CI, confusing versions, fragile releases, and a repo that's too big.

He chose to keep one repo and rebuild the flows per product. Splitting was weighed and rejected. One shared wire version with no older-version support would turn every protocol change into a three-repo PR chain. Desktop tests also build the Go test host from the same commit, and a rename would break the GitHub Pages feed URLs.

What exists today:
- **CI:** `scripts/ci-areas.mjs` doesn't know `clients/desktop/**`. That unknown-path fallback turns every area on, so a desktop PR runs all of server CI. `desktop-gpui.yml` triggers on `internal/**`, `cmd/dillabot/**` and `go.mod`, so a server PR burns Mac and Windows runners.
- **Releases:**
  - `release.yml` starts `desktop-gpui-sign.yml` (`:280-290`) on every server tag.
  - One Pages site holds `releases/releases.json`, `beta/` and `gpui-alpha/`, and every deploy replaces the whole site.
  - The mixed feed is signed with the desktop key.
- **Notes:** desktop notes live inside server notes (`docs/deploy/releases/v0.1.0-gpui16.md`). The desktop GitHub notes are generated from git log.
- **Tags:** server tags are themed (`v0.1.0-gpui16`, 78 of them) and desktop tags are `desktop-gpui-v0.2.0-alpha.N`. The two are cut in pairs.
- **Old browser client:** it's deprecated, but it still lives in `packages/`, the "desktop" workflow (`desktop-ci.yml`, a required check) tests it, and the GPUI build and Go tests read its strings and tokens.

## Decisions

**Jonas decided, 2026-12-09:**
- **One repo**, with flows rebuilt per product.
- **Tags:** `server-vX.Y.Z` (semver; the first is `server-v0.2.0`) and `desktop-vX.Y.Z-alpha.N` (it continues the counter; the first is `desktop-v0.2.0-alpha.29`). Each release states the wire version it speaks.
- **A logical split only:** no folder moves. Product areas are defined in one map that CI, release tooling and docs all use.
- **Remove the old web client.**

**My calls, made as rulings:**
- **CI by product:**
  - A desktop PR runs no server jobs; a server PR runs no Mac or Windows jobs.
  - `core/`, `protocol/`, `Cargo.lock` and `rust-toolchain.toml` run both.
  - Server changes to wire-facing code run only the desktop Linux integration shard.
- **The release-tier test shard runs on every push to main,** so a tag never discovers a failure the way alpha.24 did.
- **Each product signs and publishes its own release.**
  - A server release never starts desktop workflows.
  - Pages deploys from a `gh-pages` branch, where each workflow commits only its own folder. A concurrency group `pages` serializes the commits.
  - Feed URLs stay byte-identical.

## Work: 2 PRs, built by SDD subagents with reviews

### PR A: CI split, and the old web client removed

1. **Product area map.**
   - Edit `scripts/ci-areas.mjs`: add `desktop` (`clients/desktop/**`), `shared` (`core/**`, `protocol/**`, `testkit/**`, `Cargo.*`, `rust-toolchain.toml`) and `server-contract` (wire-facing `internal/*` packages and `cmd/dilla-testhost/**`).
   - Unknown paths still fall back to everything, but no product path is unknown any more.
   - Update `ci-areas.test.mjs` with a case per area, plus "desktop-only PR → no Go jobs".
2. **`server.yml`.** Its jobs are gated on the server and shared areas. `server-ok` always reports and passes when skipped; that pattern already exists in the `changes` job.
3. **`desktop-gpui.yml`.**
   - **Triggers:** the path filter drops `internal/**`, `cmd/dillabot/**` and `go.mod`. A `server-contract` change runs only the Linux integration shard.
   - **Required check:** add a `desktop-gpui-ok` job; it replaces `desktop-ok`.
   - **Release-tier shard:** the `gpui-linux-x64-bot` shard with its non-ignored automation tests runs on pushes to main.
   - **Enforcement:** update `REQUIRED_JOBS` and `JOB_GATES` in `scripts/check-ci-workflow.mjs` and its tests.
4. **Remove the old web client.**
   - First move what the GPUI build reads (strings and design tokens) into `clients/desktop`.
   - Move what Go tests read (`packages/design-tokens`, `client-core/socket-routes.ts`) into Go `testdata/` or `protocol/`.
   - Then delete the web-client `packages/*`, the web, UI and e2e lanes, and `desktop-ci.yml`, and trim the root `package.json` to the scripts still used.
   - A sonnet explorer lists every consumer first, so nothing breaks unseen.
5. **Branch protection.** Required checks become `server-ok` and `desktop-gpui-ok`. That's a repo setting, so I'll ask Jonas to flip it, or do it with `gh api` if he approves.

### PR B: tags, versions, notes, and decoupled releases

1. **Server ships first.** These must accept both the old and new tag formats before any new desktop tag exists:
   - `internal/desktopdownload` (`download.go`, which checks `desktop-gpui-v` tags);
   - `internal/releasefeed` and `scripts/releases-feed.mjs`;
   - `deploy/install.sh` tag checks.
2. **Workflows.**
   - `release.yml` becomes `server-release.yml`, triggered by `server-v*`.
   - `desktop-gpui-release.yml` becomes `desktop-release.yml`, triggered by `desktop-v*`. Its gate refuses versions below 0.2.0, which covers the old Electron tags.
   - `desktop-gpui-sign.yml` becomes `desktop-sign.yml`.
   - Remove the server→desktop dispatch.
3. **Notes.**
   - `docs/releases/server/<version>.md` and `docs/releases/desktop/<version>.md` replace `docs/deploy/releases/` for new releases. Old files stay where they are.
   - Desktop GitHub notes are the curated file plus the generated change list.
   - `check:release-notes` covers both folders and requires a "Wire: N" line that matches `WireVersion` (`internal/auth/session.go:1009`) and `core/dilla-core/src/lib.rs:36`.
4. **Pages.**
   - Switch Pages to a `gh-pages` branch seeded with the current site, byte for byte.
   - Each release job commits its own folder under the `pages` concurrency group.
   - `releases.json` is rebuilt and signed by `scripts/releases-feed.mjs` from whichever product's release runs. The key stays the same, and dillad's pinned key doesn't change.
   - `curl` checks confirm these are unchanged: `gpui-alpha/desktop-gpui-alpha.json`, `beta/desktop-beta.json`, `releases/releases.json`.
5. **Docs.**
   - New root `RELEASING.md`, with one section each for server and desktop, which absorbs `clients/desktop/RELEASING.md`.
   - Update the CI section of `CONTRIBUTING.md`, the release-notes and channel sections of `docs/deploy/README.md`, and `docs/dev/testing.md`. Update the README "what works" section.
6. **Bridge releases, under the old tag formats** (Jonas, 2026-12-09):
   - **Why:** installed apps hardcode `desktop-gpui-v` in `updater/feed.rs:34` and `updater/mod.rs:59`, and old dillads fail the whole feed on an unknown tag (`releasefeed/feed.go:62`).
   - **Server bridge** `v0.1.0-gpui17` accepts `v`, `server-v`, `desktop-gpui-v` and `desktop-v` tags everywhere:
     - `release.yml`, `deploy/install*.sh` (`v[0-9]*`);
     - `releasefeed`, which now skips an unknown tag instead of failing;
     - `desktopdownload` `TagPrefix`;
     - `release_posts.go:155,249` (`"v"+version`);
     - `desktop-gpui-gate.mjs:42`, `releases-feed.mjs:73`, `previousServerRelease` (`^v\d`).
   - **Desktop bridge** `desktop-gpui-v0.2.0-alpha.28` reads a new feed URL, whose signed entries carry the exact `tag` the download URL is built from. The old `gpui-alpha/desktop-gpui-alpha.json` is frozen pointing at alpha.28, so every older install updates to the bridge first.
   - Then the Homelab session upgrades CT 144 to gpui17.
7. **First new tags:** `server-v0.2.0`, and then `desktop-v0.2.0-alpha.29`.
8. **Rulesets** (Jonas approved me doing this with `gh api`; report before and after):
   - With PR A: the `main` required checks become `server-ok` + `desktop-gpui-ok`.
   - With PR B: the release-tag rule adds `server-v*`.

## Risks to check during build

- **Required checks:** branch protection still names `desktop-ok`, so PR A must land with the setting flipped in the same window, or merges block.
- **Tag-format parsers:** `install.sh`, the releases-feed parser and the download page may parse the tag format. Server compatibility ships before any new tag.
- **Pages switch:** going from artifact deploy to branch deploy must keep the whole site, including the frozen `beta/`.
- **Re-run tool:** `ci-rerun-starved.yml` watches workflow names, so update it when they're renamed.

## Verification

- **Unit tests:** `node --test scripts/*.test.mjs`, `npm run check:ci`, and the full `ci:local` suite before each push.
- **PR A on GitHub:**
  - A desktop-only test PR shows no Go jobs and `server-ok` passing as skipped.
  - A server-only PR shows no Mac or Windows jobs.
  - A `core/` change runs both.
- **PR B:**
  - A `workflow_dispatch` dry run of each release workflow on a throwaway prerelease tag, deleted afterwards.
  - A `curl` diff of the three feed URLs before and after the Pages switch.
- **After the releases:**
  - CT 144's doctor is clean, and its releases channel shows `server-v0.2.0`.
  - alpha.27 updates to alpha.28 through the updater.
  - `/download/<platform>` redirects to the alpha.28 assets.

## Before this starts

PR #248 (the Windows terminal fix) shipped as alpha.27 under the old flow on 2026-12-09. alpha.26 was never published, because the new Windows runner image had no `unzip`. So the bridge is alpha.28, and the first new desktop tag is alpha.29.
