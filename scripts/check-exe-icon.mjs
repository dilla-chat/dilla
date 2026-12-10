#!/usr/bin/env node
// Fails when a Windows exe has no RT_GROUP_ICON resource with id 1. GPUI's window class loads that id, and Explorer, the
// Start-menu shortcut and Add/Remove Programs read the exe's lowest icon id (desktop alpha.30, Task 10: dilla-desktop.exe
// shipped with no icon resource). It walks the PE resource directory itself, so it needs no dumpbin or llvm-readobj and
// runs on any runner with node.
// Usage: check-exe-icon.mjs <exe>
// Exit: 0 the icon is there, 1 it is not, 2 usage or an unreadable file.
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

const RT_GROUP_ICON = 14;

// The ids of a resource directory's entries (named entries are skipped): [{ id, offset, isDir }]. `base` is the
// start of the .rsrc section's data, to which every directory offset is relative.
function entries(buf, base, dirOffset) {
  const named = buf.readUInt16LE(base + dirOffset + 12);
  const byId = buf.readUInt16LE(base + dirOffset + 14);
  const out = [];
  for (let i = 0; i < named + byId; i++) {
    const at = base + dirOffset + 16 + i * 8;
    const name = buf.readUInt32LE(at);
    const target = buf.readUInt32LE(at + 4);
    if (name & 0x80000000) continue;
    out.push({ id: name, offset: target & 0x7fffffff, isDir: (target & 0x80000000) !== 0 });
  }
  return out;
}

// True when the PE image in `buf` has an RT_GROUP_ICON resource with id 1. Throws on a file that is not a PE image.
export function hasIconGroup1(buf) {
  if (buf.length < 0x40 || buf.readUInt16LE(0) !== 0x5a4d) throw new Error('not a PE image (no MZ header)');
  const pe = buf.readUInt32LE(0x3c);
  if (pe + 24 > buf.length || buf.readUInt32LE(pe) !== 0x4550) throw new Error('not a PE image (no PE signature)');
  const sections = buf.readUInt16LE(pe + 6);
  const optSize = buf.readUInt16LE(pe + 20);
  const opt = pe + 24;
  const magic = buf.readUInt16LE(opt);
  // The resource table is data directory 2; the directories start at 112 (PE32+) or 96 (PE32) in the optional header.
  const dirs = opt + (magic === 0x20b ? 112 : 96);
  const rva = buf.readUInt32LE(dirs + 2 * 8);
  if (rva === 0) return false;
  // Map the RVA to a file offset through the section table.
  let base = -1;
  for (let i = 0; i < sections; i++) {
    const s = opt + optSize + i * 40;
    const virtualSize = buf.readUInt32LE(s + 8);
    const virtualAddress = buf.readUInt32LE(s + 12);
    const rawSize = buf.readUInt32LE(s + 16);
    const rawPointer = buf.readUInt32LE(s + 20);
    if (rva >= virtualAddress && rva < virtualAddress + Math.max(virtualSize, rawSize)) {
      base = rawPointer + (rva - virtualAddress);
      break;
    }
  }
  if (base < 0) return false;
  const group = entries(buf, base, 0).find((e) => e.id === RT_GROUP_ICON && e.isDir);
  if (!group) return false;
  return entries(buf, base, group.offset).some((e) => e.id === 1);
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  if (process.argv.length !== 3) {
    console.error('check-exe-icon: usage: check-exe-icon.mjs <exe>');
    process.exit(2);
  }
  const exe = process.argv[2];
  let found;
  try {
    found = hasIconGroup1(readFileSync(exe));
  } catch (e) {
    console.error(`check-exe-icon: ${exe}: ${e.message}`);
    process.exit(2);
  }
  if (!found) {
    console.error(`check-exe-icon: ${exe} has no RT_GROUP_ICON resource with id 1 (clients/desktop/dilla-desktop/build.rs embeds windows/dilla.rc)`);
    process.exit(1);
  }
  console.log(`check-exe-icon: ${exe} carries its icon (RT_GROUP_ICON id 1)`);
}
