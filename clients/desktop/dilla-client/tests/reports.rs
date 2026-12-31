//! Reports (`features::reports`) against a real dillad: Bob writes, Alice reports, and Carol, who runs the host and is in
//! none of its servers, reads the queue.
//!
//! `#[ignore]`d as every test on a real dillad is: a plain `cargo test` needs no Go toolchain.

#[path = "support/world.rs"]
mod world;

use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::attachments::NewFile;
use dilla_client::features::preview::LinkPreview;
use dilla_client::features::reports::{
    Filing, Finding, REPORT_CHANGED, Report, ReportStatus, Reporter, Shown,
};
use dilla_client::state::attachments::TrayPhase;
use dilla_client::state::{ChannelId, GroupId, MessageId, TimelineItemState};
use dilla_client::sync::GroupRow;
use dilla_client::sync::api::with_core;
use world::*;

const WAIT: Duration = Duration::from_secs(60);

/// A message a client shows, and where.
struct Seen {
    channel: ChannelId,
    group: GroupId,
    seq: u64,
    shown: Shown,
}

struct World {
    host: Host,
    carol: Person,
    channel: ChannelId,
    alice: Client,
    bob: Client,
    bob_id: [u8; 16],
}

async fn world(tag: &str) -> World {
    let (host, a, b, c) = two_people(tag).await;
    let invite = host.invites.last().unwrap().clone();
    let carol = sign_up(&host, &invite, "carol", tag).await;
    set_host_admin(&host, &carol, true);
    let (alice, bob) = (start(&a).await, start(&b).await);
    let channel = general(&alice, c).await;
    general(&bob, c).await;
    both_in(&alice, &bob, channel).await;
    World {
        host,
        carol,
        channel,
        alice,
        bob,
        bob_id: b.user_id,
    }
}

fn database(host: &Host) -> rusqlite::Connection {
    let db = rusqlite::Connection::open(host.database()).unwrap();
    db.busy_timeout(Duration::from_secs(10)).unwrap();
    db
}

fn set_host_admin(host: &Host, who: &Person, on: bool) {
    let changed = database(host).execute(
        "UPDATE users SET flags = ?1 WHERE id = ?2",
        rusqlite::params![i64::from(on), who.user_id.as_slice()],
    );
    assert_eq!(changed.unwrap(), 1);
}

fn count(host: &Host, table: &str) -> i64 {
    database(host)
        .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// `body` as `client` shows it, stored.
async fn shown(client: &Client, channel: ChannelId, body: &str) -> Seen {
    let find = |s: &dilla_client::state::AppState| {
        let items = &s.timelines.get(&channel)?.items;
        let i = items
            .iter()
            .find(|i| i.body == body && i.state == TimelineItemState::Ok && i.seq.is_some())?;
        let (msg, body) = (i.msg_id?, i.body.clone());
        Some((i.seq?, Shown { msg, body }))
    };
    let s = wait_for(client, WAIT, body, |s| find(s).is_some()).await;
    let (seq, shown) = find(&s).unwrap();
    let group = with_core(&client.core_handle(), move |c| {
        GroupRow::decode_all(&c.groups().unwrap())
            .unwrap()
            .iter()
            .find(|r| r.kind == 0 && r.target_id == channel.0)
            .expect("the channel's group")
            .group_id
    })
    .await;
    Seen {
        channel,
        group: GroupId(group),
        seq,
        shown,
    }
}

async fn edit(client: &Client, channel: ChannelId, msg: MessageId, body: &str) {
    let edited = client.messages().edit(channel, msg, body.to_owned()).await;
    edited.unwrap().expect("the edit is taken");
}

async fn send_file(client: &Client, channel: ChannelId, body: &str) {
    let tray = client.attachments().tray(channel);
    let (name, mime) = ("notes.bin", "application/octet-stream");
    tray.add(vec![NewFile::from_bytes(name, mime, vec![7; 100])])
        .await
        .expect("the tray takes the file");
    wait_for(client, WAIT, "the uploaded file", |s| {
        let t = s.attachments.tray(channel);
        t.len() == 1 && t[0].phase == TrayPhase::Ready
    })
    .await;
    let files = tray.take_all().expect("the file is ready");
    let sent = client
        .attachments()
        .send(channel, body.to_owned(), files, None)
        .await;
    sent.unwrap().expect("queued");
}

async fn report(client: &Client, m: &Seen) -> Filing {
    client
        .reports()
        .file_report(m.channel, m.seq, m.shown.clone())
        .wait()
        .await
        .expect("an answer")
}

async fn queue(client: &Client) -> Vec<Report> {
    let page = client.reports().list_reports(100, None).wait().await;
    let page = page.expect("the queue");
    assert!(page.from_start && !page.more);
    page.reports
}

/// Carol's client, once it knows what she may do.
async fn host_admin(w: &World) -> Client {
    let carol = start(&w.carol).await;
    wait_for(&carol, WAIT, "the flag and the features", |s| {
        s.reports.host_admin && s.reports.features.withholds_reports()
    })
    .await;
    carol
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_member_files_a_report_and_an_admin_reads_it() {
    let w = world("reports-file").await;
    let sent = w.bob.send_text(w.channel, "something bad".into()).await;
    sent.unwrap().expect("queued");
    let m = shown(&w.alice, w.channel, "something bad").await;
    let reports = w.alice.reports();
    assert_eq!(reports.reported_at(m.channel, m.seq).wait().await, Ok(None));
    assert_eq!(report(&w.alice, &m).await, Filing::Sent);
    let at = reports.reported_at(m.channel, m.seq).wait().await.unwrap();
    assert!(at.is_some());

    let carol = host_admin(&w).await;
    let rows = queue(&carol).await;
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert!(row.reporter == Reporter::Named("alice".into()));
    assert_eq!(row.author.as_deref(), Some("bob"));
    assert_eq!((row.group, row.seq), (m.group, m.seq));
    assert_eq!(row.channel, Some(w.channel));
    let place = row.place.as_ref().expect("where it was written");
    assert_eq!((&*place.channel, &*place.community), ("general", "gpui"));
    assert_eq!(
        (row.finding, row.status),
        (Finding::Verified, ReportStatus::Open)
    );
    assert_eq!(row.message.as_ref().unwrap().body, "something bad");

    let mut seen = ReportStatus::Open;
    for to in [
        ReportStatus::Resolved,
        ReportStatus::Dismissed,
        ReportStatus::Open,
    ] {
        let set = carol.reports().set_report_status(row.id, seen, to, "seen");
        set.wait().await.expect("taken");
        assert_eq!(queue(&carol).await[0].status, to);
        seen = to;
    }
    // Decided on what is no longer so: the host leaves it.
    let (was, to) = (ReportStatus::Resolved, ReportStatus::Dismissed);
    let late = carol.reports().set_report_status(row.id, was, to, "late");
    let refused = late.wait().await.expect_err("somebody was first");
    assert_eq!((refused.status, &*refused.code), (409, REPORT_CHANGED));
    assert_eq!(queue(&carol).await[0].status, ReportStatus::Open);

    // Sent again while it is open, as after a lost answer: the same report. Settled, the next one is new.
    assert_eq!(report(&w.alice, &m).await, Filing::Sent);
    let same = queue(&carol).await;
    assert_eq!((same.len(), same[0].id), (1, row.id));
    let settled =
        carol
            .reports()
            .set_report_status(row.id, ReportStatus::Open, ReportStatus::Resolved, "");
    settled.wait().await.expect("taken");
    assert_eq!(report(&w.alice, &m).await, Filing::Sent);

    // The page after the first report, and after one nobody filed.
    let first = carol.reports().list_reports(1, None).wait().await.unwrap();
    assert!(first.more && first.reports.len() == 1);
    let before = Some(first.reports[0].id);
    let next = carol.reports().list_reports(5, before).wait().await;
    let next = next.unwrap();
    assert_eq!(
        (next.reports.len(), next.from_start, next.more),
        (1, false, false)
    );
    assert_ne!(Some(next.reports[0].id), before);
    let nobodys = Some(dilla_client::state::ReportId([9; 16]));
    let again = carol.reports().list_reports(5, nobodys).wait().await;
    let again = again.unwrap();
    assert_eq!((again.reports.len(), again.from_start), (2, true));
    for client in [carol, w.alice, w.bob] {
        stop(client).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_member_is_not_a_host_admin_and_never_asks_for_the_list() {
    let w = world("reports-member").await;
    let s = wait_for(&w.alice, WAIT, "the profile", |s| {
        s.profile.presence_choice.is_some()
    })
    .await;
    assert!(!s.reports.host_admin && s.reports.features.withholds_reports());
    let refused = w.alice.reports().list_reports(100, None).wait().await;
    // Status 0: refused here, by no answer of the host.
    let refused = refused.expect_err("not theirs to read");
    assert_eq!((refused.status, refused.forbidden()), (0, true));
    stop(w.alice).await;
    stop(w.bob).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn losing_the_flag_drops_the_list() {
    let w = world("reports-flag").await;
    let carol = host_admin(&w).await;
    assert!(queue(&carol).await.is_empty());
    set_host_admin(&w.host, &w.carol, false);
    let refused = carol.reports().list_reports(100, None).wait().await;
    let refused = refused.expect_err("not theirs any more");
    assert_eq!((refused.status, refused.forbidden()), (403, true));
    wait_for(&carol, WAIT, "the lost flag", |s| !s.reports.host_admin).await;
    let refused = carol.reports().list_reports(100, None).wait().await;
    assert_eq!(refused.expect_err("nor asked for").status, 0);

    // Given back, it is there at the next connection.
    set_host_admin(&w.host, &w.carol, true);
    carol.disconnect();
    carol.reconnect();
    wait_for(&carol, WAIT, "the flag", |s| s.reports.host_admin).await;
    assert!(queue(&carol).await.is_empty());
    for client in [carol, w.alice, w.bob] {
        stop(client).await;
    }
}

/// Retention deletes a message's ciphertext at the host and keeps its fingerprint; the devices keep the message.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn an_old_direct_message_can_be_reported() {
    let w = world("reports-dm").await;
    let dm = w.alice.dms().open_dm(dilla_client::state::UserId(w.bob_id));
    let dm = dm.await.unwrap().expect("the DM");
    let opened = w.alice.dms().open(dm).await;
    opened.unwrap().expect("Alice's group");
    wait_for(&w.bob, WAIT, "Bob's DM", |s| s.dms.get(dm).is_some()).await;
    w.bob.dms().open(dm).await.unwrap().expect("Bob joins");
    let sent = w.bob.dms().send_text(dm, "an old threat".into());
    sent.await.unwrap().expect("queued");
    let m = shown(&w.alice, dm, "an old threat").await;

    let group = m.group.0;
    let pruned = database(&w.host).execute(
        "DELETE FROM mls_app_messages WHERE group_id = ?1",
        [group.as_slice()],
    );
    assert!(pruned.unwrap() > 0);
    assert!(count(&w.host, "message_fingerprints") > 0);
    assert_eq!(report(&w.alice, &m).await, Filing::Sent);

    let carol = host_admin(&w).await;
    let rows = queue(&carol).await;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].finding, Finding::Verified);
    assert_eq!(rows[0].message.as_ref().unwrap().body, "an old threat");
    assert_eq!(rows[0].channel, Some(dm));
    assert!(rows[0].place.is_none(), "a direct message has no server");
    for client in [carol, w.alice, w.bob] {
        stop(client).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_message_edited_since_it_was_shown_is_not_sent() {
    let w = world("reports-edit").await;
    let sent = w.bob.send_text(w.channel, "first words".into()).await;
    sent.unwrap().expect("queued");
    let first = shown(&w.alice, w.channel, "first words").await;
    edit(&w.bob, w.channel, first.shown.msg, "second words").await;
    let second = shown(&w.alice, w.channel, "second words").await;
    assert_eq!(second.seq, first.seq);
    assert_eq!(second.shown.msg, first.shown.msg);
    assert_eq!(report(&w.alice, &first).await, Filing::Changed);

    edit(&w.bob, w.channel, first.shown.msg, "third words").await;
    let third = shown(&w.alice, w.channel, "third words").await;
    assert_eq!(report(&w.alice, &second).await, Filing::Changed);
    assert_eq!(count(&w.host, "reports"), 0, "nothing left this device");
    let at = w.alice.reports().reported_at(first.channel, first.seq);
    assert_eq!(at.wait().await, Ok(None));

    assert_eq!(report(&w.alice, &third).await, Filing::Sent);
    assert_eq!(count(&w.host, "reports"), 1);

    // Removed since.
    let removed = w.bob.messages().delete(w.channel, first.shown.msg).await;
    removed.unwrap().expect("the delete is taken");
    wait_for(&w.alice, WAIT, "the removal", |s| {
        let items = &s.timelines[&w.channel].items;
        items
            .iter()
            .any(|i| i.seq == Some(first.seq) && i.state == TimelineItemState::Deleted)
    })
    .await;
    assert_eq!(report(&w.alice, &third).await, Filing::TooLate);
    assert_eq!(count(&w.host, "reports"), 1);
    stop(w.alice).await;
    stop(w.bob).await;
}

/// Whatever a report hands over, the host's own check confirms it: plain, with a link preview, with a file, and an edited
/// message with a file, both of whose parts are sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_real_host_verifies_what_is_sent() {
    let w = world("reports-verify").await;
    let sent = w.bob.send_text(w.channel, "plain".into()).await;
    sent.unwrap().expect("queued");
    let link = "https://example.org/a";
    let preview = LinkPreview {
        url: link.into(),
        title: "a page".into(),
        description: "about it".into(),
        image: None,
    };
    let sent = w
        .bob
        .send_text_with_previews(w.channel, link.into(), vec![preview.clone()]);
    sent.await.unwrap().expect("queued");
    send_file(&w.bob, w.channel, "caption").await;
    let plain = shown(&w.alice, w.channel, "plain").await;
    let linked = shown(&w.alice, w.channel, link).await;
    let file = shown(&w.alice, w.channel, "caption").await;
    for m in [&plain, &linked, &file] {
        assert_eq!(report(&w.alice, m).await, Filing::Sent, "{}", m.seq);
    }
    edit(&w.bob, w.channel, file.shown.msg, "innocent caption").await;
    let edited = shown(&w.alice, w.channel, "innocent caption").await;
    assert_eq!(report(&w.alice, &edited).await, Filing::Sent);

    let carol = host_admin(&w).await;
    let rows = queue(&carol).await;
    assert!(rows.iter().all(|r| r.finding == Finding::Verified));
    let read = |r: &Report| {
        let m = r.message.as_ref().expect("a message");
        (m.body.clone(), m.kind, m.files.len(), r.seq)
    };
    let mut got: Vec<_> = rows.iter().map(read).collect();
    got.sort();
    // On a slow machine a commit of the group can come between two messages, so no seq is counted from another.
    let edit_seq = rows.iter().map(|r| r.seq).max().unwrap();
    assert!(edit_seq > file.seq);
    let mut want = vec![
        ("plain".to_owned(), 0, 0, plain.seq),
        (link.to_owned(), 0, 0, linked.seq),
        // Sent twice, alone and with its edit: one open report.
        ("caption".to_owned(), 0, 1, file.seq),
        ("innocent caption".to_owned(), 1, 0, edit_seq),
    ];
    want.sort();
    assert_eq!(got, want);
    let find = |body: &str| {
        let row = rows.iter().find(|r| read(r).0 == body).unwrap();
        row.message.clone().unwrap()
    };
    assert!(find(link).previews == [preview]);
    assert_eq!(find("innocent caption").edit_of, Some(file.shown.msg));
    let file = &find("caption").files[0].file;
    assert_eq!((file.name.as_str(), file.size), ("notes.bin", 100));
    for client in [carol, w.alice, w.bob] {
        stop(client).await;
    }
}
