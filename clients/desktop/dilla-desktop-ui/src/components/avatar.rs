//! `Avatar` (packages/ui/src/Avatar): a coloured disc (or a square for a bot) with initials and an optional presence dot.

use std::sync::Arc;

use gpui::{
    App, BorderStyle, Bounds, ElementId, Hsla, ImageSource, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Pixels, RenderImage, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, canvas, div, hsla, px, quad,
};

use crate::metrics::Density;
use crate::picture::rounded_picture;
use crate::text::line;
use crate::tokens::{color, font, radius, text};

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

/// A decoded profile picture or server icon: the still (an animation's first frame) and, for an animation, all its frames
/// (each with its delay).
#[derive(Clone)]
pub struct AvatarPicture {
    pub still: Arc<RenderImage>,
    pub animated: Option<Arc<RenderImage>>,
}

impl std::fmt::Debug for AvatarPicture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvatarPicture")
            .field("animated", &self.animated.is_some())
            .finish_non_exhaustive()
    }
}

/// The same frames (not the same pixels): what a props struct compares.
impl PartialEq for AvatarPicture {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.still, &other.still)
            && match (&self.animated, &other.animated) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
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
        }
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

    pub fn presence(mut self, presence: Presence) -> Self {
        self.presence = Some(presence);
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

impl RenderOnce for Avatar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (mut side, initials_size) = self.size.metrics();
        if self.size == AvatarSize::Md {
            side = self
                .density
                .unwrap_or_else(|| Density::of(window, cx))
                .avatar();
        }
        let initials = self
            .initials
            .unwrap_or_else(|| initials_of(&self.name).into());
        let disc = match (self.fill, self.hue) {
            (Some(fill), _) => fill,
            (None, Some(h)) => hsl(h, 45, 42),
            (None, None) => {
                let (h, s, l) = colour_of(&self.name);
                hsl(h, s, l)
            }
        };
        let (bg, corner) = match self.shape {
            AvatarShape::Circle => (disc, radius::AVATAR),
            AvatarShape::Bot => (color::BRAND, self.size.bot_radius()),
            AvatarShape::Server => (disc, radius::XL),
        };
        // A Bot never shows a picture.
        let picture = self.picture.filter(|_| self.shape != AvatarShape::Bot);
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
            let hover = (picture.animated.is_some() && self.animate == Animate::OnHover)
                .then(|| window.use_keyed_state((id.clone(), "avatar-hover"), cx, |_, _| false));
            let hovered = hover.as_ref().is_some_and(|h| *h.read(cx));
            let play = shows_animation(
                picture.animated.is_some(),
                self.animate,
                hovered,
                cx.reduce_motion(),
            );
            let frames = match (&picture.animated, play) {
                (Some(animated), true) => animated.clone(),
                _ => picture.still,
            };
            if let Some(hover) = hover {
                root = root.on_hover(move |&over, _, cx| {
                    hover.update(cx, |h, cx| {
                        if *h != over {
                            *h = over;
                            cx.notify();
                        }
                    });
                });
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
            root = root.bg(bg).child(
                line(
                    initials,
                    initials_size,
                    crate::text::root_line_height(initials_size),
                    color::BRAND_INK,
                )
                .weight(font::WEIGHT_DISPLAY),
            );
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
        AvatarPicture {
            still: one_frame(cx),
            animated: None,
        }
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

    fn ringed(image: Arc<RenderImage>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyElement {
        move |_, _| {
            Avatar::new("a", "Ada")
                .size(AvatarSize::Lg)
                .presence(Presence::Online)
                .speaking(true)
                .picture(Some(AvatarPicture {
                    still: image.clone(),
                    animated: None,
                }))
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

    /// An animated picture plays under `Always`, and holds its first frame under Reduce Motion or on hover alone.
    #[gpui::test]
    fn animation_plays_only_where_the_rules_say(cx: &mut gpui::TestAppContext) {
        let pic = AvatarPicture {
            still: one_frame(cx),
            animated: Some(crate::picture::testing::decoded(cx, 8, 8)),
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

    #[test]
    fn sizes_match_avatar_css() {
        assert_eq!(AvatarSize::Member.metrics(), (px(28.0), text::MICRO));
        assert_eq!(AvatarSize::Lg.metrics().0, px(64.0));
        assert_eq!(AvatarSize::Voice.bot_radius(), radius::ROW);
        assert_eq!(AvatarSize::Md.bot_radius(), radius::BOT);
    }
}
