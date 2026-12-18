//! Connection statistics (2026-12-18, spec `2026-12-18-connection-stats-design.md`): the popover the voice panel's
//! signal bars open. [`model`] is what it shows, as pure functions; this module draws it and holds its open, close and
//! focus rules.
//!
//! It hangs from the voice panel's top-left corner in the soundboard picker's place and style, in every call (a DM's
//! too). One of three is open at a time with the picker and "Your share": opening one closes the others without moving
//! focus back to their buttons.

pub mod model;

use std::cell::Cell;
use std::rc::Rc;
use std::time::Instant;

use dilla_desktop_ui::a11y::{Accessible, Role, announce};
use dilla_desktop_ui::components::icon_button::IconButtonSize;
use dilla_desktop_ui::metrics::{focus_ring, shadow_2};
use dilla_desktop_ui::text::{flow_paragraph, line};
use dilla_desktop_ui::tokens::{color, font, motion, radius, text};
use dilla_desktop_ui::{Icon, IconName};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, ContentMask, ElementId, FocusHandle, Hsla,
    InteractiveElement, IntoElement, ParentElement, PathBuilder, Pixels, SharedString,
    StatefulInteractiveElement, Styled, Task, Window, WindowId, anchored, canvas, deferred, div,
    point, px,
};
use model::{Pill, Row, Section, StatsInput, StatsView, Tint};

use super::conn::CONN_EVERY;
use super::panel::UNREAD;
use crate::strings::{t, tf};
use dilla_client::state::AppState;

/// The popover's sizes, logical px: the soundboard picker's place (`PICKER_INSET`, `PICKER_W`, `PICKER_PAD`,
/// `PICKER_GAP`) and the spec's "The panel" parts.
mod m {
    use std::time::Duration;

    pub const POPOVER_INSET: f32 = 8.0;
    pub const POPOVER_W: f32 = 380.0;
    pub const POPOVER_PAD: f32 = 10.0;
    pub const POPOVER_GAP: f32 = 12.0;
    /// The popover's top is never closer than this to the window's top.
    pub const TOP_MARGIN: f32 = 8.0;
    /// The least height the popover is squeezed to (a window too short for anything else).
    pub const MIN_H: f32 = 80.0;

    pub const HEADER_H: f32 = 28.0;
    pub const HEADER_GAP: f32 = 8.0;
    pub const TITLE_LH: f32 = 18.0;
    pub const BUTTON_GAP: f32 = 2.0;
    pub const BUTTON_RADIUS: f32 = 5.0;
    pub const PILL_H: f32 = 20.0;
    pub const PILL_PAD_X: f32 = 8.0;
    pub const PILL_DOT: f32 = 6.0;
    pub const PILL_GAP: f32 = 6.0;
    pub const PILL_LH: f32 = 14.0;
    pub const PILL_EDGE_ALPHA: f32 = 0.33;

    pub const TILE_GAP: f32 = 6.0;
    pub const TILE_PAD_Y: f32 = 8.0;
    pub const TILE_PAD_X: f32 = 10.0;
    pub const TILE_LABEL_GAP: f32 = 2.0;
    pub const TILE_LABEL_LH: f32 = 14.0;
    pub const TILE_VALUE_LH: f32 = 22.0;
    pub const UNIT_GAP: f32 = 3.0;
    /// `text-micro`'s letter spacing, em.
    pub const MICRO_TRACKING: f32 = 0.12;

    pub const GRAPH_HEAD_GAP: f32 = 4.0;
    pub const GRAPH_BOX_PAD_Y: f32 = 6.0;
    pub const GRAPH_BOX_PAD_X: f32 = 12.0;
    pub const GRAPH_LINE: f32 = 1.5;
    pub const GRAPH_RULE: f32 = 1.0;
    pub const GRAPH_DASH: f32 = 3.0;

    pub const HINT_PAD_Y: f32 = 8.0;
    pub const HINT_PAD_X: f32 = 10.0;
    pub const HINT_ICON: f32 = 13.0;
    pub const HINT_GAP: f32 = 8.0;
    pub const HINT_LH: f32 = 16.0;
    pub const HINT_EDGE_ALPHA: f32 = 0.3;
    pub const HINT_FILL_ALPHA: f32 = 0.07;

    pub const SECTION_HEAD_LH: f32 = 14.0;
    pub const SECTION_HEAD_GAP: f32 = 4.0;
    pub const ROW_H: f32 = 20.0;
    pub const ROW_GAP: f32 = 2.0;
    pub const ROW_LH: f32 = 16.0;
    pub const LOCK: f32 = 11.0;
    pub const LOCK_GAP: f32 = 4.0;

    pub const FOOTER_GAP: f32 = 8.0;
    pub const FOOTER_LH: f32 = 15.0;

    /// "Copied" shows this long.
    pub const COPIED_FOR: Duration = Duration::from_secs(2);
    /// The graph's accessible name is recomputed at most this often.
    pub const GRAPH_NAME_EVERY: Duration = Duration::from_secs(10);
}

/// The statistics popover's state, one per window (in its [`super::VoiceUi`]).
#[derive(Default)]
pub struct StatsUi {
    /// The popover is open (the bars button reads `expanded`).
    pub open: bool,
    /// The dialog itself (not a Tab stop): the focus goes here as it opens, then Tab reaches Copy and Close.
    dialog_focus: Option<FocusHandle>,
    copy_focus: Option<FocusHandle>,
    close_focus: Option<FocusHandle>,
    /// The 1 s redraw while open; dropping it stops it.
    ticker: Option<Task<()>>,
    /// When Copy was pressed (the footer says "Copied" for [`m::COPIED_FOR`]), and the timer that redraws at its end.
    copied_at: Option<Instant>,
    copied_timer: Option<Task<()>>,
    /// The graph's accessible name and when it was set: it changes at most every [`m::GRAPH_NAME_EVERY`].
    graph_name: Option<(Instant, SharedString)>,
    /// Where the bars button was drawn: a press on it is its own toggle, not a press outside the popover.
    pub(super) bars_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The dock as last drawn (the popover hangs above it and may not reach the window's top); the dock records it on
    /// every draw, so the first frame of the popover is already clamped.
    pub(super) dock_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The numbers easing between readings and the graph's glide (left at rest under reduced motion).
    smooth: model::Smooth,
    /// What the last draw showed (feature `test-hooks`).
    #[cfg(feature = "test-hooks")]
    probe: Option<StatsProbe>,
}

/// What the popover drew last, for the tests (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatsProbe {
    /// The tiles' values as drawn ("—" when unread).
    pub ping: String,
    pub jitter: String,
    pub loss: String,
    /// Every row's label and value as drawn, in order.
    pub rows: Vec<(String, String)>,
    /// The graph's points as drawn, in the graph's own px.
    pub points: Vec<(f32, f32)>,
    /// The draw asked for an animation frame.
    pub asked_frame: bool,
}

/// What `w`'s popover drew last; `None` while it is closed (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
pub fn probe(w: WindowId, cx: &App) -> Option<StatsProbe> {
    let stats = &super::ui_of(w, cx)?.stats;
    stats.open.then(|| stats.probe.clone()).flatten()
}

/// The bars' press: opens the statistics, or closes them (the focus goes back to the bars).
pub fn toggle(w: WindowId, window: &mut Window, cx: &mut App) {
    if is_open(w, cx) {
        close(w, true, window, cx);
    } else {
        open(w, window, cx);
    }
}

/// Whether `w`'s statistics are open.
pub fn is_open(w: WindowId, cx: &App) -> bool {
    super::ui_of(w, cx).is_some_and(|ui| ui.stats.open)
}

/// Opens the statistics: the picker and "Your share" close quietly, the focus goes into the dialog, the session starts
/// its 1 s read and the popover redraws each second.
pub fn open(w: WindowId, window: &mut Window, cx: &mut App) {
    if super::ui_of(w, cx).is_none() {
        return;
    }
    crate::screens::soundboard::picker::close_quiet(w, cx);
    super::close_your_share_quiet(w, cx);
    if super::ui_of(w, cx).is_some_and(|ui| ui.stats.dialog_focus.is_none()) {
        let (dialog, copy, close) = (
            cx.focus_handle().tab_stop(false),
            cx.focus_handle().tab_stop(true),
            cx.focus_handle().tab_stop(true),
        );
        let stats = &mut super::ui_mut(w, cx).stats;
        stats.dialog_focus = Some(dialog);
        stats.copy_focus = Some(copy);
        stats.close_focus = Some(close);
    }
    let was = is_open(w, cx);
    let handle = window.window_handle();
    let ticker = cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(CONN_EVERY).await;
            cx.update(|cx| {
                let _ = handle.update(cx, |_, window, _| window.refresh());
            });
        }
    });
    let stats = &mut super::ui_mut(w, cx).stats;
    stats.open = true;
    stats.ticker = Some(ticker);
    stats.copied_at = None;
    stats.copied_timer = None;
    stats.graph_name = None;
    stats.smooth = model::Smooth::default();
    let dialog = stats.dialog_focus.clone();
    if !was && let Some(session) = super::session_of(w, cx) {
        session.conn_stats(true);
    }
    if let Some(dialog) = dialog {
        window.defer(cx, move |window, cx| dialog.focus(window, cx));
    }
    window.refresh();
}

/// Closes the statistics and stops the 1 s read; `refocus` puts the focus back on the bars (Esc, Close and the second
/// press do, a press elsewhere does not).
pub fn close(w: WindowId, refocus: bool, window: &mut Window, cx: &mut App) {
    shut(w, cx);
    if refocus && let Some(bars) = super::ui_of(w, cx).and_then(|ui| ui.dock_bars_focus.clone()) {
        window.defer(cx, move |window, cx| bars.focus(window, cx));
    }
    window.refresh();
}

/// Closes the statistics without moving the focus: the picker or "Your share" is opening, or the call ended.
pub fn close_quiet(w: WindowId, cx: &mut App) {
    if shut(w, cx) {
        cx.refresh_windows();
    }
}

/// The close both ways share: not open, no ticker, no "Copied", and the session's 1 s read stops. Whether it was open.
fn shut(w: WindowId, cx: &mut App) -> bool {
    if !is_open(w, cx) {
        return false;
    }
    let stats = &mut super::ui_mut(w, cx).stats;
    stats.open = false;
    stats.ticker = None;
    stats.copied_at = None;
    stats.copied_timer = None;
    stats.graph_name = None;
    stats.smooth = model::Smooth::default();
    #[cfg(feature = "test-hooks")]
    {
        stats.probe = None;
    }
    if let Some(session) = super::session_of(w, cx) {
        session.conn_stats(false);
    }
    true
}

/// What the popover shows for `state` now: the 1 s read, the host, the noise choice and how long the call has run.
fn view_for(w: WindowId, state: &AppState, cx: &App) -> Option<StatsView> {
    let snap = super::session_of(w, cx).and_then(|s| s.conn_snapshot());
    view_with(w, state, snap.as_ref(), cx)
}

/// [`view_for`] with the read `snap`.
fn view_with(
    w: WindowId,
    state: &AppState,
    snap: Option<&super::conn::ConnSnapshot>,
    cx: &App,
) -> Option<StatsView> {
    let ui = super::ui_of(w, cx)?;
    let call = &state.voice.call;
    let label = super::panel::label_of(call)?;
    let host = ui.client.as_ref().and_then(|client| {
        let link = client.voice().media();
        let url = link.borrow().as_ref().map(|l| l.url.clone())?;
        model::host_of(&url)
    });
    let speaking = speaking_of(state, ptt_mode(ui));
    Some(model::view_of(&StatsInput {
        call,
        label,
        snap,
        host,
        noise: state.voice_prefs.values.noise,
        speaking,
        since: ui.connected.since(cx.background_executor().now()),
    }))
}

/// Whether this device is speaking for the Sending row's colour: in the speaking set and its microphone sends (a
/// soundboard sound or a ring also puts it in the set, with the microphone shut).
fn speaking_of(state: &AppState, ptt_mode: bool) -> bool {
    super::session::own_gate(state, ptt_mode)
        && super::own_device(state).is_some_and(|d| state.voice.speaking.contains(&d))
}

/// The call's microphone is in push-to-talk mode (the client's voice values).
fn ptt_mode(ui: &super::VoiceUi) -> bool {
    use dilla_client::features::voice_prefs::values::{InputMode, VoiceValues};
    ui.client
        .as_ref()
        .is_some_and(|c| VoiceValues::read(&c.prefs()).mode == InputMode::Ptt)
}

/// The call went Idle with a next call set (a same-channel rejoin) and the leave's `Forget` made the session stop the
/// 1 s read: an open popover asks for it again.
pub(super) fn reassert(w: WindowId, cx: &App) {
    if is_open(w, cx)
        && let Some(session) = super::session_of(w, cx)
    {
        session.conn_stats(true);
    }
}

/// Copy: the report goes to the clipboard, the footer and the button say so for [`m::COPIED_FOR`], and a reader is told
/// once.
fn copy(w: WindowId, window: &mut Window, cx: &mut App) {
    let Some(state) = super::ui_of(w, cx).map(|ui| ui.state.clone()) else {
        return;
    };
    let Some(view) = view_for(w, &state, cx) else {
        return;
    };
    let utc = jiff::Timestamp::now()
        .strftime("%Y-%m-%d %H:%M:%S")
        .to_string();
    cx.write_to_clipboard(ClipboardItem::new_string(model::copy_text(
        &view,
        env!("CARGO_PKG_VERSION"),
        &utc,
    )));
    let now = cx.background_executor().now();
    let timer = cx.background_executor().timer(m::COPIED_FOR);
    let end = cx.spawn(async move |cx| {
        timer.await;
        cx.update(|cx| cx.refresh_windows());
    });
    let stats = &mut super::ui_mut(w, cx).stats;
    stats.copied_at = Some(now);
    stats.copied_timer = Some(end);
    announce(t("voice.stats.copiedSpoken"), window, cx);
}

/// An invisible child that records where its parent is drawn.
pub(super) fn record_bounds(cell: Option<Rc<Cell<Option<Bounds<Pixels>>>>>) -> AnyElement {
    canvas(
        move |bounds, _, _| {
            if let Some(cell) = &cell {
                cell.set(Some(bounds));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .size_full()
    .into_any_element()
}

/// The pill's colour, which the graph's line takes too.
pub fn pill_color(pill: Pill) -> Hsla {
    match pill {
        Pill::Good => color::OK,
        Pill::Bad => color::DANGER,
        Pill::Weak | Pill::Connecting | Pill::Paused => color::WARN,
    }
}

/// The hint's colour: amber, red while the pill says Bad.
pub fn hint_color(pill: Pill) -> Hsla {
    if pill == Pill::Bad {
        color::DANGER
    } else {
        color::WARN
    }
}

fn micro(text_: impl Into<SharedString>) -> impl IntoElement {
    let text_: SharedString = text_.into();
    line(
        text_.to_uppercase(),
        text::MICRO,
        m::SECTION_HEAD_LH,
        color::FG_2,
    )
    .weight(font::WEIGHT_LABEL)
    .tracking(m::MICRO_TRACKING)
}

/// A header button (Copy, Close): 26 square, a 14 glyph in `FG_STRONG`, or the check in `OK` once copied.
fn header_button(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    tint: Hsla,
    focus: Option<FocusHandle>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let size = IconButtonSize::S26;
    div()
        .id(id)
        .debug_selector(|| id.to_owned())
        .a11y(Role::Button, label)
        .when_some(focus, |d, f| d.track_focus(&f))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size.side())
        .rounded(px(m::BUTTON_RADIUS))
        .cursor_pointer()
        .hover(|s| s.bg(color::HOVER))
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_click(move |_, window, cx| on_click(window, cx))
        .child(Icon::new(icon).size(size.glyph()).color(tint))
}

fn header(w: WindowId, view: &StatsView, copied: bool, ui: &StatsUi) -> impl IntoElement {
    let pill_color = pill_color(view.pill);
    let pill = div()
        .id("voice-stats-pill")
        .debug_selector(|| "voice-stats-pill".to_owned())
        .a11y(Role::Label, view.pill.text())
        .flex()
        .flex_none()
        .items_center()
        .gap(px(m::PILL_GAP))
        .h(px(m::PILL_H))
        .px(px(m::PILL_PAD_X))
        .rounded(radius::PILL)
        .border_1()
        .border_color(pill_color.opacity(m::PILL_EDGE_ALPHA))
        .child(
            div()
                .flex_none()
                .size(px(m::PILL_DOT))
                .rounded(radius::PILL)
                .bg(pill_color),
        )
        .child(line(view.pill.text(), text::META, m::PILL_LH, pill_color));
    let copy_button = div()
        .debug_selector(|| {
            if copied {
                "voice-stats-copy-done".to_owned()
            } else {
                "voice-stats-copy-idle".to_owned()
            }
        })
        .child(header_button(
            "voice-stats-copy",
            if copied {
                IconName::Check
            } else {
                IconName::Copy
            },
            t("voice.stats.copy"),
            if copied { color::OK } else { color::FG_STRONG },
            ui.copy_focus.clone(),
            move |window, cx| copy(w, window, cx),
        ));
    div()
        .id("voice-stats-header")
        .debug_selector(|| "voice-stats-header".to_owned())
        .flex()
        .items_center()
        .gap(px(m::HEADER_GAP))
        .h(px(m::HEADER_H))
        .child(
            line(t("voice.stats.title"), text::INPUT, m::TITLE_LH, color::FG)
                .weight(font::WEIGHT_DISPLAY),
        )
        .child(pill)
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .gap(px(m::BUTTON_GAP))
                .child(copy_button)
                .child(header_button(
                    "voice-stats-close",
                    IconName::X,
                    t("voice.stats.close"),
                    color::FG_STRONG,
                    ui.close_focus.clone(),
                    move |window, cx| close(w, true, window, cx),
                )),
        )
}

fn tile(
    id: &'static str,
    key: &str,
    value: Option<String>,
    unit: &str,
    tint: Tint,
) -> impl IntoElement {
    let value_row = match value {
        Some(v) => div()
            .flex()
            .items_center()
            .gap(px(m::UNIT_GAP))
            .child(
                line(v, text::PREVIEW, m::TILE_VALUE_LH, tint_color(tint))
                    .weight(font::WEIGHT_DISPLAY),
            )
            .child(line(
                unit.to_owned(),
                text::META,
                m::TILE_VALUE_LH,
                color::FG_2,
            )),
        None => div().flex().child(
            line(UNREAD, text::PREVIEW, m::TILE_VALUE_LH, color::FG_2).weight(font::WEIGHT_DISPLAY),
        ),
    };
    div()
        .debug_selector(|| id.to_owned())
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(m::TILE_LABEL_GAP))
        .px(px(m::TILE_PAD_X))
        .py(px(m::TILE_PAD_Y))
        .border_1()
        .border_color(color::HAIRLINE)
        .rounded(radius::LG)
        .bg(color::BG_2)
        .child(
            line(
                t(key).to_uppercase(),
                text::MICRO,
                m::TILE_LABEL_LH,
                color::FG_2,
            )
            .weight(font::WEIGHT_LABEL)
            .tracking(m::MICRO_TRACKING),
        )
        .child(value_row)
}

/// What the popover draws this frame: the readings as they ease (the true ones at rest and under reduced motion). Tints,
/// the hint, the pill, every accessible name and the Copy text take the true view, never these.
struct Shown {
    ping: Option<u32>,
    jitter: Option<u32>,
    loss: Option<f32>,
    /// The sections as eased while a rate eases: only their rows' drawn values are taken from them.
    sections: Option<Vec<Section>>,
    /// The graph's points, gliding after a new sample.
    points: Vec<(f32, f32)>,
}

impl Shown {
    fn ping_text(&self) -> Option<String> {
        self.ping.map(|v| v.to_string())
    }

    fn jitter_text(&self) -> Option<String> {
        self.jitter.map(|v| v.to_string())
    }

    /// One decimal, as at rest.
    fn loss_text(&self) -> Option<String> {
        self.loss.map(|p| format!("{p:.1}"))
    }

    /// The value row `index` of section `at` draws: the eased one while a rate eases, else the true one.
    fn row_value<'a>(&'a self, at: usize, index: usize, row: &'a Row) -> &'a SharedString {
        self.sections
            .as_ref()
            .and_then(|s| s.get(at))
            .and_then(|s| s.rows.get(index))
            .filter(|r| r.label == row.label)
            .map_or(&row.value, |r| &r.value)
    }
}

/// What to draw for `view` at `now`, and whether anything is still moving (the caller asks for a frame then). Under
/// reduced motion the readings show as they are and nothing moves; otherwise the smoothing sees this view and read.
fn shown_for(
    w: WindowId,
    view: &StatsView,
    snap: Option<&super::conn::ConnSnapshot>,
    state: &AppState,
    reduced: bool,
    cx: &mut App,
) -> (Shown, bool) {
    if reduced {
        super::ui_mut(w, cx).stats.smooth = model::Smooth::default();
        let shown = Shown {
            ping: view.ping,
            jitter: view.jitter,
            loss: view.loss,
            sections: None,
            points: model::graph_points(&view.pings),
        };
        return (shown, false);
    }
    let now = cx.background_executor().now();
    let smooth = &mut super::ui_mut(w, cx).stats.smooth;
    smooth.see(view, snap, now);
    let moving = smooth.moving(now);
    let whole = |v: Option<f32>| v.map(|v| v.round().max(0.0) as u32);
    let (ping, jitter, loss) = (
        whole(smooth.ping.value(now)),
        whole(smooth.jitter.value(now)),
        smooth.loss.value(now),
    );
    let points = smooth.points(&view.pings, now);
    let eased = smooth.shown_snap(snap, now);
    let sections = eased
        .and_then(|e| view_with(w, state, Some(&e), cx))
        .map(|v| v.sections);
    let shown = Shown {
        ping,
        jitter,
        loss,
        sections,
        points,
    };
    (shown, moving)
}

fn tiles(view: &StatsView, shown: &Shown) -> impl IntoElement {
    div()
        .debug_selector(|| "voice-stats-tiles".to_owned())
        .flex()
        .gap(px(m::TILE_GAP))
        .child(tile(
            "voice-stats-tile-ping",
            "voice.dock.details.ping",
            shown.ping_text(),
            t("voice.stats.unit.ms"),
            model::ping_tint(view.ping),
        ))
        .child(tile(
            "voice-stats-tile-jitter",
            "voice.stats.tile.jitter",
            shown.jitter_text(),
            t("voice.stats.unit.ms"),
            model::jitter_tint(view.jitter),
        ))
        .child(tile(
            "voice-stats-tile-loss",
            "voice.dock.details.loss",
            shown.loss_text(),
            t("voice.stats.unit.pct"),
            model::loss_tint(view.loss),
        ))
}

/// The graph's line and its two rules, painted into a 334 x 40 box. The line is clipped to the box (and the line's half
/// width around it, where its round ends sit at rest): mid-glide the newest point waits right of it and the oldest
/// slides out left of it.
fn graph_canvas(points: Vec<(f32, f32)>, line_color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let o = bounds.origin;
            let (w, h) = (bounds.size.width, bounds.size.height);
            // The baseline and the dashed middle.
            window.paint_quad(gpui::fill(
                Bounds::new(
                    point(o.x, o.y + h - px(m::GRAPH_RULE)),
                    gpui::size(w, px(m::GRAPH_RULE)),
                ),
                color::HAIRLINE,
            ));
            let mut mid = PathBuilder::stroke(px(m::GRAPH_RULE))
                .dash_array(&[px(m::GRAPH_DASH), px(m::GRAPH_DASH)]);
            mid.move_to(point(o.x, o.y + h / 2.0));
            mid.line_to(point(o.x + w, o.y + h / 2.0));
            if let Ok(path) = mid.build() {
                window.paint_path(path, color::HAIRLINE);
            }
            let at = |&(x, y): &(f32, f32)| point(o.x + px(x), o.y + px(y));
            let r = px(m::GRAPH_LINE / 2.0);
            let clip = ContentMask {
                bounds: Bounds::new(
                    point(o.x - r, o.y - r),
                    gpui::size(w + r * 2.0, h + r * 2.0),
                ),
            };
            window.with_content_mask(Some(clip), |window| {
                if points.len() > 1 {
                    let mut path = PathBuilder::stroke(px(m::GRAPH_LINE));
                    path.move_to(at(&points[0]));
                    for p in &points[1..] {
                        path.line_to(at(p));
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(path, line_color);
                    }
                }
                // A round dot on every sample: the joins and ends are round, and one sample is a dot.
                for p in &points {
                    let c = at(p);
                    let mut dot = gpui::fill(
                        Bounds::new(point(c.x - r, c.y - r), gpui::size(r * 2.0, r * 2.0)),
                        line_color,
                    );
                    dot.corner_radii = gpui::Corners::all(r);
                    window.paint_quad(dot);
                }
            });
        },
    )
    .size_full()
}

fn graph_part(view: &StatsView, name: SharedString, points: Vec<(f32, f32)>) -> impl IntoElement {
    let range = model::graph_range(&view.pings).map_or_else(
        || UNREAD.to_owned(),
        |(min, avg, max)| {
            tf(
                "voice.stats.graph.range",
                &[
                    ("min", &min.to_string()),
                    ("avg", &avg.to_string()),
                    ("max", &max.to_string()),
                ],
            )
        },
    );
    div()
        .debug_selector(|| "voice-stats-graph-part".to_owned())
        .flex()
        .flex_col()
        .gap(px(m::GRAPH_HEAD_GAP))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(micro(t("voice.stats.graph.title")))
                .child(line(range, text::META, m::SECTION_HEAD_LH, color::FG_3)),
        )
        .child(
            div()
                .debug_selector(|| "voice-stats-graph-box".to_owned())
                .flex()
                .py(px(m::GRAPH_BOX_PAD_Y))
                .px(px(m::GRAPH_BOX_PAD_X))
                .border_1()
                .border_color(color::HAIRLINE)
                .rounded(radius::LG)
                .bg(color::BG_2)
                .child(
                    div()
                        .id("voice-stats-graph")
                        .debug_selector(|| "voice-stats-graph".to_owned())
                        .a11y(Role::Image, name)
                        .flex_none()
                        .w(px(model::GRAPH_W))
                        .h(px(model::GRAPH_H))
                        .child(graph_canvas(points, pill_color(view.pill))),
                ),
        )
}

fn hint(view: &StatsView) -> Option<AnyElement> {
    let hint = view.hint?;
    let tint = hint_color(view.pill);
    Some(
        div()
            .id("voice-stats-hint")
            .debug_selector(|| "voice-stats-hint".to_owned())
            .flex()
            .items_start()
            .gap(px(m::HINT_GAP))
            .px(px(m::HINT_PAD_X))
            .py(px(m::HINT_PAD_Y))
            .rounded(radius::LG)
            .border_1()
            .border_color(tint.opacity(m::HINT_EDGE_ALPHA))
            .bg(tint.opacity(m::HINT_FILL_ALPHA))
            .child(
                div()
                    .debug_selector(|| "voice-stats-hint-icon".to_owned())
                    .flex_none()
                    .size(px(m::HINT_ICON))
                    .child(
                        Icon::new(IconName::TriangleAlert)
                            .size(px(m::HINT_ICON))
                            .color(tint),
                    ),
            )
            .child(
                div()
                    .id("voice-stats-hint-text")
                    .a11y(Role::Label, hint.text())
                    .flex_1()
                    .min_w_0()
                    .child(flow_paragraph(hint.text(), text::XS, m::HINT_LH, color::FG)),
            )
            .into_any_element(),
    )
}

fn section_id(heading: &SharedString) -> &'static str {
    if *heading == t("voice.stats.section.audio") {
        "voice-stats-audio"
    } else if *heading == t("voice.stats.section.share") {
        "voice-stats-share"
    } else if *heading == t("voice.stats.section.camera") {
        "voice-stats-camera"
    } else {
        "voice-stats-route"
    }
}

/// One row: its name says the true `row.value`, it draws `value` (the eased one while a rate eases).
fn row(index: usize, section: &'static str, row: &Row, value: &SharedString) -> impl IntoElement {
    let lock = row.label == t("voice.stats.row.encryption") && row.tint == Tint::Ok;
    div()
        .id(ElementId::NamedInteger(section.into(), index as u64))
        .a11y(Role::Group, format!("{}, {}", row.label, row.value))
        .flex()
        .items_center()
        .justify_between()
        .h(px(m::ROW_H))
        .child(line(row.label.clone(), text::XS, m::ROW_LH, color::FG_2))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m::LOCK_GAP))
                .when(lock, |d| {
                    d.child(Icon::new(IconName::Lock).size(px(m::LOCK)).color(color::OK))
                })
                .child(line(
                    value.clone(),
                    text::XS,
                    m::ROW_LH,
                    tint_color(row.tint),
                )),
        )
}

fn section(at: usize, s: &Section, shown: &Shown) -> impl IntoElement {
    let id = section_id(&s.heading);
    div()
        .debug_selector(|| id.to_owned())
        .flex()
        .flex_col()
        .child(micro(s.heading.clone()))
        .child(div().h(px(m::SECTION_HEAD_GAP)))
        .child(
            div().flex().flex_col().gap(px(m::ROW_GAP)).children(
                s.rows
                    .iter()
                    .enumerate()
                    .map(|(i, r)| row(i, id, r, shown.row_value(at, i, r))),
            ),
        )
}

fn footer(copied: bool) -> impl IntoElement {
    let words = if copied {
        t("voice.stats.copied")
    } else {
        t("voice.stats.footer")
    };
    div()
        .debug_selector(|| "voice-stats-footer".to_owned())
        .border_t_1()
        .border_color(color::HAIRLINE)
        .pt(px(m::FOOTER_GAP))
        .child(
            div()
                .id("voice-stats-footer-text")
                .a11y(Role::Label, words)
                .child(flow_paragraph(words, text::META, m::FOOTER_LH, color::FG_3)),
        )
}

/// The graph's accessible name, held for [`m::GRAPH_NAME_EVERY`] so a reader is not told every second. A name that
/// said "not read yet" is replaced at once.
fn graph_name(w: WindowId, view: &StatsView, cx: &mut App) -> SharedString {
    let now = cx.background_executor().now();
    let fresh: SharedString = match model::graph_range(&view.pings) {
        Some((min, avg, max)) => tf(
            "voice.stats.graph.name",
            &[
                ("min", &min.to_string()),
                ("avg", &avg.to_string()),
                ("max", &max.to_string()),
            ],
        )
        .into(),
        None => t("voice.stats.graph.nameEmpty").into(),
    };
    let stats = &mut super::ui_mut(w, cx).stats;
    match &stats.graph_name {
        Some((at, held))
            if now.saturating_duration_since(*at) < m::GRAPH_NAME_EVERY
                && *held != t("voice.stats.graph.nameEmpty") =>
        {
            held.clone()
        }
        _ => {
            stats.graph_name = Some((now, fresh.clone()));
            fresh
        }
    }
}

/// The popover while the statistics are open, hung from the dock's top-left corner like the picker (`None` when closed
/// or the call is over).
pub fn popover(
    w: WindowId,
    state: &AppState,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    if !is_open(w, cx) || state.voice.call.phase == dilla_client::calls::CallPhase::Idle {
        return None;
    }
    let snap = super::session_of(w, cx).and_then(|s| s.conn_snapshot());
    let view = view_with(w, state, snap.as_ref(), cx)?;
    let name = graph_name(w, &view, cx);
    let reduced = cx.reduce_motion();
    let (mut shown, moving) = shown_for(w, &view, snap.as_ref(), state, reduced, cx);
    // Frames only while a number eases or the graph glides: at rest the 1 s ticker is the only redraw.
    if moving {
        window.request_animation_frame();
    }
    #[cfg(feature = "test-hooks")]
    record_probe(w, &view, &shown, moving, cx);
    let now = cx.background_executor().now();
    let ui = super::ui_of(w, cx)?;
    let copied = ui
        .stats
        .copied_at
        .is_some_and(|at| now.saturating_duration_since(at) < m::COPIED_FOR);
    let anchor = ui.stats.dock_bounds.clone();
    let bars = ui.stats.bars_bounds.clone();
    // The popover's bottom is `POPOVER_INSET` above the dock and its top at least `TOP_MARGIN` below the window's top.
    let room = anchor
        .get()
        .map_or_else(|| window.viewport_size().height, |b| b.origin.y);
    let max_h = (f32::from(room) - m::POPOVER_INSET - m::TOP_MARGIN).max(m::MIN_H);
    let dialog = ui.stats.dialog_focus.clone();
    let content = div()
        .id("voice-stats-content")
        .debug_selector(|| "voice-stats-content".to_owned())
        .flex()
        .flex_col()
        .flex_none()
        .w_full()
        .gap(px(m::POPOVER_GAP))
        .child(header(w, &view, copied, &ui.stats))
        .child(tiles(&view, &shown))
        .child(graph_part(&view, name, std::mem::take(&mut shown.points)))
        .children(hint(&view))
        .children(
            view.sections
                .iter()
                .enumerate()
                .map(|(at, s)| section(at, s, &shown)),
        )
        .child(footer(copied));
    let panel = div()
        .id("voice-stats")
        .debug_selector(|| "voice-stats".to_owned())
        .modal_dialog(t("voice.stats.title"))
        .when_some(dialog, |d, f| d.track_focus(&f))
        .occlude()
        .flex()
        .flex_col()
        .w(px(m::POPOVER_W))
        .max_h(px(max_h))
        .overflow_y_scroll()
        .p(px(m::POPOVER_PAD))
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::CARD_EDGE)
        .rounded(radius::XL)
        .shadow(shadow_2())
        .on_key_down(move |e, window, cx| {
            if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                cx.stop_propagation();
                close(w, true, window, cx);
            }
        })
        .on_mouse_down_out(move |e, window, cx| {
            // A press on the bars is their own toggle.
            if !bars.get().is_some_and(|b| b.contains(&e.position)) {
                close(w, false, window, cx);
            }
        })
        .child(content);
    let panel = motion_in(panel, reduced, cx);
    Some(
        div()
            .absolute()
            .top_0()
            .left_0()
            .child(
                deferred(
                    anchored()
                        .anchor(gpui::Anchor::BottomLeft)
                        .offset(point(px(m::POPOVER_INSET), -px(m::POPOVER_INSET)))
                        .child(panel),
                )
                .with_priority(3),
            )
            .into_any_element(),
    )
}

#[cfg(feature = "test-hooks")]
fn record_probe(w: WindowId, view: &StatsView, shown: &Shown, moving: bool, cx: &mut App) {
    let text = |v: Option<String>| v.unwrap_or_else(|| UNREAD.to_owned());
    let rows = view
        .sections
        .iter()
        .enumerate()
        .flat_map(|(at, s)| {
            s.rows
                .iter()
                .enumerate()
                .map(move |(i, r)| (r.label.to_string(), shown.row_value(at, i, r).to_string()))
        })
        .collect();
    super::ui_mut(w, cx).stats.probe = Some(StatsProbe {
        ping: text(shown.ping_text()),
        jitter: text(shown.jitter_text()),
        loss: text(shown.loss_text()),
        rows,
        points: shown.points.clone(),
        asked_frame: moving,
    });
}

fn motion_in(panel: gpui::Stateful<gpui::Div>, reduced: bool, cx: &App) -> AnyElement {
    dilla_desktop_ui::motion::modal_in_unless(panel, "voice-stats-in", motion::POPOVER, reduced, cx)
}

/// A value's colour: the text colour, or `OK`, `WARN` or `DANGER`.
pub fn tint_color(tint: Tint) -> Hsla {
    match tint {
        Tint::Normal => color::FG,
        Tint::Ok => color::OK,
        Tint::Warn => color::WARN,
        Tint::Danger => color::DANGER,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tints_map_to_their_colours() {
        let got = [Tint::Normal, Tint::Ok, Tint::Warn, Tint::Danger].map(tint_color);
        assert_eq!(got, [color::FG, color::OK, color::WARN, color::DANGER]);
    }

    #[test]
    fn the_pill_and_the_graph_take_the_pill_colour() {
        let got = [
            Pill::Good,
            Pill::Weak,
            Pill::Bad,
            Pill::Connecting,
            Pill::Paused,
        ]
        .map(pill_color);
        assert_eq!(
            got,
            [
                color::OK,
                color::WARN,
                color::DANGER,
                color::WARN,
                color::WARN
            ]
        );
    }

    #[test]
    fn the_hint_is_danger_only_when_the_pill_says_bad() {
        assert_eq!(hint_color(Pill::Bad), color::DANGER);
        for pill in [Pill::Good, Pill::Weak, Pill::Connecting, Pill::Paused] {
            assert_eq!(hint_color(pill), color::WARN);
        }
    }

    fn state_with(speaking: bool, muted: bool) -> AppState {
        use dilla_client::state::voice::{VoiceParticipant, flags};
        use dilla_client::state::{ChannelId, DeviceId, UserId};
        let (channel, device) = (ChannelId([9; 16]), DeviceId([100; 16]));
        let mut s = AppState::default();
        s.voice.place(
            channel,
            Some(channel.0),
            vec![VoiceParticipant {
                user_id: UserId([0; 16]),
                device_id: device,
                flags: flags::IN_CALL,
                own: true,
            }],
        );
        s.voice.call.phase = dilla_client::calls::CallPhase::In;
        s.voice.call.channel = Some(channel);
        s.voice.self_mute = muted;
        if speaking {
            s.voice.speaking.insert(device);
        }
        s
    }

    #[test]
    fn speaking_needs_an_open_gate_and_the_speaking_set() {
        assert!(speaking_of(&state_with(true, false), false));
        assert!(!speaking_of(&state_with(false, false), false), "silent");
        // A soundboard sound or a ring puts this device in the set while its microphone is shut.
        assert!(!speaking_of(&state_with(true, true), false), "muted");
        let mut ptt = state_with(true, false);
        assert!(!speaking_of(&ptt, true), "push to talk is up");
        ptt.voice.ptt_held = true;
        assert!(speaking_of(&ptt, true), "push to talk is held");
    }
}
