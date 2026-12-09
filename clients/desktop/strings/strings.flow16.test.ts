import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 16 (the GIF picker and the server’s Giphy setting, E8)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/16-gif-picker.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.-]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-16 copy key equals en.ts byte for byte, and every gif key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(pairs.length, 45);
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    for (const [key, value] of pairs) {
      // Jonas 2026-10-31 explicitly requires the privacy disclosure; these two keys live in the lint-allowed privacy module.
      if (key === 'gif.dm.notice' || key === 'gif.dm.hint') continue;
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    const listed = new Set(pairs.map(([key]) => key));
    assert.deepStrictEqual(Object.keys(en).filter(k => k.startsWith('gif.') && !listed.has(k)), []);
  });
  it('the words are lower case except the attribution Giphy asks for, the Giphy product name, the hint sentence and the sending line and its toast (Jonas 2026-11-26)', () => {
    const table = en as Readonly<Record<string, string>>;
    for (const [key, value] of pairs) {
      if (key === 'gif.powered') assert.strictEqual(value, 'VIA GIPHY');
      else if (key.startsWith('gif.dm.') || key === 'gif.unavailable' || key === 'gif.sending' || key === 'gif.notSent' || key === 'gif.settings.title' || key === 'gif.settings.hint' || key === 'gif.search.placeholder') assert.strictEqual(value[0], value[0]?.toUpperCase(), key);
      else assert.strictEqual(value, value.toLowerCase(), key);
    }
    assert.strictEqual(table['gif.powered'], 'VIA GIPHY');
  });
  it('sections: States, Keyboard map, Focus rules and Announcements have content', () => {
    const body = (title: string) => {
      const start = doc.indexOf(`## ${title}\n`);
      assert.ok(start >= 0, title);
      const rest = doc.slice(start + title.length + 4);
      const next = rest.indexOf('\n## ');
      return (next < 0 ? rest : rest.slice(0, next)).trim();
    };
    for (const title of ['States', 'Keyboard map', 'Focus rules', 'Announcements']) assert.ok(body(title).length > 0, title);
    assert.ok(body('Keyboard map').includes('`aria-expanded`'));
    assert.ok(body('Focus rules').includes('Escape'));
    assert.ok(body('States').includes('no Giphy key'));
    assert.ok(body('States').includes('never shown again'));
    assert.ok(body('States').includes('direct message'));
  });
});
