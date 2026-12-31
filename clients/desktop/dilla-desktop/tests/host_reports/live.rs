//! A report from the first press to the decision, in the running app against a real host that starts empty: Lin reports
//! Bea's message from its menu, and Carol, who runs the host, reads it in Settings.

use dilla_client::testing::host as world;
use dilla_desktop::strings::t;

use crate::live_support::{App, WAIT, says};

const WORDS: &str = "nobody asked you. stay home";

#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_message_is_reported_read_removed_and_decided_in_the_running_app() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_host("live-reports", "127.0.0.1:0", None);
    let invite = host.invites.last().unwrap().clone();
    let up = |name: &str, shown: &str| {
        rt.block_on(world::sign_up(&host, &invite, name, shown, "live-reports"))
    };
    let (bea, mut lin, mut carol) = (up("bea", "Bea"), up("lin", "Lin"), up("carol", "Carol"));
    world::community(&host, &bea, "Midgard", &[&lin, &carol]);
    host.set_host_admin(&carol, true);
    for person in [&bea, &lin, &carol] {
        world::clear_session(person);
    }
    let author = rt.block_on(world::start(&bea));
    let state = rt.block_on(world::wait_for(&author, WAIT, "#general", |s| {
        s.channels.iter().any(|c| c.name == "general")
    }));
    let general = state.channels.iter().find(|c| c.name == "general");
    let general = general.unwrap().id;

    // Nothing is reported yet.
    let mut carols = App::sign_in(&host, &mut carol, "carol");
    let mut lins = App::sign_in(&host, &mut lin, "lin");
    carols.app.press("ctrl-comma");
    carols.press(t("settingsRedesign.audience.host"));
    carols.until_says(t("hostReports.empty.title"));
    carols.keep("reports-empty");

    rt.block_on(author.send_text(general, WORDS.into()))
        .unwrap()
        .expect("queued");
    lins.until_says(WORDS);
    let rows = lins.app.elements();
    let row = rows.iter().rfind(|e| e.id.starts_with("message-row-"));
    let row = row.expect("the message's row").id.clone();
    lins.app.click(&row);
    lins.app.press("shift-f10");
    lins.app.wait_idle();
    lins.keep("report-menu");
    lins.press(t("report.menu"));
    lins.until_says(t("report.title"));
    lins.keep("report-dialog");
    lins.press(t("report.confirm"));
    lins.until_says(t("report.done.title"));
    lins.keep("report-sent");
    drop(lins);

    // Carol's page is asked for again when it is opened again.
    carols.press(t("settingsRedesign.audience.you"));
    carols.press(t("settingsRedesign.audience.host"));
    carols.until_says(WORDS);
    carols.keep("reports-one");
    carols.press("Lin");
    carols.until_says(t("hostReports.finding.verified"));
    carols.until_says(t("hostReports.goTo"));
    carols.keep("reports-open");

    // Bea takes it back.
    let shown = author.state().borrow().clone();
    let items = &shown.timelines[&general].items;
    let msg = items.iter().find(|i| i.body == WORDS).unwrap().msg_id;
    rt.block_on(author.messages().delete(general, msg.unwrap()))
        .unwrap()
        .expect("deleted");
    carols.until("the words to go", |tree| !says(tree, WORDS));
    carols.until_says(t("hostReports.message.removed"));
    carols.keep("reports-removed");
    carols.press(t("hostReports.message.show"));
    carols.until_says(WORDS);
    carols.press(t("hostReports.resolve"));
    carols.until_says(t("hostReports.reopen"));
    carols.until("the words to go again", |tree| !says(tree, WORDS));
    carols.keep("reports-resolved");
    author.stop();
}
