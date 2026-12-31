//! The button that opens a file's menu: after the save on a card, over the corner of a picture, and in the large view's bar.

use std::cell::Cell;
use std::rc::Rc;

use gpui::accesskit::HasPopup;
use gpui::{
    AnyElement, App, Bounds, Div, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    Pixels, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, canvas, div, px,
};

use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::focus_ring;
use crate::tokens::{color, radius};

/// On a card, as its save is.
pub const ON_CARD: f32 = 28.0;
const ON_TILE_W: f32 = 28.0;
const ON_TILE_H: f32 = 26.0;
/// From the top and the right edge of a picture.
const TILE_INSET: f32 = 6.0;
/// In the large view's bar, as its buttons are.
const ON_BAR: f32 = 32.0;
const GLYPH: f32 = 14.0;

/// Opens the menu of a button that is drawn at these bounds.
pub type OnMore = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App)>;

pub struct MoreButton {
    pub id: SharedString,
    pub label: SharedString,
    pub focus: FocusHandle,
    /// Its menu is open.
    pub open: bool,
    pub on_open: OnMore,
    /// Laid over it, for the automation interface.
    pub probe: AnyElement,
}

impl MoreButton {
    fn button(self, width: f32, height: f32) -> Stateful<Div> {
        let drawn = Rc::new(Cell::new(Bounds::default()));
        let (keep, on_open) = (drawn.clone(), self.on_open);
        div()
            .id(gpui::ElementId::Name(self.id.clone()))
            .debug_selector({
                let id = self.id;
                move || id.to_string()
            })
            .flex_none()
            .w(px(width))
            .h(px(height))
            .flex()
            .items_center()
            .justify_center()
            .rounded(radius::MD)
            .a11y(Role::Button, self.label)
            .aria_expanded(self.open)
            .node_props(|n| n.set_has_popup(HasPopup::Menu))
            .track_focus(&self.focus.tab_stop(true))
            .cursor_pointer()
            .hover(|s| s.bg(color::SURFACE_HI))
            .focus_visible(|s| s.shadow(focus_ring()))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                on_open(drawn.get(), window, cx);
            })
            .child(
                Icon::new(IconName::Ellipsis)
                    .size(px(GLYPH))
                    .color(color::FG_STRONG),
            )
            .child(
                canvas(move |bounds, _, _| keep.set(bounds), |_, _, _, _| {})
                    .absolute()
                    .size_full(),
            )
            .child(self.probe)
    }

    /// After a card's save.
    pub fn on_card(self) -> AnyElement {
        let open = self.open;
        let button = self.button(ON_CARD, ON_CARD).relative();
        let button = if open {
            button.bg(color::SURFACE_HI)
        } else {
            button
        };
        button.into_any_element()
    }

    /// Over the top right corner of a picture, whose hover group is `group`. `shown`: also while the pointer is elsewhere.
    pub fn on_tile(self, group: SharedString, shown: bool) -> AnyElement {
        let button = self
            .button(ON_TILE_W, ON_TILE_H)
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::LINE_STRONG)
            .shadow(crate::metrics::shadow_menu());
        div()
            .absolute()
            .top(px(TILE_INSET))
            .right(px(TILE_INSET))
            .opacity(if shown { 1.0 } else { 0.0 })
            .group_hover(group, |s| s.opacity(1.0))
            .child(button.relative())
            .into_any_element()
    }

    /// Among the large view's buttons.
    pub fn on_bar(self) -> AnyElement {
        self.button(ON_BAR, ON_BAR)
            .relative()
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::HAIRLINE_2)
            .into_any_element()
    }
}
