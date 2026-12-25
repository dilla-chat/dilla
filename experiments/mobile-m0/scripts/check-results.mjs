#!/usr/bin/env node
// Checks a spike's result file against criteria.json: every criterion has one row, every written verdict is the one
// computed here, and the file names the criteria whose reading the plan chose itself.
// Row: | <id> | <device> | <build> | <measured> <unit> | <n> | GO / NO-GO / NOT MEASURED |, with – for what is missing.
// Two rules stand in criteria.json: "n_exact" (k of exactly min_n tries, so more tries, and more passes than tries, are refused) and "needs" (a GO only
// beside a GO of the named criterion: a call that stopped early proves nothing by being clean).
// A table under a heading "Not the verdict" is not read, and a number that is no measurement stands only there.
// Usage: check-results.mjs <results/<spike>.md>
// Exit: 0 the file is right, 1 it is not, 2 usage or an unreadable file.
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';
import { pathToFileURL } from 'node:url';

export const criteria = JSON.parse(readFileSync(new URL('../criteria.json', import.meta.url), 'utf8'));

const compare = {
  '<': (a, b) => a < b,
  '<=': (a, b) => a <= b,
  '>=': (a, b) => a >= b,
  '==': (a, b) => a === b,
};

// 'GO', 'NO-GO', or 'NOT MEASURED' when the number does not count: another device, a debug build where release is
// needed, too few runs, or no number. Throws when the row is another criterion's or in another unit, when the number is
// negative (nothing measured here can be), and when a "k of exactly n" has more tries or more passes than tries.
export function verdict(criterion, row) {
  if (row.id !== criterion.id) throw new Error(`${row.id}: not a row of ${criterion.id}`);
  if (row.unit !== criterion.unit) throw new Error(`${criterion.id}: the unit is ${criterion.unit}, not ${row.unit}`);
  if (row.measured < 0) throw new Error(`${criterion.id}: a negative number is no measurement`);
  if (!Number.isFinite(row.measured)) return 'NOT MEASURED';
  if (criterion.n_exact && row.measured > row.n) throw new Error(`${criterion.id}: ${row.measured} of ${row.n} tries cannot be`);
  if (row.device !== criterion.device) return 'NOT MEASURED';
  if (criterion.build !== 'any' && row.build !== criterion.build) return 'NOT MEASURED';
  if (!(row.n >= criterion.min_n)) return 'NOT MEASURED';
  if (criterion.n_exact && row.n !== criterion.min_n) {
    throw new Error(`${criterion.id}: counts of exactly ${criterion.min_n} tries, and has ${row.n}: more tries do not make up for misses`);
  }
  return compare[criterion.op](row.measured, criterion.limit) ? 'GO' : 'NO-GO';
}

// In this order: a code fence, an escaped character, a code span within its paragraph, a comment, a comment left open.
const FENCE = / {0,3}(`{3,}|~{3,})/;
const MARKUP = new RegExp([
  `^${FENCE.source}[^]*?(?:^ {0,3}\\1|$(?![^]))`,
  '\\\\[^\\n]',
  '(?<!`)(`+)(?!`)(?:(?!\\n\\s*\\n|\\n {0,3}(?:<!--|\\|))[^])*?(?<!`)\\2(?!`)',
  '<!--[^]*?-->',
  '<!--',
].join('|'), 'gm');

// The text without HTML comments and its "Not the verdict" sections: each runs to the next heading of the same or a higher
// level. What stands in code is text a reader sees: it opens no comment and is no heading.
function verdictPart(text) {
  const shown = text.replace(/\r\n/g, '\n').replace(MARKUP, part => {
    if (part === '<!--') throw new Error('a comment <!-- is not closed');
    return part.startsWith('<!--') ? '' : part;
  });
  let hidden = 0;
  let fence = null;
  return shown.split('\n').filter(line => {
    const mark = new RegExp(`^${FENCE.source}`).exec(line)?.[1];
    if (mark && !fence) fence = mark;
    else if (mark?.startsWith(fence)) fence = null;
    const heading = fence ? null : /^(#+)\s+(.*?)\s*$/.exec(line);
    if (heading && (!hidden || heading[1].length <= hidden)) {
      hidden = /^not the verdict\b/i.test(heading[2]) ? heading[1].length : 0;
    }
    return !hidden;
  });
}

const orNull = cell => (cell === '–' ? null : cell);

// The row a table line holds, or null when no cell of the line gives a verdict and the first names no criterion. Throws on
// a line that does either, decorated or not, and is not a row as written above: no verdict a reader sees goes unchecked.
function parseRow(line) {
  if (!line.includes('|')) return null;
  const id = /^\s*\|\s*([a-z]\d+)\s*\|/.exec(line)?.[1];
  const cells = line.trim().replace(/^\||\|$/g, '').split('|').map(c => c.trim());
  const bare = cells[0].replace(/<[^>]*>/g, '').replace(/[^A-Za-z0-9]/g, '').toLowerCase();
  const says = cells.some(c => /(?<![A-Za-z])(GO|NOT MEASURED)(?![A-Za-z])/.test(c)) || /^\W*(go|no-go|not measured)\W*$/i.test(cells.at(-1));
  if (!id && !says && !criteria.some(c => c.id === bare)) return null;
  const value = /^(–|\d+(?:\.\d+)?) (\S+)$/.exec(cells[3] ?? '');
  if (!id || cells.length !== 6 || !value || !/^\d+$/.test(cells[4])) throw new Error(`${id ?? 'a verdict'}: not a result row: ${line.trim()}`);
  return {
    id, device: orNull(cells[1]), build: orNull(cells[2]),
    measured: value[1] === '–' ? null : Number(value[1]), unit: value[2], n: Number(cells[4]), verdict: cells[5],
  };
}

// Throws an Error with every fault of the file, one to a line. Answers the spike's criteria.
export function checkFile(spike, text) {
  const own = criteria.filter(c => c.spike === spike);
  if (!own.length) throw new Error(`no spike ${spike} in criteria.json`);
  const lines = verdictPart(text);
  const faults = [];
  const seen = new Map(); // id → { criterion, row, right: the verdict of the row alone }
  for (const line of lines) {
    try {
      const row = parseRow(line);
      if (!row) continue;
      const criterion = own.find(c => c.id === row.id);
      if (!criterion) throw new Error(`${row.id}: not a criterion of spike ${spike}`);
      if (seen.has(row.id)) throw new Error(`${row.id}: more than one row`);
      seen.set(row.id, { criterion, row, right: null });
      seen.get(row.id).right = verdict(criterion, row);
    } catch (e) {
      faults.push(e.message);
    }
  }
  for (const c of own) if (!seen.has(c.id)) faults.push(`${c.id}: no row`);
  for (const { criterion: { id, needs }, row, right } of seen.values()) {
    if (right === null) continue; // its fault is noted
    if (right === 'GO' && needs && seen.get(needs)?.right !== 'GO') {
      faults.push(`${id}: no GO while ${needs} is not GO: NOT MEASURED, and the number goes under "Not the verdict"`);
    } else if (row.verdict !== right) {
      faults.push(`${id}: the verdict is ${right}, the file says ${row.verdict}`);
    } else if (right === 'NOT MEASURED' && (row.measured !== null || row.device || row.build || row.n)) {
      faults.push(`${id}: NOT MEASURED has no number: it goes under "Not the verdict"`);
    }
  }

  const expected = own.filter(c => c.reading).map(c => c.id).join(', ') || 'none';
  const named = lines.map(l => /^Limits this plan set itself: (.+)\.\s*$/.exec(l)?.[1]).filter(Boolean);
  const sorted = ids => ids.split(',').map(s => s.trim()).sort().join();
  if (named.length !== 1 || sorted(named[0]) !== sorted(expected)) {
    faults.push(`the file needs one line "Limits this plan set itself: ${expected}."`);
  }
  if (faults.length) throw new Error(faults.join('\n'));
  return own;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const file = process.argv[2];
  if (!file || process.argv.length !== 3) {
    console.error('usage: check-results.mjs <results/<spike>.md>');
    process.exit(2);
  }
  let text;
  try {
    text = readFileSync(file, 'utf8');
  } catch (e) {
    console.error(`check-results: ${e.message}`);
    process.exit(2);
  }
  try {
    for (const c of checkFile(basename(file, '.md'), text)) if (c.reading) console.log(`${c.id}: ${c.reading}`);
  } catch (e) {
    console.error(e.message);
    process.exit(1);
  }
}
