//! The link preview card (2026-12-16-emoji-and-link-previews-design.md § 5), beside the file card: the host, the title
//! (two lines), the description (three lines) and a square picture on the right, on a surface with a rule on its left.
//! It draws what it is given; `screens::messages::previews` cleans the text and decides which card shows. The whole
//! card is one focusable link; the composer's draft card adds a column for its remove button ([`DRAFT_WIDTH`]).

use std::sync::Arc;

use gpui::{
    AnyElement, App, Bounds, FocusHandle, Image, InteractiveElement, IntoElement, MouseButton,
    ObjectFit, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled,
    Window, canvas, div, prelude::FluentBuilder as _, px,
};

use super::OnClick;
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::{self, LedgeKind, LedgeShape};
use crate::metrics::focus_ring;
use crate::picture::rounded_picture;
use crate::text::{line, line_height, wrap_clamped};
use crate::tokens::{color, preview, radius, text};

/// The title shows at most this many lines, the description this many.
pub const TITLE_LINES: usize = 2;
pub const DESCRIPTION_LINES: usize = 3;
/// The card's padding and the gap between its text and its picture.
const PAD_Y: f32 = 10.0;
const PAD_X: f32 = 12.0;
const GAP: f32 = 12.0;
/// The line height of every line of the card.
const LEADING: f32 = 1.35;
/// The composer's draft card: the sent card and a column of its own for the remove button.
pub const DRAFT_WIDTH: Pixels = px(464.0);
/// What the draft card has over the sent one: 2 of gap, the button's 24 and [`DISMISS_INSET`] to the edge.
const DRAFT_EXTRA: f32 = 32.0;
/// The remove button's side.
const DISMISS: f32 = 24.0;
/// How far in from the surface's top and right edges the remove button sits (board S02).
const DISMISS_INSET: f32 = 6.0;
/// The free room above the card's top edge that its ledge reports (the gap above it in a message).
const EMBED_ROOM: f32 = 8.0;

/// What a right-click (or Shift+F10, or the Menu key) on the card asks for: where, and whether the keyboard asked.
pub type OnMenu = std::rc::Rc<dyn Fn(Point<Pixels>, bool, &mut Window, &mut App) + 'static>;

/// What the card is made of. `image` is a picture the caller has already checked (JPEG or WebP).
pub struct LinkCard {
    pub id: SharedString,
    /// The card's name for a screen reader: "Link preview: {title}, {host}".
    pub name: SharedString,
    pub host: SharedString,
    pub title: SharedString,
    pub description: SharedString,
    pub image: Option<Arc<Image>>,
    pub on_open: OnClick,
    pub on_menu: Option<OnMenu>,
    /// The draft card's remove button: its name, its focus handle (kept by the caller, so the focus can be moved to the
    /// next card's) and what it does.
    pub on_dismiss: Option<(SharedString, FocusHandle, OnClick)>,
    /// The width of the column the draft card is in, once known: in a narrow one its text is wrapped for what is left
    /// (board S06-900). A message's card has none.
    pub column: Option<Pixels>,
    /// A message's card: its focus handle, kept by the caller per row, and whether it is a tab stop (the focus is in its
    /// row). `None` (the composer's draft card) makes it a plain stop of its own.
    pub focus: Option<(FocusHandle, bool)>,
}

/// The width of the text column of a card `card` wide, with or without a picture.
fn text_width(card: f32, image: bool) -> f32 {
    let w = card - f32::from(preview::RULE) - 2.0 * PAD_X;
    if image {
        w - f32::from(preview::IMAGE) - GAP
    } else {
        w
    }
}

/// How many lines the title and the description take in a card with or without a picture.
pub fn line_counts(title: &str, description: &str, image: bool) -> (usize, usize) {
    line_counts_at(f32::from(preview::WIDTH), title, description, image)
}

fn line_counts_at(card: f32, title: &str, description: &str, image: bool) -> (usize, usize) {
    let w = text_width(card, image);
    let n = |t: &str, size, max| {
        if t.is_empty() {
            0
        } else {
            wrap_clamped(t, size, w, max).len()
        }
    };
    (
        n(title, text::MD, TITLE_LINES),
        n(description, text::SM, DESCRIPTION_LINES),
    )
}

/// The card's height: its padding around its text, or its picture when that is taller.
pub fn height(title: &str, description: &str, image: bool) -> f32 {
    height_at(f32::from(preview::WIDTH), title, description, image)
}

fn height_at(card: f32, title: &str, description: &str, image: bool) -> f32 {
    let (t, d) = line_counts_at(card, title, description, image);
    let host = line_height(text::SM, LEADING);
    let body = host
        + t as f32 * line_height(text::MD, LEADING)
        + d as f32 * line_height(text::SM, LEADING);
    let inner = if image {
        body.max(f32::from(preview::IMAGE))
    } else {
        body
    };
    2.0 * PAD_Y + inner
}

/// The card, and its height.
pub fn link_card(card: LinkCard) -> (AnyElement, f32) {
    let has_image = card.image.is_some();
    let full = f32::from(preview::WIDTH);
    let width = card
        .column
        .map_or(full, |c| (f32::from(c) - DRAFT_EXTRA).clamp(0.0, full));
    let h = height_at(width, &card.title, &card.description, has_image);
    let w = text_width(width, has_image);
    let mut column = div().flex_1().min_w_0().flex().flex_col().child(
        line(
            card.host.clone(),
            text::SM,
            line_height(text::SM, LEADING),
            color::FG_3,
        )
        .ellipsis(),
    );
    for l in wrap_clamped(&card.title, text::MD, w, TITLE_LINES) {
        if !card.title.is_empty() {
            column = column.child(
                line(l, text::MD, line_height(text::MD, LEADING), color::FG_LINK).ellipsis(),
            );
        }
    }
    for l in wrap_clamped(&card.description, text::SM, w, DESCRIPTION_LINES) {
        if !card.description.is_empty() {
            column = column
                .child(line(l, text::SM, line_height(text::SM, LEADING), color::FG_2).ellipsis());
        }
    }
    let side = f32::from(preview::IMAGE);
    let probe = card.id.clone();
    let mut el = div()
        .id(gpui::ElementId::Name(card.id.clone()))
        .debug_selector(move || probe.to_string())
        .relative()
        .flex()
        .flex_none()
        .gap(px(GAP))
        .w(px(width))
        // In the draft card it gives way to a narrow column; its remove button does not.
        .when(card.on_dismiss.is_some(), |el| {
            el.flex_shrink(1.0).min_w_0()
        })
        .h(px(h))
        .py(px(PAD_Y))
        .pr(px(PAD_X))
        .pl(px(PAD_X + f32::from(preview::RULE)))
        .bg(color::SURFACE_2)
        .rounded(radius::MD)
        .overflow_hidden()
        .a11y(Role::Link, card.name.clone())
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        // The rule down the left edge.
        .child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(preview::RULE)
                .bg(color::HAIRLINE_2),
        )
        .child(column);
    // Seasonal effects: the card's top edge is an embed ledge (a link card's corner is `--r-md`, 6). The draft card's
    // is its whole surface's, below.
    let edge = || {
        ledge::ledge(
            LedgeKind::Embed,
            LedgeShape::Rounded(radius::MD),
            px(EMBED_ROOM),
            0,
        )
    };
    if card.on_dismiss.is_none() {
        el = el.child(edge());
    }
    if let Some(image) = card.image {
        el = el.child(
            div()
                .flex_none()
                .size(px(side))
                .rounded(radius::MD)
                .overflow_hidden()
                .child(rounded_picture(
                    image,
                    radius::MD,
                    px(0.0),
                    ObjectFit::Cover,
                )),
        );
    }
    el = match &card.focus {
        Some((handle, tab)) => el.track_focus(&handle.clone().tab_stop(*tab)),
        None => el.tab_index(0),
    };
    let on_open = card.on_open;
    el = el.on_click(move |e, w, cx| on_open(e, w, cx));
    if let Some(menu) = card.on_menu {
        // The card's bounds anchor the menu the keyboard opens, as a row's does (8px in, under it).
        let laid: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>> = std::rc::Rc::default();
        let record = laid.clone();
        let keys = menu.clone();
        el = el
            .on_mouse_down(MouseButton::Right, move |e, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                menu(e.position, false, window, cx);
            })
            .on_key_down(move |event, window, cx| {
                let k = &event.keystroke;
                let m = &k.modifiers;
                if crate::roving::opens_context_menu(k) && !(m.alt || m.control || m.platform) {
                    cx.stop_propagation();
                    let at = laid.get().map_or_else(
                        || window.mouse_position(),
                        |b| gpui::point(b.origin.x + px(8.0), b.bottom()),
                    );
                    keys(at, true, window, cx);
                }
            })
            .child(
                canvas(move |b, _, _| record.set(Some(b)), |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            );
    }
    // The draft card: one surface holding two siblings, the link and its remove button (a button never sits inside a
    // link). The button has a column of its own at the top right, so it lies over nothing (boards S02 to S06).
    let Some((label, focus, on_dismiss)) = card.on_dismiss else {
        return (el.into_any_element(), h);
    };
    let probe = format!("{}-dismiss", card.id);
    let by_key = on_dismiss.clone();
    let dismiss = div()
        .id(gpui::ElementId::Name(format!("{}-dismiss", card.id).into()))
        .debug_selector(move || probe.clone())
        .flex_none()
        .mt(px(DISMISS_INSET))
        .ml(px(DRAFT_EXTRA - DISMISS - DISMISS_INSET))
        .mr(px(DISMISS_INSET))
        .size(px(DISMISS))
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::MD)
        .a11y(Role::Button, label)
        .track_focus(&focus.tab_stop(true))
        .cursor_pointer()
        .hover(|s| s.bg(color::SURFACE_HI))
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
        .on_click(move |e, w, cx| {
            cx.stop_propagation();
            on_dismiss(e, w, cx);
        })
        .on_key_down(move |event, w, cx| {
            let k = &event.keystroke;
            // "backspace" is the key a Mac laptop labels delete. A held key removes one card, not the next ones too.
            if matches!(k.key.as_str(), "delete" | "backspace") && !k.modifiers.modified() {
                cx.stop_propagation();
                if !event.is_held {
                    by_key(&gpui::ClickEvent::default(), w, cx);
                }
            }
        })
        .child(Icon::new(IconName::X).size(px(12.0)).color(color::FG_2));
    let probe = format!("{}-group", card.id);
    let group = div()
        .id(gpui::ElementId::Name(format!("{}-group", card.id).into()))
        .debug_selector(move || probe.clone())
        .relative()
        .flex()
        .flex_none()
        .items_start()
        .w(DRAFT_WIDTH)
        .max_w_full()
        .h(px(h))
        .bg(color::SURFACE_2)
        .rounded(radius::MD)
        .a11y(Role::Group, card.name.clone())
        .child(el)
        .child(dismiss)
        .child(edge());
    (group.into_any_element(), h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_with_a_picture_is_at_least_as_tall_as_it() {
        let h = height("A title", "", true);
        assert!(h >= f32::from(preview::IMAGE) + 2.0 * PAD_Y);
    }

    #[test]
    fn the_title_takes_two_lines_and_the_description_three_at_most() {
        let long = "word ".repeat(200);
        assert_eq!(line_counts(&long, &long, true), (2, 3));
        assert_eq!(line_counts("short", "", false), (1, 0));
    }

    fn card_with(focus: Option<(gpui::FocusHandle, bool)>, menu: OnMenu) -> LinkCard {
        LinkCard {
            id: "card".into(),
            name: "Link preview: T, h".into(),
            host: "h".into(),
            title: "T".into(),
            description: "".into(),
            image: None,
            on_open: std::rc::Rc::new(|_, _, _| {}),
            on_menu: Some(menu),
            on_dismiss: None,
            column: None,
            focus,
        }
    }

    /// Final fixes D9: a message's card is a tab stop only while the focus is in its row (its handle is the row's, kept
    /// by the caller), and Shift+F10 or the Menu key on it opens its menu as from the keyboard, under the card.
    #[gpui::test]
    fn a_card_is_a_row_scoped_stop_and_the_keyboard_opens_its_menu(cx: &mut gpui::TestAppContext) {
        use std::cell::RefCell;
        use std::rc::Rc;
        type Asked = Rc<RefCell<Vec<(Point<Pixels>, bool)>>>;
        struct Host(gpui::FocusHandle, Asked);
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let record = self.1.clone();
                let menu: OnMenu = Rc::new(move |at, keyboard, _, _| {
                    record.borrow_mut().push((at, keyboard));
                });
                div()
                    .size_full()
                    .child(link_card(card_with(Some((self.0.clone(), true)), menu)).0)
            }
        }
        let asked: Asked = Rc::default();
        let handle = cx.update(|cx| cx.focus_handle());
        let (h, record) = (handle.clone(), asked.clone());
        let (_, vcx) = cx.add_window_view(|_, _| Host(h, record));
        vcx.update(|window, cx| window.focus(&handle, cx));
        vcx.run_until_parked();
        let card = vcx.debug_bounds("card").expect("drawn");
        vcx.simulate_keystrokes("shift-f10");
        vcx.simulate_keystrokes("menu");
        let asked = asked.borrow().clone();
        assert_eq!(asked.len(), 2, "both keys open the menu");
        assert!(asked.iter().all(|(at, keyboard)| *keyboard
            && *at == gpui::point(card.origin.x + px(8.0), card.bottom())));
        vcx.update(|window, _| {
            assert!(
                handle.is_focused(window),
                "the caller's handle is the card's stop"
            );
        });
    }

    /// Draws `cards` in a column `width` wide.
    fn column(
        cx: &mut gpui::TestAppContext,
        width: f32,
        cards: fn(&mut App) -> Vec<LinkCard>,
    ) -> &mut gpui::VisualTestContext {
        struct Column(f32, fn(&mut App) -> Vec<LinkCard>);
        impl gpui::Render for Column {
            fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
                div()
                    .w(px(self.0))
                    .flex()
                    .flex_col()
                    .children((self.1)(cx).into_iter().map(|c| link_card(c).0))
            }
        }
        let (_, vcx) = cx.add_window_view(move |_, _| Column(width, cards));
        vcx.run_until_parked();
        vcx
    }

    const LONG_TITLE: &str =
        "Longship rota for the autumn voyages: who rows, who steers and who brings it";

    fn sent(id: &'static str, image: bool) -> LinkCard {
        let mut card = card_with(None, std::rc::Rc::new(|_, _, _, _| {}));
        card.id = id.into();
        card.title = LONG_TITLE.into();
        card.description = "The crew list for every Saturday until the ice comes.".into();
        card.image = image.then(|| Arc::new(Image::from_bytes(gpui::ImageFormat::Jpeg, vec![0])));
        card.on_menu = None;
        card
    }

    fn draft(id: &'static str, image: bool, cx: &mut App) -> LinkCard {
        let mut card = sent(id, image);
        card.on_dismiss = Some((
            "Remove preview".into(),
            cx.focus_handle(),
            std::rc::Rc::new(|_, _, _| {}),
        ));
        card
    }

    #[gpui::test]
    fn a_draft_cards_text_wraps_like_the_sent_card(cx: &mut gpui::TestAppContext) {
        assert_eq!(
            f32::from(DRAFT_WIDTH),
            f32::from(preview::WIDTH) + DRAFT_EXTRA
        );
        assert_eq!(line_counts(LONG_TITLE, "", true).0, 2, "a two-line title");
        let vcx = column(cx, 800.0, |cx| {
            vec![
                sent("sent", false),
                draft("draft", false, cx),
                sent("sent-pic", true),
                draft("draft-pic", true, cx),
            ]
        });
        for (of_sent, of_draft, group) in [
            ("sent", "draft", "draft-group"),
            ("sent-pic", "draft-pic", "draft-pic-group"),
        ] {
            let sent = vcx.debug_bounds(of_sent).expect("the sent card");
            let draft = vcx.debug_bounds(of_draft).expect("the draft card");
            let group = vcx.debug_bounds(group).expect("the draft card and its x");
            // The same width is the same wrap: `text_width` knows of nothing else. A pixel of height is the snap of
            // a fractional height at another y.
            assert_eq!(draft.size.width, sent.size.width, "{of_draft}");
            assert!(
                (draft.size.height - sent.size.height).abs() <= px(1.0),
                "{of_draft}"
            );
            assert_eq!(group.size.width, DRAFT_WIDTH, "{of_draft}");
            assert!(
                (group.size.height - sent.size.height).abs() <= px(1.0),
                "{of_draft}"
            );
        }
    }

    #[gpui::test]
    fn the_x_covers_nothing(cx: &mut gpui::TestAppContext) {
        let vcx = column(cx, 800.0, |cx| vec![draft("draft", true, cx)]);
        let card = vcx.debug_bounds("draft").expect("the card");
        let x = vcx.debug_bounds("draft-dismiss").expect("its x");
        assert!(!card.intersects(&x), "{card:?} meets {x:?}");
        assert_eq!(x.size, gpui::size(px(24.0), px(24.0)));
        // Board S02: 6 in from the card's top and right edges.
        let group = vcx.debug_bounds("draft-group").expect("the surface");
        assert_eq!(x.top() - group.top(), px(6.0));
        assert_eq!(group.right() - x.right(), px(6.0));
    }

    #[gpui::test]
    fn a_narrow_column_shrinks_the_card_not_the_x(cx: &mut gpui::TestAppContext) {
        let vcx = column(cx, 360.0, |cx| vec![draft("draft", true, cx)]);
        let group = vcx.debug_bounds("draft-group").expect("the surface");
        let card = vcx.debug_bounds("draft").expect("the card");
        let x = vcx.debug_bounds("draft-dismiss").expect("its x");
        assert_eq!(group.size.width, px(360.0));
        assert_eq!(x.size, gpui::size(px(24.0), px(24.0)));
        assert!(x.right() <= group.right(), "{x:?} inside {group:?}");
        assert!(card.right() <= x.left(), "{card:?} left of {x:?}");
    }

    /// Board S06-900: in a column too narrow for it, the draft card's text is wrapped again for the width it has.
    #[gpui::test]
    fn a_narrow_column_rewraps_the_draft_card(cx: &mut gpui::TestAppContext) {
        const TITLE: &str = "Longship rota for the autumn voyages: who rows";
        fn narrow(cx: &mut App) -> Vec<LinkCard> {
            let mut card = draft("draft", false, cx);
            card.title = TITLE.into();
            card.column = Some(px(360.0));
            vec![card]
        }
        assert_eq!(
            line_counts(TITLE, "", false).0,
            1,
            "one line in the full card"
        );
        let mut full = sent("sent", false);
        full.title = TITLE.into();
        let full = link_card(full).1;
        let vcx = column(cx, 360.0, narrow);
        let group = vcx.debug_bounds("draft-group").expect("the surface");
        let more = line_height(text::MD, LEADING);
        assert!(
            f32::from(group.size.height) >= full + more - 1.0,
            "{group:?} holds a second title line over {full}"
        );
    }

    #[test]
    fn a_card_is_never_wider_than_the_token() {
        assert_eq!(f32::from(preview::WIDTH), 432.0);
        assert!(text_width(432.0, true) < text_width(432.0, false));
    }
}
