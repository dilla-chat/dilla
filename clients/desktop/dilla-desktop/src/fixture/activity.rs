//! The activity facet of a fixture: `AppState::mentions`, the mentions inbox (`activity/*`, GPUI-only: the web client has
//! no such screen). Owned by Task 13.
//!
//! A message of the world that another person sent and that names the viewer (`@<display>`), replies to a message of
//! theirs or names `@everyone` is a mention, newest first, with what a message without a text holds. A message whose key starts with `unread-` is unread: its row has the dot, and the channel it is in counts it as a mention
//! on the rail.

use dilla_client::features::attachments::RENDERABLE_IMAGE;
use dilla_client::features::notify::{EXCERPT_CHARS, excerpt};
use dilla_client::state::unread::{MentionHolds, MentionWhy};
use dilla_client::state::{AppState, BadgeState, ChannelId, MentionRow};
use dilla_client::testing::spec::{MessageSpec, ScreenFixture};

use super::Ids;

/// Maps the facet into `state`; only the `activity/*` fixtures have one.
pub(super) fn apply(fixture: &ScreenFixture, ids: Ids<'_>, state: &mut AppState) {
    if !fixture.name.starts_with("activity/") {
        return;
    }
    // The inbox was read (an empty one says so; before the read it says nothing).
    state.mentions.loaded = true;
    let world = &fixture.world;
    let viewer = fixture.viewer.as_str();
    let Some(display) = world
        .people
        .iter()
        .find(|p| p.id == viewer)
        .map(|p| p.display.clone())
    else {
        return;
    };
    let token = format!("@{display}");
    let mut hits: Vec<_> = world
        .messages
        .iter()
        .filter(|m| m.sender != viewer)
        .filter_map(|m| {
            let own = |key: &String| {
                let mut all = world.messages.iter();
                all.any(|t| t.key == *key && t.sender == viewer)
            };
            let why = if m.body.contains(&token) {
                MentionWhy::Named
            } else if m.reply_to.as_ref().is_some_and(own) {
                MentionWhy::Reply
            } else if m.body.contains("@everyone") {
                MentionWhy::Everyone
            } else {
                return None;
            };
            Some((m, why))
        })
        .collect();
    hits.sort_by(|(a, _), (b, _)| b.ts.cmp(&a.ts).then_with(|| b.key.cmp(&a.key)));
    for (n, &(m, why)) in hits.iter().enumerate() {
        let (channel, community) = match m.channel.strip_prefix("dm/") {
            Some(dm) => (ids.dm(dm), None),
            None => {
                let server = m.channel.split('/').next().unwrap_or_default();
                (ids.channel(&m.channel), Some(ids.community(server)))
            }
        };
        let unread = m.key.starts_with("unread-");
        state.mentions.rows.push(MentionRow {
            channel,
            community,
            seq: (hits.len() - n) as u64,
            msg_id: ids.message(&m.key),
            thread_root: m.thread_of.as_deref().map(|k| ids.message(k)),
            sender: ids.user(&m.sender),
            ts: m.ts,
            unread,
            why,
            excerpt: excerpt(&m.body, EXCERPT_CHARS),
            holds: holds(m),
        });
        if unread {
            bump(state, channel);
        }
    }
}

/// What a message without a text holds.
fn holds(m: &MessageSpec) -> Option<MentionHolds> {
    let n = m.attachments.len() as u64;
    if m.poll.is_some() {
        return Some(MentionHolds::Poll);
    }
    if n == 0 || !m.body.is_empty() {
        return None;
    }
    let all = |mimes: &[&str]| {
        m.attachments
            .iter()
            .all(|a| mimes.contains(&a.mime.as_str()))
    };
    Some(if all(&["image/gif"]) {
        MentionHolds::Gifs(n)
    } else if all(&RENDERABLE_IMAGE) {
        MentionHolds::Pictures(n)
    } else {
        MentionHolds::Files(n)
    })
}

/// One more unread mention in `channel`'s badge.
fn bump(state: &mut AppState, channel: ChannelId) {
    let badge = state.unread.entry(channel).or_insert(BadgeState {
        unread: 0,
        mentions: 0,
    });
    badge.mentions += 1;
    badge.unread = badge.unread.max(badge.mentions);
}
