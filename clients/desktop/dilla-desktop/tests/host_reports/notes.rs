//! Resolve, Dismiss and Open again, with their note.

use dilla_client::features::reports::{Held, ReportStatus};
use dilla_desktop::router::UserSection;
use dilla_desktop::screens::settings_host::Dest;
use dilla_desktop::slots::SectionId;
use gpui::TestAppContext;

use crate::support::*;

fn one(answers: Vec<Result<(), dilla_client::features::server_admin::AdminError>>) -> Fake {
    let fake = with_page(whole(vec![report(1, "stay home"), report(2, "two")]));
    fake.changes.borrow_mut().extend(answers);
    fake
}

/// Types `text` in the note, as a paste.
fn write(p: &mut Page<'_>, text: &str) {
    let tree = tree_now(p.cx);
    let field = tree
        .nodes
        .iter()
        .find(|n| n.name().is_some_and(|l| l.starts_with("Note, optional")))
        .expect("the note");
    let [x, y, ..] = field.bounds.expect("bounds");
    p.cx.simulate_click(
        gpui::point(gpui::px(x as f32 + 20.0), gpui::px(y as f32 + 14.0)),
        gpui::Modifiers::none(),
    );
    p.cx.update(|_, cx| {
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_owned()));
    });
    p.cx.simulate_keystrokes("secondary-v");
    p.settle();
}

#[gpui::test]
fn resolve_dismiss_and_open_again_speak_their_status(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![Ok(()), Ok(()), Ok(())]));
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    p.click("Button", "Resolve");
    assert_eq!(p.announced().as_deref(), Some("Report resolved."));
    assert_eq!(p.who(), ["Reporter2"], "it left the open ones");
    assert!(p.has("Heading", "Report of 25 Dec 2026, 11:59, resolved"));
    assert!(
        p.says("0 of 1\u{a0}024 bytes"),
        "the note is not shown again"
    );
    assert!(p.has("Link", "Reports, 1 open"));
    assert_eq!(
        p.focused().1,
        "Open again",
        "the focus stays on the first action"
    );
    p.press("enter");
    assert_eq!(p.announced().as_deref(), Some("Report opened again."));
    assert_eq!(p.focused().1, "Resolve");
    p.press("tab");
    p.press("enter");
    assert_eq!(p.announced().as_deref(), Some("Report dismissed."));
    assert_eq!(p.focused().1, "Open again");
    use ReportStatus::{Dismissed, Open, Resolved};
    assert_eq!(
        *p.desk.changed.borrow(),
        [
            (id(1), Open, Resolved, "Spoke to both.".to_owned()),
            (id(1), Resolved, Open, String::new()),
            (id(1), Open, Dismissed, String::new()),
        ]
    );
}

#[gpui::test]
fn closing_a_report_hides_a_removed_message_at_once(cx: &mut TestAppContext) {
    let fake = one(vec![Ok(()), Ok(())]);
    fake.held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    let mut p = page(cx, fake);
    p.open("Reporter1");
    p.click("Button", "Show it");
    assert!(p.says("stay home"));
    p.click("Button", "Resolve");
    assert!(!p.says("stay home"));
    assert!(p.has("Button", "Show it"), "a press of its own");
    p.click("Button", "Open again");
    assert!(p.has("Button", "Show it"), "the button is back");
    assert!(!p.says("stay home"), "and not the words");
}

#[gpui::test]
fn a_note_over_1024_bytes_cannot_be_saved(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![Ok(())]));
    p.open("Reporter1");
    // 513 characters of two bytes each.
    write(&mut p, &"é".repeat(513));
    assert!(p.says("1\u{a0}026 of 1\u{a0}024 bytes · too long to save"));
    p.click("Button", "Resolve");
    assert!(p.desk.changed.borrow().is_empty());
    assert!(
        p.announced()
            .is_some_and(|s| s.contains("too long to save"))
    );
    p.press("shift-tab");
    p.cx.simulate_keystrokes("secondary-a backspace");
    write(&mut p, &"é".repeat(512));
    assert!(p.says("1\u{a0}024 of 1\u{a0}024 bytes · the note is full"));
    p.click("Button", "Resolve");
    assert_eq!(p.desk.changed.borrow()[0].3.len(), 1024);
}

#[gpui::test]
fn a_failed_save_keeps_the_note(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![Err(failed(0, "E_NETWORK"))]));
    p.open("Reporter1");
    write(&mut p, "Spoke to both. Settled.");
    p.click("Button", "Resolve");
    assert!(
        p.says("Could not save. The report is still open. Try again."),
        "q18"
    );
    assert!(p.says("23 of 1\u{a0}024 bytes"));
    assert_eq!(p.who().len(), 2, "still open");
    // It is there after another report was looked at, too.
    p.open("Reporter2");
    assert!(p.says("0 of 1\u{a0}024 bytes"));
    p.open("Reporter1");
    assert!(p.says("23 of 1\u{a0}024 bytes"));
}

#[gpui::test]
fn an_answer_that_was_lost_is_not_called_a_failure(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![Err(failed(503, "E_UNAVAILABLE"))]));
    p.open("Reporter1");
    p.click("Button", "Dismiss");
    assert!(p.says("Dilla cannot tell if that was saved. Try again."));
    assert!(!p.says("still open"));
}

#[gpui::test]
fn another_open_report_of_the_message_is_said(cx: &mut TestAppContext) {
    let fake = with_page(whole(vec![with_status(
        report(1, "stay home"),
        ReportStatus::Dismissed,
    )]));
    let refusals = [failed(409, "E_CONFLICT"), failed(0, "E_NETWORK")];
    fake.changes.borrow_mut().extend(refusals.map(Err));
    let mut p = page(cx, fake);
    p.click("RadioButton", "Dismissed");
    p.open("Reporter1");
    p.click("Button", "Open again");
    assert!(p.says("Another report of this message is already open."));
    p.click("Button", "Open again");
    assert!(p.says("Could not save. The report is still closed. Try again."));
}

#[gpui::test]
fn a_press_that_waits_says_so_and_takes_no_second(cx: &mut TestAppContext) {
    let mut p = page(cx, one(Vec::new()));
    p.open("Reporter1");
    p.click("Button", "Resolve");
    assert!(p.has("Button", "Resolving…"));
    p.click("Button", "Dismiss");
    assert_eq!(p.desk.changed.borrow().len(), 1);
}

#[gpui::test]
fn a_refused_change_ends_the_page(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![Err(failed(403, "E_FORBIDDEN"))]));
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    p.click("Button", "Resolve");
    assert!(p.says("You cannot read reports"), "q04");
    assert!(!p.says("Spoke to both."));
    assert!(!p.says("stay home"));
}

/// The list as the host has it after a colleague's decision on the first report.
fn decided(status: ReportStatus) -> Vec<dilla_client::features::reports::Report> {
    vec![
        with_status(report(1, "stay home"), status),
        report(2, "two"),
    ]
}

#[gpui::test]
fn a_colleagues_decision_stands_and_is_said(cx: &mut TestAppContext) {
    let refusal = || Err(failed(409, "E_REPORT_CHANGED"));
    let mut p = page(cx, one(vec![refusal(), refusal()]));
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    p.click("Button", "Resolve");
    // Before the list was read again.
    assert!(p.says("This report was changed meanwhile. Your choice was not saved."));
    assert_eq!(p.desk.asked.borrow().len(), 2, "the list is read again");
    drop(p);

    let fake = one(vec![refusal(), refusal()]);
    fake.pages.borrow_mut().extend([
        whole(decided(ReportStatus::Dismissed)),
        whole(decided(ReportStatus::Open)),
    ]);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    p.click("Button", "Resolve");
    assert!(p.says("This report was already dismissed. Your choice was not saved."));
    assert!(p.has("Heading", "Report of 25 Dec 2026, 11:59, dismissed"));
    assert!(p.has("Link", "Reports, 1 open"));
    assert_eq!(p.who(), ["Reporter2"], "it left the open ones");
    assert!(p.says("14 of 1\u{a0}024 bytes"), "the note stays");
    p.click("Button", "Open again");
    assert_eq!(p.desk.changed.borrow()[1].1, ReportStatus::Dismissed);
    assert!(p.says("This report was already opened again. Your choice was not saved."));
}

#[gpui::test]
fn a_report_that_the_host_deleted_leaves_the_list(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![Err(failed(404, "E_NOT_FOUND"))]));
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    p.click("Button", "Resolve");
    assert!(p.says("That report is no longer on the host."));
    assert_eq!(
        p.announced().as_deref(),
        Some("That report is no longer on the host.")
    );
    assert!(!p.says("still open") && !p.says("stay home"));
    assert_eq!(p.who(), ["Reporter2"]);
    assert!(p.focused().1.starts_with("Reporter2"));
    p.open("Reporter2");
    assert!(!p.says("no longer on the host"));
}

#[gpui::test]
fn a_lost_answer_is_settled_by_the_list(cx: &mut TestAppContext) {
    for (now, said) in [
        (ReportStatus::Resolved, Some("Report resolved.")),
        (ReportStatus::Open, None),
        (ReportStatus::Dismissed, None),
    ] {
        let fake = one(vec![Err(failed(503, "E_UNAVAILABLE"))]);
        fake.pages.borrow_mut().push_back(whole(decided(now)));
        let mut p = page(cx, fake);
        p.open("Reporter1");
        p.click("Button", "Resolve");
        let unsure = p.says("Dilla cannot tell if that was saved. Try again.");
        assert_eq!(unsure, now == ReportStatus::Open, "{now:?}");
        assert!(!p.says("Your choice was not saved"), "{now:?}");
        if said.is_some() {
            assert_eq!(p.announced().as_deref(), said);
        }
        let status = format!("{now:?}").to_lowercase();
        let title = format!("Report of 25 Dec 2026, 11:59, {status}");
        assert!(p.has("Heading", &title), "{now:?}");
    }
}

#[gpui::test]
fn after_a_reconnect_the_list_is_the_hosts(cx: &mut TestAppContext) {
    let fake = one(Vec::new());
    fake.held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    fake.pages
        .borrow_mut()
        .push_back(whole(decided(ReportStatus::Resolved)));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    p.click("Button", "Show it");
    assert!(p.says("stay home"));
    p.reconnect(1);
    assert!(p.has("Heading", "Report of 25 Dec 2026, 11:59, resolved"));
    assert!(!p.says("stay home"), "away with the decision");
    assert!(p.has("Button", "Show it"));
    // No answer: the list stays.
    p.answer_next(Err(failed(0, "E_NETWORK")));
    p.reconnect(2);
    assert_eq!(p.who(), ["Reporter2"]);
}

#[gpui::test]
fn reading_again_keeps_the_older_pages(cx: &mut TestAppContext) {
    let part = |reports, from_start, more| {
        Ok(dilla_client::features::reports::ReportPage {
            reports,
            from_start,
            more,
            cap: usize::MAX,
        })
    };
    let fake = Fake::default();
    fake.pages.borrow_mut().extend([
        part(vec![report(1, "one"), report(2, "two")], true, true),
        part(vec![report(3, "three")], false, false),
        // Read again, with a new one and in smaller pages.
        part(vec![report(0, "new"), report(1, "one")], true, true),
        part(vec![report(2, "two"), report(3, "three")], false, false),
    ]);
    let mut p = page(cx, fake);
    p.click("Button", "Load more");
    assert_eq!(p.who(), ["Reporter1", "Reporter2", "Reporter3"]);
    p.reconnect(1);
    assert_eq!(
        p.who(),
        ["Reporter0", "Reporter1", "Reporter2", "Reporter3"]
    );
    assert_eq!(p.desk.asked.borrow()[3].1, Some(id(1)));
    assert!(!p.has("Button", "Load more"));
}

#[gpui::test]
fn what_the_host_did_not_get_to_stays(cx: &mut TestAppContext) {
    let part = |reports, from_start| {
        Ok(dilla_client::features::reports::ReportPage {
            reports,
            from_start,
            more: true,
            cap: usize::MAX,
        })
    };
    let fake = Fake::default();
    fake.pages.borrow_mut().extend([
        part(vec![report(1, "one"), report(2, "two")], true),
        // Read again: the report that the next page was to follow is gone, so the host begins anew.
        part(vec![report(0, "new"), report(1, "one")], true),
        part(vec![report(0, "new")], true),
    ]);
    let mut p = page(cx, fake);
    p.reconnect(1);
    assert_eq!(p.who(), ["Reporter0", "Reporter1", "Reporter2"]);
    assert_eq!(p.desk.asked.borrow().len(), 3, "and is not asked for ever");
}

/// N2: a request that may have been taken stays in doubt over the next try of the same.
#[gpui::test]
fn ones_own_decision_is_never_called_somebody_elses(cx: &mut TestAppContext) {
    const UNSURE: &str = "Dilla cannot tell if that was saved. Try again.";
    let lost = || Err(failed(503, "E_UNAVAILABLE"));
    // Taken the first time: the second try finds it changed.
    let fake = one(vec![lost(), Err(failed(409, "E_REPORT_CHANGED"))]);
    fake.pages.borrow_mut().extend([
        Err(failed(503, "E_UNAVAILABLE")),
        whole(decided(ReportStatus::Resolved)),
    ]);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    p.click("Button", "Resolve");
    assert!(p.says(UNSURE));
    // Another report meanwhile does not settle it.
    p.open("Reporter2");
    p.open("Reporter1");
    assert!(p.says(UNSURE));
    p.click("Button", "Resolve");
    assert!(!p.says("Your choice was not saved"));
    assert_eq!(p.announced().as_deref(), Some("Report resolved."));
    drop(p);

    // The second try never left: that says nothing of the first.
    let mut p = page(cx, one(vec![lost(), Err(failed(0, "E_NETWORK"))]));
    p.open("Reporter1");
    p.click("Button", "Resolve");
    p.click("Button", "Resolve");
    assert!(p.says(UNSURE) && !p.says("still open"));
    drop(p);

    // Another choice is another matter: it was not taken.
    let fake = one(vec![lost(), Err(failed(409, "E_REPORT_CHANGED"))]);
    fake.pages.borrow_mut().extend([
        Err(failed(503, "E_UNAVAILABLE")),
        whole(decided(ReportStatus::Resolved)),
    ]);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    p.click("Button", "Resolve");
    p.click("Button", "Dismiss");
    assert!(p.says("This report was already resolved. Your choice was not saved."));
}

/// N3: who decided cannot be told, so nobody can say that the note is in the audit trail.
#[gpui::test]
fn a_note_stays_when_nobody_can_tell_whose_decision_it_was(cx: &mut TestAppContext) {
    let fake = one(vec![Err(failed(503, "E_UNAVAILABLE"))]);
    fake.pages.borrow_mut().extend([
        whole(decided(ReportStatus::Resolved)),
        whole(decided(ReportStatus::Resolved)),
        whole(decided(ReportStatus::Open)),
    ]);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    p.click("Button", "Resolve");
    assert!(p.has("Heading", "Report of 25 Dec 2026, 11:59, resolved"));
    let said = "The report is resolved. Dilla cannot tell if your note was saved with it.";
    assert!(p.says(said));
    assert!(p.says("14 of 1\u{a0}024 bytes"), "the note stays");
    assert_ne!(p.announced().as_deref(), Some("Report resolved."));
    p.reconnect(1);
    assert!(p.says(said));
    // It is open again: what became of the first choice does not matter any more.
    p.reconnect(2);
    assert!(!p.says(said) && !p.says("Your choice was not saved"));
    assert!(p.says("14 of 1\u{a0}024 bytes"));
}

/// N4: a colleague resolved the report that the keyboard was about to dismiss.
#[gpui::test]
fn the_keyboard_moves_on_when_a_button_goes(cx: &mut TestAppContext) {
    let fake = one(vec![Err(failed(409, "E_REPORT_CHANGED"))]);
    fake.pages
        .borrow_mut()
        .push_back(whole(decided(ReportStatus::Resolved)));
    let mut p = page(cx, fake);
    p.open("Reporter1");
    for _ in 0..8 {
        if p.focused().1 != "Dismiss" {
            p.press("tab");
        }
    }
    assert_eq!(p.focused().1, "Dismiss");
    p.press("enter");
    assert!(p.says("already resolved"));
    assert_eq!(p.focused().1, "Open again");
}

/// N5: closed and opened again by a colleague, the words are asked for anew.
#[gpui::test]
fn a_colleagues_change_ends_that_the_words_were_asked_for(cx: &mut TestAppContext) {
    let fake = one(Vec::new());
    fake.held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    fake.pages.borrow_mut().extend([
        whole(decided(ReportStatus::Resolved)),
        whole(decided(ReportStatus::Open)),
    ]);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    p.click("Button", "Show it");
    assert!(p.says("stay home"));
    p.reconnect(1);
    p.reconnect(2);
    assert!(p.has("Heading", "Report of 25 Dec 2026, 11:59, open"));
    assert!(!p.says("stay home"));
    assert!(p.has("Button", "Show it"));
}

/// M6: a typed note is unsaved text, and the settings ask before it goes.
#[gpui::test]
fn a_typed_note_is_not_dropped_without_a_question(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![Ok(())]));
    let away = |p: &mut Page<'_>| {
        let to = Dest::Section(SectionId::User(UserSection::Appearance));
        p.host.update(p.cx, |h, cx| h.request(to, cx));
        p.settle();
    };
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    assert!(!p.has("Button", "Reset"), "no bar for a note");
    // Another report asks nothing: the note stays with its own.
    p.open("Reporter2");
    away(&mut p);
    assert!(p.asks_first());
    p.click("Button", "Keep editing");
    p.open("Reporter1");
    assert!(p.says("14 of 1\u{a0}024 bytes"));
    away(&mut p);
    p.click("Button", "Discard changes");
    assert!(!p.says("Opened report") && !p.has("Heading", "Reports"));
    drop(p);

    // Sent, or emptied, there is nothing to ask about.
    let mut p = page(cx, one(vec![Ok(())]));
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    p.click("Button", "Resolve");
    away(&mut p);
    assert!(!p.asks_first());
    assert!(!p.has("Heading", "Reports"));
}

/// Someone who no longer runs the host, in the middle of a note and with the question open: both go without another one.
#[gpui::test]
fn losing_the_flag_takes_the_note_and_its_question(cx: &mut TestAppContext) {
    let mut p = page(cx, one(vec![]));
    p.open("Reporter1");
    write(&mut p, "Spoke to both.");
    let you = Dest::Section(SectionId::User(UserSection::Appearance));
    p.host.update(p.cx, |h, cx| h.request(you, cx));
    p.settle();
    assert!(p.asks_first());
    p.state(|s| s.reports.host_admin = false);
    assert!(!p.asks_first());
    assert!(!p.has("Heading", "Reports") && !p.says("Spoke to both."));
    let ws = p.host.read_with(p.cx, |h, _| h.workspace());
    assert!(ws.borrow().footer().is_none(), "no draft bar over You");
}
