//! Where the history that came back from the backup begins and ends in the log: a word on the day's divider when all of
//! the day did, one line where it changes inside a day or stops, and the one popover that both open. No row says it.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use dilla_client::state::{Provenance, TimelineItem};
use dilla_desktop_ui::a11y::{Accessible, Role, heading, paragraph};
use dilla_desktop_ui::components::commands::shadow_popover;
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::text::{flow_paragraph, line, mono_width, wrap};
use dilla_desktop_ui::tokens::{color, font, radius, text};
use dilla_desktop_ui::{Icon, IconName};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Bounds, Context, Div, Entity, FocusHandle, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Pixels, Stateful, StatefulInteractiveElement, Styled, Window, div,
    px,
};

use super::messages::css::len;
use super::messages::ui::MessageUi;
use super::shell::Clock;
use super::timeline::starts_day;
use super::{FocusNext, FocusPrevious};
use crate::strings::{t, tf};

/// The height of a line in the log.
pub const LINE: f32 = 32.0;
/// The height of a button that opens the popover.
const BUTTON: f32 = 24.0;
/// The close button's inset from the panel's top right corner.
const CLOSE_INSET: f32 = 8.0;
/// The rule that ends restored history: one hairline.
const RULE: f32 = 1.0;
const LINE_X: f32 = 8.0;
const LINE_GAP: f32 = 7.0;
const GLYPH: f32 = 12.0;

const WIDTH: f32 = 340.0;
const PAD: f32 = 14.0;
const GAP: f32 = 8.0;
/// What the popover keeps from the log's sides.
const EDGE: f32 = 16.0;
const TEXT: f32 = 17.0;

/// What is said of the history above a row, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    None,
    /// On the divider of its day: all of the day that the log holds was restored.
    Day,
    /// A line above the row, and above its divider: the row is the first after restored ones.
    UpTo,
    /// A line above the row, under its divider: it is the first of restored ones.
    From,
}

/// The mark of each row, and whether the log ends in restored history, which a line under the last row says. One for each
/// change: a day that says so on its divider has no other. The line that says messages were not shared is no message.
pub fn restored_marks(items: &[&TimelineItem], clock: Clock) -> (Vec<Mark>, bool) {
    marks_by(items, |before, item| starts_day(Some(before), item, clock))
}

/// A line of the thread pane.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PaneLine {
    /// What came back from the history backup, in the log's words.
    Restored(Mark),
    /// The replies under it were shared by this person.
    Shared(String),
    /// The replies over it were.
    SharedEnd(String),
}

/// The lines over each row of the thread pane, which has no days. What came back from the backup: one over the first row when
/// all did, else one for each change. What another member shared, by the name `by` gives: one where a run begins, and one
/// where it ends.
pub fn pane_lines(
    items: &[&TimelineItem],
    by: impl Fn(&TimelineItem) -> Option<String>,
) -> Vec<Vec<PaneLine>> {
    let marks = marks_by(items, |_, _| false).0;
    let mut before = None;
    let lines = items.iter().zip(marks).map(|(item, mark)| {
        let mut lines = Vec::new();
        if item.is_history_gap() {
            return lines;
        }
        // A run is one person's, not one name's.
        let now = by(item).map(|name| (item.shared_by(), name));
        let changed = now != before;
        let was = std::mem::replace(&mut before, now.clone());
        let named = |run: Option<(_, String)>| run.filter(|_| changed).map(|(_, name)| name);
        lines.extend(named(was).map(PaneLine::SharedEnd));
        lines.extend((mark != Mark::None).then_some(PaneLine::Restored(mark)));
        lines.extend(named(now).map(PaneLine::Shared));
        lines
    });
    lines.collect()
}

fn restored(item: &TimelineItem) -> bool {
    item.provenance == Provenance::Archive
}

/// Whether every message of `items` came back.
fn all_restored(items: &[&TimelineItem]) -> bool {
    items.iter().all(|i| i.is_history_gap() || restored(i))
}

fn marks_by(
    items: &[&TimelineItem],
    starts: impl Fn(&TimelineItem, &TimelineItem) -> bool,
) -> (Vec<Mark>, bool) {
    let mut marks = vec![Mark::None; items.len()];
    let mut before: Option<bool> = None;
    let mut from = 0;
    while from < items.len() {
        let next = (from + 1..items.len()).find(|&n| starts(items[n - 1], items[n]));
        let to = next.unwrap_or(items.len());
        let day = &items[from..to];
        let whole = all_restored(day) && day.iter().any(|i| restored(i));
        if whole {
            marks[from] = Mark::Day;
            before = Some(true);
        } else {
            for n in from..to {
                if items[n].is_history_gap() {
                    continue;
                }
                let now = restored(items[n]);
                marks[n] = match (before, now) {
                    (Some(true), false) => Mark::UpTo,
                    (Some(false), true) => Mark::From,
                    // The first the log holds: what is before it is not known here, and the line under it says "above".
                    _ => Mark::None,
                };
                before = Some(now);
            }
        }
        from = to;
    }
    (marks, before == Some(true))
}

/// Which button: the row it belongs to, and its mark. The line under the last row has no row.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Place {
    pub row: Option<String>,
    pub mark: Mark,
}

/// A place in the log: its bar goes from `top` to `bottom`, and `all` says that every message over it came back.
pub struct Placed {
    pub place: Place,
    pub top: f32,
    pub bottom: f32,
    all: bool,
}

impl Placed {
    /// The mark over row `n` of `items`, or the one under the last.
    pub fn new(items: &[&TimelineItem], n: usize, mark: Mark, (top, bottom): (f32, f32)) -> Self {
        Self {
            place: Place {
                row: items.get(n).map(|i| i.key.clone()),
                mark,
            },
            top,
            bottom,
            all: all_restored(&items[..n]),
        }
    }

    /// Whether all of its button is in the view.
    fn seen(&self, view: (f32, f32)) -> bool {
        let half = (self.bottom - self.top - BUTTON) / 2.0;
        self.top + half >= view.0 && self.bottom - half <= view.1
    }
}

/// The popover of a window's log, and the focus of the buttons that open it.
#[derive(Default)]
pub struct RestoredNote {
    open: Option<Place>,
    /// Whether it stands above its button, and how far it is moved so that its top shows; settled when it is first drawn:
    /// scrolling does not turn it over.
    side: Option<(bool, f32)>,
    /// The button that had the focus when the log was last drawn.
    had: Option<Place>,
    /// The button to scroll into the view.
    show: Option<Place>,
    /// The focus was in what went with the last conversation.
    lost: bool,
    buttons: HashMap<Place, FocusHandle>,
    close: Option<FocusHandle>,
    link: Option<FocusHandle>,
}

impl RestoredNote {
    /// Another conversation: nothing of it is there.
    pub fn clear(&mut self, window: &Window) {
        *self = Self {
            lost: self.focused(window).is_some() || self.within(window),
            ..Self::default()
        };
    }

    /// The log has the marks `placed`; what is of another goes. Whether the focus went with it.
    pub fn keep(&mut self, placed: &[Placed], window: &Window) -> bool {
        let stands = |place: &Place| placed.iter().any(|p| p.place == *place);
        let on = self.focused(window);
        let mut lost = std::mem::take(&mut self.lost) || on.as_ref().is_some_and(|p| !stands(p));
        if self.open.as_ref().is_some_and(|p| !stands(p)) {
            lost |= self.within(window);
            self.open = None;
        }
        self.buttons.retain(|p, _| stands(p));
        if on != self.had {
            self.show = on.clone().or(self.show.take());
            self.had = on;
        }
        lost
    }

    /// The mark to scroll to, once: the one that got the focus, or whose popover opened, while it is out of `view`.
    pub fn to_show<'a>(&mut self, placed: &'a [Placed], view: (f32, f32)) -> Option<&'a Placed> {
        let show = self.show.take()?;
        placed.iter().find(|p| p.place == show && !p.seen(view))
    }

    /// Whether the mark is drawn though it is far from the view: it has the focus, or its popover is open.
    pub fn holds(&self, place: &Place) -> bool {
        self.is_open(place) || self.had.as_ref() == Some(place)
    }

    fn focused(&self, window: &Window) -> Option<Place> {
        let mut buttons = self.buttons.iter();
        let (place, _) = buttons.find(|(_, h)| h.is_focused(window))?;
        Some(place.clone())
    }

    /// Whether the focus is in the popover.
    fn within(&self, window: &Window) -> bool {
        let stops = [&self.close, &self.link].into_iter().flatten();
        stops.into_iter().any(|h| h.is_focused(window))
    }

    pub fn is_open(&self, place: &Place) -> bool {
        self.open.as_ref() == Some(place)
    }

    fn button(&mut self, place: &Place, cx: &mut App) -> FocusHandle {
        let made = || cx.focus_handle();
        self.buttons
            .entry(place.clone())
            .or_insert_with(made)
            .clone()
    }

    fn inside(&mut self, cx: &mut App) -> (FocusHandle, FocusHandle) {
        let made = |cx: &mut App| cx.focus_handle().tab_stop(true);
        let close = self.close.get_or_insert_with(|| made(cx)).clone();
        (close, self.link.get_or_insert_with(|| made(cx)).clone())
    }

    fn toggle(&mut self, place: &Place, window: &mut Window, cx: &mut Context<MessageUi>) {
        if self.is_open(place) {
            return self.shut(window, cx);
        }
        (self.open, self.side) = (Some(place.clone()), None);
        self.show = self.open.clone();
        self.inside(cx).0.focus(window, cx);
        cx.notify();
    }

    /// Closed, with the focus on its button again.
    fn shut(&mut self, window: &mut Window, cx: &mut Context<MessageUi>) {
        if let Some(place) = self.open.take() {
            self.button(&place, cx).focus(window, cx);
            cx.notify();
        }
    }
}

/// Where the button of the open popover was drawn, so that a press on it closes the popover once.
type Drawn = Rc<Cell<Bounds<Pixels>>>;

/// `then` on the note of `ui`, which moves the focus.
fn with_note(
    ui: &Entity<MessageUi>,
    cx: &mut App,
    then: impl FnOnce(&mut RestoredNote, &mut Context<MessageUi>),
) {
    ui.update(cx, |ui, cx| {
        let mut note = std::mem::take(&mut ui.restored);
        then(&mut note, cx);
        ui.restored = note;
    });
}

/// One draw's buttons.
pub struct Buttons<'a> {
    pub ui: &'a Entity<MessageUi>,
    /// What of the log shows.
    view: (f32, f32),
    drawn: Drawn,
}

impl<'a> Buttons<'a> {
    pub fn new(ui: &'a Entity<MessageUi>, view: (f32, f32)) -> Self {
        Self {
            ui,
            view,
            drawn: Rc::default(),
        }
    }

    /// The button of a mark: a stop of the Tab key while it is in the view.
    fn button(&self, placed: &Placed, name: String, cx: &mut App) -> Stateful<Div> {
        let (place, stop) = (&placed.place, placed.seen(self.view));
        let id = match (&place.row, place.mark) {
            (Some(row), Mark::Day) => format!("restored-day-{row}"),
            (Some(row), _) => format!("restored-line-{row}"),
            (None, _) => "restored-line-end".to_owned(),
        };
        let (focus, open) = self.ui.update(cx, |ui, cx| {
            (ui.restored.button(place, cx), ui.restored.is_open(place))
        });
        let (ui, place, drawn) = (self.ui.clone(), place.clone(), self.drawn.clone());
        let selector = id.clone();
        #[cfg(feature = "automation")]
        let probe = super::messages::probe(super::messages::interned(id.clone()));
        #[cfg(not(feature = "automation"))]
        let probe = gpui::Empty;
        div()
            .id(gpui::SharedString::from(id))
            .debug_selector(move || selector)
            .a11y(Role::Button, name)
            .aria_expanded(open)
            .track_focus(&focus.tab_stop(stop))
            .relative()
            .h(px(BUTTON))
            .flex()
            .items_center()
            .rounded(radius::SM)
            .cursor_pointer()
            .hover(|s| s.bg(color::HOVER))
            .focus_visible(|s| s.shadow(focus_ring()))
            // The log takes the focus of a press on its surface.
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                with_note(&ui, cx, |note, cx| note.toggle(&place, window, cx));
            })
            .child(probe)
            .when(open, |b| {
                let place = gpui::canvas(move |bounds, _, _| drawn.set(bounds), |_, _, _, _| {});
                b.child(place.absolute().inset_0())
            })
    }

    /// The word on a day's divider, `width` wide, drawn as `word`.
    pub fn day(
        &self,
        placed: &Placed,
        word: impl IntoElement,
        width: f32,
        cx: &mut App,
    ) -> AnyElement {
        (self.button(placed, t("archive.restored.day").to_owned(), cx))
            .w(px(width))
            .justify_center()
            .child(word)
            .into_any_element()
    }

    /// The button of a line and its width, at most `room`.
    pub fn line(&self, placed: &Placed, room: f32, cx: &mut App) -> (AnyElement, f32) {
        let words = said_by(placed.place.mark);
        let own = 2.0 * (LINE_X + GLYPH + LINE_GAP) + mono_width(words.chars().count(), text::XS);
        let width = own.ceil().min(room);
        let name = tf("archive.restored.what", &[("line", words)]);
        let button = (self.button(placed, name, cx))
            .w(px(width))
            .px(px(LINE_X))
            .gap(px(LINE_GAP))
            .child(glyph(IconName::History))
            .child(
                (div().flex_1().min_w_0())
                    .child(line(words, text::XS, TEXT, color::FG_3).ellipsis()),
            )
            .child(glyph(IconName::CircleHelp));
        (button.into_any_element(), width)
    }

    /// The popover, in the log's own coordinates; `width` is the log's.
    pub fn note(&self, placed: &Placed, width: f32, cx: &mut App) -> AnyElement {
        let (top, bottom, view) = (placed.top, placed.bottom, self.view);
        let day = placed.place.mark == Mark::Day;
        let mut first = t("archive.restored.body").to_owned();
        // "The messages above this line": only where that is true of each of them.
        if placed.all {
            first = format!("{first} {}", t("archive.restored.where"));
        }
        let texts = [first, t("archive.restored.quiet").to_owned()];
        let own = WIDTH.min(width - 2.0 * EDGE).max(1.0);
        let inner = own - 2.0 * PAD - 2.0;
        let lines: usize = (texts.iter())
            .map(|p| wrap(p, text::BTN, inner).len())
            .sum();
        let height = 2.0 + 2.0 * PAD + TEXT * (1 + lines) as f32 + BUTTON + 3.0 * GAP;
        let (over, under) = if day {
            (top - height + 2.0, bottom - 2.0)
        } else {
            (top - 4.0 - height, bottom + 4.0)
        };
        let fits = if day {
            under + height > view.1 && over >= view.0
        } else {
            over >= view.0 || under + height > view.1
        };
        let ((above, down), (close, link)) = self.ui.update(cx, |ui, cx| {
            // A log too low for it on either side: its title and its close button show.
            let settled = || (fits, if fits { (view.0 - over).max(0.0) } else { 0.0 });
            let side = *ui.restored.side.get_or_insert_with(settled);
            (side, ui.restored.inside(cx))
        });
        let left: f32 = if day { 110.0 } else { 80.0 };
        let said = t("archive.restored.title");
        let shut = {
            let ui = self.ui.clone();
            Rc::new(move |window: &mut Window, cx: &mut App| {
                with_note(&ui, cx, |note, cx| note.shut(window, cx));
            })
        };
        let (escape, by_button, next, back, ahead) =
            (shut.clone(), shut.clone(), shut.clone(), shut, link.clone());
        let (first_stop, out, drawn) = (close.clone(), self.ui.clone(), self.drawn.clone());
        let ring = |s: gpui::StyleRefinement| s.shadow(focus_ring());
        div()
            .id("restored-note")
            .debug_selector(|| "restored-note".to_owned())
            .a11y(Role::Dialog, said)
            .absolute()
            .left(px(left.min(width - own - EDGE).max(EDGE)))
            .top(px((if above { over } else { under } + down).round()))
            .w(px(own))
            .occlude()
            .p(px(PAD))
            .flex()
            .flex_col()
            .gap(px(GAP))
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::CARD_EDGE)
            .rounded(radius::XL)
            .shadow(shadow_popover())
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
            })
            .on_mouse_down_out(move |event, window, cx| {
                // Its own button closes it by itself.
                if drawn.get().contains(&event.position) {
                    return;
                }
                // Its button has the focus, unless what was pressed takes it. The log stands still.
                let mut button = None;
                with_note(&out, cx, |note, cx| {
                    note.had = note.open.clone();
                    button = note.had.clone().map(|place| note.button(&place, cx));
                    note.shut(window, cx);
                });
                let Some(button) = button else { return };
                window.defer(cx, move |window, cx| {
                    // The log, or the window: no more than what the button stands in.
                    let around = |f: &FocusHandle| *f != button && f.contains(&button, window);
                    if window.focused(cx).as_ref().is_none_or(around) {
                        button.focus(window, cx);
                    }
                });
            })
            .on_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    escape(window, cx);
                }
            })
            // Past its last stop, on to what follows the button; before its first, the button.
            .on_action(move |_: &FocusNext, window, cx| {
                if ahead.is_focused(window) {
                    next(window, cx);
                }
                window.focus_next(cx);
            })
            .on_action(move |_: &FocusPrevious, window, cx| {
                if first_stop.is_focused(window) {
                    back(window, cx);
                } else {
                    window.focus_prev(cx);
                }
            })
            // The first stop, though it is drawn in the corner.
            .child(
                div()
                    .id("restored-close")
                    .debug_selector(|| "restored-close".to_owned())
                    .a11y(Role::Button, t("archive.restored.close"))
                    .track_focus(&close)
                    .absolute()
                    .top(px(CLOSE_INSET))
                    .right(px(CLOSE_INSET))
                    .size(px(BUTTON))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(radius::MD)
                    .cursor_pointer()
                    .hover(|s| s.bg(color::HOVER_HI))
                    .focus_visible(ring)
                    .child(Icon::new(IconName::X).size(len(13.0)).color(color::FG_2))
                    .on_click(move |_, window, cx| by_button(window, cx)),
            )
            .child(heading(
                3,
                said,
                line(said, text::SM, TEXT, color::FG).weight(font::WEIGHT_LABEL),
            ))
            .children(texts.map(|words| {
                paragraph(
                    words.clone(),
                    flow_paragraph(words, text::BTN, TEXT, color::FG_2),
                )
            }))
            .child(
                div().flex().child(
                    div()
                        .id("restored-settings")
                        .debug_selector(|| "restored-settings".to_owned())
                        .a11y(Role::Link, t("archive.restored.settings"))
                        .track_focus(&link)
                        .h(px(BUTTON))
                        .flex()
                        .items_center()
                        .border_b_1()
                        .border_color(gpui::transparent_black())
                        .rounded(radius::SM)
                        .cursor_pointer()
                        .focus_visible(ring)
                        .child(div().border_b_1().border_color(color::ACCENT).child(line(
                            t("archive.restored.settings"),
                            text::BTN,
                            TEXT,
                            color::ACCENT,
                        )))
                        .child(super::messages::probe("restored-settings"))
                        .on_click({
                            let ui = self.ui.clone();
                            move |_, window, cx| {
                                ui.update(cx, |ui, cx| {
                                    ui.restored.open = None;
                                    cx.notify();
                                });
                                open_backup(window, cx);
                            }
                        }),
                ),
            )
            .into_any_element()
    }
}

fn glyph(icon: IconName) -> Div {
    let icon = Icon::new(icon).size(px(GLYPH)).color(color::FG_3);
    div().flex_none().child(icon)
}

/// The words of a line; of [`Mark::Day`], those over a thread that came back whole.
fn said_by(mark: Mark) -> &'static str {
    t(match mark {
        Mark::From => "archive.restored.from",
        Mark::Day => "archive.restored.title",
        _ => "archive.restored.upTo",
    })
}

/// `row` of the thread pane under its `lines`, each in as many lines as its words take, and without a popover. Who shared a
/// reply is in the reply's own name, so those lines are for the eye only.
pub fn over_row(lines: Vec<PaneLine>, row: AnyElement) -> AnyElement {
    if lines.is_empty() {
        return row;
    }
    let lines = lines.into_iter().map(|of| {
        let (id, words) = match &of {
            PaneLine::Restored(mark) => ("thread-restored", said_by(*mark).to_owned()),
            PaneLine::Shared(name) => ("thread-shared", tf("history.sharedBy", &[("name", name)])),
            PaneLine::SharedEnd(name) => {
                let words = tf("history.sharedBy.upTo", &[("name", name)]);
                ("thread-shared-end", words)
            }
        };
        let restored = matches!(of, PaneLine::Restored(_));
        let line = div()
            .min_h(px(LINE))
            .flex()
            .items_center()
            .gap(px(LINE_GAP))
            .children(restored.then(|| glyph(IconName::History)))
            .child((div().min_w_0()).child(flow_paragraph(
                words.clone(),
                text::XS,
                TEXT,
                color::FG_3,
            )));
        let line = if restored {
            paragraph(words, line).into_any_element()
        } else {
            let rule = div().flex_1().h(px(RULE)).bg(color::HAIRLINE);
            line.child(rule).into_any_element()
        };
        crate::tracked_box(id, line)
    });
    div()
        .children(lines.collect::<Vec<_>>())
        .child(row)
        .into_any_element()
}

/// "Devices & sync" at its History backup row.
fn open_backup(window: &mut Window, cx: &mut App) {
    let section = crate::router::UserSection::Devices;
    if let Some(Some(app)) = window.root::<crate::app::AppView>() {
        let route = crate::router::Route::Settings(Some(section));
        app.update(cx, |app, cx| {
            app.open_route_at(&route, Some("sync-archive"), window, cx);
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use dilla_client::state::messages::Timeline;
    use dilla_client::state::{ChannelGroupState, ChannelId, TimelineItemState, UserId};
    use gpui::{TestAppContext, VisualTestContext};

    use super::super::messages::removal::tests::{message, nodes, press, says, shell_of};
    use super::super::shell::ShellView;
    use super::*;
    use crate::slots::SlotCx;

    const DAY: u64 = 86_400;
    const UTC: Clock = Clock::Fixed { now: 0, utc: true };

    /// Message `n` of `day`, restored or live.
    fn row(n: u8, day: u64, restored: bool) -> TimelineItem {
        let mut row = message(n);
        (row.ts, row.sender_user) = (day * DAY + u64::from(n), Some(UserId([n; 16])));
        if restored {
            row.provenance = Provenance::Archive;
        }
        row
    }

    /// The line that says messages were not shared.
    fn gap(n: u8, day: u64) -> TimelineItem {
        let mut gap = row(n, day, false);
        gap.provenance = Provenance::Shared { by: None };
        gap.state = TimelineItemState::CannotRead;
        gap.reason = "E_HISTORY_GAP".into();
        (gap.sender_user, gap.msg_id) = (None, None);
        assert!(gap.is_history_gap());
        gap
    }

    fn marks(rows: &[TimelineItem]) -> (Vec<Mark>, bool) {
        restored_marks(&rows.iter().collect::<Vec<_>>(), UTC)
    }

    #[test]
    fn a_restored_day_says_so_once() {
        use Mark::{Day, None, UpTo};
        // Two days came back, and what this device got itself began on the third: a word for each, and one line.
        let rows = [
            row(1, 1, true),
            row(2, 1, true),
            row(3, 2, true),
            row(4, 3, false),
            row(5, 3, false),
        ];
        assert_eq!(marks(&rows), (vec![Day, None, Day, UpTo, None], false));
        // All of it came back: the line is under the last.
        assert_eq!(marks(&rows[..3]), (vec![Day, None, Day], true));
        assert_eq!(marks(&rows[3..]), (vec![None, None], false));
        assert_eq!(marks(&[]), (vec![], false));
    }

    #[test]
    fn a_change_inside_a_day_draws_one_line() {
        use Mark::{Day, From, None, UpTo};
        let to_live = [row(1, 1, true), row(2, 1, true), row(3, 1, false)];
        assert_eq!(marks(&to_live), (vec![None, None, UpTo], false));
        let back = [row(1, 1, false), row(2, 1, true), row(3, 2, true)];
        assert_eq!(marks(&back), (vec![None, From, Day], true));
        // From one day to the next, where the next is only partly restored.
        let over = [row(1, 1, false), row(2, 2, true), row(3, 2, false)];
        assert_eq!(marks(&over), (vec![None, From, UpTo], false));
        // After a live day, the word on the divider is enough.
        let day = [row(1, 1, false), row(2, 2, true)];
        assert_eq!(marks(&day), (vec![None, Day], true));
    }

    /// A row that another member shared is not restored, and the line for what was not shared is neither.
    #[test]
    fn shared_by_is_unchanged() {
        use Mark::{Day, From, None};
        let mut shared = row(1, 1, false);
        shared.provenance = Provenance::Shared {
            by: Some(UserId([3; 16])),
        };
        let rows = [shared, gap(2, 1), row(3, 1, true), row(4, 2, true)];
        assert_eq!(marks(&rows), (vec![None, None, From, Day], true));
        let between = [row(1, 1, true), gap(2, 1), row(3, 1, true)];
        assert_eq!(marks(&between), (vec![Day, None, None], true));
        assert_eq!(marks(&[gap(1, 1)]), (vec![None], false));
    }

    /// The lines of a thread's pane where own backup, shared and new replies meet. A run is one person's, whatever their name.
    #[test]
    fn a_threads_lines_say_whose_run_it_is() {
        use PaneLine::{Restored, Shared, SharedEnd};
        // 1 and 2 are both Mira, 3 is Lin.
        let by = |n: u8| (n, 1, Some(n));
        let (own, new) = ((9, 1, None), (8, 0, None));
        let lines = |rows: &[(u8, u8, Option<u8>)]| {
            let rows: Vec<_> = (rows.iter())
                .map(|&(n, back, by)| {
                    let mut row = row(n, 1, back == 1 && by.is_none());
                    if let Some(by) = by {
                        let by = Some(UserId([by; 16]));
                        row.provenance = Provenance::Shared { by };
                    }
                    row
                })
                .collect();
            let name = |item: &TimelineItem| {
                let by = item.shared_by()?;
                Some(if by.0[0] == 3 { "Lin" } else { "Mira" }.to_owned())
            };
            pane_lines(&rows.iter().collect::<Vec<_>>(), name)
        };
        let shared = |name: &str| Shared(name.into());
        let end = |name: &str| SharedEnd(name.into());
        let none = Vec::new;
        // One run, to the end of the pane.
        assert_eq!(lines(&[by(1), by(1)]), [vec![shared("Mira")], none()]);
        // A new reply in the middle.
        assert_eq!(
            lines(&[by(1), new, by(1)]),
            [
                vec![shared("Mira")],
                vec![end("Mira")],
                vec![shared("Mira")]
            ]
        );
        // Two people, and two of the same name.
        assert_eq!(
            lines(&[by(1), by(3)]),
            [vec![shared("Mira")], vec![end("Mira"), shared("Lin")]]
        );
        assert_eq!(
            lines(&[by(1), by(2)]),
            [vec![shared("Mira")], vec![end("Mira"), shared("Mira")]]
        );
        // The person's own backup before, and after.
        assert_eq!(
            lines(&[own, by(1), new]),
            [
                none(),
                vec![Restored(Mark::UpTo), shared("Mira")],
                vec![end("Mira")]
            ]
        );
        assert_eq!(
            lines(&[by(1), own]),
            [
                vec![shared("Mira")],
                vec![end("Mira"), Restored(Mark::From)]
            ]
        );
    }

    fn timeline(rows: Vec<TimelineItem>, has_earlier: bool) -> Timeline {
        Timeline {
            channel_id: ChannelId([2; 16]),
            group: ChannelGroupState::Active,
            items: rows,
            has_earlier,
        }
    }

    type Log<'a> = (
        SlotCx,
        Entity<ShellView>,
        Entity<MessageUi>,
        &'a mut VisualTestContext,
    );

    fn log(cx: &mut TestAppContext, rows: Vec<TimelineItem>, has_earlier: bool) -> Log<'_> {
        shell_of(cx, |s| {
            let log = timeline(rows, has_earlier);
            s.timelines.insert(log.channel_id, log);
        })
    }

    fn count(vcx: &mut VisualTestContext, name: &str) -> usize {
        says(vcx).iter().filter(|s| *s == name).count()
    }

    fn in_row(vcx: &mut VisualTestContext, words: &str) -> Vec<String> {
        let rows = says(vcx).into_iter().filter(|s| s.contains("spam"));
        rows.filter(|s| s.contains(words)).collect()
    }

    /// The day says it for the eye; a row says it in its name, once, and paints nothing of it.
    #[gpui::test]
    fn a_restored_row_says_restored_once(cx: &mut TestAppContext) {
        let rows = vec![row(1, 1, true), row(2, 1, true), row(3, 2, false)];
        let (_, _, _, vcx) = log(cx, rows, false);
        let said = in_row(vcx, "restored");
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said.iter().all(|s| s.ends_with("(restored)")), "{said:?}");
        assert!(said.iter().all(|s| s.matches("restored").count() == 1));
        assert_eq!(count(vcx, t("archive.restored.day")), 1);
        let line = "Up to here: restored from your history backup, what is this";
        assert_eq!(count(vcx, line), 1);
        assert!(says(vcx).iter().any(|s| s.ends_with(", restored")));
    }

    fn opened(vcx: &mut VisualTestContext) -> bool {
        let title = t("archive.restored.title");
        nodes(vcx).iter().any(|(_, name, _)| name == title)
    }

    /// Which part of the popover, or which button of it, has the focus.
    fn focused(ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) -> String {
        vcx.update(|window, cx| {
            window.draw(cx).clear(cx);
            let note = &ui.read(cx).restored;
            let has = |h: &Option<FocusHandle>| h.as_ref().is_some_and(|h| h.is_focused(window));
            if has(&note.close) {
                return "close".into();
            }
            if has(&note.link) {
                return "link".into();
            }
            let button = note.buttons.iter().find(|(_, h)| h.is_focused(window));
            button.map_or_else(|| "none".into(), |(p, _)| format!("{:?}", p.mark))
        })
    }

    #[gpui::test]
    fn both_buttons_open_one_popover(cx: &mut TestAppContext) {
        let rows = vec![row(1, 1, true), row(2, 2, false)];
        let (_, _, ui, vcx) = log(cx, rows, false);
        for (button, mark) in [("restored-day-m1", "Day"), ("restored-line-m2", "UpTo")] {
            assert!(!opened(vcx));
            press(button, vcx);
            assert!(opened(vcx) && says(vcx).iter().any(|s| s == t("archive.restored.quiet")));
            assert_eq!(count(vcx, t("archive.restored.settings")), 1);
            assert_eq!(focused(&ui, vcx), "close");
            vcx.simulate_keystrokes("escape");
            assert!(!opened(vcx));
            assert_eq!(focused(&ui, vcx), mark, "back on its button");
            // Its own button closes it, the cross does, and a press beside it.
            press(button, vcx);
            press(button, vcx);
            assert!(!opened(vcx), "a second press closes");
            press(button, vcx);
            press("restored-close", vcx);
            assert!(!opened(vcx));
            assert_eq!(focused(&ui, vcx), mark);
            press(button, vcx);
            press("restored-close", vcx);
            // The keys: its two stops, then on.
            press(button, vcx);
            vcx.simulate_keystrokes("tab");
            assert_eq!(focused(&ui, vcx), "link");
            vcx.simulate_keystrokes("shift-tab");
            assert_eq!(focused(&ui, vcx), "close");
            vcx.simulate_keystrokes("shift-tab");
            assert!(!opened(vcx));
            assert_eq!(focused(&ui, vcx), mark);
            press(button, vcx);
            vcx.simulate_keystrokes("tab tab");
            assert!(!opened(vcx), "Tab past the last closes");
            assert_ne!(focused(&ui, vcx), "link");
        }
    }

    /// "The messages above this line came from there" is said where that is true of every one that the log holds.
    #[gpui::test]
    fn a_line_says_above_only_where_all_above_came_back(cx: &mut TestAppContext) {
        let (live, back) = (false, true);
        let cases = [
            (vec![(1, back), (1, live)], "restored-line-m2", true),
            (vec![(1, back), (2, live)], "restored-day-m1", true),
            (vec![(1, back), (2, back)], "restored-line-end", true),
            (vec![(1, live), (1, back)], "restored-line-m2", false),
            // What stands above this end began with a live one.
            (
                vec![(1, live), (1, back), (1, live)],
                "restored-line-m3",
                false,
            ),
            (vec![(1, live), (2, back)], "restored-day-m2", false),
            (vec![(1, live), (2, back)], "restored-line-end", false),
        ];
        for (rows, button, above) in cases {
            let made = rows
                .iter()
                .zip(1..)
                .map(|(&(day, back), n)| row(n, day, back));
            let (_, _, _, vcx) = log(cx, made.collect(), false);
            assert!(!opened(vcx));
            press(button, vcx);
            let said = says(vcx);
            let has = |words: &str| said.iter().any(|s| s.contains(words));
            assert!(has(t("archive.restored.body")), "{button}: {said:?}");
            assert_eq!(has(t("archive.restored.where")), above, "{rows:?} {button}");
        }
    }

    /// Where `selector` was drawn, if it was.
    fn drawn(vcx: &mut VisualTestContext, selector: &str) -> Option<Bounds<Pixels>> {
        // Only what the app draws by itself.
        vcx.run_until_parked();
        vcx.debug_bounds(Box::leak(selector.to_owned().into_boxed_str()))
    }

    /// The button that has the focus.
    fn on(ui: &Entity<MessageUi>, vcx: &mut VisualTestContext) -> Option<String> {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            let note = &ui.read(cx).restored;
            let (place, _) = note.buttons.iter().find(|(_, h)| h.is_focused(window))?;
            Some(match (&place.row, place.mark) {
                (Some(row), Mark::Day) => format!("restored-day-{row}"),
                (Some(row), _) => format!("restored-line-{row}"),
                (None, _) => "restored-line-end".into(),
            })
        })
    }

    /// 100 messages over 60 days, all of them back: Tab stops only at the marks in view, and the popover of one that was
    /// scrolled away opens in sight.
    #[gpui::test]
    fn tab_stops_only_at_the_marks_in_view(cx: &mut TestAppContext) {
        let rows = (0..100u8).map(|n| row(n + 1, 1 + u64::from(n) * 6 / 10, true));
        let (_, shell, ui, vcx) = log(cx, rows.collect(), false);
        let view = shell.read_with(vcx, |s, _| s.log_scroll().bounds());
        let within = |b: Bounds<Pixels>| b.top() >= view.top() && b.bottom() <= view.bottom();
        let start = ui.read_with(vcx, |ui, _| ui.log_focus.clone().unwrap());
        vcx.update(|window, cx| start.focus(window, cx));
        let mut seen = std::collections::BTreeSet::new();
        for _ in 0..90 {
            vcx.simulate_keystrokes("tab");
            if let Some(button) = on(&ui, vcx) {
                let at = drawn(vcx, &button).expect("drawn");
                assert!(within(at), "{button} is out of view: {at:?} in {view:?}");
                seen.insert(button);
            }
        }
        assert!((2..=20).contains(&seen.len()), "{seen:?}");
        // On one of them, the log scrolled to its top.
        let button = (0..90)
            .find_map(|_| {
                vcx.simulate_keystrokes("tab");
                on(&ui, vcx)
            })
            .expect("a mark again");
        vcx.simulate_event(gpui::ScrollEvent {
            position: view.center(),
            delta: gpui::ScrollDelta::Pixels(gpui::point(
                gpui::Pixels::from(0.0),
                gpui::Pixels::from(20_000.0),
            )),
            ..Default::default()
        });
        vcx.run_until_parked();
        assert_eq!(on(&ui, vcx).as_ref(), Some(&button), "it keeps the focus");
        assert!(drawn(vcx, &button).is_none_or(|b| !within(b)));
        vcx.simulate_keystrokes("enter");
        let keystroke = gpui::Keystroke::parse("enter").unwrap();
        vcx.simulate_event(gpui::KeyUpEvent { keystroke });
        vcx.run_until_parked();
        let note = drawn(vcx, "restored-note").expect("open");
        assert!(within(note), "{note:?} in {view:?}");
        assert!(within(drawn(vcx, &button).expect("drawn")));
    }

    /// What is typed next goes into the message field.
    fn in_the_field(shell: &Entity<ShellView>, vcx: &mut VisualTestContext) -> bool {
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.draw(cx).clear(cx);
            shell.read(cx).composer_focused(window, cx)
        })
    }

    /// The focus is never nowhere: a mark that goes gives it to the log, a press beside the popover to its button. It is not
    /// in the message field, where an Enter on its way would send the draft.
    #[gpui::test]
    fn the_focus_outlives_its_mark(cx: &mut TestAppContext) {
        let rows = vec![row(1, 1, true), row(2, 2, true)];
        let (ctx, shell, ui, vcx) = log(cx, rows.clone(), false);
        assert!(!opened(vcx));
        press("restored-line-end", vcx);
        assert!(opened(vcx));
        // The bar over the log takes no focus itself.
        let log = shell.read_with(vcx, |s, _| s.log_scroll().bounds());
        let bar = gpui::point(log.center().x, log.top() - gpui::Pixels::from(12.0));
        vcx.simulate_click(bar, gpui::Modifiers::none());
        assert!(!opened(vcx));
        assert_eq!(on(&ui, vcx).as_deref(), Some("restored-line-end"));
        // Somebody writes: the line is another row's now.
        let mut more = rows;
        more.push(row(3, 2, false));
        republish((&ctx, &shell), more, vcx);
        assert_eq!(on(&ui, vcx), None);
        assert!(!in_the_field(&shell, vcx));
        let log = ui.read_with(vcx, |ui, _| ui.log_focus.clone().unwrap());
        assert!(vcx.update(|window, _| log.is_focused(window)));
    }

    /// N1: the line stands over the divider of a day that is not all restored, and a blocked person's row counts as the
    /// message it is.
    #[gpui::test]
    fn a_day_divider_and_a_blocked_row_keep_working(cx: &mut TestAppContext) {
        let (_, _, _, vcx) = shell_of(cx, |s| {
            let log = timeline(
                vec![row(1, 1, true), row(2, 2, false), row(3, 2, true)],
                false,
            );
            s.timelines.insert(log.channel_id, log);
            s.blocked.insert(UserId([2; 16]));
        });
        assert!(says(vcx).iter().any(|s| s == t("block.collapsed")));
        let line = drawn(vcx, "restored-line-m2").expect("the end of the first day's");
        let next = drawn(vcx, "restored-line-m3").expect("restored again");
        // The day's divider is between the line and the blocked row.
        assert!(
            next.top() - line.bottom() > gpui::Pixels::from(48.0),
            "{line:?} {next:?}"
        );
    }

    fn republish(
        (ctx, shell): (&SlotCx, &Entity<ShellView>),
        rows: Vec<TimelineItem>,
        vcx: &mut VisualTestContext,
    ) {
        let mut state = (*ctx.state).clone();
        let log = timeline(rows, false);
        state.timelines.insert(log.channel_id, log);
        shell.update(vcx, |s, cx| s.set_state(Arc::new(state), cx));
        vcx.run_until_parked();
    }

    /// The first day turns out to be only partly restored: its word becomes a line above, and what is in view stays.
    #[gpui::test]
    fn earlier_rows_loading_moves_the_marks_without_moving_the_view(cx: &mut TestAppContext) {
        let late = || (10..60).map(|n| row(n, 5, true)).collect::<Vec<_>>();
        let (ctx, shell, ui, vcx) = log(cx, late(), true);
        // The body of message `n` in the window, if it is drawn.
        let at = |vcx: &mut VisualTestContext, n: u8| {
            ui.read_with(vcx, |ui, _| {
                let drawn = ui.geometry.borrow();
                let row = drawn.rows.iter().find(|r| r.key == format!("m{n}"))?;
                Some(row.row)
            })
        };
        // Away from the end, so that the log does not follow it.
        shell.update(vcx, |s, cx| {
            let scroll = s.log_scroll();
            let up =
                scroll.offset() + gpui::point(gpui::Pixels::from(0.0), gpui::Pixels::from(400.0));
            scroll.set_offset(up);
            cx.notify();
        });
        vcx.run_until_parked();
        let (n, seen) = (10..60)
            .filter_map(|n| Some((n, at(vcx, n)?)))
            .find(|(_, b)| b.top() > gpui::Pixels::from(200.0))
            .expect("a row in view");
        let mut all: Vec<_> = (1..10).map(|n| row(n, 5, false)).collect();
        all.extend(late());
        republish((&ctx, &shell), all, vcx);
        assert!(!says(vcx).iter().any(|s| s == t("archive.restored.day")));
        let after = at(vcx, n).expect("still drawn");
        assert!(
            (after.top() - seen.top()).abs() < gpui::Pixels::from(1.0),
            "message {n}: {seen:?}, {after:?}"
        );
    }
}
