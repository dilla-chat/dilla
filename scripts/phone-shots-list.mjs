#!/usr/bin/env node
/**
 * Which pictures of the phones' screens there are, and what each file is called. The one place that knows: both shoot.sh ask
 * here, and so does the page that puts the pictures side by side.
 * `node scripts/phone-shots-list.mjs <android|ios> <all|family|id> <normal|large|small|contrast>` prints `id<tab>file` for
 * each, the file as `<family>/<name>[@<look>].png` in `$SHELL_OUT/shots/<platform>/`. Exit 2 when there is none.
 */
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const catalogue = JSON.parse(readFileSync(new URL('../clients/phone-core/design/catalogue.json', import.meta.url), 'utf8'));
export const PLATFORMS = ['android', 'ios'];
export const LOOKS = ['normal', 'large', 'small', 'contrast'];

/** Windows and the upload of a build refuse `:` in a file name, and `=` needs quotes in some shells. No id holds a `_`. */
export const shotFile = ({ id, family }, look) => `${family}/${id.replaceAll(':', '_').replaceAll('=', '-')}${look === 'normal' ? '' : `@${look}`}.png`;

/** The entries that a platform builds, by id, family or `all`, with the picture of each: [{ id, file }]. */
export const shotsFor = (platform, what, look) => catalogue
  .filter((entry) => (what === 'all' || what === entry.family || what === entry.id) && entry.platforms.includes(platform) && entry.looks.includes(look))
  .map((entry) => ({ id: entry.id, file: shotFile(entry, look) }));

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const [platform, what, look] = process.argv.slice(2);
  const shots = PLATFORMS.includes(platform) && LOOKS.includes(look) ? shotsFor(platform, what, look) : [];
  if (shots.length === 0) {
    console.error(`no picture: usage: phone-shots-list.mjs <${PLATFORMS.join('|')}> <all|family|id> <${LOOKS.join('|')}>`);
    process.exit(2);
  }
  for (const { id, file } of shots) console.log(`${id}\t${file}`);
}
