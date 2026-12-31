//! Moderation, task 2.1: the Save of a channel's permissions says what it did when it stops half way, holds what would show
//! the channel to somebody new, and lets nothing but a removal happen to somebody who left. The order of the writes is the
//! client's (`features::channel_access`), and the instance's answers are its real-server tests'.

use dilla_client::features::channel_access::{ChannelDraft, ChipTarget, Held};
use dilla_client::features::channel_save::{ChannelSaved, Part};
use dilla_client::features::server_admin::{Tri, perm};
use dilla_client::state::roles::OverwriteSummary;
use dilla_client::state::{AppState, ChannelId, UserId};
use dilla_desktop::router::ServerSection;
use dilla_desktop::screens::server_settings::Body;
use dilla_desktop::screens::server_settings::seam::{AdminCall, TestAdmin};
use dilla_desktop::strings::{t, tf};
use gpui::{Context, TestAppContext, VisualTestContext, Window};

use crate::channel_grid::{CREW, choices, crew_in, grid, has, node, viewer_lacks};
use crate::channels_emoji::{body_of, channel, click_in_dialog, described, fixture, open, refusal};
use crate::frame_app::{field_centre, focused, redraw};
use crate::support::{centre_of, says, tree_now};

const LEFT: [u8; 16] = [0x1e; 16];
const VIEW: u32 = perm::VIEW_CHANNEL;

/// Somebody who is in no member list has an entry in the Lounge.
fn left_in(state: &mut AppState, allow: u32, deny: u32) {
    let id = channel(state, "Lounge");
    let community = state.communities[0].id;
    let rows = state.roles.overwrites.entry(community).or_default();
    rows.entry(id).or_default().push(OverwriteSummary {
        kind: 1,
        target_id: LEFT,
        allow,
        deny,
    });
}

fn shows(vcx: &mut VisualTestContext, text: &str) -> bool {
    described(vcx, text) || says(&tree_now(vcx), text)
}

fn save(vcx: &mut VisualTestContext) {
    click_in_dialog(vcx, "Button", t("admin.channel.save"));
    redraw(vcx);
}

fn sent(test: &TestAdmin) -> Vec<(ChannelId, ChannelDraft)> {
    let calls = test.calls.borrow();
    calls
        .iter()
        .filter_map(|c| match c {
            AdminCall::SaveChannel(channel, draft) => Some((*channel, draft.clone())),
            _ => None,
        })
        .collect()
}

/// Private with crew let in, stopped after the first of the two: the dialog stays and says both halves, and the draft is
/// still there for the next Save.
#[gpui::test]
fn a_save_that_stops_says_what_is_saved_and_what_is_not(cx: &mut TestAppContext) {
    let (view, vcx, test, state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |s| {
            crew_in(s, "Lounge", 0, 0)
        });
    let lounge = channel(&state, "Lounge");
    let body = body_of(&view, vcx);
    let crew = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Role(CREW));
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.open_edit(lounge, window, cx);
            b.access_remove(lounge, "everyone", window, cx);
            b.confirm_private(window, cx);
            b.access_add(lounge, &crew, false, window, cx);
        })
    });
    redraw(vcx);
    let (private, crew) = (
        Part::Access(ChipTarget::Everyone),
        Part::Access(ChipTarget::Role(CREW)),
    );
    let no = || refusal(403, "E_FORBIDDEN");
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        saved: vec![private],
        left: vec![crew],
        stopped: Some((crew, no())),
        open: Some(false),
        ..ChannelSaved::default()
    });
    save(vcx);
    assert!(body.read_with(vcx, |b, _| b.dialog_open()));
    let why = t("chperm.error.forbidden");
    let alert = tree_now(vcx).nodes.into_iter().find(|n| n.role == "Alert");
    let [.., height] = alert
        .expect("read out as it arrives")
        .bounds
        .expect("bounds");
    assert!(height > 30.0, "long words wrap");
    let private_name = t("chperm.part.private");
    let not = |names: &str| tf("chperm.partial.left", &[("names", names)]);
    let done = tf("chperm.partial.saved", &[("names", private_name)]);
    let retry = t("chperm.partial.retry");
    assert!(shows(vcx, &format!("{done} {} {why} {retry}", not("crew"))));
    assert!(!shows(vcx, t("chperm.partial.stillOpen")));

    // The other way round, nothing landed: the moderator hears that the channel is open.
    let both = format!("{private_name}, crew");
    let nothing = |open| ChannelSaved {
        left: vec![private, crew],
        stopped: Some((private, no())),
        open,
        ..ChannelSaved::default()
    };
    *test.channel_saved.borrow_mut() = Some(nothing(Some(true)));
    save(vcx);
    let open = t("chperm.partial.stillOpen");
    assert!(shows(vcx, &format!("{} {why} {open}", not(&both))));
    // "private" is not all saved, and the channel is closed, or nobody could look: not a word of it being open.
    for closed in [Some(false), None] {
        *test.channel_saved.borrow_mut() = Some(nothing(closed));
        save(vcx);
        assert!(!shows(vcx, open));
    }
    // A Save that sent nothing leaves the channel as it was read.
    test.fail.set(true);
    save(vcx);
    assert!(shows(vcx, open));
    test.fail.set(false);

    save(vcx);
    assert!(!body.read_with(vcx, |b, _| b.dialog_open()));
    let sent = sent(&test);
    assert_eq!(sent.len(), 6);
    assert!(sent.iter().all(|s| *s == sent[0]), "the same draft again");
}

/// The dialog is longer than the window and stays where it was scrolled to: why the Save stopped stands over the footer, in
/// sight.
#[gpui::test]
fn why_a_save_stopped_is_in_sight(cx: &mut TestAppContext) {
    let (_view, _body, vcx, test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, 0)
    });
    click_in_dialog(vcx, "RadioButton", &format!("Deny, {}", t("perm.speak")));
    vcx.simulate_resize(gpui::size(gpui::px(900.0), gpui::px(700.0)));
    redraw(vcx);
    test.fail.set(true);
    save(vcx);
    let tree = tree_now(vcx);
    let bounds = |role: &str, name: Option<&str>| {
        let node = tree
            .nodes
            .iter()
            .rfind(|n| n.role == role && name.is_none_or(|name| n.name() == Some(name)));
        node.and_then(|n| n.bounds).expect(role)
    };
    let [_, y, _, height] = bounds("Alert", None);
    let [_, button, _, _] = bounds("Button", Some(t("admin.channel.save")));
    assert!(y > 0.0 && y + height <= button, "{y} + {height}, {button}");
}

/// The new name, the history and the permissions are one Save (the client puts them in order), and each part that is not
/// saved is named.
#[gpui::test]
fn the_fields_and_the_permissions_are_one_save(cx: &mut TestAppContext) {
    let (_view, _body, vcx, test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, 0)
    });
    click_in_dialog(vcx, "RadioButton", &format!("Deny, {}", t("perm.speak")));
    let (x, y) = field_centre(vcx, t("admin.channel.name"));
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.simulate_input("x");
    redraw(vcx);
    let crew = Part::Access(ChipTarget::Role(CREW));
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        saved: vec![crew],
        left: vec![Part::Fields],
        stopped: Some((Part::Fields, refusal(0, "E_NETWORK"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    assert_eq!(test.calls.borrow().len(), 1);
    let sent = sent(&test);
    assert!(sent[0].1.fields.as_ref().is_some_and(|f| f.name.is_some()));
    assert_eq!(sent[0].1.entries.len(), 1);
    let (fields, code) = (t("chperm.part.fields"), [("code", "E_NETWORK")]);
    let words = [
        tf("chperm.partial.saved", &[("names", "crew")]),
        tf("chperm.partial.left", &[("names", fields)]),
        tf("admin.channel.error.other", &code),
        t("chperm.partial.retry").to_owned(),
    ];
    assert!(shows(vcx, &words.join(" ")));
}

/// Somebody else took Kim out of a private channel while this dialog was open, with crew just let in.
fn kim_taken_out(
    cx: &mut TestAppContext,
) -> (
    gpui::Entity<dilla_desktop::screens::server_settings::Body>,
    &mut VisualTestContext,
    std::rc::Rc<TestAdmin>,
    ChannelId,
    UserId,
) {
    let kim_in = |s: &mut AppState, kim: bool| {
        let community = s.communities[0].id;
        let user = s.members[&community][1].user_id;
        let lounge = channel(s, "Lounge");
        crew_in(s, "Lounge", 0, 0);
        let everyone = s.roles.access_of(community).everyone_id.unwrap();
        let rows = s.roles.overwrites.entry(community).or_default();
        let rows = rows.entry(lounge).or_default();
        rows.clear();
        let row = |kind, target_id, allow, deny| OverwriteSummary {
            kind,
            target_id,
            allow,
            deny,
        };
        rows.push(row(0, everyone, 0, VIEW));
        if kim {
            rows.push(row(1, user.0, VIEW, 0));
        }
        (lounge, user)
    };
    let (view, vcx, test, state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |s| {
            kim_in(s, true);
        });
    let body = body_of(&view, vcx);
    let mut now = (*state).clone();
    let (lounge, kim) = kim_in(&mut now, false);
    let crew = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Role(CREW));
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.open_edit(lounge, window, cx);
            b.access_add(lounge, &crew, false, window, cx);
        });
        view.update(cx, |v, cx| v.set_state(std::sync::Arc::new(now), cx));
    });
    redraw(vcx);
    (body, vcx, test, lounge, kim)
}

/// The Save carries the entries the draft was made over, so the client can tell. It says so, and "Show the changes" shows the
/// channel as it is now: Kim is out, crew is still to be let in, and the next Save is made over that.
#[gpui::test]
fn a_change_by_somebody_else_is_shown_before_a_save(cx: &mut TestAppContext) {
    let (body, vcx, test, _, kim) = kim_taken_out(cx);
    let entries = |draft: &ChannelDraft| -> Vec<_> {
        draft.seen.iter().map(|o| (o.kind, o.target)).collect()
    };
    let crew = Part::Access(ChipTarget::Role(CREW));
    let changed = || ChannelSaved {
        left: vec![crew],
        stopped: Some((crew, refusal(0, "E_ENTRIES_CHANGED"))),
        ..ChannelSaved::default()
    };
    *test.channel_saved.borrow_mut() = Some(changed());
    save(vcx);
    let first = sent(&test)[0].1.clone();
    assert!(entries(&first).contains(&(1, kim.0)), "as the draft saw it");
    assert!(shows(vcx, t("chperm.error.changed")));
    assert!(has(vcx, "Button", t("chperm.changed.show")));

    // It can't be read: the way there stays.
    test.fail.set(true);
    click_in_dialog(vcx, "Button", t("chperm.changed.show"));
    redraw(vcx);
    assert!(shows(vcx, t("chperm.error.unread")));
    test.fail.set(false);

    click_in_dialog(vcx, "Button", t("chperm.changed.show"));
    redraw(vcx);
    assert!(!has(vcx, "Button", t("chperm.changed.show")));
    assert!(!shows(vcx, t("chperm.error.changed")));
    let name = focused(vcx).expect("the focus does not go with the button");
    assert_eq!(name.1, t("admin.channel.name"));
    let access = body.read_with(vcx, |b, _| b.access_draft()).unwrap();
    assert_eq!(access.access, [ChipTarget::Role(CREW)]);

    save(vcx);
    let next = sent(&test).last().unwrap().1.clone();
    assert!(!entries(&next).contains(&(1, kim.0)));
    assert_eq!(next.access, Some(access));
    assert!(!body.read_with(vcx, |b, _| b.dialog_open()));
}

/// "Private" was chosen, and meanwhile somebody gave `@everyone`'s entry a right that this moderator does not hold: the
/// instance would refuse it. The dialog says that it is not kept, before anything more is sent.
#[gpui::test]
fn a_restriction_that_is_not_kept_is_named(cx: &mut TestAppContext) {
    let set = |s: &mut AppState, moved: bool| {
        crew_in(s, "Lounge", 0, 0);
        viewer_lacks(s, perm::MOVE_MEMBERS);
        let (community, lounge) = (s.communities[0].id, channel(s, "Lounge"));
        let me = s.account.user_id.unwrap();
        for m in s.members.get_mut(&community).unwrap() {
            if m.user_id == me {
                m.role_ids.push(CREW); // the way in that is left once the channel is private
            }
        }
        let everyone = s.roles.access_of(community).everyone_id.unwrap();
        if moved {
            let rows = s.roles.overwrites.entry(community).or_default();
            rows.entry(lounge).or_default().push(OverwriteSummary {
                kind: 0,
                target_id: everyone,
                allow: 0,
                deny: perm::MOVE_MEMBERS,
            });
        }
    };
    let (view, vcx, test, state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |_| {});
    let body = body_of(&view, vcx);
    let state_with = |moved| {
        let mut s = (*state).clone();
        set(&mut s, moved);
        std::sync::Arc::new(s)
    };
    let lounge = channel(&state, "Lounge");
    let crew_key = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Role(CREW));
    vcx.update(|_, cx| view.update(cx, |v, cx| v.set_state(state_with(false), cx)));
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.open_edit(lounge, window, cx);
            b.access_remove(lounge, "everyone", window, cx);
            b.confirm_private(window, cx);
            b.access_add(lounge, &crew_key, false, window, cx);
        });
        view.update(cx, |v, cx| v.set_state(state_with(true), cx));
    });
    redraw(vcx);
    let private = Part::Access(ChipTarget::Everyone);
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        left: vec![private],
        stopped: Some((private, refusal(409, "E_ENTRIES_CHANGED"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    assert!(sent(&test)[0].1.access.as_ref().unwrap().private);
    click_in_dialog(vcx, "Button", t("chperm.changed.show"));
    redraw(vcx);
    let line = tf(
        "chperm.changed.notKept",
        &[("chips", t("chperm.part.private"))],
    );
    assert!(shows(vcx, &line));
    assert_eq!(sent(&test).len(), 1, "seen first");
    let access = body.read_with(vcx, |b, _| b.access_draft()).unwrap();
    assert!(!access.private, "what the dialog shows is what Save sends");

    // It stands there through a Save that stops.
    let crew = Part::Access(ChipTarget::Role(CREW));
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        left: vec![crew],
        stopped: Some((crew, refusal(0, "E_NETWORK"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    assert!(shows(vcx, &line));
}

/// The dialog of the Lounge, private, over `with`, once "open to everyone" or "private" was chosen in it by `choose`, the state
/// became `then`, and "Show the changes" was pressed.
fn shown_again(
    cx: &mut TestAppContext,
    with: impl Fn(&mut AppState),
    choose: impl FnOnce(&mut Body, ChannelId, &mut Window, &mut Context<Body>),
    then: impl Fn(&mut AppState),
) -> (&mut VisualTestContext, std::rc::Rc<TestAdmin>) {
    let (view, vcx, test, state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |s| {
            with(s);
        });
    let body = body_of(&view, vcx);
    let lounge = channel(&state, "Lounge");
    let mut now = (*state).clone();
    then(&mut now);
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.open_edit(lounge, window, cx);
            choose(b, lounge, window, cx);
        });
        view.update(cx, |v, cx| v.set_state(std::sync::Arc::new(now), cx));
    });
    redraw(vcx);
    let part = Part::Access(ChipTarget::Everyone);
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        left: vec![part],
        stopped: Some((part, refusal(0, "E_ENTRIES_CHANGED"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    click_in_dialog(vcx, "Button", t("chperm.changed.show"));
    redraw(vcx);
    (vcx, test)
}

/// The channel is opened to everyone but crew, and crew is deleted meanwhile. Whoever had it is still in the server, so the
/// dialog says that nothing keeps them out, by the name that the role had, before anything more is sent.
#[gpui::test]
fn an_exception_that_went_with_its_role_is_named(cx: &mut TestAppContext) {
    let crew = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Role(CREW));
    let (vcx, test) = shown_again(
        cx,
        |s| {
            crew_in(s, "Lounge", 0, VIEW);
        },
        |b, lounge, window, cx| {
            b.access_remove(lounge, &crew, window, cx);
            b.access_add(lounge, &crew, true, window, cx);
            b.perm_set(
                lounge,
                (0, CREW),
                perm::SEND_MESSAGES,
                Tri::Deny,
                window,
                cx,
            );
        },
        |s| {
            let (community, lounge) = (s.communities[0].id, channel(s, "Lounge"));
            let roles = s.server_admin.roles.get_mut(&community).unwrap();
            roles.retain(|r| r.id != CREW);
            let rows = s.roles.overwrites.get_mut(&community).unwrap();
            rows.get_mut(&lounge)
                .unwrap()
                .retain(|o| o.target_id != CREW);
        },
    );
    assert!(shows(
        vcx,
        &tf("chperm.changed.roleGone", &[("role", "crew")])
    ));
    assert_eq!(sent(&test).len(), 1, "seen first");
}

/// "Private" and a right of everyone were both lost with one entry: both are named.
#[gpui::test]
fn a_lost_right_of_everyone_is_named_beside_private(cx: &mut TestAppContext) {
    let everyone = |s: &AppState| s.roles.access_of(s.communities[0].id).everyone_id.unwrap();
    let id = std::cell::Cell::new([0; 16]);
    let (vcx, _) = shown_again(
        cx,
        |s| {
            crew_in(s, "Lounge", 0, 0);
            viewer_lacks(s, perm::MOVE_MEMBERS);
            let (community, me) = (s.communities[0].id, s.account.user_id.unwrap());
            let members = s.members.get_mut(&community).unwrap();
            for m in members.iter_mut().filter(|m| m.user_id == me) {
                m.role_ids.push(CREW);
            }
            id.set(everyone(s));
        },
        |b, lounge, window, cx| {
            b.access_remove(lounge, "everyone", window, cx);
            b.confirm_private(window, cx);
            let crew = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Role(CREW));
            b.access_add(lounge, &crew, false, window, cx);
            b.perm_set(lounge, (0, id.get()), perm::SPEAK, Tri::Deny, window, cx);
        },
        |s| {
            let (community, lounge) = (s.communities[0].id, channel(s, "Lounge"));
            let rows = s.roles.overwrites.entry(community).or_default();
            rows.entry(lounge).or_default().push(OverwriteSummary {
                kind: 0,
                target_id: id.get(),
                allow: 0,
                deny: perm::MOVE_MEMBERS,
            });
        },
    );
    let names = [t("chperm.part.private"), t("chperm.access.everyone")].join(", ");
    assert!(shows(
        vcx,
        &tf("chperm.changed.notKept", &[("chips", &names)])
    ));
}

/// Everything was written, and the entries are not as it left them: the dialog stays, says both, and shows the way on.
#[gpui::test]
fn a_change_seen_after_a_save_is_told(cx: &mut TestAppContext) {
    let (body, vcx, test, _, _) = kim_taken_out(cx);
    let crew = Part::Access(ChipTarget::Role(CREW));
    let changed = |stopped| ChannelSaved {
        saved: vec![crew],
        stopped,
        changed: true,
        ..ChannelSaved::default()
    };
    let (saved, meanwhile) = (
        tf("chperm.partial.saved", &[("names", "crew")]),
        t("chperm.error.changed"),
    );
    *test.channel_saved.borrow_mut() = Some(changed(None));
    save(vcx);
    assert!(shows(vcx, &format!("{saved} {meanwhile}")));
    assert!(body.read_with(vcx, |b, _| b.dialog_open()));
    // Something else stopped it too.
    let why = refusal(403, "E_FORBIDDEN");
    *test.channel_saved.borrow_mut() = Some(changed(Some((Part::History, why))));
    save(vcx);
    let refused = t("admin.channel.error.forbidden");
    assert!(shows(vcx, &format!("{saved} {refused} {meanwhile}")));
    click_in_dialog(vcx, "Button", t("chperm.changed.show"));
    redraw(vcx);
    assert!(!shows(vcx, meanwhile));
}

/// What is saved already is named, and not that Save would try the rest: it would be refused over the old entries.
#[gpui::test]
fn a_change_in_the_middle_of_a_save_is_told(cx: &mut TestAppContext) {
    let (_body, vcx, test, _, _) = kim_taken_out(cx);
    let crew = Part::Access(ChipTarget::Role(CREW));
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        saved: vec![crew],
        stopped: Some((crew, refusal(409, "E_ENTRIES_CHANGED"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    let saved = tf("chperm.partial.saved", &[("names", "crew")]);
    assert!(shows(
        vcx,
        &format!("{saved} {}", t("chperm.error.changed"))
    ));
    assert!(has(vcx, "Button", t("chperm.changed.show")));
}

/// The state moves under an open dialog. A draft that ends where it began, with a new name, saves the name alone: Kim is not
/// let back in by it.
#[gpui::test]
fn a_new_name_never_carries_old_permissions(cx: &mut TestAppContext) {
    let (body, vcx, test, lounge, _) = kim_taken_out(cx);
    let crew = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Role(CREW));
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| b.access_remove(lounge, &crew, window, cx));
    });
    let (x, y) = field_centre(vcx, t("admin.channel.name"));
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.simulate_input("x");
    redraw(vcx);
    save(vcx);
    let sent = sent(&test);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].1.fields.is_some());
    assert!(!sent[0].1.sets_permissions());
}

/// After a stop the next Save starts from what the client says was saved.
#[gpui::test]
fn a_save_after_a_stop_starts_from_what_was_saved(cx: &mut TestAppContext) {
    let (_body, vcx, test, lounge, _) = kim_taken_out(cx);
    let crew = Part::Access(ChipTarget::Role(CREW));
    let entry = dilla_client::state::server_admin::Overwrite {
        channel: lounge,
        kind: 0,
        target: CREW,
        allow: 0,
        deny: perm::SPEAK,
    };
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        left: vec![crew],
        stopped: Some((crew, refusal(403, "E_FORBIDDEN"))),
        entries: Some(vec![entry]),
        ..ChannelSaved::default()
    });
    save(vcx);
    save(vcx);
    assert_eq!(sent(&test)[1].1.seen, [entry]);
}

/// Who is in the server could not be read: nothing was saved, and it says why.
#[gpui::test]
fn members_that_cannot_be_read_are_the_reason(cx: &mut TestAppContext) {
    let (_body, vcx, test, _, _) = kim_taken_out(cx);
    let crew = Part::Access(ChipTarget::Role(CREW));
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        left: vec![crew],
        stopped: Some((crew, refusal(0, "E_MEMBERS_UNREAD"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    assert!(shows(vcx, t("chperm.error.members")));
}

/// The answer was lost and the channel could not be read again: neither "saved" nor "not saved", and nothing of the channel
/// being open or not.
#[gpui::test]
fn a_lost_answer_is_not_told_as_not_saved(cx: &mut TestAppContext) {
    let (view, vcx, test, state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |_| {});
    let lounge = channel(&state, "Lounge");
    let body = body_of(&view, vcx);
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.open_edit(lounge, window, cx);
            b.access_remove(lounge, "everyone", window, cx);
            b.confirm_private(window, cx);
        })
    });
    redraw(vcx);
    let private = Part::Access(ChipTarget::Everyone);
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        unknown: Some(private),
        stopped: Some((private, refusal(0, "E_OUTCOME_UNKNOWN"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    let names = [("names", t("chperm.part.private"))];
    assert!(shows(vcx, &tf("chperm.partial.unknown", &names)));
    assert!(!shows(vcx, "Not saved") && !shows(vcx, "E_OUTCOME_UNKNOWN"));
    assert!(!shows(vcx, t("chperm.partial.stillOpen")));
    assert!(body.read_with(vcx, |b, _| b.dialog_open()));
}

/// Somebody who left while the dialog was open: the rest is saved, and nothing of theirs is tried again.
#[gpui::test]
fn a_person_who_is_gone_does_not_stop_the_rest(cx: &mut TestAppContext) {
    let (_view, body, vcx, test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, 0)
    });
    let state = fixture("channel-permissions-b");
    let kim = state.members[&state.communities[0].id][1].user_id;
    let key = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Member(kim));
    let lounge = channel(&state, "Lounge");
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| b.access_add(lounge, &key, true, window, cx));
    });
    click_in_dialog(vcx, "RadioButton", &format!("Deny, {}", t("perm.speak")));
    redraw(vcx);
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        saved: vec![Part::Access(ChipTarget::Role(CREW))],
        gone: vec![kim],
        ..ChannelSaved::default()
    });
    save(vcx);
    assert!(shows(vcx, "No longer here, so nothing was saved for them"));
    assert!(shows(vcx, t("chperm.partial.rest")));
    save(vcx);
    assert!(!body.read_with(vcx, |b, _| b.dialog_open()));
    assert_eq!(sent(&test).len(), 1, "nothing was left to save");
}

/// Their entry and their chip have words and no id; no choice of theirs can be changed; Remove takes the chip too, so
/// the Save does not write what the instance answers 404.
#[gpui::test]
fn somebody_who_left_can_only_be_removed(cx: &mut TestAppContext) {
    let (_view, _body, vcx, test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, 0);
        left_in(s, 0, VIEW | perm::SPEAK);
    });
    let name = t("chperm.left.name");
    let entry = format!("{name} {}", t("chperm.member"));
    assert!(has(vcx, "Button", &entry), "the entry");
    let chip = format!("{name}, {}", t("chperm.remove"));
    assert!(has(vcx, "Button", &chip), "the chip under Except");
    click_in_dialog(vcx, "Button", &entry);
    redraw(vcx);
    assert!(described(vcx, t("chperm.left.locked")));
    let speak = format!("Allow, {}", t("perm.speak"));
    assert!(node(vcx, "RadioButton", &speak).unwrap().disabled);
    let before = choices(vcx, t("perm.speak"));
    click_in_dialog(vcx, "RadioButton", &speak);
    redraw(vcx);
    assert_eq!(choices(vcx, t("perm.speak")), before);

    // Their entry is the last, and so is its Remove.
    let tree = tree_now(vcx);
    let removes = tree
        .nodes
        .iter()
        .filter(|n| n.role == "Button" && n.name() == Some(t("chperm.remove")));
    let last = removes
        .max_by(|a, b| centre_of(a).1.total_cmp(&centre_of(b).1))
        .expect("Remove");
    let (x, y) = centre_of(last);
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    redraw(vcx);
    assert!(!has(vcx, "Button", &entry) && !has(vcx, "Button", &chip));
    save(vcx);
    let sent = sent(&test);
    assert_eq!(sent[0].1.entries, [((1, LEFT), (0, 0))]);
    let access = sent[0].1.access.clone().expect("the chips changed too");
    assert!(!access.except.contains(&ChipTarget::Member(UserId(LEFT))));
}

/// Taken out of Except alone, their other denies stay for the day they come back.
#[gpui::test]
fn the_chip_of_somebody_who_left_goes_by_itself(cx: &mut TestAppContext) {
    let (_view, _body, vcx, test) = grid(cx, "channel-permissions-b", "Lounge", |s| {
        crew_in(s, "Lounge", 0, 0);
        left_in(s, 0, VIEW | perm::SPEAK);
    });
    let name = t("chperm.left.name");
    // The chip's own ×, at its right edge: the rest of a chip is no button to the mouse.
    let chip = node(vcx, "Button", &format!("{name}, {}", t("chperm.remove"))).expect("the chip");
    let [x, y, w, h] = chip.bounds.expect("bounds");
    vcx.simulate_click(
        gpui::point(
            gpui::px((x + w) as f32 - 15.0),
            gpui::px((y + h / 2.0) as f32),
        ),
        gpui::Modifiers::none(),
    );
    redraw(vcx);
    assert!(has(
        vcx,
        "Button",
        &format!("{name} {}", t("chperm.member"))
    ));
    save(vcx);
    let sent = sent(&test);
    assert_eq!(sent[0].1.entries, []);
    assert_eq!(sent[0].1.access.as_ref().unwrap().except, []);
}

/// The viewer would see the channel only through crew, and somebody in crew can't see it now: said over a Save that is
/// off.
#[gpui::test]
fn a_way_in_that_shows_somebody_new_is_held(cx: &mut TestAppContext) {
    let (view, vcx, test, state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |s| {
            crew_in(s, "Lounge", 0, 0);
            viewer_lacks(s, 0);
            let community = s.communities[0].id;
            let me = s.account.user_id.unwrap();
            let members = s.members.get_mut(&community).unwrap();
            let kim = members
                .iter()
                .map(|m| m.user_id)
                .find(|u| *u != me && *u != s.communities[0].owner);
            for m in members
                .iter_mut()
                .filter(|m| m.user_id == me || Some(m.user_id) == kim)
            {
                m.role_ids.push(CREW);
            }
            // Kim is out by name of a role below crew.
            let low = [0xc0; 16];
            let roles = s.server_admin.roles.get_mut(&community).unwrap();
            roles.push(dilla_client::state::server_admin::AdminRole {
                id: low,
                name: "low".into(),
                position: 1,
                allow: 0,
                deny: 0,
            });
            for role in roles.iter_mut() {
                role.position = match role.id {
                    CREW => 2,
                    id if id == low => 1,
                    _ => role.position,
                };
            }
            let members = s.members.get_mut(&community).unwrap();
            if let Some(m) = members.iter_mut().find(|m| Some(m.user_id) == kim) {
                m.role_ids.push(low);
            }
            let lounge = channel(s, "Lounge");
            let rows = s.roles.overwrites.get_mut(&community).unwrap();
            rows.get_mut(&lounge).unwrap().push(OverwriteSummary {
                kind: 0,
                target_id: low,
                allow: 0,
                deny: VIEW,
            });
        });
    let lounge = channel(&state, "Lounge");
    let body = body_of(&view, vcx);
    let crew = dilla_desktop::screens::access_chips::chip_key(ChipTarget::Role(CREW));
    vcx.update(|window, cx| {
        body.update(cx, |b, cx| {
            b.open_edit(lounge, window, cx);
            b.access_remove(lounge, "everyone", window, cx);
            b.confirm_private(window, cx);
            b.access_add(lounge, &crew, false, window, cx);
        })
    });
    redraw(vcx);
    assert_eq!(
        body.read_with(vcx, |b, _| b.access_held(lounge)),
        Some(Held::ShowsNew)
    );
    let button = node(vcx, "Button", t("admin.channel.save")).expect("Save");
    assert!(button.disabled);
    assert!(test.calls.borrow().is_empty());
}

/// The Lounge's edit dialog is open while somebody else gives it a new topic, slow mode and category, and a "x" is typed at the
/// end of its name.
fn told_anew(cx: &mut TestAppContext) -> (&mut VisualTestContext, std::rc::Rc<TestAdmin>) {
    let (view, vcx, test, state) =
        open(cx, "channel-permissions-b", ServerSection::Channels, |_| {});
    let body = body_of(&view, vcx);
    let general = channel(&state, "general");
    vcx.update(|window, cx| body.update(cx, |b, cx| b.open_edit(general, window, cx)));
    let mut now = (*state).clone();
    let community = now.communities[0].id;
    let category = now.channels.iter().find(|c| c.kind == 2).map(|c| c.id);
    let c = now.channels.iter_mut().find(|c| c.id == general).unwrap();
    assert_eq!(c.community_id, community);
    c.topic = "new here".to_owned();
    c.slowmode += 30;
    c.parent_id = c.parent_id.xor(category);
    vcx.update(|_, cx| {
        view.update(cx, |v, cx| v.set_state(std::sync::Arc::new(now), cx));
    });
    redraw(vcx);
    let (x, y) = field_centre(vcx, t("admin.channel.name"));
    vcx.simulate_click(
        gpui::point(gpui::px(x), gpui::px(y)),
        gpui::Modifiers::none(),
    );
    vcx.simulate_input("x");
    redraw(vcx);
    (vcx, test)
}

/// Only what this person changed is sent: the topic somebody else wrote meanwhile stays, and so do the rest.
#[gpui::test]
fn fields_that_were_not_touched_are_not_sent(cx: &mut TestAppContext) {
    let (vcx, test) = told_anew(cx);
    save(vcx);
    let fields = sent(&test)[0].1.fields.clone().expect("the name");
    assert!(fields.name.is_some());
    assert_eq!((fields.topic, fields.slowmode), (None, None));
    assert_eq!(
        fields.parent,
        dilla_client::features::server_admin::Parent::Keep
    );
}

/// The name was saved before the Save stopped: the next one does not send it again, over what somebody else may have
/// written since.
#[gpui::test]
fn fields_that_were_saved_are_not_sent_again(cx: &mut TestAppContext) {
    let (vcx, test) = told_anew(cx);
    let part = Part::History;
    *test.channel_saved.borrow_mut() = Some(ChannelSaved {
        saved: vec![Part::Fields],
        left: vec![part],
        stopped: Some((part, refusal(0, "E_NETWORK"))),
        ..ChannelSaved::default()
    });
    save(vcx);
    save(vcx);
    assert_eq!(sent(&test).len(), 1, "nothing is left to save");
}
