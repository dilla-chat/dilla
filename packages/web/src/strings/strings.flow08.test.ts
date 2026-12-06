// @vitest-environment node
import { describe, it, expect } from 'vitest';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
// @ts-expect-error the copy lint is a plain .mjs script without types
import { FORBIDDEN } from '../../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 08 (v0.1.0-web3.4, server admin and moderation)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../../docs/design/flows/08-server-admin.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-08 copy key equals en.ts byte for byte, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    for (const [key, value] of pairs) expect(table[key], key).toBe(value);
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) expect(f.re.test(value), `${key}: ${f.word}`).toBe(false);
    }
    const listed = new Set(pairs.map(([key]) => key));
    const added = Object.keys(en).filter(k => /^(admin|members|mod|removed)\./.test(k));
    expect(added.filter(k => !listed.has(k))).toEqual([]);
    // Provider removal retired 20 setup and callback copy entries; Bot v2 Task 23 retired the 32 AutoModeration
    // entries and the moderation log's two journal states (waiting, blocked).
    // Batch 4 (Task 8) adds the moderation log's nine voice-action keys; Task 10's fix round its voice error, voice
    // unavailable and deleted-channel keys. gpui13 adds the slug rules of a text channel's name (nameHintSlug).
    // Releases task 10 adds the nine admin.releases.* keys of the Releases channel setting.
    expect(pairs.length).toBe(377);
  });
  it('sections: States, Keyboard map, Focus rules and Announcements have content, and States has 13 or more rows', () => {
    const body = (title: string) => {
      const start = doc.indexOf(`## ${title}\n`);
      expect(start, title).toBeGreaterThanOrEqual(0);
      const rest = doc.slice(start + title.length + 4);
      const next = rest.indexOf('\n## ');
      return (next < 0 ? rest : rest.slice(0, next)).trim();
    };
    for (const title of ['States', 'Keyboard map', 'Focus rules', 'Announcements']) expect(body(title).length, title).toBeGreaterThan(0);
    const rows = body('States').split('\n').filter(l => l.startsWith('|') && !/^\|[-| ]+\|$/.test(l));
    expect(rows.length - 1).toBeGreaterThanOrEqual(13);
  });
});
