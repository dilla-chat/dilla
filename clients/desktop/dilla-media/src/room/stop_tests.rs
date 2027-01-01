//! What a stop does to a stream that runs or is being published: nothing of it is handed over after the press. No room and
//! no device: what would reach the encoder is counted instead.

use std::sync::atomic::AtomicUsize;

use super::*;
use crate::capture_source::Pull;
use crate::pacing::Stop;
use crate::stop::{Stops, Stream};

/// `what` within a deadline that only a stop that does not work meets.
async fn soon<F: Future>(what: F) -> F::Output {
    let deadline = tokio::time::timeout(Duration::from_secs(20), what);
    deadline.await.expect("it goes on after the stop")
}

/// A screen that stands still after its first frame and is repeated meanwhile (KWin's). `on_pull` runs in each pull.
struct Still {
    frame: Option<Frame>,
    on_pull: Box<dyn Fn() + Send>,
}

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
    fn repeats_when_idle(&self) -> bool {
        true
    }
    fn pull(&mut self) -> Pull {
        (self.on_pull)();
        self.frame.take().map_or(Pull::Idle, Pull::Frame)
    }
}

fn still(frame: bool, on_pull: impl Fn() + Send + 'static) -> SharedSource {
    Arc::new(Mutex::new(Some(Box::new(Still {
        frame: frame.then(|| Frame::rgba(16, 16, vec![9; 16 * 16 * 4])),
        on_pull: Box::new(on_pull),
    }))))
}

fn tap() -> (SelfViewTap, watch::Receiver<LocalVideos>) {
    let (videos, shown) = watch::channel(LocalVideos::new());
    (SelfViewTap::new(ShareKind::Screen, videos), shown)
}

/// The last picture of the track before, as a quality change hands it to the new one.
fn last_picture() -> SharedResend {
    let resend = SharedResend::default();
    let picture = to_i420(&Frame::rgba(16, 16, vec![9; 16 * 16 * 4]), (16, 16));
    resend.lock().unwrap().sent(picture.unwrap(), true);
    resend
}

/// A screen's track that no room has seen.
fn unpublished() -> LocalVideoTrack {
    let size = VideoResolution {
        width: 16,
        height: 16,
    };
    let source = RtcVideoSource::Native(NativeVideoSource::new(size, true));
    LocalVideoTrack::create_video_track("screen", source)
}

/// A share's feeder until it ends, counting what it hands over in `handed`.
async fn fed(
    source: SharedSource,
    ticket: StopTicket,
    resend: SharedResend,
    handed: Arc<AtomicUsize>,
) -> Stop {
    let hand = move |_: &I420Buffer| handed.fetch_add(1, Ordering::SeqCst) as u64 + 1;
    let view = SelfView::new(tap().0);
    send_frames(&source, (None, 30), &ticket, hand, (view, resend)).await
}

#[tokio::test]
async fn a_stop_during_a_publish_sends_no_picture() {
    let (stops, shares) = (Stops::default(), Shares::default());
    let handed = Arc::new(AtomicUsize::new(0));
    // What the publish does once its track is up.
    let up = |ticket: &StopTicket| {
        start_share(&shares, ShareKind::Screen, ticket, || {
            let (source, resend) = (still(false, || {}), last_picture());
            let feeder = fed(
                source.clone(),
                ticket.clone(),
                resend.clone(),
                handed.clone(),
            );
            LocalShare {
                track: LocalTrack::Video(unpublished()),
                feeder: tokio::spawn(async move {
                    feeder.await;
                }),
                sent: Arc::default(),
                source,
                self_view: tap().0,
                resend,
            }
        })
    };
    let first = stops.ticket(Stream::Screen);
    stops.press(Stream::Screen);
    assert!(!up(&first), "a stopped share is not taken up");
    assert!(shares.lock().unwrap().is_empty());

    // Stopped after that, before its feeder first ran: the feeder ends without the picture.
    let second = stops.ticket(Stream::Screen);
    assert!(up(&second), "the stop before it is not its own");
    stops.press(Stream::Screen);
    let share = shares.lock().unwrap().remove(&ShareKind::Screen).unwrap();
    soon(share.feeder).await.unwrap();
    assert_eq!(handed.load(Ordering::SeqCst), 0);

    // One that nobody stops begins with the picture.
    let resend = last_picture();
    let source = still(false, || {});
    let third = stops.ticket(Stream::Screen);
    let feeder = tokio::spawn(fed(source, third, resend, handed.clone()));
    soon(async {
        while handed.load(Ordering::SeqCst) == 0 {
            tokio::task::yield_now().await;
        }
    })
    .await;
    feeder.abort();
}

/// The frame that was taken from the source before the press, and is converted when it comes, stays here.
#[tokio::test]
async fn the_frame_in_hand_at_the_stop_is_not_sent() {
    let stops = Stops::default();
    let ticket = stops.ticket(Stream::Screen);
    let source = still(true, move || stops.press(Stream::Screen));
    let handed = Arc::new(AtomicUsize::new(0));
    let stop = soon(fed(source, ticket, SharedResend::default(), handed.clone())).await;
    assert_eq!((stop, handed.load(Ordering::SeqCst)), (Stop::Ended, 0));
}

/// A share that stands still ends at the press, not at its next tick, and its picture is not repeated once more. The time
/// is the test's own: it moves only while nothing runs.
#[tokio::test(start_paused = true)]
async fn a_still_share_ends_at_the_stop_without_a_repeat() {
    let stops = Stops::default();
    let ticket = stops.ticket(Stream::Screen);
    let handed = Arc::new(AtomicUsize::new(0));
    let feeder = tokio::spawn(fed(
        still(true, || {}),
        ticket,
        SharedResend::default(),
        handed.clone(),
    ));
    while handed.load(Ordering::SeqCst) < 3 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let before = handed.load(Ordering::SeqCst);
    let pressed = tokio::time::Instant::now();
    stops.press(Stream::Screen);
    assert_eq!(soon(feeder).await.unwrap(), Stop::Ended);
    assert_eq!(pressed.elapsed(), Duration::ZERO);
    assert_eq!(handed.load(Ordering::SeqCst), before);
}

/// A publish can wait long for the network. The own tile does not show the stopped picture meanwhile.
#[tokio::test]
async fn a_share_stopped_while_it_is_published_leaves_the_own_tile() {
    let (tap, mut shown) = tap();
    let picture = to_i420(&Frame::rgba(16, 16, vec![9; 16 * 16 * 4]), (16, 16)).unwrap();
    SelfView::new(tap.clone()).offer(&picture, 1, Instant::now());
    assert_eq!(shown.borrow_and_update().len(), 1);
    let stops = Stops::default();
    let ticket = stops.ticket(Stream::Screen);
    let (publish, published) = tokio::sync::oneshot::channel::<u8>();
    let publishing =
        tokio::spawn(async move { shown_until_stopped(published, &tap, &ticket).await });
    stops.press(Stream::Screen);
    soon(shown.changed()).await.unwrap();
    assert!(shown.borrow().is_empty());
    assert!(!publishing.is_finished(), "the publish itself goes on");
    publish.send(7).unwrap();
    assert_eq!(publishing.await.unwrap(), Ok(7));
}

#[cfg(feature = "app-audio")]
#[tokio::test]
async fn a_stopped_application_sound_sends_no_more() {
    let sound = || vec![0.5f32; crate::app_audio::FRAME_SAMPLES];
    let stops = Stops::default();
    let (handed, cleared) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let counts = || {
        (
            handed.load(Ordering::SeqCst),
            cleared.load(Ordering::SeqCst),
        )
    };
    let count = |n: &AtomicUsize| n.fetch_add(1, Ordering::SeqCst);

    // Frames wait, and the capture goes on.
    let (tx, mut frames) = mpsc::channel(50);
    for _ in 0..3 {
        tx.try_send(sound()).unwrap();
    }
    let ticket = stops.ticket(Stream::AppSound);
    stops.press(Stream::AppSound);
    let hand = |_| {
        count(&handed);
        std::future::ready(true)
    };
    soon(send_app_audio(&mut frames, &ticket, hand, || {
        count(&cleared);
    }))
    .await;
    assert_eq!(counts(), (0, 1), "what waits at the encoder goes too");

    // Pressed while the encoder keeps a frame waiting: the ones behind it stay.
    let ticket = stops.ticket(Stream::AppSound);
    let hand = |_| {
        count(&handed);
        stops.press(Stream::AppSound);
        std::future::pending()
    };
    soon(send_app_audio(&mut frames, &ticket, hand, || {
        count(&cleared);
    }))
    .await;
    assert_eq!(counts(), (1, 2));

    // Pressed while the encoder takes one, and the next is at hand already.
    let ticket = stops.ticket(Stream::AppSound);
    let hand = |_| {
        count(&handed);
        stops.press(Stream::AppSound);
        std::future::ready(true)
    };
    soon(send_app_audio(&mut frames, &ticket, hand, || {
        count(&cleared);
    }))
    .await;
    assert_eq!(counts(), (2, 3));

    // The application went away by itself: what it played last is still heard.
    while frames.try_recv().is_ok() {}
    for _ in 0..2 {
        tx.try_send(sound()).unwrap();
    }
    drop(tx);
    let hand = |_| {
        count(&handed);
        std::future::ready(true)
    };
    soon(send_app_audio(
        &mut frames,
        &StopTicket::never(),
        hand,
        || {
            count(&cleared);
        },
    ))
    .await;
    assert_eq!(counts(), (4, 3));
}

/// The queued stop does the bookkeeping of a stopped stream. A report as well could reach the next start of its kind.
#[test]
fn a_stopped_share_does_not_report_its_end() {
    let (stops, (ended, mut told)) = (Stops::default(), mpsc::unbounded_channel());
    let ticket = stops.ticket(Stream::Screen);
    report_end(&ended, &ticket, ShareKind::Screen);
    assert_eq!(told.try_recv(), Ok(ShareKind::Screen));
    stops.press(Stream::Screen);
    report_end(&ended, &ticket, ShareKind::Screen);
    assert!(told.try_recv().is_err());
}

/// The wait for a stopped share's grant to end is over when it did, and after five seconds whatever happens: a camera
/// pressed then is never kept waiting longer.
#[tokio::test(start_paused = true)]
async fn the_wait_for_a_stopped_shares_grant_is_bounded() {
    let start = tokio::time::Instant::now();
    assert!(!ends(|| true).await, "it never ended");
    let waited = start.elapsed();
    assert!(waited.as_secs() == 5, "{waited:?}");

    let start = tokio::time::Instant::now();
    assert!(ends(|| start.elapsed() < Duration::from_secs(1)).await);
    assert!(start.elapsed() < Duration::from_secs(2));
}
