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
/// one), and whether one is under way now (the pill says "Connecting"); and the dock's pings of the last minute, which
/// fill the statistics' graph as they open. Both live as long as the call: a reconnect and a same-channel rejoin keep
/// them, another channel or the call's end starts them over.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkHealth {
    pub reconnects: u32,
    pub reconnecting: bool,
    channel: Option<ChannelId>,
    history: PingHistory,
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

    /// The dock's 2 s read answered at `at` with `ms` (`None`: no ping, a gap in the history).
    pub fn heard(&mut self, at: Instant, ms: Option<u32>) {
        self.history.push(at, ms);
    }

    /// The dock's pings of the last minute.
    pub fn history(&self) -> &PingHistory {
        &self.history
    }

    /// The call's phase and its next channel, as the client published them: the call ended (`Idle` with no next call)
    /// starts everything over; Idle between two channels of a move keeps it.
    pub fn call_state(&mut self, phase: CallPhase, next: Option<ChannelId>) {
        if phase == CallPhase::Idle && next.is_none() {
            *self = LinkHealth::default();
        }
    }
}

/// The span of the dock's pings kept for the graph: the graph's minute.
const HISTORY_SPAN: Duration = Duration::from_secs(PING_WINDOW as u64);
/// The longest stretch between two dock pings the graph draws a line across: two and a half dock reads. Further apart,
/// the call was out between them (a rejoin keeps the history), and the graph shows nothing there rather than smooth
/// over the outage.
const MAX_BRIDGE: Duration =
    Duration::from_millis(super::session::LINK_EVERY.as_millis() as u64 * 5 / 2);
/// The most dock pings kept: a minute at one every 2 s, and one older that the oldest slot is drawn from.
const HISTORY_CAP: usize = 32;

/// The dock's 2 s pings of the last minute, with when each answered; `None` is a read with no ping (a gap). Kept in
/// memory only, never written or logged; at most [`HISTORY_CAP`], so a full ring allocates nothing more.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PingHistory(VecDeque<(Instant, Option<u32>)>);

impl PingHistory {
    /// The newest reading: readings older than a minute go, except the newest of them (the oldest slot lies after it).
    pub fn push(&mut self, at: Instant, ms: Option<u32>) {
        if self.0.len() == HISTORY_CAP {
            self.0.pop_front();
        }
        self.0.push_back((at, ms));
        while self
            .0
            .get(1)
            .is_some_and(|(next, _)| at.saturating_duration_since(*next) > HISTORY_SPAN)
        {
            self.0.pop_front();
        }
    }

    /// The ping on the straight line between the two readings around `at`, in whole ms; after the newest reading, the
    /// newest held while the dock still reads (it is at most [`MAX_BRIDGE`] before `now`). `None` beside a gap, across
    /// an outage or outside the readings.
    fn at(&self, at: Instant, now: Instant) -> Option<u32> {
        let r = &self.0;
        // A slot on a reading takes it as it is.
        if let Some(&(_, ms)) = r.iter().find(|(t, _)| *t == at) {
            return ms;
        }
        // The seconds after the newest reading, up to the first 1 s read: it is held (drawn only, never a real ping in
        // Copy or min/avg/max), so the graph opens full rather than a couple of slots short.
        if let Some(&(last, ms)) = r.back()
            && at > last
        {
            return ms.filter(|_| now.saturating_duration_since(last) <= MAX_BRIDGE);
        }
        r.iter()
            .zip(r.iter().skip(1))
            .find_map(|(&(ta, a), &(tb, b))| {
                if ta > at || at >= tb || tb.duration_since(ta) > MAX_BRIDGE {
                    return None;
                }
                let (a, b) = (f64::from(a?), f64::from(b?));
                let span = tb.duration_since(ta).as_secs_f64();
                let part = if span > 0.0 {
                    at.duration_since(ta).as_secs_f64() / span
                } else {
                    0.0
                };
                Some((a + (b - a) * part).round() as u32)
            })
    }

    /// The readings, oldest first.
    pub fn readings(&self) -> impl Iterator<Item = (Instant, Option<u32>)> + '_ {
        self.0.iter().copied()
    }
}

/// The graph's slots filled from the dock's pings as the statistics open ([`seed_of`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seed {
    /// One slot a second, oldest first, up to the second before `now`: each lies between two readings and takes the
    /// value on the straight line between them, in whole ms; the seconds after the newest reading hold it. A slot next to
    /// a gap, across an outage ([`MAX_BRIDGE`]) or before the oldest reading has none and is left out (as a failed 1 s
    /// read adds no ping).
    pub slots: Vec<u32>,
    /// The real readings among the slots, oldest first, each with how many slots lie at or before it.
    pub earlier: Vec<(usize, u32)>,
}

/// The slots that fill the graph at `now` from `history`: the [`PING_WINDOW`] − 1 seconds before `now`, so the first
/// 1 s read lands at the right edge.
pub fn seed_of(history: &PingHistory, now: Instant) -> Seed {
    let mut seed = Seed::default();
    let mut times = Vec::new();
    for k in (1..PING_WINDOW as u64).rev() {
        let Some(at) = now.checked_sub(Duration::from_secs(k)) else {
            continue;
        };
        if let Some(ms) = history.at(at, now) {
            seed.slots.push(ms);
            times.push(at);
        }
    }
    if let Some(&first) = times.first() {
        seed.earlier = history
            .readings()
            .filter(|(at, _)| *at >= first && *at <= now)
            .filter_map(|(at, ms)| Some((times.iter().filter(|t| **t <= at).count(), ms?)))
            .collect();
    }
    seed
}

/// The newest [`PING_WINDOW`] pings, in ms.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PingRing(VecDeque<u32>);

impl PingRing {
    /// Adds the newest ping; the oldest goes once there are [`PING_WINDOW`]. Whether one went.
    pub fn push(&mut self, ms: u32) -> bool {
        let full = self.0.len() == PING_WINDOW;
        if full {
            self.0.pop_front();
        }
        self.0.push_back(ms);
        full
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
    /// The ping graph's points, oldest first: the slots filled from the dock's pings as the statistics opened, then
    /// the 1 s reads.
    pub pings: Vec<u32>,
    /// How many of `pings`, from the oldest, were filled from the dock's pings (made up between two of them: drawn,
    /// never copied or counted).
    pub seeded: usize,
    /// The dock's real 2 s pings those slots were filled from, oldest first, while any of them is drawn.
    pub earlier: Vec<u32>,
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
    /// How many of the ring's oldest slots were filled from the dock's pings ([`ConnSampler::seed`]).
    seeded: usize,
    /// The dock's real pings among them, each with how many filled slots lay at or before it (it goes with the last of them).
    earlier: Vec<(usize, u32)>,
    /// Filled slots that have scrolled out since the opening.
    dropped: usize,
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
        health: &LinkHealth,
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
            self.pings_into(&mut snap);
            return snap;
        };
        self.failed = 0;
        if let Some(ms) = read.rtt_ms {
            self.push(ms);
        }
        let before = self
            .last
            .as_ref()
            .map(|(t, r)| (at.saturating_duration_since(*t).as_secs_f64() * 1000.0, r))
            .filter(|(ms, _)| *ms > 0.0);
        snap.jitter_ms = read.jitter_ms;
        self.pings_into(&mut snap);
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

    /// The statistics opened at `now`: the graph's slots are filled from the dock's pings of the last minute
    /// ([`seed_of`]), so it opens full; the 1 s reads go on from the right.
    pub fn seed(&mut self, history: &PingHistory, now: Instant) {
        let seed = seed_of(history, now);
        self.ring.clear();
        for &ms in &seed.slots {
            self.ring.push(ms);
        }
        self.seeded = seed.slots.len();
        self.earlier = seed.earlier;
        self.dropped = 0;
    }

    /// A 1 s ping: a filled slot that scrolls out takes the real pings before it along.
    fn push(&mut self, ms: u32) {
        if !self.ring.push(ms) {
            return;
        }
        if self.seeded > 0 {
            self.seeded -= 1;
            self.dropped += 1;
            let dropped = self.dropped;
            // A ping stays while a slot at or before it is still drawn.
            self.earlier.retain(|(before, _)| *before > dropped);
        }
        if self.seeded == 0 {
            self.earlier.clear();
        }
    }

    /// The graph's points and where they came from, into `snap`.
    fn pings_into(&self, snap: &mut ConnSnapshot) {
        snap.pings = self.ring.samples();
        snap.seeded = self.seeded;
        snap.earlier = self.earlier.iter().map(|&(_, ms)| ms).collect();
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
        let before = h.clone();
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
        s.sample(r, at, 2, &LinkHealth::default(), 0)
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
        let third = s.sample(None, tick(), 3, &LinkHealth::default(), 4);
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
            history: PingHistory::default(),
        };
        let held = s.sample(None, t + Duration::from_secs(1), 5, &health, 9);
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
            history: PingHistory::default(),
        };
        let snap = s.sample(None, Instant::now(), 0, &health, 7);
        assert_eq!(
            (snap.reconnects, snap.reconnecting, snap.decrypt_failed),
            (2, true, 7)
        );
    }

    // ---- the graph's history (Jonas: "open/close resets the graph?") ---------------------------------------------

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// The dock's 2 s pings from `t0` for `span` seconds: 20, 21, 22, ... (one every 2 s).
    fn heard_for(h: &mut LinkHealth, t0: Instant, span: u64) {
        for k in 0..=span / 2 {
            h.heard(t0 + secs(k * 2), Some(20 + k as u32));
        }
    }

    #[test]
    fn the_history_keeps_a_minute_and_the_reading_before_it() {
        let t0 = Instant::now();
        let mut h = LinkHealth::default();
        heard_for(&mut h, t0, 200);
        let readings: Vec<_> = h.history().readings().collect();
        assert!(readings.len() <= HISTORY_CAP, "{}", readings.len());
        let newest = readings.last().unwrap().0;
        let old: Vec<_> = readings
            .iter()
            .filter(|(at, _)| newest.duration_since(*at) > HISTORY_SPAN)
            .collect();
        assert_eq!(
            old.len(),
            1,
            "one reading before the minute, to fill its first slot"
        );
        assert!(newest.duration_since(readings[0].0) <= HISTORY_SPAN + secs(2));
        assert_eq!(readings.len(), 32, "ages 0 to 60 s every 2 s, and 62 s");
    }

    #[test]
    fn seeding_draws_the_line_between_two_readings() {
        let t0 = Instant::now() + secs(100);
        let mut h = LinkHealth::default();
        h.heard(t0, Some(20));
        h.heard(t0 + secs(2), Some(30));
        let seed = seed_of(h.history(), t0 + secs(3));
        assert_eq!(seed.slots, [20, 25, 30]);
        assert_eq!(seed.earlier, [(1, 20), (3, 30)], "slots at or before each");
        // Rounded to whole ms, never past the readings.
        let mut h = LinkHealth::default();
        h.heard(t0, Some(20));
        h.heard(t0 + secs(2), Some(23));
        assert_eq!(seed_of(h.history(), t0 + secs(3)).slots, [20, 22, 23]);
    }

    #[test]
    fn a_gap_stays_a_gap() {
        let t0 = Instant::now() + secs(100);
        let mut h = LinkHealth::default();
        h.heard(t0, Some(20));
        h.heard(t0 + secs(2), None);
        h.heard(t0 + secs(4), Some(30));
        let seed = seed_of(h.history(), t0 + secs(5));
        assert_eq!(seed.slots, [20, 30], "no slot next to the gap, and no zero");
        assert_eq!(seed.earlier, [(1, 20), (2, 30)]);
    }

    #[test]
    fn a_young_call_fills_fewer_slots_from_the_right() {
        let t0 = Instant::now() + secs(100);
        let mut h = LinkHealth::default();
        heard_for(&mut h, t0, 10);
        let seed = seed_of(h.history(), t0 + secs(11));
        assert_eq!(seed.slots.len(), 11, "t0 to t0 + 10 s");
        let mut h = LinkHealth::default();
        heard_for(&mut h, t0, 120);
        let seed = seed_of(h.history(), t0 + secs(121));
        assert_eq!(seed.slots.len(), PING_WINDOW - 1, "a full minute");
    }

    #[test]
    fn reopening_after_10_s_closed_shows_a_full_graph() {
        let t0 = Instant::now();
        let mut h = LinkHealth::default();
        heard_for(&mut h, t0, 70);
        let mut s = ConnSampler::default();
        s.seed(h.history(), t0 + secs(71));
        let snap = s.sample(Some(read(30, 1_000)), t0 + secs(71), 2, &h, 0);
        assert_eq!(snap.pings.len(), PING_WINDOW, "full as it opens");
        assert_eq!(snap.seeded, PING_WINDOW - 1);
        assert_eq!(snap.pings.last(), Some(&30), "the 1 s read at the right");
        // Closed for 10 s: the dock goes on reading, the 1 s read's own pings go.
        s.reset();
        heard_for(&mut h, t0 + secs(72), 8);
        s.seed(h.history(), t0 + secs(81));
        let snap = s.sample(Some(read(31, 2_000)), t0 + secs(81), 2, &h, 0);
        assert_eq!(snap.pings.len(), PING_WINDOW, "full again, not one ping");
    }

    #[test]
    fn the_real_pings_scroll_out_with_their_slots() {
        let t0 = Instant::now();
        let mut h = LinkHealth::default();
        heard_for(&mut h, t0, 70);
        let mut s = ConnSampler::default();
        let open = t0 + secs(71);
        s.seed(h.history(), open);
        let first = s.sample(Some(read(30, 1_000)), open, 2, &h, 0);
        let real = first.earlier.len();
        assert!((29..=31).contains(&real), "{real}");
        assert!(
            first.earlier.windows(2).all(|w| w[0] < w[1]),
            "oldest first"
        );
        let mut last = first;
        for k in 1..=PING_WINDOW as u64 {
            last = s.sample(Some(read(30, 1_000 + k)), open + secs(k), 2, &h, 0);
            assert_eq!(last.seeded, (PING_WINDOW - 1).saturating_sub(k as usize));
            assert!(last.earlier.len() <= real);
        }
        assert_eq!(
            (last.seeded, last.earlier.len()),
            (0, 0),
            "a minute on: only 1 s reads"
        );
        assert!(last.pings.iter().all(|&p| p == 30));
    }

    #[test]
    fn another_channel_or_the_end_clears_the_history_a_reconnect_keeps_it() {
        let t0 = Instant::now();
        let mut h = LinkHealth::default();
        h.joined(channel(1));
        heard_for(&mut h, t0, 10);
        h.event(&MediaEvent::Reconnecting);
        h.event(&MediaEvent::Reconnected);
        h.joined(channel(1));
        h.call_state(CallPhase::Idle, Some(channel(1)));
        assert_eq!(
            h.history().readings().count(),
            6,
            "a reconnect and a rejoin keep it"
        );
        h.joined(channel(2));
        assert_eq!(
            h.history().readings().count(),
            0,
            "another call starts over"
        );
        heard_for(&mut h, t0, 10);
        h.call_state(CallPhase::Idle, None);
        assert_eq!(
            h.history().readings().count(),
            0,
            "the call's end clears it"
        );
    }

    /// The history is memory only: nothing in this file writes it out or logs it.
    #[test]
    fn the_history_is_never_written_or_logged() {
        let source = include_str!("conn.rs");
        for word in [
            concat!("Seri", "alize"),
            concat!("serde", "::"),
            concat!("tracing", "::"),
            concat!("log", "::"),
            concat!("print", "ln!"),
            concat!("std::", "fs"),
        ] {
            assert!(!source.contains(word), "{word}");
        }
    }

    // ---- fix round 3 --------------------------------------------------------------------------------------------------

    /// An outage (a rejoin that kept the history) is never bridged: readings further apart than a few dock reads fill
    /// nothing between them.
    #[test]
    fn an_outage_is_never_bridged() {
        let t0 = Instant::now() + secs(100);
        let mut h = LinkHealth::default();
        h.heard(t0, Some(20));
        h.heard(t0 + secs(30), Some(30));
        let seed = seed_of(h.history(), t0 + secs(31));
        assert_eq!(seed.slots, [20, 30], "nothing across the 30 s between them");
        assert!(
            MAX_BRIDGE >= secs(4) && MAX_BRIDGE <= secs(6),
            "{MAX_BRIDGE:?}"
        );
    }

    /// A real ping between two slots goes when the older slot scrolls out (it lies left of the graph then).
    #[test]
    fn a_real_ping_goes_with_the_slot_before_it() {
        let t0 = Instant::now();
        let mut h = LinkHealth::default();
        for k in 0..=35u64 {
            h.heard(
                t0 + secs(2 * k) + Duration::from_millis(500),
                Some(20 + k as u32),
            );
        }
        let mut s = ConnSampler::default();
        let open = t0 + secs(71);
        s.seed(h.history(), open);
        // The first slot is at open − 59 s = t0 + 12 s; the ping at t0 + 12.5 s (26) lies just after it.
        let first = s.sample(Some(read(30, 1_000)), open, 2, &h, 0);
        assert_eq!(first.earlier.first(), Some(&26));
        let next = s.sample(Some(read(30, 2_000)), open + secs(1), 2, &h, 0);
        assert_eq!(
            next.earlier.first(),
            Some(&27),
            "the slot at t0 + 12 s went, and the ping after it with it"
        );
    }

    /// The graph opens full: the seconds after the newest dock ping hold it (drawn only; never a real ping).
    #[test]
    fn the_seconds_after_the_newest_ping_hold_it() {
        let t0 = Instant::now() + secs(100);
        let mut h = LinkHealth::default();
        h.heard(t0, Some(20));
        h.heard(t0 + secs(2), Some(30));
        let seed = seed_of(h.history(), t0 + secs(5));
        assert_eq!(seed.slots, [20, 25, 30, 30, 30]);
        assert_eq!(
            seed.earlier,
            [(1, 20), (3, 30)],
            "the held seconds are no real ping"
        );
        // Not past an outage: a newest ping older than the bridge holds nothing.
        let seed = seed_of(h.history(), t0 + secs(20));
        assert_eq!(seed.slots, [20, 25, 30]);
    }
}
