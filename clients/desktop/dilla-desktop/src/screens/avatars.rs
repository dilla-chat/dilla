//! The pictures the screens draw (wire 9): a person's profile picture on every avatar, a server's icon on the rail and in
//! the server header. The client runtime (`dilla_client::features::avatars`) fetches, opens and decodes them; this module
//! turns a decoded [`Picture`] into the BGRA frames GPUI draws ([`AvatarPicture`]) and keeps them, least recently used
//! first, within the runtime's own decoded budget.
//!
//! A screen asks [`user_picture`] or [`server_icon`] while it builds a view. A picture that is not ready (unknown, still
//! downloading, bad, answered 404) answers `None`, and the view draws today's initials disc. The first ask of a target
//! tells the runtime what the screen wants, at the given [`FetchPriority`]; the runtime does the fetching, never the UI.
//! Nothing here logs an id, a blob or a name.
//!
//! The runtime's state is the window's shell's: [`serve`] hands the global this render's client and state, so a screen
//! deep in a view needs only the `cx` it is given.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::avatars::{AvatarTarget, DECODED_BUDGET, FetchPriority, Picture};
use dilla_client::state::{AppState, CommunityId, UserId};
use dilla_desktop_ui::components::avatar::AvatarPicture;
use gpui::{App, Global, RenderImage};

type Want = Rc<dyn Fn(AvatarTarget, FetchPriority)>;
type Load = Rc<dyn Fn(&[u8; 32]) -> Option<Arc<Picture>>>;

/// What a resolver reads: the state the shell last drew, and the runtime's two doors (what a screen wants, the decoded
/// picture of a blob).
struct Source {
    /// The client's serial: the doors are rebuilt only when the shell's client changes.
    serial: u64,
    state: Arc<AppState>,
    want: Want,
    load: Load,
}

/// One decoded picture as GPUI draws it, and what it weighs.
struct Held {
    blob: [u8; 32],
    picture: AvatarPicture,
    bytes: usize,
}

/// The decoded pictures as BGRA frames, by blob, least recently used first, within `budget` decoded bytes. A GPUI global.
/// The pictures are behind a `RefCell`, so a view that holds only `&App` resolves them too.
pub struct AvatarImages {
    cache: RefCell<Cache>,
    source: Option<Source>,
}

struct Cache {
    budget: usize,
    bytes: usize,
    held: VecDeque<Held>,
}

impl Global for AvatarImages {}

impl Default for AvatarImages {
    fn default() -> Self {
        Self::with_budget(DECODED_BUDGET)
    }
}

impl AvatarImages {
    pub fn with_budget(budget: usize) -> Self {
        Self {
            cache: RefCell::new(Cache {
                budget,
                bytes: 0,
                held: VecDeque::new(),
            }),
            source: None,
        }
    }

    /// The decoded bytes held.
    pub fn bytes(&self) -> usize {
        self.cache.borrow().bytes
    }

    pub fn len(&self) -> usize {
        self.cache.borrow().held.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cache.borrow().held.is_empty()
    }

    /// The picture of `target`: its record's blob once the runtime holds the bytes and the decode is done, else `None`
    /// (and the screen's want is told to the runtime, which coalesces it).
    fn resolve(
        &self,
        target: AvatarTarget,
        priority: FetchPriority,
        reduce_motion: bool,
    ) -> Option<AvatarPicture> {
        let source = self.source.as_ref()?;
        let reference = match target {
            AvatarTarget::User(u) => source.state.avatars.users.get(&u),
            AvatarTarget::Community(c) => source.state.avatars.icons.get(&c),
        };
        // Tell the runtime on every ask: a want already held only refreshes its order, and a person with no picture is
        // how the runtime learns to look for one.
        (source.want)(target, priority);
        let reference = reference.filter(|r| r.ready)?;
        // A held picture is used as it is, unless it lacks the frames an animated picture now may show (the runtime
        // decoded it as a still while Reduce Motion was on).
        let held = self.cache.borrow_mut().get(&reference.blob);
        if let Some(held) = &held
            && (held.animated.is_some() || !reference.animated || reduce_motion)
        {
            return Some(held.clone());
        }
        let Some(decoded) = (source.load)(&reference.blob) else {
            return held;
        };
        let (picture, bytes) = bgra(&decoded);
        self.cache
            .borrow_mut()
            .insert(reference.blob, picture.clone(), bytes);
        Some(picture)
    }
}

impl Cache {
    /// `blob`'s picture, now the most recently used.
    fn get(&mut self, blob: &[u8; 32]) -> Option<AvatarPicture> {
        let at = self.held.iter().position(|h| &h.blob == blob)?;
        let held = self.held.remove(at)?;
        let picture = held.picture.clone();
        self.held.push_back(held);
        Some(picture)
    }

    /// Keeps `picture` as the most recently used, then lets the least recently used go until the budget holds (the newest
    /// always stays).
    fn insert(&mut self, blob: [u8; 32], picture: AvatarPicture, bytes: usize) {
        if let Some(at) = self.held.iter().position(|h| h.blob == blob)
            && let Some(old) = self.held.remove(at)
        {
            self.bytes -= old.bytes;
        }
        self.bytes += bytes;
        self.held.push_back(Held {
            blob,
            picture,
            bytes,
        });
        while self.bytes > self.budget && self.held.len() > 1 {
            if let Some(old) = self.held.pop_front() {
                self.bytes -= old.bytes;
            }
        }
    }
}

/// Hands the resolvers the state this render of `client`'s shell draws.
pub fn serve(client: &Rc<Client>, state: &Arc<AppState>, cx: &mut App) {
    let images = cx.default_global::<AvatarImages>();
    match &mut images.source {
        Some(s) if s.serial == client.serial() => s.state = state.clone(),
        slot => {
            let avatars = client.avatars();
            let reader = avatars.clone();
            *slot = Some(Source {
                serial: client.serial(),
                state: state.clone(),
                want: Rc::new(move |target, priority| avatars.want(target, priority)),
                load: Rc::new(move |blob| reader.picture(blob)),
            });
        }
    }
}

/// The picture of `user`, once it is decoded; asks for it at `priority` as the screen draws.
pub fn user_picture(user: UserId, priority: FetchPriority, cx: &App) -> Option<AvatarPicture> {
    cx.try_global::<AvatarImages>()?
        .resolve(AvatarTarget::User(user), priority, cx.reduce_motion())
}

/// The icon of `community`, once it is decoded. A rail shows every server's, so it is wanted as visible.
pub fn server_icon(community: CommunityId, cx: &App) -> Option<AvatarPicture> {
    cx.try_global::<AvatarImages>()?.resolve(
        AvatarTarget::Community(community),
        FetchPriority::Visible,
        cx.reduce_motion(),
    )
}

/// A person's picture for an avatar that may be a Bot's: a Bot never shows one, so it is neither asked for nor drawn.
pub fn person_picture(
    user: UserId,
    bot: bool,
    priority: FetchPriority,
    cx: &App,
) -> Option<AvatarPicture> {
    if bot {
        return None;
    }
    user_picture(user, priority, cx)
}

/// The frames GPUI draws for `picture` (BGRA, each with its delay), and the bytes they hold.
fn bgra(picture: &Picture) -> (AvatarPicture, usize) {
    let mut bytes = 0;
    let mut frame = |rgba: &dilla_client::features::avatars::RgbaFrame, delay: image::Delay| {
        // GPUI draws BGRA.
        let mut raw = rgba.rgba.to_vec();
        for px in raw.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        bytes += raw.len();
        image::RgbaImage::from_raw(rgba.w, rgba.h, raw)
            .map(|buf| image::Frame::from_parts(buf, 0, 0, delay))
    };
    let still = frame(&picture.still, image::Delay::from_numer_denom_ms(0, 1))
        .map(|f| Arc::new(RenderImage::new(vec![f])));
    let animated = picture.frames.as_ref().and_then(|frames| {
        let all: Vec<image::Frame> = frames
            .iter()
            .filter_map(|(rgba, delay)| frame(rgba, image::Delay::from_saturating_duration(*delay)))
            .collect();
        (all.len() == frames.len() && all.len() > 1).then(|| Arc::new(RenderImage::new(all)))
    });
    // A frame buffer that does not fit its size (the runtime never hands one over) leaves an empty still, drawn as nothing:
    // the picture then falls back to the initials in the caller's `None`.
    let still = still.unwrap_or_else(|| Arc::new(RenderImage::new(Vec::<image::Frame>::new())));
    (AvatarPicture { still, animated }, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::features::avatars::RgbaFrame;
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

    #[derive(Default)]
    struct Fake {
        wants: RefCell<Vec<(AvatarTarget, FetchPriority)>>,
        loads: RefCell<usize>,
    }

    /// The resolvers' source over `state`, answering `pictures` by blob.
    fn serving(
        images: &mut AvatarImages,
        state: AppState,
        pictures: Vec<([u8; 32], Arc<Picture>)>,
    ) -> Rc<Fake> {
        let fake = Rc::new(Fake::default());
        let (f1, f2) = (fake.clone(), fake.clone());
        images.source = Some(Source {
            serial: 1,
            state: Arc::new(state),
            want: Rc::new(move |t, p| f1.wants.borrow_mut().push((t, p))),
            load: Rc::new(move |blob| {
                *f2.loads.borrow_mut() += 1;
                pictures
                    .iter()
                    .find(|(b, _)| b == blob)
                    .map(|(_, p)| p.clone())
            }),
        });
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

    /// A picture that is not ready draws as initials (`None`), and its want reaches the runtime at the screen's priority; so
    /// does a person with no picture. A ready one answers its frames.
    #[test]
    fn a_not_ready_picture_resolves_to_none_and_wants_it() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, false);
        with_user(&mut state, user(2), 8, false, true);
        let mut images = AvatarImages::default();
        let fake = serving(
            &mut images,
            state,
            vec![([8; 32], still_picture([1, 2, 3, 255]))],
        );
        // Not ready: nothing, and the runtime is told the screen wants it.
        assert!(
            images
                .resolve(AvatarTarget::User(user(1)), FetchPriority::Call, false)
                .is_none()
        );
        // No record at all: nothing, and still wanted.
        assert!(
            images
                .resolve(AvatarTarget::User(user(3)), FetchPriority::Visible, false)
                .is_none()
        );
        assert_eq!(
            *fake.wants.borrow(),
            vec![
                (AvatarTarget::User(user(1)), FetchPriority::Call),
                (AvatarTarget::User(user(3)), FetchPriority::Visible),
            ]
        );
        assert_eq!(*fake.loads.borrow(), 0, "a not-ready blob is never read");
        // Ready: the picture, with its pixels as BGRA.
        let got = images
            .resolve(AvatarTarget::User(user(2)), FetchPriority::Own, false)
            .expect("ready");
        assert!(got.animated.is_none());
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
        let fake = serving(&mut images, state, vec![]);
        assert!(
            images
                .resolve(AvatarTarget::User(user(1)), FetchPriority::Visible, false)
                .is_none()
        );
        assert_eq!(*fake.loads.borrow(), 1);
        assert!(images.is_empty());
    }

    /// A built picture is held: the runtime is read once, and the next ask answers from the LRU.
    #[test]
    fn a_decoded_picture_is_built_once() {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, true);
        let mut images = AvatarImages::default();
        let fake = serving(
            &mut images,
            state,
            vec![([7; 32], still_picture([9, 9, 9, 255]))],
        );
        for _ in 0..3 {
            assert!(
                images
                    .resolve(AvatarTarget::User(user(1)), FetchPriority::Visible, false)
                    .is_some()
            );
        }
        assert_eq!(*fake.loads.borrow(), 1);
        assert_eq!((images.len(), images.bytes()), (1, 2 * 2 * 4));
    }

    /// An animation builds its frames with their delays; with Reduce Motion on while only the still was decoded, the still
    /// is used, and once the frames are there (and Reduce Motion is off) they are picked up.
    #[test]
    fn an_animation_keeps_its_frames_and_delays() {
        let anim = Arc::new(Picture {
            still: frame(2, 2, [1, 1, 1, 255]),
            frames: Some(
                vec![
                    (frame(2, 2, [1, 1, 1, 255]), Duration::from_millis(40)),
                    (frame(2, 2, [2, 2, 2, 255]), Duration::from_millis(120)),
                ]
                .into(),
            ),
        });
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, true, true);
        let mut images = AvatarImages::default();
        serving(&mut images, state, vec![([7; 32], anim)]);
        let got = images
            .resolve(AvatarTarget::User(user(1)), FetchPriority::Visible, false)
            .expect("ready");
        let frames = got.animated.expect("animated");
        assert_eq!(frames.frame_count(), 2);
        assert_eq!(Duration::from(frames.delay(0)), Duration::from_millis(40));
        assert_eq!(Duration::from(frames.delay(1)), Duration::from_millis(120));
        assert_eq!(images.bytes(), 3 * 2 * 2 * 4);
    }

    /// The least recently used picture goes first when the decoded budget is passed; the newest always stays.
    #[test]
    fn the_budget_drops_the_least_recently_used() {
        let mut state = AppState::default();
        for n in 1..=3 {
            with_user(&mut state, user(n), n, false, true);
        }
        // 16 bytes a picture: room for two.
        let mut images = AvatarImages::with_budget(32);
        serving(
            &mut images,
            state,
            (1..=3)
                .map(|n| ([n; 32], still_picture([n, n, n, 255])))
                .collect(),
        );
        for n in [1, 2, 1, 3] {
            images.resolve(AvatarTarget::User(user(n)), FetchPriority::Visible, false);
        }
        let kept: Vec<u8> = images
            .cache
            .borrow()
            .held
            .iter()
            .map(|h| h.blob[0])
            .collect();
        assert_eq!(kept, vec![1, 3], "2 was the least recently used");
        assert_eq!(images.bytes(), 32);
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
            state,
            vec![([4; 32], still_picture([8, 8, 8, 255]))],
        );
        assert!(
            images
                .resolve(AvatarTarget::Community(c), FetchPriority::Visible, false)
                .is_some()
        );
        assert!(
            images
                .resolve(
                    AvatarTarget::Community(CommunityId([6; 16])),
                    FetchPriority::Visible,
                    false
                )
                .is_none()
        );
        assert_eq!(fake.wants.borrow().len(), 2);
    }

    /// A Bot is neither asked for nor drawn with a picture, whatever the state holds.
    #[gpui::test]
    fn a_bot_is_never_wanted_or_drawn(cx: &mut gpui::TestAppContext) {
        let mut state = AppState::default();
        with_user(&mut state, user(1), 7, false, true);
        let fake = cx.update(|cx| {
            let fake = serving(
                cx.default_global::<AvatarImages>(),
                state,
                vec![([7; 32], still_picture([1, 1, 1, 255]))],
            );
            assert!(person_picture(user(1), true, FetchPriority::Visible, cx).is_none());
            fake
        });
        assert!(fake.wants.borrow().is_empty(), "a Bot is never wanted");
        let person = cx.update(|cx| person_picture(user(1), false, FetchPriority::Visible, cx));
        assert!(person.is_some(), "the same record draws for a person");
        assert_eq!(fake.wants.borrow().len(), 1);
    }
}
