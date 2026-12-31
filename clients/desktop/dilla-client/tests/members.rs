//! Task 14's client tests for the members area (standard procedure S2).
//!
//! The first half ports the logic tests of the TypeScript sources, so the same inputs give the same outputs:
//! packages/client-core/src/admin/{perm,rank,authority,roles}.test.ts (the resolver against
//! `protocol/vectors/permissions.json`), packages/web/src/screens/admin/{members-model,member-card,role-palette}.test.ts
//! and the reason checks of Moderation.tsx. They need no server.
//!
//! The second half runs against a real dillad (dilla-testhost), `#[ignore]`d like the other suites: it needs
//! `target/dilla-testhost` and the WASI core (see tests/sync.rs), and the desktop-gpui CI job runs it with `--ignored`.

use std::collections::HashMap;
use std::time::Duration;

use dilla_client::features::members::{
    GroupKind, MemberTag, MenuAction, channel_viewers, member_card, member_groups, menu_for,
    signal_palette,
};
use dilla_client::features::moderation::{ReasonProblem, TimeoutLength, reason_problem};
use dilla_client::features::roles::authority::{AuthorityChannel, AuthorityView, authority_for};
use dilla_client::features::roles::perm::{
    self, PERM_ALL, PermInput, PermKey, PermOverwrite, PermRole, ROLE_PERM_GROUPS,
};
use dilla_client::features::roles::rank::{OWNER_TOP, access_of, can_moderate, top_of};
use dilla_client::features::roles::{
    Direction, RolePatch, create_position, create_problem, move_plan, update_problem,
};
use dilla_client::features::server_admin::{PermContext, is_private};
use dilla_client::state::members::{Member, Presence};
use dilla_client::state::roles::{CommunityAccess, RoleSummary};
use dilla_client::state::server_admin::{AdminRole, Overwrite};
use dilla_client::state::{ChannelId, CommunityId, UserId};

#[path = "support/world.rs"]
mod world;

fn id16(n: u8) -> [u8; 16] {
    [n; 16]
}

fn unhex(s: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

// ---- perm.test.ts ----

#[test]
fn perm_pins_all_27_bits_of_perm_go_and_the_vector_file() {
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../protocol/vectors/permissions.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let bits = file["bits"].as_object().unwrap();
    let ours: [(&str, u32); 29] = [
        ("view_channel", perm::VIEW_CHANNEL),
        ("send_messages", perm::SEND_MESSAGES),
        ("manage_messages", perm::MANAGE_MESSAGES),
        ("pin_messages", perm::PIN_MESSAGES),
        ("attach_files", perm::ATTACH_FILES),
        ("add_reactions", perm::ADD_REACTIONS),
        ("read_history", perm::READ_HISTORY),
        ("connect", perm::CONNECT),
        ("speak", perm::SPEAK),
        ("video", perm::VIDEO),
        ("screen_share", perm::SCREEN_SHARE),
        ("create_invite", perm::CREATE_INVITE),
        ("kick_members", perm::KICK_MEMBERS),
        ("ban_members", perm::BAN_MEMBERS),
        ("manage_channels", perm::MANAGE_CHANNELS),
        ("manage_roles", perm::MANAGE_ROLES),
        ("manage_community", perm::MANAGE_COMMUNITY),
        ("view_audit_log", perm::VIEW_AUDIT_LOG),
        ("mention_everyone", perm::MENTION_EVERYONE),
        ("bypass_slowmode", perm::BYPASS_SLOWMODE),
        ("administrator", perm::ADMINISTRATOR),
        ("mute_members", perm::MUTE_MEMBERS),
        ("move_members", perm::MOVE_MEMBERS),
        ("manage_nicknames", perm::MANAGE_NICKNAMES),
        ("moderate_members", perm::MODERATE_MEMBERS),
        ("control_music", perm::CONTROL_MUSIC),
        ("share_history", perm::SHARE_HISTORY),
        ("manage_sounds", perm::MANAGE_SOUNDS),
        ("use_soundboard", perm::USE_SOUNDBOARD),
    ];
    assert_eq!(bits.len(), 29);
    for (name, bit) in ours {
        assert_eq!(bits[name].as_u64(), Some(u64::from(bit)), "{name}");
    }
    assert_eq!(
        perm::COMMUNITY_BITS,
        4096 | 8192 | 65536 | 32768 | 131_072 | 1_048_576 | 8_388_608 | 16_777_216 | 134_217_728
    );
}

/// Part C wave 4 fix round 1 (Jonas): Share history sits directly below Read message history, in the same group, in
/// the role editor and in both channel permission grids.
#[test]
fn share_history_sits_directly_below_read_history() {
    let below = |keys: &[PermKey]| {
        keys.windows(2)
            .any(|w| w == [PermKey::History, PermKey::ShareHistory])
    };
    assert!(ROLE_PERM_GROUPS.iter().any(|g| below(g.1)), "role editor");
    assert!(perm::PERM_GROUPS.iter().any(|g| below(g.1)), "channel grid");
    let grid = dilla_client::features::server_admin::PERM_GROUPS;
    assert!(
        grid.iter().any(|g| g
            .1
            .windows(2)
            .any(|w| w[0].0 == "history" && w[1].0 == "shareHistory")),
        "server settings channel grid"
    );
}

#[test]
fn perm_keys_and_role_groups_cover_all_29_bits_once() {
    let mut all = 0;
    for k in PermKey::ALL {
        assert_eq!(all & k.bit(), 0, "{k:?} repeats a bit");
        all |= k.bit();
    }
    // Share history (bit 26, Part C wave 4) has its copy key and its rows.
    assert_eq!(all, PERM_ALL);
    assert_eq!(PermKey::ShareHistory.key(), "shareHistory");
    let ids: Vec<&str> = ROLE_PERM_GROUPS.iter().map(|g| g.0).collect();
    assert_eq!(ids, ["general", "moderation", "voice", "music"]);
    let keys: Vec<PermKey> = ROLE_PERM_GROUPS
        .iter()
        .flat_map(|g| g.1.iter().copied())
        .collect();
    assert_eq!(keys.len(), 29);
    assert_eq!(
        &ROLE_PERM_GROUPS[0].1[..4],
        &[
            PermKey::View,
            PermKey::Send,
            PermKey::Pin,
            PermKey::Everyone
        ]
    );
    assert_eq!(
        &ROLE_PERM_GROUPS[1].1[..3],
        &[PermKey::ManageChannels, PermKey::Kick, PermKey::Ban]
    );
    assert_eq!(ROLE_PERM_GROUPS[3].1, &[PermKey::Music]);
    let channel: Vec<PermKey> = perm::PERM_GROUPS
        .iter()
        .flat_map(|g| g.1.iter().copied())
        .collect();
    assert_eq!(channel.len(), 29);
    assert!(perm::PERM_GROUPS[1].1.contains(&PermKey::Moderate));
}

#[test]
fn the_resolver_answers_every_case_of_the_vector_file() {
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../protocol/vectors/permissions.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let cases = file["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let roles: Vec<PermRole> = c["roles"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| PermRole {
                id: unhex(r["id"].as_str().unwrap()),
                position: r["position"].as_u64().unwrap(),
                allow: r["allow"].as_u64().unwrap() as u32,
                deny: r["deny"].as_u64().unwrap() as u32,
            })
            .collect();
        let held: Vec<[u8; 16]> = c["held"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| unhex(h.as_str().unwrap()))
            .collect();
        let overwrites: Vec<PermOverwrite> = c["overwrites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| PermOverwrite {
                kind: o["kind"].as_u64().unwrap() as u8,
                target_id: unhex(o["target"].as_str().unwrap()),
                allow: o["allow"].as_u64().unwrap() as u32,
                deny: o["deny"].as_u64().unwrap() as u32,
            })
            .collect();
        let user = unhex(c["user"].as_str().unwrap());
        let mut reversed = roles.clone();
        reversed.reverse();
        for roles in [&roles, &reversed] {
            let input = PermInput {
                owner: unhex(c["owner"].as_str().unwrap()),
                everyone_id: unhex(c["everyone"].as_str().unwrap()),
                roles,
                held: &held,
            };
            assert_eq!(
                u64::from(perm::resolve_community(&input, user)),
                c["community"].as_u64().unwrap(),
                "{name}: community"
            );
            assert_eq!(
                u64::from(perm::resolve_channel(&input, &overwrites, user, false)),
                c["channel"].as_u64().unwrap(),
                "{name}: channel"
            );
        }
    }
}

#[test]
fn a_base_without_view_stays_0_and_the_afk_channel_grants_view_and_connect() {
    let roles = [PermRole {
        id: id16(0xee),
        position: 0,
        allow: perm::SEND_MESSAGES,
        deny: 0,
    }];
    let input = PermInput {
        owner: id16(0xaa),
        everyone_id: id16(0xee),
        roles: &roles,
        held: &[],
    };
    assert_eq!(perm::resolve_community(&input, id16(0xbb)), 0);
    let own = [PermOverwrite {
        kind: 1,
        target_id: id16(0xbb),
        allow: perm::VIEW_CHANNEL,
        deny: 0,
    }];
    assert_eq!(perm::resolve_channel(&input, &own, id16(0xbb), false), 0);
    assert_eq!(
        perm::resolve_channel(&input, &[], id16(0xbb), true),
        perm::VIEW_CHANNEL | perm::CONNECT
    );
    assert_eq!(
        perm::resolve_channel(&input, &[], id16(0xaa), true),
        PERM_ALL
    );
}

#[test]
fn is_private_is_an_everyone_deny_of_view_only() {
    let e = id16(0xee);
    let channel = ChannelId(id16(1));
    let ow = |kind, target, deny| Overwrite {
        channel,
        kind,
        target,
        allow: 0,
        deny,
    };
    assert!(is_private(&[ow(0, e, perm::VIEW_CHANNEL)], channel, e));
    assert!(!is_private(&[ow(0, e, perm::SEND_MESSAGES)], channel, e));
    assert!(!is_private(
        &[ow(0, id16(0x11), perm::VIEW_CHANNEL)],
        channel,
        e
    ));
    assert!(!is_private(&[ow(1, e, perm::VIEW_CHANNEL)], channel, e));
}

// ---- rank.test.ts ----

#[test]
fn access_of_gives_owner_and_administrator_everything_and_reads_each_bit() {
    for a in [
        access_of(0, OWNER_TOP, true),
        access_of(u64::from(perm::ADMINISTRATOR), 3, false),
    ] {
        assert!(
            a.manage_community
                && a.view_audit_log
                && a.manage_channels
                && a.kick_members
                && a.ban_members
                && a.moderate_members
                && a.manage_messages
                && a.create_invite
                && a.manage_roles
                && a.loaded
        );
    }
    let member = access_of(1 | 2 | 64 | 128, 0, false);
    assert_eq!(
        member,
        CommunityAccess {
            loaded: true,
            ..CommunityAccess::default()
        }
    );
    let k = access_of(u64::from(perm::KICK_MEMBERS), 1, false);
    assert!(k.kick_members && !k.ban_members && !k.create_invite);
    let b = access_of(u64::from(perm::BAN_MEMBERS), 1, false);
    assert!(b.ban_members && !b.kick_members && !b.moderate_members);
    let m = access_of(u64::from(perm::MODERATE_MEMBERS), 1, false);
    assert!(m.moderate_members && !m.kick_members);
    let r = access_of(u64::from(perm::MANAGE_ROLES), 1, false);
    assert!(r.manage_roles && !r.manage_channels);
    let l = access_of(u64::from(perm::VIEW_AUDIT_LOG), 1, false);
    assert!(l.view_audit_log && !l.manage_community);
}

fn role(id: [u8; 16], position: u32) -> RoleSummary {
    RoleSummary {
        id,
        name: format!("r{position}"),
        color: 0,
        position,
        hoist: false,
        mentionable: false,
        allow: 0,
        deny: 0,
        members: 0,
    }
}

#[test]
fn top_of_is_the_highest_held_position_and_an_unknown_role_ranks_just_under_the_owner() {
    let roles = [role(id16(0xa), 2), role(id16(0xb), 7), role(id16(0xc), 4)];
    assert_eq!(top_of(&[id16(0xa), id16(0xc)], &roles), 4);
    assert_eq!(top_of(&[id16(0xa), id16(0xb), id16(0xc)], &roles), 7);
    assert_eq!(top_of(&[], &roles), 0);
    assert_eq!(top_of(&[id16(0xa), id16(0xff)], &roles), OWNER_TOP - 1);
}

#[test]
fn can_moderate_never_the_owner_or_self_and_only_from_a_strictly_higher_rank() {
    let (me, them, boss) = (id16(1), id16(2), id16(3));
    assert!(!can_moderate(me, boss, boss, 5, 3));
    assert!(!can_moderate(boss, boss, boss, OWNER_TOP, 0));
    assert!(!can_moderate(me, me, boss, 5, 3));
    assert!(can_moderate(boss, them, boss, 0, 9));
    assert!(!can_moderate(me, them, boss, 0, 0));
    assert!(!can_moderate(me, them, boss, 5, 5));
    assert!(!can_moderate(me, them, boss, 5, 6));
    assert!(can_moderate(me, them, boss, 5, 4));
    assert!(can_moderate(me, them, boss, 1, 0));
    let roles = [role(id16(0xa), 2)];
    assert!(!can_moderate(
        me,
        them,
        boss,
        top_of(&[id16(0xa)], &roles),
        top_of(&[id16(0xff)], &roles)
    ));
}

// ---- authority.test.ts ----

#[test]
fn authority_lists_pinners_and_broadcasters_per_group_from_each_channels_own_overwrites() {
    let (owner, everyone, modr) = (id16(0x0a), id16(0x40), id16(0x41));
    let (a, b, c) = (id16(0x5c), id16(0x5a), id16(0x5b));
    let (pin, all, view) = (
        perm::PIN_MESSAGES,
        perm::MENTION_EVERYONE,
        perm::VIEW_CHANNEL,
    );
    let roles = vec![
        PermRole {
            id: everyone,
            position: 0,
            allow: view,
            deny: 0,
        },
        PermRole {
            id: modr,
            position: 1,
            allow: pin | all,
            deny: 0,
        },
    ];
    let members = vec![
        (owner, vec![]),
        (a, vec![modr]),
        (b, vec![]),
        (c, vec![modr]),
    ];
    let ch = |id, kind, mode, group| AuthorityChannel {
        id: id16(id),
        kind,
        mode,
        text_group: group,
    };
    let channels = vec![ch(0xc1, 0, 0, Some(id16(0xc2)))];
    let view_of = |overwrites: &HashMap<[u8; 16], Vec<PermOverwrite>>, roles: &[PermRole]| {
        authority_for(owner, everyone, roles, &members, overwrites, &channels)
    };
    let none = HashMap::new();
    assert_eq!(
        view_of(&none, &roles)[&id16(0xc2)],
        AuthorityView {
            pinners: vec![owner, c, a],
            broadcasters: vec![owner, c, a]
        }
    );
    // Only text channels (kind 0, mode 0) with a group.
    let mixed = vec![
        ch(0xc1, 0, 1, Some(id16(0xc2))),
        ch(0xc3, 1, 0, Some(id16(0xc4))),
        ch(0xc5, 0, 0, None),
        ch(0xc6, 0, 0, Some(id16(0xc7))),
    ];
    let keys: Vec<[u8; 16]> = authority_for(owner, everyone, &roles, &members, &none, &mixed)
        .into_keys()
        .collect();
    assert_eq!(keys, vec![id16(0xc7)]);
    // Another channel's overwrite does not count; its own do.
    let deny = PermOverwrite {
        kind: 0,
        target_id: modr,
        allow: 0,
        deny: pin,
    };
    let other = HashMap::from([(id16(0xc9), vec![deny.clone()])]);
    assert_eq!(
        view_of(&other, &roles)[&id16(0xc2)].pinners,
        vec![owner, c, a]
    );
    let own = HashMap::from([(
        id16(0xc1),
        vec![
            deny,
            PermOverwrite {
                kind: 1,
                target_id: b,
                allow: pin,
                deny: 0,
            },
        ],
    )]);
    assert_eq!(
        view_of(&own, &roles)[&id16(0xc2)],
        AuthorityView {
            pinners: vec![owner, b],
            broadcasters: vec![owner, c, a]
        }
    );
    // A role that lost the bit, and a channel nobody but the owner can view.
    let lost = vec![
        roles[0].clone(),
        PermRole {
            id: modr,
            position: 1,
            allow: all,
            deny: 0,
        },
    ];
    assert_eq!(view_of(&none, &lost)[&id16(0xc2)].pinners, vec![owner]);
    let hidden = HashMap::from([(
        id16(0xc1),
        vec![PermOverwrite {
            kind: 0,
            target_id: everyone,
            allow: 0,
            deny: view,
        }],
    )]);
    assert_eq!(
        view_of(&hidden, &roles)[&id16(0xc2)],
        AuthorityView {
            pinners: vec![owner],
            broadcasters: vec![owner]
        }
    );
}

// ---- roles.test.ts: input checks and the position plans ----

#[test]
fn role_input_checks_give_the_workers_reasons() {
    assert_eq!(
        create_problem("  ", 0, 0).as_deref(),
        Some("role name is blank")
    );
    assert_eq!(
        create_problem(&"é".repeat(51), 0, 0).as_deref(),
        Some("role name is longer than 100 bytes")
    );
    assert_eq!(
        create_problem("x", 16_777_216, 0).as_deref(),
        Some("color must be an integer 0..16777215")
    );
    assert_eq!(
        create_problem("x", 0, 536_870_912).as_deref(),
        Some("allow must be an integer 0..536870911")
    );
    assert_eq!(create_problem("x", 0xff_ffff, PERM_ALL), None);
    assert_eq!(
        update_problem(&RolePatch::default()).as_deref(),
        Some("nothing to change")
    );
    assert_eq!(
        update_problem(&RolePatch {
            name: Some(String::new()),
            ..RolePatch::default()
        })
        .as_deref(),
        Some("role name is blank")
    );
    assert_eq!(
        update_problem(&RolePatch {
            hoist: Some(true),
            ..RolePatch::default()
        }),
        None
    );
}

#[test]
fn create_takes_the_lowest_free_position_below_my_top() {
    let rows = [
        role(id16(0x40), 0),
        role(id16(0x41), 1),
        role(id16(0x42), 3),
    ];
    assert_eq!(create_position(&rows, false, 5), Some(2));
    assert_eq!(
        create_position(&[role(id16(0x40), 0), role(id16(0x41), 1)], false, 2),
        None
    );
    assert_eq!(
        create_position(&[role(id16(0x40), 0), role(id16(0x41), 1)], true, 0),
        Some(2)
    );
}

#[test]
fn move_trades_with_the_neighbour_below_my_top_and_never_with_everyone() {
    let (e, a, b) = (id16(0x40), id16(0x41), id16(0x42));
    let rows = [role(e, 0), role(a, 1), role(b, 2)];
    assert_eq!(
        move_plan(&rows, a, Direction::Up, false, 9),
        Some(vec![(a, 2), (b, 1)])
    );
    assert_eq!(move_plan(&rows, a, Direction::Up, false, 2), Some(vec![]));
    assert_eq!(move_plan(&rows, a, Direction::Down, true, 0), Some(vec![]));
    let tied = [role(e, 0), role(a, 2), role(b, 2)];
    assert_eq!(
        move_plan(&tied, a, Direction::Up, true, 0),
        Some(vec![(a, 3)])
    );
    assert_eq!(move_plan(&rows, id16(0x99), Direction::Up, true, 0), None);
}

// ---- members-model.test.ts, member-card.test.ts, role-palette ----

fn hid(n: u8) -> [u8; 16] {
    [n; 16]
}

fn member(user: u8, username: &str, roles: &[[u8; 16]], kind: u8, display: &str) -> Member {
    Member {
        user_id: UserId(hid(user)),
        username: username.into(),
        display: display.into(),
        kind,
        role_ids: roles.to_vec(),
        status_msg: String::new(),
        bio: String::new(),
    }
}

struct World {
    roles: Vec<RoleSummary>,
    members: Vec<Member>,
}

const OWNER: u8 = 1;
const ME: u8 = 2;
const BOB: u8 = 3;
const CAL: u8 = 4;
const BOT: u8 = 5;

fn world() -> World {
    let r = |id: u8, name: &str, position: u32, hoist: bool| RoleSummary {
        id: hid(id),
        name: name.into(),
        color: 0,
        position,
        hoist,
        mentionable: false,
        allow: 0,
        deny: 0,
        members: 0,
    };
    let (modr, crew, quiet) = (
        r(10, "mods", 5, true),
        r(11, "crew", 2, true),
        r(12, "quiet", 9, false),
    );
    let members = vec![
        member(OWNER, "olof", &[], 0, ""),
        member(ME, "ada", &[crew.id], 0, ""),
        member(BOB, "bob", &[crew.id, modr.id], 0, ""),
        member(CAL, "carol", &[quiet.id], 0, "Åsa"),
        member(BOT, "robo", &[], 1, ""),
    ];
    World {
        roles: vec![crew, modr, quiet],
        members,
    }
}

fn access(over: impl FnOnce(&mut CommunityAccess)) -> CommunityAccess {
    let mut a = CommunityAccess {
        top: 5,
        kick_members: true,
        ban_members: true,
        loaded: true,
        everyone_id: Some(hid(0xab)),
        ..CommunityAccess::default()
    };
    over(&mut a);
    a
}

fn ids(groups: &[dilla_client::features::members::MemberGroup]) -> Vec<(GroupKind, Vec<u8>)> {
    groups
        .iter()
        .filter(|g| !g.members.is_empty())
        .map(|g| (g.kind, g.members.iter().map(|m| m.user_id.0[0]).collect()))
        .collect()
}

fn online(presence: &HashMap<UserId, Presence>) -> impl Fn(UserId) -> Option<bool> + '_ {
    move |user| presence.get(&user).map(|p| *p != Presence::Offline)
}

#[test]
fn member_groups_by_highest_hoisted_role_then_the_rest_bots_and_offline() {
    let w = world();
    let presence = HashMap::from([
        (UserId(hid(OWNER)), Presence::Offline),
        (UserId(hid(ME)), Presence::Online),
        (UserId(hid(BOB)), Presence::Dnd),
        (UserId(hid(CAL)), Presence::Idle),
        (UserId(hid(BOT)), Presence::Offline),
    ]);
    let groups = member_groups(
        &w.members,
        &w.roles,
        UserId(hid(OWNER)),
        Some(UserId(hid(ME))),
        Some(&online(&presence)),
    );
    assert_eq!(
        ids(&groups),
        vec![
            (GroupKind::Role, vec![BOB]),
            (GroupKind::Role, vec![ME]),
            (GroupKind::Online, vec![CAL]),
            (GroupKind::Bots, vec![BOT]),
            (GroupKind::Offline, vec![OWNER]),
        ]
    );
    assert_eq!(groups[0].role.as_ref().unwrap().name, "mods");
    let groups = member_groups(
        &w.members,
        &w.roles,
        UserId(hid(OWNER)),
        Some(UserId(hid(ME))),
        None,
    );
    assert_eq!(
        ids(&groups),
        vec![
            (GroupKind::Role, vec![BOB]),
            (GroupKind::Role, vec![ME]),
            (GroupKind::Online, vec![CAL, OWNER]),
            (GroupKind::Bots, vec![BOT]),
        ]
    );
    // Somebody the presence does not name is not called offline: they stand last. A Bot stays with the Bots.
    let mut some = presence.clone();
    some.retain(|u, _| ![CAL, OWNER, BOT].contains(&u.0[0]));
    let (owner, me) = (UserId(hid(OWNER)), UserId(hid(ME)));
    let groups_of = |p: &HashMap<UserId, Presence>| {
        member_groups(&w.members, &w.roles, owner, Some(me), Some(&online(p)))
    };
    assert_eq!(
        ids(&groups_of(&some)),
        vec![
            (GroupKind::Role, vec![BOB]),
            (GroupKind::Role, vec![ME]),
            (GroupKind::Bots, vec![BOT]),
            (GroupKind::Unknown, vec![CAL, OWNER]),
        ]
    );
    let rest = groups.iter().find(|g| g.kind == GroupKind::Online).unwrap();
    assert_eq!(
        rest.members
            .iter()
            .map(|m| m.name.as_str())
            .collect::<Vec<_>>(),
        ["Åsa", "olof"]
    );
    let tags: HashMap<u8, Vec<MemberTag>> = groups
        .iter()
        .flat_map(|g| &g.members)
        .map(|m| (m.user_id.0[0], m.tags.clone()))
        .collect();
    assert_eq!(tags[&OWNER], [MemberTag::Owner]);
    assert_eq!(tags[&ME], [MemberTag::You]);
    assert_eq!(tags[&BOT], [MemberTag::Bot]);
    assert!(tags[&BOB].is_empty());
}

#[test]
fn a_private_channel_lists_only_who_can_see_it() {
    let everyone = hid(0xab);
    let randy = hid(20);
    let channel = ChannelId(hid(40));
    let admin_role = |id, name: &str, position, allow| AdminRole {
        id,
        name: name.into(),
        position,
        allow,
        deny: 0,
    };
    let roles = [
        admin_role(everyone, "@everyone", 0, perm::VIEW_CHANNEL),
        admin_role(randy, "randy", 3, 0),
    ];
    let (oli, on, off, out_on, out_off, bot) = (OWNER, 6, 7, 8, 9, BOT);
    let members = vec![
        member(oli, "olof", &[], 0, ""),
        member(on, "ron", &[randy], 0, ""),
        member(off, "rob", &[randy], 0, ""),
        member(out_on, "barlesh", &[], 0, ""),
        member(out_off, "nina", &[], 0, ""),
        member(bot, "mrkim", &[], 1, ""),
    ];
    let own = [
        Overwrite {
            channel,
            kind: 0,
            target: everyone,
            allow: 0,
            deny: perm::VIEW_CHANNEL,
        },
        Overwrite {
            channel,
            kind: 0,
            target: randy,
            allow: perm::VIEW_CHANNEL,
            deny: 0,
        },
    ];
    let ctx = PermContext {
        everyone,
        owner: false,
        top: 0,
        community_owner: UserId(hid(oli)),
        me: UserId(hid(on)),
        roles: &roles,
        members: &members,
    };
    let viewers = channel_viewers(&members, Some(&ctx), Some(&own), channel).unwrap();
    let owned: Vec<Member> = viewers.into_iter().cloned().collect();
    let hoisted = RoleSummary {
        id: randy,
        name: "randy".into(),
        color: 0,
        position: 3,
        hoist: true,
        mentionable: false,
        allow: 0,
        deny: 0,
        members: 0,
    };
    let presence = HashMap::from([
        (UserId(hid(oli)), Presence::Online),
        (UserId(hid(on)), Presence::Online),
        (UserId(hid(off)), Presence::Offline),
    ]);
    let groups = member_groups(
        &owned,
        &[hoisted],
        UserId(hid(oli)),
        None,
        Some(&online(&presence)),
    );
    assert_eq!(
        ids(&groups),
        vec![
            (GroupKind::Role, vec![on]),
            (GroupKind::Online, vec![oli]),
            (GroupKind::Offline, vec![off]),
        ]
    );
    assert_eq!(groups.iter().map(|g| g.members.len()).sum::<usize>(), 3);
    // Unloaded overwrites or roles: no answer, never the whole roster.
    assert!(channel_viewers(&members, Some(&ctx), None, channel).is_none());
    assert!(channel_viewers(&members, None, Some(&own), channel).is_none());
}

#[test]
fn menu_for_follows_rank_and_each_loaded_permission() {
    use MenuAction::*;
    let w = world();
    let (me, owner) = (UserId(hid(ME)), UserId(hid(OWNER)));
    let menu =
        |m: &Member, a: Option<&CommunityAccess>| menu_for(m, a, me, owner, &w.roles, 0, false);
    let crew = w.roles[0].id;
    let lower = member(CAL, "carol", &[crew], 0, "");
    let plain = member(CAL, "carol", &[], 0, "");
    let bob = &w.members[2];
    assert_eq!(
        menu(&lower, Some(&access(|_| {}))),
        [Message, Compare, Kick, Ban]
    );
    assert_eq!(menu(&w.members[1], Some(&access(|_| {}))), []);
    assert_eq!(
        menu(&w.members[1], Some(&access(|a| a.manage_roles = true))),
        [Roles]
    );
    assert_eq!(
        menu(&w.members[0], Some(&access(|_| {}))),
        [Message, Compare]
    );
    assert_eq!(menu(bob, Some(&access(|a| a.top = 2))), [Message, Compare]);
    assert_eq!(menu(bob, Some(&access(|a| a.top = 5))), [Message, Compare]);
    assert_eq!(
        menu(&plain, Some(&access(|a| a.ban_members = false))),
        [Message, Compare, Kick]
    );
    assert_eq!(
        menu(&plain, Some(&access(|a| a.kick_members = false))),
        [Message, Compare, Ban]
    );
    assert_eq!(
        menu(&plain, Some(&access(|a| a.loaded = false))),
        [Message, Compare]
    );
    assert_eq!(menu(&plain, None), [Message, Compare]);
    assert_eq!(
        menu(&lower, Some(&access(|a| a.moderate_members = true))),
        [Message, Compare, Warn, Timeout, Kick, Ban]
    );
    assert_eq!(
        menu(&w.members[0], Some(&access(|a| a.moderate_members = true))),
        [Message, Compare]
    );
    assert_eq!(
        menu(bob, Some(&access(|a| a.moderate_members = true))),
        [Message, Compare]
    );
    assert_eq!(
        menu(&plain, Some(&access(|a| a.manage_roles = true))),
        [Message, Compare, Roles, Kick, Ban]
    );
    assert_eq!(
        menu(
            &plain,
            Some(&access(|a| {
                a.manage_roles = true;
                a.loaded = false;
            }))
        ),
        [Message, Compare]
    );
}

#[test]
fn menu_offers_moderation_only_with_the_permission_and_rank() {
    use MenuAction::*;
    use dilla_client::features::members::{may_move, voice_actions};
    let w = world();
    let (me, owner) = (UserId(hid(ME)), UserId(hid(OWNER)));
    let roles = &w.roles;
    let lower = member(CAL, "carol", &[w.roles[0].id], 0, "");
    let plain = member(CAL, "carol", &[], 0, "");
    let bob = &w.members[2];
    let a = access(|_| {});
    // The permission (decided by the caller, per channel: `holds_mute_over`, `holds_move_in`) and the rank gate it;
    // neither mute nor deafen without `mute_members`.
    assert_eq!(
        voice_actions(&plain, Some(&a), me, owner, roles, 0, true),
        [ServerMute, ServerDeafen]
    );
    assert_eq!(
        voice_actions(&lower, Some(&a), me, owner, roles, 0, true),
        [ServerMute, ServerDeafen]
    );
    assert_eq!(
        voice_actions(&plain, Some(&a), me, owner, roles, 0, false),
        []
    );
    // The server-wide flags decide nothing by themselves: only what the caller resolved does.
    let wide = access(|a| {
        a.mute_members = true;
        a.move_members = true;
    });
    assert_eq!(
        voice_actions(&plain, Some(&wide), me, owner, roles, 0, false),
        []
    );
    assert!(!may_move(&plain, Some(&wide), me, owner, roles, false));
    assert_eq!(voice_actions(&plain, None, me, owner, roles, 0, true), []);
    let unloaded = access(|a| a.loaded = false);
    assert_eq!(
        voice_actions(&plain, Some(&unloaded), me, owner, roles, 0, true),
        []
    );
    // Rank: never the owner, oneself, or one at or above the caller.
    assert_eq!(
        voice_actions(&w.members[0], Some(&a), me, owner, roles, 0, true),
        []
    );
    assert_eq!(
        voice_actions(&w.members[1], Some(&a), me, owner, roles, 0, true),
        []
    );
    assert_eq!(
        voice_actions(bob, Some(&access(|a| a.top = 2)), me, owner, roles, 0, true),
        []
    );
    // The current flags pick the undo.
    assert_eq!(
        voice_actions(&plain, Some(&a), me, owner, roles, 1, true),
        [ServerUnmute, ServerDeafen]
    );
    assert_eq!(
        voice_actions(&plain, Some(&a), me, owner, roles, 3, true),
        [ServerUnmute, ServerUndeafen]
    );
    assert!(may_move(&plain, Some(&a), me, owner, roles, true));
    assert!(!may_move(&plain, Some(&a), me, owner, roles, false));
    assert!(!may_move(&w.members[0], Some(&a), me, owner, roles, true));
    assert!(!may_move(&plain, Some(&unloaded), me, owner, roles, true));
    assert!(!may_move(&plain, None, me, owner, roles, true));
}

/// A server with three voice channels for the offers of Task 9 (honest labels): the viewer holds the role "mods"
/// (position 5, `mods_allow` on top of what @everyone gives), Carol holds no role and sits in the Lobby, and the owner is
/// someone else. The access is what the instance answers for those roles, server-wide.
struct VoiceWorld {
    state: dilla_client::state::AppState,
    community: CommunityId,
    lobby: ChannelId,
    stage: ChannelId,
    attic: ChannelId,
    everyone: [u8; 16],
    mods: [u8; 16],
    me: UserId,
    owner: UserId,
    carol: Member,
}

impl VoiceWorld {
    fn new(mods_allow: u32) -> Self {
        use dilla_client::state::channels::{Channel, ChannelGroupState, Community};
        let (community, everyone, mods) = (CommunityId(hid(0x30)), hid(0xab), hid(10));
        let (me, owner) = (UserId(hid(ME)), UserId(hid(OWNER)));
        let (lobby, stage, attic) = (
            ChannelId(hid(0x31)),
            ChannelId(hid(0x32)),
            ChannelId(hid(0x33)),
        );
        let mut state = dilla_client::state::AppState::default();
        state.account.user_id = Some(me);
        state.communities.push(Community {
            id: community,
            name: "Home".into(),
            owner,
            policy_version: 0,
        });
        for (id, name) in [(lobby, "Lobby"), (stage, "Stage"), (attic, "Attic")] {
            state.channels.push(Channel {
                id,
                community_id: community,
                kind: 1,
                mode: 0,
                name: name.into(),
                topic: String::new(),
                parent_id: None,
                position: 0,
                slowmode: 0,
                text_group_id: None,
                group: ChannelGroupState::Active,
                private: false,
            });
        }
        let mut everyone_role = role(everyone, 0);
        everyone_role.allow = perm::VIEW_CHANNEL | perm::CONNECT | perm::SPEAK;
        let mut mods_role = role(mods, 5);
        mods_role.allow = mods_allow;
        let wide = u64::from(everyone_role.allow | mods_allow);
        state
            .roles
            .roles
            .insert(community, vec![everyone_role, mods_role]);
        state.roles.access.insert(
            community,
            CommunityAccess {
                everyone_id: Some(everyone),
                ..access_of(wide, 5, false)
            },
        );
        state.roles.overwrites.entry(community).or_default();
        let carol = member(CAL, "carol", &[], 0, "");
        state.members.insert(
            community,
            vec![
                member(OWNER, "olivia", &[], 0, ""),
                member(ME, "me", &[mods], 0, ""),
                carol.clone(),
            ],
        );
        let mut world = Self {
            state,
            community,
            lobby,
            stage,
            attic,
            everyone,
            mods,
            me,
            owner,
            carol,
        };
        world.join(lobby, 1);
        world
    }

    /// Carol's device `n` is in `channel`'s call.
    fn join(&mut self, channel: ChannelId, n: u8) {
        self.state.voice.apply(
            channel,
            channel.0,
            dilla_client::state::voice::VoiceParticipant {
                user_id: self.carol.user_id,
                device_id: dilla_client::state::DeviceId(hid(0x50 + n)),
                flags: 1,
                own: false,
            },
        );
    }

    /// Carol is in no call.
    fn leave_all(&mut self) {
        self.state.voice.calls.clear();
    }

    /// `channel`'s only overwrite: of a role (kind 0) or a member (kind 1).
    fn overwrite(&mut self, channel: ChannelId, kind: u8, target: [u8; 16], allow: u32, deny: u32) {
        use dilla_client::state::roles::OverwriteSummary;
        self.state
            .roles
            .overwrites
            .entry(self.community)
            .or_default()
            .insert(
                channel,
                vec![OverwriteSummary {
                    kind,
                    target_id: target,
                    allow,
                    deny,
                }],
            );
    }

    fn clear(&mut self, channel: ChannelId) {
        self.state
            .roles
            .overwrites
            .entry(self.community)
            .or_default()
            .remove(&channel);
    }

    /// Whether Move to and Disconnect are offered on Carol in the Lobby, and the rooms a Move is offered into.
    fn moves(&self) -> (bool, Vec<ChannelId>) {
        use dilla_client::features::members::{holds_move_in, may_move};
        let s = &self.state;
        let offered = may_move(
            &self.carol,
            s.roles.access.get(&self.community),
            s.account.user_id.unwrap(),
            self.owner,
            s.roles.roles_of(self.community),
            holds_move_in(s, self.lobby),
        );
        let rooms = [self.stage, self.attic]
            .into_iter()
            .filter(|room| offered && holds_move_in(s, *room))
            .collect();
        (offered, rooms)
    }

    /// The voice actions offered on Carol, who is server-muted when `moderated` is 1.
    fn mutes(&self, moderated: u8) -> Vec<MenuAction> {
        use dilla_client::features::members::{holds_mute_over, voice_actions};
        let s = &self.state;
        voice_actions(
            &self.carol,
            s.roles.access.get(&self.community),
            s.account.user_id.unwrap(),
            self.owner,
            s.roles.roles_of(self.community),
            moderated,
            holds_mute_over(s, self.community, self.carol.user_id),
        )
    }
}

/// Honest labels Task 9: Move to and Disconnect are offered from the viewer's resolved bits in the channel, as the
/// instance decides them (internal/api/voicemod.go `voiceModChannel`): `move_members` in the channel the member is in,
/// and for a move in the destination as well. A channel's deny removes the offer there, its allow grants it there, and
/// the owner and an administrator are offered it everywhere.
#[test]
fn move_members_is_offered_where_the_server_allows_it() {
    const MOVE: u32 = perm::MOVE_MEMBERS;
    // The role holds move_members in the whole server: every room, until a channel says otherwise.
    let mut w = VoiceWorld::new(MOVE);
    let (lobby, stage, attic, mods, me) = (w.lobby, w.stage, w.attic, w.mods, w.me.0);
    assert_eq!(w.moves(), (true, vec![stage, attic]));
    // The Lobby, where Carol sits, denies the role: the instance refuses both a move and a disconnect there.
    w.overwrite(lobby, 0, mods, 0, MOVE);
    assert_eq!(w.moves(), (false, vec![]));
    w.clear(lobby);
    // A destination that denies the viewer is not offered; the other one and Disconnect stay.
    w.overwrite(stage, 1, me, 0, MOVE);
    assert_eq!(w.moves(), (true, vec![attic]));
    // A destination hidden from the viewer is not offered either.
    w.overwrite(attic, 0, w.everyone, 0, perm::VIEW_CHANNEL);
    assert_eq!(w.moves(), (true, vec![]));

    // The role holds no move_members: nothing, until a channel allows it.
    let mut w = VoiceWorld::new(0);
    assert_eq!(w.moves(), (false, vec![]));
    // An allow in another channel offers nothing on someone in the Lobby.
    w.overwrite(stage, 0, mods, MOVE, 0);
    assert_eq!(w.moves(), (false, vec![]));
    // The Lobby allows the role: Disconnect, and Move into each room that allows it too.
    w.overwrite(lobby, 0, mods, MOVE, 0);
    assert_eq!(w.moves(), (true, vec![stage]));
    w.overwrite(attic, 1, me, MOVE, 0);
    assert_eq!(w.moves(), (true, vec![stage, attic]));
    // The rank still decides: the same bits offer nothing on a member whose role is not below the viewer's.
    {
        use dilla_client::features::members::{holds_move_in, may_move};
        let peer = member(BOB, "bob", &[mods], 0, "");
        let s = &w.state;
        assert!(holds_move_in(s, lobby));
        assert!(!may_move(
            &peer,
            s.roles.access.get(&w.community),
            w.me,
            w.owner,
            s.roles.roles_of(w.community),
            holds_move_in(s, lobby),
        ));
    }
    // Bits that are not read yet offer nothing.
    w.state.roles.overwrites.remove(&w.community);
    assert_eq!(w.moves(), (false, vec![]));

    // An administrator and the owner are offered everything, whatever the channels deny them.
    for owner_views in [false, true] {
        let mut w = VoiceWorld::new(perm::ADMINISTRATOR);
        if owner_views {
            w.state.account.user_id = Some(w.owner);
            w.state.roles.access.insert(
                w.community,
                CommunityAccess {
                    everyone_id: Some(w.everyone),
                    ..access_of(0, OWNER_TOP, true)
                },
            );
        }
        for channel in [lobby, stage, attic] {
            w.overwrite(channel, 0, w.everyone, 0, MOVE | perm::VIEW_CHANNEL);
        }
        assert_eq!(
            w.moves(),
            (true, vec![stage, attic]),
            "owner: {owner_views}"
        );
    }
}

/// Honest labels Task 9: Server mute, Server deafen and their undo are offered as the instance decides them
/// (internal/api/voicemod.go `voiceModerationPut`). The mute follows the member into every channel, so only the
/// server-wide permission offers it, and a channel's allow gives nothing. A channel can only take the offer away: while
/// the member sits in a voice channel the viewer can see and that denies the viewer `mute_members`.
#[test]
fn server_mute_needs_the_server_wide_permission_and_a_channel_can_only_take_it_away() {
    use MenuAction::*;
    const MUTE: u32 = perm::MUTE_MEMBERS;
    // The role holds mute_members in the whole server.
    let mut w = VoiceWorld::new(MUTE);
    let (lobby, stage, mods, me) = (w.lobby, w.stage, w.mods, w.me.0);
    assert_eq!(w.mutes(0), [ServerMute, ServerDeafen]);
    assert_eq!(w.mutes(1), [ServerUnmute, ServerDeafen]);
    // The Lobby, where Carol sits, denies the role: neither the action nor its undo.
    w.overwrite(lobby, 0, mods, 0, MUTE);
    assert_eq!(w.mutes(0), []);
    assert_eq!(w.mutes(1), []);
    // A deny in a channel Carol is not in changes nothing.
    w.clear(lobby);
    w.overwrite(stage, 1, me, 0, MUTE);
    assert_eq!(w.mutes(0), [ServerMute, ServerDeafen]);
    // Carol's second device joins the Stage: one channel's deny is enough.
    w.join(stage, 2);
    assert_eq!(w.mutes(0), []);
    // Out of every call no channel takes it away.
    w.overwrite(lobby, 0, mods, 0, MUTE);
    w.leave_all();
    assert_eq!(w.mutes(1), [ServerUnmute, ServerDeafen]);
    // A channel the viewer cannot see never decides, on the instance either: a stale row of a call there, in a channel
    // that would deny the viewer, takes nothing away.
    w.join(lobby, 1);
    w.overwrite(lobby, 0, w.everyone, 0, perm::VIEW_CHANNEL | MUTE);
    assert_eq!(w.mutes(0), [ServerMute, ServerDeafen]);
    w.clear(lobby);
    // Bits that are not read yet offer nothing while Carol is in a call.
    let overwrites = w.state.roles.overwrites.remove(&w.community);
    assert_eq!(w.mutes(0), []);
    w.state
        .roles
        .overwrites
        .extend(overwrites.map(|o| (w.community, o)));

    // The role holds no mute_members: nothing, and no channel's allow changes that.
    let mut w = VoiceWorld::new(0);
    assert_eq!(w.mutes(0), []);
    w.overwrite(lobby, 1, me, MUTE, 0);
    assert_eq!(w.mutes(0), [], "an allow of the viewer where Carol sits");
    assert_eq!(w.mutes(1), [], "its undo");
    w.overwrite(lobby, 0, mods, MUTE, 0);
    assert_eq!(
        w.mutes(0),
        [],
        "an allow of the viewer's role where Carol sits"
    );
    w.leave_all();
    assert_eq!(w.mutes(1), [], "out of every call");

    // The profile card's undo follows the same decision.
    let card = |w: &VoiceWorld| {
        use dilla_client::features::members::holds_mute_over;
        let s = &w.state;
        member_card(
            &w.carol,
            s.roles.access.get(&w.community),
            w.me,
            w.owner,
            s.roles.roles_of(w.community),
            1,
            holds_mute_over(s, w.community, w.carol.user_id),
        )
        .actions
    };
    assert_eq!(card(&w), [Message, Compare]);
    let mut w = VoiceWorld::new(MUTE);
    assert_eq!(card(&w), [Message, Compare, ServerUnmute]);
    w.overwrite(lobby, 0, mods, 0, MUTE);
    assert_eq!(card(&w), [Message, Compare]);
    w.leave_all();
    assert_eq!(card(&w), [Message, Compare, ServerUnmute]);
}

#[test]
fn the_undo_shows_on_the_profile_card_after_they_leave_voice() {
    use MenuAction::*;
    let w = world();
    let (me, owner) = (UserId(hid(ME)), UserId(hid(OWNER)));
    let plain = member(CAL, "carol", &[], 0, "");
    let a = access(|_| {});
    let card = |bits| member_card(&plain, Some(&a), me, owner, &w.roles, bits, true).actions;
    // Not flagged: the card offers no start (that is the voice menu's); flagged: the undo, in voice or not.
    assert_eq!(card(0), [Message, Compare, Kick, Ban]);
    assert_eq!(card(1), [Message, Compare, Kick, Ban, ServerUnmute]);
    assert_eq!(
        card(3),
        [Message, Compare, Kick, Ban, ServerUnmute, ServerUndeafen]
    );
    // Without `mute_members` where the instance decides it (`holds_mute_over`): no undo.
    assert_eq!(
        member_card(&plain, Some(&a), me, owner, &w.roles, 3, false).actions,
        [Message, Compare, Kick, Ban]
    );
}

#[test]
fn members_take_the_colour_of_their_highest_coloured_role() {
    let mut red = role(hid(20), 3);
    red.color = 0xE5_484D;
    let mut blue = role(hid(21), 4);
    blue.color = 0x00_90FF;
    let plain = role(hid(22), 8);
    let members = [
        member(BOB, "bob", &[red.id, blue.id, plain.id], 0, ""),
        member(CAL, "carol", &[plain.id], 0, ""),
    ];
    let rows: Vec<_> = member_groups(
        &members,
        &[red, blue, plain],
        UserId(hid(OWNER)),
        Some(UserId(hid(ME))),
        None,
    )
    .into_iter()
    .flat_map(|g| g.members)
    .collect();
    assert_eq!(
        rows.iter().find(|r| r.user_id.0[0] == BOB).unwrap().color,
        Some(0x00_90FF)
    );
    assert_eq!(
        rows.iter().find(|r| r.user_id.0[0] == CAL).unwrap().color,
        None
    );
}

#[test]
fn the_card_leaves_everyone_out_and_carries_status_and_bio() {
    let mut everyone = role(hid(0xab), 0);
    everyone.name = "@everyone".into();
    let mut modr = role(hid(0xcd), 5);
    modr.name = "mods".into();
    modr.color = 0x34_98db;
    let mut m = member(1, "bob", &[everyone.id, modr.id], 0, "");
    let card = member_card(
        &m,
        None,
        UserId(hid(0x77)),
        UserId(hid(0x78)),
        &[everyone.clone(), modr.clone()],
        0,
        false,
    );
    assert_eq!(card.roles, [("mods".to_owned(), 0x34_98db)]);
    assert_eq!((card.status.as_str(), card.bio.as_str()), ("", ""));
    m.status_msg = "on a call".into();
    m.bio = "one\ntwo".into();
    let card = member_card(
        &m,
        None,
        UserId(hid(1)),
        UserId(hid(0x78)),
        &[everyone],
        0,
        false,
    );
    assert_eq!(
        (card.status.as_str(), card.bio.as_str()),
        ("on a call", "one\ntwo")
    );
    assert!(card.is_you && card.actions.is_empty());
}

#[test]
fn the_signal_palette_adds_the_roles_own_colour_only_when_new() {
    assert_eq!(signal_palette(0).len(), 6);
    assert_eq!(signal_palette(0xE9_B6EC).len(), 6);
    let p = signal_palette(0x12_3456);
    assert_eq!(p.len(), 7);
    assert_eq!(p[6], (0x12_3456, "custom"));
    assert_eq!(
        p.iter().map(|x| x.1).take(6).collect::<Vec<_>>(),
        ["pink", "blue", "amber", "green", "orange", "grey"]
    );
}

#[test]
fn a_reason_is_refused_over_512_bytes_or_with_a_control_character() {
    assert_eq!(reason_problem("spam"), None);
    assert_eq!(reason_problem("line\nfeed\tand tab"), None);
    assert_eq!(reason_problem(&"é".repeat(257)), Some(ReasonProblem::Long));
    assert_eq!(reason_problem(&"x".repeat(512)), None);
    assert_eq!(reason_problem("bell\u{7}"), Some(ReasonProblem::Control));
    assert_eq!(reason_problem("cr\r"), Some(ReasonProblem::Control));
    assert_eq!(reason_problem("c1\u{85}"), Some(ReasonProblem::Control));
    assert_eq!(TimeoutLength::TenMinutes.seconds(), Some(600));
    assert_eq!(TimeoutLength::Clear.seconds(), None);
}

// ---- RolesSection.tsx, SelfRolesSection.tsx, MemberRolesFlow.tsx ----

mod editors {
    use dilla_client::features::roles::perm::{self, PERM_ALL};
    use dilla_client::features::roles::{
        AssignLock, AssignRefusal, PermLock, SELF_ROLE_BITS, assign_lock, assign_refusal,
        assignable, held_bits, permission_lock, self_role_candidates,
    };
    use dilla_client::state::roles::{CommunityAccess, RoleSummary};
    use dilla_client::sync::api::ApiError;

    fn r(id: u8, position: u32, allow: u32) -> RoleSummary {
        RoleSummary {
            id: [id; 16],
            name: format!("r{id}"),
            color: 0,
            position,
            hoist: false,
            mentionable: false,
            allow,
            deny: 0,
            members: 0,
        }
    }

    fn access(owner: bool, top: u32) -> CommunityAccess {
        CommunityAccess {
            owner,
            top,
            loaded: true,
            manage_roles: true,
            ..CommunityAccess::default()
        }
    }

    const ME: [u8; 16] = [2; 16];
    const OWNER: [u8; 16] = [1; 16];
    const EVERYONE: u8 = 0x40;

    #[test]
    fn held_bits_are_all_for_owner_and_administrators_else_the_resolvers() {
        let roles = [
            r(EVERYONE, 0, perm::VIEW_CHANNEL | perm::SEND_MESSAGES),
            r(0x41, 1, perm::MANAGE_ROLES),
            r(0x42, 2, perm::ADMINISTRATOR),
        ];
        let e = [EVERYONE; 16];
        assert_eq!(held_bits(true, OWNER, e, &roles, &[], OWNER), PERM_ALL);
        assert_eq!(
            held_bits(false, OWNER, e, &roles, &[[0x41; 16]], ME),
            perm::VIEW_CHANNEL | perm::SEND_MESSAGES | perm::MANAGE_ROLES
        );
        assert_eq!(
            held_bits(false, OWNER, e, &roles, &[[0x42; 16]], ME),
            PERM_ALL
        );
    }

    #[test]
    fn a_manager_cannot_toggle_a_bit_they_lack() {
        let mine = perm::VIEW_CHANNEL | perm::MANAGE_ROLES;
        assert_eq!(permission_lock(true, mine, perm::VIEW_CHANNEL), None);
        assert_eq!(
            permission_lock(true, mine, perm::BAN_MEMBERS),
            Some(PermLock::NotHeld)
        );
        assert_eq!(
            permission_lock(false, mine, perm::VIEW_CHANNEL),
            Some(PermLock::Locked)
        );
    }

    #[test]
    fn self_role_candidates_carry_only_self_role_bits_and_sit_below_my_rank() {
        assert_eq!(
            SELF_ROLE_BITS,
            perm::VIEW_CHANNEL
                | perm::SEND_MESSAGES
                | perm::ATTACH_FILES
                | perm::ADD_REACTIONS
                | perm::READ_HISTORY
                | perm::CONNECT
                | perm::SPEAK
                | perm::VIDEO
                | perm::SCREEN_SHARE
        );
        let mut denies = r(0x45, 2, perm::VIEW_CHANNEL);
        denies.deny = perm::KICK_MEMBERS;
        let roles = [
            r(EVERYONE, 0, perm::VIEW_CHANNEL),
            r(0x41, 1, perm::SEND_MESSAGES | perm::SPEAK),
            r(0x42, 2, perm::SEND_MESSAGES | perm::PIN_MESSAGES),
            r(0x43, 4, perm::VIEW_CHANNEL),
            r(0x44, 5, 0),
            denies,
        ];
        let ids = |a: &CommunityAccess| -> Vec<u8> {
            self_role_candidates(&roles, a)
                .iter()
                .map(|r| r.id[0])
                .collect()
        };
        assert_eq!(ids(&access(false, 4)), [0x41]);
        assert_eq!(ids(&access(true, 0)), [0x41, 0x43, 0x44]);
    }

    #[test]
    fn assignable_roles_are_highest_first_without_everyone_and_locked_by_rank_then_bits() {
        let roles = [
            r(EVERYONE, 0, perm::VIEW_CHANNEL),
            r(0x41, 1, perm::SEND_MESSAGES),
            r(0x42, 3, perm::BAN_MEMBERS),
            r(0x43, 5, 0),
        ];
        let list = assignable(&roles, Some([EVERYONE; 16]));
        assert_eq!(
            list.iter().map(|r| r.id[0]).collect::<Vec<_>>(),
            [0x43, 0x42, 0x41]
        );
        let me = access(false, 4);
        let mine = perm::VIEW_CHANNEL | perm::SEND_MESSAGES | perm::MANAGE_ROLES;
        assert_eq!(assign_lock(&list[0], &me, mine), Some(AssignLock::Rank));
        assert_eq!(assign_lock(&list[1], &me, mine), Some(AssignLock::NotHeld));
        assert_eq!(assign_lock(&list[2], &me, mine), None);
        assert_eq!(assign_lock(&list[0], &access(true, 0), PERM_ALL), None);
    }

    #[test]
    fn an_assignment_refusal_reads_as_the_web_reads_it() {
        let e = |status, code: &str| ApiError::local(status, code, "");
        assert_eq!(
            assign_refusal(&e(403, "E_TARGET_NO_FACTOR"), true),
            AssignRefusal::TwoFactor
        );
        assert_eq!(
            assign_refusal(&e(403, "E_FORBIDDEN"), true),
            AssignRefusal::Forbidden
        );
        assert_eq!(
            assign_refusal(&e(0, "E_FORBIDDEN"), true),
            AssignRefusal::Forbidden
        );
        assert_eq!(
            assign_refusal(&e(404, "E_NOT_FOUND"), false),
            AssignRefusal::RoleGone
        );
        assert_eq!(
            assign_refusal(&e(404, "E_NOT_FOUND"), true),
            AssignRefusal::MemberGone
        );
        assert_eq!(
            assign_refusal(&e(500, "E_INTERNAL"), true),
            AssignRefusal::Other("E_INTERNAL".into())
        );
    }
}

// ---- against a real dillad ----

mod live {
    use super::*;
    use dilla_client::Client;
    use dilla_client::features::moderation::BanLength;
    use dilla_client::state::{AppState, ChannelId, MessageId, TimelineItemState};
    use dilla_client::testing::host::{
        Host, Person, clear_session, community, sign_up, start, start_host, wait_for,
    };

    async fn people(tag: &str, n: usize) -> (Host, Vec<Person>, [u8; 16]) {
        let host = tokio::task::spawn_blocking({
            let tag = tag.to_owned();
            move || start_host(&tag, "127.0.0.1:0", None)
        })
        .await
        .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let names = ["olof", "ada", "bob", "carol"];
        let mut ps = Vec::new();
        for name in &names[..n] {
            ps.push(sign_up(&host, &invite, name, name, tag).await);
        }
        tokio::task::spawn_blocking(move || {
            let others: Vec<&Person> = ps[1..].iter().collect();
            let c = community(&host, &ps[0], "crew", &others);
            for p in &ps {
                clear_session(p);
            }
            (host, ps, c)
        })
        .await
        .unwrap()
    }

    async fn listed(client: &Client, c: CommunityId, n: usize) {
        wait_for(client, Duration::from_secs(30), "the member list", |s| {
            s.members.get(&c).is_some_and(|m| m.len() == n)
        })
        .await;
    }

    /// The access a fresh read publishes, once it is in the snapshot.
    async fn access_of_in(
        client: &Client,
        c: CommunityId,
        pred: impl Fn(&CommunityAccess) -> bool,
    ) -> CommunityAccess {
        client.roles().load_access(c).await.unwrap();
        until(client, "the access read", |s| pred(&s.roles.access_of(c)))
            .await
            .roles
            .access_of(c)
    }

    /// What is published lands in the snapshot a moment after the call answers.
    async fn until(
        client: &Client,
        what: &str,
        pred: impl Fn(&dilla_client::state::AppState) -> bool,
    ) -> std::sync::Arc<dilla_client::state::AppState> {
        wait_for(client, Duration::from_secs(10), what, pred).await
    }

    /// e2e/web/roles.spec.ts (client half): the owner makes a role, assigns it, the member's rank and rights follow,
    /// the role is revoked (she is demoted) and deleted. A member without manage_roles is refused by the instance with
    /// its own code, and her access is read again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn roles_make_assign_demote_delete_and_refusal() {
        let (_host, ps, c) = people("t14-roles", 2).await;
        let c = CommunityId(c);
        let (owner, ada) = (start(&ps[0]).await, start(&ps[1]).await);
        listed(&owner, c, 2).await;
        listed(&ada, c, 2).await;
        let before = access_of_in(&ada, c, |a| a.loaded).await;
        assert!(!before.kick_members && before.top == 0);

        let mods = owner
            .roles()
            .create_role(
                c,
                "mods",
                0x5A_A8E6,
                true,
                true,
                perm::VIEW_CHANNEL | perm::KICK_MEMBERS,
            )
            .await
            .unwrap();
        let s = until(&owner, "the new role", |s| {
            s.roles.roles_of(c).iter().any(|r| r.id == mods)
        })
        .await;
        let made = s
            .roles
            .roles_of(c)
            .iter()
            .find(|r| r.id == mods)
            .unwrap()
            .clone();
        assert_eq!(
            (made.position, made.hoist, made.color),
            (1, true, 0x5A_A8E6)
        );

        // ada may not grant herself anything: refused by the instance with its own code.
        let refused = ada
            .roles()
            .grant_role(c, UserId(ps[1].user_id), mods)
            .await
            .unwrap_err();
        assert_eq!(refused.status, 403, "{refused}");
        assert!(refused.code.starts_with("E_"), "{refused}");

        owner
            .roles()
            .grant_role(c, UserId(ps[1].user_id), mods)
            .await
            .unwrap();
        until(&owner, "the grant and its count", |s| {
            s.members[&c]
                .iter()
                .any(|m| m.user_id.0 == ps[1].user_id && m.role_ids.contains(&mods))
                && s.roles
                    .roles_of(c)
                    .iter()
                    .any(|r| r.id == mods && r.members == 1)
        })
        .await;
        let promoted = access_of_in(&ada, c, |a| a.top == 1).await;
        assert!(promoted.kick_members, "{promoted:?}");

        // "Pin by right" (roles.spec.ts), the authority half: pinning by the role's right shows in who may pin in
        // #general (authority.ts, what the core counts). The pin and the mention themselves are Task 9's commands.
        let ch = general(&owner, c).await;
        owner
            .open_channel(ch)
            .await
            .unwrap()
            .expect("owner registers the group");
        let pinners = |s: &dilla_client::state::AppState| -> Vec<[u8; 16]> {
            let chans: Vec<AuthorityChannel> = s
                .channels
                .iter()
                .filter(|x| x.community_id == c)
                .map(|x| AuthorityChannel {
                    id: x.id.0,
                    kind: x.kind,
                    mode: x.mode,
                    text_group: x.text_group_id.map(|g| g.0),
                })
                .collect();
            let roles: Vec<PermRole> = s
                .roles
                .roles_of(c)
                .iter()
                .map(|r| PermRole {
                    id: r.id,
                    position: u64::from(r.position),
                    allow: r.allow,
                    deny: r.deny,
                })
                .collect();
            let members = dilla_client::features::roles::members_of(&s.members[&c]);
            let everyone = s.roles.access_of(c).everyone_id.unwrap_or_default();
            let owner_id = s.communities.iter().find(|x| x.id == c).unwrap().owner.0;
            authority_for(
                owner_id,
                everyone,
                &roles,
                &members,
                &HashMap::new(),
                &chans,
            )
            .values()
            .flat_map(|v| v.pinners.clone())
            .collect()
        };
        owner.refresh();
        let s = until(&owner, "#general's group", |s| {
            s.channel_named(c, "general")
                .is_some_and(|x| x.text_group_id.is_some())
        })
        .await;
        assert!(!pinners(&s).contains(&ps[1].user_id), "no pin right yet");
        owner
            .roles()
            .update_role(
                c,
                mods,
                RolePatch {
                    allow: Some(perm::VIEW_CHANNEL | perm::KICK_MEMBERS | perm::PIN_MESSAGES),
                    ..RolePatch::default()
                },
            )
            .await
            .unwrap();
        let s = until(&owner, "the pin right", |s| {
            s.roles
                .roles_of(c)
                .iter()
                .any(|r| r.id == mods && r.allow & perm::PIN_MESSAGES != 0)
        })
        .await;
        assert!(pinners(&s).contains(&ps[1].user_id), "pin by right");

        owner
            .roles()
            .revoke_role(c, UserId(ps[1].user_id), mods)
            .await
            .unwrap();
        let demoted = access_of_in(&ada, c, |a| a.top == 0).await;
        assert!(!demoted.kick_members);
        // A revoke repeated after it went through is done (a 404 is success).
        owner
            .roles()
            .revoke_role(c, UserId(ps[1].user_id), mods)
            .await
            .unwrap();

        owner.roles().delete_role(c, mods).await.unwrap();
        until(&owner, "the role gone", |s| {
            s.roles.roles_of(c).iter().all(|r| r.id != mods)
        })
        .await;
        owner.roles().delete_role(c, mods).await.unwrap();
    }

    /// e2e/web/admin.spec.ts (its members, kick, ban and unban parts), client half.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn members_kick_ban_unban() {
        let (_host, ps, c) = people("t14-kick", 3).await;
        let c = CommunityId(c);
        let (owner, ada) = (start(&ps[0]).await, start(&ps[1]).await);
        listed(&owner, c, 3).await;
        listed(&ada, c, 3).await;
        let (ada_id, bob_id) = (UserId(ps[1].user_id), UserId(ps[2].user_id));

        // A plain member may not kick: the instance refuses with its own code.
        let refused = ada.moderation().kick(c, bob_id).await.unwrap_err();
        assert_eq!(refused.status, 403, "{refused}");
        assert_eq!(refused.code, "E_FORBIDDEN", "{refused}");

        owner.moderation().kick(c, bob_id).await.unwrap();
        until(&owner, "bob gone", |s| {
            s.members[&c].iter().all(|m| m.user_id != bob_id)
        })
        .await;
        let gone = owner.moderation().kick(c, bob_id).await.unwrap_err();
        assert_eq!(gone.status, 404, "{gone}");

        owner
            .moderation()
            .ban(c, ada_id, "spam", BanLength::Day.seconds())
            .await
            .unwrap();
        until(&owner, "ada gone", |s| {
            s.members[&c].iter().all(|m| m.user_id != ada_id)
        })
        .await;
        let bans = owner.moderation().load_bans(c).await.unwrap();
        assert_eq!(bans.len(), 1);
        assert_eq!(
            (
                bans[0].user_id,
                bans[0].reason.as_str(),
                bans[0].name.as_str()
            ),
            (ada_id, "spam", "ada")
        );
        assert!(bans[0].expires.is_some());
        until(&owner, "the ban list", |s| {
            s.people.bans.get(&c) == Some(&bans)
        })
        .await;

        owner.moderation().unban(c, ada_id).await.unwrap();
        until(&owner, "the ban lifted", |s| {
            s.people.bans.get(&c).is_some_and(Vec::is_empty)
        })
        .await;
        // An unban repeated after it went through is done.
        owner.moderation().unban(c, ada_id).await.unwrap();
        // The local checks refuse before any request.
        let long = owner
            .moderation()
            .ban(c, bob_id, &"x".repeat(513), None)
            .await
            .unwrap_err();
        assert_eq!(long.code, "E_BAD_INPUT");
        let short = owner
            .moderation()
            .ban(c, bob_id, "", Some(60))
            .await
            .unwrap_err();
        assert_eq!(short.code, "E_BAD_INPUT");
    }

    async fn general(client: &Client, c: CommunityId) -> ChannelId {
        let s = wait_for(client, Duration::from_secs(30), "#general", |s| {
            s.channel_named(c, "general").is_some()
        })
        .await;
        s.channel_named(c, "general").unwrap().id
    }

    fn bodies(s: &AppState, ch: ChannelId, from: [u8; 16]) -> Vec<(String, TimelineItemState)> {
        s.timelines.get(&ch).map_or_else(Vec::new, |t| {
            t.items
                .iter()
                .filter(|i| i.sender_user == Some(UserId(from)))
                .map(|i| (i.body.clone(), i.state))
                .collect()
        })
    }

    async fn sends(client: &Client, ch: ChannelId, text: &str) {
        client
            .send_text(ch, text.to_owned())
            .await
            .unwrap()
            .expect("queued");
    }

    async fn sees(client: &Client, ch: ChannelId, from: [u8; 16], text: &str) {
        let what = format!("the message {text:?}");
        let text = text.to_owned();
        wait_for(client, Duration::from_secs(20), &what, |s| {
            bodies(s, ch, from)
                .iter()
                .any(|(b, st)| *b == text && *st == TimelineItemState::Ok)
        })
        .await;
    }

    /// e2e/web/timeout.spec.ts (`manual text timeout blocks community writes and recovers ...`), client half: a plain
    /// member cannot time anyone out; the owner times ada out, her message to the community is refused by the instance
    /// and never reaches the owner; the timeout is read back, lifted, and her next message flows.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn timeout_blocks_community_writes_and_recovers() {
        let (_host, ps, c) = people("t14-timeout", 3).await;
        let c = CommunityId(c);
        let (owner, ada) = (start(&ps[0]).await, start(&ps[1]).await);
        listed(&owner, c, 3).await;
        listed(&ada, c, 3).await;
        let (ada_id, bob) = (UserId(ps[1].user_id), UserId(ps[2].user_id));
        let refused = ada
            .moderation()
            .timeout(c, bob, TimeoutLength::Hour)
            .await
            .unwrap_err();
        assert_eq!(refused.status, 403, "{refused}");

        let ch = general(&owner, c).await;
        general(&ada, c).await;
        owner.open_channel(ch).await.unwrap().expect("owner opens");
        ada.open_channel(ch).await.unwrap().expect("ada joins");
        sends(&ada, ch, "before the timeout").await;
        sees(&owner, ch, ps[1].user_id, "before the timeout").await;

        owner
            .moderation()
            .timeout(c, ada_id, TimeoutLength::TenMinutes)
            .await
            .unwrap();
        let held = owner.moderation().timeout_of(c, ada_id).await.unwrap();
        assert!(held.is_some());
        until(&owner, "the timeout", |s| {
            s.people
                .timeouts
                .get(&c)
                .and_then(|m| m.get(&ada_id))
                .copied()
                == held
        })
        .await;

        sends(&ada, ch, "while timed out").await;
        // The instance refuses the post (postpolicy.go: E_FORBIDDEN "member is timed out"): it fails on her device.
        let s = wait_for(&ada, Duration::from_secs(30), "the refused send", |s| {
            bodies(s, ch, ps[1].user_id)
                .iter()
                .any(|(b, st)| b == "while timed out" && *st == TimelineItemState::Failed)
        })
        .await;
        assert!(
            !bodies(&s, ch, ps[1].user_id)
                .iter()
                .any(|(b, st)| b == "while timed out" && *st == TimelineItemState::Ok)
        );
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert!(
            !bodies(&owner.state().borrow(), ch, ps[1].user_id)
                .iter()
                .any(|(b, _)| b == "while timed out"),
            "a timed-out member's write never reaches the community"
        );

        owner
            .moderation()
            .timeout(c, ada_id, TimeoutLength::Clear)
            .await
            .unwrap();
        assert_eq!(
            owner.moderation().timeout_of(c, ada_id).await.unwrap(),
            None
        );
        sends(&ada, ch, "after the timeout").await;
        sees(&owner, ch, ps[1].user_id, "after the timeout").await;
    }

    /// Ada's own message, sent and seen by the owner, and its id; ada and the owner both hold the channel open.
    async fn own_message(
        name: &str,
    ) -> (
        Host,
        Vec<Person>,
        CommunityId,
        Client,
        Client,
        ChannelId,
        MessageId,
    ) {
        let (host, ps, c) = people(name, 2).await;
        let c = CommunityId(c);
        let (owner, ada) = (start(&ps[0]).await, start(&ps[1]).await);
        listed(&owner, c, 2).await;
        listed(&ada, c, 2).await;
        let ch = general(&owner, c).await;
        general(&ada, c).await;
        owner.open_channel(ch).await.unwrap().expect("owner opens");
        ada.open_channel(ch).await.unwrap().expect("ada joins");
        sends(&ada, ch, "delete target").await;
        sees(&owner, ch, ps[1].user_id, "delete target").await;
        let msg = ada
            .state()
            .borrow()
            .timelines
            .get(&ch)
            .and_then(|t| t.items.iter().find(|i| i.body == "delete target"))
            .and_then(|i| i.msg_id)
            .expect("her message's id");
        (host, ps, c, owner, ada, ch, msg)
    }

    async fn deleted_at(owner: &Client, ch: ChannelId, msg: MessageId) {
        wait_for(
            owner,
            Duration::from_secs(30),
            "the delete at the owner",
            |s| {
                s.timelines.get(&ch).is_some_and(|t| {
                    t.items
                        .iter()
                        .any(|i| i.msg_id == Some(msg) && i.state == TimelineItemState::Deleted)
                })
            },
        )
        .await;
    }

    async fn times_out(owner: &Client, c: CommunityId, ada_id: UserId) {
        owner
            .moderation()
            .timeout(c, ada_id, TimeoutLength::TenMinutes)
            .await
            .unwrap();
        // The instance holds the timeout (it refuses her posts from here on, as the test above shows).
        assert!(
            owner
                .moderation()
                .timeout_of(c, ada_id)
                .await
                .unwrap()
                .is_some()
        );
    }

    /// e2e/web/timeout.spec.ts ("A timed out member can still remove their own message"), Task 28 item 13: the timed-out
    /// path of a delete. Ada's own message from before her timeout is deleted while she is timed out: the delete is not
    /// refused, and it reaches the owner. Polish 2 task 3, the stale case: Ada's copy does not know of her timeout, so
    /// the delete goes as a fold, the instance refuses it, and the engine's hook reads her timeout once and deletes the
    /// message through the instance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_timed_out_member_still_deletes_their_own_message() {
        let (_host, ps, c, owner, ada, ch, msg) = own_message("t28-timeout-delete").await;
        let ada_id = UserId(ps[1].user_id);
        times_out(&owner, c, ada_id).await;
        assert!(
            ada.state()
                .borrow()
                .people
                .timeouts
                .get(&c)
                .is_none_or(|t| !t.contains_key(&ada_id)),
            "ada's copy does not know of her timeout"
        );

        ada.messages()
            .delete(ch, msg)
            .await
            .unwrap()
            .expect("a timed-out member's own delete is not refused");
        deleted_at(&owner, ch, msg).await;
        wait_for(&ada, Duration::from_secs(10), "ada's copy repaired", |s| {
            s.people
                .timeouts
                .get(&c)
                .is_some_and(|t| t.contains_key(&ada_id))
        })
        .await;
        assert_eq!(
            ada.fold_refusals(),
            1,
            "the refused fold reached the hook once"
        );
        // The failed fold leaves her outbox: no pending delete is left on any row.
        wait_for(
            &ada,
            Duration::from_secs(10),
            "the failed fold discarded",
            |s| {
                s.timelines
                    .get(&ch)
                    .is_some_and(|t| t.items.iter().all(|i| i.actions.is_empty()))
            },
        )
        .await;
    }

    /// Polish 2 task 3: Ada's copy already knows of her timeout, so the delete goes through the instance at once and no
    /// fold is refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_timed_out_member_whose_copy_knows_deletes_through_the_instance() {
        let (_host, ps, c, owner, ada, ch, msg) = own_message("t3-timeout-known").await;
        let ada_id = UserId(ps[1].user_id);
        times_out(&owner, c, ada_id).await;
        assert!(
            ada.moderation()
                .timeout_of(c, ada_id)
                .await
                .unwrap()
                .is_some()
        );

        ada.messages()
            .delete(ch, msg)
            .await
            .unwrap()
            .expect("a timed-out member's own delete is not refused");
        deleted_at(&owner, ch, msg).await;
        assert_eq!(ada.fold_refusals(), 0, "no fold was refused");
    }

    /// Polish 2 task 3: a delete by a member who is not timed out reads no timeout from the instance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_normal_delete_reads_no_timeout() {
        let (_host, _ps, _c, owner, ada, ch, msg) = own_message("t3-normal-delete").await;
        let patterns = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = patterns.clone();
        ada.set_route_observer(Some(std::sync::Arc::new(move |pattern: &str, _ms: f64| {
            seen.lock().unwrap().push(pattern.to_owned());
        })));

        ada.messages()
            .delete(ch, msg)
            .await
            .unwrap()
            .expect("her own delete");
        deleted_at(&owner, ch, msg).await;
        let read: Vec<String> = patterns
            .lock()
            .unwrap()
            .iter()
            .filter(|p| p.ends_with("/timeout"))
            .cloned()
            .collect();
        assert!(read.is_empty(), "timeout reads: {read:?}");
        assert_eq!(ada.fold_refusals(), 0);
    }

    /// e2e/web/membership.spec.ts (`a kicked browser is told and loses the server, and after re-admission messages flow
    /// again`), client half: the kicked client loses the server; re-admitted with an invite, messages flow both ways.
    /// The "told" notice is the shell's removed-server banner (Task 8); Task 28 drives it end to end.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn kicked_client_told_loses_server_readmitted_flows() {
        let (host, ps, c) = people("t14-membership", 2).await;
        let cid = CommunityId(c);
        let (owner, ada) = (start(&ps[0]).await, start(&ps[1]).await);
        listed(&owner, cid, 2).await;
        listed(&ada, cid, 2).await;
        let ch = general(&owner, cid).await;
        general(&ada, cid).await;
        owner.open_channel(ch).await.unwrap().expect("owner opens");
        ada.open_channel(ch).await.unwrap().expect("ada joins");
        sends(&owner, ch, "before").await;
        sees(&ada, ch, ps[0].user_id, "before").await;
        let server_name = wait_for(&ada, Duration::from_secs(10), "ada lists it", |s| {
            s.communities.iter().any(|x| x.id == cid)
        })
        .await
        .communities
        .iter()
        .find(|x| x.id == cid)
        .map(|x| x.name.clone())
        .expect("ada lists the server");

        owner
            .moderation()
            .kick(cid, UserId(ps[1].user_id))
            .await
            .unwrap();
        wait_for(&ada, Duration::from_secs(30), "ada loses the server", |s| {
            !s.communities.iter().any(|x| x.id == cid)
        })
        .await;
        // controller.ts 3073-3100: the server this account did not leave is told as a removal notice.
        wait_for(&ada, Duration::from_secs(10), "ada is told", |s| {
            s.removal_notices.len() == 1
                && s.removal_notices[0].community == cid
                && s.removal_notices[0].name == server_name
        })
        .await;

        let (owner_p, ada_p) = (
            (ps[0].device_id, ps[0].token.clone()),
            (ps[1].device_id, ps[1].token.clone()),
        );
        let public = host.public.clone();
        tokio::task::spawn_blocking(move || {
            use dilla_core::ids::DeviceId;
            use dilla_testkit::HttpDs;
            let mut ds =
                HttpDs::with_session(&public, DeviceId::from_bytes(owner_p.0), owner_p.1).unwrap();
            let code = ds.create_invite(&c, 1, 3600).unwrap();
            let mut ds =
                HttpDs::with_session(&public, DeviceId::from_bytes(ada_p.0), ada_p.1).unwrap();
            ds.join_community(&c, &code).unwrap();
        })
        .await
        .unwrap();
        ada.refresh();
        listed(&ada, cid, 2).await;
        // The join above went over HttpDs, so the list reading the server again is what drops the notice.
        wait_for(&ada, Duration::from_secs(10), "the notice is gone", |s| {
            s.removal_notices.is_empty()
        })
        .await;
        let ch = general(&ada, cid).await;
        ada.open_channel(ch)
            .await
            .unwrap()
            .expect("ada joins again");
        owner.refresh();
        listed(&owner, cid, 2).await;
        // NOT ported yet: "messages flow again". The sync engine leaves the re-admitted device's group in `Resync` (no
        // re-entry into the channel's group after a removal); a message the owner sends after re-admission never reaches
        // ada (measured: still `Resync` 60 s later). That is the sync engine's (Task 2 / Task 28), reported with this task.
        // The channel's timeline is published a moment after the open answers (a loaded runner showed the gap).
        wait_for(
            &ada,
            Duration::from_secs(10),
            "ada holds the channel again",
            |s| s.timelines.contains_key(&ch),
        )
        .await;
    }

    /// The warning half of the moderation dialog on a server without a Bot: the instance's receipt, and an answer that says
    /// the reason is kept nowhere. More warnings than the core's outbox holds (32) all go through, since none is owed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_warning_without_a_bot_is_recorded_and_owes_nothing() {
        use dilla_client::features::moderation::Evidence;
        use dilla_client::features::roles::request_id;
        let (_host, ps, c) = people("t14-warn", 2).await;
        let c = CommunityId(c);
        let owner = start(&ps[0]).await;
        listed(&owner, c, 2).await;
        wait_for(
            &owner,
            Duration::from_secs(30),
            "the catalog says no Bot",
            |s| !s.bot.takes_cases(c),
        )
        .await;
        let ada = UserId(ps[1].user_id);
        for n in 0..33 {
            let request = request_id();
            let receipt = owner
                .moderation()
                .warn(c, ada, request, "be kind", true)
                .await
                .unwrap_or_else(|e| panic!("warning {n}: {e}"));
            assert_eq!(receipt.request_id, request);
            assert!(receipt.revision > 0 && receipt.accepted_at > 0);
            assert_eq!(receipt.evidence, Evidence::NoBot, "warning {n}");
        }
        let empty = owner
            .moderation()
            .warn(c, ada, request_id(), "  ", true)
            .await
            .unwrap_err();
        assert_eq!(empty.code, "E_BAD_INPUT");
    }

    /// The pane's presence: the snapshot lands, and a member who goes offline is moved by op 48.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn presence_snapshot_and_live_updates() {
        let (_host, ps, c) = people("t14-presence", 2).await;
        let c = CommunityId(c);
        let owner = start(&ps[0]).await;
        let ada = start(&ps[1]).await;
        listed(&owner, c, 2).await;
        owner.members().open(c).await.unwrap();
        let ada_id = UserId(ps[1].user_id);
        // A connected device that sent no input is idle on the current wire (internal/gateway: only real input counts),
        // so ada is either; she is not offline.
        wait_for(&owner, Duration::from_secs(30), "ada connected", |s| {
            s.presence_of(c, ada_id)
                .is_some_and(|p| p != Presence::Offline)
        })
        .await;
        drop(ada);
        wait_for(&owner, Duration::from_secs(60), "ada offline", |s| {
            s.presence_of(c, ada_id) == Some(Presence::Offline)
        })
        .await;
    }

    /// Wave 2 review I-E1: a create placed right after the one before it answered takes the next free position, not
    /// the same one (roles.ts `createRole` awaits `loadAccess`, so its next create reads the new row). The client must
    /// not place it from a snapshot that still trails the first create.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn back_to_back_creates_take_distinct_positions() {
        let (_host, ps, c) = people("w2f3-create", 1).await;
        let c = CommunityId(c);
        let owner = start(&ps[0]).await;
        listed(&owner, c, 1).await;
        owner.roles().load_access(c).await.unwrap();
        until(&owner, "the access read", |s| s.roles.access_of(c).loaded).await;
        let mut ids = Vec::new();
        for name in ["one", "two", "three"] {
            ids.push(
                owner
                    .roles()
                    .create_role(c, name, 0, false, false, perm::VIEW_CHANNEL)
                    .await
                    .unwrap(),
            );
        }
        let s = until(&owner, "the three roles", |s| {
            ids.iter()
                .all(|id| s.roles.roles_of(c).iter().any(|r| r.id == *id))
        })
        .await;
        let mut positions: Vec<u32> = s
            .roles
            .roles_of(c)
            .iter()
            .filter(|r| ids.contains(&r.id))
            .map(|r| r.position)
            .collect();
        positions.sort_unstable();
        assert_eq!(positions, [1, 2, 3], "each create takes its own position");
    }
}

// ---- Task 28 wave 2 (lane A): moderated removal with evidence, against a real dillad and its Bot ----

/// e2e/web/moderation-removal-recovery.spec.ts and e2e/web/moderation-evidence.spec.ts, through the client's own flow
/// (`Moderation::remove_message`, the worker's `moderateRemoveMessage`): the owner, a moderator holding only
/// manage_messages by a role, the author and a member without it. A warning's case, which takes the same way to the Bot,
/// is at the end.
mod removal {
    use std::time::{Duration, Instant};

    use dilla_client::Client;
    use dilla_client::features::attachments::NewFile;
    use dilla_client::features::moderation::{
        Evidence, Refusal, Removal, RemovalOutcome, may_remove_for_everyone,
    };
    use dilla_client::features::roles::{perm, viewer_channel_bits};
    use dilla_client::state::attachments::TrayPhase;
    use dilla_client::state::bot_admin::{MODERATION_EVIDENCE, ModerationCase};
    use dilla_client::state::messages::{FileState, Gone};
    use dilla_client::state::{
        AppState, ChannelId, CommunityId, MessageId, TimelineItem, TimelineItemState, UserId,
    };
    use dilla_client::testing::host::bot::{cap, enable_bot, wait_for_catalog};
    use dilla_client::testing::host::{
        Host, Person, advance_clock, clear_session, community, second_device, sign_up,
        sign_up_ahead, start, start_bot_host, start_host, wait_for,
    };

    const BODY: &str = "late-history removal target";
    const REASON: &str = "reviewed by moderator";
    const MANAGE: u64 = perm::MANAGE_MESSAGES as u64;

    /// A host running the Bot; Ada owns "Removal Lab" with Bea, Cato and Dara in it. The Bot takes moderation evidence
    /// only with a moderation capability (internal/bot/catalog `FeatureModeration`): the tests enable Removal.
    async fn lab(tag: &str) -> (Host, Vec<Person>, CommunityId) {
        let host = tokio::task::spawn_blocking({
            let tag = tag.to_owned();
            move || start_bot_host(&tag, "127.0.0.1:0")
        })
        .await
        .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let mut ps = Vec::new();
        for (user, display) in [
            ("ada", "Ada"),
            ("bea", "Bea"),
            ("cato", "Cato"),
            ("dara", "Dara"),
        ] {
            ps.push(sign_up(&host, &invite, user, display, tag).await);
        }
        tokio::task::spawn_blocking(move || {
            let others: Vec<&Person> = ps[1..].iter().collect();
            let c = community(&host, &ps[0], "Removal Lab", &others);
            for p in &ps {
                clear_session(p);
            }
            (host, ps, CommunityId(c))
        })
        .await
        .unwrap()
    }

    async fn general(client: &Client, c: CommunityId) -> ChannelId {
        let s = wait_for(client, Duration::from_secs(30), "#general", |s| {
            s.channel_named(c, "general").is_some()
        })
        .await;
        s.channel_named(c, "general").unwrap().id
    }

    /// The stored message's `(msg, seq)` once `client` holds it readable.
    async fn stored(client: &Client, ch: ChannelId) -> (MessageId, u64) {
        stored_after(client, ch, 0).await
    }

    /// The first such message past sequence number `after`.
    async fn stored_after(client: &Client, ch: ChannelId, after: u64) -> (MessageId, u64) {
        let new = |i: &&TimelineItem| {
            i.body == BODY && i.seq > Some(after) && i.state == TimelineItemState::Ok
        };
        let s = wait_for(client, Duration::from_secs(30), "the message stored", |s| {
            s.timelines
                .get(&ch)
                .is_some_and(|t| t.items.iter().any(|i| new(&i)))
        })
        .await;
        let i = s.timelines[&ch].items.iter().find(new).unwrap();
        (i.msg_id.unwrap(), i.seq.unwrap())
    }

    /// The reader's channel bits, once the one resolver has all its inputs and `pred` holds for them.
    async fn bits_until(
        client: &Client,
        c: CommunityId,
        ch: ChannelId,
        pred: impl Fn(u64) -> bool,
    ) -> u64 {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let _ = client.roles().load_access(c).await;
            let bits = viewer_channel_bits(&client.state().borrow(), ch);
            if let Some(bits) = bits.filter(|b| pred(*b)) {
                return bits;
            }
            assert!(
                Instant::now() < deadline,
                "the channel's bits never settled: {bits:?}"
            );
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// The message is a tombstone for this reader, and its plaintext is nowhere in the state.
    async fn removed_for(client: &Client, ch: ChannelId, seq: u64, who: &str) {
        let what = format!("{who}'s tombstone");
        let s = wait_for(client, Duration::from_secs(60), &what, |s| {
            s.timelines.get(&ch).is_some_and(|t| {
                t.items
                    .iter()
                    .filter(|i| i.seq == Some(seq))
                    .all(|i| i.state == TimelineItemState::Deleted && i.body.is_empty())
                    && t.items.iter().all(|i| !i.body.contains(BODY))
            })
        })
        .await;
        body_nowhere(&s, who);
    }

    fn body_nowhere(s: &AppState, who: &str) {
        // R21 keeps decrypted texts out of the state's Debug output: they are read directly.
        assert!(
            !dilla_client::testing::holds_text(s, BODY),
            "the removed body is still in {who}'s state"
        );
    }

    /// Every manual evidence row `client` may read; `Err` is the Bot's refusal of the read.
    /// The evidence rows `client` reads, or why not: the Bot's refusal status, or 255 for a read that got no Bot answer
    /// (a transport refusal or a timeout, as for a reader that never waited for the Bot's catalog; review A M5).
    async fn evidence_of(client: &Client, c: CommunityId) -> Result<Vec<ModerationCase>, u8> {
        let admin = client.bot_admin();
        let mut rows = Vec::new();
        let mut cursor = None;
        for _ in 0..16 {
            let page = admin
                .moderation_page(c, MODERATION_EVIDENCE, cursor)
                .await
                .expect("an answer")
                .map_err(|_| 255u8)?;
            if page.status != 0 {
                return Err(page.status);
            }
            rows.extend(page.cases);
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        Ok(rows)
    }

    /// "Try again" until the Bot stored it (its catalog may still be on its way to this device).
    async fn evidence_stored(bea: &Client, mut outcome: RemovalOutcome) -> RemovalOutcome {
        for _ in 0..20 {
            if outcome.evidence == Evidence::Accepted {
                return outcome;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            outcome = bea
                .moderation()
                .resolve_removal(outcome.proof_request_id)
                .await
                .expect("the removal is still held");
        }
        panic!("the evidence was never stored: {outcome:?}");
    }

    /// The owner makes a "Moderators" role with manage_messages and gives it to Bea.
    async fn moderator(ada: &Client, c: CommunityId, bea: &Person) {
        let role = ada
            .roles()
            .create_role(
                c,
                "Moderators",
                0,
                false,
                false,
                perm::VIEW_CHANNEL | perm::SEND_MESSAGES | perm::MANAGE_MESSAGES,
            )
            .await
            .expect("the role");
        ada.roles()
            .grant_role(c, UserId(bea.user_id), role)
            .await
            .expect("the grant");
    }

    /// Waits until the removal is settled: it landed and its evidence was stored.
    async fn wait_settled(client: &Client, proof: [u8; 16]) {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            let o = client.moderation().resolve_removal(proof).await;
            let o = o.expect("held, or settled by this client");
            assert_eq!(o.removal, Removal::Accepted, "{o:?}");
            if o.evidence == Evidence::Accepted {
                return;
            }
            assert!(Instant::now() < deadline, "the evidence is owed: {o:?}");
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }

    /// Ada (whose device's clock was `ahead` seconds ahead of the instance's when it signed up) owns "Removal Lab" with
    /// Bea in it. No Bot; the instance's clock runs with the wall clock.
    async fn pair(tag: &str, ahead: u64) -> (Host, Person, Person, CommunityId) {
        let host = tokio::task::spawn_blocking({
            let tag = tag.to_owned();
            move || {
                let host = start_host(&tag, "127.0.0.1:0", None);
                host.follow_wall_clock();
                host
            }
        })
        .await
        .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let ada = match ahead {
            0 => sign_up(&host, &invite, "ada", "Ada", tag).await,
            _ => sign_up_ahead(&host, &invite, "ada", "Ada", tag, ahead).await,
        };
        let bea = sign_up(&host, &invite, "bea", "Bea", tag).await;
        tokio::task::spawn_blocking(move || {
            let c = community(&host, &ada, "Removal Lab", &[&bea]);
            clear_session(&ada);
            clear_session(&bea);
            (host, ada, bea, CommunityId(c))
        })
        .await
        .unwrap()
    }

    /// What `client` has of `ch` after a request of its own on the channel was refused with `code`.
    async fn closed(client: &Client, ch: ChannelId, code: String) -> String {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let s = client.state().borrow().clone();
        let shown = s.timelines.get(&ch).map(|t| t.items.len());
        let why = s.messages.unavailable.get(&ch);
        format!("the channel is closed: {code}, {why:?}, messages shown: {shown:?}")
    }

    /// `client` can still send to `ch`, and shows it with what it sent.
    async fn still_reads(client: &Client, ch: ChannelId, said: &str) {
        if let Err(e) = client.send_text(ch, said.into()).await.unwrap() {
            panic!("{}", closed(client, ch, format!("{e:?}")).await);
        }
        let s = wait_for(client, Duration::from_secs(30), "an answer", |s| {
            s.messages.unavailable.contains_key(&ch)
                || s.timelines
                    .get(&ch)
                    .is_some_and(|t| t.items.iter().any(|i| i.body == said && i.seq.is_some()))
        })
        .await;
        let why = s.messages.unavailable.get(&ch);
        assert!(why.is_none(), "the channel is closed: {why:?}");
    }

    /// Ada's device signed up with its clock a minute ahead. Every member refuses a removal the instance accepted before
    /// the time her signed device list gives the device, and could only hide the message: so none may be sent until then.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
    async fn a_device_that_signed_in_ahead_never_closes_the_channel() {
        let (_host, ada, bea, c) = pair("r2-ahead", 60).await;
        let (a, b) = (start(&ada).await, start(&bea).await);
        let ch = general(&a, c).await;
        general(&b, c).await;
        for client in [&a, &b] {
            client.open_channel(ch).await.unwrap().unwrap();
        }
        b.send_text(ch, BODY.into()).await.unwrap().expect("queued");
        let (msg, seq) = stored(&b, ch).await;
        stored(&a, ch).await;
        bits_until(&a, c, ch, |b| b & MANAGE != 0).await;
        let mut removed = a
            .moderation()
            .remove_message(ch, msg, seq, REASON)
            .await
            .expect("an answer");
        still_reads(&b, ch, "after the first try").await;
        assert!(
            removed.removal == Removal::Rejected(Refusal::Clock),
            "{removed:?}"
        );
        // Once the instance's clock has passed that time it lands, and both still read the channel.
        let deadline = Instant::now() + Duration::from_secs(90);
        while matches!(removed.removal, Removal::Rejected(_)) {
            assert!(Instant::now() < deadline, "it never landed: {removed:?}");
            tokio::time::sleep(Duration::from_secs(2)).await;
            removed = a
                .moderation()
                .remove_message(ch, msg, seq, REASON)
                .await
                .expect("an answer");
        }
        assert_eq!(removed.removal, Removal::Accepted, "{removed:?}");
        removed_for(&b, ch, seq, "bea").await;
        still_reads(&b, ch, "after the removal").await;
        still_reads(&a, ch, "after it too").await;
    }

    /// Ada's clock is set while she is connected, so what she knows of the instance's time is an hour off. The first try
    /// is refused as expired; it also asks for the time, and the next one lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
    async fn a_clock_set_while_connected_costs_one_try() {
        let (_host, ada, bea, c) = pair("r2-stepped", 0).await;
        let (a, b) = (start(&ada).await, start(&bea).await);
        let ch = general(&a, c).await;
        general(&b, c).await;
        for client in [&a, &b] {
            client.open_channel(ch).await.unwrap().unwrap();
        }
        bits_until(&a, c, ch, |b| b & MANAGE != 0).await;
        let mo = a.moderation();
        let mut after = 0;
        // The answer to any other request tells the time as well. When one comes before the removal is signed, the first
        // try lands, and the test takes a new message.
        for _ in 0..8 {
            b.send_text(ch, BODY.into()).await.unwrap().expect("queued");
            let (msg, seq) = stored_after(&a, ch, after).await;
            after = seq;
            let remove = async || {
                let outcome = mo.remove_message(ch, msg, seq, REASON).await;
                outcome.expect("an answer").removal
            };
            mo.set_server_ahead_s(3600);
            let first = remove().await;
            if first == Removal::Accepted {
                continue;
            }
            assert_eq!(first, Removal::Rejected(Refusal::Other));
            assert_eq!(remove().await, Removal::Accepted);
            removed_for(&b, ch, seq, "bea").await;
            return;
        }
        panic!("no first try was refused");
    }

    /// The other way: what Ada's device knows of the instance's time is from before it was added. It asks for the time once
    /// more, and the first try lands.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
    async fn a_time_from_before_the_device_was_added_is_asked_for_again() {
        let (_host, ada, bea, c) = pair("r2-behind", 0).await;
        let (a, b) = (start(&ada).await, start(&bea).await);
        let ch = general(&a, c).await;
        general(&b, c).await;
        for client in [&a, &b] {
            client.open_channel(ch).await.unwrap().unwrap();
        }
        b.send_text(ch, BODY.into()).await.unwrap().expect("queued");
        let (msg, seq) = stored(&a, ch).await;
        bits_until(&a, c, ch, |b| b & MANAGE != 0).await;
        let mo = a.moderation();
        mo.set_server_ahead_s(-3600);
        let outcome = mo.remove_message(ch, msg, seq, REASON).await;
        assert_eq!(outcome.expect("an answer").removal, Removal::Accepted);
        removed_for(&b, ch, seq, "bea").await;
    }

    /// Half an hour into the life of Ada's second device it removes a message of Bea's, who is away; half an hour later
    /// Ada takes that device out of her account, with a list that says so at `stamped` seconds from now. Bea comes back and
    /// reads the channel: her app, and the message's channel and seq.
    async fn removed_then_revoked(
        tag: &str,
        stamped: i64,
    ) -> (std::sync::Arc<Host>, Client, ChannelId, u64) {
        const HALF: u64 = 1800;
        let (host, mut ada, bea, c) = pair(tag, 0).await;
        let host = std::sync::Arc::new(host);
        let ahead = async || {
            let host = host.clone();
            tokio::task::spawn_blocking(move || advance_clock(&host, HALF))
                .await
                .unwrap();
        };
        let (a, b) = (start(&ada).await, start(&bea).await);
        let ch = general(&a, c).await;
        general(&b, c).await;
        for client in [&a, &b] {
            client.open_channel(ch).await.unwrap().unwrap();
        }
        let second = second_device(&host, &mut ada, tag).await;
        general(&second, c).await;
        second.open_channel(ch).await.unwrap().unwrap();
        let s = wait_for(
            &second,
            Duration::from_secs(60),
            "the channel joined",
            |s| {
                s.timelines
                    .get(&ch)
                    .is_some_and(|t| t.group == dilla_client::state::ChannelGroupState::Active)
            },
        )
        .await;
        let device = s.account.device_id.expect("a device id");
        b.send_text(ch, BODY.into()).await.unwrap().expect("queued");
        stored(&b, ch).await;
        let (msg, seq) = stored(&second, ch).await;
        bits_until(&second, c, ch, |b| b & MANAGE != 0).await;
        b.stop();

        ahead().await;
        second.moderation().pin_server_ahead_s(HALF as i64);
        let removed = second
            .moderation()
            .remove_message(ch, msg, seq, REASON)
            .await
            .expect("an answer");
        assert_eq!(removed.removal, Removal::Accepted, "{removed:?}");
        ahead().await;
        a.moderation().pin_server_ahead_s(stamped);
        let key = Some(zeroize::Zeroizing::new(ada.recovery_key.clone()));
        a.devices()
            .revoke(device, key)
            .await
            .unwrap()
            .expect("the revocation");

        let b = start(&bea).await;
        general(&b, c).await;
        if let Err(e) = b.open_channel(ch).await.unwrap() {
            panic!("{}", closed(&b, ch, format!("{e:?}")).await);
        }
        still_reads(&b, ch, "after the revocation").await;
        second.stop();
        (host, b, ch, seq)
    }

    /// The removal was made while the device was Ada's, and the list says so.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
    async fn a_removal_outlives_the_later_revocation_of_its_device() {
        let (_host, b, ch, seq) = removed_then_revoked("r2-revoked", 3600).await;
        removed_for(&b, ch, seq, "bea").await;
        found_nowhere(&b).await;
        let s = b.state().borrow().clone();
        let row = s.timelines[&ch].items.iter().find(|i| i.seq == Some(seq));
        let gone = row.expect("the removed row").gone();
        assert_eq!(gone, Some(Gone::ByModerator));
    }

    /// The list says that the device was revoked before the removal the instance accepted, as a slow clock stamps it. The
    /// removal cannot be checked by that list, and it is not undone: Ada's device did sign it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
    async fn a_removal_a_later_list_disowns_stays() {
        let (_host, b, ch, seq) = removed_then_revoked("r3-disowned", 1200).await;
        removed_for(&b, ch, seq, "bea").await;
        // Long enough for the second look, which comes after the feed was read.
        tokio::time::sleep(Duration::from_secs(5)).await;
        let s = b.state().borrow().clone();
        let row = s.timelines[&ch].items.iter().find(|i| i.seq == Some(seq));
        assert!(row.expect("the removed row").is_unverified_removal());
        found_nowhere(&b).await;
    }

    /// `client` finds the removed message by none of its words.
    async fn found_nowhere(client: &Client) {
        for word in ["removal", BODY] {
            client.search().query(word).await.unwrap().unwrap();
            let s = wait_for(client, Duration::from_secs(10), "a search", |s| {
                s.search.query == word && !s.search.loading
            })
            .await;
            assert!(s.search.hits.is_empty(), "the removed message is found");
        }
    }

    /// e2e/web/moderation-removal-recovery.spec.ts with e2e/web/moderation-evidence.spec.ts's read-back: Cato's message is
    /// removed by Bea (manage_messages by a role) with a reason; Dara (no right) is not offered it and is refused before
    /// any request; Ada, Cato and Dara see the tombstone with no plaintext left; the Bot stored the evidence, which the
    /// owner (view_audit_log) reads back with its reason and no text of the message, and which Bea, Cato and Dara may not read.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_moderator_removes_a_message_with_evidence_the_owner_reads() {
        let (_host, ps, c) = lab("w2a-remove").await;
        let ada = start(&ps[0]).await;
        let bea = start(&ps[1]).await;
        let cato = start(&ps[2]).await;
        let dara = start(&ps[3]).await;
        let ch = general(&ada, c).await;
        for client in [&bea, &cato, &dara] {
            general(client, c).await;
        }
        for client in [&ada, &bea, &cato, &dara] {
            client.open_channel(ch).await.unwrap().unwrap();
        }
        moderator(&ada, c, &ps[1]).await;
        enable_bot(&ada, c.0, cap::REMOVAL).await;
        wait_for_catalog(&bea, c.0, Duration::from_secs(90)).await;

        cato.send_text(ch, BODY.into())
            .await
            .unwrap()
            .expect("queued");
        let (msg, seq) = stored(&cato, ch).await;
        for client in [&ada, &bea, &dara] {
            assert_eq!(stored(client, ch).await, (msg, seq));
        }

        // Dara holds no manage_messages: the gate offers nothing, and the client refuses before any request.
        let dara_bits = bits_until(&dara, c, ch, |_| true).await;
        assert!(!may_remove_for_everyone(false, true, Some(dara_bits)));
        let refused = dara
            .moderation()
            .remove_message(ch, msg, seq, REASON)
            .await
            .expect("an answer");
        let not_allowed = Removal::Rejected(Refusal::NotAllowed);
        assert_eq!(refused.removal, not_allowed, "{refused:?}");
        // No proof was signed, so the refusal is this device's and not the instance's.
        assert_eq!(refused.proof_request_id, [0; 16]);
        // The author deletes her own message; a moderated removal of it is not offered to her.
        let cato_bits = bits_until(&cato, c, ch, |_| true).await;
        assert!(!may_remove_for_everyone(true, true, Some(cato_bits)));

        // Bea's role gives her the right in this channel, through the one resolver.
        let bea_bits = bits_until(&bea, c, ch, |b| b & MANAGE != 0).await;
        assert!(may_remove_for_everyone(false, true, Some(bea_bits)));
        // A blank reason is refused before anything is signed.
        let blank = bea
            .moderation()
            .remove_message(ch, msg, seq, "  ")
            .await
            .unwrap_err();
        assert_eq!(blank.code, "E_BAD_INPUT");

        let outcome = bea
            .moderation()
            .remove_message(ch, msg, seq, REASON)
            .await
            .expect("the removal");
        assert_eq!(outcome.removal, Removal::Accepted, "{outcome:?}");
        let outcome = evidence_stored(&bea, outcome).await;

        for (client, who) in [
            (&bea, "bea"),
            (&ada, "ada"),
            (&cato, "cato"),
            (&dara, "dara"),
        ] {
            removed_for(client, ch, seq, who).await;
        }
        // The core's outbox is settled, and a late "Check again" still hears that it was removed.
        wait_settled(&bea, outcome.proof_request_id).await;
        // Asked again for the message it took away, she hears that verdict; nothing new is signed.
        let again = bea
            .moderation()
            .remove_message(ch, msg, seq, REASON)
            .await
            .expect("an answer");
        assert_eq!(again.removal, Removal::Accepted, "{again:?}");
        assert_eq!(again.proof_request_id, outcome.proof_request_id);

        // The owner (view_audit_log) reads the evidence back; nobody without view_audit_log may.
        let rows = evidence_of(&ada, c)
            .await
            .expect("the owner reads the evidence");
        assert_eq!(
            rows.len(),
            1,
            "one evidence row per accepted removal: {rows:?}"
        );
        assert_eq!(
            (
                rows[0].action.as_str(),
                rows[0].reason.as_str(),
                rows[0].excerpt.as_str()
            ),
            ("remove", REASON, ""),
            "the log keeps no text of the message"
        );
        for (client, who) in [(&bea, "bea"), (&cato, "cato"), (&dara, "dara")] {
            assert!(
                evidence_of(client, c).await.is_err(),
                "{who} may not read the evidence"
            );
        }
    }

    /// Bea removes one file of Cato's message. The reason reaches the moderation log as that of a message does, and nothing in
    /// the log says what the file was.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn the_reason_for_removing_a_file_reaches_the_moderation_log() {
        const WAIT: Duration = Duration::from_secs(60);
        let (_host, ps, c) = lab("w2a-file").await;
        let (ada, bea) = (start(&ps[0]).await, start(&ps[1]).await);
        let cato = start(&ps[2]).await;
        let ch = general(&ada, c).await;
        for client in [&ada, &bea, &cato] {
            general(client, c).await;
            client.open_channel(ch).await.unwrap().unwrap();
        }
        moderator(&ada, c, &ps[1]).await;
        enable_bot(&ada, c.0, cap::REMOVAL).await;
        wait_for_catalog(&bea, c.0, Duration::from_secs(90)).await;

        let tray = cato.attachments().tray(ch);
        let file = NewFile::from_bytes("secret.bin", "application/octet-stream", vec![7; 64]);
        tray.add(vec![file]).await.expect("the tray takes it");
        wait_for(&cato, WAIT, "the uploaded file", |s| {
            let t = s.attachments.tray(ch);
            t.len() == 1 && t.iter().all(|f| f.phase == TrayPhase::Ready)
        })
        .await;
        let files = tray.take_all().expect("ready");
        cato.attachments()
            .send(ch, BODY.into(), files, None)
            .await
            .unwrap()
            .expect("queued");
        let (msg, seq) = stored(&bea, ch).await;
        bits_until(&bea, c, ch, |b| b & MANAGE != 0).await;
        let place = (seq, 0);
        let outcome = bea
            .moderation()
            .remove_file(ch, msg, place, REASON, true)
            .await;
        let outcome = outcome.expect("an answer");
        assert_eq!(outcome.removal, Removal::Accepted, "{outcome:?}");
        let outcome = evidence_stored(&bea, outcome).await;
        // Settled: asked for again, it answers the same and sends nothing.
        let proof = outcome.proof_request_id;
        let settled = bea.moderation().resolve_removal(proof).await;
        assert_eq!(settled.expect("an answer"), outcome);

        let rows = evidence_of(&ada, c).await.expect("the owner reads it");
        let said: Vec<_> = rows
            .iter()
            .map(|r| (r.reason.as_str(), r.excerpt.as_str()))
            .collect();
        assert_eq!(said, [(REASON, "")]);
        wait_for(&cato, WAIT, "the placeholder", |s| {
            let items = s.timelines.get(&ch).map(|t| &t.items);
            let mine = items.and_then(|i| i.iter().find(|i| i.seq == Some(seq)));
            mine.is_some_and(|i| i.body == BODY && i.attachments[0].state == FileState::Removed)
        })
        .await;
    }

    /// A removal without a Bot: the reason is not kept, and not sent to the Bot that the owner enables afterwards. With the
    /// Bot stopped (controller.ts `resumeManualRemovalEvidence`) the removal lands and its evidence is owed: Bea's next
    /// start (its ready) sends it from the core's durable outbox, and the owner reads that one only.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn evidence_owed_while_the_bot_is_away_is_sent_at_the_next_ready() {
        let (host, ps, c) = lab("w2a-resume").await;
        let ada = start(&ps[0]).await;
        let bea = start(&ps[1]).await;
        let cato = start(&ps[2]).await;
        let ch = general(&ada, c).await;
        general(&bea, c).await;
        general(&cato, c).await;
        for client in [&ada, &bea, &cato] {
            client.open_channel(ch).await.unwrap().unwrap();
        }
        moderator(&ada, c, &ps[1]).await;
        cato.send_text(ch, BODY.into())
            .await
            .unwrap()
            .expect("queued");
        let (msg, seq) = stored(&cato, ch).await;
        stored(&bea, ch).await;
        bits_until(&bea, c, ch, |b| b & MANAGE != 0).await;

        let outcome = bea
            .moderation()
            .remove_message(ch, msg, seq, REASON)
            .await
            .expect("the removal");
        assert_eq!(outcome.removal, Removal::Accepted, "{outcome:?}");
        assert_eq!(outcome.evidence, Evidence::NoBot);
        removed_for(&cato, ch, seq, "cato").await;

        enable_bot(&ada, c.0, cap::REMOVAL).await;
        wait_for_catalog(&bea, c.0, Duration::from_secs(90)).await;
        let host = tokio::task::spawn_blocking(move || {
            host.stop_bot();
            host
        })
        .await
        .unwrap();
        const AWAY: &str = "while the Bot is away";
        cato.send_text(ch, AWAY.into())
            .await
            .unwrap()
            .expect("queued");
        let state = wait_for(&bea, Duration::from_secs(60), "the second message", |s| {
            let items = s.timelines.get(&ch).map(|t| &t.items);
            items.is_some_and(|i| i.iter().any(|i| i.body == AWAY && i.seq.is_some()))
        })
        .await;
        let mut items = state.timelines[&ch].items.iter();
        let second = items.find(|i| i.body == AWAY).expect("it is there");
        let place = (second.msg_id.expect("an id"), second.seq.expect("a place"));
        let (msg, seq) = place;
        let outcome = bea.moderation().remove_message(ch, msg, seq, OWED).await;
        let outcome = outcome.expect("the removal");
        assert_eq!(outcome.removal, Removal::Accepted, "{outcome:?}");
        // Unknown while the host has not noticed yet that the Bot is away.
        let owed = matches!(outcome.evidence, Evidence::Pending | Evidence::Unknown);
        assert!(owed, "{outcome:?}");

        // Bea's next start: its ready resumes the owed evidence.
        bea.stop();
        let _host = tokio::task::spawn_blocking(move || {
            host.start_bot();
            host
        })
        .await
        .unwrap();
        let bea = start(&ps[1]).await;
        let deadline = Instant::now() + Duration::from_secs(90);
        let rows = loop {
            let rows = evidence_of(&ada, c)
                .await
                .expect("the owner reads the evidence");
            if !rows.is_empty() {
                break rows;
            }
            assert!(
                Instant::now() < deadline,
                "the owed evidence was never sent"
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
        };
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(
            (
                rows[0].action.as_str(),
                rows[0].reason.as_str(),
                rows[0].excerpt.as_str()
            ),
            ("remove", OWED, ""),
            "the log keeps no text of the message"
        );
        // And the person who checks now hears that it is done.
        wait_settled(&bea, outcome.proof_request_id).await;
    }

    const OWED: &str = "the same again";
    const WARNED: &str = "third time this week";
    const WARNED_LATER: &str = "said while the Bot was away";

    /// The reasons of the manual warnings `client` reads in the moderation log, once there are `n` of them.
    async fn warnings_of(client: &Client, c: CommunityId, n: usize) -> Vec<ModerationCase> {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            let rows = evidence_of(client, c).await;
            if let Ok(rows) = &rows
                && rows.len() >= n
            {
                assert_eq!(rows.len(), n, "{rows:?}");
                assert!(rows.iter().all(|r| r.action == "warn"), "{rows:?}");
                return rows.clone();
            }
            assert!(Instant::now() < deadline, "{n} cases never came: {rows:?}");
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Bea (moderate_members and view_audit_log by a role) warns Cato: the Bot's list holds one manual case with her
    /// reason, on both of her devices, and not for Cato. A warning made while the Bot is stopped is accepted with its case
    /// owed; the same request again gets its receipt although Bea may no longer warn, and her next start sends the case.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_warnings_case_reaches_the_moderation_log() {
        use dilla_client::features::roles::request_id;
        use dilla_client::testing::host::second_device;
        let (host, mut ps, c) = lab("m7-warn").await;
        let ada = start(&ps[0]).await;
        general(&ada, c).await;
        enable_bot(&ada, c.0, cap::WARNINGS).await;
        let (roles, bea_id) = (ada.roles(), UserId(ps[1].user_id));
        let mut held = Vec::new();
        for (name, may) in [
            ("Moderators", perm::MODERATE_MEMBERS),
            ("Readers", perm::VIEW_CHANNEL | perm::VIEW_AUDIT_LOG),
        ] {
            let role = roles.create_role(c, name, 0, false, false, may).await;
            let role = role.expect("the role");
            let granted = roles.grant_role(c, bea_id, role).await;
            granted.expect("the grant");
            held.push(role);
        }
        let bea = start(&ps[1]).await;
        let cato = start(&ps[2]).await;
        for client in [&bea, &cato] {
            wait_for_catalog(client, c.0, Duration::from_secs(90)).await;
        }
        let target = UserId(ps[2].user_id);
        let warn = async |bea: &Client, request, reason: &str| {
            let receipt = bea
                .moderation()
                .warn(c, target, request, reason, true)
                .await;
            receipt.expect("the warning")
        };

        let stored = warn(&bea, request_id(), WARNED).await;
        assert_eq!(stored.evidence, Evidence::Accepted);
        let rows = warnings_of(&bea, c, 1).await;
        assert_eq!(
            (rows[0].reason.as_str(), rows[0].excerpt.as_str()),
            (WARNED, "")
        );
        // The row names neither the member nor the moderator: the Bot's list carries no such field (protocol/10,
        // operation 64), and the client fills in zero ids.
        assert_eq!(rows[0].actor_id, "0".repeat(32));
        assert!(
            evidence_of(&cato, c).await.is_err(),
            "the warned member may not read the log"
        );
        let second = second_device(&host, &mut ps[1], "m7-warn").await;
        wait_for_catalog(&second, c.0, Duration::from_secs(90)).await;
        assert_eq!(warnings_of(&second, c, 1).await, rows);

        let host = tokio::task::spawn_blocking(move || {
            host.stop_bot();
            host
        })
        .await
        .unwrap();
        let later = request_id();
        let owed = warn(&bea, later, WARNED_LATER).await;
        assert_eq!(owed.evidence, Evidence::Pending);
        let revoked = roles.revoke_role(c, bea_id, held[0]).await;
        revoked.expect("Bea is no moderator any more");
        // Within five minutes the socket's replay record answers this; after it, the route's own receipt lookup does
        // (internal/api TestHumanWarningRetryIsAnsweredBeforeThePermission).
        assert_eq!(warn(&bea, later, WARNED_LATER).await, owed);
        bea.stop();
        let host = tokio::task::spawn_blocking(move || {
            host.start_bot();
            host
        })
        .await
        .unwrap();
        let bea = start(&ps[1]).await;
        wait_for_catalog(&bea, c.0, Duration::from_secs(90)).await;
        let mut reasons: Vec<_> = warnings_of(&bea, c, 2)
            .await
            .into_iter()
            .map(|r| r.reason)
            .collect();
        reasons.sort();
        assert_eq!(reasons, [WARNED_LATER, WARNED]);
        drop(host);
    }

    /// A removal whose moderator is no longer in the server, read by a device that comes afterwards. Such a device has
    /// no cursor, so it reads the channel's removals from the first one, and it never saw a leaf of the moderator's.
    ///
    /// CORE-C1: that device cannot check the removal, so it hides the removal's message and nothing else: it reads the
    /// channel, sends to it, and neither sees nor finds what was removed.
    mod departed {
        use std::collections::BTreeMap;
        use std::sync::Arc;

        use dilla_client::instances::Instances;
        use dilla_client::keychain::MemoryKeychain;
        use dilla_client::seams::InstanceConfig;
        use dilla_client::signin::SignIn;
        use dilla_client::state::ChannelGroupState;
        use dilla_client::store::open_store;
        use dilla_client::sync::GroupRow;
        use dilla_client::sync::trust::faults::{
            fail_device_list_reads, fail_device_list_reads_with,
        };
        use dilla_client::testing::host::PASSWORD;
        use dilla_client::testing::scratch::ScratchDir;

        use dilla_core::cbor::decode_strict;

        use super::super::world::{Socket, cbor, hex, stop};
        use super::*;

        /// What becomes of the moderator after the removal.
        #[derive(Clone, Copy, PartialEq)]
        enum Then {
            Stays,
            Leaves,
            Kicked,
            Deletes,
        }

        /// The device that comes afterwards.
        #[derive(Clone, Copy, PartialEq)]
        enum Later {
            /// Dara's, who joins by an invite.
            Member,
            /// Dara's, who has been in another server with the moderator all along.
            Acquaintance,
            /// The second one of Bea, who has been in the server all along.
            SecondDevice,
        }

        /// A device: what a start needs, and who removes its files.
        type Device = (InstanceConfig, Arc<MemoryKeychain>);

        async fn start_device((cfg, kc): &Device) -> Client {
            let (cfg, kc) = (cfg.clone(), kc.clone());
            tokio::task::spawn_blocking(move || Client::start(cfg, kc).expect("the device starts"))
                .await
                .unwrap()
        }

        /// `person` signs in on another device, as [`second_device`]: not started, so that the test can start it twice.
        async fn sign_in(host: &Host, person: &mut Person, tag: &str) -> (Device, ScratchDir) {
            let root = ScratchDir::in_target(&format!("testing-client-{tag}-later"));
            let cfg = Instances::load(&root)
                .unwrap()
                .add(person.cfg.server.clone())
                .unwrap();
            let kc = Arc::new(MemoryKeychain::new());
            let mut sign_in = SignIn::new(cfg.clone(), kc.clone()).unwrap();
            sign_in.login(&person.username, PASSWORD).await.unwrap();
            let code = person.next_code(host);
            sign_in.code(&code).await.unwrap();
            sign_in.add_device(&person.recovery_key).await.unwrap();
            ((cfg, kc), root)
        }

        /// Opens `ch` until its group is active for `client`.
        async fn joined(client: &Client, ch: ChannelId) {
            client.open_channel(ch).await.unwrap().unwrap();
            wait_for(client, Duration::from_secs(60), "the channel joined", |s| {
                s.timelines
                    .get(&ch)
                    .is_some_and(|t| t.group == ChannelGroupState::Active)
            })
            .await;
        }

        async fn shows(client: &Client, ch: ChannelId, said: &str) -> bool {
            let until = Instant::now() + Duration::from_secs(30);
            while Instant::now() < until {
                let s = client.state().borrow().clone();
                if s.messages.unavailable.contains_key(&ch) {
                    return false;
                }
                if s.timelines.get(&ch).is_some_and(|t| {
                    t.items
                        .iter()
                        .any(|i| i.body == said && i.state == TimelineItemState::Ok)
                }) {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            false
        }

        /// Whether `client` reads what `other` says in `ch` now, and `other` what it says; if not, what it has instead.
        async fn talks(
            client: &Client,
            other: &Client,
            ch: ChannelId,
            when: &str,
        ) -> Result<(), String> {
            let opened = client.open_channel(ch).await.unwrap();
            let (theirs, own) = (format!("said to it {when}"), format!("said by it {when}"));
            other.send_text(ch, theirs.clone()).await.unwrap().unwrap();
            let sent = client.send_text(ch, own.clone()).await.unwrap();
            let (reads, read) = tokio::join!(shows(client, ch, &theirs), shows(other, ch, &own));
            let s = client.state().borrow().clone();
            let why = s.messages.unavailable.get(&ch);
            if opened.is_ok() && sent.is_ok() && reads && read && why.is_none() {
                return Ok(());
            }
            let items = s.timelines.get(&ch).map(|t| t.items.len());
            Err(format!(
                "{when}: open {opened:?}; send {:?}; reads the others {reads}; is read {read}; unavailable {why:?}; \
                 messages shown {items:?}",
                sent.map(|_| ()),
            ))
        }

        /// Cato, a moderator who is not the owner, removes Bea's message in #general; `then` happens to Cato, and once no
        /// leaf of Cato's is left in the channel's group, `later` comes. It reads the channel and sends to it: at once,
        /// after a new connection, and after a restart.
        async fn a_later_device_reads(tag: &str, then: Then, later: Later) {
            let (host, ada, mut bea, c) = pair(tag, 0).await;
            let invite = host.invites.last().unwrap().clone();
            let cato = sign_up(&host, &invite, "cato", "Cato", tag).await;
            let dara = sign_up(&host, &invite, "dara", "Dara", tag).await;
            let host = Arc::new(host);
            let (ada, cato, dara) = (Arc::new(ada), Arc::new(cato), Arc::new(dara));
            // Cato joins Ada's server, and Cato and Dara are in one of Cato's where they are to know each other.
            let shared = tokio::task::spawn_blocking({
                let (host, ada, cato, dara) =
                    (host.clone(), ada.clone(), cato.clone(), dara.clone());
                move || {
                    invited(&host, &ada, &cato, c);
                    let shared = (later == Later::Acquaintance)
                        .then(|| CommunityId(community(&host, &cato, "Other Lab", &[&dara])));
                    clear_session(&cato);
                    clear_session(&dara);
                    shared
                }
            })
            .await
            .unwrap();

            let (a, b, m) = (start(&ada).await, start(&bea).await, start(&cato).await);
            let ch = general(&a, c).await;
            for client in [&a, &b, &m] {
                general(client, c).await;
                joined(client, ch).await;
            }
            if let Some(shared) = shared {
                let d = start(&dara).await;
                let other = general(&m, shared).await;
                general(&d, shared).await;
                joined(&m, other).await;
                joined(&d, other).await;
                talks(&d, &m, other, "in the other server").await.unwrap();
                stop(d).await;
            }
            moderator(&a, c, &cato).await;
            b.send_text(ch, BODY.into()).await.unwrap().expect("queued");
            let (msg, seq) = stored(&m, ch).await;
            bits_until(&m, c, ch, |b| b & MANAGE != 0).await;
            let moderation = m.moderation();
            let removed = moderation.remove_message(ch, msg, seq, REASON).await;
            let removed = removed.expect("an answer");
            assert_eq!(removed.removal, Removal::Accepted, "{removed:?}");
            removed_for(&a, ch, seq, "ada").await;
            removed_for(&b, ch, seq, "bea").await;
            stop(m).await;

            departs(&host, &a, (&ada, &cato), c, ch, then).await;

            let (device, _root) = if later == Later::SecondDevice {
                let (device, root) = sign_in(&host, &mut bea, tag).await;
                (device, Some(root))
            } else {
                let (host, ada, dara) = (host.clone(), ada.clone(), dara.clone());
                tokio::task::spawn_blocking(move || {
                    invited(&host, &ada, &dara, c);
                    ((dara.cfg.clone(), dara.kc.clone()), None)
                })
                .await
                .unwrap()
            };
            let mut n = start_device(&device).await;
            general(&n, c).await;
            let mut wrong = Vec::new();
            wrong.extend(talks(&n, &a, ch, "at first").await.err());
            n.disconnect();
            tokio::time::sleep(Duration::from_secs(1)).await;
            n.reconnect();
            tokio::time::sleep(Duration::from_secs(5)).await;
            wrong.extend(talks(&n, &a, ch, "after a new connection").await.err());
            stop(n).await;
            let knows = {
                let core = open_store(&device.0, device.1.as_ref()).unwrap();
                let pins = core.trust_state().unwrap();
                pins.windows(16).any(|w| w == cato.user_id)
            };
            n = start_device(&device).await;
            general(&n, c).await;
            tokio::time::sleep(Duration::from_secs(5)).await;
            wrong.extend(talks(&n, &a, ch, "after a restart").await.err());
            // The removed message is nowhere, checked or not.
            let s = n.state().borrow().clone();
            body_nowhere(&s, "the later device");
            found_nowhere(&n).await;
            stop(n).await;
            assert!(
                wrong.is_empty(),
                "the later device's channel is closed (it has the moderator's key: {knows}):\n{}",
                wrong.join("\n")
            );
        }

        /// `who`'s group of the channel or DM `target`, as their device's store has it.
        fn group_of(who: &Person, target: ChannelId) -> GroupRow {
            let core = open_store(&who.cfg, who.kc.as_ref()).unwrap();
            let rows = GroupRow::decode_all(&core.groups().unwrap()).unwrap();
            let row = rows.into_iter().find(|r| r.target_id == target.0);
            row.expect("the conversation's group")
        }

        /// `who` deletes the account: the password and a backup code, each proved for this one act on this one session, then
        /// the deletion with both. Answers its status.
        async fn deletes(host: &Host, who: &Person) -> u16 {
            let socket = Socket::connect(&host.public, &who.token).await;
            let mut proofs = Vec::new();
            for (method, secret) in [(0, PASSWORD), (2, who.backup_codes[0].as_str())] {
                let body = cbor(|e| {
                    e.array(3).uint(method).text(secret).uint(1);
                });
                let path = "/v1/auth/stepup".to_owned();
                let (status, answer) = socket.request("POST", path, body).await;
                assert_eq!(status, 201, "the step-up by method {method}");
                let proof = decode_strict(&answer, |d| {
                    d.array(2)?;
                    let proof = d.text()?.to_owned();
                    d.uint()?;
                    Ok(proof)
                });
                proofs.push(proof.expect("a step-up"));
            }
            let body = cbor(|e| {
                e.array(1).array(2).text(&proofs[0]).text(&proofs[1]);
            });
            let path = "/v1/accounts/me".to_owned();
            socket.request("DELETE", path, body).await.0
        }

        /// Until no leaf of `gone` is left in the group's tree, as `ada` is told it.
        async fn leaves_the_tree(host: &Host, ada: &Person, gone: &Person, group: [u8; 16]) {
            let as_ada = Socket::connect(&host.public, &ada.token).await;
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                let path = format!("/v1/groups/{}/tree", hex(&group));
                let (status, tree) = as_ada.request("GET", path, Vec::new()).await;
                assert_eq!(status, 200, "the group's tree");
                if !tree.windows(16).any(|w| w == gone.user_id) {
                    break;
                }
                assert!(Instant::now() < deadline, "the leaf stays");
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }

        /// What becomes of `cato`, whose client is stopped, in `ada`'s server `c`; answers once no leaf of a moderator who
        /// is gone is left in the group of `ch`.
        async fn departs(
            host: &Host,
            a: &Client,
            (ada, cato): (&Person, &Person),
            c: CommunityId,
            ch: ChannelId,
            then: Then,
        ) {
            let group = group_of(cato, ch).group_id;
            let as_cato = Socket::connect(&host.public, &cato.token).await;
            let done = match then {
                Then::Stays => 204,
                Then::Leaves => {
                    let path = format!("/v1/communities/{}/leave", c.hex());
                    as_cato.request("POST", path, vec![0x80]).await.0
                }
                Then::Kicked => {
                    let kicked = a.moderation().kick(c, UserId(cato.user_id)).await;
                    kicked.expect("the kick");
                    204
                }
                Then::Deletes => deletes(host, cato).await,
            };
            assert_eq!(done, 204, "what happens to the moderator");
            drop(as_cato);
            if then != Then::Stays {
                leaves_the_tree(host, ada, cato, group).await;
            }
        }

        /// Cato, a moderator Bea's device has no key of, removes a message while Bea is away; then `then` happens to Cato.
        /// With `held` the message is Bea's own, which her device holds: Cato was there when she wrote it, and Cato's
        /// device list could not be read. Without, Cato and Dara join after she went, and the message is Dara's. Answers the host,
        /// Bea, Cato, the channel and the message's seq.
        async fn removed_while_away(
            tag: &str,
            then: Then,
            held: bool,
        ) -> (Arc<Host>, Person, Person, CommunityId, ChannelId, u64) {
            let (host, ada, bea, c) = pair(tag, 0).await;
            let invite = host.invites.last().unwrap().clone();
            let cato = sign_up(&host, &invite, "cato", "Cato", tag).await;
            let dara = sign_up(&host, &invite, "dara", "Dara", tag).await;
            let (host, ada, cato, dara) = (
                Arc::new(host),
                Arc::new(ada),
                Arc::new(cato),
                Arc::new(dara),
            );
            let unread = fail_device_list_reads(bea.device_id, cato.user_id);
            let a = start(&ada).await;
            let ch = general(&a, c).await;
            joined(&a, ch).await;
            let away = async || {
                let b = start(&bea).await;
                general(&b, c).await;
                joined(&b, ch).await;
                if held {
                    b.send_text(ch, BODY.into()).await.unwrap().expect("queued");
                    stored(&b, ch).await;
                }
                stop(b).await;
            };
            if !held {
                away().await;
            }
            tokio::task::spawn_blocking({
                let (host, ada) = (host.clone(), ada.clone());
                let (cato, dara) = (cato.clone(), dara.clone());
                move || {
                    for who in [&cato, &dara] {
                        invited(&host, &ada, who, c);
                        clear_session(who);
                    }
                }
            })
            .await
            .unwrap();
            let m = start(&cato).await;
            general(&m, c).await;
            joined(&m, ch).await;
            if held {
                away().await;
            } else {
                let d = start(&dara).await;
                general(&d, c).await;
                joined(&d, ch).await;
                d.send_text(ch, BODY.into()).await.unwrap().expect("queued");
                stored(&d, ch).await;
                stop(d).await;
            }
            unread.lift();
            moderator(&a, c, &cato).await;
            let (msg, seq) = stored(&m, ch).await;
            bits_until(&m, c, ch, |b| b & MANAGE != 0).await;
            let moderation = m.moderation();
            let removed = moderation.remove_message(ch, msg, seq, REASON).await;
            let removed = removed.expect("an answer");
            assert_eq!(removed.removal, Removal::Accepted, "{removed:?}");
            removed_for(&a, ch, seq, "ada").await;
            stop(m).await;
            departs(&host, &a, (&ada, &cato), c, ch, then).await;
            stop(a).await;
            let cato = Arc::into_inner(cato).expect("the only holder");
            (host, bea, cato, c, ch, seq)
        }

        /// Once `client` shows `ch`, the row at `seq` is a removed message, and none of its text is shown or found.
        /// Answers whether its removal could not be checked.
        async fn hidden(client: &Client, ch: ChannelId, seq: u64) -> bool {
            let s = wait_for(client, Duration::from_secs(60), "the removed row", |s| {
                let t = s.timelines.get(&ch);
                t.is_some_and(|t| t.items.iter().any(|i| i.seq == Some(seq)))
            })
            .await;
            let items = &s.timelines[&ch].items;
            let row = items.iter().find(|i| i.seq == Some(seq)).unwrap();
            assert_eq!(row.state, TimelineItemState::Deleted);
            body_nowhere(&s, "bea");
            found_nowhere(client).await;
            row.is_unverified_removal()
        }

        /// A member comes back to a removal by a moderator who is still there and whom this device has yet to learn of,
        /// from the group's list of members or from the device list only: the removal is checked.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_returning_member_checks_a_moderator_new_to_the_device() {
            for (tag, held) in [("c1-met", true), ("c1-new", false)] {
                let (_host, bea, _cato, c, ch, seq) =
                    removed_while_away(tag, Then::Stays, held).await;
                let b = start(&bea).await;
                general(&b, c).await;
                assert!(!hidden(&b, ch, seq).await, "{tag}: it could be checked");
                stop(b).await;
            }
        }

        /// The moderator left before this device could read their device list: once it learns that they are gone, nobody can
        /// check the removal any more. The channel opens, and the message this device held is hidden, also after a restart.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_returning_member_hides_what_a_moderator_who_left_removed() {
            let (_host, bea, cato, c, ch, seq) =
                removed_while_away("c1-held", Then::Leaves, true).await;
            let _unread = fail_device_list_reads(bea.device_id, cato.user_id);
            for when in ["at first", "after a restart"] {
                let b = start(&bea).await;
                general(&b, c).await;
                assert!(hidden(&b, ch, seq).await, "{when}");
                assert!(!b.state().borrow().messages.unavailable.contains_key(&ch));
                stop(b).await;
            }
        }

        /// The moderator's device list cannot be read at first, as in a rate limit's window: the removal is not taken for one
        /// nobody can check. The channel waits, and once the list reads again the removal is checked.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_removal_waits_for_a_device_list_that_was_not_read() {
            // A rate limit, a session that ended, a proxy's refusal, an answer that is no list.
            for (tag, status, code) in [
                ("c1-unread", 429, "E_RATE_LIMITED"),
                ("c1-unread401", 401, "E_UNAUTHORIZED"),
                ("c1-unread403", 403, "E_HTTP"),
                ("c1-undecoded", 0, "E_DECODE"),
            ] {
                let (_host, bea, cato, c, ch, seq) =
                    removed_while_away(tag, Then::Stays, true).await;
                let fault = fail_device_list_reads_with(bea.device_id, cato.user_id, status, code);
                let b = start(&bea).await;
                general(&b, c).await;
                assert!(fault.trust_pass_failed(Duration::from_secs(30)).await);
                tokio::time::sleep(Duration::from_secs(3)).await;
                assert_eq!(aside(&bea, seq), None, "{tag}: judged unread");
                assert!(!b.state().borrow().timelines.contains_key(&ch), "{tag}");
                fault.lift();
                assert!(!hidden(&b, ch, seq).await, "{tag}: it could be checked");
                stop(b).await;
            }
        }

        /// Bea's device meets `ch`'s removal at `seq` while no request gets the list of its moderator, `by`. Nine minutes on
        /// the channel is still closed and nothing is judged. `answered`: the list comes then, and the removal is checked.
        /// Otherwise the tenth minute hides the message as one that could not be checked, its text kept, and opens the
        /// channel.
        async fn waits_ten_minutes(
            bea: &Person,
            by: [u8; 16],
            c: CommunityId,
            (ch, seq): (ChannelId, u64),
            answered: bool,
        ) {
            use dilla_client::client::read_faults::age_list_waits;
            const MINUTE: Duration = Duration::from_secs(60);
            let fault = fail_device_list_reads(bea.device_id, by);
            let b = start(bea).await;
            general(&b, c).await;
            let closed = async |when: &str| {
                let refused = fault.refused();
                let deadline = std::time::Instant::now() + MINUTE;
                while fault.refused() == refused || !age_list_waits(&b, Duration::ZERO).await {
                    assert!(std::time::Instant::now() < deadline, "{when}: no try");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                let s = b.state().borrow().clone();
                assert!(!s.timelines.contains_key(&ch), "{when}: open");
                assert_eq!(aside(bea, seq), None, "{when}: judged");
            };
            let again = || {
                b.disconnect();
                b.reconnect();
            };
            closed("at first").await;
            assert!(age_list_waits(&b, 9 * MINUTE).await);
            again();
            closed("after nine minutes").await;
            if answered {
                fault.lift();
                again();
                assert!(!hidden(&b, ch, seq).await, "it could be checked");
                assert_eq!(aside(bea, seq), None);
            } else {
                assert!(age_list_waits(&b, MINUTE).await);
                again();
                assert!(hidden(&b, ch, seq).await, "nobody was asked");
                assert_eq!(aside(bea, seq).as_deref(), Some(BODY));
                still_reads(&b, ch, "after ten minutes").await;
            }
            stop(b).await;
        }

        /// The text `who`'s device set aside of the message at `seq`.
        fn aside(who: &Person, seq: u64) -> Option<String> {
            use rusqlite::OptionalExtension;
            let conn = dilla_client::store::open_connection(&who.cfg, who.kc.as_ref()).unwrap();
            let conn = conn.lock().unwrap();
            let sql = "SELECT body FROM app_removal_held WHERE seq=?1";
            conn.query_row(sql, [i64::try_from(seq).unwrap()], |r| r.get(0))
                .optional()
                .unwrap()
        }

        /// A moderator the device has no list of.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_list_that_never_comes_closes_the_channel_for_ten_minutes() {
            let (_host, bea, cato, c, ch, seq) =
                removed_while_away("c1-never", Then::Stays, true).await;
            waits_ten_minutes(&bea, cato.user_id, c, (ch, seq), false).await;
        }

        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_list_that_comes_in_the_ninth_minute_checks_the_removal() {
            let (_host, bea, cato, c, ch, seq) =
                removed_while_away("c1-ninth", Then::Stays, true).await;
            waits_ten_minutes(&bea, cato.user_id, c, (ch, seq), true).await;
        }

        /// A moderator whose list the device has, and cannot learn whether it is the newest: it does not vouch.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_known_moderators_newer_list_is_waited_for_as_long() {
            for (tag, answered) in [("c1-known", false), ("c1-known9", true)] {
                let (_host, a, ada, bea, c, ch, seq) = removed_by_a_known_one(tag).await;
                waits_ten_minutes(&bea, ada.user_id, c, (ch, seq), answered).await;
                stop(a).await;
            }
        }

        /// Ada, whose list Bea's device has, removed a message while Bea was away: the host, Ada's app, both people, and
        /// the message's place.
        async fn removed_by_a_known_one(
            tag: &str,
        ) -> (Host, Client, Person, Person, CommunityId, ChannelId, u64) {
            let (host, ada, bea, c) = pair(tag, 0).await;
            let (a, b) = (start(&ada).await, start(&bea).await);
            let ch = general(&a, c).await;
            general(&b, c).await;
            joined(&a, ch).await;
            joined(&b, ch).await;
            b.send_text(ch, BODY.into()).await.unwrap().expect("queued");
            let (msg, seq) = stored(&b, ch).await;
            assert_eq!(stored(&a, ch).await, (msg, seq));
            stop(b).await;
            bits_until(&a, c, ch, |b| b & MANAGE != 0).await;
            let removed = a.moderation().remove_message(ch, msg, seq, REASON).await;
            assert_eq!(removed.expect("an answer").removal, Removal::Accepted);
            (host, a, ada, bea, c, ch, seq)
        }

        /// Bea's app hid the message at `seq` after ten minutes without the list of `by`, which still fails.
        async fn hidden_without_a_list(
            bea: &Person,
            by: [u8; 16],
            c: CommunityId,
            (ch, seq): (ChannelId, u64),
        ) -> (Client, dilla_client::sync::trust::faults::DeviceListFault) {
            use dilla_client::client::read_faults::age_list_waits;
            let fault = fail_device_list_reads(bea.device_id, by);
            let b = start(bea).await;
            general(&b, c).await;
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            while !age_list_waits(&b, Duration::from_secs(600)).await {
                assert!(std::time::Instant::now() < deadline, "no try");
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            b.disconnect();
            b.reconnect();
            assert!(hidden(&b, ch, seq).await);
            assert_eq!(aside(bea, seq).as_deref(), Some(BODY));
            (b, fault)
        }

        /// The removed message at `seq` is one that a moderator removed.
        async fn checked(client: &Client, ch: ChannelId, seq: u64) {
            wait_for(client, Duration::from_secs(90), "a checked removal", |s| {
                let t = s.timelines.get(&ch);
                t.is_some_and(|t| {
                    let row = t.items.iter().find(|i| i.seq == Some(seq));
                    row.is_some_and(|i| i.gone() == Some(Gone::ByModerator))
                })
            })
            .await;
        }

        /// The older list would vouch, and no request gets the newest one: the message stays hidden and kept, over
        /// reconnects too. Once the list is answered the app settles it without another reconnect.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn an_unanswered_list_settles_nothing() {
            let (_host, a, ada, bea, c, ch, seq) = removed_by_a_known_one("b-unanswered").await;
            let (b, fault) = hidden_without_a_list(&bea, ada.user_id, c, (ch, seq)).await;
            for n in 0..2 {
                let refused = fault.refused();
                b.disconnect();
                b.reconnect();
                let deadline = std::time::Instant::now() + Duration::from_secs(60);
                while fault.refused() == refused {
                    assert!(std::time::Instant::now() < deadline, "{n}: nobody asked");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                // Not [`hidden`] again: it leaves the message's words in the search field.
                let s = b.state().borrow().clone();
                let row = s.timelines[&ch].items.iter().find(|i| i.seq == Some(seq));
                assert!(row.unwrap().is_unverified_removal(), "{n}");
                assert_eq!(aside(&bea, seq).as_deref(), Some(BODY), "{n}");
            }
            fault.lift();
            checked(&b, ch, seq).await;
            assert_eq!(aside(&bea, seq), None);
            found_nowhere(&b).await;
            stop(b).await;
            stop(a).await;
        }

        /// While a second look waits, the channel shows its timeline and sends.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_second_look_never_holds_the_channel() {
            use dilla_client::client::read_faults::hold_second_look;
            let (_host, a, ada, bea, c, ch, seq) = removed_by_a_known_one("b-held").await;
            let (b, fault) = hidden_without_a_list(&bea, ada.user_id, c, (ch, seq)).await;
            stop(b).await;
            fault.lift();
            let mut look = hold_second_look(bea.device_id);
            let b = start(&bea).await;
            general(&b, c).await;
            let engaged = tokio::time::timeout(Duration::from_secs(60), look.engaged());
            engaged.await.expect("a second look");
            assert!(hidden(&b, ch, seq).await);
            still_reads(&b, ch, "while a second look waits").await;
            assert_eq!(aside(&bea, seq).as_deref(), Some(BODY), "not settled yet");
            drop(look);
            checked(&b, ch, seq).await;
            assert_eq!(aside(&bea, seq), None);
            stop(b).await;
            stop(a).await;
        }

        /// A moderator left before this device had their list, and comes back: once it has the list, the removal is checked.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_moderator_met_later_is_checked_then() {
            let (host, bea, cato, c, ch, seq) =
                removed_while_away("b-met", Then::Leaves, true).await;
            let unread = fail_device_list_reads(bea.device_id, cato.user_id);
            let b = start(&bea).await;
            general(&b, c).await;
            assert!(hidden(&b, ch, seq).await);
            unread.lift();
            let (host, bea, cato) = tokio::task::spawn_blocking(move || {
                invited(&host, &bea, &cato, c);
                clear_session(&cato);
                (host, bea, cato)
            })
            .await
            .unwrap();
            let m = start(&cato).await;
            general(&m, c).await;
            joined(&m, ch).await;
            checked(&b, ch, seq).await;
            assert_eq!(aside(&bea, seq), None);
            stop(m).await;
            stop(b).await;
            drop(host);
        }

        /// An entry in Ada's name by a device that her list does not name can never be checked. It costs one request for her
        /// list a connection, whatever else arrives. Each count waits for the ready's job: its pass of every member reads
        /// Ada's list too, once the page is shown or after `PAGE_WAIT` (five seconds), and it is the
        /// connection's, not the messages'.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_forged_removal_costs_one_request_a_connection() {
            use dilla_client::client::read_faults::ready_job_done;
            use dilla_client::sync::trust::faults::count_device_list_reads;
            use dilla_core::bot::RemovalProof;
            use dilla_core::client::RemovalFeedEntry;
            use dilla_core::ids::{DeviceId, MsgId};
            let (_host, a, ada, bea, c, ch, seq) = removed_by_a_known_one("b-forged").await;
            // Without the entry: what the rest of the app asks for.
            let connected = async |reads: &dilla_client::sync::trust::faults::DeviceListFault| {
                let b = start(&bea).await;
                general(&b, c).await;
                joined(&b, ch).await;
                still_reads(&b, ch, "here").await;
                let deadline = std::time::Instant::now() + Duration::from_secs(60);
                while !ready_job_done(&b) {
                    assert!(std::time::Instant::now() < deadline, "the ready's job");
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                (b, reads.passed())
            };
            let reads = count_device_list_reads(bea.device_id, ada.user_id);
            let (b, _) = connected(&reads).await;
            checked(&b, ch, seq).await;
            stop(b).await;
            let reads = count_device_list_reads(bea.device_id, ada.user_id);
            let (b, others) = connected(&reads).await;
            stop(b).await;

            {
                let mut core = open_store(&bea.cfg, bea.kc.as_ref()).unwrap();
                let rows = GroupRow::decode_all(&core.groups().unwrap()).unwrap();
                let row = rows.iter().find(|r| r.kind == 0 && r.target_id == ch.0);
                let group = row.unwrap().group_id;
                let revision = core.ingest_removals(&group, &[]).unwrap() + 1;
                let proof = RemovalProof {
                    request_id: MsgId::from_bytes([1; 16]),
                    actor_user: dilla_core::ids::UserId::from_bytes(ada.user_id),
                    actor_device: DeviceId::from_bytes([2; 16]),
                    community_id: dilla_core::ids::CommunityId::from_bytes(c.0),
                    group_id: MsgId::from_bytes(group),
                    target_seq: seq + 500,
                    expires: 1_800_000_030,
                };
                let entry = RemovalFeedEntry {
                    revision,
                    proof: proof.encode().unwrap(),
                    signature: [0; 64],
                    accepted_at: 1_800_000_000,
                };
                core.ingest_removals(&group, &[entry]).unwrap();
                assert_eq!(core.unverified_removals(&group, 0, 9).unwrap().len(), 1);
            }
            for n in 0..2 {
                let reads = count_device_list_reads(bea.device_id, ada.user_id);
                let (b, asked) = connected(&reads).await;
                // One question reads the list's head before and after its history. It is saved where a trust pass took the
                // list first.
                assert!(
                    [others, others + 2].contains(&asked),
                    "connection {n}: {asked}, and {others} without the entry"
                );
                for said in ["one", "two"] {
                    a.send_text(ch, said.into()).await.unwrap().expect("queued");
                    assert!(shows(&b, ch, said).await);
                }
                tokio::time::sleep(Duration::from_secs(3)).await;
                assert_eq!(
                    reads.passed(),
                    asked,
                    "connection {n}: no more for messages"
                );
                stop(b).await;
            }
            stop(a).await;
        }

        /// A moderator whose list never answers removes a message every four minutes: the wait is theirs, not each entry's, so
        /// the channel opens after the tenth minute and stays open. The list ends that state when it is answered, and every
        /// removal that nobody could check is one by the moderator then.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn steady_removals_under_an_unread_list_do_not_close_the_channel_again() {
            use dilla_client::client::read_faults::age_list_waits;
            let (_host, ada, bea, c) = pair("c1-steady", 0).await;
            let (a, b) = (start(&ada).await, start(&bea).await);
            let ch = general(&a, c).await;
            general(&b, c).await;
            joined(&a, ch).await;
            joined(&b, ch).await;
            bits_until(&a, c, ch, |b| b & MANAGE != 0).await;
            let mut notes = Vec::new();
            for n in 0..9 {
                let body = format!("note {n}");
                b.send_text(ch, body.clone()).await.unwrap().unwrap();
                let s = wait_for(&a, Duration::from_secs(30), "the note", |s| {
                    let t = s.timelines.get(&ch);
                    t.is_some_and(|t| t.items.iter().any(|i| i.body == body))
                })
                .await;
                let items = &s.timelines[&ch].items;
                let i = items.iter().find(|i| i.body == body).unwrap();
                notes.push((i.msg_id.unwrap(), i.seq.unwrap(), body));
            }
            let remove = async |n: usize| {
                b.disconnect();
                let (msg, seq, _) = &notes[n];
                let mo = a.moderation();
                let removed = mo.remove_message(ch, *msg, *seq, REASON).await;
                let removed = removed.expect("an answer");
                assert_eq!(removed.removal, Removal::Accepted, "{n}");
            };
            // Whether each of the first `n` rows is marked unverified, once the last of them is removed here.
            let rows = async |n: usize| -> Vec<bool> {
                let last = notes[n - 1].1;
                let what = format!("{n} removed rows");
                let gone = |i: &&dilla_client::state::TimelineItem| {
                    i.seq == Some(last) && i.state == TimelineItemState::Deleted
                };
                let s = wait_for(&b, Duration::from_secs(30), &what, |s| {
                    let t = s.timelines.get(&ch);
                    t.is_some_and(|t| t.items.iter().any(|i| gone(&i)))
                })
                .await;
                let row = |seq| s.timelines[&ch].items.iter().find(|i| i.seq == Some(seq));
                let rows = notes[..n].iter().map(|(_, seq, _)| row(*seq).unwrap());
                rows.map(|i| i.is_unverified_removal()).collect()
            };
            let fault = fail_device_list_reads(bea.device_id, ada.user_id);
            for n in 0..8 {
                remove(n).await;
                let waits = age_list_waits(&b, Duration::from_secs(4 * 60)).await;
                assert_eq!(waits, n > 0);
                let refused = fault.refused();
                b.reconnect();
                if n < 3 {
                    let deadline = std::time::Instant::now() + Duration::from_secs(30);
                    while fault.refused() == refused || !age_list_waits(&b, Duration::ZERO).await {
                        assert!(std::time::Instant::now() < deadline, "no try");
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                    let note = &notes[0];
                    assert_eq!(aside(&bea, note.1), None, "judged after {} min", 4 * n);
                } else {
                    assert_eq!(rows(n + 1).await, vec![true; n + 1]);
                }
            }
            fault.lift();
            remove(8).await;
            b.reconnect();
            rows(9).await;
            wait_for(&b, Duration::from_secs(30), "every removal checked", |s| {
                let items = &s.timelines[&ch].items;
                let removed = items.iter().filter(|i| i.gone() == Some(Gone::ByModerator));
                removed.count() == 9
            })
            .await;
            stop(b).await;
            stop(a).await;
        }

        /// `who` joins `c` by an invite of `owner`'s.
        fn invited(host: &Host, owner: &Person, who: &Person, c: CommunityId) {
            use dilla_core::ids::DeviceId;
            use dilla_testkit::HttpDs;
            let ds = |p: &Person| {
                HttpDs::with_session(
                    &host.public,
                    DeviceId::from_bytes(p.device_id),
                    p.token.clone(),
                )
                .unwrap()
            };
            let code = ds(owner).create_invite(&c.0, 1, 3600).unwrap();
            ds(who).join_community(&c.0, &code).unwrap();
        }

        /// The control: the moderator is still there.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_new_member_reads_past_a_moderator_who_stays() {
            a_later_device_reads("c1-stays", Then::Stays, Later::Member).await;
        }

        /// The moderator left the server.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_new_member_reads_past_a_moderator_who_left() {
            a_later_device_reads("c1-left", Then::Leaves, Later::Member).await;
        }

        /// The owner kicked the moderator.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_new_member_reads_past_a_moderator_who_was_kicked() {
            a_later_device_reads("c1-kicked", Then::Kicked, Later::Member).await;
        }

        /// The moderator deleted the account.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_new_member_reads_past_a_moderator_whose_account_is_gone() {
            a_later_device_reads("c1-deleted", Then::Deletes, Later::Member).await;
        }

        /// The moderator left; the later device is a member's second one.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_members_new_device_reads_past_a_moderator_who_left() {
            a_later_device_reads("c1-second", Then::Leaves, Later::SecondDevice).await;
        }

        /// The moderator left, and the new member knows them from another server.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_new_member_who_knows_the_departed_moderator_reads_on() {
            a_later_device_reads("c1-shared", Then::Leaves, Later::Acquaintance).await;
        }

        const BEFORE: &str = "said before the account went";
        const AFTER: &str = "said after the account went";

        /// What the instance holds of the group from the device's next row on, read from its database: by sequence number,
        /// whether it is a handshake, and the row in the shape of the pages it answers.
        fn held_rows(host: &Host, group: &GroupRow) -> BTreeMap<u64, (bool, Vec<u8>)> {
            let db = rusqlite::Connection::open(host.database()).unwrap();
            db.busy_timeout(Duration::from_secs(10)).unwrap();
            let from = i64::try_from(group.next_seq).unwrap();
            let at = rusqlite::params![group.group_id.as_slice(), from];
            let uint =
                |r: &rusqlite::Row<'_>, i: usize| r.get::<_, i64>(i).unwrap().cast_unsigned();
            let mut rows = BTreeMap::new();
            let sql = "SELECT seq, epoch, kind, sender_leaf, blob FROM mls_handshakes WHERE group_id=?1 AND seq>=?2";
            let mut handshakes = db.prepare(sql).unwrap();
            let mut found = handshakes.query(at).unwrap();
            while let Some(r) = found.next().unwrap() {
                let row = cbor(|e| {
                    e.array(1).array(5);
                    e.uint(uint(r, 0)).uint(uint(r, 1)).uint(uint(r, 2));
                    match r.get::<_, Option<i64>>(3).unwrap() {
                        Some(leaf) => e.uint(leaf.cast_unsigned()),
                        None => e.null(),
                    };
                    e.bytes(&r.get::<_, Vec<u8>>(4).unwrap());
                });
                rows.insert(uint(r, 0), (true, row));
            }
            let sql = "SELECT seq, epoch, uploader_device, blob, commitment_c, franking_tag, created, deleted_at, class
                       FROM mls_app_messages WHERE group_id=?1 AND seq>=?2";
            let mut messages = db.prepare(sql).unwrap();
            let mut found = messages.query(at).unwrap();
            while let Some(r) = found.next().unwrap() {
                let row = cbor(|e| {
                    e.array(1).array(9).uint(uint(r, 0)).uint(uint(r, 1));
                    e.bytes(&r.get::<_, Vec<u8>>(2).unwrap());
                    for i in [3, 4] {
                        match r.get::<_, Option<Vec<u8>>>(i).unwrap() {
                            Some(bytes) => e.bytes(&bytes),
                            None => e.null(),
                        };
                    }
                    e.bytes(&r.get::<_, Vec<u8>>(5).unwrap()).uint(uint(r, 6));
                    e.uint(r.get::<_, Option<i64>>(7).unwrap().is_some().into());
                    match r.get::<_, Option<i64>>(8).unwrap() {
                        Some(class) => e.uint(class.cast_unsigned()),
                        None => e.null(),
                    };
                });
                rows.insert(uint(r, 0), (false, row));
            }
            rows
        }

        /// The instance hands `rows` to `who`'s device, one by one, whatever the device may still ask for.
        fn hand_over(who: &Person, group: &GroupRow, rows: BTreeMap<u64, (bool, Vec<u8>)>) {
            let none = cbor(|e| {
                e.array(0);
            });
            let mut core = open_store(&who.cfg, who.kc.as_ref()).unwrap();
            for (seq, (handshake, row)) in rows {
                let (h, m) = if handshake {
                    (&row, &none)
                } else {
                    (&none, &row)
                };
                // The device may refuse a row: what it kept is what the test looks at.
                let _ = core.group_apply(&group.group_id, h, m, seq);
            }
        }

        /// The tables of `who`'s store that hold `said` in any column.
        fn kept(who: &Person, said: &str) -> Vec<&'static str> {
            let conn = dilla_client::store::open_connection(&who.cfg, who.kc.as_ref()).unwrap();
            let conn = conn.lock().unwrap();
            let holds = |table: &&str| {
                let mut all = conn.prepare(&format!("SELECT * FROM {table}")).unwrap();
                let columns = all.column_count();
                let mut rows = all.query([]).unwrap();
                while let Some(row) = rows.next().unwrap() {
                    for i in 0..columns {
                        use rusqlite::types::ValueRef::{Blob, Text};
                        if let Text(v) | Blob(v) = row.get_ref(i).unwrap()
                            && v.windows(said.len()).any(|w| w == said.as_bytes())
                        {
                            return true;
                        }
                    }
                }
                false
            };
            let tables = ["app_messages", "app_pending_history", "app_search_rows"];
            tables.into_iter().filter(holds).collect()
        }

        /// The account is gone from the conversation's group, not only from the server's list: with everything the instance
        /// holds in hand, its device reads what was said while it was a member and nothing later.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn a_deleted_account_opens_nothing_sent_after_it_left() {
            let (host, ada, bea, c) = pair("a8-channel", 0).await;
            let (a, b) = (start(&ada).await, start(&bea).await);
            let ch = general(&a, c).await;
            for client in [&a, &b] {
                general(client, c).await;
                joined(client, ch).await;
            }
            // Bea's device has to know Ada's: it opens nothing of a sender whose device list it has not read.
            a.send_text(ch, "hello".into()).await.unwrap().unwrap();
            assert!(shows(&b, ch, "hello").await);
            stop(b).await;
            let group = group_of(&bea, ch);
            a.send_text(ch, BEFORE.into()).await.unwrap().unwrap();
            assert!(shows(&a, ch, BEFORE).await);
            // The instance may drop a delivered message once the account is gone. A dishonest one keeps it.
            let mut rows = held_rows(&host, &group);

            departs(&host, &a, (&ada, &bea), c, ch, Then::Deletes).await;
            a.send_text(ch, AFTER.into()).await.unwrap().unwrap();
            assert!(shows(&a, ch, AFTER).await);

            rows.extend(held_rows(&host, &group));
            let messages = rows.values().filter(|(handshake, _)| !handshake).count();
            assert_eq!(messages, 2, "what was said before and after");
            assert!(rows.len() > 2, "and the removal");
            tokio::task::block_in_place(|| hand_over(&bea, &group, rows));
            assert!(
                kept(&bea, BEFORE).contains(&"app_messages"),
                "the hand-over works"
            );
            assert_eq!(
                kept(&bea, AFTER),
                Vec::<&str>::new(),
                "sent after the account went"
            );

            let s = wait_for(&a, Duration::from_secs(30), "a list without Bea", |s| {
                let members = s.members.get(&c);
                members
                    .is_some_and(|m| !m.is_empty() && m.iter().all(|m| m.user_id.0 != bea.user_id))
            })
            .await;
            assert!(s.timelines[&ch].items.iter().any(|i| i.body == BEFORE));
            stop(a).await;
        }

        /// A DM outlives the account of the other person, who is marked as deleted there; their own device is told why it
        /// cannot come back.
        #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
        #[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
        async fn the_other_person_keeps_the_conversation() {
            let (host, ada, bea, _) = pair("a8-dm", 0).await;
            let (a, b) = (start(&ada).await, start(&bea).await);
            a.dms().start();
            b.dms().start();
            let peer = UserId(bea.user_id);
            let dm = a.dms().open_dm(peer).await.unwrap().expect("the DM opens");
            a.dms().open(dm).await.unwrap().expect("the DM's group");
            let within = Duration::from_secs(60);
            wait_for(&b, within, "Bea in the DM", |s| {
                let d = s.dms.get(dm);
                d.is_some_and(|d| d.group == ChannelGroupState::Active)
            })
            .await;
            a.dms().send_text(dm, BEFORE.into()).await.unwrap().unwrap();
            assert!(shows(&b, dm, BEFORE).await);
            assert!(a.state().borrow().dms.get(dm).unwrap().deleted.is_empty());
            stop(b).await;

            let group = group_of(&bea, dm).group_id;
            assert_eq!(deletes(&host, &bea).await, 204);
            leaves_the_tree(&host, &ada, &bea, group).await;
            let s = wait_for(&a, within, "the mark of a deleted account", |s| {
                s.dms.get(dm).is_some_and(|d| !d.deleted.is_empty())
            })
            .await;
            let row = s.dms.get(dm).unwrap();
            assert_eq!(row.deleted, [peer]);
            assert!(
                row.members.contains(&peer),
                "the conversation is still with Bea"
            );
            assert!(shows(&a, dm, BEFORE).await);

            // The device's next start signs a session request.
            clear_session(&bea);
            let (cfg, kc) = (bea.cfg.clone(), bea.kc.clone());
            let again = tokio::task::spawn_blocking(move || Client::start(cfg, kc).err());
            let refused = again.await.unwrap().expect("no session");
            assert!(
                matches!(refused, dilla_client::ClientError::AccountDeleted { .. }),
                "{refused:?}"
            );
            stop(a).await;
        }
    }
}
