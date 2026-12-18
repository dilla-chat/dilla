import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';
import { privacy } from './privacy.ts';

describe('flow 20 (connection statistics)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/20-connection-stats.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-20 copy key equals en.ts byte for byte, and no key is missing from the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    const own = Object.keys(en).filter(k => k.startsWith('voice.stats.'));
    assert.strictEqual(own.length, pairs.length);
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    const listed = new Set(pairs.map(([key]) => key));
    assert.deepStrictEqual(own.filter(k => !listed.has(k)), []);
  });
  // F10: a protection claim lives only in privacy.ts, the one reviewed file, which check-ui-copy exempts as well.
  const reviewed = new Set(Object.keys(privacy));
  it('strings: the protection rows live in privacy.ts', () => {
    for (const key of ['voice.stats.row.encryption', 'voice.stats.row.decryptFailed', 'voice.stats.e2ee', 'voice.stats.paused']) {
      assert.ok(reviewed.has(key), key);
    }
  });
  it('strings: no flow-20 value uses a forbidden UI word', () => {
    for (const [key, value] of pairs) {
      if (reviewed.has(key)) continue;
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
  });
});
