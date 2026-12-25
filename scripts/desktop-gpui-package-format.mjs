// The payload format of the Linux packages, proved on every pull request (desktop-gpui.yml's gpui job, Linux leg): the
// deb and the rpm are first built for real at a release tag, which cannot move, and nfpm falls back to gzip without a
// word when a `compression: xz` line of nfpm.yaml is lost.
//
// It runs the release's own packaging script (scripts/desktop-gpui-package-linux.sh) over a stub binary, so nfpm gets
// the release's options, versions and file layout, and then reads both packages without installing them. Only nfpm is
// real: the AppImage tool is a stand-in and the licence inputs are stubs.
//
// Usage: node scripts/desktop-gpui-package-format.mjs
// Needs: ar, objdump and strip (binutils), and rpm; the ubuntu-24.04 runner image has them.
// Environment: DILLA_NFPM   the pinned nfpm (scripts/install-ci-tool.sh nfpm; default: nfpm on PATH)
// Exit: 0 both payloads are xz, 1 one is not, or the packaging or a tool failed.
import { spawnSync } from 'node:child_process';
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const VERSION = '0.0.0-alpha.0';

/** What is wrong with a deb, from its `ar t` member names, or null: its one payload must be data.tar.xz. */
export function debFormatProblem(listing) {
  const payloads = listing.split('\n').map((name) => name.trim()).filter((name) => /^data\.tar(?:\.|$)/.test(name));
  if (payloads.length === 1 && payloads[0] === 'data.tar.xz') return null;
  return `the deb must hold data.tar.xz alone, it holds ${payloads.join(', ') || 'no data.tar'}`;
}

/** What is wrong with an rpm, from its header's PAYLOADCOMPRESSOR, or null. */
export function rpmFormatProblem(compressor) {
  return compressor.trim() === 'xz' ? null : `the rpm payload's compressor is ${compressor.trim() || 'empty'}, not xz`;
}

/** Runs a tool to its end and returns its stdout; a tool that cannot start or fails throws. */
function output(command, args, env = {}) {
  const result = spawnSync(command, args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], env: { ...process.env, ...env } });
  if (result.error) throw new Error(`${command}: ${result.error.message}`);
  if (result.status !== 0) throw new Error(`${command} failed (${result.signal ?? `exit ${result.status}`})`);
  return result.stdout;
}

function main() {
  const work = mkdtempSync(join(tmpdir(), 'dilla-package-format-'));
  try {
    const stub = (name, content, mode = 0o644) => { writeFileSync(join(work, name), content, { mode }); return join(work, name); };
    const out = join(work, 'out');
    // The stub binary is a small dynamic glibc program: the packaging script strips it and reads its glibc versions.
    output('bash', [join(dirname(fileURLToPath(import.meta.url)), 'desktop-gpui-package-linux.sh'), VERSION, '/usr/bin/true', out, `desktop-gpui-v${VERSION}`], {
      DILLA_APPIMAGETOOL: stub('appimagetool', '#!/bin/sh\nfor target; do :; done\necho stub > "$target"\n', 0o755),
      DILLA_APPIMAGE_RUNTIME: stub('runtime', 'stub'),
      DILLA_WEBRTC_LICENSE: stub('webrtc-LICENSE.md', 'stub'),
      DILLA_CARGO_METADATA: stub('metadata.json', JSON.stringify({
        workspace_members: ['d'], packages: [{ id: 'd', name: 'dilla-desktop', version: VERSION }, { id: 's', name: 'stub', version: '1.0.0', license: 'MIT' }],
        resolve: { nodes: [{ id: 'd', deps: [{ pkg: 's', dep_kinds: [{ kind: null }] }] }, { id: 's', deps: [] }] },
      })),
    });
    const base = join(out, `dilla-${VERSION}-linux-x64`);
    return [
      debFormatProblem(output('ar', ['t', `${base}.deb`])),
      rpmFormatProblem(output('rpm', ['-qp', '--qf', '%{PAYLOADCOMPRESSOR}', `${base}.rpm`])),
    ].filter(Boolean);
  } finally {
    rmSync(work, { recursive: true, force: true });
  }
}

// Run directly. node loads the main script by its real path, so the path it was started by is compared with its links
// resolved too: through a path with a link in it, the two never match as text, and a check that then did nothing would
// exit 0 without having run.
if (process.argv[1] && [process.argv[1], realpathSync(process.argv[1])].includes(fileURLToPath(import.meta.url))) {
  let problems;
  try { problems = main(); } catch (error) { problems = [error.message]; }
  for (const problem of problems) console.error(`desktop-gpui-package-format: ${problem}`);
  if (problems.length === 0) console.log('desktop-gpui-package-format: the deb and the rpm carry xz payloads');
  process.exitCode = problems.length === 0 ? 0 : 1;
}
