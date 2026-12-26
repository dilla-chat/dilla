//! The message body (packages/ui `MessageRow` body, `CodeBlock`; MessageRow.css, CodeBlock.css): the parsed markdown laid
//! out as the web lays it out, every length the CSS's, in Chromium's layout units.
//!
//! A body is a vertical stack of blocks: runs of inline text (strong, em, strike, code spans, links, mention pills), quotes
//! (a 2px left rule, 12px padding, 2px above and below) and fenced code cards. When a body holds a code card the web's
//! body is a grid with a 6px gap between its items; otherwise it is one flow. Inline text is `white-space: pre-wrap;
//! overflow-wrap: anywhere` in a mono face, so every glyph the mono face covers advances 0.6 em (an emoji or a CJK char its
//! fallback glyph's width): a code span is 0.9 em with a 1px frame and
//! 4px padding, a mention pill has 4px padding, and the line breaks at spaces and, for a word longer than a line, inside
//! it (the way [`dilla_desktop_ui::text::wrap`] does), never inside a grapheme cluster.
//!
//! Em is drawn upright: the embedded mono family has no italic face.

use gpui::{
    AnyElement, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement,
    StatefulInteractiveElement as _, Styled, div, px,
};

use dilla_desktop_ui::text::{
    Face, MONO_ADVANCE, ascent_descent, char_advance, chromium_baseline, line, line_height,
    mono_covers, text_advance,
};
use dilla_desktop_ui::tokens::{color, emoji, font, motion as token, radius, text};

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::OnceLock;

use super::cache::{Lru, Shared};
use super::highlight::{TokenKind, highlight_cached};
use super::links::{self, Acts};
use super::markdown::{Body, EmojiRef, Fallback, Pill};
use super::selection::{GlyphRun, TextMap, glyph_offsets, selection_rects};
use crate::screens::emoji_images;
use crate::screens::messages::css::len;
use crate::strings::{t, tf};

/// What a laid-out body is: its height, its elements absolutely placed in a box of the body's width, and its copy text
/// with where each glyph of it is drawn.
pub struct Laid {
    pub height: f32,
    pub elements: Vec<AnyElement>,
    pub map: TextMap,
}

/// MessageRow.css: the body's grid gap when it holds a code card; a quote's margins; the quote's rule and padding.
const BLOCK_GAP: f32 = 6.0;
const QUOTE_MARGIN: f32 = 2.0;
const QUOTE_INDENT: f32 = 2.0 + 12.0;
/// `.d-message-row__code`: 0.9em, a 1px frame and 0.25rem padding; `.d-mention`: 0.25rem padding.
const CODE_SCALE: f32 = 0.9;
/// The free room above a code card's top edge that its ledge reports.
const CARD_LEDGE_ROOM: f32 = 8.0;
const CODE_PAD: f32 = 1.0 + 4.0;
const MENTION_PAD: f32 = 4.0;
/// MessageRow.css `.d-link`: `text-underline-offset: 0.15em`.
const UNDERLINE_OFFSET: f32 = 0.15;

/// CodeBlock.css: the card's 640px maximum, its 30px head (its 1px rule inside), 8px body padding, 19px lines, 320px maximum
/// body, 38px number gutter and 16px right padding.
const CARD_MAX: f32 = 640.0;
const CARD_HEAD: f32 = 30.0;
/// `.d-code-block__head` is border-box: its 1px rule is inside the 30px, so its content is 29px.
const CARD_HEAD_CONTENT: f32 = CARD_HEAD - 1.0;
const CARD_BODY_PAD: f32 = 8.0;
const CARD_LINE: f32 = 19.0;
const CARD_BODY_MAX: f32 = 320.0;
const CARD_GUTTER: f32 = 38.0;
const CARD_RIGHT: f32 = 16.0;

fn body_size() -> f32 {
    f32::from(text::INPUT)
}

/// The body's line height (13px at 1.55).
pub fn body_line() -> f32 {
    line_height(text::INPUT, 1.55)
}

#[derive(Clone, Copy)]
struct Style {
    weight: FontWeight,
    color: Hsla,
    size: f32,
    code: bool,
    strike: bool,
    underline: bool,
    pill: Option<PillStyle>,
    /// The link this span is, by its number in the body (live bug T11).
    link: Option<u16>,
    /// The spoiler this span is in: its place among the body's and whether it is hidden (nothing of it is drawn).
    spoiler: Option<(u16, bool)>,
    /// A custom emoji drawn as `:name:`: why, for its tooltip.
    tip: Option<Fallback>,
}

#[derive(Clone, Copy, PartialEq)]
enum PillStyle {
    Plain,
    Me,
    Broadcast,
    BroadcastMe,
}

impl Style {
    fn base(color: Hsla) -> Self {
        Self {
            weight: font::WEIGHT_BODY,
            color,
            size: body_size(),
            code: false,
            strike: false,
            underline: false,
            pill: None,
            link: None,
            spoiler: None,
            tip: None,
        }
    }

    /// Whether the span is in a spoiler that has not been revealed.
    fn hidden(&self) -> bool {
        matches!(self.spoiler, Some((_, true)))
    }
}

#[derive(Clone, Copy)]
enum Cell {
    Ch(char, u16),
    /// Padding inside a span (left or right), in px.
    Pad(f32, u16),
    /// A char that takes no room and draws nothing but is in the copy text: a spoiler's `||`, a custom emoji's `:name:`.
    Mark(char, u16),
    /// A custom emoji's picture (the flow's `emojis`), one inline box wide. It is no char of the copy text: the `Mark`s after
    /// it are its `:name:`.
    Emoji(usize, u16),
    Break,
}

struct Flow {
    styles: Vec<Style>,
    cells: Vec<Cell>,
    /// The number in the body of this flow's first link, and each of its links' address in order.
    first_link: usize,
    hrefs: Vec<gpui::SharedString>,
    /// Each link's accessible name, parallel to `hrefs`: its address, or "text, host" for a named link.
    names: Vec<gpui::SharedString>,
    /// The links that are `<#id>` pills, by their number, and the channel each opens.
    channels: Vec<(u16, dilla_client::state::ChannelId)>,
    /// The links that are `@person` pills, by their number, and the person each opens the profile card of.
    people: Vec<(u16, dilla_client::state::UserId)>,
    /// The custom emoji with a picture slot in this flow, by [`Cell::Emoji`]'s number.
    emojis: Vec<EmojiRef>,
    /// The flow's base font size and the height of its lines (a heading's are its own).
    size: f32,
    lh: f32,
}

impl Flow {
    fn new(first_link: usize) -> Self {
        Self {
            styles: Vec::new(),
            cells: Vec::new(),
            first_link,
            hrefs: Vec::new(),
            names: Vec::new(),
            channels: Vec::new(),
            people: Vec::new(),
            emojis: Vec::new(),
            size: body_size(),
            lh: body_line(),
        }
    }

    /// A flow of text `size` px, its lines `lh` px.
    fn sized(first_link: usize, size: f32, lh: f32) -> Self {
        Self {
            size,
            lh,
            ..Self::new(first_link)
        }
    }

    /// The accessible name of the body's link `link` (one of this flow's).
    fn name(&self, link: u16) -> &gpui::SharedString {
        &self.names[usize::from(link) - self.first_link]
    }

    /// The address of the body's link `link` (one of this flow's).
    fn href(&self, link: u16) -> &gpui::SharedString {
        &self.hrefs[usize::from(link) - self.first_link]
    }

    /// The channel link `link` opens, when it is a `<#id>` pill.
    fn channel(&self, link: u16) -> Option<dilla_client::state::ChannelId> {
        self.channels
            .iter()
            .find(|(l, _)| *l == link)
            .map(|(_, c)| *c)
    }

    /// The person link `link` opens the card of, when it is an `@person` pill.
    fn person(&self, link: u16) -> Option<dilla_client::state::UserId> {
        self.people
            .iter()
            .find(|(l, _)| *l == link)
            .map(|(_, u)| *u)
    }

    /// The number the next link gets, or `None` past the 16-bit limit: such a link is drawn as plain text, so a click can
    /// never open a different link than the one shown.
    fn next_link(&self) -> Option<u16> {
        u16::try_from(self.first_link + self.hrefs.len()).ok()
    }

    /// The index of a new style. It never wraps: the last slot (65535) is a plain, link-less copy of the style that
    /// found the table full, and every style after that shares it, so no text can take another span's link.
    fn style(&mut self, s: Style) -> u16 {
        const LAST: usize = u16::MAX as usize;
        if self.styles.len() >= LAST {
            if self.styles.len() == LAST {
                self.styles.push(Style {
                    underline: false,
                    pill: None,
                    link: None,
                    ..s
                });
            }
            return u16::MAX;
        }
        self.styles.push(s);
        (self.styles.len() - 1) as u16
    }

    fn text(&mut self, s: &str, style: u16) {
        for c in s.chars() {
            self.cells.push(if c == '\n' {
                Cell::Break
            } else {
                Cell::Ch(c, style)
            });
        }
    }

    /// Chars of the copy text that take no room and draw nothing, in a style of their own (so the glyphs on either side of
    /// them keep their runs).
    fn marks(&mut self, s: &str, style: Style) {
        let st = self.style(style);
        for c in s.chars() {
            self.cells.push(Cell::Mark(c, st));
        }
    }

    /// The cell's char in the copy text, if it has one: a hidden spoiler's chars have none (they only hold its box's room;
    /// the copy has the word marked in front of them instead).
    fn copied(&self, c: &Cell) -> Option<char> {
        match c {
            Cell::Ch(ch, s) | Cell::Mark(ch, s) if !self.styles[usize::from(*s)].hidden() => {
                Some(*ch)
            }
            Cell::Break => Some('\n'),
            Cell::Ch(..) | Cell::Mark(..) | Cell::Pad(..) | Cell::Emoji(..) => None,
        }
    }

    /// The flow's text as copied: its chars, a line break as `\n`, padding as nothing, a hidden spoiler as its word.
    fn plain(&self) -> String {
        self.cells.iter().filter_map(|c| self.copied(c)).collect()
    }

    /// Each cell's offset in [`Self::plain`] in chars, from `base`, and one past the last cell: the offset of the end.
    fn offsets(&self, base: usize) -> Vec<usize> {
        let mut at = base;
        let mut out = Vec::with_capacity(self.cells.len() + 1);
        for c in &self.cells {
            out.push(at);
            at += usize::from(self.copied(c).is_some());
        }
        out.push(at);
        out
    }

    /// Each cell's width as drawn: a grapheme cluster's ([`char_advance`]: a mono cell a char the mono face covers, else
    /// its fallback glyph's width) on the cell of its first char and none on the rest, so a line never breaks inside it;
    /// a pad its own width; a break none.
    fn widths(&self) -> Vec<f32> {
        use unicode_segmentation::UnicodeSegmentation;
        let mut out = Vec::with_capacity(self.cells.len());
        let mut i = 0;
        while i < self.cells.len() {
            match self.cells[i] {
                Cell::Ch(_, s) => {
                    // The chars of one style measured together, so a cluster is whole.
                    let mut run = String::new();
                    while let Some(Cell::Ch(c, t)) = self.cells.get(i)
                        && *t == s
                    {
                        run.push(*c);
                        i += 1;
                    }
                    let size = self.styles[usize::from(s)].size;
                    for g in run.graphemes(true) {
                        out.push(char_advance(g, size));
                        out.extend(std::iter::repeat_n(0.0, g.chars().count() - 1));
                    }
                }
                Cell::Pad(w, _) => {
                    out.push(w);
                    i += 1;
                }
                Cell::Emoji(..) => {
                    out.push(f32::from(emoji::INLINE));
                    i += 1;
                }
                Cell::Mark(..) | Cell::Break => {
                    out.push(0.0);
                    i += 1;
                }
            }
        }
        out
    }
}

thread_local! {
    /// The spoilers of the body being laid out that have been revealed (`Acts::revealed`): none when it is only measured, so
    /// every spoiler is hidden (its box is as wide either way, and a hidden one holds no link).
    static REVEALED: std::cell::RefCell<Rc<HashSet<u16>>> = std::cell::RefCell::new(Rc::default());
}

/// Whether spoiler `index` of the body being laid out has been revealed.
fn is_revealed(index: u16) -> bool {
    REVEALED.with(|r| r.borrow().contains(&index))
}

/// Runs `f` (a body's layout) with the spoilers `revealed` shown.
fn with_revealed<T>(revealed: Rc<HashSet<u16>>, f: impl FnOnce() -> T) -> T {
    let before = REVEALED.with(|r| std::mem::replace(&mut *r.borrow_mut(), revealed));
    let out = f();
    REVEALED.with(|r| *r.borrow_mut() = before);
    out
}

/// Adds `parts` to `flow` in `base` (inherited) style. Quotes are blocks and handled by the caller.
fn add_inline(flow: &mut Flow, parts: &[Body], base: Style) {
    for p in parts {
        match p {
            Body::Text(s) => {
                let st = flow.style(base);
                flow.text(s, st);
            }
            Body::Strong(c) => add_inline(
                flow,
                c,
                Style {
                    weight: font::WEIGHT_DISPLAY,
                    ..base
                },
            ),
            Body::Em(c) => add_inline(flow, c, base),
            Body::Strike(c) => add_inline(
                flow,
                c,
                Style {
                    strike: true,
                    ..base
                },
            ),
            Body::Code(s) => {
                let st = flow.style(Style {
                    size: base.size * CODE_SCALE,
                    code: true,
                    ..base
                });
                flow.cells.push(Cell::Pad(CODE_PAD, st));
                flow.text(s, st);
                flow.cells.push(Cell::Pad(CODE_PAD, st));
            }
            Body::Spoiler { index, children } => {
                // Revealed or not, the copy text keeps the markers: a copied spoiler pastes as one. Hidden until revealed
                // (Jonas, 2026-12-17): a hidden one's copy is the word, its chars only hold the box's room.
                let hidden = !is_revealed(*index);
                flow.marks("||", base);
                if hidden {
                    flow.marks(t("emoji.spoiler"), base);
                }
                add_inline(
                    flow,
                    children,
                    Style {
                        spoiler: Some((*index, hidden)),
                        // A hidden link is not a link: it takes no press and no tab stop until the spoiler is revealed.
                        link: if hidden { None } else { base.link },
                        ..base
                    },
                );
                flow.marks("||", base);
            }
            Body::Emoji(e) => match e.fallback {
                Some(why) => {
                    let st = flow.style(Style {
                        color: color::FG_3,
                        tip: Some(why),
                        ..base
                    });
                    flow.text(&e.shown, st);
                }
                None => {
                    // Its own style: the picture and the `:name:` after it are one run.
                    let st = flow.style(base);
                    flow.cells.push(Cell::Emoji(flow.emojis.len(), st));
                    flow.emojis.push(e.clone());
                    for c in format!(":{}:", e.shown).chars() {
                        flow.cells.push(Cell::Mark(c, st));
                    }
                }
            },
            Body::Link { href } => {
                // Past the index limit a link is plain text, never another link's number.
                let link = flow.next_link().filter(|_| !base.hidden());
                if link.is_some() {
                    flow.hrefs.push(href.clone().into());
                    flow.names.push(href.clone().into());
                }
                let st = flow.style(Style {
                    underline: link.is_some(),
                    link,
                    ..base
                });
                flow.text(href, st);
            }
            Body::Mention(pill) => {
                let (kind, fg, weight) = pill_look(pill);
                // A `<#id>` pill the reader may open is a link to its channel (a press area and a tab stop, as a link's);
                // past the index limit, or `#unknown`, it is a pill that opens nothing.
                // Inside a named link's text it stays part of that link (`hrefs` does not walk into the text).
                let link = if base.link.is_some() {
                    base.link
                } else if let Some(channel) = pill.channel {
                    flow.next_link()
                        .filter(|_| !base.hidden())
                        .inspect(|&link| {
                            flow.hrefs.push(links::channel_href(channel));
                            flow.names.push(channel_name(pill).into());
                            flow.channels.push((link, channel));
                        })
                } else if let Some(user) = links::person_pill(pill) {
                    // An `@person` pill of a member opens that person's profile card, as a channel pill opens its
                    // channel: a press area and a tab stop (not in a hidden spoiler, nor past the index limit).
                    flow.next_link()
                        .filter(|_| !base.hidden())
                        .inspect(|&link| {
                            flow.hrefs.push(links::person_href(user));
                            flow.names.push(person_name(pill).into());
                            flow.people.push((link, user));
                        })
                } else {
                    None
                };
                let st = flow.style(Style {
                    pill: Some(kind),
                    color: fg,
                    weight: weight.unwrap_or(base.weight),
                    link,
                    ..base
                });
                flow.cells.push(Cell::Pad(MENTION_PAD, st));
                flow.text(&pill.label, st);
                flow.cells.push(Cell::Pad(MENTION_PAD, st));
            }
            Body::NamedLink { href, text, host } => {
                let link = flow.next_link().filter(|_| !base.hidden());
                if link.is_some() {
                    flow.hrefs.push(href.clone().into());
                    flow.names.push(
                        tf(
                            "shell.message.namedLink",
                            &[("text", &speak_all(text)), ("host", host)],
                        )
                        .into(),
                    );
                }
                let st = Style {
                    underline: link.is_some(),
                    link,
                    ..base
                };
                add_inline(flow, text, st);
                // The real destination is always in view, whatever the text says.
                let host_st = flow.style(Style {
                    color: color::FG_3,
                    ..base
                });
                flow.text(&format!(" ({host})"), host_st);
            }
            // Until the block drawing lands these are drawn as their plain text, a line each.
            Body::Heading { children, .. } => {
                line_break(flow);
                add_inline(
                    flow,
                    children,
                    Style {
                        weight: font::WEIGHT_DISPLAY,
                        ..base
                    },
                );
                flow.cells.push(Cell::Break);
            }
            Body::List {
                ordered,
                start,
                items,
            } => add_list(flow, *ordered, *start, items, "", base),
            Body::Table { head, rows } => {
                for row in std::iter::once(head).chain(rows) {
                    line_break(flow);
                    for (k, cell) in row.iter().enumerate() {
                        if k > 0 {
                            let st = flow.style(base);
                            flow.text(" | ", st);
                        }
                        add_inline(flow, cell, base);
                    }
                }
                flow.cells.push(Cell::Break);
            }
            Body::Quote(_) | Body::CodeBlock { .. } => {}
        }
    }
}

/// Starts a new line unless the flow is empty or already at the start of one.
fn line_break(flow: &mut Flow) {
    if !matches!(flow.cells.last(), None | Some(Cell::Break)) {
        flow.cells.push(Cell::Break);
    }
}

fn add_list(
    flow: &mut Flow,
    ordered: bool,
    start: u32,
    items: &[super::markdown::BodyItem],
    indent: &str,
    base: Style,
) {
    for (k, item) in items.iter().enumerate() {
        line_break(flow);
        let marker = if ordered {
            format!("{indent}{}. ", u64::from(start) + k as u64)
        } else {
            format!("{indent}- ")
        };
        let st = flow.style(base);
        flow.text(&marker, st);
        add_inline(flow, &item.children, base);
        if let Some(Body::List {
            ordered,
            start,
            items,
        }) = item.nested.as_deref()
        {
            add_list(flow, *ordered, *start, items, "  ", base);
        }
    }
    flow.cells.push(Cell::Break);
}

/// What a screen reader says for an `@person` pill that opens a profile card: "{name}, open profile".
fn person_name(pill: &Pill) -> String {
    tf(
        "mention.person.a11y",
        &[("name", pill.label.strip_prefix('@').unwrap_or(&pill.label))],
    )
}

/// What a screen reader says for a pill: "channel {name}" for a `<#id>` pill that opens its channel, else its label
/// (`#unknown` for one that opens nothing).
fn channel_name(pill: &Pill) -> String {
    match pill.channel {
        Some(_) => tf(
            "channel.pill.a11y",
            &[("name", pill.label.strip_prefix('#').unwrap_or(&pill.label))],
        ),
        None => pill.label.clone(),
    }
}

/// `.d-mention`: mine is the mention fill and ink (600); a broadcast is outlined (700 when mine); anyone else is quiet.
fn pill_look(p: &Pill) -> (PillStyle, Hsla, Option<FontWeight>) {
    match (p.broadcast, p.me) {
        (false, false) => (PillStyle::Plain, color::FG, None),
        (false, true) => (PillStyle::Me, color::MENTION_INK, Some(font::WEIGHT_LABEL)),
        (true, false) => (PillStyle::Broadcast, color::FG, None),
        (true, true) => (
            PillStyle::BroadcastMe,
            color::FG,
            Some(font::WEIGHT_DISPLAY),
        ),
    }
}

/// The cells broken into lines of at most `avail` px, each cell `widths` wide (spaces hang at a line's end; a word wider
/// than a line breaks inside, between grapheme clusters): each line as the range of cell indices it holds. A break cell
/// belongs to no line.
fn break_lines(flow: &Flow, widths: &[f32], avail: f32) -> Vec<Range<usize>> {
    let eps = 0.01;
    let mut lines: Vec<Range<usize>> = Vec::new();
    // The current line: its cells are contiguous, so a range is enough.
    let mut cur = 0..0;
    let mut cur_w = 0.0f32;
    let is_space = |c: &Cell| matches!(c, Cell::Ch(' ', _));
    let take = |cur: &mut Range<usize>, to: Range<usize>| {
        if cur.start == cur.end {
            *cur = to;
        } else {
            cur.end = to.end;
        }
    };
    let mut i = 0;
    let cells = &flow.cells;
    while i < cells.len() {
        match cells[i] {
            Cell::Break => {
                lines.push(std::mem::replace(&mut cur, 0..0));
                cur_w = 0.0;
                i += 1;
            }
            c if is_space(&c) => {
                cur_w += widths[i];
                take(&mut cur, i..i + 1);
                i += 1;
            }
            _ => {
                let mut j = i;
                let mut w = 0.0;
                while j < cells.len() && !is_space(&cells[j]) && !matches!(cells[j], Cell::Break) {
                    w += widths[j];
                    j += 1;
                }
                if cur_w + w <= avail + eps {
                    take(&mut cur, i..j);
                    cur_w += w;
                } else {
                    if cur.start != cur.end {
                        lines.push(std::mem::replace(&mut cur, 0..0));
                        cur_w = 0.0;
                    }
                    if w <= avail + eps {
                        take(&mut cur, i..j);
                        cur_w = w;
                    } else {
                        // Longer than a line: fill each line to its edge.
                        for (k, cw) in widths.iter().copied().enumerate().take(j).skip(i) {
                            // A cluster's later chars take no room and never start a line.
                            if cw > 0.0 && cur_w + cw > avail + eps && cur.start != cur.end {
                                lines.push(std::mem::replace(&mut cur, 0..0));
                                cur_w = 0.0;
                            }
                            take(&mut cur, k..k + 1);
                            cur_w += cw;
                        }
                    }
                }
                i = j;
            }
        }
    }
    lines.push(cur);
    lines
}

/// The advance of a run of `text` at `size` px where its offsets are not shaped (`GlyphRun::advance`): the mono cell for
/// text the mono face covers, else the run's drawn width ([`text_advance`]) shared by its chars, so the run ends where its
/// glyphs do (a right-to-left run, whose boundaries keep the mono arithmetic).
fn run_advance(text: &str, size: f32) -> f32 {
    let chars = text.chars().count();
    if chars == 0 || text.chars().all(mono_covers) {
        return size * MONO_ADVANCE;
    }
    text_advance(text, size) / chars as f32
}

/// Where a line's glyphs go in the copy text: the runs to add to, the selection to fill, and the copy-text offset of each
/// of the line's cells (one more than the cells: the offset of its end).
struct LineMap<'a> {
    runs: &'a mut Vec<GlyphRun>,
    selected: Option<&'a (Range<usize>, Hsla)>,
    at: &'a [usize],
}

/// A selection's fill: a rectangle of `rect` in `color`.
fn fill_rect(rect: gpui::Bounds<gpui::Pixels>, color: Hsla) -> AnyElement {
    let fill = div()
        .absolute()
        .left(rect.origin.x)
        .top(rect.origin.y)
        .w(rect.size.width)
        .h(rect.size.height)
        .bg(color);
    // Automation builds name each fill of a keyed body (`message-fill-<key>-<n>`, in drawing order) for a test's bounds.
    #[cfg(feature = "automation")]
    let fill = match FILL_KEY.with(|k| {
        k.borrow_mut().as_mut().map(|(key, n)| {
            *n += 1;
            format!("message-fill-{key}-{}", *n - 1)
        })
    }) {
        Some(id) => gpui::InteractiveElement::debug_selector(fill, move || id),
        None => fill,
    };
    fill.into_any_element()
}

#[cfg(feature = "automation")]
thread_local! {
    /// The row whose body is being laid out ([`with_fill_key`]) and how many fills it has drawn.
    static FILL_KEY: std::cell::RefCell<Option<(String, usize)>> = const { std::cell::RefCell::new(None) };
}

/// Runs `f` (a body's layout) with its selection fills named after row `key` (automation builds).
#[cfg(feature = "automation")]
pub fn with_fill_key<T>(key: &str, f: impl FnOnce() -> T) -> T {
    let before = FILL_KEY.with(|k| k.borrow_mut().replace((key.to_owned(), 0)));
    let out = f();
    FILL_KEY.with(|k| *k.borrow_mut() = before);
    out
}

/// One line of cells (each `widths` wide, [`Flow::widths`]) as elements at (`x0`, `top`): glyph runs, code frames, pill
/// fills, underlines and strikes, and a link's press area when the body acts (`frags` counts the lines each link has been
/// drawn on so far). Each run starts where the one before it ends as drawn. With `map`, the line's glyphs are added to it
/// as runs (the spaces hung at its end too, as runs of no width) and the selection's part of each run is filled behind
/// its glyphs.
#[allow(clippy::too_many_arguments)]
fn draw_line(
    out: &mut Vec<AnyElement>,
    flow: &Flow,
    cells: &[Cell],
    widths: &[f32],
    x0: f32,
    top: f32,
    lh: f32,
    group: u64,
    acts: Option<&Acts>,
    frags: &mut std::collections::HashMap<(bool, u16), usize>,
    mut map: Option<LineMap<'_>>,
) {
    // Trailing spaces hang: nothing is drawn for them.
    let mut end = cells.len();
    while end > 0 && matches!(cells[end - 1], Cell::Ch(' ', _)) {
        end -= 1;
    }
    let hung = cells.len() - end;
    let cells = &cells[..end];
    let parent_baseline = top + chromium_baseline(Face::Mono, flow.size, lh);
    let mut x = x0;
    let style_of = |c: &Cell| match c {
        Cell::Ch(_, s) | Cell::Pad(_, s) | Cell::Mark(_, s) | Cell::Emoji(_, s) => Some(*s),
        Cell::Break => None,
    };
    // A hidden spoiler is one block over its cells on this line, whatever styles they hold, and its press area.
    let hidden_at = |c: &Cell| {
        style_of(c)
            .and_then(|s| flow.styles[usize::from(s)].spoiler)
            .filter(|(_, hidden)| *hidden)
            .map(|(index, _)| index)
    };
    let mut at = x0;
    let mut k = 0;
    while k < cells.len() {
        let Some(index) = hidden_at(&cells[k]) else {
            at += widths[k];
            k += 1;
            continue;
        };
        let from = at;
        while k < cells.len() && hidden_at(&cells[k]) == Some(index) {
            at += widths[k];
            k += 1;
        }
        out.push(spoiler_block(from, top, at - from, lh));
        if let Some(acts) = acts {
            let frag = frags.entry((true, index)).or_insert(0);
            out.push(acts.spoiler_hit(index, *frag, from, top, at - from, lh));
            *frag += 1;
        }
    }
    let mut i = 0;
    while i < cells.len() {
        let s = style_of(&cells[i]).unwrap_or(0);
        let mut j = i;
        while j < cells.len() && style_of(&cells[j]) == Some(s) {
            j += 1;
        }
        let st = flow.styles[usize::from(s)];
        let run = &cells[i..j];
        let width: f32 = widths[i..j].iter().sum();
        let pad_left: f32 = match run.first() {
            Some(Cell::Pad(w, _)) => *w,
            _ => 0.0,
        };
        let text: String = run
            .iter()
            .filter_map(|c| match c {
                Cell::Ch(ch, _) => Some(*ch),
                _ => None,
            })
            .collect();
        let sz = st.size;
        let (ascent, descent) = ascent_descent(Face::Mono, sz);
        // The span's box: the font's content area around the shared baseline.
        let shown_text = !st.hidden();
        if st.code && shown_text {
            out.push(frame(
                x,
                parent_baseline - ascent - 1.0,
                width,
                ascent + descent + 2.0,
            ));
        }
        if let Some(kind) = st.pill.filter(|_| shown_text) {
            out.push(pill_box(
                kind,
                x,
                parent_baseline - ascent,
                width,
                ascent + descent,
            ));
        }
        let own_lh = line_height(gpui::px(sz), 1.55);
        let shown = || line(text.clone(), px(sz), own_lh, st.color).weight(st.weight);
        if let Some(m) = map.as_mut().filter(|_| shown_text) {
            let len = text.chars().count();
            if len > 0 {
                let run = GlyphRun {
                    start: m.at[i],
                    len,
                    x: x + pad_left,
                    top,
                    height: lh,
                    advance: run_advance(&text, sz),
                    // Where the glyphs of the line drawn below are.
                    offsets: glyph_offsets(&shown()),
                    scroller: None,
                };
                if let Some((range, color)) = m.selected {
                    for rect in selection_rects(std::slice::from_ref(&run), range) {
                        out.push(fill_rect(rect, *color));
                    }
                }
                m.runs.push(run);
            }
        }
        if !text.is_empty() && shown_text {
            let own_top = parent_baseline - chromium_baseline(Face::Mono, sz, own_lh);
            out.push(shown().group(group).exact(x + pad_left, own_top));
        }
        if let Some(Cell::Emoji(k, _)) = run.iter().find(|c| matches!(c, Cell::Emoji(..)))
            && shown_text
            && let Some(e) = flow.emojis.get(*k)
        {
            let side = f32::from(emoji::INLINE);
            out.push(emoji_images::inline(
                e,
                x,
                top + (lh - side) / 2.0,
                side,
                acts.map(Acts::row_key),
            ));
        }
        if let (Some(why), true) = (st.tip, shown_text) {
            out.push(emoji_tip(why, x, top, width, lh));
        }
        if st.underline && shown_text {
            out.push(rule(
                x,
                // `text-underline-offset: 0.15em` from the baseline (MessageRow.css `.d-link`); 1px thick.
                (parent_baseline + UNDERLINE_OFFSET * sz).round(),
                width,
                color_of(st),
            ));
        }
        if st.strike && shown_text {
            out.push(rule(
                x,
                // Blink puts a line-through a third of the ascent above the baseline.
                (parent_baseline - ascent / 3.0).round(),
                width,
                color_of(st),
            ));
        }
        // Live bug T11: the link's press area over its part on this line, a line tall (a wrapped link has one a line).
        if let (Some(link), Some(acts)) = (st.link, acts) {
            let frag = frags.entry((false, link)).or_insert(0);
            out.push(acts.hit(
                usize::from(link),
                *frag,
                flow.href(link),
                flow.name(link),
                flow.channel(link),
                flow.person(link),
                x,
                top,
                width,
                lh,
            ));
            *frag += 1;
        }
        x += width;
        i = j;
    }
    if let (Some(m), true) = (map, hung > 0) {
        m.runs.push(GlyphRun {
            start: m.at[end],
            len: m.at[end + hung] - m.at[end],
            x,
            top,
            height: lh,
            advance: 0.0,
            offsets: None,
            scroller: None,
        });
    }
}

fn color_of(st: Style) -> Hsla {
    st.color
}

/// A hidden spoiler's block over `width` px of one line: `color::SURFACE_HI`, `radius::SM`, a pixel in from the line's edges so
/// the blocks of two lines do not touch.
fn spoiler_block(x: f32, top: f32, width: f32, lh: f32) -> AnyElement {
    div()
        .absolute()
        .left(px(x))
        .top(px(top + 1.0))
        .w(px(width))
        .h(px((lh - 2.0).max(1.0)))
        .rounded(radius::SM)
        .bg(color::SURFACE_HI)
        .into_any_element()
}

/// The tooltip of a custom emoji drawn as `:name:`, over its text: why it is not a picture.
fn emoji_tip(why: Fallback, x: f32, top: f32, width: f32, lh: f32) -> AnyElement {
    let label = t(match why {
        Fallback::Elsewhere => "emoji.fallback.elsewhere",
        Fallback::Removed => "emoji.fallback.removed",
    });
    div()
        .id(ElementId::NamedInteger(
            "emoji-tip".into(),
            u64::from(x.to_bits()) << 32 | u64::from(top.to_bits()),
        ))
        .debug_selector(|| "message-emoji-tip".to_owned())
        .absolute()
        .left(px(x))
        .top(px(top))
        .w(px(width))
        .h(px(lh))
        .tooltip(dilla_desktop_ui::components::tooltip::tooltip(label, &[]))
        .into_any_element()
}

fn rule(x: f32, top: f32, width: f32, c: Hsla) -> AnyElement {
    div()
        .absolute()
        .left(px(x.round()))
        .top(px(top))
        .w(px(width.round().max(1.0)))
        .h(len(1.))
        .bg(c)
        .into_any_element()
}

/// A span's box at its CSS place: the layout keeps the fractions and snaps the edges as Chromium paints them
/// (`round(x)` to `round(x + width)`, the vendored GPUI's edge snap), where rounding the width alone could move the
/// right edge a pixel off the web's.
fn frame(x: f32, top: f32, width: f32, height: f32) -> AnyElement {
    div()
        .absolute()
        .left(px(x))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .border_1()
        .border_color(color::HAIRLINE_2)
        .into_any_element()
}

fn pill_box(kind: PillStyle, x: f32, top: f32, width: f32, height: f32) -> AnyElement {
    // As [`frame`]: the edges snap where Chromium paints them.
    let base = div()
        .absolute()
        .left(px(x))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .rounded(radius::TAG);
    match kind {
        PillStyle::Plain => base.bg(color::SURFACE_HI),
        PillStyle::Me => base.bg(color::MENTION),
        // `background: transparent; box-shadow: inset 0 0 0 1px var(--mention)`.
        PillStyle::Broadcast | PillStyle::BroadcastMe => {
            base.border_1().border_color(color::MENTION)
        }
    }
    .into_any_element()
}

/// What drawing a body carries from block to block: how it acts (`None` for a body only measured), and the number the
/// next link and the next code card take in the body, in reading order.
struct Draw<'a> {
    acts: Option<&'a Acts>,
    links: usize,
    cards: usize,
    /// The number the next table takes (its scroll box's id and focus stop).
    tables: usize,
    /// The number the next heading's node takes.
    headings: usize,
    /// The copy text so far and its length in chars, and where its glyphs are drawn.
    text: String,
    chars: usize,
    runs: Vec<GlyphRun>,
    /// The chars to fill behind their glyphs, and the fill.
    selected: Option<(Range<usize>, Hsla)>,
    /// Whether the text drawn is added to the copy text (a table's cells are too).
    mapping: bool,
}

impl<'a> Draw<'a> {
    fn new(acts: Option<&'a Acts>) -> Self {
        Self {
            acts,
            links: 0,
            cards: 0,
            tables: 0,
            headings: 0,
            text: String::new(),
            chars: 0,
            runs: Vec::new(),
            selected: None,
            mapping: true,
        }
    }

    /// Ends the line the copy text is on, unless it is empty or already at the start of one: blocks are separated by one
    /// `\n`.
    fn sep(&mut self) {
        if self.mapping && !self.text.is_empty() && !self.text.ends_with('\n') {
            self.push_text("\n");
        }
    }

    fn push_text(&mut self, s: &str) {
        if self.mapping {
            self.text.push_str(s);
            self.chars += s.chars().count();
        }
    }
}

/// The inline run's lines at `top`: elements pushed, the height answered. The run's text is added to the copy text where it
/// ends: the caller separates it from the block before.
fn layout_inline(
    out: &mut Vec<AnyElement>,
    flow: &Flow,
    x: f32,
    top: f32,
    avail: f32,
    d: &mut Draw<'_>,
) -> f32 {
    let lh = flow.lh;
    let widths = flow.widths();
    let lines = break_lines(flow, &widths, avail);
    // The inline run's lines are one wrapped text: its spans share a group in the automation build's text report.
    let group = dilla_desktop_ui::text::next_group();
    let mut frags = std::collections::HashMap::new();
    let at = flow.offsets(d.chars);
    for (n, l) in lines.iter().enumerate() {
        let map = d.mapping.then(|| LineMap {
            runs: &mut d.runs,
            selected: d.selected.as_ref(),
            at: &at[l.start..=l.end],
        });
        draw_line(
            out,
            flow,
            &flow.cells[l.clone()],
            &widths[l.clone()],
            x,
            top + n as f32 * lh,
            lh,
            group,
            d.acts,
            &mut frags,
            map,
        );
    }
    if d.mapping {
        let text = flow.plain();
        d.push_text(&text);
    }
    d.links += flow.hrefs.len();
    lines.len() as f32 * lh
}

/// A run's items (inline parts and quotes) as a stack.
fn layout_run(
    out: &mut Vec<AnyElement>,
    parts: &[Body],
    top: f32,
    avail: f32,
    fg: Hsla,
    d: &mut Draw<'_>,
) -> f32 {
    let mut y = top;
    let mut after_block = false;
    let mut flow = Flow::new(d.links);
    let base = Style::base(fg);
    let flush = |out: &mut Vec<AnyElement>, flow: &mut Flow, y: &mut f32, d: &mut Draw<'_>| {
        if !flow.cells.is_empty() {
            d.sep();
            *y += layout_inline(out, flow, 0.0, *y, avail, d);
            *flow = Flow::new(d.links);
        }
    };
    for p in parts {
        if let Body::Quote(children) = p {
            flush(out, &mut flow, &mut y, d);
            let mut qflow = Flow::new(d.links);
            add_inline(&mut qflow, children, Style::base(color::FG_2));
            let qavail = (avail - QUOTE_INDENT).max(1.0);
            d.sep();
            let h = layout_inline(out, &qflow, QUOTE_INDENT, y + QUOTE_MARGIN, qavail, d);
            flow.first_link = d.links;
            out.push(
                div()
                    .absolute()
                    .left(len(0.))
                    .top(px((y + QUOTE_MARGIN).round()))
                    .w(len(2.))
                    .h(px(h))
                    .bg(color::FG_2)
                    .into_any_element(),
            );
            y += h + 2.0 * QUOTE_MARGIN;
        } else if matches!(
            p,
            Body::Heading { .. } | Body::List { .. } | Body::Table { .. }
        ) {
            flush(out, &mut flow, &mut y, d);
            if y > top {
                y += BLOCK_GAP;
            }
            y += match p {
                Body::Heading { level, children } => {
                    layout_heading(out, *level, children, y, avail, fg, d)
                }
                Body::List {
                    ordered,
                    start,
                    items,
                } => layout_list(out, *ordered, *start, items, 0, 0.0, y, avail, fg, d),
                Body::Table { head, rows } => layout_table(out, head, rows, y, avail, fg, d),
                _ => 0.0,
            };
            after_block = true;
        } else {
            if after_block {
                after_block = false;
                // The block ended its own line: a newline right after it is not a blank line, and the text takes a gap.
                if let Body::Text(s) = p {
                    let rest = s.strip_prefix('\n').unwrap_or(s);
                    if rest.is_empty() {
                        continue;
                    }
                    y += BLOCK_GAP;
                    add_inline(&mut flow, &[Body::Text(rest.to_owned())], base);
                    continue;
                }
                y += BLOCK_GAP;
            }
            add_inline(&mut flow, std::slice::from_ref(p), base);
        }
    }
    flush(out, &mut flow, &mut y, d);
    y - top
}

/// A heading's text size: the text scale's three steps above the body.
fn heading_size(level: u8) -> f32 {
    f32::from(match level {
        0 | 1 => text::TITLE,
        2 => text::LG,
        _ => text::MD,
    })
}

/// A heading: its own lines, in display weight at its level's size. Its height.
fn layout_heading(
    out: &mut Vec<AnyElement>,
    level: u8,
    children: &[Body],
    top: f32,
    avail: f32,
    fg: Hsla,
    d: &mut Draw<'_>,
) -> f32 {
    let size = heading_size(level);
    let mut flow = Flow::sized(d.links, size, line_height(px(size), 1.3));
    let base = Style {
        weight: font::WEIGHT_DISPLAY,
        size,
        ..Style::base(fg)
    };
    add_inline(&mut flow, children, base);
    d.sep();
    let height = layout_inline(out, &flow, 0.0, top, avail, d);
    if let Some(acts) = d.acts {
        // The heading is a node a reader can jump to, at its level.
        out.push(acts.heading(
            d.headings,
            level.clamp(1, 3),
            speak_all(children),
            top,
            avail,
            height,
        ));
        d.headings += 1;
    }
    height
}

/// A list at `x`, `level` lists deep: each item's marker (a bullet, or its number) in a gutter, its text hanging beside it,
/// and a nested list one gutter further in. Its height. The copy text has each item on its line, two spaces a level
/// before its marker.
#[allow(clippy::too_many_arguments)]
fn layout_list(
    out: &mut Vec<AnyElement>,
    ordered: bool,
    start: u32,
    items: &[super::markdown::BodyItem],
    level: usize,
    x: f32,
    top: f32,
    avail: f32,
    fg: Hsla,
    d: &mut Draw<'_>,
) -> f32 {
    let lh = body_line();
    let markers: Vec<String> = (0..items.len())
        .map(|k| {
            if ordered {
                format!("{}.", u64::from(start) + k as u64)
            } else {
                "\u{2022}".to_owned()
            }
        })
        .collect();
    let wide = markers.iter().map(|m| m.chars().count()).max().unwrap_or(1);
    let gutter = (wide as f32 + 1.0) * body_size() * MONO_ADVANCE;
    let inner = (avail - gutter).max(1.0);
    let mut y = top;
    for (item, marker) in items.iter().zip(markers) {
        if d.mapping {
            d.sep();
            // The indent is the text of the gutter before the marker: it takes no room, then the marker and its space.
            let indent = level * 2;
            let marker_chars = marker.chars().count();
            let shown = format!("{}{marker} ", " ".repeat(indent));
            let start_at = d.chars;
            d.push_text(&shown);
            let adv = body_size() * MONO_ADVANCE;
            let run = GlyphRun {
                start: start_at + indent,
                len: marker_chars + 1,
                x,
                top: y,
                height: lh,
                advance: adv,
                // The marker as drawn below, and its space.
                offsets: glyph_offsets(&line(
                    format!("{marker} "),
                    px(body_size()),
                    lh,
                    color::FG_2,
                )),
                scroller: None,
            };
            if indent > 0 {
                d.runs.push(GlyphRun {
                    start: start_at,
                    len: indent,
                    advance: 0.0,
                    offsets: None,
                    ..run.clone()
                });
            }
            if let Some((range, c)) = &d.selected {
                for rect in selection_rects(std::slice::from_ref(&run), range) {
                    out.push(fill_rect(rect, *c));
                }
            }
            d.runs.push(run);
        }
        out.push(line(marker, px(body_size()), lh, color::FG_2).exact(x, y));
        let mut flow = Flow::new(d.links);
        add_inline(&mut flow, &item.children, Style::base(fg));
        y += layout_inline(out, &flow, x + gutter, y, inner, d);
        if let Some(Body::List {
            ordered,
            start,
            items,
        }) = item.nested.as_deref()
        {
            y += layout_list(
                out,
                *ordered,
                *start,
                items,
                level + 1,
                x + gutter,
                y,
                inner,
                fg,
                d,
            );
        }
    }
    y - top
}

/// A table's cell padding (its rules are 1px).
const CELL_PAD_X: f32 = 8.0;
const CELL_PAD_Y: f32 = 4.0;

/// A table's size: each column as wide as its widest cell, one line a row, and the box it is shown in.
struct TableBox {
    /// The width of each column, its left rule and padding included.
    cols: Vec<f32>,
    /// The table's whole width and height.
    width: f32,
    height: f32,
    /// The pitch of a row.
    row: f32,
    /// The box's width: the table's, or the column's when the table is wider (it scrolls inside).
    view: f32,
}

/// A cell as a flow numbered from `first_link`.
fn cell_flow(cell: &[Body], first_link: usize, base: Style) -> Flow {
    let mut flow = Flow::new(first_link);
    add_inline(&mut flow, cell, base);
    flow
}

fn table_box(head: &[Vec<Body>], rows: &[Vec<Vec<Body>>], avail: f32) -> TableBox {
    let base = Style::base(color::FG_BODY);
    let cols: Vec<f32> = (0..head.len())
        .map(|k| {
            std::iter::once(&head[k])
                .chain(rows.iter().filter_map(|r| r.get(k)))
                .map(|cell| {
                    let flow = cell_flow(cell, 0, base);
                    flow.widths().iter().sum::<f32>()
                })
                .fold(0.0, f32::max)
                + 2.0 * CELL_PAD_X
                + 1.0
        })
        .collect();
    let row = body_line() + 2.0 * CELL_PAD_Y + 1.0;
    let width = cols.iter().sum::<f32>() + 1.0;
    TableBox {
        view: width.min(avail),
        width,
        height: (rows.len() + 1) as f32 * row + 1.0,
        row,
        cols,
    }
}

/// A table in a box as wide as the column at most: a wider table scrolls sideways inside it. Its height.
fn layout_table(
    out: &mut Vec<AnyElement>,
    head: &[Vec<Body>],
    rows: &[Vec<Vec<Body>>],
    top: f32,
    avail: f32,
    fg: Hsla,
    d: &mut Draw<'_>,
) -> f32 {
    let b = table_box(head, rows, avail);
    let k = d.tables;
    if let Some(acts) = d.acts {
        acts.in_table(Some(k));
    }
    let mut kids: Vec<AnyElement> = Vec::new();
    // The table's text is its cells, a tab between the cells of a row and a line a row. Its runs are laid in the table's
    // content (where the selection fill goes, so it scrolls and clips with the cells) and then moved to the body: the
    // table box's top, and the scroller they sit in.
    let box_top = top.round();
    d.sep();
    let fill = |x: f32, y: f32, w: f32, h: f32, c: Hsla| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .bg(c)
            .into_any_element()
    };
    kids.push(fill(0.0, 0.0, b.width, b.row, color::BG_3));
    for r in 0..=rows.len() + 1 {
        kids.push(fill(0.0, r as f32 * b.row, b.width, 1.0, color::HAIRLINE_2));
    }
    // The column rules: the left edge, then the right edge of each column.
    kids.push(fill(0.0, 0.0, 1.0, b.height, color::HAIRLINE_2));
    let mut edge = 0.0;
    for w in &b.cols {
        edge += w;
        kids.push(fill(edge, 0.0, 1.0, b.height, color::HAIRLINE_2));
    }
    for (r, row) in std::iter::once(head)
        .chain(rows.iter().map(Vec::as_slice))
        .enumerate()
    {
        let base = Style {
            weight: if r == 0 {
                font::WEIGHT_DISPLAY
            } else {
                font::WEIGHT_BODY
            },
            ..Style::base(fg)
        };
        let y = r as f32 * b.row + 1.0 + CELL_PAD_Y;
        let mut left = 0.0;
        if r > 0 {
            d.sep();
        }
        for (c, w) in b.cols.iter().enumerate() {
            if c > 0 {
                d.push_text("\t");
            }
            if let Some(cell) = row.get(c) {
                let flow = cell_flow(cell, d.links, base);
                let first = d.runs.len();
                layout_inline(
                    &mut kids,
                    &flow,
                    left + 1.0 + CELL_PAD_X,
                    y,
                    f32::MAX / 4.0,
                    d,
                );
                for run in &mut d.runs[first..] {
                    run.scroller = Some(k);
                    run.top += box_top;
                }
            }
            left += w;
        }
    }
    if let Some(acts) = d.acts {
        acts.in_table(None);
    }
    let content = div()
        .relative()
        .flex_none()
        .w(px(b.width))
        .h(px(b.height))
        .children(kids);
    let boxed = div()
        .absolute()
        .left(len(0.))
        .top(px(box_top))
        .w(px(b.view))
        .h(px(b.height));
    d.tables += 1;
    let scrolls = b.width > avail;
    out.push(match d.acts {
        Some(acts) if scrolls => {
            let heads: Vec<String> = head.iter().map(|c| speak_all(c)).collect();
            acts.table_box(k, boxed, heads.join(", "), content)
        }
        _ if scrolls => boxed.overflow_x_hidden().child(content).into_any_element(),
        _ => boxed.child(content).into_any_element(),
    });
    if !scrolls {
        return b.height;
    }
    // A table wider than the column has a horizontal scrollbar under it (Jonas 2026-12-07).
    let bar_top = box_top + b.height + links::TABLE_BAR_GAP;
    out.push(match d.acts {
        Some(acts) => acts.table_bar(k, bar_top, b.view, b.width),
        None => links::bar(bar_top, b.view, b.width, 0.0, None).into_any_element(),
    });
    b.height + links::TABLE_BAR_GAP + links::TABLE_BAR
}

/// The body as a screen reader reads it: the text with each mention as its pill's label (`@name`), code as written, a
/// heading with its level, a list with its item count, a table cell with its column header, and a named link as its text
/// and host.
pub fn spoken(parts: &[Body]) -> String {
    spoken_revealed(parts, Rc::default())
}

/// [`spoken`] of a row whose spoilers `revealed` are shown: speech follows what is drawn, so a revealed spoiler is read as
/// its text and a hidden one as the word "spoiler".
pub fn spoken_revealed(parts: &[Body], revealed: Rc<HashSet<u16>>) -> String {
    with_revealed(revealed, || speak_all(parts))
}

fn speak_all(parts: &[Body]) -> String {
    let mut out = String::new();
    let mut after_block = false;
    speak(parts, &mut out, &mut after_block);
    out
}

fn speak(parts: &[Body], out: &mut String, after_block: &mut bool) {
    // A block is its own line: a newline before it, and one before whatever follows (unless the text has its own).
    fn lead(out: &mut String, after_block: &mut bool, own_line: bool) {
        if (*after_block || own_line) && !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        *after_block = false;
    }
    for p in parts {
        match p {
            Body::Text(s) => {
                if *after_block && s.starts_with('\n') {
                    *after_block = false;
                } else {
                    lead(out, after_block, false);
                }
                out.push_str(s);
            }
            Body::Code(s) | Body::CodeBlock { text: s, .. } => {
                lead(out, after_block, false);
                out.push_str(s);
            }
            Body::Link { href } => {
                lead(out, after_block, false);
                out.push_str(href);
            }
            Body::Mention(pill) => {
                lead(out, after_block, false);
                out.push_str(&channel_name(pill));
            }
            Body::Emoji(e) => {
                lead(out, after_block, false);
                out.push_str(&e.spoken());
            }
            // Speech follows what is drawn: a revealed spoiler is read as its text, a hidden one as one word.
            Body::Spoiler { index, children } if is_revealed(*index) => {
                speak(children, out, after_block);
            }
            Body::Spoiler { .. } => {
                lead(out, after_block, false);
                out.push_str(t("emoji.spoiler"));
            }
            Body::Strong(c) | Body::Em(c) | Body::Strike(c) | Body::Quote(c) => {
                speak(c, out, after_block);
            }
            Body::NamedLink { text, host, .. } => {
                lead(out, after_block, false);
                out.push_str(&tf(
                    "shell.message.namedLink",
                    &[("text", &speak_all(text)), ("host", host)],
                ));
            }
            Body::Heading { level, children } => {
                lead(out, after_block, true);
                out.push_str(&tf(
                    "shell.message.heading",
                    &[("level", &level.to_string())],
                ));
                out.push_str(": ");
                out.push_str(&speak_all(children));
                *after_block = true;
            }
            Body::List { .. } => {
                lead(out, after_block, true);
                out.push_str(&spoken_list(p));
                *after_block = true;
            }
            Body::Table { head, rows } => {
                lead(out, after_block, true);
                let heads: Vec<String> = head.iter().map(|c| speak_all(c)).collect();
                out.push_str(&heads.join(", "));
                for row in rows {
                    let cells: Vec<String> = row
                        .iter()
                        .enumerate()
                        .map(|(k, c)| {
                            tf(
                                "shell.message.cell",
                                &[
                                    ("header", heads.get(k).map_or("", String::as_str)),
                                    ("text", &speak_all(c)),
                                ],
                            )
                        })
                        .collect();
                    out.push_str("; ");
                    out.push_str(&cells.join(", "));
                }
                *after_block = true;
            }
        }
    }
}

/// A list's reading: "list, 3 items: a; b; c", a nested list after its item's text.
fn spoken_list(list: &Body) -> String {
    let Body::List { items, .. } = list else {
        return String::new();
    };
    let head = if items.len() == 1 {
        t("shell.message.list.one").to_owned()
    } else {
        tf("shell.message.list.n", &[("n", &items.len().to_string())])
    };
    let items: Vec<String> = items
        .iter()
        .map(|item| {
            let mut s = speak_all(&item.children);
            if let Some(nested) = item.nested.as_deref() {
                s.push(' ');
                s.push_str(&spoken_list(nested));
            }
            s
        })
        .collect();
    format!("{head}: {}", items.join("; "))
}

/// The card's outer width in a body `body_w` wide: the whole body, up to `max-width: 40rem` of content plus the 1px frame on
/// each side (CodeBlock.css sets no `box-sizing`, so the 640px is the content box).
pub(crate) fn card_width(body_w: f32) -> f32 {
    body_w.min(CARD_MAX + 2.0)
}

/// `.d-code-block__head`'s right padding, 0.375rem: the Copy button's inset from the head's right (inner) edge.
pub(crate) const COPY_RIGHT: f32 = 6.0;

fn code_height(lines: usize) -> f32 {
    let body = (lines as f32 * CARD_LINE).min(CARD_BODY_MAX) + 2.0 * CARD_BODY_PAD;
    // The 1px frame, the head (its 1px rule inside it), then the body.
    2.0 + CARD_HEAD + body
}

/// A fenced code card at (`x`, `top`) (README §6.4): the language, the line count, Copy, and the numbered, highlighted
/// lines. When the body acts, Copy copies `code` and says "Copied" for a moment (card `card` of the body).
///
/// With `map` (the body's drawing state and the card's `top` in the body), the card's lines are added to the copy text, one
/// run a token (a whitespace token too), and the selection is filled behind them. The head and the gutter are not text.
#[allow(clippy::too_many_arguments)]
fn code_card(
    lang: Option<&str>,
    code: &str,
    width: f32,
    card: usize,
    acts: Option<&Acts>,
    cx: Option<&gpui::App>,
    mut map: Option<(&mut Draw<'_>, f32)>,
) -> (AnyElement, f32) {
    let rows = highlight_cached(lang, code);
    let height = code_height(rows.len());
    let inner = width - 2.0;
    let mut kids: Vec<AnyElement> = Vec::new();
    // The head: language, count, Copy.
    let lang_text = lang.unwrap_or("text").to_uppercase();
    let micro = text::MICRO;
    let micro_lh = line_height(micro, 1.5);
    let head_text_top = (CARD_HEAD_CONTENT - micro_lh) / 2.0;
    let tracking = crate::screens::LABEL_TRACKING_WIDE;
    let lang_w = lang_text.chars().count() as f32 * f32::from(micro) * (MONO_ADVANCE + tracking);
    kids.push(
        line(lang_text, micro, micro_lh, color::ACCENT_2)
            .weight(font::WEIGHT_LABEL)
            .tracking(tracking)
            .exact(12.0, head_text_top),
    );
    let n = rows.len();
    let count = if n == 1 {
        tf("shell.code.line", &[("n", "1")])
    } else {
        tf("shell.code.lines", &[("n", &n.to_string())])
    };
    kids.push(
        line(count, micro, micro_lh, color::FG_FAINT).exact(12.0 + lang_w + 8.0, head_text_top),
    );
    let meta = text::META;
    let meta_lh = line_height(meta, 1.5);
    // CodeBlock.tsx: "Copied" with a check for `COPIED_MS` after a copy.
    let copied = acts.zip(cx).is_some_and(|(a, cx)| a.copied(card, cx));
    let (copy, glyph) = if copied {
        (t("shell.code.copied"), dilla_desktop_ui::IconName::Check)
    } else {
        (t("shell.code.copy"), dilla_desktop_ui::IconName::Copy)
    };
    let copy_w = copy.chars().count() as f32 * f32::from(meta) * MONO_ADVANCE;
    // 22px high, 0 8px padding, a 12px icon and 5px between it and the label; `COPY_RIGHT` from the head's right edge
    // (anchored by its right, so rounding its width never moves its edge off the web's).
    let btn_w = 8.0 + 12.0 + 5.0 + copy_w + 8.0;
    let button = div()
        .absolute()
        .right(len(COPY_RIGHT))
        .top(px((CARD_HEAD_CONTENT - 22.0) / 2.0))
        .w(px(btn_w.round()))
        .h(len(22.))
        .rounded(radius::ROW)
        .flex()
        .items_center()
        .gap(len(5.))
        .px(len(8.))
        .child(
            dilla_desktop_ui::Icon::new(glyph)
                .size(len(12.))
                .color(color::FG_STRONG),
        )
        .child(line(copy, meta, meta_lh, color::FG_STRONG));
    kids.push(match acts {
        Some(acts) => acts.copy_button(button, card, copy, code),
        None => button.into_any_element(),
    });
    kids.push(
        div()
            .absolute()
            .left(len(0.))
            .top(px(CARD_HEAD_CONTENT))
            .w(px(inner))
            .h(len(1.))
            .bg(color::HAIRLINE)
            .into_any_element(),
    );
    // The body: numbered lines at 19px, tokens coloured.
    let ui = text::UI;
    let ui_adv = f32::from(ui) * MONO_ADVANCE;
    let ui_lh = CARD_LINE;
    let visible = rows
        .len()
        .min((CARD_BODY_MAX / CARD_LINE).floor() as usize + 1);
    let body_top = CARD_HEAD + CARD_BODY_PAD;
    if let Some((d, _)) = map.as_mut() {
        d.sep();
        for (r, toks) in rows.iter().enumerate() {
            if r > 0 {
                d.push_text("\n");
            }
            for tok in toks {
                d.push_text(&tok.text);
            }
        }
    }
    // The copy-text offset of the line being drawn's first char: the text was added above, so count back from its end.
    let mut at = map.as_ref().map_or(0, |(d, _)| d.chars - code_chars(&rows));
    // Where the last drawn line ends: the rows past the card's height are text with no room, mapped there (R29).
    let mut last_end = (CARD_GUTTER, body_top);
    for (r, toks) in rows.iter().enumerate() {
        if r >= visible {
            break;
        }
        let top = body_top + r as f32 * CARD_LINE;
        let no = (r + 1).to_string();
        let no_w = no.chars().count() as f32 * ui_adv;
        kids.push(line(no, ui, ui_lh, color::CODE_LINE_NO).exact(CARD_GUTTER - 12.0 - no_w, top));
        let mut x = CARD_GUTTER;
        for tok in toks {
            let (c, weight) = token_color(tok.kind);
            let n = tok.text.chars().count();
            let w = n as f32 * ui_adv;
            if let (Some((d, at_y)), true) = (map.as_mut(), n > 0) {
                // The card's 1px frame is outside its children's origin.
                let run = GlyphRun {
                    start: at,
                    len: n,
                    x: 1.0 + x,
                    top: *at_y + 1.0 + top,
                    height: ui_lh,
                    advance: ui_adv,
                    offsets: glyph_offsets(&line(tok.text.clone(), ui, ui_lh, c).weight(weight)),
                    scroller: None,
                };
                if let Some((range, fill)) = &d.selected {
                    for rect in selection_rects(std::slice::from_ref(&run), range) {
                        kids.push(fill_rect(
                            gpui::Bounds {
                                origin: gpui::point(
                                    rect.origin.x - gpui::Pixels::from(1.0_f32),
                                    rect.origin.y - px(*at_y + 1.0),
                                ),
                                size: rect.size,
                            },
                            *fill,
                        ));
                    }
                }
                d.runs.push(run);
            }
            at += n;
            if tok.kind != TokenKind::Text || !tok.text.trim().is_empty() {
                kids.push(
                    line(tok.text.clone(), ui, ui_lh, c)
                        .weight(weight)
                        .exact(x, top),
                );
            }
            x += w;
        }
        last_end = (x, top);
        // The line ends with a `\n` in the copy text.
        at += 1;
        let _ = CARD_RIGHT;
    }
    if let Some((d, at_y)) = map.as_mut() {
        for toks in rows.iter().skip(visible) {
            let n: usize = toks.iter().map(|t| t.text.chars().count()).sum();
            if n > 0 {
                d.runs.push(GlyphRun {
                    start: at,
                    len: n,
                    x: 1.0 + last_end.0,
                    top: *at_y + 1.0 + last_end.1,
                    height: ui_lh,
                    advance: 0.0,
                    offsets: None,
                    scroller: None,
                });
            }
            at += n + 1;
        }
    }
    let card = div()
        .absolute()
        .left(len(0.))
        .top(len(0.))
        .w(px(width))
        .h(px(height))
        .border_1()
        .border_color(color::HAIRLINE_2)
        .rounded(radius::LG)
        .bg(color::BG_2)
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .left(len(0.))
                .top(len(0.))
                .w(px(inner))
                .h(px(CARD_HEAD_CONTENT))
                .bg(color::BG_3),
        )
        .children(kids)
        // Seasonal effects: the card's top edge is a ledge (its clip is its own overflow box).
        .child(dilla_desktop_ui::ledge::ledge(
            dilla_desktop_ui::ledge::LedgeKind::CodeBlock,
            dilla_desktop_ui::ledge::LedgeShape::Rounded(radius::LG),
            px(CARD_LEDGE_ROOM),
            0,
        ))
        .into_any_element();
    (card, height)
}

/// The chars of the code's lines as the copy text joins them.
fn code_chars(rows: &[Vec<super::highlight::Token>]) -> usize {
    let text: usize = rows
        .iter()
        .flat_map(|toks| toks.iter().map(|t| t.text.chars().count()))
        .sum();
    text + rows.len().saturating_sub(1)
}

fn token_color(kind: TokenKind) -> (Hsla, FontWeight) {
    let c = match kind {
        TokenKind::Key => color::ACCENT_2,
        TokenKind::Str => color::OK_TEXT,
        TokenKind::Num => color::WARN,
        TokenKind::Com => color::CODE_COMMENT,
        TokenKind::Bool => color::CODE_BOOL,
        TokenKind::Kw => color::CODE_KEYWORD,
        TokenKind::Punct => color::FG_2,
        TokenKind::Text => color::FG_BODY,
        TokenKind::Add => color::OK_TEXT,
        TokenKind::Del => color::DANGER,
    };
    (c, font::WEIGHT_BODY)
}

/// What the height memo holds: heights by the parts and the width (the keys are bounded by the parts' debug text, so the
/// body limit is the web's 4000 characters of body times the markup around them).
fn heights() -> &'static Shared<f32> {
    static HEIGHTS: OnceLock<Shared<f32>> = OnceLock::new();
    HEIGHTS.get_or_init(|| Shared::new(Lru::new(2000, 2_000_000, 40_000)))
}

/// Forgets every remembered height (its keys hold the parts' text; `super::forget_memos`).
pub fn forget_cached() {
    heights().clear();
}

/// [`layout`]'s height, remembered by (parts, width): a draw of a body already laid out in this width costs one lookup.
///
/// The density is not part of the key (Task 19b): a body's height never depends on it. MessageRow.css gives the body its
/// own `line-height: 1.55` and CodeBlock.css its card fixed lengths, so no part of a body takes the root's
/// `--line-height`; what the density moves in a row (its head line) is added outside the memo, in `timeline::row_height`.
/// `tests::a_body_is_as_tall_at_every_density` holds the memo to that.
pub fn height_cached(parts: &[Body], width: f32) -> f32 {
    let mut key = format!("{:x}|", width.to_bits());
    content_key(parts, &mut key);
    *heights().memo(&key, || layout(parts, width, color::FG_BODY).height)
}

/// The memo's key for `parts`: their whole structure and every text in it, each text length-prefixed so no two different
/// bodies share a key. It is built from the content itself, never from `Body`'s Debug (which R21 reduces to shape and
/// lengths); it stays in memory and is never logged.
fn content_key(parts: &[Body], out: &mut String) {
    use std::fmt::Write as _;
    let text = |tag: char, s: &str, out: &mut String| {
        let _ = write!(out, "{tag}{}:{s}", s.len());
    };
    for p in parts {
        match p {
            Body::Text(t) => text('t', t, out),
            Body::Mention(pill) => {
                text('m', &pill.label, out);
                let _ = write!(out, "{}{}", u8::from(pill.me), u8::from(pill.broadcast));
                text('u', pill.user.as_deref().unwrap_or(""), out);
                let _ = write!(out, "c{:?}", pill.channel.map(|c| c.0));
            }
            Body::Emoji(e) => {
                text('j', &e.shown, out);
                let _ = write!(out, "{:?}", e.fallback);
            }
            Body::Spoiler { index, children } => {
                let _ = write!(out, "X{index}:{}(", children.len());
                content_key(children, out);
                out.push(')');
            }
            Body::Strong(c) | Body::Em(c) | Body::Strike(c) | Body::Quote(c) => {
                let tag = match p {
                    Body::Strong(_) => 'S',
                    Body::Em(_) => 'E',
                    Body::Strike(_) => 'K',
                    _ => 'Q',
                };
                let _ = write!(out, "{tag}{}(", c.len());
                content_key(c, out);
                out.push(')');
            }
            Body::Code(t) => text('c', t, out),
            Body::CodeBlock { text: t, lang } => {
                text('b', t, out);
                text('l', lang.as_deref().unwrap_or(""), out);
            }
            Body::Link { href } => text('h', href, out),
            Body::Heading { level, children } => {
                let _ = write!(out, "H{level}{}(", children.len());
                content_key(children, out);
                out.push(')');
            }
            Body::List {
                ordered,
                start,
                items,
            } => {
                let _ = write!(out, "L{}{start}:{}(", u8::from(*ordered), items.len());
                for item in items {
                    let _ = write!(out, "i{}(", item.children.len());
                    content_key(&item.children, out);
                    out.push(')');
                    content_key(
                        item.nested.as_deref().map_or(&[], std::slice::from_ref),
                        out,
                    );
                }
                out.push(')');
            }
            Body::Table { head, rows } => {
                let _ = write!(out, "T{}:{}(", head.len(), rows.len());
                for cell in head.iter().chain(rows.iter().flatten()) {
                    let _ = write!(out, "c{}(", cell.len());
                    content_key(cell, out);
                    out.push(')');
                }
                out.push(')');
            }
            Body::NamedLink {
                href,
                text: t,
                host,
            } => {
                text('n', href, out);
                text('o', host, out);
                let _ = write!(out, "{}(", t.len());
                content_key(t, out);
                out.push(')');
            }
        }
    }
}

/// The body `parts` laid out in `width` px, in the colour `fg` (drawn only: its links and Copy do nothing).
pub fn layout(parts: &[Body], width: f32, fg: Hsla) -> Laid {
    layout_from(parts, width, fg, 0.0)
}

/// [`layout`] with the first line `y0` px below the box's top: the box sits on a whole pixel and the body's own position
/// has a fraction, which the lines keep (they are placed at the CSS position, not rounded with the box).
pub fn layout_from(parts: &[Body], width: f32, fg: Hsla, y0: f32) -> Laid {
    layout_entering(parts, width, fg, y0, None, None)
}

/// [`layout_from`] with the code cards `entered` ago (`d-up` over `--duration-slow`, CodeBlock.css:2, from the row's mount;
/// `None` draws them as they are), its links and code cards' Copy acting through `acts` (live bug T11; `None`: drawn
/// only).
pub fn layout_entering(
    parts: &[Body],
    width: f32,
    fg: Hsla,
    y0: f32,
    entered: Option<std::time::Duration>,
    acts: Option<(&Acts, &gpui::App)>,
) -> Laid {
    layout_selecting(parts, width, fg, y0, entered, acts, None)
}

/// The body's plain text as shown (Decision D3): the text of [`layout`] at no width limit, so what is copied is what is
/// laid out.
pub fn copy_text(parts: &[Body]) -> String {
    copy_text_revealed(parts, Rc::default())
}

/// [`copy_text`] of a row whose spoilers `revealed` are shown (Jonas, 2026-12-17: hidden until revealed): each hidden
/// spoiler copies as `||spoiler||`, a revealed one as its text with its `||` markers. What a selection and Copy text take.
pub fn copy_text_revealed(parts: &[Body], revealed: Rc<HashSet<u16>>) -> String {
    with_revealed(revealed, || {
        layout_selecting_in(parts, f32::MAX / 4.0, color::FG_BODY, 0.0, None, None, None)
            .map
            .text
    })
}

/// [`layout_entering`] that also draws `selected` (a char range of the copy text) as a fill of its colour behind the
/// glyphs, and returns the copy text with where its glyphs are.
pub fn layout_selecting(
    parts: &[Body],
    width: f32,
    fg: Hsla,
    y0: f32,
    entered: Option<std::time::Duration>,
    acts: Option<(&Acts, &gpui::App)>,
    selected: Option<(Range<usize>, Hsla)>,
) -> Laid {
    // The spoilers the row has revealed are shown; a body only measured has every spoiler hidden.
    let revealed = acts.map(|(a, _)| a.revealed()).unwrap_or_default();
    with_revealed(revealed, || {
        layout_selecting_in(parts, width, fg, y0, entered, acts, selected)
    })
}

fn layout_selecting_in(
    parts: &[Body],
    width: f32,
    fg: Hsla,
    y0: f32,
    entered: Option<std::time::Duration>,
    acts: Option<(&Acts, &gpui::App)>,
    selected: Option<(Range<usize>, Hsla)>,
) -> Laid {
    let mut out: Vec<AnyElement> = Vec::new();
    let (acts, cx) = (acts.map(|(a, _)| a), acts.map(|(_, cx)| cx));
    let mut d = Draw::new(acts);
    d.selected = selected;
    if !parts.iter().any(|p| matches!(p, Body::CodeBlock { .. })) {
        let h = layout_run(&mut out, parts, y0, width, fg, &mut d);
        return finish(h, out, d);
    }
    // A grid of runs and cards with a 6px gap.
    let mut y = y0;
    let mut first = true;
    let mut run: Vec<Body> = Vec::new();
    let flush_run = |out: &mut Vec<AnyElement>,
                     run: &mut Vec<Body>,
                     y: &mut f32,
                     first: &mut bool,
                     d: &mut Draw<'_>| {
        if run.is_empty() {
            return;
        }
        if !*first {
            *y += BLOCK_GAP;
        }
        *first = false;
        *y += layout_run(out, run, *y, width, fg, d);
        run.clear();
    };
    for p in parts {
        if let Body::CodeBlock { text, lang } = p {
            flush_run(&mut out, &mut run, &mut y, &mut first, &mut d);
            if !first {
                y += BLOCK_GAP;
            }
            first = false;
            let (card, h) = code_card(
                lang.as_deref(),
                text,
                card_width(width),
                d.cards,
                d.acts,
                cx,
                Some((&mut d, y.round())),
            );
            d.cards += 1;
            let mut slot = div().absolute().left(len(0.)).top(px(y.round()));
            if let Some(age) = entered.filter(|a| *a < token::SLOW) {
                let (opacity, offset) =
                    dilla_desktop_ui::motion::rise_at(age, token::SLOW, token::EASE_OUT);
                slot = slot.top(px(y.round() + offset)).opacity(opacity);
            }
            out.push(slot.child(card).into_any_element());
            y += h;
        } else {
            run.push(p.clone());
        }
    }
    flush_run(&mut out, &mut run, &mut y, &mut first, &mut d);
    finish(y - y0, out, d)
}

/// The laid body: its copy text ends without the line break a block leaves.
fn finish(height: f32, elements: Vec<AnyElement>, d: Draw<'_>) -> Laid {
    let mut text = d.text;
    let mut chars = d.chars;
    // Only separators are cut: no run points at a `\n`.
    while text.ends_with('\n') {
        text.pop();
        chars -= 1;
    }
    Laid {
        height,
        elements,
        map: TextMap {
            text,
            chars,
            runs: d.runs,
        },
    }
}

/// The body's height without drawing (for the log's row heights, computed from the same layout).
pub fn height_of(parts: &[Body], width: f32) -> f32 {
    layout(parts, width, color::FG_BODY).height
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::messages::markdown::parse_markdown;

    /// A link past the 16-bit index limit is plain text and registers no address (it must not wrap onto link 0).
    #[test]
    fn a_link_past_the_index_limit_is_plain_text() {
        let mut flow = Flow::new(usize::from(u16::MAX));
        let parts = [
            Body::Link {
                href: "https://a.example/".into(),
            },
            Body::Link {
                href: "https://b.example/".into(),
            },
            Body::NamedLink {
                href: "https://c.example/".into(),
                text: vec![Body::Text("c".into())],
                host: "c.example".into(),
            },
        ];
        add_inline(&mut flow, &parts, Style::base(color::FG));
        assert_eq!(
            flow.hrefs.len(),
            1,
            "only the link that fits has an address"
        );
        let numbers: Vec<Option<u16>> = flow.styles.iter().map(|s| s.link).collect();
        assert_eq!(numbers.iter().flatten().count(), 1);
        assert_eq!(numbers.iter().flatten().next(), Some(&u16::MAX));
        assert_eq!(flow.href(u16::MAX).as_ref(), "https://a.example/");
    }

    /// Review fix 1: the 16-bit style index saturates in a link-less style instead of wrapping onto an earlier link's.
    #[test]
    fn the_style_index_never_wraps_onto_a_links_style() {
        let mut flow = Flow::new(0);
        let link = Style {
            link: Some(7),
            underline: true,
            ..Style::base(color::FG)
        };
        let plain = Style::base(color::FG);
        let first = flow.style(link);
        let mut last = 0;
        for k in 0..70_000u32 {
            last = flow.style(if k % 2 == 0 { plain } else { link });
        }
        assert_eq!(first, 0);
        assert_eq!(
            last,
            u16::MAX,
            "full: every later style shares the last slot"
        );
        assert_eq!(flow.style(link), u16::MAX);
        assert!(flow.styles[usize::from(u16::MAX)].link.is_none());
        assert!(!flow.styles[usize::from(u16::MAX)].underline);
        assert!(flow.styles.len() <= usize::from(u16::MAX) + 1);
    }

    fn parts(s: &str) -> Vec<Body> {
        parse_markdown(
            s,
            &|t| Pill {
                label: format!("@{}", &t[..t.len().min(3)]),
                me: false,
                broadcast: false,
                user: None,
                channel: None,
            },
            &crate::screens::messages::markdown::no_emoji,
        )
    }

    fn lines_of(s: &str, width: f32) -> usize {
        (layout(&parts(s), width, color::FG_BODY).height / body_line()).round() as usize
    }

    #[test]
    fn plain_text_wraps_like_the_mono_pre_wrap() {
        // 7.8px per character: 10 columns in 78px.
        let w = 10.0 * 7.8;
        for s in [
            "one two three",
            "abcdefghij klmno",
            "fits exactly",
            "a\n\nb",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            let expected = dilla_desktop_ui::text::wrap_mono(s, 10).len();
            assert_eq!(lines_of(s, w), expected, "{s:?}");
        }
    }

    #[test]
    fn a_code_span_costs_its_frame_and_padding() {
        // `ab` is 2 * 7.02 + 10 = 24.04px; "xxxxxxxxxxxxxxxxxxxxxxxxxx" fills the rest of the line.
        let one_line = 30.0 * 7.8;
        assert_eq!(lines_of("`ab` end", one_line), 1);
        // The span plus the text cannot fit 4 columns, so it moves to its own line.
        assert_eq!(lines_of("abcd `ab`", 6.0 * 7.8), 2);
    }

    #[test]
    fn a_quote_adds_its_margins_and_a_code_card_its_gap() {
        let w = 400.0;
        let lh = body_line();
        let q = layout(&parts("> quoted"), w, color::FG_BODY).height;
        assert!((q - (lh + 4.0)).abs() < 1e-3);
        let both = layout(&parts("a\n```\nx\n```\nb"), w, color::FG_BODY).height;
        // a, 6, the card, 6, b.
        assert!((both - (2.0 * lh + 2.0 * BLOCK_GAP + code_height(1))).abs() < 1e-3);
    }

    #[test]
    fn a_code_card_scrolls_after_320px_of_lines() {
        assert_eq!(code_height(1), 2.0 + 30.0 + 19.0 + 16.0);
        assert_eq!(code_height(100), 2.0 + 30.0 + 320.0 + 16.0);
    }

    /// The height memo answers what a layout would, for every body and width, and a second ask is a lookup.
    #[test]
    fn the_height_memo_agrees_with_the_layout() {
        for text in [
            "a",
            "one two three four five six seven",
            "> q\nb",
            "```yaml\na: 1\n```\nafter",
            "`c` **b** https://example.com/x",
        ] {
            for width in [60.0, 200.0, 400.0] {
                let p = parts(text);
                let direct = layout(&p, width, color::FG_BODY).height;
                assert_eq!(height_cached(&p, width), direct, "{text:?} at {width}");
                assert_eq!(height_cached(&p, width), direct);
            }
        }
        // A different width is a different entry.
        let p = parts("one two three four five six seven");
        assert_ne!(height_cached(&p, 60.0), height_cached(&p, 400.0));
    }

    /// R21 round 1 (C1): two bodies of the same shape and text lengths are different entries. The key is the content,
    /// not `Body`'s redacted Debug, so a one-line body never takes a two-line body's height (or the reverse).
    #[test]
    fn equal_shape_bodies_keep_their_own_heights() {
        let (two, one) = (
            vec![Body::Text("a\nb".into())],
            vec![Body::Text("a b".into())],
        );
        assert_eq!(
            format!("{two:?}"),
            format!("{one:?}"),
            "Debug alone cannot tell them apart"
        );
        let (h2, h1) = (
            layout(&two, 400.0, color::FG_BODY).height,
            layout(&one, 400.0, color::FG_BODY).height,
        );
        assert!(h2 > h1, "the line break takes a line");
        assert_eq!(height_cached(&two, 400.0), h2);
        assert_eq!(height_cached(&one, 400.0), h1);
        let mut a = String::new();
        let mut b = String::new();
        content_key(&[Body::Text("ab".into()), Body::Text("c".into())], &mut a);
        content_key(&[Body::Text("a".into()), Body::Text("bc".into())], &mut b);
        assert_ne!(a, b, "the texts' boundaries are part of the key");
    }

    /// Underlines and strikes are placed from the CSS offset and the font's ascent, not from fixed guesses: a link and a
    /// struck word draw a rule each.
    #[test]
    fn links_and_strikes_draw_their_rules() {
        let plain = layout(&parts("word"), 400.0, color::FG_BODY).elements.len();
        let link = layout(&parts("https://example.com/x"), 400.0, color::FG_BODY)
            .elements
            .len();
        let strike = layout(&parts("~~word~~"), 400.0, color::FG_BODY)
            .elements
            .len();
        assert_eq!(link, plain + 1);
        assert_eq!(strike, plain + 1);
    }

    /// Task 19b: a body takes no part of the density. Its lines are MessageRow.css's own 1.55, which is none of the
    /// densities' `--line-height` but cozy's by coincidence and is never replaced by it, so the one memo entry per (body,
    /// width) is right at every density: what the memo answers is what the layout makes.
    #[test]
    fn a_body_is_as_tall_at_every_density() {
        use dilla_desktop_ui::metrics::Density;
        assert_eq!(body_line(), line_height(text::INPUT, 1.55));
        for d in [Density::Compact, Density::Regular] {
            assert_ne!(
                body_line(),
                line_height(text::INPUT, d.line_height()),
                "{d:?}"
            );
        }
        let body = parts("> a quote\nsome text\n```rust\nfn main() {}\n```");
        let laid = layout(&body, 420.0, color::FG_BODY).height;
        assert_eq!(height_cached(&body, 420.0), laid);
    }

    fn spoken_of(s: &str) -> String {
        spoken(&parts(s))
    }

    #[test]
    fn a_heading_is_read_as_a_heading_with_its_level() {
        assert_eq!(spoken_of("## Fixes"), "heading level 2: Fixes");
        assert_eq!(spoken_of("# Title"), "heading level 1: Title");
        // `####` and deeper are `###`.
        assert_eq!(spoken_of("#### Deep"), "heading level 3: Deep");
        let both = spoken_of("intro\n# T\nafter");
        assert!(both.contains("heading level 1: T"), "{both:?}");
        assert!(
            both.starts_with("intro") && both.ends_with("after"),
            "{both:?}"
        );
    }

    #[test]
    fn a_list_is_read_with_its_item_count() {
        assert_eq!(spoken_of("- a\n- b\n- c"), "list, 3 items: a; b; c");
        assert_eq!(spoken_of("- only"), "list, 1 item: only");
        assert_eq!(spoken_of("1. x\n2. y"), "list, 2 items: x; y");
        assert_eq!(
            spoken_of("- a\n  - b\n  - c"),
            "list, 1 item: a list, 2 items: b; c"
        );
    }

    #[test]
    fn a_hard_wrapped_list_is_read_as_one_list() {
        assert_eq!(
            spoken_of("- a\n  b\n- c\n  d\n- e\n  f"),
            "list, 3 items: a b; c d; e f"
        );
    }

    #[test]
    fn a_table_cell_is_read_with_its_column_header() {
        assert_eq!(
            spoken_of("| Key | Value |\n|---|---|\n| a | 1 |\n| b | 2 |"),
            "Key, Value; Key: a, Value: 1; Key: b, Value: 2"
        );
    }

    /// Review Focus 4: the host is the address's, never the text's.
    #[test]
    fn a_named_link_is_read_as_text_and_host() {
        let body = parts("[https://github.com](https://evil.example)");
        assert_eq!(spoken(&body), "https://github.com, evil.example");
        let mut flow = Flow::new(0);
        add_inline(&mut flow, &body, Style::base(color::FG));
        let shown: String = flow
            .cells
            .iter()
            .filter_map(|c| match c {
                Cell::Ch(ch, _) => Some(*ch),
                _ => None,
            })
            .collect();
        assert_eq!(shown, "https://github.com (evil.example)");
        assert_eq!(flow.href(0).as_ref(), "https://evil.example/");
        assert_eq!(
            flow.name(0).as_ref(),
            "https://github.com, evil.example",
            "the link's accessible name"
        );
    }

    /// A table wider than the column is as wide as the column and scrolls inside it.
    #[test]
    fn a_wide_table_scrolls_inside_the_message() {
        let wide = "| a | b | c |\n|---|---|---|\n| aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa | bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb | cccccccccccccccccccccccccccccccc |";
        let Body::Table { head, rows } = parts(wide).remove(0) else {
            panic!("a table")
        };
        let b = table_box(&head, &rows, 300.0);
        assert!(b.width > 300.0, "the content is wider than the column");
        assert_eq!(b.view, 300.0, "the box never exceeds the column");
        let narrow = table_box(&head, &rows, 4000.0);
        assert_eq!(
            narrow.view, narrow.width,
            "a table that fits does not scroll"
        );
        // The whole body, drawn, is as tall as the table and its scrollbar, and no wider elements are asked of it.
        let h = layout(&parts(wide), 300.0, color::FG_BODY).height;
        assert_eq!(h, b.height + links::TABLE_BAR_GAP + links::TABLE_BAR);
    }

    /// The links a body registers when drawn are the ones `links::hrefs` lists, in the same order and number.
    #[test]
    fn blocks_register_their_links_like_hrefs() {
        let text = "# [h](https://a.example) https://b.example\n- [i](https://c.example)\n  - https://d.example\n| [x](https://e.example) | y |\n|---|---|\n| https://f.example | [z](https://g.example) |\nhttps://h.example";
        let body = parts(text);
        let mut out = Vec::new();
        let mut d = Draw::new(None);
        layout_run(&mut out, &body, 0.0, 400.0, color::FG_BODY, &mut d);
        assert_eq!(
            d.links,
            crate::screens::messages::links::hrefs(&body, &Default::default()).len()
        );
        assert_eq!(d.links, 8);
    }

    fn pill_in(label: &str, channel: Option<dilla_client::state::ChannelId>) -> Body {
        Body::Mention(Pill {
            label: label.to_owned(),
            me: false,
            broadcast: false,
            user: None,
            channel,
        })
    }

    #[test]
    fn a_channel_pill_in_a_named_link_keeps_the_row_numbering() {
        let mut body = parts("https://b.example");
        body.insert(
            0,
            Body::NamedLink {
                href: "https://a.example".to_owned(),
                text: vec![pill_in(
                    "#general",
                    Some(dilla_client::state::ChannelId([2; 16])),
                )],
                host: "a.example".to_owned(),
            },
        );
        let mut out = Vec::new();
        let mut d = Draw::new(None);
        layout_run(&mut out, &body, 0.0, 400.0, color::FG_BODY, &mut d);
        assert_eq!(
            d.links,
            crate::screens::messages::links::hrefs(&body, &Default::default()).len()
        );
        assert_eq!(d.links, 2);
    }

    #[test]
    fn a_mention_pill_in_a_named_link_keeps_that_link() {
        let mut flow = Flow::new(0);
        let body = [Body::NamedLink {
            href: "https://a.example".to_owned(),
            text: vec![pill_in("@ada", None)],
            host: "a.example".to_owned(),
        }];
        add_inline(&mut flow, &body, Style::base(color::FG_BODY));
        let pills: Vec<_> = flow.styles.iter().filter(|s| s.pill.is_some()).collect();
        assert_eq!(pills.len(), 1);
        assert_eq!(
            pills[0].link,
            Some(0),
            "the pill is part of the link's press area"
        );
    }

    fn copy_of(s: &str) -> String {
        copy_text(&parts(s))
    }

    #[test]
    fn copy_text_is_the_shown_text() {
        assert_eq!(
            copy_of("**b** `c` [t](https://e.x)"),
            "b c t (e.x)",
            "styles drop their marks and a named link shows its host"
        );
        let pill = Body::Mention(Pill {
            label: "@Mira".to_owned(),
            me: false,
            broadcast: false,
            user: None,
            channel: None,
        });
        assert_eq!(copy_text(&[pill]), "@Mira");
        assert_eq!(copy_of("> a quote"), "a quote", "a quote has no marker");
        assert_eq!(copy_of("# Title"), "Title");
        assert_eq!(copy_of("- one\n- two"), "\u{2022} one\n\u{2022} two");
        assert_eq!(
            copy_of("- a\n  - b"),
            "\u{2022} a\n  \u{2022} b",
            "a nested item is indented two spaces a level"
        );
        assert_eq!(copy_of("1. one\n2. two"), "1. one\n2. two");
        assert_eq!(copy_of("x\n```\necho hi\n```\ny"), "x\necho hi\ny");
        assert_eq!(copy_of("\u{1F44D}\u{1F3FD} ok"), "\u{1F44D}\u{1F3FD} ok");
    }

    const CORPUS: [&str; 16] = [
        "\u{1F469}\u{200D}\u{1F4BB} codes",
        "```\nl1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nl12\nl13\nl14\nl15\nl16\nl17\nl18\nl19\nl20\n```",
        "plain words and more words to wrap around the width of the box",
        "**b** `c` [t](https://e.x) after",
        "a  b  c  d  e  f  g  h  i  j  k  l  m  n  o  p  q  r  s  t",
        "> a quote that is long enough to wrap onto a second line\nsome text",
        "# A heading that is long enough to wrap\ntext below",
        "- one\n- two\n  - nested item with more words to wrap around",
        "1. first\n2. second\n10. tenth",
        "x\n```rust\nfn main() {\n    echo();\n}\n```\ny",
        "\u{1F44D}\u{1F3FD} ok \u{1F1F8}\u{1F1EA}",
        "https://example.com/a/very/long/path/that/never/ends/at/all",
        "[named](https://example.com/p) and `code span` with more",
        "~~struck~~ _em_ trailing spaces   \nnext line",
        "x\n| a | **b** |\n|---|---|\n| 1 |  |\n| `c` | [d](https://e.x) |\ny",
        "| first | second |\n|---|---|\n| a b c | d |",
    ];

    #[test]
    fn every_drawn_glyph_maps_to_its_own_char_of_the_copy_text() {
        for width in [80.0, 600.0] {
            for src in CORPUS {
                let mut bodies = vec![parts(src)];
                if src == CORPUS[0] {
                    bodies.push(vec![
                        Body::Text("hi ".to_owned()),
                        Body::Mention(Pill {
                            label: "@Mira".to_owned(),
                            me: true,
                            broadcast: false,
                            user: None,
                            channel: None,
                        }),
                    ]);
                }
                for body in bodies {
                    let map = layout(&body, width, color::FG_BODY).map;
                    assert_eq!(map.chars, map.text.chars().count());
                    let mut covered = vec![0u8; map.chars];
                    for r in &map.runs {
                        assert!(r.start + r.len <= map.chars, "a run past the text");
                        for c in &mut covered[r.start..r.start + r.len] {
                            *c += 1;
                        }
                    }
                    for (c, ch) in covered.iter().zip(map.text.chars()) {
                        let want = u8::from(ch != '\n' && ch != '\t');
                        assert_eq!(*c, want, "every char but the separators in exactly one run");
                    }
                    for r in &map.runs {
                        assert!(r.width() >= 0.0 && r.height > 0.0);
                    }
                }
            }
        }
    }

    #[test]
    fn a_table_copies_cells_with_tabs_and_rows_on_lines() {
        let t = |src: &str| copy_text(&parts(src));
        assert_eq!(t("| a | b |\n|---|---|\n| 1 | 2 |"), "a\tb\n1\t2");
        // An empty cell adds nothing between its tabs; a row short of cells keeps its columns.
        assert_eq!(
            t("| a | b | c |\n|---|---|---|\n| 1 |  | 3 |"),
            "a\tb\tc\n1\t\t3"
        );
        assert_eq!(t("| a | b | c |\n|---|---|---|\n| 1 |"), "a\tb\tc\n1\t\t");
        // A table is a block: a line before it and a line after it.
        assert_eq!(
            t("x\n| a | b |\n|---|---|\n| 1 | 2 |\ny"),
            "x\na\tb\n1\t2\ny"
        );
    }

    #[test]
    fn a_table_runs_sit_in_the_body_and_in_their_scroller() {
        let laid = layout(
            &parts("| a | b |\n|---|---|\n| 1 | 2 |\n\n| c |\n|---|\n| 3 |"),
            600.0,
            color::FG_BODY,
        );
        let text = &laid.map.text;
        let run_of = |ch: char| {
            let at = text.chars().position(|c| c == ch).expect("the cell");
            laid.map
                .runs
                .iter()
                .find(|r| r.start == at)
                .expect("a run for the cell")
                .clone()
        };
        let (a, b, one, c) = (run_of('a'), run_of('b'), run_of('1'), run_of('c'));
        assert_eq!((a.scroller, c.scroller), (Some(0), Some(1)));
        assert!(b.x > a.x, "the second column is to the right");
        assert_eq!(a.x, one.x, "a column's cells line up");
        assert!(one.top > a.top, "a row is under the one before");
        assert!(c.top > one.top, "the second table is under the first");
    }

    #[test]
    fn a_selection_in_a_table_fills_inside_the_table_not_beside_it() {
        let body = parts("| a | b |\n|---|---|\n| 1 | 2 |");
        let fill = gpui::hsla(0.6, 0.5, 0.5, 0.4);
        let plain = layout(&body, 600.0, color::FG_BODY);
        let all = plain.map.chars;
        let sel = layout_selecting(
            &body,
            600.0,
            color::FG_BODY,
            0.0,
            None,
            None,
            Some((0..all, fill)),
        );
        assert_eq!(
            sel.elements.len(),
            plain.elements.len(),
            "the fills are the table's own children"
        );
        let rects = super::super::selection::selection_rects(&sel.map.runs, &(0..all));
        assert_eq!(rects.len(), 4, "one for each cell");
        assert_eq!(sel.height, plain.height);
    }

    #[test]
    fn a_soft_wrap_adds_no_newline() {
        let long = "word ".repeat(40);
        let laid = layout(&parts(long.trim()), 80.0, color::FG_BODY);
        assert!(laid.height > 3.0 * body_line(), "it wrapped");
        assert!(!laid.map.text.contains('\n'));
        assert_eq!(laid.map.text, long.trim());
    }

    #[test]
    fn a_hung_space_is_a_zero_width_run_at_the_end_of_its_line() {
        // 10 columns: "aaaaaaaaaa" fills the line, so the space after it hangs.
        let w = 10.0 * 7.8;
        let map = layout(&parts("aaaaaaaaaa bb"), w, color::FG_BODY).map;
        assert_eq!(map.text, "aaaaaaaaaa bb");
        let hung = map.runs.iter().find(|r| r.start == 10).expect("the space");
        assert_eq!((hung.len, hung.advance), (1, 0.0));
        let first = map.runs.iter().find(|r| r.start == 0).expect("the word");
        assert_eq!(hung.top, first.top);
        assert!((hung.x - first.x_at(10)).abs() < 0.01);
    }

    #[test]
    fn no_selection_draws_the_same_elements() {
        // The counts the layout drew before it could select.
        for (src, count) in [
            ("hello brave new", 1),
            ("a **b** `c` [t](https://e.x) @mir", 10),
            (
                "> q\n- one\n- two\n```rust\nfn main() {}\n```\n# H\ntail",
                9,
            ),
        ] {
            let laid = layout_selecting(&parts(src), 600.0, color::FG_BODY, 0.0, None, None, None);
            assert_eq!(laid.elements.len(), count, "{src}");
        }
    }

    #[test]
    fn a_selection_fills_behind_its_glyphs() {
        let body = parts("hello brave new");
        let fill = gpui::hsla(0.6, 0.5, 0.5, 0.4);
        let laid = layout_selecting(
            &body,
            600.0,
            color::FG_BODY,
            0.0,
            None,
            None,
            Some((6..11, fill)),
        );
        assert_eq!(laid.elements.len(), 2, "one fill and the line");
        let rects = super::super::selection::selection_rects(&laid.map.runs, &(6..11));
        assert_eq!(rects.len(), 1);
        let adv = body_size() * MONO_ADVANCE;
        assert!((f32::from(rects[0].origin.x) - 6.0 * adv).abs() < 0.01);
        assert!((f32::from(rects[0].size.width) - 5.0 * adv).abs() < 0.01);
        assert!((f32::from(rects[0].size.height) - body_line()).abs() < 0.01);
        // A range past the text, or a hung space alone, fills nothing.
        let none = layout_selecting(
            &body,
            600.0,
            color::FG_BODY,
            0.0,
            None,
            None,
            Some((15..20, fill)),
        );
        assert_eq!(none.elements.len(), 1);
    }

    #[test]
    fn a_selection_fills_code_lines_and_a_list_marker_too() {
        let fill = gpui::hsla(0.6, 0.5, 0.5, 0.4);
        let body = parts("- one\n```\necho hi\n```");
        let plain = layout(&body, 600.0, color::FG_BODY);
        let all = plain.map.chars;
        let sel = layout_selecting(
            &body,
            600.0,
            color::FG_BODY,
            0.0,
            None,
            None,
            Some((0..all, fill)),
        );
        assert!(sel.elements.len() > plain.elements.len());
        assert_eq!(plain.map.text, "\u{2022} one\necho hi");
    }

    #[test]
    fn a_body_with_no_text_has_no_height() {
        assert_eq!(layout(&[], 300.0, color::FG_BODY).height, 0.0);
    }

    /// Test advances in em: 👍🏽 is drawn 1.9 em wide and 日 1 em, anything the mono face covers a mono cell a char. Each
    /// grapheme is one glyph, its inner boundaries at its end.
    struct Em;

    impl dilla_desktop_ui::text::Advances for Em {
        fn offsets(&self, line: &dilla_desktop_ui::text::Line) -> Option<std::sync::Arc<[f32]>> {
            use dilla_desktop_ui::text::mono_covers;
            use unicode_segmentation::UnicodeSegmentation;
            let em = line.size();
            let mut x = 0.0;
            let mut out = vec![0.0];
            for g in line.text().graphemes(true) {
                x += match g {
                    "\u{1F44D}\u{1F3FD}" => 1.9 * em,
                    "\u{65E5}" => em,
                    _ if g.chars().all(mono_covers) => g.chars().count() as f32 * em * MONO_ADVANCE,
                    _ => 2.0 * em * MONO_ADVANCE,
                };
                out.extend(std::iter::repeat_n(x, g.chars().count()));
            }
            Some(out.into())
        }
    }

    #[test]
    fn break_lines_uses_shaped_widths() {
        // "👍🏽日👍🏽日" is 5.8 em and its space 0.6: "👍🏽👍🏽" (3.8 em) no longer fits a 10-em line. On the mono rule the
        // whole text is 11 cells (6.6 em) and one line.
        let text = "\u{1F44D}\u{1F3FD}\u{65E5}\u{1F44D}\u{1F3FD}\u{65E5} \u{1F44D}\u{1F3FD}\u{1F44D}\u{1F3FD}";
        let lines = dilla_desktop_ui::text::with_advances(std::rc::Rc::new(Em), || {
            let mut flow = Flow::new(0);
            let st = flow.style(Style::base(color::FG_BODY));
            flow.text(text, st);
            break_lines(&flow, &flow.widths(), 10.0 * body_size())
        });
        // The break comes after the 4th wide glyph (cells 0..6) and its hung space.
        assert_eq!(lines, [0..7, 7..11]);
    }
}

/// Spoilers and custom emoji in a laid body (Task 5).
#[cfg(test)]
mod spoiler_body_tests {
    use super::*;
    use crate::screens::messages::markdown::{EmojiRef, parse_markdown};

    const ID: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

    fn pill(t: &str) -> Pill {
        Pill {
            label: t.to_owned(),
            me: false,
            broadcast: false,
            user: None,
            channel: None,
        }
    }

    /// `ID` is the community's "party"; any other token is another server's.
    fn emoji(name: &str, id: &str) -> EmojiRef {
        if id == ID {
            EmojiRef {
                id: [0x5a; 16],
                shown: "party".into(),
                picture: None,
                fallback: None,
            }
        } else {
            EmojiRef::fallback([0; 16], name, Fallback::Elsewhere)
        }
    }

    fn parts(s: &str) -> Vec<Body> {
        parse_markdown(s, &pill, &emoji)
    }

    /// The chars of the copy text some glyph run draws.
    fn drawn(laid: &Laid) -> std::collections::BTreeSet<usize> {
        laid.map
            .runs
            .iter()
            .filter(|r| r.advance > 0.0)
            .flat_map(|r| r.start..r.start + r.len)
            .collect()
    }

    /// Final fixes D7 (Jonas, 2026-12-17): a hidden spoiler copies as `||spoiler||`, its text nowhere in the copy.
    #[test]
    fn a_hidden_spoiler_draws_no_glyph_and_copies_as_the_word() {
        let body = parts("a ||secret|| b");
        assert_eq!(copy_text(&body), "a ||spoiler|| b", "hidden until revealed");
        let laid = layout(&body, 600.0, color::FG_BODY);
        assert_eq!(laid.map.text, "a ||spoiler|| b");
        assert!(!laid.map.text.contains("secret"));
        let drawn = drawn(&laid);
        for at in 2..13 {
            assert!(!drawn.contains(&at), "char {at} of the spoiler is drawn");
        }
        for at in [0, 1, 13, 14] {
            assert!(drawn.contains(&at), "char {at} outside it is drawn");
        }
        assert_eq!(speak_of(&body), "a spoiler b");
    }

    /// Final fixes D7: a selection across a hidden spoiler takes the word; once revealed, the text with its markers.
    #[test]
    fn a_selection_copies_a_spoiler_as_it_is_shown() {
        let body = parts("a ||secret|| b ||two|| c");
        assert_eq!(
            copy_text_revealed(&body, Rc::default()),
            "a ||spoiler|| b ||spoiler|| c"
        );
        assert_eq!(
            copy_text_revealed(&body, Rc::new(HashSet::from([0]))),
            "a ||secret|| b ||spoiler|| c",
            "only the revealed one copies its text"
        );
        assert_eq!(
            copy_text_revealed(&body, Rc::new(HashSet::from([0, 1]))),
            "a ||secret|| b ||two|| c"
        );
        // A custom emoji's `:name:` in a hidden spoiler is not copied either.
        let emoji = parts(&format!("||x <:zzz:{ID}>||"));
        assert_eq!(copy_text(&emoji), "||spoiler||");
        assert_eq!(
            copy_text_revealed(&emoji, Rc::new(HashSet::from([0]))),
            "||x :party:||"
        );
    }

    /// Final fixes D6: speech follows what is drawn: a revealed spoiler is read as its text.
    #[test]
    fn a_revealed_spoiler_is_read_as_its_text() {
        let body = parts("a ||secret|| b");
        assert_eq!(spoken_revealed(&body, Rc::default()), "a spoiler b");
        assert_eq!(
            spoken_revealed(&body, Rc::new(HashSet::from([0]))),
            "a secret b"
        );
    }

    fn speak_of(parts: &[Body]) -> String {
        spoken(parts)
    }

    #[test]
    fn a_revealed_spoiler_draws_its_glyphs_in_the_same_box() {
        let body = parts("a ||secret|| b");
        let hidden = layout(&body, 600.0, color::FG_BODY);
        let shown = with_revealed(Rc::new(HashSet::from([0])), || {
            layout_selecting_in(&body, 600.0, color::FG_BODY, 0.0, None, None, None)
        });
        assert_eq!(hidden.height, shown.height);
        assert_eq!(shown.map.text, "a ||secret|| b");
        assert!((4..10).all(|at| drawn(&shown).contains(&at)));
        assert!(
            hidden.elements.len() > shown.elements.len() - 3,
            "a block took the glyphs' place"
        );
    }

    #[test]
    fn an_emoji_is_one_box_wide_and_reads_as_its_name() {
        let resolved = parts(&format!("a <:zzz:{ID}> b"));
        assert_eq!(copy_text(&resolved), "a :party: b");
        assert_eq!(spoken(&resolved), "a :party: b");
        let side = f32::from(emoji::INLINE);
        let mut flow = Flow::new(0);
        add_inline(&mut flow, &resolved, Style::base(color::FG));
        let widths = flow.widths();
        let advance = body_size() * MONO_ADVANCE;
        assert!(
            (widths.iter().sum::<f32>() - (4.0 * advance + side)).abs() < 0.01,
            "`a ` and ` b` and the box"
        );
        // Another server's is its `:name:` in FG_3, tooltip and all.
        let other = parts("<:zzz:6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b6b>");
        assert_eq!(copy_text(&other), ":zzz:");
        let mut flow = Flow::new(0);
        add_inline(&mut flow, &other, Style::base(color::FG));
        assert!(
            flow.styles
                .iter()
                .any(|s| s.tip == Some(Fallback::Elsewhere) && s.color == color::FG_3)
        );
    }

    #[test]
    fn a_hidden_link_registers_nothing_and_a_revealed_one_does() {
        let body = parts("||https://x.example/||");
        let mut flow = Flow::new(0);
        add_inline(&mut flow, &body, Style::base(color::FG));
        assert!(flow.hrefs.is_empty());
        let shown = with_revealed(Rc::new(HashSet::from([0])), || {
            let mut flow = Flow::new(0);
            add_inline(&mut flow, &body, Style::base(color::FG));
            flow.hrefs.len()
        });
        assert_eq!(shown, 1);
        assert!(links::hrefs(&body, &HashSet::new()).is_empty());
        assert_eq!(links::hrefs(&body, &HashSet::from([0])).len(), 1);
    }
}
