//! Reports (protocol/09 § Reports): a person files one message to the people who run the host, and those people read and
//! close what was filed.
//!
//! Filing is one press: the message is read from the core at that moment, held to what the dialog showed, and sent. A
//! report that was never written leaves the queue after [`crate::sync::requests::UNSENT_DEADLINE`]. One whose answer was
//! lost is written again by the transport for its own few minutes, with the same key, so the host files it once. The queue
//! is memory only, so nothing is sent after a restart. The core keeps only that a report was filed, and when.
//!
//! A page of reports is answered to its caller and is in no state slice, no store and no log: every report holds a message
//! in the clear, with the keys of its files. Only the account's flag and the host's features are published
//! ([`crate::state::reports::ReportsState`]).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use dilla_core::cbor::decode_strict;
use dilla_core::envelope::{Envelope, EnvelopeType};

use crate::client::{Client, Inner, StoredAccess, now_s};
use crate::features::attachments::Descriptor;
use crate::features::preview::LinkPreview;
use crate::features::server_admin::{AdminError, Reply};
use crate::gateway::frames::Value;
use crate::http::routes as r;
use crate::state::{
    AccountPhase, AppState, ChannelId, GroupId, MessageId, Redacted, ReportId, UserId,
};
use crate::sync::GroupRow;
use crate::sync::api::{ApiError, try_core};
use crate::sync::requests::DIALOG_WAIT;
use crate::sync::value::{self, DecodeError, Rows, arr, at_least, bin16, opt, text, u53, uint};

mod held;
pub use held::{Held, HeldFiles, Sought};

/// The most reports one request may ask for (protocol/09 § Reports).
pub const MAX_ASKED: usize = 1000;
/// The longest note a status change may carry, in bytes.
pub const MAX_NOTE: usize = 1024;
/// The host's 409 to a decision on a report that somebody else has changed since: nothing was done.
pub const REPORT_CHANGED: &str = "E_REPORT_CHANGED";
/// The longest a press on Report goes without a result: a dialog that waits for one is never stuck.
pub const ANSWER_WITHIN: Duration = Duration::from_secs(30);

/// The message as the person saw it when they pressed Report.
#[derive(Clone, PartialEq, Eq)]
pub struct Shown {
    pub msg: MessageId,
    /// The text on the screen (`TimelineItem::body`).
    pub body: String,
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shown")
            .field("msg", &self.msg)
            .field("body", &Redacted(&self.body))
            .finish()
    }
}

/// How a press on Report ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filing {
    /// The host took all of it.
    Sent,
    /// The host took the text as it reads now, and not the first version with its files.
    SentPart,
    /// The host took the text as it reads now. Whether it has the first version with its files is not known, and that may
    /// still be sent in the next few minutes.
    SentRestUnknown,
    /// The host refused it, and would again.
    NotTaken,
    /// The message reads differently now than the dialog showed it. Nothing was sent.
    Changed,
    /// This device does not show that message there any more. Nothing was sent.
    TooLate,
    /// The host could not be reached. Nothing was sent, and nothing will be.
    Offline,
    /// No answer says whether the host took it, and it may still be sent in the next few minutes.
    Unknown,
}

/// The messages of which a report may have arrived without this session knowing: nothing may say of them that nothing was
/// sent. Memory only, as the queue is.
#[derive(Default)]
pub struct UnsureReports(Mutex<HashSet<MessageId>>);

impl UnsureReports {
    fn all(&self) -> MutexGuard<'_, HashSet<MessageId>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn holds(&self, msg: MessageId) -> bool {
        self.all().contains(&msg)
    }

    /// A press on Report begins. Until its [`Self::end`] it may have arrived too. Answers whether an earlier one may have.
    pub fn begin(&self, msg: MessageId) -> bool {
        !self.all().insert(msg)
    }

    /// The press ended as `how`. `before` is what [`Self::begin`] answered.
    pub fn end(&self, msg: MessageId, before: bool, how: Filing) {
        let mut all = self.all();
        match how {
            Filing::Sent => {
                all.remove(&msg);
            }
            Filing::Unknown | Filing::SentRestUnknown => {
                all.insert(msg);
            }
            // Sure of this press, and not of the ones before it.
            Filing::SentPart
            | Filing::NotTaken
            | Filing::Changed
            | Filing::TooLate
            | Filing::Offline => {
                if !before {
                    all.remove(&msg);
                }
            }
        }
    }
}

/// The host's finding on a report: whether the message is what its author sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finding {
    Verified,
    EnvelopeMalformed,
    NoCommitmentStored,
    CommitmentMismatch,
    KeyUnknown,
    KeyUnavailable,
    TagMismatch,
    /// One this app does not know: not confirmed.
    Other,
}

impl Finding {
    /// The host's word for it.
    pub fn of(word: &str) -> Self {
        match word {
            "verified" => Self::Verified,
            "envelope_malformed" => Self::EnvelopeMalformed,
            "no_commitment_stored" => Self::NoCommitmentStored,
            "commitment_mismatch" => Self::CommitmentMismatch,
            "franking_key_unknown" => Self::KeyUnknown,
            "franking_key_unavailable" => Self::KeyUnavailable,
            "tag_mismatch" => Self::TagMismatch,
            _ => Self::Other,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportStatus {
    Open,
    Resolved,
    Dismissed,
    /// One this app does not know, of a later host. It cannot be set.
    Other,
}

impl ReportStatus {
    fn wire(self) -> Option<u64> {
        match self {
            Self::Open => Some(0),
            Self::Resolved => Some(1),
            Self::Dismissed => Some(2),
            Self::Other => None,
        }
    }

    pub fn of(wire: u64) -> Self {
        match wire {
            0 => Self::Open,
            1 => Self::Resolved,
            2 => Self::Dismissed,
            _ => Self::Other,
        }
    }
}

/// Who filed a report.
#[derive(Clone, PartialEq, Eq)]
pub enum Reporter {
    /// The name the host gives.
    Named(String),
    /// An older host gives only the id, and this device knows the person.
    Known(UserId),
    /// Their account is deleted.
    Left,
    /// An older host gives only the id, and this device does not know it.
    Unknown,
}

/// Where a reported message was written, in the host's words.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    pub channel: String,
    pub community: String,
}

/// One report in the host's queue.
#[derive(Clone)]
pub struct Report {
    pub id: ReportId,
    pub reporter: Reporter,
    pub group: GroupId,
    /// The seq of the reported message, or of the reported edit.
    pub seq: u64,
    /// What was reported; `None` when it does not read as a message.
    pub message: Option<Reported>,
    pub finding: Finding,
    pub status: ReportStatus,
    /// Unix seconds.
    pub created: u64,
    /// The name of the message's author, when the host knows it.
    pub author: Option<String>,
    /// The channel or direct message it was written in, when the host says.
    pub channel: Option<ChannelId>,
    pub place: Option<Place>,
}

/// The reported message, from the report itself and never from this device's store.
#[derive(Clone)]
pub struct Reported {
    /// The id of what was reported: of an edit, the edit's own ([`Reported::original`]).
    pub msg: MessageId,
    pub body: String,
    pub files: Vec<ReportedFile>,
    pub previews: Vec<LinkPreview>,
    /// The message this is an edit of.
    pub edit_of: Option<MessageId>,
    /// It answers another message.
    pub answers: bool,
    /// The thread it was written in, by the message that began it.
    pub thread: Option<MessageId>,
    /// The envelope's type: 0 a message, 1 an edit.
    pub kind: u8,
    /// The SHA-256 of the envelope, which tells whether this device has the same one.
    pub digest: [u8; 32],
}

/// A file of a reported message, with what opens it. Its name and type are the author's words.
#[derive(Clone)]
pub struct ReportedFile {
    pub file: Descriptor,
}

/// One answer of the queue, newest first.
#[derive(Clone)]
pub struct ReportPage {
    pub reports: Vec<Report>,
    /// The page begins at the newest report: it takes the place of what was loaded before instead of following it.
    pub from_start: bool,
    /// Older reports can be had: by `before` on a host that withholds reports, else by asking for more.
    pub more: bool,
    /// The most reports this host can list. `usize::MAX` where the queue is read page by page.
    pub cap: usize,
}

// Hand-written: a report is a message in the clear with the keys of its files, and names the person who filed it.

impl std::fmt::Debug for Reporter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Named(_) => "Named",
            Self::Known(_) => "Known",
            Self::Left => "Left",
            Self::Unknown => "Unknown",
        })
    }
}

impl std::fmt::Debug for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Place { .. }")
    }
}

impl std::fmt::Debug for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Report")
            .field("id", &self.id)
            .field("message", &self.message)
            .field("finding", &self.finding)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Reported {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reported")
            .field("kind", &self.kind)
            .field("files", &self.files.len())
            .field("previews", &self.previews.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ReportedFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReportedFile { .. }")
    }
}

impl std::fmt::Debug for ReportPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReportPage")
            .field("reports", &self.reports.len())
            .field("from_start", &self.from_start)
            .field("more", &self.more)
            .field("cap", &self.cap)
            .finish()
    }
}

// ---- the flag ----

/// `GET /v1/accounts/me` element 4, bit 0: this account runs the host.
fn host_admin_of(account: &[u8]) -> Result<bool, DecodeError> {
    let v = value::decode(account)?;
    Ok(u53(&at_least(&v, 5)?[4])? & 1 != 0)
}

/// The account was read (at every ready, and when its profile opens). One that does not decode changes nothing.
pub(crate) fn on_account_read(inner: &Inner, account: &[u8]) {
    if let Ok(host_admin) = host_admin_of(account) {
        inner.publish(move |s| apply_host_admin(s, host_admin));
    }
}

/// An account that is signed out or failed stays without the flag, whatever a read that was in flight says.
fn apply_host_admin(s: &mut AppState, host_admin: bool) {
    s.reports.host_admin = host_admin
        && !matches!(
            s.account.phase,
            AccountPhase::Revoked | AccountPhase::Failed
        );
    if s.reports.host_admin {
        s.reports.refused = false;
    }
}

/// Refused here unless this account runs the host, as last read: nobody else's app asks for a report.
fn runs_the_host(inner: &Inner) -> Result<(), AdminError> {
    if inner.snapshot().reports.host_admin {
        Ok(())
    } else {
        Err(AdminError::local("E_FORBIDDEN"))
    }
}

/// A refusal of the queue: `E_FORBIDDEN` says that the account does not run the host any more.
fn refused(inner: &Inner, e: ApiError) -> AdminError {
    if e.code == "E_FORBIDDEN" {
        inner.publish(|s| {
            // Not said of an account that ended meanwhile.
            s.reports.refused = std::mem::take(&mut s.reports.host_admin);
        });
    }
    e.into()
}

// ---- filing ----

/// What the core hands over for a press on Report.
enum Handover {
    Bodies(Vec<Vec<u8>>),
    Ended(Filing),
}

/// The message a report's body, `[group_id, seq, envelope, k_f]`, hands over: the id of the message, also for an edit of
/// it, and the text.
fn carried(body: &[u8]) -> Option<Shown> {
    let envelope = decode_strict(body, |d| {
        d.array(4)?;
        d.skip()?;
        d.skip()?;
        let envelope = Envelope::decode(d.bytes()?);
        d.skip()?;
        Ok(envelope)
    });
    let e = envelope.ok()?.ok()?;
    let msg = match e.kind {
        EnvelopeType::Edit => e.reply_to?,
        _ => e.msg_id,
    };
    Some(Shown {
        msg: MessageId(*msg.as_bytes()),
        body: e.body,
    })
}

/// The bodies of the message at `seq`, if it is the one that was `shown` and still reads the same. The group and the seq
/// are the host's words, so neither says which message it is: the envelope does, which is what will be sent.
async fn hand_over(
    inner: &Inner,
    group: [u8; 16],
    seq: u64,
    shown: Shown,
) -> Result<Handover, AdminError> {
    let check = inner.stored_check();
    let read = move |c: &mut dilla_core::client::ClientCore| {
        let row = c
            .group_row(&group)
            .ok()
            .and_then(|raw| GroupRow::decode_one(&raw).ok().flatten());
        match row.map(|row| check.access(&row)) {
            Some(StoredAccess::Read) => {}
            // What was removed while this device was away is not known yet.
            Some(StoredAccess::Wait) => return Handover::Ended(Filing::Offline),
            Some(StoredAccess::Held) | None => return Handover::Ended(Filing::TooLate),
        }
        match c.report_bodies(&group, seq) {
            Ok(report) => {
                let Some(carried) = report
                    .bodies
                    .iter()
                    .map(|b| carried(b))
                    .collect::<Option<Vec<_>>>()
                else {
                    return Handover::Ended(Filing::NotTaken);
                };
                if carried.iter().any(|c| c.msg != shown.msg) {
                    Handover::Ended(Filing::TooLate)
                } else if carried.first().is_none_or(|now| now.body != shown.body) {
                    Handover::Ended(Filing::Changed)
                } else {
                    Handover::Bodies(report.bodies)
                }
            }
            Err(e) if e.code == "E_CORE_NOT_FOUND" => Handover::Ended(Filing::TooLate),
            // A row that does not read as an envelope: there is nothing the host could check.
            Err(_) => Handover::Ended(Filing::NotTaken),
        }
    };
    try_core(inner.engine().core(), read)
        .await
        .map_err(|_| AdminError::local("E_STOPPED"))
}

/// What became of one body.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    Taken,
    Refused,
    /// It never left this device, and never will.
    Never,
    /// It left, and nothing says what the host did with it.
    Unknown,
}

/// Sends one body. Only [`crate::sync::api::Api::socket_mutation`] tells a request that was never written (`E_NETWORK`)
/// from one whose answer was lost; a 429 or a 5xx may answer the second write of one that landed.
async fn send(inner: &Inner, body: Vec<u8>) -> Sent {
    let sent = inner
        .api()
        .socket_mutation::<r::FileReport>(&[], Some(body))
        .await;
    match sent {
        Ok(_) => Sent::Taken,
        Err(e) if (400..500).contains(&e.status) && e.status != 429 => Sent::Refused,
        // Too large to be written at all, and it always will be.
        Err(e) if e.is(0, "E_FRAME_LIMIT") => Sent::Refused,
        Err(e) if e.is(0, "E_NETWORK") => Sent::Never,
        Err(_) => Sent::Unknown,
    }
}

/// The group this device keeps `channel`'s messages in, a direct message's too: the one its timeline is read from,
/// whatever the host lists for the channel. `None` when it has none.
async fn group_of(inner: &Inner, channel: ChannelId) -> Option<[u8; 16]> {
    let (row, _) = inner.channel_access(channel).await?;
    Some(row.group_id)
}

/// The whole of a press; `taken` says once the host took the first body.
async fn file(
    inner: &Inner,
    group: [u8; 16],
    seq: u64,
    shown: Shown,
    taken: &AtomicBool,
) -> Result<Filing, AdminError> {
    let bodies = match hand_over(inner, group, seq, shown).await? {
        Handover::Bodies(bodies) => bodies,
        Handover::Ended(how) => return Ok(how),
    };
    let mut bodies = bodies.into_iter();
    // The core never answers without one.
    let Some(first) = bodies.next() else {
        return Ok(Filing::TooLate);
    };
    match send(inner, first).await {
        Sent::Taken => {}
        Sent::Refused => return Ok(Filing::NotTaken),
        Sent::Never => return Ok(Filing::Offline),
        Sent::Unknown => return Ok(Filing::Unknown),
    }
    // The host has it from here on, whatever becomes of the note that says so.
    taken.store(true, Ordering::Release);
    let at = now_s();
    let _ = try_core(inner.engine().core(), move |c| {
        c.report_filed(&group, seq, at)
    })
    .await;
    for body in bodies {
        match send(inner, body).await {
            Sent::Taken => {}
            Sent::Refused | Sent::Never => return Ok(Filing::SentPart),
            Sent::Unknown => return Ok(Filing::SentRestUnknown),
        }
    }
    Ok(Filing::Sent)
}

// ---- the queue ----

fn file_of(a: dilla_core::envelope::Attachment) -> ReportedFile {
    let side = |n: Option<u64>| n.and_then(|n| u32::try_from(n).ok());
    ReportedFile {
        file: Descriptor {
            blob_id: a.blob_id,
            key: a.key.into(),
            nonce: a.nonce,
            size: a.size,
            mime: a.mime,
            w: side(a.w),
            h: side(a.h),
            thumb: a.thumb,
            name: a.name,
        },
    }
}

fn reported(envelope: &[u8]) -> Option<Reported> {
    let e = Envelope::decode(envelope).ok()?;
    let edit = e.kind == EnvelopeType::Edit;
    Some(Reported {
        msg: MessageId(*e.msg_id.as_bytes()),
        body: e.body,
        files: e.attachments.into_iter().map(file_of).collect(),
        previews: e
            .previews
            .into_iter()
            .map(|p| LinkPreview {
                url: p.url,
                title: p.title,
                description: p.description,
                image: p.image,
            })
            .collect(),
        edit_of: e
            .reply_to
            .filter(|_| edit)
            .map(|id| MessageId(*id.as_bytes())),
        answers: !edit && e.reply_to.is_some(),
        thread: e.thread_id.map(|id| MessageId(*id.as_bytes())),
        kind: e.kind.as_u8(),
        digest: dilla_core::identity::sha256(envelope),
    })
}

/// One row: 8 elements from an older host, 12 since reports are withheld, and more from a later one.
fn report(row: &Value, known: &HashSet<UserId>) -> Result<Report, DecodeError> {
    let a = at_least(row, 8)?;
    let filed_by = UserId(bin16(&a[1])?);
    let maybe = |i: usize| a.get(i).unwrap_or(&Value::Null);
    Ok(Report {
        id: ReportId(bin16(&a[0])?),
        reporter: match a.get(8) {
            None if known.contains(&filed_by) => Reporter::Known(filed_by),
            None => Reporter::Unknown,
            Some(Value::Null) => Reporter::Left,
            Some(name) => Reporter::Named(text(name)?),
        },
        group: GroupId(bin16(&a[2])?),
        seq: uint(&a[3])?,
        message: reported(a[4].as_bytes().ok_or(DecodeError("report envelope"))?),
        finding: Finding::of(a[5].as_text().ok_or(DecodeError("report finding"))?),
        status: ReportStatus::of(uint(&a[6])?),
        created: uint(&a[7])?,
        author: opt(maybe(9), text)?,
        channel: opt(maybe(10), bin16)?.map(ChannelId),
        place: opt(maybe(11), |v| {
            let names = arr(v, 2)?;
            Ok(Place {
                channel: text(&names[0])?,
                community: text(&names[1])?,
            })
        })?,
    })
}

fn reports(raw: &[u8], known: &HashSet<UserId>) -> Result<Vec<Report>, DecodeError> {
    Rows::of(raw)?.iter().map(|v| report(v, known)).collect()
}

/// Everyone this device can put a name to: this account, the members of its servers and the people in its DMs.
fn known_people(s: &AppState) -> HashSet<UserId> {
    let members = s.members.values().flatten().map(|m| m.user_id);
    let partners = s.dms.all().iter().flat_map(|d| d.members.iter().copied());
    let own = s.account.user_id;
    members.chain(partners).chain(own).collect()
}

async fn ask(inner: &Inner, limit: usize, before: Option<ReportId>) -> Result<Vec<u8>, ApiError> {
    let (api, limit) = (inner.api(), limit.to_string());
    let answer = match before {
        None => {
            api.socket_call::<r::ListReports>(&[&limit], None, None, true)
                .await?
        }
        Some(id) => {
            api.socket_call::<r::ListReportsBefore>(&[&limit, &id.hex()], None, None, true)
                .await?
        }
    };
    Ok(answer.body)
}

/// [`ask`], with half as many each time the answer is over what one frame can hold (an older host, whose page has no
/// bound of its own). Answers the page and how many it was asked for.
async fn ask_what_fits(
    inner: &Inner,
    mut limit: usize,
    before: Option<ReportId>,
) -> Result<(Vec<u8>, usize), ApiError> {
    loop {
        match ask(inner, limit, before).await {
            Err(e) if e.code == "E_FRAME_LIMIT" && limit > 1 => limit /= 2,
            answer => return Ok((answer?, limit)),
        }
    }
}

async fn page(
    inner: &Inner,
    asked: usize,
    before: Option<ReportId>,
) -> Result<ReportPage, AdminError> {
    runs_the_host(inner)?;
    let asked = asked.clamp(1, MAX_ASKED);
    let paged = inner.snapshot().reports.features.withholds_reports();
    let mut before = before.filter(|_| paged);
    let mut answer = ask_what_fits(inner, asked, before).await;
    // The report the page was to follow is gone from the host: the queue is read from its start.
    if before.is_some() && matches!(&answer, Err(e) if e.is(400, "E_INVALID_REQUEST")) {
        before = None;
        answer = ask_what_fits(inner, asked, None).await;
    }
    let (raw, limit) = answer.map_err(|e| refused(inner, e))?;
    let reports = reports(&raw, &known_people(&inner.snapshot()))?;
    drop(raw);
    let (more, cap) = if paged {
        // Only an empty page is the last: a short one may have ended at the host's size bound, so it is asked for one more.
        let more = match reports.last() {
            None => false,
            Some(_) if reports.len() >= limit => true,
            Some(last) => match ask(inner, 1, Some(last.id)).await {
                Ok(next) => Rows::of(&next).is_ok_and(|rows| rows.iter().next().is_some()),
                Err(e) if e.code == "E_FORBIDDEN" => return Err(refused(inner, e)),
                Err(_) => true,
            },
        };
        (more, usize::MAX)
    } else {
        let cap = if limit < asked { limit } else { MAX_ASKED };
        (reports.len() >= limit && limit < cap, cap)
    };
    // The flag may have gone while the page was on its way, by a sign-out too.
    runs_the_host(inner)?;
    Ok(ReportPage {
        reports,
        from_start: before.is_none(),
        more,
        cap,
    })
}

/// Whether the host takes `note`: at most [`MAX_NOTE`] bytes, and no NUL.
pub fn note_fits(note: &str) -> bool {
    note.len() <= MAX_NOTE && !note.contains('\0')
}

async fn set_status(
    inner: &Inner,
    id: ReportId,
    seen: ReportStatus,
    to: ReportStatus,
    note: String,
) -> Result<(), AdminError> {
    runs_the_host(inner)?;
    let (Some(seen), Some(to), true) = (seen.wire(), to.wire(), note_fits(&note)) else {
        return Err(AdminError::local("E_INVALID_REQUEST"));
    };
    let mut body = vec![Value::Uint(to), Value::Text(note)];
    // An older host takes a decision whatever was decided before.
    if inner.snapshot().reports.features.withholds_reports() {
        body.push(Value::Uint(seen));
    }
    let body = Value::Array(body).encode();
    inner
        .api()
        .socket_mutation::<r::SetReportStatus>(&[&id.hex()], Some(body))
        .await
        .map_err(|e| refused(inner, e))?;
    Ok(())
}

/// The reports area's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Reports {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Reports`] handle.
    pub fn reports(&self) -> Reports {
        Reports {
            inner: self.inner().clone(),
        }
    }
}

impl Reports {
    /// Runs `work` as a dialog's request ([`DIALOG_WAIT`]), whoever calls it: what the socket did not take in time is taken
    /// out of the queue and never written.
    fn run<T, F>(&self, work: impl FnOnce(Arc<Inner>) -> F) -> Reply<T>
    where
        T: Send + 'static,
        F: std::future::Future<Output = Result<T, AdminError>> + Send + 'static,
    {
        let work = work(self.inner.clone());
        Reply::of(&self.inner, DIALOG_WAIT.scope((), work))
    }

    /// Reports the message at `seq` of `channel`, which the dialog showed as `shown`. If another message is there now, or
    /// it reads differently, nothing is sent. The answer comes within [`ANSWER_WITHIN`]: a press with none by then is
    /// [`Filing::Unknown`] (or [`Filing::SentRestUnknown`]), while the work goes on and still notes a report that the host
    /// took. An error is a client that stopped, which may be at any point: as good as `Unknown`.
    pub fn file_report(&self, channel: ChannelId, seq: u64, shown: Shown) -> Reply<Filing> {
        let taken = Arc::new(AtomicBool::new(false));
        let msg = shown.msg;
        // From the press on, so that it also holds for one whose dialog is gone.
        let before = self.inner.unsure_reports().begin(msg);
        let work = self.run({
            let taken = taken.clone();
            move |inner| async move {
                match group_of(&inner, channel).await {
                    Some(group) => file(&inner, group, seq, shown, &taken).await,
                    None => Ok(Filing::TooLate),
                }
            }
        });
        let inner = self.inner.clone();
        Reply::of(&self.inner, async move {
            let ended = match tokio::time::timeout(ANSWER_WITHIN, work.wait()).await {
                Ok(ended) => ended,
                Err(_) if taken.load(Ordering::Acquire) => Ok(Filing::SentRestUnknown),
                Err(_) => Ok(Filing::Unknown),
            };
            let how = *ended.as_ref().unwrap_or(&Filing::Unknown);
            inner.unsure_reports().end(msg, before, how);
            ended
        })
    }

    /// Whether a report of `msg` may have arrived without a sure answer, or is still being sent.
    pub fn may_have_arrived(&self, msg: MessageId) -> bool {
        self.inner.unsure_reports().holds(msg)
    }

    /// When this device first reported the message at `seq` of `channel`, in unix seconds.
    pub fn reported_at(&self, channel: ChannelId, seq: u64) -> Reply<Option<u64>> {
        self.run(move |inner| async move {
            let Some(group) = group_of(&inner, channel).await else {
                return Ok(None);
            };
            try_core(inner.engine().core(), move |c| {
                c.report_filed_at(&group, seq)
            })
            .await
            .map_err(|_| AdminError::local("E_STOPPED"))?
            .map_err(|e| AdminError::local(e.code))
        })
    }

    /// A page of the queue: the newest `asked` reports, or those after `before`. A host without
    /// [`crate::state::reports::Features::withholds_reports`] knows no `before`: more is had by asking for more, up to
    /// [`ReportPage::cap`]. Refused `E_FORBIDDEN` without asking the host unless this account runs it.
    pub fn list_reports(&self, asked: usize, before: Option<ReportId>) -> Reply<ReportPage> {
        self.run(move |inner| async move { page(&inner, asked, before).await })
    }

    /// Where each reported message is on this device, in the order asked. Nothing is asked of the host.
    pub fn look_up(&self, sought: Vec<Sought>) -> Reply<Vec<Held>> {
        self.run(move |inner| async move { held::look(&inner, sought).await })
    }

    /// Resolves, dismisses or opens a report again. `seen` is the status it was decided on: a report that has another by
    /// now is left as it is ([`REPORT_CHANGED`]). `note` is for the host's audit log ([`note_fits`]).
    pub fn set_report_status(
        &self,
        id: ReportId,
        seen: ReportStatus,
        to: ReportStatus,
        note: &str,
    ) -> Reply<()> {
        let note = note.to_owned();
        self.run(move |inner| async move { set_status(&inner, id, seen, to, note).await })
    }
}

#[cfg(test)]
mod tests;
