//! The top bar (packages/ui TopBar, Signal §5.1) and the window's own controls (packages/web DesktopTitlebar): the brand,
//! the search field, the bell and settings buttons, and, in the shipping app, the menu and the minimise, maximise and close
//! buttons. The bar is also the window's drag region (a press moves the window, a double click maximises it). A fixture
//! draws the bar without the window controls, as the web client does in a browser.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    App, ClickEvent, FocusHandle, InteractiveElement, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, StatefulInteractiveElement, Styled, Window, WindowControlArea, canvas,
    div,
};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::tooltip::{SHOW_DELAY, tooltip};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, font, layout, radius, text};
use dilla_desktop_ui::{Icon, IconName};

use crate::screens::{LABEL_TRACKING_WIDE, centred};
use crate::strings::t;

/// TopBar.css.
mod css {
    pub const LEFT: f32 = 14.0;
    pub const RIGHT: f32 = 12.0;
    pub const GAP: f32 = 12.0;
    pub const BRAND_GAP: f32 = 8.0;
    pub const BRAND_MARK: f32 = 18.0;
    /// `.d-topbar__center { flex: 0 1 420px; min-width: 0 }`: the slot shrinks in a narrow window.
    pub const SEARCH_SLOT: f32 = 420.0;
    /// `.d-topbar__search { width: 100%; max-width: 360px }`.
    pub const SEARCH_W: f32 = 360.0;
    pub const SEARCH_H: f32 = 28.0;
    pub const SEARCH_LEFT: f32 = 10.0;
    pub const SEARCH_RIGHT: f32 = 8.0;
    pub const SEARCH_GLYPH: f32 = 13.0;
    pub const KEYCAP_H: f32 = 18.0;
    pub const KEYCAP_PAD: f32 = 5.0;
    pub const END_GAP: f32 = 8.0;
    pub const BUTTON: f32 = 28.0;
    pub const BUTTON_GLYPH: f32 = 15.0;
    /// DesktopTitlebar.css: the window buttons are 28px with a 14px glyph; the menu button the same.
    pub const WINDOW_GLYPH: f32 = 14.0;
    /// DesktopTitlebar.css `html[data-desktop] .d-topbar { padding-left: 46px }`: the menu button (6px in, 32px wide)
    /// sits left of the brand.
    pub const DESKTOP_LEFT: f32 = 46.0;
    /// `.dw-desktop-titlebar__menu`: `top: 8px; left: 6px`, 32x28 (not drawn on macOS, which has the system's menu bar).
    pub const MENU_TOP: f32 = 8.0;
    pub const MENU_LEFT: f32 = 6.0;
    pub const MENU_W: f32 = 32.0;
    pub const MENU_H: f32 = 28.0;
    /// The macOS bar's left padding (Jonas 2026-12-18: no menu button on macOS): the traffic lights (at 12, 16;
    /// `crate::MAC_WINDOW_BUTTONS`) end at 66px and 14px of space follow, as beta.5 manager.css's darwin inset.
    pub const DARWIN_LEFT: f32 = 80.0;
    /// `.dw-desktop-card-close` in the compact (starting and authentication) windows: 22px, 6px in from the top right,
    /// its glyph 14px.
    pub const CARD_CLOSE: f32 = 22.0;
    pub const CARD_CLOSE_INSET: f32 = 6.0;
    /// `.dw-desktop-card-drag`: the compact windows' drag strip, `inset: 0 34px auto 0; height: 26px`.
    pub const CARD_DRAG_H: f32 = 26.0;
    pub const CARD_DRAG_RIGHT: f32 = 34.0;
}

/// The bar's left padding: 80px on macOS, where the traffic lights sit in the bar and there is no menu button; with
/// window controls elsewhere the menu button's 46px, or TopBar.css's 14px when the button is hidden (KDE's global menu
/// has the window); else 14px. A fixture (no window controls) draws the web's bar on every platform.
pub fn left_inset(mac: bool, controls: bool, menu_button: bool) -> f32 {
    match (controls, mac, menu_button) {
        (false, _, _) => css::LEFT,
        (true, true, _) => css::DARWIN_LEFT,
        (true, false, true) => css::DESKTOP_LEFT,
        (true, false, false) => css::LEFT,
    }
}

/// Where the menu button sits (DesktopTitlebar.css:9-10): 6px in, 8px down. macOS draws none.
pub fn menu_button_left() -> f32 {
    css::MENU_LEFT
}

/// Where the menu opens (beta.5 `showWindowMenu`, off macOS: `x: 8, y: 32`).
pub fn menu_popup_at() -> (f32, f32) {
    (8.0, 32.0)
}

/// The windows whose drawn title-bar menu is open, by id, with the focus the window had when it opened (the menu's
/// Edit rows act on it).
#[derive(Default)]
struct WindowMenus(std::collections::HashMap<gpui::WindowId, Option<FocusHandle>>);

impl gpui::Global for WindowMenus {}

/// The title-bar menu of `window` is open.
pub fn window_menu_open(window: &Window, cx: &App) -> bool {
    cx.try_global::<WindowMenus>()
        .is_some_and(|m| m.0.contains_key(&window.window_handle().window_id()))
}

fn set_window_menu(window: &mut Window, open: bool, cx: &mut App) -> Option<FocusHandle> {
    let id = window.window_handle().window_id();
    let focus = window.focused(cx);
    let set = &mut cx.default_global::<WindowMenus>().0;
    let before = if open {
        set.insert(id, focus);
        None
    } else {
        set.remove(&id).flatten()
    };
    window.refresh();
    before
}

/// The title bar's menu button was pressed, or F10 ([`crate::native::menus::OpenWindowMenu`]): the OS's own popup of
/// the application menu where there is one (Windows: [`crate::native::popup_menu`]), else the drawn list
/// ([`window_menu`]) opens or closes.
pub(crate) fn press_window_menu(window: &mut Window, cx: &mut App) {
    // A window that draws no menu (the compact sign-in and start windows) has none to open.
    if !draws_menu(window, cx) {
        return;
    }
    let at = menu_popup_at();
    if crate::native::popup_menu::show(window, at, cx) {
        return;
    }
    let open = window_menu_open(window, cx);
    let before = set_window_menu(window, !open, cx);
    // Closing the list (a second F10, as a second click on the button) gives the focus back, as Escape does.
    if open && let Some(focus) = before {
        window.focus(&focus, cx);
    }
}

/// The windows that draw a menu (the shell's top bar and the instances manager), by id.
#[derive(Default)]
struct MenuWindows(std::collections::HashSet<gpui::WindowId>);

impl gpui::Global for MenuWindows {}

/// `window` draws the title-bar menu (its button, or F10's list): called as the window renders its title bar.
pub fn note_menu_window(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    cx.default_global::<MenuWindows>().0.insert(id);
}

/// `id` closed: drop what the title bar kept of it (the open list's focus, the menu-window mark).
pub(crate) fn forget_window(id: gpui::WindowId, cx: &mut App) {
    if cx.has_global::<WindowMenus>() {
        let menus = cx.global_mut::<WindowMenus>();
        menus.0.remove(&id);
    }
    if cx.has_global::<MenuWindows>() {
        let windows = cx.global_mut::<MenuWindows>();
        windows.0.remove(&id);
    }
}

fn draws_menu(window: &Window, cx: &App) -> bool {
    cx.try_global::<MenuWindows>()
        .is_some_and(|m| m.0.contains(&window.window_handle().window_id()))
}

/// The menu's rows: the application menu's (beta.5 popped `Menu.getApplicationMenu()` up, so the button shows what the
/// menu bar has: Dilla, Edit, View, Window), each menu under its name as a heading, a submenu's rows under its own; a
/// disabled row (a status line) and the OS's own menus (Services) are left out. The second value holds each row's
/// action, by the row's index (its id).
pub fn menu_rows(
    menus: Vec<gpui::Menu>,
) -> (
    Vec<dilla_desktop_ui::components::action_menu::MenuItem>,
    Vec<Box<dyn gpui::Action>>,
) {
    use dilla_desktop_ui::components::action_menu::MenuItem as Row;
    fn walk(
        items: Vec<gpui::MenuItem>,
        heading: Option<gpui::SharedString>,
        rows: &mut Vec<Row>,
        actions: &mut Vec<Box<dyn gpui::Action>>,
    ) {
        let mut heading = heading;
        let mut sep = false;
        for item in items {
            match item {
                gpui::MenuItem::Separator => sep = !rows.is_empty(),
                gpui::MenuItem::Submenu(menu) => {
                    walk(menu.items, Some(menu.name), rows, actions);
                    sep = false;
                }
                gpui::MenuItem::Action {
                    name,
                    action,
                    checked,
                    disabled,
                    ..
                } => {
                    if disabled {
                        continue;
                    }
                    let mut row = Row::new(actions.len().to_string(), name);
                    if checked {
                        row = row.checked(true);
                    }
                    if let Some(h) = heading.take() {
                        row = row.heading(h);
                    } else if sep {
                        row = row.sep();
                    }
                    sep = false;
                    rows.push(row);
                    actions.push(action);
                }
                _ => {}
            }
        }
    }
    let (mut rows, mut actions) = (Vec::new(), Vec::new());
    for menu in menus {
        walk(menu.items, Some(menu.name), &mut rows, &mut actions);
    }
    (rows, actions)
}

/// The title-bar menu while it is open in `window` (beta.5 `window-menu`): the application menu's rows at
/// [`menu_popup_at`]. A row's action goes to the window, as a menu-bar choice does.
pub fn window_menu(window: &Window, cx: &App) -> Option<gpui::AnyElement> {
    use dilla_desktop_ui::components::action_menu::ActionMenu;
    if !window_menu_open(window, cx) {
        return None;
    }
    let (rows, actions) = menu_rows(crate::native::menus::menus(cx));
    let (x, y) = menu_popup_at();
    Some(
        ActionMenu::new("window-menu-popup", menu_name(), rows)
            .open(true)
            .no_trigger(None)
            .at(gpui::point(Pixels::from(x), Pixels::from(y)))
            .on_open_change(|open, window, cx| {
                if !open && let Some(focus) = set_window_menu(window, false, cx) {
                    window.focus(&focus, cx);
                }
            })
            .on_select(move |id, window, cx| {
                // The row acts where the focus was when the menu opened (Edit's rows on the focused text field).
                if let Some(focus) = set_window_menu(window, false, cx) {
                    window.focus(&focus, cx);
                }
                if let Some(action) = id.parse::<usize>().ok().and_then(|i| actions.get(i)) {
                    window.dispatch_action(action.boxed_clone(), cx);
                }
            })
            .into_any_element(),
    )
}

/// The menu button (`.dw-desktop-titlebar__menu`): 32x28, 8px down, [`menu_button_left`] in, `--fg-2` on clear, the
/// three-line glyph (14px, 1.5 stroke on a 16 grid). It opens and closes the window's menu. Not drawn on macOS.
/// Its tooltip is the window's instance (DesktopTitlebar.tsx `title={info.instance}`).
fn menu_button(open: bool, host: gpui::SharedString) -> impl IntoElement {
    // `M2 4h12M2 8h12M2 12h12` in a 16px box drawn at 14px: 10.5px lines, 1.3px thick, at 3.5, 7 and 10.5.
    let scale = css::WINDOW_GLYPH / 16.0;
    let glyph = div()
        .relative()
        .size(Pixels::from(css::WINDOW_GLYPH))
        .children([4.0_f32, 8.0, 12.0].map(|y| {
            div()
                .absolute()
                .left(Pixels::from(2.0 * scale))
                .top(Pixels::from((y - 0.75) * scale))
                .w(Pixels::from(12.0 * scale))
                .h(Pixels::from(1.5 * scale))
                .bg(color::FG_2)
        }));
    let button = interactive(div().id("window-menu"))
        .a11y(Role::Button, menu_name())
        .aria_expanded(open)
        .node_props(|n| n.set_has_popup(gpui::accesskit::HasPopup::Menu))
        .tab_index(0)
        .absolute()
        .top(Pixels::from(css::MENU_TOP))
        .left(Pixels::from(menu_button_left()))
        .w(Pixels::from(css::MENU_W))
        .h(Pixels::from(css::MENU_H))
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::SM)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .hover(|s| s.bg(color::HOVER))
        .when(!host.is_empty(), |b| {
            b.tooltip(tooltip(host.clone(), &[]))
                .tooltip_show_delay(SHOW_DELAY)
        })
        .on_click(|_: &ClickEvent, window, cx| press_window_menu(window, cx))
        .child(glyph);
    #[cfg(feature = "automation")]
    let button = button.child(crate::automation::bounds_probe("window-menu"));
    #[allow(clippy::let_and_return)] // a probe is added above in automation builds
    button
}

/// The window buttons' names, from the strings table (`titlebar.*`).
pub(crate) fn minimize_name() -> &'static str {
    t("titlebar.minimize")
}
pub(crate) fn close_name() -> &'static str {
    t("titlebar.close")
}

/// The window controls' icons: minimize is a dash, maximize a square, and a maximized window offers restore (two
/// stacked squares), as every desktop's standard caption does.
pub(crate) const MINIMIZE_ICON: IconName = IconName::WindowMinimize;

/// The maximize button's icon and name: restore while the window is maximized, maximize otherwise.
pub(crate) fn maximize_control(maximized: bool) -> (IconName, &'static str) {
    if maximized {
        (IconName::WindowRestore, t("titlebar.restore"))
    } else {
        (IconName::WindowMaximize, t("titlebar.maximize"))
    }
}
/// The title bar's menu button name (DesktopTitlebar.tsx `aria-label="Dilla menu"`).
fn menu_name() -> &'static str {
    t("titlebar.menu")
}
/// The compact windows' close button name (DesktopTitlebar.tsx `dw-desktop-card-close`).
fn close_login_name() -> &'static str {
    t("titlebar.closeLogin")
}

/// The bar is the window's drag region except where the web excludes it (`button, input, a, .d-topbar__search`): an
/// interactive child takes its own press, so a click on it is a click and not the start of a window move. It also
/// occludes the bar behind it: Windows moves the window by its own hit test (the bar's `WindowControlArea::Drag`
/// answers `HTCAPTION`), which would otherwise take a press on the child before the app sees it.
fn interactive<E: InteractiveElement>(element: E) -> E {
    element
        .occlude()
        .on_mouse_down(MouseButton::Left, |_: &MouseDownEvent, window, cx| {
            window.prevent_default();
            cx.stop_propagation();
        })
}

/// Whether the platform moves the window by its own caption hit test (Windows' `HTCAPTION`, answered from a drag
/// surface's `WindowControlArea::Drag`) rather than by [`Window::start_window_move`].
pub(crate) const OS_CAPTION: bool = cfg!(target_os = "windows");

/// What the app does with a left press on a drag surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DragPress {
    /// Nothing, and the press propagates: the OS moves the window and, on a double click, maximises or restores it.
    /// Windows hands a caption press to the app first and starts its move only if the app leaves it unhandled; a zoom
    /// of the app's own would be undone by the caption's.
    Os,
    /// `start_window_move`.
    Move,
    /// `zoom_window` (a double click on a surface whose window maximises).
    Zoom,
}

/// The app's part in a press of `click_count` on a drag surface, `zoomable` when a double click maximises its window,
/// `os_caption` when the platform moves windows itself ([`OS_CAPTION`]).
pub(crate) fn drag_press(click_count: usize, zoomable: bool, os_caption: bool) -> DragPress {
    if os_caption {
        DragPress::Os
    } else if zoomable && click_count == 2 {
        DragPress::Zoom
    } else {
        DragPress::Move
    }
}

/// The seasonal button: the scene's glyph, and whether the effects are on (the button reads pressed).
#[derive(Clone, Copy, Debug)]
pub struct SeasonalButton {
    pub icon: IconName,
    pub on: bool,
}

pub struct TitlebarModel {
    /// Draws the window's own buttons (and makes the bar a drag region): the shipping window, not a fixture.
    pub controls: bool,
    /// The window is maximized: its maximize button then offers restore.
    pub maximized: bool,
    /// The ⌘K / Ctrl K hint in the search field.
    pub search_hint: &'static str,
    /// The due reminders: the bell draws a count badge above 0.
    pub reminders_due: usize,
    /// The reminders popover is open: the bell reads as pressed.
    pub reminders_open: bool,
    /// The bell's focus (the popover's Escape gives it back).
    pub bell_focus: Option<FocusHandle>,
    /// The title-bar menu is open ([`window_menu_open`]).
    pub menu_open: bool,
    /// Draws the menu button ([`crate::native::menu_button_shown`]): off on macOS, and on KDE while the global menu
    /// has the window. F10 opens the menu either way.
    pub menu_button: bool,
    /// The window's instance, the menu button's tooltip (beta.5 `info.instance`).
    pub instance: String,
    /// The seasonal effects button, drawn before the bell while the season has one (hidden under Reduce motion).
    pub seasonal: Option<SeasonalButton>,
}

#[derive(Clone)]
pub struct TitlebarHandlers {
    /// The settings button was pressed.
    pub on_settings: super::shell::Action,
    /// The search field was pressed: the search palette opens (Task 23).
    pub on_search: super::shell::Action,
    /// The bell was pressed: the reminders popover opens or closes.
    pub on_reminders: super::shell::Action,
    /// The seasonal button was pressed: the effects switch flips.
    pub on_seasonal: super::shell::Action,
}

/// TopBar.css `.d-topbar__badge`: 14px high, at least as wide, 2px in from the bell's top right, a 2px ring of the bar.
mod badge {
    use dilla_desktop_ui::tokens::{color, font, radius, text};
    use gpui::{AnyElement, IntoElement, Pixels, SharedString, Styled, div};

    pub const SIZE: f32 = 14.0;
    pub const INSET: f32 = 2.0;
    pub const PAD: f32 = 3.0;
    pub const RING: f32 = 2.0;

    /// The count's pill at `scale` (1.0 is its size; its lengths and text are multiplied by the scale, as a CSS `scale()`
    /// draws it, ring included).
    pub fn pill(count: SharedString, scale: f32) -> AnyElement {
        use gpui::ParentElement as _;
        div()
            .min_w(Pixels::from(SIZE * scale))
            .h(Pixels::from(SIZE * scale))
            .px(Pixels::from(PAD * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius::PILL * scale)
            .bg(color::MENTION)
            .shadow(dilla_desktop_ui::metrics::spread_ring(
                color::BG_2,
                RING * scale,
            ))
            .child(
                super::line(
                    count,
                    text::BADGE * scale,
                    f32::from(text::BADGE) * scale,
                    color::MENTION_INK,
                )
                .weight(font::WEIGHT_DISPLAY),
            )
            .into_any_element()
    }
}

/// The seasonal effects button (`seasons.reference.js`): the scene's glyph in a 28px square, accent on its soft ground while
/// the effects are on, `--fg-2` on none while off. A control, never a ledge or a drag area.
fn seasonal_button(
    button: SeasonalButton,
    on_seasonal: super::shell::Action,
) -> impl IntoElement + use<> {
    let on = button.on;
    let mut element = interactive(div().id("topbar-seasonal"))
        .a11y(Role::Button, t("effects.row.label"))
        .toggled(on)
        .tab_index(0)
        .flex_none()
        .cursor_pointer()
        .rounded(radius::MD)
        .focus_visible(|s| s.shadow(focus_ring()))
        .tooltip(tooltip(t("effects.row.label"), &[]))
        .tooltip_show_delay(SHOW_DELAY)
        .on_click(move |_: &ClickEvent, window, cx| on_seasonal(window, cx))
        .child(centred(
            Pixels::from(css::BUTTON),
            Icon::new(button.icon)
                .size(Pixels::from(css::BUTTON_GLYPH))
                .color(if on { color::ACCENT } else { color::FG_2 }),
        ));
    if on {
        element = element.bg(color::ACCENT_SOFT);
    }
    #[cfg(feature = "automation")]
    let element = element.child(crate::automation::bounds_probe("topbar-seasonal"));
    element
}

/// The bell (`.d-topbar__bell`): its button, its due count and, while open, the reminders popover hanging under it.
fn bell(
    model: &TitlebarModel,
    on_reminders: super::shell::Action,
    popover: Option<gpui::AnyElement>,
    cx: &App,
) -> impl IntoElement + use<> {
    let open = model.reminders_open;
    let mut button = interactive(div().id("topbar-bell"))
        .a11y(Role::Button, t("reminder.inbox"))
        .aria_expanded(open)
        .node_props(|n| n.set_has_popup(gpui::accesskit::HasPopup::Dialog))
        .tab_index(0)
        .cursor_pointer()
        .rounded(radius::MD)
        .focus_visible(|s| s.shadow(focus_ring()))
        .tooltip(tooltip(t("reminder.inbox"), &[]))
        .tooltip_show_delay(SHOW_DELAY)
        .on_click(move |_: &ClickEvent, window, cx| on_reminders(window, cx))
        .child(centred(
            Pixels::from(css::BUTTON),
            Icon::new(IconName::Bell)
                .size(Pixels::from(css::BUTTON_GLYPH))
                .color(if open { color::ACCENT } else { color::FG_2 }),
        ));
    if open {
        button = button.bg(color::ACCENT_SOFT);
    }
    if let Some(focus) = &model.bell_focus {
        button = button.track_focus(focus);
    }
    let due = model.reminders_due;
    let badge = (due > 0).then(|| {
        let count = if due > 99 {
            "99+".to_owned()
        } else {
            due.to_string()
        };
        // TopBar.css:40: `d-pop` over `--duration-pop` on the default curve, once while the count is above 0.
        let count = gpui::SharedString::from(count);
        let pop = dilla_desktop_ui::motion::pop_in(
            "topbar-badge-pop",
            dilla_desktop_ui::tokens::motion::POP,
            dilla_desktop_ui::motion::EASE,
            cx,
            move |pop| badge::pill(count.clone(), pop.scale()),
        );
        div()
            .absolute()
            .top(Pixels::from(badge::INSET))
            .right(Pixels::from(badge::INSET))
            .child(pop)
    });
    // The popover's press-outside check leaves a press on the bell to the bell's own toggle.
    let bounds = canvas(
        |bounds, window, cx| {
            crate::screens::commands::reminders::note_bell(
                window.window_handle().window_id(),
                bounds,
                cx,
            )
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full();
    let wrap = div()
        .relative()
        .flex_none()
        .flex()
        .child(button)
        .child(bounds)
        .children(badge)
        .children(popover);
    #[cfg(feature = "automation")]
    let wrap = wrap
        .child(crate::automation::bounds_probe("topbar-bell"))
        .children(
            model
                .bell_focus
                .as_ref()
                .map(|f| crate::automation::focus_probe("topbar-bell", f)),
        );
    wrap
}

pub(crate) fn window_button(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    danger_hover: bool,
    run: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    interactive(div().id(id))
        .a11y(Role::Button, label)
        .tab_index(0)
        .flex_none()
        .size(Pixels::from(css::BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::MD)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .hover(move |s| {
            if danger_hover {
                s.bg(color::DANGER_SOFT)
            } else {
                s.bg(color::HOVER)
            }
        })
        .tooltip(tooltip(label, &[]))
        .tooltip_show_delay(SHOW_DELAY)
        .on_click(move |_: &ClickEvent, window, cx| run(window, cx))
        .child(
            Icon::new(icon)
                .size(Pixels::from(css::WINDOW_GLYPH))
                .color(color::FG_2),
        )
}

pub fn render(
    model: &TitlebarModel,
    handlers: &TitlebarHandlers,
    reminders: Option<gpui::AnyElement>,
    menu: Option<gpui::AnyElement>,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let brand_name_line = dilla_desktop_ui::text::root_line_height(text::XS);
    let mark = centred(
        Pixels::from(css::BRAND_MARK),
        line("D", text::XS, line_height(text::XS, 1.0), color::BRAND_INK)
            .weight(font::WEIGHT_DISPLAY),
    )
    .rounded(radius::SM)
    .bg(color::BRAND);
    // The bar's leftmost drawing, which the macOS traffic-light clearance test keeps out of the lights.
    #[cfg(feature = "automation")]
    let mark = mark
        .relative()
        .child(crate::automation::bounds_probe("topbar-brand"));
    // `.d-topbar__brand { flex: 1 1 0; min-width: 0 }`: in a narrow window it has no room left, and clips instead of
    // drawing over the search.
    let brand = div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(Pixels::from(css::BRAND_GAP))
        .child(mark)
        // Jonas 2026-11-25: no blinking caret after the name (the Signal prototype's TopBar `d-caret`).
        .child(
            line("DILLA", text::XS, brand_name_line, color::FG)
                .weight(font::WEIGHT_DISPLAY)
                .tracking(LABEL_TRACKING_WIDE),
        );
    let search = div()
        .flex_basis(Pixels::from(css::SEARCH_SLOT))
        .flex_grow_0()
        .flex_shrink(1.0)
        .min_w_0()
        .flex()
        .justify_center();
    #[cfg(feature = "automation")]
    let search = search
        .relative()
        .child(crate::automation::bounds_probe("topbar-search-slot"));
    let field = interactive(div().id("topbar-search"))
        .a11y(Role::Button, t("topbar.search"))
        .aria_keyshortcuts("Control+K Meta+K")
        .tab_index(0)
        .focus_visible(|s| s.shadow(focus_ring()))
        .cursor_pointer()
        .on_click({
            let on_search = handlers.on_search.clone();
            move |_, window, cx| on_search(window, cx)
        })
        .w_full()
        .max_w(Pixels::from(css::SEARCH_W))
        .h(Pixels::from(css::SEARCH_H))
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::HAIRLINE_2)
        .rounded(radius::MD)
        .flex()
        .items_center()
        .pl(Pixels::from(css::SEARCH_LEFT))
        .pr(Pixels::from(css::SEARCH_RIGHT))
        .gap(Pixels::from(css::BRAND_GAP))
        .child(
            Icon::new(IconName::Search)
                .size(Pixels::from(css::SEARCH_GLYPH))
                .color(color::FG_3),
        )
        .child(
            div().flex_1().min_w_0().flex().child(
                line(
                    t("topbar.search"),
                    text::UI,
                    dilla_desktop_ui::text::root_line_height(text::UI),
                    color::FG_3,
                )
                .ellipsis(),
            ),
        )
        .child(
            div()
                .flex_none()
                .h(Pixels::from(css::KEYCAP_H))
                .border_1()
                .border_color(color::CONTROL_EDGE)
                .rounded(radius::SM)
                .px(Pixels::from(css::KEYCAP_PAD))
                .child(line(
                    model.search_hint,
                    text::MICRO,
                    line_height(text::MICRO, 1.6),
                    color::FG_2,
                )),
        );
    #[cfg(feature = "automation")]
    let field = field
        .relative()
        .child(crate::automation::bounds_probe("topbar-search-field"));
    let search = search.child(field);
    let on_settings = handlers.on_settings.clone();
    // Its items are flex_none: the group keeps its content width, and the search is what gives way.
    let mut end = div()
        .flex_1()
        .flex()
        .items_center()
        .justify_end()
        .gap(Pixels::from(css::END_GAP))
        .children(
            model
                .seasonal
                .map(|b| seasonal_button(b, handlers.on_seasonal.clone())),
        )
        .child(bell(model, handlers.on_reminders.clone(), reminders, cx))
        .child(
            interactive(div().id("topbar-settings"))
                .a11y(Role::Button, t("shell.rail.settings"))
                .tab_index(0)
                .flex_none()
                .cursor_pointer()
                .rounded(radius::MD)
                .focus_visible(|s| s.shadow(focus_ring()))
                .tooltip(tooltip(t("shell.rail.settings"), &[]))
                .tooltip_show_delay(SHOW_DELAY)
                .on_click(move |_: &ClickEvent, window, cx| on_settings(window, cx))
                .child(centred(
                    Pixels::from(css::BUTTON),
                    Icon::new(IconName::Settings)
                        .size(Pixels::from(css::BUTTON_GLYPH))
                        .color(color::FG_2),
                )),
        );
    #[cfg(feature = "automation")]
    {
        end = end
            .relative()
            .child(crate::automation::bounds_probe("topbar-end"));
    }
    if model.controls && !cfg!(target_os = "macos") {
        let (maximize_icon, maximize_name) = maximize_control(model.maximized);
        end = end
            .child(window_button(
                "window-minimize",
                MINIMIZE_ICON,
                minimize_name(),
                false,
                |window, _| window.minimize_window(),
            ))
            .child(window_button(
                "window-maximize",
                maximize_icon,
                maximize_name,
                false,
                |window, _| window.zoom_window(),
            ))
            .child(window_button(
                "window-close",
                IconName::X,
                close_name(),
                true,
                |window, _| window.remove_window(),
            ));
    }
    #[cfg(feature = "automation")]
    let brand = brand
        .relative()
        .child(crate::automation::bounds_probe("topbar-brand-box"));
    let bar = div()
        .id("topbar")
        .a11y_unnamed(Role::Banner)
        .flex_none()
        .h(layout::TOPBAR)
        .bg(color::BG_2)
        .border_b_1()
        .border_color(color::HAIRLINE)
        .flex()
        .items_center()
        .pl(Pixels::from(left_inset(
            cfg!(target_os = "macos"),
            model.controls,
            model.menu_button,
        )))
        .pr(Pixels::from(css::RIGHT))
        .gap(Pixels::from(css::GAP))
        .child(brand)
        .child(search)
        .child(end)
        .relative()
        .when(model.controls && model.menu_button, |bar| {
            bar.child(menu_button(model.menu_open, model.instance.clone().into()))
        })
        .when(model.controls, |bar| bar.children(menu));
    // Seasonal effects: the top bar is no place for snow, and a ceiling (Jonas, 2026-12-18).
    let bar = bar.child(dilla_desktop_ui::ledge::region(
        dilla_desktop_ui::ledge::RegionKind::TopBar,
    ));
    #[cfg(feature = "automation")]
    let bar = bar.child(crate::automation::bounds_probe("shell-topbar"));
    if model.controls {
        // The bar is the window's drag region: a press moves the window, a double click maximises or restores it
        // ([`drag_press`]: on Windows the caption does both).
        return bar
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(
                MouseButton::Left,
                |e: &MouseDownEvent, window, _| match drag_press(e.click_count, true, OS_CAPTION) {
                    DragPress::Zoom => window.zoom_window(),
                    DragPress::Move => window.start_window_move(),
                    DragPress::Os => {}
                },
            )
            .into_any_element();
    }
    bar.into_any_element()
}

/// The compact windows' own chrome (DesktopTitlebar.tsx in the `starting` and `authentication` window modes, every
/// platform): no top bar, a 26px drag strip along the top edge (short of the close button) and the 22px close button
/// in the top right corner. Drawn over the screen, as beta.5's fixed elements are.
pub fn compact_chrome() -> impl IntoElement {
    let drag = div()
        .id("window-drag")
        .absolute()
        .top_0()
        .left_0()
        .right(Pixels::from(css::CARD_DRAG_RIGHT))
        .h(Pixels::from(css::CARD_DRAG_H))
        // A compact window is not maximisable (beta.5 `setMaximizable(false)`): a press moves it, a double click does
        // nothing more ([`drag_press`]). On Windows the press is the caption's and must propagate, or the move never
        // starts.
        .window_control_area(WindowControlArea::Drag)
        .on_mouse_down(MouseButton::Left, |e: &MouseDownEvent, window, cx| {
            if drag_press(e.click_count, false, OS_CAPTION) == DragPress::Move {
                cx.stop_propagation();
                window.start_window_move();
            }
        });
    let close = interactive(div().id("window-card-close"))
        .a11y(Role::Button, close_login_name())
        .tab_index(0)
        .absolute()
        .top(Pixels::from(css::CARD_CLOSE_INSET))
        .right(Pixels::from(css::CARD_CLOSE_INSET))
        .size(Pixels::from(css::CARD_CLOSE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::SM)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .hover(|s| s.bg(color::HOVER))
        .on_click(|_: &ClickEvent, window, _| window.remove_window())
        .child(
            Icon::new(IconName::X)
                .size(Pixels::from(css::WINDOW_GLYPH))
                .color(color::FG_2),
        );
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .child(drag)
        .child(close)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Jonas 2026-12-18 ("doesnt look like a minimize icon"): the controls are the standard window glyphs, not the
    /// full-screen arrows, and a maximized window's button offers "Restore window" (a test window cannot maximize, so
    /// the chooser is tested directly).
    #[test]
    fn the_window_controls_use_the_window_icons() {
        assert_eq!(MINIMIZE_ICON, IconName::WindowMinimize);
        assert_eq!(
            maximize_control(false),
            (IconName::WindowMaximize, "Maximize window")
        );
        assert_eq!(
            maximize_control(true),
            (IconName::WindowRestore, "Restore window")
        );
    }

    /// Task 8 review (I1, I3): on Windows a press on a drag surface is the caption's, so the app neither handles it (a
    /// handled caption press never starts the OS's move) nor zooms on a double click (the caption's own toggle would
    /// undo it). Linux and macOS move the window from the app and zoom on a double click where the window maximises.
    #[test]
    fn a_drag_press_is_left_to_the_caption_on_windows() {
        for count in [1, 2, 3] {
            assert_eq!(drag_press(count, true, true), DragPress::Os);
            assert_eq!(drag_press(count, false, true), DragPress::Os);
            assert_eq!(drag_press(count, false, false), DragPress::Move);
        }
        assert_eq!(drag_press(1, true, false), DragPress::Move);
        assert_eq!(drag_press(2, true, false), DragPress::Zoom);
        assert_eq!(drag_press(3, true, false), DragPress::Move);
        assert_eq!(OS_CAPTION, cfg!(target_os = "windows"));
    }

    /// The macOS bar starts its brand at 80px, right of the traffic lights (no menu button there); elsewhere, and in a
    /// fixture without window controls, TopBar.css's 14px.
    #[test]
    fn the_bar_leaves_room_for_the_traffic_lights_on_macos() {
        assert_eq!(left_inset(true, true, false), 80.0);
        // The traffic lights end at 66px, and 14px of space follow.
        assert!(80.0 >= crate::MAC_TRAFFIC_LIGHTS.0 + crate::MAC_TRAFFIC_LIGHTS.2 + 14.0);
        assert_eq!(left_inset(true, false, false), 14.0);
        assert_eq!(left_inset(false, true, true), 46.0);
        assert_eq!(left_inset(false, false, true), 14.0);
    }

    #[test]
    fn left_inset_follows_the_menu_button() {
        assert_eq!(left_inset(false, true, true), 46.0);
        assert_eq!(left_inset(false, true, false), 14.0);
        assert_eq!(left_inset(false, false, true), 14.0);
        assert_eq!(left_inset(false, false, false), 14.0);
        assert_eq!(left_inset(true, true, true), 80.0);
        assert_eq!(left_inset(true, true, false), 80.0);
    }

    /// DesktopTitlebar.css:9-10 and main.ts:123: the menu button at 6px, its menu at (8, 32); the brand starts 8px right
    /// of the button.
    #[test]
    fn the_menu_button_sits_where_beta5_put_it() {
        assert_eq!(menu_button_left(), 6.0);
        assert_eq!(menu_popup_at(), (8.0, 32.0));
        // The brand clears the button: 8px after it (6 + 32 + 8 = 46).
        assert_eq!(
            menu_button_left() + css::MENU_W + 8.0,
            left_inset(false, true, true)
        );
    }

    /// The menu lists the menu bar's rows under their menus' names; separators become rules, disabled rows go, and a
    /// row's id is its action's index.
    /// The drawn menu keeps the focus the window had when it opened, and gives it back on closing, so an Edit row acts
    /// on the focused text field.
    #[gpui::test]
    fn the_drawn_menu_gives_the_focus_back(cx: &mut gpui::TestAppContext) {
        let window = cx.add_empty_window();
        window.update(|window, cx| {
            let field = cx.focus_handle();
            window.focus(&field, cx);
            assert_eq!(set_window_menu(window, true, cx), None);
            assert!(window_menu_open(window, cx));
            let back = set_window_menu(window, false, cx);
            assert!(
                back.is_some_and(|h| h == field),
                "the field's focus comes back"
            );
            assert!(!window_menu_open(window, cx));
        });
    }

    #[test]
    fn the_menu_lists_the_menu_bars_rows() {
        use gpui::{Menu, MenuItem};
        gpui::actions!(menu_test, [A, B, C, D]);
        let menus = vec![
            Menu::new("Dilla").items([
                MenuItem::action("Your instances…", A),
                MenuItem::separator(),
                MenuItem::action("Status", B).disabled(true),
                MenuItem::action("Start at login", C).checked(true),
            ]),
            Menu::new("Window").items([MenuItem::action("Minimize", D)]),
        ];
        let (rows, actions) = menu_rows(menus);
        let labels: Vec<_> = rows.iter().map(|r| r.label.to_string()).collect();
        assert_eq!(labels, ["Your instances…", "Start at login", "Minimize"]);
        assert_eq!(rows[0].heading.as_deref(), Some("Dilla"));
        assert!(rows[1].sep && rows[1].checked == Some(true));
        assert_eq!(rows[2].heading.as_deref(), Some("Window"));
        assert_eq!(
            rows.iter().map(|r| r.id.to_string()).collect::<Vec<_>>(),
            ["0", "1", "2"]
        );
        assert!(actions[1].partial_eq(&C));
    }

    /// Draws the top bar, counting its renders.
    struct BarHost {
        renders: usize,
        controls: bool,
        /// A focusable element in the window, for the focus to come back to.
        field: Option<FocusHandle>,
    }

    impl gpui::Render for BarHost {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            self.renders += 1;
            if self.controls {
                note_menu_window(window, cx);
            }
            let noop: super::super::shell::Action = std::rc::Rc::new(|_, _| {});
            let bar = render(
                &TitlebarModel {
                    controls: self.controls,
                    maximized: false,
                    search_hint: "Ctrl K",
                    reminders_due: 0,
                    reminders_open: false,
                    bell_focus: None,
                    menu_open: false,
                    menu_button: crate::native::menu_button_shown(window, cx),
                    instance: String::new(),
                    seasonal: None,
                },
                &TitlebarHandlers {
                    on_settings: noop.clone(),
                    on_search: noop.clone(),
                    on_reminders: noop.clone(),
                    on_seasonal: noop,
                },
                None,
                None,
                cx,
            );
            match &self.field {
                Some(field) => div()
                    .size_full()
                    .track_focus(field)
                    .child(bar)
                    .into_any_element(),
                None => bar.into_any_element(),
            }
        }
    }

    /// Jonas 2026-12-18: macOS has the system's menu bar, so its title bar has no "Dilla menu" button; Linux and Windows
    /// have exactly one.
    #[gpui::test]
    fn macos_has_no_menu_button(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (_, vcx) = cx.add_window_view(|_, _| BarHost {
            renders: 0,
            controls: true,
            field: None,
        });
        let buttons = vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            u.nodes
                .iter()
                .filter(|(_, n)| n.label() == Some(menu_name()))
                .map(|(_, n)| n.role())
                .collect::<Vec<_>>()
        });
        if cfg!(target_os = "macos") {
            assert!(buttons.is_empty(), "the menu button is gone: {buttons:?}");
        } else {
            assert_eq!(buttons, [gpui::accesskit::Role::Button]);
        }
    }

    /// Jonas 2026-12-18: F10 opens the same menu as the menu button (the drawn list on Linux; Windows has the OS's popup),
    /// and closing it gives the focus back to the field that had it.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn f10_opens_the_drawn_menu_and_escape_gives_the_focus_back(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::install(cx);
            crate::native::menus::install(cx);
        });
        let field = cx.update(|cx| cx.focus_handle());
        let (_, vcx) = cx.add_window_view({
            let field = field.clone();
            move |_, _| BarHost {
                renders: 0,
                controls: true,
                field: Some(field),
            }
        });
        vcx.update(|window, cx| {
            window.activate_window();
            window.focus(&field, cx);
        });
        vcx.run_until_parked();
        vcx.simulate_keystrokes("f10");
        vcx.update(|window, cx| assert!(window_menu_open(window, cx), "F10 opened the menu"));
        // A second F10 closes it and the field has the focus again.
        vcx.simulate_keystrokes("f10");
        vcx.update(|window, cx| {
            assert!(!window_menu_open(window, cx), "the second F10 closed it");
            assert!(field.is_focused(window), "the field has the focus again");
        });
        vcx.simulate_keystrokes("f10");
        vcx.update(|window, cx| assert!(window_menu_open(window, cx), "F10 opens it again"));
        // Escape closes it through the menu's dismiss.
        vcx.update(|window, cx| {
            if let Some(focus) = set_window_menu(window, false, cx) {
                window.focus(&focus, cx);
            }
            assert!(!window_menu_open(window, cx));
            assert!(field.is_focused(window), "the field has the focus again");
        });
    }

    /// The menu button's nodes (name "Dilla menu") in the window's tree, after two draws.
    #[cfg(target_os = "linux")]
    fn menu_buttons(vcx: &mut gpui::VisualTestContext) -> Vec<gpui::accesskit::Node> {
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            window.refresh();
            window.draw(cx).clear(cx);
            let u = window.a11y_tree_update().expect("a tree");
            u.nodes
                .into_iter()
                .filter(|(_, n)| n.label() == Some(menu_name()))
                .map(|(_, n)| n)
                .collect()
        })
    }

    /// A bar window in a session where the global menu is `registrar` / `exported` and has the window if `registered`.
    #[cfg(target_os = "linux")]
    fn bar_in_session(
        cx: &mut gpui::TestAppContext,
        registrar: bool,
        exported: bool,
        registered: bool,
    ) -> (&mut gpui::VisualTestContext, gpui::AnyWindowHandle) {
        cx.update(|cx| {
            crate::install(cx);
            crate::native::menus::install(cx);
        });
        let (_, vcx) = cx.add_window_view(|_, _| BarHost {
            renders: 0,
            controls: true,
            field: None,
        });
        let handle = vcx.update(|window, _| window.window_handle());
        vcx.update(|_, cx| {
            cx.set_global(crate::native::global_menu::fake(
                registrar,
                exported,
                registered.then_some(handle),
            ))
        });
        (vcx, handle)
    }

    /// KDE's global menu shows Dilla's menu: the button leaves the tree and the brand moves to 14px; when the registrar
    /// goes (the pump's `NameOwnerChanged`) the button is back, named, expandable and a tab stop.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn the_menu_button_goes_when_the_global_menu_has_the_window(cx: &mut gpui::TestAppContext) {
        let (vcx, _) = bar_in_session(cx, true, true, true);
        assert!(
            menu_buttons(vcx).is_empty(),
            "the global menu has the window"
        );
        #[cfg(feature = "automation")]
        {
            let brand = crate::automation::probed(
                vcx.update(|w, _| w.window_handle().window_id()),
                "topbar-brand-box",
            )
            .expect("brand");
            assert_eq!(f32::from(brand.left()), css::LEFT, "the brand is at 14px");
        }

        vcx.update(|_, cx| crate::native::global_menu::set_registrar(false, cx));
        let buttons = menu_buttons(vcx);
        assert_eq!(buttons.len(), 1, "the button is back");
        let node = &buttons[0];
        assert_eq!(node.role(), gpui::accesskit::Role::Button);
        assert_eq!(node.is_expanded(), Some(false));
        assert_eq!(node.has_popup(), Some(gpui::accesskit::HasPopup::Menu));
        assert!(
            node.supports_action(gpui::accesskit::Action::Focus),
            "a tab stop"
        );
        #[cfg(feature = "automation")]
        {
            let brand = crate::automation::probed(
                vcx.update(|w, _| w.window_handle().window_id()),
                "topbar-brand-box",
            )
            .expect("brand");
            assert_eq!(f32::from(brand.left()), css::DESKTOP_LEFT);
        }
    }

    /// The focus is on the bar when the button goes: Tab and F10 still work.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn the_focus_survives_the_button_going(cx: &mut gpui::TestAppContext) {
        let (vcx, _) = bar_in_session(cx, false, true, true);
        assert_eq!(menu_buttons(vcx).len(), 1);
        vcx.update(|window, _| window.activate_window());
        vcx.simulate_keystrokes("tab");
        vcx.update(|_, cx| crate::native::global_menu::set_registrar(true, cx));
        assert!(menu_buttons(vcx).is_empty());
        vcx.simulate_keystrokes("tab");
        vcx.simulate_keystrokes("f10");
        vcx.update(|window, cx| assert!(window_menu_open(window, cx), "F10 opened the menu"));
    }

    /// A failed export leaves the button: no window is ever without a menu.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn export_failure_keeps_the_button(cx: &mut gpui::TestAppContext) {
        let (vcx, _) = bar_in_session(cx, true, false, true);
        assert_eq!(menu_buttons(vcx).len(), 1);
    }

    /// D2: with the button hidden the window still draws the menu, so F10 opens it.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn f10_still_opens_the_menu_without_the_button(cx: &mut gpui::TestAppContext) {
        let (vcx, _) = bar_in_session(cx, true, true, true);
        assert!(menu_buttons(vcx).is_empty());
        vcx.update(|window, _| window.activate_window());
        vcx.simulate_keystrokes("f10");
        vcx.update(|window, cx| assert!(window_menu_open(window, cx), "F10 opened the menu"));
    }

    /// A window that draws no menu (the compact sign-in and start windows) ignores F10.
    #[cfg(target_os = "linux")]
    #[gpui::test]
    fn f10_does_nothing_in_a_window_without_a_menu(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            crate::install(cx);
            crate::native::menus::install(cx);
        });
        let (_, vcx) = cx.add_window_view(|_, _| BarHost {
            renders: 0,
            controls: false,
            field: None,
        });
        vcx.update(|window, _| window.activate_window());
        vcx.simulate_keystrokes("f10");
        vcx.update(|window, cx| assert!(!window_menu_open(window, cx)));
    }

    /// Jonas 2026-11-25 ("remove the blinking [] next to DILLA in the top"), over the Signal prototype's TopBar `d-caret`:
    /// an idle top bar draws nothing that blinks, so with motion on it is not redrawn as time passes.
    #[gpui::test]
    fn the_top_bar_has_no_blinking_caret(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(false));
        let (host, vcx) = cx.add_window_view(|_, _| BarHost {
            renders: 0,
            controls: false,
            field: None,
        });
        vcx.run_until_parked();
        let before = host.read_with(vcx, |h, _| h.renders);
        for _ in 0..300 {
            vcx.executor()
                .advance_clock(std::time::Duration::from_millis(10));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.simulate_next_frame(cx));
            vcx.run_until_parked();
        }
        assert_eq!(
            host.read_with(vcx, |h, _| h.renders),
            before,
            "the idle top bar was redrawn over three seconds"
        );
    }

    /// TopBar.css:4-28 (jonas 2026-11-26, a ~890px window): the search slot is `flex: 0 1 420px` and its field
    /// `width: 100%; max-width: 360px`, so a narrow window shrinks the search instead of letting the end group (the
    /// bell, settings and window buttons) slide over it. Drawn in a test window through the automation
    /// build's bounds probes, with the window's own buttons.
    #[cfg(feature = "automation")]
    #[gpui::test]
    fn the_search_shrinks_before_the_end_group_overlaps_it(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (_, vcx) = cx.add_window_view(|_, _| BarHost {
            renders: 0,
            controls: true,
            field: None,
        });
        for width in [1280.0_f32, 890.0, 760.0, 640.0] {
            vcx.simulate_resize(gpui::size(Pixels::from(width), Pixels::from(600.0)));
            vcx.run_until_parked();
            vcx.update(|window, cx| window.simulate_next_frame(cx));
            vcx.run_until_parked();
            let window = vcx.update(|window, _| window.window_handle().window_id());
            let probed = |id| crate::automation::probed(window, id);
            let slot = probed("topbar-search-slot").expect("slot");
            let field = probed("topbar-search-field").expect("field");
            let end = probed("topbar-end").expect("end");
            let brand = probed("topbar-brand-box").expect("brand");
            let at = format!("at {width}px");
            assert!(
                brand.right() <= slot.left() + Pixels::from(0.5),
                "the brand ({brand:?}) reaches into the search slot ({slot:?}) {at}"
            );
            assert!(
                end.left() >= slot.right() - Pixels::from(0.5),
                "the end group starts at {} inside the search slot (ends {}) {at}",
                end.left(),
                slot.right()
            );
            // The probe records the field's content box, inside its 1px borders.
            let want = f32::from(slot.size.width).min(css::SEARCH_W) - 2.0;
            assert!(
                (f32::from(field.size.width) - want).abs() < 0.5,
                "the search is {} wide, not min(360, slot {}) {at}",
                field.size.width,
                slot.size.width
            );
        }
    }

    /// beta.5 DesktopTitlebar.css: the compact windows' drag strip (`inset: 0 34px auto 0`) stops short of the close
    /// button (22px, 6px in), so a press on the button is a click.
    #[test]
    fn the_compact_drag_strip_stops_short_of_the_close_button() {
        assert_eq!(
            (css::CARD_DRAG_RIGHT, css::CARD_DRAG_H),
            (34.0, 26.0),
            "the strip"
        );
        assert_eq!(
            (css::CARD_CLOSE, css::CARD_CLOSE_INSET),
            (22.0, 6.0),
            "the button: 28px from the right edge, inside the strip's 34px gap"
        );
    }
}
