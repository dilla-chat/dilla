//! A message inside the thread pane (ThreadPane.css, Ruling AL, the prototype's thread messages): no time gutter, a 26px
//! avatar and 10px beside it the name (12px 700, always `--fg`) and its time (10px `--fg-faint`) over the 12.5px
//! `--fg-body` text. A follow-up by the same person within the grouping window has no avatar and no head.

use gpui::{
    ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString, Styled,
    div, px,
};

use crate::components::avatar::{colour_of, gone_disc, gone_icon, initials_of};
use crate::components::tag::{Tag, TagKind, look};
use crate::text::{Face, chromium_baseline, line, line_height, paragraph};
use crate::tokens::{color, font, radius, text};

/// The avatar's box and the gap beside it (`grid-template-columns: 1.625rem minmax(0, 1fr)`, `column-gap: 10px`).
pub const AVATAR: f32 = 26.0;
pub const COLUMN_GAP: f32 = 10.0;
/// The log's padding (`.d-thread-pane .d-message-log { padding: 12px 14px 6px }`), and the root's 14px.
pub const SIDE: f32 = 14.0;
/// Between two messages by different people (`.d-message-row + .d-message-row:not([data-grouped]) { margin-top: 12px }`).
pub const ROW_GAP: f32 = 12.0;
/// A follow-up's `padding: 2px 0 0`.
pub const FOLLOW_PAD: f32 = 2.0;
/// The head's gap between the name and the time (`.d-message-row__head { gap: 0.5rem }`), and the main grid's 1px gap.
const HEAD_GAP: f32 = 8.0;
const MAIN_GAP: f32 = 1.0;

/// The measures of a row that differ between the panes that draw one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RowSizes {
    pub avatar: f32,
    /// Between the avatar and the text.
    pub column_gap: f32,
    /// Over a row by somebody else than the one before.
    pub row_gap: f32,
    /// Over a follow-up.
    pub follow_pad: f32,
}

/// A thread's.
pub const THREAD: RowSizes = RowSizes {
    avatar: AVATAR,
    column_gap: COLUMN_GAP,
    row_gap: ROW_GAP,
    follow_pad: FOLLOW_PAD,
};

/// The chat of a call's (voice room, board States-Chat).
pub const CALL: RowSizes = RowSizes {
    avatar: 22.0,
    column_gap: 8.0,
    row_gap: 8.0,
    follow_pad: 1.0,
};

impl RowSizes {
    /// The text column's width in a pane `pane_width` wide, `side` in from each edge.
    pub fn body_width(&self, pane_width: f32, side: f32) -> f32 {
        pane_width - 2.0 * side - self.avatar - self.column_gap
    }
}

/// The text columns' width in a pane `pane_width` wide.
pub fn body_width(pane_width: f32) -> f32 {
    THREAD.body_width(pane_width, SIDE)
}

fn name_line() -> f32 {
    crate::text::root_line_height(text::UI)
}
fn time_line() -> f32 {
    crate::text::root_line_height(text::MICRO)
}
/// The body's line height, for a caller that maps the paragraph.
pub fn body_line() -> f32 {
    line_height(BODY_SIZE, 1.5)
}

/// The body's text size.
pub const BODY_SIZE: gpui::Pixels = text::SM;

/// The head's box and where the name and the time sit in it: a flex row aligned on the baseline, so the box is as high as
/// the taller ascent plus the deeper descent.
fn head() -> (f32, f32, f32) {
    let (name_h, time_h) = (name_line(), time_line());
    let name_base = chromium_baseline(Face::Mono, f32::from(text::UI), name_h);
    let time_base = chromium_baseline(Face::Mono, f32::from(text::MICRO), time_h);
    let above = name_base.max(time_base);
    let below = (name_h - name_base).max(time_h - time_base);
    (above + below, above - name_base, above - time_base)
}

/// The head's baseline from its top.
fn head_base() -> (f32, f32, f32) {
    let (name_h, time_h) = (name_line(), time_line());
    let name_base = chromium_baseline(Face::Mono, f32::from(text::UI), name_h);
    let time_base = chromium_baseline(Face::Mono, f32::from(text::MICRO), time_h);
    (name_base.max(time_base), name_base, time_base)
}

/// A row's height with `lines` body lines (without the gap above it).
pub fn row_height(grouped: bool, lines: usize) -> f32 {
    let body = lines as f32 * body_line();
    if grouped {
        FOLLOW_PAD + body
    } else {
        head().0 + MAIN_GAP + body
    }
}

/// How a row is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThreadRowKind {
    #[default]
    Ok,
    /// Queued or in flight: `--fg-2`.
    Pending,
    /// The send failed: `--danger`.
    Failed,
    /// A note in the body's place (deleted, cannot be read): italic-toned `--fg-3`.
    Note,
}

#[derive(IntoElement)]
pub struct ThreadRow {
    id: ElementId,
    author: SharedString,
    time: SharedString,
    body: SharedString,
    grouped: bool,
    spaced: bool,
    kind: ThreadRowKind,
    bot: bool,
    gone: bool,
    width: f32,
    /// What stands in the body's place (the inline message editor while the message is edited).
    replace_body: Option<gpui::AnyElement>,
    /// What is drawn under the body (a poll's card) and its height.
    extra: Option<(gpui::AnyElement, f32)>,
    /// What is drawn behind the body's lines, over the body's box.
    underlay: Option<gpui::AnyElement>,
    sizes: RowSizes,
    /// What stands in the place of the initials.
    avatar: Option<gpui::AnyElement>,
}

impl ThreadRow {
    pub fn new(
        id: impl Into<ElementId>,
        author: impl Into<SharedString>,
        time: impl Into<SharedString>,
        body: impl Into<SharedString>,
        pane_width: f32,
    ) -> Self {
        Self {
            id: id.into(),
            author: author.into(),
            time: time.into(),
            body: body.into(),
            grouped: false,
            spaced: false,
            kind: ThreadRowKind::Ok,
            bot: false,
            gone: false,
            width: body_width(pane_width),
            replace_body: None,
            extra: None,
            underlay: None,
            sizes: THREAD,
            avatar: None,
        }
    }

    pub fn sizes(mut self, sizes: RowSizes) -> Self {
        self.sizes = sizes;
        self
    }

    /// Draws `avatar` in the place of the author's initials; as large as the row's sizes say.
    pub fn avatar(mut self, avatar: impl IntoElement) -> Self {
        self.avatar = Some(avatar.into_any_element());
        self
    }

    /// Draws `element` behind the body's lines, over the body's box (the selection fill, the geometry recorder and the
    /// press handlers of the thread pane's selection). Ignored when the body is replaced (the editor).
    pub fn underlay(mut self, element: impl IntoElement) -> Self {
        self.underlay = Some(element.into_any_element());
        self
    }

    /// Draws `element` in the body's place (MessageItem's `editor`: the message being edited).
    pub fn replace_body(mut self, element: impl IntoElement) -> Self {
        self.replace_body = Some(element.into_any_element());
        self
    }

    /// Draws `element`, `height` high, under the body at the body's left inset (MessageItem's attachments slot: the poll
    /// card). It sits in the main column, whose 1px gap is the log's extras gap (`slots::EXTRA_GAP`), so the row is
    /// [`ThreadRow::extra_height`] higher.
    pub fn extra(mut self, element: gpui::AnyElement, height: f32) -> Self {
        self.extra = Some((element, height));
        self
    }

    /// What an extra of `height` adds to a row: the gap above it and the part itself (none for no part).
    pub fn extra_height(height: f32) -> f32 {
        if height > 0.0 { MAIN_GAP + height } else { 0.0 }
    }

    pub fn grouped(mut self, grouped: bool) -> Self {
        self.grouped = grouped;
        self
    }

    /// The 12px of space above a row that follows another one.
    pub fn spaced(mut self, spaced: bool) -> Self {
        self.spaced = spaced;
        self
    }

    pub fn kind(mut self, kind: ThreadRowKind) -> Self {
        self.kind = kind;
        self
    }

    /// A bot keeps its tone (`--accent-2`) in a thread.
    pub fn bot(mut self, bot: bool) -> Self {
        self.bot = bot;
        self
    }

    /// The author is gone ([`Avatar::gone`](crate::components::avatar::Avatar::gone)).
    pub fn gone(mut self, gone: bool) -> Self {
        self.gone = gone;
        self
    }

    /// The lines the body wraps to.
    pub fn lines(body: &str, pane_width: f32) -> usize {
        paragraph(
            body,
            BODY_SIZE,
            body_line(),
            color::FG_BODY,
            body_width(pane_width),
        )
        .len()
    }
}

impl RenderOnce for ThreadRow {
    fn render(self, _window: &mut gpui::Window, _cx: &mut gpui::App) -> impl IntoElement {
        let tone = match self.kind {
            ThreadRowKind::Ok => color::FG_BODY,
            ThreadRowKind::Pending => color::FG_2,
            ThreadRowKind::Failed => color::DANGER,
            ThreadRowKind::Note => color::FG_3,
        };
        let body = match self.replace_body {
            Some(element) => div().flex().flex_col().child(element),
            None => div()
                .relative()
                .flex()
                .flex_col()
                .debug_selector(|| "thread-body".to_owned())
                .children(self.underlay.map(|u| {
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size_full()
                        .child(u)
                        .into_any_element()
                }))
                .children(
                    paragraph(&self.body, BODY_SIZE, body_line(), tone, self.width)
                        .into_iter()
                        .map(IntoElement::into_any_element),
                ),
        };
        let extra = self
            .extra
            .map(|(element, height)| div().flex_none().h(px(height)).child(element));
        let mut root = div()
            .id(self.id)
            .flex()
            .gap(px(self.sizes.column_gap))
            .min_w_0();
        if self.spaced && !self.grouped {
            root = root.mt(px(self.sizes.row_gap));
        }
        if self.grouped {
            return root
                .pt(px(self.sizes.follow_pad))
                .child(div().w(px(self.sizes.avatar)).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(MAIN_GAP))
                        .child(body)
                        .children(extra),
                );
        }
        let (palette_h, palette_s, palette_l) = colour_of(&self.author);
        let disc = if self.bot {
            color::BRAND
        } else if self.gone {
            gone_disc()
        } else {
            gpui::hsla(
                f32::from(palette_h) / 360.0,
                f32::from(palette_s) / 100.0,
                f32::from(palette_l) / 100.0,
                1.0,
            )
        };
        let initials = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(self.sizes.avatar))
                .rounded(radius::AVATAR)
                .bg(disc)
                .child(match self.gone {
                    true => gone_icon(px(self.sizes.avatar)).into_any_element(),
                    false => line(
                        initials_of(&self.author),
                        text::CHIP,
                        crate::text::root_line_height(text::CHIP),
                        color::BRAND_INK,
                    )
                    .weight(font::WEIGHT_DISPLAY)
                    .into_any_element(),
                })
        };
        // A gone person's row shows the mark, never a picture that was theirs.
        let gone = self.gone;
        let avatar = match self.avatar.filter(|_| !gone) {
            Some(avatar) => div().flex_none().child(avatar),
            None => initials(),
        };
        let (head_h, name_dy, time_dy) = head();
        let name_colour = if self.bot { color::ACCENT_2 } else { color::FG };
        let head = div()
            .relative()
            .flex()
            .h(px(head_h))
            .gap(px(HEAD_GAP))
            // A name longer than the row ends in an ellipsis; its tag and time stay whole.
            .child(
                div().min_w_0().pt(px(name_dy)).child(
                    line(self.author, text::UI, name_line(), name_colour)
                        .weight(font::WEIGHT_DISPLAY)
                        .ellipsis(),
                ),
            )
            .children(self.bot.then(|| {
                // The Bot's tag (MessageRow's `.d-tag`) sits on the head's baseline, between the name and the time.
                let l = look(TagKind::Bot);
                let tag_base = chromium_baseline(Face::Mono, f32::from(l.size), l.line_height);
                let (above, _, _) = head_base();
                div()
                    .flex_none()
                    .pt(px((above - tag_base).max(0.0)))
                    .debug_selector(|| "thread-bot-tag".to_owned())
                    .child(Tag::new("thread-bot-tag", TagKind::Bot))
            }))
            .child(
                div()
                    .debug_selector(|| "thread-row-time".to_owned())
                    .flex_none()
                    .pt(px(time_dy))
                    .child(line(self.time, text::MICRO, time_line(), color::FG_FAINT)),
            );
        root.child(avatar).child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(MAIN_GAP))
                .child(head)
                .child(body)
                .children(extra),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_body_column_is_the_pane_less_padding_avatar_and_gap() {
        assert_eq!(body_width(340.0), 340.0 - 28.0 - 26.0 - 10.0);
    }

    #[test]
    fn a_head_is_as_tall_as_the_name_and_the_time_aligned_on_their_baseline() {
        let (h, name_dy, time_dy) = head();
        assert!(h >= name_line().max(time_line()) - 1.0, "{h}");
        assert!(name_dy >= 0.0 && time_dy >= 0.0);
        assert!(
            name_dy == 0.0 || time_dy == 0.0,
            "one of them sits on the top"
        );
    }

    #[test]
    fn an_extra_adds_its_height_and_the_one_pixel_gap() {
        assert_eq!(ThreadRow::extra_height(80.0), 81.0);
        assert_eq!(ThreadRow::extra_height(0.0), 0.0);
    }

    #[test]
    fn a_followup_has_no_head() {
        assert_eq!(row_height(true, 2), FOLLOW_PAD + 2.0 * 18.75);
        assert!(row_height(false, 2) > row_height(true, 2));
    }

    struct Host(bool);
    impl gpui::Render for Host {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            let mut row = ThreadRow::new("r", "Ada", "now", "one two three four five six", 340.0)
                .underlay(div().size_full().debug_selector(|| "underlay".to_owned()));
            if self.0 {
                row = row.replace_body(div().h(px(20.0)).w_full());
            }
            div().w(px(340.0)).child(row)
        }
    }

    #[gpui::test]
    fn an_underlay_sits_behind_the_body_lines(cx: &mut gpui::TestAppContext) {
        let (_, vcx) = cx.add_window_view(|_, _| Host(false));
        vcx.run_until_parked();
        let body = vcx.debug_bounds("thread-body").expect("body box");
        let under = vcx.debug_bounds("underlay").expect("underlay");
        assert_eq!(under, body);
        assert!(body.size.height > px(0.0));
    }

    #[gpui::test]
    fn a_replaced_body_draws_no_underlay(cx: &mut gpui::TestAppContext) {
        let (_, vcx) = cx.add_window_view(|_, _| Host(true));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("underlay").is_none());
        assert!(vcx.debug_bounds("thread-body").is_none());
    }
}
