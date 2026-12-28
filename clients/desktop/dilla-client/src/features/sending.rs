//! Messages that no outbox holds yet. A send opens its channel first, which can wait for the connection for as long as it
//! takes, and the person's field is empty by then. Until the outbox has the message, its row is in the state
//! ([`crate::state::messages::MessagesState::sending`]), and what was typed is in the prefs beside the drafts
//! (`sending.<channel>.<id>`). A client that starts turns what an earlier one left there into the channel's draft; it is
//! never sent by itself.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::features::attachments::Descriptor;
use crate::features::messages::Messages;
use crate::prefs::Prefs;
use crate::state::messages::{Attachment, ReplyRef, Sending};
use crate::state::{AppState, ChannelId, MessageId, TimelineItem, TimelineItemState};

/// The prefs keys of this area.
pub const PREFIX: &str = "sending.";

/// What the key of a held message's row begins with (no other row's does).
const ROW: &str = "w";

/// Whether `key` is that of a held message's row.
pub fn is_row(key: &str) -> bool {
    key.starts_with(ROW)
}

/// A message as the person sends it.
pub struct Post<'a> {
    pub channel: ChannelId,
    /// What stood in the field: names, not tokens.
    pub typed: &'a str,
    /// What is posted.
    pub body: &'a str,
    pub files: &'a [Descriptor],
    pub reply: Option<MessageId>,
}

/// A message held until its send is queued ([`Messages::hold`]).
#[derive(Clone)]
pub struct Held {
    id: u64,
    channel: ChannelId,
    prefs: Prefs,
    returned: Returned,
    /// Whether the client ended. It gives nothing back then: what waited stays kept, and the next start has all of it in
    /// the order it was written.
    ended: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// By channel, what the person got back, by id, as it stands before what they wrote. Messages that wait together are
/// refused together, in any order, and are to stand in the order they were written.
#[derive(Clone, Default)]
pub(crate) struct Returned(Arc<Mutex<HashMap<ChannelId, BTreeMap<u64, String>>>>);

impl Returned {
    /// `there` with `typed`, message `id` of `channel`, put before it, or to its place among what came back.
    fn put(&self, channel: ChannelId, id: u64, typed: &str, there: &str) -> String {
        let mut all = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let back = all.entry(channel).or_default();
        // The person sent or changed what came back: it is theirs now.
        let rest = there.strip_prefix(&joined(back));
        let rest = rest.and_then(|r| {
            if r.is_empty() {
                Some(r)
            } else {
                r.strip_prefix("\n\n")
            }
        });
        if rest.is_none() {
            back.clear();
        }
        let rest = rest.unwrap_or(there);
        back.insert(id, typed.to_owned());
        before(&joined(back), rest)
    }
}

/// `back`, oldest first, as it stands in a field.
fn joined(back: &BTreeMap<u64, String>) -> String {
    let texts: Vec<_> = back.values().map(String::as_str).collect();
    texts.join("\n\n")
}

thread_local! {
    /// The message whose send [`Held::run`] is starting.
    static STARTING: RefCell<Option<Held>> = const { RefCell::new(None) };
}

/// What [`Held::run`] is starting on this thread: a send takes it as it is spawned.
pub(crate) fn starting() -> Option<Held> {
    STARTING.with_borrow(Clone::clone)
}

/// Ids in the order of the sends, also across a restart.
fn next_id() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
    let next = |last: u64| Some(now.max(last + 1));
    let last = LAST.try_update(Ordering::AcqRel, Ordering::Acquire, next);
    now.max(last.unwrap_or(0) + 1)
}

impl Messages {
    /// Shows `post` as a message that waits, and keeps what was typed, until the send that [`Held::run`] starts is queued.
    pub fn hold(&self, post: &Post<'_>) -> Held {
        let held = Held {
            id: next_id(),
            channel: post.channel,
            prefs: self.inner().prefs().clone(),
            returned: self.inner().returned.clone(),
            ended: self.inner().ended(),
        };
        if !post.typed.trim().is_empty() {
            let _ = held.prefs.set(&held.key(), &post.typed);
        }
        let row = row_of(held.id, post, &self.inner().snapshot());
        self.inner().publish(move |s| s.messages.sending.push(row));
        held
    }
}

fn row_of(id: u64, post: &Post<'_>, state: &AppState) -> Sending {
    let answered = post.reply.map(|to| {
        let timeline = state.timelines.get(&post.channel);
        let there = timeline.and_then(|t| t.items.iter().find(|i| i.msg_id == Some(to)));
        ReplyRef {
            msg_id: to,
            state: u8::from(there.is_none()),
            sender_user: there.and_then(|i| i.sender_user),
            excerpt: there.map_or_else(String::new, |i| i.body.clone()),
            seq: there.and_then(|i| i.seq),
        }
    });
    let files = post.files.iter().zip(0..).map(|(file, index)| Attachment {
        index,
        size: file.size,
        mime: file.mime.clone(),
        name: file.name.clone(),
    });
    let item = TimelineItem {
        key: format!("{ROW}{id}"),
        state: TimelineItemState::Pending,
        reason: String::new(),
        sender_user: state.account.user_id,
        sender_device: state.account.device_id,
        own: true,
        bot: false,
        ts: id / 1000,
        body: post.body.to_owned(),
        msg_id: None,
        seq: None,
        edited: false,
        reply: answered,
        reactions: Vec::new(),
        pinned: false,
        attachments: files.collect(),
        mention: false,
        actions: Vec::new(),
        provenance: Default::default(),
        previews: Vec::new(),
    };
    Sending {
        id,
        channel: post.channel,
        item,
    }
}

impl Held {
    fn key(&self) -> String {
        format!("{PREFIX}{}.{:016x}", self.channel.hex(), self.id)
    }

    /// Starts the send of this message: `send` spawns it on this thread. Once it is queued nothing is held any more; if it
    /// is refused before that, what was typed stays kept for [`Held::typed_before`] or [`Held::into_draft`].
    pub fn run<T>(&self, send: impl FnOnce() -> T) -> T {
        /// Clears the mark, also when `send` unwinds.
        struct Clear;
        impl Drop for Clear {
            fn drop(&mut self) {
                STARTING.take();
            }
        }
        let _clear = Clear;
        STARTING.set(Some(self.clone()));
        send()
    }

    /// The outbox has the message.
    pub(crate) fn queued(&self) {
        let _ = self.prefs.remove(&self.key());
    }

    /// Takes the row away: the message's own pending row is there, or it was refused.
    pub(crate) fn unshow(&self, state: &mut AppState) {
        state.messages.sending.retain(|s| s.id != self.id);
    }

    pub fn channel(&self) -> ChannelId {
        self.channel
    }

    /// What was typed, while it is kept, put before `there`, what the person has written since. `None` from an ended client.
    pub fn typed_before(&self, there: &str) -> Option<String> {
        if (self.ended)() {
            return None;
        }
        let typed: String = self.prefs.get(&self.key())?;
        Some(self.returned.put(self.channel, self.id, &typed, there))
    }

    /// The caller has put what was typed where it is kept.
    pub fn returned(&self) {
        self.queued();
    }

    /// Puts what was typed before its channel's draft; an ended client leaves that to the next start.
    pub fn into_draft(&self) {
        if (self.ended)() {
            return;
        }
        let (own, put) = (self.key(), &self.returned);
        to_drafts(
            &self.prefs,
            |key| key == own,
            |typed, there| put.put(self.channel, self.id, typed, there),
        );
    }
}

/// What an earlier client of this instance could not queue becomes the drafts of its channels.
pub(crate) fn restore(prefs: &Prefs) {
    to_drafts(prefs, |key| key.starts_with(PREFIX), before);
}

/// `typed` put before what is in a field or a draft.
fn before(typed: &str, draft: &str) -> String {
    if draft.trim().is_empty() {
        typed.to_owned()
    } else {
        format!("{typed}\n\n{draft}")
    }
}

/// The channel (hex) and the id that the prefs key `key` of this area names.
pub fn place(key: &str) -> Option<(&str, u64)> {
    let (channel, id) = key.strip_prefix(PREFIX)?.split_once('.')?;
    Some((channel, u64::from_str_radix(id, 16).ok()?))
}

/// Moves the kept texts whose key is `chosen` into the drafts, oldest first, in one write; `put` puts one to a draft.
fn to_drafts(prefs: &Prefs, chosen: impl Fn(&str) -> bool, put: impl Fn(&str, &str) -> String) {
    let mut kept: Vec<_> = prefs.text_values();
    kept.retain(|(key, _)| chosen(key));
    if kept.is_empty() {
        return;
    }
    // The newest first: each is put before what is there.
    kept.sort_by(|a, b| b.0.cmp(&a.0));
    let moved = prefs.update(|map| {
        for (key, typed) in &kept {
            let Some((channel, _)) = place(key) else {
                continue;
            };
            let draft = format!("drafts.{channel}");
            let there = map.get(&draft).and_then(|v| v.as_str()).unwrap_or_default();
            let whole = put(typed, there);
            map.insert(draft, whole.into());
            map.remove(key);
        }
    });
    if moved.is_err() {
        log::warn!("sending: unsent text could not be moved to its drafts");
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    /// Refused in any order, they stand as they were written, before what was typed since.
    #[test]
    fn what_was_refused_comes_back_in_order() {
        let (returned, channel) = (Returned::default(), ChannelId([1; 16]));
        let field = returned.put(channel, 5, "second", "since");
        let field = returned.put(channel, 3, "first", &field);
        let field = returned.put(channel, 6, "last", &field);
        assert_eq!(field, "first\n\nsecond\n\nlast\n\nsince");
        // The person sent it or changed it: the next one stands before all.
        assert_eq!(returned.put(channel, 7, "third", "new"), "third\n\nnew");
        assert_eq!(returned.put(channel, 9, "fourth", ""), "fourth");
        let field = returned.put(channel, 8, "fifth", "fourth more");
        assert_eq!(field, "fifth\n\nfourth more");
    }

    #[test]
    fn what_was_never_queued_becomes_the_draft_oldest_first() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Prefs::instance(dir.path());
        let (a, b) = (ChannelId([0xa1; 16]), ChannelId([0xb2; 16]));
        let returned = Returned::default();
        let over = Arc::new(AtomicBool::new(false));
        let hold = |channel, typed: &str| {
            let id = next_id();
            let prefs = prefs.clone();
            let returned = returned.clone();
            let over = over.clone();
            let held = Held {
                id,
                channel,
                prefs,
                returned,
                ended: Arc::new(move || over.load(Ordering::Acquire)),
            };
            held.prefs.set(&held.key(), &typed).unwrap();
            held
        };
        let draft = |c: ChannelId| prefs.get::<String>(&format!("drafts.{}", c.hex()));
        prefs
            .set(&format!("drafts.{}", a.hex()), &"half a thought")
            .unwrap();
        let (_first, sent, third) = (hold(a, "first"), hold(a, "sent"), hold(a, "third"));
        let other = hold(b, "elsewhere");
        sent.queued();
        assert_eq!(sent.typed_before("since"), None);

        // Two that were refused, one after the other.
        let more = hold(b, "and more");
        other.into_draft();
        assert_eq!(draft(b).as_deref(), Some("elsewhere"));
        more.into_draft();
        assert_eq!(draft(b).as_deref(), Some("elsewhere\n\nand more"));
        assert_eq!(draft(a).as_deref(), Some("half a thought"));

        // The client ends, and refuses one of two that wait: it stays with the other.
        over.store(true, Ordering::Release);
        third.into_draft();
        assert_eq!(third.typed_before("since"), None);
        assert_eq!(draft(a).as_deref(), Some("half a thought"));

        restore(&prefs);
        let all = Some("first\n\nthird\n\nhalf a thought");
        assert_eq!(draft(a).as_deref(), all);
        restore(&prefs);
        assert_eq!(draft(a).as_deref(), all, "once");
        let mut keys = prefs.text_values().into_iter().map(|(key, _)| key);
        assert!(keys.all(|key| !key.starts_with(PREFIX)));
    }
}
