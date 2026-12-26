//! What a stall leaves behind on the microphone's way to the call: how old its samples are, and how many are too old.
//!
//! - [`Backlog`] decides how much of a queue is thrown away so what goes on is current again. The capture worker uses
//!   it for the samples from the device, the call's feeder for the frames from the worker.
//! - [`StampedRing`] is the ring from the device's callback to the worker, with the latest moment each sample can have
//!   been captured. A mute is judged by it (room.rs `Mute`): what was said while muted is not sent, however late it comes.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::noise::RATE;
use crate::ring::Ring;

/// More samples waiting than this (200 ms) are a stall's: the largest block a sound graph hands over at once is
/// PipeWire's quantum limit, 8192 samples (171 ms).
pub(crate) const LATE_SAMPLES: usize = 9_600;
/// What is kept of them, the newest 20 ms: two whole frames, so the frames start anew at the cut (a frame never joins
/// samples from both sides of it) and the consumer has one frame in hand while the next arrives.
pub(crate) const KEEP_SAMPLES: usize = 960;

/// Whether a queue of the microphone's samples is a stall's backlog. Once it is, everything but [`KEEP_SAMPLES`] goes at
/// every look until a look finds no more than that, so a backlog that arrives in parts is thrown away whole.
#[derive(Debug, Default)]
pub(crate) struct Backlog {
    catching_up: bool,
}

impl Backlog {
    /// How many of the oldest of `queued` samples to throw away.
    pub(crate) fn excess(&mut self, queued: usize) -> usize {
        if queued > LATE_SAMPLES {
            self.catching_up = true;
        } else if queued <= KEEP_SAMPLES {
            self.catching_up = false;
        }
        if self.catching_up {
            queued - KEEP_SAMPLES
        } else {
            0
        }
    }
}

/// Nanoseconds that `samples` last.
const fn nanos(samples: u64) -> i64 {
    (samples as i128 * 1_000_000_000 / RATE as i128) as i64
}

/// How long the arrivals of one [`Arrivals`] span count: short enough that the clocks' drift (100 ppm: 1 ms in 10 s) and
/// samples a device lost are soon forgotten.
const SPAN: i64 = 5_000_000_000;
/// The most that the time between two deliveries counts towards a span. A stall is no evidence of what is prompt, however
/// long it lasts, so a span ends only after 5 s of deliveries.
const LONGEST_GAP: i64 = 100_000_000;
/// How long a stream's first deliveries may all be late: a backlog longer than this is thrown away ([`Backlog`]).
const OPENING: i64 = nanos(LATE_SAMPLES as u64);
/// What a sample counts as late by when the host does not say, or says more than [`LONGEST_LATENCY`].
const UNKNOWN_LATENCY: i64 = OPENING;
/// A longer latency than this counts in full for its own delivery, but does not date the others: it may be a reading from
/// before a stall's backlog was handed over, and each unmute in the next 10 s would lose that much speech.
const REMEMBERED_LATENCY: i64 = 500_000_000;
/// More than this is no latency but a driver whose clock position is no good (it then says the machine's uptime).
///
/// The limit of that: a device whose true latency is constantly over 2 s is dated too new by what exceeds 200 ms; the dating
/// by earlier prompt deliveries does not help there because no delivery is ever prompt.
const LONGEST_LATENCY: Duration = Duration::from_secs(2);

/// The latest moment the samples of a stream can have been captured, from when the deliveries came and how late each says
/// it is. Samples are captured at the rate's pace and none arrives before that, so the promptest delivery bounds all the
/// others: a backlog handed over at once after a stall is so known to be old. Every error makes a sample older than it is:
/// a latency read too high, samples the device lost, a stream too new to have been prompt yet.
///
/// A delivery whose latency is over [`REMEMBERED_LATENCY`] or unknown dates others only for want of any better one. A backlog
/// that truly is that old is dated by the prompt deliveries before it, and by what it says itself.
struct Arrivals {
    /// Samples delivered, those the ring had no room for included.
    delivered: u64,
    /// The least (capture of a delivery's last sample, less the samples' own time) of this span and of the one before.
    least: [i64; 2],
    /// The same of the deliveries whose latency is over [`REMEMBERED_LATENCY`] or unknown.
    doubted: [i64; 2],
    last: Option<i64>,
    /// How long deliveries have come in this span, and since the stream opened.
    span: i64,
    open: i64,
}

impl Arrivals {
    fn new() -> Self {
        Self {
            delivered: 0,
            least: [i64::MAX; 2],
            doubted: [i64::MAX; 2],
            last: None,
            span: 0,
            open: 0,
        }
    }

    /// `len` samples arrived at `now` (nanoseconds), the last of them captured `latency` before (`None`: unknown).
    /// Answers the latest moment the stream's first sample was captured (the others follow it at the rate's pace), by what
    /// is remembered of all deliveries and by this one alone, which counts for its own samples only.
    fn arrived(&mut self, now: i64, latency: Option<i64>, len: usize) -> (i64, i64) {
        self.delivered += len as u64;
        let gap = (now - self.last.replace(now).unwrap_or(now)).clamp(0, LONGEST_GAP);
        self.span += gap;
        self.open = self.open.saturating_add(gap);
        if self.span >= SPAN {
            self.least = [i64::MAX, self.least[0]];
            self.doubted = [i64::MAX, self.doubted[0]];
            self.span = 0;
        }
        let this = now - latency.unwrap_or(UNKNOWN_LATENCY) - nanos(self.delivered);
        let of = match latency {
            Some(latency) if latency <= REMEMBERED_LATENCY => &mut self.least,
            _ => &mut self.doubted,
        };
        of[0] = of[0].min(this);
        let mut first = self.least[0].min(self.least[1]);
        if first == i64::MAX {
            first = self.doubted[0].min(self.doubted[1]);
        }
        if self.open < OPENING {
            // Nor later than on a stream that was prompt from its opening: a first backlog of over 200 ms that is taken in
            // parts is not thrown away.
            first = first.min(0) - OPENING;
        }
        (first, this)
    }
}

/// Deliveries that fit in a [`StampedRing`] beside its samples: 16 samples each fill a 1 s ring.
const STAMPS: usize = 4_096;

/// One delivery in a [`StampedRing`].
#[derive(Default)]
struct Stamp {
    /// The position behind its last sample.
    end: AtomicU64,
    /// How long (nanoseconds) after the stream's first sample that one was captured. It parts from the position when the ring
    /// drops samples.
    own: AtomicI64,
    /// The latest moment the stream's first sample was captured by this delivery's latency alone.
    said: AtomicI64,
}

/// A [`Ring`] whose samples keep the moment they were captured. One producer, one consumer; neither side allocates or
/// takes a lock.
pub(crate) struct StampedRing {
    samples: Ring,
    /// The latest moment (nanoseconds) the stream's first sample was captured, by what is remembered of all deliveries so far. The consumer reads
    /// it when it takes samples, so a burst is judged by all of it that has come.
    first: AtomicI64,
    stamps: Box<[Stamp]>,
    /// A latency over [`LONGEST_LATENCY`] came, and nobody was told yet ([`StampedRing::out_of_range`]).
    out_of_range: AtomicBool,
    head: AtomicUsize,
    tail: AtomicUsize,
}

/// The device's side of a [`StampedRing`].
pub(crate) struct Producer {
    arrivals: Arrivals,
    /// The position behind the last sample written.
    written: u64,
    /// The ring was told of a latency out of range: once per stream.
    told: bool,
}

impl Producer {
    pub(crate) fn new() -> Self {
        Self {
            arrivals: Arrivals::new(),
            written: 0,
            told: false,
        }
    }
}

impl StampedRing {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            samples: Ring::new(capacity),
            first: AtomicI64::new(i64::MIN),
            stamps: (0..STAMPS).map(|_| Stamp::default()).collect(),
            out_of_range: AtomicBool::new(false),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Producer only: `samples` arrived `now` nanoseconds after the stream opened, `latency` after the last of them was
    /// captured. What does not fit is dropped.
    pub(crate) fn push(
        &self,
        by: &mut Producer,
        samples: &[i16],
        now: i64,
        latency: Option<Duration>,
    ) {
        if latency.is_some_and(|l| l > LONGEST_LATENCY) && !std::mem::replace(&mut by.told, true) {
            self.out_of_range.store(true, Ordering::Relaxed);
        }
        let latency = latency.filter(|l| *l <= LONGEST_LATENCY);
        let latency = latency.map(|l| l.as_nanos() as i64);
        let (first, said) = by.arrivals.arrived(now, latency, samples.len());
        self.first.store(first, Ordering::Relaxed);
        let own = nanos(by.arrivals.delivered);
        let n = samples.len().min(self.samples.free());
        let head = self.head.load(Ordering::Relaxed);
        if n == 0 || head.wrapping_sub(self.tail.load(Ordering::Acquire)) == STAMPS {
            return;
        }
        by.written += n as u64;
        // The stamp first: a sample the consumer sees always has its own.
        let stamp = &self.stamps[head % STAMPS];
        stamp.end.store(by.written, Ordering::Relaxed);
        let own = own - nanos((samples.len() - n) as u64);
        stamp.own.store(own, Ordering::Relaxed);
        stamp.said.store(said, Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
        self.samples.push(&samples[..n]);
    }

    /// Consumer only: the latest moment the sample at `position` was captured, in nanoseconds after the stream opened
    /// (positions only go up; it can be before that). Every sample in the ring has a stamp; for a position not written yet the
    /// answer is before everything.
    pub(crate) fn captured(&self, position: u64) -> i64 {
        loop {
            let tail = self.tail.load(Ordering::Relaxed);
            if tail == self.head.load(Ordering::Acquire) {
                return i64::MIN;
            }
            let stamp = &self.stamps[tail % STAMPS];
            let end = stamp.end.load(Ordering::Relaxed);
            if end > position {
                let own = stamp.own.load(Ordering::Relaxed) - nanos(end - position);
                let said = stamp.said.load(Ordering::Relaxed);
                return self.first.load(Ordering::Relaxed).min(said) + own;
            }
            self.tail.store(tail.wrapping_add(1), Ordering::Release);
        }
    }

    /// Consumer only: whether a latency over 2 s came. Answers `true` once per stream.
    pub(crate) fn out_of_range(&self) -> bool {
        self.out_of_range.load(Ordering::Relaxed)
            && self.out_of_range.swap(false, Ordering::Relaxed)
    }

    pub(crate) fn samples(&self) -> &Ring {
        &self.samples
    }
}

/// `opened` plus `after` nanoseconds (which may be negative: a stream's first block can be from before it opened), less
/// `before`.
pub(crate) fn instant(opened: Instant, after: i64, before: Duration) -> Instant {
    let after = after.saturating_sub(before.as_nanos() as i64);
    let apart = Duration::from_nanos(after.unsigned_abs());
    if after < 0 {
        earlier(opened, apart, |at, by| at.checked_sub(by))
    } else {
        opened + apart
    }
}

/// `at` less `by`; the oldest moment there is where the clock itself began later than that (Windows: at the boot).
fn earlier(
    mut at: Instant,
    mut by: Duration,
    sub: impl Fn(Instant, Duration) -> Option<Instant>,
) -> Instant {
    if let Some(at) = sub(at, by) {
        return at;
    }
    while !by.is_zero() {
        by /= 2;
        at = sub(at, by).unwrap_or(at);
    }
    at
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_000_000;

    #[test]
    fn a_steady_block_is_no_backlog_and_a_stalls_goes_until_it_is_gone() {
        let mut b = Backlog::default();
        for steady in [480, 2048, 4096, 8192, 8192 + 479, LATE_SAMPLES] {
            assert_eq!(b.excess(steady), 0, "{steady}");
        }
        assert_eq!(b.excess(48_000), 48_000 - KEEP_SAMPLES);
        assert_eq!(b.excess(5_000), 5_000 - KEEP_SAMPLES, "its later part too");
        assert_eq!(b.excess(300), 0, "caught up");
        assert_eq!(b.excess(5_000), 0, "a steady block again");
    }

    /// Deliveries of 10 ms, `latency` late: the moment each one's last sample counts as captured.
    fn arrive(a: &mut Arrivals, now: i64, latency: i64) -> i64 {
        a.arrived(now, Some(latency), 480).0 + nanos(a.delivered)
    }

    #[test]
    fn one_sample_more_than_the_limit_is_a_backlog_and_20_ms_of_it_stay() {
        let mut b = Backlog::default();
        assert_eq!(b.excess(9_600), 0);
        assert_eq!(b.excess(9_601), 9_601 - 960);
    }

    /// The samples a stall kept back are known to be old when they arrive together, however long the stall was.
    #[test]
    fn a_backlog_is_as_old_as_the_deliveries_before_it_say() {
        for stall_ms in [1_000i64, 12_000] {
            let mut a = Arrivals::new();
            let mut now = 0;
            for n in 0..200 {
                now += 10 * MS;
                // 200 ms may be a first backlog.
                let worst = if n < 20 { 200 * MS } else { 0 };
                assert_eq!(arrive(&mut a, now, 30 * MS), now - 30 * MS - worst, "{n}");
            }
            let from = now - 30 * MS;
            now += stall_ms * MS;
            for n in 1..=stall_ms / 10 {
                let at = arrive(&mut a, now, 30 * MS);
                assert_eq!(at, from + n * 10 * MS, "delivery {n}");
            }
        }
    }

    /// A latency that changes with the moment of arrival changes nothing; one read too low once changes nothing either.
    #[test]
    fn a_wavering_latency_makes_no_sample_newer() {
        let mut a = Arrivals::new();
        for n in 1..=200 {
            let captured = n * 10 * MS;
            let late = [77, 15, 40][n as usize % 3] * MS;
            let said = if n % 7 == 0 { 0 } else { late };
            let at = arrive(&mut a, captured + late, said);
            assert!(at <= captured, "{n}");
            assert!(n < 30 || at == captured, "{n}");
        }
    }

    /// Samples a device lost make the later ones look too old, for two spans at most.
    #[test]
    fn lost_samples_are_forgotten_within_two_spans() {
        let mut a = Arrivals::new();
        let mut now = 0;
        for n in 0..1_200 {
            now += 10 * MS;
            if n == 100 {
                now += 500 * MS;
            }
            let at = arrive(&mut a, now, 0);
            assert!(at <= now);
            if n == 101 {
                assert_eq!(at, now - 500 * MS);
            }
        }
        assert_eq!(arrive(&mut a, now + 10 * MS, 0), now + 10 * MS);
    }

    /// Positions and stamps stay together when the ring is full and drops, and samples are judged when they are taken.
    #[test]
    fn a_full_ring_keeps_its_samples_stamps() {
        let ring = StampedRing::new(1_024);
        let mut by = Producer::new();
        let none = Some(Duration::ZERO);
        ring.push(&mut by, &[1; 960], 20 * MS, none);
        // 64 of these fit, the first of them.
        ring.push(&mut by, &[2; 480], 30 * MS, none);
        assert_eq!(ring.samples().len(), 1_024);
        let is = |position, at: i64| {
            let got = ring.captured(position);
            assert!((got - at).abs() <= 2, "{position}: {got}, not {at}");
        };
        let opening = 200 * MS;
        is(0, -opening);
        is(959, nanos(959) - opening);
        is(960, 20 * MS - opening);
        ring.samples().skip(1_024);
        ring.push(&mut by, &[3; 480], 40 * MS, none);
        // After the gap, by its own delivery's time.
        is(1_024, 30 * MS - opening);
        // A later delivery that was prompter says these are older too.
        ring.push(&mut by, &[4; 480], 45 * MS, none);
        is(1_024, 25 * MS - opening);
        // One that does not say counts as late for itself, not for them.
        ring.push(&mut by, &[4; 16], 46 * MS, None);
        is(1_024, 25 * MS - opening);
        assert_eq!(ring.captured(4_000), i64::MIN, "none yet");
    }

    #[test]
    fn a_moment_before_the_opening_is_before_it() {
        let opened = Instant::now();
        let at = instant(opened, 5 * MS, Duration::from_millis(20));
        assert_eq!(opened - at, Duration::from_millis(15));
        let at = instant(opened, 25 * MS, Duration::from_millis(20));
        assert_eq!(at - opened, Duration::from_millis(5));
    }

    /// A clock that began 1 h ago cannot say what was 5 h ago: its beginning, never the moment itself.
    #[test]
    fn a_moment_before_the_clock_is_its_beginning() {
        let hour = Duration::from_secs(3_600);
        let began = Instant::now();
        let now = began + hour;
        let sub = |at: Instant, by| at.checked_sub(by).filter(|at| *at >= began);
        assert_eq!(earlier(now, hour / 2, sub), began + hour / 2);
        let at = earlier(now, 5 * hour, sub);
        assert!(at - began < Duration::from_micros(1), "{:?}", at - began);
    }
}
