#!/usr/bin/env node
/**
 * Turns the phone design's data into Swift, Kotlin and platform resources, so that no view holds a value or a word:
 *   docs/design/mobile-handoff/return-2026-12-25/data/dilla-{tokens,words,screens}.json   the design as returned, never edited
 *   docs/design/mobile-handoff/return-2026-12-29-3/data/dilla-words-3.json                the words of its third answers
 *   clients/desktop/strings/                                                      the words both clients share
 *   clients/desktop/dilla-desktop-ui/{src/components/avatar.rs,assets/fonts}       the grounds of people's initials, and the fonts
 *   clients/phone-core/design/{words,values,icons}.json                           what the two do not hold, or hold otherwise
 *     ->  clients/android/screens/src/main/{kotlin/chat/dilla/design,res}  and  clients/ios/DillaUI/Sources/DillaUI/{Generated,Resources}
 *   clients/phone-core/design/{catalogue,cast}.json                               every screen and state, and the invented people in them
 *     ->  clients/android/gallery/src/main/kotlin/chat/dilla/gallery  and  clients/ios/ScreenModels/Sources/ScreenFixtures/Generated
 * `node scripts/gen-phone-design.mjs` writes; `--check` writes nothing and exits 1 when a file is stale, missing or left over.
 * A folder after it is the root to write to or to check, instead of the repository.
 *
 * words.json:  { desktop: [key], own: { key: { text, one?, where, platforms? } }, change: { key: { text?, one?, android?, ios?, split?, drop?, say?, why } }, neverOne: { key: why } }
 *   desktop    keys of the desktop's strings the phone uses. Their texts are never copied here.
 *   own        texts the artboards draw and neither the return nor the desktop holds: `where` is an artboard with the text
 *              (or with what it follows from), `platforms` the only ones that have it: ["android"] or ["ios"]
 *   text       the text for both platforms; `android`, `ios`: for one of them, and null where it has none
 *   one        the text for exactly one. A desktop key takes it by itself from its neighbour (`x.other` and `x.one`).
 *   split      several texts in one entry: { new key: text }. A new key can be changed like any other.
 *   neverOne   texts with {n} or {count} that read the same for one
 * values.json: { colors: { token: { value, from } }, sizes: { token: { ios, android, unit?, note?, from } }, firstEmoji: { value, from },
 *   type: { token: { family, weight, tracking, capitals, ios: { smallest, default, large }, android, note, from } } }: what the return leaves out, with the
 *   artboard it was read from. A size with a unit is a plain number, as in the return. A style of `type` gives [size, line] at three text sizes on the
 *   iPhone (xSmall, Large, xxxLarge) and at the normal one on Android; Android's other two follow from the iPhone's in the same proportion (its 0.85
 *   and 1.3). Beyond the largest drawn one a style grows to twice its size, with lines 1.3 times the size. Family "system": SF Pro and Roboto.
 * avatars.json: [{ name, ground, initials }], examples of the desktop's rule for a person without a picture, for the phones' tests:
 *   `ground` is the place in Colors.avatarGrounds, FNV-1a over the code points of `avatar58:<name>`, modulo their number.
 * icons.json:  { name: { view: "24", stroke or fill, shapes: [{ path | circle: [x, y, r] | rect: [x, y, w, h, r], fill?, alpha? }], from } }
 * catalogue.json: [{ id, artboard, title, family, kind, platforms, looks, spoken?, further?, actions?, why?, ours?, order? }], one entry for each state:
 *   id         "Start", "A-1.2" for the second drawing of States-A-1, "VoiceRoom:banner=left" for a value of an artboard's list
 *   kind       screen and component are built; system, web and later say why they are not; a table is only read
 *              later is not in the first version; next is drawn, and is built with a coming part of the app
 *              "K-2-rows:part=buttons" for a section of a component sheet: the sheet's own id is its first section
 *   spoken     the stops of a screen reader in their order, for the screens whose order is checked: a text, or { ios, android }
 *              where the phones say another one, null for the phone that has no such stop. How a switch stands and how full a bar is,
 *              the iPhone says as a part of the text ("· On", "· 30 %"), and Android has it from the system.
 *   further    stops that no board draws, of states that the phones' own page shows as well: [{ after: how many of `spoken` stand
 *              before them, stops }]. With them a page is read whole, and a phone that says anything else is wrong.
 *   actions    { stop: [name] }: what a reader is offered at a stop besides a tap, in that order. A name may be { ios, android } too.
 *   ours       for a state that no artboard draws: from which parts and words it is made. `artboard` is the nearest one.
 *   order      for a reading order that the design does not settle: what was chosen, and why
 * cast.json:   { people: { id: { name, handle, isBot? } }, servers: { id: { name, host, handle } }, texts: { group: { name: text } }, lists: { name: [text] } }
 *                A text may be { ios, android, why } where the phones' own names differ.
 */
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { entries } from './gen-gpui-strings.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const RETURN = 'docs/design/mobile-handoff/return-2026-12-25/data';
const RETURN_3 = 'docs/design/mobile-handoff/return-2026-12-29-3/data';
const RETURN_5 = 'docs/design/mobile-handoff/return-2026-12-30-5/data';
const DESIGN = 'clients/phone-core/design';
const DESKTOP_FONTS = 'clients/desktop/dilla-desktop-ui/assets/fonts';
const DESKTOP_AVATAR = 'clients/desktop/dilla-desktop-ui/src/components/avatar.rs';
const ANDROID_CODE = 'clients/android/screens/src/main/kotlin/chat/dilla/design';
const IOS_CODE = 'clients/ios/DillaUI/Sources/DillaUI/Generated';
const ANDROID_GALLERY = 'clients/android/gallery/src/main/kotlin/chat/dilla/gallery';
const IOS_FIXTURES = 'clients/ios/ScreenModels/Sources/ScreenFixtures/Generated';
export const ANDROID_RES = 'clients/android/screens/src/main/res';
export const IOS_RESOURCES = 'clients/ios/DillaUI/Sources/DillaUI/Resources';
const MADE = '@generated by scripts/gen-phone-design.mjs. Do not edit; run the script.';

/** The fonts, copied as they are; `name` is what a font calls itself, which is how iOS finds it. Android allows only small letters in a resource's name, and only fonts beside a font. */
export const FONTS = [
  { file: 'JetBrainsMono-Regular.ttf', android: 'font/jetbrains_mono_regular.ttf', name: 'JetBrainsMono-Regular', weight: 400, family: 'Mono' },
  { file: 'JetBrainsMono-SemiBold.ttf', android: 'font/jetbrains_mono_semibold.ttf', name: 'JetBrainsMono-SemiBold', weight: 600, family: 'Mono' },
  { file: 'JetBrainsMono-Bold.ttf', android: 'font/jetbrains_mono_bold.ttf', name: 'JetBrainsMono-Bold', weight: 700, family: 'Mono' },
  { file: 'DMSerifDisplay-Italic.ttf', android: 'font/dm_serif_display_italic.ttf', name: 'DMSerifDisplay-Italic', weight: 400, family: 'SerifItalic' },
  { file: 'OFL-JetBrainsMono.txt', android: 'raw/ofl_jetbrains_mono.txt' },
  { file: 'OFL-DMSerifDisplay.txt', android: 'raw/ofl_dm_serif_display.txt' },
].map((font) => ({ ...font, ios: `Fonts/${font.file}` }));

const json = (path) => JSON.parse(readFileSync(join(ROOT, path), 'utf8'));
export async function readSources() {
  return {
    tokens: json(`${RETURN}/dilla-tokens.json`),
    returned: [...json(`${RETURN}/dilla-words.json`), ...json(`${RETURN_3}/dilla-words-3.json`), ...json(`${RETURN_5}/dilla-words-5.json`)],
    desktop: new Map(await entries()),
    overlay: json(`${DESIGN}/words.json`),
    values: json(`${DESIGN}/values.json`),
    palette: palette(readFileSync(join(ROOT, DESKTOP_AVATAR), 'utf8')),
    icons: json(`${DESIGN}/icons.json`),
    screens: json(`${RETURN}/dilla-screens.json`),
    catalogue: json(`${DESIGN}/catalogue.json`),
    cast: json(`${DESIGN}/cast.json`),
  };
}

// ---- Names

/** A key's name in Swift and Kotlin: its words in camel case, with an `s` in front of a digit. */
export function camel(key) {
  const words = key.split(/[^A-Za-z0-9]+/).filter(Boolean);
  const name = words.map((word, i) => (i === 0 ? word[0].toLowerCase() : word[0].toUpperCase()) + word.slice(1)).join('');
  return /^\d/.test(name) ? `s${name}` : name;
}
/** Its name as an Android resource: `4_1.checking` is `s4_1_checking`. */
const resource = (key) => key.replace(/[^A-Za-z0-9]+/g, '_').replace(/^(?=\d)/, 's');

/** Words a language keeps for itself: a name that is one of them stands in backticks. */
const KOTLIN_WORDS = new Set('as break class continue do else false for fun if in interface is null object package return super this throw true try typealias typeof val var when while'.split(' '));
const SWIFT_WORDS = new Set('as associatedtype break case catch class continue default defer deinit do else enum extension fallthrough false fileprivate for func guard if import in init inout internal is let nil open operator private protocol public repeat rethrows return self static struct subscript super switch throw throws true try typealias var where while'.split(' '));
const quoted = (name, words) => (words.has(name) ? `\`${name}\`` : name);

/** Refuses two of `keys` that make one name. */
function oneNameEach(keys, what) {
  const seen = new Map();
  for (const key of keys) {
    const name = camel(key);
    if (seen.has(name)) throw new Error(`${seen.get(name)} and ${key}: two ${what} make the name ${name}`);
    seen.set(name, key);
  }
}

/** A text inside a comment: Kotlin's comments nest, and Swift's ends with the line. */
const remark = (text) => text.replaceAll('/*', '/ *').replaceAll('*/', '* /').replace(/\s*[\r\n]+\s*/g, ' ');

// ---- Values

const hex = (n) => Math.round(n).toString(16).toUpperCase().padStart(2, '0');
/** `#08090B` or `rgba(3,4,6,0.60)` as numbers. */
function colour(value) {
  const solid = /^#([0-9A-F]{2})([0-9A-F]{2})([0-9A-F]{2})$/i.exec(value);
  if (solid) return { rgb: solid.slice(1).map((part) => parseInt(part, 16)), alpha: 1 };
  const clear = /^rgba\((\d+),(\d+),(\d+),([\d.]+)\)$/.exec(value.replaceAll(' ', ''));
  if (clear) return { rgb: clear.slice(1, 4).map(Number), alpha: Number(clear[4]) };
  throw new Error(`not a colour: ${value}`);
}
/** The colours behind people's initials, from the desktop's avatar.rs: [hue in degrees, saturation and lightness in per cent]. */
export function palette(rust) {
  const [, count, list] = /\bPALETTE: \[\(u16, u8, u8\); (\d+)\] = \[([^\]]*)\]/.exec(rust) ?? [];
  if (list === undefined) throw new Error('avatar.rs: no PALETTE to read');
  const found = [...list.matchAll(/\((\d+), (\d+), (\d+)\)/g)].map((m) => m.slice(1).map(Number));
  if (found.length !== Number(count)) throw new Error(`avatar.rs: PALETTE says ${count} colours and ${found.length} can be read`);
  return found;
}
function hsl([h, s, l]) {
  const reach = (s / 100) * Math.min(l / 100, 1 - l / 100);
  const part = (n) => { const k = (n + h / 30) % 12; return Math.round(255 * (l / 100 - reach * Math.max(-1, Math.min(k - 3, 9 - k, 1)))); };
  return { rgb: [0, 8, 4].map(part), alpha: 1 };
}
const kotlinColour = ({ rgb, alpha }) => `Color(0x${hex(alpha * 255)}${rgb.map(hex).join('')})`;
const swiftColour = ({ rgb: [r, g, b], alpha }) => `Color(.sRGB, red: ${r} / 255, green: ${g} / 255, blue: ${b} / 255, opacity: ${alpha})`;

/** A token whose value is no colour is one of the two glows: an ellipse from the top, of `width` x `height` of the screen. */
function glow(value) {
  const m = /^radial-gradient\((\d+)% (\d+)% at (\d+)% (\d+)%, (#\w{6}) 0%, (rgba\([^)]*\)) (\d+)%\)$/.exec(value);
  if (m === null) throw new Error(`not a glow: ${value}`);
  const [width, height, x, y, end] = [1, 2, 3, 4, 7].map((i) => Number(m[i]) / 100);
  return { color: colour(m[5]), edge: colour(m[6]), width, height, x, y, end };
}

const FAMILIES = { mono: ['Mono', false], 'mono, capitals': ['Mono', true], 'serif italic': ['SerifItalic', false], system: ['System', false] };
const PLAIN_UNITS = ['% of height', '%', 'lines', 'rows', 'characters', 'parts', 'chips', 'tiles', 'signs', '% of a row'];

/** The four groups of tokens as lines of code: { Colors, Sizes, Type, Motion }, each a list of { name, kotlin, swift }. */
export function buildValues(tokens, own = {}, grounds = []) {
  const f = (n) => `${n}f`;
  const painted = (token, note, c) => ({ token, note, kotlin: ['Color', kotlinColour(c)], swift: ['Color', swiftColour(c)] });
  const read = (token, from) => {
    if (!from) throw new Error(`${token}: needs from, the artboard it was read from`);
    return `Read from ${from}.`;
  };
  const colors = tokens.colors.map(({ token, value, use }) => {
    if (!value.startsWith('radial-gradient')) return painted(token, use, colour(value));
    const g = glow(value);
    const args = (paint, number) => [`color${paint.is}${paint.of(g.color)}`, `edge${paint.is}${paint.of(g.edge)}`, ...['width', 'height', 'x', 'y', 'end'].map((k) => `${k}${paint.is}${number(g[k])}`)].join(', ');
    return { token, note: use, kotlin: ['GlowToken', `GlowToken(${args({ is: ' = ', of: kotlinColour }, f)})`], swift: ['GlowToken', `GlowToken(${args({ is: ': ', of: swiftColour }, String)})`] };
  });
  for (const [token, { value, from }] of Object.entries(own.colors ?? {})) colors.push(painted(token, read(token, from), colour(value)));
  colors.push(...grounds.map((ground, i) => painted(`avatar-ground-${i}`, '', hsl(ground))));
  if (grounds.length > 0) {
    const all = grounds.map((_, i) => `avatarGround${i}`).join(', ');
    colors.push({ token: 'avatar-grounds', note: "Behind the initials of a person or a bot without a picture. The name chooses: see avatars.json.", kotlin: ['List<Color>', `listOf(${all})`], swift: ['[Color]', `[${all}]`] });
  }
  for (const [token, { ios, android }] of Object.entries(own.sizes ?? {})) if (typeof ios !== 'number' || typeof android !== 'number') throw new Error(`${token}: needs a number for ios and for android`);
  const sizes = [
    ...tokens.sizes.map(({ iphone, ...size }) => ({ ...size, ios: iphone })),
    ...Object.entries(own.sizes ?? {}).map(([token, size]) => ({ token, unit: 'px', ...size, from: read(token, size.from) })),
  ].map(({ token, ios, android, unit, note: more, from }) => {
    // “px, square ends”: a length, and something to know about it.
    const [length, beside] = [/^px(?:, |$)/.test(unit), unit.replace(/^px,? ?/, '')];
    if (!length && !PLAIN_UNITS.includes(unit)) throw new Error(`${token}: a size in the unknown unit ${unit}`);
    const note = [length ? beside && `${beside[0].toUpperCase()}${beside.slice(1)}.` : `In ${unit}.`, from, more].filter(Boolean).join(' ');
    const dp = android < 0 ? `(${android}).dp` : `${android}.dp`;
    return { token, note, kotlin: length ? ['Dp', dp] : ['Int', `${android}`], swift: [length ? 'CGFloat' : 'Int', `${ios}`] };
  });
  const type = tokens.type.map((t) => {
    const [family, capitals] = FAMILIES[t.family] ?? [];
    if (family === undefined) throw new Error(`${t.token}: a style of the unknown family ${t.family}`);
    const list = [['size', t.size], ['line', t.line], ['weight', t.weight, 'Int'], ['tracking', t.tracking_em], ['largestSize', t.largest_size], ['largestLine', t.largest_line]];
    const kotlin = [...list.map(([k, v, int]) => `${k} = ${int ? v : f(v)}`), `family = TypeFamily.${family}`, `capitals = ${capitals}`];
    const swift = [...list.map(([k, v]) => `${k}: ${v}`), `family: .${camel(family)}`, `capitals: ${capitals}`];
    return { token: t.token, note: '', kotlin: ['TypeToken', `TypeToken(${kotlin.join(', ')})`], swift: ['TypeToken', `TypeToken(${swift.join(', ')})`] };
  });
  const tenth = (n) => Math.round(n * 10) / 10;
  for (const [token, t] of Object.entries(own.type ?? {})) {
    const [family] = FAMILIES[t.family] ?? [];
    if (family === undefined) throw new Error(`${token}: a style of the unknown family ${t.family}`);
    const { smallest, default: normal, large } = t.ios ?? {};
    if (![smallest, normal, large, t.android].every((pair) => Array.isArray(pair) && pair.length === 2)) throw new Error(`${token}: needs [size, line] at three sizes for ios and one for android`);
    const share = (pair, at) => [tenth(t.android[0] * pair[0] / normal[0]), tenth(t.android[1] * pair[1] / normal[1])];
    const made = (lang, [size, line], small, big) => {
      const [is, number, kind] = lang === 'kotlin' ? [' = ', f, `TypeFamily.${family}`] : [': ', String, `.${camel(family)}`];
      const fields = [['size', size], ['line', line], ['weight', t.weight, true], ['tracking', t.tracking ?? 0], ['largestSize', size * 2], ['largestLine', tenth(size * 2 * 1.3)]];
      const steps = [['smallestSize', small[0]], ['smallestLine', small[1]], ['largeSize', big[0]], ['largeLine', big[1]]].map(([k, v]) => `${k}${is}${number(v)}`).join(', ');
      return [...fields.map(([k, v, int]) => `${k}${is}${int ? v : number(v)}`), `family${is}${kind}`, `capitals${is}${Boolean(t.capitals)}`, `steps${is}TypeSteps(${steps})`].join(', ');
    };
    type.push({
      token, note: `${t.note} ${read(token, t.from)}`,
      kotlin: ['TypeToken', `TypeToken(${made('kotlin', t.android, share(smallest), share(large))})`],
      swift: ['TypeToken', `TypeToken(${made('swift', normal, smallest, large)})`],
    });
  }
  const motion = tokens.motion.map(({ token, ms, reduced_ms: reducedMs, reduced }) => {
    const curve = /^cubic-bezier\((.*)\)$/.exec(ms)?.[1].split(',').map(Number);
    if (curve !== undefined) {
      const args = (is, number) => ['x1', 'y1', 'x2', 'y2'].map((k, i) => `${k}${is}${number(curve[i])}`).join(', ');
      return { token, note: '', kotlin: ['CurveToken', `CurveToken(${args(' = ', f)})`], swift: ['CurveToken', `CurveToken(${args(': ', String)})`] };
    }
    if (!Number.isInteger(ms) || !Number.isInteger(reducedMs)) throw new Error(`${token}: a motion without its two times`);
    return { token, note: `Reduced motion: ${reduced}.`, kotlin: ['MotionToken', `MotionToken(ms = ${ms}, reducedMs = ${reducedMs})`], swift: ['MotionToken', `MotionToken(ms: ${ms}, reducedMs: ${reducedMs})`] };
  });
  const groups = { Colors: colors, Sizes: sizes, Type: type, Motion: motion };
  for (const list of Object.values(groups)) {
    oneNameEach(list.map(({ token }) => token), 'tokens');
    for (const token of list) token.name = camel(token.token);
  }
  return groups;
}

const KINDS = {
  Colors: "The design's colours. The names that start with `ic` replace others when the system asks for more contrast.",
  Sizes: 'Lengths, and plain numbers where the design counts, as lines or rows, or gives per cent. The names that start with `ic` are for more contrast.',
  Type: 'The text styles at the normal text size, and the largest each grows to.',
  Motion: 'Times in milliseconds, the second with reduced motion, and the one curve.',
};
const kotlinValues = (groups) => `// ${MADE}
package chat.dilla.design

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** System: Roboto, the phone's own face, for what people write. */
enum class TypeFamily { Mono, SerifItalic, System }

/** A style's size and line at the smallest text size (0.85) and at the large one (1.3), where the design draws them. */
data class TypeSteps(val smallestSize: Float, val smallestLine: Float, val largeSize: Float, val largeLine: Float)

/** A text style: sizes and lines in sp at the normal text size, tracking in em. */
data class TypeToken(
    val size: Float,
    val line: Float,
    val weight: Int,
    val tracking: Float,
    val largestSize: Float,
    val largestLine: Float,
    val family: TypeFamily,
    val capitals: Boolean,
    val steps: TypeSteps? = null,
)

data class MotionToken(val ms: Int, val reducedMs: Int)

/** The two handles of a cubic curve. */
data class CurveToken(val x1: Float, val y1: Float, val x2: Float, val y2: Float)

/** An ellipse of light around ([x], [y]), [width] by [height] of the screen: [color] in the middle, [edge] from [end] of the way out. */
data class GlowToken(
    val color: Color,
    val edge: Color,
    val width: Float,
    val height: Float,
    val x: Float,
    val y: Float,
    val end: Float,
)
${Object.entries(groups).map(([object, list]) => `
/** ${KINDS[object]} */
object ${object} {
${list.map(({ name, note, kotlin: [type, value] }) => `${note ? `    /** ${remark(note)} */\n` : ''}    val ${quoted(name, KOTLIN_WORDS)}: ${type} = ${value}\n`).join('')}}
`).join('')}`;
const swiftValues = (groups) => `// ${MADE}
import SwiftUI

/// system: SF Pro, the phone's own face, for what people write.
public enum TypeFamily: Sendable { case mono, serifItalic, system }

/// A style's size and line at the smallest text size (xSmall) and at the large one (xxxLarge), where the design draws them.
public struct TypeSteps: Equatable, Sendable {
  public let smallestSize: CGFloat
  public let smallestLine: CGFloat
  public let largeSize: CGFloat
  public let largeLine: CGFloat
}

/// A text style: sizes and lines in points at the normal text size, tracking in em.
public struct TypeToken: Equatable, Sendable {
  public let size: CGFloat
  public let line: CGFloat
  public let weight: Int
  public let tracking: CGFloat
  public let largestSize: CGFloat
  public let largestLine: CGFloat
  public let family: TypeFamily
  public let capitals: Bool
  public var steps: TypeSteps? = nil
}

public struct MotionToken: Equatable, Sendable {
  public let ms: Int
  public let reducedMs: Int
}

/// The two handles of a cubic curve.
public struct CurveToken: Equatable, Sendable {
  public let x1: Double
  public let y1: Double
  public let x2: Double
  public let y2: Double
}

/// An ellipse of light around (x, y), \`width\` by \`height\` of the screen: \`color\` in the middle, \`edge\` from \`end\` of the way out.
public struct GlowToken: Equatable, Sendable {
  public let color: Color
  public let edge: Color
  public let width: CGFloat
  public let height: CGFloat
  public let x: CGFloat
  public let y: CGFloat
  public let end: CGFloat
}
${Object.entries(groups).map(([object, list]) => `
/// ${KINDS[object]}
public enum ${object} {
${list.map(({ name, note, swift: [type, value] }) => `${note ? `  /// ${remark(note)}\n` : ''}  public static let ${quoted(name, SWIFT_WORDS)}: ${type} = ${value}\n`).join('')}}
`).join('')}`;

const FIRST = 'The emoji to react with that an account sees before it has picked five of its own, in this order.';
const kotlinFirst = (signs) => `\n/** ${FIRST} */\nval firstEmoji: List<String> = listOf(${signs.map((sign) => `"${sign}"`).join(', ')})\n`;
const swiftFirst = (signs) => `\n/// ${FIRST}\npublic let firstEmoji: [String] = [${signs.map((sign) => `"${sign}"`).join(', ')}]\n`;

// ---- Words

const HOLE = /\{(\w+)\}/g;
const holes = (text) => [...new Set([...text.matchAll(HOLE)].map((m) => m[1]))];
/** The placeholders that are whole numbers; every other one is a finished text. */
const NUMBERS = new Set(['n', 'count', 'online', 'conversations', 'shown', 'total', 'max', 'seconds']);
const OWN_FIELDS = ['text', 'one', 'where', 'platforms'];
const FIELDS = ['text', 'one', 'android', 'ios', 'split', 'drop', 'say', 'why'];

/** The desktop's text for one, beside the key of its plural: `x.other` or `x.n` and `x.one`, `x` and `xOne`. */
const desktopOne = (desktop, key) => {
  const beside = key.replace(/\.(other|n)$/, '.one');
  return desktop.get(beside === key ? `${key}One` : beside);
};

/** The placeholder that is counted: n or count, else the last one before the two texts part. */
function counted(text, one) {
  const usual = holes(text).find((name) => name === 'n' || name === 'count');
  if (usual !== undefined) return usual;
  let at = 0;
  while (at < text.length && text[at] === one[at]) at += 1;
  return holes(text.slice(0, at)).at(-1);
}

/**
 * Every word of the phones, sorted by key: { key, name, params: [{ name, type }], count?, android, ios }, where a
 * platform is null or { text, one? }. Throws on whatever words.json gets wrong.
 */
export function buildWords({ returned, desktop, overlay }) {
  const texts = new Map(returned.map(({ key, text }) => [key, { text }]));
  for (const key of overlay.desktop) {
    if (!desktop.has(key)) throw new Error(`${key}: no such key in the desktop's strings`);
    if (texts.has(key)) throw new Error(`${key}: twice`);
    texts.set(key, { text: desktop.get(key), one: desktopOne(desktop, key) });
  }
  const desktopKey = new Map([...desktop].map(([key, text]) => [text, key]));
  for (const [key, { text, one, where, platforms = ['android', 'ios'], ...odd }] of Object.entries(overlay.own)) {
    if (desktop.has(key)) throw new Error(`${key}: a key of the desktop's strings; list it under desktop`);
    if (texts.has(key)) throw new Error(`${key}: a key of the return; reword it under change`);
    // The same word only with the same singular: the desktop's "{n} files" without one is not our "{n} files" with "{n} file".
    if (desktopKey.has(text) && desktopOne(desktop, desktopKey.get(text)) === one) throw new Error(`${key}: the desktop says “${text}” as ${desktopKey.get(text)}; list that under desktop`);
    if (Object.keys(odd).length > 0) throw new Error(`${key}: a word of our own cannot hold ${Object.keys(odd).join(', ')}`);
    if (!text || !where) throw new Error(`${key}: a word of our own needs text, and where, the artboard that draws it`);
    if (platforms.length === 0 || platforms.some((name) => !['android', 'ios'].includes(name))) throw new Error(`${key}: platforms are android and ios`);
    texts.set(key, { text, one, ...(!platforms.includes('android') && { android: null }), ...(!platforms.includes('ios') && { ios: null }) });
  }
  const changes = Object.entries(overlay.change);
  for (const [key, change] of changes) {
    const odd = Object.keys(change).filter((field) => !FIELDS.includes(field));
    if (odd.length > 0) throw new Error(`${key}: a change cannot hold ${odd.join(', ')}`);
    if (!change.why?.trim()) throw new Error(`${key}: a change needs why, its reason`);
  }
  // Splits first, so that a new key can be changed too.
  for (const [key, { split }] of changes.filter(([, change]) => change.split)) {
    if (!texts.delete(key)) throw new Error(`${key}: no such key to split`);
    for (const [part, text] of Object.entries(split)) {
      if (texts.has(part)) throw new Error(`${part}: ${key} splits into a key that is there already`);
      texts.set(part, { text });
    }
  }
  for (const [key, change] of changes) {
    if (!texts.has(key)) {
      if (change.split) continue;
      throw new Error(`${key}: no such key to change`);
    }
    if (change.drop) texts.delete(key);
    else {
      const word = texts.get(key);
      texts.set(key, { ...word, text: change.text ?? word.text, one: change.one ?? (change.text ? undefined : word.one), android: change.android, ios: change.ios, say: change.say });
    }
  }
  for (const [key, { say }] of texts) if (say !== undefined && !texts.has(say)) throw new Error(`${key}: no such key to say: ${say}`);
  oneNameEach(texts.keys(), 'keys');
  for (const [key, why] of Object.entries(overlay.neverOne)) {
    if (!texts.has(key)) throw new Error(`neverOne: ${key}: no such key`);
    if (!why.trim()) throw new Error(`neverOne: ${key}: needs its reason`);
  }
  return [...texts].sort(([a], [b]) => (a < b ? -1 : 1)).map(([key, word]) => {
    const names = holes(word.text);
    const count = word.one === undefined ? undefined : counted(word.text, word.one);
    // “1 reply” is “{count} reply”: the number is written by the platform.
    let one = word.one === undefined || word.one.includes(`{${count}}`) ? word.one : word.one.replace(/\b1\b/, `{${count}}`);
    if (one === word.text) one = undefined; // the desktop spells out “1 of 10 left” beside “{count} of 10 left”
    if (one !== undefined && (count === undefined || !NUMBERS.has(count))) throw new Error(`${key}: a text for one, and nothing in it is counted`);
    if (one === undefined && names.some((name) => name === 'n' || name === 'count') && !overlay.neverOne[key]) throw new Error(`${key}: “${word.text}” needs one, or a place in neverOne`);
    if (one !== undefined && overlay.neverOne[key]) throw new Error(`${key}: has a text for one, and is in neverOne`);
    const platform = (own) => {
      if (own === null) return null;
      if (own === undefined) return { text: word.text, ...(one !== undefined && { one }) };
      if (holes(own).join() !== names.join()) throw new Error(`${key}: the text of one platform changes the placeholders`);
      if (one !== undefined) throw new Error(`${key}: a counted text cannot differ by platform`);
      return { text: own };
    };
    const made = { key, name: camel(key), params: names.map((name) => ({ name, type: NUMBERS.has(name) ? 'number' : 'text' })), count, ...(word.say && { say: camel(word.say) }), android: platform(word.android), ios: platform(word.ios) };
    if (made.android === null && made.ios === null) throw new Error(`${key}: a word for no platform; drop it`);
    return made;
  });
}

/** A text of an Android resource. `%` is doubled only where the text is formatted; spaces at the ends and in a row are kept. */
function androidText(text, params) {
  const escaped = text.replace(/\\/g, '\\\\').replace(/(['"])/g, '\\$1').replace(/^([@?])/, '\\$1').replace(/\n/g, '\\n')
    .replace(/^ | $|(?<= ) /g, '\\u0020').replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  if (params.length === 0) return escaped;
  return escaped.replace(/%/g, '%%').replace(HOLE, (_, name) => {
    const at = params.findIndex((param) => param.name === name);
    return `%${at + 1}$${params[at].type === 'number' ? ',d' : 's'}`;
  });
}

export function wordsXml(words) {
  const rows = words.filter(({ android }) => android !== null).map(({ key, params, android }) => {
    const text = androidText(android.text, params);
    if (android.one === undefined) return `    <string name="${resource(key)}"${params.length === 0 && text.includes('%') ? ' formatted="false"' : ''}>${text}</string>`;
    return `    <plurals name="${resource(key)}">
        <item quantity="one">${androidText(android.one, params)}</item>
        <item quantity="other">${text}</item>
    </plurals>`;
  });
  return `<?xml version="1.0" encoding="utf-8"?>\n<!-- ${MADE} -->\n<resources>\n${rows.join('\n')}\n</resources>\n`;
}

const comment = (word, say) => remark([word.text, word.one && `for one: ${word.one}`, say && `only drawn: a screen reader gets ${say}`].filter(Boolean).join(' · '));
const kotlinWords = (words) => `// ${MADE}
package chat.dilla.design

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import chat.dilla.screens.R

/** Every word the app says, by the key it has in the design or in the desktop's strings. */
object Words {
${words.filter(({ android }) => android !== null).map(({ key, name, params, count, say, android }) => {
    const args = params.map((param) => `, ${quoted(param.name, KOTLIN_WORDS)}`).join('');
    const call = android.one === undefined ? `stringResource(R.string.${resource(key)}${args})` : `pluralStringResource(R.plurals.${resource(key)}, ${quoted(count, KOTLIN_WORDS)}${args})`;
    const list = params.map((param) => `${quoted(param.name, KOTLIN_WORDS)}: ${param.type === 'number' ? 'Int' : 'String'}`).join(', ');
    return `    /** ${comment(android, say)} */\n    @Composable\n    fun ${name}(${list}): String =\n        ${call}\n`;
  }).join('\n')}}
`;

const swiftWords = (words) => `// ${MADE}
import Foundation

/// Every word the app says, by the key it has in the design or in the desktop's strings.
public enum Words {
  /// The app is in English whatever the phone's language is, so numbers and plurals are English too.
  private static let english = Locale(identifier: "en")

  private static func text(_ key: String, _ values: any CVarArg...) -> String {
    let format = Bundle.module.localizedString(forKey: key, value: nil, table: "Words")
    return values.isEmpty ? format : String(format: format, locale: english, arguments: values)
  }

${words.filter(({ ios }) => ios !== null).map(({ key, name, params, say, ios }) => {
    const list = params.map((param) => `${param.name}: ${param.type === 'number' ? 'Int' : 'String'}`).join(', ');
    const args = params.map((param) => `, ${quoted(param.name, SWIFT_WORDS)}`).join('');
    return `  /// ${comment(ios, say)}\n  public static func ${name}(${list}) -> String { Self.text("${key}"${args}) }\n`;
  }).join('\n')}}
`;

const unit = (value) => ({ stringUnit: { state: 'translated', value } });
/** A text of the string catalogue: `%1$@` and `%2$lld`, and `%` doubled only where the text is formatted. */
const appleText = (text, params) => (params.length === 0 ? text : text.replace(/%/g, '%%').replace(HOLE, (_, name) => {
  const at = params.findIndex((param) => param.name === name);
  return `%${at + 1}$${params[at].type === 'number' ? 'lld' : '@'}`;
}));
/** The words of `text` and `one` that differ, as [start, end of text, end of one]: whole words, with the counted number when it stands right before them. */
function parting(text, one, count) {
  const [a, b] = [text, one].map((whole) => whole.split(/(?<= )/));
  let start = 0, end = 0;
  const shorter = Math.min(a.length, b.length);
  while (start < shorter && a[start] === b[start]) start += 1;
  while (end < shorter - start && a.at(-1 - end) === b.at(-1 - end)) end += 1;
  if (a[start - 1]?.trim() === `{${count}}`) start -= 1;
  const cut = (parts) => [parts.slice(0, start).join(''), parts.slice(start, parts.length - end).join(''), parts.slice(parts.length - end).join('')];
  const [[before, other, after], [, single]] = [cut(a), cut(b)];
  const space = after !== '' && other.endsWith(' ') ? ' ' : '';
  return { before, after: space + after, other: other.trimEnd(), single: single.trimEnd() };
}
/** One word of Words.xcstrings. A counted one holds the words that change as a substitution, so that every value keeps its place. */
function catalogued({ params, count, ios }) {
  if (ios.one === undefined) return unit(appleText(ios.text, params));
  const { before, after, other, single } = parting(ios.text, ios.one, count);
  const form = (text) => {
    if (holes(text).some((name) => name !== count)) throw new Error(`“${ios.text}”: another value stands between the number and what it counts`);
    return unit(text.replaceAll('%', '%%').replace(`{${count}}`, '%arg'));
  };
  return {
    ...unit(`${appleText(before, params)}%#@${count}@${appleText(after, params)}`),
    substitutions: { [count]: { argNum: params.findIndex(({ name }) => name === count) + 1, formatSpecifier: 'lld', variations: { plural: { one: form(single), other: form(other) } } } },
  };
}
export const wordsCatalogue = (words) => `${JSON.stringify({
  sourceLanguage: 'en',
  strings: Object.fromEntries(words.filter(({ ios }) => ios !== null).map((word) => [word.key, { extractionState: 'manual', localizations: { en: catalogued(word) } }])),
  version: '1.0',
}, null, 2)}\n`;

// ---- Icons

const ARGUMENTS = { m: 2, l: 2, h: 1, v: 1, c: 6, s: 4, q: 4, t: 2, a: 7, z: 0 };
const tidyNumber = (n) => String(Math.round(n * 1000) / 1000);
/** A drawing as one path with every number apart: `a3 3 0 0 0-3 3` is `a3 3 0 0 0 -3 3`. A circle and a rounded corner become arcs. */
export function shapePath({ path, circle, rect }) {
  if (circle) {
    const [x, y, r] = circle;
    return `M${tidyNumber(x - r)} ${tidyNumber(y)} a${r} ${r} 0 1 0 ${2 * r} 0 a${r} ${r} 0 1 0 ${-2 * r} 0 Z`;
  }
  if (rect) {
    const [x, y, w, h, r = 0] = rect;
    const corner = (dx, dy) => (r === 0 ? '' : ` a${r} ${r} 0 0 1 ${dx} ${dy}`);
    const [across, down] = [w - 2 * r, h - 2 * r].map(tidyNumber);
    return `M${tidyNumber(x + r)} ${tidyNumber(y)} h${across}${corner(r, r)} v${down}${corner(-r, r)} h${-across}${corner(-r, -r)} v${-down}${corner(r, -r)} Z`;
  }
  const parts = [];
  for (const [, command, rest] of path.matchAll(/([a-zA-Z])([^a-zA-Z]*)/g)) {
    const numbers = rest.match(/-?(\d+\.?\d*|\.\d+)/g) ?? [];
    const each = ARGUMENTS[command.toLowerCase()];
    if (each === undefined || (each === 0 ? numbers.length > 0 : numbers.length === 0 || numbers.length % each !== 0)) throw new Error(`not a path: ${path} (at ${command}${rest})`);
    parts.push(command === 'z' ? 'Z' : `${command}${numbers.map((n) => tidyNumber(Number(n))).join(' ')}`);
  }
  if (!/^[Mm]/.test(parts[0] ?? '')) throw new Error(`not a path: ${path}`);
  return parts.join(' ');
}

export function buildIcons(icons) {
  oneNameEach(Object.keys(icons), 'icons');
  return Object.entries(icons).map(([name, { view, stroke, fill, cap = 'round', join: corner = 'round', shapes, from }]) => {
    if (!from) throw new Error(`${name}: needs from, the artboard it was read from`);
    if ((stroke === undefined) === (fill !== true)) throw new Error(`${name}: needs a stroke width or fill: true, and not both`);
    const [width, height = width] = view.split(' ').map(Number);
    return { name, file: `ic_${resource(name)}`, width, height, cap, corner, shapes: shapes.map((shape) => ({ ...shape, stroke: shape.fill || fill ? shape.stroke : stroke, fill: Boolean(shape.fill || fill) })) };
  });
}
const vector = ({ width, height, cap, corner, shapes }) => `<?xml version="1.0" encoding="utf-8"?>
<!-- ${MADE} -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="${width}dp"
    android:height="${height}dp"
    android:viewportWidth="${width}"
    android:viewportHeight="${height}">
${shapes.map((shape) => `    <path
        android:pathData="${shapePath(shape)}"${shape.fill ? `
        android:fillColor="#FFFFFFFF"${shape.alpha ? `
        android:fillAlpha="${shape.alpha}"` : ''}` : ''}${shape.stroke ? `
        android:strokeColor="#FFFFFFFF"
        android:strokeWidth="${shape.stroke}"
        android:strokeLineCap="${cap}"
        android:strokeLineJoin="${corner}"${shape.alpha ? `
        android:strokeAlpha="${shape.alpha}"` : ''}` : ''} />`).join('\n')}
</vector>
`;
const svg = ({ width, height, cap, corner, shapes }) => `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" fill="none">
${shapes.map((shape) => `  <path d="${shapePath(shape)}"${shape.fill ? ' fill="#000"' : ''}${shape.stroke ? ` stroke="#000" stroke-width="${shape.stroke}" stroke-linecap="${cap}" stroke-linejoin="${corner}"` : ''}${shape.alpha ? ` opacity="${shape.alpha}"` : ''}/>`).join('\n')}
</svg>
`;
const kotlinIcons = (icons) => `// ${MADE}
package chat.dilla.design

import chat.dilla.screens.R

/** The design's drawings, for painterResource. Each is one colour: tint it. */
object Icons {
${icons.map(({ name, file }) => `    val ${quoted(camel(name), KOTLIN_WORDS)}: Int = R.drawable.${file}\n`).join('')}}
`;
const swiftIcons = (icons) => `// ${MADE}
import SwiftUI

/// The design's drawings. Each takes the colour of its place, and a screen reader passes over it: what it stands for is said by its button or its row.
public enum Icons {
${icons.map(({ name, file }) => `  public static var ${quoted(camel(name), SWIFT_WORDS)}: Image { Image(decorative: "${file}", bundle: .module) }\n`).join('')}}
`;
const letterings = FONTS.filter(({ name }) => name);
const kotlinFonts = `// ${MADE}
package chat.dilla.design

import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import chat.dilla.screens.R

/** The families of the text styles, by the name each has in [TypeFamily]. */
object Fonts {
${['Mono', 'SerifItalic'].map((family) => `    val ${camel(family)}: FontFamily = FontFamily(
${letterings.filter((font) => font.family === family).map(({ android, weight }) => `        Font(R.${android.replace('/', '.').replace('.ttf', '')}, FontWeight(${weight})${family === 'SerifItalic' ? ', FontStyle.Italic' : ''}),\n`).join('')}    )
`).join('\n')}}
`;
const swiftFonts = `// ${MADE}
import Foundation

/// A font of the package: \`name\` is what Font.custom takes once the file at \`url\` is registered.
public struct FontFile: Equatable, Sendable {
  public let name: String
  public let weight: Int
  public let family: TypeFamily
  public var url: URL? { Bundle.module.url(forResource: name, withExtension: "ttf") }
}

public enum Fonts {
  public static let all: [FontFile] = [
${letterings.map(({ name, weight, family }) => `    FontFile(name: "${name}", weight: ${weight}, family: .${camel(family)}),\n`).join('')}  ]
}
`;
const contents = (more) => `${JSON.stringify({ ...more, info: { author: 'xcode', version: 1 } }, null, 2)}\n`;

// ---- The list of screens and states, and the cast

const FAMILIES_OF_SCREENS = ['signin', 'components', 'join', 'home', 'conversation', 'people', 'voice', 'call', 'you', 'system-messages'];
const SCREEN_KINDS = ['screen', 'component', 'system', 'web', 'later', 'next', 'table'];
const LOOKS = { normal: 'As designed.', large: 'The largest text.', small: '360 x 640.', contrast: 'Increased contrast.' };
const PLATFORMS = ['ios', 'android'];
const isBuilt = ({ kind }) => kind === 'screen' || kind === 'component';

const textsOn = (platform, stops) => stops.map((stop) => (typeof stop === 'string' ? stop : stop[platform])).filter((stop) => stop !== null);
/** All that a page says there: what is drawn, with the further stops in their places. */
const readOn = (platform, { spoken = [], further = [] }) => textsOn(platform, [...spoken, null].flatMap((stop, at) => [...further.filter(({ after }) => after === at).flatMap(({ stops }) => stops), ...(at < spoken.length ? [stop] : [])]));

/** Checks the list and gives what one platform builds: { ios, android }, each a map from the family to its entries. */
export function buildCatalogue(list) {
  const seen = new Set();
  for (const entry of list) {
    const { id, title, family, kind, platforms, looks, why, ours, order, spoken = [], further = [], actions = {} } = entry;
    const known = (what, values, all) => {
      const odd = values.filter((value) => !all.includes(value));
      if (odd.length > 0) throw new Error(`${id}: ${what} has no ${odd.join(', ')}`);
    };
    if (seen.has(id)) throw new Error(`${id}: twice`);
    seen.add(id);
    if (!title) throw new Error(`${id}: needs a title`);
    known('family', [family], FAMILIES_OF_SCREENS);
    known('kind', [kind], SCREEN_KINDS);
    known('platforms', platforms, PLATFORMS);
    known('looks', looks, Object.keys(LOOKS));
    if (platforms.length === 0) throw new Error(`${id}: platforms is empty`);
    if (isBuilt(entry) !== looks.includes('normal')) throw new Error(`${id}: looks belong to what is built, and to nothing else`);
    if (['system', 'web', 'later', 'next'].includes(kind) && !why?.trim()) throw new Error(`${id}: needs why it is not built`);
    if (ours !== undefined && !ours.trim()) throw new Error(`${id}: ours says from what it is made`);
    if (order !== undefined && (!order.trim() || spoken.length === 0)) throw new Error(`${id}: order says what was chosen for a reading order that is there`);
    for (const stop of [...spoken, ...further.flatMap(({ stops }) => stops), ...Object.values(actions).flat()]) if (typeof stop !== 'string') for (const platform of PLATFORMS) if (stop[platform] === undefined) throw new Error(`${id}: a stop needs a text for ${platform}, or null`);
    further.forEach(({ after, stops }, at) => {
      if (!(after > (further[at - 1]?.after ?? -1) && after <= spoken.length && stops.length > 0)) throw new Error(`${id}: further stops stand after so many of the drawn ones, in their order`);
    });
    for (const stop of Object.keys(actions)) if (!platforms.some((platform) => readOn(platform, entry).includes(stop))) throw new Error(`${id}: actions name no stop that is read: ${stop}`);
  }
  const on = (platform) => (entry) => {
    const read = readOn(platform, entry);
    const actions = Object.entries(entry.actions ?? {}).filter(([stop]) => read.includes(stop)).map(([stop, names]) => [stop, textsOn(platform, names)]).filter(([, names]) => names.length > 0);
    return { ...entry, spoken: textsOn(platform, entry.spoken ?? []), read, actions };
  };
  return Object.fromEntries(PLATFORMS.map((platform) => [platform, new Map(FAMILIES_OF_SCREENS.map((family) => [family, list.filter((entry) => isBuilt(entry) && entry.family === family && entry.platforms.includes(platform)).map(on(platform))]))]));
}
/** A text as a literal of the language: both read JSON's escapes, and Kotlin reads `$` too. */
const kotlinText = (text) => JSON.stringify(text).replaceAll('$', '\\$');
const swiftText = (text) => JSON.stringify(text);
const capital = (name) => name[0].toUpperCase() + name.slice(1);

const SPOKEN = `What a screen reader says, one text for each stop, in this order. The parts of a stop stand between ` + '` · `' + `.
What the system adds (button, tab, selected, 1 of 4) is left out.`;
const READ = 'the same with the stops of the states that no board draws, so all that the page says.';
const OFFERED = 'by its stop, what a reader is offered there besides a tap, in this order.';
const kotlinStops = (stops) => `listOf(\n${stops.map((stop) => `            ${kotlinText(stop)},\n`).join('')}        )`;
const swiftStops = (stops) => (stops.length === 0 ? '[]' : `[\n${stops.map((stop) => `      ${swiftText(stop)},\n`).join('')}    ]`);
/** The entries of each family in pieces with a function each: all of them together are more than one function on Android may hold. */
const IN_A_PIECE = 20;
const piecesOf = (families) => [...families].flatMap(([family, entries]) => Array.from({ length: Math.ceil(entries.length / IN_A_PIECE) }, (_, at) => ({ name: `${camel(family)}${at + 1}`, family, entries: entries.slice(at * IN_A_PIECE, (at + 1) * IN_A_PIECE) })));
const kotlinCatalogue = (families) => `// ${MADE}
package chat.dilla.gallery

enum class Family(val id: String) {
${[...families.keys()].map((family) => `    ${capital(camel(family))}("${family}"),`).join('\n')}
}

enum class Look(val id: String) {
${Object.entries(LOOKS).map(([look, note]) => `    /** ${note} */\n    ${capital(look)}("${look}"),`).join('\n')}
}

/**
 * [spoken]: ${SPOKEN.replace('\n', '\n * ')}
 * [read]: ${READ}
 * [actions]: ${OFFERED}
 */
data class CatalogueEntry(
    val id: String,
    val title: String,
    val family: Family,
    val looks: List<Look>,
    val spoken: List<String>,
    val read: List<String> = spoken,
    val actions: Map<String, List<String>> = emptyMap(),
)

/** Every screen, state and component of the design that is built on Android. */
object Catalogue {
${piecesOf(families).map(({ name, family, entries }) => `    private fun ${name}(): List<CatalogueEntry> = listOf(
${entries.map(({ id, title, looks, spoken, read, actions }) => `        CatalogueEntry(${kotlinText(id)}, ${kotlinText(title)}, Family.${capital(camel(family))}, listOf(${looks.map((look) => `Look.${capital(look)}`).join(', ')}), ${spoken.length === 0 ? 'emptyList()' : kotlinStops(spoken)}${read.length === spoken.length ? '' : `,\n            read = ${kotlinStops(read)}`}${actions.length === 0 ? '' : `,\n            actions = mapOf(\n${actions.map(([stop, names]) => `                ${kotlinText(stop)} to listOf(${names.map(kotlinText).join(', ')}),\n`).join('')}            )`}),`).join('\n')}
    )
`).join('\n')}
    val entries: List<CatalogueEntry> = listOf(${piecesOf(families).map(({ name }) => `${name}()`).join(', ')}).flatten()

    /** Always in the same order, so part i of n of a sweep is every n-th entry from i on. */
    fun of(family: Family): List<CatalogueEntry> = entries.filter { it.family == family }
}
`;
const swiftCatalogue = (families) => `// ${MADE}

public enum Family: String, CaseIterable, Sendable {
${[...families.keys()].map((family) => `  case ${camel(family)} = "${family}"`).join('\n')}
}

public enum Look: String, CaseIterable, Sendable {
${Object.entries(LOOKS).map(([look, note]) => `  /// ${note}\n  case ${look}`).join('\n')}
}

public struct CatalogueEntry: Equatable, Identifiable, Sendable {
  public let id: String
  public let title: String
  public let family: Family
  public let looks: [Look]
  /// ${SPOKEN.replace('\n', '\n  /// ')}
  public let spoken: [String]
  /// ${capital(READ)}
  public let read: [String]
  /// ${capital(OFFERED)}
  public let actions: [String: [String]]
}

/// Every screen, state and component of the design that is built on the iPhone.
public enum Catalogue {
${[...families].map(([family, entries]) => `  private static let ${camel(family)}: [CatalogueEntry] = [
${entries.map(({ id, title, looks, spoken, read, actions }) => `    CatalogueEntry(id: ${swiftText(id)}, title: ${swiftText(title)}, family: .${camel(family)}, looks: [${looks.map((look) => `.${look}`).join(', ')}], spoken: ${swiftStops(spoken)}, read: ${swiftStops(read)}, actions: [${actions.length === 0 ? ':' : `\n${actions.map(([stop, names]) => `      ${swiftText(stop)}: [${names.map(swiftText).join(', ')}],\n`).join('')}    `}]),`).join('\n')}
  ]
`).join('\n')}
  public static let entries: [CatalogueEntry] = [${[...families.keys()].map(camel).join(', ')}].flatMap { $0 }

  /// Always in the same order, so part i of n of a sweep is every n-th entry from i on.
  public static func of(_ family: Family) -> [CatalogueEntry] { entries.filter { $0.family == family } }
}
`;

const CAST = 'The invented people, servers and texts of the design, for fixtures and tests only.';
/** cast.json as { people, servers, texts, lists } for each platform, with every name checked. */
export function buildCast({ people, servers, texts, lists }) {
  oneNameEach([...Object.keys(people), 'people', ...Object.keys(servers), 'servers', ...Object.keys(lists)], 'names of the cast');
  for (const [id, { name, handle }] of Object.entries(people)) if (!name || !handle) throw new Error(`${id}: a person needs a name and a handle`);
  for (const [id, { name, host, handle }] of Object.entries(servers)) if (!name || !host || !handle) throw new Error(`${id}: a server needs a name, a host and Ada's handle there`);
  for (const [group, held] of Object.entries(texts)) for (const [name, text] of Object.entries(held)) {
    if (typeof text !== 'string' && ![text.ios, text.android, text.why].every((each) => typeof each === 'string' && each.trim())) throw new Error(`${group}.${name}: needs a text for ios, one for android, and why they differ`);
  }
  return Object.fromEntries(PLATFORMS.map((platform) => [platform, {
    people: Object.entries(people).map(([id, { name, handle, isBot = false }]) => ({ id, name, handle, isBot })),
    servers: Object.entries(servers).map(([id, { name, host, handle }]) => ({ id, name, host, handle })),
    texts: Object.entries(texts).map(([group, held]) => [capital(group), Object.entries(held).map(([name, text]) => [name, typeof text === 'string' ? text : text[platform]])]),
    lists: Object.entries(lists),
  }]));
}
/** The fields of a person or a server as arguments: `id = "ada", …` or `id: "ada", …`. */
const fields = (held, is, text) => Object.entries(held).map(([field, value]) => `${field}${is}${typeof value === 'string' ? text(value) : value}`).join(', ');
const kotlinCast = ({ people, servers, texts, lists }) => `// ${MADE}
package chat.dilla.gallery

data class CastPerson(val id: String, val name: String, val handle: String, val isBot: Boolean)

/** [handle] is Ada's on the server's instance. */
data class CastServer(val id: String, val name: String, val host: String, val handle: String)

/** ${CAST} */
object Cast {
${[['CastPerson', 'people', people], ['CastServer', 'servers', servers]].map(([type, all, held]) => `${held.map((one) => `    val ${quoted(one.id, KOTLIN_WORDS)}: ${type} = ${type}(${fields(one, ' = ', kotlinText)})\n`).join('')}    val ${all}: List<${type}> = listOf(${held.map(({ id }) => quoted(id, KOTLIN_WORDS)).join(', ')})\n`).join('\n')}
${lists.map(([name, held]) => `    val ${quoted(name, KOTLIN_WORDS)}: List<String> = listOf(${held.map(kotlinText).join(', ')})\n`).join('')}
${texts.map(([group, held]) => `    object ${group} {\n${held.map(([name, text]) => `        const val ${quoted(name, KOTLIN_WORDS)} = ${kotlinText(text)}\n`).join('')}    }\n`).join('\n')}}
`;
const swiftCast = ({ people, servers, texts, lists }) => `// ${MADE}

public struct CastPerson: Equatable, Identifiable, Sendable {
  public let id: String
  public let name: String
  public let handle: String
  public let isBot: Bool
}

public struct CastServer: Equatable, Identifiable, Sendable {
  public let id: String
  public let name: String
  public let host: String
  /// Ada's on the server's instance.
  public let handle: String
}

/// ${CAST}
public enum Cast {
${[['CastPerson', 'people', people], ['CastServer', 'servers', servers]].map(([type, all, held]) => `${held.map((one) => `  public static let ${quoted(one.id, SWIFT_WORDS)}: ${type} = ${type}(${fields(one, ': ', swiftText)})\n`).join('')}  public static let ${all}: [${type}] = [${held.map(({ id }) => quoted(id, SWIFT_WORDS)).join(', ')}]\n`).join('\n')}
${lists.map(([name, held]) => `  public static let ${quoted(name, SWIFT_WORDS)}: [String] = [${held.map(swiftText).join(', ')}]\n`).join('')}
${texts.map(([group, held]) => `  public enum ${group} {\n${held.map(([name, text]) => `    public static let ${quoted(name, SWIFT_WORDS)} = ${swiftText(text)}\n`).join('')}  }\n`).join('\n')}}
`;

// ---- Files

/** Every generated file: path from the root -> what it holds. */
export async function generate(sources) {
  const from = sources ?? await readSources();
  const words = buildWords(from), values = buildValues(from.tokens, from.values, from.palette), icons = buildIcons(from.icons);
  const screens = buildCatalogue(from.catalogue), cast = buildCast(from.cast);
  const assets = `${IOS_RESOURCES}/Icons.xcassets`;
  return new Map([
    [`${ANDROID_CODE}/Values.kt`, kotlinValues(values) + kotlinFirst(from.values.firstEmoji.value)],
    [`${ANDROID_CODE}/Words.kt`, kotlinWords(words)],
    [`${ANDROID_CODE}/Icons.kt`, kotlinIcons(icons)],
    [`${ANDROID_CODE}/Fonts.kt`, kotlinFonts],
    [`${ANDROID_RES}/values/words.xml`, wordsXml(words)],
    [`${IOS_CODE}/Values.swift`, swiftValues(values) + swiftFirst(from.values.firstEmoji.value)],
    [`${IOS_CODE}/Words.swift`, swiftWords(words)],
    [`${IOS_CODE}/Icons.swift`, swiftIcons(icons)],
    [`${IOS_CODE}/Fonts.swift`, swiftFonts],
    [`${IOS_RESOURCES}/Words.xcstrings`, wordsCatalogue(words)],
    [`${ANDROID_GALLERY}/Catalogue.kt`, kotlinCatalogue(screens.android)],
    [`${ANDROID_GALLERY}/Cast.kt`, kotlinCast(cast.android)],
    [`${IOS_FIXTURES}/Catalogue.swift`, swiftCatalogue(screens.ios)],
    [`${IOS_FIXTURES}/Cast.swift`, swiftCast(cast.ios)],
    [`${assets}/Contents.json`, contents({})],
    ...icons.flatMap((icon) => [
      [`${ANDROID_RES}/drawable/${icon.file}.xml`, vector(icon)],
      [`${assets}/${icon.file}.imageset/${icon.file}.svg`, svg(icon)],
      // A template is drawn in the colour of its place, and stays sharp at every size.
      [`${assets}/${icon.file}.imageset/Contents.json`, contents({ images: [{ filename: `${icon.file}.svg`, idiom: 'universal' }], properties: { 'preserves-vector-representation': true, 'template-rendering-intent': 'template' } })],
    ]),
    ...FONTS.flatMap(({ file, android, ios }) => {
      const bytes = readFileSync(join(ROOT, DESKTOP_FONTS, file));
      return [[`${ANDROID_RES}/${android}`, bytes], [`${IOS_RESOURCES}/${ios}`, bytes]];
    }),
  ]);
}

/** Files in the folders that hold nothing but generated ones, which no source makes any more. */
function leftOver(files, root) {
  const walk = (folder) => (existsSync(join(root, folder)) ? readdirSync(join(root, folder), { recursive: true, withFileTypes: true }) : [])
    .filter((entry) => entry.isFile()).map((entry) => relative(root, join(entry.parentPath, entry.name)).replaceAll('\\', '/'));
  const own = [IOS_CODE, IOS_FIXTURES, `${IOS_RESOURCES}/Icons.xcassets`, `${IOS_RESOURCES}/Fonts`].flatMap(walk);
  // Words, values and fonts come from here alone, in every variant of their folder; of the drawings only the icons do.
  const resources = walk(ANDROID_RES).filter((path) => /^(?:(?:values|font|raw)(?:-[^/]*)?\/|drawable(?:-[^/]*)?\/ic_)/.test(path.slice(ANDROID_RES.length + 1)));
  return [...own, ...resources].filter((path) => !files.has(path));
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const root = resolve(process.argv.slice(2).find((arg) => arg !== '--check') ?? ROOT);
  const files = await generate();
  if (process.argv.includes('--check')) {
    const stale = [...files].filter(([path, held]) => !existsSync(join(root, path)) || !readFileSync(join(root, path)).equals(Buffer.from(held))).map(([path]) => path);
    const wrong = [...stale, ...leftOver(files, root).map((path) => `${path} (no source makes it)`)];
    if (wrong.length > 0) {
      console.error(`stale generated files (run node scripts/gen-phone-design.mjs):\n  ${wrong.join('\n  ')}`);
      process.exit(1);
    }
  } else {
    for (const [path, held] of files) {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), held);
    }
    console.log(`wrote ${files.size} files under clients/android and clients/ios`);
    // What stands beside the words may be somebody's work, not an old file of ours: it is named, and stays.
    for (const path of leftOver(files, root)) {
      if (/\/res\/(?:values|raw)/.test(path)) {
        console.error(`${path}: no source makes it; take it away by hand`);
        process.exitCode = 1;
      } else rmSync(join(root, path));
    }
  }
}
