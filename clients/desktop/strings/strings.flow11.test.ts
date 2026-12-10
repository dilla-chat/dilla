import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 11 (v0.1.0-web3.7, slow mode, announcements and threads)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/11-slow-mode-announcements-threads.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-11 copy key equals en.ts byte for byte, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    // Task 7 (Signal §5.5) adds thread.summary.last; alpha.30 adds thread.list.empty and thread.list.emptyHint, and
    // Ruling T9-d thread.list.item and thread.list.itemNoAuthor.
    assert.strictEqual(pairs.length, 34);
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    const listed = new Set(pairs.map(([key]) => key));
    const added = Object.keys(en).filter(k => /^(slow|announce|thread)\./.test(k));
    assert.deepStrictEqual(added.filter(k => !listed.has(k)), []);
  });
  it('sections: States, Keyboard map, Focus rules and Announcements have content, and States has 12 or more rows', () => {
    const body = (title: string) => {
      const start = doc.indexOf(`## ${title}\n`);
      assert.ok(start >= 0, title);
      const rest = doc.slice(start + title.length + 4);
      const next = rest.indexOf('\n## ');
      return (next < 0 ? rest : rest.slice(0, next)).trim();
    };
    for (const title of ['States', 'Keyboard map', 'Focus rules', 'Announcements']) assert.ok(body(title).length > 0, title);
    const rows = body('States').split('\n').filter(l => l.startsWith('|') && !/^\|[-| ]+\|$/.test(l));
    assert.ok(rows.length - 1 >= 12);
  });
  const LOWER: readonly string[] = [
    'slow.off',
    'slow.badge',
    'announce.kind',
    'thread.open',
    'thread.close',
    // Task 9 fix round 1 (Ruling AL): the reply input reads the prototype's "Reply in thread".
  ];
  it('chrome: the lower-case chrome keys are lower case', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(LOWER.length, 5);
    for (const key of LOWER) assert.strictEqual(table[key], table[key].toLowerCase(), key);
  });
});
