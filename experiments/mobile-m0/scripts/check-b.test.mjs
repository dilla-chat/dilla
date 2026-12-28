// The control runs of spike (b): check-b.mjs passes the true client and none of the wrong ones in check-b.cheat.mjs.
// They need the test host and a release m0-peer (source env.sh; m0cargo build -p m0-peer --release), and take about six minutes.
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { ways } from './check-b.cheat.mjs';
import * as checkB from './check-b.mjs';
import { record } from './record.mjs';

const { Failed, staleness } = checkB;
const check = fileURLToPath(new URL('check-b.mjs', import.meta.url));
const { M0_OUT, CARGO_TARGET_DIR } = process.env;
const built = M0_OUT && CARGO_TARGET_DIR && existsSync(join(CARGO_TARGET_DIR, 'release/m0-peer'));
const live = { skip: built ? false : 'needs env.sh and a release m0-peer', concurrency: 4 };

// Runs the check, and takes away the folders it kept.
async function run(...args) {
  const { code, out } = await new Promise(done => {
    execFile(process.execPath, [check, '--port', '0', '--offline-seconds', '1', ...args], { timeout: 400_000 },
      (e, stdout, stderr) => done({ code: e ? e.code : 0, out: stdout + stderr }));
  });
  const state = join(M0_OUT, 'state');
  const file = /state\/(check-b-\w+\.measurement\.json)/.exec(out)?.[1];
  const measurement = file && JSON.parse(readFileSync(join(state, file), 'utf8'));
  if (file) rmSync(join(state, file));
  const kept = /\$M0_OUT\/state\/(check-b-\w+) and (check-b-client-\w+)/.exec(out);
  for (const dir of kept?.slice(1) ?? []) rmSync(join(state, dir), { recursive: true });
  return { code, out, measurement };
}

// The step that must catch each way, and what it says.
const caught = {
  drops: [5, /missing 1,/],
  doubles: [5, /doubled 1,/],
  swaps: [5, /out of order 1,/],
  invents: [5, /unknown 1\b/],
  'double-sends': [3, /the desktop holds 1 message more than were sent/],
  forgets: [4, /does not show the messages from before/],
  silent: [3, /E_NO_ANSWER/],
  'dies-online': [5, /E_ENDED/],
  'ignores-offline': [4, /the server still sees the client connected/],
  withholds: [4, /the server still sees the client connected/],
  late: [5, /missing \d+,/],
  'ignores-edits': [5, /missing 0,.*stale 2,/],
  'ignores-deletes': [5, /missing 0,.*stale 1,/],
  'loses-removed': [5, /missing 1, gone 1,/],
  'host-deletes': [5, /missing 1, gone 1,/],
  refetches: [6, /the store holds another ledger/],
  survives: [6, /the server still sees the client connected/],
  'survives-holding': [6, /the server still sees the client connected/],
};

test('every_way_of_cheating_has_its_test', () => {
  assert.deepEqual(Object.keys(caught).sort(), Object.keys(ways).sort());
});

test('a_wrong_client_fails', live, async t => {
  await Promise.all(Object.entries(caught).map(([way, [step, why]]) => t.test(`${way}: ${ways[way]}`, async () => {
    const { out, code, measurement } = await run('--client', `cheat:${way}`);
    const line = out.split('\n').find(l => l.includes('FAILED')) ?? out;
    assert.ok(line.startsWith(`${step} FAILED`), line);
    assert.match(line, why);
    assert.equal(code, 3);
    assert.equal(measurement.measured, 6 - (step - 1));
    assert.equal(measurement.id, null);
  })));
});

test('a_short_run_gives_no_number', live, async () => {
  const { out, code, measurement } = await run('--client', 'peer');
  assert.match(out, /6 of 6 steps passed/);
  assert.doesNotMatch(out, /the number is/);
  assert.match(out, /NOT THE CHECK/);
  assert.equal(code, 3);
  assert.ok(measurement.offline_seconds >= 1 && measurement.offline_seconds < 600);
});

test('a_kill_at_a_random_moment_loses_nothing', live, async () => {
  const { out } = await run('--client', 'peer', '--kill-at-random');
  assert.match(out, /the store then held \d+ of 46/);
  assert.match(out, /6 of 6 steps passed/);
});

test('a_client_elsewhere_is_ended_by_its_own_kill', live, async () => {
  assert.match((await run('--client', 'cheat:elsewhere')).out, /6 of 6 steps passed/);
});

test('a_kill_that_does_not_work_says_nothing_about_the_client', live, async t => {
  await Promise.all(['kill-hangs', 'kill-fails'].map(way => t.test(way, async () => {
    const { out, code, measurement } = await run('--client', `cheat:${way}`);
    assert.doesNotMatch(out, /FAILED/);
    assert.match(out, /no number: the client's kill command/);
    assert.equal(measurement, undefined);
    assert.equal(code, 4);
  })));
});

test('a_failure_after_the_offline_time_carries_its_seconds', live, async () => {
  const { measurement } = await run('--client', 'cheat:forgets');
  assert.ok(measurement.offline_seconds >= 1, `offline_seconds is ${measurement.offline_seconds}`);
  const b3 = { ...measurement, id: 'b3', device: 'linux', model: 'm', system: 's', simulator: false, build: 'release', app_build: 'a' };
  assert.throws(() => record(b3), /offline/);
  assert.match(record({ ...b3, offline_seconds: 600 }).row, /\| 3 count \| 1 \| NO-GO \|$/);
});

test('a_client_elsewhere_without_its_own_kill_is_refused_at_start', live, async () => {
  for (const way of ['undeclared', 'without-alive']) {
    const { code, out } = await run('--client', `cheat:${way}`);
    assert.doesNotMatch(out, /passed/, way);
    assert.match(out, /needs both `kill` and `alive`/);
    assert.equal(code, 2);
  }
});

test('a_wait_never_ends_early', async () => {
  const early = await Promise.all(Array.from({ length: 2_000 }, async (_, i) => {
    const at = performance.now() + 1 + i / 97;
    await checkB.sleepUntil(at);
    return performance.now() < at;
  }));
  assert.equal(early.filter(Boolean).length, 0);
});

// Podman may take long to delete a container whose client is gone.
test('a_container_that_does_not_run_is_no_client', live, async () => {
  const name = `m0-check-b-${process.pid}`;
  const podman = (...args) => promisify(execFile)('podman', args);
  const root = mkdtempSync(join(M0_OUT, 'state', 'rootfs-'));
  try {
    await podman('create', '--name', name, '--rootfs', root, 'true');
    assert.equal(await checkB.runs(name), false);
  } finally {
    await podman('rm', name);
    rmSync(root, { recursive: true });
  }
});

test('failed_looks_are_shown_and_only_few_may_be', () => {
  const good = { samples: 544, seen: 0, failed: 0, gap_ms: 1_200 };
  assert.match(checkB.looked(good), /none of 544 looks, 0 more failed/);
  assert.match(checkB.looked({ ...good, samples: 534, failed: 10 }), /none of 534 looks, 10 more failed/);
  assert.throws(() => checkB.looked({ ...good, samples: 532, failed: 12 }), /12 of 544 looks failed/);
  assert.throws(() => checkB.looked({ ...good, gap_ms: 11_000 }), /11 s without a look/);
  assert.throws(() => checkB.looked({ samples: 0, seen: 0, failed: 0, gap_ms: 500 }), /no look/);
  assert.throws(() => checkB.looked({ ...good, seen: 1 }), Failed);
});

test('a_person_typing_enter_is_not_a_measurement', live, async () => {
  const child = execFile(process.execPath, [check, '--port', '0', '--offline-seconds', '1', '--client', 'manual']);
  let out = '';
  child.stdout.on('data', d => { out += d; });
  const enter = setInterval(() => child.stdin.write('\n'), 200);
  child.stdin.on('error', () => {});
  const code = await new Promise(done => child.once('exit', done));
  clearInterval(enter);
  for (const [, dir] of out.matchAll(/state\/(check-b-[\w-]+(?:\.measurement\.json)?)(?=$|\s)/gm)) rmSync(join(M0_OUT, 'state', dir), { recursive: true, force: true });
  for (const [, dir] of out.matchAll(/ and (check-b-client-\w+)/g)) rmSync(join(M0_OUT, 'state', dir), { recursive: true, force: true });
  assert.equal(code, 3);
  assert.match(out, /1 FAILED .*the server does not see the client connected/);
});

// A person with a phone, scripted: the prompts are followed with a true client as the app, which writes the ledger file.
// `twice` presses online again after 4 s, and `counts` is the press the app writes down, the first or the last.
async function person({ twice = false, counts = 'first' } = {}) {
  const check1 = execFile(process.execPath, [check, '--port', '0', '--offline-seconds', '1', '--client', 'manual']);
  let folder;
  let out = '';
  let app;
  let started;
  let onlineAt;
  let answered = () => {};
  const start = () => {
    started = Date.now();
    app = execFile(join(CARGO_TARGET_DIR, 'release/m0-peer'), ['client', '--secrets', join(folder, 'phone.json'), '--data', join(folder, 'data')]);
    createInterface({ input: app.stdout }).on('line', line => answered(JSON.parse(line)));
  };
  const press = request => new Promise(done => {
    answered = done;
    app.stdin.write(`${JSON.stringify(request)}\n`);
  });
  const does = [
    [/^>> Sign in/, async () => { start(); await press({ op: 'sign_in' }); onlineAt = Date.now(); }],
    [/^>> Press send (\d+)/, n => press({ op: 'send', n: Number(n) })],
    [/^>> Press offline/, () => press({ op: 'offline' })],
    [/^>> Press online/, async () => {
      onlineAt = Date.now();
      await press({ op: 'online' });
      if (!twice) return;
      await new Promise(done => setTimeout(done, 4_000));
      if (counts === 'last') onlineAt = Date.now();
      await press({ op: 'online' });
    }],
    [/^>> Kill the app/, async () => { app.kill('SIGKILL'); }],
    [/ now start the app again/i, async () => start()],
    [/^>> (?:Press ledger|That is not)/, async () => {
      const { entries } = await press({ op: 'ledger' });
      writeFileSync(join(folder, 'client-ledger.json'), JSON.stringify({
        entries, servers: 1, channels: 1, started_at: started, online_at: onlineAt, ledger_at: Date.now(),
        app: { model: 'scripted', system: 'test', build: 'debug', app_build: 'test', simulator: true },
      }));
    }],
  ];
  let before = Promise.resolve();
  createInterface({ input: check1.stdout }).on('line', line => {
    out += `${line}\n`;
    folder ??= /state\/(check-b-client-\w+)\/phone/.test(line) ? join(M0_OUT, 'state', /state\/(check-b-client-\w+)/.exec(line)[1]) : undefined;
    before = before.then(async () => {
      for (const [prompt, act] of does) {
        const match = prompt.exec(line);
        if (!match) continue;
        await act(match[1]);
        if (line.startsWith('>>')) check1.stdin.write('\n');
      }
    });
  });
  await new Promise(done => check1.once('exit', done));
  app?.kill('SIGKILL');
  for (const [, name] of out.matchAll(/(check-b-(?:client-)?\w+(?:\.measurement\.json)?)/g)) rmSync(join(M0_OUT, 'state', name), { recursive: true, force: true });
  return out;
}

test('a_person_following_the_prompts_passes', live, async () => {
  assert.match(await person(), /6 of 6 steps passed/);
  assert.match(await person({ twice: true }), /6 of 6 steps passed/);
});

test('a_second_press_of_online_does_not_restart_the_60_s', live, async () => {
  const out = await person({ twice: true, counts: 'last' });
  assert.match(out, /5 FAILED .*later than the server first saw/, out.split('\n').filter(l => /^\d/.test(l)).join('\n'));
});

const T = 1_700_000_000_000;
const asked = { asked: T, onlineAsked: T - 30_000, startAsked: null, lastAt: T - 90_000, inTime: true, seenAt: T - 24_500, now: T + 10_000 };
const file = { started_at: T - 900_000, online_at: T - 25_000, ledger_at: T + 5_000 };

test('a_fresh_ledger_file_is_taken', () => {
  assert.equal(staleness(file, asked), null);
});

test('a_stale_ledger_file_is_refused', () => {
  assert.match(staleness({ entries: [] }, asked), /no times/);
  assert.match(staleness({ ...file, ledger_at: T - 20_000 }, asked), /old one/);
  assert.match(staleness(file, { ...asked, lastAt: file.ledger_at }), /old one/);
  assert.match(staleness({ ...file, ledger_at: T + 60_000 }, asked), /ahead/);
  assert.match(staleness({ ...file, online_at: T - 700_000 }, asked), /not pressed again/);
  assert.match(staleness(file, { ...asked, startAsked: T - 60_000 }), /not started again/);
  assert.match(staleness({ ...file, online_at: T + 6_000 }, asked), /contradict/);
});

test('a_ledger_made_over_60_s_after_online_fails_the_client', () => {
  const late = { ...file, online_at: T - 29_000, ledger_at: T + 32_000 };
  assert.throws(() => staleness(late, { ...asked, seenAt: T - 28_500, now: T + 40_000 }), Failed);
  assert.equal(staleness(late, { ...asked, now: T + 40_000, inTime: false }), null);
});

test('the_first_press_and_the_first_sighting_start_the_60_s', () => {
  const at = (online, seenAt, ledger) => staleness({ ...file, online_at: T + online, ledger_at: T + ledger }, { ...asked, seenAt: seenAt === null ? null : T + seenAt, now: T + 70_000 });
  // They agree: the later one counts, here the server's.
  assert.equal(at(0, 1_500, 61_000), null);
  assert.throws(() => at(0, 1_500, 62_000), /62 s|61 s/);
  // The phone took 20 s to connect: the press counts.
  assert.throws(() => at(0, 20_000, 61_000), /61 s/);
  // Pressed again.
  assert.throws(() => at(4_000, 500, 30_000), /later than the server first saw/);
  assert.match(at(0, null, 30_000), /not seen/);
});
