//! `TrustAlert` (packages/ui/src/TrustAlert): a contact's changed-identity alert, a danger banner with the shield glyph
//! (desktop polish 1, D10: the other danger banners keep ×). Never dismissable. The Compare action stands only when there
//! is a key to compare.
//!
//! Two forms: [`TrustAlert::sentence`], whose copy names the contact itself ("{name}’s safety number changed. Compare
//! before sending."), and [`TrustAlert::new`], the contact's name in bold, a separator (`·`), then the copy.
//!
//! The shared `Banner` takes one plain text, so the alert draws the banner's own box (the same tokens, the 3px danger bar)
//! with its own glyph and text runs. Debug selectors: `trust-alert-glyph-<icon>`, `trust-alert-name`, `trust-alert-sep`,
//! `trust-alert-copy`.

use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, Styled, Window, div, px,
};

use crate::components::banner::BannerTone;
use crate::components::button::Button;
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::Density;
use crate::text::{flow_paragraph, line, line_height};
use crate::tokens::{color, font, text};

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The alert's glyph: a shield, so a changed identity does not read as an error to dismiss.
pub const GLYPH: IconName = IconName::Shield;

#[derive(IntoElement)]
pub struct TrustAlert {
    id: ElementId,
    name: Option<SharedString>,
    copy: SharedString,
    action: Option<(SharedString, ClickHandler)>,
    probe: Option<AnyElement>,
}

impl TrustAlert {
    /// The name in bold, a separator, then `copy` (`privacy.changedNoKey`, already translated).
    pub fn new(
        id: impl Into<ElementId>,
        name: impl Into<SharedString>,
        copy: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: Some(name.into()),
            copy: copy.into(),
            action: None,
            probe: None,
        }
    }

    /// `copy` names the contact itself (`privacy.changedAlert`, already filled in): no separate bold name.
    pub fn sentence(id: impl Into<ElementId>, copy: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: None,
            copy: copy.into(),
            action: None,
            probe: None,
        }
    }

    /// The Compare action (`privacy.compare`), only when there is a key to compare.
    pub fn compare(
        mut self,
        label: impl Into<SharedString>,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Box::new(on_click)));
        self
    }

    /// Drawn over the Compare button's box (absolutely placed; the app's automation probe, so a test can press it).
    pub fn compare_probe(mut self, probe: impl IntoElement) -> Self {
        self.probe = Some(probe.into_any_element());
        self
    }
}

impl RenderOnce for TrustAlert {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let accent = BannerTone::Danger.accent();
        // A Banner: the window's density steps its padding, and its text takes the root's `--line-height`.
        let density = Density::of(window, cx);
        let lh = line_height(text::SM, density.line_height());
        let glyph = div()
            .flex_none()
            .debug_selector(|| format!("trust-alert-glyph-{}", GLYPH.name()))
            .child(Icon::new(GLYPH).size(px(14.0)).color(accent));
        let mut message = div().flex_1().min_w_0().flex().items_start().gap(px(8.0));
        if let Some(name) = self.name {
            message = message
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "trust-alert-name".to_owned())
                        .child(line(name, text::SM, lh, color::FG).weight(font::WEIGHT_DISPLAY)),
                )
                .child(
                    div()
                        .flex_none()
                        .debug_selector(|| "trust-alert-sep".to_owned())
                        .child(line("·", text::SM, lh, color::FG_3)),
                );
        }
        message = message.child(
            div()
                .flex_1()
                .min_w_0()
                .debug_selector(|| "trust-alert-copy".to_owned())
                .child(flow_paragraph(self.copy, text::SM, lh, color::FG)),
        );
        let id = self.id.clone();
        let mut root = div()
            .id(self.id)
            .relative()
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
            .child(glyph)
            .child(message)
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.0))
                    .bg(accent),
            );
        if let Some((label, handler)) = self.action {
            root = root.child(
                div()
                    .flex_none()
                    .relative()
                    .child(Button::new((id, "compare"), label).on_click(handler))
                    .children(self.probe),
            );
        }
        root
    }
}
