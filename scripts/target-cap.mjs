import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runTargetCap } from './ci-local-fs.mjs';

// Brings target/ under DILLA_TARGET_CAP_GB (default 200). Run it after your cargo work: `npm run target:cap`.
const root = join(dirname(fileURLToPath(import.meta.url)), '..');
console.log(runTargetCap(root) ?? 'target cap: off (DILLA_TARGET_CAP_GB=0)');
