// `npm test`. `node --test <pattern>` exits 0 when the pattern matches nothing, and runs whatever is
// left when a file is moved or deleted, so the test files are named here and passed to it one by one.
import { spawnSync } from 'node:child_process';
import { readdirSync } from 'node:fs';
import { join } from 'node:path';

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
  'signin-page.test.ts',
];

const found = readdirSync(import.meta.dirname, { recursive: true, encoding: 'utf8' }).filter((f) => f.endsWith('.test.ts'));
const missing = EXPECTED.filter((f) => !found.includes(f));
const unlisted = found.filter((f) => !EXPECTED.includes(f));
if (missing.length > 0 || unlisted.length > 0) {
  for (const f of missing) console.error(`missing test file src/${f}: restore it, or remove its line from EXPECTED in src/run-tests.ts if it was removed on purpose`);
  for (const f of unlisted) console.error(`unlisted test file src/${f}: add its line to EXPECTED in src/run-tests.ts`);
  process.exit(1);
}

// A hung test must fail the run instead of holding the job to the workflow's limit. `--test-timeout`
// bounds each test and `--test-force-exit` ends a file whose timed-out test left a timer behind. A
// synchronous loop yields to neither, so the whole run is bounded too.
const files = EXPECTED.map((f) => join(import.meta.dirname, f));
const flags = ['--test', '--test-timeout=30000', '--test-force-exit', ...process.argv.slice(2)];
const run = spawnSync(process.execPath, [...flags, ...files], { stdio: 'inherit', timeout: 300_000 });
if (run.error) console.error('the test run did not finish within 5 minutes');
process.exit(run.status === 0 && !run.error ? 0 : 1);
