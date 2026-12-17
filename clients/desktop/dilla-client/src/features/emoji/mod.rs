//! Custom server emoji, the default skin tone and the recently picked emoji (wire 10; spec
//! `2026-12-16-emoji-and-link-previews-design.md` §§ 4 to 6): the image pipeline that turns a chosen file into the stored
//! emoji ([`image::process_emoji`]), the runtime that adds, removes, fetches and decodes them ([`runtime`]) and the two
//! synced settings, `emoji.tone` and `emoji.recent` ([`recent`]). The images ride the avatars' machinery: the same
//! picture cache, decode and fetch rules. Nothing here logs an emoji's name, id, blob id, key or image: a failure is its
//! step and its code.

pub mod image;
pub mod recent;
pub(crate) mod runtime;

use std::sync::Arc;

use dilla_emoji::Tone;
use tokio::sync::oneshot;

use crate::client::{Client, Inner};
use crate::features::avatars::{Picture, PictureRefused};
use crate::state::CommunityId;
use crate::state::emoji::RecentEntry;

/// The name rule and the cap a server's catalog holds, for the screen that adds emoji (it refuses before it asks).
pub use dilla_core::assets::{MAX_EMOJI_PER_COMMUNITY, emoji_name_ok};
/// The core's token grammar (`<:name:id>`), so a screen reads a message with the one parser the envelope checks with.
pub use dilla_core::envelope::{EmojiToken, parse_token};
pub use image::{
    EMOJI_OUT, MAX_EMOJI_DURATION, MAX_EMOJI_FRAMES, MAX_EMOJI_INPUT, MAX_EMOJI_PLAIN,
    MAX_EMOJI_SIDE_IN, MAX_EMOJI_STORED, ProcessedEmoji, default_name, gif_budget, process_emoji,
};
pub use recent::{MAX_RECENT, decode_recent, encode_recent, push_recent};

/// Why adding or removing an emoji failed. [`EmojiError::key`] is the strings key of its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmojiError {
    /// Not connected: refused before anything was processed.
    Offline,
    /// The chosen file was refused by the image pipeline.
    Refused(PictureRefused),
    /// The name is not 2 to 32 of `[A-Za-z0-9_]`.
    BadName,
    /// The community's catalog holds the name already (case-folded).
    Taken,
    /// `409`: the community holds its 250 emoji.
    Limit,
    /// `403`: not allowed (Manage server).
    Forbidden,
    Failed,
}

impl EmojiError {
    /// The strings key of the error's line.
    pub fn key(&self) -> &'static str {
        match self {
            Self::Offline => "emoji.error.offline",
            Self::Refused(r) => match r {
                PictureRefused::Format | PictureRefused::Undecodable => "emoji.error.format",
                PictureRefused::TooLarge => "emoji.error.tooLarge",
                PictureRefused::TooManyPixels => "emoji.error.pixels",
                PictureRefused::TooManyFrames => "emoji.error.frames",
                PictureRefused::TooLong => "emoji.error.long",
                PictureRefused::AnimatedTooLarge => "emoji.error.animatedTooLarge",
            },
            Self::BadName => "emoji.error.badName",
            Self::Taken => "emoji.error.taken",
            Self::Limit => "emoji.error.limit",
            Self::Forbidden => "emoji.error.forbidden",
            Self::Failed => "emoji.error.failed",
        }
    }
}

/// The emoji's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Emoji {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Emoji`] handle.
    pub fn emoji(&self) -> Emoji {
        Emoji {
            inner: self.inner().clone(),
        }
    }
}

impl Emoji {
    /// The UI is about to draw custom emoji `id` of `community` (a visible row, the open picker): its image is fetched as
    /// needed. Idempotent and coalesced: a want already held only refreshes its order, and at most four downloads run at
    /// once, each failure backing off from 5 s up to 600 s. A blob that fails to open or decode is marked bad until a
    /// new record names another.
    pub fn want(&self, community: CommunityId, id: [u8; 16]) {
        if self.inner.emoji().want(community, id) {
            runtime::wake(&self.inner);
        }
    }

    /// The decoded picture of `blob` (a [`crate::state::emoji::CustomEmoji::ready`]), when the LRU holds it. A miss
    /// queues its decode (once its bytes are held here) and answers `None`:
    /// [`crate::state::emoji::EmojiState::decoded`] rises when it lands.
    pub fn picture(&self, blob: &[u8; 32]) -> Option<Arc<Picture>> {
        runtime::picture(&self.inner, blob)
    }

    /// Adds `src` to `community` as `name`: refused before anything is processed when offline, when `name` is not an
    /// emoji name or when the catalog holds it (case-folded); then processed, sealed, uploaded, confirmed and sent into
    /// the community's assets group. [`crate::state::emoji::EmojiState::adding`] carries the step.
    pub fn add(
        &self,
        community: CommunityId,
        src: Vec<u8>,
        name: String,
    ) -> oneshot::Receiver<Result<(), EmojiError>> {
        let inner = self.inner.clone();
        run(&self.inner, async move {
            runtime::add(&inner, community, src, name).await
        })
    }

    /// Removes emoji `id` from `community` (a holder of Manage server): the remove hint is sealed and
    /// the blob's reference deleted.
    pub fn remove(
        &self,
        community: CommunityId,
        id: [u8; 16],
    ) -> oneshot::Receiver<Result<(), EmojiError>> {
        let inner = self.inner.clone();
        run(&self.inner, async move {
            runtime::remove(&inner, community, id).await
        })
    }

    /// Sets the default skin tone (`None`: none), written at once and recorded for the account.
    pub fn set_tone(&self, tone: Option<Tone>) {
        runtime::set_tone(&self.inner, tone);
    }

    /// `entry` was picked: it moves to the front of the recent list (at most 32), written at once and recorded for the
    /// account.
    pub fn picked(&self, entry: RecentEntry) {
        runtime::picked(&self.inner, entry);
    }
}

/// Runs `f` on the client's runtime; a client that stops first answers [`EmojiError::Failed`].
fn run(
    inner: &Arc<Inner>,
    f: impl std::future::Future<Output = Result<(), EmojiError>> + Send + 'static,
) -> oneshot::Receiver<Result<(), EmojiError>> {
    let (tx, rx) = oneshot::channel();
    drop(inner.spawn(async move {
        let _ = tx.send(f.await);
        Ok(())
    }));
    rx
}

#[cfg(test)]
mod tests;
