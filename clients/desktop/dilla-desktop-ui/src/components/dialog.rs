//! `Dialog` (packages/ui/src/Dialog): the prototype's modal. 520px (a confirmation 440px) at 12 % of the window's height, `--surface`
//! in the `--line-strong` edge, 12px corners, the `--shadow-3` over the `--scrim`.
//!
//! **Focus.** Opening records what had focus and moves it into the dialog: to the dialog itself, or to its close button
//! (`InitialFocus::Close`), or to a handle the caller passes (`initial_focus`, the web's `data-autofocus`). Tab and Shift+Tab
//! stay inside: past the last control focus wraps to the first and back. Escape, the close button and a press on the scrim
//! call `on_close` (unless `can_close` is false). When the dialog goes from open to closed (the host renders it with
//! `open(false)` after rendering it open) focus returns to what had it, if focus was inside the dialog or nowhere; a flow
//! that already moved focus elsewhere keeps it there.
//!
//! **Containment.** The window behind a modal is inert (`showModal`): while a dialog is open and the focus is nowhere or
//! on something around the dialog (the window's root takes it when a focused control goes away, a screen reader's blur,
//! a call taking it back), a key would reach only that, never the dialog. So the topmost open dialog takes such keys
//! first ([`bind_keys`]' interceptor): Tab and Shift+Tab move into it (its first and last control), Escape closes it, and
//! any other key brings the focus back to its initial control.
//!
//! **Placement.** The dialog is modal (`showModal`, the browser's top layer): it covers the window, wherever its element sits
//! in the tree, and a closed dialog draws nothing. Every dialog sits at Dialog.css's 12vh (desktop polish 1: the web's
//! settings-section offset is gone), under one anatomy: a fixed head, a body that scrolls when the dialog is taller than
//! its max height, a fixed footer.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, ElementId, FocusHandle, Global, InteractiveElement, IntoElement, KeyBinding,
    KeystrokeEvent, MouseButton, ParentElement, RenderOnce, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, WeakEntity, Window, WindowId, actions, anchored, deferred,
    div, point, px,
};

use super::button::{Button, ButtonSize, ButtonVariant};
use crate::a11y::Accessible;
use crate::ledge::{self, LedgeKind, LedgeShape};
use crate::metrics::shadow_3;
use crate::tokens::{color, font, motion, radius, text};

actions!(
    dilla_dialog,
    [TrapNext, TrapPrevious, MenuNext, MenuPrevious, MenuClose]
);

/// The key context of an overlay panel (a dialog, the settings frame), in which Tab and Shift+Tab are [`TrapNext`] and
/// [`TrapPrevious`] instead of the window's own focus keys. GPUI runs a key binding before any key listener, so the trap has to
/// be an action bound in the overlay's context; a binding in a deeper context wins over the window's plain Tab.
pub const OVERLAY_CONTEXT: &str = "Dialog";

/// The key context of an open action menu's popup: Tab and Shift+Tab close it and move on ([`MenuNext`], [`MenuPrevious`]).
pub const MENU_CONTEXT: &str = "ActionMenu";

/// Binds Tab and Shift+Tab inside an overlay and an open menu. The app calls this once, from `keys::bind_all`.
pub fn bind_keys(cx: &mut App) {
    if cx.has_global::<KeysBound>() {
        return;
    }
    cx.set_global(KeysBound);
    cx.bind_keys([
        KeyBinding::new("tab", TrapNext, Some(OVERLAY_CONTEXT)),
        KeyBinding::new("shift-tab", TrapPrevious, Some(OVERLAY_CONTEXT)),
        KeyBinding::new("tab", MenuNext, Some(MENU_CONTEXT)),
        KeyBinding::new("shift-tab", MenuPrevious, Some(MENU_CONTEXT)),
    ]);
    cx.intercept_keystrokes(contain).detach();
}

struct KeysBound;
impl Global for KeysBound {}

/// Every dialog's memory, open or not: [`contain`] picks the topmost open one of a window from it.
#[derive(Default)]
struct Dialogs(Vec<WeakEntity<DialogMemory>>);
impl Global for Dialogs {}

/// An open dialog, as [`contain`] needs it.
struct Open {
    panel: FocusHandle,
    target: FocusHandle,
    close: Option<CloseHandler>,
}

/// A dialog is open in window `w`.
pub(crate) fn is_open_in(w: WindowId, cx: &App) -> bool {
    cx.try_global::<Dialogs>().is_some_and(|dialogs| {
        dialogs.0.iter().filter_map(WeakEntity::upgrade).any(|d| {
            let m = d.read(cx);
            m.window == Some(w) && m.focus.was_open
        })
    })
}

/// The topmost open dialog of `w`: of the open ones, the one no other open one sits inside (a dialog opened from another's
/// body is drawn inside it); of two side by side, the last opened.
fn topmost(w: WindowId, window: &Window, cx: &mut App) -> Option<Open> {
    let dialogs = cx.default_global::<Dialogs>();
    dialogs.0.retain(|d| d.upgrade().is_some());
    let open: Vec<Open> = dialogs
        .0
        .clone()
        .iter()
        .filter_map(|d| d.upgrade())
        .filter_map(|d| {
            let m = d.read(cx);
            (m.window == Some(w) && m.focus.was_open).then(|| Open {
                panel: m.panel.clone(),
                target: m.target.clone().unwrap_or_else(|| m.panel.clone()),
                close: m.on_escape.clone(),
            })
        })
        .collect();
    let inner = |o: &Open| {
        !open
            .iter()
            .any(|other| other.panel != o.panel && o.panel.contains(&other.panel, window))
    };
    let top = open.iter().rposition(inner)?;
    open.into_iter().nth(top)
}

/// The containment ([module docs](self)): a key that would miss the topmost open dialog, because the focus is nowhere or on
/// something the dialog sits inside, goes to the dialog. A focus elsewhere (an overlay of its own over the dialog, as a menu
/// or a toast) keeps its keys.
fn contain(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) {
    let w = window.window_handle().window_id();
    let Some(top) = topmost(w, window, cx) else {
        return;
    };
    if top.panel.contains_focused(window, cx) {
        return;
    }
    if let Some(focused) = window.focused(cx)
        && !focused.contains(&top.panel, window)
    {
        return;
    }
    let key = &event.keystroke;
    let m = &key.modifiers;
    let plain = !(m.control || m.alt || m.platform || m.function);
    match key.key.as_str() {
        "tab" if plain => {
            cx.stop_propagation();
            trap_tab(&top.panel, !m.shift, window, cx);
        }
        "escape" if plain && !m.shift => {
            cx.stop_propagation();
            if let Some(close) = &top.close {
                close(window, cx);
            }
        }
        // A modifier alone moves nothing.
        "shift" | "control" | "alt" | "platform" | "function" => {}
        _ => top.target.focus(window, cx),
    }
}

type CloseHandler = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DialogKind {
    /// A head bar over a hairline, the body, a footer bar.
    #[default]
    Form,
    /// No bars: a lead (a 40px avatar) beside the 15px title and the description, the fields, then the buttons.
    Confirm,
}

impl DialogKind {
    /// `min(520px, 100vw - 24px)`; a confirmation 440px.
    pub fn width(self, viewport_width: f32) -> f32 {
        let wide: f32 = match self {
            Self::Form => 520.0,
            Self::Confirm => 440.0,
        };
        wide.min(viewport_width - 24.0)
    }

    /// The body's content width: the dialog inside its 1px edge and the body's padding (`.d-dialog__body` 16px, a
    /// confirmation's 18px sides).
    pub fn body_width(self, viewport_width: f32) -> f32 {
        let side: f32 = match self {
            Self::Form => 16.0,
            Self::Confirm => 18.0,
        };
        self.width(viewport_width) - 2.0 - 2.0 * side
    }
}

#[derive(Clone, Default)]
pub enum InitialFocus {
    /// The dialog itself.
    #[default]
    Dialog,
    /// The first footer button (Cancel, in a confirmation).
    Close,
    /// A control inside, which the caller owns the handle of.
    Handle(FocusHandle),
}

/// A body that is text to read ([`Dialog::reading`]). The caller keeps the handles.
#[derive(Clone)]
pub struct Reading {
    pub label: SharedString,
    /// The whole text, for a screen reader: it is one stop.
    pub text: SharedString,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
}

/// How far an arrow key scrolls a [`Reading`] body: three lines.
const READING_STEP: f32 = 54.0;

/// Where `key` scrolls a text to read to from `offset` (0 at its top, `-most` at its end), `page` high; `None` for another key.
pub fn reading_offset(key: &str, offset: f32, most: f32, page: f32) -> Option<f32> {
    let to = match key {
        "up" => offset + READING_STEP,
        "down" => offset - READING_STEP,
        "pageup" => offset + page - READING_STEP,
        "pagedown" => offset - page + READING_STEP,
        "home" => 0.0,
        "end" => -most,
        _ => return None,
    };
    Some(to.clamp(-most.max(0.0), 0.0))
}

/// What a dialog remembers between frames.
pub struct DialogMemory {
    panel: FocusHandle,
    close: FocusHandle,
    focus: OpenFocus,
    /// For [`contain`]: the window the dialog is drawn in, where focus goes when it opens, and what Escape does (none while
    /// it cannot close); set at each render.
    window: Option<WindowId>,
    target: Option<FocusHandle>,
    on_escape: Option<CloseHandler>,
}

/// What an overlay remembers of focus: what had it when the overlay opened, and whether it was open last frame.
#[derive(Default)]
pub struct OpenFocus {
    opener: Option<FocusHandle>,
    was_open: bool,
}

/// Something that holds an [`OpenFocus`].
pub trait HasOpenFocus: 'static {
    fn open_focus(&mut self) -> &mut OpenFocus;
}

impl HasOpenFocus for DialogMemory {
    fn open_focus(&mut self) -> &mut OpenFocus {
        &mut self.focus
    }
}

/// Opening records the opener (unless focus is already inside `panel`) and moves focus to `target` after this frame.
/// Closing hands focus back to the opener, but only when focus was in the overlay or nowhere: a flow that already moved
/// focus elsewhere keeps it there.
pub fn sync_open_focus<T: HasOpenFocus>(
    memory: &gpui::Entity<T>,
    open: bool,
    panel: &FocusHandle,
    target: FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    let was_open = memory.update(cx, |m, _| m.open_focus().was_open);
    if open && !was_open {
        let opener = window
            .focused(cx)
            .filter(|h| !panel.contains_focused(window, cx) && h != panel);
        memory.update(cx, |m, _| {
            let f = m.open_focus();
            f.was_open = true;
            f.opener = opener;
        });
        window.defer(cx, move |window, cx| target.focus(window, cx));
    } else if !open && was_open {
        let opener = memory.update(cx, |m, _| {
            let f = m.open_focus();
            f.was_open = false;
            f.opener.take()
        });
        // Decided now, while the last frame still has the overlay in its tree: after the frame the overlay is gone and
        // nothing can be said to be inside it.
        let inside = window
            .focused(cx)
            .is_none_or(|_| panel.contains_focused(window, cx));
        window.defer(cx, move |window, cx| {
            if inside && let Some(opener) = opener {
                opener.focus(window, cx);
            }
        });
    }
}

/// The offset of the panel from the top: 12 % of the window's height.
pub fn top_offset(viewport_height: f32) -> f32 {
    viewport_height * 0.12
}

#[derive(IntoElement)]
pub struct Dialog {
    id: ElementId,
    open: bool,
    title: SharedString,
    kind: DialogKind,
    lead: Option<AnyElement>,
    trail: Option<AnyElement>,
    description: Option<AnyElement>,
    body: Option<AnyElement>,
    reading: Option<Reading>,
    strip: Option<AnyElement>,
    footer: Vec<AnyElement>,
    /// Controls at the footer's left, before the spacer (the share dialog's quality button).
    footer_lead: Vec<AnyElement>,
    close_label: SharedString,
    show_default_close: bool,
    can_close: bool,
    initial_focus: InitialFocus,
    close_handle: Option<FocusHandle>,
    on_close: Option<CloseHandler>,
    on_backdrop: Option<CloseHandler>,
    /// The dialog's default action, pressed by Enter anywhere inside that no control took.
    on_enter: Option<CloseHandler>,
    /// A wider form dialog's own width (`min(width, 100vw - 24px)`), as a component's CSS widens `.d-dialog` (the
    /// screen-share picker's 700px).
    wide: Option<f32>,
    /// The heading column's least height (`.d-poll-dialog .d-dialog__heading { min-height: 28px }`), its title centred in it.
    heading_min: Option<f32>,
    a11y_description: Option<SharedString>,
    /// How long the panel's `d-modal` runs when it is not `--duration-dialog` (`--duration-normal` for a confirm).
    enter: Option<Duration>,
}

impl Dialog {
    /// `close_label` names the close button (the web's `dialog.close`); it has no default, so no English lives here.
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        close_label: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            open: true,
            title: title.into(),
            kind: DialogKind::Form,
            lead: None,
            trail: None,
            description: None,
            body: None,
            reading: None,
            strip: None,
            footer: Vec::new(),
            footer_lead: Vec::new(),
            close_label: close_label.into(),
            show_default_close: true,
            can_close: true,
            initial_focus: InitialFocus::Dialog,
            close_handle: None,
            on_close: None,
            on_backdrop: None,
            on_enter: None,
            wide: None,
            heading_min: None,
            a11y_description: None,
            enter: None,
        }
    }

    /// The panel enters over `run`, where the web's CSS for this dialog says so (the share picker's `d-modal` runs over
    /// `--duration-popover`, SharePicker.css:8).
    pub fn enter_run(mut self, run: Duration) -> Self {
        self.enter = Some(run);
        self
    }

    /// `.d-dialog__heading { min-height: <height>px; align-content: center }`: the head's title column is at least this tall.
    pub fn heading_min(mut self, height: f32) -> Self {
        self.heading_min = Some(height);
        self
    }

    /// `.d-dialog:has(...) { width: min(<width>px, calc(100vw - 24px)) }`: a form dialog wider than 520px.
    pub fn width(mut self, width: f32) -> Self {
        self.wide = Some(width);
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn kind(mut self, kind: DialogKind) -> Self {
        self.kind = kind;
        self
    }

    /// Drawn left of the title (a confirmation's avatar).
    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    /// Drawn right of the title, at the head's end (a form dialog's header close button).
    pub fn trail(mut self, trail: impl IntoElement) -> Self {
        self.trail = Some(trail.into_any_element());
        self
    }

    /// Drawn under the title, in the head (a confirmation's body).
    pub fn description(mut self, description: impl IntoElement) -> Self {
        self.description = Some(description.into_any_element());
        self
    }

    /// What a screen reader says after the dialog's name (`aria-describedby`): a confirmation's body text.
    pub fn a11y_description(mut self, text: impl Into<SharedString>) -> Self {
        self.a11y_description = Some(text.into());
        self
    }

    pub fn body(mut self, body: impl IntoElement) -> Self {
        self.body = Some(body.into_any_element());
        self
    }

    /// The body is text to read: a named group and a tab stop of its own, scrolled by the arrows, PageUp, PageDown, Home
    /// and End.
    pub fn reading(mut self, reading: Reading) -> Self {
        self.reading = Some(reading);
        self
    }

    /// A line of its own over the footer, which stays while the body scrolls (why the action failed).
    pub fn strip(mut self, strip: impl IntoElement) -> Self {
        self.strip = Some(strip.into_any_element());
        self
    }

    /// Controls after the close button in the footer (the action).
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer.push(footer.into_any_element());
        self
    }

    /// A control at the footer's left, before the spacer: it stays left while the close button and the action stay right.
    pub fn footer_lead(mut self, lead: impl IntoElement) -> Self {
        self.footer_lead.push(lead.into_any_element());
        self
    }

    /// False when the caller draws its own close control.
    pub fn show_default_close(mut self, show: bool) -> Self {
        self.show_default_close = show;
        self
    }

    /// False disables the close button, Escape and the scrim during an indivisible local operation.
    pub fn can_close(mut self, can: bool) -> Self {
        self.can_close = can;
        self
    }

    pub fn initial_focus(mut self, focus: InitialFocus) -> Self {
        self.initial_focus = focus;
        self
    }

    /// The focus handle of the close button, when the caller moves focus to it itself (a confirmation's refusal).
    pub fn close_handle(mut self, handle: &FocusHandle) -> Self {
        self.close_handle = Some(handle.clone());
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    /// A distinct handler for abandoning the dialog by its scrim instead of choosing Cancel.
    /// The default action: Enter pressed anywhere in the dialog runs it, unless the focused control took the key (a
    /// button presses itself; its Enter does not reach here).
    pub fn on_enter(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_enter = Some(Rc::new(handler));
        self
    }

    pub fn on_backdrop(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_backdrop = Some(Rc::new(handler));
        self
    }
}

/// Moves focus one step inside `panel` and keeps it there: past either end it wraps.
pub fn trap_tab(panel: &FocusHandle, forward: bool, window: &mut Window, cx: &mut App) {
    // The panel is itself a tab stop (so Tab from it descends into its first control) but never a place to rest: a step that
    // lands on it, or outside it, goes on to the first control inside.
    if forward {
        window.focus_next(cx);
        if !panel.contains_focused(window, cx) {
            panel.focus(window, cx);
            window.focus_next(cx);
        } else if panel.is_focused(window) {
            window.focus_next(cx);
        }
        return;
    }
    window.focus_prev(cx);
    if panel.contains_focused(window, cx) && !panel.is_focused(window) {
        return;
    }
    // Before the first control: wrap to the last one by walking forward from the panel to its end.
    panel.focus(window, cx);
    let mut last = None;
    for _ in 0..512 {
        window.focus_next(cx);
        match window.focused(cx) {
            Some(h) if panel.contains_focused(window, cx) && !panel.is_focused(window) => {
                last = Some(h);
            }
            _ => break,
        }
    }
    match last {
        Some(h) => h.focus(window, cx),
        None => panel.focus(window, cx),
    }
}

/// The dialog's deferred priority: its panel's ledge sits here, and what is under the dialog is covered from here.
const LEDGE_LAYER: usize = 10;

impl RenderOnce for Dialog {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let memory =
            window.use_keyed_state((self.id.clone(), "dialog"), cx, |window, cx| DialogMemory {
                panel: cx.focus_handle().tab_stop(true),
                close: cx.focus_handle().tab_stop(true),
                focus: OpenFocus::default(),
                window: Some(window.window_handle().window_id()),
                target: None,
                on_escape: None,
            });
        {
            let dialogs = cx.default_global::<Dialogs>();
            let weak = memory.downgrade();
            if !dialogs.0.iter().any(|d| d.entity_id() == weak.entity_id()) {
                dialogs.0.push(weak);
            }
        }
        let (panel, close) = memory.read_with(cx, |m, _| (m.panel.clone(), m.close.clone()));
        let close = self.close_handle.clone().unwrap_or(close);
        let target = match &self.initial_focus {
            InitialFocus::Dialog => panel.clone(),
            InitialFocus::Close if self.show_default_close => close.clone(),
            InitialFocus::Close => panel.clone(),
            InitialFocus::Handle(h) => h.clone(),
        };
        let escape: Option<CloseHandler> = match (self.can_close, &self.on_close) {
            (true, Some(h)) => Some(h.clone()),
            _ => None,
        };
        memory.update(cx, |m, _| {
            m.target = Some(target.clone());
            m.on_escape = escape;
        });
        sync_open_focus(&memory, self.open, &panel, target, window, cx);
        let root = div().id(self.id.clone());
        if !self.open {
            return root.size_0().into_any_element();
        }

        let viewport = window.viewport_size();
        let can_close = self.can_close;
        let close_with = |handler: Option<CloseHandler>| {
            move |window: &mut Window, cx: &mut App| {
                if can_close && let Some(h) = &handler {
                    h(window, cx);
                }
            }
        };
        let on_close = close_with(self.on_close.clone());
        let on_backdrop = close_with(self.on_backdrop.clone().or_else(|| self.on_close.clone()));
        let confirm = self.kind == DialogKind::Confirm;

        let mut head = div()
            .flex()
            .gap(px(if confirm { 14.0 } else { 10.0 }))
            .items_center();
        head = if confirm {
            head.items_start().px(px(18.0)).pt(px(18.0)).pb(px(4.0))
        } else {
            head.px(px(16.0))
                .py(px(14.0))
                .border_b_1()
                .border_color(color::HAIRLINE)
        };
        if let Some(lead) = self.lead {
            head = head.child(lead);
        }
        let title_size = if confirm { text::CARD } else { text::BASE };
        let heading = div().flex().flex_col().gap(px(4.0)).flex_1().min_w_0();
        let heading = match self.heading_min {
            Some(height) => heading.min_h(px(height)).justify_center(),
            None => heading,
        };
        head = head.child(
            heading
                .child(
                    // `.d-dialog__title` is an h2 that wraps in the heading column.
                    crate::text::flow_paragraph(
                        self.title.clone(),
                        title_size,
                        crate::text::root_line_height(title_size),
                        color::FG,
                    )
                    .weight(font::WEIGHT_DISPLAY),
                )
                .children(self.description),
        );
        if let Some(trail) = self.trail {
            head = head.child(div().flex_none().self_start().child(trail));
        }

        let mut footer = div().flex().items_center().justify_end().gap(px(8.0));
        footer = if confirm {
            footer.px(px(18.0)).py(px(16.0))
        } else {
            footer
                .px(px(16.0))
                .py(px(12.0))
                .border_t_1()
                .border_color(color::HAIRLINE)
        };
        if !self.footer_lead.is_empty() {
            footer = footer
                .children(self.footer_lead)
                .child(div().flex_1().min_w_0());
        }
        if self.show_default_close {
            let on_close = on_close.clone();
            footer = footer.child(
                div()
                    .debug_selector(|| "dialog-close-button".to_owned())
                    .on_key_down(|event, _, cx| {
                        if event.keystroke.key == "enter" {
                            cx.stop_propagation();
                        }
                    })
                    .child(
                        Button::new((self.id.clone(), "close-button"), self.close_label)
                            .variant(ButtonVariant::Ghost)
                            .size(ButtonSize::Dialog)
                            .focus_handle(&close)
                            .disabled(!can_close)
                            .on_click(move |_, window, cx| on_close(window, cx)),
                    ),
            );
        }
        footer = footer.children(self.footer);

        // `<dialog aria-modal aria-labelledby=title>`; a confirm is an alert dialog (it asks before something happens).
        let panel_el = div()
            .id((self.id.clone(), "panel"))
            .debug_selector(|| "dialog-panel".to_owned());
        let mut panel_el = if confirm {
            panel_el.modal_alert(self.title.clone())
        } else {
            panel_el.modal_dialog(self.title.clone())
        };
        if let Some(text) = self.a11y_description.clone() {
            panel_el = panel_el.aria_description(text);
        }
        let on_enter = self.on_enter.clone();
        let mut panel_el = panel_el
            .track_focus(&panel)
            .on_key_down(move |event, window, cx| {
                let m = &event.keystroke.modifiers;
                if event.keystroke.key == "enter"
                    && !(m.alt || m.control || m.platform || m.shift)
                    && let Some(f) = &on_enter
                {
                    cx.stop_propagation();
                    f(window, cx);
                }
            })
            .key_context(OVERLAY_CONTEXT)
            .flex()
            .flex_col()
            .flex_none()
            .w(px(self.wide.map_or_else(
                || self.kind.width(f32::from(viewport.width)),
                |w| w.min(f32::from(viewport.width) - 24.0),
            )))
            .max_h(viewport.height - px(top_offset(f32::from(viewport.height)) + 20.0))
            .bg(color::SURFACE)
            .border_1()
            .border_color(color::LINE_STRONG)
            .rounded(radius::XXL)
            .shadow(shadow_3())
            // One anatomy: a fixed head, a body that scrolls when the dialog is taller than its max height, a fixed footer.
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().flex_none().child(head));
        if let Some(body) = self.body {
            let pad = if confirm {
                div().px(px(18.0)).pt(px(12.0))
            } else {
                // A reading body has a 2px edge for its ring.
                div().p(px(if self.reading.is_some() { 14.0 } else { 16.0 }))
            };
            let mut scroller = div()
                .id((self.id.clone(), "body"))
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(pad.child(body));
            if let Some(Reading {
                label,
                text,
                focus,
                scroll,
            }) = self.reading
            {
                let own = focus.clone();
                let keys = scroll.clone();
                scroller = scroller
                    .a11y_group(label)
                    .aria_description(text)
                    .track_focus(&focus)
                    .tab_stop(true)
                    .track_scroll(&scroll)
                    // The ring lies inside: the panel's edge is the scroller's.
                    .border_2()
                    .border_color(gpui::transparent_black())
                    .focus_visible(|s| s.border_color(color::ACCENT))
                    .on_key_down(move |event, window, cx| {
                        let k = &event.keystroke;
                        let to = reading_offset(
                            &k.key,
                            f32::from(keys.offset().y),
                            f32::from(keys.max_offset().y),
                            f32::from(keys.bounds().size.height),
                        );
                        if let Some(y) =
                            to.filter(|_| own.is_focused(window) && !k.modifiers.modified())
                        {
                            cx.stop_propagation();
                            keys.set_offset(point(px(0.0), px(y)));
                            window.refresh();
                        }
                    });
            }
            panel_el = panel_el.child(scroller);
        }
        if let Some(strip) = self.strip {
            panel_el = panel_el.child(
                div()
                    .flex_none()
                    .px(px(16.0))
                    .py(px(12.0))
                    .border_t_1()
                    .border_color(color::HAIRLINE)
                    .child(strip),
            );
        }
        panel_el = panel_el.child(div().flex_none().child(footer));
        // The panel itself is opaque over a call's picture (the scrim is see-through): what lies wholly on it still shows.
        panel_el = panel_el.child(ledge::occluder(LEDGE_LAYER));
        // Seasonal effects: the panel's top edge is a ledge, and the scrim and panel cover what is under them.
        panel_el = panel_el.child(ledge::ledge(
            LedgeKind::Dialog,
            LedgeShape::Rounded(radius::XXL),
            px(top_offset(f32::from(viewport.height))),
            LEDGE_LAYER,
        ));
        let (next_panel, prev_panel) = (panel.clone(), panel.clone());
        let panel_el = panel_el
            .on_action(move |_: &TrapNext, window, cx| trap_tab(&next_panel, true, window, cx))
            .on_action(move |_: &TrapPrevious, window, cx| trap_tab(&prev_panel, false, window, cx))
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    on_close(window, cx);
                }
            });

        // Dialog.css:7-10: the panel's `d-modal` over `--duration-dialog` (`--duration-normal` for a confirm), its backdrop's
        // `d-fade` over `--duration-scrim`.
        let run = self.enter.unwrap_or(if confirm {
            motion::NORMAL
        } else {
            motion::DIALOG
        });
        let panel_el = crate::motion::modal_in(panel_el, (self.id.clone(), "enter"), run, cx);
        let scrim = crate::motion::scrim_layer((self.id.clone(), "scrim"), color::SCRIM, cx);
        let top = top_offset(f32::from(viewport.height));
        // The top layer: the scrim and the panel cover the window, whatever box the dialog's element is in.
        deferred(
            anchored().position(point(px(0.0), px(0.0))).child(
                root.w(viewport.width)
                    .h(viewport.height)
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(top))
                    .occlude()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        on_backdrop(window, cx)
                    })
                    .child(ledge::scrim_occluder(LEDGE_LAYER))
                    .child(scrim)
                    .child(panel_el),
            ),
        )
        .with_priority(LEDGE_LAYER)
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reading_body_scrolls_by_its_keys_and_stops_at_its_ends() {
        let to = |key, offset| reading_offset(key, offset, 300.0, 200.0);
        assert_eq!(to("down", 0.0), Some(-54.0));
        assert_eq!(to("up", -54.0), Some(0.0));
        assert_eq!(to("up", -10.0), Some(0.0));
        assert_eq!(to("pagedown", 0.0), Some(-146.0));
        assert_eq!(to("pagedown", -290.0), Some(-300.0));
        assert_eq!(to("end", 0.0), Some(-300.0));
        assert_eq!(to("home", -300.0), Some(0.0));
        assert_eq!(to("enter", 0.0), None);
        // A text that fits does not move.
        assert_eq!(reading_offset("down", 0.0, 0.0, 200.0), Some(0.0));
    }

    #[test]
    fn widths_and_offset_follow_dialog_css() {
        assert_eq!(DialogKind::Form.width(1280.0), 520.0);
        assert_eq!(DialogKind::Confirm.width(1280.0), 440.0);
        assert_eq!(DialogKind::Form.width(360.0), 336.0);
        assert_eq!(top_offset(800.0), 96.0);
    }

    /// A view that draws one element.
    struct Host(Box<dyn Fn() -> AnyElement>);
    impl gpui::Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            (self.0)()
        }
    }

    fn shown(
        cx: &mut gpui::TestAppContext,
        build: impl Fn() -> AnyElement + 'static,
    ) -> &mut gpui::VisualTestContext {
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_host, vcx) = cx.add_window_view(|_, _| Host(Box::new(build)));
        vcx.simulate_resize(gpui::size(px(1280.0), px(800.0)));
        vcx.run_until_parked();
        vcx
    }

    /// Every dialog, wherever the screen draws it, sits at `top_offset`: 12 % of the window. These are children of a padded
    /// column like a settings section (where the web's section rhythm used to pull them up to 14px): a form and a
    /// confirmation.
    #[gpui::test]
    fn every_dialog_sits_at_twelve_percent(cx: &mut gpui::TestAppContext) {
        for kind in [DialogKind::Form, DialogKind::Confirm] {
            let vcx = shown(cx, move || {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .p(px(14.0))
                    .child(
                        Dialog::new("d", "Edit channel", "Close")
                            .kind(kind)
                            .body(div().h(px(40.0))),
                    )
                    .into_any_element()
            });
            let panel = vcx.debug_bounds("dialog-panel").expect("the panel");
            assert_eq!(f32::from(panel.origin.y), top_offset(800.0), "{kind:?}");
        }
    }

    /// A footer's lead sits at its left, before the close button and the action, which stay at the right.
    #[gpui::test]
    fn a_footer_lead_sits_left_of_the_buttons(cx: &mut gpui::TestAppContext) {
        let vcx = shown(cx, || {
            Dialog::new("d", "Share", "Close")
                .body(div().h(px(40.0)))
                .footer_lead(
                    div()
                        .id("lead")
                        .debug_selector(|| "lead".to_owned())
                        .h(px(32.0))
                        .w(px(90.0)),
                )
                .footer(
                    div()
                        .id("act")
                        .debug_selector(|| "act".to_owned())
                        .h(px(32.0))
                        .w(px(60.0)),
                )
                .into_any_element()
        });
        let panel = vcx.debug_bounds("dialog-panel").expect("the panel");
        let lead = vcx.debug_bounds("lead").expect("the lead");
        let close = vcx.debug_bounds("dialog-close-button").expect("close");
        let act = vcx.debug_bounds("act").expect("the action");
        assert!(lead.right() <= close.left(), "the lead is left of Close");
        assert!(
            f32::from(lead.left() - panel.left()) <= 18.0,
            "the lead starts at the footer's left padding"
        );
        assert!(
            f32::from(panel.right() - act.right()) <= 18.0,
            "the action stays at the right"
        );
    }

    /// A body taller than the window scrolls between a fixed head and a fixed footer: the footer's button stays inside the
    /// window, under the panel's max height.
    #[gpui::test]
    fn a_tall_dialog_scrolls_its_body_and_keeps_its_footer(cx: &mut gpui::TestAppContext) {
        let vcx = shown(cx, || {
            Dialog::new("d", "Edit channel", "Close")
                .body(div().h(px(3000.0)))
                .footer(
                    div()
                        .id("foot")
                        .debug_selector(|| "foot".to_owned())
                        .h(px(32.0))
                        .w(px(60.0)),
                )
                .into_any_element()
        });
        let panel = vcx.debug_bounds("dialog-panel").expect("the panel");
        let foot = vcx.debug_bounds("foot").expect("the footer");
        assert!(
            f32::from(foot.bottom()) <= 800.0,
            "the footer ends at {} inside the 800px window",
            foot.bottom()
        );
        assert!(
            f32::from(panel.bottom()) <= 800.0 - 20.0,
            "the panel keeps its 20px margin"
        );
    }

    /// The window behind an open dialog is inert: with the focus gone (blurred) or on the window's root around the dialog,
    /// Tab moves into the dialog, Escape closes it and another key brings the focus back to its first control.
    #[gpui::test]
    fn an_open_dialog_takes_the_keys_the_focus_left_outside(cx: &mut gpui::TestAppContext) {
        use std::cell::Cell;
        cx.update(bind_keys);
        let handles = cx.update(|cx| {
            [
                cx.focus_handle(),
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
                cx.focus_handle().tab_stop(true),
            ]
        });
        let closed = Rc::new(Cell::new(0));
        let build = {
            let [root, behind, first, second] = handles.clone();
            let closed = closed.clone();
            move || {
                let closed = closed.clone();
                div()
                    .size_full()
                    .track_focus(&root)
                    // Outside the dialog: a stop Tab would reach from the root without the containment.
                    .child(div().id("behind").track_focus(&behind).size(px(10.0)))
                    .child(
                        Dialog::new("d", "Crop", "Close")
                            .show_default_close(false)
                            .initial_focus(InitialFocus::Handle(first.clone()))
                            .on_close(move |_, _| closed.set(closed.get() + 1))
                            .body(
                                div()
                                    .child(div().id("one").track_focus(&first).size(px(10.0)))
                                    .child(div().id("two").track_focus(&second).size(px(10.0))),
                            ),
                    )
                    .into_any_element()
            }
        };
        let vcx = shown(cx, build);
        let [root, _behind, first, second] = handles;
        assert!(
            vcx.update(|window, _| first.is_focused(window)),
            "opening focuses the first control"
        );

        // Nowhere: Tab goes to the dialog's first control.
        vcx.update(|window, cx| window.blur(cx));
        vcx.simulate_keystrokes("tab");
        assert!(
            vcx.update(|window, _| first.is_focused(window)),
            "Tab from nowhere"
        );
        vcx.simulate_keystrokes("tab");
        assert!(
            vcx.update(|window, _| second.is_focused(window)),
            "then on inside"
        );

        // On the root around it: Shift+Tab goes to the last control, another key back to the first.
        vcx.update(|window, cx| window.focus(&root, cx));
        vcx.simulate_keystrokes("shift-tab");
        assert!(
            vcx.update(|window, _| second.is_focused(window)),
            "Shift+Tab from the root"
        );
        vcx.update(|window, cx| window.focus(&root, cx));
        vcx.simulate_keystrokes("a");
        assert!(
            vcx.update(|window, _| first.is_focused(window)),
            "a key brings the focus back"
        );

        // Escape from outside closes it.
        vcx.update(|window, cx| window.blur(cx));
        vcx.simulate_keystrokes("escape");
        assert_eq!(closed.get(), 1, "Escape from nowhere closes the dialog");
    }
}
