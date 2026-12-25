import { test } from 'node:test';
import assert from 'node:assert/strict';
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
