//! The permission grid of one entry in a channel: groups of rows, each a right over its hint with Allow, Default and Deny
//! as one segmented choice. A row says when a choice does nothing: a right that a channel can only take away offers no
//! Allow, one that no channel changes leads to Roles, and a stored choice without effect is flagged until it is cleared. A
//! row that cannot be changed gives the reason, and a group that means nothing in this kind of channel is folded.

use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use super::layout;
use crate::a11y::{Accessible, Role};
use crate::components::segmented::Segmented;
use crate::components::tag::{SettingsTag, TagTone};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::metrics::{LABEL_TRACKING_WIDE, focus_ring};
use crate::roving::focus_handles;
use crate::text::{flow_paragraph, line, line_height, root_line_height};
use crate::tokens::{color, font, radius, text};

/// What the instance does with a row's choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridRule {
    /// Allow, Default and Deny.
    ThreeWay,
    /// Default and Deny: an Allow would give nothing.
    DenyOnly,
    /// Nothing to choose: a link to Roles stands in the control's place.
    SetInRoles,
}

/// A stored choice that does nothing.
pub struct GridStale {
    /// "A stored Allow does nothing here."
    pub text: SharedString,
    /// The accessible name of "clear it"; `None` when it may not be cleared.
    pub clear: Option<SharedString>,
}

/// One right: its id (the host's key), label, hint and stored value (`allow`, `inherit` or `deny`).
pub struct GridRow {
    pub id: SharedString,
    pub label: SharedString,
    pub hint: SharedString,
    pub value: &'static str,
    pub rule: GridRule,
    /// The accessible name of the row's control.
    pub name: SharedString,
    pub stale: Option<GridStale>,
    /// Why the row cannot be changed; it takes the hint's place.
    pub locked: Option<SharedString>,
    /// The one choice that a locked row still takes.
    pub only: Option<&'static str>,
}

/// A group that means nothing in this kind of channel: a button that opens it, with the fact beside it.
pub struct GridFold {
    pub open: bool,
    /// The button's accessible name.
    pub name: SharedString,
    pub note: SharedString,
}

pub struct GridGroup {
    pub id: SharedString,
    pub title: SharedString,
    pub fold: Option<GridFold>,
    pub rows: Vec<GridRow>,
}

/// The words every row shares.
#[derive(Clone)]
pub struct GridWords {
    /// The three choices, in order: allow, inherit, deny.
    pub choices: [SharedString; 3],
    pub deny_only: SharedString,
    pub not_here: SharedString,
    pub open_roles: SharedString,
    pub clear: SharedString,
}

type Change = Rc<dyn Fn(&str, &str, &mut Window, &mut App) + 'static>;
type Fold = Rc<dyn Fn(&str, &mut Window, &mut App) + 'static>;
type Open = Rc<dyn Fn(&mut Window, &mut App) + 'static>;

const HINT_LINE: f32 = 16.0;
const ICON: gpui::Pixels = px(12.0);

#[derive(IntoElement)]
pub struct PermissionGrid {
    id: ElementId,
    groups: Vec<GridGroup>,
    words: GridWords,
    disabled: bool,
    on_change: Option<Change>,
    on_fold: Option<Fold>,
    on_roles: Option<Open>,
}

impl PermissionGrid {
    pub fn new(id: impl Into<ElementId>, groups: Vec<GridGroup>, words: GridWords) -> Self {
        Self {
            id: id.into(),
            groups,
            words,
            disabled: false,
            on_change: None,
            on_fold: None,
            on_roles: None,
        }
    }

    /// Nothing can be changed for now (the dialog is saving).
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// `(row id, new value)`: only a change, so choosing what is already shown never clears a stored choice.
    pub fn on_change(
        mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    /// A folded group's button was pressed (the group's id).
    pub fn on_fold(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_fold = Some(Rc::new(handler));
        self
    }

    /// "Set in Roles" was pressed.
    pub fn on_roles(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_roles = Some(Rc::new(handler));
        self
    }

    fn heading(&self, group: &GridGroup) -> AnyElement {
        let title = || {
            line(
                group.title.to_uppercase(),
                text::MICRO,
                line_height(text::MICRO, 1.5),
                color::FG_3,
            )
            .weight(font::WEIGHT_LABEL)
            .tracking(LABEL_TRACKING_WIDE)
        };
        let Some(fold) = &group.fold else {
            return title().into_any_element();
        };
        let (id, on_fold) = (group.id.clone(), self.on_fold.clone());
        let icon = if fold.open {
            IconName::ChevronDown
        } else {
            IconName::ChevronRight
        };
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(layout::ROW_GAP)
            .child(
                div()
                    .id((self.id.clone(), format!("fold-{}", group.id)))
                    .a11y(Role::Button, fold.name.clone())
                    .aria_expanded(fold.open)
                    .tab_index(0)
                    .flex()
                    .items_center()
                    .gap(layout::ROW_GAP)
                    .min_h(px(24.0))
                    .px(px(4.0))
                    .ml(px(-4.0))
                    .rounded(radius::SM)
                    .cursor_pointer()
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .child(Icon::new(icon).size(ICON).color(color::FG_2))
                    .child(title())
                    .on_click(move |_, window, app| {
                        if let Some(on_fold) = &on_fold {
                            on_fold(&id, window, app);
                        }
                    }),
            )
            .child(
                div()
                    .id((self.id.clone(), format!("note-{}", group.id)))
                    .a11y(Role::Paragraph, fold.note.clone())
                    .max_w_full()
                    .child(crate::text::flow_paragraph(
                        fold.note.clone(),
                        text::XS,
                        HINT_LINE,
                        color::FG_2,
                    )),
            )
            .into_any_element()
    }

    fn row(&self, row: GridRow, window: &mut Window, cx: &mut App) -> AnyElement {
        let [allow, inherit, deny] = &self.words.choices;
        let mut choices = vec![("inherit", inherit), ("deny", deny)];
        if row.rule == GridRule::ThreeWay {
            choices.insert(0, ("allow", allow));
        }
        // An Allow the row does not offer reads as what it does: the default.
        let shown = if choices.iter().any(|(value, _)| *value == row.value) {
            row.value
        } else {
            "inherit"
        };
        let control_id = SharedString::from(format!("{:?}-{}", self.id, row.id));
        // Held here and not by the control, so "clear it" can hand the focus to it: the button goes with the flag.
        let handles = focus_handles(
            (ElementId::from(control_id.clone()), "focus"),
            choices.len(),
            window,
            cx,
        );
        let tag = match row.rule {
            GridRule::ThreeWay => None,
            GridRule::DenyOnly => Some(self.words.deny_only.clone()),
            GridRule::SetInRoles => Some(self.words.not_here.clone()),
        };
        let control = if row.rule == GridRule::SetInRoles {
            let on_roles = self.on_roles.clone();
            div()
                .id(control_id.clone())
                .a11y(Role::Link, row.name.clone())
                .aria_description(row.hint.clone())
                .track_focus(&handles[0].clone().tab_stop(true))
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .min_h(px(26.0))
                .px(px(4.0))
                .rounded(radius::SM)
                .cursor_pointer()
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(div().border_b_1().border_color(color::ACCENT).child(line(
                    self.words.open_roles.clone(),
                    text::BTN,
                    root_line_height(text::BTN),
                    color::ACCENT,
                )))
                .child(
                    Icon::new(IconName::ArrowUpRight)
                        .size(ICON)
                        .color(color::ACCENT),
                )
                .on_click(move |_, window, app| {
                    if let Some(on_roles) = &on_roles {
                        on_roles(window, app);
                    }
                })
                .into_any_element()
        } else {
            let pairs: Vec<(&str, &str)> = choices.iter().map(|(v, l)| (*v, l.as_ref())).collect();
            let mut control = Segmented::new(control_id.clone(), &pairs, shown)
                .label(row.name.clone())
                .description(row.locked.clone().unwrap_or_else(|| row.hint.clone()))
                .disabled(self.disabled)
                .locked(row.locked.is_some())
                .only(row.only)
                .focus_handles(handles.clone());
            for (value, label) in &choices {
                control = control.said(*value, format!("{label}, {}", row.label));
            }
            if let Some(handler) = self.on_change.clone() {
                let id = row.id.clone();
                control = control.on_change(move |value, window, app| {
                    if value != shown {
                        handler(&id, value, window, app);
                    }
                });
            }
            control.into_any_element()
        };
        let stop = choices
            .iter()
            .position(|(value, _)| *value == "inherit")
            .filter(|_| row.rule != GridRule::SetInRoles)
            .unwrap_or(0);
        let back = handles[stop].clone();
        let on_change = self.on_change.clone().filter(|_| !self.disabled);
        let row_id = row.id.clone();
        let flag = row.stale.map(|stale| {
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(layout::ROW_GAP)
                .mt(px(2.0))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .size(ICON)
                        .color(color::WARN),
                )
                .child(
                    div()
                        .id((ElementId::from(control_id.clone()), "stale"))
                        .a11y(Role::Paragraph, stale.text.clone())
                        .child(line(stale.text, text::XS, HINT_LINE, color::WARN)),
                )
                .children(stale.clear.map(|name| {
                    div()
                        .id((ElementId::from(control_id.clone()), "clear"))
                        .a11y(Role::Button, name)
                        .tab_index(0)
                        .flex()
                        .items_center()
                        .min_h(px(24.0))
                        .px(px(8.0))
                        .rounded(radius::SM)
                        .border_1()
                        .border_color(color::HAIRLINE_2)
                        .cursor_pointer()
                        .hover(|s| s.bg(color::HOVER))
                        .focus_visible(|s| s.shadow(focus_ring()))
                        .child(line(
                            self.words.clear.clone(),
                            text::XS,
                            HINT_LINE,
                            color::FG_STRONG,
                        ))
                        .on_click(move |_, window, app| {
                            if let Some(on_change) = &on_change {
                                on_change(&row_id, "inherit", window, app);
                                back.focus(window, app);
                            }
                        })
                }))
        });
        let locked = row.locked.is_some();
        let hint = format!("perm-hint-{}", row.id);
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .py(layout::ROW_GAP)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(layout::INVITE_GAP)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(layout::ROW_GAP)
                            .min_w_0()
                            .child(line(
                                row.label,
                                text::SM,
                                root_line_height(text::SM),
                                color::FG,
                            ))
                            .children(tag.map(|tag| {
                                SettingsTag::new(
                                    (ElementId::from(control_id.clone()), "tag"),
                                    tag,
                                    TagTone::Neutral,
                                )
                            })),
                    )
                    .child(control),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.0))
                    .debug_selector(move || hint.clone())
                    .when(locked, |d| {
                        d.child(
                            div()
                                .flex_none()
                                .mt(px(2.0))
                                .child(Icon::new(IconName::Lock).size(ICON).color(color::FG_2)),
                        )
                    })
                    .child(div().flex_1().min_w_0().child(flow_paragraph(
                        row.locked.unwrap_or(row.hint),
                        text::XS,
                        HINT_LINE,
                        color::FG_2,
                    ))),
            )
            .children(flag)
            .into_any_element()
    }
}

impl RenderOnce for PermissionGrid {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut column = div().flex().flex_col().id(self.id.clone());
        for (i, group) in std::mem::take(&mut self.groups).into_iter().enumerate() {
            let top = if i == 0 { px(6.0) } else { layout::HEADING_TOP };
            column = column.child(
                div()
                    .pt(top)
                    .pb(layout::ROW_GAP)
                    .child(self.heading(&group)),
            );
            if group.fold.as_ref().is_some_and(|f| !f.open) {
                continue;
            }
            for row in group.rows {
                column = column.child(self.row(row, window, cx));
            }
        }
        column
    }
}
