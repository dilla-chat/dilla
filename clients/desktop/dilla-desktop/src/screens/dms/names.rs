//! What a person is called whom no member list names, and what a DM is called.
//!
//! Three different things, never mixed: the instance marks an account as deleted (only the list of DMs says so); somebody
//! wrote in a server and is not in its loaded member list; and nothing is known of the person.

use dilla_client::features::members::member_name;
use dilla_client::features::trust::known_name;
use dilla_client::state::dms::DmSummary;
use dilla_client::state::trust::TrustSummary;
use dilla_client::state::{AppState, ChannelId, Community, CommunityId, UserId};

use crate::strings::t;
#[cfg(test)]
use crate::strings::tf;

/// The words of the app's own for `user`, whom no member list of `place` names (the server the text stands in, `None` in
/// a DM). `None` when nothing true is known.
pub(crate) fn absent_words(
    state: &AppState,
    place: Option<CommunityId>,
    user: UserId,
) -> Option<&'static str> {
    // A list that is read always holds this account.
    let read = |c: CommunityId| state.members.get(&c).is_some_and(|m| !m.is_empty());
    (state.dms.is_deleted(user) || place.is_some_and(read)).then(|| gone_name(state, user))
}

/// [`absent_words`], else the first eight characters of the id.
pub(crate) fn absent_name(state: &AppState, place: Option<CommunityId>, user: UserId) -> String {
    absent_words(state, place, user).map_or_else(|| user.hex()[..8].to_owned(), str::to_owned)
}

/// The words for somebody who is known to have been here.
pub(crate) fn gone_name(state: &AppState, user: UserId) -> &'static str {
    t(match state.dms.is_deleted(user) {
        true => "admin.bans.unknownUser",
        false => "admin.member.former",
    })
}

/// Where the people of the conversation `channel` are looked up: its server, `None` for a DM. The shell keeps the server
/// that was looked at last while a DM is open, so that one is never the answer.
pub(crate) fn place_of(state: &AppState, channel: Option<ChannelId>) -> Option<CommunityId> {
    let channel = channel.filter(|c| state.dms.get(*c).is_none())?;
    Some(state.channel(channel)?.community_id)
}

/// The name somebody gave `user`: in the member list of `place`, in any server's for a DM; this account's own name else.
fn named(state: &AppState, place: Option<CommunityId>, user: UserId) -> Option<String> {
    let listed = match place {
        Some(place) => {
            let mut members = state.members.get(&place).into_iter().flatten();
            let member = members.find(|m| m.user_id == user);
            member.map(|m| member_name(m).to_owned())
        }
        None => known_name(state, user),
    };
    let own = || (state.account.user_id == Some(user)).then(|| state.account.username.clone());
    listed.or_else(own).filter(|name| !name.is_empty())
}

/// What `user` is called in a text that stands in `place`.
pub(crate) fn name_at(state: &AppState, place: Option<CommunityId>, user: UserId) -> String {
    named(state, place, user).unwrap_or_else(|| absent_name(state, place, user))
}

/// What `user` is called in the conversation `channel`: the one function for the log's reply lines, reactions, pins and
/// threads.
pub(crate) fn name_in(state: &AppState, channel: Option<ChannelId>, user: UserId) -> String {
    name_at(state, place_of(state, channel), user)
}

/// Whether [`name_at`] gives words of the app's own: such a person has no initials and no colour ([`Avatar::gone`]).
///
/// [`Avatar::gone`]: dilla_desktop_ui::components::avatar::Avatar::gone
pub(crate) fn is_gone(state: &AppState, place: Option<CommunityId>, user: UserId) -> bool {
    named(state, place, user).is_none() && absent_words(state, place, user).is_some()
}

/// [`is_gone`] in the conversation `channel`.
pub(crate) fn is_gone_in(state: &AppState, channel: Option<ChannelId>, user: UserId) -> bool {
    is_gone(state, place_of(state, channel), user)
}

/// The name of `user` in a DM.
pub(crate) fn peer_name(state: &AppState, user: UserId) -> String {
    name_at(state, None, user)
}

/// Whether the slice's own name of a pinned contact is one: not empty, and not the id's first characters.
fn is_given(contact: &TrustSummary) -> bool {
    !contact.name.is_empty() && contact.name != contact.user_id.hex()[..8]
}

/// Whether [`contact_name`] says that a pinned contact is gone.
pub(crate) fn contact_is_gone(state: &AppState, contact: &TrustSummary) -> bool {
    !is_given(contact) && met_is_gone(state, contact.user_id)
}

/// The name of a pinned contact, never an id: whoever is pinned was met.
pub(crate) fn contact_name(state: &AppState, contact: &TrustSummary) -> String {
    match is_given(contact) {
        true => contact.name.clone(),
        false => met_name(state, contact.user_id),
    }
}

/// What a person is called in a list of people that belongs to no conversation (the blocked people) and in a toast: as
/// among the pinned contacts, or by the id's first characters when this device never met them.
pub(crate) fn person_name(state: &AppState, user: UserId) -> String {
    let member = crate::screens::dms::home::member_anywhere(state, user);
    if let Some(member) = member {
        return member_name(member).to_owned();
    }
    match state.trust.contact(user) {
        Some(contact) => contact_name(state, contact),
        None => absent_name(state, None, user),
    }
}

/// Whether [`person_name`] says that `user` is gone.
pub(crate) fn person_is_gone(state: &AppState, user: UserId) -> bool {
    match state.trust.contact(user) {
        Some(contact) => contact_is_gone(state, contact),
        None => is_gone(state, None, user),
    }
}

/// Whether somebody whom this device met is gone. Before the servers and every member list are read, somebody without a
/// name may well be a member.
fn met_is_gone(state: &AppState, user: UserId) -> bool {
    let read = |c: &Community| state.members.get(&c.id).is_some_and(|m| !m.is_empty());
    let all_read = || state.communities_loaded && state.communities.iter().all(read);
    known_name(state, user).is_none() && (state.dms.is_deleted(user) || all_read())
}

/// The name of somebody whom this device met, never an id.
pub(crate) fn met_name(state: &AppState, user: UserId) -> String {
    known_name(state, user).unwrap_or_else(|| {
        match met_is_gone(state, user) {
            true => gone_name(state, user),
            false => t("shell.status.unknown"),
        }
        .to_owned()
    })
}

/// A DM's title: the other members' names joined by ", ", or this account's own name in a DM with itself.
pub(crate) fn dm_title(state: &AppState, dm: &DmSummary) -> String {
    let own = state.account.user_id;
    let others = dm.members.iter().filter(|m| Some(**m) != own);
    let names: Vec<String> = others.map(|m| peer_name(state, *m)).collect();
    match names.is_empty() {
        true => state.account.username.clone(),
        false => names.join(", "),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use dilla_client::state::dms::{DM_KIND_GROUP, DM_KIND_PAIR};
    use dilla_client::state::{ChannelGroupState, Member};

    pub(crate) fn member(id: u8, display: &str) -> Member {
        Member {
            user_id: UserId([id; 16]),
            username: display.to_lowercase(),
            display: display.into(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    const ME: UserId = UserId([1; 16]);
    const HERE: CommunityId = CommunityId([10; 16]);
    const UNREAD: CommunityId = CommunityId([11; 16]);

    fn dm(id: u8, members: &[u8], deleted: &[u8]) -> DmSummary {
        let users = |ids: &[u8]| ids.iter().map(|n| UserId([*n; 16])).collect();
        DmSummary {
            id: ChannelId([id; 16]),
            kind: if members.len() > 2 {
                DM_KIND_GROUP
            } else {
                DM_KIND_PAIR
            },
            members: users(members),
            deleted: users(deleted),
            group: ChannelGroupState::Active,
        }
    }

    /// This account and Cleo are in a server; 5 deleted the account, 6 is in a DM and in no server.
    pub(crate) fn world() -> AppState {
        let mut s = AppState {
            communities_loaded: true,
            ..AppState::default()
        };
        s.account.user_id = Some(ME);
        s.account.username = "ada".into();
        s.communities = vec![dilla_client::state::Community {
            id: HERE,
            name: "Midgard".into(),
            owner: ME,
            policy_version: 0,
        }];
        s.members
            .insert(HERE, vec![member(1, "Ada"), member(3, "Cleo")]);
        s.members.insert(UNREAD, Vec::new());
        s.dms.list = Some(vec![dm(0xa0, &[1, 5], &[5]), dm(0xb0, &[1, 6], &[])]);
        s
    }

    #[test]
    fn a_person_who_is_gone_is_named_truly() {
        let s = world();
        let (deleted, former) = ("a deleted account", "a former member");
        for (place, user, want) in [
            (Some(HERE), 5, deleted),
            (None, 5, deleted),
            (Some(UNREAD), 5, deleted),
            (Some(HERE), 7, former),
            // Nothing true is known.
            (Some(UNREAD), 7, "07070707"),
            (Some(CommunityId([12; 16])), 7, "07070707"),
            (None, 6, "06060606"),
        ] {
            assert_eq!(
                absent_name(&s, place, UserId([user; 16])),
                want,
                "{place:?} {user}"
            );
        }
    }

    /// Mira (2) and this account are in a second server and in a DM; the DM is open and the server looked at before it,
    /// where Mira never was, is the shell's still. 5 deleted the account.
    pub(crate) fn dm_from_another_server() -> crate::slots::SlotCx {
        let mut s = world();
        s.communities.push(dilla_client::state::Community {
            id: UNREAD,
            name: "Asgard".into(),
            owner: ME,
            policy_version: 0,
        });
        s.members
            .insert(UNREAD, vec![member(1, "Ada"), member(2, "Mira")]);
        s.dms.list = Some(vec![dm(0xd0, &[1, 2], &[]), dm(0xa0, &[1, 5], &[5])]);
        crate::slots::SlotCx {
            state: std::sync::Arc::new(s),
            community: Some(HERE),
            channel: Some(ChannelId([0xd0; 16])),
            ..Default::default()
        }
    }

    #[test]
    fn who_stands_under_the_apps_own_words() {
        let mut s = world();
        for (place, user, want) in [
            (Some(HERE), 5, true),
            (None, 5, true),
            (Some(HERE), 7, true),
            (Some(UNREAD), 7, false),
            (None, 6, false),
            (Some(HERE), 3, false),
            (None, 3, false),
            (Some(HERE), 1, false),
        ] {
            let user = UserId([user; 16]);
            assert_eq!(is_gone(&s, place, user), want, "{place:?} {user:?}");
        }
        // Cleo's mark is here before the member list is read again: she keeps her name and her face until then.
        s.dms.list = Some(vec![dm(0xa0, &[1, 3], &[3])]);
        assert!(!is_gone(&s, None, UserId([3; 16])));
        assert_eq!(peer_name(&s, UserId([3; 16])), "Cleo");
    }

    /// Settings → Safety numbers, the comparison and the alerts.
    #[test]
    fn a_contact_nobody_names_is_never_an_id() {
        let s = world();
        assert_eq!(contact_name(&s, &contact(3, "Cleo")), "Cleo");
        assert_eq!(contact_name(&s, &contact(5, "")), "a deleted account");
        assert_eq!(contact_name(&s, &contact(7, "")), "a former member");
        assert!(contact_is_gone(&s, &contact(5, "")) && contact_is_gone(&s, &contact(7, "")));
        let row = crate::screens::dms::privacy::row_text(&s, &contact(5, ""));
        assert_eq!(row.name, "a deleted account");
        assert_eq!(
            row.compare.as_deref(),
            Some(tf("privacy.compare", &[("name", "a deleted account")]).as_str())
        );
    }

    fn contact(id: u8, name: &str) -> TrustSummary {
        TrustSummary {
            user_id: UserId([id; 16]),
            name: name.into(),
            shared: true,
            umk: "ab".repeat(32),
            first_seen: 1,
            verified: false,
            changed_umk: None,
            unlisted: false,
            removed_in: Vec::new(),
            blocked: None,
        }
    }

    /// Until every member list is read, a contact without a name may well be a member: the name is not known yet, and the
    /// picture says no more than the words. A marked account is gone all the same.
    #[test]
    fn nobody_is_gone_while_the_lists_load() {
        let mut loading = world();
        loading.communities.push(dilla_client::state::Community {
            id: UNREAD,
            name: "Asgard".into(),
            owner: ME,
            policy_version: 0,
        });
        // Nothing is read at all: not even the servers.
        let mut start = world();
        start.communities_loaded = false;
        start.communities.clear();
        start.members.clear();
        for s in [loading, start] {
            let (alive, deleted) = (contact(7, ""), contact(5, ""));
            assert!(!contact_is_gone(&s, &alive), "{} lists", s.members.len());
            assert_eq!(contact_name(&s, &alive), t("shell.status.unknown"));
            assert!(contact_is_gone(&s, &deleted));
            assert_eq!(contact_name(&s, &deleted), "a deleted account");
        }
    }

    /// Settings → Privacy: a blocked person who left reads as in Safety numbers, in the name and in the picture. One whom
    /// this device never met keeps the id's first characters: two such rows are to be told apart.
    #[test]
    fn a_blocked_person_who_left_is_a_former_member() {
        let mut s = world();
        s.trust.contacts = vec![contact(7, ""), contact(5, ""), contact(3, "Cleo")];
        for (user, name, gone) in [
            (7, "a former member", true),
            (5, "a deleted account", true),
            (3, "Cleo", false),
            (9, "09090909", false),
        ] {
            let user = UserId([user; 16]);
            assert_eq!(crate::screens::members::person_name(&s, user), name);
            assert_eq!(person_is_gone(&s, user), gone, "{name}");
        }
    }

    /// This account's own name is known without any list.
    #[test]
    fn the_own_name_is_never_an_id() {
        let mut s = world();
        s.members.clear();
        for place in [Some(HERE), Some(UNREAD), None] {
            assert_eq!(name_at(&s, place, ME), "ada", "{place:?}");
            assert!(!is_gone(&s, place, ME), "{place:?}");
        }
    }

    #[test]
    fn a_dm_with_a_deleted_account_says_so() {
        let mut s = world();
        let title = |s: &AppState, d: &DmSummary| dm_title(s, d);
        assert_eq!(title(&s, &dm(0xa0, &[1, 5], &[5])), "a deleted account");
        assert_eq!(
            title(&s, &dm(0xa1, &[1, 3, 5], &[5])),
            "Cleo, a deleted account"
        );
        assert_eq!(title(&s, &dm(0xa2, &[1, 3], &[])), "Cleo");
        assert_eq!(title(&s, &dm(0xb0, &[1, 6], &[])), "06060606");
        assert_eq!(title(&s, &dm(0xa3, &[1], &[])), "ada", "a DM with oneself");
        // An older instance marks nobody, and nothing is guessed.
        s.dms.list = Some(vec![dm(0xa0, &[1, 5], &[])]);
        assert_eq!(title(&s, &dm(0xa0, &[1, 5], &[])), "05050505");
    }
}
