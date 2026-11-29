#!/usr/bin/env node
// The repository is public: nothing tracked may name the maintainer's own deployment (container id, host, venue,
// home lab, personal domain or address, home directory or GitHub account). docs/superpowers, docs/spikes and experiments are kept as written.
import { execFileSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const PATTERNS = [/\bCT ?144\b/g, /\bCasa Bonita\b/g, /homelab/gi, /thim\.dev/g, /jonas\.thim/g, /jonas\+/g, /\/home\/thim\b/g, /jonasthim/g];
const SKIPPED = [/^docs\/superpowers\//, /^docs\/spikes\//, /^experiments\//, /^scripts\/check-private-refs(\.test)?\.mjs$/];

export function findPrivateRefs(files) {
  const hits = [];
  for (const { path: p, text } of files) {
    if (SKIPPED.some((re) => re.test(p))) continue;
    text.split('\n').forEach((line, i) => {
      for (const re of PATTERNS) {
        re.lastIndex = 0;
        for (const m of line.matchAll(re)) hits.push({ path: p, line: i + 1, match: m[0] });
      }
    });
  }
  return hits;
}

export function textFilesIn(root, names) {
  const files = [];
  for (const name of names) {
    let buf;
    try {
      buf = readFileSync(path.join(root, name));
    } catch {
      continue; // a submodule or a file deleted in the worktree
    }
    if (buf.subarray(0, 8000).includes(0)) continue; // binary
    files.push({ path: name, text: buf.toString('utf8') });
  }
  return files;
}

function trackedTextFiles(root) {
  const names = execFileSync('git', ['ls-files', '-z'], { cwd: root, maxBuffer: 1 << 28 }).toString('utf8').split('\0').filter(Boolean);
  return textFilesIn(root, names);
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
  const hits = findPrivateRefs(trackedTextFiles(root));
  for (const h of hits) console.error(`${h.path}:${h.line}: ${h.match}`);
  if (hits.length) process.exit(1);
  console.log('no private references');
}
