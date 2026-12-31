//! What the views of a call share (`components/voice/`): how a person's voice state is marked.

use gpui::{
    AnyElement, Div, ElementId, InteractiveElement as _, IntoElement as _, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, div, px,
};

use crate::a11y::{Accessible as _, Role};
use crate::icon::Icon;
use crate::icon_names::IconName;
use crate::text::line;
use crate::tokens::{color, font, radius, text};

/// A mark's glyph.
const GLYPH: f32 = 12.0;
/// The lock before a glyph that a moderator set.
const LOCK: f32 = 9.0;
const LOCK_GAP: f32 = 1.0;
const LIVE_PAD_X: f32 = 4.0;

/// What is marked on a person of a call. A moderator's mark stands in place of the person's own it covers.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct PersonMarks {
    pub muted: bool,
    pub deafened: bool,
    pub mute_by_moderator: bool,
    pub deafen_by_moderator: bool,
    pub live: bool,
    pub speaking: bool,
}

/// One glyph of the marks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mark {
    Muted,
    MutedByModerator,
    Deafened,
    DeafenedByModerator,
}

impl Mark {
    pub fn by_moderator(self) -> bool {
        matches!(self, Self::MutedByModerator | Self::DeafenedByModerator)
    }

    pub fn icon(self) -> IconName {
        match self {
            Self::Muted | Self::MutedByModerator => IconName::MicOff,
            Self::Deafened | Self::DeafenedByModerator => IconName::HeadphoneOff,
        }
    }
}

impl PersonMarks {
    /// The glyphs, in the order they are drawn and said.
    pub fn glyphs(&self) -> impl Iterator<Item = Mark> + use<> {
        [
            (self.muted, Mark::Muted),
            (self.mute_by_moderator, Mark::MutedByModerator),
            (self.deafened, Mark::Deafened),
            (self.deafen_by_moderator, Mark::DeafenedByModerator),
        ]
        .into_iter()
        .filter_map(|(on, mark)| on.then_some(mark))
    }
}

/// A person's marks as a sidebar row, a tile and a member row draw them: LIVE while they share, then the glyphs. Each
/// is named by `words`. `view` and `who` make the ids: `{view}-mic-off-{who}`, `{view}-moderated-{who}`.
pub fn person_marks(
    view: &str,
    who: &str,
    marks: &PersonMarks,
    words: fn(Mark) -> &'static str,
) -> Vec<AnyElement> {
    let live = marks.live.then(|| live_tag().into_any_element());
    let glyphs = marks.glyphs().map(|mark| {
        let what = if mark.by_moderator() {
            "moderated"
        } else {
            mark.icon().name()
        };
        glyph(format!("{view}-{what}-{who}"), mark, words(mark))
    });
    live.into_iter().chain(glyphs).collect()
}

fn glyph(id: String, mark: Mark, words: &'static str) -> AnyElement {
    let glyph = div()
        .id(ElementId::Name(id.clone().into()))
        .debug_selector(move || id)
        .a11y(Role::Image, words)
        .flex_none()
        .flex()
        .items_center();
    let icon = Icon::new(mark.icon()).size(px(GLYPH)).color(color::DANGER);
    if mark.by_moderator() {
        // A server's hand on it, not the person's own: a lock before the glyph, and the words on hover.
        glyph
            .gap(px(LOCK_GAP))
            .tooltip(super::tooltip::tooltip(words, &[]))
            .child(
                Icon::new(IconName::Lock)
                    .size(px(LOCK))
                    .color(color::DANGER),
            )
            .child(icon)
            .into_any_element()
    } else {
        glyph.child(icon).into_any_element()
    }
}

/// The tag of someone who shares their screen.
pub fn live_tag() -> Div {
    div()
        .flex_none()
        .px(px(LIVE_PAD_X))
        .rounded(radius::TAG)
        .bg(color::DANGER)
        .child(line("LIVE", text::MICRO, 14.0, color::DANGER_INK).weight(font::WEIGHT_LABEL))
}
