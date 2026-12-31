//! `Banner` (packages/ui/src/Banner): a one-line notice, or with [`Banner::wrapped`] one that takes the lines its text
//! needs. Tone is never colour alone: a glyph carries it too.

use gpui::{
    App, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, px,
};

use super::button::{Button, ButtonVariant, ClickHandler};
use crate::a11y::paragraph;
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::Density;
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BannerTone {
    Info,
    Warn,
    Danger,
}

impl BannerTone {
    /// The accent of the left edge and the glyph (`Banner.css`).
    pub fn accent(self) -> Hsla {
        match self {
            Self::Info => color::FG_3,
            Self::Warn => color::WARN,
            Self::Danger => color::DANGER,
        }
    }

    /// The glyph: a chevron for info, the alert triangle for warn, a cross for danger.
    pub fn glyph(self) -> Option<IconName> {
        match self {
            Self::Info => None,
            Self::Warn => Some(IconName::TriangleAlert),
            Self::Danger => Some(IconName::X),
        }
    }
}

/// For a screen reader the text is a paragraph, never live: a caller whose banner answers something the person just did
/// reads it out (`a11y::announce_once`).
#[derive(IntoElement)]
pub struct Banner {
    id: ElementId,
    tone: BannerTone,
    text: SharedString,
    wrapped: bool,
    action: Option<(SharedString, ClickHandler)>,
    /// A second action before the first (a prompt's "Not now"), drawn as a ghost button.
    secondary: Option<(SharedString, ClickHandler)>,
    /// The second action is the one to see: it takes the border, and [`Banner::action`] is the ghost.
    secondary_first: bool,
    /// The density to step by; the window's ([`Density::of`]) when none is given.
    density: Option<Density>,
}

impl Banner {
    pub fn new(id: impl Into<ElementId>, tone: BannerTone, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            tone,
            text: text.into(),
            wrapped: false,
            action: None,
            secondary: None,
            secondary_first: false,
            density: None,
        }
    }

    /// The text wraps at the banner's width (as `TrustAlert`'s does) instead of running past its edge: for a text longer
    /// than one line of a narrow column.
    pub fn wrapped(mut self) -> Self {
        self.wrapped = true;
        self
    }

    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Box::new(on_click)));
        self
    }

    /// A second action, drawn before [`Banner::action`] as a ghost button (the tab order follows: it comes first).
    pub fn secondary_action(
        mut self,
        label: impl Into<SharedString>,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.secondary = Some((label.into(), Box::new(on_click)));
        self
    }

    /// Draws [`Banner::secondary_action`] with the border and [`Banner::action`] as the ghost, in the same order: for a
    /// warning whose first action is the safe one.
    pub fn secondary_first(mut self) -> Self {
        self.secondary_first = true;
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }
}

impl RenderOnce for Banner {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (first, last) = if self.secondary_first {
            (ButtonVariant::Default, ButtonVariant::Ghost)
        } else {
            (ButtonVariant::Ghost, ButtonVariant::Default)
        };
        let density = self.density.unwrap_or_else(|| Density::of(window, cx));
        // Banner.css sets no line height: the text takes the root's `--line-height`.
        let lh = line_height(text::SM, density.line_height());
        let accent = self.tone.accent();
        let glyph = match self.tone.glyph() {
            Some(icon) => div().child(Icon::new(icon).size(px(14.0)).color(accent)),
            None => div().child(line("›", text::SM, lh, accent)),
        };
        let id = self.id.clone();
        let name = id.to_string();
        let words = if self.wrapped {
            flow_paragraph(self.text.clone(), text::SM, lh, color::FG).into_any_element()
        } else {
            line(self.text.clone(), text::SM, lh, color::FG).into_any_element()
        };
        let mut root = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(px(12.0))
            .w_full()
            .pl(density.row_pad_x() + px(3.0))
            .pr(density.row_pad_x())
            .py(px(8.0))
            .bg(color::BG_2)
            .border_b_1()
            .border_color(color::HAIRLINE_2)
            .child(glyph.flex_none())
            .child(
                paragraph(self.text, words)
                    .debug_selector({
                        let name = name.clone();
                        move || format!("{name}-text")
                    })
                    .flex_1()
                    .min_w_0(),
            );
        // The 3px left edge takes the tone while the bottom edge stays a hairline: GPUI has one border colour per box, so the
        // left edge is a bar over the padding that makes room for it.
        root = root.relative().child(
            div()
                .absolute()
                .left_0()
                .top_0()
                .bottom_0()
                .w(px(3.0))
                .bg(accent),
        );
        // Tests find the text as `<id>-text`, and each action as `<id>-secondary` and `<id>-action`.
        if let Some((label, handler)) = self.secondary {
            let selector = format!("{name}-secondary");
            root = root.child(
                div()
                    .debug_selector(move || selector.clone())
                    .flex_none()
                    .child(
                        Button::new((id.clone(), "secondary"), label)
                            .variant(first)
                            .on_click(handler),
                    ),
            );
        }
        if let Some((label, handler)) = self.action {
            let selector = format!("{name}-action");
            root = root.child(
                div()
                    .debug_selector(move || selector.clone())
                    .flex_none()
                    .child(
                        Button::new((id, "action"), label)
                            .variant(last)
                            .on_click(handler),
                    ),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_is_never_colour_alone() {
        assert_eq!(BannerTone::Info.glyph(), None);
        assert_eq!(BannerTone::Warn.glyph(), Some(IconName::TriangleAlert));
        assert_eq!(BannerTone::Danger.glyph(), Some(IconName::X));
        assert_eq!(BannerTone::Warn.accent(), color::WARN);
    }
}
