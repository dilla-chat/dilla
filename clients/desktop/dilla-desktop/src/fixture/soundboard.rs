//! The soundboard facet of a fixture: `AppState::soundboard`, for `voice/soundboard`, `voice/soundboard-long` and
//! `voice/soundboard-uploader` only (the spec's world has no word for sounds). The catalog is what a client holds after the server's sounds were added and read:
//! twelve entries, complete, three of them favourites, added by another member, and the slider at 80 %. In
//! `voice/soundboard-long` the favourite "airhorn" has a name of the most characters a name may hold ([`LONG_NAME`]). In
//! `voice/soundboard-uploader` Mira owns the server, Ada may only play, and "ba dum tss" is hers. Every other fixture has no sounds.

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

/// `voice/soundboard-long`'s name for "airhorn": 24 characters, the most a name holds (spec § Limits, `name`), wider
/// than a tile. It sorts first, so both its tiles (favourites, server's section) show above the list's fold.
const LONG_NAME: &str = "Alla ska lyda på mig nu!";

/// The sounds' uploader is mira, resolved only here: the other worlds need not hold her (dms conversation-b does not).
pub(super) fn apply(name: &str, ids: Ids<'_>, state: &mut AppState) {
    let long = match name {
        "voice/soundboard" | "voice/soundboard-uploader" => false,
        "voice/soundboard-long" => true,
        _ => return,
    };
    let mira = ids.user("mira");
    let Some(community) = state.communities.first().map(|c| c.id) else {
        return;
    };
    let own = name == "voice/soundboard-uploader";
    let entries: Vec<SoundEntry> = SOUNDS
        .iter()
        .enumerate()
        .map(|(i, (name, icon, favourite))| SoundEntry {
            asset: AssetId([i as u8 + 1; 16]),
            name: if long && *name == "airhorn" {
                LONG_NAME
            } else {
                name
            }
            .to_owned(),
            icon: (*icon).to_owned(),
            duration_ms: 2_000,
            uploader: if own && *name == "ba dum tss" {
                ids.user("ada")
            } else {
                mira
            },
            suffix: 0,
            edit_rev: 0,
            editor: None,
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
            editable: true,
            removed: Default::default(),
        },
    );
    state.soundboard.volume = 80;
}
