import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';
import { applyOverrides, browserLeaks, entries, leaks, rustString, stale } from './gen-gpui-strings.mjs';

const DIR = join(resolve(dirname(fileURLToPath(import.meta.url)), '..'), 'clients', 'desktop', 'strings');

test('strings_generator_is_fresh: the committed strings.rs is what the generator writes', async () => {
  assert.equal(await stale(), false, 'stale: run node scripts/gen-gpui-strings.mjs');
});

test('every_ts_key_present: each key written in a strings file is in the generated table', async () => {
  const have = new Set((await entries()).map(([k]) => k));
  const written = new Set();
  for (const f of readdirSync(DIR)) {
    if (!f.endsWith('.ts') || f.endsWith('.test.ts') || f === 'index.ts' || f === 'en.ts') continue;
    // A key is written quoted ('a.b' or "a.b") or bare (save); a file the generator prefixes (settingsEditing.ts) is
    // checked under its prefix.
    const prefix = f === 'settingsEditing.ts' ? 'settings.editing.' : '';
    for (const m of readFileSync(join(DIR, f), 'utf8').matchAll(/^\s*(?:'([^']+)'|"([^"]+)"|([A-Za-z_$][\w$]*))\s*:/gm)) written.add(prefix + (m[1] ?? m[2] ?? m[3]));
  }
  assert.ok(written.size > 1000);
  assert.ok(written.has('settings.editing.keepEditing'), 'bare keys are read');
  const missing = [...written].filter((k) => !have.has(k));
  assert.deepEqual(missing, []);
});

test('rust literals escape what Rust reads differently', () => {
  assert.equal(rustString('a"b\\c\n'), '"a\\"b\\\\c\\n"');
  assert.equal(rustString('it’s {n}'), '"it’s {n}"');
  assert.equal(rustString('\u0001'), '"\\u{1}"');
});

test('desktop overrides replace the web copy and keep its placeholders', async () => {
  const table = new Map(await entries());
  assert.equal(table.get('boot.error.detail'), 'Error {code}. Reload to try again, or switch to another instance.');
  assert.equal(table.get('search.note'), 'Searches messages held on this device');
  assert.deepEqual(applyOverrides({ a: 'x {n}' }, { a: 'y {n}' }), { a: 'y {n}' });
  assert.throws(() => applyOverrides({ a: 'x' }, { b: 'y' }), /no web key b/);
  assert.throws(() => applyOverrides({ a: 'x {n}' }, { a: 'y {m}' }), /changes its placeholders/);
});

test('copy_pass: sentence case, one name per action, Dilla in sentences, placeholders kept', async () => {
  const table = new Map(await entries());
  const names = ['members.menu.compare', 'voice.pausedAction'];
  for (const k of names) assert.equal(table.get(k), 'Compare safety numbers');
  assert.equal(table.get('privacy.compare'), 'Compare safety numbers with {name}');
  for (const [k, v] of [['shell.log.earlier', 'Load earlier'], ['shell.pins.jump', 'Go to message'], ['shell.message.unpin', 'Unpin'],
    ['shell.banner.dismiss', 'Dismiss'], ['layout.add.title', 'Add a server'], ['layout.add.join', 'Join a server'],
    ['layout.add.create', 'New server'], ['shell.pins.open', 'Pinned messages'], ['admin.channel.open', 'Edit channel'],
    ['invite.copy', 'Copy link'], ['chperm.create.private', 'Private channel'], ['admin.channels.noCategory', 'No category'],
    ['slow.off', 'Off'], ['workspace.selfRoles', 'Self-service roles'], ['privacy.showQr', 'Show QR code'],
    ['privacy.hideQr', 'Hide QR code'], ['boot.error.status', 'Dilla could not start']]) assert.equal(table.get(k), v, k);
  assert.equal(table.get('admin.bot.welcomeSettings.tokens'), 'Available placeholders: {member}, {server}, {channel}.');
  assert.equal(table.get('devices.subOwn'), 'active now · {id}');
  assert.ok(!/\/remind/.test(table.get('reminder.emptyUpcoming')));
  for (const [k, v] of table) if (k.startsWith('serverSettings.bot.cap.') && k.endsWith('.hint')) assert.match(v, /^[A-Z]/, k);
  // Only the welcome tokens may bring braces the web's copy lacks.
  assert.deepEqual(applyOverrides({ a: 'x' }, { a: 'y {member}' }, new Set(['a'])), { a: 'y {member}' });
});

/** The Rust the desktop ships under `root`: every `.rs` file but the generated table, build output and test files. */
function shippedRust(root) {
  let src = '';
  const walk = (d) => {
    for (const f of readdirSync(d, { withFileTypes: true })) {
      if (f.name === 'target' || f.name === 'strings.rs' || (f.isDirectory() && f.name === 'tests')) continue;
      const p = join(d, f.name);
      if (f.isDirectory()) walk(p);
      else if (f.name.endsWith('.rs')) src += readFileSync(p, 'utf8');
    }
  };
  walk(root);
  return src;
}

test('shipped_rust: a key quoted only under tests/ is not read by the desktop', () => {
  const root = mkdtempSync(join(tmpdir(), 'gpui-strings-'));
  try {
    mkdirSync(join(root, 'crate', 'src'), { recursive: true });
    mkdirSync(join(root, 'crate', 'tests'), { recursive: true });
    writeFileSync(join(root, 'crate', 'src', 'a.rs'), 't("a.shipped");');
    writeFileSync(join(root, 'crate', 'tests', 'b.rs'), 't("a.testOnly");');
    const src = shippedRust(root);
    assert.ok(src.includes('"a.shipped"'));
    assert.ok(!src.includes('"a.testOnly"'), 'test files ship no UI');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test('no_web_wording_on_the_desktop: no key the desktop reads names the browser, a tab or a page reload', async () => {
  const table = new Map(await entries());
  const desktop = join(resolve(dirname(fileURLToPath(import.meta.url)), '..'), 'clients', 'desktop');
  const src = shippedRust(desktop);
  // These name the system browser the desktop really opens (passkeys, single sign-on, the web app), or tab characters.
  const allowed = /^(factorSignin\.|factor\.passkey\.body$|factor\.error\.desktopUnsupported$|factorSettings\.stepUp\.passkeyUnsupported$|.*\.(topic|name|reason)Control$|create\.name\.control$)/;
  const web = /\bbrowsers?\b|\btabs?\b|reload the page|\bthis site\b/i;
  const hits = [...table].filter(([k, v]) => !allowed.test(k) && web.test(v.replace(/\{[A-Za-z]+\}/g, "")) && src.includes(`"${k}"`)).map(([k]) => k);
  assert.deepEqual(hits, []);
});

test('the passkey copy says system and device, not browser', async () => {
  const table = new Map(await entries());
  assert.equal(table.get('factor.passkey.body'), 'Your system asks where to keep the passkey: on this computer, your phone or a security key. Keep it on this computer only if no one else uses it.');
  assert.equal(table.get('factorSignin.passkey.unusable'), 'This device cannot use passkeys here. Use a backup code instead, or sign in from a device that can.');
});

test('the browser guard refuses a quoted browser key with no override and not on the list', async () => {
  const en = { 'a.x': 'Open your browser', 'a.y': 'Open your browser', 'a.z': 'Open your browser', 'a.w': 'Nothing', 'a.unquoted': 'A Browser' };
  const text = 'f("a.x"); f("a.y"); f("a.z"); f("a.w");';
  assert.deepEqual(leaks(en, { 'a.y': 'Open your system' }, text, ['a.z']), ['a.x']);
  assert.deepEqual(await browserLeaks(), [], 'the desktop as committed has no leak');
});
