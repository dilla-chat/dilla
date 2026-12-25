//! `in:#channel` in the palette's text: a search of one channel's messages. Pure, but for the state it reads the channels
//! from.

use dilla_client::features::roles::{perm, viewer_channel_bits};
use dilla_client::state::{AppState, ChannelId, CommunityId};

/// What starts the token; its letters match in either case.
const TOKEN: &str = "in:#";

/// The channel `input` names with `in:#name`, and the rest of the text (trimmed), which is what to search for.
///
/// The token stands anywhere in the text, after a space or at the start, and its name ends at a space or at the end. The
/// name is a channel's whole name, compared in lower case; of a name and a longer one it starts (a name made elsewhere may
/// have spaces), the longer. Of two channels with one name, the first of `channels`. A token that names none of them, and
/// every token after the first that does, stays in the text.
pub(super) fn parse_scope(
    input: &str,
    channels: &[(ChannelId, &str)],
) -> (Option<ChannelId>, String) {
    let starts = input.char_indices().filter(|(at, _)| {
        let word = input[..*at]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        word && input[*at..]
            .get(..TOKEN.len())
            .is_some_and(|t| t.eq_ignore_ascii_case(TOKEN))
    });
    let mut names = None;
    for (at, _) in starts {
        let names = names.get_or_insert_with(|| {
            let lower = channels.iter().map(|(id, name)| (*id, name.to_lowercase()));
            lower.collect::<Vec<_>>()
        });
        let tail = &input[at + TOKEN.len()..];
        if let Some((channel, end)) = named(tail, names) {
            let (before, after) = (input[..at].trim(), tail[end..].trim());
            let space = if before.is_empty() || after.is_empty() {
                ""
            } else {
                " "
            };
            return (Some(channel), format!("{before}{space}{after}"));
        }
    }
    (None, input.trim().to_owned())
}

/// The channel whose whole name (`names`, in lower case) `tail` starts with, up to a space or the end, and where the name
/// ends. The longest such name.
fn named(tail: &str, names: &[(ChannelId, String)]) -> Option<(ChannelId, usize)> {
    // No longer text can be one of the names, so pasted text is not compared to its end. Lower case is never less than a
    // third of the text's bytes.
    let longest = 3 * names.iter().map(|(_, n)| n.len()).max()?;
    let ends = tail
        .char_indices()
        .filter(|(_, c)| c.is_whitespace())
        .map(|(at, _)| at)
        .chain([tail.len()])
        .take_while(|end| *end <= longest);
    let mut found = None;
    for end in ends {
        let typed = tail[..end].to_lowercase();
        if let Some((id, _)) = names.iter().find(|(_, n)| !n.is_empty() && *n == typed) {
            found = Some((*id, end));
        }
    }
    found
}

/// The text channels a token may name: those of the person's own list, not one they are known not to see. The `open` one
/// comes first (Ctrl+F writes its name, so the name means it), then the open server's, then the others, each in the
/// channel list's order.
pub(super) fn channels(
    state: &AppState,
    community: Option<CommunityId>,
    open: Option<ChannelId>,
) -> Vec<(ChannelId, &str)> {
    let mut listed: Vec<_> = state
        .channels
        .iter()
        .filter(|c| c.kind == 0)
        .filter(|c| {
            viewer_channel_bits(state, c.id).is_none_or(|b| b & u64::from(perm::VIEW_CHANNEL) != 0)
        })
        .collect();
    listed.sort_by_key(|c| {
        (
            Some(c.id) != open,
            Some(c.community_id) != community,
            c.position,
            c.id,
        )
    });
    listed.iter().map(|c| (c.id, c.name.as_str())).collect()
}

/// What Ctrl+F writes for the `open` conversation: its token and a space. `None` where a token cannot name it (a direct
/// message, a voice channel).
pub(super) fn token_of(
    state: &AppState,
    community: Option<CommunityId>,
    open: ChannelId,
) -> Option<String> {
    let channels = channels(state, community, Some(open));
    let (_, name) = channels.iter().find(|(id, _)| *id == open)?;
    let token = format!("{TOKEN}{name} ");
    (parse_scope(&token, &channels) == (Some(open), String::new())).then_some(token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::{Channel, ChannelGroupState};

    fn id(n: u8) -> ChannelId {
        ChannelId([n; 16])
    }

    #[test]
    fn a_token_names_one_channel_and_the_rest_is_the_query() {
        let channels = [
            (id(1), "general"),
            (id(2), "gen"),
            (id(3), "raid-2024"),
            (id(4), "general"),
            (id(5), "Übung"),
            (id(6), "gen two"),
        ];
        for (input, scope, text) in [
            // First, last, in the middle, alone.
            ("in:#general rope", Some(1), "rope"),
            ("rope in:#general", Some(1), "rope"),
            ("a  in:#general  rope", Some(1), "a rope"),
            ("in:#general ", Some(1), ""),
            // Either case, in the token and in the name.
            ("IN:#GENERAL Rope", Some(1), "Rope"),
            ("in:#übung rope", Some(5), "rope"),
            // A dash and digits.
            ("in:#raid-2024 rope", Some(3), "rope"),
            // The whole name only; with a space in it too.
            ("in:#gen rope", Some(2), "rope"),
            ("in:#gene rope", None, "in:#gene rope"),
            ("in:#general, rope", None, "in:#general, rope"),
            ("in:#gen two rope", Some(6), "rope"),
            ("in:#gen twofold", Some(2), "twofold"),
            // Ordinary text.
            ("in:#nowhere rope", None, "in:#nowhere rope"),
            ("in:general rope", None, "in:general rope"),
            ("in:# general", None, "in:# general"),
            ("in: #general", None, "in: #general"),
            ("plain:in:#general", None, "plain:in:#general"),
            ("  rope ", None, "rope"),
            ("", None, ""),
            // The first token that names a channel; a later one is text.
            ("in:#gen in:#general rope", Some(2), "in:#general rope"),
            ("in:#nowhere in:#gen rope", Some(2), "in:#nowhere rope"),
        ] {
            assert_eq!(
                parse_scope(input, &channels),
                (scope.map(id), text.to_owned()),
                "{input:?}"
            );
        }
    }

    fn channel(n: u8, community: u8, name: &str, kind: u8) -> Channel {
        Channel {
            id: id(n),
            community_id: CommunityId([community; 16]),
            kind,
            mode: 0,
            name: name.into(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        }
    }

    /// Two channels of one name: the open one, else the open server's, else the list's first. A voice channel and a
    /// category have no messages to search.
    #[test]
    fn the_open_servers_channel_has_the_name_first() {
        let state = AppState {
            channels: vec![
                channel(1, 1, "general", 0),
                channel(2, 2, "general", 0),
                channel(3, 2, "general", 0),
                channel(4, 2, "harbour", 1),
                channel(5, 2, "raids", 2),
            ],
            ..AppState::default()
        };
        let named = |community: Option<u8>, open: Option<u8>| {
            let community = community.map(|c| CommunityId([c; 16]));
            parse_scope("in:#general", &channels(&state, community, open.map(id))).0
        };
        assert_eq!(named(None, None), Some(id(1)));
        assert_eq!(named(Some(2), None), Some(id(2)));
        assert_eq!(named(Some(2), Some(3)), Some(id(3)));
        let of = |open| token_of(&state, Some(CommunityId([2; 16])), id(open));
        assert_eq!(of(3).as_deref(), Some("in:#general "));
        assert_eq!(of(4), None, "a voice channel");
        assert_eq!(of(9), None, "a direct message is in no channel list");
    }

    /// A channel the person is known not to see is no candidate: its name is ordinary text.
    #[test]
    fn a_channel_the_person_cannot_see_is_no_scope() {
        use dilla_client::state::members::Member;
        use dilla_client::state::roles::{CommunityAccess, RoleSummary};
        use dilla_client::state::{Community, UserId};
        use std::collections::HashMap;
        let community = CommunityId([1; 16]);
        let mut state = AppState {
            channels: vec![channel(1, 1, "vault", 0)],
            communities: vec![Community {
                id: community,
                name: "Midgard".into(),
                owner: UserId([9; 16]),
                policy_version: 0,
            }],
            ..AppState::default()
        };
        let seen = |s: &AppState| channels(s, Some(community), None).len();
        state.account.user_id = Some(UserId([9; 16]));
        assert_eq!(viewer_channel_bits(&state, id(1)).map(|b| b & 1), Some(1));
        assert_eq!(seen(&state), 1, "the owner sees it");
        state.account.user_id = Some(UserId([2; 16]));
        assert_eq!(viewer_channel_bits(&state, id(1)), None);
        assert_eq!(seen(&state), 1, "not known yet: listed, so a candidate");
        let everyone = [7u8; 16];
        state.roles.access.insert(
            community,
            CommunityAccess {
                loaded: true,
                everyone_id: Some(everyone),
                ..CommunityAccess::default()
            },
        );
        state.roles.overwrites.insert(community, HashMap::new());
        state.members.insert(
            community,
            vec![Member {
                user_id: UserId([2; 16]),
                username: "ada".into(),
                display: String::new(),
                kind: 0,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            }],
        );
        for (allow, candidates) in [(perm::VIEW_CHANNEL, 1), (0, 0)] {
            let role = RoleSummary {
                id: everyone,
                name: "everyone".into(),
                color: 0,
                position: 0,
                hoist: false,
                mentionable: false,
                allow,
                deny: 0,
                members: 1,
            };
            state.roles.roles.insert(community, vec![role]);
            assert_eq!(seen(&state), candidates, "view: {allow}");
        }
    }
}
