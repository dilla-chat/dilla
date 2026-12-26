// `npm test`. `node --test <pattern>` exits 0 when the pattern matches nothing, and runs whatever is
// left when a file is moved or deleted, so the test files are named here and passed to it one by one.
import { readdirSync } from 'node:fs';
import { join } from 'node:path';
import { runCountedTests } from '../../../scripts/run-counted-tests.mjs';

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

// Counts what ran, bounds the run and fails unless the numbers agree (scripts/run-counted-tests.mjs).
const files = EXPECTED.map((f) => join(import.meta.dirname, f));
process.exit(runCountedTests({ count: COUNT, files, edit: 'COUNT in src/run-tests.ts', flags: process.argv.slice(2) }) ? 0 : 1);
