import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createECDH } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { judge, schedule } from './run-e.mjs';

// 100 pushes, a minute apart, sent in the order of their index. `late(i)` answers the delay in ms, or null: never came.
const run = late => Array.from({ length: 100 }, (_, i) => {
  const ms = late(i);
  return { i, sentAt: i * 60_000, arrivedAt: ms === null ? null : i * 60_000 + ms };
});
const readAt = 200 * 60_000;

test('the_schedule_has_100_pushes_in_three_hours_and_5_to_show', () => {
  const plan = schedule('100x3h', 5);
  assert.equal(plan.length, 100);
  assert.ok(plan.every((p, n) => p.at >= 0 && p.at < 10_800_000 && (n === 0 || p.at > plan[n - 1].at)));
  assert.equal(plan.filter(p => p.show).length, 5);
  // With 90 to show no seed can miss the first ten by luck.
  for (const p of [plan, schedule('100x3h', 90)]) assert.ok(p.slice(0, 10).every(one => !one.show), 'one of the first ten is to show');
  assert.deepEqual(schedule('100x3h', 5), plan, 'the seed is not fixed');
});

test('a_push_that_never_came_counts_as_late', () => {
  const { e1 } = judge(run(i => (i < 3 ? null : i < 5 ? 60_001 : i === 5 ? 60_000 : 900)), readAt);
  assert.equal(e1, 95);
  // Also when the log is read a second after the last push was sent.
  assert.equal(judge(run(i => (i === 99 ? null : 900)), 99 * 60_000 + 1_000).e1, 99);
  // Among the last twenty it counts with the time it has been missing for, so losing pushes never makes a median better.
  const { last } = judge(run(i => (i >= 85 ? null : 900)), readAt);
  assert.ok(last > 60_000);
});

test('the_verdict_reads_first_and_last_twenty_by_send_order', () => {
  // The middle is slow and must not count; the pushes are given in another order than they were sent in.
  const pushes = run(i => (i < 20 ? 6_000 : i >= 80 ? 15_000 : 50_000)).reverse();
  const { first, last, e2 } = judge(pushes, readAt);
  assert.deepEqual([first, last, e2], [6_000, 15_000, 2.5]);
});

test('two_medians_under_five_seconds_give_1', () => {
  assert.equal(judge(run(i => (i < 20 ? 300 : 4_900)), readAt).e2, 1);
  assert.equal(judge(run(i => (i < 20 ? 1_000 : 5_000)), readAt).e2, 5);
});

test('nothing_arrived_leaves_no_e2', () => {
  const { e1, e2 } = judge(run(() => null), readAt);
  assert.deepEqual([e1, e2], [0, null]);
  // The same when the first twenty are mostly lost and the last are slow: there is nothing to compare with.
  assert.equal(judge(run(i => (i < 11 ? null : i < 80 ? 900 : 1_800_000)), readAt).e2, null);
});

test('a_run_stopped_after_45_of_100_gives_no_verdict', () => {
  const { e1, e2 } = judge(run(() => 200).slice(0, 45), readAt, 100);
  assert.deepEqual([e1, e2], [null, null]);
});

test('the_last_twenty_mostly_lost_is_no_go', () => {
  const pushes = run(i => (i >= 89 ? null : 900));
  const { e1, e2, e2AtLeast } = judge(pushes, readAt, 100);
  assert.deepEqual([e1, e2], [89, Infinity]);
  assert.ok(Number.isFinite(e2AtLeast) && e2AtLeast > 2, 'the row needs a number that is NO-GO');
  // Read a second after the last push, how late the lost ones are is not known yet: no number that would read as GO.
  assert.equal(judge(pushes.map(p => ({ ...p, sentAt: 0, arrivedAt: p.arrivedAt === null ? null : 900 })), 1_000, 100).e2AtLeast, null);
});

test('a_run_where_all_arrived_is_judged', () => {
  const { e1, first, last, e2 } = judge(run(() => 200), readAt, 100);
  assert.deepEqual([e1, first, last, e2], [100, 200, 200, 1]);
});

// The runner as a command. `adb` is a script that runs what it is given in a folder instead of on a phone, and `fetch` is
// replaced, so nothing leaves this computer. `answers` is what the push service says, one status after the other.
const HERE = fileURLToPath(new URL('.', import.meta.url));
const FAKE_ADB = `#!/usr/bin/env bash
shift 2 # -s <serial>
[ "$1" != get-state ] || { echo device; exit; }
how=$1; shift
cmd=$(printf '%s' "$*" | sed "s#/sdcard/Android/data/m0.spike.push/files#$FAKE_PHONE#g")
case "$cmd" in "am start"*) cp "$FAKE_PHONE/given.json" "$FAKE_PHONE/address.json"; exit ;; esac
bash -c "$cmd"; code=$?
[ "$how" = shell ] && exit $code
exit 0 # exec-out drops it
`;
const FAKE_FETCH = `import { appendFileSync } from 'node:fs';
const answers = process.env.FAKE_ANSWERS.split(',').map(Number);
globalThis.fetch = async (url, { headers }) => {
  appendFileSync(process.env.FAKE_PHONE + '/asked', headers.urgency + '\\n');
  return { status: answers.length > 1 ? answers.shift() : answers[0] };
};
`;
function bench(t, { address, sends, log, answers = '201' } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'run-e-test-'));
  t.after(() => rmSync(root, { recursive: true }));
  for (const dir of ['bin', 'phone', 'state']) mkdirSync(join(root, dir));
  writeFileSync(join(root, 'bin/adb'), FAKE_ADB, { mode: 0o755 });
  writeFileSync(join(root, 'fetch.mjs'), FAKE_FETCH);
  if (address) writeFileSync(join(root, 'state/e-address.json'), JSON.stringify(address));
  if (sends) writeFileSync(join(root, 'state/e-sends.json'), JSON.stringify(sends));
  if (log !== undefined) writeFileSync(join(root, 'phone/arrivals.csv'), log);
  return {
    root,
    file: name => readFileSync(join(root, name), 'utf8'),
    command(...args) {
      const done = spawnSync(process.execPath, ['--import', join(root, 'fetch.mjs'), join(HERE, 'run-e.mjs'), ...args], {
        encoding: 'utf8', timeout: 8_000,
        env: { ...process.env, PATH: join(root, 'bin') + delimiter + process.env.PATH, M0_OUT: root, FAKE_PHONE: join(root, 'phone'), FAKE_ANSWERS: answers },
      });
      return { code: done.status, out: done.stdout, err: done.stderr };
    },
  };
}
const phoneKey = createECDH('prime256v1').generateKeys('base64url');
const address = { endpoint: 'https://fcm.googleapis.com/fcm/send/nobody', p256dh: phoneKey, auth: 'AAAAAAAAAAAAAAAAAAAAAA' };
// A run of 100 that all came after 200 ms, then a run of one call, on a phone whose clock is this computer's.
function twoRuns() {
  const from = Date.now() - 4 * 3_600_000;
  const one = (i, n, kind, sentAt) => ({ i, run: n, sentAt, kind, show: false, status: 201 });
  const pushes = [...Array.from({ length: 100 }, (_, i) => one(i, 1, 'push', from + 1_000 + i * 60_000)), one(100, 2, 'call', from + 3 * 3_600_000)];
  return {
    sends: {
      runs: [{ run: 1, plan: '100x3h', planned: 100, urgency: 'high' }, { run: 2, plan: '1x1m', planned: 1, urgency: 'high' }],
      pushes, clocks: [{ at: from, offset: 0, way: 1 }],
    },
    log: pushes.map(p => `${p.i},${p.sentAt + 200},true,10,${p.kind}\n`).join('') + `100,${from + 3 * 3_600_000 + 210},true,10,call-started\n`,
  };
}

test('every_run_since_the_registration_can_be_read', t => {
  const { command } = bench(t, twoRuns());
  const first = command('--read', '--run', '1');
  assert.equal(first.code, 0, first.err);
  const [one, ...none] = JSON.parse(first.out);
  assert.deepEqual([one.run, one.planned, one.e1, one.e2, none.length], [1, 100, 100, 1, 0]);
  const all = JSON.parse(command('--read').out);
  assert.deepEqual(all.map(r => [r.run, r.sent, r.what_android_said]), [[1, 100, []], [2, 1, ['call-started']]]);
  assert.equal(command('--read', '--run', '3').code, 1);
});

test('a_run_whose_clocks_were_never_compared_before_it_gives_no_verdict', t => {
  const { sends, log } = twoRuns();
  sends.clocks = [];
  const { out, code } = bench(t, { sends, log }).command('--read', '--run', '1');
  assert.equal(code, 0);
  const [{ e1, e2 }] = JSON.parse(out);
  assert.deepEqual([e1, e2], [null, null]);
});

test('registering_compares_the_clocks', t => {
  const b = bench(t);
  writeFileSync(join(b.root, 'phone/given.json'), JSON.stringify(address));
  assert.equal(b.command('--register').code, 0);
  const { clocks } = JSON.parse(b.file('state/e-sends.json'));
  assert.equal(clocks.length, 1);
  assert.ok(Math.abs(clocks[0].offset) < 1_000 && Math.abs(clocks[0].at - Date.now()) < 60_000);
});

test('a_log_that_cannot_be_read_is_an_error_and_not_nothing_arrived', t => {
  const { code, out, err } = bench(t, { sends: twoRuns().sends }).command('--read');
  assert.deepEqual([code, out], [1, '']);
  assert.match(err, /log cannot be read/);
});

test('a_fault_of_our_own_stops_the_run_at_once_with_the_code', t => {
  for (const answers of ['400', '401', '403', '413']) {
    const { code, out, err } = bench(t, { address, answers }).command('--plan', '100x1m');
    assert.equal(code, 1);
    assert.equal(out.trim().split('\n').length, 1);
    assert.match(err, new RegExp(answers));
  }
  // An address our sender cannot use is a fault of ours too, and no answer of the service.
  const { code, out } = bench(t, { address: { ...address, p256dh: 'AAAA' } }).command('--plan', '100x1m');
  assert.equal(code, 1);
  assert.ok(out.trim().split('\n').length <= 1);
});

test('what_the_phone_or_the_service_does_wrong_does_not_stop_the_run', t => {
  const b = bench(t, { address, answers: '404,410,429,503,201' });
  assert.equal(b.command('--plan', '100x1m').code, null, 'it ended before the test did');
  const { pushes } = JSON.parse(b.file('state/e-sends.json'));
  assert.deepEqual(pushes.slice(0, 5).map(p => p.status), [404, 410, 429, 503, 201]);
});

test('normal_urgency_is_sent_and_kept_with_the_run_and_a_call_stays_high', t => {
  const b = bench(t, { address, answers: '400' });
  b.command('--plan', '100x1m', '--urgency', 'normal');
  assert.equal(b.file('phone/asked'), 'normal\n');
  assert.equal(JSON.parse(b.file('state/e-sends.json')).runs[0].urgency, 'normal');
  assert.deepEqual(schedule('3x1m', 0, true, 'normal').map(p => p.urgency), ['normal', 'normal', 'high']);
  assert.equal(b.command('--plan', '1x1m', '--urgency', 'slow').code, 2);
});

test('no_output_names_a_path', t => {
  const b = bench(t);
  for (const args of [['--plan', '100x1m'], ['--read'], ['--read', '--run', '1']]) {
    const { code, out, err } = b.command(...args);
    assert.equal(code, 1);
    assert.ok(!(out + err).includes(b.root), args.join(' '));
    assert.match(err, /not registered yet|nothing was sent/);
  }
});
