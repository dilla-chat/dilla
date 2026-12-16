//! Profile pictures and server icons (wire 9): the image pipeline that turns a chosen file into the stored picture
//! ([`image::process`]), the checks and decode of a received one ([`image::decode_stored`]), the encrypted on-disk
//! cache of decrypted pictures and the decoded in-memory LRU ([`cache`]), the fetch rules ([`fetch`]) and the runtime
//! that sets, removes, delivers, fetches and recovers them ([`runtime`]). Nothing here logs picture bytes, keys, blob
//! ids, user ids, names or paths: a failure is its step and its code.

pub mod cache;
pub mod fetch;
pub mod image;
pub(crate) mod runtime;

use std::fmt;
use std::sync::Arc;

use tokio::sync::oneshot;

use crate::client::{Client, Inner};
use crate::state::{CommunityId, UserId};

pub use cache::{Cached, DECODED_BUDGET, DecodedLru, ImageCache, ImageCacheError};
pub use fetch::MAX_PICTURE_DOWNLOADS;
pub use image::{
    ANIMATED_OUT, Crop, MAX_ANIMATED_BYTES, MAX_ANIMATED_SIDE, MAX_DURATION, MAX_FRAMES,
    MAX_INPUT_BYTES, MAX_STILL_SIDE, MAX_STORED, PREVIEW_FRAMES, Picture, PictureRefused, Probe,
    Processed, RgbaFrame, STILL_OUT, decode_stored, decode_stored_still, preview, probe, process,
};

/// Whose picture: a person's profile picture or a server's icon.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum AvatarTarget {
    User(UserId),
    Community(CommunityId),
}

/// Never prints the id.
impl fmt::Debug for AvatarTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::User(_) => "User(..)",
            Self::Community(_) => "Community(..)",
        })
    }
}

/// Which pictures are fetched first: this account's own, then the people in the call, then what a list shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FetchPriority {
    Own,
    Call,
    Visible,
}

/// Why setting or removing a picture failed. [`AvatarError::key`] is the strings key of its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AvatarError {
    /// Not connected: refused before anything was processed.
    Offline,
    /// The chosen file was refused by the image pipeline.
    Refused(PictureRefused),
    /// `409 E_ASSET_LIMIT`: two references are live and neither could be cleared.
    Limit,
    /// `413`, or a picture whose ciphertext would pass 3 MiB.
    TooLarge,
    /// `403`: not allowed (a server icon needs Manage server).
    Forbidden,
    Failed,
}

impl AvatarError {
    /// The strings key of the error's line.
    pub fn key(&self) -> &'static str {
        match self {
            Self::Offline => "avatar.error.offline",
            Self::Refused(r) => r.key(),
            Self::Limit => "avatar.error.limit",
            Self::TooLarge => "avatar.error.serverTooLarge",
            Self::Forbidden => "avatar.error.forbidden",
            Self::Failed => "avatar.error.failed",
        }
    }
}

/// The pictures' handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Avatars {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Avatars`] handle.
    pub fn avatars(&self) -> Avatars {
        Avatars {
            inner: self.inner().clone(),
        }
    }
}

impl Avatars {
    /// The UI is about to draw `target` (a list row, a call tile, Settings): its record is asked for, its list read
    /// and its picture fetched as needed. Idempotent and coalesced: a want already held only refreshes its order.
    pub fn want(&self, target: AvatarTarget, priority: FetchPriority) {
        if self.inner.avatars().want(target, priority) {
            runtime::wake(&self.inner);
        }
    }

    /// The decoded picture of `blob`, when the LRU holds it. A miss queues its decode (once its bytes are held here)
    /// and answers `None`: [`crate::state::avatars::AvatarState::decoded`] rises when it lands.
    pub fn picture(&self, blob: &[u8; 32]) -> Option<Arc<Picture>> {
        runtime::picture(&self.inner, blob)
    }

    /// Sets this account's profile picture from `src` cropped to `crop`: processed, sealed, uploaded, confirmed, then
    /// sent into every server's assets group and every DM this account has posted in; the old picture is deleted.
    pub fn set_own(&self, src: Vec<u8>, crop: Crop) -> oneshot::Receiver<Result<(), AvatarError>> {
        let inner = self.inner.clone();
        run(&self.inner, async move {
            runtime::set_own(&inner, src, crop).await
        })
    }

    /// Removes this account's profile picture everywhere.
    pub fn remove_own(&self) -> oneshot::Receiver<Result<(), AvatarError>> {
        let inner = self.inner.clone();
        run(
            &self.inner,
            async move { runtime::remove_own(&inner).await },
        )
    }

    /// Sets `community`'s server icon (Manage server).
    pub fn set_icon(
        &self,
        community: CommunityId,
        src: Vec<u8>,
        crop: Crop,
    ) -> oneshot::Receiver<Result<(), AvatarError>> {
        let inner = self.inner.clone();
        run(&self.inner, async move {
            runtime::set_icon(&inner, community, src, crop).await
        })
    }

    /// Removes `community`'s server icon (Manage server).
    pub fn remove_icon(
        &self,
        community: CommunityId,
    ) -> oneshot::Receiver<Result<(), AvatarError>> {
        let inner = self.inner.clone();
        run(&self.inner, async move {
            runtime::remove_icon(&inner, community).await
        })
    }
}

/// Feature `testing`: what the end-to-end tests reach beyond the product's own handle.
#[cfg(feature = "testing")]
impl Avatars {
    /// Sets this account's picture from `plain` and `meta` as they are, skipping the image pipeline: a picture the
    /// pipeline would never make (random bytes whose meta says an image), to meet a receiver's bad-blob rule.
    pub fn set_own_made(
        &self,
        plain: Vec<u8>,
        meta: dilla_core::assets::PictureMeta,
    ) -> oneshot::Receiver<Result<(), AvatarError>> {
        let inner = self.inner.clone();
        run(&self.inner, async move {
            runtime::set_own_made(&inner, Processed { plain, meta }).await
        })
    }

    /// Holds every send of the own record while `hold` is true: a set then confirms and records, and sends nothing, as a
    /// client that crashed between the confirm and the sends. The next start sends what is owed.
    pub fn hold_sends(&self, hold: bool) {
        runtime::hold_sends(&self.inner, hold);
    }

    /// The picture cache's row for `blob`.
    pub fn cached(&self, blob: &[u8; 32]) -> Cached {
        self.inner.pictures().get(blob)
    }

    /// Whether the runtime marked `blob` bad (it is never fetched again until a record names another).
    pub fn is_bad(&self, blob: &[u8; 32]) -> bool {
        runtime::is_bad(&self.inner, blob)
    }
}

/// Runs `f` on the client's runtime; a client that stops first answers [`AvatarError::Failed`].
fn run(
    inner: &Arc<Inner>,
    f: impl std::future::Future<Output = Result<(), AvatarError>> + Send + 'static,
) -> oneshot::Receiver<Result<(), AvatarError>> {
    let (tx, rx) = oneshot::channel();
    drop(inner.spawn(async move {
        let _ = tx.send(f.await);
        Ok(())
    }));
    rx
}

#[cfg(test)]
pub(crate) mod tests;
