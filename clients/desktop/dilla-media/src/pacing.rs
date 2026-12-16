//! A share's one clock (smooth video Task 4): the source's own frames drive the sending. A frame is sent when it
//! arrives, unless it comes too early for the share's rate, in which case it is dropped. A source that captures at 60 fps
//! into a 30 fps share sends every other frame, on its own beat, and no second timer drifts against the capture.
//!
//! A source that has no arrival signal ([`crate::CaptureSource::arrivals`]: the test pattern, which makes a frame when
//! asked) is pulled at the share's rate instead; that timer is then the only one.

use std::sync::Mutex;
use std::time::Duration;

use tokio::time::Instant;

use crate::capture_source::{CaptureSource, Frame, Pull};

/// How long a source with an arrival signal may stay silent before it is pulled anyway: a camera's stall check and a
/// share taken away both show on a pull.
const IDLE_CHECK: Duration = Duration::from_millis(250);

/// Which frames a share at `fps` sends: the first one, then each one that arrives no earlier than a quarter interval
/// before the next one is due. The due times keep to a grid of the share's interval, so a frame that is a little late
/// does not push the next one late too; a source slower than the share moves the grid with it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pace {
    every: Duration,
    slack: Duration,
    due: Option<Instant>,
}

impl Pace {
    pub(crate) fn new(fps: u32) -> Self {
        let every = Duration::from_micros(1_000_000 / u64::from(fps.max(1)));
        Self {
            every,
            slack: every / 4,
            due: None,
        }
    }

    /// When the next frame is due (`None` before the first).
    pub(crate) fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Whether a frame that arrived `at` is sent; a sent frame sets when the next one is due.
    pub(crate) fn take(&mut self, at: Instant) -> bool {
        if self.due.is_some_and(|due| at + self.slack < due) {
            return false;
        }
        let next = self.due.unwrap_or(at) + self.every;
        self.due = Some(next.max(at + self.every - self.slack));
        true
    }
}

/// What [`paced`] hands its feeder.
pub(crate) enum Out {
    /// A new frame, at the share's rate.
    Frame(Frame),
    /// Nothing new came in a whole interval from a source that sends only changes
    /// ([`CaptureSource::repeats_when_idle`]): the last picture again.
    Repeat,
}

/// Why [`paced`] returned.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The source ended (the person stopped it from the system, the window went away).
    Ended,
    /// The source was taken away (the share stopped or switched).
    Gone,
}

/// Hands `out` the source's frames at most `fps` a second, each as it arrives, until the source ends or is taken away.
pub(crate) async fn paced(
    source: &Mutex<Option<Box<dyn CaptureSource>>>,
    fps: u32,
    mut out: impl FnMut(Out),
) -> Stop {
    let lock = || source.lock().unwrap_or_else(|p| p.into_inner());
    let Some((arrivals, repeats)) = lock()
        .as_ref()
        .map(|s| (s.arrivals(), s.repeats_when_idle()))
    else {
        return Stop::Gone;
    };
    let mut pace = Pace::new(fps);
    // The first pull is at once: a source that opened has its first frame.
    let mut wake = None::<Instant>;
    loop {
        // Whether the timer, not an arrival, woke this pull (the first pull is neither: nothing was due yet).
        let mut timed = wake.is_some();
        if let Some(at) = wake {
            match &arrivals {
                Some(arrived) => tokio::select! {
                    () = arrived.notified() => timed = false,
                    () = tokio::time::sleep_until(at) => {}
                },
                None => tokio::time::sleep_until(at).await,
            }
        }
        let now = Instant::now();
        let pulled = {
            let mut guard = lock();
            let Some(s) = guard.as_mut() else {
                return Stop::Gone;
            };
            s.pull()
        };
        match pulled {
            Pull::Frame(frame) => {
                if pace.take(now) {
                    out(Out::Frame(frame));
                }
            }
            // Only the timer repeats: a wake without a frame comes just before or after one, never a whole interval
            // after the last.
            Pull::Idle if repeats && timed && pace.take(now) => out(Out::Repeat),
            Pull::Idle => {}
            Pull::Ended => return Stop::Ended,
        }
        let due = pace.due().unwrap_or(now);
        wake = Some(match (&arrivals, repeats) {
            // Pulled when due: the source makes its frame when asked.
            (None, _) => due,
            // A frame is waited for until a little after it was due; then the last one goes again.
            (Some(_), true) => due + pace.slack,
            (Some(_), false) => due.max(now) + IDLE_CHECK,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture_source::{PixelFormat, ShareKind};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// The plan's test: a capturer at 60 fps (each frame up to 1 ms early or late) into a 30 fps share sends every other
    /// frame, 33 ms apart within 2 ms, and a frame larger than what is sent is scaled before it is converted.
    #[test]
    fn frames_leave_evenly_at_the_target_rate() {
        let start = Instant::now();
        let jitter = [0i64, 700, -400, 1000, -1000, 300, -700, 500];
        let arrivals = (0..120u64).map(|n| {
            let us = (n * 1_000_000 / 60) as i64 + jitter[n as usize % jitter.len()];
            start + Duration::from_micros(us.max(0) as u64)
        });
        let mut pace = Pace::new(30);
        let sent: Vec<Instant> = arrivals.filter(|&at| pace.take(at)).collect();
        assert_eq!(sent.len(), 60, "every other frame of two seconds");
        for pair in sent.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(
                gap >= Duration::from_micros(31_333) && gap <= Duration::from_micros(35_333),
                "{gap:?} between two sent frames"
            );
        }

        // Scaled, then converted: a 640 x 360 frame sent at 320 x 180 is converted at 320 x 180.
        let big = Frame {
            width: 640,
            height: 360,
            format: PixelFormat::Bgra,
            stride: 640 * 4,
            data: [40u8, 40, 200, 255].repeat(640 * 360),
        };
        let small = crate::room::shrunk(&big, (320, 180)).expect("halved before the conversion");
        assert_eq!((small.width, small.height), (320, 180));
        assert!(
            small
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| *p == [40, 40, 200, 255]),
            "a 2 x 2 block's mean"
        );
        assert!(
            crate::room::shrunk(&big, (480, 270)).is_none(),
            "a frame less than twice the size is converted as it is, then scaled"
        );
        use livekit::webrtc::video_frame::VideoBuffer as _;
        let i420 = crate::room::to_i420(&big, (320, 180)).unwrap();
        assert_eq!((i420.width(), i420.height()), (320, 180));
    }

    /// A source with its own clock: a thread puts a frame every `every` until stopped, waking the share at each.
    struct Ticking {
        latest: crate::sources::Latest,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
        repeats: bool,
    }

    impl Ticking {
        fn start(every: Duration, frames: usize, repeats: bool) -> Self {
            let latest = crate::sources::Latest::default();
            let stop = Arc::new(AtomicBool::new(false));
            let thread = {
                let (latest, stop) = (latest.clone(), stop.clone());
                std::thread::spawn(move || {
                    let begin = std::time::Instant::now();
                    for n in 1..=frames {
                        if stop.load(Ordering::Acquire) {
                            return;
                        }
                        latest.put(Frame::rgba(16, 16, vec![n as u8; 16 * 16 * 4]));
                        let next = begin + every * n as u32;
                        std::thread::sleep(
                            next.saturating_duration_since(std::time::Instant::now()),
                        );
                    }
                })
            };
            Self {
                latest,
                stop,
                thread: Some(thread),
                repeats,
            }
        }
    }

    impl Drop for Ticking {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    impl CaptureSource for Ticking {
        fn kind(&self) -> ShareKind {
            ShareKind::Screen
        }
        fn size(&self) -> (u32, u32) {
            (16, 16)
        }
        fn fps(&self) -> u32 {
            60
        }
        fn repeats_when_idle(&self) -> bool {
            self.repeats
        }
        fn pull(&mut self) -> Pull {
            self.latest.pull()
        }
        fn arrivals(&self) -> Option<Arc<tokio::sync::Notify>> {
            Some(self.latest.arrivals())
        }
    }

    type Source = Mutex<Option<Box<dyn CaptureSource>>>;

    /// Runs `paced` on `source` at `fps` for `run`, then takes the source away: what went out, and when.
    fn sent_for(source: Source, fps: u32, run: Duration) -> (Vec<(Instant, bool)>, Stop) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let source = Arc::new(source);
        let taker = source.clone();
        rt.block_on(async move {
            tokio::spawn(async move {
                tokio::time::sleep(run).await;
                taker.lock().unwrap().take();
            });
            let mut sent = Vec::new();
            let stop = paced(&source, fps, |out| {
                sent.push((Instant::now(), matches!(out, Out::Frame(_))));
            })
            .await;
            (sent, stop)
        })
    }

    /// The real loop on a 60 fps source into a 30 fps share: each frame goes out as it arrives (no second clock), about
    /// every other one, never two within a frame of each other; the share stops when its source is taken away.
    #[test]
    fn a_share_sends_its_frames_as_they_arrive() {
        let source = Ticking::start(Duration::from_micros(16_667), 60, false);
        let (sent, stop) = sent_for(
            Mutex::new(Some(Box::new(source))),
            30,
            Duration::from_millis(1100),
        );
        assert_eq!(stop, Stop::Gone);
        assert!(sent.iter().all(|(_, frame)| *frame), "no repeats");
        assert!(
            (27..=31).contains(&sent.len()),
            "{} frames from 60 at 60 fps into 30 fps",
            sent.len()
        );
        for pair in sent.windows(2) {
            assert!(
                pair[1].0 - pair[0].0 >= Duration::from_millis(24),
                "two frames sent too close together"
            );
        }
    }

    /// A source that sends only changes and went still gets its last picture again at the share's rate; one without the
    /// flag gets nothing; a source that ends ends the share.
    #[test]
    fn a_still_share_repeats_at_its_rate_and_an_ended_one_stops() {
        let still = Ticking::start(Duration::from_millis(5), 1, true);
        let (sent, stop) = sent_for(
            Mutex::new(Some(Box::new(still))),
            20,
            Duration::from_millis(520),
        );
        assert_eq!(stop, Stop::Gone);
        assert!(sent[0].1, "the frame first");
        let repeats = sent.iter().filter(|(_, frame)| !frame).count();
        assert!(
            (8..=11).contains(&repeats),
            "{repeats} repeats in 0.5 s at 20 fps"
        );

        let quiet = Ticking::start(Duration::from_millis(5), 1, false);
        let (sent, _) = sent_for(
            Mutex::new(Some(Box::new(quiet))),
            20,
            Duration::from_millis(300),
        );
        assert_eq!(sent.len(), 1, "a source without the flag is not repeated");

        let ended = Ticking::start(Duration::from_millis(5), 1, false);
        ended.latest.end();
        let (sent, stop) = sent_for(
            Mutex::new(Some(Box::new(ended))),
            20,
            Duration::from_secs(5),
        );
        assert_eq!((sent.len(), stop), (0, Stop::Ended));
    }

    /// A source without an arrival signal (the test pattern) is pulled at the share's rate.
    #[test]
    fn a_pattern_is_pulled_at_the_share_s_rate() {
        let pattern = crate::capture_source::TestPattern::new(ShareKind::Screen, 16, 16, 30);
        let (sent, _) = sent_for(
            Mutex::new(Some(Box::new(pattern))),
            20,
            Duration::from_millis(510),
        );
        assert!(
            (9..=11).contains(&sent.len()),
            "{} frames in 0.5 s at 20 fps",
            sent.len()
        );
    }
}
