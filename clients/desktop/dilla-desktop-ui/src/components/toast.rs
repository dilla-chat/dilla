//! `Toast` (packages/ui/src/Toast): the prototype's single toast. One toast shows at a time for 2.4 s ([`TOAST_MS`], the UI
//! timeout); a new one replaces it and restarts the timer. Any code with an `&mut App` shows one with [`show_toast`]; one
//! [`ToastHost`] at the window root draws it, 24px above the bottom edge and centred (38px tall with its edge).
//!
//! A toast may carry one action ([`show_toast_with_action_in`]): a ghost button inside the status. It shows for
//! [`ACTION_TOAST_MS`] instead, and does not end while the pointer is over it or its button has the focus.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, ElementId, FocusHandle, Global, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, WindowId, div, px,
};

use super::button::{Button, ButtonSize, ButtonVariant};

use crate::a11y::{Accessible, Live, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::shadow_toast;
use crate::text::{line, line_height};
use crate::tokens::{color, radius, text};

/// Toast.tsx: how long a toast shows.
pub const TOAST_MS: u64 = 2400;

/// How long a toast with an action shows: long enough to read it and reach its button. The timer starts again while
/// the toast is hovered or its button has the focus, and [`freeze`] holds it as it holds every toast.
pub const ACTION_TOAST_MS: u64 = 8_000;

/// What a toast reports. The prototype's toast is only ever a success (a check); a refusal or a failure is an
/// [`ToastKind::Error`] (Jonas 2026-12-04, after a refused music control showed a green check).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ToastKind {
    /// Something worked: the check, in the success colour.
    #[default]
    Success,
    /// Something was refused or failed: the alert, in the danger colour.
    Error,
    /// Something to know that is neither a success nor a failure: the sparkles, in `--fg-2`.
    Info,
}

/// What a toast's action does when pressed.
pub type ToastPress = Rc<dyn Fn(&mut Window, &mut App)>;

/// A toast's one action: its button's id and label, and what a press does (the toast ends first).
#[derive(Clone)]
pub struct ToastAction {
    pub id: SharedString,
    pub label: SharedString,
    pub on_press: ToastPress,
}

/// The icon and colour a toast of `kind` draws before its text.
pub fn icon_of(kind: ToastKind) -> (IconName, gpui::Hsla) {
    match kind {
        ToastKind::Success => (IconName::Check, color::OK),
        ToastKind::Error => (IconName::TriangleAlert, color::DANGER),
        ToastKind::Info => (IconName::Sparkles, color::FG_2),
    }
}

/// The toast showing.
struct Current {
    text: SharedString,
    /// Its sequence number: a timer only ends the toast it was started for.
    n: u64,
    /// The window it was shown for (`None`: every window).
    window: Option<WindowId>,
    kind: ToastKind,
    action: Option<ToastAction>,
    /// The action button's focus handle (with an action only).
    focus: Option<FocusHandle>,
    /// The pointer is over the toast, or its button has the focus (as last drawn): its timer starts again.
    hovered: bool,
    focused: bool,
}

impl Current {
    fn shows_in(&self, window: WindowId) -> bool {
        self.window.is_none_or(|w| w == window)
    }
}

#[derive(Default)]
struct Toasts {
    current: Option<Current>,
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
        .and_then(|t| t.current.as_ref().map(|c| c.text.clone()))
}

fn current_of(window: WindowId, cx: &App) -> Option<&Current> {
    cx.try_global::<Toasts>()
        .and_then(|t| t.current.as_ref())
        .filter(|c| c.shows_in(window))
}

/// The text of the toast `window` shows now: one shown for it, or for every window.
pub fn current_in(window: WindowId, cx: &App) -> Option<SharedString> {
    current_of(window, cx).map(|c| c.text.clone())
}

/// The kind of the toast `window` shows now, if any.
pub fn kind_in(window: WindowId, cx: &App) -> Option<ToastKind> {
    current_of(window, cx).map(|c| c.kind)
}

/// The label of the action of the toast `window` shows now, if it has one.
pub fn action_in(window: WindowId, cx: &App) -> Option<SharedString> {
    current_of(window, cx)
        .and_then(|c| c.action.as_ref())
        .map(|a| a.label.clone())
}

/// The focus handle of the action button of the toast `window` shows now (tests focus it as Tab would).
pub fn action_focus_in(window: WindowId, cx: &App) -> Option<FocusHandle> {
    current_of(window, cx).and_then(|c| c.focus.clone())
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

/// Shows `text` as the toast of `window` (`None`: every window) with one action button, for [`ACTION_TOAST_MS`]: a
/// press ends the toast, then runs the action.
pub fn show_toast_with_action_in(
    window: Option<WindowId>,
    text: impl Into<SharedString>,
    kind: ToastKind,
    action: ToastAction,
    cx: &mut App,
) {
    show(window, text.into(), kind, Some(action), cx);
}

fn show_kind_in(
    window: Option<WindowId>,
    text: impl Into<SharedString>,
    kind: ToastKind,
    cx: &mut App,
) {
    show(window, text.into(), kind, None, cx);
}

fn show(
    window: Option<WindowId>,
    text: SharedString,
    kind: ToastKind,
    action: Option<ToastAction>,
    cx: &mut App,
) {
    if !cx.has_global::<Toasts>() {
        cx.set_global(Toasts::default());
    }
    let lasts = if action.is_some() {
        ACTION_TOAST_MS
    } else {
        TOAST_MS
    };
    // A tab stop: a handle the button is given keeps its own `tab_stop`, which a new handle has off.
    let focus = action.as_ref().map(|_| cx.focus_handle().tab_stop(true));
    let (n, frozen) = {
        let toasts = cx.global_mut::<Toasts>();
        toasts.n += 1;
        toasts.current = Some(Current {
            text,
            n: toasts.n,
            window,
            kind,
            action,
            focus,
            hovered: false,
            focused: false,
        });
        (toasts.n, toasts.frozen)
    };
    cx.refresh_windows();
    if frozen {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(lasts))
                .await;
            // `Some(true)`: still showing and held (hovered or focused), so wait again; `Some(false)`: ended now.
            let held = cx.update(|cx| {
                let toasts = cx.global_mut::<Toasts>();
                match toasts.current.as_ref().filter(|c| c.n == n) {
                    None => None,
                    Some(c) if c.hovered || c.focused => Some(true),
                    Some(_) => {
                        toasts.current = None;
                        cx.refresh_windows();
                        Some(false)
                    }
                }
            });
            if held != Some(true) {
                break;
            }
        }
    })
    .detach();
}

/// Ends toast `n` if it still shows, then runs its action.
fn press(n: u64, window: &mut Window, cx: &mut App) {
    let Some(action) = cx.try_global::<Toasts>().and_then(|t| {
        t.current
            .as_ref()
            .filter(|c| c.n == n)
            .and_then(|c| c.action.clone())
    }) else {
        return;
    };
    cx.global_mut::<Toasts>().current = None;
    cx.refresh_windows();
    (action.on_press)(window, cx);
}

/// Records whether toast `n` is held: hovered, or its button focused.
fn hold(n: u64, hovered: Option<bool>, focused: Option<bool>, cx: &mut App) {
    if let Some(c) = cx
        .global_mut::<Toasts>()
        .current
        .as_mut()
        .filter(|c| c.n == n)
    {
        if let Some(h) = hovered {
            c.hovered = h;
        }
        if let Some(f) = focused {
            c.focused = f;
        }
    }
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
            .and_then(|t| t.current.as_ref().map(|c| c.n))
            .unwrap_or_default();
        let kind = kind_in(window_id, cx).unwrap_or_default();
        let action = current_of(window_id, cx).and_then(|c| c.action.clone().zip(c.focus.clone()));
        if let Some((_, focus)) = &action {
            // The timer reads the focus as last drawn: the button holds the toast while it has the keyboard. Only the
            // window that has the keyboard says so, so an every-window toast drawn in another window never clears it.
            let focused = focus.is_focused(window);
            if focused || window.is_window_active() {
                hold(n, None, Some(focused), cx);
            }
        }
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
                let toast = match action {
                    None => toast,
                    Some((action, focus)) => toast
                        .on_hover(move |hovered, _, cx| hold(n, Some(*hovered), None, cx))
                        .child(
                            div().debug_selector(|| "toast-action".to_owned()).child(
                                Button::new(ElementId::Name(action.id.clone()), action.label)
                                    .variant(ButtonVariant::Ghost)
                                    .size(ButtonSize::SettingsRow)
                                    .focus_handle(&focus)
                                    .on_click(move |_, window, cx| press(n, window, cx)),
                            ),
                        ),
                };
                // The paint-order probe: the toast is drawn over the seasonal snow (tests).
                #[cfg(any(test, feature = "advances-seam"))]
                let toast = toast.child(crate::ledge::paint_mark("toast"));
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

    use gpui::InputEvent as _;

    struct Host;
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().size_full().relative().child(ToastHost::new("t"))
        }
    }

    fn host(cx: &mut gpui::TestAppContext) -> (WindowId, &mut gpui::VisualTestContext) {
        let (_, vcx) = cx.add_window_view(|_, _| Host);
        let w = vcx.update(|window, _| window.window_handle().window_id());
        (w, vcx)
    }

    fn action(count: std::rc::Rc<std::cell::Cell<u32>>) -> ToastAction {
        ToastAction {
            id: "toast-test-action".into(),
            label: "Turn off".into(),
            on_press: std::rc::Rc::new(move |_, _| count.set(count.get() + 1)),
        }
    }

    /// A toast with an action draws its button inside the status and stays 8 s, not 2.4.
    #[gpui::test]
    fn an_action_toast_has_its_button_and_lasts_eight_seconds(cx: &mut gpui::TestAppContext) {
        assert_eq!(ACTION_TOAST_MS, 8_000);
        let (w, vcx) = host(cx);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count.clone()), cx)
        });
        vcx.run_until_parked();
        assert_eq!(
            vcx.update(|_, cx| action_in(w, cx)).as_deref(),
            Some("Turn off")
        );
        assert!(vcx.debug_bounds("toast-action").is_some(), "the button");
        vcx.executor().advance_clock(Duration::from_millis(2_500));
        vcx.run_until_parked();
        assert_eq!(vcx.update(|_, cx| current_in(w, cx)).as_deref(), Some("On"));
        vcx.executor().advance_clock(Duration::from_millis(5_600));
        vcx.run_until_parked();
        assert!(
            vcx.update(|_, cx| current_in(w, cx)).is_none(),
            "gone at 8.1 s"
        );
        assert!(vcx.update(|_, cx| action_in(w, cx)).is_none());
        assert_eq!(count.get(), 0);
    }

    /// While its button has the keyboard focus, an action toast does not end under the person.
    #[gpui::test]
    fn an_action_toast_stays_while_its_button_has_focus(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count), cx)
        });
        vcx.run_until_parked();
        let handle = vcx
            .update(|_, cx| action_focus_in(w, cx))
            .expect("the button's focus handle");
        vcx.update(|window, cx| window.focus(&handle, cx));
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS * 2 + 100));
        vcx.run_until_parked();
        assert_eq!(
            vcx.update(|_, cx| current_in(w, cx)).as_deref(),
            Some("On"),
            "held while focused"
        );
    }

    /// An Info toast draws the sparkles in `--fg-2`, never the success check.
    #[gpui::test]
    fn info_toast_draws_sparkles_not_a_check(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count), cx)
        });
        vcx.run_until_parked();
        assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Info));
        assert!(
            vcx.debug_bounds("toast-icon-sparkles").is_some(),
            "sparkles"
        );
        assert!(vcx.debug_bounds("toast-icon-check").is_none(), "a check");
        assert_eq!(icon_of(ToastKind::Info), (IconName::Sparkles, color::FG_2));
    }

    /// Pressing the button runs the action once and ends the toast. A second click on the same button before any
    /// redraw (a double click) reaches the button's handler again and runs nothing.
    #[gpui::test]
    fn the_action_runs_once_on_press(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count.clone()), cx)
        });
        vcx.run_until_parked();
        let n = vcx.update(|_, cx| shown_count(cx));
        let at = vcx
            .debug_bounds("toast-action")
            .expect("the button")
            .center();
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.simulate_click(at, gpui::Modifiers::none());
        vcx.update(|window, cx| press(n, window, cx));
        vcx.run_until_parked();
        assert_eq!(count.get(), 1, "exactly once");
        assert!(
            vcx.update(|_, cx| current_in(w, cx)).is_none(),
            "the toast ends"
        );
    }

    /// Enter on the focused button runs the action once, as a click does; so does Space on a new toast.
    #[gpui::test]
    fn enter_or_space_on_the_focused_button_runs_it_once(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        for key in ["enter", "space"] {
            let count = std::rc::Rc::new(std::cell::Cell::new(0));
            vcx.update(|_, cx| {
                show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count.clone()), cx)
            });
            vcx.run_until_parked();
            let handle = vcx
                .update(|_, cx| action_focus_in(w, cx))
                .expect("the button's focus handle");
            vcx.update(|window, cx| window.focus(&handle, cx));
            vcx.run_until_parked();
            // A key's press and release, as the platform sends them: GPUI clicks a focused element on the release.
            let keystroke = gpui::Keystroke::parse(key).expect("a key");
            vcx.update(|window, cx| {
                window.dispatch_event(
                    gpui::KeyDownEvent {
                        keystroke: keystroke.clone(),
                        is_held: false,
                        prefer_character_input: false,
                    }
                    .to_platform_input(),
                    cx,
                );
                window.dispatch_event(gpui::KeyUpEvent { keystroke }.to_platform_input(), cx);
            });
            vcx.run_until_parked();
            assert_eq!(count.get(), 1, "{key}");
            assert!(vcx.update(|_, cx| current_in(w, cx)).is_none(), "{key}");
        }
    }

    /// While the pointer is over the toast, its timer starts again: still shown after 8.1 s.
    #[gpui::test]
    fn a_hovered_action_toast_stays(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count), cx)
        });
        vcx.run_until_parked();
        let n = vcx.update(|_, cx| shown_count(cx));
        vcx.update(|_, cx| hold(n, Some(true), None, cx));
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS + 100));
        vcx.run_until_parked();
        assert_eq!(vcx.update(|_, cx| current_in(w, cx)).as_deref(), Some("On"));
        vcx.update(|_, cx| hold(n, Some(false), None, cx));
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS + 100));
        vcx.run_until_parked();
        assert!(
            vcx.update(|_, cx| current_in(w, cx)).is_none(),
            "ends once let go"
        );
    }

    /// A frozen clock holds an action toast as it holds any toast.
    #[gpui::test]
    fn freeze_holds_an_action_toast(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            freeze(cx);
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count), cx);
        });
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS * 3));
        vcx.run_until_parked();
        assert_eq!(vcx.update(|_, cx| current_in(w, cx)).as_deref(), Some("On"));
        assert_eq!(
            vcx.update(|_, cx| action_in(w, cx)).as_deref(),
            Some("Turn off")
        );
    }

    /// A new toast takes no focus: its button is not focused. In the tree it is a button inside the status.
    #[gpui::test]
    fn the_button_is_unfocused_and_a_button_inside_the_status(cx: &mut gpui::TestAppContext) {
        use gpui::accesskit::Role as Ak;
        let (w, vcx) = host(cx);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count), cx)
        });
        vcx.run_until_parked();
        let handle = vcx
            .update(|_, cx| action_focus_in(w, cx))
            .expect("a handle");
        assert!(
            !vcx.update(|window, _| handle.is_focused(window)),
            "not focused"
        );
        let (status_has_button, buttons) = vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            let by_id: std::collections::HashMap<_, _> = u.nodes.iter().cloned().collect();
            let status = u
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Ak::Status)
                .map(|(id, _)| *id)
                .expect("the status");
            // Depth-first under the status.
            let mut stack = vec![status];
            let mut found = false;
            while let Some(id) = stack.pop() {
                let node = &by_id[&id];
                if id != status && node.role() == Ak::Button && node.label() == Some("Turn off") {
                    found = true;
                }
                stack.extend(node.children().iter().copied());
            }
            let buttons = u
                .nodes
                .iter()
                .filter(|(_, n)| n.role() == Ak::Button)
                .count();
            (found, buttons)
        });
        assert!(status_has_button, "a Turn off button inside the status");
        assert_eq!(buttons, 1);
    }

    /// The window's root, holding the focus, and the toast.
    struct Rooted {
        root: FocusHandle,
    }
    impl gpui::Render for Rooted {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div()
                .id("root")
                .track_focus(&self.root)
                .size_full()
                .relative()
                .child(ToastHost::new("t"))
        }
    }

    /// Tab (`focus_next`) from the window's root reaches the action button: its handle is a tab stop.
    #[gpui::test]
    fn focus_next_from_the_root_reaches_the_button(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = cx.add_window_view(|_, cx| Rooted {
            root: cx.focus_handle(),
        });
        let w = vcx.update(|window, _| window.window_handle().window_id());
        let root = view.read_with(vcx, |v, _| v.root.clone());
        vcx.update(|window, cx| window.focus(&root, cx));
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| {
            show_toast_with_action_in(Some(w), "On", ToastKind::Info, action(count), cx)
        });
        vcx.run_until_parked();
        let button = vcx
            .update(|_, cx| action_focus_in(w, cx))
            .expect("a handle");
        assert!(!vcx.update(|window, _| button.is_focused(window)));
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            window.focus_next(cx);
        });
        vcx.run_until_parked();
        assert!(
            vcx.update(|window, _| button.is_focused(window)),
            "Tab reaches Turn off"
        );
    }
}
