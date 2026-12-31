//! Message markdown as the desktop draws it: the parse is dilla-client's (`features::markdown`, the one parser of the
//! desktop and the phones), remembered here by the body text; its mentions are resolved to pills and its emoji to
//! pictures for the row.

use std::sync::{Arc, OnceLock};

use super::cache::{Lru, Shared};
use super::mentions::unhex16;
use dilla_desktop_ui::components::avatar::AvatarPicture;

use dilla_client::features::markdown::unbidi;
pub use dilla_client::features::markdown::{ListItem, Parsed, Tree, link_host, parse, safe_link};
#[cfg(test)]
use dilla_client::features::markdown::{MAX_TABLE_COLUMNS, work};

static TREES: OnceLock<Shared<Parsed>> = OnceLock::new();

fn trees() -> &'static Shared<Parsed> {
    TREES.get_or_init(|| Shared::new(Lru::web()))
}

/// Forgets every remembered parse (keyed by the decrypted body text; `super::forget_memos`).
pub fn forget_cached() {
    trees().clear();
}

/// [`parse`] remembered by the body text (least recently used goes first, within the web's limits), so a re-draw of an
/// unchanged message, or of a hostile one, does not parse again (markdown.ts `parseTree`).
pub fn parse_cached(body: &str) -> Arc<Parsed> {
    trees().memo(body, || parse(body))
}

/// What the parse memo holds: (entries, characters of keys).
pub fn cache_size() -> (usize, usize) {
    (trees().len(), trees().used_chars())
}

/// A body part as the row draws it: the tree with each mention resolved to its pill. Its Debug is redacted like
/// [`Tree`]'s (R21).
#[derive(Clone, PartialEq)]
pub enum Body {
    Text(String),
    Mention(Pill),
    /// A custom emoji, as it is drawn: its picture, or `:name:` when it cannot be shown.
    Emoji(EmojiRef),
    /// `||text||`: `index` is its place among the body's spoilers (reading order), what a reveal is kept by.
    Spoiler {
        index: u16,
        children: Vec<Body>,
    },
    Strong(Vec<Body>),
    Em(Vec<Body>),
    Strike(Vec<Body>),
    Quote(Vec<Body>),
    Code(String),
    CodeBlock {
        text: String,
        lang: Option<String>,
    },
    Link {
        href: String,
    },
    Heading {
        level: u8,
        children: Vec<Body>,
    },
    List {
        ordered: bool,
        start: u32,
        items: Vec<BodyItem>,
    },
    Table {
        head: Vec<Vec<Body>>,
        rows: Vec<Vec<Vec<Body>>>,
    },
    NamedLink {
        href: String,
        text: Vec<Body>,
        host: String,
    },
}

/// A list item as the row draws it (the [`ListItem`] with its mentions resolved).
#[derive(Clone, Debug, PartialEq)]
pub struct BodyItem {
    pub children: Vec<Body>,
    pub nested: Option<Box<Body>>,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use dilla_client::state::Redacted;
        match self {
            Self::Text(t) => write!(f, "Text({:?})", Redacted(t)),
            Self::Mention(p) => f.debug_tuple("Mention").field(p).finish(),
            Self::Emoji(e) => f.debug_tuple("Emoji").field(e).finish(),
            Self::Spoiler { index, children } => f
                .debug_struct("Spoiler")
                .field("index", index)
                .field("children", children)
                .finish(),
            Self::Strong(c) => f.debug_tuple("Strong").field(c).finish(),
            Self::Em(c) => f.debug_tuple("Em").field(c).finish(),
            Self::Strike(c) => f.debug_tuple("Strike").field(c).finish(),
            Self::Quote(c) => f.debug_tuple("Quote").field(c).finish(),
            Self::Code(t) => write!(f, "Code({:?})", Redacted(t)),
            Self::CodeBlock { text, lang } => f
                .debug_struct("CodeBlock")
                .field("text", &Redacted(text))
                .field("lang", &lang.is_some())
                .finish(),
            Self::Link { href } => f
                .debug_struct("Link")
                .field("href", &Redacted(href))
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

/// A custom emoji in a body, as the resolver made it. Its Debug gives the shape only: the name, the id and the picture are
/// the community's, and a name is the sender's word.
#[derive(Clone, PartialEq)]
pub struct EmojiRef {
    /// The `asset_id` of the token.
    pub id: [u8; 16],
    /// What the emoji reads as, between colons: a resolved emoji's is the catalog's `shown` (never the token's name); a
    /// fallback's is the token's own `:name:`, colons included.
    pub shown: String,
    /// The decoded picture, once it is ready (a resolved emoji with none yet draws a placeholder of its size).
    pub picture: Option<AvatarPicture>,
    /// Why it is drawn as `:name:`, when it is.
    pub fallback: Option<Fallback>,
}

impl EmojiRef {
    /// What the emoji reads as, as a screen reader says it and as it is copied: `:name:`.
    pub fn spoken(&self) -> String {
        if self.fallback.is_some() {
            self.shown.clone()
        } else {
            format!(":{}:", self.shown)
        }
    }

    /// An emoji that cannot be shown: the token's `:name:`.
    pub fn fallback(id: [u8; 16], name: &str, why: Fallback) -> Self {
        Self {
            id,
            shown: format!(":{name}:"),
            picture: None,
            fallback: Some(why),
        }
    }
}

impl std::fmt::Debug for EmojiRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EmojiRef")
            .field("picture", &self.picture.is_some())
            .field("fallback", &self.fallback)
            .finish_non_exhaustive()
    }
}

/// Why a custom emoji shows as `:name:`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// It names no emoji of this conversation's server (another server's, or a DM's): "Custom emoji from another server".
    Elsewhere,
    /// Its server no longer has it, or its picture is bad: "This emoji was removed".
    Removed,
}

/// A mention pill: `me` is the viewer, `broadcast` is @everyone and @here. Its Debug gives only whether it opens a
/// channel, never which one.
#[derive(Clone, PartialEq, Eq)]
pub struct Pill {
    pub label: String,
    pub me: bool,
    pub broadcast: bool,
    /// A user mention's id (the pill opens that person's card).
    pub user: Option<String>,
    /// A `<#id>` pill's channel, only when the reader may open it (`notify::visible_channel_name`): a click opens it.
    pub channel: Option<dilla_client::state::ChannelId>,
}

impl std::fmt::Debug for Pill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pill")
            .field("label", &self.label)
            .field("me", &self.me)
            .field("broadcast", &self.broadcast)
            .field("user", &self.user)
            .field("channel", &self.channel.is_some())
            .finish()
    }
}

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    static PARSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tests (desktop polish 1, Task 2): how many bodies [`parse_markdown`] has turned into parts on this thread, the work a
/// log's draw is measured by. Per thread, so tests running side by side never count each other's.
#[cfg(any(test, feature = "test-hooks"))]
pub fn parse_count() -> usize {
    PARSES.with(std::cell::Cell::get)
}

/// The tree with each mention token turned into the pill `resolve` names (the web's `parseMarkdown`). A `<#id>` token is
/// asked for as `#` and its id; a pill that opens no channel ([`Pill::channel`] `None`) reads `#unknown` whatever label
/// it was given, so no resolver can show a hidden channel's name or its id. A `<:name:id>` token is asked of `emoji` as its
/// name and its 32 hex digits ([`EmojiRef`]); a spoiler takes the next index of the body's.
pub fn parse_markdown(
    body: &str,
    resolve: &dyn Fn(&str) -> Pill,
    emoji: &dyn Fn(&str, &str) -> EmojiRef,
) -> Vec<Body> {
    #[cfg(any(test, feature = "test-hooks"))]
    PARSES.with(|n| n.set(n.get() + 1));
    let parsed = parse_cached(body);
    let ctx = Resolve {
        pill: resolve,
        emoji,
        spoilers: std::cell::Cell::new(0),
    };
    resolve_tree(&parsed.tree, &ctx)
}

/// Makes every pill of `parts` words only: none opens a person's card or a channel.
pub fn still(parts: &mut [Body]) {
    let item = |i: &mut BodyItem| {
        still(&mut i.children);
        if let Some(nested) = i.nested.as_deref_mut() {
            still(std::slice::from_mut(nested));
        }
    };
    for part in parts {
        match part {
            Body::Mention(pill) => (pill.user, pill.channel) = (None, None),
            Body::Spoiler { children, .. }
            | Body::Heading { children, .. }
            | Body::Strong(children)
            | Body::Em(children)
            | Body::Strike(children)
            | Body::Quote(children) => still(children),
            Body::NamedLink { text, .. } => still(text),
            Body::List { items, .. } => items.iter_mut().for_each(item),
            Body::Table { head, rows } => head
                .iter_mut()
                .chain(rows.iter_mut().flatten())
                .for_each(|cell| still(cell)),
            Body::Text(_)
            | Body::Emoji(_)
            | Body::Code(_)
            | Body::CodeBlock { .. }
            | Body::Link { .. } => {}
        }
    }
}

/// The emoji resolver of a caller with no catalog (a test, a fixture): every token is a [`Fallback::Elsewhere`].
pub fn no_emoji(name: &str, id: &str) -> EmojiRef {
    EmojiRef::fallback(unhex16(id).unwrap_or([0; 16]), name, Fallback::Elsewhere)
}

/// The bare links of a parse that no spoiler holds, in reading order, as (address, shown text) once as often as each is
/// written (a link in code is no link at all, and a `[text](address)` is not a bare link).
pub fn bare_links(parsed: &Parsed) -> Vec<(String, String)> {
    fn walk(tree: &[Tree], out: &mut Vec<(String, String)>) {
        for part in tree {
            match part {
                Tree::Link { href, text } => out.push((href.clone(), text.clone())),
                Tree::Strong(c) | Tree::Em(c) | Tree::Strike(c) | Tree::Quote(c) => walk(c, out),
                Tree::Heading { children, .. } => walk(children, out),
                Tree::List { items, .. } => {
                    for item in items {
                        walk(&item.children, out);
                        walk(
                            item.nested.as_deref().map_or(&[], std::slice::from_ref),
                            out,
                        );
                    }
                }
                Tree::Table { head, rows } => {
                    for cell in head.iter().chain(rows.iter().flatten()) {
                        walk(cell, out);
                    }
                }
                // A spoiler's links are its own, shown or not; a named link's text holds none.
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(&parsed.tree, &mut out);
    out
}

/// The addresses of the bare links in `body` that no spoiler holds, in reading order, each once as often as it is written:
/// what a link preview may be made of (spec § 3: no preview is made for a link inside a spoiler; a link in code is no link
/// at all, and a `[text](address)` is not a bare link).
pub fn links_outside_spoilers(body: &str) -> Vec<String> {
    bare_links(&parse_cached(body))
        .into_iter()
        .map(|(href, _)| href)
        .collect()
}

/// What turning a tree into parts asks of its caller, and the count of spoilers so far.
struct Resolve<'a> {
    pill: &'a dyn Fn(&str) -> Pill,
    emoji: &'a dyn Fn(&str, &str) -> EmojiRef,
    spoilers: std::cell::Cell<u16>,
}

fn resolve_tree(tree: &[Tree], ctx: &Resolve<'_>) -> Vec<Body> {
    let resolve = ctx.pill;
    tree.iter()
        .map(|p| match p {
            Tree::Text(t) => Body::Text(t.clone()),
            Tree::Ref(target) => {
                let mut pill = resolve(target);
                // A label is one line: a name with a line break in it must not break the row's text.
                pill.label = pill.label.replace(['\n', '\r'], " ");
                pill.label = unbidi(&pill.label);
                Body::Mention(pill)
            }
            Tree::Channel(id) => {
                let mut pill = resolve(&format!("#{id}"));
                if pill.channel.is_none() {
                    pill = Pill {
                        label: crate::strings::t("channel.unknown").to_owned(),
                        me: false,
                        broadcast: false,
                        user: None,
                        channel: None,
                    };
                }
                pill.label = pill.label.replace(['\n', '\r'], " ");
                pill.label = unbidi(&pill.label);
                Body::Mention(pill)
            }
            Tree::Emoji { name, id } => {
                let mut shown = (ctx.emoji)(name, id);
                // A name is one line, and carries no bidi control.
                shown.shown = unbidi(&shown.shown.replace(['\n', '\r'], " "));
                match unhex16(id) {
                    // The token's id is the one that counts, whatever the resolver answered.
                    Some(raw) => shown.id = raw,
                    None => shown = EmojiRef::fallback([0; 16], name, Fallback::Elsewhere),
                }
                Body::Emoji(shown)
            }
            Tree::Spoiler(c) => {
                // Numbered before its children, so a spoiler is numbered by where it opens.
                let index = ctx.spoilers.get();
                ctx.spoilers.set(index.saturating_add(1));
                Body::Spoiler {
                    index,
                    children: resolve_tree(c, ctx),
                }
            }
            Tree::Strong(c) => Body::Strong(resolve_tree(c, ctx)),
            Tree::Em(c) => Body::Em(resolve_tree(c, ctx)),
            Tree::Strike(c) => Body::Strike(resolve_tree(c, ctx)),
            Tree::Quote(c) => Body::Quote(resolve_tree(c, ctx)),
            Tree::Code(t) => Body::Code(t.clone()),
            Tree::CodeBlock { text, lang } => Body::CodeBlock {
                text: text.clone(),
                lang: lang.clone(),
            },
            Tree::Link { href, .. } => Body::Link { href: href.clone() },
            Tree::Heading { level, children } => Body::Heading {
                level: *level,
                children: resolve_tree(children, ctx),
            },
            Tree::List {
                ordered,
                start,
                items,
            } => Body::List {
                ordered: *ordered,
                start: *start,
                items: items
                    .iter()
                    .map(|i| BodyItem {
                        children: resolve_tree(&i.children, ctx),
                        nested: i.nested.as_deref().map(|n| {
                            let mut one = resolve_tree(std::slice::from_ref(n), ctx);
                            Box::new(one.remove(0))
                        }),
                    })
                    .collect(),
            },
            Tree::Table { head, rows } => Body::Table {
                head: head.iter().map(|c| resolve_tree(c, ctx)).collect(),
                rows: rows
                    .iter()
                    .map(|r| r.iter().map(|c| resolve_tree(c, ctx)).collect())
                    .collect(),
            },
            Tree::NamedLink { href, text, host } => Body::NamedLink {
                href: href.clone(),
                text: resolve_tree(text, ctx),
                host: host.clone(),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// messages/code-block-b: the card spans the body (its right edge is the body's right, to the 640px content maximum
    /// plus the frame), and Copy sits the head's 0.375rem right padding from the card's inner edge.
    #[test]
    fn code_card_spans_the_body() {
        use super::super::body::{COPY_RIGHT, card_width};
        for body in [300.0, 641.0, 642.0] {
            assert_eq!(card_width(body), body, "card right == body right at {body}");
        }
        assert_eq!(card_width(900.0), 642.0, "capped at 40rem plus the frame");
        assert_eq!(COPY_RIGHT, 6.0);
    }

    /// R21: a parsed body (the tree and the resolved parts), and a highlighted code block, print no decrypted text in
    /// Debug output.
    #[test]
    fn a_parsed_body_stays_out_of_debug() {
        // The second fence's language is the sender's own word (R21 round 1, M1).
        let body = "zebra **zebra** _zebra_ ~~zebra~~ `zebra` [zebra](https://zebra.test) <@everyone>\n> zebra\n```rust\nlet zebra = 1;\n```\n```zebra2\nx\n```";
        let parsed = parse(body);
        assert!(
            parsed
                .tree
                .iter()
                .any(|t| matches!(t, Tree::CodeBlock { lang: Some(l), .. } if l == "zebra2")),
            "the typed language is held"
        );
        let split = super::super::mentions::split_mentions("zebra <@everyone> zebra");
        let parts = parse_markdown(
            body,
            &|_| Pill {
                label: "everyone".into(),
                me: false,
                broadcast: true,
                user: None,
                channel: None,
            },
            &no_emoji,
        );
        let tokens = super::super::highlight::highlight(Some("rust"), "let zebra = 1;");
        for shown in [
            format!("{parsed:?}"),
            format!("{parsed:#?}"),
            format!("{parts:?}"),
            format!("{tokens:?}"),
            format!("{split:?}"),
        ] {
            assert!(
                !shown.contains("zebra"),
                "a decrypted text: {} bytes",
                shown.len()
            );
        }
        assert!(format!("{parts:?}").contains("Mention"), "the shape shows");
    }

    /// Final review sweep: a release forgets the parse memo (its keys are decrypted bodies), the heights and the code
    /// cards with it; a parse after it fills it again.
    #[test]
    fn a_release_forgets_the_decrypted_bodies_the_memos_hold() {
        let secret = "a secret only this account read 7f3a";
        parse_cached(secret);
        assert!(trees().contains(secret));
        crate::screens::messages::forget_memos();
        assert!(!trees().contains(secret), "the body is not left behind");
        parse_cached(secret);
        assert!(trees().contains(secret), "a parse after it fills it again");
    }

    const ID: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn t(s: &str) -> Tree {
        Tree::Text(s.to_owned())
    }
    fn tree(s: &str) -> Vec<Tree> {
        parse(s).tree
    }
    fn link(href: &str) -> Tree {
        Tree::Link {
            href: href.to_owned(),
            text: href.to_owned(),
        }
    }
    fn code(s: &str) -> Tree {
        Tree::Code(s.to_owned())
    }

    /// markdown.test.ts, the table of `parseMarkdown`.
    #[test]
    fn the_grammar_table() {
        let cases: Vec<(&str, &str, Vec<Tree>)> = vec![
            (
                "plain text is one text part",
                "hello there",
                vec![t("hello there")],
            ),
            ("strong", "**bold**", vec![Tree::Strong(vec![t("bold")])]),
            ("em with stars", "*it*", vec![Tree::Em(vec![t("it")])]),
            ("em with underscores", "_it_", vec![Tree::Em(vec![t("it")])]),
            ("strike", "~~gone~~", vec![Tree::Strike(vec![t("gone")])]),
            (
                "code span",
                "a `b *c*` d",
                vec![t("a "), code("b *c*"), t(" d")],
            ),
            (
                "double-tick code span holds a tick",
                "``a`b``",
                vec![code("a`b")],
            ),
            (
                "nesting",
                "**a *b* c**",
                vec![Tree::Strong(vec![t("a "), Tree::Em(vec![t("b")]), t(" c")])],
            ),
            (
                "strong and em together",
                "***x***",
                vec![Tree::Strong(vec![Tree::Em(vec![t("x")])])],
            ),
            (
                "strike inside strong",
                "**~~x~~**",
                vec![Tree::Strong(vec![Tree::Strike(vec![t("x")])])],
            ),
            ("unclosed strong stays literal", "**open", vec![t("**open")]),
            ("unclosed em stays literal", "a *b", vec![t("a *b")]),
            ("unclosed code stays literal", "a `b", vec![t("a `b")]),
            (
                "a lone star between spaces is text",
                "2 * 3 * 4",
                vec![t("2 * 3 * 4")],
            ),
            (
                "snake_case is not emphasis",
                "snake_case_name",
                vec![t("snake_case_name")],
            ),
            ("empty emphasis is text", "****", vec![t("****")]),
            (
                "a backslash escapes a marker",
                "\\*not\\*",
                vec![t("*not*")],
            ),
            (
                "a backslash escapes a backslash",
                "\\\\*x*",
                vec![t("\\"), Tree::Em(vec![t("x")])],
            ),
            (
                "a backslash before a letter stays",
                "C:\\dir",
                vec![t("C:\\dir")],
            ),
            ("a trailing backslash stays", "end\\", vec![t("end\\")]),
            (
                "fenced block",
                "```\nline *1*\nline 2\n```",
                vec![Tree::CodeBlock {
                    text: "line *1*\nline 2".into(),
                    lang: None,
                }],
            ),
            (
                "fenced block with a language tag",
                "```ts\nlet a;\n```",
                vec![Tree::CodeBlock {
                    text: "let a;".into(),
                    lang: Some("ts".into()),
                }],
            ),
            (
                "F4: an opening line that says more than a language is literal",
                "```hidden text a moderator never sees\nshown\n```",
                vec![code("hidden text a moderator never sees\nshown\n")],
            ),
            (
                "F4: text after an unclosed fence stays visible",
                "a\n```\nsecret\nmore",
                vec![t("a\n```\nsecret\nmore")],
            ),
            (
                "an unclosed fence is text",
                "```\nopen",
                vec![t("```\nopen")],
            ),
            (
                "text around a fence",
                "before\n```\nx\n```\nafter",
                vec![
                    t("before"),
                    Tree::CodeBlock {
                        text: "x".into(),
                        lang: None,
                    },
                    t("after"),
                ],
            ),
            (
                "quote",
                "> hi *you*",
                vec![Tree::Quote(vec![t("hi "), Tree::Em(vec![t("you")])])],
            ),
            (
                "quote of two lines",
                "> a\n> b",
                vec![Tree::Quote(vec![t("a\nb")])],
            ),
            (
                "quote then text",
                "> a\nb",
                vec![Tree::Quote(vec![t("a")]), t("b")],
            ),
            ("a > mid-line is text", "a > b", vec![t("a > b")]),
            (
                "a named link keeps its text and shows its host",
                "[click](https://evil.example)",
                vec![Tree::NamedLink {
                    href: "https://evil.example/".into(),
                    text: vec![t("click")],
                    host: "evil.example".into(),
                }],
            ),
            (
                "a named link to an unsafe address is not a link",
                "[click](javascript:alert(1))",
                vec![t("[click](javascript:alert(1))")],
            ),
            (
                "heading",
                "## Release",
                vec![Tree::Heading {
                    level: 2,
                    children: vec![t("Release")],
                }],
            ),
            (
                "bullet list",
                "- a\n- b",
                vec![Tree::List {
                    ordered: false,
                    start: 1,
                    items: vec![
                        ListItem {
                            children: vec![t("a")],
                            nested: None,
                        },
                        ListItem {
                            children: vec![t("b")],
                            nested: None,
                        },
                    ],
                }],
            ),
            (
                "table",
                "a | b\n--- | ---\n1 | 2",
                vec![Tree::Table {
                    head: vec![vec![t("a")], vec![t("b")]],
                    rows: vec![vec![vec![t("1")], vec![t("2")]]],
                }],
            ),
            (
                "an image is literal, the url inside is not",
                "![x](https://evil.example)",
                vec![t("![x]("), link("https://evil.example/"), t(")")],
            ),
            (
                "raw html stays text",
                "<b>x</b><img src=x onerror=alert(1)>",
                vec![t("<b>x</b><img src=x onerror=alert(1)>")],
            ),
        ];
        for (name, input, expected) in cases {
            assert_eq!(tree(input), expected, "{name}: {input:?}");
        }
    }

    #[test]
    fn links() {
        assert_eq!(
            tree("see https://example.com/a?b=1#c now"),
            vec![t("see "), link("https://example.com/a?b=1#c"), t(" now")]
        );
        assert_eq!(
            tree("http://example.com"),
            vec![link("http://example.com/")]
        );
        assert_eq!(
            tree("mailto:a@example.com"),
            vec![link("mailto:a@example.com")]
        );
        // Trailing punctuation stays out of the link; a balanced parenthesis stays in.
        assert_eq!(
            tree("(https://example.com/x)."),
            vec![t("("), link("https://example.com/x"), t(").")]
        );
        assert_eq!(
            tree("https://example.com/a_(b)"),
            vec![link("https://example.com/a_(b)")]
        );
        assert_eq!(
            tree("**https://example.com**"),
            vec![Tree::Strong(vec![link("https://example.com/")])]
        );
        // No link inside code.
        assert_eq!(
            tree("`https://example.com`"),
            vec![code("https://example.com")]
        );
        assert_eq!(
            tree("```\nhttps://example.com\n```"),
            vec![Tree::CodeBlock {
                text: "https://example.com".into(),
                lang: None
            }]
        );
        assert!(
            !tree("xhttps://example.com")
                .iter()
                .any(|p| matches!(p, Tree::Link { .. }))
        );
    }

    #[test]
    fn refuses_unsafe_addresses() {
        for input in [
            "javascript:alert(1)",
            "JaVaScRiPt:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "vbscript:x",
            "file:///etc/passwd",
            "blob:https://example.com/x",
            "ftp://example.com",
            "tel:+4631",
            "//example.com",
            "https://user:pw@example.com",
            "https://user@example.com",
            "https://",
            "https:///x",
            "http://exa\u{202e}mple.com",
            "https://example.com/\u{200b}x",
            "mailto:",
            "mailto:a@b.example?attach=/etc/passwd",
            "mailto:a@b.example?body=x",
            "mailto:a@b.example,c@d.example",
            "mailto:?to=a@b.example",
            "mailto:nobody",
            "mailto:a@b.example/x",
            "mailto:a%2Cc@b.example",
            "mailto:c%40d.example%2Ca@b.example",
            "mailto:a%3Fbody=x@b.example",
            "mailto:a%0Ab@b.example",
            "mailto:a%b@b.example",
        ] {
            assert_eq!(safe_link(input), None, "{input:?}");
            assert!(
                !tree(input).iter().any(|p| matches!(p, Tree::Link { .. })),
                "{input:?} parsed as a link"
            );
        }
    }

    #[test]
    fn invisible_characters_refuse_a_link() {
        for ch in [
            '\u{61c}',
            '\u{115f}',
            '\u{1160}',
            '\u{3164}',
            '\u{ffa0}',
            '\u{e0041}',
            '\u{e0000}',
            '\u{34f}',
            '\u{180e}',
            '\u{2800}',
            '\u{200d}',
            '\u{ad}',
            '\u{fff9}',
            '\u{2060}',
            '\u{202e}',
        ] {
            for url in [
                format!("https://good.example/{ch}x"),
                format!("https://good.example/x{ch}"),
                format!("https://go{ch}od.example/"),
            ] {
                assert_eq!(safe_link(&url), None, "{url:?}");
            }
        }
    }

    #[test]
    fn the_host_is_shown_as_ascii() {
        assert_eq!(
            tree("https://\u{430}pple.com/login"),
            vec![link("https://xn--pple-43d.com/login")]
        );
        assert_eq!(
            tree("https://g\u{f6}\u{f6}gle.com/"),
            vec![link("https://xn--ggle-5qaa.com/")]
        );
        assert_eq!(
            tree("https://example.com/\u{e5}"),
            vec![link("https://example.com/%C3%A5")]
        );
        assert_eq!(
            tree("mail mailto:Ada.L+x@example.com now"),
            vec![t("mail "), link("mailto:Ada.L+x@example.com"), t(" now")]
        );
    }

    #[test]
    fn mentions_are_pills_and_never_glue() {
        let r = |x: &str| Tree::Ref(x.to_owned());
        assert_eq!(tree(&format!("hi <@{ID}>")), vec![t("hi "), r(ID)]);
        assert_eq!(
            tree(&format!("**hi <@{ID}>**")),
            vec![Tree::Strong(vec![t("hi "), r(ID)])]
        );
        assert_eq!(
            tree("> <@everyone> *x*"),
            vec![Tree::Quote(vec![
                r("everyone"),
                t(" "),
                Tree::Em(vec![t("x")])
            ])]
        );
        assert_eq!(
            tree(&format!("*a <@{ID}> b*")),
            vec![Tree::Em(vec![t("a "), r(ID), t(" b")])]
        );
        // Code keeps the literal token.
        assert_eq!(tree(&format!("`<@{ID}>`")), vec![code(&format!("<@{ID}>"))]);
        assert_eq!(
            tree(&format!("```\n<@{ID}>\n```")),
            vec![Tree::CodeBlock {
                text: format!("<@{ID}>"),
                lang: None
            }]
        );
        // A mention is not a word, so it cannot glue a url.
        assert_eq!(
            tree(&format!("<@{ID}>https://example.com"))
                .iter()
                .filter(|p| matches!(p, Tree::Link { .. }))
                .count(),
            1
        );
    }

    /// A `<#id>` token is a pill the resolver names (it is asked for `#` and the id); in code it stays the literal token.
    /// A pill that opens no channel always reads `#unknown`, whatever label its resolver gave.
    #[test]
    fn channel_tokens_are_pills_and_code_keeps_them_literal() {
        let hex = "ab".repeat(16);
        let id = dilla_client::state::ChannelId([0xab; 16]);
        let tok = format!("<#{hex}>");
        let resolve = |target: &str| Pill {
            label: if target == format!("#{hex}") {
                "#general".into()
            } else {
                "@x".into()
            },
            me: false,
            broadcast: false,
            user: None,
            channel: (target == format!("#{hex}")).then_some(id),
        };
        let parts = parse_markdown(&format!("see {tok}, `{tok}`"), &resolve, &no_emoji);
        assert_eq!(
            parts,
            vec![
                Body::Text("see ".into()),
                Body::Mention(Pill {
                    label: "#general".into(),
                    me: false,
                    broadcast: false,
                    user: None,
                    channel: Some(id),
                }),
                Body::Text(", ".into()),
                Body::Code(tok.clone()),
            ]
        );
        // The pill's Debug says it opens a channel, never which one.
        let shown = format!("{:?}", parts[1]);
        assert!(shown.contains("channel: true"), "{shown}");
        assert!(!shown.contains("abab") && !shown.contains("171"), "{shown}");
        assert_eq!(
            parse_markdown(&format!("```\n{tok}\n```"), &resolve, &no_emoji),
            vec![Body::CodeBlock {
                text: tok.clone(),
                lang: None
            }]
        );
        // A channel token is not a word either: it never glues a url.
        assert_eq!(
            tree(&format!("{tok}https://example.com"))
                .iter()
                .filter(|p| matches!(p, Tree::Link { .. }))
                .count(),
            1
        );
        // A resolver that cannot open it never shows its label, nor any part of the id.
        let careless = parse_markdown(
            &tok,
            &|t| Pill {
                label: t.to_owned(),
                me: false,
                broadcast: false,
                user: None,
                channel: None,
            },
            &no_emoji,
        );
        assert!(matches!(&careless[..], [Body::Mention(p)] if p.label == "#unknown"));
        assert!(!format!("{careless:?}").contains("abab"));
    }

    #[test]
    fn bidi_controls_cannot_reorder_a_link() {
        let body = "\u{202e} https://evil.example/?moc.elgoog//:sptth";
        assert_eq!(
            tree(body),
            vec![t(" "), link("https://evil.example/?moc.elgoog//:sptth")]
        );
        // A body with no link loses them too, as the phones' do ("Trojan source"): its text, inline code, a code block and its
        // language, a mention's label.
        assert_eq!(tree("abc \u{200f} def \u{61c}"), vec![t("abc  def ")]);
        assert_eq!(
            tree("a\u{202e}b `\u{2066}c\u{2069}`"),
            vec![t("ab "), Tree::Code("c".into())]
        );
        assert_eq!(
            tree("```rs\nlet a = \"\u{202e}\u{2066}\";\n```"),
            vec![Tree::CodeBlock {
                text: "let a = \"\";".into(),
                lang: Some("rs".into()),
            }]
        );
        let parts = parse_markdown(
            &format!("<@{ID}> no link"),
            &|_| Pill {
                label: "\u{202e}@bob".into(),
                me: false,
                broadcast: false,
                user: None,
                channel: None,
            },
            &no_emoji,
        );
        assert!(matches!(&parts[0], Body::Mention(p) if p.label == "@bob"));
        // Pill labels lose them in a body that holds a link.
        let parts = parse_markdown(
            &format!("<@{ID}> https://example.com"),
            &|_| Pill {
                label: "\u{202e}@bob".into(),
                me: false,
                broadcast: false,
                user: None,
                channel: None,
            },
            &no_emoji,
        );
        assert!(matches!(&parts[0], Body::Mention(p) if p.label == "@bob"));
    }

    fn best_of(runs: usize, f: impl Fn()) -> std::time::Duration {
        f();
        (0..runs)
            .map(|_| {
                let t = std::time::Instant::now();
                f();
                t.elapsed()
            })
            .min()
            .expect("a run")
    }

    #[test]
    fn survives_deep_nesting_and_long_runs_of_markers() {
        for s in [
            "*".repeat(5000),
            "*a ".repeat(2000),
            format!("{}{}", "**a ".repeat(1000), "**".repeat(1000)),
            format!(
                "{}{}{}",
                "`".repeat(3000),
                "~".repeat(3000),
                ">".repeat(3000)
            ),
        ] {
            // Not just survived: each is parsed in a bounded time (a debug build, a loaded machine).
            let took = best_of(3, || drop(parse(&s)));
            assert!(
                took < std::time::Duration::from_secs(2),
                "{took:?} for {}",
                s.len()
            );
        }
    }

    /// markdown.test.ts F2: the parse is linear. One 32k parse costs less than 3x eight 4k parses (linear is about 1,
    /// quadratic 8), and 4000 characters parse in bounded time whatever they are. The absolute bounds are the web's 25 ms
    /// and 250 ms, times 10 for a debug build on a shared machine.
    #[test]
    #[allow(clippy::type_complexity)]
    fn the_parse_is_linear_on_hostile_input() {
        let cases: Vec<(&str, Box<dyn Fn(usize) -> String>)> = vec![
            (
                "a url then ) repeated",
                Box::new(|n| format!("http://a/{}", ")".repeat(n - 9))),
            ),
            ("(h repeated", Box::new(|n| "(h".repeat(n / 2))),
            (
                "a url then dots",
                Box::new(|n| format!("http://a{}", ".".repeat(n - 8))),
            ),
            ("unclosed fences", Box::new(|n| "```a\n".repeat(n / 5))),
            ("unclosed stars", Box::new(|n| "*a ".repeat(n / 3))),
            (
                "unclosed tildes and underscores",
                Box::new(|n| "~~a_a ".repeat(n / 6)),
            ),
            (
                "backtick runs of growing length",
                Box::new(|n| {
                    let mut s = String::new();
                    let mut k = 1;
                    while s.len() < n {
                        s.push_str(&"`".repeat(k));
                        s.push('a');
                        k += 1;
                    }
                    s.truncate(n);
                    s
                }),
            ),
            ("quotes", Box::new(|n| "> *a\n".repeat(n / 5))),
            ("links in brackets", Box::new(|n| "(http://a".repeat(n / 9))),
            (
                "many short links",
                Box::new(|n| "http://a.b/c ".repeat(n / 13)),
            ),
            (
                "links with parentheses",
                Box::new(|n| "https://a.b/(x)) ".repeat(n / 17)),
            ),
            (
                "links in emphasis",
                Box::new(|n| "*http://a.b/c* ".repeat(n / 15)),
            ),
        ];
        let ms = std::time::Duration::from_millis;
        for (name, make) in &cases {
            let (small, large) = (make(4000), make(32000));
            assert!(
                best_of(5, || drop(parse(&small))) < ms(250),
                "{name}: 4000 characters"
            );
            assert!(
                best_of(3, || drop(parse(&make(50_000)))) < ms(2500),
                "{name}: 50000 characters"
            );
            // Eight 4k parses against one 32k, in turns, the best of five of each.
            let mut eight = std::time::Duration::MAX;
            let mut one = std::time::Duration::MAX;
            for _ in 0..5 {
                let t = std::time::Instant::now();
                for _ in 0..8 {
                    drop(parse(&small));
                }
                eight = eight.min(t.elapsed());
                let t = std::time::Instant::now();
                drop(parse(&large));
                one = one.min(t.elapsed());
            }
            let growth = one.as_secs_f64() / eight.as_secs_f64().max(0.000_1);
            assert!(
                growth < 3.0,
                "{name}: 8x the input cost {growth:.1}x (eight 4k: {eight:?}, one 32k: {one:?})"
            );
        }
    }

    /// markdown.test.ts F2, last case: the memo hands back the same parse of a body, and a fresh parse of it is another.
    #[test]
    fn remembers_the_parse_of_a_body() {
        let body = format!("**x** https://example.com {}", ID);
        // A local memo: the global one is churned by `the_parse_memo_is_bounded` on another thread.
        let mut memo: Lru<Parsed> = Lru::web();
        let first = memo.memo(&body, || parse(&body));
        assert!(Arc::ptr_eq(&first, &memo.memo(&body, || parse(&body))));
        assert_eq!(first.tree, parse(&body).tree);
        assert_eq!(parse_cached(&body).tree, parse(&body).tree);
    }

    /// N1: the memo is bounded: 200 bodies, 2 MB of body text, and a body over `BODY` characters is not kept.
    #[test]
    fn the_parse_memo_is_bounded() {
        for k in 0..700 {
            let body = format!("{k} {} ", "y".repeat(3900));
            parse_cached(&body);
            let (entries, chars) = cache_size();
            assert!(entries <= super::super::cache::ENTRIES);
            assert!(chars <= super::super::cache::CHARS);
        }
        let long = format!("{}{}", "a".repeat(super::super::cache::BODY + 1), ID);
        assert!(!Arc::ptr_eq(&parse_cached(&long), &parse_cached(&long)));
        assert_eq!(parse_cached(&long).tree, parse(&long).tree);
    }

    /// markdown.test.ts: every link that comes out is canonical, safe and shown as its own href (the web's alphabet,
    /// with the bidi controls and the lookalike letter).
    #[test]
    fn fuzz_every_link_is_canonical_safe_and_its_own_text() {
        fn walk(parts: &[Tree]) {
            for p in parts {
                match p {
                    Tree::Link { href, text } => {
                        assert_eq!(safe_link(href).as_deref(), Some(href.as_str()));
                        assert_eq!(text, href);
                    }
                    Tree::NamedLink { href, text, host } => {
                        assert_eq!(safe_link(href).as_deref(), Some(href.as_str()));
                        assert_eq!(link_host(href).as_ref(), Some(host));
                        walk(text);
                    }
                    Tree::Strong(c) | Tree::Em(c) | Tree::Strike(c) | Tree::Quote(c) => walk(c),
                    Tree::Heading { children, .. } => walk(children),
                    Tree::List { items, .. } => {
                        for i in items {
                            walk(&i.children);
                            walk(i.nested.as_deref().map_or(&[], std::slice::from_ref));
                        }
                    }
                    Tree::Table { head, rows } => {
                        for c in head.iter().chain(rows.iter().flatten()) {
                            walk(c);
                        }
                    }
                    _ => {}
                }
            }
        }
        let alphabet: Vec<&str> = vec![
            "a", " ", "*", "_", "`", "\n", "(", ")", "http", "https://", "mailto:", "x@y.z", "a.b",
            "/", ":", ".", "\u{202e}", "\u{61c}", "\u{3164}", "\u{430}", "?", "#",
        ];
        let mut seed: u64 = 3;
        let mut rand = |n: usize| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345) & 0x7fff_ffff;
            ((seed >> 8) as usize) % n
        };
        for _ in 0..3000 {
            let len = rand(60);
            let input: String = (0..len).map(|_| alphabet[rand(alphabet.len())]).collect();
            walk(&parse(&input).tree);
        }
    }

    /// The parser only removes markers: what a reader sees is the input with some of `\ * _ ~ ` > `, line breaks, spaces
    /// and a fence's lines taken out, in the same order, whatever the input is.
    #[test]
    fn fuzz_the_visible_text_is_the_input_minus_markers() {
        fn visible(parts: &[Tree]) -> String {
            parts
                .iter()
                .map(|p| match p {
                    Tree::Text(t) | Tree::Code(t) => t.clone(),
                    Tree::Link { text, .. } => text.clone(),
                    Tree::CodeBlock { text, lang } => {
                        format!("{}{text}", lang.clone().unwrap_or_default())
                    }
                    Tree::Ref(r) => format!("<@{r}>"),
                    Tree::Channel(c) => format!("<#{c}>"),
                    Tree::Strong(c) | Tree::Em(c) | Tree::Strike(c) | Tree::Quote(c) => visible(c),
                    // The alphabet has no `#`, `-`, `|` or http address, so these never come out of it.
                    // A `*` and a space start a list item, whose markers are dropped like the others.
                    Tree::List { items, .. } => items
                        .iter()
                        .map(|i| {
                            visible(&i.children)
                                + &visible(i.nested.as_deref().map_or(&[], std::slice::from_ref))
                        })
                        .collect(),
                    Tree::Heading { .. }
                    | Tree::Table { .. }
                    | Tree::NamedLink { .. }
                    | Tree::Emoji { .. }
                    | Tree::Spoiler(_) => {
                        unreachable!("not in the alphabet")
                    }
                })
                .collect()
        }
        let marker = |c: char| "\\*_~`>\n ".contains(c);
        let mention = format!("<@{ID}>");
        let alphabet: Vec<&str> = vec![
            "a", "x", " ", "*", "_", "~~", "`", "```", "\n```\n", "```x\n", "\n", "\\", "> ", "[",
            "]", "(", ")", &mention, "**", "a b",
        ];
        let mut seed: u64 = 11;
        let mut rand = |n: usize| {
            seed = (seed.wrapping_mul(1_103_515_245).wrapping_add(12345)) & 0x7fff_ffff;
            ((seed >> 8) as usize) % n
        };
        for _ in 0..1500 {
            let len = rand(200);
            let input: String = (0..len).map(|_| alphabet[rand(alphabet.len())]).collect();
            let seen = visible(&parse(&input).tree);
            let chars: Vec<char> = input.chars().collect();
            let mut at = 0usize;
            let mut bad = "";
            'outer: for ch in seen.chars() {
                let mut found = None;
                for (k, c) in chars.iter().enumerate().skip(at) {
                    // A hard-wrapped list item reads its line break as a space; every other newline stays strict.
                    if *c == ch || (ch == ' ' && *c == '\n') {
                        found = Some(k);
                        break;
                    }
                }
                let Some(k) = found else {
                    bad = "not in order";
                    break 'outer;
                };
                if chars[at..k].iter().any(|d| !marker(*d)) {
                    bad = "dropped a non-marker";
                    break 'outer;
                }
                at = k + 1;
            }
            if bad.is_empty() && chars[at..].iter().any(|d| !marker(*d)) {
                bad = "dropped a non-marker at the end";
            }
            assert_eq!(bad, "", "{input:?} -> {seen:?}");
        }
    }

    #[test]
    fn text_without_a_marker_is_exactly_itself() {
        for input in [
            "plain",
            "a b  c",
            "emoji 🎉 ok",
            "tabs\tand\nlines",
            "a.b/c:d@e <not a mention>",
        ] {
            assert_eq!(tree(input), vec![t(input)], "{input:?}");
        }
        assert_eq!(tree(""), Vec::<Tree>::new());
    }

    fn heading(level: u8, c: Vec<Tree>) -> Tree {
        Tree::Heading { level, children: c }
    }
    fn item(c: Vec<Tree>) -> ListItem {
        ListItem {
            children: c,
            nested: None,
        }
    }
    fn list(ordered: bool, start: u32, items: Vec<ListItem>) -> Tree {
        Tree::List {
            ordered,
            start,
            items,
        }
    }
    fn named(href: &str, text: Vec<Tree>, host: &str) -> Tree {
        Tree::NamedLink {
            href: href.to_owned(),
            text,
            host: host.to_owned(),
        }
    }
    fn is_block(p: &Tree) -> bool {
        matches!(
            p,
            Tree::Heading { .. } | Tree::List { .. } | Tree::Table { .. }
        )
    }

    #[test]
    fn headings_one_to_three_and_deeper_as_three() {
        assert_eq!(tree("# one"), vec![heading(1, vec![t("one")])]);
        assert_eq!(tree("## two"), vec![heading(2, vec![t("two")])]);
        assert_eq!(tree("### three"), vec![heading(3, vec![t("three")])]);
        assert_eq!(tree("###### six"), vec![heading(3, vec![t("six")])]);
        assert_eq!(
            tree("intro\n# Title *x*\nafter"),
            vec![
                t("intro"),
                heading(1, vec![t("Title "), Tree::Em(vec![t("x")])]),
                t("after")
            ]
        );
    }

    #[test]
    fn a_hash_without_a_space_is_text() {
        for input in ["#tag", "##tag", "a # b", "#", "# ", "  # indented"] {
            assert!(!tree(input).iter().any(is_block), "{input:?}");
        }
        assert_eq!(tree("#tag"), vec![t("#tag")]);
    }

    #[test]
    fn bullet_and_numbered_lists_with_one_level_of_nesting() {
        assert_eq!(
            tree("- a\n* b"),
            vec![list(false, 1, vec![item(vec![t("a")]), item(vec![t("b")])])]
        );
        assert_eq!(
            tree("- a\n  1. x\n  2. y\n- b"),
            vec![list(
                false,
                1,
                vec![
                    ListItem {
                        children: vec![t("a")],
                        nested: Some(Box::new(list(
                            true,
                            1,
                            vec![item(vec![t("x")]), item(vec![t("y")])]
                        ))),
                    },
                    item(vec![t("b")]),
                ]
            )]
        );
        // A blank line ends the list.
        assert_eq!(
            tree("- a\n\n- b"),
            vec![
                list(false, 1, vec![item(vec![t("a")])]),
                list(false, 1, vec![item(vec![t("b")])])
            ]
        );
        assert_eq!(
            tree("- a *b*"),
            vec![list(
                false,
                1,
                vec![item(vec![t("a "), Tree::Em(vec![t("b")])])]
            )]
        );
    }

    #[test]
    fn a_second_level_of_nesting_folds_into_the_first() {
        assert_eq!(
            tree("- a\n  - b\n    - c"),
            vec![list(
                false,
                1,
                vec![ListItem {
                    children: vec![t("a")],
                    nested: Some(Box::new(list(
                        false,
                        1,
                        vec![item(vec![t("b")]), item(vec![t("c")])]
                    ))),
                }]
            )]
        );
    }

    /// Hard-wrapped items (indented and lazy continuation lines) stay one item each, in one list.
    #[test]
    fn a_hard_wrapped_list_item_stays_one_item() {
        assert_eq!(
            tree("- one\n  wrapped\n- two\nlazy\n- three\n  also\n  more"),
            vec![list(
                false,
                1,
                vec![
                    item(vec![t("one wrapped")]),
                    item(vec![t("two lazy")]),
                    item(vec![t("three also more")]),
                ]
            )]
        );
        // A heading, a quote and a lazy line with a pipe are not continuations.
        for rest in ["# h", "> q", "a | b"] {
            let got = tree(&format!("- a\n{rest}"));
            assert_eq!(got.len(), 2, "{rest:?}: {got:?}");
        }
    }

    /// The gpui14 release notes hard-wrap items onto lines that start with a code span: "Before you upgrade" is one list
    /// of six items, and "Rolling back" holds its `dilla.toml`.
    #[test]
    fn the_release_notes_keep_their_wrapped_items() {
        let notes = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../docs/deploy/releases/v0.1.0-gpui14.md"
        ));
        let parts = tree(notes);
        let at = parts
            .iter()
            .position(|p| matches!(p, Tree::Heading { children, .. } if children == &vec![t("Before you upgrade")]))
            .expect("the heading");
        let Some(Tree::List { items, .. }) =
            parts[at..].iter().find(|p| matches!(p, Tree::List { .. }))
        else {
            panic!("a list after the heading")
        };
        assert_eq!(items.len(), 6);
        let holds_toml = |c: &[Tree]| {
            c.iter()
                .any(|p| matches!(p, Tree::Code(c) if c == "dilla.toml"))
        };
        assert!(items.iter().any(|i| holds_toml(&i.children)));
        // A `#` or `>` that is no heading or quote continues; a real quote or heading ends the list.
        assert_eq!(
            tree("- a\n#123 b\n  > 2 GiB"),
            vec![list(false, 1, vec![item(vec![t("a #123 b > 2 GiB")])])]
        );
        assert_eq!(tree("- a\n  `b`").len(), 1);
        assert_eq!(tree("- a\n> q").len(), 2);
    }

    #[test]
    fn a_numbered_list_keeps_its_start() {
        assert_eq!(
            tree("3. c\n4. d"),
            vec![list(true, 3, vec![item(vec![t("c")]), item(vec![t("d")])])]
        );
    }

    fn cells(v: &[&str]) -> Vec<Vec<Tree>> {
        v.iter()
            .map(|c| if c.is_empty() { vec![] } else { vec![t(c)] })
            .collect()
    }

    #[test]
    fn a_pipe_table_needs_its_separator_row() {
        assert_eq!(
            tree("| a | b |\n|---|:---:|\n| 1 | 2 |\n| 3 | 4 |"),
            vec![Tree::Table {
                head: cells(&["a", "b"]),
                rows: vec![cells(&["1", "2"]), cells(&["3", "4"])],
            }]
        );
        // No outer pipes; the table ends at a line without a pipe.
        assert_eq!(
            tree("a | b\n--- | ---\n1 | 2\nafter"),
            vec![
                Tree::Table {
                    head: cells(&["a", "b"]),
                    rows: vec![cells(&["1", "2"])],
                },
                t("after")
            ]
        );
        // No separator, or a separator that does not fit: text.
        for input in [
            "| a | b |\n| 1 | 2 |",
            "a | b\n---",
            "a | b\n--- | --- | ---",
        ] {
            assert!(!tree(input).iter().any(is_block), "{input:?}");
        }
        assert_eq!(
            tree("| a | b |\n| 1 | 2 |"),
            vec![t("| a | b |\n| 1 | 2 |")]
        );
    }

    #[test]
    fn table_cells_hold_inline_markdown() {
        assert_eq!(
            tree("| a | b |\n|---|---|\n| **x** | `y` https://example.com |"),
            vec![Tree::Table {
                head: cells(&["a", "b"]),
                rows: vec![vec![
                    vec![Tree::Strong(vec![t("x")])],
                    vec![code("y"), t(" "), link("https://example.com/")]
                ]],
            }]
        );
    }

    #[test]
    fn a_short_table_row_is_padded_and_a_long_one_cut() {
        assert_eq!(
            tree("a | b | c\n--- | --- | ---\n1 | x\n1 | 2 | 3 | 4"),
            vec![Tree::Table {
                head: cells(&["a", "b", "c"]),
                rows: vec![cells(&["1", "x", ""]), cells(&["1", "2", "3"])],
            }]
        );
    }

    #[test]
    fn a_named_link_keeps_its_text_and_shows_its_host() {
        assert_eq!(
            tree("see [the *docs*](https://example.com/a) now"),
            vec![
                t("see "),
                named(
                    "https://example.com/a",
                    vec![t("the "), Tree::Em(vec![t("docs")])],
                    "example.com"
                ),
                t(" now")
            ]
        );
        // The address is stored normalised, and trailing punctuation stays outside.
        assert_eq!(
            tree("[x](https://example.com)."),
            vec![
                named("https://example.com/", vec![t("x")], "example.com"),
                t(".")
            ]
        );
        // Balanced parentheses stay in the address.
        assert_eq!(
            tree("[x](https://example.com/a_(b))"),
            vec![named(
                "https://example.com/a_(b)",
                vec![t("x")],
                "example.com"
            )]
        );
        assert!(
            parse("[x](https://example.com)").links,
            "bidi controls are stripped around it"
        );
    }

    #[test]
    fn a_named_link_to_an_unsafe_address_stays_literal() {
        for input in [
            "[x](javascript:alert(1))",
            "[x](ftp://example.com)",
            "[x](https://user:pw@example.com/)",
            "[x](//example.com)",
            "[x](example.com)",
            "[x]()",
            "[](https://example.com)",
            "[x](https://example.com",
        ] {
            assert!(
                !tree(input)
                    .iter()
                    .any(|p| matches!(p, Tree::NamedLink { .. })),
                "{input:?}"
            );
        }
        assert_eq!(
            tree("[x](javascript:alert(1))"),
            vec![t("[x](javascript:alert(1))")]
        );
        assert_eq!(tree("[x](ftp://a.b)"), vec![t("[x](ftp://a.b)")]);
    }

    /// Review Focus 4: the text is the sender's, the host is not.
    #[test]
    fn a_named_link_whose_text_is_an_address_still_shows_the_real_host() {
        assert_eq!(
            tree("[https://github.com](https://evil.example/x)"),
            vec![named(
                "https://evil.example/x",
                vec![t("https://github.com")],
                "evil.example"
            )]
        );
        // Also inside emphasis within the text.
        let parsed = tree("[**https://github.com**](https://evil.example/)");
        assert!(matches!(&parsed[0], Tree::NamedLink { host, .. } if host == "evil.example"));
    }

    #[test]
    fn a_named_link_href_is_the_address_links_open_takes() {
        // P10b: `links::open` opens an href only when `safe_link` gives it back unchanged.
        for input in [
            "[x](https://example.com)",
            "[x](HTTPS://Example.COM/a)",
            "[x](https://\u{430}pple.com)",
            "[x](mailto:Ada@Example.com)",
        ] {
            let parsed = tree(input);
            let Some(Tree::NamedLink { href, host, .. }) = parsed.first() else {
                panic!("{input:?} is not a named link: {parsed:?}");
            };
            assert_eq!(safe_link(href).as_deref(), Some(href.as_str()), "{input:?}");
            assert_eq!(link_host(href).as_ref(), Some(host));
        }
        let opened = tree("[x](https://example.com)");
        assert!(
            matches!(&opened[0], Tree::NamedLink { href, .. } if href == "https://example.com/")
        );
    }

    #[test]
    fn a_non_ascii_host_shows_as_punycode() {
        assert_eq!(
            tree("[x](https://\u{430}pple.com/login)"),
            vec![named(
                "https://xn--pple-43d.com/login",
                vec![t("x")],
                "xn--pple-43d.com"
            )]
        );
    }

    #[test]
    fn a_mailto_named_link_shows_the_domain() {
        assert_eq!(
            tree("[mail me](mailto:ada@example.com)"),
            vec![named(
                "mailto:ada@example.com",
                vec![t("mail me")],
                "example.com"
            )]
        );
        assert_eq!(
            link_host("mailto:ada@example.com").as_deref(),
            Some("example.com")
        );
        assert_eq!(link_host("javascript:x"), None);
    }

    #[test]
    fn images_and_html_stay_literal() {
        let parsed = tree("![alt](https://example.com/i.png)");
        assert!(!parsed.iter().any(|p| matches!(p, Tree::NamedLink { .. })));
        assert_eq!(
            tree("![alt](ftp://example.com/i.png)"),
            vec![t("![alt](ftp://example.com/i.png)")]
        );
        assert_eq!(
            tree("[<b>x</b>](javascript:y) <a href=https://e.example>z</a>"),
            vec![t(
                "[<b>x</b>](javascript:y) <a href=https://e.example>z</a>"
            )]
        );
    }

    #[test]
    fn mixed_and_malformed_blocks_stay_literal() {
        for input in [
            "-no space",
            "*a",
            "1.x",
            "1) a",
            "-",
            "- ",
            "####",
            "|---|---|",
            "| a |",
            "[a] (https://example.com)",
            "[a(https://example.com)",
        ] {
            let p = tree(input);
            assert!(
                !p.iter()
                    .any(|p| is_block(p) || matches!(p, Tree::NamedLink { .. })),
                "{input:?} -> {p:?}"
            );
        }
        // Text between blocks stays; a line right under a list item continues it.
        assert_eq!(
            tree("# h\ntext\n- a\n\ntext"),
            vec![
                heading(1, vec![t("h")]),
                t("text"),
                list(false, 1, vec![item(vec![t("a")])]),
                t("\ntext")
            ]
        );
        assert_eq!(
            tree("- a\ntext"),
            vec![list(false, 1, vec![item(vec![t("a text")])])]
        );
        // Blocks inside a code fence stay code.
        assert_eq!(
            tree("```\n# h\n- a\n```"),
            vec![Tree::CodeBlock {
                text: "# h\n- a".into(),
                lang: None
            }]
        );
    }

    #[test]
    fn the_new_blocks_stay_out_of_debug() {
        let body = "# zebra\n- zebra\n  - zebra\n\n| zebra | b |\n|---|---|\n| zebra | [zebra](https://zebra.test) |";
        let parsed = parse(body);
        let parts = parse_markdown(body, &|_| unreachable!(), &no_emoji);
        for shown in [format!("{parsed:?}"), format!("{parts:?}")] {
            assert!(
                !shown.contains("zebra"),
                "a decrypted text: {} bytes",
                shown.len()
            );
        }
        assert!(format!("{parsed:?}").contains("Heading"));
        assert!(format!("{parts:?}").contains("NamedLink"));
    }

    /// Review fix 1: padding a short row must not turn a few bytes into many cells, and a table has a column cap.
    #[test]
    fn a_hostile_table_is_prose_and_its_cells_are_counted() {
        let n = 16_000usize;
        let bound = 64 * n * (n as f64).log2().ceil() as usize;
        let hostile = [
            // 10 columns, then a 2-byte row per 10 padded cells.
            format!(
                "{}\n{}\n{}",
                "|".repeat(10),
                "|---".repeat(10),
                "|\n".repeat(n / 2 - 40)
            ),
            // Far more columns than the cap.
            format!("{}\n{}\n|\n|\n", "a|".repeat(2000), "---|".repeat(2000)),
            // The widest allowed table with one-byte rows.
            format!(
                "{}\n{}\n{}",
                "a|".repeat(MAX_TABLE_COLUMNS),
                "---|".repeat(MAX_TABLE_COLUMNS),
                "|\n".repeat(n / 2 - 200)
            ),
        ];
        for body in &hostile {
            let before = work();
            let parsed = parse(body);
            let used = work() - before;
            let cells: usize = parsed
                .tree
                .iter()
                .map(|p| match p {
                    Tree::Table { head, rows } => head.len() * (rows.len() + 1),
                    _ => 0,
                })
                .sum();
            assert!(
                cells <= body.len(),
                "{cells} cells from {} bytes",
                body.len()
            );
            assert!(used <= bound, "{used} > {bound}");
            assert!(
                !parsed.tree.iter().any(|p| matches!(p, Tree::Table { .. })),
                "a table that pads past its bytes is prose"
            );
        }
        // A table that fits still is one, and every cell it has is counted.
        let before = work();
        let ok = parse("a|b|c\n---|---|---\n1|\n1|2|3");
        assert!(matches!(&ok.tree[0], Tree::Table { rows, .. } if rows.len() == 2));
        assert!(work() - before >= 9, "one unit of work per cell");
    }

    /// Security review of e3b4ecc8a: a table is accepted or rejected from its line lengths before any row is parsed, and a
    /// rejected one is never scanned again from the next line. Many `---|---` lines, then more than 5x as many `|` lines.
    #[test]
    fn a_rejected_table_is_never_parsed_twice() {
        let n = 16_000usize;
        let sep = "---|---\n".repeat(n / 4 / 8);
        let pipes = "|\n".repeat(n * 3 / 4 / 2);
        let body = format!("a|b\n{sep}{pipes}");
        let before = work();
        let parsed = parse(&body);
        let used = work() - before;
        assert!(
            !parsed.tree.iter().any(|p| matches!(p, Tree::Table { .. })),
            "it pads past its bytes: prose"
        );
        // Linear, not quadratic: a small multiple of the body's size.
        assert!(
            used <= 32 * body.len(),
            "{used} units for {} bytes",
            body.len()
        );
        // The text is all still there.
        let text: String = parsed
            .tree
            .iter()
            .map(|p| match p {
                Tree::Text(t) => t.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(text.replace('\n', ""), body.replace('\n', ""));
    }

    #[test]
    fn a_16000_byte_body_parses_in_bounded_work() {
        let n = 16_000usize;
        let bound = 64 * n * (n as f64).log2().ceil() as usize;
        for unit in [
            "[",
            "|",
            "-",
            "#",
            "[a](h",
            "# [|-",
            "|-\n",
            "[a](https://x",
        ] {
            let body: String = unit.repeat(n / unit.len() + 1).chars().take(n).collect();
            let before = work();
            drop(parse(&body));
            let used = work() - before;
            assert!(used > 0, "the counter counts: {unit:?}");
            assert!(used <= bound, "{unit:?}: {used} > {bound}");
        }
    }
}

/// Spoilers and custom emoji tokens (Task 5).
#[cfg(test)]
mod spoiler_tests {
    use super::*;

    fn t(s: &str) -> Tree {
        Tree::Text(s.to_owned())
    }
    fn spoiler(c: Vec<Tree>) -> Tree {
        Tree::Spoiler(c)
    }
    fn tree(s: &str) -> Vec<Tree> {
        parse(s).tree
    }
    const ID: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

    #[test]
    fn spoiler_edges_parse_and_never_leak_into_summaries() {
        assert_eq!(
            tree("a ||b|| c"),
            vec![t("a "), spoiler(vec![t("b")]), t(" c")]
        );
        assert_eq!(tree("||b"), vec![t("||b")]);
        assert_eq!(tree("||||"), vec![t("||||")]);
        assert_eq!(tree("||a\nb||"), vec![t("||a\nb||")]);
        assert_eq!(tree("`||a||`"), vec![Tree::Code("||a||".into())]);
        assert_eq!(tree("\\|\\|a||"), vec![t("||a||")]);
        assert_eq!(
            tree("**||a||**"),
            vec![Tree::Strong(vec![spoiler(vec![t("a")])])]
        );
        assert_eq!(
            tree("||https://x.example||"),
            vec![spoiler(vec![Tree::Link {
                href: "https://x.example/".into(),
                text: "https://x.example/".into()
            }])]
        );
        assert_eq!(
            tree("||a|| ||b||"),
            vec![spoiler(vec![t("a")]), t(" "), spoiler(vec![t("b")])]
        );
        // Emphasis never reaches across a spoiler's edge.
        assert_eq!(
            tree("**a ||b** c||"),
            vec![t("**a "), spoiler(vec![t("b** c")])]
        );
        // A list item's lines are joined by a space no spoiler crosses; a table cell's escaped pipes are no marker.
        assert_eq!(
            tree("- ||a\n  b||"),
            vec![Tree::List {
                ordered: false,
                start: 1,
                items: vec![ListItem {
                    children: vec![t("||a b||")],
                    nested: None
                }]
            }]
        );
        assert!(
            !format!("{:?}", tree("a | b\n--- | ---\n\\|\\|x\\|\\| | y")).contains("Spoiler"),
            "an escaped pipe in a cell opens nothing"
        );
        // Mentions and emoji are allowed inside.
        let inner = tree(&format!("||<@everyone> <:a_b:{ID}>||"));
        assert_eq!(
            inner,
            vec![spoiler(vec![
                Tree::Ref("everyone".into()),
                t(" "),
                Tree::Emoji {
                    name: "a_b".into(),
                    id: ID.into()
                }
            ])]
        );
    }

    /// The parser's spoilers are always a part of what a preview hides (`notify::spoiler_spans`): over random bodies of the
    /// characters that matter, no letter a spoiler holds is left in a preview
    /// (a small one: an address is shown with its host in small letters).
    #[test]
    fn a_preview_hides_whatever_the_markdown_does() {
        fn shown(tree: &[Tree]) -> usize {
            tree.iter()
                .map(|p| match p {
                    Tree::Text(x) | Tree::Code(x) => x.matches('z').count(),
                    Tree::CodeBlock { text, .. } => text.matches('z').count(),
                    Tree::Link { text, .. } => text.matches('z').count(),
                    Tree::Spoiler(_) => 0,
                    Tree::Strong(c) | Tree::Em(c) | Tree::Strike(c) | Tree::Quote(c) => shown(c),
                    Tree::Heading { children, .. } => shown(children),
                    Tree::List { items, .. } => items
                        .iter()
                        .map(|i| {
                            shown(&i.children)
                                + shown(i.nested.as_deref().map_or(&[], std::slice::from_ref))
                        })
                        .sum(),
                    Tree::Table { head, rows } => head
                        .iter()
                        .chain(rows.iter().flatten())
                        .map(|c| shown(c))
                        .sum(),
                    Tree::NamedLink { text, .. } => shown(text),
                    _ => 0,
                })
                .sum()
        }
        fn left(body: &str) -> usize {
            let (mut left, mut at) = (0, 0);
            for r in dilla_client::features::notify::spoiler_spans(body) {
                left += body[at..r.start].matches('z').count();
                at = r.end;
            }
            left + body[at..].matches('z').count()
        }
        // A link takes pipes out of the pairing, as code does.
        for body in [
            "https://e.example/|| **b ||z||**",
            "[x](HTTPS://e.example/||) **b ||z||**",
            "[a ||b](https://e.example) **c ||z||**",
            "https://e.example/|| [t ||z||](https://u.example)",
            "[a ||b](mailto:a@e.example) **c ||z||**",
        ] {
            assert_eq!((shown(&parse(body).tree), left(body)), (0, 0), "{body:?}");
        }
        let signs: Vec<&str> = "|||\\`*_~zz \n-> #[]()1.|".split("").collect();
        let links = [
            "||",
            "||",
            "z",
            "z",
            "**",
            "*",
            " ",
            "[",
            "b",
            "\n",
            "https://e.example/",
            "mailto:a@e.example",
            "](https://e.example/||)",
            "](https://e.example)",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for n in 0..60_000 {
            let pieces = if n % 2 == 0 { &signs[..] } else { &links[..] };
            let len = 1 + (next() % 16) as usize;
            let body: String = (0..len)
                .map(|_| pieces[(next() % pieces.len() as u64) as usize])
                .collect();
            let left = left(&body);
            let seen = shown(&parse(&body).tree);
            assert!(
                left <= seen,
                "a preview shows more than the log: {body:?} ({left} > {seen})"
            );
        }
    }

    #[test]
    fn tokens_resolve_or_fall_back() {
        let id = unhex16(ID).unwrap();
        let catalog = |name: &str, hex: &str| {
            if hex == ID {
                EmojiRef {
                    id,
                    shown: "party".into(),
                    picture: None,
                    fallback: None,
                }
            } else {
                EmojiRef::fallback(id, name, Fallback::Elsewhere)
            }
        };
        let pill = |_: &str| Pill {
            label: String::new(),
            me: false,
            broadcast: false,
            user: None,
            channel: None,
        };
        let body = |s: &str| parse_markdown(s, &pill, &catalog);
        match &body(&format!("<:zzz:{ID}>"))[0] {
            Body::Emoji(e) => {
                assert_eq!(e.shown, "party", "the catalog's name, not the token's");
                assert_eq!(e.id, id);
                assert_eq!(e.fallback, None);
            }
            other => panic!("not an emoji: {other:?}"),
        }
        let other = "6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b";
        match &body(&format!("<:zzz:{other}>"))[0] {
            Body::Emoji(e) => {
                assert_eq!(e.shown, ":zzz:");
                assert_eq!(e.fallback, Some(Fallback::Elsewhere));
            }
            other => panic!("not an emoji: {other:?}"),
        }
        let upper = format!("<:zzz:{}>", ID.to_uppercase());
        assert_eq!(body(&upper), vec![Body::Text(upper.clone())]);
        for bad in ["<:a:5a>", &format!("<:a b:{ID}>"), &format!("<::{ID}>")] {
            assert_eq!(body(bad), vec![Body::Text(bad.to_owned())], "{bad}");
        }
        // Spoilers are numbered in reading order, and a hidden one's text stays out of Debug.
        let parts = body("||a|| **||b||** ||c||");
        let mut found = Vec::new();
        fn walk(parts: &[Body], found: &mut Vec<u16>) {
            for p in parts {
                match p {
                    Body::Spoiler { index, children } => {
                        found.push(*index);
                        walk(children, found);
                    }
                    Body::Strong(c) => walk(c, found),
                    _ => {}
                }
            }
        }
        walk(&parts, &mut found);
        assert_eq!(found, vec![0, 1, 2]);
        assert!(!format!("{:?}", body("||zebra||")).contains("zebra"));
    }

    #[test]
    fn links_outside_spoilers_are_the_previewable_ones() {
        assert_eq!(
            links_outside_spoilers(
                "a https://a.example/ ||https://b.example/|| `https://c.example/`"
            ),
            vec!["https://a.example/".to_owned()]
        );
    }
}
