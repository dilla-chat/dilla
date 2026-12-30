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
}

/// Tooltip.tsx's 400 ms. The automation build shows the tooltip at once: its frames settle within a few frames and do not
/// wait out the delay, and the web shooter frames the screen after it has passed.
#[cfg(not(feature = "automation"))]
const TIP_DELAY: std::time::Duration = dilla_desktop_ui::components::tooltip::SHOW_DELAY;
#[cfg(feature = "automation")]
const TIP_DELAY: std::time::Duration = std::time::Duration::ZERO;

pub type OnToggle = Rc<dyn Fn(AsideKind, &mut Window, &mut App)>;

pub fn render(model: &HeaderModel<'_>, on_toggle: &OnToggle) -> gpui::AnyElement {
    let name = model.channel.map_or_else(String::new, |c| c.name.clone());
    let threads = on_toggle.clone();
    let members = on_toggle.clone();
    let count = model.members.to_string();
    let members_label = tf("layout.header.membersCount", &[("n", count.as_str())]);
    let members_tip = SharedString::from(t("layout.header.members"));
    // Tooltip.tsx places the tooltip against the button (above, centred, kept inside the window), not at the pointer.
    let members_button = WithTooltip::new(
        "header-members-tip",
        members_tip,
        &[],
        BarButton::new(
            SharedString::from(members_label.clone()),
            IconName::Users,
            count,
        )
        .a11y_label(members_label)
        .pressed(model.aside == Some(AsideKind::Members))
        .on_click(move |_: &ClickEvent, window, cx| members(AsideKind::Members, window, cx)),
    )
    .delay(TIP_DELAY);
    #[cfg(feature = "automation")]
    let members_button = div()
        .relative()
        .child(members_button)
        .child(crate::automation::bounds_probe("header-members"));
    let mut threads_button = BarButton::new(
        "header-threads",
        IconName::MessagesSquare,
        t("layout.header.threads"),
    )
    .pressed(model.aside == Some(AsideKind::Threads))
    .on_click(move |_: &ClickEvent, window, cx| threads(AsideKind::Threads, window, cx));
    if let Some(handle) = &model.threads_focus {
        threads_button = threads_button.focus_handle(handle);
    }
    #[cfg(feature = "automation")]
    let threads_button = {
        let probes = div()
            .relative()
            .child(threads_button)
            .child(crate::automation::bounds_probe("header-threads"));
        match &model.threads_focus {
            Some(handle) => probes.child(crate::automation::focus_probe("header-threads", handle)),
            None => probes,
        }
    };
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
        .child(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(Pixels::from(css::ACTIONS_GAP))
                .child(threads_button)
                .child(members_button),
        );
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
