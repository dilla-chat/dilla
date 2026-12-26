#!/usr/bin/env node
// `node scripts/run-counted-tests.mjs <count> <test file>…`: runs the files with `node --test` and fails unless each ran at
// least one test and all of them exactly <count>. `node --test` alone exits 0 for an emptied file, a skipped test, and a
// `process.exit(0)` in a test or a module. packages/protocol-vectors/src/run-tests.ts calls runCountedTests itself.
// The file is also the reporter that counts (its default export).
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, realpathSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

/**
 * A `node --test` reporter: one line, the test file, for each test that ran. Suites, skipped and todo tests are not tests
 * that ran. Neither is the entry named after a file itself, which is all node reports for an empty file or one that exited
 * before reporting.
 */
export default async function* countReporter(events) {
  for await (const { type, data } of events) {
    if (type !== 'test:pass' && type !== 'test:fail') continue;
    if (data.details?.type === 'suite' || data.skip !== undefined || data.todo !== undefined || data.name === data.file) continue;
    yield `${data.file}\n`;
  }
}

/**
 * True when `files` ran exactly `count` tests, each file at least one, and all passed. `edit` names where the count is
 * written, for the message; `flags` are more flags for node. The limits and `node` are parameters for the tests.
 *
 * A hung test must fail the run instead of holding the job to the workflow's limit. `--test-timeout` bounds each test; the
 * whole run is bounded too, for a synchronous loop, which the per-test limit cannot interrupt, and for a timed-out test that
 * left a timer running, whose file never exits (it goes red only at the 5-minute limit). No `--test-force-exit`: it ends a
 * file while part of its report is still unwritten, which loses results and errors raised after a test returns.
 */
export function runCountedTests({ count, files, edit, flags = [], testTimeoutMs = 30_000, runTimeoutMs = 300_000, node = process.execPath }) {
  const paths = files.map((f) => resolve(f));
  const missing = files.filter((_, i) => !existsSync(paths[i]));
  for (const f of missing) console.error(`${f} does not exist: if it was moved or removed on purpose, correct the test files named beside ${edit}`);
  if (missing.length > 0) return false;
  const tmp = mkdtempSync(join(tmpdir(), 'dilla-counted-'));
  const ranFile = join(tmp, 'ran');
  try {
    // Under another `node --test`, this variable would make the run below skip its files.
    const { NODE_TEST_CONTEXT: _, ...env } = process.env;
    const run = spawnSync(node, [
      '--test', `--test-timeout=${testTimeoutMs}`,
      '--test-reporter=spec', '--test-reporter-destination=stdout',
      `--test-reporter=${import.meta.url}`, `--test-reporter-destination=${ranFile}`,
      ...flags, ...paths,
    ], { stdio: 'inherit', timeout: runTimeoutMs, env });
    if (run.error) {
      console.error(run.error.code === 'ETIMEDOUT' ? `the test run did not finish within ${runTimeoutMs / 1000} seconds` : `the test run could not be completed: ${run.error.message}`);
      return false;
    }
    if (run.status !== 0) {
      if (run.signal) console.error(`the test run was ended by ${run.signal}`);
      return false;
    }
    const ran = readFileSync(ranFile, 'utf8').split('\n').filter(Boolean);
    const silent = paths.filter((p) => !ran.includes(p));
    for (const p of silent) console.error(`${relative('', p)} ran no test: it is empty, its tests are skipped, or something in it ended the process`);
    if (ran.length !== count) console.error(`${ran.length} tests ran, ${count} expected: if tests were added or removed on purpose, edit ${edit}; if not, a test is skipped or something ended a test file early`);
    return silent.length === 0 && ran.length === count;
  } finally {
    rmSync(tmp, { recursive: true, force: true });
  }
}

if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [count, ...files] = process.argv.slice(2);
  if (!/^[1-9]\d*$/.test(count ?? '') || files.length === 0) {
    console.error('usage: node scripts/run-counted-tests.mjs <count> <test file>…');
    process.exit(2);
  }
  const script = process.env.npm_lifecycle_event;
  const edit = script ? `the count in the "${script}" script of package.json` : 'the count given to scripts/run-counted-tests.mjs';
  process.exit(runCountedTests({ count: Number(count), files, edit }) ? 0 : 1);
}
