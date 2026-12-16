//! The pictures the screens draw (wire 9): a person's profile picture on every avatar, a server's icon on the rail and in
//! the server header. The client runtime (`dilla_client::features::avatars`) fetches, opens and decodes them; this module
//! turns a decoded [`Picture`] into what GPUI draws ([`AvatarPicture`]) and keeps the stills, least recently used first,
//! within the runtime's own decoded budget.
//!
//! A screen asks [`user_picture`] or [`server_icon`] while it builds a view, naming the window it draws in. A picture that
//! is not ready (unknown, still downloading, bad, answered 404) answers `None`, and the view draws today's initials disc.
//! The first ask of a target tells the runtime what the screen wants, at the given [`FetchPriority`]; the runtime does the
//! fetching, never the UI. Nothing here logs an id, a blob or a name.
//!
//! Each window reads the client its shell draws ([`serve`]); the pictures, the wants and the state a window's ask meets
//! are that client's alone, so one instance's ask never reaches another instance's runtime or server. A client's side is
//! dropped with it ([`release`]).
//!
//! Only a picture's still is held (BGRA). Its animation's frames and its offline row's desaturated still are built when
//! they are drawn: an animation's frames weigh megabytes, and holding them for every avatar on screen would not fit.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::avatars::{
    AvatarTarget, DECODED_BUDGET, FetchPriority, Picture, RgbaFrame,
};
use dilla_client::state::{AppState, CommunityId, UserId};
use dilla_desktop_ui::components::avatar::{AvatarPicture, Lazy, bury, sweep};
use dilla_desktop_ui::components::members::OFFLINE_GRAYSCALE;
use gpui::{App, Global, RenderImage, WindowId};

type Want = Rc<dyn Fn(AvatarTarget, FetchPriority)>;
pub(crate) type Load = Rc<dyn Fn(&[u8; 32]) -> Option<Arc<Picture>>>;

/// One client's side: the state its shell last drew, the runtime's two doors (what a screen wants, the decoded picture of a
/// blob) and the stills built from them.
struct Side {
    state: Arc<AppState>,
    want: Want,
    load: Load,
    cache: RefCell<Cache>,
}

/// One decoded picture as GPUI draws it, and what its still weighs (twice: the desaturated one is built beside it).
struct Held {
    blob: [u8; 32],
    picture: AvatarPicture,
    /// Whether it was built with an animation.
    animated: bool,
    bytes: usize,
}

impl Drop for Held {
    /// A still evicted, replaced or released leaves the GPU with its last holder (the avatars drawing it keep it until then).
    fn drop(&mut self) {
        bury(self.picture.still.clone());
    }
}

/// An offline row's desaturated still, built on the first ask: it is buried for the GPU when the last copy of its picture goes.
#[derive(Default)]
struct Gray(RefCell<Option<Arc<RenderImage>>>);

impl Drop for Gray {
    fn drop(&mut self) {
        if let Some(gray) = self.0.take() {
            bury(gray);
        }
    }
}

/// The stills by blob, least recently used first, within `budget` bytes (the custom emoji keep theirs the same way,
/// `emoji_images`).
pub(crate) struct Cache {
    budget: usize,
    bytes: usize,
    held: VecDeque<Held>,
}

/// The pictures every client's windows draw, by the client's serial. A GPUI global; a view holding only `&App` resolves
/// through it.
#[derive(Default)]
pub struct AvatarImages {
    sides: HashMap<u64, Side>,
    budget: Option<usize>,
}

impl Global for AvatarImages {}

/// The client a window draws (per window: closed with it).
struct Scope(u64);

impl AvatarImages {
    #[cfg(test)]
    fn with_budget(budget: usize) -> Self {
        Self {
            sides: HashMap::new(),
            budget: Some(budget),
        }
    }

    /// The decoded bytes `serial`'s client holds.
    #[cfg(test)]
    fn bytes(&self, serial: u64) -> usize {
        self.sides
            .get(&serial)
            .map_or(0, |s| s.cache.borrow().bytes)
    }

    #[cfg(test)]
    fn len(&self, serial: u64) -> usize {
        self.sides
            .get(&serial)
            .map_or(0, |s| s.cache.borrow().held.len())
    }

    fn add(&mut self, serial: u64, state: Arc<AppState>, want: Want, load: Load) {
        let budget = self.budget.unwrap_or(DECODED_BUDGET);
        self.sides.insert(
            serial,
            Side {
                state,
                want,
                load,
                cache: RefCell::new(Cache {
                    budget,
                    bytes: 0,
                    held: VecDeque::new(),
                }),
            },
        );
    }

    /// The picture of `target` for `serial`'s client: its record's blob once the runtime holds the bytes and the decode is
    /// done, else `None` (and the screen's want is told to that client's runtime, which coalesces it).
    fn resolve(
        &self,
        serial: u64,
        target: AvatarTarget,
        priority: FetchPriority,
        reduce_motion: bool,
    ) -> Option<AvatarPicture> {
        let side = self.sides.get(&serial)?;
        let reference = match target {
            AvatarTarget::User(u) => side.state.avatars.users.get(&u),
            AvatarTarget::Community(c) => side.state.avatars.icons.get(&c),
        };
        // Tell the runtime on every ask: a want already held only refreshes its order, and a person with no picture is
        // how the runtime learns to look for one.
        (side.want)(target, priority);
        let reference = reference.filter(|r| r.ready)?;
        // A held picture is used as it is, unless it lacks the animation an animated picture now may show (the runtime
        // decoded it as a still while Reduce Motion was on).
        let held = side.cache.borrow_mut().get(&reference.blob);
        if let Some((picture, animated)) = &held
            && (*animated || !reference.animated || reduce_motion)
        {
            return Some(picture.clone());
        }
        let Some(decoded) = (side.load)(&reference.blob) else {
            return held.map(|(p, _)| p);
        };
        let (picture, animated, bytes) = build(&reference.blob, &decoded, &side.load);
        side.cache
            .borrow_mut()
            .insert(reference.blob, picture.clone(), animated, bytes);
        Some(picture)
    }
}

impl Cache {
    /// An empty cache that holds at most `budget` bytes.
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            budget,
            bytes: 0,
            held: VecDeque::new(),
        }
    }

    /// `blob`'s picture, now the most recently used.
    pub(crate) fn get(&mut self, blob: &[u8; 32]) -> Option<(AvatarPicture, bool)> {
        let at = self.held.iter().position(|h| &h.blob == blob)?;
        let held = self.held.remove(at)?;
        let got = (held.picture.clone(), held.animated);
        self.held.push_back(held);
        Some(got)
    }

    /// Keeps `picture` as the most recently used, then lets the least recently used go until the budget holds (the newest
    /// always stays).
    pub(crate) fn insert(
        &mut self,
        blob: [u8; 32],
        picture: AvatarPicture,
        animated: bool,
        bytes: usize,
    ) {
        if let Some(at) = self.held.iter().position(|h| h.blob == blob)
            && let Some(old) = self.held.remove(at)
        {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
        self.held.push_back(Held {
            blob,
            picture,
            animated,
            bytes,
        });
        while self.bytes > self.budget && self.held.len() > 1 {
            if let Some(old) = self.held.pop_front() {
                self.bytes -= old.bytes;
            }
        }
    }
}

/// Hands `window`'s resolvers the state this render of `client`'s shell draws.
pub fn serve(client: &Rc<Client>, window: WindowId, state: &Arc<AppState>, cx: &mut App) {
    serve_with(client.serial(), window, state, cx, || {
        let avatars = client.avatars();
        let reader = avatars.clone();
        (
            Rc::new(move |target, priority| avatars.want(target, priority)),
            Rc::new(move |blob| reader.picture(blob)),
        )
    });
}

/// The serial a fixture's side is kept under (a client's serial starts at 1).
const FIXTURE_SERIAL: u64 = 0;

/// A fixture has no client: its window is served a side whose runtime doors are the fixture's (what a screen wants goes
/// nowhere, and a blob's decoded picture is the one the fixture made, `fixture::avatars`), the same side a client's window is
/// served ([`serve`]), so the screens resolve a fixture's pictures through the code they resolve a client's with.
pub fn serve_fixture(
    window: WindowId,
    state: &Arc<AppState>,
    pictures: HashMap<[u8; 32], Arc<Picture>>,
    cx: &mut App,
) {
    serve_with(FIXTURE_SERIAL, window, state, cx, || {
        (
            Rc::new(|_, _| {}),
            Rc::new(move |blob| pictures.get(blob).cloned()),
        )
    });
}

/// [`serve`] for a client known by its serial; `doors` makes its runtime's two doors the first time it is served.
fn serve_with(
    serial: u64,
    window: WindowId,
    state: &Arc<AppState>,
    cx: &mut App,
    doors: impl FnOnce() -> (Want, Load),
) {
    crate::per_window::set(window, Some(Scope(serial)), cx);
    let images = cx.default_global::<AvatarImages>();
    match images.sides.get_mut(&serial) {
        Some(side) => side.state = state.clone(),
        None => {
            let (want, load) = doors();
            images.add(serial, state.clone(), want, load);
        }
    }
    // What the last renders let go (an evicted still, a stopped play's frames) leaves the GPU.
    sweep(cx);
}

/// `client` goes (Sign out, Forget): what its windows resolved against, its pictures and its runtime's doors are dropped,
/// so nothing here keeps the client alive.
pub fn release(client: &Rc<Client>, cx: &mut App) {
    release_serial(client.serial(), cx);
}

fn release_serial(serial: u64, cx: &mut App) {
    if cx.has_global::<AvatarImages>() {
        cx.global_mut::<AvatarImages>().sides.remove(&serial);
    }
    crate::per_window::retain::<Scope>(cx, |_, s| s.0 != serial);
    sweep(cx);
}

fn resolve_for(
    window: WindowId,
    target: AvatarTarget,
    priority: FetchPriority,
    cx: &App,
) -> Option<AvatarPicture> {
    let serial = crate::per_window::get::<Scope>(window, cx)?.0;
    cx.try_global::<AvatarImages>()?
        .resolve(serial, target, priority, cx.reduce_motion())
}

/// The picture of `user` as `window`'s client has it, once it is decoded; asks for it at `priority` as the screen draws.
pub fn user_picture(
    window: WindowId,
    user: UserId,
    priority: FetchPriority,
    cx: &App,
) -> Option<AvatarPicture> {
    resolve_for(window, AvatarTarget::User(user), priority, cx)
}

/// The icon of `community`, once it is decoded. A rail shows every server's, so it is wanted as visible.
pub fn server_icon(window: WindowId, community: CommunityId, cx: &App) -> Option<AvatarPicture> {
    resolve_for(
        window,
        AvatarTarget::Community(community),
        FetchPriority::Visible,
        cx,
    )
}

/// A person's picture for an avatar that may be a Bot's: a Bot never shows one, so it is neither asked for nor drawn.
pub fn person_picture(
    window: WindowId,
    user: UserId,
    bot: bool,
    priority: FetchPriority,
    cx: &App,
) -> Option<AvatarPicture> {
    if bot {
        return None;
    }
    user_picture(window, user, priority, cx)
}

/// `rgba` as GPUI draws it: BGRA, with its delay.
fn bgra_frame(rgba: &RgbaFrame, delay: image::Delay) -> Option<image::Frame> {
    let mut raw = rgba.rgba.to_vec();
    for px in raw.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    image::RgbaImage::from_raw(rgba.w, rgba.h, raw)
        .map(|buf| image::Frame::from_parts(buf, 0, 0, delay))
}

/// CSS `grayscale(amount)` over BGRA bytes (the luminance matrix of Filter Effects, as `members::grayscale` for a fill).
pub fn desaturate(bgra: &[u8], amount: f32) -> Vec<u8> {
    let s = 1. - amount.clamp(0., 1.);
    let mut out = bgra.to_vec();
    for px in out.as_chunks_mut::<4>().0 {
        let (b, g, r) = (f32::from(px[0]), f32::from(px[1]), f32::from(px[2]));
        let mix =
            |kr: f32, kg: f32, kb: f32| (kr * r + kg * g + kb * b).round().clamp(0., 255.) as u8;
        px[2] = mix(
            0.2126 + 0.7874 * s,
            0.7152 - 0.7152 * s,
            0.0722 - 0.0722 * s,
        );
        px[1] = mix(
            0.2126 - 0.2126 * s,
            0.7152 + 0.2848 * s,
            0.0722 - 0.0722 * s,
        );
        px[0] = mix(
            0.2126 - 0.2126 * s,
            0.7152 - 0.7152 * s,
            0.0722 + 0.9278 * s,
        );
    }
    out
}

/// What GPUI draws for `picture`: the still now, the animation's frames and the offline still when they are asked for. The
/// bytes are the still's, twice (the offline one is built beside it).
pub(crate) fn build(
    blob: &[u8; 32],
    picture: &Picture,
    load: &Load,
) -> (AvatarPicture, bool, usize) {
    // A frame buffer that does not fit its size (the runtime never hands one over) leaves an empty still, drawn as nothing:
    // the picture then falls back to the initials in the caller's `None`.
    let frame = bgra_frame(&picture.still, image::Delay::from_numer_denom_ms(0, 1));
    let bytes = picture.still.rgba.len() * 2;
    let still = Arc::new(RenderImage::new(frame.into_iter().collect::<Vec<_>>()));
    let animated = picture.frames.as_ref().is_some_and(|f| f.len() > 1);
    // The desaturated still, built on its first ask and then held with the still.
    let offline = {
        let (still, made) = (still.clone(), Gray::default());
        Lazy::new(move || {
            if let Some(g) = made.0.borrow().as_ref() {
                return Some(g.clone());
            }
            let (w, h) = {
                let size = still.size(0);
                (size.width.0 as u32, size.height.0 as u32)
            };
            let raw = desaturate(still.as_bytes(0)?, OFFLINE_GRAYSCALE);
            let gray = image::RgbaImage::from_raw(w, h, raw)
                .map(|buf| {
                    image::Frame::from_parts(buf, 0, 0, image::Delay::from_numer_denom_ms(0, 1))
                })
                .map(|f| Arc::new(RenderImage::new(vec![f])))?;
            *made.0.borrow_mut() = Some(gray.clone());
            Some(gray)
        })
    };
    // The animation's frames are read from the runtime when a hover (or `Always`) plays them, and weakly held: they are
    // alive while an avatar draws them and no longer. The door is held weakly too, so a released client is not kept alive
    // by a picture in a drawn tree.
    let animation = animated.then(|| {
        let (door, blob, live) = (
            Rc::downgrade(load),
            *blob,
            RefCell::new(std::sync::Weak::new()),
        );
        Lazy::new(move || {
            if let Some(frames) = live.borrow().upgrade() {
                return Some(frames);
            }
            let load: Rc<_> = Weak::upgrade(&door)?;
            let decoded = load(&blob)?;
            let all: Vec<image::Frame> = decoded
                .frames
                .as_ref()?
                .iter()
                .filter_map(|(rgba, delay)| {
                    bgra_frame(rgba, image::Delay::from_saturating_duration(*delay))
                })
                .collect();
            (all.len() > 1).then(|| {
                let frames = Arc::new(RenderImage::new(all));
                *live.borrow_mut() = Arc::downgrade(&frames);
                frames
            })
        })
    });
    (
        AvatarPicture {
            still,
            animation,
            offline: Some(offline),
        },
        animated,
        bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::avatars::PictureRef;
    use std::cell::RefCell;
    use std::time::Duration;

    fn user(n: u8) -> UserId {
        UserId([n; 16])
    }

    fn frame(w: u32, h: u32, rgba: [u8; 4]) -> RgbaFrame {
        RgbaFrame {
            w,
            h,
            rgba: rgba.repeat((w * h) as usize).into(),
        }
    }

    fn still_picture(rgba: [u8; 4]) -> Arc<Picture> {
        Arc::new(Picture {
            still: frame(2, 2, rgba),
            frames: None,
        })
    }

    fn animated_picture(n: u8) -> Arc<Picture> {
        Arc::new(Picture {
            still: frame(2, 2, [n, n, n, 255]),
            frames: Some(
                vec![
                    (frame(2, 2, [n, n, n, 255]), Duration::from_millis(40)),
                    (frame(2, 2, [n + 1, n, n, 255]), Duration::from_millis(120)),
                ]
                .into(),
            ),
        })
    }

    /// What a client's runtime was told, and how often its pictures were read.
    #[derive(Default)]
    struct Fake {
        wants: RefCell<Vec<(AvatarTarget, FetchPriority)>>,
        loads: RefCell<usize>,
    }

    /// `serial`'s side over `state`, answering `pictures` by blob.
    fn serving(
        images: &mut AvatarImages,
        serial: u64,
        state: AppState,
        pictures: Vec<([u8; 32], Arc<Picture>)>,
    ) -> Rc<Fake> {
        let fake = Rc::new(Fake::default());
        let (f1, f2) = (fake.clone(), fake.clone());
        images.add(
            serial,
            Arc::new(state),
            Rc::new(move |t, p| f1.wants.borrow_mut().push((t, p))),
            Rc::new(move |blob| {
                *f2.loads.borrow_mut() += 1;
                pictures
                    .iter()
                    .find(|(b, _)| b == blob)
                    .map(|(_, p)| p.clone())
            }),
        );
        fake
    }

    fn with_user(state: &mut AppState, u: UserId, blob: u8, animated: bool, ready: bool) {
        state.avatars.users.insert(
            u,
            PictureRef {
                blob: [blob; 32],
                animated,
                ready,
            },
        );
    }

    fn ask(images: &AvatarImages, n: u8) -> Option<AvatarPicture> {
        images.resolve(
            1,
            AvatarTarget::User(user(n)),
            FetchPriority::Visible,
            false,
        )
    }

    /// A picture that is not ready draws as initials (`None`), and its want reaches the runtime at the screen's priority; so
    /// does a person with no picture. A ready one answers its still.
    #[test]
    fn a_not_ready_picture_resolves_to_none_and_wants_it() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, false);
        with_user(&mut state, user(2), 8, false, true);
        let mut images = AvatarImages::default();
        let fake = serving(
            &mut images,
            1,
            state,
            vec![([8; 32], still_picture([1, 2, 3, 255]))],
        );
        assert!(
            images
                .resolve(1, AvatarTarget::User(user(1)), FetchPriority::Call, false)
                .is_none()
        );
        assert!(ask(&images, 3).is_none());
        assert_eq!(
            *fake.wants.borrow(),
            vec![
                (AvatarTarget::User(user(1)), FetchPriority::Call),
                (AvatarTarget::User(user(3)), FetchPriority::Visible),
            ]
        );
        assert_eq!(*fake.loads.borrow(), 0, "a not-ready blob is never read");
        let got = images
            .resolve(1, AvatarTarget::User(user(2)), FetchPriority::Own, false)
            .expect("ready");
        assert!(got.animation.is_none());
        assert_eq!(got.still.size(0).width.0, 2);
        assert_eq!(got.still.as_bytes(0).expect("pixels")[..4], [3, 2, 1, 255]);
        assert_eq!(
            fake.wants.borrow().last().map(|w| w.1),
            Some(FetchPriority::Own)
        );
    }

    /// A ready record whose decoded picture the runtime does not hold yet (it queues the decode) is initials too.
    #[test]
    fn a_ready_blob_not_yet_decoded_is_initials() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, true);
        let mut images = AvatarImages::default();
        let fake = serving(&mut images, 1, state, vec![]);
        assert!(ask(&images, 1).is_none());
        assert_eq!(*fake.loads.borrow(), 1);
        assert_eq!(images.len(1), 0);
    }

    /// A built picture is held: the runtime is read once, and the next ask answers from the cache.
    #[test]
    fn a_decoded_picture_is_built_once() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, true);
        let mut images = AvatarImages::default();
        let fake = serving(
            &mut images,
            1,
            state,
            vec![([7; 32], still_picture([9, 9, 9, 255]))],
        );
        for _ in 0..3 {
            assert!(ask(&images, 1).is_some());
        }
        assert_eq!(*fake.loads.borrow(), 1);
        // The still, and room for its desaturated twin.
        assert_eq!((images.len(1), images.bytes(1)), (1, 2 * 2 * 2 * 4));
    }

    /// An animation's frames are read when they are asked for, with their delays, and held only while someone draws them: the
    /// cache holds the still alone.
    #[test]
    fn an_animation_keeps_its_frames_and_delays_only_while_drawn() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, true, true);
        let mut images = AvatarImages::default();
        let fake = serving(&mut images, 1, state, vec![([7; 32], animated_picture(1))]);
        let got = ask(&images, 1).expect("ready");
        assert_eq!(*fake.loads.borrow(), 1, "the frames are not built yet");
        assert_eq!(images.bytes(1), 2 * 2 * 2 * 4, "the cache holds the still");
        let animation = got.animation.expect("animated");
        let frames = animation.get().expect("frames");
        assert_eq!(*fake.loads.borrow(), 2);
        assert_eq!(frames.frame_count(), 2);
        assert_eq!(Duration::from(frames.delay(0)), Duration::from_millis(40));
        assert_eq!(Duration::from(frames.delay(1)), Duration::from_millis(120));
        // Held by a drawer: the next ask is the same frames, with no new read.
        let again = animation.get().expect("frames");
        assert!(Arc::ptr_eq(&frames, &again));
        assert_eq!(*fake.loads.borrow(), 2);
        // Let go by the drawers: gone, and built again on the next play.
        drop((frames, again));
        assert!(animation.get().is_some());
        assert_eq!(*fake.loads.borrow(), 3);
        assert_eq!(images.bytes(1), 2 * 2 * 2 * 4, "still only, throughout");
    }

    /// With Reduce Motion on when the runtime decoded only the still, the still is used; once the frames are there (and
    /// Reduce Motion is off) the picture is rebuilt with its animation.
    #[test]
    fn a_still_decoded_under_reduce_motion_gains_its_animation() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, true, true);
        let mut images = AvatarImages::default();
        let still_only = still_picture([1, 1, 1, 255]);
        let fake = serving(&mut images, 1, state, vec![([7; 32], still_only)]);
        assert!(ask(&images, 1).expect("ready").animation.is_none());
        assert_eq!(*fake.loads.borrow(), 1);
        // Reduce Motion still on: the held still answers.
        let target = AvatarTarget::User(user(1));
        assert!(
            images
                .resolve(1, target, FetchPriority::Visible, true)
                .is_some()
        );
        assert_eq!(*fake.loads.borrow(), 1);
    }

    /// Five maximal animations on screen, none hovered: all stay resident as stills (the cache is sized to the stills), none
    /// is rebuilt across renders, and only the one that plays builds its frames.
    #[test]
    fn many_animated_pictures_stay_resident_as_stills() {
        let mut state = AppState::default();
        for n in 1..=5 {
            with_user(&mut state, user(n), n, true, true);
        }
        // Room for five stills (and their twins), where five sets of frames would not fit.
        let mut images = AvatarImages::with_budget(5 * 32);
        let fake = serving(
            &mut images,
            1,
            state,
            (1..=5).map(|n| ([n; 32], animated_picture(n))).collect(),
        );
        let mut pictures = Vec::new();
        for _ in 0..3 {
            pictures = (1..=5).map(|n| ask(&images, n).expect("ready")).collect();
        }
        assert_eq!((images.len(1), images.bytes(1)), (5, 5 * 32));
        assert_eq!(*fake.loads.borrow(), 5, "built once each, across 3 renders");
        // One plays: its frames are read, the others' are not.
        let playing = pictures[2].animation.as_ref().expect("animated").get();
        assert!(playing.is_some());
        assert_eq!(*fake.loads.borrow(), 6);
        assert_eq!(images.len(1), 5, "still all resident");
    }

    /// The least recently used picture goes first when the decoded budget is passed; the newest always stays.
    #[test]
    fn the_budget_drops_the_least_recently_used() {
        let mut state = AppState::default();
        for n in 1..=3 {
            with_user(&mut state, user(n), n, false, true);
        }
        // 32 bytes a picture (still and twin): room for two.
        let mut images = AvatarImages::with_budget(64);
        serving(
            &mut images,
            1,
            state,
            (1..=3)
                .map(|n| ([n; 32], still_picture([n, n, n, 255])))
                .collect(),
        );
        for n in [1, 2, 1, 3] {
            ask(&images, n);
        }
        let kept: Vec<u8> = images.sides[&1]
            .cache
            .borrow()
            .held
            .iter()
            .map(|h| h.blob[0])
            .collect();
        assert_eq!(kept, vec![1, 3], "2 was the least recently used");
        assert_eq!(images.bytes(1), 64);
    }

    /// A server's icon is wanted as a visible picture of its community and resolves like a person's.
    #[test]
    fn a_server_icon_resolves_from_the_icons() {
        let c = CommunityId([5; 16]);
        let mut state = AppState::default();
        state.avatars.icons.insert(
            c,
            PictureRef {
                blob: [4; 32],
                animated: false,
                ready: true,
            },
        );
        let mut images = AvatarImages::default();
        let fake = serving(
            &mut images,
            1,
            state,
            vec![([4; 32], still_picture([8, 8, 8, 255]))],
        );
        let visible =
            |c| images.resolve(1, AvatarTarget::Community(c), FetchPriority::Visible, false);
        assert!(visible(c).is_some());
        assert!(visible(CommunityId([6; 16])).is_none());
        assert_eq!(fake.wants.borrow().len(), 2);
    }

    /// CSS `grayscale(0.7)` of a red pixel (BGRA bytes), as the filter's matrix gives it; full grayscale is the luminance.
    #[test]
    fn desaturating_follows_the_grayscale_matrix() {
        // R 255: r' = (0.2126 + 0.7874 * 0.3) * 255 = 114.4, g' = b' = 0.2126 * 0.7 * 255 = 37.9; alpha untouched.
        assert_eq!(desaturate(&[0, 0, 255, 200], 0.7), vec![38, 38, 114, 200]);
        // A gray pixel is its own luminance.
        assert_eq!(
            desaturate(&[100, 100, 100, 255], 0.7),
            vec![100, 100, 100, 255]
        );
        // Full: all three channels the luminance 0.2126 R + 0.7152 G + 0.0722 B = 54.2 for red.
        assert_eq!(desaturate(&[0, 0, 255, 255], 1.0), vec![54, 54, 54, 255]);
        // No filter: unchanged.
        assert_eq!(desaturate(&[10, 20, 30, 255], 0.0), vec![10, 20, 30, 255]);
    }

    /// A built picture carries the desaturated still an offline row draws: its pixels are the filter's, its size the
    /// still's; asking for it twice builds it once.
    #[test]
    fn a_built_picture_carries_its_offline_still() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, true);
        let mut images = AvatarImages::default();
        // A red 2 x 2 still.
        serving(
            &mut images,
            1,
            state,
            vec![([7; 32], still_picture([255, 0, 0, 255]))],
        );
        let picture = ask(&images, 1).expect("ready");
        let offline = picture.offline();
        assert!(!Arc::ptr_eq(&offline.still, &picture.still));
        assert_eq!(offline.still.size(0).width.0, 2);
        assert_eq!(
            offline.still.as_bytes(0).expect("pixels")[..4],
            [38, 38, 114, 255]
        );
        assert_eq!(
            picture.still.as_bytes(0).expect("pixels")[..4],
            [0, 0, 255, 255]
        );
        assert!(Arc::ptr_eq(&picture.offline().still, &offline.still));
    }

    /// Two instances in one process: a window's ask meets its own client's runtime and no other's; the window of the in-call
    /// instance (the overlay's) resolves against that instance even when the other instance's window drew last.
    #[gpui::test]
    fn a_window_resolves_only_against_its_own_client(cx: &mut gpui::TestAppContext) {
        let window_id = |cx: &mut gpui::TestAppContext| {
            let vcx = cx.add_empty_window();
            vcx.update(|window, _| window.window_handle().window_id())
        };
        let (a, b, unserved) = (window_id(cx), window_id(cx), window_id(cx));
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, true);
        let (fake_a, fake_b) = cx.update(|cx| {
            let state = Arc::new(state);
            let mut fakes = Vec::new();
            for (serial, window) in [(1, a), (2, b)] {
                let fake = Rc::new(Fake::default());
                let (f1, f2) = (fake.clone(), fake.clone());
                serve_with(serial, window, &state, cx, move || {
                    (
                        Rc::new(move |t, p| f1.wants.borrow_mut().push((t, p))),
                        Rc::new(move |_| {
                            *f2.loads.borrow_mut() += 1;
                            Some(still_picture([1, 2, 3, 255]))
                        }),
                    )
                });
                fakes.push(fake);
            }
            (fakes[0].clone(), fakes[1].clone())
        });
        cx.update(|cx| {
            // B drew last; a want for A's window still lands in A's runtime alone.
            assert!(user_picture(a, user(1), FetchPriority::Call, cx).is_some());
            assert_eq!(fake_a.wants.borrow().len(), 1);
            assert!(
                fake_b.wants.borrow().is_empty(),
                "never reaches the other instance"
            );
            assert_eq!(*fake_b.loads.borrow(), 0);
            assert!(user_picture(b, user(1), FetchPriority::Visible, cx).is_some());
            assert_eq!(fake_b.wants.borrow().len(), 1);
            assert_eq!(fake_a.wants.borrow().len(), 1);
            // A window no shell served resolves nothing and asks nothing of anyone.
            assert!(user_picture(unserved, user(1), FetchPriority::Visible, cx).is_none());
            assert!(server_icon(unserved, CommunityId([1; 16]), cx).is_none());
            assert_eq!(fake_a.wants.borrow().len() + fake_b.wants.borrow().len(), 2);
        });
    }

    /// A client's release drops its side: its doors, its state and its pictures, and the windows' scope onto it.
    #[gpui::test]
    fn release_drops_everything_the_client_held(cx: &mut gpui::TestAppContext) {
        let vcx = cx.add_empty_window();
        let window = vcx.update(|window, _| window.window_handle().window_id());
        let probe = Arc::new(());
        let state = Arc::new(AppState::default());
        cx.update(|cx| {
            let (p1, p2) = (probe.clone(), probe.clone());
            serve_with(7, window, &state, cx, move || {
                (
                    Rc::new(move |_, _| drop(p1.clone())),
                    Rc::new(move |_| {
                        drop(p2.clone());
                        None
                    }),
                )
            });
        });
        assert_eq!(Arc::strong_count(&probe), 3, "the doors hold the probe");
        assert_eq!(Arc::strong_count(&state), 2, "the side holds the state");
        cx.update(|cx| {
            assert!(crate::per_window::get::<Scope>(window, cx).is_some());
            release_serial(7, cx);
            assert!(crate::per_window::get::<Scope>(window, cx).is_none());
            assert!(
                user_picture(window, user(1), FetchPriority::Visible, cx).is_none(),
                "nothing resolves after the release"
            );
            assert!(!cx.global::<AvatarImages>().sides.contains_key(&7));
        });
        assert_eq!(Arc::strong_count(&probe), 1, "the doors are gone");
        assert_eq!(Arc::strong_count(&state), 1, "the state is gone");
    }

    /// A window drawing the pictures it is given (one avatar each).
    struct Wall(Rc<RefCell<Vec<AvatarPicture>>>);

    impl gpui::Render for Wall {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{ParentElement, Styled};
            let mut row = gpui::div().flex().pt(gpui::rems(6.0)).pl(gpui::rems(6.0));
            for (n, p) in self.0.borrow().iter().enumerate() {
                row = row.child(
                    dilla_desktop_ui::components::avatar::Avatar::new(("p", n), "Ada")
                        .picture(Some(p.clone())),
                );
            }
            row
        }
    }

    /// GPU memory: a still the cache lets go (evicted by the budget, or released with its client) leaves the window's atlas
    /// once nobody draws it; one an avatar still draws stays until that avatar lets go too.
    #[gpui::test]
    fn a_still_the_cache_lets_go_leaves_the_atlas_unless_it_is_drawn(
        cx: &mut gpui::TestAppContext,
    ) {
        use gpui::{AppContext as _, VisualContext as _};
        let mut state = AppState::default();
        for n in 1..=3 {
            with_user(&mut state, user(n), n, false, true);
        }
        let state = Arc::new(state);
        let wall = Rc::new(RefCell::new(Vec::<AvatarPicture>::new()));
        let (_view, vcx) = {
            let wall = wall.clone();
            cx.add_window_view(move |_, _| Wall(wall))
        };
        let handle = vcx.window_handle();
        let window = vcx.update(|window, _| window.window_handle().window_id());
        // A budget of two pictures (a still and its offline twin weigh 32 bytes each).
        cx.update(|cx| {
            cx.set_global(AvatarImages::with_budget(64));
            serve_with(1, window, &state, cx, || {
                (
                    Rc::new(|_, _| {}),
                    Rc::new(|blob: &[u8; 32]| Some(still_picture([blob[0], 1, 1, 255]))),
                )
            });
        });
        let ask = |cx: &mut gpui::TestAppContext, n: u8| {
            cx.update(|cx| user_picture(window, user(n), FetchPriority::Visible, cx))
                .expect("ready")
        };
        // What the shell's render does each pass, then the window's own passes.
        let settle = |cx: &mut gpui::TestAppContext| {
            for _ in 0..3 {
                cx.run_until_parked();
                cx.update_window(handle, |_, window, _| window.refresh())
                    .expect("window");
                cx.run_until_parked();
                cx.update(sweep);
                cx.run_until_parked();
            }
        };
        // Whether the still is alive, and whether it is in the window's atlas.
        let state_of = |cx: &mut gpui::TestAppContext, still: &std::sync::Weak<RenderImage>| {
            let image = still.upgrade();
            let drawn = image.as_ref().is_some_and(|i| {
                cx.update_window(handle, |_, window, _| window.has_image_atlas_entry(i))
                    .expect("window")
            });
            (image.is_some(), drawn)
        };
        let weak = |p: &AvatarPicture| Arc::downgrade(&p.still);
        // Whether the sweep passed the image to `drop_image` (the record is the id, read before it is dropped).
        let freed =
            |id: gpui::ImageId| dilla_desktop_ui::components::avatar::freed_images().contains(&id);

        // Two pictures drawn, then undrawn; the third's ask evicts the first, the least recently used.
        let (one, two) = (ask(cx, 1), ask(cx, 2));
        let (w1, w2) = (weak(&one), weak(&two));
        let (i1, i2) = (one.still.id, two.still.id);
        wall.replace(vec![one, two]);
        settle(cx);
        assert_eq!(state_of(cx, &w1), (true, true), "drawn");
        assert_eq!(state_of(cx, &w2), (true, true), "drawn");
        assert!(!freed(i1) && !freed(i2), "nothing freed yet");
        wall.replace(vec![]);
        let three = ask(cx, 3);
        settle(cx);
        assert_eq!(
            state_of(cx, &w1),
            (false, false),
            "evicted and undrawn: freed"
        );
        assert!(freed(i1), "the evicted still went through drop_image");
        assert!(!freed(i2), "the cached still did not");
        assert_eq!(state_of(cx, &w2), (true, true), "cached: stays");

        // Two is drawn by an avatar when the next ask evicts it: it stays until the avatar lets go.
        let (w3, i3) = (weak(&three), three.still.id);
        wall.replace(vec![ask(cx, 2), three]);
        settle(cx);
        let _ = ask(cx, 3);
        let _ = ask(cx, 1);
        settle(cx);
        assert_eq!(state_of(cx, &w2), (true, true), "evicted but drawn: stays");
        assert!(!freed(i2), "an evicted still an avatar draws is not freed");
        wall.replace(vec![]);
        settle(cx);
        assert_eq!(state_of(cx, &w2), (false, false), "then freed");
        assert!(freed(i2), "freed once undrawn");

        // The client's release frees what its side held, once nothing draws it.
        wall.replace(vec![ask(cx, 3)]);
        settle(cx);
        assert_eq!(state_of(cx, &w3), (true, true), "cached and drawn");
        assert!(!freed(i3), "cached: not freed");
        cx.update(|cx| release_serial(1, cx));
        settle(cx);
        assert_eq!(state_of(cx, &w3), (true, true), "released but drawn: stays");
        assert!(!freed(i3), "released but drawn: not freed");
        wall.replace(vec![]);
        settle(cx);
        assert_eq!(state_of(cx, &w3), (false, false), "released and undrawn");
        assert!(
            freed(i3),
            "the released client's still went through drop_image"
        );
    }

    /// A Bot is neither asked for nor drawn with a picture, whatever the state holds.
    #[gpui::test]
    fn a_bot_is_never_wanted_or_drawn(cx: &mut gpui::TestAppContext) {
        let vcx = cx.add_empty_window();
        let window = vcx.update(|window, _| window.window_handle().window_id());
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, true);
        let state = Arc::new(state);
        let fake = Rc::new(Fake::default());
        let f = fake.clone();
        cx.update(|cx| {
            serve_with(1, window, &state, cx, move || {
                let f2 = f.clone();
                (
                    Rc::new(move |t, p| f.wants.borrow_mut().push((t, p))),
                    Rc::new(move |_| {
                        *f2.loads.borrow_mut() += 1;
                        Some(still_picture([1, 1, 1, 255]))
                    }),
                )
            });
            assert!(person_picture(window, user(1), true, FetchPriority::Visible, cx).is_none());
        });
        assert!(fake.wants.borrow().is_empty(), "a Bot is never wanted");
        let person =
            cx.update(|cx| person_picture(window, user(1), false, FetchPriority::Visible, cx));
        assert!(person.is_some(), "the same record draws for a person");
        assert_eq!(fake.wants.borrow().len(), 1);
    }

    /// Smooth video re-review 6: a cached view replays its last scene without drawing, so it holds no picture its scene
    /// points at. When a buried picture is freed from the GPU, every window draws afresh: the cached view draws again and
    /// takes the picture its cache now has, and no scene keeps the freed texture.
    #[gpui::test]
    fn a_freed_picture_redraws_the_cached_views(cx: &mut gpui::TestAppContext) {
        use gpui::{AppContext as _, IntoElement, ParentElement, Styled, Window, div};
        struct Inner(std::rc::Rc<std::cell::Cell<u32>>);
        impl gpui::Render for Inner {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                self.0.set(self.0.get() + 1);
                div().size_full()
            }
        }
        struct Outer(gpui::Entity<Inner>);
        impl gpui::Render for Outer {
            fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div().size_full().child(
                    self.0
                        .clone()
                        .cached(gpui::StyleRefinement::default().size_full()),
                )
            }
        }
        // A picture only the grave holds once it is buried (an image of the asset cache is held there too).
        let still = Arc::new(RenderImage::new(vec![image::Frame::new(
            image::RgbaImage::new(2, 2),
        )]));
        let renders = std::rc::Rc::new(std::cell::Cell::new(0));
        let counter = renders.clone();
        let (outer, vcx) =
            cx.add_window_view(move |_, cx| Outer(cx.new(|_| Inner(counter.clone()))));
        vcx.run_until_parked();
        // The outer view draws again: the cached one is reused.
        let before = renders.get();
        outer.update(vcx, |_, cx| cx.notify());
        vcx.run_until_parked();
        assert_eq!(renders.get(), before, "a cached view is reused");
        dilla_desktop_ui::components::avatar::bury(still.clone());
        drop(still);
        vcx.update(|_, cx| sweep(cx));
        vcx.run_until_parked();
        assert!(
            renders.get() > before,
            "a freed picture draws the cached view again"
        );
    }
}
