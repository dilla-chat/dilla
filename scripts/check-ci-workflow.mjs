import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { AREAS, areasFor, BOT_AREA, BOT_SHARDS, FORCES, gateExpression, gpuiLinuxShards, JOB_GATES, jobRuns, MIRRORED_WORKFLOWS, reachableOutputs, WORKFLOWS } from './ci-areas.mjs';
import { PASSING_RESULTS } from './ci-nightly-issue.mjs';
import { localMirrorProblems } from './ci-local-plan.mjs';
import { expressionsAt } from './ci-local-yaml.mjs';
import { functionsReading, goCode, goFunctions, namesFunction, POSTGRES_ENV, SETS as GO_SHARD_SETS, testsReading } from './go-shard.mjs';
import { createRequire } from 'node:module';
const yaml = createRequire(import.meta.url)('js-yaml');

/**
 * A workflow text, or a parsed step as JSON, with the commit of every pinned action (and the version named behind it)
 * taken out: `uses: actions/checkout@<40 hex> # v7` reads `uses: actions/checkout@<commit>`. No check of this file holds
 * a commit of an action, or an update would have to change this file too: a check that holds a step writes `@<commit>`
 * and reads the workflow through this function. A tag, a short commit or other words behind the commit stay as they
 * are, so such a step matches nothing. The commits themselves are checkActionPins's.
 */
export const unpinned = (text) => text.replace(/(\buses(?:: |":"))([\w./-]+)@[0-9a-f]{40}(?![0-9a-f])(?: # v\d+(?:\.\d+)*$)?/gm, '$1$2@<commit>');

/**
 * Every job each CI workflow must carry, and no other (interfaces §5; plan 2026-11-05 Task 6 split ci.yml into these
 * two). Ruling L added the two Go jobs: they landed with Plan B task 8, and leaving them merely "checked if present"
 * meant deleting them was the one way to make the Go half of the tree ungated without this gate saying a word. The
 * `go` job additionally has to declare its `needs: rust-wasi` edge (see below). Artifacts never cross workflows, so
 * a job whose output several need (rust-native, rust-wasi) is in each of them, unchanged.
 */
export const REQUIRED_JOBS = {
  server: [
    // The change filter and always-on docs gates; infrastructure remains active for docs-only changes too.
    'changes',
    'docs',
    'ci-watchdog',
    'server-work-complete',
    // The aggregator: one check that is green only when every other job ended success or skipped (a skip is by design), OK_NEEDS_STEP.
    'server-ok',
    // The installers server-release.yml publishes and the Bot operation drift guard, with their tests.
    'server-scripts',
    'rust-native',
    'rust-wasi',
    'vectors',
    'deny',
    // The race-detector unit tests, in GO_SHARD_SETS.go.shards shards (scripts/go-shard.mjs), and beside them the
    // once-only steps (vet, the pinned graph, the non-race and TURN reruns, the static build) in go-checks.
    'go',
    'go-checks',
    'go-native',
    // internal/ds under -race in a job of its own (fix wave, CI run 36697379567): it is the slowest
    // package by far, and in the go job it pushed a 4-vCPU runner past the job's 25 minutes.
    'go-ds',
    // internal/api under -race in a job of its own (CI run 39486567482): ~620 s locally, it outran the go job's 20m package timeout.
    'go-api',
    // The scenario harness in its own job with its own timeout (final review): it needs both the
    // wasi core and the testkit binary, and in the go job it pushed a 4-vCPU runner past its budget.
    'go-harness',
    // go-fts5-arm64 is created by plan-1a task 2 (interfaces §9.2): it cross-builds the SQLite FTS5
    // path for arm64. If it is ever missing, the fix is to add it there, not to drop it from this list.
    'go-fts5-arm64',
    'go-lint',
    'go-vuln',
    'go-sqlc',
    'go-postgres',
    'go-release',
  ],
  // desktop-gpui.yml (checkDesktopGpuiWorkflow, not checkCiWorkflow): the same-tree check and its named job, the areas,
  // the three OS builds, the Linux shards, the two package jobs, the aggregate check and the nightly issue.
  'desktop-gpui': ['check-tree', 'same-tree', 'changes', 'gpui', 'gpui-linux', 'gpui-mac-package', 'gpui-win-package', 'desktop-gpui-ok', 'nightly-report'],
  // mobile.yml: the change filter, the design's generated code, the Android app over its engine, the engine's own checks,
  // the iOS app and the ok check, with no watcher and no barrier. The jobs that build the phone apps join them with their code.
  mobile: ['changes', 'design', 'android', 'engine', 'ios', 'mobile-ok'],
};

/**
 * The one rule of the ok checks (server-ok, desktop-gpui-ok, mobile-ok): a check passes only when every job it needs ended
 * `success` or `skipped` and at least one succeeded. It is conclusionOf's rule (scripts/ci-nightly-issue.mjs) in jq, built
 * from the same PASSING_RESULTS, so the two cannot drift. An allowlist fails closed: `failure`, `cancelled`, an empty
 * value and a word nobody has seen yet are all red, and so is `abandoned`, the result a job that never got a runner
 * reports (nightly run 51562972317: the old test, `contains(needs.*.result, 'failure') || contains(needs.*.result,
 * 'cancelled')`, passed it, and the check went green with no Mac leg).
 *
 * The ok jobs have no checkout, so the rule is one jq program (jq is on the runner image) over `toJSON(needs)`, which
 * reaches it through env and never inline in the script. `jq -e` exits 1 on false; a missing jq, an empty value and
 * JSON it cannot read fail the step as well.
 *
 * The needs are one JSON object, and the rule says so: jq reads its input as a stream of JSON texts and `-e` judges the
 * last output, so without `-s` an array of needs passed, and so did two objects with the good one last. `-s` gives the
 * rule the whole stream as an array; it passes only one text, an object. That is what resultsOfNeeds
 * (scripts/ci-nightly-issue.mjs) accepts, so the step and the nightly report agree on every text `toJSON` can write. (jq
 * also reads what no `toJSON` writes and JSON.parse refuses: a byte-order mark, NaN, 01, .5.)
 */
export const OK_NEEDS_RULE = `length == 1 and (.[0] | type == "object" and all(.[]; ${PASSING_RESULTS.map((result) => `.result == "${result}"`).join(' or ')}) and any(.[]; .result == "success"))`;
export const OK_NEEDS_STEP = {
  name: 'Every needed job ended success or skipped, and at least one succeeded',
  env: { NEEDS: '${{ toJSON(needs) }}' },
  run: `jq -es '${OK_NEEDS_RULE}' <<<"$NEEDS"`,
};
/** The rule server-ok keeps beside it: a skipped ci-watchdog is accepted on a fork pull request only (its token cannot cancel a run). */
const OK_WATCHDOG_STEP = { if: "needs.ci-watchdog.result == 'skipped' && (github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository)", run: 'exit 1' };
/**
 * The problems with an ok job's steps (`job` is the parsed job): OK_NEEDS_STEP first, then `extra` (server-ok's watcher
 * rule), then `echo ok`, and nothing else. So the job stays cheap (no checkout, no action), every CI workflow carries the
 * rule in the same words, and no other step can turn a red need green. The old two-word test is named when it is
 * found, alone or beside the new rule.
 */
function okStepProblems(job, name, file, extra = []) {
  const steps = Array.isArray(job?.steps) ? job.steps : [];
  const problems = [];
  if (stringsOf(steps).some((held) => /\bneeds\s*\.\s*\*\s*\.\s*result\b/i.test(held))) {
    problems.push(`${file}: job "${name}" uses the old two-word test (contains(needs.*.result, 'failure') || contains(needs.*.result, 'cancelled')): every other result passes it, such as the abandoned of a job that never got a runner`);
  }
  if (!drSame(steps, [OK_NEEDS_STEP, ...extra, { run: 'echo ok' }])) {
    problems.push(`${file}: job "${name}" must pass only when every needed job ended success or skipped: its steps are the needs rule (name: ${OK_NEEDS_STEP.name}; env NEEDS: ${OK_NEEDS_STEP.env.NEEDS}; run: ${OK_NEEDS_STEP.run})${extra.length > 0 ? ', the watcher rule' : ''} and \`echo ok\`, and nothing else`);
  }
  return problems;
}

/**
 * The concurrency rule of the CI workflows (server.yml, desktop-gpui.yml and mobile.yml). A newer commit of a pull
 * request cancels the run before it, but a push to main never does: a release gate (scripts/server-release-gate.mjs)
 * counts main's push runs, and one cancelled by the next merge costs a re-run or a second full release run. All pushes
 * to main share one group, so GitHub runs one at a time and keeps only the newest waiting: they do not pile up on the
 * Mac runners.
 */
export const CANCEL_IN_PROGRESS = "${{ github.event_name != 'push' }}";
const CANCEL_RULE = `the workflow-level concurrency block must have cancel-in-progress: ${CANCEL_IN_PROGRESS}: a newer commit cancels a pull request's run, and a push to main waits for the one before it (a release gate may be counting that run)`;

/** What else could bring the cancelling back in a CI workflow: another key on the block, or a job with a block of its own. */
function otherConcurrencyProblems(doc, file) {
  const others = Object.keys(doc?.concurrency ?? {}).filter((key) => !['group', 'cancel-in-progress'].includes(key));
  return [
    ...(others.length ? [`${file}: the workflow-level concurrency block may hold only group and cancel-in-progress (found ${others.join(', ')})`] : []),
    ...Object.entries(doc?.jobs ?? {}).filter(([, job]) => Object.hasOwn(job ?? {}, 'concurrency'))
      .map(([name]) => `${file}: job "${name}" has a concurrency block; only the workflow has one, so a push to main cancels no job of the run before it (a release gate may be counting it)`),
  ];
}

/** The nightly run (02:17 UTC) on main of the workflows WORKFLOWS marks `nightly` (desktop). */
export const NIGHTLY_CRON = '17 2 * * *';

// The watcher runs for every trusted event; a scheduled run is one (GitHub starts it on main), so a nightly
// workflow's ok check keeps failing a skipped watcher there.
const watchdogIf = (workflow) => `    if: (github.event_name == 'push' && github.ref == 'refs/heads/main') || ${WORKFLOWS[workflow].nightly ? "github.event_name == 'schedule' || " : ''}(github.event_name == 'pull_request' && github.event.pull_request.head.repo.full_name == github.repository)`;

/** A workflow's file name, for messages. */
const fileOf = (workflow) => WORKFLOWS[workflow].file;

/**
 * The watchdog's completion barrier (CI_COMPLETION_JOBS): the workflow's always-on roots and its DAG barrier.
 */
export const completionJobs = (workflow) => WORKFLOWS[workflow].always.filter((job) => job !== 'ci-watchdog' && job !== WORKFLOWS[workflow].ok).join(' ');

/**
 * R22: no escape hatch anywhere in the workflow. Both `always()` spellings are equally valid GitHub
 * Actions syntax and equally able to make a step run (and so a job pass) regardless of an earlier
 * failure, so the gate matches `always()` anywhere on an `if:` line rather than only the bare
 * `if: always()` form — `if: ${{ always() }}` is the more common of the two in practice.
 */
const FORBIDDEN = [
  { re: /\bplaywright\S*\s+install\b/, what: 'a browser install (no test launches a browser)' },
  { re: /\|\|\s*true/, what: '|| true' },
  { re: /continue-on-error/, what: 'continue-on-error' },
  { re: /if:.*always\(\)/, what: 'if: always()' },
  { re: /uses:\s*dtolnay\/rust-toolchain@/, what: 'third-party Rust toolchain action' },
  { re: /uses:\s*Swatinem\/rust-cache@/, what: 'third-party Rust cache action' },
];

/**
 * Ruling I8: a Go test that publishes video through the in-process LiveKit can trip the pinned
 * upstream race in updateRidsFromSDP, so it skips itself under -race (`if raceEnabled {`) and runs in
 * this step of the `go` job instead. assertRaceGatedTestsRunWithoutRace keeps the step and the gated
 * tests in step with each other: the pinned text alone would let a newly gated test, or a renamed
 * one, run nowhere.
 */
export const NON_RACE_STEP =
  "go test -p 1 -timeout 5m ./cmd/dilla-loadrig ./cmd/dilla-mediabot ./internal/media ./internal/sfu ./internal/api -run 'TestSocketRequestCostsNoMoreThanHTTP|TestALoopbackCellDecryptsEverything|TestTwoBotsDecryptEachOtherThroughTheSFU|TestGoPublisherToGoSubscriberDecryptsThroughTheSFU|TestTheSFUOfferCarriesOnlyTheDillaCodecs|TestPromotionAddsTheVideoSourcesAndDemotionRemovesThem'";

/**
 * The sharded Go jobs (GO_SHARD_SETS in scripts/go-shard.mjs): each is a matrix of its set's shard count whose one test
 * step hands its `go test` flags to the partitioner. The partitioner checks the union of the shards before it runs a
 * test, so these flags and the matrix are all the workflow has to get right.
 */
export const GO_SHARD_FLAGS = {
  go: '-race -shuffle=on -timeout 20m',
  'go-api': '-race -shuffle=on -timeout 40m',
  'go-ds': '-race -shuffle=on -timeout 40m',
  'go-harness': '-race -shuffle=on -timeout 25m',
  'go-postgres': '-race -shuffle=on -timeout 20m',
};
export function goShardCommand(set) {
  return `node scripts/go-shard.mjs run ${set} \${{ matrix.shard }} -- ${GO_SHARD_FLAGS[set]}`;
}
export function goShardMatrix(set) {
  const shards = Array.from({ length: GO_SHARD_SETS[set].shards }, (_, i) => i + 1).join(', ');
  return `    strategy:\n      fail-fast: true\n      matrix:\n        shard: [${shards}]\n`;
}

/** One load-bearing command per job, so a silently gutted job is caught; a job carries them in either workflow. */
const REQUIRED_STEPS = {
  // mobile.yml: the phones' generated values, words and icons, and the check of their sources.
  design: [
    '- run: node --test scripts/gen-phone-design.test.mjs scripts/phone-shots-list.test.mjs scripts/phone-walk-mask.test.mjs scripts/check-phone-sources.test.mjs',
    '- run: npm run check:phone-design',
    '- run: node scripts/check-phone-sources.mjs',
  ],
  // mobile.yml: the engine for the emulator's ABI and the phones' (arm64, so that a pull request meets its size budget)
  // with the NDK the script links with, then the Android unit tests and the engine's library, for the emulator's ABI, with
  // every Gradle download checked against the verification metadata.
  android: [
    "'ndk;28.2.13676358'",
    '- run: rustup target add x86_64-linux-android aarch64-linux-android',
    '- run: bash clients/phone-engine/build-android.sh x86_64 arm64',
    // The library as it ships (build-android.sh runs check-engine-so.sh) and the release APK as R8 makes it: the checks'
    // tests, and the APK's ABI folders, stored 16 KB-aligned libraries and kept classes (phone voice plan, A1/A2).
    '- run: node --test scripts/check-engine-so.test.mjs scripts/check-android-apk.test.mjs scripts/phone-engine-build.test.mjs',
    'run: ./gradlew --no-daemon --dependency-verification strict -PdillaAbis=x86_64 :screens:testDebugUnitTest :gallery:testDebugUnitTest :app:testDebugUnitTest :engine:assembleDebug :app:assembleRelease',
    '- run: bash scripts/check-android-apk.sh clients/android/app/build/outputs/apk/release/app-release-unsigned.apk x86_64',
  ],
  // mobile.yml: the iOS app on one Mac, with an Xcode named and not the image's default: the engine with voice for the
  // simulator over the libwebrtc and the XcodeGen that are checked by digest, the tests of the two Swift packages, and the
  // app with voice for the simulator.
  ios: [
    'runs-on: xcode-27',
    'DEVELOPER_DIR: /Applications/Xcode_27.2.app/Contents/Developer',
    '- run: rustup target add aarch64-apple-ios-sim',
    // Where build-ios.sh keeps the libwebrtc it fetches and checks by digest itself (scripts/lib/pinned-libwebrtc.sh).
    'PHONE_ENGINE_LIBWEBRTC: ${{ github.workspace }}/target-phone/libwebrtc',
    // The engine compiled once, without LTO (the glue read from the same library): the job's time (PR #342's run ran out at 60 minutes).
    '- run: bash clients/phone-engine/build-ios.sh --no-lto simulator',
    '- run: sh clients/ios/scripts/fetch-xcodegen.sh "$RUNNER_TEMP/xcodegen" >> "$GITHUB_ENV"',
    '- run: sh clients/ios/scripts/generate.sh',
    'swift test --package-path PhoneClient --scratch-path "$RUNNER_TEMP/swiftpm/pc"',
    'swift test --package-path ScreenModels --scratch-path "$RUNNER_TEMP/swiftpm/sm"',
    "run: xcodebuild -project App/Dilla.xcodeproj -scheme Dilla -configuration Debug -destination 'generic/platform=iOS Simulator' -derivedDataPath \"$RUNNER_TEMP/derived\" CODE_SIGNING_ALLOWED=NO build-for-testing",
    // The voice factory in the app as linked, on a simulator the job makes (the planned factory smoke test, R1's M7).
    // On a simulator booted and waited for (a cold one stalled the runner, PR #342), each test bounded, and run once more only when the
    // runner crashed or stalled, never on the test's own failure.
    'xcrun simctl boot "$udid"',
    'xcrun simctl bootstatus "$udid" -b',
    "trap 'xcrun simctl delete \"$udid\"' EXIT",
    'xcodebuild -project App/Dilla.xcodeproj -scheme Dilla -destination "id=$udid" -derivedDataPath "$RUNNER_TEMP/derived" CODE_SIGNING_ALLOWED=NO -test-timeouts-enabled YES -default-test-execution-time-allowance 120 -maximum-test-execution-time-allowance 300 test-without-building -only-testing:WalkUITests/WalkUITests/testTheVoiceFactoryComesUpInTheAppAsLinked 2>&1 | tee "$RUNNER_TEMP/smoke.log"',
    'if ! smoke; then',
    // Exactly the one test ran, and passed (a renamed test matches nothing, runs no test, and exits 0).
    "grep -qF \"Test Case '-[WalkUITests.WalkUITests testTheVoiceFactoryComesUpInTheAppAsLinked]' passed\" \"$RUNNER_TEMP/smoke.log\" && grep -qF 'Executed 1 test, with 0 failures' \"$RUNNER_TEMP/smoke.log\" && ! grep -qE 'Executed ([02-9]|[1-9][0-9]+) tests' \"$RUNNER_TEMP/smoke.log\" || { echo \"::error::the voice factory smoke test did not run as the one test\"; exit 1; }",
    "grep -qE 'crashed while preparing|handleStalledWait' \"$RUNNER_TEMP/smoke.log\" || exit 1",
    // The app as it ships, for the simulator, refused if it holds a test part (the stand-in, a fixture, the silent audio host).
    'run: sh scripts/check-release.sh "$RUNNER_TEMP/release" simulator',
  ],
  // mobile.yml: the phone engine's own checks, in its own workspace, the live tests against a test host and the WASI core
  // built in the job.
  engine: [
    // The one-call-driver gate also runs for a phone-only change (desktop-gpui.yml runs it for a desktop one).
    '- run: node --test scripts/check-one-call-driver.test.mjs',
    '- run: npm run check:one-call-driver',
    // The engine's workspace patches and lock equal the root's (the dilla-sframe hook, the pinned libwebrtc).
    '- run: node --test scripts/check-phone-engine-patches.test.mjs',
    '- run: npm run check:phone-engine-patches',
    // What the voice feature's build of the desktop's media needs on the runner.
    'clang-21 libclang-21-dev pkg-config libssl-dev libdbus-1-dev libasound2-dev',
    // That clang comes from LLVM's apt repository, verified by its signing key.
    [
      '- name: Add the LLVM 21 apt repository',
      '        run: |',
      '          curl -fsSL --retry 5 --retry-all-errors https://apt.llvm.org/llvm-snapshot.gpg.key \\',
      '            | sudo gpg --dearmor -o /usr/share/keyrings/llvm-archive-keyring.gpg',
      '          echo "deb [signed-by=/usr/share/keyrings/llvm-archive-keyring.gpg] http://apt.llvm.org/noble/ llvm-toolchain-noble-21 main" \\',
      '            | sudo tee /etc/apt/sources.list.d/llvm-21.list',
      '          echo "CC=clang-21" >> "$GITHUB_ENV"',
      '          echo "CXX=clang++-21" >> "$GITHUB_ENV"',
    ].join('\n'),
    // The engine's own lock: advisories and sources, on the platforms the phones build for.
    '- run: bash scripts/install-ci-tool.sh cargo-deny',
    'for target in x86_64-unknown-linux-gnu aarch64-linux-android x86_64-linux-android aarch64-apple-ios aarch64-apple-ios-sim; do\n            cargo deny --manifest-path clients/phone-engine/Cargo.toml --locked --all-features --target "$target" check advisories sources\n          done',
    'cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked',
    'go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost',
    'echo "DILLA_TESTHOST=$GITHUB_WORKSPACE/target/dilla-testhost"',
    'echo "DILLA_CORE_WASI=$GITHUB_WORKSPACE/target/wasm32-wasip1/release/dilla_core_wasi.wasm"',
    'working-directory: clients/phone-engine\n        run: cargo fmt --check -p phone-engine -p phone-engine-bindgen',
    'working-directory: clients/phone-engine\n        run: cargo clippy --locked --workspace --all-targets -- -D warnings',
    'cargo clippy --locked --workspace --all-targets --features phone-engine/voice -- -D warnings',
    'cargo test --locked --workspace --lib --features phone-engine/voice',
    // The E3 walk's far side (the desktop's call-peer) and the walk host, built before the gates that spawn them.
    'cargo build --locked --features voice --example call-peer --example walk-host\n          cargo test --locked --features voice --test voice_live -- --ignored --test-threads=1',
    'cargo test --locked --features voice --test hook_enforced',
    'working-directory: clients/phone-engine\n        run: cargo test --locked --workspace\n',
    'working-directory: clients/phone-engine\n        run: cargo test --locked --test live -- --ignored --test-threads=2',
  ],
  // The areas are computed by scripts/ci-areas.mjs (tested in ci-areas.test.mjs), which fails safe to everything.
  // fetch-depth: 0 gives it the base commit to diff against.
  changes: [
    'fetch-depth: 0',
    'node scripts/ci-areas.mjs',
    'EVENT_NAME: ${{ github.event_name }}',
    'BASE_SHA: ${{ github.event.pull_request.base.sha }}',
    ...[...AREAS, 'code'].map((area) => `${area}: \${{ steps.areas.outputs.${area} }}`),
  ],
  // The cheap docs gates, for every change.
  // Their unit tests and the real checks against the real files; check:ci reads the Go tree for the race and Postgres rules.
  docs: ['npm run test:docs-check', 'npm run test:brief-check', 'npm run test:copy-check', 'npm run check:docs', 'npm run check:brief', 'npm run check:copy', 'npm run check:docs-shots', 'npm run check:private-refs', 'npm run check:ci', 'npm run test:ci-check'],
  // server-release.yml publishes deploy/install.sh and deploy/install-bot.sh, so the server workflow runs their tests (and
  // shellcheck, which the runner image carries) and the Bot operation drift guard.
  // Desktop merge security review M2: internal/desktopauth/browser.js (go:embed) is generated from
  // internal/desktopauth/browser/*.ts, and a stale copy would ship passkey code its sources no longer have.
  // The profile-text tables step regenerates them against the pinned Unicode inputs; it and their cache need the text area.
  'server-scripts': [
    'npm run test:bot-ops-check', 'npm run check:bot-ops', 'npm run test:socket-routes-check', 'npm run check:socket-routes',
    'npm run test:install', 'bash deploy/install_bot_test.sh', 'npm run check:desktop-auth', 'npm run test:desktop-auth',
    'npm test -w @dilla/protocol-vectors',
    'name: vectors are up to date\n        run: |\n          npm run vectors\n          git diff --exit-code -- protocol/vectors\n          test -z "$(git status --porcelain -- protocol/vectors)"',
    "uses: actions/cache@<commit>\n        if: needs.changes.outputs.text != 'false'",
    "name: profile-text tables are current\n        if: needs.changes.outputs.text != 'false'\n        run: node scripts/gen-profile-text-tables.mjs --download --check \"$RUNNER_TEMP/ucd\"",
  ],
  // server-ok has no entry here: its steps are pinned whole (okStepProblems), the needs rule first.
  // The testkit artifact hand-off: rust-native builds and uploads it, go downloads it.
  'rust-native': [
    'cargo fmt --all --check',
    'cargo clippy --workspace --exclude dilla-desktop --exclude dilla-media --exclude dilla-call-session --exclude dilla-desktop-ui --exclude dilla-parity --exclude dilla-client --all-targets --all-features --locked -- -D warnings',
    'cargo test --workspace --exclude dilla-desktop --exclude dilla-media --exclude dilla-call-session --exclude dilla-desktop-ui --exclude dilla-parity --exclude dilla-client --all-features --locked',
    'cargo build -p dilla-testkit --release --locked',
    // The native release binaries must run on the consumers' ubuntu-24.04 (glibc 2.39).
    'bash scripts/check-glibc-max.sh 2.39 target/release/dilla-bot-core target/release/dilla-testkit',
    'name: dilla-testkit',
    'if-no-files-found: error',
    // The lint and test steps need the shared area; the build and upload run for any server or shared change (the Go and shared suites download it).
    "if: needs.changes.outputs.shared != 'false'\n        run: cargo fmt --all --check",
    "if: needs.changes.outputs.shared != 'false'\n        run: cargo clippy --workspace",
    "if: needs.changes.outputs.shared != 'false'\n        run: |\n          sudo prlimit --pid \"$$\" --memlock=268435456:268435456\n          cargo test --workspace",
  ],
  // Each entry must be a string the job carries and no other step of that job already contains.
  // `'dilla-core-wasi'` would be useless here: the cargo build line above already contains it, so the
  // artifact's `name:` would go unchecked. The three `with:` lines are named in full instead, which is
  // what makes step 9's argument — that `if-no-files-found: error` is what stops Plan B being handed
  // an empty directory — an enforced rule rather than prose.
  'rust-wasi': [
    'cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked',
    'actions/upload-artifact@<commit>',
    'name: dilla-core-wasi',
    'path: target/wasm32-wasip1/release/dilla_core_wasi.wasm',
    'if-no-files-found: error',
  ],
  vectors: [
    'npm run vectors',
    'git diff --exit-code -- protocol/vectors',
    'cargo run -p dilla-testkit --bin dilla-testkit --locked -- vectors',
  ],
  // Ruling M. The download lines are the hand-off from `rust-wasi`: without the download, or with it landing anywhere
  // but `internal/mlswasi/testdata`, the wazero tests skip themselves and the job is green having proved nothing. The
  // race-detector run needs cgo, so it must never be reduced to a plain `go test`; its shards are pinned by
  // assertGoShards.
  go: [
    'timeout-minutes: 30',
    'actions/download-artifact@<commit>',
    'path: internal/mlswasi/testdata',
    'name: dilla-core-wasi',
    goShardCommand('go'),
    'GORACE: halt_on_error=1',
  ],
  // The go job's once-only steps. `internal/deps` sits behind the `dillapins` tag precisely so no ordinary build pulls
  // the SFU in, which also means no other step in this workflow would notice the pinned LiveKit/wazero/sqlite graph
  // breaking.
  'go-checks': [
    'timeout-minutes: 20',
    'actions/download-artifact@<commit>',
    'path: internal/mlswasi/testdata',
    'name: dilla-core-wasi',
    'go mod verify',
    // Final-review fix wave (Minor 5): a failed or empty roots walk fails the step, never vets only `.`.
    'roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go vet $roots',
    'CGO_ENABLED=0 go build -tags dillapins ./internal/deps',
    "go test -race github.com/pion/turn/v5/internal/allocation -run '^TestAddPermissionPublishesInitializedTimer$' -count=20",
    // The releases channel's final review (M9): the test host's tagged seam tests run nowhere else.
    'go test -tags dilla_testhost ./cmd/dilla-testhost/...',
    NON_RACE_STEP,
    "CGO_ENABLED=0 go build -trimpath -ldflags='-s -w' ./cmd/dillad",
    // Without the variable the harness skips its real-dillad cases and still passes.
    'DILLA_TEST_DILLAD="$PWD/dillad" bash deploy/install_test.sh',
  ],
  // The one package the go job leaves out, with the wasi core it needs and a budget of its own.
  'go-ds': [
    'timeout-minutes: 50',
    'actions/download-artifact@<commit>',
    'name: dilla-core-wasi',
    'path: internal/mlswasi/testdata',
    goShardCommand('go-ds'),
  ],
  // The other package the go job leaves out, with the same wasi hand-off and a budget that leaves margin.
  'go-api': [
    'timeout-minutes: 50',
    'actions/download-artifact@<commit>',
    'name: dilla-core-wasi',
    'path: internal/mlswasi/testdata',
    goShardCommand('go-api'),
  ],
  // The harness job: both hand-offs, the binary, and a run that FAILS without it.
  'go-harness': [
    'timeout-minutes: 35',
    'actions/download-artifact@<commit>',
    'path: internal/mlswasi/testdata',
    'name: dilla-core-wasi',
    'name: dilla-testkit',
    'artifacts/dilla-testkit',
    goShardCommand('go-harness'),
    'DILLA_TESTKIT',
    // `DILLA_TESTKIT` above is a prefix of this one, so both are named: without the second, a
    // missing binary would skip every scenario test and the job would stay green.
    'DILLA_TESTKIT_REQUIRED',
  ],
  // modernc.org/sqlite carries one generated translation unit per GOOS/GOARCH, so the FTS5
  // assertion is only actually *executed* on arm64 by a native arm64 runner (deviation B9): moved to
  // ubuntu-latest this job would silently re-run what the `go` job already ran.
  'go-fts5-arm64': ['runs-on: ubuntu-24.04-arm', 'go test ./internal/store/sqlite/...'],
  // The five W2-W5 gates. Each entry is a string the job carries and no other step of that job
  // already contains, so a silently gutted job is caught.
  'go-lint': ['bash scripts/install-ci-tool.sh golangci-lint', 'roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && golangci-lint run $roots'],
  deny: ['bash scripts/install-ci-tool.sh cargo-deny', 'cargo deny --all-features check advisories bans licenses sources'],
  'go-vuln': [
    'roots=$(node scripts/go-shard.mjs roots) && test -n "$roots" && go run golang.org/x/vuln/cmd/govulncheck@v1.8.0 $roots',
    '-scan package -tags dillapins ./internal/deps',
  ],
  'go-sqlc': ['bash scripts/install-ci-tool.sh sqlc', 'sqlc diff', 'git diff --exit-code'],
  'go-postgres': [
    'postgres:18.6-alpine3.24',
    '--locale-provider=builtin --builtin-locale=C.UTF-8',
    // The step's env, and the helper built before it: goPostgresStepProblems.
    // I7 (fix wave): the packages with a Postgres leg, internal/ops's backup, restore and heal tests among them, and
    // of internal/api, internal/ds, internal/dillad, internal/auth and cmd/dillad every test that has one (the ones that
    // read DILLA_TEST_PG): the
    // go-postgres set of scripts/go-shard.mjs.
    goShardCommand('go-postgres'),
  ],
  // Task 26/C9: release verifies the downloaded client before embedding it.
  'go-release': ['CGO_ENABLED=0', 'if-no-files-found: error',
    // Bot v2 task 11: no shipped dillad is a dilla_unsafe_test build (the tag survives -trimpath in the build info).
    `test "$(go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -c 'build[[:space:]]CGO_ENABLED=0')" -eq 2`,
    'if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_unsafe_test; then echo "a dillad was built with the dilla_unsafe_test tag"; exit 1; fi',
    'if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_testhost; then echo "a dillad was built with the dilla_testhost tag"; exit 1; fi',
  ],
};

/**
 * The race-detector sets are module-wide on purpose: `go` is `./...` minus exactly internal/ds and internal/api, which
 * go-ds and go-api run, so every new internal/… package is picked up with zero workflow edits and the union of the
 * three is still the whole module. Narrowing a set is how a whole subsystem silently stops being tested, so the sets
 * are pinned here, and each sharded job must be a matrix of its set's shard count that hands the partitioner its set
 * and shard (its job name carries the shard). The partitioner fails a shard whose set is not covered exactly once.
 */
const EXPECTED_GO_SETS = {
  go: [{ pattern: './...', exclude: ['./internal/ds', './internal/api'] }],
  'go-api': [{ pattern: './internal/api/...' }],
  'go-ds': [{ pattern: './internal/ds/...' }],
  'go-harness': [{ pattern: './internal/testkit/...' }],
  'go-postgres': [
    { pattern: './internal/store/...' }, { pattern: './internal/ops/...' },
    { pattern: './internal/api/...', reads: POSTGRES_ENV }, { pattern: './internal/ds/...', reads: POSTGRES_ENV }, { pattern: './internal/dillad/...', reads: POSTGRES_ENV },
    { pattern: './internal/auth/...', reads: POSTGRES_ENV }, { pattern: './cmd/dillad/...', reads: POSTGRES_ENV },
  ],
};

export function assertGoShards(jobs, problems, sets = GO_SHARD_SETS, file = WORKFLOWS.server.file) {
  const names = Object.keys(sets).sort();
  if (JSON.stringify(names) !== JSON.stringify(Object.keys(EXPECTED_GO_SETS).sort())) {
    problems.push(`scripts/go-shard.mjs: the sharded sets must be exactly ${Object.keys(EXPECTED_GO_SETS).join(', ')}`);
  }
  for (const [set, packages] of Object.entries(EXPECTED_GO_SETS)) {
    if (JSON.stringify(sets[set]?.packages) !== JSON.stringify(packages)) {
      problems.push(`scripts/go-shard.mjs: the ${set} set must be exactly ${JSON.stringify(packages)}`);
    }
    if (!Number.isInteger(sets[set]?.shards) || sets[set].shards < 1) problems.push(`scripts/go-shard.mjs: the ${set} set needs a positive shard count`);
    const body = jobs[set];
    if (body === undefined || !Number.isInteger(sets[set]?.shards)) continue;
    if (!body.includes(goShardMatrix(set))) {
      problems.push(`${file}: job "${set}" must be a fail-fast matrix of exactly its ${sets[set].shards} shards (scripts/go-shard.mjs SETS): ${goShardMatrix(set).trim().replaceAll('\n', ' ')}`);
    }
    if (!body.split('\n').includes(`    name: ${set}-\${{ matrix.shard }}`)) problems.push(`${file}: job "${set}" must be named ${set}-\${{ matrix.shard }}`);
    const steps = jobSteps(body);
    const shardSteps = steps.filter((step) => step.some((line) => line.includes('scripts/go-shard.mjs')));
    if (shardSteps.length !== 1 || !shardSteps[0].some((line) => line === `run: ${goShardCommand(set)}`)) {
      problems.push(`${file}: job "${set}" must run its shard in exactly one step: ${goShardCommand(set)}`);
    } else if (shardSteps[0].some((line) => /^if:/.test(line))) {
      problems.push(`${file}: job "${set}"'s shard step must not be conditional`);
    }
    if (steps.some((step) => step.some((line) => /\bgo test\b/.test(line)))) {
      problems.push(`${file}: job "${set}" must run its tests through scripts/go-shard.mjs only (another go test step would run them twice or outside the union check)`);
    }
  }
}

/** Directories that hold no Go package of the module: dependencies, build output, dot-directories. */
const SKIP_DIRS = new Set(['node_modules', 'target', 'dist', 'testdata']);

/**
 * Every Go test the race detector skips: `{ pkg: './cmd/x', name: 'TestY' }` for each `if raceEnabled {`
 * in a *_test.go file under root, named by the Test function it sits in (null when it sits in none).
 */
export function raceGatedTests(root) {
  const found = [];
  const walk = (rel) => {
    for (const e of readdirSync(join(root, rel), { withFileTypes: true })) {
      if (e.isDirectory()) {
        if (!e.name.startsWith('.') && !SKIP_DIRS.has(e.name)) walk(rel === '' ? e.name : `${rel}/${e.name}`);
        continue;
      }
      if (!e.isFile() || !e.name.endsWith('_test.go')) continue;
      const text = readFileSync(join(root, rel, e.name), 'utf8');
      const gate = /^\s*if raceEnabled \{/gm;
      for (let m = gate.exec(text); m !== null; m = gate.exec(text)) {
        const funcs = [...text.slice(0, m.index).matchAll(/^func (\w+)\(/gm)];
        const name = funcs.at(-1)?.[1] ?? null;
        found.push({ pkg: `./${rel}`, name: name !== null && /^Test/.test(name) ? name : null, file: `${rel}/${e.name}` });
      }
    }
  };
  walk('');
  return found;
}

/** The Postgres server of the go-postgres job's own service, and the command of the API test that builds the Bot's helper. */
export const GO_POSTGRES_DSN = 'postgres://dilla:dilla@127.0.0.1:5432/dilla?sslmode=disable';
export const BOT_HELPER_BUILD = 'cargo build -p dilla-bot-core --bin dilla-bot-core';
/**
 * The go-postgres job's parsed steps. Its test step must carry POSTGRES_ENV in its own `env`: without it every Postgres
 * leg runs on SQLite alone or skips, and the job stays green (a text search of the job was met by a comment that named
 * the variable). And the Bot's helper is built before that step, always and by the test's own command, so that the build
 * inside the test, which has five minutes, finds it done.
 */
export function goPostgresStepProblems(job, file = WORKFLOWS.server.file) {
  const steps = Array.isArray(job?.steps) ? job.steps : [];
  const problems = [];
  const tests = steps.findIndex((step) => step?.run === goShardCommand('go-postgres'));
  if (steps[tests]?.env?.[POSTGRES_ENV] !== GO_POSTGRES_DSN) problems.push(`${file}: job "go-postgres"'s test step must set env ${POSTGRES_ENV}: ${GO_POSTGRES_DSN}; without it every Postgres leg runs on SQLite alone or skips, and the job stays green`);
  const build = steps.findIndex((step) => step?.run === BOT_HELPER_BUILD);
  if (build < 0 || build > tests || 'if' in steps[build] || 'continue-on-error' in steps[build] || 'working-directory' in steps[build]) {
    problems.push(`${file}: job "go-postgres" must run \`${BOT_HELPER_BUILD}\` in an unconditional step before its tests: one of them builds the Bot's helper under a five-minute limit`);
  }
  return problems;
}

/** The packages go-postgres takes by their Postgres legs only (EXPECTED_GO_SETS): 'internal/api' and the like. */
const POSTGRES_LEG_PACKAGES = EXPECTED_GO_SETS['go-postgres'].filter((entry) => entry.reads === POSTGRES_ENV).map((entry) => entry.pattern.replace(/^\.\//, '').replace(/\/\.\.\.$/, ''));

/**
 * go-postgres runs, of each of these packages, the tests that read POSTGRES_ENV, themselves or through the package's test
 * helpers (scripts/go-shard.mjs: testsReading). go-api, go-ds and go run them with no POSTGRES_ENV, so a Postgres leg
 * go-postgres does not run runs nowhere. The tests are found from the source and need no list; what the reading cannot
 * see is refused here, so that no leg drops out without a word:
 * - a test file that names the variable outside a function (a constant, a package variable): a test that reads it
 *   through that name is not found;
 * - a test file that names a function that reads it outside a function (`var engines = policyEngines`), or one whose
 *   `init` or `TestMain` reads it: a test behind that package state is not found either;
 * - a package where no test reads it any more (the helpers moved out of its test files): the set would run none of it.
 */
function assertPostgresLegsAreFound(root, problems, env = POSTGRES_ENV) {
  for (const pkg of POSTGRES_LEG_PACKAGES) assertPostgresLegsOf(pkg, root, problems, env);
}

function assertPostgresLegsOf(pkg, root, problems, env) {
  const dir = join(root, ...pkg.split('/'));
  let files;
  try {
    files = readdirSync(dir).filter((f) => f.endsWith('_test.go')).sort();
  } catch {
    return;
  }
  if (files.length === 0) return;
  const sources = files.map((f) => readFileSync(join(dir, f), 'utf8'));
  const named = (text) => text.split(`"${env}"`).length - 1;
  files.forEach((f, i) => {
    const code = goCode(sources[i], env);
    if (named(code) !== goFunctions(code).reduce((sum, fn) => sum + named(fn.code), 0)) {
      problems.push(`${pkg}/${f}: ${env} is named outside a function (a constant or a package variable). go-postgres finds a test with a Postgres leg by that name, as a string in the function that reads it (scripts/go-shard.mjs testsReading): a test reading it any other way would run its Postgres leg nowhere`);
    }
  });
  const readers = functionsReading(sources, env);
  files.forEach((f, i) => {
    const code = `${goCode(sources[i], env)}\n`;
    const fns = goFunctions(goCode(sources[i], env));
    const outside = fns.reduce((rest, fn) => rest.replace(fn.code, () => ''), code);
    for (const reader of readers) if (namesFunction(outside, reader)) problems.push(`${pkg}/${f}: ${reader.name}, which reads ${env}, is named outside a function (a package variable). go-postgres finds a test with a Postgres leg by the functions it names itself: call ${reader.name} in the test, or its Postgres leg runs nowhere`);
  });
  for (const reader of readers) if (!reader.method && ['init', 'TestMain'].includes(reader.name)) problems.push(`${pkg}: ${reader.name} reads ${env}. go-postgres finds a test with a Postgres leg by the functions it names itself, so a test that uses what ${reader.name} stored would run its Postgres leg nowhere: read it in a helper the test calls`);
  if (testsReading(sources, env).length === 0) {
    problems.push(`scripts/go-shard.mjs: no test of ${pkg} reads ${env} in the package's own test files, so go-postgres would run none of the package and every Postgres leg there would run nowhere`);
  }
}

/**
 * The `go-checks` job's non-race step (the `go test` without -race that names its tests with -run) runs the
 * package of every race-gated test and names each one exactly, and names no test that is not gated:
 * a renamed or deleted test leaves a -run alternative that matches nothing, which go test passes.
 */
function assertRaceGatedTestsRunWithoutRace(root, goJob, problems, file) {
  const gated = raceGatedTests(root);
  const line = goJob.split('\n').find((l) => /\bgo test\b/.test(l) && !/-race\b/.test(l) && / -run '/.test(l));
  if (line === undefined) {
    if (gated.length > 0) {
      problems.push(`${file}: job "go-checks" has no non-race "go test ... -run '...'" step for the ${gated.length} race-gated test(s)`);
    }
    return;
  }
  const pkgs = new Set(line.split(/\s+/).filter((w) => w.startsWith('./')));
  const names = new Set((/ -run '([^']*)'/.exec(line)?.[1] ?? '').split('|'));
  for (const g of gated) {
    if (g.name === null) {
      problems.push(`${g.file}: an "if raceEnabled {" gate outside a Test function; the non-race step cannot name it`);
      continue;
    }
    if (!pkgs.has(g.pkg)) problems.push(`${file}: job "go-checks"'s non-race step does not run ${g.pkg}, the package of race-gated ${g.name}`);
    if (!names.has(g.name)) problems.push(`${file}: job "go-checks"'s non-race step does not name race-gated ${g.name} (${g.pkg}) in -run`);
  }
  const known = new Set(gated.map((g) => g.name));
  for (const n of names) {
    if (!known.has(n)) problems.push(`${file}: job "go-checks"'s non-race step names ${n || '(empty)'}, which is no race-gated test`);
  }
}

/**
 * Every `actions/upload-artifact` step sets `if-no-files-found: error` (Global Constraints: CI is
 * fail-closed). The per-job REQUIRED_STEPS pin it for the jobs that exist today; this rule is the
 * one that covers a job added tomorrow. A step is its `- ` list item and every line indented deeper.
 */
function assertEveryUploadFailsOnNoFiles(text, problems, file) {
  const lines = text.split('\n');
  for (let i = 0; i < lines.length; i++) {
    if (!/uses:\s*actions\/upload-artifact@/.test(lines[i])) continue;
    // The step's own indent: the column of its `- ` marker, which may be on this line or above it.
    let start = i;
    while (start > 0 && !/^\s*- /.test(lines[start])) start--;
    const indent = /^(\s*)- /.exec(lines[start])?.[1].length ?? 0;
    let end = i + 1;
    while (end < lines.length && lines[end].trim() !== '' && !new RegExp(`^\\s{0,${indent}}\\S`).test(lines[end])) end++;
    const step = lines.slice(start, end).join('\n');
    if (!/if-no-files-found:\s*error/.test(step)) {
      problems.push(`${file}:${i + 1}: actions/upload-artifact without "if-no-files-found: error" — CI is fail-closed`);
    }
    // Failure evidence is uploaded only when it exists: a step that fails before writing any file would
    // otherwise add a second, misleading "No files were found" error to the real one.
    const condition = /^\s*(?:- )?if:\s*(failure\(\).*)$/m.exec(step)?.[1];
    if (condition !== undefined && !/&&\s*hashFiles\('[^']+'(?:,\s*'[^']+')*\)\s*!=\s*''\s*$/.test(condition)) {
      problems.push(`${file}:${i + 1}: failure-evidence actions/upload-artifact without a hashFiles(...) != '' guard — it would add a misleading "No files were found" error`);
    }
  }
}

/** A YAML anchor (&name), alias (*name) or merge key (<<:) outside a quoted glob. */
const YAML_INDIRECTION = /(?:^|[\s:[,{-])[&*][A-Za-z0-9_-]+(?=[\s,\]}]|$)|<<\s*:/;

/** The workflow may use no YAML anchor, alias or merge key: a line-based checker cannot see what they expand to. */
function assertNoYamlIndirection(text, problems, file) {
  text.split('\n').forEach((line, i) => {
    if (YAML_INDIRECTION.test(line)) problems.push(`${file}:${i + 1}: YAML anchors, aliases and merge keys are not allowed: the checker could not see what they expand to`);
  });
}

/** A job body's steps: each `      - ` item's lines, trimmed, its first line without the dash (`run: …`, `uses: …`).
 *  Comment lines are dropped, so no rule matched against steps is satisfied by a comment. */
export function jobSteps(body) {
  const steps = [];
  for (const line of body.split('\n')) {
    const t = line.trim();
    if (t === '' || t.startsWith('#')) continue;
    if (/^ {6}- \S/.test(line)) steps.push([t.slice(2)]);
    else if (steps.length > 0 && /^ {8,}\S/.test(line)) steps[steps.length - 1].push(t);
  }
  return steps;
}

/** The retried module download every Go job runs right after its Go (and, where present, Node) setup. */
const GO_MOD_DOWNLOAD_NAME = 'name: Download Go modules (retried only on known network errors)';
const GO_MOD_DOWNLOAD_RUN = "node scripts/retry-on.mjs --pattern 'proxy\\.golang\\.org[^\\n]*:\\s(50[0-4]|429)\\b|stream error|INTERNAL_ERROR|TLS handshake timeout|connection reset|i/o timeout' -- go mod download";

/** Every job with actions/setup-go downloads its modules through retry-on.mjs, once, after the Go and Node setup. */
export function checkGoModuleDownloads(jobs, problems, file) {
  for (const [name, body] of Object.entries(jobs)) {
    const steps = jobSteps(body);
    const go = steps.findIndex((step) => step[0].startsWith('uses: actions/setup-go@'));
    if (go < 0) continue;
    const node = steps.findIndex((step) => step[0].startsWith('uses: actions/setup-node@'));
    const downloads = steps.map((step, index) => (step[0] === GO_MOD_DOWNLOAD_NAME ? index : -1)).filter((index) => index >= 0);
    const firstGoUse = steps.findIndex((s) => s.some((line) => !line.startsWith('name:') && /\bgo\s+(?:build|test|vet|run|list)\b|\bgolangci-lint\b|go-shard\.mjs/.test(line)));
    const setupIf = steps[go].find((line) => line.startsWith('if:'));
    const step = steps[downloads[0]];
    const expected = [GO_MOD_DOWNLOAD_NAME, ...(setupIf === undefined ? [] : [setupIf]), `run: ${GO_MOD_DOWNLOAD_RUN}`];
    if (downloads.length !== 1 || step.join('\n') !== expected.join('\n') || downloads[0] <= go || downloads[0] <= node || (firstGoUse >= 0 && downloads[0] > firstGoUse)) {
      problems.push(`${file}: job "${name}" must run exactly one retried "go mod download" step (${GO_MOD_DOWNLOAD_RUN}) after its setup-go and setup-node steps and before the first Go build or test, with setup-go's condition`);
    }
  }
}

/** Splits the `jobs:` mapping into `{ name: body }` by two-space job keys. */
function splitJobs(text) {
  const lines = text.split('\n');
  const start = lines.findIndex((l) => l === 'jobs:');
  const jobs = {};
  if (start < 0) return jobs;
  let current = null;
  for (const line of lines.slice(start + 1)) {
    const key = /^ {2}([A-Za-z0-9_-]+):\s*$/.exec(line);
    if (key !== null) {
      current = key[1];
      jobs[current] = [];
      continue;
    }
    if (current !== null) jobs[current].push(line);
  }
  return Object.fromEntries(Object.entries(jobs).map(([k, v]) => [k, v.join('\n')]));
}

/** The ids the first attestation step of each release job has; the one fail-open line a release may carry sits under them. */
const ATTEST_IDS = ['attest', 'attest-mac', 'attest-win'];
/** The one fail-open line a release may carry: the first attestation step's `continue-on-error: true`, which the retry step
 * (if: its outcome is failure, no continue-on-error) backs up. attestationProblems pins both steps. */
function isFirstAttestation(lines, i) {
  const id = /^ {8}id: (attest[a-z-]*)$/.exec(lines[i - 1] ?? '')?.[1];
  return lines[i] === '        continue-on-error: true' && ATTEST_IDS.includes(id) && /^ {8}uses: actions\/attest-build-provenance@/.test(lines[i + 1] ?? '');
}

/** Sigstore's log answers a 500 now and then, so a release attests twice: the first step may fail, the wait and the retry run
 * only then, and the retry fails the job when it fails. `wanted` is the subject-path, one subject per line, of both steps. */
function attestationProblems(steps, wanted, id, what) {
  const attest = steps.filter((s) => typeof s?.uses === 'string' && s.uses.startsWith('actions/attest-build-provenance@'));
  const names = (step) => String(step?.with?.['subject-path'] ?? '').split('\n').map((x) => x.trim()).filter(Boolean);
  if (attest.length !== 2 || !attest.every((step) => drSame([...names(step)].sort(), [...wanted].sort()))) return [`${what} attests exactly the ${wanted.length === 5 ? 'five' : wanted.length} asset${wanted.length === 1 ? '' : 's'} (${wanted.join(', ')}), twice (the second is the retry)`];
  const [first, retry] = attest;
  if (first.id !== id || first['continue-on-error'] !== true) return [`${what}: the first attestation step has id: ${id} and continue-on-error: true (a Sigstore 500 gets one retry)`];
  const gate = `steps.${id}.outcome == 'failure'`;
  const wait = steps[steps.indexOf(first) + 1];
  const out = [];
  if (retry.if !== gate || Object.hasOwn(retry, 'continue-on-error') || retry.id !== undefined) out.push(`${what}: the attestation retry runs only if: ${gate}, and has no continue-on-error or id (a second failure fails the job)`);
  if (wait?.if !== gate || wait?.run !== 'sleep 120') out.push(`${what}: the step after the first attestation waits (run: sleep 120) only if: ${gate}`);
  return out;
}

function checkActionReference(line, file, number, problems) {
  // The line-oriented checker supports block-style steps only. GitHub also
  // accepts flow-style YAML, so refuse it explicitly instead of silently
  // skipping a `uses` value hidden inside `{ ... }`.
  if (/^\s*-\s*\{[^#\n]*\buses\s*:/.test(line)) {
    problems.push(`${file}:${number}: flow-style action steps are unsupported; use a block-style step`);
    return;
  }
  const match = /^\s*(?:-\s*)?uses:\s*(\S+)/.exec(line);
  if (!match) return;
  const action = match[1];
  // The one third-party action is the compiler cache of the Rust jobs (checkSccache keeps it to the CI workflows).
  if (!action.startsWith('actions/') && !action.startsWith(`${SCCACHE_ACTION}@`)) {
    problems.push(`${file}:${number}: ${action} is not a GitHub-owned action; use a reviewed local command`);
  }
}

/**
 * The majors of the two artifact actions, which hand files from one job to another and so must fit each other. upload v7
 * with download v8 is the pair that was looked at (gap-31 §4 item 2, NV-14; upload v7 with download v4 is the untested one
 * it avoids). It is the one place that holds a version of an action: a new major needs both release notes read first.
 */
export const ARTIFACT_MAJORS = { 'actions/upload-artifact': '7', 'actions/download-artifact': '8' };

/** Every string under a `uses` key of a parsed workflow or action: a step's action, or a job's reusable workflow. */
const usesIn = (value) => (Array.isArray(value) ? value.flatMap(usesIn)
  : value !== null && typeof value === 'object' ? Object.entries(value).flatMap(([key, held]) => (key === 'uses' && typeof held === 'string' ? [held] : usesIn(held))) : []);

/**
 * Every `uses:` of a workflow or action where the YAML has one, so a `run: |` text with such a line is a text: its value
 * (undefined for anything but a plain or quoted word) and the number of the line the value is on.
 */
function usesPlaces(text) {
  const places = [];
  // The open collections: a mapping's events are key, value, key, value, and `key` is the one whose value comes next.
  const open = [];
  for (const event of yaml.parseEvents(text, {})) {
    if (event.type === yaml.EVENT_POP) { open.pop(); continue; }
    const scalar = event.type === yaml.EVENT_SCALAR ? yaml.getScalarValue(text, event) : undefined;
    const parent = open.at(-1);
    if (parent?.mapping && !Object.hasOwn(parent, 'key')) parent.key = scalar;
    else if (parent?.mapping) {
      if (parent.key === 'uses') places.push({ uses: scalar, line: text.slice(0, event.valueStart ?? event.start ?? event.anchorStart).split('\n').length });
      delete parent.key;
    }
    if ([yaml.EVENT_DOCUMENT, yaml.EVENT_SEQUENCE, yaml.EVENT_MAPPING].includes(event.type)) open.push({ mapping: event.type === yaml.EVENT_MAPPING });
  }
  return places;
}

/**
 * How actions are pinned, over every workflow and composite action (each YAML file under .github): a `uses:` names a full
 * 40-digit commit with its version behind it (`# v7`, `# v7.0.2`), and one action has one commit everywhere, so an
 * update that misses a place is reported. One repository is one action: actions/cache and actions/cache/restore are the
 * same code. That the commit is the version's is not checked here (it needs the network): the reader of the update's pull
 * request looks at it.
 *
 * One exemption: a local action or workflow (`./…`) is a file of the same commit, so there is nothing to pin. Keep one
 * under .github, or this check does not read the actions it uses.
 */
export function checkActionPins(root) {
  const problems = [];
  const dir = join(root, '.github');
  let files = [];
  try { files = readdirSync(dir, { recursive: true }).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return ['.github: missing']; }
  /** repository -> commit -> file -> the first line that pins it there. */
  const commits = new Map();
  for (const path of files) {
    const file = path.replaceAll('\\', '/').replace(/^workflows\//, '');
    const text = readFileSync(join(dir, path), 'utf8');
    let doc, places;
    try { doc = yaml.load(text); places = usesPlaces(text); } catch (error) { problems.push(`${file}: invalid YAML (${error.message.split('\n')[0]})`); continue; }
    const lines = text.split('\n');
    for (const { uses, line } of places) {
      const at = `${file}:${line}`;
      // The version is a comment, which only the line has. Flow style, a quoted key and a folded value are refused, not guessed at.
      const [, written, rest] = /^\s*(?:-\s+)?uses:\s+(\S+)(.*)$/.exec(lines[line - 1]) ?? [];
      if (uses === undefined || written !== uses) {
        problems.push(`${at}: "uses: ${uses ?? '…'}" is written in a way this check cannot read; write it on a line of its own, as uses: owner/action@<commit> # v1.2.3`);
        continue;
      }
      if (uses.startsWith('./')) continue;
      const [, action, commit] = /^([\w.-]+\/[\w./-]+)@([0-9a-f]{40})$/.exec(uses) ?? [];
      if (action === undefined) {
        problems.push(`${at}: ${uses} must be pinned to a full 40-digit commit, with its version behind it (uses: owner/action@<commit> # v1.2.3): a tag or a branch can move`);
        continue;
      }
      const major = /^ # v(\d+)(?:\.\d+)*$/.exec(rest)?.[1];
      if (major === undefined) problems.push(`${at}: ${action} must name its version behind the commit (uses: ${action}@<commit> # v1.2.3), or nobody can tell what is pinned`);
      else if (Object.hasOwn(ARTIFACT_MAJORS, action) && major !== ARTIFACT_MAJORS[action]) {
        problems.push(`${at}: ${action} is at v${major}, but ${Object.entries(ARTIFACT_MAJORS).map(([name, v]) => `${name} v${v}`).join(' with ')} is the pair that was tried: read both actions' release notes, then change ARTIFACT_MAJORS (scripts/check-ci-workflow.mjs)`);
      }
      const repository = action.split('/').slice(0, 2).join('/');
      if (!commits.has(repository)) commits.set(repository, new Map());
      const pinned = commits.get(repository);
      if (!pinned.has(commit)) pinned.set(commit, new Map());
      if (!pinned.get(commit).has(file)) pinned.get(commit).set(file, line);
    }
    if (usesIn(doc).length > places.length) problems.push(`${file}: a "uses:" is repeated by a YAML alias; write each step out, so its line says what it runs`);
  }
  for (const [repository, pinned] of commits) {
    if (pinned.size < 2) continue;
    const list = [...pinned].map(([commit, at]) => `${commit} (${[...at].map(([file, line]) => `${file}:${line}`).join(', ')})`).join(' and ');
    problems.push(`${repository} is pinned to ${pinned.size} commits: ${list}; one action has one commit everywhere: write the newer commit and its version in every place, in the same change (grep -rn '${repository}' .github)`);
  }
  return problems;
}

/**
 * A CI workflow (server.yml, mobile.yml) against its own job list, gates, watchdog barrier and ok
 * check; mobile.yml has no watchdog and so no barrier. Each runs on every pull request and push to main, never filtered at the trigger, so a required check always
 * reports.
 */
function checkCiWorkflow(root, workflow) {
  const file = fileOf(workflow);
  const { name: workflowName, ok, always } = WORKFLOWS[workflow];
  const barrier = `${workflow}-work-complete`;
  let text;
  try { text = readFileSync(join(root, '.github', 'workflows', file), 'utf8'); } catch { return [`${file}: missing`]; }
  const problems = [];
  const gates = JOB_GATES[workflow];
  const requiredJobs = REQUIRED_JOBS[workflow];
  // By the table, not by the file: a server.yml that lost its watcher must still fail.
  const watched = requiredJobs.includes('ci-watchdog');

  // The release gates and ci-rerun-starved.yml find this workflow by name; a paths filter would leave its required
  // check unreported on a pull request it skips.
  let doc = null;
  try { doc = yaml.load(text); } catch (error) { problems.push(`${file}: invalid YAML (${error.message.split('\n')[0]})`); }
  if (doc !== null && doc?.name !== workflowName) problems.push(`${file}: the workflow must be named "${workflowName}" (the release gates and ci-rerun-starved.yml read it)`);
  // A workflow WORKFLOWS marks `nightly` also runs on a schedule (every area on, see scripts/ci-areas.mjs);
  // server.yml has none.
  const { nightly } = WORKFLOWS[workflow];
  const triggers = { push: { branches: ['main'] }, pull_request: null, ...(nightly ? { schedule: [{ cron: NIGHTLY_CRON }] } : {}) };
  if (doc !== null && !drSame(doc?.on, triggers)) {
    problems.push(`${file}: must trigger on every pull_request and every push to main${nightly ? `, and nightly on schedule cron '${NIGHTLY_CRON}'` : ''}, with no paths or other filter at the trigger (area skipping is the changes job's)`);
  }

  let currentJob = null;
  const workflowLines = text.split('\n');
  workflowLines.forEach((line, i) => {
    checkActionReference(line, file, i + 1, problems);
    const jobKey = /^ {2}([A-Za-z0-9_-]+):\s*$/.exec(line);
    if (jobKey !== null) currentJob = jobKey[1];
    for (const { re, what } of FORBIDDEN) {
      // Only the final gate and its no-op DAG barrier may run regardless of dependency results.
      if (what === 'if: always()' && [ok, barrier].includes(currentJob) && line === '    if: always()') continue;
      // The sccache statistics step (CI speed plan, Task 3) reports on a failed build too; it is this exact step and nothing else.
      if (what === 'if: always()' && line === '        if: always()' && workflowLines[i + 1] === '        run: sccache --show-stats') continue;
      if (re.test(line)) problems.push(`${file}:${i + 1}: forbidden "${what}" — CI is fail-closed (R22)`);
    }
    // v0.1.0-web3.1: only server-release.yml stamps a version; a ci build is 0.0.0-dev, so it is never mistaken for a release.
    // A quoted symbol (-X 'main.Version=…', -X "main.Version=…") and the -X= spelling stamp it all the same.
    if (/-X[\s=]*['"]?main\.Version/.test(line)) problems.push(`${file}:${i + 1}: stamps main.Version; ci builds keep 0.0.0-dev (server-release.yml stamps the tag)`);
  });

  problems.push(...otherConcurrencyProblems(doc, file));
  if (doc !== null && !drSame(doc?.concurrency?.['cancel-in-progress'], CANCEL_IN_PROGRESS)) problems.push(`${file}: ${CANCEL_RULE}`);
  if (doc !== null && doc?.concurrency?.group !== '${{ github.workflow }}-${{ github.event_name }}-${{ github.ref }}') {
    problems.push(`${file}: concurrency group must be workflow/event/ref so newer commits cancel obsolete runs for the same pull request, and a scheduled run and a push to main never cancel each other`);
  }
  if (!/^permissions:\n {2}contents: read$/m.test(text)) {
    problems.push(`${file}: the workflow-level token must be read-only (permissions: contents: read)`);
  }
  // gap-29 §4 ii: a workflow-level RUSTFLAGS overrides every target.*.rustflags outright.
  if (/^\s{2}RUSTFLAGS:/m.test(text)) {
    problems.push(`${file}: workflow-level RUSTFLAGS overrides .cargo/config.toml — use cargo clippy -- -D warnings`);
  }
  if (!/^\s{2}CARGO_TERM_COLOR: always$/m.test(text)) {
    problems.push(`${file}: missing env CARGO_TERM_COLOR: always`);
  }

  const jobs = splitJobs(text);
  if ('ci-watchdog' in jobs) {
    const body = jobs['ci-watchdog'];
    const required = [
      watchdogIf(workflow),
      '    timeout-minutes: 90',
      '    permissions:\n      contents: read\n      actions: write',
      '          persist-credentials: false',
      '      - run: python3 scripts/ci-watchdog.py\n        env:\n          GH_TOKEN: ${{ github.token }}',
      `          CI_COMPLETION_JOBS: ${completionJobs(workflow)}`,
    ];
    const permissions = /^    permissions:\n((?:      [^\n]+\n)+)/m.exec(body)?.[1];
    const steps = jobSteps(unpinned(body));
    const expectedSteps = [
      ['uses: actions/checkout@<commit>', 'with:', 'persist-credentials: false'],
      ['run: python3 scripts/ci-watchdog.py', 'env:', 'GH_TOKEN: ${{ github.token }}', `CI_COMPLETION_JOBS: ${completionJobs(workflow)}`],
    ];
    if (required.some(value => !body.includes(value)) || /^    (?:needs|name):/m.test(body) || namesSecret(body) ||
        permissions !== '      contents: read\n      actions: write\n' || JSON.stringify(steps) !== JSON.stringify(expectedSteps)) {
      problems.push(`${file}: unsafe watchdog: require an independent, bounded, same-repository watcher with only its job token and credential-free checkout`);
    }
  }
  for (const name of requiredJobs) {
    if (!(name in jobs)) {
      problems.push(`${file}: missing job "${name}"`);
      continue;
    }
    for (const step of REQUIRED_STEPS[name] ?? []) {
      // Whole command: `npm run check:docs` is not met by `npm run check:docs-shots`.
      const found = [...unpinned(jobs[name]).matchAll(new RegExp(step.replace(/[.*+?^${}()|[\]\\]/g, '\\$&') + (step.startsWith('npm run ') ? '(?![\\w:-])' : ''), 'g'))].length > 0;
      if (!found) problems.push(`${file}: job "${name}" is missing: ${step}`);
    }
  }
  // Each workflow holds its own jobs only: a job of the other one here would run twice, or gate the wrong release.
  for (const name of Object.keys(jobs)) {
    if (!requiredJobs.includes(name)) problems.push(`${file}: job "${name}" does not belong to the ${workflowName} workflow (REQUIRED_JOBS.${workflow})`);
  }
  if (doc?.jobs?.['go-postgres']) problems.push(...goPostgresStepProblems(doc.jobs['go-postgres'], file));
  checkGoModuleDownloads(jobs, problems, file);

  // Every test/build job needs `changes` and carries its gate, or it would run on a docs-only pull
  // request (or, with a wrong condition, be skipped on code).
  for (const [name, body] of Object.entries(jobs)) {
    const needs = /^ {4}needs:\s*\[([^\]]*)\]\s*$/m.exec(body);
    const needList = needs === null ? [] : needs[1].split(',').map((s) => s.trim());
    if (name === barrier) {
      const real = Object.keys(jobs).filter(other => ![ok, 'ci-watchdog', barrier].includes(other));
      if (needList.length !== real.length || real.some(other => !needList.includes(other)) ||
          !body.split('\n').includes('    if: always()') ||
          !body.includes('    timeout-minutes: 2') ||
          jobSteps(body).length !== 1 || !body.includes('      - run: echo "All CI work reached a terminal result"')) {
        problems.push(`${file}: completion barrier must wait for every real job, exclude the watcher/final gate, and perform only its bounded no-op`);
      }
      continue;
    }
    if (name === ok) {
      const others = Object.keys(jobs).filter(other => other !== ok);
      if (needList.length !== others.length || new Set(needList).size !== others.length || needList.some(other => !others.includes(other))) {
        problems.push(`${file}: job "${ok}" must list every other job of its workflow exactly once in its needs:`);
      }
      if (!body.split('\n').includes('    if: always()')) problems.push(`${file}: job "${ok}" must carry the job-level if: always(), or it is skipped when a job fails`);
      if (watched && !body.includes("      - if: needs.ci-watchdog.result == 'skipped' && (github.event_name != 'pull_request' || github.event.pull_request.head.repo.full_name == github.repository)\n        run: exit 1")) {
        problems.push(`${file}: job "${ok}" may accept a skipped watcher only for fork pull requests`);
      }
      if (doc !== null) problems.push(...okStepProblems(doc?.jobs?.[ok], ok, file, watched ? [OK_WATCHDOG_STEP] : []));
      for (const other of Object.keys(jobs)) {
        if (other !== ok && !needList.includes(other)) problems.push(`${file}: job "${ok}" must list "${other}" in its needs:`);
      }
      continue;
    }
    if (always.includes(name)) {
      if (name === 'docs' && (needList.includes('changes') || /^ {4}if:/m.test(body))) problems.push(`${file}: job "${name}" must run for every change: no needs: changes, no job-level if:`);
      continue;
    }
    if (!(name in gates)) {
      problems.push(`${file}: job "${name}" has no gate in JOB_GATES.${workflow} (scripts/ci-areas.mjs)`);
      continue;
    }
    if (!needList.includes('changes')) problems.push(`${file}: job "${name}" must list "changes" in its needs:`);
    if (!body.split('\n').includes(`    if: ${gateExpression(workflow, name)}`)) problems.push(`${file}: job "${name}" must carry the job-level if: ${gateExpression(workflow, name)}`);
    // A job whose needs are skipped is skipped too, so its gate may not be true where a needed job's is false.
    for (const need of needList) {
      if (!(need in gates)) continue;
      if (reachableOutputs().some((outputs) => jobRuns(workflow, name, outputs) && !jobRuns(workflow, need, outputs))) {
        problems.push(`${file}: job "${name}" can run while the job it needs, "${need}", is skipped`);
      }
    }
  }

  // The Go shard sets and the Postgres legs are the server workflow's, so only it reports on them.
  if (workflow === 'server') {
    assertGoShards(jobs, problems, GO_SHARD_SETS, file);
    assertPostgresLegsAreFound(root, problems);
  }
  assertEveryUploadFailsOnNoFiles(text, problems, file);
  assertNoYamlIndirection(text, problems, file);

  // Ruling T4-b narrows desktop-gpui's main push only: server.yml's main push runs every area (Jonas, 2026-11-18), and
  // the server release gate counts those runs as full ones.
  if (/PUSH_BASE_SHA|ci-push-base/.test(text)) problems.push(`${file}: narrows its main push (PUSH_BASE_SHA, ci-push-base.mjs); only desktop-gpui.yml does, the server push runs every area`);
  // Jonas, 2026-10-21: no container image is built or published; deploy/install.sh is the one install.
  if (/docker\/|ghcr\.io|packages: write|build-ci-image|\bimage:\s*\$\{\{/.test(text)) problems.push(`${file}: builds or pushes a container image; the container image was dropped, deploy/install.sh is the one install`);

  // Plan B task 8 owns the `go` job; this plan owns `rust-wasi`. `actions/download-artifact`
  // fetches from the same workflow run, so GitHub schedules `go` after `rust-wasi` only if a `needs:`
  // says so, and whichever plan lands second has to add the edge. Nobody owned that rule, so it lives
  // here. The job is required above; the guard keeps this block from piling a second, confusing
  // complaint on top of the plain "missing job" one.
  for (const job of ['go', 'go-checks']) {
    if (!(job in jobs)) continue;
    if (!/^\s*needs:.*rust-wasi/m.test(jobs[job])) {
      problems.push(`${file}: job "${job}" downloads the rust-wasi artifact but has no "needs: rust-wasi"`);
    }
  }
  // The go job has no testkit binary, so requiring one there fails every run.
  if ('go' in jobs && jobs.go.includes('DILLA_TESTKIT_REQUIRED')) {
    problems.push(`${file}: job "go" requires the testkit but does not download it; the harness is go-harness's`);
  }
  if ('go-checks' in jobs) assertRaceGatedTestsRunWithoutRace(root, jobs['go-checks'], problems, file);

  if ('go-ds' in jobs && !/^\s*needs:.*rust-wasi/m.test(jobs['go-ds'])) {
    problems.push(`${file}: job "go-ds" downloads the rust-wasi artifact but has no "needs: rust-wasi"`);
  }

  if ('go-api' in jobs && !/^\s*needs:.*rust-wasi/m.test(jobs['go-api'])) {
    problems.push(`${file}: job "go-api" downloads the rust-wasi artifact but has no "needs: rust-wasi"`);
  }

  if ('go-harness' in jobs) {
    const harness = jobs['go-harness'];
    if (!/^\s*needs:.*rust-wasi/m.test(harness)) {
      problems.push(`${file}: job "go-harness" downloads the rust-wasi artifact but has no "needs: rust-wasi"`);
    }
    // The testkit binary is built by `rust-native` and downloaded by `go-harness`; without the
    // edge the download finds nothing in the run and the job is red on every push.
    if (!/^\s*needs:.*rust-native/m.test(harness)) {
      problems.push(`${file}: job "go-harness" downloads the rust-native testkit artifact but has no "needs: rust-native"`);
    }
  }

  return problems;
}

export const checkServerWorkflow = (root) => checkCiWorkflow(root, 'server');
export const checkMobileWorkflow = (root) => checkCiWorkflow(root, 'mobile');

/**
 * The server release workflow (install-release, 2026-10-14; server-release.yml since the release split): a server tag
 * (server-v from 0.2.0 on, v below it) builds the assets deploy/install.sh downloads and checks. It builds what it ships, so it is held to the CI workflows' rules for the same jobs (fail-closed lines, the
 * clang 23 pin, the size profile), and it uses only actions server.yml uses (at the same commits: checkActionPins). It
 * builds and pushes no container image: the release is the native install's (Jonas, 2026-10-14).
 */
export const RELEASE_JOBS = ['tag', 'rust-wasi', 'bot-release', 'go-release', 'release'];
/** The release split: a server release starts no other workflow (the releases feed re-signs on its own completion). */
const STARTS_A_WORKFLOW = /\bgh\s+workflow\s+run\b|\/dispatches\b/;
/** The only actions server-release.yml may use, each pinned to a commit: no action that could start a workflow. */
const SERVER_RELEASE_ACTIONS = /^actions\/(?:checkout|upload-artifact|download-artifact|setup-[a-z]+)@[0-9a-f]{40}$/;
/** The one other action, in the release job alone: it signs which workflow and commit built each asset. */
const ATTEST_ACTION = /^actions\/attest-build-provenance@[0-9a-f]{40}$/;
/** The release job's token, exactly: it creates the release and signs the attestations. No other job may do either. */
const SERVER_RELEASE_PERMISSIONS = { contents: 'write', 'id-token': 'write', attestations: 'write' };
/** A permissions block granting actions: write (write-all included). */
const writesActions = (permissions) => permissions === 'write-all' || (permissions !== null && typeof permissions === 'object' && permissions.actions === 'write');
/** The dry run (version 0.0.0-dryrun.<n>) creates its release as a draft: the one --draft the workflow may hold. */
export const RELEASE_DRY_RUN_DRAFT = 'if [ "$DRY_RUN" = true ]; then flags="$flags --draft"; fi';
export const RELEASE_ASSETS = ['dillad-linux-amd64', 'dillad-linux-arm64', 'dillabot-linux-amd64', 'dillabot-linux-arm64', 'dilla-bot-core-linux-amd64', 'dilla-bot-core-linux-arm64', 'dilla_core_wasi.wasm', 'install.sh', 'install-bot.sh'];
const RELEASE_STEPS = {
  tag: [
    'test "$GITHUB_REF" = "refs/tags/$tag"',
    'INPUT_TAG: ${{ inputs.tag }}',
    // The release split: server-v from 0.2.0 on, v below it (internal/releasefeed ServerTag), the version the tag without
    // whichever prefix it has, and a prerelease exactly when the version (never the tag: server-v holds a "-") does.
    'server-v[0-9]*) version="${tag#server-v}" ;;',
    'v[0-9]*) version="${tag#v}" ;;',
    '[[ "$version" =~ ^(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)(-[0-9A-Za-z-]+(\\.[0-9A-Za-z-]+)*)?$ ]]',
    'if [ "${BASH_REMATCH[1]}" = 0 ] && [ "${BASH_REMATCH[2]}" -lt 2 ]; then want="v$version"; else want="server-v$version"; fi',
    'test "$tag" = "$want"',
    'case "$version" in',
    '*-*) prerelease=true ;;',
    'if [[ "$version" =~ ^0\\.0\\.0-dryrun\\.(0|[1-9][0-9]*)$ ]]; then dry_run=true; fi',
    'echo "dry_run=$dry_run" >> "$GITHUB_OUTPUT"',
    // Only a commit on main, which the CI workflows have gated, is released (review M6).
    'git merge-base --is-ancestor "$GITHUB_SHA" origin/main',
    // The server release gates on its own workflow: a green server run on the tagged commit's tree (CI speed, Task 5).
    "name: The tagged commit's tree has a green server run",
    'TAG_SHA: ${{ github.sha }}',
    'run: node scripts/server-release-gate.mjs "$TAG_SHA"',
    // v0.1.0-web3.1: the version go-release stamps into dillad is the validated tag without its prefix.
    'echo "version=$version" >> "$GITHUB_OUTPUT"',
  ],
  'rust-wasi': REQUIRED_STEPS['rust-wasi'],
  'bot-release': [
    'name: dilla-core-wasi',
    'path: internal/mlswasi/testdata',
    'cargo test -p dilla-bot-core --locked',
    'cargo build -p dilla-bot-core --release --locked',
    'go test ./internal/bot/... ./cmd/dillabot',
    'GOOS=linux GOARCH=${{ matrix.arch }} go build -trimpath -ldflags="-s -w -X main.Version=${VERSION}" -o dist/dillabot-linux-${{ matrix.arch }} ./cmd/dillabot',
    'test "$(dist/dillabot-linux-${{ matrix.arch }} version)" = "dillabot $VERSION"',
    // Bot v2 task 18: the shipped Bot binary is read back and must not be a dilla_testhost (fixture music) build.
    "go version -m dist/dillabot-linux-${{ matrix.arch }} | grep -q 'build[[:space:]]CGO_ENABLED=0'",
    'if go version -m dist/dillabot-linux-${{ matrix.arch }} | grep -q dilla_testhost; then echo "a dillabot was built with the dilla_testhost tag"; exit 1; fi',
    'install -m 0755 target/release/dilla-bot-core dist/dilla-bot-core-linux-${{ matrix.arch }}',
    'name: dilla-bot-${{ matrix.arch }}',
    'if-no-files-found: error',
  ],
  'go-release': [
    // v0.1.0-web3.1: the tag job's version is stamped into main.Version, and the stamp is checked on both binaries.
    'CGO_ENABLED=0 GOOS=linux GOARCH=amd64 go build -trimpath -ldflags="-s -w -X main.Version=${VERSION}" -o dist/dillad-linux-amd64 ./cmd/dillad',
    'CGO_ENABLED=0 GOOS=linux GOARCH=arm64 go build -trimpath -ldflags="-s -w -X main.Version=${VERSION}" -o dist/dillad-linux-arm64 ./cmd/dillad',
    `test "$(dist/dillad-linux-amd64 version | cut -d' ' -f1-2)" = "dillad $VERSION"`,
    'grep -qaF -- "$VERSION" dist/dillad-linux-arm64',
    // Bot v2 task 11: no released dillad is a dilla_unsafe_test build (the tag survives -trimpath in the build info).
    `test "$(go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -c 'build[[:space:]]CGO_ENABLED=0')" -eq 2`,
    'if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_unsafe_test; then echo "a dillad was built with the dilla_unsafe_test tag"; exit 1; fi',
    'if go version -m dist/dillad-linux-amd64 dist/dillad-linux-arm64 | grep -q dilla_testhost; then echo "a dillad was built with the dilla_testhost tag"; exit 1; fi',
    'name: dillad-binaries',
  ],
  release: [
    'cp deploy/install.sh release/install.sh',
    'cp deploy/install-bot.sh release/install-bot.sh',
    'pattern: dilla-bot-*',
    'merge-multiple: true',
    // install.sh downloads from the tag stamped into it (review I1): no "latest", which a prerelease never is.
    `sed -i "s/^DILLA_RELEASE_TAG=\\"\\"$/DILLA_RELEASE_TAG=\\"$TAG\\"/" release/install.sh`,
    'test "$(grep -c "^DILLA_RELEASE_TAG=\\"$TAG\\"$" release/install.sh)" -eq 1',
    `sed -i "s/^DILLA_BOT_RELEASE_TAG=\\"\\"$/DILLA_BOT_RELEASE_TAG=\\"$TAG\\"/" release/install-bot.sh`,
    'test "$(grep -c "^DILLA_BOT_RELEASE_TAG=\\"$TAG\\"$" release/install-bot.sh)" -eq 1',
    'gh release view "$TAG"',
    // Task 8 (polish 3): the byte-identity section is generated from the previous release's SHA256SUMS, fail closed.
    'node-version-file: .nvmrc',
    'node scripts/server-release-notes.mjs check',
    'node scripts/check-release-notes.mjs',
    'gh release list --exclude-drafts --limit "$LIMIT" --json tagName,isDraft,publishedAt',
    'node scripts/server-release-notes.mjs previous --tag "$TAG" --limit "$LIMIT"',
    'gh release download "$PREV" --pattern SHA256SUMS --dir "$RUNNER_TEMP/prev"',
    'for notes_file in "docs/releases/server/$VERSION.md" "docs/deploy/releases/$TAG.md"; do',
    'if [ -f "$notes_file" ]; then args+=(--notes "$notes_file"); break; fi',
    'node scripts/server-release-notes.mjs section "${args[@]}"',
    'if [ -f "docs/releases/server/$VERSION.md" ] || [ -f "docs/deploy/releases/$TAG.md" ]; then notes=(--notes-file "$RUNNER_TEMP/notes.md"); fi',
    'notes=(--generate-notes --notes-file "$RUNNER_TEMP/notes.md")',
    'notes=(--notes-file "$RUNNER_TEMP/notes.md")',
    `sha256sum ${RELEASE_ASSETS.join(' ')} > SHA256SUMS`,
    'sha256sum -c --strict SHA256SUMS',
    // Published in one step, after every asset and SHA256SUMS exist (releases are immutable); checkReleaseWorkflow refuses a draft.
    'gh release create "$TAG" --verify-tag',
    'flags="--prerelease"',
    'DRY_RUN: ${{ needs.tag.outputs.dry_run }}',
    RELEASE_DRY_RUN_DRAFT,
    `${RELEASE_ASSETS.map((a) => `release/${a}`).join(' ')} release/SHA256SUMS`,
  ],
};
const RELEASE_VERSION_ENV = 'VERSION: ${{ needs.tag.outputs.version }}';
const RELEASE_NEEDS = { 'rust-wasi': ['tag'], 'bot-release': ['tag', 'rust-wasi'], 'go-release': ['tag'], release: ['tag', 'go-release', 'rust-wasi', 'bot-release'] };

export function checkReleaseWorkflow(root) {
  const file = 'server-release.yml';
  const text = readFileSync(join(root, '.github', 'workflows', file), 'utf8');
  const read = (other) => { try { return readFileSync(join(root, '.github', 'workflows', other), 'utf8'); } catch { return ''; } };
  const [ci, desktop] = [WORKFLOWS.server.file, 'desktop-release.yml'].map(read);
  const usedIn = (workflow, action) => new RegExp(`uses:\\s*${action.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}(?:\\s|$)`, 'm').test(workflow);
  const problems = [];
  const lines = text.split('\n');
  checkGoModuleDownloads(splitJobs(text), problems, file);

  lines.forEach((line, i) => {
    checkActionReference(line, file, i + 1, problems);
    for (const { re, what } of FORBIDDEN) {
      if (re.test(line) && !isFirstAttestation(lines, i)) problems.push(`${file}:${i + 1}: forbidden "${what}" — a release is fail-closed (R22)`);
    }
    const uses = /^\s*(?:- )?uses:\s*(\S+)/.exec(line);
    if (uses?.[1].startsWith('actions/attest-build-provenance@')) {
      if (!usedIn(desktop, uses[1])) problems.push(`${file}:${i + 1}: ${uses[1]} is not the pin desktop-release.yml uses`);
    } else if (uses) {
      const [, action] = /uses:\s*(\S+)/.exec(unpinned(line));
      if (!usedIn(unpinned(ci), action)) problems.push(`${file}:${i + 1}: ${action} is not an action server.yml uses; use its actions, pinned to a commit as they are there`);
    }
  });
  if (!/^ {2}push:\n {4}tags: \['v\*', 'server-v\*'\]$/m.test(text)) problems.push(`${file}: must run on a push of tags 'v*' and 'server-v*'`);
  if (!/^ {2}workflow_dispatch:\n {4}inputs:\n {6}tag:$/m.test(text)) problems.push(`${file}: must offer workflow_dispatch with a tag input`);
  if (!/^permissions:\n {2}contents: read$/m.test(text)) problems.push(`${file}: the workflow-level token must be read-only (permissions: contents: read)`);
  if (/docker\/|ghcr\.io|packages: write/.test(text)) problems.push(`${file}: builds or pushes a container image; the release carries only the native assets`);
  // A tag run can restore a cache a branch run wrote, and the release embeds what it builds (review M7).
  lines.forEach((line, i) => {
    if (/^\s*cache:\s*(?!false\s*$)\S/.test(line)
      || /uses:\s*Swatinem\/rust-cache@/.test(line)
      || /uses:\s*actions\/cache(?:\/[^@\s]+)?@/.test(line)) {
      problems.push(`${file}:${i + 1}: a build cache in the release workflow; release builds start clean`);
    }
  });
  for (const m of text.matchAll(/uses: actions\/setup-go@[^\n]+\n((?: {8,}\S.*\n)*)/g)) {
    if (!/^ {10}cache: false$/m.test(m[1])) problems.push(`${file}: actions/setup-go caches by default; set cache: false in the release workflow`);
  }

  const jobs = splitJobs(text);
  for (const name of RELEASE_JOBS) {
    if (!(name in jobs)) {
      problems.push(`${file}: missing job "${name}"`);
      continue;
    }
    for (const step of RELEASE_STEPS[name] ?? []) {
      if (!jobSteps(unpinned(jobs[name])).some((s) => s.some((l) => l.includes(step)))) problems.push(`${file}: job "${name}" is missing: ${step}`);
    }
    for (const need of RELEASE_NEEDS[name] ?? []) {
      if (!new RegExp(`^\\s*needs:.*(?<![\\w-])${need}(?![\\w-])`, 'm').test(jobs[name])) {
        problems.push(`${file}: job "${name}" must list "${need}" in its needs:`);
      }
    }
  }
  if ('release' in jobs && !/^ {4}permissions:\n {6}contents: write$/m.test(jobs.release)) {
    problems.push(`${file}: job "release" needs permissions: contents: write for gh release create`);
  }
  for (const [name, body] of Object.entries(jobs)) {
    if (name !== 'release' && /contents: write/.test(body)) problems.push(`${file}: job "${name}" asks for contents: write; only the release job writes`);
  }
  // The gate lists the server workflow's runs: only the tag job reads actions, and a job-level block replaces the workflow's.
  if ('tag' in jobs && !/^ {4}permissions:\n {6}contents: read\n {6}actions: read$/m.test(jobs.tag)) {
    problems.push(`${file}: job "tag" needs exactly permissions: contents: read, actions: read for the server release gate`);
  }
  for (const [name, body] of Object.entries(jobs)) {
    if (name !== 'tag' && /actions: (?:read|write)/.test(body)) problems.push(`${file}: job "${name}" asks for actions access; only the tag job reads workflow runs`);
  }
  if ('tag' in jobs && !/^ {6}version: \$\{\{ steps\.tag\.outputs\.version \}\}$/m.test(jobs.tag)) {
    problems.push(`${file}: job "tag" must output version: \${{ steps.tag.outputs.version }}`);
  }
  if ('tag' in jobs && !/^ {6}dry_run: \$\{\{ steps\.tag\.outputs\.dry_run \}\}$/m.test(jobs.tag)) {
    problems.push(`${file}: job "tag" must output dry_run: \${{ steps.tag.outputs.dry_run }}`);
  }
  if ('go-release' in jobs) {
    const body = jobs['go-release'];
    // v0.1.0-web3.1: every release go build stamps main.Version, and every step that uses the version takes it from
    // the tag job through its own env (never a ref name of its own, never an expression inside the script).
    for (const step of jobSteps(body)) {
      if (step.some((l) => /\bgo build\b/.test(l) && !l.includes('-X main.Version=${VERSION}'))) {
        problems.push(`${file}: job "go-release" has a go build without -X main.Version=\${VERSION}; a release binary says its version`);
      }
      if (step.some((l) => /main\.Version|\$\{?VERSION\b/.test(l)) && !step.includes(RELEASE_VERSION_ENV)) {
        problems.push(`${file}: job "go-release" uses the version without its own env ${RELEASE_VERSION_ENV}`);
      }
    }
  }
  if ('bot-release' in jobs) {
    for (const step of jobSteps(jobs['bot-release'])) {
      if (step.some((l) => /\bgo build\b/.test(l) && l.includes('dillabot-linux-') && !l.includes('-X main.Version=${VERSION}'))) {
        problems.push(`${file}: job "bot-release" has a dillabot build without -X main.Version=\${VERSION}; a release Bot binary says its version`);
      }
      if (step.some((l) => /main\.Version|\$\{?VERSION\b/.test(l)) && !step.includes(RELEASE_VERSION_ENV)) {
        problems.push(`${file}: job "bot-release" uses the version without its own env ${RELEASE_VERSION_ENV}`);
      }
    }
  }
  assertEveryUploadFailsOnNoFiles(text, problems, file);
  assertNoYamlIndirection(text, problems, file);
  // A v* tag run uses the workflow file at the tagged commit, which any tag pusher controls: no job here may enter an
  // environment or name a secret, no job may run past a failed gate, and every checkout is the tag's own commit.
  let doc;
  try { doc = yaml.load(text); } catch (error) { problems.push(...inputExpansionProblems(text, null, file), `${file}: invalid YAML (${error.message.split('\n')[0]})`); return problems; }
  problems.push(...inputExpansionProblems(text, doc, file), ...runExpansionProblems(doc, file, MATRIX_VALUE));
  for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
    if (Object.hasOwn(job ?? {}, 'environment')) problems.push(`${file}: job "${name}" enters an environment; a tag run's workflow file is the tag's, so server-release.yml holds no environment`);
    if (typeof job?.if === 'string' && STATUS_CHECK.test(job.if)) problems.push(`${file}: job "${name}" has a job-level if: with a status check (${job.if}), which runs it past a failed need`);
    for (const step of job?.steps ?? []) {
      if (isCheckout(step) && Object.hasOwn(step.with ?? {}, 'ref')) problems.push(`${file}: job "${name}" checks out ref ${step.with.ref}; a release builds the tagged commit only`);
    }
  }
  for (const expr of expressionsOf(text, doc)) {
    if (NAMES_SECRETS.test(expr)) problems.push(`${file}: names secrets (\${{${expr}}}); server-release.yml reads no secret`);
  }
  // The release split: a server release starts no other workflow (no `gh workflow run`, no dispatch). The releases feed
  // follows it on its own.
  // Nor by any other means: no actions: write (at the workflow or a job) and no action but the pinned checkout,
  // artifact and setup ones.
  if (writesActions(doc?.permissions)) problems.push(`${file}: the workflow asks for actions: write; server-release.yml must start no other workflow`);
  for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
    if ((job?.steps ?? []).some((step) => STARTS_A_WORKFLOW.test(String(step?.run ?? '')))) problems.push(`${file}: job "${name}" starts a workflow; server-release.yml must start no other workflow`);
    if (writesActions(job?.permissions)) problems.push(`${file}: job "${name}" asks for actions: write; server-release.yml must start no other workflow`);
    for (const step of job?.steps ?? []) {
      if (typeof step?.uses === 'string' && !SERVER_RELEASE_ACTIONS.test(step.uses) && !(name === 'release' && ATTEST_ACTION.test(step.uses))) {
        problems.push(`${file}: job "${name}" uses ${step.uses}; server-release.yml uses only the pinned actions/checkout, upload-artifact, download-artifact and setup-* actions, and in the release job attest-build-provenance`);
      }
    }
  }
  // Provenance: the release job alone may sign, and it signs every file it publishes before it publishes them. A release
  // is immutable, so an attestation that fails afterwards would leave files nobody can verify.
  const signs = (permissions) => permissions === 'write-all' || (permissions !== null && typeof permissions === 'object' && ['id-token', 'attestations'].some((held) => permissions[held] === 'write'));
  if (signs(doc?.permissions)) problems.push(`${file}: the workflow asks for id-token or attestations: write; only the release job signs`);
  for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
    if (name !== 'release' && signs(job?.permissions)) problems.push(`${file}: job "${name}" asks for id-token or attestations: write; only the release job signs`);
  }
  const release = doc?.jobs?.release;
  if (release) {
    const held = Object.entries(release.permissions ?? {}).sort();
    if (!drSame(held, Object.entries(SERVER_RELEASE_PERMISSIONS).sort())) problems.push(`${file}: job "release" permissions must be exactly ${JSON.stringify(SERVER_RELEASE_PERMISSIONS)}`);
    const steps = release.steps ?? [];
    const wanted = [...RELEASE_ASSETS, 'SHA256SUMS'].map((asset) => `release/${asset}`);
    for (const message of attestationProblems(steps, wanted, 'attest', 'job "release"')) problems.push(`${file}: ${message}`);
    const [made, created] = ['Assets and SHA256SUMS', 'Create the GitHub release'].map((name) => steps.findIndex((step) => step?.name === name));
    const out = steps.some((step, i) => String(step?.uses ?? '').startsWith('actions/attest-build-provenance@') && (i < made || i > created));
    if (made < 0 || created < 0 || out) problems.push(`${file}: job "release" attests the assets after "Assets and SHA256SUMS" and before "Create the GitHub release"`);
  }
  // Releases are immutable once published: the release is created published, in one step, with every asset and
  // SHA256SUMS. A draft, or an edit or upload after the create, would be a second step that nothing can follow. The
  // one exception is the dry run (0.0.0-dryrun.<n>), created as a draft and never published.
  if (/--draft\b/.test(text.split(RELEASE_DRY_RUN_DRAFT).join(''))) problems.push(`${file}: the release must not be a draft; it is created published, with every asset (only the dry run's pinned flag makes a draft)`);
  if (/gh release (edit|upload)\b/.test(text)) problems.push(`${file}: no step may change a release after "gh release create"; releases are immutable`);
  return problems;
}

/** A job-level `if:` with a status check runs the job even when a need failed or was skipped. */
const STATUS_CHECK = /\b(?:always|cancelled|failure|success)\s*\(/;
const isCheckout = (step) => typeof step?.uses === 'string' && step.uses.startsWith('actions/checkout@');
/** Every `${{ … }}` expression of a text; ci-local reads the workflows with the same reader. */
const expressions = (text) => expressionsAt(text).map(({ expr }) => expr);
/** Every string of a parsed YAML value, its keys too, as GitHub reads it. (JSON.stringify turns a line break into the two
 * characters `\n`, and `\nsecrets` has no word that starts at `secrets`.) */
const stringsOf = (value) => (typeof value === 'string' ? [value] : Array.isArray(value) ? value.flatMap(stringsOf)
  : value !== null && typeof value === 'object' ? Object.entries(value).flatMap(([key, held]) => [key, ...stringsOf(held)]) : []);
/** The `if:` conditions anywhere in a parsed value: expressions, with `${{ }}` or without. */
const conditionsOf = (value) => (Array.isArray(value) ? value.flatMap(conditionsOf)
  : value !== null && typeof value === 'object' ? Object.entries(value).flatMap(([key, held]) => [...(key === 'if' && typeof held === 'string' ? [held] : []), ...conditionsOf(held)]) : []);
/** Every expression of a parsed YAML value. */
const expressionsIn = (value) => [...stringsOf(value).flatMap(expressions), ...conditionsOf(value).filter((held) => !held.includes('${{'))];
/** Every expression of a workflow, read twice: as text, comments too, and as parsed YAML, where an escape is resolved. */
const expressionsOf = (text, doc) => [...expressions(text), ...expressionsIn(doc)];
/**
 * GitHub looks up context names, their members and secret names without regard to case, and reads `a['b']` as `a.b`
 * (spaces allowed): `${{ SECRETS.CSC_LINK }}`, `${{ secrets['csc_link'] }}` and `${{ secrets.CSC_LINK }}` are one secret.
 * So every rule that REFUSES an expression reads it through these, and a rule that allows one compares its exact text.
 */
const NAMES_SECRETS = /\bsecrets\b/i;
const READS_INPUT = /\binputs\b/i;
/** The whole event, which holds the inputs and the triggering run: `toJSON(github.event)`, `toJSON(github)`, `github.event.*`, `github.*`. */
const READS_WHOLE_EVENT = /\btoJSON\s*\(\s*github\s*(?:(?:\.\s*|\[\s*['"]\s*)event\b['"\s\]]*)?\)|\b(?:github|event)\b['"\s\]]*[.[]\s*\*/i;
const EXPOSES_SECRETS = /\btoJSON\s*\(\s*secrets\b/i;
/** Whether a job (parsed, or its text) names a secret, in an expression or in words that read like one outside it. */
const namesSecret = (value) => expressionsIn(value).some((expr) => NAMES_SECRETS.test(expr)) || stringsOf(value).some((held) => /secrets\s*[.[]/i.test(held));
/** Whether an expression reads one of these members of the triggering run, `github.event.workflow_run`, or all of it. */
const readsTriggeringRun = (expr, members) => new RegExp(`\\bevent['"\\s\\]]*[.[]['"\\s]*workflow_run\\b['"\\s\\]]*(?:[.[]['"\\s]*(?:${members.join('|')}|\\*)|\\)|$)`, 'i').test(expr)
  || READS_WHOLE_EVENT.test(expr);
/**
 * The members of the triggering run named anywhere in a workflow's text but its comments, inside `${{ }}` or not: the
 * words are looked for, not the expression, so a spelling the expression reader does not know is still seen.
 */
const namesTriggeringRun = (text, members) => new RegExp(`workflow_run['"\\s\\]]*[.[]['"\\s]*(?:${members.join('|')})`, 'i').test(text.replace(/^[ \t]*#.*$/gm, ''));
/** A dispatch input passed on as the one value of an env key: the only place a release workflow may expand one. */
const INPUT_ENV_LINE = /^\s+[A-Z_]+: \$\{\{\s*(?:github\.event\.)?inputs\.[a-z_]+\s*\}\}\s*$/;
/**
 * Workflow injection, for the release workflows: a dispatch input reaches a script only through an env key. Read over
 * the whole text, as an expression may run over a line break, and again over each parsed `run:`, where a line that
 * looks like an env key is still script.
 */
function inputExpansionProblems(text, doc, file) {
  const problems = [];
  for (const { expr, index, end } of expressionsAt(text)) {
    if (!READS_INPUT.test(expr) && !READS_WHOLE_EVENT.test(expr)) continue;
    const from = text.lastIndexOf('\n', index) + 1;
    const to = text.indexOf('\n', end);
    if (INPUT_ENV_LINE.test(text.slice(from, to < 0 ? text.length : to))) continue;
    problems.push(`${file}:${text.slice(0, index).split('\n').length}: a workflow_dispatch input is expanded outside an env: key; pass it through env to the script`);
  }
  for (const [name, job] of Object.entries(doc?.jobs ?? {})) for (const step of Array.isArray(job?.steps) ? job.steps : []) {
    if (typeof step?.run === 'string' && expressions(step.run).some((expr) => READS_INPUT.test(expr))) problems.push(`${file}: job "${name}" expands a workflow_dispatch input inside a run: script; pass it through env`);
  }
  return problems;
}
/**
 * An expression in a release workflow's script, on one line or in a block: GitHub writes its value into the script's text,
 * so a value goes through env instead. `allowed` is for a value the file itself fixes (a matrix leg).
 */
function runExpansionProblems(doc, file, allowed = /(?!)/) {
  return Object.entries(doc?.jobs ?? {}).flatMap(([name, job]) => (Array.isArray(job?.steps) ? job.steps : [])
    .filter((step) => typeof step?.run === 'string' && expressions(step.run).some((expr) => !allowed.test(expr)))
    .map((step) => `${file}: job "${name}" step "${step.name ?? step.run.split('\n')[0]}": an expression is interpolated inline in a run command; pass it through env`));
}
const MATRIX_VALUE = /^\s*matrix\.[a-z_]+\s*$/;
/** Structural equality of two parsed YAML values. */
const drSame = (a, b) => JSON.stringify(a) === JSON.stringify(b);
/** drSame of a job with the one this file holds, whose actions are written `@<commit>` (unpinned). */
const sameJob = (job, held) => unpinned(JSON.stringify(job) ?? '') === JSON.stringify(held);

/** The desktop strings' and design tokens' node tests (release split, Task 1); the gpui job runs them on every OS. */
export const DESKTOP_NODE_TESTS = 'node --test clients/desktop/strings/*.test.ts clients/desktop/design/*.test.ts';
/**
 * The share frame-rate budgets (1080p at 60 and at 30 fps from one app to another), each run alone by its own cargo
 * call with the flags the one call for both had (the 60 fps one also has --show-output), so each has its own outcome:
 * - 60 fps is a warning in every tier. Its figure depends on the runner's CPU: on the shared runner it missed in 7 of the
 *   8 nightly-tier runs of 20 to 24 December 2026 (five decoded 44.8 to 49.7 frames a second against a floor of 55.0,
 *   two were over the decode-gap bound only). A gate on it would hold the release gate shut for the runner's sake.
 *   --show-output prints the test's numbers when it passes too, so nights can be compared.
 * - 30 fps held in all eight, so the nightly gates on it: a miss fails the step in the nightly tier ($TIER is `nightly`
 *   on the schedule and on a dispatch with tier=nightly: the test nightly-report's `if` repeats), and is a warning in
 *   the pr and release tiers.
 * The 30 fps call comes first: in the eight runs behind the gate it was measured first, and a figure taken after the
 * 60 fps call is not the figure those runs proved. A miss in the nightly tier does not end the step there. It is
 * recorded in $missed_30_fps, the 60 fps budget and the suites after it run, and the step's last line
 * (GPUI_SHARE_FPS_END) fails it, so a red night still reports on everything the step runs. Until 2026-12-24 one line
 * ran both budgets and ended in `|| echo "::warning …"` in every tier, so the budgets gated nothing.
 */
const GPUI_SHARE_FPS_FLAGS = 'cargo test -p dilla-desktop --test share --locked -- --ignored --exact --test-threads=1';
export const GPUI_SHARE_FPS_60 = `${GPUI_SHARE_FPS_FLAGS} --show-output a_60_fps_share_reaches_the_viewer_at_60_fps`;
export const GPUI_SHARE_FPS_30 = `${GPUI_SHARE_FPS_FLAGS} a_30_fps_share_reaches_the_viewer_at_30_fps`;
export const GPUI_SHARE_FPS_LINES = [
  'missed_30_fps=',
  `if ! ${GPUI_SHARE_FPS_30}; then`,
  '  if [ "$TIER" = nightly ]; then',
  '    missed_30_fps=1',
  '    echo "::error title=Share frame rate::the 30 fps share budget was missed in the nightly tier, which gates on it; the numbers are in the test output, and the step fails at its end"',
  '  else',
  '    echo "::warning title=Share frame rate::the 30 fps share budget was missed on this runner; the numbers are in the test output"',
  '  fi',
  'fi',
  `${GPUI_SHARE_FPS_60} || echo "::warning title=Share frame rate::the 60 fps share budget was missed on this runner; the numbers are in the test output"`,
];
/** The last line of the step that runs the budgets: a 30 fps miss recorded in the nightly tier fails the step here. */
export const GPUI_SHARE_FPS_END = 'if [ -n "$missed_30_fps" ]; then echo "the 30 fps share budget was missed in the nightly tier (the error above): the step fails now that its other lines have run"; exit 1; fi';
/** The comment above them in the workflow: why the 60 fps budget only warns, and where a 30 fps miss fails the step. */
export const GPUI_SHARE_FPS_COMMENT = [
  '# The share frame-rate tests are throughput budgets (1080p software encode and decode for two apps): each is measured alone, in its own cargo call, not beside the other ignored tests.',
  "# The 60 fps figure depends on the runner's CPU: on a shared runner the budget measures its spare CPU as much as the app (42-60 fps for the same tree; 7 of the 8 nightly-tier runs of 20-24 December 2026 missed it). So a miss is a warning in every tier, and the test output has its numbers to compare nights.",
  "# The 30 fps budget held in all of those runs, so the nightly gates on it: a miss fails the step in the nightly tier (TIER is nightly on the schedule and on a dispatch with tier=nightly, the test nightly-report's `if` repeats) and is a warning in the pr and release tiers.",
  '# It is measured first, as in those runs. A miss in the nightly tier is recorded, the lines below still run, and the last line of the step fails it.',
];

/** The name filters of the audio figures step: each names at least one test of GPUI_AUDIO_TESTS. */
export const GPUI_AUDIO_FIGURES = ['cpu_budget', 'a_stalled_consumer'];
const GPUI_AUDIO_TESTS = 'clients/desktop/dilla-media/tests/audio.rs';
/** The filters of the audio figures step that match no test, so a renamed test cannot leave the step printing nothing. */
export function audioFigureProblems(root) {
  let source;
  try { source = readFileSync(join(root, GPUI_AUDIO_TESTS), 'utf8'); } catch { return [`desktop-gpui.yml: cannot read ${GPUI_AUDIO_TESTS}, whose tests the audio figures step names`]; }
  const tests = [...source.matchAll(/^#\[test\]\n(?:(?:#\[|\/\/).*\n)*fn (\w+)/gm)].map((m) => m[1]);
  return GPUI_AUDIO_FIGURES.filter((name) => !tests.some((test) => test.includes(name)))
    .map((name) => `desktop-gpui.yml: the audio figures step names "${name}", but ${GPUI_AUDIO_TESTS} has no such test: it would run nothing and pass`);
}

/** The step that builds the Go test host and the WASI core and exports them to every later step, with its `if:` where it has one. */
const gpuiHostBuild = (condition) => [
  '- name: Build the test host and the WASI core',
  ...(condition ? [`  if: ${condition}`] : []),
  '  shell: bash',
  '  run: |',
  '    exe=""',
  '    if [ "$RUNNER_OS" = "Windows" ]; then exe=".exe"; fi',
  '    cargo build -p dilla-core-wasi --target wasm32-wasip1 --release --locked',
  '    go build -tags dilla_testhost -o "target/dilla-testhost$exe" ./cmd/dilla-testhost',
  '    {',
  '      echo "DILLA_TESTHOST=$GITHUB_WORKSPACE/target/dilla-testhost$exe"',
  '      echo "DILLA_CORE_WASI=$GITHUB_WORKSPACE/target/wasm32-wasip1/release/dilla_core_wasi.wasm"',
  '    } >> "$GITHUB_ENV"',
].join('\n');

/**
 * desktop-gpui.yml (the GPUI desktop client, on three OSes) is pinned where a silent edit would hide a gap: the token
 * freshness test, the step that builds the Go test host and the WASI core and exports them to every later step, and the
 * `--ignored` runs on Linux (the parity render and dilla-client's real-dillad tests, which a plain `cargo test` skips).
 * Without them the real-server tests would be ignored everywhere and nothing would say so.
 */
export const GPUI_PINNED_STEPS = {
  // The macOS CI plan, Task 3: the parity screens and the video player through Metal on the gpui job's macOS leg.
  macParity: ['# The macOS CI plan, Task 3 (decision D-A): every parity screen and the video player through Metal, against the', '# Linux web references under the [macos] tolerances measured on macos-15 (parity/TOLERANCES.md). The plain', '# `cargo test $GPUI_CRATES` above already runs, on macOS too, every parity_ and native_ test built without the', '# automation interface (the voice shots, the diagnostics screens); this step adds the screens and the video player', '# shot that exist only with it.', '- name: Run the parity screens (macOS)', '  if: runner.os == \'macOS\' && env.TIER != \'pr\' && !cancelled()', '  shell: bash', '  run: |', '    cargo test -p dilla-desktop --features automation --locked --no-fail-fast parity_', '    cargo test -p dilla-desktop --features automation --locked --test video_player_shot'].join('\n'),
  // The macOS CI plan's addendum: the nightly and release VideoToolbox decode check (its decode bugs are fixed, core/vendor/README.md).
  macVideoToolbox: ['# VideoToolbox (webrtc-sys `dilla-video-toolbox`, off by default) lost the last pictures of a file and mis-converted', '# full-range NV12; both are fixed in the glue (cause and fix: core/vendor/README.md). Nightly and release tiers only.', '- name: Decode with VideoToolbox (macOS)', '  if: runner.os == \'macOS\' && env.TIER != \'pr\' && !cancelled()', '  shell: bash', '  run: cargo test -p dilla-desktop --features webrtc-sys/dilla-video-toolbox --locked --lib -- --exact screens::attachments::video::tests::every_inline_format_decodes_its_frames_in_presentation_order'].join('\n'),
  // server.yml's `cargo fmt --all --check` runs only on a shared change, so a desktop-only PR is format-checked here.
  rustfmt: ['# server.yml\'s rustfmt step runs only on a shared change; a desktop-only PR gets its format check here.', '- name: rustfmt (Linux)', "  if: runner.os == 'Linux'", '  run: cargo fmt --check $GPUI_CRATES'].join('\n'),
  tokens: '- run: node --test scripts/gen-gpui-tokens.test.mjs',
  // The generated strings.rs matches clients/desktop/strings/*.ts (scripts/gen-gpui-strings.test.mjs, Task 6).
  strings: '- run: node --test scripts/gen-gpui-strings.test.mjs',
  // The desktop strings' flow tables and the design tokens' own tests (release split, Task 1 moved them out of packages/).
  // Linux only: they compare docs and generated CSS byte for byte, and a Windows checkout is CRLF (PR #249's first run).
  desktopNodeTests: ["# Linux only, as in the old web CI: they read docs and generated CSS byte for byte, and a Windows checkout is CRLF.", "- if: runner.os == 'Linux'", `  run: ${DESKTOP_NODE_TESTS}`].join('\n'),
  // Every behaviour-gate test title has a row in clients/desktop/BEHAVIOUR-GATES.md (scripts/behaviour-gates.test.mjs, Task 28).
  behaviourGates: '- run: node --test scripts/behaviour-gates.test.mjs',
  // The call driver as the phones build it (phone voice plan, S2): its library without the share and sounds features.
  callDriverPhones: ['# The call driver as the phones build it (phone voice plan, S2): without its share and sounds features, which the', "# desktop's build above turns on.", '- name: The call driver without share and sounds (Linux)', "  if: runner.os == 'Linux' && !cancelled()", '  run: cargo clippy -p dilla-call-session --lib --locked -- -D warnings', "# The phones' gates build it with the test hooks and the recording sink but still without share and sounds.", '- name: The call driver with the test hooks, without share and sounds (Linux)', "  if: runner.os == 'Linux' && !cancelled()", '  run: cargo check -p dilla-call-session --lib --features test-hooks,testing --locked'].join('\n'),
  // One call driver (phone voice plan, section 2): the gate that keeps dilla-call-session the only copy of the call driver,
  // and the shipping code outside dilla-client off `Calls::join` and `media_epoch`. Never cut (plan section 11).
  oneCallDriver: ['# Linux only: the check reads source text, the same on every OS.', "- if: runner.os == 'Linux'", '  run: node --test scripts/check-one-call-driver.test.mjs', "- if: runner.os == 'Linux'", '  run: npm run check:one-call-driver'].join('\n'),
  // The phones' workspace patches what the root patches, with the same pinned LiveKit and libwebrtc (phone voice plan, B2).
  phoneEnginePatches: ["- if: runner.os == 'Linux'", '  run: node --test scripts/check-phone-engine-patches.test.mjs', "- if: runner.os == 'Linux'", '  run: npm run check:phone-engine-patches'].join('\n'),
  // Node without npm packages (gpuiNoNpmProblems): the scripts these jobs run need none.
  node: ['- uses: actions/setup-node@<commit>', '  with:', '    node-version-file: .nvmrc'].join('\n'),
  build: gpuiHostBuild(),
  // The same step in the gpui-linux job, but for the one shard that starts no server.
  linuxBuild: gpuiHostBuild("matrix.shard != 'bot-app'"),
  // dilla's real Bot for the Bot tests (Task 28: dilla-testhost -bot, clients/desktop/dilla-client/src/testing/host/bot.rs).
  bot: [
    '- name: Build the Bot for the Bot tests (Linux)',
    "  if: matrix.shard != 'bot-app' && !cancelled()",
    '  shell: bash',
    '  run: |',
    '    go build -tags dilla_testhost -o target/dillabot ./cmd/dillabot',
    '    cargo build -p dilla-bot-core --release --locked',
  ].join('\n'),
  // Live bugs #37: the application-audio tests (dilla-media app_audio.rs, dilla-desktop share.rs) capture a real pw-play, so
  // the desktop and media shards start a real PipeWire session, and DILLA_REQUIRE_PIPEWIRE=1 (in GITHUB_ENV for the later
  // steps) makes those tests fail without one instead of passing unmeasured.
  pipewire: [
    '- name: A PipeWire session for the application-audio tests (Linux)',
    "  if: (matrix.shard == 'desktop' || matrix.shard == 'media') && !cancelled()",
    '  shell: bash',
    '  env:',
    "    DILLA_APT_FETCH_TIMEOUT: '600'",
    '  run: |',
    "    node scripts/retry-on.mjs --attempts 5 --wait 10 --pattern 'Temporary failure resolving|Could not resolve|Failed to fetch|Unable to fetch' -- bash scripts/ci-apt-install.sh pipewire pipewire-bin pipewire-pulse wireplumber pulseaudio-utils dbus-daemon",
    '    export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$RUNNER_TEMP/xdg-runtime}"',
    '    mkdir -p "$XDG_RUNTIME_DIR"',
    '    chmod 700 "$XDG_RUNTIME_DIR"',
    '    export DBUS_SESSION_BUS_ADDRESS="unix:path=$RUNNER_TEMP/pipewire-bus"',
    '    dbus-daemon --session --address="$DBUS_SESSION_BUS_ADDRESS" --fork --nopidfile',
    '    (pipewire >"$RUNNER_TEMP/pipewire.log" 2>&1 &)',
    '    (wireplumber >"$RUNNER_TEMP/wireplumber.log" 2>&1 &)',
    '    (pipewire-pulse >"$RUNNER_TEMP/pipewire-pulse.log" 2>&1 &)',
    '    deadline=$((SECONDS + 30))',
    '    until pw-cli info 0 >/dev/null 2>&1 && pactl info >/dev/null 2>&1; do',
    '      if [ "$SECONDS" -ge "$deadline" ]; then',
    '        tail -n 40 "$RUNNER_TEMP/pipewire.log" "$RUNNER_TEMP/wireplumber.log" "$RUNNER_TEMP/pipewire-pulse.log"',
    '        echo "::error::no PipeWire session 30 s after starting it"',
    '        exit 1',
    '      fi',
    '      sleep 1',
    '    done',
    '    pactl info',
    '    {',
    '      echo "XDG_RUNTIME_DIR=$XDG_RUNTIME_DIR"',
    '      echo "DILLA_REQUIRE_PIPEWIRE=1"',
    '    } >> "$GITHUB_ENV"',
  ].join('\n'),
  // The real-server tests run in the gpui-linux job's shards (client, bot, bot-app, desktop, media), one step each.
  ignored: [
    '- name: Run the ignored tests (Linux, client)',
    "  if: matrix.shard == 'client' && !cancelled()",
    '  shell: bash',
    '  run: |',
    // The null sound card (callPrereqs) for these steps only.
    '    export ALSA_CONFIG_PATH="$RUNNER_TEMP/asound-null.conf"',
    '    # These two read Go files (the opcode table, the versions hello offers). A Go-only pull request runs only this shard,',
    '    # and the other lines here run ignored tests only. cargo exits 0 when a name matches no test, so each runs by its',
    '    # full name and must report one test passed: a renamed test fails here instead of running nowhere.',
    '    one_passed() {',
    '      tee "$RUNNER_TEMP/one-test.txt"',
    `      grep -q '^test result: ok\\. 1 passed; 0 failed;' "$RUNNER_TEMP/one-test.txt" || { echo "::error::the named test did not run: was it renamed or moved?"; return 1; }`,
    '    }',
    '    cargo test -p dilla-client --lib --locked -- --exact sync::route::tests::route_table_covers_the_servers_ops | one_passed',
    '    cargo test -p dilla-client --test gateway --locked -- --exact negotiation_preferences_are_the_servers | one_passed',
    '    cargo test -p dilla-client --test gateway --locked -- --ignored',
    '    cargo test -p dilla-client --test sync --locked -- --ignored',
    '    cargo test -p dilla-client --test http_sign_in --locked -- --ignored',
    '    cargo test -p dilla-client --test calls --locked -- --ignored',
    '    cargo test -p dilla-client --test removals --test file_removals --test purges --test reports --test keypackages --test backups --test lifecycle --test readmit --test send_after_new_device --locked -- --ignored',
    '    cargo test -p dilla-client --test notify --locked -- --ignored',
    '    cargo test -p dilla-client --test unread --locked -- --ignored',
    '    cargo test -p dilla-client --test account_sync --locked -- --ignored',
    '    cargo test -p dilla-client --test archive --locked -- --ignored',
    '    cargo build -p dilla-testkit --bin dilla-testkit --locked',
    '    cargo test -p dilla-client --test dms --locked -- --ignored',
    '    cargo test -p dilla-client --test history --locked -- --ignored',
    '    cargo test -p dilla-client --test voice --locked -- --ignored',
    '    cargo test -p dilla-client --test ring --locked -- --ignored',
    '    cargo test -p dilla-client --test soundboard --locked -- --ignored',
    '    cargo test -p dilla-client --test avatars --locked -- --ignored',
    '    cargo test -p dilla-client --test structure_retry --locked -- --ignored',
  ].join('\n'),
  // The core's leaves above one page (4,096): the slow test that no plain run takes.
  largeAccount: [
    '# dilla-core\'s one slow test: 4,097 real leaves, which takes minutes. Named, because the other ignored tests of this',
    '# crate write fixtures. cargo exits 0 when a name matches no test, so it must report one test passed.',
    '- name: Run the large-account test of the core (Linux)',
    '  if: matrix.shard == \'client\' && env.TIER != \'pr\' && !cancelled()',
    '  timeout-minutes: 25',
    '  shell: bash',
    '  run: |',
    '    cargo test -p dilla-core --test client_trust --locked -- --ignored --exact every_leaf_of_a_large_account_is_listed | tee "$RUNNER_TEMP/large-account.txt"',
    '    grep -q \'^test result: ok\\. 1 passed; 0 failed;\' "$RUNNER_TEMP/large-account.txt" || { echo "::error::the named test did not run: was it renamed or moved?"; exit 1; }',
  ].join('\n'),
  ignoredBot: [
    '- name: Run the ignored tests (Linux, Bot)',
    "  if: matrix.shard == 'bot' && !cancelled()",
    '  shell: bash',
    '  run: |',
    '    export ALSA_CONFIG_PATH="$RUNNER_TEMP/asound-null.conf"',
    '    cargo test -p dilla-client --test attachments --test bot --test bot_admin --test diagnostics --test factors --test members --test messages --test onboarding --test reactions --test releases --test search --test server_settings --test threads --test user_settings --test voice_settings --locked -- --ignored --skip enter_to_first_answer_is_within_rtt_plus_100ms_at_p95',
    "    # G2 is a latency budget: measured alone, not beside the other Bot tests' instances on the same four cores.",
    '    cargo test -p dilla-client --test bot --locked -- --ignored --exact enter_to_first_answer_is_within_rtt_plus_100ms_at_p95',
    '    # The app\'s own suites with the automation interface run in two parts. These nine are built here anyway, for the',
    '    # --ignored run below; bot-app runs every other one (check:ci holds each suite to exactly one of the two).',
    '    cargo test -p dilla-desktop --features automation --test bot --test bot_admin --test members --test search --test server_settings --test settings_host --test shell --test sign_in --test user_settings --locked',
    '    cargo test -p dilla-desktop --features automation --test a11y --test bot --test bot_admin --test members --test search --test server_settings --test settings_host --test shell --test sign_in --test user_settings --test voice_settings --locked -- --ignored --skip parity_',
  ].join('\n'),
  // The second Bot shard: the app's automation suites the first one does not run (desktopAutomationSuiteProblems), and their lint.
  botApp: [
    "- name: Run the app's automation suites (Linux, Bot app)",
    "  if: matrix.shard == 'bot-app' && !cancelled()",
    '  shell: bash',
    '  run: |',
    '    export ALSA_CONFIG_PATH="$RUNNER_TEMP/asound-null.conf"',
    '    cargo clippy -p dilla-desktop --all-targets --features automation --locked -- -D warnings',
    '    cargo test -p dilla-desktop --features automation --lib --bins --test a11y --test a11y_components --test about_theme --test afk_row --test attachments --test call_sounds --test component_layout --test components --test density --test diagnostics --test dms --test effects --test effects_christmas --test effects_midnight --test effects_new_year --test factors --test global_menu_bus --test hidden_start --test host_reports --test instances --test integration --test links --test messages --test notify --test onboarding --test people --test quit --test reactions --test ring --test scaffold --test seasonal --test selection --test settings_copy_anchors --test settings_redesign --test share --test slice --test soundboard --test soundboard_e2e --test threads --test toasts --test vendored_patches --test video_player_shot --test voice --test voice_settings --test voice_stats --test window --locked',
    '    cargo test -p dilla-desktop --features automation --doc --locked',
  ].join('\n'),
  ignoredDesktop: [
    '- name: Run the ignored tests (Linux, desktop)',
    "  if: matrix.shard == 'desktop' && !cancelled()",
    '  shell: bash',
    '  run: |',
    '    export ALSA_CONFIG_PATH="$RUNNER_TEMP/asound-null.conf"',
    '    cargo test -p dilla-parity --locked -- --ignored',
    '    cargo test -p dilla-desktop --features automation --locked --test members',
    '    cargo test -p dilla-desktop --test attachments --test diagnostics --test factors --test hidden_start --test instances --test messages --test notify --test onboarding --test reactions --test search --test server_settings --test share --test shell --test threads --test user_settings --test voice --test voice_settings --locked -- --ignored --skip parity_ --skip a_60_fps_share_reaches_the_viewer_at_60_fps --skip a_30_fps_share_reaches_the_viewer_at_30_fps',
    ...[...GPUI_SHARE_FPS_COMMENT, ...GPUI_SHARE_FPS_LINES].map((line) => `    ${line}`),
    '    cargo test -p dilla-desktop --features automation --locked --test members --test host_reports -- --ignored --skip parity_',
    '    cargo test -p dilla-desktop --features automation --test integration --locked -- --ignored',
    '    cargo test -p dilla-desktop --features testing --test soundboard_e2e --locked -- --ignored',
    '    cargo test -p dilla-desktop --test slice --locked -- --ignored',
    // The step's last line is GPUI_SHARE_FPS_END (gpuiShareFrameRateProblems): a suite added later goes above it.
  ].join('\n'),
  // The runner has no sound card (a call's media opens the default speaker): a null one for the ignored step.
  callPrereqs: [
    '- name: A null sound card for the call tests (Linux)',
    "  if: runner.os == 'Linux' && !cancelled()",
    '  shell: bash',
    '  run: |',
    "    printf 'pcm.!default {\\n  type null\\n}\\n' > \"$RUNNER_TEMP/asound-null.conf\"",
  ].join('\n'),
  media: [
    '- name: Run the media call tests (Linux)',
    "  if: matrix.shard == 'media' && !cancelled()",
    '  shell: bash',
    '  run: |',
    '    cargo test -p dilla-media --test live --test call --test e2e_call --test capture --test app_audio --locked -- --ignored --skip bot_play_from_enter_to_first_audio_frame_meets_g3 --skip bot_next_queued_track_gap_is_under_150_ms --skip bot_repeated_track_starts_within_500_ms_at_p95 --skip a_new_device_uses_play_within_its_first_session',
    '    # The Bot music timing tests (G3) are latency budgets: measured one at a time, not beside a Bot restart or another call.',
    '    cargo test -p dilla-media --test call --locked -- --ignored --exact --test-threads=1 bot_play_from_enter_to_first_audio_frame_meets_g3 bot_next_queued_track_gap_is_under_150_ms bot_repeated_track_starts_within_500_ms_at_p95 a_new_device_uses_play_within_its_first_session',
    '    # The one call driver as the phones run it (phone voice plan, S2): audio only, no push to talk, a platform hold.',
    '    ALSA_CONFIG_PATH="$RUNNER_TEMP/asound-null.conf" cargo test -p dilla-call-session --test phone_call --locked -- --ignored',
  ].join('\n'),
  // macOS CI plan (2026-11-16), Task 4 and D-D: a real CoreAudio default input and output for the macOS call tests, the
  // runner's own when present, else BlackHole 2ch pinned by SHA-256.
  macAudio: [
    '- name: A sound device for the call tests (macOS)',
    "  if: runner.os == 'macOS' && !cancelled()",
    '  shell: bash',
    '  env:',
    '    BLACKHOLE_URL: https://existential.audio/downloads/BlackHole2ch-0.7.1.pkg',
    '    BLACKHOLE_SHA256: 57b540f27a3e29c37e310e01bee0fdfab76733087e47f997ef9dccf851400dcf',
    '  run: |',
    '    swiftc -O scripts/mac-audio-devices.swift -o "$RUNNER_TEMP/mac-audio-devices"',
    "    both() { grep -q '^default-input ' <<<\"$1\" && grep -q '^default-output ' <<<\"$1\"; }",
    '    list="$("$RUNNER_TEMP/mac-audio-devices")"',
    '    echo "$list"',
    '    if both "$list"; then echo "the runner\'s own sound devices"; exit 0; fi',
    '    curl -fsSL --retry 5 --retry-all-errors -o "$RUNNER_TEMP/BlackHole2ch.pkg" "$BLACKHOLE_URL"',
    "    printf '%s  %s\\n' \"$BLACKHOLE_SHA256\" \"$RUNNER_TEMP/BlackHole2ch.pkg\" | shasum -a 256 -c",
    '    sudo installer -pkg "$RUNNER_TEMP/BlackHole2ch.pkg" -target /',
    '    sudo killall coreaudiod',
    '    deadline=$((SECONDS + 20))',
    '    until both "$list"; do',
    '      if [ "$SECONDS" -ge "$deadline" ]; then',
    '        echo "$list"',
    '        echo "::error::no default CoreAudio input and output 20 s after installing BlackHole 2ch"',
    '        exit 1',
    '      fi',
    '      sleep 1',
    '      list="$("$RUNNER_TEMP/mac-audio-devices")"',
    '    done',
    '    echo "$list"',
    '    echo "BlackHole 2ch"',
  ].join('\n'),
  // Task 4: the real-server call tests on macOS, including the two-client join and the app's own voice join.
  macCalls: [
    '- name: Run the call tests (macOS)',
    "  if: runner.os == 'macOS' && env.TIER != 'pr' && !cancelled()",
    '  shell: bash',
    '  run: |',
    '    cargo test -p dilla-client --test gateway --test http_sign_in --test calls --locked -- --ignored',
    '    cargo test -p dilla-client --test voice --test ring --locked -- --ignored',
    '    cargo build -p dilla-testkit --bin dilla-testkit --locked',
    '    cargo test -p dilla-client --test dms --locked -- --ignored',
    '    cargo test -p dilla-media --test live --test e2e_call --test capture --locked -- --ignored',
    '    cargo test -p dilla-desktop --test voice --test ring --locked -- --ignored --skip parity_',
  ].join('\n'),
  // The vendored GPUI's Linux notification test (close and replace by tag, the desktop-entry hint and icon) claims
  // org.freedesktop.Notifications, so it runs on a private session bus; without DILLA_PRIVATE_BUS=1 it skips itself.
  linuxNotifications: [
    '- name: Linux notifications close and replace by tag (private session bus)',
    "  if: runner.os == 'Linux' && !cancelled()",
    '  run: dbus-run-session -- env DILLA_PRIVATE_BUS=1 cargo test -p gpui-pre-linux --locked system_notifications',
  ].join('\n'),
  // The audio callbacks' budget figures, printed (`cargo test` drops a passing test's output). audioFigureProblems holds
  // each name to a test: a filter that matches none runs nothing and passes. A failure only warns: the plain cargo test
  // step before it ran the same tests and is their gate.
  audioFigures: [
    "- name: The audio callbacks' CPU figures (Linux)",
    "  if: runner.os == 'Linux' && !cancelled()",
    `  run: cargo test $GPUI_CRATES --lib --test audio --locked -- --show-output ${GPUI_AUDIO_FIGURES.join(' ')} || echo "::warning title=Audio callbacks::the repeat that prints the figures failed; the cargo test step before this one decides"`,
  ].join('\n'),
  // The desktop's global-menu bus test claims the AppMenu registrar name and exports a menu: a private session bus only.
  linuxGlobalMenu: [
    '- name: Linux global menu over D-Bus (private session bus)',
    "  if: runner.os == 'Linux' && !cancelled()",
    '  run: dbus-run-session -- env DILLA_PRIVATE_BUS=1 cargo test -p dilla-desktop --locked --test global_menu_bus',
  ].join('\n'),
  // The deb and rpm are first built for real at a release tag, which cannot move, so every pull request packages a stub.
  linuxPackageFormat: [
    '# desktop-release.yml builds the real deb and rpm, at a tag that cannot move. This packages a stub binary with the',
    '# same script and the pinned nfpm, and fails unless both payloads are xz (nfpm falls back to gzip silently).',
    '- name: The deb and rpm payloads are xz (Linux)',
    "  if: runner.os == 'Linux' && !cancelled()",
    '  run: |',
    '    bash scripts/install-ci-tool.sh nfpm',
    '    DILLA_NFPM="$RUNNER_TEMP/dilla-ci-tools/nfpm" node scripts/desktop-gpui-package-format.mjs',
  ].join('\n'),
};

/** The job(s) each GPUI_PINNED_STEPS entry must be in; an entry not named here belongs to the gpui-linux job. */
const GPUI_PIN_JOBS = { rustfmt: ['gpui'], macParity: ['gpui'], macVideoToolbox: ['gpui'], tokens: ['gpui'], strings: ['gpui'], desktopNodeTests: ['gpui'], behaviourGates: ['gpui'], oneCallDriver: ['gpui'], phoneEnginePatches: ['gpui'], callDriverPhones: ['gpui'], node: ['gpui', 'gpui-linux'], build: ['gpui'], macAudio: ['gpui'], macCalls: ['gpui'], linuxNotifications: ['gpui'], audioFigures: ['gpui'], linuxGlobalMenu: ['gpui'], linuxPackageFormat: ['gpui'] };

/** The GPUI crates' integration-test directories (relative to the repository root) and the `cargo test -p` crate each one's `--ignored` run names. */
const GPUI_IGNORED_TEST_DIRS = [['clients/desktop/dilla-client/tests', 'dilla-client'], ['clients/desktop/dilla-desktop/tests', 'dilla-desktop'], ['clients/desktop/dilla-media/tests', 'dilla-media'], ['clients/desktop/dilla-call-session/tests', 'dilla-call-session'], ['clients/desktop/dilla-desktop-ui/tests', 'dilla-desktop-ui'], ['clients/desktop/parity/tests', 'dilla-parity']];
/** Test files whose #[ignore] needs something CI cannot give (the real OS keychain, a developer's desktop session, a private PipeWire: scripts/private-pipewire-burst.sh). */
const GPUI_IGNORED_BY_HAND = new Set(['clients/desktop/dilla-client/tests/store.rs', 'clients/desktop/dilla-media/tests/sound_server.rs', 'clients/desktop/dilla-media/tests/mic_bursts.rs']);
/**
 * Parity tests parked by controller ruling R22 until the shared-component pass (`#[ignore = "parity after T6c: ..."]`, each carrying
 * its measured miss). They are known to fail, so no `--ignored` run may pick them up; any other ignore in the same file still counts.
 * Temporary: the parity sweep removes every such attribute, and this exemption with them.
 */
const GPUI_PARKED_PARITY = /#\[\s*ignore\s*=\s*"parity after T6c[^"]*"\s*\]/g;
/**
 * An ignore that applies only off Linux: the plain Linux run already runs those tests, so no `--ignored` line is owed for it.
 * Both spellings: `not(target_os = "linux")`, and `not(any(target_os = "linux", target_os = "macos"))` for the parity tests
 * macOS also runs (the macOS CI plan, Task 3: the Linux references with macOS-measured tolerances).
 */
const GPUI_OFF_LINUX_IGNORE = /#\[\s*cfg_attr\(\s*not\(\s*(?:target_os\s*=\s*"linux"|any\(\s*target_os\s*=\s*"linux"\s*,\s*target_os\s*=\s*"macos"\s*\))\s*\)\s*,\s*ignore\b[^\]]*\]/g;

/** A test file's source with the ignores that need no Linux `--ignored` run removed (see the two patterns above). */
function liveIgnoreSource(source) {
  let s = source.replace(GPUI_PARKED_PARITY, '').replace(GPUI_OFF_LINUX_IGNORE, '');
  // A macro that forwards its reason (`#[ignore = $why]`, or `#[cfg_attr(target_os = "linux", ignore = $why)]` or its
  // Linux-and-macOS spelling beside an off-Linux ignore) is parked only when every reason literal passed to it is the R22 one;
  // passed none (every parked test un-parked, as ring.rs after Task 32), it ignores nothing.
  const forwarded = /#\[\s*(?:cfg_attr\(\s*(?:target_os\s*=\s*"linux"|any\(\s*target_os\s*=\s*"linux"\s*,\s*target_os\s*=\s*"macos"\s*\))\s*,\s*ignore\s*=\s*\$\w+\s*\)|ignore\s*=\s*\$\w+)\s*\]/g;
  if (forwarded.test(s)) {
    const reasons = [...s.matchAll(/;\s*"([^"]*)"/g)].map((m) => m[1]);
    if (reasons.every((r) => r.startsWith('parity after T6c'))) s = s.replace(forwarded, '');
  }
  return s;
}

/**
 * The problems with how the workflow runs the share frame-rate budgets: one step runs each of them once, as
 * GPUI_SHARE_FPS_LINES (the 30 fps one first), and ends in GPUI_SHARE_FPS_END. So a miss of the 30 fps budget fails the
 * nightly tier at the end of the step, after the lines that follow the budgets have run, and a miss of the 60 fps budget
 * fails nothing. $missed_30_fps is named on three lines only (cleared, set, read), and nothing between the budgets and
 * the last line can `exit`. A line counts as running a budget when it names a budget test after `--exact` (the plain
 * ignored run names both only to `--skip` them); comment lines do not count.
 */
function gpuiShareFrameRateProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; }
  const runs = Object.values(doc?.jobs ?? {}).flatMap((job) => (Array.isArray(job?.steps) ? job.steps : [])).map((step) => step?.run).filter((run) => typeof run === 'string');
  const budgetLines = (run) => run.split('\n').filter((line) => !/^\s*#/.test(line) && /--exact\b.*\ba_(?:60|30)_fps_share_reaches_the_viewer_at_(?:60|30)_fps\b/.test(line));
  const all = runs.flatMap(budgetLines);
  const want = GPUI_SHARE_FPS_LINES.join('\n');
  const carries = (run) => {
    const at = `\n${run}`.indexOf(`\n${want}\n`);
    if (at < 0) return false;
    const lines = run.trimEnd().split('\n');
    const after = run.slice(at + want.length + 1).trimEnd().split('\n');
    return lines.at(-1) === GPUI_SHARE_FPS_END && lines.filter((line) => line.includes('missed_30_fps')).length === 3 && !after.slice(0, -1).some((line) => /\bexit\b/.test(line));
  };
  if (all.length === 2 && runs.some(carries)) return [];
  return [`${file}: the 30 fps share frame-rate budget must fail its step in the nightly tier, at the end of the step, and warn in the pr and release tiers, and the 60 fps budget must only warn in every tier (its figure depends on the runner's CPU): one step runs each once, the 30 fps one first, exactly as\n${want}\nand its last line is\n${GPUI_SHARE_FPS_END}`];
}

/**
 * dilla-desktop's suites with the automation interface run in two parts, one in each Bot shard, each naming its suites
 * (`--test <name>`). Every test target of the crate must be in exactly one part: a suite in neither runs with the
 * interface nowhere (most of it exists only there), and a plain `cargo test` in either would run every suite again. The
 * library, the binary and the doc tests are bot-app's. A line counts when its step's `if` is the shard's own and it is
 * no --ignored run. A tests directory that cannot be read is a problem, not a pass.
 */
export const GPUI_AUTOMATION_TEST = 'cargo test -p dilla-desktop --features automation';
export function desktopAutomationSuiteProblems(root) {
  const file = WORKFLOWS['desktop-gpui'].file;
  const dir = 'clients/desktop/dilla-desktop/tests';
  let steps, suites;
  try {
    steps = yaml.load(readFileSync(join(root, '.github', 'workflows', file), 'utf8')).jobs['gpui-linux'].steps;
    suites = readdirSync(join(root, dir), { withFileTypes: true }).flatMap((e) => {
      if (e.isFile()) return e.name.endsWith('.rs') ? [e.name.slice(0, -3)] : [];
      return e.isDirectory() && readdirSync(join(root, dir, e.name)).includes('main.rs') ? [e.name] : [];
    });
  } catch { return [`${file}: cannot compare the Bot shards' automation suites with ${dir}`]; }
  const problems = [];
  const at = new Map();
  const wholes = { '--lib': [], '--bins': [], '--doc': [] };
  for (const shard of BOT_SHARDS) {
    const runs = steps.filter((step) => step?.if === `matrix.shard == '${shard}' && !cancelled()`).map((step) => String(step.run ?? ''));
    const lines = runs.flatMap((run) => run.split('\n')).map((line) => line.trim()).filter((line) => line.startsWith(`${GPUI_AUTOMATION_TEST} `) && !line.includes('--ignored'));
    if (lines.length === 0) problems.push(`${file}: the ${shard} shard runs none of dilla-desktop's automation suites; the two Bot shards share them`);
    for (const line of lines) {
      const words = line.slice(GPUI_AUTOMATION_TEST.length).trim().split(/\s+/);
      const named = words.flatMap((word, i) => (word === '--test' ? [words[i + 1]] : []));
      const kinds = Object.keys(wholes).filter((flag) => words.includes(flag));
      for (const flag of kinds) wholes[flag].push(shard);
      if (named.length === 0 && kinds.length === 0) problems.push(`${file}: the ${shard} shard runs every automation suite (${line}); name its own part with --test, the other Bot shard runs the rest`);
      if (words.includes('--')) problems.push(`${file}: the ${shard} shard filters its automation suites (${line}); a filtered test runs nowhere`);
      for (const name of named) at.set(name, [...(at.get(name) ?? []), shard]);
    }
  }
  for (const [flag, where] of Object.entries(wholes)) if (where.length !== 1) problems.push(`${file}: exactly one Bot shard must run dilla-desktop's ${flag} tests with the automation interface (${where.length} do)`);
  for (const name of suites.sort()) {
    const where = at.get(name) ?? [];
    if (where.length !== 1) problems.push(`${file}: ${dir}/${name} must be in exactly one Bot shard's \`${GPUI_AUTOMATION_TEST} --test ...\` line (${where.length === 0 ? 'it is in none: add it to the shorter shard' : `it is in ${where.join(', ')}`})`);
  }
  for (const name of at.keys()) if (!suites.includes(name)) problems.push(`${file}: a Bot shard names --test ${name}, which ${dir} does not have`);
  return problems;
}

/**
 * The `cargo test ... --ignored` command lines of the gpui job's Linux steps and of the gpui-linux job's (Linux only, one
 * step per shard) steps: run blocks, comment lines dropped, wrapped lines joined.
 */
function gpuiIgnoredRunLines(text) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; }
  const stepsOf = (job) => (Array.isArray(doc?.jobs?.[job]?.steps) ? doc.jobs[job].steps : []);
  const steps = [...stepsOf('gpui').map((step) => [step, true]), ...stepsOf('gpui-linux').map((step) => [step, false])];
  const lines = [];
  for (const [step, needsLinuxGuard] of steps) {
    const guard = String(step?.if ?? '');
    if (typeof step?.run !== 'string' || (needsLinuxGuard && !guard.includes("runner.os == 'Linux'")) || /\bfalse\b/.test(guard)) continue;
    const body = step.run.split('\n').filter((l) => !/^\s*#/.test(l)).join('\n').replace(/\\\n/g, ' ');
    for (const l of body.split('\n')) if (l.includes('cargo test') && l.includes('--ignored')) lines.push(l);
  }
  return lines;
}

/**
 * The gpui-mac-package job (GPUI release plan, Task 12): an unsigned PR build of the macOS bundle on macos-15. Each fragment must
 * appear in one of the job's run blocks, so the job cannot quietly stop building the release binary, packaging it, opening the DMG,
 * running the app or checking the signature and plists. It carries no secret and no environment (Apple keys are desktop-sign's).
 */
export const GPUI_MAC_PACKAGE_RUNS = [
  'cargo build -p dilla-desktop --release --locked',
  'bash scripts/desktop-gpui-package-mac.sh "$version" target/release/dilla-desktop "$RUNNER_TEMP/mac-dist"',
  // Through the retrying helper (HDIUTIL_HELPER): run 48794135767's attach met "Resource temporarily unavailable".
  'bash scripts/ci-hdiutil.sh attach "$mount" "$RUNNER_TEMP/mac-dist/dilla-$VERSION-mac-arm64.dmg"',
  'bash scripts/ci-hdiutil.sh detach "$mount"',
  'out="$("$app/Contents/MacOS/dilla-desktop" --version)"',
  'codesign -dv --verbose=4 "$app"',
  'plutil -lint "$app/Contents/Info.plist"',
  'plutil -extract CFBundleURLTypes xml1 -o - "$app/Contents/Info.plist"', // the dilla: scheme (D12 superseded 2026-11-16)
  // Layer 3 (plan 2026-11-16-gpui-macos-ci, Task 5): the packaged app driven through System Events, then always stopped.
  'bash scripts/desktop-gpui-mac-ui.sh "$RUNNER_TEMP/zip-check/Dilla.app" "$RUNNER_TEMP/mac-ui"',
  'if pgrep -f Dilla.app/Contents/MacOS/dilla-desktop; then pkill -9 -f Dilla.app/Contents/MacOS/dilla-desktop; fi',
];

/** The gpui-mac-package steps that must run after a failed check (cleanup and the shots), by a fragment of their text. */
export const GPUI_MAC_PACKAGE_ALWAYS = ['pkill -9 -f Dilla.app/Contents/MacOS/dilla-desktop', 'name: gpui-mac-ui'];

/**
 * Every DMG mount and unmount of desktop-gpui.yml (gpui-mac-package) and desktop-sign.yml (build-mac, the signed release)
 * goes through scripts/ci-hdiutil.sh. Run 48794135767 (the alpha.31 release gate): `hdiutil attach` of the DMG made
 * seconds before answered "Resource temporarily unavailable" (EAGAIN from DiskImages) and failed the job. The helper
 * tries that answer and "Resource busy" again, forces a detach that still fails, and never retries any other
 * failure (scripts/ci-hdiutil.test.mjs). A bare `hdiutil attach` or `hdiutil detach` in a run block is refused.
 */
export const HDIUTIL_HELPER = 'scripts/ci-hdiutil.sh';
export const HDIUTIL_HELPER_LINES = [
  "transient='Resource temporarily unavailable|Resource busy'",
  'if [ "$i" -ge "$tries" ] || ! printf \'%s\\n\' "$out" | grep -qE "$transient"; then',
  'sleep $((i * wait_unit))',
  'with_retries attach -nobrowse -readonly -mountpoint "$2" "$3"',
  'hdiutil detach -force "$2"',
];
/** The bare `hdiutil attach` / `hdiutil detach` lines of a workflow's run blocks (comments dropped), as problems. */
export function bareHdiutilProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; }
  const problems = [];
  for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
    for (const step of Array.isArray(job?.steps) ? job.steps : []) {
      if (typeof step?.run !== 'string') continue;
      for (const line of step.run.split('\n')) {
        // A comment starts at a `#` that begins a word (`$#` and `${#x}` are not one); flags may precede the verb.
        if (/(?:^|[\s;&|(])hdiutil(?:\s+-\S+)*\s+(?:attach|detach)\b/.test(line.replace(/(?:^|\s)#.*/, ''))) {
          problems.push(`${file}: job "${name}" runs \`${line.trim()}\`; mount and unmount a DMG through \`bash ${HDIUTIL_HELPER}\` (it retries "Resource temporarily unavailable", run 48794135767)`);
        }
      }
    }
  }
  return problems;
}
/** scripts/ci-hdiutil.sh keeps its retry. */
function hdiutilHelperProblems(root) {
  let script;
  try { script = readFileSync(join(root, HDIUTIL_HELPER), 'utf8'); } catch { return [`${HDIUTIL_HELPER}: missing`]; }
  const lines = script.split('\n').map((l) => l.trim());
  return HDIUTIL_HELPER_LINES.filter((want) => !lines.includes(want)).map((want) => `${HDIUTIL_HELPER} must keep this line (it retries the DiskImages transients): ${want}`);
}

/** The problems with the gpui-mac-package job of desktop-gpui.yml's text, if any. */
function gpuiMacPackageProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; } // the caller's other checks report an unparsable file
  const job = doc?.jobs?.['gpui-mac-package'];
  if (!job) return [`${file}: the gpui-mac-package job is missing`];
  const problems = [];
  if (job['runs-on'] !== 'macos-15') problems.push(`${file}: gpui-mac-package must run on macos-15`);
  if (!String(job.if ?? '').includes('!cancelled()')) problems.push(`${file}: gpui-mac-package must run with \`if: !cancelled()\` (independent of the Linux jobs)`);
  if ('environment' in job || namesSecret(job)) problems.push(`${file}: gpui-mac-package is a PR build: no secrets and no environment (the Apple keys belong to desktop-sign.yml)`);
  const runs = (Array.isArray(job.steps) ? job.steps : []).filter((s) => !/\bfalse\b/.test(String(s?.if ?? ''))).map((s) => String(s?.run ?? '')).join('\n');
  for (const fragment of GPUI_MAC_PACKAGE_RUNS) {
    if (!runs.includes(fragment)) problems.push(`${file}: gpui-mac-package must run \`${fragment}\``);
  }
  // The UI check fails the job (no `if`, no continue-on-error); its cleanup and its shots run after a failure too.
  const steps = Array.isArray(job.steps) ? job.steps : [];
  const ui = steps.find((s) => String(s?.run ?? '').includes(GPUI_MAC_PACKAGE_RUNS.find((f) => f.includes('desktop-gpui-mac-ui.sh'))));
  if (ui && ('if' in ui || 'continue-on-error' in ui)) problems.push(`${file}: gpui-mac-package's macOS UI step must have no \`if\` and no continue-on-error`);
  // A hung System Events call or helper must not hold one of the org's few macOS slots until the job's timeout.
  if (ui && !(Number(ui['timeout-minutes']) > 0 && Number(ui['timeout-minutes']) <= 30)) problems.push(`${file}: gpui-mac-package's macOS UI step must have timeout-minutes of 30 or less`);
  for (const fragment of GPUI_MAC_PACKAGE_ALWAYS) {
    const step = steps.find((s) => String(s?.run ?? '').includes(fragment) || String(s?.with?.name ?? '') === fragment.replace(/^name: /, ''));
    if (!step || String(step.if ?? '').replace(/\s/g, '') !== '${{!cancelled()}}' || 'continue-on-error' in step) {
      problems.push(`${file}: gpui-mac-package's step with \`${fragment}\` must run with \`if: \${{ !cancelled() }}\``);
    }
  }
  return problems;
}

/** desktop-gpui.yml's one TIER expression (CI speed plan, Task 2): schedule is nightly, a manual run takes its input, anything else is pr. */
export const GPUI_TIER_EXPR = "github.event_name == 'schedule' && 'nightly' || github.event_name == 'workflow_dispatch' && inputs.tier || 'pr'";
/** desktop-gpui's nightly tier: 03:17 UTC on main (the other workflows' NIGHTLY_CRON is their own). */
const GPUI_NIGHTLY_CRON = '17 3 * * *';
/**
 * The Linux shard matrix (release split, Task 4): the shards the changes job names for the event (gpuiLinuxShards in
 * scripts/ci-areas.mjs: the Bot shards in a pull request only when it changes the Bot (botShardProblems), all five on
 * a push, the nightly and a release run), and the two Bot shards alone on a main push that same-tree skips. Their
 * literal list is what keeps a covered main push from leaving the Bot suites to the release tag (the alpha.24 failure mode).
 */
export const GPUI_SHARDS = `\${{ fromJSON(needs.same-tree.outputs.skip == 'true' && '${JSON.stringify(BOT_SHARDS)}' || needs.changes.outputs.linux_shards) }}`;
/**
 * gpui-linux runs unless the run was cancelled or the change needs no shard, and on a main push also when same-tree
 * skipped the rest (the Bot shards, above). A failed changes job leaves linux_shards empty: the job runs and fails on it.
 */
export const GPUI_LINUX_IF = "${{ !cancelled() && needs.changes.outputs.linux_shards != '[]' && (needs.same-tree.outputs.skip != 'true' || github.event_name == 'push') }}";
/**
 * The Bot shards (BOT_SHARDS: two since 2026-12-25, always listed together) in a pull request (honest labels plan, Task
 * 10). They take the longest of all, so a pull request ran them never, and a change to the Bot was first tested after it merged.
 * Now the Bot's own area admits it (BOT_AREA in scripts/ci-areas.mjs), and nothing else may. Over every set of outputs
 * a diff can produce (`sets`):
 * - every list holds both Bot shards or neither: one alone is half of the suites, under a gate that wants two green;
 * - a pull request lists the Bot shards exactly when the area is on, and the area adds those and no other;
 * - outside a pull request the area changes nothing: a push, the schedule and a dispatch list the Bot shard whatever
 *   it says, and a release run dispatched with bot off lists none;
 * - some path turns the area on, and the fail-safe answer (`failSafe`: a diff that cannot be read) leaves it off;
 * - no area forces it and it forces none (`forces`), and no job is gated on it (`gates`), so a Bot change starts no
 *   Mac or Windows job of its own.
 * The arguments default to the real tables; a test passes others to see each rule refuse.
 */
export function botShardProblems({ shards = gpuiLinuxShards, forces = FORCES, gates = JOB_GATES, sets = reachableOutputs(), failSafe = areasFor(null) } = {}) {
  const file = 'scripts/ci-areas.mjs';
  const problems = new Set();
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  const isBot = (shard) => BOT_SHARDS.includes(shard);
  const all = (list) => BOT_SHARDS.every((shard) => list.includes(shard));
  const none = (list) => !list.some(isBot);
  for (const outputs of sets) {
    const on = { ...outputs, [BOT_AREA]: true };
    const off = { ...outputs, [BOT_AREA]: false };
    const listed = shards('pull_request', outputs);
    for (const list of [listed, ...['push', 'schedule', 'workflow_dispatch'].flatMap((event) => [shards(event, on), shards(event, off)])]) {
      if (!all(list) && !none(list)) problems.add(`${file}: gpuiLinuxShards must list every Bot shard (${BOT_SHARDS.join(', ')}) or none, never a part of them (it lists ${JSON.stringify(list)})`);
    }
    if (!(outputs[BOT_AREA] === true ? all(listed) : none(listed))) {
      problems.add(`${file}: a pull request must list the Bot shard exactly when the bot area is on: only a change to the Bot's own paths admits it (gpuiLinuxShards lists ${JSON.stringify(listed)} for ${JSON.stringify(outputs)})`);
    }
    if (!same(shards('pull_request', on).filter((shard) => !isBot(shard)), shards('pull_request', off))) {
      problems.add(`${file}: the bot area must add the Bot shard to a pull request and change no other shard (${JSON.stringify(shards('pull_request', on))} with it, ${JSON.stringify(shards('pull_request', off))} without, for ${JSON.stringify(off)})`);
    }
    for (const event of ['push', 'schedule', 'workflow_dispatch']) {
      if (!all(shards(event, off)) || !same(shards(event, on), shards(event, off))) {
        problems.add(`${file}: outside a pull request the Bot shard must run whatever the bot area says (${event}: ${JSON.stringify(shards(event, on))} with it, ${JSON.stringify(shards(event, off))} without)`);
      }
      if (!none(shards(event, on, { bot: false }))) problems.add(`${file}: a run with bot off (a release run the gate dispatches) must list no Bot shard, whatever the bot area says (${event})`);
    }
  }
  if (!sets.some((outputs) => outputs[BOT_AREA] === true)) problems.add(`${file}: no path turns the bot area on, so a change to the Bot would not run the Bot shard in its pull request`);
  if (failSafe[BOT_AREA] !== false) problems.add(`${file}: the fail-safe answer must leave the bot area off: a pull request whose diff cannot be read is no Bot change, and the push to main runs the Bot shard`);
  for (const [area, forced] of Object.entries(forces)) {
    if (area !== BOT_AREA && forced.includes(BOT_AREA)) problems.add(`${file}: FORCES.${area} must not force the bot area: only a change to the Bot's own paths admits the Bot shard to a pull request`);
  }
  if (!same(forces[BOT_AREA], [])) problems.add(`${file}: FORCES.${BOT_AREA} must be empty: a Bot change turns on no other area`);
  for (const [workflow, jobs] of Object.entries(gates)) {
    for (const [job, areas] of Object.entries(jobs)) {
      if (areas.includes(BOT_AREA)) problems.add(`${file}: JOB_GATES.${workflow}.${job} must not read the bot area: it admits the Linux Bot shard and starts no job`);
    }
  }
  return [...problems];
}
/** A desktop-gpui root's job-level `if:` (gpui, gpui-mac-package, gpui-win-package): SAME_TREE_IF and its areas (JOB_GATES). */
export const gpuiRootIf = (job) => `\${{ !cancelled() && needs.same-tree.outputs.skip != 'true' && (${gateExpression('desktop-gpui', job)}) }}`;
/**
 * WITH_BOT on the changes job's ci-areas.mjs step: off only for a release run dispatched with the input bot off (the
 * release gate's choice when main's push run on the tree has a green or running Bot job). The tier clause keeps a
 * nightly dispatched with bot off from dropping the Bot shard.
 */
export const GPUI_WITH_BOT = "${{ github.event_name != 'workflow_dispatch' || inputs.tier != 'release' || inputs.bot }}";
/** The dispatch input bot (release tier only), exactly. */
const GPUI_BOT_INPUT = { type: 'boolean', default: true, description: "release tier only: run the Bot shards (the release gate turns it off when main's push run on this tree has them)" };
/** The changes job: scripts/ci-areas.mjs on the full history, with the outputs this workflow reads. It needs nothing. */
const GPUI_CHANGES_JOB = {
  'runs-on': 'ubuntu-latest',
  'timeout-minutes': 5,
  permissions: { actions: 'read', contents: 'read' },
  outputs: {
    desktop: '${{ steps.areas.outputs.desktop }}',
    shared: '${{ steps.areas.outputs.shared }}',
    'server-contract': '${{ steps.areas.outputs.server-contract }}',
    code: '${{ steps.areas.outputs.code }}',
    linux_shards: '${{ steps.areas.outputs.linux_shards }}',
  },
  steps: [
    { uses: 'actions/checkout@<commit>', with: { 'fetch-depth': 0, 'persist-credentials': false } },
    // The push base (ruling T4-b): on a push to main only, with the workflow token's actions: read.
    { id: 'base', if: "github.event_name == 'push' && github.ref == 'refs/heads/main'", run: 'node scripts/ci-push-base.mjs', env: { GH_TOKEN: '${{ github.token }}', WORKFLOW_FILE: 'desktop-gpui.yml' } },
    { id: 'areas', run: 'node scripts/ci-areas.mjs', env: { EVENT_NAME: '${{ github.event_name }}', BASE_SHA: '${{ github.event.pull_request.base.sha }}', PUSH_BASE_SHA: '${{ steps.base.outputs.base }}', WITH_BOT: GPUI_WITH_BOT } },
  ],
};
/** desktop-gpui-ok, the workflow's one required check: after every job but nightly-report, green only by OK_NEEDS_STEP (okStepProblems). */
const GPUI_OK = 'desktop-gpui-ok';

/**
 * The problems with desktop-gpui.yml's tiers (pr, nightly, release): triggers, run-name, TIER, concurrency and the Bot
 * shard, including the input bot and the WITH_BOT the changes job's ci-areas.mjs step reads it through.
 */
function gpuiTierProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; }
  const problems = [];
  const on = doc?.on ?? {};
  // No paths or paths-ignore (release split, Task 4): the workflow runs for every change, so desktop-gpui-ok always reports;
  // the changes job decides what runs.
  if (!drSame(Object.keys(on).sort(), ['pull_request', 'push', 'schedule', 'workflow_dispatch']) || !drSame(on.push, { branches: ['main'] }) || on.pull_request !== null) {
    problems.push(`${file}: must trigger on every pull_request and every push to main, with no paths, paths-ignore or other filter at the trigger (area skipping is the changes job's), plus the schedule and workflow_dispatch tiers`);
  }
  if (JSON.stringify(on.schedule) !== JSON.stringify([{ cron: GPUI_NIGHTLY_CRON }])) problems.push(`${file}: must run nightly on schedule cron '${GPUI_NIGHTLY_CRON}' (the nightly tier), and no other schedule`);
  const tier = on.workflow_dispatch?.inputs?.tier;
  if (!tier || tier.type !== 'choice' || JSON.stringify(tier.options) !== JSON.stringify(['nightly', 'release']) || tier.default !== 'nightly') problems.push(`${file}: workflow_dispatch must take the input tier, a choice of nightly and release, default nightly`);
  if (!drSame(Object.keys(on.workflow_dispatch?.inputs ?? {}).sort(), ['bot', 'tier']) || !drSame(on.workflow_dispatch?.inputs?.bot, GPUI_BOT_INPUT)) problems.push(`${file}: workflow_dispatch must take the bot input exactly as ${JSON.stringify(GPUI_BOT_INPUT)} (the release gate turns the Bot shard off with it), beside tier and nothing else`);
  const areas = [doc?.jobs?.changes?.steps].flat().filter((step) => step?.run === 'node scripts/ci-areas.mjs');
  if (areas.length !== 1 || areas[0]?.env?.WITH_BOT !== GPUI_WITH_BOT) problems.push(`${file}: the changes job's ci-areas.mjs step must set WITH_BOT: ${GPUI_WITH_BOT} (only a release run dispatched with bot off drops the Bot shard)`);
  if (doc?.['run-name'] !== `desktop-gpui [\${{ ${GPUI_TIER_EXPR} }}]`) problems.push(`${file}: run-name must be exactly 'desktop-gpui [<tier>]' (the release gate reads the tier from it)`);
  if (doc?.env?.TIER !== `\${{ ${GPUI_TIER_EXPR} }}`) problems.push(`${file}: env.TIER must be the one tier expression (${GPUI_TIER_EXPR}), set at workflow level for every job`);
  if (doc?.concurrency?.group !== `desktop-gpui-\${{ ${GPUI_TIER_EXPR} }}-\${{ github.ref }}`) problems.push(`${file}: the concurrency group must carry the tier, so a nightly or release run never cancels or is cancelled by a pull-request run`);
  problems.push(...otherConcurrencyProblems(doc, file));
  if (doc?.concurrency?.['cancel-in-progress'] !== CANCEL_IN_PROGRESS) problems.push(`${file}: ${CANCEL_RULE}`);
  if (doc?.jobs?.['gpui-linux']?.strategy?.matrix?.shard !== GPUI_SHARDS) problems.push(`${file}: the gpui-linux matrix must be the changes job's shards, or the two Bot shards alone on a main push same-tree skips (${GPUI_SHARDS})`);
  if (doc?.jobs?.['gpui-linux']?.if !== GPUI_LINUX_IF) problems.push(`${file}: job "gpui-linux" must run with \`if: ${GPUI_LINUX_IF}\` (the Bot shard runs on a main push same-tree skips)`);
  return problems;
}

/**
 * The nightly-report job (CI speed plan, Task 4): a red nightly opens the tracking issue, a green one closes it. It runs only in the
 * nightly tier on main (a branch dispatch must not open or close the issue), !cancelled() (so a failed job reports, a cancelled run does not), after every other job, with issues: write as its one write (plus the contents: read
 * its checkout needs, and actions: read for its own run's jobs). The job `if` cannot read `env`, so it repeats the tier's own test.
 */
export const GPUI_NIGHTLY_REPORT_IF = "!cancelled() && github.ref == 'refs/heads/main' && (github.event_name == 'schedule' || (github.event_name == 'workflow_dispatch' && inputs.tier == 'nightly'))";
/**
 * nightly-report's one command. It hands scripts/ci-nightly-issue.mjs the whole needs context, the text the ok jobs' rule
 * reads (OK_NEEDS_STEP), in one quoted argument. The step used to pass `join(needs.*.result, ' ')` unquoted: the shell
 * split it, so an empty result was gone before conclusionOf saw it and the run counted as green.
 */
export const GPUI_NIGHTLY_REPORT_STEP = {
  name: 'Open, update or close the tracking issue',
  env: { GH_TOKEN: '${{ github.token }}', NEEDS: OK_NEEDS_STEP.env.NEEDS, RUN_URL: '${{ github.server_url }}/${{ github.repository }}/actions/runs/${{ github.run_id }}' },
  run: 'node scripts/ci-nightly-issue.mjs --needs "$NEEDS" -- "$RUN_URL"',
};
/** The report script and ci-rerun-starved.mjs, which it asks whether a starved nightly is re-run. */
const GPUI_NIGHTLY_REPORT_FILES = 'scripts/ci-nightly-issue.mjs\nscripts/ci-rerun-starved.mjs\n';
function gpuiNightlyReportProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; }
  const job = doc?.jobs?.['nightly-report'];
  if (!job) return [`${file}: the nightly-report job is missing`];
  const problems = [];
  if (String(job.if ?? '').trim() !== GPUI_NIGHTLY_REPORT_IF) problems.push(`${file}: nightly-report must run with \`if: ${GPUI_NIGHTLY_REPORT_IF}\` (nightly tier only, and also after a failure)`);
  const others = Object.keys(doc.jobs).filter((name) => name !== 'nightly-report');
  const needs = [job.needs].flat().filter(Boolean);
  const missing = others.filter((name) => !needs.includes(name));
  if (missing.length || needs.some((name) => !others.includes(name))) problems.push(`${file}: nightly-report must need every other job (missing: ${missing.join(', ') || 'none'})`);
  const permissions = job.permissions ?? {};
  if (!drSame(permissions, { actions: 'read', contents: 'read', issues: 'write' })) problems.push(`${file}: nightly-report's permissions must be issues: write and nothing broader (actions: read and contents: read)`);
  const checkouts = (Array.isArray(job.steps) ? job.steps : []).filter(isCheckout).map((step) => step.with?.['sparse-checkout']);
  if (!drSame(checkouts, [GPUI_NIGHTLY_REPORT_FILES])) problems.push(`${file}: nightly-report must check out exactly the report script and the one it imports: ${GPUI_NIGHTLY_REPORT_FILES.trim().split('\n').join(', ')}`);
  // One step runs the script, the pinned one: no second call, and no other way for the results to reach it.
  const steps = Array.isArray(job.steps) ? job.steps : [];
  if (!drSame(steps.filter((step) => JSON.stringify(step ?? {}).includes('ci-nightly-issue.mjs') && !isCheckout(step)), [GPUI_NIGHTLY_REPORT_STEP])) {
    problems.push(`${file}: nightly-report must run scripts/ci-nightly-issue.mjs once, on the whole needs context as the ok jobs read it (env NEEDS: ${GPUI_NIGHTLY_REPORT_STEP.env.NEEDS}; run: ${GPUI_NIGHTLY_REPORT_STEP.run}): a list of results that the shell splits loses an empty one`);
  }
  return problems;
}

/**
 * The main-push skip (CI speed plan, Task 6), in desktop-gpui.yml only: server.yml keeps its full run on every main push
 * (Jonas, 2026-11-18), and its release gate takes only main-push or dispatch runs. `check-tree` runs scripts/ci-same-tree.mjs on a
 * push to main only (any other event leaves its output false without calling the API), with actions: read and contents: read and
 * nothing more. `same-tree` carries the decision in its name (`same-tree: skipped` or `same-tree: ran`, which the release gates
 * read) and its output. The roots need only changes and same-tree and run with SAME_TREE_IF narrowed by their areas
 * (gpuiRootIf): unless the run was cancelled, same-tree said skip or the change leaves their areas alone, so a failed or
 * skipped check runs everything. gpui-linux is the one root a skip keeps: on a main push it runs the Bot shard alone
 * (GPUI_LINUX_IF, GPUI_SHARDS). Every other job but changes depends on same-tree, directly or through a root;
 * nightly-report lists both, so a failed check makes the nightly red.
 */
export const SAME_TREE_JOBS = ['check-tree', 'same-tree'];
export const SAME_TREE_IF = "${{ !cancelled() && needs.same-tree.outputs.skip != 'true' }}";
export const SAME_TREE_ROOTS = { 'desktop-gpui.yml': ['gpui', 'gpui-linux', 'gpui-mac-package', 'gpui-win-package'] };
/** Each root's `if:`: SAME_TREE_IF narrowed by its areas (gpuiRootIf), or gpui-linux's own (GPUI_LINUX_IF). */
const sameTreeRootIf = (root) => (root === 'gpui-linux' ? GPUI_LINUX_IF : gpuiRootIf(root));
const ON_MAIN_PUSH = "github.event_name == 'push' && github.ref == 'refs/heads/main'";
const sameTreeCheckJob = (file) => ({
  'runs-on': 'ubuntu-latest',
  'timeout-minutes': 10,
  permissions: { actions: 'read', contents: 'read' },
  outputs: { skip: "${{ steps.tree.outputs.skip == 'true' && 'true' || 'false' }}" },
  steps: [
    { if: ON_MAIN_PUSH, uses: 'actions/checkout@<commit>', with: { 'persist-credentials': false, 'sparse-checkout': 'scripts/ci-same-tree.mjs\nscripts/server-release-gate.mjs\nscripts/ci-nightly-issue.mjs\nscripts/ci-rerun-starved.mjs\n', 'sparse-checkout-cone-mode': false } },
    { id: 'tree', if: ON_MAIN_PUSH, run: 'node scripts/ci-same-tree.mjs', env: { GH_TOKEN: '${{ github.token }}', WORKFLOW_FILE: file } },
  ],
});
export const SAME_TREE_JOB = {
  name: "same-tree: ${{ needs.check-tree.outputs.skip == 'true' && 'skipped' || 'ran' }}",
  needs: ['check-tree'],
  'runs-on': 'ubuntu-latest',
  'timeout-minutes': 2,
  outputs: { skip: "${{ needs.check-tree.outputs.skip == 'true' && 'true' || 'false' }}" },
  steps: [{ run: 'echo "skip=$SKIP"', env: { SKIP: '${{ needs.check-tree.outputs.skip }}' } }],
};
function sameTreeProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; } // the caller's other checks report an unparsable file
  const jobs = doc?.jobs ?? {};
  const problems = [];
  if (!sameJob(jobs['check-tree'], sameTreeCheckJob(file))) problems.push(`${file}: check-tree must be exactly the same-tree check: scripts/ci-same-tree.mjs with WORKFLOW_FILE: ${file} on a push to main only, actions: read and contents: read`);
  if (!drSame(jobs['same-tree'], SAME_TREE_JOB)) problems.push(`${file}: same-tree must be named "same-tree: skipped" or "same-tree: ran" by check-tree's output, need only check-tree and pass its skip on`);
  const needsOf = (name) => [jobs[name]?.needs ?? []].flat();
  for (const root of SAME_TREE_ROOTS[file]) {
    if (!drSame(needsOf(root), ['changes', 'same-tree']) || jobs[root]?.if !== sameTreeRootIf(root)) problems.push(`${file}: job "${root}" must need only changes and same-tree and run with \`if: ${sameTreeRootIf(root)}\` (a failed check runs it; only skip=true or its areas skip it)`);
  }
  // Every job waits for same-tree, so none does work on a push that skips. changes only reads the diff.
  const reaches = (name, seen = new Set()) => name === 'same-tree' || (!seen.has(name) && (seen.add(name), needsOf(name).some((n) => reaches(n, seen))));
  for (const name of Object.keys(jobs)) {
    if (['ci-watchdog', 'check-tree', 'same-tree', 'changes'].includes(name)) continue;
    if (!reaches(name)) problems.push(`${file}: job "${name}" must depend on same-tree, directly or through ${SAME_TREE_ROOTS[file].join(' or ')}`);
  }
  return problems;
}

/**
 * The area gating of desktop-gpui.yml (release split, Task 4): exactly REQUIRED_JOBS['desktop-gpui'], the changes job as
 * pinned, and desktop-gpui-ok, the required check, shaped like server-ok: job-level `if: always()`, every job but
 * nightly-report in its needs, green only when each ended success or skipped and one succeeded (OK_NEEDS_STEP). A skipped
 * job (an area the change does not touch) counts as passed, so the check always reports. No line may carry a fail-open
 * escape hatch (FORBIDDEN), but for the ok job's `if: always()` and the sccache statistics step.
 */
function gpuiAreaProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; }
  const jobs = doc?.jobs ?? {};
  const problems = [];
  const required = REQUIRED_JOBS['desktop-gpui'];
  for (const name of required) if (!(name in jobs)) problems.push(`${file}: missing job "${name}"`);
  for (const name of Object.keys(jobs)) if (!required.includes(name)) problems.push(`${file}: job "${name}" does not belong to the desktop-gpui workflow (REQUIRED_JOBS['desktop-gpui'])`);
  if (!sameJob(jobs.changes, GPUI_CHANGES_JOB)) problems.push(`${file}: the changes job must be exactly scripts/ci-push-base.mjs (push to main) and scripts/ci-areas.mjs on the full history, needing nothing, with actions: read and the outputs desktop, shared, server-contract, code and linux_shards`);
  const ok = jobs[GPUI_OK];
  if (ok) {
    const others = Object.keys(jobs).filter((name) => name !== GPUI_OK && name !== 'nightly-report');
    const needs = [ok.needs ?? []].flat();
    if (needs.length !== others.length || new Set(needs).size !== needs.length || others.some((name) => !needs.includes(name))) {
      problems.push(`${file}: job "${GPUI_OK}" must list every other job but nightly-report exactly once in its needs: (missing: ${others.filter((name) => !needs.includes(name)).join(', ') || 'none'})`);
    }
    if (ok.if !== 'always()') problems.push(`${file}: job "${GPUI_OK}" must carry the job-level if: always(), or it is skipped when a job fails and the required check never reports`);
    problems.push(...okStepProblems(ok, GPUI_OK, file));
  }
  const lines = text.split('\n');
  let currentJob = null;
  lines.forEach((line, i) => {
    const jobKey = /^ {2}([A-Za-z0-9_-]+):\s*$/.exec(line);
    if (jobKey !== null) currentJob = jobKey[1];
    for (const { re, what } of FORBIDDEN) {
      if (what === 'if: always()' && currentJob === GPUI_OK && line === '    if: always()') continue;
      if (what === 'if: always()' && line === '        if: always()' && lines[i + 1] === '        run: sccache --show-stats') continue;
      if (re.test(line)) problems.push(`${file}:${i + 1}: forbidden "${what}" — CI is fail-closed (R22)`);
    }
  });
  return problems;
}

export function checkDesktopGpuiWorkflow(root) {
  const file = 'desktop-gpui.yml';
  let text;
  try { text = readFileSync(join(root, '.github', 'workflows', file), 'utf8'); } catch { return [`${file}: missing`]; }
  const problems = [];
  // Compare each pinned step with the steps of the job it belongs to (GPUI_PIN_JOBS), indentation removed: the gpui job
  // (three OSes) runs the freshness tests, the gpui-linux job's shards the real-server tests, and both build the test host.
  const split = text.indexOf('\n  gpui-linux:\n');
  const jobText = { gpui: split < 0 ? text : text.slice(0, split), 'gpui-linux': split < 0 ? '' : text.slice(split) };
  const unindent = (t) => t.split('\n').map((l) => l.replace(/^ {6}/, '')).join('\n');
  for (const [name, step] of Object.entries(GPUI_PINNED_STEPS)) {
    for (const job of GPUI_PIN_JOBS[name] ?? ['gpui-linux']) {
      // To the end of its last line, so nothing (`|| echo …`) can be appended to the step's last command.
      if (!`${unpinned(unindent(jobText[job]))}\n`.includes(`${step}\n`)) problems.push(`${file}: the ${name} step must be exactly (job ${job}):\n${step}`);
    }
  }
  // Every integration-test file with an ignored test is run by a `cargo test -p <crate> [--test <file>] ... --ignored` line in the Linux
  // ignored or media step's run block (comments stripped, so a commented-out line or a disabled step does not count), so a suite a
  // Wave 1 task adds cannot be ignored everywhere without this check saying so. The controller appends the line as each test file merges.
  const runLines = gpuiIgnoredRunLines(text);
  for (const [dir, crate] of GPUI_IGNORED_TEST_DIRS) {
    const entries = [];
    try {
      for (const e of readdirSync(join(root, dir), { withFileTypes: true })) {
        if (e.isFile() && e.name.endsWith('.rs')) entries.push([e.name.slice(0, -3), `${dir}/${e.name}`]);
        else if (e.isDirectory()) entries.push([e.name, `${dir}/${e.name}/main.rs`]); // tests/<name>/main.rs is the test target <name>
      }
    } catch { continue; }
    for (const [name, rel] of entries) {
      let source;
      try { source = liveIgnoreSource(readFileSync(join(root, rel), 'utf8')); } catch { continue; }
      if (GPUI_IGNORED_BY_HAND.has(rel) || !/#\[\s*(?:ignore\b|cfg_attr\([^\]]*\bignore\b)/.test(source)) continue;
      const forCrate = runLines.filter((l) => l.includes(`cargo test -p ${crate} `));
      // A run with no --test filter runs every ignored test of the crate.
      const ran = forCrate.some((l) => !/--test\s/.test(l)) || forCrate.some((l) => new RegExp(`--test ${name}(\\s|$)`).test(l));
      if (!ran) problems.push(`${file}: ${rel} has ignored tests but no \`cargo test -p ${crate} --test ${name} ... -- --ignored\` line in a Linux ignored step runs them`);
    }
  }
  problems.push(...gpuiMacPackageProblems(text, file));
  problems.push(...bareHdiutilProblems(text, file));
  problems.push(...hdiutilHelperProblems(root));
  problems.push(...gpuiTierProblems(text, file));
  problems.push(...botShardProblems());
  problems.push(...gpuiNightlyReportProblems(text, file));
  problems.push(...gpuiShareFrameRateProblems(text, file));
  problems.push(...sameTreeProblems(text, file));
  problems.push(...gpuiAreaProblems(text, file));
  // The macOS CI plan, Task 6: DILLA_PARITY_MEASURE turns every parity comparison into a printed MEASURE line that always
  // passes (gpui-proofs.yml's manual mac-parity-measure job sets it). A CI gate must never set it.
  if (/DILLA_PARITY_MEASURE/.test(text)) problems.push(`${file}: DILLA_PARITY_MEASURE skips every parity comparison; it belongs to gpui-proofs.yml's measurement job only`);
  // The Go and WASI build runs before the cargo test run that reads DILLA_TESTHOST, so the real-server tests find it.
  if (text.indexOf('Build the test host and the WASI core') > text.indexOf('cargo test $GPUI_CRATES')) problems.push(`${file}: the test host must be built before the cargo test run`);
  problems.push(...gpuiWinPackageProblems(text, file));
  problems.push(...gpuiAptInstallProblems(text, root, file));
  problems.push(...gpuiNoNpmProblems(text, file));
  return problems;
}

/**
 * The Linux dependency install never stalls (ci-speed Task 7). Run 44253915661: two legs sat 20 and 27 minutes in "Install the
 * GPUI build dependencies" because the runner's regional mirror served the same 310 MB at 191-260 kB/s; apt never failed, so
 * nothing retried. Pinned: every such step retries through retry-on.mjs on the mirror patterns (5 attempts, 10 s apart), and
 * scripts/ci-apt-install.sh, when DILLA_APT_FETCH_TIMEOUT is set (600 s, desktop-gpui.yml only), bounds only `apt-get update`
 * and `install --download-only` with `timeout` (reported as "Unable to fetch", a retried pattern), repairs an interrupted
 * dpkg first, and runs the real install unbounded so dpkg is never killed. Without the variable it is the plain unbounded
 * update + install the release workflows always ran (they must not set it).
 */
export const GPUI_APT_STEP_RUN = "node scripts/retry-on.mjs --attempts 5 --wait 10 --pattern 'Temporary failure resolving|Could not resolve|Failed to fetch|Unable to fetch' -- bash scripts/ci-apt-install.sh";
export const GPUI_APT_FETCH_TIMEOUT = '600';
export const GPUI_APT_SCRIPT_LINES = [
  // The image's packages.microsoft.com source is dropped before any update (its 403 failed run 48794135767).
  'bash "$(dirname "${BASH_SOURCE[0]}")/ci-apt-sources.sh"',
  'if [ -z "${DILLA_APT_FETCH_TIMEOUT:-}" ]; then',
  'sudo apt-get update',
  'sudo apt-get install -y "$@"',
  'fetch_limit="${DILLA_APT_FETCH_TIMEOUT}"',
  'update_limit=90',
  'apt_opts=(-o Acquire::Retries=3 -o Acquire::http::Timeout=20 -o Acquire::https::Timeout=20)',
  'timeout --kill-after=10 "$limit" "$@" || code=$?',
  'echo "ci-apt-install: Unable to fetch: apt-get ${label} did not finish within ${limit} s (mirror too slow); a retry resumes from the downloaded files" >&2',
  'sudo dpkg --configure -a',
  'bounded update "$update_limit" sudo apt-get "${apt_opts[@]}" update',
  'bounded download "$fetch_limit" sudo apt-get "${apt_opts[@]}" install -y --download-only "$@"',
  // The real install runs from the cache with no timeout: dpkg is never killed.
  'sudo apt-get "${apt_opts[@]}" install -y "$@"',
];
/**
 * The system fonts the golden screens of the gpui-linux shards are drawn with, installed by name (until 2026-12-25 they
 * came as a side effect of `playwright install --with-deps`). The emoji face: without it tests/reactions.rs's two Noto
 * tests skip themselves and the emoji screens lose their glyphs. Three of the others hold katakana (IPA Gothic,
 * Unifont, WenQuanYi Zen Hei; FreeFont has none and is on the renderer's common fallback list): the ツ of /shrug's row
 * (tests/bot.rs `commands/picker-open`, tests/threads.rs `command-list{,-b}`) is in no face the app embeds and not in the
 * runner image's DejaVu or Liberation, and where that row is cut follows the fallback face (parity/TOLERANCES.md, ruling R15).
 */
export const GPUI_RENDER_FONTS = ['fonts-noto-color-emoji', 'fonts-freefont-ttf', 'fonts-ipafont-gothic', 'fonts-unifont', 'fonts-wqy-zenhei'];
/** `package-` tells apt not to install it: fonts-ipafont-gothic recommends it, and it would be one more katakana face to pick. */
export const GPUI_RENDER_FONT_LEFT_OUT = 'fonts-ipafont-mincho-';
/** An npm install (or setup-node's npm cache) in desktop-gpui.yml: none of its node commands imports a package. */
function gpuiNoNpmProblems(text, file) {
  let doc;
  try { doc = yaml.load(text); } catch { return []; }
  const problems = [];
  for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
    for (const step of job?.steps ?? []) {
      if (/\bnpm\s+(?:ci|i|install|exec)\b|\bnpx\b/.test(String(step?.run ?? '')) || step?.with?.cache !== undefined) problems.push(`${file}: job "${name}" must not install npm packages or cache them: no node command of this workflow imports one`);
    }
  }
  return problems;
}
function gpuiAptInstallProblems(text, root, file) {
  const problems = [];
  let doc;
  try { doc = yaml.load(text); } catch { return problems; }
  let steps = 0;
  const linuxInstall = doc?.jobs?.['gpui-linux']?.steps?.find((step) => step?.name === 'Install the GPUI build dependencies');
  const installed = String(linuxInstall?.run ?? '').split(/\s+/);
  for (const font of GPUI_RENDER_FONTS) if (!installed.includes(font)) problems.push(`${file}: gpui-linux's "Install the GPUI build dependencies" must install ${font} (the golden screens are drawn with it)`);
  if (!installed.includes(GPUI_RENDER_FONT_LEFT_OUT)) problems.push(`${file}: gpui-linux's "Install the GPUI build dependencies" must leave out a recommended font with ${GPUI_RENDER_FONT_LEFT_OUT}`);
  for (const job of Object.values(doc?.jobs ?? {})) {
    for (const step of job?.steps ?? []) {
      if (step?.name !== 'Install the GPUI build dependencies' || typeof step.run !== 'string') continue;
      steps++;
      if (step.env?.DILLA_APT_FETCH_TIMEOUT !== GPUI_APT_FETCH_TIMEOUT) problems.push(`${file}: "Install the GPUI build dependencies" must set env DILLA_APT_FETCH_TIMEOUT: '${GPUI_APT_FETCH_TIMEOUT}' (the opt-in bound on the apt download only)`);
      if (!step.run.replace(/\s+/g, ' ').startsWith(GPUI_APT_STEP_RUN)) problems.push(`${file}: "Install the GPUI build dependencies" must start with \`${GPUI_APT_STEP_RUN}\` (a bounded, retried install)`);
    }
  }
  if (steps === 0) problems.push(`${file}: no "Install the GPUI build dependencies" step`);
  for (const other of ['desktop-release.yml', 'gpui-proofs.yml']) {
    let otherText = '';
    try { otherText = readFileSync(join(root, '.github', 'workflows', other), 'utf8'); } catch { /* absent in a fixture */ }
    if (otherText.includes('DILLA_APT_FETCH_TIMEOUT')) problems.push(`${other}: must not set DILLA_APT_FETCH_TIMEOUT (release installs stay the plain unbounded apt commands)`);
  }
  let script;
  try { script = readFileSync(join(root, 'scripts', 'ci-apt-install.sh'), 'utf8'); } catch { return [...problems, 'scripts/ci-apt-install.sh: missing']; }
  const lines = script.split('\n').map((l) => l.trim());
  for (const want of GPUI_APT_SCRIPT_LINES) if (!lines.includes(want)) problems.push(`scripts/ci-apt-install.sh must keep this line (it bounds each apt call so a slow mirror fails and retries): ${want}`);
  return problems;
}

/**
 * The gpui-win-package job (GPUI release plan, Task 13): the Windows installer built and exercised on windows-latest, keyless.
 * Pinned: beta.5's installer by SHA-256 and electron-builder's uninstall GUID (the same value scripts/desktop-gpui-package-win.test.mjs
 * derives and dilla.iss reads), the static CRT, the pinned libwebrtc, the release build and the script, and the order of the
 * plan's Verify list (install beta.5, build, setup over it, takeover assertions, silent uninstall), with no secrets or environment.
 */
export const GPUI_WIN_PACKAGE_SHA256 = '0cf2c3ad5c94b9cd4aa21956e6d37209dafe06fa525fcd7866240379fadcf1bb';
export const GPUI_WIN_PACKAGE_GUID = 'f6db60e4-10df-5b69-9206-408d5f2cebe9';
export const GPUI_WIN_PACKAGE_STEPS = [
  'run: echo "RUSTFLAGS=-C target-feature=+crt-static" >> "$GITHUB_ENV"',
  'bash scripts/fetch-libwebrtc.sh x86_64-pc-windows-msvc "$RUNNER_TEMP/libwebrtc"',
  'printf \'%s  %s\\n\' "$BETA5_WIN_SHA256" "$RUNNER_TEMP/dilla-0.1.0-beta.5-win-x64.exe" | sha256sum --check --strict',
  "-ArgumentList '/S'",
  'run: cargo build -p dilla-desktop --release --locked',
  '& scripts/desktop-gpui-package-win.ps1 -Version $version -Binary target/release/dilla-desktop.exe -OutDir dist',
  "if ($out -match 'VCRUNTIME140')",
  "'/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART'",
  'takeover-sentinel.txt',
  '--version',
  'System.AppUserModel.ID',
  'unins000.exe',
  // The dilla: scheme: registered after setup, gone after uninstall (D12 superseded 2026-11-16).
  "the dilla: protocol is not registered",
  "the dilla: protocol registration is left",
];
function gpuiWinPackageProblems(text, file) {
  const fail = (message) => [`${file}: gpui-win-package ${message}`];
  let doc;
  try { doc = yaml.load(text); } catch (error) { return fail(`workflow is invalid YAML (${error.message.split('\n')[0]})`); }
  const job = doc?.jobs?.['gpui-win-package'];
  if (!job) return fail('job is missing');
  const problems = [];
  if (job['runs-on'] !== 'windows-latest') problems.push(...fail('runs on windows-latest'));
  // Independent of the other build jobs: it needs only changes and same-tree, and runs unless that skipped the run or the
  // change leaves the desktop alone (sameTreeProblems).
  if (job.if !== gpuiRootIf('gpui-win-package')) problems.push(...fail(`runs independently of the other jobs (if: ${gpuiRootIf('gpui-win-package')})`));
  if (Object.hasOwn(job, 'environment') || !drSame(job.needs, ['changes', 'same-tree']) || Object.hasOwn(job, 'permissions')) problems.push(...fail('is keyless: no environment or permissions, and needs only changes and same-tree'));
  if (stringsOf(job).some((held) => NAMES_SECRETS.test(held))) problems.push(...fail('reads no secret'));
  if (job.env?.BETA5_WIN_SHA256 !== GPUI_WIN_PACKAGE_SHA256) problems.push(...fail(`pins beta.5's win-x64 installer to SHA-256 ${GPUI_WIN_PACKAGE_SHA256}`));
  if (job.env?.BETA5_UNINSTALL_GUID !== GPUI_WIN_PACKAGE_GUID) problems.push(...fail(`names beta.5's uninstall GUID ${GPUI_WIN_PACKAGE_GUID}`));
  const steps = job.steps ?? [];
  const body = (step) => [step?.run, step?.uses].filter((v) => typeof v === 'string').join('\n');
  const all = steps.map(body).join('\n');
  for (const pin of GPUI_WIN_PACKAGE_STEPS) {
    if (!all.includes(pin.replace(/^run: /, '')) || (pin.startsWith('run: ') && !steps.some((s) => s?.run === pin.slice(5)))) problems.push(...fail(`lost its pinned step: ${pin}`));
  }
  // The plan's Verify order: beta.5 installed, then the build, then the setup over it, then the checks, the uninstall last.
  const at = (needle) => steps.findIndex((s) => body(s).includes(needle));
  const order = ["-ArgumentList '/S'", 'run: cargo build'.slice(5), 'desktop-gpui-package-win.ps1 -Version', "'/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', \"/LOG=", 'the takeover deleted beta.5', 'unins000.exe'].map(at);
  const sorted = order.every((v, i) => v >= 0 && (i === 0 || order[i - 1] <= v));
  if (!sorted) problems.push(...fail('runs install beta.5, build, package, setup, takeover checks and uninstall in that order'));
  for (const step of steps) {
    if (isCheckout(step) && step.with?.['persist-credentials'] !== false) problems.push(...fail('checks out with persist-credentials: false'));
  }
  problems.push(...gpuiWinMsixProblems(steps, fail));
  return problems;
}

/**
 * The MSIX steps of gpui-win-package (Windows Store plan, Task 4), after the Inno smoke (which stays while the installer
 * exists): package the MSIX from the job's release binary and version, then smoke it with scripts/desktop-gpui-msix-smoke.ps1
 * (a throwaway self-signed certificate trusted on the runner only, Add-AppxPackage, --version and --self-check through the
 * dilla.exe alias, the protocol, startup task and Start entry, a launch, Remove-AppxPackage). The smoke runs in Windows
 * PowerShell 5.1, where the Appx, PKI and StartLayout modules load natively. Neither step names a secret, a var or a token:
 * the job stays keyless (no id-token, no MS_STORE_* vars; those belong to the release's Store submission).
 */
export const GPUI_WIN_MSIX_STEPS = {
  'Package the MSIX': {
    shell: 'pwsh',
    run: '& scripts/desktop-gpui-package-msix.ps1 -Version $env:DILLA_VERSION -Binary target/release/dilla-desktop.exe -OutDir "$env:RUNNER_TEMP\\msix"',
  },
  'MSIX smoke': {
    shell: 'powershell',
    // A hung Add-AppxPackage, Remove-AppxPackage or Get-StartApps must not hold the runner for the job's 120 minutes.
    timeoutMinutes: 15,
    run: '& scripts/desktop-gpui-msix-smoke.ps1 -Msix "$env:RUNNER_TEMP\\msix\\dilla-$env:DILLA_VERSION-win-x64.msix" -Version $env:DILLA_VERSION',
  },
};
function gpuiWinMsixProblems(steps, fail) {
  const problems = [];
  const index = {};
  for (const [name, want] of Object.entries(GPUI_WIN_MSIX_STEPS)) {
    index[name] = steps.findIndex((s) => s?.name === name);
    const step = steps[index[name]];
    if (!step) { problems.push(...fail(`has no step "${name}"`)); continue; }
    if (step.shell !== want.shell || typeof step.run !== 'string' || step.run.trim() !== want.run) problems.push(...fail(`step "${name}" must run, in shell: ${want.shell}: ${want.run}`));
    if (step['timeout-minutes'] !== want.timeoutMinutes) problems.push(...fail(want.timeoutMinutes === undefined ? `step "${name}" has no timeout-minutes of its own` : `step "${name}" must have timeout-minutes: ${want.timeoutMinutes}`));
    if (Object.hasOwn(step, 'if') || Object.hasOwn(step, 'continue-on-error')) problems.push(...fail(`step "${name}" must fail the job: no if or continue-on-error`));
    if (expressionsIn(step).some((expr) => /\b(?:secrets|vars|token)\b/i.test(expr)) || /MS_STORE_/i.test(JSON.stringify(step))) problems.push(...fail(`step "${name}" names no secret, var or token`));
  }
  // After the Inno smoke's last step (the silent uninstall), then the package, then the smoke.
  const inno = steps.findIndex((s) => typeof s?.run === 'string' && s.run.includes('unins000.exe'));
  const pkg = index['Package the MSIX'];
  const smoke = index['MSIX smoke'];
  if (pkg >= 0 && smoke >= 0 && !(inno >= 0 && inno < pkg && pkg < smoke)) problems.push(...fail('runs the MSIX steps after the Inno smoke, package then smoke'));
  return problems;
}

/**
 * desktop-release.yml (GPUI release plan, Milestone 1; renamed by the release split): a desktop-v* or desktop-gpui-v*
 * tag run, so the tag's own workflow file.
 * Pinned: the tag gate (tag shape, ref, main ancestry, the Windows bridge pin's check, a green nightly or release desktop-gpui run on its tree, Cargo version, no release yet), a
 * clean build (no cache action or setup cache, `--locked`, default features only, pinned libwebrtc), the glibc and
 * release-binary guards, the pinned packaging tools, attestations over exactly the five assets, the smoke job before
 * publishing, and a draft release it never publishes (desktop-sign.yml completes and publishes it). No secret and
 * no environment anywhere (review focus 3).
 */
export const GPUI_RELEASE_JOBS = ['tag', 'build-linux', 'smoke', 'publish'];
export const GPUI_RELEASE_NEEDS = { 'build-linux': ['tag'], smoke: ['tag', 'build-linux'], publish: ['tag', 'build-linux', 'smoke'] };
export const GPUI_RELEASE_ASSET_EXTS = ['AppImage', 'tar.gz', 'deb', 'rpm', 'aur.tar.gz'];
export const GPUI_SMOKE_CHECKS = ['ubuntu-deb', 'debian-deb', 'fedora-rpm', 'arch-aur', 'ubuntu-upgrade', 'fedora-upgrade', 'launch'];
export const GPUI_RELEASE_STEPS = {
  tag: [
    // Both tag formats from 0.2.0 on; the D9 dry run only as desktop-gpui-v0.0.0-alpha.0 (a desktop-v* tag cannot be deleted).
    '[[ "$tag" =~ ^(desktop-gpui-v|desktop-v)((0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)-alpha\\.(0|[1-9][0-9]*))$ ]]',
    'if [ "${BASH_REMATCH[3]}" = 0 ] && [[ "${BASH_REMATCH[4]}" = [01] ]] && [ "$tag" != desktop-gpui-v0.0.0-alpha.0 ]; then',
    'echo "tag=$tag" >> "$GITHUB_OUTPUT"',
    'test "$GITHUB_REF" = "refs/tags/$tag"',
    'git merge-base --is-ancestor "$GITHUB_SHA" origin/main',
    'run: node scripts/desktop-gpui-win-bridge.mjs check --pin clients/desktop/packaging/windows/bridge.json',
    'run: node scripts/server-release-gate.mjs --workflow=desktop-gpui "$TAG_SHA"',
    'cargo metadata --no-deps --format-version 1 --locked',
    'test "$cargo_version" = "$VERSION"',
    'if gh release view "$TAG" >/dev/null 2>&1; then',
    // The notes are written first: every desktop release but the dry-run version has docs/releases/desktop/<version>.md.
    'if [ "$VERSION" != 0.0.0-alpha.0 ] && [ ! -f "docs/releases/desktop/$VERSION.md" ]; then',
  ],
  'build-linux': [
    'test "$(git rev-parse HEAD)" = "$SHA"',
    'run: bash scripts/fetch-libwebrtc.sh x86_64-unknown-linux-gnu "$RUNNER_TEMP/libwebrtc" >> "$GITHUB_ENV"',
    'run: cargo build --release --locked -p dilla-desktop',
    'test "$got" = "Dilla $VERSION (${SHA:0:12})"',
    'bash scripts/check-glibc-max.sh 2.39 target/release/dilla-desktop',
    'bash scripts/check-desktop-release-binary.sh target/release/dilla-desktop',
    'run: node scripts/desktop-gpui-linux-deps.mjs target/release/dilla-desktop',
    'bash scripts/install-ci-tool.sh appimagetool',
    'bash scripts/install-ci-tool.sh appimage-runtime',
    'bash scripts/install-ci-tool.sh nfpm',
    'bash scripts/desktop-gpui-package-linux.sh "$VERSION" target/release/dilla-desktop dist "$TAG"',
    'sha256sum --check --strict SHA256SUMS',
  ],
  smoke: [
    'sha256sum --check --strict SHA256SUMS',
    'docker run --rm -e DILLA_RELEASE_TAG -v "$PWD:/w:ro" -w /w "$IMAGE" bash scripts/desktop-gpui-smoke-linux.sh "$CHECK" "$VERSION" dist beta5',
  ],
  publish: [
    'sha256sum --check --strict SHA256SUMS',
    'if [ -f "docs/releases/desktop/$VERSION.md" ]; then args+=("docs/releases/desktop/$VERSION.md"); fi',
    'node scripts/desktop-gpui-release-notes.mjs "${args[@]}" > "$RUNNER_TEMP/notes.md"',
    'gh release create "$TAG" --verify-tag --draft --prerelease',
    'gh release download "$TAG" --dir "$RUNNER_TEMP/check"',
    'cmp SHA256SUMS "$GITHUB_WORKSPACE/dist/SHA256SUMS"',
  ],
};
const GPUI_RELEASE_PERMISSIONS = {
  // actions: write dispatches the release-tier desktop-gpui run; issues: read sees the open ci-nightly issue (Task 5).
  tag: { contents: 'read', actions: 'write', issues: 'read' },
  'build-linux': { contents: 'read', 'id-token': 'write', attestations: 'write' },
  publish: { contents: 'write' },
};

/**
 * The tag job's check of the Windows bridge pin (backlog R5), whole: its keys, its env (the run's own token, which that
 * job may only read contents with) and its command. It is the job's third step, right after the tag is checked: before
 * the gate, which may start a full desktop-gpui run and wait for it, and before any build.
 */
export const GPUI_RELEASE_BRIDGE_STEP = {
  name: 'The Windows bridge pin is a published setup',
  env: { GH_TOKEN: '${{ github.token }}' },
  run: 'node scripts/desktop-gpui-win-bridge.mjs check --pin clients/desktop/packaging/windows/bridge.json',
};

/** The tag job's tag, which the build's AUR recipe and the smoke test's recipe check download from. */
export const GPUI_RELEASE_TAG = '${{ needs.tag.outputs.tag }}';

export function checkDesktopGpuiReleaseWorkflow(root) {
  const file = 'desktop-release.yml';
  const problems = [];
  const fail = (message) => problems.push(`${file}: ${message}`);
  let text, doc;
  try {
    text = readFileSync(join(root, '.github', 'workflows', file), 'utf8');
    doc = yaml.load(text);
  } catch (error) { return [`${file}: ${error.code === 'ENOENT' ? 'missing' : `invalid YAML (${error.message.split('\n')[0]})`}`]; }
  const code = text.replace(/^\s*#.*$/gm, '');
  const allLines = text.split('\n');
  allLines.forEach((line, i) => {
    checkActionReference(line, file, i + 1, problems);
    for (const { re, what } of FORBIDDEN) {
      if (what === 'continue-on-error' && isFirstAttestation(allLines, i)) continue;
      if (re.test(line)) problems.push(`${file}:${i + 1}: forbidden "${what}" — a release is fail-closed (R22)`);
    }
  });
  problems.push(...inputExpansionProblems(text, doc, file), ...runExpansionProblems(doc, file));
  if (!drSame(doc?.on?.push, { tags: ['desktop-gpui-v*', 'desktop-v*'] })) fail("must run on a push of tags 'desktop-gpui-v*' and 'desktop-v*' only");
  if (Object.keys(doc?.on ?? {}).some((event) => !['push', 'workflow_dispatch'].includes(event))) fail('runs only on a tag push and workflow_dispatch');
  if (!drSame(doc?.on?.workflow_dispatch?.inputs?.tag?.required, true)) fail('workflow_dispatch takes a required tag input');
  if (!drSame(doc?.permissions, { contents: 'read' })) fail('the workflow permissions must be exactly contents: read');
  if (doc?.concurrency?.['cancel-in-progress'] !== false) fail('a release run is never cancelled by another (cancel-in-progress: false)');
  for (const expr of expressionsOf(text, doc)) {
    if (NAMES_SECRETS.test(expr)) fail(`names secrets (\${{${expr}}}); a tag run's workflow file reads no secret`);
  }
  if (/\bsecrets\s*[.[]/i.test(code)) fail('names secrets; a tag run\'s workflow file reads no secret');
  if (/uses:\s*actions\/cache[@/]/.test(code)) fail('restores or saves a cache; the release build is clean');
  const jobs = doc?.jobs ?? {};
  if (!drSame(Object.keys(jobs), GPUI_RELEASE_JOBS)) fail(`jobs must be exactly ${GPUI_RELEASE_JOBS.join(', ')}, in that order`);
  const stepText = (job) => (job?.steps ?? []).map((step) => [step?.name, step?.run, step?.uses, ...Object.values(step?.with ?? {})].filter((v) => typeof v === 'string').join('\n')).join('\n');
  for (const [name, job] of Object.entries(jobs)) {
    if (Object.hasOwn(job ?? {}, 'environment')) fail(`job "${name}" enters an environment; a tag run's workflow file is the tag's, so it holds none (M2 signs on main)`);
    if (typeof job?.if === 'string' && STATUS_CHECK.test(job.if)) fail(`job "${name}" has a job-level if: with a status check (${job.if}), which runs it past a failed need`);
    const needs = [job?.needs ?? []].flat();
    if (Object.hasOwn(GPUI_RELEASE_NEEDS, name) && !drSame([...needs].sort(), [...GPUI_RELEASE_NEEDS[name]].sort())) fail(`job "${name}" must need exactly ${GPUI_RELEASE_NEEDS[name].join(', ')}`);
    const perms = job?.permissions;
    if (Object.hasOwn(GPUI_RELEASE_PERMISSIONS, name) ? !drSame(perms, GPUI_RELEASE_PERMISSIONS[name]) : perms !== undefined) {
      fail(`job "${name}" permissions must be ${JSON.stringify(GPUI_RELEASE_PERMISSIONS[name] ?? 'the workflow\'s (contents: read)')}`);
    }
    for (const step of job?.steps ?? []) {
      if (isCheckout(step) && Object.hasOwn(step.with ?? {}, 'ref')) fail(`job "${name}" checks out ref ${step.with.ref}; a release builds the tagged commit only`);
      if (isCheckout(step) && step.with?.['persist-credentials'] !== false) fail(`job "${name}" keeps the checkout's credentials; set persist-credentials: false`);
      if (typeof step?.uses === 'string' && /^actions\/setup-(node|go)@/.test(step.uses) && Object.hasOwn(step.with ?? {}, 'cache')) fail(`job "${name}" turns on ${step.uses.split('@')[0]}'s cache; the release build is clean`);
    }
    const steps = stepText(job);
    for (const pin of GPUI_RELEASE_STEPS[name] ?? []) {
      if (!steps.includes(pin.replace(/^run: /, '')) || (pin.startsWith('run: ') && !(job?.steps ?? []).some((s) => s?.run === pin.slice(5)))) fail(`job "${name}" lost its pinned step: ${pin}`);
    }
  }
  // The bridge pin is checked once, right after the tag and before anything is built.
  const tagSteps = jobs.tag?.steps ?? [];
  const bridgeChecks = tagSteps.filter((s) => typeof s?.run === 'string' && s.run.includes('desktop-gpui-win-bridge.mjs')).length;
  if (!(isCheckout(tagSteps[0]) && tagSteps[1]?.id === 'tag' && drSame(tagSteps[2], GPUI_RELEASE_BRIDGE_STEP) && bridgeChecks === 1)) {
    fail(`job "tag" runs the bridge pin check once, as its third step (after the checkout and the tag's check), exactly: ${JSON.stringify(GPUI_RELEASE_BRIDGE_STEP)}`);
  }
  // The gate step dispatches its release-tier run on the validated tag (CI speed, Task 5).
  const gateStep = (jobs.tag?.steps ?? []).find((s) => s?.run === 'node scripts/server-release-gate.mjs --workflow=desktop-gpui "$TAG_SHA"');
  if (gateStep && gateStep.env?.RELEASE_TAG !== '${{ steps.tag.outputs.tag }}') fail('the gate step must pass RELEASE_TAG: ${{ steps.tag.outputs.tag }} (the tag it dispatches the release-tier run on)');
  // The release split: the AUR recipe downloads from the tag job's tag, never one rebuilt from a prefix.
  if (jobs['build-linux']?.env?.TAG !== GPUI_RELEASE_TAG) fail(`build-linux must set env TAG: ${GPUI_RELEASE_TAG} (the AUR recipe's download tag)`);
  const smokeRun = (jobs.smoke?.steps ?? []).find((s) => typeof s?.run === 'string' && s.run.includes('desktop-gpui-smoke-linux.sh'));
  if (smokeRun?.env?.DILLA_RELEASE_TAG !== GPUI_RELEASE_TAG) fail(`the smoke step must pass env DILLA_RELEASE_TAG: ${GPUI_RELEASE_TAG} (the AUR check's tag)`);
  // The build: one cargo build, of dilla-desktop alone with its default features, --locked.
  const builds = (jobs['build-linux']?.steps ?? []).filter((s) => typeof s?.run === 'string' && /\bcargo (build|install|rustc)\b/.test(s.run));
  if (builds.length !== 1 || builds[0].run !== 'cargo build --release --locked -p dilla-desktop') fail('build-linux runs exactly one `cargo build --release --locked -p dilla-desktop` (default features only)');
  if (/--features|--all-features|automation|test-hooks/.test(builds.map((s) => s.run).join('\n'))) fail('the release build turns on a feature; it builds default features only');
  if (jobs['build-linux']?.['timeout-minutes'] !== 90) fail('build-linux has timeout-minutes: 90');
  const uploads = (jobs['build-linux']?.steps ?? []).filter((st) => typeof st?.uses === 'string' && st.uses.startsWith('actions/upload-artifact@'));
  if (uploads.length !== 1 || uploads[0].with?.path !== 'dist/' || uploads[0].with?.['if-no-files-found'] !== 'error') fail('build-linux uploads dist/ once, with if-no-files-found: error');
  // The build-provenance attestation names exactly the five assets. Sigstore's log answers a 500 now and then, so the
  // step runs twice: the first may fail, the retry (after a wait) runs only then and fails the job when it fails.
  const wanted = GPUI_RELEASE_ASSET_EXTS.map((ext) => `dist/dilla-\${{ needs.tag.outputs.version }}-linux-x64.${ext}`);
  for (const message of attestationProblems(jobs['build-linux']?.steps ?? [], wanted, 'attest', 'build-linux')) fail(message);
  // Smoke runs every check, and publish only after it.
  const checks = (jobs.smoke?.strategy?.matrix?.include ?? []).map((m) => m?.check);
  if (!drSame([...checks].sort(), [...GPUI_SMOKE_CHECKS].sort())) fail(`smoke runs exactly the checks ${GPUI_SMOKE_CHECKS.join(', ')}`);
  if (jobs.smoke?.strategy?.['fail-fast'] !== false) fail('smoke runs every distribution to the end (fail-fast: false)');
  // Publish: a draft holding every Linux asset, re-downloaded and checked, and left a draft. desktop-sign.yml
  // (main's workflow_run workflow) adds the macOS and Windows files and publishes it (Task 14a).
  const publishRuns = (jobs.publish?.steps ?? []).map((s) => s?.run ?? '').join('\n');
  const create = publishRuns.indexOf('gh release create');
  const verify = publishRuns.indexOf('gh release download');
  if (!(create >= 0 && verify > create)) fail('publish creates a draft, then re-downloads and checks it');
  if (/--draft[= ]+false|gh release edit|gh api\b[^\n]*releases/.test(code)) fail('takes the release out of draft; it stays a draft for desktop-sign.yml to complete and publish');
  for (const ext of GPUI_RELEASE_ASSET_EXTS) {
    if (!publishRuns.includes(`"$base.${ext}"`)) fail(`publish does not attach the .${ext} asset`);
  }
  if (!publishRuns.includes('dist/SHA256SUMS')) fail('publish does not attach SHA256SUMS');
  if (/aur\.archlinux\.org|ssh:\/\/aur@/.test(code)) fail('publishes to the AUR; the recipe is a release asset only (D4)');
  // The release build installs every build package desktop-gpui.yml's does, less the test-only ones: alpha.1's first tag
  // run failed on libspa-sys because libpipewire-0.3-dev was in CI's list only.
  let ciPackages = [];
  try { ciPackages = aptPackages(readFileSync(join(root, '.github', 'workflows', 'desktop-gpui.yml'), 'utf8')); } catch { /* checkDesktopGpuiWorkflow reports it */ }
  const releasePackages = new Set(aptPackages(text));
  for (const pkg of ciPackages) {
    if (!GPUI_TEST_ONLY_PACKAGES.includes(pkg) && !releasePackages.has(pkg)) fail(`build-linux does not install ${pkg}, which desktop-gpui.yml's build installs`);
  }
  return problems;
}

/** desktop-gpui.yml installs these for its tests only (the lavapipe Vulkan driver, ffmpeg for the call fixtures, the dbus daemon
 * for dbus-run-session in the system_notifications test; the release build links libdbus-1-dev, which it does install). */
export const GPUI_TEST_ONLY_PACKAGES = ['mesa-vulkan-drivers', 'ffmpeg', 'dbus'];

/** The packages of the first `ci-apt-install.sh` invocation in a workflow's text (the GPUI build dependencies). */
export function aptPackages(text) {
  const doc = yaml.load(text);
  for (const job of Object.values(doc?.jobs ?? {})) {
    for (const step of job?.steps ?? []) {
      if (step?.name !== 'Install the GPUI build dependencies' || typeof step.run !== 'string') continue;
      const after = step.run.split('ci-apt-install.sh')[1];
      if (after !== undefined) return after.trim().split(/\s+/);
    }
  }
  return [];
}

/** The gh-pages push of every job that pushes it (checkPagesPushes, below, pins the rest). */
export const PAGES_CONCURRENCY = { group: 'pages', 'cancel-in-progress': false };
/** Every gh-pages push runs in the key's protected, main-only environment (security review, Task 9). */
export const PAGES_ENVIRONMENT = 'desktop-release';
/**
 * The release hold (backlog R4): the environment desktop-sign.yml's publish job enters. It holds no secret and no
 * variable. With a required reviewer on it, publish waits for the approval; with no protection rule, it starts at once.
 */
export const PUBLISH_ENVIRONMENT = 'desktop-publish';
/** The release workflows: none grants contents: write at workflow level; each job asks for its own. */
export const RELEASE_WORKFLOW_FILES = ['server-release.yml', 'desktop-release.yml', 'desktop-sign.yml', 'releases-feed.yml'];
/** A permissions block granting contents: write (write-all included). */
const writesContents = (permissions) => permissions === 'write-all' || (permissions !== null && typeof permissions === 'object' && permissions.contents === 'write');
/** The env of the steps that clone gh-pages over HTTPS: the read token reaches git only through this credential helper. */
export const PAGES_GIT_ENV = {
  GH_TOKEN: '${{ github.token }}',
  GIT_CONFIG_COUNT: '1',
  GIT_CONFIG_KEY_0: 'credential.helper',
  GIT_CONFIG_VALUE_0: '!f() { echo username=x-access-token; echo "password=$GH_TOKEN"; }; f',
};
export const PAGES_CLONE = 'git clone --quiet --no-tags --single-branch --branch gh-pages --depth 1 "https://github.com/$GITHUB_REPOSITORY.git" "$RUNNER_TEMP/pages"';
/**
 * The gh-pages push (Jonas, 2026-12-09): over SSH with the write deploy key GH_PAGES_DEPLOY_KEY, the only actor the
 * gh-pages ruleset lets update the branch. The key is a desktop-release environment secret, named only in this step's
 * env; it is written under $RUNNER_TEMP with umask 077, removed when the step ends (trap), never echoed, and used with
 * github.com's pinned host keys (GITHUB_KNOWN_HOSTS_FILE), never a run-time ssh-keyscan. A plain fast-forward, never
 * --force: the jobs clone the tip and add one commit inside the pages concurrency group, so there is nothing to retry.
 */
export const PAGES_PUSH_STEP = 'Push gh-pages with the deploy key (a fast-forward, never --force)';
export const PAGES_PUSH_TARGET = 'git push git@github.com:dilla-chat/dilla.git HEAD:gh-pages';
export const PAGES_PUSH = [
  'set +x',
  '[ -n "$GH_PAGES_DEPLOY_KEY" ] || { echo "GH_PAGES_DEPLOY_KEY is not set (the desktop-release environment)"; exit 1; }',
  'umask 077',
  'key="$RUNNER_TEMP/gh-pages-deploy-key"',
  `trap 'rm -f "$key"' EXIT INT TERM`,
  `printf '%s\\n' "$GH_PAGES_DEPLOY_KEY" > "$key"`,
  'export GIT_SSH_COMMAND="ssh -F /dev/null -i \\"$key\\" -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes -o GlobalKnownHostsFile=/dev/null -o UserKnownHostsFile=\\"$GITHUB_WORKSPACE/.github/github-known-hosts\\""',
  PAGES_PUSH_TARGET,
  '',
].join('\n');
export const PAGES_DEPLOY_KEY = 'GH_PAGES_DEPLOY_KEY';
export const PAGES_PUSH_ENV = { GH_PAGES_DEPLOY_KEY: '${{ secrets.GH_PAGES_DEPLOY_KEY }}' };
export const PAGES_PUSH_DIR = '${{ runner.temp }}/pages';
/** github.com's published SSH host keys (docs: "GitHub's SSH key fingerprints"), pinned for the deploy-key push. */
export const GITHUB_KNOWN_HOSTS_FILE = '.github/github-known-hosts';
export const GITHUB_KNOWN_HOSTS = [
  'github.com ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl',
  'github.com ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBEmKSENjQEezOmxkZMy7opKgwFB9nkt5YRrYMjNuG5N87uRgg6CLrbo5wAdT/y6v0mKV0U2w0WZ2YB/++Tpockg=',
  'github.com ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQCj7ndNxQowgcQnjshcLrqPEiiphnt+VTTvDP6mHBL9j1aNUkY4Ue1gvwnGLVlOhGeYrnZaMgRK6+PKCUXaDbC7qtbW8gIkhL7aGCsOr/C56SJMy/BCZfxd1nWzAOxSDPgVsmerOBYfNqltV9/hWCqBywINIR+5dIg6JTJ72pcEpEjcYgXkE2YEFXV1JHnsKgbLWNlhScqb2UmyRkQyytRLtL+38TGxkxCflmO+5Z8CSSNY7GidjMIZ7Q4zMjA2n1nGrlTDkzwDCsw+wqFPGQA179cnfGWOWRVruj16z6XyvxvjJwbz0wQZ75XK5tKSb7FNyeIEs4TT4jk+S4dhPeAUC5y+bDYirYgM4GC7uEnztnZyaVWQ7B381AK4Qdrwt51ZqExKbQpTUNn+EjqoTwvqNj4kqx5QUCI0ThS/YkOxJCXmPUWZbhjpCg56i+2aB6CmK2JGhn57K5mj0MNdBXA4/WnwH6XoPWJzK5Nyu2zB3nAZp+S5hpQs+p1vN1/wsjk=',
];
/** Host-key checks switched off, or keys fetched at run time: never, in any workflow. */
const SSH_TRUST_ON_FIRST_USE = /StrictHostKeyChecking\s*[= ]\s*(?!yes\b)\S|ssh-keyscan/i;
/** `file:job` -> the gh-pages folders it commits (beta/ is nobody's). */
export const PAGES_PUSHERS = { 'desktop-sign.yml:feed': ['desktop', 'gpui-alpha'], 'releases-feed.yml:pages': ['releases'] };
const PAGES_ACTION = /^actions\/(?:deploy-pages|upload-pages-artifact|configure-pages)@/;
const GIT_PUSH = /\bgit\b[^\n]*\bpush\b/;
const PAGES_COMMIT = /pages-branch\.mjs commit "\$RUNNER_TEMP\/pages" (\S+) /g;

/**
 * desktop-sign.yml (GPUI release plan, Task 14a; Review Focus 3; renamed by the release split): main's workflow_run
 * workflow, the only place that holds the release keys. Pinned: the trigger (completed runs of desktop-release.yml's
 * workflow, by its name, and a dispatch with exactly GPUI_SIGN_DISPATCH, alpha.33 Task 2), no workflow token and no
 * workflow concurrency group, the jobs and their needs, the environments, each job's permissions, every secret
 * named only in its one step's env (in a desktop-release job), DESKTOP_METADATA_KEY_A named once, in sign's signing step (P26), first-attempt-only on the jobs
 * that build, sign and attach (GPUI_SIGN_FIRST_ATTEMPT_JOBS) and never on the three after attach (GPUI_SIGN_RERUN_JOBS), the gate script, the keyed jobs checking out exactly the gated commit (everything else main's code), a
 * clean --locked build, digest-checked artifact downloads, the feed signed with the gated tag (format 2, and format 1:
 * new for a desktop-gpui-v tag, the frozen bridge document re-signed for a desktop-v tag, fetched from gh-pages in its
 * own step and checked after), an attach that attaches and re-checks and never takes the release out of draft, a
 * publish that checks the draft again and only then (never on the D9 dry-run tag) takes the release out of draft, then
 * the feed job after it (never on the dry run), which checks that the release is public and commits desktop/ and gpui-alpha/
 * (for a desktop-v tag only as the branch's frozen feed re-dated) to the gh-pages branch (checkPagesPushes pins how). No AUR job (D4). The releases feed is
 * signed in its own workflow (checkReleasesFeedWorkflow).
 *
 * The release hold (backlog R4, docs/superpowers/specs/2026-12-24-release-hold-design.md): attach and publish were one
 * job, split at its last step. publish alone enters PUBLISH_ENVIRONMENT, which holds no secret; a required reviewer
 * there makes the run wait, with the draft complete and signed, for the approval. So publish is pinned whole: its
 * needs (gate and attach), its runner (GPUI_SIGN_RUNS_ON), its environment by its literal name, its env, exactly five
 * steps (main's checkout, node, this run's signed feed, the re-check GPUI_SIGN_PUBLISH_RECHECK with its exact env, and
 * last the un-draft with the dry-run if), no job key outside GPUI_SIGN_PUBLISH_JOB_KEYS and no step key outside
 * GPUI_SIGN_PUBLISH_STEP_KEYS (so no container, no defaults, no shell: and no working-directory: can change how the
 * pinned lines run), and no secret anywhere. "Whole" became true with fix round 2 (E): before it a Mac runner, a
 * container, `defaults:` and `shell: bash {0}` on the re-check all passed. The re-check binds the draft to what
 * attach uploaded through attach's one output, the SHA-256 of its SHA256SUMS; for a draft it also asks that no newer
 * desktop release is public and, unless the gate said hold=false, that the environment still has its reviewer (fix
 * round 2, A and B; the gate's outputs are pinned as GPUI_SIGN_GATE_OUTPUTS). feed and store-submit need publish,
 * with no status check, so "publish succeeded" keeps meaning "public". The signed feed artifact keeps 30 days
 * (GPUI_SIGN_FEED_UPLOAD), since publish and feed read it after the wait.
 *
 * The Windows Store plan (Task 6): build-win runs the Store gate (store-identity.mjs github-output: listed and the Store
 * page from the gated commit), packages the MSIX from the verified binary and keeps it as the artifact
 * desktop-gpui-win-msix (30 days; never a release asset, in SHA256SUMS or in the feed), attests it with the setup, and
 * builds the win-x64 setup by the bridge mode (desktop-gpui-win-bridge.mjs). sign passes --windows-store only when
 * listed. store-submit (after publish, a desktop-v tag only, in desktop-release with id-token: write) alone names the
 * MS_STORE_* vars and the fallback secret, in its one step "Submit to the Microsoft Store"; feed never waits for it.
 */
export const GPUI_SIGN_JOBS = ['gate', 'build-mac', 'build-win', 'starved-watchdog', 'sign', 'attach', 'publish', 'store-submit', 'feed', 'ask-releases-feed'];
export const GPUI_SIGN_NEEDS = {
  'build-mac': ['gate'], 'build-win': ['gate'], 'starved-watchdog': ['gate'], sign: ['gate', 'build-mac', 'build-win'], attach: ['gate', 'build-mac', 'build-win', 'sign'],
  // The hold: publish needs only the gate and the completed draft; feed and store-submit need publish, never attach.
  publish: ['gate', 'attach'],
  'store-submit': ['gate', 'build-win', 'publish'],
  feed: ['gate', 'publish'],
  'ask-releases-feed': ['feed'],
};
/** store-submit: a desktop-v tag only (the dry run is desktop-gpui-v0.0.0-alpha.0), and never the dry run. */
export const GPUI_SIGN_STORE_SUBMIT_IF = "startsWith(needs.gate.outputs.tag, 'desktop-v') && needs.gate.outputs.dry_run == 'false'";
export const GPUI_SIGN_IF = {
  gate: "github.event_name == 'workflow_dispatch' || github.event.workflow_run.conclusion == 'success'",
  // Skipped, not failed, on a later attempt: it must never turn a run red.
  'starved-watchdog': 'github.run_attempt == 1',
  'store-submit': GPUI_SIGN_STORE_SUBMIT_IF,
  feed: "needs.gate.outputs.dry_run == 'false'",
  // Only a run the automation dispatched: no workflow_run followed one (desktop-sign.yml, above that job). Every other run is followed.
  'ask-releases-feed': "github.event_name == 'workflow_dispatch' && github.actor == 'github-actions[bot]'",
};
export const GPUI_SIGN_ENVIRONMENTS = { 'build-mac': 'desktop-release', sign: 'desktop-release', publish: PUBLISH_ENVIRONMENT, 'store-submit': 'desktop-release', feed: PAGES_ENVIRONMENT };
/** The gated tag, which sign signs the feed with and attach and publish check it against. */
export const GPUI_SIGN_TAG = '${{ needs.gate.outputs.tag }}';
const GPUI_APPLE_SECRETS = ['CSC_LINK', 'CSC_KEY_PASSWORD', 'APPLE_API_KEY', 'APPLE_API_KEY_ID', 'APPLE_API_ISSUER'];
/** job -> the one step whose env may name secrets -> those secrets. No other step, and no job-level key, names one. */
export const GPUI_SIGN_SECRET_STEPS = {
  'build-mac': { 'Package, sign and notarize Dilla.app and the DMG (the only step with the Apple secrets)': GPUI_APPLE_SECRETS },
  sign: { 'Sign the feed (the only step with DESKTOP_METADATA_KEY_A)': ['DESKTOP_METADATA_KEY_A'] },
  feed: { [PAGES_PUSH_STEP]: [PAGES_DEPLOY_KEY] },
  'store-submit': { 'Submit to the Microsoft Store': ['MS_STORE_CLIENT_SECRET'] },
};
/** The jobs whose signing step names the metadata key, once each (P26). */
export const GPUI_METADATA_KEY_JOBS = ['sign'];
const GPUI_SIGN_PERMISSIONS = {
  gate: { contents: 'write', actions: 'read', issues: 'read', attestations: 'read' },
  'build-mac': { contents: 'read', 'id-token': 'write', attestations: 'write' },
  'build-win': { contents: 'read', 'id-token': 'write', attestations: 'write' },
  // actions: write cancels this run; contents: read checks the script out.
  'starved-watchdog': { actions: 'write', contents: 'read' },
  sign: { contents: 'read' },
  // contents: write, because a draft release and its files are visible only to a token that can write, and attach
  // uploads to it and publish takes it out of draft. Neither job gets anything else.
  attach: { contents: 'write' },
  publish: { contents: 'write' },
  // id-token: write is required here (the GitHub OIDC token Entra exchanges first), not merely allowed.
  'store-submit': { contents: 'read', actions: 'read', 'id-token': 'write' },
  feed: { contents: 'read' },
  // actions: write sends the one dispatch.
  'ask-releases-feed': { actions: 'write' },
};
/** feed's live check: desktop/ and gpui-alpha/ for every tag (gpui-alpha/ the frozen feed after the bridge). */
export const GPUI_FEED_VERIFY = 'node scripts/desktop-gpui-pages.mjs verify "$RUNNER_TEMP/pages" desktop gpui-alpha';
/**
 * feed's first check (the release hold): the release is public before anything is pushed. feed's token only reads, and a
 * draft is visible only to a token that can write, so for a release still in draft the API answers 404 and the step fails.
 */
export const GPUI_FEED_PUBLIC = 'test "$(gh api "repos/$GITHUB_REPOSITORY/releases/tags/$TAG" --jq .draft)" = false';
/** sign's upload of the signed feed: 30 days, because publish and feed read it after a release was held. */
export const GPUI_SIGN_FEED_ARTIFACT = 'desktop-gpui-signed-feed';
export const GPUI_SIGN_FEED_UPLOAD = { name: GPUI_SIGN_FEED_ARTIFACT, path: '${{ runner.temp }}/signed', 'if-no-files-found': 'error', 'retention-days': 30 };
/** attach's one output and the line that writes it, last in the step that uploads SHA256SUMS (id: attach). */
export const GPUI_SIGN_ATTACH_OUTPUTS = { sums_sha256: '${{ steps.attach.outputs.sums_sha256 }}' };
export const GPUI_SIGN_ATTACH_SUMS = 'echo "sums_sha256=$(sha256sum "$RUNNER_TEMP/sums/SHA256SUMS" | cut -d\' \' -f1)" >> "$GITHUB_OUTPUT"';
/**
 * publish's re-check, whole: after the wait the release is still the gated one, with nine files; its SHA256SUMS is
 * byte for byte the one attach uploaded (SUMS_SHA256 is attach's output, never the gate's, which is the Linux-only
 * file of the six-file draft); every file matches SHA256SUMS and the signed feed.
 *
 * Fix round 1: publish may run on a later attempt, so it is safe to run twice. The release is still a draft (the
 * step's output is state=draft), or already public (state=public): an un-draft that took effect but reported a
 * failure, or a draft published by hand. Anything else fails. Every file is checked the same in both cases, and the
 * un-draft runs only for state=draft (GPUI_SIGN_PUBLISH_IF), so a missing output never un-drafts. The output is not
 * named draft, so that no line of the re-check reads like an un-draft (TAKES_OUT_OF_DRAFT).
 *
 * Fix round 2 (A): a re-run of publish passes no gate, so "one release at a time" has to hold here too. A draft is
 * published only while no desktop release with a higher version is public: the gate script's own check
 * (desktop-gpui-gate.mjs not-overtaken, the function the gate's step 6 calls) runs after every file is checked, as
 * late as it can: a newer release may go public while the nine files are downloaded. Under the runner's `bash -e` a failing command in the `then`
 * part ends the step, so no state is written and the un-draft cannot run.
 *
 * Fix round 2 (B): the gate reads the hold's reviewer once, before the builds, and hands on whether a hold was
 * declared (GPUI_SIGN_GATE_OUTPUTS.hold: `true` or `false`). publish asks the environment again
 * (desktop-gpui-gate.mjs hold-is-on) unless HOLD is the word `false`: so a lost or empty output asks, and a release
 * that names its server release is not published while the environment has no reviewer. An unheld release has
 * hold=false and is not asked.
 */
export const GPUI_SIGN_PUBLISH_RECHECK = [
  `found="$(gh api "repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID" --jq '[.tag_name, .draft, (.assets | length)] | @tsv')"`,
  'case "$found" in',
  `  "$(printf '%s\\ttrue\\t9' "$TAG")") state=draft ;;`,
  `  "$(printf '%s\\tfalse\\t9' "$TAG")") state=public; echo "already public: nothing to publish" ;;`,
  '  *) echo "the release is not $TAG with nine files"; exit 1 ;;',
  'esac',
  'gh release download "$TAG" --dir "$RUNNER_TEMP/check"',
  'cd "$RUNNER_TEMP/check"',
  'test "$(ls | wc -l)" -eq 9',
  `printf '%s  SHA256SUMS\\n' "$SUMS_SHA256" | sha256sum --check --strict`,
  'sha256sum --check --strict SHA256SUMS',
  'node "$GITHUB_WORKSPACE/scripts/desktop-gpui-gate.mjs" check-feed "$GITHUB_WORKSPACE/signed/desktop-alpha.json" "$GITHUB_WORKSPACE/signed/desktop-alpha.json.sig" "$VERSION" . --tag "$TAG"',
  // The two questions right before the un-draft, not before the download: a newer release can go public meanwhile.
  'if [ "$state" = draft ]; then node "$GITHUB_WORKSPACE/scripts/desktop-gpui-gate.mjs" not-overtaken "$TAG"; fi',
  'if [ "$state" = draft ] && [ "$HOLD" != false ]; then node "$GITHUB_WORKSPACE/scripts/desktop-gpui-gate.mjs" hold-is-on; fi',
  // Last, so the output exists only when every check above passed.
  'echo "state=$state" >> "$GITHUB_OUTPUT"',
  '',
].join('\n');
export const GPUI_SIGN_PUBLISH_RECHECK_ENV = { GH_TOKEN: '${{ github.token }}', RELEASE_ID: '${{ needs.gate.outputs.release_id }}', SUMS_SHA256: '${{ needs.attach.outputs.sums_sha256 }}', HOLD: '${{ needs.gate.outputs.hold }}' };
/**
 * What the gate job hands on: exactly what desktop-gpui-gate.mjs writes, each output under its own name
 * (desktop-gpui-gate.test.mjs compares this block with the script's outputs). `hold` matters most: without it publish
 * would read an empty HOLD and ask for a reviewer on every release, after the Mac job.
 */
export const GPUI_SIGN_GATE_OUTPUTS = Object.fromEntries(['tag', 'version', 'sha', 'release_run', 'release_id', 'sums_sha256', 'dry_run', 'hold'].map((name) => [name, `\${{ steps.gate.outputs.${name} }}`]));
/** The one command, in the whole workflow, that takes the release out of draft: publish's last step. */
export const GPUI_SIGN_UNDRAFT = 'gh release edit "$TAG" --draft=false';
/** publish's job env and the signed feed it fetches (this run's own artifact). */
export const GPUI_SIGN_PUBLISH_ENV = { TAG: '${{ needs.gate.outputs.tag }}', VERSION: '${{ needs.gate.outputs.version }}' };
export const GPUI_SIGN_PUBLISH_FEED = { name: GPUI_SIGN_FEED_ARTIFACT, path: 'signed', 'digest-mismatch': 'error' };
/** sign's signing step: --frozen is the frozen gpui-alpha/ feed a desktop-v tag re-signs (absent for desktop-gpui-v). */
export const GPUI_SIGN_BUILD = 'node scripts/desktop-gpui-feed.mjs build assets "$VERSION" "$RUNNER_TEMP/signed" --tag "$TAG" --frozen "$RUNNER_TEMP/frozen" ${WINDOWS_STORE:+--windows-store "$WINDOWS_STORE"}';
/** The Store page for the feed, only when build-win's Store gate says listed (the gated commit's store-identity.json). */
export const GPUI_SIGN_WINDOWS_STORE = "${{ needs.build-win.outputs.listed == 'true' && needs.build-win.outputs.web_page || '' }}";
/** build-win's Store gate, MSIX and setup (Windows Store plan, Task 6). */
export const GPUI_SIGN_STORE_GATE = 'node scripts/store-identity.mjs github-output';
export const GPUI_SIGN_MSIX_PACKAGE = '& scripts/desktop-gpui-package-msix.ps1 -Version $env:VERSION -Binary target/release/dilla-desktop.exe -OutDir "$env:RUNNER_TEMP/msix"';
export const GPUI_SIGN_MSIX_ARTIFACT = 'desktop-gpui-win-msix';
export const GPUI_SIGN_MSIX_UPLOAD = { name: GPUI_SIGN_MSIX_ARTIFACT, path: '${{ runner.temp }}/msix', 'if-no-files-found': 'error', 'retention-days': 30 };
const GPUI_SIGN_DRY_RUN_FALSE = "needs.gate.outputs.dry_run == 'false'";
const BRIDGE_PIN = 'clients/desktop/packaging/windows/bridge.json';
export const GPUI_WIN_SETUP_RUN = [
  `mode="$(node scripts/desktop-gpui-win-bridge.mjs mode --pin ${BRIDGE_PIN})"`,
  'echo "Windows setup: $mode"',
  'case "$mode" in',
  '  installer|build-bridge) pwsh -NoProfile -Command \'& scripts/desktop-gpui-package-win.ps1 -Version $env:VERSION -Binary target/release/dilla-desktop.exe -OutDir "$env:RUNNER_TEMP/win-dist"\' ;;',
  `  carry) node scripts/desktop-gpui-win-bridge.mjs carry --pin ${BRIDGE_PIN} --version "$VERSION" --out "$RUNNER_TEMP/win-dist" ;;`,
  '  *) echo "unknown Windows setup mode"; exit 1 ;;',
  'esac',
  '',
].join('\n');
export const GPUI_SIGN_BUILD_WIN_OUTPUTS = {
  setup_sha256: '${{ steps.digests.outputs.setup_sha256 }}',
  msix_sha256: '${{ steps.msix-digest.outputs.msix_sha256 }}',
  listed: '${{ steps.store.outputs.listed }}',
  web_page: '${{ steps.store.outputs.web_page }}',
};
/** store-submit: the Store names in its one step, which runs only the submission script (main's copy). */
export const STORE_SUBMIT_STEP = 'Submit to the Microsoft Store';
export const STORE_SUBMIT_RUN = 'node scripts/msstore-submit.mjs --msix "$RUNNER_TEMP/msix/dilla-$VERSION-win-x64.msix"';
export const STORE_SUBMIT_ENV = {
  MS_STORE_TENANT_ID: '${{ vars.MS_STORE_TENANT_ID }}',
  MS_STORE_CLIENT_ID: '${{ vars.MS_STORE_CLIENT_ID }}',
  MS_STORE_PRODUCT_ID: '${{ vars.MS_STORE_PRODUCT_ID }}',
  MS_STORE_SELLER_ID: '${{ vars.MS_STORE_SELLER_ID }}',
  MS_STORE_CLIENT_SECRET: '${{ secrets.MS_STORE_CLIENT_SECRET }}',
};
const STORE_SUBMIT_LISTED_IF = "steps.listed.outputs.submit == 'true'";
/** store-submit's timeout: msstore-submit.mjs WORST_CASE_MS is 85.5 minutes (msstore-submit.test.mjs checks the margin). */
export const STORE_SUBMIT_TIMEOUT_MINUTES = 100;
/**
 * build-win's attestation subjects (fix round 1, controller ruling I1): every run attests, the setup alone on the D9 dry
 * run (it has no MSIX) and the setup plus the MSIX on a real run, one per line (F3).
 */
export const GPUI_WIN_ATTEST_SUBJECTS = '${{ steps.subjects.outputs.paths }}';
export const GPUI_WIN_SUBJECTS_RUN = [
  'tmp="$(cygpath -m "$RUNNER_TEMP")"',
  '{',
  '  echo "paths<<DILLA_SUBJECTS"',
  '  echo "$tmp/win-dist/dilla-$VERSION-win-x64-setup.exe"',
  '  case "$DRY_RUN" in',
  '    false) echo "$tmp/msix/dilla-$VERSION-win-x64.msix" ;;',
  '    true) ;;',
  '    *) echo "dry_run is neither true nor false" >&2; exit 1 ;;',
  '  esac',
  '  echo "DILLA_SUBJECTS"',
  '} >> "$GITHUB_OUTPUT"',
  '',
].join('\n');
export const STORE_SUBMIT_CHECKOUT = {
  'persist-credentials': false,
  'sparse-checkout': '.nvmrc\nscripts/msstore-submit.mjs\nscripts/msstore-auth.mjs\nscripts/store-identity.mjs\nclients/desktop/packaging/windows/store-identity.json\ndocs/releases/desktop/*.md\n',
  'sparse-checkout-cone-mode': false,
};
export const STORE_SUBMIT_ENV_JOB = { VERSION: '${{ needs.gate.outputs.version }}', STORE_LISTED: '${{ needs.build-win.outputs.listed }}' };
/** sign's fetch of the frozen gpui-alpha/ feed from gh-pages, for a desktop-v tag only, in a step without the key. */
export const GPUI_FROZEN_FETCH = 'case "$TAG" in\n  desktop-gpui-v*) ;;\n  *)\n    ' + PAGES_CLONE + '\n    mkdir "$RUNNER_TEMP/frozen"\n    cp "$RUNNER_TEMP/pages/gpui-alpha/desktop-gpui-alpha.json" "$RUNNER_TEMP/pages/gpui-alpha/desktop-gpui-alpha.json.sig" "$RUNNER_TEMP/frozen/"\n    ;;\nesac\n';
/**
 * job -> step run -> its exact env. The key and the network never meet: the signing step holds only the key; feed's
 * gh-pages clone and push hold only the token's credential helper, and its source-of-truth check only the token.
 */
export const GPUI_SIGN_STEP_ENV = {
  'build-win': { [GPUI_WIN_SETUP_RUN]: { GH_TOKEN: '${{ github.token }}' }, [GPUI_WIN_SUBJECTS_RUN]: { DRY_RUN: '${{ needs.gate.outputs.dry_run }}' } },
  sign: { [GPUI_SIGN_BUILD]: { DESKTOP_METADATA_KEY_A: '${{ secrets.DESKTOP_METADATA_KEY_A }}', WINDOWS_STORE: GPUI_SIGN_WINDOWS_STORE }, [GPUI_FROZEN_FETCH]: PAGES_GIT_ENV },
  publish: { [GPUI_SIGN_PUBLISH_RECHECK]: GPUI_SIGN_PUBLISH_RECHECK_ENV, [GPUI_SIGN_UNDRAFT]: { GH_TOKEN: '${{ github.token }}' } },
  'store-submit': { [STORE_SUBMIT_RUN]: STORE_SUBMIT_ENV },
  feed: { [GPUI_FEED_PUBLIC]: { GH_TOKEN: '${{ github.token }}' }, [PAGES_CLONE]: PAGES_GIT_ENV, [PAGES_PUSH]: PAGES_PUSH_ENV, [GPUI_FEED_VERIFY]: { GH_TOKEN: '${{ github.token }}' } },
};
const GATED_SHA = '${{ needs.gate.outputs.sha }}';
/**
 * job -> step name -> its exact env, for the steps with an env that GPUI_SIGN_STEP_ENV does not name (publish's are all
 * there). No other step may have one (stepEnvProblems): node, bash, cargo and gh read variables such as NODE_OPTIONS and
 * BASH_ENV before the pinned line runs.
 */
const GPUI_SIGN_BUILT_SUMS = {
  SUMS_SHA256: '${{ needs.gate.outputs.sums_sha256 }}', DMG_SHA256: '${{ needs.build-mac.outputs.dmg_sha256 }}',
  ZIP_SHA256: '${{ needs.build-mac.outputs.zip_sha256 }}', SETUP_SHA256: '${{ needs.build-win.outputs.setup_sha256 }}',
};
const GPUI_SIGN_NAMED_ENV = {
  gate: { 'Gate (re-derives tag, commit, green runs, the draft and its attestations)': { GH_TOKEN: '${{ github.token }}', HINT_TAG: "${{ github.event_name == 'workflow_dispatch' && inputs.tag || github.event.workflow_run.head_branch }}", HINT_RUN: "${{ github.event_name == 'workflow_dispatch' && inputs.release_run || github.event.workflow_run.id }}" } },
  'build-mac': { 'Build the release binary': { DILLA_BUILD_SHA: GATED_SHA } },
  'build-win': { 'Build the release binary': { DILLA_BUILD_SHA: GATED_SHA } },
  sign: { 'The assets are the gated and built ones': GPUI_SIGN_BUILT_SUMS },
  attach: {
    'The assets are the gated, built and signed ones': GPUI_SIGN_BUILT_SUMS,
    'The draft is still the gated one': { GH_TOKEN: '${{ github.token }}', RELEASE_ID: '${{ needs.gate.outputs.release_id }}' },
    'Attach the macOS and Windows assets and the full SHA256SUMS': { GH_TOKEN: '${{ github.token }}' },
    "The draft's files are the signed ones": { GH_TOKEN: '${{ github.token }}' },
  },
  'store-submit': { 'The MSIX is the built one': { MSIX_SHA256: '${{ needs.build-win.outputs.msix_sha256 }}' } },
};
/**
 * The steps of a release job whose env is not listed: `named` maps a step's name to its exact env, and `pinned(step)`
 * says that another check already holds the step's env exactly.
 */
function stepEnvProblems(name, steps, named, pinned) {
  const problems = Object.entries(named).filter(([stepName, env]) => {
    const matching = steps.filter((step) => step?.name === stepName);
    return matching.length !== 1 || !sameEnv(matching[0].env, env);
  }).map(([stepName, env]) => `job "${name}" step "${stepName}" must have exactly env ${JSON.stringify(env)}, and be one step`);
  for (const step of steps) {
    if (!Object.hasOwn(step ?? {}, 'env') || Object.hasOwn(named, step.name ?? '') || pinned(step)) continue;
    problems.push(`job "${name}" step "${step.name ?? step.uses ?? step.run}" has an env the checker does not list; list it with its reason, or take it out`);
  }
  return problems;
}
/** A workflow_run's own commit: main's head, the commit this workflow file came from. */
const MAIN_SHA = '${{ github.sha }}';
/**
 * build-mac's second checkout (fix round 1 of the alpha.32 Task 7): main's scripts/ci-hdiutil.sh beside the gated tree,
 * so the DMG mount retries even for a tag cut before the helper existed (desktop-v0.2.0-alpha.31, cc7f67070). Only
 * that one script, under .ci-main/, before the step that mounts the DMG; the build and the packaging stay the tag's.
 */
export const GPUI_SIGN_HELPER_CHECKOUT = {
  ref: MAIN_SHA,
  path: '.ci-main',
  'sparse-checkout': 'scripts/ci-hdiutil.sh',
  'sparse-checkout-cone-mode': false,
  'persist-credentials': false,
};
const FIRST_ATTEMPT = 'test "$GITHUB_RUN_ATTEMPT" = 1';
/**
 * Who runs once (fix round 1 of the release hold). The gate refuses a later attempt in its script. The jobs that
 * build, sign and attach start with FIRST_ATTEMPT: a partial re-run would reuse the gate's outputs without re-running
 * the gate, and these jobs hold a key or write the draft.
 *
 * The jobs after attach carry no such step and never read the run attempt, so "Re-run failed jobs" can run them
 * on a later attempt of the same run, on the complete, signed draft, with no Mac job. That is safe because none of
 * them builds or signs and each checks what it acts on: publish the draft against the signed feed and attach's
 * SHA256SUMS, feed that the release is public (and it commits the same signed files), store-submit the MSIX against
 * build-win's digest; ask-releases-feed only starts a workflow that signs from the API. Each needs attach's success,
 * directly or through publish or feed, with no status check, so none starts unless attach succeeded in this run. "Re-run all jobs" re-runs the gate, which refuses.
 *
 * Fix round 2 (E): the guard is a step that cannot be switched off. It holds a name, the line and, where the default
 * shell is not bash, `shell: bash`, and nothing else (FIRST_ATTEMPT_STEP_KEYS): an `if:` could skip it on the very
 * attempt it is for, and another shell could leave the line unrun. For the same reason no job of this workflow, and
 * not the workflow, has `defaults:`, which would change a step's shell from above.
 */
export const GPUI_SIGN_FIRST_ATTEMPT_JOBS = ['build-mac', 'build-win', 'sign', 'attach'];
export const GPUI_SIGN_RERUN_JOBS = ['publish', 'store-submit', 'feed', 'ask-releases-feed'];
const FIRST_ATTEMPT_STEP_KEYS = ['name', 'run', 'shell'];
/**
 * starved-watchdog, whole (honest-labels plan, Task 11): it holds actions: write beside the jobs that hold the keys, so
 * nothing may be added to it. It runs only its script from this workflow's own commit, names no secret and enters no
 * environment. The marker step, by which ci-rerun-starved.mjs tells its cancel from a person's, comes before the cancel,
 * and the cancel is last. continue-on-error: a watcher that broke never fails the run (releases-feed signs only after a
 * successful one).
 */
export const GPUI_SIGN_WATCHDOG = {
  needs: ['gate'],
  if: GPUI_SIGN_IF['starved-watchdog'],
  'runs-on': 'ubuntu-24.04',
  'timeout-minutes': 25,
  'continue-on-error': true,
  permissions: GPUI_SIGN_PERMISSIONS['starved-watchdog'],
  steps: [
    { uses: 'actions/checkout@<commit>', with: { 'persist-credentials': false, 'sparse-checkout': 'scripts/ci-watchdog.py', 'sparse-checkout-cone-mode': false } },
    { name: 'Wait until both builds have a runner', id: 'watch', run: 'python3 scripts/ci-watchdog.py sign-watch', env: { GH_TOKEN: '${{ github.token }}' } },
    { name: 'A build job never got a runner', if: "steps.watch.outputs.starved == 'true'", run: 'echo "This run ends here; ci-rerun-starved dispatches a fresh one."' },
    // The one step that starts a workflow: the automation's own run asks ci-rerun-starved for its answer, by run id alone.
    { name: 'Ask for the answer', if: "steps.watch.outputs.starved == 'true' && github.event_name == 'workflow_dispatch' && github.actor == 'github-actions[bot]'", run: `gh api --silent -X POST "repos/$GITHUB_REPOSITORY/actions/workflows/ci-rerun-starved.yml/dispatches" -f ref=main -f "inputs[run_id]=$GITHUB_RUN_ID" ||
  echo "::warning title=Starved sign run::ci-rerun-starved was not started, so no fresh desktop sign run follows. Dispatch one by hand (RELEASING.md)"
`, env: { GH_TOKEN: '${{ github.token }}' } },
    { name: 'Cancel this run', if: "steps.watch.outputs.starved == 'true'", run: 'python3 scripts/ci-watchdog.py sign-cancel', env: { GH_TOKEN: '${{ github.token }}' } },
  ],
};
/**
 * ask-releases-feed, whole: it holds actions: write, so it runs one call and nothing else, with no checkout, no secret
 * and no environment. It needs feed (releases-feed's pages job fails while the live desktop feed is behind), and a
 * failure is loud: the release is public, but releases.json does not list it.
 */
export const GPUI_SIGN_ASK_FEED = {
  needs: ['feed'],
  if: GPUI_SIGN_IF['ask-releases-feed'],
  'runs-on': 'ubuntu-24.04',
  'timeout-minutes': 5,
  permissions: GPUI_SIGN_PERMISSIONS['ask-releases-feed'],
  steps: [{
    name: 'Start releases feed on main',
    env: { GH_TOKEN: '${{ github.token }}' },
    run: `gh api --silent -X POST "repos/$GITHUB_REPOSITORY/actions/workflows/releases-feed.yml/dispatches" -f ref=main ||
  { echo "::error title=Releases feed::The release is public, but releases feed was not started, so releases.json does not list it yet. Re-run the failed jobs of this run, or run releases feed by hand on main (RELEASING.md)"; exit 1; }
`,
  }],
};
/** The jobs that write the draft or lead to it. Each needs both builds, so while a build is unplaced nothing has touched the draft. */
const GPUI_SIGN_NEED_BOTH_BUILDS = ['sign', 'attach'];
/**
 * The two jobs the old publish job was split into run where it ran, on the pinned Linux image: the split added no Mac
 * job, and a re-run of publish never waits for a Mac runner. The watchdog of the builds' runners runs there too.
 */
export const GPUI_SIGN_RUNS_ON = { 'starved-watchdog': 'ubuntu-24.04', attach: 'ubuntu-24.04', publish: 'ubuntu-24.04' };
/**
 * Every key publish and its steps may hold (fix round 2, E). What is not here cannot be slipped in: `container:`,
 * `strategy:`, `defaults:`, `services:` and `outputs:` on the job, and on a step `shell:` (with `bash {0}` a failing
 * line of the re-check no longer ends the step), `working-directory:`, `continue-on-error:` and `timeout-minutes:`.
 */
export const GPUI_SIGN_PUBLISH_JOB_KEYS = ['needs', 'runs-on', 'timeout-minutes', 'environment', 'permissions', 'env', 'steps'];
export const GPUI_SIGN_PUBLISH_STEP_KEYS = ['name', 'id', 'if', 'uses', 'with', 'env', 'run'];
/**
 * The same for the other jobs that build, hold a key or write the draft (starved-watchdog and ask-releases-feed are pinned
 * whole): the job keys, the exact job env (none for a job not named) and the step keys. A `container:` would run the step
 * with the key in a foreign image, and bash and node read BASH_ENV and NODE_OPTIONS before the pinned line. A step may
 * have a timeout; only build-win, whose default shell is PowerShell, names shells.
 */
const RELEASE_JOB_KEYS = ['runs-on', 'timeout-minutes', 'permissions', 'steps'];
const GPUI_SIGN_JOB_KEYS = {
  gate: [...RELEASE_JOB_KEYS, 'if', 'outputs'],
  'build-mac': [...RELEASE_JOB_KEYS, 'needs', 'environment', 'outputs', 'env'],
  'build-win': [...RELEASE_JOB_KEYS, 'needs', 'outputs', 'env'],
  sign: [...RELEASE_JOB_KEYS, 'needs', 'environment', 'env'],
  attach: [...RELEASE_JOB_KEYS, 'needs', 'outputs', 'env'],
  'store-submit': [...RELEASE_JOB_KEYS, 'needs', 'if', 'continue-on-error', 'environment', 'env'],
  feed: [...RELEASE_JOB_KEYS, 'needs', 'if', 'concurrency', 'environment', 'env'],
};
const GPUI_SIGN_BUILD_ENV = { VERSION: '${{ needs.gate.outputs.version }}', SHA: '${{ needs.gate.outputs.sha }}' };
const GPUI_SIGN_JOB_ENV = {
  'build-mac': GPUI_SIGN_BUILD_ENV, 'build-win': GPUI_SIGN_BUILD_ENV,
  sign: GPUI_SIGN_PUBLISH_ENV, attach: GPUI_SIGN_PUBLISH_ENV, feed: GPUI_SIGN_PUBLISH_ENV, 'store-submit': STORE_SUBMIT_ENV_JOB,
};
const RELEASE_STEP_KEYS = [...GPUI_SIGN_PUBLISH_STEP_KEYS, 'working-directory', 'timeout-minutes'];
const GPUI_SIGN_STEP_KEYS = { 'build-mac': [...RELEASE_STEP_KEYS, 'continue-on-error'], 'build-win': [...RELEASE_STEP_KEYS, 'continue-on-error', 'shell'] };
/** releases-feed.yml's two jobs: no job env at all. */
const RELEASES_FEED_JOB_KEYS = {
  sign: [...RELEASE_JOB_KEYS, 'if', 'environment'],
  pages: [...RELEASE_JOB_KEYS, 'needs', 'concurrency', 'environment'],
};
/** The keys of a release job and of its steps that are outside its lists. */
function releaseKeyProblems(name, job, jobAllowed, stepAllowed = RELEASE_STEP_KEYS) {
  const other = (object, allowed) => Object.keys(object ?? {}).filter((key) => !allowed.includes(key));
  const jobKeys = other(job, jobAllowed);
  const stepKeys = [...new Set((Array.isArray(job?.steps) ? job.steps : []).flatMap((step) => other(step, stepAllowed)))];
  return [
    ...(jobKeys.length ? [`job "${name}" may hold only the keys ${jobAllowed.join(', ')} (found ${jobKeys.join(', ')}): nothing else decides where or how it runs`] : []),
    ...(stepKeys.length ? [`job "${name}": a step may hold only the keys ${stepAllowed.join(', ')} (found ${stepKeys.join(', ')})`] : []),
  ];
}
/** Whether two env blocks hold the same keys and values, in any order. */
const sameEnv = (a, b) => drSame(Object.entries(a ?? {}).sort(), Object.entries(b ?? {}).sort());
/**
 * alpha.33 Task 2: a sign run starved of a runner is dispatched afresh (scripts/ci-rerun-starved.mjs), so the workflow
 * takes a dispatch with exactly these two inputs. They are the same untrusted hints as the workflow_run's, and reach
 * only the run name (which ci-rerun-starved reads the tag from) and the gate's HINT_TAG and HINT_RUN.
 */
export const GPUI_SIGN_DISPATCH = { inputs: { tag: { type: 'string', required: true }, release_run: { type: 'string', required: true } } };
export const GPUI_SIGN_HINT_TAG = "${{ github.event_name == 'workflow_dispatch' && inputs.tag || github.event.workflow_run.head_branch }}";
export const GPUI_SIGN_HINT_RUN = "${{ github.event_name == 'workflow_dispatch' && inputs.release_run || github.event.workflow_run.id }}";
export const GPUI_SIGN_RUN_NAME = `desktop sign ${GPUI_SIGN_HINT_TAG}`;
/** The only lines of desktop-sign.yml whose expressions may read a dispatch input, each exactly once. */
const GPUI_SIGN_INPUT_LINES = [`run-name: ${GPUI_SIGN_RUN_NAME}`, `          HINT_TAG: ${GPUI_SIGN_HINT_TAG}`, `          HINT_RUN: ${GPUI_SIGN_HINT_RUN}`];
/** The un-draft's if: never on the D9 dry-run tag, and only while the re-check (id: release) found the release still a draft (state=draft). */
export const GPUI_SIGN_PUBLISH_RECHECK_ID = 'release';
export const GPUI_SIGN_PUBLISH_IF = `needs.gate.outputs.dry_run == 'false' && steps.${GPUI_SIGN_PUBLISH_RECHECK_ID}.outputs.state == 'draft'`;

export const GPUI_SIGN_STEPS = {
  gate: [
    'run: node scripts/desktop-gpui-gate.mjs gate "$RUNNER_TEMP/draft"',
    GPUI_SIGN_HINT_TAG,
    GPUI_SIGN_HINT_RUN,
    'desktop-gpui-linux-verified',
  ],
  'build-mac': [
    'test "$(git rev-parse HEAD)" = "$SHA"',
    'run: bash scripts/fetch-libwebrtc.sh aarch64-apple-darwin "$RUNNER_TEMP/libwebrtc" >> "$GITHUB_ENV"',
    'run: cargo build --release --locked -p dilla-desktop',
    'test "$got" = "Dilla $VERSION (${SHA:0:12})"',
    '[ -z "$missing" ] || { echo "missing secrets:$missing',
    'bash scripts/desktop-gpui-package-mac.sh "$VERSION" target/release/dilla-desktop "$RUNNER_TEMP/mac-dist"',
    'spctl -a -t open --context context:primary-signature -vv "$dmg"',
    'xcrun stapler validate "$dmg"',
    // Through the retrying helper (HDIUTIL_HELPER): run 48794135767's attach met "Resource temporarily unavailable".
    // main's copy (GPUI_SIGN_HELPER_CHECKOUT), so a tag cut before the helper existed still signs.
    'bash .ci-main/scripts/ci-hdiutil.sh attach "$mount" "$dmg"',
    'bash .ci-main/scripts/ci-hdiutil.sh detach "$mount"',
    "grep -q '^Authority=Developer ID Application: '",
  ],
  'build-win': [
    'test "$(git rev-parse HEAD)" = "$SHA"',
    'echo "RUSTFLAGS=-C target-feature=+crt-static" >> "$GITHUB_ENV"',
    'bash scripts/fetch-libwebrtc.sh x86_64-pc-windows-msvc "$RUNNER_TEMP/libwebrtc"',
    'run: cargo build --release --locked -p dilla-desktop',
    'test "$got" = "Dilla $VERSION (${SHA:0:12})"',
    'scripts/desktop-gpui-package-win.ps1 -Version $env:VERSION',
    // The Windows Store plan (Task 6): the Store gate, the MSIX and its artifact, the setup by the bridge mode.
    `run: ${GPUI_SIGN_STORE_GATE}`,
    `run: ${GPUI_SIGN_MSIX_PACKAGE}`,
    GPUI_SIGN_MSIX_ARTIFACT,
    'echo "msix_sha256=$(sha256sum "dilla-$VERSION-win-x64.msix" | cut -d\' \' -f1)" >> "$GITHUB_OUTPUT"',
    // The setup by the bridge mode (its whole run is pinned with its env in GPUI_SIGN_STEP_ENV).
    `mode="$(node scripts/desktop-gpui-win-bridge.mjs mode --pin ${BRIDGE_PIN})"`,
    'installer|build-bridge) pwsh -NoProfile -Command \'& scripts/desktop-gpui-package-win.ps1 -Version $env:VERSION',
    `carry) node scripts/desktop-gpui-win-bridge.mjs carry --pin ${BRIDGE_PIN} --version "$VERSION" --out "$RUNNER_TEMP/win-dist" ;;`,
  ],
  sign: [
    'printf \'%s  SHA256SUMS\\n\' "$SUMS_SHA256" | sha256sum --check --strict',
    'sha256sum --check --strict SHA256SUMS',
    '"$SETUP_SHA256" "dilla-$VERSION-win-x64-setup.exe" | sha256sum --check --strict',
    // The release split (Task 7): the gated tag signs the format-2 feed, plus the format-1 feed: new for a desktop-gpui-v
    // tag, the frozen one re-signed for a desktop-v tag (final review I4), checked to change only its dates.
    `run: ${GPUI_SIGN_BUILD}`,
    // The frozen fetch (its whole run is pinned with its env in GPUI_SIGN_STEP_ENV).
    'cp "$RUNNER_TEMP/pages/gpui-alpha/desktop-gpui-alpha.json" "$RUNNER_TEMP/pages/gpui-alpha/desktop-gpui-alpha.json.sig" "$RUNNER_TEMP/frozen/"',
    'node scripts/desktop-gpui-gate.mjs check-feed "$RUNNER_TEMP/signed/desktop-alpha.json" "$RUNNER_TEMP/signed/desktop-alpha.json.sig" "$VERSION" assets --tag "$TAG"',
    'desktop-gpui-v*) node scripts/desktop-gpui-gate.mjs check-feed "$RUNNER_TEMP/signed/desktop-gpui-alpha.json" "$RUNNER_TEMP/signed/desktop-gpui-alpha.json.sig" "$VERSION" assets ;;',
    '*) node scripts/desktop-gpui-feed.mjs check-resign "$RUNNER_TEMP/frozen/desktop-gpui-alpha.json" "$RUNNER_TEMP/frozen/desktop-gpui-alpha.json.sig" "$RUNNER_TEMP/signed/desktop-gpui-alpha.json" "$RUNNER_TEMP/signed/desktop-gpui-alpha.json.sig" ;;',
  ],
  attach: [
    'printf \'%s  SHA256SUMS\\n\' "$SUMS_SHA256" | sha256sum --check --strict',
    'desktop-gpui-gate.mjs check-feed ../signed/desktop-alpha.json ../signed/desktop-alpha.json.sig "$VERSION" . --tag "$TAG"',
    'check-feed "$GITHUB_WORKSPACE/signed/desktop-alpha.json" "$GITHUB_WORKSPACE/signed/desktop-alpha.json.sig" "$VERSION" . --tag "$TAG"',
    'for f in *; do cmp "$f" "$GITHUB_WORKSPACE/assets/$f"; done',
    'gh release upload "$TAG" "$mac.dmg" "$mac.zip" "$win"',
    'gh release upload "$TAG" "$RUNNER_TEMP/sums/SHA256SUMS" --clobber',
    'test "$(ls | wc -l)" -eq 9',
    'cmp SHA256SUMS "$RUNNER_TEMP/sums/SHA256SUMS"',
    // SHA256SUMS keeps exactly 8 lines: the MSIX is never one of them (Windows Store plan, Task 6).
    'test "$(wc -l < "$RUNNER_TEMP/sums/SHA256SUMS")" -eq 8',
    // The release hold: the digest of the SHA256SUMS it uploaded, for publish's re-check after the wait.
    GPUI_SIGN_ATTACH_SUMS,
  ],
  // The release hold: the re-check (its whole run is pinned with its env in GPUI_SIGN_STEP_ENV), then the un-draft.
  publish: [
    GPUI_SIGN_FEED_ARTIFACT,
    ...GPUI_SIGN_PUBLISH_RECHECK.split('\n').filter(Boolean),
    `run: ${GPUI_SIGN_UNDRAFT}`,
  ],
  'store-submit': [
    'echo "::notice title=Microsoft Store::Store submission skipped: not listed yet"',
    'echo "submit=false" >> "$GITHUB_OUTPUT"',
    GPUI_SIGN_MSIX_ARTIFACT,
    'printf \'%s  %s\\n\' "$MSIX_SHA256" "dilla-$VERSION-win-x64.msix" | sha256sum --check --strict',
    `run: ${STORE_SUBMIT_RUN}`,
  ],
  feed: [
    `run: ${GPUI_FEED_PUBLIC}`,
    'node scripts/desktop-gpui-feed.mjs verify "$RUNNER_TEMP/signed/desktop-alpha.json" "$RUNNER_TEMP/signed/desktop-alpha.json.sig" --format 2',
    'test "$(jq -r .version "$RUNNER_TEMP/signed/desktop-alpha.json")" = "$VERSION"',
    'test "$(jq -r .tag "$RUNNER_TEMP/signed/desktop-alpha.json")" = "$TAG"',
    'node scripts/desktop-gpui-feed.mjs verify "$RUNNER_TEMP/signed/desktop-gpui-alpha.json" "$RUNNER_TEMP/signed/desktop-gpui-alpha.json.sig"',
    'desktop-gpui-v*) test "$(jq -r .version "$RUNNER_TEMP/signed/desktop-gpui-alpha.json")" = "$VERSION" ;;',
    'cp "$RUNNER_TEMP/signed/desktop-alpha.json" "$RUNNER_TEMP/signed/desktop-alpha.json.sig" "$RUNNER_TEMP/folders/desktop/"',
    'cp "$RUNNER_TEMP/signed/desktop-gpui-alpha.json" "$RUNNER_TEMP/signed/desktop-gpui-alpha.json.sig" "$RUNNER_TEMP/folders/gpui-alpha/"',
    // The release split (Task 9): one folder per workflow on gh-pages. gpui-alpha/ for every tag (final review I4): for
    // a desktop-v tag only as the branch's frozen feed with fresh dates.
    `run: ${PAGES_CLONE}`,
    '*) node scripts/desktop-gpui-feed.mjs check-resign "$RUNNER_TEMP/pages/gpui-alpha/desktop-gpui-alpha.json" "$RUNNER_TEMP/pages/gpui-alpha/desktop-gpui-alpha.json.sig" "$RUNNER_TEMP/signed/desktop-gpui-alpha.json" "$RUNNER_TEMP/signed/desktop-gpui-alpha.json.sig" ;;',
    'node scripts/pages-branch.mjs commit "$RUNNER_TEMP/pages" desktop "$RUNNER_TEMP/folders/desktop" "desktop: $TAG"',
    'node scripts/pages-branch.mjs commit "$RUNNER_TEMP/pages" gpui-alpha "$RUNNER_TEMP/folders/gpui-alpha" "gpui-alpha: $TAG"',
    PAGES_PUSH_TARGET,
    `run: ${GPUI_FEED_VERIFY}`,
  ],
};

export function checkDesktopGpuiSignWorkflow(root) {
  const file = 'desktop-sign.yml';
  const problems = [];
  const fail = (message) => problems.push(`${file}: ${message}`);
  let text, doc;
  try {
    text = readFileSync(join(root, '.github', 'workflows', file), 'utf8');
    doc = yaml.load(text);
  } catch (error) { return [`${file}: ${error.code === 'ENOENT' ? 'missing' : `invalid YAML (${error.message.split('\n')[0]})`}`]; }
  const code = text.replace(/^\s*#.*$/gm, '');
  const allLines = text.split('\n');
  allLines.forEach((line, i) => {
    checkActionReference(line, file, i + 1, problems);
    for (const { re, what } of FORBIDDEN) {
      if (what === 'continue-on-error' && (isFirstAttestation(allLines, i) || isFailOpenJob(allLines, i))) continue;
      if (re.test(line)) problems.push(`${file}:${i + 1}: forbidden "${what}" — a release is fail-closed (R22)`);
    }
  });
  problems.push(...runExpansionProblems(doc, file));
  // The trigger: the release workflow by its own name, so renaming it cannot silently unhook this one.
  let releaseName = 'desktop release';
  try { releaseName = yaml.load(readFileSync(join(root, '.github', 'workflows', 'desktop-release.yml'), 'utf8'))?.name ?? releaseName; } catch { /* checkDesktopGpuiReleaseWorkflow reports it */ }
  if (!drSame(doc?.on, { workflow_run: { workflows: [releaseName], types: ['completed'] }, workflow_dispatch: GPUI_SIGN_DISPATCH })) {
    fail(`must run only on workflow_run of ["${releaseName}"], types [completed] (GitHub then runs main's file), and workflow_dispatch with exactly the inputs ${JSON.stringify(GPUI_SIGN_DISPATCH.inputs)}: no other trigger`);
  }
  if (doc?.['run-name'] !== GPUI_SIGN_RUN_NAME) fail(`run-name must be exactly: ${GPUI_SIGN_RUN_NAME} (ci-rerun-starved reads the tag from it)`);
  // The dispatch inputs are hints for the gate: they appear only in the run name and the gate's HINT_TAG and HINT_RUN.
  const inputLines = allLines.filter((line) => !/^\s*#/.test(line) && expressions(line).some((e) => READS_INPUT.test(e)));
  const inputExpressions = expressions(text.replace(/^\s*#.*$/gm, '')).filter((e) => READS_INPUT.test(e));
  if (!drSame(inputLines, GPUI_SIGN_INPUT_LINES) || inputExpressions.length !== GPUI_SIGN_INPUT_LINES.length || expressionsIn(doc).filter((e) => READS_INPUT.test(e)).length !== GPUI_SIGN_INPUT_LINES.length) {
    fail('reads a dispatch input outside the run-name and the gate step\'s HINT_TAG and HINT_RUN (each exactly once, in that order)');
  }
  const gateStep = (doc?.jobs?.gate?.steps ?? []).find((step) => step?.run === 'node scripts/desktop-gpui-gate.mjs gate "$RUNNER_TEMP/draft"');
  if (gateStep?.env?.HINT_TAG !== GPUI_SIGN_HINT_TAG || gateStep?.env?.HINT_RUN !== GPUI_SIGN_HINT_RUN) fail(`the gate step must take exactly HINT_TAG: ${GPUI_SIGN_HINT_TAG} and HINT_RUN: ${GPUI_SIGN_HINT_RUN}`);
  if (gateStep?.id !== 'gate' || !drSame(doc?.jobs?.gate?.outputs, GPUI_SIGN_GATE_OUTPUTS)) fail(`job "gate" outputs must be exactly ${JSON.stringify(GPUI_SIGN_GATE_OUTPUTS)}, from the gate step (id: gate): what the script writes, and nothing rebuilt`);
  // P26: the metadata key is named exactly once, in sign's signing step; the per-step rules below refuse it anywhere else.
  const keyUses = Object.entries(doc?.jobs ?? {}).flatMap(([name, job]) => (job?.steps ?? []).flatMap((step) => expressionsIn(step).filter((e) => /DESKTOP_METADATA_KEY_A/i.test(e)).map(() => name)));
  if (!drSame(keyUses, GPUI_METADATA_KEY_JOBS)) fail(`DESKTOP_METADATA_KEY_A must be named exactly once, in sign (found in: ${keyUses.join(', ') || 'none'})`);
  // The release split: sign, attach and publish read the gated tag from the gate, never one rebuilt from a prefix.
  for (const name of ['sign', 'attach', 'publish']) {
    if (doc?.jobs?.[name] && doc.jobs[name].env?.TAG !== GPUI_SIGN_TAG) fail(`job "${name}" must set env TAG: ${GPUI_SIGN_TAG} (the gated tag)`);
  }
  if (!drSame(doc?.permissions, {})) fail('the workflow permissions must be exactly {} (each job asks for its own)');
  if (Object.hasOwn(doc ?? {}, 'concurrency')) fail('has a workflow concurrency group, which silently cancels a pending run; the gate refuses overlapping runs instead');
  if (Object.hasOwn(doc ?? {}, 'env')) fail('has a workflow-level env; each job and step names what it needs');
  if (Object.hasOwn(doc ?? {}, 'defaults')) fail('has workflow-level defaults:, which would change the shell of every step that names none; a step that needs another shell says so itself');
  for (const expr of expressionsOf(text, doc)) {
    if (EXPOSES_SECRETS.test(expr)) fail('toJSON(secrets) exposes every secret');
    if (readsTriggeringRun(expr, ['head_sha', 'head_repository', 'pull_requests', 'head_commit'])) fail(`trusts the triggering run's ${expr.trim()}; the gate re-derives the commit`);
  }
  if (namesTriggeringRun(text, ['head_sha', 'head_repository', 'pull_requests', 'head_commit'])) fail("trusts the triggering run's head outside an expression; the gate re-derives the commit");
  if (/uses:\s*actions\/cache[@/]/.test(code)) fail('restores or saves a cache; the release build is clean');
  if (/aur\.archlinux\.org|ssh:\/\/aur@|makepkg|aurpublish/.test(code)) fail('publishes to the AUR; the recipe is a release asset only (D4)');
  const jobs = doc?.jobs ?? {};
  if (!drSame(Object.keys(jobs), GPUI_SIGN_JOBS)) fail(`jobs must be exactly ${GPUI_SIGN_JOBS.join(', ')}, in that order`);
  const stepText = (step) => [step?.name, step?.run, step?.uses, ...Object.values(step?.with ?? {}), ...Object.values(step?.env ?? {})].filter((v) => typeof v === 'string').join('\n');
  for (const [name, job] of Object.entries(jobs)) {
    const steps = Array.isArray(job?.steps) ? job.steps : [];
    const needs = [job?.needs ?? []].flat();
    if (!drSame([...needs].sort(), [...(GPUI_SIGN_NEEDS[name] ?? [])].sort())) fail(`job "${name}" must need exactly ${(GPUI_SIGN_NEEDS[name] ?? []).join(', ') || 'nothing'}`);
    if (Object.hasOwn(GPUI_SIGN_IF, name) ? job?.if !== GPUI_SIGN_IF[name] : Object.hasOwn(job ?? {}, 'if')) {
      fail(`job "${name}" must carry ${GPUI_SIGN_IF[name] ? `exactly if: ${GPUI_SIGN_IF[name]}` : 'no job-level if:'} (it runs only when its needs succeeded), got ${job?.if === undefined ? 'none' : `if: ${job.if}`}`);
    }
    if (job?.environment !== GPUI_SIGN_ENVIRONMENTS[name]) fail(`job "${name}" must ${GPUI_SIGN_ENVIRONMENTS[name] ? `run in environment: ${GPUI_SIGN_ENVIRONMENTS[name]}` : 'enter no environment'}`);
    if (Object.hasOwn(GPUI_SIGN_JOB_KEYS, name)) {
      releaseKeyProblems(name, job, GPUI_SIGN_JOB_KEYS[name], GPUI_SIGN_STEP_KEYS[name]).forEach(fail);
      if (steps.some((step) => Object.hasOwn(step ?? {}, 'shell') && !['bash', 'pwsh'].includes(step.shell))) fail(`job "${name}": a step's shell may be only bash or pwsh, nothing else`);
      if (!sameEnv(job?.env, GPUI_SIGN_JOB_ENV[name])) fail(`job "${name}" env must be exactly ${JSON.stringify(GPUI_SIGN_JOB_ENV[name] ?? {})}`);
    }
    // starved-watchdog and ask-releases-feed are pinned whole, env included.
    if (!['starved-watchdog', 'ask-releases-feed'].includes(name)) {
      stepEnvProblems(name, steps, GPUI_SIGN_NAMED_ENV[name] ?? {}, (step) => Object.hasOwn(GPUI_SIGN_STEP_ENV[name] ?? {}, step.run ?? '')
        || (name === 'build-mac' && Object.hasOwn(GPUI_SIGN_SECRET_STEPS[name] ?? {}, step.name ?? ''))).forEach(fail);
    }
    if (!drSame(job?.permissions, GPUI_SIGN_PERMISSIONS[name])) fail(`job "${name}" permissions must be exactly ${JSON.stringify(GPUI_SIGN_PERMISSIONS[name])}`);
    if (name === 'feed' ? !drSame(job?.concurrency, PAGES_CONCURRENCY) : Object.hasOwn(job ?? {}, 'concurrency')) {
      fail(name === 'feed' ? 'job "feed" must hold concurrency group pages, cancel-in-progress: false (with every job that pushes gh-pages)' : `job "${name}" has a concurrency group`);
    }
    // First attempt only for the jobs that build, sign and attach: a partial re-run would reuse the gate's outputs
    // without re-running it. The jobs after attach may run on a later attempt, so none of them reads the attempt at all.
    if (GPUI_SIGN_FIRST_ATTEMPT_JOBS.includes(name) && steps[0]?.run !== FIRST_ATTEMPT) fail(`job "${name}" must start with the step \`${FIRST_ATTEMPT}\` (first attempt only)`);
    // ... and nothing on that step may skip it or leave the line unrun.
    if (GPUI_SIGN_FIRST_ATTEMPT_JOBS.includes(name) && steps[0]?.run === FIRST_ATTEMPT
      && (Object.keys(steps[0]).some((key) => !FIRST_ATTEMPT_STEP_KEYS.includes(key)) || (Object.hasOwn(steps[0], 'shell') && steps[0].shell !== 'bash'))) {
      fail(`job "${name}": the first-attempt step may hold only ${FIRST_ATTEMPT_STEP_KEYS.join(', ')} (and shell: bash, nothing else): an if:, an env or another shell could let a later attempt through`);
    }
    if (Object.hasOwn(job ?? {}, 'defaults')) fail(`job "${name}" has defaults:, which would change the shell of every step that names none (the first-attempt step among them)`);
    if (Object.hasOwn(GPUI_SIGN_RUNS_ON, name) && job?.['runs-on'] !== GPUI_SIGN_RUNS_ON[name]) fail(`job "${name}" must run on exactly runs-on: ${GPUI_SIGN_RUNS_ON[name]} (the release hold added no Mac job)`);
    if (GPUI_SIGN_RERUN_JOBS.includes(name) && /run_attempt/i.test(JSON.stringify(job ?? {}))) fail(`job "${name}" must not check the run attempt: when it failed, "Re-run failed jobs" runs it again on the complete draft, without a Mac job`);
    for (const [run, env] of Object.entries(GPUI_SIGN_STEP_ENV[name] ?? {})) {
      const matching = steps.filter((s) => s?.run === run);
      if (matching.length !== 1 || !drSame(matching[0].env ?? {}, env)) fail(`job "${name}" step \`${run}\` must be one step and must have exactly env ${JSON.stringify(env)}`);
    }
    // Secrets only in the env of their one step; nowhere at job level, in a with:, or in a script.
    const { steps: _steps, ...jobKeys } = job ?? {};
    for (const expr of expressionsIn(jobKeys)) if (NAMES_SECRETS.test(expr)) fail(`job "${name}" names a secret at job level (\${{${expr}}})`);
    const allowedSteps = GPUI_SIGN_SECRET_STEPS[name] ?? {};
    for (const stepName of Object.keys(allowedSteps)) if (!steps.some((s) => s?.name === stepName)) fail(`job "${name}" lost its signing step "${stepName}"`);
    if (name === 'build-mac') {
      // The Apple secrets' step is found by its name (the other secret steps by their run: GPUI_SIGN_STEP_ENV).
      for (const [stepName, secrets] of Object.entries(allowedSteps)) {
        const env = Object.fromEntries(secrets.map((secret) => [secret, `\${{ secrets.${secret} }}`]));
        if (steps.some((s) => s?.name === stepName && !sameEnv(s.env, env))) fail(`job "${name}" step "${stepName}" must have exactly env ${JSON.stringify(env)}`);
      }
    }
    steps.forEach((step, index) => {
      const label = step?.name ?? step?.uses ?? step?.run?.split('\n')[0] ?? `step ${index + 1}`;
      const allowed = allowedSteps[step?.name];
      const { env = {}, ...rest } = step ?? {};
      for (const expr of expressionsIn(rest)) if (NAMES_SECRETS.test(expr)) fail(`job "${name}" step "${label}" names a secret outside its env (\${{${expr}}})`);
      for (const [key, value] of Object.entries(env ?? {})) {
        for (const expr of expressions(String(value))) {
          if (!NAMES_SECRETS.test(expr)) continue;
          const secret = /^\s*secrets\.([A-Z0-9_]+)\s*$/.exec(expr)?.[1];
          if (allowed === undefined || secret === undefined || !allowed.includes(secret) || key !== secret) {
            fail(`job "${name}" step "${label}" names a secret it may not (${key}: \${{${expr}}}); secrets live only in ${Object.entries(GPUI_SIGN_SECRET_STEPS).map(([j, s]) => `${j}: ${Object.keys(s).join(', ')}`).join('; ')}`);
          }
        }
      }
      if (isCheckout(step)) {
        if (step.with?.['persist-credentials'] !== false) fail(`job "${name}" keeps the checkout's credentials; set persist-credentials: false`);
        const ref = step.with?.ref;
        if (name === 'build-mac' && ref === MAIN_SHA) {
          // main's DMG mount helper, beside the gated tree: exactly that one script, at exactly that path.
          if (!drSame(step.with, GPUI_SIGN_HELPER_CHECKOUT)) fail(`job "build-mac" checks out main (ref: ${MAIN_SHA}) other than exactly ${JSON.stringify(GPUI_SIGN_HELPER_CHECKOUT)}`);
        } else if (name === 'build-mac' || name === 'build-win') {
          if (ref !== GATED_SHA) fail(`job "${name}" must check out ref: ${GATED_SHA} (the gated commit)`);
        } else if (ref !== undefined) fail(`job "${name}" checks out ref ${ref}; it runs main's code only`);
      }
      if (typeof step?.uses === 'string' && /^actions\/setup-(node|go)@/.test(step.uses) && (Object.hasOwn(step.with ?? {}, 'cache') || step.with?.['package-manager-cache'] !== false)) {
        fail(`job "${name}" must set package-manager-cache: false and no cache on ${step.uses.split('@')[0]}; the release is clean`);
      }
      if (typeof step?.uses === 'string' && step.uses.startsWith('actions/download-artifact@') && step.with?.['digest-mismatch'] !== 'error') fail(`job "${name}" downloads an artifact without digest-mismatch: error`);
      if (typeof step?.uses === 'string' && step.uses.startsWith('actions/download-artifact@') && (Object.hasOwn(step.with ?? {}, 'run-id') || Object.hasOwn(step.with ?? {}, 'github-token'))) fail(`job "${name}" downloads another run's artifact; only this run's jobs feed the release`);
      if (typeof step?.uses === 'string' && step.uses.startsWith('actions/upload-artifact@') && step.with?.['if-no-files-found'] !== 'error') fail(`job "${name}" uploads an artifact without if-no-files-found: error`);
    });
    if (name === 'build-mac') {
      const helper = steps.findIndex((s) => isCheckout(s) && s.with?.ref === MAIN_SHA);
      const attach = steps.findIndex((s) => String(s?.run ?? '').includes('.ci-main/scripts/ci-hdiutil.sh attach'));
      if (helper < 0 || attach < 0 || helper > attach || steps.filter((s) => isCheckout(s) && s.with?.ref === MAIN_SHA).length !== 1) {
        fail('job "build-mac" must check out main\'s scripts/ci-hdiutil.sh (GPUI_SIGN_HELPER_CHECKOUT) once, before the step that mounts the DMG with it');
      }
    }
    const all = steps.map(stepText).join('\n');
    for (const pin of GPUI_SIGN_STEPS[name] ?? []) {
      if (!all.includes(pin.replace(/^run: /, '')) || (pin.startsWith('run: ') && !steps.some((s) => s?.run === pin.slice(5)))) fail(`job "${name}" lost its pinned step: ${pin}`);
    }
  }
  // Each keyed build is one clean `cargo build --release --locked -p dilla-desktop`, default features only.
  for (const name of ['build-mac', 'build-win']) {
    const builds = (jobs[name]?.steps ?? []).filter((s) => typeof s?.run === 'string' && /\bcargo (build|install|rustc)\b/.test(s.run));
    if (builds.length !== 1 || builds[0].run !== 'cargo build --release --locked -p dilla-desktop' || builds[0].env?.DILLA_BUILD_SHA !== GATED_SHA) fail(`${name} runs exactly one \`cargo build --release --locked -p dilla-desktop\` with DILLA_BUILD_SHA: ${GATED_SHA}`);
  }
  // Both keyed builds attest what they build, twice (the retry): a deleted, fail-open or mis-gated attestation is reported.
  const signVersion = '\${{ needs.gate.outputs.version }}';
  const signAttested = {
    'build-mac': ['mac-arm64.dmg', 'mac-arm64.zip'].map((ext) => `\${{ runner.temp }}/mac-dist/dilla-${signVersion}-${ext}`),
    'build-win': [GPUI_WIN_ATTEST_SUBJECTS],
  };
  for (const [name, id] of [['build-mac', 'attest-mac'], ['build-win', 'attest-win']]) {
    for (const message of attestationProblems(jobs[name]?.steps ?? [], signAttested[name], id, name)) fail(message);
  }
  if (!sameJob(jobs['starved-watchdog'], GPUI_SIGN_WATCHDOG)) fail(`job "starved-watchdog" must be exactly ${JSON.stringify(GPUI_SIGN_WATCHDOG)}`);
  if (!drSame(jobs['ask-releases-feed'], GPUI_SIGN_ASK_FEED)) fail(`job "ask-releases-feed" must be exactly ${JSON.stringify(GPUI_SIGN_ASK_FEED)}`);
  // Both that start one are pinned whole just above.
  for (const [name, job] of Object.entries(jobs)) {
    if (!['ask-releases-feed', 'starved-watchdog'].includes(name) && (job?.steps ?? []).some((step) => STARTS_A_WORKFLOW.test(String(step?.run ?? '')))) fail(`job "${name}" starts a workflow; only ask-releases-feed (releases-feed.yml) and starved-watchdog (ci-rerun-starved.yml) do`);
  }
  // The watchdog's cancel is safe only while nothing has touched the draft, whatever GPUI_SIGN_NEEDS comes to say.
  for (const name of GPUI_SIGN_NEED_BOTH_BUILDS) {
    const needs = [jobs[name]?.needs ?? []].flat();
    if (!['build-mac', 'build-win'].every((build) => needs.includes(build))) fail(`job "${name}" must need both build-mac and build-win: starved-watchdog cancels the run while one of them has no runner, which is safe only because nothing has touched the draft by then`);
  }
  gpuiSignStoreProblems(jobs, stepText, fail);
  for (const message of gpuiSignHoldProblems(jobs, stepText)) fail(message);
  // feed checks a desktop-v tag's re-signed gpui-alpha/ against the branch after the clone and before the commit:
  // after the commit it would compare the new document with itself and always pass.
  const feedSteps = jobs.feed?.steps ?? [];
  const feedAt = (test) => feedSteps.findIndex((s) => typeof s?.run === 'string' && test(s.run));
  const feedClone = feedAt((run) => run === PAGES_CLONE);
  const feedResign = feedAt((run) => run.includes('desktop-gpui-feed.mjs check-resign "$RUNNER_TEMP/pages/gpui-alpha/'));
  const feedCommit = feedAt((run) => /pages-branch\.mjs commit /.test(run));
  if (!(feedClone >= 0 && feedResign > feedClone && feedCommit > feedResign)) fail('job "feed" must check the re-signed gpui-alpha/ against the gh-pages checkout after the clone and before the commit');
  // The release hold: feed checks that the release is public before it touches gh-pages, in a step nothing skips.
  const feedPublic = feedAt((run) => run === GPUI_FEED_PUBLIC);
  if (!(feedPublic >= 0 && feedClone > feedPublic && feedCommit > feedPublic) || Object.hasOwn(feedSteps[feedPublic] ?? {}, 'if')) {
    fail(`job "feed" must check that the release is public before it clones, commits or pushes gh-pages: one step \`${GPUI_FEED_PUBLIC}\`, with no if:`);
  }
  // feed commits to the gh-pages branch; no Pages artifact (checkPagesPushes pins the push).
  if ((jobs.feed?.steps ?? []).some((s) => typeof s?.uses === 'string' && /^actions\/(?:deploy-pages|upload-pages-artifact)@/.test(s.uses))) fail('job "feed" deploys a Pages artifact; it commits desktop/ to the gh-pages branch');
  const undrafts = Object.values(jobs).flatMap((job) => job?.steps ?? []).filter((s) => TAKES_OUT_OF_DRAFT.test(stepText(s)));
  if (undrafts.length !== 1) fail('exactly one step, publish\'s last, may take the release out of draft');
  problems.push(...bareHdiutilProblems(text, file));
  return problems;
}

/** A step that takes a release out of draft: `gh release edit`, or draft=false in any spelling (--draft=false, -F draft=false). */
const TAKES_OUT_OF_DRAFT = /\bdraft[= ]+false\b|gh release edit/;

/**
 * The release hold's rules of desktop-sign.yml (backlog R4): what attach and publish each do, and the signed feed that
 * outlives the wait. Returns one message per problem.
 *
 * attach attaches the files, then re-downloads and checks them, and never takes the release out of draft. Its one
 * output is written by the step that uploads SHA256SUMS. publish is exactly five steps: nothing but the re-check and the
 * un-draft runs after the go, the re-check runs on the dry-run tag too, and only the un-draft, last, carries an if.
 */
function gpuiSignHoldProblems(jobs, stepText) {
  const problems = [];
  const runs = (steps, test) => steps.findIndex((s) => typeof s?.run === 'string' && test(s.run));
  // attach.
  const attachSteps = Array.isArray(jobs.attach?.steps) ? jobs.attach.steps : [];
  const upload = runs(attachSteps, (run) => run.includes('gh release upload'));
  const check = runs(attachSteps, (run) => run.includes('gh release download "$TAG" --dir "$RUNNER_TEMP/check"'));
  if (!(upload >= 0 && check > upload)) problems.push('job "attach" attaches the files, then re-downloads and checks them');
  if (attachSteps.some((s) => TAKES_OUT_OF_DRAFT.test(stepText(s)))) problems.push('job "attach" never takes the release out of draft; publish does, as its last step, after the go');
  if (!drSame(jobs.attach?.outputs, GPUI_SIGN_ATTACH_OUTPUTS)) problems.push(`job "attach" outputs must be exactly ${JSON.stringify(GPUI_SIGN_ATTACH_OUTPUTS)} (the SHA-256 of the SHA256SUMS it uploaded)`);
  const ids = attachSteps.filter((s) => s?.id === 'attach');
  if (ids.length !== 1 || ids[0] !== attachSteps[upload] || !String(ids[0].run ?? '').endsWith(`gh release upload "$TAG" "$RUNNER_TEMP/sums/SHA256SUMS" --clobber\n${GPUI_SIGN_ATTACH_SUMS}\n`)) {
    problems.push(`job "attach": the step that uploads SHA256SUMS has id: attach, and its last line, right after that upload, is \`${GPUI_SIGN_ATTACH_SUMS}\``);
  }
  // sign: the signed feed is kept for as long as a hold may last.
  const feedUploads = (jobs.sign?.steps ?? []).filter((s) => String(s?.uses ?? '').startsWith('actions/upload-artifact@'));
  if (feedUploads.length !== 1 || !drSame(feedUploads[0].with, GPUI_SIGN_FEED_UPLOAD)) {
    problems.push(`job "sign" must upload the signed feed exactly as ${JSON.stringify(GPUI_SIGN_FEED_UPLOAD)} (30 days: publish and feed read it after a release was held)`);
  }
  // publish.
  const publish = jobs.publish ?? {};
  const steps = Array.isArray(publish.steps) ? publish.steps : [];
  if (!drSame(publish.env, GPUI_SIGN_PUBLISH_ENV)) problems.push(`job "publish" env must be exactly ${JSON.stringify(GPUI_SIGN_PUBLISH_ENV)}`);
  const otherKeys = (object, allowed) => Object.keys(object ?? {}).filter((key) => !allowed.includes(key));
  const jobKeys = otherKeys(publish, GPUI_SIGN_PUBLISH_JOB_KEYS);
  if (jobKeys.length) problems.push(`job "publish" may hold only the keys ${GPUI_SIGN_PUBLISH_JOB_KEYS.join(', ')} (found ${jobKeys.join(', ')}): nothing else decides where or how it runs after the go`);
  const stepKeys = [...new Set(steps.flatMap((step) => otherKeys(step, GPUI_SIGN_PUBLISH_STEP_KEYS)))];
  if (stepKeys.length) problems.push(`job "publish": a step may hold only the keys ${GPUI_SIGN_PUBLISH_STEP_KEYS.join(', ')} (found ${stepKeys.join(', ')}): a shell: or a working-directory: would change how the pinned lines run`);
  const recheck = runs(steps, (run) => run === GPUI_SIGN_PUBLISH_RECHECK);
  const undraft = runs(steps, (run) => run === GPUI_SIGN_UNDRAFT);
  if (!(recheck >= 0 && undraft === recheck + 1 && undraft === steps.length - 1)) problems.push('publish checks the draft again and only then, as its last step, publishes');
  if (undraft >= 0 && steps[undraft]?.if !== GPUI_SIGN_PUBLISH_IF) problems.push(`publish's last step must carry exactly if: ${GPUI_SIGN_PUBLISH_IF} (the D9 dry-run tag is never published, and a release that is already public is left as it is)`);
  if (steps.filter((s) => s?.id === GPUI_SIGN_PUBLISH_RECHECK_ID).length !== 1 || steps[recheck]?.id !== GPUI_SIGN_PUBLISH_RECHECK_ID) problems.push(`job "publish": the re-check has id: ${GPUI_SIGN_PUBLISH_RECHECK_ID}, and no other step does (the un-draft reads its state output)`);
  if (steps.some((s, i) => i !== undraft && Object.hasOwn(s ?? {}, 'if'))) problems.push('job "publish": only its last step carries an if: (the re-check runs on the dry-run tag too, so the held path is never a rarely used one)');
  const [checkout, node, feed] = steps;
  const shape = steps.length === 5 && isCheckout(checkout) && drSame(checkout.with, { 'persist-credentials': false })
    && /^actions\/setup-node@/.test(String(node?.uses ?? '')) && drSame(node.with, { 'node-version-file': '.nvmrc', 'package-manager-cache': false })
    && String(feed?.uses ?? '').startsWith('actions/download-artifact@') && drSame(feed.with, GPUI_SIGN_PUBLISH_FEED);
  if (!shape) {
    problems.push(`job "publish" runs exactly five steps: main's checkout (persist-credentials: false and nothing else), setup-node, the signed feed (${JSON.stringify(GPUI_SIGN_PUBLISH_FEED)}), the re-check and the un-draft; nothing else runs after the go`);
  }
  return problems;
}

/**
 * A job-level `continue-on-error: true`, for the two jobs allowed to fail without failing the run, so releases-feed.yml
 * (which signs only after a successful desktop sign run) still signs: store-submit (Windows Store plan Task 6, fix round
 * 1, controller ruling I2: ci-rerun-starved.yml never sees a Store failure either) and starved-watchdog, which only
 * watches. Only that exact line, directly in one of those jobs.
 */
function isFailOpenJob(lines, i) {
  if (lines[i] !== '    continue-on-error: true') return false;
  for (let j = i - 1; j >= 0; j--) if (/^ {2}[a-z][a-z-]*:\s*$/.test(lines[j])) return ['  store-submit:', '  starved-watchdog:'].includes(lines[j]);
  return false;
}

/** The Windows Store plan (Task 6) rules of desktop-sign.yml: build-win's Store gate, MSIX and setup, and store-submit. Each problem goes to `report`. */
function gpuiSignStoreProblems(jobs, stepText, report) {
  // build-win: its outputs, then Store gate -> Package the MSIX -> Upload the MSIX -> the setup, after the version check.
  const win = jobs['build-win'];
  const winSteps = Array.isArray(win?.steps) ? win.steps : [];
  if (win && !drSame(win.outputs, GPUI_SIGN_BUILD_WIN_OUTPUTS)) report(`job "build-win" outputs must be exactly ${JSON.stringify(GPUI_SIGN_BUILD_WIN_OUTPUTS)} (listed and web_page from the Store gate)`);
  const winAt = (test) => winSteps.findIndex(test);
  const version = winAt((s) => String(s?.run ?? '').includes('test "$got" = "Dilla $VERSION (${SHA:0:12})"'));
  const gate = winAt((s) => s?.name === 'Store gate' && s?.id === 'store' && s?.run === GPUI_SIGN_STORE_GATE);
  const pkg = winAt((s) => s?.name === 'Package the MSIX' && s?.shell === 'pwsh' && s?.run === GPUI_SIGN_MSIX_PACKAGE);
  const upload = winAt((s) => s?.name === 'Upload the MSIX');
  const setup = winAt((s) => s?.run === GPUI_WIN_SETUP_RUN);
  if (win && !(version >= 0 && gate > version && pkg > gate && upload > pkg && setup > upload)) report('job "build-win" runs the Store gate, then "Package the MSIX", then "Upload the MSIX", then the setup (by the bridge mode), after the version check');
  const up = winSteps[upload];
  if (win && (!String(up?.uses ?? '').startsWith('actions/upload-artifact@') || !drSame(up?.with, GPUI_SIGN_MSIX_UPLOAD))) report(`job "build-win" step "Upload the MSIX" must upload exactly ${JSON.stringify(GPUI_SIGN_MSIX_UPLOAD)}`);
  // Every run attests (I1): the subjects step, after the setup's digests, then the first attestation with no if: of its
  // own; the subjects are the setup alone on the dry run and the setup plus the MSIX otherwise (GPUI_WIN_SUBJECTS_RUN).
  const subjects = winAt((s) => s?.id === 'subjects' && s?.run === GPUI_WIN_SUBJECTS_RUN);
  const digests = winAt((s) => s?.id === 'digests');
  const attest = winAt((s) => s?.id === 'attest-win');
  if (win && !(digests >= 0 && subjects > digests && attest > subjects)) report('job "build-win" computes the attestation subjects ("Attestation subjects", id: subjects) after the digests and before the attestation');
  if (attest >= 0 && Object.hasOwn(winSteps[attest], 'if')) report('job "build-win": the attestation runs on every run, the dry run too (no if:); the subjects step picks the setup alone or the setup and the MSIX');
  // Only the D9 dry run (no Store version for 0.0.0) skips the MSIX steps; nothing else may.
  for (const index of [pkg, upload, winAt((s) => s?.id === 'msix-digest')]) {
    if (index >= 0 && winSteps[index]?.if !== GPUI_SIGN_DRY_RUN_FALSE) report(`job "build-win" step "${winSteps[index]?.name}" must carry exactly if: ${GPUI_SIGN_DRY_RUN_FALSE} (the dry run has no Store version)`);
  }
  // The MSIX appears only in build-win and store-submit: never in publish's uploads, SHA256SUMS, the feed or the sign job.
  for (const [name, job] of Object.entries(jobs)) {
    if (name === 'build-win' || name === 'store-submit') continue;
    if ((job?.steps ?? []).some((s) => /\.msix\b|desktop-gpui-win-msix/.test(stepText(s)))) report(`job "${name}": the MSIX (.msix, desktop-gpui-win-msix) appears only in build-win and store-submit; it is never a release asset, in SHA256SUMS or in the feed`);
  }
  // The Store names (vars and the secret) only in store-submit's one step.
  for (const [name, job] of Object.entries(jobs)) {
    const { steps = [], ...jobKeys } = job ?? {};
    if (/MS_STORE_/i.test(JSON.stringify(jobKeys))) report(`job "${name}": MS_STORE_* appears only in store-submit's step "${STORE_SUBMIT_STEP}"`);
    for (const step of Array.isArray(steps) ? steps : []) {
      if (/MS_STORE_/i.test(JSON.stringify(step ?? {})) && !(name === 'store-submit' && step?.name === STORE_SUBMIT_STEP)) report(`job "${name}": MS_STORE_* appears only in store-submit's step "${STORE_SUBMIT_STEP}"`);
    }
  }
  // store-submit: ubuntu-latest, a bounded run, its env; "Store listed?" first, every later step gated on it; main's
  // code in a credential-free sparse checkout; the MSIX checked against build-win's digest.
  const store = jobs['store-submit'];
  if (store) {
    const steps = Array.isArray(store.steps) ? store.steps : [];
    if (store['runs-on'] !== 'ubuntu-latest') report('job "store-submit" runs on ubuntu-latest');
    if (store['timeout-minutes'] !== STORE_SUBMIT_TIMEOUT_MINUTES) report(`job "store-submit" must have timeout-minutes: ${STORE_SUBMIT_TIMEOUT_MINUTES} (above msstore-submit.mjs's worst case, the upload plus 60 polls, with margin)`);
    if (store['continue-on-error'] !== true) report('job "store-submit" must carry continue-on-error: true (a failed submission never turns the run red, so releases-feed still signs)');
    if (!drSame(store.env, STORE_SUBMIT_ENV_JOB)) report(`job "store-submit" env must be exactly ${JSON.stringify(STORE_SUBMIT_ENV_JOB)}`);
    const listed = steps[0];
    if (listed?.name !== 'Store listed?' || listed?.id !== 'listed' || Object.hasOwn(listed ?? {}, 'if')) report('job "store-submit": its first step is "Store listed?" (id: listed), which always runs');
    steps.slice(1).forEach((step) => {
      if (step?.if !== STORE_SUBMIT_LISTED_IF) report(`job "store-submit": every step after "Store listed?" must carry exactly if: ${STORE_SUBMIT_LISTED_IF} ("${step?.name ?? step?.uses}" does not)`);
    });
    const checkouts = steps.filter(isCheckout);
    if (checkouts.length !== 1 || !drSame(checkouts[0].with, STORE_SUBMIT_CHECKOUT)) report(`job "store-submit" must check out exactly main's ${STORE_SUBMIT_CHECKOUT['sparse-checkout'].trim().split('\n').join(', ')} (sparse, no cone, persist-credentials: false)`);
    const submit = steps.findIndex((s) => s?.name === STORE_SUBMIT_STEP);
    const verify = steps.findIndex((s) => String(s?.run ?? '').includes('sha256sum --check --strict'));
    const fetch = steps.findIndex((s) => String(s?.uses ?? '').startsWith('actions/download-artifact@') && s?.with?.name === GPUI_SIGN_MSIX_ARTIFACT);
    if (!(fetch > 0 && verify > fetch && submit > verify && submit === steps.length - 1)) report('job "store-submit" fetches the MSIX, checks it against build-win\'s msix_sha256, then, last, submits it');
    if (steps[verify] && steps[verify].env?.MSIX_SHA256 !== '${{ needs.build-win.outputs.msix_sha256 }}') report('job "store-submit" checks the MSIX against MSIX_SHA256: ${{ needs.build-win.outputs.msix_sha256 }}');
  }
}

/**
 * The release split (Task 9): Pages is served from the gh-pages branch, one folder per workflow (scripts/pages-branch.mjs).
 * A job that pushes the branch is one of PAGES_PUSHERS, commits only its own folders, holds the `pages` concurrency
 * group (pushes never overlap, so each is a fast-forward), asks for contents: read and nothing else (never contents:
 * write: only the deploy key updates the branch), enters no environment but desktop-release (the protected, main-only
 * one that holds the deploy key), clones the branch into $RUNNER_TEMP/pages with the read token's credential helper
 * (PAGES_GIT_ENV), pushes it with exactly PAGES_PUSH in the step PAGES_PUSH_STEP (SSH, the deploy key, pinned host
 * keys, never --force) whose env is exactly PAGES_PUSH_ENV, then checks the live site. No workflow deploys a Pages
 * artifact any more. Across every workflow: GH_PAGES_DEPLOY_KEY is named only in those push steps, never beside a
 * DESKTOP_METADATA_KEY_* secret; no step switches off SSH host-key checking or runs ssh-keyscan; and the pinned
 * known_hosts file holds exactly github.com's published keys.
 */

export function checkPagesPushes(root) {
  const problems = [];
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return problems; }
  for (const file of files) {
    let doc;
    try { doc = yaml.load(readFileSync(join(dir, file), 'utf8')); } catch { continue; /* its own check reports invalid YAML */ }
    if (RELEASE_WORKFLOW_FILES.includes(file) && writesContents(doc?.permissions)) problems.push(`${file}: the workflow grants contents: write; only the jobs that need it ask for it, at job level`);
    for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
      const fail = (message) => problems.push(`${file}: job "${name}" ${message}`);
      const steps = Array.isArray(job?.steps) ? job.steps : [];
      if (steps.some((s) => typeof s?.uses === 'string' && PAGES_ACTION.test(s.uses))) fail('deploys a Pages artifact; Pages is served from the gh-pages branch (scripts/pages-branch.mjs)');
      if (job?.environment === 'github-pages' || job?.environment?.name === 'github-pages') fail('enters the github-pages environment; Pages is served from the gh-pages branch');
      const pushes = steps.filter((s) => GIT_PUSH.test(String(s?.run ?? '')));
      const folders = [...new Set(steps.flatMap((s) => [...String(s?.run ?? '').matchAll(PAGES_COMMIT)].map((m) => m[1])))].sort();
      if (pushes.length === 0 && folders.length === 0) continue;
      const owned = PAGES_PUSHERS[`${file}:${name}`];
      if (!owned) { fail(`pushes or commits gh-pages, but no gh-pages folder is its (${Object.keys(PAGES_PUSHERS).join(', ')} are the only ones)`); continue; }
      if (!drSame(job?.concurrency, PAGES_CONCURRENCY)) fail('pushes gh-pages outside the pages concurrency group (concurrency: { group: pages, cancel-in-progress: false })');
      if (!drSame(job?.permissions, { contents: 'read' })) fail('pushes gh-pages; its permissions must be exactly {"contents":"read"} (only the deploy key updates gh-pages, never contents: write)');
      if (job?.environment !== PAGES_ENVIRONMENT) fail(`pushes gh-pages outside environment: ${PAGES_ENVIRONMENT} (the protected main-only environment every gh-pages push runs in)`);
      if (!drSame(folders, [...owned].sort())) fail(`commits ${folders.join(', ') || 'no folder'}; it owns exactly ${owned.join(', ')}`);
      const push = pushes.length === 1 ? steps.indexOf(pushes[0]) : -1;
      if (push < 0 || pushes[0].run !== PAGES_PUSH || pushes[0].name !== PAGES_PUSH_STEP || !drSame(pushes[0].env, PAGES_PUSH_ENV) || pushes[0]['working-directory'] !== PAGES_PUSH_DIR) {
        fail(`must push once, in the step "${PAGES_PUSH_STEP}", exactly PAGES_PUSH (\`${PAGES_PUSH_TARGET}\` with the deploy key, never --force) in ${PAGES_PUSH_DIR}, with env ${JSON.stringify(PAGES_PUSH_ENV)}`);
      }
      const clone = steps.findIndex((s) => s?.run === PAGES_CLONE && drSame(s?.env, PAGES_GIT_ENV));
      const commit = steps.findIndex((s) => /pages-branch\.mjs commit /.test(String(s?.run ?? '')));
      const verify = steps.findIndex((s) => /desktop-gpui-pages\.mjs verify "\$RUNNER_TEMP\/pages"/.test(String(s?.run ?? '')));
      if (!(clone >= 0 && commit > clone && push > commit && verify > push)) fail(`must clone gh-pages (\`${PAGES_CLONE}\`), commit its folder, push, then verify the live site, in that order`);
    }
  }
  return [...problems, ...checkDeployKey(root)];
}

/** Where a workflow names GH_PAGES_DEPLOY_KEY or switches off SSH host-key checks; and the pinned known_hosts file. */
export function checkDeployKey(root) {
  const problems = [];
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return problems; }
  const named = (value) => new RegExp(PAGES_DEPLOY_KEY, 'i').test(JSON.stringify(value ?? {}));
  for (const file of files) {
    let text, doc;
    try { text = readFileSync(join(dir, file), 'utf8'); doc = yaml.load(text); } catch { continue; /* its own check reports invalid YAML */ }
    text.split('\n').forEach((line, i) => {
      if (SSH_TRUST_ON_FIRST_USE.test(line)) problems.push(`${file}:${i + 1}: switches off SSH host-key checking or scans host keys at run time; github.com's keys are pinned in ${GITHUB_KNOWN_HOSTS_FILE}`);
    });
    if (named({ ...doc, jobs: undefined })) problems.push(`${file}: names ${PAGES_DEPLOY_KEY} at workflow level; only the gh-pages push steps may`);
    for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
      const { steps = [], ...jobKeys } = job ?? {};
      if (named(jobKeys)) problems.push(`${file}: job "${name}" names ${PAGES_DEPLOY_KEY} at job level; only its gh-pages push step may`);
      for (const step of Array.isArray(steps) ? steps : []) {
        if (!named(step)) continue;
        const label = step?.name ?? step?.uses ?? String(step?.run ?? '').split('\n')[0];
        const pusher = Object.hasOwn(PAGES_PUSHERS, `${file}:${name}`) && job?.environment === PAGES_ENVIRONMENT;
        if (!pusher || step?.name !== PAGES_PUSH_STEP || step?.run !== PAGES_PUSH || !drSame(step?.env, PAGES_PUSH_ENV)) {
          problems.push(`${file}: job "${name}" step "${label}" names ${PAGES_DEPLOY_KEY}; only the gh-pages push steps (${Object.keys(PAGES_PUSHERS).join(', ')}, in environment: ${PAGES_ENVIRONMENT}) may, exactly as PAGES_PUSH`);
        }
        if (/DESKTOP_METADATA_KEY/i.test(JSON.stringify(step))) problems.push(`${file}: job "${name}" step "${label}" holds ${PAGES_DEPLOY_KEY} beside a DESKTOP_METADATA_KEY secret; the two keys never share a step`);
      }
    }
  }
  let hosts = null;
  try { hosts = readFileSync(join(root, GITHUB_KNOWN_HOSTS_FILE), 'utf8'); } catch { /* reported below */ }
  if (hosts !== GITHUB_KNOWN_HOSTS.join('\n') + '\n') problems.push(`${GITHUB_KNOWN_HOSTS_FILE}: must hold exactly github.com's published SSH host keys (ed25519, ecdsa, rsa), one line each`);
  return problems;
}

/**
 * Who can reach the desktop-release environment's secrets (DESKTOP_METADATA_KEY_A, GH_PAGES_DEPLOY_KEY), across every
 * workflow (security re-review of the deploy key): the per-workflow checks name the secrets they allow, but any job
 * that enters the environment receives all of them, and `toJSON(secrets)` or `secrets[...]` reads one without naming
 * it. So only the `file:job` pairs of DESKTOP_RELEASE_JOBS may enter desktop-release (as a string, as `{ name }`, in any
 * case), no job anywhere names its environment through an expression, no workflow reads `toJSON(secrets)`,
 * `secrets[...]` or `secrets.*`, no job calls a reusable workflow but a local ./.github/workflows/ file, and no
 * workflow with a job in an environment runs on pull_request_target.
 *
 * The release hold (backlog R4): desktop-publish is the environment whose reviewer's approval publishes a desktop
 * release. Only the `file:job` pairs of DESKTOP_PUBLISH_JOBS may enter it (in any form or case of the name): another
 * job there would wait for the same approval, and be started by it. It holds no secret, so a job that enters it names
 * none, anywhere.
 */
export const DESKTOP_RELEASE_JOBS = Object.freeze([
  'desktop-sign.yml:build-mac',
  'desktop-sign.yml:sign',
  'desktop-sign.yml:feed',
  'releases-feed.yml:sign',
  'releases-feed.yml:pages',
  // The Store auth proof (Task 5): it needs the environment's MS_STORE_* vars; checkStoreAuthCheckWorkflow pins it.
  'store-auth-check.yml:check',
  // The Store submission (Task 6): the Entra federated credential matches exactly this environment.
  'desktop-sign.yml:store-submit',
  // The hand-run Store submission of a published release: the same vars and credential; checkStoreSubmitWorkflow pins it.
  'store-submit.yml:submit',
]);
/** The one job that may enter PUBLISH_ENVIRONMENT (the release hold). It is not in DESKTOP_RELEASE_JOBS: no key reaches it. */
export const DESKTOP_PUBLISH_JOBS = Object.freeze(['desktop-sign.yml:publish']);
const SECRETS_BY_EXPRESSION = [
  { re: EXPOSES_SECRETS, what: 'toJSON(secrets)' },
  { re: /\bsecrets\s*\[/i, what: 'secrets[...]' },
  { re: /\bsecrets\s*\.\s*\*/i, what: 'secrets.*' },
];
/** The trigger names of a workflow's `on:` (a string, a list or a map). */
const triggerNames = (on) => (typeof on === 'string' ? [on] : Array.isArray(on) ? on.map(String) : on && typeof on === 'object' ? Object.keys(on) : []);

export function checkSecretsReach(root) {
  const problems = [];
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return problems; }
  for (const file of files) {
    let text, doc;
    try { text = readFileSync(join(dir, file), 'utf8'); doc = yaml.load(text); } catch { continue; /* its own check reports invalid YAML */ }
    // Read as one text, not line by line: an expression may run over a line break.
    const code = text.replace(/^[ \t]*#.*$/gm, '');
    for (const { re, what } of SECRETS_BY_EXPRESSION) {
      for (const { index } of code.matchAll(new RegExp(re.source, 'gi'))) {
        problems.push(`${file}:${code.slice(0, index).split('\n').length}: reads ${what}; a step names each secret it needs in its env`);
      }
      // As GitHub reads it too: a `#` line of a script is no YAML comment, and a quoted scalar may hold escapes.
      if (!re.test(code) && expressionsIn(doc).some((expr) => re.test(expr))) problems.push(`${file}: reads ${what}; a step names each secret it needs in its env`);
    }
    let environments = false;
    for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
      // A reusable workflow from another repository runs code this repository does not pin or check.
      if (job && typeof job === 'object' && Object.hasOwn(job, 'uses') && !(typeof job.uses === 'string' && /^\.\/\.github\/workflows\/[^/@]+\.ya?ml$/.test(job.uses))) {
        problems.push(`${file}: job "${name}" calls a reusable workflow that is not a local ./.github/workflows/ file`);
      }
      if (!job || typeof job !== 'object' || !Object.hasOwn(job, 'environment')) continue;
      environments = true;
      const env = job.environment;
      const envName = typeof env === 'string' ? env : env && typeof env === 'object' ? env.name : undefined;
      if (typeof envName !== 'string' || envName.includes('${{') || JSON.stringify(env).includes('${{')) {
        problems.push(`${file}: job "${name}" names its environment through an expression or not as a plain name; environments are named literally`);
        continue;
      }
      if (envName.trim().toLowerCase() === PAGES_ENVIRONMENT && !DESKTOP_RELEASE_JOBS.includes(`${file}:${name}`)) {
        problems.push(`${file}: job "${name}" enters environment: ${PAGES_ENVIRONMENT}, which holds the release keys; only ${DESKTOP_RELEASE_JOBS.join(', ')} may`);
      }
      if (envName.trim().toLowerCase() === PUBLISH_ENVIRONMENT) {
        if (!DESKTOP_PUBLISH_JOBS.includes(`${file}:${name}`)) {
          problems.push(`${file}: job "${name}" enters environment: ${PUBLISH_ENVIRONMENT}, whose reviewer's approval publishes a desktop release; only ${DESKTOP_PUBLISH_JOBS.join(', ')} may`);
        }
        if (namesSecret(job)) {
          problems.push(`${file}: job "${name}" enters environment: ${PUBLISH_ENVIRONMENT} and names a secret; that environment holds none, and its job names none`);
        }
      }
    }
    if (environments && triggerNames(doc?.on).includes('pull_request_target')) {
      problems.push(`${file}: runs on pull_request_target and has a job in an environment; a pull request's code must never reach an environment's secrets`);
    }
  }
  return problems;
}

/**
 * releases-feed.yml (release split, Task 9): the releases feed, re-signed when either product's release completes. A
 * shared workflow, so a server release starts no desktop workflow. Pinned: the triggers (completed runs of the server
 * release and the desktop sign workflows, by their names, plus a plain dispatch for recovery), no workflow token,
 * concurrency or env, the two jobs, sign's condition (a successful triggering run, or a dispatch on main) and its
 * main-file check, sign in desktop-release with DESKTOP_METADATA_KEY_A named once, in its network-free signing step,
 * pages in the pages concurrency group (checkPagesPushes), and the old releases-sign steps. Across every workflow, only
 * desktop-sign.yml's and this workflow's sign jobs name the key.
 */
export const RELEASES_FEED_FILE = 'releases-feed.yml';
export const RELEASES_FEED_JOBS = ['sign', 'pages'];
export const RELEASES_FEED_SIGN_IF = "(github.event_name == 'workflow_run' && github.event.workflow_run.conclusion == 'success') || (github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main')";
/** The jobs, across every workflow, that may name DESKTOP_METADATA_KEY_A. */
export const METADATA_KEY_HOLDERS = ['desktop-sign.yml:sign', 'releases-feed.yml:sign'];
const RELEASES_FEED_PERMISSIONS = { sign: { contents: 'read' }, pages: { contents: 'read' } };
const RELEASES_FEED_KEY_STEP = 'Sign the releases feed (the only step with DESKTOP_METADATA_KEY_A)';
export const RELEASES_FEED_STEP_ENV = {
  sign: {
    'node scripts/releases-feed.mjs fetch "$RUNNER_TEMP/releases-list.json"': { GH_TOKEN: '${{ github.token }}' },
    'node scripts/releases-feed.mjs build "$RUNNER_TEMP/releases-list.json" "$RUNNER_TEMP/releases"': { DESKTOP_METADATA_KEY_A: '${{ secrets.DESKTOP_METADATA_KEY_A }}' },
  },
  pages: {
    [PAGES_CLONE]: PAGES_GIT_ENV,
    [PAGES_PUSH]: PAGES_PUSH_ENV,
    'node scripts/desktop-gpui-pages.mjs verify "$RUNNER_TEMP/pages" releases --watch-desktop': { GH_TOKEN: '${{ github.token }}' },
  },
};
export const RELEASES_FEED_STEPS = {
  sign: [
    'test "$GITHUB_REF" = refs/heads/main',
    'test "$GITHUB_WORKFLOW_REF" = "$GITHUB_REPOSITORY/.github/workflows/releases-feed.yml@refs/heads/main"',
    'run: node scripts/releases-feed.mjs fetch "$RUNNER_TEMP/releases-list.json"',
    'run: node scripts/releases-feed.mjs build "$RUNNER_TEMP/releases-list.json" "$RUNNER_TEMP/releases"',
    'run: node scripts/releases-feed.mjs verify "$RUNNER_TEMP/releases/releases.json" "$RUNNER_TEMP/releases/releases.json.sig"',
    'releases-signed-feed',
  ],
  pages: [
    'releases-signed-feed',
    'run: node scripts/releases-feed.mjs verify "$RUNNER_TEMP/signed/releases.json" "$RUNNER_TEMP/signed/releases.json.sig"',
    `run: ${PAGES_CLONE}`,
    'run: node scripts/desktop-gpui-pages.mjs releases-folder "$RUNNER_TEMP/signed" "$RUNNER_TEMP/pages/releases" "$RUNNER_TEMP/folders/releases"',
    'run: node scripts/pages-branch.mjs commit "$RUNNER_TEMP/pages" releases "$RUNNER_TEMP/folders/releases" "releases re-signed"',
    PAGES_PUSH_TARGET,
    // Also the live desktop feed it does not commit: a desktop-sign feed job cancelled in the pages group is caught here.
    'run: node scripts/desktop-gpui-pages.mjs verify "$RUNNER_TEMP/pages" releases --watch-desktop',
  ],
};

/** Every `file:job` that names DESKTOP_METADATA_KEY_A anywhere in the job. */
function metadataKeyHolders(root) {
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return []; }
  const holders = [];
  for (const file of files) {
    let doc;
    try { doc = yaml.load(readFileSync(join(dir, file), 'utf8')); } catch { continue; }
    if (expressionsIn({ ...doc, jobs: undefined }).some((e) => /DESKTOP_METADATA_KEY_A/i.test(e))) holders.push(`${file}:(workflow)`);
    for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
      if (/DESKTOP_METADATA_KEY_A/i.test(JSON.stringify(job ?? {}))) holders.push(`${file}:${name}`);
    }
  }
  return holders;
}

export function checkReleasesFeedWorkflow(root) {
  const file = RELEASES_FEED_FILE;
  const problems = [];
  const fail = (message) => problems.push(`${file}: ${message}`);
  let text, doc;
  try {
    text = readFileSync(join(root, '.github', 'workflows', file), 'utf8');
    doc = yaml.load(text);
  } catch (error) { return [`${file}: ${error.code === 'ENOENT' ? 'missing' : `invalid YAML (${error.message.split('\n')[0]})`}`]; }
  const allLines = text.split('\n');
  allLines.forEach((line, i) => {
    checkActionReference(line, file, i + 1, problems);
    for (const { re, what } of FORBIDDEN) {
      if (re.test(line)) problems.push(`${file}:${i + 1}: forbidden "${what}" — a release is fail-closed (R22)`);
    }
  });
  problems.push(...runExpansionProblems(doc, file));
  // Both products' release workflows, by their own names, so renaming one cannot silently unhook this one.
  const nameOf = (other, fallback) => { try { return yaml.load(readFileSync(join(root, '.github', 'workflows', other), 'utf8'))?.name ?? fallback; } catch { return fallback; } };
  const triggers = [nameOf('server-release.yml', 'server release'), nameOf('desktop-sign.yml', 'desktop sign')];
  if (doc?.name !== 'releases feed') fail('must be named "releases feed"');
  if (!drSame(doc?.on, { workflow_run: { workflows: triggers, types: ['completed'] }, workflow_dispatch: null })) {
    fail(`must run only on workflow_run of ${JSON.stringify(triggers)}, types [completed], and a plain workflow_dispatch (no inputs)`);
  }
  if (expressionsOf(text, doc).some((e) => READS_INPUT.test(e))) fail('reads a dispatch input; the dispatch takes none');
  if (!drSame(doc?.permissions, {})) fail('the workflow permissions must be exactly {} (each job asks for its own)');
  if (Object.hasOwn(doc ?? {}, 'concurrency')) fail('has a workflow concurrency group, which silently cancels a pending run; only the pages job holds a group');
  if (Object.hasOwn(doc ?? {}, 'env')) fail('has a workflow-level env; each job and step names what it needs');
  if (Object.hasOwn(doc ?? {}, 'defaults')) fail('has workflow-level defaults:, which would change the shell of every step that names none, the signing step among them');
  for (const expr of expressionsOf(text, doc)) {
    if (EXPOSES_SECRETS.test(expr)) fail('toJSON(secrets) exposes every secret');
    if (readsTriggeringRun(expr, ['head_sha', 'head_branch', 'head_repository', 'pull_requests', 'head_commit'])) fail(`trusts the triggering run's ${expr.trim()}; it re-derives everything from the API`);
  }
  if (namesTriggeringRun(text, ['head_sha', 'head_branch', 'head_repository', 'pull_requests', 'head_commit'])) fail("trusts the triggering run's head outside an expression; it re-derives everything from the API");
  const jobs = doc?.jobs ?? {};
  if (!drSame(Object.keys(jobs), RELEASES_FEED_JOBS)) fail(`jobs must be exactly ${RELEASES_FEED_JOBS.join(', ')}, in that order`);
  const sign = jobs.sign ?? {};
  const pages = jobs.pages ?? {};
  if (sign.if !== RELEASES_FEED_SIGN_IF) fail(`job "sign" must carry exactly if: ${RELEASES_FEED_SIGN_IF}`);
  if (Object.hasOwn(sign, 'needs')) fail('job "sign" needs nothing');
  if (sign.environment !== 'desktop-release') fail('job "sign" must run in environment: desktop-release (the key\'s main-only environment)');
  if (Object.hasOwn(sign, 'concurrency')) fail('job "sign" has a concurrency group');
  if (!drSame([pages.needs ?? []].flat(), ['sign'])) fail('job "pages" must need exactly sign');
  if (Object.hasOwn(pages, 'if')) fail('job "pages" must carry no job-level if: (it runs only when sign succeeded)');
  if (pages.environment !== PAGES_ENVIRONMENT) fail(`job "pages" must run in environment: ${PAGES_ENVIRONMENT} (every gh-pages push does)`);
  if (!drSame(pages.concurrency, PAGES_CONCURRENCY)) fail('job "pages" must hold concurrency group pages, cancel-in-progress: false');
  const stepText = (step) => [step?.name, step?.run, step?.uses, ...Object.values(step?.with ?? {}), ...Object.values(step?.env ?? {})].filter((v) => typeof v === 'string').join('\n');
  for (const [name, job] of Object.entries(jobs)) {
    const steps = Array.isArray(job?.steps) ? job.steps : [];
    if (Object.hasOwn(RELEASES_FEED_JOB_KEYS, name)) releaseKeyProblems(name, job, RELEASES_FEED_JOB_KEYS[name]).forEach(fail);
    stepEnvProblems(name, steps, {}, (step) => Object.hasOwn(RELEASES_FEED_STEP_ENV[name] ?? {}, step.run ?? '')).forEach(fail);
    if (!drSame(job?.permissions, RELEASES_FEED_PERMISSIONS[name])) fail(`job "${name}" permissions must be exactly ${JSON.stringify(RELEASES_FEED_PERMISSIONS[name])}`);
    for (const [run, env] of Object.entries(RELEASES_FEED_STEP_ENV[name] ?? {})) {
      const matching = steps.filter((s) => s?.run === run);
      if (matching.length !== 1 || !drSame(matching[0].env ?? {}, env)) fail(`job "${name}" step \`${run}\` must be one step and must have exactly env ${JSON.stringify(env)}`);
    }
    // The one secret, only in the env of sign's signing step; nowhere at job level, in a with:, or in a script.
    const { steps: _steps, ...jobKeys } = job ?? {};
    for (const expr of expressionsIn(jobKeys)) if (NAMES_SECRETS.test(expr)) fail(`job "${name}" names a secret at job level (\${{${expr}}})`);
    steps.forEach((step, index) => {
      const label = step?.name ?? step?.uses ?? step?.run?.split('\n')[0] ?? `step ${index + 1}`;
      const { env = {}, ...rest } = step ?? {};
      for (const expr of expressionsIn(rest)) if (NAMES_SECRETS.test(expr)) fail(`job "${name}" step "${label}" names a secret outside its env (\${{${expr}}})`);
      for (const [key, value] of Object.entries(env ?? {})) {
        for (const expr of expressions(String(value))) {
          if (!NAMES_SECRETS.test(expr)) continue;
          const signing = name === 'sign' && step?.name === RELEASES_FEED_KEY_STEP && key === 'DESKTOP_METADATA_KEY_A' && /^\s*secrets\.DESKTOP_METADATA_KEY_A\s*$/.test(expr);
          const pushing = name === 'pages' && step?.name === PAGES_PUSH_STEP && key === PAGES_DEPLOY_KEY && /^\s*secrets\.GH_PAGES_DEPLOY_KEY\s*$/.test(expr);
          if (!signing && !pushing) {
            fail(`job "${name}" step "${label}" names a secret it may not (${key}: \${{${expr}}}); only sign's "${RELEASES_FEED_KEY_STEP}" holds DESKTOP_METADATA_KEY_A and pages' "${PAGES_PUSH_STEP}" GH_PAGES_DEPLOY_KEY`);
          }
        }
      }
      if (isCheckout(step)) {
        if (step.with?.['persist-credentials'] !== false) fail(`job "${name}" keeps the checkout's credentials; set persist-credentials: false`);
        if (step.with?.ref !== undefined) fail(`job "${name}" checks out ref ${step.with.ref}; it runs main's code only`);
      }
      if (typeof step?.uses === 'string' && /^actions\/setup-(node|go)@/.test(step.uses) && (Object.hasOwn(step.with ?? {}, 'cache') || step.with?.['package-manager-cache'] !== false)) {
        fail(`job "${name}" must set package-manager-cache: false and no cache on ${step.uses.split('@')[0]}`);
      }
      if (typeof step?.uses === 'string' && step.uses.startsWith('actions/download-artifact@') && (step.with?.['digest-mismatch'] !== 'error' || Object.hasOwn(step.with ?? {}, 'run-id') || Object.hasOwn(step.with ?? {}, 'github-token'))) fail(`job "${name}" downloads an artifact without digest-mismatch: error, or another run's`);
      if (typeof step?.uses === 'string' && step.uses.startsWith('actions/upload-artifact@') && step.with?.['if-no-files-found'] !== 'error') fail(`job "${name}" uploads an artifact without if-no-files-found: error`);
    });
    const all = steps.map(stepText).join('\n');
    for (const pin of RELEASES_FEED_STEPS[name] ?? []) {
      if (!all.includes(pin.replace(/^run: /, '')) || (pin.startsWith('run: ') && !steps.some((s) => s?.run === pin.slice(5)))) fail(`job "${name}" lost its pinned step: ${pin}`);
    }
  }
  // sign: the main-file check first, then the keyless vet, the network-free signing step, and the check of its result.
  const signSteps = sign.steps ?? [];
  const at = (needle) => signSteps.findIndex((s) => String(s?.run ?? '').includes(needle));
  const [main, vet, signing, check] = ['$GITHUB_WORKFLOW_REF', 'releases-feed.mjs fetch', 'releases-feed.mjs build', 'releases-feed.mjs verify'].map(at);
  if (!(main === 0 && vet > main && signing > vet && check > signing)) fail('job "sign" must check main\'s file on main first, then vet (no key), sign (no network) and verify, in that order');
  if (signSteps.filter((s) => s?.name === RELEASES_FEED_KEY_STEP).length !== 1) fail(`job "sign" lost its signing step "${RELEASES_FEED_KEY_STEP}"`);
  // Across every workflow: the key is desktop-sign.yml's sign job's and this workflow's sign job's alone.
  const holders = metadataKeyHolders(root);
  if (!drSame(holders, METADATA_KEY_HOLDERS)) fail(`DESKTOP_METADATA_KEY_A must be named only in ${METADATA_KEY_HOLDERS.join(' and ')} (found in: ${holders.join(', ') || 'none'})`);
  return problems;
}

/**
 * ci-rerun-starved.yml holds `actions: write` on a workflow_run event, so it is pinned as a privileged workflow:
 * it fires only on a completed server, desktop-gpui or desktop sign run (a starved sign run is dispatched afresh on
 * the default branch, never re-run), its sole permission is actions: write (contents: read at most), it
 * answers every failed attempt of a CI run (the script holds the limits) but only attempt 1 of a sign run, checks out
 * the default branch and never the triggering run's code, and takes the run's id and attempt through env rather than
 * inline in a command.
 *
 * Its if: lets a failed run through (of desktop sign its first attempt only), and a cancelled one of desktop sign only
 * (its starved-watchdog cancels its own run; the script asks for that job's marker step). The workflow is named by its path: workflow_run.name is the run's title.
 */
const RERUN_STARVED_IF = "(github.event.workflow_run.conclusion == 'failure' && (github.event.workflow_run.run_attempt == 1 || github.event.workflow.path != '.github/workflows/desktop-sign.yml')) || (github.event.workflow_run.conclusion == 'cancelled' && github.event.workflow_run.run_attempt == 1 && github.event.workflow.path == '.github/workflows/desktop-sign.yml') || (github.event_name == 'workflow_dispatch' && github.ref == 'refs/heads/main' && github.actor == 'github-actions[bot]')";
/** What a starved sign run that the automation dispatched passes on: its id, and nothing the script would have to believe. */
const RERUN_STARVED_DISPATCH = { inputs: { run_id: { description: 'The desktop sign run that asks (its starved-watchdog job starts this)', required: true, type: 'string' } } };
const RERUN_STARVED_ENV = { RUN_ID: '${{ github.event.workflow_run.id }}', RUN_ATTEMPT: '${{ github.event.workflow_run.run_attempt }}', RUN_CONCLUSION: '${{ github.event.workflow_run.conclusion }}' };
/** The branch a starved desktop sign run is dispatched afresh on (alpha.33 Task 2): the repository's, never the run's. */
const RERUN_STARVED_DEFAULT_BRANCH = '${{ github.event.repository.default_branch }}';

export function checkRerunStarvedWorkflow(root) {
  const file = 'ci-rerun-starved.yml';
  const problems = [];
  const fail = (message) => problems.push(`${file}: ${message}`);
  let text, doc;
  try {
    text = readFileSync(join(root, '.github', 'workflows', file), 'utf8');
    doc = yaml.load(text);
  } catch (error) { return [`${file}: ${error.code === 'ENOENT' ? 'missing' : `invalid YAML (${error.message.split('\n')[0]})`}`]; }
  // The CI workflows' own names, so renaming one cannot silently unhook this one.
  const ciNames = Object.values(WORKFLOWS).map(({ file: ciFile, name }) => {
    try { return yaml.load(readFileSync(join(root, '.github', 'workflows', ciFile), 'utf8'))?.name ?? name; } catch { return name; /* checkCiWorkflow reports it missing */ }
  });
  // And desktop sign's, read the same way (alpha.33 Task 2: a starved sign run is dispatched afresh).
  let signName = 'desktop sign';
  try { signName = yaml.load(readFileSync(join(root, '.github', 'workflows', 'desktop-sign.yml'), 'utf8'))?.name ?? signName; } catch { /* checkDesktopGpuiSignWorkflow reports it */ }
  const watched = [...ciNames, signName];
  if (!drSame(doc?.on, { workflow_run: { workflows: watched, types: ['completed'] }, workflow_dispatch: RERUN_STARVED_DISPATCH })) fail(`must trigger only on workflow_run of ${watched.map((n) => `"${n}"`).join(' and ')}, types [completed], no branches, and on workflow_dispatch with exactly ${JSON.stringify(RERUN_STARVED_DISPATCH)}`);
  if (!drSame(doc?.permissions, { actions: 'write' })) fail('the workflow permissions must be exactly actions: write');
  const jobs = Object.values(doc?.jobs ?? {});
  if (jobs.length !== 1) fail('must have exactly one job');
  for (const job of jobs) {
    if (job?.permissions !== undefined && !drSame(job.permissions, { actions: 'write' }) && !drSame(job.permissions, { actions: 'write', contents: 'read' })) fail('a job may hold only actions: write and contents: read');
    const steps = Array.isArray(job?.steps) ? job.steps : [];
    if (job?.if !== RERUN_STARVED_IF) fail(`the job's if must be exactly: ${RERUN_STARVED_IF}`);
    const runStep = steps.find((step) => typeof step?.run === 'string' && step.run.includes('ci-rerun-starved.mjs'));
    if (!drSame(runStep?.env?.RUN_ID, RERUN_STARVED_ENV.RUN_ID) || !drSame(runStep?.env?.RUN_ATTEMPT, RERUN_STARVED_ENV.RUN_ATTEMPT) || !drSame(runStep?.env?.RUN_CONCLUSION, RERUN_STARVED_ENV.RUN_CONCLUSION)) {
      fail('the script step must pass RUN_ID, RUN_ATTEMPT and RUN_CONCLUSION from github.event.workflow_run through env');
    }
    if (runStep?.env?.DEFAULT_BRANCH !== RERUN_STARVED_DEFAULT_BRANCH) fail(`the script step must pass DEFAULT_BRANCH: ${RERUN_STARVED_DEFAULT_BRANCH} through env (a starved desktop sign run is dispatched on it)`);
    const names = ['GH_TOKEN', 'ASKED_RUN_ID', ...Object.keys(RERUN_STARVED_ENV), 'DEFAULT_BRANCH'];
    if (runStep?.env?.ASKED_RUN_ID !== '${{ inputs.run_id }}' || !drSame(Object.keys(runStep?.env ?? {}).sort(), [...names].sort())) fail(`the script step must pass exactly ${names.join(', ')}, with ASKED_RUN_ID: \${{ inputs.run_id }}`);
    const checkouts = steps.filter((step) => typeof step?.uses === 'string' && step.uses.startsWith('actions/checkout@'));
    if (checkouts.length !== 1 || checkouts[0].with?.ref !== '${{ github.event.repository.default_branch }}') fail('must check out exactly once, with ref: ${{ github.event.repository.default_branch }}');
    for (const step of steps) {
      if (typeof step?.run === 'string' && step.run.includes('${{')) fail('an expression is interpolated inline in a run command; pass it through env');
    }
  }
  const HEAD = ['head_sha', 'head_branch', 'head_repository', 'head_commit', 'pull_requests'];
  if (namesTriggeringRun(text, HEAD) || expressionsOf(text, doc).some((expr) => readsTriggeringRun(expr, HEAD))) fail("the triggering run's head is never used");
  if (NAMES_SECRETS.test(text.replace(/^\s*#.*$/gm, ''))) fail('uses no secrets beyond GITHUB_TOKEN');
  return problems;
}

/**
 * Microsoft Store auth (Windows Store plan, Task 5). store-auth-check.yml is the read-only proof of the Store
 * submission auth: a hand-run dispatch, in desktop-release (so it gets the MS_STORE_* vars), with exactly contents: read
 * and id-token: write (the OIDC token Entra exchanges), a credential-free sparse checkout of the script and the Store
 * identity, and one step, "Check Store auth", that alone holds the vars and the fallback secret and runs only
 * `node scripts/msstore-auth.mjs check`.
 */
export const STORE_AUTH_CHECK_FILE = 'store-auth-check.yml';
export const STORE_AUTH_CHECK_STEP = 'Check Store auth';
export const STORE_AUTH_CHECK_RUN = 'node scripts/msstore-auth.mjs check';
/** The Store vars (desktop-release environment vars, never secrets) and the one fallback secret. */
export const MS_STORE_VARS = ['MS_STORE_TENANT_ID', 'MS_STORE_CLIENT_ID', 'MS_STORE_PRODUCT_ID', 'MS_STORE_SELLER_ID'];
export const MS_STORE_SECRET = 'MS_STORE_CLIENT_SECRET';
export const STORE_AUTH_CHECK_ENV = {
  MS_STORE_TENANT_ID: '${{ vars.MS_STORE_TENANT_ID }}',
  MS_STORE_CLIENT_ID: '${{ vars.MS_STORE_CLIENT_ID }}',
  MS_STORE_PRODUCT_ID: '${{ vars.MS_STORE_PRODUCT_ID }}',
  MS_STORE_CLIENT_SECRET: '${{ secrets.MS_STORE_CLIENT_SECRET }}',
};
/** The Entra token-exchange audience the federated credential names; scripts/msstore-auth.mjs must request exactly it. */
export const STORE_OIDC_AUDIENCE = 'api://AzureADTokenExchange';
const STORE_AUTH_SCRIPT = 'scripts/msstore-auth.mjs';
const STORE_AUTH_CHECKOUT = {
  'persist-credentials': false,
  'sparse-checkout': 'scripts/msstore-auth.mjs\nclients/desktop/packaging/windows/store-identity.json\n',
  'sparse-checkout-cone-mode': false,
};

export function checkStoreAuthCheckWorkflow(root) {
  const file = STORE_AUTH_CHECK_FILE;
  const problems = [];
  const fail = (message) => problems.push(`${file}: ${message}`);
  let text, doc;
  try {
    text = readFileSync(join(root, '.github', 'workflows', file), 'utf8');
    doc = yaml.load(text);
  } catch (error) { return [`${file}: ${error.code === 'ENOENT' ? 'missing' : `invalid YAML (${error.message.split('\n')[0]})`}`]; }
  text.split('\n').forEach((line, i) => checkActionReference(line, file, i + 1, problems));
  if (!(doc?.on === 'workflow_dispatch' || drSame(doc?.on, { workflow_dispatch: null }))) fail('must trigger only on workflow_dispatch, with no inputs');
  if (!drSame(doc?.permissions, {})) fail('the workflow permissions must be exactly {} (the job names its own)');
  for (const key of ['env', 'defaults', 'concurrency']) if (doc && Object.hasOwn(doc, key)) fail(`no workflow-level ${key}`);
  const jobs = doc?.jobs ?? {};
  if (!drSame(Object.keys(jobs), ['check'])) fail('must have exactly one job, check');
  const job = jobs.check ?? {};
  if (job['runs-on'] !== 'ubuntu-latest') fail('job "check" runs on ubuntu-latest');
  if (job.environment !== PAGES_ENVIRONMENT) fail(`job "check" runs in environment: ${PAGES_ENVIRONMENT} (its MS_STORE_* vars; the environment admits only main)`);
  if (!drSame(job.permissions, { contents: 'read', 'id-token': 'write' })) fail('job "check" permissions must be exactly {"contents":"read","id-token":"write"}');
  for (const key of ['env', 'if', 'needs', 'strategy', 'container', 'services', 'outputs', 'defaults', 'continue-on-error']) if (Object.hasOwn(job, key)) fail(`job "check" has no ${key}`);
  const steps = Array.isArray(job.steps) ? job.steps : [];
  if (steps.length !== 3) fail('job "check" has exactly three steps: checkout, setup-node, Check Store auth');
  const [checkout, node, run] = steps;
  if (!isCheckout(checkout) || !drSame(checkout.with, STORE_AUTH_CHECKOUT) || Object.keys(checkout).some((k) => !['uses', 'with'].includes(k))) {
    fail(`the first step checks out only ${STORE_AUTH_CHECKOUT['sparse-checkout'].trim().split('\n').join(' and ')} (sparse, no cone), with persist-credentials: false`);
  }
  if (!String(node?.uses ?? '').startsWith('actions/setup-node@') || !drSame(node?.with, { 'node-version': 24 }) || Object.keys(node ?? {}).some((k) => !['uses', 'with'].includes(k))) fail('the second step is actions/setup-node with node-version: 24');
  if (run?.name !== STORE_AUTH_CHECK_STEP || run?.run !== STORE_AUTH_CHECK_RUN || !drSame(run?.env, STORE_AUTH_CHECK_ENV) || Object.keys(run ?? {}).some((k) => !['name', 'run', 'env'].includes(k))) {
    fail(`the third step, "${STORE_AUTH_CHECK_STEP}", runs exactly \`${STORE_AUTH_CHECK_RUN}\` with env exactly ${Object.keys(STORE_AUTH_CHECK_ENV).join(', ')} (vars, and the secret from secrets)`);
  }
  return problems;
}

/**
 * The hand-run Store submission of a published desktop release. store-submit.yml is a dispatch with one input, tag, that
 * reaches only the run name and the first step's env (validated there against STORE_SUBMIT_TAG_RE); one job, submit,
 * in desktop-release (the environment admits only main; the Entra credential matches it) with exactly contents: read,
 * actions: read (the desktop-sign run and its artifact), attestations: read (gh attestation verify) and id-token: write.
 * Its steps, in order: the tag, the tag's newest successful desktop-sign run (and its published release), that run's
 * desktop-gpui-win-msix artifact (digest-mismatch: error), the MSIX checked against that run's build-provenance
 * attestation, main's credential-free sparse checkout, setup-node, and last "Submit to the Microsoft Store", the one step
 * with the Store names, running exactly desktop-sign's submission command with STORE_LISTED 'true'.
 */
export const STORE_SUBMIT_FILE = 'store-submit.yml';
export const STORE_SUBMIT_RUN_NAME = 'store submit ${{ inputs.tag }}';
export const STORE_SUBMIT_INPUTS = { tag: { description: 'A published desktop release tag, e.g. desktop-v0.2.0-alpha.41', type: 'string', required: true } };
export const STORE_SUBMIT_PERMISSIONS = { contents: 'read', actions: 'read', attestations: 'read', 'id-token': 'write' };
export const STORE_SUBMIT_TAG_RE = "re='^desktop-v(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)\\.(0|[1-9][0-9]*)-alpha\\.(0|[1-9][0-9]*)$'";
export const STORE_SUBMIT_STEPS = ['The tag', "The tag's desktop-sign run", 'Fetch the MSIX', 'The MSIX is the one that run built', 'actions/checkout', 'actions/setup-node', STORE_SUBMIT_STEP];
export const STORE_SUBMIT_FETCH = {
  name: 'desktop-gpui-win-msix',
  path: '${{ runner.temp }}/msix',
  'run-id': '${{ steps.run.outputs.run }}',
  'github-token': '${{ github.token }}',
  'digest-mismatch': 'error',
};
export const STORE_SUBMIT_HAND_ENV = { STORE_LISTED: 'true', ...STORE_SUBMIT_ENV };

export function checkStoreSubmitWorkflow(root) {
  const file = STORE_SUBMIT_FILE;
  const problems = [];
  const fail = (message) => problems.push(`${file}: ${message}`);
  let text, doc;
  try {
    text = readFileSync(join(root, '.github', 'workflows', file), 'utf8');
    doc = yaml.load(text);
  } catch (error) { return [`${file}: ${error.code === 'ENOENT' ? 'missing' : `invalid YAML (${error.message.split('\n')[0]})`}`]; }
  text.split('\n').forEach((line, i) => checkActionReference(line, file, i + 1, problems));
  if (!drSame(Object.keys(doc?.on ?? {}), ['workflow_dispatch']) || !drSame(doc?.on?.workflow_dispatch, { inputs: STORE_SUBMIT_INPUTS })) {
    fail(`must trigger only on workflow_dispatch, with exactly the input ${JSON.stringify(STORE_SUBMIT_INPUTS)}`);
  }
  if (doc?.['run-name'] !== STORE_SUBMIT_RUN_NAME) fail(`run-name must be exactly "${STORE_SUBMIT_RUN_NAME}"`);
  if (!drSame(doc?.permissions, {})) fail('the workflow permissions must be exactly {} (the job names its own)');
  for (const key of ['env', 'defaults', 'concurrency']) if (doc && Object.hasOwn(doc, key)) fail(`no workflow-level ${key}`);
  const jobs = doc?.jobs ?? {};
  if (!drSame(Object.keys(jobs), ['submit'])) fail('must have exactly one job, submit');
  const job = jobs.submit ?? {};
  if (job['runs-on'] !== 'ubuntu-latest') fail('job "submit" runs on ubuntu-latest');
  if (job['timeout-minutes'] !== STORE_SUBMIT_TIMEOUT_MINUTES) fail(`job "submit" must have timeout-minutes: ${STORE_SUBMIT_TIMEOUT_MINUTES} (above msstore-submit.mjs's worst case with margin)`);
  if (job.environment !== PAGES_ENVIRONMENT) fail(`job "submit" runs in environment: ${PAGES_ENVIRONMENT} (its MS_STORE_* vars and the Entra credential; the environment admits only main)`);
  if (!drSame(job.permissions, STORE_SUBMIT_PERMISSIONS)) fail(`job "submit" permissions must be exactly ${JSON.stringify(STORE_SUBMIT_PERMISSIONS)}`);
  for (const key of ['env', 'if', 'needs', 'strategy', 'container', 'services', 'outputs', 'defaults', 'continue-on-error']) if (Object.hasOwn(job, key)) fail(`job "submit" has no ${key}`);
  const steps = Array.isArray(job.steps) ? job.steps : [];
  const names = steps.map((s) => s?.name ?? String(s?.uses ?? '').split('@')[0]);
  if (!drSame(names, STORE_SUBMIT_STEPS)) fail(`job "submit" has exactly the steps ${STORE_SUBMIT_STEPS.map((s) => `"${s}"`).join(', ')}, in that order`);
  // The input reaches only the run name and the first step's env, never a run command or another step.
  const code = text.split('\n').map((line) => line.replace(/^\s*#.*$/, '')).join('\n');
  if ((code.match(/\binputs\s*\./g) ?? []).length !== 2) fail('inputs.tag appears exactly twice: in run-name and the first step\'s env TAG');
  for (const step of steps) if (typeof step?.run === 'string' && step.run.includes('${{')) fail(`step "${step?.name ?? step?.uses}" interpolates an expression inline in its run command; pass it through env`);
  const [tag, run, fetch, verify, checkout, node, submit] = steps;
  if (!drSame(tag?.env, { TAG: '${{ inputs.tag }}' }) || !String(tag?.run ?? '').includes(STORE_SUBMIT_TAG_RE) || !String(tag?.run ?? '').includes('[[ "$TAG" =~ $re ]]')) {
    fail('the first step, "The tag", takes the tag only through env TAG and validates it against the desktop-v<x.y.z>-alpha.<n> pattern');
  }
  const runText = String(run?.run ?? '');
  if (run?.id !== 'run' || !runText.includes('--workflow desktop-sign.yml --branch main') || !runText.includes('select(.conclusion == "success" and .displayTitle == $title)') || !runText.includes('--arg title "desktop sign $TAG"') || !runText.includes('--json isDraft --jq .isDraft)" = false')) {
    fail('"The tag\'s desktop-sign run" (id: run) picks the newest successful desktop-sign run on main titled with the tag, and checks its release is published');
  }
  if (!String(fetch?.uses ?? '').startsWith('actions/download-artifact@') || !drSame(fetch?.with, STORE_SUBMIT_FETCH)) fail(`"Fetch the MSIX" downloads with exactly ${JSON.stringify(STORE_SUBMIT_FETCH)}`);
  const verifyText = String(verify?.run ?? '');
  if (!drSame(verify?.env, { GH_TOKEN: '${{ github.token }}', RUN_ID: '${{ steps.run.outputs.run }}' }) || !verifyText.includes('test "$(ls -A | wc -l)" -eq 1') || !verifyText.includes('test -f "dilla-$VERSION-win-x64.msix"')
    || !verifyText.includes('gh attestation verify "dilla-$VERSION-win-x64.msix"') || !verifyText.includes('--signer-workflow "$GITHUB_REPOSITORY/.github/workflows/desktop-sign.yml" --source-ref refs/heads/main')
    || !verifyText.includes('--deny-self-hosted-runners') || !verifyText.includes('https://github.com/$GITHUB_REPOSITORY/actions/runs/$RUN_ID/') || !verifyText.includes('runInvocationURI')) {
    fail('"The MSIX is the one that run built" checks one file, dilla-$VERSION-win-x64.msix, attested by main\'s desktop-sign.yml in that run');
  }
  if (!isCheckout(checkout) || !drSame(checkout.with, STORE_SUBMIT_CHECKOUT) || Object.keys(checkout).some((k) => !['uses', 'with'].includes(k))) fail(`it checks out exactly main's ${STORE_SUBMIT_CHECKOUT['sparse-checkout'].trim().split('\n').join(', ')} (sparse, no cone, persist-credentials: false)`);
  if (!String(node?.uses ?? '').startsWith('actions/setup-node@') || !drSame(node?.with, { 'node-version-file': '.nvmrc', 'package-manager-cache': false })) fail('actions/setup-node with node-version-file: .nvmrc and package-manager-cache: false');
  if (submit?.name !== STORE_SUBMIT_STEP || submit?.run !== STORE_SUBMIT_RUN || !drSame(submit?.env, STORE_SUBMIT_HAND_ENV) || Object.keys(submit ?? {}).some((k) => !['name', 'run', 'env'].includes(k))) {
    fail(`the last step, "${STORE_SUBMIT_STEP}", runs exactly \`${STORE_SUBMIT_RUN}\` with env exactly ${Object.keys(STORE_SUBMIT_HAND_ENV).join(', ')}`);
  }
  for (const step of steps.slice(0, -1)) if (/MS_STORE_/i.test(JSON.stringify(step ?? {}))) fail(`MS_STORE_* appears only in "${STORE_SUBMIT_STEP}" ("${step?.name ?? step?.uses}" names it)`);
  return problems;
}

/**
 * Who can mint a Store credential, across every workflow (Task 5, ruling F1). `id-token: write` (a job-level grant, or
 * write-all) only in the attestation jobs and in the three Store jobs (store-auth-check.yml's check,
 * Task 6's desktop-sign.yml store-submit and the hand-run store-submit.yml submit); never at workflow level. MS_STORE_CLIENT_SECRET only in the step of
 * STORE_SECRET_STEPS, never at job or workflow level. Every MS_STORE_* env key is its own name from vars (the secret
 * from secrets), and only the known names exist. The script requests exactly the audience the federated credential
 * names.
 */
export const ID_TOKEN_JOBS = Object.freeze([
  'desktop-release.yml:build-linux',
  'server-release.yml:release',
  'desktop-sign.yml:build-mac',
  'desktop-sign.yml:build-win',
  'desktop-sign.yml:store-submit',
  'store-auth-check.yml:check',
  'store-submit.yml:submit',
]);
/** `file:job` -> the one step (by name) whose env may name MS_STORE_CLIENT_SECRET. */
export const STORE_SECRET_STEPS = Object.freeze({ 'store-auth-check.yml:check': STORE_AUTH_CHECK_STEP, 'desktop-sign.yml:store-submit': 'Submit to the Microsoft Store', 'store-submit.yml:submit': 'Submit to the Microsoft Store' });
/** The Store jobs, which must grant id-token: write (the OIDC token Entra exchanges first): required, not merely allowed. */
export const ID_TOKEN_REQUIRED_JOBS = Object.freeze(['desktop-sign.yml:store-submit', 'store-auth-check.yml:check', 'store-submit.yml:submit']);

const grantsIdToken = (permissions) => permissions === 'write-all' || (permissions !== null && typeof permissions === 'object' && permissions['id-token'] === 'write');

export function checkStoreCredentialsReach(root) {
  const problems = [];
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return problems; }
  const known = new Set([...MS_STORE_VARS, MS_STORE_SECRET]);
  for (const file of files) {
    let text, doc;
    try { text = readFileSync(join(dir, file), 'utf8'); doc = yaml.load(text); } catch { continue; /* its own check reports invalid YAML */ }
    const code = text.split('\n').map((line) => line.replace(/^\s*#.*$/, '')).join('\n');
    for (const [, context, name] of code.matchAll(/\b(vars|secrets)\s*(?:\.|\[\s*['"])\s*(MS_STORE_\w*)/gi)) {
      const kind = context.toLowerCase();
      if (!known.has(name)) problems.push(`${file}: ${kind}.${name} is not a known Store name (${[...known].join(', ')})`);
      else if ((name === MS_STORE_SECRET) !== (kind === 'secrets')) problems.push(`${file}: ${name} is read from ${kind}; the Store ids are vars and only ${MS_STORE_SECRET} is a secret`);
    }
    if (grantsIdToken(doc?.permissions)) problems.push(`${file}: the workflow grants id-token: write; only the jobs of ID_TOKEN_JOBS may, each in its own permissions`);
    if (/MS_STORE_CLIENT_SECRET/i.test(JSON.stringify({ ...doc, jobs: undefined }))) problems.push(`${file}: names ${MS_STORE_SECRET} at workflow level`);
    for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
      const at = `${file}:${name}`;
      if (grantsIdToken(job?.permissions) && !ID_TOKEN_JOBS.includes(at)) problems.push(`${file}: job "${name}" grants id-token: write; only ${ID_TOKEN_JOBS.join(', ')} may`);
      if (ID_TOKEN_REQUIRED_JOBS.includes(at) && job?.permissions?.['id-token'] !== 'write') problems.push(`${file}: job "${name}" must grant id-token: write (its OIDC token is what Entra exchanges first)`);
      if (/MS_STORE_CLIENT_SECRET/i.test(JSON.stringify({ ...job, steps: undefined }))) problems.push(`${file}: job "${name}" names ${MS_STORE_SECRET} outside a step`);
      for (const step of Array.isArray(job?.steps) ? job.steps : []) {
        for (const [key, value] of Object.entries(step?.env ?? {})) {
          if (!/^MS_STORE_/i.test(key)) continue;
          const want = `\${{ ${key === MS_STORE_SECRET ? 'secrets' : 'vars'}.${key} }}`;
          if (!known.has(key) || value !== want) problems.push(`${file}: job "${name}" sets ${key} to something other than ${known.has(key) ? want : 'a known Store name'}`);
        }
        if (/MS_STORE_CLIENT_SECRET/i.test(JSON.stringify(step ?? {})) && STORE_SECRET_STEPS[at] !== step?.name) {
          problems.push(`${file}: job "${name}" step "${step?.name ?? step?.run ?? step?.uses}" names ${MS_STORE_SECRET}; only ${Object.entries(STORE_SECRET_STEPS).map(([j, s]) => `${j} "${s}"`).join(', ')} may`);
        }
      }
    }
  }
  let script = '';
  try { script = readFileSync(join(root, STORE_AUTH_SCRIPT), 'utf8'); } catch { problems.push(`${STORE_AUTH_SCRIPT}: missing`); }
  if (script && !script.includes(`export const AUDIENCE = '${STORE_OIDC_AUDIENCE}';`)) problems.push(`${STORE_AUTH_SCRIPT}: must request the OIDC audience ${STORE_OIDC_AUDIENCE} (export const AUDIENCE)`);
  return problems;
}

/**
 * `npm run ci:local` derives its jobs from server.yml (scripts/ci-local-plan.mjs): a job, step, action, service, `if:`
 * or expression it cannot map or explicitly skip fails here, so the local mirror cannot fall behind the workflow.
 */
export function checkLocalMirror(root) {
  return localMirrorProblems(Object.fromEntries(Object.entries(MIRRORED_WORKFLOWS).map(([workflow, { file }]) => {
    try { return [workflow, readFileSync(join(root, '.github', 'workflows', file), 'utf8')]; } catch { return [workflow, null]; }
  })));
}

/**
 * CI speed plan, Task 3: sccache on every Rust job of the CI workflows, and no `target/` cache anywhere. A cold
 * macOS `cargo build` took 13 minutes and a Windows `target/` cache save 10; a compiler cache keyed per crate and flags
 * restores what a whole-directory cache never could. The release builds start clean (checkDesktopGpuiReleaseWorkflow,
 * checkDesktopGpuiSignWorkflow, checkReleaseWorkflow): none of them may mention sccache.
 */
export const SCCACHE_ACTION = 'mozilla-actions/sccache-action';
/** The job-level env of every Rust job. IGNORE_SERVER_IO_ERROR lets a fork PR or a cold cache (sccache cannot reach the
 *  GitHub cache) compile uncached instead of failing the build. */
export const SCCACHE_JOB_ENV = {
  SCCACHE_GHA_ENABLED: 'true',
  RUSTC_WRAPPER: 'sccache',
  SCCACHE_IGNORE_SERVER_IO_ERROR: '1',
  CARGO_INCREMENTAL: '0',
};
/** SCCACHE_JOB_ENV as the job-level env lines of a workflow file. */
const SCCACHE_ENV_LINES = Object.entries(SCCACHE_JOB_ENV).map(([k, v]) => `      ${k}: ${/^\d+$|^true$/.test(v) ? `'${v}'` : v}`);
const SCCACHE_CI_FILES = ['desktop-gpui.yml', 'server.yml', 'mobile.yml'];
/** The step that starts the job's sccache server (scripts/ci-sccache-start.sh: a local-only fallback). */
export const SCCACHE_START = 'bash scripts/ci-sccache-start.sh';
const SCCACHE_CLEAN_FILES = ['desktop-release.yml', 'desktop-sign.yml', 'server-release.yml', 'android-release.yml'];
/** Jobs that run cargo without compiling the workspace: `cargo deny` downloads a prebuilt binary and reads manifests. */
const SCCACHE_EXEMPT_JOBS = new Set(['server.yml:deny']);
/**
 * The only cache paths a CI job may name: a dot folder of the home (`~/.cargo/registry`) or a folder of the runner's
 * temp, written out. Anything else could take in the phone engine's build folder or its libwebrtc: the workspace or a
 * part of it, a glob, `..`, an expression that names a folder at run time. Refusing those needs no glob matching.
 */
const CACHE_PATH = /^(?:~\/\.[\w.-]+|\$\{\{\s*runner\.temp\s*\}\})(?:\/[\w.-]+)*\/?$/;
// Nor ~/.cache itself or ~/.cache/dg…: build-android.sh's default CARGO_TARGET_DIR, with its libwebrtc, lies in there.
const safeCachePath = (p) => CACHE_PATH.test(p) && !/^~\/\.cache(?:\/?$|\/dg)/.test(p) && !/(?:^|\/)\.\.?(?:\/|$)|target-phone|libwebrtc/.test(p);
/** Scripts a CI step runs that compile with cargo themselves. */
const CARGO_SCRIPTS = /(?:^|\s)(?:bash\s+)?clients\/phone-engine\/build-(?:android|ios)\.sh(?:\s|$)/;
/** A step that compiles: cargo on a command line, or a script that runs it (the install-ci-tool.sh downloads are prebuilt binaries). */
const compilesRust = (step) => String(step?.run ?? '').split('\n').some((l) => !/install-ci-tool\.sh/.test(l) && (/(?:^|[\s;&|(])cargo\s/.test(l.replace(/#.*/, '')) || CARGO_SCRIPTS.test(l.replace(/#.*/, ''))));

export function checkSccache(root) {
  const problems = [];
  for (const file of SCCACHE_CI_FILES) {
    let doc;
    try { doc = yaml.load(readFileSync(join(root, '.github', 'workflows', file), 'utf8')); } catch { problems.push(`${file}: missing or invalid YAML`); continue; }
    for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
      const steps = Array.isArray(job?.steps) ? job.steps : [];
      // No job caches target/: it is what sccache replaces, and a 10-minute save for a cache that goes stale per commit.
      for (const step of steps) {
        if (typeof step?.uses === 'string' && /^actions\/cache(?:\/[^@\s]+)?@/.test(step.uses) && String(step.with?.path ?? '').split('\n').some((p) => /^(?:\*\*\/)?target\/?(?:\*\*)?$/.test(p.trim()))) {
          problems.push(`${file}: job "${name}" caches target/; sccache replaces it (keep only ~/.cargo/registry and ~/.cargo/git)`);
        }
      }
      // Nor the phone engine's build folder, by any path that takes it in: build-android.sh trusts the libwebrtc it finds
      // there as far as its list goes, and both lie in that folder.
      for (const step of steps) {
        if (typeof step?.uses === 'string' && /^actions\/cache(?:\/[^@\s]+)?@/.test(step.uses) && String(step.with?.path ?? '').split('\n').map((p) => p.trim()).some((p) => p !== '' && !safeCachePath(p))) {
          problems.push(`${file}: job "${name}" caches a path that could take in the phone engine's build folder (target-phone), where the fetched libwebrtc lies; name a folder under ~/.… or runner.temp, with no glob`);
        }
      }
      const first = steps.findIndex(compilesRust);
      if (first < 0 || SCCACHE_EXEMPT_JOBS.has(`${file}:${name}`)) continue;
      for (const [k, v] of Object.entries(SCCACHE_JOB_ENV)) {
        if (String(job.env?.[k]) !== v) problems.push(`${file}: Rust job "${name}" must set env ${k}: '${v}'${k === 'SCCACHE_IGNORE_SERVER_IO_ERROR' ? ' (a fork PR or a cold cache must compile uncached, not fail)' : ''}`);
      }
      const at = steps.findIndex((step) => String(step?.uses ?? '').startsWith(`${SCCACHE_ACTION}@`));
      if (at < 0 || at > first) problems.push(`${file}: Rust job "${name}" must run ${SCCACHE_ACTION} before its first cargo command`);
      // RUSTC_WRAPPER is job-level: a cargo step that still runs after a failure (`!cancelled()`, `always()`) needs the
      // sccache install and server to run then too. Run 48794135767: the apt step failed, both sccache steps were
      // skipped, and the `!cancelled()` wasm build died on "could not execute process `sccache ...`", hiding the cause.
      if (steps.some((step) => compilesRust(step) && /!cancelled\(\)|always\(\)/.test(String(step?.if ?? '')))) {
        for (const [what, step] of [[SCCACHE_ACTION, steps[at]], [SCCACHE_START, steps.find((s) => s?.run === SCCACHE_START)]]) {
          if (!step || String(step.if ?? '').replace(/\s/g, '') !== '${{!cancelled()}}') {
            problems.push(`${file}: Rust job "${name}" compiles in a step that runs after a failure, so its \`${what}\` step must run with \`if: \${{ !cancelled() }}\``);
          }
        }
      }
      const last = steps.at(-1);
      if (last?.if !== 'always()' || last?.run !== 'sccache --show-stats' || Object.keys(last).some((k) => !['name', 'if', 'run'].includes(k))) {
        problems.push(`${file}: Rust job "${name}" must end with a step \`if: always()\` running \`sccache --show-stats\``);
      }
    }
  }
  for (const file of SCCACHE_CLEAN_FILES) {
    let text;
    try { text = readFileSync(join(root, '.github', 'workflows', file), 'utf8'); } catch { continue; /* its own check reports it missing */ }
    if (/sccache|RUSTC_WRAPPER/i.test(text)) problems.push(`${file}: a release build starts clean; no sccache and no RUSTC_WRAPPER`);
  }
  return problems;
}

/**
 * android-release.yml: the Android app's pre-release, from a tag android-v<X.Y.Z>-alpha.<N> on main (a dispatch on main is
 * the dry run). Pinned: the triggers, a read-only workflow token, the four jobs and their conditions and needs.
 * - build: outside every environment and read-only, with the load-bearing commands (the version and main checks, the
 *   engine for arm64 alone, Gradle with strict verification and -PdillaAbis=arm64-v8a, the APK check (arm64-v8a alone,
 *   stored 16 KB-aligned libraries, the classes kept by R8), the debuggable check, the unsigned APK's SHA-256).
 * - sign: a tag push only, in the environment android-release, read-only, with the release certificate's fingerprint.
 *   It runs no build tool and no checkout: its actions are the two artifact actions, and no step runs Gradle, cargo,
 *   rustup, a repository script, node, npm or go. It checks the unsigned APK's hash, signs with v2 and v3 by the SDK's
 *   tools at their absolute path, and verifies against the fingerprint.
 * - rehearse: a dispatch only, outside every environment, signing with a key it makes and throws away, uploading nothing.
 * - publish: a tag push only, outside every environment, the only job with contents: write, naming no secret, verifying
 *   the signature against the fingerprint once more before it publishes.
 * The release key's three secrets are named only in sign's signing step, each as its own env, and in no other workflow.
 * A release build starts clean: no cache (and checkSccache: no sccache).
 */
export const ANDROID_RELEASE_FILE = 'android-release.yml';
export const ANDROID_RELEASE_ENVIRONMENT = 'android-release';
/** SHA-256 of the release certificate's DER (lower-case hex), as the owner handed it over on 30 December 2026. */
export const ANDROID_CERT_SHA256 = 'e85fd236a23d937f774816467aa3d249fe18cd8b3eb0c7e5b7b8d6f792d64734';
export const ANDROID_KEY_SECRETS = ['ANDROID_KEYSTORE_B64', 'ANDROID_KEYSTORE_PASSWORD', 'ANDROID_KEY_ALIAS'];
export const ANDROID_KEY_STEP = 'Sign the APK (the only step with the release key)';
/** The SDK's build tools on the signing runners, where sdkmanager installs them: nothing a build placed. */
export const ANDROID_BUILD_TOOLS = '/usr/local/lib/android/sdk/build-tools/35.0.0';
const ANDROID_VERIFY = [
  '"$BUILD_TOOLS/apksigner" verify --verbose --print-certs --min-sdk-version 24 "$apk" > "$RUNNER_TEMP/verify.txt"',
  "grep -qx 'Number of signers: 1' \"$RUNNER_TEMP/verify.txt\"",
];
const ANDROID_SIGNING = '--v1-signing-enabled false --v2-signing-enabled true --v3-signing-enabled true --v4-signing-enabled false';
const ANDROID_SDK_INSTALL = "/usr/local/lib/android/sdk/cmdline-tools/latest/bin/sdkmanager --install 'build-tools;35.0.0'";
/** `yes` dies of SIGPIPE once sdkmanager stops reading, and under pipefail `yes | sdkmanager` fails the step
 *  (android-v0.1.0-alpha.1); fed through process substitution, only sdkmanager's own status counts. */
const ANDROID_SDK_LICENSES = '/usr/local/lib/android/sdk/cmdline-tools/latest/bin/sdkmanager --licenses > /dev/null < <(yes)';
export const ANDROID_RELEASE_STEPS = {
  build: [
    'git merge-base --is-ancestor "$GITHUB_SHA" origin/main',
    'test -f "docs/releases/android/$version.md"',
    "'ndk;28.2.13676358'",
    '- run: rustup target add aarch64-linux-android',
    // arm64 alone: the alpha ships no x86_64 (the emulator's).
    '- run: bash clients/phone-engine/build-android.sh arm64\n',
    'run: ./gradlew --no-daemon --dependency-verification strict -PdillaVersionName="$VERSION" -PdillaVersionCode="$CODE" -PdillaAbis=arm64-v8a :app:assembleRelease',
    'run: bash scripts/check-android-apk.sh clients/android/app/build/outputs/apk/release/app-release-unsigned.apk arm64-v8a',
    "if grep -q 'android:debuggable' <<<\"$manifest\"; then",
    'echo "sha256=$sum" >> "$GITHUB_OUTPUT"',
    'name: android-unsigned',
  ],
  sign: [
    ANDROID_SDK_LICENSES,
    ANDROID_SDK_INSTALL,
    'run: echo "$UNSIGNED  $RUNNER_TEMP/unsigned/app-release-unsigned.apk" | sha256sum -c',
    "trap 'rm -f \"$ks\"' EXIT",
    'chmod 600 "$ks"',
    ANDROID_SIGNING,
    ...ANDROID_VERIFY,
    "grep -qx 'Verified using v2 scheme (APK Signature Scheme v2): true'",
    "grep -qx 'Verified using v3 scheme (APK Signature Scheme v3): true'",
    'if [ "$got" != "$ANDROID_CERT_SHA256" ]; then',
    'sha256sum "dilla-android-$VERSION.apk" > SHA256SUMS',
    'name: android-release',
  ],
  rehearse: [
    ANDROID_SDK_INSTALL,
    'run: echo "$UNSIGNED  $RUNNER_TEMP/unsigned/app-release-unsigned.apk" | sha256sum -c',
    'keytool -genkeypair -keystore "$ks"',
    "trap 'rm -f \"$ks\" \"$apk\"' EXIT",
    ANDROID_SIGNING,
    ...ANDROID_VERIFY,
    'if [ "$got" != "$want" ]; then',
  ],
  publish: [
    ANDROID_SDK_INSTALL,
    'sha256sum -c SHA256SUMS',
    ...ANDROID_VERIFY,
    'if [ "$got" != "$ANDROID_CERT_SHA256" ]; then',
    'gh release create "$TAG" --verify-tag --prerelease --latest=false --title "$TAG"',
    '--notes-file "docs/releases/android/$VERSION.md"',
  ],
};
/** What a job that holds or rehearses the key never runs: a build tool, a package manager or a script of the repository. */
const ANDROID_NO_BUILD = /gradlew|\bcargo\b|\brustup\b|build-android|\bnpm\b|\bnode\b|\bgo\s|\bmake\b|\bbash\s+\S|\bsh\s+\S|\.sh\b|\.\/\S/;
const ANDROID_JOBS = {
  build: { if: undefined, needs: undefined, environment: undefined, permissions: { contents: 'read' } },
  sign: { if: "github.event_name == 'push'", needs: ['build'], environment: ANDROID_RELEASE_ENVIRONMENT, permissions: { contents: 'read' } },
  rehearse: { if: "github.event_name == 'workflow_dispatch'", needs: ['build'], environment: undefined, permissions: { contents: 'read' } },
  publish: { if: "github.event_name == 'push'", needs: ['build', 'sign'], environment: undefined, permissions: { contents: 'write' } },
};

export function checkAndroidReleaseWorkflow(root) {
  const file = ANDROID_RELEASE_FILE;
  const problems = [];
  let text;
  try { text = readFileSync(join(root, '.github', 'workflows', file), 'utf8'); } catch { return [`${file}: missing`]; }
  let doc = null;
  try { doc = yaml.load(text); } catch (error) { return [`${file}: invalid YAML (${error.message.split('\n')[0]})`]; }
  text.split('\n').forEach((line, i) => {
    checkActionReference(line, file, i + 1, problems);
    for (const { re, what } of FORBIDDEN) {
      if (re.test(line)) problems.push(`${file}:${i + 1}: forbidden "${what}" — a release is fail-closed (R22)`);
    }
    if (/^\s*cache:\s*(?!false\s*$)\S/.test(line) || /uses:\s*actions\/cache(?:\/[^@\s]+)?@/.test(line)) {
      problems.push(`${file}:${i + 1}: a build cache in the release workflow; release builds start clean`);
    }
  });
  if (doc?.name !== 'android release') problems.push(`${file}: the workflow must be named "android release"`);
  const on = doc?.on;
  if (!on || typeof on !== 'object' || !drSame(on.push, { tags: ['android-v*'] }) || Object.keys(on).sort().join() !== 'push,workflow_dispatch') {
    problems.push(`${file}: must run on a push of tags 'android-v*' and on workflow_dispatch alone`);
  }
  if (!drSame(doc?.permissions, { contents: 'read' })) problems.push(`${file}: the workflow-level token must be read-only (permissions: contents: read)`);
  const jobs = doc?.jobs ?? {};
  if (Object.keys(jobs).join() !== Object.keys(ANDROID_JOBS).join()) problems.push(`${file}: must have the jobs ${Object.keys(ANDROID_JOBS).join(', ')}, in that order, and no other`);
  for (const [name, want] of Object.entries(ANDROID_JOBS)) {
    const job = jobs[name] ?? {};
    if (job.if !== want.if) problems.push(`${file}: job "${name}" must have ${want.if === undefined ? 'no if:' : `if: ${want.if}`}`);
    if (!drSame(job.needs, want.needs)) problems.push(`${file}: job "${name}" must need ${want.needs ? want.needs.join(', ') : 'nothing'}`);
    if (job.environment !== want.environment) {
      problems.push(want.environment ? `${file}: job "${name}" must run in environment: ${want.environment}, which holds the release key` : `${file}: job "${name}" must enter no environment`);
    }
    if (!drSame(job.permissions, want.permissions)) problems.push(`${file}: job "${name}" must have permissions: contents: ${want.permissions.contents}, and nothing else`);
  }
  // A step that may be skipped is a check that may be skipped.
  for (const [name, job] of Object.entries(jobs)) {
    for (const step of Array.isArray(job?.steps) ? job.steps : []) {
      if (step && Object.hasOwn(step, 'if')) problems.push(`${file}: job "${name}" step "${step.name ?? step.run ?? step.uses}" has an if:; every step of a release runs`);
    }
  }
  for (const name of ['sign', 'publish']) {
    if (jobs[name]?.env?.ANDROID_CERT_SHA256 !== ANDROID_CERT_SHA256) problems.push(`${file}: job "${name}" must pin ANDROID_CERT_SHA256: ${ANDROID_CERT_SHA256}, the release certificate`);
  }
  for (const name of ['sign', 'rehearse', 'publish']) {
    if (jobs[name]?.env?.BUILD_TOOLS !== ANDROID_BUILD_TOOLS) problems.push(`${file}: job "${name}" must call the SDK's tools at BUILD_TOOLS: ${ANDROID_BUILD_TOOLS}`);
  }
  for (const name of ['sign', 'rehearse']) {
    for (const step of Array.isArray(jobs[name]?.steps) ? jobs[name].steps : []) {
      const uses = typeof step?.uses === 'string' ? step.uses : '';
      if (uses && !/^actions\/(?:download|upload)-artifact@/.test(uses)) problems.push(`${file}: job "${name}" uses ${uses}; it takes the build's APK and runs no checkout and no build tool`);
      const run = String(step?.run ?? '').split('\n').filter((l) => !l.includes(ANDROID_SDK_INSTALL)).join('\n');
      if (ANDROID_NO_BUILD.test(run)) problems.push(`${file}: job "${name}" step "${step?.name ?? run.split('\n')[0]}" runs a build tool or a script; signing runs none`);
    }
  }
  if ((jobs.rehearse?.steps ?? []).some((step) => /upload-artifact/.test(String(step?.uses ?? '')))) problems.push(`${file}: job "rehearse" uploads; a dry run keeps nothing signed`);
  for (const name of ['build', 'rehearse', 'publish']) {
    if (/\bsecrets\b/i.test(JSON.stringify(jobs[name] ?? {}))) problems.push(`${file}: job "${name}" names a secret`);
  }
  const texts = splitJobs(text);
  for (const [name, steps] of Object.entries(ANDROID_RELEASE_STEPS)) {
    const body = unpinned(texts[name] ?? '');
    for (const step of steps) if (!body.includes(step)) problems.push(`${file}: job "${name}" is missing: ${step}`);
  }
  assertEveryUploadFailsOnNoFiles(text, problems, file);
  // The key: named in one step of one job of one workflow, each secret as its own env.
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { files = []; }
  const keyName = new RegExp(ANDROID_KEY_SECRETS.join('|'), 'i');
  for (const other of files) {
    let otherDoc;
    try { otherDoc = yaml.load(readFileSync(join(dir, other), 'utf8')); } catch { continue; }
    if (keyName.test(JSON.stringify({ ...otherDoc, jobs: undefined }))) problems.push(`${other}: names the Android release key at workflow level`);
    for (const [name, job] of Object.entries(otherDoc?.jobs ?? {})) {
      if (keyName.test(JSON.stringify({ ...job, steps: undefined }))) problems.push(`${other}: job "${name}" names the Android release key outside a step`);
      for (const step of Array.isArray(job?.steps) ? job.steps : []) {
        if (!keyName.test(JSON.stringify(step ?? {}))) continue;
        const holder = other === file && name === 'sign' && step?.name === ANDROID_KEY_STEP;
        if (!holder) {
          problems.push(`${other}: job "${name}" step "${step?.name ?? step?.run ?? step?.uses}" names the Android release key; only ${file} sign "${ANDROID_KEY_STEP}" may`);
          continue;
        }
        for (const secret of ANDROID_KEY_SECRETS) {
          if (step.env?.[secret] !== `\${{ secrets.${secret} }}`) problems.push(`${file}: the signing step must set ${secret}: \${{ secrets.${secret} }}`);
        }
      }
    }
  }
  return problems;
}

/** A step that sends the iPhone app to TestFlight or the App Store, by any of the ways there are. */
export const IOS_UPLOAD = /altool|--upload-app|-exportArchive|iTMSTransporter|testflight|fastlane\s+(?:pilot|deliver|upload_to)|app-store-connect|appstoreconnect|upload-app-store/i;
/** The check of the app as it ships, for a phone: before an upload, in the same job. */
export const IOS_RELEASE_CHECK = /^sh (?:clients\/ios\/)?scripts\/check-release\.sh "[^"\n]+"$/;

/** No iPhone build reaches TestFlight or the App Store unchecked: a job that uploads one (no workflow does yet) first runs
 *  clients/ios/scripts/check-release.sh for a phone (not the simulator, CI's), in a step of its own, never allowed to fail, and no step
 *  before the upload builds the app again (the ruling on the silent audio host's review). */
export function checkIosUploads(root) {
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return []; }
  const problems = [];
  for (const file of files) {
    let doc;
    try { doc = yaml.load(readFileSync(join(dir, file), 'utf8')); } catch { continue; }
    for (const [name, job] of Object.entries(doc?.jobs ?? {})) {
      const steps = Array.isArray(job?.steps) ? job.steps : [];
      const said = (step) => `${step?.run ?? ''}\n${step?.uses ?? ''}\n${JSON.stringify(step?.with ?? {})}`;
      steps.forEach((step, at) => {
        if (!IOS_UPLOAD.test(said(step))) return;
        const checked = steps.slice(0, at).findLastIndex((s) => typeof s?.run === 'string' && IOS_RELEASE_CHECK.test(s.run.trim()) && !s['continue-on-error']);
        const unoptimized = steps.slice(0, at).findIndex((s) => /build-ios\.sh\b[^\n]*--no-lto/.test(s?.run ?? ''));
        if (unoptimized >= 0) problems.push(`${file}: job "${name}" builds the engine without LTO (--no-lto, CI's) in step ${unoptimized + 1}, then uploads the iPhone app (step ${at + 1})`);
        if (checked < 0) {
          problems.push(`${file}: job "${name}" uploads the iPhone app (step ${at + 1}) without running clients/ios/scripts/check-release.sh for a phone before it, in a step of its own that may not fail`);
        } else if (steps.slice(checked + 1, at).some((s) => /xcodebuild\b[^\n]*\b(?:build|archive)\b/.test(s?.run ?? ''))) {
          problems.push(`${file}: job "${name}" builds the iPhone app again between check-release.sh and its upload (step ${at + 1})`);
        }
      });
    }
  }
  return problems;
}

/** check-engine-so.sh and check-android-apk.sh read another budget file where ENGINE_SIZE_BUDGET names one: their tests'
 *  override. A workflow that set it, by any way, would choose its own budget. */
export function checkSizeBudgetOverride(root) {
  const dir = join(root, '.github', 'workflows');
  let files = [];
  try { files = readdirSync(dir).filter((f) => /\.ya?ml$/.test(f)).sort(); } catch { return []; }
  return files.flatMap((file) => readFileSync(join(dir, file), 'utf8').split('\n').flatMap((line, i) =>
    line.includes('ENGINE_SIZE_BUDGET') ? [`${file}:${i + 1}: sets ENGINE_SIZE_BUDGET; the size checks read the committed clients/phone-engine/size-budget.json`] : []));
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const root = process.argv[2] ?? process.cwd();
  const problems = [...checkActionPins(root), ...checkServerWorkflow(root), ...checkMobileWorkflow(root), ...checkReleaseWorkflow(root), ...checkRerunStarvedWorkflow(root), ...checkStoreAuthCheckWorkflow(root), ...checkStoreSubmitWorkflow(root), ...checkStoreCredentialsReach(root), ...checkDesktopGpuiWorkflow(root), ...desktopAutomationSuiteProblems(root), ...audioFigureProblems(root), ...checkDesktopGpuiReleaseWorkflow(root), ...checkDesktopGpuiSignWorkflow(root), ...checkReleasesFeedWorkflow(root), ...checkPagesPushes(root), ...checkSecretsReach(root), ...checkSccache(root), ...checkLocalMirror(root), ...checkAndroidReleaseWorkflow(root), ...checkSizeBudgetOverride(root), ...checkIosUploads(root)];
  for (const p of problems) console.error(p);
  process.exit(problems.length === 0 ? 0 : 1);
}
