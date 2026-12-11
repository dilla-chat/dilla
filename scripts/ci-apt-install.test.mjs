import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';

const script = join(dirname(fileURLToPath(import.meta.url)), 'ci-apt-install.sh');
const MICROSOFT = 'deb [arch=amd64,armhf,arm64] https://packages.microsoft.com/ubuntu/24.04/prod noble main\n';

/**
 * A runner with fake sudo, apt-get and dpkg on PATH and a sources directory: the fake `apt-get update` fails as run
 * 48794135767's did (403, "no longer signed", exit 100) while any source still names packages.microsoft.com.
 */
function runner(sources) {
  const root = mkdtempSync(join(tmpdir(), 'dilla-apt-test-'));
  for (const d of ['bin', 'sources']) mkdirSync(join(root, d));
  const fake = (name, body) => { const f = join(root, 'bin', name); writeFileSync(f, `#!/usr/bin/env bash\n${body}\n`); chmodSync(f, 0o755); };
  fake('sudo', 'exec "$@"');
  fake('dpkg', 'exit 0');
  fake('apt-get', `echo "$*" >> "${root}/apt-get.log"
case " $* " in
  *" update "*) if grep -qs packages.microsoft.com "${root}/sources"/*; then
      echo "E: The repository 'https://packages.microsoft.com/ubuntu/24.04/prod noble InRelease' is no longer signed." >&2; exit 100
    fi ;;
esac`);
  for (const [name, text] of Object.entries(sources)) writeFileSync(join(root, 'sources', name), text);
  const run = (env = {}, packages = ['pkg-config', 'libssl-dev']) => {
    const result = spawnSync('bash', [script, ...packages], {
      encoding: 'utf8',
      env: { PATH: `${join(root, 'bin')}:${process.env.PATH}`, DILLA_APT_SOURCES_DIR: join(root, 'sources'), GITHUB_ACTIONS: 'true', ...env },
    });
    const log = join(root, 'apt-get.log');
    return { ...result, aptGet: existsSync(log) ? readFileSync(log, 'utf8').trim().split('\n') : [], sources: readdirSync(join(root, 'sources')).sort() };
  };
  return { run, dispose: () => rmSync(root, { recursive: true, force: true }) };
}

for (const [mode, env] of [['unbounded (the release workflows)', {}], ['bounded (DILLA_APT_FETCH_TIMEOUT)', { DILLA_APT_FETCH_TIMEOUT: '600' }]]) {
  test(`${mode}: the image's Microsoft sources are dropped before the update, every other source stays`, () => {
    const r = runner({
      'microsoft-prod.list': MICROSOFT,
      'microsoft.sources': 'Types: deb\nURIs: https://packages.microsoft.com/ubuntu/24.04/prod\nSuites: noble\nComponents: main\n',
      'ubuntu.sources': 'Types: deb\nURIs: http://azure.archive.ubuntu.com/ubuntu/\nSuites: noble\n',
      'llvm-21.list': 'deb [signed-by=/usr/share/keyrings/llvm-archive-keyring.gpg] http://apt.llvm.org/noble/ llvm-toolchain-noble-21 main\n',
    });
    try {
      const result = r.run(env);
      assert.equal(result.status, 0, result.stderr);
      assert.deepEqual(result.sources, ['llvm-21.list', 'ubuntu.sources']);
      assert.ok(result.aptGet.some((l) => /(?:^| )update$/.test(l)), result.aptGet.join("\n"));
      assert.ok(result.aptGet.some((l) => /install -y .*pkg-config libssl-dev$/.test(l) && !l.includes('--download-only')), result.aptGet.join('\n'));
      assert.match(result.stdout, /ci-apt-sources: dropping microsoft-prod\.list/);
    } finally { r.dispose(); }
  });
}

test('a runner without the Microsoft source runs the plain update and install', () => {
  const r = runner({ 'ubuntu.sources': 'Types: deb\nURIs: http://azure.archive.ubuntu.com/ubuntu/\n' });
  try {
    const result = r.run();
    assert.equal(result.status, 0, result.stderr);
    assert.deepEqual(result.aptGet, ['update', 'install -y pkg-config libssl-dev']);
    assert.deepEqual(result.sources, ['ubuntu.sources']);
    assert.doesNotMatch(result.stdout, /dropping/);
  } finally { r.dispose(); }
});

test('no package named is still a usage error, before any source is touched', () => {
  const r = runner({ 'microsoft-prod.list': MICROSOFT });
  try {
    const result = r.run({}, []);
    assert.equal(result.status, 2);
    assert.match(result.stderr, /name at least one package/);
    assert.deepEqual(result.sources, ['microsoft-prod.list']);
    assert.deepEqual(result.aptGet, []);
  } finally { r.dispose(); }
});

test("off a CI runner (CI and GITHUB_ACTIONS unset) a developer's Microsoft source is never removed", () => {
  const r = runner({ 'microsoft-prod.list': MICROSOFT });
  try {
    const result = r.run({ GITHUB_ACTIONS: '' });
    assert.deepEqual(result.sources, ['microsoft-prod.list']);
    assert.match(result.stdout, /not a CI runner/);
    // The fake update then fails on the source, as a real one would: only the drop is skipped.
    assert.equal(result.status, 100);
  } finally { r.dispose(); }
});
