//! The palette's result groups (`packages/web/src/screens/palette.ts`): Channels, People, Settings, Messages and Actions, in
//! the order the prototype draws them. Each is a provider: a function of the query that answers one group or nothing; the
//! palette lists the groups with items, in order. Pure: it reads a state and answers rows, so the same inputs give the same
//! rows as `palette.test.ts`'s.

use std::collections::HashSet;

use dilla_client::state::search::SearchHit;
use dilla_client::state::{AppState, ChannelId, CommunityId};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::search::Glyph;

use super::Navigate;
use super::settings_index::{self, Access, Section};
use crate::screens::shell::Clock;
use crate::strings::{t, tf};

/// A result and what choosing it does. Its Debug gives the label's and sub-line's lengths only (R21: a message hit's
/// label is its decrypted snippet).
#[derive(Clone)]
pub struct Item {
    /// Unique across the groups: `ch:<id>`, `dm:<id>`, `set:<scope>|<section>|<anchor>`, `msg:<id>`, `act:<id>`.
    pub id: String,
    pub label: String,
    pub sub: Option<String>,
    pub glyph: Glyph,
    pub target: Navigate,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use dilla_client::state::Redacted;
        f.debug_struct("Item")
            .field("id", &self.id)
            .field("label", &Redacted(&self.label))
            .field("sub", &self.sub.as_deref().map(Redacted))
            .field("glyph", &self.glyph)
            .field("target", &self.target)
            .finish()
    }
}

/// A group of results under its heading.
#[derive(Clone, Debug)]
pub struct Group {
    #[allow(dead_code, reason = "the group's name: tests and tools read it")]
    pub id: &'static str,
    pub label: String,
    pub items: Vec<Item>,
}

/// A direct message as the People group lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub channel: ChannelId,
    pub name: String,
    /// The line under the name: `@username · status` for a 1:1, `group DM · n people` for a group.
    pub line: String,
}

/// Everything a query is answered from.
pub struct Inputs<'a> {
    pub state: &'a AppState,
    /// The server on screen (its settings are searched too).
    pub community: Option<CommunityId>,
    /// The conversation on screen: its message hits come first.
    pub current: Option<ChannelId>,
    pub clock: Clock,
    /// The newest message search's hits, for the query being answered (empty while it runs).
    pub hits: &'a [SearchHit],
    /// The query is a search of one channel's messages (`in:#channel`): no other group is listed.
    pub scoped: bool,
    pub people: &'a [Person],
    /// Channels that are a server's AFK destination: never listed.
    pub afk: &'a HashSet<ChannelId>,
    /// This device is muted in a call (the action reads "Unmute").
    pub muted: bool,
    /// "Shake it off" is offered: the window's snow is moving.
    pub shake: bool,
}

/// `paletteGroups`: the groups of the providers for `query` (trimmed, lower case), the empty ones left out.
pub fn groups(inputs: &Inputs<'_>, query: &str) -> Vec<Group> {
    let q = query.trim().to_lowercase();
    if inputs.scoped {
        let found = messages(inputs, &q).filter(|g| !g.items.is_empty());
        return found.into_iter().collect();
    }
    [
        channels(inputs, &q),
        people(inputs, &q),
        settings(inputs, &q),
        messages(inputs, &q),
        actions(inputs, &q),
    ]
    .into_iter()
    .flatten()
    .filter(|g| !g.items.is_empty())
    .collect()
}

/// Channels: every text and voice channel of every server (not categories, not the AFK channel) whose name, or whose
/// server's name, holds the query; "{server}" or "{server} · voice" under it. At most 10; all of them while nothing is
/// typed, as the prototype.
fn channels(inputs: &Inputs<'_>, q: &str) -> Option<Group> {
    let mut items = Vec::new();
    // The server's own order: by position, equal positions by id (the channel list's rule).
    let mut ordered: Vec<_> = inputs.state.channels.iter().collect();
    ordered.sort_by_key(|c| (c.position, c.id));
    for c in ordered {
        if c.kind == 2 || inputs.afk.contains(&c.id) || items.len() >= 10 {
            continue;
        }
        let server = inputs
            .state
            .communities
            .iter()
            .find(|s| s.id == c.community_id)
            .map_or("", |s| s.name.as_str());
        if !q.is_empty() && !c.name.to_lowercase().contains(q) && !server.to_lowercase().contains(q)
        {
            continue;
        }
        let voice = c.kind == 1;
        items.push(Item {
            id: format!("ch:{}", c.id),
            label: c.name.clone(),
            sub: Some(if voice {
                tf("search.palette.voiceSub", &[("server", server)])
            } else {
                server.to_owned()
            }),
            glyph: Glyph::Icon(if voice {
                IconName::Volume2
            } else {
                IconName::Hash
            }),
            target: Navigate::Channel {
                community: c.community_id,
                channel: c.id,
            },
        });
    }
    Some(Group {
        id: "channels",
        label: t("search.group.channels").to_owned(),
        items,
    })
}

/// People: the direct messages, by name (at most 6).
fn people(inputs: &Inputs<'_>, q: &str) -> Option<Group> {
    Some(Group {
        id: "people",
        label: t("search.group.people").to_owned(),
        items: inputs
            .people
            .iter()
            .filter(|p| q.is_empty() || p.name.to_lowercase().contains(q))
            .take(6)
            .map(|p| Item {
                id: format!("dm:{}", p.channel),
                label: p.name.clone(),
                sub: Some(p.line.clone()).filter(|l| !l.is_empty()),
                glyph: Glyph::Avatar {
                    name: p.name.clone().into(),
                    bot: false,
                    // The palette is not given the people yet (`Inputs::people` is empty), so no id to look up.
                    picture: None,
                },
                target: Navigate::Dm(p.channel),
            })
            .collect(),
    })
}

/// The person's access in `community`, as the settings search reads it (Shell.tsx: the server results are listed only once
/// `access.loaded`): the one access slice the server settings read (`server_admin::access_in`). Until that read lands
/// nothing is loaded, so no server section is listed; there is no owner stand-in. The index itself never reads the state
/// (review focus 2).
pub fn settings_access(state: &AppState, community: CommunityId) -> Access {
    let a = dilla_client::state::server_admin::access_in(state, community);
    Access {
        loaded: a.loaded,
        manage_community: a.manage_community,
        manage_channels: a.manage_channels,
        manage_roles: a.manage_roles,
        create_invite: a.create_invite,
        ban_members: a.ban_members,
        view_audit_log: a.view_audit_log,
    }
}

/// The most settings the palette lists.
const PALETTE_CAP: usize = 8;

/// Settings: up to 8 sections or rows whose words hold the query, from the settings frame's own search
/// ([`settings_index::search_all`]): the person's own, the selected server's allowed ones and, for the people who run it,
/// the host's, each with its breadcrumb; nothing while the query is empty.
fn settings(inputs: &Inputs<'_>, q: &str) -> Option<Group> {
    if q.is_empty() {
        return None;
    }
    let server = inputs.community.and_then(|community| {
        let name = inputs
            .state
            .communities
            .iter()
            .find(|c| c.id == community)
            .map(|c| c.name.clone())?;
        Some((community, name, settings_access(inputs.state, community)))
    });
    let mut items: Vec<Item> = settings_index::search_all(
        q,
        server.as_ref().map(|(_, name, a)| (name.as_str(), a)),
        inputs.state.reports.host_admin,
    )
    .into_iter()
    .map(|f| {
        let (scope, community) = match f.section {
            Section::User(_) => ("user", inputs.community),
            Section::Server(_) => ("server", server.as_ref().map(|(c, ..)| *c)),
            Section::Host(_) => ("host", None),
        };
        settings_item(scope, &f, f.breadcrumb.clone(), community)
    })
    .collect();
    items.truncate(PALETTE_CAP);
    Some(Group {
        id: "settings",
        label: t("search.group.settings").to_owned(),
        items,
    })
}

fn settings_item(
    scope: &str,
    f: &settings_index::Found,
    breadcrumb: String,
    community: Option<CommunityId>,
) -> Item {
    let (section, target) = match f.section {
        Section::User(s) => (s.id(), Navigate::Settings(s)),
        Section::Host(s) => (s.id(), Navigate::HostSettings(s)),
        Section::Server(s) => (
            s.id(),
            Navigate::ServerSettings {
                community: community.unwrap_or(CommunityId([0; 16])),
                section: s,
            },
        ),
    };
    Item {
        id: format!("set:{scope}|{section}|{}", f.anchor.unwrap_or("")),
        label: f.label.clone(),
        sub: Some(breadcrumb),
        glyph: Glyph::Icon(IconName::Settings),
        target,
    }
}

/// `messageTime`: a row's local time, with the day in front when it is not today's date.
pub fn message_time(ts: u64, clock: Clock) -> String {
    let time = clock.format(ts, |d| format!("{:02}:{:02}", d.hour(), d.minute()));
    if clock.day(ts) == clock.day(clock.now()) {
        return time;
    }
    let offset = clock.offset(i64::try_from(ts).unwrap_or(i64::MAX));
    let day = crate::format::day_in(ts, &|_| offset, &crate::format::date_locale());
    format!("{day} {time}")
}

/// Messages: the hits for two or more characters, the open conversation's first (the scope is implicit: here, then
/// everywhere). Each reads "#place · author · time" under the snippet.
fn messages(inputs: &Inputs<'_>, q: &str) -> Option<Group> {
    if q.encode_utf16().count() < 2 {
        return None;
    }
    let current = |h: &&SearchHit| Some(h.channel) == inputs.current;
    let ordered = inputs
        .hits
        .iter()
        .filter(current)
        .chain(inputs.hits.iter().filter(|h| !current(h)));
    Some(Group {
        id: "messages",
        label: t("search.group").to_owned(),
        items: ordered
            .take(50)
            .map(|h| {
                let place = if h.community.is_none() {
                    inputs
                        .people
                        .iter()
                        .find(|p| p.channel == h.channel)
                        .map_or_else(|| h.channel.hex(), |p| p.name.clone())
                } else {
                    let name = inputs
                        .state
                        .channel(h.channel)
                        .map_or_else(|| h.channel.hex(), |c| c.name.clone());
                    format!("#{name}")
                };
                let sub: Vec<String> = [
                    Some(place),
                    h.author.clone(),
                    h.ts.map(|ts| message_time(ts, inputs.clock)),
                ]
                .into_iter()
                .flatten()
                .filter(|s| !s.is_empty())
                .collect();
                Item {
                    id: format!("msg:{}", h.id()),
                    label: crate::screens::messages::mentions::excerpt_text(
                        inputs.state,
                        Some(h.channel),
                        h.community,
                        &h.snippet,
                    )
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                    sub: Some(sub.join(" · ")),
                    glyph: Glyph::Icon(IconName::MessageSquare),
                    target: Navigate::Message(h.clone()),
                }
            })
            .collect(),
    })
}

/// Actions: things the app really does from here (open settings, mute in a call, message someone), found by their words.
fn actions(inputs: &Inputs<'_>, q: &str) -> Option<Group> {
    let shortcut = crate::key_labels::mute_shortcut(crate::key_labels::IS_APPLE);
    let mut all = vec![
        (
            "settings",
            t("search.action.settings").to_owned(),
            Some(t("search.action.settingsSub").to_owned()),
            IconName::Settings,
            "profile devices voice",
            Navigate::OpenSettings,
        ),
        (
            "mute",
            t(if inputs.muted {
                "search.action.unmute"
            } else {
                "search.action.mute"
            })
            .to_owned(),
            Some(shortcut.to_owned()),
            if inputs.muted {
                IconName::Mic
            } else {
                IconName::MicOff
            },
            "microphone",
            Navigate::ToggleMute,
        ),
        (
            "dm",
            t("search.action.dm").to_owned(),
            Some(t("search.action.dmSub").to_owned()),
            IconName::MessageSquare,
            "direct message dm",
            Navigate::StartDm,
        ),
    ];
    if inputs.shake {
        all.push((
            "shake",
            t("effects.command.shake").to_owned(),
            None,
            IconName::Snowflake,
            "snow shake winter seasonal",
            Navigate::ShakeItOff,
        ));
    }
    Some(Group {
        id: "actions",
        label: t("search.group.actions").to_owned(),
        items: all
            .into_iter()
            .filter(|(_, label, _, _, keywords, _)| {
                q.is_empty() || format!("{label} {keywords}").to_lowercase().contains(q)
            })
            .map(|(id, label, sub, icon, _, target)| Item {
                id: format!("act:{id}"),
                label,
                sub,
                glyph: Glyph::Icon(icon),
                target,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::{Channel, ChannelGroupState, Community, UserId};

    /// R21: a message result (its label is the hit's decrypted snippet) and its group print no decrypted text.
    #[test]
    fn a_message_result_stays_out_of_debug() {
        let hit = SearchHit {
            channel: ChannelId([9; 16]),
            community: None,
            seq: 1,
            snippet: "zebra snippet".into(),
            author: None,
            ts: None,
            thread_root: None,
        };
        let group = Group {
            id: "messages",
            label: "Messages".into(),
            items: vec![Item {
                id: "msg:1".into(),
                label: "zebra snippet".into(),
                sub: Some("zebra sub".into()),
                glyph: Glyph::Icon(IconName::Hash),
                target: Navigate::Message(hit),
            }],
        };
        let shown = format!("{group:#?}");
        assert!(!shown.contains("zebra"), "{} bytes", shown.len());
    }

    fn ch(id: u8, community: u8, name: &str, kind: u8) -> Channel {
        Channel {
            id: ChannelId([id; 16]),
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

    fn community(id: u8, name: &str) -> Community {
        Community {
            id: CommunityId([id; 16]),
            name: name.into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        }
    }

    fn world() -> AppState {
        AppState {
            communities: vec![
                community(1, "Midgard Crew"),
                community(2, "Valhalla Kitchen"),
            ],
            channels: vec![
                ch(1, 1, "general", 0),
                ch(2, 1, "harbour", 1),
                ch(3, 1, "raids", 2),
                ch(4, 1, "AFK", 1),
                ch(5, 2, "recipes", 0),
            ],
            ..AppState::default()
        }
    }

    fn person(id: u8, name: &str, line: &str) -> Person {
        Person {
            channel: ChannelId([id; 16]),
            name: name.into(),
            line: line.into(),
        }
    }

    fn hit(id: u8, seq: u64, snippet: &str, author: Option<&str>) -> SearchHit {
        SearchHit {
            channel: ChannelId([id; 16]),
            community: Some(CommunityId([1; 16])),
            seq,
            snippet: snippet.into(),
            author: author.map(str::to_owned),
            ts: None,
            thread_root: None,
        }
    }

    struct Fixture {
        state: AppState,
        people: Vec<Person>,
        afk: HashSet<ChannelId>,
        hits: Vec<SearchHit>,
    }

    impl Fixture {
        fn new() -> Self {
            Self {
                state: world(),
                people: vec![
                    person(10, "Ada", "@ada"),
                    person(11, "raid crew", "group DM"),
                ],
                afk: HashSet::from([ChannelId([4; 16])]),
                hits: vec![
                    hit(5, 1, "elsewhere rope", None),
                    hit(1, 2, "here rope", Some("Ada")),
                ],
            }
        }

        fn groups(&self, query: &str) -> Vec<Group> {
            let inputs = Inputs {
                state: &self.state,
                community: None,
                current: Some(ChannelId([1; 16])),
                clock: Clock::Fixed { now: 0, utc: true },
                hits: &self.hits,
                scoped: false,
                people: &self.people,
                afk: &self.afk,
                muted: false,
                shake: false,
            };
            groups(&inputs, query)
        }
    }

    fn ids(gs: &[Group]) -> Vec<&str> {
        gs.iter().map(|g| g.id).collect()
    }

    /// palette.test.ts: "lists channels (no categories, no AFK), people and actions with nothing typed, in the prototype
    /// order, and no messages".
    #[test]
    fn nothing_typed_lists_channels_people_and_actions() {
        let f = Fixture::new();
        let gs = f.groups("");
        assert_eq!(ids(&gs), ["channels", "people", "actions"]);
        let rows: Vec<_> = gs[0]
            .items
            .iter()
            .map(|i| (i.label.as_str(), i.sub.as_deref().unwrap()))
            .collect();
        assert_eq!(
            rows,
            [
                ("general", "Midgard Crew"),
                ("harbour", "Midgard Crew · voice"),
                ("recipes", "Valhalla Kitchen"),
            ]
        );
        assert_eq!(gs[1].items[1].sub.as_deref(), Some("group DM"));
        assert!(matches!(
            gs[0].items[1].glyph,
            Glyph::Icon(IconName::Volume2)
        ));
    }

    /// palette.test.ts: "filters by name, server and keywords, and puts the open conversation's messages first".
    #[test]
    fn a_query_filters_and_puts_the_open_conversations_messages_first() {
        let f = Fixture::new();
        let gs = f.groups("Rope");
        assert_eq!(ids(&gs), ["messages"]);
        let rows: Vec<_> = gs[0]
            .items
            .iter()
            .map(|i| (i.label.as_str(), i.sub.as_deref().unwrap()))
            .collect();
        assert_eq!(
            rows,
            [
                ("here rope", "#general · Ada"),
                ("elsewhere rope", "#recipes")
            ]
        );
        let valhalla = f.groups("valhalla");
        assert_eq!(valhalla[0].items.len(), 1);
        assert_eq!(valhalla[0].items[0].label, "recipes");
        let ids_of_profile: Vec<_> = f
            .groups("profile")
            .iter()
            .map(|g| g.id)
            .filter(|id| *id != "messages")
            .collect();
        assert_eq!(ids_of_profile, ["settings", "actions"]);
    }

    /// palette.test.ts: "a channel result runs its opener": the target is the channel and its server.
    #[test]
    fn a_channel_result_opens_that_channel() {
        let f = Fixture::new();
        let item = &f.groups("general")[0].items[0];
        assert!(matches!(
            item.target,
            Navigate::Channel { channel, community }
                if channel == ChannelId([1; 16]) && community == CommunityId([1; 16])
        ));
    }

    /// Shell.tsx: the server results follow the viewer's real access, so a member who may ban (and is not the owner)
    /// finds the Bans section; before the access is read, no server section is listed.
    #[test]
    fn a_member_with_ban_rights_finds_the_bans_section() {
        use dilla_client::state::roles::CommunityAccess;

        let c = CommunityId([7; 16]);
        let mut state = AppState::default();
        state.account.user_id = Some(UserId([2; 16]));
        state.communities.push(Community {
            id: c,
            name: "Midgard Crew".to_owned(),
            owner: UserId([1; 16]),
            policy_version: 0,
        });
        let bans = |state: &AppState| {
            settings_index::search(true, "bans", &settings_access(state, c))
                .into_iter()
                .any(|f| f.section == Section::Server(crate::router::ServerSection::Bans))
        };
        assert!(!bans(&state));
        state.roles.access.insert(
            c,
            CommunityAccess {
                loaded: true,
                ban_members: true,
                ..CommunityAccess::default()
            },
        );
        assert!(bans(&state));
    }

    /// palette.test.ts "settings provider": nothing while nothing is typed; at most 8, "{group} / {section}" under each.
    #[test]
    fn settings_say_nothing_when_empty_and_list_at_most_eight() {
        let f = Fixture::new();
        assert!(!ids(&f.groups("")).contains(&"settings"));
        let gs = f.groups("a");
        let settings = gs.iter().find(|g| g.id == "settings").unwrap();
        assert_eq!(settings.label, "Settings");
        assert!(settings.items.len() <= 8);
        assert!(settings.items.iter().all(|i| i.id.starts_with("set:user|")));
        assert!(
            settings.items[0]
                .sub
                .as_deref()
                .unwrap()
                .starts_with("You / ")
        );
        // Messages need two characters.
        assert!(!ids(&f.groups("r")).contains(&"messages"));
    }

    /// Task 21 review: Ctrl+K's settings group lists a row for its own words only, so "voi" opens with Voice & audio and
    /// does not fill its eight with rows whose breadcrumb alone says "Voice" (Release delay, Corner).
    #[test]
    fn the_palette_lists_settings_rows_by_their_own_words() {
        let f = Fixture::new();
        let gs = f.groups("voi");
        let settings = gs.iter().find(|g| g.id == "settings").expect("settings");
        let labels: Vec<&str> = settings.items.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(
            labels[0],
            t("settingsRedesign.nav.voiceAudio"),
            "{labels:?}"
        );
        assert!(
            !labels.contains(&t("signalSettings.voice.release")),
            "{labels:?}"
        );
        assert!(
            !labels.contains(&t("signalSettings.voice.overlayCornerLabel")),
            "{labels:?}"
        );
    }

    #[test]
    fn a_message_row_reads_place_author_time_and_a_dm_hit_names_its_person() {
        let mut f = Fixture::new();
        f.hits = vec![SearchHit {
            channel: ChannelId([10; 16]),
            community: None,
            seq: 3,
            snippet: "see you\n  at   the bridge".into(),
            author: Some("Mira".into()),
            ts: Some(1_794_481_738),
            thread_root: None,
        }];
        let gs = f.groups("bridge");
        let row = &gs.iter().find(|g| g.id == "messages").unwrap().items[0];
        assert_eq!(row.label, "see you at the bridge");
        // The clock's "now" is 0, so the message is on another day: the day comes first.
        assert!(row.sub.as_deref().unwrap().starts_with("Ada · Mira · "));
        assert!(row.sub.as_deref().unwrap().ends_with(" 11:08"));
    }

    /// A hit's snippet shows a mention as the name, and one nobody here knows as "@unknown user", never its id.
    #[test]
    fn a_message_hit_shows_a_mention_as_a_name() {
        let mut f = Fixture::new();
        f.state.account.user_id = Some(UserId([0x25; 16]));
        f.state.account.username = "thim".into();
        f.hits = vec![hit(
            1,
            3,
            &format!(
                "ping <@{}> and <@{}> now",
                UserId([0x25; 16]).hex(),
                "ee".repeat(16)
            ),
            None,
        )];
        let gs = f.groups("ping");
        let row = &gs.iter().find(|g| g.id == "messages").unwrap().items[0];
        assert_eq!(row.label, "ping @thim and @unknown user now");
    }

    #[test]
    fn today_shows_the_time_alone() {
        let clock = Clock::Fixed {
            now: 1_794_481_800,
            utc: true,
        };
        assert_eq!(message_time(1_794_481_738, clock), "11:08");
        let other = Clock::Fixed {
            now: 1_794_481_800 + 86_400 * 3,
            utc: true,
        };
        assert!(message_time(1_794_481_738, other).ends_with(" 11:08"));
    }

    #[test]
    fn the_mute_action_follows_the_call() {
        let f = Fixture::new();
        let inputs = Inputs {
            state: &f.state,
            community: None,
            current: None,
            clock: Clock::Local,
            hits: &[],
            scoped: false,
            people: &[],
            afk: &f.afk,
            muted: true,
            shake: false,
        };
        let gs = groups(&inputs, "microphone");
        let act = gs.iter().find(|g| g.id == "actions").unwrap();
        assert_eq!(act.items[0].label, "Unmute");
    }
}
