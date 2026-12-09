import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

/**
 * Drift guard for the Bot's operations (Bot v2 Task 15). The source of truth is the catalog builder's command table
 * (internal/bot/catalog/catalog.go): every `protocol.Op<Name>` it offers must be an `Op<Name> Operation = <n>`
 * constant in internal/bot/protocol/codec.go, or the catalog would publish an operation number nobody defines.
 *
 * There is no client half. The retired web client's KNOWN_OPERATIONS (packages/client-core/src/bot/utilities.ts) was
 * checked here against every v1 operation below 90; the GPUI client (clients/desktop/dilla-client) keeps no such list
 * and reads the operations it offers from the catalog, so the check went with the file it read.
 */
const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const CODEC = 'internal/bot/protocol/codec.go';
const CATALOG = 'internal/bot/catalog/catalog.go';

export function goOperations(source) {
  const ops = new Map();
  for (const m of source.matchAll(/^\s*(Op[A-Za-z0-9]+)\s+Operation\s*=\s*(\d+)\b/gm)) ops.set(Number(m[2]), m[1]);
  return ops;
}

/** The operation names the catalog builder's command table offers, in order of first use. */
export function catalogOperations(source) {
  const start = source.indexOf('var commands = []Command{');
  if (start < 0) throw new Error('the catalog command table (var commands = []Command{) was not found');
  const end = source.indexOf('\n}\n', start);
  const table = source.slice(start, end < 0 ? undefined : end);
  const names = [];
  for (const m of table.matchAll(/protocol\.(Op[A-Za-z0-9]+)\b/g)) if (!names.includes(m[1])) names.push(m[1]);
  if (names.length === 0) throw new Error('the catalog command table names no operation');
  return names;
}

/** Catalog operations with no codec constant. */
export function undefinedCatalogOperations(goSource, catalogSource) {
  const defined = new Set(goOperations(goSource).values());
  return catalogOperations(catalogSource).filter(name => !defined.has(name));
}

export function check(base = root) {
  const go = readFileSync(join(base, CODEC), 'utf8');
  const problems = [];
  const undefinedOps = undefinedCatalogOperations(go, readFileSync(join(base, CATALOG), 'utf8'));
  if (undefinedOps.length) problems.push(`${CATALOG} offers operations ${CODEC} does not define: ${undefinedOps.join(', ')}`);
  return problems;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const problems = check();
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
  console.log('bot operations: the catalog offers only defined operations');
}
