//! The queue's states and its list.

use dilla_client::features::reports::{ReportPage, ReportStatus, Reporter};
use dilla_client::state::UserId;
use gpui::TestAppContext;

use crate::support::*;

#[gpui::test]
fn the_queue_loads_fails_and_is_empty(cx: &mut TestAppContext) {
    let mut p = page(cx, Fake::default());
    assert!(p.says("Loading reports…"), "q01");
    assert_eq!(*p.desk.asked.borrow(), [(100, None)]);
    drop(p);
}

#[gpui::test]
fn a_queue_that_did_not_load_is_asked_for_again(cx: &mut TestAppContext) {
    let mut p = page(cx, with_page(Err(failed(0, "E_NETWORK"))));
    assert!(p.says("Could not load the reports"), "q03");
    assert!(p.says("Dilla could not get them from the host."));
    p.answer_next(whole(Vec::new()));
    p.click("Button", "Try again");
    assert_eq!(p.desk.asked.borrow().len(), 2);
    assert!(p.says("No reports"), "q02");
    assert!(p.says("There is nothing to show here."));
    assert!(!p.says("Could not load"));
}

#[gpui::test]
fn someone_who_is_no_host_admin_any_more_is_told(cx: &mut TestAppContext) {
    let fake = with_page(whole(vec![report(1, "stay home")]));
    let mut p = page(cx, all_shown(fake, 1));
    assert!(p.says("stay home"));
    p.open("Reporter1");
    // The host refused, and the client took the flag back.
    p.state(|s| {
        s.reports.host_admin = false;
        s.reports.refused = true;
    });
    assert!(p.says("You cannot read reports"), "q04");
    assert!(p.says("The host says you are no longer one of them."));
    assert!(!p.says("stay home"), "nothing of a report is left");
    assert!(!p.says("Reporter1"));
    assert!(p.has("Tab", "Host"), "the side stays while the page shows");
    // Leaving the page takes the side with it.
    p.click("Tab", "You");
    assert!(!p.has("Tab", "Host"));
    assert!(!p.says("You cannot read reports"));
}

#[gpui::test]
fn a_flag_that_goes_without_a_refusal_ends_the_page_at_once(cx: &mut TestAppContext) {
    let mut p = page(cx, with_page(whole(vec![report(1, "stay home")])));
    p.state(|s| s.reports.host_admin = false);
    assert!(!p.has("Tab", "Host"));
    assert!(!p.says("stay home"));
}

fn mixed() -> Fake {
    with_page(whole(vec![
        report(1, "one"),
        with_status(report(2, "two"), ReportStatus::Resolved),
        with_status(report(3, "three"), ReportStatus::Dismissed),
        report(4, "four"),
        with_status(report(5, "five"), ReportStatus::Other),
    ]))
}

#[gpui::test]
fn the_filter_works_on_what_is_loaded(cx: &mut TestAppContext) {
    let mut p = page(cx, mixed());
    assert_eq!(p.who(), ["Reporter1", "Reporter4"], "open ones first");
    assert!(p.has("RadioButton", "Open, 2"));
    p.click("RadioButton", "Resolved");
    assert_eq!(p.who(), ["Reporter2"]);
    assert!(p.rows()[0].contains(", resolved, "));
    p.press("right");
    assert_eq!(p.who(), ["Reporter3"]);
    assert_eq!(
        p.focused(),
        ("RadioButton".into(), "Dismissed".into()),
        "the arrows move in the filter"
    );
    p.press("right");
    assert_eq!(
        p.who().len(),
        5,
        "all of them, a status of a later host too"
    );
    assert_eq!(p.desk.asked.borrow().len(), 1, "nothing is asked for it");
}

#[gpui::test]
fn a_filter_with_nothing_in_it_says_so(cx: &mut TestAppContext) {
    let closed = with_status(report(1, "one"), ReportStatus::Resolved);
    let mut p = page(cx, with_page(whole(vec![closed])));
    assert!(p.says("No open reports."));
    assert!(p.has("RadioButton", "Open, 0"));
    p.click("RadioButton", "Dismissed");
    assert!(p.says("No dismissed reports."));
}

#[gpui::test]
fn arrows_move_and_enter_opens_with_focus_on_the_heading(cx: &mut TestAppContext) {
    let mut p = page(cx, mixed());
    p.click("RadioButton", "All");
    p.press("tab");
    assert!(p.focused().1.starts_with("Reporter1"), "one stop");
    p.press("down");
    p.press("down");
    assert!(p.focused().1.starts_with("Reporter3"));
    p.press("end");
    assert!(p.focused().1.starts_with("Reporter5"));
    p.press("home");
    p.press("down");
    assert!(!p.says("Opened report"), "moving opens nothing");
    p.press("enter");
    let (role, name) = p.focused();
    assert_eq!(role, "Heading");
    assert_eq!(name, "Report of 25 Dec 2026, 11:58, resolved");
    p.press("escape");
    assert!(!p.says("Opened report"));
    assert!(p.focused().1.starts_with("Reporter2"), "back on its row");
}

#[gpui::test]
fn load_more_focuses_the_first_new_row(cx: &mut TestAppContext) {
    let first = ReportPage {
        more: true,
        ..whole(vec![report(1, "one"), report(2, "two")]).unwrap()
    };
    let mut p = page(cx, with_page(Ok(first)));
    assert!(p.says("The newest 2 reports."));
    p.answer_next(Ok(ReportPage {
        from_start: false,
        // One that was loaded before comes a second time.
        ..whole(vec![report(2, "two"), report(3, "three")]).unwrap()
    }));
    p.click("Button", "Load more");
    assert_eq!(p.desk.asked.borrow()[1], (100, Some(id(2))));
    assert_eq!(p.who(), ["Reporter1", "Reporter2", "Reporter3"]);
    assert!(p.focused().1.starts_with("Reporter3"));
    assert!(!p.has("Button", "Load more"));
}

#[gpui::test]
fn the_list_says_how_many_it_can_show(cx: &mut TestAppContext) {
    let first = ReportPage {
        more: true,
        cap: 3,
        ..whole(vec![report(1, "one"), report(2, "two")]).unwrap()
    };
    let mut p = page(cx, with_page(Ok(first)));
    p.answer_next(Ok(ReportPage {
        cap: 3,
        ..whole(vec![report(1, "one"), report(2, "two"), report(3, "three")]).unwrap()
    }));
    p.click("Button", "Load more");
    // An older host knows no page: more is asked for from the start.
    assert_eq!(p.desk.asked.borrow()[1], (102, None));
    assert!(p.says("Dilla shows the newest 3 reports."));
    assert!(p.focused().1.starts_with("Reporter3"));
}

#[gpui::test]
fn a_page_that_did_not_come_keeps_the_list(cx: &mut TestAppContext) {
    let first = ReportPage {
        more: true,
        ..whole(vec![report(1, "one")]).unwrap()
    };
    let mut p = page(cx, with_page(Ok(first)));
    p.answer_next(Err(failed(0, "E_NETWORK")));
    p.click("Button", "Load more");
    assert!(p.says("Could not load more. Try again."));
    assert_eq!(p.who(), ["Reporter1"]);
    assert!(p.has("Button", "Load more"));
}

#[gpui::test]
fn a_row_says_who_when_and_what(cx: &mut TestAppContext) {
    let mut long_ago = with_preview(
        with_files(
            report(2, "look"),
            &[("a.png", "image/png", 9), ("b.txt", "text/plain", 9)],
        ),
        "Raids",
    );
    long_ago.created = NOW - 4 * 86_400;
    let mut older = report(3, "old");
    older.created = NOW - 30 * 86_400;
    let mut unread = report(4, "");
    unread.message = None;
    let first = report(1, "nobody\nasked\u{202e} you");
    let fake = with_page(whole(vec![first, long_ago, older, unread]));
    let mut p = page(cx, all_shown(fake, 3));
    assert_eq!(
        p.rows(),
        [
            "Reporter1, Today 11:59, confirmed as sent, nobody asked you",
            "Reporter2, Mon 12:00, confirmed as sent, look · 2 files, 1 link",
            "Reporter3, 25 Nov 2026, confirmed as sent, old",
            "Reporter4, Today 11:56, confirmed as sent, it does not read as a message",
        ]
    );
}

#[gpui::test]
fn a_reporter_who_left_is_not_named(cx: &mut TestAppContext) {
    let mut left = report(1, "one");
    left.reporter = Reporter::Left;
    let mut p = page(cx, with_page(whole(vec![left])));
    assert_eq!(p.who(), ["someone who has left"]);
}

#[gpui::test]
fn a_reporter_this_device_does_not_know_is_not_called_gone(cx: &mut TestAppContext) {
    let mut unknown = report(1, "one");
    unknown.reporter = Reporter::Unknown;
    let mut nameless = report(2, "two");
    nameless.reporter = Reporter::Known(UserId([99; 16]));
    let mut p = page(cx, with_page(whole(vec![unknown, nameless])));
    assert_eq!(p.who(), ["someone this device does not know"; 2]);
    assert!(!p.says("someone who has left"));
}

#[gpui::test]
fn the_nav_counts_the_open_ones(cx: &mut TestAppContext) {
    let mut p = page(cx, mixed());
    assert!(p.has("Link", "Reports, 2 open"));
}

#[gpui::test]
fn closing_settings_drops_the_reports(cx: &mut TestAppContext) {
    let mut p = page(cx, with_page(whole(vec![report(1, "stay home")])));
    let queue =
        p.cx.update(|window, cx| dilla_desktop::screens::host_reports::queue_of(window, cx))
            .expect("the page keeps a queue");
    assert_eq!(p.cx.update(|_, cx| queue.read(cx).loaded()), 1);
    let weak = queue.downgrade();
    p.host.update(p.cx, |h, cx| {
        h.request(dilla_desktop::screens::settings_host::Dest::Close, cx)
    });
    // At once, whether the window draws again or not.
    assert_eq!(p.cx.update(|_, cx| queue.read(cx).loaded()), 0);
    drop(queue);
    p.host
        .update(p.cx, |h, cx| h.set_state(Default::default(), cx));
    p.settle();
    assert!(weak.upgrade().is_none(), "nothing holds the page's state");
}

#[gpui::test]
fn a_long_queue_draws_only_what_shows(cx: &mut TestAppContext) {
    let many = (0..200).map(|n| report(n, "words")).collect();
    let mut p = page(cx, with_page(whole(many)));
    let drawn = p.rows().len();
    assert!((10..60).contains(&drawn), "{drawn} rows are drawn");
    p.click("RadioButton", "Open, 200");
    p.press("tab");
    p.press("end");
    assert!(
        p.focused().1.starts_with("Reporter199"),
        "and all are there"
    );
}
