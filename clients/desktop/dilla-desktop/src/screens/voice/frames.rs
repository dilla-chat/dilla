//! The call's video as images the stage draws (smooth video Task 2). The media session's loop hands each stream's newest
//! frame to the window's [`FrameFeed`]; while a stage draws video ([`FrameFeed::set_wanted`]) the feed turns the newest
//! frames into the [`RenderImage`]s the tiles draw, off the session's loop and off the UI thread, and wakes the window's
//! repaint loop. Frames nobody draws are kept as they came (their buffers are shared, not copied) and never built. The
//! UI thread only swaps the drawn image for the newest one: no app state is published for a frame, and the UI thread
//! copies no pixels.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dilla_media::{LocalVideos, RemoteFrame, RemoteVideos, ShareKind, StreamKey};
use gpui::RenderImage;
use tokio::sync::Notify;

/// One stream's newest frame as the image its tile draws.
#[derive(Clone, Debug)]
pub struct VideoImage {
    /// The stream's frame counter at this frame ([`RemoteFrame::frames`]): its tile's rate is measured from it.
    pub frames: u64,
    /// The stream's own frame height, what its tile's stat says ([`RemoteFrame::stream_height`]).
    pub stream_height: u32,
    pub image: Arc<RenderImage>,
}

/// Every stream's newest image: the remote streams' and this device's own (what it sends, for its self-view).
#[derive(Clone, Debug, Default)]
pub struct StreamImages {
    pub remote: HashMap<StreamKey, VideoImage>,
    pub local: HashMap<ShareKind, VideoImage>,
}

/// The newest frames as they came, and their images.
#[derive(Default)]
struct Slots {
    remote: RemoteVideos,
    local: LocalVideos,
    images: StreamImages,
    /// A build runs now: frames that land meanwhile are picked up by it, never by a second one.
    building: bool,
}

/// The newest frames of a window's call and their images, and the wake its repaint loop waits on. Frames come from the
/// call's runtime ([`FrameFeed::set_remote`], [`FrameFeed::set_local`]); images are read on the UI thread
/// ([`FrameFeed::images`]).
pub struct FrameFeed {
    slots: Mutex<Slots>,
    /// A stage drew video lately: only then are images built.
    wanted: AtomicBool,
    /// Where builds run: the call's runtime (a blocking task each). `None` (a test's feed): at once, on the caller.
    runtime: Option<tokio::runtime::Handle>,
    /// Bumped when an image is built or a stream goes: the loop repaints when it moved.
    seq: AtomicU64,
    /// Images built so far (what the tests count).
    built: AtomicU64,
    /// One permit at most: images built before the loop runs again wake it once.
    wake: Notify,
}

/// A feed that builds at once, on the caller ([`FrameFeed::inline`]).
impl Default for FrameFeed {
    fn default() -> Self {
        Self::with(None)
    }
}

impl FrameFeed {
    /// A feed whose images are built on `runtime`.
    pub fn on(runtime: tokio::runtime::Handle) -> Arc<FrameFeed> {
        Arc::new(Self::with(Some(runtime)))
    }

    /// A feed whose images are built at once, on the caller (a test's frames).
    pub fn inline() -> Arc<FrameFeed> {
        Arc::new(Self::with(None))
    }

    fn with(runtime: Option<tokio::runtime::Handle>) -> FrameFeed {
        FrameFeed {
            slots: Mutex::default(),
            wanted: AtomicBool::new(false),
            runtime,
            seq: AtomicU64::new(0),
            built: AtomicU64::new(0),
            wake: Notify::new(),
        }
    }

    /// The remote streams now. A stream that went loses its image at once; a new frame is built while it is wanted.
    pub fn set_remote(self: &Arc<Self>, next: &RemoteVideos) {
        let gone = {
            let mut s = self.lock();
            s.remote = next.clone();
            let before = s.images.remote.len();
            s.images.remote.retain(|k, _| next.contains_key(k));
            s.images.remote.len() != before
        };
        self.landed(gone);
    }

    /// What this device sends now (its self-view): its own camera is mirrored, as a mirror shows a face; what is sent
    /// is never mirrored.
    pub fn set_local(self: &Arc<Self>, next: &LocalVideos) {
        let gone = {
            let mut s = self.lock();
            s.local = next.clone();
            let before = s.images.local.len();
            s.images.local.retain(|k, _| next.contains_key(k));
            s.images.local.len() != before
        };
        self.landed(gone);
    }

    /// The call ended: every frame and image goes.
    pub fn clear(&self) {
        {
            let mut s = self.lock();
            s.remote.clear();
            s.local.clear();
            s.images = StreamImages::default();
        }
        self.bump();
    }

    /// Whether a stage draws this window's video: while it does, every new frame is built (and the newest at once when it
    /// starts to); while it does not, frames are kept and nothing is built.
    pub fn set_wanted(self: &Arc<Self>, wanted: bool) {
        let was = self.wanted.swap(wanted, Ordering::AcqRel);
        if wanted && !was {
            self.build();
        }
    }

    /// The newest images (the images are shared, nothing is copied).
    pub fn images(&self) -> StreamImages {
        self.lock().images.clone()
    }

    /// The frame counter: it moves with every new image.
    pub fn seq(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    /// How many images were built so far.
    pub fn built(&self) -> u64 {
        self.built.load(Ordering::Acquire)
    }

    /// Wakes when an image lands (at once if one landed since the last wake).
    pub fn notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.wake.notified()
    }

    fn landed(self: &Arc<Self>, gone: bool) {
        if gone {
            self.bump();
        }
        if self.wanted.load(Ordering::Acquire) {
            self.build();
        }
    }

    /// Starts a build of every frame newer than its image, unless one runs (it picks the new frames up).
    fn build(self: &Arc<Self>) {
        {
            let mut s = self.lock();
            if s.building {
                return;
            }
            s.building = true;
        }
        // Re-review minor: a build that panics, or a task dropped before it ran, still lets the next build start.
        let guard = Building {
            feed: self.clone(),
            armed: true,
        };
        match &self.runtime {
            Some(rt) => {
                drop(rt.spawn_blocking(move || guard.run()));
            }
            None => guard.run(),
        }
    }

    /// Builds the newest frames' images until none is newer than its image (frames that land meanwhile included), or
    /// until nobody wants them any more. Clears `building` as it stops (under the lock that checks, so a frame landing
    /// then starts the next build).
    fn build_newest(&self) {
        loop {
            let (remote, local) = {
                let mut s = self.lock();
                let remote = due(&s.remote, &s.images.remote);
                let local = due(&s.local, &s.images.local);
                if !self.wanted.load(Ordering::Acquire) || (remote.is_empty() && local.is_empty()) {
                    s.building = false;
                    return;
                }
                (remote, local)
            };
            let remote = made(remote, |_| false);
            let local = made(local, |k| *k == ShareKind::Camera);
            let n = (remote.len() + local.len()) as u64;
            {
                let mut s = self.lock();
                // A stream that went while its image was built keeps none.
                for (k, v) in remote {
                    if s.remote.contains_key(&k) {
                        s.images.remote.insert(k, v);
                    }
                }
                for (k, v) in local {
                    if s.local.contains_key(&k) {
                        s.images.local.insert(k, v);
                    }
                }
            }
            self.built.fetch_add(n, Ordering::AcqRel);
            self.bump();
        }
    }

    fn bump(&self) {
        self.seq.fetch_add(1, Ordering::AcqRel);
        self.wake.notify_one();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// A build in flight: it clears the feed's `building` if it ends without doing so itself (a panic, a task dropped unrun).
struct Building {
    feed: Arc<FrameFeed>,
    armed: bool,
}

impl Building {
    fn run(mut self) {
        self.feed.build_newest();
        self.armed = false;
    }
}

impl Drop for Building {
    fn drop(&mut self) {
        if self.armed {
            self.feed.lock().building = false;
        }
    }
}

/// The frames of `frames` whose image is missing or older (their buffers shared, not copied).
fn due<K: Clone + Ord + std::hash::Hash>(
    frames: &BTreeMap<K, RemoteFrame>,
    images: &HashMap<K, VideoImage>,
) -> Vec<(K, RemoteFrame)> {
    frames
        .iter()
        .filter(|(k, f)| images.get(*k).map(|i| i.frames) != Some(f.frames))
        .map(|(k, f)| (k.clone(), f.clone()))
        .collect()
}

/// The images of `frames` (a frame whose bytes do not fill its size makes none).
fn made<K>(frames: Vec<(K, RemoteFrame)>, mirror: impl Fn(&K) -> bool) -> Vec<(K, VideoImage)> {
    frames
        .into_iter()
        .filter_map(|(k, f)| {
            let image = image_of(&f, mirror(&k))?;
            let v = VideoImage {
                frames: f.frames,
                stream_height: f.stream_height,
                image,
            };
            Some((k, v))
        })
        .collect()
}

/// `frame` as the image gpui draws: its BGRA rows (dilla-media converts to the order gpui draws, so nothing is
/// swapped), mirrored left to right with `mirror`. dilla-media keeps the newest frame for its other readers, so its
/// buffer is copied here once (a memcpy, on a blocking thread of the call's runtime, never on the UI thread or the
/// session's loop). `None` for a frame whose bytes do not fill its size.
pub fn image_of(frame: &RemoteFrame, mirror: bool) -> Option<Arc<RenderImage>> {
    let row = frame.width as usize * 4;
    let mut bgra: Vec<u8> = frame.bgra.as_ref().clone();
    if mirror && row != 0 {
        for line in bgra.chunks_exact_mut(row) {
            line.as_chunks_mut::<4>().0.reverse();
        }
    }
    // gpui's RenderImage holds BGRA bytes in an RgbaImage's buffer.
    let buf = image::RgbaImage::from_raw(frame.width, frame.height, bgra)?;
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(buf)])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(frames: u64) -> RemoteFrame {
        RemoteFrame {
            width: 2,
            height: 1,
            bgra: Arc::new(vec![1, 2, 3, 4, 5, 6, 7, 8]),
            frames,
            stream_height: 1,
        }
    }

    fn key() -> StreamKey {
        StreamKey {
            device: "ab".into(),
            kind: ShareKind::Screen,
        }
    }

    /// Fix round 1, I3: frames that land while no stage draws video build no image; once one draws, the newest frame is
    /// built (one image, not one per frame that came meanwhile).
    #[test]
    fn frames_nobody_draws_build_no_images() {
        let feed = FrameFeed::inline();
        for n in 1..=30 {
            feed.set_remote(&[(key(), frame(n))].into_iter().collect());
        }
        assert_eq!(feed.built(), 0, "no stage drew: nothing built");
        assert!(feed.images().remote.is_empty());
        feed.set_wanted(true);
        assert_eq!(feed.built(), 1, "the newest frame only");
        assert_eq!(feed.images().remote[&key()].frames, 30);
        feed.set_wanted(false);
        feed.set_remote(&[(key(), frame(31))].into_iter().collect());
        assert_eq!(feed.built(), 1);
    }

    /// Re-review minor 4: a build that runs once nobody wants the frames any more stops and builds nothing.
    #[test]
    fn a_build_stops_when_nobody_wants_the_frames() {
        let feed = FrameFeed::inline();
        feed.set_remote(&[(key(), frame(1))].into_iter().collect());
        feed.lock().building = true;
        feed.build_newest();
        assert_eq!(feed.built(), 0, "nothing built while unwanted");
        assert!(!feed.lock().building, "the next build may start");
    }

    /// Re-review minor 5: a build whose task is dropped before it runs (its runtime gone) does not leave `building` set,
    /// which would freeze the video for the rest of the session.
    #[test]
    fn a_dropped_build_lets_the_next_one_start() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("runtime");
        let feed = FrameFeed::on(runtime.handle().clone());
        drop(runtime);
        feed.set_wanted(true);
        feed.set_remote(&[(key(), frame(1))].into_iter().collect());
        assert!(
            !feed.lock().building,
            "a build that never ran is not in flight"
        );
    }

    /// While wanted, the same frame again builds nothing; a new frame builds its image once; a stream that went takes
    /// its image with it.
    #[test]
    fn only_a_new_frame_builds_an_image() {
        let feed = FrameFeed::inline();
        feed.set_wanted(true);
        let one: RemoteVideos = [(key(), frame(1))].into_iter().collect();
        feed.set_remote(&one);
        assert_eq!(feed.seq(), 1);
        let first = feed.images().remote[&key()].image.clone();
        feed.set_remote(&one);
        assert_eq!(feed.seq(), 1, "the same frame again moves nothing");
        assert!(Arc::ptr_eq(&first, &feed.images().remote[&key()].image));
        feed.set_remote(&[(key(), frame(2))].into_iter().collect());
        assert_eq!(feed.seq(), 2);
        assert_eq!(feed.images().remote[&key()].frames, 2);
        feed.set_remote(&RemoteVideos::new());
        assert_eq!(feed.seq(), 3);
        assert!(feed.images().remote.is_empty());
    }

    /// The own camera's self-view is mirrored; the own screen and every remote stream are not.
    #[test]
    fn only_the_own_camera_is_mirrored() {
        let feed = FrameFeed::inline();
        feed.set_wanted(true);
        feed.set_local(
            &[(ShareKind::Camera, frame(1)), (ShareKind::Screen, frame(1))]
                .into_iter()
                .collect(),
        );
        feed.set_remote(&[(key(), frame(1))].into_iter().collect());
        let images = feed.images();
        let first = |i: &VideoImage| i.image.as_bytes(0).map(|b| b[0]);
        assert_eq!(first(&images.local[&ShareKind::Camera]), Some(5));
        assert_eq!(first(&images.local[&ShareKind::Screen]), Some(1));
        assert_eq!(first(&images.remote[&key()]), Some(1));
    }

    /// A build on the call's runtime: the frame lands, its image comes from a blocking task and wakes the loop.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_runtime_feed_builds_off_the_caller() {
        let feed = FrameFeed::on(tokio::runtime::Handle::current());
        feed.set_wanted(true);
        feed.set_remote(&[(key(), frame(1))].into_iter().collect());
        tokio::time::timeout(std::time::Duration::from_secs(5), feed.notified())
            .await
            .expect("woken by the build");
        assert_eq!(feed.images().remote[&key()].frames, 1);
    }
}
