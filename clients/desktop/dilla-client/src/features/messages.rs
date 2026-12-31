//! Area **messages** (Task 9): edit, delete, pin and unpin, typing (sent and received) and the pins list.
//!
//! Ports: packages/client-core/src/worker/controller.ts (`fold`, `editMessage`, `deleteMessage`, `pin`, `typing`,
//! `incomingTypingFrame`, `loadPins`, `publishPins`), gateway.ts `sendTyping`.
//!
//! An edit, a delete and a pin are queued as their fold type aimed at the message (requirement 10): the timeline changes
//! only when the core folds them. Slow mode needs nothing here: the engine already holds a post back while the channel's
//! wait runs ([`crate::sync::Engine::send_request`]); the composer derives the countdown from the timeline.
//!
//! Receives op 49 `typing` from the gateway (`crate::sync::route`), through [`AreaFrames`].

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::oneshot;

use crate::client::{Client, ClientError, Inner};
use crate::gateway::frames::{Frame, Op, Value};
use crate::state::messages::{Typer, decode_pins};
use crate::state::{ChannelId, CommunityId, ConnectionStatus, MessageId, UserId};
use crate::sync::api::try_core;
use crate::sync::route::AreaFrames;

/// The relay window of a typing signal (controller.ts: the instance's now + 10 s).
const TYPING_WINDOW_MS: u64 = 10_000;
/// gateway.ts `sendTyping`: an "on" within this of the last one is not sent again.
const TYPING_THROTTLE_MS: u64 = 3_000;

/// The stored seq of `msg` in `channel`, from wherever its row is held (review HL m3: the web takes it from the row): the
/// channel's log, else a thread of the channel (its replies or its root).
fn stored_seq(s: &crate::state::AppState, channel: ChannelId, msg: MessageId) -> Option<u64> {
    let in_log = s
        .timelines
        .get(&channel)
        .and_then(|t| t.items.iter().find(|i| i.msg_id == Some(msg)));
    let in_thread = || {
        s.threads
            .threads
            .values()
            .filter(|t| t.channel == channel)
            .flat_map(|t| t.root.iter().chain(t.replies.iter()))
            .find(|i| i.msg_id == Some(msg))
    };
    in_log.or_else(in_thread).and_then(|i| i.seq)
}

/// Where a delete goes ([`delete_path`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeletePath {
    /// A type-2 fold, like any other.
    Fold,
    /// Through the instance (`DeleteGroupMessage`): the member is timed out, and the instance refuses their folds.
    Instance,
}

/// The delete path by this device's copy of the timeouts (`people.timeouts`), at `now_s` by the instance's clock: the
/// instance path only while `me`'s timeout in `community` has not lapsed.
pub(crate) fn delete_path(
    state: &crate::state::AppState,
    community: CommunityId,
    me: UserId,
    now_s: u64,
) -> DeletePath {
    match state
        .people
        .timeouts
        .get(&community)
        .and_then(|t| t.get(&me))
    {
        Some(&expires) if expires > now_s => DeletePath::Instance,
        _ => DeletePath::Fold,
    }
}

/// Deletes `msg` of `channel` (text group `g`) through the instance, by its stored seq, and applies the deletion here
/// once the instance took it: its `message.deleted` may never come (an app closed now and away past the resume window),
/// and the message's files are queued for deletion where it is applied. The frame then changes nothing.
async fn delete_through_instance(
    inner: &Arc<Inner>,
    s: &crate::state::AppState,
    channel: ChannelId,
    g: [u8; 16],
    msg: MessageId,
) -> Result<(), ClientError> {
    let seq = stored_seq(s, channel, msg).ok_or_else(|| ClientError::Sync("E_BAD_INPUT".into()))?;
    let (status, _) = inner
        .api()
        .socket_route::<crate::http::routes::DeleteGroupMessage>(
            &[&crate::state::hex(&g), &seq.to_string()],
            None,
        )
        .await
        .map_err(crate::features::profile::refusal)?;
    // A 404 may also be a group this device is out of: nothing to apply.
    if status == 204 {
        match try_core(inner.engine().core(), move |c| c.message_deleted(&g, seq)).await {
            Ok(Ok(_)) => {
                inner.reread(g);
                crate::features::purge::on_group_changed(inner);
            }
            Ok(Err(e)) => log::warn!("messages: a deletion was not applied: {}", e.code),
            Err(_) => log::warn!("messages: a deletion was not applied: core"),
        }
    }
    Ok(())
}

/// The engine's `fold_refused` hook for the messages area (polish 2 task 3): a delete fold `msg` aimed at `target` in
/// `group` that the instance refused with `E_FORBIDDEN` may come from a timed-out member whose copy of the timeout was
/// stale. The member's own timeout is read once (which refreshes the copy); while it lasts the message is deleted
/// through the instance and the failed fold leaves the outbox. Otherwise the row stays failed. It runs on the client
/// runtime, outside any dialog's wait.
pub(crate) fn on_delete_refused(
    inner: &Arc<Inner>,
    group: [u8; 16],
    msg: [u8; 16],
    kind: u8,
    target: Option<[u8; 16]>,
    code: &str,
) {
    let Some(target) = target else { return };
    if kind != DELETE || code != "E_FORBIDDEN" {
        return;
    }
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        let Some(inner) = weak.upgrade() else {
            return Ok(());
        };
        let rows = inner.engine().groups().await;
        let Some(row) = rows.iter().find(|r| r.group_id == group && r.kind == 0) else {
            return Ok(());
        };
        let channel = ChannelId(row.target_id);
        let s = inner.snapshot();
        let (Some(community), Some(me)) = (
            s.channel(channel).map(|c| c.community_id),
            s.account.user_id,
        ) else {
            return Ok(());
        };
        let timed_out = crate::features::moderation::Moderation::of(&inner)
            .timeout_of(community, me)
            .await
            .map_err(crate::features::profile::refusal)?
            .is_some();
        if !timed_out {
            return Ok(());
        }
        // A repair the instance refuses leaves the row failed, as before: the person can retry or discard it.
        delete_through_instance(&inner, &s, channel, group, MessageId(target)).await?;
        inner.engine().discard_send(msg).await?;
        Ok(())
    }));
}

/// The messages area's handle for messages: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Messages {
    inner: Arc<Inner>,
}

impl Messages {
    pub(crate) fn of(inner: &Arc<Inner>) -> Self {
        Self {
            inner: inner.clone(),
        }
    }

    pub(super) fn inner(&self) -> &Arc<Inner> {
        &self.inner
    }
}

impl Client {
    /// The [`Messages`] handle.
    pub fn messages(&self) -> Messages {
        Messages::of(self.inner())
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// The pins reads of a client: the open dialogs, and each channel's dialog generation, raised when its dialog closes
/// ([`Messages::close_pins`]): a read asked before the close neither keeps the dialog as open nor publishes.
#[derive(Debug, Default)]
pub(crate) struct PinReads {
    /// The open dialogs' channels and their groups, once a read got as far as the group: read again when it changes, and
    /// on every release ([`stored_changed`]).
    open: HashMap<ChannelId, [u8; 16]>,
    closed: HashMap<ChannelId, u64>,
}

impl PinReads {
    /// `channel`'s dialog generation: how often its pins dialog closed.
    fn generation(&self, channel: ChannelId) -> u64 {
        self.closed.get(&channel).copied().unwrap_or(0)
    }
}

/// `channel`'s pins dialog generation now ([`PinReads`]).
fn pins_generation(inner: &Inner, channel: ChannelId) -> u64 {
    inner
        .pin_reads()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .generation(channel)
}

/// [`Messages::load_pins`]'s read, asked in dialog generation `asked`.
async fn read_pins(inner: Arc<Inner>, channel: ChannelId, asked: u64) -> Result<(), ClientError> {
    let g = Messages::group_of(&inner, channel).await?;
    pins_of(inner, channel, g, asked).await
}

/// The pins of `channel`'s opened group `g`, unless the group may not be shown now: then they are read again on a
/// release ([`stored_changed`]). Asked in dialog generation `asked`: once the dialog closed since, nothing is kept or
/// published.
async fn pins_of(
    inner: Arc<Inner>,
    channel: ChannelId,
    g: [u8; 16],
    asked: u64,
) -> Result<(), ClientError> {
    let reads = inner.pin_reads().clone();
    // Whether the dialog the read was asked for is still open.
    let still_open = || {
        let mut w = reads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if w.generation(channel) != asked {
            return false;
        }
        w.open.insert(channel, g);
        true
    };
    // A pin is a stored message: none of a group that may not be shown ([`Inner::stored_access`]). A held group's are
    // taken down (whatever the dialog does); one waiting for a ready's feed read keeps what it shows. Either is read
    // again on a release, while its dialog is open.
    let row = inner.engine().row(g).await;
    let access = row.as_ref().map(|row| inner.stored_access(row));
    if access != Some(crate::client::StoredAccess::Read) {
        still_open();
        if access != Some(crate::client::StoredAccess::Wait) {
            inner.publish(move |s| crate::client::take_down_stored(s, channel));
        }
        return Ok(());
    }
    if !still_open() {
        return Ok(());
    }
    // Counted after the dialog is known as open: a change is either in what is read, or asks for the next read.
    let changes = inner.stored_changes().clone();
    let seen = changes.of(&g);
    let raw = try_core(inner.engine().core(), move |c| c.pins(&g))
        .await
        .map_err(|e| ClientError::Runtime(e.to_string()))?
        .map_err(|e| ClientError::Sync(e.code.to_owned()))?;
    let items = decode_pins(&raw).map_err(|e| ClientError::Sync(e.to_string()))?;
    // Checked where the close's own removal is applied: a close raises the generation before it publishes, so pins
    // read for a closed dialog never land after (or instead of) that removal.
    inner.publish_checked(row.into_iter().collect(), move |s, readable| {
        let open = reads
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .generation(channel)
            == asked;
        if open && changes.of(&g) == seen && readable(&g) {
            s.messages.pins.insert(channel, items);
        }
    });
    Ok(())
}

/// Stored messages changed ([`crate::features::stored`]): the pins of an open dialog are read again, every check anew. A
/// release may have ended the wait of any of them, or overtaken its read.
pub(crate) fn stored_changed(inner: &Arc<Inner>, what: crate::features::stored::Change) {
    use crate::features::stored::Change;
    let open: Vec<(ChannelId, [u8; 16], u64)> = {
        let reads = inner.pin_reads().lock();
        let reads = reads.unwrap_or_else(std::sync::PoisonError::into_inner);
        let which = reads.open.iter().filter(|(_, held)| match what {
            Change::Group(g) => **held == g,
            Change::Released => true,
        });
        which.map(|(c, g)| (*c, *g, reads.generation(*c))).collect()
    };
    for (channel, g, asked) in open {
        drop(inner.spawn(pins_of(inner.clone(), channel, g, asked)));
    }
}

/// The fold types of envelope.rs.
const EDIT: u8 = 1;
const DELETE: u8 = 2;
const PIN: u8 = 5;
const UNPIN: u8 = 6;

impl Messages {
    /// The text group of `channel`, a server's channel or a direct message, opened (a no-op when it is). What a person does
    /// to a message goes here (edit, delete, pin, react, the pins list): the channel list holds the servers' only, so any
    /// other channel is asked of the DMs, as a DM's own sends are.
    pub(crate) async fn group_of(
        inner: &Arc<Inner>,
        channel: ChannelId,
    ) -> Result<[u8; 16], ClientError> {
        let kept = inner.engine().lists_kept();
        let Some(known) = inner.snapshot().channel(channel).cloned() else {
            return crate::features::dms::open_group(inner, channel).await;
        };
        if !known.is_text() {
            return Err(ClientError::UnknownChannel);
        }
        Ok(inner
            .engine()
            .open_channel(
                Some(known.community_id.0),
                channel.0,
                known.text_group_id.map(|g| g.0),
                kept,
            )
            .await?)
    }

    fn fold(
        &self,
        channel: ChannelId,
        msg: MessageId,
        kind: u8,
        body: String,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn_send(async move {
            let g = Self::group_of(&inner, channel).await?;
            inner
                .engine()
                .send_request(g, kind, Some(msg.0), body)
                .await?;
            Ok(())
        })
    }

    /// Replaces the text of the own message `msg`. A blank text is refused (controller.ts `editMessage`).
    pub fn edit(
        &self,
        channel: ChannelId,
        msg: MessageId,
        text: String,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        if text.trim().is_empty() {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err(ClientError::Sync("E_BAD_INPUT".into())));
            return rx;
        }
        self.fold(channel, msg, EDIT, text)
    }

    /// Deletes the own message `msg` (a type-2 fold), or through the instance while this device's copy says the member
    /// is timed out in the channel's community ([`delete_path`]). No timeout is read on the way: a stale copy is repaired
    /// when the instance refuses the fold ([`on_delete_refused`]).
    pub fn delete(
        &self,
        channel: ChannelId,
        msg: MessageId,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn_send(async move {
            let g = Self::group_of(&inner, channel).await?;
            // controller.ts `deleteMessage` (Task 28 item 13): a member timed out in the channel's community may still
            // remove their own message. The instance refuses every upload of theirs while the timeout lasts, a delete
            // fold included, so the message is deleted from the group through the instance instead.
            let s = inner.snapshot();
            if let (Some(community), Some(me)) = (
                s.channel(channel).map(|c| c.community_id),
                s.account.user_id,
            ) && delete_path(&s, community, me, inner.api().server_now_s())
                == DeletePath::Instance
            {
                return delete_through_instance(&inner, &s, channel, g, msg).await;
            }
            inner
                .engine()
                .send_request(g, DELETE, Some(msg.0), String::new())
                .await?;
            Ok(())
        })
    }

    /// How many seconds the instance's clock is ahead of this device's (negative: behind): messages carry the instance's
    /// time, so slow mode's countdown is reckoned by it.
    pub fn server_ahead_s(&self) -> i64 {
        self.inner.api().server_ahead_s()
    }

    /// Pins (`on`) or unpins `msg`.
    pub fn pin(
        &self,
        channel: ChannelId,
        msg: MessageId,
        on: bool,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        self.fold(channel, msg, if on { PIN } else { UNPIN }, String::new())
    }

    /// Sends the failed post `msg` again (controller.ts `retrySend`, MessageItem.tsx Retry): its row goes back to
    /// pending and the outbox drains. A message id no outbox holds as failed is refused by the core.
    pub fn retry(&self, msg: MessageId) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            inner.engine().retry_send(msg.0).await?;
            Ok(())
        })
    }

    /// Drops the queued or failed post `msg` from the outbox (controller.ts `discardSend`, MessageItem.tsx Discard):
    /// its row leaves the log and the references of its uploaded files are deleted (a failed delete is left to the
    /// instance's pending_ttl, as `onDiscarded` swallows it). A message id no outbox holds does nothing.
    pub fn discard(&self, msg: MessageId) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let Some((channel, blobs)) = inner.engine().discard_send(msg.0).await? else {
                return Ok(());
            };
            let channel = ChannelId(channel);
            for blob in blobs {
                let _ = inner
                    .api()
                    .http_route::<crate::http::routes::DeleteBlob>(
                        &[&channel.hex(), &crate::state::hex(&blob)],
                        crate::http::routes::NoBody,
                        true,
                    )
                    .await;
            }
            Ok(())
        })
    }

    /// Reads the channel's pins into [`crate::state::messages::MessagesState::pins`]. The caller asks: when the pins
    /// dialog opens and after it unpins. Until [`Messages::close_pins`] they are read again whenever the group's stored
    /// messages change, and once the removal gate releases a group ([`stored_changed`]).
    pub fn load_pins(&self, channel: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        // The generation is taken now, not when the read starts: a close before it starts still stops it.
        let asked = pins_generation(&inner, channel);
        self.inner.spawn(read_pins(inner, channel, asked))
    }

    /// The pins dialog of `channel` closed: a read waiting for a gate release is forgotten, a read in flight neither
    /// waits nor publishes (its dialog generation is past, [`PinReads`]), and the published pins go, so a later release
    /// reads nothing for a dialog nobody looks at and a reopen never shows stale pins.
    pub fn close_pins(&self, channel: ChannelId) {
        {
            let mut reads = self
                .inner
                .pin_reads()
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reads.open.remove(&channel);
            let next = reads.generation(channel).wrapping_add(1);
            reads.closed.insert(channel, next);
        }
        self.inner.publish(move |s| {
            s.messages.pins.remove(&channel);
        });
    }

    /// Tells the channel the person starts (`on`) or stops typing (`gateway.sendTyping`, controller.ts `typing`): an
    /// "on" is sent at most every 3 s, an "off" only after an "on"; nothing is sent while offline.
    pub fn typing(&self, channel: ChannelId, on: bool) {
        let snapshot = self.inner.snapshot();
        let sent = snapshot.messages.typing_sent.get(&channel).copied();
        if !on && sent.is_none() {
            return;
        }
        // A server is told of nobody typing on the word of a kept list.
        let kept = !snapshot.communities_loaded && snapshot.channel(channel).is_some();
        if snapshot.connection.status != ConnectionStatus::Online || kept {
            return;
        }
        let now = now_ms();
        if on && sent.is_some_and(|t| now.saturating_sub(t) < TYPING_THROTTLE_MS) {
            return;
        }
        let frame = Frame {
            op: Op::TYPING_SET,
            n: 0,
            group_id: None,
            payload: vec![Value::Bytes(channel.0.to_vec()), Value::Uint(u64::from(on))],
        };
        let Ok(bytes) = crate::gateway::frames::encode(&frame) else {
            return;
        };
        if !self.inner.engine().send_gateway_frame(bytes) {
            return;
        }
        self.inner.publish(move |s| {
            if on {
                s.messages.typing_sent.insert(channel, now);
            } else {
                s.messages.typing_sent.remove(&channel);
            }
        });
    }
}

/// The name a typing row shows: the member's display name, else the username (controller.ts `nameOf`). A DM is in no
/// server's channel list: its people are named as the DM list names them.
fn name_of(state: &crate::state::AppState, channel: ChannelId, user: UserId) -> String {
    let Some(listed) = state.channel(channel) else {
        return crate::features::trust::name_of(state, user);
    };
    state
        .members
        .get(&listed.community_id)
        .and_then(|m| m.iter().find(|m| m.user_id == user))
        .map_or_else(
            // A person no member list names yet: the first eight digits of the id.
            || user.hex()[..8].to_owned(),
            |m| {
                if !m.display.is_empty() {
                    m.display.clone()
                } else if !m.username.is_empty() {
                    m.username.clone()
                } else {
                    user.hex()[..8].to_owned()
                }
            },
        )
}

impl AreaFrames for Messages {
    /// controller.ts `incomingTypingFrame`: `[channel, user, device, on, expires]`. The row lives on this machine's clock
    /// for the relay window, whatever the frame's own expiry says (this client keeps no estimate of the instance's
    /// clock), and a sweep removes it when it lapses.
    fn on_frame(inner: &Arc<Inner>, f: &Frame) {
        if f.op != Op::TYPING {
            return;
        }
        let (Some(channel), Some(user), Some(on)) = (
            f.payload.first().and_then(Value::as_bytes),
            f.payload.get(1).and_then(Value::as_bytes),
            f.payload.get(3).and_then(Value::as_uint),
        ) else {
            return;
        };
        let (Ok(channel), Ok(user)) = (<[u8; 16]>::try_from(channel), <[u8; 16]>::try_from(user))
        else {
            return;
        };
        let (channel, user) = (ChannelId(channel), UserId(user));
        let snap = inner.snapshot();
        // Never one's own signal; only a channel this device holds, and only while the link is up.
        if snap.account.user_id == Some(user)
            || !snap.timelines.contains_key(&channel)
            || snap.connection.status != ConnectionStatus::Online
        {
            return;
        }
        let expires = now_ms() + TYPING_WINDOW_MS;
        let name = name_of(&snap, channel, user);
        let sweeper = inner.clone();
        inner.publish(move |s| {
            let rows = s.messages.typing.entry(channel).or_default();
            rows.retain(|r| r.user != user && r.expires_at_ms > now_ms());
            if on == 1 {
                rows.push(Typer {
                    user,
                    name,
                    expires_at_ms: expires,
                });
                // One sweep per channel, however many frames arrive. Started with the row in the state, so it finds it
                // however late this change is applied.
                if s.messages.typing_sweeping.insert(channel) {
                    drop(sweeper.spawn(sweep_typing(sweeper.clone(), channel)));
                }
            }
        });
    }
}

/// Drops what lapsed of `channel`'s typing rows, sleeps to the nearest expiry and looks again, until no row is left. The
/// last look and the end of the sweep are one change: a row that comes after it starts a sweep of its own.
async fn sweep_typing(inner: Arc<Inner>, channel: ChannelId) -> Result<(), ClientError> {
    loop {
        let (tx, rx) = oneshot::channel();
        inner.publish(move |s| {
            let nearest = s.messages.typing.get_mut(&channel).and_then(|rows| {
                rows.retain(|r| r.expires_at_ms > now_ms());
                rows.iter().map(|r| r.expires_at_ms).min()
            });
            if nearest.is_none() {
                s.messages.typing_sweeping.remove(&channel);
            }
            let _ = tx.send(nearest);
        });
        let Some(nearest) = rx.await.map_err(|_| ClientError::Stopped)? else {
            return Ok(());
        };
        let wait = nearest.saturating_sub(now_ms()) + 50;
        tokio::time::sleep(Duration::from_millis(wait)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fold_type_is_the_envelope_s() {
        assert_eq!([EDIT, DELETE, PIN, UNPIN], [1, 2, 5, 6]);
    }

    /// Polish 2 task 3: the delete path comes from this device's copy of the member's timeout, read at the instance's
    /// now: only a timeout that has not lapsed sends the delete through the instance.
    #[test]
    fn the_local_copy_decides_the_delete_path() {
        let (c, me) = (crate::state::CommunityId([1; 16]), UserId([2; 16]));
        let mut s = crate::state::AppState::default();
        assert_eq!(delete_path(&s, c, me, 1_000), DeletePath::Fold, "no entry");
        s.people.timeouts.entry(c).or_default().insert(me, 1_001);
        assert_eq!(delete_path(&s, c, me, 1_000), DeletePath::Instance);
        assert_eq!(
            delete_path(&s, c, me, 1_001),
            DeletePath::Fold,
            "at its expiry"
        );
        assert_eq!(delete_path(&s, c, me, 2_000), DeletePath::Fold, "lapsed");
        assert_eq!(
            delete_path(&s, crate::state::CommunityId([9; 16]), me, 1_000),
            DeletePath::Fold,
            "another community"
        );
        assert_eq!(
            delete_path(&s, c, UserId([3; 16]), 1_000),
            DeletePath::Fold,
            "another member"
        );
    }

    /// A typing row goes at its expiry also when the model was busy as the signal came (its loop took the row a while
    /// later): with nobody left to clear it, it would stay until that person's next signal.
    #[tokio::test(start_paused = true)]
    async fn a_typing_row_that_landed_late_still_goes() {
        use crate::client::tests::{
            SEED_CHANNEL, offline_inner, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let channel = ChannelId(SEED_CHANNEL);
        let mut state = seeded_state();
        state.connection.status = ConnectionStatus::Online;
        state.timelines.insert(
            channel,
            crate::state::Timeline {
                channel_id: channel,
                group: crate::state::ChannelGroupState::Active,
                items: Vec::new(),
                has_earlier: false,
            },
        );
        let (inner, mut published, _dir) = offline_inner(store, state.clone());
        let frame = Frame {
            op: Op::TYPING,
            n: 0,
            group_id: None,
            payload: vec![
                Value::Bytes(channel.0.to_vec()),
                Value::Bytes(vec![7; 16]),
                Value::Bytes(vec![1; 16]),
                Value::Uint(1),
                Value::Uint(0),
            ],
        };
        Messages::on_frame(&inner, &frame);
        // The runtime's clock is paused: these waits take no time of the test's.
        tokio::time::sleep(Duration::from_secs(1)).await;
        published.apply(&mut state);
        let rows = &state.messages.typing[&channel];
        assert_eq!(rows.len(), 1, "shown, late");
        // The sweep reads its expiry, then the row lapses.
        tokio::time::sleep(Duration::from_secs(1)).await;
        published.apply(&mut state);
        let rows = state.messages.typing.get_mut(&channel).unwrap();
        assert_eq!(rows.len(), 1, "within its window");
        rows[0].expires_at_ms = 0;
        tokio::time::sleep(Duration::from_millis(2 * TYPING_WINDOW_MS)).await;
        published.apply(&mut state);
        assert_eq!(state.messages.typing[&channel], [], "gone at its expiry");
        assert!(state.messages.typing_sweeping.is_empty(), "the sweep ended");
    }

    /// Moderation Task 5 fix round 2, R2: a DM is in no server's channel list, and its typing line still names the person,
    /// as the DM list does: from any member list that has them, without the invisible characters.
    #[tokio::test]
    async fn the_typing_line_of_a_dm_names_the_person() {
        use crate::client::tests::{
            SEED_COMMUNITY, offline_inner, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let dm = ChannelId([0xD1; 16]);
        let person = |id: u8, username: &str, display: &str| crate::state::Member {
            user_id: UserId([id; 16]),
            username: username.into(),
            display: display.into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        let mut state = seeded_state();
        state.connection.status = ConnectionStatus::Online;
        state.members.insert(
            crate::state::CommunityId(SEED_COMMUNITY),
            vec![person(7, "mira", "Mi\u{200b}ra"), person(8, "ada", "")],
        );
        state.timelines.insert(
            dm,
            crate::state::Timeline {
                channel_id: dm,
                group: crate::state::ChannelGroupState::Active,
                items: Vec::new(),
                has_earlier: false,
            },
        );
        let (inner, mut published, _dir) = offline_inner(store, state.clone());
        for user in [7, 8, 9] {
            let payload = vec![
                Value::Bytes(dm.0.to_vec()),
                Value::Bytes(vec![user; 16]),
                Value::Bytes(vec![1; 16]),
                Value::Uint(1),
                Value::Uint(0),
            ];
            let frame = Frame {
                op: Op::TYPING,
                n: 0,
                group_id: None,
                payload,
            };
            Messages::on_frame(&inner, &frame);
        }
        published.apply(&mut state);
        let rows = &state.messages.typing[&dm];
        let names: Vec<_> = rows.iter().map(|r| r.name.as_str()).collect();
        // The last is in no list this device has read: the DM list names them the same way.
        assert_eq!(names, ["Mira", "ada", "09090909"]);
    }

    fn item(msg: u8, seq: u64) -> crate::state::TimelineItem {
        crate::state::TimelineItem {
            provenance: Default::default(),
            previews: Vec::new(),
            key: format!("s{seq}"),
            state: crate::state::TimelineItemState::Ok,
            reason: String::new(),
            sender_user: None,
            sender_device: None,
            own: true,
            bot: false,
            ts: 0,
            body: String::new(),
            msg_id: Some(MessageId([msg; 16])),
            seq: Some(seq),
            edited: false,
            reply: None,
            reactions: Vec::new(),
            pinned: false,
            attachments: Vec::new(),
            mention: false,
            actions: Vec::new(),
        }
    }

    /// Review HL m3: the timed-out delete takes the message's seq from wherever its row is held, as the web takes it
    /// from the row: the channel's log, or a thread's replies or root (the thread pane's Delete).
    #[test]
    fn a_timed_out_delete_finds_the_seq_of_a_thread_reply() {
        use crate::state::threads::ThreadData;
        let channel = ChannelId([1; 16]);
        let mut s = crate::state::AppState::default();
        s.timelines.insert(
            channel,
            crate::state::Timeline {
                channel_id: channel,
                group: crate::state::ChannelGroupState::Active,
                items: vec![item(1, 10)],
                has_earlier: false,
            },
        );
        s.threads.threads.insert(
            MessageId([1; 16]),
            ThreadData {
                channel,
                root: Some(item(1, 10)),
                replies: vec![item(2, 11)],
                has_earlier: false,
                count: 1,
            },
        );
        assert_eq!(stored_seq(&s, channel, MessageId([1; 16])), Some(10));
        assert_eq!(
            stored_seq(&s, channel, MessageId([2; 16])),
            Some(11),
            "a thread reply"
        );
        assert_eq!(stored_seq(&s, channel, MessageId([3; 16])), None);
        assert_eq!(
            stored_seq(&s, ChannelId([9; 16]), MessageId([2; 16])),
            None,
            "another channel's thread"
        );
    }

    /// A release may overtake a read that began before it, which then publishes nothing, and it may follow on a hold that
    /// took the pins down: an open dialog is read again on every release, not only one whose read had to wait.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_pins_of_an_open_dialog_are_read_again_on_a_release() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner(store, seeded_state());
        let channel = ChannelId(SEED_CHANNEL);
        pins_of(inner.clone(), channel, SEED_GROUP, 0)
            .await
            .unwrap();
        let mut state = seeded_state();
        published.apply(&mut state);
        assert!(state.messages.pins.remove(&channel).is_some(), "read once");
        stored_changed(&inner, crate::features::stored::Change::Released);
        let again = async {
            while !state.messages.pins.contains_key(&channel) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                published.apply(&mut state);
            }
        };
        let within = std::time::Duration::from_secs(20);
        let ended = tokio::time::timeout(within, again).await;
        ended.expect("the dialog loads for good");
    }

    /// Copilot round (PR #294): pins asked while the channel's group waits for the first feed read show nothing, and
    /// are read again when the gate releases (no second open needed).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pins_asked_while_waiting_are_read_on_release() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner_closed, open_removals, seeded_community_store,
            seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner_closed(store, seeded_state());
        let channel = ChannelId(SEED_CHANNEL);
        // The read after the channel's group is opened (opening waits on the instance, offline).
        pins_of(inner.clone(), channel, SEED_GROUP, 0)
            .await
            .unwrap();
        let mut state = seeded_state();
        published.apply(&mut state);
        assert!(
            !state.messages.pins.contains_key(&channel),
            "waiting: none read"
        );
        assert!(
            inner
                .pin_reads()
                .lock()
                .unwrap()
                .open
                .contains_key(&channel)
        );
        open_removals(&inner);
        stored_changed(&inner, crate::features::stored::Change::Released);
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                published.apply(&mut state);
                if state.messages.pins.contains_key(&channel) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the pins are read once the gate opened");
    }

    /// A closed pins dialog forgets its waiting read: a later release reads nothing for it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closing_the_pins_dialog_forgets_the_waiting_read() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner_closed, open_removals, seeded_community_store,
            seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner_closed(store, seeded_state());
        let channel = ChannelId(SEED_CHANNEL);
        pins_of(inner.clone(), channel, SEED_GROUP, 0)
            .await
            .unwrap();
        assert!(
            inner
                .pin_reads()
                .lock()
                .unwrap()
                .open
                .contains_key(&channel)
        );
        Messages {
            inner: inner.clone(),
        }
        .close_pins(channel);
        assert!(inner.pin_reads().lock().unwrap().open.is_empty());
        open_removals(&inner);
        stored_changed(&inner, crate::features::stored::Change::Released);
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let mut state = seeded_state();
        published.apply(&mut state);
        assert!(!state.messages.pins.contains_key(&channel), "no pins read");
    }

    /// PR #303 review: a pins read asked before the dialog closed (in flight while it closed) neither waits for a
    /// release nor publishes; a read asked after a reopen does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pins_read_in_flight_when_the_dialog_closes_keeps_nothing() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner_closed, open_removals, seeded_community_store,
            seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner_closed(store, seeded_state());
        let channel = ChannelId(SEED_CHANNEL);
        let messages = Messages {
            inner: inner.clone(),
        };
        let asked = pins_generation(&inner, channel);
        messages.close_pins(channel);
        // The gate is shut: the stale read does not park for a release.
        pins_of(inner.clone(), channel, SEED_GROUP, asked)
            .await
            .unwrap();
        assert!(
            inner.pin_reads().lock().unwrap().open.is_empty(),
            "a closed dialog's read waits for nothing"
        );
        // The gate is open: the stale read publishes nothing.
        open_removals(&inner);
        pins_of(inner.clone(), channel, SEED_GROUP, asked)
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let mut state = seeded_state();
        published.apply(&mut state);
        assert!(
            !state.messages.pins.contains_key(&channel),
            "a closed dialog's read publishes nothing"
        );
        // Reopened: a read asked now lands.
        let reopened = pins_generation(&inner, channel);
        assert_ne!(reopened, asked);
        pins_of(inner.clone(), channel, SEED_GROUP, reopened)
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            loop {
                published.apply(&mut state);
                if state.messages.pins.contains_key(&channel) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("the reopened dialog's pins are read");
    }

    /// An instance whose moderation removal feed is empty: opening a community channel's group completes.
    struct EmptyFeed(Arc<crate::sync::requests::SocketRequests>);

    impl crate::sync::requests::RequestSink for EmptyFeed {
        fn send_now(&self, frame: Vec<u8>) -> Result<(), crate::seams::GatewayError> {
            use crate::gateway::frames::{self, Frame, Op};
            let id = frames::decode(&frame).expect("a request frame").payload[0]
                .as_uint()
                .expect("an id");
            let page = Value::Array(vec![Value::Array(vec![]), Value::Uint(0)]).encode();
            let reply = frames::encode(&Frame {
                op: Op::RESPONSE,
                n: 0,
                group_id: None,
                payload: vec![Value::Uint(id), Value::Uint(200), Value::Bytes(page)],
            })
            .expect("a response frame");
            let socket = self.0.clone();
            tokio::spawn(async move { socket.on_response(&reply) });
            Ok(())
        }
    }

    fn feed_answers(inner: &Inner) {
        let socket = inner.api().socket().clone();
        socket.attach_sink(Some(Arc::new(EmptyFeed(socket.clone()))));
        socket.on_ready("one".into());
    }

    /// The generation a read is asked in is taken when `load_pins` is called, not when its task first runs: a close
    /// between the call and the first poll still drops the read.
    #[tokio::test(start_paused = true)]
    async fn load_pins_reads_the_dialog_generation_when_called_not_when_polled() {
        use crate::client::tests::{
            SEED_CHANNEL, offline_inner, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        // The gate is open: a read that was not dropped would publish.
        let (inner, mut published, _dir) = offline_inner(store, seeded_state());
        let channel = ChannelId(SEED_CHANNEL);
        feed_answers(&inner);
        let messages = Messages {
            inner: inner.clone(),
        };
        // A current-thread runtime: the read's task cannot run before the next await, so the close comes first.
        let rx = messages.load_pins(channel);
        messages.close_pins(channel);
        rx.await.unwrap().unwrap();
        let mut state = seeded_state();
        published.apply(&mut state);
        assert!(
            !state.messages.pins.contains_key(&channel),
            "a read asked before the close publishes nothing"
        );
        assert!(
            inner.pin_reads().lock().unwrap().open.is_empty(),
            "and parks for nothing"
        );
        // Control: a read asked after the reopen lands, so the harness does publish pins.
        messages.load_pins(channel).await.unwrap().unwrap();
        published.apply(&mut state);
        assert!(state.messages.pins.contains_key(&channel), "reopened");
    }

    /// A close while the channel's group is still being opened (the read waits on the channel's lane): the read
    /// publishes nothing once the group opens.
    #[tokio::test(start_paused = true)]
    async fn a_close_while_the_group_is_still_being_opened_publishes_nothing() {
        use crate::client::tests::{
            SEED_CHANNEL, offline_inner, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner(store, seeded_state());
        let channel = ChannelId(SEED_CHANNEL);
        let messages = Messages {
            inner: inner.clone(),
        };
        feed_answers(&inner);
        // Hold the channel's lane: `group_of` queues behind this.
        let lanes = inner.engine().lanes_for_test();
        let (release, held) = oneshot::channel::<()>();
        let key = format!("c:{}", crate::state::hex(&channel.0));
        let holder = tokio::spawn(async move {
            lanes
                .run(&key, async {
                    let _ = held.await;
                })
                .await;
        });
        let lanes = inner.engine().lanes_for_test();
        let parked = |n: usize| {
            let (lanes, key) = (
                lanes.clone(),
                format!("c:{}", crate::state::hex(&channel.0)),
            );
            async move {
                for _ in 0..200 {
                    if lanes.queued(&key) >= n {
                        return;
                    }
                    tokio::task::yield_now().await;
                }
                panic!("the lane never held {n} jobs");
            }
        };
        // The holder has the lane.
        parked(1).await;
        let rx = messages.load_pins(channel);
        // The read's `group_of` waits behind the holder.
        parked(2).await;
        messages.close_pins(channel);
        release.send(()).unwrap();
        holder.await.unwrap();
        rx.await.unwrap().unwrap();
        let mut state = seeded_state();
        published.apply(&mut state);
        assert!(
            !state.messages.pins.contains_key(&channel),
            "a closed dialog's read publishes nothing"
        );
        assert!(inner.pin_reads().lock().unwrap().open.is_empty());
        // Control: a read asked after the reopen lands.
        messages.load_pins(channel).await.unwrap().unwrap();
        published.apply(&mut state);
        assert!(state.messages.pins.contains_key(&channel), "reopened");
    }
}
