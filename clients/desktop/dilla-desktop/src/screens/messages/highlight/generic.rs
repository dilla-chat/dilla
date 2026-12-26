//! A table-driven line lexer for the languages the Signal prototype has no rules for: [`LANGS`] says what a language's
//! comments, strings and keywords look like, and one lexer reads them all. Markup and diffs, which have no such shape,
//! have their own line readers. The lexer goes over a line once, left to right, and carries what is still open at its
//! end (a block comment, a string that spans lines, a tag) to the next line.
//!
//! It colours, it does not parse: a string's interpolated parts are string, and a regular expression, a heredoc and a
//! script inside HTML are read as plain code or text.

use std::borrow::Cow;

use super::{Token, TokenKind, bump, run};
use TokenKind::{Add, Bool, Com, Del, Key, Kw, Num, Punct, Str, Text};

mod langs;
#[cfg(test)]
mod tests;

use langs::{LANGS, PSEUDO_CLASSES};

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
    /// What looks like a line comment and is none: PHP's attributes (`#[…]`).
    no_comment: Option<&'static str>,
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
    /// A keyword right before one `:` is a name too (Swift's argument labels, Ruby's hash keys), but for `default:`.
    labels: bool,
    key: KeyRule,
    /// What a word may start with and go on with, besides letters, digits and `_`.
    word_start: &'static str,
    word_rest: &'static str,
    /// What a word may end with (Ruby's `nil?`).
    word_tail: &'static str,
    /// `1'000` is one number.
    digit_quotes: bool,
    /// `2026-12-25T08:00:00Z` is one number.
    dates: bool,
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
    /// The closer's length, and whether it is three or more quotes and nothing else: a C# raw string's closer can be as long
    /// as its line, and is measured once, not at each line it stays open.
    len: usize,
    quotes: bool,
    esc: Esc,
    span: Span,
    kind: TokenKind,
}

impl Open {
    fn new(close: Cow<'static, str>, esc: Esc, span: Span, kind: TokenKind) -> Self {
        let len = close.chars().count();
        bump(len);
        Self {
            len,
            quotes: len >= 3 && close.chars().all(quote),
            close,
            esc,
            span,
            kind,
        }
    }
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
        text_until: None,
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
    /// Markup: the closing tag that ends the text of the `<script>` or `<style>` whose tag is open or was the last one.
    text_until: Option<&'static str>,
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
        bump(1);
        s.get(i - 1) == Some(&c)
    })
}

fn starts_any_case(s: &[char], at: usize, what: &str) -> bool {
    let mut i = at;
    what.chars().all(|c| {
        i += 1;
        bump(1);
        s.get(i - 1).is_some_and(|s| s.eq_ignore_ascii_case(&c))
    })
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
    if s.is_empty() {
        return None;
    }
    let n = open.len;
    if open.span == Span::ToLineStart {
        return (from == 0 && starts(s, 0, &open.close)).then_some(n);
    }
    let mut i = from;
    while i < s.len() {
        bump(1);
        if open.esc == Esc::By(s[i]) {
            i += 2;
        } else if open.quotes && open.close.starts_with(s[i]) {
            // Each run of quotes is measured once: too short a one is skipped whole, and of a longer one (`"""a""""`) the
            // quotes before the last ones are the string's own.
            let end = run(s, i, |c| c == s[i]);
            if end - i >= n {
                return Some(end);
            }
            i = end;
        } else if !starts(s, i, &open.close) {
            i += 1;
        } else if open.esc == Esc::Doubled && starts(s, i + n, &open.close) {
            i += 2 * n;
        } else {
            return Some(i + n);
        }
    }
    None
}

/// The end of the number that starts at `at`, with its fraction, exponent and suffix.
fn number(lang: &Lang, s: &[char], at: usize) -> usize {
    let hex = s[at] == '0' && matches!(s.get(at + 1), Some('x' | 'X'));
    let mut i = at + 1;
    while let Some(&c) = s.get(i) {
        bump(1);
        let next = s.get(i + 1).copied().unwrap_or(' ');
        let part = match c {
            '.' => next.is_ascii_digit(),
            '+' | '-' if next.is_ascii_digit() && matches!(s[i - 1], 'e' | 'E' | 'p' | 'P') => {
                hex == matches!(s[i - 1], 'p' | 'P')
            }
            // A date and a time.
            '-' | ':' => lang.dates && next.is_ascii_digit(),
            '\'' => lang.digit_quotes && next.is_ascii_alphanumeric(),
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
        bump(s.len());
        let mut out = Out { runs: Vec::new() };
        match self.lang.shape {
            Shape::Diff => out.push(self.diff(&s), s.len()),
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
            bump(1);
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
                bump(s.len());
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
        let open = Open::new(Cow::Borrowed(f.close), f.esc, f.span, f.kind);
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
        let open = Open::new(Cow::Owned(close), Esc::None, span, kind);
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
            && !self.lang.no_comment.is_some_and(|n| starts(s, at, n))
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
            bump(1);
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
        let label = lang.labels
            && s.get(end) == Some(&':')
            && s.get(end + 1) != Some(&':')
            && !"default".chars().eq(word.iter().copied());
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
        } else if !label && listed(word, lang.keywords, lang.any_case) {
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
                // The `:` of a URL ends no name: `proxy_pass http://…`.
                let url = starts(s, end, "://");
                (matches!(s.get(end), Some('=' | ':')) && !url).then_some((indent, end))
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

    /// A diff's line is of one kind.
    fn diff(&self, s: &[char]) -> TokenKind {
        // The two lines that name a file come as a pair. Alone, `--- x` is a removed SQL comment and `+++ x` an added `++ x`.
        let other = |no: Option<usize>, mark: &str| {
            no.and_then(|n| self.lines.get(n))
                .is_some_and(|l| l.starts_with(mark))
        };
        let file = starts(s, 0, "--- ") && other(Some(self.no + 1), "+++ ")
            || starts(s, 0, "+++ ") && other(self.no.checked_sub(1), "--- ");
        if file || starts(s, 0, "diff ") || starts(s, 0, "index ") {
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

    /// Markup: tags, their attributes and comments; everything between tags is text.
    fn markup(&mut self, s: &[char], out: &mut Out) {
        let mut i = self.resume(s, out);
        // The next thing in the tag is an attribute's value.
        let mut value = false;
        // Where the last `/` that is not part of a value ends.
        let mut slash = 0;
        while i < s.len() {
            bump(1);
            let c = s[i];
            if !self.tag {
                if let Some(close) = self.text_until {
                    if !starts_any_case(s, i, close) {
                        i += 1;
                        out.push(Text, i);
                        continue;
                    }
                    self.text_until = None;
                }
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
                    self.text_until = ["</script", "</style"].into_iter().find(|close| {
                        let tag = &close[2..];
                        i - name == tag.len() && s[name - 1] == '<' && starts_any_case(s, name, tag)
                    });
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
                self.text_until = None;
            } else if c == '>' {
                self.tag = false;
                if i > 0 && slash == i {
                    // `<style/>` holds nothing.
                    self.text_until = None;
                }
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
                if c == '/' {
                    slash = i;
                }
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

/// Rust's `'`: a character (`'a'`, `'\n'`) or a lifetime or label (`'a`), which is text.
fn rust_quote(s: &[char], at: usize, out: &mut Out) -> usize {
    if s.get(at + 1) == Some(&'\\') {
        let open = Open::new(Cow::Borrowed("'"), Esc::By('\\'), Span::Line, Str);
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
    let after = run(s, colon + 1, |c| word_char(c) || c == '-');
    let pseudo = listed(&s[colon + 1..after], PSEUDO_CLASSES, true);
    let stop = (colon..s.len()).find(|i| match s[*i] {
        // `#{…}` is an SCSS interpolation.
        '{' => s[*i - 1] != '#',
        c => c == ';' || c == '}',
    });
    bump(stop.unwrap_or(s.len()) - colon);
    let property = match stop {
        Some(i) => s[i] != '{',
        // `a:hover,` is part of a selector list.
        None => !(pseudo && s.iter().rfind(|c| !space(**c)) == Some(&',')),
    };
    property.then_some(end)
}
