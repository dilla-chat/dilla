//! The call's video as images the stage draws (smooth video Task 2). The media session's loop turns each new frame into
//! the [`RenderImage`] its tile draws, on the call's runtime, and wakes the window's repaint loop; the UI thread only
//! swaps the drawn image for the newest one. No app state is published for a frame, and the UI thread copies no pixels.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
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

/// The images a window's stage draws, and the wake its repaint loop waits on. Filled from the call's runtime
/// ([`FrameFeed::set_remote`], [`FrameFeed::set_local`]), read on the UI thread ([`FrameFeed::images`]).
#[derive(Default)]
pub struct FrameFeed {
    images: Mutex<StreamImages>,
    /// Bumped with every new frame (and when the streams go): the loop repaints when it moved.
    seq: AtomicU64,
    /// One permit at most: frames that land before the loop runs again wake it once.
    wake: Notify,
}

impl FrameFeed {
    /// The remote streams now: a stream with a new frame gets its new image (built here, off the UI thread), a stream
    /// that went loses its own. Nothing moves for a map with no new frame.
    pub fn set_remote(&self, next: &RemoteVideos) {
        let held = self.held(|i| &i.remote);
        let built = build(next, &held, |_| false);
        let moved = self.put(built, next, |i| &mut i.remote);
        if moved {
            self.bump();
        }
    }

    /// What this device sends now (its self-view): its own camera is mirrored, as a mirror shows a face; what is sent
    /// is never mirrored.
    pub fn set_local(&self, next: &LocalVideos) {
        let held = self.held(|i| &i.local);
        let built = build(next, &held, |k| *k == ShareKind::Camera);
        let moved = self.put(built, next, |i| &mut i.local);
        if moved {
            self.bump();
        }
    }

    /// The call ended: every stream's image goes.
    pub fn clear(&self) {
        *self.lock() = StreamImages::default();
        self.bump();
    }

    /// The newest images (the images are shared, nothing is copied).
    pub fn images(&self) -> StreamImages {
        self.lock().clone()
    }

    /// The frame counter: it moves with every new frame.
    pub fn seq(&self) -> u64 {
        self.seq.load(Ordering::Acquire)
    }

    /// Wakes when a frame lands (at once if one landed since the last wake).
    pub fn notified(&self) -> tokio::sync::futures::Notified<'_> {
        self.wake.notified()
    }

    fn bump(&self) {
        self.seq.fetch_add(1, Ordering::AcqRel);
        self.wake.notify_one();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, StreamImages> {
        self.images.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Each held stream's frame counter (read under the lock, which is let go before any image is built).
    fn held<K: Clone + Eq + std::hash::Hash>(
        &self,
        of: impl Fn(&StreamImages) -> &HashMap<K, VideoImage>,
    ) -> HashMap<K, u64> {
        of(&self.lock())
            .iter()
            .map(|(k, v)| (k.clone(), v.frames))
            .collect()
    }

    /// Puts the `built` images in and drops the streams `next` no longer has. Whether anything changed.
    fn put<K: Clone + Ord + std::hash::Hash>(
        &self,
        built: Vec<(K, VideoImage)>,
        next: &BTreeMap<K, RemoteFrame>,
        of: impl Fn(&mut StreamImages) -> &mut HashMap<K, VideoImage>,
    ) -> bool {
        let mut images = self.lock();
        let map = of(&mut images);
        let before = map.len();
        map.retain(|k, _| next.contains_key(k));
        let mut moved = map.len() != before;
        for (k, image) in built {
            map.insert(k, image);
            moved = true;
        }
        moved
    }
}

/// The images of the streams in `next` whose frame is new to `held`.
fn build<K: Clone + Ord + std::hash::Hash>(
    next: &BTreeMap<K, RemoteFrame>,
    held: &HashMap<K, u64>,
    mirror: impl Fn(&K) -> bool,
) -> Vec<(K, VideoImage)> {
    next.iter()
        .filter(|(k, f)| held.get(*k) != Some(&f.frames))
        .filter_map(|(k, f)| {
            image_of(f, mirror(k)).map(|image| {
                let v = VideoImage {
                    frames: f.frames,
                    stream_height: f.stream_height,
                    image,
                };
                (k.clone(), v)
            })
        })
        .collect()
}

/// `frame` as the image gpui draws: its BGRA rows (dilla-media converts to the order gpui draws, so nothing is
/// swapped), mirrored left to right with `mirror`. dilla-media keeps the newest frame for its other readers, so its
/// buffer is copied here once (a memcpy, on the call's runtime, never on the UI thread). `None` for a frame whose bytes
/// do not fill its size.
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

    /// A map with no new frame builds nothing and wakes nobody; a new frame builds its image once; a stream that went
    /// takes its image with it.
    #[test]
    fn only_a_new_frame_builds_an_image() {
        let feed = FrameFeed::default();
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
        let feed = FrameFeed::default();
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
}
