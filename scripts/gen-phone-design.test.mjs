import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, matchesGlob, resolve } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { ANDROID_RES, FONTS, IOS_RESOURCES, buildCast, buildCatalogue, buildIcons, buildValues, buildWords, camel, generate, palette, readSources, shapePath, wordsCatalogue, wordsXml } from './gen-phone-design.mjs';

const ROOT = resolve(fileURLToPath(new URL('..', import.meta.url)));
const CANVAS = join(ROOT, 'docs', 'design', 'mobile-handoff', 'return-2026-12-25', 'canvas');
/** The third answers are a design of their own, with one board to a file. */
const CANVAS_3 = join(ROOT, 'docs', 'design', 'mobile-handoff', 'return-2026-12-29-3', 'canvas');
const CANVAS_5 = join(ROOT, 'docs', 'design', 'mobile-handoff', 'return-2026-12-30-5', 'canvas');
const board = (name) => readFileSync(join(name.startsWith('Open3-') ? CANVAS_3 : name.startsWith('R5-') ? CANVAS_5 : CANVAS, `${name}.dc.html`), 'utf8');
const DRAWN = JSON.parse(readFileSync(join(ROOT, 'scripts', 'testdata', 'phone-drawn-texts.json'), 'utf8'));
const sources = await readSources();
const files = await generate(sources);
const file = (end) => {
  const found = [...files].filter(([path]) => path.endsWith(end));
  assert.equal(found.length, 1, end);
  return found[0][1].toString();
};
const KT = { values: file('design/Values.kt'), words: file('design/Words.kt'), xml: file('values/words.xml') };
const SWIFT = { values: file('Generated/Values.swift'), words: file('Generated/Words.swift'), strings: JSON.parse(file('Words.xcstrings')).strings };

/** The names an object of Values.kt or an enum of Values.swift holds, in order. */
const names = (text, open, member) => {
  const body = text.slice(text.indexOf(`${open} {`));
  assert.ok(text.includes(`${open} {`), open);
  return [...body.slice(0, body.indexOf('\n}')).matchAll(member)].map((m) => m[1]);
};
const kotlin = (object) => names(KT.values, `object ${object}`, /^ {4}val `?(\w+)`?:/gm);
const swift = (object) => names(SWIFT.values, `public enum ${object}`, /^ {2}public static let `?(\w+)`?:/gm);

/** A small set of sources for one rule: `returned` and `desktop` are { key: text }, `overlay` is words.json. */
const words = (returned, overlay = {}, desktop = {}) => buildWords({
  returned: Object.entries(returned).map(([key, text]) => ({ key, text, longest: text })),
  desktop: new Map(Object.entries(desktop)),
  overlay: { desktop: Object.keys(desktop), own: {}, change: {}, neverOne: {}, ...overlay },
});

test('every token of the return is in both languages', () => {
  const { colors, type, sizes, motion } = sources.tokens;
  assert.deepEqual([colors.length, type.length, sizes.length, motion.length], [43, 17, 79, 28]);
  for (const [object, tokens] of Object.entries({ Colors: colors, Type: type, Sizes: sizes, Motion: motion })) {
    const wanted = tokens.map(({ token }) => camel(token));
    assert.deepEqual(kotlin(object).slice(0, wanted.length), wanted, `${object} in Kotlin`);
    assert.deepEqual(swift(object).slice(0, wanted.length), wanted, `${object} in Swift`);
    assert.deepEqual(kotlin(object), swift(object), `${object}: the same names`);
  }
  // 42 for the phone's own use, and the desktop's control edge under its own name: the sheet handle and the slider track have it.
  assert.equal(colors.filter(({ status }) => !status.includes('desktop only')).length, 42);
  assert.match(KT.values, /val controlEdge: Color = Color\(0xFF2A303A\)/);
  assert.match(KT.values, /val scrim: Color = Color\(0x99030406\)/);
  assert.match(SWIFT.values, /static let scrim: Color = Color\(\.sRGB, red: 3 \/ 255, green: 4 \/ 255, blue: 6 \/ 255, opacity: 0\.6\)/);
  for (const text of [KT.values, SWIFT.values]) assert.equal([...text.matchAll(/ let glow\w+: GlowToken = |val glow\w+: GlowToken = /g)].length, 2);
  assert.match(KT.values, /val micro: TypeToken = TypeToken\(size = 11f, line = 14f, weight = 600, tracking = 0\.1f, largestSize = 16f, largestLine = 20f, family = TypeFamily\.Mono, capitals = true\)/);
  assert.match(SWIFT.values, /static let serverName: TypeToken = TypeToken\(size: 32, line: 36, weight: 400, tracking: 0, largestSize: 44, largestLine: 48, family: \.serifItalic, capitals: false\)/);
  assert.match(KT.values, /val sheetUp: MotionToken = MotionToken\(ms = 280, reducedMs = 120\)/);
  assert.match(KT.values, /val curve: CurveToken = CurveToken\(x1 = 0\.16f, y1 = 1f, x2 = 0\.3f, y2 = 1f\)/);
});

test('a name that is a word of the language is quoted there', () => {
  assert.match(KT.values, /val `interface`: TypeToken/);
  assert.match(SWIFT.values, /static let interface: TypeToken/);
  // `where` is a parameter's name, and a word of Swift.
  assert.match(SWIFT.words, /static func gCallingNameLeavesWhere\(name: String, where: String\) -> String \{ Self\.text\("g\.calling_name_leaves_where", name, `where`\) \}/);
  // A value may have the name of the function that looks the word up.
  assert.match(SWIFT.words, /static func s413ReplyToNameText\(name: String, text: String\) -> String \{ Self\.text\("4_13\.reply_to_name_text", name, text\) \}/);
});

test('a token without a unit in px is not a length', () => {
  assert.match(KT.values, /val tabs: Dp = 56\.dp/);
  assert.match(SWIFT.values, /static let tabs: CGFloat = 56/);
  // The two platforms differ in the finger's size.
  assert.match(KT.values, /val touchTarget: Dp = 48\.dp/);
  assert.match(SWIFT.values, /static let touchTarget: CGFloat = 44/);
  const plain = sources.tokens.sizes.filter(({ unit }) => !unit.startsWith('px'));
  assert.equal(plain.length, 9);
  for (const { token, android, iphone } of plain) {
    assert.match(KT.values, new RegExp(`val ${camel(token)}: Int = ${android}\\n`));
    assert.match(SWIFT.values, new RegExp(`static let ${camel(token)}: Int = ${iphone}\\n`));
  }
  // Our own values keep the same rule: how strong a shadow is comes in per cent.
  assert.match(KT.values, /val shadowSheetOpacity: Int = 55\n/);
  assert.match(KT.values, /val shadowSheetY: Dp = \(-20\)\.dp\n/);
  assert.throws(() => buildValues({ ...sources.tokens, sizes: [{ token: 'a', iphone: 1, android: 1, unit: 'em' }] }), /a: .*unit em/);
});

test('our own values say where they were read', () => {
  const { firstEmoji, ...groups } = sources.values;
  for (const [token, { from }] of [...Object.values(groups).flatMap(Object.entries), ['firstEmoji', firstEmoji]]) assert.ok(board(from), `${token}: ${from}`);
  // What the sign-in screens measure, as their artboards draw it.
  for (const [name, length] of Object.entries({ brandTile: 24, startTitleTop: 28, startCaretWidth: 16, startCaretHeight: 32, cardPadding: 16, choiceCardPadding: 14, skeletonRow: 56 })) {
    assert.match(KT.values, new RegExp(`val ${name}: Dp = ${length}\\.dp\n`));
    assert.match(SWIFT.values, new RegExp(`static let ${name}: CGFloat = ${length}\n`));
  }
  // Whole screens drawn with another header: the comparison is with the artboards.
  for (const [name, height] of Object.entries({ header: 52, headerCall: 56, headerChannel: 48 })) {
    assert.match(KT.values, new RegExp(`val ${name}: Dp = ${height}\\.dp\n`));
    assert.match(SWIFT.values, new RegExp(`static let ${name}: CGFloat = ${height}\n`));
  }
  assert.throws(() => buildValues(sources.tokens, { sizes: { tabs: { ios: 1, android: 1, from: 'V-2-space' } } }), /two tokens make the name tabs/);
  assert.throws(() => buildValues(sources.tokens, { sizes: { 'some-gap': { ios: 1, android: 1 } } }), /some-gap: .*from/);
  assert.throws(() => buildValues(sources.tokens, { colors: { 'some-ink': { value: '#FFFFFF' } } }), /some-ink: .*from/);
  // The colours the component boards draw and the return's tokens leave out.
  assert.match(KT.values, /val avatarInitials: Color = Color\(0xFFFFFFFF\)/);
  assert.match(KT.values, /val knob: Color = Color\(0xFFF2F4F7\)/);
  assert.match(SWIFT.values, /static let knob: Color = Color\(\.sRGB, red: 242 \/ 255, green: 244 \/ 255, blue: 247 \/ 255, opacity: 1\)/);
  // A chip on a picture with more contrast: T-414 gives it in words, and no artboard draws it.
  assert.match(KT.values, /val icChipOnPicture: Color = Color\(0xFF000000\)/);
  assert.match(KT.values, /val icChipOnPictureOutline: Color = Color\(0xFFFFFFFF\)/);
  // What else T-414 changes is a length. The ring grows, and an off button has a dashed line. The chip's dash is another: as a browser draws `1px dashed`, the design has no length.
  for (const [name, length] of Object.entries({ icSpeakingRing: 3, icSelectedEdge: 3, icFieldBorder: 2, icMentionUnderline: 2, icOffButtonLine: 1, icOffButtonDash: 4, icOffButtonGap: 3, dash: 3, dashGap: 2 })) {
    assert.match(KT.values, new RegExp(`val ${name}: Dp = ${length}\\.dp\n`));
    assert.match(SWIFT.values, new RegExp(`static let ${name}: CGFloat = ${length}\n`));
  }
  // LIVE, CAM and BOT have one style of their own.
  assert.match(KT.values, /val mark: TypeToken = TypeToken\(size = 11f, line = 14f, weight = 700, tracking = 0\.06f, largestSize = 16f, largestLine = 20f, family = TypeFamily\.Mono, capitals = true\)/);
  assert.match(SWIFT.values, /static let mark: TypeToken = TypeToken\(size: 11, line: 14, weight: 700, tracking: 0\.06, largestSize: 16, largestLine: 20, family: \.mono, capitals: true\)/);
  // What a unit says beside px is kept.
  assert.match(KT.values, /\/\*\* Square \(butt\) ends\. \*\/\n {4}val icOffButtonDash/);
  // A ring is as thick as it is drawn, not as far as its shadow reaches; and a small drawing has a large touch area.
  for (const ring of ['speakingRing', 'serverTileRing']) assert.match(KT.values, new RegExp(`val ${ring}: Dp = 2\\.dp\n`));
  for (const small of ['searchButton', 'callBarDisc', 'stageButton']) assert.match(KT.values, new RegExp(`touch area[^\n]*\\*/\n    val ${small}: Dp = 4[46]\\.dp`));
});

test('two keys that make one name are refused', () => {
  assert.throws(() => words({ 'a.save_it': 'Save it', 'a_save.it': 'Save it' }), /a\.save_it and a_save\.it: two keys make the name aSaveIt/);
  assert.throws(() => words({ 'a.save_it': 'Save it' }, {}, { 'a.saveIt': 'save it' }), /aSaveIt/);
});

test('a change of a key that does not exist is refused', () => {
  assert.throws(() => words({ 'a.b': 'x' }, { change: { 'a.c': { drop: true, why: 'a note' } } }), /a\.c: no such key/);
  assert.throws(() => words({}, { desktop: ['no.such.key'] }), /no\.such\.key: .*desktop/);
});

test('a change without a reason is refused', () => {
  assert.throws(() => words({ 'a.b': 'x' }, { change: { 'a.b': { drop: true } } }), /a\.b: .*why/);
  assert.throws(() => words({ 'a.b': '{n} of 4' }, { neverOne: { 'a.b': '' } }), /a\.b: .*reason/);
});

test('a change may split, drop, reword, or leave out a platform', () => {
  const change = {
    'a.on_off': { split: { 'a.on': 'On', 'a.off': 'Off' }, why: 'two words' },
    'a.on': { android: 'Yes', why: 'a split word may be changed again' },
    'a.note': { drop: true, why: 'a note' },
    'a.phone': { android: null, why: 'about the iPhone' },
    'a.name': { text: '{name} speaking', why: 'a name of the cast' },
  };
  const made = words({ 'a.on_off': 'On · Off', 'a.note': '(note)', 'a.phone': 'iPhone', 'a.name': 'Mira speaking' }, { change });
  assert.deepEqual(made.map(({ key, android, ios }) => [key, android?.text ?? null, ios?.text ?? null]), [
    ['a.name', '{name} speaking', '{name} speaking'], ['a.off', 'Off', 'Off'], ['a.on', 'Yes', 'On'], ['a.phone', null, 'iPhone'],
  ]);
  assert.throws(() => words({ 'a.b': 'x' }, { change: { 'a.b': { txet: 'y', why: 'a typing mistake' } } }), /a\.b: .*txet/);
  assert.throws(() => words({ 'a.b': '{name}' }, { change: { 'a.b': { android: '{host}', why: 'another value' } } }), /a\.b: .*placeholders/);
});

test('a word of our own is in both languages, and takes the place of no other', () => {
  assert.match(KT.xml, /<string name="a1_start_your_people">Your people\.<\/string>/);
  assert.match(KT.words, /fun a1StartYourPeople\(\): String =\n? *stringResource\(R\.string\.a1_start_your_people\)/);
  assert.match(SWIFT.words, /static func a1StartYourPeople\(\) -> String \{ Self\.text\("a1_start\.your_people"\) \}/);
  assert.equal(SWIFT.strings['a1_start.your_people'].localizations.en.stringUnit.value, 'Your people.');
  // Each is drawn where it says, but for a twin that only Android has, two halves of one sentence, and the words that are only said or stand where no board draws them.
  // callsystem.dilla_voice: the name CallKit and Telecom show for every call; the system draws it, no board does.
  const elsewhere = new Set(['callsystem.dilla_voice', 'call.header_pill', 'notices.mic_only_in_calls', 'm_settings.files_may_not_come_back', 'm_settings.backup_holds_them', 'm_settings.backup_saves_them', 'm_settings.no_backup_holds_them', 'd5.saved_to_your_photos', 'd5.this_could_not_be_saved', 'd2.add_reaction', 'd2.remove_reaction', 'd6.message_cannot_be_shown_here', 'f.the_newest_n_threads_are_shown', 'e.throw_change_away', 'e.the_message_stays_as_it_was', 'e.throw_away', 'e.keep_writing', 'e.n_to_pick_from', 'e.change_not_saved', 'e.change_not_saved_code', 'g1.something_this_app_cannot_show', 'e.file_is_larger_than', 'g5.this_search_text_is_too', 'g5.the_newest_n_are_shown', 'g1.n_pictures', 'g4.replied_to_you', 'g4.mentioned_everyone', 'g4.wrote_to_you', 'g4.no_longer_see_that_channel', 'g4.loading_activity', 'g1.n_picked', 'a4_restore.n_conversations_to_go', 'g1.no_answer_yet', 'g1.cannot_receive', 'g1.one_cannot_receive', 'g1.too_many', 'a3.other_instance_forget', 'g1.loading_conversations', 'a2.your_fingerprint_your_face_or', 'a3_step_4.your_fingerprint_your_face_or', 'c2.server_is_set_to_all', 'c2.server_is_set_to_nothing', '4_13.category_expanded', '4_13.category_collapsed', 'd4.n_more', 'd2.original_from_blocked', '4_13.member_actions', 'j3_home_during.name_s_camera_live_room', 'a3.no_account_was_made', 'a3.no_account_start_over', 'a3.account_is_unknown', 'a3.earlier_entry_is_over', 'a3.earlier_codes_are_over', 'a2.code_may_be_used', 'b1.phone_may_be_added', 'a3.forget_sign_up', 'a3.forget_sign_up_text', 'a3.forget_made_sign_up_text', 'a3.account_is_not_finished', 'a3.details_not_accepted', 'a3.name_is_taken', 'c2.no_answer_yet', 'c3.what_this_phone_holds', 'c3.key_was_not_deleted', 'c3.removal_is_not_finished', 'a3.keep']);
  const plain = (text) => tidy(text).toLowerCase();
  for (const [key, { text, one, where }] of Object.entries(sources.overlay.own)) {
    const html = board(where);
    // With the markup, for attributes and scripts; and without, for a text drawn in several pieces.
    const drawn = [html, html.replace(/<[^>]*>/g, ''), html.replace(/<[^>]*>/g, ' ')].map(plain).join('\n');
    const isDrawn = [text, one].filter(Boolean).some((form) => new RegExp(plain(form).split(/\{\w+\}/).map((part) => part.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')).join('.{1,60}?')).test(drawn));
    assert.equal(isDrawn, !elsewhere.has(key), `${key}: “${text}” on ${where}`);
  }

  const own = (word) => ({ own: { 'a.own': { text: 'Hello', where: 'Start', ...word } } });
  assert.deepEqual(words({ 'a.b': 'x' }, own({ text: '{n} files', one: '{n} file' })).map(({ key, android, ios }) => [key, android, ios]), [
    ['a.b', { text: 'x' }, { text: 'x' }], ['a.own', { text: '{n} files', one: '{n} file' }, { text: '{n} files', one: '{n} file' }],
  ]);
  const phone = words({}, own({ platforms: ['ios'] }))[0];
  assert.deepEqual([phone.android, phone.ios], [null, { text: 'Hello' }]);

  assert.throws(() => words({ 'a.own': 'x' }, own({})), /a\.own: .*the return/);
  // Also a key of the desktop's that the phone does not use.
  assert.throws(() => words({}, { desktop: [], ...own({}) }, { 'a.own': 'x' }), /a\.own: .*desktop/);
  assert.throws(() => words({ 'a_own': 'x' }, own({})), /two keys make the name aOwn/);
  // Nor a text the desktop has under another key.
  assert.throws(() => words({}, { desktop: [], ...own({}) }, { 'b.hello': 'Hello' }), /a\.own: .*b\.hello/);
  // A counted text is the desktop's only with its singular too.
  const files = own({ text: '{n} files', one: '{n} file' });
  assert.equal(words({}, { desktop: [], ...files }, { 'b.files': '{n} files' }).length, 1);
  assert.throws(() => words({}, { desktop: [], ...files }, { 'b.files': '{n} files', 'b.filesOne': '{n} file' }), /a\.own: .*b\.files/);
  assert.throws(() => words({}, own({ text: '{n} files' })), /a\.own: .*one/);
  assert.throws(() => words({}, own({ where: '' })), /a\.own: .*where/);
  assert.throws(() => words({}, own({ platforms: ['web'] })), /a\.own: .*platforms/);
  assert.throws(() => words({}, own({ txet: 'x' })), /a\.own: .*txet/);
});

test('the phones say the desktop\'s text, not the browser\'s', () => {
  assert.equal(SWIFT.strings['enrol.expired'].localizations.en.stringUnit.value, 'Adding this device took longer than 5 minutes, so the sign-in ran out. Sign in again.');
  // Whether a category is open: the desktop tells the system, and has no words of its own.
  assert.match(KT.xml, /<string name="s4_13_category_expanded">expanded<\/string>\s*/);
  assert.match(KT.xml, /<string name="s4_13_category_collapsed">collapsed<\/string>\s*/);
});

test('placeholders keep their order and their names in both languages', () => {
  assert.match(KT.words, /fun mDeleteDeleteHandle\(handle: String\): String =\n? *stringResource\(R\.string\.m_delete_delete_handle, handle\)/);
  assert.match(SWIFT.words, /static func mDeleteDeleteHandle\(handle: String\) -> String/);
  assert.match(KT.words, /fun voiceRoomNameLeftRoomSoThe\(name: String, room: String\): String/);
  assert.match(SWIFT.words, /static func voiceRoomNameLeftRoomSoThe\(name: String, room: String\) -> String/);
  assert.match(KT.xml, /<string name="voice_room_name_left_room_so_the">%1\$s left %2\$s, so the share has ended\.<\/string>/);
  assert.equal(SWIFT.strings['voice_room.name_left_room_so_the'].localizations.en.stringUnit.value, '%1$@ left %2$@, so the share has ended.');
  // A value used twice is one argument, and a key that starts with a digit has an `s` in front.
  const twice = words({ 'a.twice': '{name} is gone. {name} is not told.' })[0];
  assert.deepEqual(twice.params, [{ name: 'name', type: 'text' }]);
  assert.equal(words({ '4_1.checking_with': 'x' })[0].name, 's41CheckingWith');
});

test('a counted word has a singular', () => {
  for (const { key, android, ios } of buildWords(sources)) {
    for (const [platform, word] of Object.entries({ android, ios })) {
      if (word === null || !/\{(n|count)\}/.test(word.text)) continue;
      assert.ok(word.one !== undefined || sources.overlay.neverOne[key], `${key} (${platform}): “${word.text}” for 1?`);
    }
  }
  for (const [key, why] of Object.entries(sources.overlay.neverOne)) assert.ok(why.length > 10, key);
  assert.throws(() => words({ 'a.n': '{n} mentions' }), /a\.n: .*one/);
  assert.throws(() => words({ 'a.n': 'STEP {n}' }, { neverOne: { 'a.n': 'a number, not a count', 'a.b': 'no such key at all' } }), /neverOne: a\.b/);

  assert.match(KT.xml, /<plurals name="c1_c3_server_n_mentions">\s*<item quantity="one">%1\$,d mention<\/item>\s*<item quantity="other">%1\$,d mentions<\/item>/);
  assert.match(KT.words, /fun c1C3ServerNMentions\(n: Int\): String =\n? *pluralStringResource\(R\.plurals\.c1_c3_server_n_mentions, n, n\)/);
  assert.deepEqual(SWIFT.strings['c1_home.server_switch_server_n_mentions'].localizations.en, {
    stringUnit: { state: 'translated', value: '%1$@. Switch server. %#@n@ in other servers' },
    substitutions: { n: { argNum: 2, formatSpecifier: 'lld', variations: { plural: {
      one: { stringUnit: { state: 'translated', value: '%arg mention' } }, other: { stringUnit: { state: 'translated', value: '%arg mentions' } } } } } },
  });
  // The desktop holds a singular as a key of its own beside the plural; and what is counted need not be called n.
  const replies = words({}, { desktop: ['t.other'] }, { 't.other': '{count} replies', 't.one': '1 reply' })[0];
  assert.deepEqual([replies.count, replies.android.one], ['count', '{count} reply']);
  const talks = words({ 'a.b': '{online} online · {conversations} conversations' }, { change: { 'a.b': { one: '{online} online · {conversations} conversation', why: 'x' } } })[0];
  assert.equal(talks.count, 'conversations');
});

test("Android's file survives quotes, percent signs and ampersands", () => {
  const xml = wordsXml(words({ 'a.a': "don't", 'a.b': '100 %', 'a.c': 'A & B <c>', 'a.d': '@name', 'a.e': '? what', 'a.f': '"so"', 'a.g': '100 % of {name}', 'a.h': 'a\\b', 'a.i': ' two  gaps ' }));
  assert.deepEqual([...xml.matchAll(/<string name="(\w+)"[^>]*>(.*?)<\/string>/g)].map(([, name, value]) => [name, value]), [
    ['a_a', "don\\'t"], ['a_b', '100 %'], ['a_c', 'A &amp; B &lt;c&gt;'], ['a_d', '\\@name'], ['a_e', '\\? what'], ['a_f', '\\"so\\"'],
    ['a_g', '100 %% of %1$s'], ['a_h', 'a\\\\b'], ['a_i', '\\u0020two \\u0020gaps\\u0020'],
  ]);
});

test("Apple's catalogue survives percent signs", () => {
  const { strings } = JSON.parse(wordsCatalogue(words({ 'a.a': '100 %', 'a.b': '100 % of {name}', 'a.c': '{n} files at 100 %', 'a.d': '50 % · {n} files' }, {
    change: { 'a.c': { one: '{n} file at 100 %', why: 'x' }, 'a.d': { one: '50 % · {n} file of 5 %', why: 'x' } },
  })));
  const en = (key) => strings[key].localizations.en;
  assert.equal(en('a.a').stringUnit.value, '100 %');
  assert.equal(en('a.b').stringUnit.value, '100 %% of %1$@');
  assert.equal(en('a.c').stringUnit.value, '%#@n@ at 100 %%');
  assert.equal(en('a.d').stringUnit.value, '50 %% · %#@n@');
  assert.equal(en('a.d').substitutions.n.variations.plural.one.stringUnit.value, '%arg file of 5 %%');
});

test('a text cannot end the comment it stands in, or begin another', async () => {
  const own = { 'a.odd': { text: 'one /* two */ three\nfour', where: 'Start' } };
  const odd = await generate({ ...sources, overlay: { ...sources.overlay, own: { ...sources.overlay.own, ...own } } });
  for (const [end, line] of [['design/Words.kt', /^ {4}\/\*\* one \/ \* two \* \/ three four \*\/$/m], ['Generated/Words.swift', /^ {2}\/\/\/ one \/ \* two \* \/ three four$/m]]) {
    assert.match([...odd].find(([path]) => path.endsWith(end))[1], line);
  }
});

test("a person's ground and initials follow the desktop's rule", () => {
  const vectors = JSON.parse(readFileSync(join(ROOT, 'clients', 'phone-core', 'design', 'avatars.json'), 'utf8'));
  // The desktop's rule, written once more: FNV-1a over the code points of `avatar58:<name>`.
  const ground = (name) => [...`avatar58:${name}`].reduce((h, c) => Math.imul(h ^ c.codePointAt(0), 0x01000193) >>> 0, 0x811c9dc5) % 7;
  const initials = (name) => {
    const parts = name.split(/\s+/u).filter(Boolean);
    return (parts.length > 1 ? [...parts[0]][0] + [...parts[1]][0] : [...name.trim()].slice(0, 2).join('')).toUpperCase();
  };
  for (const vector of vectors) assert.deepEqual(vector, { name: vector.name, ground: ground(vector.name), initials: initials(vector.name) });
  assert.deepEqual([...new Set(vectors.map((vector) => vector.ground))].sort(), [0, 1, 2, 3, 4, 5, 6]);
  assert.ok(vectors.some(({ name }) => /[\u{10000}-\u{10FFFF}]/u.test(name)), 'a name outside the basic plane');
  assert.ok(vectors.some(({ name }) => /[^\x00-\x7F]/.test(name) && !/[\u{10000}-\u{10FFFF}]/u.test(name)), 'a name outside ASCII');
  for (const { name } of Object.values(sources.cast.people)) assert.ok(vectors.some((vector) => vector.name === name), name);

  // What the desktop's own tests expect.
  const rust = readFileSync(join(ROOT, 'clients/desktop/dilla-desktop-ui/src/components/avatar.rs'), 'utf8');
  const expected = [...rust.matchAll(/\("([^"]+)", \((\d+), (\d+), (\d+)\)\)/g)];
  assert.ok(expected.length >= 7);
  for (const [, name, ...hsl] of expected) assert.deepEqual(sources.palette[ground(name)], hsl.map(Number), name);

  // The seven colours are the desktop's, in its order, one by one and as a list.
  assert.match(KT.values, /val avatarGround0: Color = Color\(0xFF3B699B\)/);
  assert.match(KT.values, /val avatarGrounds: List<Color> = listOf\(avatarGround0, avatarGround1, avatarGround2, avatarGround3, avatarGround4, avatarGround5, avatarGround6\)/);
  assert.match(SWIFT.values, /static let avatarGrounds: \[Color\] = \[avatarGround0, avatarGround1, avatarGround2, avatarGround3, avatarGround4, avatarGround5, avatarGround6\]/);
  assert.throws(() => palette('pub const COLOURS: [(u16, u8, u8); 1] = [(1, 2, 3)];'), /avatar\.rs: .*PALETTE/);
  assert.throws(() => palette('pub const PALETTE: [(u16, u8, u8); 2] = [(1, 2, 3)];'), /avatar\.rs: .*2/);
});

test('an icon and a font have a name in the code', () => {
  const kt = file('design/Icons.kt'), sw = file('Generated/Icons.swift');
  assert.match(kt, /^ {4}val bell: Int = R\.drawable\.ic_bell$/m);
  assert.match(sw, /^ {2}public static var bell: Image \{ Image\(decorative: "ic_bell", bundle: \.module\) \}$/m);
  const all = Object.keys(sources.icons).map(camel);
  assert.deepEqual([...kt.matchAll(/^ {4}val `?(\w+)`?: Int/gm)].map((m) => m[1]), all);
  assert.deepEqual([...sw.matchAll(/^ {2}public static var `?(\w+)`?: Image/gm)].map((m) => m[1]), all);

  const fonts = { kt: file('design/Fonts.kt'), sw: file('Generated/Fonts.swift') };
  // Every weight a style asks for has a font of its family.
  for (const { token, family, weight } of sources.tokens.type) {
    const serif = family.startsWith('serif');
    assert.ok(FONTS.some((font) => font.weight === weight && font.family === (serif ? 'SerifItalic' : 'Mono')), token);
  }
  for (const { name, file: from, weight, android } of FONTS.filter((font) => font.weight)) {
    assert.ok(readFileSync(join(ROOT, 'clients/desktop/dilla-desktop-ui/assets/fonts', from)).includes(Buffer.from(name, 'utf16le').swap16()), `${from} is not called ${name}`);
    assert.ok(fonts.kt.includes(`Font(R.${android.replace('/', '.').replace('.ttf', '')}, FontWeight(${weight})`), name);
    assert.ok(fonts.sw.includes(`FontFile(name: "${name}", `), name);
  }
});

/** The words that hold a name of the design's cast, as a sentence each. */
const namingCast = (list) => {
  const cast = ['Ada', 'Mira', 'Sam', 'Björn', 'Lin', 'Kari', 'Tor', 'Midgard', 'Vanaheim', 'Bridge Watch', 'Lounge', 'bridgewatch', 'midgard', '#general', '#loot'];
  return list.flatMap(({ key, android, ios }) => [...new Set([android?.text, android?.one, ios?.text, ios?.one])].filter(Boolean)
    .flatMap((text) => cast.filter((name) => new RegExp(`(^|[^\\p{L}])${name}($|[^\\p{L}])`, 'u').test(text)).map((name) => `${key}: “${text}” names ${name}`)));
};

test('no word names a fixture', () => {
  assert.deepEqual(namingCast(buildWords(sources)), []);
  assert.deepEqual(namingCast(words({}, { own: { 'a.own': { text: 'Mira’s devices are ringing.', where: 'Call' } } })), ['a.own: “Mira’s devices are ringing.” names Mira']);
  // And nothing for Android speaks of the other phone, or for the iPhone of Android.
  assert.doesNotMatch(KT.xml, /iPhone|App Store|Face ID|Touch ID/);
  for (const { key, ios } of buildWords(sources)) assert.doesNotMatch(ios?.text ?? '', /Android/, key);
});

// ---- The list of screens and states

const list = sources.catalogue;
const built = ({ kind }) => kind === 'screen' || kind === 'component';
/** What a stop says on either phone. */
const forms = (stop) => (typeof stop === 'string' ? [stop] : Object.values(stop).filter((text) => text !== null));
/** The names a language's Catalogue holds, in order. */
const listedIn = (end) => [...file(end).matchAll(/CatalogueEntry\((?:id: )?"([^"]+)"/g)].map((m) => m[1]);

test('every artboard and every drawn state of the index is in the list', () => {
  const index = sources.screens;
  assert.equal(index.length, 177);
  const wanted = [];
  let together = 0, values = 0;
  for (const { id, name, kind, states } of index) {
    if (kind === 'states, drawn together') {
      together += states.length;
      states.forEach((title, i) => wanted.push([`${id.replace('States-', '')}.${i + 1}`, id, title]));
    } else if (kind === 'screen with states') {
      for (const [key, all] of states.map((state) => state.split(': '))) for (const value of all.split(' | ')) { values += 1; wanted.push([`${id}:${key}=${value}`, id, null]); }
    } else wanted.push([id, id, name]);
  }
  // Two parts of a board that the phone draws are ours.
  for (const part of ['icon', 'launch']) wanted.push([`K-6-system:part=${part}`, 'K-6-system', null]);
  assert.deepEqual([together, values], [232, 92]);
  // The third answers have no index: each of their boards is a state, under its own title.
  const third = artboards().filter((name) => name.startsWith('Open3-'));
  assert.equal(third.length, 17);
  for (const name of third) wanted.push([name, name, tidy([...elements(parse(name), 'title')][0].raw)]);
  // Nor do the fifth: each board, its tables among them, is an entry of its own, under its file's name.
  const fifth = readdirSync(CANVAS_5).filter((name) => name.endsWith('.dc.html')).map((name) => name.slice(0, -'.dc.html'.length));
  assert.equal(fifth.length, 37);
  for (const name of fifth) wanted.push([name, name, null]);
  // And two kinds that the index does not have: the sections of the component sheets, and what no artboard draws. The next tests hold them.
  const more = list.filter(({ id, ours }) => ours || /^K-[1-5]-\w+:part=/.test(id)).map(({ id }) => id);
  assert.deepEqual(list.map(({ id }) => id).sort(), [...wanted.map(([id]) => id), ...more].sort());
  const byId = new Map(list.map((entry) => [entry.id, entry]));
  assert.equal(byId.size, list.length);
  for (const [id, artboard, title] of wanted) {
    assert.equal(byId.get(id).artboard, artboard, id);
    if (title !== null) assert.equal(byId.get(id).title, title, id);
  }
  for (const [kind, now] of [['table', 'table'], ['component board', 'component']]) {
    for (const { id } of index.filter((entry) => entry.kind === kind && entry.id !== 'K-6-system')) assert.equal(byId.get(id).kind, now, id);
  }
  assert.throws(() => buildCatalogue([list[0], list[0]]), /twice/);
  assert.throws(() => buildCatalogue([{ ...list[0], family: 'settings' }]), /family.*settings/);
  assert.throws(() => buildCatalogue([{ ...list[0], platforms: [] }]), /platforms/);
});

test('each section of a component sheet is an entry of its own, and the first is the sheet itself', () => {
  const parts = {
    'K-1-navigation': 'headers servers callbar banners', 'K-2-rows': 'categories dms members settings choices fields buttons chips swipes',
    'K-3-messages': 'cards field actions attach emoji', 'K-4-sheets': 'half full question explainer toasts empty step', 'K-5-calls': 'people stage output picture camera',
  };
  for (const [sheet, names] of Object.entries(parts)) {
    const entries = list.filter(({ id }) => id.startsWith(`${sheet}:part=`));
    assert.deepEqual(entries.map(({ id }) => id.split('=')[1]), names.split(' '), sheet);
    // Together the titles are the headings, in their order. The tabs are drawn twice, once for each phone.
    const headings = [...elements(parse(sheet), 'section')].map((section) => tidy(whole([...elements(section, 'h2')][0]))).slice(sheet === 'K-1-navigation' ? 2 : 1);
    const titles = entries.map(({ title }) => title.replace(new RegExp(`^Components ${sheet[2]} · `), ''));
    assert.deepEqual(titles.join(', ').toUpperCase().split(', ').sort(), headings.join(', ').split(', ').sort(), sheet);
    for (const { id, artboard, kind, spoken } of [list.find(({ id }) => id === sheet), ...entries]) {
      assert.equal(artboard, sheet, id);
      if (kind === 'component') assert.ok(spoken?.length > 0, `${id}: reading order`);
    }
  }
  // Your own camera comes later, here too.
  assert.deepEqual(list.filter(({ id, kind }) => id.includes(':part=') && kind === 'later').map(({ id }) => id), ['K-5-calls:part=camera']);
});

test('the card of the history is written the same on every page', () => {
  const cards = list.flatMap(({ id, spoken = [] }) => spoken.filter((stop) => typeof stop === 'string' && stop.startsWith('Restoring your history')).map((stop) => `${id}: ${stop}`));
  assert.deepEqual(cards, ['Added: Restoring your history · 3 of 10', 'A-7.2: Restoring your history · 3 of 10', 'R5-4-restoring: Restoring your history · 3 of 10']);
});

test('what no artboard draws is marked as ours, and says from what it is made', () => {
  const ours = list.filter((entry) => 'ours' in entry);
  assert.deepEqual(ours.map(({ id }) => id), ['States-SI-1:state=maybeused', 'States-SI-4:state=maybeadded', 'States-SI-2:state=waiting', 'States-44-5:state=damaged', 'Account:state=void', 'RecoveryKey:state=making', 'RecoveryKey:state=dropped', 'RecoveryKey:state=unknown', 'RecoveryKey:state=unknowndropped', 'RecoveryKey:state=unknownwaiting', 'RecoveryKey:state=refused', 'RecoveryKey:state=otherinstance', 'RecoveryKey:state=phonefailed', 'RecoveryKey:state=unfinished', 'RecoveryKey:state=forget', 'RecoveryKey:state=forgetting', 'RecoveryKey:state=forgetfailed', 'SecondFactor:state=forget', 'SecondFactor:state=forgetfailed', 'Code:state=again', 'Done:state=again', 'States-C-6:state=signedout', 'Start:state=noaccount', 'Start:state=unknown', 'Start:state=unfinished', 'Start:state=forget', 'Start:state=unknowninvite', 'Join:state=unknown', 'Join:state=void', 'SignIn:state=mayexist', 'Start:state=otherinstance', 'Start:state=wait', 'Start:state=madeinvite', 'States-C-2:lost=channel', 'States-C-4:state=actions', 'States-C-4:state=owner', 'States-C-4:state=noanswer', 'States-C-5:state=never', 'States-C-5:state=failed', 'States-C-5:state=unfinished', 'DMs:state=loading', 'DMs:state=failed', 'DMs:state=actions', 'DMs:state=notify', 'States-G-1:state=alone', 'States-G-1:state=nomatch', 'States-G-1:state=refused', 'States-G-1:state=noanswer', 'States-G-1:state=noserver', 'Activity:state=failed', 'Activity:state=gone', 'States-G-3:state=searching', 'States-G-3:state=failed', 'States-G-3:state=gone', 'States-G-3:state=conversation', 'Activity:state=kinds', 'DMs:state=notext', 'States-G-3:state=toolong', 'States-41-4:old=app', 'States-D-3:message=unchecked', 'DM:state=group', 'States-I-3:where=channel', 'States-D-3:message=unknown', 'States-D-5:viewer=failed', 'States-D-5:media=playing']);
  for (const { id, artboard, kind, title, ours: why } of ours) {
    assert.deepEqual([kind, id.startsWith(`${artboard}:`)], ['screen', true], id);
    assert.match(title, / · no board$/, id);
    assert.ok(why.length > 40, id);
  }
  assert.throws(() => buildCatalogue([{ ...list[0], ours: ' ' }]), /ours/);
});

test('an order that is a choice of ours says so', () => {
  assert.deepEqual(list.filter((entry) => 'order' in entry).map(({ id }) => id), ['Main', 'K-1-navigation:part=servers', 'K-2-rows:part=fields', 'K-3-messages:part=cards', 'K-5-calls', 'Servers', 'C-5.1', 'Channel:call=none', '41-1.1', 'D-3.1', 'HomePip', 'J-6.2', 'N-1.1']);
  for (const { id, order } of list) if (order) assert.ok(order.length > 40, id);
  assert.throws(() => buildCatalogue([{ ...list[0], order: ' ' }]), /order/);
  assert.throws(() => buildCatalogue([{ ...list[0], spoken: undefined, further: undefined, actions: undefined, order: 'as T-413 has it' }]), /order/);
});

test('the rows and the code are said as T-413 has them', () => {
  const said = (id) => list.find((entry) => entry.id === id).spoken;
  // Name, unread, last line, time, state, muted.
  assert.deepEqual(said('K-2-rows:part=dms'), ['Mira · 2 new · send me the map when you’re home? · 20:14 · online', 'Björn · You: see you at the bridge · 18:02 · idle', 'Kari · patch notes are up · 12 Dec · muted']);
  // The people under a voice channel with the marks that stay. Who speaks changes all the time, and is not said.
  assert.ok(said('Main').includes('Lounge, voice channel, 3 in voice · Mira · Sam, sharing a screen · Björn, muted'));
  assert.ok(said('K-2-rows:part=categories').includes('Lounge, voice channel, 4 in voice · Mira · Sam, sharing a screen · Björn, muted · Lin, deafened'));
  for (const { id, spoken = [] } of list) for (const stop of spoken.flatMap(forms)) if (stop.includes(', voice channel,')) assert.doesNotMatch(stop, /speaking/, id);
  // Ours: who is there, between the server's name and Search.
  assert.deepEqual(said('Main').slice(0, 3), ['Midgard Crew. Switch server. 2 mentions in other servers', '4 online · 3 in voice', 'Search']);
  // One stop for the six digits, with how many there are.
  const code = (id) => said(id).filter((stop) => stop.startsWith('Six-digit code'));
  assert.deepEqual(['SignInCode', 'SI-1.1', 'SI-1.2', 'SI-2.1'].map(code), [['Six-digit code · 902715 · 6 of 6 digits'], ['Six-digit code · 0 of 6 digits'], ['Six-digit code · 4812 · 4 of 6 digits'], ['Six-digit code · 902715 · 6 of 6 digits']]);
  // The person stays on the page after a wrong code, and the text says so.
  assert.ok(said('SI-1.1').includes('That code did not work. Type a fresh one from your authenticator app.'));
  // Every state of the last steps of sign-in has its reading order.
  assert.deepEqual(list.filter(({ id }) => id.startsWith('SI-')).map(({ id, family, spoken }) => [id, family, spoken?.length > 4]), ['1.1', '1.2', '1.3', '1.4', '2.1', '2.2', '2.3', '3.1', '3.2', '4.1', '4.2', '4.3', '5.1', '5.2'].map((n) => [`SI-${n}`, 'signin', true]));
});

/** How the field for the recovery key shows what is typed. */
const inFours = (code) => code.replaceAll('-', '').match(/.{1,4}/g);

test('a backup code is as the server makes it', () => {
  // internal/auth/recovery.go: 26 characters of A-Z and 2-7, in groups of five.
  const { lists: { backupCodes }, texts: { secrets: { refusedBackupCode } } } = sources.cast;
  assert.equal(new Set(backupCodes).size, 10);
  for (const code of [...backupCodes, refusedBackupCode]) assert.match(code, /^([A-Z2-7]{5}-){5}[A-Z2-7]$/);
  const said = (id) => list.find((entry) => entry.id === id).spoken;
  assert.deepEqual(said('SI-1.3').slice(4, 7), ['Type one of the backup codes you saved when you added your second factor. Each code works once.', `Backup code · ${backupCodes[0]}`, 'A backup code has 26 letters and digits. Hyphens and spaces do not matter.']);
  assert.ok(said('SI-4.2').includes('Recovery key · 26 of 52 characters'));
  assert.deepEqual(said('SI-4.2').slice(9, -2), inFours(backupCodes[0]));
  // A refused code stays in the field, and the person on the page: the phones do not have the desktop's “Sign in again”.
  assert.deepEqual(said('SI-1.4').slice(5, 8), [`Backup code · ${refusedBackupCode}`, 'That backup code did not work. Try another one.', 'A backup code has 26 letters and digits. Hyphens and spaces do not matter.']);
  for (const words of [KT.words, SWIFT.words]) assert.doesNotMatch(words, /That backup code did not work\. Sign in again/);
});

test('the calls sheet says what its boards say', () => {
  const said = (id) => list.find((entry) => entry.id === id).spoken;
  // The ring is said, as RoomWatch says it. A button says what it does; “Muted” is what a moderator did.
  assert.deepEqual(said('K-5-calls:part=people'), ['Ada · you', 'Mira · speaking', 'Sam', 'Björn', 'Lin']);
  // Android says how a toggle stands beside what it does; the iPhone has it from the system.
  const on = (platform) => said('K-5-calls').slice(0, 5).map((stop) => (typeof stop === 'string' ? stop : stop[platform]));
  assert.deepEqual(on('ios'), ['Mute', 'Unmute', 'Mic off', 'Deafen', 'Undeafen']);
  assert.deepEqual(on('android'), ['Mute · microphone on', 'Unmute · muted', 'Mic off', 'Deafen · Off', 'Undeafen · deafened']);
  // The list is open, and the last picture opens the rest.
  assert.equal(said('K-1-navigation:part=servers')[0], 'Midgard Crew. Close the server list');
  assert.ok(said('K-3-messages:part=cards').includes('picture, 4 of 10 · 6 more'));
});

test('the states that no board draws stand in a part of their own, and both phones read a page whole', () => {
  const built = (entry) => Object.values(buildCatalogue([{ ...list[0], further: undefined, actions: undefined, ...entry }])).map((families) => families.get(list[0].family)[0]);
  const spoken = ['Home', { ios: 'Edit', android: null }, 'You'];
  const further = [{ after: 0, stops: ['Offline'] }, { after: 2, stops: ['Raids', { ios: null, android: 'Sheet size' }] }, { after: 3, stops: ['Later'] }];
  const [ios, android] = built({ spoken, further, actions: { Raids: ['Open', { ios: null, android: 'Close' }], Edit: ['Undo'] } });
  assert.deepEqual([ios.spoken, android.spoken], [['Home', 'Edit', 'You'], ['Home', 'You']], 'what is drawn stays as it is');
  assert.deepEqual([ios.read, android.read], [['Offline', 'Home', 'Edit', 'Raids', 'You', 'Later'], ['Offline', 'Home', 'Raids', 'Sheet size', 'You', 'Later']]);
  assert.deepEqual([ios.actions, android.actions], [[['Raids', ['Open']], ['Edit', ['Undo']]], [['Raids', ['Open', 'Close']]]]);
  assert.deepEqual(built({ spoken })[0].read, ios.spoken);
  for (const wrong of [[{ after: 4, stops: ['x'] }], [{ after: 1, stops: [] }], [...further].reverse()]) assert.throws(() => built({ spoken, further: wrong }), /further/);
  assert.throws(() => built({ spoken, further: [{ after: 1, stops: [{ ios: 'x' }] }] }), /android/);
  assert.throws(() => built({ spoken, actions: { Nobody: ['Open'] } }), /Nobody/);
  // Every message names its sheet first, on both phones, and nothing goes beyond what Android takes at one stop.
  const offered = list.flatMap(({ actions = {} }) => Object.entries(actions));
  assert.ok(offered.length > 40);
  for (const [stop, names] of offered) assert.ok(names.length <= 32, stop);
  for (const [stop, names] of offered.filter(([, names]) => names.includes('Copy text'))) assert.equal(names[0], 'Message actions', stop);
});

test('a stop may differ between the phones, or be on one alone', () => {
  const stops = (spoken) => Object.values(buildCatalogue([{ ...list[0], spoken, further: undefined, actions: undefined }])).map((families) => families.get(list[0].family)[0].spoken);
  assert.deepEqual(stops(['Home', { ios: 'This iPhone', android: 'This phone' }, { ios: 'More', android: null }]), [['Home', 'This iPhone', 'More'], ['Home', 'This phone']]);
  assert.throws(() => stops([{ ios: 'This iPhone' }]), /android/);
  assert.match(file('gallery/Catalogue.kt'), /"Speaker · This phone · in use"/);
  assert.match(file('Generated/Catalogue.swift'), /"Speaker · This iPhone · in use"/);
});

test('the first emoji are those of the board, written as the desktop writes them', () => {
  const { value } = sources.values.firstEmoji;
  const bare = (sign) => sign.replace('\u{FE0F}', '');
  const drawn = [...elements(parse('States-D-4'), 'button')].filter(({ attrs }) => attrs['aria-label'] === 'React').slice(0, 5).map((button) => bare(tidy(whole(button))));
  assert.deepEqual(value.map(bare), drawn);
  // A reaction is counted by its text: with another writing of the heart there would be two of them.
  const known = new Set(readFileSync(join(ROOT, 'clients', 'desktop', 'dilla-emoji', 'data', 'emoji-test-15.1.txt'), 'utf8').split('\n').filter((line) => line.includes('; fully-qualified')).map((line) => String.fromCodePoint(...line.split(';')[0].trim().split(' ').map((code) => parseInt(code, 16)))));
  for (const sign of value) assert.ok(known.has(sign), sign);
  for (const values of [KT.values, SWIFT.values]) assert.ok(values.includes(value.map((sign) => `"${sign}"`).join(', ')));
});

test('what is not built says why', () => {
  const said = whole(parse('HO-6-not-designed'));
  // The room's tools as the first version has them are none: both other rows hold what comes later.
  assert.deepEqual(['full', 'v1', 'none'].map((tools) => list.find(({ id }) => id === `VoiceRoom:tools=${tools}`).kind), ['later', 'later', 'screen']);
  for (const entry of list) {
    const { id, kind, why, looks } = entry;
    if (built(entry)) {
      assert.equal(why, undefined, id);
      continue;
    }
    assert.deepEqual(looks, [], id);
    if (kind !== 'table') assert.ok(why?.length > 20, `${id}: no reason`);
    // One drawing is an alternative the values decided against; every other one is a row of the return's own list.
    // The fifth's light boards are a proposal that was ruled out (31 December), not a row of HO-6.
    if (kind === 'later' && id !== 'Channel:messageType=proportional' && !id.startsWith('R5-')) assert.ok(why.includes(': ') && tidy(said).includes(why.split(': ')[0]), `${id}: “${why}” names no row of HO-6`);
  }
  // What was drawn last waits only as long as its part of the app is not there.
  for (const { id, kind } of list) if (kind === 'next') assert.match(id, /^(Open2?-[123]\.\d+|R5-.+)$/);
  for (const kind of ['system', 'next']) assert.throws(() => buildCatalogue([{ ...list.find((entry) => entry.kind === kind), why: undefined }]), /why/);
});

test("an Android artboard is not on the iPhone's list", () => {
  const android = sources.screens.filter(({ page }) => page.startsWith('Android')).map(({ id }) => id).filter((id) => id !== 'T-AN');
  assert.equal(android.length, 7);
  for (const { artboard, id, platforms } of list) if (android.includes(artboard)) assert.deepEqual(platforms, ['android'], id);
  for (const [platform, end] of [['android', 'gallery/Catalogue.kt'], ['ios', 'Generated/Catalogue.swift']]) {
    // In the order of the list, family by family: part i of n of a sweep is the same ids on every run.
    const families = Map.groupBy(list.filter((entry) => built(entry) && entry.platforms.includes(platform)), ({ family }) => family);
    assert.deepEqual(listedIn(end), [...families.values()].flat().map(({ id }) => id), platform);
  }
});

test('every family has a large-text look, a small one and a reading order', () => {
  const families = Map.groupBy(list.filter(built), ({ family }) => family);
  assert.deepEqual([...families.keys()], ['signin', 'components', 'join', 'home', 'conversation', 'people', 'voice', 'call', 'you', 'system-messages']);
  for (const [family, entries] of families) {
    for (const look of ['large', 'small']) assert.ok(entries.some(({ looks }) => looks.includes(look)), `${family}: ${look}`);
    assert.ok(entries.some(({ spoken }) => spoken?.length > 1), `${family}: no reading order`);
  }
  for (const { id, kind, looks } of list) if (kind === 'screen') for (const look of ['normal', 'large', 'small']) assert.ok(looks.includes(look), `${id}: ${look}`);
  const contrast = list.filter(({ looks }) => looks.includes('contrast')).map(({ id }) => id);
  // Round 5's boards of a conversation with increased contrast (R5-1-conversation-hc-*), once they are screens.
  const roundFiveContrast = list.filter(({ id, kind }) => kind === 'screen' && /^R5-1-conversation-hc-/.test(id)).map(({ id }) => id);
  const sheets = list.filter((entry) => built(entry) && /^K-[1-5]-\w+(?::part=|$)/.test(entry.id)).map(({ id }) => id);
  const joining = list.filter((entry) => built(entry) && ['join', 'home'].includes(entry.family)).map(({ id }) => id);
  // Which, not in which order: a later round's boards stand at the end of the list, in their families.
  assert.deepEqual([...contrast].sort(), [...sheets, ...joining, 'Channel:call=none', 'Channel:call=voice', 'Channel:messageType=mono', '414-1.2', ...roundFiveContrast].sort());
  // Both phones are held to the orders of the families that are built. What one of them says otherwise in joining is one of these.
  assert.deepEqual(list.filter((entry) => built(entry) && ['signin', 'components', 'join', 'home', 'conversation', 'people', 'voice', 'call', 'you'].includes(entry.family) && !entry.spoken).map(({ id }) => id), []);
  const other = list.filter(({ family }) => family === 'join').flatMap(({ spoken }) => spoken.filter((stop) => typeof stop !== 'string'));
  assert.deepEqual([...new Set(other.map(({ ios }) => ios))].map((ios) => ios.replace(/ · (On|Off)$/, '')).filter((ios, at, all) => all.indexOf(ios) === at).sort(), ['History restored · 30 %', 'I agree to both', 'I saved my backup codes somewhere safe', 'I saved my recovery key somewhere safe', 'Passkey · Face ID, Touch ID or a security key. Opens chat.midgard.example in a sign-in sheet, then brings you back here.']);
  // What is said is a word of the phones or a text of the cast, part by part.
  // A caption of a drawing (“half”, “later”) is drawn, but no phone has a word for it.
  // Before there is a server, the app's own name stands in the place of the server's. A drawn arrow is not read, and what stands behind it is a part of its own.
  // Round 5's markdown (R5-C-markdown-l): runs of one paragraph are said as one text, and a code block's code as it is written.
  const md = sources.cast.texts.markdown, code = sources.cast.lists.retryCode;
  const markdown = [`${md.retryLivesIn} ${md.file}${md.changeIsHere}`, [[0, 0], [1, 1], [2, 2], [3, 3], [4, 2], [4, 1], [5, 1], [4, 0]].map(([line, depth]) => '    '.repeat(depth) + code[line]).join('\n'),
    `${md.gotIt} ${md.maxTries} ${md.isTwoThere} ${md.patchNotes} ${md.patchHost}`];
  // A quote of one's own message names "You" (d2_own.you) in the place of a name (R5-A).
  const typed = new Set([...markdown, 'reply to You:', 'the boss drops Hidden text. Tap to show every time', ...sources.cast.lists.backupCodes.flatMap(inFours), 'Ada: in. I bring the good shields', 'Tor: selling raid carries and gold, cheap. message me, or see carry-shop.example', 'Mira: @Ada the map from saturday is in #loot, the one with the coffee stain', 'Ada: see you at the bridge', 'Thumbs up, 3 reactions', 'Thumbs up, 4 reactions, including yours', 'Laughing, 2 reactions', 'Eyes, 1 reaction', 'Dilla. Switch server', 'in 42 s', 'zed', 'You: GIF', 'Lin: 3 files', 'No members match “zed”.', 'Search · rope, torches, snacks, shields, maps, keys, bread, beer and a troll', 'here it is\nand the route for thursday', '3 of 3', '3 of 6', '4 of 6', '5 of 6']);
  // A row of the list of threads has many parts, and each is looked up once.
  const answers = new Map();
  const said = (text) => answers.get(text) ?? answers.set(text, isSaid(text)).get(text);
  const isSaid = (text) => isValue(text) || typed.has(text) || (sourced(text) && !listed.has(text)) || [...text.matchAll(/ · |, |(?<=:) /g)].some(({ 0: between, index }) => said(text.slice(0, index)) && said(text.slice(index + between.length)));
  assert.deepEqual(list.flatMap(({ id, spoken = [] }) => spoken.flatMap(forms).filter((stop) => !said(stop)).map((stop) => `${id}: ${stop}`)), []);
});

test('a text is stored and said as it is written, and only the small label and the marks draw capitals', () => {
  // A group of a recovery key or of a backup code is no word; B-1.1 has one letter of the sixth wrong. AFK is the name of a room, and HTTPS and GIF have no other spelling.
  const groups = new Set([...sources.cast.texts.secrets.recoveryKey.match(/.{4}/g), 'MNPO', sources.cast.texts.secrets.setupKey, sources.cast.texts.secrets.refusedBackupCode, ...sources.cast.lists.backupCodes, ...sources.cast.lists.backupCodes.flatMap(inFours)]);
  // A name in code is written as the code has it.
  const shouted = (stop) => stop.split(' · ').some((text) => (text.replaceAll(sources.cast.texts.markdown.maxTries, '').replace(/\bE_[A-Z_]+/g, (code) => CODES.has(code) ? '' : code).match(/\p{Lu}+/gu) ?? []).some((run) => run.length > 2 && !['AFK', 'HTTPS', 'GIF'].includes(run)) && !groups.has(text));
  assert.deepEqual(['APP', 'Mira · LIVE', 'AFK, voice channel', 'GHJK', '25 MB'].filter(shouted), ['APP', 'Mira · LIVE']);
  assert.deepEqual(list.flatMap(({ id, spoken = [] }) => spoken.flatMap(forms).filter(shouted).map((stop) => `${id}: ${stop}`)), []);
  assert.deepEqual([...KT.values.matchAll(/^ {4}val `?(\w+)`?: TypeToken = .*capitals = true\)$/gm)].map((m) => m[1]), ['micro', 'mark']);
  // LIVE, CAM and BOT are the desktop's small words; CAM is said as “camera”.
  for (const [key, text] of Object.entries({ 'voice_room.live': 'live', 'voice_room.cam': 'cam', 'layout.profile.bot': 'bot', 'voice.cameraOn': 'camera' })) assert.equal(SWIFT.strings[key]?.localizations.en.stringUnit.value, text, key);
  assert.deepEqual(list.flatMap(({ spoken = [] }) => spoken.flatMap(forms)).filter((stop) => /\bcam\b/i.test(stop)), []);
  for (const text of [KT.words, SWIFT.words]) assert.match(text, /cam · only drawn: a screen reader gets voiceCameraOn\b/);
  assert.throws(() => words({ 'voice_room.cam': 'CAM' }, { change: { 'voice_room.cam': { text: 'cam', say: 'voice.nothing', why: 'x' } } }), /voice\.nothing/);
  const inCapitals = buildWords(sources).filter(({ android, ios }) => [android, ios].filter(Boolean).some(({ text }) => { const fixed = text.replace(/\{\w+\}/g, ''); return /\p{Lu}{2}/u.test(fixed) && !/\p{Ll}/u.test(fixed); }));
  assert.deepEqual(inCapitals.map(({ key }) => key).sort(), ['i1.ok', 'shell.attachment.gif']);
  assert.deepEqual(Object.values(sources.cast.texts.categories), ['Raids', 'Archive', 'Officers']);
  assert.ok(list.find(({ id }) => id === 'Main').spoken.includes('Raids · expanded'));
});

test('the cast is in both languages, and nowhere in the screens', () => {
  const kt = file('gallery/Cast.kt'), sw = file('Generated/Cast.swift');
  assert.match(kt, /val bjorn: CastPerson = CastPerson\(id = "bjorn", name = "Björn", handle = "bjorn", isBot = false\)/);
  assert.match(sw, /static let bjorn: CastPerson = CastPerson\(id: "bjorn", name: "Björn", handle: "bjorn", isBot: false\)/);
  assert.match(kt, /val midgard: CastServer = CastServer\(id = "midgard", name = "Midgard Crew", host = "chat\.midgard\.example", handle = "ada"\)/);
  for (const text of [kt, sw]) assert.match(text, /general(: String)? = "general"/);
  // The six digits that the board of the sign-in shows.
  for (const text of [kt, sw]) assert.match(text, /signInCode = "902715"/);
  // A device is called as its phone is called there, on the screen and in what is said.
  assert.match(kt, /const val phone = "Ada’s phone"/);
  assert.match(sw, /static let phone = "Ada’s iPhone"/);
  assert.doesNotMatch(kt + file('gallery/Catalogue.kt'), /Ada’s iPhone/);
  const odd = (phone) => () => buildCast({ ...sources.cast, texts: { devices: { phone } } });
  for (const phone of [{ ios: 'a', android: 'b' }, { ios: 'a', why: 'x' }, { ios: 'a', android: ' ', why: 'x' }]) assert.throws(odd(phone), /devices\.phone: needs a text for ios/);
  const hosts = JSON.stringify(sources.cast).match(/[\w-]+(\.[\w-]+)*\.(example|com|net|org|chat|io)\b/g);
  assert.ok(hosts.length > 5);
  for (const host of hosts) assert.match(host, /\.example$/);
  for (const [path] of files) if (/Cast\.(kt|swift)$/.test(path)) assert.match(path, /^clients\/(android\/gallery|ios\/ScreenModels\/Sources\/ScreenFixtures)\//);
});

test('every drawing of the artboards is an icon, and an icon is paths only', () => {
  const known = new Map(buildIcons(sources.icons).map((icon) => [icon.shapes.map(shapePath).join(' '), icon.name]));
  const drawn = new Map();
  for (const name of artboards()) for (const svg of elements(parse(name), 'svg')) drawn.set(svg.kids.filter((kid) => typeof kid !== 'string').map((kid) => shapePath(shapeOf(kid))).join(' '), name);
  assert.equal(drawn.size, 60);
  for (const [path, name] of drawn) assert.ok(known.has(path), `${name}: a drawing without a name: ${path}`);
  // The board of the app icon has the mark as text. Ours is the desktop's: its letter and its caret, of one colour each.
  assert.deepEqual([...known.values()].filter((name) => !new Set([...drawn.keys()].map((path) => known.get(path))).has(name)), ['pause', 'brand-letter', 'brand-caret']);
  assert.equal(known.size, 63);
  for (const [path, content] of files) {
    if (path.includes('/drawable/')) assert.match(content, /^<\?xml[^]*<vector [^]*<path\s[^]*<\/vector>\n$/, path);
    if (path.endsWith('.svg')) assert.doesNotMatch(content, /<(circle|rect)/, path);
  }
  // A circle is two half arcs that start at its left.
  assert.equal(shapePath({ circle: [12, 12, 9] }), 'M3 12 a9 9 0 1 0 18 0 a9 9 0 1 0 -18 0 Z');
  assert.equal(shapePath({ rect: [3, 5, 18, 14, 2] }), 'M5 5 h14 a2 2 0 0 1 2 2 v10 a2 2 0 0 1 -2 2 h-14 a2 2 0 0 1 -2 -2 v-10 a2 2 0 0 1 2 -2 Z');
  assert.equal(shapePath({ path: 'M12 3a3 3 0 0 0-3 3v5c-2-.7-4-.7-6 0' }), 'M12 3 a3 3 0 0 0 -3 3 v5 c-2 -0.7 -4 -0.7 -6 0');
  assert.throws(() => shapePath({ path: 'M12 3a3 3 0 0 0-3' }), /M12 3a3/);
});

test("the fonts are the desktop's, with their licences", () => {
  const sha = (path) => createHash('sha256').update(readFileSync(path)).digest('hex');
  const from = join(ROOT, 'clients', 'desktop', 'dilla-desktop-ui', 'assets', 'fonts');
  assert.deepEqual(FONTS.map(({ file: name }) => name).sort(), readdirSync(from).filter((name) => name !== 'README.md').sort());
  for (const { file: name, android, ios } of FONTS) {
    for (const copy of [join(ROOT, ANDROID_RES, android), join(ROOT, IOS_RESOURCES, ios)]) assert.equal(sha(copy), sha(join(from, name)), copy);
  }
});

test('the committed files are current', () => {
  const run = (...args) => spawnSync(process.execPath, [join(ROOT, 'scripts', 'gen-phone-design.mjs'), ...args], { encoding: 'utf8' });
  assert.equal(run('--check').status, 0, run('--check').stderr);

  // A changed, a missing and an extra file are each found, and named.
  const root = mkdtempSync(join(tmpdir(), 'phone-design-'));
  const put = (path, held) => { mkdirSync(dirname(join(root, path)), { recursive: true }); writeFileSync(join(root, path), held); };
  const stale = () => {
    const { status, stderr } = run('--check', root);
    return [status, stderr.split('\n').filter((line) => line.startsWith('  ')).map((line) => line.trim().replace(' (no source makes it)', '')).sort()];
  };
  try {
    for (const [path, held] of files) put(path, held);
    assert.deepEqual(stale(), [0, []]);
    const changed = `${ANDROID_RES}/values/words.xml`, missing = `${IOS_RESOURCES}/Words.xcstrings`;
    put(changed, `${files.get(changed)}\n`);
    rmSync(join(root, missing));
    assert.deepEqual(stale(), [1, [changed, missing].sort()]);
    put(changed, files.get(changed));
    put(missing, files.get(missing));
    const extra = [
      `${ANDROID_RES}/values/strings.xml`, `${ANDROID_RES}/values-sv/words.xml`, `${ANDROID_RES}/raw/ofl_old.txt`, `${ANDROID_RES}/font/old.ttf`, `${ANDROID_RES}/drawable/ic_old.xml`, `${IOS_RESOURCES}/Fonts/Old.ttf`,
      `${IOS_RESOURCES}/Icons.xcassets/ic_old.imageset/ic_old.svg`, 'clients/ios/DillaUI/Sources/DillaUI/Generated/Own.swift', 'clients/ios/ScreenModels/Sources/ScreenFixtures/Generated/Own.swift',
    ];
    for (const path of extra) put(path, 'x');
    put(`${ANDROID_RES}/drawable/photo.xml`, 'x'); // a picture of the app's own is no icon
    assert.deepEqual(stale(), [1, extra.sort()]);
    // Writing takes the leftovers away, but what stands beside the words may be somebody's work: that is only named.
    const kept = extra.filter((path) => /\/res\/(values|raw)/.test(path)).sort();
    assert.equal(run(root).status, 1);
    assert.deepEqual(stale(), [1, kept]);
  } finally {
    rmSync(root, { recursive: true });
  }
});

test('the generated files keep their line endings on Windows', () => {
  const lf = readFileSync(join(ROOT, '.gitattributes'), 'utf8').split('\n').filter((line) => / text eol=lf$/.test(line)).map((line) => line.split(' ')[0]);
  // The licences are copies of the desktop's, and both are checked out alike.
  for (const path of files.keys()) if (!/\.(ttf|txt)$/.test(path)) assert.ok(lf.some((pattern) => matchesGlob(path, pattern)), path);
});

// ---- Every text of the artboards has a source. A plain parser reads the files; nothing in them is run.

const artboards = () => [CANVAS, CANVAS_3, CANVAS_5].flatMap((canvas) => readdirSync(canvas)).filter((name) => name.endsWith('.dc.html') && !/^((HO|W|T|V)-|Open3?-T\.|R5-[TV]-)/.test(name)).map((name) => name.slice(0, -'.dc.html'.length)).sort();
const VOID = new Set(['meta', 'link', 'br', 'input', 'path', 'circle', 'rect']);
const ENTITIES = { amp: '&', lt: '<', gt: '>', quot: '"', nbsp: ' ' };
const decode = (text) => text.replace(/&(?:#(\d+)|(\w+));/g, (whole, code, name) => {
  assert.ok(code !== undefined || name in ENTITIES, `an entity the parser does not know: ${whole}`);
  return code === undefined ? ENTITIES[name] : String.fromCodePoint(Number(code));
});
const tidy = (text) => decode(text).replace(/\s+/g, ' ').trim();

/** An artboard as a tree of { tag, attrs, kids, up }; a script's or a style's text is `raw`. A tag that does not close is an error. */
function parse(name) {
  const html = board(name);
  const root = { tag: '', attrs: {}, kids: [] };
  let at = 0, open = root;
  const tag = /<!doctype[^>]*>|<\/([\w-]+)>|<([\w-]+)((?:\s+[\w:-]+(?:="[^"]*"|='[^']*')?)*)\s*(\/?)>/gi;
  for (let m = tag.exec(html); m !== null; m = tag.exec(html)) {
    if (m.index > at) open.kids.push(html.slice(at, m.index));
    at = tag.lastIndex;
    if (m[1]) {
      assert.equal(m[1], open.tag, `${name}: a tag closes another`);
      open = open.up;
    } else if (m[2]) {
      const attrs = Object.fromEntries([...m[3].matchAll(/([\w:-]+)(?:="([^"]*)"|='([^']*)')?/g)].map((a) => [a[1], decode(a[2] ?? a[3] ?? '')]));
      const node = { tag: m[2], attrs, kids: [], up: open };
      open.kids.push(node);
      if (['script', 'style', 'title'].includes(m[2])) {
        const end = html.indexOf(`</${m[2]}>`, at);
        node.raw = html.slice(at, end);
        at = tag.lastIndex = end + m[2].length + 3;
      } else if (!m[4] && !VOID.has(m[2])) open = node;
    }
  }
  assert.equal(open, root, `${name}: <${open.tag}> stays open`);
  return root;
}
const elements = function* (node, tag) {
  for (const kid of node.kids) if (typeof kid !== 'string') { if (kid.tag === tag) yield kid; yield* elements(kid, tag); }
};
const numbers = (attrs, list) => list.split(' ').map((name) => Number(attrs[name] ?? 0));
const shapeOf = ({ tag, attrs }) => (tag === 'path' ? { path: attrs.d } : tag === 'circle' ? { circle: numbers(attrs, 'cx cy r') } : { rect: numbers(attrs, 'x y width height rx') });
const whole = (node) => (typeof node === 'string' ? node : node.kids.map(whole).join(''));
/** A board's own caption: the <h1> and <p> beside the sections, a section's <h2> and its last <p>, and the section's label. */
const caption = (node) => (node.tag === 'section') || (['h2', 'p'].includes(node.tag) && node.up.tag === 'section') || (['h1', 'p'].includes(node.tag) && node.up.kids.some((kid) => typeof kid !== 'string' && [...elements(kid, 'section')].length > 0));

/** The texts an artboard shows or gives a screen reader: { text, around } with the whole text of the elements around it. */
function* textsOf(name) {
  const walk = function* (node, around) {
    for (const kid of node.kids) {
      if (typeof kid === 'string') {
        if (tidy(kid) !== '') yield { text: tidy(kid), around: around.map((up) => tidy(whole(up))) };
        continue;
      }
      // A table for the builders is no screen: it quotes words with holes in them.
      if (['helmet', 'head'].includes(kid.tag) || 'data-words-table' in kid.attrs) continue;
      if (kid.tag !== 'section') for (const attr of ['aria-label', 'placeholder', 'title', 'value']) if (kid.attrs[attr] && kid.tag !== 'sc-if') yield { text: tidy(kid.attrs[attr]), around: [] };
      if (kid.raw === undefined && !caption(kid)) yield* walk(kid, [kid, ...around].slice(0, 3));
      else if (kid.tag === 'section') yield* walk(kid, []);
      // What the script behind the artboard may put in its place: its string literals.
      if ('data-dc-script' in kid.attrs) for (const [, single, double] of kid.raw.matchAll(/'([^'\n]*)'|"([^"\n]*)"/g)) yield { text: tidy(single ?? double), around: [] };
    }
  };
  yield* walk(parse(name), []);
}

const CODE = /^(#[0-9A-Fa-f]{3,6}|(rgba|radial-gradient|linear-gradient|conic-gradient|repeating-[a-z-]+)\(.*|[\w-]+\.dc\.html|inset .*|0 0 .*|flex: .*|\d+px|\[\^.*)$/;
const known = await (async () => {
  const list = [];
  for (const { key, android, ios } of buildWords(sources)) {
    for (const text of new Set([android?.text, android?.one, ios?.text, ios?.one].filter(Boolean))) {
      const fixed = text.replace(/\{\w+\}/g, '');
      list.push({ key, text, letters: (fixed.match(/\p{L}/gu) ?? []).length, holes: fixed !== text });
    }
  }
  return list;
})();
/** Every text of the cast. */
const leaves = (value, platforms = ['ios', 'android']) => (typeof value === 'object' ? ('why' in value ? platforms.map((platform) => value[platform]) : Object.values(value)).flatMap((each) => leaves(each, platforms)) : typeof value === 'string' ? [value] : []);
const cast = new Set([...leaves(sources.cast), ...DRAWN.pieces]);
const used = new Set();
const VALUE = /^(\d[\d.,: ]*( ?(B|KB|MB|GB|s|ms|%))?|[@#+]?\d+|[ap]m)$/;
const inCapitals = (text) => /\p{Lu}{2}/u.test(text) && text === text.toUpperCase();
const capitals = new Map([...cast].map((text) => [text.toUpperCase(), text]));
/** A name or text of the cast, with or without the sign of a handle or a channel; or, drawn in capitals, in any spelling. */
const ofCast = (text) => {
  const found = [text, text.replace(/^[@#]/, ''), inCapitals(text) ? capitals.get(text) : undefined].find((each) => cast.has(each));
  if (found !== undefined) used.add(found);
  return found !== undefined;
};
/** What may stand in a placeholder: a text of the cast, a number, a time or a size, or several of them. */
// The codes of errors that a page may show.
const CODES = new Set(JSON.parse(readFileSync(join(ROOT, 'clients', 'phone-core', 'cases', 'codes.json'), 'utf8')).codes);
const isValue = (text) => VALUE.test(text) || CODES.has(text) || ofCast(text) || (/, | and /.test(text) && text.split(/, | and /).every(isValue));
// The tick, like the other signs, is drawn beside the word.
const plain = (text) => text.replace(/^[\s·#—›‹→,✓]+|[\s·→›‹]+$/g, '').replaceAll("'", '’');
const escape = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
const pattern = (text, flags) => new RegExp(`^${plain(text).replace(/\.$/, '').split(/\{\w+\}/).map(escape).join('(.+?)')}\\.?$`, `u${flags}`);

/** The key a text comes from, or null. Text drawn in capitals may come from any spelling: the small label's style sets them. */
function keyOf(text) {
  const bare = plain(text);
  for (const word of known) {
    if (word.holes && word.letters < 3) continue; // almost all placeholder: it would match anything
    const match = pattern(word.text, inCapitals(bare) ? 'i' : '').exec(bare);
    if (match === null) continue;
    const names = [...word.text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]);
    if (match.slice(1).every((value, i) => isValue(value.trim()) || (['status', 'route'].includes(names[i]) && known.some((other) => other.text === value)))) return word.key;
  }
  return null;
}
const listed = new Map(['system', 'label', 'later', 'code', 'missing'].flatMap((kind) => DRAWN[kind].map((text) => [text, kind])));
const same = new Map(Object.entries(DRAWN.sameAs));
/** Whether a text has a source, whole or in parts: beside a ` · `, or sentence by sentence. */
function sourced(text) {
  // No letter at all, a number, or the initials on an avatar.
  if (!/\p{L}/u.test(text) || VALUE.test(text) || /^\p{Lu}{1,2}$/u.test(text)) return true;
  for (const each of [text, plain(text)]) {
    if (ofCast(each)) return true;
    if (listed.has(each) || same.has(each)) return used.add(each);
  }
  if (keyOf(text) !== null) return true;
  return [...plain(text).matchAll(/ ?· ?|(?<=[.?!]) /g)].some(({ 0: between, index }) => sourced(plain(text).slice(0, index)) && sourced(plain(text).slice(index + between.length)));
}

/** The texts no source holds, with their artboards; `used` fills on the way. */
const without = (() => {
  const found = new Map();
  for (const name of artboards()) {
    for (const { text, around } of textsOf(name)) {
      const drawn = text.replace(/\{\{[^}]*\}\}/g, '7');
      if (CODE.test(drawn) || sourced(text) || sourced(drawn) || around.some((up) => keyOf(up.replace(/\{\{[^}]*\}\}/g, '7')) !== null)) continue;
      found.set(text, [...(found.get(text) ?? []), name]);
    }
  }
  return found;
})();

test('every text of the artboards has a source', () => {
  assert.deepEqual([...without].map(([text, on]) => `${text}  [${[...new Set(on)].slice(0, 3).join(', ')}]`), []);
});

test('the list of drawn texts holds nothing the words hold, and nothing that is not drawn', () => {
  for (const [text, key] of same) assert.ok(known.some((word) => word.key === key), `${text}: no word ${key}`);
  for (const text of DRAWN.missing) assert.equal(keyOf(text), null, `“${text}” has a source now: take it off the list`);
  for (const text of [...DRAWN.pieces, ...listed.keys(), ...same.keys()]) assert.ok(used.has(text), `“${text}” is on the list and on no artboard`);
});

test('the cast is only what the artboards draw', () => {
  // With and without the markup: a text may stand in an attribute or a script, or be drawn in several colours.
  const drawn = artboards().map(board).map((html) => `${tidy(html)}\n${tidy(html.replace(/<[^>]*>/g, ''))}`).join('\n');
  // A name that is only drawn as a small label stands there in capitals.
  // The digits of a code stand one by one in the script of their board.
  const digits = (text) => /^\d{6}$/.test(text) && drawn.includes(`digits: [${[...text].map((digit) => `'${digit}'`).join(', ')}]`);
  // Where the phones differ, the boards draw the iPhone's.
  // The codes that the boards invented are pieces of the drawn list: a page shows only ours.
  for (const text of leaves(sources.cast, ['ios']).filter((each) => !CODES.has(each))) assert.ok(drawn.includes(text) || drawn.includes(text.toUpperCase()) || digits(text), `“${text}” is on no artboard`);
});

test('every code of the cast is one that a page may show', () => {
  const codes = leaves(sources.cast).filter((text) => /^E[-_]/.test(text));
  assert.ok(codes.length > 0);
  assert.deepEqual(codes.filter((code) => !CODES.has(code)), []);
});
