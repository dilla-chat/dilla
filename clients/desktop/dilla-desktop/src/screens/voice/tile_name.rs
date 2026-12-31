//! What a stage tile says to a screen reader, and where the arrows go from it. Nothing is drawn here.

use dilla_desktop_ui::components::voice::{Mark, PersonMarks};

use crate::strings::t;

/// A person's tile, as it is drawn: its caption's name ("Ada (you)" for this device's own).
#[derive(Default)]
pub(super) struct TileSaid<'a> {
    pub name: &'a str,
    pub marks: PersonMarks,
    pub playback_only: bool,
    /// The stream's state word: "not heard yet", "unverified stream".
    pub trust: Option<&'a str>,
}

/// What a person's marks say, in the order they are drawn.
/// `live` is not among them: the share's own tile and the sidebar's LIVE tag say it, and a member's row adds "sharing".
pub(crate) fn mark_words<'a>(m: &PersonMarks) -> impl Iterator<Item = &'a str> + use<'a> {
    let glyphs = m.glyphs().map(|mark| {
        t(match mark {
            Mark::Muted => "voice.state.muted",
            Mark::MutedByModerator => "voice.state.mutedByModerator",
            Mark::Deafened => "voice.state.deafened",
            Mark::DeafenedByModerator => "voice.state.deafenedByModerator",
        })
    });
    let speaking = m.speaking.then(|| t("voice.state.speaking"));
    let words = speaking.into_iter().chain(glyphs);
    words.map(|word| -> &'a str { word })
}

/// "Mira, speaking"; the trust word last.
pub(super) fn tile_name(said: &TileSaid) -> String {
    std::iter::once(said.name)
        .chain(mark_words(&said.marks))
        .chain(said.playback_only.then(|| t("voice.bot.playbackOnly")))
        .chain(said.trust)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The tile `key` goes to from tile `from` of `n` in `cols` columns; `cols` 0: one row. `None`: the key
/// moves nothing there.
pub(super) fn step(from: usize, n: usize, cols: usize, key: &str) -> Option<usize> {
    let last = n.checked_sub(1)?;
    match key {
        "home" => Some(0),
        "end" => Some(last),
        "left" => from.checked_sub(1),
        "right" => (from < last).then_some(from + 1),
        "up" if cols > 0 => from.checked_sub(cols),
        // A short last row is reached at its last tile.
        "down" if cols > 0 && from / cols < last / cols => Some((from + cols).min(last)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tile_says_who_and_how() {
        use dilla_client::state::voice::moderation::{DEAFENED, MUTED};
        let said = |name, marks| {
            tile_name(&TileSaid {
                name,
                marks,
                ..TileSaid::default()
            })
        };
        let speaking = PersonMarks {
            speaking: true,
            ..PersonMarks::default()
        };
        assert_eq!(said("Mira", speaking), "Mira, speaking");
        let marks = crate::screens::voice::marks_of;
        assert_eq!(said("Björn", marks(true, false, 0)), "Björn, muted");
        let both = marks(true, true, 0);
        assert_eq!(said("Lin", both), "Lin, muted, deafened");
        let held = marks(true, true, MUTED);
        assert_eq!(said("Sam", held), "Sam, muted by a moderator, deafened");
        let held = marks(true, true, MUTED | DEAFENED);
        assert_eq!(said("Sam", held), "Sam, deafened by a moderator");
        let glenn = TileSaid {
            name: "Glenn",
            playback_only: true,
            trust: Some("not heard yet"),
            ..TileSaid::default()
        };
        assert_eq!(tile_name(&glenn), "Glenn, playback only, not heard yet");
    }

    #[test]
    fn arrows_go_by_column_and_row() {
        let grid = |from, key| step(from, 8, 3, key);
        assert_eq!(grid(2, "right"), Some(3));
        assert_eq!(grid(1, "down"), Some(4));
        assert_eq!(grid(5, "down"), Some(7), "the short row's last");
        assert_eq!(grid(7, "down"), None);
        assert_eq!(grid(4, "up"), Some(1));
        assert_eq!(grid(1, "up"), None);
        assert_eq!(grid(0, "left"), None);
        assert_eq!(grid(7, "right"), None);
        assert_eq!(grid(5, "home"), Some(0));
        assert_eq!(grid(0, "end"), Some(7));
        assert_eq!(step(2, 8, 0, "up"), None);
        assert_eq!(step(2, 8, 0, "down"), None);
        assert_eq!(step(2, 8, 0, "right"), Some(3));
        assert_eq!(step(0, 0, 3, "end"), None);
    }
}
