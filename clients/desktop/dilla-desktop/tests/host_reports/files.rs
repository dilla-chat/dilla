//! The files of a report.

use dilla_client::features::attachments::fixture_picture;
use dilla_client::features::reports::Held;
use gpui::TestAppContext;

use crate::support::*;

const PICTURE: (&str, &str, u64) = ("map-saturday.png", "image/png", 1_258_291);
const TEXT: (&str, &str, u64) = ("loot-list.txt", "text/plain", 39);

fn in_conversation(answer: Result<Vec<u8>, String>) -> Fake {
    let fake = with_page(whole(vec![with_files(report(1, "look"), &[PICTURE, TEXT])]));
    fake.held.borrow_mut().insert(id(1), shown(1901));
    for (name, ..) in [PICTURE, TEXT] {
        fake.files
            .borrow_mut()
            .insert(name.to_owned(), answer.clone());
    }
    fake
}

#[gpui::test]
fn a_file_opens_when_this_device_is_in_the_conversation(cx: &mut TestAppContext) {
    let picture = fixture_picture("map", 40, 30);
    let mut p = page(cx, in_conversation(Ok(picture)));
    p.open("Reporter1");
    assert!(p.says("map-saturday.png, 1.2 MB · PNG"));
    assert!(p.says("loot-list.txt, 39 B · TXT"));
    assert!(
        p.desk.opened.borrow().is_empty(),
        "nothing before the press"
    );
    p.click("Button", "open map-saturday.png");
    assert_eq!(
        *p.desk.opened.borrow(),
        [(GENERAL, "map-saturday.png".to_owned())]
    );
    assert!(p.has("Dialog", "map-saturday.png, 1.2 MB"));
    assert_eq!(p.focused().1, "Close");
    p.press("escape");
    assert!(!p.has("Dialog", "map-saturday.png, 1.2 MB"));
    assert!(p.says("Opened report") || p.has("Button", "close report"));
    assert_eq!(p.focused().1, "report");
}

#[gpui::test]
fn a_file_that_is_no_picture_is_saved(cx: &mut TestAppContext) {
    let mut p = page(cx, in_conversation(Ok(b"loot".to_vec())));
    let to = std::env::temp_dir().join(format!("dilla-reports-{}.txt", std::process::id()));
    p.open("Reporter1");
    p.click("Button", "open loot-list.txt");
    assert!(
        p.desk.opened.borrow().is_empty(),
        "the person says where first"
    );
    let path = to.clone();
    p.cx.simulate_new_path_selection(move |_| Some(path));
    p.settle();
    assert_eq!(std::fs::read(&to).expect("the file"), b"loot");
    std::fs::remove_file(&to).expect("removed");
}

#[gpui::test]
fn a_file_that_is_gone_says_so(cx: &mut TestAppContext) {
    let mut p = page(cx, in_conversation(Err("E_ATTACHMENT_MISSING".into())));
    p.open("Reporter1");
    p.click("Button", "open map-saturday.png");
    assert!(p.says("No longer on the host."), "q10");
    assert!(p.says("map-saturday.png"), "its name stays");
    assert_eq!(p.announced().as_deref(), Some("No longer on the host."));
}

#[gpui::test]
fn a_file_from_elsewhere_says_why(cx: &mut TestAppContext) {
    let why = "Dilla cannot open this file: this device is not in that conversation.";
    let fake = in_conversation(Err("E_FORBIDDEN".into()));
    fake.held
        .borrow_mut()
        .insert(id(1), Held::NotInConversation);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    assert!(!p.has("Button", "open map-saturday.png"), "on a press");
    p.click("Button", "Show the reported words");
    p.click("Button", "open map-saturday.png");
    assert!(p.says(why), "q10");
    assert!(p.desk.opened.borrow().is_empty(), "there is nowhere to ask");
}

#[gpui::test]
fn the_hosts_refusal_of_a_conversation_it_names_says_the_same(cx: &mut TestAppContext) {
    let fake = Fake::default();
    let mut r = with_files(report(1, "look"), &[PICTURE]);
    r.channel = Some(GENERAL);
    fake.pages.borrow_mut().push_back(whole(vec![r]));
    let gone = Err("E_ATTACHMENT_MISSING".to_owned());
    fake.files.borrow_mut().insert(PICTURE.0.into(), gone);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    p.click("Button", "Show the reported words");
    p.click("Button", "open map-saturday.png");
    assert_eq!(p.desk.opened.borrow().len(), 1);
    assert!(p.says("this device is not in that conversation."));
}

#[gpui::test]
fn a_file_that_did_not_open_can_be_tried_again(cx: &mut TestAppContext) {
    let mut p = page(cx, in_conversation(Err("E_NETWORK".into())));
    p.open("Reporter1");
    p.click("Button", "open map-saturday.png");
    assert!(p.says("Could not open this file. Try again."));
    p.click("Button", "open map-saturday.png");
    assert_eq!(p.desk.opened.borrow().len(), 2);
}

#[gpui::test]
fn a_file_over_the_cap_has_no_button(cx: &mut TestAppContext) {
    let big = with_files(report(1, "look"), &[("a.png", "image/png", 27_000_000)]);
    let mut p = page(cx, all_shown(with_page(whole(vec![big])), 1));
    p.open("Reporter1");
    assert!(p.says("too large to open here"));
    assert!(!p.has("Button", "open a.png"));
}

#[gpui::test]
fn a_files_name_cannot_turn_the_text(cx: &mut TestAppContext) {
    let sly = with_files(report(1, "look"), &[("inv\u{202e}gnp.exe", "image/png", 9)]);
    let mut p = page(cx, all_shown(with_page(whole(vec![sly])), 1));
    p.open("Reporter1");
    assert!(p.has("Button", "open invgnp.exe"));
}

#[gpui::test]
fn a_picture_closes_with_its_report(cx: &mut TestAppContext) {
    let picture = fixture_picture("map", 40, 30);
    let mut p = page(cx, in_conversation(Ok(picture)));
    p.open("Reporter1");
    p.click("Button", "open map-saturday.png");
    p.desk
        .held
        .borrow_mut()
        .insert(id(1), Held::Removed { channel: GENERAL });
    p.state(|s| s.account.username = "ada".into());
    p.cx.executor()
        .advance_clock(std::time::Duration::from_secs(3));
    p.settle();
    assert!(
        !p.has("Dialog", "map-saturday.png, 1.2 MB"),
        "removed since"
    );
}

#[gpui::test]
fn a_file_of_a_message_removed_meanwhile_is_not_written(cx: &mut TestAppContext) {
    let picture = fixture_picture("map", 40, 30);
    for (n, (press, name)) in [
        ("open loot-list.txt", "loot-list.txt"),
        ("open map-saturday.png", "map-saturday.png"),
    ]
    .into_iter()
    .enumerate()
    {
        let to = std::env::temp_dir().join(format!("dilla-reports-{}-{n}", std::process::id()));
        let mut p = page(cx, in_conversation(Ok(picture.clone())));
        p.open("Reporter1");
        p.click("Button", press);
        if n == 1 {
            p.click("Button", "Save");
        }
        let before = p.desk.opened.borrow().len();
        // The dialog is up; the message goes.
        p.state(|s| s.account.username = "ada".into());
        p.now_held(1, Held::Removed { channel: GENERAL });
        let path = to.clone();
        p.cx.simulate_new_path_selection(move |_| Some(path));
        p.settle();
        assert!(!to.exists(), "{name} was written");
        assert_eq!(p.desk.opened.borrow().len(), before, "nor fetched: {name}");
    }
}

/// A moderator removed one file of a message that stays: its name, its picture and the ways to it wait for a press.
#[gpui::test]
fn a_removed_file_goes_from_the_report_too(cx: &mut TestAppContext) {
    use FileState::*;
    let picture = fixture_picture("map", 40, 30);
    let mut p = page(cx, in_conversation(Ok(picture)));
    p.open("Reporter1");
    p.click("Button", "open map-saturday.png");
    assert!(p.has("Dialog", "map-saturday.png, 1.2 MB"));
    p.state(|_| {});
    p.now_held(1, shown_with(&[Removed, Present]));
    assert!(
        !p.has("Dialog", "map-saturday.png, 1.2 MB"),
        "its large view"
    );
    assert!(p.says("look"), "the message stays");
    assert!(p.has("Button", "open loot-list.txt"), "and its other file");
    let gone = "1 file was removed since.";
    assert!(p.says(gone));
    assert!(!p.says("map-saturday"));
    p.click("Button", "Show files");
    assert_eq!(p.focused().1, "report", "the keyboard stays in the report");
    assert!(p.has("Button", "open map-saturday.png"));
    assert!(p.says(gone) && !p.has("Button", "Show files"));
    // The other one goes too: what was asked for was not that one.
    p.state(|_| {});
    p.now_held(1, shown_with(&[Removed, RemovalUnchecked]));
    assert!(p.says("2 files were removed since."));
    assert!(!p.says("loot-list") && !p.says("map-saturday"));
}

/// The words were asked for, not the file that a moderator removed: the page says so before the press.
#[gpui::test]
fn the_words_of_an_edited_message_bring_no_removed_file(cx: &mut TestAppContext) {
    let fake = in_conversation(Ok(Vec::new()));
    let Held::Shown {
        channel,
        seq,
        thread,
        files,
    } = shown_with(&[FileState::Removed, FileState::Present])
    else {
        unreachable!()
    };
    let edited = Held::Edited {
        channel,
        seq,
        thread,
        files,
    };
    fake.held.borrow_mut().insert(id(1), edited);
    let mut p = page(cx, fake);
    // All of the report shows, without scrolling.
    p.resize(1280.0, 1400.0);
    p.open("Reporter1");
    let gone = "1 file was removed since.";
    assert!(p.says(gone) && !p.says("look") && !p.says("loot-list"));
    assert!(!p.has("Button", "Show files"), "one press at a time");
    p.click("Button", "Show the earlier words");
    assert!(p.says("look") && p.has("Button", "open loot-list.txt"));
    assert!(p.says(gone) && !p.says("map-saturday"));
    p.click("Button", "Show files");
    assert!(p.has("Button", "open map-saturday.png"));
}

#[gpui::test]
fn a_file_that_may_be_removed_waits(cx: &mut TestAppContext) {
    let fake = in_conversation(Ok(Vec::new()));
    let held = shown_with(&[FileState::Waiting; 2]);
    fake.held.borrow_mut().insert(id(1), held);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    assert!(p.says("look"));
    assert!(!p.says("map-saturday"));
    assert!(p.says("Dilla is checking whether the files were removed since."));
    p.now_held(1, shown_with(&[FileState::Present; 2]));
    assert!(p.has("Button", "open map-saturday.png"));
    assert!(!p.says("Dilla is checking"));
}

/// The file goes while the save dialog asks where to.
#[gpui::test]
fn a_file_removed_meanwhile_is_not_written(cx: &mut TestAppContext) {
    let to = std::env::temp_dir().join(format!("dilla-reports-{}-gone", std::process::id()));
    let mut p = page(cx, in_conversation(Ok(b"loot".to_vec())));
    p.open("Reporter1");
    p.click("Button", "open loot-list.txt");
    p.state(|_| {});
    p.now_held(1, shown_with(&[FileState::Present, FileState::Removed]));
    let path = to.clone();
    p.cx.simulate_new_path_selection(move |_| Some(path));
    p.settle();
    assert!(!to.exists());
    assert!(p.desk.opened.borrow().is_empty(), "nor fetched");
}

/// N5: the message goes while the host hands the file over.
#[gpui::test]
fn a_file_that_comes_after_its_message_went_is_not_written(cx: &mut TestAppContext) {
    let to = std::env::temp_dir().join(format!("dilla-reports-{}-late", std::process::id()));
    let fake = in_conversation(Ok(b"loot".to_vec()));
    let (send, answer) = tokio::sync::oneshot::channel();
    *fake.held_back.borrow_mut() = Some(answer);
    let mut p = page(cx, fake);
    p.open("Reporter1");
    p.click("Button", "open loot-list.txt");
    let path = to.clone();
    p.cx.simulate_new_path_selection(move |_| Some(path));
    p.settle();
    assert_eq!(p.desk.opened.borrow().len(), 1, "it is on its way");
    p.state(|s| s.account.username = "ada".into());
    p.now_held(1, Held::Removed { channel: GENERAL });
    send.send(()).expect("somebody waits");
    p.settle();
    assert!(!to.exists());
}
