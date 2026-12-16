//! `emoji`: wire 10's custom server emoji, the default skin tone and the recently picked emoji, as the UI draws them.
//! An emoji is named by its `asset_id` only; its key stays in the core, and its decoded frames come from
//! [`crate::features::emoji::Emoji::picture`]. Nothing here prints a name, an id or a blob id in Debug output.

use std::collections::HashMap;
use std::fmt;

use super::{CommunityId, UserId};

/// The slice.
#[derive(Clone, Debug, Default)]
pub struct EmojiState {
    /// Each community's custom emoji, in the catalog's order (`created_ts`, then `blob_id`).
    pub catalogs: HashMap<CommunityId, Vec<CustomEmoji>>,
    /// The default skin tone (`emoji.tone`), `None` for none.
    pub tone: Option<dilla_emoji::Tone>,
    /// The recently picked emoji, newest first (`emoji.recent`), at most 32.
    pub recent: Vec<RecentEntry>,
    /// Where the add in progress stands (the dialog shows its step), `None` when none runs.
    pub adding: Option<AddStep>,
    /// Raised each time an emoji finishes decoding or is found bad, so a view waiting for
    /// [`crate::features::emoji::Emoji::picture`] draws again.
    pub decoded: u64,
}

impl EmojiState {
    /// The custom emoji `id` of `community`'s catalog. Only that community's: an emoji of another server, or any in a
    /// DM (`community` is `None`), resolves to nothing (spec § 6: it shows as `:name:`).
    pub fn resolve(&self, community: Option<CommunityId>, id: &[u8; 16]) -> Option<&CustomEmoji> {
        self.catalogs.get(&community?)?.iter().find(|e| e.id == *id)
    }
}

/// One custom emoji of a catalog.
#[derive(Clone, PartialEq, Eq)]
pub struct CustomEmoji {
    /// The `asset_id`: what a `<:name:id>` token and a reaction carry.
    pub id: [u8; 16],
    /// The name as its uploader typed it.
    pub name: String,
    /// The name as it is shown and typed: `name`, or `name~N` for the Nth emoji whose case-folded name an earlier one has.
    pub shown: String,
    pub animated: bool,
    /// The account that added it ("Remove" shows to it and to holders of Manage server).
    pub uploader: UserId,
    /// The `blob_id` of its picture once its bytes are held here (what `picture` is asked with); `None` until then, and
    /// for a bad one.
    pub ready: Option<[u8; 32]>,
    /// The picture failed to open or decode: it shows as `:name:` and is never fetched again.
    pub bad: bool,
}

/// Never prints the id, the name or the blob.
impl fmt::Debug for CustomEmoji {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CustomEmoji")
            .field("animated", &self.animated)
            .field("ready", &self.ready.is_some())
            .field("bad", &self.bad)
            .finish_non_exhaustive()
    }
}

/// One recently picked emoji.
#[derive(Clone, PartialEq, Eq)]
pub enum RecentEntry {
    /// A Unicode emoji, as its sequence.
    Unicode(String),
    /// A custom emoji, by `asset_id`; kept though no catalog this device sees names it.
    Custom([u8; 16]),
}

/// Never prints the emoji or the id.
impl fmt::Debug for RecentEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Unicode(_) => "Unicode(..)",
            Self::Custom(_) => "Custom(..)",
        })
    }
}

/// Where an add stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AddStep {
    Processing,
    Uploading,
    Sending,
    /// The add failed: the strings key of its line.
    Failed(&'static str),
}
