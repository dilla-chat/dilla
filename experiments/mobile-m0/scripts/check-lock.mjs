#!/usr/bin/env node
// Fails when a package of this workspace's Cargo.lock that the root Cargo.lock also has is at a version or from a source
// the root does not have: the spikes must measure the very crates the desktop ships.
// Prints the packages only this lock has. Usage: check-lock.mjs. Exit: 0 they agree, 1 they do not.
import { readFileSync } from 'node:fs';

// name → the set of "version source" it is locked at.
function packages(url) {
  const found = new Map();
  for (const block of readFileSync(url, 'utf8').split('[[package]]').slice(1)) {
    const field = key => new RegExp(`^${key} = "(.*)"$`, 'm').exec(block)?.[1];
    const at = `${field('version')} ${field('source') ?? '(in this repository)'}`;
    found.set(field('name'), (found.get(field('name')) ?? new Set()).add(at));
  }
  return found;
}

const root = packages(new URL('../../../Cargo.lock', import.meta.url));
const own = packages(new URL('../Cargo.lock', import.meta.url));
if (!root.size || !own.size) throw new Error('a Cargo.lock without packages');

let wrong = 0;
const extra = [];
for (const [name, ats] of own) {
  for (const at of ats) {
    if (!root.has(name)) {
      extra.push(`${name} ${at.split(' ')[0]}`);
    } else if (!root.get(name).has(at)) {
      wrong++;
      console.error(`${name}: ${at} here, ${[...root.get(name)].join(' and ')} in the root lock`);
    }
  }
}
console.log(`only in this lock (${extra.length}): ${extra.join(', ')}`);
if (wrong) process.exit(1);
