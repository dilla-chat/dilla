// env.sh finds its own clone and writes where the caller says, in each shell there is. It is sourced from a copy in a
// throwaway folder, with stand-ins for `uname` and `rustup`, so it makes no folder anywhere else.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const m0 = fileURLToPath(new URL('..', import.meta.url));
const shells = ['bash', 'zsh'].filter(s => spawnSync(s, ['-c', ':']).status === 0);

function setUp(t, system) {
  const dir = mkdtempSync(join(tmpdir(), 'm0-env-test-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const [bin, home, root] = ['bin', 'home', 'a clone'].map(n => join(dir, n));
  const scripts = join(root, 'experiments/mobile-m0/scripts');
  for (const d of [bin, home, scripts]) mkdirSync(d, { recursive: true });
  copyFileSync(join(m0, 'scripts/env.sh'), join(scripts, 'env.sh'));
  for (const [name, says] of [['uname', system], ['rustup', '/toolchain/bin/cargo']]) {
    writeFileSync(join(bin, name), `#!/bin/sh\necho ${says}\n`);
    chmodSync(join(bin, name), 0o755);
  }
  // Answers the variables after `command`, which sources $E.
  const source = (shell, command, set = {}) => {
    const { ROOT, M0_OUT, TMPDIR, M0, CARGO_TARGET_DIR, CDPATH, ...rest } = process.env;
    const env = { ...rest, HOME: home, PATH: `${bin}:${process.env.PATH}`, E: join(scripts, 'env.sh'), ...set };
    const r = spawnSync(shell, ['-c', `${command} && printf '%s\\n' "$ROOT" "$M0" "$M0_OUT" "$TMPDIR" "$CARGO_TARGET_DIR"`],
      { cwd: dir, encoding: 'utf8', env });
    assert.equal(r.status, 0, r.stderr);
    const [ROOT_, M0_, OUT, TMP, CARGO] = r.stdout.trimEnd().split('\n');
    return { ROOT: ROOT_, M0: M0_, M0_OUT: OUT, TMPDIR: TMP, CARGO_TARGET_DIR: CARGO };
  };
  return { dir, home, root, scripts, source };
}

const under = (root, out) => ({
  ROOT: root, M0: join(root, 'experiments/mobile-m0'), M0_OUT: out, TMPDIR: join(out, 'tmp'), CARGO_TARGET_DIR: join(out, 'cargo'),
});

for (const shell of shells) {
  for (const system of ['Linux', 'Darwin']) {
    test(`${shell}, ${system}: the clone is the script's own, and the output has its usual place`, t => {
      const { home, root, source } = setUp(t, system);
      const out = system === 'Linux' ? join(home, '.cache/dg/target-mobile-m0') : join(root, 'experiments/mobile-m0/target');
      assert.deepEqual(source(shell, '. "$E"'), under(root, out));
      // Another clone's ROOT, left over in the shell, does not count.
      assert.deepEqual(source(shell, '. "$E"', { ROOT: '/another/clone' }), under(root, out));
      assert.deepEqual(source(shell, 'cd "a clone/experiments/mobile-m0" >/dev/null && . ./scripts/env.sh', { CDPATH: '.' }), under(root, out));
      assert.ok(statSync(join(out, 'tmp')).isDirectory());
    });

    test(`${shell}, ${system}: the caller's output folder is taken, and no other is made`, t => {
      const { dir, home, root, source } = setUp(t, system);
      const out = join(dir, 'my output');
      assert.deepEqual(source(shell, '. "$E" && . "$E"', { M0_OUT: out }), under(root, out));
      assert.deepEqual(readdirSync(home), []);
      assert.deepEqual(readdirSync(join(root, 'experiments/mobile-m0')), ['scripts']);
    });
  }
}

test('no file of the spikes names a person\'s folder', () => {
  const r = spawnSync('git', ['-C', m0, 'ls-files', '-z', '--', '.'], { encoding: 'utf8' });
  assert.equal(r.status, 0, r.stderr);
  const files = r.stdout.split('\0').filter(Boolean);
  assert.ok(files.length > 50);
  const named = files.filter(f => /(^|[^\w.])\/(home|Users)\/\w/m.test(readFileSync(join(m0, f), 'utf8')));
  assert.deepEqual(named, []);
});
