import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

export const FORBIDDEN = [
  { word: 'kanal', re: /\bkanals?\b/i }, { word: 'team', re: /\bteams?\b/i }, { word: 'PMs', re: /\bPMs\b/ },
  { word: 'E2E', re: /\bE2EE?\b/ }, { word: 'end-to-end', re: /\bend-to-end\b/i }, { word: 'encrypted', re: /\bencrypted\b/i },
  { word: 'encryption', re: /\bencryption\b/i }, { word: 'SRTP', re: /\bSRTP\b/ }, { word: 'X3DH', re: /\bX3DH\b/ },
  { word: 'Signal Protocol', re: /\bSignal Protocol\b/i }, { word: 'SQLCipher', re: /\bSQLCipher\b/i },
  { word: 'AES-256', re: /\bAES-\d{3}\b/ }, { word: 'MLS', re: /\bMLS\b/ },
];

// Every source root whose strings reach a screen or a log a person reads (F10). A root that does
// not exist yet is skipped, so the list can name packages that later tasks create.
export const ROOTS = ['clients/desktop/strings'];
// The one module allowed to say how messages are protected (F10): Settings → Privacy, the channel
// mode settings and the report dialog. web-1 has none of those surfaces; the path is named here so
// web-2 can add the file without touching this lint.
export const ALLOWED_FILES = ['clients/desktop/strings/privacy.ts'];

/** Pull string literals ('…', "…", `…`) and JSX text nodes out of a TSX source. Approximate by design. */
export function extractCopy(source) {
  const out = [];
  for (const m of source.matchAll(/'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)"|`((?:[^`\\]|\\.)*)`/g)) {
    if (m[3] === undefined) { out.push(m[1] ?? m[2]); continue; }
    // A template literal's `${…}` holds identifiers, not copy. Split them
    // out the same way the JSX branch below does, so `${kanal} unread`
    // lints as "unread" and not as the variable's name.
    for (const part of m[3].split(/\$\{[^}]*\}/)) {
      const t = part.trim();
      if (t) out.push(t);
    }
  }
  for (const m of source.matchAll(/>([^<>]*)</g)) {
    const text = m[1];
    // Remove {...} interpolations, split by them, and extract remaining text
    const parts = text.split(/{[^}]*}/);
    for (const part of parts) {
      const t = part.trim();
      if (t) out.push(t);
    }
  }
  return out;
}

export function findForbidden(copy) {
  const hits = [];
  for (const text of copy) for (const f of FORBIDDEN) if (f.re.test(text)) hits.push({ word: f.word, text });
  return hits;
}

function walk(dir, acc = []) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) { if (name !== 'node_modules') walk(p, acc); }
    else if (/\.tsx?$/.test(name)) acc.push(p);
  }
  return acc;
}

export function checkUiCopy(root) {
  const problems = [];
  for (const entry of ROOTS) {
    const dir = join(root, ...entry.split('/'));
    if (!existsSync(dir)) continue;
    for (const file of walk(dir)) {
      if (ALLOWED_FILES.includes(relative(root, file).split(sep).join('/'))) continue;
      for (const hit of findForbidden(extractCopy(readFileSync(file, 'utf8')))) problems.push(`${file}: "${hit.word}" in "${hit.text}"`);
    }
  }
  return problems;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const problems = checkUiCopy(process.argv[2] ?? process.cwd());
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
  console.log('ui copy: ok');
}
