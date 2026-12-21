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
            inner
                .publish_settled(move |s| {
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
                            inbox.rows.extend(page.rows);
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
}

/// One page after `cursor`: [`PAGE`] + 1 rows are asked for, the extra one says whether more follow.
async fn fetch(
    inner: &Arc<Inner>,
    cursor: Option<(u64, [u8; 16], u64)>,
) -> Result<Page, ClientError> {
    let (ts, group, seq) = cursor.unwrap_or((0, [0; 16], 0));
    let want = u32::try_from(PAGE + 1).unwrap_or(u32::MAX);
    let raw = try_core(inner.engine().core(), move |c| {
        c.mentions(ts, &group, seq, want)
    })
    .await
    .map_err(|e| ClientError::Sync(e.to_string()))?
    .map_err(|e| ClientError::Sync(e.code.to_owned()))?;
    let mut read =
        decode_mentions(&raw).map_err(|e| ClientError::Sync(format!("E_CORE_DECODE: {e}")))?;
    let more = read.len() > PAGE;
    read.truncate(PAGE);
    let next = read.last().map(|r| (r.ts, r.group, r.seq));
    let channel_of: HashMap<[u8; 16], (ChannelId, Option<CommunityId>)> = inner
        .engine()
        .groups()
        .await
        .into_iter()
        .filter(|g| g.kind == 0)
        // A mention's excerpt is a stored message: none of a group that may not be shown ([`Inner::stored_access`]).
        .filter(|g| inner.stored_access(g) == crate::client::StoredAccess::Read)
        .map(|g| {
            (
                g.group_id,
                (ChannelId(g.target_id), g.community_id.map(CommunityId)),
            )
        })
        .collect();
    let rows = read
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
}
