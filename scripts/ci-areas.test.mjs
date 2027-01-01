import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
// Fixtures live under one per-process root that is removed on exit.
const TEST_ROOT = mkdtempSync(join(tmpdir(), 'dilla-areas-run-'));
process.on('exit', () => rmSync(TEST_ROOT, { recursive: true, force: true }));
import { tmpdir } from 'node:os';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { areasFor, BOT_AREA, BOT_SHARDS, classifyFile, computeAreas, FORCES, gateExpression, gpuiLinuxShards, JOB_GATES, lockAreas, lockVerdict, manifestNames, PATH_RULES, jobRuns, reachableOutputs, trackedFiles, WORKFLOWS } from './ci-areas.mjs';
import { parseYaml } from './ci-local-yaml.mjs';

const SCRIPT = fileURLToPath(new URL('./ci-areas.mjs', import.meta.url));
const REPO_ROOT = join(dirname(SCRIPT), '..');

// `bot` is the Bot's own area (BOT_AREA): no part of "everything", on only for a change to the Bot's paths.
const out = (on) => ({ server: false, shared: false, desktop: false, mobile: false, 'phone-engine': false, 'server-contract': false, text: false, lock: false, code: on.length > 0, bot: false, ...Object.fromEntries(on.map((area) => [area, true])) });
const NONE = out([]);
const ALL = out(['server', 'shared', 'desktop', 'mobile', 'phone-engine', 'server-contract', 'text', 'lock']);
const ALL_SHARED = () => out(['server', 'shared', 'desktop', 'lock']);
const WFS = Object.keys(WORKFLOWS);
// The gated jobs of one workflow that run for a set of outputs.
const ranJobs = (workflow, outputs) => Object.keys(JOB_GATES[workflow]).filter((job) => jobRuns(workflow, job, outputs));
const readWorkflow = (workflow) => parseYaml(readFileSync(join(REPO_ROOT, '.github', 'workflows', WORKFLOWS[workflow].file), 'utf8'));

test('a user-docs change runs check:docs-shots through the always-on docs job, not through an area', () => {
  // docs/user/** and README.md set no area, so no gated job sees them; the server workflow's `docs` job
  // is in WORKFLOWS.server.always and carries the step.
  for (const files of [['docs/user/desktop.md'], ['docs/user/screenshots/voice-dock.png'], ['README.md']]) {
    assert.deepEqual(areasFor(files), NONE, files.join(' '));
  }
  assert.ok(WORKFLOWS.server.always.includes('docs'));
  const steps = readWorkflow('server').jobs.docs.steps.map((step) => step.run);
  assert.ok(steps.includes('npm run check:docs-shots'), steps.join('\n'));
});

test('docs-only changes set no area', () => {
  for (const files of [
    ['README.md'],
    ['docs/deploy/README.md', 'docs/screenshots/channel.png'],
    ['docs/superpowers/plans/2026-10-14-plan.md', 'docs/spikes/2026-09-wazero.md'],
    ['internal/api/README.md', 'scripts/README.md'],
    ['CONTRIBUTING.md', 'docs/a.md', 'LICENSE'],
  ]) {
    assert.deepEqual(areasFor(files), NONE, files.join(' '));
    for (const wf of WFS) assert.deepEqual(ranJobs(wf, areasFor(files)), [], `${wf}: ${files.join(' ')}`);
  }
});

test('Markdown that a test or a build reads is code of the area that reads it', () => {
  // docs/design/flows/*.md: byte-compared with the strings by clients/desktop/strings/strings*.test.ts.
  assert.deepEqual(areasFor(['docs/design/flows/06-voice.md']), out(['desktop']));
  // protocol/*.md: the route tables are parsed by internal/dillad/factor_owed_test.go; a doc change is not a change to both products.
  for (const doc of ['protocol/09-http-api.md', 'protocol/02-delivery-service.md', 'protocol/00-overview.md']) {
    assert.deepEqual(areasFor([doc]), out(['server']), doc);
  }
  // A doc under core/ can be compiled into a crate (include_str!), so it runs the shared area like the code.
  assert.deepEqual(areasFor(['core/vendor/README.md']), out(['server', 'shared', 'desktop']));
  // A flow doc next to docs-only files is still desktop.
  assert.equal(areasFor(['README.md', 'docs/design/flows/07-create.md']).desktop, true);
});

// The areas a change turns on, by name (`code`, which is no area, left out).
const areaNames = (files) => Object.entries(areasFor(files)).filter(([name, on]) => on && name !== 'code').map(([name]) => name);

test('a phone file runs the mobile area alone', () => {
  for (const file of [
    'clients/ios/x.swift', 'clients/android/x.kt', 'clients/phone-core/design/words.json', 'clients/phone-engine/src/views.rs',
    'scripts/gen-phone-design.mjs', 'scripts/check-phone-sources.test.mjs', 'scripts/phone-shots.mjs',
    'scripts/testdata/phone-drawn-texts.json',
  ]) {
    assert.deepEqual(areaNames([file]), ['mobile'], file);
    for (const wf of ['server', 'desktop-gpui']) assert.deepEqual(ranJobs(wf, areasFor([file])), [], `${wf}: ${file}`);
    assert.deepEqual(gpuiLinuxShards('pull_request', areasFor([file])), [], file);
  }
});

// The one-call-driver guard runs in desktop-gpui.yml's gpui job and mobile.yml's engine job: a change to it runs both.
test('the one-call-driver check runs the desktop and the mobile areas', () => {
  for (const file of ['scripts/check-one-call-driver.mjs', 'scripts/check-one-call-driver.test.mjs']) {
    assert.deepEqual(areaNames([file]), ['desktop', 'mobile'], file);
    assert.ok(jobRuns('mobile', 'engine', areasFor([file])), file);
  }
});

// mobile.yml's Android job: run by a phone file, and skipped (so mobile-ok passes with it skipped) when no phone file changed.
test('the Android job runs for a phone file and is skipped for any other change', () => {
  const mobileJobs = (files) => Object.keys(JOB_GATES.mobile).filter((job) => jobRuns('mobile', job, areasFor(files)));
  for (const file of ['clients/android/app/src/main/kotlin/x.kt', 'clients/phone-engine/src/engine.rs', 'clients/phone-core/design/words.json', 'clients/ios/x.swift']) {
    assert.ok(mobileJobs([file]).includes('android') && mobileJobs([file]).includes('engine'), file);
    // And the iOS job on its Mac, for a phone file alone: the list below keeps it off for what the engine builds from.
    assert.ok(mobileJobs([file]).includes('ios'), file);
  }
  for (const file of ['internal/api/messages.go', 'clients/desktop/dilla-desktop/src/app.rs', 'core/dilla-bot-core/src/main.rs', 'README.md', 'docs/user/x.md']) {
    assert.deepEqual(mobileJobs([file]), [], file);
  }
  // What the engine builds from outside the phones' folders runs the Android job and the engine's own checks, never the phones'
  // design job.
  for (const file of ['clients/desktop/dilla-client/src/tls.rs', 'clients/desktop/dilla-emoji/src/lib.rs', 'core/dilla-core/src/lib.rs', 'core/vendor/libsqlite3-sys/build.rs', 'rust-toolchain.toml',
    'clients/desktop/dilla-media/src/lib.rs', 'clients/desktop/dilla-call-session/src/session.rs', 'core/vendor/webrtc-sys/build.rs', 'core/vendor/libwebrtc/src/lib.rs', 'core/vendor/livekit/src/lib.rs', 'core/vendor/cpal/src/lib.rs', '.cargo/config.toml', 'deny.toml']) {
    assert.ok(areasFor([file])['phone-engine'], file);
    assert.equal(areasFor([file]).mobile, false, file);
    assert.deepEqual(mobileJobs([file]), ['android', 'engine'], file);
  }
  // The root lock is not the engine's: it has its own (clients/phone-engine/Cargo.lock, a mobile path).
  assert.equal(areasFor(['Cargo.lock'])['phone-engine'], false);
  assert.ok(mobileJobs(['clients/phone-engine/Cargo.lock']).includes('android'));
});

test("the design return's data runs mobile, its artboards nothing", () => {
  for (const dir of ['docs/design/mobile-handoff/return-2026-12-25', 'docs/design/mobile-handoff/return-2026-12-29-3']) {
    const files = trackedFiles().filter((file) => file.startsWith(`${dir}/`));
    const data = files.filter((file) => file.startsWith(`${dir}/data/`));
    const rest = files.filter((file) => !file.startsWith(`${dir}/data/`));
    assert.ok(data.length > 0 && rest.some((file) => file.startsWith(`${dir}/canvas/`)), 'the return is in the tree');
    for (const file of data) assert.deepEqual(areaNames([file]), ['mobile'], file);
    for (const file of rest) assert.deepEqual(areaNames([file]), [], file);
  }
});

test('a desktop string runs desktop and mobile', () => {
  // The phones take their shared words from the desktop's strings, through the generator that writes the desktop's.
  for (const file of ['clients/desktop/strings/home.ts', 'scripts/gen-gpui-strings.mjs']) {
    assert.deepEqual(areaNames([file]), ['desktop', 'mobile'], file);
  }
});

test('a desktop font runs desktop and mobile', () => {
  // The phones ship copies of the desktop's fonts and licences, and gen-phone-design.test.mjs compares them with the originals.
  const dir = 'clients/desktop/dilla-desktop-ui/assets/fonts';
  const fonts = trackedFiles().filter((file) => file.startsWith(`${dir}/`) && !file.endsWith('.md'));
  assert.ok(fonts.length > 0, 'the fonts are in the tree');
  for (const file of fonts) assert.deepEqual(areaNames([file]), ['desktop', 'mobile'], file);
});

test("what the phones' generator reads and runs on starts the mobile job", () => {
  assert.deepEqual(areaNames(['clients/desktop/dilla-desktop-ui/src/components/avatar.rs']), ['desktop', 'mobile']);
  assert.deepEqual(areaNames(['clients/desktop/dilla-desktop-ui/src/components/badge.rs']), ['desktop']);
  for (const file of ['.nvmrc', 'package.json']) assert.ok(areaNames([file]).includes('mobile'), file);
});

test('a desktop-only PR runs no server job', () => {
  const outputs = areasFor(['clients/desktop/dilla-desktop/src/app.rs']);
  assert.deepEqual(outputs, out(['desktop']));
  assert.deepEqual(ranJobs('server', outputs), []);
  assert.deepEqual(ranJobs('desktop-gpui', outputs).sort(), ['gpui', 'gpui-mac-package', 'gpui-win-package']);
  // The experiments are desktop too.
  for (const file of ['experiments/gpui-pixel-proof/src/main.rs', 'clients/desktop/dilla-media/src/x.rs']) {
    // The phones' engine builds from dilla-media too (voice).
    const engine = file.startsWith('clients/desktop/dilla-media/') ? ['phone-engine'] : [];
    assert.deepEqual(areasFor([file]), out(['desktop', ...engine]), file);
    assert.deepEqual(ranJobs('server', areasFor([file])), [], file);
  }
});

test('a Go server PR runs no desktop build, only the Linux integration shard', () => {
  // The test host builds from every package under internal/ (go list -deps ./cmd/dilla-testhost), the store included.
  const store = areasFor(['internal/store/sqlite/messages.go']);
  assert.deepEqual(ranJobs('desktop-gpui', store), []);
  assert.deepEqual(gpuiLinuxShards('pull_request', store), ['client']);
  for (const file of ['internal/web/downloads.go', 'internal/ops/x.go', 'go.mod', 'go.sum', 'cmd/dilla-testhost/main.go']) {
    assert.equal(areasFor([file])['server-contract'], true, file);
  }
  // Another cmd/ binary is not in the test host: server-only, no shard (cmd/dillabot is the Bot's: see the Bot tests below).
  for (const file of ['cmd/dillad/main.go', 'cmd/dilla-mediabot/main.go', 'cmd/dilla-tlsproxy/main.go', 'deploy/install.sh']) {
    assert.deepEqual(gpuiLinuxShards('pull_request', areasFor([file])), [], file);
  }
  const api = areasFor(['internal/api/messages.go']);
  assert.deepEqual(ranJobs('desktop-gpui', api), []);
  assert.deepEqual(gpuiLinuxShards('pull_request', api), ['client']);
  assert.ok(ranJobs('server', api).includes('go-api'));
  assert.deepEqual(gpuiLinuxShards('pull_request', areasFor(['clients/desktop/dilla-desktop/src/app.rs'])), ['client', 'desktop', 'media']);
});

test('core/, protocol/ (not its Markdown), Cargo.lock and rust-toolchain.toml run both products', () => {
  for (const file of ['core/dilla-core/src/lib.rs', 'protocol/vectors/x.json', 'protocol/socket-routes.json', 'packages/protocol-vectors/src/x.ts', 'Cargo.lock', 'rust-toolchain.toml']) {
    const outputs = areasFor([file]);
    assert.ok(outputs.server && outputs.desktop && outputs.shared, file);
    assert.deepEqual(gpuiLinuxShards('pull_request', outputs), ['client', 'desktop', 'media'], file);
    // The server-scripts steps (socket routes, vectors) run for it.
    assert.ok(jobRuns('server', 'server-scripts', outputs), file);
  }
});

test('the Bot shards run on every event but a pull request', () => {
  // Two since 2026-12-25: one took 57 to 80 minutes of a 90-minute limit. Always both or neither.
  assert.deepEqual(BOT_SHARDS, ['bot', 'bot-app']);
  assert.deepEqual(gpuiLinuxShards('push', areasFor(['cmd/dillabot/main.go'])), ['bot', 'bot-app']);
  assert.deepEqual(gpuiLinuxShards('pull_request', areasFor(['cmd/dillabot/main.go'])), ['bot', 'bot-app']);
  for (const event of ['push', 'schedule', 'workflow_dispatch']) assert.deepEqual(gpuiLinuxShards(event, areasFor(null)), ['client', ...BOT_SHARDS, 'desktop', 'media']);
});

// Honest labels plan, Task 10. The Bot shard ran on a push to main, in the nightly and in a release run only, so a change
// to the Bot was first tested after it merged (main went red that way on 2026-12-24). The bot area is the Bot's own
// paths, and it alone admits the shard to a pull request.
const BOT_GO = ['internal/bot/service/text_resync.go', 'internal/bot/native/groups.go', 'internal/botsupervisor/keeper_linux.go', 'internal/permbits/permbits.go', 'cmd/dilla-testhost/bot.go', 'cmd/dilla-testhost/releases_feed.go'];
const BOT_BINARY = ['cmd/dillabot/main.go', 'cmd/dillabot/testdata/v1-state/rows.json'];
const BOT_HELPER = ['core/dilla-bot-core/src/main.rs', 'core/dilla-bot-core/Cargo.toml'];
const BOT_DESKTOP = [
  'clients/desktop/dilla-client/tests/bot.rs', 'clients/desktop/dilla-client/tests/bot_admin.rs', 'clients/desktop/dilla-client/tests/releases.rs',
  'clients/desktop/dilla-client/src/testing/host/bot.rs', 'clients/desktop/dilla-client/src/testing/host/music.rs',
  'clients/desktop/dilla-desktop/tests/bot.rs', 'clients/desktop/dilla-desktop/tests/bot_admin.rs',
];
const DESKTOP_JOBS = ['gpui', 'gpui-mac-package', 'gpui-win-package'];

test('a_bot_change_runs_the_bot_shard_in_a_pull_request', () => {
  assert.equal(BOT_AREA, 'bot');
  const pr = (files) => gpuiLinuxShards('pull_request', areasFor(files));
  // Go the test host builds from too: the client shard it ran before, and now the Bot shard.
  for (const file of BOT_GO) {
    assert.deepEqual(areasFor([file]), out(['server', 'server-contract', 'bot']), file);
    assert.deepEqual(pr([file]), ['client', ...BOT_SHARDS], file);
  }
  // The Bot's binary alone: no shard before, the Bot shard now.
  for (const file of BOT_BINARY) {
    assert.deepEqual(areasFor([file]), out(['server', 'bot']), file);
    assert.deepEqual(pr([file]), BOT_SHARDS, file);
  }
  // Its native helper is under core/, so it was a shared change and stays one; the Bot shard is what it gains.
  for (const file of BOT_HELPER) {
    assert.deepEqual(areasFor([file]), out(['server', 'shared', 'desktop', 'bot']), file);
    assert.deepEqual(pr([file]), ['client', ...BOT_SHARDS, 'desktop', 'media'], file);
  }
  // The Bot's suites and the Bot side of the test host: desktop changes, which never ran the suite they changed.
  for (const file of BOT_DESKTOP) {
    const engine = file.startsWith('clients/desktop/dilla-client/') ? ['phone-engine'] : [];
    assert.deepEqual(areasFor([file]), out(['desktop', ...engine, 'bot']), file);
    assert.deepEqual(pr([file]), ['client', ...BOT_SHARDS, 'desktop', 'media'], file);
  }
  for (const file of [...BOT_GO, ...BOT_BINARY, ...BOT_HELPER, ...BOT_DESKTOP]) {
    const outputs = areasFor([file]);
    const before = { ...outputs, bot: false };
    // The job-count effect: the two Bot shards and nothing else. The shards it had are the ones it has, and no job
    // of either workflow starts or stops for the area (no extra Mac or Windows job).
    assert.deepEqual(pr([file]).filter((shard) => !BOT_SHARDS.includes(shard)), gpuiLinuxShards('pull_request', before), file);
    for (const wf of WFS) assert.deepEqual(ranJobs(wf, outputs), ranJobs(wf, before), `${wf}: ${file}`);
    // The file is still named by the rule that named it before, so the area takes nothing away.
    assert.ok(classifyFile(file).areas.some((area) => area !== 'bot'), file);
  }
  assert.deepEqual(ranJobs('desktop-gpui', areasFor(['cmd/dillabot/main.go'])), [], 'a Go Bot change starts no desktop build');
  assert.deepEqual(ranJobs('desktop-gpui', areasFor(['clients/desktop/dilla-client/tests/bot.rs'])).sort(), DESKTOP_JOBS, 'a Bot suite change runs the desktop jobs it ran before');
  // In a mixed change one Bot file is enough, and docs beside it change nothing.
  assert.deepEqual(pr(['docs/user/voice.md', 'cmd/dillad/main.go', 'cmd/dillabot/main.go']), BOT_SHARDS);
  assert.deepEqual(pr(['clients/desktop/dilla-desktop/src/app.rs', 'internal/bot/service/text_resync.go']), ['client', ...BOT_SHARDS, 'desktop', 'media']);
  // Every tracked file the Bot's rule names is tracked under another rule too, and the real tree has such files.
  const tracked = trackedFiles().filter((file) => classifyFile(file).areas.includes('bot'));
  for (const dir of ['internal/bot/', 'internal/botsupervisor/', 'cmd/dillabot/', 'core/dilla-bot-core/', 'clients/desktop/dilla-client/src/testing/host/']) assert.ok(tracked.some((file) => file.startsWith(dir)), dir);
  for (const file of [...BOT_DESKTOP, ...BOT_GO]) assert.ok(tracked.includes(file), `${file} is in the tree`);
  for (const file of tracked) assert.ok(classifyFile(file).areas.some((area) => area !== 'bot'), file);
  // The shard the area admits runs the suite that changed: each Bot suite is named by the Bot step's own cargo lines.
  const step = readWorkflow('desktop-gpui').jobs['gpui-linux'].steps.find((s) => s.name === 'Run the ignored tests (Linux, Bot)');
  assert.equal(step.if, "matrix.shard == 'bot' && !cancelled()");
  for (const file of tracked.filter((f) => /^clients\/desktop\/[^/]+\/tests\/[^/]+\.rs$/.test(f))) {
    const [, crate, suite] = /^clients\/desktop\/([^/]+)\/tests\/([^/]+)\.rs$/.exec(file);
    const lines = step.run.split('\n').filter((line) => line.startsWith(`cargo test -p ${crate} `) && line.includes('--ignored') && new RegExp(`--test ${suite}(\\s|$)`).test(line));
    assert.ok(lines.length > 0, `the Bot shard's step runs ${file}`);
  }
  // The other tiers are as they were: every event but a pull request runs the Bot shard whatever changed.
  for (const event of ['push', 'schedule', 'workflow_dispatch']) {
    assert.deepEqual(gpuiLinuxShards(event, areasFor(['README.md'])), BOT_SHARDS, event);
    assert.deepEqual(gpuiLinuxShards(event, areasFor(['cmd/dillabot/main.go'])), BOT_SHARDS, event);
    assert.deepEqual(gpuiLinuxShards(event, areasFor(['internal/api/messages.go'])), ['client', ...BOT_SHARDS], event);
    assert.deepEqual(gpuiLinuxShards(event, areasFor(['clients/desktop/dilla-desktop/src/app.rs'])), ['client', ...BOT_SHARDS, 'desktop', 'media'], event);
  }
  // A release run dispatched with bot off still drops it, Bot change or not.
  assert.deepEqual(gpuiLinuxShards('workflow_dispatch', areasFor(['cmd/dillabot/main.go']), { bot: false }), []);
});

// The CI-gaps review, Minor 3: the fail-safe answer for a path no rule names left the Bot shards out of a Bot change.
test('a Bot path runs the Bot shards even beside a path no rule names, in either order', () => {
  for (const files of [['internal/bot/service/x.go', 'newdir/x.txt'], ['newdir/x.txt', 'internal/bot/service/x.go']]) {
    assert.deepEqual(areasFor(files), { ...ALL, bot: true });
    assert.deepEqual(gpuiLinuxShards('pull_request', areasFor(files)), ['client', ...BOT_SHARDS, 'desktop', 'media']);
  }
  assert.equal(areasFor(['newdir/x.txt', 'internal/api/x.go']).bot, false, 'an unknown path alone is no Bot change');
});

test('a_desktop_only_change_runs_no_bot_shard', () => {
  const pr = (files) => gpuiLinuxShards('pull_request', areasFor(files));
  // A pull request that does not touch the Bot runs what it ran before the area existed: the same areas, the same
  // Linux shards and the same jobs.
  for (const [what, files, areas, shards, desktopJobs] of [
    ['a desktop-only change', ['clients/desktop/dilla-desktop/src/app.rs'], ['desktop'], ['client', 'desktop', 'media'], DESKTOP_JOBS],
    ['the desktop app\'s own Bot screens and commands', ['clients/desktop/dilla-client/src/features/bot/run.rs', 'clients/desktop/dilla-desktop/src/screens/bot_admin/mod.rs'], ['desktop', 'phone-engine'], ['client', 'desktop', 'media'], DESKTOP_JOBS],
    ['a suite the Bot shard runs that is not the Bot\'s', ['clients/desktop/dilla-client/tests/messages.rs'], ['desktop', 'phone-engine'], ['client', 'desktop', 'media'], DESKTOP_JOBS],
    ['a server-only change the test host builds from', ['internal/api/messages.go'], ['server', 'server-contract'], ['client'], []],
    ['the server\'s Bot routes', ['internal/api/bot_installations.go'], ['server', 'server-contract'], ['client'], []],
    ['a server-only change outside the test host', ['cmd/dillad/main.go'], ['server'], [], []],
    ['the server\'s Bot installer', ['deploy/install-bot.sh'], ['server'], [], []],
    ['a shared change', ['core/dilla-core/src/lib.rs'], ['server', 'shared', 'desktop', 'phone-engine'], ['client', 'desktop', 'media'], DESKTOP_JOBS],
    ['a docs change', ['docs/user/voice.md', 'README.md'], [], [], []],
    ['a docs change about the Bot', ['docs/deploy/bot-backup-restore-acceptance.md', 'internal/bot/music/youtube/README.md'], [], [], []],
  ]) {
    assert.deepEqual(areasFor(files), out(areas), what);
    assert.deepEqual(pr(files), shards, what);
    assert.deepEqual(ranJobs('desktop-gpui', areasFor(files)).sort(), desktopJobs, what);
  }
  // CI machinery forces every area, and the fail-safe cases turn every area on: neither is a change to the Bot, so
  // neither lists the Bot shard in a pull request. They ran these three shards before.
  for (const files of [['.github/workflows/desktop-gpui.yml'], ['scripts/ci-areas.mjs'], ['some/new/dir/x.rs'], [], null]) {
    assert.deepEqual(areasFor(files), ALL, JSON.stringify(files));
    assert.equal(areasFor(files).bot, false, JSON.stringify(files));
    assert.deepEqual(gpuiLinuxShards('pull_request', areasFor(files)), ['client', 'desktop', 'media'], JSON.stringify(files));
  }
  assert.deepEqual(gpuiLinuxShards('pull_request', computeAreas({ eventName: 'pull_request', baseSha: 'abc', diff: () => { throw new Error('bad object'); } })), ['client', 'desktop', 'media']);
  // No area forces the Bot's, and the Bot's forces none.
  for (const [area, forced] of Object.entries(FORCES)) assert.ok(!forced.includes('bot'), area);
  assert.deepEqual(FORCES.bot, []);
  // An output that is missing is not a Bot change: only `true` admits the shard.
  assert.deepEqual(gpuiLinuxShards('pull_request', {}), ['client', 'desktop', 'media']);
  assert.deepEqual(gpuiLinuxShards('pull_request', { desktop: false, 'server-contract': false }), []);
  // Every tracked file the Bot's rule does not name: no Bot shard, alone or beside any other.
  const others = trackedFiles().filter((file) => !classifyFile(file).areas.includes('bot'));
  assert.ok(others.length > 500);
  for (const file of others) assert.ok(!pr([file]).some((shard) => BOT_SHARDS.includes(shard)), file);
  for (const outputs of reachableOutputs()) for (const shard of BOT_SHARDS) assert.equal(gpuiLinuxShards('pull_request', outputs).includes(shard), outputs.bot === true, JSON.stringify(outputs));
});

test('a release run the gate dispatches with bot off lists no Bot shard', () => {
  const allOn = areasFor(null);
  assert.deepEqual(gpuiLinuxShards('workflow_dispatch', allOn, { bot: false }), ['client', 'desktop', 'media']);
  assert.deepEqual(gpuiLinuxShards('workflow_dispatch', allOn), ['client', ...BOT_SHARDS, 'desktop', 'media']);
  assert.deepEqual(gpuiLinuxShards('workflow_dispatch', allOn, { bot: true }), ['client', ...BOT_SHARDS, 'desktop', 'media']);
});

test('no product path is unknown', () => {
  for (const file of trackedFiles()) assert.ok(!classifyFile(file).unknown, file);
});

test('a change to anything release.yml ships or the bot-ops guard reads runs server-scripts', () => {
  for (const file of ['deploy/install.sh', 'deploy/install-bot.sh', 'deploy/install_bot_test.sh', 'scripts/check-bot-operations.mjs', 'internal/bot/protocol/codec.go', 'package.json']) {
    assert.ok(jobRuns('server', 'server-scripts', areasFor([file])), file);
  }
  assert.ok(!jobRuns('server', 'server-scripts', areasFor(['docs/deploy/README.md'])));
  assert.ok(!jobRuns('server', 'server-scripts', areasFor(['clients/desktop/dilla-desktop/src/app.rs'])));
});

test('the design tokens are read by a Go test, so they run the server jobs too', () => {
  const outputs = areasFor(['clients/desktop/design/tokens.css']);
  assert.deepEqual(outputs, out(['server', 'desktop']));
  assert.ok(jobRuns('server', 'go-api', outputs));
});

test('the desktop brand tray icon is read by a Go test (internal/web/downloads_test.go), so it runs the server jobs', () => {
  const outputs = areasFor(['clients/desktop/assets/brand/tray.png']);
  assert.equal(outputs.server, true);
  assert.ok(jobRuns('server', 'go', outputs));
  assert.ok(PATH_RULES.some((rule) => rule.areas.includes('server') && rule.patterns.includes('clients/desktop/assets/brand/tray.png')));
});

test('the LiveKit signal schema the SFU tests pin also runs the desktop jobs', () => {
  const outputs = areasFor(['internal/sfu/testdata/livekit-signal-schema.json']);
  assert.equal(outputs.desktop, true);
  assert.equal(outputs.server, true);
  assert.equal(outputs['server-contract'], true);
});

test('a Go-only change runs the Go jobs and the release build, no deny or vectors job', () => {
  const outputs = areasFor(['internal/api/messages.go', 'go.sum']);
  assert.deepEqual(outputs, out(['server', 'server-contract']));
  const ran = ranJobs('server', outputs);
  for (const job of ['go', 'go-checks', 'go-native', 'go-ds', 'go-api', 'go-harness', 'go-lint', 'go-postgres', 'go-release', 'rust-native', 'rust-wasi', 'server-scripts']) assert.ok(ran.includes(job), job);
  for (const job of ['vectors', 'deny']) assert.ok(!ran.includes(job), job);
});

test('a server-only PR turns no desktop area on except through shared', () => {
  const desktopAreas = ['desktop', 'shared'];
  for (const files of [['internal/api/messages.go'], ['go.sum', 'cmd/dillad/main.go'], ['deploy/install.sh'], ['protocol/09-http-api.md'], ['internal/web/downloads.go', 'README.md']]) {
    const outputs = areasFor(files);
    assert.equal(outputs.server, true, files.join(' '));
    assert.deepEqual(desktopAreas.filter((area) => outputs[area]), [], files.join(' '));
  }
  const shared = areasFor(['internal/api/messages.go', 'core/dilla-core/src/lib.rs']);
  assert.deepEqual(desktopAreas.filter((area) => shared[area]), desktopAreas);
});

test('a shared change runs both products', () => {
  for (const file of ['core/dilla-core/src/lib.rs', 'Cargo.lock', 'testkit/src/main.rs', 'protocol/vectors/groups.json', 'deny.toml', 'packages/protocol-vectors/src/x.ts']) {
    const engine = file.startsWith('core/dilla-core/') || file === 'deny.toml' ? ['phone-engine'] : [];
    assert.deepEqual(areasFor([file]), out(['server', 'shared', 'desktop', ...engine, ...(file === 'Cargo.lock' ? ['lock'] : [])]), file);
    for (const job of ['vectors', 'deny', 'go', 'rust-native']) assert.ok(jobRuns('server', job, areasFor([file])), `${file}: ${job}`);
  }
});

test('every file under scripts/ is named by a PATH_RULE', () => {
  const walk = (dir) => readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));
  const files = walk(join(REPO_ROOT, 'scripts')).map((file) => relative(REPO_ROOT, file).split('\\').join('/'));
  assert.ok(files.length > 100, `scripts/ holds ${files.length} files`);
  const unmapped = files.filter((file) => !classifyFile(file).docs && classifyFile(file).unknown);
  assert.deepEqual(unmapped, [], `map each to the areas whose CI runs or reads it (PATH_RULES in scripts/ci-areas.mjs): ${unmapped.join(', ')}`);
});

test('a desktop-only script runs the desktop jobs and no server job', () => {
  for (const file of ['scripts/gen-gpui-tokens.test.mjs', 'scripts/desktop-gpui-package-win.ps1', 'scripts/check-ui-copy.mjs']) {
    const outputs = areasFor([file]);
    assert.deepEqual(outputs, out(['desktop']), file);
    assert.deepEqual(ranJobs('server', outputs), [], file);
    assert.deepEqual(ranJobs('desktop-gpui', outputs), Object.keys(JOB_GATES['desktop-gpui']), file);
  }
});

test('a server-only script runs server-scripts and no desktop job', () => {
  for (const file of ['scripts/check-socket-routes.mjs', 'scripts/go-shard.mjs', 'scripts/build-desktop-auth.mjs', 'scripts/run-counted-tests.mjs', 'scripts/gen-profile-text-tables.mjs']) {
    const outputs = areasFor([file]);
    assert.equal(outputs.server, true, file);
    assert.ok(jobRuns('server', 'server-scripts', outputs), file);
    assert.deepEqual(ranJobs('desktop-gpui', outputs), [], file);
    assert.deepEqual(gpuiLinuxShards('pull_request', outputs), [], file);
  }
});

test('a change to the desktop sign-in page, its sources or its tests runs server-scripts, where its tests run', () => {
  for (const file of ['internal/desktopauth/browser.js', 'internal/desktopauth/browser/webauthn.ts', 'internal/desktopauth/browser/signin-page.test.ts']) {
    assert.ok(jobRuns('server', 'server-scripts', areasFor([file])), file);
  }
});

test('a workflow or CI-machinery script change runs everything', () => {
  for (const file of ['.github/workflows/server.yml', '.github/workflows/desktop-gpui.yml', 'scripts/ci-areas.mjs', 'scripts/ci-areas.test.mjs', 'scripts/check-ci-workflow.mjs', 'scripts/install-ci-tool.sh', 'scripts/server-release-gate.mjs']) {
    assert.deepEqual(areasFor([file]), ALL, file);
    for (const wf of WFS) assert.deepEqual(ranJobs(wf, areasFor([file])), Object.keys(JOB_GATES[wf]), `${wf}: ${file}`);
  }
});

test('a change to the sign run\'s watchdog or to the starved re-run runs server-scripts, where their tests run', () => {
  for (const file of ['.github/workflows/desktop-sign.yml', '.github/workflows/ci-rerun-starved.yml', 'scripts/ci-rerun-starved.mjs', 'scripts/ci-rerun-starved.test.mjs', 'scripts/ci-watchdog.py', 'scripts/ci-watchdog.test.py']) {
    assert.ok(jobRuns('server', 'server-scripts', areasFor([file])), file);
  }
});

test('a mixed change is the union of its files, and docs files add nothing', () => {
  assert.deepEqual(areasFor(['docs/a.md', 'clients/desktop/dilla-media/src/a.rs']), out(['desktop', 'phone-engine']));
  assert.deepEqual(areasFor(['README.md', 'cmd/dillad/main.go', 'clients/desktop/dilla-media/src/a.rs']), out(['server', 'desktop', 'phone-engine']));
  assert.deepEqual(areasFor(['deploy/install.sh']), out(['server']));
});

test('a file no rule names is code in every area', () => {
  assert.deepEqual(classifyFile('some/new/dir/x.rs'), { unknown: true, areas: [] });
  assert.deepEqual(areasFor(['docs/a.md', 'some/new/dir/x.rs']), ALL);
  assert.deepEqual(areasFor(['some/new/dir/file.txt']), ALL);
});

test('an unknown or empty diff fails safe to everything', () => {
  assert.deepEqual(areasFor(null), ALL);
  assert.deepEqual(areasFor([]), ALL);
});

test('only a pull request is narrowed, and a failing diff fails safe', () => {
  const docsOnly = () => ['README.md', 'docs/a.md'];
  assert.deepEqual(computeAreas({ eventName: 'pull_request', baseSha: 'abc', diff: docsOnly }), NONE);
  assert.deepEqual(computeAreas({ eventName: 'push', baseSha: 'abc', diff: docsOnly }), ALL);
  assert.deepEqual(computeAreas({ eventName: 'workflow_dispatch', baseSha: '', diff: docsOnly }), ALL);
  assert.deepEqual(computeAreas({ eventName: 'pull_request', baseSha: '', diff: docsOnly }), ALL);
  assert.deepEqual(computeAreas({ eventName: 'pull_request', baseSha: 'abc', diff: () => { throw new Error('bad object'); } }), ALL);
  assert.deepEqual(computeAreas({ eventName: 'pull_request', baseSha: 'abc', diff: () => [] }), ALL);
});

test('every workflow gets every area on for a push to main', () => {
  const outputs = computeAreas({ eventName: 'push', baseSha: '', diff: () => ['docs/a.md'] });
  assert.deepEqual(outputs, ALL);
  for (const wf of WFS) assert.deepEqual(ranJobs(wf, outputs), Object.keys(JOB_GATES[wf]), wf);
});

test('a scheduled run turns every area on', () => {
  // A scheduled run has no base to diff against; whatever the diff would say, nothing is narrowed.
  const outputs = computeAreas({ eventName: 'schedule', baseSha: '', diff: () => ['docs/a.md'] });
  assert.deepEqual(outputs, ALL);
  assert.deepEqual(computeAreas({ eventName: 'schedule', baseSha: 'abc', diff: () => ['docs/a.md'] }), ALL);
});

test('a path with a newline in it stays one path', () => {
  // docs/x\nrun.go is one file under docs/; split on newlines it would be the code file run.go.
  assert.deepEqual(computeAreas({ eventName: 'pull_request', baseSha: 'abc', diff: () => ['docs/x\nrun.go'] }), NONE);
});

test('a gate fails safe: a job whose output is missing or empty runs', () => {
  for (const wf of WFS) {
    for (const job of Object.keys(JOB_GATES[wf])) {
      assert.equal(jobRuns(wf, job, {}), true, job);
      assert.equal(jobRuns(wf, job, NONE), false, job);
      assert.match(gateExpression(wf, job), /^needs\.changes\.outputs\.(server|shared|desktop|mobile|phone-engine|server-contract|text|lock|code) != 'false'( \|\| needs\.changes\.outputs\.(server|shared|desktop|mobile|phone-engine|server-contract|text|lock|code) != 'false')*$/, job);
    }
  }
});

test('the reachable output sets come from the tracked files, so a new rule is covered', () => {
  const files = trackedFiles();
  assert.ok(files.length > 500, 'git ls-files returned the tree');
  const sets = reachableOutputs().map((o) => JSON.stringify(o));
  for (const file of files) assert.ok(sets.includes(JSON.stringify(areasFor([file]))), file);
  assert.ok(sets.includes(JSON.stringify(NONE)) && sets.includes(JSON.stringify(ALL)));
});

test('JOB_GATES names exactly the jobs of each workflow except its infrastructure and its sharded jobs', () => {
  for (const wf of WFS) {
    const jobs = Object.keys(readWorkflow(wf).jobs).filter((job) => !WORKFLOWS[wf].always.includes(job) && !WORKFLOWS[wf].sharded.includes(job));
    assert.deepEqual(jobs.sort(), Object.keys(JOB_GATES[wf]).sort(), wf);
  }
});

test("a docs-only PR runs every workflow's changes job and reports its ok job", () => {
  const outputs = computeAreas({ eventName: 'pull_request', baseSha: 'abc', diff: () => ['README.md', 'docs/user/x.md'] });
  assert.deepEqual(outputs, NONE);
  for (const wf of WFS) {
    const { name, on, jobs } = readWorkflow(wf);
    assert.equal(name, WORKFLOWS[wf].name);
    // Triggered for every pull request and push to main, so its checks exist whatever the change touched. desktop-gpui
    // also has its nightly schedule and its manual tiers (pinned by check-ci-workflow.mjs's gpuiTierProblems).
    const { schedule, workflow_dispatch: dispatch, ...events } = on;
    assert.deepEqual(events, { push: { branches: ['main'] }, pull_request: null }, wf);
    if (WORKFLOWS[wf].nightly) assert.deepEqual(schedule, [{ cron: '17 2 * * *' }], wf);
    assert.equal(schedule === undefined && dispatch === undefined, wf !== 'desktop-gpui', wf);
    assert.deepEqual(ranJobs(wf, outputs), [], wf);
    // A sharded job has no shard to run (gpui-linux skips on linux_shards == '[]').
    for (const job of WORKFLOWS[wf].sharded) assert.deepEqual(gpuiLinuxShards('pull_request', outputs), [], `${wf}: ${job}`);
    for (const job of WORKFLOWS[wf].always) {
      assert.ok(job in jobs, `${wf}: ${job}`);
      assert.doesNotMatch(String(jobs[job].if ?? ''), /needs\.changes/, `${wf}: ${job} carries an area gate`);
    }
    assert.equal(jobs.changes.needs, undefined, wf);
    // The ok job runs after skipped jobs too, and its verdict covers every other job of its workflow but the ones after it.
    const ok = jobs[WORKFLOWS[wf].ok];
    assert.equal(ok.if, 'always()', wf);
    assert.deepEqual([...ok.needs].sort(), Object.keys(jobs).filter((job) => job !== WORKFLOWS[wf].ok && !WORKFLOWS[wf].after.includes(job)).sort(), wf);
    for (const job of WORKFLOWS[wf].after) assert.ok(jobs[job].needs.includes(WORKFLOWS[wf].ok), `${wf}: ${job} runs after the ok check`);
  }
});

// The guard for the whole table: every file that a test or a build reads from another place must trigger the
// reader's jobs when it changes. It scans the sources for relative paths in reads and resolves them.
const UNRUN_READERS = [];
const READER_AREA = { internal: 'server', cmd: 'server', core: 'shared', testkit: 'shared', clients: 'desktop', packages: 'desktop' };
const READER_PATH_AREA = {};
/** The directory (repo-relative) of the crate a source file belongs to: the nearest parent holding a Cargo.toml. */
function crateDir(file) {
  for (let dir = dirname(file); dir !== '.'; dir = dirname(dir)) if (existsSync(join(REPO_ROOT, dir, 'Cargo.toml'))) return dir;
  return null;
}
function relativeReads(file, text) {
  const reads = [];
  if (file.endsWith('.go')) {
    for (const m of text.matchAll(/"((?:\.\.\/)+[^"]*)"/g)) reads.push(m[1]);
    for (const m of text.matchAll(/filepath\.Join\(\s*"\.\."((?:\s*,\s*"[^"]*")+)\s*\)/g)) {
      reads.push(['..', ...[...m[1].matchAll(/"([^"]*)"/g)].map((s) => s[1])].join('/'));
    }
  } else if (file.endsWith('.rs')) {
    for (const m of text.matchAll(/include_(?:str|bytes)!\(\s*"([^"]+)"/g)) reads.push(m[1]);
    // include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../x")): the path is relative to the crate's own directory.
    const manifestDir = crateDir(file);
    for (const m of text.matchAll(/include_(?:str|bytes)!\(\s*concat!\(\s*env!\("CARGO_MANIFEST_DIR"\)\s*,\s*"\/([^"]+)"/g)) {
      if (manifestDir !== null) reads.push(relative(dirname(file), join(manifestDir, m[1])).replace(/^(?!\.\.)/, './'));
    }
  } else {
    for (const m of text.matchAll(/new URL\(\s*[`'"]((?:\.\.\/)+[^`'"]*)[`'"]/g)) reads.push(m[1]);
  }
  return reads.filter((read) => read.startsWith('..'));
}

test('every path the code reads from another place is covered by a rule', () => {
  const found = [];
  // Only tracked targets: a runner's checkout holds nothing else, so a local build output is not a path a change can touch.
  const tracked = trackedFiles();
  const trackedSet = new Set(tracked);
  const trackedDirs = new Set();
  for (const f of tracked) {
    const parts = f.split('/');
    for (let i = 1; i < parts.length; i++) trackedDirs.add(parts.slice(0, i).join('/'));
  }
  for (const file of tracked) {
    const area = READER_PATH_AREA[file] ?? READER_AREA[file.split('/')[0]];
    if (area === undefined || UNRUN_READERS.includes(file) || !/\.(go|rs|ts|tsx|mjs|js)$/.test(file) || !existsSync(join(REPO_ROOT, file))) continue;
    for (const read of relativeReads(file, readFileSync(join(REPO_ROOT, file), 'utf8'))) {
      const target = relative(REPO_ROOT, resolve(REPO_ROOT, dirname(file), read));
      if (target.startsWith('..') || !(trackedSet.has(target) || trackedDirs.has(target))) continue;
      const probe = trackedDirs.has(target) ? `${target}/x` : target;
      found.push({ file, area, target, probe });
    }
  }
  assert.ok(found.length > 30, `the scan found ${found.length} reads; it must have rotted`);
  assert.ok(found.some((f) => f.target === 'clients/desktop/design/tokens.css'), 'the scan sees the Go test that reads the tokens');
  assert.ok(found.some((f) => f.target === 'docs/design/flows/06-voice.md'), 'the scan sees the strings tests that read the flows');
  assert.ok(found.some((f) => f.target === 'protocol/vectors/envelope.json'), 'the scan sees include_str! of a vector file');
  assert.ok(found.some((f) => f.target === 'docs/deploy/releases/v0.1.0-gpui14.md'), 'the scan sees include_str! of a path under CARGO_MANIFEST_DIR');
  const uncovered = found.filter((f) => !areasFor([f.probe])[f.area]);
  assert.deepEqual(uncovered.map((f) => `${f.file} reads ${f.target}: a change there does not run ${f.area}`), []);
});

// The CLI against a real repository: the path each workflow's changes job takes.
function repo() {
  const dir = mkdtempSync(join(TEST_ROOT, 'dilla-areas-'));
  const git = (...args) => execFileSync('git', ['-c', 'user.email=a@b.c', '-c', 'user.name=t', '-c', 'commit.gpgsign=false', ...args], { cwd: dir, encoding: 'utf8' });
  git('init', '-q');
  mkdirSync(join(dir, 'internal'));
  writeFileSync(join(dir, 'internal', 'a.go'), 'package a\n');
  writeFileSync(join(dir, 'README.md'), 'x\n');
  git('add', '.');
  git('commit', '-q', '-m', 'base');
  return { dir, git, base: git('rev-parse', 'HEAD').trim() };
}

function runCli(dir, env) {
  const out = join(dir, 'github-output');
  writeFileSync(out, '');
  const result = spawnSync('node', [SCRIPT], { cwd: dir, env: { ...process.env, GITHUB_OUTPUT: out, ...env }, encoding: 'utf8' });
  assert.equal(result.status, 0, result.stderr);
  return Object.fromEntries(readFileSync(out, 'utf8').trim().split('\n').map((line) => line.split('=')).filter(([k]) => k !== 'linux_shards').map(([k, v]) => [k, v === 'true']));
}

test('the CLI writes the Linux shards of the desktop workflow as JSON', () => {
  const { dir, git, base } = repo();
  writeFileSync(join(dir, 'internal', 'a.go'), 'package b\n');
  git('commit', '-q', '-a', '-m', 'code');
  const shards = (env) => {
    const out = join(dir, 'github-output');
    writeFileSync(out, '');
    const result = spawnSync('node', [SCRIPT], { cwd: dir, env: { ...process.env, GITHUB_OUTPUT: out, ...env }, encoding: 'utf8' });
    assert.equal(result.status, 0, result.stderr);
    return JSON.parse(readFileSync(out, 'utf8').split('\n').find((line) => line.startsWith('linux_shards=')).slice('linux_shards='.length));
  };
  assert.deepEqual(shards({ EVENT_NAME: 'pull_request', BASE_SHA: base }), ['client']);
  assert.deepEqual(shards({ EVENT_NAME: 'push', BASE_SHA: '' }), ['client', ...BOT_SHARDS, 'desktop', 'media']);
  // A pull request that changes the Bot lists the Bot shard: beside the client shard, and alone when the Bot is all it changes.
  const before = git('rev-parse', 'HEAD').trim();
  mkdirSync(join(dir, 'cmd', 'dillabot'), { recursive: true });
  writeFileSync(join(dir, 'cmd', 'dillabot', 'main.go'), 'package main\n');
  git('add', 'cmd');
  git('commit', '-q', '-m', 'bot');
  assert.deepEqual(shards({ EVENT_NAME: 'pull_request', BASE_SHA: base }), ['client', ...BOT_SHARDS]);
  assert.deepEqual(shards({ EVENT_NAME: 'pull_request', BASE_SHA: before }), BOT_SHARDS);
  // A release run dispatched with bot off still drops it.
  assert.deepEqual(shards({ EVENT_NAME: 'workflow_dispatch', BASE_SHA: '', WITH_BOT: 'false' }), ['client', 'desktop', 'media']);
});

test('the CLI reads the diff against the base: docs-only, then code', () => {
  const { dir, git, base } = repo();
  writeFileSync(join(dir, 'README.md'), 'changed\n');
  mkdirSync(join(dir, 'docs'));
  writeFileSync(join(dir, 'docs', 'a.md'), 'new\n');
  git('add', '.');
  git('commit', '-q', '-m', 'docs');
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: base }), NONE);
  writeFileSync(join(dir, 'internal', 'a.go'), 'package b\n');
  git('commit', '-q', '-a', '-m', 'code');
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: base }), out(['server', 'server-contract']));
});

test('the CLI treats moving code into docs/ as a code change', () => {
  const { dir, git, base } = repo();
  mkdirSync(join(dir, 'docs'));
  git('mv', 'internal/a.go', 'docs/a.go');
  git('commit', '-q', '-m', 'move');
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: base }), out(['server', 'server-contract']));
});

test('the CLI keeps a path with a newline in one piece', () => {
  const { dir, git, base } = repo();
  mkdirSync(join(dir, 'docs'));
  writeFileSync(join(dir, 'docs', 'x\nrun.go'), 'x\n');
  git('add', '.');
  git('commit', '-q', '-m', 'odd name');
  // docs/x\nrun.go is under docs/, so it is docs; split on newlines it would have been the code file run.go.
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: base }), NONE);
});

test('the CLI fails safe: a base commit that is not in the clone, a push, no base', () => {
  const { dir } = repo();
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: '0'.repeat(40) }), ALL);
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: '' }), ALL);
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'push', BASE_SHA: '' }), ALL);
});

test('the profile-text tables are regenerated only when the generator, the tables or the rule change', () => {
  const touching = [
    'scripts/gen-profile-text-tables.mjs', 'internal/auth/profile_tables.go', 'internal/auth/profile_text.go', 'internal/auth/testdata/rgi-zwj-sequences.txt',
  ];
  for (const file of touching) {
    assert.equal(areasFor([file]).text, true, file);
    assert.equal(jobRuns('server', 'server-scripts', areasFor([file])), true, file);
  }
  for (const file of ['internal/api/accounts.go', 'clients/desktop/dilla-desktop/src/app.rs', 'core/dilla-core/src/lib.rs', 'clients/desktop/dilla-media/src/x.rs', 'internal/auth/handle.go']) {
    assert.equal(areasFor([file]).text, false, file);
  }
  assert.equal(areasFor(['README.md', 'docs/user/getting-started.md']).text, false);
  // A change to CI itself, a push and a diff that cannot be computed run the check.
  assert.equal(areasFor(['.github/workflows/server.yml']).text, true);
  assert.equal(areasFor(null).text, true);
});

// A miniature Cargo.lock: dilla-desktop (desktop) and dilla-core (core/) share `serde`; `gpu` only the desktop uses; `ring` only core.
const REGISTRY = 'source = "registry+https://github.com/rust-lang/crates.io-index"';
const lockOf = ({ desktop = '0.2.0', gpu = '1.0.0', core = '0.1.0', ring = '1.0.0', serde = '1.0.0' } = {}) => `# This file is automatically @generated by Cargo.
# It is not intended for manual editing.
version = 4

[[package]]
name = "dilla-core"
version = "${core}"
dependencies = [
 "ring",
 "serde",
]

[[package]]
name = "dilla-desktop"
version = "${desktop}"
dependencies = [
 "dilla-core",
 "gpu",
 "serde",
]

[[package]]
name = "gpu"
version = "${gpu}"
${REGISTRY}
checksum = "aa"

[[package]]
name = "ring"
version = "${ring}"
${REGISTRY}
checksum = "bb"

[[package]]
name = "serde"
version = "${serde}"
${REGISTRY}
checksum = "cc"
`;
const DESKTOP_CRATES = new Set(['dilla-desktop']);
const lockNarrowedBy = (base, head) => areasFor(['Cargo.lock'], { lock: () => lockAreas(base, head, DESKTOP_CRATES) });

test('a Cargo.lock change that only touches desktop-side packages runs the desktop only', () => {
  // dilla-desktop's own version line: a release bump.
  assert.deepEqual(lockNarrowedBy(lockOf(), lockOf({ desktop: '0.2.1' })), out(['desktop', 'lock']));
  // A third-party crate only the desktop pulls in.
  assert.deepEqual(lockNarrowedBy(lockOf(), lockOf({ gpu: '1.1.0' })), out(['desktop', 'lock']));
  const desktopOnly = lockNarrowedBy(lockOf(), lockOf({ desktop: '0.2.1' }));
  assert.deepEqual(ranJobs('server', desktopOnly), ['deny']);
  assert.deepEqual(gpuiLinuxShards('pull_request', desktopOnly), ['client', 'desktop', 'media']);
});

test('a Cargo.lock change to a package core/ builds, or a mix with one, stays shared', () => {
  assert.deepEqual(lockNarrowedBy(lockOf(), lockOf({ core: '0.1.1' })), ALL_SHARED());
  assert.deepEqual(lockNarrowedBy(lockOf(), lockOf({ ring: '1.1.0' })), ALL_SHARED());
  assert.deepEqual(lockNarrowedBy(lockOf(), lockOf({ desktop: '0.2.1', ring: '1.1.0' })), ALL_SHARED());
  // serde is a dependency of both products: the desktop reaches it, but so does core.
  assert.deepEqual(lockNarrowedBy(lockOf(), lockOf({ serde: '1.0.1' })), ALL_SHARED());
});

test('an unparseable or ambiguous Cargo.lock diff stays shared', () => {
  const base = lockOf();
  for (const head of ['', 'not a lock', base.replace('version = 4', 'version = 5'), `${base}\n[metadata]\nx = "y"\n`, base.replace('name = "gpu"\n', ''), base.replace(' "gpu",', ' "missing",'), base]) {
    assert.deepEqual(lockNarrowedBy(base, head), ALL_SHARED(), head.slice(0, 40));
  }
  assert.deepEqual(lockNarrowedBy('', lockOf()), ALL_SHARED());
  // A verdict that throws, and no verdict at all.
  assert.deepEqual(areasFor(['Cargo.lock'], { lock: () => { throw new Error('x'); } }), ALL_SHARED());
  assert.deepEqual(areasFor(['Cargo.lock']), ALL_SHARED());
  // A package no crate depends on is ambiguous.
  assert.deepEqual(lockNarrowedBy(lockOf(), `${lockOf()}\n[[package]]\nname = "orphan"\nversion = "1.0.0"\n${REGISTRY}\n`), ALL_SHARED());
});

test('a narrowed Cargo.lock beside a server file still runs the server', () => {
  const outputs = areasFor(['Cargo.lock', 'internal/api/x.go'], { lock: () => true });
  assert.ok(outputs.server && outputs.desktop && !outputs.shared);
});

test('the CLI narrows Cargo.lock by package against the base', () => {
  const { dir, git, base } = repo();
  mkdirSync(join(dir, 'clients', 'desktop', 'dilla-desktop'), { recursive: true });
  writeFileSync(join(dir, 'clients', 'desktop', 'dilla-desktop', 'Cargo.toml'), '[package]\nname = "dilla-desktop"\nversion = "0.2.0"\n');
  writeFileSync(join(dir, 'Cargo.lock'), lockOf());
  git('add', '.');
  git('commit', '-q', '-m', 'lock');
  const lockBase = git('rev-parse', 'HEAD').trim();
  writeFileSync(join(dir, 'Cargo.lock'), lockOf({ desktop: '0.2.1' }));
  git('commit', '-q', '-a', '-m', 'bump');
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: lockBase }), out(['desktop', 'lock']));
  writeFileSync(join(dir, 'Cargo.lock'), lockOf({ desktop: '0.2.1', ring: '1.1.0' }));
  git('commit', '-q', '-a', '-m', 'ring');
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: lockBase }), out(['server', 'shared', 'desktop', 'lock']));
  // A base without a Cargo.lock cannot be compared: shared, as before.
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: base }), out(['server', 'shared', 'desktop', 'lock']));
});

const sideOf = (lock, desktop = ['dilla-desktop'], other = ['dilla-core']) => ({ lock, manifests: { desktop: new Set(desktop), other: new Set(other) } });
const verdict = (files, base, head) => areasFor(files, { lock: () => lockVerdict({ files, base, head }) });

test('a Cargo.lock narrowing trusts the base revision, not the pull request', () => {
  const files = ['Cargo.lock'];
  const bump = [sideOf(lockOf()), sideOf(lockOf({ desktop: '0.2.1' }))];
  assert.deepEqual(verdict(files, ...bump), out(['desktop', 'lock']));
  // A manifest under clients/desktop/ that claims dilla-core's name: the base's desktop crates are not the PR's.
  const claimed = [sideOf(lockOf()), sideOf(lockOf({ core: '0.1.1' }), ['dilla-desktop', 'dilla-core'])];
  assert.deepEqual(verdict(files, ...claimed), ALL_SHARED());
  assert.deepEqual(verdict([...files, 'clients/desktop/dilla-core/Cargo.toml'], ...claimed), ALL_SHARED());
  // Even when the PR only renames a desktop crate, or edits a desktop manifest, the lock is shared.
  assert.deepEqual(verdict([...files, 'clients/desktop/dilla-desktop/Cargo.toml'], ...bump), out(['server', 'shared', 'desktop', 'lock']));
  // A desktop name that is also a crate outside clients/desktop/, in the base or in the head.
  assert.deepEqual(verdict(files, sideOf(lockOf(), ['dilla-desktop', 'dilla-core']), sideOf(lockOf({ core: '0.1.1' }), ['dilla-desktop', 'dilla-core'])), ALL_SHARED());
  assert.deepEqual(verdict(files, sideOf(lockOf()), sideOf(lockOf({ desktop: '0.2.1' }), ['dilla-desktop'], ['dilla-desktop'])), ALL_SHARED());
});

test('the manifests of a revision split into desktop crates and the rest', () => {
  const texts = { 'clients/desktop/a/Cargo.toml': '[package]\nname = "a"\n', 'core/b/Cargo.toml': '[package]\nname = "b"\n', 'Cargo.toml': '[workspace]\nmembers = []\n', 'core/b/src/lib.rs': '' };
  const names = manifestNames(Object.keys(texts), (path) => texts[path]);
  assert.deepEqual([[...names.desktop], [...names.other]], [['a'], ['b']]);
});

test('the CLI ignores a pull request that renames a desktop crate to a core name', () => {
  const { dir, git } = repo();
  mkdirSync(join(dir, 'clients', 'desktop', 'dilla-desktop'), { recursive: true });
  writeFileSync(join(dir, 'clients', 'desktop', 'dilla-desktop', 'Cargo.toml'), '[package]\nname = "dilla-desktop"\nversion = "0.2.0"\n');
  mkdirSync(join(dir, 'core', 'dilla-core'), { recursive: true });
  writeFileSync(join(dir, 'core', 'dilla-core', 'Cargo.toml'), '[package]\nname = "dilla-core"\nversion = "0.1.0"\n');
  writeFileSync(join(dir, 'Cargo.lock'), lockOf());
  git('add', '.');
  git('commit', '-q', '-m', 'lock');
  const lockBase = git('rev-parse', 'HEAD').trim();
  // The same core change, narrowed or not by which crate the desktop manifest names.
  writeFileSync(join(dir, 'Cargo.lock'), lockOf({ core: '0.1.1' }));
  writeFileSync(join(dir, 'clients', 'desktop', 'dilla-desktop', 'Cargo.toml'), '[package]\nname = "dilla-core"\nversion = "0.2.0"\n');
  git('commit', '-q', '-a', '-m', 'claim');
  assert.deepEqual(runCli(dir, { EVENT_NAME: 'pull_request', BASE_SHA: lockBase }), out(['server', 'shared', 'desktop', 'lock']));
});

test('a Cargo.lock layout the parser does not fully read stays shared', () => {
  const base = lockOf();
  const gpu = lockOf({ gpu: '1.1.0' });
  assert.deepEqual(lockNarrowedBy(base, gpu), out(['desktop', 'lock']));
  // An indented table header after a desktop-only package is not an edit of that package.
  assert.deepEqual(lockNarrowedBy(base, `${gpu}\n [metadata]\nx = "y"\n`), ALL_SHARED());
  assert.deepEqual(lockNarrowedBy(base, `${gpu}\n\t[[patch.unused]]\n`), ALL_SHARED());
  // An unchanged dilla-core declaring its dependencies on one line: it reaches gpu, which the desktop also uses.
  const inline = (text) => text.replace('dependencies = [\n "ring",\n "serde",\n]', 'dependencies = ["gpu", "ring", "serde"]');
  assert.notEqual(inline(base), base);
  assert.deepEqual(lockNarrowedBy(inline(base), inline(gpu)), ALL_SHARED());
  // A field the parser does not know.
  assert.deepEqual(lockNarrowedBy(base, gpu.replace('checksum = "aa"', 'checksum = "aa"\nunknown = "x"')), ALL_SHARED());
});

test('every Cargo.lock change runs cargo deny, narrowed to the desktop or not', () => {
  const narrowed = lockNarrowedBy(lockOf(), lockOf({ desktop: '0.2.1' }));
  assert.ok(jobRuns('server', 'deny', narrowed));
  assert.equal(narrowed.shared, false);
  assert.deepEqual(ranJobs('server', narrowed), ['deny']);
  // Without the lock, a desktop-only change does not run deny.
  assert.equal(jobRuns('server', 'deny', areasFor(['clients/desktop/dilla-desktop/src/app.rs'])), false);
});
