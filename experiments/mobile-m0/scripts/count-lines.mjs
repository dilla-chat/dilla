#!/usr/bin/env node
// Projects how many lines a whole phone client before screens would take, from what spike (b) wrote.
// Lines are physical lines without tests and generated files: the measure behind the spec's 22,000 for the browser client
// and 82,000 for the desktop's library. Rust keeps tests inside its files, so a `#[cfg(test)] mod … { }` is left out too.
//
// v1-areas.json divides both yardsticks into areas: every file of them belongs to one, the longest path that fits. A path
// ending in / is a folder. `spike_covers` is the share of an area the spike builds. The list is frozen since before the first
// line of Swift: v1-areas.frozen.json is the copy, v1-areas.frozen.sha256 the SHA-256 of its canonical form. The list may
// differ from the copy only by its own `changes`, each with a date and a reason, and a share never goes up.
// An area with `counted: false` belongs to v1 and is left out of the projection, for the reason that stands beside it.
//
// A spike's source says which area its lines belong to, in a comment on a line of its own: `// area: <name>`. It holds
// until the next one, and a file starts with one. `// area: none` is for the harness around the client: those lines are not
// in the number, and are printed file by file.
//
//   r = the spike's lines / (the yardstick's lines × spike_covers), for each covered area
//   projection = Σ over the v1 areas (the yardstick's lines × r), with the median r where the spike did nothing
//
// So a covered area adds spike lines / spike_covers. Both yardsticks give a projection, and the higher one
// holds. The shares are estimates, so the result is a range: each share alone a tenth higher or lower. The number for
// the verdict is the high end, the worst single share. All shares moved at once are printed beside it, for the reader only.
// Usage: count-lines.mjs [swift|kotlin]     without a language: the yardsticks alone
// With a language it writes a measurement for record.mjs under $M0_OUT/state (source env.sh first).
// Exit: 0 printed, 1 the list does not fit its freeze or the files, 2 usage.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { thisComputer } from './check-b.mjs';

const m0 = fileURLToPath(new URL('..', import.meta.url));
const STEP = 0.1;

// Both at a fixed commit, so the measure does not move with the branch: the desktop at the commit this branch started from,
// the browser client just before it was removed.
export const yardsticks = {
  desktop: {
    rev: 'bd37e015e', root: 'clients/desktop/dilla-client/src/', paths: 'desktop_paths',
    leftOut: /(^|\/)(tests|testing|script)\.rs$|(^|\/)testing\/|^features\/profile\/tables\.rs$/,
  },
  browser: {
    rev: 'a968333fc^', root: 'packages/client-core/src/', paths: 'ts_paths',
    // worker/world.ts is the worker tests' scene; profile-tables.ts is generated.
    leftOut: /\.test\.ts$|(^|\/)testing\/|(^|\/)fake-[^/]*$|^worker\/world\.ts$|^profile-tables\.ts$/,
  },
};
const spikes = {
  swift: ['ios/DillaClient/Sources/DillaClient', /\.swift$/],
  kotlin: ['android/client/src/main/kotlin', /\.kt$/],
};

const linesOf = text => text.split('\n').slice(0, text.endsWith('\n') ? -1 : undefined);
const sum = numbers => numbers.reduce((a, b) => a + b, 0);

function median(numbers) {
  const sorted = [...numbers].sort((a, b) => a - b);
  const half = sorted.length / 2;
  return sorted.length % 2 ? sorted[Math.floor(half)] : (sorted[half - 1] + sorted[half]) / 2;
}

const isCounted = a => a.v1 && a.counted !== false;

// `lines` holds { <yardstick>: { <area>: lines } }, `spike` { <area>: lines }. Answers { number, projections, share }:
// `share` is the part of the v1 list the spike covers, in each yardstick's lines.
export function project(areas, lines, spike) {
  const v1 = areas.filter(isCounted);
  const covered = v1.filter(a => a.spike_covers > 0);
  for (const a of covered) {
    if (!spike[a.area]) throw new Error(`the spike has no lines for "${a.area}": its spike_covers is 0 then`);
  }
  for (const name of Object.keys(spike)) {
    if (!covered.some(a => a.area === name)) throw new Error(`"${name}" is no area the spike covers`);
  }
  const projections = {};
  const share = {};
  for (const [yardstick, of] of Object.entries(lines)) {
    const ratios = covered.filter(a => of[a.area]).map(a => spike[a.area] / (of[a.area] * a.spike_covers));
    if (!ratios.length) throw new Error(`the ${yardstick} yardstick has no lines in a covered area`);
    const r = median(ratios);
    projections[yardstick] = Math.round(sum(v1.map(a => (a.spike_covers > 0 ? spike[a.area] / a.spike_covers : of[a.area] * r))));
    share[yardstick] = sum(covered.map(a => of[a.area] * a.spike_covers)) / sum(v1.map(a => of[a.area]));
  }
  return { number: Math.max(...Object.values(projections)), projections, share };
}

// The projection as set, with each share alone a tenth higher and lower (`single`, and `worst` names the area behind its high
// end), and with all of them at once (`together`). A share stays at most 1. One of a tenth or less is halved, because 0
// means "not built".
export function ranges(areas, lines, spike) {
  const up = c => Math.min(1, c + STEP);
  const down = c => (c > STEP ? c - STEP : c / 2);
  const at = (move, only) => project(areas.map(a => (
    a.spike_covers > 0 && (!only || a.area === only) ? { ...a, spike_covers: move(a.spike_covers) } : a)), lines, spike).number;
  const covered = areas.filter(a => a.spike_covers > 0).map(a => a.area);
  const downs = covered.map(name => at(down, name));
  const high = Math.max(...downs);
  return {
    single: { low: Math.min(...covered.map(name => at(up, name))), point: at(c => c), high, worst: covered[downs.indexOf(high)] },
    together: { low: at(up), high: at(down) },
  };
}

// What the freeze covers of an area, with its keys sorted: everything but the text of `why_not`.
const canonical = areas => areas.map(a => ({
  area: a.area, counted: a.counted !== false, desktop_paths: a.desktop_paths, spike_covers: a.spike_covers, ts_paths: a.ts_paths, v1: a.v1,
}));
export const digest = areas => createHash('sha256').update(JSON.stringify(canonical(areas))).digest('hex');

export const freeze = () => ({
  areas: JSON.parse(readFileSync(join(m0, 'v1-areas.frozen.json'), 'utf8')).areas,
  sha256: readFileSync(join(m0, 'v1-areas.frozen.sha256'), 'utf8').trim(),
});

// Throws unless `areas` is the frozen list with `changes` made to it, one after the other. `spike` holds the lines of the
// phone client by area. The hash shows that the copy was edited, not that copy and hash were written anew together.
export function thawed(frozen, { areas, changes }, spike = {}) {
  if (digest(frozen.areas) !== frozen.sha256) throw new Error('v1-areas.frozen.json does not have its SHA-256');
  const list = canonical(frozen.areas);
  for (const { date, area, field, from, to, reason } of changes) {
    const at = list.find(a => a.area === area);
    if (!at || field === 'area' || !Object.hasOwn(at, field)) throw new Error(`a change of v1-areas.json names no field of an area: "${area}", ${field}`);
    if (!/^\d{4}-\d\d-\d\d$/.test(date ?? '')) throw new Error(`the change of "${area}" has no date`);
    if (!reason?.trim()) throw new Error(`the change of "${area}" has no reason`);
    if (JSON.stringify(at[field]) !== JSON.stringify(from)) throw new Error(`the change of "${area}" does not fit what it changes`);
    if (field === 'spike_covers' && !(to >= 0 && to < from)) throw new Error(`the spike_covers of "${area}" went up since the freeze`);
    // 0 means "not built": the area would take the median instead of its own lines.
    if (field === 'spike_covers' && to === 0 && spike[area]) throw new Error(`the spike_covers of "${area}" is 0, and the client has ${spike[area]} lines there`);
    at[field] = to;
  }
  if (digest(list) !== digest(areas)) throw new Error('v1-areas.json is frozen, and differs from its frozen copy by more than its "changes": there is no entry for it');
}

const git = (...args) => execFileSync('git', ['-C', m0, ...args], { encoding: 'utf8', maxBuffer: 1 << 28 });

// The lines of a Rust file without its `#[cfg(test)] mod … { }` blocks, which rustfmt ends with a } at the margin.
export function withoutTests(lines) {
  const kept = [];
  for (let i = 0; i < lines.length; i += 1) {
    if (lines[i] === '#[cfg(test)]') {
      let mod = i + 1;
      while (lines[mod]?.startsWith('#[')) mod += 1;
      if (/^(pub(\(\w+\))? )?mod \w+ \{$/.test(lines[mod] ?? '')) {
        i = lines.indexOf('}', mod);
        if (i < 0) throw new Error('a test module does not end');
        continue;
      }
    }
    kept.push(lines[i]);
  }
  return kept;
}

function yardstickLines(areas, { rev, root, paths, leftOut }) {
  const owners = areas.flatMap(a => a[paths].map(path => ({ path, area: a.area })));
  const twice = owners.find((o, i) => owners.findIndex(p => p.path === o.path) !== i);
  if (twice) throw new Error(`${twice.path} is in two areas`);
  const lines = Object.fromEntries(areas.map(a => [a.area, 0]));
  const used = new Set();
  for (const full of git('ls-tree', '-r', '--name-only', '--full-tree', rev, root).trim().split('\n')) {
    const file = full.slice(root.length);
    const fits = owners.filter(o => (o.path.endsWith('/') ? file.startsWith(o.path) : file === o.path));
    fits.forEach(o => used.add(o));
    if (leftOut.test(file)) continue;
    const owner = fits.sort((a, b) => b.path.length - a.path.length)[0];
    if (!owner) throw new Error(`${file} is in no area`);
    const all = linesOf(git('show', `${rev}:${full}`));
    lines[owner.area] += (file.endsWith('.rs') ? withoutTests(all) : all).length;
  }
  const unused = owners.find(o => !used.has(o));
  if (unused) throw new Error(`${unused.path} is not in ${rev}`);
  return lines;
}

// A source file's lines by the area its markers name.
export function areaLines(file, text) {
  const lines = {};
  let area = null;
  for (const line of linesOf(text)) {
    area = /^\s*\/\/ area: (.+?)\s*$/.exec(line)?.[1] ?? area;
    if (!area) throw new Error(`${file} does not start with "// area: <name>"`);
    lines[area] = (lines[area] ?? 0) + 1;
  }
  return lines;
}

// Answers { spike: { <area>: lines }, none: [[file, lines]] }.
function spikeLines([folder, source]) {
  const spike = {};
  const none = [];
  const root = join(m0, folder);
  const files = existsSync(root) ? readdirSync(root, { recursive: true }).filter(f => source.test(f)) : [];
  if (!files.length) throw new Error(`there is no source in ${folder}`);
  for (const file of files.sort()) {
    for (const [area, n] of Object.entries(areaLines(file, readFileSync(join(root, file), 'utf8')))) {
      if (area === 'none') none.push([file, n]);
      else spike[area] = (spike[area] ?? 0) + n;
    }
  }
  return { spike, none };
}

// The projection in words, and what record.mjs needs of it.
export function summary(language, areas, lines, spike) {
  const { projections, share } = project(areas, lines, spike);
  const { single: { worst, ...range }, together } = ranges(areas, lines, spike);
  const text = [
    `${language}: ${sum(Object.values(spike))} lines written in an area`,
    ...Object.keys(lines).map(n => `by the ${n} yardstick: ${projections[n]} lines; the spike covers ${(share[n] * 100).toFixed(1)} % of what is counted`),
    `with the shares as set ${range.point} lines; one share moved by ${STEP}: ${range.low} to ${range.high}`,
    `the number is the high end: ${range.high} lines, with a lower share of "${worst}"`,
    `not the verdict, the compounded worst case: every share moved by ${STEP} at once gives ${together.low} to ${together.high} lines`,
  ].join('\n');
  return { text, measurement: { id: language === 'swift' ? 'b4' : 'b5', measured: range.high, unit: 'lines', n: 1, range, all_at_once: together } };
}

function main(language) {
  const list = JSON.parse(readFileSync(join(m0, 'v1-areas.json'), 'utf8'));
  const { spike, none } = language ? spikeLines(spikes[language]) : { spike: {}, none: [] };
  const frozen = freeze();
  thawed(frozen, list, spike);
  const { areas, changes } = list;
  const names = Object.keys(yardsticks);
  const lines = Object.fromEntries(names.map(n => [n, yardstickLines(areas, yardsticks[n])]));
  const kind = a => (isCounted(a) ? 'yes' : a.v1 ? 'elsewhere' : 'no');
  console.log(['v1', 'covers', ...names, ...(language ? [language] : []), 'area'].join('\t'));
  for (const a of areas) {
    console.log([kind(a), a.spike_covers, ...names.map(n => lines[n][a.area]), ...(language ? [spike[a.area] ?? 0] : []), a.area].join('\t'));
  }
  for (const n of names) {
    const of = wanted => sum(areas.filter(a => kind(a) === wanted).map(a => lines[n][a.area]));
    console.log(`${n}: ${of('yes')} lines counted, ${of('elsewhere')} in v1 and measured by other spikes, ${of('no')} not in v1`);
  }
  for (const c of changes) console.log(`changed since the freeze, ${c.date}: ${c.field} ${c.from} to ${c.to}, "${c.area}": ${c.reason}`);
  if (!language) {
    console.log(`the frozen list: ${frozen.sha256}`);
    return;
  }
  for (const [file, n] of none) console.log(`not in the number ("// area: none"): ${n} lines of ${file}`);
  console.log(`${sum(none.map(([, n]) => n))} lines in no area`);
  const { text, measurement } = summary(language, areas, lines, spike);
  console.log(text);
  console.log(`the frozen list: ${frozen.sha256}`);
  if (!process.env.M0_OUT) return;
  const file = `count-${language}.measurement.json`;
  mkdirSync(join(process.env.M0_OUT, 'state'), { recursive: true, mode: 0o700 });
  // A count of lines has no build; "release" is the word record.mjs asks for.
  writeFileSync(join(process.env.M0_OUT, 'state', file), `${JSON.stringify({
    device: 'linux', ...thisComputer('release'), ...measurement, frozen_list: frozen.sha256,
  })}\n`);
  console.log(`for record.mjs: $M0_OUT/state/${file}`);
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const language = process.argv[2];
  if (process.argv.length > 3 || (language && !Object.hasOwn(spikes, language))) {
    console.error('usage: count-lines.mjs [swift|kotlin]');
    process.exit(2);
  }
  try {
    main(language);
  } catch (e) {
    console.error(`count-lines: ${e.message}`);
    process.exit(1);
  }
}
