import assert from 'node:assert/strict';
import test from 'node:test';
import { BANNER, compareVersions, installRows, previousDesktopTag, pullRequests, releaseNotes } from './desktop-gpui-release-notes.mjs';

const V = '0.2.0-alpha.1';
const ASSETS = ['AppImage', 'tar.gz', 'deb', 'rpm', 'aur.tar.gz'].map((ext) => `dilla-${V}-linux-x64.${ext}`);

test('the banner comes first, word for word', () => {
  const notes = releaseNotes(V);
  assert.ok(notes.startsWith(`${BANNER}\n`));
  assert.match(BANNER, /^\*\*Alpha of the new native Dilla desktop app\.\*\* Installing the deb, rpm or AUR package replaces Dilla beta\./);
  assert.match(BANNER, /It does not update itself yet; download new alphas from this page\.$/);
});

test('every asset has its own install command', () => {
  const notes = releaseNotes(V);
  assert.deepEqual(installRows(V).map(([, file]) => file).sort(), [...ASSETS].sort());
  for (const asset of ASSETS) {
    const row = notes.split('\n').find((l) => l.includes(`| \`${asset}\` |`));
    assert.ok(row, asset);
    assert.match(row, new RegExp(`\\| \`[^\`]*${asset.replace(/\./g, '\\.')}[^\`]*\` \\|$`), asset);
  }
  assert.match(notes, /sudo apt install \.\/dilla-0\.2\.0-alpha\.1-linux-x64\.deb/);
  assert.match(notes, /sudo dnf install \.\/dilla-0\.2\.0-alpha\.1-linux-x64\.rpm/);
  assert.match(notes, /makepkg -si/);
  assert.match(notes, /not published to the AUR/);
  assert.match(notes, /sha256sum --check --ignore-missing SHA256SUMS/);
  assert.match(notes, /gh attestation verify dilla-0\.2\.0-alpha\.1-linux-x64\.AppImage --repo dilla-chat\/dilla/);
});

test('the change list holds the pull requests since the previous alpha, once each', () => {
  const subjects = ['GPUI: release pipeline (#180)', 'fix a typo', 'GPUI: release pipeline (#180)', 'Bot: x (#179)', ''];
  assert.deepEqual(pullRequests(subjects), ['GPUI: release pipeline (#180)', 'Bot: x (#179)']);
  const notes = releaseNotes(V, { subjects, previousTag: 'desktop-gpui-v0.2.0-alpha.0' });
  assert.match(notes, /## Changes since desktop-gpui-v0\.2\.0-alpha\.0\n\n- GPUI: release pipeline \(#180\)\n- Bot: x \(#179\)\n/);
  assert.doesNotMatch(notes, /fix a typo/);
  assert.match(releaseNotes(V), /## Changes\n\n- The first native desktop alpha\./);
});

test('only alpha versions have notes', () => {
  assert.throws(() => releaseNotes('0.1.0-beta.5'), /unsupported release version/);
});

// The release split: desktop releases are tagged desktop-gpui-v (the old format, up to the alpha.28 bridge) or desktop-v
// (alpha.29 on). The previous release is the highest version at or above 0.2.0 among both, compared as versions.
test('the previous desktop tag is the highest earlier version of either format, at or above 0.2.0', () => {
  const tags = [
    'desktop-gpui-v0.2.0-alpha.9', 'desktop-gpui-v0.2.0-alpha.28', 'desktop-gpui-v0.2.0-alpha.27', 'desktop-v0.1.0-beta.5',
    'desktop-gpui-v0.0.0-alpha.0', 'desktop-v0.2.0-alpha.29', 'desktop-gpui-v0.2.0-alpha.30', 'v0.1.0-gpui17', 'server-v0.2.0',
  ];
  const all = () => true;
  assert.equal(previousDesktopTag(tags, '0.2.0-alpha.29', all), 'desktop-gpui-v0.2.0-alpha.28');
  assert.equal(previousDesktopTag(tags, '0.2.0-alpha.31', all), 'desktop-gpui-v0.2.0-alpha.30');
  assert.equal(previousDesktopTag(tags, '0.2.0-alpha.31', (t) => t !== 'desktop-gpui-v0.2.0-alpha.30'), 'desktop-v0.2.0-alpha.29');
  assert.equal(previousDesktopTag(tags, '0.2.0-alpha.10', all), 'desktop-gpui-v0.2.0-alpha.9');
  // Nothing at or above 0.2.0 before the first alpha (the dry run and Electron's beta.5 never count).
  assert.equal(previousDesktopTag(tags, '0.2.0-alpha.0', all), null);
  assert.equal(previousDesktopTag(tags, '0.2.0-alpha.29', () => false), null);
});

test('versions compare by their numbers and prerelease identifiers, never as strings', () => {
  assert.ok(compareVersions('0.2.0-alpha.9', '0.2.0-alpha.28') < 0);
  assert.ok(compareVersions('0.10.0-alpha.0', '0.2.0-alpha.99') > 0);
  assert.ok(compareVersions('0.2.0', '0.2.0-alpha.99') > 0);
  assert.ok(compareVersions('0.2.0-alpha.1', '0.2.0-beta') < 0);
  assert.equal(compareVersions('1.0.0-alpha.1', '1.0.0-alpha.1'), 0);
});

test('the curated notes come before the change list', () => {
  const curated = 'Wire: 7\n\nWhat changed for you.\n';
  const notes = releaseNotes(V, { curated, subjects: ['A change (#1)'], previousTag: 'desktop-v0.2.0-alpha.0' });
  assert.ok(notes.startsWith('Wire: 7\n\nWhat changed for you.\n\n'), 'the curated text is first');
  assert.ok(notes.indexOf('What changed for you.') < notes.indexOf(BANNER));
  assert.ok(notes.indexOf('What changed for you.') < notes.indexOf('## Changes since'));
  assert.equal(releaseNotes(V, { curated }).split('Wire: 7').length, 2, 'the curated text appears once');
  assert.ok(releaseNotes(V).startsWith(`${BANNER}\n`), 'without curated text the banner stays first');
});

test('the curated file\'s own level-1 title is dropped: the release title already says it', () => {
  const body = 'Desktop only.\n\n# Not the first line\n\nWire: 7\n';
  const notes = releaseNotes(V, { curated: `# dilla desktop 0.2.0-alpha.99\n\n${body}` });
  assert.ok(notes.startsWith(`${body.replace(/\n+$/, '')}\n\n${BANNER}`), 'the text after the title is kept byte for byte');
  assert.ok(!/^# dilla desktop/m.test(notes), 'no title heading remains');
  assert.ok(notes.includes('# Not the first line'), 'only the first line is dropped');
  const plain = 'Desktop only.\n\nWire: 7\n';
  assert.ok(releaseNotes(V, { curated: plain }).startsWith(`${plain}\n${BANNER}`), 'a file without a leading heading is unchanged');
  assert.ok(releaseNotes(V, { curated: '## Not level one\n\nText\n' }).startsWith('## Not level one\n'), 'a level-2 heading stays');
});
