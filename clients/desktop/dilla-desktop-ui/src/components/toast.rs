//! `Toast` (packages/ui/src/Toast): the prototype's single toast. One toast shows at a time for 2.4 s ([`TOAST_MS`], the UI
//! timeout); a new one replaces it and restarts the timer. Any code with an `&mut App` shows one with [`show_toast`]; one
//! [`ToastHost`] at the window root draws it, 24px above the bottom edge and centred (38px tall with its edge).
//!
//! A toast may carry one action ([`show_toast_with_action_in`]): a ghost button inside the status. It shows for
//! [`ACTION_TOAST_MS`] instead, and does not end while the pointer is over it or its button has the focus.
//!
//! A notice ([`show_notice_in`]) tells the person something they did not ask about: it grows with its text (as far as
//! the window has room), stays [`ACTION_TOAST_MS`] with or without an action, and is drawn in a status region of its own name. The
//! host reads it out once, politely, through the window's announcer, so its caller announces nothing and the drawn
//! text is not live.
//!
//! A notice stands apart from the toast: no toast replaces it, and it stays until its time is up, another notice of its
//! window takes its place, or [`end_notice`] ends it. Its time stands still while a dialog is open in its window. Where
//! the window shows a message column ([`notice_column`]) it stands [`NOTICE_ABOVE`] above that column's composer, in the
//! column, but never higher than [`NOTICE_ABOVE`] under the column's header ([`notice_ceiling`]): with no room between
//! them it stands there, over what is under it. Without a column it stands where a toast does, above it. When a notice
//! goes while its button has the keyboard, the composer gets it.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    App, Bounds, Div, ElementId, FocusHandle, Global, InteractiveElement, IntoElement,
    ParentElement, Pixels, RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled,
    Window, WindowId, canvas, div, px,
};

use gpui::prelude::FluentBuilder as _;

use super::button::{Button, ButtonSize, ButtonVariant, settings_row_width};

use crate::a11y::{Accessible, Live, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::shadow_toast;
use crate::text::{line, line_height, wrap, wrap_clamped};
use crate::tokens::{color, radius, text};

/// Toast.tsx: how long a toast shows.
pub const TOAST_MS: u64 = 2400;

/// How long a toast with an action shows: long enough to read it and reach its button. The timer starts again while
/// the toast is hovered or its button has the focus, and [`freeze`] holds it as it holds every toast.
pub const ACTION_TOAST_MS: u64 = 8_000;

/// A notice whose text takes more lines than this beside its button has the button under it.
pub const NOTICE_LINES: usize = 2;
/// How often a notice's time is counted, so that it can stand still.
const NOTICE_STEP_MS: u64 = 100;
/// What a notice takes besides its lines, at most: its padding and edge, and a button under the text.
const NOTICE_CHROME: f32 = 52.0;
/// The gap between a notice and the composer under it.
pub const NOTICE_ABOVE: f32 = 12.0;
/// The room the toast keeps to its column's or the window's edges, both sides together.
const EDGES: f32 = 32.0;
/// The toast's padding, its icon and the gap between its parts.
const PAD: f32 = 14.0;
const ICON: f32 = 14.0;
const PART_GAP: f32 = 8.0;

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

/// What a toast is drawn and timed as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    /// One line.
    Line,
    /// [`show_notice_in`]: it wraps.
    Notice,
}

/// The toast showing.
#[derive(Clone)]
struct Current {
    text: SharedString,
    /// Its sequence number: a timer only ends the toast it was started for.
    n: u64,
    /// The window it was shown for (`None`: every window).
    window: Option<WindowId>,
    kind: ToastKind,
    action: Option<ToastAction>,
    form: Form,
    /// A notice that has been read out.
    read: bool,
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

/// A window's message column, as last laid out.
#[derive(Default)]
struct Column {
    /// The composer's box and its field's focus.
    composer: Option<(Bounds<Pixels>, FocusHandle)>,
    /// The bottom of the header over the column.
    ceiling: Option<Pixels>,
}

impl Column {
    /// Where it is: what moves a notice.
    fn place(&self) -> Place {
        (self.composer.as_ref().map(|c| c.0), self.ceiling)
    }
}

type Place = (Option<Bounds<Pixels>>, Option<Pixels>);

#[derive(Default)]
struct Toasts {
    current: Option<Current>,
    /// The notices showing: one at most for a window, and one for every window.
    notices: Vec<Current>,
    /// Each window's message column, and where [`notice_column_check`] last saw it.
    column: HashMap<WindowId, Column>,
    seen: HashMap<WindowId, Place>,
    n: u64,
    /// A frozen clock (a drawn fixture's, as the web shooter's browser has): a toast never ends, so the frame holds it.
    frozen: bool,
}

impl Toasts {
    fn find(&mut self, n: u64) -> Option<&mut Current> {
        self.current
            .iter_mut()
            .chain(self.notices.iter_mut())
            .find(|c| c.n == n)
    }

    /// Ends toast `n`; a notice is handed back, for [`give_back`].
    fn end(&mut self, n: u64) -> Option<Current> {
        if self.current.as_ref().is_some_and(|c| c.n == n) {
            self.current = None;
        }
        let at = self.notices.iter().position(|c| c.n == n)?;
        Some(self.notices.remove(at))
    }

    /// The notice `window` shows: its own before one for every window.
    fn notice_of(&self, window: WindowId) -> Option<&Current> {
        self.notices
            .iter()
            .filter(|c| c.shows_in(window))
            .max_by_key(|c| (c.window.is_some(), c.n))
    }

    fn line_of(&self, window: WindowId) -> Option<&Current> {
        self.current.as_ref().filter(|c| c.shows_in(window))
    }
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

/// The text of the newest toast or notice showing now, if any.
pub fn current(cx: &App) -> Option<SharedString> {
    let t = cx.try_global::<Toasts>()?;
    let newest = t.current.iter().chain(&t.notices).max_by_key(|c| c.n);
    newest.map(|c| c.text.clone())
}

/// The newer of the toast and the notice `window` shows.
fn current_of(window: WindowId, cx: &App) -> Option<&Current> {
    let t = cx.try_global::<Toasts>()?;
    [t.line_of(window), t.notice_of(window)]
        .into_iter()
        .flatten()
        .max_by_key(|c| c.n)
}

/// The text of the notice `window` shows now, if any.
pub fn notice_in(window: WindowId, cx: &App) -> Option<SharedString> {
    cx.try_global::<Toasts>()
        .and_then(|t| t.notice_of(window))
        .map(|c| c.text.clone())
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

/// Shows `text` as a notice of `window` (`None`: every window): the info icon, at most [`NOTICE_LINES`] lines, for
/// [`ACTION_TOAST_MS`], with or without an action. Answers its number, for [`end_notice`].
pub fn show_notice_in(
    window: Option<WindowId>,
    text: impl Into<SharedString>,
    action: Option<ToastAction>,
    cx: &mut App,
) -> u64 {
    show(
        window,
        text.into(),
        ToastKind::Info,
        action,
        Form::Notice,
        cx,
    )
}

/// Ends notice `n` if it still shows: what it told of is over.
pub fn end_notice(n: u64, cx: &mut App) {
    if cx.has_global::<Toasts>() {
        if let Some(ended) = cx.global_mut::<Toasts>().end(n) {
            give_back(&ended, cx);
        }
        cx.refresh_windows();
    }
}

/// A notice has gone: where its button had the keyboard, the composer gets it. Nothing else moves the focus.
fn give_back(gone: &Current, cx: &mut App) {
    let Some(button) = &gone.focus else { return };
    for handle in cx.windows() {
        let id = handle.window_id();
        let composer = gone
            .shows_in(id)
            .then(|| cx.global::<Toasts>().column.get(&id))
            .flatten()
            .and_then(|c| c.composer.as_ref())
            .map(|c| c.1.clone());
        let Some(composer) = composer else { continue };
        let button = button.clone();
        // Before the next draw, and not inside this one's window update.
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                if button.is_focused(window) {
                    composer.focus(window, cx);
                }
            });
        });
    }
}

/// Marks its parent, which must be `relative`, as the composer of the window's message column: notices stand above it,
/// and `field` gets the keyboard back from a notice that goes.
pub fn notice_column(field: FocusHandle) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let id = window.window_handle().window_id();
            let column = cx.default_global::<Toasts>().column.entry(id).or_default();
            column.composer = Some((bounds, field.clone()));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Marks its parent, which must be `relative`, as the header over the message column: no notice covers it.
pub fn notice_ceiling() -> impl IntoElement {
    canvas(
        |bounds, window, cx| {
            let id = window.window_handle().window_id();
            let column = cx.default_global::<Toasts>().column.entry(id).or_default();
            column.ceiling = Some(bounds.bottom());
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// The window draws its conversation or screen anew: no column until [`notice_column`] is laid out again.
pub fn forget_notice_column(window: WindowId, cx: &mut App) {
    if cx.has_global::<Toasts>() {
        cx.global_mut::<Toasts>().column.remove(&window);
    }
}

/// Put last in what holds the column: when the column moved (or went) under a notice, the windows are drawn again. The
/// host must be drawn after the screen in the same frame (in the app both are cached views, side by side, so it is), or
/// it reads the column of the frame before.
pub fn notice_column_check() -> impl IntoElement {
    canvas(
        |_, window, cx| {
            let id = window.window_handle().window_id();
            let moved = cx.has_global::<Toasts>() && {
                let t = cx.global_mut::<Toasts>();
                let now = t.column.get(&id).map_or((None, None), Column::place);
                // Against what was seen here, not what the host drew: a redraw is asked for once a move, never again.
                t.notice_of(id).is_some() && t.seen.insert(id, now) != Some(now)
            };
            if moved {
                cx.defer(App::refresh_windows);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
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
    show(window, text.into(), kind, Some(action), Form::Line, cx);
}

fn show_kind_in(
    window: Option<WindowId>,
    text: impl Into<SharedString>,
    kind: ToastKind,
    cx: &mut App,
) {
    show(window, text.into(), kind, None, Form::Line, cx);
}

fn show(
    window: Option<WindowId>,
    text: SharedString,
    kind: ToastKind,
    action: Option<ToastAction>,
    form: Form,
    cx: &mut App,
) -> u64 {
    if !cx.has_global::<Toasts>() {
        cx.set_global(Toasts::default());
    }
    let lasts = if form == Form::Notice || action.is_some() {
        ACTION_TOAST_MS
    } else {
        TOAST_MS
    };
    // A tab stop: a handle the button is given keeps its own `tab_stop`, which a new handle has off.
    let focus = action.as_ref().map(|_| cx.focus_handle().tab_stop(true));
    let (n, frozen, replaced) = {
        let toasts = cx.global_mut::<Toasts>();
        toasts.n += 1;
        let new = Current {
            text,
            n: toasts.n,
            window,
            kind,
            action,
            form,
            read: false,
            focus,
            hovered: false,
            focused: false,
        };
        let mut replaced = Vec::new();
        match form {
            Form::Line => toasts.current = Some(new),
            Form::Notice => {
                let (old, kept) = std::mem::take(&mut toasts.notices)
                    .into_iter()
                    .partition(|c| c.window == window);
                (replaced, toasts.notices) = (old, kept);
                toasts.notices.push(new);
            }
        }
        (toasts.n, toasts.frozen, replaced)
    };
    for old in &replaced {
        give_back(old, cx);
    }
    cx.refresh_windows();
    if frozen {
        return n;
    }
    let step = match form {
        Form::Line => lasts,
        Form::Notice => NOTICE_STEP_MS,
    };
    cx.spawn(async move |cx| {
        let mut left = lasts;
        loop {
            let wait = left.min(step);
            cx.background_executor()
                .timer(Duration::from_millis(wait))
                .await;
            // The time still to run; `None`: over.
            let next = cx.update(|cx| count(n, left, wait, lasts, cx));
            let Some(next) = next else { break };
            left = next;
        }
    })
    .detach();
    n
}

/// `wait` ms of toast `n`'s `left` have passed: what is left now, or `None` once it has gone. A notice's time stands
/// still under a dialog; one that is hovered or focused at its end starts over with `lasts`.
fn count(n: u64, left: u64, wait: u64, lasts: u64, cx: &mut App) -> Option<u64> {
    let toasts = cx.global_mut::<Toasts>();
    let (notice, window, held) = toasts
        .find(n)
        .map(|c| (c.form == Form::Notice, c.window, c.hovered || c.focused))?;
    if notice && window.is_some_and(|w| super::dialog::is_open_in(w, cx)) {
        return Some(left);
    }
    if left > wait {
        return Some(left - wait);
    }
    if held {
        return Some(lasts);
    }
    if let Some(ended) = cx.global_mut::<Toasts>().end(n) {
        give_back(&ended, cx);
    }
    cx.refresh_windows();
    None
}

/// Ends toast `n` if it still shows, then runs its action.
fn press(n: u64, window: &mut Window, cx: &mut App) {
    if !cx.has_global::<Toasts>() {
        return;
    }
    let toasts = cx.global_mut::<Toasts>();
    let Some(action) = toasts.find(n).and_then(|c| c.action.clone()) else {
        return;
    };
    // Before the action runs, which may send the keyboard somewhere of its own.
    if let Some(gone) = toasts.end(n)
        && let Some(button) = &gone.focus
        && button.is_focused(window)
        && let Some(column) = toasts.column.get(&window.window_handle().window_id())
        && let Some((_, composer)) = column.composer.clone()
    {
        composer.focus(window, cx);
    }
    cx.refresh_windows();
    (action.on_press)(window, cx);
}

/// Records whether toast `n` is held: hovered, or its button focused.
fn hold(n: u64, hovered: Option<bool>, focused: Option<bool>, cx: &mut App) {
    if let Some(c) = cx.global_mut::<Toasts>().find(n) {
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
    notice_name: SharedString,
}

impl ToastHost {
    /// `notice_name` is what a screen reader calls the region a notice is drawn in ("Message from Dilla").
    pub fn new(id: impl Into<ElementId>, notice_name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            notice_name: notice_name.into(),
        }
    }
}

impl RenderOnce for ToastHost {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let window_id = window.window_handle().window_id();
        let (line, notice, column) = cx.try_global::<Toasts>().map_or((None, None, None), |t| {
            (
                t.line_of(window_id).cloned(),
                t.notice_of(window_id).cloned(),
                t.column.get(&window_id).map(Column::place),
            )
        });
        // Full width of whatever it is put in, 8px in from each side, `bottom` above the window's bottom edge.
        let region = |bottom: f32| {
            div()
                .absolute()
                .bottom(px(bottom))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.0))
        };
        let mut at_the_foot = region(24.0)
            .id(self.id.clone())
            .left(px(8.0))
            .right(px(8.0));
        let mut over_the_column = None;
        let viewport = window.viewport_size();
        if let Some(shown) = notice {
            held_and_read(&shown, window, cx);
            let (composer, ceiling) = column.unwrap_or((None, None));
            let width = composer.map_or(viewport.width, |c| c.size.width);
            let top = ceiling.map_or(0.0, f32::from) + NOTICE_ABOVE;
            let tall = f32::from(viewport.height) - top - NOTICE_CHROME;
            let lines = (tall / line_height(text::UI, 1.5)).max(1.0) as usize;
            let toast = notice_toast(
                &self.id,
                &shown,
                self.notice_name,
                f32::from(width) - EDGES,
                lines,
            );
            let toast = arriving(&self.id, &shown, toast, cx);
            match composer {
                Some(c) => {
                    let above = f32::from(viewport.height - c.top()) + NOTICE_ABOVE;
                    // Pushed down to the composer; where the room is less than the notice, it starts at the top.
                    over_the_column = Some(
                        region(above)
                            .top(px(top))
                            .left(c.left())
                            .w(c.size.width)
                            .gap_0()
                            .child(div().flex_1().min_h_0())
                            .child(
                                div()
                                    .flex_none()
                                    .w_full()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .child(toast),
                            ),
                    );
                }
                None => at_the_foot = at_the_foot.child(toast),
            }
        }
        if let Some(shown) = line {
            held_and_read(&shown, window, cx);
            let toast = line_toast(&self.id, &shown);
            at_the_foot = at_the_foot.child(arriving(&self.id, &shown, toast, cx));
        }
        div()
            .absolute()
            .inset_0()
            .children(over_the_column)
            .child(at_the_foot)
    }
}

/// What drawing `shown` records: whether its button holds it, and its reading.
fn held_and_read(shown: &Current, window: &mut Window, cx: &mut App) {
    if let Some(focus) = &shown.focus {
        // The timer reads the focus as last drawn: the button holds the toast while it has the keyboard. Only the
        // window that has the keyboard says so, so an every-window toast drawn in another window never clears it.
        let focused = focus.is_focused(window);
        if focused || window.is_window_active() {
            hold(shown.n, None, Some(focused), cx);
        }
    }
    if shown.form == Form::Notice && !shown.read {
        read_out(shown.n, shown.text.clone(), window, cx);
    }
}

/// `toast` as it comes in (Toast.css:7: `d-toast` over `--duration-toast`), each toast on its own.
fn arriving(host: &ElementId, shown: &Current, toast: Stateful<Div>, cx: &App) -> impl IntoElement {
    // The paint-order probe: the toast is drawn over the seasonal snow (tests).
    #[cfg(any(test, feature = "advances-seam"))]
    let toast = toast.child(crate::ledge::paint_mark("toast"));
    let enter = (host.clone(), format!("toast-enter-{}", shown.n));
    crate::motion::toast_in(toast, enter, cx)
}

/// Marks notice `n` read and reads it, after this draw.
fn read_out(n: u64, text: SharedString, window: &mut Window, cx: &mut App) {
    if let Some(c) = cx.global_mut::<Toasts>().find(n) {
        c.read = true;
    }
    window.defer(cx, move |window, cx| {
        crate::a11y::announce_once_polite(text, window, cx);
    });
}

/// A one-line toast: `role="status"`, read out as it appears (each toast is a new node, so a repeated "Copied" is too).
fn line_toast(host: &ElementId, shown: &Current) -> Stateful<Div> {
    let toast = div()
        .id((host.clone(), format!("toast-{}", shown.n)))
        .debug_selector(|| "toast-line".to_owned())
        .a11y(Role::Status, shown.text.clone())
        .aria_value(shown.text.clone())
        .live(Live::Polite);
    let words = line(
        shown.text.clone(),
        text::UI,
        line_height(text::UI, 1.5),
        color::FG,
    );
    dressed(toast, shown, words)
}

/// A notice, `room` wide and `most` lines of text at most: a region named for who speaks, its text a paragraph of its own inside for a reader's
/// cursor. Neither is live: [`read_out`] has read it.
fn notice_toast(
    host: &ElementId,
    shown: &Current,
    name: SharedString,
    room: f32,
    most: usize,
) -> Stateful<Div> {
    let whole = room - 2.0 * PAD - 2.0 - ICON - PART_GAP;
    let beside = shown
        .action
        .as_ref()
        .map_or(whole, |a| whole - PART_GAP - settings_row_width(&a.label));
    // As the boards' row does: a text of many lines beside the button takes the whole width, the button under it.
    let under = shown.action.is_some() && wrap(&shown.text, text::UI, beside).len() > NOTICE_LINES;
    let width = if under { whole } else { beside };
    let lines = wrap_clamped(&shown.text, text::UI, width, most);
    let words = div()
        .id((host.clone(), format!("toast-{}-text", shown.n)))
        .a11y(Role::Paragraph, shown.text.clone())
        .flex()
        .flex_col()
        .min_w_0()
        .max_w(px(width))
        .when(under, |w| w.w(px(width.floor())))
        .children(
            lines
                .into_iter()
                .map(|l| line(l, text::UI, line_height(text::UI, 1.5), color::FG).ellipsis()),
        );
    let toast = div()
        .id((host.clone(), format!("toast-{}", shown.n)))
        .a11y(Role::Status, name)
        .debug_selector(|| "toast-notice".to_owned())
        .when(under, |t| t.w(px(room)).flex_wrap().justify_end());
    dressed(toast, shown, words)
}

/// The toast's look, its icon, `words` and its action. One that stays long is held by the pointer.
fn dressed(toast: Stateful<Div>, shown: &Current, words: impl IntoElement) -> Stateful<Div> {
    let n = shown.n;
    let (icon, ink) = icon_of(shown.kind);
    let toast = toast
        .flex()
        .items_center()
        .gap(px(PART_GAP))
        .min_h(px(38.0))
        .px(px(PAD))
        .py(px(6.0))
        .bg(color::TOAST)
        .border_1()
        .border_color(color::LINE_STRONG)
        .rounded(radius::LG)
        .shadow(shadow_toast())
        .child(
            div()
                .flex_none()
                .debug_selector(move || format!("toast-icon-{}", icon.name()))
                .child(Icon::new(icon).size(px(ICON)).color(ink)),
        )
        .child(words);
    let toast = if shown.form == Form::Notice || shown.action.is_some() {
        toast.on_hover(move |hovered, _, cx| hold(n, Some(*hovered), None, cx))
    } else {
        toast
    };
    match shown.action.clone().zip(shown.focus.clone()) {
        None => toast,
        Some((action, focus)) => toast.child(
            div().debug_selector(|| "toast-action".to_owned()).child(
                Button::new(ElementId::Name(action.id), action.label)
                    .variant(ButtonVariant::Ghost)
                    .size(ButtonSize::SettingsRow)
                    .focus_handle(&focus)
                    .on_click(move |_, window, cx| press(n, window, cx)),
            ),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::AppContext as _;

    /// Jonas 2026-12-04: a refusal showed the success check. An error toast draws the alert in the danger colour and no
    /// check; a success toast keeps the check.
    #[gpui::test]
    fn an_error_toast_has_no_check_icon(cx: &mut gpui::TestAppContext) {
        struct Host;
        impl gpui::Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .relative()
                    .child(ToastHost::new("t", "Message from Dilla"))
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
            div()
                .size_full()
                .relative()
                .child(ToastHost::new("t", "Message from Dilla"))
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

    const LONG: &str = "You were removed from Midgard Crew and the Honourable Company of Longship Builders, Rune \
                        Carvers and Mead Hall Keepers Ltd, so you left its voice.";

    /// The drawn toast's bounds after showing `text` as a notice.
    fn notice(
        vcx: &mut gpui::VisualTestContext,
        w: WindowId,
        text: &'static str,
    ) -> gpui::Bounds<gpui::Pixels> {
        vcx.update(|_, cx| show_notice_in(Some(w), text, None, cx));
        vcx.run_until_parked();
        vcx.debug_bounds("toast-notice").expect("the notice")
    }

    #[gpui::test]
    fn a_long_notice_grows_with_its_text_at_900(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        vcx.simulate_resize(gpui::size(px(900.0), px(560.0)));
        let line = line_height(text::UI, 1.5);
        let one = notice(vcx, w, "You were removed from voice.");
        assert_eq!(
            one.size.height,
            px(38.0),
            "one line keeps the toast's height"
        );
        let two = notice(vcx, w, LONG);
        assert_eq!(two.size.height, px(2.0 * line + 14.0), "two lines");
        assert!(two.size.width <= px(900.0 - 32.0), "{two:?}");
        assert!(
            two.left() >= px(16.0) && two.right() <= px(884.0),
            "{two:?}"
        );
        // A longer text takes the lines it needs.
        let longer: &'static str = Box::leak(LONG.repeat(4).into_boxed_str());
        assert!(notice(vcx, w, longer).size.height >= px(5.0 * line + 14.0));
        // But never more than the window holds.
        let endless: &'static str = Box::leak(LONG.repeat(40).into_boxed_str());
        let all = notice(vcx, w, endless);
        assert!(all.top() >= px(0.0) && all.bottom() <= px(560.0), "{all:?}");
        let longer = endless;
        // The whole text is still what a reader gets.
        assert_eq!(
            vcx.update(|_, cx| current_in(w, cx)).as_deref(),
            Some(longer)
        );
    }

    #[gpui::test]
    fn a_notice_without_an_action_stays_eight_seconds(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        notice(vcx, w, "Voice ended for everyone.");
        assert_eq!(vcx.update(|_, cx| kind_in(w, cx)), Some(ToastKind::Info));
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS - 100));
        vcx.run_until_parked();
        assert!(vcx.update(|_, cx| current_in(w, cx)).is_some(), "at 7.9 s");
        vcx.executor().advance_clock(Duration::from_millis(200));
        vcx.run_until_parked();
        assert!(
            vcx.update(|_, cx| current_in(w, cx)).is_none(),
            "gone at 8.1 s"
        );
    }

    #[gpui::test]
    fn hover_and_focus_still_hold_it(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        // Without an action, the pointer over it holds it.
        let at = notice(vcx, w, "Voice ended for everyone.").center();
        vcx.simulate_mouse_move(at, None, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS * 2));
        vcx.run_until_parked();
        assert!(vcx.update(|_, cx| current_in(w, cx)).is_some(), "hovered");
        vcx.simulate_mouse_move(gpui::point(px(1.0), px(1.0)), None, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS + 100));
        vcx.run_until_parked();
        assert!(vcx.update(|_, cx| current_in(w, cx)).is_none(), "let go");
        // With one, the focus on its button holds it.
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| show_notice_in(Some(w), "Lost", Some(action(count)), cx));
        vcx.run_until_parked();
        let handle = vcx
            .update(|_, cx| action_focus_in(w, cx))
            .expect("the button's focus handle");
        vcx.update(|window, cx| window.focus(&handle, cx));
        vcx.run_until_parked();
        vcx.executor()
            .advance_clock(Duration::from_millis(ACTION_TOAST_MS * 2));
        vcx.run_until_parked();
        assert_eq!(
            vcx.update(|_, cx| current_in(w, cx)).as_deref(),
            Some("Lost")
        );
    }

    #[gpui::test]
    fn other_toasts_keep_their_time(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        for error in [false, true] {
            vcx.update(|_, cx| {
                if error {
                    show_error_toast_in(Some(w), "Saved", cx);
                } else {
                    show_toast_in(Some(w), "Saved", cx);
                }
            });
            vcx.executor()
                .advance_clock(Duration::from_millis(TOAST_MS + 100));
            vcx.run_until_parked();
            assert!(vcx.update(|_, cx| current_in(w, cx)).is_none(), "2.4 s");
        }
    }

    /// A notice is a status region named for who speaks, with its text inside for a reader's cursor; neither is live.
    /// The window's announcer reads it, once and politely, so it is heard on macOS too, and a caller says nothing.
    #[gpui::test]
    fn a_notice_is_read_once_by_the_announcer(cx: &mut gpui::TestAppContext) {
        use crate::a11y::{
            READ_ONCE_MS, announcement_seq, announcer, last_announcement,
            last_announcement_assertive,
        };
        use gpui::accesskit::{Live as AkLive, Role as Ak};
        struct Named;
        impl gpui::Render for Named {
            fn render(
                &mut self,
                window: &mut Window,
                cx: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                div()
                    .size_full()
                    .relative()
                    .child(announcer(window, cx))
                    .child(ToastHost::new("t", "Message from Dilla"))
            }
        }
        let (_, vcx) = cx.add_window_view(|_, _| Named);
        let w = vcx.update(|window, _| window.window_handle().window_id());
        let said = "Voice ended for everyone.";
        vcx.update(|_, cx| show_notice_in(Some(w), said, None, cx));
        vcx.run_until_parked();
        let seq = vcx.update(|window, cx| {
            assert_eq!(last_announcement(window, cx).as_deref(), Some(said));
            assert_eq!(last_announcement_assertive(window, cx), Some(false));
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            let region = u
                .nodes
                .iter()
                .find(|(_, n)| n.role() == Ak::Status && n.label() == Some("Message from Dilla"))
                .map(|(_, n)| n)
                .expect("the named status");
            assert_ne!(region.live(), Some(AkLive::Polite));
            let text = u
                .nodes
                .iter()
                .find(|(id, _)| region.children().contains(id))
                .map(|(_, n)| n)
                .expect("its text");
            assert_eq!(text.label(), Some(said));
            assert_eq!(text.live(), None);
            announcement_seq(window, cx)
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert_eq!(
            vcx.update(|window, cx| announcement_seq(window, cx)),
            seq,
            "a redraw reads nothing"
        );
        vcx.executor()
            .advance_clock(Duration::from_millis(READ_ONCE_MS + 100));
        vcx.run_until_parked();
        assert_eq!(vcx.update(|window, cx| announcement_seq(window, cx)), None);
    }

    /// A toast shows as always beside a notice, and never takes its place.
    #[gpui::test]
    fn a_plain_toast_never_replaces_a_notice(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        notice(vcx, w, "A moderator disconnected you.");
        vcx.update(|_, cx| show_toast_in(Some(w), "Copied", cx));
        vcx.run_until_parked();
        let line = vcx.debug_bounds("toast-line").expect("the toast");
        let above = vcx.debug_bounds("toast-notice").expect("the notice, still");
        assert!(above.bottom() <= line.top(), "{above:?} over {line:?}");
        assert_eq!(
            vcx.update(|_, cx| notice_in(w, cx)).as_deref(),
            Some("A moderator disconnected you.")
        );
        assert_eq!(
            vcx.update(|_, cx| current_in(w, cx)).as_deref(),
            Some("Copied")
        );
        vcx.executor()
            .advance_clock(Duration::from_millis(TOAST_MS + 100));
        vcx.run_until_parked();
        assert!(vcx.debug_bounds("toast-line").is_none(), "the toast's time");
        assert!(vcx.debug_bounds("toast-notice").is_some(), "the notice's");
    }

    #[gpui::test]
    fn a_notice_is_ended_by_its_number_in_its_own_window(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        let other = vcx.update(|_, _| WindowId::from(99));
        let first = vcx.update(|_, cx| show_notice_in(Some(w), "first", None, cx));
        let theirs = vcx.update(|_, cx| show_notice_in(Some(other), "theirs", None, cx));
        let second = vcx.update(|_, cx| show_notice_in(Some(w), "second", None, cx));
        vcx.run_until_parked();
        assert_ne!(first, second);
        // A number that is over ends nothing.
        vcx.update(|_, cx| end_notice(first, cx));
        assert_eq!(
            vcx.update(|_, cx| notice_in(w, cx)).as_deref(),
            Some("second")
        );
        vcx.update(|_, cx| end_notice(second, cx));
        vcx.run_until_parked();
        assert_eq!(vcx.update(|_, cx| notice_in(w, cx)), None);
        assert!(vcx.debug_bounds("toast-notice").is_none());
        assert_eq!(
            vcx.update(|_, cx| notice_in(other, cx)).as_deref(),
            Some("theirs"),
            "another window's stays"
        );
        vcx.update(|_, cx| end_notice(theirs, cx));
    }

    /// Board W15: 12px above the composer, in the message column, at most the column less 32px wide.
    #[gpui::test]
    fn a_notice_stands_above_the_composer_in_its_column(cx: &mut gpui::TestAppContext) {
        struct Screen(bool, FocusHandle);
        impl gpui::Render for Screen {
            fn render(
                &mut self,
                window: &mut Window,
                cx: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                forget_notice_column(window.window_handle().window_id(), cx);
                div()
                    .size_full()
                    .relative()
                    .children(self.0.then(|| {
                        div()
                            .absolute()
                            .left(px(200.0))
                            .top(px(400.0))
                            .w(px(500.0))
                            .h(px(100.0))
                            .child(notice_column(self.1.clone()))
                    }))
                    .child(notice_column_check())
            }
        }
        struct Over;
        impl gpui::Render for Over {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .relative()
                    .child(ToastHost::new("t", "Message from Dilla"))
            }
        }
        struct Root(gpui::Entity<Screen>, gpui::Entity<Over>);
        impl gpui::Render for Root {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                let fill = || gpui::StyleRefinement::default().absolute().size_full();
                div()
                    .size_full()
                    .relative()
                    .child(gpui::AnyView::from(self.0.clone()).cached(fill()))
                    .child(gpui::AnyView::from(self.1.clone()).cached(fill()))
            }
        }
        // The toast rises from below as it comes in; its place is measured at rest.
        cx.update(|cx| cx.set_reduce_motion(true));
        let (root, vcx) = cx.add_window_view(|_, cx| {
            let field = cx.focus_handle();
            Root(cx.new(|_| Screen(true, field)), cx.new(|_| Over))
        });
        let screen = root.read_with(vcx, |r, _| r.0.clone());
        vcx.simulate_resize(gpui::size(px(900.0), px(560.0)));
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.run_until_parked();
        let at = notice(vcx, w, LONG);
        assert_eq!(at.bottom(), px(400.0 - NOTICE_ABOVE), "{at:?}");
        assert!(at.size.width <= px(500.0 - 32.0), "{at:?}");
        assert!(
            (f32::from(at.center().x) - 450.0).abs() <= 1.0,
            "centred in the column: {at:?}"
        );
        assert_eq!(
            at.size.height,
            px(3.0 * line_height(text::UI, 1.5) + 14.0),
            "wrapped for the column"
        );
        // A screen without a column: where a toast stands.
        screen.update(vcx, |s, cx| {
            s.0 = false;
            cx.notify();
        });
        vcx.run_until_parked();
        let at = vcx.debug_bounds("toast-notice").expect("still there");
        assert_eq!(at.bottom(), px(560.0 - 24.0), "{at:?}");
    }

    /// A text too long for two lines beside its button takes the whole width, with the button under it.
    #[gpui::test]
    fn a_long_notices_button_goes_under_its_text(cx: &mut gpui::TestAppContext) {
        let (w, vcx) = host(cx);
        vcx.update(|_, cx| cx.set_reduce_motion(true));
        vcx.simulate_resize(gpui::size(px(900.0), px(560.0)));
        let text = "word ".repeat(44);
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        vcx.update(|_, cx| show_notice_in(Some(w), text, Some(action(count)), cx));
        vcx.run_until_parked();
        let toast = vcx.debug_bounds("toast-notice").expect("the notice");
        let button = vcx.debug_bounds("toast-action").expect("its button");
        let lines = px(2.0 * line_height(text::UI, 1.5));
        assert_eq!(toast.size.width, px(900.0 - 32.0), "{toast:?}");
        assert!(
            button.top() >= toast.top() + lines,
            "{button:?} in {toast:?}"
        );
        assert!(button.right() <= toast.right(), "{button:?} in {toast:?}");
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
                .child(ToastHost::new("t", "Message from Dilla"))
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

    /// A composer's field, a place of its own, and the toast; with `dialog`, a dialog over them.
    struct Columned {
        field: FocusHandle,
        other: FocusHandle,
        dialog: bool,
    }
    impl gpui::Render for Columned {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            forget_notice_column(window.window_handle().window_id(), cx);
            div()
                .size_full()
                .relative()
                .child(div().id("other").track_focus(&self.other).h(px(20.0)))
                .child(
                    div()
                        .id("field")
                        .track_focus(&self.field)
                        .absolute()
                        .bottom_0()
                        .w_full()
                        .h(px(80.0))
                        .child(notice_column(self.field.clone())),
                )
                .child(super::super::dialog::Dialog::new("d", "Title", "Close").open(self.dialog))
                .child(ToastHost::new("t", "Message from Dilla"))
        }
    }

    fn columned(
        cx: &mut gpui::TestAppContext,
    ) -> (
        gpui::Entity<Columned>,
        WindowId,
        &mut gpui::VisualTestContext,
    ) {
        let (view, vcx) = cx.add_window_view(|_, cx| Columned {
            field: cx.focus_handle(),
            other: cx.focus_handle(),
            dialog: false,
        });
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.run_until_parked();
        (view, w, vcx)
    }

    fn lost(vcx: &mut gpui::VisualTestContext, w: WindowId) -> u64 {
        let count = std::rc::Rc::new(std::cell::Cell::new(0));
        let n = vcx.update(|_, cx| show_notice_in(Some(w), "Lost", Some(action(count)), cx));
        vcx.run_until_parked();
        n
    }

    fn open_dialog(view: &gpui::Entity<Columned>, open: bool, vcx: &mut gpui::VisualTestContext) {
        view.update(vcx, |v, cx| {
            v.dialog = open;
            cx.notify();
        });
        vcx.run_until_parked();
    }

    fn pass(vcx: &mut gpui::VisualTestContext, ms: u64) {
        vcx.executor().advance_clock(Duration::from_millis(ms));
        vcx.run_until_parked();
    }

    /// The reason a call ended is not used up behind a dialog's scrim.
    #[gpui::test]
    fn a_notices_time_stands_still_under_a_dialog(cx: &mut gpui::TestAppContext) {
        let (view, w, vcx) = columned(cx);
        lost(vcx, w);
        pass(vcx, 5_000);
        open_dialog(&view, true, vcx);
        pass(vcx, ACTION_TOAST_MS * 3);
        assert!(vcx.update(|_, cx| notice_in(w, cx)).is_some(), "under it");
        open_dialog(&view, false, vcx);
        pass(vcx, 2_800);
        assert!(vcx.update(|_, cx| notice_in(w, cx)).is_some(), "at 7.8 s");
        pass(vcx, 400);
        assert_eq!(vcx.update(|_, cx| notice_in(w, cx)), None, "at 8.2 s");
    }

    /// The keyboard goes from a notice that goes to the composer, however it goes, and from nowhere else.
    #[gpui::test]
    fn a_notice_that_goes_gives_the_keyboard_to_the_composer(cx: &mut gpui::TestAppContext) {
        let (view, w, vcx) = columned(cx);
        let (field, other) = view.read_with(vcx, |v, _| (v.field.clone(), v.other.clone()));
        for way in ["press", "end", "replacement"] {
            for on_the_button in [true, false] {
                let n = lost(vcx, w);
                let button = vcx
                    .update(|_, cx| action_focus_in(w, cx))
                    .expect("the button's focus handle");
                let had = if on_the_button { &button } else { &other };
                vcx.update(|window, cx| window.focus(had, cx));
                vcx.run_until_parked();
                match way {
                    "press" => vcx.update(|window, cx| press(n, window, cx)),
                    "end" => vcx.update(|_, cx| end_notice(n, cx)),
                    _ => {
                        lost(vcx, w);
                    }
                }
                vcx.run_until_parked();
                let now = if on_the_button { &field } else { &other };
                assert!(
                    vcx.update(|window, _| now.is_focused(window)),
                    "{way}, on the button: {on_the_button}"
                );
            }
        }
    }
}
