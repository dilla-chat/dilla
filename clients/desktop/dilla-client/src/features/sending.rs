//! Messages that no outbox holds yet. A send opens its channel first, which can wait for the connection for as long as it
//! takes, and the person's field is empty by then. Until the outbox has the message, its row is in the state
//! ([`crate::state::messages::MessagesState::sending`]), and what was typed is kept beside the drafts
//! ([`super::drafts`], `sending.<channel>.<id>`). A send that is refused before that leaves its text for whichever message field shows the
//! channel next ([`Messages::take_back`]). A client that starts turns what an earlier one left into the channel's draft. No
//! such text is ever sent by itself.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::features::attachments::Descriptor;
use crate::features::drafts::{CHANNEL, Drafts, channel_key};
use crate::features::messages::Messages;
use crate::features::notify::{EXCERPT_CHARS, excerpt};
use crate::state::messages::{Attachment, FileState, Quoted, ReplyRef, Sending};
use crate::state::{AppState, ChannelId, MessageId, TimelineItem, TimelineItemState};

/// What the keys of this area begin with.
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
    typed: Arc<str>,
    drafts: Drafts,
    returned: Returned,
    /// Whether the client ended. It gives nothing back then: what waited stays kept, and the next start has all of it in
    /// the order it was written.
    ended: Arc<dyn Fn() -> bool + Send + Sync>,
}

/// What was refused, by channel.
#[derive(Clone, Default)]
pub(crate) struct Returned(Arc<Mutex<HashMap<ChannelId, Refused>>>);

#[derive(Default)]
struct Refused {
    /// Refused, and in no field yet: by id, what was typed.
    waits: BTreeMap<u64, Arc<str>>,
    /// What the person got back, by id, as it stands before what they wrote. Messages that wait together are refused
    /// together, in any order, and are to stand in the order they were written.
    back: BTreeMap<u64, Arc<str>>,
}

impl Refused {
    /// `there` with `typed`, message `id`, put before it, or to its place among what came back.
    fn put(&mut self, id: u64, typed: Arc<str>, there: &str) -> String {
        let back = &mut self.back;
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
        back.insert(id, typed);
        before(&joined(back), rest)
    }
}

impl Returned {
    fn of(&self) -> std::sync::MutexGuard<'_, HashMap<ChannelId, Refused>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// `there` with all that waits for `channel` put before it, and its ids; `None` when nothing waits.
    fn take(
        &self,
        channel: ChannelId,
        there: impl FnOnce() -> String,
    ) -> Option<(String, Vec<u64>)> {
        let waiting = |r: &Refused| !r.waits.is_empty();
        if !self.of().get(&channel).is_some_and(waiting) {
            return None;
        }
        // Whoever reads the field may ask here too.
        let there = there();
        let mut all = self.of();
        let refused = all.get_mut(&channel)?;
        let waits = std::mem::take(&mut refused.waits);
        let ids = waits.keys().copied().collect();
        let put = |there: String, (id, typed)| refused.put(id, typed, &there);
        Some((waits.into_iter().fold(there, put), ids))
    }
}

/// `back`, oldest first, as it stands in a field.
fn joined(back: &BTreeMap<u64, Arc<str>>) -> String {
    let texts: Vec<&str> = back.values().map(AsRef::as_ref).collect();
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
    /// The channel's draft was this text: it goes in the same write.
    pub fn hold(&self, post: &Post<'_>) -> Held {
        let held = Held {
            id: next_id(),
            channel: post.channel,
            typed: post.typed.into(),
            drafts: self.inner().drafts().clone(),
            returned: self.inner().returned.clone(),
            ended: self.inner().ended(),
        };
        held.keep();
        let row = row_of(held.id, post, &self.inner().snapshot());
        self.inner().publish(move |s| s.messages.sending.push(row));
        held
    }

    /// What was refused in `channel`, put before `there`, what its field holds now: for the field to show. It is the
    /// channel's draft from here on. `None` when nothing was refused, and from an ended client.
    pub fn take_back(&self, channel: ChannelId, there: impl FnOnce() -> String) -> Option<String> {
        if self.inner().ended()() {
            return None;
        }
        give_back(
            &self.inner().returned,
            self.inner().drafts(),
            channel,
            there,
        )
    }
}

fn give_back(
    returned: &Returned,
    drafts: &Drafts,
    channel: ChannelId,
    there: impl FnOnce() -> String,
) -> Option<String> {
    let (whole, ids) = returned.take(channel, there)?;
    drafts.change(|texts| {
        texts.insert(channel_key(channel), whole.clone());
        for id in ids {
            texts.remove(&key(channel, id));
        }
    });
    Some(whole)
}

fn key(channel: ChannelId, id: u64) -> String {
    format!("{PREFIX}{}.{id:016x}", channel.hex())
}

fn row_of(id: u64, post: &Post<'_>, state: &AppState) -> Sending {
    let answered = post.reply.map(|to| {
        let timeline = state.timelines.get(&post.channel);
        let there = timeline.and_then(|t| t.items.iter().find(|i| i.msg_id == Some(to)));
        ReplyRef {
            msg_id: to,
            state: if there.is_some() {
                Quoted::Shown
            } else {
                Quoted::Missing
            },
            sender_user: there.and_then(|i| i.sender_user),
            excerpt: there.map_or_else(String::new, |i| excerpt(&i.body, EXCERPT_CHARS)),
            seq: there.and_then(|i| i.seq),
        }
    });
    let files = post.files.iter().zip(0..).map(|(file, index)| Attachment {
        index,
        size: file.size,
        mime: file.mime.clone(),
        name: file.name.clone(),
        state: FileState::Present,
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
    /// Whether there is text to give back (a message can be files alone).
    fn has_text(&self) -> bool {
        !self.typed.trim().is_empty()
    }

    fn keep(&self) {
        self.drafts.change(|texts| {
            if self.has_text() {
                texts.insert(key(self.channel, self.id), (*self.typed).into());
            }
            texts.remove(&channel_key(self.channel));
        });
    }

    /// Starts the send of this message: `send` spawns it on this thread. Once it is queued nothing is held any more; if it
    /// is refused before that, what was typed waits for [`Messages::take_back`].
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

    pub fn channel(&self) -> ChannelId {
        self.channel
    }

    pub fn typed(&self) -> &str {
        &self.typed
    }

    /// What there is to copy of a refused message: with it all else that waits for its channel, which may be gone, and
    /// then no field shows any of it.
    pub fn unsent(&self) -> String {
        let all = self.returned.of();
        let waits = all.get(&self.channel).map(|r| &r.waits);
        let waits = waits.filter(|w| w.contains_key(&self.id));
        waits.map_or_else(|| self.typed.to_string(), joined)
    }

    /// The outbox has the message.
    pub(crate) fn queued(&self) {
        self.drafts.set(key(self.channel, self.id), "");
    }

    /// Takes the row away: the message's own pending row is there, or it was refused.
    pub(crate) fn unshow(&self, state: &mut AppState) {
        state.messages.sending.retain(|s| s.id != self.id);
    }

    /// The send was refused before the outbox had the message. An ended client leaves its text to the next start.
    pub(crate) fn refused(&self) {
        if self.comes_back() {
            let mut all = self.returned.of();
            let waits = &mut all.entry(self.channel).or_default().waits;
            waits.insert(self.id, self.typed.clone());
        }
    }

    /// Whether a refusal gives text back to the message field.
    pub fn comes_back(&self) -> bool {
        self.has_text() && !(self.ended)()
    }
}

/// `typed` put before what is in a field or a draft.
pub(super) fn before(typed: &str, draft: &str) -> String {
    if draft.trim().is_empty() {
        typed.to_owned()
    } else {
        format!("{typed}\n\n{draft}")
    }
}

/// The channel (hex) and the id that the key `key` of this area names.
pub fn place(key: &str) -> Option<(&str, u64)> {
    let (channel, id) = key.strip_prefix(PREFIX)?.split_once('.')?;
    Some((channel, u64::from_str_radix(id, 16).ok()?))
}

/// What an earlier client of this instance could not queue becomes the drafts of its channels, oldest first, in one write.
pub(crate) fn restore(drafts: &Drafts) {
    let mut kept = drafts.all();
    kept.retain(|(key, _)| key.starts_with(PREFIX));
    if kept.is_empty() {
        return;
    }
    // The newest first: each is put before what is there.
    kept.sort_by(|a, b| b.0.cmp(&a.0));
    drafts.change(|texts| {
        for (key, typed) in &kept {
            let Some((channel, _)) = place(key) else {
                continue;
            };
            let there = texts.entry(format!("{CHANNEL}{channel}")).or_default();
            *there = before(typed, there);
            texts.remove(key);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use super::*;

    /// Refused in any order, they stand as they were written, before what was typed since.
    #[test]
    fn what_was_refused_comes_back_in_order() {
        let mut refused = Refused::default();
        let mut put = |id, typed: &str, there: &str| refused.put(id, typed.into(), there);
        let field = put(5, "second", "since");
        let field = put(3, "first", &field);
        let field = put(6, "last", &field);
        assert_eq!(field, "first\n\nsecond\n\nlast\n\nsince");
        // The person sent it or changed it: the next one stands before all.
        assert_eq!(put(7, "third", "new"), "third\n\nnew");
        assert_eq!(put(9, "fourth", ""), "fourth");
        let field = put(8, "fifth", "fourth more");
        assert_eq!(field, "fifth\n\nfourth more");
    }

    /// One client's messages over texts in memory.
    #[derive(Default)]
    struct Desk {
        drafts: Drafts,
        returned: Returned,
        over: Arc<AtomicBool>,
    }

    impl Desk {
        fn hold(&self, channel: ChannelId, typed: &str) -> Held {
            let over = self.over.clone();
            let held = Held {
                id: next_id(),
                channel,
                typed: typed.into(),
                drafts: self.drafts.clone(),
                returned: self.returned.clone(),
                ended: Arc::new(move || over.load(Ordering::Acquire)),
            };
            held.keep();
            held
        }

        fn take_back(&self, channel: ChannelId, there: &str) -> Option<String> {
            give_back(&self.returned, &self.drafts, channel, || there.to_owned())
        }

        fn draft(&self, channel: ChannelId) -> Option<String> {
            self.drafts.get(&channel_key(channel))
        }

        fn kept(&self) -> Vec<String> {
            let all = self.drafts.all().into_iter();
            let kept = all.filter(|(key, _)| key.starts_with(PREFIX));
            kept.map(|(_, typed)| typed).collect()
        }
    }

    /// Every notice of a refusal copies all that waits for the channel; once a field took it, the message's own text.
    #[test]
    fn a_copy_has_all_that_waits_for_the_channel() {
        let desk = Desk::default();
        let (a, b) = (ChannelId([0xa1; 16]), ChannelId([0xb2; 16]));
        let held = [desk.hold(a, "first"), desk.hold(a, "second")];
        let other = desk.hold(b, "elsewhere");
        for held in held.iter().rev().chain([&other]) {
            held.refused();
        }
        for held in &held {
            assert_eq!(held.unsent(), "first\n\nsecond");
        }
        assert_eq!(other.unsent(), "elsewhere");
        desk.take_back(a, "").expect("both");
        assert_eq!(held[1].unsent(), "second");
    }

    /// The field may ask for what comes back while it is read.
    #[test]
    fn the_field_is_read_without_the_lock() {
        let desk = Desk::default();
        let a = ChannelId([0xa1; 16]);
        desk.hold(a, "typed").refused();
        let there = || {
            assert!(desk.returned.0.try_lock().is_ok());
            "since".to_owned()
        };
        let whole = give_back(&desk.returned, &desk.drafts, a, there);
        assert_eq!(whole.as_deref(), Some("typed\n\nsince"));
    }

    #[test]
    fn what_was_never_queued_becomes_the_draft_oldest_first() {
        let desk = Desk::default();
        let (a, b) = (ChannelId([0xa1; 16]), ChannelId([0xb2; 16]));
        let (_first, sent, third) = (
            desk.hold(a, "first"),
            desk.hold(a, "sent"),
            desk.hold(a, "third"),
        );
        desk.drafts.set_channel(a, "half a thought");
        let other = desk.hold(b, "elsewhere");
        sent.queued();

        // Two that were refused with no field to show them, and a third once a field has them.
        let (more, late) = (desk.hold(b, "and more"), desk.hold(b, "late"));
        assert_eq!(desk.take_back(b, "since"), None, "nothing is refused yet");
        more.refused();
        other.refused();
        assert_eq!(desk.kept().len(), 5, "kept until a field has it");
        let field = desk.take_back(b, "since").unwrap();
        assert_eq!(field, "elsewhere\n\nand more\n\nsince");
        assert_eq!(desk.draft(b), Some(field.clone()));
        assert_eq!(desk.take_back(b, &field), None, "once");
        late.refused();
        let field = desk.take_back(b, &field).unwrap();
        assert_eq!(field, "elsewhere\n\nand more\n\nlate\n\nsince");
        assert_eq!(desk.draft(a).as_deref(), Some("half a thought"));

        // The client ends, and refuses one of two that wait: it stays with the other.
        desk.over.store(true, Ordering::Release);
        third.refused();
        assert!(!third.comes_back());
        assert_eq!(desk.take_back(a, "since"), None);

        restore(&desk.drafts);
        let all = Some("first\n\nthird\n\nhalf a thought");
        assert_eq!(desk.draft(a).as_deref(), all);
        restore(&desk.drafts);
        assert_eq!(desk.draft(a).as_deref(), all, "once");
        assert_eq!(desk.kept(), Vec::<String>::new());
    }

    /// At no moment is the text kept neither as the draft nor as a message that waits: both change in one write.
    #[test]
    fn the_draft_goes_in_the_write_that_keeps_the_message() {
        let desk = Desk::default();
        let a = ChannelId([0xa1; 16]);
        desk.drafts.set_channel(a, "typed");
        let before = desk.drafts.changes();
        let _held = desk.hold(a, "typed");
        assert_eq!(desk.drafts.changes(), before + 1);
        assert_eq!((desk.draft(a), desk.kept()), (None, vec!["typed".into()]));
        // Files alone: nothing to keep.
        let files = desk.hold(a, " ");
        assert!(!files.comes_back());
        assert_eq!(desk.kept().len(), 1);
    }
}
