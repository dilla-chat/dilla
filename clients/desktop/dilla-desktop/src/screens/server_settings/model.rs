//! What the server settings decide without drawing: which sections a person sees, in which order and under which group
//! (settings/registry.ts, SettingsNavigation.tsx), how the Channels list is grouped (ChannelsSection.tsx `groupChannels`)
//! and the texts the Invites section builds from its rows (InvitesSection.tsx). Plain functions with their tests.

use dilla_client::features::server_admin::{AFK_BUILTIN_POSITION, HISTORY_DEPTHS, is_builtin_afk};
use dilla_client::state::server_admin::{Access, Invite};
use dilla_client::state::{Channel, ChannelId};
use dilla_desktop_ui::IconName;

use crate::router::ServerSection;
use crate::strings::{t, tf};

/// ChannelEditFlow.tsx `canMark` (Bot v2 Task 22): a readable text channel (mode 0) that is not the AFK channel can be a
/// Bot channel; only who manages the server marks one.
pub fn can_mark_bot_channel(channel: &Channel, afk: bool, access: &Access) -> bool {
    channel.kind == 0 && channel.mode == 0 && !afk && access.loaded && access.manage_community
}

/// Part C wave 4: a text channel's "History for new members" setting is offered to who manages channels (the instance
/// asks for `manage_channels` and refuses a voice channel or a category).
pub fn can_set_history(channel: &Channel, access: &Access) -> bool {
    channel.kind == 0 && access.loaded && access.manage_channels
}

/// The setting's options in order, as (value, label): off, 7 days, 30 days, all. The value is the depth in days (-1 all).
pub fn history_options() -> Vec<(String, &'static str)> {
    HISTORY_DEPTHS
        .iter()
        .map(|d| {
            let key = match d {
                0 => "history.setting.off",
                7 => "history.setting.7",
                30 => "history.setting.30",
                _ => "history.setting.all",
            };
            (d.to_string(), t(key))
        })
        .collect()
}

/// ChannelEditFlow.tsx `botChannel`: the catalog lists the channel among its community's Bot channels.
pub fn is_bot_channel(state: &dilla_client::state::AppState, channel: &Channel) -> bool {
    state
        .bot
        .catalogs
        .get(&channel.community_id)
        .and_then(|c| c.bot_channels.as_ref())
        .is_some_and(|ids| ids.contains(&channel.id))
}

/// The releases channel's default name (the name field's, and the instance's own).
pub use dilla_client::features::server_admin::RELEASES_DEFAULT_NAME;

/// The name the releases field shows when untouched: the setting's channel while the viewer can see one, else the default.
pub fn releases_name_base(
    state: &dilla_client::state::AppState,
    community: dilla_client::state::CommunityId,
) -> String {
    state
        .server_admin
        .releases
        .get(&community)
        .and_then(|r| r.channel)
        .and_then(|id| state.channel(id))
        .map_or_else(|| RELEASES_DEFAULT_NAME.to_owned(), |c| c.name.clone())
}

/// What the name field asks for once the setting is on: the channel the setting holds (by id, so a channel that has not
/// reached the state yet is still renamed) and the slugged name, or `None` when there is nothing to change: the setting is
/// off or has no channel, the name is empty, is the channel's own name, or (the channel not yet known) is the default
/// name the instance gave it.
pub fn releases_rename(
    settings: Option<&dilla_client::state::server_admin::ReleasesSettings>,
    current: Option<&str>,
    typed: &str,
) -> Option<(ChannelId, String)> {
    let settings = settings.filter(|s| s.enabled)?;
    let channel = settings.channel?;
    let name = dilla_client::features::signup::slug_while_typing(typed);
    let held = current.unwrap_or(RELEASES_DEFAULT_NAME);
    (!name.is_empty() && name != held).then_some((channel, name))
}

/// Why the releases switch is held (a string key), or `None` when it can be turned. A setting not yet read holds it too,
/// with no reason (the read is in flight).
pub fn releases_reason(
    settings: Option<&dilla_client::state::server_admin::ReleasesSettings>,
) -> Option<&'static str> {
    use dilla_client::state::server_admin::ReleasesAvailability::*;
    match settings.map(|s| s.availability) {
        Some(Unavailable) => Some("admin.releases.unavailable"),
        Some(NoBot) => Some("admin.releases.noBot"),
        Some(Available) | None => None,
    }
}

/// registry.ts `server(..)` `visible`: a section is offered when the permissions are read and allow it.
pub fn visible(section: ServerSection, access: &Access) -> bool {
    if !access.loaded {
        return false;
    }
    use ServerSection::*;
    match section {
        // New members (the redesign's Welcome messages and Join roles) is Manage server's; its join-role group also
        // needs Manage roles (`body::join_role_permitted`), as Join roles did.
        Overview | Emoji | Bot | NewMembers | Music => access.manage_community,
        Channels => access.manage_channels,
        Roles => access.manage_roles,
        Invites => access.create_invite,
        ModerationLog => access.view_audit_log,
        Bans => access.ban_members,
        Members | SelfRoles | Danger => true,
    }
}

/// The sections that use the wide column: the settings map's ([`crate::screens::settings_map::wide`]).
pub fn wide(section: ServerSection) -> bool {
    crate::screens::settings_map::wide(crate::slots::SectionId::Server(section))
}

/// The group a section's nav row sits under (`workspace.group.*`).
pub fn group_key(section: ServerSection) -> &'static str {
    use ServerSection::*;
    match section {
        Overview | Channels | Emoji => "workspace.group.server",
        Members | Roles | Invites | SelfRoles => "workspace.group.people",
        Bot | NewMembers | Music => "workspace.group.automation",
        ModerationLog | Bans => "workspace.group.moderation",
        Danger => "workspace.group.actions",
    }
}

/// settings/registry.ts `SETTINGS_ICONS`; the redesign's merged sections take the settings map's.
pub fn icon_of(section: ServerSection) -> IconName {
    use ServerSection::*;
    match section {
        Overview => IconName::Server,
        Channels => IconName::Hash,
        Emoji => IconName::Smile,
        Members => IconName::Users,
        Roles => IconName::Shield,
        Invites => IconName::Link,
        SelfRoles => IconName::User,
        Bot => IconName::Bot,
        NewMembers => IconName::UserPlus,
        Music => IconName::Music,
        ModerationLog => IconName::ScrollText,
        Bans => IconName::Ban,
        Danger => IconName::TriangleAlert,
    }
}

/// The label of a section (`workspace.<id>`); the redesign's merged sections take the settings map's ("Emoji & GIFs",
/// "New members").
pub fn label_of(section: ServerSection) -> &'static str {
    use crate::screens::settings_map;
    match section {
        ServerSection::Emoji | ServerSection::NewMembers => {
            settings_map::label(crate::slots::SectionId::Server(section), false)
        }
        _ => t(&format!("workspace.{}", section.id())),
    }
}

/// SettingsNavigation.tsx `navigationSections('server')`: the prototype's order first (Overview, Roles, Invites, Bot, Music),
/// then every other available section in the registry's order.
pub fn nav_sections(access: &Access) -> Vec<ServerSection> {
    use ServerSection::*;
    let first = [Overview, Roles, Invites, Bot, Music];
    let allowed: Vec<ServerSection> = ServerSection::ALL
        .iter()
        .copied()
        .filter(|s| visible(*s, access))
        .collect();
    first
        .iter()
        .copied()
        .filter(|s| allowed.contains(s))
        .chain(allowed.iter().copied().filter(|s| !first.contains(s)))
        .collect()
}

/// ServerSettings.tsx `active`: the requested section if it is allowed, else the first allowed one.
pub fn active_of(requested: Option<ServerSection>, access: &Access) -> Option<ServerSection> {
    let allowed = ServerSection::ALL
        .iter()
        .copied()
        .filter(|s| visible(*s, access))
        .collect::<Vec<_>>();
    requested
        .filter(|r| allowed.contains(r))
        .or_else(|| allowed.first().copied())
}

/// ChannelsSection.tsx `Group`.
pub struct Group<'a> {
    pub category: Option<&'a Channel>,
    pub channels: Vec<&'a Channel>,
}

fn by_order(a: &&Channel, b: &&Channel) -> std::cmp::Ordering {
    a.position.cmp(&b.position).then(a.id.cmp(&b.id))
}

/// ChannelsSection.tsx `groupChannels`: channels with no category first, then each category with its channels, all in
/// position order.
pub fn grouped<'a>(all: &[&'a Channel]) -> Vec<Group<'a>> {
    let mut categories: Vec<&Channel> = all.iter().copied().filter(|c| c.kind == 2).collect();
    categories.sort_by(by_order);
    let rest: Vec<&Channel> = all.iter().copied().filter(|c| c.kind != 2).collect();
    let mut top: Vec<&Channel> = rest
        .iter()
        .copied()
        .filter(|c| {
            c.parent_id
                .is_none_or(|p| !categories.iter().any(|cat| cat.id == p))
        })
        .collect();
    top.sort_by(by_order);
    let mut out = vec![Group {
        category: None,
        channels: top,
    }];
    for category in categories {
        let mut channels: Vec<&Channel> = rest
            .iter()
            .copied()
            .filter(|c| c.parent_id == Some(category.id))
            .collect();
        channels.sort_by(by_order);
        out.push(Group {
            category: Some(category),
            channels,
        });
    }
    out
}

/// The label a row shows: a text channel with its hash.
pub fn shown(c: &Channel) -> String {
    if c.kind == 0 {
        format!("#{}", c.name)
    } else {
        c.name.clone()
    }
}

/// Whether a channel row is the built-in AFK channel (it keeps its place and has no move or delete).
pub fn fixed(c: &Channel, afk: Option<ChannelId>) -> bool {
    c.kind != 2 && is_builtin_afk(c.id, c.position, afk)
}

/// Where a row stands among the movable siblings of its group: the AFK channel is not counted (R-AFK8).
pub fn move_slots(group: &Group<'_>, afk: Option<ChannelId>, c: &Channel) -> (bool, bool) {
    let movable: Vec<&&Channel> = group.channels.iter().filter(|x| !fixed(x, afk)).collect();
    match movable.iter().position(|x| x.id == c.id) {
        Some(i) => (i > 0, i + 1 < movable.len()),
        None => (false, false),
    }
}

/// The category rows move among the categories.
pub fn category_slots(categories: &[&Channel], c: &Channel) -> (bool, bool) {
    match categories.iter().position(|x| x.id == c.id) {
        Some(i) => (i > 0, i + 1 < categories.len()),
        None => (false, false),
    }
}

/// InvitesSection.tsx `inTime`: "in 5 days", "in 3 hours", "in 12 minutes", from `now`. The unit is the largest one
/// left, as the web picks it, but the count is rounded to the nearest, not floored: a 7-day link reads "in 7 days" until
/// 6½ days are left, instead of turning to "in 6 days" a second after it was made. A count that rounds up to the next unit
/// is said in that unit (23 h 40 min is "in 1 day"), so the text never goes back up as time passes.
pub fn in_time(expires: u64, now: u64) -> String {
    match left_of(expires, now) {
        Left::Minutes(m) => tf(
            "serverSettings.invites.in.minutes",
            &[("n", &m.to_string())],
        ),
        Left::Hours(1) => t("serverSettings.invites.in.hour").to_owned(),
        Left::Hours(h) => tf("serverSettings.invites.in.hours", &[("n", &h.to_string())]),
        Left::Days(1) => t("serverSettings.invites.in.day").to_owned(),
        Left::Days(d) => tf("serverSettings.invites.in.days", &[("n", &d.to_string())]),
    }
}

/// The time left as [`in_time`] rounds it, without its "in": "6 days", "3 hours", "12 minutes" (an invite row's
/// "expires in {when}").
pub fn time_left(expires: u64, now: u64) -> String {
    match left_of(expires, now) {
        Left::Minutes(1) => t("settingsRedesign.duration.minute").to_owned(),
        Left::Minutes(m) => tf(
            "settingsRedesign.duration.minutes",
            &[("n", &m.to_string())],
        ),
        Left::Hours(1) => t("settingsRedesign.duration.hour").to_owned(),
        Left::Hours(h) => tf("settingsRedesign.duration.hours", &[("n", &h.to_string())]),
        Left::Days(1) => t("settingsRedesign.duration.day").to_owned(),
        Left::Days(d) => tf("settingsRedesign.duration.days", &[("n", &d.to_string())]),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Left {
    Minutes(u64),
    Hours(u64),
    Days(u64),
}

fn left_of(expires: u64, now: u64) -> Left {
    let left = expires.saturating_sub(now);
    let rounded = |unit: u64| (left + unit / 2) / unit;
    if left >= 86_400 {
        Left::Days(rounded(86_400))
    } else if left >= 3600 {
        match rounded(3600) {
            24 => Left::Days(1),
            h => Left::Hours(h),
        }
    } else {
        match rounded(60).max(1) {
            60 => Left::Hours(1),
            m => Left::Minutes(m),
        }
    }
}

/// InvitesSection.tsx `TTL_OPTIONS`: seconds and the string key of the label. 0 is "never".
pub const TTL_OPTIONS: [(u64, &str); 4] = [
    (3600, "serverSettings.invites.ttl.hour"),
    (86_400, "serverSettings.invites.ttl.day"),
    (604_800, "serverSettings.invites.ttl.week"),
    (0, "serverSettings.invites.ttl.never"),
];
/// `USES_OPTIONS`: 0 is "∞".
pub const USES_OPTIONS: [u64; 3] = [1, 10, 0];
pub const DEFAULT_TTL_S: u64 = 604_800;
pub const DEFAULT_USES: u64 = 10;

/// The label of a use limit.
pub fn uses_label(n: u64) -> String {
    if n == 0 {
        t("serverSettings.invites.uses.unlimited").to_owned()
    } else {
        n.to_string()
    }
}

/// The options someone offers: 0 ("never", "∞") needs Manage server (the instance asks for it).
pub fn ttl_options(manager: bool) -> Vec<(u64, &'static str)> {
    TTL_OPTIONS
        .iter()
        .copied()
        .filter(|(s, _)| *s != 0 || manager)
        .collect()
}

pub fn uses_options(manager: bool) -> Vec<u64> {
    USES_OPTIONS
        .iter()
        .copied()
        .filter(|n| *n != 0 || manager)
        .collect()
}

/// A choice someone without Manage server cannot make falls back to the default.
pub fn clamp_choice(ttl: u64, uses: u64, manager: bool) -> (u64, u64) {
    if manager {
        return (ttl, uses);
    }
    (
        if ttl == 0 { DEFAULT_TTL_S } else { ttl },
        if uses == 0 { DEFAULT_USES } else { uses },
    )
}

/// The note under a made link (InvitesSection.tsx `make`).
pub fn made_note(max_uses: u64, ttl_seconds: u64) -> String {
    let ttl_name = TTL_OPTIONS
        .iter()
        .find(|(s, _)| *s == ttl_seconds)
        .map_or("serverSettings.invites.ttl.week", |(_, k)| k);
    let uses = match max_uses {
        0 => t("serverSettings.invites.note.any").to_owned(),
        1 => t("serverSettings.invites.note.once").to_owned(),
        n => tf(
            "serverSettings.invites.note.times",
            &[("n", &n.to_string())],
        ),
    };
    let expires = if ttl_seconds == 0 {
        t("serverSettings.invites.note.never").to_owned()
    } else {
        tf("serverSettings.invites.note.in", &[("ttl", t(ttl_name))])
    };
    tf(
        "serverSettings.invites.note",
        &[("uses", &uses), ("expires", &expires)],
    )
}

/// One live link's texts: the masked code, its one hint line ("3 of 10 uses · expires in 6 days · made by Ada") and
/// its Revoke button's accessible name.
pub struct InviteTexts {
    pub code: String,
    pub meta: String,
    pub revoke: String,
}

/// `maker` is the name of who made the link, as the members list names them.
pub fn invite_texts(invite: &Invite, host: &str, now: u64, maker: &str) -> InviteTexts {
    let used = invite.uses.to_string();
    let uses = if invite.max_uses == 0 {
        tf("settingsRedesign.invites.usesUnlimited", &[("used", &used)])
    } else {
        tf(
            "settingsRedesign.invites.usesOf",
            &[("used", &used), ("max", &invite.max_uses.to_string())],
        )
    };
    let expires = if invite.expires == 0 {
        t("settingsRedesign.invites.neverExpires").to_owned()
    } else {
        tf(
            "settingsRedesign.invites.expiresIn",
            &[("when", &time_left(invite.expires, now))],
        )
    };
    let date = if invite.expires == 0 {
        t("serverSettings.invites.ttl.never").to_owned()
    } else {
        in_time(invite.expires, now)
    };
    InviteTexts {
        code: tf("serverSettings.invites.code", &[("host", host)]),
        meta: tf(
            "settingsRedesign.invites.meta",
            &[("uses", &uses), ("expires", &expires), ("name", maker)],
        ),
        revoke: tf(
            "admin.invites.revokeLabel",
            &[("name", maker), ("date", &date)],
        ),
    }
}

/// Where the AFK channel sits (the reservation); re-exported for the fixtures' sake.
pub const AFK_POSITION: u32 = AFK_BUILTIN_POSITION;

#[cfg(test)]
mod tests {
    use dilla_client::state::{ChannelGroupState, CommunityId};

    use super::*;

    fn access(f: impl FnOnce(&mut Access)) -> Access {
        let mut a = Access {
            loaded: true,
            ..Access::default()
        };
        f(&mut a);
        a
    }

    /// Integration 3, step 5 (ChannelEditFlow.tsx, Bot v2 Task 22): the "Bot channel" switch is offered on a readable
    /// text channel that is not the AFK channel, to who manages the server; it is on while the catalog lists the channel
    /// among the Bot channels.
    #[test]
    fn the_bot_channel_switch_follows_channel_edit_flow() {
        let manager = access(|a| a.manage_community = true);
        let text = ch(1, 0, None, 0);
        assert!(can_mark_bot_channel(&text, false, &manager));
        assert!(
            !can_mark_bot_channel(&text, true, &manager),
            "the AFK channel"
        );
        assert!(
            !can_mark_bot_channel(&ch(2, 1, None, 0), false, &manager),
            "a voice channel"
        );
        let mut announce = text.clone();
        announce.mode = 1;
        assert!(
            !can_mark_bot_channel(&announce, false, &manager),
            "not a readable one"
        );
        assert!(
            !can_mark_bot_channel(&text, false, &access(|_| {})),
            "not a manager"
        );
        let unloaded = Access {
            manage_community: true,
            ..Access::default()
        };
        assert!(
            !can_mark_bot_channel(&text, false, &unloaded),
            "before the read"
        );
        let mut s = dilla_client::state::AppState::default();
        let community = text.community_id;
        assert!(!is_bot_channel(&s, &text), "no catalog");
        s.bot.catalogs.insert(
            community,
            dilla_client::state::bot::BotCatalogView {
                revision: 1,
                commands: Vec::new(),
                status: dilla_client::state::bot::BotStatus {
                    state: dilla_client::state::bot::BotStatusState::Ready,
                    since: None,
                },
                bot_channels: Some(vec![text.id]),
                bot_user: None,
                fingerprint: None,
            },
        );
        assert!(is_bot_channel(&s, &text));
        assert!(!is_bot_channel(&s, &ch(3, 0, None, 0)));
    }

    /// Part C wave 4 (Task 28): a text channel's history setting offers off, 7 days, 30 days and all, in that order, to
    /// who manages channels; a voice channel or a category has none.
    #[test]
    fn the_channel_setting_offers_four_depths() {
        let options = history_options();
        assert_eq!(
            options,
            vec![
                ("0".to_owned(), "Off"),
                ("7".to_owned(), "Last 7 days"),
                ("30".to_owned(), "Last 30 days"),
                ("-1".to_owned(), "All"),
            ]
        );
        let manager = access(|a| a.manage_channels = true);
        assert!(can_set_history(&ch(1, 0, None, 0), &manager));
        assert!(
            !can_set_history(&ch(2, 1, None, 0), &manager),
            "a voice channel"
        );
        assert!(!can_set_history(&ch(3, 2, None, 0), &manager), "a category");
        assert!(
            !can_set_history(&ch(1, 0, None, 0), &access(|a| a.manage_community = true)),
            "not who manages channels"
        );
    }

    fn ch(id: u8, kind: u8, parent: Option<u8>, position: u32) -> Channel {
        Channel {
            id: ChannelId([id; 16]),
            community_id: CommunityId([9; 16]),
            kind,
            mode: 0,
            name: format!("c{id}"),
            topic: String::new(),
            parent_id: parent.map(|p| ChannelId([p; 16])),
            position,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::None,
            private: false,
        }
    }

    #[test]
    fn no_section_shows_before_the_permissions_are_read() {
        let unread = Access::default();
        for s in ServerSection::ALL {
            assert!(!visible(*s, &unread), "{s:?}");
        }
        assert_eq!(active_of(Some(ServerSection::Danger), &unread), None);
    }

    #[test]
    fn a_plain_member_sees_members_self_roles_and_danger() {
        let a = access(|_| {});
        let shown: Vec<_> = ServerSection::ALL
            .iter()
            .filter(|s| visible(**s, &a))
            .map(|s| s.id())
            .collect();
        assert_eq!(shown, ["members", "selfRoles", "danger"]);
        assert_eq!(active_of(None, &a), Some(ServerSection::Members));
    }

    /// Ruling R6 (emoji batch): Emoji is a Manage server section, as the soundboard's and the GIFs'; no one else is offered it.
    #[test]
    fn emoji_section_is_for_manage_server_only() {
        let manage = access(|a| a.manage_community = true);
        assert!(visible(ServerSection::Emoji, &manage));
        assert!(nav_sections(&manage).contains(&ServerSection::Emoji));
        for others in [
            access(|_| {}),
            access(|a| {
                a.manage_channels = true;
                a.manage_roles = true;
                a.create_invite = true;
                a.ban_members = true;
                a.view_audit_log = true;
            }),
        ] {
            assert!(!visible(ServerSection::Emoji, &others));
            assert!(!nav_sections(&others).contains(&ServerSection::Emoji));
        }
        assert!(!visible(
            ServerSection::Emoji,
            &Access {
                loaded: false,
                manage_community: true,
                ..Access::default()
            }
        ));
        assert_eq!(group_key(ServerSection::Emoji), "workspace.group.server");
        // The settings redesign: Emoji & GIFs.
        assert_eq!(label_of(ServerSection::Emoji), "Emoji & GIFs");
    }

    #[test]
    fn each_permission_shows_its_own_sections() {
        let manage = access(|a| a.manage_community = true);
        for s in [
            ServerSection::Overview,
            ServerSection::Emoji,
            ServerSection::Bot,
            ServerSection::NewMembers,
            ServerSection::Music,
        ] {
            assert!(visible(s, &manage), "{s:?}");
        }
        // New members is Manage server's alone (its join-role group also needs Manage roles, inside the section).
        let both = access(|a| {
            a.manage_community = true;
            a.manage_roles = true;
        });
        assert!(visible(ServerSection::NewMembers, &both));
        assert!(visible(ServerSection::Roles, &both));
        assert!(!visible(ServerSection::Channels, &both));
        assert!(visible(
            ServerSection::Channels,
            &access(|a| a.manage_channels = true)
        ));
        assert!(visible(
            ServerSection::Invites,
            &access(|a| a.create_invite = true)
        ));
        assert!(visible(
            ServerSection::Bans,
            &access(|a| a.ban_members = true)
        ));
        assert!(visible(
            ServerSection::ModerationLog,
            &access(|a| a.view_audit_log = true)
        ));
    }

    #[test]
    fn the_nav_lists_the_prototype_order_first() {
        let all = access(|a| {
            a.manage_community = true;
            a.manage_roles = true;
            a.manage_channels = true;
            a.create_invite = true;
            a.ban_members = true;
            a.view_audit_log = true;
        });
        let ids: Vec<_> = nav_sections(&all).iter().map(|s| s.id()).collect();
        assert_eq!(
            ids,
            [
                "overview",
                "roles",
                "invites",
                "bot",
                "music",
                "channels",
                "emoji",
                "members",
                "selfRoles",
                "newMembers",
                "bans",
                "moderationLog",
                "danger"
            ]
        );
    }

    #[test]
    fn a_lost_section_falls_back_to_the_first_allowed() {
        let a = access(|a| a.create_invite = true);
        assert_eq!(
            active_of(Some(ServerSection::Overview), &a),
            Some(ServerSection::Members)
        );
        assert_eq!(
            active_of(Some(ServerSection::Invites), &a),
            Some(ServerSection::Invites)
        );
    }

    #[test]
    fn channels_are_grouped_by_category_in_position_order() {
        let list = [
            ch(10, 2, None, 5),
            ch(11, 2, None, 2),
            ch(1, 0, Some(10), 3),
            ch(2, 0, Some(10), 1),
            ch(3, 0, None, 4),
            ch(4, 1, Some(99), 0), // a parent that is no category: top level
        ];
        let refs: Vec<&Channel> = list.iter().collect();
        let groups = grouped(&refs);
        let names = |g: &Group<'_>| {
            g.channels
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        assert!(groups[0].category.is_none());
        assert_eq!(names(&groups[0]), ["c4", "c3"]);
        assert_eq!(groups[1].category.unwrap().name, "c11");
        assert!(groups[1].channels.is_empty());
        assert_eq!(groups[2].category.unwrap().name, "c10");
        assert_eq!(names(&groups[2]), ["c2", "c1"]);
    }

    #[test]
    fn the_afk_row_has_no_moves_and_is_not_counted() {
        let list = [
            ch(1, 0, None, 0),
            ch(2, 0, None, 1),
            ch(3, 1, None, AFK_POSITION),
        ];
        let refs: Vec<&Channel> = list.iter().collect();
        let groups = grouped(&refs);
        let afk = Some(ChannelId([3; 16]));
        assert!(fixed(&list[2], afk));
        assert_eq!(move_slots(&groups[0], afk, &list[0]), (false, true));
        assert_eq!(move_slots(&groups[0], afk, &list[1]), (true, false));
        assert_eq!(move_slots(&groups[0], afk, &list[2]), (false, false));
    }

    #[test]
    fn a_text_channel_shows_its_hash() {
        assert_eq!(shown(&ch(1, 0, None, 0)), "#c1");
        assert_eq!(shown(&ch(2, 1, None, 0)), "c2");
    }

    #[test]
    fn an_expiry_reads_in_days_hours_or_minutes() {
        assert_eq!(in_time(1000 + 86_400, 1000), "in 1 day");
        assert_eq!(in_time(1000 + 5 * 86_400 + 99, 1000), "in 5 days");
        assert_eq!(in_time(1000 + 3600, 1000), "in 1 hour");
        assert_eq!(in_time(1000 + 3 * 3600, 1000), "in 3 hours");
        assert_eq!(in_time(1000 + 12 * 60, 1000), "in 12 minutes");
        assert_eq!(time_left(1000 + 6 * 86_400, 1000), "6 days");
        assert_eq!(time_left(1000 + 86_400, 1000), "1 day");
        assert_eq!(time_left(1000 + 3 * 3600, 1000), "3 hours");
        assert_eq!(time_left(1000 + 12 * 60, 1000), "12 minutes");
        assert_eq!(time_left(1000 + 60, 1000), "1 minute");
        assert_eq!(time_left(1000 + 3600, 1000), "1 hour");
    }

    #[test]
    fn a_new_link_keeps_its_whole_expiry_and_never_counts_up() {
        // Made with "7 days": a minute (or a second) later it still reads 7 days; the floor read 6.
        assert_eq!(in_time(604_800, 60), "in 7 days");
        assert_eq!(in_time(604_800, 1), "in 7 days");
        assert_eq!(in_time(604_800, 43_199), "in 7 days");
        assert_eq!(in_time(604_800, 43_201), "in 6 days");
        // A count that rounds up to the next unit is said in it.
        assert_eq!(in_time(86_399, 0), "in 1 day");
        assert_eq!(in_time(23 * 3600 + 40 * 60, 0), "in 1 day");
        assert_eq!(in_time(3599, 0), "in 1 hour");
        assert_eq!(in_time(90 * 60, 0), "in 2 hours");
        assert_eq!(in_time(10, 0), "in 1 minutes");
        // Never up as time passes, over the whole first week.
        let mut last = u64::MAX;
        for now in (0..604_800).step_by(97) {
            let s = in_time(604_800, now);
            let n: u64 = s.split(' ').nth(1).unwrap().parse().unwrap();
            let unit = if s.contains("day") {
                86_400
            } else if s.contains("hour") {
                3600
            } else {
                60
            };
            assert!(n * unit <= last, "{now}: {s}");
            last = n * unit;
        }
        assert_eq!(in_time(1000 + 5, 1000), "in 1 minutes");
        assert_eq!(in_time(5, 1000), "in 1 minutes");
    }

    #[test]
    fn never_and_unlimited_are_for_those_who_manage_the_server() {
        assert_eq!(ttl_options(true).len(), 4);
        assert_eq!(ttl_options(false).len(), 3);
        assert_eq!(uses_options(true), [1, 10, 0]);
        assert_eq!(uses_options(false), [1, 10]);
        assert_eq!(clamp_choice(0, 0, false), (DEFAULT_TTL_S, DEFAULT_USES));
        assert_eq!(clamp_choice(0, 0, true), (0, 0));
        assert_eq!(clamp_choice(3600, 1, false), (3600, 1));
    }

    #[test]
    fn the_made_note_says_uses_and_expiry() {
        assert_eq!(
            made_note(10, 604_800),
            "It can be used 10 times and expires in 7 days. The link is shown only once."
        );
        assert_eq!(
            made_note(1, 3600),
            "It can be used 1 time and expires in 1 hour. The link is shown only once."
        );
        assert_eq!(
            made_note(0, 0),
            "It can be used any number of times and expires never. The link is shown only once."
        );
    }

    #[test]
    fn a_live_link_shows_its_uses_and_expiry() {
        let invite = Invite {
            id: dilla_client::state::server_admin::InviteId([1; 16]),
            created_by: None,
            max_uses: 10,
            uses: 3,
            created: 0,
            expires: 1000 + 2 * 86_400,
        };
        let t = invite_texts(&invite, "d.example", 1000, "Ada");
        assert_eq!(t.code, "d.example/i/••••");
        assert_eq!(t.meta, "3 of 10 uses · expires in 2 days · made by Ada");
        assert_eq!(t.revoke, "revoke the link by Ada that expires in 2 days");
        let forever = Invite {
            max_uses: 0,
            expires: 0,
            ..invite
        };
        let t = invite_texts(&forever, "d.example", 1000, "Ada");
        assert_eq!(t.meta, "3 uses, no limit · never expires · made by Ada");
        assert_eq!(t.revoke, "revoke the link by Ada that expires never");
    }
}
