#!/usr/bin/env node
/**
 * What a failed step of the phones' walk prints (clients/android/scripts/live.sh), with nothing of a secret left in it: a line of a field's
 * text (EditableText, InputText, the text a field was given) goes whole, as a field may hold the key however it was typed; every secret of
 * the walk, and every group of the recovery key (letters and digits, four at a time, as the page shows them), becomes •.
 * `node scripts/phone-walk-mask.mjs < failure` with WALK_SECRETS, a JSON list of the secrets, in the environment. Exit 2 without it.
 */
import { pathToFileURL } from 'node:url';

const FIELD = /^.*\b(?:EditableText|InputText|EditableTextValue)\s*=.*$/gm;

/** [secrets] with the groups of each: what may not be printed, the longest first. */
export function forms(secrets) {
  const all = new Set();
  for (const secret of secrets.filter((s) => typeof s === 'string' && s.length > 0)) {
    all.add(secret);
    for (const part of secret.split(/[\s-]+/)) if (part.length >= 3) all.add(part);
    const signs = secret.replace(/[^\p{L}\p{N}]/gu, '');
    if (signs.length >= 8) for (let at = 0; at < signs.length; at += 4) all.add(signs.slice(at, at + 4));
  }
  return [...all].filter((s) => s.length >= 3).sort((a, b) => b.length - a.length);
}

export function mask(text, secrets) {
  let out = text.replace(FIELD, (line) => line.replace(/=.*$/, '= •'));
  for (const secret of forms(secrets)) out = out.split(secret).join('•');
  return out;
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) {
  const given = process.env.WALK_SECRETS;
  if (!given) { console.error('phone-walk-mask.mjs: WALK_SECRETS is not set'); process.exit(2); }
  let text = '';
  process.stdin.on('data', (d) => (text += d)).on('end', () => process.stdout.write(mask(text, JSON.parse(given))));
}
