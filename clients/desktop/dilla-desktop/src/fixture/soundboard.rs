//! The soundboard facet of a fixture: `AppState::soundboard`, for `voice/soundboard` only (the spec's world has no word for
//! sounds). The catalog is what a client holds after the server's sounds were added and read: twelve entries, complete,
//! three of them favourites, added by another member, and the slider at 80 %. Every other fixture has no sounds.

use dilla_client::features::soundboard::AssetId;
use dilla_client::state::AppState;
use dilla_client::state::soundboard::{Catalog, SoundEntry};

use super::Ids;

/// The favourites, then the rest: name, icon (the add dialog's icon set) and whether it is a favourite.
const SOUNDS: [(&str, &str, bool); 12] = [
    ("airhorn", "megaphone", true),
    ("tada", "sparkles", true),
    ("crickets", "bug", true),
    ("applause", "thumbs-up", false),
    ("ba dum tss", "drum", false),
    ("boing", "activity", false),
    ("drum roll", "drum", false),
    ("level up", "arrow-up", false),
    ("nope", "x", false),
    ("scratch", "disc", false),
    ("trombone", "frown", false),
    ("whoosh", "wind", false),
];

/// The sounds' uploader is mira, resolved only here: the other worlds need not hold her (dms conversation-b does not).
pub(super) fn apply(name: &str, ids: Ids<'_>, state: &mut AppState) {
    if name != "voice/soundboard" {
        return;
    }
    let uploader = ids.user("mira");
    let Some(community) = state.communities.first().map(|c| c.id) else {
        return;
    };
    let entries: Vec<SoundEntry> = SOUNDS
        .iter()
        .enumerate()
        .map(|(i, (name, icon, favourite))| SoundEntry {
            asset: AssetId([i as u8 + 1; 16]),
            name: (*name).to_owned(),
            icon: (*icon).to_owned(),
            duration_ms: 2_000,
            uploader,
            suffix: 0,
            cached: true,
            bad: false,
            favourite: *favourite,
        })
        .collect();
    let live_refs = entries.len() as u32;
    state.soundboard.catalogs.insert(
        community,
        Catalog {
            entries,
            complete: true,
            live_refs,
        },
    );
    state.soundboard.volume = 80;
}
