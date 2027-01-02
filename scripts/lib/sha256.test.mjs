// scripts/lib/sha256.sh on the tools a runner may have. The iOS job of PR #342 ran on a macOS whose sha256sum is BSD's,
// which knows no `--check`: the refusal read as a "SHA-256 mismatch" for libwebrtc.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import test from 'node:test';

const scripts = join(dirname(fileURLToPath(import.meta.url)), '..');
const helper = join(scripts, 'lib', 'sha256.sh');
const skip = process.platform === 'win32' && 'the stand-in tools need a Unix shebang';

const BYTES = 'the reviewed bytes\n';
const GOOD = createHash('sha256').update(BYTES).digest('hex');
const BAD = '0'.repeat(64);

// Stand-ins that hash stdin. FAKE_DIGEST replaces the answer, so a script's own pin can be "matched".
const answer = `const d = process.env.FAKE_DIGEST ?? require('node:crypto').createHash('sha256').update(require('node:fs').readFileSync(0)).digest('hex');
process.stdout.write(d + '  -\\n');`;
const FAKES = {
  // macOS: short options only.
  'bsd sha256sum': ['sha256sum', `if (process.argv.slice(2).some((a) => a.startsWith('--'))) { console.error('usage: sha256sum [-bctwz] [files ...]'); process.exit(1); }\n${answer}`],
  shasum: ['shasum', `if (process.argv.slice(2).join(' ') !== '-a 256') process.exit(1);\n${answer}`],
};

/** A new folder holding the named stand-ins, removed after the test. */
function toolDir(t, ...tools) {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-sha256-test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  for (const [name, body] of tools) {
    writeFileSync(join(dir, name), `#!${process.execPath}\n${body}\n`);
    chmodSync(join(dir, name), 0o755);
  }
  writeFileSync(join(dir, 'file'), BYTES);
  return dir;
}

/** sha256_check with nothing but `dir` on PATH. */
const check = (dir, expected, file = join(dir, 'file')) => spawnSync('/bin/bash',
  ['-c', 'set -euo pipefail; . "$1"; sha256_check "$2" "$3"', 'bash', helper, expected, file],
  { encoding: 'utf8', env: { PATH: dir } });

for (const [name, fake] of Object.entries(FAKES)) {
  test(`with ${name} alone, the right digest passes and any other is refused`, { skip }, (t) => {
    const dir = toolDir(t, fake);
    const good = check(dir, GOOD);
    assert.equal(good.status, 0, good.stderr);
    assert.notEqual(check(dir, BAD).status, 0);
    assert.notEqual(check(dir, GOOD.toUpperCase()).status, 0);
    assert.notEqual(check(dir, GOOD, join(dir, 'absent')).status, 0);
  });
}

test('with no digest tool the check fails and says so', { skip }, (t) => {
  const result = check(toolDir(t), GOOD);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /neither sha256sum nor shasum/);
});

test('a tool that fails or prints no digest fails the check, whatever was expected', { skip }, (t) => {
  assert.notEqual(check(toolDir(t, ['sha256sum', 'process.stdout.write("usage:  -\\n");']), 'usage:').status, 0);
  assert.notEqual(check(toolDir(t, ['sha256sum', `process.stdout.write('${GOOD}  -\\n'); process.exit(1);`]), GOOD).status, 0);
});

// Through the scripts themselves, with the stand-in answering the pin: each must get past its digest check (and then
// fail on the archive, which is no archive).
for (const [script, target, pin] of [
  ['fetch-libwebrtc.sh', 'aarch64-apple-ios-sim', /^  aarch64-apple-ios-sim\)\n    triple=\S+\n    sha256=([0-9a-f]{64})$/m],
  ['install-ci-tool.sh', 'cargo-deny', /^  cargo-deny\)\n[^]*?^    sha256=([0-9a-f]{64})$/m],
]) {
  test(`${script} checks its pin with macOS's sha256sum`, { skip }, (t) => {
    const dir = toolDir(t, FAKES['bsd sha256sum']);
    const path = join(scripts, script);
    const args = script === 'fetch-libwebrtc.sh' ? [path, target, join(dir, 'out')] : [path, target];
    const result = spawnSync('bash', [...args, '--archive', join(dir, 'file')], {
      encoding: 'utf8',
      env: { ...process.env, PATH: `${dir}${delimiter}${process.env.PATH}`, RUNNER_TEMP: dir, GITHUB_PATH: '', FAKE_DIGEST: pin.exec(readFileSync(path, 'utf8'))[1] },
    });
    assert.notEqual(result.status, 0);
    assert.doesNotMatch(result.stderr, /SHA-256 mismatch|usage: sha256sum/);
  });
}
