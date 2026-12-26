// scripts/desktop-gpui-package-format.mjs: the two format checks on fixture listings, and the whole script over a
// stand-in nfpm and rpm. desktop-gpui.yml's Linux leg runs it with the pinned nfpm and the image's rpm.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';
import { debFormatProblem, rpmFormatProblem } from './desktop-gpui-package-format.mjs';

const script = join(dirname(fileURLToPath(import.meta.url)), 'desktop-gpui-package-format.mjs');
const dir = mkdtempSync(join(tmpdir(), 'dilla-gpui-format-'));
after(() => rmSync(dir, { recursive: true, force: true }));

test('the_format_check_accepts_xz_and_refuses_gzip', () => {
  // `ar t` of a deb: control.tar is gzip whatever the payload's compression.
  const deb = (...data) => ['debian-binary', 'control.tar.gz', ...data, ''].join('\n');
  assert.equal(debFormatProblem(deb('data.tar.xz')), null);
  assert.match(debFormatProblem(deb('data.tar.gz')), /data\.tar\.gz/);
  assert.match(debFormatProblem(deb('data.tar.zst')), /data\.tar\.zst/);
  assert.match(debFormatProblem(deb('data.tar')), /data\.tar\b/);
  assert.match(debFormatProblem(deb()), /no data\.tar/);
  assert.match(debFormatProblem(''), /no data\.tar/);
  assert.notEqual(debFormatProblem(deb('data.tar.xz', 'data.tar.gz')), null);
  // `rpm -qp --qf '%{PAYLOADCOMPRESSOR}'`; rpm prints (none) for a header without the tag.
  assert.equal(rpmFormatProblem('xz'), null);
  for (const other of ['gzip', 'zstd', 'lzma', '(none)', '']) assert.match(rpmFormatProblem(other), /not xz/, other);
});

// The stand-in nfpm writes a real ar archive for the deb and the compressor's name for the rpm, which the stand-in rpm
// prints. $DEB_DATA and $RPM_COMPRESSOR choose the formats.
const bin = join(dir, 'bin');
mkdirSync(bin);
writeFileSync(join(bin, 'nfpm'), `#!/bin/bash
set -euo pipefail
echo "$*" >> "$TOOL_LOG"
[ -z "\${NFPM_FAILS:-}" ] || { echo 'nfpm: no such field' >&2; exit 1; }
while [ "$#" -gt 0 ]; do case "$1" in --packager) packager=$2 ;; --target) target=$2 ;; esac; shift; done
if [ "$packager" = rpm ]; then printf %s "$RPM_COMPRESSOR" > "$target"; exit 0; fi
members=$(mktemp -d); cd "$members"
touch debian-binary control.tar.gz "$DEB_DATA"
ar rc "$target" debian-binary control.tar.gz "$DEB_DATA"
rm -r "$members"
`, { mode: 0o755 });
writeFileSync(join(bin, 'rpm'), '#!/bin/bash\necho "rpm $*" >> "$TOOL_LOG"\ncat "${@: -1}"\n', { mode: 0o755 });

let n = 0;
function run(env = {}) {
  const tmp = join(dir, `tmp${n++}`);
  mkdirSync(tmp);
  const log = `${tmp}.log`;
  writeFileSync(log, '');
  const result = spawnSync(process.execPath, [script], {
    encoding: 'utf8',
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, DILLA_NFPM: join(bin, 'nfpm'), TMPDIR: tmp, TOOL_LOG: log, DEB_DATA: 'data.tar.xz', RPM_COMPRESSOR: 'xz', ...env },
  });
  return { ...result, log: readFileSync(log, 'utf8'), left: readdirSync(tmp) };
}

test('the script packages through the release script and nfpm.yaml, reads both packages and leaves nothing behind', () => {
  const r = run();
  assert.equal(r.status, 0, r.stderr);
  for (const format of ['deb', 'rpm']) assert.match(r.log, new RegExp(`^package --config \\S+/clients/desktop/packaging/linux/nfpm\\.yaml --packager ${format} --target \\S+\\.${format}$`, 'm'));
  assert.match(r.log, /^rpm -qp --qf %\{PAYLOADCOMPRESSOR\} \S+\.rpm$/m);
  assert.deepEqual(r.left, []);
});

test('the script fails on a gzip deb, a gzip rpm and an nfpm that fails', () => {
  const deb = run({ DEB_DATA: 'data.tar.gz' });
  assert.equal(deb.status, 1);
  assert.match(deb.stderr, /the deb .*data\.tar\.gz/);
  assert.doesNotMatch(deb.stderr, /the rpm/);
  const rpm = run({ RPM_COMPRESSOR: 'gzip' });
  assert.equal(rpm.status, 1);
  assert.match(rpm.stderr, /the rpm .*gzip/);
  const both = run({ DEB_DATA: 'data.tar.gz', RPM_COMPRESSOR: 'gzip' });
  assert.match(both.stderr, /the deb [\s\S]*the rpm /, 'one run reports both');
  const broken = run({ NFPM_FAILS: '1' });
  assert.equal(broken.status, 1);
  assert.match(broken.stderr, /nfpm: no such field/);
  assert.deepEqual(broken.left, []);
});
