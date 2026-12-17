import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runTargetCap } from './ci-local-fs.mjs';

// Sweeps superseded build output, then brings target/ under DILLA_TARGET_CAP_GB (default 120). Run it after plain cargo work (or use `npm run cargo -- <args>`): `npm run target:cap`.
const root = join(dirname(fileURLToPath(import.meta.url)), '..');
console.log(runTargetCap(root) ?? 'target sweep+cap: off (DILLA_TARGET_CAP_GB=0)');
