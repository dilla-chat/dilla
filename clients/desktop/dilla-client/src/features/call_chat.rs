//! The chat of a call (voice room Task 3.3): the lines people in a community voice channel's call write to each other,
//! wire 10's call-state kind 3 (protocol/04 § Call state payload, "Lines"). They live in [`VoiceState::chat`] and
//! nowhere else: not in the store, a timeline, an unread count, a notification, a preference or a log.
//!
//! - **They go with the call.** [`VoiceState::end_call`] drops every line, whichever way the call ended, and wipes the
//!   text once the last snapshot with it is gone ([`ChatText`]). The lines still to be sent are the chat's own pending
//!   ones: there is no second queue that could outlive the call.
//! - **Sending** ([`send`]): a line is shown at once, pending. [`crate::features::share_quality`]'s loop sends the
//!   pending ones in order, under the limit the call states share, after a due quality or watched set. A line that is not
//!   taken within [`KEPT_FOR`] of being written fails, whatever held it: no answer, a 429, a quality before it. One that
//!   failed is sent again only by the person ([`send_again`]), under the same id, so a receiver that has it shows it
//!   once. If the instance may have it all the same, the line says so ([`CallLine::may_have_gone`]).
//! - **A refusal of the person** (403: a timeout) fails every pending line: nothing is sent by itself once it is over.
//! - **Order** is the group's log's. A pending or failed line stands last.
//! - **Blocked people:** as with a channel's messages, their line is kept and the view decides ([`from_blocked`]).

use std::sync::Arc;
use std::time::Duration;

use tokio::time::Instant;
use zeroize::Zeroizing;

use crate::calls::CallPhase;
use crate::client::Client;
use crate::state::voice::VoiceState;
use crate::state::{AppState, DeviceId, UserId};
use crate::sync::timeline::{CallStateBody, CallStateRow};

/// The most lines kept: one more drops the oldest.
pub const MAX_LINES: usize = 500;
/// The most lines that wait to be sent.
pub const MAX_QUEUED: usize = 8;
/// A line not taken this long after it was written fails, whatever held it, and does not go out later: it is sealed
/// when it is sent, for whoever is in the call then.
pub const KEPT_FOR: Duration = Duration::from_secs(30);

/// Text of a call. Its `Debug` prints nothing of it, not its length either, and it has no `Display`: what shows it asks
/// for it ([`ChatText::as_str`]). Wiped when its last holder drops it.
#[derive(Clone, PartialEq, Eq)]
pub struct ChatText(Arc<Zeroizing<String>>);

impl ChatText {
    pub fn new(text: String) -> Self {
        Self(Arc::new(Zeroizing::new(text)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for ChatText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ChatText")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineState {
    /// Written here, and not yet taken by the instance.
    Pending,
    Sent,
    /// Not sent, and not tried again by itself.
    Failed,
}

/// One line. Its `Debug` says neither what it is nor whose.
#[derive(Clone, PartialEq, Eq)]
pub struct CallLine {
    pub id: [u8; 16],
    pub user: UserId,
    pub device: DeviceId,
    pub text: ChatText,
    /// The instance's receive time; of a line that is not sent, when it was written, by the instance's clock.
    pub ts_ms: u64,
    pub state: LineState,
    /// Its place in the call group's log; `None` until it is sent.
    pub log_seq: Option<u64>,
    /// When it was written here, or last sent again by hand; `None` of somebody else's.
    pub written: Option<Instant>,
    /// The instance may have taken it though no answer said so: of a line that failed, "not sent" is not certain.
    pub may_have_gone: bool,
}

impl std::fmt::Debug for CallLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CallLine")
    }
}

/// The own call's chat.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CallChat {
    /// Sent lines by their place in the log, then the own ones that are not sent, as written.
    pub lines: Vec<CallLine>,
    /// Somebody else was in the call before this device: there may be lines it cannot read.
    pub joined_late: bool,
}

impl std::fmt::Debug for CallChat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CallChat")
    }
}

/// Why a line was not taken for sending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatRefused {
    /// In no call of a community voice channel (a DM call has its conversation).
    NotInCall,
    /// The call is paused ([`crate::state::voice::OwnCall::paused`]).
    Paused,
    /// This person is in a timeout in the call's community.
    TimedOut,
    /// Nothing in it that shows.
    Empty,
    /// Over [`dilla_core::assets::MAX_CHAT_BYTES`].
    TooLong,
    /// [`MAX_QUEUED`] lines wait already.
    Busy,
}

/// `text` as a line can carry it: line breaks as line feeds, a tab as a space, no other control character.
fn clean(text: &str) -> Zeroizing<String> {
    // Never longer than `text`: it does not grow, so no part is left behind.
    let mut out = Zeroizing::new(String::with_capacity(text.len()));
    let mut before = None;
    for c in text.chars() {
        match c {
            '\n' if before == Some('\r') => {}
            '\r' | '\n' => out.push('\n'),
            '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
        before = Some(c);
    }
    out
}

/// What `text` is as a line of its own, whoever writes it and wherever.
fn as_line(text: &str) -> Result<ChatText, ChatRefused> {
    let mut text = clean(text);
    if text.len() > dilla_core::assets::MAX_CHAT_BYTES {
        return Err(ChatRefused::TooLong);
    }
    if !dilla_core::assets::chat_text_ok(&text) {
        return Err(ChatRefused::Empty);
    }
    Ok(ChatText::new(std::mem::take(&mut *text)))
}

/// Whether `text` can be a line: [`ChatRefused::TooLong`] or [`ChatRefused::Empty`] if not. The field asks before it
/// sends, by the rule [`send`] goes by.
pub fn sendable(text: &str) -> Result<(), ChatRefused> {
    as_line(text).map(|_| ())
}

/// The line `text` may be sent as in `s`, at `now_s` by the instance's clock.
fn admit(s: &AppState, text: &str, now_s: u64) -> Result<ChatText, ChatRefused> {
    holds_back(s, now_s).map_or_else(|| as_line(text), Err)
}

/// Why no line can be sent in `s`, at `now_s` by the instance's clock, whatever it says.
pub fn holds_back(s: &AppState, now_s: u64) -> Option<ChatRefused> {
    let call = &s.voice.call;
    let Some(community) = call.community.filter(|_| call.phase == CallPhase::In) else {
        return Some(ChatRefused::NotInCall);
    };
    if call.paused() {
        return Some(ChatRefused::Paused);
    }
    if crate::features::members::own_timeout(s, community, now_s).is_some() {
        return Some(ChatRefused::TimedOut);
    }
    (waiting(&s.voice).count() >= MAX_QUEUED).then_some(ChatRefused::Busy)
}

/// The own call's group, if that is still `call`.
fn still_in(s: &AppState, call: [u8; 16]) -> Result<[u8; 16], ChatRefused> {
    let group = s.voice.call.group_id.filter(|g| *g == call);
    group.ok_or(ChatRefused::NotInCall)
}

/// Writes `text` into the chat of the own call, whose group is `call`: it is shown at once, pending, and sent. The line's
/// id. Refused where the own call is another by now: what was typed for some people does not go to others.
pub fn send(client: &Client, call: [u8; 16], text: &str) -> Result<[u8; 16], ChatRefused> {
    let inner = client.inner();
    let s = inner.snapshot();
    let now_s = inner.api().server_now_s();
    let group = still_in(&s, call)?;
    let text = admit(&s, text, now_s)?;
    let (Some(user), Some(device)) = (s.account.user_id, s.account.device_id) else {
        return Err(ChatRefused::NotInCall);
    };
    let id = crate::sync::requests::random_idem()
        .and_then(|b| b.try_into().ok())
        .ok_or(ChatRefused::Busy)?;
    let line = CallLine {
        id,
        user,
        device,
        text,
        ts_ms: now_s * 1000,
        state: LineState::Pending,
        log_seq: None,
        written: Some(Instant::now()),
        may_have_gone: false,
    };
    inner.publish(move |s| write(&mut s.voice, group, line));
    crate::features::share_quality::start(inner);
    Ok(id)
}

/// Sends the failed line `line` again, under its id, or answers why [`send`] would refuse it. Nothing happens to one that
/// did not fail. The last word is the future's: presses faster than the snapshots are judged one after the other there.
pub fn send_again(
    client: &Client,
    line: [u8; 16],
) -> Result<impl Future<Output = Result<(), ChatRefused>> + use<>, ChatRefused> {
    let inner = client.inner();
    let now_s = inner.api().server_now_s();
    if let Some(why) = holds_back(&inner.snapshot(), now_s) {
        return Err(why);
    }
    let (tell, told) = tokio::sync::oneshot::channel();
    inner.publish(move |s| {
        let _ = tell.send(again(s, line, now_s));
    });
    crate::features::share_quality::start(inner);
    Ok(async { told.await.unwrap_or(Err(ChatRefused::NotInCall)) })
}

/// Whether `line` is of a person this account blocked: the view treats it as it does their message in a channel.
pub fn from_blocked(state: &AppState, line: &CallLine) -> bool {
    Some(line.user) != state.account.user_id
        && crate::features::blocks::is_blocked(state, line.user)
}

/// The lines that wait to be sent, in order.
pub(crate) fn waiting(v: &VoiceState) -> impl Iterator<Item = &CallLine> {
    v.chat
        .lines
        .iter()
        .filter(|l| l.state == LineState::Pending)
}

/// Puts the own `line` last, if the call `group` it was written in still is the own call. Several presses between two
/// snapshots can pass [`send`]'s count together: one too many is shown as failed, not lost.
fn write(v: &mut VoiceState, group: [u8; 16], mut line: CallLine) {
    if v.call.phase != CallPhase::In || v.call.group_id != Some(group) {
        return;
    }
    if waiting(v).count() >= MAX_QUEUED {
        line.state = LineState::Failed;
    }
    push(v, line);
}

/// The line `id` waits again, or why it does not.
fn again(s: &mut AppState, id: [u8; 16], now_s: u64) -> Result<(), ChatRefused> {
    let lines = &s.voice.chat.lines;
    let Some(at) = lines
        .iter()
        .position(|l| l.id == id && l.state == LineState::Failed)
    else {
        return Ok(());
    };
    admit(s, lines[at].text.as_str(), now_s)?;
    let mut line = s.voice.chat.lines.remove(at);
    line.state = LineState::Pending;
    line.written = Some(Instant::now());
    push(&mut s.voice, line);
    Ok(())
}

/// Puts `line` in its place: by the log, after every sent line; one that is not sent goes last.
fn push(v: &mut VoiceState, line: CallLine) {
    let lines = &mut v.chat.lines;
    let at = match line.log_seq {
        Some(n) => lines
            .iter()
            .position(|l| l.log_seq.is_none_or(|m| m > n))
            .unwrap_or(lines.len()),
        None => lines.len(),
    };
    lines.insert(at, line);
    if lines.len() > MAX_LINES {
        lines.remove(0);
    }
}

/// The instance took the pending line `id` at `log_seq` of the log, at `ts_ms`.
pub(crate) fn sent(v: &mut VoiceState, id: [u8; 16], log_seq: u64, ts_ms: u64) {
    let lines = &mut v.chat.lines;
    let Some(at) = lines.iter().position(|l| l.id == id && l.log_seq.is_none()) else {
        return;
    };
    let mut line = lines.remove(at);
    line.state = LineState::Sent;
    line.log_seq = Some(log_seq);
    line.ts_ms = ts_ms;
    push(v, line);
}

/// The pending line `id` was not sent; `None`: every pending one.
pub(crate) fn failed(v: &mut VoiceState, id: Option<[u8; 16]>) {
    for l in &mut v.chat.lines {
        if l.state == LineState::Pending && id.is_none_or(|id| id == l.id) {
            l.state = LineState::Failed;
        }
    }
}

/// When the first of the lines that wait runs out of time ([`KEPT_FOR`]).
pub(crate) fn first_end(v: &VoiceState) -> Option<Instant> {
    waiting(v).filter_map(|l| l.written).min().map(end_of)
}

fn end_of(written: Instant) -> Instant {
    written + KEPT_FOR
}

/// The lines that wait and ran out of time by `now` failed.
pub(crate) fn expire(v: &mut VoiceState, now: Instant) {
    for l in &mut v.chat.lines {
        if l.state == LineState::Pending && l.written.is_some_and(|at| end_of(at) <= now) {
            l.state = LineState::Failed;
        }
    }
}

/// The post of the line `id` ended without an answer: the instance may have it.
pub(crate) fn unanswered(v: &mut VoiceState, id: [u8; 16]) {
    if let Some(l) = v
        .chat
        .lines
        .iter_mut()
        .find(|l| l.id == id && l.log_seq.is_none())
    {
        l.may_have_gone = true;
    }
}

/// Takes a line the core accepted from the own call's group (the caller asked that): in a community's call only, and
/// once per sending device and id. Whether it was taken. The sender need not be in the published roster: the core
/// checked its leaf, and the roster is read a moment later.
pub(crate) fn take(v: &mut VoiceState, row: &CallStateRow) -> bool {
    let CallStateBody::Chat {
        line,
        text,
        log_seq,
    } = &row.body
    else {
        return false;
    };
    let device = DeviceId(row.sender_device);
    let had = |l: &CallLine| l.device == device && l.id == *line;
    if v.call.community.is_none() || v.chat.lines.iter().any(had) {
        return false;
    }
    push(
        v,
        CallLine {
            id: *line,
            user: UserId(row.sender_user),
            device,
            text: text.clone(),
            ts_ms: row.recv_ts.saturating_mul(1000),
            state: LineState::Sent,
            log_seq: Some(*log_seq),
            written: None,
            may_have_gone: false,
        },
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::share_quality::{receive, take_pending};
    use crate::state::CommunityId;
    use crate::state::voice::OwnCall;

    const GROUP: [u8; 16] = [9; 16];
    const HOME: CommunityId = CommunityId([5; 16]);
    const ADA: UserId = UserId([0xa; 16]);
    const MIRA: UserId = UserId([0xb; 16]);
    const SUPPER: &str = "supper is ready";

    /// Ada's client, in Lounge with Mira.
    fn in_call() -> AppState {
        let mut s = AppState::default();
        s.account.user_id = Some(ADA);
        s.account.device_id = Some(DeviceId([1; 16]));
        s.voice.call = OwnCall {
            phase: CallPhase::In,
            community: Some(HOME),
            group_id: Some(GROUP),
            epoch: Some(3),
            ..OwnCall::default()
        };
        s
    }

    fn own(n: u8, text: &str) -> CallLine {
        CallLine {
            id: [n; 16],
            user: ADA,
            device: DeviceId([1; 16]),
            text: ChatText::new(text.into()),
            ts_ms: 1,
            state: LineState::Pending,
            log_seq: None,
            written: Some(Instant::now()),
            may_have_gone: false,
        }
    }

    fn row(device: u8, line: u8, log_seq: u64) -> CallStateRow {
        CallStateRow {
            sender_user: MIRA.0,
            sender_device: [device; 16],
            body: CallStateBody::Chat {
                line: [line; 16],
                text: ChatText::new(SUPPER.into()),
                log_seq,
            },
            seq: 1,
            recv_ts: 1_700_000_000,
        }
    }

    fn ids(v: &VoiceState) -> Vec<u8> {
        v.chat.lines.iter().map(|l| l.id[0]).collect()
    }

    /// Every way out of a call goes through `VoiceState::end_call` (features/voice.rs names them); the next call starts
    /// empty and finds nothing to send, also when it is the same call joined again.
    #[test]
    fn the_lines_go_with_the_call() {
        for (next, error) in [
            (None, None),
            (Some(crate::state::ChannelId([7; 16])), None),
            (None, Some("E_REMOVED".to_owned())),
            (None, Some("E_DISCONNECTED".to_owned())),
        ] {
            let mut s = in_call();
            assert!(receive(&mut s.voice, GROUP, &row(2, 1, 4), 1));
            write(&mut s.voice, GROUP, own(2, "coming"));
            s.voice.chat.joined_late = true;
            assert_eq!(waiting(&s.voice).count(), 1);
            s.voice.end_call(OwnCall {
                next,
                error,
                ..OwnCall::default()
            });
            assert_eq!(s.voice.chat, CallChat::default());
            // A press that was on its way when the call ended.
            write(&mut s.voice, GROUP, own(3, "late"));
            s.voice.call = in_call().voice.call;
            assert_eq!(waiting(&s.voice).count(), 0);
            s.voice.call.group_id = Some([8; 16]);
            write(&mut s.voice, GROUP, own(3, "late"));
            assert!(s.voice.chat.lines.is_empty(), "another call's");
        }
    }

    #[test]
    fn a_line_never_prints() {
        let r = row(2, 1, 4);
        let mut s = in_call();
        assert!(receive(&mut s.voice, GROUP, &r, 1));
        write(&mut s.voice, GROUP, own(2, SUPPER));
        let line = s.voice.chat.lines[0].clone();
        let mut joining = VoiceState::default();
        joining.call.phase = CallPhase::Joining;
        receive(&mut joining, GROUP, &r, 1);
        assert_eq!(joining.pending_call_states.len(), 1);
        let what = crate::features::share_quality::What::Chat {
            line: [1; 16],
            text: line.text.clone(),
        };
        // The text, its length, the line's id, the sender's device and user.
        let secret = [
            "supper", "15", "1, 1", "2, 2", "11, 11", "0b0b", "0202", "0101",
        ];
        for printed in [
            format!("{r:?}"),
            format!("{:?}", r.body),
            format!("{line:?}"),
            format!("{:?}", line.text),
            format!("{what:?}"),
            format!("{:?}", s.voice.chat),
            format!("{:?}", joining.pending_call_states),
        ] {
            for x in secret {
                assert!(!printed.contains(x), "{x} is in a Debug");
            }
        }
        for whole in [
            format!("{:?}", s.voice),
            format!("{s:?}"),
            format!("{joining:?}"),
        ] {
            assert!(!whole.contains("supper"));
        }
    }

    #[test]
    fn a_line_sent_twice_shows_once() {
        let mut s = in_call();
        assert!(receive(&mut s.voice, GROUP, &row(2, 1, 4), 1));
        assert!(!receive(&mut s.voice, GROUP, &row(2, 1, 9), 2));
        assert_eq!(s.voice.chat.lines.len(), 1);
        assert_eq!(s.voice.chat.lines[0].log_seq, Some(4), "where it stood");
        assert!(receive(&mut s.voice, GROUP, &row(3, 1, 10), 3));
        assert_eq!(s.voice.chat.lines.len(), 2, "another device's own line");
    }

    #[test]
    fn lines_keep_the_group_s_order() {
        let mut s = in_call();
        let v = &mut s.voice;
        write(v, GROUP, own(1, "mine"));
        write(v, GROUP, own(2, "mine too"));
        assert!(receive(v, GROUP, &row(2, 5, 10), 1));
        assert_eq!(ids(v), [5, 1, 2], "what is not sent stands last");
        // Taken at 12, in the same second as 11 and 13: 13 was read before the answer, 11 comes after it.
        assert!(receive(v, GROUP, &row(2, 7, 13), 2));
        sent(v, [1; 16], 12, 1_700_000_000_000);
        assert!(receive(v, GROUP, &row(3, 6, 11), 3));
        assert_eq!(ids(v), [5, 6, 1, 7, 2]);
        let mine = &v.chat.lines[2];
        assert_eq!(mine.state, LineState::Sent);
        assert_eq!(mine.ts_ms, 1_700_000_000_000);
        failed(v, Some([2; 16]));
        assert!(receive(v, GROUP, &row(2, 8, 14), 4));
        assert_eq!(ids(v), [5, 6, 1, 7, 8, 2], "a failed one too");
    }

    #[test]
    fn only_the_own_call_s_group_is_heard() {
        let mut s = in_call();
        assert!(!receive(&mut s.voice, [8; 16], &row(2, 1, 4), 1));
        s.voice.call.community = None;
        assert!(!receive(&mut s.voice, GROUP, &row(2, 1, 4), 1), "a DM call");
        assert!(s.voice.chat.lines.is_empty());

        // While joining: kept, then taken for the own group. Many lines leave a share's quality its place.
        let mut v = VoiceState::default();
        assert!(!receive(&mut v, GROUP, &row(2, 1, 4), 1));
        assert!(v.pending_call_states.is_empty(), "in no call");
        v.call.phase = CallPhase::Joining;
        let quality = CallStateRow {
            body: CallStateBody::Quality {
                stream: [2; 16],
                height: 720,
                fps: 30,
            },
            ..row(2, 0, 0)
        };
        receive(&mut v, GROUP, &quality, 1);
        receive(&mut v, [8; 16], &row(2, 99, 1), 2);
        for n in 1..=16 {
            receive(&mut v, GROUP, &row(2, n, u64::from(n)), 3);
        }
        v.call = in_call().voice.call;
        take_pending(&mut v);
        assert_eq!(ids(&v), (1..=16).collect::<Vec<u8>>());
        assert_eq!(v.share_settings.len(), 1);
        assert!(v.pending_call_states.is_empty());
    }

    #[test]
    fn the_five_hundred_and_first_line_drops_the_first() {
        let mut s = in_call();
        write(&mut s.voice, GROUP, own(7, "still to go"));
        for n in 0..MAX_LINES as u64 {
            let mut r = row(2, 0, n);
            let mut line = [0; 16];
            line[..8].copy_from_slice(&n.to_le_bytes());
            r.body = CallStateBody::Chat {
                line,
                text: ChatText::new(SUPPER.into()),
                log_seq: n,
            };
            assert!(receive(&mut s.voice, GROUP, &r, n));
        }
        let lines = &s.voice.chat.lines;
        assert_eq!(lines.len(), MAX_LINES);
        assert_eq!(lines[0].log_seq, Some(1));
        assert_eq!(lines[MAX_LINES - 1].id, [7; 16], "the own one stays");
    }

    #[test]
    fn what_holds_a_line_back() {
        let s = in_call();
        assert_eq!(holds_back(&s, 0), None);
        assert_eq!(
            holds_back(&AppState::default(), 0),
            Some(ChatRefused::NotInCall)
        );
        let mut full = s.clone();
        for n in 1..=8 {
            write(&mut full.voice, GROUP, own(n, "hi"));
        }
        assert_eq!(holds_back(&full, 0), Some(ChatRefused::Busy));
        let mut paused = full.clone();
        paused.voice.call.error = Some("E_HELD".into());
        assert_eq!(holds_back(&paused, 0), Some(ChatRefused::Paused));
        let mut out = full;
        out.people.timeouts.insert(HOME, [(ADA, 1_000)].into());
        assert_eq!(holds_back(&out, 999), Some(ChatRefused::TimedOut));
        assert_eq!(holds_back(&out, 1_000), Some(ChatRefused::Busy));
    }

    /// What was typed for one call does not go into the next.
    #[test]
    fn a_line_goes_into_its_own_call_alone() {
        let s = in_call();
        assert_eq!(still_in(&s, GROUP), Ok(GROUP));
        assert_eq!(still_in(&s, [77; 16]), Err(ChatRefused::NotInCall));
        assert_eq!(
            still_in(&AppState::default(), GROUP),
            Err(ChatRefused::NotInCall)
        );
    }

    #[test]
    fn a_refused_line_fails_and_can_be_sent_again() {
        let mut s = in_call();
        for n in 1..=8 {
            assert!(admit(&s, "hi", 0).is_ok());
            write(&mut s.voice, GROUP, own(n, "hi"));
        }
        assert_eq!(admit(&s, "hi", 0), Err(ChatRefused::Busy));
        // Presses faster than the snapshots: shown as failed.
        write(&mut s.voice, GROUP, own(9, "hi"));
        assert_eq!(s.voice.chat.lines[8].state, LineState::Failed);
        assert_eq!(again(&mut s, [9; 16], 0), Err(ChatRefused::Busy));
        assert_eq!(s.voice.chat.lines[8].state, LineState::Failed, "busy");

        failed(&mut s.voice, Some([1; 16]));
        assert_eq!(waiting(&s.voice).count(), 7);
        // Two presses between two snapshots: the first line goes, and the second says that it does not.
        assert_eq!(again(&mut s, [1; 16], 0), Ok(()));
        assert_eq!(again(&mut s, [9; 16], 0), Err(ChatRefused::Busy));
        assert_eq!(again(&mut s, [1; 16], 0), Ok(()), "on its way");
        assert_eq!(ids(&s.voice), [2, 3, 4, 5, 6, 7, 8, 9, 1]);
        assert_eq!(waiting(&s.voice).last().unwrap().id, [1; 16]);
        // A refusal of the person fails them all, and only a press sends one again.
        failed(&mut s.voice, None);
        assert_eq!(waiting(&s.voice).count(), 0);
        s.people
            .timeouts
            .entry(HOME)
            .or_default()
            .insert(ADA, 1_000);
        assert_eq!(again(&mut s, [1; 16], 999), Err(ChatRefused::TimedOut));
        assert_eq!(waiting(&s.voice).count(), 0, "in the timeout");
        for l in &mut s.voice.chat.lines {
            l.written = None;
        }
        assert_eq!(again(&mut s, [1; 16], 1_000), Ok(()));
        assert_eq!(waiting(&s.voice).count(), 1);
        assert!(first_end(&s.voice).is_some(), "its time starts anew");
        // An answer to a line that is sent changes nothing.
        sent(&mut s.voice, [1; 16], 4, 5);
        sent(&mut s.voice, [1; 16], 6, 7);
        failed(&mut s.voice, Some([1; 16]));
        let line = &s.voice.chat.lines[0];
        assert_eq!((line.state, line.log_seq), (LineState::Sent, Some(4)));
    }

    #[test]
    fn what_may_not_be_sent_says_why() {
        let s = in_call();
        assert_eq!(
            admit(&s, "a\r\nb\tc\u{7}\rd", 0).unwrap().as_str(),
            "a\nb c\nd"
        );
        for empty in ["", " \n", "\u{200b}", "\u{200d}\u{2800}", "\u{1b}"] {
            assert_eq!(admit(&s, empty, 0), Err(ChatRefused::Empty));
        }
        assert!(admit(&s, &"x".repeat(640), 0).is_ok());
        assert_eq!(admit(&s, &"x".repeat(641), 0), Err(ChatRefused::TooLong));
        // The field's question, without a call: the same answers.
        assert_eq!(sendable("hi"), Ok(()));
        assert_eq!(sendable(" \n"), Err(ChatRefused::Empty));
        assert_eq!(sendable(&"x".repeat(641)), Err(ChatRefused::TooLong));
        let mut timed = in_call();
        timed
            .people
            .timeouts
            .entry(HOME)
            .or_default()
            .insert(ADA, 1_000);
        assert_eq!(admit(&timed, "hi", 999), Err(ChatRefused::TimedOut));
        assert!(admit(&timed, "hi", 1_000).is_ok());
        let mut paused = in_call();
        paused.voice.call.error = Some("E_UMK_CHANGED".into());
        assert_eq!(admit(&paused, "hi", 0), Err(ChatRefused::Paused));
        let mut dm = in_call();
        dm.voice.call.community = None;
        let mut joining = in_call();
        joining.voice.call.phase = CallPhase::Joining;
        for s in [dm, joining, AppState::default()] {
            assert_eq!(admit(&s, "hi", 0), Err(ChatRefused::NotInCall));
        }
    }

    /// A line is no message: it changes the call's chat and nothing else, so no unread count, notification or history
    /// can come of it. A blocked person's is kept, as their message in a channel is.
    #[test]
    fn a_line_is_no_message() {
        let mut s = in_call();
        s.blocked.insert(MIRA);
        let mut notices = crate::features::notify::NoticeTracker::default();
        notices.observe(&s);
        let before = s.clone();
        assert!(receive(&mut s.voice, GROUP, &row(2, 1, 4), 1));
        assert!(notices.observe(&s).is_empty());
        assert!(from_blocked(&s, &s.voice.chat.lines[0]));
        assert!(!from_blocked(&s, &own(1, "mine")));
        s.voice.chat = CallChat::default();
        assert_eq!(s.voice, before.voice);
        assert_eq!(format!("{s:?}"), format!("{before:?}"));
    }
}
