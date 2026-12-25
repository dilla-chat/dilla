// `npm test`. `node --test <pattern>` exits 0 when the pattern matches nothing, and runs whatever is
// left when a file is moved or deleted, so the test files are named here and passed to it one by one.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const EXPECTED = [
  'assets.test.ts',
  'attachment.test.ts',
  'cbor.test.ts',
  'ed25519.test.ts',
  'envelope.test.ts',
  'frames.test.ts',
  'generate.test.ts',
  'hkdf.test.ts',
  'hmac.test.ts',
  'hpke.test.ts',
  'identity.test.ts',
  'sframe.test.ts',
];
// How many tests the files above run between them, exactly: with only a lower limit, tests added later
// would hide one that was lost. Edit it when tests are added or removed on purpose.
const COUNT = 181;

const found = readdirSync(import.meta.dirname, { recursive: true, encoding: 'utf8' }).filter((f) => /\.(test|spec)\.[cm]?[jt]s$/.test(f));
const missing = EXPECTED.filter((f) => !found.includes(f));
const unlisted = found.filter((f) => !EXPECTED.includes(f));
if (missing.length > 0 || unlisted.length > 0) {
  for (const f of missing) console.error(`missing test file src/${f}: restore it, or remove its line from EXPECTED in src/run-tests.ts if it was removed on purpose`);
  for (const f of unlisted) console.error(`unlisted test file src/${f}: add its line to EXPECTED in src/run-tests.ts`);
  process.exit(1);
}

// A hung test must fail the run instead of holding the job to the workflow's limit. `--test-timeout`
// bounds each test; the whole run is bounded too, for a synchronous loop, which the per-test limit
// cannot interrupt, and for a timed-out test that left a timer running, whose file never exits (it
// goes red only at the 5-minute limit). No `--test-force-exit`: it ends a file while part of its
// report is still unwritten, which loses results and errors raised after a test returns.
//
// An emptied file, or a `process.exit(0)` in a test or a module, leaves node's exit code 0, so a
// second reporter records what ran.
const files = EXPECTED.map((f) => join(import.meta.dirname, f));
const tmp = mkdtempSync(join(tmpdir(), 'dilla-vectors-'));
const ranFile = join(tmp, 'ran');
const flags = [
  '--test', '--test-timeout=30000',
  '--test-reporter=spec', '--test-reporter-destination=stdout',
  `--test-reporter=${pathToFileURL(join(import.meta.dirname, 'count-reporter.ts')).href}`, `--test-reporter-destination=${ranFile}`,
  ...process.argv.slice(2),
];
let failed = true;
try {
  const run = spawnSync(process.execPath, [...flags, ...files], { stdio: 'inherit', timeout: 300_000 });
  if (run.error) {
    const timedOut = (run.error as NodeJS.ErrnoException).code === 'ETIMEDOUT';
    console.error(timedOut ? 'the test run did not finish within 5 minutes' : `the test run could not be completed: ${run.error.message}`);
  } else if (run.status !== 0) {
    if (run.signal) console.error(`the test run was ended by ${run.signal}`);
  } else {
    const ran = readFileSync(ranFile, 'utf8').split('\n').filter(Boolean);
    const silent = EXPECTED.filter((_, i) => !ran.includes(files[i]!));
    for (const f of silent) console.error(`src/${f} ran no test: it is empty, its tests are skipped, or something in it ended the process`);
    if (ran.length !== COUNT) console.error(`${ran.length} tests ran, ${COUNT} expected: if tests were added or removed on purpose, edit COUNT in src/run-tests.ts; if not, a test is skipped or something ended a test file early`);
    failed = silent.length > 0 || ran.length !== COUNT;
  }
} finally {
  rmSync(tmp, { recursive: true, force: true });
}
process.exit(failed ? 1 : 0);
