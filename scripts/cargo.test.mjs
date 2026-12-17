import { test } from 'node:test';
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { runCargo } from './cargo.mjs';

const H1 = '1111111111111111';
const H2 = '2222222222222222';

test('npm_run_cargo_runs_cargo_with_the_same_args_then_sweeps_and_passes_the_exit_code_through', () => {
  const root = mkdtempSync(join(tmpdir(), 'dilla-cargo-'));
  const deps = join(root, 'target', 'debug', 'deps');
  mkdirSync(deps, { recursive: true });
  writeFileSync(join(deps, `store-${H1}`), 'a');
  utimesSync(join(deps, `store-${H1}`), new Date(Date.now() - 5000), new Date(Date.now() - 5000));
  writeFileSync(join(deps, `store-${H2}`), 'b');
  mkdirSync(join(root, 'crate'));
  writeFileSync(join(root, 'crate', 'Cargo.toml'), '[package]\n');
  for (const h of [H1, H2]) writeFileSync(join(deps, `store-${h}.d`), `${join(deps, `store-${h}`)}: ${join(root, 'crate/tests/store.rs')}\n`);
  const calls = [];
  const out = [];
  const spawn = (cmd, args, opts) => { calls.push({ cmd, args, opts }); return { status: 101 }; };
  const code = runCargo({ args: ['test', '--locked', '-p', 'x'], root, env: { FOO: '1', DILLA_TARGET_CAP_GB: '100' }, spawn, log: (l) => out.push(l), busy: () => false });
  assert.equal(code, 101);
  assert.equal(calls[0].cmd, 'cargo');
  assert.deepEqual(calls[0].args, ['test', '--locked', '-p', 'x']);
  assert.equal(calls[0].opts.stdio, 'inherit');
  assert.equal(calls[0].opts.env.FOO, '1');
  assert.equal(calls[0].opts.cwd, root);
  assert.equal(out.length, 1);
  assert.match(out[0], /^target sweep\+cap /);
  assert.equal(existsSync(join(deps, `store-${H1}`)), false, 'the superseded binary is swept');
  assert.equal(existsSync(join(deps, `store-${H2}`)), true);
  rmSync(root, { recursive: true, force: true });
});

test('a_killed_cargo_exits_128_plus_the_signal_and_a_missing_cargo_exits_127', () => {
  const root = mkdtempSync(join(tmpdir(), 'dilla-cargo-'));
  const env = { DILLA_TARGET_CAP_GB: '0' };
  assert.equal(runCargo({ args: [], root, env, spawn: () => ({ status: null, signal: 'SIGINT' }), log: () => {}, busy: () => false }), 130);
  const errs = [];
  assert.equal(runCargo({ args: [], root, env, spawn: () => ({ error: new Error('ENOENT'), status: null }), log: () => {}, logErr: (l) => errs.push(l), busy: () => false }), 127);
  assert.match(errs[0], /ENOENT/);
  rmSync(root, { recursive: true, force: true });
});
