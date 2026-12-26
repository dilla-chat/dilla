//! Area **bot admin** (Task 21): the music provider and the now-playing queue.
//!
//! Ports: packages/client-core/src/voice/music.ts (the per-community adapter). Every read and control is a sealed Bot
//! command (music state 92, app operations 100 + the v1 operation) over [`BotOperations`]; the Bot answers a mutation with
//! a receipt and the state it makes only arrives in a snapshot, so a control settles when the confirmed snapshot has.
//!
//! One [`Music`] holds what the adapter keeps per channel (the revision of the newest snapshot, the channels a conflict
//! marked stale, the attempts that may be resent), so hold one per page. The player states land in
//! `AppState::bot_admin.music`.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::sync::oneshot;

use crate::client::{Client, ClientError, Inner};
use crate::features::bot_admin::{BotAdmin, BotArg, BotOperations, BotRequest, BotResult, OpError};
use crate::state::bot_admin::{
    BotAdminState, MusicSearchResult, MusicSnapshot, MusicState, Repeat, decode_music_search,
    decode_music_snapshot,
};
use crate::state::{AppState, ChannelId, CommunityId, UserId};

/// `VoiceMusicErrorCode` and the adapter's other failures.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MusicError {
    #[error("You do not have permission to control this Bot.")]
    Forbidden,
    #[error("Music state changed. Refresh and try again.")]
    Conflict,
    /// A track the Bot could not load (a definite refusal of an enqueue).
    #[error("The Bot could not load that track.")]
    Unavailable,
    #[error("The Bot could not do that right now. Try again.")]
    OperationUnavailable,
    /// There is no player here: the Bot answered "not found" (status 7, or an HTTP 404 / `E_NOT_FOUND` refusal). It is
    /// permanent, so it never says "try again".
    #[error("The Bot is not playing music here.")]
    NotFound,
    /// The Bot accepted the operation, but the resulting state could not be confirmed. A retry with the same attempt id
    /// settles it.
    #[error(
        "The Bot accepted the music operation, but the resulting state could not be confirmed."
    )]
    AcceptedUnconfirmed { request_id: [u8; 16] },
    /// The panel's view is out of date (a queue item that is gone, music state not read yet).
    #[error("{0}")]
    Stale(String),
    #[error("Invalid {0}.")]
    Invalid(&'static str),
    #[error("the Bot is unreachable ({0})")]
    Transport(String),
}

impl MusicError {
    /// A stable code for the logs: the variant, and a transport refusal's own code when it is one (`E_…`). Never a
    /// message, a title or anything the Bot answered beyond its code.
    pub fn code(&self) -> String {
        match self {
            Self::Forbidden => "forbidden".to_owned(),
            Self::Conflict => "conflict".to_owned(),
            Self::Unavailable => "unavailable".to_owned(),
            Self::OperationUnavailable => "operation-unavailable".to_owned(),
            Self::NotFound => "not-found".to_owned(),
            Self::AcceptedUnconfirmed { .. } => "accepted-unconfirmed".to_owned(),
            Self::Stale(_) => "stale".to_owned(),
            Self::Invalid(what) => format!("invalid {what}"),
            Self::Transport(code) if is_code(code) => format!("transport {code}"),
            Self::Transport(_) => "transport".to_owned(),
        }
    }

    /// The `strings.rs` key of the toast a refused control shows (MusicPlayer's catch).
    pub fn toast_key(&self) -> &'static str {
        match self {
            Self::OperationUnavailable => "music.error.operation-unavailable",
            Self::Unavailable => "music.error.unavailable",
            Self::NotFound => "music.error.not-found",
            Self::Forbidden => "music.blocked.dj",
            Self::Conflict => "music.error.conflict",
            Self::AcceptedUnconfirmed { .. } => "music.error.unconfirmed",
            Self::Transport(_) => "music.error.transport",
            Self::Stale(_) => "music.error.stale",
            Self::Invalid(_) => "music.error.operation-unavailable",
        }
    }
}

/// The revision a control carries: the newest snapshot the shared state holds for the channel (every `client.music()` is
/// a handle of its own, so its own notes lag), else this handle's own last read.
fn request_revision(local: Option<u64>, shared: Option<&MusicSnapshot>) -> u64 {
    shared.map(|s| s.revision).or(local).unwrap_or(0)
}

/// Runs a control; a conflict (the Bot's revision moved on; `mutate` has re-read the snapshot by then) is run once more,
/// unless `retry_allowed` is false (a caller's own attempt id: the Bot would answer it from the first try) or `settled`
/// says the re-read snapshot is already in the state the control wanted (a toggle must not run twice).
async fn retried_once<F, Fut>(
    mut run: F,
    retry_allowed: bool,
    settled: impl FnOnce() -> bool,
) -> Result<(), MusicError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), MusicError>>,
{
    match run().await {
        Err(MusicError::Conflict) if retry_allowed => {
            if settled() {
                Ok(())
            } else {
                run().await
            }
        }
        other => other,
    }
}

/// A refusal code (`E_SOMETHING`): upper-case letters, digits and underscores, at most 64 bytes.
fn is_code(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with("E_")
        && s.bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// A refused send's error: "not found" (HTTP 404, the Bot's `E_NOT_FOUND`) is permanent, any other code is a transport
/// refusal.
fn refusal_error(code: String) -> MusicError {
    match code.as_str() {
        "E_NOT_FOUND" | "E_HTTP_404" => MusicError::NotFound,
        _ => MusicError::Transport(code),
    }
}

fn response_error(status: u8) -> MusicError {
    match status {
        2 => MusicError::Forbidden,
        4 => MusicError::Conflict,
        // The Bot's `interactionStatusNotFound` (internal/bot/service/interaction_dispatch.go).
        7 => MusicError::NotFound,
        _ => MusicError::OperationUnavailable,
    }
}

fn definite_failure(operation: u64) -> MusicError {
    if operation == 12 {
        MusicError::Unavailable
    } else {
        MusicError::OperationUnavailable
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

#[derive(Clone)]
struct Attempt {
    channel: ChannelId,
    operation: u64,
    args: Vec<BotArg>,
    revision: u64,
    sent: bool,
    accepted_revision: Option<u64>,
}

#[derive(Default)]
struct Local {
    revisions: HashMap<ChannelId, u64>,
    stale: BTreeSet<ChannelId>,
    attempts: HashMap<[u8; 16], Attempt>,
    attempt_order: Vec<[u8; 16]>,
}

impl Local {
    /// A read of `channel` answered a snapshot at `revision`: this handle's newest read, never a reason to drop it (a
    /// long-lived handle, such as `Client::follow_player`'s, would otherwise drop every read after a Bot reset; ruling R6).
    fn note_read(&mut self, channel: ChannelId, revision: u64) {
        self.revisions.insert(channel, revision);
    }
}

/// The music adapter's handle: cheap to clone.
#[derive(Clone)]
pub struct Music {
    admin: BotAdmin,
    inner: Arc<Inner>,
    local: Arc<Mutex<Local>>,
}

impl Client {
    /// The [`Music`] handle.
    pub fn music(&self) -> Music {
        Music::new(self.bot_admin())
    }
}

/// Whether a snapshot is already in the state a toggle asks for.
type Wanted = Box<dyn Fn(&MusicSnapshot) -> bool + Send + Sync>;

type Done<T> = oneshot::Receiver<Result<T, MusicError>>;

fn spawn<T: Send + 'static>(
    inner: &Arc<Inner>,
    f: impl std::future::Future<Output = Result<T, MusicError>> + Send + 'static,
) -> Done<T> {
    let (tx, rx) = oneshot::channel();
    let rx_client = inner.spawn(async move {
        let _ = tx.send(f.await);
        Ok::<(), ClientError>(())
    });
    drop(rx_client);
    rx
}

const ATTEMPT_LIMIT: usize = 128;

impl Music {
    pub fn new(admin: BotAdmin) -> Self {
        Self {
            inner: admin.inner().clone(),
            admin,
            local: Arc::default(),
        }
    }

    fn community_of(&self, channel: ChannelId) -> Result<CommunityId, MusicError> {
        self.inner
            .snapshot()
            .channel(channel)
            .map(|c| c.community_id)
            .ok_or_else(|| MusicError::Stale("Invalid voice channel id.".to_owned()))
    }

    fn ops(&self, channel: ChannelId) -> Result<Arc<BotOperations>, MusicError> {
        Ok(self.admin.operations(self.community_of(channel)?))
    }

    fn local(&self) -> std::sync::MutexGuard<'_, Local> {
        self.local.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn state_of(&self, channel: ChannelId) -> Option<MusicSnapshot> {
        match self.inner.snapshot().bot_admin.music.get(&channel) {
            Some(MusicState::Available(s)) => Some(s.clone()),
            _ => None,
        }
    }

    /// The voice channels whose player a card on screen follows; published only when the set changed.
    pub fn set_watched(&self, channels: BTreeSet<ChannelId>) {
        if self.inner.snapshot().bot_admin.music_watched == channels {
            return;
        }
        self.inner
            .publish(move |s| s.bot_admin.music_watched = channels);
    }

    /// Publishes the player state of `channel` and waits until the snapshot carries it: a read that follows (`state_of`)
    /// sees it. A plain `Inner::publish` lands a moment later, on the publisher's loop, so the check after a read found
    /// no snapshot and its failure path then published `Unavailable` over the snapshot just read (live bug, alpha.9: the
    /// dock's player never drew).
    ///
    /// `started` is the channel's publish count ([`Music::published`]) when the read that answered `state` started.
    async fn publish(&self, channel: ChannelId, state: MusicState, started: u64) {
        // Only a stopped client refuses, and nothing reads its state then.
        let _ = self
            .inner
            .publish_settled(move |s| merge_music(&mut s.bot_admin, channel, state, started))
            .await;
    }

    /// How many times the player of `channel` was published so far: a read notes it as it starts.
    fn published(&self, channel: ChannelId) -> u64 {
        self.inner
            .snapshot()
            .bot_admin
            .music_published
            .get(&channel)
            .copied()
            .unwrap_or(0)
    }

    /// A snapshot older than the newest one held is dropped.
    /// The snapshot a read answered goes to the shared player, where [`merge_music`] alone decides whether it is stale (it
    /// knows when the read started); this handle notes its revision only to check the answer (`refresh_now`, `mutate`).
    async fn apply(&self, channel: ChannelId, snapshot: MusicSnapshot, started: u64) {
        self.local().note_read(channel, snapshot.revision);
        self.publish(channel, MusicState::Available(snapshot), started)
            .await;
    }

    fn revision(&self, channel: ChannelId) -> u64 {
        let local = self.local().revisions.get(&channel).copied();
        request_revision(local, self.state_of(channel).as_ref())
    }

    async fn request(
        &self,
        channel: ChannelId,
        operation: u64,
        args: Vec<BotArg>,
        revision: Option<u64>,
        attempt: Option<[u8; 16]>,
    ) -> Result<BotResult, OpError> {
        let ops = self.ops(channel).map_err(|_| OpError::Invalid)?;
        let started = self.published(channel);
        let result = ops
            .request(BotRequest {
                operation,
                channel: Some(channel),
                args,
                revision,
                request_id: attempt,
            })
            .await?;
        if operation == 10 {
            if result.status == 0 {
                let snapshot = decode_music_snapshot(&result.data, now_ms());
                match snapshot {
                    Ok(s) if result.revision == Some(s.revision) => {
                        self.apply(channel, s, started).await;
                    }
                    _ => {
                        self.publish(channel, MusicState::Unavailable, started)
                            .await;
                        return Err(OpError::Refused {
                            code: "E_MUSIC_SNAPSHOT".to_owned(),
                            request_id: result.request_id,
                        });
                    }
                }
            } else {
                self.publish(channel, MusicState::Unavailable, started)
                    .await;
            }
        }
        Ok(result)
    }

    /// Reads the channel's snapshot (92 as the Bot's catalog names it; v1 operation 10).
    pub async fn refresh_now(&self, channel: ChannelId) -> Result<(), MusicError> {
        let response = self
            .request(channel, 10, Vec::new(), None, None)
            .await
            .map_err(transport)?;
        if response.status != 0 {
            return Err(response_error(response.status));
        }
        if response.revision.is_none_or(|r| r > self.revision(channel)) {
            return Err(MusicError::Stale(
                "The Bot music snapshot revision does not match its authenticated operation response.".to_owned(),
            ));
        }
        if self.state_of(channel).is_none() {
            return Err(MusicError::Stale(
                "The Bot did not return a music snapshot.".to_owned(),
            ));
        }
        self.local().stale.remove(&channel);
        Ok(())
    }

    /// Re-reads the snapshot (a Bot hint, a page that became visible, a second after the track should end). An answer that
    /// cannot be read marks the player unavailable.
    pub fn refresh(&self, channel: ChannelId) -> Done<()> {
        let this = self.clone();
        spawn(&self.inner, async move {
            let out = this.refresh_now(channel).await;
            if let Err(e) = &out {
                // The code only: never an id, a title or the Bot's answer.
                log::warn!("music: player read failed: {}", e.code());
                let started = this.published(channel);
                this.publish(channel, MusicState::Unavailable, started)
                    .await;
            }
            out
        })
    }

    async fn mutate(
        &self,
        channel: ChannelId,
        operation: u64,
        args: Vec<BotArg>,
        attempt: Option<[u8; 16]>,
    ) -> Result<(), MusicError> {
        // Pause and skip answer the snapshot they make.
        let immediate = operation == 13 || operation == 15;
        let existing = attempt.and_then(|id| self.local().attempts.get(&id).cloned());
        if let Some(rec) = &existing
            && (rec.channel != channel || rec.operation != operation)
        {
            return Err(MusicError::Stale(
                "The music attempt id is already bound to another operation.".to_owned(),
            ));
        }
        let ops = self.ops(channel)?;
        if existing.is_none()
            && let Some(id) = attempt
            && !immediate
        {
            // A retry of an attempt this page made before: the Bot answers what it did.
            let prior = ops
                .read(id, operation)
                .await
                .map_err(|_| MusicError::AcceptedUnconfirmed { request_id: id })?;
            if let Some(prior) = prior {
                return self.settle_prior(channel, operation, id, prior).await;
            }
        }
        let mut record = match existing {
            Some(r) => r,
            None => {
                if !immediate
                    && (self.state_of(channel).is_none() || self.local().stale.contains(&channel))
                {
                    self.refresh_now(channel).await?;
                }
                let before = self.state_of(channel);
                if !immediate && before.is_none() {
                    return Err(MusicError::Stale("Music state is unavailable.".to_owned()));
                }
                let queue_has = |id: &BotArg| match (id, &before) {
                    (BotArg::Text(id), Some(s)) => s.queue.iter().any(|t| &t.id == id),
                    _ => false,
                };
                if (operation == 21 || operation == 22) && !queue_has(&args[0]) {
                    return Err(MusicError::Stale(
                        "That queue item is no longer available. Refresh the queue and choose it again.".to_owned(),
                    ));
                }
                if operation == 22
                    && let Some(dest @ BotArg::Text(dest_id)) = args.get(1)
                    && !(queue_has(dest) && args[0] != *dest && !dest_id.is_empty())
                {
                    return Err(MusicError::Stale(
                        "The destination queue item is no longer available. Refresh the queue and choose it again.".to_owned(),
                    ));
                }
                // Bind every press to the item the person saw, including an empty queue.
                let bound = if operation == 15
                    && let Some(b) = &before
                {
                    vec![BotArg::Text(
                        b.track.as_ref().map_or_else(String::new, |t| t.id.clone()),
                    )]
                } else {
                    args
                };
                let rec = Attempt {
                    channel,
                    operation,
                    args: bound,
                    revision: if immediate { 0 } else { self.revision(channel) },
                    sent: false,
                    accepted_revision: None,
                };
                if let Some(id) = attempt {
                    let mut local = self.local();
                    local.attempts.insert(id, rec.clone());
                    local.attempt_order.push(id);
                    while local.attempt_order.len() > ATTEMPT_LIMIT {
                        let oldest = local.attempt_order.remove(0);
                        local.attempts.remove(&oldest);
                    }
                }
                rec
            }
        };
        let request_id = attempt.unwrap_or([0; 16]);
        let started = self.published(channel);
        let result: BotResult = if attempt.is_some() && record.sent {
            let reconciled = ops
                .read(request_id, operation)
                .await
                .map_err(|_| MusicError::AcceptedUnconfirmed { request_id })?;
            reconciled.ok_or(MusicError::AcceptedUnconfirmed { request_id })?
        } else {
            if attempt.is_some() {
                record.sent = true;
                self.remember(attempt, &record);
            }
            match ops
                .request(BotRequest {
                    operation,
                    channel: Some(channel),
                    args: record.args.clone(),
                    revision: Some(record.revision),
                    request_id: attempt,
                })
                .await
            {
                Ok(r) => r,
                Err(OpError::Refused { code, .. }) => {
                    // A refused send never ran: the attempt is over.
                    if let Some(id) = attempt {
                        self.local().attempts.remove(&id);
                    }
                    return Err(refusal_error(code));
                }
                Err(
                    OpError::Uncertain { request_id: rid }
                    | OpError::Unreadable { request_id: rid },
                ) => {
                    return Err(MusicError::AcceptedUnconfirmed { request_id: rid });
                }
                Err(OpError::Invalid) => return Err(MusicError::Invalid("music request")),
            }
        };
        let forget = |this: &Self| {
            if let Some(id) = attempt {
                this.local().attempts.remove(&id);
            }
        };
        if result.status == 5 && result.revision.is_none() {
            forget(self);
            return Err(definite_failure(operation));
        }
        if result.status == 5 {
            record.sent = true;
            return Err(MusicError::AcceptedUnconfirmed {
                request_id: attempt.unwrap_or(result.request_id),
            });
        }
        if result.status == 4 {
            forget(self);
            log::warn!("music: op {operation} refused with status 4 (conflict)");
            // A conflict means our cached revision is stale. Refresh before rejecting so the next action can proceed.
            self.local().stale.insert(channel);
            self.refresh_now(channel).await?;
            return Err(response_error(4));
        }
        if result.status != 0 {
            forget(self);
            return Err(response_error(result.status));
        }
        let unconfirmed = |_why: &str| MusicError::AcceptedUnconfirmed {
            request_id: attempt.unwrap_or(result.request_id),
        };
        if immediate && result.data.len() > 1 {
            return match decode_music_snapshot(&result.data, now_ms()) {
                Ok(s) if result.revision == Some(s.revision) => {
                    self.apply(channel, s, started).await;
                    self.local().stale.remove(&channel);
                    forget(self);
                    Ok(())
                }
                _ => Err(unconfirmed("control snapshot revision mismatch")),
            };
        }
        // The receipt is an empty array at a revision past the one the request carried.
        let receipt_ok = crate::gateway::frames::Value::decode(&result.data)
            .is_ok_and(|v| v.as_array().is_some_and(<[_]>::is_empty))
            && result.revision.is_some_and(|r| r > record.revision);
        if !receipt_ok {
            record.sent = true;
            record.accepted_revision = result.revision;
            self.remember(attempt, &record);
            let _ = self.refresh_now(channel).await;
            return Err(unconfirmed("malformed receipt"));
        }
        let accepted = result.revision.unwrap_or(0);
        self.remember(
            attempt,
            &Attempt {
                accepted_revision: Some(accepted),
                ..record
            },
        );
        // A successful operation response is not the accepted state: the panel settles when the confirmed snapshot arrives.
        self.refresh_now(channel)
            .await
            .map_err(|_| unconfirmed("refresh failed"))?;
        if self.state_of(channel).is_none() || self.revision(channel) < accepted {
            return Err(unconfirmed("resulting music state is not yet visible"));
        }
        forget(self);
        Ok(())
    }

    fn remember(&self, attempt: Option<[u8; 16]>, record: &Attempt) {
        if let Some(id) = attempt {
            self.local().attempts.insert(id, record.clone());
        }
    }

    /// A retry whose request id the Bot already answered.
    async fn settle_prior(
        &self,
        channel: ChannelId,
        operation: u64,
        id: [u8; 16],
        prior: BotResult,
    ) -> Result<(), MusicError> {
        let unconfirmed = MusicError::AcceptedUnconfirmed { request_id: id };
        if prior.status == 5 && prior.revision.is_none() {
            return Err(definite_failure(operation));
        }
        if prior.status == 5 {
            return Err(unconfirmed);
        }
        if prior.status != 0 {
            return Err(response_error(prior.status));
        }
        let receipt_ok = crate::gateway::frames::Value::decode(&prior.data)
            .is_ok_and(|v| v.as_array().is_some_and(<[_]>::is_empty))
            && prior.revision.is_some();
        if !receipt_ok {
            let _ = self.refresh_now(channel).await;
            return Err(unconfirmed);
        }
        self.refresh_now(channel)
            .await
            .map_err(|_| unconfirmed.clone())?;
        if self.revision(channel) < prior.revision.unwrap_or(0) {
            return Err(unconfirmed);
        }
        Ok(())
    }

    fn control(
        &self,
        channel: ChannelId,
        operation: u64,
        args: Vec<BotArg>,
        attempt: Option<[u8; 16]>,
    ) -> Done<()> {
        self.control_wanting(channel, operation, args, attempt, None)
    }

    /// [`Self::control`]; `wanted` says whether a snapshot is already in the state the control asks for (a toggle), which
    /// the conflict's retry checks against the re-read snapshot before sending it again.
    fn control_wanting(
        &self,
        channel: ChannelId,
        operation: u64,
        args: Vec<BotArg>,
        attempt: Option<[u8; 16]>,
        wanted: Option<Wanted>,
    ) -> Done<()> {
        let this = self.clone();
        spawn(&self.inner, async move {
            let settled = || match (&wanted, this.state_of(channel)) {
                (Some(wanted), Some(s)) => wanted(&s),
                _ => false,
            };
            retried_once(
                || this.mutate(channel, operation, args.clone(), attempt),
                attempt.is_none(),
                settled,
            )
            .await
        })
    }

    pub fn pause(&self, channel: ChannelId, paused: bool, attempt: Option<[u8; 16]>) -> Done<()> {
        self.control(channel, if paused { 13 } else { 14 }, Vec::new(), attempt)
    }
    pub fn skip(&self, channel: ChannelId, attempt: Option<[u8; 16]>) -> Done<()> {
        self.control(channel, 15, Vec::new(), attempt)
    }
    pub fn stop(&self, channel: ChannelId, attempt: Option<[u8; 16]>) -> Done<()> {
        self.control(channel, 16, Vec::new(), attempt)
    }
    pub fn seek(
        &self,
        channel: ChannelId,
        position_ms: u64,
        attempt: Option<[u8; 16]>,
    ) -> Done<()> {
        self.control(channel, 17, vec![BotArg::Uint(position_ms)], attempt)
    }
    pub fn set_volume(
        &self,
        channel: ChannelId,
        volume: u64,
        attempt: Option<[u8; 16]>,
    ) -> Done<()> {
        if volume > 100 {
            return failed(&self.inner, MusicError::Invalid("volume"));
        }
        self.control(channel, 18, vec![BotArg::Uint(volume)], attempt)
    }
    /// Shuffle toggles; a request for the state it is already in does nothing.
    pub fn set_shuffle(
        &self,
        channel: ChannelId,
        enabled: bool,
        attempt: Option<[u8; 16]>,
    ) -> Done<()> {
        if self.state_of(channel).is_some_and(|s| s.shuffle == enabled)
            && attempt.is_none_or(|id| !self.local().attempts.contains_key(&id))
        {
            return failed_ok(&self.inner);
        }
        self.control_wanting(
            channel,
            19,
            Vec::new(),
            attempt,
            Some(Box::new(move |s| s.shuffle == enabled)),
        )
    }
    pub fn set_repeat(
        &self,
        channel: ChannelId,
        repeat: Repeat,
        attempt: Option<[u8; 16]>,
    ) -> Done<()> {
        let n = match repeat {
            Repeat::Off => 0,
            Repeat::One => 1,
            Repeat::All => 2,
        };
        self.control(channel, 20, vec![BotArg::Uint(n)], attempt)
    }
    pub fn remove(
        &self,
        channel: ChannelId,
        queue_item: String,
        attempt: Option<[u8; 16]>,
    ) -> Done<()> {
        self.control(channel, 21, vec![BotArg::Text(queue_item)], attempt)
    }
    pub fn clear_queue(&self, channel: ChannelId, attempt: Option<[u8; 16]>) -> Done<()> {
        self.control(channel, 23, Vec::new(), attempt)
    }
    pub fn enqueue(&self, channel: ChannelId, input: &str, attempt: Option<[u8; 16]>) -> Done<()> {
        match validated_input(input, 2048, "queue input") {
            Ok(input) => self.control(channel, 12, vec![BotArg::Text(input)], attempt),
            Err(e) => failed(&self.inner, e),
        }
    }
    /// Moves `queue_item` to `destination` (an index within the current queue).
    pub fn move_item(
        &self,
        channel: ChannelId,
        queue_item: String,
        destination: usize,
        attempt: Option<[u8; 16]>,
    ) -> Done<()> {
        let existing = attempt.and_then(|id| self.local().attempts.get(&id).cloned());
        if let Some(rec) = existing {
            return self.control(channel, 22, rec.args, attempt);
        }
        let Some(state) = self.state_of(channel) else {
            return failed(
                &self.inner,
                MusicError::Stale("Music state is unavailable.".to_owned()),
            );
        };
        if destination >= state.queue.len() {
            return failed(
                &self.inner,
                MusicError::Stale("Choose a position within the current queue.".to_owned()),
            );
        }
        let rest: Vec<&str> = state
            .queue
            .iter()
            .map(|t| t.id.as_str())
            .filter(|id| *id != queue_item)
            .collect();
        let before = rest
            .get(destination.min(rest.len()))
            .map(|s| (*s).to_owned());
        self.control(
            channel,
            22,
            vec![
                BotArg::Text(queue_item),
                before.map_or(BotArg::Null, BotArg::Text),
            ],
            attempt,
        )
    }
    /// Searches YouTube (operation 11): results have stable ids and a watch address to enqueue.
    pub fn search(
        &self,
        channel: ChannelId,
        query: &str,
        attempt: Option<[u8; 16]>,
    ) -> Done<Vec<MusicSearchResult>> {
        let this = self.clone();
        let query = validated_input(query, 200, "search query");
        spawn(&self.inner, async move {
            let query = query?;
            let r = this
                .request(channel, 11, vec![BotArg::Text(query)], None, attempt)
                .await
                .map_err(transport)?;
            if r.status != 0 {
                return Err(response_error(r.status));
            }
            decode_music_search(&r.data).map_err(|_| MusicError::OperationUnavailable)
        })
    }
    /// "{you} started music in {room}": the Bot posts it in the text channel where `/play` ran, once per track, for the
    /// requester of the playing track (operation 25 at revision 0).
    pub fn announce(&self, channel: ChannelId, text_channel: ChannelId) -> Done<()> {
        let this = self.clone();
        spawn(&self.inner, async move {
            let r = this
                .request(
                    channel,
                    25,
                    vec![BotArg::Text(text_channel.hex())],
                    Some(0),
                    None,
                )
                .await
                .map_err(transport)?;
            if r.status != 0 {
                return Err(response_error(r.status));
            }
            Ok(())
        })
    }

    /// Whether `user` queued the track (the requester the Bot recorded).
    pub fn requested_by(track: &crate::state::bot_admin::MusicTrack, user: UserId) -> bool {
        track.requester == Some(user)
    }
}

fn transport(e: OpError) -> MusicError {
    match e {
        OpError::Refused { code, .. } => refusal_error(code),
        OpError::Uncertain { request_id } | OpError::Unreadable { request_id } => {
            MusicError::AcceptedUnconfirmed { request_id }
        }
        OpError::Invalid => MusicError::Invalid("music request"),
    }
}

fn failed<T: Send + 'static>(inner: &Arc<Inner>, e: MusicError) -> Done<T> {
    spawn(inner, async move { Err(e) })
}

fn failed_ok(inner: &Arc<Inner>) -> Done<()> {
    spawn(inner, async { Ok(()) })
}

/// A search query or queue input: trimmed, 1 to `limit` bytes, no control characters.
fn validated_input(value: &str, limit: usize, label: &'static str) -> Result<String, MusicError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.len() > limit || trimmed.chars().any(|c| c.is_control()) {
        return Err(MusicError::Invalid(label));
    }
    Ok(trimmed.to_owned())
}

/// Puts `state` in the players of `admin`, unless it is a stale answer: a snapshot of a lower revision than the one held
/// whose read started (`started`, the channel's publish count then) before the held one was published. Each
/// `client.music()` is a handle of its own, so two reads at once (the dock's first read, a retry, a hint) may answer out
/// of order. A read that started after the held snapshot landed answers the Bot's state now, so it is taken even at a
/// lower revision (ruling R6: a Bot whose state was wiped or reinstalled counts from the start again). A failed read
/// (`Unavailable`) always shows.
fn merge_music(admin: &mut BotAdminState, channel: ChannelId, state: MusicState, started: u64) {
    let published = admin.music_published.get(&channel).copied().unwrap_or(0);
    if let (MusicState::Available(new), Some(MusicState::Available(held))) =
        (&state, admin.music.get(&channel))
        && held.revision > new.revision
        && started < published
    {
        return;
    }
    admin.music.insert(channel, state);
    admin.music_published.insert(channel, published + 1);
}

/// The first re-read of a player that was not read or could not be read, while the Bot is in this device's call.
pub const RETRY_FIRST: std::time::Duration = std::time::Duration::from_secs(1);
/// The longest wait between those re-reads (the wait doubles from [`RETRY_FIRST`]).
pub const RETRY_LAST: std::time::Duration = std::time::Duration::from_secs(30);

/// Whether this device is in the call of `channel` (phase In) and the community's pinned Bot user is one of its
/// participants (the dock's `bot_in_room`).
pub fn bot_in_call(state: &AppState, channel: ChannelId) -> bool {
    let call = &state.voice.call;
    if call.phase != crate::calls::CallPhase::In || call.channel != Some(channel) {
        return false;
    }
    let Some(bot) = state
        .channel(channel)
        .and_then(|c| state.bot.catalogs.get(&c.community_id))
        .and_then(|c| c.bot_user)
    else {
        return false;
    };
    state
        .voice
        .calls
        .get(&channel)
        .is_some_and(|c| c.participants.iter().any(|p| p.user_id == bot))
}

/// Whether the player of `channel` is to be read again: never read, or its read failed. A snapshot that was read, a track
/// or an idle Bot's, is kept current by the Bot's hints (op 63), so it is not polled.
fn needs_read(state: &AppState, channel: ChannelId) -> bool {
    matches!(
        state.bot_admin.music.get(&channel),
        None | Some(MusicState::Unavailable)
    )
}

/// What moves when there may be news of a player that was gone: the channel's publish count (a snapshot, or the read for a
/// Bot's hint that failed for a moment) and the gateway's readies (a hint may have been missed while it was down).
fn player_news(state: &AppState, channel: ChannelId) -> (u64, u64) {
    let published = state.bot_admin.music_published.get(&channel).copied();
    (published.unwrap_or(0), state.connection.readies)
}

/// How one re-read of the player ended, for [`retry_loop`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReadOutcome {
    /// Read again after the back-off (the player was unavailable, or the read could not be sent).
    Retry,
    /// The player is gone (`NotFound`): not read again until there is news of it ([`player_news`]) or the call is rejoined.
    Permanent,
}

/// The outcome of a read's answer: only `NotFound` is permanent; `Unavailable` and transport errors keep the back-off.
fn read_outcome(answer: &Result<(), MusicError>) -> ReadOutcome {
    match answer {
        Err(MusicError::NotFound) => ReadOutcome::Permanent,
        _ => ReadOutcome::Retry,
    }
}

/// The re-reads of one call's player ([`Client::follow_player`]); dropping it stops them.
pub struct PlayerRetry {
    _stop: oneshot::Sender<()>,
}

impl Client {
    /// While the Bot is in this device's call in `channel` and its player was not read or its read failed (an answer that
    /// could not be read), the player is read again: after [`RETRY_FIRST`], the wait doubling to [`RETRY_LAST`]; a read
    /// snapshot (a track, or an idle Bot's) resets the wait and is not polled. It stops when the call is left or the Bot leaves it, or when the
    /// answer is dropped (the dock's feed changed). The dock's first read is its own (`player::follow`).
    pub fn follow_player(&self, channel: ChannelId) -> PlayerRetry {
        let (tx, stop) = oneshot::channel();
        let music = self.music();
        let states = self.state();
        drop(self.inner().spawn(async move {
            let read = move || {
                let music = music.clone();
                async move {
                    match music.refresh(channel).await {
                        Ok(answer) => read_outcome(&answer),
                        Err(_) => ReadOutcome::Retry,
                    }
                }
            };
            retry_task(states, channel, read, stop).await;
            Ok::<(), ClientError>(())
        }));
        PlayerRetry { _stop: tx }
    }
}

/// [`Client::follow_player`]'s task: [`retry_loop`] until it ends or the [`PlayerRetry`] that holds `stop`'s sender
/// drops.
async fn retry_task<F, R>(
    states: tokio::sync::watch::Receiver<Arc<AppState>>,
    channel: ChannelId,
    read: F,
    stop: oneshot::Receiver<()>,
) where
    F: FnMut() -> R,
    R: std::future::Future<Output = ReadOutcome>,
{
    tokio::select! {
        () = retry_loop(states, channel, read) => {}
        _ = stop => {}
    }
}

/// [`Client::follow_player`]'s loop over the published states, with the read it sends (`read`), so a test counts them.
async fn retry_loop<F, R>(
    mut states: tokio::sync::watch::Receiver<Arc<AppState>>,
    channel: ChannelId,
    mut read: F,
) where
    F: FnMut() -> R,
    R: std::future::Future<Output = ReadOutcome>,
{
    let mut wait = RETRY_FIRST;
    loop {
        let state = states.borrow_and_update().clone();
        if !bot_in_call(&state, channel) {
            return;
        }
        if !needs_read(&state, channel) {
            wait = RETRY_FIRST;
            if states.changed().await.is_err() {
                return;
            }
            continue;
        }
        tokio::time::sleep(wait).await;
        let state = states.borrow_and_update().clone();
        if !bot_in_call(&state, channel) {
            return;
        }
        if needs_read(&state, channel) {
            if read().await == ReadOutcome::Permanent {
                // The player is gone: parked until there is news of it, or the Bot leaves the call.
                let parked = player_news(&states.borrow(), channel);
                loop {
                    let state = states.borrow_and_update().clone();
                    if !bot_in_call(&state, channel) {
                        return;
                    }
                    if !needs_read(&state, channel) || player_news(&state, channel) != parked {
                        break;
                    }
                    if states.changed().await.is_err() {
                        return;
                    }
                }
                wait = RETRY_FIRST;
                continue;
            }
            wait = (wait * 2).min(RETRY_LAST);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inputs_are_trimmed_bounded_and_free_of_control_characters() {
        assert_eq!(
            validated_input("  lofi  ", 200, "search query").unwrap(),
            "lofi"
        );
        assert!(validated_input("   ", 200, "search query").is_err());
        assert!(validated_input("a\u{0007}b", 200, "search query").is_err());
        assert!(validated_input(&"x".repeat(201), 200, "search query").is_err());
        assert!(validated_input("a\u{007f}", 200, "queue input").is_err());
    }

    #[test]
    fn status_two_is_forbidden_four_a_conflict_and_the_rest_unavailable() {
        assert_eq!(response_error(2), MusicError::Forbidden);
        assert_eq!(response_error(4), MusicError::Conflict);
        assert_eq!(response_error(9), MusicError::OperationUnavailable);
        assert_eq!(definite_failure(12), MusicError::Unavailable);
        assert_eq!(definite_failure(15), MusicError::OperationUnavailable);
    }

    /// Live bug 2026-12-04: only a real `Forbidden` is the DJ text; everything else says what happened.
    #[test]
    fn only_forbidden_shows_the_dj_text() {
        for e in [
            MusicError::Conflict,
            MusicError::AcceptedUnconfirmed {
                request_id: [1; 16],
            },
            MusicError::Transport("E_TIMEOUT".into()),
            MusicError::Stale("x".into()),
            MusicError::Invalid("music request"),
        ] {
            assert_ne!(e.toast_key(), "music.blocked.dj", "{e:?}");
        }
        assert_eq!(MusicError::Forbidden.toast_key(), "music.blocked.dj");
    }

    /// Live bug 2026-12-04 (op 14, status 4 `client_revision_stale`, eight times): a conflict is re-read and run once more.
    #[tokio::test]
    async fn a_stale_refusal_re_reads_and_retries_once() {
        let runs = std::sync::atomic::AtomicUsize::new(0);
        let count = || runs.load(std::sync::atomic::Ordering::SeqCst);
        let next = |ok_on: usize| {
            let n = runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            async move {
                if n >= ok_on {
                    Ok(())
                } else {
                    Err(MusicError::Conflict)
                }
            }
        };
        assert_eq!(retried_once(|| next(2), true, || false).await, Ok(()));
        assert_eq!(count(), 2, "one retry");
        runs.store(0, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            retried_once(|| next(9), true, || false).await,
            Err(MusicError::Conflict)
        );
        assert_eq!(count(), 2, "never a second retry");
        runs.store(0, std::sync::atomic::Ordering::SeqCst);
        let forbidden = retried_once(
            || {
                runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                async { Err(MusicError::Forbidden) }
            },
            true,
            || false,
        )
        .await;
        assert_eq!(forbidden, Err(MusicError::Forbidden));
        assert_eq!(count(), 1, "only a conflict is retried");
    }

    /// A toggle is not run twice: when the re-read snapshot is already in the wanted state the conflict is a success; and a
    /// caller's own attempt id is never retried (the Bot answers it from the first try, an enqueue's `replayed_item_gone`).
    #[tokio::test]
    async fn a_conflict_is_not_retried_when_it_would_repeat_a_toggle_or_an_attempt() {
        let runs = std::sync::atomic::AtomicUsize::new(0);
        let conflict = || {
            runs.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            async { Err(MusicError::Conflict) }
        };
        assert_eq!(retried_once(conflict, true, || true).await, Ok(()));
        assert_eq!(
            runs.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "already shuffled: no second toggle"
        );
        runs.store(0, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            retried_once(conflict, false, || false).await,
            Err(MusicError::Conflict)
        );
        assert_eq!(
            runs.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "an attempt id is not retried"
        );
    }

    /// `Music::revision` reads the shared snapshot, so a fresh handle sends the revision the dock shows.
    #[test]
    fn a_fresh_handle_carries_the_shared_revision() {
        let mut snap = {
            let s = playing(AppState::default());
            let MusicState::Available(snap) = s.bot_admin.music.get(&LOUNGE).cloned().unwrap()
            else {
                unreachable!()
            };
            snap
        };
        snap.revision = 85;
        assert_eq!(
            request_revision(
                Local::default().revisions.get(&LOUNGE).copied(),
                Some(&snap)
            ),
            85
        );
    }

    /// Root cause of the same bug: every `client.music()` is a handle of its own with no revision noted, so a control sent
    /// revision 0 while the shared player held 85. A control carries the newest revision the shared state holds.
    #[test]
    fn a_control_sends_the_latest_known_revision() {
        let mut s = playing(AppState::default());
        let MusicState::Available(mut snap) = s.bot_admin.music.remove(&LOUNGE).unwrap() else {
            unreachable!()
        };
        snap.revision = 85;
        assert_eq!(request_revision(None, Some(&snap)), 85, "a fresh handle");
        assert_eq!(request_revision(Some(60), Some(&snap)), 85, "a lagging one");
        assert_eq!(request_revision(Some(60), None), 60);
        assert_eq!(request_revision(None, None), 0);
    }

    /// A missing player is permanent: it says so, never "try again".
    #[test]
    fn a_missing_player_is_not_found_not_try_again() {
        assert_eq!(response_error(7), MusicError::NotFound);
        assert_eq!(refusal_error("E_HTTP_404".into()), MusicError::NotFound);
        assert_eq!(refusal_error("E_NOT_FOUND".into()), MusicError::NotFound);
        assert_eq!(
            refusal_error("E_TIMEOUT".into()),
            MusicError::Transport("E_TIMEOUT".into())
        );
        assert_eq!(MusicError::NotFound.toast_key(), "music.error.not-found");
        assert_ne!(
            MusicError::NotFound.toast_key(),
            MusicError::OperationUnavailable.toast_key()
        );
        assert_eq!(MusicError::NotFound.code(), "not-found");
    }

    #[test]
    fn a_refusal_names_the_toast_the_player_shows() {
        assert_eq!(
            MusicError::OperationUnavailable.toast_key(),
            "music.error.operation-unavailable"
        );
        assert_eq!(
            MusicError::Unavailable.toast_key(),
            "music.error.unavailable"
        );
        assert_eq!(MusicError::Forbidden.toast_key(), "music.blocked.dj");
    }

    /// Review of 16c7eafa5: each `client.music()` is a handle of its own, so two reads at once (the dock's first read, a
    /// retry, a hint) can answer out of order; an older snapshot never replaces a newer one held.
    #[test]
    fn an_older_snapshot_never_replaces_a_newer_one() {
        let at = |revision: u64| {
            let MusicState::Available(mut s) = playing(AppState::default())
                .bot_admin
                .music
                .remove(&LOUNGE)
                .unwrap()
            else {
                unreachable!()
            };
            s.revision = revision;
            MusicState::Available(s)
        };
        let mut admin = BotAdminState::default();
        let held = |a: &BotAdminState| a.music[&LOUNGE].clone();
        // Two reads start together (publish count 0); the newer answer lands first.
        merge_music(&mut admin, LOUNGE, at(65), 0);
        merge_music(&mut admin, LOUNGE, at(61), 0);
        assert_eq!(
            held(&admin),
            at(65),
            "the older in-flight answer is dropped"
        );
        // A read started after it (count 1) at a higher revision.
        merge_music(&mut admin, LOUNGE, at(66), 1);
        assert_eq!(held(&admin), at(66));
        merge_music(&mut admin, LOUNGE, MusicState::Unavailable, 1);
        assert_eq!(
            held(&admin),
            MusicState::Unavailable,
            "a failed read still shows"
        );
        merge_music(&mut admin, LOUNGE, at(64), 1);
        assert_eq!(
            held(&admin),
            at(64),
            "after a failure any snapshot is taken"
        );
    }

    /// Round 4 (ruling R6 for a long-lived handle): `Client::follow_player` keeps ONE `Music` for its whole loop. After it
    /// applied 65, a failed read (Unavailable, the retry resumes) and a Bot reset, its read of revision 3 reaches the shared
    /// player and shows: the handle's own revisions never drop a read (`merge_music` alone decides).
    #[test]
    fn one_long_lived_handle_shows_the_bots_state_after_a_reset() {
        let at = |revision: u64| {
            let MusicState::Available(mut s) = playing(AppState::default())
                .bot_admin
                .music
                .remove(&LOUNGE)
                .unwrap()
            else {
                unreachable!()
            };
            s.revision = revision;
            MusicState::Available(s)
        };
        let mut local = Local::default();
        let mut admin = BotAdminState::default();
        // `apply` as the handle runs it: note the read, then merge with the count noted at its start.
        let apply = |local: &mut Local, admin: &mut BotAdminState, revision: u64| {
            let started = admin.music_published.get(&LOUNGE).copied().unwrap_or(0);
            local.note_read(LOUNGE, revision);
            merge_music(admin, LOUNGE, at(revision), started);
        };
        apply(&mut local, &mut admin, 65);
        assert_eq!(admin.music[&LOUNGE], at(65));
        let started = admin.music_published[&LOUNGE];
        merge_music(&mut admin, LOUNGE, MusicState::Unavailable, started);
        apply(&mut local, &mut admin, 3);
        assert_eq!(admin.music[&LOUNGE], at(3), "the reset Bot's state shows");
        assert_eq!(
            local.revisions[&LOUNGE], 3,
            "refresh_now checks the answer against it"
        );
    }

    /// Ruling R6: a Bot whose state was wiped or reinstalled counts its revisions from the start again. A read that started
    /// after the held snapshot landed answers the Bot's state now and replaces it, however low its revision; the player is
    /// never wedged on the old snapshot.
    #[test]
    fn a_fresh_read_after_a_bot_reset_replaces_the_held_snapshot() {
        let at = |revision: u64| {
            let MusicState::Available(mut s) = playing(AppState::default())
                .bot_admin
                .music
                .remove(&LOUNGE)
                .unwrap()
            else {
                unreachable!()
            };
            s.revision = revision;
            MusicState::Available(s)
        };
        let mut admin = BotAdminState::default();
        merge_music(&mut admin, LOUNGE, at(65), 0);
        let started = admin.music_published[&LOUNGE];
        merge_music(&mut admin, LOUNGE, at(3), started);
        assert_eq!(admin.music[&LOUNGE], at(3), "the reset Bot's state shows");
        // An answer that started before that read is still stale against it only by revision: 2 < 3 is dropped.
        merge_music(&mut admin, LOUNGE, at(2), started);
        assert_eq!(admin.music[&LOUNGE], at(3));
    }

    /// The logs carry codes only: a transport refusal's own `E_` code, never a message.
    #[test]
    fn a_failed_read_logs_a_code_only() {
        assert_eq!(MusicError::Stale("secret words".into()).code(), "stale");
        assert_eq!(
            MusicError::Transport("E_TIMEOUT".into()).code(),
            "transport E_TIMEOUT"
        );
        assert_eq!(
            MusicError::Transport("a title the Bot said".into()).code(),
            "transport"
        );
        assert_eq!(
            MusicError::AcceptedUnconfirmed {
                request_id: [1; 16]
            }
            .code(),
            "accepted-unconfirmed"
        );
    }

    const LOUNGE: ChannelId = ChannelId([8; 16]);

    /// This device in the call of the voice channel "Lounge", with the community's pinned Bot in it when `bot_in`.
    fn in_call(bot_in: bool) -> AppState {
        use crate::state::bot::{BotCatalogView, BotStatus, BotStatusState};
        use crate::state::voice::{VoiceCall, VoiceParticipant};
        let (community, bot) = (CommunityId([7; 16]), UserId([9; 16]));
        let mut s = AppState::default();
        s.channels.push(crate::state::channels::Channel {
            id: LOUNGE,
            community_id: community,
            kind: 1,
            mode: 0,
            name: String::new(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: Default::default(),
            private: false,
        });
        s.bot.catalogs.insert(
            community,
            BotCatalogView {
                revision: 1,
                commands: Vec::new(),
                status: BotStatus {
                    state: BotStatusState::Ready,
                    since: None,
                },
                bot_channels: None,
                bot_user: Some(bot),
                fingerprint: None,
            },
        );
        let participant = |user: [u8; 16], own: bool| VoiceParticipant {
            user_id: UserId(user),
            device_id: crate::state::DeviceId(user),
            flags: 0,
            own,
        };
        let mut participants = vec![participant([1; 16], true)];
        if bot_in {
            participants.push(participant(bot.0, false));
        }
        s.voice.calls.insert(
            LOUNGE,
            VoiceCall {
                call_id: [3; 16],
                participants,
            },
        );
        s.voice.call.phase = crate::calls::CallPhase::In;
        s.voice.call.channel = Some(LOUNGE);
        s
    }

    fn playing(mut s: AppState) -> AppState {
        s.bot_admin.music.insert(
            LOUNGE,
            MusicState::Available(MusicSnapshot {
                revision: 3,
                track: Some(crate::state::bot_admin::MusicTrack {
                    id: "a".repeat(32),
                    title: String::new(),
                    artist: String::new(),
                    album: None,
                    duration_ms: 30_000,
                    requester: None,
                }),
                queue: Vec::new(),
                queue_total: None,
                position_ms: 0,
                volume: 100,
                paused: false,
                shuffle: false,
                repeat: Repeat::Off,
                can_control: true,
                clock: None,
            }),
        );
        s
    }

    /// The retry loop over `states`, its reads counted.
    fn retrying(
        states: tokio::sync::watch::Receiver<Arc<AppState>>,
    ) -> (
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        retrying_with(states, ReadOutcome::Retry)
    }

    /// [`retrying`] whose every read ends as `outcome`.
    fn retrying_with(
        states: tokio::sync::watch::Receiver<Arc<AppState>>,
        outcome: ReadOutcome,
    ) -> (
        Arc<std::sync::atomic::AtomicUsize>,
        tokio::task::JoinHandle<()>,
    ) {
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = reads.clone();
        let task = tokio::spawn(retry_loop(states, LOUNGE, move || {
            counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::future::ready(outcome)
        }));
        (reads, task)
    }

    async fn after(d: std::time::Duration) {
        tokio::time::advance(d).await;
        for _ in 0..8 {
            tokio::task::yield_now().await;
        }
    }

    fn count(reads: &std::sync::atomic::AtomicUsize) -> usize {
        reads.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Live bug (alpha.9): the Bot in this device's call, its player unavailable: read again after 1 s, the wait doubling
    /// to 30 s; a player that was read is not read again; one whose read fails starts again from 1 s.
    #[tokio::test(start_paused = true)]
    async fn an_unavailable_player_is_read_again_with_backoff_while_the_bot_is_in_the_call() {
        use std::time::Duration;
        let mut unavailable = in_call(true);
        unavailable
            .bot_admin
            .music
            .insert(LOUNGE, MusicState::Unavailable);
        let (tx, rx) = tokio::sync::watch::channel(Arc::new(unavailable.clone()));
        let (reads, task) = retrying(rx);
        after(Duration::ZERO).await;
        assert_eq!(
            count(&reads),
            0,
            "the dock's own first read is not repeated"
        );
        let mut expected = 0;
        for wait in [1, 2, 4, 8, 16, 30, 30] {
            after(Duration::from_millis(wait * 1000 - 1)).await;
            assert_eq!(count(&reads), expected, "not before {wait} s");
            after(Duration::from_millis(1)).await;
            expected += 1;
            assert_eq!(count(&reads), expected, "after {wait} s");
        }
        // A read shows the track: nothing more is read, however long it plays.
        tx.send(Arc::new(playing(in_call(true)))).unwrap();
        after(Duration::from_secs(120)).await;
        assert_eq!(count(&reads), expected);
        // It becomes unavailable again: the wait starts at 1 s.
        tx.send(Arc::new(unavailable)).unwrap();
        after(Duration::ZERO).await;
        after(Duration::from_secs(1)).await;
        assert_eq!(count(&reads), expected + 1);
        assert!(!task.is_finished());
        // The Bot leaves the call: the loop ends.
        tx.send(Arc::new(in_call(false))).unwrap();
        after(Duration::from_secs(60)).await;
        assert!(task.is_finished());
        assert_eq!(count(&reads), expected + 1);
    }

    /// A player the Bot answered `NotFound` for is permanent: not read again until a snapshot arrives; then the back-off
    /// starts again at 1 s.
    #[tokio::test(start_paused = true)]
    async fn a_not_found_player_is_not_read_again_until_a_snapshot_or_rejoin() {
        use std::time::Duration;
        let mut unavailable = in_call(true);
        unavailable
            .bot_admin
            .music
            .insert(LOUNGE, MusicState::Unavailable);
        let (tx, rx) = tokio::sync::watch::channel(Arc::new(unavailable.clone()));
        let (reads, task) = retrying_with(rx, ReadOutcome::Permanent);
        after(Duration::ZERO).await;
        after(Duration::from_secs(1)).await;
        assert_eq!(count(&reads), 1);
        after(Duration::from_secs(120)).await;
        assert_eq!(count(&reads), 1, "parked");
        // A snapshot arrives, then the player is unavailable again: the back-off starts at 1 s.
        tx.send(Arc::new(playing(in_call(true)))).unwrap();
        after(Duration::ZERO).await;
        tx.send(Arc::new(unavailable)).unwrap();
        after(Duration::ZERO).await;
        after(Duration::from_secs(1)).await;
        assert_eq!(count(&reads), 2);
        // Parked again; the Bot leaving the call ends the loop.
        tx.send(Arc::new(in_call(false))).unwrap();
        after(Duration::from_secs(60)).await;
        assert!(task.is_finished());
    }

    /// Final review client-rest-M1: the Bot plays again and its hint is read, but that read fails for a moment. Nobody else
    /// reads the player then, so the parked loop does. It does after a reconnect too, as a hint may have been missed.
    #[tokio::test(start_paused = true)]
    async fn a_parked_player_is_read_again_after_a_hints_read_failed_or_a_reconnect() {
        use std::time::Duration;
        let mut state = in_call(true);
        merge_music(&mut state.bot_admin, LOUNGE, MusicState::Unavailable, 0);
        let (tx, rx) = tokio::sync::watch::channel(Arc::new(state.clone()));
        let (reads, task) = retrying_with(rx, ReadOutcome::Permanent);
        after(Duration::ZERO).await;
        after(Duration::from_secs(1)).await;
        assert_eq!(count(&reads), 1);
        // Another change of the state is no reason to read.
        state.bot_admin.music_watched.insert(LOUNGE);
        tx.send(Arc::new(state.clone())).unwrap();
        after(Duration::from_secs(120)).await;
        assert_eq!(count(&reads), 1, "parked");

        merge_music(&mut state.bot_admin, LOUNGE, MusicState::Unavailable, 1);
        tx.send(Arc::new(state.clone())).unwrap();
        after(Duration::ZERO).await;
        after(Duration::from_secs(1)).await;
        assert_eq!(count(&reads), 2, "the hint's read failed");
        after(Duration::from_secs(120)).await;
        assert_eq!(count(&reads), 2, "one answer parks it again");

        state.connection.readies += 1;
        tx.send(Arc::new(state)).unwrap();
        after(Duration::ZERO).await;
        after(Duration::from_secs(1)).await;
        assert_eq!(count(&reads), 3, "reconnected");
        assert!(!task.is_finished());
    }

    #[test]
    fn refresh_maps_not_found_to_permanent() {
        assert_eq!(
            read_outcome(&Err(MusicError::NotFound)),
            ReadOutcome::Permanent
        );
        assert_eq!(
            read_outcome(&Err(MusicError::Unavailable)),
            ReadOutcome::Retry
        );
        assert_eq!(read_outcome(&Ok(())), ReadOutcome::Retry);
    }

    /// Review of 16c7eafa5: an idle Bot's player (read, no track) is kept current by the Bot's hints; it is not polled.
    #[tokio::test(start_paused = true)]
    async fn an_idle_bot_is_not_polled() {
        let mut idle = playing(in_call(true));
        if let Some(MusicState::Available(s)) = idle.bot_admin.music.get_mut(&LOUNGE) {
            s.track = None;
        }
        let (_tx, rx) = tokio::sync::watch::channel(Arc::new(idle));
        let (reads, task) = retrying(rx);
        after(std::time::Duration::ZERO).await;
        for _ in 0..20 {
            after(std::time::Duration::from_secs(30)).await;
        }
        assert_eq!(count(&reads), 0);
        assert!(!task.is_finished(), "it waits for the state to change");
    }

    /// Review of 16c7eafa5: dropping the [`PlayerRetry`] (the dock's feed went) ends the task, mid-wait included.
    #[tokio::test(start_paused = true)]
    async fn dropping_the_retry_ends_its_task() {
        let mut unavailable = in_call(true);
        unavailable
            .bot_admin
            .music
            .insert(LOUNGE, MusicState::Unavailable);
        let (_tx, rx) = tokio::sync::watch::channel(Arc::new(unavailable));
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = reads.clone();
        let (held, stop) = oneshot::channel();
        let retry = PlayerRetry { _stop: held };
        let task = tokio::spawn(retry_task(
            rx,
            LOUNGE,
            move || {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                std::future::ready(ReadOutcome::Retry)
            },
            stop,
        ));
        after(std::time::Duration::ZERO).await;
        after(std::time::Duration::from_secs(1)).await;
        assert_eq!(count(&reads), 1);
        assert!(!task.is_finished());
        drop(retry);
        after(std::time::Duration::ZERO).await;
        assert!(task.is_finished(), "the task ends with its handle");
        after(std::time::Duration::from_secs(120)).await;
        assert_eq!(count(&reads), 1, "no read after the drop");
    }

    /// Leaving the call (or a call without the Bot) reads nothing and ends the loop.
    #[tokio::test(start_paused = true)]
    async fn no_read_without_the_bot_in_this_devices_call() {
        let (_tx, rx) = tokio::sync::watch::channel(Arc::new(in_call(false)));
        let (reads, task) = retrying(rx);
        after(std::time::Duration::from_secs(5)).await;
        assert!(task.is_finished());
        assert_eq!(count(&reads), 0);
        let mut left = in_call(true);
        left.voice.call.phase = crate::calls::CallPhase::Idle;
        let (tx, rx) = tokio::sync::watch::channel(Arc::new(in_call(true)));
        let (reads, task) = retrying(rx);
        after(std::time::Duration::from_millis(500)).await;
        tx.send(Arc::new(left)).unwrap();
        after(std::time::Duration::from_secs(5)).await;
        assert!(task.is_finished());
        assert_eq!(count(&reads), 0);
    }
}
