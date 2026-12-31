//! The voice panel's state (voice panel spec 2026-12-12, "States"): its label, the three bars' tints, the connecting
//! pulse and the place line; the link tooltip's four values; and when the call was first connected, so a rejoin never
//! replays the label swap, the bar pop or the hairline (R8). The state is pure; [`draw`] draws the panel from it (the
//! reference is `docs/design/signal/voice-panel/png/states.png`). The spoken changes are the shell's call announcements
//! (R9). Nothing here logs.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::features::voice_prefs::{NoisePreference, Setting};
use dilla_client::state::voice::OwnCall;
use dilla_client::state::{AppState, ChannelId};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::bot_admin::now_playing::COMPACT_H;
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::tooltip::{SHOW_DELAY, WithTooltip, tooltip};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::motion::{
    EQUALISER_FPS, LabelSwap, MUSIC_ROW_RISE_PX, PANEL_ROW_RISE_PX, after, bar_pop_at, bar_scale,
    clipped_height, hairline_sweep_at, height_at, label_swap_at, offset_style, row_in_at,
    row_out_at,
};
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, font, motion, radius, text};
use dilla_media::ShareKind;
use gpui::prelude::FluentBuilder;
use gpui::{
    Animation, AnimationExt, AnyElement, App, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, WindowId, div, px, svg,
};

use super::{LinkQuality, link_quality, m, ping_text};
use crate::strings::{t, tf};
use crate::tracked_box;

/// The panel's label (the status row's first line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelLabel {
    Connecting,
    Connected,
    Weak,
    Bad,
    Paused,
}

/// One signal bar's tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTint {
    Ok,
    Warn,
    Danger,
    Off,
}

/// What the status row draws: the label, the three bars (shortest first), whether the bars pulse (connecting), the
/// place and, once a ping is read on a live call, the ping suffix (" · 3 ms", R10).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelStatus {
    pub label: PanelLabel,
    pub bars: [BarTint; 3],
    pub pulse: bool,
    pub place: String,
    pub ping: Option<String>,
}

/// The tooltip's value for a value not read yet.
pub const UNREAD: &str = "—";

/// The label of a call that is not idle (the spec's states table): connecting until `In` (a rejoin's wait and any other
/// phase included), paused while `In` with a refused epoch, weak or bad once both the ping and the loss are read and
/// `link_quality` says so, else connected.
pub(super) fn label_for(call: &OwnCall) -> PanelLabel {
    match call.phase {
        CallPhase::In if call.paused() => PanelLabel::Paused,
        CallPhase::In => match (call.ping_ms, call.loss_pct) {
            (Some(ms), Some(loss)) => match link_quality(ms, loss) {
                LinkQuality::Poor => PanelLabel::Weak,
                LinkQuality::Bad => PanelLabel::Bad,
                LinkQuality::Good => PanelLabel::Connected,
            },
            _ => PanelLabel::Connected,
        },
        _ => PanelLabel::Connecting,
    }
}

/// The panel's state for `call`, whose place (`call_place`) is `place`.
pub fn panel_status(call: &OwnCall, place: &str) -> PanelStatus {
    use BarTint::{Danger, Off, Ok, Warn};
    let label = label_for(call);
    let bars = match label {
        PanelLabel::Connecting | PanelLabel::Paused => [Warn; 3],
        PanelLabel::Weak => [Warn, Warn, Off],
        PanelLabel::Bad => [Danger, Off, Off],
        PanelLabel::Connected => [Ok; 3],
    };
    let ping = match label {
        PanelLabel::Connecting | PanelLabel::Paused => None,
        _ => ping_text(call.ping_ms)
            .map(|ping| tf("voice.dock.where", &[("place", ""), ("ping", &ping)])),
    };
    PanelStatus {
        label,
        bars,
        pulse: label == PanelLabel::Connecting,
        place: place.to_owned(),
        ping,
    }
}

/// The label's words (`voice.dock.*`).
pub fn label_text(label: PanelLabel) -> &'static str {
    t(match label {
        PanelLabel::Connecting => "voice.dock.connecting",
        PanelLabel::Connected => "voice.dock.connected",
        PanelLabel::Weak => "voice.dock.weak",
        PanelLabel::Bad => "voice.dock.bad",
        PanelLabel::Paused => "voice.dock.pausedLabel",
    })
}

/// The panel's label for `call`, `None` while it is idle (no panel).
pub fn label_of(call: &OwnCall) -> Option<PanelLabel> {
    (call.phase != CallPhase::Idle).then(|| label_for(call))
}

/// The link tooltip's four rows, as `(string key, value)`: ping, upload, download and packet loss. The drawing site
/// calls `t(key)` for the label (F7). An unread value is [`UNREAD`].
pub fn link_details(call: &OwnCall) -> [(&'static str, String); 4] {
    let kbps = |v: Option<u32>| {
        v.map_or_else(
            || UNREAD.to_owned(),
            |v| tf("voice.dock.details.kbps", &[("kbps", &v.to_string())]),
        )
    };
    let loss = call.loss_pct.map_or_else(
        || UNREAD.to_owned(),
        |pct| {
            tf(
                "voice.dock.details.lossValue",
                &[("pct", &format!("{:.0}", pct.max(0.0)))],
            )
        },
    );
    [
        (
            "voice.dock.details.ping",
            ping_text(call.ping_ms).unwrap_or_else(|| UNREAD.to_owned()),
        ),
        (
            "voice.dock.details.upload",
            kbps(call.rate_kbps.map(|r| r.0)),
        ),
        (
            "voice.dock.details.download",
            kbps(call.rate_kbps.map(|r| r.1)),
        ),
        ("voice.dock.details.loss", loss),
    ]
}

/// The call's own stage is the route: its voice channel, or its DM, while the call is not idle. The shell's
/// announcements read it ("Call paused." is the stage's own notice there, R9).
pub fn on_own_stage(call: &OwnCall, route: &crate::router::Route) -> bool {
    use crate::router::Route;
    if call.phase == CallPhase::Idle {
        return false;
    }
    let shown = match route {
        Route::Channel {
            channel: Some(id), ..
        }
        | Route::Dm(id) => Some(*id),
        _ => None,
    };
    shown.is_some() && shown == call.channel
}

/// When the call was first connected (R8): set when the call reaches `In` on a channel other than the last one, after
/// this tracker saw it connecting (`Joining` or `WaitingForRemove`). A rejoin or a reopen of the same channel keeps the
/// first time; a call first seen already `In` has none. Only a real leave (`Idle` with no `next`) forgets the channel.
#[derive(Clone, Debug, Default)]
pub struct ConnectedOnce {
    channel: Option<ChannelId>,
    connecting: bool,
    at: Option<Instant>,
}

impl ConnectedOnce {
    /// Reads the call's state at `now`.
    pub fn observe(&mut self, call: &OwnCall, now: Instant) {
        match call.phase {
            CallPhase::Idle if call.next.is_none() => *self = Self::default(),
            CallPhase::Idle => {}
            CallPhase::In => {
                if self.connecting && call.channel != self.channel {
                    self.at = Some(now);
                }
                self.channel = call.channel;
                self.connecting = false;
            }
            // `Joining`, `WaitingForRemove`, and any later phase, which draws as connecting.
            _ => self.connecting = true,
        }
    }

    /// How long ago the call was first connected, `None` if this tracker did not see it connect.
    pub fn since(&self, now: Instant) -> Option<Duration> {
        self.at.map(|at| now.saturating_duration_since(at))
    }
}

// ---- the timeline ---------------------------------------------------------------------------------------------------

/// What the panel's timeline reads at each frame ([`PanelLife::step`]).
#[derive(Clone, Copy, Debug)]
pub struct PanelStep {
    /// The panel is shown: [`super::dock_shown`] (R13: the call is not idle, on every route, or a rejoin is between
    /// channels).
    pub active: bool,
    /// The Bot's now-playing section is there (the music closure gave an element).
    pub music: bool,
    /// `cx.reduce_motion()`: every value is its end value at once, and an exit is not drawn.
    pub reduced: bool,
}

/// What the panel draws: the live state, or the state it last showed while its exit runs (R7).
#[derive(Clone, Debug)]
pub enum Drawn {
    Live,
    Leaving(Arc<AppState>),
}

impl PartialEq for Drawn {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Live, Self::Live) => true,
            (Self::Leaving(a), Self::Leaving(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// One frame of the panel's timeline: whether and what it draws, its clipped height, the music section's height, each
/// row's (opacity, offset down in px) for [`offset_style`], and whether anything still moves.
#[derive(Clone, Debug, PartialEq)]
pub struct PanelFrame {
    pub draw: Option<Drawn>,
    /// The clip's height, px: the panel's fraction × (`PANEL_H` + the music section's height).
    pub height: f32,
    /// The music section's height, px (its fraction × `COMPACT_H`).
    pub music: f32,
    /// The music section is drawn as an empty strip, its fill and hairline only: the music ended while it shrinks, or
    /// the panel is leaving (R7: its row comes from the live Bot state, which is gone).
    pub strip: bool,
    pub status_row: (f32, f32),
    pub action_row: (f32, f32),
    pub music_row: (f32, f32),
    /// A transition or a row is still moving: the dock asks for another frame.
    pub running: bool,
}

impl PanelFrame {
    /// The panel at rest, live, with or without its music section.
    pub fn settled(music: bool) -> Self {
        let music = if music { COMPACT_H } else { 0.0 };
        Self {
            draw: Some(Drawn::Live),
            height: m::PANEL_H + music,
            music,
            strip: false,
            status_row: STILL,
            action_row: STILL,
            music_row: STILL,
            running: false,
        }
    }
}

/// A row at rest: fully opaque, in place.
const STILL: (f32, f32) = (1.0, 0.0);

/// A fraction running from `from` to `to` from `at` over `run` on `--ease-out`; with no start it stands at `to`.
#[derive(Clone, Copy, Debug, Default)]
struct Run {
    from: f32,
    to: f32,
    at: Option<Instant>,
    run: Duration,
}

impl Run {
    fn to(from: f32, to: f32, at: Instant, run: Duration) -> Self {
        Self {
            from,
            to,
            at: Some(at),
            run,
        }
    }

    fn still(to: f32) -> Self {
        Self {
            to,
            ..Self::default()
        }
    }

    fn at(&self, now: Instant) -> f32 {
        match self.at {
            Some(at) => height_at(
                self.from,
                self.to,
                now.saturating_duration_since(at),
                self.run,
                motion::EASE_OUT,
            ),
            None => self.to,
        }
    }

    fn running(&self, now: Instant) -> bool {
        self.at
            .is_some_and(|at| now.saturating_duration_since(at) < self.run)
    }
}

/// What the status and action rows are doing. Each interruption runs from the values the rows had at that moment, as the
/// reference's CSS transitions reverse (review I1): a leave during the join fades out only what was visible, and a reopen
/// during the exit eases the rows back from where they were.
#[derive(Clone, Debug, Default)]
enum Rows {
    /// At rest: fully opaque, in place.
    #[default]
    Still,
    /// Rising in from nothing since the instant (a join): staggered, `PANEL_ROW_RISE_PX` low and clear at the start.
    In(Instant),
    /// Easing back to rest since the instant from the (status, action) values they had (a reopen during the exit).
    Back(Instant, [(f32, f32); 2]),
    /// Leaving since the instant from the (status, action) values they had (the exit).
    Out(Instant, [(f32, f32); 2]),
}

/// The panel's timeline (voice panel spec, Motion): the height's grow over `dock` and shrink over `dockOut` from wherever
/// it is (R7), the rows' staggered rise, the music section's own grow and shrink, and the exit, which keeps drawing the
/// last shown state for `dockOut` after the call ends. Pure: the dock hands it the time.
#[derive(Clone, Debug, Default)]
pub struct PanelLife {
    /// The panel's fraction (0 hidden, 1 at full height).
    height: Run,
    /// The music section's fraction.
    music_run: Run,
    rows: Rows,
    /// When the music row began to rise (music that started while the panel was shown).
    music_rows_at: Option<Instant>,
    /// The exit: when it began, and the state it draws.
    leaving: Option<(Instant, Arc<AppState>)>,
    /// The state the panel last showed live.
    last: Option<Arc<AppState>>,
    shown: bool,
    music: bool,
}

/// The time a row's entrance takes after its delay: its rise and its fade, whichever is longer.
fn row_in_run(rise: Duration) -> Duration {
    rise.max(motion::DOCK_ROW_FADE)
}

/// A row easing back to rest `t` after it started from `(opacity, offset)`: the opacity on the entrance's fade, the offset
/// on its rise, each from where it was.
fn row_back_at(t: Duration, (opacity, offset): (f32, f32)) -> (f32, f32) {
    let (faded, left) = row_in_at(t, Duration::ZERO, motion::DOCK, motion::DOCK_ROW_FADE, 1.0);
    (opacity + (1.0 - opacity) * faded, offset * left)
}

/// A row leaving `t` after it started from `(opacity, offset)`: the exit's linear fade scales what was visible, and its
/// sink carries the offset from where it was to `PANEL_ROW_RISE_PX`.
fn row_leave_at(t: Duration, (opacity, offset): (f32, f32)) -> (f32, f32) {
    let (kept, sunk) = row_out_at(t, motion::DOCK_ROW_OUT, motion::DOCK_OUT, PANEL_ROW_RISE_PX);
    (
        opacity * kept,
        offset + (PANEL_ROW_RISE_PX - offset) * sunk / PANEL_ROW_RISE_PX,
    )
}

impl PanelLife {
    /// Moves the timeline to `now` with `step` read from `state`, and gives the frame to draw.
    pub fn step(&mut self, step: PanelStep, state: &Arc<AppState>, now: Instant) -> PanelFrame {
        let fraction = self.height.at(now);
        let music = self.music_run.at(now);
        let rows = self.rows_at(now);
        if step.active {
            self.last = Some(state.clone());
            if !self.shown {
                // Open: grow from wherever the panel is. From nothing the rows rise in; drawn again during its exit, the
                // rows ease back from where they are and do not replay their rise (R7).
                self.shown = true;
                self.height = Run::to(fraction, 1.0, now, motion::DOCK);
                if self.leaving.take().is_none() && fraction == 0.0 {
                    self.rows = Rows::In(now);
                    // Music already playing grows as one panel with it (no section motion of its own).
                    self.music_run = Run::still(if step.music { 1.0 } else { 0.0 });
                    self.music_rows_at = None;
                    self.music = step.music;
                } else {
                    // Reopened during the exit: the section, frozen by the close, resumes toward what it showed (the
                    // flag did not change, so the check below would leave it standing partway).
                    let rest = if self.music { 1.0 } else { 0.0 };
                    self.music_run = Run::to(music, rest, now, motion::DOCK_OUT);
                    self.rows = if rows == [STILL; 2] {
                        Rows::Still
                    } else {
                        Rows::Back(now, rows)
                    };
                }
            }
            if step.music != self.music {
                self.music = step.music;
                if step.music {
                    self.music_run = Run::to(music, 1.0, now, motion::SLOW);
                    self.music_rows_at = Some(now);
                } else {
                    // R7: it shrinks as fill and hairline only.
                    self.music_run = Run::to(music, 0.0, now, motion::DOCK_OUT);
                    self.music_rows_at = None;
                }
            }
        } else if self.shown {
            // Close (R13: only when the call ends): shrink from the current height, the rows fading from what they show,
            // drawing the last shown state. The music section stands where it is, so its empty strip neither grows nor
            // shrinks inside the shrinking panel.
            self.shown = false;
            self.height = Run::to(fraction, 0.0, now, motion::DOCK_OUT);
            self.music_run = Run::still(music);
            self.rows = Rows::Out(now, rows);
            self.music_rows_at = None;
            self.leaving = self.last.take().map(|s| (now, s));
        }
        if self
            .leaving
            .as_ref()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) >= motion::DOCK_OUT)
        {
            self.leaving = None;
        }
        if step.reduced {
            // Every value is its end value; an exit is not drawn.
            let shown = if self.shown { 1.0 } else { 0.0 };
            let music = if self.shown && self.music { 1.0 } else { 0.0 };
            self.height = Run::still(shown);
            self.music_run = Run::still(music);
            self.rows = Rows::Still;
            self.music_rows_at = None;
            self.leaving = None;
        }
        self.frame(now)
    }

    /// The (status, action) rows' (opacity, offset) at `now`.
    fn rows_at(&self, now: Instant) -> [(f32, f32); 2] {
        let since = |at: Instant| now.saturating_duration_since(at);
        match &self.rows {
            Rows::Still => [STILL; 2],
            Rows::In(at) => [
                motion::DOCK_ROW_DELAY,
                motion::DOCK_ROW_DELAY + motion::DOCK_ROW_STAGGER,
            ]
            .map(|delay| {
                row_in_at(
                    since(*at),
                    delay,
                    motion::DOCK,
                    motion::DOCK_ROW_FADE,
                    PANEL_ROW_RISE_PX,
                )
            }),
            Rows::Back(at, from) => from.map(|row| row_back_at(since(*at), row)),
            Rows::Out(at, from) => from.map(|row| row_leave_at(since(*at), row)),
        }
    }

    /// The music row this frame would have with the section there: what the section's owner draws its row and bar at
    /// ([`super::dock`] asks before it knows whether the section is there). Moves nothing.
    pub fn music_row_ahead(
        &self,
        step: PanelStep,
        state: &Arc<AppState>,
        now: Instant,
    ) -> (f32, f32) {
        let mut ahead = self.clone();
        ahead
            .step(
                PanelStep {
                    music: true,
                    ..step
                },
                state,
                now,
            )
            .music_row
    }

    fn frame(&self, now: Instant) -> PanelFrame {
        let draw = if self.shown {
            Some(Drawn::Live)
        } else {
            self.leaving
                .as_ref()
                .map(|(_, s)| Drawn::Leaving(s.clone()))
        };
        let music = COMPACT_H * self.music_run.at(now);
        let height = self.height.at(now) * (m::PANEL_H + music);
        let since = |at: Instant| now.saturating_duration_since(at);
        let [status_row, action_row] = self.rows_at(now);
        let music_row = match self.music_rows_at {
            Some(at) => row_in_at(
                since(at),
                motion::DOCK_ROW_DELAY,
                motion::SLOW,
                motion::DOCK_ROW_FADE,
                MUSIC_ROW_RISE_PX,
            ),
            None => status_row,
        };
        let rows_running = match &self.rows {
            Rows::Still => false,
            Rows::In(at) => {
                since(*at)
                    < motion::DOCK_ROW_DELAY + motion::DOCK_ROW_STAGGER + row_in_run(motion::DOCK)
            }
            Rows::Back(at, _) => since(*at) < row_in_run(motion::DOCK),
            Rows::Out(at, _) => since(*at) < motion::DOCK_OUT,
        } || self
            .music_rows_at
            .is_some_and(|at| since(at) < motion::DOCK_ROW_DELAY + row_in_run(motion::SLOW));
        PanelFrame {
            running: draw.is_some()
                && (self.height.running(now) || self.music_run.running(now) || rows_running),
            strip: music > 0.0 && (!self.music || !self.shown),
            draw,
            height,
            music,
            status_row,
            action_row,
            music_row,
        }
    }
}

/// The connected effects (Motion, Connected) still run `since` the first connect: the label swap (`NORMAL`), the bar pop
/// (`BADGE` and two staggers) and the line (`dockEdge`), whichever ends last.
pub fn effects_running(since: Option<Duration>) -> bool {
    since.is_some_and(|t| t < effects_run())
}

fn effects_run() -> Duration {
    motion::NORMAL
        .max(motion::BADGE + motion::DOCK_BAR_STAGGER * 2)
        .max(motion::DOCK_EDGE)
}

// ---- the drawing ----------------------------------------------------------------------------------------------------

/// The panel's region (voice panel spec, Layout): `music` (the Bot's now-playing section, drawn whole by its owner, R6)
/// on top, then the status section: a 1px hairline, the status row (the link bars, the status block, noise suppression
/// and leave) and the action row (camera, share and, in a community call, the soundboard: R1, soundboard spec). As wide as the sidebar, `--surface`, no radius, no inset and no
/// band under it. `live == false` draws the same panel with inert controls (no handlers, no Tab stops): the retained
/// state of a panel that is leaving (R7). `frame` places each row and sizes the music section (an empty strip while it
/// shrinks with no music, R7); `connected` is the time since the call first connected ([`ConnectedOnce::since`]), from
/// which the live panel draws the label swap, the bar pop and the line (Motion, Connected). None of them is drawn with
/// reduced motion.
pub(super) fn draw(
    state: &AppState,
    music: Option<AnyElement>,
    live: bool,
    frame: &PanelFrame,
    connected: Option<Duration>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    #[cfg(feature = "test-hooks")]
    crate::screens::redraws::drew(
        window.window_handle().window_id(),
        crate::screens::redraws::Panel::VoicePanel,
        cx,
    );
    let call = &state.voice.call;
    let status = panel_status(call, &place_of(state));
    let reduced = cx.reduce_motion();
    let connected = connected.filter(|_| live && !reduced);
    let first_in = connected.filter(|_| status.label == PanelLabel::Connected);
    let swap = first_in
        .filter(|t| *t < motion::NORMAL)
        .map(|t| label_swap_at(t, motion::NORMAL));
    let pop = first_in.filter(|t| *t < motion::BADGE + motion::DOCK_BAR_STAGGER * 2);
    let w = super::wid(window);
    let row = div()
        .flex()
        .items_center()
        .gap(px(m::DOCK_GAP))
        .h(px(m::STATUS_ROW_H))
        .pl(px(m::PANEL_ROW_INSET))
        .min_w_0()
        .child(bars_button(
            &status,
            &state.voice.call,
            reduced,
            pop,
            live,
            window,
            cx,
        ))
        .child(status_block(state, &status, swap, live, w, cx))
        .child(controls(state, live));
    let sound = crate::screens::soundboard::picker::button_info(w, state, cx);
    let (share_focus, share_bounds) = super::dock_share(w, cx);
    let actions = div()
        .id("voice-dock-actions")
        .debug_selector(|| "voice-dock-actions".to_owned())
        .flex()
        .gap(px(m::ACTION_GAP))
        .h(px(m::ACTION_ROW_H))
        .child({
            let (on, opening) =
                super::session::camera_button(&state.voice.share, state.voice.camera_start);
            action(
                Action {
                    id: "voice-dock-camera",
                    icon: IconName::Video,
                    label: t("voice.cameraOn"),
                    on,
                    opening,
                    live,
                    ..Action::default()
                },
                |window, cx| super::toggle_share(ShareKind::Camera, window, cx),
            )
        })
        .child(action(
            Action {
                id: "voice-dock-share",
                icon: IconName::MonitorUp,
                label: t("voice.shareOn"),
                on: state.voice.share.screen,
                live,
                focus: Some(share_focus),
                bounds: Some(share_bounds),
                ..Action::default()
            },
            // Share flow: before a share it opens the share dialog; while sharing it opens "Your share" (it never stops).
            super::press_dock_share,
        ))
        // The soundboard (soundboard spec, The button): pressed while its picker is open, disabled while deafened, and
        // only in a community call.
        .children(sound.map(|b| {
            action(
                Action {
                    id: "voice-dock-soundboard",
                    icon: IconName::LayoutGrid,
                    label: t("soundboard.name"),
                    on: b.open,
                    live,
                    disabled: b.disabled,
                    focus: Some(b.focus),
                    bounds: Some(b.bounds),
                    ..Action::default()
                },
                move |window, cx| crate::screens::soundboard::picker::toggle(w, window, cx),
            )
        }));
    // Motion, Connected 3: a 1px `--ok` line draws across the status section's top hairline (the reference's `.edge` at
    // `top: -1px` inside the status section, music or not), then fades.
    let edge = connected
        .filter(|t| *t < motion::DOCK_EDGE)
        .map(|t| hairline_sweep_at(t, motion::DOCK_EDGE, motion::EASE_OUT))
        .map(|(width, opacity)| {
            div()
                .absolute()
                .top(-px(m::CONNECTED_LINE_H))
                .left_0()
                .h(px(m::CONNECTED_LINE_H))
                .w(gpui::relative(width))
                .bg(color::OK)
                .opacity(opacity)
                .debug_selector(|| "voice-dock-line".to_owned())
        });
    // The status section is the panel at rest: its hairline, paddings and two rows make `PANEL_H` (95px).
    let section = div()
        .debug_selector(|| "voice-dock-status".to_owned())
        .relative()
        .flex()
        .flex_col()
        .flex_none()
        .h(px(m::PANEL_H))
        .gap(px(m::DOCK_GAP))
        .pt(px(m::PANEL_PAD_Y))
        .pb(px(m::PANEL_PAD_Y))
        .px(px(m::PANEL_PAD_X))
        .border_t_1()
        .border_color(color::HAIRLINE)
        .min_w_0()
        .child(offset_style(row, frame.status_row.0, frame.status_row.1))
        .child(offset_style(
            actions,
            frame.action_row.0,
            frame.action_row.1,
        ))
        .children(edge);
    let music = if frame.strip {
        Some(music_strip(frame.music).into_any_element())
    } else {
        music.map(|el| music_section(el, frame))
    };
    // VoiceDock.tsx: `role="region" aria-label="voice controls"`.
    div()
        .id("voice-dock-region")
        .landmark(Role::Region, t("voice.dock.region"))
        .flex()
        .flex_col()
        .w_full()
        .min_w_0()
        .bg(color::SURFACE)
        .children(music)
        .child(section)
        // Seasonal effects: the panel's top edge is a ledge, square as the panel is (no corner radius).
        .child(dilla_desktop_ui::ledge::ledge(
            dilla_desktop_ui::ledge::LedgeKind::VoicePanel,
            dilla_desktop_ui::ledge::LedgeShape::Rounded(gpui::Pixels::ZERO),
            px(LEDGE_ROOM),
            0,
        ))
        .into_any_element()
}

/// The free room above the panel's top edge that its ledge reports (the user panel's last row above it is not room).
const LEDGE_ROOM: f32 = 12.0;

/// The music section as its owner draws it (R6: its fill, hairline and row, which it draws at `frame.music_row`, the dock
/// handing it that row), clipped to `frame.music` while it grows in (Motion, Now playing). At full height it is the
/// owner's element as it is.
fn music_section(el: AnyElement, frame: &PanelFrame) -> AnyElement {
    if frame.music >= COMPACT_H {
        return el;
    }
    clipped_height(el, frame.music).w_full().into_any_element()
}

/// The music section's box with nothing in it, `height` px tall: its fill and top hairline (R7: a music section that
/// ended, or one on a leaving panel, shrinks as fill only).
fn music_strip(height: f32) -> gpui::Div {
    div()
        .flex_none()
        .w_full()
        .h(px(height))
        .bg(color::SURFACE)
        .border_t_1()
        .border_color(color::HAIRLINE)
}

/// The place the panel names: the call's [`super::call_place`], or while a rejoin passes through `Idle` (F2) the channel
/// it is about to join.
fn place_of(state: &AppState) -> String {
    super::call_place(state)
        .or_else(|| {
            let next = state.voice.call.next?;
            state.channel(next).map(|c| c.name.clone()).or_else(|| {
                let dm = state.dms.get(next)?;
                let name = crate::screens::dms::names::dm_title(state, dm);
                Some(tf("call.where", &[("name", &name)]))
            })
        })
        .unwrap_or_default()
}

/// A bar's colour (the spec's states table; `#2A3038` is `TRACK_OFF`).
fn bar_color(tint: BarTint) -> Hsla {
    match tint {
        BarTint::Ok => color::OK,
        BarTint::Warn => color::WARN,
        BarTint::Danger => color::DANGER,
        BarTint::Off => color::TRACK_OFF,
    }
}

/// The label's colour: `--ok` while connected, `--danger` when bad, else `--warn`.
fn label_color(label: PanelLabel) -> Hsla {
    match label {
        PanelLabel::Connected => color::OK,
        PanelLabel::Bad => color::DANGER,
        PanelLabel::Connecting | PanelLabel::Weak | PanelLabel::Paused => color::WARN,
    }
}

/// The link bars (spec, Link bars): three bars in a 16x14 box, bottom aligned, tinted by the state. While connecting they
/// pulse as the equaliser does (`bar_scale` on a `dockPulse` beat, one animation for the three, at [`EQUALISER_FPS`]);
/// with reduced motion they stand at full height. `pop` is the time since the call first connected while the bars still
/// pop (Motion, Connected 2: each from the bottom, `BADGE` long, `dockBarStagger` after the one before). Drawn, not an
/// icon; a reader hears the label instead.
fn link_bars(status: &PanelStatus, reduced: bool, pop: Option<Duration>) -> AnyElement {
    let tints = status.bars.map(bar_color);
    let bars = move |scale: [f32; 3]| {
        div()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(m::LINK_BAR_GAP))
            .w(px(m::LINK_BARS_W))
            .h(px(m::LINK_BARS_H))
            .children((0..3).map(|i| {
                div()
                    .flex_none()
                    .w(px(m::LINK_BAR_W))
                    .h(px(m::LINK_BAR_HEIGHTS[i] * scale[i]))
                    .rounded(px(m::LINK_BAR_RADIUS))
                    .bg(tints[i])
            }))
    };
    if let Some(t) = pop.filter(|_| !reduced) {
        let stagger = motion::DOCK_BAR_STAGGER;
        return bars(
            [0u32, 1, 2]
                .map(|i| bar_pop_at(after(t, stagger * i), motion::BADGE, motion::EASE_OUT)),
        )
        .into_any_element();
    }
    if !status.pulse || reduced {
        return bars([1.0; 3]).into_any_element();
    }
    let beat = motion::DOCK_PULSE;
    bars([1.0; 3])
        .with_animation(
            "voice-dock-pulse",
            Animation::new(beat).repeat().with_max_fps(EQUALISER_FPS),
            move |_, delta| bars([0, 1, 2].map(|i| bar_scale(beat.mul_f32(delta), beat, i))),
        )
        .into_any_element()
}

/// The status block (spec, Status block): the label over the place line, as the button that opens the call
/// (`voice-dock-name`, Jonas 2026-12-04: Enter and Space press it, "open the call in {where}"). It has no tooltip: the
/// connection details (R3: the rates live there only) are the signal bars' ([`bars_button`]).
fn status_block(
    state: &AppState,
    status: &PanelStatus,
    swap: Option<LabelSwap>,
    live: bool,
    w: WindowId,
    cx: &mut App,
) -> AnyElement {
    let call = &state.voice.call;
    // The place line: the place (cut with an ellipsis) and the ping suffix, which never shrinks (R10). The quality is in
    // the bars and the label; the line is always `--fg-2`.
    let mut stats = div()
        .id("voice-dock-stats")
        .debug_selector(|| "voice-dock-stats".to_owned())
        .flex()
        .min_w_0()
        .child(
            line(
                status.place.clone(),
                text::META,
                m::PANEL_LINE_H,
                color::FG_2,
            )
            .ellipsis(),
        )
        .children(status.ping.clone().map(|ping| {
            line(ping, text::META, m::PANEL_LINE_H, color::FG_2).probe("voice-dock-ping")
        }));
    // Its spoken sentence once the call is in and both the ping and the loss are read (never announced).
    if let (CallPhase::In, Some(ms), Some(loss), false) =
        (call.phase, call.ping_ms, call.loss_pct, call.paused())
    {
        stats = stats.a11y(
            Role::Label,
            super::link_spoken(ms, link_quality(ms, loss), call.rate_kbps),
        );
    }
    let label_line = |label: PanelLabel| {
        line(
            label_text(label),
            text::UI,
            m::PANEL_LINE_H,
            label_color(label),
        )
        .weight(font::WEIGHT_LABEL)
        .ellipsis()
    };
    // Motion, Connected 1: during the swap "Connecting…" and "Voice connected" are stacked in the label's line box, the
    // one rising out as the other rises in.
    let label = match swap {
        None => label_line(status.label).into_any_element(),
        Some(s) => {
            let layer = |el: AnyElement, opacity: f32, offset: f32| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .child(offset_style(div().min_w_0().child(el), opacity, offset))
            };
            div()
                .relative()
                .h(px(m::PANEL_LINE_H))
                .min_w_0()
                .child(layer(
                    label_line(PanelLabel::Connecting)
                        .probe("voice-dock-label-out")
                        .into_any_element(),
                    s.out_opacity,
                    s.out_offset,
                ))
                .child(layer(
                    label_line(status.label).into_any_element(),
                    s.in_opacity,
                    s.in_offset,
                ))
                .into_any_element()
        }
    };
    // "open the call in {where}": the room (a DM's name), not the panel's "the call with {name}".
    let open_label = tf(
        "nav.call.open",
        &[("where", &super::call_room(state).unwrap_or_default())],
    );
    let mut block = div()
        .id("voice-dock-name")
        .debug_selector(|| "voice-dock-name".into())
        .a11y(Role::Button, open_label)
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .rounded(radius::MD)
        .child(label)
        .child(stats);
    if live {
        if super::ui_of(w, cx).is_some_and(|ui| ui.dock_name_focus.is_none()) {
            let handle = cx.focus_handle().tab_stop(true);
            super::ui_mut(w, cx).dock_name_focus = Some(handle);
        }
        if let Some(focus) = super::ui_of(w, cx).and_then(|ui| ui.dock_name_focus.clone()) {
            block = block.track_focus(&focus);
        }
        block = block
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .on_click(|_, window, cx| super::open_call(super::wid(window), cx))
            // Enter and Space press it (handled here, so the key-up does not press it again). A key repeat is not a
            // press: a held key opens the call once.
            .on_key_down(|e: &gpui::KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                if matches!(k.key.as_str(), "enter" | "space") && !k.modifiers.modified() {
                    cx.stop_propagation();
                    if !e.is_held {
                        super::open_call(super::wid(window), cx);
                    }
                }
            });
    }
    block.into_any_element()
}

/// The signal bars as a button (connection statistics spec, "The bars as a button"): `voice-dock-bars`, "Connection
/// details", 24x24 with the bars centred and a -4px side margin, so the bars and the status row stay where they were. A
/// press (click, Enter, Space) toggles the statistics; hover and the keyboard focus fill it `SURFACE_HI` (the focus
/// draws the ring too), and while the statistics are open it keeps that fill with a 1px `HAIRLINE_2` edge. Its tooltip
/// is the connection details with "Press for more" under them, shown on hover and on the keyboard's focus and not while
/// the statistics are open. An inert panel (R7) draws the bars alone: no button, focus, handlers or tooltip.
fn bars_button(
    status: &PanelStatus,
    call: &OwnCall,
    reduced: bool,
    pop: Option<Duration>,
    live: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = super::wid(window);
    let bars = link_bars(status, reduced, pop);
    if !live {
        return bars;
    }
    let open = super::stats::is_open(w, cx);
    let mut button = div()
        .id("voice-dock-bars")
        .debug_selector(|| "voice-dock-bars".to_owned())
        .a11y(Role::Button, t("voice.stats.bars"))
        .aria_expanded(open)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(m::BARS_BUTTON))
        .rounded(radius::MD)
        .cursor_pointer()
        .hover(|s| s.bg(color::SURFACE_HI))
        .focus_visible(|s| s.bg(color::SURFACE_HI).shadow(focus_ring()))
        .when(open, |b| {
            b.bg(color::SURFACE_HI)
                .border_1()
                .border_color(color::HAIRLINE_2)
        })
        .child(
            div()
                .debug_selector(|| "voice-dock-bars-glyph".to_owned())
                .flex_none()
                .child(bars),
        )
        // Where the button is, so a press on it is its own toggle and not "a press outside" the statistics.
        .child(super::stats::record_bounds(
            super::ui_of(w, cx).map(|ui| ui.stats.bars_bounds.clone()),
        ))
        // The automation interface finds the button by name.
        .child(super::stats::bounds("voice-dock-bars"));
    if super::ui_of(w, cx).is_some_and(|ui| ui.dock_bars_focus.is_none()) {
        let handle = cx.focus_handle().tab_stop(true);
        super::ui_mut(w, cx).dock_bars_focus = Some(handle);
    }
    let mut focused = false;
    if let Some(focus) = super::ui_of(w, cx).and_then(|ui| ui.dock_bars_focus.clone()) {
        focused = focus.is_focused(window);
        button = button.track_focus(&focus);
    }
    let button = button
        .on_click(|_, window, cx| {
            cx.stop_propagation();
            super::stats::toggle(super::wid(window), window, cx);
        })
        // Enter and Space press it (handled here, so the key-up does not press it again). A key repeat is not a press.
        .on_key_down(|e: &gpui::KeyDownEvent, window, cx| {
            let k = &e.keystroke;
            if matches!(k.key.as_str(), "enter" | "space") && !k.modifiers.modified() {
                cx.stop_propagation();
                if !e.is_held {
                    super::stats::toggle(super::wid(window), window, cx);
                }
            }
        });
    let rows = link_details(call)
        .into_iter()
        .map(|(key, value)| (SharedString::from(t(key)), SharedString::from(value)))
        .collect();
    div()
        .flex()
        .flex_none()
        .mx(-px(m::BARS_BUTTON_BLEED))
        .child(
            WithTooltip::new("voice-dock-details", "", &[], button)
                .rows(rows)
                .footer(SharedString::from(t("voice.stats.more")))
                .focus(focused)
                .hidden(open),
        )
        .into_any_element()
}

/// The status row's controls, 2px apart: noise suppression (R2: pressed while not Off, the accent glyph alone), then
/// leave (unchanged).
fn controls(state: &AppState, live: bool) -> impl IntoElement {
    let noise_on = state.voice_prefs.values.noise != NoisePreference::Off;
    let mut noise = IconButton::new(
        "voice-dock-noise-b",
        IconName::AudioLines,
        t("voice.dock.noise"),
    )
    .size(IconButtonSize::S28)
    .pressed(noise_on)
    .pressed_mark(false);
    let mut leave = IconButton::new("voice-leave-b", IconName::PhoneOff, t("voice.leave"))
        .size(IconButtonSize::S28)
        .danger(true);
    if live {
        noise = noise.on_click(|_, window, cx| toggle_noise(super::wid(window), cx));
        leave = leave.on_click(|_, window, cx| super::leave(super::wid(window), cx));
    } else {
        noise = noise.tab_stop(false);
        leave = leave.tab_stop(false);
    }
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(m::DOCK_CONTROLS_GAP))
        .child(tracked_box("voice-dock-noise", noise))
        .child(tracked_box("voice-leave", leave))
}

/// R2, R4: the noise button's press, through `w`'s client: Off when noise suppression is on, else the last mode that was
/// not Off. The saved values are published and the call applies them live, as a change in Voice settings does. Without a
/// client it does nothing. Nothing is logged.
fn toggle_noise(w: WindowId, cx: &mut App) {
    let Some(client) = super::client_of(w, cx) else {
        return;
    };
    let prefs = client.voice_prefs();
    let next = prefs.values().noise_toggled();
    // A refused write keeps the old mode, which the button still shows.
    let _ = prefs.set(Setting::Noise(next));
    cx.refresh_windows();
}

/// What one button of the action row draws.
struct Action {
    id: &'static str,
    icon: IconName,
    label: &'static str,
    on: bool,
    opening: bool,
    live: bool,
    disabled: bool,
    /// The button's own focus handle, for a control that hands focus back to it (the soundboard's picker).
    focus: Option<gpui::FocusHandle>,
    /// Where its bounds go as it is drawn (a press on it is not a press outside its popover).
    bounds: Option<Rc<Cell<Option<gpui::Bounds<gpui::Pixels>>>>>,
}

impl Default for Action {
    fn default() -> Self {
        Self {
            id: "",
            icon: IconName::Video,
            label: "",
            on: false,
            opening: false,
            live: false,
            disabled: false,
            focus: None,
            bounds: None,
        }
    }
}

/// One button of the action row (R1, R5): an equal share of the row, `--surface-hi` with the `--fg-strong` glyph when off,
/// `--accent-soft` with the `--accent` glyph when `on`, `hoverAction` and `--fg` under the pointer; a toggle that reports
/// pressed. While `opening` (its share still on its way up, "camera on takes forever", 2026-12-12) it is drawn on with its
/// glyph dimmed, so the press shows at once. A press calls `on_press` (camera and share call `toggle_share` as the DM call
/// toolbar does, which refuses a start outside a live call itself); a disabled button is dimmed and takes no press.
fn action(a: Action, on_press: impl Fn(&mut Window, &mut App) + 'static) -> impl IntoElement {
    let Action {
        id,
        icon,
        label,
        on,
        opening,
        live,
        disabled,
        focus,
        bounds,
    } = a;
    let (bg, fg) = if on {
        (color::ACCENT_SOFT, color::ACCENT)
    } else {
        (color::SURFACE_HI, color::FG_STRONG)
    };
    let mut button = div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .relative()
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .justify_center()
        .h(px(m::ACTION_ROW_H))
        .rounded(radius::MD)
        .bg(bg)
        .group(id)
        .a11y(Role::Button, label)
        .toggled(on)
        // The glyph is tinted on the svg itself (an svg does not inherit the text colour); under the pointer an off
        // button's glyph turns `--fg` with its fill (the group's hover).
        .child({
            let glyph = svg()
                .path(icon.path())
                .size(px(m::ACTION_GLYPH))
                .flex_none()
                .text_color(fg);
            let glyph = if opening || disabled {
                glyph.opacity(dilla_desktop_ui::metrics::OPACITY_DISABLED)
            } else {
                glyph
            };
            if live && !on && !disabled {
                glyph.group_hover(id, |s| s.text_color(color::FG))
            } else {
                glyph
            }
        });
    if let Some(bounds) = bounds {
        button = button.child(
            gpui::canvas(move |b, _, _| bounds.set(Some(b)), |_, _, _, _| {})
                .absolute()
                .size_full(),
        );
    }
    if !live {
        return button;
    }
    if disabled {
        return button.node_props(|n| n.set_disabled());
    }
    let button = if on {
        button
    } else {
        button.hover(|s| s.bg(color::HOVER_ACTION))
    };
    let button = match &focus {
        Some(f) => button.track_focus(f),
        None => button.tab_index(0),
    };
    let on_press = Rc::new(on_press);
    let key_press = on_press.clone();
    let has_focus = focus.is_some();
    button
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .tooltip(tooltip(label, &[]))
        .tooltip_show_delay(SHOW_DELAY)
        .on_click(move |_, window, cx| on_press(window, cx))
        // A button with its own focus handle takes Enter and Space itself, on the key down (so the key up does not press
        // it again, and a held key's repeat does not either).
        .on_key_down(move |e: &gpui::KeyDownEvent, window, cx| {
            let k = &e.keystroke;
            if has_focus && matches!(k.key.as_str(), "enter" | "space") && !k.modifiers.modified() {
                cx.stop_propagation();
                if !e.is_held {
                    key_press(window, cx);
                }
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOUNGE: ChannelId = ChannelId([9; 16]);

    fn call(phase: CallPhase, ping_ms: Option<u32>, loss_pct: Option<f32>, error: bool) -> OwnCall {
        OwnCall {
            phase,
            channel: Some(LOUNGE),
            ping_ms,
            loss_pct,
            error: error.then(|| "E_EPOCH".to_owned()),
            ..OwnCall::default()
        }
    }

    fn row(c: &OwnCall) -> (PanelLabel, [BarTint; 3], bool, Option<String>) {
        let s = panel_status(c, "Lounge");
        assert_eq!(s.place, "Lounge");
        (s.label, s.bars, s.pulse, s.ping)
    }

    #[test]
    fn each_state_has_its_label_bars_and_line() {
        use BarTint::{Danger, Off, Ok, Warn};
        use PanelLabel::*;
        for phase in [CallPhase::Joining, CallPhase::WaitingForRemove] {
            assert_eq!(
                row(&call(phase, Some(3), Some(0.0), false)),
                (Connecting, [Warn; 3], true, None),
                "{phase:?}"
            );
        }
        assert_eq!(
            row(&call(CallPhase::In, Some(3), Some(0.0), true)),
            (Paused, [Warn; 3], false, None)
        );
        assert_eq!(
            row(&call(CallPhase::In, Some(248), Some(0.0), false)),
            (Weak, [Warn, Warn, Off], false, Some(" · 248 ms".to_owned()))
        );
        assert_eq!(
            row(&call(CallPhase::In, Some(40), Some(9.0), false)),
            (Bad, [Danger, Off, Off], false, Some(" · 40 ms".to_owned()))
        );
        assert_eq!(
            row(&call(CallPhase::In, Some(3), Some(0.0), false)),
            (Connected, [Ok; 3], false, Some(" · 3 ms".to_owned()))
        );
        // A ping without a loss is not judged yet: connected, with the ping.
        assert_eq!(
            row(&call(CallPhase::In, Some(400), None, false)),
            (Connected, [Ok; 3], false, Some(" · 400 ms".to_owned()))
        );
        assert_eq!(label_text(Connecting), "Connecting…");
        assert_eq!(label_text(Connected), "Voice connected");
        assert_eq!(label_text(Weak), "Weak connection");
        assert_eq!(label_text(Bad), "Bad connection");
        assert_eq!(label_text(Paused), "Call paused");
        assert_eq!(label_of(&OwnCall::default()), None);
        assert_eq!(
            label_of(&call(CallPhase::In, Some(248), Some(0.0), false)),
            Some(Weak)
        );
    }

    #[test]
    fn the_line_is_the_place_alone_before_a_ping() {
        let s = panel_status(&call(CallPhase::In, None, None, false), "Lounge");
        assert_eq!(s.label, PanelLabel::Connected);
        assert_eq!(s.ping, None);
        assert_eq!(s.place, "Lounge");
    }

    #[test]
    fn the_where_string_starts_with_the_place() {
        let line = tf("voice.dock.where", &[("place", "PLACE"), ("ping", "9 ms")]);
        assert!(line.starts_with("PLACE"), "{line}");
    }

    #[test]
    fn the_tooltip_says_dash_for_an_unread_value() {
        let fresh = call(CallPhase::In, None, None, false);
        let details = link_details(&fresh);
        assert_eq!(
            details.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            [
                "voice.dock.details.ping",
                "voice.dock.details.upload",
                "voice.dock.details.download",
                "voice.dock.details.loss"
            ]
        );
        for (key, value) in &details {
            assert_eq!(value, "—", "{key}");
            assert!(!t(key).is_empty(), "{key}");
        }
        let read = OwnCall {
            rate_kbps: Some((2, 56)),
            ..call(CallPhase::In, Some(3), Some(0.0), false)
        };
        assert_eq!(
            link_details(&read).map(|(_, v)| v),
            ["3 ms", "2 kb/s", "56 kb/s", "0 %"].map(str::to_owned)
        );
    }

    #[test]
    fn the_own_stage_is_the_call_s_channel_or_dm() {
        use crate::router::Route;
        let community = dilla_client::state::CommunityId([1; 16]);
        let in_call = call(CallPhase::In, None, None, false);
        let stage = Route::Channel {
            community,
            channel: Some(LOUNGE),
        };
        assert!(on_own_stage(&in_call, &stage));
        assert!(!on_own_stage(&OwnCall::default(), &stage));
        assert!(!on_own_stage(
            &in_call,
            &Route::Channel {
                community,
                channel: None
            }
        ));
        assert!(!on_own_stage(&in_call, &Route::Dm(ChannelId([2; 16]))));
        assert!(on_own_stage(&in_call, &Route::Dm(LOUNGE)));
        assert!(!on_own_stage(&in_call, &Route::Activity));
    }

    fn at(phase: CallPhase, next: Option<ChannelId>) -> OwnCall {
        OwnCall {
            phase,
            channel: (phase != CallPhase::Idle).then_some(LOUNGE),
            next,
            ..OwnCall::default()
        }
    }

    #[test]
    fn connecting_then_in_is_first_connected_once() {
        let t0 = Instant::now();
        let mut once = ConnectedOnce::default();
        once.observe(&at(CallPhase::Joining, None), t0);
        assert_eq!(once.since(t0), None);
        once.observe(&at(CallPhase::In, None), t0);
        assert_eq!(
            once.since(t0 + Duration::from_secs(1)),
            Some(Duration::from_secs(1))
        );
        once.observe(&at(CallPhase::In, None), t0 + Duration::from_secs(2));
        assert_eq!(
            once.since(t0 + Duration::from_secs(3)),
            Some(Duration::from_secs(3)),
            "a second In keeps t0"
        );
    }

    /// Review Focus 4, R8: a rejoin of the same channel is not a first connect.
    #[test]
    fn a_rejoin_after_a_connect_is_not_first_connected() {
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(5);
        let mut once = ConnectedOnce::default();
        once.observe(&at(CallPhase::Joining, None), t0);
        once.observe(&at(CallPhase::In, None), t0);
        once.observe(
            &at(CallPhase::Idle, Some(LOUNGE)),
            t0 + Duration::from_secs(1),
        );
        once.observe(
            &at(CallPhase::WaitingForRemove, None),
            t0 + Duration::from_secs(2),
        );
        once.observe(&at(CallPhase::In, None), t1);
        assert_eq!(once.since(t1), Some(t1 - t0));
    }

    #[test]
    fn a_call_already_in_when_first_seen_is_not_first_connected() {
        let t0 = Instant::now();
        let mut once = ConnectedOnce::default();
        once.observe(&at(CallPhase::In, None), t0);
        assert_eq!(once.since(t0), None);
        // Its rejoin is not a first connect either (R8).
        once.observe(&at(CallPhase::WaitingForRemove, None), t0);
        once.observe(&at(CallPhase::In, None), t0);
        assert_eq!(once.since(t0), None);
    }

    #[test]
    fn a_real_leave_forgets_the_channel() {
        let t0 = Instant::now();
        let t2 = t0 + Duration::from_secs(9);
        let mut once = ConnectedOnce::default();
        once.observe(&at(CallPhase::Joining, None), t0);
        once.observe(&at(CallPhase::In, None), t0);
        once.observe(&at(CallPhase::Idle, None), t0 + Duration::from_secs(1));
        assert_eq!(once.since(t0 + Duration::from_secs(1)), None);
        once.observe(&at(CallPhase::Joining, None), t0 + Duration::from_secs(2));
        once.observe(&at(CallPhase::In, None), t2);
        assert_eq!(once.since(t2), Some(Duration::ZERO));
    }

    // ---- the timeline (Task 7) ----------------------------------------------------------------------------------------

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    fn on(music: bool) -> PanelStep {
        PanelStep {
            active: true,
            music,
            reduced: false,
        }
    }

    const OFF: PanelStep = PanelStep {
        active: false,
        music: false,
        reduced: false,
    };

    fn reduced(step: PanelStep) -> PanelStep {
        PanelStep {
            reduced: true,
            ..step
        }
    }

    fn st() -> Arc<AppState> {
        Arc::new(AppState::default())
    }

    #[test]
    fn a_join_grows_the_panel_and_staggers_its_rows() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        let first = life.step(on(false), &s, t0);
        assert_eq!(first.height, 0.0);
        assert_eq!(first.draw, Some(Drawn::Live));
        let hidden = (0.0, PANEL_ROW_RISE_PX);
        for t in [0, 30, 59] {
            assert_eq!(
                life.step(on(false), &s, t0 + ms(t)).status_row,
                hidden,
                "status at {t}ms"
            );
        }
        for t in [0, 60, 109] {
            assert_eq!(
                life.step(on(false), &s, t0 + ms(t)).action_row,
                hidden,
                "actions at {t}ms"
            );
        }
        let moving = life.step(on(false), &s, t0 + ms(80));
        assert!(moving.status_row.0 > 0.0 && moving.status_row.1 < PANEL_ROW_RISE_PX);
        let mid = life.step(on(false), &s, t0 + motion::DOCK / 2);
        assert_eq!(
            mid.height,
            m::PANEL_H * height_at(0.0, 1.0, motion::DOCK / 2, motion::DOCK, motion::EASE_OUT)
        );
        assert_eq!(
            life.step(on(false), &s, t0 + motion::DOCK).height,
            m::PANEL_H
        );
        let done = life.step(on(false), &s, t0 + ms(1000));
        assert_eq!((done.status_row, done.action_row), (STILL, STILL));
    }

    /// Review Focus 1, R7: a leave mid-grow shrinks from where the panel is.
    #[test]
    fn a_leave_mid_grow_shrinks_from_the_current_height() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(false), &s, t0);
        let before = life.step(on(false), &s, t0 + ms(100)).height;
        assert!(before > 0.0 && before < m::PANEL_H);
        let at_leave = life.step(OFF, &s, t0 + ms(100));
        assert_eq!(at_leave.height, before);
        assert!(matches!(at_leave.draw, Some(Drawn::Leaving(_))));
        let mut last = before;
        for t in (110..100 + 220).step_by(10) {
            let f = life.step(OFF, &s, t0 + ms(t));
            assert!(f.height <= last, "shrinks at {t}ms");
            assert!(matches!(f.draw, Some(Drawn::Leaving(_))));
            last = f.height;
        }
        let gone = life.step(OFF, &s, t0 + ms(100) + motion::DOCK_OUT);
        assert_eq!((gone.height, gone.draw), (0.0, None));
    }

    /// Review I1: a leave during the join fades the rows out from what they show; nothing brightens.
    #[test]
    fn a_leave_mid_join_fades_the_rows_from_where_they_are() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(false), &s, t0);
        let before = life.step(on(false), &s, t0 + ms(100));
        assert_eq!(before.action_row.0, 0.0, "the action row has not started");
        assert!(before.status_row.0 > 0.0 && before.status_row.0 < 1.0);
        let at_leave = life.step(OFF, &s, t0 + ms(100));
        assert_eq!(
            (at_leave.status_row, at_leave.action_row),
            (before.status_row, before.action_row),
            "the rows are continuous at the leave"
        );
        for t in (100..=100 + 220).step_by(5) {
            let f = life.step(OFF, &s, t0 + ms(t));
            if f.draw.is_none() {
                break;
            }
            assert_eq!(f.action_row.0, 0.0, "the action row stays clear at {t}ms");
            assert!(
                f.status_row.0 <= before.status_row.0,
                "the status row never brightens at {t}ms"
            );
            assert!(f.status_row.1 >= before.status_row.1 && f.status_row.1 <= PANEL_ROW_RISE_PX);
        }
    }

    /// Ruling 3: a leave while the music section grows freezes it; its empty strip does not grow inside the exit.
    #[test]
    fn a_leave_freezes_a_growing_music_section() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(false), &s, t0);
        life.step(on(false), &s, t0 + ms(1000));
        life.step(on(true), &s, t0 + ms(1000));
        let t1 = t0 + ms(1100);
        let growing = life.step(on(true), &s, t1).music;
        assert!(growing > 0.0 && growing < COMPACT_H);
        for t in (0..220).step_by(10) {
            let f = life.step(OFF, &s, t1 + ms(t));
            assert_eq!((f.music, f.strip), (growing, true), "frozen at {t}ms");
        }
    }

    /// Final review minor 1: the call comes back during the exit with the music flag unchanged; the section the close froze
    /// partway resumes and reaches its full height, and does not stand there.
    #[test]
    fn a_reopen_resumes_a_music_section_the_leave_froze() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(false), &s, t0);
        life.step(on(false), &s, t0 + ms(1000));
        life.step(on(true), &s, t0 + ms(1000));
        let t1 = t0 + ms(1100);
        let frozen = life.step(on(true), &s, t1).music;
        assert!(frozen > 0.0 && frozen < COMPACT_H);
        life.step(OFF, &s, t1);
        let t2 = t1 + ms(50);
        life.step(on(true), &s, t2);
        let end = life.step(on(true), &s, t2 + motion::SLOW);
        assert_eq!(end.music, COMPACT_H, "the section reaches its height");
    }

    /// The row the section's owner is handed before the dock knows whether the section is there: the status row's on a
    /// join with music already playing, the music row's own rise for music that starts in a call.
    #[test]
    fn the_music_row_ahead_is_the_row_the_frame_gives() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        assert_eq!(
            life.music_row_ahead(on(false), &s, t0),
            (0.0, PANEL_ROW_RISE_PX)
        );
        life.step(on(true), &s, t0);
        let t = t0 + ms(200);
        assert_eq!(
            life.music_row_ahead(on(false), &s, t),
            life.clone().step(on(true), &s, t).music_row
        );
        let mut plain = PanelLife::default();
        plain.step(on(false), &s, t0);
        plain.step(on(false), &s, t0 + ms(1000));
        assert_eq!(
            plain.music_row_ahead(on(false), &s, t0 + ms(1000)),
            (0.0, MUSIC_ROW_RISE_PX),
            "music starting in a call rises on its own"
        );
        assert!(
            !plain.step(on(false), &s, t0 + ms(1000)).running,
            "the peek moved nothing"
        );
    }

    /// Review Focus 2: music that starts during the grow adds its height on top, and moves no other row.
    #[test]
    fn music_during_the_grow_adds_its_height_on_top() {
        let (t0, s) = (Instant::now(), st());
        let (mut life, mut plain) = (PanelLife::default(), PanelLife::default());
        life.step(on(false), &s, t0);
        plain.step(on(false), &s, t0);
        for t in (10..1000).step_by(10) {
            let music = t >= 150;
            let f = life.step(on(music), &s, t0 + ms(t));
            let p = plain.step(on(false), &s, t0 + ms(t));
            assert_eq!(f.status_row, p.status_row, "the status row at {t}ms");
            assert_eq!(f.action_row, p.action_row, "the action row at {t}ms");
            if t == 150 {
                assert_eq!(f.music, 0.0);
                assert_eq!(f.music_row, (0.0, MUSIC_ROW_RISE_PX));
            }
        }
        let f = life.step(on(true), &s, t0 + motion::DOCK + motion::SLOW);
        assert_eq!((f.height, f.music), (m::PANEL_H + COMPACT_H, COMPACT_H));
        assert_eq!(f.height, 153.0);
        let mut again = PanelLife::default();
        again.step(on(false), &s, t0);
        again.step(on(true), &s, t0 + ms(150));
        let row = again.step(on(true), &s, t0 + ms(250)).music_row;
        assert_eq!(
            row,
            row_in_at(
                ms(100),
                motion::DOCK_ROW_DELAY,
                motion::SLOW,
                motion::DOCK_ROW_FADE,
                MUSIC_ROW_RISE_PX
            )
        );
    }

    #[test]
    fn music_already_playing_grows_as_one_153px_panel() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        assert_eq!(life.step(on(true), &s, t0).height, 0.0);
        for t in (0..500).step_by(20) {
            let f = life.step(on(true), &s, t0 + ms(t));
            assert_eq!(f.music, COMPACT_H, "no section motion of its own at {t}ms");
            assert_eq!(
                f.music_row, f.status_row,
                "it shares the status row's rise at {t}ms"
            );
            let frac = height_at(0.0, 1.0, ms(t), motion::DOCK, motion::EASE_OUT);
            assert_eq!(f.height, frac * (m::PANEL_H + COMPACT_H));
        }
        assert_eq!(life.step(on(true), &s, t0 + motion::DOCK).height, 153.0);
    }

    /// The music ending shrinks its section over `dockOut`, drawn as an empty strip (R7).
    #[test]
    fn music_that_ends_shrinks_as_an_empty_strip() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(true), &s, t0);
        let t1 = t0 + ms(1000);
        assert!(!life.step(on(true), &s, t1).strip);
        let f = life.step(on(false), &s, t1);
        assert_eq!((f.music, f.strip), (COMPACT_H, true));
        let mid = life.step(on(false), &s, t1 + motion::DOCK_OUT / 2);
        assert!(mid.music > 0.0 && mid.music < COMPACT_H && mid.strip);
        let end = life.step(on(false), &s, t1 + motion::DOCK_OUT);
        assert_eq!((end.music, end.strip, end.height), (0.0, false, m::PANEL_H));
    }

    /// Review Focus 4, R7 (with ruling 4): drawn again during its exit, the panel grows from where it is, and the rows ease
    /// back from where they were; they never replay their rise from clear.
    #[test]
    fn a_reopen_during_the_exit_grows_from_the_current_height_and_eases_its_rows_back() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(false), &s, t0);
        let t1 = t0 + ms(1000);
        life.step(on(false), &s, t1);
        life.step(OFF, &s, t1);
        let leaving = life.step(OFF, &s, t1 + ms(50));
        assert!(leaving.height > 0.0 && leaving.height < m::PANEL_H);
        assert!(leaving.status_row.0 > 0.0 && leaving.status_row.0 < 1.0);
        let back = life.step(on(false), &s, t1 + ms(50));
        assert_eq!(
            (back.height, back.draw.clone()),
            (leaving.height, Some(Drawn::Live))
        );
        assert_eq!(
            (back.status_row, back.action_row),
            (leaving.status_row, leaving.action_row),
            "the rows are continuous at the reopen"
        );
        let mut last = back.status_row;
        for t in (60..1000).step_by(10) {
            let f = life.step(on(false), &s, t1 + ms(t));
            assert!(
                f.status_row.0 >= last.0,
                "the status row only brightens at {t}ms"
            );
            assert!(f.status_row.1 <= last.1, "and only rises at {t}ms");
            assert_eq!(f.status_row, f.action_row, "no stagger replays at {t}ms");
            assert!(f.height >= leaving.height);
            last = f.status_row;
        }
        let done = life.step(on(false), &s, t1 + ms(50) + motion::DOCK);
        assert_eq!(
            (done.height, done.status_row, done.running),
            (m::PANEL_H, STILL, false)
        );
    }

    /// R13 (the pure half; the stage half is `tests/voice.rs`): a shown panel holds still while its input does not change,
    /// and a leave plays the exit from full height over `dockOut`.
    #[test]
    fn a_settled_panel_holds_still_and_a_leave_plays_the_exit() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(false), &s, t0);
        let settled = life.step(on(false), &s, t0 + ms(1000));
        assert_eq!(life.step(on(false), &s, t0 + ms(2000)), settled);
        let t1 = t0 + ms(2000);
        assert_eq!(life.step(OFF, &s, t1).height, m::PANEL_H);
        let f = life.step(OFF, &s, t1 + ms(50));
        assert_eq!(
            f.height,
            m::PANEL_H * height_at(1.0, 0.0, ms(50), motion::DOCK_OUT, motion::EASE_OUT)
        );
        let out = row_out_at(
            ms(50),
            motion::DOCK_ROW_OUT,
            motion::DOCK_OUT,
            PANEL_ROW_RISE_PX,
        );
        assert_eq!((f.status_row, f.action_row), (out, out));
        assert_eq!(life.step(OFF, &s, t1 + motion::DOCK_OUT).draw, None);
    }

    /// Review Focus 5: reduced motion snaps mid-grow, and an exit is not drawn at all.
    #[test]
    fn reduced_motion_mid_grow_snaps_and_an_exit_is_not_drawn() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        life.step(on(false), &s, t0);
        let f = life.step(reduced(on(false)), &s, t0 + ms(100));
        assert_eq!(
            (f.height, f.status_row, f.action_row),
            (m::PANEL_H, STILL, STILL)
        );
        assert!(!f.running);
        let gone = life.step(reduced(OFF), &s, t0 + ms(100));
        assert_eq!((gone.draw, gone.running), (None, false));
        // From the first frame, too.
        let mut fresh = PanelLife::default();
        let f = fresh.step(reduced(on(true)), &s, t0);
        assert_eq!(
            (f.height, f.music, f.music_row),
            (m::PANEL_H + COMPACT_H, COMPACT_H, STILL)
        );
    }

    #[test]
    fn nothing_runs_once_settled() {
        let (t0, s) = (Instant::now(), st());
        let mut life = PanelLife::default();
        assert!(life.step(on(false), &s, t0).running);
        assert!(
            life.step(on(false), &s, t0 + ms(400)).running,
            "the action row still rises"
        );
        assert!(!life.step(on(false), &s, t0 + ms(1000)).running, "the join");
        assert!(life.step(on(true), &s, t0 + ms(1000)).running);
        assert!(!life.step(on(true), &s, t0 + ms(2000)).running, "music on");
        assert!(life.step(on(false), &s, t0 + ms(2000)).running);
        assert!(
            !life.step(on(false), &s, t0 + ms(3000)).running,
            "music off"
        );
        assert!(life.step(OFF, &s, t0 + ms(3000)).running);
        assert!(!life.step(OFF, &s, t0 + ms(4000)).running, "the exit");
        assert!(!life.step(OFF, &s, t0 + ms(5000)).running, "nothing drawn");
    }

    #[test]
    fn the_connected_effects_run_until_the_line_is_done() {
        assert!(!effects_running(None));
        assert!(effects_running(Some(Duration::ZERO)));
        assert!(effects_running(Some(motion::DOCK_EDGE - ms(1))));
        assert!(!effects_running(Some(motion::DOCK_EDGE)));
    }

    /// R7: an inert panel (`live == false`, a panel that is leaving) has no handlers: it has no bars button, its status
    /// block shows no details tooltip under the pointer, and nothing in it takes the focus from Tab.
    #[gpui::test]
    fn an_inert_panel_has_no_tooltip_and_no_tab_stops(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, Render};
        struct Inert;
        impl Render for Inert {
            fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                let mut state = AppState::default();
                state.voice.call = call(CallPhase::In, Some(3), Some(0.0), false);
                div()
                    .on_action(|_: &crate::screens::FocusNext, window, cx| window.focus_next(cx))
                    .w(px(m::PANEL_H * 3.0))
                    .child(draw(
                        &state,
                        None,
                        false,
                        &PanelFrame::settled(false),
                        None,
                        window,
                        cx,
                    ))
            }
        }
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, vcx) = cx.add_window_view(|_, _| Inert);
        vcx.run_until_parked();
        assert!(
            vcx.debug_bounds("voice-dock-bars").is_none(),
            "no bars button"
        );
        let name = vcx
            .debug_bounds("voice-dock-name")
            .expect("the status block");
        vcx.simulate_mouse_move(name.center(), None, gpui::Modifiers::none());
        vcx.executor()
            .advance_clock(dilla_desktop_ui::components::tooltip::SHOW_DELAY * 2);
        vcx.run_until_parked();
        vcx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
        assert!(
            vcx.debug_bounds("tip-details").is_none(),
            "no details tooltip"
        );
        vcx.simulate_keystrokes("tab");
        vcx.run_until_parked();
        assert!(
            vcx.update(|window, cx| window.focused(cx).is_none()),
            "no Tab stop"
        );
    }
}
