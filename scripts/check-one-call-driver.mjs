#!/usr/bin/env node
/**
 * One call driver (phone voice plan, section 2): the desktop and the phones run the same call driver,
 * clients/desktop/dilla-call-session, and join only through `Client::voice().join`, whose epoch follower is the
 * fail-closed one. Fails when
 *   - `fn apply_epoch`, `fn follow_mute` or `fn feed_epochs` is defined other than once in the repository's Rust sources
 *     (a second copy is a driver that the gates do not test; none at all means the check has lost what it guards), or
 *   - code that ships, outside clients/desktop/dilla-client, reaches past the voice feature to the calls: `Calls::join`,
 *     `.calls().join(…)`, the `Calls` handle itself (`calls::Calls`, or `Calls` imported from dilla_client::calls), or
 *     anything named `media_epoch`.
 * Out of scope for the second rule: dilla-client (it owns the calls), core/ (the core's own `DillaGroup::media_epoch` is
 * what dilla-client's call gate wraps), testkit/ (test support), and test code: files under a tests/, benches/ or
 * examples/ folder, a `tests.rs` or `*_tests.rs` module, and the item after `#[test]`, `#[<runtime>::test…]` or a
 * `#[cfg(…)]` that needs `test` (`cfg(test)`, `cfg(all(test, …))`): an item to its `;` or its own block, a field, a literal's
 * field, a match arm or a variant to its comma, and never past a bracket it did not open; in doubt, less is exempt. A cfg on a
 * feature alone ("testing") is shipping code
 * here. Comments and the text of strings are blanked first, so a name in either counts for nothing.
 * Never read: dot folders, target*, node_modules, build, core/vendor (third-party source).
 * `node scripts/check-one-call-driver.mjs [root]`: exit 1 on a finding.
 */
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';

export const GUARDED = ['apply_epoch', 'feed_epochs', 'follow_mute'];
export const DRIVER = 'clients/desktop/dilla-call-session';
const OWNER = 'clients/desktop/dilla-client/';
const BELOW = ['core/', 'testkit/'];
const SKIP_DIRS = /^(?:\..*|target.*|node_modules|build)$/;

/** Every .rs file under `root`, as a path relative to it with `/`. */
export function rustFiles(root) {
  const out = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      const rel = relative(root, path).split(sep).join('/');
      if (entry.isDirectory()) {
        if (!SKIP_DIRS.test(entry.name) && rel !== 'core/vendor') walk(path);
      } else if (entry.isFile() && entry.name.endsWith('.rs')) out.push(rel);
    }
  };
  walk(root);
  return out.sort();
}

/** Where the string or char literal that opens at `i` ends (one past it), or -1 when none opens there. */
function literalEnd(src, i) {
  const raw = /^b?r(#*)"/.exec(src.slice(i, i + 260));
  if (raw && !/\w/.test(src[i - 1] ?? '')) {
    const close = `"${raw[1]}`;
    const end = src.indexOf(close, i + raw[0].length);
    return end < 0 ? src.length : end + close.length;
  }
  if (src[i] === '"' || (src[i] === 'b' && src[i + 1] === '"' && !/\w/.test(src[i - 1] ?? ''))) {
    let k = src[i] === 'b' ? i + 2 : i + 1;
    while (k < src.length && src[k] !== '"') k += src[k] === '\\' ? 2 : 1;
    return k + 1;
  }
  if (src[i] === "'") {
    // A char literal closes within a few characters; a lifetime (`'a`) does not.
    const m = /^'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'\n])'/u.exec(src.slice(i, i + 16));
    return m ? i + m[0].length : -1;
  }
  return -1;
}

/** `src` with every comment and the inside of every string and char literal blanked; offsets and newlines kept. */
export function maskRust(src) {
  const out = src.split('');
  const blank = (from, to) => { for (let k = from; k < to; k += 1) if (out[k] !== '\n') out[k] = ' '; };
  for (let i = 0; i < src.length;) {
    if (src.startsWith('//', i)) {
      const end = src.indexOf('\n', i);
      blank(i, end < 0 ? src.length : end);
      i = end < 0 ? src.length : end;
    } else if (src.startsWith('/*', i)) {
      let depth = 0, k = i;
      while (k < src.length) {
        if (src.startsWith('/*', k)) { depth += 1; k += 2; } else if (src.startsWith('*/', k)) { depth -= 1; k += 2; if (depth === 0) break; } else k += 1;
      }
      blank(i, k);
      i = k;
    } else {
      const end = literalEnd(src, i);
      if (end < 0) { i += 1; continue; }
      // The quotes stay, so `"…"` still reads as one expression; what is between them goes.
      const open = src.indexOf(src[i] === "'" ? "'" : '"', i) + 1;
      blank(open, Math.max(open, end - 1 - (src.slice(i, end).match(/#*$/)?.[0].length ?? 0)));
      i = end;
    }
  }
  return out.join('');
}

const lineOf = (text, at) => text.slice(0, at).split('\n').length;

/** The `fn` definitions of the guarded names in `src`: [{ name, line }]. */
export function definitions(src) {
  const code = maskRust(src);
  const re = new RegExp(String.raw`\bfn\s+(${GUARDED.join('|')})\b`, 'g');
  return [...code.matchAll(re)].map((m) => ({ name: m[1], line: lineOf(code, m.index) }));
}

const CLOSE = { '{': '}', '(': ')', '[': ']' };

/** Where the bracket at `at` closes, one past it, or -1 when it never does (masked code: no bracket in a string or a comment). */
function closing(code, at) {
  const open = code[at], close = CLOSE[open];
  for (let i = at, depth = 0; i < code.length; i += 1) {
    if (code[i] === open) depth += 1;
    else if (code[i] === close && (depth -= 1) === 0) return i + 1;
  }
  return -1;
}

/** An attribute that makes the item after it test code. */
function testAttribute(attr) {
  const inner = attr.replace(/^#\[\s*|\s*\]$/g, '');
  if (/^(?:\w+::)*test\b/.test(inner)) return true; // #[test], #[tokio::test(…)], #[gpui::test]
  const cfg = /^cfg\s*\(([^]*)\)$/.exec(inner);
  if (!cfg) return false;
  // cfg(test) and cfg(all(test, …)): the item exists only in a test build. any(test, …) or not(test) may ship.
  const expr = cfg[1].trim();
  return expr === 'test' || /^all\s*\(\s*(?:[^]*,\s*)?test\s*(?:,[^]*)?\)$/.test(expr) && !/\b(?:any|not)\s*\(/.test(expr);
}

// An item that `;` or its own block ends: a comma at its level (generics, a where clause) does not end it.
const ITEM = /^(?:pub(?:\s*\([^()]*\))?\s+)?(?:(?:const|async|unsafe|default|extern(?:\s+"\s*")?)\s+)*(?:fn|struct|enum|union|trait|impl|mod|type|const|static|use|macro_rules\s*!)(?![\w])/;

/**
 * Where the thing an attribute stands on ends, from `from` (just past the attribute). An item (`fn`, `struct`, `impl`, `mod`,
 * …) ends at its `;` or with its own `{…}`. Anything else (a field, a literal's field, a match arm, a variant, an element, a
 * statement) also ends at a `,` at its own level. Both end before a bracket they did not open. Commas inside a field's generics
 * (`HashMap<K, V>`) are skipped; where a `<` may be a comparison and no `>` closes it, the first comma ends it: when the
 * extent is in doubt, less is exempt.
 */
function itemEnd(code, from) {
  let k = from;
  // Further attributes on the same item.
  for (;;) {
    while (k < code.length && /\s/.test(code[k])) k += 1;
    if (!code.startsWith('#[', k)) break;
    const end = closing(code, k + 1);
    if (end < 0) return k;
    k = end;
  }
  const item = ITEM.test(code.slice(k, k + 200));
  let firstComma = -1, angles = 0;
  for (let i = k; i < code.length; i += 1) {
    const c = code[i];
    // A `<` that no `>` closed was a comparison: the exempt part ends at the first comma after it.
    const doubt = !item && angles > 0 && firstComma >= 0;
    if (c === ';') return doubt ? firstComma : i + 1;
    if (c === '{') {
      if (doubt) return firstComma;
      const end = closing(code, i);
      return end < 0 ? i : end;
    }
    if (c === '(' || c === '[') {
      const end = closing(code, i);
      if (end < 0) return i;
      i = end - 1;
      continue;
    }
    if (c === '}' || c === ')' || c === ']') return item || angles === 0 || firstComma < 0 ? i : firstComma;
    if (item) continue;
    if (c === '<') angles += 1;
    else if (c === '>' && code[i - 1] !== '-' && code[i - 1] !== '=' && angles > 0) angles -= 1;
    else if (c === ',') {
      if (angles === 0) return i;
      if (firstComma < 0) firstComma = i;
    }
  }
  return item || angles === 0 || firstComma < 0 ? code.length : firstComma;
}

/** `code` (masked) with every item after a test attribute blanked. */
function withoutTests(code) {
  let out = code;
  for (let i = code.indexOf('#['); i >= 0; i = code.indexOf('#[', i + 1)) {
    const end = closing(code, i + 1);
    if (end < 0) break;
    if (!testAttribute(code.slice(i, end))) continue;
    const k = itemEnd(code, end);
    out = out.slice(0, i) + out.slice(i, k).replace(/[^\n]/g, ' ') + out.slice(k);
    i = Math.max(i, k - 1);
  }
  return out;
}

const BYPASSES = [
  [/\bCalls(?:\s*::\s*<[^<>]*>)?\s*::\s*join\b/g, '`Calls::join`: join through `Client::voice().join`'],
  [/\.\s*calls\s*\(\s*\)\s*\.\s*join\s*\(/g, '`.calls().join(…)`: join through `Client::voice().join`'],
  [/\bcalls\s*::\s*Calls\b/g, 'the `Calls` handle: calls are reached through `Client::voice()`'],
  [/\buse\s+dilla_client\s*::\s*calls\s*::\s*\{[^}]*\bCalls\b[^}]*\}/g, 'the `Calls` handle: calls are reached through `Client::voice()`'],
  [/\bmedia_epoch\b/g, '`media_epoch`: the media takes its keys from the `MediaLink`\'s epochs (dilla-call-session `feed_epochs`)'],
];

/** The places in `src`'s shipping code that reach past the voice feature: [{ line, why }]. */
export function bypasses(src) {
  const code = withoutTests(maskRust(src));
  const found = [];
  for (const [re, why] of BYPASSES) {
    for (const m of code.matchAll(re)) {
      const line = lineOf(code, m.index);
      // One finding a line: `calls::Calls::join` is one bypass, not two.
      if (!found.some((f) => f.line === line)) found.push({ line, why });
    }
  }
  return found.sort((a, b) => a.line - b.line);
}

/** Whether a file is test code as a whole. */
const testFile = (rel) => /(?:^|\/)(?:tests|benches|examples)\//.test(rel) || /(?:^|\/)(?:\w+_)?tests\.rs$/.test(rel);

/** The findings for the tree at `root`. */
export function checkOneCallDriver(root) {
  const problems = [];
  const defined = Object.fromEntries(GUARDED.map((name) => [name, []]));
  for (const rel of rustFiles(root)) {
    const src = readFileSync(join(root, rel), 'utf8');
    for (const { name, line } of definitions(src)) defined[name].push(`${rel}:${line}`);
    if (rel.startsWith(OWNER) || BELOW.some((b) => rel.startsWith(b)) || testFile(rel)) continue;
    for (const { line, why } of bypasses(src)) problems.push(`${rel}:${line}: ${why}`);
  }
  for (const [name, at] of Object.entries(defined)) {
    if (at.length !== 1) problems.push(`${name}: is defined ${at.length} times${at.length ? ` (${at.join(', ')})` : ''}; the one call driver is ${DRIVER}`);
  }
  return problems.sort();
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const root = process.argv[2] ?? process.cwd();
  const problems = checkOneCallDriver(root);
  if (problems.length) { console.error(problems.join('\n')); process.exit(1); }
  console.log('one call driver: ok');
}
