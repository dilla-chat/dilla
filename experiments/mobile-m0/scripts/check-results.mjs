#!/usr/bin/env node
// Checks a spike's result file against criteria.json: every criterion has one row, every written verdict is the one
// computed here, and the file names the criteria whose reading the plan chose itself.
// Row: | <id> | <device> | <build> | <measured> <unit> | <n> | GO / NO-GO / NOT MEASURED |, with – for what is missing.
// A table under a heading "Not the verdict" is not read.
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
// needed, too few runs, or no number. Throws when the row is another criterion's or in another unit.
export function verdict(criterion, row) {
  if (row.id !== criterion.id) throw new Error(`${row.id}: not a row of ${criterion.id}`);
  if (row.unit !== criterion.unit) throw new Error(`${criterion.id}: the unit is ${criterion.unit}, not ${row.unit}`);
  if (!Number.isFinite(row.measured)) return 'NOT MEASURED';
  if (row.device !== criterion.device) return 'NOT MEASURED';
  if (criterion.build !== 'any' && row.build !== criterion.build) return 'NOT MEASURED';
  if (!(row.n >= criterion.min_n)) return 'NOT MEASURED';
  return compare[criterion.op](row.measured, criterion.limit) ? 'GO' : 'NO-GO';
}

// The text without its "Not the verdict" sections: each runs to the next heading of the same or a higher level.
function verdictPart(text) {
  let hidden = 0;
  return text.split(/\r?\n/).filter(line => {
    const heading = /^(#+)\s+(.*?)\s*$/.exec(line);
    if (heading && (!hidden || heading[1].length <= hidden)) {
      hidden = /^not the verdict\b/i.test(heading[2]) ? heading[1].length : 0;
    }
    return !hidden;
  });
}

const orNull = cell => (cell === '–' ? null : cell);

// The row a table line holds, or null when the line is not a result row.
function parseRow(line) {
  const id = /^\s*\|\s*([a-z]\d+)\s*\|/.exec(line)?.[1];
  if (!id) return null;
  const cells = line.trim().replace(/^\||\|$/g, '').split('|').map(c => c.trim());
  const value = /^(–|-?\d+(?:\.\d+)?) (\S+)$/.exec(cells[3] ?? '');
  if (cells.length !== 6 || !value || !/^\d+$/.test(cells[4])) throw new Error(`${id}: not a result row: ${line.trim()}`);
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
  const seen = new Set();
  for (const line of lines) {
    try {
      const row = parseRow(line);
      if (!row) continue;
      const criterion = own.find(c => c.id === row.id);
      if (!criterion) throw new Error(`${row.id}: not a criterion of spike ${spike}`);
      if (seen.has(row.id)) throw new Error(`${row.id}: more than one row`);
      seen.add(row.id);
      const right = verdict(criterion, row);
      if (row.verdict !== right) throw new Error(`${row.id}: the verdict is ${right}, the file says ${row.verdict}`);
    } catch (e) {
      faults.push(e.message);
    }
  }
  for (const c of own) if (!seen.has(c.id)) faults.push(`${c.id}: no row`);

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
