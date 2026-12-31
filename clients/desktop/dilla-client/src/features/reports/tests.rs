use std::time::Duration;

use dilla_core::bot::{FileRemovalProof, RemovalProof};
use dilla_core::cbor::Encoder;
use dilla_core::client::{ClientCore, RemovalFeedEntry};
use dilla_core::envelope::{Attachment, Preview};
use dilla_core::ids::{CommunityId, DeviceId, MsgId};

use super::*;
use crate::client::tests::{
    Published, SEED_CHANNEL, SEED_COMMUNITY, SEED_GROUP, await_removals, hold_removals,
    offline_inner_on, open_removals, request_with_file, seed_signer, seeded_community_store,
    seeded_state, send_own, send_own_request,
};
use crate::state::messages::FileState;
use crate::state::reports::Features;
use crate::sync::api::{decode_instance, with_core};
use crate::sync::requests::script::{Script, refusal, response};

const REPORTER: [u8; 16] = [0xb2; 16];
const CHANNEL: ChannelId = ChannelId(SEED_CHANNEL);
/// The seqs of [`World::edited`]'s message with a file and of its edit.
const WITH_FILE: u64 = 3;
const EDIT: u64 = 4;
const ROOT_TEXT: &str = "the root message";

fn shown(msg: [u8; 16], body: &str) -> Shown {
    Shown {
        msg: MessageId(msg),
        body: body.to_owned(),
    }
}

/// The seq a report's body names.
fn seq_of(body: &[u8]) -> u64 {
    decode_strict(body, |d| {
        d.array(4)?;
        d.skip()?;
        let seq = d.uint()?;
        d.skip()?;
        d.skip()?;
        Ok(seq)
    })
    .expect("a report")
}

fn envelope(kind: EnvelopeType, body: &str) -> Envelope {
    Envelope {
        v: 1,
        msg_id: MsgId::from_bytes([0x01; 16]),
        kind,
        thread_id: None,
        reply_to: (kind == EnvelopeType::Edit).then(|| MsgId::from_bytes([0x02; 16])),
        body: body.to_owned(),
        attachments: Vec::new(),
        previews: Vec::new(),
        k_f: [0x4b; 32],
    }
}

fn row(n: u8, envelope: &[u8]) -> Vec<Value> {
    vec![
        Value::Bytes(vec![n; 16]),
        Value::Bytes(REPORTER.to_vec()),
        Value::Bytes(SEED_GROUP.to_vec()),
        Value::Uint(7),
        Value::Bytes(envelope.to_vec()),
        Value::Text("verified".into()),
        Value::Uint(0),
        Value::Uint(1_800_000_000),
    ]
}

fn words(body: &str) -> Vec<u8> {
    envelope(EnvelopeType::Message, body).encode().unwrap()
}

/// The row of a host that withholds reports.
fn full_row(n: u8, reporter: Value) -> Vec<Value> {
    let mut row = row(n, &words("hello"));
    row.extend([
        reporter,
        Value::Text("Author".into()),
        Value::Bytes(vec![0xcc; 16]),
        Value::Array(vec![
            Value::Text("general".into()),
            Value::Text("Home".into()),
        ]),
    ]);
    row
}

fn queue(rows: Vec<Vec<Value>>) -> Vec<u8> {
    Value::Array(rows.into_iter().map(Value::Array).collect()).encode()
}

fn one(row: Vec<Value>) -> Report {
    let mut rows = reports(&queue(vec![row]), &HashSet::new()).expect("it decodes");
    assert_eq!(rows.len(), 1);
    rows.remove(0)
}

// ---- what a page reads as ----

#[test]
fn a_row_decodes_with_eight_elements_and_with_more() {
    let old = one(row(9, &words("hello")));
    assert_eq!(old.id, ReportId([9; 16]));
    assert_eq!((old.group, old.seq), (GroupId(SEED_GROUP), 7));
    assert_eq!(old.status, ReportStatus::Open);
    assert_eq!(old.created, 1_800_000_000);
    let message = old.message.expect("it reads");
    assert_eq!((message.body.as_str(), message.kind), ("hello", 0));
    assert_eq!(message.edit_of, None);
    assert!(old.reporter == Reporter::Unknown);
    assert!(old.author.is_none() && old.channel.is_none() && old.place.is_none());

    let known = HashSet::from([UserId(REPORTER)]);
    let named = reports(&queue(vec![row(9, b"")]), &known)
        .unwrap()
        .remove(0);
    assert!(named.reporter == Reporter::Known(UserId(REPORTER)));

    let mut later = full_row(9, Value::Text("Reporter".into()));
    for extra in [false, true] {
        if extra {
            later.push(Value::Array(vec![Value::Uint(1)]));
        }
        let new = one(later.clone());
        assert!(new.reporter == Reporter::Named("Reporter".into()));
        assert_eq!(new.author.as_deref(), Some("Author"));
        assert_eq!(new.channel, Some(ChannelId([0xcc; 16])));
        let place = new.place.expect("a place");
        assert_eq!((&*place.channel, &*place.community), ("general", "Home"));
    }

    // A deleted account, an author the host does not know, a direct message; the same to someone who knows them.
    let mut gone = full_row(9, Value::Null);
    gone[9] = Value::Null;
    gone[11] = Value::Null;
    let gone = reports(&queue(vec![gone]), &known).unwrap().remove(0);
    assert!(gone.reporter == Reporter::Left);
    assert!(gone.author.is_none() && gone.place.is_none() && gone.channel.is_some());

    let mut short = row(9, b"");
    short.pop();
    assert!(reports(&queue(vec![short]), &known).is_err());
}

#[test]
fn an_edits_report_names_the_message_it_edits_and_a_files_report_opens_it() {
    let edit = envelope(EnvelopeType::Edit, "new words").encode().unwrap();
    let edit = one(row(9, &edit)).message.expect("an edit");
    assert_eq!((edit.kind, edit.edit_of), (1, Some(MessageId([0x02; 16]))));

    // A reply is no edit.
    let mut reply = envelope(EnvelopeType::Message, "a reply");
    reply.reply_to = Some(MsgId::from_bytes([0x02; 16]));
    let reply = one(row(9, &reply.encode().unwrap())).message.unwrap();
    assert_eq!((reply.kind, reply.edit_of), (0, None));

    let file = one(row(9, &with_everything().encode().unwrap())).message;
    let file = file.expect("a message").files.remove(0).file;
    assert_eq!((file.size, file.name.as_str()), (12, "canary-name.png"));
    assert_eq!((file.blob_id, *file.key), ([0x51; 32], [0x6b; 32]));
    assert_eq!((file.nonce, file.w, file.h), ([0x52; 12], Some(3), Some(4)));
}

#[test]
fn the_seven_findings_decode_and_an_unknown_one_is_other() {
    for (word, finding) in [
        ("verified", Finding::Verified),
        ("envelope_malformed", Finding::EnvelopeMalformed),
        ("no_commitment_stored", Finding::NoCommitmentStored),
        ("commitment_mismatch", Finding::CommitmentMismatch),
        ("franking_key_unknown", Finding::KeyUnknown),
        ("franking_key_unavailable", Finding::KeyUnavailable),
        ("tag_mismatch", Finding::TagMismatch),
        ("a_later_finding", Finding::Other),
        ("Verified", Finding::Other),
        ("", Finding::Other),
    ] {
        let mut row = row(9, b"");
        row[5] = Value::Text(word.into());
        assert_eq!(one(row).finding, finding, "{word}");
    }
}

#[test]
fn an_unknown_status_costs_its_own_row_only() {
    let mut rows = vec![row(1, b""), row(2, b""), row(3, b""), row(4, b"")];
    for (row, status) in rows.iter_mut().zip([0, 3, 1, 2]) {
        row[6] = Value::Uint(status);
    }
    let rows = reports(&queue(rows), &HashSet::new()).expect("the page reads");
    let read: Vec<_> = rows.iter().map(|r| r.status).collect();
    use ReportStatus::{Dismissed, Open, Other, Resolved};
    assert_eq!(read, [Open, Other, Resolved, Dismissed]);
}

#[test]
fn an_envelope_that_does_not_decode_still_lists() {
    let rows = vec![row(1, b"no envelope"), row(2, b""), row(3, &words("hello"))];
    let rows = reports(&queue(rows), &HashSet::new()).expect("the page reads");
    let reads: Vec<bool> = rows.iter().map(|r| r.message.is_some()).collect();
    assert_eq!(reads, [false, false, true]);
}

fn with_everything() -> Envelope {
    let mut e = envelope(EnvelopeType::Message, "canary-body");
    e.attachments = vec![Attachment {
        blob_id: [0x51; 32],
        key: [0x6b; 32],
        nonce: [0x52; 12],
        size: 12,
        mime: "image/canary-type".into(),
        w: Some(3),
        h: Some(4),
        thumb: None,
        name: "canary-name.png".into(),
    }];
    e.previews = vec![Preview {
        url: "https://canary.example/".into(),
        title: "canary-title".into(),
        description: "canary-description".into(),
        image: None,
    }];
    e
}

#[test]
fn no_report_type_prints_what_it_holds() {
    let mut row = full_row(9, Value::Text("canary-reporter".into()));
    row[4] = Value::Bytes(with_everything().encode().unwrap());
    row[9] = Value::Text("canary-author".into());
    row[11] = Value::Array(vec![
        Value::Text("canary-channel".into()),
        Value::Text("canary-community".into()),
    ]);
    let report = one(row);
    let message = report.message.clone().unwrap();
    let mut printed = vec![
        format!("{:?}", message.files[0]),
        format!("{:?}", message.previews),
        format!("{message:?}"),
        format!("{:?}", report.place),
        format!("{:?}", report.reporter),
        format!("{:?}", Reporter::Known(UserId(REPORTER))),
        format!("{report:?} {report:#?}"),
    ];
    let page = ReportPage {
        reports: vec![report],
        from_start: true,
        more: false,
        cap: 1,
    };
    printed.push(format!("{page:?} {:?}", Some(&page)));
    for text in printed {
        // The key as numbers and as hex, the reporter's id, and every text.
        for secret in [
            "canary", "107, 107", "6b6b", "4b4b", "75, 75", "b2b2", "178, 178",
        ] {
            assert!(!text.contains(secret), "{secret} in {text}");
        }
    }
}

#[test]
fn the_instance_document_reads_with_and_without_features() {
    let mut doc = vec![
        Value::Array(vec![Value::Uint(8)]),
        Value::Array(vec![Value::Uint(1)]),
        Value::Array(vec![Value::Uint(1)]),
        Value::Bytes(vec![1; 16]),
        Value::Uint(1),
        Value::Text("home".into()),
        Value::Uint(0),
        Value::Array(vec![]),
        Value::Uint(1),
        Value::Bytes(vec![2; 16]),
        Value::Bytes(vec![3; 32]),
    ];
    let read = |doc: &[Value]| {
        let raw = Value::Array(doc.to_vec()).encode();
        let f = decode_instance(&raw).expect("it reads").features;
        // The sign-in screens read the same document.
        crate::features::factors::InstanceDoc::decode(&raw).expect("it reads there too");
        (f.withholds_reports(), f.file_removals())
    };
    assert_eq!(read(&doc), (false, false), "11 elements");
    doc.push(Value::Array(vec![]));
    assert_eq!(read(&doc), (false, false), "12 elements");
    doc.push(Value::Uint(1));
    assert_eq!(read(&doc), (true, false));
    doc[12] = Value::Uint(3);
    doc.push(Value::Text("later".into()));
    assert_eq!(read(&doc), (true, true), "a later host");
    // A host that says nothing this app understands is still a host.
    doc[12] = Value::Null;
    assert_eq!(read(&doc), (false, false));
}

// ---- over a scripted socket ----

struct World {
    /// The id of the seeded message at seq 1.
    root: [u8; 16],
    store: Arc<std::sync::Mutex<rusqlite::Connection>>,
    script: Arc<Script>,
    inner: Arc<Inner>,
    reports: Reports,
    published: Published,
    /// What the app shows.
    state: tokio::sync::watch::Sender<Arc<AppState>>,
    _dir: tempfile::TempDir,
}

/// A client of an account that runs the host (or not), on a host with `features`. Its socket is not up yet.
fn world(host_admin: bool, features: u64) -> World {
    let (store, root) = seeded_community_store();
    let mut state = seeded_state();
    state.reports.host_admin = host_admin;
    state.communities_loaded = true;
    state.reports.features = Features::of(Some(&Value::Uint(features)));
    let (state, shown) = tokio::sync::watch::channel(Arc::new(state));
    let (inner, published, dir) = offline_inner_on(store.clone(), shown);
    open_removals(&inner);
    let script = Arc::new(Script::default());
    inner.api().socket().attach_sink(Some(script.clone()));
    World {
        root,
        store,
        script,
        reports: Reports {
            inner: inner.clone(),
        },
        inner,
        published,
        state,
        _dir: dir,
    }
}

fn admin(features: u64) -> World {
    let w = world(true, features);
    w.up();
    w
}

impl World {
    /// Changes what the app has read of its servers.
    fn listing(&self, change: impl FnOnce(&mut AppState)) {
        let mut state = (**self.state.borrow()).clone();
        change(&mut state);
        self.state.send_replace(Arc::new(state));
    }

    fn up(&self) {
        self.inner.api().socket().on_ready("incarnation".into());
    }

    /// Answers the `n`th request.
    async fn answer(&self, n: usize, status: u16, body: &[u8]) {
        let (id, _) = self.script.request(n).await;
        self.inner
            .api()
            .socket()
            .on_response(&response(id, status, body));
    }

    async fn core<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut ClientCore) -> T + Send + 'static,
    ) -> T {
        with_core(self.inner.engine().core(), f).await
    }

    /// Reports the seeded message.
    fn press_root(&self) -> Reply<Filing> {
        self.reports
            .file_report(CHANNEL, 1, shown(self.root, ROOT_TEXT))
    }

    /// A message with a file at [`WITH_FILE`], and its edit at [`EDIT`]: as the timeline shows it.
    async fn edited(&self) -> Shown {
        self.core(|c| {
            let request = request_with_file("the caption", None);
            let id = send_own_request(c, SEED_GROUP, WITH_FILE, &request);
            edit(c, &id, EDIT, "another caption");
            shown(id, "another caption")
        })
        .await
    }

    async fn filed(&self, seq: u64) -> bool {
        self.reports.reported_at(CHANNEL, seq).wait().await.unwrap() > Some(1_700_000_000)
    }
}

fn attachment(n: u8) -> Attachment {
    Attachment {
        blob_id: [n; 32],
        key: [0x6b; 32],
        nonce: [0x52; 12],
        size: 12,
        mime: "image/png".into(),
        w: None,
        h: None,
        thumb: None,
        name: "a.png".into(),
    }
}

fn edit(c: &mut ClientCore, target: &[u8; 16], seq: u64, body: &str) {
    let mut e = Encoder::new();
    e.array(5)
        .uint(1)
        .opt_bytes(Some(target))
        .text(body)
        .array(0)
        .opt_bytes(None);
    send_own_request(c, SEED_GROUP, seq, &e.into_vec());
}

fn rows(ids: std::ops::Range<u8>) -> Vec<u8> {
    queue(ids.map(|n| full_row(n, Value::Null)).collect())
}

fn ids(page: &ReportPage) -> Vec<u8> {
    page.reports.iter().map(|r| r.id.0[0]).collect()
}

fn too_large() -> Vec<u8> {
    refusal("E_FRAME_LIMIT", None)
}

#[tokio::test]
async fn a_page_too_large_is_asked_for_again_with_fewer() {
    let w = admin(0);
    let reply = w.reports.list_reports(1000, None);
    w.answer(0, 413, &too_large()).await;
    w.answer(1, 413, &too_large()).await;
    w.answer(
        2,
        200,
        &queue((0..250).map(|n| row(n as u8, b"")).collect()),
    )
    .await;
    let page = reply.wait().await.expect("a page");
    let asked: Vec<String> = (0..3).map(|n| w.script.route(n)).collect();
    assert_eq!(
        asked,
        [
            "/v1/reports?limit=1000",
            "/v1/reports?limit=500",
            "/v1/reports?limit=250"
        ]
    );
    assert_eq!((page.reports.len(), page.cap, page.more), (250, 250, false));

    // One report that does not fit alone is a refusal, not an endless question.
    let reply = w.reports.list_reports(1, None);
    w.answer(3, 413, &too_large()).await;
    assert_eq!(reply.wait().await.unwrap_err().code, "E_FRAME_LIMIT");
    assert_eq!(w.script.written(), 4);
}

/// A host without `before` is asked for more, and never by a parameter it does not know.
#[tokio::test]
async fn an_older_host_is_asked_for_a_longer_page() {
    let w = admin(0);
    for (n, (asked, sent, got, more)) in [(2, 2, 2, true), (4, 4, 3, false), (9999, 1000, 3, false)]
        .into_iter()
        .enumerate()
    {
        let reply = w.reports.list_reports(asked, Some(ReportId([5; 16])));
        w.answer(n, 200, &rows(0..got)).await;
        let page = reply.wait().await.unwrap();
        assert_eq!(w.script.route(n), format!("/v1/reports?limit={sent}"));
        assert_eq!((page.from_start, page.more), (true, more), "asked {asked}");
        assert_eq!(page.cap, MAX_ASKED);
    }
}

#[tokio::test]
async fn a_page_follows_the_last_one_and_only_an_empty_one_is_the_end() {
    let w = admin(1);
    let last = ReportId([2; 16]);
    let after = |n: u8, limit| format!("/v1/reports?limit={limit}&before={}", hex_of(n));

    // As many as asked for: there may be more.
    let reply = w.reports.list_reports(3, None);
    w.answer(0, 200, &rows(0..3)).await;
    let page = reply.wait().await.unwrap();
    assert_eq!(
        (page.from_start, page.more, page.cap),
        (true, true, usize::MAX)
    );
    assert_eq!(ids(&page), [0, 1, 2]);

    // Fewer, and one after them: the host's size bound ended the page.
    let reply = w.reports.list_reports(3, Some(last));
    w.answer(1, 200, &rows(3..5)).await;
    w.answer(2, 200, &rows(5..6)).await;
    let page = reply.wait().await.unwrap();
    assert_eq!((page.from_start, page.more), (false, true));
    assert_eq!(ids(&page), [3, 4]);
    assert_eq!(w.script.route(1), after(2, 3));
    assert_eq!(w.script.route(2), after(4, 1));

    // Fewer, and none after them.
    let reply = w.reports.list_reports(3, Some(ReportId([4; 16])));
    w.answer(3, 200, &rows(5..6)).await;
    w.answer(4, 200, &rows(0..0)).await;
    assert!(!reply.wait().await.unwrap().more);

    // The report it was to follow is gone: from the start again.
    let reply = w.reports.list_reports(3, Some(last));
    w.answer(5, 400, &refusal("E_INVALID_REQUEST", None)).await;
    w.answer(6, 200, &rows(0..0)).await;
    let page = reply.wait().await.unwrap();
    assert_eq!(w.script.route(6), "/v1/reports?limit=3");
    assert_eq!((page.from_start, page.more), (true, false));
}

fn hex_of(n: u8) -> String {
    ReportId([n; 16]).hex()
}

#[tokio::test]
async fn who_does_not_run_the_host_asks_it_nothing() {
    let w = world(false, 1);
    w.up();
    let refused = w.reports.list_reports(100, None).wait().await.unwrap_err();
    assert!(refused.forbidden());
    let id = ReportId([1; 16]);
    let status = w
        .reports
        .set_report_status(id, ReportStatus::Open, ReportStatus::Resolved, "");
    assert!(status.wait().await.unwrap_err().forbidden());
    assert_eq!(w.script.written(), 0);
}

#[tokio::test]
async fn a_refusal_takes_the_flag_and_a_signed_out_account_never_gets_it_back() {
    let mut w = admin(1);
    let mut state = seeded_state();
    let account = |flags| {
        Value::Array(vec![
            Value::Bytes(vec![2; 16]),
            Value::Text("dag".into()),
            Value::Text(String::new()),
            Value::Uint(0),
            Value::Uint(flags),
        ])
        .encode()
    };
    for (flags, want) in [(1, true), (0, false), (2, false), (3, true)] {
        on_account_read(&w.inner, &account(flags));
        w.published.apply(&mut state);
        assert_eq!(state.reports.host_admin, want, "flags {flags}");
    }
    on_account_read(&w.inner, b"garbled");
    w.published.apply(&mut state);
    assert!(state.reports.host_admin, "nothing was learnt");

    // Refused at the first question, and between a short page and the one more it is asked for: no page either way.
    let mut n = 0;
    for page_first in [false, true] {
        state.reports.host_admin = true;
        let reply = w.reports.list_reports(10, None);
        if page_first {
            w.answer(n, 200, &rows(0..1)).await;
            n += 1;
        }
        w.answer(n, 403, &refusal("E_FORBIDDEN", None)).await;
        n += 1;
        assert!(reply.wait().await.unwrap_err().forbidden());
        w.published.apply(&mut state);
        assert!(!state.reports.host_admin);
        assert!(state.reports.refused, "by the host's own word");
        on_account_read(&w.inner, &account(1));
        w.published.apply(&mut state);
        assert!(!state.reports.refused);
    }

    // Lost while a page was on its way, by a sign-out or another read of the account: the page is dropped.
    let reply = w.reports.list_reports(1, None);
    w.script.request(n).await;
    w.state.send_replace(Arc::new(seeded_state()));
    w.answer(n, 200, &rows(0..1)).await;
    assert!(reply.wait().await.unwrap_err().forbidden());

    for phase in [AccountPhase::Revoked, AccountPhase::Failed] {
        state.account.phase = phase;
        on_account_read(&w.inner, &account(1));
        w.published.apply(&mut state);
        assert!(!state.reports.host_admin, "{phase:?}");
    }
}

#[tokio::test]
async fn a_status_change_carries_its_note_and_one_the_host_would_refuse_is_not_sent() {
    let w = admin(1);
    let id = ReportId([1; 16]);
    // 1024 characters of two bytes each.
    let bad = ["a\0b".to_owned(), "x".repeat(1025), "å".repeat(1024)];
    use ReportStatus::{Dismissed, Open, Other, Resolved};
    let bad = bad.map(|note| (Resolved, Open, note));
    // Nor a status this app does not know.
    for (seen, to, note) in bad
        .into_iter()
        .chain([(Open, Other, String::new()), (Other, Open, String::new())])
    {
        let reply = w.reports.set_report_status(id, seen, to, &note);
        let refused = reply.wait().await.unwrap_err();
        assert_eq!(refused.to_string(), "E_INVALID_REQUEST (0)");
    }
    assert_eq!(w.script.written(), 0);
    let later = w.state.borrow().clone();
    let mut older = (*later).clone();
    older.reports.features = Features::default();
    let older = Arc::new(older);
    for (n, (host, seen, to, wire, note)) in [
        (&later, Open, Resolved, vec![1, 0], "x".repeat(1024)),
        (&later, Resolved, Dismissed, vec![2, 1], "å".repeat(512)),
        (&later, Dismissed, Open, vec![0, 2], String::new()),
        // An older host knows two elements.
        (&older, Open, Resolved, vec![1], String::new()),
    ]
    .into_iter()
    .enumerate()
    {
        w.state.send_replace(host.clone());
        let reply = w.reports.set_report_status(id, seen, to, &note);
        w.answer(n, 204, b"").await;
        reply.wait().await.expect("taken");
        assert_eq!(w.script.method(n), "PATCH");
        assert_eq!(w.script.route(n), format!("/v1/reports/{}", id.hex()));
        let mut want = vec![Value::Uint(wire[0]), Value::Text(note)];
        want.extend(wire.get(1).map(|seen| Value::Uint(*seen)));
        let want = Value::Array(want);
        assert_eq!(w.script.body(n), want.encode());
    }
}

// ---- filing ----

#[tokio::test]
async fn each_answer_of_the_host_ends_the_press_its_own_way() {
    for (status, code, want) in [
        (201, "", Filing::Sent),
        (404, "E_NOT_FOUND", Filing::NotTaken),
        (400, "E_INVALID_REQUEST", Filing::NotTaken),
        (413, "E_TOO_LARGE", Filing::NotTaken),
        (500, "E_INTERNAL", Filing::Unknown),
        (507, "E_STORAGE_FULL", Filing::Unknown),
    ] {
        let w = world(false, 0);
        w.up();
        let reply = w.press_root();
        w.answer(0, status, &refusal(code, None)).await;
        assert_eq!(reply.wait().await.unwrap(), want, "{status}");
        assert_eq!(w.filed(1).await, want == Filing::Sent, "{status}");
        assert_eq!(w.script.written(), 1, "{status}");
        assert_eq!(
            (w.script.method(0), w.script.route(0)),
            ("POST".to_owned(), "/v1/reports".to_owned())
        );
        let body = w.script.body(0);
        assert_eq!(seq_of(&body), 1);
        let want = w.core(|c| c.report_bodies(&SEED_GROUP, 1)).await;
        assert_eq!(vec![body], want.unwrap().bodies);
    }
}

/// A 429 may answer the second write of a report that landed, so it says nothing of the report.
#[tokio::test(start_paused = true)]
async fn a_host_that_asks_to_wait_all_along_leaves_it_unknown() {
    let w = world(false, 0);
    w.up();
    let wait = tokio::spawn(w.press_root().wait());
    let mut n = 0;
    while !wait.is_finished() {
        if w.script.written() > n {
            w.answer(n, 429, &refusal("E_RATE_LIMITED", Some(1000)))
                .await;
            n += 1;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(wait.await.unwrap().unwrap(), Filing::Unknown);
    assert!(n > 1);
    assert!(!w.filed(1).await);
}

#[tokio::test]
async fn an_edited_message_with_a_file_is_two_reports() {
    for (second, want) in [
        (201, Filing::Sent),
        (404, Filing::SentPart),
        (500, Filing::SentRestUnknown),
    ] {
        let w = world(false, 0);
        w.up();
        let edited = w.edited().await;
        let reply = w.reports.file_report(CHANNEL, WITH_FILE, edited);
        w.answer(0, 201, b"\x80").await;
        w.answer(1, second, b"").await;
        assert_eq!(reply.wait().await.unwrap(), want, "{second}");
        let sent: Vec<_> = (0..2).map(|n| seq_of(&w.script.body(n))).collect();
        assert_eq!(sent, [EDIT, WITH_FILE], "the text first");
        // Remembered by the message, whichever part was taken.
        assert!(w.filed(WITH_FILE).await);
        assert!(!w.filed(EDIT).await);
    }
    // The text was refused: the first version does not go alone.
    let w = world(false, 0);
    w.up();
    let edited = w.edited().await;
    let reply = w.reports.file_report(CHANNEL, WITH_FILE, edited);
    w.answer(0, 404, b"").await;
    assert_eq!(reply.wait().await.unwrap(), Filing::NotTaken);
    assert_eq!(w.script.written(), 1);
    assert!(!w.filed(WITH_FILE).await);
}

#[tokio::test]
async fn only_what_the_dialog_showed_is_sent() {
    let w = world(false, 0);
    w.up();
    let edited = w.edited().await;
    let press = |seq, shown| w.reports.file_report(CHANNEL, seq, shown).wait();
    let reads = |body: &str| Shown {
        body: body.to_owned(),
        ..edited.clone()
    };
    for other in ["the caption", "another caption ", ""] {
        let press = press(WITH_FILE, reads(other)).await;
        assert_eq!(press.unwrap(), Filing::Changed, "{other:?}");
    }
    let root = shown(w.root, "the root");
    assert_eq!(press(1, root).await.unwrap(), Filing::Changed);
    // An edit is no message, and neither is a seq nobody wrote at.
    for nothing in [EDIT, 77] {
        let press = press(nothing, edited.clone()).await;
        assert_eq!(press.unwrap(), Filing::TooLate);
    }
    let elsewhere = shown(w.root, ROOT_TEXT);
    let elsewhere = w.reports.file_report(ChannelId([9; 16]), 1, elsewhere);
    assert_eq!(elsewhere.wait().await.unwrap(), Filing::TooLate);
    // Removed since.
    w.core(|c| c.message_deleted(&SEED_GROUP, WITH_FILE).map(drop).unwrap())
        .await;
    let removed = press(WITH_FILE, edited.clone()).await;
    assert_eq!(removed.unwrap(), Filing::TooLate);
    // The app may show nothing of the group now: its removals were not read.
    hold_removals(&w.inner, SEED_GROUP);
    assert_eq!(w.press_root().wait().await.unwrap(), Filing::TooLate);
    assert_eq!(w.script.written(), 0);
}

/// While the dialog is open the host lists a direct message's group for the channel. A private message has the seq of the
/// one that was shown there, and even its words: it is not sent.
#[tokio::test]
async fn a_host_that_swaps_the_group_gets_no_other_message() {
    const PRIVATE: [u8; 16] = [0xd1; 16];
    for private in ["a private line", ROOT_TEXT] {
        let w = world(false, 0);
        w.up();
        w.core(move |c| {
            let signer = seed_signer();
            c.group_create(&PRIVATE, None, &[0xd2; 16], 1, &signer)
                .unwrap();
            c.group_registered(&PRIVATE, 1).unwrap();
            send_own(c, PRIVATE, 1, private, None);
            c.report_bodies(&PRIVATE, 1).expect("it could be reported");
        })
        .await;
        // `Channel::text_group_id` is the host's word; the client takes its own row's group. Were it another one all the
        // same, the message is not the one that was shown.
        let taken = AtomicBool::new(false);
        let press = file(&w.inner, PRIVATE, 1, shown(w.root, ROOT_TEXT), &taken);
        assert_eq!(press.await.unwrap(), Filing::TooLate);
        assert_eq!(w.script.written(), 0);
    }
}

/// What a timeline shows is what its report carries, wherever this device has the message from: a press on an unchanged
/// message is never [`Filing::Changed`].
#[tokio::test]
async fn a_shown_message_reads_as_its_report_does() {
    use crate::state::ChannelGroupState;
    use crate::state::messages::{build_timeline, decode_timeline};
    // Live, restored from the archive, shared by another member.
    for provenance in 0..3 {
        let w = world(false, 0);
        w.up();
        let edited = w.edited().await;
        let odd = " two\n\nlines, *marks* <#0a> \u{1f600}\u{200d} e\u{301}  ";
        w.core(move |c| send_own(c, SEED_GROUP, 5, odd, None)).await;
        let moved = w.store.lock().unwrap().execute(
            "UPDATE app_messages SET provenance = ?1, shared_by = CASE ?1 WHEN 2 THEN sender_user END",
            [provenance],
        );
        assert!(moved.unwrap() >= 4);
        let raw = w.core(|c| c.timeline(&SEED_GROUP, 0, 50).unwrap()).await;
        let rows = decode_timeline(&raw).expect("rows");
        let channel = ChannelId(SEED_CHANNEL);
        let ready = ChannelGroupState::Active;
        let shows = build_timeline(channel, ready, &rows, &[], [2; 16], [9; 16], 50).items;
        let bodies: Vec<&str> = shows.iter().map(|i| i.body.as_str()).collect();
        assert_eq!(bodies, [ROOT_TEXT, &*edited.body, odd], "{provenance}");
        for (n, item) in shows.iter().enumerate() {
            let shown = Shown {
                msg: item.msg_id.unwrap(),
                body: item.body.clone(),
            };
            let first = [0, 1, 3][n];
            let press = w.reports.file_report(CHANNEL, item.seq.unwrap(), shown);
            w.answer(first, 201, b"\x80").await;
            if item.edited {
                w.answer(first + 1, 201, b"\x80").await;
            }
            assert_eq!(press.wait().await.unwrap(), Filing::Sent, "{provenance}");
        }
        assert_eq!(w.script.written(), 4);
    }
}

#[test]
fn a_shown_message_prints_no_text() {
    let printed = format!("{:?}", shown([1; 16], "canary-body"));
    assert!(!printed.contains("canary"), "{printed}");
}

/// A press while the connection is down ends unsent, and nothing of it leaves when the connection is back.
#[tokio::test(start_paused = true)]
async fn an_unsent_report_is_never_sent_later() {
    let w = world(false, 0);
    let press = w.press_root().wait().await;
    assert_eq!(press.unwrap(), Filing::Offline);
    w.up();
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(w.script.written(), 0);
    assert!(!w.filed(1).await);

    // The next press sends one. Taken is taken, however much a later host says about it.
    let reply = w.press_root();
    w.answer(0, 201, &[0x80; 5000]).await;
    assert_eq!(reply.wait().await.unwrap(), Filing::Sent);
    assert_eq!(w.script.written(), 1);
}

/// After a reconnect the removals are read before anything stored is used: a message removed meanwhile is not sent.
#[tokio::test(start_paused = true)]
async fn a_press_while_the_removals_are_read_sends_nothing() {
    let w = world(false, 0);
    w.up();
    await_removals(&w.inner);
    assert_eq!(w.press_root().wait().await.unwrap(), Filing::Offline);
    open_removals(&w.inner);
    tokio::time::sleep(Duration::from_secs(600)).await;
    assert_eq!(w.script.written(), 0);
}

/// The connection went after the report was written, and the host is another process when it is back.
#[tokio::test]
async fn a_lost_answer_is_unknown() {
    let lose = |w: &World| {
        w.inner.api().socket().on_down();
        w.inner.api().socket().on_ready("another".into());
    };
    let w = world(false, 0);
    w.up();
    let reply = w.press_root();
    w.script.request(0).await;
    lose(&w);
    assert_eq!(reply.wait().await.unwrap(), Filing::Unknown);
    assert_eq!(w.script.written(), 1, "not sent again");
    assert!(!w.filed(1).await, "nothing is claimed");

    let w = world(false, 0);
    w.up();
    let edited = w.edited().await;
    let reply = w.reports.file_report(CHANNEL, WITH_FILE, edited);
    w.answer(0, 201, b"\x80").await;
    w.script.request(1).await;
    lose(&w);
    assert_eq!(reply.wait().await.unwrap(), Filing::SentRestUnknown);
    assert_eq!(w.script.written(), 2);
    assert!(w.filed(WITH_FILE).await);
}

/// The dialog has its answer after 30 s at the latest, with the connection up or down; what was sent is still followed.
#[tokio::test(start_paused = true)]
async fn a_press_ends_within_thirty_seconds_and_a_later_answer_is_noted() {
    for down in [false, true] {
        let w = world(false, 0);
        w.up();
        let pressed = tokio::time::Instant::now();
        let reply = w.press_root();
        w.script.request(0).await;
        if down {
            w.inner.api().socket().on_down();
        }
        assert_eq!(reply.wait().await.unwrap(), Filing::Unknown);
        let after = pressed.elapsed();
        assert!((29..=31).contains(&after.as_secs()), "{after:?}, {down}");
        assert!(!w.filed(1).await);
        // The same request, so the host knows it again.
        let n = usize::from(down);
        w.up();
        let (_, key) = w.script.request(n).await;
        assert!(key.is_some() && key == w.script.request(0).await.1);
        w.answer(n, 201, b"\x80").await;
        while !w.filed(1).await {
            assert!(pressed.elapsed() < Duration::from_secs(60), "never noted");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert_eq!(w.script.written(), n + 1);
    }

    // The text was taken in time, and only the rest is open.
    let w = world(false, 0);
    w.up();
    let edited = w.edited().await;
    let pressed = tokio::time::Instant::now();
    let reply = w.reports.file_report(CHANNEL, WITH_FILE, edited);
    w.answer(0, 201, b"\x80").await;
    assert_eq!(reply.wait().await.unwrap(), Filing::SentRestUnknown);
    assert!(pressed.elapsed().as_secs() <= 31);
}

/// The channel's group is looked up in the core, which may be busy for long. A dialog waits for that too.
#[tokio::test(start_paused = true)]
async fn a_press_ends_within_thirty_seconds_while_the_core_is_busy() {
    let w = world(false, 0);
    w.up();
    let (free, held) = std::sync::mpsc::channel::<()>();
    let (busy, is_busy) = tokio::sync::oneshot::channel();
    let core = w.inner.engine().core().clone();
    let holder = tokio::spawn(async move {
        with_core(&core, move |_| {
            let _ = busy.send(());
            let _ = held.recv();
        })
        .await;
    });
    is_busy.await.unwrap();
    let reply = w.press_root();
    tokio::task::yield_now().await;
    tokio::time::advance(ANSWER_WITHIN + Duration::from_secs(1)).await;
    let ended = std::pin::pin!(reply.wait());
    let ended = tokio::select! {
        biased;
        ended = ended => Some(ended.unwrap()),
        () = async { for _ in 0..1000 { tokio::task::yield_now().await } } => None,
    };
    free.send(()).unwrap();
    holder.await.unwrap();
    assert_eq!(ended, Some(Filing::Unknown));
}

/// Whoever asks, and whatever became of the dialog: only a report that was taken whole ends the doubt.
#[tokio::test(start_paused = true)]
async fn a_report_that_may_have_arrived_is_remembered() {
    let w = world(false, 0);
    let msg = MessageId(w.root);
    let unsure = || w.inner.unsure_reports().holds(msg);
    // Nothing was written: there is no doubt.
    w.press_root().wait().await.unwrap();
    assert!(!unsure());
    w.up();
    drop(w.press_root());
    w.script.request(0).await;
    assert!(unsure(), "on its way, and its dialog is gone");
    w.inner.api().socket().on_down();
    w.inner.api().socket().on_ready("another".into());
    let later = w.press_root();
    w.answer(1, 404, b"").await;
    assert_eq!(later.wait().await.unwrap(), Filing::NotTaken);
    assert!(w.reports.may_have_arrived(msg), "of the first press");
    let whole = w.press_root();
    w.answer(2, 201, b"\x80").await;
    assert_eq!(whole.wait().await.unwrap(), Filing::Sent);
    assert!(!unsure());
}

#[test]
fn only_a_whole_report_ends_the_doubt() {
    use Filing::*;
    let msg = MessageId([7; 16]);
    let all = [
        Sent,
        SentPart,
        SentRestUnknown,
        NotTaken,
        Changed,
        TooLate,
        Offline,
        Unknown,
    ];
    for before in [false, true] {
        for how in all {
            let doubts = UnsureReports::default();
            if before {
                doubts.begin(msg);
            }
            assert_eq!(doubts.begin(msg), before);
            doubts.end(msg, before, how);
            let holds = match how {
                Sent => false,
                Unknown | SentRestUnknown => true,
                _ => before,
            };
            assert_eq!(doubts.holds(msg), holds, "{before}, {how:?}");
            assert!(!doubts.holds(MessageId([8; 16])));
        }
    }
}

// ---- where a reported message is on this device ----

/// A report that says `envelope` was sent at `seq`.
fn sought_at(group: [u8; 16], seq: u64, envelope: &[u8]) -> Sought {
    let mut row = row(1, envelope);
    row[2] = Value::Bytes(group.to_vec());
    row[3] = Value::Uint(seq);
    one(row).sought().expect("it reads as a message")
}

/// A report of `msg` at `seq`, with words that nobody sent.
fn sought_of(
    group: [u8; 16],
    seq: u64,
    kind: EnvelopeType,
    msg: [u8; 16],
    target: Option<[u8; 16]>,
) -> Sought {
    let e = Envelope {
        msg_id: MsgId::from_bytes(msg),
        reply_to: target.map(MsgId::from_bytes),
        ..envelope(kind, "words")
    };
    sought_at(group, seq, &e.encode().unwrap())
}

impl World {
    /// The envelope this device stores at `seq`.
    fn envelope_at(&self, seq: u64) -> Vec<u8> {
        let store = self.store.lock().unwrap();
        let row = "SELECT envelope FROM app_messages WHERE group_id = ?1 AND seq = ?2";
        store
            .query_row(row, (SEED_GROUP.as_slice(), seq as i64), |r| r.get(0))
            .expect("a stored envelope")
    }

    /// A true report of what was sent at `seq`.
    fn sent_at(&self, seq: u64) -> Sought {
        sought_at(SEED_GROUP, seq, &self.envelope_at(seq))
    }

    /// The author of the message at `from` sends `change`d words again at `seq`, under the same id.
    fn sent_again(&self, from: u64, seq: u64, change: impl FnOnce(&mut Envelope)) {
        let mut e = Envelope::decode(&self.envelope_at(from)).unwrap();
        change(&mut e);
        let store = self.store.lock().unwrap();
        store
            .execute_batch(&format!(
                "CREATE TEMP TABLE again AS SELECT * FROM app_messages WHERE seq = {from}; \
                 UPDATE again SET seq = {seq};"
            ))
            .unwrap();
        store
            .execute(
                "UPDATE again SET envelope = ?1, body = ?2",
                (e.encode().unwrap(), e.body.as_str()),
            )
            .unwrap();
        store
            .execute_batch("INSERT INTO app_messages SELECT * FROM again; DROP TABLE again;")
            .unwrap();
    }

    async fn held(&self, sought: Sought) -> Held {
        let all = self.reports.look_up(vec![sought]).wait().await.unwrap();
        assert_eq!(all.len(), 1);
        all[0]
    }

    /// Sends a reply in the thread of `root`.
    async fn reply(&self, root: [u8; 16], seq: u64) -> [u8; 16] {
        self.core(move |c| {
            let mut e = Encoder::new();
            e.array(5)
                .uint(0)
                .opt_bytes(None)
                .text("a reply")
                .array(0)
                .opt_bytes(Some(&root));
            send_own_request(c, SEED_GROUP, seq, &e.into_vec())
        })
        .await
    }

    async fn fold(&self, kind: u64, target: [u8; 16], seq: u64) {
        self.core(move |c| {
            let mut e = Encoder::new();
            e.array(5)
                .uint(kind)
                .opt_bytes(Some(&target))
                .text(if kind == 1 { "changed" } else { "" })
                .array(0)
                .opt_bytes(None);
            send_own_request(c, SEED_GROUP, seq, &e.into_vec());
        })
        .await;
    }
}

const DELETE: u64 = 2;

fn shown_at(seq: u64, thread: Option<MessageId>) -> Held {
    Held::Shown {
        channel: CHANNEL,
        seq,
        thread,
        files: HeldFiles::default(),
    }
}

fn edited_at(seq: u64, thread: Option<MessageId>) -> Held {
    Held::Edited {
        channel: CHANNEL,
        seq,
        thread,
        files: HeldFiles::default(),
    }
}

const GONE: Held = Held::Removed { channel: CHANNEL };
const ABSENT: Held = Held::NotHeld { channel: CHANNEL };
const DIFFERS: Held = Held::Differs { channel: CHANNEL };

#[tokio::test]
async fn a_reported_message_is_the_one_at_its_place() {
    let w = admin(1);
    let first = w.sent_at(1);
    assert_eq!(w.held(first).await, shown_at(1, None));
    // Nothing is held at the place the host names.
    let nowhere = sought_at(SEED_GROUP, u64::MAX, &w.envelope_at(1));
    assert_eq!(w.held(nowhere).await, ABSENT);
    // A conversation this device is not in.
    let elsewhere = sought_at([0x99; 16], 1, &w.envelope_at(1));
    assert_eq!(w.held(elsewhere).await, Held::NotInConversation);

    // A reply in a thread, and the edits of both: each finds its original, whose first words are the earlier ones now.
    let reply = w.reply(w.root, 3).await;
    let root = Some(MessageId(w.root));
    let in_thread = w.sent_at(3);
    assert_eq!(w.held(in_thread).await, shown_at(3, root));
    w.fold(1, w.root, 4).await;
    w.fold(1, reply, 5).await;
    let (edit, reply_edit) = (w.sent_at(4), w.sent_at(5));
    assert_eq!(w.held(edit).await, shown_at(1, None));
    assert_eq!(w.held(reply_edit).await, shown_at(3, root));
    assert_eq!(w.held(first).await, edited_at(1, None));
    assert_eq!(w.held(in_thread).await, edited_at(3, root));
    // And so are those of the first edit after a second.
    w.fold(1, w.root, 6).await;
    assert_eq!(w.held(edit).await, edited_at(1, None));
    assert_eq!(w.held(w.sent_at(6)).await, shown_at(1, None));

    // Removed since: the message, and a report of its edit too.
    w.fold(DELETE, reply, 7).await;
    assert_eq!(w.held(in_thread).await, GONE);
    assert_eq!(w.held(reply_edit).await, GONE);
    w.fold(DELETE, w.root, 8).await;
    assert_eq!(w.held(first).await, GONE);
    assert_eq!(w.held(edit).await, GONE);
}

/// The finding and the envelope are both the host's word: what this device has decides.
#[tokio::test]
async fn words_that_differ_from_those_held_do_not_show() {
    let w = admin(1);
    let made_up = |change: &dyn Fn(&mut Envelope)| {
        let mut e = Envelope::decode(&w.envelope_at(1)).unwrap();
        change(&mut e);
        sought_at(SEED_GROUP, 1, &e.encode().unwrap())
    };
    let file = |e: &mut Envelope| e.attachments.push(attachment(0x50));
    for (what, sought) in [
        ("other words", made_up(&|e| e.body = "never sent".into())),
        ("another file", made_up(&file)),
        (
            "another message's id",
            made_up(&|e| e.msg_id = MsgId::from_bytes([0xee; 16])),
        ),
    ] {
        assert_eq!(w.held(sought).await, DIFFERS, "{what}");
    }
    // The same of an edit: this one changed nothing here.
    w.fold(1, w.root, 4).await;
    let edit = sought_of(SEED_GROUP, 4, EnvelopeType::Edit, [0xed; 16], Some(w.root));
    assert_eq!(w.held(edit).await, DIFFERS);
}

/// A second message under an id that is already used is its own message: another one that shows says nothing of it.
#[tokio::test]
async fn a_second_message_under_the_same_id_stands_for_itself() {
    let w = admin(1);
    w.sent_again(1, 20, |e| e.body = "other words".into());
    let (first, second) = (w.sent_at(1), w.sent_at(20));
    assert_eq!(w.held(first).await, shown_at(1, None));
    assert_eq!(w.held(second).await, shown_at(20, None));
    w.removal_read(1, 20).await;
    assert_eq!(w.held(second).await, GONE);
    assert_eq!(w.held(first).await, shown_at(1, None));
}

impl World {
    /// The feed's entry `revision`, whose signer this device cannot check: the message at `seq` was removed.
    async fn removal_read(&self, revision: u64, seq: u64) {
        let proof = RemovalProof {
            request_id: MsgId::from_bytes([revision as u8; 16]),
            actor_user: dilla_core::ids::UserId::from_bytes([0x77; 16]),
            actor_device: DeviceId::from_bytes([2; 16]),
            community_id: CommunityId::from_bytes(SEED_COMMUNITY),
            group_id: MsgId::from_bytes(SEED_GROUP),
            target_seq: seq,
            expires: 1_800_000_030,
        };
        let entry = RemovalFeedEntry {
            revision,
            proof: proof.encode().unwrap(),
            signature: [0; 64],
            accepted_at: 1_800_000_000,
        };
        self.core(move |c| c.ingest_removals(&SEED_GROUP, &[entry]).unwrap())
            .await;
    }
}

/// N1 of the page's second review: a message that was removed before this device stored it has no row with its id.
#[tokio::test]
async fn a_message_removed_before_it_was_stored_is_removed() {
    let w = admin(1);
    let of = |seq, kind, target| sought_of(SEED_GROUP, seq, kind, [0xee; 16], target);
    let message = of(9, EnvelopeType::Message, None);
    assert_eq!(w.held(message).await, ABSENT, "nothing says so yet");
    w.removal_read(1, 9).await;
    assert_eq!(w.held(message).await, GONE);
    // The seq of an edit is not its original's: nothing is known of that one.
    let edit = of(9, EnvelopeType::Edit, Some([0xef; 16]));
    assert_eq!(w.held(edit).await, ABSENT);

    // A removal that could not be checked hides the message, and the report of its edit finds the same.
    w.fold(1, w.root, 4).await;
    let (root, edit) = (w.sent_at(1), w.sent_at(4));
    w.removal_read(2, 1).await;
    assert_eq!(w.held(root).await, GONE);
    assert_eq!(w.held(edit).await, GONE);
    // The place holds another message, which was removed: that says nothing of the one the report names.
    assert_eq!(w.held(of(1, EnvelopeType::Message, None)).await, DIFFERS);
}

#[tokio::test]
async fn nothing_is_said_of_a_message_this_device_may_not_show() {
    let w = admin(1);
    let sought = w.sent_at(1);
    await_removals(&w.inner);
    let channel = Some(CHANNEL);
    assert_eq!(w.held(sought).await, Held::Waiting { channel });
    open_removals(&w.inner);
    // Its removals could not be read: the account is in the conversation all the same.
    hold_removals(&w.inner, SEED_GROUP);
    assert_eq!(w.held(sought).await, Held::Unchecked { channel });
    // It is not, once the server or the channel is not listed.
    w.listing(|s| s.channels.clear());
    assert_eq!(w.held(sought).await, Held::NotInConversation);
    // And nobody knows that before the servers were read.
    w.listing(|s| s.communities_loaded = false);
    let nowhere = Held::Waiting { channel: None };
    assert_eq!(w.held(sought).await, nowhere);
    let elsewhere = sought_at([0x99; 16], 1, &w.envelope_at(1));
    assert_eq!(w.held(elsewhere).await, nowhere);
    let shown = format!("{:?}", Held::Removed { channel: CHANNEL });
    assert_eq!(shown, "Removed");
}

/// The account may be in a conversation whose row cannot be read.
#[tokio::test]
async fn a_conversation_that_cannot_be_read_is_not_checked() {
    let w = admin(1);
    let sought = w.sent_at(1);
    let checks = (w.inner.stored_check(), w.inner.engine().files().clone());
    let held = w.core(move |c| held::held(c, &checks, None, &sought)).await;
    assert_eq!(held, Held::Unchecked { channel: None });
}

/// A file that a moderator removed from a message that stays, and one whose removals are not read yet.
#[tokio::test]
async fn a_removed_file_of_a_message_that_shows_is_known() {
    let w = admin(1);
    w.core(|c| {
        let request = request_with_file("the caption", None);
        send_own_request(c, SEED_GROUP, WITH_FILE, &request)
    })
    .await;
    // The same words and file again, under the same id: what is removed from the one stays in the other.
    w.sent_again(WITH_FILE, 20, |e| e.attachments.push(attachment(0x52)));
    let first = w.sent_at(WITH_FILE);
    let sought = w.sent_at(20);
    let states = async || {
        let held = w.held(sought).await;
        let files = held.files().expect("it shows");
        (files.state(0), files.state(1), files.state(2), held.open())
    };
    let here = FileState::Present;
    let waits = FileState::Waiting;
    assert_eq!(states().await, (waits, waits, here, true));
    w.inner.engine().files().host(false);
    assert_eq!(states().await, (here, here, here, false));
    let before = w.held(sought).await.files().unwrap();
    let proof = FileRemovalProof {
        request_id: MsgId::from_bytes([9; 16]),
        actor_user: dilla_core::ids::UserId::from_bytes([0x77; 16]),
        actor_device: DeviceId::from_bytes([2; 16]),
        community_id: CommunityId::from_bytes(SEED_COMMUNITY),
        group_id: MsgId::from_bytes(SEED_GROUP),
        target_seq: 20,
        blob_ids: vec![[0x52; 32]],
        expires: 1_800_000_030,
    };
    let entry = RemovalFeedEntry {
        revision: 1,
        proof: proof.encode().unwrap(),
        signature: [0; 64],
        accepted_at: 1_800_000_000,
    };
    w.core(move |c| {
        c.ingest_unchecked_file_removal(&SEED_GROUP, &entry)
            .unwrap()
    })
    .await;
    let gone = FileState::RemovalUnchecked;
    assert_eq!(states().await, (here, gone, here, false));
    let now = w.held(sought).await.files().unwrap();
    assert!(now.lost_since(before) && !now.lost_since(now) && !before.lost_since(now));
    assert_eq!(w.held(first).await, shown_at(WITH_FILE, None));
}

/// R1 of the page's third review: the account is in a channel whose group this device has not joined yet.
#[tokio::test]
async fn a_conversation_this_device_still_joins_is_waited_for() {
    let w = admin(1);
    let sought = sought_at([0x99; 16], 1, &w.envelope_at(1));
    assert_eq!(w.held(sought).await, Held::NotInConversation);
    w.listing(|s| {
        let mut other = s.channels[0].clone();
        other.id = ChannelId([0x98; 16]);
        other.text_group_id = Some(GroupId([0x99; 16]));
        s.channels.push(other);
    });
    let channel = Some(ChannelId([0x98; 16]));
    assert_eq!(w.held(sought).await, Held::Waiting { channel });
}

/// A removed message is not said to be somewhere else while the servers are not read, and is found once they are.
#[tokio::test]
async fn after_a_start_a_removed_message_is_waited_for() {
    let w = admin(1);
    let sought = w.sent_at(1);
    w.fold(DELETE, w.root, 4).await;
    let listed = (**w.state.borrow()).clone();
    w.listing(|s| {
        s.communities_loaded = false;
        s.communities.clear();
        s.channels.clear();
    });
    let first = w.held(sought).await;
    assert_eq!(first, Held::Waiting { channel: None });
    w.listing(|s| *s = listed.clone());
    let then = w.held(sought).await.after(Some(first));
    assert_eq!(then, Held::Removed { channel: CHANNEL });
}

#[test]
fn not_knowing_never_undoes_what_was_known() {
    let channel = CHANNEL;
    let known = Some(channel);
    let (removed, not_held) = (Held::Removed { channel }, Held::NotHeld { channel });
    let waiting = Held::Waiting { channel: known };
    let unchecked = Held::Unchecked { channel: known };
    let shown = Held::Shown {
        channel,
        seq: 1,
        thread: None,
        files: HeldFiles::default(),
    };
    let edited = Held::Edited {
        channel,
        seq: 1,
        thread: None,
        files: HeldFiles::default(),
    };
    let differs = Held::Differs { channel };
    let all = [
        removed,
        waiting,
        unchecked,
        not_held,
        differs,
        shown,
        edited,
        Held::NotInConversation,
    ];
    for now in all {
        assert_eq!(now.after(None), now);
        // Only the message itself, seen again, ends that it was removed.
        let want = if now == shown || now == edited {
            now
        } else {
            removed
        };
        assert_eq!(now.after(Some(removed)), want, "{now:?}");
        // An earlier answer stands, but not that this device is not in the conversation: it is, when it waits for it.
        let stands = match now {
            Held::NotInConversation => waiting,
            now => now,
        };
        assert_eq!(waiting.after(Some(now)), stands, "{now:?}");
        if now != removed {
            assert_eq!(unchecked.after(Some(now)), unchecked, "{now:?}");
            assert_eq!(removed.after(Some(now)), removed, "{now:?}");
        }
    }
}

#[tokio::test]
async fn many_reports_are_looked_up_in_their_order() {
    let w = admin(1);
    let sought: Vec<_> = (0..70u64)
        .map(|n| match n % 2 {
            0 => w.sent_at(1),
            _ => sought_of(SEED_GROUP, 1, EnvelopeType::Message, [n as u8; 16], None),
        })
        .collect();
    let all = w.reports.look_up(sought).wait().await.unwrap();
    assert_eq!(all.len(), 70);
    for (n, held) in all.iter().enumerate() {
        assert_eq!(matches!(held, Held::Shown { .. }), n % 2 == 0, "{n}");
    }
}

#[test]
fn a_report_says_whether_it_answers_and_is_in_a_thread() {
    let read = |kind, target, thread| {
        let e = Envelope {
            reply_to: target,
            thread_id: thread,
            ..envelope(kind, "words")
        };
        let m = one(row(1, &e.encode().unwrap())).message.unwrap();
        (m.answers, m.thread.is_some(), m.original())
    };
    let own = MessageId([1; 16]);
    let (a, b) = (MsgId::from_bytes([2; 16]), MsgId::from_bytes([3; 16]));
    let message = EnvelopeType::Message;
    assert_eq!(read(message, None, None), (false, false, own));
    assert_eq!(read(message, Some(a), Some(b)), (true, true, own));
    // An edit's target is no answer.
    let edit = read(EnvelopeType::Edit, Some(a), None);
    assert_eq!(edit, (false, false, MessageId([2; 16])));
}
