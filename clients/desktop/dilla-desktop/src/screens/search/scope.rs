//! `in:#channel` in the palette's text: a search of one channel's messages. Pure, but for the state it reads the channels
//! from.

use dilla_client::features::roles::{perm, viewer_channel_bits};
use dilla_client::state::{AppState, ChannelId, CommunityId};

use crate::screens::channel_list::ordered;

/// What starts the token; its letters match in either case.
const TOKEN: &str = "in:#";

/// Where the palette's text asks to search.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) enum Scope {
    /// No token: every conversation.
    #[default]
    Everywhere,
    Channel(ChannelId),
    /// A token that is the last thing typed and whose name is the start of a listed text channel's: it may still be on its
    /// way there, so nothing is searched and nothing is said.
    Unfinished,
    /// A token whose name is no listed text channel's, and not the start of one still being typed: nothing is searched. Its
    /// words are no search of everything, which would find them in other channels.
    NoChannel(String),
}

/// Its Debug gives the typed name's length only.
impl std::fmt::Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Everywhere => f.write_str("Everywhere"),
            Self::Channel(id) => write!(f, "Channel({id:?})"),
            Self::Unfinished => f.write_str("Unfinished"),
            Self::NoChannel(name) => {
                write!(f, "NoChannel({:?})", dilla_client::state::Redacted(name))
            }
        }
    }
}

/// Where `input` asks to search with `in:#name`, and the rest of the text (trimmed), which is what to search for.
///
/// The token stands anywhere in the text, after a space or at the start, and its name ends at a space or at the end. The
/// name is a channel's whole name, compared in lower case; of a name and a longer one it starts (a name made elsewhere may
/// have spaces), the longer. Of two channels with one name, the first of `channels`. The first token counts; another stays
/// in the text. `in:#` with no name after it is no token. A name that is only started is half typed while it is the last
/// thing in the text (its next word too, for a name with spaces); with other text after it, it is no channel's.
pub(super) fn parse_scope(input: &str, channels: &[(ChannelId, &str)]) -> (Scope, String) {
    let token = input.char_indices().find_map(|(at, _)| {
        let before = input[..at].chars().next_back();
        let (word, tail) = input[at..].split_at_checked(TOKEN.len())?;
        let starts = before.is_none_or(char::is_whitespace) && word.eq_ignore_ascii_case(TOKEN);
        let is_named = tail.chars().next().is_some_and(|c| !c.is_whitespace());
        (starts && is_named).then_some((&input[..at], tail))
    });
    let Some((before, tail)) = token else {
        return (Scope::Everywhere, input.trim().to_owned());
    };
    let (scope, after) = if let Some((channel, end)) = named(tail, channels) {
        (Scope::Channel(channel), &tail[end..])
    } else {
        let typed = tail.trim_end().to_lowercase();
        if channels
            .iter()
            .any(|(_, name)| name.to_lowercase().starts_with(&typed))
        {
            return (Scope::Unfinished, String::new());
        }
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        (Scope::NoChannel(tail[..end].to_owned()), &tail[end..])
    };
    let rest = format!("{} {}", before.trim(), after.trim());
    (scope, rest.trim().to_owned())
}

/// The channel whose whole name `tail` starts with, up to a space or the end, and where the name ends. The longest such
/// name.
fn named(tail: &str, channels: &[(ChannelId, &str)]) -> Option<(ChannelId, usize)> {
    let lower = channels.iter().map(|(id, name)| (*id, name.to_lowercase()));
    let names: Vec<_> = lower.collect();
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
        if let Some((id, _)) = names.iter().find(|(_, n)| *n == typed) {
            found = Some((*id, end));
        }
    }
    found
}

/// The text channels a token may name: those of the person's own list, not one they are known not to see. The `open` one
/// comes first (Ctrl+F writes its name, so the name means it), then the open server's, then the other servers', each in
/// its channel list's order.
pub(super) fn channels(
    state: &AppState,
    community: Option<CommunityId>,
    open: Option<ChannelId>,
) -> Vec<(ChannelId, &str)> {
    let mut servers: Vec<_> = state.communities.iter().map(|c| c.id).collect();
    servers.sort_by_key(|id| Some(*id) != community);
    let mut listed: Vec<_> = servers
        .into_iter()
        .flat_map(|id| ordered(state, id))
        .filter(|c| c.kind == 0)
        .filter(|c| {
            viewer_channel_bits(state, c.id).is_none_or(|b| b & u64::from(perm::VIEW_CHANNEL) != 0)
        })
        .collect();
    listed.sort_by_key(|c| Some(c.id) != open);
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
    (parse_scope(&token, &channels) == (Scope::Channel(open), String::new())).then_some(token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::{Channel, ChannelGroupState, Community, UserId};

    fn id(n: u8) -> ChannelId {
        ChannelId([n; 16])
    }

    /// What a person typed is in no Debug text: a failed assertion or a log line would print it.
    #[test]
    fn a_scope_prints_no_typed_text() {
        let text = format!("{:?}", Scope::NoChannel("hideout".into()));
        assert_eq!(text, "NoChannel(<7 bytes>)");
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
            (id(7), "🎲"),
        ];
        let here = |n| Scope::Channel(id(n));
        let none = |name: &str| Scope::NoChannel(name.to_owned());
        for (input, scope, text) in [
            // First, last, in the middle, alone.
            ("in:#general rope", here(1), "rope"),
            ("rope in:#general", here(1), "rope"),
            ("a  in:#general  rope", here(1), "a rope"),
            ("in:#general ", here(1), ""),
            // Either case, in the token and in the name.
            ("IN:#GENERAL Rope", here(1), "Rope"),
            ("in:#übung rope", here(5), "rope"),
            // A dash and digits, an emoji.
            ("in:#raid-2024 rope", here(3), "rope"),
            ("in:#🎲 rope", here(7), "rope"),
            // The whole name only; with a space in it too.
            ("in:#gen rope", here(2), "rope"),
            ("in:#genes rope", none("genes"), "rope"),
            // The start of a name, in either case, while it is the last thing typed.
            ("in:#g", Scope::Unfinished, ""),
            ("rope in:#GENE", Scope::Unfinished, ""),
            ("in:#gene ", Scope::Unfinished, ""),
            ("rope in:#raid-", Scope::Unfinished, ""),
            // With text after it, it is finished.
            ("in:#gene rope", none("gene"), "rope"),
            ("a in:#GENE rope", none("GENE"), "a rope"),
            ("in:#üb", Scope::Unfinished, ""),
            ("in:#general, rope", none("general,"), "rope"),
            ("in:#gen two rope", here(6), "rope"),
            ("in:#gen twofold", here(2), "twofold"),
            ("rope in:#Nowhere", none("Nowhere"), "rope"),
            // No token: `in:` in prose, `in:#` with no name, `in:#` inside a word or a quote.
            ("log in:fast", Scope::Everywhere, "log in:fast"),
            ("in:general rope", Scope::Everywhere, "in:general rope"),
            ("in:#", Scope::Everywhere, "in:#"),
            ("in:# general", Scope::Everywhere, "in:# general"),
            ("in: #general", Scope::Everywhere, "in: #general"),
            ("so:in:#general", Scope::Everywhere, "so:in:#general"),
            ("\"in:#general\"", Scope::Everywhere, "\"in:#general\""),
            ("  rope ", Scope::Everywhere, "rope"),
            ("", Scope::Everywhere, ""),
            // The first token counts, also when it names nothing; another is text.
            ("in:#gen in:#general rope", here(2), "in:#general rope"),
            ("in:#nowhere in:#gen x", none("nowhere"), "in:#gen x"),
            ("in:# in:#gen rope", here(2), "in:# rope"),
        ] {
            assert_eq!(
                parse_scope(input, &channels),
                (scope, text.to_owned()),
                "{input:?}"
            );
        }
    }

    /// A name of more than one word is half typed after its first word too, until what follows is not its next one.
    #[test]
    fn a_name_of_two_words_is_typed_past_its_space() {
        let channels = [(id(1), "Raid night"), (id(2), "raid nights out")];
        for (input, scope, text) in [
            ("in:#raid", Scope::Unfinished, ""),
            ("in:#raid ", Scope::Unfinished, ""),
            ("rope in:#raid ni", Scope::Unfinished, ""),
            ("in:#RAID night", Scope::Channel(id(1)), ""),
            ("in:#raid night rope", Scope::Channel(id(1)), "rope"),
            ("in:#raid nights out rope", Scope::Channel(id(2)), "rope"),
            ("in:#raid rope", Scope::NoChannel("raid".into()), "rope"),
        ] {
            let read = parse_scope(input, &channels);
            assert_eq!(read, (scope, text.to_owned()), "{input:?}");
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

    fn community(n: u8) -> Community {
        Community {
            id: CommunityId([n; 16]),
            name: "Midgard".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        }
    }

    /// Channels of one name: the open one, else the open server's first in the order its list shows, else the first
    /// server's. A voice channel and a category have no messages to search.
    #[test]
    fn the_open_servers_channel_has_the_name_first() {
        let mut in_category = channel(2, 2, "general", 0);
        in_category.parent_id = Some(id(5));
        let state = AppState {
            communities: vec![community(1), community(2)],
            channels: vec![
                channel(1, 1, "general", 0),
                in_category,
                channel(3, 2, "general", 0),
                channel(4, 2, "harbour", 1),
                channel(5, 2, "raids", 2),
            ],
            ..AppState::default()
        };
        let named = |name: &str, community: Option<u8>, open: Option<u8>| {
            let community = community.map(|c| CommunityId([c; 16]));
            let input = format!("in:#{name}");
            parse_scope(&input, &channels(&state, community, open.map(id))).0
        };
        assert_eq!(named("general", None, None), Scope::Channel(id(1)));
        assert_eq!(named("general", Some(2), None), Scope::Channel(id(3)));
        assert_eq!(named("general", Some(2), Some(2)), Scope::Channel(id(2)));
        for other in ["harbour", "raids"] {
            let none = Scope::NoChannel(other.to_owned());
            assert_eq!(named(other, Some(2), None), none);
        }
        let of = |open| token_of(&state, Some(CommunityId([2; 16])), id(open));
        assert_eq!(of(3).as_deref(), Some("in:#general "));
        assert_eq!(of(4), None, "a voice channel");
        assert_eq!(of(9), None, "a direct message is in no channel list");
    }

    /// A channel the person is known not to see is no candidate: its name is none.
    #[test]
    fn a_channel_the_person_cannot_see_is_no_scope() {
        use dilla_client::state::members::Member;
        use dilla_client::state::roles::{CommunityAccess, RoleSummary};
        use std::collections::HashMap;
        let server = CommunityId([1; 16]);
        let mut state = AppState {
            channels: vec![channel(1, 1, "vault", 0)],
            communities: vec![community(1)],
            ..AppState::default()
        };
        let seen = |s: &AppState| channels(s, Some(server), None).len();
        state.account.user_id = Some(UserId([9; 16]));
        assert_eq!(viewer_channel_bits(&state, id(1)).map(|b| b & 1), Some(1));
        assert_eq!(seen(&state), 1, "the owner sees it");
        state.account.user_id = Some(UserId([2; 16]));
        assert_eq!(viewer_channel_bits(&state, id(1)), None);
        assert_eq!(seen(&state), 1, "not known yet: listed, so a candidate");
        let everyone = [7u8; 16];
        state.roles.access.insert(
            server,
            CommunityAccess {
                loaded: true,
                everyone_id: Some(everyone),
                ..CommunityAccess::default()
            },
        );
        state.roles.overwrites.insert(server, HashMap::new());
        state.members.insert(
            server,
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
            state.roles.roles.insert(server, vec![role]);
            assert_eq!(seen(&state), candidates, "view: {allow}");
            let (scope, _) = parse_scope("in:#vault x", &channels(&state, Some(server), None));
            assert_eq!(scope == Scope::NoChannel("vault".into()), allow == 0);
        }
    }
}
