import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

const PREFIX = 'seasonal.';

describe('flow 21 (seasonal sounds)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/21-seasonal-sounds.md', import.meta.url)), 'utf8');
  const from = doc.indexOf('## Copy');
  const rest = doc.slice(from + 1);
  const next = rest.indexOf('\n## ');
  const copy = next < 0 ? rest : rest.slice(0, next);
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  const table = en as Readonly<Record<string, string>>;
  const own = Object.entries(table).filter(([key]) => key.startsWith(PREFIX));

  it('strings: every flow-21 copy key equals en.ts byte for byte, and no seasonal key is missing from the flow', () => {
    assert.ok(from >= 0, 'the doc has a "## Copy" section');
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    const listed = new Set(pairs.map(([key]) => key));
    assert.strictEqual(listed.size, pairs.length, 'no key is listed twice');
    assert.deepStrictEqual(own.map(([key]) => key).filter(k => !listed.has(k)), []);
    assert.deepStrictEqual([...listed].filter(k => !k.startsWith(PREFIX)), []);
    assert.strictEqual(pairs.length, 28, 'spec S11 and Phase B: twenty-eight keys');
    assert.strictEqual(own.length, 28);
    assert.ok(listed.has('seasonal.theme.winter'), 'winter is listed');
  });

  it('no value holds a forbidden word, "...", a straight apostrophe or "!"', () => {
    for (const [key, value] of own) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
      assert.ok(!value.includes('...'), `${key}: three dots`);
      assert.ok(!value.includes("'"), `${key}: straight apostrophe`);
      assert.ok(!value.includes('!'), `${key}: exclamation mark`);
    }
  });

  it('the placeholders are spelt as spec S11 writes them', () => {
    const placeholders: Record<string, string[]> = {
      'seasonal.row.hintOffNow': ['{date}'],
      'seasonal.row.hintOffNext': ['{date}'],
      'seasonal.toast.until': ['{theme}', '{date}'],
      'seasonal.toast.today': ['{theme}'],
      'seasonal.toast.turnedOff': ['{theme}', '{date}'],
      'seasonal.toast.bothUntil': ['{theme}', '{date}'],
      'seasonal.toast.bothToday': ['{theme}'],
      'seasonal.toast.effectsUntil': ['{theme}', '{date}'],
      'seasonal.toast.effectsToday': ['{theme}'],
      'seasonal.toast.bothTurnedOff': ['{theme}', '{date}'],
      'seasonal.toast.effectsTurnedOff': ['{theme}', '{date}'],
      'seasonal.toast.winterTurnedOff': ['{date}'],
    };
    for (const [key, value] of own) {
      const found = [...value.matchAll(/\{[^}]*\}/g)].map(m => m[0]).sort();
      assert.deepStrictEqual(found, (placeholders[key] ?? []).slice().sort(), key);
    }
  });

  it('the themes have their English names; the Swedish ones are never shown', () => {
    assert.strictEqual(en['seasonal.theme.walpurgisNight'], 'Walpurgis Night');
    assert.strictEqual(en['seasonal.theme.midsummer'], 'Midsummer');
    assert.strictEqual(en['seasonal.theme.lucia'], 'Lucia');
    assert.strictEqual(en['seasonal.theme.winter'], 'Winter');
    for (const [key, value] of own) {
      assert.ok(!/valborg/i.test(value), `${key}: Valborg`);
      assert.ok(!/midsommar/i.test(value), `${key}: Midsommar`);
    }
  });
});
