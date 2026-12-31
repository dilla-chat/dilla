import { describe, it } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { FORBIDDEN } from '../../../scripts/check-ui-copy.mjs';
import { en } from './en.ts';

describe('flow 09 (v0.1.0-web3.5, roles and private channels)', () => {
  const doc = readFileSync(fileURLToPath(new URL('../../../docs/design/flows/09-roles-and-private-channels.md', import.meta.url)), 'utf8');
  const copy = doc.slice(doc.indexOf('## Copy'));
  const pairs = [...copy.matchAll(/`([a-zA-Z][\w.]*)='([^`]*)'`/g)].map(m => [m[1], m[2]] as const);
  it('strings: every flow-09 copy key equals en.ts byte for byte, and every new key is in the flow', () => {
    const table = en as Readonly<Record<string, string>>;
    for (const [key, value] of pairs) assert.strictEqual(table[key], value, key);
    for (const [key, value] of pairs) {
      for (const f of FORBIDDEN as { word: string; re: RegExp }[]) assert.strictEqual(f.re.test(value), false, `${key}: ${f.word}`);
    }
    assert.strictEqual(pairs.length, 280); // A2 of 2026-12-29: chperm.privacyUnknown(Header); moderation task 2.1: the rows of a channel's grid (perm.channel.*) and chperm.toRoles.*; emoji final fixes D11: mention.person.a11y; soundboard Task 5: perm.manageSounds(.hint), perm.useSoundboard(.hint); live bugs Task 14: mention.unknownUser; Part C wave 4: perm.shareHistory(.hint); releases-access-reactions Task 6: the channel access picker (22 chperm.access.* keys, plus chperm.advanced and chperm.custom); Task 8 fix: chperm.access.addExcept; follow-ups 3: chperm.access.searchLimit
    const listed = new Set(pairs.map(([key]) => key));
    const added = Object.keys(en).filter(k => /^(roles|perm|chperm|mention|serverNotify)\./.test(k));
    assert.deepStrictEqual(added.filter(k => !listed.has(k)), []);
  });
  // The role editor tags the permissions of NO_EFFECT (dilla-desktop/src/screens/members/roles.rs) "No effect yet" and
  // draws every other permission with its own hint. A permission the server or the apps enforce must not be described
  // as doing nothing: an admin would grant it believing so.
  it('a_live_permission_has_a_hint_that_says_what_it_does', () => {
    const rust = readFileSync(fileURLToPath(new URL('../dilla-desktop/src/screens/members/roles.rs', import.meta.url)), 'utf8');
    const list = rust.match(/pub const NO_EFFECT: \[PermKey; \d+\] = \[([^\]]*)\];/);
    assert.ok(list, 'roles.rs declares NO_EFFECT');
    // PermKey::key() spells a variant in lower camel case (`AuditLog` is `auditLog`); the table must know each one.
    const noEffect = [...list[1].matchAll(/PermKey::(\w+)/g)].map(m => m[1].charAt(0).toLowerCase() + m[1].slice(1));
    const table = en as Readonly<Record<string, string>>;
    for (const key of noEffect) assert.ok(`perm.${key}` in table && `perm.${key}.hint` in table, key);
    const hints = Object.keys(table).filter(k => /^perm\.[A-Za-z]+\.hint$/.test(k));
    assert.ok(hints.length >= 29, 'every permission has a hint');
    const live = hints.filter(k => !noEffect.includes(k.slice('perm.'.length, -'.hint'.length)));
    assert.deepStrictEqual(live.filter(k => table[k] === 'Has no effect in this version.'), []);
  });
  // Manage messages, Mute members and Move members are drawn in the role editor and as rows of a channel's permission
  // grid, so each hint says what a channel's settings do to it. The server decides Manage messages and Move members for
  // the channel the action happens in (internal/api/moderation_removal.go, voicemod.go). A server mute follows the
  // member into every channel, so a channel can only take Mute members away and its allow gives nothing.
  it('a_moderation_hint_says_what_a_channel_can_change', () => {
    const table = en as Readonly<Record<string, string>>;
    for (const key of ['perm.manageMessages.hint', 'perm.move.hint']) {
      assert.match(table[key], /, unless a channel’s settings say otherwise\.$/, key);
    }
    assert.match(table['perm.mute.hint'], /; a channel’s settings can take this away there, but cannot give it\.$/);
    for (const key of ['perm.manageMessages.hint', 'perm.mute.hint', 'perm.move.hint']) {
      assert.doesNotMatch(table[key], /whatever/, key);
      assert.strictEqual((table[key].match(/[.!?](\s|$)/g) ?? []).length, 1, `${key} is one sentence`);
    }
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
    const rows = body('States').split('\n').filter(l => l.startsWith('|') && !/^\|[-| ]+\|$/.test(l));
    assert.ok(rows.length - 1 >= 20);
  });
  const LOWER: readonly string[] = [
    'roles.tab', 'roles.new', 'roles.edit', 'roles.up',
    'roles.down', 'roles.delete', 'roles.locked', 'roles.menu.assign',
    'roles.editor.hoist', 'roles.editor.mentionable', 'roles.color.none', 'roles.color.red',
    'roles.color.orange', 'roles.color.amber', 'roles.color.green', 'roles.color.teal',
    'roles.color.cyan', 'roles.color.blue', 'roles.color.indigo', 'roles.color.purple',
    'roles.color.pink', 'roles.color.brown', 'roles.color.grey', 'roles.color.custom',
    'perm.view', 'perm.send', 'perm.manageMessages', 'perm.pin',
    'perm.attach', 'perm.react', 'perm.history', 'perm.connect',
    'perm.speak', 'perm.video', 'perm.screen', 'perm.invite',
    'perm.kick', 'perm.ban', 'perm.manageChannels', 'perm.manageRoles',
    'perm.manageServer', 'perm.auditLog', 'perm.everyone', 'perm.slowmode',
    'perm.admin', 'perm.mute', 'perm.move', 'perm.nicknames',
    'perm.allow', 'perm.inherit', 'perm.deny', 'chperm.private',
    'chperm.add', 'chperm.remove', 'chperm.privateTag', 'chperm.member',
    'chperm.create.private', 'serverNotify.mode.default', 'serverNotify.mode.all', 'serverNotify.mode.mentions',
    'serverNotify.mode.nothing', 'serverNotify.mute', 'serverNotify.suppressEveryone',
  ];
  it('chrome: 63 lower-case keys are pinned', () => { assert.strictEqual(LOWER.length, 63); });
// Signal task 10 fix round 1 (Jonas, prototype wins): settings chrome follows the prototype's sentence case.
  it('chrome: the pinned chrome keys keep their case (lower case, or the settings sentence case of Signal task 10)', () => {
    const table = en as Readonly<Record<string, string>>;
    for (const key of LOWER) {
      const value = table[key];
      assert.strictEqual(value, /^(perm|serverNotify)\./.test(key) && !/^perm\.group\./.test(key) ? value.charAt(0).toUpperCase() + value.slice(1).toLowerCase() : value.toLowerCase(), key);
    }
  });
});
