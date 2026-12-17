//! The call's video as images the stage draws (smooth video Task 2). The media session's loop hands each stream's newest
//! frame to the window's [`FrameFeed`]; while a stage draws video ([`FrameFeed::set_wanted`]) the feed turns the newest
//! frames into the [`RenderImage`]s the tiles draw, off the session's loop and off the UI thread, and wakes the window's
//! repaint loop. Frames nobody draws are kept as they came (their buffers are shared, not copied) and never built. The
//! UI thread only swaps the drawn image for the newest one: no app state is published for a frame, and the UI thread
//! copies no pixels.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::state::DeviceId;
use dilla_client::state::voice::ReceivedShare;
use dilla_media::{LocalVideos, RemoteFrame, RemoteVideos, ShareKind, ShareOptions, StreamKey};
use gpui::RenderImage;
use tokio::sync::{Notify, watch};

/// A screen share's quality: its frame height and its frame rate (`1080p60`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShareQuality {
    pub height: u16,
    pub fps: u8,
}

impl ShareQuality {
    /// The quality `options` chose: its resolution's height ("Source": `source_height`, the sent frame's own height,
    /// `None` while no frame was sent) and its rate.
    pub fn of_options(options: ShareOptions, source_height: Option<u32>) -> Option<Self> {
        let height = match options.resolution.frame() {
            Some((_, h)) => h,
            None => source_height?,
        };
        Some(Self {
            height: u16::try_from(height).unwrap_or(u16::MAX),
            fps: u8::try_from(options.fps).unwrap_or(u8::MAX),
        })
    }
}

/// What a screen share's tile badge says (share quality badge plan): the sharer's chosen quality, what this device
/// receives of it, and whether that is lower.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShareBadge {
    /// The sharer's chosen quality. `None`: the sharer's device sent none (an older version; and, until the protocol
    /// for it is decided, every remote sharer), so the tile shows `live` only.
    pub setting: Option<ShareQuality>,
    /// What arrives here: the newest frame's height and the rate of the last second measured. `None` until a second
    /// was measured, and always on the own preview.
    pub live: Option<ShareQuality>,
    /// `live` is lower than `setting`: its height is below the setting's, or its rate stayed under 90 % of the
    /// setting's for [`SLOW_SECONDS`] seconds in a row. Never with no setting or no live value.
    pub lower: bool,
}

/// How many measured seconds in a row a rate under 90 % of the setting's takes to count as lower.
pub const SLOW_SECONDS: u8 = 3;
/// How often the live values are measured and published, at most.
pub const SAMPLE_EVERY: Duration = Duration::from_secs(1);

/// One remote screen stream's measurement.
#[derive(Clone, Copy, Debug)]
struct Sampler {
    /// When the second being measured started, and the stream's frame counter then.
    since: Instant,
    frames: u64,
    /// The newest frame's height.
    height: u32,
    /// Measured seconds in a row whose rate was under 90 % of the setting's.
    slow: u8,
    badge: ShareBadge,
}

impl Sampler {
    fn new(at: Instant, f: &RemoteFrame, setting: Option<ShareQuality>) -> Self {
        Self {
            since: at,
            frames: f.frames,
            height: f.stream_height,
            slow: 0,
            badge: ShareBadge {
                setting,
                ..ShareBadge::default()
            },
        }
    }

    /// Measures the second that ended at `now` (`frames` decoded by then).
    fn measure(&mut self, frames: u64, now: Instant) {
        let dt = now.duration_since(self.since).as_secs_f64();
        let fps = ((frames - self.frames) as f64 / dt).round();
        let live = ShareQuality {
            height: u16::try_from(self.height).unwrap_or(u16::MAX),
            fps: fps.min(f64::from(u8::MAX)) as u8,
        };
        (self.since, self.frames) = (now, frames);
        self.badge.live = Some(live);
        self.judge();
    }

    /// `lower`, from the newest measure: a lower height at once, a slow rate after [`SLOW_SECONDS`] in a row.
    fn judge(&mut self) {
        let (Some(setting), Some(live)) = (self.badge.setting, self.badge.live) else {
            self.slow = 0;
            self.badge.lower = false;
            return;
        };
        if u32::from(live.fps) * 10 < u32::from(setting.fps) * 9 {
            self.slow = self.slow.saturating_add(1);
        } else {
            self.slow = 0;
        }
        self.badge.lower = live.height < setting.height || self.slow >= SLOW_SECONDS;
    }
}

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
    /// Each remote screen stream's measurement and badge.
    samplers: HashMap<StreamKey, Sampler>,
    /// The sharers' chosen qualities that arrived before their stream's first frame.
    settings: HashMap<StreamKey, ShareQuality>,
    /// The receipt of each sharer's setting already applied ([`FrameFeed::follow_settings`]): a new receipt is applied
    /// even when its value is the same.
    followed: HashMap<StreamKey, (u64, ShareQuality)>,
    /// When the streams were last measured: every stream is measured on this one clock, so the badges are published
    /// once a second at most however many streams there are.
    sampled_at: Option<Instant>,
    /// The quality this device's own screen share was asked for, and its sent frame's height (`None`: no own screen
    /// share runs).
    own_options: Option<ShareOptions>,
    own_height: Option<u32>,
    /// The remote screen streams whose badge read lower at the last badge change ([`FrameFeed::name_changes`]).
    lowered: std::collections::HashSet<StreamKey>,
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
    /// Moves when a badge changes ([`FrameFeed::badge_changes`]): at most once a second for the live values, never per
    /// frame.
    badges: watch::Sender<u64>,
    /// Moves when a remote share's badge starts or stops reading lower ([`FrameFeed::name_changes`]): what its tile's
    /// accessible name says ("…, now 720p 30") changes then; never for a live value alone.
    names: watch::Sender<u64>,
    /// A ticker runs ([`FrameFeed::badge_changes`]): it measures the streams once a second while a badge is observed,
    /// so a share that stops sending frames reads lower.
    ticking: AtomicBool,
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
            badges: watch::Sender::new(0),
            names: watch::Sender::new(0),
            ticking: AtomicBool::new(false),
        }
    }

    /// A badge changed: [`Self::badge_changes`] moves, and [`Self::name_changes`] too when a share's `lower` flipped.
    fn badges_moved(&self) {
        self.badges.send_modify(|n| *n += 1);
        let flipped = {
            let mut s = self.lock();
            let lowered: std::collections::HashSet<StreamKey> = s
                .samplers
                .iter()
                .filter(|(_, x)| x.badge.lower)
                .map(|(k, _)| k.clone())
                .collect();
            let flipped = lowered != s.lowered;
            s.lowered = lowered;
            flipped
        };
        if flipped {
            self.names.send_modify(|n| *n += 1);
        }
    }

    /// A counter that moves when a remote share's badge starts or stops reading lower: the share tile's accessible name
    /// changes then, so the stage that names it draws again (never once a second for a live value).
    pub fn name_changes(&self) -> watch::Receiver<u64> {
        self.names.subscribe()
    }

    /// The remote streams now. A stream that went loses its image at once; a new frame is built while it is wanted.
    pub fn set_remote(self: &Arc<Self>, next: &RemoteVideos) {
        self.set_remote_at(next, Instant::now());
    }

    /// [`Self::set_remote`] at `now`: the screen streams' live quality is measured here, as their frames land (a
    /// counter and a time per frame; the badges move once a second at most).
    pub(crate) fn set_remote_at(self: &Arc<Self>, next: &RemoteVideos, now: Instant) {
        let (gone, badges_moved) = {
            let mut s = self.lock();
            s.remote = next.clone();
            let before = s.images.remote.len();
            s.images.remote.retain(|k, _| next.contains_key(k));
            let moved = sample(&mut s, next, now);
            (s.images.remote.len() != before, moved)
        };
        if badges_moved {
            self.badges_moved();
        }
        self.landed(gone);
    }

    /// What this device sends now (its self-view): its own camera is mirrored, as a mirror shows a face; what is sent
    /// is never mirrored.
    pub fn set_local(self: &Arc<Self>, next: &LocalVideos) {
        let (gone, own_moved) = {
            let mut s = self.lock();
            s.local = next.clone();
            let before = s.images.local.len();
            s.images.local.retain(|k, _| next.contains_key(k));
            let height = next.get(&ShareKind::Screen).map(|f| f.stream_height);
            let moved = height != s.own_height;
            s.own_height = height;
            (s.images.local.len() != before, moved)
        };
        if own_moved {
            self.badges_moved();
        }
        self.landed(gone);
    }

    /// The call ended: every frame, image and badge goes.
    pub fn clear(&self) {
        {
            let mut s = self.lock();
            s.remote.clear();
            s.local.clear();
            s.images = StreamImages::default();
            s.samplers.clear();
            s.settings.clear();
            s.followed.clear();
            s.sampled_at = None;
            s.own_height = None;
            s.own_options = None;
        }
        self.badges_moved();
        self.bump();
    }

    /// The badge of the remote screen stream `key` (`None`: no such stream, or a camera). Read it when
    /// [`Self::badge_changes`] moves.
    pub fn badge(&self, key: &StreamKey) -> Option<ShareBadge> {
        self.lock().samplers.get(key).map(|s| s.badge)
    }

    /// The own screen share's preview badge: the chosen setting only (`None` while no own screen share runs). Its height
    /// is the height actually sent: the chosen one, capped at the sent frame's (a smaller window sends less), the rule
    /// the setting the call is told follows ([`Self::own_published`]).
    pub fn own_badge(&self) -> Option<ShareBadge> {
        let s = self.lock();
        let height = s.own_height?;
        Some(ShareBadge {
            setting: s.own_options.and_then(|o| {
                ShareQuality::of_options(o, Some(height)).map(|q| ShareQuality {
                    height: q.height.min(u16::try_from(height).unwrap_or(u16::MAX)),
                    ..q
                })
            }),
            live: None,
            lower: false,
        })
    }

    /// The badge counter now ([`Self::badge_changes`]'s value), without subscribing.
    pub fn badge_seq(&self) -> u64 {
        *self.badges.borrow()
    }

    /// The quality the own screen share is published at now, what the call is told (wire 10): the own preview's
    /// setting. `None` while no own screen share sends.
    pub fn own_published(&self) -> Option<ShareQuality> {
        self.own_badge().and_then(|b| b.setting)
    }

    /// A counter that moves whenever a badge changes: a stream's live value (once a second at most), a stream that
    /// came or went or restarted, a setting, the own share. Never per frame. While one is held, a ticker on the call's
    /// runtime measures the streams once a second, so a share that stops sending frames reads lower too.
    pub fn badge_changes(self: &Arc<Self>) -> watch::Receiver<u64> {
        let rx = self.badges.subscribe();
        if let Some(rt) = &self.runtime
            && !self.ticking.swap(true, Ordering::AcqRel)
        {
            let feed = Arc::downgrade(self);
            rt.spawn(async move {
                let mut every = tokio::time::interval(SAMPLE_EVERY);
                every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                loop {
                    every.tick().await;
                    let Some(feed) = feed.upgrade() else { return };
                    if feed.ticker_stops(|| feed.badges.receiver_count()) {
                        return;
                    }
                    feed.tick_at(Instant::now());
                }
            });
        }
        rx
    }

    /// Whether the ticker stops (review M4): only while nobody observes a badge (`observers`, read twice). It lowers
    /// its flag first, then looks again: a subscriber that came in between found the flag up and started no ticker,
    /// so this one takes the flag back and goes on, unless another ticker took it meanwhile.
    fn ticker_stops(&self, mut observers: impl FnMut() -> usize) -> bool {
        if observers() > 0 {
            return false;
        }
        self.ticking.store(false, Ordering::Release);
        observers() == 0 || self.ticking.swap(true, Ordering::AcqRel)
    }

    /// The once-a-second measure at `now`, with no new frame: a stream whose frames stopped reads 0 fps, and lower
    /// after [`SLOW_SECONDS`] against a setting. Measures nothing within a second of the last measure.
    pub fn tick_at(&self, now: Instant) {
        let moved = {
            let mut s = self.lock();
            measure_due(&mut s, now)
        };
        if moved {
            self.badges_moved();
        }
    }

    /// Follows the call's word on each sharer's quality (`settings`: the voice state's, by device): a setting with a
    /// receipt not applied yet is applied (a repeat of the same value too: a restarted stream lost it), and a sharer
    /// that has none any more (it stopped sharing, it left) loses its setting, kept for a stream or not.
    pub fn follow_settings(&self, settings: &BTreeMap<DeviceId, ReceivedShare>) {
        let moved = {
            let mut s = self.lock();
            let s = &mut *s;
            let now: HashMap<StreamKey, &ReceivedShare> = settings
                .iter()
                .map(|(d, r)| {
                    (
                        StreamKey {
                            device: d.hex(),
                            kind: ShareKind::Screen,
                        },
                        r,
                    )
                })
                .collect();
            let gone: Vec<StreamKey> = s
                .followed
                .keys()
                .filter(|k| !now.contains_key(*k))
                .cloned()
                .collect();
            let mut moved = false;
            for k in gone {
                s.followed.remove(&k);
                moved |= put_setting(s, &k, None);
            }
            for (k, r) in now {
                let q = ShareQuality {
                    height: r.setting.height,
                    fps: r.setting.fps,
                };
                if s.followed.get(&k).is_some_and(|(n, _)| *n == r.received) {
                    continue;
                }
                s.followed.insert(k.clone(), (r.received, q));
                moved |= put_setting(s, &k, Some(q));
            }
            moved
        };
        if moved {
            self.badges_moved();
        }
    }

    /// The quality the own screen share runs at (on its start and on each change in "Your share").
    pub fn set_own_setting(&self, options: ShareOptions) {
        let moved = {
            let mut s = self.lock();
            let moved = s.own_options != Some(options);
            s.own_options = Some(options);
            moved
        };
        if moved {
            self.badges_moved();
        }
    }

    /// The quality the sharer of `key` chose (`None`: it sent none, or it stopped). [`Self::follow_settings`] feeds it
    /// from the call's call states (wire 10). A setting kept for a stream goes with the stream, or when its counter
    /// starts again (a restarted share), until the sharer says it again.
    pub fn set_share_setting(&self, key: &StreamKey, setting: Option<ShareQuality>) {
        let moved = put_setting(&mut self.lock(), key, setting);
        if moved {
            self.badges_moved();
        }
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

/// Follows the remote screen streams of `next` at `now` (camera streams get no badge): a stream that came gets its
/// measurement (with the setting kept for it), one that went loses it, one whose counter went back (a restarted share)
/// starts afresh with nothing of the old share. Once a second at most, every stream with a full second behind it is
/// measured. Whether a badge changed.
fn sample(s: &mut Slots, next: &RemoteVideos, now: Instant) -> bool {
    let before = s.samplers.len();
    s.samplers.retain(|k, _| next.contains_key(k));
    let mut moved = s.samplers.len() != before;
    for (k, f) in next.iter().filter(|(k, _)| k.kind == ShareKind::Screen) {
        match s.samplers.get_mut(k) {
            None => {
                let setting = s.settings.remove(k);
                s.samplers.insert(k.clone(), Sampler::new(now, f, setting));
                moved = true;
            }
            // The counter went back: nothing of the old measurement stays. The call's word on the sharer's quality
            // (review M3) still holds while it follows it: a counter that restarts on this side alone (a decoder or
            // a subscription reset) keeps the setting; a share that really restarted lost it with its stream.
            Some(sampler) if f.frames < sampler.frames => {
                let followed = s.followed.get(k).map(|(_, q)| *q);
                *sampler = Sampler::new(now, f, followed);
                moved = true;
            }
            Some(sampler) => sampler.height = f.stream_height,
        }
    }
    moved | measure_due(s, now)
}

/// Once a second at most, measures every screen stream with a full second behind it, against the newest frames
/// (`s.remote`): a stream with no frame since reads 0 fps. Whether a badge changed.
fn measure_due(s: &mut Slots, now: Instant) -> bool {
    if s.sampled_at
        .is_some_and(|at| now.saturating_duration_since(at) < SAMPLE_EVERY)
    {
        return false;
    }
    s.sampled_at = Some(now);
    let mut moved = false;
    for (k, sampler) in &mut s.samplers {
        let Some(f) = s.remote.get(k) else { continue };
        if now.saturating_duration_since(sampler.since) >= SAMPLE_EVERY {
            let was = sampler.badge;
            sampler.measure(f.frames, now);
            moved |= sampler.badge != was;
        }
    }
    moved
}

/// Puts the setting of the sharer of `key` (`None`: none, or it stopped): on its stream's badge, or kept for its first
/// frame (and a kept one dropped by `None`). Whether a badge changed.
fn put_setting(s: &mut Slots, key: &StreamKey, setting: Option<ShareQuality>) -> bool {
    match s.samplers.get_mut(key) {
        Some(sampler) if sampler.badge.setting != setting => {
            sampler.badge.setting = setting;
            sampler.slow = 0;
            sampler.badge.lower = matches!(
                (setting, sampler.badge.live),
                (Some(q), Some(l)) if l.height < q.height
            );
            true
        }
        Some(_) => false,
        None => {
            match setting {
                Some(q) => s.settings.insert(key.clone(), q),
                None => s.settings.remove(key),
            };
            false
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
    use dilla_client::state::voice::ShareSetting;
    use dilla_media::ShareResolution;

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

    fn screen_of(device: &str) -> StreamKey {
        StreamKey {
            device: device.into(),
            kind: ShareKind::Screen,
        }
    }

    fn sized(frames: u64, height: u32) -> RemoteFrame {
        RemoteFrame {
            stream_height: height,
            ..frame(frames)
        }
    }

    fn q(height: u16, fps: u8) -> ShareQuality {
        ShareQuality { height, fps }
    }

    /// Hands `key` over `fps` frames a second at `height` for `secs` seconds from `t0 + from` (its counter from
    /// `start`), as the session's loop does: one hand-over per frame. The counter after the last frame.
    #[allow(clippy::too_many_arguments)]
    fn feed_for(
        feed: &Arc<FrameFeed>,
        key: &StreamKey,
        t0: Instant,
        from: Duration,
        secs: u64,
        fps: u64,
        height: u32,
        start: u64,
    ) -> u64 {
        let mut n = start;
        for i in 0..secs * fps {
            n += 1;
            let at = t0 + from + Duration::from_secs_f64((i + 1) as f64 / fps as f64);
            feed.set_remote_at(&[(key.clone(), sized(n, height))].into_iter().collect(), at);
        }
        n
    }

    /// Share quality badge Task 1: 60 frames in a second at 1080 high read `1080p60`, measured off the frames as they
    /// land (no stage needs to draw them).
    #[test]
    fn live_quality_is_measured_once_a_second() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        feed_for(&feed, &key(), t0, Duration::ZERO, 1, 60, 1080, 0);
        let badge = feed.badge(&key()).expect("a screen share has a badge");
        assert_eq!(badge.live, Some(q(1080, 60)));
    }

    /// An older sharer sends no setting (and, until the protocol decision, no remote sharer does): its tile reads the
    /// live value only, never "lower".
    #[test]
    fn a_share_without_a_setting_shows_live_only() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_remote_at(&[(key(), sized(0, 720))].into_iter().collect(), t0);
        feed_for(&feed, &key(), t0, Duration::ZERO, 2, 15, 720, 0);
        let badge = feed.badge(&key()).expect("badge");
        assert_eq!(badge.setting, None);
        assert_eq!(badge.live, Some(q(720, 15)));
        assert!(!badge.lower);
    }

    /// Camera streams get no badge.
    #[test]
    fn a_camera_has_no_badge() {
        let feed = FrameFeed::inline();
        let cam = StreamKey {
            device: "ab".into(),
            kind: ShareKind::Camera,
        };
        let t0 = Instant::now();
        feed.set_remote_at(&[(cam.clone(), sized(0, 720))].into_iter().collect(), t0);
        feed_for(&feed, &cam, t0, Duration::ZERO, 2, 30, 720, 0);
        assert_eq!(feed.badge(&cam), None);
    }

    /// "Lower": a lower height at once; a rate under 90 % of the setting's only after 3 s in a row, so one slow second
    /// does not flicker the badge; a good second clears it.
    #[test]
    fn a_slow_rate_is_lower_only_after_three_seconds() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_share_setting(&key(), Some(q(1080, 60)));
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        // 54 fps is 90 %: not lower.
        let mut n = feed_for(&feed, &key(), t0, Duration::ZERO, 1, 54, 1080, 0);
        assert!(!feed.badge(&key()).expect("badge").lower);
        n = feed_for(&feed, &key(), t0, Duration::from_secs(1), 1, 30, 1080, n);
        assert!(!feed.badge(&key()).expect("badge").lower, "one slow second");
        n = feed_for(&feed, &key(), t0, Duration::from_secs(2), 1, 30, 1080, n);
        assert!(
            !feed.badge(&key()).expect("badge").lower,
            "two slow seconds"
        );
        n = feed_for(&feed, &key(), t0, Duration::from_secs(3), 1, 30, 1080, n);
        let badge = feed.badge(&key()).expect("badge");
        assert!(badge.lower, "three slow seconds in a row");
        assert_eq!(badge.setting, Some(q(1080, 60)));
        assert_eq!(badge.live, Some(q(1080, 30)));
        n = feed_for(&feed, &key(), t0, Duration::from_secs(4), 1, 60, 1080, n);
        assert!(!feed.badge(&key()).expect("badge").lower, "recovered");
        // The low simulcast layer: lower at once.
        feed_for(&feed, &key(), t0, Duration::from_secs(5), 1, 60, 720, n);
        let badge = feed.badge(&key()).expect("badge");
        assert!(badge.lower, "a lower height is lower at once");
        assert_eq!(badge.live, Some(q(720, 60)));
    }

    /// A share that restarts (its counter starts again) or goes and comes back keeps nothing of the old share.
    #[test]
    fn a_restarted_share_forgets_the_old_values() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_share_setting(&key(), Some(q(1080, 60)));
        feed.set_remote_at(&[(key(), sized(1000, 1080))].into_iter().collect(), t0);
        feed_for(&feed, &key(), t0, Duration::ZERO, 1, 60, 1080, 1000);
        assert!(feed.badge(&key()).expect("badge").live.is_some());
        // The counter went back: a new share on the same stream.
        feed.set_remote_at(
            &[(key(), sized(1, 720))].into_iter().collect(),
            t0 + Duration::from_millis(1100),
        );
        let badge = feed.badge(&key()).expect("badge");
        assert_eq!(badge.live, None, "no live value from the old share");
        assert_eq!(badge.setting, None, "no setting from the old share");
        // The stream goes and comes back.
        feed.set_share_setting(&key(), Some(q(720, 30)));
        feed.set_remote_at(&RemoteVideos::new(), t0 + Duration::from_secs(3));
        assert_eq!(feed.badge(&key()), None);
        feed.set_remote_at(
            &[(key(), sized(1, 720))].into_iter().collect(),
            t0 + Duration::from_secs(4),
        );
        assert_eq!(feed.badge(&key()), Some(ShareBadge::default()));
    }

    /// Two people share at once: each stream has its own values.
    #[test]
    fn two_sharers_keep_their_own_values() {
        let feed = FrameFeed::inline();
        let (a, b) = (screen_of("aa"), screen_of("bb"));
        feed.set_share_setting(&a, Some(q(1440, 60)));
        let t0 = Instant::now();
        let mut na = 0;
        let mut nb = 0;
        // Both streams in every hand-over, as the session's loop passes them: a at 60 fps, b at 15.
        for i in 0..=120u64 {
            na += 1;
            if i % 4 == 0 {
                nb += 1;
            }
            let at = t0 + Duration::from_secs_f64(i as f64 / 60.0);
            feed.set_remote_at(
                &[(a.clone(), sized(na, 1440)), (b.clone(), sized(nb, 720))]
                    .into_iter()
                    .collect(),
                at,
            );
        }
        let (ba, bb) = (feed.badge(&a).expect("a"), feed.badge(&b).expect("b"));
        assert_eq!(ba.setting, Some(q(1440, 60)));
        assert_eq!(ba.live, Some(q(1440, 60)));
        assert_eq!(bb.setting, None);
        assert_eq!(bb.live, Some(q(720, 15)));
    }

    /// The badges change at most once a second, never per frame: frames move the change counter only as the stream
    /// comes and as a second's measure changes; no repaint is asked for.
    #[test]
    fn badges_are_not_published_per_frame() {
        let feed = FrameFeed::inline();
        let changes = feed.badge_changes();
        let t0 = Instant::now();
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        let after_start = *changes.borrow();
        feed_for(&feed, &key(), t0, Duration::ZERO, 1, 60, 1080, 0);
        let after_one = *changes.borrow();
        assert_eq!(after_one - after_start, 1, "one second, one publish");
        feed_for(&feed, &key(), t0, Duration::from_secs(1), 1, 60, 1080, 60);
        assert_eq!(
            *changes.borrow(),
            after_one,
            "the same value is not published again"
        );
        assert_eq!(feed.seq(), 0, "no repaint was asked for: nobody draws");
    }

    /// The sharer's own preview: the chosen setting only ("Source": the sent frame's own height), and a mid-share change
    /// is published.
    #[test]
    fn the_own_preview_shows_the_chosen_setting() {
        use dilla_media::{ShareOptions, ShareResolution};
        let feed = FrameFeed::inline();
        let changes = feed.badge_changes();
        feed.set_own_setting(ShareOptions {
            resolution: ShareResolution::P1080,
            fps: 60,
        });
        assert_eq!(feed.own_badge(), None, "no share runs");
        feed.set_local(&[(ShareKind::Screen, sized(1, 1080))].into_iter().collect());
        assert_eq!(
            feed.own_badge(),
            Some(ShareBadge {
                setting: Some(q(1080, 60)),
                live: None,
                lower: false,
            })
        );
        let before = *changes.borrow();
        feed.set_own_setting(ShareOptions {
            resolution: ShareResolution::Source,
            fps: 30,
        });
        assert!(
            *changes.borrow() > before,
            "a mid-share change is published"
        );
        feed.set_local(&[(ShareKind::Screen, sized(2, 1600))].into_iter().collect());
        assert_eq!(feed.own_badge().and_then(|b| b.setting), Some(q(1600, 30)));
        feed.set_local(&LocalVideos::new());
        assert_eq!(feed.own_badge(), None, "the share stopped");
    }

    /// Final fixes D15: a cleared feed (the call ended, a sign-out) forgets the own share's setting and which shares read
    /// lower, so the next share starts from nothing.
    #[test]
    fn a_clear_forgets_the_own_setting_and_the_lowered() {
        use dilla_media::{ShareOptions, ShareResolution};
        let feed = FrameFeed::inline();
        let options = ShareOptions {
            resolution: ShareResolution::P1080,
            fps: 60,
        };
        feed.set_own_setting(options);
        let t0 = Instant::now();
        feed.set_share_setting(&key(), Some(q(1080, 60)));
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        feed_for(&feed, &key(), t0, Duration::ZERO, 2, 60, 1080, 0);
        for tenth in 21..=70u64 {
            feed.tick_at(t0 + Duration::from_millis(tenth * 100));
        }
        assert!(
            !feed.lock().lowered.is_empty(),
            "the stalled share reads lower"
        );
        feed.clear();
        assert!(feed.lock().own_options.is_none(), "the own setting went");
        assert!(feed.lock().lowered.is_empty(), "the lowered went");
        feed.set_local(&[(ShareKind::Screen, sized(1, 1080))].into_iter().collect());
        assert_eq!(feed.own_badge().and_then(|b| b.setting), None);
    }

    /// Review of Task 1, item 1: a share that stops sending frames while it stays published reads lower within about
    /// 4 s (the feed's tick measures it at 0 fps), and the badge watch moves for it.
    #[test]
    fn a_stalled_share_reads_lower() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_share_setting(&key(), Some(q(1080, 60)));
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        feed_for(&feed, &key(), t0, Duration::ZERO, 2, 60, 1080, 0);
        assert!(!feed.badge(&key()).expect("badge").lower);
        let changes = feed.badge_changes();
        let before = *changes.borrow();
        // No frame comes after t0 + 2 s: only the tick runs, every tenth of a second here.
        let mut lower_at = None;
        for tenth in 21..=70u64 {
            feed.tick_at(t0 + Duration::from_millis(tenth * 100));
            if lower_at.is_none() && feed.badge(&key()).expect("badge").lower {
                lower_at = Some(tenth);
            }
        }
        let lower_at = lower_at.expect("the stalled share reads lower");
        assert!(
            lower_at <= 60,
            "lower {} s after the last frame",
            (lower_at - 20) as f64 / 10.0
        );
        assert_eq!(
            feed.badge(&key()).expect("badge").live.map(|l| l.fps),
            Some(0)
        );
        assert!(*changes.borrow() > before, "the badge watch moved");
        // Frames again: it recovers.
        feed_for(&feed, &key(), t0, Duration::from_secs(8), 2, 60, 1080, 120);
        assert!(!feed.badge(&key()).expect("badge").lower, "it recovers");
    }

    /// The tick measures nothing per frame: a tick within the second after the last measure changes nothing.
    #[test]
    fn a_tick_measures_once_a_second_at_most() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        feed_for(&feed, &key(), t0, Duration::ZERO, 1, 60, 1080, 0);
        let changes = feed.badge_changes();
        let before = *changes.borrow();
        feed.tick_at(t0 + Duration::from_millis(1500));
        assert_eq!(*changes.borrow(), before);
    }

    /// Review of Task 1, item 3: the own preview's setting is the height actually sent: the chosen one, capped at the
    /// sent frame's.
    #[test]
    fn the_own_preview_setting_is_capped_at_the_sent_height() {
        let feed = FrameFeed::inline();
        feed.set_own_setting(ShareOptions {
            resolution: ShareResolution::P1080,
            fps: 60,
        });
        feed.set_local(&[(ShareKind::Screen, sized(1, 720))].into_iter().collect());
        assert_eq!(feed.own_badge().and_then(|b| b.setting), Some(q(720, 60)));
        feed.set_local(&[(ShareKind::Screen, sized(2, 1440))].into_iter().collect());
        assert_eq!(feed.own_badge().and_then(|b| b.setting), Some(q(1080, 60)));
    }

    fn received(height: u16, fps: u8, n: u64) -> ReceivedShare {
        ReceivedShare {
            setting: ShareSetting { height, fps },
            received: n,
            seq: n,
        }
    }

    fn devices(list: &[([u8; 16], ReceivedShare)]) -> BTreeMap<DeviceId, ReceivedShare> {
        list.iter().map(|(d, r)| (DeviceId(*d), *r)).collect()
    }

    fn screen_of_device(d: [u8; 16]) -> StreamKey {
        StreamKey {
            device: DeviceId(d).hex(),
            kind: ShareKind::Screen,
        }
    }

    fn setting_of(feed: &FrameFeed, d: [u8; 16]) -> Option<ShareQuality> {
        feed.badge(&screen_of_device(d)).and_then(|x| x.setting)
    }

    /// Wire 10: the call's word on each sharer's quality reaches its screen tile, a mid-share change at once; two
    /// sharers stay apart.
    #[test]
    fn the_call_s_settings_reach_the_tiles() {
        let feed = FrameFeed::inline();
        let (a, b) = ([0xaa; 16], [0xbb; 16]);
        feed.set_remote_at(
            &[
                (screen_of_device(a), sized(1, 1080)),
                (screen_of_device(b), sized(1, 720)),
            ]
            .into_iter()
            .collect(),
            Instant::now(),
        );
        feed.follow_settings(&devices(&[
            (a, received(1080, 60, 1)),
            (b, received(720, 30, 2)),
        ]));
        assert_eq!(setting_of(&feed, a), Some(q(1080, 60)));
        assert_eq!(setting_of(&feed, b), Some(q(720, 30)));
        feed.follow_settings(&devices(&[
            (a, received(1440, 30, 3)),
            (b, received(720, 30, 2)),
        ]));
        assert_eq!(setting_of(&feed, a), Some(q(1440, 30)));
        assert_eq!(setting_of(&feed, b), Some(q(720, 30)));
    }

    /// A share whose stream restarted lost its setting; the sharer's repeat (the same value, a new receipt) puts it back.
    /// A sharer that stops loses its setting, kept or not: none waits for a stream that never comes.
    #[test]
    fn a_repeat_restores_a_restarted_share_and_a_stop_prunes_it() {
        let feed = FrameFeed::inline();
        let a = [0xaa; 16];
        let t0 = Instant::now();
        feed.set_remote_at(
            &[(screen_of_device(a), sized(100, 1080))]
                .into_iter()
                .collect(),
            t0,
        );
        feed.follow_settings(&devices(&[(a, received(1080, 60, 1))]));
        feed.set_remote_at(
            &[(screen_of_device(a), sized(1, 1080))]
                .into_iter()
                .collect(),
            t0 + Duration::from_millis(500),
        );
        // Review M3: the counter went back on this side only (the stream is still the sharer's, the call still says
        // its quality): the followed setting is put back at once.
        assert_eq!(
            setting_of(&feed, a),
            Some(q(1080, 60)),
            "the followed setting stays"
        );
        feed.follow_settings(&devices(&[(a, received(720, 30, 2))]));
        assert_eq!(setting_of(&feed, a), Some(q(720, 30)));
        feed.follow_settings(&devices(&[(a, received(1080, 60, 3))]));
        assert_eq!(setting_of(&feed, a), Some(q(1080, 60)));
        // A setting for a stream with no frame yet, then its sharer stops: it does not wait in the feed.
        let b = [0xbb; 16];
        feed.follow_settings(&devices(&[
            (a, received(1080, 60, 3)),
            (b, received(720, 30, 4)),
        ]));
        feed.follow_settings(&devices(&[(a, received(1080, 60, 3))]));
        assert!(feed.lock().settings.is_empty());
        feed.set_remote_at(
            &[
                (screen_of_device(a), sized(2, 1080)),
                (screen_of_device(b), sized(1, 720)),
            ]
            .into_iter()
            .collect(),
            t0 + Duration::from_secs(1),
        );
        assert_eq!(setting_of(&feed, b), None);
        assert_eq!(setting_of(&feed, a), Some(q(1080, 60)));
    }

    /// Review M4: the ticker stops only while nobody observes a badge, and a subscriber that came while it was stopping
    /// keeps it (no window is left without one).
    #[test]
    fn the_ticker_stops_only_when_nobody_observes() {
        let feed = FrameFeed::inline();
        feed.ticking.store(true, Ordering::Release);
        assert!(!feed.ticker_stops(|| 1), "observed: it goes on");
        assert!(feed.ticking.load(Ordering::Acquire));
        // Nobody before the flag goes down, someone after: it reclaims the flag and goes on.
        let mut counts = [0, 1].into_iter();
        assert!(!feed.ticker_stops(|| counts.next().unwrap_or(1)));
        assert!(feed.ticking.load(Ordering::Acquire), "still the one ticker");
        assert!(feed.ticker_stops(|| 0));
        assert!(
            !feed.ticking.load(Ordering::Acquire),
            "a new subscriber starts one"
        );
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
