import assert from 'node:assert/strict';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { LOGOS, check } from './msix-logos.mjs';

/** A PNG header (signature and IHDR) of the given size; enough for check(). */
function pngHeader(w, h) {
  const b = Buffer.alloc(33);
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(b);
  b.writeUInt32BE(13, 8);
  b.write('IHDR', 12, 'latin1');
  b.writeUInt32BE(w, 16);
  b.writeUInt32BE(h, 20);
  return b;
}

test('every_logo_exists_at_its_size', () => {
  assert.equal(LOGOS.length, 3 + 3 + 10 + 3 + 2 + 2 + 2);
  assert.deepEqual(check(), []);
});

test('check_reports_a_wrong_size', () => {
  const dir = mkdtempSync(join(tmpdir(), 'dilla-logos-'));
  try {
    writeFileSync(join(dir, 'StoreLogo.scale-100.png'), pngHeader(10, 10));
    const problems = check(dir);
    assert.ok(problems.includes('StoreLogo.scale-100.png: 10x10, expected 50x50'), problems.join('\n'));
    assert.ok(problems.includes('StoreLogo.scale-200.png: missing'));
    assert.equal(problems.length, LOGOS.length);
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
