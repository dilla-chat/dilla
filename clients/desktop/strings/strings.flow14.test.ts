import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 14 (v0.1.0-web3.9, layout grammar, Discord layout and the built-in AFK channel)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/14-layout-grammar-and-afk.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-14 copy key equals en.ts byte for byte, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(pairs.length, 63);
    // M2 (Jonas): a call cut because AFK was chosen on another device says so, calmly.
    assert.strictEqual(table['afk.elsewhere'], 'You went AFK on another device.');
    // AW5/AW6 fix round 1: the AFK page's button, its away line, its empty roster, and a refused away mark.
    assert.strictEqual(table['afk.go'], 'Go AFK');
    assert.strictEqual(table['afk.title.you'], 'You are away');
    assert.strictEqual(table['afk.title.nobody'], 'Nobody is away');
    assert.strictEqual(table['afk.failed'], 'Could not go AFK. Try again.');
    // AW6: the AFK channel hosts no call, so its stage line and the failed move's join are gone; `afk.away` is new.
    assert.strictEqual(table['afk.away'], 'away');
    assert.strictEqual(table['afk.stage.muted'], undefined);
    assert.strictEqual(table['afk.moved.join'], undefined);
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    // The curly apostrophe U+2019, pinned by code point so a straight one goes red in en.ts and in the flow.
    assert.strictEqual(table['afk.channel.note'].codePointAt(18), 0x2019);
    assert.strictEqual(table['afk.channel.note'], 'This is the server’s AFK channel. Nobody is connected here; people who are away are listed.');
    assert.strictEqual(pairs.find(([key]) => key === 'layout.ptt.tag')?.[1], 'PTT');
    assert.strictEqual(en['layout.ptt.tag'], 'PTT');
    assert.strictEqual(pairs.find(([key]) => key === 'afk.channel.note')?.[1], 'This is the server’s AFK channel. Nobody is connected here; people who are away are listed.');
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    const listed = new Set(pairs.map(([key]) => key));
    // Keys added after flow 14 by a desktop fix, not part of the flow's copy: afk.awayPerson is how a screen reader reads
    // a person row under the desktop's AFK row (live bug T8, 2026-12-04).
    const later = new Set(['afk.awayPerson']);
    const added = Object.keys(en).filter(k => /^(afk|layout|home)\./.test(k));
    assert.deepStrictEqual(added.filter(k => !listed.has(k) && !later.has(k)), []);
    for (const key of later) assert.notStrictEqual(table[key], undefined, key);
  });
  it('sections: States, Keyboard map, Focus rules and Announcements have content, and States has 20 or more rows', () => {
    const body = (title: string) => {
      const start = doc.indexOf(`## ${title}\n`);
      assert.ok(start >= 0, title);
      const rest = doc.slice(start + title.length + 4);
      const next = rest.indexOf('\n## ');
      return (next < 0 ? rest : rest.slice(0, next)).trim();
    };
    for (const title of ['States', 'Keyboard map', 'Focus rules', 'Announcements']) assert.ok(body(title).length > 0, title);
    const keyboard = body('Keyboard map');
    assert.ok(keyboard.includes('`aria-expanded`'));
    assert.ok(keyboard.includes('Ctrl+End'));
    const states = body('States');
    assert.ok(!states.includes('listen-only'));
    assert.ok(states.includes('`afk.away`'));
    assert.ok(body('Announcements').includes('Moved to'));
    const rows = states.split('\n').filter(l => l.startsWith('|') && !/^\|[-| ]+\|$/.test(l));
    assert.ok(rows.length - 1 >= 20);
  });
  const LOWER: readonly string[] = [
    'afk.timeout.label',
    'afk.away',
    'layout.members.online',
    'layout.members.offline',
    'layout.log.jump',
    'layout.log.today',
    'layout.log.yesterday',
    'layout.header.more',
    'layout.category.add',
    'layout.rail.add',
    'layout.add.title',
    'layout.add.join',
    'layout.add.create',
  ];
  it('the presence sections are bare words: the member list draws the count', () => {
    const table = en as Readonly<Record<string, string>>;
    assert.strictEqual(table['layout.members.online'], 'online');
    assert.strictEqual(table['layout.members.offline'], 'offline');
    assert.strictEqual(pairs.find(([key]) => key === 'layout.members.online')?.[1], 'online');
  });
  it('the profile card words are lower case and match the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    const want = { owner: 'owner', you: 'you', roles: 'roles', close: 'close', bot: 'bot', manageRoles: 'edit roles', formerMember: 'former member' };
    for (const [k, v] of Object.entries(want)) {
      assert.strictEqual(table[`layout.profile.${k}`], v);
      assert.strictEqual(pairs.find(([key]) => key === `layout.profile.${k}`)?.[1], v);
    }
  });
  it('the presence words of the member list and the card are lower case and match the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    const want = { online: 'online', idle: 'idle', dnd: 'do not disturb', offline: 'offline', invisible: 'invisible' };
    for (const [k, v] of Object.entries(want)) {
      assert.strictEqual(table[`presence.${k}`], v);
      assert.strictEqual(pairs.find(([key]) => key === `presence.${k}`)?.[1], v);
    }
  });
  it('chrome: the lower-case chrome keys are lower case', () => {
    const table = en as Readonly<Record<string, string>>;
    // Ruling AA: home.tab is the prototype's "Home".
    assert.strictEqual(LOWER.length, 13);
    for (const key of LOWER) assert.strictEqual(table[key], table[key].toLowerCase(), key);
  });
});
