import assert from 'node:assert/strict';
import { test } from 'node:test';
import { findPrivateRefs } from './check-private-refs.mjs';

const hit = (path, text) => findPrivateRefs([{ path, text }]);

test('the maintainer deployment names are reported', () => {
  for (const text of ['upgrade CT 144', 'upgrade CT144', 'the Homelab session', 'a homelab box', 'dilla.thim.dev', 'Casa Bonita', 'jonas.thim', 'jonas+dilla']) {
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

test('word boundaries: CTA 1440 and CT 1440 are not hits', () => {
  assert.deepEqual(hit('a.md', 'CTA 1440 and CT 1440 and CT1440'), []);
});
