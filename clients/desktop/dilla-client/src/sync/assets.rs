//! Wire 8: the engine's half of a community's assets group (kind 4, spec § 1): finding it (`GET …/assets-group`),
//! creating it when the community has none (`POST /v1/groups`, the race's loser joining the winner), joining it by
//! Welcome or by external commit (a member joining the community and a newly enrolled device get no Add from the
//! instance, so they join it themselves), and posting the uploads the core builds for it outside the outbox (asset
//! messages, class 5) and for a call group (sound plays and stops, classes 3 and 4).
//!
//! The soundboard area ([`crate::features::soundboard`]) drives it: on every ready, on op 54 and when a community
//! appears it calls [`Engine::ensure_assets_group`], then reads the reference list itself. Nothing here logs a
//! community, a group, an asset or a body: a failure is its status and code.

use std::sync::Arc;

use super::api::{ApiError, with_core};
use super::value::{Rows, arr, bin16, bytes};
use super::{Engine, ExpectedGroup, Gid, SyncError, key};
use crate::state::ListedServer;

/// How many times [`Engine::ensure_assets_group`] looks for this device's membership of a group the instance names.
const JOIN_TRIES: u32 = 6;
/// The first wait between those looks; each next one is longer by as much.
const JOIN_WAIT: std::time::Duration = std::time::Duration::from_millis(500);

/// An upload the core built: the group it goes to and the body of `POST …/message`.
pub type Upload = (Gid, Vec<u8>);

/// The uploads of an answer `[[group_id, upload_body], …]` (`assets_after_commit`, `assets_due`'s actions).
pub fn decode_uploads(raw: &[u8]) -> Result<Vec<Upload>, super::value::DecodeError> {
    Rows::of(raw)?.iter().map(upload_of).collect()
}

/// One `[group_id, upload_body]`.
pub fn upload_of(v: &super::Value) -> Result<Upload, super::value::DecodeError> {
    let a = arr(v, 2)?;
    Ok((bin16(&a[0])?, bytes(&a[1])?))
}

impl Engine {
    /// The community of the assets group `g`, when this engine knows `g` as one (read from the route, or a local row
    /// of kind 4).
    pub(crate) async fn assets_community_of(&self, g: Gid) -> Option<Gid> {
        if let Some(c) = self.st().assets_groups.get(&g) {
            return Some(*c);
        }
        self.row(g)
            .await
            .filter(|r| r.kind == 4)
            .map(|r| r.target_id)
    }

    /// Notes `g` as the assets group of `community`: its Welcome is judged as kind 4, its external join stages a kind-4
    /// commit.
    pub(crate) fn note_assets_group(&self, community: Gid, g: Gid) {
        let mut st = self.st();
        st.assets_groups.retain(|_, c| *c != community);
        st.assets_groups.insert(g, community);
    }

    /// The assets groups this engine expects, as the core's `assets_welcomes_apply` takes them: each names its
    /// community as both community and target.
    pub(crate) fn assets_expected(&self) -> Vec<ExpectedGroup> {
        let policy = self.instance.policy_version;
        self.st()
            .assets_groups
            .iter()
            .map(|(g, c)| ExpectedGroup {
                group_id: *g,
                community_id: Some(*c),
                channel_id: *c,
                policy_version: policy,
            })
            .collect()
    }

    /// Makes this device a member of `community`'s assets group and answers it: the group the instance names, held
    /// active already, joined by a waiting Welcome, or else joined by external commit (a new member of the community
    /// and a newly enrolled device get no Add from the instance); a community with none gets one created here, and a
    /// creation race lost to another device joins the winner (`409 E_GROUP_EXISTS`, spec § 1).
    /// Only for a server that this start has read itself ([`ListedServer`]): a kept list lets nobody join.
    pub async fn ensure_assets_group(
        self: &Arc<Self>,
        server: ListedServer,
    ) -> Result<Gid, SyncError> {
        let community = server.id().0;
        if self.stopped() {
            return Err(SyncError::Stopped);
        }
        match self.api.get_assets_group(&community).await? {
            None => self.create_assets_group(community).await,
            Some(g) => self.join_assets_group(community, g).await,
        }
    }

    /// A community with no assets group: one is created and registered from this device. Its catalog is empty, so it
    /// sends no snapshot (spec § 4); the instance adds every other eligible device.
    async fn create_assets_group(self: &Arc<Self>, community: Gid) -> Result<Gid, SyncError> {
        let mut g = [0u8; 16];
        getrandom::fill(&mut g).map_err(|_| SyncError::Api(ApiError::local(0, "E_RANDOM", "")))?;
        let this = Arc::clone(self);
        let external = self.instance.external_sender_pub;
        let policy = self.instance.policy_version;
        let registered = self
            .lanes
            .run(&key(&g), async move {
                let body = with_core(&this.core, move |c| {
                    c.group_create_assets(&g, &community, policy, &external)
                })
                .await?;
                let next = match this.api.post_group(body).await {
                    Ok(n) => n,
                    Err(e) => {
                        if this.state_of(g).await == Some(0) {
                            let _ = with_core(&this.core, move |c| c.group_discard(&g)).await;
                        }
                        return Err(SyncError::from(e));
                    }
                };
                with_core(&this.core, move |c| c.group_registered(&g, next)).await?;
                this.note_assets_group(community, g);
                this.clone().activate(g).await;
                Ok::<(), SyncError>(())
            })
            .await;
        match registered {
            Ok(()) => Ok(g),
            Err(e) if e.api().is_some_and(|a| a.is(409, "E_GROUP_EXISTS")) => {
                // Another device created it first: join theirs.
                match self.api.get_assets_group(&community).await? {
                    Some(winner) => self.join_assets_group(community, winner).await,
                    None => Err(e),
                }
            }
            Err(e) => Err(e),
        }
    }

    /// The group the instance names: held active, or joined by a waiting Welcome, or by external commit. A group just
    /// created has the instance's Adds of every eligible device pending (`409 E_COMMIT_REQUIRED` to an external commit)
    /// until its creator commits them: this device's Welcome is then on its way, so the join waits and looks again, up
    /// to [`JOIN_TRIES`] times.
    async fn join_assets_group(self: &Arc<Self>, community: Gid, g: Gid) -> Result<Gid, SyncError> {
        self.note_assets_group(community, g);
        let eg = ExpectedGroup {
            group_id: g,
            community_id: Some(community),
            channel_id: community,
            policy_version: self.instance.policy_version,
        };
        for attempt in 0..JOIN_TRIES {
            if self.stopped() {
                return Err(SyncError::Stopped);
            }
            if self.state_of(g).await == Some(2) {
                return Ok(g);
            }
            // A row needing a resync (state 3, a restore or a lost membership) is rejoined by the engine's resync, on the
            // group's lane, rather than waited on.
            if self.state_of(g).await == Some(3) {
                let this = Arc::clone(self);
                self.lanes
                    .run(&key(&g), async move { this.resync_group(g, true).await })
                    .await;
                if self.state_of(g).await == Some(2) {
                    return Ok(g);
                }
            }
            self.poll_welcomes().await;
            if self.state_of(g).await == Some(2) {
                return Ok(g);
            }
            let this = Arc::clone(self);
            let joined = self
                .lanes
                .run(&key(&g), async move {
                    match this.state_of(g).await {
                        Some(2) | Some(3) => return Ok(()),
                        Some(0) | Some(1) => {
                            let _ = with_core(&this.core, move |c| c.group_discard(&g)).await;
                        }
                        _ => {}
                    }
                    let (mut joins, mut staged) = (0u32, None);
                    this.clone()
                        .external_join(eg, &mut joins, &mut staged)
                        .await
                })
                .await;
            // The jobs the join queued (the activation's catch-up) are in line before this answers.
            self.lanes.run(&key(&g), async {}).await;
            match joined {
                Ok(()) if self.state_of(g).await == Some(2) => return Ok(g),
                Ok(()) => {}
                Err(SyncError::Stopped) => return Err(SyncError::Stopped),
                Err(e) => log::debug!("sync: an assets group's external join waits: {}", e.code()),
            }
            tokio::time::sleep(JOIN_WAIT * (attempt + 1)).await;
        }
        Err(SyncError::Api(ApiError::local(0, "E_SYNC_JOIN", "")))
    }

    /// Posts `uploads` in order, each on its group's lane (after the applies and commits queued before it); answers
    /// each `POST …/message` answer `[seq, franking_tag, recv_ts]` or its refusal.
    pub async fn post_uploads(
        self: &Arc<Self>,
        uploads: Vec<Upload>,
    ) -> Vec<Result<Vec<u8>, ApiError>> {
        let mut out = Vec::with_capacity(uploads.len());
        for upload in uploads {
            if let Some(answer) = self.post_upload_at_turn(upload, || true).await {
                out.push(answer);
            }
        }
        out
    }

    /// Posts one upload on its group's lane, as [`Self::post_uploads`] does, if `at_turn` still lets it when the lane
    /// gives it its turn (the moment it is handed to the transport); `None` when it did not, and nothing was sent.
    /// Dropped before its turn, nothing is sent either.
    pub(crate) async fn post_upload_at_turn(
        self: &Arc<Self>,
        (g, body): Upload,
        at_turn: impl FnOnce() -> bool + Send,
    ) -> Option<Result<Vec<u8>, ApiError>> {
        self.let_direct(g).await;
        let api = self.api.clone();
        let job = async move {
            if !at_turn() {
                return None;
            }
            Some(api.post_upload(&g, body).await)
        };
        self.lanes.run(&key(&g), job).await
    }

    /// The assets group `g` committed an Add from this device (`commit_now`, already on the group's lane): the one
    /// snapshot the committer owes the devices it added (spec § 4, `assets_after_commit`), posted here.
    /// While the lists are an earlier start's it waits for this start's own, off the lane.
    pub(crate) async fn after_assets_commit(self: &Arc<Self>, g: Gid) {
        if !self.api.socket().only_names() {
            return self.post_assets_snapshot(g).await;
        }
        let this = Arc::clone(self);
        self.spawn_watched(async move {
            this.api.socket().confirmed().await;
            let that = Arc::clone(&this);
            let job = async move { that.post_assets_snapshot(g).await };
            this.lanes.run(&key(&g), job).await;
        });
    }

    async fn post_assets_snapshot(&self, g: Gid) {
        let Ok(raw) = with_core(&self.core, move |c| c.assets_after_commit(&g)).await else {
            return;
        };
        let Ok(uploads) = decode_uploads(&raw) else {
            return;
        };
        for (group, body) in uploads {
            if let Err(e) = self.api.post_upload(&group, body).await {
                log::info!(
                    "sync: an assets snapshot was not posted: status {} code {}",
                    e.status,
                    e.code
                );
            }
        }
    }

    /// `E_PRUNED` on an assets group: its catalog is incomplete until the list is read again, and then a missing entry
    /// is requested (spec § 4).
    pub(crate) async fn assets_pruned(&self, g: Gid) {
        if let Some(community) = self.assets_community_of(g).await {
            let _ = with_core(&self.core, move |c| c.asset_mark_pruned(&community)).await;
        }
    }

    /// The Welcomes of a page for the assets groups this engine expects (`assets_welcomes_apply`): the outcome rows,
    /// `[[welcome_id, group_id, outcome, reason]]`, empty when it expects none.
    pub(crate) async fn apply_assets_welcomes(&self, raw: Vec<u8>) -> Vec<super::Value> {
        let expected = self.assets_expected();
        if expected.is_empty() {
            return Vec::new();
        }
        let expected = super::encode_expected(&expected);
        match with_core(&self.core, move |c| {
            c.assets_welcomes_apply(&raw, &expected)
        })
        .await
        {
            Ok(outcomes) => Rows::of(&outcomes)
                .map(|rows| rows.iter().cloned().collect())
                .unwrap_or_default(),
            Err(e) => {
                log::info!("sync: assets Welcomes were not applied: {}", e.code);
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::frames::Value;

    #[test]
    fn uploads_decode_in_order() {
        let raw = Value::Array(vec![
            Value::Array(vec![Value::Bytes(vec![1; 16]), Value::Bytes(vec![9, 9])]),
            Value::Array(vec![Value::Bytes(vec![2; 16]), Value::Bytes(vec![8])]),
        ])
        .encode();
        assert_eq!(
            decode_uploads(&raw).unwrap(),
            vec![([1; 16], vec![9, 9]), ([2; 16], vec![8])]
        );
        let bad = Value::Array(vec![Value::Array(vec![Value::Bytes(vec![1; 15])])]).encode();
        assert!(decode_uploads(&bad).is_err());
    }
}
