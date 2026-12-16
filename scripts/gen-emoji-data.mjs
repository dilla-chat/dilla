#!/usr/bin/env node
// Generates clients/desktop/dilla-emoji/src/table.rs from the pinned Unicode data under
// clients/desktop/dilla-emoji/data (emoji and link-previews plan, Task 3). It reads those files only: no network, and
// nothing in them is ever executed (they are parsed as text).
//
//   emoji-test-15.1.txt              order, groups, fully-qualified sequences and skin-tone variants (Unicode, Emoji 15.1)
//   cldr-annotations-en.xml          CLDR names (type="tts") and keywords of single emoji
//   cldr-annotations-derived-en.xml  the same for sequences (ZWJ, flags, skin tones)
//   gemoji.json                      GitHub's shortcodes (aliases)
//
// Usage:
//   gen-emoji-data.mjs            rewrite src/table.rs
//   gen-emoji-data.mjs --check    verify every data file against the SHA-256 in data/SOURCES.md and that src/table.rs is
//                                 exactly what the data generates (offline; exits 1 with the problems listed)
import { createHash } from 'node:crypto';
import { readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
export const CRATE = join(ROOT, 'clients/desktop/dilla-emoji');
export const DATA = join(CRATE, 'data');
export const TABLE = join(CRATE, 'src/table.rs');

export const MAX_VERSION = [15, 1];
const TONE_MODIFIERS = [0x1f3fb, 0x1f3fc, 0x1f3fd, 0x1f3fe, 0x1f3ff];
const VS16 = '️';

/** emoji-test's group names, in file order, and the `Category` variant each becomes. Component is dropped. */
const GROUPS = [
  ['Smileys & Emotion', 'Smileys'],
  ['People & Body', 'People'],
  ['Animals & Nature', 'Animals'],
  ['Food & Drink', 'Food'],
  ['Travel & Places', 'Travel'],
  ['Activities', 'Activities'],
  ['Objects', 'Objects'],
  ['Symbols', 'Symbols'],
  ['Flags', 'Flags'],
];

/**
 * The prototype's 32 reaction emoji (shell.emoji.NN, thumbs up ... compass) as shortcodes. Each is added to its emoji
 * when gemoji lacks it and no other emoji already owns it (a name taken by another emoji is skipped and listed in the
 * run's output: 'wave' is gemoji's waving hand, so the water wave is water_wave).
 */
export const OLD_32 = [
  ['👍', ['thumbs_up', 'thumbsup']], ['👎', ['thumbs_down', 'thumbsdown']], ['😂', ['joy']], ['❤️', ['heart']],
  ['🔥', ['fire']], ['🎉', ['tada']], ['😮', ['open_mouth']], ['😢', ['cry']], ['😡', ['rage']], ['🙏', ['pray']],
  ['👀', ['eyes']], ['💯', ['100']], ['✅', ['check']], ['❌', ['x']], ['🛡️', ['shield']], ['⚔️', ['crossed_swords']],
  ['🏹', ['bow_and_arrow']], ['🪓', ['axe']], ['🍻', ['beers']], ['🍕', ['pizza']], ['🎮', ['video_game']],
  ['🎵', ['music']], ['🌊', ['water_wave']], ['⛵', ['sailboat']], ['🐉', ['dragon']], ['👑', ['crown']],
  ['💀', ['skull']], ['🤝', ['handshake']], ['😎', ['sunglasses']], ['🤔', ['thinking']], ['🫡', ['salute']],
  ['🧭', ['compass']],
];

const strip = (s) => s.replaceAll(VS16, '');
const cps = (s) => [...s].map((c) => c.codePointAt(0));
const fromCps = (list) => String.fromCodePoint(...list);

function unescapeXml(s) {
  return s.replace(/&(#x[0-9a-fA-F]+|#[0-9]+|amp|lt|gt|quot|apos);/g, (_, e) => {
    if (e === 'amp') return '&';
    if (e === 'lt') return '<';
    if (e === 'gt') return '>';
    if (e === 'quot') return '"';
    if (e === 'apos') return "'";
    return String.fromCodePoint(e[1] === 'x' ? parseInt(e.slice(2), 16) : parseInt(e.slice(1), 10));
  });
}

/** `cp` -> { tts, keywords } from a CLDR annotations file. */
export function parseAnnotations(xml) {
  const out = new Map();
  for (const m of xml.matchAll(/<annotation cp="([^"]*)"( type="tts")?>([^<]*)<\/annotation>/g)) {
    const cp = unescapeXml(m[1]);
    const text = unescapeXml(m[3]);
    const entry = out.get(cp) ?? { tts: null, keywords: [] };
    if (m[2]) entry.tts = text;
    else entry.keywords = text.split('|').map((k) => k.trim()).filter(Boolean);
    out.set(cp, entry);
  }
  return out;
}

/** emoji-test.txt -> { bases: [{ seq, name, group }], toned: [{ seq, group }] }, fully-qualified lines of the nine groups. */
export function parseEmojiTest(text) {
  const bases = [];
  const toned = [];
  let group = null;
  for (const line of text.split('\n')) {
    const g = /^# group: (.+)$/.exec(line);
    if (g) { group = g[1].trim(); continue; }
    if (line === '' || line.startsWith('#')) continue;
    const m = /^([0-9A-F ]+?)\s*;\s*([a-z-]+)\s*# (\S+) E(\d+)\.(\d+) (.+)$/.exec(line);
    if (!m) throw new Error(`gen-emoji-data: unreadable emoji-test line: ${line}`);
    const [, codes, status, glyph, major, minor, name] = m;
    const version = [Number(major), Number(minor)];
    if (version[0] > MAX_VERSION[0] || (version[0] === MAX_VERSION[0] && version[1] > MAX_VERSION[1])) {
      throw new Error(`gen-emoji-data: ${glyph} is Emoji ${major}.${minor}, newer than ${MAX_VERSION.join('.')}`);
    }
    if (status !== 'fully-qualified' || group === 'Component') continue;
    const seq = fromCps(codes.trim().split(/\s+/).map((h) => parseInt(h, 16)));
    if (seq !== glyph) throw new Error(`gen-emoji-data: ${codes} is not ${glyph}`);
    if (!GROUPS.some(([n]) => n === group)) throw new Error(`gen-emoji-data: unknown group ${group}`);
    if (cps(seq).some((c) => TONE_MODIFIERS.includes(c))) toned.push({ seq, group });
    else bases.push({ seq, name, group });
  }
  return { bases, toned };
}

/**
 * The five single-tone forms of every base that has them, by base sequence. A variant counts only when every modifier in
 * it is the same tone (a handshake, a person raising a hand, a couple both light-skinned): the picker's one default tone
 * applies to the whole sequence. Mixed-tone and tone-only-without-a-base forms are not entries of their own.
 */
export function toneTable(toned, baseSet) {
  const byBase = new Map();
  for (const { seq } of toned) {
    const codes = cps(seq);
    const mods = [...new Set(codes.filter((c) => TONE_MODIFIERS.includes(c)))];
    if (mods.length !== 1) continue;
    const base = fromCps(codes.filter((c) => !TONE_MODIFIERS.includes(c)));
    if (!baseSet.has(base)) continue;
    const list = byBase.get(base) ?? [null, null, null, null, null];
    const i = TONE_MODIFIERS.indexOf(mods[0]);
    if (list[i] !== null) throw new Error(`gen-emoji-data: two ${i + 1} tones for ${base}`);
    list[i] = seq;
    byBase.set(base, list);
  }
  for (const [base, list] of byBase) {
    if (list.includes(null)) throw new Error(`gen-emoji-data: ${base} has an incomplete tone set`);
  }
  return byBase;
}

/** Rust string literal: ASCII and non-ASCII letters, numbers and punctuation as they are; everything else \u{..}. */
function rustStr(s, { onlyAscii = false } = {}) {
  let out = '"';
  for (const ch of s) {
    const c = ch.codePointAt(0);
    if (ch === '"' || ch === '\\') out += `\\${ch}`;
    else if (c >= 0x20 && c < 0x7f) out += ch;
    else if (!onlyAscii && c >= 0x80 && /^[\p{L}\p{N}\p{P}]$/u.test(ch)) out += ch;
    else out += `\\u{${c.toString(16)}}`;
  }
  return `${out}"`;
}

const list = (items, opts) => `&[${items.map((i) => rustStr(i, opts)).join(', ')}]`;

/** The Rust source of src/table.rs for the data files' texts. Also returns what the run should tell its reader. */
export function generate({ emojiTest, annotations, derived, gemoji }) {
  const { bases, toned } = parseEmojiTest(emojiTest);
  const baseSet = new Set(bases.map((b) => b.seq));
  const tones = toneTable(toned, baseSet);
  const ann = parseAnnotations(annotations);
  const der = parseAnnotations(derived);
  const notes = [];

  const gem = new Map();
  for (const g of JSON.parse(gemoji)) gem.set(strip(g.emoji), [...g.aliases]);
  const owner = new Map();
  const shortcodes = bases.map((b) => [...(gem.get(strip(b.seq)) ?? [])]);
  shortcodes.forEach((codes, i) => codes.forEach((c) => {
    if (owner.has(c)) throw new Error(`gen-emoji-data: :${c}: names two emoji`);
    owner.set(c, i);
  }));
  const indexOf = new Map(bases.map((b, i) => [strip(b.seq), i]));
  for (const [emoji, aliases] of OLD_32) {
    const i = indexOf.get(strip(emoji));
    if (i === undefined) throw new Error(`gen-emoji-data: ${emoji} is not in the table`);
    for (const a of aliases) {
      if (owner.has(a)) {
        if (owner.get(a) !== i) notes.push(`alias :${a}: for ${emoji} skipped, it is another emoji's shortcode`);
        continue;
      }
      shortcodes[i].push(a);
      owner.set(a, i);
      notes.push(`alias :${a}: added for ${emoji}`);
    }
  }

  const rows = bases.map((b, i) => {
    const hit = ann.get(b.seq) ?? der.get(b.seq) ?? ann.get(strip(b.seq)) ?? der.get(strip(b.seq));
    let name = hit?.tts;
    if (!name) {
      name = b.name;
      notes.push(`no CLDR name for ${b.seq}, using emoji-test's "${b.name}"`);
    }
    const keywords = [...new Set(hit?.keywords ?? [])];
    const category = GROUPS.find(([n]) => n === b.group)[1];
    const t = tones.get(b.seq);
    const toneSrc = t ? `Some(${list(t, { onlyAscii: true })})` : 'None';
    return `    Emoji { base: ${rustStr(b.seq, { onlyAscii: true })}, name: ${rustStr(name)}, keywords: ${list(keywords)}, shortcodes: ${list(shortcodes[i])}, category: Category::${category}, tones: ${toneSrc} },`;
  });

  const source = [
    '// @generated by scripts/gen-emoji-data.mjs from clients/desktop/dilla-emoji/data (SOURCES.md). Do not edit.',
    '//! The Unicode 15.1 emoji, in emoji-test order: fully-qualified sequences with CLDR names and keywords, gemoji shortcodes',
    '//! and their five skin-tone forms.',
    '',
    'use crate::{Category, Emoji};',
    '',
    '#[rustfmt::skip]',
    `pub(crate) static TABLE: [Emoji; ${rows.length}] = [`,
    ...rows,
    '];',
    '',
  ].join('\n');
  notes.push(`${rows.length} emoji, ${tones.size} with tones, ${shortcodes.filter((s) => s.length).length} with shortcodes`);
  return { source, notes };
}

const read = (name) => readFileSync(join(DATA, name), 'utf8');
export const sources = () => ({
  emojiTest: read('emoji-test-15.1.txt'),
  annotations: read('cldr-annotations-en.xml'),
  derived: read('cldr-annotations-derived-en.xml'),
  gemoji: read('gemoji.json'),
});

/** SOURCES.md's `| \`file\` | release | url | \`sha256\` |` rows. */
export function parseSources(md) {
  const rows = new Map();
  for (const line of md.split('\n')) {
    const m = /^\|\s*`([^`]+)`\s*\|.*\|\s*`([0-9a-f]{64})`\s*\|\s*$/.exec(line);
    if (m) rows.set(m[1], m[2]);
  }
  return rows;
}

/** The problems with the checked-in data and table; empty when they are consistent. */
export function check() {
  const problems = [];
  const rows = parseSources(read('SOURCES.md'));
  const files = readdirSync(DATA).filter((f) => f !== 'SOURCES.md').sort();
  for (const f of files) {
    if (!rows.has(f)) problems.push(`data/${f} has no SHA-256 row in SOURCES.md`);
  }
  for (const [f, sha] of rows) {
    if (!files.includes(f)) { problems.push(`SOURCES.md lists data/${f}, which does not exist`); continue; }
    const actual = createHash('sha256').update(readFileSync(join(DATA, f))).digest('hex');
    if (actual !== sha) problems.push(`data/${f} is ${actual}, SOURCES.md says ${sha}`);
  }
  if (problems.length === 0) {
    const { source } = generate(sources());
    if (readFileSync(TABLE, 'utf8') !== source) problems.push('src/table.rs is not what the data generates: run node scripts/gen-emoji-data.mjs');
  }
  return problems;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const args = process.argv.slice(2);
  if (args.length === 1 && args[0] === '--check') {
    const problems = check();
    if (problems.length > 0) {
      for (const p of problems) console.error(`gen-emoji-data: ${p}`);
      process.exit(1);
    }
    console.log('gen-emoji-data: the data files match SOURCES.md and table.rs matches the data');
  } else if (args.length === 0) {
    const { source, notes } = generate(sources());
    writeFileSync(TABLE, source);
    for (const n of notes) console.log(n);
  } else {
    console.error('usage: gen-emoji-data.mjs [--check]');
    process.exit(1);
  }
}
