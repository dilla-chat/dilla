//! Home (`/dm`, `/dm/<id>`): the sidebar's DM list in place of a server's channels (Shell.tsx `onDms`): the plain
//! "Direct messages" title, the "Message someone" button, the online and conversation counts and one person row per DM
//! with its unread dot and mention count. A DM's conversation is Task 9's log and composer on the DM's channel id, with
//! this area's [`super::conversation::banners`] over it.

use dilla_client::Client;
use dilla_client::features::avatars::FetchPriority;
use dilla_client::features::dms::home_counts;
use dilla_client::features::trust::known_name;
use dilla_client::state::dms::DM_KIND_GROUP;
use dilla_client::state::dms::{DmSummary, listed_dms};
use dilla_client::state::members::{Member, Presence};
use dilla_client::state::unread::BadgeState;
use dilla_client::state::{AppState, ChannelId, Community, CommunityId, UserId};
use gpui::{AnyElement, App, IntoElement, Window};

use std::rc::Rc;

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::components::dms::{DmItem, DmList};
use dilla_desktop_ui::components::empty_state::EmptyState;
use gpui::Pixels;

use crate::screens::channel_list::css as head;
use dilla_desktop_ui::components::row::Person;
use dilla_desktop_ui::components::settings::row::{GroupPosition, SettingsRow};
use dilla_desktop_ui::components::toggle::{Fit, Toggle};
use gpui::{ParentElement, Styled, div};

use super::names::{dm_title, is_gone, peer_name};
use crate::slots::SlotCx;
use crate::strings::{t, tf};
use dilla_desktop_ui::components::avatar::initials_of;

use super::{Nav, navigate, picker};

/// The Home tile's counts (`home.tileLabel`): every DM's unread and mentions.
pub fn tile_counts(state: &AppState) -> BadgeState {
    home_counts(state)
}

/// Shell.tsx `allMembers.find`: `user`'s member row from any server, the servers in the list's order.
pub fn member_anywhere(state: &AppState, user: UserId) -> Option<&Member> {
    state
        .communities
        .iter()
        .filter_map(|c| state.members.get(&c.id))
        .flatten()
        .find(|m| m.user_id == user)
}

/// Shell.tsx `presenceOf`: the first presence other than offline across the servers in the list's order, else offline.
/// `None` while no server's says anything of `user`: not known.
pub fn presence_anywhere(state: &AppState, user: UserId) -> Option<Presence> {
    let of = |c: &Community| {
        let members = state.members.get(&c.id)?;
        members.iter().find(|m| m.user_id == user)?;
        dilla_client::features::members::shown_presence(state, c.id, user)
    };
    let known = || state.communities.iter().filter_map(of);
    known().find(|p| *p != Presence::Offline).or(known().next())
}

/// The other person of each two-person DM in the list: whose presence Home shows.
pub fn peers(state: &AppState) -> impl Iterator<Item = UserId> {
    let own = state.account.user_id;
    listed_dms(state)
        .filter(|d| d.kind != DM_KIND_GROUP)
        .filter_map(move |d| d.members.iter().copied().find(|id| Some(*id) != own))
}

/// `presence.<status>`'s key.
fn presence_key(p: Presence) -> &'static str {
    match p {
        Presence::Online => "presence.online",
        Presence::Idle => "presence.idle",
        Presence::Dnd => "presence.dnd",
        Presence::Offline => "presence.offline",
    }
}

/// Shell.tsx `dmTopic` (Ruling Z): "@handle · status" for a two-person DM (the status message when the person has one,
/// else their presence), "group DM · Ada, Björn and you" for a group; `None` when the other person is not known.
pub fn dm_topic(state: &AppState, dm: &DmSummary) -> Option<String> {
    let own = state.account.user_id;
    let others = || dm.members.iter().filter(|id| Some(**id) != own);
    if dm.members.len() > 2 {
        // Somebody of whom nothing is known is left out, as before.
        let mut names: Vec<String> = others()
            .filter(|id| state.dms.is_deleted(**id) || known_name(state, **id).is_some())
            .map(|id| peer_name(state, *id))
            .collect();
        names.push(t("shell.dm.you").to_owned());
        return Some(tf(
            "shell.dm.topicGroup",
            &[("names", &crate::format::list_and(&names))],
        ));
    }
    let other = others().find_map(|id| member_anywhere(state, *id))?;
    let status = if other.status_msg.is_empty() {
        let Some(presence) = presence_anywhere(state, other.user_id) else {
            return Some(format!("@{}", other.username));
        };
        t(presence_key(presence)).to_owned()
    } else {
        other.status_msg.clone()
    };
    Some(tf(
        "shell.dm.topic",
        &[
            ("handle", other.username.as_str()),
            ("status", status.as_str()),
        ],
    ))
}

/// Shell.tsx `dmOnline`: the two-person DMs whose other person is online.
///
/// `None` while the number would not be true: the conversations are not read, a server's members are not read, or the
/// presence of somebody whom a server lists is not known. Of somebody who is in no common server nothing is ever told:
/// they are not counted, and with only such people there is no number.
pub fn online_count(state: &AppState) -> Option<usize> {
    state.dms.list.as_ref()?;
    let listed = |c: &Community| state.members.get(&c.id);
    if !state.communities.iter().all(|c| listed(c).is_some()) {
        return None;
    }
    let own = state.account.user_id;
    let (mut online, mut known, mut others) = (0, 0, 0);
    let pairs = listed_dms(state).filter(|d| d.members.len() == 2);
    for user in pairs.filter_map(|d| d.members.iter().find(|id| Some(**id) != own)) {
        others += 1;
        let mut lists = state.communities.iter().filter_map(listed);
        match presence_anywhere(state, *user) {
            Some(presence) => {
                known += 1;
                online += usize::from(presence == Presence::Online);
            }
            None if lists.any(|l| l.iter().any(|m| m.user_id == *user)) => return None,
            None => {}
        }
    }
    (known > 0 || others == 0).then_some(online)
}

/// The DMs as the list draws them, in the instance's order. Shell.tsx `dmPerson`: a person's row is their avatar with
/// the online dot over their status message (or "@handle"); a group's the neutral avatar over its members; a person
/// this account shares no server with has neither a dot nor a sub line.
pub fn items(
    state: &AppState,
    selected: Option<ChannelId>,
    picture_of: &mut dyn FnMut(UserId) -> Option<dilla_desktop_ui::components::AvatarPicture>,
) -> Vec<DmItem> {
    let own = state.account.user_id;
    listed_dms(state)
        .map(|dm| {
            let badge = state.unread.get(&dm.id).copied().unwrap_or_default();
            let group = dm.kind == DM_KIND_GROUP;
            let other = dm
                .members
                .iter()
                .find(|id| Some(**id) != own)
                .and_then(|id| member_anywhere(state, *id));
            let gone = |id: &&UserId| is_gone(state, None, **id);
            let others = || dm.members.iter().filter(|id| Some(**id) != own);
            let all_gone = others().next().is_some() && others().all(|id| gone(&id));
            // The letters of a group stand for its people, not for the app's words about one who is gone.
            let initials = (group && !all_gone && others().any(|id| gone(&id))).then(|| {
                let here = others().filter(|id| !gone(id));
                let names: Vec<String> = here.map(|id| peer_name(state, *id)).collect();
                initials_of(&group_name(&names)).into()
            });
            let (sub, presence) = match other {
                Some(m) if !group => (
                    Some(if m.status_msg.is_empty() {
                        format!("@{}", m.username)
                    } else {
                        m.status_msg.clone()
                    }),
                    presence_anywhere(state, m.user_id).map(ui_presence),
                ),
                _ => (None, None),
            };
            DmItem {
                name: if group {
                    group_name(&other_names(state, dm)).into()
                } else {
                    dm_title(state, dm).into()
                },
                person: Person {
                    sub: if group {
                        Some(group_sub(state, dm).into())
                    } else {
                        sub.map(Into::into)
                    },
                    presence,
                    group,
                    initials,
                    // A group's avatar is the neutral disc; a person's is their picture.
                    picture: dm.peer(own).filter(|_| !group).and_then(&mut *picture_of),
                    gone: all_gone,
                },
                active: selected == Some(dm.id),
                unread: badge.unread,
                mentions: badge.mentions,
            }
        })
        .collect()
}

/// Shell.tsx `dmPerson`: a group's sub line names every other member ([`peer_name`]) and then "you", in the DM's member
/// order.
fn group_sub(state: &AppState, dm: &DmSummary) -> String {
    let mut names = other_names(state, dm);
    names.push(t("shell.dm.you").to_owned());
    names.join(", ")
}

/// The names of a DM's members but this account, in the DM's member order ([`peer_name`]).
fn other_names(state: &AppState, dm: &DmSummary) -> Vec<String> {
    let own = state.account.user_id;
    dm.members
        .iter()
        .filter(|id| Some(**id) != own)
        .map(|id| peer_name(state, *id))
        .collect()
}

/// A group DM's name in the list: up to three of the other members' names, then the rest counted ("Ada, Bo, Cy +2").
/// Membership is fixed at creation, so the name never moves once the members are known.
pub fn group_name(names: &[String]) -> String {
    const SHOWN: usize = 3;
    let head = names[..names.len().min(SHOWN)].join(", ");
    match names.len().saturating_sub(SHOWN) {
        0 => head,
        rest => tf(
            "shell.dms.groupMore",
            &[("names", &head), ("n", &rest.to_string())],
        ),
    }
}

fn ui_presence(p: Presence) -> dilla_desktop_ui::components::avatar::Presence {
    use dilla_desktop_ui::components::avatar::Presence as P;
    match p {
        Presence::Online => P::Online,
        Presence::Idle => P::Idle,
        Presence::Dnd => P::Dnd,
        Presence::Offline => P::Offline,
    }
}

/// Shell.tsx `DM_DEFAULTS`: the device-wide default (it governs direct messages), in the DM list head's menu.
pub const DM_DEFAULTS: [(&str, &str); 3] = [
    ("dms-mentions", "signalSettings.menu.dmsMentions"),
    ("everything", "signalSettings.menu.everything"),
    ("nothing", "signalSettings.menu.notifyNothing"),
];

/// The DM list head's menu (Shell.tsx `dmsMenu`): open or not, the stored default (`None`: direct messages and
/// mentions), and what opening it and a pick do.
pub struct DmsMenu {
    pub open: bool,
    pub current: Option<String>,
    pub on_open: OnMenuOpen,
    pub on_pick: OnMenuPick,
    /// A DM row's context menu asked for (Shell.tsx's DM `rowMenu`: its call and pins), at the pointer.
    pub on_row_menu: OnRowMenu,
}

/// The DM list head's menu opened or closed.
pub type OnMenuOpen = Rc<dyn Fn(bool, &mut Window, &mut App)>;
/// The DM list head's menu picked a default (its `DM_DEFAULTS` value).
pub type OnMenuPick = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// A DM row's context menu was asked for, at the pointer.
pub type OnRowMenu = Rc<dyn Fn(ChannelId, gpui::Point<Pixels>, &mut Window, &mut App)>;

/// The menu's items, the stored default checked.
pub fn dms_menu_items(current: Option<&str>) -> Vec<MenuItem> {
    let current = current.unwrap_or("dms-mentions");
    DM_DEFAULTS
        .iter()
        .map(|(value, key)| MenuItem::new(*value, t(key)).checked(current == *value))
        .collect()
}

/// The main column of `/dm` with no conversation open (Task 9): what to do, and the way to start one: the same picker as
/// the sidebar's new-message button.
pub fn empty_view(community: Option<CommunityId>, client: Option<Rc<Client>>) -> gpui::AnyElement {
    crate::tracked(
        "dms-empty",
        EmptyState::new(
            "dms-empty-state",
            t("home.empty.title"),
            t("home.empty.body"),
        )
        .action(t("shell.dms.new"), move |_, window, cx| {
            picker::open(
                window.window_handle().window_id(),
                community,
                client.clone(),
                cx,
            )
        })
        .wrap_actions(|_, el| crate::tracked_box("dms-empty-new", el).into_any_element()),
    )
    .into_any_element()
}

/// Part C wave 4: the open DM's history opt-in as its switch shows it, this account's latest (`history_opt_ins`, a
/// type 8 queued on this device included); `None` until the DM's opt-ins are read, when the switch is not drawn.
pub fn opt_in_shown(state: &AppState, dm: ChannelId) -> Option<bool> {
    state
        .dms
        .opt_ins
        .contains_key(&dm)
        .then(|| state.dms.opted_in(dm, state.account.user_id))
}

/// The open DM's details under its list: "Share this conversation's history with people added later", a switch named
/// by that label and described by its hint. Each change sends one type-8 envelope ([`Dms::set_history_opt_in`]).
///
/// [`Dms::set_history_opt_in`]: dilla_client::features::dms::Dms::set_history_opt_in
pub fn opt_in_details(dm: ChannelId, on: bool, client: Option<Rc<Client>>) -> AnyElement {
    crate::tracked_box(
        "dm-history",
        SettingsRow::new("dm-history-row", t("history.dmOptIn"))
            .hint(t("history.dmOptIn.hint"))
            .child(
                Toggle::new("dm-history-opt-in", t("history.dmOptIn"), on)
                    .fit(Fit::Row)
                    .on_change(move |on, _window, _cx| {
                        if let Some(client) = &client {
                            // The answer is not awaited: the switch follows the DM's opt-ins as they are read again.
                            drop(client.dms().set_history_opt_in(dm, on));
                        }
                    }),
            )
            .position(GroupPosition::Only),
    )
    .into_any_element()
}

/// The Home sidebar.
pub fn sidebar(
    ctx: &SlotCx,
    selected: Option<ChannelId>,
    menu: DmsMenu,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let wid = window.window_handle().window_id();
    let online = online_count(&ctx.state);
    let state = ctx.state.clone();
    if let Some(client) = &ctx.client {
        client.dms().start();
        // The DM view is showing: the list is read at its shortest interval.
        client.dms().viewing();
    }
    let n = listed_dms(&state).count();
    let count = if n == 1 {
        t("shell.dms.countOne").to_owned()
    } else {
        tf("shell.dms.count", &[("n", &n.to_string())])
    };
    let ids: Vec<ChannelId> = listed_dms(&state).map(|d| d.id).collect();
    // Part C wave 4: the open DM's details (its history opt-in) under the list, once its opt-ins are read.
    let details = selected.filter(|dm| ids.contains(dm)).and_then(|dm| {
        opt_in_shown(&state, dm).map(|on| opt_in_details(dm, on, ctx.client.clone()))
    });
    let (client, community) = (ctx.client.clone(), ctx.community);
    let list = DmList::new(
        t("shell.dms.title"),
        online
            .map(|n| tf("shell.dms.online", &[("n", &n.to_string())]).into())
            .into_iter()
            .chain([count.into()])
            .collect(),
        t("shell.dms.empty"),
        t("shell.dms.new"),
        items(&state, selected, &mut |u| {
            crate::screens::avatars::person_picture(wid, u, false, FetchPriority::Visible, cx)
        }),
    )
    .live(online.map(|n| n > 0))
    .on_select({
        let ids = ids.clone();
        move |i, window, cx| {
            if let Some(id) = ids.get(i) {
                navigate(Nav::Dm(*id), window, cx);
            }
        }
    })
    .on_menu({
        let on_row_menu = menu.on_row_menu.clone();
        move |i, at, window, cx| {
            if let Some(id) = ids.get(i) {
                on_row_menu(*id, at, window, cx);
            }
        }
    })
    .wrap_new(|new| crate::tracked_box("dm-new", new).into_any_element())
    .on_new(move |_, window, cx| {
        picker::open(
            window.window_handle().window_id(),
            community,
            client.clone(),
            cx,
        )
    })
    .menu({
        let (on_open, on_pick) = (menu.on_open.clone(), menu.on_pick.clone());
        // ChannelList.css `.d-channel-list__head-btn`: the ⌄ in a 26px button around a 15px glyph, as the server's.
        ActionMenu::new(
            "dm-list-menu",
            t("signalSettings.menu.dms"),
            dms_menu_items(menu.current.as_deref()),
        )
        .icon(IconName::ChevronDown)
        .icon_size(Pixels::from(head::GLYPH))
        .trigger_size(Pixels::from(head::MENU_HIT))
        .open(menu.open)
        .on_open_change(move |open, window, cx| on_open(open, window, cx))
        .on_select(move |item, window, cx| on_pick(item, window, cx))
    })
    .into_any_element();
    match details {
        // The list keeps the column; the details sit under it.
        Some(details) => div()
            .flex()
            .flex_col()
            .size_full()
            .child(div().flex_1().min_h_0().child(list))
            .child(div().flex_none().child(details))
            .into_any_element(),
        None => list,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_client::state::dms::{DM_KIND_PAIR, DmState};
    use dilla_client::state::{ChannelGroupState, Community, CommunityId};

    const ME: UserId = UserId([1; 16]);
    const MIRA: UserId = UserId([2; 16]);
    const BJORN: UserId = UserId([3; 16]);
    const C: CommunityId = CommunityId([9; 16]);

    fn member(user: UserId, username: &str, display: &str, status: &str) -> Member {
        Member {
            user_id: user,
            username: username.into(),
            display: display.into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: status.into(),
            bio: String::new(),
        }
    }

    fn dm(id: u8, kind: u8, members: Vec<UserId>) -> DmSummary {
        DmSummary {
            id: ChannelId([id; 16]),
            kind,
            members,
            deleted: Vec::new(),
            group: ChannelGroupState::Active,
        }
    }

    fn world(mira_status: &str) -> AppState {
        let mut s = AppState::default();
        s.account.user_id = Some(ME);
        s.communities.push(Community {
            id: C,
            name: "Midgard".into(),
            owner: ME,
            policy_version: 0,
        });
        s.members.insert(
            C,
            vec![
                member(ME, "ada", "Ada", ""),
                member(MIRA, "mira", "Mira", mira_status),
                member(BJORN, "bjorn", "Björn", ""),
            ],
        );
        s.dms = DmState {
            list: Some(vec![
                dm(5, DM_KIND_PAIR, vec![ME, MIRA]),
                dm(6, DM_KIND_GROUP, vec![ME, MIRA, BJORN]),
            ]),
            ..DmState::default()
        };
        s
    }

    /// A presence from before the last ready says nothing: neither the row, the number nor the title shows it.
    #[test]
    fn an_old_presence_is_not_shown() {
        let mut s = world("");
        mira_online(&mut s);
        assert_eq!(presence_anywhere(&s, MIRA), Some(Presence::Online));
        assert_eq!(online_count(&s), Some(1));
        s.connection.readies += 1;
        assert_eq!(presence_anywhere(&s, MIRA), None);
        assert_eq!(online_count(&s), None);
        assert_eq!(items(&s, None, &mut |_| None)[0].person.presence, None);
        let pair = s.dms.get(ChannelId([5; 16])).unwrap();
        assert_eq!(dm_topic(&s, pair).as_deref(), Some("@mira"));
        // Another server says so anew.
        let other = CommunityId([10; 16]);
        s.communities.push(Community {
            id: other,
            ..s.communities[0].clone()
        });
        s.members.insert(other, s.members[&C].clone());
        s.people
            .presence
            .insert(other, [(MIRA, Presence::Idle)].into());
        s.people.presence_ready.insert(other, 1);
        assert_eq!(presence_anywhere(&s, MIRA), Some(Presence::Idle));
    }

    fn mira_online(s: &mut AppState) {
        s.people
            .presence
            .insert(C, std::iter::once((MIRA, Presence::Online)).collect());
    }

    /// A group DM's list name: three names, then the rest counted.
    #[test]
    fn group_name_lists_three_then_counts() {
        let n = |k: usize| -> Vec<String> {
            ["A", "B", "C", "D", "E"][..k]
                .iter()
                .map(|s| (*s).to_owned())
                .collect()
        };
        assert_eq!(group_name(&n(5)), "A, B, C +2");
        assert_eq!(group_name(&n(4)), "A, B, C +1");
        assert_eq!(group_name(&n(3)), "A, B, C");
        assert_eq!(group_name(&n(2)), "A, B");
        assert_eq!(group_name(&[]), "");
    }

    /// Shell.tsx `dmTopic` (Ruling Z): the handle and the presence, the status message when there is one, and a group's
    /// members with "you".
    #[test]
    fn the_dm_topic_is_the_handle_and_the_status() {
        let s = world("");
        let pair = s.dms.get(ChannelId([5; 16])).unwrap();
        // Nobody is called offline before it is known.
        assert_eq!(dm_topic(&s, pair).as_deref(), Some("@mira"));
        let mut read = world("");
        read.people
            .presence
            .insert(C, [(MIRA, Presence::Offline)].into());
        assert_eq!(dm_topic(&read, pair).as_deref(), Some("@mira · offline"));
        let mut online = world("");
        mira_online(&mut online);
        assert_eq!(dm_topic(&online, pair).as_deref(), Some("@mira · online"));
        let busy = world("heads down");
        assert_eq!(dm_topic(&busy, pair).as_deref(), Some("@mira · heads down"));
        let group = s.dms.get(ChannelId([6; 16])).unwrap();
        assert_eq!(
            dm_topic(&s, group).as_deref(),
            Some("group DM · Mira, Björn, and you")
        );
    }

    /// Shell.tsx `dmPerson` and `dmOnline`: a person's row says "@handle" without a status message, with their presence;
    /// the online count is the two-person DMs whose other person is online.
    #[test]
    fn a_dm_row_says_the_handle_and_the_online_count_is_the_peers() {
        let s = world("");
        let rows = items(&s, Some(ChannelId([5; 16])), &mut |_| None);
        assert_eq!(rows[0].person.sub.as_deref(), Some("@mira"));
        assert!(rows[0].active);
        // Before any answer there is no number.
        assert_eq!(online_count(&s), None);
        let mut online = world("");
        mira_online(&mut online);
        assert_eq!(online_count(&online), Some(1));
        assert_eq!(
            items(&online, None, &mut |_| None)[0].person.presence,
            Some(dilla_desktop_ui::components::avatar::Presence::Online)
        );
    }

    /// The number is said only when it is true: of everybody whom a server lists the presence must be known.
    #[test]
    fn the_online_count_is_whole_or_not_said() {
        let mut online = world("");
        mira_online(&mut online);
        assert_eq!(online_count(&online), Some(1));
        // One of two is known: "1 online" would say too little, until the other is known too.
        let dms = online.dms.list.as_mut().unwrap();
        dms.push(dm(7, DM_KIND_PAIR, vec![ME, BJORN]));
        assert_eq!(online_count(&online), None);
        let there = online.people.presence.get_mut(&C).unwrap();
        there.insert(BJORN, Presence::Offline);
        assert_eq!(online_count(&online), Some(1));
        // A server whose members are not read may hold somebody.
        let mut half = online.clone();
        half.communities.push(Community {
            id: CommunityId([10; 16]),
            ..half.communities[0].clone()
        });
        assert_eq!(online_count(&half), None);
        // Of a person in no common server nothing is ever told; the others are counted.
        let dms = online.dms.list.as_mut().unwrap();
        dms.push(dm(8, DM_KIND_PAIR, vec![ME, UserId([99; 16])]));
        assert_eq!(online_count(&online), Some(1));
        online.dms.list.as_mut().unwrap().drain(..3);
        assert_eq!(online_count(&online), None, "only such people");
        online.dms.list = Some(Vec::new());
        assert_eq!(online_count(&online), Some(0), "nobody at all");
        online.dms.list = None;
        assert_eq!(online_count(&online), None, "the list is not read");
    }

    /// The deleted account keeps its row and its place among the others: no handle, no dot, no status.
    #[test]
    fn a_deleted_account_in_the_list_and_the_header() {
        let mut s = world("");
        s.members.get_mut(&C).unwrap().retain(|m| m.user_id != MIRA);
        for d in s.dms.list.as_mut().unwrap() {
            d.deleted = vec![MIRA];
        }
        let rows = items(&s, None, &mut |_| None);
        assert_eq!(rows[0].name.as_ref(), "a deleted account");
        assert_eq!(rows[0].person.sub, None);
        assert_eq!(rows[0].person.presence, None);
        assert!(rows[0].person.gone);
        // The group's letters are a person's, not the app's own words'.
        assert_eq!(rows[1].person.initials.as_deref(), Some("BJ"));
        assert!(!rows[1].person.gone);
        assert_eq!(rows[1].name.as_ref(), "a deleted account, Björn");
        assert_eq!(
            rows[1].person.sub.as_deref(),
            Some("a deleted account, Björn, you")
        );
        let of = |n: u8| s.dms.get(ChannelId([n; 16])).unwrap();
        assert_eq!(dm_topic(&s, of(5)), None);
        assert_eq!(
            dm_topic(&s, of(6)).as_deref(),
            Some("group DM · a deleted account, Björn, and you")
        );
    }

    /// A person blocked on this device: their two-person DM leaves the list, the count and the online tally; a group DM
    /// with them stays; unblocking lists it again.
    #[test]
    fn a_blocked_pair_dm_leaves_the_list() {
        let mut s = world("");
        mira_online(&mut s);
        assert_eq!(items(&s, None, &mut |_| None).len(), 2);
        assert_eq!(online_count(&s), Some(1));
        s.blocked.insert(MIRA);
        let rows = items(&s, None, &mut |_| None);
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].person.sub.as_deref(),
            Some("Mira, Björn, you"),
            "the group stays"
        );
        assert_eq!(listed_dms(&s).count(), 1);
        assert_eq!(online_count(&s), Some(0));
        s.blocked.remove(&MIRA);
        assert_eq!(items(&s, None, &mut |_| None).len(), 2);
    }

    /// Part C wave 4 (Task 28): the open DM's switch shows this account's latest opt-in, off without one, and is not
    /// drawn before the DM's opt-ins are read; another member's "on" is not this account's.
    #[test]
    fn the_dm_switch_shows_my_latest_opt_in() {
        use dilla_client::state::dms::OptIn;
        let mut s = world("");
        let pair = ChannelId([5; 16]);
        assert_eq!(opt_in_shown(&s, pair), None, "not read yet");
        let row = |user, on, seq| OptIn { user, on, seq };
        s.dms.opt_ins.insert(pair, vec![row(MIRA, true, 4)]);
        assert_eq!(opt_in_shown(&s, pair), Some(false), "Mira's on is not mine");
        s.dms
            .opt_ins
            .insert(pair, vec![row(ME, true, 6), row(MIRA, true, 4)]);
        assert_eq!(opt_in_shown(&s, pair), Some(true));
        s.dms.opt_ins.insert(pair, vec![row(ME, false, 9)]);
        assert_eq!(opt_in_shown(&s, pair), Some(false));
        assert_eq!(
            t("history.dmOptIn"),
            "Share this conversation’s history with people added later"
        );
    }

    /// Shell.tsx `dmsMenu`: the device-wide default, checked as stored (nothing stored: direct messages and mentions).
    #[test]
    fn the_dm_defaults_menu_checks_the_stored_default() {
        let checked = |current: Option<&str>| {
            dms_menu_items(current)
                .iter()
                .position(|i| i.checked == Some(true))
        };
        assert_eq!(checked(None), Some(0));
        assert_eq!(checked(Some("nothing")), Some(2));
    }
}
