//! Area **mentions**: the inbox of everything that mentions this account (a token, `@everyone`, a reply to it), newest
//! first, across servers and DMs. The core reads its own store ([`dilla_core::client::ClientCore::mentions`], blocked and own
//! senders left out); this pages it into [`crate::state::MentionsInbox`]: [`PAGE`] rows to start with and [`PAGE`] more
//! from the last row's cursor. A row of a group bound to no known channel is skipped.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;

use crate::client::{Client, ClientError, Inner, StoredAccess};
use crate::state::unread::{MentionHolds, MentionRow, MentionWhy, MentionsInbox};
use crate::state::{ChannelId, CommunityId, MessageId, UserId};
use crate::sync::GroupRow;
use crate::sync::api::try_core;
use crate::sync::value::{DecodeError, Rows, arr, bin16, opt, text, u53, uint};

/// The rows one read adds to the inbox.
pub const PAGE: usize = 25;

type Cursor = (u64, [u8; 16], u64);

type Done<T> = oneshot::Receiver<Result<T, ClientError>>;

/// The mentions area's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Mentions {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Mentions`] handle.
    pub fn mentions(&self) -> Mentions {
        Mentions {
            inner: self.inner().clone(),
        }
    }
}

/// One row as the core answers it, before it is bound to a channel.
#[derive(Debug, PartialEq, Eq)]
struct RawMention {
    group: [u8; 16],
    seq: u64,
    msg_id: [u8; 16],
    thread_root: Option<[u8; 16]>,
    sender: [u8; 16],
    ts: u64,
    unread: bool,
    excerpt: String,
    why: MentionWhy,
    holds: Option<MentionHolds>,
}

/// `[[group_id, seq, msg_id, thread_root|null, sender_user, recv_ts, unread, excerpt, why, holds, count]...]`.
fn decode_mentions(raw: &[u8]) -> Result<Vec<RawMention>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 11)?;
            Ok(RawMention {
                group: bin16(&a[0])?,
                seq: u53(&a[1])?,
                msg_id: bin16(&a[2])?,
                thread_root: opt(&a[3], bin16)?,
                sender: bin16(&a[4])?,
                ts: u53(&a[5])?,
                unread: uint(&a[6])? > 0,
                excerpt: text(&a[7])?,
                why: match uint(&a[8])? {
                    1 => MentionWhy::Reply,
                    2 => MentionWhy::Everyone,
                    0 => MentionWhy::Named,
                    _ => MentionWhy::Unknown,
                },
                holds: match (uint(&a[9])?, u53(&a[10])?) {
                    (0, _) => None,
                    (1, n) => Some(MentionHolds::Pictures(n)),
                    (2, n) => Some(MentionHolds::Gifs(n)),
                    (4, _) => Some(MentionHolds::Poll),
                    (_, n) => Some(MentionHolds::Files(n)),
                },
            })
        })
        .collect()
}

impl MentionsInbox {
    /// A block changed what the core lists: whether the inbox is to be read again now. An inbox nobody opened is not read;
    /// one with a read out is marked, and that read's finish asks for one more ([`Self::finish_read`]).
    pub(crate) fn begin_reload(&mut self) -> bool {
        if self.loading {
            self.reread = true;
            false
        } else {
            self.loaded
        }
    }

    /// The newest page, read when the feeds of the groups of `page.read` allowed it, in place of what the inbox held.
    /// Only a row whose group may be read now (`access`) lands. What is listed of a group that waits for its feed stays,
    /// as on every other surface ([`StoredAccess::Wait`]), unless `blocked` names its sender or the page ends before it.
    /// Answers whether a listed row stayed whose group the read passed over and may be read by now: one more read.
    fn land(
        &mut self,
        page: Page,
        blocked: &BTreeSet<UserId>,
        access: &dyn Fn(ChannelId) -> StoredAccess,
    ) -> bool {
        let end = page.cursor.filter(|_| page.more).map_or(0, |(ts, ..)| ts);
        let mut again = false;
        let mut rows = std::mem::take(&mut self.rows);
        rows.retain(|r| {
            let stays = match access(r.channel) {
                StoredAccess::Wait => true,
                StoredAccess::Read => !page.read.contains(&r.channel),
                StoredAccess::Held => false,
            } && r.ts >= end
                && !blocked.contains(&r.sender);
            again |= stays && access(r.channel) == StoredAccess::Read;
            stays
        });
        let read = page.rows.into_iter();
        rows.extend(read.filter(|r| access(r.channel) == StoredAccess::Read));
        rows.sort_by_key(|r| std::cmp::Reverse(r.ts));
        *self = Self {
            rows,
            ..Self::default()
        };
        again
    }

    /// A read finished: whether a change came in while it was out, so one more read follows. Asked once per mark.
    pub(crate) fn finish_read(&mut self) -> bool {
        std::mem::take(&mut self.reread)
    }
}

/// Reads the inbox's newest page again, in place of what it holds (a block changed whose rows the core lists). Only an
/// inbox that was opened is read; one with a read out is marked, and the read that finishes is followed by one more, so
/// a read begun before the change never leaves its rows in.
pub(crate) async fn reload(inner: &Arc<Inner>) -> Result<(), ClientError> {
    let now: Arc<Mutex<bool>> = Arc::default();
    let set = now.clone();
    inner
        .publish_settled(move |s| {
            if s.mentions.begin_reload()
                && let Ok(mut n) = set.lock()
            {
                *n = true;
            }
        })
        .await?;
    if !now.lock().is_ok_and(|n| *n) {
        return Ok(());
    }
    let mentions = Mentions {
        inner: inner.clone(),
    };
    match mentions.load().await {
        Ok(done) => done,
        Err(_) => Ok(()),
    }
}

/// The groups whose rows in the inbox are to be looked at again ([`stored_changed`]).
#[derive(Default)]
pub(crate) struct Checks {
    asked: Mutex<HashSet<[u8; 16]>>,
    /// The channels of the rows that the inbox showed when one was asked, which the snapshot may not carry yet.
    shown: Mutex<HashSet<ChannelId>>,
    /// Held by the check under way, so that they land in order.
    one: tokio::sync::Mutex<()>,
}

/// Stored messages changed ([`crate::features::stored`]): the rows the inbox shows of that group say what the core says now,
/// and those it no longer lists go. Nothing is added and the inbox stays as long as it was read; a release reads it
/// from the top, as it may bring rows back. An inbox nobody opened holds no rows.
pub(crate) fn stored_changed(
    inner: &Arc<Inner>,
    state: &crate::state::AppState,
    what: crate::features::stored::Change,
) {
    match what {
        crate::features::stored::Change::Released => {
            let inner = inner.clone();
            drop(inner.clone().spawn(async move { reload(&inner).await }));
        }
        crate::features::stored::Change::Group(g) if !state.mentions.rows.is_empty() => {
            ask_check(inner, [g], state.mentions.rows.iter().map(|r| r.channel));
        }
        crate::features::stored::Change::Group(_) => {}
    }
}

/// Asks for a check of the rows of `groups`. One waits at a time: what is asked before it starts is in it.
fn ask_check(
    inner: &Arc<Inner>,
    groups: impl IntoIterator<Item = [u8; 16]>,
    shown: impl IntoIterator<Item = ChannelId>,
) {
    if let Ok(mut known) = inner.mention_checks().shown.lock() {
        known.extend(shown);
    }
    let Ok(mut asked) = inner.mention_checks().asked.lock() else {
        return;
    };
    let waits = !asked.is_empty();
    asked.extend(groups);
    if waits || asked.is_empty() {
        return;
    }
    drop(asked);
    let inner = inner.clone();
    drop(inner.clone().spawn(async move { check(&inner).await }));
}

async fn check(inner: &Arc<Inner>) -> Result<(), ClientError> {
    let _one = inner.mention_checks().one.lock().await;
    let changed = match inner.mention_checks().asked.lock() {
        Ok(mut asked) => std::mem::take(&mut *asked),
        Err(_) => return Err(ClientError::Stopped),
    };
    let mut shown_then = match inner.mention_checks().shown.lock() {
        Ok(mut shown) => std::mem::take(&mut *shown),
        Err(_) => return Err(ClientError::Stopped),
    };
    // An unread list is no answer: `groups()` reads an empty one then, which would say no changed group shows a row. A
    // read that failed for a moment is tried again; one that keeps failing leaves the rows as they are.
    let mut groups = None;
    for _ in 0..5 {
        groups = inner.engine().try_groups().await;
        if groups.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let Some(groups) = groups else {
        return Err(ClientError::Sync("E_STORE".into()));
    };
    // No row of a changed group is shown, nor was when it was asked: nothing to look at. A row on its way with a read is
    // looked at by that read, as the change moved the count it compares.
    shown_then.extend(inner.snapshot().mentions.rows.iter().map(|r| r.channel));
    let of_changed = |g: &&GroupRow| g.kind == 0 && changed.contains(&g.group_id);
    if !groups
        .iter()
        .filter(of_changed)
        .any(|g| shown_then.contains(&ChannelId(g.target_id)))
    {
        return Ok(());
    }
    // What the publisher had applied when it was asked is in the snapshot then. After `asked` is taken: who asks from here on
    // starts a check of their own.
    inner.publish_settled(|_| ()).await?;
    let snapshot = inner.snapshot();
    let shown = &snapshot.mentions.rows;
    // A group that waits for its removal feed keeps what it shows, and a held one shows nothing: both are read on release.
    let readable: HashMap<ChannelId, [u8; 16]> = groups
        .iter()
        .filter(|g| g.kind == 0 && changed.contains(&g.group_id))
        .filter(|g| inner.stored_access(g) == crate::client::StoredAccess::Read)
        .map(|g| (ChannelId(g.target_id), g.group_id))
        .collect();
    let place = |r: &MentionRow| (r.channel, r.seq);
    let mine = shown.iter().filter(|r| readable.contains_key(&r.channel));
    let asked: HashSet<(ChannelId, u64)> = mine.clone().map(place).collect();
    let Some(end) = mine.map(|r| (r.ts, readable[&r.channel], r.seq)).min() else {
        return Ok(());
    };
    // From the newest one to the last one shown.
    let mut now: HashMap<(ChannelId, u64), String> = HashMap::new();
    let mut cursor = None;
    loop {
        let page = fetch(inner, cursor).await?;
        now.extend(page.rows.into_iter().map(|r| (place(&r), r.excerpt)));
        cursor = page.cursor;
        if !page.more || cursor.is_none_or(|at| at <= end) {
            break;
        }
    }
    let none_left = shown.iter().all(|r| {
        let at = place(r);
        asked.contains(&at) && !now.contains_key(&at)
    });
    inner.publish(move |s| {
        s.mentions.rows.retain_mut(|r| {
            let at = place(r);
            match now.get(&at) {
                Some(excerpt) if asked.contains(&at) => r.excerpt.clone_from(excerpt),
                None if asked.contains(&at) => return false,
                _ => {}
            }
            true
        });
    });
    // Older ones are no more than one press away otherwise, and an empty inbox has no such press.
    if none_left && snapshot.mentions.more {
        return reload(inner).await;
    }
    Ok(())
}

impl Mentions {
    /// The handle over `inner` (a test without a [`Client`]).
    #[cfg(test)]
    pub(crate) fn of(inner: Arc<Inner>) -> Self {
        Self { inner }
    }

    /// Reads the newest [`PAGE`] mentions and shows them in place of what the inbox held.
    pub fn load(&self) -> Done<()> {
        self.read(true)
    }

    /// Reads the [`PAGE`] mentions after the last one shown and appends them. Nothing is read while a read is out or when
    /// the inbox holds no more.
    pub fn more(&self) -> Done<()> {
        self.read(false)
    }

    fn read(&self, fresh: bool) -> Done<()> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            // The claim is one step on the publisher's loop, so two calls in a row cannot both take it: the one that
            // finds the inbox loading (or, for `more`, without more) reads nothing.
            let claim: Arc<Mutex<Option<Option<Cursor>>>> = Arc::default();
            let taken = claim.clone();
            inner
                .publish_settled(move |s| {
                    let inbox = &mut s.mentions;
                    if inbox.loading || (!fresh && !inbox.more) {
                        return;
                    }
                    inbox.loading = true;
                    inbox.error = None;
                    if let Ok(mut t) = taken.lock() {
                        *t = Some(if fresh { None } else { inbox.cursor });
                    }
                })
                .await?;
            let Some(cursor) = claim.lock().ok().and_then(|mut t| t.take()) else {
                return Ok(());
            };
            let changes = inner.stored_changes().clone();
            let seen = changes.total();
            let read = fetch(&inner, cursor).await;
            let failed = read.as_ref().err().cloned();
            let again: Arc<Mutex<bool>> = Arc::default();
            let again_in = again.clone();
            let check = inner.stored_check();
            let overtaken: Arc<Mutex<bool>> = Arc::default();
            let overtaken_in = overtaken.clone();
            let ids: Vec<[u8; 16]> = read
                .as_ref()
                .map(|p| p.groups.iter().map(|g| g.group_id).collect())
                .unwrap_or_default();
            inner
                .publish_settled(move |s| {
                    let mut inbox = std::mem::take(&mut s.mentions);
                    inbox.loading = false;
                    let mut reread = inbox.finish_read();
                    match read {
                        Ok(mut page) => {
                            // Asked again here: a hold that landed after the read keeps its rows out.
                            let groups = std::mem::take(&mut page.groups);
                            let access = |c| {
                                let row = crate::state::channels::channel_group(c, &groups);
                                row.map_or(StoredAccess::Held, |g| check.access_in(g, s))
                            };
                            let (more, cursor) = (page.more, page.cursor);
                            if fresh {
                                reread |= inbox.land(page, &s.blocked, &access);
                            } else {
                                let rows = page.rows.into_iter();
                                let shown =
                                    rows.filter(|r| access(r.channel) == StoredAccess::Read);
                                inbox.rows.extend(shown);
                            }
                            inbox.loaded = true;
                            inbox.more = more;
                            inbox.cursor = cursor.or(inbox.cursor);
                            // A removal that was reported while the page was read found none of its rows to look at.
                            if changes.total() != seen
                                && let Ok(mut o) = overtaken_in.lock()
                            {
                                *o = true;
                            }
                        }
                        Err(e) => inbox.error = Some(e.to_string()),
                    }
                    s.mentions = inbox;
                    if let Ok(mut a) = again_in.lock() {
                        *a = reread;
                    }
                })
                .await?;
            if overtaken.lock().is_ok_and(|o| *o) {
                ask_check(&inner, ids, []);
            }
            // A block changed while this read was out (it may hold the blocked sender's rows), or a feed was read. One
            // more, from the top.
            if again.lock().is_ok_and(|a| *a) {
                let _ = Mentions { inner }.read(true).await;
            }
            failed.map_or(Ok(()), Err)
        })
    }
}

struct Page {
    rows: Vec<MentionRow>,
    more: bool,
    cursor: Option<(u64, [u8; 16], u64)>,
    /// The group rows the page was checked against: the publish checks them again ([`Inner::stored_check`]).
    groups: Vec<GroupRow>,
    /// The channels whose stored messages were read.
    read: HashSet<ChannelId>,
}

/// How many core pages one [`fetch`] reads at most while it skips rows it may not show.
const MAX_SCANS: usize = 20;

/// The rows one [`fetch`] keeps, over the core pages it reads ([`MAX_SCANS`] at most).
struct Scan {
    kept: Vec<RawMention>,
    /// The cursor after the last row read.
    at: Option<Cursor>,
    more: bool,
}

impl Scan {
    fn new(cursor: Option<Cursor>) -> Self {
        Self {
            kept: Vec::new(),
            at: cursor,
            more: false,
        }
    }

    /// Takes one core page (of up to [`PAGE`] + 1 rows), keeping the rows of the groups `keep` lets through. Answers
    /// whether another page is to be read: more than [`PAGE`] rows kept, or a page that was not full, ends the scan;
    /// the `last` page allowed that still leaves rows says more follow.
    fn take(
        &mut self,
        read: Vec<RawMention>,
        keep: &dyn Fn(&[u8; 16]) -> bool,
        last: bool,
    ) -> bool {
        let full = read.len() > PAGE;
        for r in read {
            self.at = Some((r.ts, r.group, r.seq));
            if keep(&r.group) {
                self.kept.push(r);
            }
        }
        if self.kept.len() > PAGE {
            self.more = true;
            return false;
        }
        if full && last {
            self.more = true;
        }
        full && !last
    }

    /// The page: at most [`PAGE`] rows, whether more follow, and the next cursor (the last row kept, or past the rows
    /// read when the scan budget ran out first).
    fn finish(mut self, cursor: Option<Cursor>) -> (Vec<RawMention>, bool, Option<Cursor>) {
        let next = if self.kept.len() > PAGE {
            self.kept.truncate(PAGE);
            self.kept.last().map(|r| (r.ts, r.group, r.seq))
        } else if self.more {
            self.at
        } else {
            self.kept.last().map(|r| (r.ts, r.group, r.seq)).or(cursor)
        };
        (self.kept, self.more, next)
    }
}

/// One page after `cursor`: [`PAGE`] rows this account may see, and one more to say whether more follow. A mention's
/// excerpt is a stored message: a row of a group whose stored messages may not be shown ([`Inner::stored_access`]), or
/// of a channel the client does not list, is skipped before the page is cut, so a page is short only at the end; the
/// next cursor is the last row kept.
async fn fetch(
    inner: &Arc<Inner>,
    cursor: Option<(u64, [u8; 16], u64)>,
) -> Result<Page, ClientError> {
    let groups = inner.engine().groups().await;
    let snapshot = inner.snapshot();
    let channel_of: HashMap<[u8; 16], (ChannelId, Option<CommunityId>)> = groups
        .iter()
        .filter(|g| g.kind == 0)
        .filter(|g| inner.stored_access(g) == StoredAccess::Read)
        .filter_map(|g| {
            let channel = ChannelId(g.target_id);
            match g.community_id {
                // A server's channel only if the client lists the server and the channel in it (as search does).
                Some(c) => {
                    let known = snapshot.communities.iter().any(|x| x.id.0 == c)
                        && snapshot
                            .channel(channel)
                            .is_some_and(|ch| ch.community_id == CommunityId(c));
                    known.then_some((g.group_id, (channel, Some(CommunityId(c)))))
                }
                None => Some((g.group_id, (channel, None))),
            }
        })
        .collect();
    let want = u32::try_from(PAGE + 1).unwrap_or(u32::MAX);
    let mut scan = Scan::new(cursor);
    for n in 0..MAX_SCANS {
        let (ts, group, seq) = scan.at.unwrap_or((0, [0; 16], 0));
        let raw = try_core(inner.engine().core(), move |c| {
            c.mentions(ts, &group, seq, want)
        })
        .await
        .map_err(|e| ClientError::Sync(e.to_string()))?
        .map_err(|e| ClientError::Sync(e.code.to_owned()))?;
        let read =
            decode_mentions(&raw).map_err(|e| ClientError::Sync(format!("E_CORE_DECODE: {e}")))?;
        if !scan.take(read, &|g| channel_of.contains_key(g), n + 1 == MAX_SCANS) {
            break;
        }
    }
    let (kept, more, next) = scan.finish(cursor);
    let rows = kept
        .into_iter()
        .filter_map(|r| {
            let (channel, community) = *channel_of.get(&r.group)?;
            Some(MentionRow {
                channel,
                community,
                seq: r.seq,
                msg_id: MessageId(r.msg_id),
                thread_root: r.thread_root.map(MessageId),
                sender: UserId(r.sender),
                ts: r.ts,
                unread: r.unread,
                why: r.why,
                excerpt: r.excerpt,
                holds: r.holds,
            })
        })
        .collect();
    Ok(Page {
        rows,
        more,
        cursor: next,
        groups,
        read: channel_of.values().map(|(channel, _)| *channel).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block change while nothing is open reads nothing; with the inbox loaded and idle it reads now; with a read out it
    /// reads nothing now and marks the inbox, and that read's finish (once) asks for one more.
    #[test]
    fn a_reload_waits_for_the_read_out_and_follows_it_once() {
        let mut inbox = MentionsInbox::default();
        assert!(!inbox.begin_reload(), "never opened: nothing to read");
        assert!(!inbox.reread, "and no mark");
        inbox.loaded = true;
        assert!(inbox.begin_reload(), "loaded and idle: read now");
        assert!(!inbox.reread);
        inbox.loading = true;
        assert!(!inbox.begin_reload(), "a read is out: not now");
        assert!(inbox.reread, "marked");
        assert!(!inbox.begin_reload() && inbox.reread, "twice is one mark");
        assert!(
            inbox.finish_read(),
            "the finishing read is followed by one more"
        );
        assert!(!inbox.finish_read(), "once");
    }

    fn listed(channel: u8, ts: u64, sender: u8) -> MentionRow {
        MentionRow {
            channel: ChannelId([channel; 16]),
            community: None,
            seq: ts,
            msg_id: MessageId([ts as u8; 16]),
            thread_root: None,
            sender: UserId([sender; 16]),
            ts,
            unread: true,
            excerpt: String::new(),
            why: MentionWhy::Named,
            holds: None,
        }
    }

    /// After a reconnect the inbox is read while some feeds are still out: the rows of a channel that waits stay, those
    /// of a held one go, and a row the page brings of a group that may not be read now never lands.
    #[test]
    fn a_fresh_page_keeps_the_rows_of_a_channel_that_waits() {
        let (open, waits, held, late) = (1, 2, 3, 4);
        let access = |c: ChannelId| match c.0[0] {
            2 => StoredAccess::Wait,
            3 => StoredAccess::Held,
            _ => StoredAccess::Read,
        };
        let before = || MentionsInbox {
            rows: vec![
                listed(waits, 9, 5),
                listed(open, 8, 5),
                listed(held, 7, 5),
                listed(waits, 6, 6),
                listed(waits, 2, 5),
            ],
            loaded: true,
            ..MentionsInbox::default()
        };
        let page = |more| Page {
            rows: vec![listed(open, 10, 5), listed(waits, 5, 5), listed(open, 3, 5)],
            more,
            cursor: Some((3, [1; 16], 3)),
            groups: Vec::new(),
            read: [ChannelId([open; 16])].into(),
        };
        let shown = |inbox: &MentionsInbox| -> Vec<_> {
            inbox.rows.iter().map(|r| (r.channel.0[0], r.ts)).collect()
        };
        let blocked = [UserId([6; 16])].into();
        let mut inbox = before();
        assert!(!inbox.land(page(false), &blocked, &access));
        let rows = [(open, 10), (waits, 9), (open, 3), (waits, 2)];
        assert_eq!(shown(&inbox), rows, "8 is gone, 7 held, 6 blocked");
        let mut inbox = before();
        assert!(!inbox.land(page(true), &blocked, &access));
        assert_eq!(shown(&inbox), rows[..3], "2 comes with the next page");
        // Its feed was read between the page's read and now: the row stays for one more read, which is asked for.
        let mut inbox = before();
        inbox.rows.push(listed(late, 1, 5));
        assert!(inbox.land(page(false), &blocked, &access));
        assert_eq!(shown(&inbox).last(), Some(&(late, 1)));
    }

    use crate::gateway::frames::Value;

    fn row(group: u8, seq: u64, root: Option<u8>, unread: u64) -> Value {
        Value::Array(vec![
            Value::Bytes(vec![group; 16]),
            Value::Uint(seq),
            Value::Bytes(vec![9; 16]),
            root.map_or(Value::Null, |r| Value::Bytes(vec![r; 16])),
            Value::Bytes(vec![4; 16]),
            Value::Uint(1000 + seq),
            Value::Uint(unread),
            Value::Text("hi".into()),
            Value::Uint(2),
            Value::Uint(3),
            Value::Uint(4),
        ])
    }

    /// A reason this app does not know is said as none.
    #[test]
    fn a_mention_row_says_only_a_reason_it_knows() {
        for (why, says) in [
            (0, MentionWhy::Named),
            (1, MentionWhy::Reply),
            (2, MentionWhy::Everyone),
            (3, MentionWhy::Unknown),
            (9, MentionWhy::Unknown),
        ] {
            let Value::Array(mut a) = row(1, 5, None, 1) else {
                unreachable!()
            };
            a[8] = Value::Uint(why);
            let raw = Value::Array(vec![Value::Array(a)]).encode();
            assert_eq!(decode_mentions(&raw).unwrap()[0].why, says);
        }
    }

    #[test]
    fn a_mention_row_decodes_with_its_thread_root_and_unread_flag() {
        let raw = Value::Array(vec![row(1, 5, None, 1), row(2, 3, Some(7), 0)]).encode();
        let got = decode_mentions(&raw).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(
            (got[0].group, got[0].seq, got[0].unread),
            ([1; 16], 5, true)
        );
        assert_eq!(got[0].thread_root, None);
        assert_eq!(got[1].thread_root, Some([7; 16]));
        assert!(!got[1].unread);
        assert_eq!(got[0].why, MentionWhy::Everyone);
        assert_eq!(got[0].holds, Some(MentionHolds::Files(4)));
    }

    #[test]
    fn a_mention_rows_debug_hides_its_excerpt() {
        let row = MentionRow {
            channel: ChannelId([1; 16]),
            community: None,
            seq: 1,
            msg_id: MessageId([2; 16]),
            thread_root: None,
            sender: UserId([3; 16]),
            ts: 4,
            unread: true,
            why: MentionWhy::Named,
            excerpt: "secret words".into(),
            holds: None,
        };
        let shown = format!("{row:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("<12 bytes>"));
    }

    fn mention(n: u64, group: [u8; 16]) -> RawMention {
        RawMention {
            group,
            seq: n,
            msg_id: [n as u8; 16],
            thread_root: None,
            sender: [1; 16],
            ts: 1_000 - n,
            unread: true,
            excerpt: String::new(),
            why: MentionWhy::Named,
            holds: None,
        }
    }

    /// Task 1c: rows of groups that may not be shown are skipped before the page is cut, so a page is full while rows
    /// remain: every other row held over three core pages still gives [`PAGE`] rows, more to follow, and a cursor at the
    /// last row kept.
    #[test]
    fn a_page_is_full_while_shown_rows_remain() {
        let (shown, held) = ([1u8; 16], [2u8; 16]);
        let keep = |g: &[u8; 16]| *g == shown;
        let mut scan = Scan::new(None);
        let mut n = 0;
        let mut pages = 0;
        loop {
            let page: Vec<RawMention> = (0..=PAGE as u64)
                .map(|_| {
                    n += 1;
                    mention(n, if n % 2 == 0 { shown } else { held })
                })
                .collect();
            pages += 1;
            if !scan.take(page, &keep, false) {
                break;
            }
        }
        assert_eq!(pages, 2);
        let (rows, more, cursor) = scan.finish(None);
        assert_eq!(rows.len(), PAGE);
        assert!(rows.iter().all(|r| r.group == shown));
        assert!(more);
        let last = rows.last().unwrap();
        assert_eq!(cursor, Some((last.ts, last.group, last.seq)));
        // A last page that is not full ends the inbox: no more, the cursor at the last kept row.
        let mut tail = Scan::new(None);
        assert!(!tail.take(vec![mention(1, held), mention(2, shown)], &keep, false));
        let (rows, more, _) = tail.finish(None);
        assert_eq!((rows.len(), more), (1, false));
        // Only held rows in a full page: read on, never a falsely empty page that says the inbox is done.
        let mut skipping = Scan::new(None);
        let all_held: Vec<RawMention> = (0..=PAGE as u64).map(|i| mention(i, held)).collect();
        assert!(skipping.take(all_held, &keep, false), "reads the next page");
    }

    /// Task 1c: the inbox shows no stored excerpt before the first ready's feed read has ended (the start, offline);
    /// once it has, the mention is there.
    #[tokio::test]
    async fn mentions_wait_for_the_first_feed_read() {
        use crate::client::tests::{
            SEED_GROUP, offline_inner_closed, open_removals, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        // The root is made another member's mention of this account (the core lists no own message).
        store
            .lock()
            .unwrap()
            .execute(
                "UPDATE app_messages SET sender_user=?2, mention=1 WHERE group_id=?1 AND thread_id IS NULL",
                rusqlite::params![SEED_GROUP.as_slice(), [5u8; 16].as_slice()],
            )
            .unwrap();
        let (inner, _published, _dir) = offline_inner_closed(store, seeded_state());
        let page = fetch(&inner, None).await.unwrap();
        assert!(page.rows.is_empty(), "before the first feed read");
        assert!(!page.more);
        open_removals(&inner);
        let page = fetch(&inner, None).await.unwrap();
        assert_eq!(page.rows.len(), 1, "after it");
        assert_eq!(page.rows[0].excerpt, "the root message");
    }

    type Seeded = (
        Arc<Inner>,
        crate::client::tests::Published,
        tempfile::TempDir,
        tokio::sync::watch::Sender<Arc<crate::state::AppState>>,
        Arc<Mutex<rusqlite::Connection>>,
    );

    /// The root of the seeded store as another member's mention of this account, and the snapshots' sender.
    fn with_a_mention() -> Seeded {
        use crate::client::tests::{
            offline_inner_on, open_removals, seeded_community_store, seeded_state,
        };
        let (store, _) = seeded_community_store();
        mark_the_root(&store, 1);
        let (tx, rx) = tokio::sync::watch::channel(Arc::new(seeded_state()));
        let (inner, published, dir) = offline_inner_on(store.clone(), rx);
        open_removals(&inner);
        (inner, published, dir, tx, store)
    }

    fn mark_the_root(store: &Mutex<rusqlite::Connection>, mention: i64) {
        store
            .lock()
            .unwrap()
            .execute(
                "UPDATE app_messages SET sender_user=?2, mention=?3 WHERE group_id=?1 AND thread_id IS NULL",
                rusqlite::params![
                    crate::client::tests::SEED_GROUP.as_slice(),
                    [5u8; 16].as_slice(),
                    mention
                ],
            )
            .unwrap();
    }

    /// How long the snapshot comes after the state it carries.
    const LAG: std::time::Duration = std::time::Duration::from_millis(150);

    /// The message is removed after the page was read and before it is shown.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_that_a_removal_overtook_keeps_no_removed_message() {
        use crate::client::tests::{SEED_GROUP, seeded_state};
        let (inner, mut published, _dir, tx, store) = with_a_mention();
        let mut state = seeded_state();
        let read = Mentions::of(inner.clone()).load();
        let claimed = |s: &crate::state::AppState| s.mentions.loading;
        let zero = std::time::Duration::ZERO;
        assert!(published.publish(&mut state, &tx, zero, claimed).await);
        // The page is read, and waits to be shown.
        tokio::time::sleep(LAG).await;
        mark_the_root(&store, 0);
        let change = crate::features::stored::Change::Group(SEED_GROUP);
        crate::features::stored::changed(&inner, &state, change);
        let shown = |s: &crate::state::AppState| s.mentions.loaded && !s.mentions.rows.is_empty();
        assert!(published.publish(&mut state, &tx, LAG, shown).await);
        let gone = |s: &crate::state::AppState| s.mentions.rows.is_empty();
        assert!(
            published.publish(&mut state, &tx, LAG, gone).await,
            "a removed message stays"
        );
        read.await.unwrap().unwrap();
    }

    /// The page and the change are applied in one go: whoever looks at once sees a snapshot without the page's rows.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_change_reported_with_the_page_is_seen_in_its_rows() {
        use crate::client::tests::{SEED_GROUP, seeded_state};
        let (inner, mut published, _dir, tx, store) = with_a_mention();
        let mut state = seeded_state();
        state.mentions.rows = fetch(&inner, None).await.unwrap().rows;
        assert_eq!(state.mentions.rows.len(), 1);
        mark_the_root(&store, 0);
        let change = crate::features::stored::Change::Group(SEED_GROUP);
        crate::features::stored::changed(&inner, &state, change);
        tokio::time::sleep(LAG).await;
        tx.send_replace(Arc::new(state.clone()));
        let gone = |s: &crate::state::AppState| s.mentions.rows.is_empty();
        assert!(
            published.publish(&mut state, &tx, LAG, gone).await,
            "a removed message stays"
        );
    }
}
