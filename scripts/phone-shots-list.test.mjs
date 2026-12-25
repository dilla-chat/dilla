import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import test from 'node:test';

import { LOOKS, shotFile, shotsFor } from './phone-shots-list.mjs';

const catalogue = JSON.parse(readFileSync(new URL('../clients/phone-core/design/catalogue.json', import.meta.url), 'utf8'));
const run = (...args) => spawnSync(process.execPath, ['scripts/phone-shots-list.mjs', ...args], { encoding: 'utf8', cwd: new URL('..', import.meta.url) });

test('every picture has a file name of its own, on Windows and on a Mac too', () => {
  const files = ['android', 'ios'].flatMap((platform) => LOOKS.flatMap((look) => shotsFor(platform, 'all', look).map(({ file }) => `${platform}/${file}`)));
  assert.ok(files.length > 1000, `${files.length} files`);
  assert.equal(new Set(files.map((file) => file.toLowerCase())).size, files.length);
  for (const file of files) assert.match(file, /^[\w.@/-]+\.png$/);
  assert.equal(shotFile({ id: 'VoiceRoom:banner=left', family: 'voice' }, 'normal'), 'voice/VoiceRoom_banner-left.png');
  assert.equal(shotFile({ id: 'A-1.2', family: 'signin' }, 'large'), 'signin/A-1.2@large.png');
});

test('an id, a family or all of them, on one platform, only what is built and only with a look it is drawn in', () => {
  assert.deepEqual(shotsFor('android', 'Start', 'normal').map(({ id }) => id), ['Start']);
  assert.deepEqual(shotsFor('ios', 'AN1-1.1', 'normal'), []);
  assert.deepEqual(shotsFor('ios', 'A-3.1', 'normal'), [], 'the system draws it');
  assert.ok(shotsFor('android', 'signin', 'normal').length > 20);
  assert.ok(shotsFor('android', 'all', 'normal').length > 250);
  assert.deepEqual(shotsFor('android', 'all', 'contrast').map(({ id }) => id), catalogue.filter(({ looks }) => looks.includes('contrast')).map(({ id }) => id));
});

test('the command prints an id and a file on each line, and refuses what nobody drew', () => {
  assert.equal(run('android', 'Tabs:active=you', 'small').stdout, 'Tabs:active=you\tsignin/Tabs_active-you@small.png\n');
  for (const args of [['android', 'Nowhere', 'normal'], ['windows', 'Start', 'normal'], ['android', 'Start', 'tiny'], ['ios', 'AN1-1.1', 'normal'], []]) {
    const { status, stdout, stderr } = run(...args);
    assert.deepEqual([status, stdout], [2, ''], args.join(' '));
    assert.notEqual(stderr, '');
  }
});
