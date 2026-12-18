//! Connection statistics (2026-12-18, spec `2026-12-18-connection-stats-design.md`): the call's link health, counted
//! from the media's reconnects (Decision 5), and the separate 1 s read while the statistics are open (Decision 2): the
//! ping ring the graph draws, the rates between good reads and the snapshot the popover shows. Nothing here logs.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::state::ChannelId;
use dilla_media::room::LinkPath;
use dilla_media::{ConnRead, Limitation, MediaEvent, MicSend, ShareKind, VideoSend};

/// How often the statistics read while they are open (Decision 2: a smooth 60-point graph).
pub const CONN_EVERY: Duration = Duration::from_secs(1);
/// A statistics read that takes longer says none, bounded under one read interval as the dock's read is.
pub const CONN_STALL: Duration = Duration::from_millis(900);
/// The ping graph's points: the last 60 s at one read a second.
pub const PING_WINDOW: usize = 60;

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

    /// The call's phase and its next channel, as the client published them: the call ended (`Idle` with no next call)
    /// starts everything over; Idle between two channels of a move keeps it.
    pub fn call_state(&mut self, phase: CallPhase, next: Option<ChannelId>) {
        if phase == CallPhase::Idle && next.is_none() {
            *self = LinkHealth::default();
        }
    }
}

/// The newest [`PING_WINDOW`] pings, in ms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PingRing(VecDeque<u32>);

impl PingRing {
    /// Adds the newest ping; the oldest goes once there are [`PING_WINDOW`].
    pub fn push(&mut self, ms: u32) {
        if self.0.len() == PING_WINDOW {
            self.0.pop_front();
        }
        self.0.push_back(ms);
    }

    /// The pings, oldest first.
    pub fn samples(&self) -> Vec<u32> {
        self.0.iter().copied().collect()
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }
}

/// The Audio section's sending row: the microphone's codec and rate, and its packets lost on the way out.
#[derive(Clone, Debug, PartialEq)]
pub struct MicLine {
    pub mime: String,
    pub clock_hz: u32,
    /// `None` until a second good read.
    pub kbps: Option<u32>,
    pub packets_sent: u64,
    pub remote_lost: Option<i64>,
}

/// One share's rows ("Your share", "Your camera").
#[derive(Clone, Debug, PartialEq)]
pub struct VideoLine {
    pub source: ShareKind,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub limit: Limitation,
    pub mime: String,
    /// `None` for a source new in this read.
    pub kbps: Option<u32>,
}

/// What the popover shows, as of the last read. `None` values are unread ("—").
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConnSnapshot {
    pub jitter_ms: Option<u32>,
    /// The ping graph's points, oldest first.
    pub pings: Vec<u32>,
    pub mic: Option<MicLine>,
    pub receiving_kbps: Option<u32>,
    /// People heard: devices with a verified audio track (`PeerSets::audio`), never counted from streams.
    pub people: usize,
    pub videos: Vec<VideoLine>,
    pub path: Option<LinkPath>,
    /// From [`LinkHealth`].
    pub reconnects: u32,
    pub reconnecting: bool,
    pub decrypt_failed: u64,
}

/// Where the session puts the latest snapshot for the UI: `None` while the statistics are closed.
pub type ConnSlot = Arc<Mutex<Option<ConnSnapshot>>>;

/// Whole kb/s of `bytes` over `ms`.
fn kbps(bytes: u64, ms: f64) -> u32 {
    ((bytes as f64) * 8.0 / ms).round() as u32
}

/// What a counter moved: a counter that went down (a restart) counts from 0.
fn moved(now: u64, was: u64) -> u64 {
    if now >= was { now - was } else { now }
}

/// Failed reads in a row a held snapshot covers: the next one shows unread values.
const HOLD_FAILURES: u32 = 2;

/// The 1 s reads while the statistics are open: the ping ring, the last good read the next rates span from, and the
/// snapshot shown, held through a short run of failed reads.
#[derive(Default)]
pub struct ConnSampler {
    ring: PingRing,
    last: Option<(Instant, ConnRead)>,
    /// The last good read's snapshot.
    shown: Option<ConnSnapshot>,
    /// Failed reads since the last good one.
    failed: u32,
}

impl ConnSampler {
    /// One read's snapshot. A failed read (`None`) adds no ping and keeps the last good read, so the next rate spans the
    /// gap; it shows the last good snapshot (people, link health and decrypt failures fresh) for up to two failures in a
    /// row, then unread values. Rates are whole kb/s of the bytes since the last good read.
    pub fn sample(
        &mut self,
        read: Option<ConnRead>,
        at: Instant,
        people: usize,
        health: LinkHealth,
        decrypt_failed: u64,
    ) -> ConnSnapshot {
        let mut snap = ConnSnapshot {
            people,
            reconnects: health.reconnects,
            reconnecting: health.reconnecting,
            decrypt_failed,
            ..ConnSnapshot::default()
        };
        let Some(read) = read else {
            // A failed read adds no sample: the panel holds what the last good read showed (the spec's "—" is for a
            // value never read), refreshing what does not come from the stats, until the failures run on.
            self.failed += 1;
            if let Some(shown) = self.shown.as_ref().filter(|_| self.failed <= HOLD_FAILURES) {
                snap = ConnSnapshot {
                    people: snap.people,
                    reconnects: snap.reconnects,
                    reconnecting: snap.reconnecting,
                    decrypt_failed: snap.decrypt_failed,
                    ..shown.clone()
                };
            }
            snap.pings = self.ring.samples();
            return snap;
        };
        self.failed = 0;
        if let Some(ms) = read.rtt_ms {
            self.ring.push(ms);
        }
        let before = self
            .last
            .as_ref()
            .map(|(t, r)| (at.saturating_duration_since(*t).as_secs_f64() * 1000.0, r))
            .filter(|(ms, _)| *ms > 0.0);
        snap.jitter_ms = read.jitter_ms;
        snap.pings = self.ring.samples();
        snap.path = read.path;
        snap.mic = read
            .mic
            .as_ref()
            .map(|m| mic_line(m, before.and_then(|(ms, r)| Some((ms, r.mic.as_ref()?)))));
        snap.receiving_kbps = before.map(|(ms, r)| {
            let bytes = read
                .inbound_audio_bytes
                .iter()
                .filter_map(|(id, n)| r.inbound_audio_bytes.get(id).map(|w| moved(*n, *w)))
                .sum();
            kbps(bytes, ms)
        });
        snap.videos = read
            .videos
            .iter()
            .map(|v| {
                let was = before.and_then(|(ms, r)| {
                    Some((ms, r.videos.iter().find(|w| w.source == v.source)?))
                });
                video_line(v, was)
            })
            .collect();
        self.last = Some((at, read));
        self.shown = Some(snap.clone());
        snap
    }

    /// The statistics closed, or the call ended: no ping and no rate carries into the next opening.
    pub fn reset(&mut self) {
        *self = ConnSampler::default();
    }
}

fn mic_line(m: &MicSend, was: Option<(f64, &MicSend)>) -> MicLine {
    MicLine {
        mime: m.mime.clone(),
        clock_hz: m.clock_hz,
        kbps: was.map(|(ms, w)| kbps(moved(m.bytes_sent, w.bytes_sent), ms)),
        packets_sent: m.packets_sent,
        remote_lost: m.remote_lost,
    }
}

fn video_line(v: &VideoSend, was: Option<(f64, &VideoSend)>) -> VideoLine {
    VideoLine {
        source: v.source,
        width: v.width,
        height: v.height,
        fps: v.fps,
        limit: v.limit,
        mime: v.mime.clone(),
        kbps: was.map(|(ms, w)| kbps(moved(v.bytes_sent, w.bytes_sent), ms)),
    }
}

/// The 1 s read's clock: closed, it never fires; opened, it fires at once and then every [`CONN_EVERY`], skipping the
/// ticks a busy loop missed.
#[derive(Default)]
pub struct ConnTicks(Option<tokio::time::Interval>);

impl ConnTicks {
    /// Opens (a closed clock starts again from now) or closes the clock. Opening an open clock changes nothing.
    pub fn set_open(&mut self, open: bool) {
        match (open, self.0.is_some()) {
            (true, false) => {
                let mut every = tokio::time::interval(CONN_EVERY);
                every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                self.0 = Some(every);
            }
            (false, true) => self.0 = None,
            _ => {}
        }
    }

    pub fn is_open(&self) -> bool {
        self.0.is_some()
    }

    /// The next tick; pending forever while closed. Cancel-safe.
    pub async fn tick(&mut self) {
        match self.0.as_mut() {
            Some(every) => {
                every.tick().await;
            }
            None => std::future::pending().await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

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
        h.call_state(CallPhase::Idle, None);
        assert_eq!(h, LinkHealth::default());
    }

    #[test]
    fn link_health_keeps_through_idle_with_a_next_call() {
        let mut h = LinkHealth::default();
        h.joined(channel(1));
        h.event(&MediaEvent::Reconnected);
        let before = h;
        h.call_state(CallPhase::Idle, Some(channel(2)));
        assert_eq!(h, before);
    }

    fn mic(bytes: u64) -> MicSend {
        MicSend {
            mime: "audio/opus".into(),
            clock_hz: 48_000,
            bytes_sent: bytes,
            packets_sent: 10,
            remote_lost: None,
        }
    }

    fn video(source: ShareKind, bytes: u64) -> VideoSend {
        VideoSend {
            source,
            width: 1280,
            height: 720,
            fps: 30.0,
            limit: Limitation::None,
            mime: "video/VP8".into(),
            bytes_sent: bytes,
        }
    }

    fn read(rtt: u32, mic_bytes: u64) -> ConnRead {
        ConnRead {
            rtt_ms: Some(rtt),
            jitter_ms: Some(12),
            mic: Some(mic(mic_bytes)),
            ..ConnRead::default()
        }
    }

    fn sample(s: &mut ConnSampler, r: Option<ConnRead>, at: Instant) -> ConnSnapshot {
        s.sample(r, at, 2, LinkHealth::default(), 0)
    }

    #[test]
    fn ping_ring_keeps_the_newest_60_oldest_first() {
        let mut ring = PingRing::default();
        for ms in 1..=61 {
            ring.push(ms);
        }
        let samples = ring.samples();
        assert_eq!(samples.len(), 60);
        assert_eq!((samples[0], samples[59]), (2, 61));
    }

    #[test]
    fn ping_ring_clear_empties_it() {
        let mut ring = PingRing::default();
        ring.push(5);
        ring.clear();
        assert!(ring.samples().is_empty());
    }

    #[test]
    fn sampler_rates_are_kbps_between_good_reads() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        let first = sample(&mut s, Some(read(20, 0)), t);
        assert_eq!(first.mic.unwrap().kbps, None, "one read has no rate yet");
        let second = sample(&mut s, Some(read(21, 4_000)), t + Duration::from_secs(1));
        assert_eq!(second.mic.unwrap().kbps, Some(32));
        assert_eq!(second.pings, vec![20, 21]);
        assert_eq!(second.people, 2);
    }

    #[test]
    fn sampler_skips_a_failed_read() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        sample(&mut s, Some(read(20, 0)), t);
        let failed = sample(&mut s, None, t + Duration::from_secs(1));
        assert_eq!(failed.pings, vec![20], "no ping for a failed read");
        assert_eq!(failed.jitter_ms, Some(12), "the last good values are held");
        assert_eq!(failed.mic.map(|m| m.packets_sent), Some(10));
        let next = sample(&mut s, Some(read(22, 8_000)), t + Duration::from_secs(2));
        assert_eq!(next.pings, vec![20, 22]);
        assert_eq!(
            next.mic.unwrap().kbps,
            Some(32),
            "8 000 bytes over the 2 s since the last good read"
        );
    }

    /// The hold is bounded: the third failed read in a row shows unread values; a good read holds again.
    #[test]
    fn three_failed_reads_in_a_row_show_unread() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        assert_eq!(
            sample(&mut s, None, t).jitter_ms,
            None,
            "nothing read yet: unread"
        );
        sample(&mut s, Some(read(20, 0)), t);
        let mut at = t;
        let mut tick = || {
            at += Duration::from_secs(1);
            at
        };
        assert_eq!(
            sample(&mut s, None, tick()).jitter_ms,
            Some(12),
            "first failure: held"
        );
        assert_eq!(
            sample(&mut s, None, tick()).jitter_ms,
            Some(12),
            "second: held"
        );
        let third = s.sample(None, tick(), 3, LinkHealth::default(), 4);
        assert_eq!(
            (
                third.jitter_ms,
                third.mic.is_none(),
                third.videos.is_empty()
            ),
            (None, true, true)
        );
        assert_eq!(
            (third.pings, third.people, third.decrypt_failed),
            (vec![20], 3, 4),
            "the fresh parts stay"
        );
        sample(&mut s, Some(read(25, 4_000)), tick());
        assert_eq!(
            sample(&mut s, None, tick()).jitter_ms,
            Some(12),
            "a good read holds again"
        );
    }

    /// A held snapshot refreshes what is not read from the stats: people, the link health and decrypt failures.
    #[test]
    fn a_held_snapshot_refreshes_people_and_health() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        sample(&mut s, Some(read(20, 0)), t);
        let health = LinkHealth {
            reconnects: 1,
            reconnecting: true,
            channel: None,
        };
        let held = s.sample(None, t + Duration::from_secs(1), 5, health, 9);
        assert_eq!(held.jitter_ms, Some(12));
        assert_eq!(
            (
                held.people,
                held.reconnects,
                held.reconnecting,
                held.decrypt_failed
            ),
            (5, 1, true, 9)
        );
    }

    #[test]
    fn sampler_counter_reset_counts_from_zero() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        sample(&mut s, Some(read(20, 100_000)), t);
        let after = sample(&mut s, Some(read(20, 4_000)), t + Duration::from_secs(1));
        assert_eq!(after.mic.unwrap().kbps, Some(32));
    }

    #[test]
    fn sampler_receiving_rate_spans_the_streams_in_both_reads() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        let with = |pairs: &[(&str, u64)]| ConnRead {
            inbound_audio_bytes: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), *v))
                .collect::<HashMap<_, _>>(),
            ..ConnRead::default()
        };
        assert_eq!(
            sample(&mut s, Some(with(&[("a", 1_000)])), t).receiving_kbps,
            None
        );
        let next = sample(
            &mut s,
            Some(with(&[("a", 5_000), ("b", 9_000)])),
            t + Duration::from_secs(1),
        );
        assert_eq!(
            next.receiving_kbps,
            Some(32),
            "b is new: only a's 4 000 bytes count"
        );
    }

    #[test]
    fn sampler_reset_drops_samples() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        sample(&mut s, Some(read(20, 0)), t);
        s.reset();
        let after = sample(&mut s, Some(read(30, 4_000)), t + Duration::from_secs(1));
        assert_eq!(after.pings, vec![30]);
        assert_eq!(after.mic.unwrap().kbps, None, "no rate spans a reset");
    }

    #[test]
    fn a_new_video_source_has_no_rate_yet() {
        let mut s = ConnSampler::default();
        let t = Instant::now();
        let first = ConnRead {
            videos: vec![video(ShareKind::Camera, 0)],
            ..ConnRead::default()
        };
        sample(&mut s, Some(first), t);
        let second = ConnRead {
            videos: vec![
                video(ShareKind::Screen, 50_000),
                video(ShareKind::Camera, 4_000),
            ],
            ..ConnRead::default()
        };
        let snap = sample(&mut s, Some(second), t + Duration::from_secs(1));
        let rates: Vec<(ShareKind, Option<u32>)> =
            snap.videos.iter().map(|v| (v.source, v.kbps)).collect();
        assert_eq!(
            rates,
            vec![(ShareKind::Screen, None), (ShareKind::Camera, Some(32))]
        );
    }

    #[test]
    fn the_snapshot_carries_the_link_health_and_decrypt_failures() {
        let mut s = ConnSampler::default();
        let health = LinkHealth {
            reconnects: 2,
            reconnecting: true,
            channel: None,
        };
        let snap = s.sample(None, Instant::now(), 0, health, 7);
        assert_eq!(
            (snap.reconnects, snap.reconnecting, snap.decrypt_failed),
            (2, true, 7)
        );
    }
}
