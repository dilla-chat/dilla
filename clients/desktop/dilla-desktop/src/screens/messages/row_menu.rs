//! A message row's context menu (plan 2026-12-07, Decision D8): right-click, Shift+F10 or the Menu key on a row opens it.
//! It is pane-neutral: the log (and Task 10's thread pane) hands in its own entries and the anchor. **Copy** comes first
//! while the window's selection is in the pane and touches the row; the entries follow, and **Copy text** is the first
//! of them (`actions::message_actions`).

use std::rc::Rc;

use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use gpui::{
    AnyElement, App, Entity, FocusHandle, IntoElement, Pixels, Point, SharedString, Window,
};

use super::selection::Pane;
use super::ui::MessageUi;
use crate::strings::t;

/// The id of the Copy entry (`menu-item-copy`): the selection touching the row, as Ctrl/Cmd+C copies it.
pub const COPY: &str = "copy";

/// The open row menu: the row of `pane` it belongs to and where it floats.
#[derive(Clone)]
pub struct RowMenu {
    pub pane: Pane,
    pub row: String,
    pub at: Point<Pixels>,
    pub keyboard: bool,
}

/// What an entry runs.
pub type Run = Rc<dyn Fn(&mut Window, &mut App)>;

/// One entry: its automation id (`menu-item-<id>`), label, danger look, and what it runs.
#[derive(Clone)]
pub struct Entry {
    pub id: SharedString,
    pub label: SharedString,
    pub danger: bool,
    pub run: Run,
}

/// Opens the menu for row `row` of `pane` (pointer: at `at`; keyboard: at `keyboard_menu_at(row bounds)`). It closes
/// the other menus of the log: one menu at a time.
pub fn open(
    ui: &Entity<MessageUi>,
    pane: Pane,
    row: &str,
    at: Point<Pixels>,
    keyboard: bool,
    cx: &mut App,
) {
    ui.update(cx, |u, cx| {
        u.links.close_menu();
        u.menu = None;
        u.row_menu = Some(RowMenu {
            pane,
            row: row.to_owned(),
            at,
            keyboard,
        });
        cx.notify();
    });
}

fn close(ui: &Entity<MessageUi>, cx: &mut App) {
    ui.update(cx, |u, cx| {
        u.menu_selection = None;
        if u.row_menu.take().is_some() {
            cx.notify();
        }
    });
}

/// Whether the window's selection is in `pane`, is not empty and reaches row `row`.
fn selection_touches(ui: &MessageUi, pane: Pane, row: &str) -> bool {
    let g = ui.geometry.borrow();
    // A press on the menu itself took the selection aside (`selection::clear_on_press`); it still counts.
    let held = ui.selection.as_ref().or(ui.menu_selection.as_ref());
    let (Some(sel), Some(order)) = (held, g.drawn_order(pane)) else {
        return false;
    };
    sel.pane == pane
        && !sel.is_empty()
        && sel
            .range_in(row, &order, usize::MAX)
            .is_some_and(|r| !r.is_empty())
}

/// Row `row` of `pane`'s open context menu, if it is open (Decision D8): Copy first while the window's selection is in
/// `pane` and touches the row, then `entries`. Closing it from the keyboard refocuses `back`.
pub fn menu(
    ui: &Entity<MessageUi>,
    pane: Pane,
    row: &str,
    entries: Vec<Entry>,
    back: Option<&FocusHandle>,
    cx: &App,
) -> Option<AnyElement> {
    let open = ui
        .read(cx)
        .row_menu
        .clone()
        .filter(|m| m.pane == pane && m.row == row)?;
    let mut items = Vec::with_capacity(entries.len() + 1);
    if selection_touches(ui.read(cx), pane, row) {
        items.push(MenuItem::new(COPY, t("messages.menu.copy")));
    }
    items.extend(entries.iter().map(|e| {
        let item = MenuItem::new(e.id.clone(), e.label.clone());
        if e.danger { item.danger() } else { item }
    }));
    let (pick, change) = (ui.clone(), ui.clone());
    let back_to = back.cloned();
    let menu = ActionMenu::new("message-menu", t("messages.menu.label"), items)
        .open(true)
        .at(open.at)
        .no_trigger(if open.keyboard { back } else { None })
        .on_select(move |id, window, cx| {
            pick.update(cx, |u, _| {
                if let Some(sel) = u.menu_selection.take() {
                    u.selection.get_or_insert(sel);
                }
            });
            close(&pick, cx);
            if id == COPY {
                // The focus goes back to the row first, so the action reaches the pane that holds the selection.
                if let Some(back) = &back_to {
                    window.focus(back, cx);
                }
                window.dispatch_action(Box::new(crate::screens::timeline::CopySelection), cx);
            } else if let Some(e) = entries.iter().find(|e| e.id.as_ref() == id) {
                (e.run)(window, cx);
            }
        })
        .on_open_change(move |open, _, cx| {
            if !open {
                close(&change, cx);
            }
        });
    Some(menu.into_any_element())
}
