import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

const PREFIX = 'effects.';

describe('flow 22 (seasonal effects)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/22-seasonal-effects.md', import.meta.url)), 'utf8');
  const from = doc.indexOf('## Copy');
  const rest = doc.slice(from + 1);
  const next = rest.indexOf('\n## ');
  const copy = next < 0 ? rest : rest.slice(0, next);
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  const table = en as Readonly<Record<string, string>>;
  const own = Object.entries(table).filter(([key]) => key.startsWith(PREFIX));

  it('strings: every flow-22 copy key equals en.ts byte for byte, and no effects key is missing from the flow', () => {
    assert.ok(from >= 0, 'the doc has a "## Copy" section');
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    const listed = new Set(pairs.map(([key]) => key));
    assert.strictEqual(listed.size, pairs.length, 'no key is listed twice');
    assert.deepStrictEqual(own.map(([key]) => key).filter(k => !listed.has(k)), []);
    assert.deepStrictEqual([...listed].filter(k => !k.startsWith(PREFIX)), []);
    assert.strictEqual(pairs.length, 6, 'six keys');
    assert.strictEqual(own.length, 6);
  });

  it('no value holds a forbidden word, "...", a straight apostrophe or "!"', () => {
    for (const [key, value] of own) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
      assert.ok(!value.includes('...'), `${key}: three dots`);
      assert.ok(!value.includes("'"), `${key}: straight apostrophe`);
      assert.ok(!value.includes('!'), `${key}: exclamation mark`);
    }
  });

  it('the placeholders are spelt as the flow writes them', () => {
    const placeholders: Record<string, string[]> = {
      'effects.row.hintOffNow': ['{date}'],
      'effects.row.hintOffNext': ['{date}'],
    };
    for (const [key, value] of own) {
      const found = [...value.matchAll(/\{[^}]*\}/g)].map(m => m[0]).sort();
      assert.deepStrictEqual(found, (placeholders[key] ?? []).slice().sort(), key);
    }
  });

  it('the copy decisions of 2026-12-19 are as Jonas wrote them', () => {
    assert.strictEqual(en['effects.row.hint'], 'Winter: 1 December \u2013 6 January.');
    assert.strictEqual(en['effects.row.label'], 'Seasonal effects');
    assert.strictEqual(
      en['effects.saveFailed'],
      'Seasonal effects could not be changed. Try again in Voice & audio.',
    );
  });
});
