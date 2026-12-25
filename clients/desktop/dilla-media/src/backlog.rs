//! What a stall leaves behind on the microphone's way to the call: how old its samples are, and how many are too old.
//!
//! - [`Backlog`] decides how much of a queue is thrown away so what goes on is current again. The capture worker uses
//!   it for the samples from the device, the call's feeder for the frames from the worker.
//! - [`StampedRing`] is the ring from the device's callback to the worker, with the latest moment each sample can have
//!   been captured. A mute is judged by it (room.rs `Mute`): what was said while muted is not sent, however late it comes.

use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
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
fn nanos(samples: u64) -> i64 {
    (samples as i128 * 1_000_000_000 / i128::from(RATE)) as i64
}

/// How long the arrivals of one [`Arrivals`] span count. Longer than a stall's backlog takes to be handed over, short
/// enough that the clocks' drift (100 ppm: 1 ms in 10 s) and samples a device lost are soon forgotten.
const SPAN: i64 = 5_000_000_000;

/// The latest moment each delivered sample can have been captured, from when the deliveries came: no sample arrives
/// before it was captured, and samples are captured at the rate's pace, so the promptest delivery bounds the others. A
/// backlog handed over at once after a stall is so known to be old, whatever the server says of its latency then.
struct Arrivals {
    /// Samples delivered, those the ring had no room for included.
    delivered: u64,
    /// The least (arrival less the samples' own time) of this span and of the one before.
    least: [i64; 2],
    span_from: i64,
}

impl Arrivals {
    fn new() -> Self {
        Self {
            delivered: 0,
            least: [i64::MAX; 2],
            span_from: 0,
        }
    }

    /// `len` samples arrived at `now` (nanoseconds): the latest moment the last of them was captured.
    fn arrived(&mut self, now: i64, len: usize) -> i64 {
        self.delivered += len as u64;
        if now - self.span_from >= SPAN {
            // One turn per delivery at most: a stall, however long, leaves the span before it in force.
            self.least = [i64::MAX, self.least[0]];
            self.span_from = now;
        }
        let own = nanos(self.delivered);
        self.least[0] = self.least[0].min(now - own);
        self.least[0].min(self.least[1]) + own
    }
}

/// Deliveries that fit in a [`StampedRing`] beside its samples: 16 samples each fill a 1 s ring.
const STAMPS: usize = 4_096;

/// A [`Ring`] whose samples keep the moment they were captured. One producer, one consumer; neither side allocates or
/// takes a lock.
pub(crate) struct StampedRing {
    samples: Ring,
    /// Per delivery the position behind its last sample, and the latest moment (nanoseconds) that one was captured.
    stamps: Box<[(AtomicU64, AtomicI64)]>,
    head: AtomicUsize,
    tail: AtomicUsize,
}

/// The device's side of a [`StampedRing`].
pub(crate) struct Producer {
    arrivals: Arrivals,
    /// The position behind the last sample written.
    written: u64,
}

impl Producer {
    pub(crate) fn new() -> Self {
        Self {
            arrivals: Arrivals::new(),
            written: 0,
        }
    }
}

impl StampedRing {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            samples: Ring::new(capacity),
            stamps: (0..STAMPS).map(|_| Default::default()).collect(),
            head: AtomicUsize::new(0),
            tail: AtomicUsize::new(0),
        }
    }

    /// Producer only: `samples` arrived `now` nanoseconds after the stream opened. What does not fit is dropped.
    pub(crate) fn push(&self, by: &mut Producer, samples: &[i16], now: i64) {
        let end = by.arrivals.arrived(now, samples.len());
        let n = samples.len().min(self.samples.free());
        let head = self.head.load(Ordering::Relaxed);
        if n == 0 || head.wrapping_sub(self.tail.load(Ordering::Acquire)) == STAMPS {
            return;
        }
        by.written += n as u64;
        // The stamp first: a sample the consumer sees always has its own.
        let (position, at) = &self.stamps[head % STAMPS];
        position.store(by.written, Ordering::Relaxed);
        at.store(end - nanos((samples.len() - n) as u64), Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
        self.samples.push(&samples[..n]);
    }

    /// Consumer only: the latest moment the sample at `position` was captured, in nanoseconds after the stream opened
    /// (positions only go up). One without a stamp counts as captured before everything.
    pub(crate) fn captured(&self, position: u64) -> i64 {
        loop {
            let tail = self.tail.load(Ordering::Relaxed);
            if tail == self.head.load(Ordering::Acquire) {
                return i64::MIN;
            }
            let (end, at) = &self.stamps[tail % STAMPS];
            let end = end.load(Ordering::Relaxed);
            if end > position {
                return at.load(Ordering::Relaxed) - nanos(end - position);
            }
            self.tail.store(tail.wrapping_add(1), Ordering::Release);
        }
    }

    pub(crate) fn samples(&self) -> &Ring {
        &self.samples
    }
}

/// `opened` plus `after` nanoseconds, less `before`; `opened` itself when that is earlier (nothing was captured before).
pub(crate) fn instant(opened: Instant, after: i64, before: Duration) -> Instant {
    let after = Duration::from_nanos(u64::try_from(after).unwrap_or(0));
    opened + after.saturating_sub(before)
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

    /// The samples a stall kept back are known to be old when they arrive together, however long the stall was.
    #[test]
    fn a_backlog_is_as_old_as_the_deliveries_before_it_say() {
        for stall_ms in [1_000i64, 12_000] {
            let mut a = Arrivals::new();
            let mut now = 0;
            for _ in 0..200 {
                now += 10 * MS;
                assert_eq!(a.arrived(now, 480), now);
            }
            let from = now;
            now += stall_ms * MS;
            for n in 1..=stall_ms / 10 {
                assert_eq!(a.arrived(now, 480), from + n * 10 * MS, "delivery {n}");
            }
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
            let at = a.arrived(now, 480);
            assert!(at <= now);
            if n == 101 {
                assert_eq!(at, now - 500 * MS);
            }
        }
        assert_eq!(a.arrived(now + 10 * MS, 480), now + 10 * MS);
    }

    /// Positions and stamps stay together when the ring is full and drops.
    #[test]
    fn a_full_ring_keeps_its_samples_stamps() {
        let ring = StampedRing::new(1_024);
        let mut by = Producer::new();
        ring.push(&mut by, &[1; 960], 20 * MS);
        // 64 of these fit, the first of them.
        ring.push(&mut by, &[2; 480], 30 * MS);
        assert_eq!(ring.samples().len(), 1_024);
        let is = |position, at: i64| {
            let got = ring.captured(position);
            assert!((got - at).abs() <= 2, "{position}: {got}, not {at}");
        };
        is(0, 0);
        is(959, nanos(959));
        is(960, 20 * MS);
        ring.samples().skip(1_024);
        ring.push(&mut by, &[3; 480], 40 * MS);
        // After the gap, by its own delivery's time.
        is(1_024, 30 * MS);
        assert_eq!(ring.captured(1_504), i64::MIN, "none yet");
    }
}
