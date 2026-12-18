//! `AccessPicker`: a channel's access drawn as rows of chips. The first row is the fixed chip (muted, never removable), the
//! chips of whoever was added, and the Add field. A second row, the exceptions, starts on its own line with its label
//! and ends in its own Add field, which has its own visible label (it takes access away). It shows only when it has
//! chips, or once its "Add exception" button (a quiet control under the first row while the row is hidden) opened it,
//! with the focus on its Add.
//!
//! The component takes plain view types ([`PickerChip`], [`PickerOption`]): `dilla-desktop-ui` does not depend on
//! `dilla-client`, and the screen turns its access model into them.
//!
//! - Tab walks the chips (each a button named by its `name`, described by its `detail`); Backspace or Delete on a removable
//!   chip removes it; the fixed chip never answers them.
//! - Hovering a chip, or focusing it with the keyboard, shows its `hover` lines (who is behind it) in a tooltip; Escape
//!   dismisses a shown tooltip.
//! - Add is a combo box on the model of `select.rs` (the same role, expanded state, listbox and option rows, the same Up and
//!   Down, Enter, Escape and Tab): Enter opens it, typing filters the options by substring (roles before people), Enter
//!   chooses, Escape closes it and the focus stays on Add.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, ElementId, FocusHandle, InteractiveElement,
    IntoElement, ParentElement, Render, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, Window, deferred, div, px,
};

use super::reactions::bar::{FocusTipState, track_focus_tip};
use super::tooltip::{Placement, SHOW_DELAY, tip_layer};
use crate::a11y::{Accessible, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::{self, LedgeKind, LedgeShape};
use crate::metrics::{focus_ring, shadow_1, shadow_menu};
use crate::roving::{focus_handles, menu_next};
use crate::text::{line, root_line_height};
use crate::tokens::{color, radius, text};

/// A chip's height, and the gap between chips and between rows.
pub const CHIP_HEIGHT: f32 = 24.0;
pub const CHIP_GAP: f32 = 8.0;

type OnRemove = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnAdd = Rc<dyn Fn(&SharedString, bool, &mut Window, &mut App)>;

/// One chip: a role, a person, or the fixed one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerChip {
    /// What `on_remove` is given.
    pub key: SharedString,
    pub label: SharedString,
    /// The accessible description (the member count).
    pub detail: SharedString,
    /// The accessible name (says it can be removed, or that it is always there).
    pub name: SharedString,
    pub removable: bool,
    /// The people behind the chip, one per line of its tooltip.
    pub hover: Vec<SharedString>,
}

/// One entry of Add's list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerOption {
    pub key: SharedString,
    pub label: SharedString,
    pub person: bool,
}

/// The options that match `query` (a substring, any case), roles before people and each group in the order given.
pub fn matching(options: &[PickerOption], query: &str) -> Vec<PickerOption> {
    let query = query.to_lowercase();
    let mut hits: Vec<PickerOption> = options
        .iter()
        .filter(|o| o.label.to_lowercase().contains(&query))
        .cloned()
        .collect();
    hits.sort_by_key(|o| o.person);
    hits
}

/// The tooltip of a chip: who is behind it, a line each.
struct MembersTip {
    key: SharedString,
    names: Vec<SharedString>,
}

impl Render for MembersTip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let key = self.key.clone();
        let mut root = div()
            .flex()
            .flex_col()
            .max_w(px(320.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::LINE_STRONG)
            .rounded(radius::MD)
            .shadow(shadow_1())
            .debug_selector(move || format!("access-tip-{key}"));
        for name in &self.names {
            root = root.child(line(name.clone(), text::XS, 16.0, color::FG));
        }
        root
    }
}

fn members_tip(key: &SharedString, names: &[SharedString], cx: &mut App) -> AnyView {
    let (key, names) = (key.clone(), names.to_vec());
    cx.new(|_| MembersTip { key, names }).into()
}

#[derive(IntoElement)]
pub struct AccessPicker {
    id: ElementId,
    title: SharedString,
    fixed: PickerChip,
    access: Vec<PickerChip>,
    except: Option<Vec<PickerChip>>,
    options: Vec<PickerOption>,
    add_label: SharedString,
    except_label: SharedString,
    limit_label: SharedString,
    except_add_label: SharedString,
    open_except_label: SharedString,
    on_remove: Option<OnRemove>,
    on_add: Option<OnAdd>,
}

impl AccessPicker {
    pub fn new(id: impl Into<ElementId>, title: SharedString, fixed: PickerChip) -> Self {
        Self {
            id: id.into(),
            title,
            fixed,
            access: Vec::new(),
            except: None,
            options: Vec::new(),
            add_label: SharedString::default(),
            except_label: SharedString::default(),
            limit_label: SharedString::default(),
            except_add_label: SharedString::default(),
            open_except_label: SharedString::default(),
            on_remove: None,
            on_add: None,
        }
    }

    pub fn access(mut self, chips: Vec<PickerChip>) -> Self {
        self.access = chips;
        self
    }

    /// The exceptions row; `None` leaves it out, with its "Add exception". An empty row stays hidden behind "Add
    /// exception" until that is used.
    pub fn except(mut self, chips: Option<Vec<PickerChip>>) -> Self {
        self.except = chips;
        self
    }

    /// What Add offers, the name of Add, and the label of the Except row.
    pub fn options(
        mut self,
        options: Vec<PickerOption>,
        add_label: SharedString,
        except_label: SharedString,
    ) -> Self {
        self.options = options;
        self.add_label = add_label;
        self.except_label = except_label;
        self
    }

    /// What a screen reader hears, once, when the search is full ([`QUERY_MAX`] characters) and more is typed.
    pub fn limit_label(mut self, label: SharedString) -> Self {
        self.limit_label = label;
        self
    }

    /// The Except row's Add (the text it shows, and its name) and the button that opens an empty Except row.
    pub fn except_add(mut self, add_label: SharedString, open_label: SharedString) -> Self {
        self.except_add_label = add_label;
        self.open_except_label = open_label;
        self
    }

    pub fn on_remove(mut self, f: impl Fn(&SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_remove = Some(Rc::new(f));
        self
    }

    pub fn on_add(
        mut self,
        f: impl Fn(&SharedString, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_add = Some(Rc::new(f));
        self
    }
}

/// What Add remembers while its search is open.
struct AddMemory {
    field: FocusHandle,
    open: bool,
    query: String,
    /// The input method's composition, not yet committed.
    marked: Option<String>,
    cursor: usize,
    /// The search was full and more was typed, and that was announced; cleared when the query shrinks.
    capped: bool,
    /// What is announced when the search is full.
    limit_label: SharedString,
}

impl AddMemory {
    /// Types `text` into the search: a line break is one space, other control characters are dropped. Returns whether
    /// this edit newly hit [`QUERY_MAX`] (to announce).
    fn commit(&mut self, text: &str) -> bool {
        self.query.push_str(&one_line(text));
        self.settle()
    }

    /// Replaces the committed text in the UTF-16 `range` with `text` (the macOS accent menu, a reconversion).
    fn replace(&mut self, range: std::ops::Range<usize>, text: &str) -> bool {
        let byte = |units: usize| {
            let mut seen = 0;
            for (i, c) in self.query.char_indices() {
                if seen >= units {
                    return i;
                }
                seen += c.len_utf16();
            }
            self.query.len()
        };
        let (start, end) = (byte(range.start), byte(range.end));
        self.query
            .replace_range(start..end.max(start), &one_line(text));
        self.settle()
    }

    /// After a commit: no composition, the search open on its first hit, the query within [`QUERY_MAX`].
    fn settle(&mut self) -> bool {
        let over = self.query.char_indices().nth(QUERY_MAX).map(|(i, _)| i);
        if let Some(i) = over {
            self.query.truncate(i);
        }
        self.marked = None;
        self.open = true;
        self.cursor = 0;
        self.note_cap(over.is_some())
    }

    /// Whether an edit that `exceeded` [`QUERY_MAX`] is the first since the search was last below it.
    fn note_cap(&mut self, exceeded: bool) -> bool {
        if exceeded {
            !std::mem::replace(&mut self.capped, true)
        } else {
            if self.shown().chars().count() < QUERY_MAX {
                self.capped = false;
            }
            false
        }
    }

    /// Reads the limit out when `hit`.
    fn announce_cap(&self, hit: bool, window: &mut Window, cx: &mut App) {
        if hit {
            crate::a11y::announce(self.limit_label.clone(), window, cx);
        }
    }

    /// Shows `text` as the composition in progress (empty clears it), cut so the query and the
    /// composition together stay within [`QUERY_MAX`].
    fn compose(&mut self, text: &str) -> bool {
        let room = QUERY_MAX.saturating_sub(self.query.chars().count());
        let kept: String = text.chars().take(room).collect();
        let exceeded = kept.chars().count() < text.chars().count();
        self.marked = (!kept.is_empty()).then_some(kept);
        self.note_cap(exceeded)
    }

    /// What the field shows: the query, then the composition.
    fn shown(&self) -> String {
        format!("{}{}", self.query, self.marked.as_deref().unwrap_or(""))
    }
}

/// The longest search, in characters: far beyond any member or role name.
const QUERY_MAX: usize = 100;

/// `text` as one line: each line break is a space, other control characters are dropped.
fn one_line(text: &str) -> String {
    text.replace("\r\n", " ")
        .replace(['\n', '\r'], " ")
        .chars()
        .filter(|c| !c.is_control())
        .collect()
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

impl gpui::EntityInputHandler for AddMemory {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<u16> = self.shown().encode_utf16().collect();
        let end = range.end.min(units.len());
        let start = range.start.min(end);
        *adjusted_range = Some(start..end);
        Some(String::from_utf16_lossy(&units[start..end]))
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        let end = utf16_len(&self.shown());
        Some(gpui::UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        let marked = self.marked.as_deref()?;
        let start = utf16_len(&self.query);
        Some(start..start + utf16_len(marked))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hit = match range {
            Some(r) if r.end <= utf16_len(&self.query) => self.replace(r, text),
            _ => self.commit(text),
        };
        self.announce_cap(hit, window, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _range: Option<std::ops::Range<usize>>,
        new_text: &str,
        _new_selected_range: Option<std::ops::Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hit = self.compose(new_text);
        self.announce_cap(hit, window, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        element_bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

/// The gap between the combo and its open list (`top_full` and `pt(2.0)`): the only room above the list.
const POPUP_GAP: f32 = 2.0;

impl RenderOnce for AccessPicker {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let except_chips = self.except.clone().unwrap_or_default();
        let total = 1 + self.access.len() + except_chips.len();
        let handles = focus_handles((self.id.clone(), "chips"), total, window, cx);
        // The handle's own flag is what the tab order reads: every chip is a tab stop.
        for h in &handles {
            let _ = h.clone().tab_stop(true);
        }

        // Nothing to add (an AFK channel is `Everyone, always`; no handler; no options): no Add at all.
        let can_add = self.on_add.is_some() && !self.options.is_empty();
        let opened = window.use_keyed_state((self.id.clone(), "except-open"), cx, |_, _| false);
        let show_row = !except_chips.is_empty() || (can_add && *opened.read(cx));

        // WCAG 2.4.3: where the focus goes when a chip is removed. A chip with another after it in its row needs nothing:
        // the handles are by position, so the next chip takes its handle. The last chip of a row hands the focus to that
        // row's Add (or, with no Add, to the chip before it); the last exception of a row shown only for its chips hands
        // it to "Add exception", which takes the row's place.
        let access_add = can_add.then(|| self.add_memory(false, window, cx).read(cx).field.clone());
        let except_add = can_add.then(|| self.add_memory(true, window, cx).read(cx).field.clone());
        let add_exception = can_add.then(|| self.add_exception_handle(window, cx));
        let base = 1 + self.access.len();
        let after_access = access_add
            .clone()
            .or_else(|| Some(handles[base - 1].clone()));
        let after_except = if except_chips.len() > 1 || *opened.read(cx) {
            except_add.or_else(|| Some(handles[base + except_chips.len() - 1].clone()))
        } else {
            add_exception.or_else(|| Some(handles[base - 1].clone()))
        };
        let after = |i: usize, len: usize, last: &Option<FocusHandle>| {
            if i + 1 == len { last.clone() } else { None }
        };

        let mut access_row = row();
        access_row = access_row.child(self.chip(&self.fixed, &handles[0], None, window, cx));
        for (i, chip) in self.access.iter().enumerate() {
            let next = after(i, self.access.len(), &after_access);
            access_row = access_row.child(self.chip(chip, &handles[1 + i], next, window, cx));
        }
        if can_add {
            access_row = access_row.child(self.add(false, window, cx));
        }

        let mut root = div()
            .id(self.id.clone())
            .a11y(Role::List, self.title.clone())
            .flex()
            .flex_col()
            .gap(px(CHIP_GAP))
            .child(access_row);
        if self.except.is_some() && !show_row && can_add {
            root = root.child(self.open_except(&opened, window, cx));
        }
        if self.except.is_some() && show_row {
            let mut except_row = row()
                .debug_selector(|| "access-except-row".to_owned())
                .child(div().flex_none().child(line(
                    self.except_label.clone(),
                    text::XS,
                    root_line_height(text::XS),
                    color::FG_3,
                )));
            for (i, chip) in except_chips.iter().enumerate() {
                let next = after(i, except_chips.len(), &after_except);
                except_row =
                    except_row.child(self.chip(chip, &handles[base + i], next, window, cx));
            }
            if can_add {
                except_row = except_row.child(self.add(true, window, cx));
            }
            root = root.child(except_row);
        }
        root
    }
}

fn row() -> gpui::Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(CHIP_GAP))
        .w_full()
}

impl AccessPicker {
    /// A chip; `after_remove` is where the focus goes once it is removed (`None`: it stays on the chip's handle, which the
    /// next chip of the row takes).
    fn chip(
        &self,
        chip: &PickerChip,
        handle: &FocusHandle,
        after_remove: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let removable = chip.removable;
        let on_remove: Option<OnRemove> = match (self.on_remove.clone(), after_remove) {
            (Some(f), Some(next)) => Some(Rc::new(move |key, window, cx| {
                f(key, window, cx);
                next.focus(window, cx);
            })),
            (f, None) => f,
            (None, Some(_)) => None,
        };
        let (fg, bg, edge) = if removable {
            (color::FG, color::SURFACE_2, color::HAIRLINE_2)
        } else {
            (color::FG_3, color::SURFACE, color::HAIRLINE_2)
        };
        let remove =
            |on: &Option<OnRemove>, key: &SharedString, window: &mut Window, cx: &mut App| {
                if let Some(f) = on {
                    f(key, window, cx);
                }
            };
        let tip = window.use_keyed_state(
            (self.id.clone(), format!("tip-{}", chip.key)),
            cx,
            |_, _| FocusTipState::default(),
        );
        let focused = handle.is_focused(window);
        let shown = !chip.hover.is_empty() && track_focus_tip(&tip, focused, window, cx);

        let key = chip.key.clone();
        let (key_down, key_tip) = (chip.key.clone(), tip.clone());
        let on_remove_key = on_remove.clone();
        let mut el = div()
            .id((self.id.clone(), format!("chip-{}", chip.key)))
            .a11y(Role::Button, chip.name.clone())
            .aria_description(chip.detail.clone())
            .track_focus(handle)
            .tab_stop(true)
            .debug_selector({
                let key = chip.key.clone();
                move || format!("access-chip-{key}")
            })
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.0))
            .h(px(CHIP_HEIGHT))
            .px(px(8.0))
            .bg(bg)
            .border_1()
            .border_color(edge)
            .rounded(radius::ROW)
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(line(
                chip.label.clone(),
                text::SM,
                root_line_height(text::SM),
                fg,
            ))
            .when(removable, |c| {
                let on_remove = on_remove.clone();
                c.child(
                    div()
                        .id((self.id.clone(), format!("remove-{}", chip.key)))
                        .flex_none()
                        .cursor_pointer()
                        .child(Icon::new(IconName::X).size(px(12.0)).color(color::FG_3))
                        .on_click(move |_, window, cx| remove(&on_remove, &key, window, cx)),
                )
            })
            .on_key_down(move |event, window, cx| {
                let k = event.keystroke.key.as_str();
                if k == "escape" && key_tip.read(cx).shown {
                    key_tip.update(cx, |st, cx| {
                        st.shown = false;
                        cx.notify();
                    });
                    cx.stop_propagation();
                } else if removable && matches!(k, "backspace" | "delete") {
                    cx.stop_propagation();
                    if let Some(f) = &on_remove_key {
                        f(&key_down, window, cx);
                    }
                }
            });
        if removable {
            let (key, on_remove) = (chip.key.clone(), on_remove.clone());
            el = el.a11y_activate(move |window, cx| {
                if let Some(f) = &on_remove {
                    f(&key, window, cx);
                }
            });
        }
        if !chip.hover.is_empty() {
            let (key, names) = (chip.key.clone(), chip.hover.clone());
            el = el
                .tooltip(move |_, cx| members_tip(&key, &names, cx))
                .tooltip_show_delay(SHOW_DELAY);
        }
        if shown {
            div()
                .relative()
                .flex_none()
                .child(el)
                .child(tip_layer(
                    members_tip(&chip.key, &chip.hover, cx),
                    Placement::Top,
                ))
                .into_any_element()
        } else {
            el.into_any_element()
        }
    }

    /// The focus handle of "Add exception", made on first use (also before the button is drawn: removing the last exception
    /// focuses it).
    fn add_exception_handle(&self, window: &mut Window, cx: &mut App) -> FocusHandle {
        window
            .use_keyed_state((self.id.clone(), "add-exception"), cx, |_, cx| {
                cx.focus_handle().tab_stop(true)
            })
            .read(cx)
            .clone()
    }

    /// "Add exception": a quiet text button that shows the Except row and puts the focus on its Add.
    fn open_except(
        &self,
        opened: &gpui::Entity<bool>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let field = self.add_memory(true, window, cx).read(cx).field.clone();
        let open = {
            let opened = opened.clone();
            move |window: &mut Window, cx: &mut App| {
                opened.update(cx, |o, cx| {
                    *o = true;
                    cx.notify();
                });
                field.focus(window, cx);
            }
        };
        let (click, key) = (open.clone(), open.clone());
        let handle = self.add_exception_handle(window, cx);
        div()
            .id((self.id.clone(), "add-exception"))
            .a11y(Role::Button, self.open_except_label.clone())
            .a11y_activate(move |window, cx| open(window, cx))
            .track_focus(&handle)
            .tab_stop(true)
            .debug_selector(|| "access-add-exception".to_owned())
            .flex()
            .flex_none()
            .self_start()
            .items_center()
            .gap(px(4.0))
            .h(px(CHIP_HEIGHT))
            .px(px(4.0))
            .rounded(radius::ROW)
            .cursor_pointer()
            .hover(|s| s.bg(color::SURFACE_HI))
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(Icon::new(IconName::Plus).size(px(12.0)).color(color::FG_3))
            .child(line(
                self.open_except_label.clone(),
                text::XS,
                root_line_height(text::XS),
                color::FG_3,
            ))
            .on_click(move |event, window, cx| {
                // The keyboard is `on_key_down`'s.
                if !event.is_keyboard() {
                    click(window, cx);
                }
            })
            .on_key_down(move |event, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    key(window, cx);
                }
            })
            .into_any_element()
    }

    /// What a row's Add remembers, made on first use.
    fn add_memory(
        &self,
        except: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> gpui::Entity<AddMemory> {
        let slot = if except { "except" } else { "access" };
        window.use_keyed_state((self.id.clone(), format!("add-{slot}")), cx, |_, cx| {
            AddMemory {
                field: cx.focus_handle().tab_stop(true),
                open: false,
                query: String::new(),
                marked: None,
                cursor: 0,
                capped: false,
                limit_label: self.limit_label.clone(),
            }
        })
    }

    /// The Add field of a row, a combo box on `select.rs`'s model with a search in it. Each row's Add shows its own label
    /// and is named by it: the Except row's takes access away.
    fn add(&self, except: bool, window: &mut Window, cx: &mut App) -> AnyElement {
        let name: SharedString = if except {
            self.except_add_label.clone()
        } else {
            self.add_label.clone()
        };
        let slot = if except { "except" } else { "access" };
        let memory = self.add_memory(except, window, cx);
        let (field, open, query, marked, cursor) = memory.read_with(cx, |m, _| {
            (
                m.field.clone(),
                m.open,
                m.query.clone(),
                m.marked.clone().unwrap_or_default(),
                m.cursor,
            )
        });
        let hits = matching(&self.options, &query);
        let count = hits.len();

        let set = {
            let memory = memory.clone();
            move |open: bool, query: String, cursor: usize, cx: &mut App| {
                memory.update(cx, |m, cx| {
                    m.open = open;
                    m.query = query;
                    m.cursor = cursor;
                    // Below the cap again (a backspace, a cleared search): the next overflow is announced.
                    m.capped = m.capped && m.query.chars().count() >= QUERY_MAX;
                    cx.notify();
                });
            }
        };
        let pick = {
            let (set, field, hits, on_add) = (
                set.clone(),
                field.clone(),
                hits.clone(),
                self.on_add.clone(),
            );
            move |index: usize, window: &mut Window, cx: &mut App| {
                // Enter with no match leaves the search open.
                let Some(o) = hits.get(index) else { return };
                set(false, String::new(), 0, cx);
                field.focus(window, cx);
                if let Some(f) = &on_add {
                    f(&o.key, except, window, cx);
                }
            }
        };

        let key_memory = memory.clone();
        let composing = !marked.is_empty();
        let (click_set, key_set, key_pick, key_field, query_key) = (
            set.clone(),
            set.clone(),
            pick.clone(),
            field.clone(),
            query.clone(),
        );
        let edge = if open {
            color::ACCENT
        } else {
            color::CONTROL_EDGE_FIELD
        };
        let typing = open && !(query.is_empty() && marked.is_empty());
        let shown_text: AnyElement = if typing {
            let size = text::SM;
            let height = root_line_height(size);
            div()
                .flex()
                .child(line(query.clone(), size, height, color::FG))
                .when(!marked.is_empty(), |d| {
                    d.child(div().border_b_1().border_color(color::FG).child(line(
                        marked.clone(),
                        size,
                        height,
                        color::FG,
                    )))
                })
                .into_any_element()
        } else {
            line(
                name.clone(),
                text::SM,
                root_line_height(text::SM),
                color::FG_3,
            )
            .into_any_element()
        };
        let mut combo = div()
            .id((self.id.clone(), format!("add-{slot}")))
            .a11y(Role::ComboBox, name.clone())
            .aria_placeholder(name.clone())
            .aria_value(query.clone())
            .aria_expanded(open)
            .track_focus(&field)
            .tab_stop(true)
            .debug_selector(move || format!("access-add-{slot}"))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(CHIP_HEIGHT))
            .px(px(8.0))
            .when(open, |c| c.min_w(px(160.0)))
            .border_1()
            .border_dashed()
            .border_color(edge)
            .rounded(radius::ROW)
            .cursor_pointer()
            .hover(|s| s.border_color(color::ACCENT))
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(Icon::new(IconName::Plus).size(px(12.0)).color(color::FG_3))
            .child(shown_text)
            .on_click(move |event, _, cx| {
                // The keyboard is `on_key_down`'s: a key-up must not undo what its key-down did.
                if !event.is_keyboard() {
                    click_set(!open, String::new(), 0, cx);
                }
            })
            .on_key_down(move |event, window, cx| {
                let key = event.keystroke.key.as_str();
                if !open {
                    if matches!(key, "enter" | "space" | "down" | "up") {
                        cx.stop_propagation();
                        key_set(true, String::new(), 0, cx);
                    }
                    return;
                }
                match key {
                    "escape" => {
                        cx.stop_propagation();
                        key_set(false, String::new(), 0, cx);
                        key_field.focus(window, cx);
                    }
                    "tab" => key_set(false, String::new(), 0, cx),
                    "enter" => {
                        cx.stop_propagation();
                        key_pick(cursor, window, cx);
                    }
                    "backspace" => {
                        cx.stop_propagation();
                        // A composition in progress is the input method's to edit.
                        if !composing {
                            let mut q = query_key.clone();
                            q.pop();
                            key_set(true, q, 0, cx);
                        }
                    }
                    "up" | "down" | "home" | "end" => {
                        if let Some(next) = menu_next(key, Some(cursor), count) {
                            cx.stop_propagation();
                            key_set(true, query_key.clone(), next, cx);
                        }
                    }
                    // Everything else (a character, Space, AltGr, an IME commit) reaches the input handler.
                    "v" if event.keystroke.modifiers.secondary(cx)
                        && !event.keystroke.modifiers.alt =>
                    {
                        cx.stop_propagation();
                        if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                            key_memory.update(cx, |m, cx| {
                                let hit = m.commit(&text);
                                m.announce_cap(hit, window, cx);
                                cx.notify();
                            });
                        }
                    }
                    _ => {}
                }
            });
        if !open {
            return combo.into_any_element();
        }
        // The field takes text from the platform (paste, IME, AltGr) only while it is open.
        let input_memory = memory.clone();
        let input_field = field.clone();
        combo = combo.child(
            gpui::canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, cx| {
                    window.handle_input(
                        &input_field,
                        gpui::ElementInputHandler::new(bounds, input_memory),
                        cx,
                    );
                },
            )
            .absolute()
            .size_full(),
        );

        let down_out = set.clone();
        let mut list = div()
            .id((self.id.clone(), format!("list-{slot}")))
            .a11y(Role::ListBox, name.clone())
            .flex()
            .flex_col()
            .w(px(220.0))
            .p(px(4.0))
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::LINE_STRONG)
            .rounded(radius::MENU)
            .shadow(shadow_menu())
            .occlude()
            .on_mouse_down_out(move |_, _, cx| down_out(false, String::new(), 0, cx));
        for (i, option) in hits.iter().enumerate() {
            let pick = pick.clone();
            list = list.child(
                div()
                    .id((self.id.clone(), format!("option-{slot}-{}", option.key)))
                    .a11y(Role::ListBoxOption, option.label.clone())
                    .aria_selected(i == cursor)
                    .aria_position_in_set(i + 1)
                    .aria_size_of_set(count)
                    .flex()
                    .items_center()
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(radius::ROW)
                    .cursor_pointer()
                    .when(i == cursor, |o| o.bg(color::SURFACE_HI))
                    .hover(|s| s.bg(color::SURFACE_HI))
                    .child(line(
                        option.label.clone(),
                        text::SM,
                        root_line_height(text::SM),
                        if option.person {
                            color::FG
                        } else {
                            color::ACCENT
                        },
                    ))
                    .on_click(move |_, window, cx| pick(i, window, cx)),
            );
        }
        let list = list
            .child(ledge::ledge(
                LedgeKind::Popover,
                LedgeShape::Rounded(radius::MENU),
                px(POPUP_GAP),
                super::POPOVER_PRIORITY,
            ))
            .child(ledge::occluder(super::POPOVER_PRIORITY));
        combo = combo.child(
            deferred(
                div()
                    .absolute()
                    .top_full()
                    .left(px(-1.0))
                    .pt(px(2.0))
                    .child(list),
            )
            .with_priority(super::POPOVER_PRIORITY),
        );
        div().relative().flex_none().child(combo).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(label: &str, person: bool) -> PickerOption {
        PickerOption {
            key: label.to_owned().into(),
            label: label.to_owned().into(),
            person,
        }
    }

    #[test]
    fn search_matches_a_substring_and_puts_roles_first() {
        let all = [
            option("Ana", true),
            option("Staff", false),
            option("Hana", true),
            option("Moderators", false),
        ];
        let labels = |q: &str| -> Vec<String> {
            matching(&all, q)
                .iter()
                .map(|o| o.label.to_string())
                .collect()
        };
        assert_eq!(labels(""), ["Staff", "Moderators", "Ana", "Hana"]);
        assert_eq!(labels("an"), ["Ana", "Hana"]);
        assert_eq!(labels("MOD"), ["Moderators"]);
        assert!(labels("zzz").is_empty());
    }

    #[gpui::test]
    fn commit_and_compose_build_the_query(cx: &mut gpui::TestAppContext) {
        let m = cx.new(|cx| AddMemory {
            field: cx.focus_handle(),
            open: false,
            query: String::new(),
            marked: None,
            cursor: 0,
            capped: false,
            limit_label: "Search is limited".into(),
        });
        m.update(cx, |m, _| {
            m.compose("に");
            assert_eq!(m.shown(), "に");
            assert_eq!(m.query, "");
            m.commit("日本");
            assert_eq!(m.query, "日本");
            assert_eq!(m.marked, None);
            m.commit("mo\r\nds\n");
            assert_eq!(m.query, "日本mo ds ");
        });
    }

    /// A window's root, for the tests of the memory's input handler.
    struct Host;

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn the_query_is_capped_and_replace_counts_utf16(cx: &mut gpui::TestAppContext) {
        let (_host, cx) = cx.add_window_view(|_, _| Host);
        let m = cx.new(|cx| AddMemory {
            field: cx.focus_handle(),
            open: false,
            query: String::new(),
            marked: None,
            cursor: 0,
            capped: false,
            limit_label: "Search is limited".into(),
        });
        m.update(cx, |m, _| {
            m.commit(&"é".repeat(10_000));
            assert_eq!(m.query.chars().count(), QUERY_MAX);
            m.query = "😀ab".into();
            // The emoji is two UTF-16 units: 2..3 is the "a".
            m.replace(2..3, "X");
            assert_eq!(m.query, "😀Xb");
        });
    }

    #[gpui::test]
    fn composition_is_capped_with_the_query(cx: &mut gpui::TestAppContext) {
        let (_host, cx) = cx.add_window_view(|_, _| Host);
        let m = cx.new(|cx| AddMemory {
            field: cx.focus_handle(),
            open: true,
            query: "a".repeat(95),
            marked: None,
            cursor: 0,
            capped: false,
            limit_label: "Search is limited".into(),
        });
        m.update(cx, |m, _| {
            m.compose(&"あ".repeat(10));
            assert_eq!(m.shown().chars().count(), QUERY_MAX);
            assert_eq!(m.marked.as_deref(), Some("あああああ"));
            m.commit("あああああ");
            assert_eq!(m.query.chars().count(), QUERY_MAX);
            m.compose("x");
            assert_eq!(m.marked, None);
        });
    }

    #[gpui::test]
    fn compose_marks_and_unmark_clears(cx: &mut gpui::TestAppContext) {
        use gpui::EntityInputHandler as _;
        let (_host, cx) = cx.add_window_view(|_, _| Host);
        let m = cx.new(|cx| AddMemory {
            field: cx.focus_handle(),
            open: true,
            query: "😀a".into(),
            marked: None,
            cursor: 0,
            capped: false,
            limit_label: "Search is limited".into(),
        });
        m.update_in(cx, |m, window, cx| {
            m.replace_and_mark_text_in_range(None, "に", None, window, cx);
            assert_eq!(m.marked_text_range(window, cx), Some(3..4));
            assert_eq!(m.query, "😀a", "the committed query is untouched");
            let mut adjusted = None;
            assert_eq!(
                m.text_for_range(2..4, &mut adjusted, window, cx).as_deref(),
                Some("aに")
            );
            m.unmark_text(window, cx);
            assert_eq!(m.marked_text_range(window, cx), None);
            // A replace over committed text takes the range; an offset past it appends.
            m.replace_text_in_range(Some(2..3), "b", window, cx);
            m.replace_text_in_range(Some(9..9), "c", window, cx);
            assert_eq!(m.query, "😀bc");
        });
    }

    fn full_memory(cx: &mut gpui::VisualTestContext, query: String) -> gpui::Entity<AddMemory> {
        cx.new(|cx| AddMemory {
            field: cx.focus_handle(),
            open: true,
            query,
            marked: None,
            cursor: 0,
            capped: false,
            limit_label: "Search is limited".into(),
        })
    }

    #[gpui::test]
    fn the_cap_is_announced_once_per_hit(cx: &mut gpui::TestAppContext) {
        use gpui::EntityInputHandler as _;
        let (_host, cx) = cx.add_window_view(|_, _| Host);
        let m = full_memory(cx, String::new());
        let seq = |cx: &mut gpui::VisualTestContext| {
            cx.update(|w, cx| crate::a11y::announcement_seq(w, cx))
        };
        let before = seq(cx);
        m.update_in(cx, |m, window, cx| {
            m.replace_text_in_range(None, &"a".repeat(150), window, cx)
        });
        assert_eq!(
            cx.update(|w, cx| crate::a11y::last_announcement(w, cx))
                .as_deref(),
            Some("Search is limited")
        );
        let first = seq(cx);
        assert_eq!(first, Some(before.unwrap_or(0) + 1));
        m.update_in(cx, |m, window, cx| {
            m.replace_text_in_range(None, "bbb", window, cx)
        });
        assert_eq!(seq(cx), first, "full already: no second announcement");
        // Five deleted (the backspace path assigns the query), ten typed.
        m.update(cx, |m, _| {
            m.query.truncate(95);
            m.capped = m.capped && m.query.chars().count() >= QUERY_MAX;
        });
        m.update_in(cx, |m, window, cx| {
            m.replace_text_in_range(None, &"c".repeat(10), window, cx)
        });
        assert_eq!(seq(cx), first.map(|n| n + 1));
    }

    #[gpui::test]
    fn composing_past_the_cap_announces(cx: &mut gpui::TestAppContext) {
        use gpui::EntityInputHandler as _;
        let (_host, cx) = cx.add_window_view(|_, _| Host);
        let m = full_memory(cx, "a".repeat(95));
        let seq = |cx: &mut gpui::VisualTestContext| {
            cx.update(|w, cx| crate::a11y::announcement_seq(w, cx))
        };
        let before = seq(cx);
        m.update_in(cx, |m, window, cx| {
            m.replace_and_mark_text_in_range(None, &"あ".repeat(10), None, window, cx)
        });
        let first = seq(cx);
        assert_eq!(first, Some(before.unwrap_or(0) + 1));
        assert_eq!(
            cx.update(|w, cx| crate::a11y::last_announcement(w, cx))
                .as_deref(),
            Some("Search is limited")
        );
        m.update_in(cx, |m, window, cx| {
            m.replace_and_mark_text_in_range(None, &"あ".repeat(12), None, window, cx)
        });
        assert_eq!(seq(cx), first, "the same composition grows: once");
    }
}
