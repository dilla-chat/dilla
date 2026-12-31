//! The feed of files that moderators removed (protocol/10 § Removing files of a message), beside the feed of removed
//! messages ([`super::removals`], whose reader it shares).
//!
//! It never holds up a message: each group's feed is read on a lane of its own, and what waits for it are the files.
//! [`FileGate`] says for each group whether they may be shown and opened. The entries themselves are the core's, which
//! refuses a removed file whatever this gate says.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;
use tokio::task::AbortHandle;

use super::removals::{self, Feed};
use super::{Engine, Gid, GroupRow, St, SyncError};

/// What may be done with a group's files now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAccess {
    /// Shown and opened, but for those that an entry removes.
    Open,
    /// The feed is being read again: what is shown stays, and no other file is loaded.
    Rereading,
    /// Withheld until the feed is read: no fault, and nothing to say but that they are loading.
    Waiting,
    /// Withheld, as files that could not be checked: the feed cannot be read, or does not hold together.
    Unchecked,
}

impl FileAccess {
    /// Whether the files are not even shown.
    pub fn withheld(self) -> bool {
        matches!(self, Self::Waiting | Self::Unchecked)
    }
}

/// Why a read that did not reach the feed's end withholds the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unread {
    /// It waits for a signer's list, or for the group.
    Waits,
    Fault,
}

/// One group's feed. The times are ticks of [`Gates::clock`], and 0 is never.
#[derive(Debug, Default)]
struct FeedState {
    /// The group last became active: what was read before does not count.
    activated: u64,
    /// The start of the last read that reached the end.
    read: u64,
    /// Something this device has not read is known to be there.
    wanted: u64,
    unread: Option<Unread>,
}

/// No `Debug`: it holds group ids.
#[derive(Default)]
struct Gates {
    /// Whether the instance has the feed, `None` until it said so.
    host: Option<bool>,
    clock: u64,
    /// The last ready.
    ready: u64,
    feeds: HashMap<Gid, FeedState>,
}

impl Gates {
    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn access(&self, group: &Gid) -> FileAccess {
        match self.host {
            Some(false) => return FileAccess::Open,
            None => return FileAccess::Waiting,
            Some(true) => {}
        }
        let Some(feed) = self.feeds.get(group) else {
            return FileAccess::Waiting;
        };
        match feed.unread {
            Some(Unread::Fault) => FileAccess::Unchecked,
            Some(Unread::Waits) => FileAccess::Waiting,
            None if feed.read <= feed.activated => FileAccess::Waiting,
            None if feed.read <= self.ready.max(feed.wanted) => FileAccess::Rereading,
            None => FileAccess::Open,
        }
    }
}

struct Shared {
    gates: Mutex<Gates>,
    /// Moves with every change of the gate, for the opens that wait for it.
    changed: watch::Sender<u64>,
    /// Moves when what is shown of files may have changed.
    shown: std::sync::atomic::AtomicU64,
}

/// Whether the files of each community text group may be shown and opened. In memory only: what an earlier run knew is
/// not enough.
#[derive(Clone)]
pub struct FileGate(Arc<Shared>);

impl Default for FileGate {
    fn default() -> Self {
        Self(Arc::new(Shared {
            gates: Mutex::default(),
            changed: watch::channel(0).0,
            shown: std::sync::atomic::AtomicU64::new(0),
        }))
    }
}

/// Counts only: a group id is nothing for a log.
impl std::fmt::Debug for FileGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let gates = self.lock();
        f.debug_struct("FileGate")
            .field("host", &gates.host)
            .field("feeds", &gates.feeds.len())
            .finish_non_exhaustive()
    }
}

impl FileGate {
    fn lock(&self) -> std::sync::MutexGuard<'_, Gates> {
        self.0
            .gates
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn change<T>(&self, f: impl FnOnce(&mut Gates) -> T) -> T {
        let out = f(&mut self.lock());
        self.0.changed.send_modify(|n| *n += 1);
        out
    }

    /// [`Self::change`] of one group's feed; answers whether what is shown of its files changes with it.
    fn change_feed(&self, group: Gid, f: impl FnOnce(&mut FeedState, u64)) -> bool {
        let shown = |a: FileAccess| (a.withheld(), a == FileAccess::Unchecked);
        let moved = self.change(|gates| {
            let before = gates.access(&group);
            let now = gates.tick();
            f(gates.feeds.entry(group).or_default(), now);
            shown(before) != shown(gates.access(&group))
        });
        if moved {
            self.show_again();
        }
        moved
    }

    /// Whether the instance has the feed, as it said before this connection.
    pub(crate) fn host(&self, has_feed: bool) {
        if self.change(|gates| gates.host.replace(has_feed)) != Some(has_feed) {
            self.show_again();
        }
    }

    /// The instance has the feed: without it nothing is asked.
    fn asks(&self) -> bool {
        self.lock().host == Some(true)
    }

    /// Every feed is to be read again.
    fn ready(&self) {
        self.change(|gates| gates.ready = gates.tick());
    }

    /// `groups` became active, or are joined again.
    pub(super) fn activated(&self, groups: &[Gid]) {
        for g in groups {
            self.change_feed(*g, |feed, now| (feed.activated, feed.unread) = (now, None));
        }
    }

    /// `group`'s feed has an entry this device has not read.
    fn wanted(&self, group: Gid) {
        self.change_feed(group, |feed, now| feed.wanted = now);
    }

    fn read_started(&self) -> u64 {
        self.change(Gates::tick)
    }

    /// The read that started at `started` reached the feed's end.
    fn read(&self, group: Gid, started: u64) -> bool {
        self.change_feed(group, |feed, _| {
            (feed.read, feed.unread) = (feed.read.max(started), None);
        })
    }

    fn failed(&self, group: Gid, why: Unread) -> bool {
        self.change_feed(group, |feed, _| feed.unread = Some(why))
    }

    fn waits(&self, group: &Gid) -> bool {
        self.lock().access(group) == FileAccess::Waiting
    }

    /// What may be done with the files of `row`'s group. Only a server's channel has a feed.
    pub fn access(&self, row: &GroupRow) -> FileAccess {
        if row.community_id.is_none() {
            return FileAccess::Open;
        }
        self.lock().access(&row.group_id)
    }

    /// Waits until the files of `row`'s group may be loaded; `Err` when they could not be checked.
    pub(crate) async fn until_open(&self, row: &GroupRow) -> Result<(), &'static str> {
        let mut changed = self.0.changed.subscribe();
        loop {
            changed.borrow_and_update();
            match self.access(row) {
                FileAccess::Open => return Ok(()),
                FileAccess::Unchecked => return Err(E_FILES_UNCHECKED),
                FileAccess::Waiting | FileAccess::Rereading => {}
            }
            // The sender is this gate's own: it is there.
            let _ = changed.changed().await;
        }
    }

    /// Moves when what is shown of files may have changed: a reader that keeps what it read reads again.
    pub(crate) fn shown(&self) -> u64 {
        self.0.shown.load(std::sync::atomic::Ordering::Acquire)
    }

    fn show_again(&self) {
        self.0
            .shown
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// The code of a file that is not opened because its channel's feed could not be read, or does not hold together.
pub const E_FILES_UNCHECKED: &str = "E_FILES_UNCHECKED";

/// The groups for which something is tried again by itself: the pause, and its timer while one is armed. Dropping it ends
/// them all.
#[derive(Default)]
pub(super) struct Retries(HashMap<Gid, (u64, Option<AbortHandle>)>);

impl Retries {
    /// It went well for `g`: the next pause is a short one again.
    pub(super) fn done(&mut self, g: &Gid) {
        if let Some((_, Some(timer))) = self.0.remove(g) {
            timer.abort();
        }
    }

    pub(super) fn stop(&mut self) {
        for (_, (_, timer)) in self.0.drain() {
            if let Some(timer) = timer {
                timer.abort();
            }
        }
    }
}

impl Drop for Retries {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The lane of `g`'s file feed.
fn key(g: &Gid) -> String {
    format!("f:{}", crate::state::hex(g))
}

/// Whether a read stopped at an entry whose signer's list, or whose group, comes later.
fn waits(e: &SyncError) -> bool {
    match e {
        SyncError::Stopped => true,
        SyncError::Api(a) => a.status == 0 && a.code == "E_DEVICE_LIST_STALE",
        // The group is not active and settled at the moment.
        SyncError::Core(c) => c.code == "E_CORE_STATE",
        _ => false,
    }
}

impl Engine {
    /// The gate of the files of this engine's groups.
    pub fn files(&self) -> &FileGate {
        &self.removals_owed.files
    }

    /// A ready came: every feed is read again, after the message feeds ([`Engine::recover_removals_all`]).
    pub(super) fn files_ready(&self) {
        self.files().ready();
    }

    /// Op 23, or this device's own removal: `g`'s feed grew.
    pub(crate) fn files_removed(self: &Arc<Self>, g: Gid) {
        if self.files().asks() {
            self.files().wanted(g);
            self.request_file_read(g);
        }
    }

    /// Reads `g`'s feed on its own lane: one read runs at a time, and one more waits for all that ask meanwhile.
    pub(super) fn request_file_read(self: &Arc<Self>, g: Gid) {
        if self.stopped() || !self.files().asks() {
            return;
        }
        let this = Arc::clone(self);
        self.lane_coalesce(
            &key(&g),
            "file-read",
            async move { this.file_read(g).await },
        );
    }

    async fn file_read(self: Arc<Self>, g: Gid) {
        if self.stopped() || !self.files().asks() {
            return;
        }
        let started = self.files().read_started();
        let result = match self.try_row(g).await {
            // Nothing stored to show, or no feed. A group that is not active reads its feed when it is.
            Some(None) => return,
            Some(Some(row)) if row.kind != 0 || row.community_id.is_none() || row.state != 2 => {
                return;
            }
            Some(Some(row)) if row.pending_commit => {
                // Not now, and no fault: what is shown stays.
                self.files().wanted(g);
                return self.retry_file_read(g);
            }
            Some(Some(_)) => {
                self.follow_feed(Feed::Files, g, |st| st.file_trust_tried.insert(g))
                    .await
            }
            None => Err(removals::store_unread()),
        };
        match result {
            Ok(ingested) => {
                self.st().file_retries.done(&g);
                if self.files().read(g, started) || ingested > 0 {
                    self.files_changed(g);
                }
                self.feed_was_read(g, ingested).await;
            }
            Err(_) if self.stopped() => {}
            Err(e) => {
                log::warn!(
                    "sync: a read of the file removals failed: status {} code {}",
                    e.api().map_or(0, |a| a.status),
                    e.code()
                );
                // A lost leaf is found and joined again by the message feed's read, and then this one is read, too.
                let why = if waits(&e) || self.membership_lost(g, &e).await {
                    Unread::Waits
                } else {
                    Unread::Fault
                };
                if self.files().failed(g, why) {
                    self.files_changed(g);
                }
                self.retry_file_read(g);
            }
        }
    }

    /// The feeds that wait for a list are read again.
    pub(super) fn file_lists_answered(
        self: &Arc<Self>,
        waiting: &HashSet<Gid>,
        reading: Option<Gid>,
    ) {
        for g in waiting {
            if Some(*g) != reading && self.files().waits(g) {
                self.request_file_read(*g);
            }
        }
    }

    pub(super) fn files_changed(&self, g: Gid) {
        self.files().show_again();
        self.hooks.group_changed(g);
    }

    fn retry_file_read(self: &Arc<Self>, g: Gid) {
        self.retry_group(g, |st| &mut st.file_retries, Self::request_file_read);
    }

    /// Arms the next `run` for `g` in `retries`: 5 s after the first failure, doubling to 5 min. One that is armed stays
    /// as it is, so a failure never shortens the pause.
    pub(super) fn retry_group(
        self: &Arc<Self>,
        g: Gid,
        retries: fn(&mut St) -> &mut Retries,
        run: fn(&Arc<Self>, Gid),
    ) {
        let wait = {
            let mut st = self.st();
            let (delay_ms, timer) = retries(&mut st).0.entry(g).or_default();
            if self.stopped() || timer.is_some() {
                return;
            }
            *delay_ms = crate::account::keypackages::next_delay_ms(*delay_ms);
            Duration::from_millis(*delay_ms)
        };
        let handle = self.arm(wait, move |this| async move {
            if let Some((_, timer)) = retries(&mut this.st()).0.get_mut(&g) {
                *timer = None;
            }
            run(&this, g);
        });
        match retries(&mut self.st()).0.get_mut(&g) {
            Some((_, timer)) => *timer = Some(handle),
            None => handle.abort(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Gid = [1; 16];

    fn row(community: bool) -> GroupRow {
        GroupRow {
            group_id: G,
            kind: 0,
            community_id: community.then_some([2; 16]),
            target_id: [3; 16],
            state: 2,
            epoch: 1,
            next_seq: 1,
            proposals_pending: 0,
            pending_commit: false,
        }
    }

    fn read(gate: &FileGate) {
        let started = gate.read_started();
        gate.read(G, started);
    }

    #[test]
    fn files_wait_for_the_first_read() {
        let gate = FileGate::default();
        let at = || gate.access(&row(true));
        assert_eq!(gate.access(&row(false)), FileAccess::Open, "a DM");
        assert_eq!(at(), FileAccess::Waiting, "what the host has is unknown");
        gate.host(true);
        assert_eq!(at(), FileAccess::Waiting);
        gate.ready();
        read(&gate);
        assert_eq!(at(), FileAccess::Open);
        gate.ready();
        assert_eq!(at(), FileAccess::Rereading);
        gate.failed(G, Unread::Fault);
        assert_eq!(at(), FileAccess::Unchecked);
        gate.failed(G, Unread::Waits);
        assert_eq!(at(), FileAccess::Waiting);
        read(&gate);
        assert_eq!(at(), FileAccess::Open);
        gate.wanted(G);
        assert_eq!(at(), FileAccess::Rereading);
        gate.activated(&[G]);
        assert_eq!(at(), FileAccess::Waiting);
    }

    #[test]
    fn a_host_without_the_feed_holds_nothing_back() {
        let gate = FileGate::default();
        gate.host(true);
        gate.failed(G, Unread::Fault);
        gate.host(false);
        assert!(!gate.asks());
        assert_eq!(gate.access(&row(true)), FileAccess::Open);
    }

    /// A reader that keeps what it read reads again once the instance said what it has.
    #[test]
    fn what_the_host_has_changes_what_is_shown() {
        let gate = FileGate::default();
        let mut before = gate.shown();
        for (has_feed, moves) in [(false, true), (false, false), (true, true), (true, false)] {
            gate.host(has_feed);
            assert_eq!(gate.shown() != before, moves, "{has_feed}");
            before = gate.shown();
        }
    }

    /// A read counts for what was there when it started.
    #[test]
    fn a_read_from_before_does_not_open_the_files() {
        let gate = FileGate::default();
        gate.host(true);
        for (what, event, held) in [
            (
                "activated",
                (|g| g.activated(&[G])) as fn(&FileGate),
                FileAccess::Waiting,
            ),
            ("ready", FileGate::ready, FileAccess::Rereading),
            ("op 23", |g| g.wanted(G), FileAccess::Rereading),
        ] {
            read(&gate);
            let started = gate.read_started();
            event(&gate);
            gate.read(G, started);
            assert_eq!(gate.access(&row(true)), held, "{what}");
        }
    }

    #[tokio::test]
    async fn an_open_waits_for_the_read_and_a_fault_ends_it() {
        let gate = FileGate::default();
        gate.host(true);
        for fault in [false, true] {
            gate.activated(&[G]);
            let waiting = tokio::spawn({
                let gate = gate.clone();
                async move { gate.until_open(&row(true)).await }
            });
            tokio::task::yield_now().await;
            assert!(!waiting.is_finished());
            let expected = if fault {
                gate.failed(G, Unread::Fault);
                Err(E_FILES_UNCHECKED)
            } else {
                read(&gate);
                Ok(())
            };
            assert_eq!(waiting.await.unwrap(), expected);
        }
    }

    #[test]
    fn a_gate_names_no_group_in_a_log() {
        let gate = FileGate::default();
        gate.activated(&[G]);
        assert_eq!(format!("{gate:?}"), "FileGate { host: None, feeds: 1, .. }");
    }
}
