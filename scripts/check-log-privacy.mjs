import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

// A log line carries a code or a kind, never raw error text, a frame size or a device/window name:
// Windows error text can hold paths and names, and a size or a title says what a person is watching.
// Scans every log::/tracing:: macro in the desktop crates' src/ trees (calls may span lines).
// Scope: only calls spelled `log::…!` or `tracing::…!`. println!/eprintln!/write! and macros imported
// bare (`use tracing::warn; warn!(…)`) are out of scope; the tree uses the qualified form throughout.

const MACRO = /\b(?:log|tracing)::(?:warn|error|info|debug|trace)!\s*\(/g;
const ERR_IDENT = '(?:e|err|error|why)';
const NAMED_ERR = new RegExp(`\\{${ERR_IDENT}(?::[#?]*)?\\}`);
const SIZE = /\{\w+\}x\{\w+\}/;
const BARE_ERR_ARG = new RegExp(`^[&%?]*${ERR_IDENT}(?:\\.to_string\\(\\))?$`);
const FORBIDDEN_ARG = /(?:^|_|\b)(?:width|height|fps|title)(?:_|\b)|\.name\b|_name\b/;
// A path, a URL, an identity or an id names a file, a host, a person or a room: `p.display()`, `{path}`, `{url}`,
// `{id:?}`, `room_id`, `.identity()`. Matched on a whole identifier (or its last field), so `valid`, `paid` or
// `identify` do not trip it.
const IDENT_NAME = '(?:\\w*(?:path|url|identity)|\\w*_id|id)';
const IDENT_NAME_RE = new RegExp(`^${IDENT_NAME}$`);
const IDENT_ARG = new RegExp(`\\.display\\(\\)|(?:^|[.&*(\\s])${IDENT_NAME}(?:\\(\\))?(?:\\.to_string\\(\\))?$`);
const NESTED_FMT = /\b(?:format|format_args)!\s*\(/g;
// `.kind()` stays only for `std::io::ErrorKind` (a fieldless enum: its Debug is safe); our own error types say `.code()`.
const ALLOWED_ARG = /\.code\(\)|\.kind\(\)|\broom_code\(|\bopen_code\(|\bapi_code\(/;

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
  const pieces = splitArgs(callText);
  if (pieces.length && /^target\s*:/.test(pieces[0])) pieces.shift();
  for (const raw of pieces) {
    const piece = raw.replace(/^[A-Za-z_]\w*\s*=(?!=)\s*/, '');
    if (/^(?:r#*)?"/.test(piece)) {
      const r = literalReason(piece);
      if (r) return r;
      continue;
    }
    // A format!/format_args! nested in an argument is a log line too: check its arguments, not only its literal.
    for (const fm of piece.matchAll(NESTED_FMT)) {
      const inner = reasonFor(readCall(piece, fm.index + fm[0].length - 1).text);
      if (inner) return inner;
    }
    const nested = literalReason(piece);
    if (nested) return nested;
    if (ALLOWED_ARG.test(piece)) continue;
    if (BARE_ERR_ARG.test(piece)) return `argument \`${piece}\` prints raw error text; log .code()`;
    if (FORBIDDEN_ARG.test(stripStrings(piece))) return `argument \`${piece}\` carries a size, fps, name or title`;
    if (IDENT_ARG.test(stripStrings(piece))) return `argument \`${piece}\` is a path, URL, identity or id; log a kind or code`;
  }
  return null;
}

function literalReason(text) {
  for (const m of text.matchAll(/r(#*)"[\s\S]*?"\1|"(?:[^"\\]|\\.)*"/g)) {
    const lit = m[0];
    if (NAMED_ERR.test(lit)) return 'a named error interpolation prints raw error text; log .code()';
    if (SIZE.test(lit)) return 'a {w}x{h} size in a log line says what is on screen';
    for (const p of lit.matchAll(/\{(\w+)(?::[^}]*)?\}/g)) {
      if (FORBIDDEN_ARG.test(p[1])) return `"${p[1]}" interpolated into a log line (size, fps, name or title)`;
      if (IDENT_NAME_RE.test(p[1])) return `"${p[1]}" interpolated into a log line (path, URL, identity or id)`;
    }
  }
  return null;
}

/** Blank out each `#[cfg(test)] mod … { … }` body (keeping newlines), so production code after it is still scanned. */
function maskTestModules(src) {
  let out = src;
  const re = /#\[cfg\(test\)\]\s*(?:(?:#\[[^\]]*\]|\/\/[^\n]*)\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*([{;])/g;
  for (const m of src.matchAll(re)) {
    let end = m.index + m[0].length;
    if (m[1] === '{') {
      let depth = 1;
      for (let i = end; i < src.length; i++) {
        const c = src[i];
        if (c === '"') { i = skipString(src, i); continue; }
        if (c === 'r' && /^r#*"/.test(src.slice(i, i + 8)) && !/[A-Za-z0-9_]/.test(src[i - 1] ?? '')) { i = skipRaw(src, i); continue; }
        if (c === "'" && src[i + 2] === "'") { i += 2; continue; }
        if (c === '/' && src[i + 1] === '/') { while (i < src.length && src[i] !== '\n') i++; continue; }
        if (c === '{') depth++;
        else if (c === '}' && --depth === 0) { end = i + 1; break; }
        end = i + 1;
      }
    }
    out = out.slice(0, m.index) + src.slice(m.index, end).replace(/[^\n]/g, ' ') + out.slice(end);
  }
  return out;
}

/** Leaks in one Rust source: `#[cfg(test)]` modules are skipped, code after them is not. */
export function findLeaks(source, file) {
  const src = maskTestModules(source);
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
