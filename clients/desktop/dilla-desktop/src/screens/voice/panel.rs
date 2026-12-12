//! The voice panel's state (voice panel spec 2026-12-12, "States"): its label, the three bars' tints, the connecting
//! pulse and the place line; the link tooltip's four values; and when the call was first connected, so a rejoin never
//! replays the label swap, the bar pop or the hairline (R8). Pure: the drawing is `panel::draw`'s (Task 5), the spoken
//! changes are the shell's call announcements (R9). Nothing here logs.

use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::state::ChannelId;
use dilla_client::state::voice::OwnCall;

use super::{LinkQuality, link_quality, ping_text};
use crate::strings::{t, tf};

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
}
