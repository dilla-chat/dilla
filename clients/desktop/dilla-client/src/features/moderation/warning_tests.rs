//! A warning, or the removal of a message, and its case, through the whole of [`Moderation::warn`] or
//! [`Moderation::remove_shown`] and the resume after a ready: a scripted socket is the instance, and the sealed path runs
//! against a fake Bot.

use std::time::Duration;

use dilla_core::bot::command::seal_reply;
use dilla_core::client::ManualFileRemoval;

use super::*;
use crate::client::tests::{
    Published, SEED_CHANNEL, SEED_COMMUNITY, SEED_GROUP, offline_inner, seeded_community_store,
    seeded_state,
};
use crate::features::bot::sealed::tests::{Fake, publication, ready_fake};
use crate::features::bot::sealed::{Sealed, encode_answer};
use crate::gateway::frames::BotReplyFrame;
use crate::state::messages::ReasonEnd;
use crate::sync::requests::script::{Script, refusal as body, response};

const COMMUNITY: CommunityId = CommunityId(SEED_COMMUNITY);
const ADA: UserId = UserId([0xad; 16]);
const DAY: u64 = 86_400;

/// How the fake Bot answers every case.
#[derive(Clone, Copy)]
enum Says {
    Stored,
    Refused(u16, &'static str),
    Nothing,
}

struct World {
    script: Arc<Script>,
    inner: Arc<Inner>,
    fake: Arc<Fake>,
    sealed: Arc<Sealed>,
    says: Arc<Mutex<Says>>,
    store: Arc<Mutex<rusqlite::Connection>>,
    /// The seeded message, stored at 1.
    root: MessageId,
    keep: (Published, tempfile::TempDir),
}

/// `GET /bot/catalog` of a Bot in `state` (0 ready, 4 absent) whose only command is `operation`.
fn catalog(state: u64, operation: Option<u64>) -> Vec<u8> {
    let command = |operation| {
        Value::Array(vec![
            Value::Text("moderation evidence".into()),
            Value::Text("For the app".into()),
            Value::Uint(operation),
            Value::Array(vec![]),
            Value::Uint(0),
            Value::Uint(0),
            Value::Uint(1),
        ])
    };
    Value::Array(vec![
        Value::Uint(1),
        Value::Array(operation.into_iter().map(command).collect()),
        operation.map_or(Value::Null, |_| Value::Bytes(publication(SEED_COMMUNITY))),
        Value::Array(vec![Value::Uint(state), Value::Null]),
    ])
    .encode()
}

/// An offline client over the seeded community, its scripted socket up, whose community has the Bot `catalog` describes.
async fn world(catalog: Vec<u8>, says: Says) -> World {
    let w = unread(catalog, says).await;
    w.sealed.refresh(COMMUNITY).await.unwrap();
    w
}

/// [`world`], before the client read the catalog.
async fn unread(catalog: Vec<u8>, says: Says) -> World {
    let (store, root) = seeded_community_store();
    let (inner, published, dir) = offline_inner(store.clone(), seeded_state());
    let script = Arc::new(Script::default());
    let socket = inner.api().socket();
    socket.attach_sink(Some(script.clone()));
    socket.on_ready("incarnation".into());
    let fake = ready_fake();
    *fake.catalog.lock().unwrap() = Some(catalog);
    let sealed = Sealed::new(fake.clone());
    crate::features::bot::seal_with(&inner, sealed.clone());
    let says = Arc::new(Mutex::new(says));
    tokio::spawn(answer_cases(fake.clone(), sealed.clone(), says.clone()));
    World {
        script,
        inner,
        fake,
        sealed,
        says,
        store,
        root: MessageId(root),
        keep: (published, dir),
    }
}

/// The fake Bot: answers each command posted to it, once.
async fn answer_cases(fake: Arc<Fake>, sealed: Arc<Sealed>, says: Arc<Mutex<Says>>) {
    let mut seen = 0;
    loop {
        tokio::time::sleep(Duration::from_millis(1)).await;
        let Some(posted) = fake.posted.lock().unwrap().get(seen).cloned() else {
            continue;
        };
        let key = fake.reply_keys.lock().unwrap()[seen];
        seen += 1;
        let (status, answer) = match *says.lock().unwrap() {
            Says::Stored => {
                let stored = Value::Array(vec![Value::Null, Value::Bytes(Vec::new())]);
                (200, stored.encode())
            }
            Says::Refused(status, code) => (status, code.as_bytes().to_vec()),
            Says::Nothing => continue,
        };
        let request_id = case_of(&posted).0;
        let answer = encode_answer(status, &answer, true);
        sealed.on_reply(&BotReplyFrame {
            request_id,
            seq: 0,
            sealed: seal_reply(&key, request_id, 0, &answer).unwrap(),
            final_: false,
        });
    }
}

/// A command the fake Bot was sent (its seal leaves the request readable): its request id, operation and arguments.
fn case_of(posted: &[u8]) -> ([u8; 16], u64, Vec<Value>) {
    let v = Value::decode(posted).unwrap();
    let sealed = v.as_array().unwrap()[1].as_bytes().unwrap();
    let request = Value::decode(sealed).unwrap();
    let f = request.as_array().unwrap();
    assert_eq!(f[1].as_bytes(), Some(&SEED_COMMUNITY[..]));
    (
        bin16(&f[0]).unwrap(),
        f[3].as_uint().unwrap(),
        f[4].as_array().unwrap().to_vec(),
    )
}

impl World {
    fn cases(&self) -> Vec<([u8; 16], u64, Vec<Value>)> {
        let posted = self.fake.posted.lock().unwrap();
        posted.iter().map(|p| case_of(p)).collect()
    }

    fn says(&self, says: Says) {
        *self.says.lock().unwrap() = says;
    }

    /// The outbox: each warning still owed, and its state.
    async fn owed(&self) -> Vec<([u8; 16], u8)> {
        on_core(&self.inner, |c| {
            let rows = c.manual_warning_evidence().map_err(core_err)?;
            Ok(rows.iter().map(|r| (r.request_id, r.state)).collect())
        })
        .await
        .unwrap()
    }

    /// Runs `job` with an instance that answers every warning and removal with `status` and `code` (200: its receipt) and
    /// everything else with a 500: what it returned, and how many of them were posted.
    async fn run<T: Send + 'static>(
        &self,
        (status, code): (u16, &'static str),
        job: impl std::future::Future<Output = T> + Send + 'static,
    ) -> (T, usize) {
        let mut n = self.script.written();
        let task = tokio::spawn(job);
        tokio::pin!(task);
        let mut posts = 0;
        loop {
            tokio::select! {
                done = &mut task => return (done.unwrap(), posts),
                () = tokio::time::sleep(Duration::from_millis(1)) => {}
            }
            while n < self.script.written() {
                let (id, _) = self.script.request(n).await;
                let route = self.script.route(n);
                let removal = route.ends_with("/moderation/removals");
                let answer = if removal || route.ends_with("/warning") {
                    posts += 1;
                    let answer = match status {
                        200 if removal => Vec::new(),
                        200 => receipt(&self.script.body(n)),
                        _ => body(code, None),
                    };
                    response(id, status, &answer)
                } else {
                    response(id, 500, &body("E_INTERNAL", None))
                };
                self.inner.api().socket().on_response(&answer);
                n += 1;
            }
        }
    }

    async fn warn(
        &self,
        answer: (u16, &'static str),
        request: [u8; 16],
        reason: &'static str,
    ) -> Result<WarnReceipt, ApiError> {
        self.warn_said(answer, request, reason, true).await
    }

    /// [`Self::warn`], after a dialog that said `logged` of the reason.
    async fn warn_said(
        &self,
        answer: (u16, &'static str),
        request: [u8; 16],
        reason: &'static str,
        logged: bool,
    ) -> Result<WarnReceipt, ApiError> {
        let moderation = Moderation::of(&self.inner);
        let job = async move {
            moderation
                .warn(COMMUNITY, ADA, request, reason, logged)
                .await
        };
        self.run(answer, job).await.0
    }

    /// The resume after a ready: how many warnings it posted to the instance.
    async fn resume(&self) -> usize {
        self.run(OK, resume_warning_evidence(self.inner.clone()))
            .await
            .1
    }

    /// Stores warning `n` as an earlier session left it: accepted `age` seconds ago, or never.
    async fn left(&self, n: u8, accepted: Option<u64>) {
        on_core(&self.inner, move |c| {
            let now = now_s();
            c.prepare_manual_warning_evidence(
                &[n; 16],
                &[0xe0; 16],
                &SEED_COMMUNITY,
                &ADA.0,
                Some("left"),
                now,
                now,
            )
            .map_err(core_err)?;
            if let Some(age) = accepted {
                c.mark_manual_warning_accepted(&[n; 16], &[1; 16], 1, now - age)
                    .map_err(core_err)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    }
}

impl World {
    /// Removes the seeded message for "spam". `logged` is what the dialog said of the reason.
    async fn remove(&self, answer: (u16, &'static str), logged: bool) -> RemovalOutcome {
        self.remove_for(answer, "spam", logged).await
    }

    async fn remove_for(
        &self,
        answer: (u16, &'static str),
        reason: &'static str,
        logged: bool,
    ) -> RemovalOutcome {
        let (moderation, root) = (Moderation::of(&self.inner), self.root);
        let job = async move {
            let channel = ChannelId(SEED_CHANNEL);
            moderation
                .remove(channel, root, 1, None, reason, logged)
                .await
        };
        self.run(answer, job).await.0.expect("an answer")
    }

    /// The removals the core still holds: their state and the reason.
    async fn held(&self) -> Vec<(u8, String)> {
        on_core(&self.inner, |c| {
            let rows = c.manual_removal_evidence().map_err(core_err)?;
            Ok(rows.into_iter().map(|r| (r.state, r.reason)).collect())
        })
        .await
        .unwrap()
    }

    /// The resume of the removals, after a ready or a restart.
    async fn resume_removals(&self, answer: (u16, &'static str)) {
        self.run(answer, resume_removal_evidence(self.inner.clone()))
            .await;
    }

    fn set_catalog(&self, catalog: Vec<u8>) {
        *self.fake.catalog.lock().unwrap() = Some(catalog);
    }
}

const OK: (u16, &str) = (200, "");

/// The instance's receipt of the warning whose post is `posted`.
fn receipt(posted: &[u8]) -> Vec<u8> {
    let request = Value::decode(posted).unwrap().as_array().unwrap()[0].clone();
    Value::Array(vec![
        request,
        Value::Bytes(vec![0xac; 16]),
        Value::Uint(3),
        Value::Uint(now_s()),
    ])
    .encode()
}

fn with_bot() -> Vec<u8> {
    catalog(0, Some(161))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warnings_case_is_sealed_to_the_bot_and_settled_once_it_is_stored() {
    let w = world(with_bot(), Says::Stored).await;
    let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
    assert_eq!(
        (receipt.evidence, receipt.refused),
        (Evidence::Accepted, None)
    );
    let cases = w.cases();
    assert_eq!(cases.len(), 1);
    let (_, operation, args) = &cases[0];
    // `[revision 0, the warning's request id, the reason, no excerpt]`.
    assert_eq!(*operation, 161);
    assert_eq!(
        *args,
        [
            Value::Uint(0),
            Value::Bytes(vec![1; 16]),
            Value::Text("be kind".into()),
            Value::Text(String::new()),
        ]
    );
    assert!(w.owed().await.is_empty());
    assert_eq!(w.resume().await, 0);
    assert_eq!(w.cases().len(), 1, "nothing is sent again");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_case_the_bot_refuses_is_given_up_and_the_answer_says_so() {
    let w = world(with_bot(), Says::Refused(400, "E_INVALID")).await;
    let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
    assert_eq!(
        (receipt.evidence, receipt.refused),
        (Evidence::Rejected, Some("E_INVALID"))
    );
    assert!(w.owed().await.is_empty());
    // The same from the resume: it never sends a refused case again.
    w.left(2, Some(DAY)).await;
    w.resume().await;
    assert_eq!(w.cases().len(), 2);
    assert!(w.owed().await.is_empty());
}

/// The Bot answers `E_FORBIDDEN` to a member who is timed out (internal/bot/intake): that passes, so the case stays owed,
/// also when a ready meets it, and is stored once the Bot takes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_timed_out_moderators_case_stays_owed() {
    let w = world(with_bot(), Says::Refused(403, "E_FORBIDDEN")).await;
    let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
    assert_eq!(
        (receipt.evidence, receipt.refused),
        (Evidence::Pending, None)
    );
    w.resume().await;
    assert_eq!(w.owed().await, [([1; 16], 1)]);
    w.says(Says::Stored);
    w.resume().await;
    assert_eq!(w.cases().len(), 3);
    assert!(w.owed().await.is_empty());
}

/// A Bot whose Warnings feature is off answers every case like this, and the catalog does not tell. 32 owed cases do not
/// stop the 33rd warning: the first makes room.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cases_no_bot_takes_never_stop_the_next_warning() {
    let w = world(with_bot(), Says::Refused(503, "E_UNAVAILABLE")).await;
    for n in 1..=32 {
        w.left(n, Some(DAY - u64::from(n))).await;
    }
    let receipt = w.warn(OK, [33; 16], "be kind").await.unwrap();
    assert_eq!(receipt.evidence, Evidence::Pending);
    let owed = w.owed().await;
    assert_eq!(owed.len(), 32);
    assert!(owed.contains(&([33; 16], 1)) && !owed.contains(&([1; 16], 1)));
}

/// The Bot takes the case and its answer never comes (the transport waits twice, 10 s in all).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unanswered_case_is_owed_and_the_next_ready_sends_the_same_request() {
    let w = world(with_bot(), Says::Nothing).await;
    let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
    assert_eq!(receipt.evidence, Evidence::Pending);
    assert_eq!(w.owed().await, [([1; 16], 1)]);
    w.says(Says::Stored);
    assert_eq!(w.resume().await, 0, "the warning itself is not sent again");
    let cases = w.cases();
    assert!(cases.len() >= 2);
    assert!(
        cases.iter().all(|c| *c == cases[0]),
        "one and the same case"
    );
    assert!(w.owed().await.is_empty());
}

/// A Bot that is offline, or busy, has not refused the case.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_that_cannot_take_the_case_now_leaves_it_owed() {
    let w = world(with_bot(), Says::Refused(503, "E_UNAVAILABLE")).await;
    let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
    assert_eq!(receipt.evidence, Evidence::Pending);
    assert_eq!(w.owed().await, [([1; 16], 1)]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warning_the_instance_refused_leaves_nothing_owed() {
    for (status, code) in [
        (403, "E_FORBIDDEN"),
        (404, "E_NOT_FOUND"),
        (409, "E_CONFLICT"),
        (422, "E_INVALID_REQUEST"),
    ] {
        let w = world(with_bot(), Says::Stored).await;
        let refused = w.warn((status, code), [1; 16], "be kind").await;
        assert_eq!(refused.unwrap_err().code, code);
        assert!(w.owed().await.is_empty(), "{code}");
        assert!(w.cases().is_empty(), "{code}");
        // The dialog stays open: its next try, with other words, is not mistaken for the refused one.
        let again = w.warn(OK, [1; 16], "be kinder").await.unwrap();
        assert_eq!(again.evidence, Evidence::Accepted, "{code}");
    }
}

/// An instance may refuse the same request again after it recorded it (the moderator's role is gone): the case of the
/// recorded warning is still owed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refusal_never_drops_the_case_of_a_recorded_warning() {
    let w = world(with_bot(), Says::Refused(503, "E_UNAVAILABLE")).await;
    let first = w.warn(OK, [1; 16], "be kind").await.unwrap();
    assert_eq!(first.evidence, Evidence::Pending);
    let again = w.warn((403, "E_FORBIDDEN"), [1; 16], "be kind").await;
    assert_eq!(again.unwrap_err().code, "E_FORBIDDEN");
    assert_eq!(w.owed().await, [([1; 16], 1)]);
}

/// No verdict: the row waits for the dialog's retry in this session, over any number of readies, and never beyond it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warning_with_no_verdict_waits_for_its_retry_in_this_session() {
    for (status, code) in [
        (500, "E_INTERNAL"),
        (408, "E_TIMEOUT"),
        (403, "E_FACTOR_REQUIRED"),
    ] {
        let w = world(with_bot(), Says::Stored).await;
        let failed = w.warn((status, code), [1; 16], "be kind").await;
        assert!(failed.is_err(), "{code}");
        assert_eq!(w.resume().await, 0, "{code}: only the person sends it");
        assert_eq!(w.owed().await, [([1; 16], 0)], "{code}");
        let other = w.warn(OK, [1; 16], "another reason").await;
        assert_eq!(other.unwrap_err().code, "E_CONFLICT");
        let again = w.warn(OK, [1; 16], "be kind").await.unwrap();
        assert_eq!(again.evidence, Evidence::Accepted, "{code}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_bot_for_it_a_case_is_given_up() {
    // No Bot at all, and one with none of its moderation features on.
    for catalog in [catalog(4, None), catalog(0, Some(80))] {
        let w = world(catalog, Says::Stored).await;
        w.left(2, Some(DAY)).await;
        let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
        assert_eq!(receipt.evidence, Evidence::NoBot);
        assert_eq!(w.owed().await, [([2; 16], 1)]);
        w.resume().await;
        assert!(w.owed().await.is_empty());
        assert!(w.cases().is_empty());
    }
}

/// A warning made before the client read the catalog (just after the start) reads it, and knows whether there is a Bot.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warning_before_the_catalog_is_read_reads_it() {
    for (catalog, evidence) in [
        (catalog(4, None), Evidence::NoBot),
        (with_bot(), Evidence::Accepted),
    ] {
        let w = unread(catalog, Says::Stored).await;
        let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
        assert_eq!(receipt.evidence, evidence);
        assert!(w.owed().await.is_empty());
    }
}

/// Final review CLIENT-MOD-M2: a held catalog that says "no Bot" may be an old one, as a Bot was installed since and
/// the read its notice asked for failed. A fresh warning reads it again, and gives the case up only on a read that
/// worked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warning_does_not_trust_an_old_no_bot() {
    let w = world(catalog(4, None), Says::Stored).await;
    *w.fake.catalog_failures.lock().unwrap() = 1;
    let receipt = w.warn(OK, [1; 16], "be kind").await.unwrap();
    assert_eq!(receipt.evidence, Evidence::Pending, "the read failed");
    assert_eq!(w.owed().await, [([1; 16], 1)]);
    *w.fake.catalog.lock().unwrap() = Some(with_bot());
    let receipt = w.warn(OK, [2; 16], "be kind").await.unwrap();
    assert_eq!(receipt.evidence, Evidence::Accepted, "a Bot came since");
    // The first is still owed, and the next ready sends it.
    w.resume().await;
    assert!(w.owed().await.is_empty());
}

/// The resume reads the catalog first: a Bot installed since is found, and the case is sent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bot_installed_since_takes_the_owed_case() {
    let w = world(catalog(4, None), Says::Stored).await;
    w.left(2, Some(DAY)).await;
    *w.fake.catalog.lock().unwrap() = Some(with_bot());
    w.resume().await;
    assert!(w.sealed.view(COMMUNITY).unwrap().takes_cases());
    assert_eq!(w.cases().len(), 1);
    assert!(w.owed().await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn thirty_three_warnings_in_a_row_all_go_through() {
    let w = world(with_bot(), Says::Stored).await;
    for n in 1..=33 {
        let receipt = w.warn(OK, [n; 16], "be kind").await.unwrap();
        assert_eq!(receipt.evidence, Evidence::Accepted, "warning {n}");
    }
    assert_eq!(w.cases().len(), 33);
}

/// A failed read of the catalog says nothing: the view held from before may miss a Bot installed since, and drops no case.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_catalog_read_drops_no_case() {
    let w = world(catalog(4, None), Says::Stored).await;
    for n in [2, 3] {
        w.left(n, Some(DAY)).await;
    }
    *w.fake.catalog.lock().unwrap() = None;
    w.resume().await;
    assert_eq!(w.owed().await.len(), 2);
}

/// Only the catalog says whether there is a Bot: a failed read of its channels, which comes after, holds no case back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_read_of_the_bots_channels_holds_no_case_back() {
    let w = world(with_bot(), Says::Stored).await;
    w.left(2, Some(DAY)).await;
    *w.fake.channels_failures.lock().unwrap() = 1;
    w.resume().await;
    assert_eq!(*w.fake.channels_failures.lock().unwrap(), 0, "it failed");
    assert_eq!(w.cases().len(), 1);
    assert!(w.owed().await.is_empty());
}

/// The same for the Bot user's pin, the last part of the read, which here never ends (a stalled core call or lookup).
#[tokio::test(start_paused = true)]
async fn a_failed_read_of_the_bots_pin_holds_no_case_back() {
    let w = world(with_bot(), Says::Stored).await;
    w.left(2, Some(DAY)).await;
    let never = Arc::new(tokio::sync::Semaphore::new(0));
    w.fake.bot_user_stalls.lock().unwrap().push(never);
    let failed = w.sealed.refresh(COMMUNITY).await;
    assert!(failed.is_err(), "the read of the pin fails");
    let never = Arc::new(tokio::sync::Semaphore::new(0));
    w.fake.bot_user_stalls.lock().unwrap().push(never);
    w.resume().await;
    assert!(w.fake.bot_user_stalls.lock().unwrap().is_empty());
    assert_eq!(w.cases().len(), 1);
    assert!(w.owed().await.is_empty());
}

/// 32 warnings with no answer refuse nothing: the next one is sent, and the oldest of them gives way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_33rd_warning_does_not_wait_for_the_answers() {
    let w = world(with_bot(), Says::Stored).await;
    for n in 1..=32 {
        w.left(n, None).await;
    }
    let receipt = w.warn(OK, [33; 16], "be kind").await.unwrap();
    assert_eq!(receipt.evidence, Evidence::Accepted);
    let mut left: Vec<_> = w.owed().await.iter().map(|r| r.0[0]).collect();
    left.sort_unstable();
    assert_eq!(left, (2..=32).collect::<Vec<u8>>());
}

/// What locked devices hold today: 32 warnings no session ever settled. The next ready posts none of them, sends the
/// cases the Bot still takes, drops the rest, and the 33rd warning works.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_locked_out_device_warns_again_after_a_ready() {
    let w = world(with_bot(), Says::Stored).await;
    for n in 1..=32 {
        let accepted = match n % 4 {
            0 => None,
            1 => Some(0),
            2 => Some(89 * DAY),
            _ => Some(91 * DAY),
        };
        w.left(n, accepted).await;
    }
    assert_eq!(w.resume().await, 0, "no old warning is issued late");
    assert_eq!(w.cases().len(), 16);
    assert!(w.owed().await.is_empty());
    let receipt = w.warn(OK, [33; 16], "be kind").await.unwrap();
    assert_eq!(receipt.evidence, Evidence::Accepted);
}

/// Final review CLIENT-MOD-M3: the Bot keys a removal's evidence by its proof and refuses the same proof with
/// another reason for good. "Retry evidence" therefore sends what the core holds for it, not what the dialog
/// holds, and the core lets the row go once it is stored. A version up to alpha.49 kept an excerpt of the message in
/// the row: it is not sent either.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retry_of_a_removals_evidence_sends_the_reason_it_was_filed_with() {
    let w = world(with_bot(), Says::Stored).await;
    let proof = [7; 16];
    on_core(&w.inner, move |c| {
        let now = now_s();
        c.prepare_manual_removal_evidence(
            &proof,
            &[8; 16],
            &SEED_COMMUNITY,
            &SEED_GROUP,
            &SEED_CHANNEL,
            &[6; 16],
            1,
            Some("spam"),
            now,
            now + PROOF_LIFETIME_S,
            now,
        )
        .map_err(core_err)?;
        c.mark_manual_removal_accepted(&proof).map_err(core_err)
    })
    .await
    .unwrap();
    let kept = "UPDATE app_manual_removal_evidence SET excerpt='buy now'";
    assert_eq!(w.store.lock().unwrap().execute(kept, []).unwrap(), 1);
    let moderation = Moderation::of(&w.inner);
    // Asked again once it is stored (the resume may have filed it behind the dialog), it is stored, and nothing is sent:
    // the core holds no row any more, and the Bot refuses the dialog's own reason.
    for _ in 0..2 {
        let (_, evidence) = moderation
            .send_removal_evidence(COMMUNITY, proof, Some("rude"))
            .await;
        assert_eq!(evidence, Evidence::Accepted);
        assert!(removal_ids(&w.inner).await.unwrap().is_empty());
    }
    let sent: Vec<_> = w.cases().into_iter().map(|case| case.2).collect();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        sent[0][1..],
        [
            Value::Bytes(proof.to_vec()),
            Value::Text("spam".into()),
            Value::Text(String::new()),
        ]
    );
}

/// protocol/10, operation 61: the Bot is told which removal and why, and none of the message's words.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_removals_evidence_holds_none_of_the_messages_words() {
    use crate::client::tests::SEED_CHANNEL;
    let w = world(with_bot(), Says::Stored).await;
    let (moderation, root) = (Moderation::of(&w.inner), w.root);
    let n = w.script.written();
    let removing = tokio::spawn(async move {
        moderation
            .remove_message(ChannelId(SEED_CHANNEL), root, 1, "spam")
            .await
    });
    let (id, _) = w.script.request(n).await;
    assert!(w.script.route(n).ends_with("/moderation/removals"));
    w.inner
        .api()
        .socket()
        .on_response(&response(id, 200, &Value::Null.encode()));
    let outcome = removing.await.unwrap().unwrap();
    assert_eq!(
        (outcome.removal, outcome.evidence),
        (Removal::Accepted, Evidence::Accepted)
    );
    let cases = w.cases();
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0].1, 161);
    assert_eq!(
        cases[0].2,
        [
            Value::Uint(0),
            Value::Bytes(outcome.proof_request_id.to_vec()),
            Value::Text("spam".into()),
            Value::Text(String::new()),
        ]
    );
    let sent = String::from_utf8_lossy(&w.fake.posted.lock().unwrap()[0]).into_owned();
    for word in ["the root message", "root", "message"] {
        assert!(!sent.contains(word), "the message's words are not sent");
    }
}

/// As a warning's: where no Bot takes cases the reason goes nowhere, and does not wait for a Bot that may come.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_bot_the_reason_of_a_removal_is_given_up() {
    for (catalog, logged) in [
        (catalog(4, None), true),
        (catalog(0, Some(80)), true),
        (catalog(4, None), false),
    ] {
        let w = world(catalog, Says::Stored).await;
        let outcome = w.remove(OK, logged).await;
        assert_eq!(outcome.removal, Removal::Accepted);
        assert_eq!(outcome.evidence, Evidence::NoBot);
        assert!(w.held().await.is_empty());
        w.set_catalog(with_bot());
        w.resume_removals(OK).await;
        // The dialog's "Try again", had it offered one.
        let mo = Moderation::of(&w.inner);
        let proof = outcome.proof_request_id;
        let (_, again) = mo
            .send_removal_evidence(COMMUNITY, proof, Some("spam"))
            .await;
        assert_eq!(again, Evidence::NoBot);
        assert!(w.cases().is_empty());
    }
}

/// The dialog said that no log keeps the reason, and a Bot came between the press and the sending. What it said holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reason_that_was_not_to_be_kept_never_goes_to_a_bot_that_came_since() {
    let w = world(with_bot(), Says::Stored).await;
    let outcome = w.remove(OK, false).await;
    assert_eq!(outcome.removal, Removal::Accepted);
    assert_eq!(outcome.evidence, Evidence::NoBot);
    assert!(w.cases().is_empty() && w.held().await.is_empty());
}

/// The same with a restart in between: only the core's row is left, and it has no reason in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reason_that_was_not_to_be_kept_does_not_come_back_after_a_restart() {
    let w = world(with_bot(), Says::Stored).await;
    let outcome = w.remove((500, "E_INTERNAL"), false).await;
    assert_eq!(outcome.removal, Removal::Unknown);
    assert_eq!(w.held().await, [(1, String::new())]);
    w.resume_removals(OK).await;
    assert!(w.cases().is_empty());
    assert!(w.held().await.is_empty(), "the removal itself is settled");
}

/// Asked again, the last thing the person was told counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn asking_again_without_a_log_drops_the_reason_given_before() {
    let w = world(with_bot(), Says::Stored).await;
    let first = w.remove((500, "E_INTERNAL"), true).await;
    assert_eq!(w.held().await, [(1, "spam".to_owned())]);
    let again = w.remove(OK, false).await;
    assert_eq!(again.proof_request_id, first.proof_request_id);
    assert_eq!(
        (again.removal, again.evidence),
        (Removal::Accepted, Evidence::NoBot)
    );
    assert!(w.cases().is_empty() && w.held().await.is_empty());
}

/// The person was told that the log keeps the reason, and nobody can say whether there is still a Bot: it waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reason_waits_while_nobody_knows_of_a_bot() {
    let w = world(catalog(4, None), Says::Stored).await;
    *w.fake.catalog_failures.lock().unwrap() = 1;
    let outcome = w.remove(OK, true).await;
    assert_eq!(outcome.removal, Removal::Accepted, "it waits for no case");
    assert_eq!(outcome.evidence, Evidence::Pending);
    assert_eq!(w.held().await, [(2, "spam".to_owned())]);
    w.set_catalog(with_bot());
    w.resume_removals(OK).await;
    assert_eq!(w.cases().len(), 1);
    assert!(w.held().await.is_empty());
}

/// A case the Bot refuses for good is given up, and one it refuses for now is owed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_case_of_a_removal_ends_or_waits() {
    for (status, code, evidence, held) in [
        (400, "E_INVALID", Evidence::Rejected, 0),
        (403, "E_FORBIDDEN", Evidence::Pending, 1),
    ] {
        let w = world(with_bot(), Says::Refused(status, code)).await;
        let outcome = w.remove(OK, true).await;
        assert_eq!(outcome.evidence, evidence, "{code}");
        assert_eq!(w.held().await.len(), held, "{code}");
    }
}

/// The reasons the Bot was sent.
fn reasons(w: &World) -> Vec<Value> {
    let cases = w.cases().into_iter();
    cases.map(|(_, _, args)| args[2].clone()).collect()
}

/// "It is recorded without its reason" holds for a warning as it does for a removal, whatever Bot there is by then: at the
/// sending, after a lost answer, and when the next ready sends what is owed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_warning_without_a_log_keeps_its_reason_from_a_bot_that_came_since() {
    let w = world(with_bot(), Says::Stored).await;
    let sent = w.warn_said(OK, [1; 16], "be kind", false).await.unwrap();
    assert_eq!(sent.evidence, Evidence::NoBot);
    let lost = (500, "E_INTERNAL");
    assert!(w.warn_said(lost, [2; 16], "kind", false).await.is_err());
    let again = w.warn_said(OK, [2; 16], "kind", false).await.unwrap();
    assert_eq!(again.evidence, Evidence::NoBot);
    // Accepted, and closed before its case was dealt with.
    on_core(&w.inner, |c| {
        let (now, id) = (now_s(), [3; 16]);
        c.prepare_manual_warning_evidence(&id, &[9; 16], &SEED_COMMUNITY, &ADA.0, None, now, now)
            .and_then(|()| c.mark_manual_warning_accepted(&id, &[1; 16], 1, now))
            .map_err(core_err)
    })
    .await
    .unwrap();
    w.resume().await;
    assert!(w.cases().is_empty());
    assert!(w.owed().await.is_empty());
}

/// The answer was lost, and the dialog says something else at the second press: that holds, for a warning and a removal.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn asked_again_what_the_dialog_says_now_holds() {
    let lost = (500, "E_INTERNAL");
    let w = world(with_bot(), Says::Stored).await;
    assert!(w.warn_said(lost, [1; 16], "one", false).await.is_err());
    let kept = w.warn_said(OK, [1; 16], "two", true).await.unwrap();
    assert_eq!(kept.evidence, Evidence::Accepted);
    assert!(w.warn_said(lost, [2; 16], "three", true).await.is_err());
    let not = w.warn_said(OK, [2; 16], "three", false).await.unwrap();
    assert_eq!(not.evidence, Evidence::NoBot);
    assert_eq!(reasons(&w), [Value::Text("two".into())]);

    let w = world(with_bot(), Says::Stored).await;
    w.remove_for(lost, "one", false).await;
    let kept = w.remove_for(OK, "two", true).await;
    assert_eq!(kept.evidence, Evidence::Accepted);
    assert_eq!(reasons(&w), [Value::Text("two".into())]);
}

/// The message is gone when the instance says so. A slow catalog holds back its reason, not that answer; the reason follows
/// by itself, and the app hears of it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_catalog_does_not_hold_back_the_answer() {
    let mut w = unread(with_bot(), Says::Stored).await;
    let stall = Arc::new(tokio::sync::Semaphore::new(0));
    w.fake.bot_user_stalls.lock().unwrap().push(stall.clone());
    let answer = tokio::time::timeout(CATALOG_PATIENCE * 2, w.remove(OK, true)).await;
    let outcome = answer.expect("no wait for the catalog");
    assert_eq!(
        (outcome.removal, outcome.evidence),
        (Removal::Accepted, Evidence::Pending)
    );
    assert!(w.cases().is_empty());
    let mut state = seeded_state();
    w.keep.0.apply(&mut state);
    assert_eq!(state.messages.reasons, []);
    stall.add_permits(1);
    let followed = async {
        while state.messages.reasons.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
            w.keep.0.apply(&mut state);
        }
    };
    let followed = tokio::time::timeout(Duration::from_secs(5), followed).await;
    followed.expect("the reason follows");
    let end = ReasonEnd {
        proof: outcome.proof_request_id,
        evidence: Evidence::Accepted,
    };
    assert_eq!(state.messages.reasons, [end]);
    assert_eq!(reasons(&w), [Value::Text("spam".into())]);
    assert!(w.held().await.is_empty());
}

/// The Bot never answers the reason that a ready sends again. It may have it, so the app hears that nobody knows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reason_sent_again_without_an_answer_is_told() {
    let mut w = world(with_bot(), Says::Refused(403, "E_FORBIDDEN")).await;
    let outcome = w.remove(OK, true).await;
    assert_eq!(outcome.evidence, Evidence::Pending);
    let mut state = seeded_state();
    w.keep.0.apply(&mut state);
    assert_eq!(state.messages.reasons, []);
    w.says(Says::Nothing);
    w.resume_removals(OK).await;
    w.keep.0.apply(&mut state);
    let end = ReasonEnd {
        proof: outcome.proof_request_id,
        evidence: Evidence::Unknown,
    };
    assert_eq!(state.messages.reasons, [end]);
    assert_eq!(w.held().await.len(), 1, "it is owed");
}

/// The removal of a file that an earlier run of the app left accepted: a kept reason still reaches the log, and one that no
/// log was to keep reaches no Bot that is there by now.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reason_of_a_file_outlives_a_restart_as_it_was_promised() {
    let w = world(with_bot(), Says::Stored).await;
    let left = |n: u8, reason: Option<&str>| ManualFileRemoval {
        proof_request_id: [n; 16],
        evidence_request_id: [0xe0; 16],
        community_id: SEED_COMMUNITY,
        group_id: SEED_GROUP,
        target_sequence: 1,
        blob_id: [n; 32],
        reason: reason.map(str::to_owned),
        signed_body: vec![1],
        accepted: true,
        created_at: now_s(),
    };
    let rows = [left(1, Some("kept")), left(2, None)];
    on_core(&w.inner, move |c| {
        rows.iter()
            .try_for_each(|row| c.keep_file_removal(row))
            .map_err(core_err)
    })
    .await
    .unwrap();
    let mo = Moderation::of(&w.inner);
    for (n, evidence) in [(1, Evidence::Accepted), (2, Evidence::NoBot)] {
        let outcome = mo.resolve_removal([n; 16]).await.unwrap();
        assert_eq!(
            (outcome.removal, outcome.evidence),
            (Removal::Accepted, evidence)
        );
    }
    assert_eq!(reasons(&w), [Value::Text("kept".into())]);
    let held = on_core(&w.inner, |c| c.file_removals_held().map_err(core_err));
    assert_eq!(held.await.unwrap(), []);
}

/// After 90 days the Bot takes no reason any more: the next ready lets it go, and still sends a younger one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_ready_drops_the_reason_of_a_file_removed_long_ago() {
    let w = world(with_bot(), Says::Stored).await;
    on_core(&w.inner, |c| {
        for (n, days) in [(1, 91), (2, 89)] {
            c.keep_file_removal(&ManualFileRemoval {
                proof_request_id: [n; 16],
                evidence_request_id: [0xe0; 16],
                community_id: SEED_COMMUNITY,
                group_id: SEED_GROUP,
                target_sequence: 1,
                blob_id: [n; 32],
                reason: Some(format!("{days} days")),
                signed_body: vec![1],
                accepted: true,
                created_at: now_s() - days * DAY,
            })
            .map_err(core_err)?;
        }
        Ok(())
    })
    .await
    .unwrap();
    files::on_ready(&w.inner);
    let ended = async {
        while !on_core(&w.inner, |c| c.file_removals_held().map_err(core_err))
            .await
            .unwrap()
            .is_empty()
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let ended = tokio::time::timeout(Duration::from_secs(5), ended).await;
    ended.expect("nothing is owed");
    assert_eq!(reasons(&w), [Value::Text("89 days".into())]);
}
