//! The thread pane's frame (ThreadPane.css): a head (the 14px glyph, "Thread", the place, a 32px ×), the root with its
//! rule ("3 REPLIES", uppercase, a hairline to the end), the replies and the thread's composer at the bottom. It is a
//! column in the shell's aside, `--thread-w` wide on `--bg-2`.

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, Pixels, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
    div, px, relative,
};
use std::rc::Rc;

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::text::line;
use crate::tokens::{color, font, layout, radius, text};

use super::thread_row::SIDE;

/// `--bar-h` plus the 1px rule under the head (`box-sizing: border-box`).
const HEAD_PAD_LEFT: f32 = 16.0;
const HEAD_PAD_RIGHT: f32 = 8.0;
const HEAD_GAP: f32 = 8.0;
const GLYPH: f32 = 14.0;
const CLOSE_BOX: f32 = 32.0;
const CLOSE_GLYPH: f32 = 15.0;
/// The "jump to first unread" pill's distance from the replies' top edge.
const PILL_TOP: f32 = 6.0;

/// The root: `padding: 14px 14px 0`, at most 40% of the scroll area.
const ROOT_TOP: f32 = 14.0;
const ROOT_MAX: f32 = 0.4;
/// The rule: `margin: 12px 14px 0`, `gap: 8px`.
const RULE_TOP: f32 = 12.0;
const RULE_GAP: f32 = 8.0;
/// The replies: `padding: 12px 14px 6px`.
const REPLIES_TOP: f32 = 12.0;
const REPLIES_BOTTOM: f32 = 6.0;

/// The pane's default width, before the shell says how wide its aside is: the pane itself fills that column.
pub fn width() -> Pixels {
    layout::THREAD
}

/// The head's height: `--bar-h` and its bottom rule.
pub fn head_height() -> f32 {
    f32::from(layout::BAR) + 1.0
}

type Close = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// What the pane holds.
pub struct PaneParts {
    pub title: SharedString,
    /// `#general`, after the title.
    pub sub: Option<SharedString>,
    pub close_id: ElementId,
    pub close_label: SharedString,
    pub on_close: Close,
    /// Wraps the × button (the screen's automation probe).
    pub wrap_close: Option<Box<dyn FnOnce(AnyElement) -> AnyElement>>,
    /// The × button is a tab stop with this handle; Enter and Space press it.
    pub close_focus: Option<FocusHandle>,
    /// The root's row, or the "cannot be shown" note.
    pub root: Option<AnyElement>,
    /// "3 replies", drawn uppercase; `None` draws no rule.
    pub rule: Option<SharedString>,
    pub replies: Vec<AnyElement>,
    /// The replies' scroll handle, when the screen needs the scroll (to jump to a row, to know what is out of view).
    pub scroll: Option<ScrollHandle>,
    /// A button over the replies' top edge ("Jump to first unread"), drawn while the screen wants it.
    pub pill: Option<AnyElement>,
    /// The log's own entrance (`d-log-fade`, `d-log-rise`, MessageLog.css:3-4) as it stands: its opacity and its offset down
    /// in px; `None` once over, or with reduced motion.
    pub log_enter: Option<(f32, f32)>,
    /// The "load earlier" button over the first reply, while the thread has older replies unread.
    pub earlier: Option<AnyElement>,
    /// An older page is being read: the reply list is busy (`aria-busy`).
    pub busy: bool,
    /// A note over an empty reply list ("No replies yet.").
    pub empty: Option<SharedString>,
    pub composer: AnyElement,
    /// Dresses the message area (the root, the rule and the replies; not the head or the composer): the screen gives it
    /// the rows' key context, focus container and input modality.
    pub area: Option<Box<dyn FnOnce(Div) -> Div>>,
}

/// The head: the glyph, the title, the place and the × (shared by the thread and the thread list).
struct Head {
    icon: Option<IconName>,
    title: SharedString,
    sub: Option<SharedString>,
    close_id: ElementId,
    close_label: SharedString,
    on_close: Close,
    wrap_close: Option<Box<dyn FnOnce(AnyElement) -> AnyElement>>,
    close_focus: Option<FocusHandle>,
}

fn head(parts: Head) -> Div {
    let ui = text::UI;
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(HEAD_GAP))
        .h(px(head_height()))
        .min_w_0()
        .pl(px(HEAD_PAD_LEFT))
        .pr(px(HEAD_PAD_RIGHT))
        .border_b_1()
        .border_color(color::HAIRLINE)
        .children(
            parts
                .icon
                .map(|icon| Icon::new(icon).size(px(GLYPH)).color(color::FG)),
        )
        .child(
            div().flex_1().min_w_0().flex().child(
                line(
                    parts.title,
                    ui,
                    crate::text::root_line_height(ui),
                    color::FG,
                )
                .weight(font::WEIGHT_DISPLAY)
                .ellipsis(),
            ),
        )
        .children(parts.sub.map(|sub| {
            line(
                sub,
                text::META,
                crate::text::root_line_height(text::META),
                color::FG_3,
            )
        }))
        .child({
            let on_close = parts.on_close.clone();
            let mut close = div()
                .id(parts.close_id)
                .a11y(Role::Button, parts.close_label.clone())
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(CLOSE_BOX))
                .rounded(radius::MD)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER))
                .on_click(move |e, window, cx| on_close(e, window, cx))
                .child(
                    Icon::new(IconName::X)
                        .size(px(CLOSE_GLYPH))
                        .color(color::FG_2),
                );
            if let Some(handle) = &parts.close_focus {
                let press = parts.on_close.clone();
                close = close
                    .track_focus(handle)
                    .tab_stop(true)
                    .focus_visible(|s| s.bg(color::HOVER))
                    .on_key_down(move |event, window, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            press(&ClickEvent::default(), window, cx);
                        }
                    });
            }
            match parts.wrap_close {
                Some(wrap) => wrap(close.into_any_element()),
                None => close.into_any_element(),
            }
        })
}

/// What a pane with a body of its own holds (the thread list, the chat of a call): the head and the body under it.
pub struct ListParts {
    /// Before the title, if the pane has one.
    pub icon: Option<IconName>,
    pub title: SharedString,
    /// `#general`, after the title.
    pub sub: Option<SharedString>,
    pub close_id: ElementId,
    pub close_label: SharedString,
    pub on_close: Close,
    pub wrap_close: Option<Box<dyn FnOnce(AnyElement) -> AnyElement>>,
    pub close_focus: Option<FocusHandle>,
    /// The rows (or the empty state), filling the pane under its head.
    pub body: AnyElement,
}

/// The thread list: the pane's own frame (width, background, head) around a body of rows.
pub fn list_pane(parts: ListParts) -> impl IntoElement {
    let head = head(Head {
        icon: parts.icon,
        title: parts.title,
        sub: parts.sub,
        close_id: parts.close_id,
        close_label: parts.close_label,
        on_close: parts.on_close,
        wrap_close: parts.wrap_close,
        close_focus: parts.close_focus,
    });
    div()
        .id("thread-pane")
        .flex()
        .flex_col()
        .size_full()
        .min_h_0()
        .bg(color::BG_2)
        .child(head)
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(parts.body),
        )
}

/// `.d-composer__row`: gap 8px, padding 4px 4px 4px 10px.
const BOX_GAP: f32 = 8.0;
const BOX_LEFT: f32 = 10.0;
const BOX_PAD: f32 = 4.0;

/// The box a pane's text is typed in: the `›` (dim while nothing can be typed), the field, and what ends the row.
/// Its border is the accent while the field has the keyboard.
pub fn composer_box(
    focused: bool,
    can_type: bool,
    field: impl IntoElement,
    end: Option<AnyElement>,
) -> Div {
    let mark = if can_type { color::ACCENT } else { color::FG_3 };
    div()
        .flex()
        .items_center()
        .gap(px(BOX_GAP))
        .pl(px(BOX_LEFT))
        .pr(px(BOX_PAD))
        .py(px(BOX_PAD))
        .bg(color::BG_3)
        .border_1()
        .border_color(if focused {
            color::ACCENT
        } else {
            color::HAIRLINE_2
        })
        .rounded(radius::LG)
        .child(
            line(
                "›",
                text::BASE,
                crate::text::line_height(text::BASE, 1.5),
                mark,
            )
            .weight(font::WEIGHT_DISPLAY),
        )
        .child(field)
        .children(end)
}

/// The pane.
pub fn pane(parts: PaneParts) -> impl IntoElement {
    let area = parts.area.unwrap_or_else(|| Box::new(|d| d));
    let head = head(Head {
        icon: Some(IconName::MessagesSquare),
        title: parts.title,
        sub: parts.sub,
        close_id: parts.close_id,
        close_label: parts.close_label,
        on_close: parts.on_close,
        wrap_close: parts.wrap_close,
        close_focus: parts.close_focus,
    });
    let root = parts.root.map(|root| {
        div()
            .id("thread-root")
            .flex_none()
            .min_w_0()
            .max_h(relative(ROOT_MAX))
            .overflow_y_scroll()
            .px(px(SIDE))
            .pt(px(ROOT_TOP))
            .child(root)
    });
    let rule = parts.rule.filter(|_| root.is_some()).map(|label| {
        let size = text::MICRO;
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(RULE_GAP))
            .mt(px(RULE_TOP))
            .mx(px(SIDE))
            .child(
                line(
                    label.to_uppercase(),
                    size,
                    crate::text::root_line_height(size),
                    color::FG_3,
                )
                .tracking(crate::metrics::LABEL_TRACKING_WIDE),
            )
            .child(div().flex_1().h(px(1.0)).bg(color::HAIRLINE))
    });
    let replies = div()
        .id("thread-replies")
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_y_scroll()
        .px(px(SIDE))
        .pt(px(REPLIES_TOP))
        .pb(px(REPLIES_BOTTOM));
    let replies = if parts.busy {
        replies.node_props(|n| n.set_busy())
    } else {
        replies
    };
    let replies = match parts.log_enter {
        Some((opacity, offset)) => replies.relative().top(px(offset)).opacity(opacity),
        None => replies,
    };
    let replies = match &parts.scroll {
        Some(handle) => replies.track_scroll(handle),
        None => replies,
    };
    let replies = replies
        .children(parts.earlier)
        .children(parts.empty.map(|note| {
            line(
                note,
                text::SM,
                crate::text::root_line_height(text::SM),
                color::FG_3,
            )
        }))
        .children(parts.replies);
    div()
        .id("thread-pane")
        .flex()
        .flex_col()
        .size_full()
        .min_h_0()
        .bg(color::BG_2)
        .child(head)
        .child(
            area(div().flex().flex_col().flex_1().min_h_0().min_w_0())
                .children(root)
                .children(rule)
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .child(replies)
                        .children(parts.pill.map(|pill| {
                            div()
                                .absolute()
                                .top(px(PILL_TOP))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(pill)
                        })),
                ),
        )
        .child(div().flex_none().min_w_0().child(parts.composer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pane_is_the_threads_column_and_its_head_the_bar_and_a_rule() {
        assert_eq!(width(), px(340.0));
        assert_eq!(head_height(), 45.0);
    }
}
