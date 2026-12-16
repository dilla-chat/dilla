//! The Privacy section's contacts (desktop polish 1, D10: quiet trust states). Each contact is one [`TrustRow`] of one
//! bordered group: the avatar, the name over one state line in its tone ([`trust_state`]), and the row's control (its
//! Compare) on the right. No row shows a public key; the comparison dialog holds the key and the first-seen paragraph.
//! Also the conversation's removed note (`.dw-trust-removed`, a status line).
//!
//! Every text here goes through the text layer ([`line`], [`flow_paragraph`]), never a bare text child: a bare child
//! names no family, so GPUI drew it in the host's `.SystemUIFont` (its width moved every column; tests/dms.rs
//! `native_trust_screens_do_not_depend_on_system_fonts`), and it reports no line box, so the parity text mask left its
//! glyphs in the chrome gate, where macOS's rasteriser failed the Linux goldens (`privacy_text_is_masked` in tests/dms.rs).

use gpui::{
    AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, px,
};

use gpui::StatefulInteractiveElement as _;

use crate::a11y::{Accessible, Role};
use crate::components::avatar::Avatar;
use crate::components::settings::row::GroupPosition;
use crate::text::{flow_paragraph, line, line_height, root_line_height};
use crate::tokens::{color, font, radius, text};

/// The tone of a contact's state line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustTone {
    /// The plain label (`--fg-2`): verified.
    Label,
    /// Quieter than the label (`--fg-3`): not compared yet.
    Muted,
    /// `--warn`: this device is not on the contact's list.
    Warn,
    /// `--danger`: the contact's identity changed.
    Danger,
}

impl TrustTone {
    /// The state line's text colour.
    pub fn color(self) -> Hsla {
        match self {
            Self::Label => color::FG_2,
            Self::Muted => color::FG_3,
            Self::Warn => color::WARN,
            Self::Danger => color::DANGER,
        }
    }
}

/// A contact's state line: one line of small text in its tone, cut with an ellipsis when the row is narrower.
pub fn trust_state(text_: impl Into<SharedString>, tone: TrustTone) -> gpui::Div {
    div().min_w_0().child(
        line(text_, text::XS, root_line_height(text::XS), tone.color())
            .weight(if tone == TrustTone::Danger {
                font::WEIGHT_LABEL
            } else {
                font::WEIGHT_BODY
            })
            .ellipsis(),
    )
}

/// Plain body text (`<p>`), wrapping.
pub fn body_text(text_: impl Into<SharedString>) -> gpui::Div {
    div().child(flow_paragraph(
        text_,
        text::SM,
        root_line_height(text::SM),
        color::FG,
    ))
}

/// A quiet note in a row's control slot (`--fg-3`, small), wrapping: why there is no Compare.
pub fn trust_note(text_: impl Into<SharedString>) -> gpui::Div {
    div().child(flow_paragraph(
        text_,
        text::XS,
        root_line_height(text::XS),
        color::FG_3,
    ))
}

/// One contact of the Privacy section, a row of one bordered group (the settings row's box: 10px 16px of padding,
/// hairlines between rows, the group's 10px radius at its ends). Debug selectors `trust-<i>`, `trust-<i>-avatar`,
/// `trust-<i>-name`, `trust-<i>-state`; its element id is `("trust", i)`.
#[derive(IntoElement)]
pub struct TrustRow {
    index: usize,
    name: SharedString,
    state: SharedString,
    tone: TrustTone,
    detail: Option<SharedString>,
    position: GroupPosition,
    picture: Option<crate::components::avatar::AvatarPicture>,
    control: Vec<AnyElement>,
}

impl TrustRow {
    pub fn new(
        index: usize,
        name: impl Into<SharedString>,
        state: impl Into<SharedString>,
        tone: TrustTone,
    ) -> Self {
        Self {
            index,
            name: name.into(),
            state: state.into(),
            tone,
            detail: None,
            position: GroupPosition::Only,
            picture: None,
            control: Vec::new(),
        }
    }

    /// A secondary line under the state (`--fg-3`, small, wrapping): why the row offers nothing to do. Debug selector
    /// `trust-<i>-detail`.
    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn position(mut self, position: GroupPosition) -> Self {
        self.position = position;
        self
    }

    /// The contact's profile picture, once decoded.
    pub fn picture(mut self, picture: Option<crate::components::avatar::AvatarPicture>) -> Self {
        self.picture = picture;
        self
    }
}

impl ParentElement for TrustRow {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.control.extend(elements);
    }
}

impl RenderOnce for TrustRow {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let i = self.index;
        let lh = line_height(text::SM, 1.4);
        let mut row = div()
            .id(("trust", i))
            .debug_selector(move || format!("trust-{i}"))
            .relative()
            .flex()
            .items_center()
            .gap_x(px(12.0))
            .w_full()
            .min_w_0()
            .min_h(px(self.position.min_height()))
            .px(px(16.0))
            .py(px(10.0))
            .border_1()
            .border_color(color::HAIRLINE);
        row = match self.position {
            GroupPosition::Only => row.rounded(radius::XL),
            GroupPosition::First => row.rounded_t(radius::XL).border_b_0(),
            GroupPosition::Middle => row.border_b_0(),
            GroupPosition::Last => row.rounded_b(radius::XL),
        };
        let avatar = div()
            .flex_none()
            .debug_selector(move || format!("trust-{i}-avatar"))
            .child(
                Avatar::new(("trust-avatar", i), self.name.clone()).picture(self.picture.clone()),
            );
        // The name and its state: one node, named by the name, described by the state (and its reason, when there is one).
        let description: SharedString = match &self.detail {
            Some(detail) => format!("{}. {detail}", self.state).into(),
            None => self.state.clone(),
        };
        let detail = self.detail.map(|detail| {
            trust_note(detail)
                .pt(px(2.0))
                .debug_selector(move || format!("trust-{i}-detail"))
        });
        let text_col = div()
            .id(("trust-text", i))
            .a11y(Role::Label, self.name.clone())
            .aria_description(description)
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .debug_selector(move || format!("trust-{i}-name"))
                    .min_w_0()
                    .child(
                        line(self.name, text::SM, lh, color::FG)
                            .weight(font::WEIGHT_LABEL)
                            .ellipsis(),
                    ),
            )
            .child(
                trust_state(self.state, self.tone)
                    .debug_selector(move || format!("trust-{i}-state")),
            )
            .children(detail);
        let control = div()
            .flex_none()
            .ml_auto()
            .flex()
            .items_center()
            .justify_end()
            .max_w(px(260.0))
            .children(self.control);
        row.child(avatar).child(text_col).child(control)
    }
}

/// `p.dw-trust-removed` (role status): sending resumed here after a validated Remove.
pub fn removed_note(text_: impl Into<SharedString>) -> gpui::Div {
    div()
        .w_full()
        .px(px(12.0))
        .py(px(8.0))
        .bg(color::BG_2)
        .border_b_1()
        .border_color(color::HAIRLINE_2)
        .child(body_text(text_))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_tone_has_its_token() {
        assert_eq!(TrustTone::Label.color(), color::FG_2);
        assert_eq!(TrustTone::Muted.color(), color::FG_3);
        assert_eq!(TrustTone::Warn.color(), color::WARN);
        assert_eq!(TrustTone::Danger.color(), color::DANGER);
    }
}
