//! Call signalling (Task 11, the minimum `dilla-media` needs): joining a call's MLS group and getting
//! the LiveKit token, the media keys of each epoch, leaving, rotating and declining a ring. A port
//! of `packages/client-core/src/calls/join.ts` and the parts of `controller.ts` and `ring.ts` a call
//! needs, over two seams so the sync engine (Task 9) can wire them to its own `ClientCore` and
//! transport later (Task 12):
//!
//! - [`CallCore`]: the `ClientCore` methods a call uses (implemented for `ClientCore` itself);
//! - [`CallRoutes`]: the instance routes a call uses, typed (implemented over any [`Http`] by
//!   [`HttpRoutes`]).
//!
//! The core is held behind a `Mutex` and locked per call, never across an await. Nothing is posted
//! for a tree the core's call gate refuses, and the join commit is posted only after
//! `call_join_check` passes (RV-1). The media key of an epoch leaves the core only through
//! `call_media_epoch`, which applies the gate first.

pub mod controller;
pub mod join;
pub mod session;
pub mod wire;

#[cfg(test)]
mod tests;

use dilla_core::client::{ClientCore, ClientError};
use zeroize::Zeroizing;

use crate::seams::{Http, HttpError};
pub use crate::sync::CatchUpEnd;
use crate::sync::requests::SocketHttp;

pub use controller::{
    Left, RotateError, decline_ring, leave_call, leave_call_caught_up, media_epoch, rotate_call,
};
pub use join::{
    FROZEN_RETRY, JoinHooks, JoinRefused, JoinTarget, Joined, REJOIN_STEP, REJOIN_WAIT, join_call,
};
pub use session::{CallJoin, CallTarget, Calls, NoHttp, SocketCallRoutes};
pub use wire::{CallParticipant, CallStarted, ChannelCall, GroupSummary, HandshakePage};

/// Where a call of this device stands, as the join reports it ([`JoinHooks::phase`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum CallPhase {
    /// No call, or a join that ended without one.
    #[default]
    Idle,
    /// The join is reading the call, registering or joining its group, or starting the call.
    Joining,
    /// A rejoin the instance refused with 409 `E_REMOVE_PENDING`: this device's earlier leaf is
    /// still being removed, and the join waits (at most [`join::REJOIN_WAIT`]) until another member
    /// commits that Remove or the call ends, then joins (join.ts `rejoining`).
    WaitingForRemove,
    /// Joined: the call group's member, with the join epoch's keys and the LiveKit token.
    In,
}

/// The core, locked for one call. A poisoned lock (a panic inside the core) is a refusal: the core's
/// state may be half-written, so nothing more is derived from it or posted for it.
pub(crate) fn lock<C>(
    core: &std::sync::Mutex<C>,
) -> Result<std::sync::MutexGuard<'_, C>, CoreRefusal> {
    core.lock().map_err(|_| CoreRefusal {
        code: "E_CORE_POISONED".into(),
        detail: "a panic inside the core".into(),
    })
}

/// Tests (feature `testing`): the call gate of one device refuses every media epoch with a chosen code, as the core does
/// for a changed identity (`E_UMK_CHANGED`, a pause) or an unlisted device (`E_DEVICE_UNLISTED`, a leave), until lifted.
/// Never in a shipping build.
#[cfg(feature = "testing")]
pub mod faults {
    use std::collections::HashMap;
    use std::sync::Mutex;

    static REFUSALS: Mutex<Option<HashMap<[u8; 16], String>>> = Mutex::new(None);

    /// From now on the gate of `device` refuses every media epoch with `code` (`None`: it judges as the core does again).
    pub fn refuse_media_epochs(device: [u8; 16], code: Option<&str>) {
        let mut r = REFUSALS.lock().unwrap_or_else(|p| p.into_inner());
        let map = r.get_or_insert_with(HashMap::new);
        match code {
            Some(code) => {
                map.insert(device, code.to_owned());
            }
            None => {
                map.remove(&device);
            }
        }
    }

    static GONE: Mutex<Vec<[u8; 16]>> = Mutex::new(Vec::new());

    /// From now on `device` reads its own leaf as gone from its call group (another member committed its Remove), and
    /// every media epoch as refused (the gate no longer finds the leaf), until `false`.
    pub fn remove_own_leaf(device: [u8; 16], gone: bool) {
        let mut g = GONE.lock().unwrap_or_else(|p| p.into_inner());
        g.retain(|d| *d != device);
        if gone {
            g.push(device);
        }
        drop(g);
        refuse_media_epochs(device, gone.then_some("E_LEAF_GONE"));
    }

    pub(crate) fn leaf_gone_for(device: [u8; 16]) -> bool {
        GONE.lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&device)
    }

    pub(crate) fn refusal_for(device: [u8; 16]) -> Option<String> {
        let r = REFUSALS.lock().unwrap_or_else(|p| p.into_inner());
        r.as_ref().and_then(|m| m.get(&device).cloned())
    }
}

/// A `ClientCore` failure, by its code.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{code}: {detail}")]
pub struct CoreRefusal {
    pub code: String,
    pub detail: String,
}

impl From<ClientError> for CoreRefusal {
    fn from(e: ClientError) -> Self {
        Self {
            code: e.code.to_owned(),
            detail: e.detail,
        }
    }
}

/// A refused or failed route: the status and, when the transport carries it, the instance's
/// `E_*` code.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("route failed with status {status:?} ({code:?}): {detail}")]
pub struct RouteError {
    /// `None` for a transport or decode failure.
    pub status: Option<u16>,
    pub code: Option<String>,
    pub detail: String,
    /// The instance's `retry_after_ms` hint (a 425 `E_COMMIT_REQUIRED`'s commit deadline, a 429's
    /// wait), when the refusal carries one.
    pub retry_after_ms: Option<u64>,
    /// The refusal's rule, when it names one (`E_COMMIT_INVALID`'s `"epoch"`: built for an epoch the group has left).
    pub rule: Option<String>,
}

impl RouteError {
    pub fn is(&self, status: u16, code: &str) -> bool {
        self.status == Some(status) && self.code.as_deref() == Some(code)
    }

    pub(crate) fn decode(detail: impl Into<String>) -> Self {
        Self {
            status: None,
            code: Some("E_CBOR_SHAPE".into()),
            detail: detail.into(),
            retry_after_ms: None,
            rule: None,
        }
    }
}

impl From<HttpError> for RouteError {
    fn from(e: HttpError) -> Self {
        match e {
            HttpError::Status {
                status,
                code,
                retry_after_ms,
                rule,
                ..
            } => Self {
                status: Some(status),
                detail: format!("status {status}"),
                code,
                retry_after_ms,
                rule,
            },
            HttpError::Transport(t) => Self {
                status: None,
                code: None,
                detail: t,
                retry_after_ms: None,
                rule: None,
            },
            HttpError::Decode(d) => Self {
                status: None,
                code: Some("E_CBOR_SHAPE".into()),
                detail: d,
                retry_after_ms: None,
                rule: None,
            },
            HttpError::Unanswered { code, detail } => Self {
                status: None,
                code: Some(code),
                detail,
                retry_after_ms: None,
                rule: None,
            },
        }
    }
}

/// One epoch's media keys: `ClientCore::call_media_epoch` decoded. The key is zeroized on drop.
pub struct MediaEpoch {
    pub epoch: u64,
    pub base_key: Zeroizing<[u8; 16]>,
    pub own_leaf: u16,
    /// `(leaf, device_id, user_id)` of every member.
    pub roster: Vec<(u16, [u8; 16], [u8; 16])>,
    /// The epoch's safety code (6 groups of 5 digits).
    pub code: String,
}

impl std::fmt::Debug for MediaEpoch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaEpoch")
            .field("epoch", &self.epoch)
            .field("own_leaf", &self.own_leaf)
            .field("roster", &self.roster.len())
            .finish_non_exhaustive()
    }
}

/// The `ClientCore` methods a call uses (the TS `CorePort` subset). Bodies are the core's CBOR.
pub trait CallCore {
    fn call_group_create(
        &mut self,
        id: &[u8; 16],
        community: Option<&[u8; 16]>,
        channel: &[u8; 16],
        policy: u64,
        external_sender_pub: &[u8; 32],
    ) -> Result<Vec<u8>, CoreRefusal>;
    fn call_group_join_external(
        &mut self,
        id: &[u8; 16],
        community: Option<&[u8; 16]>,
        channel: &[u8; 16],
        policy: u64,
        info: &[u8],
        tree: &[u8],
    ) -> Result<Vec<u8>, CoreRefusal>;
    fn call_join_check(&self, id: &[u8; 16]) -> Result<(), CoreRefusal>;
    /// The answer holds the epoch's base key: it is zeroized when dropped.
    fn call_media_epoch(&self, id: &[u8; 16]) -> Result<Zeroizing<Vec<u8>>, CoreRefusal>;
    fn call_leave_proposal(&mut self, id: &[u8; 16]) -> Result<Vec<u8>, CoreRefusal>;
    fn call_rotate(&mut self, id: &[u8; 16]) -> Result<Vec<u8>, CoreRefusal>;
    fn call_group_forget(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal>;
    fn group_registered(&mut self, id: &[u8; 16], next_seq: u64) -> Result<(), CoreRefusal>;
    fn group_joined(&mut self, id: &[u8; 16], seq: u64) -> Result<(), CoreRefusal>;
    fn group_discard(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal>;
    fn commit_confirm(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal>;
    fn commit_abort(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal>;
    /// Every group row (`ClientCore::groups`, decoded).
    fn groups(&self) -> Result<Vec<GroupSummary>, CoreRefusal>;
}

impl CallCore for ClientCore {
    fn call_group_create(
        &mut self,
        id: &[u8; 16],
        community: Option<&[u8; 16]>,
        channel: &[u8; 16],
        policy: u64,
        external_sender_pub: &[u8; 32],
    ) -> Result<Vec<u8>, CoreRefusal> {
        Ok(ClientCore::call_group_create(
            self,
            id,
            community,
            channel,
            policy,
            external_sender_pub,
        )?)
    }
    fn call_group_join_external(
        &mut self,
        id: &[u8; 16],
        community: Option<&[u8; 16]>,
        channel: &[u8; 16],
        policy: u64,
        info: &[u8],
        tree: &[u8],
    ) -> Result<Vec<u8>, CoreRefusal> {
        Ok(ClientCore::call_group_join_external(
            self, id, community, channel, policy, info, tree,
        )?)
    }
    fn call_join_check(&self, id: &[u8; 16]) -> Result<(), CoreRefusal> {
        Ok(ClientCore::call_join_check(self, id)?)
    }
    fn call_media_epoch(&self, id: &[u8; 16]) -> Result<Zeroizing<Vec<u8>>, CoreRefusal> {
        // Moved, not copied: the core sizes the buffer up front, so this is its only copy.
        Ok(Zeroizing::new(ClientCore::call_media_epoch(self, id)?))
    }
    fn call_leave_proposal(&mut self, id: &[u8; 16]) -> Result<Vec<u8>, CoreRefusal> {
        Ok(ClientCore::call_leave_proposal(self, id)?)
    }
    fn call_rotate(&mut self, id: &[u8; 16]) -> Result<Vec<u8>, CoreRefusal> {
        Ok(ClientCore::call_rotate(self, id)?)
    }
    fn call_group_forget(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal> {
        Ok(ClientCore::call_group_forget(self, id)?)
    }
    fn group_registered(&mut self, id: &[u8; 16], next_seq: u64) -> Result<(), CoreRefusal> {
        Ok(ClientCore::group_registered(self, id, next_seq)?)
    }
    fn group_joined(&mut self, id: &[u8; 16], seq: u64) -> Result<(), CoreRefusal> {
        Ok(ClientCore::group_joined(self, id, seq)?)
    }
    fn group_discard(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal> {
        Ok(ClientCore::group_discard(self, id)?)
    }
    fn commit_confirm(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal> {
        ClientCore::commit_confirm(self, id)?;
        Ok(())
    }
    fn commit_abort(&mut self, id: &[u8; 16]) -> Result<(), CoreRefusal> {
        Ok(ClientCore::commit_abort(self, id)?)
    }
    fn groups(&self) -> Result<Vec<GroupSummary>, CoreRefusal> {
        wire::decode_groups(&ClientCore::groups(self)?).map_err(|e| CoreRefusal {
            code: "E_CBOR_SHAPE".into(),
            detail: e,
        })
    }
}

/// The instance routes a call uses, typed (packages/client-core/src/http/routes.ts).
#[async_trait::async_trait]
pub trait CallRoutes: Send + Sync {
    /// L-HTTP-100 `GET /v1/channels/{id}/call`.
    async fn get_channel_call(&self, channel: &[u8; 16]) -> Result<ChannelCall, RouteError>;
    /// `POST /v1/groups`: the group's `next_seq`.
    async fn post_group(&self, body: Vec<u8>) -> Result<u64, RouteError>;
    async fn get_group_info(&self, group: &[u8; 16]) -> Result<Vec<u8>, RouteError>;
    async fn get_group_tree(&self, group: &[u8; 16]) -> Result<Vec<u8>, RouteError>;
    /// `POST /v1/groups/{id}/resync`: the commit's `seq`.
    async fn post_resync(&self, group: &[u8; 16], body: Vec<u8>) -> Result<u64, RouteError>;
    /// `POST /v1/groups/{id}/commit`: the commit's `seq`. `idem` is the write's idempotency key: the
    /// same commit written again after a lost answer carries the same key, so the instance's replay
    /// record answers with the first write's outcome.
    async fn post_commit(
        &self,
        group: &[u8; 16],
        body: Vec<u8>,
        idem: [u8; 16],
    ) -> Result<u64, RouteError>;
    /// `POST /v1/groups/{id}/proposal`: the proposal's `seq`.
    async fn post_proposal(&self, group: &[u8; 16], body: Vec<u8>) -> Result<u64, RouteError>;
    /// `GET /v1/groups/{id}/handshakes?from=&limit=`: one page of handshake rows, decoded as a
    /// rotation's reconciliation reads it.
    async fn get_handshakes(
        &self,
        group: &[u8; 16],
        from: u64,
        limit: u64,
    ) -> Result<wire::HandshakePage, RouteError>;
    /// L-HTTP-102 `POST /v1/channels/{id}/calls`.
    async fn start_call(&self, channel: &[u8; 16], vdec: &str) -> Result<CallStarted, RouteError>;
    /// `DELETE /v1/calls/{id}?if_alone=1`: true when the call ended, false when others are in it.
    async fn end_call_if_alone(&self, call: &[u8; 16]) -> Result<bool, RouteError>;
    /// L-HTTP-104 `POST /v1/calls/{id}/decline` with the ring's `expires_ts`.
    async fn decline_call(&self, call: &[u8; 16], ring_ts: u64) -> Result<(), RouteError>;
}

/// The sync engine's catch-up of one group, as a rotation's reconciliation uses it
/// ([`controller::rotate_call`]).
#[async_trait::async_trait]
pub trait CallCatchUp: Send + Sync {
    /// Reads the group from this device's cursor to the instance's end and applies it (the sync
    /// engine's catch-up): a pending commit of this device is adopted as its own when it arrives
    /// (confirmed), and another member's commit of that epoch clears it. Answers how it ended: read
    /// to the end, refused because this device holds no leaf of the group, or otherwise.
    async fn catch_up(&self, group: &[u8; 16]) -> CatchUpEnd;
    /// Asks for a catch-up the caller does not wait for. The engine tries it again until it succeeds.
    fn catch_up_later(&self, group: &[u8; 16]);
}

/// [`CallRoutes`] over the client's gateway socket ([`SocketHttp`]: every call route is a socket
/// route) and its typed route table.
pub struct HttpRoutes<H>(pub H);

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[async_trait::async_trait]
impl<H: Http> CallRoutes for HttpRoutes<SocketHttp<H>> {
    async fn get_channel_call(&self, channel: &[u8; 16]) -> Result<ChannelCall, RouteError> {
        use crate::http::routes::{GetChannelCall, NoBody};
        let raw = self
            .0
            .call::<GetChannelCall>(&[&hex(channel)], NoBody)
            .await?;
        wire::decode_channel_call(&raw.0)
    }
    async fn post_group(&self, body: Vec<u8>) -> Result<u64, RouteError> {
        use crate::http::routes::{PostGroup, Raw};
        let raw = self.0.call::<PostGroup>(&[], Raw(body)).await?;
        wire::decode_seq(&raw.0, 1)
    }
    async fn get_group_info(&self, group: &[u8; 16]) -> Result<Vec<u8>, RouteError> {
        use crate::http::routes::{GetGroupInfo, NoBody};
        Ok(self.0.call::<GetGroupInfo>(&[&hex(group)], NoBody).await?.0)
    }
    async fn get_group_tree(&self, group: &[u8; 16]) -> Result<Vec<u8>, RouteError> {
        use crate::http::routes::{GetGroupTree, NoBody};
        Ok(self.0.call::<GetGroupTree>(&[&hex(group)], NoBody).await?.0)
    }
    async fn post_resync(&self, group: &[u8; 16], body: Vec<u8>) -> Result<u64, RouteError> {
        use crate::http::routes::{PostResync, Raw};
        let raw = self.0.call::<PostResync>(&[&hex(group)], Raw(body)).await?;
        wire::decode_seq(&raw.0, 0)
    }
    async fn post_commit(
        &self,
        group: &[u8; 16],
        body: Vec<u8>,
        idem: [u8; 16],
    ) -> Result<u64, RouteError> {
        use crate::http::routes::{PostCommit, Raw};
        let raw = self
            .0
            .call_with_idem::<PostCommit>(&[&hex(group)], Raw(body), Some(idem))
            .await?;
        wire::decode_seq(&raw.0, 0)
    }
    async fn get_handshakes(
        &self,
        group: &[u8; 16],
        from: u64,
        limit: u64,
    ) -> Result<wire::HandshakePage, RouteError> {
        use crate::http::routes::{GetHandshakes, NoBody};
        let raw = self
            .0
            .call::<GetHandshakes>(
                &[&hex(group), &from.to_string(), &limit.to_string()],
                NoBody,
            )
            .await?;
        wire::decode_handshake_page(&raw.0)
    }
    async fn post_proposal(&self, group: &[u8; 16], body: Vec<u8>) -> Result<u64, RouteError> {
        use crate::http::routes::{PostProposal, Raw};
        let raw = self
            .0
            .call::<PostProposal>(&[&hex(group)], Raw(body))
            .await?;
        wire::decode_seq(&raw.0, 0)
    }
    async fn start_call(&self, channel: &[u8; 16], vdec: &str) -> Result<CallStarted, RouteError> {
        use crate::http::routes::{Raw, StartCall};
        let reply = self
            .0
            .call::<StartCall>(&[&hex(channel)], Raw(wire::start_call_body(vdec)))
            .await?;
        wire::decode_call_started(reply.status, &reply.body)
    }
    async fn end_call_if_alone(&self, call: &[u8; 16]) -> Result<bool, RouteError> {
        use crate::http::routes::{EndCallIfAlone, NoBody};
        match self.0.call::<EndCallIfAlone>(&[&hex(call)], NoBody).await {
            Ok(()) => Ok(true),
            // routes.ts `endCallIfAlone`: others are in the call.
            Err(e) if e.is(409, "E_CALL_NOT_ALONE") => Ok(false),
            Err(e) => Err(e.into()),
        }
    }
    async fn decline_call(&self, call: &[u8; 16], ring_ts: u64) -> Result<(), RouteError> {
        use crate::http::routes::{DeclineCall, Raw};
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(1).uint(ring_ts);
        Ok(self
            .0
            .call::<DeclineCall>(&[&hex(call)], Raw(e.into_vec()))
            .await?)
    }
}
