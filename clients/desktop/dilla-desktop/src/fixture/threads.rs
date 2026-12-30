//! The threads facet of a fixture: `AppState::threads`, from `MessageSpec::thread_of`. Owned by Task 11; no other file maps it.
//!
//! A message with `thread_of` is a reply in that message's thread: the channel's timeline does not list it (the core keeps
//! thread replies out of it), the thread holds it, and its root carries the count and the time of the last reply, which the
//! chip under the root shows. `reply_to` needs nothing here: the timeline's items carry their [`ReplyRef`].
//!
//! [`ReplyRef`]: dilla_client::state::messages::ReplyRef

use std::collections::{HashMap, HashSet};

use dilla_client::features::notify::{EXCERPT_CHARS, excerpt};
use dilla_client::features::threads::THREAD_PAGE;
use dilla_client::state::threads::{ThreadData, ThreadListEntry, ThreadSummary};
use dilla_client::state::{AppState, DividerKey, TimelineItemState};
use dilla_client::testing::spec::WorldSpec;

/// Maps the facet into `state`: every channel timeline loses its thread replies, and `threads` gains one thread per root
/// (every one of the world, read as an open pane would) with the root's summary.
pub(super) fn apply(world: &WorldSpec, _viewer: &str, state: &mut AppState) {
    let replies: HashSet<&str> = world
        .messages
        .iter()
        .filter(|m| m.thread_of.is_some())
        .map(|m| m.key.as_str())
        .collect();
    if replies.is_empty() {
        return;
    }
    let mut summaries = HashMap::new();
    let mut lists: HashMap<_, Vec<ThreadListEntry>> = HashMap::new();
    let mut threads = HashMap::new();
    let mut dividers = Vec::new();
    for (channel, timeline) in &mut state.timelines {
        let (held, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut timeline.items)
            .into_iter()
            .partition(|i| replies.contains(i.key.as_str()));
        timeline.items = kept;
        let mut by_root: HashMap<&str, Vec<_>> = HashMap::new();
        for spec in world.messages.iter().filter(|m| m.thread_of.is_some()) {
            if let Some(item) = held.iter().find(|i| i.key == spec.key) {
                by_root
                    .entry(spec.thread_of.as_deref().unwrap_or_default())
                    .or_default()
                    .push(item.clone());
            }
        }
        for (root_key, mut items) in by_root {
            let Some(root) = timeline.items.iter().find(|i| i.key == root_key).cloned() else {
                continue;
            };
            let Some(root_id) = root.msg_id else { continue };
            items.sort_by_key(|i| i.ts);
            let count = u32::try_from(items.len()).unwrap_or(u32::MAX);
            let last_ts = items.last().map_or(0, |i| i.ts);
            // The thread's read marker as its pane would open with it: the replies of others after it are the unread count
            // the thread's chip and header show, and the divider sits before the first.
            let marker = world
                .read
                .iter()
                .find(|r| r.thread.as_deref() == Some(root_key))
                .and_then(|r| items.iter().find(|i| i.key == r.after))
                .and_then(|i| i.seq);
            let unread = marker.map_or(0, |m| {
                let n = items
                    .iter()
                    .filter(|i| {
                        i.state == TimelineItemState::Ok && !i.own && i.seq.is_some_and(|s| s > m)
                    })
                    .count();
                u32::try_from(n).unwrap_or(u32::MAX)
            });
            if let Some(m) = marker {
                dividers.push((
                    DividerKey {
                        channel: *channel,
                        thread: Some(root_id),
                    },
                    m,
                ));
            }
            // The open thread's first read is the newest page, with more before it once the read filled the page
            // (threads.ts `THREAD_PAGE`), as the channel's own page above.
            let page = THREAD_PAGE as usize;
            let has_earlier = items.len() >= page;
            items.drain(..items.len().saturating_sub(page));
            summaries
                .entry(*channel)
                .or_insert_with(HashMap::new)
                .insert(
                    root_id,
                    ThreadSummary {
                        count,
                        last_ts,
                        unread,
                        mentions: 0,
                    },
                );
            // The channel's thread list: the core's `threads`, its excerpt empty for a deleted root.
            lists.entry(*channel).or_default().push(ThreadListEntry {
                root: root_id,
                count,
                last_ts: i64::try_from(last_ts).unwrap_or(i64::MAX),
                excerpt: if root.state == TimelineItemState::Ok {
                    excerpt(&root.body, EXCERPT_CHARS)
                } else {
                    String::new()
                },
            });
            threads.insert(
                root_id,
                ThreadData {
                    channel: *channel,
                    root: Some(root),
                    replies: items,
                    has_earlier,
                    count,
                },
            );
        }
    }
    // Latest reply first, as the core lists them.
    for list in lists.values_mut() {
        list.sort_by_key(|e| std::cmp::Reverse(e.last_ts));
    }
    state.threads.list = lists;
    state.dividers.extend(dividers);
    state.threads.summaries = summaries;
    state.threads.threads = threads;
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::fixture::{Fixture, FixtureScreen};

    /// A world with a thread: the root keeps its place in the channel, the replies are the thread's, and the root's chip
    /// reads the count and the last reply's time.
    #[test]
    fn replies_leave_the_channel_and_the_root_carries_their_count() {
        let text = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../parity/fixtures/shell/channel-view.json"),
        )
        .unwrap();
        // Make the last two messages replies in the thread of the first.
        let mut spec: serde_json::Value = serde_json::from_str(&text).unwrap();
        let messages = spec["world"]["messages"].as_array_mut().unwrap();
        let root = messages[0]["key"].as_str().unwrap().to_owned();
        let n = messages.len();
        for m in &mut messages[n - 2..] {
            m["thread_of"] = serde_json::Value::String(root.clone());
        }
        let last_ts = messages[n - 1]["ts"].as_u64().unwrap();
        let f = Fixture::parse(&spec.to_string(), None).unwrap();
        let FixtureScreen::Shell { channel } = f.screen else {
            panic!("shell")
        };
        let timeline = &f.state.timelines[&channel];
        assert_eq!(
            timeline.items.len(),
            n - 2,
            "the replies are not rows of the channel"
        );
        let root_id = timeline.items[0].msg_id.unwrap();
        let summary = f.state.threads.summary(channel, root_id).unwrap();
        assert_eq!((summary.count, summary.last_ts), (2, last_ts));
        let data = &f.state.threads.threads[&root_id];
        assert_eq!(data.replies.len(), 2);
        assert_eq!(data.root.as_ref().unwrap().key, timeline.items[0].key);
        assert!(data.replies[0].ts <= data.replies[1].ts);
        assert!(!data.has_earlier, "two replies fill no page");
    }

    /// A thread that fills the page keeps its newest page and says there are older replies (`thread-earlier` fixture).
    #[test]
    fn a_full_thread_holds_its_newest_page_and_has_earlier() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../parity/fixtures/threads/thread-earlier.json");
        let f = Fixture::parse(&std::fs::read_to_string(&path).unwrap(), None).unwrap();
        let data = f.state.threads.threads.values().next().expect("a thread");
        assert!(data.has_earlier);
        assert_eq!(data.replies.len(), 200);
        assert_eq!(data.count, 201);
    }
}
