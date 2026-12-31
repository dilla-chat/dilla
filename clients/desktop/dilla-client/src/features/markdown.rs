//! Message markdown, the one parser of the desktop and the phones (port of `packages/web/src/screens/markdown.ts`, the
//! same grammar rule for rule): a small, pure parser. Its output is a tree, never HTML, and nothing here fetches
//! anything. The desktop draws the tree (dilla-desktop's `screens/messages/markdown.rs`, with its memo and its pills);
//! the phone engine gives it to the phones as spans.
//!
//! Supported: `**strong**`, `*em*`, `_em_`, `~~strike~~`, `||spoiler||`, `` `code` ``, fenced code, `> quote` lines, and
//! bare http(s) and mailto links, and a custom emoji's `<:name:id>` token. A link always shows exactly the address it
//! opens (the normalised href, with a non-ASCII host as punycode). Everything else, including `[text](url)` and raw HTML,
//! stays literal text.
//!
//! Cost: every scan that could repeat (the closer of an emphasis marker, the closer of a code span, the closing fence)
//! is answered from an index built once per call, so a parse is O(n log n); link attempts draw on a fixed work budget.

use std::collections::HashMap;

/// A body cut at its mention tokens (`splitMentions`). Its Debug gives a text's length only (R21: a decrypted body); a
/// mention's target (`everyone`, `here` or an id) shows.
#[derive(Clone, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// `everyone`, `here` or 32 lower-case hex digits.
    Mention(String),
    /// 32 lower-case hex digits of a channel id (`<#id>`).
    Channel(String),
    /// A custom emoji token (`<:name:id>`, the core's grammar): its name and the 32 lower-case hex digits of its id.
    Emoji {
        name: String,
        id: String,
    },
}

impl std::fmt::Debug for Part {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(t) => write!(f, "Text({:?})", crate::state::Redacted(t)),
            Self::Mention(m) => f.debug_tuple("Mention").field(m).finish(),
            Self::Channel(_) => f.write_str("Channel"),
            // The name is the sender's own word and the id names a picture: neither shows.
            Self::Emoji { .. } => f.write_str("Emoji"),
        }
    }
}

/// `<@everyone>`, `<@here>` and `<@` + 32 hex digits + `>` (the web's `TOKEN`), `<#` + 32 hex digits + `>`, and a custom
/// emoji's `<:name:id>` as the core's `parse_token` reads it: any other spelling stays text.
pub fn split_mentions(body: &str) -> Vec<Part> {
    let mut out = Vec::new();
    let bytes = body.as_bytes();
    let mut start = 0;
    let mut at = 0;
    while at + 3 <= bytes.len() {
        if &bytes[at..at + 2] == b"<@" {
            let rest = &body[at + 2..];
            let target = ["everyone", "here"]
                .iter()
                .find(|w| rest.starts_with(**w) && rest[w.len()..].starts_with('>'))
                .map(|w| (*w).to_owned())
                .or_else(|| {
                    let id = rest.get(..32)?;
                    (id.bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                        && rest[32..].starts_with('>'))
                    .then(|| id.to_owned())
                });
            if let Some(target) = target {
                if at > start {
                    out.push(Part::Text(body[start..at].to_owned()));
                }
                let len = 2 + target.len() + 1;
                out.push(Part::Mention(target));
                at += len;
                start = at;
                continue;
            }
        }
        if &bytes[at..at + 2] == b"<#"
            && let Some(id) = body.get(at + 2..at + 34)
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && body[at + 34..].starts_with('>')
        {
            if at > start {
                out.push(Part::Text(body[start..at].to_owned()));
            }
            out.push(Part::Channel(id.to_owned()));
            at += 35;
            start = at;
            continue;
        }
        if &bytes[at..at + 2] == b"<:"
            && let Some(end) = bytes[at..bytes.len().min(at + MAX_EMOJI_TOKEN)]
                .iter()
                .position(|b| *b == b'>')
            && let Some(token) = crate::features::emoji::parse_token(&body[at..=at + end])
        {
            if at > start {
                out.push(Part::Text(body[start..at].to_owned()));
            }
            out.push(Part::Emoji {
                name: token.name.to_owned(),
                id: hex16(&token.id),
            });
            at += end + 1;
            start = at;
            continue;
        }
        at += 1;
    }
    if start < body.len() {
        out.push(Part::Text(body[start..].to_owned()));
    }
    out
}

/// A custom emoji token is at most 68 bytes: `<:`, a 32-byte name, `:`, 32 hex digits and `>`.
const MAX_EMOJI_TOKEN: usize = 68;

/// The 32 lower-case hex digits of an id.
pub fn hex16(id: &[u8; 16]) -> String {
    use std::fmt::Write as _;
    id.iter().fold(String::with_capacity(32), |mut out, b| {
        let _ = write!(out, "{b:02x}");
        out
    })
}

/// The id of 32 lower-case hex digits, `None` for any other spelling.
pub fn unhex16(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 {
        return None;
    }
    let nibble = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut id = [0u8; 16];
    for (n, pair) in hex.as_bytes().chunks(2).enumerate() {
        id[n] = nibble(pair[0])? << 4 | nibble(pair[1])?;
    }
    Some(id)
}

/// A parsed body before mentions are resolved to pills (the web's `Tree`). Its Debug keeps the shape and gives each text
/// by its length (R21: a decrypted body); a mention's target (an id or `everyone`/`here`) shows.
#[derive(Clone, PartialEq, Eq)]
pub enum Tree {
    Text(String),
    /// A mention token's target: `everyone`, `here` or 32 hex digits.
    Ref(String),
    /// A `<#id>` token's channel id (32 lowercase hex digits).
    Channel(String),
    /// A custom emoji token: its name and the 32 lower-case hex digits of its id (the core's grammar, nothing else).
    Emoji {
        name: String,
        id: String,
    },
    /// `||text||` on one line, non-empty: inline formatting, mentions, channel links, emoji and links inside; `\|` escapes;
    /// never inside code.
    Spoiler(Vec<Tree>),
    Strong(Vec<Tree>),
    Em(Vec<Tree>),
    Strike(Vec<Tree>),
    Quote(Vec<Tree>),
    Code(String),
    CodeBlock {
        text: String,
        lang: Option<String>,
    },
    Link {
        href: String,
        text: String,
    },
    /// `# `, `## ` or `### ` at the start of a line (deeper is 3).
    Heading {
        level: u8,
        children: Vec<Tree>,
    },
    List {
        ordered: bool,
        start: u32,
        items: Vec<ListItem>,
    },
    /// A pipe table: the header cells, then rows padded or cut to the header's width. Cells are inline.
    Table {
        head: Vec<Vec<Tree>>,
        rows: Vec<Vec<Vec<Tree>>>,
    },
    /// `[text](address)`: `href` is `safe_link`'s normalised address and `host` is always `link_host(href)`, so a text
    /// that looks like another address never hides where the link goes.
    NamedLink {
        href: String,
        text: Vec<Tree>,
        host: String,
    },
}

/// One list item: its inline text and, for a top-level item, the list nested under it (a `Tree::List` with no nesting
/// of its own).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListItem {
    pub children: Vec<Tree>,
    pub nested: Option<Box<Tree>>,
}

impl std::fmt::Debug for Tree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use crate::state::Redacted;
        match self {
            Self::Text(t) => write!(f, "Text({:?})", Redacted(t)),
            Self::Ref(r) => f.debug_tuple("Ref").field(r).finish(),
            // Only that it is a channel token: which channel it names stays out of a log.
            Self::Channel(_) => f.write_str("Channel"),
            // The name is the sender's word and the id names a picture: only that it is an emoji.
            Self::Emoji { .. } => f.write_str("Emoji"),
            Self::Spoiler(c) => f.debug_tuple("Spoiler").field(c).finish(),
            Self::Strong(c) => f.debug_tuple("Strong").field(c).finish(),
            Self::Em(c) => f.debug_tuple("Em").field(c).finish(),
            Self::Strike(c) => f.debug_tuple("Strike").field(c).finish(),
            Self::Quote(c) => f.debug_tuple("Quote").field(c).finish(),
            Self::Code(t) => write!(f, "Code({:?})", Redacted(t)),
            // The fence's language is typed by the sender too: only whether there is one shows.
            Self::CodeBlock { text, lang } => f
                .debug_struct("CodeBlock")
                .field("text", &Redacted(text))
                .field("lang", &lang.is_some())
                .finish(),
            Self::Link { href, text } => f
                .debug_struct("Link")
                .field("href", &Redacted(href))
                .field("text", &Redacted(text))
                .finish(),
            Self::Heading { level, children } => f
                .debug_struct("Heading")
                .field("level", level)
                .field("children", children)
                .finish(),
            Self::List {
                ordered,
                start,
                items,
            } => f
                .debug_struct("List")
                .field("ordered", ordered)
                .field("start", start)
                .field("items", items)
                .finish(),
            Self::Table { head, rows } => f
                .debug_struct("Table")
                .field("head", head)
                .field("rows", rows)
                .finish(),
            Self::NamedLink { href, text, host } => f
                .debug_struct("NamedLink")
                .field("href", &Redacted(href))
                .field("text", text)
                .field("host", &Redacted(host))
                .finish(),
        }
    }
}

/// The parse and whether it holds a link. Its text has no bidi controls ([`unbidi`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub tree: Vec<Tree>,
    pub links: bool,
}

/// One character, or one mention token (kept whole so code can give its literal form back). No Debug: it is the body.
#[derive(Clone, PartialEq, Eq)]
enum Item {
    C(char),
    M(String),
    /// A `<#id>` token's channel id.
    Ch(String),
    /// A custom emoji token's name and id.
    E(String, String),
    /// A character that is only itself: the pipe of a table cell's `\|`, which no spoiler marker is made of.
    Lit(char),
    /// The space that joins the lines of a list item: a space, and a line end no spoiler crosses.
    Join,
}

impl Item {
    fn ch(&self) -> Option<char> {
        match self {
            Self::C(c) | Self::Lit(c) => Some(*c),
            Self::Join => Some(' '),
            Self::M(_) | Self::Ch(_) | Self::E(..) => None,
        }
    }
    fn is(&self, c: char) -> bool {
        self.ch() == Some(c)
    }
}

#[cfg(any(test, feature = "testing"))]
thread_local! {
    static WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests: the steps the parse has taken on this thread (per thread, because the lib tests run in parallel).
#[cfg(any(test, feature = "testing"))]
pub fn work() -> usize {
    WORK.with(std::cell::Cell::get)
}

/// Counts `k` steps of work (tests only).
#[cfg(any(test, feature = "testing"))]
fn bump(k: usize) {
    WORK.with(|w| w.set(w.get() + k));
}

#[cfg(not(any(test, feature = "testing")))]
fn bump(_: usize) {}

const MAX_DEPTH: usize = 6;
const LINK_BUDGET: i64 = 100_000;
/// The most columns a table has; a wider one is prose.
pub const MAX_TABLE_COLUMNS: usize = 32;

fn escapable(c: char) -> bool {
    "\\`*_~>[]()<#|".contains(c)
}

/// JavaScript's `\s`.
fn js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(s: &str) -> &str {
    s.trim_matches(js_space)
}

/// `[\p{L}\p{N}]`.
fn word_char(c: char) -> bool {
    c.is_alphabetic() || c.is_numeric()
}

/// Unicode format characters (`\p{Cf}`).
fn format_char(c: char) -> bool {
    matches!(c as u32,
        0xad | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f | 0x890..=0x891 | 0x8e2 | 0x180e | 0x200b..=0x200f
        | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff | 0xfff9..=0xfffb | 0x110bd | 0x110cd
        | 0x13430..=0x1343f | 0x1bca0..=0x1bca3 | 0x1d173..=0x1d17a | 0xe0001 | 0xe0020..=0xe007f)
}

/// Controls, every format character (bidi controls, zero-width, tag characters), line and paragraph separators, and the
/// blank fillers. None of them belongs in an address that is shown as its own text (the web's `HOSTILE`).
fn hostile(c: char) -> bool {
    c.is_control()
        || format_char(c)
        || matches!(
            c as u32,
            0x2028 | 0x2029 | 0x34f | 0x115f | 0x1160 | 0x180e | 0x2800 | 0x3164 | 0xffa0 | 0xe0000
                ..=0xe007f
        )
}

/// Bidi controls: removed from every body, so they cannot reorder a link's characters or what code shows.
fn bidi(c: char) -> bool {
    matches!(c as u32, 0x61c | 0x200e | 0x200f | 0x202a..=0x202e | 0x2066..=0x2069)
}

/// `s` without its bidi controls (every parsed body has them removed, and so does what a pill or a preview shows).
pub fn unbidi(s: &str) -> String {
    s.chars().filter(|c| !bidi(*c)).collect()
}

fn raw(item: &Item) -> String {
    match item {
        Item::C(c) => c.to_string(),
        Item::M(m) => format!("<@{m}>"),
        Item::Ch(c) => format!("<#{c}>"),
        Item::E(name, id) => format!("<:{name}:{id}>"),
        Item::Lit(c) => c.to_string(),
        Item::Join => " ".to_owned(),
    }
}

fn raw_of(items: &[Item]) -> String {
    items.iter().map(raw).collect()
}

fn is_space(item: Option<&Item>) -> bool {
    match item {
        None => true,
        Some(Item::C(c) | Item::Lit(c)) => js_space(*c),
        Some(Item::Join) => true,
        Some(Item::M(_) | Item::Ch(_) | Item::E(..)) => false,
    }
}

fn is_word(item: Option<&Item>) -> bool {
    item.and_then(Item::ch).is_some_and(word_char)
}

/// `SCHEME`: `^(?:https?:\/\/(?=[^/\s])|mailto:)`, case-insensitive, on `head`.
fn scheme(head: &str) -> bool {
    let lower = head.to_ascii_lowercase();
    if lower.starts_with("mailto:") {
        return true;
    }
    for p in ["https://", "http://"] {
        if let Some(rest) = lower.strip_prefix(p) {
            return rest
                .chars()
                .next()
                .is_some_and(|c| c != '/' && !js_space(c));
        }
    }
    false
}

/// `MAILTO`: the bare address of `mailto:address`. No `%`: a mail program decodes it, so `a%2Cb@host` would open with a
/// second address that the link does not show.
fn mailto(text: &str) -> Option<String> {
    let addr = text
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("mailto:"))?;
    let rest = &text[addr.len()..];
    let (local, domain) = rest.split_once('@')?;
    let local_ok = !local.is_empty()
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c));
    let dom: Vec<char> = domain.chars().collect();
    let domain_ok = !dom.is_empty()
        && dom.first().is_some_and(char::is_ascii_alphanumeric)
        && dom.last().is_some_and(char::is_ascii_alphanumeric)
        && dom
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-');
    (local_ok && domain_ok).then(|| format!("mailto:{rest}"))
}

/// A link target we accept, as the address it opens: http or https with a real host and no credentials, or a bare
/// `mailto:address` (no query, so no `attach`, `body` or `cc`). Anything else is `None`. A non-ASCII host comes back as
/// punycode.
pub fn safe_link(text: &str) -> Option<String> {
    let head: String = text.chars().take(9).collect();
    if !scheme(&head) || text.chars().any(hostile) {
        return None;
    }
    if text.len() >= 7 && text[..7].eq_ignore_ascii_case("mailto:") {
        return mailto(text);
    }
    let url = url::Url::parse(text).ok()?;
    if url.scheme() != "http" && url.scheme() != "https" {
        return None;
    }
    if url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some_and(|p| !p.is_empty())
    {
        return None;
    }
    Some(url.as_str().to_owned())
}

#[derive(Default)]
struct Out {
    out: Vec<Tree>,
    buf: String,
}

impl Out {
    fn text(&mut self, s: &str) {
        self.buf.push_str(s);
    }
    fn push(&mut self, part: Tree) {
        self.flush();
        self.out.push(part);
    }
    fn flush(&mut self) {
        if !self.buf.is_empty() {
            self.out.push(Tree::Text(std::mem::take(&mut self.buf)));
        }
    }
    fn parts(mut self) -> Vec<Tree> {
        self.flush();
        self.out
    }
}

/// Where a link goes, as a reader should see it: the host of an http(s) address (the url crate's, a non-ASCII one as
/// punycode) or the domain of a `mailto:`. `None` for anything else.
pub fn link_host(href: &str) -> Option<String> {
    if href.len() >= 7 && href[..7].eq_ignore_ascii_case("mailto:") {
        return href[7..].rsplit_once('@').map(|(_, d)| d.to_owned());
    }
    let url = url::Url::parse(href).ok()?;
    url.host_str().map(str::to_owned)
}

/// Per-call lookups, built in one pass, that replace the forward scans.
struct Index {
    /// Length of the run of equal characters that starts at i.
    run: Vec<usize>,
    /// Inside a code span, or escaped by a backslash.
    skip: Vec<bool>,
    /// The next end of a word (a space, `<`, `>` or a mention) at or after i.
    stop: Vec<usize>,
    /// The next newline, or `[` or `]` that is not escaped or inside a code span, at or after i.
    brk: Vec<usize>,
    ticks: HashMap<usize, Vec<usize>>,
    closers: HashMap<(char, usize), Vec<usize>>,
    /// The spoilers: where each opening `||` is, the place of its closing one.
    spoilers: HashMap<usize, usize>,
    budget: i64,
}

/// The first element of a sorted list that is >= `at`.
fn first_from(list: Option<&Vec<usize>>, at: usize) -> Option<usize> {
    let list = list?;
    let i = list.partition_point(|&v| v < at);
    list.get(i).copied()
}

fn same(a: &Item, b: &Item) -> bool {
    matches!((a, b), (Item::C(x), Item::C(y)) if x == y)
}

fn build_index(items: &[Item]) -> Index {
    let n = items.len();
    bump(n);
    let mut run = vec![0usize; n + 1];
    let mut stop = vec![0usize; n + 1];
    stop[n] = n;
    for i in (0..n).rev() {
        let it = &items[i];
        run[i] = if i + 1 < n && same(&items[i + 1], it) {
            run[i + 1] + 1
        } else {
            1
        };
        stop[i] = match it {
            Item::M(_) | Item::Ch(_) | Item::E(..) | Item::Join => i,
            Item::C(c) if js_space(*c) || *c == '<' || *c == '>' => i,
            Item::C(_) | Item::Lit(_) => stop[i + 1],
        };
    }
    let mut ticks: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        if !items[i].is('`') || (i > 0 && items[i - 1].is('`')) {
            continue;
        }
        ticks.entry(run[i]).or_default().push(i);
    }
    let mut skip = vec![false; n];
    let mut i = 0;
    while i < n {
        match &items[i] {
            Item::C('\\') => {
                if items.get(i + 1).and_then(Item::ch).is_some_and(escapable) {
                    skip[i] = true;
                    skip[i + 1] = true;
                    i += 1;
                }
            }
            Item::C('`') => {
                let len = run[i];
                match first_from(ticks.get(&len), i + len) {
                    None => {
                        i += len - 1;
                    }
                    Some(end) => {
                        for s in &mut skip[i..end + len] {
                            *s = true;
                        }
                        i = end + len - 1;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    let mut brk = vec![n; n + 1];
    for i in (0..n).rev() {
        brk[i] = if items[i].is('\n') || (!skip[i] && (items[i].is('[') || items[i].is(']'))) {
            i
        } else {
            brk[i + 1]
        };
    }
    let spoilers = spoiler_spans(items, &skip);
    // A closer inside a spoiler is the spoiler's: no emphasis reaches across a spoiler's edge.
    let mut inside = vec![false; n];
    for (&open, &close) in &spoilers {
        for flag in &mut inside[open..close + 2] {
            *flag = true;
        }
    }
    let mut closers: HashMap<(char, usize), Vec<usize>> = HashMap::new();
    let mut i = 0;
    while i < n {
        let marker = items[i].ch().filter(|c| matches!(c, '*' | '~' | '_'));
        let Some(c) = marker.filter(|_| !skip[i] && !inside[i]) else {
            i += 1;
            continue;
        };
        let len = run[i];
        if i > 0 && !is_space(items.get(i - 1)) && (c != '_' || !is_word(items.get(i + len))) {
            closers.entry((c, len)).or_default().push(i);
        }
        i += len;
    }
    Index {
        run,
        skip,
        stop,
        brk,
        ticks,
        closers,
        spoilers,
        budget: LINK_BUDGET,
    }
}

/// The spoilers of `items`: the place of each opening `||` and of the closing one. A pipe counts unless a backslash escapes it
/// or it sits in a code span (`skip`); two pipes side by side are a `||`. Left to right, the first `||` that has another
/// `||` after its third item on the same line (a line ends at a break, and at the join of a list item's lines) opens a
/// spoiler that the first such `||` closes, and the scan goes on after it. The text between is not empty. Emphasis does not
/// matter here: the spans are found first and nothing else reaches across their edges. (`notify::spoiler_spans` is this rule
/// on a bare string, for every preview, and answers with a superset where code is in play.)
fn spoiler_spans(items: &[Item], skip: &[bool]) -> HashMap<usize, usize> {
    let n = items.len();
    let mut found = HashMap::new();
    let pipe = |i: usize| matches!(items.get(i), Some(Item::C('|'))) && !skip[i];
    let pairs: Vec<usize> = (0..n.saturating_sub(1))
        .filter(|&i| pipe(i) && pipe(i + 1))
        .collect();
    if pairs.is_empty() {
        return found;
    }
    // The next line end at or after each item.
    let mut end = vec![n; n + 1];
    for i in (0..n).rev() {
        end[i] = if matches!(items[i], Item::C('\n') | Item::Join) {
            i
        } else {
            end[i + 1]
        };
    }
    let mut k = 0;
    while k < pairs.len() {
        let open = pairs[k];
        let at = pairs.partition_point(|&p| p < open + 3);
        match pairs.get(at) {
            Some(&close) if close + 2 <= end[open] => {
                found.insert(open, close);
                k = pairs.partition_point(|&p| p < close + 2);
            }
            _ => k += 1,
        }
    }
    found
}

/// The run of `marker`, exactly `len` long, that closes an opener whose marker ends at `from`.
fn find_close(idx: &Index, marker: char, len: usize, from: usize) -> Option<usize> {
    first_from(idx.closers.get(&(marker, len)), from + 1)
}

fn link_at(items: &[Item], idx: &mut Index, i: usize) -> Option<(Tree, usize)> {
    if let Some(Item::C(before)) = items.get(i.wrapping_sub(1)).filter(|_| i > 0)
        && !js_space(*before)
        && !"([{\"'".contains(*before)
    {
        return None;
    }
    let mut head = String::new();
    for it in items.iter().skip(i).take(9) {
        head.push(it.ch()?);
    }
    if !scheme(&head) {
        return None;
    }
    let end = idx.stop[i];
    idx.budget -= (end - i) as i64;
    if idx.budget < 0 {
        return None;
    }
    bump(end - i);
    let mut chars: Vec<char> = items[i..end].iter().filter_map(Item::ch).collect();
    let opens = chars.iter().filter(|c| **c == '(').count();
    let mut closes = chars.iter().filter(|c| **c == ')').count();
    while let Some(&last) = chars.last() {
        if last == ')' && closes > opens {
            closes -= 1;
            chars.pop();
        } else if ".,;:!?'\"*_~>]}".contains(last) {
            chars.pop();
        } else {
            break;
        }
    }
    let text: String = chars.iter().collect();
    let href = safe_link(&text)?;
    Some((
        Tree::Link {
            text: href.clone(),
            href,
        },
        i + chars.len(),
    ))
}

/// `[text](address)` at `i`: a link only when the address is one `safe_link` accepts. The text has no links of its own, and
/// the host is always the address's, whatever the text says. A scan draws on the same work budget as a bare link.
fn named_link_at(items: &[Item], idx: &mut Index, i: usize, depth: usize) -> Option<(Tree, usize)> {
    let j = idx.brk[i + 1];
    if j == i + 1 || !items.get(j)?.is(']') || !items.get(j + 1)?.is('(') {
        return None;
    }
    let a = j + 2;
    let end = idx.stop[a];
    idx.budget -= (end - a) as i64;
    if idx.budget < 0 {
        return None;
    }
    bump(end - a + 1);
    // The address ends at the first `)` that no `(` inside it opened.
    let mut open = 0usize;
    let mut close = None;
    for (k, it) in items.iter().enumerate().take(end).skip(a) {
        if it.is('(') {
            open += 1;
        } else if it.is(')') {
            if open == 0 {
                close = Some(k);
                break;
            }
            open -= 1;
        }
    }
    let close = close.filter(|c| *c > a)?;
    let address: String = items[a..close].iter().filter_map(Item::ch).collect();
    let href = safe_link(&address)?;
    let host = link_host(&href)?;
    let text = inline_with(&items[i + 1..j], depth + 1, false);
    Some((Tree::NamedLink { href, text, host }, close + 1))
}

fn wrap(kind: fn(Vec<Tree>) -> Tree, inner: &[Item], depth: usize, links: bool) -> Tree {
    kind(inline_with(inner, depth + 1, links))
}

fn inline(items: &[Item], depth: usize) -> Vec<Tree> {
    inline_with(items, depth, true)
}

/// [`inline`], with `links` false for the text of a named link (no link inside a link).
fn inline_with(items: &[Item], depth: usize, links: bool) -> Vec<Tree> {
    let mut out = Out::default();
    let mut idx = build_index(items);
    let n_items = items.len();
    let mut i = 0;
    while i < n_items {
        let it = &items[i];
        let Item::C(c) = it else {
            match it {
                Item::M(m) => out.push(Tree::Ref(m.clone())),
                Item::Ch(c) => out.push(Tree::Channel(c.clone())),
                Item::E(name, id) => out.push(Tree::Emoji {
                    name: name.clone(),
                    id: id.clone(),
                }),
                Item::Lit(c) => out.text(&c.to_string()),
                Item::Join => out.text(" "),
                Item::C(_) => {}
            }
            i += 1;
            continue;
        };
        let c = *c;
        if c == '|'
            && let Some(&close) = idx.spoilers.get(&i)
        {
            out.push(Tree::Spoiler(inline_with(
                &items[i + 2..close],
                depth + 1,
                links,
            )));
            i = close + 2;
            continue;
        }
        if c == '\\' {
            match items.get(i + 1).and_then(Item::ch) {
                Some(next) if escapable(next) => {
                    out.text(&next.to_string());
                    i += 1;
                }
                _ => out.text("\\"),
            }
            i += 1;
            continue;
        }
        if c == '`' {
            let n = idx.run[i];
            match first_from(idx.ticks.get(&n), i + n) {
                Some(end) if end > i + n => {
                    out.push(Tree::Code(raw_of(&items[i + n..end])));
                    i = end + n;
                }
                _ => {
                    out.text(&"`".repeat(n));
                    i += n;
                }
            }
            continue;
        }
        if c == '['
            && links
            && !(i > 0 && items[i - 1].is('!'))
            && let Some((part, end)) = named_link_at(items, &mut idx, i, depth)
        {
            out.push(part);
            i = end;
            continue;
        }
        if links
            && matches!(c, 'h' | 'H' | 'm' | 'M')
            && let Some((part, end)) = link_at(items, &mut idx, i)
        {
            out.push(part);
            i = end;
            continue;
        }
        if depth < MAX_DEPTH && matches!(c, '*' | '~' | '_') {
            let n = idx.run[i];
            let mut done = false;
            let after = items.get(i + n);
            let before = i.checked_sub(1).and_then(|p| items.get(p));
            if !is_space(after)
                && !(c == '_' && (n != 1 || is_word(before)))
                && !(c == '~' && n != 2)
            {
                if c == '*'
                    && n == 3
                    && let Some(close) = find_close(&idx, '*', 3, i + 3)
                {
                    out.push(Tree::Strong(vec![wrap(
                        Tree::Em,
                        &items[i + 3..close],
                        depth,
                        links,
                    )]));
                    i = close + 3;
                    done = true;
                }
                if !done {
                    let len = if c == '*' { n.min(2) } else { n };
                    if let Some(close) = find_close(&idx, c, len, i + len) {
                        let kind: fn(Vec<Tree>) -> Tree = if c == '~' {
                            Tree::Strike
                        } else if len == 2 {
                            Tree::Strong
                        } else {
                            Tree::Em
                        };
                        out.push(wrap(kind, &items[i + len..close], depth, links));
                        i = close + len;
                        done = true;
                    }
                }
            }
            if !done {
                out.text(&c.to_string().repeat(n));
                i += n;
            }
            continue;
        }
        out.text(&c.to_string());
        i += 1;
    }
    let _ = &idx.skip;
    out.parts()
}

fn split_lines(items: &[Item]) -> Vec<Vec<Item>> {
    let mut out: Vec<Vec<Item>> = vec![Vec::new()];
    for it in items {
        if it.is('\n') {
            out.push(Vec::new());
        } else if let Some(last) = out.last_mut() {
            last.push(it.clone());
        }
    }
    out
}

fn join_lines(ls: &[Vec<Item>]) -> Vec<Item> {
    let mut out = Vec::new();
    for (n, l) in ls.iter().enumerate() {
        if n > 0 {
            out.push(Item::C('\n'));
        }
        out.extend(l.iter().cloned());
    }
    out
}

fn is_quote_text(t: &str) -> bool {
    t == ">" || t.starts_with("> ")
}

/// `FENCE`: three backticks and at most 32 of `[A-Za-z0-9+#._-]`, nothing else. The language, `None` when no match.
fn fence(line: &str) -> Option<&str> {
    let lang = line.strip_prefix("```")?;
    (lang.chars().count() <= 32
        && lang
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+#._-".contains(c)))
    .then_some(lang)
}

/// The items without the spaces around them.
fn trim_items(items: &[Item]) -> &[Item] {
    let lead = items
        .iter()
        .take_while(|i| i.ch().is_some_and(js_space))
        .count();
    let items = &items[lead..];
    let trail = items
        .iter()
        .rev()
        .take_while(|i| i.ch().is_some_and(js_space))
        .count();
    &items[..items.len() - trail]
}

/// `#`, `##` or `###` (deeper is 3), a space and some text, at the very start of the line: its level and its text.
fn heading(line: &[Item]) -> Option<(u8, &[Item])> {
    let hashes = line.iter().take_while(|i| i.is('#')).count();
    bump(hashes + 1);
    if hashes == 0 || !line.get(hashes)?.is(' ') {
        return None;
    }
    let text = trim_items(&line[hashes + 1..]);
    (!text.is_empty()).then(|| (hashes.min(3) as u8, text))
}

/// A list line: `- `, `* ` or `N. ` and some text, after any indent.
struct Marker<'a> {
    indent: usize,
    ordered: bool,
    start: u32,
    text: &'a [Item],
}

fn list_marker(line: &[Item]) -> Option<Marker<'_>> {
    let mut k = 0;
    let mut indent = 0;
    while let Some(it) = line.get(k) {
        if it.is(' ') {
            indent += 1;
        } else if it.is('\t') {
            indent += 2;
        } else {
            break;
        }
        k += 1;
    }
    bump(k + 1);
    let digits = line[k..]
        .iter()
        .take(10)
        .take_while(|i| i.ch().is_some_and(|c| c.is_ascii_digit()))
        .count();
    let (ordered, start, after) = if digits > 0 {
        if digits > 9 || !line.get(k + digits)?.is('.') {
            return None;
        }
        let n: String = line[k..k + digits].iter().filter_map(Item::ch).collect();
        (true, n.parse().ok()?, k + digits + 1)
    } else if line.get(k)?.is('-') || line.get(k)?.is('*') {
        (false, 1, k + 1)
    } else {
        return None;
    };
    if !line.get(after)?.is(' ') {
        return None;
    }
    let text = trim_items(&line[after + 1..]);
    (!text.is_empty()).then_some(Marker {
        indent,
        ordered,
        start,
        text,
    })
}

/// Whether `line` continues the list item above it: a non-blank line that is no list line and starts no other block. The
/// blocks `parse` starts are at the very start of a line (a fence, a heading, a quote), so an indented line never is one;
/// an unindented (lazy) line that holds a pipe does not continue either (it may open a table). A line that starts with an
/// inline code span, a `#` or a `>` that is not a block continues.
fn continues_item(line: &[Item]) -> bool {
    let lead = line
        .iter()
        .take_while(|i| i.ch().is_some_and(js_space))
        .count();
    bump(line.len());
    if lead == line.len() || list_marker(line).is_some() {
        return false;
    }
    if lead == 0 {
        let text = raw_of(line);
        if fence(&text).is_some() || is_quote_text(&text) || heading(line).is_some() {
            return false;
        }
    }
    lead >= 2 || !line.iter().any(|i| i.is('|'))
}

/// A run of list lines from `n`: the list and the line after it. A blank or other line ends it, and so does a top-level
/// item of the other kind. A line that continues an item (a hard-wrapped one) joins that item's text after a space.
fn list_at(ls: &[Vec<Item>], n: usize) -> Option<(Tree, usize)> {
    let first = list_marker(&ls[n])?;
    let (ordered, start) = (first.ordered, first.start);
    // Each item's marker facts and its whole text, as the lines give it.
    let mut entries: Vec<(usize, bool, u32, Vec<Item>)> = Vec::new();
    let mut m = n;
    while let Some(line) = ls.get(m) {
        if let Some(mk) = list_marker(line) {
            if !(mk.indent >= 2 && !entries.is_empty()) && m > n && mk.ordered != ordered {
                break;
            }
            bump(mk.text.len());
            entries.push((mk.indent, mk.ordered, mk.start, mk.text.to_vec()));
        } else if !entries.is_empty() && continues_item(line) {
            let text = trim_items(line);
            bump(text.len() + 1);
            if let Some(last) = entries.last_mut() {
                last.3.push(Item::Join);
                last.3.extend_from_slice(text);
            }
        } else {
            break;
        }
        m += 1;
    }
    let mut items: Vec<ListItem> = Vec::new();
    for (indent, o, st, text) in entries {
        let li = ListItem {
            children: inline(&text, 0),
            nested: None,
        };
        if indent >= 2
            && let Some(last) = items.last_mut()
        {
            // One level only: deeper items fold into the list nested under the last top-level item.
            match last.nested.as_deref_mut() {
                Some(Tree::List { items: sub, .. }) => sub.push(li),
                _ => {
                    last.nested = Some(Box::new(Tree::List {
                        ordered: o,
                        start: st,
                        items: vec![li],
                    }));
                }
            }
        } else {
            items.push(li);
        }
    }
    Some((
        Tree::List {
            ordered,
            start,
            items,
        },
        m,
    ))
}

/// The cells of a table line: the outer pipes are optional, `\|` is a pipe in the text.
fn split_cells(line: &[Item]) -> Vec<Vec<Item>> {
    let line = trim_items(line);
    bump(line.len() + 1);
    let mut cells: Vec<Vec<Item>> = Vec::new();
    let mut cur: Vec<Item> = Vec::new();
    let mut ended_on_pipe = false;
    let mut k = usize::from(line.first().is_some_and(|i| i.is('|')));
    while k < line.len() {
        ended_on_pipe = false;
        if line[k].is('\\') && line.get(k + 1).is_some_and(|i| i.is('|')) {
            cur.push(Item::Lit('|'));
            k += 2;
            continue;
        }
        if line[k].is('|') {
            cells.push(std::mem::take(&mut cur));
            ended_on_pipe = true;
        } else {
            cur.push(line[k].clone());
        }
        k += 1;
    }
    if !ended_on_pipe && !(cur.is_empty() && cells.is_empty()) {
        cells.push(cur);
    }
    cells
}

/// `---` with optional alignment colons.
fn separator_cell(cell: &[Item]) -> bool {
    let text = raw_of(trim_items(cell));
    let dashes = text.trim_start_matches(':').trim_end_matches(':');
    text.len() - dashes.len() <= 2 && dashes.len() >= 3 && dashes.chars().all(|c| c == '-')
}

/// A table at `n`: a header line with a pipe, a separator row of as many `---` cells, then rows while a line has a pipe.
/// Whether it is accepted is decided from the line lengths alone, before any row is split or parsed.
fn table_at(ls: &[Vec<Item>], lt: &[String], n: usize) -> Found {
    if !lt[n].contains('|') || !lt.get(n + 1).is_some_and(|l| l.contains("---")) {
        return Found::No;
    }
    let head = split_cells(&ls[n]);
    let sep = split_cells(&ls[n + 1]);
    if head.is_empty() || sep.len() != head.len() || !sep.iter().all(|c| separator_cell(c)) {
        return Found::No;
    }
    let width = head.len();
    if width > MAX_TABLE_COLUMNS {
        return Found::Prose(n + 2);
    }
    // Padding must not turn a few bytes into many cells: the cells, padded ones included, never outnumber the bytes of the
    // lines they came from. A table that would is prose.
    let mut bytes = lt[n].len() + lt[n + 1].len();
    bump(width);
    let mut end = n + 2;
    while end < ls.len() && lt[end].contains('|') && !is_quote_text(&lt[end]) {
        bump(1);
        bytes += lt[end].len();
        if (end - n) * width > bytes {
            return Found::Prose(end + 1);
        }
        end += 1;
    }
    let rows = ls[n + 2..end]
        .iter()
        .map(|line| {
            let mut cells = split_cells(line);
            cells.resize(width, Vec::new());
            bump(width);
            cells.iter().map(|c| inline(trim_items(c), 0)).collect()
        })
        .collect();
    let head = head.iter().map(|c| inline(trim_items(c), 0)).collect();
    Found::Table(Tree::Table { head, rows }, end)
}

/// What [`table_at`] found at a line.
enum Found {
    /// Not a table; the line is read as before.
    No,
    /// A table that is too wide or pads past its bytes: the lines up to this end (exclusive) are prose and are not looked
    /// at again, so a rejected table is never parsed twice.
    Prose(usize),
    /// The table and the line after it.
    Table(Tree, usize),
}

/// Parses a body (raw text with literal mention tokens).
pub fn parse(body: &str) -> Parsed {
    let items: Vec<Item> = split_mentions(body)
        .into_iter()
        .flat_map(|part| match part {
            Part::Text(t) => t.chars().map(Item::C).collect::<Vec<_>>(),
            Part::Mention(m) => vec![Item::M(m)],
            Part::Channel(c) => vec![Item::Ch(c)],
            Part::Emoji { name, id } => vec![Item::E(name, id)],
        })
        .collect();
    let ls = split_lines(&items);
    let lt: Vec<String> = ls.iter().map(|l| js_trim(&raw_of(l)).to_owned()).collect();
    // The first line at or after k that is exactly a fence, found once for every opener.
    let mut next_fence: Vec<Option<usize>> = vec![None; ls.len() + 1];
    for k in (0..ls.len()).rev() {
        next_fence[k] = if lt[k] == "```" {
            Some(k)
        } else {
            next_fence[k + 1]
        };
    }
    let mut out: Vec<Tree> = Vec::new();
    let mut para: Vec<Vec<Item>> = Vec::new();
    fn flush(out: &mut Vec<Tree>, para: &mut Vec<Vec<Item>>) {
        if !para.is_empty() {
            out.extend(inline(&join_lines(para), 0));
        }
        para.clear();
    }
    // A block takes the line break that ends the text before it.
    fn block(out: &mut Vec<Tree>, para: &mut Vec<Vec<Item>>, part: Tree) {
        flush(out, para);
        if let Some(Tree::Text(t)) = out.last_mut()
            && t.ends_with('\n')
        {
            t.pop();
        }
        out.push(part);
    }
    let mut n = 0;
    while n < ls.len() {
        if let Some(lang) = fence(&lt[n])
            && let Some(close) = next_fence[n + 1]
        {
            let text = ls[n + 1..close]
                .iter()
                .map(|l| raw_of(l))
                .collect::<Vec<_>>()
                .join("\n");
            block(
                &mut out,
                &mut para,
                Tree::CodeBlock {
                    text,
                    lang: (!lang.is_empty()).then(|| lang.to_owned()),
                },
            );
            n = close + 1;
            continue;
        }
        if is_quote_text(&lt[n]) {
            let mut quoted: Vec<Vec<Item>> = Vec::new();
            while n < ls.len() && is_quote_text(&lt[n]) {
                let at = ls[n].iter().position(|i| i.is('>')).unwrap_or(0);
                let skip = if ls[n].get(at + 1).is_some_and(|i| i.is(' ')) {
                    2
                } else {
                    1
                };
                quoted.push(ls[n][(at + skip).min(ls[n].len())..].to_vec());
                n += 1;
            }
            block(
                &mut out,
                &mut para,
                Tree::Quote(inline(&join_lines(&quoted), 1)),
            );
            continue;
        }
        if let Some((level, text)) = heading(&ls[n]) {
            let children = inline(text, 0);
            block(&mut out, &mut para, Tree::Heading { level, children });
            n += 1;
            continue;
        }
        if let Some((tree, next)) = list_at(&ls, n) {
            block(&mut out, &mut para, tree);
            n = next;
            continue;
        }
        match table_at(&ls, &lt, n) {
            Found::Table(tree, next) => {
                block(&mut out, &mut para, tree);
                n = next;
                continue;
            }
            Found::Prose(next) => {
                para.extend(ls[n..next].iter().cloned());
                n = next;
                continue;
            }
            Found::No => {}
        }
        para.push(ls[n].clone());
        n += 1;
    }
    flush(&mut out, &mut para);
    let links = has_link(&out);
    // Every body loses its bidi controls ("Trojan source"), not only one with a link: the phones' engine does the same, and
    // what is copied must not reorder either.
    Parsed {
        tree: out.into_iter().map(strip).collect(),
        links,
    }
}

fn has_link(tree: &[Tree]) -> bool {
    tree.iter().any(|p| match p {
        Tree::Link { .. } | Tree::NamedLink { .. } => true,
        Tree::Strong(c) | Tree::Em(c) | Tree::Strike(c) | Tree::Quote(c) | Tree::Spoiler(c) => {
            has_link(c)
        }
        Tree::Heading { children, .. } => has_link(children),
        Tree::List { items, .. } => items.iter().any(|i| {
            has_link(&i.children)
                || i.nested
                    .as_deref()
                    .is_some_and(|n| has_link(std::slice::from_ref(n)))
        }),
        Tree::Table { head, rows } => {
            head.iter().any(|c| has_link(c)) || rows.iter().flatten().any(|c| has_link(c))
        }
        _ => false,
    })
}

fn strip(p: Tree) -> Tree {
    match p {
        Tree::Text(t) => Tree::Text(unbidi(&t)),
        Tree::Code(t) => Tree::Code(unbidi(&t)),
        Tree::CodeBlock { text, lang } => Tree::CodeBlock {
            text: unbidi(&text),
            lang: lang.as_deref().map(unbidi),
        },
        Tree::Strong(c) => Tree::Strong(c.into_iter().map(strip).collect()),
        Tree::Em(c) => Tree::Em(c.into_iter().map(strip).collect()),
        Tree::Strike(c) => Tree::Strike(c.into_iter().map(strip).collect()),
        Tree::Quote(c) => Tree::Quote(c.into_iter().map(strip).collect()),
        Tree::Spoiler(c) => Tree::Spoiler(c.into_iter().map(strip).collect()),
        Tree::Heading { level, children } => Tree::Heading {
            level,
            children: strip_all(children),
        },
        Tree::List {
            ordered,
            start,
            items,
        } => Tree::List {
            ordered,
            start,
            items: items
                .into_iter()
                .map(|i| ListItem {
                    children: strip_all(i.children),
                    nested: i.nested.map(|n| Box::new(strip(*n))),
                })
                .collect(),
        },
        Tree::Table { head, rows } => Tree::Table {
            head: head.into_iter().map(strip_all).collect(),
            rows: rows
                .into_iter()
                .map(|r| r.into_iter().map(strip_all).collect())
                .collect(),
        },
        Tree::NamedLink { href, text, host } => Tree::NamedLink {
            href,
            text: strip_all(text),
            host,
        },
        other => other,
    }
}

fn strip_all(c: Vec<Tree>) -> Vec<Tree> {
    c.into_iter().map(strip).collect()
}
