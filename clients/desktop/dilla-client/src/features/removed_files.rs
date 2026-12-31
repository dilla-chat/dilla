//! What becomes of the files a moderator removed, on the way to the person (protocol/10 § Removing files of a message): none
//! is loaded while the feed that names them is unread, and the copies this session fetched go with them.
//! [`crate::sync::file_removals`] reads the feed.

use std::sync::{Arc, Weak};

use crate::client::Inner;
use crate::state::ChannelId;
use crate::sync::GroupRow;
use crate::sync::api::{ApiError, with_core};

use super::attachments::{AttachmentError, BlobCache, BlobRoutes};

/// A file of a stored message that is about to be loaded.
#[derive(Clone)]
struct Wanted {
    inner: Arc<Inner>,
    row: GroupRow,
    seq: u64,
    index: u32,
}

impl Wanted {
    /// Whether the file may be shown now: once its channel's feed was read, and if no entry removes it. The answer is
    /// good for what is at hand; what was fetched meanwhile asks again.
    async fn check(&self) -> Result<(), String> {
        let engine = self.inner.engine();
        engine.files().until_open(&self.row).await?;
        let (group, seq, index) = (self.row.group_id, self.seq, self.index);
        with_core(engine.core(), move |c| {
            c.attachment_get(&group, seq, index)
                .map(zeroize::Zeroizing::new)
        })
        .await
        .map(drop)
        .map_err(|e| e.code.to_owned())
    }
}

/// Waits until attachment `index` of the message at `seq` in `row`'s group may be loaded, and answers `routes` for it:
/// what they fetch is handed on only if the file was not removed, nor its feed closed, while it was on its way.
pub(super) async fn guarded(
    inner: &Arc<Inner>,
    routes: Arc<dyn BlobRoutes>,
    row: &GroupRow,
    seq: u64,
    index: u32,
) -> Result<Arc<dyn BlobRoutes>, AttachmentError> {
    let wanted = Wanted {
        inner: inner.clone(),
        row: row.clone(),
        seq,
        index,
    };
    wanted.check().await.map_err(AttachmentError::Other)?;
    Ok(Arc::new(Guarded { routes, wanted }))
}

struct Guarded {
    routes: Arc<dyn BlobRoutes>,
    wanted: Wanted,
}

#[async_trait::async_trait]
impl BlobRoutes for Guarded {
    async fn put(
        &self,
        channel: ChannelId,
        blob: [u8; 32],
        stored: Vec<u8>,
    ) -> Result<(), ApiError> {
        self.routes.put(channel, blob, stored).await
    }
    async fn get(
        &self,
        channel: ChannelId,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let stored = self.get_shared(channel, blob, cap).await?;
        Ok(stored.map(|s| s.as_ref().clone()))
    }
    async fn get_shared(
        &self,
        channel: ChannelId,
        blob: [u8; 32],
        cap: u64,
    ) -> Result<Option<Arc<Vec<u8>>>, ApiError> {
        let stored = self.routes.get_shared(channel, blob, cap).await?;
        if let Err(code) = self.wanted.check().await {
            // The cache may have kept it after it was asked to let the copies of this file go.
            sweep(&self.wanted.inner, &self.wanted.row).await;
            return Err(ApiError::local(0, &code, ""));
        }
        Ok(stored)
    }
    async fn delete(&self, channel: ChannelId, blob: [u8; 32]) -> Result<(), ApiError> {
        self.routes.delete(channel, blob).await
    }
    async fn confirm(&self, channel: ChannelId, blob: [u8; 32]) -> Result<(), ApiError> {
        self.routes.confirm(channel, blob).await
    }
}

/// Rows of `group` changed, or its feed was read: the fetched copies of its removed files go. An entry can come before
/// the message it names, so a message that arrives asks, too.
pub(crate) fn on_group_changed(inner: &Arc<Inner>, group: [u8; 16]) {
    if inner.blobs().is_empty() {
        return;
    }
    let weak: Weak<Inner> = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        if let Some(inner) = weak.upgrade() {
            let groups = inner.engine().groups().await;
            if let Some(row) = groups.iter().find(|r| r.group_id == group && r.kind == 0) {
                sweep(&inner, row).await;
            }
        }
        Ok(())
    }));
}

async fn sweep(inner: &Inner, row: &GroupRow) {
    let (blobs, channel, group): (&Arc<BlobCache>, _, _) =
        (inner.blobs(), ChannelId(row.target_id), row.group_id);
    let held = blobs.held_of(channel);
    if held.is_empty() {
        return;
    }
    let gone = with_core(inner.engine().core(), move |c| {
        c.removed_copies(&group, &held)
    });
    match gone.await {
        Ok(gone) => gone.iter().for_each(|b| blobs.forget((channel, *b))),
        // They stay sealed and in memory, and the core still refuses to open them.
        Err(e) => log::warn!(
            "files: the copies of removed files were not looked up: {}",
            e.code
        ),
    }
}

/// Test-only (feature `testing`).
#[cfg(feature = "testing")]
impl crate::client::Client {
    /// How many stored objects this session holds.
    pub fn kept_files(&self) -> usize {
        self.inner().blobs().kept()
    }

    /// Fetches `blob`, attachment `index` of the message at `seq`, through `routes` as an open does. Answers whether it
    /// was there, or the code of the refusal.
    pub async fn fetch_guarded(
        &self,
        routes: Arc<dyn BlobRoutes>,
        (channel, seq, index): (ChannelId, u64, u32),
        blob: [u8; 32],
    ) -> Result<bool, String> {
        let groups = self.inner().engine().groups().await;
        let row = groups
            .iter()
            .find(|r| r.kind == 0 && r.target_id == channel.0);
        let row = row.ok_or("no group")?;
        let code = |e: AttachmentError| match e {
            AttachmentError::Other(code) => code,
            e => e.to_string(),
        };
        let routes = guarded(self.inner(), routes, row, seq, index).await;
        let answer = routes.map_err(code)?.get(channel, blob, 1 << 20).await;
        answer.map(|b| b.is_some()).map_err(|e| e.code.to_string())
    }
}
