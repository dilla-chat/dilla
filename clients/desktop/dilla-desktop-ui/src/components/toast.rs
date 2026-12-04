//! `Toast` (packages/ui/src/Toast): the prototype's single toast. One toast shows at a time for 2.4 s ([`TOAST_MS`], the UI
//! timeout); a new one replaces it and restarts the timer. Any code with an `&mut App` shows one with [`show_toast`]; one
//! [`ToastHost`] at the window root draws it, 24px above the bottom edge and centred (38px tall with its edge).

use std::time::Duration;

use gpui::{
    App, ElementId, Global, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, WindowId, div, px,
};

use crate::a11y::{Accessible, Live, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::shadow_toast;
use crate::text::{line, line_height};
use crate::tokens::{color, radius, text};

/// Toast.tsx: how long a toast shows.
pub const TOAST_MS: u64 = 2400;

/// What a toast reports. The prototype's toast is only ever a success (a check); a refusal or a failure is an
/// [`ToastKind::Error`] (Jonas 2026-12-04, after a refused music control showed a green check).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastKind {
    /// Something worked: the check, in the success colour.
    #[default]
    Success,
    /// Something was refused or failed: the alert, in the danger colour.
    Error,
}

/// The icon and colour a toast of `kind` draws before its text.
pub fn icon_of(kind: ToastKind) -> (IconName, gpui::Hsla) {
    match kind {
        ToastKind::Success => (IconName::Check, color::OK),
        ToastKind::Error => (IconName::TriangleAlert, color::DANGER),
    }
}

#[derive(Default)]
struct Toasts {
    /// The text showing, its sequence number (a timer only ends the toast it was started for), the window it was
    /// shown for (`None`: every window) and its kind.
    current: Option<(SharedString, u64, Option<WindowId>, ToastKind)>,
    n: u64,
    /// A frozen clock (a drawn fixture's, as the web shooter's browser has): a toast never ends, so the frame holds it.
    frozen: bool,
}

impl Global for Toasts {}

/// The toasts stop ending: the clock of a drawn fixture is frozen, as the web shooter's browser clock is, so a toast stays on
/// screen for the frame (the parity harness's fixture windows).
pub fn freeze(cx: &mut App) {
    if !cx.has_global::<Toasts>() {
        cx.set_global(Toasts::default());
    }
    cx.global_mut::<Toasts>().frozen = true;
}

/// How many toasts were shown so far (tests count the toasts an action caused, which one slot of text cannot).
pub fn shown_count(cx: &App) -> u64 {
    cx.try_global::<Toasts>().map_or(0, |t| t.n)
}

/// The text of the toast showing now, if any.
pub fn current(cx: &App) -> Option<SharedString> {
    cx.try_global::<Toasts>()
        .and_then(|t| t.current.as_ref().map(|(text, _, _, _)| text.clone()))
}

/// The text of the toast `window` shows now: one shown for it, or for every window.
pub fn current_in(window: WindowId, cx: &App) -> Option<SharedString> {
    cx.try_global::<Toasts>().and_then(|t| {
        t.current
            .as_ref()
            .filter(|(_, _, w, _)| w.is_none_or(|w| w == window))
            .map(|(text, _, _, _)| text.clone())
    })
}

/// The kind of the toast `window` shows now, if any.
pub fn kind_in(window: WindowId, cx: &App) -> Option<ToastKind> {
    cx.try_global::<Toasts>().and_then(|t| {
        t.current
            .as_ref()
            .filter(|(_, _, w, _)| w.is_none_or(|w| w == window))
            .map(|(_, _, _, kind)| *kind)
    })
}

/// Shows `text` as the toast of the window that has the keyboard (every window when none has it), replacing one
/// already showing, and ends it after [`TOAST_MS`].
pub fn show_toast(text: impl Into<SharedString>, cx: &mut App) {
    let window = cx.active_window().map(|w| w.window_id());
    show_toast_in(window, text, cx);
}

/// Shows `text` as the success toast of `window` (`None`: every window).
pub fn show_toast_in(window: Option<WindowId>, text: impl Into<SharedString>, cx: &mut App) {
    show_kind_in(window, text, ToastKind::Success, cx);
}

/// Shows `text` as the error toast of `window` (`None`: every window): a refusal or a failure, with the alert icon.
pub fn show_error_toast_in(window: Option<WindowId>, text: impl Into<SharedString>, cx: &mut App) {
    show_kind_in(window, text, ToastKind::Error, cx);
}

fn show_kind_in(
    window: Option<WindowId>,
    text: impl Into<SharedString>,
    kind: ToastKind,
    cx: &mut App,
) {
    let text = text.into();
    if !cx.has_global::<Toasts>() {
        cx.set_global(Toasts::default());
    }
    let (n, frozen) = {
        let toasts = cx.global_mut::<Toasts>();
        toasts.n += 1;
        toasts.current = Some((text, toasts.n, window, kind));
        (toasts.n, toasts.frozen)
    };
    cx.refresh_windows();
    if frozen {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(TOAST_MS))
            .await;
        cx.update(|cx| {
            let toasts = cx.global_mut::<Toasts>();
            if toasts.current.as_ref().is_some_and(|(_, k, _, _)| *k == n) {
                toasts.current = None;
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// The toast region: render it last in the window's root (it is positioned against that root).
#[derive(IntoElement)]
pub struct ToastHost {
    id: ElementId,
}

impl ToastHost {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self { id: id.into() }
    }
}

impl RenderOnce for ToastHost {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let region = div()
            .id(self.id.clone())
            .absolute()
            .left(px(8.0))
            .right(px(8.0))
            .bottom(px(24.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.0));
        let window_id = window.window_handle().window_id();
        let n = cx
            .try_global::<Toasts>()
            .and_then(|t| t.current.as_ref().map(|(_, n, _, _)| *n))
            .unwrap_or_default();
        let kind = kind_in(window_id, cx).unwrap_or_default();
        match current_in(window_id, cx) {
            None => region,
            // `role="status"`: read out once as it appears (each toast is a new node, so a repeated "Copied" is too).
            Some(message) => {
                let enter = (self.id.clone(), format!("toast-enter-{n}"));
                let toast = div()
                    .id((self.id, format!("toast-{n}")))
                    .a11y(Role::Status, message.clone())
                    .aria_value(message.clone())
                    .live(Live::Polite)
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .min_h(px(38.0))
                    .px(px(14.0))
                    .py(px(6.0))
                    .bg(color::TOAST)
                    .border_1()
                    .border_color(color::LINE_STRONG)
                    .rounded(radius::LG)
                    .shadow(shadow_toast())
                    .child({
                        let (icon, ink) = icon_of(kind);
                        div()
                            .flex_none()
                            .debug_selector(move || format!("toast-icon-{}", icon.name()))
                            .child(Icon::new(icon).size(px(14.0)).color(ink))
                    })
                    .child(line(
                        message,
                        text::UI,
                        line_height(text::UI, 1.5),
                        color::FG,
                    ));
                // Toast.css:7: `d-toast` over `--duration-toast`, each toast on its own.
                region.child(crate::motion::toast_in(toast, enter, cx))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jonas 2026-12-04: a refusal showed the success check. An error toast draws the alert in the danger colour and no
    /// check; a success toast keeps the check.
    #[gpui::test]
    fn an_error_toast_has_no_check_icon(cx: &mut gpui::TestAppContext) {
        struct Host;
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div().size_full().relative().child(ToastHost::new("t"))
            }
        }
        let (_, vcx) = cx.add_window_view(|_, _| Host);
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.update(|_, cx| show_error_toast_in(Some(w), "A DJ must control music", cx));
        vcx.run_until_parked();
        assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Error));
        assert!(
            vcx.debug_bounds("toast-icon-check").is_none(),
            "a check on an error"
        );
        assert!(
            vcx.debug_bounds("toast-icon-triangle-alert").is_some(),
            "no alert"
        );
        assert_eq!(icon_of(ToastKind::Error).1, color::DANGER);
        vcx.update(|_, cx| show_toast_in(Some(w), "Saved", cx));
        vcx.run_until_parked();
        assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Success));
        assert!(
            vcx.debug_bounds("toast-icon-check").is_some(),
            "the success check"
        );
        assert!(vcx.debug_bounds("toast-icon-triangle-alert").is_none());
        assert_eq!(icon_of(ToastKind::Success), (IconName::Check, color::OK));
    }

    #[test]
    fn a_toast_shows_for_2_4_seconds() {
        assert_eq!(TOAST_MS, 2400);
    }

    /// The toast names its window, as every caller in the app does (`tests/toasts.rs` flags a toast for every window).
    #[gpui::test]
    fn a_toast_ends_on_its_timer_unless_the_clock_is_frozen(cx: &mut gpui::TestAppContext) {
        let later = Duration::from_millis(TOAST_MS + 100);
        let w = cx
            .add_empty_window()
            .update(|window, _| window.window_handle().window_id());
        cx.update(|cx| show_toast_in(Some(w), "gone", cx));
        assert!(cx.update(|cx| current_in(w, cx).is_some()));
        cx.executor().advance_clock(later);
        cx.run_until_parked();
        assert!(
            cx.update(|cx| current_in(w, cx).is_none()),
            "the timer ended it"
        );
        cx.update(|cx| {
            freeze(cx);
            show_toast_in(Some(w), "stays", cx);
        });
        cx.executor().advance_clock(later);
        cx.run_until_parked();
        assert_eq!(
            cx.update(|cx| current_in(w, cx)).as_deref(),
            Some("stays"),
            "a frozen clock holds it"
        );
    }
}
