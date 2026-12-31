//! The menu about a person: what it offers and what each item does. A stage tile, the sidebar, the member list and Server
//! settings -> Members all ask here, so the same person has the same items everywhere. `voice::menu` draws it.
//!
//! What is offered comes from the loaded permissions and the rank; the instance decides again.

use dilla_client::features::members::{
    MemberCard, MenuAction, block_action, holds_move_in, holds_mute_over, may_move, voice_actions,
};
use dilla_client::features::notify::visible_channel_name;
use dilla_client::features::voice::MicAsk;
use dilla_client::features::voice_moderation::moderated;
use dilla_client::features::voice_prefs::values::VoiceValues;
use dilla_client::state::{AppState, Channel, ChannelId, CommunityId, DeviceId, UserId};
use gpui::{App, Window, WindowId};

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::action_menu::MenuItem;
use dilla_desktop_ui::components::toast::show_toast_in;

use crate::screens::members::{self, ModKind};
use crate::screens::messages::actions::report_when_done;
use crate::screens::voice;
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// The surface a person menu was opened from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// A stage tile (the full-screen one included).
    Stage,
    /// A person row under a voice row in the sidebar.
    Sidebar,
    /// A row of the member list.
    Members,
    /// Server settings -> Members, where nothing of a call is offered and the moderation items have their short words.
    Settings,
}

/// Whom the menu is about, and from where.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersonAt {
    pub user: UserId,
    pub from: Origin,
    /// The call they are in, and on which device.
    pub in_call: Option<(ChannelId, DeviceId)>,
    /// The menu is about what they share, not about them.
    pub screen: bool,
}

impl PersonAt {
    /// `user` in a list of `community`'s people: with the call they are in there, if the viewer may see its channel.
    pub fn listed(state: &AppState, community: CommunityId, user: UserId, from: Origin) -> Self {
        let rooms = state.channels.iter();
        let rooms = rooms.filter(|c| c.community_id == community && c.kind == 1);
        let mut there: Vec<_> = rooms
            .flat_map(|c| state.voice.participants(c.id).iter().map(move |p| (c, p)))
            .filter(|(_, p)| p.user_id == user)
            .collect();
        // This device goes before the person's others.
        there.sort_by_key(|(_, p)| !p.own);
        let seen = |c: &Channel| {
            let id = c.id.hex();
            visible_channel_name(state, Some(community), &id).is_some()
        };
        let there = there.into_iter().find(|(c, _)| seen(c));
        Self {
            user,
            from,
            in_call: there
                .filter(|_| from != Origin::Settings)
                .map(|(c, p)| (c.id, p.device_id)),
            screen: false,
        }
    }

    /// Whether the menu has their volume and Mute for me: another person who is in a call. It may be one that this device
    /// is not in, to turn somebody down before joining.
    pub fn has_volume(&self, state: &AppState) -> bool {
        state.account.user_id != Some(self.user) && self.in_call.is_some()
    }

    /// Whether this is another person in the call that this device is in.
    pub fn is_beside(&self, state: &AppState) -> bool {
        let own = state.voice.call.channel;
        self.has_volume(state) && self.in_call.map(|(c, _)| c) == own
    }

    /// Whether this is the viewer, in the call with this very device.
    pub fn is_this_device(&self, state: &AppState) -> bool {
        self.in_call.is_some_and(|(channel, device)| {
            let mut there = state.voice.participants(channel).iter();
            there.any(|p| p.own && p.device_id == device && p.user_id == self.user)
        })
    }
}

/// Their volume here (their share's, for the menu of a share), in percent.
pub fn level(values: Option<&VoiceValues>, at: &PersonAt) -> u32 {
    values.map_or(100, |v| voice::menu::volume_of(v, at.user, at.screen))
}

/// The id prefix of a Move to room, for oneself and for another person.
const MOVE: &str = "move:";
const MOD_MOVE: &str = "mod-move:";

fn item(id: &'static str, label: &str, icon: IconName) -> MenuItem {
    MenuItem::new(id, t(label)).icon(icon)
}

/// `items` under a rule.
fn block(mut items: Vec<MenuItem>) -> Vec<MenuItem> {
    if let Some(first) = items.first_mut() {
        first.sep = true;
    }
    items
}

/// The rooms of a Move to, under its heading.
fn room_items(prefix: &str, rooms: Vec<(ChannelId, String, usize)>) -> Vec<MenuItem> {
    let rows = rooms.into_iter().map(|(id, room, n)| {
        MenuItem::new(format!("{prefix}{}", id.hex()), room)
            .icon(IconName::Volume2)
            .room()
            .hint(n.to_string())
    });
    let mut rows: Vec<_> = rows.collect();
    if let Some(first) = rows.first_mut() {
        first.heading = Some(t("callStage.menu.moveTo").into());
    }
    rows
}

/// What the menu offers about `at.user`, in order; `own` is what this device's switches show. `None` once the person is
/// neither in the server nor in the call.
pub fn items(
    ctx: &SlotCx,
    community: CommunityId,
    at: &PersonAt,
    own: MicAsk,
) -> Option<Vec<MenuItem>> {
    let state = &ctx.state;
    let you = state.account.user_id == Some(at.user);
    let card = members::card_of(state, community, at.user);
    if card.is_none() && at.in_call.is_none() {
        return None;
    }
    let room = at.in_call.and_then(|(channel, _)| state.channel(channel));
    let profile = card
        .is_some()
        .then(|| item("profile", "members.menu.profile", IconName::User));
    if at.is_this_device(state) {
        return Some(own_items(state, room, profile, own));
    }
    // Someone who is no member (they left the server, or it is a DM's call) can still be written to.
    let can = |a| {
        card.as_ref()
            .map_or(a == MenuAction::Message && !you, |c| c.actions.contains(&a))
    };
    let mut out = Vec::new();
    if !at.screen {
        out.extend(profile);
        if can(MenuAction::Message) {
            out.push(item(
                "message",
                "members.menu.message",
                IconName::MessageSquare,
            ));
        }
    }
    if at.is_beside(state)
        && !at.screen
        && voice::chat::takes_text(state, ctx.clock.instance_now(ctx.client.as_deref()))
    {
        out.push(item("mention", "members.menu.mention", IconName::AtSign));
    }
    if at.has_volume(state) {
        let values = ctx.client.as_ref().map(|c| c.voice_prefs().values());
        let muted = level(values.as_ref(), at) == 0;
        out.push(item("mute-for-me", "callStage.menu.muteForMe", IconName::VolumeX).check(muted));
    }
    out.push(item("copy", "members.menu.copy", IconName::Copy));
    if at.screen {
        return Some(out);
    }
    if can(MenuAction::Roles) {
        out.push(item("roles", "members.menu.roles", IconName::Shield));
    }
    out.extend(match block_action(state, at.user) {
        Some(MenuAction::Unblock) => Some(item("unblock", "block.unblock", IconName::Eye)),
        Some(_) => Some(item("block", "block.block", IconName::Ban)),
        None => None,
    });
    if let Some(card) = &card {
        out.extend(block(
            room.map_or_else(Vec::new, |c| call_items(state, c, card)),
        ));
        out.extend(block(server_items(card, at.from == Origin::Settings)));
    }
    Some(out)
}

/// The viewer's own, in the call in `room` with this device.
fn own_items(
    state: &AppState,
    room: Option<&Channel>,
    profile: Option<MenuItem>,
    own: MicAsk,
) -> Vec<MenuItem> {
    let (mute_keys, deafen_keys) = voice::keycaps();
    // Named by what the press does: a deafened microphone is muted, and its press unmutes.
    let mute = if own.muted {
        item("mute", "callStage.bar.unmute", IconName::Mic)
    } else {
        item("mute", "callStage.bar.mute", IconName::MicOff)
    };
    let deafen = if own.deafened {
        item("deafen", "callStage.bar.undeafen", IconName::Headphones)
    } else {
        item("deafen", "callStage.bar.deafen", IconName::HeadphoneOff)
    };
    let mut out = vec![mute.hint(mute_keys), deafen.hint(deafen_keys)];
    out.extend(profile);
    let rooms = room.map_or_else(Vec::new, |c| voice::menu::rooms(state, c));
    let mut last = room_items(MOVE, rooms);
    last.push(item("leave", "callStage.menu.leave", IconName::PhoneOff).danger());
    out.extend(block(last));
    out
}

/// What a moderator may do to `card`'s person in `room`'s call: Server mute or its undo and Server deafen or its undo
/// (`mute_members` and rank), then Move to each of the other voice channels and Disconnect (`move_members` and rank). Each
/// permission is read as the instance decides it ([`holds_mute_over`], [`holds_move_in`]), so a room that denies the
/// viewer is not offered. A managed Bot is not moved (R21: 409 `E_BOT_NOT_MOVABLE`).
fn call_items(state: &AppState, room: &Channel, card: &MemberCard) -> Vec<MenuItem> {
    let (community, user) = (room.community_id, card.user_id);
    let Some(me) = state.account.user_id else {
        return Vec::new();
    };
    let owner = state.communities.iter().find(|c| c.id == community);
    let member = state.members.get(&community).into_iter().flatten();
    let member = member.into_iter().find(|m| m.user_id == user);
    let (Some(owner), Some(member)) = (owner.map(|c| c.owner), member) else {
        return Vec::new();
    };
    let access = state.roles.access.get(&community);
    let roles = state.roles.roles_of(community);
    let bits = moderated(state, community, user);
    let mute = holds_mute_over(state, community, user);
    let actions = voice_actions(member, access, me, owner, roles, bits, mute);
    let mut out: Vec<_> = actions
        .into_iter()
        .filter_map(|a| {
            Some(match a {
                MenuAction::ServerMute => item("server-mute", "voiceMod.mute", IconName::MicOff),
                MenuAction::ServerUnmute => item("server-unmute", "voiceMod.unmute", IconName::Mic),
                MenuAction::ServerDeafen => {
                    item("server-deafen", "voiceMod.deafen", IconName::HeadphoneOff)
                }
                MenuAction::ServerUndeafen => {
                    item("server-undeafen", "voiceMod.undeafen", IconName::Headphones)
                }
                _ => return None,
            })
        })
        .collect();
    let moves = holds_move_in(state, room.id);
    if may_move(member, access, me, owner, roles, moves) {
        if !card.is_bot {
            let mut rooms = voice::menu::rooms_where(state, room, true);
            rooms.retain(|(to, ..)| holds_move_in(state, *to));
            out.extend(room_items(MOD_MOVE, rooms));
        }
        out.push(item("disconnect", "voiceMod.disconnect", IconName::PhoneOff).danger());
    }
    out
}

/// Warn, time out, kick and ban, as far as the viewer may; `short` without the person's name.
fn server_items(card: &MemberCard, short: bool) -> Vec<MenuItem> {
    let named = |key, short_key| {
        if short {
            t(short_key).to_owned()
        } else {
            tf(key, &[("name", &card.name)])
        }
    };
    let actions = card.actions.iter();
    let all = actions.filter_map(|a| {
        let (id, label, icon) = match a {
            MenuAction::Warn => (
                "warn",
                named("mod.warn.menu", "settingsRedesign.members.menu.warn"),
                IconName::TriangleAlert,
            ),
            MenuAction::Timeout => (
                "timeout",
                t("mod.timeout.menu").to_owned(),
                IconName::AlarmClock,
            ),
            MenuAction::Kick => (
                "kick",
                named(
                    "members.menu.kickName",
                    "settingsRedesign.members.menu.kick",
                ),
                IconName::LogOut,
            ),
            MenuAction::Ban => (
                "ban",
                named("members.menu.banName", "settingsRedesign.members.menu.ban"),
                IconName::Lock,
            ),
            _ => return None,
        };
        Some(MenuItem::new(id, label).icon(icon).danger())
    });
    all.collect()
}

/// What stands behind an "@" for `user`: the username, or the name they go by where that is not known.
fn handle_of(state: &AppState, community: CommunityId, user: UserId) -> String {
    let card = members::card_of(state, community, user);
    let name = card.map(|c| c.username).filter(|u| !u.is_empty());
    name.unwrap_or_else(|| voice::name_of(state, None, user))
}

/// Does what the item or the card's button `id` says to `at.user`, and closes the menu and the card it was in (Mute for
/// me leaves the menu open). Profile is the menu's own (`voice::menu::popup`): it opens where the menu was.
pub fn choose(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    at: &PersonAt,
    id: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let (state, user) = (&ctx.state, at.user);
    if id == "mute-for-me" {
        voice::menu::toggle_mute_for_me(w, user, at.screen, cx);
        return;
    }
    voice::menu::close(w, cx);
    members::close_menu(w, cx);
    members::close_card(w, window, cx);
    cx.refresh_windows();
    let client = ctx.client.as_ref();
    match id {
        "mute" => voice::toggle_mute_in(w, cx),
        "deafen" => voice::toggle_deafen_in(w, cx),
        "leave" => voice::leave(w, cx),
        "message" => members::message(state, ctx.client.clone(), user, window, cx),
        "compare" => members::compare(w, state, ctx.client.clone(), user, window, cx),
        "mention" => voice::chat::mention(w, &handle_of(state, community, user), window, cx),
        "copy" => {
            let name = handle_of(state, community, user);
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(format!("@{name}")));
            show_toast_in(Some(w), tf("members.menu.copied", &[("name", &name)]), cx);
        }
        "block" | "unblock" => {
            members::set_blocked(client.map(|c| &**c), state, user, id == "block", window, cx);
        }
        "server-mute" | "server-unmute" | "server-deafen" | "server-undeafen" => {
            let client = client.map(|c| &**c);
            members::set_server_moderation(w, client, state, community, user, id, cx);
        }
        "roles" => members::open_assign(w, ctx, community, user, cx),
        "warn" => members::ask(w, ctx, ModKind::Warn, community, user, cx),
        "timeout" => members::ask(w, ctx, ModKind::Timeout, community, user, cx),
        "kick" => members::ask(w, ctx, ModKind::Kick, community, user, cx),
        "ban" => members::ask(w, ctx, ModKind::Ban, community, user, cx),
        "disconnect" => {
            if let (Some(client), Some((from, _))) = (client, at.in_call) {
                let done = client.voice_moderation().disconnect(from, user);
                report_when_done(w, done, cx);
            }
        }
        _ => {
            let room = |hex: &str| state.channels.iter().find(|c| c.id.hex() == hex);
            if let Some(to) = id.strip_prefix(MOVE).and_then(room) {
                voice::menu::move_to(w, to.id, &to.name, cx);
            } else if let Some(to) = id.strip_prefix(MOD_MOVE).and_then(room)
                && let (Some(client), Some((from, _))) = (client, at.in_call)
            {
                let done = client.voice_moderation().move_member(from, user, to.id);
                report_when_done(w, done, cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use dilla_client::features::roles::perm;
    use dilla_client::features::voice_prefs::values::VoiceValues;
    use dilla_client::state::members::Member;
    use dilla_client::state::roles::{CommunityAccess, OverwriteSummary, RoleSummary};
    use dilla_client::state::voice::{OwnCall, VoiceParticipant, flags, moderation};
    use dilla_client::state::{Channel, ChannelGroupState, Community};

    const C: CommunityId = CommunityId([7; 16]);
    const LOUNGE: ChannelId = ChannelId([8; 16]);
    const UPSTAIRS: ChannelId = ChannelId([9; 16]);
    const ME: UserId = UserId([1; 16]);
    const BJORN: UserId = UserId([2; 16]);
    const KAI: UserId = UserId([3; 16]);
    const MODS: [u8; 16] = [0xcd; 16];
    const EVERYONE: [u8; 16] = [0xab; 16];

    fn device(user: UserId) -> DeviceId {
        DeviceId([user.0[0] + 100; 16])
    }

    /// Ada (the viewer) and Björn are in the Lounge's call, Kai is in none; Upstairs is empty. The viewer's role gives
    /// `bits`.
    fn world(bits: u32) -> AppState {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: C,
            name: "Midgard".into(),
            owner: UserId([99; 16]),
            policy_version: 0,
        });
        s.channels = [(LOUNGE, "Lounge"), (UPSTAIRS, "Upstairs")]
            .map(|(id, name)| Channel {
                id,
                community_id: C,
                kind: 1,
                mode: 0,
                name: name.into(),
                topic: String::new(),
                parent_id: None,
                position: 0,
                slowmode: 0,
                text_group_id: None,
                group: ChannelGroupState::Unsupported,
                private: false,
            })
            .to_vec();
        s.account.user_id = Some(ME);
        s.account.device_id = Some(device(ME));
        let person = |user: UserId, name: &str, roles: Vec<[u8; 16]>| Member {
            user_id: user,
            username: name.to_lowercase(),
            display: name.into(),
            kind: 0,
            role_ids: roles,
            status_msg: String::new(),
            bio: String::new(),
        };
        s.members.insert(
            C,
            vec![
                person(ME, "Ada", vec![MODS]),
                person(BJORN, "Björn", Vec::new()),
                person(KAI, "Kai", Vec::new()),
            ],
        );
        let role = |id, name: &str, position, allow| RoleSummary {
            id,
            name: name.into(),
            color: 0,
            position,
            hoist: false,
            mentionable: false,
            allow,
            deny: 0,
            members: 0,
        };
        let view = perm::VIEW_CHANNEL | perm::CONNECT | perm::SPEAK;
        let roles = vec![
            role(EVERYONE, "@everyone", 0, view),
            role(MODS, "mods", 5, bits),
        ];
        s.roles.roles.insert(C, roles);
        s.roles.overwrites.entry(C).or_default();
        let has = |bit: u32| bits & bit != 0;
        s.roles.access.insert(
            C,
            CommunityAccess {
                top: 5,
                loaded: true,
                manage_roles: has(perm::MANAGE_ROLES),
                moderate_members: has(perm::MODERATE_MEMBERS),
                kick_members: has(perm::KICK_MEMBERS),
                ban_members: has(perm::BAN_MEMBERS),
                mute_members: has(perm::MUTE_MEMBERS),
                move_members: has(perm::MOVE_MEMBERS),
                everyone_id: Some(EVERYONE),
                ..CommunityAccess::default()
            },
        );
        let there = |user: UserId| VoiceParticipant {
            user_id: user,
            device_id: device(user),
            flags: flags::IN_CALL,
            own: user == ME,
        };
        s.voice
            .place(LOUNGE, Some(LOUNGE.0), vec![there(ME), there(BJORN)]);
        s.voice.call = OwnCall {
            phase: dilla_client::calls::CallPhase::In,
            channel: Some(LOUNGE),
            community: Some(C),
            call_id: Some(LOUNGE.0),
            ..OwnCall::default()
        };
        s
    }

    const MODERATOR: u32 =
        perm::MUTE_MEMBERS | perm::MOVE_MEMBERS | perm::MODERATE_MEMBERS | perm::KICK_MEMBERS;
    const ALL: u32 = MODERATOR | perm::BAN_MEMBERS | perm::MANAGE_ROLES;

    fn ctx(s: AppState) -> SlotCx {
        SlotCx {
            state: Arc::new(s),
            community: Some(C),
            ..SlotCx::default()
        }
    }

    /// The menu's words in order; a rule is "—" and a heading stands before its first item.
    fn said(s: &AppState, at: &PersonAt) -> Option<Vec<String>> {
        let items = items(&ctx(s.clone()), C, at, MicAsk::default())?;
        let mut out = Vec::new();
        for i in items {
            out.extend(i.sep.then(|| "—".to_owned()));
            out.extend(i.heading.map(|h| h.to_uppercase()));
            out.push(i.label.to_string());
        }
        Some(out)
    }

    fn row(s: &AppState, user: UserId) -> PersonAt {
        PersonAt::listed(s, C, user, Origin::Members)
    }

    fn tile(user: UserId, from: Origin) -> PersonAt {
        PersonAt {
            user,
            from,
            in_call: Some((LOUNGE, device(user))),
            screen: false,
        }
    }

    #[test]
    fn the_menu_by_who_asks() {
        let member = [
            "Profile",
            "Message",
            "Mention",
            "Mute for me",
            "Copy username",
            "Block",
        ];
        let s = world(0);
        assert_eq!(said(&s, &row(&s, BJORN)).unwrap(), member);

        let s = world(MODERATOR);
        let voice = [
            "—",
            "Server mute",
            "Server deafen",
            "MOVE TO",
            "Upstairs",
            "Disconnect",
        ];
        let moderation = ["—", "Warn member", "Text timeout", "Kick Björn"];
        let moderator = [&member[..], &voice, &moderation].concat();
        assert_eq!(said(&s, &row(&s, BJORN)).unwrap(), moderator);

        let s = world(ALL);
        let owner = [
            &member[..5],
            &["Edit roles", "Block"],
            &voice,
            &moderation,
            &["Ban Björn"],
        ]
        .concat();
        assert_eq!(said(&s, &row(&s, BJORN)).unwrap(), owner);

        let nobody = ["Profile", "Message", "Copy username", "Block"];
        let s = world(0);
        assert_eq!(said(&s, &row(&s, KAI)).unwrap(), nobody);
        let s = world(MODERATOR);
        let warned = ["—", "Warn member", "Text timeout", "Kick Kai"];
        assert_eq!(
            said(&s, &row(&s, KAI)).unwrap(),
            [&nobody[..], &warned].concat()
        );
    }

    /// Yourself in the call; in the call on another device only; and in none.
    #[test]
    fn your_own_menu() {
        let s = world(ALL);
        let own = [
            "Mute",
            "Deafen",
            "Profile",
            "—",
            "MOVE TO",
            "Upstairs",
            "Leave voice",
        ];
        for at in [
            row(&s, ME),
            tile(ME, Origin::Stage),
            tile(ME, Origin::Sidebar),
        ] {
            assert_eq!(said(&s, &at).unwrap(), own, "{:?}", at.from);
        }
        let mut s = world(0);
        let elsewhere = VoiceParticipant {
            user_id: ME,
            device_id: DeviceId([50; 16]),
            flags: flags::IN_CALL,
            own: false,
        };
        let mut two = s.voice.participants(LOUNGE).to_vec();
        two.insert(0, elsewhere.clone());
        s.voice.place(LOUNGE, Some(LOUNGE.0), two);
        assert_eq!(
            said(&s, &row(&s, ME)).unwrap(),
            own,
            "this device goes before another"
        );
        s.voice.place(LOUNGE, Some(LOUNGE.0), vec![elsewhere]);
        s.voice.call = OwnCall::default();
        let alone = ["Profile", "Copy username"];
        assert_eq!(said(&s, &row(&s, ME)).unwrap(), alone);
        s.voice.place(LOUNGE, Some(LOUNGE.0), Vec::new());
        assert_eq!(said(&s, &row(&s, ME)).unwrap(), alone);
    }

    #[test]
    fn the_same_person_has_the_same_items_from_every_place() {
        for bits in [0, MODERATOR, ALL] {
            let s = world(bits);
            for user in [ME, BJORN] {
                let list = items(&ctx(s.clone()), C, &row(&s, user), MicAsk::default());
                assert!(list.as_ref().is_some_and(|l| l.len() > 3));
                for from in [Origin::Stage, Origin::Sidebar] {
                    let there = items(&ctx(s.clone()), C, &tile(user, from), MicAsk::default());
                    assert_eq!(there, list, "{from:?}");
                }
            }
        }
    }

    /// Mute for me and the volume are for whoever is in a call: this device's, another, or while it is in none. Not for
    /// somebody in no call, nor for the viewer.
    #[test]
    fn the_volume_is_for_whoever_is_in_a_call() {
        let offered = |s: &AppState, user| {
            let at = row(s, user);
            let words = said(s, &at).unwrap();
            let mute = words.contains(&"Mute for me".to_owned());
            assert_eq!(
                mute,
                at.has_volume(s),
                "the slider and the item go together"
            );
            mute
        };
        let mut s = world(0);
        assert!(offered(&s, BJORN), "in this device's call");
        s.voice.call.channel = Some(UPSTAIRS);
        assert!(offered(&s, BJORN), "in another call");
        s.voice.call = OwnCall::default();
        assert!(offered(&s, BJORN), "while this device is in none");
        s.voice.place(LOUNGE, Some(LOUNGE.0), Vec::new());
        assert!(!offered(&s, BJORN), "in no call");
        let s = world(0);
        let me = row(&s, s.account.user_id.unwrap());
        assert!(me.in_call.is_some() && !me.has_volume(&s));
    }

    /// A moderator's items are for any call they see, as the volume is.
    #[test]
    fn someone_in_another_call() {
        let mut s = world(MODERATOR);
        s.voice.place(LOUNGE, Some(LOUNGE.0), Vec::new());
        s.voice.call = OwnCall::default();
        let kai = VoiceParticipant {
            user_id: KAI,
            device_id: device(KAI),
            flags: flags::IN_CALL,
            own: false,
        };
        s.voice.place(UPSTAIRS, Some(UPSTAIRS.0), vec![kai]);
        let words = said(&s, &row(&s, KAI)).unwrap();
        assert!(words.contains(&"Mute for me".to_owned()), "{words:?}");
        assert!(words.contains(&"Server mute".to_owned()));
        assert!(words.contains(&"Lounge".to_owned()), "a room to move to");
        assert!(!words.contains(&"Upstairs".to_owned()));
        // A channel the viewer may not see is not told of.
        let hidden = OverwriteSummary {
            kind: 0,
            target_id: EVERYONE,
            allow: 0,
            deny: perm::VIEW_CHANNEL,
        };
        let overwrites = s.roles.overwrites.entry(C).or_default();
        overwrites.insert(UPSTAIRS, vec![hidden]);
        assert_eq!(row(&s, KAI).in_call, None);
    }

    /// Mention writes into the chat of the call this device is in: it is left out for whoever is not in that call, and
    /// while nothing can be typed there.
    #[test]
    fn mention_needs_the_own_call() {
        let offered = |s: &AppState, at: &PersonAt| {
            let words = said(s, at).unwrap();
            words.contains(&"Mention".to_owned())
        };
        let s = world(0);
        for from in [Origin::Stage, Origin::Sidebar] {
            assert!(offered(&s, &tile(BJORN, from)), "{from:?}");
        }
        assert!(offered(&s, &row(&s, BJORN)));
        assert!(!offered(&s, &row(&s, KAI)), "in no call");
        assert!(!offered(&s, &row(&s, ME)));
        let mut paused = s.clone();
        paused.voice.call.error = Some("E_HELD".into());
        assert!(!offered(&paused, &row(&paused, BJORN)), "paused");
        let mut out = s.clone();
        out.people.timeouts.insert(C, [(ME, u64::MAX)].into());
        assert!(!offered(&out, &row(&out, BJORN)), "in a timeout");
        let mut outside = s.clone();
        outside.voice.call = OwnCall::default();
        assert!(!offered(&outside, &row(&outside, BJORN)), "not joined");
        let mut dm = s;
        dm.voice.call.community = None;
        assert!(
            !offered(&dm, &tile(BJORN, Origin::Stage)),
            "a DM's call has no chat"
        );
    }

    /// The share of someone else, and Server settings' list: nothing about the person's call there.
    #[test]
    fn a_share_and_the_settings_have_their_own() {
        let s = world(ALL);
        let share = PersonAt {
            screen: true,
            ..tile(BJORN, Origin::Stage)
        };
        assert_eq!(said(&s, &share).unwrap(), ["Mute for me", "Copy username"]);
        let at = PersonAt::listed(&s, C, BJORN, Origin::Settings);
        assert_eq!(
            said(&s, &at).unwrap(),
            [
                "Profile",
                "Message",
                "Copy username",
                "Edit roles",
                "Block",
                "—",
                "Warn",
                "Text timeout",
                "Kick",
                "Ban"
            ]
        );
    }

    /// Someone who left the server: gone from the list, but still a person in the call. There is no card to open.
    #[test]
    fn who_is_no_member() {
        let mut s = world(ALL);
        let at = row(&s, KAI);
        s.members.get_mut(&C).unwrap().retain(|m| m.user_id == ME);
        assert_eq!(said(&s, &at), None);
        assert_eq!(
            said(&s, &tile(BJORN, Origin::Stage)).unwrap(),
            [
                "Message",
                "Mention",
                "Mute for me",
                "Copy username",
                "Block"
            ]
        );
    }

    /// Each moderation item needs its permission and the rank, wherever the menu is opened; the instance decides again.
    #[test]
    fn items_follow_permission_and_rank() {
        let ow = |allow, deny| {
            vec![OverwriteSummary {
                kind: 0,
                target_id: MODS,
                allow,
                deny,
            }]
        };
        let gated = |s: &AppState| -> Vec<String> {
            let lists: Vec<Vec<String>> = [
                row(s, BJORN),
                tile(BJORN, Origin::Stage),
                tile(BJORN, Origin::Sidebar),
            ]
            .iter()
            .map(|at| {
                let list = items(&ctx(s.clone()), C, at, MicAsk::default()).unwrap();
                let ids = list.iter().map(|i| i.id.to_string());
                ids.skip_while(|id| id != "block").skip(1).collect()
            })
            .collect();
            assert!(lists.windows(2).all(|w| w[0] == w[1]), "{lists:?}");
            lists[0].clone()
        };
        let up = format!("mod-move:{}", UPSTAIRS.hex());
        let (mute, mv) = (perm::MUTE_MEMBERS, perm::MOVE_MEMBERS);
        assert!(gated(&world(0)).is_empty());
        assert_eq!(gated(&world(mute)), ["server-mute", "server-deafen"]);
        assert_eq!(gated(&world(mv)), [up.as_str(), "disconnect"]);
        assert_eq!(gated(&world(perm::MODERATE_MEMBERS)), ["warn", "timeout"]);
        assert_eq!(gated(&world(perm::KICK_MEMBERS)), ["kick"]);
        assert_eq!(gated(&world(perm::BAN_MEMBERS)), ["ban"]);
        // The Bot is not moved; the rest of the call's items stay.
        let mut s = world(mute | mv);
        s.members.get_mut(&C).unwrap()[1].kind = 1;
        assert_eq!(gated(&s), ["server-mute", "server-deafen", "disconnect"]);
        // A mute that holds is offered as its undo.
        let mut s = world(mute);
        s.voice
            .moderation
            .insert(C, [(BJORN, moderation::MUTED)].into());
        assert_eq!(gated(&s), ["server-unmute", "server-deafen"]);
        // As high as the viewer: nothing.
        let mut s = world(ALL);
        s.members.get_mut(&C).unwrap()[1].role_ids = vec![MODS];
        assert!(gated(&s).is_empty());
        // Each channel decides: the Lounge takes the mute away, Upstairs lets nobody be moved into it.
        let mut s = world(mute | mv);
        let overwrites = s.roles.overwrites.entry(C).or_default();
        overwrites.insert(LOUNGE, ow(0, mute));
        overwrites.insert(UPSTAIRS, ow(0, mv));
        assert_eq!(gated(&s), ["disconnect"]);
        // A channel's allow gives the move out of it, and never a server mute.
        let mut s = world(0);
        let overwrites = s.roles.overwrites.entry(C).or_default();
        overwrites.insert(LOUNGE, ow(mute | mv, 0));
        assert_eq!(gated(&s), ["disconnect"]);
    }

    /// Mute for me is ticked while their volume is nothing.
    #[test]
    fn mute_for_me_is_ticked_at_no_volume() {
        let mut v = VoiceValues::default();
        assert!(!muted_for_me(Some(&v), &tile(BJORN, Origin::Stage)));
        v.volumes.insert(BJORN.hex(), 0);
        assert!(muted_for_me(Some(&v), &tile(BJORN, Origin::Stage)));
        let share = PersonAt {
            screen: true,
            ..tile(BJORN, Origin::Stage)
        };
        assert!(!muted_for_me(Some(&v), &share), "their share has its own");
    }

    fn muted_for_me(values: Option<&VoiceValues>, at: &PersonAt) -> bool {
        level(values, at) == 0
    }
}
