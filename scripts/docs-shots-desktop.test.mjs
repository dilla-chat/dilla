// node --test scripts/docs-shots-desktop.test.mjs
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { test } from 'node:test';

import { frameSource } from './docs-shots-desktop.mjs';

function dirs() {
  const base = mkdtempSync(path.join(tmpdir(), 'docs-shots-'));
  const frames = path.join(base, 'frames');
  const goldens = path.join(base, 'goldens');
  mkdirSync(frames);
  mkdirSync(goldens);
  return { frames, goldens };
}

test('a frame the test wrote is used as it is', () => {
  const { frames, goldens } = dirs();
  writeFileSync(path.join(frames, 'polls-card-gpui-2x.png'), 'x');
  assert.equal(frameSource(frames, goldens, 'polls-card-gpui-2x.png'), path.join(frames, 'polls-card-gpui-2x.png'));
});

// Batch 4 final wave (T17): a fixture whose web frame was retired is shot by its native golden's run, which writes
// native-<name>-gpui-2x.png; the manifest's web frame name is never written, and the run must not abort on it.
test('a retired fixture is read from the frame its native run wrote', () => {
  const { frames, goldens } = dirs();
  writeFileSync(path.join(frames, 'native-attachments-cards-gpui-2x.png'), 'x');
  assert.equal(
    frameSource(frames, goldens, 'attachments-cards-gpui-2x.png'),
    path.join(frames, 'native-attachments-cards-gpui-2x.png'),
  );
});

test('with no frame written, the passing test means the golden is the frame', () => {
  const { frames, goldens } = dirs();
  writeFileSync(path.join(goldens, 'activity-inbox-2x.png'), 'x');
  assert.equal(frameSource(frames, goldens, 'native-activity-inbox-gpui-2x.png'), path.join(goldens, 'activity-inbox-2x.png'));
  assert.equal(frameSource(frames, goldens, 'nothing-gpui-2x.png'), null);
});
