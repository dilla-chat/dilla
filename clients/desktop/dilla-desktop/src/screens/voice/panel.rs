//! The voice panel's state (voice panel spec 2026-12-12, "States"): its label, the three bars' tints, the connecting
//! pulse and the place line; the link tooltip's four values; and when the call was first connected, so a rejoin never
//! replays the label swap, the bar pop or the hairline (R8). The state is pure; [`draw`] draws the panel from it (the
//! reference is `docs/design/signal/voice-panel/png/states.png`). The spoken changes are the shell's call announcements
//! (R9). Nothing here logs.

use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::features::voice_prefs::{NoisePreference, Setting};
use dilla_client::state::voice::OwnCall;
use dilla_client::state::{AppState, ChannelId};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::tooltip::{SHOW_DELAY, WithTooltip, tooltip};
use dilla_desktop_ui::metrics::focus_ring;
use dilla_desktop_ui::motion::{EQUALISER_FPS, bar_scale};
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, font, motion, radius, text};
use dilla_media::ShareKind;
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
fn label_for(call: &OwnCall) -> PanelLabel {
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

// ---- the drawing ----------------------------------------------------------------------------------------------------

/// The panel's region (voice panel spec, Layout): `music` (the Bot's now-playing section, drawn whole by its owner, R6)
/// on top, then the status section: a 1px hairline, the status row (the link bars, the status block, noise suppression
/// and leave) and the action row (camera and share, R1). As wide as the sidebar, `--surface`, no radius, no inset and no
/// band under it. `live == false` draws the same panel with inert controls (no handlers, no Tab stops): the retained
/// state of a panel that is leaving (R7). `_now` is the clock the panel's timeline reads (Task 7).
pub(super) fn draw(
    state: &AppState,
    music: Option<AnyElement>,
    live: bool,
    _now: Instant,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let call = &state.voice.call;
    let status = panel_status(call, &place_of(state));
    let reduced = cx.reduce_motion();
    let w = super::wid(window);
    let row = div()
        .flex()
        .items_center()
        .gap(px(m::DOCK_GAP))
        .h(px(m::STATUS_ROW_H))
        .pl(px(m::PANEL_ROW_INSET))
        .min_w_0()
        .child(link_bars(&status, reduced))
        .child(status_block(state, &status, live, w, window, cx))
        .child(controls(state, live));
    let actions = div()
        .id("voice-dock-actions")
        .debug_selector(|| "voice-dock-actions".to_owned())
        .flex()
        .gap(px(m::ACTION_GAP))
        .h(px(m::ACTION_ROW_H))
        .child(action(
            "voice-dock-camera",
            IconName::Video,
            t("voice.cameraOn"),
            state.voice.share.camera,
            ShareKind::Camera,
            live,
        ))
        .child(action(
            "voice-dock-share",
            IconName::MonitorUp,
            t("voice.shareOn"),
            state.voice.share.screen,
            ShareKind::Screen,
            live,
        ));
    // The status section is the panel at rest: its hairline, paddings and two rows make `PANEL_H` (95px).
    let section = div()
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
        .child(row)
        .child(actions);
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
        .into_any_element()
}

/// The place the panel names: the call's [`super::call_place`], or while a rejoin passes through `Idle` (F2) the channel
/// it is about to join.
fn place_of(state: &AppState) -> String {
    super::call_place(state)
        .or_else(|| {
            let next = state.voice.call.next?;
            state.channel(next).map(|c| c.name.clone()).or_else(|| {
                state
                    .dms
                    .get(next)
                    .map(|d| tf("call.where", &[("name", &d.name)]))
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
/// with reduced motion they stand at full height. Drawn, not an icon; a reader hears the label instead.
fn link_bars(status: &PanelStatus, reduced: bool) -> AnyElement {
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
/// (`voice-dock-name`, Jonas 2026-12-04: Enter and Space press it, "open the call in {where}"). Hovering or focusing it
/// shows the connection details (R3: the rates live there only).
fn status_block(
    state: &AppState,
    status: &PanelStatus,
    live: bool,
    w: WindowId,
    window: &mut Window,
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
    let label = line(
        label_text(status.label),
        text::UI,
        m::PANEL_LINE_H,
        label_color(status.label),
    )
    .weight(font::WEIGHT_LABEL)
    .ellipsis();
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
    let mut focused = false;
    if live {
        if super::ui_of(w, cx).is_some_and(|ui| ui.dock_name_focus.is_none()) {
            let handle = cx.focus_handle().tab_stop(true);
            super::ui_mut(w, cx).dock_name_focus = Some(handle);
        }
        if let Some(focus) = super::ui_of(w, cx).and_then(|ui| ui.dock_name_focus.clone()) {
            focused = focus.is_focused(window);
            block = block.track_focus(&focus);
        }
        block = block
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .on_click(|_, window, cx| super::open_call(super::wid(window), cx))
            // Enter and Space press it (handled here, so the key-up does not press it again).
            .on_key_down(|e: &gpui::KeyDownEvent, window, cx| {
                let k = &e.keystroke;
                if matches!(k.key.as_str(), "enter" | "space") && !k.modifiers.modified() {
                    cx.stop_propagation();
                    super::open_call(super::wid(window), cx);
                }
            });
    }
    // R7: an inert panel has no handlers, so no details tooltip (its hover and Escape) either.
    if !live {
        return block.into_any_element();
    }
    let rows = link_details(call)
        .into_iter()
        .map(|(key, value)| (SharedString::from(t(key)), SharedString::from(value)))
        .collect();
    WithTooltip::new("voice-dock-details", "", &[], block)
        .rows(rows)
        .focus(focused)
        .fill()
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

/// One button of the action row (R1, R5): half the row, `--surface-hi` with the `--fg-strong` glyph when off, `--accent-soft`
/// with the `--accent` glyph when on, `hoverAction` and `--fg` under the pointer; a toggle that reports pressed. A press
/// calls `toggle_share` as the DM call toolbar does; it refuses a start outside a live call itself.
fn action(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    on: bool,
    kind: ShareKind,
    live: bool,
) -> impl IntoElement {
    let (bg, fg) = if on {
        (color::ACCENT_SOFT, color::ACCENT)
    } else {
        (color::SURFACE_HI, color::FG_STRONG)
    };
    let button = div()
        .id(id)
        .debug_selector(move || id.to_owned())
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
            if live && !on {
                glyph.group_hover(id, |s| s.text_color(color::FG))
            } else {
                glyph
            }
        });
    if !live {
        return button;
    }
    let button = if on {
        button
    } else {
        button.hover(|s| s.bg(color::HOVER_ACTION))
    };
    button
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|s| s.shadow(focus_ring()))
        .tooltip(tooltip(label, &[]))
        .tooltip_show_delay(SHOW_DELAY)
        .on_click(move |_, window, cx| super::toggle_share(kind, window, cx))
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
        assert!(t("voice.dock.where").starts_with("{place}"));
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

    /// R7: an inert panel (`live == false`, a panel that is leaving) has no handlers: its status block shows no details
    /// tooltip under the pointer, and nothing in it takes the focus from Tab.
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
                    .child(draw(&state, None, false, Instant::now(), window, cx))
            }
        }
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (_, vcx) = cx.add_window_view(|_, _| Inert);
        vcx.run_until_parked();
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
