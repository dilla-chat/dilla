import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { readIdentity, storePage, storeVersion, validateIdentity, webPage } from './store-identity.mjs';

const COMMITTED = {
  name: 'JonasThim.Dilla',
  publisher: 'CN=EC839A6F-2365-4091-828C-63A539583F7E',
  publisherDisplayName: 'Jonas Thim',
  familyName: 'JonasThim.Dilla_xzwwtnqghrg0p',
  appId: 'Dilla',
  productId: '9MVL8G660SP7',
  listed: false,
};
const tuple = (v) => storeVersion(v).split('.').map(Number);
/** Lexicographic comparison of two version tuples. */
const compare = (a, b) => { for (let i = 0; i < a.length; i++) if (a[i] !== b[i]) return a[i] - b[i]; return 0; };

test('store_version_maps_every_stage', () => {
  assert.equal(storeVersion('0.2.0-alpha.39'), '2.0.39.0');
  assert.equal(storeVersion('0.2.0-beta.1'), '2.0.301.0');
  assert.equal(storeVersion('0.2.0-rc.2'), '2.0.602.0');
  assert.equal(storeVersion('0.2.0'), '2.0.999.0');
  assert.equal(storeVersion('0.3.0'), '3.0.999.0');
  assert.equal(storeVersion('1.0.0'), '100.0.999.0');
  assert.equal(storeVersion('0.2.1-alpha.1'), '2.1.1.0');
  assert.equal(storeVersion('0.3.0-alpha.1'), '3.0.1.0');
  assert.equal(storeVersion('0.2.0-alpha.299'), '2.0.299.0');
  assert.equal(storeVersion('0.2.65535'), '2.65535.999.0');
});

test('store_version_is_monotonic', () => {
  const list = ['0.2.0-alpha.38', '0.2.0-alpha.299', '0.2.0-beta.1', '0.2.0-rc.1', '0.2.0', '0.2.1-alpha.1', '0.2.1', '0.2.10', '0.3.0-alpha.1', '0.3.0', '0.99.0', '1.0.0-alpha.1', '1.0.0', '1.2.3'];
  for (let i = 1; i < list.length; i++) assert.ok(compare(tuple(list[i - 1]), tuple(list[i])) < 0, `${list[i - 1]} < ${list[i]}`);
  for (const v of list) assert.ok(tuple(v)[0] > 0 && tuple(v)[3] === 0, `${v}: first part above 0, fourth part 0`);
});

test('store_version_refuses_out_of_range', () => {
  for (const v of ['0.2.0-alpha.300', '0.0.5', '0.2.65536', '0.2.0-dev.1', '0.2', '656.0.0', '0.2.0-alpha.01', '0.2.0-beta.300', '0.100.0']) {
    assert.throws(() => storeVersion(v), undefined, v);
  }
});

test('the_committed_identity_is_valid_and_exact', () => {
  assert.deepEqual(readIdentity(), COMMITTED);
  assert.equal(storePage(COMMITTED), 'ms-windows-store://pdp/?productid=9MVL8G660SP7');
  assert.equal(webPage(COMMITTED), 'https://apps.microsoft.com/detail/9MVL8G660SP7');
});

test('validate_rejects', () => {
  assert.deepEqual(validateIdentity(COMMITTED), []);
  const bad = (patch) => validateIdentity({ ...COMMITTED, ...patch });
  assert.ok(bad({ publisher: 'CN=ec839a6f-2365-4091-828c-63a539583f7e' }).length > 0, 'lowercase GUID');
  assert.ok(bad({ productId: '9MVL8G660SP' }).length > 0, '11-character product id');
  assert.ok(bad({ familyName: 'Other.Dilla_xzwwtnqghrg0p' }).length > 0, 'family without name_');
  assert.ok(bad({ extra: 1 }).length > 0, 'extra key');
  assert.ok(bad({ listed: 'false' }).length > 0, 'listed as a string');
  assert.ok(bad({ appId: '1Dilla' }).length > 0, 'appId starting with a digit');
});

test('the manifest template uses exactly the five tokens the package script fills', () => {
  const template = readFileSync(fileURLToPath(new URL('../clients/desktop/packaging/windows/AppxManifest.xml.in', import.meta.url)), 'utf8');
  const tokens = [...new Set(template.match(/@[A-Z_]+@/g))].sort();
  assert.deepEqual(tokens, ['@APP_ID@', '@NAME@', '@PUBLISHER@', '@PUBLISHER_DISPLAY_NAME@', '@VERSION@']);
  const script = readFileSync(fileURLToPath(new URL('./desktop-gpui-package-msix.ps1', import.meta.url)), 'utf8');
  for (const t of tokens) assert.ok(script.includes(`'${t}'`), `${t} is filled by the package script`);
  assert.ok(!/-alpha\\\./.test(script), 'the mapping is the one authority on which versions are accepted');
  assert.ok(!/FullName\)/.test(script.split('\n').filter((l) => l.includes('Write-Host')).join('\n')), 'no full path in the log');
  assert.match(template, /<uap3:AppExecutionAlias>\s*<desktop:ExecutionAlias Alias="dilla\.exe" \/>/);
});

test('the CLI prints versions and fields and writes the github outputs', () => {
  const script = fileURLToPath(new URL('./store-identity.mjs', import.meta.url));
  const run = (args, env = {}) => spawnSync(process.execPath, [script, ...args], { encoding: 'utf8', env: { ...process.env, ...env } });
  assert.equal(run(['version', '0.2.0-alpha.39']).stdout, '2.0.39.0\n');
  assert.equal(run(['field', 'appId']).stdout, 'Dilla\n');
  assert.notEqual(run(['version', '0.0.5']).status, 0);
  const dir = mkdtempSync(join(tmpdir(), 'dilla-store-'));
  try {
    const out = join(dir, 'out');
    assert.equal(run(['github-output'], { GITHUB_OUTPUT: out }).status, 0);
    assert.equal(readFileSync(out, 'utf8'), 'listed=false\nproduct_id=9MVL8G660SP7\nweb_page=https://apps.microsoft.com/detail/9MVL8G660SP7\n');
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
