//! The channel header (packages/ui ChannelHeader, Signal §5.5): a 44px bar with the channel's glyph and name, and at the
//! right the Threads and Members buttons. Members has no label but its count, so it carries a tooltip. Either button is
//! pressed while its aside is open.

use std::rc::Rc;

use dilla_client::state::Channel;
use gpui::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement, Pixels, SharedString,
    Styled, Window, div,
};

use dilla_desktop_ui::components::shell::BarButton;
use dilla_desktop_ui::components::state_dot::{StateDot, StateDotSize, StateDotTone};
use dilla_desktop_ui::components::tooltip::WithTooltip;
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, font, layout, text};
use dilla_desktop_ui::{Icon, IconName};

use crate::screens::voice::chat::News;
use crate::strings::{t, tf};

/// ChannelHeader.css: padding 0 10px 0 20px, gap 8px (6px inside the title, 2px between the actions), a 14px glyph.
mod css {
    pub const LEFT: f32 = 20.0;
    pub const RIGHT: f32 = 10.0;
    pub const GAP: f32 = 8.0;
    pub const TITLE_GAP: f32 = 6.0;
    pub const ACTIONS_GAP: f32 = 2.0;
    pub const GLYPH: f32 = 14.0;
    /// `.d-channel-header`'s own gap: 10px between the title and the topic.
    pub const TOPIC_GAP: f32 = 10.0;
}

/// Which aside a header button opens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AsideKind {
    Threads,
    Members,
    /// The chat of a call, beside its stage.
    Chat,
}

/// One button of a title bar that opens an aside: a text channel's Threads and Members, a voice stage's Members.
pub struct AsideButton {
    pub kind: AsideKind,
    /// The word or the count beside the glyph, if any.
    pub label: Option<SharedString>,
    /// What a screen reader says.
    pub name: SharedString,
    pub pressed: bool,
    pub focus: Option<gpui::FocusHandle>,
    /// Something new is behind it; `name` says how much.
    pub dot: bool,
    /// Something in it needs a look; `name` says what.
    pub warns: bool,
}

impl AsideButton {
    /// Members, with how many people there are once that is known.
    pub fn members(count: Option<usize>, pressed: bool, focus: Option<gpui::FocusHandle>) -> Self {
        let count = count.map(|n| n.to_string());
        let name = count.as_deref().map_or_else(
            || t("layout.header.members").to_owned(),
            |n| tf("layout.header.membersCount", &[("n", n)]),
        );
        Self {
            kind: AsideKind::Members,
            label: count.map(Into::into),
            name: name.into(),
            pressed,
            focus,
            dot: false,
            warns: false,
        }
    }

    /// A stage's Chat, with its word where there is room for it, and what is to be seen in it.
    pub fn chat(word: bool, news: News, pressed: bool, focus: gpui::FocusHandle) -> Self {
        Self {
            kind: AsideKind::Chat,
            label: word.then(|| t("callChat.title").into()),
            name: news.title().into(),
            pressed,
            focus: Some(focus),
            dot: news.new > 0,
            warns: news.unsent,
        }
    }
}

pub struct HeaderModel<'a> {
    pub channel: Option<&'a Channel>,
    pub members: usize,
    /// Not known whether the channel is private: a dashed circle in place of the `#`, and the words after the name.
    pub privacy_unknown: bool,
    /// The aside that is open (`None`: none).
    pub aside: Option<AsideKind>,
    /// A DM's header (Ruling Z): the at-sign, the name and this topic (Shell.tsx `dmTopic`, `None` when the other
    /// person is unknown), and no Threads or Members.
    pub dm: Option<Option<String>>,
    /// The Threads button's focus handle: closing the thread list or a thread gives the focus back to it.
    pub threads_focus: Option<gpui::FocusHandle>,
    pub members_focus: Option<gpui::FocusHandle>,
}

/// Tooltip.tsx's 400 ms. The automation build shows the tooltip at once: its frames settle within a few frames and do not
/// wait out the delay, and the web shooter frames the screen after it has passed.
#[cfg(not(feature = "automation"))]
const TIP_DELAY: std::time::Duration = dilla_desktop_ui::components::tooltip::SHOW_DELAY;
#[cfg(feature = "automation")]
const TIP_DELAY: std::time::Duration = std::time::Duration::ZERO;

pub type OnToggle = Rc<dyn Fn(AsideKind, &mut Window, &mut App)>;

/// A title bar's buttons at its right end, in tab order.
pub fn aside_buttons(buttons: Vec<AsideButton>, on_toggle: &OnToggle) -> gpui::Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(Pixels::from(css::ACTIONS_GAP))
        .children(buttons.into_iter().map(|b| aside_button(b, on_toggle)))
}

fn tip(id: &'static str, key: &'static str, button: BarButton) -> gpui::AnyElement {
    WithTooltip::new(id, SharedString::from(t(key)), &[], button)
        .delay(TIP_DELAY)
        .into_any_element()
}

fn aside_button(b: AsideButton, on_toggle: &OnToggle) -> gpui::AnyElement {
    let (kind, toggle) = (b.kind, on_toggle.clone());
    let (id, icon) = match kind {
        AsideKind::Threads => ("header-threads", IconName::MessagesSquare),
        AsideKind::Members => ("header-members", IconName::Users),
        AsideKind::Chat => ("header-chat", IconName::MessageSquare),
    };
    let mut button = BarButton::new(id, icon, b.label.unwrap_or_default())
        .a11y_label(b.name)
        .pressed(b.pressed)
        .dot(b.dot)
        .warns(b.warns)
        .on_click(move |_: &ClickEvent, window, cx| toggle(kind, window, cx));
    if let Some(handle) = &b.focus {
        button = button.focus_handle(handle);
    }
    let button = match kind {
        AsideKind::Threads => button.into_any_element(),
        // Tooltip.tsx places the tooltip against the button (above, centred, kept inside the window), not at the pointer.
        AsideKind::Members => tip("header-members-tip", "layout.header.members", button),
        AsideKind::Chat => tip("header-chat-tip", "callChat.title", button),
    };
    let button = div()
        .relative()
        .debug_selector(move || id.to_owned())
        .child(button);
    #[cfg(feature = "automation")]
    let button = button.child(crate::automation::bounds_probe(id)).children(
        b.focus
            .as_ref()
            .map(|handle| crate::automation::focus_probe(id, handle)),
    );
    button.into_any_element()
}

pub fn render(model: &HeaderModel<'_>, on_toggle: &OnToggle) -> gpui::AnyElement {
    let name = model.channel.map_or_else(String::new, |c| c.name.clone());
    if let Some(topic) = model.dm.clone() {
        return dm_bar(name, topic).into_any_element();
    }
    let bar = div()
        .debug_selector(|| "channel-header".to_owned())
        .flex_none()
        .relative()
        .h(layout::CHANNEL_HEADER_H)
        .bg(color::BG)
        .border_b_1()
        .border_color(color::HAIRLINE)
        .child(dilla_desktop_ui::components::toast::notice_ceiling())
        .flex()
        .items_center()
        .pl(Pixels::from(css::LEFT))
        .pr(Pixels::from(css::RIGHT))
        .gap(Pixels::from(css::GAP))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(Pixels::from(css::TITLE_GAP))
                .child(if model.privacy_unknown {
                    StateDot::new("header-privacy-unknown", StateDotTone::Pending)
                        .size(StateDotSize::Glyph)
                        .into_any_element()
                } else {
                    Icon::new(IconName::Hash)
                        .size(Pixels::from(css::GLYPH))
                        .color(color::FG_3)
                        .into_any_element()
                })
                // The conversation's `<h1>`: its name.
                .child(
                    dilla_desktop_ui::a11y::heading(
                        1,
                        name.clone(),
                        line(
                            name,
                            text::BASE,
                            dilla_desktop_ui::text::root_line_height(text::BASE),
                            color::FG,
                        )
                        .weight(font::WEIGHT_DISPLAY)
                        .ellipsis(),
                    )
                    .flex()
                    .min_w_0(),
                )
                .children(model.privacy_unknown.then(|| {
                    let words = t("chperm.privacyUnknownHeader");
                    let lh = dilla_desktop_ui::text::root_line_height(text::XS);
                    let drawn = line(words, text::XS, lh, color::FG_2).ellipsis();
                    dilla_desktop_ui::a11y::paragraph(words, drawn)
                        .debug_selector(|| "header-privacy-unknown-words".to_owned())
                        .flex()
                        .min_w_0()
                })),
        )
        .child(aside_buttons(
            vec![
                AsideButton {
                    kind: AsideKind::Threads,
                    label: Some(t("layout.header.threads").into()),
                    name: t("layout.header.threads").into(),
                    pressed: model.aside == Some(AsideKind::Threads),
                    focus: model.threads_focus.clone(),
                    dot: false,
                    warns: false,
                },
                AsideButton::members(
                    Some(model.members),
                    model.aside == Some(AsideKind::Members),
                    model.members_focus.clone(),
                ),
            ],
            on_toggle,
        ));
    #[cfg(feature = "automation")]
    let bar = bar.child(crate::automation::bounds_probe("shell-header"));
    bar.into_any_element()
}

/// ChannelHeader.tsx with `kind="dm"` (Ruling Z): the at-sign glyph and the name (the title keeps up to 8rem, its name
/// cut first by the topic), then the topic in 12px `--fg-2`, cut with an ellipsis; the DM call's button at the end.
/// Ruling Z (Shell.tsx): a DM header is the at-sign, the name and the topic, no buttons; the DM's call and pins are in
/// its row's menu.
fn dm_bar(name: String, topic: Option<String>) -> impl IntoElement {
    let bar = div()
        .debug_selector(|| "channel-header".to_owned())
        .flex_none()
        .relative()
        .h(layout::CHANNEL_HEADER_H)
        .bg(color::BG)
        .border_b_1()
        .border_color(color::HAIRLINE)
        .child(dilla_desktop_ui::components::toast::notice_ceiling())
        .flex()
        .items_center()
        .pl(Pixels::from(css::LEFT))
        .pr(Pixels::from(css::RIGHT))
        .gap(Pixels::from(css::TOPIC_GAP))
        .child(
            div()
                .flex_initial()
                .min_w_0()
                .flex()
                .items_center()
                .gap(Pixels::from(css::TITLE_GAP))
                .child(
                    Icon::new(IconName::AtSign)
                        .size(Pixels::from(css::GLYPH))
                        .color(color::FG_3),
                )
                // The conversation's `<h1>`: its name.
                .child(
                    dilla_desktop_ui::a11y::heading(
                        1,
                        name.clone(),
                        line(
                            name,
                            text::BASE,
                            dilla_desktop_ui::text::root_line_height(text::BASE),
                            color::FG,
                        )
                        .weight(font::WEIGHT_DISPLAY)
                        .ellipsis(),
                    )
                    .flex()
                    .min_w_0(),
                ),
        )
        .children(topic.map(|topic| {
            div().flex_1().min_w_0().child(
                line(
                    topic,
                    text::UI,
                    dilla_desktop_ui::text::root_line_height(text::UI),
                    color::FG_2,
                )
                .ellipsis(),
            )
        }));
    #[cfg(feature = "automation")]
    let bar = bar.child(crate::automation::bounds_probe("shell-header"));
    bar
}
