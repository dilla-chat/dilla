import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test, { after } from 'node:test';
import { fileURLToPath } from 'node:url';
import { hasIconGroup1 } from './check-exe-icon.mjs';

const script = join(dirname(fileURLToPath(import.meta.url)), 'check-exe-icon.mjs');
const dir = mkdtempSync(join(tmpdir(), 'dilla-exe-icon-'));
after(() => rmSync(dir, { recursive: true, force: true }));

// A minimal PE32+ image whose .rsrc holds one resource per [type, id]: type directory -> id directory -> data entry.
function pe(resources, { magic = 0x20b } = {}) {
  const types = [...new Set(resources.map(([type]) => type))].sort((a, b) => a - b);
  const dirSize = (n) => 16 + n * 8;
  // Layout: root | one id directory per type | one language-less data entry per resource.
  const root = 0;
  let cursor = dirSize(types.length);
  const typeDir = new Map();
  for (const t of types) {
    typeDir.set(t, cursor);
    cursor += dirSize(resources.filter(([type]) => type === t).length);
  }
  const dataAt = cursor;
  const rsrc = Buffer.alloc(dataAt + resources.length * 16);
  const dir = (at, ids, targets) => {
    rsrc.writeUInt16LE(ids.length, at + 14);
    ids.forEach((id, i) => {
      rsrc.writeUInt32LE(id, at + 16 + i * 8);
      rsrc.writeUInt32LE(targets[i], at + 20 + i * 8);
    });
  };
  dir(root, types, types.map((t) => 0x80000000 + typeDir.get(t)));
  let n = 0;
  for (const t of types) {
    const mine = resources.filter(([type]) => type === t);
    dir(typeDir.get(t), mine.map(([, id]) => id), mine.map(() => dataAt + n++ * 16));
  }
  const header = Buffer.alloc(0x400);
  header.writeUInt16LE(0x5a4d, 0);
  header.writeUInt32LE(0x80, 0x3c);
  header.writeUInt32LE(0x4550, 0x80);
  header.writeUInt16LE(1, 0x80 + 6); // one section
  const optSize = magic === 0x20b ? 240 : 224;
  header.writeUInt16LE(optSize, 0x80 + 20);
  const opt = 0x80 + 24;
  header.writeUInt16LE(magic, opt);
  const dirs = opt + (magic === 0x20b ? 112 : 96);
  header.writeUInt32LE(0x3000, dirs + 16); // resource table RVA
  header.writeUInt32LE(rsrc.length, dirs + 20);
  const sec = opt + optSize;
  header.write('.rsrc', sec);
  header.writeUInt32LE(rsrc.length, sec + 8);
  header.writeUInt32LE(0x3000, sec + 12);
  header.writeUInt32LE(rsrc.length, sec + 16);
  header.writeUInt32LE(0x400, sec + 20);
  return Buffer.concat([header, rsrc]);
}

const RT_ICON = 3;
const RT_GROUP_ICON = 14;
const RT_MANIFEST = 24;

test('an RT_GROUP_ICON with id 1 is found', () => {
  assert.equal(hasIconGroup1(pe([[RT_ICON, 1], [RT_GROUP_ICON, 1], [RT_MANIFEST, 1]])), true);
  assert.equal(hasIconGroup1(pe([[RT_GROUP_ICON, 1]], { magic: 0x10b })), true);
});

test('a manifest alone (GPUI own resource) is not an icon', () => {
  assert.equal(hasIconGroup1(pe([[RT_MANIFEST, 1]])), false);
});

test('an icon group under another id, or a bare RT_ICON, is not enough', () => {
  assert.equal(hasIconGroup1(pe([[RT_GROUP_ICON, 2]])), false);
  assert.equal(hasIconGroup1(pe([[RT_ICON, 1]])), false);
});

test('the command line: 0 with the icon, 1 without, 2 for a non-PE file', () => {
  const run = (name, bytes) => {
    const path = join(dir, name);
    writeFileSync(path, bytes);
    return spawnSync('node', [script, path], { encoding: 'utf8' });
  };
  assert.equal(run('with.exe', pe([[RT_GROUP_ICON, 1]])).status, 0);
  const without = run('without.exe', pe([[RT_MANIFEST, 1]]));
  assert.equal(without.status, 1);
  assert.match(without.stderr, /no RT_GROUP_ICON resource with id 1/);
  assert.equal(run('text.exe', Buffer.from('not a pe image at all, just text and more text and more text.....')).status, 2);
  assert.equal(spawnSync('node', [script], { encoding: 'utf8' }).status, 2);
});
