# Release split + web-client removal recon (worktree signal-design, read-only)
Paths relative to /home/thim/Repositories/dilla/.claude/worktrees/signal-design. Earlier recon of the same removal: docs/superpowers/specs/2026-11-26-drop-browser-client-recon.md (its premise "TS packages stay" is now reversed).
(<GH> below = the dot-g-i-t-h-u-b workflow directory.)

## A. packages/*
### A1. Packages
- client-core (@dilla/client-core): web client TS core (gateway, http routes, state, voice); harness build (packages/client-core/package.json)
- core-wasm (@dilla/core-wasm): typings for the wasm core
- design-tokens: tokens.ts, css.ts, committed dist/tokens.css
- media (@dilla/media): LiveKit/E2EE web media stack + harness page; wasm out-dir packages/media/wasm
- protocol-vectors: TS generator of protocol/vectors/*.json (src/generate.ts:11)
- ui (@dilla/ui): React components + storybook; Icon/icons.ts
- web (@dilla/web): the SPA, strings/, desktop-auth-browser.ts, dist + dist-desktop-strings
Root workspaces: package.json:10-14 = packages/*, core/dilla-core-wasm/spike, e2e.

### A2/A3. Consumers outside packages/ (class a/b/c/d)
(a) GPUI app needs the data
- scripts/gen-gpui-strings.mjs:34,36,40,185,186 imports packages/web/src/strings/en.ts (+ the ~50 files it imports), settingsEditing.ts, desktopOverrides.ts -> clients/desktop/dilla-desktop/src/strings.rs (generated; header strings.rs:1). Freshness test: desktop-gpui.yml:228 (scripts/gen-gpui-strings.test.mjs).
- scripts/gen-gpui-tokens.mjs:61-62 imports packages/design-tokens/src/tokens.ts and packages/ui/src/Icon/icons.ts -> dilla-desktop-ui/src/tokens.rs + assets/icons/*.svg. Test run desktop-gpui.yml:226.
- Rust include_str! (test modules): clients/desktop/dilla-desktop-ui/src/tokens.rs:457 (design-tokens/dist/tokens.css); metrics.rs:285 (design-tokens/src/tokens.ts); metrics.rs:328 (packages/ui/src/Button/Button.css, asserts "opacity: 0.4").
- Rust fs reads: dilla-desktop/src/router.rs:562 (packages/web/src/settings/registry.ts, test sections_match_the_web_registry); dilla-client/tests/gateway.rs:146 (packages/client-core/src/gateway/gateway.ts); dilla-client/tests/support/dump-routes.mjs:2,30,33 + tests/http.rs:76 (route_table_matches_ts reads client-core http/routes.ts + negotiate-session.ts with the `typescript` pkg via createRequire(root/package.json)); dilla-client/tests/support/dump-ops.mjs:13 + src/sync/route.rs:95 (route_table_covers_ts_ops reads packages/client-core/src); dilla-desktop/examples/parity_world/main.rs:97 (packages/web/dist-desktop-strings; parity references, local only); clients/desktop/parity/shoot.mjs:34 (web/src/strings/desktopOverrides.ts) + parity/tests/screen.rs:863 (shooters_agree_on_fixture runs node shoot.mjs).
- Desktop media tests use the web media stack + e2e/media: clients/desktop/dilla-media/browser/playwright.config.ts:11 and desktop-web-call.spec.ts:15-16 import e2e/media/support/{fixtures,lk}.ts and packages/media/src/protocol; dilla-media/tests/call.rs:370-382 (#[ignore], npx playwright). desktop-gpui.yml:439-449 builds packages/media/wasm, :471 installs Playwright chromium. => packages/media and e2e/media ARE USED BY DESKTOP CI.
- desktop-gpui.yml path filters (lines 17-20, 43-46): packages/design-tokens/src/tokens.ts, packages/ui/src/Icon/icons.ts, packages/web/src/strings/**, packages/media/**. `npm ci` at :173 and :365 (comment :172: route-table test runs scripts that import the typescript package).
- scripts/behaviour-gates.mjs:18 E2E_DIRS=['e2e/media'] read live; clients/desktop/BEHAVIOUR-GATES.md + behaviour-gates-titles.tsv (frozen titles of retired suites); test run desktop-gpui.yml:230.
(b) Go test fixtures/readers
- internal/api/invites_test.go:893 and internal/desktopauth/style_test.go:45 read packages/design-tokens/dist/tokens.css (style_test skips if absent; invites test does not).
- internal/dillad/socket_routes_manifest_test.go:18 reads packages/client-core/src/http/socket-routes.ts.
- cmd/dillabot/testdata/control_latency_client.ts:1-2 imports packages/client-core (orphan: nothing references it; stale comment server.yml:342 "TestClientMusicControlsEndToEnd bundles the real web client with esbuild" -> go-native `npm ci` at server.yml:349 is probably dead).
- Comment-only mentions (no action): cmd/dillabot/webhook_post.go:117, internal/api/{send_retry_socket_test.go:18,perm_vectors_test.go:15,invites.go:37}, internal/auth/profile_text.go:50, internal/cborx/encode.go:8, internal/sfu/rtcjoin.go:29,35, internal/bot/service/interaction_dispatch.go:359, core/dilla-core/src/** comments.
- internal/web has NO embed of packages (only downloads/); web.go is a test-only -web-root seam still used by cmd/dilla-testhost (desktop parity/music hosts). internal/dillad/dilladtest/web_test.go builds a tmp tree (comment only).
- Go embed of generated JS: scripts/build-desktop-auth.mjs:3-7 bundles packages/web/src/desktop-auth-browser.ts (imports ./webauthn.ts) with esbuild into internal/desktopauth/browser.js (go:embed in internal/desktopauth/http.go:11). `npm run check:desktop-auth` runs in desktop-ci.yml:78, pinned by check-ci-workflow.mjs:252. Those two TS files must move (esbuild is a hoisted transitive of vite).
- Protocol vectors: server.yml `vectors` job (191-224) runs `npm run vectors` (root package.json "vectors" -> packages/protocol-vectors generate.ts) then diff --exit-code protocol/vectors; Go+Rust tests read protocol/vectors/*.json. Needs protocol-vectors or a replacement.
(c) web-client-only CI that can go
- desktop-ci.yml (workflow `desktop`, aggregate `desktop-ok`): ui (:104 storybook/axe/screenshots of packages/ui), rust-wasm-node (:185), browser-spike (:339), core-harness (:528), core-integration (:594), node (:63, mostly web: npm test, check:css, check:desktop-auth, test:ci-check...). browser-media (:418, e2e/media+packages/media) is web-media but desktop-gpui reuses the same assets.
- e2e web parts (A4), eslint.config.js (scope client-core+web), .gitleaks.toml:18, .gitignore:10,32,33,37-39, CONTRIBUTING.md:58,94,96.
- scripts: check-css-vars.mjs:12-13, check-ui-copy.mjs:15,19, noise-build.mjs/noise-identity.mjs (experiments/noise), write-manifest.mjs, gen-profile-text-tables.mjs:3,213 (writes packages/client-core/src/profile-tables.ts AND Go internal/auth/profile_tables.go; `text` area ci-areas.mjs:47-50; node job step desktop-ci.yml:102), check-wasm-size.mjs, e2e-test-tools.mjs.
(d) check/lint scripts needing edits
- scripts/ci-areas.mjs:40-59 PATH_RULES (web: packages/**; design-tokens->go :54; socket-routes.ts->go :56; text :47-50; internal/sfu/testdata->web :59), DOC_RULES :33, WORKFLOWS :83, JOB_GATES :96 (ui, rust-wasm-node, browser-*, core-*).
- scripts/check-ci-workflow.mjs: REQUIRED_JOBS :16 (desktop list :56-70), BROWSER_WEB_JOBS :114, node steps :252, ui/shoot-stories :170-178,256, wasm builds :225-232,287,302-309, e2e :272,292. Plus check-ci-workflow.test.mjs, ci-areas.test.mjs, ci-local*.test.mjs.
- scripts/check-bot-operations.mjs:19 (reads packages/client-core/src/bot/utilities.ts KNOWN_OPERATIONS; drop client half); check-socket-routes.mjs:21 (manifest socket-routes.ts vs Go routes; also the Go test above); check-protocol-docs.mjs (reads testkit/src/ds/state.rs + protocol docs; no packages); check-design-brief.mjs (docs/design/brief.md headings only; brief.md:53,265 mention packages/design-tokens but are not checked).
- scripts/ci-local-plan.mjs:37-80 job table (web jobs), :133-134 media wasm prereq (gpui), ci-local.mjs; docs/dev/ci-local.md.
- No Makefile/justfile at repo root.

### A4. e2e/ and testkit/
- e2e/ is NOT web-only: e2e/media/** (+support) is used by desktop (dilla-media/browser, behaviour-gates, call.rs) and desktop-ci browser-media; it imports only packages/media. Web-only: e2e/web/**, e2e/tests/**, e2e/spikes/**, e2e/probe/**, e2e/voice/support (referenced from scripts/e2e-test-tools.test.mjs and comments in dilla-client/src/testing/host/{music,bot}.rs, dilla-media/src/room.rs), playwright.config.ts/.core/.probe, e2e/unit/* (axe-contrast, conversation-layout import packages/web). e2e/package.json is a workspace (@playwright/test 1.63.0, axe-core); desktop CI's `npx playwright install` relies on it.
- testkit/ (crate dilla-testkit, workspace member): used by desktop (clients/desktop/dilla-client/Cargo.toml:19,62,87; dilla-media/Cargo.toml:65; dilla-desktop/Cargo.toml:142) AND Go (fixtures internal/api/groups_test.go:607, registration_test.go:28, internal/ds/{keypackage_set,register_leaf,harness}_test.go, internal/mlswasi/fixture_test.go:18; scenarios internal/testkit/*_test.go; server.yml go-harness binary; server.yml vectors job `cargo run -p dilla-testkit -- vectors`; check-protocol-docs.mjs:69). KEEP.

### A5. Root package.json that must survive
- server.yml docs job (65-84): test:docs-check, test:brief-check, test:copy-check, check:docs, check:brief, check:copy (WEB-scoped ROOTS: packages/ui, web, client-core: retarget or drop), check:docs-shots, check:private-refs, check:release-notes, check:ci. server-scripts (95-102): test:bot-ops-check, check:bot-ops, test:install. vectors (206-207): `npm run vectors`. go-native :349 npm ci (likely dead).
- desktop-gpui.yml: `npm ci` (:173,:365) for `typescript` (dump-routes) and playwright (parity shoot.mjs:307 import('playwright'); media tests `npx playwright`); node --test gen-gpui-tokens/strings/behaviour-gates.
- Release/ci scripts: js-yaml (check-ci-workflow, ci-local); releases-feed/desktop-gpui-*.mjs have no npm deps. `test:ci-check` (package.json) lists ~28 test files and runs only in desktop-ci `node` job (:79): must move when desktop-ci goes.
- Web-only: lint script + devDeps eslint, eslint-plugin-jsx-a11y, eslint-plugin-react-hooks, typescript-eslint; overrides block; scripts noise:*, typecheck, typecheck:e2e, check:desktop-auth (needs esbuild), test:wasm-size-check, test:manifest-writer; `npm test` chain (check:* + test-workspaces + lint). docs:shots:desktop is desktop (scripts/docs-shots-desktop.mjs).
- HAZARD: `typescript`, `esbuild`, `playwright` are only present as hoisted deps of packages/* and e2e workspaces. If workspaces go, make them explicit root devDependencies.

## B. Tag parsers (new: server-v0.2.0, desktop-v0.2.0-alpha.27; old v0.1.0-*, desktop-gpui-v0.2.0-alpha.N, desktop-v0.1.0-beta.5 keep working)
Workflows
- release.yml:31 `tags: ['v*']` (server-v* not matched). :66-69 `case v[0-9]*` rejects server-v0.2.0. :76 `*-*` => prerelease: server-v0.2.0 has a hyphen => WRONGLY prerelease. :81 `version=${tag#v}` yields "server-v0.2.0"; goes to -X main.Version (:136,172,176), version checks :140,193,194. :229-232 stamps tag into install.sh/install-bot.sh. :253 previous-release lookup, :259,275 docs/deploy/releases/$TAG.md. :35 dispatch description. Pinned by check-ci-workflow.mjs:1096-1105.
- desktop-gpui-release.yml:31 `tags: ['desktop-gpui-v*']` (desktop-v* not matched). :70 `^desktop-gpui-v([0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+)$` rejects desktop-v0.2.0-alpha.27. :35 description. :235 downloads desktop-v0.1.0-beta.5 (old tag, fine). Pinned by check-ci-workflow.mjs:1896,1957.
- desktop-gpui.yml:748 fetches desktop-v0.1.0-beta.5 win exe (fixed old tag).
- Ruleset "release tags" protects refs/tags/v* and refs/tags/desktop-v* (not server-v*, not desktop-gpui-v*).
Go
- internal/releasefeed/feed.go:62-65 tagPatterns server `^v<ver>$`, desktop `^desktop-gpui-v<ver>$`; :158-166 one entry whose tag mismatches its kind fails Verify for the WHOLE feed. Un-upgraded dillad servers will reject the signed releases feed once it lists new-format tags (releases channel/Bot posts stop for them). Feed-side compat needed (keep new tags out of what old verifiers see, or bump channel/format).
- internal/desktopdownload/download.go:66 Beta TagPrefix "desktop-v" (Version regex -beta.N); :83 GPUIAlpha TagPrefix "desktop-gpui-v" (-alpha.N); URL built :224 `downloadBase + ch.TagPrefix + f.Version`. Feed version 0.2.0-alpha.27 under the old prefix 404s; flipping the prefix breaks old versions still in the feed. Needs per-version or try-both. Beta/alpha prefix overlap is safe only because the Version regexes differ.
- internal/api/release_posts.go:155,249 running-post tag = "v"+version. Feed entry tag server-v0.2.0 != v0.2.0 => breaks P20 dedupe (:48-52) and the "running waits for published row of same tag" rule (:282-308); double announcement. isReleaseVersion :92-94 needs bare X.Y.Z, so Version must stay stripped. maxReleaseTag 64 (:90; cmd/dillabot/feed.go:321).
- cmd/dillad/main.go:17-21 Version doc: tag without leading v. cmd/dillabot/feed.go: tag opaque. internal/web/downloads*: no tag logic.
- Tests with old literals: internal/releasefeed/{feed_test.go,poll_test.go,testdata/gen.mjs:25-49,testdata/releases.json}, internal/desktopdownload/{channel_test.go,gpui_feed_verify_test.go}, internal/api/release_posts_test.go, cmd/dilla-testhost/releases_feed_test.go, clients/desktop/dilla-client/tests/releases.rs:98,103,282, clients/desktop/parity/fixtures/messages/release-post.json.
Rust
- clients/desktop/dilla-desktop/src/updater/feed.rs:34-35 DOWNLOAD_BASE ".../releases/download/desktop-gpui-v", :224-225 url = base+version+"/"+asset; updater/mod.rs:59 RELEASE_PAGE ".../releases/tag/desktop-gpui-v" (used :436). Installed apps <= alpha.26 will fetch desktop-gpui-v0.2.0-alpha.27/... = 404 if the release exists only under desktop-v0.2.0-alpha.27: IN-FIELD UPDATES BREAK. Mitigate by also publishing under a desktop-gpui-v tag (not ruleset-protected) for a transition, or keep old tags for the updater lane. feed.rs:568 test uses old URL.
Scripts
- scripts/desktop-gpui-gate.mjs:39-42 workflow paths, RELEASE_WORKFLOW_NAME 'desktop gpui release', TAG `^desktop-gpui-v(..-alpha.N)$`; :142 hint=workflow_run.head_branch; :145 commits/refs/tags; :215 attestation --signer-workflow RELEASE_WORKFLOW --source-ref refs/tags/${tag}; :131 lists desktop-gpui-sign.yml runs. Rejects the new desktop tag.
- scripts/releases-feed.mjs:73 KINDS (server ^v, desktop ^desktop-gpui-v); comment :9-11 "beta.5's desktop-v* skipped" (new desktop-v pattern must not match desktop-v0.1.0-beta.5); :152-153 PROVENANCE release.yml job `release` / desktop-gpui-release.yml; :165 commits/refs/tags; :178 run lookup by file path + head_branch===tag; :216 message. New tags are silently skipped today (kindOf null).
- scripts/desktop-gpui-release-notes.mjs:12 TAG_PREFIX, :70 previous-tag lookup via `tag --list desktop-gpui-v*` (first new-prefix release finds none; v:refname sort across prefixes), :85. scripts/desktop-gpui-aur.mjs:24,53 TAG_PREFIX builds the AUR source URL (wrong for desktop-v).
- scripts/server-release-notes.mjs:73 previousServerRelease filters `/^v\d/` (server-v* never found as previous: byte-identity compares vs the last old v* forever); :82-129 frozen legacy notes allowlist; RELEASES=docs/deploy/releases (<tag>.md).
- scripts/server-release-gate.mjs:34 TAG_NAME `^[\w][\w.+-]*$` accepts new tags; dispatch uses ref=tag.
Installers
- deploy/install.sh:370-378 `v[0-9]*)` + charset check dies "must be a release tag such as v0.1.0" on server-v0.2.0, including the stamped DILLA_RELEASE_TAG default (:32,:370); RELEASE_URL :382. deploy/install-bot.sh:100 same (stamp :20,:55; URL :108). deploy/proxmox-lxc.sh:197; tests: deploy/proxmox_test.go:58, deploy/install_test.sh:1074,1092,1099.
Docs naming formats: README.md:62-64,157; CONTRIBUTING.md:127-132; docs/deploy/README.md:386-394,425,433,503,617; docs/user/desktop.md:4,9,124,453; docs/dev/testing.md:70,96,108-112; clients/desktop/README.md:11; clients/desktop/RELEASING.md.

## D. Branch protection
- Classic protection API (branches/main/protection) => 404 "Branch not protected" (not a permission error). Rulesets are used instead and are readable:
  * id 25709839 "main" (branch, default branch, active, no bypass): deletion, non_fast_forward, pull_request (0 approvals), required_status_checks `server-ok` and `desktop-ok` (integration_id 15368 = Actions app; strict=false). Deleting desktop-ci.yml without editing this ruleset leaves `desktop-ok` never reporting and blocks every PR: keep a `desktop-ok` job or drop the context first.
  * id 26690617 "release tags" (tag, active, no bypass): include refs/tags/v* and refs/tags/desktop-v*; rules deletion, non_fast_forward, update. Add refs/tags/server-v*; desktop-gpui-v* never covered.

## C. Workflow-name / file-name couplings
- ci-rerun-starved.yml:8 `workflow_run: workflows: [server, desktop, desktop-gpui]` (display names); pinned by check-ci-workflow.mjs:2341-2344; scripts/ci-rerun-starved.mjs:19 AGGREGATE_JOBS ['server-ok','desktop-ok','ci-watchdog'].
- desktop-gpui-sign.yml:53 `workflows: ['desktop gpui release']` (= name of desktop-gpui-release.yml:1); check-ci-workflow.mjs:2209-2211 compares to the release yml `name:`; desktop-gpui-gate.mjs:40-42,131 paths+name; sign.yml:100 head_branch hint; :462 the WORKFLOW_REF env must equal .../desktop-gpui-sign.yml@refs/heads/main.
- scripts/check-ci-workflow.mjs: REQUIRED_JOBS :16, JOB_GATES (from ci-areas.mjs:96), WORKFLOWS (ci-areas.mjs:83: server.yml/'server'/server-ok, desktop-ci.yml/'desktop'/desktop-ok), :837 "must be named ... (release gates and ci-rerun-starved.yml read it)", :1814 loop ['desktop-gpui-release.yml','gpui-proofs.yml'], :1938,:2191 file names, :2023, :2397 SCCACHE_CLEAN_FILES. Mirrors: check-ci-workflow.test.mjs, ci-local.test.mjs, ci-local-plan.mjs (reads both workflows via WORKFLOWS; :498 merge check).
- testkit/tests/release_features.rs:128-129 lists "desktop-gpui-release.yml", "desktop-gpui-sign.yml" (a Rust test names workflow files). gpui-proofs.yml is dispatch-only (check-ci-workflow.mjs:1814).
- Comments/messages: scripts/install-ci-tool.sh:56, desktop-gpui-smoke-linux.sh:3, desktop-gpui-pages.mjs:8,295.
- Docs: CONTRIBUTING.md:72-76,113,119,123,127-132; docs/dev/testing.md:9,29,70-112; docs/dev/ci-local.md:3-4,42; clients/desktop/RELEASING.md; clients/desktop/OWNERSHIP.md:103.
- Required checks name JOBS (server-ok, desktop-ok), not workflows. desktop-gpui.yml has no aggregate job (path-filtered; last job nightly-report :858).
- scripts/ci-same-tree.mjs:20,38 takes WORKFLOW_FILE=desktop-gpui.yml and looks it up in GATED_WORKFLOWS (desktop-gpui.yml:110; SAME_TREE_ROOTS check-ci-workflow.mjs:1683).
- scripts/releases-feed.mjs:152-153 PROVENANCE files release.yml (job `release`) and desktop-gpui-release.yml: renaming the workflow files breaks vetting of OLD releases unless both old and new file are accepted.
- (C cont.) release.yml:290 starts desktop-gpui-sign.yml on main with releases_only=true (pinned check-ci-workflow.mjs:1087-1092; sign.yml dispatch input releases_only :55-60).
- scripts/server-release-gate.mjs:41-43 GATED_WORKFLOWS maps server to file server.yml (name 'server') and desktop-gpui to desktop-gpui.yml; :45-46 ACCEPTED_TITLES 'desktop-gpui [nightly]' and 'desktop-gpui [release]' (= run-name at desktop-gpui.yml:2, pinned check-ci-workflow.mjs:1642).
- server-release-gate.mjs also: isOwnRun matches each run path to workflows-dir + file name; run listings and the dispatch call use the workflow file name (dispatch ref = the tag). Callers: release.yml:86, desktop-gpui-release.yml:82.
