import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { check } from './check-phone-sources.mjs';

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
    'Modifier.semantics { contentDescription = "Send" }', 'val a = "say \\"hi\\""', 'Text("// Save")',
  ]);
  refused('swift', /text/, [
    'Text("Save")', 'Text("Save \\(name)")', 'Text("""\nSave\n""")', 'Text(#"Save"#)', 'Button("Send") { act() }', '.accessibilityLabel("Send")', 'Text("\\(name(of: "Save"))")', 'Text(verbatim: "a")',
  ]);
  // Values between signs are no text, nor are signs alone: the design draws ‹ → · + # as they are. Nor is a comment.
  allowed('kt', ['Text(Words.a5Continue())', 'Text("$a · ${b.name}")', 'Text("‹")', 'Text("")', '// Text("Save")\n/* "Save" /* nested "x" */ "y" */ Text(name)', "val c = '\"'; Text(name) // \"Save\""]);
  allowed('swift', ['Text(Words.a5Continue())', 'Text("\\(a) · \\(b.name)")', 'Text("›")', '/// Says "Save".\nText(name)', 'Font.custom("JetBrainsMono-Regular", size: size)']);

  // The command names the file and the line, and leaves out what the generator wrote.
  const folder = mkdtempSync(join(tmpdir(), 'phone-sources-'));
  try {
    const run = (...args) => spawnSync(process.execPath, [fileURLToPath(new URL('./check-phone-sources.mjs', import.meta.url)), ...args], { encoding: 'utf8' });
    mkdirSync(join(folder, 'Generated'));
    writeFileSync(join(folder, 'Generated', 'Words.swift'), 'let a = "Save"\n');
    writeFileSync(join(folder, 'Good.swift'), 'Text(name)\n');
    assert.equal(run(folder).status, 0, run(folder).stderr);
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

test('a colour in a view is refused', () => {
  refused('kt', /colour/, ['Box(Modifier.background(Color(0xFF08090B)))', 'val c = 0x99030406', 'Color(red = 1, green = 0, blue = 0)', 'val c = Color.White', 'Color.hsl(1f, 0f, 1f)']);
  refused('swift', /colour/, ['Color(red: 0, green: 0, blue: 1)', 'Color(.sRGB, white: 0)', '.foregroundStyle(Color.white)', '.fill(.red)', 'UIColor(white: 0, alpha: 1)']);
  allowed('kt', ['Modifier.background(Colors.ground)', 'Color.Transparent', 'val a: Color = Colors.text', 'Color.Unspecified', 'Colors.scrim.copy(alpha = 0.5f)', 'val mask = 0xFF']);
  allowed('swift', ['.background(Colors.ground)', 'Color.clear', 'let a: Color', '.foregroundStyle(Colors.accent.opacity(0.5))']);
});

test('a length other than 0 and 1 is refused', () => {
  refused('kt', /length/, ['Modifier.padding(8.dp)', 'fontSize = 14.sp', 'val a = 2.5.dp', 'Dp(8f)', '(-20).dp', 'letterSpacing = 0.1.em', 'val a = 8f.dp', 'height(if (big) 1.dp else 12.dp)']);
  refused('swift', /length/, [
    '.padding(8)', '.padding(.horizontal, 8)', '.frame(width: 44)', 'VStack(spacing: 2.5) {', '.font(.system(size: 14))', '.frame(minHeight: big ? 64 : 0)', 'let gap: CGFloat = 8', 'CGFloat(8)',
    'RoundedRectangle(cornerRadius: 6)', '.offset(x: -3)', 'EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 1)', '.stroke(edge, lineWidth: 2)', 'Spacer(minLength: 12)', 'CGSize(width: 0, height: 8)', 'let gap = 8 as CGFloat',
  ]);
  allowed('kt', ['Modifier.padding(Sizes.marginRow)', '0.dp', '1.dp', 'maxLines = 2', 'Sizes.fieldGap * 2', 'weight(2f)', 'val a = list[3].dp']);
  allowed('swift', [
    '.padding(Sizes.marginRow)', '.frame(width: 0, height: 1)', '.lineLimit(2)', '.frame(width: Sizes.stageWidth / 2)', '.frame(height: Sizes.tabs * 1.5)', '.opacity(0.5)', 'VStack(spacing: 0) {',
    '.frame(width: rows.prefix(3).count > 2 ? Sizes.tabs : 0)', 'let n: Int = 8', '.padding(insets[2])',
  ]);
});

test('a log call is refused', () => {
  refused('kt', /log/, ['Log.d(TAG, name)', 'println(name)', 'print(name)', 'val l = Logger.getLogger(name)', 'android.util.Log.e(a, b)', 'error.printStackTrace()', 'System.err.write(a)']);
  refused('swift', /log/, ['print(name)', 'os_log(a)', 'let l = Logger()', 'NSLog(a)', 'debugPrint(name)', 'dump(state)']);
  allowed('kt', ['Dialog.show()', 'blueprint(name)', 'val login = Login.start(name)', 'Words.printStatus()']);
  allowed('swift', ['fingerprint(of: a)', 'Catalog.first', 'model.print']);
  // Where only this rule and the next hold, a text is no matter.
  assert.deepEqual(check('enum A: String { case a = "one" }', 'swift', { views: false }), []);
  assert.equal(check('print("one")', 'swift', { views: false }).length, 1);
});

test('a network import is refused', () => {
  refused('kt', /network/, ['import java.net.URL', 'import okhttp3.OkHttpClient', 'val a = java.net.Socket()', 'import javax.net.ssl.SSLSocket', 'import io.ktor.client.HttpClient', 'import android.webkit.WebView']);
  refused('swift', /network/, ['import Network', '@preconcurrency import Network', 'URLSession.shared.data(from: a)', 'let r = URLRequest(url: a)', 'import WebKit', 'AsyncImage(url: a)']);
  allowed('kt', ['import chat.dilla.model.NetworkState', 'val okhttps = a']);
  allowed('swift', ['case localNetwork', 'NetworkRow()', '// import Network']);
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
  // A tag does not hide the text beside it, and a preview may not log.
  assert.equal(check('Text("Save", Modifier.testTag("send"))', 'kt').length, 1);
  assert.equal(check('#Preview { print(a) }', 'swift').length, 1);
});
