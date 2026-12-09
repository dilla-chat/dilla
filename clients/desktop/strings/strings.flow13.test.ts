import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 13 (v0.1.0-web3.8, desktop call, shell and sign-in order)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/13-desktop-call-and-sign-in-order.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-13 copy key equals en.ts byte for byte, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(pairs.length, 10); // web3.8 SIGNIN-W fix round 1: signin.key.body joins the list; FX-misc: panel.status.
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    // The curly apostrophe U+2019, pinned by code point so a straight one goes red in en.ts and in the flow.
    assert.strictEqual(table['stage.screen'].codePointAt(6), 0x2019);
    assert.strictEqual(table['stage.screen'], '{name}\u2019s screen');
    assert.strictEqual(pairs.find(([key]) => key === 'stage.screen')?.[1], '{name}\u2019s screen');
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    const listed = new Set(pairs.map(([key]) => key));
    const added = Object.keys(en).filter(k => /^(enrol|reload|pane|panel|stage)\./.test(k));
    assert.deepStrictEqual(added.filter(k => !listed.has(k)), []);
  });
  it('sections: States, Keyboard map, Focus rules and Announcements have content, and States has 15 or more rows', () => {
    const body = (title: string) => {
      const start = doc.indexOf(`## ${title}\n`);
      assert.ok(start >= 0, title);
      const rest = doc.slice(start + title.length + 4);
      const next = rest.indexOf('\n## ');
      return (next < 0 ? rest : rest.slice(0, next)).trim();
    };
    for (const title of ['States', 'Keyboard map', 'Focus rules', 'Announcements']) assert.ok(body(title).length > 0, title);
    const keyboard = body('Keyboard map');
    assert.ok(keyboard.includes('ArrowLeft widens it'));
    assert.ok(keyboard.includes('`.d-user-panel`'));
    assert.ok(keyboard.includes('`aria-keyshortcuts`'));
    assert.ok(body('States').includes('without the "+"'));
    assert.ok(body('Announcements').includes('`aria-pressed` carries both'));
    const rows = body('States').split('\n').filter(l => l.startsWith('|') && !/^\|[-| ]+\|$/.test(l));
    assert.ok(rows.length - 1 >= 15);
  });
  const LOWER: readonly string[] = [
    'reload.action',
    'pane.resize.sidebar',
    'pane.resize.aside',
    'panel.region',
    'panel.settings',
    'panel.status',
    'stage.fullscreen',
  ];
  it('chrome: the lower-case chrome keys are lower case', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(LOWER.length, 7);
    for (const key of LOWER) assert.strictEqual(table[key], table[key].toLowerCase(), key);
  });
});
