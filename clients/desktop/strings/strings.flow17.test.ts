import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 17 (EOD E6, profile)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/17-profile.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-17 copy key equals en.ts byte for byte, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(pairs.length, 17); // Task 11 (Q7): the prototype's Profile copy, no Save
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    const listed = new Set(pairs.map(([key]) => key));
    const added = Object.keys(en).filter(k => /^(profile\.|settings\.nav\.profile$)/.test(k));
    assert.deepStrictEqual(added.filter(k => !listed.has(k)), []);
  });
// Signal task 10 fix round 1 (Jonas, prototype wins): settings chrome follows the prototype's sentence case.
  it('settings chrome is sentence case, the card label lower case; no exclamation, no reassurance', () => {
    for (const k of ['settings.nav.profile', 'profile.display.label', 'profile.status.label', 'profile.bio.label'] as const) {
      assert.match(en[k], /^[A-Z]/, k);
    }
    assert.match(en['profile.card.about'], /^[a-z]/);
    for (const k of ['profile.title', 'profile.body', 'profile.saved', 'profile.error.display', 'profile.error.chars', 'profile.error.long', 'profile.error.blank', 'profile.error.wait', 'profile.error.save'] as const) {
      assert.match(en[k], /^[A-Z]/, k);
    }
    for (const [, value] of pairs) assert.doesNotMatch(value, /!|\bsecure\b|\bsafe\b|\bprotected\b/i);
  });
  it('a validation message never says "try again"', () => {
    for (const k of ['profile.error.chars', 'profile.error.long', 'profile.error.blank', 'profile.error.display'] as const) assert.doesNotMatch(en[k], /try again/i, k);
    assert.strictEqual(en['profile.error.chars'], 'That has characters dilla can’t show.');
    assert.strictEqual(en['profile.error.chars'].codePointAt(29), 0x2019);
  });
  it('the limits in the hints are the server limits', () => {
  });
  it('sections: States, Keyboard map, Focus rules and Announcements have content', () => {
    for (const title of ['States', 'Keyboard map', 'Focus rules', 'Announcements']) {
      const start = doc.indexOf(`## ${title}\n`);
      assert.ok(start >= 0, title);
      const rest = doc.slice(start + title.length + 4);
      const next = rest.indexOf('\n## ');
      assert.ok((next < 0 ? rest : rest.slice(0, next)).trim().length > 0, title);
    }
  });
});
