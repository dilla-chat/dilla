#!/usr/bin/env node
/**
 * The phones' views hold no word and no value of their own: those come from the design's data (gen-phone-design.mjs).
 * Refuses in .kt and .swift files a text, a colour, a length other than 0 and 1, a log call, and the network.
 *   - Signs without a letter or a digit (‹ · +) are no text: the design draws them, and its data has no word for them.
 *   - A preview may hold texts and values, a test tag its name, an annotation its arguments, Font.custom a font's name.
 *   - What the generator wrote is left out. View-models (ScreenModels) hold no view: there only the last two rules apply.
 * It reads the code as text, so it finds what is written plainly, not a value that hides behind a calculation.
 * `node scripts/check-phone-sources.mjs [folder…]`; without a folder, the sources of components and screens. Exit 1 on a finding.
 */
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SOURCES = ['clients/android/screens/src/main/kotlin', 'clients/ios/DillaUI/Sources/DillaUI'];
const MODELS = ['clients/ios/ScreenModels/Sources/ScreenModels'];
const GENERATED = /(^|\/)(Generated\/[^/]+\.swift|chat\/dilla\/design\/(Values|Words)\.kt)$/;

/** The code with every comment and every string's text blanked at the same place, and the strings: { at, text } without what they interpolate. */
function read(source, language) {
  const kotlin = language === 'kt';
  const code = source.split('');
  const texts = [];
  const blank = (from, to) => { for (let i = from; i < to; i += 1) if (code[i] !== '\n') code[i] = ' '; };
  /** Reads code from `i` to the bracket that closes the one before it, or to the end. */
  const readCode = (i, open, close) => {
    for (let depth = 0; i < source.length;) {
      if (source.startsWith('//', i)) {
        const end = source.indexOf('\n', i);
        blank(i, end < 0 ? source.length : end);
        i = end < 0 ? source.length : end;
      } else if (source.startsWith('/*', i)) {
        let nested = 1, end = i + 2;
        while (nested > 0 && end < source.length) {
          const step = source.startsWith('/*', end) ? 1 : source.startsWith('*/', end) ? -1 : 0;
          nested += step;
          end += step === 0 ? 1 : 2;
        }
        blank(i, end);
        i = end;
      } else if (kotlin && /^'(\\u.{4}|\\.|[^'\\])'/.test(source.slice(i, i + 8))) {
        const end = source.indexOf("'", i + (source[i + 1] === '\\' ? 3 : 2)) + 1;
        blank(i, end);
        i = end;
      } else if (source[i] === '"' || (!kotlin && /^#+"/.test(source.slice(i, i + 8)))) i = readString(i);
      else {
        if (source[i] === open) depth += 1;
        if (source[i] === close) {
          if (depth === 0) return i + 1;
          depth -= 1;
        }
        i += 1;
      }
    }
    return i;
  };
  const readString = (at) => {
    const raw = kotlin ? '' : /^#*/.exec(source.slice(at))[0];
    const triple = source.startsWith('"""', at + raw.length);
    const end = (triple ? '"""' : '"') + raw;
    let i = at + raw.length + (triple ? 3 : 1), text = '';
    const keep = (length) => { text += source.slice(i, i + length); blank(i, i + length); i += length; };
    while (i < source.length && (!source.startsWith(end, i) || (triple && source[i + end.length] === '"'))) {
      const name = kotlin ? /^\$(\w+|`[^`]+`)/.exec(source.slice(i, i + 100)) : null;
      if (kotlin ? source.startsWith('${', i) : source.startsWith(`\\${raw}(`, i)) i = readCode(i + (kotlin ? 2 : 2 + raw.length), kotlin ? '{' : '(', kotlin ? '}' : ')');
      else if (name !== null && !/^\d/.test(name[1])) i += name[0].length;
      else keep(!(kotlin && triple) && source.startsWith(`\\${raw}`, i) ? 2 + raw.length : 1);
    }
    texts.push({ at, text });
    return i + end.length;
  };
  readCode(0);
  return { code: code.join(''), texts };
}

/** Where the bracket at `at` closes, one past it. */
function closing(code, at) {
  const pairs = { '(': ')', '{': '}', '[': ']' };
  const open = code[at], close = pairs[open];
  for (let i = at, depth = 0; i < code.length; i += 1) {
    if (code[i] === open) depth += 1;
    if (code[i] === close && (depth -= 1) === 0) return i + 1;
  }
  return code.length;
}

/** The parts of the code that are previews: [from, to]. */
function previews(code, language) {
  const found = [];
  if (language === 'swift') {
    for (const m of code.matchAll(/#Preview\b|\bstruct\s+\w+\s*:\s*PreviewProvider\b/g)) {
      let at = m.index + m[0].length;
      if (/^\s*\(/.test(code.slice(at))) at = closing(code, code.indexOf('(', at));
      found.push([m.index, closing(code, code.indexOf('{', at))]);
    }
    return found;
  }
  for (const m of code.matchAll(/@\w*Preview\w*\b(?:\([^]*?\))?(?:\s*@\w+(?:\([^)]*\))?)*\s*(?:(?:private|internal|public)\s+)?fun\s+\w+\s*(?=\()/g)) {
    const from = closing(code, m.index + m[0].length);
    const body = /[{=]/.exec(code.slice(from));
    if (body === null) continue;
    let to = from + body.index;
    if (body[0] === '{') to = closing(code, to);
    else {
      // An expression goes on to the end of the line on which its brackets are closed.
      for (to += 1; to < code.length && !(code[to] === '\n' && code.slice(from + body.index + 1, to).trim() !== ''); to += 1) if ('({['.includes(code[to])) to = closing(code, to) - 1;
    }
    found.push([m.index, to]);
  }
  return found;
}

const NUMBER = /(?<![\w.])(?:\d[\d_]*(?:\.\d+)?|\.\d+)/g;
const isLength = (number) => ![0, 1].includes(Number(number.replaceAll('_', '')));

/** The lengths typed in Kotlin: `8.dp`, `(-20).dp`, `Dp(8f)`. */
function* kotlinLengths(code) {
  for (const m of code.matchAll(/(?<![\w.])(\d[\d_]*(?:\.\d+)?|\.\d+)f?\s*\)*\s*\.(?:dp|sp|em)\b/g)) if (isLength(m[1])) yield m.index;
  for (const m of code.matchAll(/\b(?:Dp|TextUnit)\(\s*-?(\d[\d_]*(?:\.\d+)?|\.\d+)/g)) if (isLength(m[1])) yield m.index;
}

// SwiftUI has no unit for a length, so it is known by its place: a call whose numbers are lengths, or a label.
const LENGTH_CALLS = new Set(['padding', 'frame', 'offset', 'cornerRadius', 'lineSpacing', 'kerning', 'tracking', 'baselineOffset', 'contentMargins', 'listRowSpacing', 'inset', 'blur', 'CGFloat', 'EdgeInsets', 'CGSize', 'CGRect', 'CGPoint']);
const LENGTH_LABELS = new Set(['spacing', 'horizontalSpacing', 'verticalSpacing', 'width', 'height', 'minWidth', 'maxWidth', 'minHeight', 'maxHeight', 'size', 'cornerRadius', 'cornerSize', 'lineWidth', 'minLength', 'radius', 'x', 'y', 'fixed', 'minimumDistance']);
const RATIO_CALLS = new Set(['UnitPoint', 'scaleEffect', 'rotation3DEffect']);
/** Where the numbers of an expression are that stand for a length: not a factor, a comparison, an index, or an argument of another call. */
function* lengthsIn(code, from, to) {
  for (let i = from; i < to; i += 1) if ((code[i] === '(' && /[\w)]/.test(code[i - 1] ?? '')) || code[i] === '[') code = code.slice(0, i) + ' '.repeat(closing(code, i) - i) + code.slice(closing(code, i));
  for (const m of code.slice(from, to).matchAll(NUMBER)) {
    const at = from + m.index;
    if (isLength(m[0]) && !/[*/%<>=]\s*-?$/.test(code.slice(from, at)) && !/^\s*(?:[*/%<>]|[=!]=|\.\.)/.test(code.slice(at + m[0].length, to))) yield at;
  }
}
function* swiftLengths(code) {
  for (const m of code.matchAll(/(\w+)\(/g)) {
    if (RATIO_CALLS.has(m[1])) continue;
    const end = closing(code, m.index + m[0].length - 1) - 1;
    for (let from = m.index + m[0].length, i = from; i <= end; i += 1) {
      if ('([{'.includes(code[i])) i = closing(code, i) - 1;
      else if (i === end || code[i] === ',') {
        const label = /^\s*(\w+)\s*:/.exec(code.slice(from, i));
        if (LENGTH_CALLS.has(m[1]) || LENGTH_LABELS.has(label?.[1])) yield* lengthsIn(code, from + (label?.[0].length ?? 0), i);
        from = i + 1;
      }
    }
  }
  for (const m of code.matchAll(/:\s*CGFloat\??\s*=\s*([^,)\n]+)/g)) yield* lengthsIn(code, m.index + m[0].length - m[1].length, m.index + m[0].length);
  for (const m of code.matchAll(/(?<![\w.])(\d[\d_]*(?:\.\d+)?)\s+as\s+CGFloat\b/g)) if (isLength(m[1])) yield m.index;
}

const COLOURS = {
  kt: /\b0x[0-9A-Fa-f_]{6,}|\bColor\s*\(|\bColor\.(?!Transparent\b|Unspecified\b)\w+/g,
  swift: /\b0x[0-9A-Fa-f_]{6,}|\b(?:UI|CG)?Color\s*\(|\b(?:UI|CG)?Color\.(?!clear\b)\w+|[(,:?]\s*\.(?:red|orange|yellow|green|mint|teal|cyan|blue|indigo|purple|pink|brown|white|gray|black)\b/g,
};
const LOGS = {
  kt: /(?<![\w.])(?:Log\.|print(?:ln)?\s*\()|\bandroid\.util\.Log\b|\bLogger\b|\bTimber\b|\bprintStackTrace\b|\bSystem\.(?:out|err)\b/g,
  swift: /(?<![\w.])(?:print|debugPrint|dump|NSLog)\s*\(|\bSwift\.print\b|\bos_log\b|\bOSLog\b|\bLogger\b/g,
};
const NETWORK = {
  kt: /\bjavax?\.net\b|\bokhttp3?\b|\bretrofit2?\b|\bio\.ktor\b|\bandroid\.webkit\b|\bHttpURLConnection\b/g,
  swift: /\bimport\s+(?:Network|WebKit|CFNetwork)\b|\bURLSession\w*|\bURLRequest\b|\bNWConnection\b|\bAsyncImage\b/g,
};
/** Before a string that is a name for the code, not a text. */
const NAMES = /(?:\btestTag|\.accessibilityIdentifier|\bFont\.custom|\bUIFont)\(\s*(?:name:\s*)?$/;

/** What a source holds that it may not: [{ line, what }]. */
export function check(source, language, { views = true } = {}) {
  const { code, texts } = read(source, language);
  const found = new Map();
  const line = (at) => source.slice(0, at).split('\n').length;
  const add = (at, what) => found.set(`${line(at)} ${what}`, { line: line(at), what });
  if (views) {
    const free = previews(code, language);
    for (const m of code.matchAll(/@\w+(?:[.:]\w+)*\(/g)) free.push([m.index, closing(code, m.index + m[0].length - 1)]);
    const inView = (at) => !free.some(([from, to]) => at >= from && at < to);
    for (const { at, text } of texts) if (/[\p{L}\p{N}\p{Extended_Pictographic}]/u.test(text.replace(/\\[nrt]/g, '')) && inView(at) && !NAMES.test(code.slice(0, at))) add(at, 'a text: words come from Words');
    for (const m of code.matchAll(COLOURS[language])) if (inView(m.index)) add(m.index, 'a colour: colours come from Colors');
    for (const at of language === 'kt' ? kotlinLengths(code) : swiftLengths(code)) if (inView(at)) add(at, 'a length: lengths come from Sizes and Type');
  }
  for (const m of code.matchAll(LOGS[language])) add(m.index, 'a log call: the shell logs nothing');
  for (const m of code.matchAll(NETWORK[language])) add(m.index, 'the network: the shell calls nothing');
  return [...found.values()].sort((a, b) => a.line - b.line);
}

const sourcesOf = (folder) => readdirSync(folder, { recursive: true, withFileTypes: true })
  .filter((entry) => entry.isFile() && /\.(kt|swift)$/.test(entry.name)).map((entry) => join(entry.parentPath, entry.name));

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const given = process.argv.slice(2).map((folder) => ({ folder: resolve(folder), views: true }));
  const usual = [...SOURCES.map((folder) => ({ folder, views: true })), ...MODELS.map((folder) => ({ folder, views: false }))]
    .map(({ folder, views }) => ({ folder: join(ROOT, folder), views }));
  let files = 0, wrong = 0;
  for (const { folder, views } of given.length > 0 ? given : usual) {
    const paths = existsSync(folder) && statSync(folder).isDirectory() ? sourcesOf(folder) : [];
    if (paths.length === 0) {
      console.error(`no Kotlin or Swift source in ${relative(ROOT, folder) || folder}`);
      if (given.length > 0) process.exit(2);
    }
    for (const path of paths.filter((each) => !GENERATED.test(each.replaceAll('\\', '/')))) {
      files += 1;
      for (const { line, what } of check(readFileSync(path, 'utf8'), path.endsWith('.kt') ? 'kt' : 'swift', { views })) {
        wrong += 1;
        console.error(`${relative(process.cwd(), path)}:${line}: ${what}`);
      }
    }
  }
  console.log(`checked ${files} phone sources, ${wrong} findings`);
  if (wrong > 0) process.exit(1);
}
