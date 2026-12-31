//! Area **threads** (Task 11): reply, open a thread, page it, separate thread drafts and thread mention badges.
//!
//! Ports: packages/web/src/thread-request.ts, packages/web/src/screens/conversation/ThreadView.tsx and the worker's
//! `openThread` / `closeThread` / `refreshThread` / `threadOf` (packages/client-core/src/worker/controller.ts).
//!
//! * A **reply** (`reply`) is a type-0 post whose `reply_to` names the original; it shows in the channel with a reply line.
//! * A **thread reply** (`send_in_thread`) is a type-0 post whose `thread_id` names a held root; the core keeps it out of
//!   the channel's timeline and lists it in the thread. The outbox row does not name its thread, so this keeps the
//!   pending ones itself ([`is_thread_send`]) until the core stores them (controller.ts `threadSends`).
//! * The **open thread** is read from the core's `thread_timeline` (one page of [`THREAD_PAGE`], older pages with
//!   [`Threads::load_earlier`]) and re-read whenever the client publishes a new state, so a peer's reply shows at once.
//! * **Summaries** (the count and last time under a root in the channel) are read from the channel timeline's 19th
//!   column for every channel the UI [tracks](Threads::track).
//! * **Mention badges** are the core's own: a thread reply that mentions this account counts in the channel's `mentions`
//!   badge against its thread's marker; the channel's `unread` count and the main timeline never include a thread reply.
//! * **Unread** per thread: each thread has its own read marker. Opening a thread reads it (its divider is the marker as it
//!   stood before), [`Threads::mark_unread`] moves it back and holds it until the pane closes, and every summary carries
//!   the core's `thread_activity` counts.
//! * **Drafts** are kept per thread ([`super::drafts`], `threads.draft.<root>`), apart from the channel's draft.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, Weak};
use std::time::Duration;

use tokio::sync::{oneshot, watch};

use crate::client::{Client, ClientError, Inner, StoredAccess};
use crate::gateway::frames::Value;
use crate::read_order::ReadOrder;
use crate::state::messages::{
    AimedFold, TimelineRow, aim_folds, build_rows, decode_outbox, decode_timeline, pending_folds,
};
use crate::state::threads::{OpenThread, ReplyTarget, ThreadData, ThreadListEntry, ThreadSummary};
use crate::state::{
    AppState, ChannelGroupState, ChannelId, DividerKey, MessageId, TIMELINE_PAGE, TimelineItem,
};
use crate::sync::GroupRow;
use crate::sync::api::try_core;
use crate::sync::value::{self, DecodeError, Rows, arr, at_least, bin16, opt, u53};

/// controller.ts `THREAD_PAGE`: the replies read for an open thread, and for each page after it.
pub const THREAD_PAGE: u32 = 200;

type Id = [u8; 16];

/// What one client keeps for this area. It is per client, not per process: two clients in one process (two instances) never
/// see each other's pending sends or loops.
#[derive(Default)]
pub(crate) struct PerClient {
    /// This device's own thread replies that the core has not stored yet: message id -> (thread root, group). The outbox
    /// row does not name its thread (controller.ts `threadSends`), so the pane asks here.
    sends: Mutex<HashMap<Id, (Id, Id)>>,
    /// The refresh loop runs.
    watching: AtomicBool,
    /// What the last refresh saw, so an unrelated publish reads nothing.
    last: Mutex<Option<Signature>>,
    /// Heavy reads (a channel timeline, a thread page): the cost the loop is held to.
    reads: AtomicUsize,
    /// The open thread that "Mark unread" holds: while it is the open one, nothing reads it until the pane closes.
    held: Mutex<Option<OpenThread>>,
    /// The thread the pane shows as the UI last asked ([`Threads::open`], [`Threads::close`]), set before the state
    /// that says so is published: a read under way reads the open thread only while it is still this one.
    shown: Mutex<Option<OpenThread>>,
    /// Which read of the open thread may still land ([`Threads::open`] and the refreshes): a thread reply's own read runs
    /// beside the loop's, so an older one ending late would put back what a newer one saw gone (a deleted reply), and
    /// the loop would not read it again (its [`Signature`] does not move).
    thread_order: Mutex<ReadOrder>,
    /// [`crate::sync::file_removals::FileGate::shown`] as the open thread's earlier pages were read: once it moved, what
    /// they show of files may be out of date, and they are let go.
    files_shown: Mutex<Option<u64>>,
    /// Tests and feature `testing`: the hold armed for the next read of the open thread from one origin
    /// ([`Threads::hold_next_read`]).
    #[cfg(any(test, feature = "testing"))]
    next_hold: Mutex<Option<(ReadFrom, HeldRead)>>,
}

/// What started a read of the open thread. A test holds the next read from one origin ([`Threads::hold_next_read`]), so
/// the loop's reads never take a hold armed for a reply's own read; a shipping build only passes it along.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadFrom {
    /// [`Threads::open`]'s own read.
    Open,
    /// A thread reply's own refresh ([`Threads::send_in_thread`], [`Threads::reply_in_thread`]).
    Send,
    /// The refresh loop's read after a change.
    Loop,
    /// Any other refresh ([`Threads::refresh`], `track`, a marker move, a block).
    Other,
}

/// Tests and feature `testing`: one read of the open thread held after its core read ([`Threads::hold_next_read`]).
#[cfg(any(test, feature = "testing"))]
pub struct ReadHold {
    /// The held read has read the core and waits.
    pub reached: oneshot::Receiver<()>,
    /// Lets it go on.
    pub release: oneshot::Sender<()>,
    /// Whether it landed, sent once any publish it makes is queued.
    pub landed: oneshot::Receiver<bool>,
}

/// The read's side of a [`ReadHold`].
#[cfg(any(test, feature = "testing"))]
struct HeldRead {
    reached: oneshot::Sender<()>,
    release: oneshot::Receiver<()>,
    landed: oneshot::Sender<bool>,
}

/// Tests and feature `testing`: the hold one read took, if any; nothing in a shipping build.
#[cfg(any(test, feature = "testing"))]
type Hold = Option<HeldRead>;
#[cfg(not(any(test, feature = "testing")))]
type Hold = NoHold;

/// Tests and feature `testing`: where a held read tells whether it landed.
#[cfg(any(test, feature = "testing"))]
type Landed = Option<oneshot::Sender<bool>>;
#[cfg(not(any(test, feature = "testing")))]
type Landed = NoHold;

/// A shipping build's [`Hold`] and [`Landed`]: no read is ever held.
#[cfg(not(any(test, feature = "testing")))]
struct NoHold;

/// A read of the open thread from its start to its end: its number ([`ReadOrder::start`]) and the test hold it took.
struct PaneRead {
    seq: u64,
    hold: Hold,
}

/// Tests and feature `testing`: a held read says it got here and waits to be let go.
#[cfg(any(test, feature = "testing"))]
async fn wait_hold(hold: Hold) -> Landed {
    let hold = hold?;
    let _ = hold.reached.send(());
    let _ = hold.release.await;
    Some(hold.landed)
}

#[cfg(not(any(test, feature = "testing")))]
async fn wait_hold(_: Hold) -> Landed {
    NoHold
}

#[cfg(any(test, feature = "testing"))]
fn tell_landed(landed: Landed, lands: bool) {
    if let Some(tx) = landed {
        let _ = tx.send(lands);
    }
}

#[cfg(not(any(test, feature = "testing")))]
fn tell_landed(_: Landed, _: bool) {}

/// What a refresh depends on: the tracked channels' groups (their next seq moves with every row, a thread reply
/// included) and shown timelines, the open thread, this client's pending thread sends, and what waits in the open thread's
/// outbox (a change waiting for a reply, or refused, moves no seq).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Signature {
    channels: Vec<ChannelLook>,
    open: Option<OpenThread>,
    pending: usize,
    /// The open thread's channel: each row of its outbox, and whether it failed.
    outbox: Vec<(Id, bool)>,
    /// The removal gate's releases ([`Inner::removals_released`]): a group skipped while it waited is read on release.
    released: u64,
    /// Moves when what is shown of files may have changed ([`crate::sync::file_removals::FileGate::shown`]).
    files: u64,
}

/// One tracked channel: its group's (next seq, state, changes reported: a removal moves no seq) and how many rows its
/// timeline shows.
type ChannelLook = (ChannelId, Option<(u64, u8, u64)>, usize);

impl PerClient {
    fn hold(&self, open: OpenThread) {
        if let Ok(mut h) = self.held.lock() {
            *h = Some(open);
        }
    }

    fn release(&self) {
        if let Ok(mut h) = self.held.lock() {
            *h = None;
        }
    }

    /// The hold is for the thread it names only: another thread opening ends it.
    fn release_unless(&self, open: OpenThread) {
        if let Ok(mut h) = self.held.lock()
            && *h != Some(open)
        {
            *h = None;
        }
    }

    fn set_shown(&self, open: Option<OpenThread>) {
        if let Ok(mut s) = self.shown.lock() {
            *s = open;
        }
    }

    /// Whether the pane still shows `open` (a poisoned lock answers no: the thread stays unread).
    fn shows(&self, open: OpenThread) -> bool {
        self.shown.lock().is_ok_and(|s| *s == Some(open))
    }

    fn holds(&self, open: OpenThread) -> bool {
        self.held.lock().is_ok_and(|h| *h == Some(open))
    }

    /// A read of the open thread from `from` starts (just before its `read_thread`): its number, and the test hold if
    /// one is armed for `from`. `None` when the order's lock is poisoned.
    fn start_read(&self, from: ReadFrom) -> Option<PaneRead> {
        let seq = self.thread_order.lock().ok()?.start();
        #[cfg(any(test, feature = "testing"))]
        let hold = self
            .next_hold
            .lock()
            .ok()
            .and_then(|mut h| h.take_if(|(armed, _)| *armed == from).map(|(_, held)| held));
        #[cfg(not(any(test, feature = "testing")))]
        let hold = {
            let _ = from;
            NoHold
        };
        Some(PaneRead { seq, hold })
    }

    /// `read` of `open` has answered (`publish` is `None` when it failed): it lands only if `open` is still the thread
    /// the pane shows and no newer read has landed, and then `publish` queues its page under the order's lock, so the
    /// pages queue in the order they land. A read of a thread no longer shown never lands, so it cannot refuse the
    /// shown thread's reads. Answers whether it landed.
    async fn end_read(
        &self,
        read: PaneRead,
        open: OpenThread,
        publish: Option<impl FnOnce()>,
    ) -> bool {
        let landed = wait_hold(read.hold).await;
        let lands = publish.is_some_and(|publish| {
            let Ok(mut order) = self.thread_order.lock() else {
                return false;
            };
            // `shown` is set before the state that opens or closes a thread is published, so this agrees with the
            // closure's own check of the open thread.
            let lands = self.shows(open) && order.lands(read.seq);
            if lands {
                publish();
            }
            lands
        });
        tell_landed(landed, lands);
        lands
    }

    fn has_send(&self, msg: &Id) -> bool {
        self.sends.lock().is_ok_and(|s| s.contains_key(msg))
    }

    /// Drops the thread sends of `group` that the outbox no longer holds (stored or discarded).
    fn settle(&self, group: Id, outbox: &HashSet<Id>) {
        if let Ok(mut sends) = self.sends.lock() {
            sends.retain(|msg, (_, g)| *g != group || outbox.contains(msg));
        }
    }
}

type Clients = Vec<(Weak<Inner>, Arc<PerClient>)>;
static CLIENTS: LazyLock<Mutex<Clients>> = LazyLock::new(Mutex::default);

/// The state of `inner`'s client, made on first use.
fn per_client(inner: &Arc<Inner>) -> Arc<PerClient> {
    let mut clients = CLIENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    clients.retain(|(w, _)| w.strong_count() > 0);
    let mine = Arc::downgrade(inner);
    if let Some((_, state)) = clients.iter().find(|(w, _)| Weak::ptr_eq(w, &mine)) {
        return state.clone();
    }
    let state = Arc::new(PerClient::default());
    clients.push((mine, state.clone()));
    state
}

/// Whether the outbox row `msg` is a reply in a thread of any client of this process (message ids are random, so no row
/// of another client can match). The channel's timeline build (`state::messages::build_timeline`) leaves such a row out while
/// it is pending; one built before the reply was noted is corrected by this area's refresh.
pub fn is_thread_send(msg: &[u8; 16]) -> bool {
    CLIENTS
        .lock()
        .is_ok_and(|c| c.iter().any(|(_, state)| state.has_send(msg)))
}

/// The threads area's handle for threads: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Threads {
    inner: Arc<Inner>,
    state: watch::Receiver<Arc<AppState>>,
    me: Arc<PerClient>,
}

impl Client {
    /// The [`Threads`] handle.
    pub fn threads(&self) -> Threads {
        Threads::of(self.inner())
    }
}

impl Threads {
    pub(crate) fn of(inner: &Arc<Inner>) -> Self {
        Self {
            inner: inner.clone(),
            state: inner.states(),
            me: per_client(inner),
        }
    }
}

type Done<T> = oneshot::Receiver<Result<T, ClientError>>;

fn sync_err(code: impl Into<String>) -> ClientError {
    ClientError::Sync(code.into())
}

fn decode_err(e: DecodeError) -> ClientError {
    sync_err(format!("E_CORE_DECODE: {e}"))
}

impl Threads {
    // ---- reading ----

    /// Keeps `channel`'s thread summaries fresh (the count under a root) and starts this client's refresh loop once. The
    /// UI calls it for the channel it shows; calling it again is free.
    pub fn track(&self, channel: ChannelId) {
        if !self.inner.snapshot().threads.tracked.contains(&channel) {
            self.inner.publish(move |s| {
                s.threads.tracked.insert(channel);
            });
        }
        self.start_loop();
        let (inner, me) = (self.inner.clone(), self.me.clone());
        drop(self.inner.spawn(async move {
            refresh(&inner, &me, Some(channel), ReadFrom::Other).await;
            Ok(())
        }));
    }

    /// Stops keeping `channel`'s summaries (the channel closed).
    pub fn untrack(&self, channel: ChannelId) {
        self.inner.publish(move |s| {
            s.threads.tracked.remove(&channel);
            s.threads.summaries.remove(&channel);
            s.threads.list.remove(&channel);
            s.threads.listing.remove(&channel);
        });
    }

    /// Reads `root`'s thread (the page of the newest [`THREAD_PAGE`] replies) and shows it: the aside opens at once and
    /// fills when the read answers. A second thread in the same client closes the first (the worker keeps one open).
    pub fn open(&self, channel: ChannelId, root: MessageId) -> Done<()> {
        let open = OpenThread { channel, root };
        self.me.release_unless(open);
        self.me.set_shown(Some(open));
        self.inner.publish(move |s| show(s, open));
        self.start_loop();
        let (inner, me) = (self.inner.clone(), self.me.clone());
        self.inner.spawn(async move {
            // The marker as it stood before this open, kept for the divider; then the thread is read.
            let marked = mark_open_read(&inner, &me, open, true).await;
            let order = me.start_read(ReadFrom::Open).ok_or(ClientError::Stopped)?;
            // A group this device does not hold (or cannot read) shows an empty thread, whose pane says the root cannot be
            // shown (`thread.rootMissing`), as the worker's `refreshThread` does for a null group.
            let read = read_thread(&inner, &me, open, None)
                .await
                .map(|(data, _)| data);
            let failed = read.as_ref().err().cloned();
            // A group waiting for a ready's feed read keeps the pane loading: the loop reads it on release.
            let waiting = matches!(&failed, Some(ClientError::Sync(code)) if code == REMOVALS_WAIT);
            let rows = channel_rows(&inner, channel).await;
            let group = rows.first().map(|r| r.group_id);
            let data = read.unwrap_or_else(|_| empty_thread(channel));
            let checked = failed.is_none();
            // Only if no newer read of the thread has landed (a refresh's, started after this one).
            me.end_read(
                order,
                open,
                (!waiting).then_some(|| {
                    inner.publish_checked(rows, move |s, readable| {
                        // What was read is shown only if its group may still be shown.
                        let data = if checked && !group.is_some_and(|g| readable(&g)) {
                            empty_thread(channel)
                        } else {
                            data
                        };
                        if s.threads.open == Some(open)
                            && s.threads.threads.get(&open.root) != Some(&data)
                        {
                            s.threads.threads.insert(open.root, data);
                        }
                    });
                }),
            )
            .await;
            if marked {
                // The summaries and the channel's mention badge carry the read thread.
                refresh(&inner, &me, Some(channel), ReadFrom::Other).await;
            }
            failed.map_or(Ok(()), Err)
        })
    }

    /// "Mark unread" from `seq` of the open thread `root` of `channel`: the thread's marker goes to `seq - 1`, the divider
    /// to the same place, and the pane stops reading the thread until it closes. A thread that is not the open one only
    /// has its marker moved.
    pub fn mark_unread(&self, channel: ChannelId, root: MessageId, seq: u64) -> Done<()> {
        let (inner, me) = (self.inner.clone(), self.me.clone());
        self.inner.spawn(async move {
            let group = group_of(&inner, channel).await?;
            let marker = seq.saturating_sub(1);
            let now = crate::client::now_s();
            // Hold first: a refresh between the write and the hold would read the thread again.
            let open = OpenThread { channel, root };
            let held = inner.snapshot().threads.open == Some(open);
            if held {
                me.hold(open);
            }
            let wrote = try_core(inner.engine().core(), move |c| {
                c.set_thread_read_marker(&group, &root.0, marker, now)
            })
            .await
            .map_err(|e| ClientError::Sync(e.to_string()))
            .and_then(|r| r.map_err(|e| sync_err(e.code)));
            if let Err(e) = wrote {
                if held {
                    me.release();
                }
                return Err(e);
            }
            if held {
                let key = DividerKey {
                    channel,
                    thread: Some(root),
                };
                inner.publish(move |s| {
                    if s.threads.open == Some(open) {
                        s.dividers.insert(key, marker);
                    }
                });
            }
            inner.reread(group);
            refresh(&inner, &me, Some(channel), ReadFrom::Other).await;
            Ok(())
        })
    }

    /// Closes the aside and forgets what it read; the thread stays the one [`ThreadState::last_open`] names.
    ///
    /// [`ThreadState::last_open`]: crate::state::threads::ThreadState::last_open
    pub fn close(&self) {
        self.me.release();
        self.me.set_shown(None);
        self.inner.publish(hide);
    }

    /// Reopens the thread the aside showed last (the header's "Threads" button), if any.
    pub fn reopen_last(&self) -> Done<()> {
        match self.inner.snapshot().threads.last_open {
            Some(last) => self.open(last.channel, last.root),
            None => {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(Ok(()));
                rx
            }
        }
    }

    /// The page of replies before the oldest one read of the open thread, prepended to it. One that was read before what is
    /// shown of files changed is dropped, and the next call reads it again.
    pub fn load_earlier(&self) -> Done<()> {
        let (inner, me, again) = (self.inner.clone(), self.me.clone(), self.clone());
        self.inner.spawn(async move {
            let snap = inner.snapshot();
            let Some(open) = snap.threads.open else {
                return Ok(());
            };
            let Some(current) = snap.threads.threads.get(&open.root).cloned() else {
                return Ok(());
            };
            let Some(oldest) = current.replies.iter().find_map(|r| r.seq) else {
                return Ok(());
            };
            let files = inner.engine().files().shown();
            let rows = channel_rows(&inner, open.channel).await;
            let group = rows.first().map(|r| r.group_id);
            let changes = inner.stored_changes().clone();
            let seen = group.map(|g| changes.of(&g));
            let (older, _) = read_thread(&inner, &me, open, Some(oldest)).await?;
            inner.clone().publish_checked(rows, move |s, readable| {
                if s.threads.open != Some(open) || !group.is_some_and(|g| readable(&g)) {
                    return;
                }
                if group.map(|g| changes.of(&g)) != seen {
                    // It may hold a message that was removed since, and no later read would look at it: once more.
                    drop(again.load_earlier());
                    return;
                }
                if let Some(now) = s.threads.threads.get_mut(&open.root) {
                    if let Ok(mut shown) = me.files_shown.lock()
                        && *shown.get_or_insert(files) != files
                    {
                        return;
                    }
                    let mut replies = older.replies;
                    replies.extend(std::mem::take(&mut now.replies));
                    now.replies = replies;
                    now.has_earlier = older.has_earlier;
                }
            });
            Ok(())
        })
    }

    /// Reads `channel`'s thread list from the local core (the header's Threads button): latest reply first. Nothing
    /// goes to the server, which has no thread concept.
    ///
    /// The channel's list is then read again on every refresh until [`Threads::unlist`]. A channel that is not tracked
    /// (or no longer is) gets no list.
    pub fn list(&self, channel: ChannelId) -> Done<()> {
        self.inner.publish(move |s| {
            if s.threads.tracked.contains(&channel) {
                s.threads.listing.insert(channel);
            }
        });
        let (inner, me) = (self.inner.clone(), self.me.clone());
        self.inner.spawn(async move {
            me.reads.fetch_add(1, Ordering::AcqRel);
            read_list(&inner, channel).await;
            // The publishes are queued: wait until the list is in the state the caller reads next.
            let _ = inner.publish_settled(|_| {}).await;
            Ok(())
        })
    }

    /// No window shows `channel`'s list any more: a refresh stops reading it.
    pub fn unlist(&self, channel: ChannelId) {
        self.inner.publish(move |s| {
            s.threads.listing.remove(&channel);
        });
    }

    /// Reads the tracked channels' summaries and the open thread again now.
    pub fn refresh(&self) -> Done<()> {
        let (inner, me) = (self.inner.clone(), self.me.clone());
        self.inner.spawn(async move {
            refresh(&inner, &me, None, ReadFrom::Other).await;
            Ok(())
        })
    }

    /// Tells the area what the viewer may do in `channel` (the roles area's resolved bits); `None` forgets it (unknown).
    pub fn set_channel_bits(&self, channel: ChannelId, bits: Option<u64>) {
        self.inner.publish(move |s| {
            match bits {
                Some(bits) => s.threads.channel_bits.insert(channel, bits),
                None => s.threads.channel_bits.remove(&channel),
            };
        });
    }

    // ---- replying ----

    /// Aims the composer at `target`: the reply bar shows it, and the next send of that channel is a reply to it.
    pub fn set_replying(&self, target: Option<ReplyTarget>) {
        self.inner.publish(move |s| s.threads.replying = target);
    }

    /// The reply target, and clears it: what a send takes along.
    pub fn take_replying(&self, channel: ChannelId) -> Option<ReplyTarget> {
        let target = self
            .inner
            .snapshot()
            .threads
            .replying
            .clone()
            .filter(|t| t.channel == channel)?;
        self.set_replying(None);
        Some(target)
    }

    // ---- sending ----

    /// Posts `text` in `channel` as a reply to `to`. Answers the message id once the post is in the outbox and the
    /// published timeline shows it ([`Inner::spawn_send`]). A thread reply ([`Self::send_in_thread`],
    /// [`Self::reply_in_thread`]) answers once the snapshot after this client's own read of the open thread is published:
    /// the pane shows it when its thread is the open one.
    pub fn reply(&self, channel: ChannelId, to: MessageId, text: String) -> Done<MessageId> {
        self.send(channel, Some(to), None, text, Vec::new())
    }

    /// [`Self::reply`] with the link previews this device made for the post (wire 10: a reply is a type-0 post, so it
    /// carries them as any post does).
    pub fn reply_with_previews(
        &self,
        channel: ChannelId,
        to: MessageId,
        text: String,
        previews: Vec<crate::features::preview::LinkPreview>,
    ) -> Done<MessageId> {
        self.send(channel, Some(to), None, text, previews)
    }

    /// Posts `text` in the thread of `root` as a reply to `to` (`/reply` in a thread composer).
    pub fn reply_in_thread(
        &self,
        channel: ChannelId,
        root: MessageId,
        to: MessageId,
        text: String,
    ) -> Done<MessageId> {
        self.send(channel, Some(to), Some(root), text, Vec::new())
    }

    /// Posts `text` in the thread of `root`.
    pub fn send_in_thread(
        &self,
        channel: ChannelId,
        root: MessageId,
        text: String,
    ) -> Done<MessageId> {
        self.send(channel, None, Some(root), text, Vec::new())
    }

    fn send(
        &self,
        channel: ChannelId,
        reply_to: Option<MessageId>,
        thread: Option<MessageId>,
        text: String,
        previews: Vec<crate::features::preview::LinkPreview>,
    ) -> Done<MessageId> {
        let (inner, me) = (self.inner.clone(), self.me.clone());
        // A reply in the channel's log takes its place among the texts, now ([`Inner::send_text`]).
        let turn = thread.is_none();
        let mut turn = turn.then(|| inner.engine().send_place(channel.0)).flatten();
        self.inner.spawn_send(async move {
            if let Some(turn) = &mut turn {
                turn.turn().await;
            }
            let group = group_of(&inner, channel).await?;
            let request = request_of(0, reply_to, &text, thread, previews);
            let msg = prepare(&inner, group, request).await?;
            if let Some(root) = thread {
                if let Ok(mut sends) = me.sends.lock() {
                    sends.insert(msg, (root.0, group));
                }
                // The pending reply shows in the pane now, not when the drain next publishes.
                refresh(&inner, &me, None, ReadFrom::Send).await;
            }
            inner.engine().request_drain(group);
            Ok(MessageId(msg))
        })
    }

    // ---- drafts ----

    /// The unsent text of `root`'s thread composer (empty when none).
    pub fn draft(&self, root: MessageId) -> String {
        let key = super::drafts::thread_key(root);
        self.inner.drafts().get(&key).unwrap_or_default()
    }

    /// Keeps `text` as `root`'s draft; an empty one removes it. A thread's draft never touches the channel's.
    pub fn set_draft(&self, root: MessageId, text: &str) {
        self.inner
            .drafts()
            .set(super::drafts::thread_key(root), text);
    }

    // ---- the refresh loop ----

    /// Starts this client's loop once. A published state is an occasion to look again, after a debounce of
    /// [`DEBOUNCE`]: one read of the group list says whether a tracked channel's group moved (a thread reply moves it
    /// without changing any timeline), and only a change in what [`Signature`] holds is read in full, so a publish of
    /// something else (presence, a draft) reads no timeline and no thread. A read of the open thread that lands publishes
    /// even when it changes nothing (so an older read cannot land after it), but that publish moves nothing the
    /// [`Signature`] holds, so the loop's next look reads nothing and the loop settles.
    fn start_loop(&self) {
        if self.me.watching.swap(true, Ordering::AcqRel) {
            return;
        }
        let (weak, me) = (Arc::downgrade(&self.inner), self.me.clone());
        let mut rx = self.state.clone();
        drop(self.inner.spawn(async move {
            while rx.changed().await.is_ok() {
                tokio::time::sleep(DEBOUNCE).await;
                rx.borrow_and_update();
                let Some(inner) = weak.upgrade() else { break };
                let now = signature(&inner, &me).await;
                let changed = me
                    .last
                    .lock()
                    .map_or(true, |last| last.as_ref() != Some(&now));
                if changed {
                    if let Ok(mut last) = me.last.lock() {
                        *last = Some(now);
                    }
                    // A change is counted before the snapshot of its batch is sent: an earlier page shown in the same
                    // batch is in the snapshot only after this.
                    inner.publish_settled(|_| ()).await?;
                    refresh(&inner, &me, None, ReadFrom::Loop).await;
                }
            }
            Ok(())
        }));
    }

    /// How many heavy reads (a channel timeline or a thread page) this client has made: what the loop is held to.
    pub fn reads(&self) -> usize {
        self.me.reads.load(Ordering::Acquire)
    }

    /// Tests and feature `testing`: holds the next read of the open thread from `from` to start after its core read,
    /// before it is told whether it lands, until [`ReadHold::release`]; [`ReadHold::landed`] then says whether it did,
    /// once any publish it makes is queued. Reads from other origins pass. A test lets a newer read land first.
    #[cfg(any(test, feature = "testing"))]
    pub fn hold_next_read(&self, from: ReadFrom) -> ReadHold {
        let (reached_tx, reached) = oneshot::channel();
        let (release, release_rx) = oneshot::channel();
        let (landed_tx, landed) = oneshot::channel();
        if let Ok(mut h) = self.me.next_hold.lock() {
            *h = Some((
                from,
                HeldRead {
                    reached: reached_tx,
                    release: release_rx,
                    landed: landed_tx,
                },
            ));
        }
        ReadHold {
            reached,
            release,
            landed,
        }
    }

    /// How many of this client's own thread replies the core has not stored yet.
    pub fn pending_sends(&self) -> usize {
        self.me.sends.lock().map_or(0, |s| s.len())
    }
}

/// How long the loop waits after a published state before it looks.
pub const DEBOUNCE: Duration = Duration::from_millis(250);

/// The outbox of `channel`'s text group as [`Signature`] holds it (empty when it cannot be read).
async fn outbox_look(inner: &Inner, groups: &[GroupRow], channel: ChannelId) -> Vec<(Id, bool)> {
    let held = groups
        .iter()
        .find(|g| g.kind == 0 && g.target_id == channel.0 && g.state != 4);
    let Some(group) = held.map(|g| g.group_id) else {
        return Vec::new();
    };
    let raw = try_core(inner.engine().core(), move |c| c.outbox(&group)).await;
    let rows = raw.ok().and_then(Result::ok);
    let rows = rows.and_then(|raw| decode_outbox(&raw).ok());
    let rows = rows.unwrap_or_default();
    rows.iter().map(|r| (r.msg_id, r.state == 2)).collect()
}

/// The cheap look: the group list, the snapshot and the open thread's outbox, no timeline and no thread.
async fn signature(inner: &Arc<Inner>, me: &PerClient) -> Signature {
    let snap = inner.snapshot();
    let groups = inner.engine().groups().await;
    let outbox = match snap.threads.open {
        Some(open) => outbox_look(inner, &groups, open.channel).await,
        None => Vec::new(),
    };
    let mut wanted: Vec<ChannelId> = snap.threads.tracked.iter().copied().collect();
    wanted.extend(snap.threads.open.map(|o| o.channel));
    wanted.sort();
    wanted.dedup();
    Signature {
        channels: wanted
            .into_iter()
            .map(|c| {
                let group = groups
                    .iter()
                    .find(|g| g.kind == 0 && g.target_id == c.0 && g.state != 4)
                    .map(|g| (g.next_seq, g.state, inner.stored_changes().of(&g.group_id)));
                (
                    c,
                    group,
                    snap.timelines.get(&c).map_or(0, |t| t.items.len()),
                )
            })
            .collect(),
        open: snap.threads.open,
        pending: me.sends.lock().map_or(0, |s| s.len()),
        outbox,
        released: inner.removals_released(),
        files: inner.engine().files().shown(),
    }
}

// ---- reading the core ----

/// The text group of `channel` as the engine holds it, or the reason there is none.
async fn group_of(inner: &Inner, channel: ChannelId) -> Result<[u8; 16], ClientError> {
    inner
        .engine()
        .groups()
        .await
        .into_iter()
        .find(|g| g.kind == 0 && g.target_id == channel.0 && g.state != 4)
        .map(|g| g.group_id)
        .ok_or(ClientError::UnknownChannel)
}

/// Why `channel`'s stored replies are not read now ([`readable_group_of`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unreadable {
    /// This device holds no text group for it.
    Unknown,
    /// A ready's read of the removal feeds is in flight: what is shown stays.
    Wait,
    /// Its removal feed is not read ([`Inner::stored_access`]): nothing of it is shown.
    Held,
}

/// The text group of `channel`, if its stored messages may be read and shown now ([`Inner::stored_access`]).
async fn readable_group_of(inner: &Inner, channel: ChannelId) -> Result<[u8; 16], Unreadable> {
    readable_row_of(inner, channel).await.map(|r| r.group_id)
}

/// [`readable_group_of`], answering the group's row.
async fn readable_row_of(inner: &Inner, channel: ChannelId) -> Result<GroupRow, Unreadable> {
    match inner.channel_access(channel).await {
        None => Err(Unreadable::Unknown),
        Some((row, StoredAccess::Read)) => Ok(row),
        Some((_, StoredAccess::Wait)) => Err(Unreadable::Wait),
        Some((_, StoredAccess::Held)) => Err(Unreadable::Held),
    }
}

/// Everything shown of `channel`'s stored messages is taken down: its group is held ([`Unreadable::Held`],
/// [`crate::client::take_down_stored`]).
fn take_down(inner: &Arc<Inner>, channel: ChannelId) {
    inner.publish(move |s| crate::client::take_down_stored(s, channel));
}

/// `channel`'s text group row, if this device holds one: the rows a checked publish asks about
/// ([`Inner::publish_checked`]).
async fn channel_rows(inner: &Inner, channel: ChannelId) -> Vec<GroupRow> {
    inner
        .channel_access(channel)
        .await
        .map(|(row, _)| vec![row])
        .unwrap_or_default()
}

/// [`read_thread`]'s code for a group waiting for a ready's feed read (the pane stays loading).
const REMOVALS_WAIT: &str = "E_REMOVALS_WAIT";
/// [`read_thread`]'s code for a held group (the pane shows nothing of it).
const REMOVALS_HELD: &str = "E_REMOVALS_UNREAD";

/// The thread a pane shows when its root cannot be shown (`thread.rootMissing`).
fn empty_thread(channel: ChannelId) -> ThreadData {
    ThreadData {
        channel,
        root: None,
        replies: Vec::new(),
        has_earlier: false,
        count: 0,
    }
}

/// send.ts's request: `[type, reply_to|null, body, [attachments], thread_id|null]`.
fn request_of(
    kind: u64,
    reply_to: Option<MessageId>,
    body: &str,
    thread: Option<MessageId>,
    previews: Vec<crate::features::preview::LinkPreview>,
) -> Vec<u8> {
    let id = |m: Option<MessageId>| m.map_or(Value::Null, |m| Value::Bytes(m.0.to_vec()));
    let mut request = vec![
        Value::Uint(kind),
        id(reply_to),
        Value::Text(body.to_owned()),
        Value::Array(Vec::new()),
        id(thread),
    ];
    // Wire 10: the sixth element, as `Engine::send_text` writes it (a type-0 post only).
    if kind == 0 && !previews.is_empty() {
        request.push(Value::Array(
            previews
                .into_iter()
                .map(|p| {
                    Value::Array(vec![
                        Value::Text(p.url),
                        Value::Text(p.title),
                        Value::Text(p.description),
                        p.image.map_or(Value::Null, Value::Bytes),
                    ])
                })
                .collect(),
        ));
    }
    Value::Array(request).encode()
}

/// `send_prepare` behind the trust retry ([`crate::sync::Engine::send_with_trust_retry`], controller.ts
/// `sendWithTrustRetry`): the post (or fold) goes to the group's outbox; answers its message id. A reply, a thread
/// reply, an edit and a delete right after a peer's new device joined are queued as a post is, never refused for it.
async fn prepare(
    inner: &Inner,
    group: [u8; 16],
    request: Vec<u8>,
) -> Result<[u8; 16], ClientError> {
    inner
        .engine()
        .send_with_trust_retry(group, zeroize::Zeroizing::new(request))
        .await
        .map_err(|e| match e {
            crate::sync::SyncError::Core(e) => sync_err(e.code),
            other => sync_err(other.code()),
        })
}

/// What one read of the open thread answered.
pub(crate) struct ThreadRead {
    pub root: Option<TimelineRow>,
    /// The root row's reply count (its 19th column).
    count: u32,
    /// Newest first, as the core answers.
    pub rows: Vec<TimelineRow>,
}

/// core-port.ts `threadTimeline`'s answer: `[root_row|null, [row...]]`, rows in the 21-column timeline shape (R56).
pub(crate) fn decode_thread(raw: &[u8]) -> Result<ThreadRead, DecodeError> {
    let v = value::decode(raw)?;
    let a = arr(&v, 2)?;
    let rows = a[1].as_array().ok_or(DecodeError("thread rows"))?;
    let rows = decode_timeline(&Value::Array(rows.to_vec()).encode())?;
    let (root, count) = match &a[0] {
        Value::Null => (None, 0),
        row => {
            let one = decode_timeline(&Value::Array(vec![row.clone()]).encode())?
                .into_iter()
                .next();
            (one, thread_summary(row)?.map_or(0, |s| s.count))
        }
    };
    Ok(ThreadRead { root, count, rows })
}

/// The 19th column of a timeline row: `[count, last_ts]`, or null (and absent on a core before web3.7).
fn thread_summary(row: &Value) -> Result<Option<ThreadSummary>, DecodeError> {
    let a = at_least(row, 18)?;
    match a.get(18) {
        None => Ok(None),
        Some(v) => opt(v, |s| {
            let s = arr(s, 2)?;
            Ok(ThreadSummary {
                count: u32::try_from(u53(&s[0])?).unwrap_or(u32::MAX),
                last_ts: u53(&s[1])?,
                unread: 0,
                mentions: 0,
            })
        }),
    }
}

/// The summaries of every root a channel timeline page holds.
fn decode_summaries(raw: &[u8]) -> Result<HashMap<MessageId, ThreadSummary>, DecodeError> {
    let mut out = HashMap::new();
    for row in Rows::of(raw)?.iter() {
        let a = at_least(row, 10)?;
        let (Some(id), Some(summary)) = (opt(&a[9], bin16)?, thread_summary(row)?) else {
            continue;
        };
        out.insert(MessageId(id), summary);
    }
    Ok(out)
}

/// The core's `threads`: `[[root, root_seq, count, last_ts, excerpt]]`.
fn decode_list(raw: &[u8]) -> Result<Vec<ThreadListEntry>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 5)?;
            Ok(ThreadListEntry {
                root: MessageId(bin16(&a[0])?),
                count: u32::try_from(u53(&a[2])?).unwrap_or(u32::MAX),
                last_ts: i64::try_from(u53(&a[3])?).unwrap_or(i64::MAX),
                excerpt: value::text(&a[4])?,
            })
        })
        .collect()
}

/// Publishes `list` as `channel`'s when it changed, unless the channel is no longer tracked: a read that answers after
/// [`Threads::untrack`] must not bring the list back. Nor is it published when the group changed since `seen`, its count of
/// changes from before the read: the list may have a removed message's words, and the loop reads it again for that change.
fn publish_list(
    inner: &Arc<Inner>,
    row: GroupRow,
    channel: ChannelId,
    seen: u64,
    list: Vec<ThreadListEntry>,
) {
    let snap = inner.snapshot();
    if snap.threads.tracked.contains(&channel) && snap.threads.list.get(&channel) != Some(&list) {
        let group = row.group_id;
        let changes = inner.stored_changes().clone();
        inner.publish_checked(vec![row], move |s, readable| {
            if s.threads.tracked.contains(&channel)
                && changes.of(&group) == seen
                && readable(&group)
            {
                s.threads.list.insert(channel, list);
            }
        });
    }
}

/// Reads `channel`'s thread list and publishes it when it changed.
async fn read_list(inner: &Arc<Inner>, channel: ChannelId) {
    let row = match readable_row_of(inner, channel).await {
        Ok(row) => row,
        Err(Unreadable::Held) => return take_down(inner, channel),
        Err(_) => return,
    };
    let group = row.group_id;
    let seen = inner.stored_changes().of(&group);
    let Ok(Ok(Ok(list))) = try_core(inner.engine().core(), move |c| {
        c.threads(&group).map(|raw| decode_list(&raw))
    })
    .await
    else {
        return;
    };
    publish_list(inner, row, channel, seen, list);
}

/// core-port `threadActivity`: `[[root, unread, mentions, last_read_seq]...]`, the threads with an unread reply.
fn decode_thread_activity(raw: &[u8]) -> Result<Vec<(MessageId, u32, u32, u64)>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 4)?;
            Ok((
                MessageId(bin16(&a[0])?),
                u32::try_from(u53(&a[1])?).unwrap_or(u32::MAX),
                u32::try_from(u53(&a[2])?).unwrap_or(u32::MAX),
                u53(&a[3])?,
            ))
        })
        .collect()
}

/// Reads the open thread's replies as read, unless "Mark unread" holds it: with `divider`, the marker as it stood before is
/// kept as the thread's divider (only when the thread had unread replies). Answers whether a marker moved.
async fn mark_open_read(
    inner: &Arc<Inner>,
    me: &Arc<PerClient>,
    open: OpenThread,
    divider: bool,
) -> bool {
    if me.holds(open) {
        return false;
    }
    // Replies not shown (their group held) are not read either.
    let Some((group, head)) = inner
        .channel_access(open.channel)
        .await
        .filter(|(_, access)| *access == StoredAccess::Read)
        .map(|(g, _)| (g.group_id, g.next_seq.saturating_sub(1)))
    else {
        return false;
    };
    let Ok(Ok(Ok(activity))) = try_core(inner.engine().core(), move |c| {
        c.thread_activity(&group)
            .map(|raw| decode_thread_activity(&raw))
    })
    .await
    else {
        return false;
    };
    let Some(&(_, unread, _, marker)) = activity.iter().find(|(r, ..)| *r == open.root) else {
        return false;
    };
    if unread == 0 {
        return false;
    }
    #[cfg(feature = "testing")]
    crate::client::read_faults::thread_read(
        inner.snapshot().account.device_id.map_or([0; 16], |d| d.0),
        open.root.0,
        head,
    )
    .await;
    // Asked after the head was read: the replies up to it landed while the pane still showed the thread. A pane closed
    // (or moved to another thread) meanwhile never showed them: they stay unread.
    if !me.shows(open) {
        return false;
    }
    if divider {
        let key = DividerKey {
            channel: open.channel,
            thread: Some(open.root),
        };
        inner.publish(move |s| {
            if s.threads.open == Some(open) {
                s.dividers.insert(key, marker);
            }
        });
    }
    let (root, now) = (open.root.0, crate::client::now_s());
    // Asked again under the core's lock, where the marker is written: "Mark unread" holds the thread before it writes
    // its marker, so a hold set while this read was under way keeps the thread unread, and one set after this call
    // writes its marker over this one. Asked only before the awaits above, a hold landing meanwhile was undone.
    let me = me.clone();
    let marked = try_core(inner.engine().core(), move |c| {
        if me.holds(open) || !me.shows(open) {
            return false;
        }
        c.mark_thread_read(&group, &root, head, now).is_ok()
    })
    .await
    .unwrap_or(false);
    if marked {
        inner.reread(group);
    }
    marked
}

/// Reads `open`'s thread: the newest [`THREAD_PAGE`] replies, or the page below `before`. Answers it with the changes that
/// wait in the channel's outbox: the page's own rows show theirs already, the earlier pages take them ([`with_earlier`]).
async fn read_thread(
    inner: &Inner,
    client: &PerClient,
    open: OpenThread,
    before: Option<u64>,
) -> Result<(ThreadData, Vec<AimedFold>), ClientError> {
    let row = readable_row_of(inner, open.channel)
        .await
        .map_err(|why| match why {
            Unreadable::Unknown => ClientError::UnknownChannel,
            Unreadable::Wait => ClientError::Sync(REMOVALS_WAIT.into()),
            Unreadable::Held => ClientError::Sync(REMOVALS_HELD.into()),
        })?;
    let group = row.group_id;
    // Taken before the rows are read: a file they show was not removed when the feed was last read to its end.
    let files = inner.engine().files().access(&row);
    let root = open.root.0;
    let before = before.unwrap_or(0);
    client.reads.fetch_add(1, Ordering::AcqRel);
    let (raw, outbox) = try_core(inner.engine().core(), move |c| {
        (
            c.thread_timeline(&group, &root, before, THREAD_PAGE),
            c.outbox(&group),
        )
    })
    .await
    .map_err(|e| ClientError::Sync(e.to_string()))?;
    let read = decode_thread(&raw.map_err(|e| sync_err(e.code))?).map_err(decode_err)?;
    let outbox = outbox
        .ok()
        .and_then(|raw| decode_outbox(&raw).ok())
        .unwrap_or_default();
    // Only this thread's own pending replies (the outbox row names no thread), on the newest page alone: an earlier one is
    // put in front of the rows that hold them already. And every fold: one shows on the row it aims at, if the page holds
    // it, and is never an item.
    let pending: Vec<_> = {
        let sends = client.sends.lock().map_err(|_| ClientError::Stopped)?;
        outbox
            .into_iter()
            .filter(|row| {
                row.kind != 0 || (before == 0 && sends.get(&row.msg_id) == Some(&(root, group)))
            })
            .collect()
    };
    // Settle what the core stores now (controller.ts `settleThreadSends`): its row is a reply of the page.
    let snap = inner.snapshot();
    let me = (
        snap.account.user_id.map_or([0; 16], |u| u.0),
        snap.account.device_id.map_or([0; 16], |d| d.0),
    );
    let has_earlier = read.rows.len() >= THREAD_PAGE as usize;
    let mut rows: Vec<TimelineRow> = read.rows.into_iter().rev().collect();
    // The root heads the list, so `items[0]` is the root exactly when it is held.
    let root_held = read.root.is_some();
    if let Some(r) = read.root {
        rows.insert(0, r);
    }
    crate::state::messages::withhold_files(&mut rows, files);
    let group_state = snap
        .channel(open.channel)
        .map_or(ChannelGroupState::Active, |c| c.group);
    let timeline = build_rows(
        open.channel,
        group_state,
        &rows,
        &pending,
        me.0,
        me.1,
        THREAD_PAGE,
    );
    let mut items = timeline.items;
    let root_item = if root_held && !items.is_empty() {
        Some(items.remove(0))
    } else {
        None
    };
    let data = ThreadData {
        channel: open.channel,
        root: root_item,
        replies: items,
        has_earlier,
        count: read.count,
    };
    Ok((data, pending_folds(&pending)))
}

/// [`read_thread`]'s newest page and the earlier ones that `held` has: what changed on those is seen, too.
async fn read_as_far(
    inner: &Inner,
    client: &PerClient,
    open: OpenThread,
    held: Option<&ThreadData>,
) -> Result<(ThreadData, Vec<AimedFold>), ClientError> {
    let first = |d: &ThreadData| d.replies.iter().find_map(|r| r.seq);
    let (mut all, folds) = read_thread(inner, client, open, None).await?;
    let far = held.and_then(first);
    while let (true, Some(at), Some(far)) = (all.has_earlier, first(&all), far)
        && far < at
    {
        let (mut older, _) = read_thread(inner, client, open, Some(at)).await?;
        older.replies.append(&mut all.replies);
        (all.replies, all.has_earlier) = (older.replies, older.has_earlier);
    }
    Ok((all, folds))
}

/// Reads the tracked channels' summaries and the open thread again (a block changed what the core counts).
pub(crate) async fn refresh_tracked(inner: &Arc<Inner>) {
    refresh(inner, &per_client(inner), None, ReadFrom::Other).await;
    // The refresh's publishes are queued: wait until they are in the state the caller reads next.
    let _ = inner.publish_settled(|_| {}).await;
}

/// Reads the summaries of the tracked channels (and `extra`) and the open thread, and publishes what changed.
async fn refresh(
    inner: &Arc<Inner>,
    me: &Arc<PerClient>,
    extra: Option<ChannelId>,
    from: ReadFrom,
) {
    let snap = inner.snapshot();
    if snap.account.phase != crate::state::AccountPhase::Ready {
        return;
    }
    // A reply that arrived in the open thread is read as it arrives, before the summaries are.
    if let Some(open) = snap.threads.open {
        mark_open_read(inner, me, open, false).await;
    }
    let mut channels: Vec<ChannelId> = snap.threads.tracked.iter().copied().collect();
    channels.extend(extra);
    channels.extend(snap.threads.open.map(|o| o.channel));
    channels.sort();
    channels.dedup();
    for channel in channels {
        // Held: taken down. Waiting for a ready's feed read: skipped, and read on release (the signature moves).
        let row = match readable_row_of(inner, channel).await {
            Ok(row) => row,
            Err(Unreadable::Held) => {
                take_down(inner, channel);
                continue;
            }
            Err(_) => continue,
        };
        let group = row.group_id;
        me.reads.fetch_add(1, Ordering::AcqRel);
        // The list is a GROUP BY over every reply: only a channel whose list a window shows is read, in this same trip.
        let want_list = snap.threads.listing.contains(&channel);
        let seen = inner.stored_changes().of(&group);
        let read = try_core(inner.engine().core(), move |c| {
            (
                c.timeline(&group, 0, TIMELINE_PAGE),
                c.outbox(&group),
                c.thread_activity(&group),
                want_list.then(|| c.threads(&group)),
            )
        })
        .await;
        let Ok((raw, outbox, activity, list)) = read else {
            continue;
        };
        if let Some(list) = list
            .and_then(|raw| raw.ok())
            .and_then(|raw| decode_list(&raw).ok())
        {
            publish_list(inner, row.clone(), channel, seen, list);
        }
        if let Some(outbox) = outbox.ok().and_then(|raw| decode_outbox(&raw).ok()) {
            me.settle(group, &outbox.iter().map(|r| r.msg_id).collect());
        }
        let Some(mut fresh) = raw.ok().and_then(|raw| decode_summaries(&raw).ok()) else {
            continue;
        };
        // A root the core does not list as unread has nothing unread.
        let activity = activity
            .ok()
            .and_then(|raw| decode_thread_activity(&raw).ok())
            .unwrap_or_default();
        for (root, unread, mentions, _) in activity {
            if let Some(summary) = fresh.get_mut(&root) {
                summary.unread = unread;
                summary.mentions = mentions;
            }
        }
        // A pending thread reply is not a row of the channel. The timeline build leaves out the ones it knows of
        // (`build_timeline`); one it drew before this client knew the reply for its own is taken out here.
        if snap.timelines.get(&channel).is_some_and(|t| {
            t.items
                .iter()
                .any(|i| i.msg_id.is_some_and(|m| me.has_send(&m.0)))
        }) {
            inner.publish(move |s| {
                if let Some(t) = s.timelines.get_mut(&channel) {
                    t.items
                        .retain(|i| !i.msg_id.is_some_and(|m| is_thread_send(&m.0)));
                }
            });
        }
        if snap.threads.summaries.get(&channel) != Some(&fresh) {
            inner.publish_checked(vec![row], move |s, readable| {
                if readable(&group) {
                    s.threads.summaries.insert(channel, fresh);
                }
            });
        }
    }
    if let Some(open) = snap.threads.open
        && let Some(order) = me.start_read(from)
    {
        let files = inner.engine().files().shown();
        let shown = me.clone();
        let held = snap.threads.threads.get(&open.root);
        let read = read_as_far(inner, me, open, held).await;
        if readable_group_of(inner, open.channel).await == Err(Unreadable::Held) {
            // Held (checked again after the read): the pane shows nothing of it.
            take_down(inner, open.channel);
            me.end_read(order, open, None::<fn()>).await;
            return;
        }
        let rows = channel_rows(inner, open.channel).await;
        let group = rows.first().map(|r| r.group_id);
        // Only if no newer read of the thread has landed: it lands even when it changes nothing, so an older one still
        // under way does not land after it. What it changes is weighed against the live state, not `snap`.
        me.end_read(
            order,
            open,
            read.ok().map(|(newest, folds)| {
                || {
                    inner.publish_checked(rows, move |s, readable| {
                        if s.threads.open != Some(open) || !group.is_some_and(|g| readable(&g)) {
                            return;
                        }
                        let same = shown.files_shown.lock().map_or(true, |mut seen| {
                            seen.replace(files).is_none_or(|before| before == files)
                        });
                        let current = s.threads.threads.get(&open.root).filter(|_| same);
                        let merged = with_earlier(newest, current, &folds);
                        if s.threads.threads.get(&open.root) != Some(&merged) {
                            s.threads.threads.insert(open.root, merged);
                        }
                    });
                }
            }),
        )
        .await;
    }
}

/// The aside shows `open` ([`Threads::open`]). A thread it showed before, if another, is forgotten: what was read of it,
/// and its root card's poll checks, so a later open reads the poll again as the web's remounted card does (the log's
/// checks of the post stay).
fn show(s: &mut AppState, open: OpenThread) {
    if let Some(old) = s.threads.open
        && old.root != open.root
    {
        s.threads.threads.remove(&old.root);
        s.bot.forget_root_checks(old.root);
        s.dividers.remove(&DividerKey {
            channel: old.channel,
            thread: Some(old.root),
        });
    }
    s.threads.open = Some(open);
    s.threads.last_open = Some(open);
    s.threads.tracked.insert(open.channel);
}

/// The aside closes ([`Threads::close`]): what it read of its thread, and its root card's poll checks, are forgotten.
fn hide(s: &mut AppState) {
    if let Some(open) = s.threads.open.take() {
        s.threads.threads.remove(&open.root);
        s.bot.forget_root_checks(open.root);
        s.dividers.remove(&DividerKey {
            channel: open.channel,
            thread: Some(open.root),
        });
    }
}

/// `newest` (the page just read) with the earlier pages `current` already holds in front of it, which show the changes that
/// wait now (`folds`), not those of the read that brought them.
fn with_earlier(
    mut newest: ThreadData,
    current: Option<&ThreadData>,
    folds: &[AimedFold],
) -> ThreadData {
    let Some(current) = current else {
        return newest;
    };
    let first = newest.replies.iter().find_map(|r| r.seq);
    let mut front: Vec<TimelineItem> = current
        .replies
        .iter()
        .filter(|r| matches!((r.seq, first), (Some(a), Some(b)) if a < b))
        .cloned()
        .collect();
    if !front.is_empty() {
        aim_folds(&mut front, folds);
        front.append(&mut newest.replies);
        newest.replies = front;
        newest.has_earlier = current.has_earlier;
    }
    newest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::frames::Value;

    fn row(seq: u64, msg: u8, thread: Option<(u64, u64)>) -> Value {
        let mut cols = vec![
            Value::Uint(seq),
            Value::Uint(1),
            Value::Uint(100 + seq),
            Value::Uint(0),
            Value::Text(String::new()),
            Value::Bytes(vec![7; 16]),
            Value::Bytes(vec![8; 16]),
            Value::Uint(0),
            Value::Null,
            Value::Bytes(vec![msg; 16]),
            Value::Uint(0),
            Value::Text(format!("body {seq}")),
            Value::Uint(0),
            Value::Null,
            Value::Array(Vec::new()),
            Value::Uint(0),
            Value::Array(Vec::new()),
            Value::Uint(0),
        ];
        cols.push(thread.map_or(Value::Null, |(c, t)| {
            Value::Array(vec![Value::Uint(c), Value::Uint(t)])
        }));
        Value::Array(cols)
    }

    /// Task 6 review I2: a refresh that took its snapshot while thread A was open starts its read of A after B opened and
    /// B's own read started. It must not land: it would make B's read older than the last one shown, refuse it, and
    /// leave B's pane empty (`show` dropped A's page) until the group next moves.
    #[tokio::test]
    async fn a_read_of_a_thread_no_longer_shown_never_lands() {
        let channel = ChannelId([1; 16]);
        let a = OpenThread {
            channel,
            root: MessageId([0xa; 16]),
        };
        let b = OpenThread {
            channel,
            root: MessageId([0xb; 16]),
        };
        let me = PerClient::default();
        me.set_shown(Some(a));
        me.set_shown(Some(b));
        let of_b = me.start_read(ReadFrom::Open).expect("started");
        let of_a = me.start_read(ReadFrom::Send).expect("started");
        assert!(
            !me.end_read(of_a, a, Some(|| {})).await,
            "a read of a thread no longer shown does not land"
        );
        assert!(
            me.end_read(of_b, b, Some(|| {})).await,
            "the shown thread's own read still lands"
        );
        let later = me.start_read(ReadFrom::Loop).expect("started");
        assert!(
            me.end_read(later, b, Some(|| {})).await,
            "and so does a later one"
        );
    }

    /// The web's `PollCard` state goes with the card: closing the pane, or showing another thread in it, drops the shown
    /// root card's poll checks (reopening reads the poll again), and never the log's checks of the same post.
    #[test]
    fn leaving_a_thread_drops_its_root_cards_poll_checks() {
        use crate::state::bot::PollCheck;
        let channel = ChannelId([1; 16]);
        let (a, b) = (MessageId([0xa; 16]), MessageId([0xb; 16]));
        let mut s = AppState::default();
        show(&mut s, OpenThread { channel, root: a });
        s.bot.root_poll_checks.insert(a, PollCheck::GaveUp(channel));
        s.bot.poll_checks.insert(a, PollCheck::GaveUp(channel));
        show(&mut s, OpenThread { channel, root: a });
        assert_eq!(
            s.bot.root_poll_checks.get(&a),
            Some(&PollCheck::GaveUp(channel)),
            "the same thread again keeps its card"
        );
        show(&mut s, OpenThread { channel, root: b });
        assert_eq!(s.bot.root_poll_checks.get(&a), None, "another thread");
        s.bot.root_poll_checks.insert(b, PollCheck::Pending);
        hide(&mut s);
        assert_eq!(s.bot.root_poll_checks.get(&b), None, "closed");
        assert_eq!(s.bot.poll_checks.get(&a), Some(&PollCheck::GaveUp(channel)));
        assert_eq!(s.threads.last_open, Some(OpenThread { channel, root: b }));
    }

    #[test]
    fn summaries_come_from_the_nineteenth_column() {
        let raw = Value::Array(vec![row(1, 1, Some((3, 900))), row(2, 2, None)]).encode();
        let got = decode_summaries(&raw).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[&MessageId([1; 16])],
            ThreadSummary {
                count: 3,
                last_ts: 900,
                unread: 0,
                mentions: 0
            }
        );
    }

    #[test]
    fn a_thread_answer_has_its_root_and_the_roots_count() {
        let raw = Value::Array(vec![
            row(1, 1, Some((2, 50))),
            Value::Array(vec![row(3, 3, None), row(2, 2, None)]),
        ])
        .encode();
        let read = decode_thread(&raw).unwrap();
        assert_eq!(read.root.unwrap().seq, 1);
        assert_eq!(read.count, 2);
        assert_eq!(read.rows.iter().map(|r| r.seq).collect::<Vec<_>>(), [3, 2]);
        // A thread whose root is not held answers null.
        let raw = Value::Array(vec![Value::Null, Value::Array(Vec::new())]).encode();
        let read = decode_thread(&raw).unwrap();
        assert!(read.root.is_none() && read.rows.is_empty());
    }

    #[test]
    fn a_core_before_web3_7_has_no_summary() {
        let mut r = row(1, 1, None);
        let Value::Array(cols) = &mut r else { panic!() };
        cols.pop();
        assert_eq!(thread_summary(&r).unwrap(), None);
    }

    #[test]
    fn the_send_request_carries_the_reply_and_the_thread() {
        let r = value::decode(&request_of(
            0,
            Some(MessageId([1; 16])),
            "hi",
            Some(MessageId([2; 16])),
            Vec::new(),
        ))
        .unwrap();
        let a = arr(&r, 5).unwrap();
        assert_eq!(a[0], Value::Uint(0));
        assert_eq!(a[1], Value::Bytes(vec![1; 16]));
        assert_eq!(a[2], Value::Text("hi".into()));
        assert_eq!(a[4], Value::Bytes(vec![2; 16]));
        let plain = value::decode(&request_of(0, None, "x", None, Vec::new())).unwrap();
        let a = arr(&plain, 5).unwrap();
        assert_eq!((&a[1], &a[4]), (&Value::Null, &Value::Null));
    }

    #[test]
    fn a_reply_carries_its_previews_as_the_sixth_element() {
        use crate::features::preview::LinkPreview;
        let p = LinkPreview {
            url: "https://a.example.com/".into(),
            title: "t".into(),
            description: "d".into(),
            image: None,
        };
        let r = value::decode(&request_of(
            0,
            Some(MessageId([1; 16])),
            "hi",
            None,
            vec![p],
        ))
        .unwrap();
        let a = arr(&r, 6).unwrap();
        assert!(matches!(&a[5], Value::Array(v) if v.len() == 1));
    }

    /// Two clients in one process: one's settling never drops the other's pending sends.
    #[test]
    fn a_clients_thread_sends_are_its_own() {
        let (a, b) = (PerClient::default(), PerClient::default());
        let msg = [0xaa; 16];
        a.sends.lock().unwrap().insert(msg, ([1; 16], [9; 16]));
        b.sends
            .lock()
            .unwrap()
            .insert([0xbb; 16], ([1; 16], [9; 16]));
        assert!(a.has_send(&msg) && !b.has_send(&msg));
        // b's outbox read (the same group id, say) holds neither: it settles its own and leaves a's alone.
        b.settle([9; 16], &HashSet::new());
        assert!(a.has_send(&msg), "a's pending send stays");
        assert!(!b.has_send(&[0xbb; 16]), "b's stored send is forgotten");
        a.settle([9; 16], &HashSet::new());
        assert!(!a.has_send(&msg), "the core stored a's");
    }

    fn reply(seq: u64) -> TimelineItem {
        let rows =
            decode_timeline(&Value::Array(vec![row(seq, seq as u8, None)]).encode()).unwrap();
        build_rows(
            ChannelId([1; 16]),
            ChannelGroupState::Active,
            &rows,
            &[],
            [0; 16],
            [0; 16],
            THREAD_PAGE,
        )
        .items
        .remove(0)
    }

    fn data(seqs: &[u64], has_earlier: bool) -> ThreadData {
        ThreadData {
            channel: ChannelId([1; 16]),
            root: None,
            replies: seqs.iter().map(|s| reply(*s)).collect(),
            has_earlier,
            count: seqs.len() as u32,
        }
    }

    /// Paging: the newest page read again keeps the earlier pages the person loaded in front of it.
    #[test]
    fn a_reread_keeps_the_earlier_pages_in_front_of_the_newest() {
        let mut loaded = data(&[1, 2, 3, 4], false);
        // A change that waits for a reply of an earlier page shows on it; one that no longer waits is gone.
        let edit = |n| crate::state::PendingAction {
            msg_id: MessageId([n; 16]),
            kind: 1,
            failed: false,
            reason: String::new(),
        };
        loaded.replies[0].actions = vec![edit(90)];
        let folds = [(MessageId([2; 16]), edit(91))];
        let merged = with_earlier(data(&[3, 4, 5], true), Some(&loaded), &folds);
        assert!(merged.replies[0].actions.is_empty());
        assert_eq!(merged.replies[1].actions, [edit(91)]);
        let seqs: Vec<_> = merged.replies.iter().filter_map(|r| r.seq).collect();
        assert_eq!(seqs, [1, 2, 3, 4, 5]);
        assert!(!merged.has_earlier, "the loaded pages reached the start");
        // Nothing earlier is held: the page stands as read.
        let fresh = with_earlier(data(&[3, 4], true), Some(&data(&[3], true)), &[]);
        assert_eq!(fresh.replies.len(), 2);
        assert!(fresh.has_earlier);
        assert_eq!(with_earlier(data(&[9], false), None, &[]).replies.len(), 1);
    }

    /// Fix round 5 (the privacy rule app-wide): a community group whose removal feed is held shows nothing in its
    /// thread pane or thread list, and what was shown is taken down; once the feed is read, both show its messages.
    #[tokio::test]
    async fn a_held_groups_threads_show_nothing_until_its_feed_is_read() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, clear_removals, hold_removals, offline_inner,
            seeded_community_store, seeded_state,
        };
        let (store, root) = seeded_community_store();
        let channel = ChannelId(SEED_CHANNEL);
        let open = OpenThread {
            channel,
            root: MessageId(root),
        };
        let mut shown = seeded_state();
        shown.threads.tracked.insert(channel);
        shown.threads.open = Some(open);
        // What the pane and the list showed before the hold.
        shown.threads.list.insert(
            channel,
            vec![ThreadListEntry {
                root: MessageId(root),
                count: 1,
                last_ts: 0,
                excerpt: "the root message".into(),
            }],
        );
        let (inner, mut published, _dir) = offline_inner(store, shown.clone());
        let me = per_client(&inner);
        hold_removals(&inner, SEED_GROUP);
        assert_eq!(
            readable_group_of(&inner, channel).await,
            Err(Unreadable::Held)
        );
        assert!(
            read_thread(&inner, &me, open, None).await.is_err(),
            "the pane reads nothing"
        );
        read_list(&inner, channel).await;
        let mut state = shown.clone();
        published.apply(&mut state);
        assert!(
            !state.threads.list.contains_key(&channel),
            "the list is taken down"
        );
        assert_eq!(
            state.threads.threads.get(&MessageId(root)),
            Some(&empty_thread(channel)),
            "the pane shows nothing of it"
        );

        clear_removals(&inner, SEED_GROUP);
        let (read, _) = read_thread(&inner, &me, open, None)
            .await
            .expect("read once the feed is in");
        assert_eq!(read.replies.len(), 1, "{read:?}");
        assert_eq!(read.replies[0].body, "a reply in the thread");
        let mut listed = shown.clone();
        listed.threads.list.clear();
        let (inner, mut published, _dir) =
            offline_inner(seeded_community_store().0, listed.clone());
        read_list(&inner, channel).await;
        published.apply(&mut listed);
        assert_eq!(
            listed.threads.list.get(&channel).map(Vec::len),
            Some(1),
            "the list shows once the feed is in"
        );
    }

    /// Moderation Task 5 fix round 1, I2: an edit, a delete or a reaction aimed at a reply shows on it in the pane as it
    /// does in the log, while it waits and once it was refused, and so does this device's own reply. The loop reads the
    /// thread again for each step: a refusal moves no sequence.
    #[tokio::test]
    async fn a_replys_waiting_and_refused_changes_show_in_the_pane() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner, seeded_community_store, seeded_state,
        };
        use crate::state::{PendingAction, TimelineItemState};
        let (store, root) = seeded_community_store();
        let (channel, root) = (ChannelId(SEED_CHANNEL), MessageId(root));
        let open = OpenThread { channel, root };
        let mut state = seeded_state();
        // This device is the one the store's messages were sent from.
        let raw = dilla_core::client::ClientCore::open(store.clone())
            .and_then(|c| c.timeline(&SEED_GROUP, 0, 1))
            .unwrap();
        let sent = &crate::state::messages::decode_timeline(&raw).unwrap()[0];
        state.account.device_id = Some(crate::state::DeviceId(sent.sender_device));
        state.threads.tracked.insert(channel);
        state.threads.open = Some(open);
        let (inner, mut published, _dir) = offline_inner(store, state.clone());
        let me = per_client(&inner);
        me.set_shown(Some(open));
        let mut replies = async |moved_from: Option<Signature>| {
            let now = signature(&inner, &me).await;
            assert_ne!(Some(&now), moved_from.as_ref(), "the loop reads again");
            refresh(&inner, &me, None, ReadFrom::Loop).await;
            published.apply(&mut state);
            (state.threads.threads[&root].replies.clone(), now)
        };
        let core = inner.engine().core();
        let queue = async |kind, to, thread, text: &str| {
            let request = request_of(kind, to, text, thread, Vec::new());
            let raw = try_core(core, move |c| c.send_prepare(&SEED_GROUP, &request, 1)).await;
            let raw = Value::decode(&raw.unwrap().unwrap()).unwrap();
            crate::sync::value::bin16(&raw.as_array().unwrap()[0]).unwrap()
        };
        let (first, mut seen) = replies(None).await;
        assert_eq!(first.len(), 1);
        assert!(first[0].actions.is_empty());
        for (kind, text) in [(1, "another wording"), (2, ""), (3, "👍")] {
            let fold = queue(kind, first[0].msg_id, None, text).await;
            let shown = |failed: bool| PendingAction {
                msg_id: MessageId(fold),
                kind: kind as u8,
                failed,
                reason: if failed { "E_FORBIDDEN" } else { "" }.to_owned(),
            };
            let (waiting, now) = replies(Some(seen)).await;
            assert_eq!(waiting[0].actions, [shown(false)], "kind {kind}");
            assert_eq!(waiting[0].body, first[0].body, "the stored text stays");
            let failed = try_core(core, move |c| c.send_fail(&fold, "E_FORBIDDEN")).await;
            failed.unwrap().unwrap();
            let (refused, now) = replies(Some(now)).await;
            assert_eq!(refused[0].actions, [shown(true)], "kind {kind}");
            let discarded = try_core(core, move |c| c.send_discard(&fold)).await;
            discarded.unwrap().unwrap();
            let (after, now) = replies(Some(now)).await;
            assert_eq!(after, first, "discarded: as it was");
            seen = now;
        }
        // A reply of this device, from the outbox: the row says which thread only through `sends`.
        let reply = queue(0, None, Some(root), "a second reply").await;
        me.sends.lock().unwrap().insert(reply, (root.0, SEED_GROUP));
        let (waiting, now) = replies(Some(seen)).await;
        assert_eq!(waiting.len(), 2);
        assert_eq!(waiting[1].state, TimelineItemState::Pending);
        let failed = try_core(core, move |c| c.send_fail(&reply, "E_FORBIDDEN")).await;
        failed.unwrap().unwrap();
        let (refused, now) = replies(Some(now)).await;
        assert_eq!(refused[1].state, TimelineItemState::Failed);
        assert_eq!(refused[1].reason, "E_FORBIDDEN");
        let discarded = try_core(core, move |c| c.send_discard(&reply)).await;
        discarded.unwrap().unwrap();
        let (_, seen) = replies(Some(now)).await;

        // One that is confirmed is the same row, once: the outbox's copy makes way for the stored one.
        let reply = queue(0, None, Some(root), "a third reply").await;
        me.sends.lock().unwrap().insert(reply, (root.0, SEED_GROUP));
        let (waiting, now) = replies(Some(seen)).await;
        assert_eq!(waiting.len(), 2);
        assert_eq!(waiting[1].state, TimelineItemState::Pending);
        let answer = Value::Array(vec![
            Value::Uint(3),
            Value::Bytes(vec![3; 32]),
            Value::Uint(1_800_000_003),
        ]);
        let confirmed = try_core(core, move |c| {
            c.send_encrypt(&reply)?;
            c.send_confirm(&reply, &answer.encode())
        });
        confirmed.await.unwrap().unwrap();
        let (stored, _) = replies(Some(now)).await;
        assert_eq!(stored.len(), 2, "one row");
        assert_eq!(stored[1].msg_id, Some(MessageId(reply)));
        assert_eq!(stored[1].state, TimelineItemState::Ok);
        assert_eq!(stored[1].key, waiting[1].key);
    }

    /// Moderation Task 5 fix round 2, R1: this device's unsent reply is on the newest page only. An earlier page, read by
    /// the button or by "Jump to first unread", brings stored replies alone, and what waits on one of them.
    #[tokio::test]
    async fn an_earlier_page_does_not_bring_the_unsent_reply_again() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner, seeded_community_store, seeded_state,
            send_own, state_of,
        };
        use crate::state::TimelineItemState;
        let (store, root) = seeded_community_store();
        let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
        let second = send_own(&mut core, SEED_GROUP, 3, "a second reply", Some(root));
        let mut queue = |kind, to, thread, text: &str| {
            let request = request_of(kind, to, text, thread, Vec::new());
            let raw = core.send_prepare(&SEED_GROUP, &request, 1).unwrap();
            let raw = Value::decode(&raw).unwrap();
            crate::sync::value::bin16(&raw.as_array().unwrap()[0]).unwrap()
        };
        let (channel, root) = (ChannelId(SEED_CHANNEL), MessageId(root));
        let unsent = queue(0, None, Some(root), "refused");
        let open = OpenThread { channel, root };
        let mut state = seeded_state();
        state.threads.open = Some(open);
        let (inner, _published, _dir) = offline_inner(store.clone(), state.clone());
        let sends = |inner: &Arc<Inner>| {
            let me = per_client(inner);
            me.sends
                .lock()
                .unwrap()
                .insert(unsent, (root.0, SEED_GROUP));
            me
        };
        let (mut newest, _) = read_thread(&inner, &sends(&inner), open, None)
            .await
            .unwrap();
        let first = newest.replies.remove(0);
        let ids = |d: &ThreadData| d.replies.iter().map(|r| r.msg_id).collect::<Vec<_>>();
        let (second, unsent_id) = (Some(MessageId(second)), Some(MessageId(unsent)));
        assert_eq!(ids(&newest), [second, unsent_id]);
        // The pane as a long thread leaves it: the first reply is on an earlier page, and an edit of it waits.
        newest.has_earlier = true;
        state.threads.threads.insert(root, newest);
        queue(1, first.msg_id, None, "another wording");
        core.send_fail(&unsent, "E_FORBIDDEN").unwrap();
        let (inner, mut published, _dir) = offline_inner(store, state.clone());
        let threads = Threads {
            inner: inner.clone(),
            state: state_of(&inner),
            me: sends(&inner),
        };
        threads.load_earlier().await.unwrap().unwrap();
        published.apply(&mut state);
        let shown = &state.threads.threads[&root];
        assert_eq!(ids(shown), [first.msg_id, second, unsent_id]);
        assert_eq!(shown.replies[0].actions.len(), 1, "the edit that waits");
        assert_eq!(shown.replies[0].state, TimelineItemState::Ok);
    }

    /// An open thread shows a file only once its feed allows it. What was read of the earlier pages before that changed goes,
    /// also when it comes late.
    #[tokio::test]
    async fn a_thread_shows_no_file_that_is_withheld() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner_on, open_removals, request_with_file,
            seeded_community_store, seeded_state, send_own_request, state_of,
        };
        use crate::state::messages::FileState;
        let (store, root) = seeded_community_store();
        let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
        let request = request_with_file("a picture", Some(root));
        send_own_request(&mut core, SEED_GROUP, 3, &request);
        let (channel, root) = (ChannelId(SEED_CHANNEL), MessageId(root));
        let mut state = seeded_state();
        state.threads.tracked.insert(channel);
        state.threads.open = Some(OpenThread { channel, root });
        let (state_tx, state_rx) = watch::channel(Arc::new(state.clone()));
        let (inner, mut published, _dir) = offline_inner_on(store, state_rx);
        open_removals(&inner);
        let me = per_client(&inner);
        me.set_shown(state.threads.open);
        let threads = Threads {
            inner: inner.clone(),
            state: state_of(&inner),
            me: me.clone(),
        };
        let gate = inner.engine().files();
        let file = |s: &AppState| {
            let replies = &s.threads.threads[&root].replies;
            let shown = &replies.last().unwrap().attachments[0];
            (replies.len(), shown.state, shown.name.clone())
        };
        refresh(&inner, &me, None, ReadFrom::Loop).await;
        published.apply(&mut state);
        assert_eq!(file(&state), (2, FileState::Waiting, String::new()));

        // The pane as a long thread leaves it: the first reply is on an earlier page.
        let first = |s: &mut AppState| {
            let shown = s.threads.threads.get_mut(&root).unwrap();
            shown.has_earlier = true;
            shown.replies.remove(0)
        };
        first(&mut state);
        state_tx.send_replace(Arc::new(state.clone()));
        threads.load_earlier().await.unwrap().unwrap();
        // The gate moves, and the loop's read lands before that page does.
        gate.host(false);
        *me.files_shown.lock().unwrap() = Some(gate.shown());
        published.apply(&mut state);
        assert_eq!(state.threads.threads[&root].replies.len(), 1, "dropped");
        threads.load_earlier().await.unwrap().unwrap();
        published.apply(&mut state);
        assert_eq!(state.threads.threads[&root].replies.len(), 2);

        // An earlier page that is shown goes with the next change.
        let mut old = first(&mut state);
        old.seq = Some(1);
        let shown = state.threads.threads.get_mut(&root).unwrap();
        shown.replies.insert(0, old);
        state_tx.send_replace(Arc::new(state.clone()));
        refresh(&inner, &me, None, ReadFrom::Loop).await;
        published.apply(&mut state);
        assert_eq!(file(&state), (3, FileState::Present, "a.png".into()));
        gate.host(true);
        refresh(&inner, &me, None, ReadFrom::Loop).await;
        published.apply(&mut state);
        assert_eq!(file(&state), (2, FileState::Waiting, String::new()));
    }

    /// Task 1c: a thread opened while a ready's feed read is in flight stays loading (nothing is published for it), and
    /// the gate's release moves the loop's signature, whose refresh fills the pane with no user action.
    #[tokio::test]
    async fn a_thread_opened_while_waiting_fills_on_release() {
        use crate::client::tests::{
            SEED_CHANNEL, offline_inner_closed, open_removals, seeded_community_store,
            seeded_state, state_of,
        };
        let (store, root) = seeded_community_store();
        let channel = ChannelId(SEED_CHANNEL);
        let open = OpenThread {
            channel,
            root: MessageId(root),
        };
        let mut shown = seeded_state();
        shown.threads.tracked.insert(channel);
        shown.threads.open = Some(open);
        // No ready's feed read has ended yet: the community group waits.
        let (inner, mut published, _dir) = offline_inner_closed(store, shown.clone());
        let me = per_client(&inner);
        let threads = Threads {
            inner: inner.clone(),
            state: state_of(&inner),
            me: me.clone(),
        };
        threads
            .open(channel, MessageId(root))
            .await
            .unwrap()
            .unwrap_err();
        let mut state = shown.clone();
        published.apply(&mut state);
        assert_eq!(state.threads.open, Some(open));
        assert!(
            !state.threads.threads.contains_key(&MessageId(root)),
            "loading, not the empty thread"
        );
        let before = signature(&inner, &me).await;
        open_removals(&inner);
        assert_ne!(
            signature(&inner, &me).await,
            before,
            "the release moves the signature"
        );
        // What the loop runs on a moved signature.
        refresh(&inner, &me, None, ReadFrom::Loop).await;
        published.apply(&mut state);
        let filled = state.threads.threads.get(&MessageId(root)).expect("filled");
        assert_eq!(filled.replies.len(), 1);
        assert_eq!(filled.replies[0].body, "a reply in the thread");
        assert!(
            state.threads.summaries.contains_key(&channel),
            "the summaries too"
        );
    }

    /// An earlier page is shown and a message on it removed in one go: the loop hears of the change while the snapshot it reads
    /// from does not have that page yet. It reads that page again all the same.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_earlier_page_shown_with_a_change_is_read_again() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner_on, open_removals, seeded_community_store,
            seeded_state, send_own,
        };
        let (store, root) = seeded_community_store();
        {
            let mut core = dilla_core::client::ClientCore::open(store.clone()).unwrap();
            for seq in 3..=u64::from(THREAD_PAGE) + 4 {
                send_own(&mut core, SEED_GROUP, seq, "as stored", Some(root));
            }
        }
        let (channel, root) = (ChannelId(SEED_CHANNEL), MessageId(root));
        let open = OpenThread { channel, root };
        let mut state = seeded_state();
        state.threads.open = Some(open);
        state.threads.tracked.insert(channel);
        let (tx, rx) = watch::channel(Arc::new(state.clone()));
        let (inner, mut published, _dir) = offline_inner_on(store, rx.clone());
        open_removals(&inner);
        let me = per_client(&inner);
        me.set_shown(Some(open));
        let (newest, _) = read_thread(&inner, &me, open, None).await.unwrap();
        let first = newest.replies[0].seq.unwrap();
        let (mut older, _) = read_thread(&inner, &me, open, Some(first)).await.unwrap();
        assert!(newest.has_earlier && !older.replies.is_empty());
        state.threads.threads.insert(root, newest.clone());
        tx.send_replace(Arc::new(state.clone()));
        *me.last.lock().unwrap() = Some(signature(&inner, &me).await);
        let threads = Threads {
            inner: inner.clone(),
            state: rx,
            me: me.clone(),
        };
        threads.start_loop();
        for reply in &mut older.replies {
            reply.body = "removed since".into();
        }
        older.replies.extend(newest.replies);
        state.threads.threads.insert(root, older);
        // The change is counted before the snapshot is sent, and an earlier snapshot wakes the loop.
        let change = crate::features::stored::Change::Group(SEED_GROUP);
        crate::features::stored::changed(&inner, &state, change);
        tokio::time::sleep(Duration::from_millis(20)).await;
        tx.send_modify(|_| ());
        tokio::time::sleep(DEBOUNCE * 2).await;
        let gone = |s: &AppState| {
            let shown = &s.threads.threads[&root].replies;
            shown.iter().all(|r| r.body != "removed since")
        };
        let lag = Duration::from_millis(20);
        assert!(
            published.publish(&mut state, &tx, lag, gone).await,
            "the earlier page keeps what it had"
        );
        let all = state.threads.threads[&root].replies.len();
        assert_eq!(all, THREAD_PAGE as usize + 3);
    }

    /// A channel's list that was read before a removal does not go over what is read after it: it still has the words of a
    /// removed root. Both who read it, the Threads button and a refresh, leave it to the loop's next read.
    #[tokio::test]
    async fn a_list_read_before_a_change_is_not_shown() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner, open_removals, seeded_community_store,
            seeded_state,
        };
        let channel = ChannelId(SEED_CHANNEL);
        for by_refresh in [false, true] {
            for change in [false, true] {
                let mut state = seeded_state();
                state.threads.tracked.insert(channel);
                state.threads.listing.insert(channel);
                let (inner, mut published, _dir) =
                    offline_inner(seeded_community_store().0, state.clone());
                open_removals(&inner);
                if by_refresh {
                    refresh(&inner, &per_client(&inner), None, ReadFrom::Other).await;
                } else {
                    read_list(&inner, channel).await;
                }
                if change {
                    let change = crate::features::stored::Change::Group(SEED_GROUP);
                    crate::features::stored::changed(&inner, &state, change);
                }
                published.apply(&mut state);
                assert_eq!(
                    state.threads.list.contains_key(&channel),
                    !change,
                    "by a refresh: {by_refresh}"
                );
            }
        }
    }
}
