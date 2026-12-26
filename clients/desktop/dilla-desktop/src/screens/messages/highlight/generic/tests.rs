use super::super::{Token, TokenKind, WORK, highlight};
use super::langs::{LANGS, PSEUDO_CLASSES};
use TokenKind::{Add, Bool, Com, Del, Key, Kw, Num, Punct, Str, Text};

/// One name of each language of this file.
fn each() -> impl Iterator<Item = &'static str> {
    LANGS.iter().map(|lang| lang.names[0])
}

fn joined(line: &[Token]) -> String {
    line.iter().map(|t| t.text.as_str()).collect()
}

/// Each line's tokens without the plain text.
fn marked(lang: &str, code: &str) -> Vec<Vec<(TokenKind, String)>> {
    highlight(Some(lang), code)
        .into_iter()
        .map(|l| {
            l.into_iter()
                .filter(|t| t.kind != Text)
                .map(|t| (t.kind, t.text))
                .collect()
        })
        .collect()
}

/// `code` has exactly these tokens, line for line, and every line joins back to its source.
#[track_caller]
fn check(lang: &str, lines: &[(&str, &[(TokenKind, &str)])]) {
    let code: Vec<&str> = lines.iter().map(|(l, _)| *l).collect();
    let code = code.join("\n");
    let want: Vec<Vec<(TokenKind, String)>> = lines
        .iter()
        .map(|(_, toks)| toks.iter().map(|(k, t)| (*k, (*t).to_owned())).collect())
        .collect();
    assert_eq!(marked(lang, &code), want, "{lang}");
    check_joins(lang, &code);
}

#[track_caller]
fn check_joins(lang: &str, code: &str) {
    let got = highlight(Some(lang), code);
    let src: Vec<&str> = code.split('\n').collect();
    assert_eq!(got.len(), src.len(), "{lang}: the number of lines");
    for (toks, line) in got.iter().zip(src) {
        let want = if line.is_empty() { " " } else { line };
        assert!(joined(toks) == want, "{lang}: a line changed its text");
    }
}

/// A list out of order would lose words in the binary search without a sound.
#[test]
fn every_word_list_is_sorted_and_reachable() {
    for lang in LANGS {
        let instructions: &[&str] = match lang.key {
            super::KeyRule::Docker(list) => list,
            _ => &[],
        };
        for list in [lang.keywords, lang.literals, instructions, PSEUDO_CLASSES] {
            assert!(list.is_sorted(), "{:?}", lang.names);
            for word in list {
                assert!(super::WORDS.contains(&word.len()), "{word}");
                assert!(
                    !lang.any_case || *word == word.to_ascii_lowercase(),
                    "{word}"
                );
            }
        }
    }
}

#[test]
fn rust_keywords_strings_and_comments() {
    check(
        "rust",
        &[
            ("// a 'quote", &[(Com, "// a 'quote")]),
            (
                "pub fn f<'a>(x: &'a str) -> char { 'x' }",
                &[
                    (Kw, "pub"),
                    (Kw, "fn"),
                    (Punct, "<"),
                    (Punct, ">("),
                    (Punct, ":"),
                    (Punct, "&"),
                    (Punct, ")"),
                    (Punct, "->"),
                    (Punct, "{"),
                    (Str, "'x'"),
                    (Punct, "}"),
                ],
            ),
            (
                r#"let s = b"a\"b"; // c"#,
                &[
                    (Kw, "let"),
                    (Punct, "="),
                    (Str, r#"b"a\"b""#),
                    (Punct, ";"),
                    (Com, "// c"),
                ],
            ),
            (
                r##"let r = r#"one "two""##,
                &[(Kw, "let"), (Punct, "="), (Str, r##"r#"one "two""##)],
            ),
            (
                r##"three"# == true && '\'' != 1_000.5e-3"##,
                &[
                    (Str, r##"three"#"##),
                    (Punct, "=="),
                    (Bool, "true"),
                    (Punct, "&&"),
                    (Str, r"'\''"),
                    (Punct, "!="),
                    (Num, "1_000.5e-3"),
                ],
            ),
            (
                "for i in 0..10 { r#match(i).await }",
                &[
                    (Kw, "for"),
                    (Kw, "in"),
                    (Num, "0"),
                    (Punct, ".."),
                    (Num, "10"),
                    (Punct, "{"),
                    (Punct, "("),
                    (Punct, ")."),
                    (Kw, "await"),
                    (Punct, "}"),
                ],
            ),
        ],
    );
}

#[test]
fn go_keywords_strings_and_comments() {
    check(
        "go",
        &[
            (
                "package main // entry",
                &[(Kw, "package"), (Com, "// entry")],
            ),
            (
                "func f() error { return nil }",
                &[
                    (Kw, "func"),
                    (Punct, "()"),
                    (Punct, "{"),
                    (Kw, "return"),
                    (Bool, "nil"),
                    (Punct, "}"),
                ],
            ),
            (
                r#"var s, r = "a\"b", '\n'"#,
                &[
                    (Kw, "var"),
                    (Punct, ","),
                    (Punct, "="),
                    (Str, r#""a\"b""#),
                    (Punct, ","),
                    (Str, r"'\n'"),
                ],
            ),
            (
                "x := 0xFF /* y */",
                &[(Punct, ":="), (Num, "0xFF"), (Com, "/* y */")],
            ),
        ],
    );
}

#[test]
fn python_keywords_strings_and_comments() {
    check(
        "py",
        &[
            (
                "def f(a=None):  # note",
                &[
                    (Kw, "def"),
                    (Punct, "("),
                    (Punct, "="),
                    (Bool, "None"),
                    (Punct, "):"),
                    (Com, "# note"),
                ],
            ),
            (
                "    return rb'x' + f\"{a}\"",
                &[
                    (Kw, "return"),
                    (Str, "rb'x'"),
                    (Punct, "+"),
                    (Str, "f\"{a}\""),
                ],
            ),
            (
                "if x is not True: pass",
                &[
                    (Kw, "if"),
                    (Kw, "is"),
                    (Kw, "not"),
                    (Bool, "True"),
                    (Punct, ":"),
                    (Kw, "pass"),
                ],
            ),
        ],
    );
}

#[test]
fn c_keywords_strings_and_comments() {
    check(
        "h",
        &[
            (
                "static int n = 10; // count",
                &[
                    (Kw, "static"),
                    (Kw, "int"),
                    (Punct, "="),
                    (Num, "10"),
                    (Punct, ";"),
                    (Com, "// count"),
                ],
            ),
            (
                "char *s = NULL, c = '\\'';",
                &[
                    (Kw, "char"),
                    (Punct, "*"),
                    (Punct, "="),
                    (Bool, "NULL"),
                    (Punct, ","),
                    (Punct, "="),
                    (Str, "'\\''"),
                    (Punct, ";"),
                ],
            ),
            (
                "/* a */ return L\"x\";",
                &[
                    (Com, "/* a */"),
                    (Kw, "return"),
                    (Str, "L\"x\""),
                    (Punct, ";"),
                ],
            ),
        ],
    );
}

#[test]
fn cpp_keywords_strings_and_comments() {
    check(
        "C++",
        &[
            (
                "constexpr auto n = 1'000'000; // big",
                &[
                    (Kw, "constexpr"),
                    (Kw, "auto"),
                    (Punct, "="),
                    (Num, "1'000'000"),
                    (Punct, ";"),
                    (Com, "// big"),
                ],
            ),
            (
                "T* p = nullptr; /* q */",
                &[
                    (Punct, "*"),
                    (Punct, "="),
                    (Bool, "nullptr"),
                    (Punct, ";"),
                    (Com, "/* q */"),
                ],
            ),
            // A raw string spans lines in C++.
            (
                "auto s = R\"x(a \" )\"",
                &[(Kw, "auto"), (Punct, "="), (Str, "R\"x(a \" )\"")],
            ),
            (
                "b)x\" + 'c';",
                &[(Str, "b)x\""), (Punct, "+"), (Str, "'c'"), (Punct, ";")],
            ),
        ],
    );
}

#[test]
fn java_keywords_strings_and_comments() {
    check(
        "java",
        &[
            (
                "public class A { // a",
                &[(Kw, "public"), (Kw, "class"), (Punct, "{"), (Com, "// a")],
            ),
            (
                "  int n = 1; String s = null;",
                &[
                    (Kw, "int"),
                    (Punct, "="),
                    (Num, "1"),
                    (Punct, ";"),
                    (Punct, "="),
                    (Bool, "null"),
                    (Punct, ";"),
                ],
            ),
            ("  t = \"\"\"", &[(Punct, "="), (Str, "\"\"\"")]),
            ("    a \\\"\"\" b", &[(Str, "    a \\\"\"\" b")]),
            (
                "    \"\"\"; /* c */",
                &[(Str, "    \"\"\""), (Punct, ";"), (Com, "/* c */")],
            ),
        ],
    );
}

#[test]
fn kotlin_keywords_strings_and_comments() {
    check(
        "kt",
        &[
            (
                "fun `doesn't crash`() = null // t",
                &[
                    (Kw, "fun"),
                    (Punct, "()"),
                    (Punct, "="),
                    (Bool, "null"),
                    (Com, "// t"),
                ],
            ),
            (
                "val s = \"\"\"a\\",
                &[(Kw, "val"), (Punct, "="), (Str, "\"\"\"a\\")],
            ),
            (
                "b\"\"\" + 'c' /* x /* y */ z */",
                &[
                    (Str, "b\"\"\""),
                    (Punct, "+"),
                    (Str, "'c'"),
                    (Com, "/* x /* y */ z */"),
                ],
            ),
            (
                "when (x) { is A -> 1 }",
                &[
                    (Kw, "when"),
                    (Punct, "("),
                    (Punct, ")"),
                    (Punct, "{"),
                    (Kw, "is"),
                    (Punct, "->"),
                    (Num, "1"),
                    (Punct, "}"),
                ],
            ),
        ],
    );
}

#[test]
fn csharp_keywords_strings_and_comments() {
    check(
        "C#",
        &[
            (
                "public string S = null; // s",
                &[
                    (Kw, "public"),
                    (Kw, "string"),
                    (Punct, "="),
                    (Bool, "null"),
                    (Punct, ";"),
                    (Com, "// s"),
                ],
            ),
            (
                "var p = @\"c:\\\"\"a",
                &[(Kw, "var"), (Punct, "="), (Str, "@\"c:\\\"\"a")],
            ),
            (
                "b\" + $\"{x}\" + 'c';",
                &[
                    (Str, "b\""),
                    (Punct, "+"),
                    (Str, "$\"{x}\""),
                    (Punct, "+"),
                    (Str, "'c'"),
                    (Punct, ";"),
                ],
            ),
            ("r = \"\"\"\"a", &[(Punct, "="), (Str, "\"\"\"\"a")]),
            ("\"\"\" b", &[(Str, "\"\"\" b")]),
            (
                "\"\"\"\"; /* c */",
                &[(Str, "\"\"\"\""), (Punct, ";"), (Com, "/* c */")],
            ),
        ],
    );
}

#[test]
fn swift_keywords_strings_and_comments() {
    check(
        "swift",
        &[
            (
                "let a: Int? = nil // n",
                &[
                    (Kw, "let"),
                    (Punct, ":"),
                    (Punct, "?"),
                    (Punct, "="),
                    (Bool, "nil"),
                    (Com, "// n"),
                ],
            ),
            (
                "x = cond ? .default : #\"a\"b\"#",
                &[
                    (Punct, "="),
                    (Punct, "?"),
                    (Punct, "."),
                    (Punct, ":"),
                    (Str, "#\"a\"b\"#"),
                ],
            ),
            (
                "/* /* */ */ return \"\"\"",
                &[(Com, "/* /* */ */"), (Kw, "return"), (Str, "\"\"\"")],
            ),
            ("  text\"\"\"", &[(Str, "  text\"\"\"")]),
            // An argument's label is a name; a case of a `switch` is none.
            (
                "f(in: x, for: y)",
                &[
                    (Punct, "("),
                    (Punct, ":"),
                    (Punct, ","),
                    (Punct, ":"),
                    (Punct, ")"),
                ],
            ),
            (
                "default: break",
                &[(Kw, "default"), (Punct, ":"), (Kw, "break")],
            ),
            ("case nil:", &[(Kw, "case"), (Bool, "nil"), (Punct, ":")]),
        ],
    );
}

#[test]
fn ruby_keywords_strings_and_comments() {
    check(
        "rb",
        &[
            (
                "def ok?(a) # why",
                &[(Kw, "def"), (Punct, "("), (Punct, ")"), (Com, "# why")],
            ),
            (
                "  a.nil? || a.class == 'x' || nil",
                &[
                    (Punct, "."),
                    (Punct, "||"),
                    (Punct, "."),
                    (Punct, "=="),
                    (Str, "'x'"),
                    (Punct, "||"),
                    (Bool, "nil"),
                ],
            ),
            ("end", &[(Kw, "end")]),
            ("=begin", &[(Com, "=begin")]),
            ("  =end if", &[(Com, "  =end if")]),
            ("=end", &[(Com, "=end")]),
            ("puts \"#{a}\"", &[(Str, "\"#{a}\"")]),
            // A hash's key is a name; `::` is no such colon.
            (
                "link x, class: self::B",
                &[(Punct, ","), (Punct, ":"), (Kw, "self"), (Punct, "::")],
            ),
        ],
    );
}

#[test]
fn php_keywords_strings_and_comments() {
    check(
        "php",
        &[
            ("#[Pure] # c", &[(Punct, "["), (Punct, "]"), (Com, "# c")]),
            (
                "public function f($a) { // d",
                &[
                    (Kw, "public"),
                    (Kw, "function"),
                    (Punct, "("),
                    (Key, "$a"),
                    (Punct, ")"),
                    (Punct, "{"),
                    (Com, "// d"),
                ],
            ),
            (
                "  RETURN $this->list('x') ?? NULL; /* e */",
                &[
                    (Kw, "RETURN"),
                    (Key, "$this"),
                    (Punct, "->"),
                    (Punct, "("),
                    (Str, "'x'"),
                    (Punct, ")"),
                    (Punct, "??"),
                    (Bool, "NULL"),
                    (Punct, ";"),
                    (Com, "/* e */"),
                ],
            ),
        ],
    );
}

#[test]
fn lua_keywords_strings_and_comments() {
    check(
        "lua",
        &[
            (
                "local x = nil -- why",
                &[(Kw, "local"), (Punct, "="), (Bool, "nil"), (Com, "-- why")],
            ),
            ("--[[ a", &[(Com, "--[[ a")]),
            (
                "b ]] return 'c'",
                &[(Com, "b ]]"), (Kw, "return"), (Str, "'c'")],
            ),
            ("s = [==[ a ]]", &[(Punct, "="), (Str, "[==[ a ]]")]),
            (
                "b ]==] .. \"d\"",
                &[(Str, "b ]==]"), (Punct, ".."), (Str, "\"d\"")],
            ),
        ],
    );
}

#[test]
fn sql_keywords_strings_and_comments() {
    check(
        "postgres",
        &[
            ("-- it's", &[(Com, "-- it's")]),
            (
                "SELECT u.name, \"it's\" FROM users u",
                &[(Kw, "SELECT"), (Punct, "."), (Punct, ","), (Kw, "FROM")],
            ),
            (
                "WHERE a = 'it''s' AND b IS NOT NULL /* c */",
                &[
                    (Kw, "WHERE"),
                    (Punct, "="),
                    (Str, "'it''s'"),
                    (Kw, "AND"),
                    (Kw, "IS"),
                    (Kw, "NOT"),
                    (Bool, "NULL"),
                    (Com, "/* c */"),
                ],
            ),
            ("OR c = 'one", &[(Kw, "OR"), (Punct, "="), (Str, "'one")]),
            (
                "two' LIMIT 5;",
                &[(Str, "two'"), (Kw, "LIMIT"), (Num, "5"), (Punct, ";")],
            ),
        ],
    );
}

#[test]
fn toml_keywords_strings_and_comments() {
    check(
        "toml",
        &[
            (
                "[[a.b-c]] # table",
                &[
                    (Punct, "[["),
                    (Key, "a.b-c"),
                    (Punct, "]]"),
                    (Com, "# table"),
                ],
            ),
            (
                "at = 2026-12-25T08:00:00Z",
                &[(Key, "at"), (Punct, "="), (Num, "2026-12-25T08:00:00Z")],
            ),
            (
                "x-y = { on = true, \"k\" = 'c:\\' }",
                &[
                    (Key, "x-y"),
                    (Punct, "="),
                    (Punct, "{"),
                    (Key, "on"),
                    (Punct, "="),
                    (Bool, "true"),
                    (Punct, ","),
                    (Key, "\"k\""),
                    (Punct, "="),
                    (Str, "'c:\\'"),
                    (Punct, "}"),
                ],
            ),
            ("s = '''", &[(Key, "s"), (Punct, "="), (Str, "'''")]),
            ("a = 1''' # end", &[(Str, "a = 1'''"), (Com, "# end")]),
        ],
    );
}

#[test]
fn ini_keywords_strings_and_comments() {
    check(
        "conf",
        &[
            ("; note", &[(Com, "; note")]),
            (
                "[main section]",
                &[(Punct, "["), (Key, "main section"), (Punct, "]")],
            ),
            (
                "  my key = don't;x#y # c",
                &[(Key, "my key"), (Punct, "="), (Punct, ";"), (Com, "# c")],
            ),
            (
                "a.b=\"q\" ; d",
                &[(Key, "a.b"), (Punct, "="), (Str, "\"q\""), (Com, "; d")],
            ),
            (
                "n: 80, True",
                &[
                    (Key, "n"),
                    (Punct, ":"),
                    (Num, "80"),
                    (Punct, ","),
                    (Bool, "True"),
                ],
            ),
            // The `:` of a URL ends no name.
            (
                "proxy_pass http://127.0.0.1;",
                &[(Punct, "://"), (Num, "127.0.0.1"), (Punct, ";")],
            ),
            (
                "url: http://a",
                &[(Key, "url"), (Punct, ":"), (Punct, "://")],
            ),
        ],
    );
}

#[test]
fn html_keywords_strings_and_comments() {
    check(
        "html",
        &[
            (
                "<!DOCTYPE html><!-- a",
                &[
                    (Punct, "<!"),
                    (Key, "DOCTYPE"),
                    (Key, "html"),
                    (Punct, ">"),
                    (Com, "<!-- a"),
                ],
            ),
            (
                "b --><p class=\"x\" data-n=5 hidden>if 1 < 2, it's</p>",
                &[
                    (Com, "b -->"),
                    (Punct, "<"),
                    (Key, "p"),
                    (Key, "class"),
                    (Punct, "="),
                    (Str, "\"x\""),
                    (Key, "data-n"),
                    (Punct, "="),
                    (Str, "5"),
                    (Key, "hidden"),
                    (Punct, ">"),
                    (Punct, "</"),
                    (Key, "p"),
                    (Punct, ">"),
                ],
            ),
            // A tag and an attribute's value go on over a line end.
            ("<path", &[(Punct, "<"), (Key, "path")]),
            (" d='M0", &[(Key, "d"), (Punct, "="), (Str, "'M0")]),
            (
                "1' xlink:href=\"#a\"/>",
                &[
                    (Str, "1'"),
                    (Key, "xlink:href"),
                    (Punct, "="),
                    (Str, "\"#a\""),
                    (Punct, "/>"),
                ],
            ),
        ],
    );
}

#[test]
fn css_keywords_strings_and_comments() {
    check(
        "css",
        &[
            (
                "@media print { /* p",
                &[(Kw, "@media"), (Punct, "{"), (Com, "/* p")],
            ),
            ("q */", &[(Com, "q */")]),
            (
                "a:hover { color: #fff; --my-x: 1.5em }",
                &[
                    (Punct, ":"),
                    (Punct, "{"),
                    (Key, "color"),
                    (Punct, ":"),
                    (Num, "#fff"),
                    (Punct, ";"),
                    (Key, "--my-x"),
                    (Punct, ":"),
                    (Num, "1.5em"),
                    (Punct, "}"),
                ],
            ),
            (
                "  content: \"//\" !important;",
                &[
                    (Key, "content"),
                    (Punct, ":"),
                    (Str, "\"//\""),
                    (Kw, "!important"),
                    (Punct, ";"),
                ],
            ),
        ],
    );
    // `//` is a comment in scss only, and never in a bare URL.
    let line = "$w: url(http://a.b); // c";
    assert!(!marked("css", line)[0].iter().any(|t| t.0 == Com));
    check(
        "scss",
        &[(
            line,
            &[
                (Key, "$w"),
                (Punct, ":"),
                (Punct, "("),
                (Punct, "://"),
                (Punct, "."),
                (Punct, ");"),
                (Com, "// c"),
            ],
        )],
    );
}

#[test]
fn dockerfile_keywords_strings_and_comments() {
    check(
        "Dockerfile",
        &[
            ("# base", &[(Com, "# base")]),
            (
                "FROM node:20 AS build",
                &[(Key, "FROM"), (Punct, ":"), (Num, "20"), (Kw, "AS")],
            ),
            ("run apk \\", &[(Key, "run")]),
            ("# still the RUN", &[(Com, "# still the RUN")]),
            ("  add a#b # c", &[(Com, "# c")]),
            (
                "CMD [\"a\"]",
                &[(Key, "CMD"), (Punct, "["), (Str, "\"a\""), (Punct, "]")],
            ),
        ],
    );
}

#[test]
fn powershell_keywords_strings_and_comments() {
    check(
        "ps1",
        &[
            ("<# a", &[(Com, "<# a")]),
            (
                "b #> ForEach ($f in $env:PATH) { # c",
                &[
                    (Com, "b #>"),
                    (Kw, "ForEach"),
                    (Punct, "("),
                    (Key, "$f"),
                    (Kw, "in"),
                    (Key, "$env:PATH"),
                    (Punct, ")"),
                    (Punct, "{"),
                    (Com, "# c"),
                ],
            ),
            (
                "ForEach-Object \"a`\"b\" $True",
                &[(Str, "\"a`\"b\""), (Bool, "$True")],
            ),
            ("$s = @\"", &[(Key, "$s"), (Punct, "="), (Str, "@\"")]),
            (" x \"@ y", &[(Str, " x \"@ y")]),
            ("\"@ + 'z'", &[(Str, "\"@"), (Punct, "+"), (Str, "'z'")]),
            // A parameter is a name.
            (
                "Get-ChildItem -Filter *.txt | ForEach-Object -Process {",
                &[
                    (Punct, "-"),
                    (Punct, "*."),
                    (Punct, "|"),
                    (Punct, "-"),
                    (Punct, "{"),
                ],
            ),
        ],
    );
}

#[test]
fn a_block_comment_spans_lines() {
    let got = highlight(Some("rust"), "/* a\n b\n c */ x");
    let t = |kind, text: &str| Token {
        kind,
        text: text.into(),
    };
    assert_eq!(got[0], [t(Com, "/* a")]);
    assert_eq!(got[1], [t(Com, " b")]);
    assert_eq!(got[2], [t(Com, " c */"), t(Text, " x")]);
}

#[test]
fn a_nested_block_comment_closes_at_its_own_depth() {
    check(
        "rust",
        &[("/* a /* b */ c */ d", &[(Com, "/* a /* b */ c */")])],
    );
    // Over a line end too, and not in a language whose comments do not nest.
    check(
        "rust",
        &[
            ("/* /*", &[(Com, "/* /*")]),
            ("*/ x */ y", &[(Com, "*/ x */")]),
        ],
    );
    assert_eq!(marked("c", "/* /* */ 1")[0][0], (Com, "/* /* */".into()));
}

#[test]
fn a_python_triple_quoted_string_spans_lines() {
    for q in ["\"\"\"", "'''"] {
        let (open, close) = (format!("s = {q}if"), format!("else 'a' {q}"));
        check(
            "python",
            &[
                (&open, &[(Punct, "="), (Str, &open[4..])]),
                ("", &[]),
                ("\"for\" # no", &[(Str, "\"for\" # no")]),
                (&format!("{close} if"), &[(Str, &close), (Kw, "if")]),
            ],
        );
    }
}

#[test]
fn a_go_raw_string_spans_lines() {
    check(
        "go",
        &[
            ("s := `a \\", &[(Punct, ":="), (Str, "`a \\")]),
            ("if // b", &[(Str, "if // b")]),
            ("\\` + 1", &[(Str, "\\`"), (Punct, "+"), (Num, "1")]),
        ],
    );
}

#[test]
fn an_unterminated_string_colours_the_rest_of_its_line_only() {
    check(
        "rust",
        &[
            (
                "let s = \"abc",
                &[(Kw, "let"), (Punct, "="), (Str, "\"abc")],
            ),
            (
                "let t = 1;",
                &[(Kw, "let"), (Punct, "="), (Num, "1"), (Punct, ";")],
            ),
        ],
    );
    // One that ends on a later line is one string (Rust's strings span lines).
    check(
        "rust",
        &[
            ("f(\"abc", &[(Punct, "("), (Str, "\"abc")]),
            ("let\");", &[(Str, "let\""), (Punct, ");")]),
        ],
    );
    for lang in [
        "go",
        "c",
        "java",
        "python",
        "sql",
        "php",
        "ruby",
        "powershell",
    ] {
        let got = marked(lang, "'abc\n1");
        assert_eq!(got[0], [(Str, "'abc".to_owned())], "{lang}");
        assert_eq!(got[1], [(Num, "1".to_owned())], "{lang}");
    }
}

/// An apostrophe in prose (PHP's inline HTML, a Ruby heredoc, a PowerShell argument) colours its own line at most.
#[test]
fn an_apostrophe_in_prose_does_not_recolour_the_lines_after_it() {
    check(
        "php",
        &[
            (
                "<p>Don't</p>",
                &[(Punct, "<"), (Punct, ">"), (Str, "'t</p>")],
            ),
            ("<?php", &[(Punct, "<?")]),
            (
                "$a = 1;",
                &[(Key, "$a"), (Punct, "="), (Num, "1"), (Punct, ";")],
            ),
            (
                "if ($a) { echo 'b'; }",
                &[
                    (Kw, "if"),
                    (Punct, "("),
                    (Key, "$a"),
                    (Punct, ")"),
                    (Punct, "{"),
                    (Kw, "echo"),
                    (Str, "'b'"),
                    (Punct, ";"),
                    (Punct, "}"),
                ],
            ),
        ],
    );
    check(
        "ruby",
        &[
            ("puts <<~EOS", &[(Punct, "<<~")]),
            ("  don't", &[(Str, "'t")]),
            ("EOS", &[]),
            ("x = 1", &[(Punct, "="), (Num, "1")]),
            (
                "if x then puts 'y' end",
                &[(Kw, "if"), (Kw, "then"), (Str, "'y'"), (Kw, "end")],
            ),
        ],
    );
    check(
        "powershell",
        &[
            ("Write-Host don't", &[(Str, "'t")]),
            ("$a = 1", &[(Key, "$a"), (Punct, "="), (Num, "1")]),
            ("$b = 'x'", &[(Key, "$b"), (Punct, "="), (Str, "'x'")]),
            ("say 5\" tall", &[(Num, "5"), (Str, "\" tall")]),
            ("$c = \"y\"", &[(Key, "$c"), (Punct, "="), (Str, "\"y\"")]),
        ],
    );
}

#[test]
fn an_unterminated_block_comment_colours_to_the_end() {
    for (lang, open) in [
        ("rust", "/*"),
        ("css", "/*"),
        ("lua", "--[["),
        ("html", "<!--"),
        ("powershell", "<#"),
    ] {
        let code = format!("{open} a\nlet \"b\n<p> 'c");
        for line in highlight(Some(lang), &code) {
            assert_eq!(line.len(), 1, "{lang}");
            assert_eq!(line[0].kind, Com, "{lang}");
        }
    }
}

#[test]
fn the_language_name_is_matched_in_any_letter_case() {
    let code = "fn a() {}\n/* b */";
    assert_eq!(highlight(Some("Rust"), code), highlight(Some("rust"), code));
    assert_eq!(highlight(Some("RS"), code), highlight(Some("rust"), code));
    assert!(!marked("RuSt", code)[0].is_empty());
}

#[test]
fn an_unknown_language_is_plain_text() {
    for lang in [None, Some(""), Some("cobol"), Some("rust-ish")] {
        let got = highlight(lang, "fn a() {}\n\"b\" // c");
        assert_eq!(got.len(), 2);
        for line in got {
            assert_eq!(line.len(), 1);
            assert_eq!(line[0].kind, Text);
        }
    }
}

#[test]
fn every_line_joins_back_to_its_source() {
    let long = "a(b);".repeat(20_000);
    for lang in each() {
        for line in [
            "",
            "\t",
            "a\r",
            "\"",
            "'",
            "/*",
            "*/",
            "🙂 שלום",
            long.as_str(),
        ] {
            check_joins(lang, line);
            // And as the second line, after an opened string.
            check_joins(lang, &format!("\"\"\"\n{line}"));
        }
    }
}

/// Pieces that open, close and escape things, thrown together: no input panics, and no text is lost.
#[test]
fn no_mix_of_openers_and_closers_panics_or_loses_text() {
    const PIECES: [&str; 51] = [
        "<script>", "<style ", "</script", "\"", "'", "`", "\\", "/*", "*/", "//", "#", "--", "[[",
        "]]", "[=[", "]=]", "<!--", "-->", "<", ">", "</", "<#", "#>", "@\"", "\"@", "@'", "'@",
        "r#", "R\"x(", ")x\"", "$", "${", "}", "{", ":", "=", ";", ".", "é", "🙂", "ש", "\u{301}",
        "\r", " ", "\n", "\n", "0x1e+", "1.", "if", "a-b", "\n=begin",
    ];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    for lang in each() {
        for _ in 0..200 {
            let mut code = String::new();
            for _ in 0..40 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                code.push_str(PIECES[(seed % PIECES.len() as u64) as usize]);
            }
            check_joins(lang, &code);
        }
    }
}

/// The most characters the lexer may look at for each one of the code.
const LOOKS: usize = 20;

/// Lexing `code` looks at a number of characters in proportion to its length: counted, since a clock on a busy machine
/// proves nothing.
#[track_caller]
fn check_work(lang: &str, code: &str, what: &str) {
    let before = WORK.with(std::cell::Cell::get);
    drop(highlight(Some(lang), code));
    let work = WORK.with(std::cell::Cell::get) - before;
    let most = LOOKS * code.len();
    assert!(work >= code.len(), "{lang} {what}: the work is counted");
    assert!(work <= most, "{lang} {what}: {work} > {most}");
}

#[test]
fn a_100_000_character_line_takes_work_in_proportion_to_it() {
    let code = "a(b);".repeat(20_000);
    assert_eq!(code.chars().count(), 100_000);
    for lang in each() {
        check_work(lang, &code, "a(b);");
    }
}

/// Openers that are never closed, over and over: the work grows with the text, not with its square.
#[test]
fn no_repeated_opener_makes_the_lexer_quadratic() {
    for unit in [
        "\"", "'", "`", "#", "$", "[=", "r#", "--[", "$\"", "R\"", "{a:", "#{a:", "a-", "a ", "${",
        "<a ", "\"\n", "'\n", "\\\"\n",
    ] {
        for len in [3_990, 16_000] {
            let code = unit.repeat(len / unit.len());
            for lang in each() {
                check_work(lang, &code, unit);
            }
        }
    }
}

/// An opener, then lines or characters that each look for its end.
#[test]
fn code_of_two_parts_takes_work_in_proportion_to_it() {
    for len in [3_990, 16_000] {
        let half = |unit: &str| unit.repeat(len / 2 / unit.len());
        for (head, middle, tail) in [
            // A long closer (C#, Rust, Swift, Lua), and many lines without it.
            (half("\""), "", half("\na")),
            (format!("r{}\"", half("#")), "", half("\n\"")),
            (format!("{}\"\"\"", half("#")), "", half("\n\"")),
            (format!("[{}[", half("=")), "", half("\n]")),
            ("/*".to_owned(), "\r", half("/ *")),
            ("\"\"\"".to_owned(), "\n", half("\"\"\n")),
            ("@\"".to_owned(), "\n", half("\n\"\"")),
            (half("//"), "\r", half("a")),
            (half("a:"), "\r", half("{")),
        ] {
            let code = format!("{head}{middle}{tail}");
            let what: String = code.chars().take(6).collect();
            for lang in each() {
                check_work(lang, &code, &what);
            }
        }
    }
}

/// A C# raw string's closer is as long as its opener: a line of quotes one short of it holds no closer, and is measured
/// once, not from each of its quotes.
#[test]
fn a_long_raw_string_closer_is_searched_in_linear_time() {
    for n in [1_995, 8_000] {
        let code = format!("{}\n{}", "\"".repeat(n), "\"".repeat(n - 1));
        check_work("csharp", &code, "a closer one short");
        let last = &marked("csharp", &format!("{code}\n{}x", "\"".repeat(n)))[2];
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].1.len(), n, "the closer closes");
    }
}

/// A property's list of values goes on in the next line, with or without a space after the colon.
#[test]
fn a_css_value_list_is_no_selector_list() {
    check(
        "css",
        &[
            (
                "font-family:Arial,",
                &[(Key, "font-family"), (Punct, ":"), (Punct, ",")],
            ),
            ("  serif;", &[(Punct, ";")]),
            (
                "li:nth-child(2),",
                &[(Punct, ":"), (Punct, "("), (Num, "2"), (Punct, "),")],
            ),
        ],
    );
}

/// The `/` that ends an unquoted value is the value's own.
#[test]
fn a_script_whose_unquoted_source_ends_in_a_slash_is_not_closed() {
    check(
        "html",
        &[(
            "<script src=a/b/>i<n</script>",
            &[
                (Punct, "<"),
                (Key, "script"),
                (Key, "src"),
                (Punct, "="),
                (Str, "a/b/"),
                (Punct, ">"),
                (Punct, "</"),
                (Key, "script"),
                (Punct, ">"),
            ],
        )],
    );
}

#[test]
fn sql_keywords_match_in_any_letter_case() {
    for word in ["select", "SELECT", "Select"] {
        assert_eq!(marked("sql", word), [[(Kw, word.to_owned())]]);
    }
    // Where the case is part of the word, another case is a name.
    assert!(marked("go", "Return")[0].is_empty());
}

/// What a script or a style sheet inside HTML holds is text up to its closing tag: `i<n` opens no tag there.
#[test]
fn a_script_in_html_is_text() {
    check(
        "html",
        &[
            (
                "<script src=a>for(;i<n;){",
                &[
                    (Punct, "<"),
                    (Key, "script"),
                    (Key, "src"),
                    (Punct, "="),
                    (Str, "a"),
                    (Punct, ">"),
                ],
            ),
            ("x = '<b' <!-- }", &[]),
            (
                "</SCRIPT><p>",
                &[
                    (Punct, "</"),
                    (Key, "SCRIPT"),
                    (Punct, "><"),
                    (Key, "p"),
                    (Punct, ">"),
                ],
            ),
        ],
    );
    // One that closes itself holds nothing.
    assert_eq!(marked("svg", "<style/><g>")[0][3], (Key, "g".into()));
}

#[test]
fn a_css_selector_list_has_no_properties() {
    check(
        "css",
        &[
            ("a:popover-open,", &[(Punct, ":"), (Punct, ",")]),
            ("input:-webkit-autofill,", &[(Punct, ":-"), (Punct, ",")]),
            (
                "display:-webkit-box,",
                &[(Key, "display"), (Punct, ":-"), (Punct, ",")],
            ),
            ("a:hover,", &[(Punct, ":"), (Punct, ",")]),
            ("a:focus {", &[(Punct, ":"), (Punct, "{")]),
            (
                "  font-family: a,",
                &[(Key, "font-family"), (Punct, ":"), (Punct, ",")],
            ),
        ],
    );
}

#[test]
fn c_has_digit_separators() {
    check(
        "c",
        &[(
            "1'000'000; '1'",
            &[(Num, "1'000'000"), (Punct, ";"), (Str, "'1'")],
        )],
    );
}

/// MySQL escapes with a backslash, quotes strings with `"` too and has `#` comments; standard SQL has none of that.
#[test]
fn mysql_has_its_own_strings_and_comments() {
    check(
        "mysql",
        &[
            (
                "SELECT 'it\\'s', 'it''s', \"a\" # b",
                &[
                    (Kw, "SELECT"),
                    (Str, "'it\\'s'"),
                    (Punct, ","),
                    (Str, "'it''s'"),
                    (Punct, ","),
                    (Str, "\"a\""),
                    (Com, "# b"),
                ],
            ),
            ("LIMIT 1", &[(Kw, "LIMIT"), (Num, "1")]),
        ],
    );
    check(
        "sql",
        &[
            (
                "FETCH 'c:\\' ONLY",
                &[(Kw, "FETCH"), (Str, "'c:\\'"), (Kw, "ONLY")],
            ),
            ("a # b", &[]),
        ],
    );
}

#[test]
fn a_diff_marks_added_removed_and_header_lines() {
    check(
        "patch",
        &[
            ("diff --git a/x b/x", &[(Key, "diff --git a/x b/x")]),
            ("index 1a2..3b4 100644", &[(Key, "index 1a2..3b4 100644")]),
            ("--- a/x", &[(Key, "--- a/x")]),
            ("+++ b/x", &[(Key, "+++ b/x")]),
            ("@@ -1,3 +1,3 @@ fn f", &[(Kw, "@@ -1,3 +1,3 @@ fn f")]),
            (" same \"text\"", &[]),
            ("-old", &[(Del, "-old")]),
            ("+new", &[(Add, "+new")]),
            // A removed `--i;` and an added `++i;` are no headers.
            ("---i;", &[(Del, "---i;")]),
            ("+++i;", &[(Add, "+++i;")]),
        ],
    );
}

/// A removed SQL comment (`-- x`) looks like the header of the old file, but no `+++ ` line follows it.
#[test]
fn a_removed_or_added_line_is_no_file_header() {
    check(
        "diff",
        &[
            ("--- a/x.sql", &[(Key, "--- a/x.sql")]),
            ("+++ b/x.sql", &[(Key, "+++ b/x.sql")]),
            ("@@ -1,2 +1,2 @@", &[(Kw, "@@ -1,2 +1,2 @@")]),
            ("--- drop old rows", &[(Del, "--- drop old rows")]),
            ("-DELETE", &[(Del, "-DELETE")]),
            ("+++ x", &[(Add, "+++ x")]),
            ("--- last", &[(Del, "--- last")]),
        ],
    );
}

#[test]
fn the_ported_sets_gain_only_names() {
    let js = "const a = load(1); // b\nlet s = `x`;";
    for name in ["tsx", "jsx", "mjs", "cjs", "TSX"] {
        assert_eq!(highlight(Some(name), js), highlight(Some("ts"), js));
    }
    let sh = "npm test --watch $HOME # go";
    assert_eq!(highlight(Some("zsh"), sh), highlight(Some("bash"), sh));
    assert!(!marked("zsh", sh)[0].is_empty());
}
