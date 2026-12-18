//! One device of the account in Settings -> Devices & sync: a row of the settings redesign (METRICS.md, Rows; the
//! `s_devices` prototype).
//!
//! The row sits in a card (the card draws the hairlines between rows): 58px at least, 13px 16px of padding, the name
//! (12.5/600) with its tags (neutral for where it runs, accent for "This device") over the meta line (11.5/17 `--fg-2`,
//! "Active now · d3f9a1"), and 20px from the text the controls, 8px apart: the ghost **Rename** (named "Rename {name}", so a
//! screen reader knows which device it renames) and the row's action (Sign out or Remove, red-bordered: README §7.8).
//!
//! A row with a menu is also a tab stop that opens it with a right click, Shift+F10 or the Menu key (Rename is there too);
//! it is named by the device, its tag and its state, and described by its meta line.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px,
};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem, opens_context_menu};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::tag::{SettingsTag, TagTone};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::text::{flow_paragraph, line, line_height, root_line_height};
use dilla_desktop_ui::tokens::{color, font, radius, settings, text};

/// The gap between the text and the controls when they wrap under it (as `SettingsRow`'s 10px).
const WRAP_GAP: f32 = 10.0;
/// The label's line height (12.5 at 1.6, as a redesign `SettingsRow`'s).
const LABEL_LEADING: f32 = 1.6;
/// The meta line: 11.5 / 17 (the redesign's hint).
const META_LEADING: f32 = 17.0;

type Select = Rc<dyn Fn(&str, &mut Window, &mut App) + 'static>;
type Press = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

struct Menu {
    label: SharedString,
    items: Vec<MenuItem>,
    on_select: Select,
}

struct Action {
    label: SharedString,
    on_press: Press,
}

struct Rename {
    /// The visible text ("Rename").
    label: SharedString,
    /// The accessible name ("Rename Ulmtop").
    name: SharedString,
    on_press: Press,
}

#[derive(IntoElement)]
pub struct DeviceRow {
    id: ElementId,
    name: SharedString,
    own_label: Option<SharedString>,
    platform_label: Option<SharedString>,
    state: Option<SharedString>,
    seen: Option<SharedString>,
    rename: Option<Rename>,
    action: Option<Action>,
    /// The action button's automation name (`device-<i>-action`, the fixtures' `gpui` step ids).
    action_probe: Option<&'static str>,
    menu: Option<Menu>,
}

impl DeviceRow {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            own_label: None,
            platform_label: None,
            state: None,
            seen: None,
            rename: None,
            action: None,
            action_probe: None,
            menu: None,
        }
    }

    /// The "This device" tag of this device's row.
    pub fn own_label(mut self, label: impl Into<SharedString>) -> Self {
        self.own_label = Some(label.into());
        self
    }

    /// Where the device runs ("Desktop · Linux"): informational, never a trust signal.
    pub fn platform_label(mut self, label: impl Into<SharedString>) -> Self {
        self.platform_label = Some(label.into());
        self
    }

    /// The device's state ("not yet in the device list", "removed"): after the activity on the meta line.
    pub fn state(mut self, state: impl Into<SharedString>) -> Self {
        self.state = Some(state.into());
        self
    }

    /// The activity and the id ("Active now · d3f9a1").
    pub fn seen(mut self, seen: impl Into<SharedString>) -> Self {
        self.seen = Some(seen.into());
        self
    }

    /// Names the action button for the automation build (and window tests).
    pub fn action_probe(mut self, id: &'static str) -> Self {
        self.action_probe = Some(id);
        self
    }

    /// The visible Rename button: `label` drawn, `name` its accessible name.
    pub fn rename(
        mut self,
        label: impl Into<SharedString>,
        name: impl Into<SharedString>,
        on_press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.rename = Some(Rename {
            label: label.into(),
            name: name.into(),
            on_press: Rc::new(on_press),
        });
        self
    }

    /// The row's action (Sign out, Remove): a danger button, as everything that removes a device is.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        on_press: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some(Action {
            label: label.into(),
            on_press: Rc::new(on_press),
        });
        self
    }

    pub fn menu(
        mut self,
        label: impl Into<SharedString>,
        items: Vec<MenuItem>,
        on_select: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.menu = Some(Menu {
            label: label.into(),
            items,
            on_select: Rc::new(on_select),
        });
        self
    }

    /// The meta line: the activity and id, then the state.
    fn meta(&self) -> Option<SharedString> {
        match (&self.seen, &self.state) {
            (Some(seen), Some(state)) => Some(format!("{seen} · {state}").into()),
            (Some(one), None) | (None, Some(one)) => Some(one.clone()),
            (None, None) => None,
        }
    }
}

struct Memory {
    open: bool,
    at: Option<Point<Pixels>>,
    focus: gpui::FocusHandle,
}

/// A ghost settings-row button (30px, 0 12px, 11.5 `--fg-strong`, hover `--surface-hi`) whose accessible name says more
/// than its text: `Button` names itself by its text only.
fn named_ghost(id: ElementId, rename: Rename) -> impl IntoElement {
    let press = rename.on_press;
    div()
        .id(id)
        .a11y(Role::Button, rename.name)
        .flex()
        .flex_none()
        .items_center()
        .h(settings::BUTTON)
        .px(settings::BUTTON_PAD_X)
        .rounded(radius::MD)
        .border_1()
        .border_color(gpui::transparent_black())
        .font_family(font::MONO)
        .text_size(text::BTN)
        .font_weight(font::WEIGHT_BTN)
        .tab_index(0)
        .cursor_pointer()
        .hover(|s| s.bg(color::SURFACE_HI))
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_click(move |e, window, cx| press(e, window, cx))
        .child(
            line(
                rename.label,
                text::BTN,
                root_line_height(text::BTN),
                color::FG_STRONG,
            )
            .weight(font::WEIGHT_BTN),
        )
}

impl RenderOnce for DeviceRow {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let memory = window.use_keyed_state((self.id.clone(), "row"), cx, |_, cx| Memory {
            open: false,
            at: None,
            focus: cx.focus_handle().tab_stop(true),
        });
        let (open, at, focus) = memory.read_with(cx, |m, _| (m.open, m.at, m.focus.clone()));
        let set = {
            let memory = memory.clone();
            move |open: bool, at: Option<Point<Pixels>>, cx: &mut App| {
                memory.update(cx, |m, cx| {
                    m.open = open;
                    m.at = at;
                    cx.notify();
                });
            }
        };
        let meta = self.meta();

        // The name and its tags, 8px apart, over the meta line 2px under it.
        let mut head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(settings::CONTROL_GAP)
            .min_w_0()
            .child(
                line(
                    self.name.clone(),
                    text::SM,
                    line_height(text::SM, LABEL_LEADING),
                    color::FG,
                )
                .weight(font::WEIGHT_LABEL),
            );
        if let Some(label) = &self.platform_label {
            head = head.child(SettingsTag::new(
                (self.id.clone(), "platform"),
                label.clone(),
                TagTone::Neutral,
            ));
        }
        if let Some(label) = &self.own_label {
            head = head.child(SettingsTag::new(
                (self.id.clone(), "own"),
                label.clone(),
                TagTone::Accent,
            ));
        }
        let mut main = div().flex().flex_col().flex_1().min_w_0().child(head);
        if let Some(meta) = &meta {
            main = main.child(
                div()
                    .mt(settings::HINT_GAP)
                    .w_full()
                    .max_w(settings::HINT_MAX)
                    .child(flow_paragraph(
                        meta.clone(),
                        text::BTN,
                        META_LEADING,
                        color::FG_2,
                    )),
            );
        }

        let mut menus: Vec<AnyElement> = Vec::new();
        if let Some(menu) = &self.menu {
            let on_select = menu.on_select.clone();
            let close = set.clone();
            let mut context = ActionMenu::new(
                (self.id.clone(), "context"),
                menu.label.clone(),
                menu.items.clone(),
            )
            .no_trigger(Some(&focus))
            .priority(dilla_desktop_ui::components::POPOVER_PRIORITY)
            .open(open)
            .on_select(move |id, window, cx| on_select(id, window, cx))
            .on_open_change(move |open, _, cx| close(open, None, cx));
            if let Some(at) = at {
                context = context.at(at);
            }
            menus.push(context.into_any_element());
        }

        let mut actions = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_end()
            .gap(settings::CONTROL_GAP);
        if let Some(rename) = self.rename.take() {
            actions = actions.child(named_ghost((self.id.clone(), "rename").into(), rename));
        }
        if let Some(action) = &self.action {
            let press = action.on_press.clone();
            let button = Button::new((self.id.clone(), "action"), action.label.clone())
                .variant(ButtonVariant::Danger)
                .size(ButtonSize::SettingsRow)
                .on_click(move |e, window, cx| press(e, window, cx));
            actions = match self.action_probe {
                Some(id) => actions.child(crate::tracked_box(id, button)),
                None => actions.child(button),
            };
        }

        let mut row = div()
            .id(self.id.clone())
            .relative()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(settings::TEXT_GAP)
            .gap_y(px(WRAP_GAP))
            .w_full()
            .min_w_0()
            .min_h(settings::ROW_MIN)
            .px(settings::ROW_PAD_X)
            .py(settings::ROW_PAD_Y);
        if self.menu.is_some() {
            let key_set = set.clone();
            let mouse_set = set.clone();
            // One tab stop (Shift+F10 opens the menu): named by the device, its tag and its state; its meta line is the
            // description. Names and ids are shown, never logged.
            row = row
                .a11y(
                    Role::Group,
                    [
                        Some(self.name.clone()),
                        self.own_label.clone(),
                        self.state.clone(),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", "),
                )
                .node_props(|n| n.set_has_popup(gpui::accesskit::HasPopup::Menu))
                .track_focus(&focus)
                .tab_stop(true)
                .focus_visible(|s| s.shadow(focus_ring()))
                .on_key_down(move |event, _, cx| {
                    if opens_context_menu(&event.keystroke) {
                        cx.stop_propagation();
                        key_set(true, None, cx);
                    }
                })
                .on_mouse_down(MouseButton::Right, move |event, _, cx| {
                    mouse_set(true, Some(event.position), cx);
                });
            if let Some(meta) = meta {
                row = row.aria_description(meta);
            }
        }
        row.child(main)
            .child(actions)
            // The menu takes no place in the row: it hangs at the row's right edge, where the actions end.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right(settings::ROW_PAD_X)
                    .flex()
                    .items_center()
                    .children(menus),
            )
    }
}
