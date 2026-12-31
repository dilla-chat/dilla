//! A moderator takes a picture out of a message, then a whole message, in the running app against a real host with its Bot:
//! Ada owns the server; Bea wrote the messages and has the picture open while it goes.

use dilla_client::Client;
use dilla_client::features::attachments::NewFile;
use dilla_client::state::ChannelId;
use dilla_client::testing::host::{self as world, bot::cap, bot::enable_bot};
use dilla_desktop::strings::{t, tf};

use crate::live_support::{App, WAIT, says};

const MAP: &str = "the map from saturday, and who gets what";
const RUDE: &str = "nobody asked you. stay home";
const AGAIN: &str = "and take your maps with you";
const ADDRESS: &str = "it shows where Mira lives";
const REASON: &str = "rude, for the second time";

/// A picture of one colour.
fn picture(rgb: [u8; 3]) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    let picture = image::RgbImage::from_pixel(640, 400, image::Rgb(rgb));
    picture.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

async fn send(author: &Client, channel: ChannelId, words: &str, pictures: &[(&str, [u8; 3])]) {
    let tray = author.attachments().tray(channel);
    let file =
        |(name, rgb): &(&str, [u8; 3])| NewFile::from_bytes(name, "image/png", picture(*rgb));
    tray.add(pictures.iter().map(file).collect()).await.unwrap();
    let files = tray.take_all().unwrap();
    let sent = author
        .attachments()
        .send(channel, words.into(), files, None);
    sent.await.unwrap().expect("queued");
}

/// Chooses `entry` in the menu of the last row whose id starts with `row`.
fn from_menu_of(app: &mut App, row: &str, entry: &str) {
    app.app.rest();
    let rows = app.app.elements();
    let row = rows.iter().rfind(|e| e.id.starts_with(row));
    let row = row.expect("the row").id.clone();
    app.app.click(&row);
    app.app.press("shift-f10");
    app.app.wait_idle();
    app.press(entry);
}

/// Opens the dialog that removes the newest message for everyone.
fn ask_for_the_newest(app: &mut App) {
    from_menu_of(app, "message-row-", t("shell.message.moderateRemove"));
}

/// Types `reason` in the dialog and presses Remove.
fn remove(app: &mut App, reason: &str) {
    app.until_says(t("shell.moderation.reason.said"));
    app.app.type_focused(reason);
    app.app.wait_idle();
    app.app.click("message-moderate-confirm");
}

#[test]
#[ignore = "needs dillad with its Bot: target/dilla-testhost, target/dillabot, dilla-bot-core and the wasi core"]
fn a_moderator_removes_a_picture_and_messages_in_the_running_app() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    let host = world::start_bot_host("live-removals", "127.0.0.1:0");
    let invite = host.invites.last().unwrap().clone();
    let up = |name: &str, shown: &str| {
        rt.block_on(world::sign_up(&host, &invite, name, shown, "live-removals"))
    };
    let (mut ada, mut bea) = (up("ada", "Ada"), up("bea", "Bea"));
    let community = world::community(&host, &ada, "Midgard", &[&bea]);
    for person in [&ada, &bea] {
        world::clear_session(person);
    }
    let owner = rt.block_on(world::start(&ada));
    // Its moderation log is there once it may moderate.
    rt.block_on(enable_bot(&owner, community, cap::REMOVAL));
    let author = rt.block_on(world::start(&bea));
    let state = rt.block_on(world::wait_for(&author, WAIT, "#general", |s| {
        s.channels.iter().any(|c| c.name == "general")
    }));
    let general = state.channels.iter().find(|c| c.name == "general");
    let general = general.unwrap().id;
    for person in [&owner, &author] {
        let opened = rt.block_on(person.open_channel(general));
        opened.unwrap().expect("in the channel");
    }

    let mut adas = App::sign_in(&host, &mut ada, "ada");
    let mut beas = App::sign_in(&host, &mut bea, "bea");
    let pictures = [("house.png", [96, 60, 40]), ("loot.png", [40, 80, 110])];
    rt.block_on(send(&author, general, MAP, &pictures));
    let open = tf("shell.attachment.open", &[("name", "house.png")]);
    beas.press(&open);
    beas.until_says(t("shell.lightbox.save"));
    beas.keep("removal-1-bea-has-it-open");

    // The picture, from its own menu.
    adas.press(&tf("shell.attachment.more", &[("name", "house.png")]));
    adas.keep("removal-2-ada-menu");
    adas.press(t("shell.message.moderateRemove"));
    adas.until_says(t("shell.moderation.reason.said"));
    adas.keep("removal-3-ada-asked");
    remove(&mut adas, ADDRESS);
    adas.until_says(t("shell.moderation.removed.file"));
    adas.until_says(t("shell.moderation.evidenceSent"));
    adas.keep("removal-4-ada-done");
    beas.until_says(t("shell.lightbox.removed"));
    beas.keep("removal-5-bea-it-went");
    beas.press(t("shell.lightbox.close"));
    beas.until_says(t("shell.attachment.removed.said"));
    beas.until_says(MAP);
    beas.keep("removal-6-bea-log");
    adas.press(t("shell.moderation.done"));
    adas.until_says(t("shell.attachment.removed.said"));

    // A whole message. Its words are nowhere afterwards: Bea has its thread open, and the pinned messages over that.
    let rude = rt.block_on(author.send_text(general, RUDE.into()));
    let rude = rude.unwrap().expect("queued");
    adas.until_says(RUDE);
    beas.until_says(RUDE);
    from_menu_of(&mut beas, "message-row-", t("thread.open"));
    beas.until_says(t("thread.close"));
    rt.block_on(owner.messages().pin(general, rude, true))
        .unwrap()
        .expect("queued");
    rt.block_on(world::wait_for(&author, WAIT, "the pin", |s| {
        let rows = s.timelines[&general].items.iter();
        rows.clone().any(|i| i.msg_id == Some(rude) && i.pinned)
    }));
    from_menu_of(&mut beas, "channel-general", t("shell.pins.open"));
    let pinned = tf("shell.pins.title", &[("channel", "general")]);
    beas.until("the pin", |tree| {
        says(tree, &pinned) && says(tree, t("shell.pins.jump"))
    });
    beas.keep("removal-7-bea-thread-and-pins");
    ask_for_the_newest(&mut adas);
    remove(&mut adas, REASON);
    adas.until_says(t("shell.moderation.evidenceSent"));
    adas.press(t("shell.moderation.done"));
    let jump = t("shell.pins.jump");
    beas.until("the pin to go", |tree| {
        says(tree, &pinned) && !says(tree, jump)
    });
    beas.keep("removal-7-bea-the-pin-went");
    beas.press(t("shell.pins.close"));
    beas.until_says(t("thread.close"));
    for app in [&mut adas, &mut beas] {
        app.until_says(t("shell.message.deletedByModerator"));
        app.until("the words to go", |tree| !says(tree, RUDE));
    }
    beas.keep("removal-7-bea-message-removed");

    // The Bot is away: the message goes, its reason waits under the log until it is back.
    host.stop_bot();
    rt.block_on(author.send_text(general, AGAIN.into()))
        .unwrap()
        .expect("queued");
    adas.until_says(AGAIN);
    ask_for_the_newest(&mut adas);
    remove(&mut adas, REASON);
    adas.until_says(t("shell.moderation.removed"));
    adas.keep("removal-8-ada-bot-away");
    adas.app.press("escape");
    let again = format!("{}, ", t("shell.moderation.retryEvidence"));
    let named = |tree: &dilla_parity::a11y::Tree| {
        let mut names = tree.nodes.iter().filter_map(|n| n.name());
        names.find(|n| n.starts_with(&again)).map(str::to_owned)
    };
    let tree = adas.until("the reason's row", |tree| named(tree).is_some());
    adas.keep("removal-9-ada-reason-waits");
    host.start_bot();
    adas.press(&named(&tree).unwrap());
    adas.until_says(t("shell.moderation.evidenceSent"));
    adas.press(t("shell.moderation.done"));
    adas.until("the row to go", |tree| named(tree).is_none());

    // What the log keeps: the reasons, and none of the words.
    adas.app.type_text("composer", "/modlog");
    adas.app.press("enter");
    adas.app.wait_idle();
    adas.app.press("enter");
    adas.press(t("admin.bot.moderationLog.load"));
    // A page holds one case, and which comes first is not told. All three are asked for.
    let cases = |tree: &dilla_parity::a11y::Tree| {
        let names = tree.nodes.iter().filter_map(|n| n.name());
        let cases = names.filter(|n| n.starts_with("remove \u{b7} "));
        cases.collect::<Vec<_>>().join("\n")
    };
    for n in 1..3 {
        adas.until("the next case", |tree| cases(tree).lines().count() == n);
        adas.press(t("admin.bot.moderationLog.more"));
    }
    let log = adas.until("three cases", |tree| cases(tree).lines().count() == 3);
    let kept = cases(&log);
    assert_eq!(kept.matches(ADDRESS).count(), 1, "{kept}");
    assert_eq!(kept.matches(REASON).count(), 2, "{kept}");
    for words in [RUDE, AGAIN, "house.png"] {
        assert!(!says(&log, words), "{words}");
    }
    adas.keep("removal-10-ada-modlog");
    author.stop();
    owner.stop();
}
