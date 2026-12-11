//! `Avatar` (packages/ui/src/Avatar): a coloured disc (or a square for a bot) with initials and an optional presence dot.

use gpui::{
    App, BorderStyle, Bounds, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement,
    Pixels, RenderOnce, SharedString, Styled, Window, canvas, div, hsla, px, quad,
};

use crate::metrics::Density;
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
        };
        let mut root = div()
            .id(self.id)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(side)
            .rounded(corner)
            .bg(bg)
            .child(
                line(
                    initials,
                    initials_size,
                    crate::text::root_line_height(initials_size),
                    color::BRAND_INK,
                )
                .weight(font::WEIGHT_DISPLAY),
            );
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

    #[test]
    fn sizes_match_avatar_css() {
        assert_eq!(AvatarSize::Member.metrics(), (px(28.0), text::MICRO));
        assert_eq!(AvatarSize::Lg.metrics().0, px(64.0));
        assert_eq!(AvatarSize::Voice.bot_radius(), radius::ROW);
        assert_eq!(AvatarSize::Md.bot_radius(), radius::BOT);
    }
}
