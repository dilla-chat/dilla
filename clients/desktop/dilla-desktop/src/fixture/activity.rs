//! The activity facet of a fixture: `AppState::mentions`, the mentions inbox (`activity/*`, GPUI-only: the web client has
//! no such screen). Owned by Task 13.
//!
//! A message of the world that another person sent and that names the viewer (`@<display>`) is a mention, newest first. A
//! message whose key starts with `unread-` is unread: its row has the dot, and the channel it is in counts it as a mention
//! on the rail.

use dilla_client::state::{AppState, BadgeState, ChannelId, MentionRow};
use dilla_client::testing::spec::ScreenFixture;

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
        .filter(|m| m.sender != viewer && m.body.contains(&token))
        .collect();
    hits.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| b.key.cmp(&a.key)));
    for (n, m) in hits.iter().enumerate() {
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
            excerpt: m.body.clone(),
        });
        if unread {
            bump(state, channel);
        }
    }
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
