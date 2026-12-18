//! The settings `footer` (packages/ui/src/SettingsFrame/SettingsFooter): a status line (`--fg-3`, 12.5px) at the left and
//! the actions at the right, wrapping on a narrow pane. The status is a polite live region on the web; here the host
//! announces it through the screen's accessibility tree.
//!
//! [`DraftBar`] is the redesign's floating draft bar (README §4); `SettingsFooter` stays until both hosts use it.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, Styled, Window, div, px,
};

use super::super::button::{Button, ButtonSize, ButtonVariant};
use crate::a11y::{Accessible, Live, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::text::line;
use crate::tokens::{color, text};

#[derive(IntoElement)]
pub struct SettingsFooter {
    id: ElementId,
    status: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl SettingsFooter {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            status: None,
            actions: Vec::new(),
        }
    }

    pub fn status(mut self, status: impl Into<SharedString>) -> Self {
        self.status = Some(status.into());
        self
    }

    /// One action (a button); the actions sit at the right in the order given.
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }
}

impl RenderOnce for SettingsFooter {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .id(self.id)
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_x(px(16.0))
            .gap_y(px(8.0))
            .w_full()
            .child(
                div()
                    .flex_1()
                    .min_w(px(192.0))
                    .children(self.status.map(|status| {
                        line(
                            status,
                            text::SM,
                            crate::text::root_line_height(text::SM),
                            color::FG_3,
                        )
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .ml_auto()
                    .children(self.actions),
            )
    }
}

/// What a section's draft is doing (README §4): unsaved (Save only while the draft is valid), saving, saved or failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DraftState {
    Unsaved { can_save: bool },
    Saving,
    Saved,
    Failed,
}

/// The draft bar's words, from the host (`settingsRedesign.draft.*`, and Reset and Save).
#[derive(Clone, Debug, Default)]
pub struct DraftLabels {
    pub unsaved: SharedString,
    pub saving: SharedString,
    pub saved: SharedString,
    pub failed: SharedString,
    pub reset: SharedString,
    pub save: SharedString,
}

/// The draft bar's sizes (METRICS.md "Draft bar"): 52 high (border box), padding 10 / 10 / 10 / 16, radius 10.
pub mod draft_metrics {
    pub const HEIGHT: f32 = 52.0;
    pub const PAD_Y: f32 = 10.0;
    pub const PAD_RIGHT: f32 = 10.0;
    pub const PAD_LEFT: f32 = 16.0;
    pub const RADIUS: f32 = 10.0;
    /// Between the buttons, and between the status and the buttons.
    pub const GAP: f32 = 8.0;
    /// The saved check, as the row's "Saved" slot draws it: 11 px with a 5 gap.
    pub const CHECK: f32 = 11.0;
    pub const CHECK_GAP: f32 = 5.0;
}

/// The bar's edge: `danger-border` once a save failed, else `hairline-2`.
pub fn draft_border(state: DraftState) -> Hsla {
    match state {
        DraftState::Failed => color::DANGER_BORDER,
        _ => color::HAIRLINE_2,
    }
}

type DraftHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

/// The floating draft bar (README §4, METRICS.md "Draft bar"): "Unsaved changes" with Reset and Save; "Saving…" while
/// the save runs; "✓ Saved" with no buttons once it lands; on failure the message, a `danger-border` edge and both
/// buttons again. The status is a polite live region, so each change is read out. The frame places it
/// ([`super::frame::SettingsFrame::draft_bar`]).
#[derive(IntoElement)]
pub struct DraftBar {
    id: ElementId,
    state: DraftState,
    labels: DraftLabels,
    on_reset: Option<DraftHandler>,
    on_save: Option<DraftHandler>,
    save_overlay: Option<AnyElement>,
}

impl DraftBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            state: DraftState::Unsaved { can_save: true },
            labels: DraftLabels::default(),
            on_reset: None,
            on_save: None,
            save_overlay: None,
        }
    }

    /// An invisible element laid over the Save button (the app's automation probe that records where Save is drawn).
    pub fn save_overlay(mut self, overlay: impl IntoElement) -> Self {
        self.save_overlay = Some(overlay.into_any_element());
        self
    }

    pub fn labels(mut self, labels: DraftLabels) -> Self {
        self.labels = labels;
        self
    }

    pub fn state(mut self, state: DraftState) -> Self {
        self.state = state;
        self
    }

    pub fn on_reset(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_reset = Some(Rc::new(handler));
        self
    }

    pub fn on_save(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_save = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for DraftBar {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        use draft_metrics as m;
        let l = &self.labels;
        let (status, status_color) = match self.state {
            DraftState::Unsaved { .. } => (l.unsaved.clone(), color::FG_2),
            DraftState::Saving => (l.saving.clone(), color::FG_2),
            DraftState::Saved => (l.saved.clone(), color::OK),
            DraftState::Failed => (l.failed.clone(), color::DANGER),
        };
        // The status: a polite live region; its name is what the reader says when it changes.
        let status_node = div()
            .id((self.id.clone(), "status"))
            .debug_selector(|| "draft-bar-status".to_owned())
            .a11y(Role::Status, status.clone())
            .live(Live::Polite)
            .flex()
            .items_center()
            .gap(px(m::CHECK_GAP))
            .flex_1()
            .min_w_0()
            .when(self.state == DraftState::Saved, |d| {
                d.child(
                    Icon::new(IconName::Check)
                        .size(px(m::CHECK))
                        .color(color::OK),
                )
            })
            .child(
                line(
                    status,
                    text::UI,
                    crate::text::root_line_height(text::UI),
                    status_color,
                )
                .ellipsis(),
            );
        let mut bar = div()
            .id(self.id.clone())
            .debug_selector(|| "draft-bar".to_owned())
            .flex()
            .items_center()
            .gap(px(m::GAP))
            .w_full()
            .h(px(m::HEIGHT))
            .py(px(m::PAD_Y))
            .pl(px(m::PAD_LEFT))
            .pr(px(m::PAD_RIGHT))
            .rounded(px(m::RADIUS))
            .border_1()
            .border_color(draft_border(self.state))
            .bg(color::SURFACE_2)
            .shadow(crate::metrics::shadow_2())
            .child(status_node);
        if self.state != DraftState::Saved {
            let busy = self.state == DraftState::Saving;
            let can_save = match self.state {
                DraftState::Unsaved { can_save } => can_save,
                DraftState::Failed => true,
                DraftState::Saving | DraftState::Saved => false,
            };
            let (reset, save) = (self.on_reset, self.on_save);
            bar = bar.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(m::GAP))
                    .child(
                        div().debug_selector(|| "draft-bar-reset".to_owned()).child(
                            Button::new((self.id.clone(), "reset"), l.reset.clone())
                                .variant(ButtonVariant::Ghost)
                                .size(ButtonSize::SettingsRow)
                                .disabled(busy)
                                .on_click(move |_, window, cx| {
                                    if let Some(h) = &reset {
                                        h(window, cx);
                                    }
                                }),
                        ),
                    )
                    .child(
                        div()
                            .debug_selector(|| "draft-bar-save".to_owned())
                            .relative()
                            .child(
                                Button::new((self.id.clone(), "save"), l.save.clone())
                                    .variant(ButtonVariant::Accent)
                                    .size(ButtonSize::SettingsRow)
                                    .disabled(!can_save)
                                    .on_click(move |_, window, cx| {
                                        if let Some(h) = &save {
                                            h(window, cx);
                                        }
                                    }),
                            )
                            .children(self.save_overlay),
                    ),
            );
        }
        bar
    }
}
