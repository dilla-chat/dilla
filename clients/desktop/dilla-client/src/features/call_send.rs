//! One upload into this device's call group (a soundboard play or stop, a call state: a chat line, a share's quality,
//! a watched set), built again when it outran a join.
//!
//! A send just after somebody joined the call can outrun this device's take of the join in two ways. The call's gate
//! (the core's, the same one that keys the media) still holds the joiner's leaf pending until their device list is read
//! (`E_DEVICE_LIST_STALE`), or judges a leaf on a cached list that predates the device (a leaf verdict). Or the send is
//! sealed for the epoch before the join's commit, which the instance refuses `422 E_COMMIT_INVALID` with rule
//! `"epoch"`. The voice loop waits for both before it keys the joiner; a send waits for neither, so [`send`] answers
//! each refusal once: the group's leaves are read again ([`refresh_leaves`]), or the group is read to its end, each
//! within [`WAIT_LIST`], and the send is built again. One retry per cause, so at most two per send (three builds). The
//! core alone decides every build: a leaf the fresh list leaves out or revokes still refuses. Nothing was stored for a
//! refused build (the instance refuses before it stores, and a play's cooldown mark is undone), so the rebuild is not a
//! second send. Before each rebuild the call must still be in the same group; a send whose call was left is dropped.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::calls::CallPhase;
pub(crate) use crate::calls::session::WAIT_LIST;
use crate::client::Inner;
use crate::gateway::frames::Value;
use crate::sync::api::{ApiError, try_core};
use crate::sync::assets::{Upload, upload_of};

/// The core's refusal codes of a call send that [`core_code`] names; any other is `E_CORE_OTHER`.
pub const CORE_CODES: &[&str] = &[
    "E_DEVICE_LIST_STALE",
    "E_CORE_STATE",
    "E_CORE_INPUT",
    "E_CORE_NOT_FOUND",
    "E_CORE_POISONED",
    "E_UMK_CHANGED",
    "E_DEVICE_UNLISTED",
    "E_DEVICE_REVOKED",
    "E_CREDENTIAL",
    "E_TIER_MISMATCH",
];

/// The instance's refusal codes of a call send that [`api_code`] names; any other is `E_OTHER`.
pub const API_CODES: &[&str] = &[
    "E_FORBIDDEN",
    "E_RATE_LIMITED",
    "E_COMMIT_INVALID",
    "E_COMMIT_REQUIRED",
    "E_COMMITMENT_INVALID",
    "E_LEAF_NOT_CURRENT",
    "E_NOT_FOUND",
    "E_GROUP_CLOSED",
    "E_NETWORK",
    "E_OUTCOME_UNKNOWN",
];

fn known(codes: &[&'static str], code: &str, other: &'static str) -> &'static str {
    codes.iter().copied().find(|c| *c == code).unwrap_or(other)
}

/// A core refusal's code, from the fixed list: a `'static` code that can be logged or kept.
pub fn core_code(code: &str) -> &'static str {
    known(CORE_CODES, code, "E_CORE_OTHER")
}

/// An instance refusal's code, from the fixed list: a `'static` code that can be logged or kept.
pub fn api_code(code: &str) -> &'static str {
    known(API_CODES, code, "E_OTHER")
}

/// Whether the call's gate refused a build for a leaf it has not judged yet (`E_DEVICE_LIST_STALE`) or judged on a
/// cached list ([`crate::features::voice::is_leaf_verdict`]): reading the group's leaves again may pass it.
pub fn gate_pending(code: &str) -> bool {
    code == "E_DEVICE_LIST_STALE" || crate::features::voice::is_leaf_verdict(code)
}

/// Whether the instance refused a send for its epoch alone (`422 E_COMMIT_INVALID`, rule `"epoch"`): the call group
/// moved on (a commit, such as a join, not applied here yet). Read to its end, the group takes the send built again.
pub fn epoch_refused(e: &ApiError) -> bool {
    e.is(422, "E_COMMIT_INVALID") && e.extra.first().and_then(Value::as_text) == Some("epoch")
}

/// Reads `group`'s leaves again, within [`WAIT_LIST`] (the voice loop's and a send's answer to a pending leaf), unless
/// they were read again at the group's current epoch less than [`WAIT_LIST`] ago: a leaf that stays pending (a list that
/// cannot be read) is not read again at every send and every poll ([`crate::sync::Engine::refresh_group_trust_once`]).
pub(crate) async fn refresh_leaves(inner: &Inner, group: [u8; 16]) {
    let once = inner.engine().refresh_group_trust_once(group, WAIT_LIST);
    let _ = tokio::time::timeout(WAIT_LIST, once).await;
}

/// Reads `group` to its end for a send, waiting `within` at most for the answer: whether it was read in time. The
/// catch-up is a job of its own on the group's lane ([`crate::sync::Engine::catch_up_detached`]): only the wait is
/// bounded, so a send that gives up (this bound, or its caller dropping it) never cuts the apply hook's work or leaves
/// the cursor disarmed.
pub(crate) async fn catch_up_within(
    inner: &Arc<Inner>,
    group: [u8; 16],
    within: std::time::Duration,
) -> bool {
    let mut answer = inner.engine().catch_up_detached(group);
    let read = tokio::time::timeout(within, answer.wait_for(Option::is_some)).await;
    matches!(read, Ok(Ok(r)) if *r == Some(true))
}

/// Why a send was not taken.
#[derive(Debug)]
pub(crate) enum SendError {
    /// The core built nothing: its code.
    Core(String),
    /// The core's answer was not an upload.
    Undecodable,
    /// The instance refused it.
    Api(ApiError),
    /// No answer came.
    Unanswered,
    /// This device's call is no longer in the group.
    Left,
}

/// What [`send_with`] needs of the world: the build, the post, the two reads, and where the call is.
#[async_trait::async_trait]
pub(crate) trait Port: std::marker::Send {
    /// Builds the send; the core's code when it refuses.
    async fn build(&mut self) -> Result<Vec<u8>, String>;
    /// Posts the built upload on its group's lane.
    async fn post(&mut self, upload: Upload) -> Option<Result<Vec<u8>, ApiError>>;
    /// Reads the group's leaves again, bounded.
    async fn refresh_leaves(&mut self);
    /// Reads the group to its end, bounded: whether it was.
    async fn catch_up(&mut self) -> bool;
    /// Whether this device's call is still in the group.
    fn still_in(&self) -> bool;
}

/// [`send`]'s loop over `port`.
pub(crate) async fn send_with(port: &mut dyn Port) -> Result<Vec<u8>, SendError> {
    let (mut refreshed, mut caught_up) = (false, false);
    loop {
        let raw = match port.build().await {
            Ok(raw) => raw,
            Err(code) if !refreshed && gate_pending(&code) => {
                refreshed = true;
                port.refresh_leaves().await;
                if !port.still_in() {
                    return Err(SendError::Left);
                }
                continue;
            }
            Err(code) => return Err(SendError::Core(code)),
        };
        let upload = Value::decode(&raw)
            .ok()
            .and_then(|v| upload_of(&v).ok())
            .ok_or(SendError::Undecodable)?;
        match port.post(upload).await {
            Some(Ok(body)) => return Ok(body),
            Some(Err(e)) if !caught_up && epoch_refused(&e) => {
                caught_up = true;
                if !port.catch_up().await {
                    return Err(SendError::Api(e));
                }
                if !port.still_in() {
                    return Err(SendError::Left);
                }
            }
            Some(Err(e)) => return Err(SendError::Api(e)),
            None => return Err(SendError::Unanswered),
        }
    }
}

/// The client's [`Port`] for the call group `group` in the join `generation`; `build` seals under the core's lock;
/// `in_flight`, when given, is set while an upload is out.
struct Live<'a, F> {
    inner: &'a Arc<Inner>,
    group: [u8; 16],
    generation: u64,
    in_flight: Option<&'a AtomicBool>,
    build: F,
}

#[async_trait::async_trait]
impl<F, G> Port for Live<'_, F>
where
    F: FnMut() -> G + std::marker::Send,
    G: FnOnce(
            &mut dilla_core::client::ClientCore,
        ) -> Result<Vec<u8>, dilla_core::client::ClientError>
        + std::marker::Send
        + 'static,
{
    async fn build(&mut self) -> Result<Vec<u8>, String> {
        match try_core(self.inner.engine().core(), (self.build)()).await {
            Ok(Ok(raw)) => Ok(raw),
            Ok(Err(e)) => Err(e.code.to_owned()),
            Err(_) => Err("E_CORE_POISONED".to_owned()),
        }
    }

    async fn post(&mut self, upload: Upload) -> Option<Result<Vec<u8>, ApiError>> {
        if let Some(f) = self.in_flight {
            f.store(true, Ordering::Release);
        }
        let answer = self.inner.engine().post_uploads(vec![upload]).await.pop();
        if let Some(f) = self.in_flight {
            f.store(false, Ordering::Release);
        }
        answer
    }

    async fn refresh_leaves(&mut self) {
        refresh_leaves(self.inner, self.group).await;
    }

    async fn catch_up(&mut self) -> bool {
        catch_up_within(self.inner, self.group, WAIT_LIST).await
    }

    /// The same join too (M3): a leave and a rejoin of the same call keep its group, and a press of the first join must
    /// not land in the second.
    fn still_in(&self) -> bool {
        let s = self.inner.snapshot();
        s.voice.call.phase == CallPhase::In
            && s.voice.call.group_id == Some(self.group)
            && crate::features::voice::join_generation(self.inner) == self.generation
    }
}

/// Builds with `build` and posts into this device's call group `group`, building again once per cause a join outran
/// (see the module). Answers the instance's answer body. `in_flight`, when given, is set while an upload is out: a caller
/// that gives up can tell a send that cannot have gone from one that may have.
pub(crate) async fn send<F, G>(
    inner: &Arc<Inner>,
    group: [u8; 16],
    in_flight: Option<&AtomicBool>,
    build: F,
) -> Result<Vec<u8>, SendError>
where
    F: FnMut() -> G + std::marker::Send,
    G: FnOnce(
            &mut dilla_core::client::ClientCore,
        ) -> Result<Vec<u8>, dilla_core::client::ClientError>
        + std::marker::Send
        + 'static,
{
    let generation = crate::features::voice::join_generation(inner);
    send_with(&mut Live {
        inner,
        group,
        generation,
        in_flight,
        build,
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::time::Duration;

    use super::*;

    const GROUP: [u8; 16] = [7; 16];

    /// An upload body the core would answer: `[group_id, body]`.
    fn built() -> Vec<u8> {
        Value::Array(vec![
            Value::Bytes(GROUP.to_vec()),
            Value::Bytes(vec![1, 2, 3]),
        ])
        .encode()
    }

    fn epoch() -> ApiError {
        ApiError {
            extra: vec![Value::Text("epoch".into())],
            ..ApiError::local(422, "E_COMMIT_INVALID", "")
        }
    }

    #[derive(Default)]
    struct Script {
        builds: VecDeque<Result<Vec<u8>, String>>,
        posts: VecDeque<Option<Result<Vec<u8>, ApiError>>>,
        caught_up: bool,
        left_after_read: bool,
        left: bool,
        log: Vec<&'static str>,
    }

    #[async_trait::async_trait]
    impl Port for Script {
        async fn build(&mut self) -> Result<Vec<u8>, String> {
            self.log.push("build");
            self.builds.pop_front().expect("a scripted build")
        }
        async fn post(&mut self, _: Upload) -> Option<Result<Vec<u8>, ApiError>> {
            self.log.push("post");
            self.posts.pop_front().expect("a scripted post")
        }
        async fn refresh_leaves(&mut self) {
            self.log.push("refresh");
            self.left |= self.left_after_read;
        }
        async fn catch_up(&mut self) -> bool {
            self.log.push("catch_up");
            self.left |= self.left_after_read;
            self.caught_up
        }
        fn still_in(&self) -> bool {
            !self.left
        }
    }

    fn run(s: &mut Script) -> Result<Vec<u8>, SendError> {
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(send_with(s))
    }

    #[test]
    fn a_pending_leaf_is_read_again_and_the_send_built_once_more() {
        let mut s = Script {
            builds: [Err("E_DEVICE_LIST_STALE".into()), Ok(built())].into(),
            posts: [Some(Ok(vec![9]))].into(),
            ..Script::default()
        };
        assert_eq!(run(&mut s).unwrap(), vec![9]);
        assert_eq!(s.log, ["build", "refresh", "build", "post"]);
    }

    #[test]
    fn a_leaf_verdict_is_read_again_once_and_then_stands() {
        let mut s = Script {
            builds: [
                Err("E_DEVICE_UNLISTED".into()),
                Err("E_DEVICE_UNLISTED".into()),
            ]
            .into(),
            ..Script::default()
        };
        assert!(matches!(run(&mut s), Err(SendError::Core(c)) if c == "E_DEVICE_UNLISTED"));
        assert_eq!(s.log, ["build", "refresh", "build"]);
    }

    #[test]
    fn an_epoch_refusal_reads_the_group_and_builds_once_more() {
        let mut s = Script {
            builds: [Ok(built()), Ok(built())].into(),
            posts: [Some(Err(epoch())), Some(Ok(vec![9]))].into(),
            caught_up: true,
            ..Script::default()
        };
        assert_eq!(run(&mut s).unwrap(), vec![9]);
        assert_eq!(s.log, ["build", "post", "catch_up", "build", "post"]);
    }

    /// Minor 3: a catch-up whose next build finds the joiner's leaf pending reads the leaves too: one retry per cause,
    /// at most two per send.
    #[test]
    fn after_a_catch_up_a_pending_leaf_is_read_again_too() {
        let mut s = Script {
            builds: [Ok(built()), Err("E_DEVICE_LIST_STALE".into()), Ok(built())].into(),
            posts: [Some(Err(epoch())), Some(Ok(vec![9]))].into(),
            caught_up: true,
            ..Script::default()
        };
        assert_eq!(run(&mut s).unwrap(), vec![9]);
        assert_eq!(
            s.log,
            [
                "build", "post", "catch_up", "build", "refresh", "build", "post"
            ]
        );
    }

    #[test]
    fn each_cause_is_answered_once() {
        let mut s = Script {
            builds: [Ok(built()), Ok(built())].into(),
            posts: [Some(Err(epoch())), Some(Err(epoch()))].into(),
            caught_up: true,
            ..Script::default()
        };
        assert!(matches!(run(&mut s), Err(SendError::Api(e)) if epoch_refused(&e)));
        assert_eq!(s.log, ["build", "post", "catch_up", "build", "post"]);
    }

    #[test]
    fn a_catch_up_that_fails_keeps_the_refusal() {
        let mut s = Script {
            builds: [Ok(built())].into(),
            posts: [Some(Err(epoch()))].into(),
            ..Script::default()
        };
        assert!(matches!(run(&mut s), Err(SendError::Api(e)) if epoch_refused(&e)));
    }

    /// Minor 1: no rebuild for a call this device left meanwhile.
    #[test]
    fn nothing_is_built_again_for_a_call_left() {
        let mut s = Script {
            builds: [Err("E_DEVICE_LIST_STALE".into())].into(),
            left_after_read: true,
            ..Script::default()
        };
        assert!(matches!(run(&mut s), Err(SendError::Left)));
        let mut s = Script {
            builds: [Ok(built())].into(),
            posts: [Some(Err(epoch()))].into(),
            caught_up: true,
            left_after_read: true,
            ..Script::default()
        };
        assert!(matches!(run(&mut s), Err(SendError::Left)));
        assert_eq!(s.log, ["build", "post", "catch_up"]);
    }

    #[test]
    fn other_refusals_are_not_built_again() {
        for code in ["E_CORE_STATE", "E_UMK_CHANGED", "E_CORE_INPUT"] {
            let mut s = Script {
                builds: [Err(code.into())].into(),
                ..Script::default()
            };
            assert!(matches!(run(&mut s), Err(SendError::Core(c)) if c == code));
            assert_eq!(s.log, ["build"]);
        }
        let other_rule = ApiError {
            extra: vec![Value::Text("content_type".into())],
            ..ApiError::local(422, "E_COMMIT_INVALID", "")
        };
        for e in [
            other_rule,
            ApiError::local(403, "E_FORBIDDEN", ""),
            ApiError::local(422, "E_COMMIT_INVALID", ""),
        ] {
            let mut s = Script {
                builds: [Ok(built())].into(),
                posts: [Some(Err(e))].into(),
                caught_up: true,
                ..Script::default()
            };
            assert!(matches!(run(&mut s), Err(SendError::Api(_))));
            assert_eq!(s.log, ["build", "post"]);
        }
    }

    /// Review I-B: a leaf that stays pending is read again once per epoch and [`WAIT_LIST`], however often it is asked.
    #[test]
    fn a_pending_leaf_is_read_again_a_bounded_number_of_times() {
        use crate::sync::{LeafRefreshes, RefreshAsk};
        let mut memo = LeafRefreshes::default();
        let t = tokio::time::Instant::now();
        // Each read that starts ends at once.
        let reads = |memo: &mut LeafRefreshes, g, epoch, ms: u64| match memo.ask(
            g,
            epoch,
            t + Duration::from_millis(ms),
            WAIT_LIST,
        ) {
            RefreshAsk::Start(tx) => {
                tx.send_replace(true);
                1
            }
            RefreshAsk::Wait(_) => panic!("no read runs"),
            RefreshAsk::Fresh => 0,
        };
        // A second for a minute, at one epoch: once per WAIT_LIST.
        let asked: usize = (0..60)
            .map(|s| reads(&mut memo, GROUP, Some(3), s * 1000))
            .sum();
        assert_eq!(asked, 6);
        // A new epoch is read at once, and then held back as well.
        let new: usize = (0..5)
            .map(|n| reads(&mut memo, GROUP, Some(4), 60_000 + n * 100))
            .sum();
        assert_eq!(new, 1);
        // Another group is its own.
        assert_eq!(reads(&mut memo, [8; 16], Some(3), 60_600), 1);
    }

    /// Re-review minor 2: a caller that comes while a read of the same epoch runs waits for that read and is answered
    /// when it ends (its send is then built again), rather than getting nothing at once; a read whose task went without
    /// ending does not count.
    #[tokio::test]
    async fn a_caller_during_a_running_read_waits_for_it() {
        use crate::sync::{LeafRefreshes, RefreshAsk};
        let mut memo = LeafRefreshes::default();
        let t = tokio::time::Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let RefreshAsk::Start(tx) = memo.ask(GROUP, Some(3), at(0), WAIT_LIST) else {
            panic!("the first caller reads");
        };
        let RefreshAsk::Wait(mut done) = memo.ask(GROUP, Some(3), at(1_000), WAIT_LIST) else {
            panic!("the second caller waits for that read");
        };
        let waiter = tokio::spawn(async move { done.wait_for(|read| *read).await.is_ok() });
        tokio::task::yield_now().await;
        assert!(!waiter.is_finished(), "not before the read ends");
        tx.send_replace(true);
        assert!(waiter.await.unwrap(), "answered once it ends");
        assert!(matches!(
            memo.ask(GROUP, Some(3), at(2_000), WAIT_LIST),
            RefreshAsk::Fresh
        ));
        assert!(matches!(
            memo.ask(GROUP, Some(3), at(11_000), WAIT_LIST),
            RefreshAsk::Start(_)
        ));
        // A read whose task went without ending: the next caller reads.
        let RefreshAsk::Start(gone) = memo.ask(GROUP, Some(5), at(12_000), WAIT_LIST) else {
            panic!("a new epoch reads");
        };
        drop(gone);
        assert!(matches!(
            memo.ask(GROUP, Some(5), at(12_500), WAIT_LIST),
            RefreshAsk::Start(_)
        ));
    }

    #[test]
    fn codes_come_from_the_fixed_lists() {
        assert_eq!(core_code("E_DEVICE_LIST_STALE"), "E_DEVICE_LIST_STALE");
        assert_eq!(core_code("E_SOMETHING_NEW"), "E_CORE_OTHER");
        assert_eq!(api_code("E_COMMIT_INVALID"), "E_COMMIT_INVALID");
        assert_eq!(api_code("E_SOMETHING_NEW"), "E_OTHER");
        assert!(gate_pending("E_DEVICE_LIST_STALE"));
        assert!(gate_pending("E_TIER_MISMATCH"));
        assert!(!gate_pending("E_CORE_STATE"));
        assert!(!gate_pending("E_UMK_CHANGED"));
    }
}
