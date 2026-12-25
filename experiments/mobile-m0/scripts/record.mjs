#!/usr/bin/env node
// Turns the JSON a harness wrote into a result row (check-results.mjs) and a line that says what it was measured on.
// The harness names the device and the build, never a person. A simulator is refused, and a debug build where the
// criterion needs release. A number that does not count otherwise (another device, too few runs) gives the row without
// a number, and stderr says why. It also says when a GO hangs on another criterion, which only check-results.mjs sees.
// Two rules of a criterion are kept here, because a row has no place for them: "min_offline_seconds" refuses a run whose
// "offline_seconds" are fewer, and "range" wants { low, point, high } and takes only the unfavourable end as the number.
// Usage: record.mjs <measurement.json>
// Exit: 0 printed, 1 refused, 2 usage or an unreadable file.
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { criteria, verdict } from './check-results.mjs';

// Answers { row, measuredOn, note }: note is null, or why a given number did not count or what its GO hangs on.
export function record(m) {
  const c = criteria.find(x => x.id === m.id);
  if (!c) throw new Error(`${m.id}: not in criteria.json`);
  // An Android emulator is a criterion's own device in places; a simulator never is.
  if (typeof m.simulator !== 'boolean') throw new Error(`${c.id}: "simulator" must be true or false`);
  if (m.simulator && !(c.device === 'android-emulator' && m.device === 'android-emulator')) {
    throw new Error(`${c.id}: a simulator is no measurement`);
  }
  if (m.build !== 'debug' && m.build !== 'release') throw new Error(`${c.id}: "build" must be debug or release`);
  if (c.build === 'release' && m.build !== 'release') throw new Error(`${c.id}: needs a release build`);
  for (const key of ['device', 'model', 'system', 'app_build']) {
    if (typeof m[key] !== 'string' || !/^[^|\r\n]+$/.test(m[key])) throw new Error(`${c.id}: "${key}" must be one line of text`);
  }
  if (m.measured !== null && !Number.isFinite(m.measured)) throw new Error(`${c.id}: "measured" must be a number or null`);
  if (!Number.isInteger(m.n) || m.n < 0) throw new Error(`${c.id}: "n" must be a count`);
  if (c.min_offline_seconds && m.measured !== null && !(m.offline_seconds >= c.min_offline_seconds)) {
    throw new Error(`${c.id}: the client was offline for ${Number(m.offline_seconds ?? 0)} s, not ${c.min_offline_seconds}`);
  }
  const { low, point, high } = m.range ?? {};
  if (c.range && m.measured !== null) {
    if (![low, point, high].every(Number.isFinite) || low > point || point > high) throw new Error(`${c.id}: "range" must be { low, point, high }`);
    if (m.measured !== (c.op.startsWith('<') ? high : low)) throw new Error(`${c.id}: the number is the unfavourable end of the range`);
  }

  const v = verdict(c, m);
  const counts = v !== 'NOT MEASURED';
  return {
    row: counts
      ? `| ${c.id} | ${m.device} | ${m.build} | ${decimal(m.measured)} ${c.unit} | ${m.n} | ${v} |`
      : `| ${c.id} | – | – | – ${c.unit} | 0 | ${v} |`,
    measuredOn: `Measured on: ${m.model}, ${m.system}, build ${m.app_build}${c.range && m.measured !== null ? `; ${low} to ${high}, ${point} as set` : ''}`,
    note: v === 'GO' && c.needs ? `${c.id}: this GO stands only in a file where ${c.needs} is GO`
      : counts || m.measured === null ? null
      : `${c.id}: the number does not count: it needs ${c.device} and n >= ${c.min_n}, and has ${m.device} and n = ${m.n}`,
  };
}

// The number as the checker reads it back: never 1e-7, and never rounded, because rounding can cross a limit.
function decimal(x) {
  const text = String(x);
  if (/e/.test(text)) throw new Error(`${text}: too large or too small to write as a decimal`);
  return text;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  if (process.argv.length !== 3) {
    console.error('usage: record.mjs <measurement.json>');
    process.exit(2);
  }
  let measurement;
  try {
    measurement = JSON.parse(readFileSync(process.argv[2], 'utf8'));
  } catch (e) {
    console.error(`record: ${e.message}`);
    process.exit(2);
  }
  try {
    const { row, measuredOn, note } = record(measurement);
    if (note) console.error(note);
    console.log(row);
    console.log(measuredOn);
  } catch (e) {
    console.error(e.message);
    process.exit(1);
  }
}
