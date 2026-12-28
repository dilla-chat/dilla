//! A stop that nothing holds back ("camera off", "stop sharing", "no sound"). Every start of a camera, a screen or an
//! application's sound takes a [`StopTicket`] at its press; a stop's press ([`Stops::press`]) stops every earlier ticket
//! of its kind and no later one. The stream carries its ticket, so it stops itself, while it starts or while it runs,
//! whatever the call waits for.

use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::capture_source::{CaptureSource, Pull, ShareKind};

/// What a stop is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Camera,
    Screen,
    /// The sound of an application (or of all but Dilla) that goes with a screen share.
    AppSound,
}

/// The stops pressed so far, one counter for each [`Stream`]. A clone counts the same presses.
#[derive(Clone, Default)]
pub struct Stops(Arc<[watch::Sender<u64>; 3]>);

impl Stops {
    /// Stops what was started before of `stream`. It waits for nothing, and any thread may call it.
    pub fn press(&self, stream: Stream) {
        self.0[stream as usize].send_modify(|presses| *presses += 1);
    }

    /// The ticket of a start of `stream` pressed now.
    pub fn ticket(&self, stream: Stream) -> StopTicket {
        let presses = self.0[stream as usize].subscribe();
        let at = *presses.borrow();
        StopTicket { at, presses }
    }
}

/// One start's ticket: stopped by the first press after it, for good.
#[derive(Clone, Debug)]
pub struct StopTicket {
    /// The presses before this start.
    at: u64,
    presses: watch::Receiver<u64>,
}

impl StopTicket {
    /// A ticket that nothing stops.
    pub fn never() -> Self {
        Stops::default().ticket(Stream::Camera)
    }

    pub fn stopped(&self) -> bool {
        *self.presses.borrow() > self.at
    }

    /// Resolves once stopped; never when the [`Stops`] went without a press.
    pub async fn pressed(&self) {
        let mut presses = self.presses.clone();
        if presses.wait_for(|n| *n > self.at).await.is_err() {
            std::future::pending().await
        }
    }
}

/// A source that obeys its ticket. Once stopped it gives no frame (a pull answers [`Pull::Ended`]) and its capture is
/// let go at once, also while nothing pulls it: before its publish, and while its feeder waits for a frame.
pub struct Stoppable {
    /// `None` once stopped. Never held while the source closes: a camera waits for its device then.
    source: Arc<Mutex<Option<Box<dyn CaptureSource>>>>,
    ticket: StopTicket,
    /// The task that lets the source go at the press.
    release: AbortHandle,
    // What the source says of itself, for after it went.
    kind: ShareKind,
    size: (u32, u32),
    fps: u32,
    has_audio: bool,
    repeats: bool,
}

impl Stoppable {
    pub fn new(
        source: Box<dyn CaptureSource>,
        ticket: StopTicket,
        runtime: &tokio::runtime::Handle,
    ) -> Self {
        let (kind, size, fps) = (source.kind(), source.size(), source.fps());
        let (has_audio, repeats) = (source.has_audio(), source.repeats_when_idle());
        let source = Arc::new(Mutex::new(Some(source)));
        let release = runtime.spawn(release(source.clone(), ticket.clone()));
        Self {
            source,
            ticket,
            release: release.abort_handle(),
            kind,
            size,
            fps,
            has_audio,
            repeats,
        }
    }

    fn source(&self) -> MutexGuard<'_, Option<Box<dyn CaptureSource>>> {
        lock(&self.source)
    }
}

fn lock(
    source: &Mutex<Option<Box<dyn CaptureSource>>>,
) -> MutexGuard<'_, Option<Box<dyn CaptureSource>>> {
    source.lock().unwrap_or_else(|p| p.into_inner())
}

/// Lets `source` go at the press, and wakes the feeder that waits for its next frame.
async fn release(source: Arc<Mutex<Option<Box<dyn CaptureSource>>>>, ticket: StopTicket) {
    ticket.pressed().await;
    let Some(source) = lock(&source).take() else {
        return;
    };
    let arrivals = source.arrivals();
    // On a thread that may wait: a camera's close does.
    tokio::task::spawn_blocking(move || drop(source));
    if let Some(arrivals) = arrivals {
        arrivals.notify_one();
    }
}

impl Drop for Stoppable {
    fn drop(&mut self) {
        // Once stopped the task has the source, and closes it on a thread that may wait.
        if self.ticket.stopped() {
            return;
        }
        self.release.abort();
        let source = self.source().take();
        drop(source);
    }
}

impl CaptureSource for Stoppable {
    fn kind(&self) -> ShareKind {
        self.kind
    }
    fn size(&self) -> (u32, u32) {
        self.size
    }
    fn fps(&self) -> u32 {
        self.fps
    }
    fn has_audio(&self) -> bool {
        self.has_audio
    }
    fn repeats_when_idle(&self) -> bool {
        self.repeats
    }
    fn pull(&mut self) -> Pull {
        if self.ticket.stopped() {
            return Pull::Ended;
        }
        let pulled = self.source().as_mut().map_or(Pull::Ended, |s| s.pull());
        // Pressed meanwhile: what was pulled stays here.
        if self.ticket.stopped() {
            return Pull::Ended;
        }
        pulled
    }
    fn arrivals(&self) -> Option<Arc<tokio::sync::Notify>> {
        self.source().as_ref()?.arrivals()
    }
    fn set_fps(&mut self, fps: u32) {
        let set = self.source().as_mut().map(|s| {
            s.set_fps(fps);
            s.fps()
        });
        self.fps = set.unwrap_or(self.fps);
    }
    fn ticket(&self) -> Option<StopTicket> {
        Some(self.ticket.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use futures_util::FutureExt;
    use tokio::sync::mpsc;

    use super::*;
    use crate::capture_source::{Frame, TestPattern};
    use crate::sources::Latest;

    const LONG: Duration = Duration::from_secs(20);

    /// A source with frames for ever that says when it is let go, and runs `on_pull` in each pull.
    struct Told {
        pattern: TestPattern,
        on_pull: Box<dyn Fn() + Send>,
        gone: mpsc::UnboundedSender<()>,
    }

    impl Told {
        fn new(on_pull: impl Fn() + Send + 'static) -> (Box<Self>, mpsc::UnboundedReceiver<()>) {
            let (gone, went) = mpsc::unbounded_channel();
            let told = Self {
                pattern: TestPattern::new(ShareKind::Camera, 16, 16, 30),
                on_pull: Box::new(on_pull),
                gone,
            };
            (Box::new(told), went)
        }
    }

    impl Drop for Told {
        fn drop(&mut self) {
            let _ = self.gone.send(());
        }
    }

    impl CaptureSource for Told {
        fn kind(&self) -> ShareKind {
            ShareKind::Camera
        }
        fn size(&self) -> (u32, u32) {
            self.pattern.size()
        }
        fn fps(&self) -> u32 {
            self.pattern.fps()
        }
        fn pull(&mut self) -> Pull {
            (self.on_pull)();
            self.pattern.pull()
        }
    }

    fn here() -> tokio::runtime::Handle {
        tokio::runtime::Handle::current()
    }

    #[test]
    fn a_start_after_a_stop_is_not_stopped_by_it() {
        let stops = Stops::default();
        let first = stops.ticket(Stream::Camera);
        assert!(!first.stopped());
        stops.press(Stream::Camera);
        let second = stops.ticket(Stream::Camera);
        assert!(first.stopped() && !second.stopped());
        assert!(first.pressed().now_or_never().is_some());
        assert!(second.pressed().now_or_never().is_none());
        stops.clone().press(Stream::Camera);
        assert!(first.stopped() && second.stopped());
    }

    #[test]
    fn a_stop_is_of_its_own_stream() {
        let stops = Stops::default();
        let of = |stream| stops.ticket(stream);
        let (screen, sound) = (of(Stream::Screen), of(Stream::AppSound));
        stops.press(Stream::Camera);
        assert!(!screen.stopped() && !sound.stopped());
        stops.press(Stream::Screen);
        assert!(screen.stopped() && !sound.stopped());
        stops.press(Stream::AppSound);
        assert!(sound.stopped());
    }

    /// The session that presses is gone: what it had stopped stays stopped, and nothing else is stopped by its going.
    #[test]
    fn a_ticket_outlives_the_one_who_presses() {
        let stops = Stops::default();
        let (camera, screen) = (stops.ticket(Stream::Camera), stops.ticket(Stream::Screen));
        stops.press(Stream::Camera);
        drop(stops);
        assert!(camera.stopped() && camera.pressed().now_or_never().is_some());
        for ticket in [screen, StopTicket::never()] {
            assert!(!ticket.stopped() && ticket.pressed().now_or_never().is_none());
        }
    }

    #[tokio::test]
    async fn a_stopped_source_gives_no_frame_and_lets_its_capture_go() {
        let stops = Stops::default();
        let pulls = Arc::new(AtomicUsize::new(0));
        let counted = pulls.clone();
        let (told, mut went) = Told::new(move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let mut source = Stoppable::new(told, stops.ticket(Stream::Camera), &here());
        assert!(matches!(source.pull(), Pull::Frame(_)));
        assert!(source.ticket().is_some_and(|t| !t.stopped()));
        stops.press(Stream::Camera);
        // Nothing else has run on this runtime since the press.
        assert!(matches!(source.pull(), Pull::Ended), "at the press");
        assert_eq!(pulls.load(Ordering::SeqCst), 1, "the capture is not asked");
        tokio::time::timeout(LONG, went.recv())
            .await
            .expect("the capture is let go though nothing pulls");
        assert!(matches!(source.pull(), Pull::Ended), "and after it");
        assert_eq!(
            (source.kind(), source.size()),
            (ShareKind::Camera, (16, 16))
        );
    }

    #[tokio::test]
    async fn a_frame_taken_as_the_stop_is_pressed_is_not_handed_on() {
        let stops = Stops::default();
        let ticket = stops.ticket(Stream::Camera);
        let (told, _went) = Told::new(move || stops.press(Stream::Camera));
        let mut source = Stoppable::new(told, ticket, &here());
        assert!(matches!(source.pull(), Pull::Ended));
    }

    #[tokio::test]
    async fn a_source_dropped_unstopped_goes_at_once_and_leaves_no_task() {
        let stops = Stops::default();
        let (told, mut went) = Told::new(|| {});
        let source = Stoppable::new(told, stops.ticket(Stream::Camera), &here());
        // Its task runs, and waits for the press.
        tokio::task::yield_now().await;
        drop(source);
        assert!(went.try_recv().is_ok(), "within the drop");
        let camera = &stops.0[Stream::Camera as usize];
        tokio::time::timeout(LONG, async {
            while camera.receiver_count() > 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("nothing waits for the press any more");
    }

    /// A camera's close waits for its device. That is on no thread of the runtime (here the test's own), nor under the
    /// lock a pull takes.
    #[tokio::test]
    async fn a_capture_that_closes_slowly_holds_nothing_up() {
        struct Slow {
            closing: mpsc::UnboundedSender<()>,
            may_close: std::sync::mpsc::Receiver<()>,
            closed: mpsc::UnboundedSender<bool>,
        }
        impl Drop for Slow {
            fn drop(&mut self) {
                let _ = self.closing.send(());
                let _ = self.closed.send(self.may_close.recv_timeout(LONG).is_ok());
            }
        }
        impl CaptureSource for Slow {
            fn kind(&self) -> ShareKind {
                ShareKind::Camera
            }
            fn size(&self) -> (u32, u32) {
                (16, 16)
            }
            fn fps(&self) -> u32 {
                30
            }
            fn pull(&mut self) -> Pull {
                Pull::Idle
            }
        }
        let (closing, mut closes) = mpsc::unbounded_channel();
        let (let_close, may_close) = std::sync::mpsc::channel();
        let (closed, mut done) = mpsc::unbounded_channel();
        let slow = Slow {
            closing,
            may_close,
            closed,
        };
        let stops = Stops::default();
        let mut source = Stoppable::new(Box::new(slow), stops.ticket(Stream::Camera), &here());
        stops.press(Stream::Camera);
        let closing = tokio::time::timeout(LONG, closes.recv()).await;
        assert_eq!(closing, Ok(Some(())), "it closes");
        assert!(matches!(source.pull(), Pull::Ended));
        drop(source);
        let _ = let_close.send(());
        assert_eq!(done.recv().await, Some(true), "the close held the test up");
    }

    /// A picture that stands still is waited for: the stop wakes whoever waits, before their own check of the source.
    #[tokio::test(start_paused = true)]
    async fn a_stop_wakes_the_one_who_waits_for_a_frame() {
        struct Still(Latest);
        impl CaptureSource for Still {
            fn kind(&self) -> ShareKind {
                ShareKind::Screen
            }
            fn size(&self) -> (u32, u32) {
                (16, 16)
            }
            fn fps(&self) -> u32 {
                30
            }
            fn pull(&mut self) -> Pull {
                self.0.pull()
            }
            fn arrivals(&self) -> Option<Arc<tokio::sync::Notify>> {
                Some(self.0.arrivals())
            }
        }
        let latest = Latest::default();
        latest.put(Frame::rgba(16, 16, vec![0; 16 * 16 * 4]));
        let stops = Stops::default();
        let still = Stoppable::new(
            Box::new(Still(latest)),
            stops.ticket(Stream::Screen),
            &here(),
        );
        let source = Mutex::new(Some(Box::new(still) as Box<dyn CaptureSource>));
        let began = tokio::time::Instant::now();
        // Between the first frame's interval and the check after 250 ms, on the test's own clock.
        let after = Duration::from_millis(200);
        tokio::spawn(async move {
            tokio::time::sleep(after).await;
            stops.press(Stream::Screen);
        });
        let stop = crate::pacing::paced(&source, 30, |_| {}).await;
        assert_eq!(stop, crate::pacing::Stop::Ended);
        assert_eq!(began.elapsed(), after);
    }
}
