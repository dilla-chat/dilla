import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { DIAG, TELECOM, buildsPalette, isPinnedCallKit, isPinnedTelecom, keysRows, check, checkSettings, checkShipping, madeByATool, rulesOf } from './check-phone-sources.mjs';

const refused = (language, what, sources) => {
  for (const source of sources) {
    const found = check(source, language);
    assert.equal(found.length, 1, `${language}: ${source}\n${JSON.stringify(found)}`);
    assert.match(found[0].what, what, source);
  }
};
const allowed = (language, sources) => {
  for (const source of sources) assert.deepEqual(check(source, language), [], `${language}: ${source}`);
};

test('a text in a view is refused', () => {
  refused('kt', /text/, [
    'Text("Save")', 'Text(text = "Save $name")', 'Text("${count(1)} files")', 'Text("""Save""")', 'Label("1080p60")', 'Text("👍")', 'Text("$a ${b("Save")}")',
    'Modifier.semantics { contentDescription = "Send" }', 'val a = "say \\"hi\\""', 'Text("// Save")', 'Text("\\u0053")', 'TextField(label = "Save")', 'Banner.error("Save")',
  ]);
  refused('swift', /text/, [
    'Text("Save")', 'Text("Save \\(name)")', 'Text("""\nSave\n""")', 'Text(#"Save"#)', 'Button("Send") { act() }', '.accessibilityLabel("Send")', 'Text("\\(name(of: "Save"))")', 'Text(verbatim: "a")', 'Text("\\u{53}")', 'Image("ic_bell", bundle: .module)',
  ]);
  // Values between signs are no text, nor are signs alone: the design draws ‹ → · + # as they are. Nor is a comment.
  allowed('kt', ['Text(Words.a5Continue())', 'Text("$a · ${b.name}")', 'Text("‹")', 'Text("")', '// Text("Save")\n/* "Save" /* nested "x" */ "y" */ Text(name)', "val c = '\"'; Text(name) // \"Save\"", 'Text("\\u00A0\\u2022")', 'staticCompositionLocalOf<Look> { error("no theme around this view") }']);
  allowed('swift', ['Text(Words.a5Continue())', 'Text("\\(a) · \\(b.name)")', 'Text("›")', '/// Says "Save".\nText(name)', 'Font.custom("JetBrainsMono-Regular", size: size)', 'Text("\\u{2022}\\u{00A0}")']);

  // The command names the file and the line, and leaves out what the generator wrote.
  const folder = mkdtempSync(join(tmpdir(), 'phone-sources-'));
  try {
    const run = (...args) => spawnSync(process.execPath, [fileURLToPath(new URL('./check-phone-sources.mjs', import.meta.url)), ...args], { encoding: 'utf8' });
    writeFileSync(join(folder, 'Good.swift'), 'Text(name)\n');
    assert.equal(run(folder).status, 0, run(folder).stderr);
    // Only the generator's own files are left out, not whatever stands in a folder of that name.
    mkdirSync(join(folder, 'Generated'));
    writeFileSync(join(folder, 'Generated', 'Words.swift'), 'let a = "Save"\n');
    assert.match(run(folder).stderr, /Words\.swift:1: a text/);
    rmSync(join(folder, 'Generated'), { recursive: true });
    writeFileSync(join(folder, 'Bad.kt'), 'val a = 1\n\nText("Save")\n');
    assert.equal(run(folder).status, 1);
    assert.match(run(folder).stderr, /Bad\.kt:3: a text/);
    // A folder that is not there, or holds no source, is no pass.
    assert.notEqual(run(join(folder, 'nowhere')).status, 0);
    mkdirSync(join(folder, 'empty'));
    assert.notEqual(run(join(folder, 'empty')).status, 0);
  } finally {
    rmSync(folder, { recursive: true });
  }
  assert.equal(spawnSync(process.execPath, [fileURLToPath(new URL('./check-phone-sources.mjs', import.meta.url))], { encoding: 'utf8' }).status, 0);
});

test('the call\'s test hooks are given by tests alone', () => {
  refused('kt', /test hook/, ['system.beforeAddCall = { gate.await() }', 'app.voice.system.startService = { _, _ -> }', 'fun f() { beforeAddCall={} }']);
  allowed('kt', ['internal var beforeAddCall: suspend () -> Unit = {}', 'internal var startService: (Context, Intent) -> Unit = { context, intent -> context.startForegroundService(intent) }', 'context.startService(intent)', 'val same = startService == other', '// beforeAddCall = {}']);
  assert.deepEqual(check('app.voice.system.beforeAddCall = { }', 'kt', { testCode: true }), []);
});

test('every phone source is read, by the rules of its place, and a new folder by all of them', () => {
  const root = fileURLToPath(new URL('..', import.meta.url));
  const all = ['clients/android', 'clients/ios'].flatMap((folder) => readdirSync(join(root, folder), { recursive: true }))
    .filter((path) => /\.(kt|swift)$/.test(path) && !/(?:^|[\\/])(?:\.|build[\\/])/.test(path));
  const { stdout } = spawnSync(process.execPath, [fileURLToPath(new URL('./check-phone-sources.mjs', import.meta.url))], { encoding: 'utf8' });
  assert.equal(stdout, `checked ${all.length - 8} phone sources, 0 findings\n`, 'all but the four files that the generator writes for the views of each phone');

  const android = 'clients/android/gallery/src/', ios = 'clients/ios/';
  for (const path of [`${android}main/kotlin/chat/dilla/gallery/families/Call.kt`, `${ios}Gallery/App/Probe.swift`, `${ios}ScreenModels/Sources/ScreenFixtures/Families/Call.swift`]) assert.equal(rulesOf(path), 'gallery', path);
  for (const path of [`${android}test/kotlin/chat/dilla/gallery/Sweep.kt`, 'clients/android/screens/src/main/kotlin/chat/dilla/model/Link.kt', `${ios}Gallery/SweepUITests/Page.swift`, `${ios}ScreenModels/Sources/ScreenModels/Shared.swift`, 'clients/android/app/src/main/kotlin/chat/dilla/app/Session.kt', 'clients/android/app/src/test/kotlin/chat/dilla/app/SessionTest.kt', 'clients/android/app/src/androidTest/kotlin/chat/dilla/app/Walk.kt', 'clients/android/engine/src/androidTest/kotlin/chat/dilla/engine/SmokeTest.kt']) assert.equal(rulesOf(path), 'code', path);
  for (const path of ['clients/android/app/src/main/kotlin/Main.kt', `${ios}App/Main.swift`, `${ios}DillaUI/Sources/DillaUI/Home/Home.swift`]) assert.equal(rulesOf(path), 'views', path);
});

test('rows get their keys in one place, which takes each only once', () => {
  for (const source of ['items(list, key = { it.id }) { a(it) }', 'itemsIndexed(list, { _, it -> it.id }, { _, _ -> Row::class }) { at, it -> a(it) }', 'items(list, contentType = { Row::class }) { a(it) }']) {
    assert.deepEqual(check(source, 'kt').map(({ what }) => what.split(':')[0]), ['rows with a key'], source);
    assert.deepEqual(check(source, 'kt', { keys: true }), [], source);
  }
  for (const source of ['items(group.emoji) { a(it) }', 'rows(once) { at, it -> a(it) }', 'item(key = Row::class) { a() }', 'listOfItems(3, true)', '// items(list, key = { it.id })']) assert.deepEqual(check(source, 'kt'), [], source);
  // Without the rest of what holds still, one that has gone would still be seen and pressed.
  assert.deepEqual(check('rows(still.once) { at, it -> a(it) }', 'kt').map(({ what }) => what.split(':')[0]), ['rows that hold still']);
  assert.deepEqual(check('rows(still) { at, it -> a(it) }', 'kt'), []);
  // One row with a key that comes from what it shows is the same, as soon as it stands in a loop.
  for (const source of ['item(group.name) { a() }', 'item(contentType = Row::class, key = group.name) { a() }', 'item(key) { a() }', 'item(key = "group $name") { a() }', 'item("group ${it.name}") { a() }']) assert.deepEqual(check(source, 'kt', { rules: 'views' }).map(({ what }) => what.split(':')[0]).filter((what) => what === 'rows with a key'), ['rows with a key'], source);
  for (const source of ['item { a() }', 'item(contentType = Row::class) { a() }', 'item(key = "last") { a() }', 'item(Group.People, contentType = Row::class) { a() }', 'MenuItem(name) { a() }']) assert.deepEqual(check(source, 'kt').filter(({ what }) => what.startsWith('rows with')), [], source);
  assert.deepEqual(['Lists.kt', 'Other.kt'].map((name) => keysRows(`clients/android/screens/src/main/kotlin/chat/dilla/components/${name}`)), [true, false]);
});

test('the gallery may invent texts and lengths, and nothing else', () => {
  assert.deepEqual(check('Text("Save", Modifier.padding(8.dp))', 'kt', { rules: 'gallery' }), []);
  assert.deepEqual(check('Text("Save").padding(8)', 'swift', { rules: 'gallery' }), []);
  for (const source of ['val a = Color.White', 'val a = Colors.text2', 'Modifier.clickable { open() }', 'println(name)', 'import java.net.URL']) assert.equal(check(source, 'kt', { rules: 'gallery' }).length, 1, source);
  for (const source of ['Text(name).font(.body)', 'let a = Colors.scrim', 'Row().onTapGesture { open() }', 'print(name)']) assert.equal(check(source, 'swift', { rules: 'gallery' }).length, 1, source);
});

test('both phones change the same colours and lengths for more contrast, under the same names', () => {
  const read = (path) => readFileSync(new URL(`../clients/${path}`, import.meta.url), 'utf8');
  const palette = (path, line) => Object.fromEntries([...read(path).matchAll(line)].map(([, name, more, usual]) => [name, `${more} else ${usual.replace(/^(?:Color)?\.(?:Transparent|clear)$/, 'nothing')}`.replace(/\b(\d+(?:\.\d+)?)\.dp\b/g, '$1')]));
  const android = palette('android/screens/src/main/kotlin/chat/dilla/design/Look.kt', /val (\w+): (?:Color|Dp) = if \(contrast\) ([\w.]+) else ([\w.]+)/g);
  const ios = palette('ios/DillaUI/Sources/DillaUI/Design/Look.swift', /(\w+) = contrast \? ([\w.]+) : ([\w.]+)/g);
  assert.ok(Object.keys(ios).length >= 10, JSON.stringify(ios));
  for (const [name, value] of Object.entries(ios)) assert.equal(android[name], value, name);
  // What has no place in the iPhone's palette yet. Empty when it has caught up.
  assert.deepEqual(Object.keys(android).filter((name) => !(name in ios)), ['decoration']);
});

test('a resource taken by hand is refused', () => {
  refused('kt', /resource/, [
    'Text(stringResource(id))', 'pluralStringResource(id, n)', 'colorResource(id)', 'dimensionResource(id)', 'val a = R.string.a5_continue', 'context.getString(R.plurals.n_files)', 'val c = R.color.ground', 'val d = chat.dilla.screens.R.dimen.gap',
  ]);
  allowed('kt', ['Icon(painterResource(Icons.bell), null)', 'val a = R.drawable.photo', 'val b = VoiceR.stringOf(a)', '// R.string.a']);
  // A preview gets none either.
  assert.equal(check('@Preview\n@Composable\nfun P() = Row(stringResource(R.string.a))\n', 'kt').length, 1);
});

test('a name for the code is no text', () => {
  allowed('kt', [
    'val a by animateFloatAsState(b, label = "x")', 'AnimatedContent(targetState = a, label = "tab") { b() }', 'val t = rememberInfiniteTransition(label = "ring")', 'item(key = "last") { a() }', 'item(contentType = "row") { a() }',
    'Modifier.layoutId("send")', 'val A = SemanticsPropertyKey<Boolean>("MayShorten")', 'val B = ContentType("2faAppOTPCode")', 'Modifier.testTag(tag = "send")', 'item(key = "last", contentType = "row") { a() }',
  ]);
  allowed('swift', ['.matchedGeometryEffect(id: "bar", in: space)', '.coordinateSpace(name: "list")', '.coordinateSpace(.named("list"))', '.id("end")']);
  // The names do not open the door for a text beside them.
  assert.equal(check('item(key = "last") { Text("Save") }', 'kt').length, 1);
  assert.equal(check('Text("Save").id("end")', 'swift').length, 1);
});

test('a colour in a view is refused', () => {
  refused('kt', /colour/, ['Box(Modifier.background(Color(0xFF08090B)))', 'val c = 0x99030406', 'Color(red = 1, green = 0, blue = 0)', 'val c = Color.White', 'Color.hsl(1f, 0f, 1f)', 'val c = MaterialTheme.colorScheme.primary']);
  refused('swift', /colour/, ['Color(red: 0, green: 0, blue: 1)', 'Color(.sRGB, white: 0)', '.foregroundStyle(Color.white)', '.fill(.red)', 'UIColor(white: 0, alpha: 1)',
    '.foregroundStyle(.secondary)', '.foregroundStyle(on ? .primary : Colors.text)', '.tint(.accentColor)', 'let c: Color = .red', 'let c: Color = .primary', 'Gradient(colors: [.black, .clear])', 'var c: Color { .red }', 'return .red',
    '.background(.ultraThinMaterial)', '.background(.thinMaterial)', '.background(.regularMaterial, in: shape)', '.background(.thickMaterial)', '.background(.ultraThickMaterial)', '.background(.bar)', 'let m = Material.regular']);
  allowed('kt', ['Modifier.background(Colors.ground)', 'Color.Transparent', 'val a: Color = Colors.text', 'Color.Unspecified', 'Colors.accent.copy(alpha = 0.5f)', 'val mask = 0xFF']);
  allowed('swift', ['.background(Colors.ground)', 'Color.clear', 'let a: Color', '.foregroundStyle(Colors.accent.opacity(0.5))', 'Button(kind: .primary)', '.buttonStyle(.secondary)', '.fill(paint.secondary)', 'tabs.bar', 'Tab(place: .bar)', 'if state == .red { a() }']);
});

test('a colour that changes with contrast is taken from the look', () => {
  const changing = ['text2', 'textBody', 'controlEdgePhone', 'controlEdgePhoneRaised', 'hairline2', 'hairline', 'scrim', 'chipOnPicture', 'icChipOnPicture', 'icTextQuiet'];
  refused('kt', /contrast/, changing.map((name) => `Box(Modifier.background(Colors.${name}))`));
  refused('swift', /contrast/, changing.map((name) => `.foregroundStyle(Colors.${name})`));
  refused('kt', /contrast/, ['val a = Colors\n    .text2']);
  refused('swift', /contrast/, ['.foregroundStyle(Colors\n  .text2)']);
  allowed('kt', ['Dilla.colors.text2', 'Colors.accent', 'Colors.text', 'Colors.scrimless']);
  allowed('swift', ['look.colors.textBody', 'Colors.accent', 'Colors.textStrong']);
  // The palette is built from them. Its files keep every other rule.
  const palette = ['clients/ios/DillaUI/Sources/DillaUI/Design/Look.swift', 'clients/android/screens/src/main/kotlin/chat/dilla/design/Look.kt'];
  for (const path of palette) assert.ok(buildsPalette(path), path);
  for (const path of ['clients/ios/DillaUI/Sources/DillaUI/Home/Look.swift', 'clients/android/screens/src/main/kotlin/chat/dilla/design/Theme.kt']) assert.ok(!buildsPalette(path), path);
  assert.deepEqual(check('val a = Colors.text2', 'kt', { palette: true }), []);
  assert.equal(check('val a = Color.White', 'kt', { palette: true }).length, 1);
});

test('a length that changes with contrast is taken from the look', () => {
  const changing = ['speakingRing', 'icSpeakingRing', 'icFieldBorder', 'icMentionUnderline', 'icSelectedEdge'];
  refused('kt', /a length that changes with contrast/, [...changing.map((name) => `Box(Modifier.border(Sizes.${name}, edge))`), 'val a = Sizes\n    .speakingRing']);
  refused('swift', /a length that changes with contrast/, changing.map((name) => `.stroke(edge, lineWidth: Sizes.${name})`));
  allowed('kt', ['Modifier.padding(Sizes.speakingRingGap)', 'look.sizes.speakingRing', 'Sizes.iconSmall', 'Sizes.dash']);
  assert.deepEqual(check('val a = if (contrast) Sizes.icSpeakingRing else Sizes.speakingRing', 'kt', { palette: true }), []);
});

test('the mark of a camera is drawn as “cam” and said as “camera”', () => {
  refused('kt', /camera/, ['DillaText(Words.voiceRoomCam(), Type.mark)', 'val word = Words.voiceRoomCam()', 'Row(Modifier.a(Words.voiceCameraOn())) { Mark(Words.voiceRoomCam()) }']);
  refused('swift', /camera/, ['Text(Words.voiceRoomCam())', 'let word = Words.voiceRoomCam()']);
  allowed('kt', ['Mark(Words.voiceRoomCam(), spoken = Words.voiceCameraOn())', 'Mark(if (live) { Words.voiceRoomLive() } else { Words.voiceRoomCam() }, Words.voiceCameraOn())', 'Mark(Words.voiceRoomLive())']);
  allowed('swift', ['Mark(Words.voiceRoomCam(), spoken: Words.voiceCameraOn())']);
});

test('a length other than 0 and 1 is refused', () => {
  refused('kt', /length/, ['Modifier.padding(8.dp)', 'fontSize = 14.sp', 'val a = 2.5.dp', 'Dp(8f)', '(-20).dp', 'letterSpacing = 0.1.em', 'val a = 8f.dp', 'height(if (big) 1.dp else 12.dp)',
    'Dp(value = 8f)', '(8 * n).dp', '(n * 8).dp', '(n + 8).sp', '8.toDp()', '(8 * n).toDp()', '14f.toSp()', 'Stroke(width = 4f)', 'Stroke(4f)', 'CornerRadius(12f)', 'CornerRadius(x = 12f)', 'RoundedCornerShape(12f)', 'RoundedCornerShape(topStart = 12f)']);
  refused('swift', /length/, [
    '.padding(8)', '.padding(.horizontal, 8)', '.frame(width: 44)', 'VStack(spacing: 2.5) {', '.font(.system(size: 14))', '.frame(minHeight: big ? 64 : 0)', 'let gap: CGFloat = 8', 'CGFloat(8)',
    'RoundedRectangle(cornerRadius: 6)', '.offset(x: -3)', 'EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 1)', '.stroke(edge, lineWidth: 2)', 'Spacer(minLength: 12)', 'CGSize(width: 0, height: 8)', 'let gap = 8 as CGFloat',
    '.presentationDetents([.height(236)])', '.padding(.init(top: 8, leading: 16, bottom: 8, trailing: 16))', 'UnevenRoundedRectangle(topLeadingRadius: 16)', 'RectangleCornerRadii(topLeading: 16)', 'GridItem(.fixed(44))', 'GridItem(.adaptive(minimum: 80))', '.safeAreaPadding(8)',
    'var height: CGFloat { 44 }', 'func gap() -> CGFloat { 44 }', '.frame(height: min(236, h))', '.frame(height: max(h, big ? 64 : 0))',
  ]);
  allowed('kt', ['Modifier.padding(Sizes.marginRow)', '0.dp', '1.dp', 'maxLines = 2', 'Sizes.fieldGap * 2', 'weight(2f)', 'val a = list[3].dp', '(Sizes.gap.value * n).dp', 'rows.take(3).size.toDp()', 'Stroke(width = Sizes.ring.toPx())', 'Stroke(width = a, miter = 4f)', 'RoundedCornerShape(percent = 50)', 'RoundedCornerShape(Sizes.radiusRow)']);
  allowed('swift', [
    '.padding(Sizes.marginRow)', '.frame(width: 0, height: 1)', '.lineLimit(2)', '.frame(width: Sizes.stageWidth / 2)', '.frame(height: Sizes.tabs * 1.5)', '.opacity(0.5)', 'VStack(spacing: 0) {',
    '.frame(width: rows.prefix(3).count > 2 ? Sizes.tabs : 0)', 'let n: Int = 8', '.padding(insets[2])',
    '.presentationDetents([.height(Sizes.stage)])', 'var height: CGFloat { rows.count > 2 ? Sizes.tabs : 0 }', '.frame(height: min(Sizes.stage, h))', 'var n: Int { 44 }', '.font(style.font)',
  ]);
});

test("a text style of the system's is refused", () => {
  refused('swift', /style/, ['.font(.body)', '.font(.title3)', '.font(.system(.body))', 'let f = Font.headline']);
  allowed('swift', ['.font(Type.body.font)', '.font(.custom(name, size: size))', 'Font.custom(name, size: size)']);
});

test('a tap without a role is refused', () => {
  refused('kt', /role/, [
    'Box(Modifier.clickable { open() })', 'Box(Modifier.clickable(enabled = a) { open() })', 'Box(Modifier.clickable(onClick = open))', 'Box(Modifier.combinedClickable(onLongClick = b) { open() })',
    'Box(Modifier.pointerInput(Unit) { detectTapGestures { open() } })', 'Box(Modifier.pointerInput(Unit) { detectTapGestures(onTap = { open() }) })',
    'Box(Modifier.clickable(role = null) { open() })', 'Box(Modifier.toggleable(value = on, onValueChange = set))', 'Box(Modifier.toggleable(on) { set(it) })', 'Box(Modifier.selectable(selected = on, onClick = pick))',
    'fun Modifier.tap() = clickable { open() }', 'Box(Modifier.clickable(role = (null)) { open() })', 'val tap = Modifier::clickable',
  ]);
  refused('swift', /role/, ['.onTapGesture { open() }', '.onTapGesture(count: 1, perform: open)', '.gesture(TapGesture().onEnded { open() })', '.gesture(SpatialTapGesture().onEnded { open(at: $0.location) })', '.gesture(TapGesture.init().onEnded { open() })', 'let tap: TapGesture = .init()']);
  // A long press has no role to give: what it does needs a twin that is spoken.
  refused('swift', /a long press .*T-413/, ['.onLongPressGesture { open() }', '.gesture(LongPressGesture().onEnded { _ in open() })', '.gesture(LongPressGesture.init().onEnded { _ in open() })']);
  allowed('swift', ['.onLongPressGesture { open() } // no role: “Message actions” is a spoken action of the row']);
  allowed('kt', [
    'import androidx.compose.foundation.clickable\nimport androidx.compose.foundation.gestures.detectTapGestures', 'Box(Modifier.clickable(role = Role.Button) { open() })', 'Box(Modifier.clickable(onClickLabel = Words.open()) { open() })',
    'Box(Modifier.clickable(a, null, true, null, Role.Button) { open() })', 'Box(Modifier.pointerInput(Unit) { detectDragGestures { a() } })', 'val clickable = true',
    'Box(Modifier.toggleable(value = on, role = Role.Switch, onValueChange = set))', 'Box(Modifier.selectable(on, true, Role.RadioButton) { pick() })', 'Column(Modifier.selectableGroup()) { rows() }', 'if (selectable) { a() }',
    'fun Modifier.clickable(open: () -> Unit) = then(Tap(open))', 'fun <T : Any> Modifier.selectable(value: T) = then(Pick(value))', 'fun Modifier.Companion.clickable(open: () -> Unit) = then(Tap(open))',
  ]);
  allowed('swift', ['Button(action: open) { row }', '.gesture(DragGesture().onEnded { close() })']);
  // With its reason, on the line or on the one above.
  allowed('kt', ['Box(Modifier.clickable { close() }) // no role: the sheet has its own Close', '// no role: the sheet has its own Close\nBox(Modifier.clickable { close() })']);
  allowed('swift', ['.onTapGesture { close() } // no role: the sheet has its own Close']);
  // One reason, one line of taps: what stands behind the tap above is that tap's own.
  assert.deepEqual(check('Box(Modifier.clickable { close() }) // no role: the sheet has its own Close\nBox(Modifier.clickable { open() })', 'kt').map(({ line }) => line), [2]);
  // A comment without the word or without the reason is none.
  refused('kt', /role/, ['Box(Modifier.clickable { close() }) // the sheet has its own Close', 'Box(Modifier.clickable { close() }) // no role:']);
  // And the reason covers this rule alone.
  assert.deepEqual(check('Box(Modifier.clickable { a("Save") }) // no role: the sheet has its own Close', 'kt').map(({ what }) => what.slice(0, 6)), ['a text']);
});

test('a log call is refused', () => {
  refused('kt', /log/, ['Log.d(TAG, name)', 'println(name)', 'print(name)', 'val l = Logger.getLogger(name)', 'android.util.Log.e(a, b)', 'error.printStackTrace()', 'System.err.write(a)']);
  refused('swift', /log/, ['print(name)', 'os_log(a)', 'let l = Logger()', 'NSLog(a)', 'debugPrint(name)', 'dump(state)']);
  allowed('kt', ['Dialog.show()', 'blueprint(name)', 'val login = Login.start(name)', 'Words.printStatus()']);
  allowed('swift', ['fingerprint(of: a)', 'Catalog.first', 'model.print']);
  // Where only this rule and the next hold, a text is no matter.
  assert.deepEqual(check('enum A: String { case a = "one" }', 'swift', { rules: 'code' }), []);
  assert.equal(check('print("one")', 'swift', { rules: 'code' }).length, 1);
});

test('the app logs through Diag alone: a code, in a debug build (phone voice plan, section 6)', () => {
  const app = { rules: rulesOf('clients/android/app/src/main/kotlin/chat/dilla/app/Session.kt') };
  const ios = { rules: rulesOf('clients/ios/App/Dilla/Root.swift') };
  // In the app's own files every log call is refused: Kotlin Log, println, Timber; Swift print, os_log, Logger, NSLog.
  for (const source of ['Log.d("dilla", channelId)', 'println(name)', 'Timber.d(name)', 'android.util.Log.i(a, b)']) {
    const found = check(source, 'kt', app);
    assert.equal(found.length, 1, source);
    assert.match(found[0].what, /log call.*Diag/, source);
  }
  for (const source of ['print(name)', 'os_log("%@", name)', 'Logger().info("\\(id)")', 'NSLog(name)']) {
    const found = check(source, 'swift', ios);
    assert.ok(found.some(({ what }) => /log call/.test(what)), `${source}: ${JSON.stringify(found)}`);
  }
  // A call of Diag names a code and nothing else.
  assert.deepEqual(check('Diag.note(DiagCode.VoiceJoinFailed)', 'kt', app), []);
  assert.deepEqual(check('Diag.note(.voiceJoinFailed)', 'swift', { rules: 'code' }), []);
  for (const [source, language] of [['Diag.note(DiagCode.valueOf(name))', 'kt'], ['Diag.note(code(channelId))', 'kt'], ['Diag.note(DiagCode(rawValue: name)!)', 'swift']]) {
    assert.ok(check(source, language, { rules: 'code' }).some(({ what }) => /Diag\.note takes a DiagCode/.test(what)), source);
  }
  // Diag itself: the real ones pass, and each way out of the rules is refused.
  assert.deepEqual([...DIAG], ['clients/android/app/src/main/kotlin/chat/dilla/app/Diag.kt', 'clients/ios/App/Dilla/Diag.swift']);
  const root = fileURLToPath(new URL('..', import.meta.url));
  const [kt, swift] = [...DIAG].map((path) => readFileSync(join(root, path), 'utf8'));
  const diag = (source, language) => check(source, language, { rules: 'code', diag: true }).map(({ what }) => what);
  assert.deepEqual(diag(kt, 'kt'), []);
  assert.deepEqual(diag(swift, 'swift'), []);
  const wrong = (source, language, what) => assert.ok(diag(source, language).some((w) => what.test(w)), `${what}: ${source}`);
  wrong(kt.replace('if (BuildConfig.DEBUG) Log.d', 'Log.d'), 'kt', /outside the debug build/);
  // Review of E3+L1 (I1): a log switched at run time is refused, in each of the ways found passing a runtime switch.
  const switched = kt.replace('object Diag {', 'object Diag {\n    @Volatile\n    private var on = false\n\n    fun start(debuggable: Boolean) {\n        on = debuggable\n    }\n');
  wrong(switched, 'kt', /state in Diag/);
  wrong(switched, 'kt', /takes a DiagCode/);
  wrong(switched.replace('private var on = false', 'private var on = true'), 'kt', /state in Diag/);
  wrong(switched.replace('if (BuildConfig.DEBUG) Log.d', 'if (on) Log.d'), 'kt', /outside the debug build/);
  wrong(kt.replace('if (BuildConfig.DEBUG) Log.d("dilla", code.name)', 'if (on) {}; Log.d("dilla", code.name)'), 'kt', /outside the debug build/);
  wrong(kt.replace('if (BuildConfig.DEBUG) Log.d("dilla", code.name)', 'if (BuildConfig.DEBUG) {}; Log.d("dilla", code.name)'), 'kt', /outside the debug build/);
  wrong(kt.replace('if (BuildConfig.DEBUG)', 'if ((flags and ApplicationInfo.FLAG_DEBUGGABLE) != 0)'), 'kt', /state in Diag/);
  assert.ok(check('Diag.start(true)', 'kt', app).some(({ what }) => /nothing but note/.test(what)));
  assert.ok(check('Diag.start(true)', 'swift', { rules: 'code' }).some(({ what }) => /nothing but note/.test(what)));
  // Review of E3+L1 (M2): Diag's own log says the code's name and nothing else.
  wrong(kt.replace('code.name)', 'code.name + channelId)'), 'kt', /saying more than the code/);
  wrong(kt.replace('Log.d("dilla", code.name)', 'Log.d("dilla", "$code")'), 'kt', /saying more than the code/);
  wrong(swift.replace('code.rawValue, privacy: .public', 'name, privacy: .public'), 'swift', /saying more than the code/);
  wrong(swift.replace('code.rawValue, privacy: .public)', 'code.rawValue, privacy: .public) \\(id)'), 'swift', /saying more than the code/);
  wrong(swift.replace('enum Diag {', 'enum Diag {\n    static var on = false'), 'swift', /state in Diag/);
  wrong(kt.replace('fun note(code: DiagCode)', 'fun note(code: DiagCode, name: String)'), 'kt', /takes a DiagCode/);
  wrong(kt.replace('fun note(code: DiagCode)', 'fun note(text: String)'), 'kt', /takes a DiagCode/);
  wrong(kt.replace('enum class DiagCode {', 'enum class DiagCode(val text: String) {'), 'kt', /holds a value/);
  wrong(kt.replace('enum class DiagCode', 'enum class Codes'), 'kt', /without its DiagCode/);
  wrong(swift.replace('#if DEBUG', '#if true'), 'swift', /outside the debug build/);
  wrong(swift.replace('static func note(_ code: DiagCode)', 'static func note(_ text: String)'), 'swift', /takes a DiagCode/);
  wrong(swift.replace('case audioRouteChanged', 'case audioRouteChanged(String)'), 'swift', /holds a value/);
  wrong(`${swift}\nfunc more() { print("x") }\n`, 'swift', /outside the debug build/);
});

test('a network import is refused', () => {
  refused('kt', /network/, ['import java.net.URL', 'import okhttp3.OkHttpClient', 'val a = java.net.Socket()', 'import javax.net.ssl.SSLSocket', 'import io.ktor.client.HttpClient', 'import android.webkit.WebView']);
  refused('swift', /network/, ['import Network', '@preconcurrency import Network', 'URLSession.shared.data(from: a)', 'let r = URLRequest(url: a)', 'import WebKit', 'AsyncImage(url: a)']);
  allowed('kt', ['import chat.dilla.model.NetworkState', 'val okhttps = a']);
  allowed('swift', ['case localNetwork', 'NetworkRow()', '// import Network']);
});

test('what tells the phone which file plays, or keeps it, is refused', () => {
  refused('kt', /tells the phone/, ['val s = MediaSession(context, name)', 'import androidx.media3.session.MediaSessionService', 'class A : MediaLibraryService.MediaLibrarySession.Callback', 'Notification.MediaStyle()', 'val c = SimpleCache(a, b)', 'import coil3.compose.AsyncImage', 'import com.bumptech.glide.Glide', 'import com.squareup.picasso.Picasso', 'val c = CacheDataSource.Factory()', 'context.getSystemService(DownloadManager::class.java)', 'val c = MediaController.Builder(a)',
    'PlayerNotificationManager.Builder(a, 1, b)', 'activity.enterPictureInPictureMode(params)', 'val p = PictureInPictureParams.Builder()', 'import com.facebook.drawee.view.SimpleDraweeView', 'import com.facebook.fresco.vito.Vito', 'import com.facebook.imagepipeline.core.ImagePipeline', 'class A : DownloadService(1)']);
  refused('swift', /tells the phone/, ['let v = AVPlayerViewController()', 'VideoPlayer(player: a)', 'MPNowPlayingInfoCenter.default()', 'MPRemoteCommandCenter.shared()', 'v.updatesNowPlayingInfoCenter = true', 'URLCache.shared', 'AVAssetDownloadTask()', 'import Kingfisher', 'import SDWebImageSwiftUI', 'import NukeUI', 'let p = AVPictureInPictureController(playerLayer: a)', 'v.allowsPictureInPicturePlayback = true', 'v.canStartPictureInPictureAutomaticallyFromInline = true']);
  allowed('kt', ['val media = MediaStep.Stopped', 'import chat.dilla.model.MediaKind', '// MediaSession: never']);
  allowed('swift', ['v.updatesNowPlayingInfoCenter = false', 'v.allowsPictureInPicturePlayback = false', 'let player = AVPlayer(playerItem: a)', '// no VideoPlayer']);
  assert.equal(check('val s = MediaSession(a)', 'kt', { rules: 'code' }).length, 1);
});

test('no setting of an app brings such a player or loader, or lets sound go on in the background', () => {
  const settings = (name, text) => checkSettings(text, name).map(({ line }) => line);
  const artifacts = ['androidx.media3:media3-session:1.8.0', 'androidx.media3:media3-ui:1.8.0', 'androidx.media:media:1.7.0', 'com.facebook.fresco:fresco:3.6.0', 'io.coil-kt.coil3:coil-compose:3.3.0', 'com.github.bumptech.glide:glide:5.0.0', 'com.squareup.picasso:picasso:2.8'];
  for (const artifact of artifacts) {
    assert.deepEqual(settings('build.gradle.kts', `dependencies {\n    implementation("${artifact}")\n}`), [2], artifact);
    assert.deepEqual(settings('build.gradle', `dependencies {\n    implementation '${artifact}'\n}`), [2], artifact);
    assert.deepEqual(settings('libs.versions.toml', `[libraries]\na = { module = "${artifact.split(':').slice(0, 2).join(':')}", version = "1" }`), [2], artifact);
  }
  assert.deepEqual(settings('build.gradle.kts', '// media3-session: never\n/* fresco */\nimplementation("androidx.media3:media3-exoplayer:1.8.0")\nmaven("https://maven.example/fresco-free")'), []);
  for (const name of ['onevcat/Kingfisher.git', 'SDWebImage/SDWebImageSwiftUI', 'kean/Nuke']) assert.deepEqual(settings('Package.swift', `let a = 1\n.package(url: "https://github.com/${name}", from: "8.0.0")`), [2], name);
  const plist = (modes) => `<plist><dict>\n<key>UIBackgroundModes</key>\n<array>${modes.map((mode) => `<string>${mode}</string>`).join('\n')}</array>\n<key>A</key><string>audio</string></dict></plist>`;
  assert.deepEqual([['audio'], ['fetch', 'audio'], ['fetch'], []].map((modes) => settings('Info.plist', plist(modes)).length), [1, 1, 0, 0]);
  assert.deepEqual(settings('Info.plist', '<!-- <key>UIBackgroundModes</key><array><string>audio</string></array> -->'), []);
  // The gallery's Info.plist is made from here.
  for (const modes of ['[audio]', '[fetch, audio]', '\n  - fetch\n  - audio', '\n  - "audio"']) assert.deepEqual(settings('project.yml', `a: 1\nUIBackgroundModes: ${modes}\nb: 2`), [2], modes);
  assert.deepEqual(settings('project.yml', 'INFOPLIST_KEY_UIBackgroundModes: audio'), [1]);
  assert.deepEqual(settings('project.yml', '# UIBackgroundModes: [audio]\nUIBackgroundModes: [fetch]\nname: audio'), []);
  // The iPhone app's own: a voice call goes on in the background (its players stay refused by their own rule). No other target's.
  const targets = (dilla, host) => `targets:\n  Dilla:\n    info:\n      properties:\n        UIBackgroundModes: [${dilla}]\n  TestHost:\n    info:\n      properties:\n        UIBackgroundModes: [${host}]\n`;
  assert.deepEqual(settings('clients/ios/App/project.yml', targets('audio', 'fetch')), [], 'the app that ships');
  assert.deepEqual(settings('clients/ios/App/project.yml', targets('fetch', 'audio')), [9], 'no other target block of the project (the test host reads Dilla/Info.plist, never archived)');
  assert.deepEqual(settings('clients/ios/App/project.yml', 'a: 1\nUIBackgroundModes: [audio]'), [2], 'outside the Dilla target');
  assert.deepEqual(settings('clients/ios/App/Dilla/Info.plist', plist(['audio'])), []);
  assert.deepEqual(settings('clients/ios/Gallery/project.yml', 'a: 1\nUIBackgroundModes: [audio]'), [2]);
  // voip (CallKit refuses a call request of an app without it) by the same rule: the Dilla target's alone.
  assert.deepEqual([['voip'], ['fetch', 'voip'], ['audio', 'voip']].map((modes) => settings('Info.plist', plist(modes)).length), [1, 1, 1]);
  for (const modes of ['[voip]', '[fetch, voip]', '\n  - fetch\n  - voip', '\n  - "voip"']) assert.deepEqual(settings('project.yml', `a: 1\nUIBackgroundModes: ${modes}\nb: 2`), [2], modes);
  assert.deepEqual(settings('clients/ios/App/project.yml', targets('audio, voip', 'fetch')), [], 'the app that ships, with CallKit');
  assert.deepEqual(settings('clients/ios/App/project.yml', targets('audio', 'voip')), [9], 'voip in the test host');
  assert.deepEqual(settings('clients/ios/App/project.yml', 'a: 1\nUIBackgroundModes: [voip]'), [2], 'voip outside the Dilla target');
  assert.deepEqual(settings('clients/ios/App/Dilla/Info.plist', plist(['audio', 'voip'])), []);
  assert.deepEqual(settings('project.yml', '# UIBackgroundModes: [voip]\nUIBackgroundModes: [fetch]\nname: voip'), []);
  assert.deepEqual(settings('AndroidManifest.xml', '<service\n android:name=".A"\n android:foregroundServiceType="mediaPlayback" />'), [3]);
  assert.deepEqual(settings('AndroidManifest.xml', '<service android:name=".VoiceCallService" android:foregroundServiceType="microphone" />'), []);
  assert.deepEqual(settings('AndroidManifest.xml', '<service android:foregroundServiceType="microphone" />'), [1], 'the microphone in the background is the call\'s service alone');
  assert.deepEqual(settings('AndroidManifest.xml', '<activity\n android:supportsPictureInPicture="true" />'), [2]);
  assert.deepEqual(settings('AndroidManifest.xml', '<activity android:supportsPictureInPicture="false" />'), []);
});

test('the settings of the apps are read from their folders', () => {
  const folder = mkdtempSync(join(tmpdir(), 'phone-settings-'));
  try {
    mkdirSync(join(folder, 'build'));
    writeFileSync(join(folder, 'A.kt'), 'val a = 1\n');
    const run = () => spawnSync(process.execPath, [fileURLToPath(new URL('./check-phone-sources.mjs', import.meta.url)), folder], { encoding: 'utf8' });
    writeFileSync(join(folder, 'build', 'build.gradle.kts'), 'implementation("com.facebook.fresco:fresco:3.6.0")\n');
    assert.equal(run().status, 0);
    for (const [name, text] of [['build.gradle.kts', 'implementation("com.facebook.fresco:fresco:3.6.0")'], ['libs.versions.toml', 'a = "com.facebook.fresco:fresco:3.6.0"'], ['Info.plist', '<key>UIBackgroundModes</key><array><string>audio</string></array>'], ['project.yml', 'UIBackgroundModes: [audio]'], ['Package.swift', '.package(url: "https://github.com/kean/Nuke", from: "12.0.0")'], ['AndroidManifest.xml', '<a android:foregroundServiceType="mediaPlayback" />']]) {
      writeFileSync(join(folder, name), text);
      const { status, stderr } = run();
      assert.equal(status, 1, name);
      assert.match(stderr, /tells the phone|in the background/, name);
      rmSync(join(folder, name));
    }
  } finally { rmSync(folder, { recursive: true }); }
});

test('a preview and a test tag are allowed', () => {
  allowed('kt', [
    'Modifier.testTag("send")', '@Preview(name = "Large", fontScale = 2f)\n@Composable\nprivate fun P() {\n  if (a) { Text("Save") }\n  Box(Modifier.size(8.dp))\n}\n',
    '@Suppress("UNUSED_PARAMETER")\nfun a() = b()', '@Preview\n@Composable\nprivate fun P() = Row("Save")\n',
  ]);
  allowed('swift', ['.accessibilityIdentifier("send")', '#Preview("Large") {\n  Row { Text("Save") }.padding(8)\n}\n', '#Preview {\n  Text("Save")\n}', 'struct P: PreviewProvider {\n  static var previews: some View { Text("Save") }\n}']);
  // What stands after a preview is a view again.
  const after = check('@Preview\n@Composable\nfun P() {\n  Text("Save")\n}\n\n@Composable\nfun Q() {\n  Text("Send")\n}\n', 'kt');
  assert.deepEqual(after.map(({ line }) => line), [9]);
  assert.deepEqual(check('#Preview {\n  Text("Save")\n}\nText("Send")\n', 'swift').map(({ line }) => line), [4]);
  assert.deepEqual(check('@Preview\n@Composable\nfun P() = Row("Save")\n\nfun q() = Text("Send")\n', 'kt').map(({ line }) => line), [5]);
  // A preview's value for a parameter makes no preview.
  assert.deepEqual(check('@Composable\nfun Row(@PreviewParameter(P::class) a: A) = Box(a)\n\nfun q() = Text("Send")\n', 'kt').map(({ line }) => line), [4]);
  // A tag does not hide the text beside it, and a preview may not log.
  assert.equal(check('Text("Save", Modifier.testTag("send"))', 'kt').length, 1);
  assert.equal(check('#Preview { print(a) }', 'swift').length, 1);
});

test('what a tool makes for one person or one Mac is refused in git', () => {
  const made = [
    'clients/ios/Gallery/Gallery.xcodeproj/project.xcworkspace/xcuserdata/someone.xcuserdatad/UserInterfaceState.xcuserstate',
    'clients/ios/DillaUI/.swiftpm/xcode/xcuserdata/someone.xcuserdatad/xcschemes/xcschememanagement.plist',
    'clients/ios/Gallery/Gallery.xcodeproj/project.pbxproj',
    'clients/ios/Gallery/App/Info.plist',
    'clients/ios/Other/State.xcuserstate',
  ];
  const kept = ['clients/ios/Gallery/project.yml', 'clients/ios/Gallery/App/GalleryApp.swift', 'clients/ios/DillaUI/Package.swift', 'clients/android/gallery/build.gradle.kts', ''];
  assert.deepEqual(madeByATool([...made, ...kept]), made);
});

test("a window's cover has one owner", () => {
  for (const source of ['window.addFlags(WindowManager.LayoutParams.FLAG_SECURE)', 'DialogProperties(securePolicy = SecureFlagPolicy.SecureOn)', 'surfaceView.setSecure(true)', 'activity.setRecentsScreenshotEnabled(false)', 'window.addFlags(0x2000)', 'window.setFlags(8192, 8192)', 'window.clearFlags(0X2000)', 'window.attributes = window.attributes.apply { flags = flags or 8192 }']) {
    assert.ok(check(source, 'kt', { rules: 'code' }).some(({ what }) => what.startsWith("the window's cover by hand")), source);
    assert.deepEqual(check(source, 'kt', { rules: 'code', ownsSecure: true }), [], source);
  }
  for (const source of ['intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)', 'intent.setFlags(0)', 'val size = 8192', 'window.addFlags(0x20000)']) assert.deepEqual(check(source, 'kt', { rules: 'code' }), [], source);
});

test('nothing of the app is on the lock screen or in a notification before M4', () => {
  for (const source of ['activity.setShowWhenLocked(true)', 'window.addFlags(FLAG_TURN_SCREEN_ON)', 'NotificationCompat.Builder(context, "calls")', 'Notification.Builder(context, id)', 'builder.setFullScreenIntent(intent, true)', 'NotificationCompat.CallStyle.forIncomingCall(a, b, c)', 'class Calls : ConnectionService()', 'val telecom = getSystemService(TelecomManager::class.java)', 'PhoneAccount.builder(handle, label)', 'import androidx.core.telecom.CallsManager', 'startForeground(1, n)', 'val view = RemoteViews(pkg, layout)', 'channel.setLockscreenVisibility(v)', 'builder.setVisibility(VISIBILITY_PUBLIC)']) {
    assert.ok(check(source, 'kt', { rules: 'code' }).some(({ what }) => what.startsWith('the lock screen or a notification')), source);
  }
  for (const source of ['let center = UNUserNotificationCenter.current()', 'let provider = CXProvider(configuration: c)', 'let config = CXProviderConfiguration()', 'let controller = CXCallController()', 'import ActivityKit', 'UIApplication.shared.registerForRemoteNotifications()', 'let registry = PKPushRegistry(queue: nil)']) assert.ok(check(source, 'swift', { rules: 'code' }).some(({ what }) => what.startsWith('the lock screen or a notification')), source);
  assert.deepEqual(checkSettings('<activity android:showWhenLocked="true" />', 'AndroidManifest.xml').length, 1);
  assert.deepEqual(checkSettings('<activity android:showWhenLocked="false" />', 'AndroidManifest.xml'), []);
  assert.deepEqual(checkSettings('<activity android:showOnLockScreen="true" />', 'AndroidManifest.xml').length, 1);
  assert.deepEqual(checkSettings('<activity android:showForAllUsers="true" />', 'AndroidManifest.xml').length, 1);
  // An activity that others may start stays out of tasks that other apps may join.
  assert.deepEqual(checkSettings('<application>\n<activity android:name=".Main" android:exported="true" android:launchMode="singleTask">', 'AndroidManifest.xml'), [{ line: 2, what: checkSettings('<activity android:exported="true">', 'AndroidManifest.xml')[0].what }]);
  assert.deepEqual(checkSettings('<application android:taskAffinity="">\n<activity android:exported="true">', 'AndroidManifest.xml'), []);
  assert.deepEqual(checkSettings('<application>\n<activity android:taskAffinity="" android:exported="true">', 'AndroidManifest.xml'), []);
  assert.deepEqual(checkSettings('<application>\n<activity android:exported="false">', 'AndroidManifest.xml'), []);
  assert.deepEqual(checkSettings('<application>\n<!-- <activity android:exported="true"> -->', 'AndroidManifest.xml'), []);
  assert.ok(check('class Service: UNNotificationServiceExtension {}', 'swift', { rules: 'code' }).some(({ what }) => what.startsWith('the lock screen or a notification')));
  assert.deepEqual(check('val CXY = 1', 'swift', { rules: 'code' }), []);
  // The voice call's CallKit, in its one file: the system's call, with the one generic name and nothing of a channel, a server or a person.
  const callKit = 'let c = CXProviderConfiguration(); let provider = CXProvider(configuration: c)\nlet handle = CXHandle(type: .generic, value: Self.name)\nupdate.localizedCallerName = Self.name\nc.includesCallsInRecents = false\nc.supportsVideo = false';
  assert.deepEqual(check(callKit, 'swift', { rules: 'code', callKit: true }), []);
  assert.ok(check(callKit, 'swift', { rules: 'code' }).length > 0, 'CallKit anywhere else');
  const ck = (wrong) => check(`${callKit}\n${wrong}`, 'swift', { rules: 'code', callKit: true }).filter(({ what }) => what.startsWith('CallKit')).map(({ line }) => line);
  for (const wrong of ['CXHandle(type: .generic, value: room.title)', 'update.localizedCallerName = person.name', 'c.includesCallsInRecents = true', 'c.supportsVideo = true', 'c.supportsVideo = on',
    'CXHandle(type: .phoneNumber, value: Self.name)', 'CXHandle.init(type: .generic, value: room.title)', 'let h: CXHandle = .init(type: .generic, value: room.title)',
    'update.localizedCallerName = Self.name + room.title', 'update[keyPath: \\.localizedCallerName] = room.title', 'let c = CXProviderConfiguration(localizedName: room.title)',
    'start.contactIdentifier = person.id', 'start.isVideo = true', 'update.hasVideo = true', 'update.remoteHandle = handle', 'let s = CXStartCallAction(call: id, handle: h)',
    'typealias Update = CXCallUpdate', 'let name = room.title', 'func f(name: String) {}', 'list.map { name in name }'])
    assert.deepEqual(ck(wrong), [6], wrong);
  assert.deepEqual(ck('update.localizedCallerName = Self.name;'), [], 'the constant, ended');
  assert.deepEqual(ck('private static let name = Words.callsystemDillaVoice()'), [], 'the one name, the design\'s word');
  // The re-review's probes: a name made of more, a line that goes on, a second configuration, the system's pictures and sounds.
  for (const wrong of ['private static let name = Words.callsystemDillaVoice() + Self.room', 'private static let name = Words.callName()',
    'c.iconTemplateImageData = data', 'c.ringtoneSound = "ring.caf"', 'provider.configuration = other'])
    assert.deepEqual(ck(wrong), [6], wrong);
  assert.deepEqual(ck('update.localizedCallerName = Self.name\n  + Self.room'), [6], 'a line that goes on');
  assert.deepEqual(ck('let start = CXStartCallAction(call: id, handle: CXHandle(type: .generic, value: Self.name)\n  .appending(room))'), [6], 'a call that goes on');
  assert.deepEqual(ck('let other = CXProviderConfiguration()'), [6], 'one configuration only: the other may have Recents on');
  // The file is pinned: any other text than the reviewed one is refused, whatever the rules above let through.
  const file = readFileSync(new URL('../clients/ios/App/Dilla/Voice/CallKitSystem.swift', import.meta.url), 'utf8');
  assert.equal(isPinnedCallKit(file), true);
  assert.equal(isPinnedCallKit(file.replaceAll('\n', '\r\n')), true, 'line endings are not content');
  assert.equal(isPinnedCallKit(file + '\n// x'), false);
  // In the whole app: CallKit from its one file only, and nothing that reaches a property or a class by its name.
  for (const reached of ['import CallKit', 'u.setValue(x, forKey: "localizedCallerName")', 'let v = u.value(forKey: "k")', 'let s = NSSelectorFromString("a")', 'let c = NSClassFromString("CXCallUpdate")', 'o.perform(#selector(f))', 'o.perform(Selector(("f")))'])
    assert.ok(check(reached, 'swift', { rules: 'code', app: true }).some(({ what }) => what.startsWith('the app')), reached);
  assert.deepEqual(check('w.system.perform(.end(id))', 'swift', { rules: 'code', app: true }), [], 'a method of its own named perform');
  assert.deepEqual(check(callKit.replace('c.includesCallsInRecents = false', 'c.maximumCallGroups = 1'), 'swift', { rules: 'code', callKit: true }).filter(({ what }) => what.startsWith('CallKit')).length, 1, 'Recents are on unless turned off');
  // Elsewhere nothing reaches what CallKit shows, not even through a name of another.
  for (const elsewhere of ['update.localizedCallerName = room.title', 'u.remoteHandle = h', 'start.contactIdentifier = id', 'let c = Config(localizedName: x)'])
    assert.ok(check(elsewhere, 'swift', { rules: 'code' }).some(({ what }) => what.startsWith('what CallKit shows')), elsewhere);
  // The voice call's files draw nothing.
  for (const drawn of ['import SwiftUI', 'struct Dock: View {}']) assert.ok(check(drawn, 'swift', { rules: 'code', voice: true }).some(({ what }) => what.startsWith('the voice call')), drawn);
  assert.ok(check('let center = UNUserNotificationCenter.current()', 'swift', { rules: 'code', callKit: true }).some(({ what }) => what.startsWith('the lock screen or a notification')), 'a notification stays refused there');
  assert.deepEqual(check('val notified = false', 'kt', { rules: 'code' }), []);
});

test('the Android call speaks to Telecom and posts its notification from its one file, with the one name', () => {
  const telecom = [
    'import androidx.core.telecom.CallsManager',
    'val attributes = CallAttributesCompat(getString(ScreensR.string.callsystem_dilla_voice), ADDRESS, CallAttributesCompat.DIRECTION_OUTGOING)',
    'val name = Person.Builder().setName(getString(ScreensR.string.callsystem_dilla_voice)).build()',
    'val public = NotificationCompat.Builder(this, CHANNEL).setContentTitle(getString(ScreensR.string.voice_dock_connected)).build()',
    'val b = NotificationCompat.Builder(this, CHANNEL).setStyle(NotificationCompat.CallStyle.forOngoingCall(name, leave)).setVisibility(NotificationCompat.VISIBILITY_PRIVATE).setPublicVersion(public)',
    'ServiceCompat.startForeground(this, 1, n, t); getSystemService(NotificationManager::class.java).notify(1, n)',
  ].join('\n');
  assert.deepEqual(check(telecom, 'kt', { rules: 'code', telecom: true }), []);
  assert.ok(check(telecom, 'kt', { rules: 'code' }).some(({ what }) => what.startsWith('the lock screen or a notification')), 'Telecom anywhere else');
  assert.deepEqual(rulesOf(TELECOM), 'code');
  const tc = (wrong) => check(`${telecom}\n${wrong}`, 'kt', { rules: 'code', telecom: true }).map(({ line }) => line);
  for (const wrong of ['val a = CallAttributesCompat(room.name, ADDRESS, CallAttributesCompat.DIRECTION_OUTGOING)', 'val p = Person.Builder().setName(person.name).build()',
    'val p = Person.Builder().setName(getString(ScreensR.string.callsystem_dilla_voice)).setIcon(icon).build()', 'b.setLargeIcon(picture)', 'b.setContentText(room.name)',
    'b.setSubText(server.name)', 'b.setFullScreenIntent(i, true)', 'b.setVisibility(NotificationCompat.VISIBILITY_PUBLIC)', 'extras.putBoolean(PhoneAccount.EXTRA_LOG_SELF_MANAGED_CALLS, true)',
    'b.setStyle(NotificationCompat.CallStyle.forIncomingCall(name, a, b))', 'b.setContentTitle(room.name)', 'val t = getSystemService(TelecomManager::class.java)', 'b.addPerson(p)'])
    assert.ok(tc(wrong).includes(7), wrong);
  // The call is added once, and the notification is private with its public version.
  assert.ok(check(`${telecom}\nval again = CallAttributesCompat(getString(ScreensR.string.callsystem_dilla_voice), ADDRESS, CallAttributesCompat.DIRECTION_OUTGOING)`, 'kt', { rules: 'code', telecom: true }).length > 0);
  assert.ok(check(telecom.replace('.setVisibility(NotificationCompat.VISIBILITY_PRIVATE)', ''), 'kt', { rules: 'code', telecom: true }).length > 0);
  assert.ok(check(telecom.replace('.setPublicVersion(public)', ''), 'kt', { rules: 'code', telecom: true }).length > 0);
  // What stays refused there too: the lock screen itself.
  assert.ok(check('activity.setShowWhenLocked(true)', 'kt', { rules: 'code', telecom: true }).some(({ what }) => what.startsWith('the lock screen or a notification')));
  // Past the words: the platform's Telecom, a channel, a bare Notification, a service or a class reached by its name, anywhere else.
  for (const elsewhere of ['import android.telecom.TelecomManager', 'val d = android.telecom.DisconnectCause(1)', 'val c = NotificationChannel(id, name, 3)', 'val n = android.app.Notification()', 'val n = Notification(1, null, 0)',
    'val m = getSystemService(Context.NOTIFICATION_SERVICE)', 'val t = getSystemService(Context.TELECOM_SERVICE)', 'val m = getSystemService("notification")', 'val t = context.getSystemService("telecom")',
    'val c = Class.forName("android.telecom.TelecomManager")', 'val c = Class.forName("androidx.core.app.NotificationCompat")'])
    assert.ok(check(elsewhere, 'kt', { rules: 'code' }).some(({ what }) => what.startsWith('the lock screen or a notification')), elsewhere);
  for (const fine of ['val c = Class.forName("androidx.compose.ui.node.LayoutNode")', '// getSystemService("notification") is refused', 'val n: android.app.Notification = build()', 'val notices = Notices()'])
    assert.deepEqual(check(fine, 'kt', { rules: 'code' }), [], fine);
  assert.deepEqual(check('import android.telecom.DisconnectCause\nval c = NotificationChannel(a, b, 3)', 'kt', { rules: 'code', telecom: true }).filter(({ what }) => what.startsWith('the lock screen')), [], 'there they are its own');
  assert.ok(check('val m = getSystemService("notification")', 'kt', { rules: 'code', telecom: true }).length > 0, 'by its name not even there');
  // One service keeps the microphone or a call: VoiceCallService, once.
  const service = '<service android:name=".VoiceCallService" android:exported="false" android:foregroundServiceType="phoneCall|microphone" />';
  assert.deepEqual(checkSettings(`<application>\n${service}`, 'AndroidManifest.xml'), []);
  assert.equal(checkSettings(`<application>\n${service}\n<service android:name=".Other" android:foregroundServiceType="microphone" />`, 'AndroidManifest.xml').length, 1);
  assert.equal(checkSettings('<application>\n<service android:name=".Other" android:foregroundServiceType="phoneCall" />', 'AndroidManifest.xml').length, 1);
  assert.deepEqual(checkSettings('<application>\n<service android:name=".Sync" android:foregroundServiceType="dataSync" />', 'AndroidManifest.xml'), []);
  // The file is pinned.
  const file = readFileSync(new URL(`../${TELECOM}`, import.meta.url), 'utf8');
  assert.equal(isPinnedTelecom(file), true);
  assert.equal(isPinnedTelecom(file + '\n// x'), false);
  assert.deepEqual(check(file, 'kt', { rules: 'code', telecom: true }), []);
});


test('the iPhone app that ships takes nothing that a test asks for', () => {
  const read = (path) => readFileSync(new URL(`../clients/ios/App/${path}`, import.meta.url), 'utf8');
  const project = read('project.yml'), app = read('Dilla/DillaApp.swift');
  assert.deepEqual(checkShipping(project, { 'DillaApp.swift': app }), []);
  const whats = (found) => found.map(({ what }) => what.split(':')[0]);
  // The target that ships, with the stand-in and the fixtures: the test host's own list says nothing.
  const linked = project.replace('products: [PhoneClient]\n', 'products: [PhoneClient, StandInEngine]\n      - package: ScreenModels\n        products: [ScreenFixtures]\n');
  assert.deepEqual(whats(checkShipping(linked, {})), ['the app that ships takes StandInEngine', 'the app that ships takes ScreenFixtures']);
  assert.deepEqual(whats(checkShipping(project.replace('      - Dilla\n      - path', '      - Dilla\n      - TestHost\n      - path'), {})), ['the app that ships takes TestHost']);
  // The switches, the stand-in, and the test host outside its condition.
  for (const source of ['if arguments.contains("-asNew") { wipe() }', 'if arguments.contains("-standIn") { use() }', 'if arguments.contains("-voiceFactoryCheck") { check() }', 'import StandInEngine', 'return StandIn(keys: keys)', 'import ScreenFixtures'])
    assert.equal(checkShipping(project, { 'A.swift': source }).length, 1, source);
  assert.deepEqual(whats(checkShipping(project, { 'A.swift': 'let a = TestHost.engine(keys, arguments, root: root)' })), ['the test host is reached outside #if TEST_HOST']);
  // In a comment, or inside #if TEST_HOST, it is not built into the app.
  for (const source of ['// -standIn is for tests', '#if TEST_HOST\n  if let a = TestHost.engine(k, ["-asNew"], root: r) { return a }\n#endif'])
    assert.deepEqual(checkShipping(project, { 'A.swift': source }), [], source);
});
