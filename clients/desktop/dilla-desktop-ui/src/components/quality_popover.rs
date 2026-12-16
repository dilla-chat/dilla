//! The share dialog's quality control (docs/design/signal/share/share.html): [`QualityButton`], a 32px button in the
//! footer showing the setting ("1080p · 30 fps") between a sliders glyph and a chevron, and [`quality_popover`], the 300px
//! panel it opens above itself: Resolution and Frame rate as the existing [`Segmented`], and the estimate line (`--warn`
//! when heavy). A change applies at once; there is no Apply.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ClickEvent, ElementId, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::segmented::Segmented;
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::{css_shadow, focus_ring};
use crate::text::{line, line_height};
use crate::tokens::{color, font, radius, text};

/// The popover's width.
pub const POPOVER_WIDTH: f32 = 300.0;

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, IntoElement)]
pub struct QualityButton {
    id: ElementId,
    /// The setting as shown: "1080p · 30 fps".
    label: SharedString,
    /// The control's accessible name ("Stream quality"); the setting is its description.
    name: SharedString,
    expanded: bool,
    focus: Option<FocusHandle>,
    on_click: Option<OnClick>,
}

impl QualityButton {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        name: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            name: name.into(),
            expanded: false,
            focus: None,
            on_click: None,
        }
    }

    /// Whether its popover is open.
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// The button's focus, when its owner moves focus back to it (its popover closed).
    pub fn focus(mut self, handle: FocusHandle) -> Self {
        self.focus = Some(handle);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for QualityButton {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let on_click = self.on_click;
        div()
            .id(self.id)
            .a11y(Role::Button, self.name)
            .aria_description(self.label.clone())
            .aria_expanded(self.expanded)
            .when_some(self.focus, |b, h| b.track_focus(&h.tab_stop(true)))
            .tab_index(0)
            .h(px(32.0))
            .px(px(10.0))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .border_1()
            .border_color(color::CONTROL_EDGE)
            .rounded(radius::MD)
            .when(self.expanded, |b| b.bg(color::HOVER))
            .cursor_pointer()
            .hover(|s| s.bg(color::HOVER))
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(
                Icon::new(IconName::SlidersHorizontal)
                    .size(px(13.0))
                    .color(color::FG_3),
            )
            .child(line(
                self.label,
                text::BTN,
                line_height(text::BTN, 1.3),
                color::FG_STRONG,
            ))
            .child(
                Icon::new(IconName::ChevronDown)
                    .size(px(12.0))
                    .color(color::FG_3),
            )
            .on_click(move |event, window, cx| {
                if let Some(f) = &on_click {
                    f(event, window, cx);
                }
            })
    }
}

/// What the popover shows.
#[derive(Clone, Debug)]
pub struct QualityOptions {
    /// The popover's accessible name ("Stream quality").
    pub name: SharedString,
    pub resolution_label: SharedString,
    pub frame_rate_label: SharedString,
    /// (value, label) of each resolution, in order.
    pub resolutions: Vec<(SharedString, SharedString)>,
    pub resolution: SharedString,
    pub frame_rates: Vec<u32>,
    pub frame_rate: u32,
    /// "About 4 Mb/s up".
    pub estimate: SharedString,
    /// The link may not carry it: the estimate is `--warn`.
    pub heavy: bool,
}

/// A change in the popover.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QualityChange {
    /// A resolution's value.
    Resolution(SharedString),
    FrameRate(u32),
}

fn heading(text_: &SharedString) -> impl IntoElement {
    line(text_.to_uppercase(), text::MICRO, 14.0, color::FG_3).weight(font::WEIGHT_LABEL)
}

/// The 300px popover: draw it above [`QualityButton`]. `on_change` hears each press, which applies at once.
pub fn quality_popover(
    id: impl Into<ElementId>,
    options: QualityOptions,
    on_change: impl Fn(QualityChange, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let id: ElementId = id.into();
    let on_change = Rc::new(on_change);
    let resolutions: Vec<(&str, &str)> = options
        .resolutions
        .iter()
        .map(|(v, l)| (v.as_ref(), l.as_ref()))
        .collect();
    let rates: Vec<String> = options.frame_rates.iter().map(u32::to_string).collect();
    let rate_options: Vec<(&str, &str)> = rates.iter().map(|r| (r.as_str(), r.as_str())).collect();
    let (on_res, on_rate) = (on_change.clone(), on_change);
    div()
        .id((id.clone(), "panel"))
        .modal_dialog(options.name.clone())
        .occlude()
        .w(px(POPOVER_WIDTH))
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .bg(color::SURFACE)
        .border_1()
        .border_color(color::CONTROL_EDGE_FIELD)
        .rounded(radius::XL)
        .shadow(css_shadow(gpui::hsla(0.0, 0.0, 0.0, 0.55), 20.0, 50.0))
        .child(heading(&options.resolution_label))
        .child(
            Segmented::new(
                ElementId::from(SharedString::from(format!("{id}-resolution"))),
                &resolutions,
                options.resolution.clone(),
            )
            .label(options.resolution_label.clone())
            .on_change(move |v, window, cx| {
                on_res(QualityChange::Resolution(v.to_owned().into()), window, cx);
            }),
        )
        .child(heading(&options.frame_rate_label))
        .child(
            Segmented::new(
                ElementId::from(SharedString::from(format!("{id}-frame-rate"))),
                &rate_options,
                options.frame_rate.to_string(),
            )
            .label(options.frame_rate_label.clone())
            .on_change(move |v, window, cx| {
                if let Ok(fps) = v.parse() {
                    on_rate(QualityChange::FrameRate(fps), window, cx);
                }
            }),
        )
        .child(line(
            options.estimate.clone(),
            text::META,
            line_height(text::META, 1.4),
            if options.heavy {
                color::WARN
            } else {
                color::FG_3
            },
        ))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    struct Host(Box<dyn Fn() -> AnyElement>);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            (self.0)()
        }
    }

    fn options() -> QualityOptions {
        QualityOptions {
            name: "Stream quality".into(),
            resolution_label: "Resolution".into(),
            frame_rate_label: "Frame rate".into(),
            resolutions: ["720p", "1080p", "1440p", "Source"]
                .map(|r| (r.into(), r.into()))
                .to_vec(),
            resolution: "1080p".into(),
            frame_rates: vec![15, 30, 60],
            frame_rate: 30,
            estimate: "About 4 Mb/s up".into(),
            heavy: false,
        }
    }

    /// The popover is 300px wide with a Resolution and a Frame rate group, and a press on a segment is reported at once.
    #[gpui::test]
    fn the_popover_has_two_segmented_groups_and_reports_a_press(cx: &mut gpui::TestAppContext) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let (_host, vcx) =
            cx.add_window_view(move |_, _| {
                let log = log.clone();
                Host(Box::new(move || {
                    let log = log.clone();
                    div()
                        .flex()
                        .child(div().debug_selector(|| "popover".to_owned()).child(
                            quality_popover("q", options(), move |c, _, _| {
                                log.borrow_mut().push(c);
                            }),
                        ))
                        .into_any_element()
                }))
            });
        vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
        vcx.run_until_parked();
        let panel = vcx.debug_bounds("popover").expect("the popover");
        assert_eq!(f32::from(panel.size.width), POPOVER_WIDTH);
        let groups = vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            u.nodes
                .iter()
                .filter(|(_, n)| n.role() == gpui::accesskit::Role::RadioGroup)
                .map(|(_, n)| n.label().unwrap_or_default().to_owned())
                .collect::<Vec<_>>()
        });
        assert_eq!(groups.len(), 2);
        assert!(groups.contains(&"Resolution".to_owned()));
        assert!(groups.contains(&"Frame rate".to_owned()));
        let seg = vcx
            .debug_bounds("segmented-q-frame-rate-60")
            .expect("the 60 fps segment");
        vcx.simulate_click(seg.center(), gpui::Modifiers::none());
        assert_eq!(*seen.borrow(), vec![QualityChange::FrameRate(60)]);
    }
}
