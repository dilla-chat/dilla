import { execFileSync } from 'node:child_process';
import { appendFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

/**
 * Which parts of the tree a change touches, and so which jobs of the CI workflows (WORKFLOWS: server.yml,
 * desktop-gpui.yml and mobile.yml) it runs. The `changes` job runs this file and writes one boolean output per area, and
 * linux_shards (gpuiLinuxShards); every other job is gated on the outputs named for it in JOB_GATES[workflow]
 * (scripts/check-ci-workflow.mjs holds the file to its table). A skipped job counts as passed for a required check, so
 * branch protection keeps working: each workflow runs on every pull request, and its aggregate check (server-ok,
 * desktop-gpui-ok, mobile-ok) always reports.
 *
 * Areas, one per product plus what they share:
 * - server: the Go server (internal/, cmd/, deploy/), the two desktop files Go tests read, and the scripts server.yml's
 *   server-scripts and Go jobs and the server release run.
 * - shared: what both products build from: core/, testkit/, protocol/, the Cargo and npm manifests, the protocol vectors.
 * - desktop: the GPUI desktop client (clients/desktop/) and the scripts
 *   desktop-gpui.yml and the desktop release flows run.
 * - mobile: the phone apps (clients/ios/, clients/android/, what they share in clients/phone-core/, the data of their
 *   design) and the scripts mobile.yml runs. The desktop's strings are both clients' (the phones take their shared words
 *   from them), and so are its fonts.
 * Every file under scripts/ is named by a rule (the guard test in ci-areas.test.mjs): a script both products' CI
 * runs, and CI machinery itself (this table, the workflow checker, ci:local, the release gates), is `ci`.
 * - phone-engine: what the phones' engine (clients/phone-engine, its own workspace and lock) builds from outside the
 *   phones' own folders: dilla-client and what it links (dilla-emoji, dilla-core, the vendored SQLite crate) and the
 *   toolchain. It runs mobile.yml's Android job only, so a desktop change that breaks the phones is caught, and the iOS
 *   jobs do not run for it. The root Cargo.toml is not in it (a pattern without a slash would name every manifest): the
 *   engine takes only the package fields and lints its crates inherit from there.
 * - server-contract: everything the test host (cmd/dilla-testhost) builds from: every Go package under internal/ and
 *   the module files. A change there runs the desktop client's integration shard against the real server
 *   (gpuiLinuxShards), never the macOS or Windows jobs.
 * - text: the profile-text tables: the generator, the tables and the rule, which the server-scripts step that
 *   regenerates them against unicode.org runs for.
 * - lock: Cargo.lock changed, whatever packages it touches: the workspace's dependency policy (the deny job: advisories,
 *   bans, licenses, sources) must run for every lock change, including the ones lockAreas narrows to the desktop.
 * - bot (BOT_AREA, apart from AREAS): the Bot's own paths. It gates no job: a pull request that changes them also runs
 *   the two Linux Bot shards (gpuiLinuxShards), which every other pull request leaves to the push to main.
 * `code` is true when anything other than docs changed. Docs-only changes (every file under docs/ or a *.md at any
 * depth, README.md and protocol/*.md included) set no area, so only each workflow's infrastructure
 * (WORKFLOWS[workflow].always: changes, server's docs, the watchdog, the barrier, desktop-gpui's same-tree check and the
 * ok check) runs.
 *
 * Cargo.lock is narrowed by package (lockAreas): when the only packages whose lock entries changed are reachable
 * from desktop crates alone (clients/desktop/**, as the base revision's manifests name them: a version bump of dilla-desktop, a crate only the desktop pulls in),
 * the lock counts as `desktop`, not `shared`. A package any other workspace crate (core/, testkit, a vendored
 * path crate) reaches, one no crate reaches, and a lock that cannot be parsed or compared stay `shared`.
 *
 * Fail safe: a push without a push base, any other event that is not a pull request, a diff that cannot be computed,
 * an empty diff and a file no rule names all turn every area on. desktop-gpui.yml's push to main passes PUSH_BASE_SHA,
 * the newest main commit with a green desktop-gpui push run (scripts/ci-push-base.mjs, ruling T4-b); server.yml never
 * does, so its main push runs every area.
 */
export const AREAS = ['server', 'shared', 'desktop', 'mobile', 'phone-engine', 'server-contract', 'text', 'lock'];
/**
 * The Bot's area, kept apart from AREAS: it gates no job and is no part of "every area". It is on only when a changed
 * file is the Bot's own (its rule in PATH_RULES), and all it does is add the Bot shards to a pull request's Linux shards
 * (gpuiLinuxShards). Nothing forces it (FORCES), not even `ci`, and the fail-safe cases leave it off. So a pull request
 * that does not touch the Bot runs exactly what it ran before the area existed, and the push to main that follows runs
 * the Bot shards as it always did. scripts/check-ci-workflow.mjs holds the shard to that (botShardProblems).
 */
export const BOT_AREA = 'bot';

/**
 * The path tables. A pattern with a slash matches the whole path (`**` crosses directories, `*` does not); a pattern
 * without one matches the file name at any depth.
 *
 * A file that matches DOC_PATTERNS is documentation: it sets no area, except through DOC_RULES, the Markdown that a
 * test or a build reads (found by scanning the sources for reads, see the guard test in ci-areas.test.mjs). Every
 * other file takes the union of the areas of all PATH_RULES it matches, and a file that matches none is unknown.
 * `ci` is a pseudo-area that forces every area.
 */
export const DOC_PATTERNS = ['docs/**', '*.md', 'LICENSE', 'LICENSE-APACHE', 'DCO', '.superpowers/**'];
export const DOC_RULES = [
  // clients/desktop/strings/strings*.test.ts byte-compare each flow's `## Copy` table with the strings.
  { areas: ['desktop'], patterns: ['docs/design/flows/**'] },
  // internal/dillad/factor_owed_test.go parses the route tables of 02 and 09; check:docs (the docs job) reads the rest.
  { areas: ['server'], patterns: ['protocol/*.md'] },
  // core/**: a crate there may compile any file beside it (include_str!/include_bytes!, `#![doc = include_str!(...)]`).
  { areas: ['shared'], patterns: ['core/**'] },
  // dilla-desktop's markdown.rs tests parse the gpui14 release notes (include_str!(concat!(env!("CARGO_MANIFEST_DIR"), ...))).
  // The notes of new releases (docs/releases/**) are read only by scripts, which force every area.
  { areas: ['desktop'], patterns: ['docs/deploy/releases/v0.1.0-gpui14.md'] },
  // The Bot's helper crate is under core/, so the same holds for it: a file beside its sources may be compiled in.
  { areas: [BOT_AREA], patterns: ['core/dilla-bot-core/**'] },
  // The phone design's data files: the phones' words and values are generated from them. Its artboards
  // set no area: gen-phone-design.test.mjs reads them too, but the return is never edited, and a new one comes with new data.
  { areas: ['mobile'], patterns: ['docs/design/mobile-handoff/return-*/data/**'] },
];
export const PATH_RULES = [
  { areas: ['ci'], patterns: ['.github/**', '.editorconfig', '.gitattributes', '.gitignore', '.gitleaks.toml'] },
  // scripts/: each file under the areas whose CI runs or reads it (workflow steps, npm scripts, importers, the tests
  // beside it). The `docs` job runs on every change and already runs every script test in test:ci-check, test:*-check
  // and test:store-identity, so these rules add the product jobs a script feeds. A file no rule names fails the guard
  // test in ci-areas.test.mjs (and would otherwise turn every area on).
  // CI machinery: the area table, the workflow checker, ci:local, the push base, the watchdog, starved reruns, the
  // same-tree check, the nightly issue and the release gates, which decide what runs.
  { areas: ['ci'], patterns: ['scripts/ci-areas*', 'scripts/check-ci-workflow*', 'scripts/ci-local*', 'scripts/ci-push-base*', 'scripts/ci-rerun-starved*', 'scripts/ci-same-tree*', 'scripts/ci-watchdog*', 'scripts/ci-nightly-issue*', 'scripts/rust-toolchain-bump*', 'scripts/server-release-gate*', 'scripts/desktop-gpui-gate*'] },
  // Steps of both workflows (server.yml's Go, rust-native and deny jobs; desktop-gpui.yml's gpui jobs) and of both release flows.
  { areas: ['ci'], patterns: ['scripts/retry-on*', 'scripts/install-ci-tool*', 'scripts/lib/sha256*', 'scripts/ci-sccache-start.sh', 'scripts/check-glibc-max.sh'] },
  // The release-notes rule of both release workflows (check-release-notes imports desktop-gpui-release-notes) and the
  // repository-wide private-reference scan.
  { areas: ['ci'], patterns: ['scripts/check-release-notes*', 'scripts/desktop-gpui-release-notes*', 'scripts/check-private-refs*'] },
  // The Pages site: the GPUI update feeds (internal/desktopdownload serves their format) and the releases feed dillad
  // reads (internal/releasefeed), published by desktop-sign.yml and releases-feed.yml.
  { areas: ['ci'], patterns: ['scripts/desktop-gpui-feed*', 'scripts/desktop-gpui-pages*', 'scripts/pages-*', 'scripts/releases-feed*'] },
  // Local tools for both products, run by no workflow: the cargo wrapper, the target/ cap, the toolchain doctor.
  { areas: ['ci'], patterns: ['scripts/cargo.*', 'scripts/target-cap.mjs', 'scripts/doctor-rust.sh', 'scripts/private-pipewire-burst.sh'] },
  // desktop-gpui.yml's gpui job: the token and string generators' tests, the behaviour gates, the strings tests that
  // import check-ui-copy's FORBIDDEN, the log-privacy guard (check-log-privacy, its test and allowlist), the one-call-driver guard (check-one-call-driver), the macOS audio-device probe; the emoji table generator (dilla-emoji).
  { areas: ['desktop'], patterns: ['scripts/gen-gpui-*', 'scripts/behaviour-gates*', 'scripts/check-ui-copy*', 'scripts/check-log-privacy*', 'scripts/check-one-call-driver*', 'scripts/check-phone-engine-patches*', 'scripts/gen-emoji-data.mjs', 'scripts/mac-*.swift'] },
  // The phones' generator and source check, and the tool that shoots their screens. The desktop's string generator is theirs
  // too: they take the words both clients share through it. The one-call-driver guard runs in mobile.yml's engine job too,
  // and the Android job builds the engine over fetch-libwebrtc.sh (with check-engine-features and tree-manifest), then
  // checks it and the release APK (check-engine-so, check-android-apk).
  { areas: ['mobile'], patterns: ['scripts/check-one-call-driver*', 'scripts/gen-phone-*', 'scripts/check-phone-*', 'scripts/phone-shots*', 'scripts/phone-walk*', 'scripts/testdata/phone-*', 'scripts/gen-gpui-strings*', 'scripts/check-engine-so*', 'scripts/check-android-apk*', 'scripts/check-engine-features*', 'scripts/lib/engine-hooks*', 'scripts/tree-manifest*', 'scripts/lib/pinned-libwebrtc*', 'scripts/phone-engine-build*', 'scripts/fetch-libwebrtc*'] },
  // The desktop packaging, smoke and store steps of desktop-gpui.yml (gpui-linux, gpui-mac-package, gpui-win-package)
  // and of desktop-release.yml, desktop-sign.yml and store-submit.yml; the Linux apt and LLVM installers only desktop jobs run.
  { areas: ['desktop'], patterns: ['scripts/desktop-gpui-*', 'scripts/desktop-third-party*', 'scripts/check-desktop-release-binary*', 'scripts/check-exe-icon*', 'scripts/fetch-libwebrtc*', 'scripts/ci-hdiutil*', 'scripts/ci-apt-*', 'scripts/ci-audio-server.sh', 'scripts/msix-logos*', 'scripts/store-identity*', 'scripts/msstore-*'] },
  // The desktop docs: the design brief, the user-docs screenshots and the tool that shoots them (docs job).
  { areas: ['desktop'], patterns: ['scripts/check-design-brief*', 'scripts/check-docs-shots*', 'scripts/docs-shots-desktop*'] },
  // server.yml's server-scripts job (the bot-ops and socket-route guards, the desktop-auth bundle, the
  // runner of the sign-in page's and the protocol vectors' tests) and its Go jobs (the
  // shard splitter and its timings); the protocol-docs check against the Go routes; server-release.yml's notes.
  { areas: ['server'], patterns: ['scripts/check-bot-operations*', 'scripts/check-socket-routes*', 'scripts/build-desktop-auth.mjs', 'scripts/run-counted-tests*', 'scripts/go-shard*', 'scripts/check-protocol-docs*', 'scripts/server-release-notes*', 'scripts/testdata/server-release-notes/**'] },
  // server-scripts' "profile-text tables are current" step: the generator and the fetch it downloads the inputs with.
  { areas: ['server', 'text'], patterns: ['scripts/gen-profile-text-tables.mjs', 'scripts/fetch-retry*'] },
  // internal/** holds the desktop sign-in page too (internal/desktopauth): its script, sources and tests run server-scripts.
  { areas: ['server'], patterns: ['internal/**', 'cmd/**', 'go.mod', 'go.sum', 'sqlc*', 'deploy/**', '.golangci.yml'] },
  { areas: ['lock'], patterns: ['Cargo.lock'] },
  { areas: ['shared'], patterns: ['core/**', 'testkit/**', 'protocol/**', 'Cargo.*', 'rust-toolchain.toml', 'deny.toml', '.cargo/**', 'package.json', 'package-lock.json', '.nvmrc', 'packages/protocol-vectors/**'] },
  { areas: ['desktop'], patterns: ['clients/desktop/**', 'experiments/**'] },
  // The phones take words from the desktop's strings and the grounds of people's initials from its avatar, and ship copies of
  // its fonts (gen-phone-design.test.mjs compares them). Their job runs npm scripts on the Node of .nvmrc.
  { areas: ['mobile'], patterns: ['clients/ios/**', 'clients/android/**', 'clients/phone-core/**', 'clients/phone-engine/**', 'clients/desktop/strings/**', 'clients/desktop/dilla-desktop-ui/assets/fonts/**', 'clients/desktop/dilla-desktop-ui/src/components/avatar.rs', 'package.json', '.nvmrc'] },
  // What the phones' engine builds from beyond the phones' own folders (it has its own lock: the root Cargo.lock is not one).
  { areas: ['phone-engine'], patterns: ['clients/desktop/dilla-client/**', 'clients/desktop/dilla-emoji/**', 'core/dilla-core/**', 'core/vendor/libsqlite3-sys/**', 'clients/desktop/dilla-media/**', 'clients/desktop/dilla-call-session/**', 'core/vendor/webrtc-sys/**', 'core/vendor/libwebrtc/**', 'core/vendor/livekit/**', 'core/vendor/cpal/**', 'rust-toolchain.toml', '.cargo/**', 'deny.toml'] },
  // What cmd/dilla-testhost builds from, which dilla-client's real-server suites run against. `go list -deps
  // ./cmd/dilla-testhost` reaches far beyond the wire-facing packages (internal/store, internal/web, internal/bot/...,
  // internal/ops, internal/obs and more) and no other cmd/ package, so every Go package under internal/ counts (fix
  // round 1, ruling T4-a): a store migration that breaks the suites runs the client shard. Other cmd/ binaries stay server-only.
  { areas: ['server-contract'], patterns: ['internal/**', 'cmd/dilla-testhost/**', 'go.mod', 'go.sum'] },
  // internal/sfu/schema_test.go pins the LiveKit signal schema the desktop's media speaks; a change to it runs the desktop jobs too.
  { areas: ['desktop'], patterns: ['internal/sfu/testdata/**'] },
  // The generator, the tables it writes and the Go rule that reads them: `server-scripts`' "profile-text tables are current" step.
  { areas: ['text'], patterns: ['internal/auth/profile_tables.go', 'internal/auth/profile_text.go', 'internal/auth/testdata/rgi-zwj-sequences.txt'] },
  // Go tests read these two desktop files (internal/web/downloads_test.go: the brand tray icon; internal/api/invites_test.go: the tokens).
  { areas: ['server'], patterns: ['clients/desktop/assets/brand/tray.png', 'clients/desktop/design/tokens.css'] },
  // The Bot (BOT_AREA): what exists for the Bot and only desktop-gpui.yml's Bot shards run against a live one. Each
  // path keeps the areas the rules above give it; this one adds the Bot shards to its pull request.
  // - The Bot itself: dillabot (cmd/dillabot, the shard's `go build -tags dilla_testhost ./cmd/dillabot`), its packages
  //   (internal/bot/**), its native helper (core/dilla-bot-core, the shard's `cargo build -p dilla-bot-core --release`)
  //   and the keeper dillad and the test host run it under (internal/botsupervisor).
  // - The test host's Bot side, in both languages: cmd/dilla-testhost's `-bot` and dilla-client's src/testing/host/.
  // - The Bot's own suites, which only the Bot shard runs: dilla-client's bot, bot_admin and releases, dilla-desktop's
  //   bot and bot_admin (a guard test in ci-areas.test.mjs finds each in the Bot step's cargo lines).
  // - What only they reach: internal/permbits, which no other binary links, and the test host's releases feed
  //   (cmd/dilla-testhost/releases_feed*.go), which only the releases suite drives.
  // Not the Bot's: the Go that dillabot shares with dillad (internal/api, internal/store and the rest: the test host
  // builds from it too), the libraries it links beside other tools (internal/media, internal/sframe),
  // the server's Bot routes, and the desktop app's own Bot screens and commands.
  {
    areas: [BOT_AREA],
    patterns: [
      'internal/bot/**', 'internal/botsupervisor/**', 'internal/permbits/**', 'cmd/dillabot/**', 'core/dilla-bot-core/**',
      'cmd/dilla-testhost/bot*.go', 'cmd/dilla-testhost/releases_feed*.go', 'clients/desktop/dilla-client/src/testing/host/**',
      'clients/desktop/dilla-client/tests/bot.rs', 'clients/desktop/dilla-client/tests/bot_admin.rs', 'clients/desktop/dilla-client/tests/releases.rs',
      'clients/desktop/dilla-desktop/tests/bot.rs', 'clients/desktop/dilla-desktop/tests/bot_admin.rs',
    ],
  },
];

/**
 * What an area drags in with it: the shared core is built into both products. A server-only or desktop-only change
 * drags in nothing of the other product. No area drags the Bot's in, `ci` included, and the Bot's drags none.
 */
export const FORCES = {
  ci: ['server', 'shared', 'desktop', 'mobile', 'phone-engine', 'server-contract', 'text', 'lock'],
  shared: ['server', 'desktop'],
  server: [],
  desktop: [],
  mobile: [],
  'phone-engine': [],
  'server-contract': [],
  text: [],
  lock: [],
  [BOT_AREA]: [],
};

/**
 * The Bot shards of the gpui-linux job, always listed together: `bot` runs the suites that need a live Bot or server
 * and the app suites that share their builds, `bot-app` the rest of the app's suites with the automation interface.
 * They were one shard until 2026-12-25: it took 57 to 80 minutes of a 90-minute limit. The release gate needs both
 * green (BOT_JOBS in scripts/server-release-gate.mjs; server-release-gate.test.mjs holds the two lists together).
 */
export const BOT_SHARDS = ['bot', 'bot-app'];

/**
 * The Linux shards of the desktop workflow's gpui-linux job for an event: the desktop ones when the desktop changed,
 * and otherwise only the integration shard (dilla-client's real-server suites) when the test host's Go changed. Every
 * event but a pull request adds the two Bot shards (BOT_SHARDS): a push to main always runs them (narrowed by its push
 * base or not), and the schedule and a manual run turn every area on, so they run all five. A pull request adds them
 * only when it changes the Bot (BOT_AREA is `true`; a missing output is no Bot change): they take the longest of all,
 * so every other pull request leaves them to the push to main, as before.
 * `bot: false` drops both: a release run the gate dispatches with the input bot off (desktop-gpui.yml's WITH_BOT), when
 * main's push run on the tree has them green or running and the gate counts those instead
 * (scripts/server-release-gate.mjs).
 */
export function gpuiLinuxShards(eventName, outputs, { bot: withBot = true } = {}) {
  const bot = withBot && (eventName !== 'pull_request' || outputs[BOT_AREA] === true) ? BOT_SHARDS : [];
  if (outputs.desktop !== false) return ['client', ...bot, 'desktop', 'media'];
  if (outputs['server-contract'] !== false) return ['client', ...bot];
  return [...bot];
}

/**
 * The CI workflows. Each is always triggered and reports one aggregate check (`ok`); `always` are its infrastructure
 * jobs, which carry no area gate: they run for every change (desktop-gpui's nightly-report on its own tier test). The
 * release gates read the workflow `name`. Fields:
 * - nightly: it also runs on main on NIGHTLY_CRON (scripts/check-ci-workflow.mjs), every area on. desktop-gpui's own
 *   nightly and release tiers are a schedule and a manual run of their own (gpuiTierProblems), not this one.
 * - sharded: jobs gated through their shard matrix (gpuiLinuxShards), not through JOB_GATES.
 * - after: jobs that run after the ok check and so are outside its verdict (desktop-gpui's nightly-report).
 * - mirrored: `npm run ci:local` mirrors the workflow job by job (JOB_MAP in scripts/ci-local-plan.mjs). desktop-gpui
 *   is not mirrored: ci:local runs the GPUI crates as one extra job (EXTRA_JOBS['desktop-gpui']). mobile is not
 *   mirrored either.
 */
export const WORKFLOWS = {
  server: { file: 'server.yml', name: 'server', ok: 'server-ok', nightly: false, sharded: [], after: [], mirrored: true, always: ['ci-watchdog', 'changes', 'docs', 'server-work-complete', 'server-ok'] },
  'desktop-gpui': { file: 'desktop-gpui.yml', name: 'desktop-gpui', ok: 'desktop-gpui-ok', nightly: false, sharded: ['gpui-linux'], after: ['nightly-report'], mirrored: false, always: ['check-tree', 'same-tree', 'changes', 'desktop-gpui-ok', 'nightly-report'] },
  mobile: { file: 'mobile.yml', name: 'mobile', ok: 'mobile-ok', nightly: false, sharded: [], after: [], mirrored: false, always: ['changes', 'mobile-ok'] },
};
/** The workflows ci:local mirrors job by job (WORKFLOWS[workflow].mirrored). */
export const MIRRORED_WORKFLOWS = Object.fromEntries(Object.entries(WORKFLOWS).filter(([, { mirrored }]) => mirrored));

/**
 * The outputs each job of each workflow is gated on (OR). A job missing here is one of the workflow's `always` or
 * `sharded` jobs. Because shared forces server and desktop (FORCES), `server` is "server or shared" and `desktop` is
 * "desktop or shared".
 * - rust-native and rust-wasi run for any server or shared change: go-harness, go-native and the Go suites download
 *   the testkit binary and the WASI core they build. rust-native's lint and test steps are gated on shared at step
 *   level. Artifacts never cross workflows, so desktop-gpui builds its own test host and WASI core.
 */
const RUST_ARTIFACTS = { 'rust-native': ['server', 'shared'], 'rust-wasi': ['server', 'shared'] };
export const JOB_GATES = {
  server: {
    // deploy/** (server), the scripts it runs (server; the profile-text generator server and text) and the bot-ops
    // sources: any server or shared change.
    'server-scripts': ['server', 'shared'],
    ...RUST_ARTIFACTS,
    vectors: ['shared'],
    // cargo deny reads the whole lock: any Cargo.lock change runs it, even one narrowed to the desktop.
    deny: ['shared', 'lock'],
    go: ['server'],
    'go-checks': ['server'],
    'go-native': ['server'],
    'go-ds': ['server'],
    'go-api': ['server'],
    'go-harness': ['server'],
    'go-fts5-arm64': ['server'],
    'go-lint': ['server'],
    'go-vuln': ['server'],
    'go-sqlc': ['server'],
    'go-postgres': ['server'],
    'go-release': ['server'],
  },
  // gpui-linux is gated through its shard matrix (gpuiLinuxShards), not through gateExpression.
  'desktop-gpui': {
    gpui: ['desktop'],
    'gpui-mac-package': ['desktop'],
    'gpui-win-package': ['desktop'],
  },
  mobile: {
    // The generated values, words and icons, and the check of the phones' sources. The jobs that build the apps join it.
    design: ['mobile'],
    // The Android app over the phone engine, also when only what the engine builds from changed.
    android: ['mobile', 'phone-engine'],
    // The phone engine's own fmt, clippy, unit and live tests, on the same areas.
    engine: ['mobile', 'phone-engine'],
    // The iOS app, on a Mac: for a phone change alone (a Mac minute is dear; the Android job catches an engine input's change).
    ios: ['mobile'],
  },
};

/**
 * The `if:` expression a workflow must carry for a job. It tests `!= 'false'`, not `== 'true'`, so an output that is
 * missing or empty (a renamed step id, say) runs the job instead of silently skipping it.
 */
export function gateExpression(workflow, job) {
  return JOB_GATES[workflow][job].map((output) => `needs.changes.outputs.${output} != 'false'`).join(' || ');
}

/** Whether a job runs for a set of outputs (as areasFor returns them): like the expression, anything but false runs it. */
export function jobRuns(workflow, job, outputs) {
  return JOB_GATES[workflow][job].some((output) => outputs[output] !== false);
}

const compiled = new Map();
function matches(pattern, file) {
  let re = compiled.get(pattern);
  if (re === undefined) {
    const source = pattern
      .split('**')
      .map((part) => part.split('*').map((s) => s.replace(/[.+?^${}()|[\]\\]/g, '\\$&')).join('[^/]*'))
      .join('[\\s\\S]*');
    re = new RegExp(`^${source}$`);
    compiled.set(pattern, re);
  }
  return re.test(pattern.includes('/') ? file : file.slice(file.lastIndexOf('/') + 1));
}

const areasOf = (rules, file) => rules.filter((rule) => rule.patterns.some((pattern) => matches(pattern, file))).flatMap((rule) => rule.areas);

/** The areas of a file (docs set none, but for DOC_RULES), or `unknown` for a file no rule names. */
export function classifyFile(file) {
  if (DOC_PATTERNS.some((pattern) => matches(pattern, file))) return { docs: true, areas: areasOf(DOC_RULES, file) };
  const areas = areasOf(PATH_RULES, file);
  return areas.length === 0 ? { unknown: true, areas: [] } : { areas };
}

/** Every area on: the fail-safe answer. The Bot's area stays off: it is no part of "every area" (BOT_AREA). */
const everything = () => ({ ...Object.fromEntries(AREAS.map((area) => [area, true])), code: true, [BOT_AREA]: false });

/** Parses a Cargo.lock into its header and its packages, keyed `name version`; throws on anything it does not understand. */
function parseLock(text) {
  const [header, ...blocks] = text.split(/^\[\[package\]\][ \t]*\r?\n/m);
  // Any other table (`[[patch.unused]]`, `[metadata]`) is a layout this does not know.
  if (blocks.length === 0 || blocks.some((block) => /^[ \t]*\[/m.test(block))) throw new Error('unexpected lock layout');
  const packages = new Map();
  for (const block of blocks) {
    const name = /^name = "([^"]+)"$/m.exec(block)?.[1];
    const version = /^version = "([^"]+)"$/m.exec(block)?.[1];
    if (name === undefined || version === undefined) throw new Error('package without name or version');
    // Every line must be one the parser reads: a field it does not know, or a dependency list in another layout, would
    // otherwise count as no dependencies and hide who reaches a package.
    const list = /^dependencies = \[\r?\n((?: "[^"\r\n]+",\r?\n)*)\]$/m.exec(block);
    const rest = block.replace(list?.[0] ?? '', '');
    if (rest.split(/\r?\n/).some((line) => line !== '' && !/^(?:name|version|source|checksum) = "[^"]*"$/.test(line))) throw new Error('unreadable package field');
    const deps = [...(list?.[1] ?? '').matchAll(/^ "([^"]+)",$/gm)].map((m) => m[1]);
    const key = `${name} ${version}`;
    if (packages.has(key)) throw new Error(`duplicate package ${key}`);
    packages.set(key, { name, local: !/^source = /m.test(block), deps, text: block.trimEnd() });
  }
  return { header, packages };
}

/**
 * For each package key: true when a workspace crate that is not a desktop one reaches it, or no crate does (ambiguous).
 * A workspace crate is a package without a `source` (the lock lists path crates, vendored ones included, that way).
 */
function sharedReach(packages, desktopNames) {
  const byName = new Map();
  for (const [key, pkg] of packages) byName.set(pkg.name, [...(byName.get(pkg.name) ?? []), key]);
  const walk = (root) => {
    const seen = new Set([root]);
    for (const key of seen) {
      for (const dep of packages.get(key).deps) {
        const [name, version] = dep.split(' ');
        const found = version === undefined ? byName.get(name) : [`${name} ${version}`];
        if (!found || found.some((k) => !packages.has(k)) || (version === undefined && found.length !== 1)) throw new Error(`unresolved dependency ${dep}`);
        for (const k of found) seen.add(k);
      }
    }
    return seen;
  };
  const desktopReach = new Set();
  const sharedReached = new Set();
  for (const [key, pkg] of packages) {
    if (pkg.local) for (const k of walk(key)) (desktopNames.has(pkg.name) ? desktopReach : sharedReached).add(k);
  }
  return new Map([...packages.keys()].map((key) => [key, sharedReached.has(key) || !desktopReach.has(key)]));
}

/**
 * Whether a change of Cargo.lock from `base` to `head` touches only packages that the desktop crates (`desktopNames`,
 * the package names under clients/desktop/) reach and no other workspace crate does. Every package that was added,
 * removed or edited must be desktop-only in each lock it exists in, and the lock header must be unchanged. Anything
 * unparseable or unresolvable, and a lock with no package changed, is false (`shared`).
 */
export function lockAreas(base, head, desktopNames) {
  try {
    const before = parseLock(base);
    const after = parseLock(head);
    if (before.header !== after.header) return false;
    const changed = new Set();
    for (const [key, pkg] of after.packages) if (before.packages.get(key)?.text !== pkg.text) changed.add(key);
    for (const key of before.packages.keys()) if (!after.packages.has(key)) changed.add(key);
    if (changed.size === 0) return false;
    const reachBefore = sharedReach(before.packages, desktopNames);
    const reachAfter = sharedReach(after.packages, desktopNames);
    for (const key of changed) {
      if (reachBefore.get(key) === true || reachAfter.get(key) === true) return false;
      if (!before.packages.has(key) && !after.packages.has(key)) return false;
    }
    return true;
  } catch {
    return false;
  }
}

/** `lock` returns the narrowing verdict; one that throws is a lock that cannot be compared, so not narrowed. */
function lockNarrowed(lock) {
  try {
    return lock() === true;
  } catch {
    return false;
  }
}

const DESKTOP_DIR = 'clients/desktop/';
const isManifest = (file) => file === 'Cargo.toml' || file.endsWith('/Cargo.toml');
const manifestName = (text) => /^\[package\][^[]*?^name\s*=\s*"([^"]+)"/ms.exec(text)?.[1];

/**
 * The crate names of one revision's manifests, split into the desktop crates (a Cargo.toml under clients/desktop/) and
 * every other one. `paths` are the revision's file paths and `read(path)` the text of one.
 */
export function manifestNames(paths, read) {
  const desktop = new Set();
  const other = new Set();
  for (const path of paths) {
    if (!isManifest(path)) continue;
    const name = manifestName(read(path));
    if (name) (path.startsWith(DESKTOP_DIR) ? desktop : other).add(name);
  }
  return { desktop, other };
}

/**
 * The verdict on a Cargo.lock change, narrowed to the desktop only when the desktop crates are what the BASE says they
 * are: the names come from the base revision's manifests (a pull request must not name its own desktop crates), no
 * manifest under clients/desktop/ changed, and no desktop name is also a crate outside clients/desktop/ in either
 * revision. `base` and `head` are `{ lock, manifests }` (manifests as manifestNames returns them); `files` the changed paths.
 */
export function lockVerdict({ files, base, head }) {
  if (files.some((file) => file.startsWith(DESKTOP_DIR) && isManifest(file))) return false;
  const desktop = new Set([...base.manifests.desktop, ...head.manifests.desktop]);
  for (const name of [...base.manifests.other, ...head.manifests.other]) if (desktop.has(name)) return false;
  return lockAreas(base.lock, head.lock, base.manifests.desktop);
}

/**
 * The outputs for a list of changed files. `null` (the diff could not be computed), an empty list and an unnamed
 * file all fail safe to everything. A file no rule names turns every area on beside the Bot's own answer: a change to
 * the Bot next to it is still a change to the Bot.
 */
export function areasFor(files, { lock = null } = {}) {
  if (files === null || files.length === 0) return everything();
  const on = new Set();
  let unknown = false;
  for (const file of files) {
    const result = file === 'Cargo.lock' && lock !== null && lockNarrowed(lock) ? { areas: ['desktop', 'lock'] } : classifyFile(file);
    unknown ||= result.unknown === true;
    for (const area of result.areas) {
      on.add(area);
      for (const forced of FORCES[area]) on.add(forced);
    }
  }
  if (unknown) return { ...everything(), [BOT_AREA]: on.has(BOT_AREA) };
  return { ...Object.fromEntries(AREAS.map((area) => [area, on.has(area)])), code: on.size > 0, [BOT_AREA]: on.has(BOT_AREA) };
}

/** The files of the checkout, NUL-separated by git so that no name is split. */
export function trackedFiles() {
  return execFileSync('git', ['ls-files', '-z'], { cwd: fileURLToPath(new URL('..', import.meta.url)), encoding: 'utf8', maxBuffer: 64 << 20 }).split('\0').filter(Boolean);
}

const OUTPUT_NAMES = [...AREAS, 'code', BOT_AREA];
const NONE = Object.fromEntries(OUTPUT_NAMES.map((name) => [name, false]));

/**
 * Every set of outputs a diff of tracked files can produce: the outputs of each file alone, every union of those,
 * and the empty and the everything cases. Derived from the rules and the files, so a new rule is covered without
 * touching a sample list. Falls back to one file per rule when git is unavailable.
 */
let reachableCache = null;
export function reachableOutputs(files = null) {
  if (files === null && reachableCache !== null) return reachableCache;
  let list = files;
  if (list === null) {
    try {
      list = trackedFiles();
    } catch {
      list = ['docs/a.md', 'scripts/ci-areas.mjs', 'internal/x.go', 'core/x.rs', 'clients/desktop/x.rs', 'clients/desktop/strings/x.ts', 'clients/ios/x.swift', 'internal/api/x.go', 'internal/bot/x.go', 'cmd/dillabot/x.go', 'no-rule-names-this'];
    }
  }
  const singles = new Map();
  for (const file of list) {
    const outputs = areasFor([file]);
    singles.set(JSON.stringify(outputs), outputs);
  }
  singles.set(JSON.stringify(NONE), NONE);
  let sets = new Map([[JSON.stringify(NONE), NONE]]);
  for (const single of singles.values()) {
    const next = new Map(sets);
    for (const set of sets.values()) {
      const union = Object.fromEntries(OUTPUT_NAMES.map((name) => [name, set[name] || single[name]]));
      next.set(JSON.stringify(union), union);
    }
    sets = next;
  }
  const all = areasFor(null);
  sets.set(JSON.stringify(all), all);
  const result = [...sets.values()];
  if (files === null) reachableCache = result;
  return result;
}

/**
 * The outputs for an event. A pull request is narrowed by its base, and a push by its push base when the workflow
 * passes one (desktop-gpui.yml only); any other push, the nightly schedule and a manual run run everything. `diff`
 * returns the changed paths as an array and may throw (an unreachable base: everything).
 */
export function computeAreas({ eventName, baseSha, pushBaseSha, diff, lock = null }) {
  const base = eventName === 'pull_request' ? baseSha : eventName === 'push' ? pushBaseSha : null;
  if (!base) return everything();
  try {
    const files = diff(base);
    return areasFor(files, { lock: lock === null ? null : () => lock(base, files) });
  } catch {
    return everything();
  }
}

// --no-renames lists both paths of a rename, so moving code into docs/ is still a code change.
const gitDiff = (base, head) => execFileSync('git', ['diff', '--name-only', '--no-renames', '-z', base, head], { encoding: 'utf8', maxBuffer: 64 << 20 }).split('\0').filter(Boolean);

const gitShow = (rev, file) => execFileSync('git', ['show', `${rev}:${file}`], { encoding: 'utf8', maxBuffer: 64 << 20 });
const gitPaths = (rev) => execFileSync('git', ['ls-tree', '-r', '-z', '--name-only', rev], { encoding: 'utf8', maxBuffer: 64 << 20 }).split('\0').filter(Boolean);
const gitSide = (rev) => ({ lock: gitShow(rev, 'Cargo.lock'), manifests: manifestNames(gitPaths(rev), (path) => gitShow(rev, path)) });

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const { EVENT_NAME, BASE_SHA, PUSH_BASE_SHA, HEAD_SHA = 'HEAD', GITHUB_OUTPUT } = process.env;
  const outputs = computeAreas({
    eventName: EVENT_NAME,
    baseSha: BASE_SHA,
    pushBaseSha: PUSH_BASE_SHA,
    diff: (base) => gitDiff(base, HEAD_SHA),
    lock: (base, files) => lockVerdict({ files, base: gitSide(base), head: gitSide(HEAD_SHA) }),
  });
  const lines = Object.entries(outputs).map(([name, value]) => `${name}=${value}`);
  console.error(`changes: ${lines.join(' ')}`);
  lines.push(`linux_shards=${JSON.stringify(gpuiLinuxShards(EVENT_NAME, outputs, { bot: process.env.WITH_BOT !== 'false' }))}`);
  if (GITHUB_OUTPUT) appendFileSync(GITHUB_OUTPUT, `${lines.join('\n')}\n`);
  else console.log(lines.join('\n'));
}
