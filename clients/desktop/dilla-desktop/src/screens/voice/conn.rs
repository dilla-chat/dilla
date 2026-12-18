//! Connection statistics (2026-12-18, spec `2026-12-18-connection-stats-design.md`, Decision 5): the call's link
//! health, counted from the media's reconnects. Nothing here logs.

use dilla_client::calls::CallPhase;
use dilla_client::state::ChannelId;
use dilla_client::state::voice::OwnCall;
use dilla_media::MediaEvent;

/// How the call's media connection has held up: the reconnects in this call (a rejoin of the same channel counts as
/// one), and whether one is under way now (the pill says "Connecting").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkHealth {
    pub reconnects: u32,
    pub reconnecting: bool,
    channel: Option<ChannelId>,
}

impl LinkHealth {
    /// A call's media started in `channel`: the same channel as before is a rejoin (+1); another starts over at 0.
    pub fn joined(&mut self, channel: ChannelId) {
        if self.channel == Some(channel) {
            self.reconnects += 1;
        } else {
            *self = LinkHealth {
                channel: Some(channel),
                ..LinkHealth::default()
            };
        }
        self.reconnecting = false;
    }

    /// The media reconnects: under way on `Reconnecting`, counted once `Reconnected`. Other events change nothing.
    pub fn event(&mut self, e: &MediaEvent) {
        match e {
            MediaEvent::Reconnecting => self.reconnecting = true,
            MediaEvent::Reconnected => {
                self.reconnecting = false;
                self.reconnects += 1;
            }
            _ => {}
        }
    }

    /// The call ended (`Idle` with no next call): everything starts over. Idle between two channels of a move keeps it.
    pub fn call_state(&mut self, call: &OwnCall) {
        if call.phase == CallPhase::Idle && call.next.is_none() {
            *self = LinkHealth::default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(n: u8) -> ChannelId {
        ChannelId([n; 16])
    }

    #[test]
    fn link_health_counts_reconnected_and_marks_reconnecting() {
        let mut h = LinkHealth::default();
        h.joined(channel(1));
        h.event(&MediaEvent::Reconnecting);
        assert!(h.reconnecting);
        assert_eq!(h.reconnects, 0);
        h.event(&MediaEvent::Reconnected);
        assert!(!h.reconnecting);
        assert_eq!(h.reconnects, 1);
        h.event(&MediaEvent::MicLost);
        assert_eq!((h.reconnecting, h.reconnects), (false, 1));
    }

    #[test]
    fn link_health_counts_a_same_channel_rejoin() {
        let mut h = LinkHealth::default();
        h.joined(channel(1));
        h.joined(channel(1));
        assert_eq!(h.reconnects, 1);
    }

    #[test]
    fn link_health_starts_over_on_another_channel() {
        let mut h = LinkHealth::default();
        h.joined(channel(1));
        h.event(&MediaEvent::Reconnected);
        h.joined(channel(2));
        assert_eq!(h.reconnects, 0);
        assert!(!h.reconnecting);
    }

    #[test]
    fn link_health_resets_when_the_call_ends() {
        let mut h = LinkHealth::default();
        h.joined(channel(1));
        h.event(&MediaEvent::Reconnecting);
        h.call_state(&OwnCall::default());
        assert_eq!(h, LinkHealth::default());
    }

    #[test]
    fn link_health_keeps_through_idle_with_a_next_call() {
        let mut h = LinkHealth::default();
        h.joined(channel(1));
        h.event(&MediaEvent::Reconnected);
        let before = h;
        h.call_state(&OwnCall {
            next: Some(channel(2)),
            ..OwnCall::default()
        });
        assert_eq!(h, before);
    }
}
