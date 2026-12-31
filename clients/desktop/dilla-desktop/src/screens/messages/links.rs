//! Links and code cards in a message body that act (live bug T11, Jonas 2026-12-04; spec
//! `docs/design/flows/04-conversation.md`, "Markdown in message bodies").
//!
//! A click on a link opens it in the browser at once. Its right-click, the context-menu key or Shift+F10 opens a menu
//! with **Open link** and **Copy link**. While the focus is in its row a link is a tab stop, and Enter opens it. A code
//! card's Copy puts the code on the clipboard and says "Copied" for [`COPIED`]. Only an address that
//! [`markdown::safe_link`] gives back unchanged at the click is opened: the address the link shows (normalised, a
//! non-ASCII host as punycode), never one made from the display. A link's press is its own: the row under it takes
//! neither the focus nor the press.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent,
    ParentElement as _, Pixels, Point, ScrollHandle, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, canvas, div, px,
};

use dilla_desktop_ui::a11y::{Accessible as _, Role};
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::roving::opens_context_menu;
use dilla_desktop_ui::tokens::radius;

use super::css::len;
use dilla_client::state::{ChannelId, CommunityId, UserId};

use super::markdown::{self, Body};
use super::ui::MessageUi;
use crate::strings::t;

/// CodeBlock.tsx `COPIED_MS`: how long a code card's button says "Copied".
pub const COPIED: Duration = Duration::from_millis(1600);

/// The menu ids: its items' automation selectors are `menu-item-open` and `menu-item-copy`.
const OPEN: &str = "open";
const COPY: &str = "copy";

/// A link's open menu.
#[derive(Clone)]
pub struct LinkMenu {
    row: String,
    link: usize,
    href: SharedString,
    at: Point<Pixels>,
    /// Opened from the keyboard: closing it gives the focus back to the link.
    keyboard: bool,
    /// A link preview card's menu opened from the keyboard: the card's place among the row's cards.
    preview: Option<usize>,
}

/// One scrolling table's keyboard state: its focus stop, its scroll position, and the link last scrolled into view.
#[derive(Clone)]
struct TableState {
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The focused link the table was last scrolled to: it is scrolled to once, when the focus arrives, so a scroll by
    /// the pointer afterwards stays.
    revealed: Rc<Cell<Option<usize>>>,
    /// The scrollbar's thumb is held by the pointer: where in the thumb it was pressed (px from its left edge).
    grab: Rc<Cell<Option<f32>>>,
}

/// The log's links and code cards (a part of [`MessageUi`]).
#[derive(Default)]
pub struct LinkUi {
    /// Each row's links' focus handles in the body's reading order, by the row's key (kept while the row is in the log).
    focus: HashMap<String, Vec<FocusHandle>>,
    /// Each row's code cards' Copy focus handles, in the body's order, by the row's key.
    cards: HashMap<String, Vec<FocusHandle>>,
    /// Each row's scrolling tables' focus stop and scroll position, in the body's order, by the row's key.
    tables: HashMap<String, Vec<TableState>>,
    /// Each row's spoilers' focus handles by their place among the row's spoilers (a hidden one is a tab stop).
    spoilers: HashMap<String, Vec<FocusHandle>>,
    /// Each row's author name's focus handle (a message group's header is one tab stop), by the row's key.
    authors: HashMap<String, FocusHandle>,
    /// Each row's link preview cards' focus handles, in the order they are drawn, by the row's key.
    previews: HashMap<String, Vec<FocusHandle>>,
    menu: Option<LinkMenu>,
    /// The code card whose button says "Copied" (its row, its place among the body's cards) and which copy it was.
    copied: Option<(String, usize, u64)>,
    copies: u64,
}

impl LinkUi {
    /// Forgets the rows no longer in the log (`order`).
    pub fn retain(&mut self, order: &[String]) {
        self.focus.retain(|k, _| order.contains(k));
        self.cards.retain(|k, _| order.contains(k));
        self.tables.retain(|k, _| order.contains(k));
        self.spoilers.retain(|k, _| order.contains(k));
        self.authors.retain(|k, _| order.contains(k));
        self.previews.retain(|k, _| order.contains(k));
        if self.menu.as_ref().is_some_and(|m| !order.contains(&m.row)) {
            self.menu = None;
        }
    }

    /// Closes the open link menu (another menu opens).
    pub fn close_menu(&mut self) {
        self.menu = None;
    }

    /// Which of row `row`'s links holds the focus.
    pub fn focused(&self, row: &str, window: &Window) -> Option<usize> {
        self.focus
            .get(row)?
            .iter()
            .position(|h| h.is_focused(window))
    }

    /// Which of row `row`'s code cards' Copy holds the focus.
    pub fn copy_focused(&self, row: &str, window: &Window) -> Option<usize> {
        self.cards
            .get(row)?
            .iter()
            .position(|h| h.is_focused(window))
    }

    /// Row `row`'s author name's focus handle (made on first use).
    pub(crate) fn author_handle(&mut self, row: &str, cx: &mut App) -> FocusHandle {
        self.authors
            .entry(row.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Row `row` draws `n` link preview cards: their focus handles (made on first use).
    pub(crate) fn row_previews(&mut self, row: &str, n: usize, cx: &mut App) -> Vec<FocusHandle> {
        let handles = self.previews.entry(row.to_owned()).or_default();
        while handles.len() < n {
            handles.push(cx.focus_handle());
        }
        handles[..n].to_vec()
    }

    /// Row `row`'s author name holds the focus.
    pub fn author_focused(&self, row: &str, window: &Window) -> bool {
        self.authors.get(row).is_some_and(|h| h.is_focused(window))
    }

    /// Which of row `row`'s spoilers holds the focus.
    pub fn spoiler_focused(&self, row: &str, window: &Window) -> Option<usize> {
        self.spoilers
            .get(row)?
            .iter()
            .position(|h| h.is_focused(window))
    }

    /// Row `row` draws `n` spoilers: their focus handles (made on first use).
    fn row_spoilers(&mut self, row: &str, n: usize, cx: &mut App) -> Vec<FocusHandle> {
        let handles = self.spoilers.entry(row.to_owned()).or_default();
        while handles.len() < n {
            handles.push(cx.focus_handle());
        }
        handles.truncate(n);
        handles.clone()
    }

    /// Which of row `row`'s tables holds the focus.
    pub fn table_focused(&self, row: &str, window: &Window) -> Option<usize> {
        self.tables
            .get(row)?
            .iter()
            .position(|t| t.focus.is_focused(window))
    }

    /// How far row `row`'s table `table` is scrolled sideways (0, or negative), in px.
    pub fn table_offset(&self, row: &str, table: usize) -> f32 {
        self.tables
            .get(row)
            .and_then(|t| t.get(table))
            .map_or(0.0, |t| f32::from(t.scroll.offset().x))
    }

    /// Row `row` draws `n` tables: their focus handles and scroll handles (made on first use).
    fn row_tables(&mut self, row: &str, n: usize, cx: &mut App) -> Vec<TableState> {
        let tables = self.tables.entry(row.to_owned()).or_default();
        while tables.len() < n {
            tables.push(TableState {
                focus: cx.focus_handle(),
                scroll: ScrollHandle::new(),
                revealed: Rc::default(),
                grab: Rc::default(),
            });
        }
        tables.truncate(n);
        tables.clone()
    }

    /// Whether a link menu is open.
    pub fn menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// Whether row `row`'s code card `card` says "Copied".
    pub fn copied(&self, row: &str, card: usize) -> bool {
        self.copied
            .as_ref()
            .is_some_and(|(r, c, _)| r == row && *c == card)
    }

    /// Row `row` is drawn with the links `hrefs` and `cards` code cards: its focus handles (made on first use), and its
    /// open menu closed when the link it was opened on is no longer that address (the message was edited).
    fn row(
        &mut self,
        row: &str,
        hrefs: &[SharedString],
        cards: usize,
        cx: &mut App,
    ) -> (Vec<FocusHandle>, Vec<FocusHandle>) {
        if self
            .menu
            .as_ref()
            .is_some_and(|m| m.row == row && m.link != CARD && hrefs.get(m.link) != Some(&m.href))
        {
            self.menu = None;
        }
        let grow = |map: &mut HashMap<String, Vec<FocusHandle>>, n: usize| {
            let handles = map.entry(row.to_owned()).or_default();
            while handles.len() < n {
                handles.push(cx.focus_handle());
            }
            handles.truncate(n);
            handles.clone()
        };
        (
            grow(&mut self.focus, hrefs.len()),
            grow(&mut self.cards, cards),
        )
    }

    /// Row `row` is drawn with no text body (its editor is open): its link menu closes.
    pub fn no_body(&mut self, row: &str) {
        if self.menu.as_ref().is_some_and(|m| m.row == row) {
            self.menu = None;
        }
    }
}

/// Opens `href` in the browser when [`markdown::safe_link`] gives it back unchanged (http, https or a bare mailto
/// address, exactly as a link shows it); anything else opens nothing. Whether it opened.
pub fn open(href: &str, cx: &mut App) -> bool {
    if markdown::safe_link(href).as_deref() != Some(href) {
        return false;
    }
    cx.open_url(href);
    true
}

/// A `<#id>` pill's place in the body's links: its token, never shown (the pill shows `#name`, its accessible name is
/// "channel {name}", and it has no link menu).
pub(super) fn channel_href(channel: ChannelId) -> SharedString {
    format!("<#{}>", channel.hex()).into()
}

/// An `@person` pill's place in the body's links: its token, never shown (the pill shows `@name`, its accessible name is
/// "name, open profile", and it has no link menu).
pub(super) fn person_href(user: UserId) -> SharedString {
    format!("<@{}>", user.hex()).into()
}

/// The person an `@person` pill (`Pill::user`, a member's id as hex) opens the profile card of.
pub(super) fn person_of(hex: &str) -> Option<UserId> {
    super::mentions::unhex16(hex).map(UserId)
}

/// Opens `user`'s profile card: for a mention or an author name pressed at `at` (a pointer press; a keyboard press is
/// beside `anchor`, the pill's or the name's laid-out box). `opener` holds the focus again when the card closes. The card
/// is the member list's, for the community the log shows (the slot context's); it opens nothing for a person who
/// is not a member of it.
pub(crate) fn open_person(
    ui: &Entity<MessageUi>,
    user: UserId,
    at: Point<Pixels>,
    opener: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(community) = ui.read(cx).ctx.as_ref().and_then(|c| c.community) else {
        return false;
    };
    open_person_in(community, user, at, opener, window, cx)
}

/// [`open_person`] for a pane that knows its community (the thread pane).
pub(crate) fn open_person_in(
    community: CommunityId,
    user: UserId,
    at: Point<Pixels>,
    opener: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let w = window.window_handle().window_id();
    crate::screens::members::open_card_for(w, community, user, at, opener, window, cx)
}

/// The least a target measures each way (WCAG 2.2 SC 2.5.8, the tree lint's `target-size`).
const TARGET_MIN: f32 = 24.0;

/// `(x, top, width, height)` grown to [`TARGET_MIN`] each way where it is smaller, around its own centre: a short name
/// ("Ada") is a whole target. The drawn name does not move.
fn press_box((x, top, width, height): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let grow = |at: f32, len: f32| match len < TARGET_MIN {
        true => (at - (TARGET_MIN - len) / 2.0, TARGET_MIN),
        false => (at, len),
    };
    let ((x, width), (top, height)) = (grow(x, width), grow(top, height));
    (x, top, width, height)
}

/// The press areas over a message's author: the avatar and the name. The name is the head's one tab stop while the focus
/// is in the row (`stop` is `Some(tab)` for it only). A press, or Enter or Space on the name, opens the author's profile
/// card ([`open_person`]); the card gives the focus back to `handle`, the name's. `part` is `avatar` or `name` in the
/// selector (`message-author-<part>-<row>`); its box is (`x`, `top`), `width` by `height`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn author_press(
    ui: &Entity<MessageUi>,
    row: &str,
    part: &'static str,
    user: UserId,
    label: Option<SharedString>,
    (handle, stop): (FocusHandle, Option<bool>),
    (x, top, width, height): (f32, f32, f32, f32),
    window: &Window,
) -> AnyElement {
    let selector = format!("message-author-{part}-{row}");
    let (x, top, width, height) = press_box((x, top, width, height));
    let opener = Some(handle.clone());
    let mut el = div()
        .id(ElementId::Name(selector.clone().into()))
        .debug_selector(move || selector.clone())
        .absolute()
        .left(px(x))
        .top(px(top))
        .w(px(width))
        .h(px(height))
        .cursor_pointer()
        // The press is the author's: the row and the log keep their focus and start no selection.
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click({
            let (ui, opener) = (ui.clone(), opener.clone());
            move |e: &gpui::ClickEvent, window, cx| {
                if e.is_keyboard() {
                    return;
                }
                cx.stop_propagation();
                let at = window.mouse_position();
                open_person(&ui, user, at, opener.clone(), window, cx);
            }
        });
    if let Some(tab) = stop {
        if handle.is_focused(window) {
            el = el.rounded(radius::TAG).shadow(focus_ring());
        }
        let laid: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
        let record = laid.clone();
        let ui = ui.clone();
        el = el
            .a11y(Role::Button, label.unwrap_or_default())
            .track_focus(&handle.clone().tab_stop(tab))
            .on_key_down(move |event, window, cx| {
                let k = &event.keystroke;
                if (k.key == "enter" || k.key == "space") && !k.modifiers.modified() {
                    cx.stop_propagation();
                    let at = laid.get().map_or_else(
                        || window.mouse_position(),
                        crate::screens::members::key_anchor,
                    );
                    open_person(&ui, user, at, opener.clone(), window, cx);
                }
            })
            .child(
                canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            );
        #[cfg(feature = "automation")]
        {
            el = el.child(crate::automation::focus_probe(
                super::id_of(&format!("message-author-{row}"), 0),
                &handle,
            ));
        }
    }
    el.into_any_element()
}

/// Opens `channel` through the shell (`MessageUi::open_channel`): a `<#id>` pill's click or Enter.
pub(crate) fn open_channel(ui: &Entity<MessageUi>, channel: ChannelId, cx: &mut App) {
    let open = ui.read(cx).open_channel.clone();
    if let Some(open) = open {
        open(channel, cx);
    }
}

/// The addresses of the links `parts` hold, in reading order (quotes and formatting included). A `<#id>` pill that
/// opens its channel is one of them ([`channel_href`]): it is pressed and reached by Tab as a link is. A link in a spoiler
/// is one only once the spoiler is revealed (`revealed` holds the places of the revealed ones): while it is hidden it
/// takes no press and no tab stop.
pub fn hrefs(parts: &[Body], revealed: &HashSet<u16>) -> Vec<SharedString> {
    fn walk(parts: &[Body], revealed: &HashSet<u16>, out: &mut Vec<SharedString>) {
        for p in parts {
            match p {
                Body::Spoiler { index, children } => {
                    if revealed.contains(index) {
                        walk(children, revealed, out);
                    }
                }
                Body::Link { href } => out.push(href.clone().into()),
                Body::Mention(pill) => {
                    if let Some(channel) = pill.channel {
                        out.push(channel_href(channel));
                    } else if let Some(user) = person_pill(pill) {
                        out.push(person_href(user));
                    }
                }
                Body::NamedLink { href, .. } => out.push(href.clone().into()),
                Body::Strong(c) | Body::Em(c) | Body::Strike(c) | Body::Quote(c) => {
                    walk(c, revealed, out);
                }
                Body::Heading { children, .. } => walk(children, revealed, out),
                Body::List { items, .. } => {
                    for item in items {
                        walk(&item.children, revealed, out);
                        walk(
                            item.nested.as_deref().map_or(&[], std::slice::from_ref),
                            revealed,
                            out,
                        );
                    }
                }
                Body::Table { head, rows } => {
                    for cell in head.iter().chain(rows.iter().flatten()) {
                        walk(cell, revealed, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(parts, revealed, &mut out);
    out
}

/// The person a mention pill opens the card of: a member's `@name` pill (not `@everyone`, `@here`, a role, or a person who
/// is unknown or no member: `timeline::pill_of` leaves their `user` empty).
pub(super) fn person_pill(pill: &markdown::Pill) -> Option<UserId> {
    if pill.broadcast {
        return None;
    }
    person_of(pill.user.as_deref()?)
}

/// How many spoilers `parts` hold (their places are `0..n`).
fn spoilers(parts: &[Body]) -> usize {
    fn count(parts: &[Body]) -> usize {
        parts
            .iter()
            .map(|p| match p {
                Body::Spoiler { children, .. } => 1 + count(children),
                Body::Strong(c) | Body::Em(c) | Body::Strike(c) | Body::Quote(c) => count(c),
                Body::Heading { children, .. } => count(children),
                Body::List { items, .. } => items
                    .iter()
                    .map(|i| {
                        count(&i.children)
                            + count(i.nested.as_deref().map_or(&[], std::slice::from_ref))
                    })
                    .sum(),
                Body::Table { head, rows } => head
                    .iter()
                    .chain(rows.iter().flatten())
                    .map(|c| count(c))
                    .sum(),
                Body::NamedLink { text, .. } => count(text),
                _ => 0,
            })
            .sum()
    }
    count(parts)
}

/// Reveals spoiler `index` of row `row` (a click, or Enter or Space on it) for the session. From the keyboard the focus
/// moves to the row, since the hidden spoiler's stop goes away with it.
fn reveal(
    ui: &Entity<MessageUi>,
    row: &str,
    index: u16,
    keyboard: bool,
    window: &mut Window,
    cx: &mut App,
) {
    cx.default_global::<super::spoilers::Revealed>()
        .reveal(row, index);
    if keyboard && let Some(handle) = ui.read(cx).row_focus.get(row).cloned() {
        handle.focus(window, cx);
    }
    ui.update(cx, |_, cx| cx.notify());
    window.refresh();
}

/// How many code cards `parts` hold.
fn cards(parts: &[Body]) -> usize {
    parts
        .iter()
        .filter(|p| matches!(p, Body::CodeBlock { .. }))
        .count()
}

/// How many tables `parts` hold (each is drawn as a block of its own).
fn tables(parts: &[Body]) -> usize {
    parts
        .iter()
        .filter(|p| matches!(p, Body::Table { .. }))
        .count()
}

/// What one row's drawn body acts through.
pub struct Acts {
    ui: Entity<MessageUi>,
    row: SharedString,
    handles: Vec<FocusHandle>,
    copy_handles: Vec<FocusHandle>,
    /// The row's tables' focus stops and scroll positions.
    tables: Vec<TableState>,
    /// The table being drawn: the links in its cells scroll it to themselves when focused.
    in_table: Cell<Option<usize>>,
    /// The focus is in the row: its links and code cards' Copy are tab stops.
    tab: bool,
    focused: Option<usize>,
    /// The row's spoilers' focus handles, and which of the row's spoilers are revealed.
    spoiler_handles: Vec<FocusHandle>,
    focused_spoiler: Option<usize>,
    revealed: Rc<HashSet<u16>>,
}

impl Acts {
    /// The acts of row `row`, whose body is `parts`; `tab` when the focus is in the row.
    pub fn of(
        ui: &Entity<MessageUi>,
        row: &str,
        parts: &[Body],
        tab: bool,
        window: &Window,
        cx: &mut App,
    ) -> Self {
        let revealed = cx
            .try_global::<super::spoilers::Revealed>()
            .map(|r| r.of(row))
            .unwrap_or_default();
        let (hrefs, cards) = (hrefs(parts, &revealed), cards(parts));
        let (handles, copy_handles) = ui.update(cx, |u, cx| u.links.row(row, &hrefs, cards, cx));
        let spoiler_handles = ui.update(cx, |u, cx| u.links.row_spoilers(row, spoilers(parts), cx));
        let tables = ui.update(cx, |u, cx| u.links.row_tables(row, tables(parts), cx));
        let focused = handles.iter().position(|h| h.is_focused(window));
        if focused.is_none() {
            // No link holds the focus: the next one to get it is scrolled to again.
            tables.iter().for_each(|t| t.revealed.set(None));
        }
        Self {
            ui: ui.clone(),
            row: row.to_owned().into(),
            handles,
            copy_handles,
            tables,
            in_table: Cell::new(None),
            tab,
            focused,
            focused_spoiler: spoiler_handles.iter().position(|h| h.is_focused(window)),
            spoiler_handles,
            revealed,
        }
    }

    /// The row's key.
    pub fn row_key(&self) -> &str {
        &self.row
    }

    /// The spoilers of the row that are revealed.
    pub fn revealed(&self) -> Rc<HashSet<u16>> {
        self.revealed.clone()
    }

    /// The press area over one line (`frag`) of the hidden spoiler `index`, at (`x`, `top`) in the body, `width` by
    /// `height`: a click reveals it, and so do Enter and Space once it holds the focus. Its first line is the spoiler's one
    /// tab stop while the focus is in the row; it is named "spoiler, hidden, press Enter to reveal".
    pub(super) fn spoiler_hit(
        &self,
        index: u16,
        frag: usize,
        x: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> AnyElement {
        let selector = format!("message-spoiler-{}-{index}-{frag}", self.row);
        let mut el = div()
            .id(ElementId::Name(format!("spoiler-{index}-{frag}").into()))
            .debug_selector(move || selector.clone())
            .absolute()
            .left(px(x))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .cursor_pointer()
            // The press is the spoiler's: the row and the log keep their focus and start no selection.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click({
                let (ui, row) = (self.ui.clone(), self.row.clone());
                // The pointer's click; Enter and Space are the key handler's (as a link's Enter is).
                move |e: &gpui::ClickEvent, window, cx| {
                    if e.is_keyboard() {
                        return;
                    }
                    cx.stop_propagation();
                    reveal(&ui, &row, index, false, window, cx);
                }
            });
        if self.focused_spoiler == Some(usize::from(index)) {
            el = el.rounded(radius::SM).shadow(focus_ring());
        }
        if frag == 0
            && let Some(handle) = self.spoiler_handles.get(usize::from(index))
        {
            el = el
                .a11y(Role::Button, t("emoji.spoiler.hidden"))
                .track_focus(&handle.clone().tab_stop(self.tab))
                .on_key_down({
                    let (ui, row) = (self.ui.clone(), self.row.clone());
                    move |event, window, cx| {
                        let k = &event.keystroke;
                        if (k.key == "enter" || k.key == "space") && !k.modifiers.modified() {
                            cx.stop_propagation();
                            reveal(&ui, &row, index, true, window, cx);
                        }
                    }
                });
            #[cfg(feature = "automation")]
            {
                el = el.child(crate::automation::focus_probe(
                    super::id_of(&format!("message-spoiler-{}", self.row), usize::from(index)),
                    handle,
                ));
            }
        }
        el.into_any_element()
    }

    /// The row's tables' scroll handles, in the body's order: a glyph run's `scroller` indexes them (a table's offset is
    /// 0, or negative once scrolled sideways).
    pub fn scrollers(&self) -> Vec<ScrollHandle> {
        self.tables.iter().map(|t| t.scroll.clone()).collect()
    }

    /// The links drawn from now on are in table `table` (`None`: in none).
    pub(super) fn in_table(&self, table: Option<usize>) {
        self.in_table.set(table);
    }

    /// Table `table`'s scroll box `boxed` (holding `content`): when it scrolls it is a tab stop named `name` with a focus
    /// ring, and Left and Right scroll it ([`TABLE_STEP`] px a press).
    ///
    /// Only horizontal input scrolls it (Jonas 2026-12-07): the x part of a wheel or trackpad delta, or Shift with a
    /// vertical wheel. A vertical delta always goes on to the log. GPUI's own `overflow_x_scroll` turns a vertical wheel
    /// into a sideways scroll of a box that scrolls on x only, so the box clips (`overflow_x_hidden`) and scrolls here.
    pub(super) fn table_box(
        &self,
        table: usize,
        boxed: Div,
        name: String,
        content: Div,
    ) -> AnyElement {
        let selector = format!("message-table-{}-{table}", self.row);
        let mut el = boxed
            .id(ElementId::Name(format!("message-table-{table}").into()))
            .debug_selector(move || selector.clone())
            .overflow_x_hidden()
            .child(content);
        if let Some(TableState { focus, scroll, .. }) = self.tables.get(table) {
            let (handle, wheel) = (scroll.clone(), scroll.clone());
            el = el
                .track_scroll(scroll)
                .on_scroll(move |event, window, cx| {
                    let d = event.delta.pixel_delta(window.line_height());
                    let (dx, dy) = (f32::from(d.x), f32::from(d.y));
                    let (dx, rest) = if dx != 0.0 {
                        (dx, dy)
                    } else if event.modifiers.shift {
                        // Shift turns a vertical wheel sideways (the platforms' convention; X11 already does it).
                        (dy, 0.0)
                    } else {
                        return;
                    };
                    scroll_to(&wheel, f32::from(wheel.offset().x) + dx);
                    window.refresh();
                    if rest == 0.0 {
                        // All of it was the table's: the log would read a sideways delta as a vertical one.
                        cx.stop_propagation();
                    }
                })
                .track_focus(&focus.clone().tab_stop(self.tab))
                .a11y(Role::Group, name)
                .focus_visible(|s| s.shadow(focus_ring()))
                .on_key_down(move |event, window, cx| {
                    let k = &event.keystroke;
                    let dir = match k.key.as_str() {
                        "left" => 1.0,
                        "right" => -1.0,
                        _ => return,
                    };
                    if k.modifiers.modified() {
                        return;
                    }
                    cx.stop_propagation();
                    let at = f32::from(handle.offset().x) + dir * TABLE_STEP;
                    scroll_to(&handle, at);
                    window.refresh();
                });
        }
        el.into_any_element()
    }

    /// Table `table`'s horizontal scrollbar at `top` in the body, under a box `view` wide showing a table `width` wide:
    /// its thumb shows the scroll, and a press or drag on it scrolls the table (a press beside the thumb centres it there).
    pub(super) fn table_bar(&self, table: usize, top: f32, view: f32, width: f32) -> AnyElement {
        let Some(t) = self.tables.get(table) else {
            return bar(top, view, width, 0.0, None).into_any_element();
        };
        let (_, thumb_w) = thumb(view, width, 0.0);
        let selector = format!("message-table-bar-{}-{table}", self.row);
        let thumb_selector = format!("message-table-thumb-{}-{table}", self.row);
        let laid: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        // The thumb's left edge `x` px into the bar, as a scroll position.
        let to = move |scroll: &ScrollHandle, x: f32| {
            let travel = (view - thumb_w).max(1.0);
            scroll_to(scroll, -(x / travel) * (width - view).max(0.0));
        };
        let (down_laid, down_scroll, down_grab, down_focus) = (
            laid.clone(),
            t.scroll.clone(),
            t.grab.clone(),
            t.focus.clone(),
        );
        let (move_laid, move_scroll, move_grab, up_grab) = (
            laid.clone(),
            t.scroll.clone(),
            t.grab.clone(),
            t.grab.clone(),
        );
        let offset = f32::from(t.scroll.offset().x);
        bar(top, view, width, offset, Some(thumb_selector))
            .id(ElementId::Name(format!("message-table-bar-{table}").into()))
            .debug_selector(move || selector.clone())
            // The press is the bar's: the row does not take it, the table takes the focus (its arrow keys then scroll).
            .on_mouse_down(MouseButton::Left, move |event, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                down_focus.focus(window, cx);
                let x = f32::from(event.position.x - down_laid.get().origin.x);
                let (left, w) = thumb(view, width, f32::from(down_scroll.offset().x));
                let grab = if (left..=left + w).contains(&x) {
                    x - left
                } else {
                    w / 2.0
                };
                down_grab.set(Some(grab));
                to(&down_scroll, x - grab);
                window.refresh();
            })
            .child(
                canvas(
                    move |b, _, _| laid.set(b),
                    move |_, (), window, _| {
                        let (move_laid, move_scroll, move_grab) =
                            (move_laid.clone(), move_scroll.clone(), move_grab.clone());
                        window.on_mouse_event(move |event: &MouseMoveEvent, _, window, _| {
                            if let Some(grab) = move_grab.get()
                                && event.dragging()
                            {
                                let x = f32::from(event.position.x - move_laid.get().origin.x);
                                to(&move_scroll, x - grab);
                                window.refresh();
                            }
                        });
                        let up_grab = up_grab.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, _, _, _| {
                            up_grab.set(None);
                        });
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }

    /// A heading's node over its box (`top`, `height`; `width` wide): the role and level a reader navigates by.
    pub(super) fn heading(
        &self,
        n: usize,
        level: u8,
        name: String,
        top: f32,
        width: f32,
        height: f32,
    ) -> AnyElement {
        div()
            .id(ElementId::Name(format!("message-heading-{n}").into()))
            .absolute()
            .left(len(0.))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .a11y(Role::Heading, name)
            .aria_level(usize::from(level))
            .into_any_element()
    }

    /// Whether this row's code card `card` says "Copied".
    pub(super) fn copied(&self, card: usize, cx: &App) -> bool {
        self.ui.read(cx).links.copied(&self.row, card)
    }

    /// The press area over one line (`frag`) of link `link`, at (`x`, `top`) in the body, `width` by `height`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn hit(
        &self,
        link: usize,
        frag: usize,
        href: &SharedString,
        name: &SharedString,
        channel: Option<ChannelId>,
        person: Option<UserId>,
        x: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> AnyElement {
        let selector = format!("message-link-{}-{link}-{frag}", self.row);
        // The focus the card gives back when it closes: the pill's one stop.
        let opener = self.handles.get(link).cloned();
        let mut el = div()
            .id(ElementId::Name(format!("link-{link}-{frag}").into()))
            .debug_selector(move || selector.clone())
            .absolute()
            .left(px(x))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .cursor_pointer()
            // The press is the link's: the row and the log keep their focus (GPUI focuses on a press unless prevented).
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click({
                let (ui, href, opener) = (self.ui.clone(), href.clone(), opener.clone());
                // The pointer's click; the keyboard's Enter is the key handler's (a link takes no Space, as a browser's).
                move |e: &gpui::ClickEvent, window, cx| {
                    if e.is_keyboard() {
                        return;
                    }
                    cx.stop_propagation();
                    match (channel, person) {
                        (Some(channel), _) => open_channel(&ui, channel, cx),
                        (None, Some(user)) => {
                            let at = window.mouse_position();
                            open_person(&ui, user, at, opener.clone(), window, cx);
                        }
                        (None, None) => {
                            open(&href, cx);
                        }
                    }
                }
            });
        // A channel or person pill has no link menu (no address to copy or to open in a browser): its right-click is the
        // row's.
        if channel.is_none() && person.is_none() {
            el = el.on_mouse_down(MouseButton::Right, {
                let (ui, row, href) = (self.ui.clone(), self.row.clone(), href.clone());
                move |e, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    show_menu(&ui, &row, link, &href, e.position, false, cx);
                }
            });
        }
        if self.focused == Some(link)
            && let Some(table) = self.in_table.get().and_then(|t| self.tables.get(t))
            && table.revealed.get() != Some(link)
        {
            // A link newly focused in a table's hidden column scrolls the table to it, once.
            let (scroll, view) = (&table.scroll, f32::from(table.scroll.bounds().size.width));
            let at = f32::from(scroll.offset().x);
            if view > 0.0 {
                if x + at < 0.0 {
                    scroll_to(scroll, -x);
                } else if x + width + at > view {
                    scroll_to(scroll, view - (x + width));
                }
                table.revealed.set(Some(link));
            }
        }
        if self.focused == Some(link) {
            // The focus ring on every line the link is drawn on.
            el = el.rounded(radius::TAG).shadow(focus_ring());
        }
        if frag == 0
            && let Some(handle) = self.handles.get(link)
        {
            // The link's one keyboard stop is its first line; its bounds anchor the menu the keyboard opens.
            let laid: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::default();
            let record = laid.clone();
            let (ui, row, href_key) = (self.ui.clone(), self.row.clone(), href.clone());
            el = el
                .a11y(
                    if person.is_some() {
                        Role::Button
                    } else {
                        Role::Link
                    },
                    name.clone(),
                )
                .track_focus(&handle.clone().tab_stop(self.tab))
                .on_key_down(move |event, window, cx| {
                    let k = &event.keystroke;
                    if let Some(user) = person {
                        // A person's pill: Enter or Space opens the card beside the pill.
                        if (k.key == "enter" || k.key == "space") && !k.modifiers.modified() {
                            cx.stop_propagation();
                            let at = laid.get().map_or_else(
                                || window.mouse_position(),
                                crate::screens::members::key_anchor,
                            );
                            open_person(&ui, user, at, opener.clone(), window, cx);
                        }
                    } else if k.key == "enter" && !k.modifiers.modified() {
                        cx.stop_propagation();
                        match channel {
                            Some(channel) => open_channel(&ui, channel, cx),
                            None => {
                                open(&href_key, cx);
                            }
                        }
                    } else if channel.is_none() && opens_context_menu(k) {
                        cx.stop_propagation();
                        let at = laid.get().map_or_else(
                            || window.mouse_position(),
                            crate::screens::channel_list::keyboard_menu_at,
                        );
                        show_menu(&ui, &row, link, &href_key, at, true, cx);
                    }
                })
                .child(
                    canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {})
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full(),
                );
            #[cfg(feature = "automation")]
            {
                el = el.child(crate::automation::focus_probe(
                    super::id_of(&format!("message-link-{}-{link}", self.row), 0),
                    handle,
                ));
            }
        }
        el.into_any_element()
    }

    /// The code card `card`'s Copy button `button`, made to copy `code`.
    pub(super) fn copy_button(
        &self,
        button: Div,
        card: usize,
        label: &str,
        code: &str,
    ) -> AnyElement {
        let selector = format!("code-copy-{}-{card}", self.row);
        let code: SharedString = code.to_owned().into();
        let (ui, row, text) = (self.ui.clone(), self.row.clone(), code.clone());
        let (key_ui, key_row) = (self.ui.clone(), self.row.clone());
        let mut el = button
            .id(ElementId::Name(format!("code-copy-{card}").into()))
            .debug_selector(move || selector.clone())
            .a11y(Role::Button, label.to_owned())
            .cursor_pointer()
            // The press is the button's, as a link's is: the body under it starts no selection (Task 5). The button still
            // takes the focus as GPUI gives it on a press (its own focus listener runs after this one, so it is given here).
            .on_mouse_down(MouseButton::Left, {
                let focus = self.copy_handles.get(card).cloned();
                move |_, window, cx| {
                    if let Some(focus) = &focus {
                        window.focus(focus, cx);
                        window.prevent_default();
                    }
                    cx.stop_propagation();
                }
            })
            // The pointer's click; Enter and Space are the key handler's (one copy a press).
            .on_click(move |e: &gpui::ClickEvent, window, cx| {
                if e.is_keyboard() {
                    return;
                }
                cx.stop_propagation();
                copy_code(&ui, &row, card, &text, window, cx);
            })
            .focus_visible(|s| s.shadow(focus_ring()));
        if let Some(handle) = self.copy_handles.get(card) {
            el = el
                .track_focus(&handle.clone().tab_stop(self.tab))
                .on_key_down(move |event, window, cx| {
                    let k = &event.keystroke;
                    if matches!(k.key.as_str(), "enter" | "space") && !k.modifiers.modified() {
                        cx.stop_propagation();
                        copy_code(&key_ui, &key_row, card, &code, window, cx);
                    }
                });
        }
        el.into_any_element()
    }
}

/// How far Left and Right scroll a table: four columns of text.
const TABLE_STEP: f32 = 31.2;

/// The gap between a scrolling table and its scrollbar.
pub(super) const TABLE_BAR_GAP: f32 = 2.0;
/// A table scrollbar's height (its press area); the thumb is drawn [`TABLE_BAR_INSET`] in from its top and bottom.
pub(super) const TABLE_BAR: f32 = 8.0;
const TABLE_BAR_INSET: f32 = 1.0;
/// The shortest thumb, so a very wide table's stays easy to grab.
const TABLE_THUMB_MIN: f32 = 24.0;
/// The thumb's colour: `--fg-3` is at least 3:1 against the log's background, a row's hover and its active fill (WCAG
/// 1.4.11; the track is transparent, as the Mesh handoff's `::-webkit-scrollbar-track`).
const TABLE_THUMB: gpui::Hsla = dilla_desktop_ui::tokens::color::FG_3;

/// A scrollbar's thumb in a box `view` wide over content `width` wide scrolled to `offset` (0 or negative): its left
/// edge and width, in px from the bar's left.
fn thumb(view: f32, width: f32, offset: f32) -> (f32, f32) {
    let w = if width > 0.0 {
        (view * view / width).clamp(TABLE_THUMB_MIN.min(view), view)
    } else {
        view
    };
    let most = (width - view).max(0.0);
    let at = if most > 0.0 {
        (-offset / most).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (at * (view - w), w)
}

/// A table's scrollbar at `top`, its thumb at `offset` (the thumb has the automation selector `thumb_selector`). Drawn
/// only: [`Acts::table_bar`] makes it act.
pub(super) fn bar(
    top: f32,
    view: f32,
    width: f32,
    offset: f32,
    thumb_selector: Option<String>,
) -> Div {
    let (left, w) = thumb(view, width, offset);
    let mut knob = div();
    if let Some(s) = thumb_selector {
        knob = knob.debug_selector(move || s.clone());
    }
    div()
        .absolute()
        .left(len(0.))
        .top(px(top))
        .w(px(view))
        .h(px(TABLE_BAR))
        .child(
            knob.absolute()
                .left(px(left))
                .top(px(TABLE_BAR_INSET))
                .w(px(w))
                .h(px(TABLE_BAR - 2.0 * TABLE_BAR_INSET))
                .rounded_full()
                .bg(TABLE_THUMB),
        )
}

/// Scrolls `scroll` to `x` (px, 0 or negative), within its content.
fn scroll_to(scroll: &ScrollHandle, x: f32) {
    let most = f32::from(scroll.max_offset().x).max(0.0);
    scroll.set_offset(gpui::point(px(x.clamp(-most, 0.0)), Pixels::ZERO));
}

/// Code card `card` of row `row` copies `code`: the clipboard, "Copied" on the button, and the same word read out
/// (the web's status text is announced; WCAG 4.1.3).
fn copy_code(
    ui: &Entity<MessageUi>,
    row: &str,
    card: usize,
    code: &str,
    window: &mut Window,
    cx: &mut App,
) {
    cx.write_to_clipboard(ClipboardItem::new_string(code.to_owned()));
    ui.update(cx, |u, cx| copied(u, row, card, cx));
    dilla_desktop_ui::a11y::announce(t("shell.code.copied"), window, cx);
}

/// Code card `card` of row `row` says "Copied" for [`COPIED`], then Copy again (unless another copy came since).
fn copied(u: &mut MessageUi, row: &str, card: usize, cx: &mut Context<MessageUi>) {
    u.links.copies += 1;
    let seq = u.links.copies;
    u.links.copied = Some((row.to_owned(), card, seq));
    cx.notify();
    cx.spawn(async move |this, cx| {
        cx.background_executor().timer(COPIED).await;
        let _ = this.update(cx, |u, cx| {
            if u.links.copied.as_ref().is_some_and(|(_, _, s)| *s == seq) {
                u.links.copied = None;
                cx.notify();
            }
        });
    })
    .detach();
}

fn show_menu(
    ui: &Entity<MessageUi>,
    row: &str,
    link: usize,
    href: &SharedString,
    at: Point<Pixels>,
    keyboard: bool,
    cx: &mut App,
) {
    ui.update(cx, |u, cx| {
        u.links.menu = Some(LinkMenu {
            row: row.to_owned(),
            link,
            href: href.clone(),
            at,
            keyboard,
            preview: None,
        });
        cx.notify();
    });
}

/// The `link` of a menu that belongs to a link preview card: no link of the body is behind it.
const CARD: usize = usize::MAX;

/// A link preview card's menu (Open link, Copy link) for row `row`: the link menu with no link of the body behind it.
/// `keyboard` is the card's place among the row's cards when Shift+F10 or the Menu key opened it: closing it gives the
/// focus back to that card.
pub fn show_card_menu(
    ui: &Entity<MessageUi>,
    row: &str,
    url: &str,
    at: Point<Pixels>,
    keyboard: Option<usize>,
    cx: &mut App,
) {
    show_menu(
        ui,
        row,
        CARD,
        &SharedString::from(url.to_owned()),
        at,
        keyboard.is_some(),
        cx,
    );
    ui.update(cx, |u, _| {
        if let Some(m) = u.links.menu.as_mut() {
            m.preview = keyboard;
        }
    });
}

fn close_menu(ui: &Entity<MessageUi>, cx: &mut App) {
    ui.update(cx, |u, cx| {
        if u.links.menu.take().is_some() {
            cx.notify();
        }
    });
}

/// Row `row`'s open link menu, if the open one is its: Open link and Copy link at where it was asked for.
pub fn menu(ui: &Entity<MessageUi>, row: &str, cx: &App) -> Option<AnyElement> {
    let links = &ui.read(cx).links;
    let menu = links.menu.clone().filter(|m| m.row == row)?;
    let back = menu
        .keyboard
        .then(|| match menu.preview {
            Some(card) => links.previews.get(row).and_then(|h| h.get(card)).cloned(),
            None => links.focus.get(row).and_then(|h| h.get(menu.link)).cloned(),
        })
        .flatten();
    let items = vec![
        MenuItem::new(OPEN, t("messages.link.open")),
        MenuItem::new(COPY, t("messages.link.copy")),
    ];
    let (pick, change) = (ui.clone(), ui.clone());
    let href = menu.href.clone();
    Some(
        ActionMenu::new("link-menu", t("messages.link.menu"), items)
            .open(true)
            .at(menu.at)
            .no_trigger(back.as_ref())
            .on_select(move |id, _, cx| {
                close_menu(&pick, cx);
                match id {
                    OPEN => {
                        open(&href, cx);
                    }
                    COPY => cx.write_to_clipboard(ClipboardItem::new_string(href.to_string())),
                    _ => {}
                }
            })
            .on_open_change(move |open, _, cx| {
                if !open {
                    close_menu(&change, cx);
                }
            })
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    /// A short name ("Ada") is still a 24 by 24 px target (WCAG 2.2 SC 2.5.8), centred on the name; a wide one keeps its box.
    #[test]
    fn an_authors_press_area_is_a_whole_target() {
        assert_eq!(
            super::press_box((100.0, 40.0, 23.0, 19.0)),
            (99.5, 37.5, 24.0, 24.0)
        );
        assert_eq!(
            super::press_box((100.0, 40.0, 80.0, 19.0)),
            (100.0, 37.5, 80.0, 24.0)
        );
        assert_eq!(
            super::press_box((10.0, 8.0, 32.0, 32.0)),
            (10.0, 8.0, 32.0, 32.0)
        );
    }

    use super::*;

    /// Named links, in headings, lists and table cells too, are links: the link menu and the open action reach them.
    #[test]
    fn hrefs_include_named_links() {
        let parts = markdown::parse_markdown(
            "# [h](https://h.example/)\n- [i](https://i.example/)\n| [c](https://c.example/) |\n|---|\n| [d](https://d.example/) |\n[t](https://t.example/) https://u.example/",
            &|t| markdown::Pill {
                label: t.into(),
                me: false,
                broadcast: false,
                user: None,
                channel: None,
            },
            &markdown::no_emoji,
        );
        assert_eq!(
            hrefs(&parts, &Default::default())
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<&str>>(),
            [
                "https://h.example/",
                "https://i.example/",
                "https://c.example/",
                "https://d.example/",
                "https://t.example/",
                "https://u.example/"
            ]
        );
    }

    /// An `@person` pill of a member is one of a body's links, in reading order with addresses and `#channel` pills;
    /// `@everyone`, `@here`, a role, an unknown or removed person (no `user`) and a mention in a hidden spoiler are not.
    #[test]
    fn only_a_members_mention_is_a_person_link() {
        let who = UserId([7; 16]);
        let pill = |user: Option<String>, broadcast: bool| {
            Body::Mention(markdown::Pill {
                label: "@x".into(),
                me: false,
                broadcast,
                user,
                channel: None,
            })
        };
        let member = pill(Some(who.hex()), false);
        assert_eq!(
            hrefs(
                &[
                    Body::Link {
                        href: "https://a.example/".into()
                    },
                    member.clone()
                ],
                &Default::default()
            ),
            [SharedString::from("https://a.example/"), person_href(who)],
            "after the address, in reading order"
        );
        for (name, p) in [
            ("@everyone", pill(None, true)),
            ("@everyone with an id", pill(Some(who.hex()), true)),
            ("a role or an unknown person", pill(None, false)),
            ("a malformed id", pill(Some("zz".into()), false)),
        ] {
            assert!(hrefs(&[p], &Default::default()).is_empty(), "{name}");
        }
        let hidden = Body::Spoiler {
            index: 0,
            children: vec![member],
        };
        assert!(hrefs(std::slice::from_ref(&hidden), &HashSet::new()).is_empty());
        assert_eq!(
            hrefs(std::slice::from_ref(&hidden), &HashSet::from([0])).len(),
            1,
            "revealed, it is one"
        );
        assert_eq!(person_of(&who.hex()), Some(who));
    }

    #[test]
    fn a_body_counts_its_links_in_reading_order() {
        let parts = markdown::parse_markdown(
            "a https://a.example/ **b https://b.example/**\n> c https://c.example/",
            &|t| markdown::Pill {
                label: t.into(),
                me: false,
                broadcast: false,
                user: None,
                channel: None,
            },
            &markdown::no_emoji,
        );
        assert_eq!(
            hrefs(&parts, &Default::default())
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<&str>>(),
            [
                "https://a.example/",
                "https://b.example/",
                "https://c.example/"
            ]
        );
    }

    /// Fix round 1: a link's menu closes when its row is drawn with another address at that place (the message was
    /// edited) or with no text body (its editor is open); the same address keeps it open.
    #[gpui::test]
    fn an_edited_message_closes_its_link_menu(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let menu = || {
                Some(LinkMenu {
                    row: "m1".into(),
                    link: 0,
                    href: "https://a.example/".into(),
                    at: Point::default(),
                    keyboard: false,
                    preview: None,
                })
            };
            let mut links = LinkUi {
                menu: menu(),
                ..LinkUi::default()
            };
            links.row("m1", &["https://a.example/".into()], 0, cx);
            assert!(links.menu_open(), "the same address keeps it");
            links.row("m2", &[], 0, cx);
            assert!(links.menu_open(), "another row's draw leaves it");
            links.row("m1", &["https://b.example/".into()], 0, cx);
            assert!(!links.menu_open(), "an edited address closes it");
            links.menu = menu();
            links.row("m1", &[], 0, cx);
            assert!(!links.menu_open(), "a link gone closes it");
            links.menu = menu();
            links.no_body("m1");
            assert!(!links.menu_open(), "the editor closes it");
        });
    }

    #[test]
    fn only_the_address_a_link_shows_opens() {
        // `open` needs an App; its rule is safe_link's fixed point.
        for (href, ok) in [
            ("https://example.com/a", true),
            ("mailto:ada@example.com", true),
            ("https://example.com", false),
            ("javascript:alert(1)", false),
            ("https://user:pw@example.com/", false),
            ("file:///etc/passwd", false),
        ] {
            assert_eq!(
                markdown::safe_link(href).as_deref() == Some(href),
                ok,
                "{href}"
            );
        }
    }

    /// A table scrollbar's thumb is the box's share of the table, at the scroll's share of the travel.
    #[test]
    fn the_thumb_shows_the_scroll() {
        assert_eq!(
            thumb(300.0, 600.0, 0.0),
            (0.0, 150.0),
            "half the table shows"
        );
        assert_eq!(
            thumb(300.0, 600.0, -300.0),
            (150.0, 150.0),
            "scrolled to the end"
        );
        assert_eq!(thumb(300.0, 600.0, -150.0), (75.0, 150.0));
        let (_, w) = thumb(300.0, 30_000.0, 0.0);
        assert_eq!(
            w, TABLE_THUMB_MIN,
            "a very wide table's thumb stays grabbable"
        );
        assert_eq!(thumb(300.0, 30_000.0, -29_700.0).0, 300.0 - TABLE_THUMB_MIN);
    }

    /// WCAG 1.4.11: the thumb keeps 3:1 against every fill a message row is drawn on (the track is transparent).
    #[test]
    fn the_thumb_contrasts_with_the_row() {
        use dilla_desktop_ui::tokens::color;
        fn over(fg: gpui::Hsla, bg: gpui::Hsla) -> gpui::Rgba {
            let (f, b) = (gpui::Rgba::from(fg), gpui::Rgba::from(bg));
            let mix = |x: f32, y: f32| x * f.a + y * (1.0 - f.a);
            gpui::Rgba {
                r: mix(f.r, b.r),
                g: mix(f.g, b.g),
                b: mix(f.b, b.b),
                a: 1.0,
            }
        }
        fn luminance(c: gpui::Rgba) -> f32 {
            let lin = |v: f32| {
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
        }
        let thumb = luminance(gpui::Rgba::from(TABLE_THUMB));
        for (name, fill) in [
            ("bg", over(color::BG, color::BG)),
            ("bg-3 (hover, focused)", over(color::BG_3, color::BG)),
            (
                "accent-faint (replying)",
                over(color::ACCENT_FAINT, color::BG),
            ),
            ("warn-soft (mention)", over(color::WARN_SOFT, color::BG)),
            (
                "accent-flash (jumped to)",
                over(color::ACCENT_FLASH, color::BG),
            ),
        ] {
            let l = luminance(fill);
            let ratio = (thumb.max(l) + 0.05) / (thumb.min(l) + 0.05);
            assert!(ratio >= 3.0, "{name}: {ratio:.2}:1");
        }
    }
}
