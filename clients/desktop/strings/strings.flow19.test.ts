import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';
import { settingsRedesign } from './settingsRedesign.ts';

const PREFIX = 'settingsRedesign.';

describe('flow 19 (the settings redesign)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/19-settings-redesign.md', import.meta.url)), 'utf8');
  const from = doc.indexOf('## Copy');
  const rest = doc.slice(from + 1);
  const next = rest.indexOf('\n## ');
  const copy = next < 0 ? rest : rest.slice(0, next);
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  const table = en as Readonly<Record<string, string>>;
  const own = Object.entries(settingsRedesign) as [string, string][];

  it('strings: every flow-19 copy key equals en.ts byte for byte, and no key is missing from the flow', () => {
    assert.ok(from >= 0, 'the doc has a "## Copy" section');
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    const listed = new Set(pairs.map(([key]) => key));
    assert.strictEqual(listed.size, pairs.length, 'no key is listed twice');
    assert.deepStrictEqual(Object.keys(en).filter(k => k.startsWith(PREFIX) && !listed.has(k)), []);
    assert.deepStrictEqual([...listed].filter(k => !k.startsWith(PREFIX)), []);
    assert.strictEqual(pairs.length, own.length);
    assert.ok(own.length > 300, 'the whole redesign is here');
    for (const [key] of own) assert.ok(key.startsWith(PREFIX), key);
  });

  it('no value holds a forbidden word, "...", or a straight apostrophe', () => {
    for (const [key, value] of own) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
      assert.ok(!value.includes('...'), `${key}: three dots`);
      assert.ok(!value.includes("'"), `${key}: straight apostrophe`);
    }
  });

  it('every value starts upper-case, a digit or "{", apart from the listed fragments', () => {
    const lower = new Set([
      'row.on', 'row.off', // a word inside "It is back to off."
      'roles.shownSeparately', // a summary fragment: "Blue, shown separately"
      'diag.col.p50', 'diag.col.p95', // the percentile names
      'keyboard.openSettingsKeys', // a chord
      'invites.expiresIn', 'invites.neverExpires', // the middle of "3 of 10 uses · expires in 6 days · made by Ada"
    ].map(k => PREFIX + k));
    for (const [key, value] of own) {
      if (lower.has(key)) assert.match(value, /^[a-z0-9⌘]/, key);
      else assert.match(value, /^[A-Z0-9{]/, key);
    }
  });

  it('the placeholders are the ones later tasks fill', () => {
    assert.strictEqual(en['settingsRedesign.row.failed'], 'Couldn’t save that. It is back to {previous}.');
    assert.strictEqual(en['settingsRedesign.search.results.other'], '{n} results');
    assert.strictEqual(en['settingsRedesign.members.group'], '{role} — {n}');
    assert.strictEqual(en['settingsRedesign.about.versionValue'], 'Dilla {version} · {os}');
  });

  it('sections: the doc names its plan copy, and each key it names exists once and is not a design-copy pair', () => {
    const start = doc.indexOf('## Plan copy, not design copy\n');
    assert.ok(start >= 0);
    const section = doc.slice(start);
    const named = [...section.matchAll(/^- `([a-zA-Z][\w.]*)`$/gm)].map(m => m[1]);
    assert.ok(named.length > 0);
    assert.strictEqual(new Set(named).size, named.length, 'no key is named twice');
    for (const key of named) {
      assert.ok(key in settingsRedesign, `${key}: not in settingsRedesign.ts`);
      assert.ok(key.startsWith(PREFIX), key);
    }
    assert.doesNotMatch(section, /='/, 'the plan-copy list names keys only; the values are under "## Copy"');
    for (const key of ['emojiGifs.removeKey.title', 'emojiGifs.removeKey.body', 'keyboard.openSearchAlt'] as const) {
      assert.ok(named.includes(PREFIX + key), `${key} is plan copy (O1, O3)`);
    }
  });
});
