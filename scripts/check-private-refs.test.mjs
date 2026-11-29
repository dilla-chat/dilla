import assert from 'node:assert/strict';
import { mkdtempSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import nodePath from 'node:path';
import { test } from 'node:test';
import { findPrivateRefs, textFilesIn } from './check-private-refs.mjs';

const hit = (path, text) => findPrivateRefs([{ path, text }]);

test('the maintainer deployment names are reported', () => {
  for (const text of ['upgrade CT 144', 'upgrade CT144', 'the Homelab session', 'a homelab box', 'HOMELAB','dilla.thim.dev', 'Casa Bonita', 'jonas.thim', 'jonas+dilla']) {
    assert.equal(hit('docs/a.md', text).length, 1, text);
  }
});

test('a hit carries path, line and match', () => {
  const h = hit('src/a.go', 'ok\n// the Homelab session\n');
  assert.deepEqual(h, [{ path: 'src/a.go', line: 2, match: 'Homelab' }]);
});

test('kept trees and the guard itself are skipped', () => {
  for (const p of ['docs/superpowers/plan.md', 'docs/spikes/a.md', 'experiments/x/a.md', 'scripts/check-private-refs.mjs', 'scripts/check-private-refs.test.mjs']) {
    assert.deepEqual(hit(p, 'CT 144 Casa Bonita'), [], p);
  }
});

test('a binary file is skipped, a text file is read', () => {
  const root = mkdtempSync(nodePath.join(os.tmpdir(), 'private-refs-'));
  writeFileSync(nodePath.join(root, 'bin.dat'), Buffer.from('Casa Bonita\0\x01\x02'));
  writeFileSync(nodePath.join(root, 'a.txt'), 'Casa Bonita');
  const files = textFilesIn(root, ['bin.dat', 'a.txt', 'gone.txt']);
  assert.deepEqual(files.map((f) => f.path), ['a.txt']);
  assert.equal(findPrivateRefs(files).length, 1);
});

test('the maintainer\'s home directory and old GitHub account are hits', () => {
  assert.equal(hit('a.md', 'cd /home/thim/x').length, 1);
  assert.equal(hit('a.md', 'github.com/jonasthim/dilla').length, 1);
  assert.deepEqual(hit('a.md', '/home/thimble'), []);
});

test('word boundaries: CTA 1440 and CT 1440 are not hits', () => {
  assert.deepEqual(hit('a.md', 'CTA 1440 and CT 1440 and CT1440'), []);
});
