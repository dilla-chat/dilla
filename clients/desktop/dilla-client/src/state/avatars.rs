//! `avatars`: the profile pictures and server icons this client knows of (wire 9), as the UI draws them. A picture
//! is named by its `blob_id` only; its key stays in the core, and its decoded frames come from
//! [`crate::features::avatars::Avatars::picture`]. Nothing here prints a `blob_id` in Debug output.

use std::collections::HashMap;
use std::fmt;

use super::{CommunityId, UserId};

/// The slice.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AvatarState {
    /// Each person's current picture, while their record counts against their reference list.
    pub users: HashMap<UserId, PictureRef>,
    /// Each server's current icon.
    pub icons: HashMap<CommunityId, PictureRef>,
    /// Where a server icon's save stands, while one runs (the row of Server settings shows its step).
    pub icon_saving: HashMap<CommunityId, SaveStep>,
    /// This account's own picture, as Settings shows it (and the save in progress).
    pub own: OwnPicture,
    /// Raised each time a picture finishes decoding, so a view waiting for [`crate::features::avatars::Avatars::picture`]
    /// draws again.
    pub decoded: u64,
}

/// A picture as the UI knows it: which blob, whether it is animated, and whether its bytes are held here (`ready`).
/// While not ready the UI draws initials.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PictureRef {
    pub blob: [u8; 32],
    pub animated: bool,
    pub ready: bool,
}

/// Never prints the `blob_id`.
impl fmt::Debug for PictureRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PictureRef")
            .field("animated", &self.animated)
            .field("ready", &self.ready)
            .finish_non_exhaustive()
    }
}

/// This account's own picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OwnPicture {
    #[default]
    None,
    /// A new picture is being saved.
    Saving(SaveStep),
    /// The last save failed: the strings key of its line.
    Failed(&'static str),
    Set(PictureRef),
}

/// Where a save stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SaveStep {
    Processing,
    Uploading,
    Sending,
}
