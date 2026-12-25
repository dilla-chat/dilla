//! A table-driven line lexer for the languages the Signal prototype has no rules for: [`LANGS`] says what a language's
//! comments, strings and keywords look like, and one lexer reads them all. Markup and diffs, which have no such shape,
//! have their own line readers. The lexer goes over a line once, left to right, and carries what is still open at its
//! end (a block comment, a string that spans lines, a tag) to the next line.
//!
//! It colours, it does not parse: a string's interpolated parts are string, and a regular expression, a heredoc and a
//! script inside HTML are read as plain code or text.

use std::borrow::Cow;

use super::{Token, TokenKind};
use TokenKind::{Add, Bool, Com, Del, Key, Kw, Num, Punct, Str, Text};

/// A line's token count is bounded, since each one is drawn as an element of its own (the ported engine stops after 400
/// matches for the same reason): the rest of a longer line, a minified file say, is one run of plain text.
const MAX_TOKENS: usize = 800;

/// No keyword is shorter or longer, so another word is not looked up.
const WORDS: std::ops::RangeInclusive<usize> = 2..=24;

fn punct(c: char) -> bool {
    matches!(
        c,
        '{' | '}'
            | '('
            | ')'
            | '['
            | ']'
            | ';'
            | ','
            | '.'
            | '='
            | '<'
            | '>'
            | '+'
            | '-'
            | '*'
            | '/'
            | '!'
            | '&'
            | '|'
            | '?'
            | ':'
            | '%'
            | '^'
            | '~'
    )
}

/// What a language's names, comments, strings and words look like.
pub(super) struct Lang {
    names: &'static [&'static str],
    shape: Shape,
    line_comments: &'static [&'static str],
    /// Where a line comment may start.
    comment_after: After,
    block: Option<Block>,
    /// Longest opener first.
    strings: &'static [Form],
    /// The strings whose closer depends on their opener.
    raw: Raw,
    /// The words that belong to a string when its quote follows them, in any letter case.
    prefixes: &'static [&'static str],
    /// Sorted, as `literals`; in lower case when `any_case`.
    keywords: &'static [&'static str],
    literals: &'static [&'static str],
    any_case: bool,
    /// After one of these a word is a member's name, never a keyword.
    member: &'static [&'static str],
    key: KeyRule,
    /// What a word may start with and go on with, besides letters, digits and `_`.
    word_start: &'static str,
    word_rest: &'static str,
    /// What a word may end with (Ruby's `nil?`).
    word_tail: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum Shape {
    Code,
    Markup,
    Diff,
}

#[derive(Clone, Copy, PartialEq)]
enum After {
    Anything,
    /// The line's start or a space: `a#b` is one value.
    Space,
    /// Not a word: PowerShell's `a#b` is one name.
    NoWord,
    /// Not a colon: the `//` of a bare SCSS `url(http://…)`.
    NoColon,
}

#[derive(Clone, Copy)]
struct Block {
    open: &'static str,
    close: &'static str,
    nested: bool,
    /// Ruby's `=begin` and `=end`: both at the very start of a line, and the closer's whole line is comment.
    whole_lines: bool,
}

#[derive(Clone, Copy)]
struct Form {
    open: &'static str,
    close: &'static str,
    esc: Esc,
    span: Span,
    /// `Str`, or `Text` for a quoted name.
    kind: TokenKind,
}

#[derive(Clone, Copy, PartialEq)]
enum Esc {
    None,
    /// This character takes the next one with it.
    By(char),
    /// The closer written twice is a quote in the string.
    Doubled,
}

#[derive(Clone, Copy, PartialEq)]
enum Span {
    /// Ends with its line at the latest.
    Line,
    /// May end on a later line. When none closes it, it is a typo or a cut sample and ends with its line.
    IfClosed,
    /// Spans lines, and goes to the end of the code when nothing closes it.
    Always,
    /// As `Always`, closed only at the very start of a line (PowerShell's here-strings).
    ToLineStart,
}

#[derive(Clone, Copy, PartialEq)]
enum Raw {
    None,
    Rust,
    Swift,
    Cpp,
    CSharp,
    Lua,
}

#[derive(Clone, Copy, PartialEq)]
enum KeyRule {
    None,
    /// `$name`, and with `scoped` PowerShell's `$env:name`.
    Variable {
        scoped: bool,
    },
    /// The name before `=`, and a table's name.
    Toml,
    /// The name before the line's first `=` or `:`, and a section's name.
    Ini,
    /// The name before `:` where a declaration may start.
    Css,
    /// An instruction, the first word of a line that does not go on from the one before.
    Docker(&'static [&'static str]),
}

/// A string that is open: how it ends.
struct Open {
    close: Cow<'static, str>,
    esc: Esc,
    span: Span,
    kind: TokenKind,
}

enum State {
    Code,
    Comment { depth: usize },
    Str(Open),
}

/// The language `name` selects, in any letter case.
pub(super) fn find(name: &str) -> Option<&'static Lang> {
    LANGS
        .iter()
        .find(|l| l.names.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

/// Every line of `code`, tokenized for `lang`. An empty line is one space of text, so its row keeps its height.
pub(super) fn highlight(lang: &Lang, code: &str) -> Vec<Vec<Token>> {
    let mut lexer = Lexer {
        lang,
        openers: openers(lang),
        lines: code.split('\n').collect(),
        no: 0,
        last_close: vec![None; lang.strings.len()],
        state: State::Code,
        tag: false,
        continued: false,
    };
    (0..lexer.lines.len())
        .map(|no| {
            lexer.no = no;
            lexer.line()
        })
        .collect()
}

/// A line's tokens as they are found: each a kind and where it ends (it starts where the one before ends).
struct Out {
    runs: Vec<(TokenKind, usize)>,
}

impl Out {
    /// The characters up to `end` are `kind`. Neighbours of one kind are one token.
    fn push(&mut self, kind: TokenKind, end: usize) {
        let full = self.runs.len() >= MAX_TOKENS;
        match self.runs.last_mut() {
            Some(last) if last.0 == kind => last.1 = end,
            Some(last) if full => *last = (Text, end),
            _ => self.runs.push((kind, end)),
        }
    }

    fn tokens(self, s: &[char]) -> Vec<Token> {
        if s.is_empty() {
            return vec![Token {
                kind: Text,
                text: " ".into(),
            }];
        }
        let mut from = 0;
        self.runs
            .into_iter()
            .map(|(kind, end)| {
                let text = s[from..end].iter().collect();
                from = end;
                Token { kind, text }
            })
            .collect()
    }
}

struct Lexer<'a> {
    lang: &'a Lang,
    openers: [bool; 128],
    lines: Vec<&'a str>,
    /// The line being read.
    no: usize,
    /// For each of the language's string forms: the last line that would close one open at its start, once asked for.
    last_close: Vec<Option<Option<usize>>>,
    state: State,
    /// Markup: inside a tag.
    tag: bool,
    /// Dockerfile: this line goes on from the one before.
    continued: bool,
}

/// The ASCII characters a comment or a string of `lang` may start with, by their codes: the others, most of a line's
/// punctuation, are not held against every opener.
fn openers(lang: &Lang) -> [bool; 128] {
    let raw = match lang.raw {
        Raw::None | Raw::Cpp => "",
        Raw::Rust => "'",
        Raw::Swift => "#",
        Raw::CSharp => "$\"",
        Raw::Lua => "[-",
    };
    let firsts = lang.strings.iter().map(|f| f.open);
    let firsts = firsts.chain(lang.block.map(|b| b.open));
    let firsts = firsts.chain(lang.line_comments.iter().copied());
    let mut table = [false; 128];
    for c in firsts.filter_map(|o| o.chars().next()).chain(raw.chars()) {
        table[c as usize] = true;
    }
    table
}

fn starts(s: &[char], at: usize, what: &str) -> bool {
    let mut i = at;
    what.chars().all(|c| {
        i += 1;
        s.get(i - 1) == Some(&c)
    })
}

/// The end of the run of characters `ok` takes, from `at`.
fn run(s: &[char], at: usize, ok: impl Fn(char) -> bool) -> usize {
    s[at..]
        .iter()
        .position(|c| !ok(*c))
        .map_or(s.len(), |n| at + n)
}

fn space(c: char) -> bool {
    c.is_whitespace()
}

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn quote(c: char) -> bool {
    c == '"' || c == '\''
}

/// The end of the string, its content starting at `from`, or `None` when this line does not close it.
fn find_close(s: &[char], from: usize, open: &Open) -> Option<usize> {
    let n = open.close.chars().count();
    if open.span == Span::ToLineStart {
        return (from == 0 && starts(s, 0, &open.close)).then_some(n);
    }
    let mut i = from;
    while i < s.len() {
        if open.esc == Esc::By(s[i]) {
            i += 2;
        } else if !starts(s, i, &open.close) {
            i += 1;
        } else if open.esc == Esc::Doubled && starts(s, i + n, &open.close) {
            i += 2 * n;
        } else {
            let end = i + n;
            // `"""a""""`: the quotes before the last three are the string's own.
            let triple = n >= 3 && open.close.chars().all(quote);
            return Some(if triple {
                run(s, end, |c| c == s[i])
            } else {
                end
            });
        }
    }
    None
}

/// The end of the number that starts at `at`, with its fraction, exponent and suffix.
fn number(lang: &Lang, s: &[char], at: usize) -> usize {
    let hex = s[at] == '0' && matches!(s.get(at + 1), Some('x' | 'X'));
    let mut i = at + 1;
    while let Some(&c) = s.get(i) {
        let next = s.get(i + 1).copied().unwrap_or(' ');
        let part = match c {
            '.' => next.is_ascii_digit(),
            '+' | '-' if next.is_ascii_digit() && matches!(s[i - 1], 'e' | 'E' | 'p' | 'P') => {
                hex == matches!(s[i - 1], 'p' | 'P')
            }
            // A date and a time.
            '-' | ':' => lang.key == KeyRule::Toml && next.is_ascii_digit(),
            '\'' => lang.raw == Raw::Cpp && next.is_ascii_alphanumeric(),
            '%' => lang.key == KeyRule::Css,
            _ => word_char(c),
        };
        if !part {
            break;
        }
        i += 1;
    }
    i
}

/// Whether `word` is in the sorted `list`.
fn listed(word: &[char], list: &[&str], any_case: bool) -> bool {
    if !WORDS.contains(&word.len()) || list.is_empty() {
        return false;
    }
    let mut w: String = word.iter().collect();
    if any_case {
        w.make_ascii_lowercase();
    }
    list.binary_search(&w.as_str()).is_ok()
}

impl Lexer<'_> {
    fn line(&mut self) -> Vec<Token> {
        let s: Vec<char> = self.lines[self.no].chars().collect();
        let mut out = Out { runs: Vec::new() };
        match self.lang.shape {
            Shape::Diff => out.push(diff_line(&s), s.len()),
            Shape::Markup => self.markup(&s, &mut out),
            Shape::Code => self.code(&s, &mut out),
        }
        out.tokens(&s)
    }

    /// What the line before left open, up to where it ends or the line does.
    fn resume(&mut self, s: &[char], out: &mut Out) -> usize {
        match std::mem::replace(&mut self.state, State::Code) {
            State::Code => 0,
            State::Comment { depth } => self.comment(s, 0, depth, out),
            State::Str(open) => {
                let end = find_close(s, 0, &open);
                out.push(open.kind, end.unwrap_or(s.len()));
                if end.is_none() {
                    self.state = State::Str(open);
                }
                end.unwrap_or(s.len())
            }
        }
    }

    /// The block comment open at `at`, `depth` deep. The end of its part of the line.
    fn comment(&mut self, s: &[char], at: usize, mut depth: usize, out: &mut Out) -> usize {
        let Some(b) = self.lang.block else {
            return at;
        };
        let mut i = at;
        if b.whole_lines {
            if starts(s, 0, b.close) {
                depth = 0;
            }
            i = s.len();
        }
        while depth > 0 && i < s.len() {
            if starts(s, i, b.close) {
                depth -= 1;
                i += b.close.chars().count();
            } else if b.nested && starts(s, i, b.open) {
                depth += 1;
                i += b.open.chars().count();
            } else {
                i += 1;
            }
        }
        self.state = if depth > 0 {
            State::Comment { depth }
        } else {
            State::Code
        };
        out.push(Com, i);
        i
    }

    /// The block comment that starts at `at`, if one does: its end in the line.
    fn block(&mut self, s: &[char], at: usize, out: &mut Out) -> Option<usize> {
        if self.lang.raw == Raw::Lua && starts(s, at, "--") {
            // `--` and a long bracket.
            return self.raw_string(s, at + 2, Com, out);
        }
        let b = self.lang.block?;
        if !starts(s, at, b.open) || (b.whole_lines && at > 0) {
            return None;
        }
        let from = at + b.open.chars().count();
        Some(self.comment(s, from, 1, out))
    }

    /// The string whose content starts at `from`: its end in the line. `form` is its place in the language's table.
    fn string(
        &mut self,
        s: &[char],
        from: usize,
        open: Open,
        form: Option<usize>,
        out: &mut Out,
    ) -> usize {
        if let Some(end) = find_close(s, from, &open) {
            out.push(open.kind, end);
            return end;
        }
        out.push(open.kind, s.len());
        let spans = match open.span {
            Span::Line => false,
            Span::IfClosed => form.is_some_and(|f| self.closes_later(f, &open)),
            Span::Always | Span::ToLineStart => true,
        };
        if spans {
            self.state = State::Str(open);
        }
        s.len()
    }

    /// Whether a line after this one closes a string of this form. The code is searched once a form, not once a string.
    fn closes_later(&mut self, form: usize, open: &Open) -> bool {
        let lines = &self.lines;
        let last = *self.last_close[form].get_or_insert_with(|| {
            lines.iter().rposition(|l| {
                let s: Vec<char> = l.chars().collect();
                find_close(&s, 0, open).is_some()
            })
        });
        last.is_some_and(|l| l > self.no)
    }

    /// The string of the language's table that starts at `at`, if one does: its end in the line.
    fn table_string(&mut self, s: &[char], at: usize, out: &mut Out) -> Option<usize> {
        // An apostrophe in an INI value is no string.
        if self.lang.key == KeyRule::Ini && at > 0 && word_char(s[at - 1]) {
            return None;
        }
        let forms = self.lang.strings;
        let no = forms.iter().position(|f| starts(s, at, f.open))?;
        let f = forms[no];
        let open = Open {
            close: Cow::Borrowed(f.close),
            esc: f.esc,
            span: f.span,
            kind: f.kind,
        };
        let from = at + f.open.chars().count();
        Some(self.string(s, from, open, Some(no), out))
    }

    /// The string at `at` whose closer depends on its opener, if one starts there: its end in the line. For Rust and C++
    /// `at` is just after the prefix (`r`, `R`), for the others at the first character.
    fn raw_string(
        &mut self,
        s: &[char],
        at: usize,
        kind: TokenKind,
        out: &mut Out,
    ) -> Option<usize> {
        // Each run of one character is measured at its first only, so a long one is not measured again and again.
        let first = |c: char| at == 0 || s[at - 1] != c;
        let (from, close, span) = match self.lang.raw {
            Raw::Rust => {
                let q = run(s, at, |c| c == '#');
                if s.get(q) != Some(&'"') {
                    return None;
                }
                (q + 1, format!("\"{}", "#".repeat(q - at)), Span::Always)
            }
            Raw::Swift => {
                if s.get(at) != Some(&'#') || !first('#') {
                    return None;
                }
                let q = run(s, at, |c| c == '#');
                if s.get(q) != Some(&'"') {
                    return None;
                }
                let triple = starts(s, q, "\"\"\"");
                let quotes = if triple { "\"\"\"" } else { "\"" };
                let span = if triple { Span::Always } else { Span::Line };
                let close = format!("{quotes}{}", "#".repeat(q - at));
                (q + quotes.len(), close, span)
            }
            Raw::Cpp => {
                if s.get(at) != Some(&'"') {
                    return None;
                }
                // At most 16 characters of delimiter (C++ [lex.string]).
                let paren = (at + 1..s.len().min(at + 18))
                    .find(|i| space(s[*i]) || matches!(s[*i], '(' | ')' | '\\' | '"'))
                    .filter(|i| s[*i] == '(')?;
                let delimiter: String = s[at + 1..paren].iter().collect();
                (paren + 1, format!("){delimiter}\""), Span::Always)
            }
            Raw::CSharp => {
                if !matches!(s[at], '$' | '"') || !first('$') || (s[at] == '"' && !first('"')) {
                    return None;
                }
                let q = run(s, at, |c| c == '$');
                let from = run(s, q, |c| c == '"');
                if from - q < 3 {
                    return None;
                }
                (from, "\"".repeat(from - q), Span::Always)
            }
            Raw::Lua => {
                if s.get(at) != Some(&'[') {
                    return None;
                }
                let end = run(s, at + 1, |c| c == '=');
                if s.get(end) != Some(&'[') {
                    return None;
                }
                let close = format!("]{}]", "=".repeat(end - at - 1));
                (end + 1, close, Span::Always)
            }
            Raw::None => return None,
        };
        let open = Open {
            close: Cow::Owned(close),
            esc: Esc::None,
            span,
            kind,
        };
        Some(self.string(s, from, open, None, out))
    }

    /// Whether a line comment starts at `at`.
    fn line_comment(&self, s: &[char], at: usize) -> bool {
        let before = at.checked_sub(1).map(|b| s[b]);
        self.lang.line_comments.iter().any(|m| starts(s, at, m))
            && match self.lang.comment_after {
                After::Anything => true,
                After::Space => before.is_none_or(space),
                After::NoWord => !before.is_some_and(word_char),
                After::NoColon => before != Some(':'),
            }
            // A PHP attribute.
            && !(self.lang.key == KeyRule::Variable { scoped: false } && starts(s, at, "#["))
    }

    fn code(&mut self, s: &[char], out: &mut Out) {
        let lang = self.lang;
        let mut i = self.resume(s, out);
        let indent = run(s, 0, space);
        let continued = std::mem::replace(&mut self.continued, false);
        if matches!(lang.key, KeyRule::Docker(_)) {
            // A comment or an empty line between two lines of one instruction does not end it.
            let between = indent == s.len() || s[indent] == '#';
            let last = s.iter().rfind(|c| !space(**c));
            self.continued = if between {
                continued
            } else {
                last == Some(&'\\')
            };
        }
        if i == 0 {
            i = self.line_key(s, indent, out);
        }
        // Dockerfile: the next word may be an instruction.
        let mut instruction = !continued;
        let mut from = false;
        // CSS: a declaration may start here, and this is the value of one.
        let mut declaration = true;
        let mut value = false;
        while i < s.len() {
            let c = s[i];
            if space(c) {
                i = run(s, i, space);
                out.push(Text, i);
                continue;
            }
            let opener = self.openers.get(c as usize).is_some_and(|o| *o);
            if opener {
                if let Some(end) = self.block(s, i, out) {
                    i = end;
                    continue;
                }
                if self.line_comment(s, i) {
                    i = s.len();
                    out.push(Com, i);
                    continue;
                }
            }
            if lang.key == KeyRule::Css {
                if std::mem::replace(&mut declaration, starts_declaration(s, i))
                    && let Some(end) = css_property(s, i)
                {
                    out.push(Key, end);
                    i = end;
                    value = true;
                    continue;
                }
                value &= !matches!(c, '{' | '}' | ';');
                if value && c == '#' {
                    let end = run(s, i + 1, |c| c.is_ascii_hexdigit());
                    if matches!(end - i, 4 | 5 | 7 | 9) {
                        out.push(Num, end);
                        i = end;
                        continue;
                    }
                }
            }
            if lang.key == KeyRule::Toml
                && toml_name(c)
                && (i == 0 || !toml_name(s[i - 1]))
                && let Some(end) = Some(run(s, i, toml_name)).filter(|e| equals_ahead(s, *e))
            {
                out.push(Key, end);
                i = end;
                continue;
            }
            if c == '$'
                && let KeyRule::Variable { scoped } = lang.key
                && let Some(end) = variable(s, i, scoped)
            {
                let known = listed(&s[i..end], lang.literals, lang.any_case);
                out.push(if known { Bool } else { Key }, end);
                i = end;
                continue;
            }
            if c.is_ascii_digit() {
                i = number(lang, s, i);
                out.push(Num, i);
                continue;
            }
            if word_char(c)
                || (lang.word_start.contains(c) && s.get(i + 1).is_some_and(|c| word_char(*c)))
            {
                i = self.word(s, i, &mut instruction, &mut from, out);
                continue;
            }
            if !opener {
                i += 1;
                out.push(if punct(c) { Punct } else { Text }, i);
                continue;
            }
            if lang.raw == Raw::Rust && c == '\'' {
                i = rust_quote(s, i, out);
                continue;
            }
            if !matches!(lang.raw, Raw::Rust | Raw::Cpp)
                && let Some(end) = self.raw_string(s, i, Str, out)
            {
                i = end;
                continue;
            }
            if let Some(end) = self.table_string(s, i, out) {
                if lang.key == KeyRule::Toml && equals_ahead(s, end) {
                    // A quoted key.
                    if let Some(last) = out.runs.last_mut().filter(|l| l.0 == Str) {
                        last.0 = Key;
                    }
                }
                i = end;
                continue;
            }
            i += 1;
            out.push(if punct(c) { Punct } else { Text }, i);
        }
    }

    /// The word at `at`, with the string it is the prefix of: its end.
    fn word(
        &mut self,
        s: &[char],
        at: usize,
        instruction: &mut bool,
        from: &mut bool,
        out: &mut Out,
    ) -> usize {
        let lang = self.lang;
        let mut end = run(s, at + 1, |c| word_char(c) || lang.word_rest.contains(c));
        let next = s.get(end).copied().unwrap_or(' ');
        if lang.word_tail.contains(next) && s.get(end + 1) != Some(&'=') {
            end += 1;
        }
        let word = &s[at..end];
        if quote(next) || next == '#' {
            let is = |list: &[&str]| {
                word.len() <= 3
                    && list
                        .iter()
                        .any(|p| p.chars().eq(word.iter().map(char::to_ascii_lowercase)))
            };
            let raw = match lang.raw {
                Raw::Rust => is(&["r", "br", "cr"]),
                Raw::Cpp => word.last() == Some(&'R') && is(&["r", "lr", "ur", "u8r"]),
                _ => false,
            };
            if raw {
                if let Some(e) = self.raw_string(s, end, Str, out) {
                    return e;
                }
                // `r#match` is a name.
                if next == '#' && s.get(end + 1).is_some_and(|c| word_char(*c)) {
                    let e = run(s, end + 1, word_char);
                    out.push(Text, e);
                    return e;
                }
            }
            if quote(next) && is(lang.prefixes) {
                out.push(Str, end);
                return end;
            }
        }
        let member = lang.member.iter().any(|m| {
            let n = m.len();
            // `..` is a range, not a member.
            at >= n && starts(s, at - n, m) && !(*m == "." && at > 1 && s[at - 2] == '.')
        });
        let kind = if let KeyRule::Docker(list) = lang.key
            && std::mem::replace(instruction, false)
            && listed(word, list, true)
        {
            let is = |w: &str| w.chars().eq(word.iter().map(char::to_ascii_lowercase));
            *from = is("from");
            // `ONBUILD RUN …`: another instruction follows.
            *instruction = is("onbuild");
            Key
        } else if member || (matches!(lang.key, KeyRule::Docker(_)) && !*from) {
            Text
        } else if listed(word, lang.keywords, lang.any_case) {
            Kw
        } else if listed(word, lang.literals, lang.any_case) {
            Bool
        } else {
            Text
        };
        out.push(kind, end);
        end
    }

    /// The key a line starts with (TOML's table, INI's section and name), and where the rest of the line starts.
    fn line_key(&self, s: &[char], indent: usize, out: &mut Out) -> usize {
        let named = match self.lang.key {
            KeyRule::Toml | KeyRule::Ini if s.get(indent) == Some(&'[') => {
                self.table_name(s, indent)
            }
            KeyRule::Ini => {
                let name =
                    |c: char| word_char(c) || matches!(c, '.' | '-' | '/' | '[' | ']' | ' ' | '\t');
                let end = run(s, indent, name);
                matches!(s.get(end), Some('=' | ':')).then_some((indent, end))
            }
            _ => None,
        };
        let Some((from, mut end)) = named else {
            return 0;
        };
        while end > from && space(s[end - 1]) {
            end -= 1;
        }
        if end == from {
            return 0;
        }
        if indent > 0 {
            out.push(Text, indent);
        }
        if from > indent {
            out.push(Punct, from);
        }
        out.push(Key, end);
        end
    }

    /// The name in the `[name]` or `[[name]]` that is all of the line but a comment. The last row of an array of arrays
    /// can look the same; one that starts with a number or a bracketed list does not count.
    fn table_name(&self, s: &[char], at: usize) -> Option<(usize, usize)> {
        let toml = self.lang.key == KeyRule::Toml;
        let from = at + if toml && starts(s, at, "[[") { 2 } else { 1 };
        let end = run(s, from, |c| c != ']' && c != '[');
        let close = run(s, end, |c| c == ']');
        let rest = run(s, close, space);
        let last = rest == s.len() || self.line_comment(s, rest);
        let number = toml && s.get(from).is_some_and(char::is_ascii_digit);
        let list = toml && s[from..end].contains(&',');
        (close - end == from - at && last && !number && !list).then_some((from, end))
    }

    /// Markup: tags, their attributes and comments; everything between tags is text.
    fn markup(&mut self, s: &[char], out: &mut Out) {
        let mut i = self.resume(s, out);
        // The next thing in the tag is an attribute's value.
        let mut value = false;
        while i < s.len() {
            let c = s[i];
            if !self.tag {
                if let Some(end) = self.block(s, i, out) {
                    i = end;
                    continue;
                }
                let name = i + if matches!(s.get(i + 1), Some('/' | '!' | '?')) {
                    2
                } else {
                    1
                };
                if c == '<' && s.get(name).is_some_and(|c| c.is_alphabetic() || *c == '_') {
                    out.push(Punct, name);
                    i = run(s, name, attribute_char);
                    out.push(Key, i);
                    self.tag = true;
                    value = false;
                } else {
                    i += 1;
                    out.push(Text, i);
                }
                continue;
            }
            if space(c) {
                i = run(s, i, space);
                out.push(Text, i);
            } else if c == '<' {
                // The tag before was never closed.
                self.tag = false;
            } else if c == '>' {
                self.tag = false;
                i += 1;
                out.push(Punct, i);
            } else if quote(c) {
                i = self.table_string(s, i, out).unwrap_or(i + 1);
                value = false;
            } else if value {
                i = run(s, i, |c| !space(c) && c != '>');
                out.push(Str, i);
                value = false;
            } else if attribute_char(c) {
                i = run(s, i, attribute_char);
                out.push(Key, i);
            } else {
                value = c == '=';
                i += 1;
                out.push(
                    if matches!(c, '=' | '/' | '?') {
                        Punct
                    } else {
                        Text
                    },
                    i,
                );
            }
        }
    }
}

fn attribute_char(c: char) -> bool {
    !space(c) && !quote(c) && !matches!(c, '<' | '>' | '=' | '/' | '?')
}

fn diff_line(s: &[char]) -> TokenKind {
    // `--- a/file` is a header, a removed `--i;` (`---i;`) is not.
    let header = |mark: &str| starts(s, 0, mark) && s.get(3).is_none_or(|c| space(*c));
    if header("+++") || header("---") || starts(s, 0, "diff ") || starts(s, 0, "index ") {
        Key
    } else if starts(s, 0, "@@") {
        Kw
    } else if starts(s, 0, "+") {
        Add
    } else if starts(s, 0, "-") {
        Del
    } else {
        Text
    }
}

/// Rust's `'`: a character (`'a'`, `'\n'`) or a lifetime or label (`'a`), which is text.
fn rust_quote(s: &[char], at: usize, out: &mut Out) -> usize {
    if s.get(at + 1) == Some(&'\\') {
        let open = Open {
            close: Cow::Borrowed("'"),
            esc: Esc::By('\\'),
            span: Span::Line,
            kind: Str,
        };
        let end = find_close(s, at + 1, &open).unwrap_or(s.len());
        out.push(Str, end);
        return end;
    }
    if s.len() > at + 2 && s[at + 2] == '\'' {
        out.push(Str, at + 3);
        return at + 3;
    }
    let end = run(s, at + 1, word_char);
    out.push(Text, end);
    end
}

fn toml_name(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')
}

fn equals_ahead(s: &[char], at: usize) -> bool {
    s.get(run(s, at, space)) == Some(&'=')
}

/// The end of the `$name`, `${name}` or `$scope:name` at `at`.
fn variable(s: &[char], at: usize, scoped: bool) -> Option<usize> {
    if s.get(at + 1) == Some(&'{') {
        let end = run(s, at + 2, |c| c != '}' && c != '{' && c != '$');
        return (s.get(end) == Some(&'}')).then_some(end + 1);
    }
    let end = run(s, at + 1, word_char);
    if end == at + 1 {
        return None;
    }
    let scoped =
        scoped && s.get(end) == Some(&':') && s.get(end + 1).is_some_and(|c| word_char(*c));
    Some(if scoped {
        run(s, end + 1, word_char)
    } else {
        end
    })
}

/// After this character a CSS declaration may start; not after the `{` of an SCSS `#{…}`.
fn starts_declaration(s: &[char], at: usize) -> bool {
    match s[at] {
        '{' => at == 0 || s[at - 1] != '#',
        c => c == '}' || c == ';',
    }
}

/// The end of the property at `at`: a name before `:` that no `{` follows (`a:hover {` is a selector).
fn css_property(s: &[char], at: usize) -> Option<usize> {
    let from = at + usize::from(s[at] == '$');
    let end = run(s, from, |c| word_char(c) || c == '-');
    let colon = run(s, end, space);
    if end == from || s.get(colon) != Some(&':') || s.get(colon + 1) == Some(&':') {
        return None;
    }
    let stop = (colon..s.len()).find(|i| match s[*i] {
        // `#{…}` is an SCSS interpolation.
        '{' => s[*i - 1] != '#',
        c => c == ';' || c == '}',
    });
    stop.is_none_or(|i| s[i] != '{').then_some(end)
}

const fn form(open: &'static str, close: &'static str, esc: Esc, span: Span) -> Form {
    Form {
        open,
        close,
        esc,
        span,
        kind: Str,
    }
}

const BACKSLASH: Esc = Esc::By('\\');
const DOUBLE: Form = form("\"", "\"", BACKSLASH, Span::Line);
const SINGLE: Form = form("'", "'", BACKSLASH, Span::Line);
const DOUBLE_LINES: Form = form("\"", "\"", BACKSLASH, Span::IfClosed);
const SINGLE_LINES: Form = form("'", "'", BACKSLASH, Span::IfClosed);
const TRIPLE: Form = form("\"\"\"", "\"\"\"", BACKSLASH, Span::Always);
const TRIPLE_PLAIN: Form = form("\"\"\"", "\"\"\"", Esc::None, Span::Always);
/// A name in backticks (Kotlin, Swift, MySQL).
const NAME: Form = Form {
    kind: Text,
    ..form("`", "`", Esc::None, Span::Line)
};

const C_BLOCK: Block = Block {
    open: "/*",
    close: "*/",
    nested: false,
    whole_lines: false,
};
const NESTED: Block = Block {
    nested: true,
    ..C_BLOCK
};

/// The at-rules of the CSS specifications and Sass, and the flags of a declaration.
#[rustfmt::skip]
const AT_RULES: &[&str] = &[
    "!default", "!global", "!important", "!optional", "@at-root", "@charset", "@container", "@content",
    "@counter-style", "@debug", "@each", "@else", "@error", "@extend", "@font-face", "@font-feature-values", "@for",
    "@forward", "@function", "@if", "@import", "@include", "@keyframes", "@layer", "@media", "@mixin", "@namespace",
    "@page", "@property", "@return", "@scope", "@starting-style", "@supports", "@use", "@view-transition", "@warn",
    "@while",
];

/// The Rust Reference, "Keywords": the strict ones.
#[rustfmt::skip]
const RUST: &[&str] = &[
    "Self", "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum", "extern", "fn",
    "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut", "pub", "ref", "return", "self",
    "static", "struct", "super", "trait", "type", "unsafe", "use", "where", "while",
];

/// The Go Programming Language Specification, "Keywords".
#[rustfmt::skip]
const GO: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough", "for", "func", "go",
    "goto", "if", "import", "interface", "map", "package", "range", "return", "select", "struct", "switch", "type",
    "var",
];

/// The Python Language Reference, "Keywords" (the soft ones, `match` and `type`, are names as often).
#[rustfmt::skip]
const PYTHON: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "class", "continue", "def", "del", "elif", "else", "except",
    "finally", "for", "from", "global", "if", "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass",
    "raise", "return", "try", "while", "with", "yield",
];

/// C23, 6.4.1 "Keywords", with the older spellings.
#[rustfmt::skip]
const C: &[&str] = &[
    "_Alignas", "_Alignof", "_Atomic", "_BitInt", "_Bool", "_Complex", "_Decimal128", "_Decimal32", "_Decimal64",
    "_Generic", "_Imaginary", "_Noreturn", "_Static_assert", "_Thread_local", "alignas", "alignof", "auto", "bool",
    "break", "case", "char", "const", "constexpr", "continue", "default", "do", "double", "else", "enum", "extern",
    "float", "for", "goto", "if", "inline", "int", "long", "register", "restrict", "return", "short", "signed",
    "sizeof", "static", "static_assert", "struct", "switch", "thread_local", "typedef", "typeof", "typeof_unqual",
    "union", "unsigned", "void", "volatile", "while",
];

/// C++23, [lex.key], with `final` and `override`.
#[rustfmt::skip]
const CPP: &[&str] = &[
    "alignas", "alignof", "and", "and_eq", "asm", "auto", "bitand", "bitor", "bool", "break", "case", "catch",
    "char", "char16_t", "char32_t", "char8_t", "class", "co_await", "co_return", "co_yield", "compl", "concept",
    "const", "const_cast", "consteval", "constexpr", "constinit", "continue", "decltype", "default", "delete", "do",
    "double", "dynamic_cast", "else", "enum", "explicit", "export", "extern", "final", "float", "for", "friend",
    "goto", "if", "inline", "int", "long", "mutable", "namespace", "new", "noexcept", "not", "not_eq", "operator",
    "or", "or_eq", "override", "private", "protected", "public", "register", "reinterpret_cast", "requires",
    "return", "short", "signed", "sizeof", "static", "static_assert", "static_cast", "struct", "switch", "template",
    "this", "thread_local", "throw", "try", "typedef", "typeid", "typename", "union", "unsigned", "using",
    "virtual", "void", "volatile", "wchar_t", "while", "xor", "xor_eq",
];

/// The Java Language Specification, 3.9 "Keywords", with the contextual ones that are seldom names.
#[rustfmt::skip]
const JAVA: &[&str] = &[
    "abstract", "assert", "boolean", "break", "byte", "case", "catch", "char", "class", "const", "continue",
    "default", "do", "double", "else", "enum", "extends", "final", "finally", "float", "for", "goto", "if",
    "implements", "import", "instanceof", "int", "interface", "long", "native", "new", "package", "permits",
    "private", "protected", "public", "return", "sealed", "short", "static", "strictfp", "super", "switch",
    "synchronized", "this", "throw", "throws", "transient", "try", "var", "void", "volatile", "while",
];

/// The Kotlin documentation, "Keywords and operators": the hard ones, and the soft ones and modifiers that are
/// seldom names.
#[rustfmt::skip]
const KOTLIN: &[&str] = &[
    "abstract", "actual", "annotation", "as", "break", "by", "catch", "class", "companion", "const", "constructor",
    "continue", "crossinline", "do", "else", "enum", "expect", "external", "final", "finally", "for", "fun", "if",
    "import", "in", "infix", "init", "inline", "interface", "internal", "is", "lateinit", "noinline", "object",
    "open", "operator", "out", "override", "package", "private", "protected", "public", "reified", "return",
    "sealed", "super", "suspend", "tailrec", "this", "throw", "try", "typealias", "typeof", "val", "var", "vararg",
    "when", "where", "while",
];

/// The C# reference, "C# Keywords", with the contextual ones that are seldom names.
#[rustfmt::skip]
const CSHARP: &[&str] = &[
    "abstract", "as", "async", "await", "base", "bool", "break", "byte", "case", "catch", "char", "checked",
    "class", "const", "continue", "decimal", "default", "delegate", "do", "double", "else", "enum", "event",
    "explicit", "extern", "finally", "fixed", "float", "for", "foreach", "get", "goto", "if", "implicit", "in",
    "init", "int", "interface", "internal", "is", "lock", "long", "namespace", "new", "object", "operator", "out",
    "override", "params", "partial", "private", "protected", "public", "readonly", "record", "ref", "required",
    "return", "sbyte", "sealed", "set", "short", "sizeof", "stackalloc", "static", "string", "struct", "switch",
    "this", "throw", "try", "typeof", "uint", "ulong", "unchecked", "unsafe", "ushort", "using", "var", "virtual",
    "void", "volatile", "when", "where", "while", "with", "yield",
];

/// The Swift Programming Language, "Lexical Structure": the reserved ones, and the contextual ones that are seldom
/// names.
#[rustfmt::skip]
const SWIFT: &[&str] = &[
    "Any", "Self", "actor", "as", "associatedtype", "async", "await", "borrowing", "break", "case", "catch",
    "class", "consuming", "continue", "convenience", "default", "defer", "deinit", "didSet", "do", "dynamic",
    "else", "enum", "extension", "fallthrough", "fileprivate", "final", "for", "func", "get", "guard", "if",
    "import", "in", "indirect", "infix", "init", "inout", "internal", "is", "lazy", "let", "mutating",
    "nonisolated", "nonmutating", "open", "operator", "override", "postfix", "precedencegroup", "prefix", "private",
    "protocol", "public", "repeat", "required", "rethrows", "return", "self", "set", "some", "static", "struct",
    "subscript", "super", "switch", "throw", "throws", "try", "typealias", "unowned", "var", "weak", "where",
    "while", "willSet",
];

/// The Ruby documentation, "Keywords".
#[rustfmt::skip]
const RUBY: &[&str] = &[
    "BEGIN", "END", "__ENCODING__", "__FILE__", "__LINE__", "alias", "and", "begin", "break", "case", "class",
    "def", "defined?", "do", "else", "elsif", "end", "ensure", "for", "if", "in", "module", "next", "not", "or",
    "redo", "rescue", "retry", "return", "self", "super", "then", "undef", "unless", "until", "when", "while",
    "yield",
];

/// The PHP manual, "List of Keywords".
#[rustfmt::skip]
const PHP: &[&str] = &[
    "__halt_compiler", "abstract", "and", "array", "as", "break", "callable", "case", "catch", "class", "clone",
    "const", "continue", "declare", "default", "die", "do", "echo", "else", "elseif", "empty", "enddeclare",
    "endfor", "endforeach", "endif", "endswitch", "endwhile", "enum", "eval", "exit", "extends", "final", "finally",
    "fn", "for", "foreach", "function", "global", "goto", "if", "implements", "include", "include_once",
    "instanceof", "insteadof", "interface", "isset", "list", "match", "namespace", "new", "or", "print", "private",
    "protected", "public", "readonly", "require", "require_once", "return", "static", "switch", "throw", "trait",
    "try", "unset", "use", "var", "while", "xor", "yield",
];

/// The Lua 5.4 Reference Manual, 3.1.
#[rustfmt::skip]
const LUA: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "for", "function", "goto", "if", "in", "local", "not", "or",
    "repeat", "return", "then", "until", "while",
];

/// PostgreSQL's appendix "SQL Key Words", SQLite's "SQLite Keywords" and MySQL's "Keywords and Reserved Words": the
/// ones statements are made of, without the types.
#[rustfmt::skip]
const SQL: &[&str] = &[
    "add", "all", "alter", "analyze", "and", "any", "as", "asc", "begin", "between", "by", "cascade", "case",
    "cast", "check", "collate", "column", "commit", "conflict", "constraint", "create", "cross", "current_date",
    "current_time", "current_timestamp", "database", "default", "deferrable", "delete", "desc", "distinct", "do",
    "drop", "else", "end", "except", "exists", "explain", "filter", "for", "foreign", "from", "full", "function",
    "grant", "group", "having", "if", "ilike", "in", "index", "inner", "insert", "instead", "intersect", "into",
    "is", "isnull", "join", "key", "lateral", "left", "like", "limit", "materialized", "natural", "not", "nothing",
    "notnull", "nulls", "offset", "on", "or", "order", "outer", "over", "partition", "pragma", "primary",
    "procedure", "recursive", "references", "rename", "replace", "restrict", "returning", "returns", "revoke",
    "right", "rollback", "row", "rows", "savepoint", "schema", "select", "set", "similar", "some", "table", "temp",
    "temporary", "then", "to", "transaction", "trigger", "truncate", "union", "unique", "update", "using", "vacuum",
    "values", "view", "when", "where", "window", "with", "without",
];

/// The Dockerfile reference.
#[rustfmt::skip]
const INSTRUCTIONS: &[&str] = &[
    "add", "arg", "cmd", "copy", "entrypoint", "env", "expose", "from", "healthcheck", "label", "maintainer",
    "onbuild", "run", "shell", "stopsignal", "user", "volume", "workdir",
];

/// The PowerShell documentation, "about_Reserved_Words".
#[rustfmt::skip]
const POWERSHELL: &[&str] = &[
    "begin", "break", "catch", "class", "clean", "continue", "data", "define", "do", "dynamicparam", "else",
    "elseif", "end", "enum", "exit", "filter", "finally", "for", "foreach", "from", "function", "hidden", "if",
    "in", "param", "process", "return", "static", "switch", "throw", "trap", "try", "until", "using", "var",
    "while",
];

/// A language with C's comments and strings; every other one is told by what differs.
const BASE: Lang = Lang {
    names: &[],
    shape: Shape::Code,
    line_comments: &["//"],
    comment_after: After::Anything,
    block: Some(C_BLOCK),
    strings: &[DOUBLE, SINGLE],
    raw: Raw::None,
    prefixes: &[],
    keywords: &[],
    literals: &[],
    any_case: false,
    member: &[],
    key: KeyRule::None,
    word_start: "",
    word_rest: "",
    word_tail: "",
};

const CSS: Lang = Lang {
    names: &["css"],
    line_comments: &[],
    keywords: AT_RULES,
    any_case: true,
    key: KeyRule::Css,
    word_start: "@!",
    word_rest: "-",
    ..BASE
};

static LANGS: &[Lang] = &[
    Lang {
        names: &["rust", "rs"],
        block: Some(NESTED),
        strings: &[DOUBLE_LINES],
        raw: Raw::Rust,
        prefixes: &["b", "c"],
        keywords: RUST,
        literals: &["false", "true"],
        ..BASE
    },
    Lang {
        names: &["go", "golang"],
        strings: &[DOUBLE, SINGLE, form("`", "`", Esc::None, Span::IfClosed)],
        keywords: GO,
        literals: &["false", "nil", "true"],
        ..BASE
    },
    Lang {
        names: &["python", "py"],
        line_comments: &["#"],
        block: None,
        strings: &[
            TRIPLE,
            form("'''", "'''", BACKSLASH, Span::Always),
            DOUBLE,
            SINGLE,
        ],
        prefixes: &["b", "br", "f", "fr", "r", "rb", "rf", "rt", "t", "tr", "u"],
        keywords: PYTHON,
        literals: &["False", "None", "True"],
        ..BASE
    },
    Lang {
        names: &["c", "h"],
        prefixes: &["l", "u", "u8"],
        keywords: C,
        literals: &["NULL", "false", "nullptr", "true"],
        ..BASE
    },
    Lang {
        names: &["cpp", "c++", "cc", "cxx", "hpp"],
        raw: Raw::Cpp,
        prefixes: &["l", "u", "u8"],
        keywords: CPP,
        literals: &["NULL", "false", "nullptr", "true"],
        ..BASE
    },
    Lang {
        names: &["java"],
        strings: &[TRIPLE, DOUBLE, SINGLE],
        keywords: JAVA,
        literals: &["false", "null", "true"],
        ..BASE
    },
    Lang {
        names: &["kotlin", "kt"],
        block: Some(NESTED),
        strings: &[TRIPLE_PLAIN, DOUBLE, SINGLE, NAME],
        keywords: KOTLIN,
        literals: &["false", "null", "true"],
        member: &["."],
        ..BASE
    },
    Lang {
        names: &["csharp", "cs", "c#"],
        strings: &[
            form("$@\"", "\"", Esc::Doubled, Span::Always),
            form("@$\"", "\"", Esc::Doubled, Span::Always),
            form("@\"", "\"", Esc::Doubled, Span::Always),
            form("$\"", "\"", BACKSLASH, Span::Line),
            DOUBLE,
            SINGLE,
        ],
        raw: Raw::CSharp,
        keywords: CSHARP,
        literals: &["false", "null", "true"],
        ..BASE
    },
    Lang {
        names: &["swift"],
        block: Some(NESTED),
        strings: &[TRIPLE, DOUBLE, NAME],
        raw: Raw::Swift,
        keywords: SWIFT,
        literals: &["false", "nil", "true"],
        member: &["."],
        ..BASE
    },
    Lang {
        names: &["ruby", "rb"],
        line_comments: &["#"],
        block: Some(Block {
            open: "=begin",
            close: "=end",
            nested: false,
            whole_lines: true,
        }),
        strings: &[DOUBLE_LINES, SINGLE_LINES],
        keywords: RUBY,
        literals: &["false", "nil", "true"],
        member: &["."],
        word_tail: "?!",
        ..BASE
    },
    Lang {
        names: &["php"],
        line_comments: &["//", "#"],
        strings: &[DOUBLE_LINES, SINGLE_LINES],
        keywords: PHP,
        literals: &["false", "null", "true"],
        any_case: true,
        member: &["->"],
        key: KeyRule::Variable { scoped: false },
        ..BASE
    },
    Lang {
        names: &["lua"],
        line_comments: &["--"],
        block: None,
        raw: Raw::Lua,
        keywords: LUA,
        literals: &["false", "nil", "true"],
        ..BASE
    },
    Lang {
        names: &["sql", "postgres", "postgresql", "sqlite", "mysql"],
        line_comments: &["--"],
        strings: &[
            form("'", "'", Esc::Doubled, Span::IfClosed),
            // A quoted name.
            Form {
                kind: Text,
                ..form("\"", "\"", Esc::Doubled, Span::Line)
            },
            NAME,
        ],
        prefixes: &["b", "e", "n", "x"],
        keywords: SQL,
        literals: &["false", "null", "true"],
        any_case: true,
        member: &["."],
        ..BASE
    },
    Lang {
        names: &["toml"],
        line_comments: &["#"],
        block: None,
        strings: &[
            TRIPLE,
            form("'''", "'''", Esc::None, Span::Always),
            DOUBLE,
            form("'", "'", Esc::None, Span::Line),
        ],
        literals: &["false", "true"],
        key: KeyRule::Toml,
        ..BASE
    },
    Lang {
        names: &["ini", "conf"],
        line_comments: &["#", ";"],
        comment_after: After::Space,
        block: None,
        literals: &["false", "null", "true"],
        any_case: true,
        key: KeyRule::Ini,
        ..BASE
    },
    Lang {
        names: &["html", "xml", "svg"],
        shape: Shape::Markup,
        line_comments: &[],
        block: Some(Block {
            open: "<!--",
            close: "-->",
            nested: false,
            whole_lines: false,
        }),
        strings: &[
            form("\"", "\"", Esc::None, Span::IfClosed),
            form("'", "'", Esc::None, Span::IfClosed),
        ],
        ..BASE
    },
    CSS,
    Lang {
        names: &["scss"],
        line_comments: &["//"],
        comment_after: After::NoColon,
        ..CSS
    },
    Lang {
        names: &["diff", "patch"],
        shape: Shape::Diff,
        ..BASE
    },
    Lang {
        names: &["dockerfile", "docker"],
        line_comments: &["#"],
        comment_after: After::Space,
        block: None,
        // `FROM … AS …`.
        keywords: &["as"],
        any_case: true,
        key: KeyRule::Docker(INSTRUCTIONS),
        ..BASE
    },
    Lang {
        names: &["powershell", "ps1"],
        line_comments: &["#"],
        comment_after: After::NoWord,
        block: Some(Block {
            open: "<#",
            close: "#>",
            nested: false,
            whole_lines: false,
        }),
        strings: &[
            form("@\"", "\"@", Esc::None, Span::ToLineStart),
            form("@'", "'@", Esc::None, Span::ToLineStart),
            form("\"", "\"", Esc::By('`'), Span::IfClosed),
            form("'", "'", Esc::Doubled, Span::IfClosed),
        ],
        keywords: POWERSHELL,
        literals: &["$false", "$null", "$true"],
        any_case: true,
        member: &["."],
        key: KeyRule::Variable { scoped: true },
        word_rest: "-",
        ..BASE
    },
];

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::super::{Token, TokenKind, highlight};
    use TokenKind::{Add, Bool, Com, Del, Key, Kw, Num, Punct, Str, Text};

    /// One name of each language of this file.
    const EACH: [&str; 21] = [
        "rust",
        "go",
        "python",
        "c",
        "cpp",
        "java",
        "kotlin",
        "csharp",
        "swift",
        "ruby",
        "php",
        "lua",
        "sql",
        "toml",
        "ini",
        "html",
        "css",
        "scss",
        "diff",
        "dockerfile",
        "powershell",
    ];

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
        for lang in super::LANGS {
            let instructions: &[&str] = match lang.key {
                super::KeyRule::Docker(list) => list,
                _ => &[],
            };
            for list in [lang.keywords, lang.literals, instructions] {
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
        for lang in EACH {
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
        const PIECES: [&str; 48] = [
            "\"", "'", "`", "\\", "/*", "*/", "//", "#", "--", "[[", "]]", "[=[", "]=]", "<!--",
            "-->", "<", ">", "</", "<#", "#>", "@\"", "\"@", "@'", "'@", "r#", "R\"x(", ")x\"",
            "$", "${", "}", "{", ":", "=", ";", ".", "é", "🙂", "ש", "\u{301}", "\r", " ", "\n",
            "\n", "0x1e+", "1.", "if", "a-b", "\n=begin",
        ];
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        for lang in EACH {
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

    /// The time of the first run under 50 ms, or the fastest of five: a busy machine does not fail a test.
    fn fastest(lang: &str, code: &str) -> Duration {
        let mut best = Duration::MAX;
        for _ in 0..5 {
            let at = Instant::now();
            std::hint::black_box(highlight(Some(lang), code));
            best = best.min(at.elapsed());
            if best < Duration::from_millis(50) {
                break;
            }
        }
        best
    }

    #[test]
    fn a_100_000_character_line_is_tokenized_in_under_50_ms() {
        let code = "a(b);".repeat(20_000);
        assert_eq!(code.chars().count(), 100_000);
        for lang in EACH {
            let took = fastest(lang, &code);
            assert!(took < Duration::from_millis(50), "{lang}: {took:?}");
        }
    }

    /// Openers that are never closed, over and over: the work grows with the text, not with its square.
    #[test]
    fn no_repeated_opener_makes_the_lexer_quadratic() {
        for unit in [
            "\"", "'", "`", "#", "$", "[=", "r#", "--[", "$\"", "R\"", "{a:", "#{a:", "a-", "a ",
            "${", "<a ", "\"\n", "'\n", "\\\"\n",
        ] {
            let code = unit.repeat(20_000 / unit.len());
            for lang in EACH {
                let took = fastest(lang, &code);
                assert!(
                    took < Duration::from_millis(250),
                    "{lang} {unit:?}: {took:?}"
                );
            }
        }
    }

    #[test]
    fn sql_keywords_match_in_any_letter_case() {
        for word in ["select", "SELECT", "Select"] {
            assert_eq!(marked("sql", word), [[(Kw, word.to_owned())]]);
        }
        // Where the case is part of the word, another case is a name.
        assert!(marked("go", "Return")[0].is_empty());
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
}
