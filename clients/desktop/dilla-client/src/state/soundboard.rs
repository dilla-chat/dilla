//! `soundboard`: the soundboard plan's slice of [`super::AppState`] (Task 8): each community's sound catalog as the
//! core holds it, who is playing a sound in this device's call, the press notice under the grid and the soundboard
//! volume.
//!
//! Nothing here holds key material: a sound's key and nonce stay in the core's catalog, and a clip's samples are read
//! through `Soundboard::clip`, never from a slice.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::{CommunityId, UserId};
use crate::features::soundboard::{AssetId, PlayId};

/// The soundboard slice.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundboardState {
    /// Each community's catalog, by community; a community this device left has none.
    pub catalogs: BTreeMap<CommunityId, Catalog>,
    /// Who plays a sound in this device's call now, by user (one sound per person), this device's own user included.
    pub playing: BTreeMap<UserId, Playing>,
    /// Why the last press played nothing, shown under the grid for 3 s from the instant.
    pub notice: Option<(PlayNotice, Instant)>,
    /// The soundboard slider, 0 to 100 (`soundboard.volume`, a local preference, 100 when never set).
    pub volume: u8,
}

impl Default for SoundboardState {
    fn default() -> Self {
        Self {
            catalogs: BTreeMap::new(),
            playing: BTreeMap::new(),
            notice: None,
            volume: 100,
        }
    }
}

/// One community's catalog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// The accepted entries, in the reference list's order (`created_ts`, then `blob_id`).
    pub entries: Vec<SoundEntry>,
    /// The catalog holds an entry for every live, confirmed reference (spec § 4). While it is not and
    /// [`Catalog::live_refs`] is above 0, the picker says sounds are on their way (`soundboard.arriving`).
    pub complete: bool,
    /// The community's live references, pending or confirmed, as last read: the count the 48 cap is checked against
    /// ("48 of 48 sounds").
    pub live_refs: u32,
    /// The instance takes edits of a sound's name and icon: its edit list was read. `false` until then, and on an
    /// instance older than the route: the picker offers no "Edit sound".
    pub editable: bool,
    /// Who removed a sound this device listed since the client started, where a remove hint said so. Never holds a
    /// sound of [`Catalog::entries`]; one that is in neither was removed by nobody known.
    pub removed: BTreeMap<AssetId, UserId>,
}

/// One sound of a catalog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SoundEntry {
    pub asset: AssetId,
    pub name: String,
    pub icon: String,
    pub duration_ms: u32,
    /// The account that added it (the reference's `uploader_user`): "Remove sound" shows to it and to holders of
    /// Manage sounds (pre-flight F11).
    pub uploader: UserId,
    /// 0, or the entry's place among entries of an equal name from 2: shown as " (2)" (spec § 3 rule 5).
    pub suffix: u8,
    /// The number of the sound's newest edit on the instance, 0 for none: what [`crate::features::soundboard::Soundboard::edit`]
    /// takes as `base_rev`. Also of an edit this device did not take, whose name does not show.
    pub edit_rev: u64,
    /// Who made that edit; `None` when there is none or this device did not take it.
    pub editor: Option<UserId>,
    /// Its validated clip is in the clip store.
    pub cached: bool,
    /// Its blob failed validation: shown unavailable, never played, never fetched again.
    pub bad: bool,
    pub favourite: bool,
}

/// A sound playing in this device's call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Playing {
    pub play_id: PlayId,
    pub asset: AssetId,
    pub started: Instant,
    pub duration: Duration,
}

/// Why a press played nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayNotice {
    /// `429`: "Wait a moment before playing another sound."
    Cooldown,
    /// `403`: "You can't play sounds right now."
    Forbidden,
}
