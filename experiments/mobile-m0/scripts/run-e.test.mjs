import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createECDH } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { record } from './record.mjs';
import * as runE from './run-e.mjs';

const { judge, schedule } = runE;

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
  // Among the last twenty it counts as endlessly late, so losing pushes never makes a median better.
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
case "$cmd" in
  "am start"*) cp "$FAKE_PHONE/given.json" "$FAKE_PHONE/address.json"; printf '%s' "$cmd" >"$FAKE_PHONE/started"; exit ;;
  *getprop*) cat "$FAKE_PHONE/facts"; exit ;;
  "dumpsys package"*) cat "$FAKE_PHONE/package"; exit ;;
  "dumpsys notification"*) cat "$FAKE_PHONE/notification"; exit ;;
esac
bash -c "$cmd"; code=$?
[ "$how" = shell ] && exit $code
exit 0 # exec-out drops it
`;
const FAKE_FETCH = `import { appendFileSync } from 'node:fs';
const answers = process.env.FAKE_ANSWERS.split(',').map(Number);
globalThis.fetch = async (url, { headers }) => {
  appendFileSync(process.env.FAKE_PHONE + '/asked', headers.urgency + '\\n');
  const status = answers.length > 1 ? answers.shift() : answers[0];
  if (!status) throw new TypeError('offline');
  return { status };
};
`;
const ALLOWED = `  android.permission.POST_NOTIFICATIONS: granted=true, flags=[ USER_SET]
  android.permission.RECORD_AUDIO: granted=true, flags=[ USER_SET]
`;
function bench(t, { address, sends = { registration: 7, runs: [], pushes: [], clocks: [] }, log, answers = '201', allowed = ALLOWED, notifications = 'DEFAULT' } = {}) {
  const root = mkdtempSync(join(tmpdir(), 'run-e-test-'));
  t.after(() => rmSync(root, { recursive: true }));
  for (const dir of ['bin', 'phone', 'state']) mkdirSync(join(root, dir));
  writeFileSync(join(root, 'bin/adb'), FAKE_ADB, { mode: 0o755 });
  writeFileSync(join(root, 'fetch.mjs'), FAKE_FETCH);
  writeFileSync(join(root, 'phone/package'), allowed);
  writeFileSync(join(root, 'phone/notification'), `  AppSettings: m0.spike.push (10211) importance=${notifications} userSet=false\n`);
  writeFileSync(join(root, 'phone/facts'), 'Maker\nPhone 1\n15\n35\narm64-v8a\n\n0123456789abcdef\n0\n');
  writeFileSync(join(root, 'phone/given.json'), JSON.stringify(given));
  if (address) writeFileSync(join(root, 'state/e-address.json'), JSON.stringify(address));
  writeFileSync(join(root, 'state/e-sends.json'), JSON.stringify(sends));
  if (log !== undefined) writeFileSync(join(root, 'phone/arrivals.csv'), log);
  return {
    root,
    file: name => readFileSync(join(root, name), 'utf8'),
    command(...args) {
      const done = spawnSync(process.execPath, ['--import', join(root, 'fetch.mjs'), join(HERE, 'run-e.mjs'), ...args], {
        encoding: 'utf8', timeout: 8_000,
        env: { ...process.env, PATH: join(root, 'bin') + delimiter + process.env.PATH, M0_OUT: root, M0_SERIAL: 'phone', FAKE_PHONE: join(root, 'phone'), FAKE_ANSWERS: answers },
      });
      return { code: done.status, out: done.stdout, err: done.stderr };
    },
  };
}
const phoneKey = createECDH('prime256v1').generateKeys('base64url');
const given = { endpoint: 'https://fcm.googleapis.com/fcm/send/nobody', p256dh: phoneKey, auth: 'AAAAAAAAAAAAAAAAAAAAAA' };
const address = given;
// A run of 100 that all came after 200 ms, then a run of one call, on a phone whose clock is this computer's.
// `change` may alter a push and answer a log line of its own, or null for none.
function twoRuns(change = () => undefined) {
  const from = Date.now() - 4 * 3_600_000;
  const one = (i, n, kind, sentAt) => ({ i, run: n, sentAt, kind, show: false, status: 201 });
  const pushes = [...Array.from({ length: 100 }, (_, i) => one(i, 1, 'push', from + 1_000 + i * 60_000)), one(100, 2, 'call', from + 3 * 3_600_000)];
  return {
    sends: {
      registration: 7,
      runs: [{ run: 1, plan: '100x3h', planned: 100, urgency: 'high' }, { run: 2, plan: '1x1m', planned: 1, urgency: 'high' }],
      pushes, clocks: [{ at: from, offset: 0, way: 1 }],
    },
    log: pushes.map(p => {
      const line = change(p);
      return line === undefined ? `7,${p.i},${p.sentAt + 200},true,10,${p.kind}\n` : line ?? '';
    }).join('') + `7,100,${from + 3 * 3_600_000 + 210},true,10,call-started\n`,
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

test('too_many_and_a_fault_of_the_service_do_not_stop_the_run', t => {
  const b = bench(t, { address, answers: '429,503,0,201' });
  assert.equal(b.command('--plan', '100x1m').code, null, 'it ended before the test did');
  const { pushes } = JSON.parse(b.file('state/e-sends.json'));
  assert.deepEqual(pushes.slice(0, 4).map(p => p.status), [429, 503, null, 201]);
});

test('an_address_that_is_gone_stops_the_run_at_once', t => {
  for (const answers of ['404', '410']) { // the first push already, as in a run where all are answered so
    const b = bench(t, { address, answers });
    const { code, err } = b.command('--plan', '100x1m');
    assert.equal(code, 1);
    assert.match(err, new RegExp(`address is gone.*${answers}`));
    assert.equal(JSON.parse(b.file('state/e-sends.json')).pushes.length, 1);
  }
});

test('an_address_gone_from_push_50_on_gives_no_verdict', t => {
  const { sends, log } = twoRuns(p => { if (p.i === 50) { p.status = 404; return null; } return undefined; });
  sends.pushes = sends.pushes.slice(0, 51);
  sends.runs = sends.runs.slice(0, 1);
  const [{ e1, e2, why }] = JSON.parse(bench(t, { sends, log }).command('--read').out);
  assert.deepEqual([e1, e2], ['no verdict, 50 of 100 accepted; the criterion wants 100', null]);
  assert.match(why, /stopped after 51 of 100/);
});

test('ten_pushes_our_side_could_not_send_give_no_verdict', t => {
  const { sends, log } = twoRuns(p => { if (p.i >= 45 && p.i < 55) { p.status = null; return null; } return undefined; });
  const [one] = JSON.parse(bench(t, { sends, log }).command('--read', '--run', '1').out);
  assert.deepEqual([one.e1, one.e2, one.not_accepted], ['no verdict, 90 of 100 accepted; the criterion wants 100', null, 10]);
  assert.match(one.why, /the sender could not send/);
});

// A run of 100 whose pushes at these indexes the service never took, as `--read` reports it, and the rows record.mjs makes.
function unaccepted(t, ...indexes) {
  const { sends, log } = twoRuns(p => { if (p.run === 1 && indexes.includes(p.i)) { p.status = 503; return null; } return undefined; });
  const b = bench(t, { sends, log });
  const { out, err } = b.command('--read', '--run', '1');
  const [one] = JSON.parse(out || assert.fail(err));
  const written = id => JSON.parse(b.file(`state/e-run1.${id}.json`));
  return { one, written, row: id => record(written(id)).row };
}

test('an_unaccepted_push_in_the_middle_leaves_no_e1_and_an_e2', t => {
  const { one, written, row } = unaccepted(t, 20, 50, 79);
  assert.equal(one.e1, 'no verdict, 97 of 100 accepted; the criterion wants 100');
  assert.deepEqual([one.e2, one.accepted, one.not_accepted], [1, 97, 3]);
  assert.deepEqual([written('e1').measured, written('e1').n], [null, 97]);
  assert.equal(row('e1'), '| e1 | – | – | – count | 0 | NOT MEASURED |');
  assert.equal(row('e2'), '| e2 | android-phone | release | 1 ratio | 97 | GO |');
  // Five in the middle are still few enough, six are not.
  const missing = n => judge(run(() => 200).map(p => (p.i >= 40 && p.i < 40 + n ? { ...p, accepted: false, arrivedAt: null } : p)), readAt);
  assert.deepEqual([missing(5).e2, missing(6).e2], [1, null]);
});

test('one_unaccepted_push_among_the_first_or_last_twenty_leaves_no_e2', t => {
  for (const i of [19, 80]) {
    const { one, row } = unaccepted(t, i);
    assert.equal(one.e1, 'no verdict, 99 of 100 accepted; the criterion wants 100');
    assert.equal(one.e2, null);
    assert.match(one.why, /first and last 20/);
    assert.equal(row('e2'), '| e2 | – | – | – ratio | 0 | NOT MEASURED |');
  }
});

test('a_whole_run_is_written_down_as_it_was_measured', t => {
  const { one, written, row } = unaccepted(t);
  assert.deepEqual([one.e1, one.e2], [100, 1]);
  assert.equal(row('e1'), '| e1 | android-phone | release | 100 count | 100 | GO |');
  const { model, system, app_build, simulator } = written('e1');
  assert.deepEqual([model, system, app_build, simulator], ['Maker Phone 1', 'Android 15 (API 35), arm64-v8a', 'apk 0123456789ab', false]);
});

test('a_push_that_was_not_accepted_is_tried_again_until_the_next_one', async () => {
  const answers = [new runE.NoAnswer('none'), 503, 201];
  let asked = 0;
  const post = async () => { const a = answers[asked++]; if (a instanceof Error) throw a; return a; };
  const push = {};
  await runE.attempt(push, post, Date.now() + 5_000, 10);
  assert.deepEqual([push.status, push.tries, asked], [201, 3, 3]);
  const late = {};
  asked = 0;
  await runE.attempt(late, post, Date.now(), 10); // no time left: once
  assert.deepEqual([late.status, late.tries], [null, 1]);
});

test('a_clock_that_moved_over_a_second_during_the_run_gives_no_verdict', t => {
  const { sends, log } = twoRuns();
  sends.clocks[0].offset = 1_500; // this computer's clock and the one of the reading are the same
  const [one] = JSON.parse(bench(t, { sends, log }).command('--read', '--run', '1').out);
  assert.deepEqual([one.e1, one.e2], [null, null]);
  assert.match(one.why, /clock moved/);
});

test('an_arrival_before_its_sending_is_skipped_and_counted', t => {
  const { sends, log } = twoRuns(p => (p.i < 4 ? `7,${p.i},${p.sentAt - 3_600_000},true,10,push\n` : undefined));
  // One of them came again, at a time that can be: that one counts.
  const again = `7,3,${sends.pushes[3].sentAt + 300},true,10,push\n`;
  const [one] = JSON.parse(bench(t, { sends, log: log + again }).command('--read', '--run', '1').out);
  assert.deepEqual([one.arrived, one.e1, one.lines_before_their_sending], [97, 97, 4]); // accepted all, so they count as late
});

test('a_push_of_an_earlier_registration_is_not_counted', t => {
  const { sends, log } = twoRuns(p => (p.i === 5 ? `6,5,${p.sentAt + 100},true,10,push\n` : undefined));
  const [one] = JSON.parse(bench(t, { sends, log }).command('--read', '--run', '1').out);
  assert.deepEqual([one.arrived, one.lines_of_another_registration], [99, 1]);
});

test('each_registration_has_a_number_of_its_own_and_the_pushes_carry_it', t => {
  const numbers = [1, 2].map(() => {
    const b = bench(t);
    assert.equal(b.command('--register').code, 0);
    return JSON.parse(b.file('state/e-sends.json')).registration;
  });
  assert.ok(numbers.every(n => Number.isInteger(n) && n > 0 && n < 2 ** 31) && numbers[0] !== numbers[1]);
  assert.deepEqual(JSON.parse(runE.bodyOf(7, { i: 3, kind: 'push', show: true })), { r: 7, i: 3, kind: 'push', show: true });
});

test('registering_refuses_a_phone_that_may_not_notify_or_use_the_microphone', t => {
  const cases = [
    [{ allowed: ALLOWED.replace('granted=true', 'granted=false') }, /notifications/],
    [{ notifications: 'NONE' }, /notifications/],
    [{ allowed: ALLOWED.replace('AUDIO: granted=true', 'AUDIO: granted=false') }, /microphone/],
    [{ allowed: ALLOWED.replace('AUDIO: granted=true, flags=[ USER_SET', 'AUDIO: granted=true, flags=[ USER_SET|ONE_TIME') }, /microphone/],
  ];
  for (const [given, what] of cases) {
    const b = bench(t, given);
    const { code, err } = b.command('--register');
    assert.equal(code, 1);
    assert.match(err, what);
    assert.match(b.command('--plan', '100x1m').err, /not registered yet/);
  }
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
