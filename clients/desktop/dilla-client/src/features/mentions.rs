//! Area **mentions**: the inbox of everything that mentions this account (a token, `@everyone`, a reply to it), newest
//! first, across servers and DMs. The core reads its own store ([`dilla_core::client::ClientCore::mentions`], blocked and own
//! senders left out); this pages it into [`crate::state::MentionsInbox`]: [`PAGE`] rows to start with and [`PAGE`] more
//! from the last row's cursor. A row of a group bound to no known channel is skipped.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::oneshot;

use crate::client::{Client, ClientError, Inner};
use crate::state::unread::{MentionRow, MentionsInbox};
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
}

/// `[[group_id, seq, msg_id, thread_root|null, sender_user, recv_ts, unread, excerpt]...]`.
fn decode_mentions(raw: &[u8]) -> Result<Vec<RawMention>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 8)?;
            Ok(RawMention {
                group: bin16(&a[0])?,
                seq: u53(&a[1])?,
                msg_id: bin16(&a[2])?,
                thread_root: opt(&a[3], bin16)?,
                sender: bin16(&a[4])?,
                ts: u53(&a[5])?,
                unread: uint(&a[6])? > 0,
                excerpt: text(&a[7])?,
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
            let read = fetch(&inner, cursor).await;
            let failed = read.as_ref().err().cloned();
            let again: Arc<Mutex<bool>> = Arc::default();
            let again_in = again.clone();
            let groups = read.as_ref().map(|p| p.groups.clone()).unwrap_or_default();
            inner
                .publish_settled_checked(groups.clone(), move |s, readable| {
                    let inbox = &mut s.mentions;
                    inbox.loading = false;
                    let reread = inbox.finish_read();
                    if let Ok(mut a) = again_in.lock() {
                        *a = reread;
                    }
                    match read {
                        Ok(page) => {
                            if fresh {
                                *inbox = MentionsInbox::default();
                            }
                            inbox.loaded = true;
                            // Checked again here: a hold that landed after the read keeps its rows out.
                            inbox.rows.extend(page.rows.into_iter().filter(|r| {
                                crate::state::channels::channel_group(r.channel, &groups)
                                    .is_some_and(|g| readable(&g.group_id))
                            }));
                            inbox.more = page.more;
                            inbox.cursor = page.cursor.or(inbox.cursor);
                        }
                        Err(e) => inbox.error = Some(e.to_string()),
                    }
                })
                .await?;
            // A block changed while this read was out: it may hold the blocked sender's rows. One more, from the top.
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
    /// The group rows the page was checked against: the publish checks them again ([`Inner::publish_checked`]).
    groups: Vec<GroupRow>,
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
        .filter(|g| inner.stored_access(g) == crate::client::StoredAccess::Read)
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
                excerpt: r.excerpt,
            })
        })
        .collect();
    Ok(Page {
        rows,
        more,
        cursor: next,
        groups,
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
        ])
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
            excerpt: "secret words".into(),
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
}
