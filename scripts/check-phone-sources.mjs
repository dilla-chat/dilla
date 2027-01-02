#!/usr/bin/env node
/**
 * The phones' views hold no word and no value of their own: those come from the design's data (gen-phone-design.mjs).
 * Refuses in .kt and .swift files a text, a colour, a length other than 0 and 1, a text style of the system's, a resource
 * taken by hand (R.string, stringResource), a tap without a role, a log call (but in Diag: see below), the network, and what tells the phone which file
 * plays or keeps files by itself (a media session, Now Playing, the disk cache of a loader). For the last it reads the settings of
 * the apps too: what Gradle and Swift packages bring in, Info.plist and what it is made from, and the manifests.
 *   - Signs without a letter or a digit (‹ · +) are no text: the design draws them, and its data has no word for them.
 *   - A colour or a length that changes when the phone asks for more contrast comes from the look, not from Colors or Sizes.
 *   - The mark of a camera gets two words in one call: “cam”, which is drawn, and “camera”, which is said.
 *   - A tap may go without a role where a comment on its line, or alone on the line above, says why: `// no role: …`.
 *   - A preview may hold texts and values, an annotation its arguments; and a name for the code is no text: a test tag, an
 *     id, a key, a content type, a semantics key, an animation's label, Font.custom's font, what error() says to a developer.
 *   - Every source under clients/android and clients/ios is read, and a new folder counts as views until RULES says otherwise. The
 *     gallery and its fixtures invent their texts and lengths: there those two rules do not hold. Tests, models and package
 *     files hold no view, or one that is wrong on purpose: there only the last three rules hold.
 *   - The one log is Diag (clients/android/app/…/Diag.kt, clients/ios/App/Dilla/Diag.swift; phone voice plan, section 6): it
 *     logs only in a debug build, as fixed when the app is built (Kotlin: `if (BuildConfig.DEBUG) Log.d("dilla", code.name)`
 *     as one statement; Swift: `code.rawValue` inside `#if DEBUG`), holds no state that could turn it on, and takes a DiagCode
 *     alone, an enum with no value of its own, never a name, an id or an error's text. A call of it anywhere names a DiagCode
 *     case, nothing else.
 *   - What the generator wrote for the views is left out, file by file.
 *   - No file that a tool makes for one person or one Mac is in git: Xcode's per-user state (it names devices) and what
 *     generate.sh writes. Ignoring them is not enough, as `git add -f` takes them anyway.
 * It reads the code as text, so it finds what is written plainly, not a value that hides behind a calculation.
 * `node scripts/check-phone-sources.mjs [folder…]`: all rules for these folders; without one, all of the above. Exit 1 on a finding.
 */
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const SOURCES = ['clients/android/screens/src/main/kotlin', 'clients/ios/DillaUI/Sources/DillaUI'];
/** Which rules hold below a path, by the first that fits: `gallery` and `code` as above, everything else is `views`. */
const RULES = [
  ['clients/android/gallery/src/test/', 'code'],
  ['clients/android/gallery/src/main/', 'gallery'],
  // The app: its models, the engine's adapter and the activity that hosts the screens draw nothing themselves.
  ['clients/android/app/src/test/', 'code'],
  ['clients/android/app/src/androidTest/', 'code'],
  // The instrumented test of the release as R8 shrinks it (-PdillaReleaseTest): it draws nothing either.
  ['clients/android/app/src/androidTestProbe/', 'code'],
  ['clients/android/app/src/main/kotlin/chat/dilla/app/', 'code'],
  // The engine's module: its Kotlin is generated outside the repository, and its own tests draw nothing.
  ['clients/android/engine/', 'code'],
  [`${SOURCES[0]}/chat/dilla/model/`, 'code'],
  ['clients/ios/Gallery/App/', 'gallery'],
  ['clients/ios/Gallery/', 'code'],
  ['clients/ios/ScreenModels/Sources/ScreenFixtures/', 'gallery'],
  ['clients/ios/ScreenModels/', 'code'],
  ['clients/ios/PhoneClient/', 'code'],
  ['clients/ios/App/WalkUITests/', 'code'],
  ['clients/ios/App/Dilla/DillaApp.swift', 'code'],
  // A voice call's CallKit and audio session: they draw nothing.
  ['clients/ios/App/Dilla/Voice/', 'code'],
  // The app's one log draws nothing.
  ['clients/ios/App/Dilla/Diag.swift', 'code'],
  ['clients/ios/App/TestHost/', 'code'],
  ['clients/ios/DillaUI/Package.swift', 'code'],
];
/** The one file of the iPhone app that may speak to CallKit (the phone voice plan: CallKit now), under CALLKIT_ONLY below. */
export const CALLKIT = 'clients/ios/App/Dilla/Voice/CallKitSystem.swift';
/** The iPhone app's Info.plist, made from the Dilla target's block of App/project.yml: there alone a voice call goes on in the background. */
const CALLS_IN_BACKGROUND = /(?:^|\/)clients\/ios\/App\/Dilla\/Info\.plist$/;
const APP_PROJECT = /(?:^|\/)clients\/ios\/App\/project\.yml$/;
/** The Dilla target's block of App/project.yml, as checkShipping finds it: [from, to), or null. */
function dillaTarget(project) {
  const start = project.search(/^ {2}Dilla:\s*$/m);
  if (start < 0) return null;
  const end = project.slice(start + 1).search(/^ {2}\S[^\n]*:\s*$/m);
  return [start, end < 0 ? project.length : start + 1 + end];
}
/**
 * What CallKit may be told in that file: its one generic handle and caller name, `Self.name` (a word of the design, declared once),
 * never a channel's, a server's or a person's, nor a contact; Recents turned off (they are on unless turned off), never video, and
 * no other name for a CallKit type that another file could use.
 */
const CALLKIT_ONLY = /\bCXHandle\b(?!\(type:\s*\.generic,\s*value:\s*Self\.name\))|\blocalizedCallerName\b(?!\s*=\s*Self\.name\s*(?:;|\n|$))|\bremoteHandle\b(?!\s*=\s*CXHandle\(type:\s*\.generic,\s*value:\s*Self\.name\)\s*(?:;|\n|$))|\blocalizedName\b(?!\s*[:=]\s*Self\.name\s*[)\n;])|\bcontactIdentifier\b|\bincludesCallsInRecents\b(?!\s*=\s*false\b)|\b(?:supportsVideo|isVideo|hasVideo)\b(?!\s*=\s*false\b)|\btypealias\s+\w+\s*=\s*CX|\bhandle\s*:(?!\s*CXHandle\()|\b(?:let|var|func|case)\s+name\b|\bname\s*:\s*[A-Za-z([]|\bname\s+in\b/g;
const THE_NAME = /\bprivate\s+static\s+let\s+name\s*=\s*Words\.callsystemDillaVoice\(\)[ \t]*(?=;|\n|$)/;
/** More of the rules in that file, beyond one expression: a line that goes on after the name, a configuration given afterwards, the system's pictures and sounds. */
const CALLKIT_MORE = /\bSelf\.name\b[^\n]*\n\s*[+.?&|]|\.configuration\s*=|\b(?:iconTemplateImageData|ringtoneSound)\b/g;
/**
 * The reviewed text of CALLKIT, SHA-256 with its line endings made \n: the rules above are a first layer, this the one that holds. A change
 * of that file changes this in the same commit, where a reviewer sees both.
 */
export const CALLKIT_PIN = 'ab13280cdc3e9c91801e516ca3279b25d64eedc0de66f7cf7dc1091b65522904';
export const isPinnedCallKit = (source) => createHash('sha256').update(source.replace(/\r\n?/g, '\n')).digest('hex') === CALLKIT_PIN;
/** In the whole iPhone app (clients/ios/App): CallKit from its one file, and nothing that reaches a property, a method or a class by its name. */
const BY_NAME = /\bimport\s+CallKit\b|\bsetValue\s*\(|\bvalue\s*\(\s*forKey\b|\bNS(?:Selector|Class)FromString\b|\bperform\s*\(\s*(?:#selector|Selector\s*\()/g;
const CALLKIT_SAYS = 'CallKit is told the one generic name and nothing of a channel, a server or a person; no Recents, no video';
/** What CallKit shows, reached from any file but CallKitSystem.swift. */
const CALLKIT_SHOWS = /\b(?:localizedCallerName|remoteHandle|contactIdentifier)\b|\blocalizedName\s*[:=]/g;
/**
 * The one file of the Android app that may speak to Telecom, run the call's foreground service and post a notification (the phone voice
 * plan, task A4): Core-Telecom's call and the CallStyle notification, under TELECOM_ONLY below and pinned by TELECOM_PIN, as CALLKIT is.
 */
export const TELECOM = 'clients/android/app/src/main/kotlin/chat/dilla/app/VoiceCallService.kt';
/** The design's one name for every call, as that file takes it. */
const THE_WORD = String.raw`getString\(ScreensR\.string\.callsystem_dilla_voice\)`;
/**
 * What Telecom and the notification may be told there: the one name, the one address, an outgoing audio call; a person who is that name and
 * nothing more; no picture, no text beside it, no call log, no video, nothing public on the lock screen.
 */
const TELECOM_ONLY = new RegExp([
  String.raw`\bCallAttributesCompat\s*\((?!\s*${THE_WORD}\s*,\s*ADDRESS\s*,\s*CallAttributesCompat\.DIRECTION_OUTGOING\s*\))`,
  String.raw`\bPerson\.Builder\s*\(\s*\)(?!\.setName\(${THE_WORD}\)\.build\(\))`,
  String.raw`\bsetStyle\s*\((?!NotificationCompat\.CallStyle\.forOngoingCall\(name,\s*leave\)\))`,
  String.raw`\bsetContentTitle\s*\((?!getString\(ScreensR\.string\.voice_dock_connected\)\))`,
  String.raw`\b(?:setLargeIcon|setIcon|IconCompat|setUri|setKey|addPerson|setFullScreenIntent|setContentText|setSubText|setTicker|setContentInfo|setLocusId|setShortcutId|EXTRA_LOG_SELF_MANAGED_CALLS|CALL_TYPE_VIDEO_CALL|SUPPORTS_STREAM|SUPPORTS_TRANSFER|VISIBILITY_PUBLIC|VISIBILITY_SECRET|setLockscreenVisibility|forIncomingCall|forScreeningCall|PhoneAccount\w*|TelecomManager|ConnectionService)\b`,
].join('|'), 'g');
const TELECOM_SAYS = 'Telecom and the notification are told the one name and nothing of a channel, a server or a person; no picture, no call log, private on the lock screen';
/** What that file may use of what LOCK_SCREEN refuses everywhere else. */
const TELECOM_MAY = /^(?:NotificationCompat|NotificationManager|NotificationChannel|CallStyle|startForeground|androidx\.core\.telecom|android\.telecom)$/;
/** What reaches Telecom or a notification by its name, past the words above (a class or a service named in a text): refused in every Android file. */
const ANDROID_BY_NAME = /\bClass\.forName\s*\(\s*"(?:android\.telecom|androidx\.core\.telecom|android\.app\.Notification|androidx\.core\.app\.Notification)|\bgetSystemService\s*\(\s*"(?:notification|telecom)"/g;
/** The reviewed text of TELECOM, as CALLKIT_PIN. */
export const TELECOM_PIN = 'f4b5f6b624535782281bcbad70e53801daa88888013ee850b7b593d67025503d';
export const isPinnedTelecom = (source) => createHash('sha256').update(source.replace(/\r\n?/g, '\n')).digest('hex') === TELECOM_PIN;
/** The one file of each phone that may log (the rules above). */
export const DIAG = new Set(['clients/android/app/src/main/kotlin/chat/dilla/app/Diag.kt', 'clients/ios/App/Dilla/Diag.swift']);
export const rulesOf = (path) => RULES.find(([start]) => path.startsWith(start))?.[1] ?? 'views';
const GENERATED = new Set(['Values', 'Words', 'Icons', 'Fonts'].flatMap((name) => [`${SOURCES[0]}/chat/dilla/design/${name}.kt`, `${SOURCES[1]}/Generated/${name}.swift`]));

/** The files that build the palette: they alone take the colours and lengths that change with contrast from Colors and Sizes. */
const PALETTES = new Set([`${SOURCES[0]}/chat/dilla/design/Look.kt`, `${SOURCES[1]}/Design/Look.swift`]);
export const buildsPalette = (path) => PALETTES.has(path);
/** The one that gives the rows of a list their keys. */
export const keysRows = (path) => path === `${SOURCES[0]}/chat/dilla/components/Lists.kt`;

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
  for (const m of code.matchAll(/@(?!PreviewParameter\b)\w*Preview\w*\b(?:\([^]*?\))?(?:\s*@\w+(?:\([^)]*\))?)*\s*(?:(?:private|internal|public)\s+)?fun\s+\w+\s*(?=\()/g)) {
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

/** The arguments of the call whose bracket opens at `at`: { label, from, to }, without the label. */
function* argumentsOf(code, at) {
  const end = closing(code, at) - 1;
  for (let from = at + 1, i = from; i <= end; i += 1) {
    if (i < end && '([{'.includes(code[i])) i = closing(code, i) - 1;
    else if (i === end || code[i] === ',') {
      const label = /^\s*(\w+)\s*(?::|=(?!=))/.exec(code.slice(from, i));
      yield { label: label?.[1], from: from + (label?.[0].length ?? 0), to: i };
      from = i + 1;
    }
  }
}
/** The code of an expression with what stands in the brackets of a call or an index blanked: those numbers count something else. */
function outer(code, from, to) {
  for (let i = from; i < to; i += 1) {
    if ((code[i] === '(' && /[\w)]/.test(code[i - 1] ?? '') && !/\b(?:min|max)$/.test(code.slice(from, i))) || code[i] === '[') code = code.slice(0, i) + ' '.repeat(closing(code, i) - i) + code.slice(closing(code, i));
  }
  return code;
}

// Compose's shapes take a bare number as pixels.
const PIXEL_CALLS = /\b(?:Stroke|CornerRadius|RoundedCornerShape|CutCornerShape)(?=\()/g;
const NO_PIXELS = new Set(['percent', 'miter']);
/** The lengths typed in Kotlin: `8.dp`, `(-20).dp`, `(8 * n).dp`, `Dp(8f)`, `8.toDp()`, `Stroke(4f)`. */
function* kotlinLengths(code) {
  const unit = String.raw`\s*\.(?:(?:dp|sp|em)\b|to(?:Dp|Sp)\()`;
  for (const m of code.matchAll(new RegExp(String.raw`(?<![\w.])(\d[\d_]*(?:\.\d+)?|\.\d+)f?\s*\)*${unit}`, 'g'))) if (isLength(m[1])) yield m.index;
  for (const m of code.matchAll(/(?<![\w)])\(/g)) {
    const end = closing(code, m.index);
    if (!new RegExp(`^${unit}`).test(code.slice(end))) continue;
    for (const n of outer(code, m.index + 1, end - 1).slice(m.index, end).matchAll(NUMBER)) if (isLength(n[0])) yield m.index + n.index;
  }
  for (const m of code.matchAll(/\b(?:Dp|TextUnit)\(\s*(?:value\s*=\s*)?-?(\d[\d_]*(?:\.\d+)?|\.\d+)/g)) if (isLength(m[1])) yield m.index;
  for (const m of code.matchAll(PIXEL_CALLS)) for (const { label, from, to } of argumentsOf(code, m.index + m[0].length)) if (!NO_PIXELS.has(label)) yield* lengthsIn(code, from, to);
}

// SwiftUI has no unit for a length, so it is known by its place: a call whose numbers are lengths, or a label.
const LENGTH_CALLS = new Set(['padding', 'frame', 'offset', 'cornerRadius', 'lineSpacing', 'kerning', 'tracking', 'baselineOffset', 'contentMargins', 'listRowSpacing', 'safeAreaPadding', 'inset', 'blur', 'height', 'fixed', 'adaptive', 'flexible', 'CGFloat', 'EdgeInsets', 'CGSize', 'CGRect', 'CGPoint']);
const LENGTH_LABELS = new Set(['spacing', 'horizontalSpacing', 'verticalSpacing', 'width', 'height', 'minWidth', 'idealWidth', 'maxWidth', 'minHeight', 'idealHeight', 'maxHeight', 'top', 'leading', 'bottom', 'trailing', 'topLeading', 'topTrailing', 'bottomLeading', 'bottomTrailing', 'topLeadingRadius', 'topTrailingRadius', 'bottomLeadingRadius', 'bottomTrailingRadius', 'size', 'cornerRadius', 'cornerSize', 'lineWidth', 'minLength', 'radius', 'x', 'y', 'fixed', 'minimumDistance']);
const RATIO_CALLS = new Set(['UnitPoint', 'scaleEffect', 'rotation3DEffect']);
/** Where the numbers of an expression are that stand for a length: not a factor, a comparison, an index, or an argument of another call. */
function* lengthsIn(code, from, to) {
  code = outer(code, from, to);
  for (const m of code.slice(from, to).matchAll(NUMBER)) {
    const at = from + m.index;
    if (isLength(m[0]) && !/[*/%<>=]\s*-?$/.test(code.slice(from, at)) && !/^\s*(?:[*/%<>]|[=!]=|\.\.)/.test(code.slice(at + m[0].length, to))) yield at;
  }
}
function* swiftLengths(code) {
  for (const m of code.matchAll(/(\w+)\(/g)) {
    if (RATIO_CALLS.has(m[1])) continue;
    for (const { label, from, to } of argumentsOf(code, m.index + m[0].length - 1)) if (LENGTH_CALLS.has(m[1]) || LENGTH_LABELS.has(label)) yield* lengthsIn(code, from, to);
  }
  // A property or a function that gives a length.
  for (const m of code.matchAll(/(?::|->)\s*CGFloat\??\s*\{/g)) yield* lengthsIn(code, m.index + m[0].length, closing(code, m.index + m[0].length - 1) - 1);
  for (const m of code.matchAll(/:\s*CGFloat\??\s*=\s*([^,)\n]+)/g)) yield* lengthsIn(code, m.index + m[0].length - m[1].length, m.index + m[0].length);
  for (const m of code.matchAll(/(?<![\w.])(\d[\d_]*(?:\.\d+)?)\s+as\s+CGFloat\b/g)) if (isLength(m[1])) yield m.index;
}

const COLOURS = {
  kt: /\b0x[0-9A-Fa-f_]{6,}|\bColor\s*\(|\bColor\.(?!Transparent\b|Unspecified\b)\w+|\bMaterialTheme\.colorScheme\b/g,
  swift: /\b0x[0-9A-Fa-f_]{6,}|(?<![\w)\]])\.(?:ultraThin|thin|regular|thick|ultraThick)Material\b|\bMaterial\.\w+|\b(?:UI|CG)?Color\s*\(|\b(?:UI|CG)?Color\.(?!clear\b)\w+|(?:[(,:?[{]|(?<![=!<>])=|\breturn)\s*\.(?:red|orange|yellow|green|mint|teal|cyan|blue|indigo|purple|pink|brown|white|gray|black)\b/g,
};
// SwiftUI's own shades of a style. Elsewhere `.primary` is a name like any other, such as a button's kind.
const STYLE_CALLS = /\.(?:foregroundStyle|foregroundColor|tint|fill|stroke|strokeBorder|border|background|backgroundStyle|listItemTint)(?=\()|:\s*Color\??\s*=(?=\s*\.)/g;
const SHADES = /(?<![\w)\]])\.(?:primary|secondary|tertiary|quaternary|quinary|accentColor|bar)\b/g;
/** The colours of Colors that have a twin for more contrast (T-414), and the twins. The accent has one too, but only as a sign: as a ground it stays. */
const CHANGING = /\bColors\s*\.\s*(?:text2|textBody|controlEdgePhone|controlEdgePhoneRaised|hairline2|hairline|scrim|chipOnPicture|ic[A-Z]\w*)\b/g;
/** The lengths of Sizes that have a twin for more contrast, and the twins; some twins stand for no usual length at all. */
const CHANGING_LENGTHS = /\bSizes\s*\.\s*(?:speakingRing|ic[A-Z]\w*)\b/g;
/** Where the drawn word of the camera's mark is not in one call with the spoken one. */
function* unspokenMarks(code) {
  for (const { index } of code.matchAll(/\bvoiceRoomCam\b/g)) {
    let open = index - 1;
    for (let depth = 0; open >= 0 && !(code[open] === '(' && depth === 0); open -= 1) {
      if (code[open] === ')') depth += 1;
      if (code[open] === '(') depth -= 1;
    }
    if (open < 0 || !/\bvoiceCameraOn\b/.test(code.slice(open, closing(code, open)))) yield index;
  }
}
const TAPS = 'clickable|combinedClickable|toggleable|triStateToggleable|selectable';
/** The taps that a screen reader hears as no button. One that comes through another name, or a role in a variable, is not understood. */
function* tapsWithoutRole(code, language) {
  const plain = language === 'swift' ? /\.on(?:Tap|LongPress)Gesture\b|\b(?:(?:Spatial)?Tap|LongPress)Gesture\s*(?:\.\s*init\s*)?(?:\(|=)/g : new RegExp(`\\bdetectTapGestures\\s*[({]|::\\s*(?:${TAPS})\\b`, 'g');
  for (const m of code.matchAll(plain)) yield m.index;
  if (language !== 'kt') return;
  for (const m of code.matchAll(new RegExp(`(?<!\\bfun\\s+(?:<[^>]*>\\s*)?(?:\\w+\\.)*)\\b(?:${TAPS})\\s*(?=[({])`, 'g'))) {
    const at = m.index + m[0].length;
    const given = code[at] === '(' ? [...argumentsOf(code, at)] : [];
    if (!given.some(({ label, from, to }) => (['role', 'onClickLabel'].includes(label) && code.slice(from, to).replace(/[\s()]/g, '') !== 'null') || /^\s*Role\./.test(code.slice(from, to)))) yield m.index;
  }
}
const NO_ROLE = /\/\/\s*no role:\s*\S/;
function* colours(code, language) {
  for (const m of code.matchAll(COLOURS[language])) yield m.index;
  if (language !== 'swift') return;
  for (const m of code.matchAll(STYLE_CALLS)) {
    const from = m.index + m[0].length;
    const to = code[from] === '(' ? closing(code, from) : from + /^[^\n]*/.exec(code.slice(from))[0].length;
    for (const n of code.slice(from, to).matchAll(SHADES)) yield from + n.index;
  }
}
const SYSTEM_STYLES = /(?:\.font\(\s*(?:\.system\(\s*)?|\bFont)\.(?:largeTitle|title[23]?|headline|subheadline|body|callout|footnote|caption2?)\b/g;
const RESOURCES = /(?<!\w)R\.(?:string|plurals|color|dimen)\b|\b(?:string|pluralString|color|dimension)Resource\s*\(/g;
const LOGS = {
  kt: /(?<![\w.])(?:Log\.|print(?:ln)?\s*\()|\bandroid\.util\.Log\b|\bLogger\b|\bTimber\b|\bprintStackTrace\b|\bSystem\.(?:out|err)\b/g,
  swift: /(?<![\w.])(?:print|debugPrint|dump|NSLog)\s*\(|\bSwift\.print\b|\bos_log\b|\bOSLog\b|\bLogger\b/g,
};
const NETWORK = {
  kt: /\bjavax?\.net\b|\bokhttp3?\b|\bretrofit2?\b|\bio\.ktor\b|\bandroid\.webkit\b|\bHttpURLConnection\b/g,
  swift: /\bimport\s+(?:Network|WebKit|CFNetwork)\b|\bURLSession\w*|\bURLRequest\b|\bNWConnection\b|\bAsyncImage\b/g,
};
/** What tells the phone which file plays, or keeps files on its disk by itself: a lock screen would show the name of what somebody sent, and nobody would clear the copy. */
const KEEPS_OR_TELLS = {
  kt: /\bMedia(?:Library|Browser)?Session\w*|\bMedia(?:Browser|Controller)\w*|\bMediaStyle\b|\bSimpleCache\b|\bCacheDataSource\b|\bcoil3?\.|\bbumptech\b|\bsquareup\.picasso\b|\bDownloadManager\b|\bDownloadService\b|\bPlayerNotificationManager\b|\benterPictureInPictureMode\b|\bPictureInPictureParams\b|\bcom\.facebook\.(?:fresco|drawee|imagepipeline)\b/g,
  swift: /\bAVPlayerViewController\b|\bVideoPlayer\b|\bMPNowPlaying\w*|\bMPRemoteCommand\w*|\bupdatesNowPlayingInfoCenter\s*=\s*true\b|\bURLCache\b|\bAVAssetDownload\w*|\bAVPictureInPicture\w*|\b(?:allowsPictureInPicturePlayback|canStartPictureInPicture\w*)\b(?!\s*=\s*false\b)|\bimport\s+(?:Kingfisher|SDWebImage\w*|Nuke\w*)\b/g,
};
const TELLS = 'a player or a loader that tells the phone what it plays, or keeps it on the disk';
/** What puts the app on the lock screen or into a notification. Calls come to both with M4, with the boards' words only: the name, never a picture or a message. */
const LOCK_SCREEN = {
  kt: /\b(?:setShowWhenLocked|setTurnScreenOn|requestDismissKeyguard|FLAG_SHOW_WHEN_LOCKED|FLAG_TURN_SCREEN_ON|FLAG_DISMISS_KEYGUARD|setFullScreenIntent|NotificationCompat|NotificationManager(?:Compat)?|NotificationChannel(?:Compat|Group)?|NOTIFICATION_SERVICE|TELECOM_SERVICE|CallStyle|ConnectionService|TelecomManager|PhoneAccount\w*|startForeground|RemoteViews|setLockscreenVisibility|VISIBILITY_PUBLIC)\b|\bNotification\.Builder\b|(?<![\w.])(?:android\.app\.)?Notification\s*\(|\bandroidx?\.core\.telecom\b|\bandroid\.telecom\b/g,
  swift: /\bUNUserNotificationCenter\b|\bUNMutableNotificationContent\b|\bUNNotificationServiceExtension\b|\bCX[A-Z][a-z]\w*|\bPKPushRegistry\w*|\bActivityKit\b|\bregisterForRemoteNotifications\b/g,
};
const LOCKED = 'the lock screen or a notification: calls come to them with M4, with the name only, never a picture or a message';
/** The same as a dependency. */
const ARTIFACTS = /\bmedia3-(?:session|ui)\b|\bandroidx\.media:media\b|\bcom\.facebook\.fresco\b|\bio\.coil-kt\b|\bbumptech\b|\bsquareup\.picasso\b|\b(?:Kingfisher|SDWebImage\w*|Nuke)(?:\.git)?["']/g;
/** What lets a sound or a call go on once the app is left (audio; voip, without which CallKit refuses a call): the iPhone app's target alone
 * may have them (a call), and the players still stop. */
const GOES_ON = {
  plist: /<key>\s*UIBackgroundModes\s*<\/key>\s*<array>(?:(?!<\/array>)[^])*?<string>\s*(?:audio|voip)\s*<\/string>/g,
  yml: /\b(?:INFOPLIST_KEY_)?UIBackgroundModes\b["']?\s*:\s*(?:["']?(?:audio|voip)\b|\[[^\]]*\b(?:audio|voip)\b|(?:\s*-\s*["']?\w[\w-]*["']?[ \t]*\n)*\s*-\s*["']?(?:audio|voip)\b)/g,
  xml: /\bforegroundServiceType\s*=\s*"[^"]*\bmediaPlayback\b|\bsupportsPictureInPicture\s*=\s*"true"|\b(?:showWhenLocked|turnScreenOn|showOnLockScreen|showForAllUsers)\s*=\s*"true"/g,
};
/**
 * An activity that other apps may start, in a task that other apps may join: one of them could put its own page in the app's task and be taken
 * for it (task hijacking). The application, or each such activity, has an empty taskAffinity.
 */
const HIJACKED = 'an activity that others may start, in a task that another app may join: give it, or the application, taskAffinity=""';
function joinable(code) {
  if (/<application\b[^>]*\btaskAffinity\s*=\s*""/.test(code)) return [];
  return [...code.matchAll(/<activity\b[^>]*>/g)].filter(([tag]) => /\bexported\s*=\s*"true"/.test(tag) && !/\btaskAffinity\s*=\s*""/.test(tag)).map((m) => m.index);
}
/** The one service that may hold the microphone or a call in the background: VoiceCallService (the phone voice plan, task A4). */
const CALL_SERVICE = 'a service that keeps the microphone or a call: VoiceCallService alone, once';
function callServices(code) {
  const tags = [...code.matchAll(/<service\b[^>]*>/g)].filter(([tag]) => /\bforegroundServiceType\s*=\s*"[^"]*\b(?:microphone|phoneCall)\b/.test(tag));
  return tags.filter(([tag], i) => i > 0 || !/\bandroid:name\s*=\s*"(?:\.|chat\.dilla\.app\.)VoiceCallService"/.test(tag)).map((m) => m.index);
}
/** What a setting of an app holds that it may not: [{ line, what }]. `name`: of its file. */
export function checkSettings(source, name) {
  const kind = /\.(kts|gradle|swift|toml|plist|yml|xml)$/.exec(name)?.[1];
  const blank = (text) => text.replace(/[^\n]/g, ' ');
  // A text in quotes stays: an address has two strokes in it as a comment has.
  const code = ['plist', 'xml'].includes(kind) ? source.replace(/<!--[^]*?-->/g, blank)
    : ['toml', 'yml'].includes(kind) ? source.replace(/("[^"\n]*"|'[^'\n]*')|(?<!\S)#[^\n]*/g, (all, text) => text ?? blank(all))
      : source.replace(/("(?:\\.|[^"\\\n])*"|'(?:\\.|[^'\\\n])*')|\/\/[^\n]*|\/\*[^]*?\*\//g, (all, text) => text ?? blank(all));
  const at = (index, what) => ({ line: source.slice(0, index).split('\n').length, what });
  const hijacked = kind === 'xml' ? [...joinable(code).map((index) => at(index, HIJACKED)), ...callServices(code).map((index) => at(index, CALL_SERVICE))] : [];
  const path = name.replaceAll('\\', '/');
  if (GOES_ON[kind] && CALLS_IN_BACKGROUND.test(path)) return hijacked;
  // The app that ships may keep a call going out of sight; the test host, and every other target of the project, may not.
  const target = kind === 'yml' && APP_PROJECT.test(path) ? dillaTarget(code) : null;
  const scanned = target ? code.slice(0, target[0]) + code.slice(target[0], target[1]).replace(/[^\n]/g, ' ') + code.slice(target[1]) : code;
  if (GOES_ON[kind]) return [...[...scanned.matchAll(GOES_ON[kind])].map((m) => at(m.index, 'a sound or a call that goes on in the background')), ...hijacked];
  return [...code.matchAll(ARTIFACTS)].map((m) => at(m.index, TELLS));
}
/** Before a string that is a name for the code, not a text. */
const NAMES = /(?:\b(?:testTag|layoutId|SemanticsPropertyKey(?:<\w+>)?|ContentType)\(\s*(?:\w+\s*=\s*)?|\b(?:key|contentType|layoutId)\s*=\s*(?:\{\s*)?|\.(?:accessibilityIdentifier|id|named)\(\s*|\.(?:matchedGeometryEffect\(\s*id|coordinateSpace\(\s*name):\s*|\b(?:Font\.custom|UIFont)\(\s*(?:name:\s*)?|(?<![\w.])error\(\s*)$/;
const ANIMATIONS = /^(?:animate\w*|Animated\w*|Crossfade|\w*Transition)$/;
/** Whether the string at `at` names something for the code. A `label` does so only in an animation; a field's label is a text. */
function isName(code, at) {
  const before = code.slice(0, at);
  if (NAMES.test(before)) return true;
  if (!/\blabel\s*=\s*$/.test(before)) return false;
  let open = at - 1;
  for (let depth = 0; open >= 0 && !(code[open] === '(' && depth === 0); open -= 1) depth += ')}]'.includes(code[open]) ? 1 : '({['.includes(code[open]) ? -1 : 0;
  return ANIMATIONS.test(/(\w*)$/.exec(code.slice(0, Math.max(open, 0)))[1]);
}
/** A string's text with its escapes read: `\u00A0` is a sign, not four digits. */
const unescaped = (text) => text.replace(/\\u\{?([0-9A-Fa-f]{1,8})\}?/g, (whole, code) => (parseInt(code, 16) <= 0x10FFFF ? String.fromCodePoint(parseInt(code, 16)) : whole)).replace(/\\[nrt]/g, '');

/** What a source holds that it may not: [{ line, what }]. */
export function check(source, language, { rules = 'views', palette = false, keys = false, ownsSecure = false, diag = false, callKit = false, telecom = false, voice = false, app = false, testCode = false } = {}) {
  const { code, texts } = read(source, language);
  const found = new Map();
  const line = (at) => source.slice(0, at).split('\n').length;
  const lines = source.split('\n');
  const add = (at, what) => found.set(`${line(at)} ${what}`, { line: line(at), what });
  const views = rules === 'views';
  if (rules !== 'code') {
    const free = previews(code, language);
    for (const m of code.matchAll(/@\w+(?:[.:]\w+)*\(/g)) free.push([m.index, closing(code, m.index + m[0].length - 1)]);
    const inView = (at) => !free.some(([from, to]) => at >= from && at < to);
    if (views) for (const { at, text } of texts) if (/[\p{L}\p{N}\p{Extended_Pictographic}]/u.test(unescaped(text)) && inView(at) && !isName(code, at)) add(at, 'a text: words come from Words, icons from Icons, fonts from Fonts');
    for (const at of colours(code, language)) if (inView(at)) add(at, 'a colour: colours come from Colors');
    if (!palette) for (const m of code.matchAll(CHANGING)) if (inView(m.index)) add(m.index, "a colour that changes with contrast: it comes from the look's palette");
    if (!palette) for (const m of code.matchAll(CHANGING_LENGTHS)) if (inView(m.index)) add(m.index, 'a length that changes with contrast: it comes from the look');
    for (const at of unspokenMarks(code)) if (inView(at)) add(at, 'the mark of a camera: give it voiceCameraOn in the same call, for the screen reader');
    for (const at of tapsWithoutRole(code, language)) {
      const [own, above] = [lines[line(at) - 1], lines[line(at) - 2] ?? ''];
      const reasoned = NO_ROLE.test(own) || (NO_ROLE.test(above) && above.trimStart().startsWith('//'));
      if (inView(at) && !reasoned) add(at, /^\W*\w*LongPress/.test(code.slice(at)) ? 'a long press that a screen reader does not find: offer the same as a spoken action (T-413), and name it in a comment, `// no role: …`' : 'a tap without a role: make it a button, or say why not in a comment, `// no role: …`');
    }
    if (language === 'swift') for (const m of code.matchAll(SYSTEM_STYLES)) if (inView(m.index)) add(m.index, "a text style of the system's: styles come from Type");
    if (language === 'kt') for (const m of code.matchAll(RESOURCES)) add(m.index, 'a resource taken by hand: Words and the values have them all');
    if (views) for (const at of language === 'kt' ? kotlinLengths(code) : swiftLengths(code)) if (inView(at)) add(at, 'a length: lengths come from Sizes and Type');
  }
  if (views && language === 'kt' && !keys) for (const m of code.matchAll(/\bitems(?:Indexed)?\s*\(/g)) {
    const given = [...argumentsOf(code, m.index + m[0].length - 1)];
    if (given.length > 1) add(m.index, 'rows with a key: they come through rows(…) of Lists.kt, as a list ends the app where one key comes twice');
  }
  if (views && language === 'kt' && !keys) for (const m of code.matchAll(/\bstill\s*\.\s*once\b/g)) add(m.index, 'rows that hold still: give rows(…) the whole of it, as only that takes away what has gone');
  // One row, whose key says what it shows, stands in a loop sooner or later. A text without a value in it and a name of the code cannot come from there.
  if (views && language === 'kt' && !keys) for (const m of code.matchAll(/\bitem\s*\(/g)) {
    const key = [...argumentsOf(code, m.index + m[0].length - 1)].find(({ label }, at) => label === 'key' || (at === 0 && !label));
    const given = key && source.slice(key.from, key.to).trim();
    if (given && !/^(?:"[^"$]*"|[A-Z]\w*(?:\.[A-Z]\w*)*(?:::class)?)$/.test(given)) add(m.index, 'rows with a key: one that comes from what the row shows may come twice, so it goes through rows(…) of Lists.kt');
  }
  // Diag's own log, where a debug build alone reaches it, as fixed at build time, and with the code's name as all it says: Kotlin
  // `if (BuildConfig.DEBUG) Log.d("dilla", code.name)` as one statement, Swift `code.rawValue` alone inside `#if DEBUG`.
  const debugOnly = language === 'kt'
    ? (at) => /\bif\s*\(\s*BuildConfig\.DEBUG\s*\)\s*$/.test(code.slice(0, at)) && /^Log\.d\(\s*"dilla"\s*,\s*code\.name\s*\)/.test(source.slice(at))
    : (at) => [...code.matchAll(/#if\s+DEBUG\b[^]*?#endif/g)].some((m) => at > m.index && at < m.index + m[0].length) && /^Logger\(subsystem:\s*"chat\.dilla",\s*category:\s*"diag"\)\.debug\("\\\(code\.rawValue, privacy: \.public\)"\)/.test(source.slice(at));
  for (const m of code.matchAll(LOGS[language])) {
    if (diag && (debugOnly(m.index) || /^\s*import\s/.test(lines[line(m.index) - 1]))) continue;
    add(m.index, diag ? 'a log call outside the debug build, or saying more than the code: Diag logs `code.name` under `if (BuildConfig.DEBUG)` (Kotlin), `code.rawValue` inside `#if DEBUG` (Swift)' : 'a log call: the shell logs nothing, but through Diag with a DiagCode');
  }
  if (diag) {
    // Nothing a running app could turn the log on with: no state, no switch, no debuggable flag read at run time.
    for (const m of code.matchAll(language === 'kt' ? /\b(?:var|lateinit)\b|\bFLAG_DEBUGGABLE\b|\bisDebuggable\b/g : /\bvar\b|\bstatic\s+let\b/g)) add(m.index, 'state in Diag: its log is fixed when the app is built, not switched at run time');
    // What Diag takes: a DiagCode alone, an enum with no value of its own.
    const params = language === 'kt' ? /\bfun\s+\w+\s*\(([^)]*)\)/g : /\bfunc\s+\w+\s*\(([^)]*)\)/g;
    for (const m of code.matchAll(params)) {
      const given = m[1].split(',').map((p) => p.trim()).filter(Boolean);
      if (given.some((p) => !(language === 'kt' ? /^\w+\s*:\s*DiagCode$/ : /^(?:_\s+)?\w+\s*:\s*DiagCode$/).test(p))) add(m.index, 'Diag takes a DiagCode, never a text, a name or an id');
    }
    const enumStart = language === 'kt' ? /\benum\s+class\s+DiagCode\b\s*(\()?/ : /\benum\s+DiagCode\b/;
    const e = enumStart.exec(code);
    if (!e) add(0, 'Diag without its DiagCode enum');
    else if (e[1] || (language === 'swift' && /\bcase\s+\w+\s*\(/.test(code.slice(e.index, closing(code, code.indexOf('{', e.index)))))) add(e.index, 'a DiagCode that holds a value: codes only');
  }
  // Diag has no switch, and nothing calls one.
  for (const m of code.matchAll(/\bDiag\s*\.\s*(?!note\b)\w+\s*\(/g)) add(m.index, 'Diag has nothing but note(code): its log is fixed when the app is built');
  // A call of Diag names a code and nothing else.
  for (const m of code.matchAll(/\bDiag\s*\.\s*note\s*\(/g)) {
    const to = closing(code, m.index + m[0].length - 1);
    const given = source.slice(m.index + m[0].length, to - 1).trim();
    if (!(language === 'kt' ? /^DiagCode\.\w+$/ : /^(?:DiagCode)?\.\w+$/).test(given)) add(m.index, 'Diag.note takes a DiagCode case, nothing else');
  }
  // The seams of VoiceCallService.kt that a test on a phone takes: the app gives them nothing, or a call could start without its service.
  if (language === 'kt' && !testCode) for (const m of code.matchAll(/\b(?:beforeAddCall|startService)\s*=(?!=)/g)) add(m.index, "the call's test hook is given by tests alone");
  for (const m of code.matchAll(NETWORK[language])) add(m.index, 'the network: the shell calls nothing');
  for (const m of code.matchAll(KEEPS_OR_TELLS[language])) add(m.index, TELLS);
  for (const m of code.matchAll(LOCK_SCREEN[language])) if (!(callKit && m[0].startsWith('CX')) && !(telecom && TELECOM_MAY.test(m[0]))) add(m.index, LOCKED);
  // Read in the source, as the name is in a text; a comment says nothing (the code there is blank).
  if (language === 'kt') for (const m of source.matchAll(ANDROID_BY_NAME)) if (code.startsWith(m[0].slice(0, 5), m.index)) add(m.index, LOCKED);
  if (telecom) {
    for (const m of code.matchAll(TELECOM_ONLY)) add(m.index, TELECOM_SAYS);
    if (!/\.setVisibility\(NotificationCompat\.VISIBILITY_PRIVATE\)/.test(code) || !/\.setPublicVersion\(public\)/.test(code)) add(0, TELECOM_SAYS);
    if ([...code.matchAll(/\bCallAttributesCompat\s*\(/g)].length !== 1) add(0, TELECOM_SAYS);
  }
  if (callKit) {
    const allowed = THE_NAME.exec(code);
    for (const m of code.matchAll(CALLKIT_ONLY)) if (!(allowed && m.index >= allowed.index && m.index < allowed.index + allowed[0].length)) add(m.index, CALLKIT_SAYS);
    for (const m of code.matchAll(CALLKIT_MORE)) add(m.index, CALLKIT_SAYS);
    if (!/\bincludesCallsInRecents\s*=\s*false\b/.test(code)) add(0, CALLKIT_SAYS);
    const configurations = [...code.matchAll(/\bCXProviderConfiguration\s*\(/g)];
    if (configurations.length === 0) add(0, CALLKIT_SAYS);
    for (const m of configurations.slice(1)) add(m.index, CALLKIT_SAYS);
  } else if (language === 'swift') for (const m of code.matchAll(CALLKIT_SHOWS)) add(m.index, 'what CallKit shows: only CallKitSystem.swift tells it, and only the one generic name');
  if (app) for (const m of code.matchAll(BY_NAME)) if (!(callKit && m[0].startsWith('import'))) add(m.index, 'the app reaches CallKit from CallKitSystem.swift alone, and nothing by its name (setValue, value(forKey:), NS…FromString, perform(selector))');
  if (voice) for (const m of code.matchAll(/\bimport\s+SwiftUI\b|:\s*(?:some\s+)?View\b/g)) add(m.index, 'the voice call draws nothing: its screens are the room\'s');
  // Two owners of one flag lift it under each other: a secret page would be left open to captures when a share is left.
  if (language === 'kt' && !ownsSecure) for (const m of code.matchAll(/\b(?:FLAG_SECURE|securePolicy|SecureFlagPolicy|setSecure|setRecentsScreenshotEnabled)\b|\b(?:(?:add|set|clear)Flags\s*\([^)]*|attributes\b[^\n]*)(?<![\w.])(?:0x0*2000|8192)(?![\w.])/gi)) add(m.index, "the window's cover by hand: FLAG_SECURE and the recents picture go through SecureWindow, its one owner");
  return [...found.values()].sort((a, b) => a.line - b.line);
}

/**
 * What only the walk's tests may ask of the iPhone app: the stand-in, the fixtures, the switches that make a phone new or invented,
 * and the one that runs the voice factory check.
 */
const ASKED_BY_TESTS = /\b(?:StandInEngine|ScreenFixtures|StandIn)\b|"-(?:standIn|asNew|voiceFactoryCheck)"/g;
/**
 * The iPhone app that ships holds nothing that a test asks for: [{ line, what }]. `project`: App/project.yml; `sources`: { name: text }
 * of App/Dilla. The test host (App/TestHost) has it, and the app's code reaches it only inside `#if TEST_HOST`.
 */
export function checkShipping(project, sources) {
  const found = [];
  const start = project.search(/^ {2}Dilla:\s*$/m);
  if (start < 0) return [{ name: 'clients/ios/App/project.yml', line: 1, what: 'no target Dilla' }];
  const rest = project.slice(start + 1);
  const end = rest.search(/^ {2}\S[^\n]*:\s*$/m);
  const block = project.slice(start, end < 0 ? project.length : start + 1 + end).replace(/#[^\n]*/g, (comment) => comment.replace(/[^\n]/g, ' '));
  const lineAt = (text, index) => text.slice(0, index).split('\n').length;
  for (const m of block.matchAll(/\b(?:StandInEngine|ScreenFixtures|TestHost)\b/g)) found.push({ name: 'clients/ios/App/project.yml', line: lineAt(project, start + m.index), what: `the app that ships takes ${m[0]}: only TestHost may` });
  for (const [name, text] of Object.entries(sources)) {
    const { code } = read(text, 'swift');
    // Inside #if TEST_HOST … #endif the test host's own build reads it, and no other.
    const outside = code.replace(/#if\s+TEST_HOST\b[^]*?#endif/g, (inner) => inner.replace(/[^\n]/g, ' '));
    for (const m of outside.matchAll(/\bTestHost\b/g)) found.push({ name, line: lineAt(text, m.index), what: 'the test host is reached outside #if TEST_HOST' });
    const plain = text.replace(/#if\s+TEST_HOST\b[^]*?#endif/g, (inner) => inner.replace(/[^\n]/g, ' ')).replace(/\/\/[^\n]*/g, (c) => c.replace(/[^\n]/g, ' '));
    for (const m of plain.matchAll(ASKED_BY_TESTS)) found.push({ name, line: lineAt(text, m.index), what: `the app that ships holds ${m[0]}: it belongs in App/TestHost` });
  }
  return found;
}

/** Of these files in git, those that only a tool makes, for one person or one Mac. */
const MADE = /(?:^|\/)xcuserdata\/|\.xcuserstate$|^clients\/ios\/Gallery\/Gallery\.xcodeproj\/|^clients\/ios\/Gallery\/App\/Info\.plist$|(?:^|\/)\.swiftpm\//;
export const madeByATool = (tracked) => tracked.filter((path) => MADE.test(path));

/** The files below a folder whose name fits `which`, without what a build leaves there (build, .build, .gradle). */
const sourcesOf = (folder, which) => readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
  const path = join(folder, entry.name);
  if (entry.isDirectory()) return entry.name === 'build' || entry.name.startsWith('.') ? [] : sourcesOf(path, which);
  return entry.isFile() && which.test(entry.name) ? [path] : [];
}).sort();

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const given = process.argv.slice(2).map((folder) => resolve(folder));
  let files = 0, wrong = 0;
  for (const folder of given.length > 0 ? given : ['clients/android', 'clients/ios'].map((each) => join(ROOT, each))) {
    const paths = existsSync(folder) && statSync(folder).isDirectory() ? sourcesOf(folder, /\.(kt|java|swift)$/) : [];
    if (paths.length === 0) {
      console.error(`no Kotlin or Swift source in ${relative(ROOT, folder) || folder}`);
      process.exit(2);
    }
    for (const path of sourcesOf(folder, /(?:\.gradle|\.gradle\.kts|\.versions\.toml|\.plist|^project\.yml|^Package\.swift|^AndroidManifest\.xml)$/)) for (const { line, what } of checkSettings(readFileSync(path, 'utf8'), path)) {
      wrong += 1;
      console.error(`${relative(process.cwd(), path)}:${line}: ${what}`);
    }
    const named = (path) => relative(ROOT, path).replaceAll('\\', '/');
    for (const path of paths.filter((each) => !GENERATED.has(named(each)))) {
      files += 1;
      for (const { line, what } of check(readFileSync(path, 'utf8'), path.endsWith('.swift') ? 'swift' : 'kt', { rules: given.length > 0 ? 'views' : rulesOf(named(path)), palette: buildsPalette(named(path)), ownsSecure: /\/design\/(?:SecureWindow|WatchCover)\.kt$|\/src\/test\//.test(named(path)), keys: keysRows(named(path)), diag: DIAG.has(named(path)), callKit: named(path) === CALLKIT, telecom: named(path) === TELECOM, voice: named(path).startsWith('clients/ios/App/Dilla/Voice/'), testCode: /\/src\/(?:test|androidTest\w*)\//.test(named(path)), app: named(path).startsWith('clients/ios/App/') })) {
        wrong += 1;
        console.error(`${relative(process.cwd(), path)}:${line}: ${what}`);
      }
    }
  }
  if (given.length === 0) {
    const app = join(ROOT, 'clients/ios/App');
    const sources = Object.fromEntries(sourcesOf(join(app, 'Dilla'), /\.swift$/).map((path) => [relative(ROOT, path), readFileSync(path, 'utf8')]));
    const callKit = join(ROOT, CALLKIT);
    if (!existsSync(callKit) || !isPinnedCallKit(readFileSync(callKit, 'utf8'))) {
      wrong += 1;
      console.error(`${CALLKIT}:1: not the reviewed text: a change of it updates CALLKIT_PIN in scripts/check-phone-sources.mjs in the same commit`);
    }
    const telecom = join(ROOT, TELECOM);
    if (!existsSync(telecom) || !isPinnedTelecom(readFileSync(telecom, 'utf8'))) {
      wrong += 1;
      console.error(`${TELECOM}:1: not the reviewed text: a change of it updates TELECOM_PIN in scripts/check-phone-sources.mjs in the same commit`);
    }
    for (const { name, line, what } of checkShipping(readFileSync(join(app, 'project.yml'), 'utf8'), sources)) {
      wrong += 1;
      console.error(`${name}:${line}: ${what}`);
    }
  }
  for (const path of madeByATool(execFileSync('git', ['ls-files', '--', 'clients/android', 'clients/ios'], { cwd: ROOT, encoding: 'utf8' }).split('\n'))) {
    wrong += 1;
    console.error(`${path}: made by a tool for one person or one Mac, not for git (git rm --cached)`);
  }
  console.log(`checked ${files} phone sources, ${wrong} findings`);
  if (wrong > 0) process.exit(1);
}
