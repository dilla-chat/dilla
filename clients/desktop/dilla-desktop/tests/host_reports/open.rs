//! An opened report: the finding, the message, where it was written, and what this device knows of it since.

use dilla_client::features::reports::{Finding, Held, HeldFiles, Place, Report, ReportStatus};
use dilla_client::state::MessageId;
use dilla_desktop::screens::settings_host::MessageAt;
use gpui::TestAppContext;

use crate::support::*;

#[gpui::test]
fn each_finding_has_its_own_sentence(cx: &mut TestAppContext) {
    let each = [
        (Finding::Verified, "It is exactly what was sent."),
        (
            Finding::CommitmentMismatch,
            "does not match what the host recorded",
        ),
        (Finding::KeyUnavailable, "no longer has what it needs"),
        (
            Finding::NoCommitmentStored,
            "before the host began to keep one",
        ),
        (Finding::KeyUnknown, "nothing it still has fits"),
        (Finding::EnvelopeMalformed, "is not a complete message"),
        (
            Finding::TagMismatch,
            "the host’s own mark on it does not check out",
        ),
        (Finding::Other, "no longer has what it needs"),
    ];
    let reports: Vec<Report> = (1u8..)
        .zip(each)
        .map(|(n, (finding, _))| {
            let mut r = report(n, "words");
            r.finding = finding;
            r
        })
        .collect();
    let mut p = page(cx, with_page(whole(reports)));
    for (n, (finding, sentence)) in (1..).zip(each) {
        p.open(&format!("Reporter{n},"));
        let tag = match finding {
            Finding::Verified => "Confirmed as sent. ",
            _ => "Not confirmed. ",
        };
        let tree = tree_now(p.cx);
        let said = tree
            .nodes
            .iter()
            .filter_map(|n| n.name())
            .find(|l| l.starts_with(tag))
            .unwrap_or_else(|| panic!("{finding:?} has its tag"));
        assert!(said.contains(sentence), "{finding:?}: {said}");
    }
}

/// A report whose message was removed since.
fn removed() -> Fake {
    let fake = with_page(whole(vec![
        with_files(report(1, "stay home"), &[("map.png", "image/png", 9)]),
        report(2, "other"),
    ]));
    fake.held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    fake
}

#[gpui::test]
fn an_open_report_hides_a_removed_message_until_asked(cx: &mut TestAppContext) {
    // The author's own delete and a moderator's removal are the same to this device ([`Held::Removed`]).
    let mut p = page(cx, removed());
    assert!(p.rows()[0].ends_with("message since removed"));
    p.open("Reporter1");
    assert!(p.says("This message was removed since."));
    assert!(!p.says("stay home"));
    assert!(!p.says("map.png"), "nor its files");
    assert!(!p.has("Button", "Go to message"));
    p.click("Button", "Show it");
    assert!(p.says("stay home"));
    assert!(p.says("map.png"));
    assert!(
        p.says("This message was removed since."),
        "it still says so"
    );
    assert_eq!(p.focused().1, "Show it", "the keyboard stays on it");
    assert!(
        p.rows()[0].ends_with("message since removed"),
        "not in the list"
    );
    // Closed and opened again.
    p.press("escape");
    p.open("Reporter1");
    assert!(!p.says("stay home"));
    p.click("Button", "Show it");
    // Another report between.
    p.open("Reporter2");
    p.open("Reporter1");
    assert!(!p.says("stay home"));
}

#[gpui::test]
fn a_closed_report_shows_a_removed_message_on_a_press(cx: &mut TestAppContext) {
    let fake = removed();
    let closed = with_status(report(3, "go away"), ReportStatus::Resolved);
    fake.held
        .borrow_mut()
        .insert(id(3), Held::Removed { channel: GENERAL });
    fake.pages.borrow_mut()[0] = whole(vec![closed]);
    let mut p = page(cx, fake);
    p.click("RadioButton", "Resolved");
    p.open("Reporter3");
    assert!(p.says("This message was removed since."));
    assert!(!p.says("go away"));
    p.click("Button", "Show it");
    assert!(p.says("go away"));
    assert!(p.says("This message was removed since."));
}

#[gpui::test]
fn a_message_removed_while_its_report_is_open_goes(cx: &mut TestAppContext) {
    let fake = with_page(whole(vec![report(1, "stay home")]));
    fake.held.borrow_mut().insert(id(1), shown(1901));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    assert!(p.has("Button", "Go to message"));
    p.desk
        .held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    p.state(|s| s.account.username = "ada".into());
    p.cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    p.settle();
    assert!(!p.says("stay home"));
    assert!(p.has("Button", "Show it"));
    assert!(!p.has("Button", "Go to message"));
}

#[gpui::test]
fn a_device_outside_the_conversation_shows_the_words_on_a_press(cx: &mut TestAppContext) {
    let mut p = page(cx, with_page(whole(vec![report(1, "stay home")])));
    assert!(p.rows()[0].ends_with("this device is not in the conversation"));
    p.open("Reporter1");
    let why = "so Dilla cannot tell whether this message was removed since.";
    let hidden = "The report\u{2019}s copy is hidden until you ask.";
    assert!(p.says(why) && p.says(hidden));
    assert!(!p.says("stay home"));
    p.click("Button", "Show the reported words");
    assert!(p.says("stay home"));
    assert!(p.says(why) && !p.says(hidden));
    assert!(p.says(
        "Conversation abababab · message 1\u{a0}901. This device is not in that conversation, so Dilla cannot show \
         where it is. The report does not say who wrote the message."
    ));
    assert!(!p.has("Button", "Go to message"));
}

#[gpui::test]
fn a_report_says_where_its_message_is(cx: &mut TestAppContext) {
    let mut named = report(2, "two");
    named.place = Some(Place {
        channel: "raids".into(),
        community: "Asgard".into(),
    });
    named.author = Some("Björn".into());
    let fake = with_page(whole(vec![report(1, "one"), named]));
    fake.held.borrow_mut().insert(id(1), shown(1901));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    assert!(p.says(
        "Conversation abababab · message 1\u{a0}901. On this device that is #general in Midgard. The report does not \
         say who wrote the message."
    ));
    p.open("Reporter2");
    assert!(
        p.says("#raids in Asgard · written by Björn. This device is not in that conversation.")
    );
}

#[gpui::test]
fn an_edits_report_finds_its_original(cx: &mut TestAppContext) {
    let mut edit = report(1, "worse words");
    let m = edit.message.as_mut().unwrap();
    (m.kind, m.edit_of) = (1, Some(MessageId([42; 16])));
    assert_eq!(m.original(), MessageId([42; 16]));
    let fake = with_page(whole(vec![edit]));
    // The look-up answers for the original, at its own place.
    fake.held.borrow_mut().insert(id(1), shown(1700));
    let mut p = page(cx, fake);
    assert_eq!(*p.desk.looked.borrow(), [id(1)]);
    p.open("Reporter1");
    assert!(p.says("worse words"));
    p.click("Button", "Go to message");
    let at = p.host.update(p.cx, |h, _| h.take_message());
    assert_eq!(
        at,
        Some(MessageAt {
            channel: GENERAL,
            seq: 1700,
            thread: None
        })
    );
    let queue =
        p.cx.update(|window, cx| dilla_desktop::screens::host_reports::queue_of(window, cx));
    if let Some(queue) = queue {
        assert_eq!(
            p.cx.update(|_, cx| queue.read(cx).loaded()),
            0,
            "left behind"
        );
    }
}

#[gpui::test]
fn a_report_that_is_no_message_says_so(cx: &mut TestAppContext) {
    let mut r = report(1, "");
    r.message = None;
    r.finding = Finding::EnvelopeMalformed;
    let mut p = page(cx, with_page(whole(vec![r])));
    assert!(
        p.desk.looked.borrow().is_empty(),
        "there is nothing to look for"
    );
    p.open("Reporter1");
    assert!(p.says("Dilla cannot read what came with this report as a message."));
}

#[gpui::test]
fn what_did_not_come_with_it_is_said(cx: &mut TestAppContext) {
    let mut r = with_preview(
        report(1, "look https://midgard.example/raids"),
        "Raid\u{202e} ledger",
    );
    let m = r.message.as_mut().unwrap();
    (m.answers, m.thread) = (true, Some(MessageId([9; 16])));
    let mut p = page(cx, all_shown(with_page(whole(vec![r])), 1));
    p.open("Reporter1");
    assert!(p.says("It answers another message and is in a thread."));
    assert!(p.says("Raid ledger. midgard.example/raids"));
    assert!(
        !p.has("Link", "midgard.example/raids"),
        "a card opens nothing"
    );
}

/// A card shows where the message list would show it: never for a link its author hid, or did not write.
#[gpui::test]
fn a_link_card_follows_the_text(cx: &mut TestAppContext) {
    let hidden = "look ||https://midgard.example/raids||";
    let mut two = with_preview(with_preview(report(2, "look"), "Raids"), "Raids");
    two.message.as_mut().unwrap().previews[1].url = "https://asgard.example".into();
    let reports = vec![with_preview(report(1, hidden), "Raids"), two];
    let mut p = page(cx, all_shown(with_page(whole(reports)), 2));
    p.open("Reporter1");
    assert!(!p.says("Raids. midgard.example/raids"));
    assert!(p.says("1 link preview was not shown with the message."));
    p.open("Reporter2");
    assert!(!p.says("Raids. midgard.example/raids"));
    assert!(p.says("2 link previews were not shown with the message."));
}

/// What this device has at that place decides, not what the report says of it.
#[gpui::test]
fn words_that_this_device_does_not_show_wait_for_a_press(cx: &mut TestAppContext) {
    let edited = Held::Edited {
        channel: GENERAL,
        seq: 1901,
        thread: None,
        files: HeldFiles::default(),
    };
    let differs = Held::Differs { channel: GENERAL };
    let other = "This device has something else for this message than what came with the report.";
    for (held, row, (hidden, shown), show, there) in [
        (
            edited,
            "edited; the report has the earlier words",
            (
                "This message was edited. The report has the earlier words, which are hidden until you ask.",
                "This message was edited. The report has the earlier words.",
            ),
            "Show the earlier words",
            true,
        ),
        (
            differs,
            "differs from what this device has",
            (other, other),
            "Show it",
            false,
        ),
    ] {
        let r = with_files(report(1, "stay home"), &[("map.png", "image/png", 9)]);
        let fake = with_page(whole(vec![r]));
        fake.held.borrow_mut().insert(id(1), held);
        let mut p = page(cx, fake);
        assert!(p.rows()[0].ends_with(row));
        p.open("Reporter1");
        assert!(p.says(hidden));
        assert_eq!(shows(&mut p), [false, false]);
        assert_eq!(p.has("Button", "Go to message"), there);
        p.click("Button", show);
        assert_eq!(shows(&mut p), [true, true]);
        assert!(p.says(shown), "it still says so");
        assert!(p.reads_out("stay home"));
        // The button stays, with the keyboard, and hides them again.
        assert_eq!(p.focused().1, show);
        p.press("enter");
        assert_eq!(shows(&mut p), [false, false]);
        assert!(p.says(hidden));
    }
}

#[gpui::test]
fn a_mention_opens_nothing_and_is_named_only_from_here(cx: &mut TestAppContext) {
    let channel = GENERAL.hex();
    let body = format!("see <#{channel}>");
    let fake = with_page(whole(vec![report(1, &body), report(2, &body)]));
    fake.held.borrow_mut().insert(id(1), shown(1901));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    assert!(p.has("Group", "see #general"));
    assert!(!p.has("Link", "channel general"));
    p.open("Reporter2");
    p.click("Button", "Show the reported words");
    // Another conversation names nothing of here.
    assert!(p.has("Group", "see #unknown"));
}

#[gpui::test]
fn at_900_the_open_report_replaces_the_list(cx: &mut TestAppContext) {
    let mut p = page(
        cx,
        with_page(whole(vec![report(1, "one"), report(2, "two")])),
    );
    p.resize(900.0, 600.0);
    assert_eq!(p.rows().len(), 2);
    p.open("Reporter2");
    assert!(p.rows().is_empty());
    assert!(!p.has("RadioButton", "All"));
    assert!(
        !p.has("Button", "close report"),
        "the way back takes its place"
    );
    assert_eq!(p.focused().0, "Heading");
    p.click("Button", "Reports");
    assert_eq!(p.rows().len(), 2);
    assert!(p.focused().1.starts_with("Reporter2"));
}

#[gpui::test]
fn the_close_button_goes_back_to_the_row(cx: &mut TestAppContext) {
    let mut p = page(
        cx,
        with_page(whole(vec![report(1, "one"), report(2, "two")])),
    );
    p.open("Reporter2");
    p.press("tab");
    assert_eq!(p.focused().1, "close report");
    p.press("tab");
    assert_eq!(p.focused().1, "report");
    p.click("Button", "close report");
    assert!(p.focused().1.starts_with("Reporter2"));
    assert!(p.says("Choose a report to open it."));
}

/// Whether anything of the message shows: its words, or its file.
fn shows(p: &mut Page<'_>) -> [bool; 2] {
    [p.says("stay home"), p.says("map.png")]
}

#[gpui::test]
fn removed_words_stay_away_while_nobody_can_tell(cx: &mut TestAppContext) {
    for status in [ReportStatus::Open, ReportStatus::Resolved] {
        let fake = removed();
        let r = with_files(report(1, "stay home"), &[("map.png", "image/png", 9)]);
        fake.pages.borrow_mut()[0] = whole(vec![with_status(r, status)]);
        let mut p = page(cx, fake);
        p.click("RadioButton", "All");
        p.open("Reporter1");
        let hidden = [false, false];
        assert_eq!(shows(&mut p), hidden);
        // The connection comes back: the feeds are read, one fails, or this device has left.
        for held in [
            Held::Waiting {
                channel: Some(GENERAL),
            },
            Held::Unchecked {
                channel: Some(GENERAL),
            },
            Held::NotHeld { channel: GENERAL },
            Held::NotInConversation,
            Held::Removed { channel: GENERAL },
        ] {
            p.state(|s| s.account.username = format!("{held:?}"));
            p.now_held(1, held);
            assert_eq!(shows(&mut p), hidden, "{status:?} {held:?}");
            assert!(p.rows()[0].ends_with("message since removed"), "{held:?}");
        }
        // Seen to be there again: its removal did not count.
        p.state(|s| s.account.username = "ada".into());
        p.now_held(1, shown(1901));
        assert_eq!(shows(&mut p), [true, true]);
    }
}

#[gpui::test]
fn before_the_first_answer_the_words_wait(cx: &mut TestAppContext) {
    let fake = removed();
    fake.held.borrow_mut().insert(
        id(1),
        Held::Waiting {
            channel: Some(GENERAL),
        },
    );
    let mut p = page(cx, fake);
    assert!(p.rows()[0].ends_with("checking if the message was removed"));
    p.open("Reporter1");
    assert!(p.says("Dilla is checking whether this message was removed since."));
    assert_eq!(shows(&mut p), [false, false]);
    // Asked for, and then it turns out to be removed.
    p.click("Button", "Show it");
    assert_eq!(shows(&mut p), [true, true]);
    p.now_held(1, Held::Removed { channel: GENERAL });
    assert_eq!(shows(&mut p), [false, false]);
}

#[gpui::test]
fn words_that_waited_show_when_the_message_does(cx: &mut TestAppContext) {
    let fake = removed();
    fake.held.borrow_mut().insert(
        id(1),
        Held::Waiting {
            channel: Some(GENERAL),
        },
    );
    let mut p = page(cx, fake);
    p.open("Reporter1");
    // Nothing else changed on this device.
    p.now_held(1, shown(1901));
    assert_eq!(shows(&mut p), [true, true]);
    assert!(!p.reads_out("stay home"), "nobody asked for them now");
}

#[gpui::test]
fn what_could_not_be_checked_is_said(cx: &mut TestAppContext) {
    let fake = removed();
    fake.held.borrow_mut().insert(
        id(1),
        Held::Unchecked {
            channel: Some(GENERAL),
        },
    );
    let mut p = page(cx, fake);
    assert!(p.rows()[0].ends_with("could not check if the message was removed"));
    p.open("Reporter1");
    assert!(p.says("Dilla could not check whether this message was removed since."));
    assert!(p.says("On this device that is #general in Midgard."));
    assert!(!p.says("This device is not in that conversation"));
    assert_eq!(shows(&mut p), [false, false]);
}

#[gpui::test]
fn a_report_that_does_not_match_only_names_its_message(cx: &mut TestAppContext) {
    let fake = removed();
    let mut forged = [report(1, "stay home"), report(2, "other")];
    for r in &mut forged {
        r.finding = Finding::CommitmentMismatch;
    }
    fake.pages.borrow_mut()[0] = whole(forged.to_vec());
    fake.held.borrow_mut().insert(id(2), shown(1902));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    let why = "What came with this report does not match what was sent at that place.";
    // Its sender chose the id: that the message with it was removed says nothing of that place.
    assert!(p.says(why));
    assert!(!p.says("removed since"));
    p.open("Reporter2");
    // The message at the place shows here; the words that came with the report are not it.
    assert!(p.says(why));
    assert!(!p.says("other"));
    p.click("Button", "Show it");
    assert!(p.says("other"));
    assert!(!p.has("Button", "Go to message"));
}

/// The message shows here, and the host did not compare what came with the report with it.
#[gpui::test]
fn words_that_nobody_checked_wait_for_a_press(cx: &mut TestAppContext) {
    let unchecked = [
        Finding::NoCommitmentStored,
        Finding::EnvelopeMalformed,
        Finding::Other,
    ];
    let reports = (1u8..).zip(unchecked).map(|(n, finding)| Report {
        finding,
        ..report(n, "never said")
    });
    let mut p = page(cx, all_shown(with_page(whole(reports.collect())), 3));
    for n in 1..=3 {
        let row = &p.rows()[n - 1];
        assert!(row.ends_with("the host could not check what came with it"));
        p.open(&format!("Reporter{n},"));
        assert!(p.says("The host could not check that this is what was sent."));
        assert!(!p.says("never said"));
        p.click("Button", "Show it");
        assert!(p.says("never said"));
    }
}

/// N1: what this device does not hold it cannot vouch for, and it says nothing about a removal.
#[gpui::test]
fn a_message_this_device_does_not_hold_waits_for_a_press(cx: &mut TestAppContext) {
    for status in [ReportStatus::Open, ReportStatus::Resolved] {
        let fake = removed();
        let r = with_files(report(1, "stay home"), &[("map.png", "image/png", 9)]);
        fake.pages.borrow_mut()[0] = whole(vec![with_status(r, status)]);
        fake.held
            .borrow_mut()
            .insert(id(1), Held::NotHeld { channel: GENERAL });
        let mut p = page(cx, fake);
        p.click("RadioButton", "All");
        assert!(!p.says("removed"), "{:?}", p.rows());
        assert!(!p.rows()[0].contains("stay home"));
        p.open("Reporter1");
        assert_eq!(shows(&mut p), [false, false], "{status:?}");
        assert!(!p.says("removed since"));
        p.click("Button", "Show it");
        assert_eq!(shows(&mut p), [true, true], "{status:?}");
        assert!(!p.says("removed since"));
    }
}

/// M5: a removal in a conversation that is not open changes nothing that the app draws.
#[gpui::test]
fn a_removal_that_changes_nothing_else_is_noticed(cx: &mut TestAppContext) {
    let fake = removed();
    fake.held.borrow_mut().insert(id(1), shown(1901));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    assert_eq!(shows(&mut p), [true, true]);
    p.desk
        .held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    p.wait(11);
    assert_eq!(shows(&mut p), [false, false]);
    // It goes on looking, and a change on this device does not wait for that.
    p.desk.held.borrow_mut().insert(id(1), shown(1901));
    p.wait(11);
    assert_eq!(shows(&mut p), [true, true]);
    p.desk
        .held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    p.state(|s| s.account.username = "ada".into());
    p.wait(2);
    assert_eq!(shows(&mut p), [false, false]);
}

/// N4: what had the keyboard is not drawn any more.
#[gpui::test]
fn the_keyboard_stays_in_the_report_when_its_words_go(cx: &mut TestAppContext) {
    let fake = removed();
    let r = with_files(report(1, "stay home"), &[("map.png", "image/png", 9)]);
    fake.pages.borrow_mut()[0] = whole(vec![r]);
    fake.held.borrow_mut().insert(id(1), shown(1901));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    for stop in ["close report", "report", "Go to message", "open map.png"] {
        p.press("tab");
        assert_eq!(p.focused().1, stop);
    }
    p.now_held(1, Held::Removed { channel: GENERAL });
    p.wait(8);
    assert_eq!(p.focused().1, "report", "the file went");
    p.press("tab");
    assert_eq!(p.focused().1, "Show it");
    // The message shows again.
    p.now_held(1, shown(1901));
    p.wait(8);
    assert!(!p.has("Button", "Show it"));
    assert_eq!(p.focused().1, "report", "the button went");
}
