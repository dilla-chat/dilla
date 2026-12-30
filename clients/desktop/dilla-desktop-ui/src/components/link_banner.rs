//! `LinkBanner` (packages/ui/src/LinkBanner): the phone's connection line while the link to the server is down or coming
//! up. Online it draws nothing and takes no room.

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, px,
};

use super::state_dot::{StateDot, StateDotTone};
use crate::a11y::paragraph;
use crate::metrics::Density;
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkStatus {
    Offline,
    Connecting,
    Online,
}

#[derive(IntoElement)]
pub struct LinkBanner {
    id: ElementId,
    status: LinkStatus,
    offline: SharedString,
    connecting: SharedString,
    /// More under the line, in a smaller size.
    second: Option<SharedString>,
    /// The density to step by; the window's ([`Density::of`]) when none is given.
    density: Option<Density>,
}

impl LinkBanner {
    /// `offline` and `connecting` are the two lines, already filled with the server's name.
    pub fn new(
        id: impl Into<ElementId>,
        status: LinkStatus,
        offline: impl Into<SharedString>,
        connecting: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            status,
            offline: offline.into(),
            connecting: connecting.into(),
            second: None,
            density: None,
        }
    }

    pub fn second(mut self, second: Option<impl Into<SharedString>>) -> Self {
        self.second = second.map(Into::into);
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }
}

impl RenderOnce for LinkBanner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let density = self.density.unwrap_or_else(|| Density::of(window, cx));
        let root = div().id(self.id.clone());
        let (tone, label, rule, fg) = match self.status {
            LinkStatus::Online => return root.size_0(),
            LinkStatus::Offline => (StateDotTone::Danger, self.offline, color::DANGER, color::FG),
            LinkStatus::Connecting => (
                StateDotTone::Pending,
                self.connecting,
                color::HAIRLINE_2,
                color::FG_2,
            ),
        };
        root.flex()
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .w_full()
            .px(density.row_pad_x())
            .py(px(6.0))
            .bg(color::SURFACE_2)
            .border_b_1()
            .border_color(rule)
            .child(StateDot::new((self.id, "dot"), tone))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        line(
                            label,
                            text::SM,
                            line_height(text::SM, density.line_height()),
                            fg,
                        )
                        .ellipsis(),
                    )
                    .children(self.second.map(|words| {
                        let lines = flow_paragraph(words.clone(), text::XS, 16.0, color::FG_2);
                        paragraph(words, lines)
                    })),
            )
    }
}
