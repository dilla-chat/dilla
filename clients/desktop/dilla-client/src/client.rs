//! A running headless client for one instance: the store (Task 6), the HTTP transport (Task 7) and the gateway (Task 8)
//! brought together by the sync engine ([`crate::sync`]), on its own tokio runtime. The UI observes [`AppState`]
//! through [`Client::state`] and acts through the methods here; each action answers on a oneshot so the UI never waits
//! on the network.
//!
//! What the worker's controller (`packages/client-core/src/worker/controller.ts`) does around the engine, narrowed to
//! this task: on every ready the communities, channels and members are read again and the expected groups handed to the
//! engine; every group change re-reads that channel's timeline and the badges; a focused channel is marked read as it
//! changes; a refusal moves the account to its revoked, factor-setup or version-refused phase.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use tokio::sync::{mpsc, oneshot, watch};

use crate::account::Upkeep;
use crate::auth::AuthToken;
use crate::features::signup::ACCOUNT_SENT_KEY;
use crate::features::{Area, stored};
use crate::gateway::frames::Frame;
use crate::gateway::{GatewayOptions, Refusal, WsGateway};
use crate::http::ReqwestHttp;
use crate::prefs::Prefs;
use crate::read_order::ReadOrder;
use crate::seams::{Gateway, InstanceConfig, Keychain};
use crate::state::channels::{
    channel_group, channel_group_state, decode_channels, decode_communities,
};
use crate::state::dms::{decode_opt_ins, queued_opt_in};
use crate::state::members::decode_members;
use crate::state::messages::{TimelineItem, TimelineItemState, TimelineUnavailable};
use crate::state::messages::{build_timeline, decode_outbox, decode_timeline};
use crate::state::removed::{REMOVALS_MAX, SelfRemoved, notices};
use crate::state::unread::{build_badges, decode_activity};
use crate::state::{
    AccountFailure, AccountPhase, AppState, Channel, ChannelId, CommunityId, ConnectionStatus,
    DeviceId, DividerKey, Ended, GroupId, MessageId, TIMELINE_PAGE, UserId,
};
use crate::store::{StoreError, open_store};
use crate::sync::api::{Api, CoreHandle, Identity, SHORT_WAIT, SessionError, try_core, with_core};
use crate::sync::removals::FeedFailure;
use crate::sync::requests::{SocketRequests, spread};
use crate::sync::{
    ConnectionEvent, Engine, ExpectedGroup, GroupRow, Membership, RemovalsOwed, SyncHooks,
};

/// A name an error carries for the screen: its debug print gives the length only.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ScreenName(pub String);

impl std::fmt::Debug for ScreenName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        crate::state::Redacted(&self.0).fmt(f)
    }
}

/// Why a client action failed.
#[derive(Debug, Clone, thiserror::Error)]
pub enum ClientError {
    #[error("the local store did not open: {0}")]
    Store(String),
    /// The store holds no finished sign-up or sign-in (identity phase 2).
    #[error("this instance has no signed-in account on this device")]
    NoIdentity,
    /// The instance no longer accepts this device: sign in again.
    #[error("the session was revoked")]
    Revoked,
    /// The instance no longer accepts this device because the account was deleted. The name is for the screen, never for a
    /// log.
    #[error("the account was deleted")]
    AccountDeleted { username: ScreenName },
    /// The instance was restored from a backup and does not know this device ([`AccountFailure::ServerRestored`]).
    #[error("the server was restored from a backup and does not know this device")]
    ServerRestored,
    /// The account owes a second factor.
    #[error("the account owes a second factor")]
    FactorRequired,
    #[error("the instance could not be reached: {0}")]
    Network(String),
    /// A sync step refused, with its stable code (E_COMMIT_REQUIRED, E_CHANNEL_GONE, a core code, ...).
    #[error("{0}")]
    Sync(String),
    #[error("no such channel")]
    UnknownChannel,
    #[error("the client is stopped")]
    Stopped,
    #[error("the client runtime failed: {0}")]
    Runtime(String),
}

impl ClientError {
    /// A stable code for a log line: a sync step's `E_*` code, else the variant's label. Never the text (a network
    /// error or a runtime error can carry an address or an OS message).
    pub fn code(&self) -> &str {
        match self {
            Self::Sync(code) if code.starts_with("E_") => code
                .split(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
                .next()
                .unwrap_or("sync"),
            Self::Sync(_) => "sync",
            Self::Network(_) => "network",
            Self::Revoked => "revoked",
            Self::ServerRestored => "server_restored",
            Self::AccountDeleted { .. } => "account_deleted",
            Self::Stopped => "stopped",
            Self::Store(_) => "store",
            Self::NoIdentity => "no_identity",
            Self::FactorRequired => "factor_required",
            Self::UnknownChannel => "unknown_channel",
            Self::Runtime(_) => "runtime",
        }
    }
}

impl From<StoreError> for ClientError {
    fn from(e: StoreError) -> Self {
        Self::Store(e.to_string())
    }
}

impl From<crate::sync::SyncError> for ClientError {
    fn from(e: crate::sync::SyncError) -> Self {
        match e {
            crate::sync::SyncError::Stopped => Self::Stopped,
            crate::sync::SyncError::Api(a) if a.status == 0 && a.code == "E_NETWORK" => {
                Self::Network(a.detail)
            }
            other => Self::Sync(other.code()),
        }
    }
}

thread_local! {
    /// Set while [`waited`] runs its `start`.
    static WAITING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `start` (a dialog's submit) so that every client action it spawns runs inside
/// [`crate::sync::requests::DIALOG_WAIT`]'s scope: a socket request of that action fails `E_NETWORK` if the socket did
/// not take it within [`crate::sync::requests::UNSENT_DEADLINE`] (a dialog then says the server could not be reached
/// instead of spinning on a reconnecting socket).
pub fn waited<T>(start: impl FnOnce() -> T) -> T {
    /// Puts the flag back as it was when `start` ends, an unwinding one included.
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            WAITING.with(|w| w.set(self.0));
        }
    }
    let _restore = Restore(WAITING.with(|w| w.replace(true)));
    start()
}

/// `f`, inside [`crate::sync::requests::DIALOG_WAIT`]'s scope when it is spawned inside [`waited`]. Read on the spawning
/// thread, so it is called where the spawn is made.
///
/// `f` lies on the heap from here on. Every layer around a command ([`guarded`], the task) would hold the whole of it on
/// the stack once more: opening a channel took 1.5 of a thread's 2 MiB that way, before any of its own work.
fn dialog_scoped<F: std::future::Future>(f: F) -> impl std::future::Future<Output = F::Output> {
    let f = Box::pin(f);
    let waited = WAITING.with(std::cell::Cell::get);
    async move {
        if waited {
            crate::sync::requests::DIALOG_WAIT.scope((), f).await
        } else {
            f.await
        }
    }
}

pub(crate) fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// What the publisher is told.
enum Update {
    Group([u8; 16]),
    Membership([u8; 16], Membership),
    Connection(ConnectionEvent),
    FactorRequired,
    /// A re-establishment of a refused session ended.
    Renewed(Renewal),
    Structure,
    /// `community_changed` (op 54) named this community: the structure is read again, and only this community's privacy.
    StructureOf(CommunityId),
    /// Structure read `seq` failed with `error`: the privacy it was to read (`None`: every community's) is owed again, and
    /// the read is tried again on a backoff ([`StructureRetry`]).
    StructureFailed(u64, Option<HashSet<CommunityId>>, StructureError),
    /// The backoff after a failed structure read is over: the read is tried again if none has landed since.
    StructureRetry(u64),
    /// A leave or delete of this community went through ([`Inner::list_written`]).
    ListWritten(CommunityId),
    /// A structure read ended: its start's number ([`ReadOrder::start`]) and what it read.
    Loaded(u64, Box<Loaded>),
    Focus(Option<ChannelId>),
    MarkRead(ChannelId, oneshot::Sender<Result<(), ClientError>>),
    /// "Mark unread" ([`Client::mark_unread`]): the channel's marker goes to just before the sequence number, and the
    /// auto-read waits until focus moves.
    MarkUnread(ChannelId, u64, oneshot::Sender<Result<(), ClientError>>),
    /// "Load earlier" ([`Client::load_earlier`]): an open channel's page grows by [`TIMELINE_PAGE`]; answered once the
    /// longer timeline is published.
    LoadEarlier(ChannelId, oneshot::Sender<Result<(), ClientError>>),
    /// A view shows the conversation ([`Client::open_page`]): its page starts at [`TIMELINE_PAGE`].
    PageOpened(ChannelId),
    /// A view no longer shows it ([`Client::close_page`]).
    PageClosed(ChannelId),
    /// An area's change to its own slice ([`Inner::publish`]).
    Apply(Box<dyn FnOnce(&mut AppState) + Send>),
    /// A local write of the communities or channels the instance took ([`Inner::publish_written`]): a structure read
    /// started before it is not applied over it. Answered once the snapshot carrying it is published.
    Written(
        Box<dyn FnOnce(&mut AppState) + Send>,
        oneshot::Sender<Result<(), ClientError>>,
    ),
    /// [`Update::Apply`] answered once the snapshot carrying it is published ([`Inner::publish_settled`]).
    ApplyPublished(
        Box<dyn FnOnce(&mut AppState) + Send>,
        oneshot::Sender<Result<(), ClientError>>,
    ),
    /// The account's second factor was set up ([`Client::factor_completed`]).
    FactorCompleted,
    /// The instance's answer to the factor read [`Client::factor_completed`] starts: whether a factor is still owed.
    FactorChecked(bool),
    /// The lists as the last start read them, to name things until this one has read its own ([`crate::kept`]).
    Kept(Box<crate::kept::Lists>),
    /// A structure read under way found these channels in a server's list ([`RemovalGate::listed`]).
    Listed(u64, Vec<ChannelId>),
    /// A job of the engine or an action panicked without poisoning the core: the client fails, as for a poisoned core.
    Panicked,
    /// The reads of the removal feeds of ready `generation` have ended; the answers are the groups whose feed is still
    /// unread (the open channel's was told of at once, [`Update::RemovalsUnread`]).
    RemovalsRead {
        generation: u64,
        answers: FeedAnswers,
    },
    /// A group's removal feed was read to its end, and whether that let the group go: it was held or waited until now
    /// ([`SyncHooks::removals_read`]).
    RemovalsCleared([u8; 16], bool),
    /// A group's removal feed could not be read on an apply, and why ([`SyncHooks::removals_unread`]): held back, and
    /// retried unless it failed for good.
    RemovalsUnread([u8; 16], FeedFailure),
    /// A retry of `groups`' feeds ended; the answers are those still unread.
    RemovalsRetried {
        groups: Vec<[u8; 16]>,
        answers: FeedAnswers,
    },
    /// The refreshed own device list leaves this device out (controller.ts `refreshOwnDeviceList` `!listed`): revoked.
    Unlisted,
    /// A session established again over HTTP met an instance that fails the signer pin ([`Api::on_pin_refused`]).
    SignerPinRefused,
    /// The instance refused this device as an HTTP call established its session again ([`Api::on_device_refused`]).
    DeviceRefused,
    /// Feature `testing` ([`Client::hold_publisher`]): the publisher waits here until the sender answers or drops.
    #[cfg(feature = "testing")]
    Hold(oneshot::Receiver<()>),
}

impl Update {
    /// Whether what an earlier update of the same turn would show may be over with this one: newer lists, or the end of
    /// the account here.
    fn outranks(&self) -> bool {
        matches!(
            self,
            Update::Loaded(..)
                | Update::Unlisted
                | Update::SignerPinRefused
                | Update::FactorRequired
                | Update::Renewed(..)
                | Update::Panicked
                | Update::Connection(ConnectionEvent::Refused(..))
        )
    }
}

/// The client's Api (`Client::start` builds it here, and so do the client's own tests, re-review N3): every refused call
/// is recorded in the diagnostics, an `E_FACTOR_REQUIRED` refusal moves the account to factor setup, and an HTTP
/// signer-pin refusal fails it closed.
fn client_api(
    http: ReqwestHttp,
    socket: Arc<SocketRequests>,
    auth: AuthToken,
    core: CoreHandle,
    updates: &mpsc::UnboundedSender<Update>,
) -> Arc<Api> {
    let refusals = updates.clone();
    // Every refused Api call is recorded in the diagnostics (Task 24: controller.ts `recordError`).
    let refused_errors = updates.clone();
    let api = Arc::new(Api::new(
        http,
        socket,
        auth,
        core,
        Arc::new(move |code: &str| {
            if first_in_structure_read(code) {
                let _ = refused_errors.send(Update::Apply(Box::new(
                    crate::features::diagnostics::error_update(code),
                )));
            }
            refusal_recorded(code);
            if code == "E_FACTOR_REQUIRED" {
                let _ = refusals.send(Update::FactorRequired);
            }
        }),
    ));
    // Final review I1: an HTTP signer-pin refusal fails the account closed.
    api.on_pin_refused(pin_refusal_hook(updates.clone()));
    let refused_device = updates.clone();
    api.on_device_refused(Arc::new(move || {
        let _ = refused_device.send(Update::DeviceRefused);
    }));
    api
}

/// The hook the client gives its Api for an HTTP signer-pin refusal: the publisher fails the account closed.
fn pin_refusal_hook(updates: mpsc::UnboundedSender<Update>) -> crate::sync::api::PinRefusedHook {
    Arc::new(move || {
        let _ = updates.send(Update::SignerPinRefused);
    })
}

struct Loaded {
    communities: Vec<crate::state::Community>,
    channels: Vec<Channel>,
    members: HashMap<CommunityId, Vec<crate::state::Member>>,
    /// The channels each community's `@everyone` overwrite hides, for a community whose roles and overwrites were read
    /// (a refused or failed read leaves the community out: its channels keep what the list showed).
    private: HashMap<CommunityId, HashSet<ChannelId>>,
    /// The communities whose roles or overwrites read failed for now (no answer, a 429, a 5xx): owed again, with a retry,
    /// although the rest of the read lands. A refused one (a 4xx) is not here: it waits for the next ready or op 54.
    unread: HashSet<CommunityId>,
    /// The communities this read was asked to read privacy for (`None`: every one), so a read that does not land can
    /// give them back ([`Publisher::privacy_unread`]).
    due: Option<HashSet<CommunityId>>,
}

/// Sets `private` on the loaded channels: from this read where it succeeded, else what `before` held for the channel.
/// Answers the channels for which neither says anything ([`AppState::private_unread`]).
fn carry_private(before: &AppState, loaded: &mut Loaded) -> HashSet<ChannelId> {
    let mut unread = HashSet::new();
    for c in &mut loaded.channels {
        let known = before.channels.iter().find(|b| b.id == c.id);
        let known = known.filter(|b| !before.private_unread.contains(&b.id));
        c.private = match (loaded.private.get(&c.community_id), known) {
            (Some(hidden), _) => hidden.contains(&c.id),
            (None, Some(b)) => b.private,
            (None, None) => !unread.insert(c.id),
        };
    }
    unread
}

/// The engine's hooks: each only queues an update for the publisher, or hands an area its frame.
struct Hooks {
    tx: mpsc::UnboundedSender<Update>,
    /// The client, set once it is built (the engine, and so these hooks, come first). Weak: the client owns the engine.
    inner: Arc<OnceLock<Weak<Inner>>>,
}

/// What the account record's sync ([`crate::account::sync::SyncEngine`]) tells the client a fetched section changed,
/// handed to the sync area's worker ([`crate::features::sync::on_applied`]): synced settings are applied, and the
/// badges, the block list or the trust slice are read again.
pub(crate) struct AccountSyncSink {
    inner: Weak<Inner>,
}

impl AccountSyncSink {
    pub(crate) fn new(inner: &Arc<Inner>) -> Self {
        Self {
            inner: Arc::downgrade(inner),
        }
    }
}

impl crate::account::sync::SyncSink for AccountSyncSink {
    fn applied(&self, kind: u8, changed: &[u8]) {
        if let Some(inner) = self.inner.upgrade() {
            crate::features::sync::on_applied(&inner, kind, changed.to_vec());
        }
    }

    fn seed(&self, core: &mut dilla_core::client::ClientCore) -> Result<(), String> {
        match self.inner.upgrade() {
            Some(inner) => crate::features::sync::seed_once(&inner, core),
            None => Ok(()),
        }
    }
}

/// What the history archive's restore ([`crate::account::archive::run_restore`]) needs of the client: the groups this
/// device holds, every group's timeline read again once restored rows were stored, and the app state's restore slice.
pub(crate) struct RestoreTo {
    inner: Weak<Inner>,
}

impl RestoreTo {
    pub(crate) fn new(inner: &Arc<Inner>) -> Self {
        Self {
            inner: Arc::downgrade(inner),
        }
    }
}

/// How a join of the restore's join pass ended, from the engine's error.
fn joined_of(e: &crate::sync::SyncError) -> crate::account::restore_join::Joined {
    use crate::account::restore_join::{DEFAULT_RETRY, Joined};
    match e {
        crate::sync::SyncError::ChannelGone => Joined::Dropped,
        _ => match e.api() {
            Some(a) if a.status == 429 => Joined::RetryAfter(
                a.retry_after_ms
                    .map_or(DEFAULT_RETRY, std::time::Duration::from_millis),
            ),
            // The user may not read the channel (any more): the instance answers a device its ACL does not admit `404
            // E_NOT_FOUND` on the GroupInfo read and the commit alike (it never says that the group exists), a closed
            // group is gone, and a 403 or a refused rejoin is final too.
            Some(a)
                if a.is(404, "E_NOT_FOUND")
                    || a.code == "E_GROUP_CLOSED"
                    || a.status == 403
                    || a.code == "E_FORBIDDEN"
                    || a.code == "E_NOT_MEMBER" =>
            {
                Joined::Dropped
            }
            _ => Joined::Failed,
        },
    }
}

/// The join pass of a restore (protocol/06 § Restore, "Joining for waiting entries"): the channels this device holds,
/// what a channel is (the structure's text channels, the DM list's DMs), and joins of the group the instance already
/// names, never registering one.
#[async_trait::async_trait]
impl crate::account::restore_join::JoinPort for RestoreTo {
    async fn held_channels(&self, read_lists: bool) -> std::collections::BTreeSet<[u8; 16]> {
        let Some(inner) = self.inner.upgrade() else {
            return std::collections::BTreeSet::new();
        };
        // The DM list once a run (the pass asks at its first): a DM this device has not listed yet is then known, with
        // its group. Later DM list reads come from the client's own events, never from a wake of the restore.
        // The list only: nothing is joined here (the DM list's own reload opens every DM it knows a group of), so every
        // join of the restore goes through the pass.
        if read_lists && let Err(e) = crate::features::dms::reload_list(&inner).await {
            log::debug!("restore: the DM list was not read ({})", e.code());
        }
        let engine = inner.engine().clone();
        drop(inner);
        engine
            .groups()
            .await
            .into_iter()
            .filter(|g| g.kind == 0 && matches!(g.state, 2 | 3))
            .map(|g| g.target_id)
            .collect()
    }

    async fn target(&self, channel: [u8; 16]) -> crate::account::restore_join::Target {
        use crate::account::restore_join::Target;
        let Some(inner) = self.inner.upgrade() else {
            return Target::Unknown;
        };
        let listed = inner
            .state
            .borrow()
            .channel(ChannelId(channel))
            .map(crate::state::Channel::is_text);
        match listed {
            Some(true) => Target::Text,
            Some(false) => Target::NoHistory,
            None if crate::features::dms::is_dm(&inner, channel).await => Target::Dm,
            None => Target::Unknown,
        }
    }

    async fn join(
        &self,
        channel: [u8; 16],
        target: crate::account::restore_join::Target,
    ) -> crate::account::restore_join::Joined {
        use crate::account::restore_join::{Joined, Target};
        let Some(inner) = self.inner.upgrade() else {
            return Joined::Failed;
        };
        let joined = match target {
            Target::Dm => crate::features::dms::join_existing(&inner, channel).await,
            Target::Text => inner.join_existing(ChannelId(channel)).await,
            Target::NoHistory | Target::Unknown => return Joined::Failed,
        };
        // The pass logs its outcomes once, as codes: nothing per channel here.
        match joined {
            Ok(Some(_)) => Joined::Joined,
            Ok(None) => Joined::NoGroup,
            Err(e) => joined_of(&e),
        }
    }

    fn joining(&self, left: u32) {
        if let Some(inner) = self.inner.upgrade() {
            inner.publish(move |s| s.restore_joining = left);
        }
    }
}

#[async_trait::async_trait]
impl crate::account::archive::RestoreSink for RestoreTo {
    async fn groups(&self) -> std::collections::BTreeSet<[u8; 16]> {
        let Some(inner) = self.inner.upgrade() else {
            return std::collections::BTreeSet::new();
        };
        let engine = inner.engine().clone();
        drop(inner);
        engine
            .groups()
            .await
            .into_iter()
            .map(|g| g.group_id)
            .collect()
    }

    async fn restored(&self) {
        let Some(inner) = self.inner.upgrade() else {
            return;
        };
        for row in inner.engine().groups().await {
            inner.reread(row.group_id);
        }
    }

    fn publish(&self, state: crate::state::restore::RestoreState) {
        if let Some(inner) = self.inner.upgrade() {
            inner.publish(move |s| s.restore = state);
        }
    }

    fn ended(&self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.upkeep.restore_ran();
        }
    }
}

impl SyncHooks for Hooks {
    fn group_changed(&self, group: [u8; 16]) {
        let _ = self.tx.send(Update::Group(group));
        // A restore whose chunks wait for a group this device did not hold looks again (Part C wave 3).
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            inner.upkeep.restore_nudge();
        }
        // A group seen for the first time may be the channel a synced mute waits for.
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::sync::group_seen(&inner, group);
            // A share waiting for its type 7 to be stored looks at the outbox again (Part C wave 4).
            inner.sharer.group_changed();
            // A type 7 naming this device may have landed (or been released by a trust pass): the joiner looks.
            crate::features::history::receive::on_group_changed(&inner, group);
            // Wire 9: an apply may have queued avatar changes (records, requests, answers).
            crate::features::avatars::runtime::on_group_changed(&inner);
            // A deletion of this account's own message may have been applied: its files leave the server.
            crate::features::purge::on_group_changed(&inner);
            // A file of a message that arrived, or that the feed names, may have been removed.
            crate::features::removed_files::on_group_changed(&inner, group);
        }
    }
    fn account_changed(&self, kind: u8, version: u64) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            if kind == crate::gateway::frames::ACCOUNT_CHANGED_SIGN_IN {
                crate::features::factors::on_changed(&inner);
            } else if kind == crate::gateway::frames::ACCOUNT_CHANGED_OWN_LIST {
                // The own list first (once per version), then the backup index (protocol/02 § Control).
                inner.upkeep.own_list_changed(version, true);
            } else {
                inner.upkeep.sync_fetch();
            }
        }
    }
    fn lists_taken(&self, users: &std::collections::HashSet<[u8; 16]>) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::history::share::on_lists_taken(&inner, users);
        }
    }
    fn own_list_cached(&self, version: u64) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            inner.upkeep.own_list_changed(version, false);
        }
    }
    fn history_wanted(&self, wanted: crate::gateway::frames::HistoryWantedFrame) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::history::share::on_wanted(&inner, wanted);
        }
    }
    fn membership(&self, group: [u8; 16], status: Membership) {
        let _ = self.tx.send(Update::Membership(group, status));
        // A group this device is in again (a rejoin) gets the synced mutes the core kept for it.
        if status == Membership::Member
            && let Some(inner) = self.inner.get().and_then(Weak::upgrade)
        {
            crate::features::sync::group_joined(&inner);
            // And what was refused it as an outsider is asked for again: its deleted messages' files.
            crate::features::purge::on_back_in(&inner, group);
            crate::features::moderation::files::on_back_in(&inner, group);
        }
    }
    fn trust_changed(&self) {
        // Records and edits of an assets group may wait for just the list that came.
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::soundboard::on_lists_changed(&inner);
        }
    }
    fn connection(&self, event: ConnectionEvent) {
        // Task 20: the Bot area's connect hooks (catalog sync and Bot user lookup on ready, secrets dropped on a refusal).
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::bot::on_connection(&inner, &event);
            // controller.ts: every ready reads the account's presence choice (the user panel's status).
            if matches!(event, ConnectionEvent::Ready(_)) {
                inner.presence_reads.ready();
                crate::features::profile::refresh_presence_choice(&inner);
                inner.once_lists_are_read(|inner| {
                    // The soundboard: every community's assets group and reference list are reconciled again.
                    crate::features::soundboard::on_ready(inner);
                    // Wire 9: the own picture's record resent where owed, restored when none is held; lists read again.
                    crate::features::avatars::runtime::on_ready(inner);
                    // Part C wave 4: the history requests raised while this device was away.
                    crate::features::history::share::on_ready(inner);
                    // And the shared histories whose import may pass now.
                    crate::features::history::receive::on_ready(inner);
                    // Deleted messages whose files the server still holds.
                    crate::features::purge::on_ready(inner);
                });
            }
        }
        let _ = self.tx.send(Update::Connection(event));
    }
    fn community_changed(&self, community: [u8; 16]) {
        let _ = self.tx.send(Update::StructureOf(CommunityId(community)));
        // The soundboard: the references (and so the catalog) may have changed; the community is reconciled again.
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::soundboard::on_community_changed(&inner, Some(CommunityId(community)));
            // This person's timeout may be over: what it held back of the call state goes out.
            crate::features::share_quality::on_community_changed(&inner, CommunityId(community));
        }
        // Batch 4: a moderator's mute or deafen nudges the community (op 54); the moderation list is read again
        // (R9: never from op 50's bits).
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            let moderation = crate::features::voice_moderation::VoiceModeration::new(inner.clone());
            drop(inner.spawn(async move {
                let _ = moderation.load(crate::state::CommunityId(community)).await;
                Ok::<(), ClientError>(())
            }));
            // The releases setting moved (the instance sends op 54 after its PUT commits): read it again.
            let reading = inner.clone();
            drop(inner.spawn(async move {
                let _ = crate::features::server_admin::reload_releases(
                    &reading,
                    crate::state::CommunityId(community),
                )
                .await;
                Ok::<(), ClientError>(())
            }));
            // The AFK settings moved (the instance sends op 54 after `PUT …/afk/settings` commits, Task 7 alpha.36): a held
            // AFK snapshot is read again, so the AFK page shows the new timeout. A snapshot never read is not: the page
            // reads it when it opens.
            if inner
                .snapshot()
                .ring
                .afk
                .contains_key(&crate::state::CommunityId(community))
            {
                drop(crate::features::ring::read_afk(
                    &inner,
                    crate::state::CommunityId(community),
                    true,
                ));
            }
            // op 54 also says the Bot channels changed (a releases turn-on marks its channel): the Bot catalog of the named
            // community is read again when it has a Bot, coalesced so a storm of notices adds one read. A community without
            // a Bot (or whose catalog was not read yet: the ready read covers it) is not read.
            let community = crate::state::CommunityId(community);
            let has_bot = inner
                .snapshot()
                .bot
                .catalogs
                .get(&community)
                .is_some_and(|k| k.status.state != crate::state::bot::BotStatusState::Absent);
            if has_bot {
                let reading = inner.clone();
                drop(inner.spawn(async move {
                    if let Err(r) = crate::features::bot::Bot::of(&reading)
                        .sync_catalog_after_notice(community)
                        .await
                    {
                        log::warn!("bot: the Bot catalog read after op 54 failed: {}", r.code);
                    }
                    Ok::<(), ClientError>(())
                }));
            }
        }
    }
    fn area_frame(&self, area: Area, frame: Frame) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::sync::route::dispatch(area, &inner, &frame);
        }
    }
    fn failed(&self) {
        let _ = self.tx.send(Update::Panicked);
    }
    fn removals_read(&self, group: [u8; 16], let_go: bool) {
        let _ = self.tx.send(Update::RemovalsCleared(group, let_go));
    }
    fn removals_unread(&self, group: [u8; 16], why: FeedFailure) {
        let _ = self.tx.send(Update::RemovalsUnread(group, why));
    }
    /// controller.ts `onUnexpectedWelcome`: the DM list is read again, so a DM another person opened is listed and its
    /// group joined at once rather than on the list's next poll.
    fn unexpected_welcome(&self, _group: [u8; 16]) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            // It may be a community's assets group (an add raced the route read): reconciled again.
            crate::features::soundboard::on_community_changed(&inner, None);
            let reading = inner.clone();
            drop(inner.spawn(async move { crate::features::dms::reload(&reading).await }));
        }
    }
    fn posted(&self, group: [u8; 16], kind: u8, target: Option<[u8; 16]>, body: &str, seq: u64) {
        // Task 28 wave 2: a confirmed reaction may be a role panel action (controller.ts `onPosted`).
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            // Wire 9: this account's post in a DM makes the DM count; its own picture record follows.
            crate::features::avatars::runtime::on_posted(&inner, group, kind);
            crate::features::role_panels::on_posted(
                &inner,
                group,
                kind,
                target,
                body.to_owned(),
                seq,
            );
        }
    }
    /// Polish 2 task 3: a delete refused because this device's copy of the member's timeout was stale is repaired.
    fn fold_refused(
        &self,
        group: [u8; 16],
        msg: [u8; 16],
        kind: u8,
        target: Option<[u8; 16]>,
        code: &str,
    ) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::messages::on_delete_refused(&inner, group, msg, kind, target, code);
        }
    }
    fn assets_applied(&self, assets: crate::sync::timeline::AssetsApply) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::soundboard::on_assets_applied(&inner, assets);
        }
    }
    fn sound_play(
        &self,
        group: [u8; 16],
        play: crate::sync::timeline::PlayRow,
        source: crate::sync::Source,
    ) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::soundboard::on_play(&inner, group, play, source);
        }
    }
    fn call_state(
        &self,
        group: [u8; 16],
        row: crate::sync::timeline::CallStateRow,
        _source: crate::sync::Source,
    ) {
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            crate::features::share_quality::on_call_state(&inner, group, row);
        }
    }
}

/// The gateway connection's owner: the one place a gateway is started, replaced or stopped.
struct Link {
    engine: Arc<Engine>,
    socket: Arc<SocketRequests>,
    auth: AuthToken,
    server: url::Url,
    options: GatewayOptions,
    gateway: Mutex<Option<Arc<WsGateway>>>,
    updates: mpsc::UnboundedSender<Update>,
    /// The app took the connection down (`Client::disconnect`) and has not asked for it again.
    app_offline: AtomicBool,
    /// How many focus changes the UI has asked for ([`Client::focus`]), counted as each is sent: the publisher, which
    /// takes them in order, knows from it whether a newer one is still on its way.
    focus_asked: AtomicU64,
    /// Run before every connection attempt: the instance signer pin ([`pin_check`]).
    pre_connect: Option<crate::gateway::PreConnect>,
}

/// What every handle of the client shares: the area features (`crate::features`) hold it and reach the engine, the API,
/// the socket requests, the runtime and the publisher through it.
pub(crate) struct Inner {
    link: Arc<Link>,
    engine: Arc<Engine>,
    api: Arc<Api>,
    updates: mpsc::UnboundedSender<Update>,
    state: watch::Receiver<Arc<AppState>>,
    runtime: tokio::runtime::Handle,
    prefs: Prefs,
    upkeep: Arc<Upkeep>,
    /// The servers this account left or deleted itself (Task 15): a list read missing one is no removal notice.
    self_removed: Arc<Mutex<SelfRemoved>>,
    /// The stored attachment objects this session fetched (`features::attachments::BlobCache`).
    blobs: Arc<crate::features::attachments::BlobCache>,
    /// The account record's settings: recorded and applied in order (`features::sync`).
    sync_applier: crate::features::sync::Applier,
    /// Part C wave 4: the history requests this device is answering (`features::history::share`).
    sharer: Arc<crate::features::history::share::Sharer>,
    /// The whole presence reads that are out, against the changes that come meanwhile (`features::members`).
    presence_reads: crate::features::members::PresenceReads,
    /// Part C wave 4: the history shared with this device, received and imported (`features::history::receive`).
    receiver: Arc<crate::features::history::receive::Receiver>,
    /// The soundboard's runtime: the play gate, the clip store, the catalogs' lifecycle (`features::soundboard`).
    soundboard: Arc<crate::features::soundboard::Runtime>,
    /// The profile pictures' decrypted bytes (`features::avatars::cache`).
    pictures: Arc<crate::features::avatars::cache::ImageCache>,
    /// The pictures' runtime: wants, records, downloads, the decoded LRU (`features::avatars::runtime`).
    avatars: Arc<crate::features::avatars::runtime::Runtime>,
    /// The custom emoji's runtime: wants, downloads, the decoded LRU (`features::emoji::runtime`).
    emoji: Arc<crate::features::emoji::runtime::Runtime>,
    /// The link previews' runtime: the 10-minute memory cache, the two fetch slots, the outcome counters
    /// (`features::preview`).
    previews: Arc<crate::features::preview::Runtime>,
    /// The channels whose pins dialog is open (`features::messages::load_pins`): read again when their messages change and
    /// on a release; and each dialog's generation, so a read for a closed one publishes nothing.
    pin_reads: Arc<Mutex<crate::features::messages::PinReads>>,
    /// What the person wrote and has not sent.
    drafts: crate::features::drafts::Kept,
    /// The texts of refused messages that the person got back ([`crate::features::sending`]).
    pub(crate) returned: crate::features::sending::Returned,
    /// The newest message search, so that an older one stops (`features::search`).
    searches: Arc<crate::features::search::Newest>,
    /// How many changes of stored messages were reported (`features::stored`).
    stored_changes: crate::features::stored::Changes,
    /// The checks of the mentions inbox's rows (`features::mentions`).
    mention_checks: crate::features::mentions::Checks,
    /// The runs that take deleted messages' files off the server (`features::purge`).
    purges: crate::features::purge::Runs,
    /// The removals of files that this device asks for (`features::moderation::files`).
    file_removals: crate::features::moderation::files::Files,
    /// How this session's moderated removals ended, for a dialog that asks after the resume settled its own
    /// (`features::moderation`).
    settled_removals: crate::features::moderation::SettledRemovals,
    /// Held while the factors are read: one read at a time ([`crate::features::factors`]).
    pub(crate) factor_reads: tokio::sync::Mutex<()>,
    /// The warnings this session asked for (`features::moderation`).
    session_warnings: crate::features::moderation::SessionWarnings,
    /// The publisher's removal gate, read by every reader of stored messages ([`Inner::stored_access`]).
    removals: SharedGate,
    /// The messages of which a report may have arrived (`features::reports`).
    unsure_reports: crate::features::reports::UnsureReports,
    #[cfg_attr(
        not(feature = "testing"),
        allow(
            dead_code,
            reason = "Client::snapshots (feature testing) is its reader"
        )
    )]
    taps: Taps,
}

/// Every published snapshot, for the subscribers of `Client::snapshots` (feature `testing`): the watch channel keeps
/// only the newest, and a test that must see that a value never appeared needs them all.
type Taps = Arc<Mutex<Vec<mpsc::UnboundedSender<Arc<AppState>>>>>;

/// A runtime that, unless handed on, is shut down in the background when dropped: safe on any thread, an async task's
/// included (a plain drop there panics).
struct RuntimeGuard(Option<tokio::runtime::Runtime>);

impl std::ops::Deref for RuntimeGuard {
    type Target = tokio::runtime::Runtime;
    fn deref(&self) -> &Self::Target {
        self.0
            .as_ref()
            .expect("the runtime is held until it is handed on")
    }
}

impl Drop for RuntimeGuard {
    fn drop(&mut self) {
        if let Some(rt) = self.0.take() {
            rt.shutdown_background();
        }
    }
}

/// One instance's running client. Dropping it stops the engine, closes the gateway and shuts its runtime down.
pub struct Client {
    runtime: Option<tokio::runtime::Runtime>,
    inner: Arc<Inner>,
    /// The instance this client serves (its id, address and data directory).
    instance: InstanceConfig,
    /// This client's number in the process (from 1, never reused).
    serial: u64,
    /// The test's folder its data directory is in. Declared last: it goes when everything above is let go.
    #[cfg(feature = "testing-host")]
    scratch: Option<Arc<crate::testing::scratch::ScratchDir>>,
}

/// The last [`Client::serial`] handed out.
static SERIALS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Client {
    /// Opens the instance's store, establishes the device session (from the device key; a stored session is used
    /// while it is not within an hour of either expiry) and reads the instance document, on a runtime of its own; then
    /// starts the gateway and the sync engine in the background and returns.
    ///
    /// It blocks the calling thread only for the session and the instance document (a few round trips), so call it
    /// from the UI's thread or `spawn_blocking`, not from an async task where it would stall a worker. It never panics
    /// on a caller inside a tokio runtime: the wait runs on a thread of its own, outside any runtime context (tokio
    /// refuses a `block_on` inside one; `Handle::try_current` cannot tell that case from a legitimate
    /// `spawn_blocking` caller).
    ///
    /// It fails with [`ClientError::Store`] (the store did not open), [`ClientError::NoIdentity`] (no finished
    /// sign-up or sign-in), [`ClientError::Revoked`] (the instance refused the device's key twice, [`REVOKE_CONFIRM`]
    /// apart, or its verified list leaves the device out), [`ClientError::Network`] (the instance could not be
    /// reached), [`ClientError::Sync`] (any other refusal, with its code; a 401 or a fault of the host was asked again
    /// first) or [`ClientError::Runtime`] (the runtime or its thread failed). A start that fails shuts the runtime
    /// it built down in the background, so failing does not panic there either. What happens after a successful start
    /// is reported in [`Client::state`], never as an error here: the gateway connecting, an owed second factor
    /// ([`AccountPhase::FactorSetup`]), a refused version, a revocation.
    pub fn start(cfg: InstanceConfig, kc: Arc<dyn Keychain>) -> Result<Client, ClientError> {
        Self::start_with(cfg, kc, GatewayOptions::default())
    }

    /// [`Client::start`] with the gateway's timers and roots.
    pub fn start_with(
        cfg: InstanceConfig,
        kc: Arc<dyn Keychain>,
        options: GatewayOptions,
    ) -> Result<Client, ClientError> {
        Self::start_tapped(cfg, kc, options, Taps::default())
    }

    /// Feature `testing`: [`Client::start`], with every snapshot it ever publishes also sent to the receiver (the first
    /// one included), so a test can show that a value appeared in no snapshot at all.
    #[cfg(feature = "testing")]
    pub fn start_observed(
        cfg: InstanceConfig,
        kc: Arc<dyn Keychain>,
    ) -> Result<(Client, mpsc::UnboundedReceiver<Arc<AppState>>), ClientError> {
        let (tx, rx) = mpsc::unbounded_channel();
        let taps = Taps::new(Mutex::new(vec![tx]));
        let client = Self::start_tapped(cfg, kc, GatewayOptions::default(), taps)?;
        Ok((client, rx))
    }

    fn start_tapped(
        cfg: InstanceConfig,
        kc: Arc<dyn Keychain>,
        options: GatewayOptions,
        taps: Taps,
    ) -> Result<Client, ClientError> {
        let core: CoreHandle = Arc::new(Mutex::new(open_store(&cfg, kc.as_ref())?));
        // The soundboard's clips sit in the same encrypted store, on a connection of their own; a store that will not
        // open one keeps them in memory for the session.
        let clip_store = crate::store::open_side_connection(&cfg, kc.as_ref())
            .ok()
            .and_then(|conn| crate::features::soundboard::clips::ClipStore::open(conn).ok())
            .unwrap_or_else(|| {
                log::warn!("soundboard: the clip store did not open; clips are kept in memory");
                crate::features::soundboard::clips::ClipStore::memory()
            });
        // The profile pictures' decrypted bytes sit in the same store, on a connection of their own; a store that will
        // not open one keeps them in memory for the session.
        let picture_cache = crate::store::open_side_connection(&cfg, kc.as_ref())
            .ok()
            .and_then(|conn| crate::features::avatars::cache::ImageCache::open(conn).ok())
            .unwrap_or_else(|| {
                log::warn!("avatars: the picture cache did not open; pictures are kept in memory");
                crate::features::avatars::cache::ImageCache::memory()
            });
        // The lists the last start read; without them this one shows names when it has read its own.
        let kept = crate::store::open_side_connection(&cfg, kc.as_ref())
            .ok()
            .and_then(|conn| crate::kept::Kept::open(conn).ok())
            .map(Arc::new);
        if kept.is_none() {
            log::warn!("client: the store of the kept lists did not open");
        }
        // What the person wrote and has not sent is in it too. A start that cannot read it says so, and drops nothing.
        let prefs = Prefs::instance(&cfg.data_dir);
        let drafts = crate::features::drafts::Kept::open(&cfg, kc.as_ref(), &prefs)?;
        // The block list (device-local) is read with the identity, so the first snapshot already holds it: no ring or
        // notification of a blocked person can come before it.
        // A list that cannot be read is flagged, never taken for an empty one (final wave, T9).
        let (identity, (blocked, blocked_unreadable)) = {
            let guard = core
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let identity = guard.identity().ok().and_then(|raw| Identity::decode(&raw));
            let blocked = crate::features::blocks::initial_blocked(guard.blocked_users());
            (identity, blocked)
        };
        let Some(identity) = identity.filter(|i| i.phase == 2) else {
            return Err(ClientError::NoIdentity);
        };
        let (Some(user_id), Some(device_id)) = (identity.user_id, identity.device_id) else {
            return Err(ClientError::NoIdentity);
        };

        let auth = AuthToken::anonymous();
        let http = ReqwestHttp::new(cfg.server.clone(), auth.clone())
            .map_err(|e| ClientError::Network(e.to_string()))?;
        // Built only now, and held by a guard until the client owns it: a runtime dropped on a caller's async task
        // panics (tokio refuses a blocking shutdown there), so every early return below shuts it down in the background.
        let mut runtime = RuntimeGuard(Some(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name(format!("dilla-client-{}", cfg.id.0))
                .build()
                .map_err(|e| ClientError::Runtime(e.to_string()))?,
        ));
        let socket = SocketRequests::new();
        let (updates, updates_rx) = mpsc::unbounded_channel();
        let api = client_api(http, socket.clone(), auth.clone(), core.clone(), &updates);
        // On a thread of its own, outside any runtime context the caller may be in (see `start`).
        let instance = std::thread::scope(|s| {
            s.spawn(|| {
                runtime.block_on(async { start_session(&api, &core, &user_id, &device_id).await })
            })
            .join()
        })
        .map_err(|_| ClientError::Runtime("the start thread panicked".into()))??;
        let (instance, owed) = instance;

        let area_inner = Arc::new(OnceLock::new());
        let hooks = Arc::new(Hooks {
            tx: updates.clone(),
            inner: area_inner.clone(),
        });
        let engine = Engine::new(core.clone(), api.clone(), hooks, instance);
        engine.expect_page();
        let upkeep = Upkeep::new(
            core.clone(),
            api.clone(),
            runtime.handle().clone(),
            user_id,
            device_id,
        );
        upkeep.set_data_dir(cfg.data_dir.clone());
        let self_removed = Arc::new(Mutex::new(SelfRemoved::default()));
        let initial = AppState {
            account: crate::state::AccountState {
                phase: if owed {
                    AccountPhase::FactorSetup
                } else {
                    AccountPhase::Ready
                },
                user_id: Some(UserId(user_id)),
                device_id: Some(DeviceId(device_id)),
                username: identity.username.clone(),
                sync: crate::state::account::SyncState::default(),
                failure: None,
                ended: None,
            },
            blocked,
            blocked_unreadable,
            ..AppState::default()
        };
        let (state_tx, state_rx) = watch::channel(Arc::new(initial.clone()));
        // A tap set before the start gets the initial snapshot first (before the publisher can publish any other).
        lock_taps(&taps).retain(|t| t.send(state_rx.borrow().clone()).is_ok());
        let link = Arc::new(Link {
            engine: engine.clone(),
            socket,
            auth,
            server: cfg.server.clone(),
            options,
            gateway: Mutex::new(None),
            app_offline: AtomicBool::new(false),
            focus_asked: AtomicU64::new(0),
            updates: updates.clone(),
            pre_connect: Some(pin_check(
                api.clone(),
                core.clone(),
                updates.clone(),
                engine.files().clone(),
            )),
        });
        let removals = Arc::new(Mutex::new(RemovalGate::with_owed(engine.removals_owed())));
        let inner = Arc::new(Inner {
            removals: removals.clone(),
            link: link.clone(),
            engine: engine.clone(),
            api: api.clone(),
            updates: updates.clone(),
            state: state_rx,
            runtime: runtime.handle().clone(),
            prefs,
            drafts,
            upkeep: upkeep.clone(),
            self_removed: self_removed.clone(),
            blobs: Arc::default(),
            sync_applier: crate::features::sync::Applier::default(),
            sharer: Arc::default(),
            presence_reads: Default::default(),
            receiver: Arc::default(),
            soundboard: Arc::new(crate::features::soundboard::Runtime::new(clip_store)),
            pictures: Arc::new(picture_cache),
            avatars: Arc::default(),
            emoji: Arc::default(),
            previews: Arc::default(),
            pin_reads: Arc::default(),
            returned: Default::default(),
            searches: Arc::default(),
            stored_changes: Default::default(),
            mention_checks: Default::default(),
            purges: crate::features::purge::Runs::default(),
            file_removals: crate::features::moderation::files::Files::default(),
            settled_removals: Default::default(),
            factor_reads: Default::default(),
            session_warnings: Default::default(),
            unsure_reports: Default::default(),
            taps: taps.clone(),
        });
        let _ = area_inner.set(Arc::downgrade(&inner));
        // The key package status after each refill attempt (Task 24's Diagnostics section).
        let kp_inner = Arc::downgrade(&inner);
        inner.upkeep.set_key_package_observer(Some(Arc::new(
            move |status: &crate::account::KeyPackageStatus| {
                if let Some(inner) = kp_inner.upgrade() {
                    crate::features::diagnostics::Diagnostics::of(inner).set_key_packages(
                        crate::state::diagnostics::KeyPackageStatus {
                            count: status.count,
                            last_attempt_ms: status.last_attempt.map(|s| s.saturating_mul(1000)),
                            last_error: status.last_error.clone(),
                        },
                    );
                }
            },
        )));
        // Each answered socket request's round trip, by route pattern (Task 24's slowest routes).
        let timed = Arc::downgrade(&inner);
        link.socket
            .set_observer(Some(Arc::new(move |pattern: &str, ms: f64| {
                if let Some(inner) = timed.upgrade() {
                    crate::features::diagnostics::Diagnostics::of(inner).record_route(pattern, ms);
                }
            })));
        let publisher = Publisher {
            state: initial,
            tx: state_tx,
            core,
            engine,
            api,
            link: link.clone(),
            updates,
            own_user: user_id,
            own_device: device_id,
            focus: None,
            focus_taken: 0,
            held: None,
            settling: None,
            pages: HashMap::new(),
            read_all: false,
            outranked: false,
            not_member: HashSet::new(),
            waiting: HashSet::new(),
            first_list_resyncs: HashMap::new(),
            late_rejoined: HashSet::new(),
            privacy_due: None,
            resyncing: HashSet::new(),
            listed: None,
            self_removed,
            removal_seq: 0,
            renew: RenewGate::default(),
            upkeep,
            inner: area_inner,
            removals_due: false,
            read_since: HashMap::new(),
            files_run: FilesRun::None,
            structure: ReadOrder::default(),
            structure_retry: StructureRetry::default(),
            removals,
            taps,
            kept: kept.clone(),
            kept_writes: 0,
        };
        // Only now: the device's session stands, at the instance it is pinned to. Before anything connects.
        if !owed && let Some(lists) = kept.and_then(|k| k.lists()) {
            link.socket.keep_to_names();
            let _ = publisher.updates.send(Update::Kept(Box::new(lists)));
        }
        runtime.spawn(watch_poison(
            publisher.core.clone(),
            publisher.updates.clone(),
        ));
        runtime.spawn(publisher.run(updates_rx));
        // The sync engine's status in the app state (ruling R22), on every change of it, while the client lives.
        let synced = Arc::downgrade(&inner);
        runtime.spawn(crate::account::publish_sync(
            inner.upkeep.sync_reports(),
            move |sync| {
                if let Some(inner) = synced.upgrade() {
                    inner.publish(move |s| s.account.sync = sync);
                }
            },
        ));
        // The history archive's usage in the app state (Part C wave 3), on every change of it.
        let archived = Arc::downgrade(&inner);
        let mut reports = inner.upkeep.archive_reports();
        runtime.spawn(async move {
            let mut last = None;
            loop {
                let usage = reports.borrow_and_update().usage;
                if last != Some(usage) {
                    last = Some(usage);
                    match archived.upgrade() {
                        Some(inner) => inner.publish(move |s| s.archive_usage = usage),
                        None => return,
                    }
                }
                if reports.changed().await.is_err() {
                    return;
                }
            }
        });
        // The soundboard's tick (reconcile, due actions, prefetch).
        {
            let _enter = runtime.enter();
            crate::features::soundboard::start(&inner);
            // The pictures' housekeeping.
            crate::features::avatars::runtime::start(&inner);
            // The skin tone and the recent emoji the prefs hold.
            crate::features::emoji::runtime::start(&inner);
        }
        if !owed {
            let _enter = runtime.enter();
            link.connect();
        }
        Ok(Client {
            runtime: runtime.0.take(),
            inner,
            instance: cfg,
            serial: SERIALS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
            #[cfg(feature = "testing-host")]
            scratch: None,
        })
    }

    /// The instance this client serves, as it was started (Task 28 item 23: the desktop's step-up and factor screens
    /// read the address here).
    pub fn instance(&self) -> &InstanceConfig {
        &self.instance
    }

    /// This client's number in the process: unique among every client started in it, never reused (a view keys what a
    /// client opened by it; a client's address can be reused after it drops).
    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// The observable state: a new snapshot is published on every change.
    pub fn state(&self) -> watch::Receiver<Arc<AppState>> {
        self.inner.state.clone()
    }

    /// Feature `testing`: every snapshot published from now on, in order (the current one first). [`Client::state`]
    /// coalesces; this is for a test that must show a value never appeared in any snapshot.
    #[cfg(feature = "testing")]
    pub fn snapshots(&self) -> mpsc::UnboundedReceiver<Arc<AppState>> {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut taps = lock_taps(&self.inner.taps);
        let _ = tx.send(self.inner.state.borrow().clone());
        taps.push(tx);
        rx
    }

    /// This instance's non-secret preferences (`<data_dir>/prefs.json`).
    pub fn prefs(&self) -> Prefs {
        self.inner.prefs.clone()
    }

    /// What the person wrote here and has not sent.
    pub fn drafts(&self) -> crate::features::drafts::Drafts {
        self.inner.drafts().clone()
    }

    /// What the area handles (`crate::features`) are built from.
    pub(crate) fn inner(&self) -> &Arc<Inner> {
        &self.inner
    }

    fn spawn<T: Send + 'static>(
        &self,
        f: impl std::future::Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> oneshot::Receiver<Result<T, ClientError>> {
        let (tx, rx) = oneshot::channel();
        let updates = self.inner.updates.clone();
        let f = dialog_scoped(f);
        match &self.runtime {
            Some(rt) => {
                rt.spawn(async move {
                    let _ = tx.send(guarded(f, &updates).await);
                });
            }
            None => {
                let _ = tx.send(Err(ClientError::Stopped));
            }
        }
        rx
    }

    /// Feature `testing`: how many sends a leaf verdict refused and the trust retry queued again.
    #[cfg(feature = "testing")]
    pub fn trust_retries(&self) -> u64 {
        self.inner.engine.trust_retries()
    }

    /// Feature `testing`: this client's trust passes wait before they read any device list until the answered guard is
    /// dropped ([`crate::sync::Engine::hold_trust_passes`]); a test that panics releases them too. Answers once no pass
    /// that started before the hold is still reading.
    #[cfg(feature = "testing")]
    pub async fn hold_trust_passes(&self) -> TrustHold {
        let hold = TrustHold(Arc::clone(&self.inner.engine));
        self.inner.engine.hold_trust_passes().await;
        hold
    }

    /// Feature `testing`: whether the trust passes nobody waits for stay back for the page now (after a ready, until
    /// the open page is shown or `PAGE_WAIT` is over).
    #[cfg(feature = "testing")]
    pub fn trust_passes_stay_back(&self) -> bool {
        self.inner.engine.passes_stay_back()
    }

    /// Feature `testing`: how many own rows the instance refused for good (the engine's `fold_refused` hook ran).
    #[cfg(feature = "testing")]
    pub fn fold_refusals(&self) -> u64 {
        self.inner.engine.fold_refusals()
    }

    /// Feature `testing`: the client fails as after a job that panicked ([`AccountPhase::Failed`]).
    #[cfg(feature = "testing")]
    pub fn fail_for_test(&self) {
        let _ = self.inner.updates.send(Update::Panicked);
    }

    /// Feature `testing`: the account comes to owe a second factor, as after a refusal that says so.
    #[cfg(feature = "testing")]
    pub fn owe_factor_for_test(&self) {
        let _ = self.inner.updates.send(Update::FactorRequired);
    }

    /// Feature `testing`: this device was signed out here, and the instance's answer was lost.
    #[cfg(feature = "testing")]
    pub fn sign_out_unanswered_for_test(&self) {
        let patch = |s: &mut AppState| {
            s.profile.signing_out = true;
            crate::features::devices::sign_out_unanswered(s);
        };
        let _ = self.inner.updates.send(Update::Apply(Box::new(patch)));
    }

    /// Feature `testing`: replaces who is told each answered socket request's route pattern (the diagnostics' recorder
    /// by default).
    #[cfg(feature = "testing")]
    pub fn set_route_observer(&self, observer: Option<crate::sync::requests::RouteObserver>) {
        self.inner.link.socket.set_observer(observer);
    }

    /// Queues `text` as a post in `channel` (opening the channel's text group first: a Welcome, a join, or a new group).
    /// Answers the message id once the post is in the outbox and the published timeline shows it ([`spawn_send_on`]);
    /// the timeline shows it pending until the instance stored it.
    pub fn send_text(
        &self,
        channel: ChannelId,
        text: String,
    ) -> oneshot::Receiver<Result<MessageId, ClientError>> {
        self.send_text_with_previews(channel, text, Vec::new())
    }

    /// [`Client::send_text`] with the link previews this device made for the post (wire 10; at most two, those ready
    /// at send: send never waits for one, `features::preview`).
    pub fn send_text_with_previews(
        &self,
        channel: ChannelId,
        text: String,
        previews: Vec<crate::features::preview::LinkPreview>,
    ) -> oneshot::Receiver<Result<MessageId, ClientError>> {
        if self.runtime.is_none() {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err(ClientError::Stopped));
            return rx;
        }
        self.inner.send_text(channel, text, previews)
    }

    /// Opens `channel`'s text group (join or register), so its timeline is kept.
    pub fn open_channel(&self, channel: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.spawn(async move { inner.open(channel).await.map(|_| ()) })
    }

    /// The channel the UI shows (or none): it is marked read now and whenever it changes while focused.
    pub fn focus(&self, channel: Option<ChannelId>) {
        // The pictures ask the shown server first for the records they miss.
        let community =
            channel.and_then(|c| self.inner.snapshot().channel(c).map(|c| c.community_id));
        self.inner.avatars().set_focus(community);
        // Counted before it is sent: the publisher never takes a focus it has not seen counted.
        self.inner.link.focus_asked.fetch_add(1, Ordering::AcqRel);
        let _ = self.inner.updates.send(Update::Focus(channel));
    }

    /// Marks everything `channel` holds as read: its top-level rows (a thread reply is read with its thread,
    /// [`crate::features::threads::Threads::open`]).
    pub fn mark_read(&self, channel: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .updates
            .send(Update::MarkRead(channel, tx))
            .is_err()
        {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err(ClientError::Stopped));
            return rx;
        }
        rx
    }

    /// "Mark unread" from `seq` of `channel`: its read marker goes to `seq - 1` (the divider with it), and the channel is not
    /// read again by focus or by new messages until focus moves to another channel.
    pub fn mark_unread(
        &self,
        channel: ChannelId,
        seq: u64,
    ) -> oneshot::Receiver<Result<(), ClientError>> {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .updates
            .send(Update::MarkUnread(channel, seq, tx))
            .is_err()
        {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err(ClientError::Stopped));
            return rx;
        }
        rx
    }

    /// A view shows `channel` or DM `channel` (Shell.tsx:855-860, controller.ts `openOnce` 4395): its timeline reads one
    /// page, [`TIMELINE_PAGE`] rows, whatever an earlier open grew it to. Each open is paired with a
    /// [`Client::close_page`] when the view shows something else. The group itself is opened by
    /// [`Client::open_channel`] (or the DM area's `open`).
    pub fn open_page(&self, channel: ChannelId) {
        let _ = self.inner.updates.send(Update::PageOpened(channel));
    }

    /// The view that opened `channel` with [`Client::open_page`] shows something else (controller.ts `closeChannel`,
    /// 4445): once no view shows it, "load earlier" no longer grows it.
    pub fn close_page(&self, channel: ChannelId) {
        let _ = self.inner.updates.send(Update::PageClosed(channel));
    }

    /// controller.ts `loadEarlier`: an open conversation's timeline ([`Client::open_page`]) reads [`TIMELINE_PAGE`] more
    /// rows, until it is opened again. A conversation that is not open is left as it is. Answers once the longer
    /// timeline is published.
    pub fn load_earlier(&self, channel: ChannelId) -> oneshot::Receiver<Result<(), ClientError>> {
        let (tx, rx) = oneshot::channel();
        if self
            .inner
            .updates
            .send(Update::LoadEarlier(channel, tx))
            .is_err()
        {
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Err(ClientError::Stopped));
            return rx;
        }
        rx
    }

    /// Shell.tsx:1745-1806, the search hit's jump: the key of `channel`'s row with stored `seq` that reads as a message,
    /// loading earlier pages ([`Client::load_earlier`]) until it is in the timeline. The timeline is waited for at most
    /// 1000 ms when it is not published yet. `None` when it never appears: no timeline, no such row (or one that is
    /// not readable), or a load that publishes nothing new. The conversation must be open ([`Client::open_page`]),
    /// or its page cannot grow.
    pub fn find_loaded(&self, channel: ChannelId, seq: u64) -> oneshot::Receiver<Option<String>> {
        self.find_row(channel, 0, move |i| {
            i.seq == Some(seq) && i.state == TimelineItemState::Ok
        })
    }

    /// [`Self::find_loaded`] by the message's id, also one that was removed. The loading stops at messages from before
    /// `since` (unix seconds): a reply in a thread has no row in the log, and the whole of it would be read for nothing.
    pub fn find_message(
        &self,
        channel: ChannelId,
        msg: MessageId,
        since: u64,
    ) -> oneshot::Receiver<Option<String>> {
        self.find_row(channel, since, move |i| i.msg_id == Some(msg))
    }

    fn find_row(
        &self,
        channel: ChannelId,
        since: u64,
        is: impl Fn(&TimelineItem) -> bool + Send + 'static,
    ) -> oneshot::Receiver<Option<String>> {
        let (tx, rx) = oneshot::channel();
        let Some(rt) = &self.runtime else {
            let _ = tx.send(None);
            return rx;
        };
        let mut state = self.inner.state.clone();
        let updates = self.inner.updates.clone();
        rt.spawn(async move {
            let _ = tx.send(find_row(&mut state, &updates, channel, since, is).await);
        });
        rx
    }

    /// Reads the communities, channels and members again.
    pub fn refresh(&self) {
        let _ = self.inner.updates.send(Update::Structure);
    }

    /// Drops the gateway connection and keeps it down (a laptop asleep, a lost network): requests wait, the timeline
    /// stays as it is.
    pub fn disconnect(&self) {
        self.inner.link.app_offline.store(true, Ordering::Release);
        self.inner.link.disconnect();
    }

    /// The account's second factor was set up (by the factor screens, over the instance's routes): the account leaves
    /// [`AccountPhase::FactorSetup`] and the gateway, refused while the factor was owed, connects again on the same
    /// client (no rebuild). Its ready publishes the key packages and backups the owed account could not. If the
    /// instance still finds a factor owed, the refusal brings the account back to `FactorSetup`. Does nothing in any
    /// other phase.
    pub fn factor_completed(&self) {
        let _ = self.inner.updates.send(Update::FactorCompleted);
    }

    /// The last key-package publish, as Diagnostics shows it (controller.ts `keyPackages`).
    pub fn key_packages(&self) -> crate::account::KeyPackageStatus {
        self.inner.upkeep.key_package_status()
    }

    /// The last ready's backup pass: what failed in it, if anything (a failed own-list refresh skips the repair).
    pub fn backups(&self) -> crate::account::BackupStatus {
        self.inner.upkeep.backup_status()
    }

    /// The account record's sync (Part C wave 2): [`crate::state::account::SyncStatus::Off`] on a device without
    /// K_backup, else how its last pass went.
    pub fn sync_status(&self) -> crate::state::account::SyncStatus {
        self.inner.upkeep.sync_status()
    }

    /// Feature `testing`: the sync engine's status and pass counters, as they change.
    #[cfg(feature = "testing")]
    pub fn sync_reports(&self) -> watch::Receiver<crate::state::account::SyncReport> {
        self.inner.upkeep.sync_reports()
    }

    /// Feature `testing`: the history archive writer's counters, as they change.
    #[cfg(feature = "testing")]
    pub fn archive_reports(&self) -> watch::Receiver<crate::state::restore::ArchiveReport> {
        self.inner.upkeep.archive_reports()
    }

    /// Feature `testing`: every upload tick with a new entry uploads an archive chunk (`true`), or the writer follows
    /// its cadence, 1 MiB or 24 hours (`false`, the default).
    #[cfg(feature = "testing")]
    pub fn archive_flush_every_tick(&self, on: bool) {
        self.inner.upkeep.archive_cadence().set_flush(on);
    }

    /// Feature `testing`: the archive writer's clock runs `secs` further ahead.
    #[cfg(feature = "testing")]
    pub fn archive_clock_skip(&self, secs: u64) {
        self.inner.upkeep.archive_cadence().skip(secs);
    }

    /// Feature `testing`: attempts at a whole history restore that ended, finished or failed, as they do.
    #[cfg(feature = "testing")]
    pub fn restore_runs(&self) -> watch::Receiver<u64> {
        self.inner.upkeep.restore_runs()
    }

    /// Feature `testing`: whether this device still owes a history restore.
    #[cfg(feature = "testing")]
    pub fn restore_owed(&self) -> bool {
        self.inner.upkeep.restore_owed()
    }

    /// Feature `testing`: an upload pass of the account record now, as the tick would run it.
    #[cfg(feature = "testing")]
    pub fn sync_tick_now(&self) {
        self.inner.upkeep.sync_tick_now();
    }

    /// Feature `testing`: while `on`, the sync engine's fetches (op 13 nudges, readies) wait; clearing it runs one if
    /// any was asked.
    #[cfg(feature = "testing")]
    pub fn sync_hold_nudges(&self, on: bool) {
        self.inner.upkeep.sync_hold_nudges(on);
    }

    /// Feature `testing`: the publisher stays busy until the answered sender is sent to or dropped: the updates sent
    /// meanwhile wait, and no snapshot is published. Holding it does not hold the core, so a send still queues.
    #[cfg(feature = "testing")]
    pub fn hold_publisher(&self) -> oneshot::Sender<()> {
        let (tx, rx) = oneshot::channel();
        let _ = self.inner.updates.send(Update::Hold(rx));
        tx
    }

    /// Feature `testing-host`: keeps the test's folder this client's data directory is in until the client is dropped, so
    /// that no pref written later makes a removed folder again.
    #[cfg(feature = "testing-host")]
    pub fn hold_scratch(&mut self, dir: Arc<crate::testing::scratch::ScratchDir>) {
        self.scratch = Some(dir);
    }

    /// Feature `testing`: this client's core, for a test that records or reads what the UI does not reach yet.
    #[cfg(feature = "testing")]
    pub fn core_handle(&self) -> crate::sync::api::CoreHandle {
        self.inner.engine.core().clone()
    }

    /// The instance holds a backup root this device did not seal (enrol.ts `E_ROOT_MISMATCH`, BACKUPS-RECOVERY-04): every
    /// later recovery from it would fail, so the UI alerts. Cleared by a later backup pass that finds the roots equal.
    pub fn backup_root_mismatch(&self) -> bool {
        self.inner.upkeep.root_mismatch()
    }

    /// Connects the gateway again after [`Client::disconnect`]: a fresh session, then the ready's catch-up.
    pub fn reconnect(&self) {
        if let Some(rt) = &self.runtime {
            let _enter = rt.enter();
            self.inner.link.app_offline.store(false, Ordering::Release);
            self.inner.link.connect();
        }
    }

    /// Stops syncing and closes the gateway; the store stays as it is.
    pub fn stop(mut self) {
        self.shutdown();
    }

    /// Task 26 (Forget this device): a probe that says when this client's store is closed, i.e. its core and its SQLite
    /// connection were dropped (every job, every area handle and the runtime let go of them). A wipe waits for it.
    pub fn store_probe(&self) -> StoreProbe {
        StoreProbe(
            Arc::downgrade(self.inner.engine.core()),
            self.inner.drafts.open.clone(),
        )
    }

    /// Task 26 (Forget this device): stops the upkeep, the engine and the gateway now, through a shared handle (views
    /// may still hold the client). The runtime goes when the last handle drops ([`Client::stop`] or the drop).
    pub fn halt(&self) {
        self.inner.upkeep.stop();
        // Task 20: a halted client's Bot reply secrets and held runs go now, not when its last holder lets go.
        crate::features::bot::stopped(&self.inner);
        self.inner.engine.stop();
        self.inner.link.disconnect();
        self.inner.link.socket.close();
        self.inner.drafts().flush();
    }

    fn shutdown(&mut self) {
        self.halt();
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_background();
        }
    }
}

/// [`Client::store_probe`]: holds the store only weakly.
#[derive(Clone)]
pub struct StoreProbe(
    std::sync::Weak<std::sync::Mutex<dilla_core::client::ClientCore>>,
    std::sync::Weak<()>,
);

impl StoreProbe {
    /// The core and its connection are gone, and the drafts' own: nothing can write the store any more.
    pub fn is_closed(&self) -> bool {
        self.0.strong_count() == 0 && self.1.strong_count() == 0
    }
}

impl std::fmt::Debug for StoreProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StoreProbe(closed: {})", self.is_closed())
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.shutdown();
    }
}

impl Link {
    /// A new gateway on the shared session token; its events go to the engine's event loop. Must run inside the
    /// client's runtime.
    ///
    /// `app_offline` is read under the gateway's lock: [`Client::disconnect`] sets it before it takes that lock, so a
    /// connect racing a disconnect (a renewal's restart) either sees it and connects nothing, or installs its gateway
    /// before the disconnect takes it down. The app's offline choice always wins.
    fn connect(&self) {
        let mut slot = self
            .gateway
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if slot.is_some() || self.engine.stopped() || self.app_offline.load(Ordering::Acquire) {
            return;
        }
        // Queued before the gateway exists: its ready reaches the publisher through the same channel, after this
        // `Connecting`. Sent after the gateway's start, it could land after a quick ready and leave a connected client
        // showing `Connecting` (and refusing what needs `Online`) until the next reconnect.
        let _ = self.updates.send(Update::Connection(ConnectionEvent::Down));
        let gateway = Arc::new(WsGateway::connect_checked(
            self.server.clone(),
            self.auth.clone(),
            self.options.clone(),
            self.pre_connect.clone(),
        ));
        let events = gateway.events();
        self.engine.set_gateway(Some(gateway.clone()));
        self.socket.attach(Some(gateway.clone()));
        self.socket.on_starting();
        tokio::spawn(self.engine.clone().run_events(gateway.clone(), events));
        *slot = Some(gateway);
    }

    /// Stops the gateway; its late events are ignored from here on.
    fn disconnect(&self) {
        let gateway = self
            .gateway
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(gateway) = gateway {
            self.engine.set_gateway(None);
            gateway.stop();
            self.socket.attach(None);
            self.socket.on_down();
            let _ = self.updates.send(Update::Connection(ConnectionEvent::Down));
        }
    }

    /// A gateway that stopped for good is replaced by a new one (after a re-authentication), unless the app took the
    /// connection down meanwhile ([`Client::disconnect`]): its own reconnect then uses the renewed session.
    fn restart(&self) {
        if self.app_offline.load(Ordering::Acquire) {
            return;
        }
        self.disconnect();
        self.connect();
    }
}

// The area features' access to the client (Task 1's scaffold): what a Wave 1 task needs without editing this file.
#[allow(
    dead_code,
    reason = "the Wave 1 areas (crate::features) are the callers"
)]
impl Inner {
    /// Applies `f` to the published [`AppState`] on the publisher's loop, then publishes the new snapshot. An area
    /// changes only its own slice.
    pub(crate) fn publish(&self, f: impl FnOnce(&mut AppState) + Send + 'static) {
        let _ = self.updates.send(Update::Apply(Box::new(f)));
    }

    /// [`Inner::publish`] for a change to the communities or channels (a rename, a move, a delete) the instance has
    /// taken: a structure read that started before it read the list without it, and landing after it would put the old
    /// list back. Such a read is not applied, and the structure is read again ([`ReadOrder::written`]).
    ///
    /// Answered, as [`Inner::publish_settled`], once the snapshot carrying `f` is published: the write's own answer
    /// comes after it, so a caller reading the state after that answer sees its change. The publisher may be busy for a
    /// while first (a changed group's re-read waits for the core while a commit holds it: the alpha.17 release run).
    /// [`ClientError::Stopped`] when the client stops first; the instance took the write all the same, and no state is
    /// left to show it in, so the writers ignore it.
    pub(crate) async fn publish_written(
        &self,
        f: impl FnOnce(&mut AppState) + Send + 'static,
    ) -> Result<(), ClientError> {
        let (tx, rx) = oneshot::channel();
        self.updates
            .send(Update::Written(Box::new(f), tx))
            .map_err(|_| ClientError::Stopped)?;
        rx.await.unwrap_or(Err(ClientError::Stopped))
    }

    /// [`Inner::publish`], answered once the snapshot carrying `f` is published: a caller that reads the snapshot after
    /// the answer sees its own change (an [`Inner::publish`] is applied a moment later, on the publisher's loop). Answers
    /// [`ClientError::Stopped`] when the client stops first.
    pub(crate) async fn publish_settled(
        &self,
        f: impl FnOnce(&mut AppState) + Send + 'static,
    ) -> Result<(), ClientError> {
        let (tx, rx) = oneshot::channel();
        self.updates
            .send(Update::ApplyPublished(Box::new(f), tx))
            .map_err(|_| ClientError::Stopped)?;
        rx.await.unwrap_or(Err(ClientError::Stopped))
    }

    /// Whether the engine stopped, for what may outlive this client.
    pub(crate) fn ended(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let engine = Arc::downgrade(&self.engine);
        Arc::new(move || engine.upgrade().is_none_or(|e| e.stopped()))
    }

    /// [`Inner::spawn`] for a send: `f` queues it and answers, and the answer comes once it is shown
    /// ([`spawn_send_on`]).
    pub(crate) fn spawn_send<T: Send + 'static>(
        &self,
        f: impl std::future::Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> oneshot::Receiver<Result<T, ClientError>> {
        spawn_send_on(&self.runtime, self.updates.clone(), f)
    }

    /// Reads `group`'s badges again (a marker moved).
    pub(crate) fn reread(&self, group: [u8; 16]) {
        let _ = self.updates.send(Update::Group(group));
    }

    /// The gateway's request transport (op 59/60) for areas that request over the socket.
    pub(crate) fn socket_requests(&self) -> Arc<SocketRequests> {
        self.link.socket.clone()
    }

    /// The gateway is made again, so that the socket speaks for the session held now ([`Link::restart`]); answers once it
    /// is ready. [`ClientError::Network`] when it is not within `patience`.
    pub(crate) async fn reconnect_on_session(&self, patience: Duration) -> Result<(), ClientError> {
        let mut states = self.states();
        let before = states.borrow_and_update().connection.readies;
        self.link.restart();
        let ready = states.wait_for(|s| s.connection.readies > before);
        match tokio::time::timeout(patience, ready).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(_)) => Err(ClientError::Stopped),
            Err(_) => Err(ClientError::Network("no ready in time".into())),
        }
    }

    /// A receiver of every published snapshot (coalesced), for an area's own loop.
    pub(crate) fn states(&self) -> watch::Receiver<Arc<AppState>> {
        self.state.clone()
    }

    /// The latest published snapshot.
    pub(crate) fn snapshot(&self) -> Arc<AppState> {
        self.state.borrow().clone()
    }

    pub(crate) fn searches(&self) -> &Arc<crate::features::search::Newest> {
        &self.searches
    }

    pub(crate) fn stored_changes(&self) -> &crate::features::stored::Changes {
        &self.stored_changes
    }

    pub(crate) fn mention_checks(&self) -> &crate::features::mentions::Checks {
        &self.mention_checks
    }

    pub(crate) fn api(&self) -> &Arc<Api> {
        &self.api
    }

    pub(crate) fn engine(&self) -> &Arc<Engine> {
        &self.engine
    }

    /// Whether the stored messages of `row`'s group may be read and shown now ([`stored_access`]): every reader of
    /// stored messages (timelines, threads, search, mentions, pins) asks this first.
    pub(crate) fn stored_access(&self, row: &GroupRow) -> StoredAccess {
        stored_access(row, &gate(&self.removals), &self.snapshot())
    }

    /// [`Inner::stored_access`] to be asked later: inside a core call or a publish closure.
    pub(crate) fn stored_check(&self) -> StoredCheck {
        StoredCheck {
            gate: self.removals.clone(),
            state: self.state.clone(),
        }
    }

    /// Moves each time the gate may have released a group ([`RemovalGate::released`]): a reader that skipped a group
    /// while it waited reads it again.
    pub(crate) fn removals_released(&self) -> u64 {
        gate(&self.removals).released
    }

    /// [`Inner::publish`] of a change built from stored messages of the groups `rows`: `f` is given, on the publisher's
    /// loop, whether each group may still be shown ([`stored_access`], asked there, after any hold queued before), so a
    /// hold that lands between the read and the publish keeps the group's messages out.
    pub(crate) fn publish_checked(
        &self,
        rows: Vec<GroupRow>,
        f: impl FnOnce(&mut AppState, &dyn Fn(&[u8; 16]) -> bool) + Send + 'static,
    ) {
        let check = self.stored_check();
        self.publish(move |s| {
            let readable = check.readable_groups(&rows, s);
            f(s, &|g| readable.contains(g));
        });
    }

    /// [`Inner::publish_checked`], answered as [`Inner::publish_settled`].
    pub(crate) async fn publish_settled_checked(
        &self,
        rows: Vec<GroupRow>,
        f: impl FnOnce(&mut AppState, &dyn Fn(&[u8; 16]) -> bool) + Send + 'static,
    ) -> Result<(), ClientError> {
        let check = self.stored_check();
        self.publish_settled(move |s| {
            let readable = check.readable_groups(&rows, s);
            f(s, &|g| readable.contains(g));
        })
        .await
    }

    /// [`Inner::stored_access`] of `channel`'s text group ([`channel_group`]), `None` when this device holds none.
    pub(crate) async fn channel_access(
        &self,
        channel: ChannelId,
    ) -> Option<(GroupRow, StoredAccess)> {
        let rows = self.engine.groups().await;
        let row = channel_group(channel, &rows)?.clone();
        let access = self.stored_access(&row);
        Some((row, access))
    }

    pub(crate) fn presence_reads(&self) -> &crate::features::members::PresenceReads {
        &self.presence_reads
    }

    pub(crate) fn sharer(&self) -> &Arc<crate::features::history::share::Sharer> {
        &self.sharer
    }

    pub(crate) fn receiver(&self) -> &Arc<crate::features::history::receive::Receiver> {
        &self.receiver
    }

    pub(crate) fn soundboard(&self) -> &Arc<crate::features::soundboard::Runtime> {
        &self.soundboard
    }

    pub(crate) fn avatars(&self) -> &Arc<crate::features::avatars::runtime::Runtime> {
        &self.avatars
    }

    pub(crate) fn emoji(&self) -> &Arc<crate::features::emoji::runtime::Runtime> {
        &self.emoji
    }

    pub(crate) fn unsure_reports(&self) -> &crate::features::reports::UnsureReports {
        &self.unsure_reports
    }

    pub(crate) fn pictures(&self) -> &Arc<crate::features::avatars::cache::ImageCache> {
        &self.pictures
    }

    pub(crate) fn prefs(&self) -> &Prefs {
        &self.prefs
    }

    pub(crate) fn drafts(&self) -> &crate::features::drafts::Drafts {
        &self.drafts.drafts
    }

    pub(crate) fn previews(&self) -> &Arc<crate::features::preview::Runtime> {
        &self.previews
    }

    pub(crate) fn pin_reads(&self) -> &Arc<Mutex<crate::features::messages::PinReads>> {
        &self.pin_reads
    }

    pub(crate) fn settled_removals(&self) -> &crate::features::moderation::SettledRemovals {
        &self.settled_removals
    }

    pub(crate) fn session_warnings(&self) -> &crate::features::moderation::SessionWarnings {
        &self.session_warnings
    }

    pub(crate) fn file_removals(&self) -> &crate::features::moderation::files::Files {
        &self.file_removals
    }

    pub(crate) fn purges(&self) -> &crate::features::purge::Runs {
        &self.purges
    }

    /// The instance's host name (a link to it is never previewed), lower-case; empty when its URL has none.
    pub(crate) fn instance_host(&self) -> &str {
        self.link.server.host_str().unwrap_or("")
    }

    /// Work that a ready starts by itself: `f` now, or once this start has read the lists while the ones shown only name
    /// things ([`SocketRequests::keep_to_names`]). Refused, it would be lost until the next ready. A later ready's work
    /// takes the place of the one that still waits: `F`, the closure of one call, tells which is the same work.
    fn once_lists_are_read<F: FnOnce(&Arc<Self>) + Send + 'static>(self: &Arc<Self>, f: F) {
        let socket = self.socket_requests();
        let work = std::any::TypeId::of::<F>();
        let turn = socket.turn(work);
        if !socket.only_names() {
            return f(self);
        }
        let inner = Arc::downgrade(self);
        self.runtime.spawn(async move {
            socket.confirmed().await;
            if let Some(inner) = inner.upgrade()
                && socket.last_turn(work, turn)
            {
                f(&inner);
            }
        });
    }

    /// The client's runtime, for work that answers on a channel of its own.
    pub(crate) fn runtime(&self) -> &tokio::runtime::Handle {
        &self.runtime
    }

    /// Runs `f` on the client's runtime; its answer comes on the oneshot ([`ClientError::Stopped`] if it unwinds, a
    /// closed oneshot once the client stopped).
    pub(crate) fn spawn<T: Send + 'static>(
        &self,
        f: impl std::future::Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> oneshot::Receiver<Result<T, ClientError>> {
        let (tx, rx) = oneshot::channel();
        let updates = self.updates.clone();
        let f = dialog_scoped(f);
        self.runtime.spawn(async move {
            let _ = tx.send(guarded(f, &updates).await);
        });
        rx
    }

    /// [`Inner::spawn`] that drops `hold` only after the answer was sent: whoever waits on `hold` closing (a leave
    /// waiting for the join in flight, [`crate::features::voice`]) runs only once `f`'s answer is in its oneshot.
    pub(crate) fn spawn_holding<T: Send + 'static, H: Send + 'static>(
        &self,
        hold: H,
        f: impl std::future::Future<Output = Result<T, ClientError>> + Send + 'static,
    ) -> oneshot::Receiver<Result<T, ClientError>> {
        let (tx, rx) = oneshot::channel();
        let updates = self.updates.clone();
        let f = dialog_scoped(f);
        self.runtime.spawn(async move {
            let _ = tx.send(guarded(f, &updates).await);
            drop(hold);
        });
        rx
    }

    /// Tells the publisher a leave or delete of `community` went through (controller.ts `listWritten`).
    pub(crate) fn list_written(&self, community: CommunityId) {
        let _ = self.updates.send(Update::ListWritten(community));
    }

    /// The servers this account left or deleted itself, locked (a poisoned lock keeps its marks).
    pub(crate) fn self_removed(&self) -> std::sync::MutexGuard<'_, SelfRemoved> {
        self.self_removed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The account's upkeep (key packages, backups: [`crate::account`]).
    pub(crate) fn blobs(&self) -> &Arc<crate::features::attachments::BlobCache> {
        &self.blobs
    }

    pub(crate) fn upkeep(&self) -> &Arc<Upkeep> {
        &self.upkeep
    }

    pub(crate) fn sync_applier(&self) -> &crate::features::sync::Applier {
        &self.sync_applier
    }

    fn send_text(
        self: &Arc<Self>,
        channel: ChannelId,
        text: String,
        previews: Vec<crate::features::preview::LinkPreview>,
    ) -> oneshot::Receiver<Result<MessageId, ClientError>> {
        let inner = self.clone();
        // Taken now, not when the task first runs: messages are queued in the order they were written, however long each
        // one's channel takes to open. The opens themselves stand side by side.
        let mut turn = self.engine.send_place(channel.0);
        self.spawn_send(async move {
            let g = inner.open(channel).await?;
            if let Some(turn) = &mut turn {
                turn.turn().await;
            }
            let msg = inner.engine.send_text(g, text, previews).await?;
            Ok(MessageId(msg))
        })
    }

    /// A restore's join pass: `channel`'s text group, when the structure names one, joined as [`Inner::open`] opens it
    /// (on the channel's lane); `None`, with nothing asked, when it names none. Never registers a group: the group is
    /// passed to the engine, which only joins a named group.
    pub(crate) async fn join_existing(
        &self,
        channel: ChannelId,
    ) -> Result<Option<[u8; 16]>, crate::sync::SyncError> {
        let known = self.state.borrow().channel(channel).cloned();
        let Some(group) = known
            .as_ref()
            .filter(|c| c.is_text())
            .and_then(|c| c.text_group_id)
        else {
            return Ok(None);
        };
        let community = known.map(|c| c.community_id.0);
        let g = self
            .engine
            .open_channel(community, channel.0, Some(group.0), false)
            .await?;
        let _ = self.updates.send(Update::Group(g));
        Ok(Some(g))
    }

    /// The channel's text group, opened.
    pub(crate) async fn open(&self, channel: ChannelId) -> Result<[u8; 16], ClientError> {
        let mut kept = self.engine.lists_kept();
        let known = self.state.borrow().channel(channel).cloned();
        let known = match known {
            Some(c) => c,
            None => {
                // Not listed yet (created a moment ago): read the structure once.
                // Only the channel is wanted: no community's privacy is read.
                let loaded =
                    load_structure(&self.api, Some(&HashSet::new()), &Early::default()).await?;
                let made = loaded.channels.into_iter().find(|c| c.id == channel);
                let made = made.ok_or(ClientError::UnknownChannel)?;
                // The instance named it just now. This start's lists may have been read before it was made: they are
                // waited for, and do not judge it.
                if std::mem::take(&mut kept) {
                    self.engine.lists_are_in().await?;
                }
                made
            }
        };
        if !known.is_text() {
            return Err(ClientError::UnknownChannel);
        }
        let g = self
            .engine
            .open_channel(
                Some(known.community_id.0),
                channel.0,
                known.text_group_id.map(|g| g.0),
                kept,
            )
            .await?;
        let _ = self.updates.send(Update::Group(g));
        Ok(g)
    }
}

/// Feature `testing`: [`Client::hold_trust_passes`]'s guard; dropping it lets the held trust passes go.
#[cfg(feature = "testing")]
pub struct TrustHold(Arc<crate::sync::Engine>);

#[cfg(feature = "testing")]
impl Drop for TrustHold {
    fn drop(&mut self) {
        self.0.release_trust_passes();
    }
}

/// Test-only fault injection (feature `testing`): a device's structure reads wait until released, so a test can land a
/// change on the instance between the device's ready and the first list it reads.
#[cfg(feature = "testing")]
pub mod structure_faults {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use tokio::sync::watch;

    static HELD: Mutex<Option<HashMap<[u8; 16], watch::Sender<bool>>>> = Mutex::new(None);

    fn held_map() -> std::sync::MutexGuard<'static, Option<HashMap<[u8; 16], watch::Sender<bool>>>>
    {
        HELD.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Every structure read of `device` from now on waits until [`release_structure_reads`].
    pub fn hold_structure_reads(device: [u8; 16]) {
        held_map()
            .get_or_insert_with(HashMap::new)
            .insert(device, watch::channel(false).0);
    }

    /// Lets `device`'s held structure reads (and later ones) go.
    pub fn release_structure_reads(device: [u8; 16]) {
        if let Some(tx) = held_map().as_mut().and_then(|m| m.remove(&device)) {
            tx.send_replace(true);
        }
    }

    /// Whether a structure read of `device` is waiting for [`release_structure_reads`].
    pub fn structure_read_waiting(device: [u8; 16]) -> bool {
        held_map()
            .as_ref()
            .and_then(|m| m.get(&device))
            .is_some_and(|tx| tx.receiver_count() > 0)
    }

    static FAILING: Mutex<Option<HashMap<[u8; 16], u32>>> = Mutex::new(None);

    /// The next `count` structure reads of `device` fail as the instance's rate limit (429 `E_RATE_LIMITED`) would
    /// refuse them, as if every retry of a socket read had been spent.
    pub fn fail_next_structure_reads(device: [u8; 16], count: u32) {
        FAILING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert(device, count);
    }

    /// The failure `device`'s next structure read is to end with, if one is armed (it is used up).
    pub(super) fn failure(device: [u8; 16]) -> Option<super::StructureError> {
        let mut guard = FAILING
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let left = guard.as_mut()?.get_mut(&device).filter(|n| **n > 0)?;
        *left -= 1;
        Some(super::StructureError {
            status: 429,
            code: "E_RATE_LIMITED".into(),
            message: "E_RATE_LIMITED".into(),
        })
    }

    pub(super) async fn held(device: [u8; 16]) {
        let rx = held_map()
            .as_ref()
            .and_then(|m| m.get(&device))
            .map(watch::Sender::subscribe);
        if let Some(mut rx) = rx {
            let _ = rx.wait_for(|go| *go).await;
        }
    }
}

/// Test-only fault injection (feature `testing`): an automatic read waits, after it took the store's head and before it
/// marks anything, until the test lets it go, so a test can move the focus (or close the thread pane) while a message
/// that landed is not marked yet (the mention flake of the gpui9 release run). A hold is a guard: dropping it (a test
/// that panics included) lets every read it held go. The hold also covers a drain that picked an outbox row, held before
/// it seals it, so a test can change the outbox between the pick and the send.
#[cfg(feature = "testing")]
pub mod read_faults {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use tokio::sync::watch;

    /// Which read is held: the publisher's re-read of a changed channel, or the threads area's read of the open thread.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Point {
        ChannelRefresh,
        ThreadRead,
        CatchUp,
        Resync,
        Drain,
        SecondLook,
    }

    /// The point, the device, and the channel or the thread root.
    type Key = (Point, [u8; 16], [u8; 16]);

    struct Entry {
        /// Only a read whose head is past this sequence number waits.
        after: u64,
        go: watch::Sender<bool>,
        engaged: watch::Sender<bool>,
    }

    static HELD: Mutex<Option<HashMap<Key, Entry>>> = Mutex::new(None);

    fn held_map() -> std::sync::MutexGuard<'static, Option<HashMap<Key, Entry>>> {
        HELD.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A test's hold on one read: [`Hold::engaged`] answers once a read waits on it; dropping it lets the reads go.
    #[must_use = "dropping the hold releases it at once"]
    pub struct Hold {
        key: Key,
        engaged: watch::Receiver<bool>,
    }

    impl Hold {
        fn new(key: Key, after: u64) -> Self {
            let (engaged_tx, engaged) = watch::channel(false);
            held_map().get_or_insert_with(HashMap::new).insert(
                key,
                Entry {
                    after,
                    go: watch::channel(false).0,
                    engaged: engaged_tx,
                },
            );
            Self { key, engaged }
        }

        /// Waits until a read waits on this hold.
        pub async fn engaged(&mut self) {
            let _ = self.engaged.wait_for(|on| *on).await;
        }
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            if let Some(e) = held_map().as_mut().and_then(|m| m.remove(&self.key)) {
                e.go.send_replace(true);
            }
        }
    }

    /// Every re-read by `device`'s publisher of channel `channel` whose store is past sequence number `after` waits,
    /// once it took the head and before it marks the focused channel read, until the hold is dropped.
    pub fn hold_channel_refresh(device: [u8; 16], channel: [u8; 16], after: u64) -> Hold {
        Hold::new((Point::ChannelRefresh, device, channel), after)
    }

    /// Every read by `device` of the open thread `root` whose group is past sequence number `after` waits, once it took
    /// the head and before it marks the thread read, until the hold is dropped.
    pub fn hold_thread_read(device: [u8; 16], root: [u8; 16], after: u64) -> Hold {
        Hold::new((Point::ThreadRead, device, root), after)
    }

    /// Every catch-up of a group by `device`'s engine (the backlog a ready reads) waits before it reads anything, until
    /// the hold is dropped.
    pub fn hold_catch_up(device: [u8; 16]) -> Hold {
        Hold::new((Point::CatchUp, device, [0; 16]), 0)
    }

    /// Every rejoin of a group by `device`'s engine (what a ready starts when its list says the device is out) waits
    /// before it reports or asks anything, until the hold is dropped.
    pub fn hold_resync(device: [u8; 16]) -> Hold {
        Hold::new((Point::Resync, device, [0; 16]), 0)
    }

    /// Every drain of `group` by `device`'s engine waits once it picked a queued row and before it seals it, until the
    /// hold is dropped.
    pub fn hold_drain(device: [u8; 16], group: [u8; 16]) -> Hold {
        Hold::new((Point::Drain, device, group), 0)
    }

    /// Every second look by `device`'s engine at the removals it could not check waits before it reads or asks anything,
    /// until the hold is dropped.
    pub fn hold_second_look(device: [u8; 16]) -> Hold {
        Hold::new((Point::SecondLook, device, [0; 16]), 0)
    }

    async fn pass(key: Key, head: u64) {
        let rx = held_map().as_ref().and_then(|m| {
            m.get(&key).filter(|e| head > e.after).map(|e| {
                let rx = e.go.subscribe();
                e.engaged.send_replace(true);
                rx
            })
        });
        if let Some(mut rx) = rx {
            let _ = rx.wait_for(|go| *go).await;
        }
    }

    pub(crate) async fn channel_refresh(device: [u8; 16], channel: [u8; 16], head: u64) {
        pass((Point::ChannelRefresh, device, channel), head).await;
    }

    pub(crate) async fn thread_read(device: [u8; 16], root: [u8; 16], head: u64) {
        pass((Point::ThreadRead, device, root), head).await;
    }

    pub(crate) async fn drain(device: [u8; 16], group: [u8; 16]) {
        pass((Point::Drain, device, group), 1).await;
    }

    /// The group `client` holds for `channel`, unless it is gone.
    pub async fn group_of(
        client: &super::Client,
        channel: crate::state::ChannelId,
    ) -> Option<[u8; 16]> {
        let rows = client.inner.engine.groups().await;
        crate::state::channels::channel_group(channel, &rows)
            .filter(|g| g.state != 4)
            .map(|g| g.group_id)
    }

    /// Whether `client`'s engine still waits for `channel`'s backlog (the last ready's catch-up of its group); a
    /// channel whose group it does not hold answers no.
    pub async fn backlog_pending(client: &super::Client, channel: crate::state::ChannelId) -> bool {
        group_of(client, channel)
            .await
            .is_some_and(|g| client.inner.engine.backlog_pending(g))
    }

    /// `client`'s removal feeds have waited `by` longer for each device list they wait for. Answers whether any does.
    pub async fn age_list_waits(client: &super::Client, by: std::time::Duration) -> bool {
        client.inner.engine.age_list_waits(by).await
    }

    /// Whether `client`'s engine ran the last ready's job to its end ([`crate::sync::Engine::ready_job_done`]).
    pub fn ready_job_done(client: &super::Client) -> bool {
        client.inner.engine.ready_job_done()
    }

    pub(crate) async fn catch_up(device: [u8; 16]) {
        pass((Point::CatchUp, device, [0; 16]), 1).await;
    }

    /// Catch-ups read to their end (the apply hook's work done and the cursor stepped), by device and group.
    static CAUGHT_UP: Left = Mutex::new(None);

    /// A catch-up of `group` by `device`'s engine was read to its end.
    pub(crate) fn caught_up(device: [u8; 16], group: [u8; 16]) {
        *CAUGHT_UP
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .entry((device, group))
            .or_default() += 1;
    }

    /// How many catch-ups of `group` by `device`'s engine were read to their end so far.
    pub fn catch_ups_read(device: [u8; 16], group: [u8; 16]) -> u32 {
        CAUGHT_UP
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(|m| m.get(&(device, group)).copied())
            .unwrap_or(0)
    }

    /// Whether `client`'s engine holds a commit of `group` staged (built, not yet applied or dropped).
    pub async fn commit_staged(client: &super::Client, group: [u8; 16]) -> bool {
        client
            .inner
            .engine
            .row(group)
            .await
            .is_some_and(|r| r.pending_commit)
    }

    /// Whether nothing is queued or running on `group`'s lane in `client`'s engine.
    pub fn lane_idle(client: &super::Client, group: [u8; 16]) -> bool {
        client.inner.engine.lane_idle(group)
    }

    /// The catch-up a call send asks for after an epoch refusal ([`crate::features::call_send`]), waited for `within`
    /// at most: whether it answered that it read `group` to its end in time.
    pub async fn catch_up_for_a_send(
        client: &super::Client,
        group: [u8; 16],
        within: std::time::Duration,
    ) -> bool {
        crate::features::call_send::catch_up_within(&client.inner, group, within).await
    }

    pub(crate) async fn second_look(device: [u8; 16]) {
        pass((Point::SecondLook, device, [0; 16]), 1).await;
    }

    pub(crate) async fn resync(device: [u8; 16]) {
        pass((Point::Resync, device, [0; 16]), 1).await;
    }

    /// How often a fault still strikes, by device and group.
    type Left = Mutex<Option<HashMap<([u8; 16], [u8; 16]), u32>>>;
    static FAILING: Left = Mutex::new(None);
    static LOST: Left = Mutex::new(None);
    static REFUSED: Left = Mutex::new(None);

    fn arm(fault: &Left, device: [u8; 16], group: [u8; 16], n: u32) {
        if n == 0 {
            return;
        }
        fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get_or_insert_with(HashMap::new)
            .insert((device, group), n);
    }

    /// Whether `fault` strikes now; takes one off its count.
    fn strikes(fault: &Left, device: [u8; 16], group: [u8; 16]) -> bool {
        let mut fault = fault
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(left) = fault.as_mut().and_then(|m| m.get_mut(&(device, group))) else {
            return false;
        };
        *left -= 1;
        if *left == 0 {
            fault.as_mut().map(|m| m.remove(&(device, group)));
        }
        true
    }

    /// The next `n` catch-ups of `group` by `device`'s engine fail before they read anything, as a 503 `E_UNAVAILABLE`
    /// answer to their first page would (the ready's catch-up of a locked channel that failed, history.md § 4).
    pub fn fail_next_catch_up(device: [u8; 16], group: [u8; 16], n: u32) {
        arm(&FAILING, device, group, n);
    }

    /// Whether this catch-up of `group` by `device` is to fail ([`fail_next_catch_up`]).
    pub(crate) fn catch_up_fails(device: [u8; 16], group: [u8; 16]) -> bool {
        strikes(&FAILING, device, group)
    }

    /// The next `n` external joins of `group` by `device`'s engine are refused by its core, with `E_CORE_MLS`.
    pub fn refuse_next_join(device: [u8; 16], group: [u8; 16], n: u32) {
        arm(&REFUSED, device, group, n);
    }

    /// Whether this external join of `group` by `device` is to be refused ([`refuse_next_join`]).
    pub(crate) fn join_refused(device: [u8; 16], group: [u8; 16]) -> bool {
        strikes(&REFUSED, device, group)
    }

    /// The next message or handshake frame of `group` never reaches `device`'s engine: the one after it comes with a gap
    /// before it.
    pub fn lose_next_frame(device: [u8; 16], group: [u8; 16]) {
        arm(&LOST, device, group, 1);
    }

    /// Whether [`lose_next_frame`] still waits for its frame.
    pub fn frame_still_to_lose(device: [u8; 16], group: [u8; 16]) -> bool {
        LOST.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .and_then(|m| m.get(&(device, group)))
            .is_some_and(|left| *left > 0)
    }

    /// Whether this frame of `group` to `device` is to be lost ([`lose_next_frame`]).
    pub(crate) fn frame_lost(device: [u8; 16], group: [u8; 16]) -> bool {
        strikes(&LOST, device, group)
    }
}

/// Why a structure read failed: the HTTP status (0: none) and the error code, which are all the log says of it, and
/// what [`ClientError::Sync`] carries for a caller that reads the structure itself.
#[derive(Debug)]
struct StructureError {
    status: u16,
    code: String,
    message: String,
}

impl From<StructureError> for ClientError {
    fn from(e: StructureError) -> Self {
        Self::Sync(e.message)
    }
}

/// The wait before a failed structure read is tried again, after `previous` (0: the first): 1 s doubling to 30 s.
fn structure_retry_delay_ms(previous: u64) -> u64 {
    if previous == 0 {
        1_000
    } else {
        (previous * 2).min(30_000)
    }
}

/// The partial reads in a row ([`StructureRetry::partial`]) after which no retry follows. Each one reads every channel and
/// member again for a lock, and a fault of the roles route alone may never pass.
const MAX_PARTIAL_READS: u32 = 5;

/// The retry of a structure read that failed, or that landed without some community's privacy ([`Loaded::unread`]): one
/// wait at a time, which grows with each such read in a row (the two are counted apart).
#[derive(Default)]
struct StructureRetry {
    /// A read failed and none has landed since: the next retry (or ready) reads again.
    failed: bool,
    /// The newest read that failed (0: none): only a read started at or after it ends the failure, since an older one
    /// that lands later may not show what the failed one would have.
    failed_seq: u64,
    /// A wait is running: no second one is started.
    pending: bool,
    /// The wait before the last retry of a failed read (0: none since a read landed or a ready came).
    delay_ms: u64,
    /// The reads in a row that landed without some community's privacy: at [`MAX_PARTIAL_READS`] the retry gives up. The
    /// community stays owed, so the next structure read for any reason (an op 54, a ready) asks again. A read that
    /// lands with all the privacy it was to read and leaves none owed, or a ready, starts the count again.
    partial: u32,
    /// Which wait may still end the failure: a ready starts a new count, and the waits before it end unheard.
    generation: u64,
}

/// When a ready's run over the files to remove starts: a run leaves out the channels this account does not see, so it waits
/// until the list read after the ready is published.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FilesRun {
    None,
    AfterList,
    Now,
}

/// Reads the structure. `privacy` names the communities whose roles and overwrites are read too (`None`: every one); the
/// others are left out of `Loaded::private` and carry their flags ([`carry_private`]).
async fn load_structure(
    api: &Api,
    privacy: Option<&HashSet<CommunityId>>,
    early: &Early,
) -> Result<Loaded, StructureError> {
    STRUCTURE_REFUSALS
        .scope(Default::default(), read_structure(api, privacy, early))
        .await
}

/// Who hears of the channels of a structure read as each server's come, before the read is over ([`Update::Listed`]).
#[derive(Default)]
struct Early {
    /// The readies when the read began.
    readies: u64,
    inner: Option<Weak<Inner>>,
    updates: Option<mpsc::UnboundedSender<Update>>,
}

impl Early {
    /// The server a person looks at now.
    fn open(&self) -> Option<CommunityId> {
        let inner = self.inner.as_ref()?.upgrade()?;
        let channel = ChannelId(inner.engine().open_channel_now()?);
        inner.snapshot().channel(channel).map(|c| c.community_id)
    }

    fn listed(&self, channels: &[Channel]) {
        if let Some(updates) = &self.updates {
            let channels = channels.iter().map(|c| c.id).collect();
            let _ = updates.send(Update::Listed(self.readies, channels));
        }
    }
}

async fn read_structure(
    api: &Api,
    privacy: Option<&HashSet<CommunityId>>,
    early: &Early,
) -> Result<Loaded, StructureError> {
    let net = |e: crate::sync::api::ApiError| StructureError {
        status: e.status,
        message: e.code.clone(),
        code: e.code,
    };
    let decode = |e: &dyn std::fmt::Display| StructureError {
        status: 0,
        code: "E_DECODE".into(),
        message: e.to_string(),
    };
    let communities =
        decode_communities(&api.list_communities().await.map_err(net)?).map_err(|e| decode(&e))?;
    let mut channels = Vec::new();
    let mut members = HashMap::new();
    let mut private = HashMap::new();
    let mut unread = HashSet::new();
    let mut failure = None;
    // Every server's channels first, that of the open page before the others: they are what a page waits for.
    let mut left: Vec<CommunityId> = communities.iter().map(|c| c.id).collect();
    let mut lists = HashMap::new();
    while !left.is_empty() {
        let open = early.open();
        let next = left.iter().position(|c| Some(*c) == open).unwrap_or(0);
        let c = left.remove(next);
        let raw = api.list_channels(&c.0).await.map_err(net)?;
        let mut list = decode_channels(c, &raw).map_err(|e| decode(&e))?;
        list.sort_by_key(|ch| ch.position);
        early.listed(&list);
        lists.insert(c, list);
    }
    for c in &communities {
        channels.extend(lists.remove(&c.id).unwrap_or_default());
        if privacy.is_none_or(|due| due.contains(&c.id)) {
            match crate::features::roles::read_private(api, &c.id.0).await {
                Ok(hidden) => {
                    private.insert(c.id, hidden);
                }
                Err(e) => {
                    let owed = e.may_pass();
                    if owed {
                        unread.insert(c.id);
                    }
                    if owed || failure.is_none() {
                        failure = Some(e);
                    }
                }
            }
        }
        let mut all = Vec::new();
        for page in api.list_members(&c.id.0).await.map_err(net)? {
            all.extend(decode_members(&page).map_err(|e| decode(&e))?);
        }
        members.insert(c.id, all);
    }
    // One line a read, however many communities failed: of a failure that is read again, if there is one.
    if let Some(failure) = failure {
        log::warn!(
            "client: a channel privacy read failed: status class {} code {}",
            failure.status / 100,
            failure.code
        );
    }
    Ok(Loaded {
        communities,
        channels,
        members,
        private,
        unread,
        due: privacy.cloned(),
    })
}

tokio::task_local! {
    /// While a command runs under [`guarded`]: the stable code the Api refusal hook last recorded for it, so the
    /// command's failure with that same code is not recorded a second time (integration-1 follow-up 4).
    static REFUSAL_RECORDED: std::cell::RefCell<Option<String>>;
    /// While a structure read runs ([`load_structure`]): the codes the Api refusal hook recorded for it. One route
    /// failing for every community is then one entry in the diagnostics' short list, not one a community.
    static STRUCTURE_REFUSALS: std::cell::RefCell<HashSet<String>>;
}

/// Whether the Api refusal hook is to record `code`: always, but once in one structure read.
fn first_in_structure_read(code: &str) -> bool {
    STRUCTURE_REFUSALS
        .try_with(|seen| seen.borrow_mut().insert(code.to_owned()))
        .unwrap_or(true)
}

/// The Api refusal hook recorded `code`: a command running under [`guarded`] notes it (outside one, nothing to note).
fn refusal_recorded(code: &str) {
    let code = crate::features::diagnostics::stable_code(code).to_owned();
    let _ = REFUSAL_RECORDED.try_with(|r| *r.borrow_mut() = Some(code));
}

/// Spawns a send on `rt` ([`Client::send_text`], [`Inner::spawn_send`]). `f` queues the send (the engine puts it in the
/// outbox and tells the publisher its group changed, [`SyncHooks::group_changed`]) and answers. A queued send answers
/// once the publisher published the snapshot after that re-read (asked after it, on the same channel): a caller reading
/// the state after the answer sees its pending post or action (#238: the sender's own post was missing from its
/// timeline while its publisher was busy). The send was queued whatever happens next, so a wait cut short (the client
/// shut its runtime down and the task is dropped, or the publisher stopped) still answers what `f` answered, never
/// [`ClientError::Stopped`]. `f` is scoped here, on the caller's thread, so a send made inside [`waited`] keeps the
/// dialog's deadline ([`dialog_scoped`]).
fn spawn_send_on<T: Send + 'static>(
    rt: &tokio::runtime::Handle,
    updates: mpsc::UnboundedSender<Update>,
    f: impl std::future::Future<Output = Result<T, ClientError>> + Send + 'static,
) -> oneshot::Receiver<Result<T, ClientError>> {
    let (tx, rx) = oneshot::channel();
    let f = dialog_scoped(f);
    let held = crate::features::sending::starting();
    rt.spawn(send_task(updates, tx, held, f));
    rx
}

/// [`spawn_send_on`]'s task.
async fn send_task<T>(
    updates: mpsc::UnboundedSender<Update>,
    tx: oneshot::Sender<Result<T, ClientError>>,
    held: Option<crate::features::sending::Held>,
    f: impl std::future::Future<Output = Result<T, ClientError>>,
) {
    let answer = guarded(f, &updates).await;
    let queued = answer.is_ok();
    let answer = AnswerOnDrop {
        tx: Some(tx),
        answer: Some(answer),
    };
    if let Some(held) = &held {
        if queued {
            held.queued();
        } else {
            // Before its row goes: a field that draws then takes the text back.
            held.refused();
        }
    }
    let unshow = move |s: &mut AppState| {
        if let Some(held) = held {
            held.unshow(s);
        }
    };
    if !queued {
        let _ = updates.send(Update::Apply(Box::new(unshow)));
    } else {
        let (done, published) = oneshot::channel();
        if updates
            .send(Update::ApplyPublished(Box::new(unshow), done))
            .is_ok()
        {
            let _ = published.await;
        }
    }
    drop(answer);
}

/// An answer sent when it drops: at the end of [`send_task`], or when the task is dropped while it waits.
struct AnswerOnDrop<T> {
    tx: Option<oneshot::Sender<Result<T, ClientError>>>,
    answer: Option<Result<T, ClientError>>,
}

impl<T> Drop for AnswerOnDrop<T> {
    fn drop(&mut self) {
        if let (Some(tx), Some(answer)) = (self.tx.take(), self.answer.take()) {
            let _ = tx.send(answer);
        }
    }
}

/// An action's answer, also when it unwinds: then [`ClientError::Stopped`], never a dropped oneshot. The unwind is also
/// reported to the publisher ([`Update::Panicked`]): a core call on a poisoned core is the publisher's `Failed`
/// already, and any other panic means engine code stopped half way (a lane, a timer, an outbox row), so the client fails
/// as for a poisoned core instead of carrying on as if nothing happened.
async fn guarded<T>(
    f: impl std::future::Future<Output = Result<T, ClientError>>,
    updates: &mpsc::UnboundedSender<Update>,
) -> Result<T, ClientError> {
    use futures_util::FutureExt;
    let (answer, recorded) = REFUSAL_RECORDED
        .scope(std::cell::RefCell::new(None), async {
            let answer = std::panic::AssertUnwindSafe(f).catch_unwind().await;
            (answer, REFUSAL_RECORDED.with(|r| r.borrow_mut().take()))
        })
        .await;
    match answer {
        Ok(Err(e)) => {
            // A failed command is recorded in the diagnostics by its stable code (Task 24), unless the Api refusal hook
            // recorded this very code for it already.
            let code = crate::features::diagnostics::client_error_code(&e);
            if recorded.as_deref() != Some(code) {
                let _ = updates.send(Update::Apply(Box::new(
                    crate::features::diagnostics::error_update(code),
                )));
            }
            Err(e)
        }
        Ok(answer) => answer,
        Err(_) => {
            let _ = updates.send(Update::Panicked);
            Err(ClientError::Stopped)
        }
    }
}

/// controller.ts `checkInstanceSignerPin`: the instance's external-sender key, read over the device's authenticated
/// session, must be the one this device pinned at enrolment (the core writes only a missing pin, as for a store
/// enrolled before the check existed, and refuses a changed one or another instance). A refusal fails the start closed.
pub(crate) async fn check_instance_signer_pin(
    core: &CoreHandle,
    instance: &crate::sync::api::InstanceInfo,
) -> Result<(), ClientError> {
    let (id, key) = (instance.instance_id, instance.external_sender_pub);
    with_core(core, move |c| c.instance_signer_key_pin(&id, &key))
        .await
        .map_err(|e| ClientError::Sync(e.code.to_string()))
}

/// controller.ts `mintTicket`: before every gateway connection attempt (the reconnects included) the instance's signer
/// key is read over the session again and held to the pin, as at the start ([`check_instance_signer_pin`]). An instance
/// that cannot be read now (unreachable, a 5xx) is tried again after the backoff; a read refused 401 (the device revoked)
/// ends the gateway as revoked, so the renewal and sign-out path runs; a changed key or another instance stops the
/// gateway, closed (`failInstanceSignerPin`). A document that does not decode (a login page in front of the instance) names
/// no other instance: it is tried again too, and no socket is opened until the check has passed.
/// The document of the pinned instance also says what it can do ([`crate::state::reports::Features`]): an update of the
/// host restarts it, so every connection reads it anew.
fn pin_check(
    api: Arc<Api>,
    core: CoreHandle,
    updates: mpsc::UnboundedSender<Update>,
    files: crate::sync::file_removals::FileGate,
) -> crate::gateway::PreConnect {
    Arc::new(move || {
        let (api, core, updates) = (api.clone(), core.clone(), updates.clone());
        let files = files.clone();
        Box::pin(async move {
            let read = api.get_instance().await;
            let pinned = match &read {
                Ok(instance) => Some(check_instance_signer_pin(&core, instance).await),
                Err(_) => None,
            };
            if let (Ok(instance), Some(Ok(()))) = (&read, &pinned) {
                let features = instance.features;
                #[cfg(feature = "testing")]
                let features = older_host::features(&core, features).await;
                files.host(features.file_removals());
                let _ = updates.send(Update::Apply(Box::new(move |s| {
                    s.reports.features = features;
                })));
            }
            let verdict = pin_verdict(read.as_ref().map(|_| ()), pinned);
            if verdict == crate::gateway::PreConnectVerdict::Refuse {
                // At once: the publisher hears of it later, and requests are on their way meanwhile.
                api.close();
            }
            verdict
        })
    })
}

/// Test-only (feature `testing`): a device whose host says that it has no features, as an older one does.
#[cfg(feature = "testing")]
pub mod older_host {
    use std::collections::HashSet;
    use std::sync::Mutex;

    use crate::state::reports::Features;
    use crate::sync::api::{CoreHandle, Identity, with_core};

    static DEVICES: Mutex<Option<HashSet<[u8; 16]>>> = Mutex::new(None);

    fn devices() -> std::sync::MutexGuard<'static, Option<HashSet<[u8; 16]>>> {
        DEVICES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Whether `device`'s host is an older one, from its next connection on.
    pub fn set(device: [u8; 16], older: bool) {
        let mut devices = devices();
        let devices = devices.get_or_insert_with(HashSet::new);
        if older {
            devices.insert(device);
        } else {
            devices.remove(&device);
        }
    }

    pub(super) async fn features(core: &CoreHandle, read: Features) -> Features {
        if devices().as_ref().is_none_or(HashSet::is_empty) {
            return read;
        }
        let own = with_core(core, |c| c.identity()).await.ok();
        let own = own.and_then(|raw| Identity::decode(&raw)?.device_id);
        match own.filter(|d| devices().as_ref().is_some_and(|s| s.contains(d))) {
            Some(_) => Features::default(),
            None => read,
        }
    }
}

/// [`pin_check`]'s verdict from the instance read (`Err`: its refusal) and, once read, the pin check.
pub(crate) fn pin_verdict(
    read: Result<(), &crate::sync::api::ApiError>,
    pinned: Option<Result<(), ClientError>>,
) -> crate::gateway::PreConnectVerdict {
    use crate::gateway::PreConnectVerdict as V;
    match (read, pinned) {
        // An authenticated read refused 401 after `http_call`'s own re-establish: the renewal finds out whether the
        // device is revoked (controller.ts: a refused `establish` enters Revoked).
        (Err(e), _) if e.status == 401 => V::Revoked,
        (Err(_), _) => V::Retry,
        (Ok(()), Some(Ok(()))) => V::Go,
        // Review HL m1: only the core's pin refusals (a changed key, another instance) fail closed, as
        // controller.ts `checkInstanceSignerPin` does; any other error (a busy store) is tried again.
        (Ok(()), Some(Err(ClientError::Sync(code))))
            if code == "E_CORE_STATE" || code == "E_CORE_INPUT" =>
        {
            V::Refuse
        }
        (Ok(()), Some(Err(_))) => V::Retry,
        (Ok(()), None) => V::Refuse,
    }
}

/// signup.ts `publishDeviceList`'s 409 branch, before any adoption: what the served list's version says about this
/// device's unpublished candidate.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ListConflict {
    /// No list is served, or an older one than the candidate: the 409 stands (a list race).
    Race,
    /// The instance serves the candidate's version or a newer one (a PUT whose answer was lost, or a later list): the
    /// served list is adopted through the core's verified update, and decides whether this device is listed.
    Adopt,
}

pub(crate) fn list_conflict(served_version: Option<u64>, candidate_version: u64) -> ListConflict {
    match served_version {
        Some(v) if v >= candidate_version => ListConflict::Adopt,
        _ => ListConflict::Race,
    }
}

/// The version of a signed device-list body (`[version, ...]`).
fn list_body_version(body: &[u8]) -> Option<u64> {
    let v = crate::sync::value::decode(body).ok()?;
    crate::sync::value::uint(&crate::sync::value::arr(&v, 4).ok()?[0]).ok()
}

/// Why a step of a start ended.
enum StepFailed {
    /// 401 with this code, though the device holds a session. The device's own key decides what that means: the start asks
    /// for a session again ([`settle_session`]).
    Unauthenticated(String),
    Error(ClientError),
}

impl From<ClientError> for StepFailed {
    fn from(e: ClientError) -> Self {
        Self::Error(e)
    }
}

impl From<SessionError> for StepFailed {
    fn from(e: SessionError) -> Self {
        Self::Error(match e {
            SessionError::NoIdentity => ClientError::NoIdentity,
            SessionError::Revoked | SessionError::Scope => ClientError::Revoked,
            // [`start_session`] puts the name in.
            SessionError::Deleted => ClientError::AccountDeleted {
                username: ScreenName::default(),
            },
            SessionError::Api(a) if a.status == 0 => ClientError::Network(a.detail),
            SessionError::Api(a) => ClientError::Sync(a.code),
            // The code the start's own pin check answers ([`check_instance_signer_pin`]).
            SessionError::OtherHost => ClientError::Sync(AccountFailure::OtherHost.code().into()),
            SessionError::Restored => ClientError::ServerRestored,
            SessionError::Core(c) => ClientError::Sync(c),
        })
    }
}

impl From<crate::sync::api::ApiError> for StepFailed {
    fn from(e: crate::sync::api::ApiError) -> Self {
        match e.status {
            401 => Self::Unauthenticated(e.code),
            0 => Self::Error(ClientError::Network(e.detail)),
            _ => Self::Error(ClientError::Sync(e.code)),
        }
    }
}

/// How often a start asks again after an answer that is no verdict: its caller waits for it.
const START_RETRIES: u32 = 2;

/// [`settle_session`]'s waits for a start: a 401 that says nothing about the device, a 429 and a fault of the host are
/// asked again [`START_RETRIES`] times. Everything else ends the start at once: an instance that cannot be reached, and one
/// that asks for more time than [`SHORT_WAIT`], since its caller waits with it.
fn start_retry(n: u32, e: &SessionError) -> Option<Duration> {
    let passing =
        matches!(e, SessionError::Api(a) if matches!(a.status, 401 | 429) || a.status >= 500);
    (passing && n <= START_RETRIES && asked_wait(e) <= SHORT_WAIT).then(|| renewal_backoff(n))
}

/// What [`Client::start`] asks the instance before the client runs: a session, then [`start_steps`]. A step refused 401
/// starts over with a new session, which finds out whether the device was removed. If it was not, the refusal is a fault,
/// and one that stays ends the start with its code.
async fn start_session(
    api: &Api,
    core: &CoreHandle,
    user: &[u8; 16],
    device: &[u8; 16],
) -> Result<(crate::sync::api::InstanceInfo, bool), ClientError> {
    let mut refused = 0u32;
    loop {
        let steps = async {
            let session = || async {
                match refused {
                    0 => api.ensure_session(now_s()).await,
                    // The stored session is the one that was refused.
                    _ => api.establish().await,
                }
            };
            settle_session(session, || api.removal_stands(), start_retry).await?;
            start_steps(api, core, user, device).await
        };
        match steps.await {
            Ok(started) => return Ok(started),
            Err(StepFailed::Error(ClientError::AccountDeleted { .. })) => {
                let raw = with_core(core, |c| c.identity()).await.ok();
                let own = raw.and_then(|raw| Identity::decode(&raw));
                return Err(ClientError::AccountDeleted {
                    username: ScreenName(own.map_or_else(String::new, |i| i.username)),
                });
            }
            Err(StepFailed::Error(e)) => return Err(e),
            Err(StepFailed::Unauthenticated(code)) if refused == START_RETRIES => {
                return Err(ClientError::Sync(code));
            }
            Err(StepFailed::Unauthenticated(_)) => {
                // The first time at once: a removed device waits for its confirmation already.
                if refused > 0 {
                    tokio::time::sleep(spread(renewal_backoff(refused))).await;
                }
                refused += 1;
            }
        }
    }
}

/// What a start asks over its session: the instance document, and whether the account owes a second factor.
async fn start_steps(
    api: &Api,
    core: &CoreHandle,
    user: &[u8; 16],
    device: &[u8; 16],
) -> Result<(crate::sync::api::InstanceInfo, bool), StepFailed> {
    let instance = api.get_instance().await.map_err(|e| match e.status {
        401 => StepFailed::from(e),
        _ => StepFailed::Error(ClientError::Network(e.to_string())),
    })?;
    // controller.ts `enterReady` (b) and (c), (d): the instance's signer key against the pin, then a list this device has
    // not published yet (a sign-in whose publish failed after the core wrote the enrolment), then an enrolled session in
    // place of the pending one it may still hold.
    check_instance_signer_pin(core, &instance).await?;
    if !list_published(core).await {
        publish_own_list(api, core, user, device).await?;
    }
    // The account is finished: no sign-up may take it for one of its own any more, also when its list is open again.
    with_core(core, |c| c.setting_delete(ACCOUNT_SENT_KEY))
        .await
        .map_err(|e| ClientError::Sync(e.code.to_string()))?;
    // controller.ts `enterReady`'s factor gate: an account that owes a second factor stops at factor setup, with no
    // gateway (the instance refuses it until a factor is added).
    let owed = factors_owed(api).await?;
    // controller.ts `keyPackagesOwed`: a device's first batch goes up before it is ready (before any join), past the
    // factor gate (an owed factor refuses it). The instance's own count decides, so a device that already has its batch
    // publishes nothing; a refusal is left to the ready's refill.
    if !owed {
        let _ = crate::account::top_up_key_packages(core, api).await;
    }
    Ok((instance, owed))
}

/// Whether the store marks this device's list as published.
async fn list_published(core: &CoreHandle) -> bool {
    with_core(core, |c| c.identity())
        .await
        .ok()
        .and_then(|raw| Identity::decode(&raw))
        .is_some_and(|i| i.list_published)
}

/// signup.ts `publishDeviceList` for a store whose own list is not published yet, then session.ts `establish` for the
/// enrolled session the list makes possible. A 409 whose served list is at least the candidate's version is adopted
/// (verified by the core, a page at a time); one that leaves this device out (`E_DEVICE_UNLISTED`) is a revocation, as
/// at the web's ready. An older or missing one is a list race. A 401 is no verdict here ([`StepFailed::Unauthenticated`]).
async fn publish_own_list(
    api: &Api,
    core: &CoreHandle,
    user: &[u8; 16],
    device: &[u8; 16],
) -> Result<(), StepFailed> {
    let body = with_core(core, |c| c.device_list_body())
        .await
        .map_err(|e| ClientError::Sync(e.code.to_string()))?;
    let candidate = list_body_version(&body).ok_or_else(|| ClientError::Sync("E_DECODE".into()))?;
    match api.put_device_list(user, body).await {
        Ok(()) => {}
        Err(e) if e.status == 409 => {
            let served = api.get_device_list(user).await?;
            if list_conflict(served.map(|s| s.version), candidate) == ListConflict::Race {
                return Err(ClientError::Sync("E_LIST_RACE".into()).into());
            }
            // controller.ts `enterReady`: a served list that leaves this enrolled device out (`E_DEVICE_UNLISTED` at
            // phase 2) is a revocation, as a refused session is.
            if !crate::features::devices::adopt_served_list(api, core, user, device).await? {
                return Err(ClientError::Revoked.into());
            }
        }
        Err(e) => return Err(e.into()),
    }
    if !list_published(core).await {
        with_core(core, |c| c.device_list_published())
            .await
            .map_err(|e| ClientError::Sync(e.code.to_string()))?;
    }
    Ok(settle_session(|| api.establish(), || api.removal_stands(), start_retry).await?)
}

/// routes.ts `getFactors`' `owed` (`GET /v1/auth/factors`, element 0): whether the account owes a second factor.
async fn factors_owed(api: &Api) -> Result<bool, crate::sync::api::ApiError> {
    use crate::http::routes::{self as r, NoBody, Raw};
    let Raw(raw) = api.http_call::<r::GetFactors>(&[], NoBody, true).await?;
    let decode =
        |e: crate::sync::value::DecodeError| crate::sync::api::ApiError::local(0, "E_DECODE", e.0);
    let v = crate::sync::value::decode(&raw).map_err(decode)?;
    let a = crate::sync::value::at_least(&v, 5).map_err(decode)?;
    Ok(crate::sync::value::uint(&a[0]).map_err(decode)? == 1)
}

/// What a refused session (gateway 4004, 4003, upgrade 401) leads to.
#[derive(Debug, PartialEq, Eq)]
enum OnRefused {
    /// Start a renewal after this wait.
    Renew(Duration),
    /// A renewal is already out: its verdict decides (a gateway the app reconnected on the old token was refused).
    Wait,
}

/// What a finished renewal leads to.
#[derive(Debug, PartialEq, Eq)]
enum AfterRenewal {
    /// Start a gateway on the new session.
    Restart,
    /// The app took the connection down meanwhile: its own reconnect uses the new session.
    Stay,
    SignOut(Ended),
    /// The store has no identity: the client fails ([`AccountFailure::Broken`]).
    Fail,
    /// The client fails closed ([`AccountFailure::OtherHost`]).
    OtherHost,
    /// The client ends as for a removal, with its own cause ([`AccountFailure::ServerRestored`]).
    Restored,
    /// The account owes a second factor: factor setup, with no gateway.
    FactorSetup,
}

/// The renewals of refused sessions, one at a time. A session the instance issues and then refuses again is no verdict
/// about the device (its own answer to the device key is, [`settle_session`]): it is renewed again, after a longer wait each time.
#[derive(Debug, Default)]
struct RenewGate {
    in_flight: bool,
    /// The renewals since a ready that lasted.
    count: u32,
    /// When the last renewal asked, or is going to.
    started: Option<tokio::time::Instant>,
    /// A ready came since then.
    ready: bool,
    /// A gateway reached ready while the renewal was out (the app reconnected meanwhile, on a session the HTTP
    /// layer's own re-authentication had already renewed): that gateway is working, and the renewal must not restart it.
    ready_meanwhile: bool,
}

impl RenewGate {
    fn refused(&mut self) -> OnRefused {
        if self.in_flight {
            return OnRefused::Wait;
        }
        // Not at the ready itself: an instance that ends every connection right after its ready would then be asked for a
        // session again and again without a wait.
        if self.ready && self.started.is_none_or(|at| at.elapsed() >= RENEWAL_PACE) {
            self.count = 0;
        }
        let wait = match self.count {
            0 => Duration::ZERO,
            n => spread(renewal_backoff(n)),
        };
        *self = Self {
            in_flight: true,
            count: self.count.saturating_add(1),
            started: Some(tokio::time::Instant::now() + wait),
            ready: false,
            ready_meanwhile: false,
        };
        OnRefused::Renew(wait)
    }

    fn done(&mut self, outcome: Renewal, app_offline: bool) -> AfterRenewal {
        self.in_flight = false;
        let ready_meanwhile = std::mem::take(&mut self.ready_meanwhile);
        match outcome {
            Renewal::SignedOut(why) => AfterRenewal::SignOut(why),
            Renewal::NoIdentity => AfterRenewal::Fail,
            Renewal::OtherHost => AfterRenewal::OtherHost,
            Renewal::Restored => AfterRenewal::Restored,
            Renewal::FactorOwed => AfterRenewal::FactorSetup,
            Renewal::Renewed if app_offline || ready_meanwhile => AfterRenewal::Stay,
            Renewal::Renewed => AfterRenewal::Restart,
        }
    }

    fn ready(&mut self) {
        self.ready = true;
        if self.in_flight {
            self.ready_meanwhile = true;
        }
    }
}

/// The account phase once a gateway is ready: a ready never undoes a final verdict (revoked, a failed core) nor the
/// factor the account owes.
fn phase_on_ready(current: AccountPhase) -> AccountPhase {
    match current {
        AccountPhase::Revoked | AccountPhase::Failed | AccountPhase::FactorSetup => current,
        _ => AccountPhase::Ready,
    }
}

/// How a re-establishment of a refused session ended.
#[derive(Debug, PartialEq, Eq)]
enum Renewal {
    Renewed,
    /// The instance refused this device twice, [`REVOKE_CONFIRM`] apart, and it was a removal ([`Api::removal_stands`]).
    SignedOut(Ended),
    /// The store holds no identity to establish a session with.
    NoIdentity,
    /// The host is not the pinned instance.
    OtherHost,
    /// The instance was restored from a backup and does not know this device.
    Restored,
    /// Renewed, and the account owes a second factor (the factor read after the renewal).
    FactorOwed,
}

/// How long a search hit's jump waits for a conversation's timeline that is not published yet (Shell.tsx:1765-1777).
const FIND_WAIT: Duration = Duration::from_millis(1000);

/// [`Client::find_loaded`]'s loop (Shell.tsx:1760-1785): the row is there when `seq` is a readable item of the timeline;
/// while it is not and the timeline has earlier rows, one more page is loaded, and a load that changes nothing ends it.
async fn find_row(
    state: &mut watch::Receiver<Arc<AppState>>,
    updates: &mpsc::UnboundedSender<Update>,
    channel: ChannelId,
    since: u64,
    is: impl Fn(&TimelineItem) -> bool,
) -> Option<String> {
    let published = state.wait_for(|s| s.timelines.contains_key(&channel));
    tokio::time::timeout(FIND_WAIT, published)
        .await
        .ok()?
        .ok()?;
    loop {
        let before = state.borrow().timelines.get(&channel)?.clone();
        if let Some(item) = before.items.iter().find(|i| is(i)) {
            return Some(item.key.clone());
        }
        let past = before.items.first().is_some_and(|i| i.ts < since);
        if past || !before.has_earlier {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        updates.send(Update::LoadEarlier(channel, tx)).ok()?;
        rx.await.ok()?.ok()?;
        if state.borrow().timelines.get(&channel) == Some(&before) {
            return None;
        }
    }
}

/// How far apart the instance must refuse this device's session twice before the device counts as removed ([`settle_session`]).
pub const REVOKE_CONFIRM: Duration = Duration::from_secs(3);

/// How long after a renewal a ready counts as one that lasts, and starts the waits between renewals over ([`RenewGate`]).
const RENEWAL_PACE: Duration = Duration::from_secs(30);

/// How long a refusal waits for the second one that makes it a removal: two that lie further apart are two faults.
const REFUSAL_COUNTS: Duration = Duration::from_secs(60);

/// When the instance first refused this device. By two clocks: the runtime's stands still while the computer sleeps, and
/// the computer's can be set.
#[derive(Clone, Copy)]
struct RefusedAt {
    ran: tokio::time::Instant,
    clock: std::time::SystemTime,
}

impl RefusedAt {
    fn now() -> Self {
        Self {
            ran: tokio::time::Instant::now(),
            clock: std::time::SystemTime::now(),
        }
    }

    fn counts(self) -> bool {
        still_counts(self.ran.elapsed(), self.clock.elapsed().unwrap_or_default())
    }
}

/// Whether a refusal so long ago, by each clock, still waits for its second one.
fn still_counts(ran: Duration, clock: Duration) -> bool {
    ran.max(clock) <= REFUSAL_COUNTS
}

/// The longest an instance's own "ask again in" (a 429's, a 503's) is followed.
const LONGEST_ASKED: Duration = Duration::from_secs(300);

/// How long the instance asked to be left alone, at most [`LONGEST_ASKED`].
fn asked_wait(e: &SessionError) -> Duration {
    match e {
        SessionError::Api(answer) => answer.asked_wait().min(LONGEST_ASKED),
        _ => Duration::ZERO,
    }
}

/// The wait before the `n`th retry of a re-establishment that did not reach a verdict: 1 s doubling to 30 s.
fn renewal_backoff(n: u32) -> Duration {
    Duration::from_secs((1u64 << n.saturating_sub(1).min(5)).min(30))
}

/// Asks for a session until there is a verdict about this device. The one rule for a removal, at a start ([`start_session`])
/// and in a running client ([`renew`]): the instance refuses the device's key (or issues a session of a scope it cannot
/// use) and refuses it again [`REVOKE_CONFIRM`] to [`REFUSAL_COUNTS`] later, and `stands` finds that it is a removal ([`Api::removal_stands`]).
/// Only then is the answer [`SessionError::Revoked`], [`SessionError::Deleted`] or [`SessionError::Scope`]: a host that has just started, or an old
/// one whose database is busy, can refuse a device once that was never removed.
///
/// Anything else (the instance unreachable, a 5xx, a proxy's answer, a store hiccup) is asked again after `retry` of how
/// many there were, no sooner than the instance asked for, and is the answer when `retry` gives no wait. An answer of
/// another kind to the device's key starts the confirmation over. No answer at all does not, nor does a 429, or a bad
/// network and whoever else uses up the instance's allowance for this device would put a removal off. No identity in the
/// store, another host and a restored one end it at once.
async fn settle_session<F, Fut, S, Stands>(
    mut establish: F,
    mut stands: S,
    retry: impl Fn(u32, &SessionError) -> Option<Duration>,
) -> Result<(), SessionError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), SessionError>>,
    S: FnMut() -> Stands,
    Stands: std::future::Future<Output = Result<(), SessionError>>,
{
    let mut retries = 0u32;
    let mut refused: Option<RefusedAt> = None;
    loop {
        let Err(mut e) = establish().await else {
            return Ok(());
        };
        if matches!(
            e,
            SessionError::Revoked | SessionError::Deleted | SessionError::Scope
        ) {
            if !refused.is_some_and(RefusedAt::counts) {
                refused = Some(RefusedAt::now());
                tokio::time::sleep(spread(REVOKE_CONFIRM)).await;
                continue;
            }
            match stands().await {
                Ok(()) => return Err(e),
                Err(unsure) => e = unsure,
            }
        } else if matches!(&e, SessionError::Api(answer) if !matches!(answer.status, 0 | 429)) {
            refused = None;
        }
        if !matches!(e, SessionError::Api(_) | SessionError::Core(_)) {
            return Err(e);
        }
        retries += 1;
        match retry(retries, &e) {
            Some(wait) => tokio::time::sleep(spread(wait.max(asked_wait(&e)))).await,
            None => return Err(e),
        }
    }
}

/// [`settle_session`] for a running client, which asks for as long as it takes, `backoff(n)` apart.
async fn renew<F, Fut, S, Stands>(
    mut establish: F,
    mut stands: S,
    backoff: impl Fn(u32) -> Duration,
) -> Renewal
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<(), SessionError>>,
    S: FnMut() -> Stands,
    Stands: std::future::Future<Output = Result<(), SessionError>>,
{
    loop {
        match settle_session(&mut establish, &mut stands, |n, _| Some(backoff(n))).await {
            Ok(()) => return Renewal::Renewed,
            Err(SessionError::NoIdentity) => return Renewal::NoIdentity,
            Err(SessionError::OtherHost) => return Renewal::OtherHost,
            Err(SessionError::Restored) => return Renewal::Restored,
            Err(SessionError::Revoked | SessionError::Scope) => {
                return Renewal::SignedOut(Ended::Refused);
            }
            Err(SessionError::Deleted) => return Renewal::SignedOut(Ended::Deleted),
            // Never the answer while every retry has a wait, and no verdict if it were.
            Err(SessionError::Api(_) | SessionError::Core(_)) => {}
        }
    }
}

/// An open conversation's page ([`Client::open_page`]).
struct OpenPage {
    /// How many views show it (each window opens it on its own); it closes when the last lets go.
    holders: u32,
    /// The rows its timeline reads: [`TIMELINE_PAGE`] on every open, a page more for each "load earlier".
    limit: u32,
}

/// Owns the [`AppState`] and publishes every change.
struct Publisher {
    state: AppState,
    tx: watch::Sender<Arc<AppState>>,
    core: CoreHandle,
    engine: Arc<Engine>,
    api: Arc<Api>,
    link: Arc<Link>,
    updates: mpsc::UnboundedSender<Update>,
    own_user: [u8; 16],
    own_device: [u8; 16],
    focus: Option<ChannelId>,
    /// How many of the UI's focus changes [`Self::focus`] has taken ([`Link::focus_asked`] counts those asked for).
    focus_taken: u64,
    /// The channel "Mark unread" holds (top level): nothing marks it read until focus moves.
    held: Option<DividerKey>,
    /// A channel focused before its backlog arrived (the launch's restored focus, before the first ready or before that
    /// ready's catch-up of it): the first rows that do are what the divider marks, so the divider is taken when they
    /// come, before the auto-read. Ends with the capture, with the catch-up read to the end, or when focus moves.
    settling: Option<ChannelId>,
    /// The open conversations and their pages (controller.ts `open`, `OpenChannel.limit`): a channel not listed reads one
    /// page.
    pages: HashMap<ChannelId, OpenPage>,
    /// This turn read every listed channel ([`Self::on_loaded`]): what it was asked to read again before is read.
    read_all: bool,
    /// Behind the update in hand the turn has another list, or the end of the account ([`Update::outranks`]): no page is
    /// shown before that is taken.
    outranked: bool,
    not_member: HashSet<GroupId>,
    /// The groups this device waits to be let back into ([`Membership::Waiting`]).
    waiting: HashSet<GroupId>,
    /// The communities whose roles and overwrites the next structure read fetches (the lock in the channel list): `None`
    /// is every community (the first read, a ready, a refresh), `Some` the ones an op 54 named since the last read and
    /// those whose read failed for now or did not land. Every other community keeps its flags ([`carry_private`]), so a
    /// re-read costs two requests, not two per community.
    privacy_due: Option<HashSet<CommunityId>>,
    resyncing: HashSet<GroupId>,
    /// The communities the last structure load listed, with their names (`None` before the first): one listed again
    /// after a load left it out (a kick, a lifted ban or a leave, then a join) is the engine's [`Engine::rejoined`],
    /// and one a load leaves out that this account did not leave is a removal notice.
    listed: Option<HashMap<CommunityId, String>>,
    /// The ready's resyncs still out (reported resyncing, no answer yet) when the first structure load landed, for the
    /// servers it listed but could not tell were joined again (no earlier list to compare with, and none of their groups
    /// reported not-member yet), with each group's server. Such a resync was refused before the readmission, and its
    /// not-member report can land after the list that already shows the server: that report is the server joined again
    /// ([`Self::not_member_after_list`]). Each group answers once; a member report and the next ready end the window, so
    /// an ordinary not-member later in the session is never a rejoin.
    first_list_resyncs: HashMap<GroupId, CommunityId>,
    /// The servers a late not-member report counted as joined again in that window: a second group's report only
    /// resyncs (the removal feeds are read once).
    late_rejoined: HashSet<CommunityId>,
    /// Shared with [`Inner::self_removed`].
    self_removed: Arc<Mutex<SelfRemoved>>,
    /// The last removal notice's id.
    removal_seq: u64,
    /// The renewals of refused sessions (one at a time).
    renew: RenewGate,
    /// The account's upkeep, started on every ready.
    upkeep: Arc<Upkeep>,
    /// The client, once built (what the account and removal entry points take).
    inner: Arc<OnceLock<Weak<Inner>>>,
    /// A ready came since the last structure load: the next one reads the removal feeds first.
    removals_due: bool,
    /// The ready ([`crate::state::ConnectionState::readies`]) after which each channel's timeline was last read.
    read_since: HashMap<ChannelId, u64>,
    /// The lists kept for the next start, and how often they were given to it. None: it did not open.
    kept: Option<Arc<crate::kept::Kept>>,
    kept_writes: u64,
    /// The files of messages this device removed, asked for once per ready (`features::moderation::files`).
    files_run: FilesRun,
    /// Which structure read's answer may still land (an older one finishing late is dropped).
    structure: ReadOrder,
    /// The retry of a failed structure read.
    structure_retry: StructureRetry,
    /// Which timelines may not be read yet because a removal feed is unread (shared with [`Inner::stored_access`]).
    removals: SharedGate,
    taps: Taps,
}

fn lock_taps(taps: &Taps) -> std::sync::MutexGuard<'_, Vec<mpsc::UnboundedSender<Arc<AppState>>>> {
    taps.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The text groups whose timelines wait for their removal feed after `rejoined` servers were joined again
/// ([`Publisher::joined_again`]): each channel's group and each community text row of those servers, but no gone row
/// (state 4). A gone row shows no timeline, its feed is not read while it is gone, and the core call that turns it
/// active again marks it owed ([`crate::sync::RemovalsOwed`]); held, it kept the gate's one backoff at 5 min.
fn rejoin_holds(
    rejoined: &[CommunityId],
    channels: &[Channel],
    rows: &[GroupRow],
) -> HashSet<[u8; 16]> {
    let gone: HashSet<[u8; 16]> = rows
        .iter()
        .filter(|r| r.state == 4)
        .map(|r| r.group_id)
        .collect();
    channels
        .iter()
        .filter(|c| rejoined.contains(&c.community_id))
        .filter_map(|c| c.text_group_id.map(|g| g.0))
        .chain(
            rows.iter()
                .filter(|r| {
                    r.kind == 0
                        && r.community_id
                            .is_some_and(|c| rejoined.contains(&CommunityId(c)))
                })
                .map(|r| r.group_id),
        )
        .filter(|g| !gone.contains(g))
        .collect()
}

/// The publisher's [`RemovalGate`], shared with the readers of stored messages ([`Inner::stored_access`]).
type SharedGate = Arc<Mutex<RemovalGate>>;

fn gate(g: &Mutex<RemovalGate>) -> std::sync::MutexGuard<'_, RemovalGate> {
    g.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a reader of a group's stored messages may do now ([`stored_access`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoredAccess {
    /// Read and show them.
    Read,
    /// The group's removal feed was not read since the last ready: what is shown stays, nothing new is read or shown.
    Wait,
    /// Show nothing of them: what is shown is taken down.
    Held,
}

/// The privacy rule for every reader of stored messages, and its only place: no stored message of a community text group
/// (kind 0 with a community) is read or shown before that group's own removal feed was read to its end by a read that
/// started after the last ready, nor while the account is out of its server.
/// - Held (taken down): a gone row (state 4); a group the gate holds (its feed read failed, or the engine marked it
///   owed: it turned active or left gone, [`RemovalsOwed`], and its feed has not been read since); a community group
///   whose server `state` does not list, or whose channel it does not list there with this group (left, kicked,
///   banned, a channel no longer visible).
/// - Wait: a community group whose feed was not read since the last ready, or before the first one (the start, offline);
///   while the lists are an earlier start's, one whose channel this start has not found in its server's list
///   ([`RemovalGate::listed`]). The feed alone does not tell: the instance answers it to a device whose account is out of
///   the server until a member has committed its removal from the group.
/// - Read otherwise: other groups are not waited for, and a direct message has no feed. The row's state decides nothing
///   else: a group needing a resync (state 3) keeps the history its read feed covers.
fn stored_access(row: &GroupRow, gate: &RemovalGate, state: &AppState) -> StoredAccess {
    let community = row.kind == 0 && row.community_id.is_some();
    if row.state == 4 || gate.holds(&row.group_id) || (community && !listed(row, state)) {
        StoredAccess::Held
    } else if community
        && !(gate.lists(&row.target_id) && gate.owed.read_since_ready(&row.group_id))
    {
        StoredAccess::Wait
    } else {
        StoredAccess::Read
    }
}

/// Whether a read marker must not move for `row`'s group: its stored messages are not shown now ([`stored_access`] is
/// not [`StoredAccess::Read`]), so they are not read either.
fn read_blocked(row: &GroupRow, gate: &RemovalGate, state: &AppState) -> bool {
    stored_access(row, gate, state) != StoredAccess::Read
}

/// Whether `state` lists `row`'s server, and its channel in that server with this group (or none named yet).
fn listed(row: &GroupRow, state: &AppState) -> bool {
    let Some(c) = row.community_id else {
        return true;
    };
    state.communities.iter().any(|x| x.id.0 == c)
        && state.channel(ChannelId(row.target_id)).is_some_and(|ch| {
            ch.community_id.0 == c && ch.text_group_id.is_none_or(|t| t.0 == row.group_id)
        })
}

/// [`stored_access`] for a reader off the publisher's loop: it can be asked inside a core call or a publish closure, so
/// a hold that lands between a reader's check and its publish is seen ([`Inner::publish_checked`]).
#[derive(Clone)]
pub(crate) struct StoredCheck {
    gate: SharedGate,
    /// The published snapshots (for a check outside a publish closure, which is given the live state).
    state: watch::Receiver<Arc<AppState>>,
}

impl StoredCheck {
    pub(crate) fn access(&self, row: &GroupRow) -> StoredAccess {
        let state = self.state.borrow().clone();
        stored_access(row, &gate(&self.gate), &state)
    }

    /// Whether `row`'s messages are held back only because its removal feed is unread: the account is in the conversation,
    /// and what was removed there is not known.
    pub(crate) fn unread(&self, row: &GroupRow) -> bool {
        let state = self.state.borrow().clone();
        let community = row.kind == 0 && row.community_id.is_some();
        row.state != 4
            && (!community || listed(row, &state))
            && gate(&self.gate).holds(&row.group_id)
    }

    /// Whether the account may be in the conversation of `group` though this device has no messages of it to show: its servers
    /// are not read yet (then no channel is known), or they list a channel with this group.
    pub(crate) fn may_join(&self, group: &[u8; 16]) -> Option<Option<ChannelId>> {
        let state = self.state.borrow();
        if !state.communities_loaded {
            return Some(None);
        }
        let mut channels = state.channels.iter();
        let listed = channels.find(|c| c.text_group_id.is_some_and(|g| g.0 == *group));
        listed.map(|c| Some(c.id))
    }

    /// In a publish closure: [`stored_access`] against the live state `s` and the gate now.
    pub(crate) fn access_in(&self, row: &GroupRow, s: &AppState) -> StoredAccess {
        stored_access(row, &gate(&self.gate), s)
    }

    /// In a publish closure: the groups of `rows` whose stored messages may be shown, against the live state `s` (its
    /// server and channel listing) and the gate now. A row read gone is not shown.
    fn readable_groups(&self, rows: &[GroupRow], s: &AppState) -> HashSet<[u8; 16]> {
        let held = gate(&self.gate);
        rows.iter()
            .filter(|r| stored_access(r, &held, s) == StoredAccess::Read)
            .map(|r| r.group_id)
            .collect()
    }

    /// Inside a core call: whether `group`'s stored messages may be shown, its row as the core holds it now.
    pub(crate) fn readable_in(&self, c: &dilla_core::client::ClientCore, group: &[u8; 16]) -> bool {
        c.group_row(group)
            .ok()
            .and_then(|raw| GroupRow::decode_one(&raw).ok().flatten())
            .is_some_and(|row| self.access(&row) == StoredAccess::Read)
    }
}

/// Takes down everything shown of `channel`'s stored messages (its group is held, [`StoredAccess::Held`]): its timeline,
/// pins, mention rows, search hits, thread summaries and list, and the open thread's replies if it is one of its (the
/// pane then says its root cannot be shown).
pub(crate) fn take_down_stored(s: &mut AppState, channel: ChannelId) {
    s.timelines.remove(&channel);
    s.messages.pins.remove(&channel);
    s.mentions.rows.retain(|r| r.channel != channel);
    s.search.hits.retain(|h| h.channel != channel);
    s.threads.summaries.remove(&channel);
    s.threads.list.remove(&channel);
    if let Some(open) = s.threads.open.filter(|o| o.channel == channel) {
        let empty = crate::state::threads::ThreadData {
            channel,
            root: None,
            replies: Vec::new(),
            has_earlier: false,
            count: 0,
        };
        if s.threads.threads.get(&open.root) != Some(&empty) {
            s.threads.threads.insert(open.root, empty);
        }
    }
}

/// What keeps a timeline unread until its removal feed is: the engine's word that the feed was not read since the last
/// ready ([`RemovalsOwed`]), and each group whose read failed or could not run, retried with the key-package backoff.
#[derive(Debug, Default)]
struct RemovalGate {
    /// The newest ready whose feeds are being read (a token: an older ready's answer does not clear a newer one).
    generation: u64,
    pending: Option<u64>,
    /// Groups whose read failed transiently: retried with the backoff.
    unread: HashSet<[u8; 16]>,
    /// Groups whose read failed for good: shown as the channel's state, not retried (a later ready reads them again).
    failed: HashMap<[u8; 16], TimelineUnavailable>,
    delay_ms: u64,
    retrying: bool,
    /// Orders the answers: each clearing is a tick, and a read's answer for a group cleared after the read started
    /// (by an apply's or an open's own read) is stale.
    clock: u64,
    cleared_at: HashMap<[u8; 16], u64>,
    /// The tick each group was last reported unread by an apply ([`RemovalGate::unread`]): a retry that started before
    /// it does not release the group, whatever it read.
    unread_at: HashMap<[u8; 16], u64>,
    /// The engine's word on the feeds: which were read since the last ready, and its marks: a community group turned
    /// active whose feed has not been read since is held, whatever the gate's own sets hold (the mark is set in the core
    /// call that turns it active, before any message could hold it).
    owed: RemovalsOwed,
    /// While the lists shown are an earlier start's ([`crate::kept`]): the channels this start's own read has found so
    /// far. They name things and never permit anything, so no other channel's messages are shown. `None`: the lists are
    /// this start's own.
    listed: Option<HashSet<ChannelId>>,
    /// Counts what may have released a group (a ready's read, a clearing, a retry, a channel newly listed): a reader
    /// that skipped a group while it waited, or while its channel was not listed, reads again when it moves
    /// ([`Inner::removals_released`]).
    released: u64,
}

/// Reads the feeds of a ready, that of the channel `open` first, and tells the publisher when all have answered. If the
/// groups cannot be read from the store, that is tried again ([`removals_when_readable`]).
async fn read_removals(
    inner: Arc<Inner>,
    updates: mpsc::UnboundedSender<Update>,
    open: Option<[u8; 16]>,
    generation: u64,
    started: u64,
) {
    let unread = crate::sync::removals::recover_moderation_removals(&inner, open).await;
    let inner = Arc::downgrade(&inner);
    let Some(unread) = unread else {
        log::warn!("client: the groups of a ready's removal feeds were not read");
        return removals_when_readable(inner, updates, generation, started).await;
    };
    let _ = updates.send(Update::RemovalsRead {
        generation,
        answers: (started, unread),
    });
}

/// The feeds of a ready whose groups could not be read from the store: they are read again after the backoff of
/// [`RemovalGate::next_retry`] until they answer. Until then the gate waits for `generation`; a newer ready's read ends
/// that wait, and this answer is then an older one's ([`RemovalGate::read`]).
async fn removals_when_readable(
    inner: Weak<Inner>,
    updates: mpsc::UnboundedSender<Update>,
    generation: u64,
    started: u64,
) {
    let mut delay_ms = 0;
    loop {
        delay_ms = crate::account::keypackages::next_delay_ms(delay_ms);
        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        let Some(inner) = inner.upgrade().filter(|i| !i.engine().stopped()) else {
            return;
        };
        if let Some(unread) = crate::sync::removals::recover_moderation_removals(&inner, None).await
        {
            let _ = updates.send(Update::RemovalsRead {
                generation,
                answers: (started, unread),
            });
            return;
        }
    }
}

/// The answer of one read of removal feeds: when it started ([`RemovalGate::clock`]) and what is still unread.
type FeedAnswers = (u64, HashMap<[u8; 16], FeedFailure>);

impl RemovalGate {
    /// A ready's read starts: its generation and the tick it starts at.
    fn start(&mut self) -> (u64, u64) {
        self.generation += 1;
        self.pending = Some(self.generation);
        (self.generation, self.clock)
    }

    /// Takes a read's answers, skipping a group cleared since the read started.
    fn apply(&mut self, (started, answers): FeedAnswers) {
        for (g, why) in answers {
            if self.cleared_at.get(&g).is_some_and(|at| *at > started) {
                continue;
            }
            self.unread(g, why);
        }
        if self.unread.is_empty() {
            self.delay_ms = 0;
        }
    }

    /// A ready's read ended: answers whether it was the newest one. A release only if the wait ends, or a group it held
    /// is held no more.
    fn read(&mut self, generation: u64, answers: FeedAnswers) -> bool {
        let held = self.held();
        self.apply(answers);
        let newest = self.pending == Some(generation);
        if newest {
            self.pending = None;
        }
        if newest || self.dropped(&held) {
            self.released += 1;
        }
        newest
    }

    /// The groups the gate's own sets hold (not the engine's marks).
    fn held(&self) -> HashSet<[u8; 16]> {
        self.unread
            .iter()
            .chain(self.failed.keys())
            .copied()
            .collect()
    }

    /// Whether a group of `before` ([`RemovalGate::held`]) is held no more.
    fn dropped(&self, before: &HashSet<[u8; 16]>) -> bool {
        before
            .iter()
            .any(|g| !self.unread.contains(g) && !self.failed.contains_key(g))
    }

    /// `group` is held back as a transient failure, retried with the backoff. Every hold goes through here: it is a
    /// tick, so a retry that started before it does not release the group ([`RemovalGate::retried`]).
    fn hold(&mut self, group: [u8; 16]) {
        self.clock += 1;
        self.unread_at.insert(group, self.clock);
        self.failed.remove(&group);
        self.unread.insert(group);
    }

    /// A read of `group`'s feed failed: held back, so the retry reads it, or shown as the channel's state when it failed
    /// for good.
    fn unread(&mut self, group: [u8; 16], why: FeedFailure) {
        match why {
            FeedFailure::Transient(_) => self.hold(group),
            FeedFailure::Terminal(why) => {
                self.unread.remove(&group);
                self.unread_at.remove(&group);
                self.failed.insert(group, why);
            }
        }
    }

    /// `group`'s feed was read, and nothing had held it back ([`RemovalGate::cleared_by_read`]).
    #[cfg(test)]
    fn cleared(&mut self, group: &[u8; 16]) {
        self.cleared_by_read(group, false, false);
    }

    /// The engine's report that `group`'s feed was read ([`Update::RemovalsCleared`]): a release only if the gate held
    /// the group, or the read let it go (`let_go`). Every applied message of a community group reads its feed, so a
    /// clearing of a group nothing held is the common case and releases nothing.
    ///
    /// While a ready's reads are out, only a channel somebody looks at (`open`) counts at once: the end of those reads
    /// is a release for all the others ([`RemovalGate::read`]), and what reads again on a release does so once, not for
    /// each group.
    fn cleared_by_read(&mut self, group: &[u8; 16], let_go: bool, open: bool) {
        let held = self.unread.contains(group) || self.failed.contains_key(group);
        if (let_go || held) && (open || self.pending.is_none()) {
            self.released += 1;
        }
        self.clock += 1;
        self.cleared_at.insert(*group, self.clock);
        self.unread_at.remove(group);
        self.unread.remove(group);
        self.failed.remove(group);
        if self.unread.is_empty() {
            self.delay_ms = 0;
        }
    }

    /// This start's own read found `channels`; whether they waited for that.
    fn list(&mut self, channels: &[ChannelId]) -> bool {
        let Some(listed) = &mut self.listed else {
            return false;
        };
        listed.extend(channels);
        self.released += 1;
        true
    }

    fn lists(&self, channel: &[u8; 16]) -> bool {
        let listed = self.listed.as_ref();
        listed.is_none_or(|listed| listed.contains(&ChannelId(*channel)))
    }

    /// The gate over the engine's marks ([`RemovalsOwed`]).
    fn with_owed(owed: RemovalsOwed) -> Self {
        Self {
            owed,
            ..Self::default()
        }
    }

    /// Whether the feeds let `group`'s timeline be read now ([`stored_access`]).
    #[cfg(test)]
    fn readable(&self, group: &[u8; 16]) -> bool {
        self.owed.read_since_ready(group) && !self.holds(group)
    }

    /// Whether `group` is held whatever else holds: its feed read failed or is owed, or it turned active (or left
    /// gone) and its feed has not been read since.
    fn holds(&self, group: &[u8; 16]) -> bool {
        self.unread.contains(group) || self.failed.contains_key(group) || self.owed.contains(group)
    }

    /// The next retry's wait, the tick it starts at and the groups it reads, unless one is out or nothing transient
    /// is unread.
    fn next_retry(&mut self) -> Option<(Duration, u64, Vec<[u8; 16]>)> {
        if self.retrying || self.unread.is_empty() {
            return None;
        }
        self.retrying = true;
        self.delay_ms = crate::account::keypackages::next_delay_ms(self.delay_ms);
        Some((
            Duration::from_millis(self.delay_ms),
            self.clock,
            self.unread.iter().copied().collect(),
        ))
    }

    /// A retry ended. Its groups are taken off first (a group that read is not in the answers), then its answers.
    fn retried(&mut self, groups: &[[u8; 16]], answers: FeedAnswers) {
        let held = self.held();
        self.retrying = false;
        let started = answers.0;
        for g in groups {
            // A group an apply reported unread after the retry started stays held: the retry's read came before it.
            if !answers.1.contains_key(g) && self.unread_at.get(g).is_none_or(|at| *at <= started) {
                self.unread.remove(g);
            }
        }
        self.apply(answers);
        if self.dropped(&held) {
            self.released += 1;
        }
    }
}

impl Publisher {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Update>) {
        while let Some(first) = rx.recv().await {
            let mut batch = vec![first];
            while let Ok(more) = rx.try_recv() {
                batch.push(more);
            }
            let mut groups: HashSet<[u8; 16]> = HashSet::new();
            let mut structure = false;
            let mut panicked = false;
            let mut mentions_changed = false;
            // Channels whose page changed (a "load earlier", a grown page opened again at one page): their timelines are
            // read again (read only: no read marker moves for it).
            let mut reread: HashSet<[u8; 16]> = HashSet::new();
            // The "load earlier" presses and the settled applies, answered once their snapshot is published.
            let mut earlier: Vec<oneshot::Sender<Result<(), ClientError>>> = Vec::new();
            let released = gate(&self.removals).released;
            let last = batch.iter().rposition(Update::outranks);
            for (n, update) in batch.into_iter().enumerate() {
                self.outranked = last.is_some_and(|last| n < last);
                match update {
                    Update::Group(g) => {
                        // A row of Activity is looked at again there too: its author may have deleted it.
                        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
                            stored::changed(&inner, &self.state, stored::Change::Group(g));
                        }
                        groups.insert(g);
                    }
                    Update::Membership(g, status) => {
                        self.on_membership(GroupId(g), status).await;
                        groups.insert(g);
                    }
                    Update::Connection(event) => structure |= self.on_connection(event),
                    Update::FactorRequired => self.factor_required(),
                    Update::Renewed(outcome) => {
                        let offline = self.link.app_offline.load(Ordering::Acquire);
                        match self.renew.done(outcome, offline) {
                            // The account ended while the renewal was out: nothing connects it again.
                            _ if self.ended() => {}
                            AfterRenewal::Restart => self.link.restart(),
                            AfterRenewal::Stay => {}
                            AfterRenewal::SignOut(why) => self.sign_out(why),
                            AfterRenewal::Fail => panicked = true,
                            AfterRenewal::OtherHost => self.signer_pin_refused(),
                            // The join kept from a sign-up stays: nobody removed this device.
                            AfterRenewal::Restored => {
                                self.end_session();
                                self.fail_closed(AccountFailure::ServerRestored);
                            }
                            AfterRenewal::FactorSetup => self.factor_required(),
                        }
                    }
                    Update::Structure => {
                        structure = true;
                        self.note_structure(None);
                    }
                    Update::StructureOf(community) => {
                        structure = true;
                        self.note_structure(Some(community));
                    }
                    Update::StructureFailed(seq, due, error) => {
                        let owed = self.privacy_unread(due);
                        self.structure_failed(seq, owed, &error);
                    }
                    Update::StructureRetry(generation) => {
                        if self.retry_due(generation) {
                            structure = true;
                        }
                    }
                    Update::ListWritten(c) => self.list_written(c),
                    Update::Kept(lists) => self.show_kept(*lists).await,
                    Update::Listed(readies, channels) => {
                        let (pages, focused) = self.on_listed(readies, &channels).await;
                        reread.extend(pages);
                        groups.extend(focused);
                    }
                    Update::Loaded(seq, loaded) => {
                        if self.on_structure_read(seq, *loaded).await {
                            structure = true;
                        }
                        if std::mem::take(&mut self.read_all) {
                            reread.retain(|c| self.state.channel(ChannelId(*c)).is_none());
                        }
                    }
                    Update::Focus(channel) => {
                        self.focus_taken += 1;
                        let moved = self.focus != channel;
                        self.focus = channel;
                        // At once: a ready's work may be under way.
                        self.engine.looks_at(channel.map(|c| c.0));
                        if moved {
                            // The divider and the hold are for the channel they were made in.
                            self.state
                                .dividers
                                .retain(|k, _| k.thread.is_some() || Some(k.channel) == channel);
                            if self.held.is_some_and(|h| Some(h.channel) != channel) {
                                self.held = None;
                            }
                            self.settling = None;
                        }
                        if let Some(c) = channel {
                            if self.held
                                != Some(DividerKey {
                                    channel: c,
                                    thread: None,
                                })
                            {
                                if moved {
                                    let pending = self.capture_divider(c).await;
                                    // Focus at launch comes before the backlog: wait for it to take the divider. Before
                                    // the first ready, or after it while its catch-up of the channel is still out (a
                                    // launch focus a busy start took late: the gpui9 client-shard flake).
                                    let key = DividerKey {
                                        channel: c,
                                        thread: None,
                                    };
                                    if pending && !self.state.dividers.contains_key(&key) {
                                        self.settling = Some(c);
                                    }
                                }
                                if self.settling != Some(c) {
                                    let _ = self.read_focused(c).await;
                                }
                            }
                            groups.insert([0; 16]);
                        }
                    }
                    Update::MarkUnread(channel, seq, done) => {
                        let _ = done.send(self.mark_unread(channel, seq).await);
                        groups.insert([0; 16]);
                    }
                    Update::MarkRead(channel, done) => {
                        let _ = done.send(self.mark_read(channel).await);
                        groups.insert([0; 16]);
                    }
                    Update::PageOpened(channel) => {
                        // controller.ts `openOnce` (4395): every open starts the conversation at one page.
                        let page = self.pages.entry(channel).or_insert(OpenPage {
                            holders: 0,
                            limit: TIMELINE_PAGE,
                        });
                        page.holders += 1;
                        if page.limit != TIMELINE_PAGE {
                            page.limit = TIMELINE_PAGE;
                            reread.insert(channel.0);
                        }
                    }
                    Update::PageClosed(channel) => {
                        // controller.ts `closeChannel` (4445): the open entry goes once nothing shows it.
                        if let Some(page) = self.pages.get_mut(&channel) {
                            page.holders = page.holders.saturating_sub(1);
                            if page.holders == 0 {
                                // A grown page goes back to one page now, so a later open shows one page.
                                if page.limit != TIMELINE_PAGE {
                                    reread.insert(channel.0);
                                }
                                self.pages.remove(&channel);
                            }
                        }
                    }
                    Update::LoadEarlier(channel, done) => {
                        // controller.ts `loadEarlier` (4450-4457): only an open conversation's page grows; a press
                        // that lands after it closed changes nothing.
                        if let Some(page) = self.pages.get_mut(&channel) {
                            page.limit = page.limit.saturating_add(TIMELINE_PAGE);
                            reread.insert(channel.0);
                        }
                        earlier.push(done);
                    }
                    Update::Apply(f) => f(&mut self.state),
                    Update::Written(f, done) => {
                        structure |= self.structure.written();
                        f(&mut self.state);
                        earlier.push(done);
                    }
                    Update::ApplyPublished(f, done) => {
                        f(&mut self.state);
                        earlier.push(done);
                    }
                    #[cfg(feature = "testing")]
                    Update::Hold(released) => {
                        let _ = released.await;
                    }
                    Update::FactorCompleted => self.check_factor(),
                    Update::FactorChecked(owed) => self.factor_completed(owed),
                    Update::Panicked => panicked = true,
                    Update::Unlisted => self.sign_out(Ended::Refused),
                    // The gateway says it everywhere else; an account that owes a factor has none.
                    Update::DeviceRefused => {
                        if self.state.account.phase == AccountPhase::FactorSetup {
                            self.renew_session();
                        }
                    }
                    Update::SignerPinRefused => self.signer_pin_refused(),
                    Update::RemovalsRead {
                        generation,
                        answers,
                    } => {
                        // Those read were reported one by one. The others may show a reason now, or show no more.
                        groups.extend(answers.1.keys());
                        gate(&self.removals).read(generation, answers);
                        self.retry_removals();
                    }
                    Update::RemovalsCleared(g, let_go) => {
                        let open = self.open_channels().any(|c| {
                            let channel = self.state.channel(c);
                            channel.is_some_and(|c| c.text_group_id == Some(GroupId(g)))
                        });
                        gate(&self.removals).cleared_by_read(&g, let_go, open);
                        // Activity kept this channel's rows while it waited: they are read again now.
                        mentions_changed |= let_go && self.activity_lists(g);
                        groups.insert(g);
                    }
                    Update::RemovalsUnread(g, why) => {
                        gate(&self.removals).unread(g, why);
                        groups.insert(g);
                        self.retry_removals();
                    }
                    Update::RemovalsRetried {
                        groups: tried,
                        answers,
                    } => {
                        gate(&self.removals).retried(&tried, answers);
                        groups.extend(tried);
                        self.retry_removals();
                    }
                }
            }
            if self.core.is_poisoned() || panicked {
                self.fail();
                self.publish();
                // Every action still queued answers Stopped (none is dropped unanswered); later ones find the channel
                // closed and answer Stopped themselves.
                rx.close();
                for done in earlier {
                    let _ = done.send(Err(ClientError::Stopped));
                }
                while let Ok(update) = rx.try_recv() {
                    if let Update::MarkRead(_, done)
                    | Update::MarkUnread(_, _, done)
                    | Update::LoadEarlier(_, done)
                    | Update::ApplyPublished(_, done)
                    | Update::Written(_, done) = update
                    {
                        let _ = done.send(Err(ClientError::Stopped));
                    }
                }
                return;
            }
            if structure {
                self.load_structure();
            }
            // The gate may have released a group: the mentions inbox, which reads nothing of a held or waiting group, is
            // read again (the threads area's loop sees the move in its signature), and so are a search's hits.
            let released = gate(&self.removals).released != released;
            if (released || mentions_changed)
                && let Some(inner) = self.inner.get().and_then(Weak::upgrade)
            {
                if released {
                    crate::features::history::share::on_released(&inner);
                    stored::changed(&inner, &self.state, stored::Change::Released);
                } else {
                    tokio::spawn(async move {
                        let _ = crate::features::mentions::reload(&inner).await;
                    });
                }
            }
            if !groups.is_empty() || !reread.is_empty() {
                self.refresh_groups(&groups, &reread).await;
            }
            self.publish();
            self.note_page();
            if self.files_run == FilesRun::Now {
                self.files_run = FilesRun::None;
                if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
                    crate::features::moderation::files::on_ready(&inner);
                }
            }
            for done in earlier {
                let _ = done.send(Ok(()));
            }
        }
    }

    /// Whether Activity lists a message of the group `g`.
    fn activity_lists(&self, g: [u8; 16]) -> bool {
        let of = |r: &crate::state::unread::MentionRow| {
            let channel = self.state.channel(r.channel);
            r.channel.0 == g || channel.is_some_and(|c| c.text_group_id == Some(GroupId(g)))
        };
        self.state.mentions.rows.iter().any(of)
    }

    /// The channels a person looks at: the focused one first, then every open page.
    fn open_channels(&self) -> impl Iterator<Item = ChannelId> {
        self.focus.into_iter().chain(self.pages.keys().copied())
    }

    /// Tells the engine that a page a person has open was published as its feed allows since this ready, so that the
    /// work nobody waits for may begin ([`Engine::page_shown`]).
    fn note_page(&self) {
        self.engine
            .looks_at(self.open_channels().next().map(|c| c.0));
        let readies = self.state.connection.readies;
        let shown = |c: ChannelId| {
            self.read_since.get(&c) == Some(&readies) && self.state.timelines.contains_key(&c)
        };
        if self.open_channels().any(shown) {
            self.engine.page_shown(readies);
        }
    }

    fn publish(&self) {
        let snapshot = Arc::new(self.state.clone());
        // Under the taps' lock, so a subscriber added meanwhile sees either this snapshot as its first or receives it.
        let mut taps = lock_taps(&self.taps);
        taps.retain(|t| t.send(snapshot.clone()).is_ok());
        self.tx.send_replace(snapshot);
    }

    /// Whether the account ended for good in this client: the device was removed, or the client failed.
    fn ended(&self) -> bool {
        matches!(
            self.state.account.phase,
            AccountPhase::Revoked | AccountPhase::Failed
        )
    }

    /// The instance takes this device no more: nothing asks it anything, and what only this session could use goes.
    fn end_session(&mut self) {
        self.upkeep.stop();
        // Task 20: a revoked device forgets every Bot reply secret and held run (TS `enterRevoked`).
        crate::features::bot::revoked(&self.engine);
        self.api.forget_session();
        self.link.disconnect();
    }

    /// The device is revoked: final for this client (a later ready never says otherwise, see [`phase_on_ready`]).
    fn sign_out(&mut self, why: Ended) {
        // A sign-up's kept join (Task 25, `signup.pendingJoin`) goes with the session (the web clears it on sign-out).
        let core = self.core.clone();
        tokio::spawn(async move {
            let _ = try_core(&core, |c| {
                c.setting_delete(crate::features::signup::PENDING_JOIN_KEY)
            })
            .await;
        });
        self.end_session();
        self.end_account(AccountPhase::Revoked);
        self.state.account.failure = None;
        self.state.account.ended = Some(why);
        // The person signed this device out here, and only the answer to it was lost.
        self.state.profile.signed_out |= self.state.profile.sign_out_unanswered;
        // controller.ts 4343: the notices go with the session.
        self.state.removal_notices.clear();
    }

    /// The instance refused the session: another is asked for, unless one is already ([`RenewGate`]).
    fn renew_session(&mut self) {
        match self.renew.refused() {
            OnRefused::Renew(wait) => {
                self.state.connection.status = ConnectionStatus::Connecting;
                let (api, updates) = (self.api.clone(), self.updates.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(wait).await;
                    let outcome =
                        match renew(|| api.establish(), || api.removal_stands(), renewal_backoff)
                            .await
                        {
                            // The new session is fine, but the account owes a factor: the gateway would refuse it.
                            Renewal::Renewed if factors_owed(&api).await.unwrap_or(false) => {
                                Renewal::FactorOwed
                            }
                            other => other,
                        };
                    let _ = updates.send(Update::Renewed(outcome));
                });
            }
            OnRefused::Wait => {
                self.state.connection.status = ConnectionStatus::Connecting;
            }
        }
    }

    /// Every way this client's account ends for good comes through here, to be [`AccountPhase::Revoked`] or
    /// [`AccountPhase::Failed`]: what only the account may see goes with it.
    fn end_account(&mut self, phase: AccountPhase) {
        self.state.connection.status = ConnectionStatus::Offline;
        self.state.account.phase = phase;
        self.state.reports = Default::default();
    }

    /// Answers whether the structure is to be read again.
    fn on_connection(&mut self, event: ConnectionEvent) -> bool {
        match event {
            ConnectionEvent::Ready(info) => {
                self.renew.ready();
                if self.state.profile.sign_out_unanswered {
                    self.sign_out_failed();
                }
                self.state.connection.status = ConnectionStatus::Online;
                self.state.connection.generation = Some(info.generation);
                // Kept past this run: a refusal under another generation is no removal ([`Api::removal_stands`]).
                let (core, generation) = (self.core.clone(), info.generation);
                tokio::spawn(async move {
                    let _ = try_core(&core, move |c| c.instance_generation_put(generation)).await;
                });
                self.state.connection.wire_version = Some(info.wire);
                self.state.connection.readies += 1;
                self.state.account.phase = phase_on_ready(self.state.account.phase);
                // The op 55 frames sent while the gateway was down are lost (the instance clears a member's away after
                // 30 s with no connection): every held AFK list is read again, and drawn meanwhile.
                self.state.ring.afk_stale = self.state.ring.afk.keys().copied().collect();
                // No view is needed to refresh them: each held list is read now, once ([`read_afk`] refuses a second).
                // Forced: a read in flight may predate the gap, and a failure within AFK_RETRY must not drop the refresh,
                // so a refused read is read again after the one in flight or after the back-off.
                if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
                    for community in self.state.ring.afk_stale.clone() {
                        drop(crate::features::ring::read_afk(&inner, community, true));
                    }
                    crate::features::factors::on_ready(&inner);
                }
                self.after_ready(&info);
                self.removals_due = true;
                // What was listed before this ready proves nothing after it, nor does a read that is still out.
                let kept = gate(&self.removals).listed.as_mut().map(HashSet::clear);
                if kept.is_some() {
                    self.structure.written();
                }
                self.files_run = FilesRun::AfterList;
                // The failures before this ready do not slow the read it starts, and their waits end unheard.
                self.structure_retry.delay_ms = 0;
                self.structure_retry.partial = 0;
                self.structure_retry.generation += 1;
                self.structure_retry.pending = false;
                // The first list's window for late refusals ends: this ready's resyncs answer for themselves.
                self.first_list_resyncs.clear();
                self.late_rejoined.clear();
                // A change made while the connection was down, and a community first seen now, owe their lock.
                self.note_structure(None);
                true
            }
            ConnectionEvent::Down => {
                // An ended account's gateway was stopped for good (the late Down of that stop): it stays offline.
                self.state.connection.status = if self.ended() {
                    ConnectionStatus::Offline
                } else {
                    ConnectionStatus::Connecting
                };
                self.state.connection.wire_version = None;
                false
            }
            // controller.ts `onRevokedSocket`: every refused session (4004 from the session sweep, which also closes a
            // session past its expiry; 4003; an upgrade 401) is established again from the device key, and the gateway
            // started on the new session. Only an establishment the instance refuses (the device's proof is not accepted,
            // or the scope is wrong), and refuses again a moment later, signs out ([`settle_session`]); a network failure or a 5xx
            // is tried again after a backoff. It says "connecting" meanwhile. A refusal of the new session renews again
            // ([`RenewGate`]). While a renewal is out, a refusal (a gateway the app reconnected on the old token) waits for
            // its verdict.
            ConnectionEvent::Refused(Refusal::Revoked, _) => {
                // A late refusal of a gateway that is already gone.
                if self.ended() {
                    return false;
                }
                self.renew_session();
                false
            }
            // controller.ts `failInstanceSignerPin`: the instance's signer key is no longer the pinned one (or another
            // instance answers). The client fails closed, and a restart's start refuses it too.
            ConnectionEvent::Refused(Refusal::InstanceSignerChanged, _) => {
                self.signer_pin_refused();
                false
            }
            ConnectionEvent::Refused(Refusal::SecondFactorRequired, _) => {
                self.state.connection.status = ConnectionStatus::Offline;
                self.state.account.phase = AccountPhase::FactorSetup;
                false
            }
            ConnectionEvent::Refused(Refusal::UpgradeRequired, _) => {
                self.state.connection.status = ConnectionStatus::Offline;
                self.state.account.phase = AccountPhase::VersionRefused {
                    upgrade: true,
                    instance: false,
                };
                false
            }
            ConnectionEvent::Refused(
                refusal @ (Refusal::InstanceOutdated | Refusal::VersionUnsupported),
                _,
            ) => {
                self.state.connection.status = ConnectionStatus::Offline;
                self.state.account.phase = AccountPhase::VersionRefused {
                    upgrade: false,
                    instance: refusal == Refusal::InstanceOutdated,
                };
                false
            }
        }
    }

    /// controller.ts `onReady`, the account's part: the key packages topped up from the ready's count, and the backup
    /// pass in the controller's order (ensure, refresh the own device list, repair only a listed device). A device the
    /// refreshed list leaves out is signed out ([`Update::Unlisted`]); every other failure is kept in the upkeep's
    /// [`crate::account::BackupStatus`] ([`Client::backups`]) and the next ready tries again. None of it holds the ready
    /// up. (The removal feeds are read by the structure load this ready starts, before any timeline:
    /// [`Publisher::load_structure`].)
    fn after_ready(&self, info: &crate::gateway::ReadyInfo) {
        if self.state.account.phase != AccountPhase::Ready {
            return;
        }
        let Some(inner) = self.inner.get().and_then(Weak::upgrade) else {
            return;
        };
        let remaining = u32::try_from(info.keypackages_remaining).unwrap_or(u32::MAX);
        crate::account::refill_key_packages(&inner, remaining);
        inner.once_lists_are_read(|inner| {
            // controller.ts `retryPendingRolePanelActions`: every stored role panel action of this device, sent again.
            crate::features::role_panels::on_ready(inner);
            // controller.ts `onReady`: a moderated removal the core still holds is settled and its evidence sent
            // (`resumeManualRemovalEvidence`); nothing waits for it.
            let resume = inner.clone();
            drop(inner.spawn(async move {
                crate::features::moderation::resume_removal_evidence(resume).await;
                Ok(())
            }));
            // The same for the warnings whose case the Bot is still owed (`resumeManualWarningEvidence`).
            let resume = inner.clone();
            drop(inner.spawn(async move {
                crate::features::moderation::resume_warning_evidence(resume).await;
                Ok(())
            }));
        });
        let backups = inner.clone();
        let updates = self.updates.clone();
        drop(inner.spawn(async move {
            match crate::account::backups_after_ready(&backups).await {
                Ok(crate::account::backups::AfterReady::Unlisted) => {
                    let _ = updates.send(Update::Unlisted);
                }
                Ok(crate::account::backups::AfterReady::Listed { .. }) => {}
                // Recorded in the upkeep's BackupStatus (Client::backups); the next ready tries again.
                Err(e) => return Err(ClientError::Sync(e.to_string())),
            }
            Ok(())
        }));
    }

    /// controller.ts `failInstanceSignerPin`: a session established again over HTTP (final review I1), or the gateway's
    /// own check before it connects, met an instance whose signer key is no longer the pinned one (or another instance).
    /// The gateway stops, the upkeep with it, and the account fails closed (a revoked one stays revoked).
    fn signer_pin_refused(&mut self) {
        self.api.close();
        self.end_session();
        self.fail_closed(AccountFailure::OtherHost);
    }

    /// The host is not the one this device pinned, or does not know the device any more: the account fails closed (an
    /// ended one keeps its first cause).
    fn fail_closed(&mut self, cause: AccountFailure) {
        self.state.connection.status = ConnectionStatus::Offline;
        if !self.ended() {
            self.end_account(AccountPhase::Failed);
            self.state.account.failure = Some(cause);
            self.sign_out_failed();
        }
    }

    /// The sign-out under way here, if there is one, did not remove this device.
    fn sign_out_failed(&mut self) {
        self.state.profile.signing_out = false;
        self.state.profile.sign_out_unanswered = false;
    }

    /// controller.ts `onFactorRequired`: the account owes a second factor (a refusal named `E_FACTOR_REQUIRED`, the
    /// gateway's "second factor required", or a renewed session the factor read finds owing): factor setup, with the
    /// gateway stopped, since the instance refuses it until a factor is added (a refused gateway left running would be
    /// taken for a revoked session and sign the device out).
    fn factor_required(&mut self) {
        if self.ended() {
            return;
        }
        self.state.account.phase = AccountPhase::FactorSetup;
        self.state.connection.status = ConnectionStatus::Offline;
        self.link.disconnect();
    }

    /// [`Client::factor_completed`]: the factors are read again (controller.ts `factorSetupDone`), off the loop.
    fn check_factor(&self) {
        if self.state.account.phase != AccountPhase::FactorSetup {
            return;
        }
        let (api, updates) = (self.api.clone(), self.updates.clone());
        tokio::spawn(async move {
            // An unreadable answer leaves the account where it is; the factor screens may complete again.
            if let Ok(owed) = factors_owed(&api).await {
                let _ = updates.send(Update::FactorChecked(owed));
            }
        });
    }

    /// The factor read after [`Client::factor_completed`]: still owed, the account stays in `FactorSetup`; else it
    /// leaves it and connects again on the same client, unless the app has taken the connection down (its own
    /// reconnect then connects).
    fn factor_completed(&mut self, owed: bool) {
        if owed || self.state.account.phase != AccountPhase::FactorSetup {
            return;
        }
        self.state.account.phase = AccountPhase::Loading;
        self.renew = RenewGate::default();
        if self.link.app_offline.load(Ordering::Acquire) {
            self.state.connection.status = ConnectionStatus::Offline;
        } else {
            self.state.connection.status = ConnectionStatus::Connecting;
            self.link.restart();
        }
    }

    /// Reads the structure off the publisher's loop; the result comes back as `Loaded`, whose handling reads the timeline
    /// of every channel that may show one. After a ready, every community group's removal feed is read beside it, the
    /// open channel's first ([`crate::sync::removals::recover_moderation_removals`]), and each group's timeline is read
    /// after its own ([`stored_access`]): a removal made while this device was away is a tombstone before any timeline
    /// shows the message.
    fn load_structure(&mut self) {
        let api = self.api.clone();
        let updates = self.updates.clone();
        let removals = std::mem::take(&mut self.removals_due)
            .then(|| self.inner.get().and_then(Weak::upgrade))
            .flatten();
        if let Some(inner) = removals {
            let (generation, started) = gate(&self.removals).start();
            let open = self.open_channels().next().map(|c| c.0);
            tokio::spawn(read_removals(
                inner,
                updates.clone(),
                open,
                generation,
                started,
            ));
        }
        let seq = self.structure.start();
        // The privacy this read fetches: every community's, or the ones named since the last read (then none are owed).
        let due = self.privacy_due.replace(HashSet::new());
        let early = Early {
            readies: self.state.connection.readies,
            inner: self.inner.get().cloned(),
            updates: Some(updates.clone()),
        };
        #[cfg(feature = "testing")]
        let device = self.own_device;
        tokio::spawn(async move {
            #[cfg(feature = "testing")]
            structure_faults::held(device).await;
            #[cfg(feature = "testing")]
            let read = match structure_faults::failure(device) {
                Some(error) => Err(error),
                None => load_structure(&api, due.as_ref(), &early).await,
            };
            #[cfg(not(feature = "testing"))]
            let read = load_structure(&api, due.as_ref(), &early).await;
            match read {
                Ok(loaded) => {
                    let _ = updates.send(Update::Loaded(seq, Box::new(loaded)));
                }
                Err(error) => {
                    let _ = updates.send(Update::StructureFailed(seq, due, error));
                }
            }
        });
    }

    /// Servers joined again (a list shows them after one that left them out, or a first list shows one holding a group
    /// this client was told it is no longer a member of): their history waits for the removal feeds, and what was refused
    /// while the account was out resyncs. `channels` is the list that shows them.
    async fn joined_again(&mut self, rejoined: &[CommunityId], channels: &[Channel]) {
        if rejoined.is_empty() {
            return;
        }
        // Jonas (2026-11-13), stricter than the web: a server joined again keeps its history hidden until each
        // text group's removal feed is read (a moderator may have removed a message while the account was
        // out). The rejoin's activation reads it at once (`Engine::activate`); a group that stays active is
        // read by the retry, whose 404 resyncs a lost leaf first.
        let rows = self.engine.groups().await;
        for g in rejoin_holds(rejoined, channels, &rows) {
            gate(&self.removals).hold(g);
        }
        self.retry_removals();
        // controller.ts `joinPath`: a server joined again resyncs what was refused while the account was out. This
        // client learns of the join from the list (it may have been made elsewhere), so a server the previous load
        // left out is one joined again.
        for c in rejoined {
            self.engine.rejoined(c.0);
        }
    }

    /// The engine's membership report for `g`.
    async fn on_membership(&mut self, g: GroupId, status: Membership) {
        self.resyncing.remove(&g);
        self.not_member.remove(&g);
        // A try that runs decides nothing yet: the device still waits.
        if status != Membership::Resyncing {
            self.waiting.remove(&g);
        }
        match status {
            Membership::Resyncing => {
                self.resyncing.insert(g);
            }
            Membership::NotMember | Membership::Waiting => {
                if status == Membership::Waiting {
                    self.waiting.insert(g);
                }
                self.not_member.insert(g);
                self.not_member_after_list(g).await;
            }
            Membership::Member => {
                self.first_list_resyncs.remove(&g);
            }
        }
    }

    /// A not-member report for one of [`Self::first_list_resyncs`]: the ready's resync was refused before the
    /// readmission, and its report came after the first list, which shows the server. The server is one joined again; a
    /// second such group of it only resyncs. Each group answers once, so a refusal of that retry is final.
    async fn not_member_after_list(&mut self, g: GroupId) {
        let Some(c) = self.first_list_resyncs.remove(&g) else {
            return;
        };
        if !self.listed.as_ref().is_some_and(|l| l.contains_key(&c)) {
            return;
        }
        if self.late_rejoined.insert(c) {
            let channels = self.state.channels.clone();
            self.joined_again(&[c], &channels).await;
        } else {
            self.engine.rejoined(c.0);
        }
    }

    /// Retries the unread removal feeds after the backoff (5 s doubling to 5 min, as a key-package publish); a feed
    /// read on the way (an apply, an open) clears its group without waiting.
    fn retry_removals(&mut self) {
        let Some((wait, started, groups)) = gate(&self.removals).next_retry() else {
            return;
        };
        let inner = self.inner.get().cloned();
        let updates = self.updates.clone();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let still = match inner.and_then(|w| w.upgrade()) {
                Some(inner) => {
                    crate::sync::removals::retry_moderation_removals(&inner, groups.clone()).await
                }
                None => groups
                    .iter()
                    .map(|g| (*g, FeedFailure::Transient("E_SYNC_STOPPED".into())))
                    .collect(),
            };
            let _ = updates.send(Update::RemovalsRetried {
                groups,
                answers: (started, still),
            });
        });
    }

    /// controller.ts `listWritten` + `dropCommunity`: a leave or delete this account made went through. A read that
    /// began before it is discarded (it would list the server again and clear its self-removed mark), and the server
    /// leaves the list the next read is compared with, so it is never told as a removal.
    fn list_written(&mut self, community: CommunityId) {
        self.structure.written();
        if let Some(listed) = &mut self.listed {
            listed.remove(&community);
        }
    }

    /// A structure change to read: `None` is nothing scoped (every community's privacy is owed), `Some` one community
    /// an op 54 named (owed on top of what already is).
    fn note_structure(&mut self, scope: Option<CommunityId>) {
        match scope {
            None => self.privacy_due = None,
            Some(community) => {
                if let Some(due) = &mut self.privacy_due {
                    due.insert(community);
                }
            }
        }
    }

    /// Structure read `seq` failed: one log line (the status and the code, nothing of the account), and the read is tried
    /// again after a backoff of 1 s doubling to 30 s with jitter. One wait runs at a time, and it ends with the client's
    /// runtime (the Publisher holds its own sender, so the wait does not end when the publisher's channel closes);
    /// a read that landed meanwhile, or a ready, ends the failure.
    ///
    /// `owed` says the failed read's privacy set (already given back) is still owed: a read that was superseded, or
    /// whose failure a newer read cleared, did not read that set, so the wait starts and the retry reads it.
    fn structure_failed(&mut self, seq: u64, owed: bool, error: &StructureError) {
        log::warn!(
            "client: the structure read failed: status {} code {}",
            error.status,
            error.code
        );
        let superseded = self.structure.superseded(seq);
        if superseded && !owed {
            return;
        }
        if !superseded {
            self.structure_retry.failed = true;
            self.structure_retry.failed_seq = self.structure_retry.failed_seq.max(seq);
        }
        if self.structure_retry.pending {
            return;
        }
        let delay = structure_retry_delay_ms(self.structure_retry.delay_ms);
        self.structure_retry.delay_ms = delay;
        self.wait_to_retry(delay);
    }

    /// A read landed without some community's privacy (owed again already): it is read again after 1 s, 2 s, 4 s and 8 s,
    /// then not by itself ([`MAX_PARTIAL_READS`]). These waits have their own count, so they do not slow the retry of a
    /// read that fails after them; one that fails while such a wait runs shares it (at most 10 s with its jitter).
    fn privacy_failed(&mut self) {
        let retry = &mut self.structure_retry;
        retry.partial = retry.partial.saturating_add(1);
        if retry.partial < MAX_PARTIAL_READS && !retry.pending {
            let delay = 1_000 << (retry.partial - 1);
            self.wait_to_retry(delay);
        }
    }

    /// Starts the wait of `delay` ms, with jitter, before the structure is read again. The caller saw that none runs.
    fn wait_to_retry(&mut self, delay: u64) {
        self.structure_retry.pending = true;
        let wait = Duration::from_millis(delay + crate::sync::requests::jitter_ms(delay / 4 + 1));
        let updates = self.updates.clone();
        let generation = self.structure_retry.generation;
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let _ = updates.send(Update::StructureRetry(generation));
        });
    }

    /// The backoff wait of `generation` ended: answers whether the structure is read again. A read that landed
    /// meanwhile (a ready's, an op 54's) has done what the failed one would, unless it left privacy owed (it read
    /// another set).
    fn retry_due(&mut self, generation: u64) -> bool {
        if generation != self.structure_retry.generation {
            return false;
        }
        self.structure_retry.pending = false;
        self.structure_retry.failed || self.privacy_owed()
    }

    fn privacy_owed(&self) -> bool {
        self.privacy_due
            .as_ref()
            .is_none_or(|owed| !owed.is_empty())
    }

    /// The privacy of a read that did not land (or failed) is owed again: its set joins the one owed, a full read's
    /// makes every community owed. Answers whether anything is owed.
    fn privacy_unread(&mut self, due: Option<HashSet<CommunityId>>) -> bool {
        match (due, &mut self.privacy_due) {
            (None, owed) => *owed = None,
            (Some(set), Some(owed)) => owed.extend(set),
            (Some(_), None) => {}
        }
        self.privacy_owed()
    }

    /// A structure read ended: it lands unless a newer one has. Answers whether the structure is to be read again at once
    /// (a read that did not land owes its privacy). One that landed without some community's privacy
    /// ([`Loaded::unread`]) owes that, and it is read after a wait, a few times ([`Self::privacy_failed`]). The count of
    /// those starts again with a read that got all it asked for while no community is owed. An older read still out may
    /// owe one yet: that takes an op 54 each time, so it does not repeat by itself.
    async fn on_structure_read(&mut self, seq: u64, loaded: Loaded) -> bool {
        if self.structure.lands(seq) {
            let unread = loaded.unread.clone();
            if seq >= self.structure_retry.failed_seq {
                self.structure_retry.failed = false;
                self.structure_retry.delay_ms = 0;
            }
            self.on_loaded(loaded).await;
            if self.files_run == FilesRun::AfterList {
                self.files_run = FilesRun::Now;
            }
            if !unread.is_empty() {
                self.privacy_unread(Some(unread));
                self.privacy_failed();
            } else if !self.privacy_owed() {
                self.structure_retry.partial = 0;
            }
            false
        } else {
            self.privacy_unread(loaded.due)
        }
    }

    /// Shows the lists as the last start read them. They name things and decide nothing: `communities_loaded` stays
    /// false, nothing is compared with them to tell of a removal or of a server joined again ([`Publisher::listed`]), no
    /// group is expected by them, nobody can act on them ([`SocketRequests::keep_to_names`]), and no stored message of a
    /// server is shown by them ([`RemovalGate::listed`]).
    async fn show_kept(&mut self, lists: crate::kept::Lists) {
        if self.state.communities_loaded {
            return;
        }
        gate(&self.removals).listed = Some(HashSet::new());
        self.state.communities = lists.communities;
        self.state.channels = lists.channels;
        self.state.members = lists.members;
        self.state.private_unread = lists.private_unread;
        self.engine.let_direct_all().await;
        let all = self.state.channels.iter().map(|c| c.id.0).collect();
        self.refresh_channels(&all).await;
    }

    /// A read begun at the `readies`th ready found `channels` in their server's list: the pages to read again, and the
    /// group of the channel somebody looks at, which is read as one that changed. One begun before the last ready says
    /// nothing any more: the account may have been removed while the connection was down.
    async fn on_listed(
        &mut self,
        readies: u64,
        channels: &[ChannelId],
    ) -> (Vec<[u8; 16]>, Option<[u8; 16]>) {
        let now = readies == self.state.connection.readies;
        if !now || !gate(&self.removals).list(channels) {
            return (Vec::new(), None);
        }
        let mut focused = None;
        if let Some(focus) = self.focus.filter(|f| channels.contains(f)) {
            let rows = self.engine.groups().await;
            focused = channel_group(focus, &rows).map(|g| g.group_id);
        }
        (channels.iter().map(|c| c.0).collect(), focused)
    }

    /// Keeps the lists shown for the next start, whole, in place of the last ones.
    fn keep_lists(&mut self) {
        let Some(kept) = self.kept.clone() else {
            return;
        };
        self.kept_writes += 1;
        let (n, row) = (self.kept_writes, crate::kept::Kept::row(&self.state));
        tokio::task::spawn_blocking(move || kept.put(n, &row));
    }

    async fn on_loaded(&mut self, mut loaded: Loaded) {
        let private_unread = carry_private(&self.state, &mut loaded);
        let policy = self.engine.instance().policy_version;
        let expected = loaded
            .channels
            .iter()
            .filter(|c| c.is_text())
            .filter_map(|c| {
                c.text_group_id.map(|g| ExpectedGroup {
                    group_id: g.0,
                    community_id: Some(c.community_id.0),
                    channel_id: c.id.0,
                    policy_version: policy,
                })
            })
            .collect();
        let now: HashSet<CommunityId> = loaded.communities.iter().map(|c| c.id).collect();
        // controller.ts `dropCommunity`: a server this account is no longer in, or a channel deleted (or no longer
        // visible) in one still listed, shows nothing of its stored messages: timeline, pins, mention rows, search
        // hits, thread data ([`take_down_stored`]).
        let listed_now: HashSet<ChannelId> = loaded
            .channels
            .iter()
            .filter(|c| now.contains(&c.community_id))
            .map(|c| c.id)
            .collect();
        let dropped: Vec<ChannelId> = self
            .state
            .channels
            .iter()
            .filter(|c| !listed_now.contains(&c.id))
            .map(|c| c.id)
            .collect();
        for id in &dropped {
            take_down_stored(&mut self.state, *id);
            self.state.messages.unavailable.remove(id);
        }
        // A channel listed now that was not: a reader that skipped its group as not listed ([`stored_access`]: the
        // mentions inbox, the open thread) reads it again, as on a release.
        let was: HashSet<ChannelId> = self
            .state
            .channels
            .iter()
            .filter(|c| {
                self.state
                    .communities
                    .iter()
                    .any(|x| x.id == c.community_id)
            })
            .map(|c| c.id)
            .collect();
        if listed_now.iter().any(|c| !was.contains(c)) {
            gate(&self.removals).released += 1;
        }
        // The focused channel a list shows for the first time (a restart whose first structure read was refused and
        // retried): it was held, so no group change read it; it reads itself now, as a changed focused channel does.
        let focus_listed = self
            .focus
            .filter(|f| listed_now.contains(f) && !was.contains(f));
        let names: HashMap<CommunityId, String> = loaded
            .communities
            .iter()
            .map(|c| (c.id, c.name.clone()))
            .collect();
        let before = self.listed.replace(names);
        if let Some(before) = &before {
            // controller.ts 3073-3100: a server the previous read listed and this one does not, that this account did
            // not leave or delete, is a removal. A server listed again drops its notice (a superset of the web's
            // join-only drop: a join made elsewhere shows up in the list alone).
            let fresh = {
                let mut mine = self
                    .self_removed
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let fresh = notices(before, &now, &mine, &mut self.removal_seq);
                for c in &now {
                    mine.listed(*c);
                }
                fresh
            };
            self.state
                .removal_notices
                .retain(|n| !now.contains(&n.community));
            self.state.removal_notices.extend(fresh);
            let over = self
                .state
                .removal_notices
                .len()
                .saturating_sub(REMOVALS_MAX);
            self.state.removal_notices.drain(..over);
        }
        let rejoined: Vec<CommunityId> = match &before {
            Some(before) => now
                .iter()
                .filter(|c| !before.contains_key(c))
                .copied()
                .collect(),
            // The first read this client lands has no earlier list to compare with, yet the account may have been
            // admitted again since this device's ready: the ready's catch-up or removal-feed read met the lost leaf
            // and its resync was refused (not-member), and the join landed before this read. A listed server holding
            // a group this client was told it is no longer a member of is one joined again.
            None => {
                let rows = self.engine.groups().await;
                now.iter()
                    .filter(|c| {
                        rows.iter().any(|r| {
                            r.kind == 0
                                && r.community_id == Some(c.0)
                                && self.not_member.contains(&GroupId(r.group_id))
                        })
                    })
                    .copied()
                    .collect()
            }
        };
        if before.is_none() {
            let rows = self.engine.groups().await;
            self.first_list_resyncs = rows
                .iter()
                .filter(|r| r.kind == 0 && self.resyncing.contains(&GroupId(r.group_id)))
                .filter_map(|r| {
                    let c = CommunityId(r.community_id?);
                    (now.contains(&c) && !rejoined.contains(&c)).then_some((GroupId(r.group_id), c))
                })
                .collect();
        } else {
            // A server a later list leaves out, or shows joined again by itself, is out of the window.
            self.first_list_resyncs
                .retain(|_, c| now.contains(c) && !rejoined.contains(c));
        }
        self.joined_again(&rejoined, &loaded.channels).await;
        // The releases channel is known from the first frame: the composer's gate and the notify default need it before
        // any op 54. A community not read yet (a first sign-in, a restart, a join) is read now; a failed read is tried again
        // with the next structure read.
        if let Some(inner) = self.inner.get().and_then(Weak::upgrade) {
            for c in &loaded.communities {
                if !self.state.server_admin.releases.contains_key(&c.id) {
                    let (reading, community) = (inner.clone(), c.id);
                    drop(inner.spawn(async move {
                        let _ = crate::features::server_admin::reload_releases(&reading, community)
                            .await;
                        Ok::<(), ClientError>(())
                    }));
                }
            }
        }
        self.state.communities = loaded.communities;
        self.state.people.keep_presence_of(&self.state.communities);
        self.state.communities_loaded = true;
        self.state.channels = loaded.channels;
        self.state
            .members
            .retain(|c, _| loaded.members.contains_key(c));
        for (community, members) in loaded.members {
            self.state.set_members(community, members);
        }
        self.state.private_unread = private_unread;
        self.engine.set_expected(expected);
        self.keep_lists();
        let kept = gate(&self.removals).listed.is_some();
        if kept {
            // Shown before they permit anything, and before the timelines are read.
            self.refresh_channels(&HashSet::new()).await;
            self.publish();
            // Only now: until then a reader would ask the lists shown before, the kept ones.
            gate(&self.removals).listed = None;
            let listed = listed_now.iter().map(|c| c.0).collect();
            self.engine.lists_read(&listed).await;
            // Whoever was held because the lists only named things asks again.
            gate(&self.removals).released += 1;
        }
        // Every channel's group state and timeline, and the badges.
        let all: HashSet<[u8; 16]> = self.state.channels.iter().map(|c| c.id.0).collect();
        self.refresh_channels(&all).await;
        self.read_all = true;
        if let Some(focus) = focus_listed {
            let rows = self.engine.groups().await;
            if let Some(g) = channel_group(focus, &rows) {
                let group = HashSet::from([g.group_id]);
                self.refresh_groups(&group, &HashSet::new()).await;
            }
        }
    }

    /// Re-reads what the changed groups show: the bound channels' timelines and every badge. `pages` are channels whose
    /// page changed (nothing new in them): their timelines are read too, without moving a read marker.
    async fn refresh_groups(&mut self, groups: &HashSet<[u8; 16]>, pages: &HashSet<[u8; 16]>) {
        let rows = self.engine.groups().await;
        let mut channels: HashSet<[u8; 16]> = rows
            .iter()
            .filter(|r| r.kind == 0 && groups.contains(&r.group_id))
            .map(|r| r.target_id)
            .collect();
        // A focused channel that changed is read as it changes.
        if let Some(focus) = self.focus
            && channels.contains(&focus.0)
            && self.held
                != Some(DividerKey {
                    channel: focus,
                    thread: None,
                })
        {
            // A channel focused at launch holds its read marker until its backlog is visible: the group's head can run
            // ahead of the rows a read shows, and marking it would read them before the divider took the marker.
            let settled = if self.settling == Some(focus) {
                let pending = self.capture_divider(focus).await;
                let taken = self.state.dividers.contains_key(&DividerKey {
                    channel: focus,
                    thread: None,
                });
                // The backlog read to the end with nothing unread in it: nothing to mark, the channel reads as usual.
                // The engine reports the group changed as its catch-up ends ([`Engine::backlog_pending`]), so this runs
                // then.
                let done = taken || !pending;
                if done {
                    self.settling = None;
                }
                done
            } else {
                true
            };
            if settled {
                let _ = self.read_focused(focus).await;
            }
        }
        channels.extend(pages);
        // Whether somebody can still be asked for their list is known by every group: a line that says "yet" may be a gap
        // since any of them changed.
        channels.extend(self.open_channels().map(|c| c.0).filter(|c| {
            let shown = self.state.timelines.get(&ChannelId(*c));
            shown.is_some_and(|t| t.items.iter().any(|i| i.is_unchecked_history()))
        }));
        self.refresh_channels(&channels).await;
    }

    /// The channels a person looks at come first, and are shown before the others are read: a start reads every channel.
    async fn refresh_channels(&mut self, channels: &HashSet<[u8; 16]>) {
        let open: HashSet<[u8; 16]> = self.open_channels().map(|c| c.0).collect();
        let (first, others): (Vec<&[u8; 16]>, Vec<&[u8; 16]>) =
            channels.iter().partition(|c| open.contains(*c));
        let rows = self.engine.groups().await;
        let (not_member, resyncing) = (self.not_member.clone(), self.resyncing.clone());
        for ch in &mut self.state.channels {
            ch.group = channel_group_state(ch, &rows, &|g| not_member.contains(g), &|g| {
                resyncing.contains(g)
            });
        }
        self.state.messages.waiting = rows
            .iter()
            .filter(|r| r.kind == 0 && r.state != 4 && self.waiting.contains(&GroupId(r.group_id)))
            .map(|r| ChannelId(r.target_id))
            .collect();
        let shown_at = first.len();
        for (n, channel) in first.into_iter().chain(others).enumerate() {
            if n > 0 && n == shown_at && !self.outranked {
                // A channel focused at launch: what came in for it is shown with its divider, never without. The marker
                // stays held until [`Self::refresh_groups`] settles it.
                if let Some(focus) = self.settling {
                    self.capture_divider(focus).await;
                }
                // As at the end: what is no longer to be read is taken down, with no wait left before it is shown.
                let rows = self.engine.groups().await;
                self.take_down_held(channels, &rows);
                self.publish();
            }
            let id = ChannelId(*channel);
            let group_state = self.state.channel(id).map(|c| c.group).unwrap_or_default();
            // No group, or a gone one: nothing of the store is shown.
            let Some(group) = channel_group(id, &rows).filter(|g| g.state != 4).cloned() else {
                take_down_stored(&mut self.state, id);
                continue;
            };
            // A channel of a server this account is not in (kicked, banned, left) shows nothing of what its group
            // still holds (controller.ts `dropCommunity`): [`stored_access`] holds it, below.
            // A removal feed not read yet: the store may hold a message removed meanwhile. The timeline is shown as
            // loading (no timeline), never with what the store holds; a feed that cannot be read is the channel's
            // state (`messages.unavailable`), with why.
            // A community group that is not active (or turned active, its feed not read since) is held the same way.
            let (access, failed) = {
                let held = gate(&self.removals);
                (
                    stored_access(&group, &held, &self.state),
                    held.failed.get(&group.group_id).cloned(),
                )
            };
            if access != StoredAccess::Read {
                if access == StoredAccess::Held {
                    take_down_stored(&mut self.state, id);
                }
                match failed {
                    Some(why) => {
                        self.state.messages.unavailable.insert(id, why);
                    }
                    None => {
                        self.state.messages.unavailable.remove(&id);
                    }
                }
                continue;
            }
            self.state.messages.unavailable.remove(&id);
            let timeline = self.read_timeline(id, group_state, &group).await;
            if let Some(t) = timeline {
                self.state.timelines.insert(id, t);
                self.read_since.insert(id, self.state.connection.readies);
            }
            // Part C wave 4: a DM's history opt-ins (its group has no community), read with its timeline, so the
            // DM's switch follows a type 8 sent from any of this account's devices.
            if group.community_id.is_none() {
                let g = group.group_id;
                let read = try_core(&self.core, move |c| (c.history_opt_ins(&g), c.outbox(&g)))
                    .await
                    .ok();
                let (rows, outbox) = match read {
                    Some((rows, outbox)) => (rows.ok(), outbox.ok()),
                    None => (None, None),
                };
                match rows.map(|raw| decode_opt_ins(&raw)) {
                    Some(Ok(mut rows)) => {
                        // A type 8 this device queued and has not sent yet is what its switch shows meanwhile, so a
                        // second press never repeats the first one's envelope.
                        // Display only: the sharer is stricter, any unsent "off" stops a share
                        // (`history::share::withdraw_unsent`).
                        let queued = outbox
                            .and_then(|raw| decode_outbox(&raw).ok())
                            .and_then(|o| queued_opt_in(&o));
                        if let Some(on) = queued {
                            let user = crate::state::UserId(self.own_user);
                            match rows.iter_mut().find(|r| r.user == user) {
                                Some(r) => r.on = on,
                                None => rows.push(crate::state::dms::OptIn { user, on, seq: 0 }),
                            }
                        }
                        self.state.dms.opt_ins.insert(id, rows);
                    }
                    // Unreadable reads as off (fail closed), as the core's own answer does.
                    _ => {
                        self.state.dms.opt_ins.remove(&id);
                    }
                }
            }
        }
        let channel_of: HashMap<GroupId, ChannelId> = rows
            .iter()
            .filter(|r| r.kind == 0)
            .map(|r| (GroupId(r.group_id), ChannelId(r.target_id)))
            .collect();
        if let Ok(Ok(Ok(activity))) = try_core(&self.core, |c| {
            c.activity().map(|raw| decode_activity(&raw))
        })
        .await
        {
            self.state.unread = build_badges(&activity, &channel_of);
        }
        // The reads above wait on the core: a group may have been held meanwhile (a feed read failed, the engine marked
        // it owed as it turned active). Asked again here, with no wait left before this loop publishes, so what the
        // reads assembled of a group held since is taken down rather than shown.
        let rows = self.engine.groups().await;
        self.take_down_held(channels, &rows);
    }

    /// Takes down what `channels` show of a group that is no longer to be read ([`stored_access`] against the gate and
    /// the state now). Synchronous: no hold can land between this check and the publish that follows it.
    fn take_down_held(&mut self, channels: &HashSet<[u8; 16]>, rows: &[GroupRow]) {
        let held = gate(&self.removals);
        for channel in channels {
            let id = ChannelId(*channel);
            let access = channel_group(id, rows)
                .map_or(StoredAccess::Held, |g| stored_access(g, &held, &self.state));
            if access == StoredAccess::Held {
                take_down_stored(&mut self.state, id);
            }
        }
    }

    async fn read_timeline(
        &self,
        channel: ChannelId,
        group_state: crate::state::ChannelGroupState,
        group: &GroupRow,
    ) -> Option<crate::state::Timeline> {
        let g = group.group_id;
        let limit = self.pages.get(&channel).map_or(TIMELINE_PAGE, |p| p.limit);
        // Taken before the rows are read: a file they show was not removed when the feed was last read to its end.
        let files = self.engine.files().access(group);
        let (rows, outbox) = try_core(&self.core, move |c| {
            (c.timeline(&g, 0, limit), c.outbox(&g))
        })
        .await
        .ok()?;
        let mut rows = decode_timeline(&rows.ok()?).ok()?;
        crate::state::messages::withhold_files(&mut rows, files);
        let outbox = outbox
            .ok()
            .and_then(|raw| decode_outbox(&raw).ok())
            .unwrap_or_default();
        Some(build_timeline(
            channel,
            group_state,
            &rows,
            &outbox,
            self.own_user,
            self.own_device,
            limit,
        ))
    }

    /// Keeps the channel's read marker as it stands, as its divider, when it holds unread top-level rows: called as the
    /// view opens, before [`Self::mark_read`] moves the marker.
    ///
    /// Answers whether the channel's backlog may still come in ([`Engine::backlog_pending`]; a channel whose group is
    /// not held yet has it pending until the first ready). It is asked before the capture reads the store, so a backlog
    /// it calls done is in what the capture read.
    async fn capture_divider(&mut self, channel: ChannelId) -> bool {
        let rows = self.engine.groups().await;
        let group = channel_group(channel, &rows)
            .filter(|g| g.state != 4)
            .map(|g| g.group_id);
        let pending = match group {
            Some(g) => self.engine.backlog_pending(g),
            None => self.state.connection.readies == 0,
        };
        let Some(group) = group else {
            return pending;
        };
        let read = try_core(&self.core, move |c| {
            let unread = c
                .activity()
                .ok()
                .and_then(|raw| decode_activity(&raw).ok())
                .is_some_and(|a| a.iter().any(|r| r.group_id == group && r.unread > 0));
            (unread, c.read_marker(&group))
        })
        .await;
        if let Ok((true, Ok(marker))) = read {
            self.state.dividers.insert(
                DividerKey {
                    channel,
                    thread: None,
                },
                marker,
            );
        }
        pending
    }

    /// "Mark unread" ([`Client::mark_unread`]): the marker moves to `seq - 1`; for the focused channel the divider moves with
    /// it and the auto-read is held.
    async fn mark_unread(&mut self, channel: ChannelId, seq: u64) -> Result<(), ClientError> {
        let rows = self.engine.groups().await;
        let Some(group) = channel_group(channel, &rows)
            .filter(|g| g.state != 4)
            .map(|g| g.group_id)
        else {
            return Err(ClientError::UnknownChannel);
        };
        let (marker, now) = (seq.saturating_sub(1), now_s());
        try_core(&self.core, move |c| c.set_read_marker(&group, marker, now))
            .await
            .map_err(|e| ClientError::Sync(e.to_string()))?
            .map_err(|e| ClientError::Sync(e.code.to_owned()))?;
        if self.focus == Some(channel) {
            let key = DividerKey {
                channel,
                thread: None,
            };
            self.state.dividers.insert(key, marker);
            self.held = Some(key);
        }
        Ok(())
    }

    /// controller.ts `markRead`: the marker goes to the group's head (the core clamps it). Top level only: a thread's
    /// replies have their own markers ([`crate::features::threads::Threads::open`]).
    async fn mark_read(&self, channel: ChannelId) -> Result<(), ClientError> {
        self.read_to_head(channel, false).await
    }

    /// The focused channel reads itself ([`Self::mark_read`]) only while the UI still shows it: once the UI has asked
    /// for another focus (still on its way to this loop, behind the work under way), a message that landed meanwhile
    /// was never on screen and stays unread (the gpui9 release run: the mentions inbox, opened as a message landed in
    /// the channel it left, found that message read).
    async fn read_focused(&self, channel: ChannelId) -> Result<(), ClientError> {
        self.read_to_head(channel, true).await
    }

    /// Whether the focus this loop holds is the one the UI last asked for.
    fn focus_current(&self) -> bool {
        self.link.focus_asked.load(Ordering::Acquire) == self.focus_taken
    }

    async fn read_to_head(
        &self,
        channel: ChannelId,
        while_focused: bool,
    ) -> Result<(), ClientError> {
        let rows = self.engine.groups().await;
        let Some(group) = channel_group(channel, &rows)
            .filter(|g| g.state != 4)
            .cloned()
        else {
            return Ok(());
        };
        // A gated group's messages are not shown, so they are not read either: the release re-runs reading.
        if read_blocked(&group, &gate(&self.removals), &self.state) {
            return Ok(());
        }
        let g = group.group_id;
        let newest = try_core(&self.core, move |c| c.timeline(&g, 0, 1))
            .await
            .ok()
            .and_then(Result::ok)
            .and_then(|raw| decode_timeline(&raw).ok())
            .and_then(|rows| rows.iter().map(|r| r.seq).max());
        let Some(newest) = newest else {
            return Ok(());
        };
        let head = group.next_seq.saturating_sub(1).max(newest);
        #[cfg(feature = "testing")]
        if while_focused {
            read_faults::channel_refresh(self.own_device, channel.0, head).await;
        }
        // Asked after the head was read: a message up to it landed while the channel was still the UI's focus.
        if while_focused && !self.focus_current() {
            return Ok(());
        }
        let now = now_s();
        try_core(&self.core, move |c| c.mark_read(&g, head, now))
            .await
            .map_err(|e| ClientError::Sync(e.to_string()))?
            .map_err(|e| ClientError::Sync(e.code.to_owned()))
    }

    /// The core is poisoned, a job panicked, or the store lost its identity: stop syncing for good (no job uses it again),
    /// drop the gateway, and say so.
    fn fail(&mut self) {
        self.upkeep.stop();
        self.engine.stop();
        self.link.disconnect();
        self.link.socket.close();
        self.end_account(AccountPhase::Failed);
        self.state.account.failure = Some(AccountFailure::Broken);
        self.state.account.ended = None;
        // A sign-out under way ends with the client, and nothing is left to take its mark back.
        self.sign_out_failed();
    }
}

/// Wakes the publisher once a second while the core's lock is not poisoned; a panicked core call ends no update of its
/// own, so this is what turns it into [`AccountPhase::Failed`].
async fn watch_poison(core: CoreHandle, updates: mpsc::UnboundedSender<Update>) {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        if core.is_poisoned() {
            let _ = updates.send(Update::Structure);
            return;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod error_code_tests {
    use super::ClientError;

    /// A log line names a refusal's code or the kind, never the text after it or an address.
    #[test]
    fn client_error_code_names_only_the_code() {
        assert_eq!(ClientError::Sync("E_X: some text".into()).code(), "E_X");
        assert_eq!(ClientError::Sync("plain".into()).code(), "sync");
        assert_eq!(
            ClientError::Network("10.0.0.1 refused the connection".into()).code(),
            "network"
        );
    }

    /// Every variant, built carrying the secret `/home/x`, and its expected label. The `match` is exhaustive, so a new
    /// variant fails to compile until it is named here.
    fn expected(e: &ClientError) -> &'static str {
        match e {
            ClientError::Store(_) => "store",
            ClientError::NoIdentity => "no_identity",
            ClientError::Revoked => "revoked",
            ClientError::AccountDeleted { .. } => "account_deleted",
            ClientError::ServerRestored => "server_restored",
            ClientError::FactorRequired => "factor_required",
            ClientError::Network(_) => "network",
            ClientError::Sync(_) => "sync",
            ClientError::UnknownChannel => "unknown_channel",
            ClientError::Stopped => "stopped",
            ClientError::Runtime(_) => "runtime",
        }
    }

    #[test]
    fn client_error_code_names_every_variant_without_its_text() {
        let secret = "/home/x";
        let all = [
            ClientError::Store(secret.into()),
            ClientError::NoIdentity,
            ClientError::Revoked,
            ClientError::AccountDeleted {
                username: super::ScreenName(secret.into()),
            },
            ClientError::ServerRestored,
            ClientError::FactorRequired,
            ClientError::Network(secret.into()),
            ClientError::Sync(secret.into()),
            ClientError::UnknownChannel,
            ClientError::Stopped,
            ClientError::Runtime(secret.into()),
        ];
        for e in &all {
            assert_eq!(e.code(), expected(e), "{e:?}");
            assert!(!e.code().contains(secret), "{e:?}");
            if let ClientError::AccountDeleted { .. } = e {
                assert!(
                    !e.to_string().contains(secret),
                    "a name in a text a log may take"
                );
                assert!(!format!("{e:?}").contains(secret), "or in a debug print");
            }
        }
    }
}
