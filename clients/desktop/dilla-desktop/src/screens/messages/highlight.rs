//! A tiny line tokenizer for code blocks (port of `packages/ui/src/CodeBlock/highlight.ts`, README §6.4, ported rule for
//! rule from the Signal prototype's `hl()`): yaml, json, js/ts and bash. Each line is cut into tokens by trying every
//! rule and taking the earliest match (the first rule wins a tie). The rules are the web's regular expressions written by
//! hand (the lookaheads and the one lookbehind included), so the crate takes no regex dependency. The other languages, which
//! the prototype has no rules for, are [`generic`]'s.

use std::sync::{Arc, OnceLock};

use super::cache::{Lru, Shared};

mod generic;
#[cfg(test)]
mod rescan;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Key,
    Str,
    Num,
    Com,
    Bool,
    Kw,
    Punct,
    Text,
    /// An added line of a diff.
    Add,
    /// A removed line of a diff.
    Del,
}

/// One highlighted run of a message's code block. Its Debug gives the text's length only (R21: a decrypted body).
#[derive(Clone, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub text: String,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Token({:?}, {:?})",
            self.kind,
            dilla_client::state::Redacted(&self.text)
        )
    }
}

#[cfg(test)]
thread_local! {
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts `k` characters or places looked at (tests only: they hold the work to the length of the line, which a clock on a
/// busy machine cannot).
#[cfg(test)]
fn bump(k: usize) {
    WORK.with(|w| w.set(w.get() + k));
}

#[cfg(not(test))]
fn bump(_: usize) {}

/// The end of the run of characters `ok` takes, from `at`.
fn run(s: &[char], at: usize, ok: impl Fn(char) -> bool) -> usize {
    let end = s.iter().skip(at).position(|c| !ok(*c));
    let end = end.map_or(s.len().max(at), |n| at + n);
    bump(end - at + 1);
    end
}

/// Whether a rule matches at a place in the rest of the line: where the match ends.
type Rule = fn(&[char], usize) -> Option<usize>;

/// What of the rest of the line before a match the rule looks at, besides the one character a `\b` does.
#[derive(Clone, Copy, PartialEq)]
enum Before {
    Nothing,
    /// `^`: it matches at the start only.
    Start,
    /// The line's last terminator: `.*$` crosses none, so it matches after that one only.
    Terminator,
    /// The pipe before a command, which a token can take from the rest while the command is still ahead.
    Pipe,
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn js_space(c: char) -> bool {
    (c.is_whitespace() && c != '\u{85}') || c == '\u{feff}'
}

/// `\b` at `at`.
fn boundary(s: &[char], at: usize) -> bool {
    let before = at > 0 && word(s[at - 1]);
    let after = s.get(at).is_some_and(|c| word(*c));
    before != after
}

fn is_line_end(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `#.*$`, tried where no line terminator is left ([`Before::Terminator`]).
fn hash_comment(s: &[char], p: usize) -> Option<usize> {
    s[p..].starts_with(&['#']).then_some(s.len())
}

/// `//.*$`, as [`hash_comment`].
fn slash_comment(s: &[char], p: usize) -> Option<usize> {
    s[p..].starts_with(&['/', '/']).then_some(s.len())
}

/// `q(?:[^q\\]|\\.)*q` at `p`: the end of the string, or `None`.
fn quoted_escaped(s: &[char], p: usize, q: char) -> Option<usize> {
    if s.get(p) != Some(&q) {
        return None;
    }
    // The quote before this one was tried and did not match. If it read this quote as an escaped one, it went on from here
    // just as this one would, so this one does not match either: neither closes, or both close at one place, where a JSON
    // key has no colon for either.
    if let Some(before) = s[..p].iter().rposition(|c| *c == q) {
        let between = &s[before + 1..p];
        bump(between.len());
        let mut i = 0;
        while i < between.len() {
            if between[i] != '\\' {
                i += 1;
            } else if between.get(i + 1).is_some_and(|c| is_line_end(*c)) {
                // It stopped here, before this quote.
                break;
            } else {
                i += 2;
            }
        }
        // Past the end: its last step took a backslash and this quote.
        if i > between.len() {
            return None;
        }
    }
    let mut i = p + 1;
    while i < s.len() {
        bump(1);
        match s[i] {
            c if c == q => return Some(i + 1),
            '\\' => {
                if s.get(i + 1).is_none_or(|c| is_line_end(*c)) {
                    return None;
                }
                i += 2;
            }
            _ => i += 1,
        }
    }
    None
}

/// `'[^']*'` at `p`.
fn single_plain(s: &[char], p: usize) -> Option<usize> {
    if s.get(p) != Some(&'\'') {
        return None;
    }
    let end = run(s, p + 1, |c| c != '\'');
    (end < s.len()).then_some(end + 1)
}

fn yaml_str(s: &[char], p: usize) -> Option<usize> {
    quoted_escaped(s, p, '"').or_else(|| single_plain(s, p))
}

fn js_str(s: &[char], p: usize) -> Option<usize> {
    quoted_escaped(s, p, '"')
        .or_else(|| quoted_escaped(s, p, '\''))
        .or_else(|| quoted_escaped(s, p, '`'))
}

fn json_str(s: &[char], p: usize) -> Option<usize> {
    quoted_escaped(s, p, '"')
}

/// `(?=\s*:)` at `at`.
fn colon_ahead(s: &[char], at: usize) -> bool {
    s.get(run(s, at, js_space)) == Some(&':')
}

fn json_key(s: &[char], p: usize) -> Option<usize> {
    quoted_escaped(s, p, '"').filter(|e| colon_ahead(s, *e))
}

/// `^\s*(?:-\s+)?[\w.-]+(?=\s*:)`.
fn yaml_key(s: &[char], p: usize) -> Option<usize> {
    if p > 0 {
        return None;
    }
    let i = run(s, 0, js_space);
    let name = |from: usize| -> Option<usize> {
        let end = run(s, from, |c| word(c) || c == '.' || c == '-');
        (end > from && colon_ahead(s, end)).then_some(end)
    };
    // With the list prefix first, as the regex tries it.
    if s.get(i) == Some(&'-')
        && s.get(i + 1).is_some_and(|c| js_space(*c))
        && let Some(e) = name(run(s, i + 1, js_space))
    {
        return Some(e);
    }
    name(i)
}

/// `\b(a|b|...)\b` for the first word of the list that fits at `p`.
fn keyword_at(s: &[char], p: usize, words: &[&str]) -> Option<usize> {
    if !boundary(s, p) {
        return None;
    }
    words.iter().find_map(|w| {
        let end = p + w.chars().count();
        (end <= s.len() && s[p..end].iter().copied().eq(w.chars()) && boundary(s, end))
            .then_some(end)
    })
}

fn yaml_bool(s: &[char], p: usize) -> Option<usize> {
    keyword_at(s, p, &["true", "false", "null", "yes", "no"])
}

fn json_bool(s: &[char], p: usize) -> Option<usize> {
    keyword_at(s, p, &["true", "false", "null"])
}

fn js_bool(s: &[char], p: usize) -> Option<usize> {
    keyword_at(s, p, &["true", "false", "null", "undefined", "this"])
}

fn js_kw(s: &[char], p: usize) -> Option<usize> {
    keyword_at(
        s,
        p,
        &[
            "const", "let", "var", "function", "return", "if", "else", "for", "while", "import",
            "from", "export", "default", "await", "async", "new", "class", "extends", "try",
            "catch", "throw", "of", "in",
        ],
    )
}

/// `\d+(\.\d+)?` from `q` with the closing `\b` (and an exponent when asked): the end.
fn number_at(s: &[char], q: usize, exponent: bool) -> Option<usize> {
    if !boundary(s, q) {
        return None;
    }
    let digits = |from: usize| run(s, from, |c| c.is_ascii_digit());
    let e = digits(q);
    if e == q {
        return None;
    }
    // Longest first: the fraction, then the exponent, each given up when the closing \b fails.
    let mut ends = vec![e];
    if s.get(e) == Some(&'.') {
        let f = digits(e + 1);
        if f > e + 1 {
            ends.insert(0, f);
        }
    }
    let mut candidates = Vec::new();
    for base in ends {
        if exponent && s.get(base).is_some_and(|c| *c == 'e' || *c == 'E') {
            let mut k = base + 1;
            if s.get(k).is_some_and(|c| *c == '+' || *c == '-') {
                k += 1;
            }
            let x = digits(k);
            if x > k {
                candidates.push(x);
            }
        }
        candidates.push(base);
    }
    candidates.into_iter().find(|end| boundary(s, *end))
}

fn number(s: &[char], p: usize, negative: bool, exponent: bool) -> Option<usize> {
    if negative && s[p] == '-' {
        number_at(s, p + 1, exponent).or_else(|| number_at(s, p, exponent))
    } else {
        number_at(s, p, exponent)
    }
}

fn yaml_num(s: &[char], p: usize) -> Option<usize> {
    number(s, p, true, false)
}

fn json_num(s: &[char], p: usize) -> Option<usize> {
    number(s, p, true, true)
}

fn js_num(s: &[char], p: usize) -> Option<usize> {
    number(s, p, false, false)
}

fn set(s: &[char], p: usize, chars: &str) -> Option<usize> {
    chars.contains(s[p]).then_some(p + 1)
}

fn yaml_punct(s: &[char], p: usize) -> Option<usize> {
    set(s, p, ":-[]{},|>")
}

fn json_punct(s: &[char], p: usize) -> Option<usize> {
    set(s, p, "{}[],:")
}

fn js_punct(s: &[char], p: usize) -> Option<usize> {
    set(s, p, "{}()[];,.=<>+-*/!&|?:")
}

fn bash_punct(s: &[char], p: usize) -> Option<usize> {
    set(s, p, "|&;<>")
}

/// `[A-Za-z_$][\w$]*(?=\()`.
fn js_key(s: &[char], p: usize) -> Option<usize> {
    let start = |c: char| c.is_ascii_alphabetic() || c == '_' || c == '$';
    if !start(s[p]) {
        return None;
    }
    // Inside a name, digits or none after a character that starts one: that start did not match, and it ends where this
    // would.
    let digits = s[..p]
        .iter()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .count();
    bump(digits);
    if p > digits && start(s[p - digits - 1]) {
        return None;
    }
    let end = run(s, p + 1, |c| word(c) || c == '$');
    (s.get(end) == Some(&'(')).then_some(end)
}

/// `\$\{?\w+\}?`.
fn bash_var(s: &[char], p: usize) -> Option<usize> {
    if s[p] != '$' {
        return None;
    }
    let braced = s.get(p + 1) == Some(&'{');
    let mut end = if braced { run(s, p + 2, word) } else { 0 };
    if !braced || end == p + 2 {
        end = run(s, p + 1, word);
        if end == p + 1 {
            return None;
        }
    }
    if s.get(end) == Some(&'}') {
        end += 1;
    }
    Some(end)
}

/// `(^|(?<=\|\s*))[a-z][\w-]*`.
fn bash_key(s: &[char], p: usize) -> Option<usize> {
    if !s[p].is_ascii_lowercase() {
        return None;
    }
    let mut b = p;
    while b > 0 && js_space(s[b - 1]) {
        b -= 1;
    }
    bump(p - b);
    let ok = p == 0 || (b > 0 && s[b - 1] == '|');
    if !ok {
        return None;
    }
    Some(run(s, p + 1, |c| word(c) || c == '-'))
}

/// `\s--?[\w-]+`.
fn bash_flag(s: &[char], p: usize) -> Option<usize> {
    if !js_space(s[p]) || s.get(p + 1) != Some(&'-') {
        return None;
    }
    let name = |from: usize| {
        let end = run(s, from, |c| word(c) || c == '-');
        (end > from).then_some(end)
    };
    if s.get(p + 2) == Some(&'-')
        && let Some(e) = name(p + 3)
    {
        return Some(e);
    }
    name(p + 2)
}

fn rules_for(lang: Option<&str>) -> &'static [(Rule, Before, TokenKind)] {
    use Before::{Nothing, Pipe, Start, Terminator};
    use TokenKind::{Bool, Com, Key, Kw, Num, Punct, Str};
    const YAML: &[(Rule, Before, TokenKind)] = &[
        (hash_comment, Terminator, Com),
        (yaml_key, Start, Key),
        (yaml_str, Nothing, Str),
        (yaml_bool, Nothing, Bool),
        (yaml_num, Nothing, Num),
        (yaml_punct, Nothing, Punct),
    ];
    const JSON: &[(Rule, Before, TokenKind)] = &[
        (json_key, Nothing, Key),
        (json_str, Nothing, Str),
        (json_bool, Nothing, Bool),
        (json_num, Nothing, Num),
        (json_punct, Nothing, Punct),
    ];
    const JS: &[(Rule, Before, TokenKind)] = &[
        (slash_comment, Terminator, Com),
        (js_str, Nothing, Str),
        (js_kw, Nothing, Kw),
        (js_bool, Nothing, Bool),
        (js_num, Nothing, Num),
        (js_key, Nothing, Key),
        (js_punct, Nothing, Punct),
    ];
    const BASH: &[(Rule, Before, TokenKind)] = &[
        (hash_comment, Terminator, Com),
        (yaml_str, Nothing, Str),
        (bash_var, Nothing, Num),
        (bash_key, Pipe, Key),
        (bash_flag, Nothing, Bool),
        (bash_punct, Nothing, Punct),
    ];
    match lang.unwrap_or("").to_lowercase().as_str() {
        "yaml" | "yml" => YAML,
        "json" => JSON,
        "js" | "javascript" | "ts" | "typescript" | "jsx" | "tsx" | "mjs" | "cjs" => JS,
        "bash" | "sh" | "shell" | "zsh" => BASH,
        _ => &[],
    }
}

/// A rule's leftmost match in the rest of the line from `start`, as a range of the line. `kept` is the one its last search
/// found (`Some(None)`: there is none), so a line is searched once a rule and not once a token.
///
/// `tail` is the place after the line's last terminator.
///
/// A kept match still ahead is still the leftmost: what a rule sees at a place that is not the rest's first character does
/// not depend on where the rest starts, but for the first character (tried on its own) and for `Before::Pipe` (tried again).
fn next_match(
    chars: &[char],
    start: usize,
    tail: usize,
    (rule, before, _): &(Rule, Before, TokenKind),
    kept: &mut Option<Option<(usize, usize)>>,
) -> Option<(usize, usize)> {
    let rest = &chars[start..];
    let rule = |p: usize| {
        bump(1);
        if *before == Before::Terminator && start + p < tail {
            return None;
        }
        rule(rest, p)
    };
    if let Some(end) = rule(0) {
        return Some((start, start + end));
    }
    if *before == Before::Start {
        return None;
    }
    let holds = match kept {
        Some(Some((a, _))) => *a > start && (*before != Before::Pipe || rule(*a - start).is_some()),
        Some(None) => true,
        None => false,
    };
    if !holds {
        *kept = Some((1..rest.len()).find_map(|p| rule(p).map(|end| (start + p, start + end))));
    }
    kept.flatten()
}

/// One line's tokens. An empty line is one space of text, so its row keeps its height.
fn highlight_line(line: &str, rules: &[(Rule, Before, TokenKind)]) -> Vec<Token> {
    let chars: Vec<char> = line.chars().collect();
    let tail = chars.iter().rposition(|c| is_line_end(*c));
    let tail = tail.map_or(0, |at| at + 1);
    let mut out = Vec::new();
    let mut start = 0;
    let mut guard = 0;
    let mut kept = vec![None; rules.len()];
    let text = |a: usize, b: usize| chars[a..b].iter().collect::<String>();
    while start < chars.len() && guard < 400 {
        guard += 1;
        let mut best: Option<(usize, usize, TokenKind)> = None;
        for (rule, kept) in rules.iter().zip(&mut kept) {
            if let Some((a, b)) = next_match(&chars, start, tail, rule, kept)
                && best.is_none_or(|(i, _, _)| a < i)
            {
                best = Some((a, b, rule.2));
            }
        }
        match best {
            Some((a, b, kind)) if b > a => {
                if a > start {
                    out.push(Token {
                        kind: TokenKind::Text,
                        text: text(start, a),
                    });
                }
                out.push(Token {
                    kind,
                    text: text(a, b),
                });
                start = b;
            }
            _ => {
                out.push(Token {
                    kind: TokenKind::Text,
                    text: text(start, chars.len()),
                });
                start = chars.len();
                break;
            }
        }
    }
    // The guard stops a pathological line (a minified file); what is left is shown as plain text, never dropped.
    if start < chars.len() {
        out.push(Token {
            kind: TokenKind::Text,
            text: text(start, chars.len()),
        });
    }
    if out.is_empty() {
        out.push(Token {
            kind: TokenKind::Text,
            text: " ".into(),
        });
    }
    out
}

/// [`highlight`] remembered by (language, code): a code card is tokenized once, however often the log is drawn.
pub fn highlight_cached(lang: Option<&str>, code: &str) -> Arc<Vec<Vec<Token>>> {
    let key = format!("{}\u{0}{code}", lang.unwrap_or(""));
    tokens().memo(&key, || highlight(lang, code))
}

static TOKENS: OnceLock<Shared<Vec<Vec<Token>>>> = OnceLock::new();

fn tokens() -> &'static Shared<Vec<Vec<Token>>> {
    TOKENS.get_or_init(|| Shared::new(Lru::web()))
}

/// Forgets every remembered code card (its keys are decrypted code; `super::forget_memos`).
pub fn forget_cached() {
    tokens().clear();
}

/// Every line of `code`, tokenized for `lang`.
pub fn highlight(lang: Option<&str>, code: &str) -> Vec<Vec<Token>> {
    let rules = rules_for(lang);
    if rules.is_empty()
        && let Some(lang) = lang.and_then(generic::find)
    {
        return generic::highlight(lang, code);
    }
    code.split('\n').map(|l| highlight_line(l, rules)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use TokenKind::{Bool, Com, Key, Kw, Num, Punct, Str};

    fn kinds(lang: &str, line: &str) -> Vec<(TokenKind, String)> {
        highlight(Some(lang), line)[0]
            .iter()
            .filter(|t| t.kind != TokenKind::Text)
            .map(|t| (t.kind, t.text.clone()))
            .collect()
    }

    fn k(items: &[(TokenKind, &str)]) -> Vec<(TokenKind, String)> {
        items.iter().map(|(a, b)| (*a, (*b).to_owned())).collect()
    }

    fn text(lang: &str, line: &str) -> String {
        highlight(Some(lang), line)[0]
            .iter()
            .map(|t| t.text.as_str())
            .collect()
    }

    #[test]
    fn yaml_keys_match_with_a_leading_indent_and_a_list_prefix() {
        assert_eq!(kinds("yaml", "raid:"), k(&[(Key, "raid"), (Punct, ":")]));
        assert_eq!(
            kinds("yaml", "  when: \"20:00\""),
            k(&[(Key, "  when"), (Punct, ":"), (Str, "\"20:00\"")])
        );
        assert_eq!(
            kinds("yaml", "  - name: rope"),
            k(&[(Key, "  - name"), (Punct, ":")])
        );
        assert_eq!(
            kinds("yaml", "    - rope      # two"),
            k(&[(Punct, "-"), (Com, "# two")])
        );
        assert_eq!(
            kinds("yml", "troll: true"),
            k(&[(Key, "troll"), (Punct, ":"), (Bool, "true")])
        );
    }

    #[test]
    fn json_a_quoted_key_is_a_key_a_quoted_value_a_string() {
        assert_eq!(
            kinds("json", "\"party\": [\"Ada\", 6]"),
            k(&[
                (Key, "\"party\""),
                (Punct, ":"),
                (Punct, "["),
                (Str, "\"Ada\""),
                (Punct, ","),
                (Num, "6"),
                (Punct, "]"),
            ])
        );
    }

    #[test]
    fn js_and_ts_keywords_and_function_names() {
        assert_eq!(
            kinds("ts", "const a = load(1);"),
            k(&[
                (Kw, "const"),
                (Punct, "="),
                (Key, "load"),
                (Punct, "("),
                (Num, "1"),
                (Punct, ")"),
                (Punct, ";"),
            ])
        );
    }

    #[test]
    fn bash_the_command_flags_variables_and_comments() {
        assert_eq!(
            kinds("sh", "npm test --watch $HOME # go"),
            k(&[
                (Key, "npm"),
                (Bool, " --watch"),
                (Num, "$HOME"),
                (Com, "# go")
            ])
        );
        assert_eq!(
            kinds("bash", "a | grep -v x"),
            k(&[(Key, "a"), (Punct, "|"), (Bool, " -v")])
        );
    }

    #[test]
    fn numbers_take_a_fraction_an_exponent_and_a_sign() {
        assert_eq!(kinds("json", "-1.5e3"), k(&[(Num, "-1.5e3")]));
        assert_eq!(
            kinds("yaml", "x: 1.5x")[..3].to_vec(),
            k(&[(Key, "x"), (Punct, ":"), (Num, "1")])
        );
    }

    #[test]
    fn a_line_over_the_guard_keeps_every_character() {
        let line = format!(
            "{{{}}}",
            (0..300)
                .map(|i| format!("\"k{i}\":{i}"))
                .collect::<Vec<_>>()
                .join(",")
        );
        assert!(line.len() > 2000);
        assert_eq!(text("json", &line), line);
    }

    #[test]
    fn an_empty_line_is_one_space_and_an_unknown_language_plain_text() {
        let lines = highlight(Some("yaml"), "a: 1\n\nb: 2");
        assert_eq!(
            lines[1],
            vec![Token {
                kind: TokenKind::Text,
                text: " ".into()
            }]
        );
        assert_eq!(
            highlight(Some("cobol"), "fn main() {}")[0],
            vec![Token {
                kind: TokenKind::Text,
                text: "fn main() {}".into()
            }]
        );
        assert_eq!(highlight(None, "x")[0][0].text, "x");
    }

    /// Every line the generator makes gets the tokens the engine cut when it searched the whole rest of the line for each
    /// of them.
    #[test]
    fn the_ported_rules_cut_the_same_tokens_as_the_rescan() {
        const PIECES: [&str; 70] = [
            "\"a\":", "\"b\" :", "\"c\"", "f(", "$x1(", "0x", "x00", "\"", "'", "`", "\\", "#",
            "//", "/", "$", "${", "}", "{", "|", " | ", "&", ";", ":", " :", ",", "(", ")", "[",
            "]", "=", "<", ">", "-", "--", " -v", " --a-b", ".", "_", " ", "  ", "\t", "\r",
            "\u{85}", "\u{2028}", "\u{feff}", "é", "🙂", "a", "b1", "1", "0", "1.5", "1e9",
            "-2.5e-3", "e+", "x", "Z", "if", "in", "of", "true", "false", "null", "no", "yes",
            "this", "const", "return", "grep", "word",
        ];
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        for lang in ["yaml", "json", "js", "bash"] {
            for round in 0..2500 {
                // Few different pieces make a line that repeats, and so one that a kept match can go stale in.
                let kinds: Vec<&str> = (0..1 + next(8))
                    .map(|_| PIECES[next(PIECES.len())])
                    .collect();
                let len = if round % 250 == 0 { 900 } else { 1 + next(30) };
                let line: String = (0..len).map(|_| kinds[next(kinds.len())]).collect();
                let new = highlight_line(&line, rules_for(Some(lang)));
                let old = rescan::highlight_line(&line, rescan::rules_for(Some(lang)));
                assert!(new == old, "{lang}: {line:?}");
            }
        }
    }

    /// The most places and characters the ported rules may look at for each one of a line, with each of its (at most
    /// seven) rules.
    const LOOKS: usize = 12;

    fn work_of(run: impl FnOnce()) -> usize {
        let before = WORK.with(std::cell::Cell::get);
        run();
        WORK.with(std::cell::Cell::get) - before
    }

    /// A line is searched once a rule, not once a token. The engine before looked at the whole rest again for each token,
    /// so the bound does not hold for it.
    #[test]
    fn the_ported_rules_do_work_in_proportion_to_the_line() {
        for unit in [
            "a(b);",
            "a ",
            "\"a\": 1, ",
            "| a -b $c ",
            "- a: 'b' ",
            "//",
            "#",
            "0x",
            "x00",
            "a",
            // A quote that a quote before it reads as escaped.
            "\\\"",
            "a\\\"",
            "\\'",
            // A line terminator after an escaped backslash: the string goes on over it.
            "\\\\\r\\\"",
            "\\\\\u{2028}\\\"",
        ] {
            for len in [3_990, 16_000] {
                check_work(&(unit.repeat(len / unit.len()) + "\r"), LOOKS, unit);
            }
        }
        let line = "a(b);".repeat(3_990 / 5);
        let before = work_of(|| drop(rescan::highlight_line(&line, rescan::rules_for(Some("js")))));
        assert!(
            before > 10 * LOOKS * line.len(),
            "the engine before: {before}"
        );
    }

    #[track_caller]
    fn check_work(line: &str, looks: usize, what: &str) {
        for lang in ["yaml", "json", "js", "bash"] {
            let work = work_of(|| drop(highlight(Some(lang), line)));
            let n = line.chars().count();
            assert!(work >= n, "{lang} {what:?}: the work is counted");
            assert!(
                work <= looks * n,
                "{lang} {what:?} {n}: {work} is over {looks} a character"
            );
        }
    }

    /// A line made of two parts: many places where a match may start, then what refuses each of them.
    #[test]
    fn a_line_of_two_parts_takes_work_in_proportion_to_it() {
        for len in [3_990, 16_000] {
            let half = |unit: &str| unit.repeat(len / 2 / unit.len());
            for (head, middle, tail) in [
                // No comment: a line terminator comes after every marker.
                (half("/"), "\r", half("a")),
                (half("#"), "\r", half("a")),
                (half("//a"), "\u{2028}", half("a ")),
                (half("# "), "\r", half("\"")),
                // JSON: the string closes at its end and is no key.
                ("\"".to_owned() + &half("\\\""), "", half("\\\"") + "\""),
                (half("\\\""), "\\\r", half("\\\"")),
                (half("'"), "\\", half("\"")),
            ] {
                let line = format!("{head}{middle}{tail}");
                let what: String = line.chars().take(4).collect();
                check_work(&line, LOOKS, &what);
            }
        }
    }

    /// Two rules read a long name again at each token of its line: YAML's key, and bash's command after a pipe. The stop
    /// after 400 matches bounds that, so the work still grows with the line and not with its square.
    #[test]
    fn a_name_read_again_at_each_token_is_bounded_by_the_match_limit() {
        for len in [3_990, 16_000] {
            for unit in ["-", "a-", "1.", "--a"] {
                check_work(&unit.repeat(len / unit.len()), 400 + LOOKS, unit);
            }
            let line = ";".repeat(399) + "| " + &"a".repeat(len - 401);
            check_work(&line, 400 + LOOKS, ";| a");
        }
    }

    /// A Bot's body may be 16,000 bytes: its code is kept too, or it would be tokenized again at each draw.
    #[test]
    fn a_bots_longest_card_is_tokenized_once() {
        let code = "let a = 1;\n".repeat(16_000 / 11);
        let first = highlight_cached(Some("typescript"), &code);
        assert!(Arc::ptr_eq(
            &first,
            &highlight_cached(Some("typescript"), &code)
        ));
    }

    #[test]
    fn a_card_is_tokenized_once() {
        let code = "a: 1\nb: [x]";
        let a = highlight_cached(Some("yaml"), code);
        assert!(Arc::ptr_eq(&a, &highlight_cached(Some("yaml"), code)));
        assert_eq!(*a, highlight(Some("yaml"), code));
        // The language is part of the key.
        assert_ne!(*highlight_cached(Some("json"), code), *a);
    }

    #[test]
    fn every_line_gives_back_its_text() {
        for (lang, line) in [
            ("yaml", "  - name: \"a b\" # c"),
            ("js", "let s = 'x' + `y` // z"),
            ("bash", "echo \"$A\" | wc -l && ls"),
            ("json", "{\"a\": [1, 2.5, true, null]}"),
        ] {
            assert_eq!(text(lang, line), line);
        }
    }
}
