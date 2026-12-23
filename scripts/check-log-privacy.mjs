import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

// A log line carries a code or a kind, never raw error text, a frame size or a device/window name:
// Windows error text can hold paths and names, and a size or a title says what a person is watching.
// Scans every log::/tracing:: macro in the desktop crates' src/ trees (calls may span lines).

const MACRO = /\b(?:log|tracing)::(?:warn|error|info|debug|trace)!\s*\(/g;
const ERR_IDENT = '(?:e|err|error|why)';
const NAMED_ERR = new RegExp(`\\{${ERR_IDENT}(?::[#?]*)?\\}`);
const SIZE = /\{\w+\}x\{\w+\}/;
const BARE_ERR_ARG = new RegExp(`^[&%?]*${ERR_IDENT}(?:\\.to_string\\(\\))?$`);
const FORBIDDEN_ARG = /\b(?:width|height|fps|title)\b|\.name\(\)/;
const ALLOWED_ARG = /\.code\(\)|\.kind\(\)|\broom_kind\(|\bopen_kind\(|\bapi_code\(/;

/** From the `(` at `open`, return { end, text } of the balanced call, honouring strings and comments. */
function readCall(src, open) {
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    const c = src[i];
    if (c === '"' ) { i = skipString(src, i); continue; }
    if (c === 'r' && /^r#*"/.test(src.slice(i, i + 8)) && !/[A-Za-z0-9_]/.test(src[i - 1] ?? '')) { i = skipRaw(src, i); continue; }
    if (c === "'" && src[i + 1] === '"' && src[i + 2] === "'") { i += 2; continue; }
    if (c === '/' && src[i + 1] === '/') { while (i < src.length && src[i] !== '\n') i++; continue; }
    if (c === '/' && src[i + 1] === '*') { i = src.indexOf('*/', i + 2); if (i < 0) break; i++; continue; }
    if (c === '(') depth++;
    else if (c === ')' && --depth === 0) return { end: i, text: src.slice(open + 1, i) };
  }
  return { end: src.length, text: src.slice(open + 1) };
}
function skipString(src, i) { for (i++; i < src.length; i++) { if (src[i] === '\\') i++; else if (src[i] === '"') return i; } return i; }
function skipRaw(src, i) {
  const m = /^r(#*)"/.exec(src.slice(i, i + 40));
  const close = '"' + m[1];
  const at = src.indexOf(close, i + m[0].length);
  return at < 0 ? src.length : at + close.length - 1;
}

/** Split a call body into its top-level, comma-separated pieces; pieces[0] is the format string. */
function splitArgs(text) {
  const out = []; let depth = 0; let cur = '';
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (c === '"') { const j = skipString(text, i); cur += text.slice(i, j + 1); i = j; continue; }
    if (c === 'r' && /^r#*"/.test(text.slice(i, i + 8)) && !/[A-Za-z0-9_]/.test(text[i - 1] ?? '')) { const j = skipRaw(text, i); cur += text.slice(i, j + 1); i = j; continue; }
    if (c === '/' && text[i + 1] === '/') { while (i < text.length && text[i] !== '\n') i++; continue; }
    if ('([{'.includes(c)) depth++;
    else if (')]}'.includes(c)) depth--;
    if (c === ',' && depth === 0) { out.push(cur.trim()); cur = ''; continue; }
    cur += c;
  }
  if (cur.trim()) out.push(cur.trim());
  return out;
}

const stripStrings = (s) => s.replace(/"(?:[^"\\]|\\.)*"/g, '""');

function reasonFor(callText) {
  const [fmt = '', ...args] = splitArgs(callText);
  if (NAMED_ERR.test(fmt)) return 'a named error interpolation prints raw error text; log .code() or .kind()';
  if (SIZE.test(fmt)) return 'a {w}x{h} size in a log line says what is on screen';
  for (const m of fmt.matchAll(/\{(\w+)(?::[^}]*)?\}/g)) {
    if (FORBIDDEN_ARG.test(m[1])) return `"${m[1]}" interpolated into a log line (size, fps or title)`;
  }
  for (const raw of args) {
    const arg = raw.replace(/^\w+\s*=\s*/, '');
    if (ALLOWED_ARG.test(arg)) continue;
    if (BARE_ERR_ARG.test(arg)) return `argument \`${arg}\` prints raw error text; log .code() or .kind()`;
    if (FORBIDDEN_ARG.test(stripStrings(arg))) return `argument \`${arg}\` carries a size, fps, name or title`;
  }
  return null;
}

/** Leaks in one Rust source: everything from the first `#[cfg(test)]` module on is skipped. */
export function findLeaks(source, file) {
  const cut = source.search(/#\[cfg\(test\)\]\s*(?:\/\/[^\n]*\n\s*)*(?:pub\s+)?mod\s/);
  const src = cut < 0 ? source : source.slice(0, cut);
  const found = [];
  for (const m of src.matchAll(MACRO)) {
    const open = m.index + m[0].length - 1;
    const { text } = readCall(src, open);
    const reason = reasonFor(text);
    if (reason) found.push({ file, line: src.slice(0, m.index).split('\n').length, reason, text: m[0] + text });
  }
  return found;
}

const SKIP_DIRS = new Set(['tests', 'vendor', 'target', 'node_modules']);
function walk(dir, acc = [], inSrc = false) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) { if (!SKIP_DIRS.has(name)) walk(p, acc, inSrc || name === 'src'); }
    else if (inSrc && name.endsWith('.rs')) acc.push(p);
  }
  return acc;
}

export function loadAllowlist(path) {
  if (!existsSync(path)) return [];
  const out = [];
  for (const line of readFileSync(path, 'utf8').split('\n')) {
    const t = line.replace(/\s+#.*$/, '').trim();
    if (!t || t.startsWith('#')) continue;
    const i = t.indexOf(':');
    out.push({ path: t.slice(0, i), needle: t.slice(i + 1).trim() });
  }
  return out;
}

export function checkLogPrivacy(root, allow) {
  const dir = join(root, 'clients', 'desktop');
  if (!existsSync(dir)) return [];
  const problems = [];
  for (const file of walk(dir)) {
    const rel = relative(root, file).split(sep).join('/');
    for (const leak of findLeaks(readFileSync(file, 'utf8'), rel)) {
      if (allow.some((a) => a.path === rel && leak.text.includes(a.needle))) continue;
      problems.push(`${rel}:${leak.line}: ${leak.reason}`);
    }
  }
  return problems;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = process.argv[2] ?? process.cwd();
  const problems = checkLogPrivacy(root, loadAllowlist(join(root, 'scripts', 'check-log-privacy.allow')));
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
  console.log('log privacy: ok');
}
