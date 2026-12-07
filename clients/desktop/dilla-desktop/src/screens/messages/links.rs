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
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, ElementId, Entity, FocusHandle,
    InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Pixels, Point,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div,
    px,
};

use dilla_desktop_ui::a11y::{Accessible as _, Role};
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::roving::opens_context_menu;
use dilla_desktop_ui::tokens::radius;

use super::css::len;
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
}

/// One scrolling table's keyboard state: its focus stop, its scroll position, and the link last scrolled into view.
#[derive(Clone)]
struct TableState {
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The focused link the table was last scrolled to: it is scrolled to once, when the focus arrives, so a scroll by
    /// the pointer afterwards stays.
    revealed: Rc<Cell<Option<usize>>>,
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
        if self.menu.as_ref().is_some_and(|m| !order.contains(&m.row)) {
            self.menu = None;
        }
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
            .is_some_and(|m| m.row == row && hrefs.get(m.link) != Some(&m.href))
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

/// The addresses of the links `parts` hold, in reading order (quotes and formatting included).
pub fn hrefs(parts: &[Body]) -> Vec<SharedString> {
    fn walk(parts: &[Body], out: &mut Vec<SharedString>) {
        for p in parts {
            match p {
                Body::Link { href } => out.push(href.clone().into()),
                Body::NamedLink { href, .. } => out.push(href.clone().into()),
                Body::Strong(c) | Body::Em(c) | Body::Strike(c) | Body::Quote(c) => walk(c, out),
                Body::Heading { children, .. } => walk(children, out),
                Body::List { items, .. } => {
                    for item in items {
                        walk(&item.children, out);
                        walk(
                            item.nested.as_deref().map_or(&[], std::slice::from_ref),
                            out,
                        );
                    }
                }
                Body::Table { head, rows } => {
                    for cell in head.iter().chain(rows.iter().flatten()) {
                        walk(cell, out);
                    }
                }
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(parts, &mut out);
    out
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
        let (hrefs, cards) = (hrefs(parts), cards(parts));
        let (handles, copy_handles) = ui.update(cx, |u, cx| u.links.row(row, &hrefs, cards, cx));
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
        }
    }

    /// The links drawn from now on are in table `table` (`None`: in none).
    pub(super) fn in_table(&self, table: Option<usize>) {
        self.in_table.set(table);
    }

    /// Table `table`'s scroll box `boxed` (holding `content`): when it scrolls it is a tab stop named `name` with a focus
    /// ring, and Left and Right scroll it ([`TABLE_STEP`] px a press).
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
            .overflow_x_scroll()
            .child(content);
        if let Some(TableState { focus, scroll, .. }) = self.tables.get(table) {
            let handle = scroll.clone();
            el = el
                .track_scroll(scroll)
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
        x: f32,
        top: f32,
        width: f32,
        height: f32,
    ) -> AnyElement {
        let selector = format!("message-link-{}-{link}-{frag}", self.row);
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
                let href = href.clone();
                // The pointer's click; the keyboard's Enter is the key handler's (a link takes no Space, as a browser's).
                move |e: &gpui::ClickEvent, _, cx| {
                    if e.is_keyboard() {
                        return;
                    }
                    cx.stop_propagation();
                    open(&href, cx);
                }
            })
            .on_mouse_down(MouseButton::Right, {
                let (ui, row, href) = (self.ui.clone(), self.row.clone(), href.clone());
                move |e, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    show_menu(&ui, &row, link, &href, e.position, false, cx);
                }
            });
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
                .a11y(Role::Link, name.clone())
                .track_focus(&handle.clone().tab_stop(self.tab))
                .on_key_down(move |event, window, cx| {
                    let k = &event.keystroke;
                    if k.key == "enter" && !k.modifiers.modified() {
                        cx.stop_propagation();
                        open(&href_key, cx);
                    } else if opens_context_menu(k) {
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
        });
        cx.notify();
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
        .then(|| links.focus.get(row).and_then(|h| h.get(menu.link)).cloned())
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
            },
        );
        assert_eq!(
            hrefs(&parts)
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

    #[test]
    fn a_body_counts_its_links_in_reading_order() {
        let parts = markdown::parse_markdown(
            "a https://a.example/ **b https://b.example/**\n> c https://c.example/",
            &|t| markdown::Pill {
                label: t.into(),
                me: false,
                broadcast: false,
                user: None,
            },
        );
        assert_eq!(
            hrefs(&parts)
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
}
