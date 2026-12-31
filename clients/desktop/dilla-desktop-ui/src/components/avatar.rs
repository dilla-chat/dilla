//! `Avatar` (packages/ui/src/Avatar): a coloured disc (or a square for a bot) with initials and an optional presence dot.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, ElementId, Hsla, ImageSource, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Pixels, RenderImage, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, hsla, px, quad,
};

use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::ledge::{self, LedgeKind, LedgeShape};
use crate::metrics::Density;
use crate::picture::rounded_picture;
use crate::text::line;
use crate::tokens::{color, font, layout, radius, text};

/// The Signal prototype's avatar colours (`AVATAR_PALETTE` in Avatar.tsx): hue in degrees, saturation and lightness in percent.
pub const PALETTE: [(u16, u8, u8); 7] = [
    (211, 45, 42),
    (298, 45, 42),
    (12, 55, 42),
    (48, 45, 34),
    (28, 50, 40),
    (234, 45, 42),
    (160, 40, 34),
];

/// The palette entry of `name`: FNV-1a over `avatar58:<name>`, modulo the palette (`avatarColour` in Avatar.tsx).
pub fn colour_of(name: &str) -> (u16, u8, u8) {
    let mut h: u32 = 0x811c_9dc5;
    for c in format!("avatar58:{name}").chars() {
        h ^= u32::from(c);
        h = h.wrapping_mul(0x0100_0193);
    }
    PALETTE[h as usize % PALETTE.len()]
}

/// The two letters drawn when none are given: the first letters of the first two words, else the name's first two characters.
pub fn initials_of(name: &str) -> String {
    let mut words = name.split_whitespace();
    match (words.next(), words.next()) {
        (Some(a), Some(b)) => a
            .chars()
            .take(1)
            .chain(b.chars().take(1))
            .collect::<String>()
            .to_uppercase(),
        _ => name
            .trim()
            .chars()
            .take(2)
            .collect::<String>()
            .to_uppercase(),
    }
}

/// The disc of somebody who is gone: the palette's lightness, no hue.
pub(crate) fn gone_disc() -> Hsla {
    hsl(0, 0, 42)
}

/// What stands on [`gone_disc`] in a disc of `side`.
pub(crate) fn gone_icon(side: Pixels) -> Icon {
    let size = (side * 0.6).round();
    Icon::new(IconName::User).size(size).color(color::BRAND_INK)
}

fn hsl(h: u16, s: u8, l: u8) -> Hsla {
    hsla(
        f32::from(h) / 360.0,
        f32::from(s) / 100.0,
        f32::from(l) / 100.0,
        1.0,
    )
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarShape {
    #[default]
    Circle,
    Bot,
    /// A server's icon: a rounded square of `--r-xl`, the selected rail tile's corner.
    Server,
}

/// An image the app builds only when it is asked for (an animation's frames, an offline row's desaturated still), and may
/// have dropped since: asking again builds it again.
#[derive(Clone)]
pub struct Lazy(Rc<dyn Fn() -> Option<Arc<RenderImage>>>);

impl Lazy {
    pub fn new(build: impl Fn() -> Option<Arc<RenderImage>> + 'static) -> Self {
        Self(Rc::new(build))
    }

    /// The image, built now if it is not held.
    pub fn get(&self) -> Option<Arc<RenderImage>> {
        (self.0)()
    }
}

/// A decoded profile picture or server icon: the still (an animation's first frame), the animation (its frames, each with
/// its delay) when there is one, and the desaturated still an offline row draws. Only the still is held: the other two are
/// built when they are drawn (an animation's frames weigh megabytes, a still's are small).
#[derive(Clone)]
pub struct AvatarPicture {
    pub still: Arc<RenderImage>,
    pub animation: Option<Lazy>,
    pub offline: Option<Lazy>,
}

impl AvatarPicture {
    pub fn new(still: Arc<RenderImage>) -> Self {
        Self {
            still,
            animation: None,
            offline: None,
        }
    }

    /// This picture as an offline row draws it (MemberList.css `filter: grayscale(0.7)`): the desaturated still, with no
    /// animation. A picture with no desaturated still draws as it is.
    pub fn offline(&self) -> Self {
        match self.offline.as_ref().and_then(Lazy::get) {
            Some(gray) => Self {
                still: gray,
                animation: None,
                offline: None,
            },
            None => self.clone(),
        }
    }
}

impl std::fmt::Debug for AvatarPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvatarPicture")
            .field("animation", &self.animation.is_some())
            .finish_non_exhaustive()
    }
}

/// The same picture (not the same pixels): what a props struct compares.
impl PartialEq for AvatarPicture {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: &Option<Lazy>, b: &Option<Lazy>| match (a, b) {
            (Some(a), Some(b)) => Rc::ptr_eq(&a.0, &b.0),
            (None, None) => true,
            _ => false,
        };
        Arc::ptr_eq(&self.still, &other.still)
            && same(&self.animation, &other.animation)
            && same(&self.offline, &other.offline)
    }
}

impl Eq for AvatarPicture {}

/// When an animated picture plays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Animate {
    /// Only while the pointer is over it.
    #[default]
    OnHover,
    /// Always (the profile card, the settings preview).
    Always,
}

/// Whether the animation (not the first frame) is drawn: never with Reduce Motion; with `Always` whenever there is one; with
/// `OnHover` while the pointer is over it.
pub fn shows_animation(
    has_animated: bool,
    animate: Animate,
    hovered: bool,
    reduce_motion: bool,
) -> bool {
    if reduce_motion || !has_animated {
        return false;
    }
    match animate {
        Animate::Always => true,
        Animate::OnHover => hovered,
    }
}

thread_local! {
    /// Images the app let go whose GPU textures are still in a window's atlas, waiting for their last holder to drop them.
    static GRAVE: std::cell::RefCell<Vec<Arc<RenderImage>>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The ids of every image [`sweep`] passed to `drop_image`, for the tests that check what left the GPU.
    #[cfg(any(test, feature = "probe"))]
    static FREED: std::cell::RefCell<Vec<gpui::ImageId>> = const { std::cell::RefCell::new(Vec::new()) };
    /// Whether a [`sweep`] is already queued.
    static SWEEPING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Hands `image` over to be freed from the GPU: GPUI frees a texture only through `drop_image`, and an image dropped
/// without it stays in every window's atlas for good. It is freed by the next [`sweep`] once nobody else holds it.
pub fn bury(image: Arc<RenderImage>) {
    GRAVE.with(|g| {
        let mut g = g.borrow_mut();
        if !g.iter().any(|i| Arc::ptr_eq(i, &image)) {
            g.push(image);
        }
    });
}

/// Frees (`App::drop_image`, in every window) the buried images that nothing else holds, after the update in progress:
/// an image another avatar, a drawn tree or the cache still holds waits for a later sweep.
pub fn sweep(cx: &mut App) {
    if GRAVE.with(|g| g.borrow().is_empty()) || SWEEPING.with(|s| s.replace(true)) {
        return;
    }
    cx.defer(|cx| {
        SWEEPING.with(|s| s.set(false));
        let free: Vec<Arc<RenderImage>> = GRAVE.with(|g| {
            let mut g = g.borrow_mut();
            let (free, held) = std::mem::take(&mut *g)
                .into_iter()
                .partition(|i| Arc::strong_count(i) == 1);

            *g = held;
            free
        });
        let any = !free.is_empty();
        for image in free {
            #[cfg(any(test, feature = "probe"))]
            FREED.with(|f| f.borrow_mut().push(image.id));
            cx.drop_image(image, None);
        }
        // A view drawn cached replays its last scene, which may still point at a freed image's texture (smooth video
        // re-review 6: the cached shell panels hold no picture, only the scene does): every window draws afresh.
        if any {
            cx.refresh_windows();
        }
    });
}

/// The ids of the images [`sweep`] has freed from the GPU on this thread.
#[cfg(any(test, feature = "probe"))]
pub fn freed_images() -> Vec<gpui::ImageId> {
    FREED.with(|f| f.borrow().clone())
}

/// The frames an avatar holds while its picture plays: when it lets go (the play ends, or the avatar leaves the screen) they
/// are buried for the GPU.
#[derive(Default)]
struct Playing(Option<Arc<RenderImage>>);

impl Drop for Playing {
    fn drop(&mut self) {
        if let Some(frames) = self.0.take() {
            bury(frames);
        }
    }
}

/// What `picture` draws now. While it plays, its frames are held in `held` (built on the first draw of the play, once for
/// every avatar of the picture while one holds them); when it stops, `held` lets them go (to be freed from the GPU by the
/// next [`sweep`]) and the still is drawn.
pub fn frames_to_draw(
    picture: &AvatarPicture,
    play: bool,
    held: &mut Option<Arc<RenderImage>>,
) -> Arc<RenderImage> {
    if !play {
        if let Some(frames) = held.take() {
            bury(frames);
        }
        return picture.still.clone();
    }
    if held.is_none() {
        *held = picture.animation.as_ref().and_then(Lazy::get);
    }
    held.clone().unwrap_or_else(|| picture.still.clone())
}

/// What `picture` draws in the element `id` (an avatar, a rail tile): its still, or its frames while it plays, and the
/// hover state to track on the element when the pointer starts it. The one path of every picture, so a server icon plays
/// as a person's does.
pub fn picture_to_draw(
    picture: &AvatarPicture,
    id: &ElementId,
    animate: Animate,
    window: &mut Window,
    cx: &mut App,
) -> (Arc<RenderImage>, Option<gpui::Entity<bool>>) {
    if picture.animation.is_none() {
        return (picture.still.clone(), None);
    }
    let hover = (animate == Animate::OnHover)
        .then(|| window.use_keyed_state((id.clone(), "avatar-hover"), cx, |_, _| false));
    let hovered = hover.as_ref().is_some_and(|h| *h.read(cx));
    let play = shows_animation(true, animate, hovered, cx.reduce_motion());
    let held = window.use_keyed_state((id.clone(), "avatar-frames"), cx, |_, _| Playing::default());
    let frames = held.update(cx, |h, _| frames_to_draw(picture, play, &mut h.0));
    sweep(cx);
    (frames, hover)
}

/// The handler that tracks the pointer over an element for [`picture_to_draw`].
pub fn track_hover(hover: gpui::Entity<bool>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    move |&over, _, cx| {
        hover.update(cx, |h, cx| {
            if *h != over {
                *h = over;
                cx.notify();
            }
        });
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AvatarSize {
    Mini,
    Voice,
    Sug,
    Xs,
    Sm,
    Member,
    Msg,
    Row,
    #[default]
    Md,
    Lg,
    Panel,
    Confirm,
    Card,
    /// The profile preview card's avatar (`.dw-profile-preview__body .d-avatar`: 48px, `--text-ui`).
    Preview,
    /// A call stage tile's face (CallTile.css `.d-call-tile__avatar`: `--d-face` 4rem, `--text-title`).
    Stage,
    /// The face of a stage tile under 230px wide (44px, `--text-md`).
    StageSmall,
    /// A focused stage tile's face (CallStage.css `[data-focused] .d-call-tile__avatar`: 7.5rem, `--text-face`).
    StageFocused,
    /// The not-joined preview's faces (CallStage.css `.d-call-stage__face .d-avatar`: 3rem, `--text-md`).
    StagePreview,
    /// The stage now-playing bar's Bot (NowPlaying.css `.d-np--stage .d-avatar`: 28px, `--text-badge`, `--r-md`).
    NpStage,
}

impl AvatarSize {
    /// The box and the initials' size (`Avatar.css`; `Md` is `--avatar-size`, 32px at the regular density).
    pub fn metrics(self) -> (Pixels, Pixels) {
        match self {
            Self::Mini => (px(14.0), text::PICO),
            Self::Voice => (px(18.0), text::MINI),
            Self::Sug => (px(22.0), text::TAG),
            Self::Sm => (px(20.0), text::BADGE),
            Self::Xs => (px(24.0), text::BADGE),
            Self::Member => (px(28.0), text::MICRO),
            Self::Panel => (px(30.0), text::MICRO),
            Self::Msg => (px(30.0), text::META),
            Self::Row | Self::Md => (px(32.0), text::XS),
            Self::Confirm => (px(40.0), text::UI),
            Self::Card => (px(56.0), text::LG),
            Self::Preview => (px(48.0), text::UI),
            Self::Lg => (px(64.0), text::LG),
            Self::Stage => (px(64.0), text::TITLE),
            Self::StageSmall => (px(44.0), text::MD),
            Self::StageFocused => (px(120.0), text::FACE),
            Self::StagePreview => (px(48.0), text::MD),
            Self::NpStage => (px(28.0), text::BADGE),
        }
    }

    /// A bot's square corner: `--r-bot`, except the sizes `Avatar.css` overrides.
    pub fn bot_radius(self) -> Pixels {
        match self {
            Self::Voice => radius::ROW,
            Self::Mini => radius::TAG,
            Self::Card => radius::XXL,
            Self::NpStage => radius::MD,
            _ => radius::BOT,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Online,
    Idle,
    Dnd,
    Offline,
}

impl Presence {
    fn tone(self) -> Hsla {
        match self {
            Self::Online => color::OK,
            Self::Idle => color::WARN,
            Self::Dnd => color::DANGER,
            Self::Offline => color::FG_3,
        }
    }
}

/// The speaking ring (`.d-user-panel__avatar[data-speaking]`): 2px of the surface between the avatar and the 1.5px `--ok` ring.
pub const SPEAKING_GAP: f32 = 2.0;
pub const SPEAKING_RING: f32 = 1.5;

#[derive(IntoElement)]
pub struct Avatar {
    id: ElementId,
    name: SharedString,
    initials: Option<SharedString>,
    hue: Option<u16>,
    presence: Option<Presence>,
    speaking: bool,
    size: AvatarSize,
    shape: AvatarShape,
    /// The density `Md` steps by; the window's ([`Density::of`]) when none is given.
    density: Option<Density>,
    fill: Option<Hsla>,
    picture: Option<AvatarPicture>,
    animate: Animate,
    gone: bool,
    /// Seasonal effects: the avatar's top edge is a ledge of this kind, with this much room above it.
    ledge: Option<(LedgeKind, Pixels)>,
}

impl Avatar {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            initials: None,
            hue: None,
            presence: None,
            speaking: false,
            size: AvatarSize::Md,
            shape: AvatarShape::Circle,
            density: None,
            fill: None,
            picture: None,
            animate: Animate::OnHover,
            gone: false,
            ledge: None,
        }
    }

    /// Somebody who is gone (a deleted account, a former member): the grey disc with the person icon. Their name here is
    /// the app's own words, so neither initials nor a colour are made from it, and a picture kept from before is not shown.
    pub fn gone(mut self, gone: bool) -> Self {
        self.gone = gone;
        self
    }

    /// What the disc holds when no picture does: the initials, or `None` for the person icon.
    fn letters(&self) -> Option<SharedString> {
        if self.gone {
            return None;
        }
        let initials = self.initials.clone();
        Some(initials.unwrap_or_else(|| initials_of(&self.name).into()))
    }

    /// The avatar's top edge is a ledge snow settles on (seasonal effects); `room` is the free space above it.
    pub fn ledge(mut self, kind: LedgeKind, room: Pixels) -> Self {
        self.ledge = Some((kind, room));
        self
    }

    pub fn initials(mut self, initials: impl Into<SharedString>) -> Self {
        self.initials = Some(initials.into());
        self
    }

    /// Pins the hue (degrees); saturation and lightness take the CSS fallbacks, 45% and 42%.
    pub fn hue(mut self, hue: u16) -> Self {
        self.hue = Some(hue);
        self
    }

    /// The presence dot; `None`: no dot.
    pub fn presence(mut self, presence: impl Into<Option<Presence>>) -> Self {
        self.presence = presence.into();
        self
    }

    /// Lights the speaking ring: 2px of the surface (`--bg-2`), then 1.5px of `--ok`, drawn round the avatar and under the
    /// presence dot, so the dot stays whole on top of it. It takes no room.
    pub fn speaking(mut self, speaking: bool) -> Self {
        self.speaking = speaking;
        self
    }

    pub fn size(mut self, size: AvatarSize) -> Self {
        self.size = size;
        self
    }

    /// The `Md` avatar follows `--avatar-size`: 28, 32 or 36px with the density (the other sizes are fixed).
    pub fn density(mut self, density: Density) -> Self {
        self.density = Some(density);
        self
    }

    /// A fixed fill in place of the name's colour (a group DM's neutral `--line-strong`).
    pub fn fill(mut self, fill: Hsla) -> Self {
        self.fill = Some(fill);
        self
    }

    pub fn shape(mut self, shape: AvatarShape) -> Self {
        self.shape = shape;
        self
    }

    /// The picture drawn in place of the disc's fill and initials. `None` draws today's disc. A Bot ignores it.
    pub fn picture(mut self, picture: Option<AvatarPicture>) -> Self {
        self.picture = picture;
        self
    }

    /// When an animated picture plays (on hover by default).
    pub fn animate(mut self, animate: Animate) -> Self {
        self.animate = animate;
        self
    }
}

/// A server icon's corner: the rail tile's `--r-xl` on its 38px box, and on a smaller box the same share of its side, so a
/// small icon (the server header's 20px) stays a rounded square instead of `--r-xl` making it a circle.
pub fn server_corner(side: Pixels) -> Pixels {
    radius::XL.min(side * (f32::from(radius::XL) / f32::from(layout::RAIL_TILE)))
}

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (mut side, initials_size) = self.size.metrics();
        if self.size == AvatarSize::Md {
            side = self
                .density
                .unwrap_or_else(|| Density::of(window, cx))
                .avatar();
        }
        let letters = self.letters();
        let disc = match (self.gone, self.fill, self.hue) {
            (true, _, _) => gone_disc(),
            (_, Some(fill), _) => fill,
            (_, None, Some(h)) => hsl(h, 45, 42),
            (_, None, None) => {
                let (h, s, l) = colour_of(&self.name);
                hsl(h, s, l)
            }
        };
        let (bg, corner) = match self.shape {
            AvatarShape::Circle => (disc, radius::AVATAR),
            AvatarShape::Bot => (color::BRAND, self.size.bot_radius()),
            AvatarShape::Server => (disc, server_corner(side)),
        };
        // A Bot never shows a picture.
        let shows = self.shape != AvatarShape::Bot && !self.gone;
        let picture = self.picture.filter(|_| shows);
        let id = self.id;
        let mut root = div()
            .id(id.clone())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(side)
            .rounded(corner);
        if let Some(picture) = picture {
            let (frames, hover) = picture_to_draw(&picture, &id, self.animate, window, cx);
            if let Some(hover) = hover {
                root = root.on_hover(track_hover(hover));
            }
            // A pill's 999px radius is cut to half the box: the picture's own corners are not clamped by the shader.
            let outer = corner.min(side / 2.0);
            root = root.child(
                rounded_picture(
                    ImageSource::Render(frames),
                    outer,
                    px(0.0),
                    ObjectFit::Cover,
                )
                .id((id, "avatar-picture")),
            );
        } else {
            root = root.bg(bg).child(match letters {
                Some(letters) => line(
                    letters,
                    initials_size,
                    crate::text::root_line_height(initials_size),
                    color::BRAND_INK,
                )
                .weight(font::WEIGHT_DISPLAY)
                .into_any_element(),
                None => gone_icon(side).into_any_element(),
            });
        }
        if let Some((kind, room)) = self.ledge {
            let shape = match self.shape {
                AvatarShape::Circle => LedgeShape::Circle,
                _ => LedgeShape::Rounded(corner.min(side / 2.0)),
            };
            root = root.child(ledge::ledge(kind, shape, room, 0));
        }
        if self.speaking {
            // The ring comes before the dot among the children, so the dot paints over it. It is painted as quads on the
            // disc's own bounds: the layout rounds a box's half-pixel inset (the 3.5px of the ring) to a whole pixel, which
            // drew the ring half a pixel off the disc.
            let ring = canvas(
                |_, _, _| (),
                move |bounds: Bounds<Pixels>, (), window, _cx| {
                    for (inset, width, colour) in [
                        (SPEAKING_GAP, SPEAKING_GAP, color::BG_2),
                        (SPEAKING_GAP + SPEAKING_RING, SPEAKING_RING, color::OK),
                    ] {
                        let outer = bounds.dilate(px(inset));
                        // A pill's 999px radius is cut to half the box, as a `div`'s corners are.
                        let half = outer.size.width.min(outer.size.height) / 2.0;
                        window.paint_quad(quad(
                            outer,
                            (corner + px(inset)).min(half),
                            Hsla { a: 0.0, ..colour },
                            px(width),
                            colour,
                            BorderStyle::Solid,
                        ));
                    }
                },
            )
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size(side);
            root = root.child(ring);
        }
        if let Some(presence) = self.presence {
            // The 9px dot sits 1px outside the corner inside a 2px ring in --bg-2.
            root = root.child(
                div()
                    .absolute()
                    .right(px(-3.0))
                    .bottom(px(-3.0))
                    .size(px(13.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(radius::PILL)
                    .bg(color::BG_2)
                    .child(
                        div()
                            .size(px(9.0))
                            .rounded(radius::PILL)
                            .bg(presence.tone()),
                    ),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, VisualContext as _};

    /// The expectation of Avatar.test.tsx ("the prototype sample people get the prototype colours").
    #[test]
    fn prototype_people_get_the_prototype_colours() {
        let want = [
            ("Ada", (298, 45, 42)),
            ("Björn", (211, 45, 42)),
            ("Mira", (234, 45, 42)),
            ("Sven", (28, 50, 40)),
            ("Liv", (160, 40, 34)),
            ("Kari", (12, 55, 42)),
            ("Ole", (48, 45, 34)),
        ];
        for (name, hsl) in want {
            assert_eq!(colour_of(name), hsl, "{name}");
        }
    }

    #[test]
    fn initials_follow_the_web_rule() {
        assert_eq!(initials_of("jonas"), "JO");
        assert_eq!(initials_of("Ada Lovelace"), "AL");
        assert_eq!(initials_of("  x "), "X");
    }

    /// A decoded one-frame picture (a PNG).
    fn one_frame(cx: &mut gpui::TestAppContext) -> Arc<RenderImage> {
        let image = crate::picture::testing::png();
        let vcx = cx.add_empty_window();
        if let Some(r) = vcx.update(|window, cx| image.clone().get_render_image(window, cx)) {
            return r;
        }
        vcx.run_until_parked();
        vcx.update(|window, cx| image.clone().get_render_image(window, cx))
            .expect("decoded")
    }

    fn still_picture(cx: &mut gpui::TestAppContext) -> AvatarPicture {
        AvatarPicture::new(one_frame(cx))
    }

    type Build = Box<dyn Fn(&mut Window, &mut App) -> gpui::AnyElement>;

    struct Host(Build);

    impl gpui::Render for Host {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            (self.0)(window, cx)
        }
    }

    /// What a window painted for `build`: each quad's bounds, fill and corners, and the number of picture sprites.
    fn painted(
        cx: &mut gpui::TestAppContext,
        build: impl Fn(&mut Window, &mut App) -> gpui::AnyElement + 'static,
    ) -> (Vec<String>, usize) {
        let (_host, vcx) = cx.add_window_view(|_, _| Host(Box::new(build)));
        vcx.run_until_parked();
        vcx.update(|window, _| {
            let quads = window
                .painted_quads()
                .iter()
                .map(|q| {
                    format!(
                        "{:?} {:?} {:?} {:?}",
                        q.bounds,
                        q.background.as_solid(),
                        q.corner_radii,
                        q.border_widths
                    )
                })
                .collect();
            (quads, window.painted_sprites().len())
        })
    }

    #[test]
    fn shows_animation_rules() {
        assert!(!shows_animation(true, Animate::Always, true, true));
        assert!(shows_animation(true, Animate::Always, false, false));
        assert!(!shows_animation(true, Animate::OnHover, false, false));
        assert!(shows_animation(true, Animate::OnHover, true, false));
        assert!(!shows_animation(false, Animate::Always, true, false));
        assert!(!shows_animation(true, Animate::OnHover, true, true));
    }

    /// With no picture the disc is the initials draw of today (a disc of the name's colour), compared with that draw built
    /// by hand, not with itself. The goldens (which hold no picture yet) cover its letters.
    #[gpui::test]
    fn no_picture_draws_exactly_todays_disc(cx: &mut gpui::TestAppContext) {
        let by_hand = painted(cx, |_, _| {
            let (h, s, l) = colour_of("Ada");
            div()
                .relative()
                .size(px(32.0))
                .rounded(radius::AVATAR)
                .bg(hsl(h, s, l))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .child(
                    line(
                        "AD",
                        text::XS,
                        crate::text::root_line_height(text::XS),
                        color::BRAND_INK,
                    )
                    .weight(font::WEIGHT_DISPLAY),
                )
                .into_any_element()
        });
        let avatar = painted(cx, |_, _| {
            Avatar::new("a", "Ada")
                .size(AvatarSize::Row)
                .picture(None)
                .into_any_element()
        });
        assert_eq!(avatar.0.len(), 1, "one disc quad");
        assert!(avatar.0[0].contains("Some("), "filled: {}", avatar.0[0]);
        assert_eq!(avatar.1, 0, "no picture sprite");
        assert_eq!(avatar, by_hand);
    }

    /// Two people who are gone look the same whatever the app calls them, and like nobody who is here.
    #[gpui::test]
    fn somebody_who_is_gone_has_no_initials_and_no_colour(cx: &mut gpui::TestAppContext) {
        let words = ["a deleted account", "a former member"];
        for name in words {
            assert_eq!(Avatar::new("a", name).gone(true).letters(), None, "{name}");
        }
        assert_eq!(Avatar::new("a", "Ada").letters().as_deref(), Some("AD"));
        let kept = still_picture(cx);
        let [deleted, former] = words.map(|name| {
            let kept = kept.clone();
            painted(cx, move |_, _| {
                let avatar = Avatar::new("a", name)
                    .gone(true)
                    .picture(Some(kept.clone()));
                avatar.into_any_element()
            })
        });
        assert_eq!(deleted, former);
        assert_eq!((deleted.0.len(), deleted.1), (1, 0), "a disc, no picture");
        let ada = painted(cx, |_, _| Avatar::new("a", "Ada").into_any_element());
        assert_ne!(deleted, ada);
    }

    fn ringed(image: Arc<RenderImage>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyElement {
        move |_, _| {
            Avatar::new("a", "Ada")
                .size(AvatarSize::Lg)
                .presence(Presence::Online)
                .speaking(true)
                .picture(Some(AvatarPicture::new(image.clone())))
                .into_any_element()
        }
    }

    #[gpui::test]
    fn a_picture_stays_inside_the_circle_under_ring_and_dot(cx: &mut gpui::TestAppContext) {
        let image = one_frame(cx);
        let n = crate::picture::testing::pictures_stay_in_their_masks(
            cx,
            "avatar",
            true,
            ringed(image.clone()),
        );
        assert_eq!(n, 1, "one rounded picture");
        // A circle: half the 64px box, never the 999px token.
        let corner = crate::picture::testing::picture_corner(cx, ringed(image.clone()));
        assert_eq!(corner, px(32.0));
        let (quads, sprites) = painted(cx, ringed(image));
        assert_eq!(sprites, 1);
        // The disc's fill is gone: the ring's two quads and the dot's two remain, drawn after the picture.
        assert_eq!(quads.len(), 4, "{quads:?}");
    }

    /// A Bot keeps the brand square whatever picture it is given.
    #[gpui::test]
    fn a_bot_never_shows_a_picture(cx: &mut gpui::TestAppContext) {
        let pic = still_picture(cx);
        let with = painted(cx, {
            let pic = pic.clone();
            move |_, _| {
                Avatar::new("b", "Beats")
                    .shape(AvatarShape::Bot)
                    .picture(Some(pic.clone()))
                    .into_any_element()
            }
        });
        let without = painted(cx, |_, _| {
            Avatar::new("b", "Beats")
                .shape(AvatarShape::Bot)
                .into_any_element()
        });
        assert_eq!(with.1, 0, "no picture sprite");
        assert_eq!(with.0.len(), 1, "the brand square");
        assert!(with.0[0].contains("Some("), "filled: {}", with.0[0]);
        assert_eq!(with, without);
        // The same picture on a person does draw, so this test can fail.
        let person = painted(cx, move |_, _| {
            Avatar::new("p", "Beats")
                .picture(Some(pic.clone()))
                .into_any_element()
        });
        assert_eq!(person.1, 1);
        assert!(person.0.is_empty(), "no disc fill under a picture");
    }

    /// A server icon is a rounded square of `--r-xl`, with or without its picture.
    #[gpui::test]
    fn a_server_icon_is_a_rounded_square(cx: &mut gpui::TestAppContext) {
        let pic = still_picture(cx);
        let corner = crate::picture::testing::picture_corner(cx, move |_, _| {
            Avatar::new("s", "Ada")
                .shape(AvatarShape::Server)
                .size(AvatarSize::Lg)
                .picture(Some(pic.clone()))
                .into_any_element()
        });
        assert_eq!(corner, radius::XL);
        let (quads, sprites) = painted(cx, |_, _| {
            Avatar::new("s", "Ada")
                .shape(AvatarShape::Server)
                .size(AvatarSize::Lg)
                .into_any_element()
        });
        assert_eq!((quads.len(), sprites), (1, 0));
        // The test window paints at scale 2: 10px is 20 scaled, where a circle's would be 64.
        assert!(quads[0].contains("top_left: 20px"), "{}", quads[0]);
    }

    /// The server header's 20px icon keeps the rail tile's share of its side as its corner: a rounded square, not a circle
    /// (review of avatars Task 8).
    #[gpui::test]
    fn a_small_server_icon_stays_a_rounded_square(cx: &mut gpui::TestAppContext) {
        let pic = still_picture(cx);
        let corner = crate::picture::testing::picture_corner(cx, move |_, _| {
            Avatar::new("s", "Ada")
                .shape(AvatarShape::Server)
                .size(AvatarSize::Sm)
                .picture(Some(pic.clone()))
                .into_any_element()
        });
        assert!(
            corner < px(10.0) && corner > px(4.0),
            "a 20px icon's corner is about 5px, not a circle's 10px: {corner:?}"
        );
        assert_eq!(server_corner(layout::RAIL_TILE), radius::XL);
        assert_eq!(server_corner(px(64.0)), radius::XL);
    }

    /// An animated picture plays under `Always`, and holds its first frame under Reduce Motion or on hover alone.
    #[gpui::test]
    fn animation_plays_only_where_the_rules_say(cx: &mut gpui::TestAppContext) {
        let frames_image = crate::picture::testing::decoded(cx, 8, 8);
        let pic = AvatarPicture {
            animation: Some(Lazy::new(move || Some(frames_image.clone()))),
            ..AvatarPicture::new(one_frame(cx))
        };
        let frames = |cx: &mut gpui::TestAppContext, animate: Animate, reduced: bool| {
            let pic = pic.clone();
            crate::components::attachments::testing::frames_painted(cx, reduced, move |_, _| {
                // Away from the origin, where a test window's pointer rests: it is not over the avatar.
                div()
                    .pt(px(100.0))
                    .pl(px(100.0))
                    .child(
                        Avatar::new("a", "Ada")
                            .picture(Some(pic.clone()))
                            .animate(animate),
                    )
                    .into_any_element()
            })
        };
        assert_eq!(frames(cx, Animate::Always, false), 2, "plays");
        assert_eq!(frames(cx, Animate::Always, true), 1, "reduce motion");
        assert_eq!(frames(cx, Animate::OnHover, false), 1, "not hovered");
    }

    /// An animated picture whose frames are built on demand, and how many times they were.
    fn counted(cx: &mut gpui::TestAppContext) -> (AvatarPicture, Rc<std::cell::Cell<usize>>) {
        let builds = Rc::new(std::cell::Cell::new(0));
        let (n, frames) = (builds.clone(), crate::picture::testing::decoded(cx, 8, 8));
        let pic = AvatarPicture {
            animation: Some(Lazy::new(move || {
                n.set(n.get() + 1);
                Some(frames.clone())
            })),
            ..AvatarPicture::new(one_frame(cx))
        };
        (pic, builds)
    }

    /// Frames are built when a picture plays, once while they are held, and let go when it stops; a picture that does not
    /// play draws its still and builds nothing.
    #[gpui::test]
    fn frames_are_built_only_while_a_picture_plays(cx: &mut gpui::TestAppContext) {
        let (pic, builds) = counted(cx);
        let mut held = None;
        for _ in 0..3 {
            let drawn = frames_to_draw(&pic, false, &mut held);
            assert!(Arc::ptr_eq(&drawn, &pic.still));
        }
        assert_eq!(
            (builds.get(), held.is_none()),
            (0, true),
            "a still builds nothing"
        );
        let first = frames_to_draw(&pic, true, &mut held);
        let again = frames_to_draw(&pic, true, &mut held);
        assert!(Arc::ptr_eq(&first, &again));
        assert!(!Arc::ptr_eq(&first, &pic.still), "the frames are drawn");
        assert_eq!(builds.get(), 1, "built once for the whole play");
        frames_to_draw(&pic, false, &mut held);
        assert!(held.is_none(), "the frames are let go when it stops");
    }

    /// Five animated pictures on screen, none hovered: nothing is built across renders. One that plays builds its frames once.
    #[gpui::test]
    fn only_the_playing_avatar_builds_its_frames(cx: &mut gpui::TestAppContext) {
        let made: Vec<_> = (0..5).map(|_| counted(cx)).collect();
        let pics: Vec<AvatarPicture> = made.iter().map(|(p, _)| p.clone()).collect();
        let (_host, vcx) = cx.add_window_view(move |_, _| {
            Host(Box::new(move |_, _| {
                let mut row = div().pt(px(100.0)).pl(px(100.0)).flex();
                for (n, p) in pics.iter().enumerate() {
                    // The fourth one plays; the others wait for a hover that never comes.
                    let animate = if n == 3 {
                        Animate::Always
                    } else {
                        Animate::OnHover
                    };
                    row = row.child(
                        Avatar::new(("a", n), "Ada")
                            .picture(Some(p.clone()))
                            .animate(animate),
                    );
                }
                row.into_any_element()
            }))
        });
        for _ in 0..3 {
            vcx.run_until_parked();
            vcx.update(|window, _| window.refresh());
        }
        let built: Vec<usize> = made.iter().map(|(_, b)| b.get()).collect();
        assert_eq!(built, vec![0, 0, 0, 1, 0]);
    }

    /// The choice every picture makes (an avatar, the rail tile): the frames under `Always`, the still when it is not
    /// hovered or Reduce Motion is on.
    #[gpui::test]
    fn a_tile_plays_by_the_avatar_rules(cx: &mut gpui::TestAppContext) {
        let (pic, builds) = counted(cx);
        let choose = |cx: &mut gpui::TestAppContext, animate: Animate, reduced: bool| {
            cx.update(|cx| cx.set_reduce_motion(reduced));
            let (pic, got) = (pic.clone(), Rc::new(std::cell::RefCell::new(None)));
            let out = got.clone();
            let (_host, vcx) = cx.add_window_view(move |_, _| {
                Host(Box::new(move |window, cx| {
                    let id = ElementId::from("tile");
                    *out.borrow_mut() = Some(picture_to_draw(&pic, &id, animate, window, cx).0);
                    div().into_any_element()
                }))
            });
            vcx.run_until_parked();
            got.take().expect("drawn")
        };
        assert!(Arc::ptr_eq(
            &choose(cx, Animate::OnHover, false),
            &pic.still
        ));
        assert_eq!(builds.get(), 0);
        assert!(!Arc::ptr_eq(
            &choose(cx, Animate::Always, false),
            &pic.still
        ));
        assert_eq!(builds.get(), 1);
    }

    /// A decoded one-frame `w` x `h` picture: GPUI uploads a picture's frames as they are drawn, and a one-frame picture's
    /// whole set is in the atlas as soon as it is drawn once (`has_image_atlas_entry` wants every frame).
    fn one_sized(cx: &mut gpui::TestAppContext, w: u32, h: u32) -> Arc<RenderImage> {
        let image = crate::picture::testing::png_sized(w, h);
        let vcx = cx.add_empty_window();
        let first = vcx.update(|window, cx| image.clone().get_render_image(window, cx));
        let decoded = match first {
            Some(r) => r,
            None => {
                vcx.run_until_parked();
                vcx.update(|window, cx| image.clone().get_render_image(window, cx))
                    .expect("decoded")
            }
        };
        // GPUI's asset cache holds a decoded image for good; the app's pictures are held by no cache.
        vcx.update(|_, cx| image.clone().remove_asset(cx));
        decoded
    }

    /// A picture whose every play builds new frames (a new image, so a new id), and the frames it has built.
    fn replayed(
        cx: &mut gpui::TestAppContext,
    ) -> (
        AvatarPicture,
        Rc<std::cell::RefCell<Vec<std::sync::Weak<RenderImage>>>>,
    ) {
        let made = Rc::new(std::cell::RefCell::new(Vec::new()));
        // One image per play, ready before the plays (each differs in size, so in id). The picture hands each over once and
        // keeps no hold of it, as the app's does; the test only watches.
        let ready: std::collections::VecDeque<_> =
            (0..4u32).map(|n| one_sized(cx, 8 + n, 8)).collect();
        let (log, ready) = (made.clone(), std::cell::RefCell::new(ready));
        let pic = AvatarPicture {
            animation: Some(Lazy::new(move || {
                let frames = ready.borrow_mut().pop_front()?;
                log.borrow_mut().push(Arc::downgrade(&frames));
                Some(frames)
            })),
            ..AvatarPicture::new(one_frame(cx))
        };
        (pic, made)
    }

    /// Avatars of pictures whose `animate` the test turns: `Always` plays one, `OnHover` (never hovered) stops it.
    fn switched(
        cx: &mut gpui::TestAppContext,
        pics: Vec<(AvatarPicture, Rc<std::cell::Cell<Animate>>)>,
    ) -> gpui::AnyWindowHandle {
        let (_host, vcx) = cx.add_window_view(move |_, _| {
            Host(Box::new(move |_, _| {
                let mut row = div().pt(px(100.0)).pl(px(100.0)).flex();
                for (n, (p, animate)) in pics.iter().enumerate() {
                    row = row.child(
                        Avatar::new(("a", n), "Ada")
                            .picture(Some(p.clone()))
                            .animate(animate.get()),
                    );
                }
                row.into_any_element()
            }))
        });
        vcx.run_until_parked();
        vcx.window_handle()
    }

    fn in_atlas(
        cx: &mut gpui::TestAppContext,
        window: gpui::AnyWindowHandle,
        i: &RenderImage,
    ) -> bool {
        cx.update_window(window, |_, window, _| window.has_image_atlas_entry(i))
            .expect("window")
    }

    fn settle(cx: &mut gpui::TestAppContext, window: gpui::AnyWindowHandle) {
        for _ in 0..2 {
            cx.run_until_parked();
            cx.update_window(window, |_, window, _| window.refresh())
                .expect("window");
            cx.run_until_parked();
        }
    }

    /// GPU memory: each play builds new frames, which are uploaded to the atlas as they are drawn; when the play stops they
    /// leave the atlas (`drop_image`), so hovering again and again does not grow the GPU's memory. The still stays.
    #[gpui::test]
    fn a_stopped_play_frees_its_frames_from_the_atlas(cx: &mut gpui::TestAppContext) {
        let (pic, made) = replayed(cx);
        let animate = Rc::new(std::cell::Cell::new(Animate::Always));
        let window = switched(cx, vec![(pic.clone(), animate.clone())]);
        let play = |n: usize| made.borrow()[n].clone();
        let drawn = |cx: &mut gpui::TestAppContext, n: usize| {
            play(n).upgrade().is_some_and(|f| in_atlas(cx, window, &f))
        };
        assert!(drawn(cx, 0), "the play's frames are drawn");
        let first = play(0).upgrade().expect("live").id;
        assert!(!freed_images().contains(&first), "not freed while playing");
        animate.set(Animate::OnHover);
        settle(cx, window);
        // `drop_image` was called on them (the record of the sweep), and they are gone.
        assert!(freed_images().contains(&first), "the stopped play is freed");
        assert!(play(0).upgrade().is_none(), "and nobody holds them");
        assert!(in_atlas(cx, window, &pic.still), "the still stays");
        animate.set(Animate::Always);
        settle(cx, window);
        assert_eq!(made.borrow().len(), 2, "a new play builds new frames");
        assert!(drawn(cx, 1), "the second play is drawn");
        let second = play(1).upgrade().expect("live").id;
        assert_ne!(first, second);
        assert!(!freed_images().contains(&second), "not freed while playing");
        animate.set(Animate::OnHover);
        settle(cx, window);
        assert!(freed_images().contains(&second), "and the second is freed");
        assert!(!freed_images().contains(&pic.still.id), "never the still");
        assert!(in_atlas(cx, window, &pic.still), "the still stays");
    }

    /// Frames two avatars of one picture share (as the app builds them, held weakly) stay in the atlas while either plays
    /// them, and leave it when the last one stops.
    #[gpui::test]
    fn shared_frames_stay_while_another_avatar_plays_them(cx: &mut gpui::TestAppContext) {
        let ready = std::cell::RefCell::new(Some(one_sized(cx, 8, 8)));
        let live = std::cell::RefCell::new(std::sync::Weak::<RenderImage>::new());
        let seen = Rc::new(std::cell::RefCell::new(
            std::sync::Weak::<RenderImage>::new(),
        ));
        let log = seen.clone();
        let pic = AvatarPicture {
            animation: Some(Lazy::new(move || {
                if let Some(f) = live.borrow().upgrade() {
                    return Some(f);
                }
                let f = ready.borrow_mut().take()?;
                *live.borrow_mut() = Arc::downgrade(&f);
                *log.borrow_mut() = Arc::downgrade(&f);
                Some(f)
            })),
            ..AvatarPicture::new(one_frame(cx))
        };
        let (a, b) = (
            Rc::new(std::cell::Cell::new(Animate::Always)),
            Rc::new(std::cell::Cell::new(Animate::Always)),
        );
        let window = switched(cx, vec![(pic.clone(), a.clone()), (pic, b.clone())]);
        let drawn = |cx: &mut gpui::TestAppContext| {
            let frames = seen.borrow().upgrade();
            frames.is_some_and(|f| in_atlas(cx, window, &f))
        };
        assert!(drawn(cx), "both play the one build");
        let id = seen.borrow().upgrade().expect("live").id;
        a.set(Animate::OnHover);
        settle(cx, window);
        assert!(drawn(cx), "the other still plays them");
        assert!(
            !freed_images().contains(&id),
            "held by the other: not freed"
        );
        b.set(Animate::OnHover);
        settle(cx, window);
        assert!(
            freed_images().contains(&id),
            "the last to stop lets them go"
        );
    }

    /// An offline picture is the desaturated still, with no animation; with none built it is the picture itself.
    #[gpui::test]
    fn an_offline_picture_draws_its_desaturated_still(cx: &mut gpui::TestAppContext) {
        let gray = crate::picture::testing::decoded(cx, 4, 4);
        let (mut pic, _) = counted(cx);
        assert_eq!(pic.offline(), pic, "no desaturated still: as it is");
        let g = gray.clone();
        pic.offline = Some(Lazy::new(move || Some(g.clone())));
        let off = pic.offline();
        assert!(Arc::ptr_eq(&off.still, &gray));
        assert!(off.animation.is_none());
    }

    #[test]
    fn sizes_match_avatar_css() {
        assert_eq!(AvatarSize::Member.metrics(), (px(28.0), text::MICRO));
        assert_eq!(AvatarSize::Lg.metrics().0, px(64.0));
        assert_eq!(AvatarSize::Voice.bot_radius(), radius::ROW);
        assert_eq!(AvatarSize::Md.bot_radius(), radius::BOT);
    }
}
