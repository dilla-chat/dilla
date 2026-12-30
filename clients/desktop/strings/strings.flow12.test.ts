import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 12 (v0.1.0-web3.7, phone shell)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/12-phone-shell.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  // The phone shell was the browser client's and is removed with it: its tab bar, pushed headers and You tab. The keys the
  // desktop shares with it stay.
  const phoneOnly: readonly string[] = ['nav.tabs.label', 'nav.tab.servers', 'nav.tab.activity', 'nav.tab.you', 'nav.tab.unread',
    'nav.back', 'nav.server.menu', 'nav.channel.menu', 'you.title', 'you.connected', 'you.connectedNoPing', 'you.connecting',
    'you.offline', 'you.device', 'you.deviceUnknown', 'you.settings'];
  it('strings: every flow-12 copy key equals en.ts byte for byte, but the phone shell\'s own are gone, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(pairs.length, 53); // A1 of 2026-12-29: the four nav.link.unconfirmed keys; Task 11 (Q3): the prototype's Activity and You copy; batch 4 adds the mentions tab and its unread copy; alpha.52 says why a row is there and what it holds
    for (const [key, value] of pairs) assert.strictEqual(table[key], phoneOnly.includes(key) ? undefined : value, key);
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    const listed = new Set(pairs.map(([key]) => key));
    const added = Object.keys(en).filter(k => /^(nav|activity|you|signIn)\./.test(k));
    assert.deepStrictEqual(added.filter(k => !listed.has(k)), []);
  });
  it('sections: States, Keyboard map, Focus rules and Announcements have content, and States has 14 or more rows', () => {
    const body = (title: string) => {
      const start = doc.indexOf(`## ${title}\n`);
      assert.ok(start >= 0, title);
      const rest = doc.slice(start + title.length + 4);
      const next = rest.indexOf('\n## ');
      return (next < 0 ? rest : rest.slice(0, next)).trim();
    };
    for (const title of ['States', 'Keyboard map', 'Focus rules', 'Announcements']) assert.ok(body(title).length > 0, title);
    const rows = body('States').split('\n').filter(l => l.startsWith('|') && !/^\|[-| ]+\|$/.test(l));
    assert.ok(rows.length - 1 >= 14);
  });
  const LOWER: readonly string[] = [
    'nav.call.open',
    'activity.mention',
  ];
  it('chrome: the lower-case chrome keys are lower case', () => {
    const table = en as Readonly<Record<string, string>>;
    // Task 11 (Q3): the Activity copy is the prototype's ("Activity", "Direct message").
    assert.strictEqual(LOWER.length, 2);
    for (const key of LOWER) assert.strictEqual(table[key], table[key].toLowerCase(), key);
  });
  it('the Activity empty title is a short sentence-case title, not the sentence under it', () => {
    assert.strictEqual(en['activity.emptyTitle'], 'Nothing new');
    assert.ok(en['activity.empty'].includes(en['activity.emptyTitle']));
  });
});
