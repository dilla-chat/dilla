//! Task 15's client tests for the server settings area (standard procedure S2), against a real dillad
//! (dilla-testhost): the server-admin commands of `dilla_client::features::server_admin`, with the assertions the e2e
//! specs of the web client make.
//!
//! Needs `target/dilla-testhost` and the WASI core (`DILLA_CORE_WASI`); the tests are `#[ignore]`d so a plain
//! `cargo test` needs no Go toolchain (the desktop-gpui CI job runs them with `--include-ignored` on Linux).
//! The pure rules (names, invites, moves, privacy, welcome documents) are unit tests in the feature file.

use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::server_admin::{Direction, Parent, perm};
use dilla_client::state::server_admin::GifRating;
use dilla_client::state::{AppState, ChannelId, CommunityId};
use dilla_client::testing::host::{
    Host, Person, clear_session, community, sign_up, start, start_host, wait_for,
};

/// Two people in one community, the first its owner: signed up, set up and with their sessions cleared.
async fn two_people(tag: &str) -> (Host, Person, Person, CommunityId) {
    let host = tokio::task::spawn_blocking({
        let tag = tag.to_owned();
        move || start_host(&tag, "127.0.0.1:0", None)
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let a = sign_up(&host, &invite, "alice", "alice", tag).await;
    let b = sign_up(&host, &invite, "bob", "bob", tag).await;
    let (host, a, b, c) = tokio::task::spawn_blocking(move || {
        let c = community(&host, &a, "Midgard", &[&b]);
        clear_session(&a);
        clear_session(&b);
        (host, a, b, c)
    })
    .await
    .unwrap();
    (host, a, b, CommunityId(c))
}

async fn channel_named(client: &Client, community: CommunityId, name: &str) -> ChannelId {
    let s = wait_for(client, Duration::from_secs(30), name, |s| {
        s.channel_named(community, name).is_some()
    })
    .await;
    s.channel_named(community, name).unwrap().id
}

fn names(s: &AppState, community: CommunityId) -> Vec<String> {
    let mut rows: Vec<_> = s
        .channels
        .iter()
        .filter(|c| c.community_id == community && c.kind != 2)
        .collect();
    rows.sort_by_key(|c| (c.position, c.id));
    rows.iter().map(|c| c.name.clone()).collect()
}

/// e2e/web/admin.spec.ts: rename, channel edit, leave, hand over and delete.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn server_rename_channel_edit_leave_hand_over_delete() {
    let (_host, pa, pb, c) = two_people("admin").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    let admin = a.server_admin();

    // The owner holds every right and the sections show by it.
    let access = admin.load_access(c).wait().await.expect("access");
    assert!(
        access.owner && access.manage_community && access.manage_channels && access.create_invite
    );
    assert!(access.everyone.is_some() && access.overwrites_loaded);
    let bob_access = b
        .server_admin()
        .load_access(c)
        .wait()
        .await
        .expect("bob's access");
    assert!(!bob_access.owner && !bob_access.manage_community && !bob_access.manage_channels);

    // Rename: the list shows the new name at once, and a refusal of an empty name is local.
    admin
        .rename(c, "  Midgard Crew  ")
        .wait()
        .await
        .expect("rename");
    wait_for(&a, Duration::from_secs(10), "the new name", |s| {
        s.communities
            .iter()
            .any(|x| x.id == c && x.name == "Midgard Crew")
    })
    .await;
    assert_eq!(
        admin.rename(c, "   ").wait().await.unwrap_err().code,
        "E_BAD_INPUT"
    );
    // A member may not rename (the instance decides).
    let refused = b
        .server_admin()
        .rename(c, "Hijack")
        .wait()
        .await
        .unwrap_err();
    assert!(refused.forbidden(), "{refused}");

    // Channel edit: name, topic and slow mode go in one patch.
    admin
        .update_channel(
            general,
            Some("ship-talk"),
            Some("what ships today"),
            Parent::Keep,
            Some(30),
        )
        .wait()
        .await
        .expect("edit");
    let s = wait_for(&a, Duration::from_secs(10), "the edit", |s| {
        s.channel(general)
            .is_some_and(|ch| ch.name == "ship-talk" && ch.slowmode == 30)
    })
    .await;
    assert_eq!(s.channel(general).unwrap().topic, "what ships today");

    // A category, and the channel moved into it.
    let category = admin
        .create_category(c, "Text")
        .wait()
        .await
        .expect("category");
    admin
        .update_channel(general, None, None, Parent::Category(category), None)
        .wait()
        .await
        .expect("move into the category");
    wait_for(
        &a,
        Duration::from_secs(10),
        "the channel in its category",
        |s| {
            s.channel(general)
                .is_some_and(|ch| ch.parent_id == Some(category))
        },
    )
    .await;

    // A member cannot hand the server over; the owner can, and then is a member who may leave.
    let refused = b
        .server_admin()
        .transfer_ownership(c, dilla_client::state::UserId(pb.user_id))
        .wait()
        .await
        .unwrap_err();
    assert!(refused.forbidden() || refused.status >= 400, "{refused}");
    admin
        .transfer_ownership(c, dilla_client::state::UserId(pb.user_id))
        .wait()
        .await
        .expect("hand over");
    wait_for(&b, Duration::from_secs(10), "bob owns the server", |s| {
        s.communities
            .iter()
            .any(|x| x.id == c && x.owner == dilla_client::state::UserId(pb.user_id))
    })
    .await;
    admin.leave(c).wait().await.expect("alice leaves");
    wait_for(&a, Duration::from_secs(10), "the server gone", |s| {
        s.communities.iter().all(|x| x.id != c) && !s.roles.access.contains_key(&c)
    })
    .await;
    // A leave this account made is no removal. That no list read, whenever it lands, tells one is pinned by the
    // publisher's unit test `a_stale_read_after_an_own_leave_tells_no_removal`; here the state after the leave has none.
    assert!(a.state().borrow().removal_notices.is_empty());

    // The new owner deletes it.
    b.server_admin()
        .delete_community(c)
        .wait()
        .await
        .expect("delete");
    wait_for(&b, Duration::from_secs(10), "the server deleted", |s| {
        s.communities.iter().all(|x| x.id != c)
    })
    .await;
}

/// e2e/web/afk.spec.ts test 2: a channel renamed and moved into a category is seen live by another member.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn afk_rename_and_move_into_category_seen_live() {
    let (_host, pa, pb, c) = two_people("afk").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    let admin = a.server_admin();
    // The AFK settings: the built-in channel and the default timeout, then a saved one.
    let afk = admin.load_afk(c).wait().await.expect("afk");
    assert_eq!(afk.timeout_seconds, 300);
    admin.set_afk(c, 900).wait().await.expect("set afk");
    assert_eq!(admin.load_afk(c).wait().await.unwrap().timeout_seconds, 900);
    assert_eq!(
        admin.set_afk(c, 61).wait().await.unwrap_err().code,
        "E_ROUTE_INPUT"
    );
    // A rename and a move seen by the other member.
    let category = admin
        .create_category(c, "Chat")
        .wait()
        .await
        .expect("category");
    admin
        .update_channel(
            general,
            Some("lobby"),
            None,
            Parent::Category(category),
            None,
        )
        .wait()
        .await
        .expect("edit");
    wait_for(
        &b,
        Duration::from_secs(20),
        "bob to see the rename and the move",
        |s| {
            s.channel(general)
                .is_some_and(|ch| ch.name == "lobby" && ch.parent_id == Some(category))
        },
    )
    .await;
}

/// Task 7 (alpha.36): a saved AFK timeout reaches the AFK page at once, the admin's own and another member's, with no
/// reconnect. The admin's save patches its snapshot; the member hears op 54 (the instance sends it after the PUT
/// commits) and reads the snapshot again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_member_sees_a_changed_afk_timeout() {
    use dilla_client::state::ConnectionStatus;
    let (_host, pa, pb, c) = two_people("afk-timeout").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    for client in [&a, &b] {
        wait_for(client, Duration::from_secs(30), "online", |s| {
            s.connection.status == ConnectionStatus::Online
        })
        .await;
        client
            .ring()
            .load_afk(c)
            .await
            .unwrap()
            .expect("the AFK page reads its snapshot");
        let s = wait_for(client, Duration::from_secs(10), "the AFK snapshot", |s| {
            s.ring.afk.contains_key(&c)
        })
        .await;
        assert_eq!(s.ring.afk[&c].timeout_seconds, 300, "the default timeout");
    }
    a.server_admin()
        .set_afk(c, 900)
        .wait()
        .await
        .expect("set afk");
    wait_for(
        &a,
        Duration::from_secs(5),
        "the admin's AFK page to show the saved timeout",
        |s| s.ring.afk.get(&c).is_some_and(|x| x.timeout_seconds == 900),
    )
    .await;
    wait_for(
        &b,
        Duration::from_secs(20),
        "bob's AFK page to show 15 minutes",
        |s| s.ring.afk.get(&c).is_some_and(|x| x.timeout_seconds == 900),
    )
    .await;
}

/// e2e/web/afk.spec.ts test 3: the AFK channel has no delete and no reorder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn afk_has_no_delete_permissions_or_reorder() {
    let (_host, pa, _pb, c) = two_people("afk-fixed").await;
    let a = start(&pa).await;
    let admin = a.server_admin();
    let afk = admin
        .load_afk(c)
        .wait()
        .await
        .expect("afk")
        .channel
        .expect("the built-in AFK channel");
    let general = channel_named(&a, c, "general").await;
    wait_for(
        &a,
        Duration::from_secs(30),
        "the AFK channel in the list",
        |s| s.channel(afk).is_some(),
    )
    .await;
    let s = a.state().borrow().clone();
    // It never moves, and no ordinary channel passes it.
    assert!(
        dilla_client::features::server_admin::plan_move(&s.channels, afk, Direction::Up, Some(afk))
            .is_empty()
    );
    assert!(
        dilla_client::features::server_admin::plan_move(
            &s.channels,
            general,
            Direction::Down,
            Some(afk)
        )
        .is_empty()
    );
    let before = names(&s, c);
    admin
        .move_channel(afk, Direction::Up)
        .wait()
        .await
        .expect("a no-op");
    admin
        .move_channel(general, Direction::Down)
        .wait()
        .await
        .expect("a no-op");
    assert_eq!(names(&a.state().borrow(), c), before);
}

/// e2e/web/private.spec.ts, through the client's own API (the window's toggle and confirm are the settings' fixtures and
/// Task 28's integration run): a channel is made private, gained, lost and toggled, and nobody is locked out of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn private_channels_client_gain_lose_toggle_lockout() {
    let (_host, pa, pb, c) = two_people("private").await;
    let a = start(&pa).await;
    let b = start(&pb).await;
    let general = channel_named(&a, c, "general").await;
    channel_named(&b, c, "general").await;
    let admin = a.server_admin();
    let access = admin.load_access(c).wait().await.expect("access");
    let everyone = access.everyone.expect("@everyone");
    let visible = |s: &AppState| {
        dilla_client::features::server_admin::is_private(
            &dilla_client::state::server_admin::overwrites_in(s, c).unwrap_or_default(),
            general,
            everyone,
        )
    };
    assert!(!visible(&a.state().borrow()));

    // Private: @everyone is denied viewing, and bob (a plain member) loses the channel.
    admin
        .set_channel_private(general, true)
        .wait()
        .await
        .expect("make private");
    wait_for(&a, Duration::from_secs(10), "the channel private", |s| {
        visible(s)
    })
    .await;
    wait_for(
        &b,
        Duration::from_secs(20),
        "bob to lose the channel",
        |s| s.channel(general).is_none(),
    )
    .await;

    // Gain: an overwrite for bob lets him see it again.
    admin
        .set_overwrite(c, general, 1, pb.user_id, perm::VIEW_CHANNEL, 0)
        .wait()
        .await
        .expect("bob gains it");
    wait_for(
        &b,
        Duration::from_secs(20),
        "bob to gain the channel",
        |s| s.channel(general).is_some(),
    )
    .await;
    // Lose: the overwrite goes.
    admin
        .clear_overwrite(c, general, 1, pb.user_id)
        .wait()
        .await
        .expect("bob loses it");
    wait_for(&b, Duration::from_secs(20), "bob to lose it again", |s| {
        s.channel(general).is_none()
    })
    .await;

    // Toggle back: open to everyone, and the owner's own view never goes (no lockout).
    admin
        .set_channel_private(general, false)
        .wait()
        .await
        .expect("open");
    wait_for(&a, Duration::from_secs(10), "the channel open", |s| {
        !visible(s)
    })
    .await;
    assert!(a.state().borrow().channel(general).is_some());
    // Lockout: a plain member who would lose the channel by making it private is refused before any request.
    let b_admin = b.server_admin();
    wait_for(&b, Duration::from_secs(20), "bob to see the channel", |s| {
        s.channel(general).is_some()
    })
    .await;
    let refused = b_admin
        .set_channel_private(general, true)
        .wait()
        .await
        .unwrap_err();
    assert_eq!(refused.code, "E_WOULD_HIDE", "{refused}");
    assert!(!visible(&a.state().borrow()), "nothing was written");
    // A refusal the instance reads as invalid names its code.
    let refused = admin
        .set_overwrite(c, general, 1, pb.user_id, 1 << 30, 0)
        .wait()
        .await
        .unwrap_err();
    assert_eq!(refused.code, "E_ROUTE_INPUT");
}

/// e2e/web/sidebar-actions.spec.ts (its member-makes-a-link part): a member makes an invite link and sees it under Invites.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn member_makes_invite_link_under_invites() {
    let (host, _pa, pb, c) = two_people("invite").await;
    let b = start(&pb).await;
    channel_named(&b, c, "general").await;
    let admin = b.server_admin();
    // Every member holds create-invite by default (the instance's @everyone base), so the plain member makes the link.
    let created = admin
        .create_invite(c, 10, 604_800)
        .wait()
        .await
        .expect("a plain member makes an invite link");
    assert!(created.url.contains(&format!("/i/{}", created.code)));
    let _ = &host;
    admin
        .load_invites(c, dilla_client::testing::host::clock_now(&host))
        .wait()
        .await
        .expect("list");
    // The slice is published on the client's loop: wait for it, never read it back at once.
    wait_for(&b, Duration::from_secs(10), "the link listed", |s| {
        s.server_admin.invites.get(&c).is_some_and(|rows| {
            rows.iter()
                .any(|i| i.id == created.id && i.max_uses == 10 && i.uses == 0)
        })
    })
    .await;
    admin
        .revoke_invite(c, created.id)
        .wait()
        .await
        .expect("revoke");
    wait_for(&b, Duration::from_secs(10), "the link gone", |s| {
        s.server_admin
            .invites
            .get(&c)
            .is_some_and(|rows| rows.iter().all(|i| i.id != created.id))
    })
    .await;
    // The limits are the instance's: more than 1000 uses is refused before any request.
    assert_eq!(
        admin
            .create_invite(c, 1001, 3600)
            .wait()
            .await
            .unwrap_err()
            .code,
        "E_ROUTE_INPUT"
    );
}

/// The GIF settings (OverviewSection's GIFs): the key goes up and is never read back, the rating is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn gif_key_is_write_only_and_the_rating_is_kept() {
    let (_host, pa, _pb, c) = two_people("gifs").await;
    let a = start(&pa).await;
    let admin = a.server_admin();
    let before = admin.load_gifs(c).wait().await.expect("status");
    assert!(!before.on);
    assert_eq!(
        admin
            .set_gif_key(c, zeroize::Zeroizing::new("short".to_owned()))
            .wait()
            .await
            .unwrap_err()
            .code,
        "E_ROUTE_INPUT"
    );
    admin
        .set_gif_key(c, zeroize::Zeroizing::new("abcDEF1234567890".to_owned()))
        .wait()
        .await
        .expect("key");
    assert!(admin.load_gifs(c).wait().await.unwrap().on);
    admin
        .set_gif_rating(c, GifRating::R)
        .wait()
        .await
        .expect("rating");
    assert_eq!(
        admin.load_gifs(c).wait().await.unwrap().rating,
        GifRating::R
    );
    admin.clear_gif_key(c).wait().await.expect("clear");
    assert!(!admin.load_gifs(c).wait().await.unwrap().on);
    // Nothing the state holds has the key in it.
    let dump = format!("{:?}", a.state().borrow().server_admin);
    assert!(!dump.contains("abcDEF1234567890"));
}

/// Task 5 of the channel access picker (docs/superpowers/specs/2026-12-06-channel-access-picker-design.md): a draft of
/// chips saved through the overwrite writes, and a private channel created with roles and people already in it.
mod access {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use dilla_client::features::channel_access::{
        AccessDraft, ChannelDraft, ChannelFields, ChipTarget, HistoryChange, OverwriteWrite,
        Request,
    };
    use dilla_client::features::channel_save::Part;
    use dilla_client::features::server_admin::Parent;
    use dilla_client::features::signup::{NewChannelKind, PrivateAccess};
    use dilla_client::state::UserId;
    use dilla_client::state::server_admin::{Overwrite, overwrites_in};
    use dilla_client::testing::host::channel_members;

    const V: u32 = perm::VIEW_CHANNEL;

    type Managed = (
        Host,
        Vec<Person>,
        Vec<Client>,
        CommunityId,
        ChannelId,
        [u8; 16],
        [u8; 16],
    );

    /// `names.len()` people in one community, the first its owner, each started and seeing the whole member list.
    async fn people(tag: &str, names: &[&str]) -> (Host, Vec<Person>, Vec<Client>, CommunityId) {
        let host = tokio::task::spawn_blocking({
            let tag = tag.to_owned();
            move || start_host(&tag, "127.0.0.1:0", None)
        })
        .await
        .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let mut ps = Vec::new();
        for name in names {
            ps.push(sign_up(&host, &invite, name, name, tag).await);
        }
        let (host, ps, c) = tokio::task::spawn_blocking(move || {
            let others: Vec<&Person> = ps[1..].iter().collect();
            let c = community(&host, &ps[0], "Midgard", &others);
            for p in &ps {
                clear_session(p);
            }
            (host, ps, CommunityId(c))
        })
        .await
        .unwrap();
        let mut clients = Vec::new();
        for p in &ps {
            let client = start(p).await;
            wait_for(&client, Duration::from_secs(30), "the member list", |s| {
                s.members.get(&c).is_some_and(|m| m.len() == names.len())
            })
            .await;
            clients.push(client);
        }
        (host, ps, clients, c)
    }

    /// A role the owner makes, held by `holders`, seen held by every client in `watchers`.
    async fn role(
        owner: &Client,
        c: CommunityId,
        name: &str,
        allow: u32,
        holders: &[&Person],
        watchers: &[&Client],
    ) -> [u8; 16] {
        let id = owner
            .roles()
            .create_role(c, name, 0, false, false, allow)
            .await
            .expect("create role");
        for p in holders {
            owner
                .roles()
                .grant_role(c, UserId(p.user_id), id)
                .await
                .expect("grant role");
        }
        for client in watchers {
            wait_for(client, Duration::from_secs(20), "the role held", |s| {
                s.members.get(&c).is_some_and(|ms| {
                    holders.iter().all(|p| {
                        ms.iter()
                            .any(|m| m.user_id.0 == p.user_id && m.role_ids.contains(&id))
                    })
                })
            })
            .await;
        }
        id
    }

    /// `channel`'s overwrites as a fresh read publishes them, once `pred` holds of them (else the wait times out).
    async fn overwrites_until(
        client: &Client,
        c: CommunityId,
        channel: ChannelId,
        what: &str,
        pred: impl Fn(&[Overwrite]) -> bool,
    ) -> Vec<Overwrite> {
        client
            .server_admin()
            .load_access(c)
            .wait()
            .await
            .expect("access");
        let rows = |s: &AppState| -> Option<Vec<Overwrite>> {
            overwrites_in(s, c)
                .map(|rows| rows.into_iter().filter(|o| o.channel == channel).collect())
        };
        let s = wait_for(client, Duration::from_secs(10), what, |s| {
            rows(s).is_some_and(|r| pred(&r))
        })
        .await;
        rows(&s).unwrap()
    }

    fn row(rows: &[Overwrite], kind: u8, target: [u8; 16]) -> Option<(u32, u32)> {
        rows.iter()
            .find(|o| o.kind == kind && o.target == target)
            .map(|o| (o.allow, o.deny))
    }

    /// A Save of the chips alone.
    fn chips(access: AccessDraft) -> ChannelDraft {
        ChannelDraft {
            access: Some(access),
            ..ChannelDraft::default()
        }
    }

    /// `draft`, made over `channel`'s entries as `client` reads them now.
    async fn over(
        client: &Client,
        c: CommunityId,
        channel: ChannelId,
        draft: ChannelDraft,
    ) -> ChannelDraft {
        ChannelDraft {
            seen: overwrites_until(client, c, channel, "the entries", |_| true).await,
            ..draft
        }
    }

    fn sorted(mut ids: Vec<[u8; 16]>) -> Vec<[u8; 16]> {
        ids.sort_unstable();
        ids
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn saving_access_makes_a_channel_private_and_members_match_the_chips() {
        let (_host, ps, cs, c) = people("access-save", &["olof", "ada", "bob", "kim"]).await;
        let (owner, ada, kim) = (&ps[0], &ps[1], &ps[3]);
        let general = channel_named(&cs[0], c, "general").await;
        channel_named(&cs[2], c, "general").await;
        let crew = role(&cs[0], c, "crew", V, &[ada], &[&cs[0]]).await;
        // Everyone removed, crew and Kim added.
        let draft = AccessDraft {
            private: true,
            access: vec![
                ChipTarget::Role(crew),
                ChipTarget::Member(UserId(kim.user_id)),
            ],
            except: vec![],
        };
        let admin = cs[0].server_admin();
        admin
            .save_channel(general, over(&cs[0], c, general, chips(draft)).await)
            .wait()
            .await
            .map(|saved| assert_eq!((saved.stopped, saved.left), (None, vec![])))
            .expect("save");
        assert_eq!(
            channel_members(&cs[0], general).await,
            sorted(vec![owner.user_id, ada.user_id, kim.user_id]),
            "the owner, crew's holder and Kim; bob is out"
        );
        let everyone = admin.load_access(c).wait().await.unwrap().everyone.unwrap();
        let rows =
            overwrites_until(&cs[0], c, general, "the saved overwrites", |r| r.len() == 3).await;
        assert_eq!(row(&rows, 0, everyone), Some((0, V)));
        assert_eq!(row(&rows, 0, crew), Some((V, 0)));
        assert_eq!(row(&rows, 1, kim.user_id), Some((V, 0)));
        wait_for(
            &cs[2],
            Duration::from_secs(20),
            "bob to lose the channel",
            |s| s.channel(general).is_none(),
        )
        .await;
    }

    /// All of Edit channel in one Save, and what a look after a lost answer finds of each request, before and after it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn one_save_writes_all_of_a_channel_and_can_be_looked_up() {
        let (_host, _ps, cs, c) = people("access-all", &["olof", "ada"]).await;
        let general = channel_named(&cs[0], c, "general").await;
        let admin = cs[0].server_admin();
        let everyone = admin.load_access(c).wait().await.unwrap().everyone.unwrap();
        let now = admin.load_history_policy(general).wait().await.unwrap();
        let to = if now == 7 { 30 } else { 7 };
        let draft = ChannelDraft {
            fields: Some(ChannelFields {
                name: Some("plans".into()),
                topic: Some("for the crew".into()),
                parent: Parent::Keep,
                slowmode: Some(30),
            }),
            history: Some(HistoryChange { now, to }),
            ..chips(AccessDraft {
                private: true,
                access: vec![],
                except: vec![],
            })
        };
        let private = OverwriteWrite {
            kind: 0,
            target: everyone,
            allow: 0,
            deny: V,
        };
        let requests = vec![Request::Entry(private), Request::History, Request::Fields];
        let look = || admin.has(general, draft.clone(), requests.clone()).wait();
        let (yes, no) = (Some(true), Some(false));
        assert_eq!(look().await.unwrap(), [yes, no, no, no]);
        let saved = admin
            .save_channel(general, over(&cs[0], c, general, draft.clone()).await)
            .wait()
            .await
            .expect("save");
        assert_eq!((saved.stopped, saved.left), (None, vec![]));
        assert_eq!(look().await.unwrap(), [yes, yes, yes, yes]);
        // No Bot is here, and no channel is marked.
        for (on, so) in [(true, no), (false, yes)] {
            let bot = ChannelDraft {
                bot: Some(on),
                ..ChannelDraft::default()
            };
            let looked = admin.has(general, bot, vec![Request::Bot]).wait().await;
            assert_eq!(looked.unwrap(), [yes, so]);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn an_exception_removed_deletes_the_overwrite() {
        let (_host, ps, cs, c) = people("access-except", &["olof", "kim"]).await;
        let kim = &ps[1];
        let general = channel_named(&cs[0], c, "general").await;
        let admin = cs[0].server_admin();
        admin
            .set_overwrite(c, general, 1, kim.user_id, 0, V)
            .wait()
            .await
            .expect("Kim excepted");
        assert!(
            !channel_members(&cs[0], general)
                .await
                .contains(&kim.user_id)
        );
        // The Except chip removed: public, Everyone, no exceptions.
        let draft = AccessDraft {
            private: false,
            access: vec![ChipTarget::Everyone],
            except: vec![],
        };
        admin
            .save_channel(general, over(&cs[0], c, general, chips(draft)).await)
            .wait()
            .await
            .map(|saved| assert_eq!((saved.stopped, saved.left), (None, vec![])))
            .expect("save");
        overwrites_until(&cs[0], c, general, "Kim's overwrite gone", |r| {
            row(r, 1, kim.user_id).is_none()
        })
        .await;
        assert!(
            channel_members(&cs[0], general)
                .await
                .contains(&kim.user_id)
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_private_create_admits_roles_and_people_in_one_request() {
        let (_host, ps, cs, c) = people("access-create", &["olof", "ada", "bob", "kim"]).await;
        let (owner, ada, kim) = (&ps[0], &ps[1], &ps[3]);
        let crew = role(&cs[0], c, "crew", V, &[ada], &[&cs[0]]).await;
        let creates = Arc::new(AtomicUsize::new(0));
        cs[0].set_route_observer(Some(Arc::new({
            let creates = creates.clone();
            move |pattern: &str, _ms: f64| {
                if pattern == "POST /v1/communities/{community_id}/channels" {
                    creates.fetch_add(1, Ordering::SeqCst);
                }
            }
        })));
        let private = PrivateAccess {
            roles: vec![crew],
            members: vec![UserId(kim.user_id)],
        };
        let secret = cs[0]
            .onboarding()
            .create_channel_with(c, NewChannelKind::Text, "secret", None, &[], Some(&private))
            .await
            .expect("create");
        assert_eq!(creates.load(Ordering::SeqCst), 1, "one create request");
        // 1 (@everyone) + 1 role + 1 person: the owner needs no allow of her own.
        let rows = overwrites_until(&cs[0], c, secret, "the new channel's overwrites", |r| {
            !r.is_empty()
        })
        .await;
        assert_eq!(rows.len(), 1 + 1 + 1);
        assert_eq!(row(&rows, 0, crew), Some((V, 0)));
        assert_eq!(row(&rows, 1, kim.user_id), Some((V, 0)));
        assert_eq!(
            channel_members(&cs[0], secret).await,
            sorted(vec![owner.user_id, ada.user_id, kim.user_id])
        );
    }

    /// The manager's world: olof owns, bob holds `mods` (view and manage roles, rank 1), `high` (rank 2) sits above
    /// him, Kim is a plain member. #general is private to mods and high.
    async fn managed(tag: &str) -> Managed {
        let (host, ps, cs, c) = people(tag, &["olof", "bob", "kim"]).await;
        let general = channel_named(&cs[0], c, "general").await;
        let mods = role(
            &cs[0],
            c,
            "mods",
            V | perm::MANAGE_ROLES,
            &[&ps[1]],
            &[&cs[0], &cs[1]],
        )
        .await;
        let high = role(&cs[0], c, "high", V, &[], &[]).await;
        let admin = cs[0].server_admin();
        for target in [mods, high] {
            admin
                .set_overwrite(c, general, 0, target, V, 0)
                .wait()
                .await
                .expect("role allowed");
        }
        admin
            .set_channel_private(general, true)
            .wait()
            .await
            .expect("private");
        wait_for(
            &cs[1],
            Duration::from_secs(20),
            "bob to see #general",
            |s| s.channel(general).is_some(),
        )
        .await;
        (host, ps, cs, c, general, mods, high)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_save_that_would_hide_the_channel_is_refused_before_any_write() {
        let (_host, ps, cs, c, general, mods, high) = managed("access-hide").await;
        let kim = &ps[2];
        // Kim in, mods out: bob would lose #general. The first write is an add the instance takes, so only the
        // client's check, before any write, keeps it out.
        let draft = AccessDraft {
            private: true,
            access: vec![
                ChipTarget::Role(high),
                ChipTarget::Member(UserId(kim.user_id)),
            ],
            except: vec![],
        };
        let refused = cs[1]
            .server_admin()
            .save_channel(general, over(&cs[1], c, general, chips(draft)).await)
            .wait()
            .await
            .unwrap_err();
        assert_eq!(refused.code, "E_WOULD_HIDE", "{refused}");
        let rows = overwrites_until(&cs[0], c, general, "the overwrites", |r| r.len() == 3).await;
        assert_eq!(row(&rows, 1, kim.user_id), None, "nothing was written");
        assert_eq!(row(&rows, 0, mods), Some((V, 0)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_refused_write_stops_before_anybody_comes_in() {
        let (_host, ps, cs, c, general, mods, high) = managed("access-stop").await;
        let kim = UserId(ps[2].user_id);
        // Kim added, high removed. high ranks above bob, so the instance refuses its removal (403, the rank rule), and
        // what takes away comes first.
        let draft = AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(mods), ChipTarget::Member(kim)],
            except: vec![],
        };
        let saved = cs[1]
            .server_admin()
            .save_channel(general, over(&cs[1], c, general, chips(draft)).await)
            .wait()
            .await
            .expect("an answer that says what is saved");
        assert_eq!(saved.stopped.map(|(_, e)| e.status), Some(403));
        assert_eq!(saved.saved, []);
        assert_eq!(
            saved.left,
            [ChipTarget::Role(high), ChipTarget::Member(kim)].map(Part::Access)
        );
        let rows = overwrites_until(&cs[0], c, general, "the overwrites", |r| r.len() == 3).await;
        assert_eq!(row(&rows, 1, kim.0), None, "nobody came in");
        assert_eq!(row(&rows, 0, high), Some((V, 0)));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_manager_makes_a_channel_private_to_their_own_role() {
        let (_host, ps, cs, c) = people("access-own", &["olof", "bob", "kim"]).await;
        let general = channel_named(&cs[0], c, "general").await;
        channel_named(&cs[1], c, "general").await;
        let crew = role(&cs[0], c, "crew", V, &[&ps[1]], &[&cs[0], &cs[1]]).await;
        role(
            &cs[0],
            c,
            "mods",
            V | perm::MANAGE_ROLES,
            &[&ps[1]],
            &[&cs[0], &cs[1]],
        )
        .await;
        let everyone = cs[1]
            .server_admin()
            .load_access(c)
            .wait()
            .await
            .unwrap()
            .everyone
            .unwrap();
        // The instance refuses "private" from bob while crew is not in.
        let refused = cs[1]
            .server_admin()
            .set_overwrite(c, general, 0, everyone, 0, V)
            .wait()
            .await
            .unwrap_err();
        assert_eq!(refused.status, 400, "{refused}");
        let draft = AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(crew)],
            except: vec![],
        };
        let saved = cs[1]
            .server_admin()
            .save_channel(general, over(&cs[1], c, general, chips(draft)).await)
            .wait()
            .await
            .expect("save");
        assert_eq!(saved.stopped, None);
        assert!(!saved.changed, "nobody else changed anything");
        let rows = overwrites_until(&cs[0], c, general, "both", |r| r.len() == 2).await;
        assert_eq!(row(&rows, 0, everyone), Some((0, V)));
        assert_eq!(row(&rows, 0, crew), Some((V, 0)));
    }

    /// The owner has the dialog of #general open, where Kim is let in, and lets crew in; meanwhile bob takes Kim out. The
    /// Save sends nothing and Kim stays out; over the entries as they are now it saves crew alone. A new slow mode needs no
    /// entry and is saved at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn a_save_never_lets_back_in_whom_somebody_else_took_out() {
        let (_host, ps, cs, c, general, mods, high) = managed("access-two").await;
        let kim = UserId(ps[2].user_id);
        let (owner, bob) = (cs[0].server_admin(), cs[1].server_admin());
        let let_in = owner.set_overwrite(c, general, 1, kim.0, V, 0);
        let_in.wait().await.expect("Kim let in");
        let crew = role(&cs[0], c, "crew", V, &[], &[]).await;
        let access = [
            ChipTarget::Role(mods),
            ChipTarget::Role(high),
            ChipTarget::Member(kim),
            ChipTarget::Role(crew),
        ];
        let draft = chips(AccessDraft {
            private: true,
            access: access.to_vec(),
            except: vec![],
        });
        let draft = over(&cs[0], c, general, draft).await;
        assert_eq!(row(&draft.seen, 1, kim.0), Some((V, 0)));

        let take_out = bob.set_overwrite(c, general, 1, kim.0, 0, 0);
        take_out.wait().await.expect("Kim taken out");
        let refused = owner.save_channel(general, draft.clone()).wait().await;
        assert_eq!(refused.unwrap_err().code, "E_ENTRIES_CHANGED");
        let rows = overwrites_until(&cs[0], c, general, "the overwrites", |_| true).await;
        assert_eq!(row(&rows, 1, kim.0), None);
        assert_eq!(row(&rows, 0, crew), None, "nothing was written");

        let name = ChannelDraft {
            fields: Some(ChannelFields {
                name: None,
                topic: None,
                parent: Parent::Keep,
                slowmode: Some(30),
            }),
            ..ChannelDraft::default()
        };
        let saved = owner
            .save_channel(general, name)
            .wait()
            .await
            .expect("save");
        assert_eq!(saved.stopped, None);
        assert!(!saved.changed, "nobody else changed anything");
        assert!(!channel_members(&cs[0], general).await.contains(&kim.0));

        let mut again = draft;
        again.seen = rows;
        if let Some(access) = &mut again.access {
            access
                .access
                .retain(|chip| *chip != ChipTarget::Member(kim));
        }
        let saved = owner
            .save_channel(general, again)
            .wait()
            .await
            .expect("save");
        assert_eq!((saved.stopped, saved.left), (None, vec![]));
        let rows =
            overwrites_until(&cs[0], c, general, "crew", |r| row(r, 0, crew).is_some()).await;
        assert_eq!(row(&rows, 1, kim.0), None);
    }

    /// The write of one entry of a Save: the instance refuses it over another entry than the one it names, a deletion too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn an_entry_is_written_only_over_the_one_it_names() {
        let (_host, ps, cs, c) = people("access-over", &["olof", "kim"]).await;
        let general = channel_named(&cs[0], c, "general").await;
        let (admin, kim) = (cs[0].server_admin(), ps[1].user_id);
        let write = |over: (u32, u32), (allow, deny): (u32, u32)| {
            let entry = OverwriteWrite {
                kind: 1,
                target: kim,
                allow,
                deny,
            };
            admin.write_overwrite(c, general, entry, Some(over)).wait()
        };
        let muted = (0, perm::SEND_MESSAGES);
        write((0, 0), muted).await.expect("over nothing");
        for wanted in [(0, V), (0, 0)] {
            let refused = write((0, 0), wanted).await.unwrap_err();
            assert_eq!((refused.status, refused.code.as_str()), (409, "E_CONFLICT"));
        }
        let rows = overwrites_until(&cs[0], c, general, "the entry", |_| true).await;
        assert_eq!(row(&rows, 1, kim), Some(muted), "nothing was written");
        write(muted, (0, 0)).await.expect("deleted over itself");
        let rows = overwrites_until(&cs[0], c, general, "the entry", |_| true).await;
        assert_eq!(row(&rows, 1, kim), None);
    }

    /// The table of the review of `6dd2e5286`: what a moderator may do to somebody who left, in one Save with "private".
    /// The instance answers 404 to all of it but the removal, and the channel is private whatever it answers.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
    async fn somebody_who_left_does_not_keep_a_channel_open() {
        let (_host, ps, cs, c) = people("access-left", &["olof", "bob", "kim"]).await;
        let (bob, kim) = (UserId(ps[1].user_id), UserId(ps[2].user_id));
        let general = channel_named(&cs[0], c, "general").await;
        let admin = cs[0].server_admin();
        let send = perm::SEND_MESSAGES;
        for user in [bob, kim] {
            admin
                .set_overwrite(c, general, 1, user.0, 0, V | send)
                .wait()
                .await
                .expect("a deny");
        }
        for client in &cs[1..] {
            client.server_admin().leave(c).wait().await.expect("leave");
        }
        wait_for(&cs[0], Duration::from_secs(20), "both gone", |s| {
            s.members.get(&c).is_some_and(|m| m.len() == 1)
        })
        .await;
        // Bob gets access and Kim a new deny: neither is here. Private is saved, and so is everything else.
        let draft = ChannelDraft {
            access: Some(AccessDraft {
                private: true,
                access: vec![ChipTarget::Member(bob)],
                except: vec![ChipTarget::Member(kim)],
            }),
            entries: vec![((1, kim.0), (0, send | perm::ATTACH_FILES))],
            ..ChannelDraft::default()
        };
        let saved = admin
            .save_channel(general, over(&cs[0], c, general, draft).await)
            .wait()
            .await
            .expect("save");
        assert_eq!(saved.stopped, None);
        assert!(!saved.changed, "nobody else changed anything");
        let mut gone = saved.gone;
        gone.sort_by_key(|u| u.0);
        let mut both = vec![bob, kim];
        both.sort_by_key(|u| u.0);
        assert_eq!(gone, both);
        assert_eq!(saved.saved, [Part::Access(ChipTarget::Everyone)]);
        let everyone = admin.load_access(c).wait().await.unwrap().everyone.unwrap();
        let rows = overwrites_until(&cs[0], c, general, "private", |r| {
            row(r, 0, everyone) == Some((0, V))
        })
        .await;
        assert_eq!(row(&rows, 1, kim.0), Some((0, V | send)), "as it was");
        // The chip alone goes and the rest stays, or the entry goes whole.
        let removed = ChannelDraft {
            access: Some(AccessDraft {
                private: true,
                access: vec![],
                except: vec![],
            }),
            entries: vec![((1, kim.0), (0, 0))],
            ..ChannelDraft::default()
        };
        let saved = admin
            .save_channel(general, over(&cs[0], c, general, removed).await)
            .wait()
            .await
            .expect("save");
        assert_eq!((saved.stopped, saved.gone), (None, vec![]));
        let rows = overwrites_until(&cs[0], c, general, "Kim's entry gone", |r| {
            row(r, 1, kim.0).is_none()
        })
        .await;
        assert_eq!(row(&rows, 1, bob.0), Some((0, send)));
    }
}

/// Task 19: the releases channel setting (docs/superpowers/specs/2026-12-06-releases-channel-design.md), against a real
/// dillad that runs its Bot, enabled for the community.
mod releases {
    use dilla_client::features::server_admin::Parent;
    use dilla_client::state::server_admin::{ReleasesAvailability, overwrites_in};
    use dilla_client::testing::host::bot::{cap, enable_bot};

    use super::*;

    async fn owner(tag: &str) -> (Host, Client, CommunityId) {
        let (host, client, c, _alice, _bob) = owner_person(tag).await;
        (host, client, c)
    }

    /// [`owner`], its person (whose device can start again) and a plain member.
    async fn owner_person(tag: &str) -> (Host, Client, CommunityId, Person, Person) {
        let host = tokio::task::spawn_blocking({
            let tag = tag.to_owned();
            move || dilla_client::testing::host::start_bot_host(&tag, "127.0.0.1:0")
        })
        .await
        .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let a = sign_up(&host, &invite, "alice", "alice", tag).await;
        let b = sign_up(&host, &invite, "bob", "bob", tag).await;
        let (host, a, b, c) = tokio::task::spawn_blocking(move || {
            let c = community(&host, &a, "Midgard", &[&b]);
            clear_session(&a);
            clear_session(&b);
            (host, a, b, c)
        })
        .await
        .unwrap();
        let client = start(&a).await;
        enable_bot(&client, c, cap::ANNOUNCEMENTS).await;
        (host, client, CommunityId(c), a, b)
    }

    /// The instance made the channel; the list holds it once the structure is read again (op 54).
    async fn listed(a: &Client, channel: ChannelId) {
        wait_for(a, Duration::from_secs(15), "the channel listed", |s| {
            s.channel(channel).is_some()
        })
        .await;
    }

    fn count(s: &AppState, community: CommunityId) -> usize {
        s.channels
            .iter()
            .filter(|c| c.community_id == community)
            .count()
    }

    /// A client that signs in after releases were turned on knows the channel before any op 54: the composer is closed for
    /// the owner and the channel's notify default is mentions, from the first frame.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_fresh_client_knows_the_releases_channel_without_an_op_54() {
        use dilla_client::features::notify::{KEY_DEFAULT, NotifyMode, effective_notify_mode};
        let (_host, a, c, alice, _bob) = owner_person("releases-fresh").await;
        a.server_admin()
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let channel = a
            .server_admin()
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .expect("the channel");
        a.stop();

        let fresh = start(&alice).await;
        let s = wait_for(&fresh, Duration::from_secs(30), "the setting read", |s| {
            s.server_admin
                .releases
                .get(&c)
                .is_some_and(|r| r.channel == Some(channel))
        })
        .await;
        assert!(
            !s.threads.can_send(channel),
            "the owner's composer is closed"
        );
        let everything =
            std::collections::HashMap::from([(KEY_DEFAULT.to_owned(), "everything".to_owned())]);
        assert_eq!(
            effective_notify_mode(
                &everything,
                channel,
                0,
                Some(c),
                s.threads.releases_channels.contains(&channel)
            ),
            NotifyMode::Mentions
        );
    }

    /// The instance makes the channel without a group; turning releases on opens it, so its group exists (and the Bot can
    /// be proposed in) with nobody opening an empty, read-only channel by hand.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn turning_releases_on_registers_the_channels_group() {
        use dilla_client::state::channels::ChannelGroupState;
        let (_host, a, c) = owner("releases-group").await;
        let admin = a.server_admin();
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let channel = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .expect("the channel");
        wait_for(&a, Duration::from_secs(30), "the group active", |s| {
            s.channel(channel)
                .is_some_and(|ch| ch.group == ChannelGroupState::Active)
        })
        .await;
        // Again: nothing is repeated, the group stays.
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on again");
        let s = a.state().borrow().clone();
        assert_eq!(
            s.channel(channel).map(|ch| ch.group),
            Some(ChannelGroupState::Active)
        );
    }

    /// Ruling R10: turning releases on opens the channel once, from the client that did it. When that open never ran (or
    /// failed), the next read of the setting by a client that manages the channel opens it, so the group is registered
    /// and the Bot can be proposed in without anyone opening the channel by hand. A read once the group is there opens
    /// nothing new.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_managers_read_registers_a_releases_channel_left_without_a_group() {
        use dilla_client::state::channels::ChannelGroupState;
        use dilla_client::testing::host::put_releases_raw;
        let (_host, a, c) = owner("releases-heal").await;
        // The setting goes on without the client's own open: the instance makes the channel with no group.
        put_releases_raw(&a, c, true).await;
        let admin = a.server_admin();
        let channel = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .expect("the channel");
        wait_for(&a, Duration::from_secs(30), "the group active", |s| {
            s.channel(channel)
                .is_some_and(|ch| ch.group == ChannelGroupState::Active)
        })
        .await;
        admin.load_releases(c).wait().await.expect("read again");
        let s = a.state().borrow().clone();
        assert_eq!(
            s.channel(channel).map(|ch| ch.group),
            Some(ChannelGroupState::Active),
            "a second read keeps the group"
        );
    }

    /// The name typed beside the switch is the channel's name once it is on: `set_releases` renames the channel it turned
    /// on (by the id the setting holds), and a name that is already the channel's changes nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn turning_it_on_with_a_name_names_the_channel() {
        let (_host, a, c) = owner("releases-named").await;
        let admin = a.server_admin();
        admin
            .set_releases(c, true, "Release Notes")
            .wait()
            .await
            .expect("on");
        let channel = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .expect("the channel");
        wait_for(&a, Duration::from_secs(15), "the typed name", |s| {
            s.channel(channel)
                .is_some_and(|ch| ch.name == "release-notes")
        })
        .await;
        admin
            .set_releases(c, true, "release-notes")
            .wait()
            .await
            .expect("on again, same name");
        let read = admin.load_releases(c).wait().await.expect("read");
        assert_eq!(read.channel, Some(channel));
        assert_eq!(
            a.state()
                .borrow()
                .channel(channel)
                .map(|ch| ch.name.clone()),
            Some("release-notes".to_owned())
        );
    }

    /// A member without `manage_channels` is refused.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_member_without_manage_channels_cannot_turn_releases_on() {
        let (_host, _a, c, _alice, bob) = owner_person("releases-403").await;
        let b = start(&bob).await;
        let refused = b
            .server_admin()
            .set_releases(c, true, "releases")
            .wait()
            .await
            .unwrap_err();
        assert!(refused.forbidden(), "{refused}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn turning_it_on_creates_the_channel_and_locks_it() {
        let (_host, a, c) = owner("releases-on").await;
        let admin = a.server_admin();
        let before = admin.load_releases(c).wait().await.expect("read");
        assert!(!before.enabled && before.channel.is_none());
        assert_eq!(before.availability, ReleasesAvailability::Available);

        admin
            .set_releases(c, true, "Releases")
            .wait()
            .await
            .expect("on");
        let settings = admin.load_releases(c).wait().await.expect("read");
        assert!(settings.enabled);
        let channel = settings.channel.expect("the channel is chosen");
        wait_for(&a, Duration::from_secs(15), "the composer closed", |s| {
            s.channel(channel).is_some() && !s.threads.can_send(channel)
        })
        .await;

        admin.load_overwrites(c).wait().await.expect("overwrites");
        let s = wait_for(&a, Duration::from_secs(15), "the overwrites", |s| {
            overwrites_in(s, c).is_some()
        })
        .await;
        let rows = overwrites_in(&s, c).expect("read");
        assert!(
            rows.iter()
                .any(|o| o.channel == channel && o.deny & perm::SEND_MESSAGES != 0),
            "@everyone may not send"
        );
        assert!(
            rows.iter()
                .any(|o| o.channel == channel && o.allow & perm::SEND_MESSAGES != 0),
            "the Bot may"
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn turning_it_on_again_reuses_the_marked_channel() {
        let (_host, a, c) = owner("releases-again").await;
        let admin = a.server_admin();
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let first = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .unwrap();
        listed(&a, first).await;
        let before = count(&a.state().borrow(), c);
        admin
            .set_releases(c, false, "releases")
            .wait()
            .await
            .expect("off");
        admin
            .set_releases(c, true, "other-name")
            .wait()
            .await
            .expect("on again");
        let read = admin.load_releases(c).wait().await.expect("read");
        assert_eq!(read.channel, Some(first));
        assert_eq!(count(&a.state().borrow(), c), before, "no second channel");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_deleted_releases_channel_is_made_again() {
        let (_host, a, c) = owner("releases-deleted").await;
        let admin = a.server_admin();
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let first = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .unwrap();
        admin.delete_channel(first).wait().await.expect("delete");
        let read = admin.load_releases(c).wait().await.expect("read");
        assert_eq!(read.channel, None, "a deleted channel reads as none");
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let now = admin.load_releases(c).wait().await.expect("read");
        assert!(now.enabled);
        let made = now.channel.expect("a new channel");
        assert_ne!(made, first);
        listed(&a, made).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn turning_it_off_keeps_the_channel() {
        let (_host, a, c) = owner("releases-off").await;
        let admin = a.server_admin();
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let channel = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .unwrap();
        listed(&a, channel).await;
        admin
            .set_releases(c, false, "releases")
            .wait()
            .await
            .expect("off");
        let settings = admin.load_releases(c).wait().await.expect("read");
        assert!(!settings.enabled);
        assert_eq!(settings.channel, Some(channel), "the channel stays");
        let s = a.state().borrow().clone();
        assert!(s.channel(channel).is_some());
        assert!(!s.threads.can_send(channel), "it stays locked");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_rename_from_the_setting_renames_the_channel() {
        let (_host, a, c) = owner("releases-rename").await;
        let admin = a.server_admin();
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let channel = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .unwrap();
        listed(&a, channel).await;
        admin
            .update_channel(channel, Some("release-notes"), None, Parent::Keep, None)
            .wait()
            .await
            .expect("rename");
        let read = admin.load_releases(c).wait().await.expect("read");
        assert_eq!(read.channel, Some(channel), "the same channel");
        let s = a.state().borrow().clone();
        assert_eq!(s.channel(channel).unwrap().name, "release-notes");
    }

    /// Whether this device's Bot catalog lists `channel` as a Bot channel (what Edit channel's Bot channel switch reads).
    fn bot_channel(s: &AppState, community: CommunityId, channel: ChannelId) -> bool {
        s.bot
            .catalogs
            .get(&community)
            .and_then(|k| k.bot_channels.as_ref())
            .is_some_and(|v| v.contains(&channel))
    }

    /// The instance marks the releases channel as a Bot channel; the device that turned it on lists it so at once, with no
    /// restart and no manual mark. Turning it off leaves the mark (the off path never unmarks), and on again keeps it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn turning_releases_on_shows_the_channel_as_a_bot_channel() {
        let (_host, a, c) = owner("releases-botch").await;
        // The Bot channels were read before the turn-on (enable_bot waits for the catalog), so a stale list is held.
        assert!(
            a.state()
                .borrow()
                .bot
                .catalogs
                .get(&c)
                .is_some_and(|k| k.bot_channels.is_some()),
            "the Bot channels were read"
        );
        let admin = a.server_admin();
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let channel = admin
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .expect("the channel");
        wait_for(&a, Duration::from_secs(15), "a Bot channel", |s| {
            bot_channel(s, c, channel)
        })
        .await;
        admin
            .set_releases(c, false, "releases")
            .wait()
            .await
            .expect("off");
        assert!(
            bot_channel(&a.state().borrow(), c, channel),
            "off leaves it a Bot channel"
        );
        admin
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on again");
        assert!(
            bot_channel(&a.state().borrow(), c, channel),
            "on again keeps it a Bot channel"
        );
    }

    /// Another device of the owner learns of the turn-on only through the instance's notice (op 54): it lists the releases
    /// channel as a Bot channel too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    #[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
    async fn a_second_device_sees_the_releases_channel_as_a_bot_channel() {
        let tag = "releases-botch2";
        let (host, a, c, mut alice, _bob) = owner_person(tag).await;
        let a2 = dilla_client::testing::host::second_device(&host, &mut alice, tag).await;
        // The second device's own read at ready, before the turn-on: what it holds is the old list.
        wait_for(&a2, Duration::from_secs(30), "the Bot channels read", |s| {
            s.bot
                .catalogs
                .get(&c)
                .is_some_and(|k| k.bot_channels.is_some())
        })
        .await;
        a.server_admin()
            .set_releases(c, true, "releases")
            .wait()
            .await
            .expect("on");
        let channel = a
            .server_admin()
            .load_releases(c)
            .wait()
            .await
            .expect("read")
            .channel
            .expect("the channel");
        wait_for(&a2, Duration::from_secs(15), "a Bot channel", |s| {
            bot_channel(s, c, channel)
        })
        .await;
        a2.stop();
    }
}
