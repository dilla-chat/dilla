// The MSIX logo set (clients/desktop/packaging/windows/Assets), generated from clients/desktop/assets/brand/windows.svg and
// committed. `generate` runs on the developer's machine (rsvg-convert, and ImageMagick's `magick` for the wide tile);
// CI never generates, it only runs `check`, which reads every PNG's IHDR in pure Node and compares it to LOGOS.
//
//   node scripts/msix-logos.mjs generate   render the SVG into Assets/
//   node scripts/msix-logos.mjs check      every logo exists at its size (prints the problems, exits 1)
import { spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
export const ASSETS_DIR = join(root, 'clients/desktop/packaging/windows/Assets');
const SOURCE_SVG = join(root, 'clients/desktop/assets/brand/windows.svg');

const square = (name, px) => ({ file: `${name}.png`, w: px, h: px });
const scales = (base, sizes) => Object.entries(sizes).map(([scale, px]) => square(`${base}.scale-${scale}`, px));
const targets = [16, 24, 32, 48, 256].flatMap((px) => [square(`Square44x44Logo.targetsize-${px}`, px), square(`Square44x44Logo.targetsize-${px}_altform-unplated`, px)]);

/** Every logo the manifest names: file name (in Assets/) and pixel size. */
export const LOGOS = [
  ...scales('StoreLogo', { 100: 50, 200: 100, 400: 200 }),
  ...scales('Square44x44Logo', { 100: 44, 200: 88, 400: 176 }),
  ...targets,
  ...scales('Square150x150Logo', { 100: 150, 200: 300, 400: 600 }),
  { file: 'Wide310x150Logo.scale-100.png', w: 310, h: 150 },
  { file: 'Wide310x150Logo.scale-200.png', w: 620, h: 300 },
  ...scales('SmallTile', { 100: 71, 200: 142 }),
  ...scales('LargeTile', { 100: 310, 200: 620 }),
];

const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

/** The width and height of a PNG, from its IHDR; null when it is not a PNG. */
function pngSize(bytes) {
  if (bytes.length < 24 || !bytes.subarray(0, 8).equals(PNG_SIGNATURE) || bytes.toString('latin1', 12, 16) !== 'IHDR') return null;
  return { w: bytes.readUInt32BE(16), h: bytes.readUInt32BE(20) };
}

/** The problems with the logos in `dir`; empty when all exist at their size. */
export function check(dir = ASSETS_DIR) {
  const problems = [];
  for (const { file, w, h } of LOGOS) {
    let bytes;
    try { bytes = readFileSync(join(dir, file)); } catch { problems.push(`${file}: missing`); continue; }
    const size = pngSize(bytes);
    if (!size) problems.push(`${file}: not a PNG`);
    else if (size.w !== w || size.h !== h) problems.push(`${file}: ${size.w}x${size.h}, expected ${w}x${h}`);
  }
  return problems;
}

function run(tool, args) {
  const r = spawnSync(tool, args, { stdio: ['ignore', 'inherit', 'inherit'] });
  if (r.error || r.status !== 0) throw new Error(`${tool} failed`);
}

/** Renders the SVG into `dir`. The wide tiles are the 150-high square centred on transparent sides. */
export function generate(dir = ASSETS_DIR) {
  mkdirSync(dir, { recursive: true });
  for (const { file, w, h } of LOGOS) {
    const out = join(dir, file);
    if (w === h) run('rsvg-convert', ['-w', String(w), '-h', String(h), '-o', out, SOURCE_SVG]);
    else {
      run('rsvg-convert', ['-w', String(h), '-h', String(h), '-o', out, SOURCE_SVG]);
      run('magick', [out, '-background', 'none', '-gravity', 'center', '-extent', `${w}x${h}`, out]);
    }
  }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  const cmd = process.argv[2];
  if (cmd === 'generate') generate();
  else if (cmd === 'check') {
    const problems = check();
    if (problems.length) { process.stderr.write(`${problems.join('\n')}\n`); process.exit(1); }
  } else { process.stderr.write('usage: msix-logos.mjs generate | check\n'); process.exit(2); }
}
