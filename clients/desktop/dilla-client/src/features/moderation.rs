//! Area **members** (Task 14): kick, ban, unban, timeout and warn with evidence; and (Task 28 wave 2, lane A) the
//! moderated removal of another person's message with its reason, its signed proof and its sealed evidence.
//!
//! Ports: packages/client-core/src/admin/controller.ts (`kickMember`, `banMember`, `unbanMember`, `loadBans`), the
//! worker's timeout and warning commands (worker/controller.ts `setMemberTimeout`, `clearMemberTimeout`,
//! `getMemberTimeout`, `warnMember`), the input checks of packages/web/src/screens/admin/Moderation.tsx, and the
//! worker's moderated removal (`moderateRemoveMessage`, `resolveManualRemoval`, `resumeManualRemovalEvidence`,
//! `uploadManualRemovalEvidence`, `sealedEvidence`) with the page's retry (web `conversation/manual-removal.ts`).
//!
//! A removal's proof is signed and its evidence sealed by the same core and Bot transport the web client uses
//! (`ClientCore::prepare_manual_removal_evidence`, the core's durable outbox, and the sealed app operation 161): no
//! crypto of the desktop's own. The evidence is the reason: none of the message's words are taken, kept or sent. The
//! reason is plaintext: this module holds it in [`Zeroizing`] buffers and wipes the copies it reads back from the core.
//! Past `sealed_evidence` the sealed transport copies it (into its `BotArg`s, `SealedCommand`, `Submit` and the CBOR
//! request); those copies are wiped as they go (`BotArg`'s drop, `Value::encode_wiped`), not held here.
//!
//! The view offers an action only where `features::members::menu_for` says the caller may take it, but that gate is
//! advisory: the instance decides each request again. A 403 means the access the view held is stale, so the access
//! and the member list are read again before the refusal is handed on with its own code.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use dilla_core::client::{
    ClientCore, ClientError as CoreError, ManualCase, ManualRemovalEvidence, ManualWarningEvidence,
};
use zeroize::{Zeroize, Zeroizing};

use crate::client::{Client, Inner};
use crate::features::bot_admin::{BotArg, BotOperations, BotRequest, OpError, default_transport};
use crate::features::members::reload_members;
use crate::features::roles::{
    call, load_access, perm, rank, refusal, request_id, viewer_channel_bits,
};
use crate::gateway::frames::Value;
use crate::http::routes as r;
use crate::state::members::BanSummary;
use crate::state::messages::{ReasonEnd, decode_timeline};
use crate::state::{AppState, ChannelId, CommunityId, MessageId, TimelineItem, UserId, hex};
use crate::sync::GroupRow;
use crate::sync::api::{ApiError, try_core};
use crate::sync::value::{DecodeError, Rows, at_least, bin16, text, u53, uint};

/// A ban lasts at least an hour and at most a hundred years (controller.ts).
pub const BAN_SECONDS_MIN: u64 = 3600;
pub const BAN_SECONDS_MAX: u64 = 3_153_600_000;
/// routes.ts `BAN_REASON_MAX_BYTES`, Moderation.tsx `REASON_MAX_BYTES`.
pub const REASON_MAX_BYTES: usize = 512;
/// routes.ts `BANS_MAX`.
pub const BANS_MAX: usize = 10_000;

/// Moderation.tsx `BAN_LENGTHS`: the select's lengths in seconds; `Forever` sends none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BanLength {
    Hour,
    Day,
    Week,
    Month,
    Forever,
}

impl BanLength {
    pub const ALL: [BanLength; 5] = [
        Self::Hour,
        Self::Day,
        Self::Week,
        Self::Month,
        Self::Forever,
    ];

    pub fn seconds(self) -> Option<u64> {
        match self {
            Self::Hour => Some(3600),
            Self::Day => Some(86_400),
            Self::Week => Some(604_800),
            Self::Month => Some(2_592_000),
            Self::Forever => None,
        }
    }

    /// The strings key (`mod.ban.duration.<key>`).
    pub fn key(self) -> &'static str {
        match self {
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Forever => "forever",
        }
    }
}

/// Moderation.tsx `TIMEOUT_LENGTHS`: `Clear` lifts a timeout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeoutLength {
    TenMinutes,
    Hour,
    Day,
    Clear,
}

impl TimeoutLength {
    pub const ALL: [TimeoutLength; 4] = [Self::TenMinutes, Self::Hour, Self::Day, Self::Clear];

    pub fn seconds(self) -> Option<u64> {
        match self {
            Self::TenMinutes => Some(600),
            Self::Hour => Some(3600),
            Self::Day => Some(86_400),
            Self::Clear => None,
        }
    }

    /// The strings key (`mod.timeout.duration.<key>`).
    pub fn key(self) -> &'static str {
        match self {
            Self::TenMinutes => "tenMinutes",
            Self::Hour => "hour",
            Self::Day => "day",
            Self::Clear => "clear",
        }
    }
}

/// Why the instance would refuse a reason (Moderation.tsx `reasonProblem`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasonProblem {
    Long,
    Control,
}

/// Moderation.tsx `reasonProblem`: over 512 bytes, or a control character other than a line feed or a tab.
pub fn reason_problem(reason: &str) -> Option<ReasonProblem> {
    if reason.len() > REASON_MAX_BYTES {
        return Some(ReasonProblem::Long);
    }
    let bad = |c: char| {
        let n = u32::from(c);
        (n <= 0x08)
            || n == 0x0b
            || n == 0x0c
            || n == 0x0d
            || (0x0e..=0x1f).contains(&n)
            || (0x7f..=0x9f).contains(&n)
    };
    reason.chars().any(bad).then_some(ReasonProblem::Control)
}

/// What became of a warning's sealed evidence (worker/controller.ts `warnMember`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Evidence {
    /// The Bot stored it.
    Accepted,
    /// Staged on this device and owed to the Bot: a later resume delivers it.
    Pending,
    Rejected,
    Unknown,
    /// The community has no Bot that takes cases, or the person was told so: the reason is kept nowhere.
    NoBot,
}

/// The instance's receipt of a warning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WarnReceipt {
    pub request_id: [u8; 16],
    pub action_id: [u8; 16],
    pub revision: u64,
    pub accepted_at: u64,
    pub evidence: Evidence,
    /// The Bot's code, when it refused the case ([`Evidence::Rejected`]).
    pub refused: Option<&'static str>,
}

/// Unix seconds by this device's clock.
fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// [`Moderation::timeout_for`]'s request: `PUT [request, expires]`, whose answer must echo both, or `DELETE [request]`.
/// The request id is the idempotency key. Answers the expiry now in force.
async fn send_timeout(
    api: &crate::sync::api::Api,
    community: CommunityId,
    user: UserId,
    request: [u8; 16],
    expires: Option<u64>,
) -> Result<Option<u64>, ApiError> {
    let (c, u) = (community.hex(), user.hex());
    let Some(expires) = expires else {
        let body = Value::Array(vec![Value::Bytes(request.to_vec())]).encode();
        return api
            .socket_call::<r::DeleteMemberTimeout>(
                &[&c, &u],
                Some(body),
                Some(request.to_vec()),
                true,
            )
            .await
            .map(|_| None);
    };
    let body = Value::Array(vec![Value::Bytes(request.to_vec()), Value::Uint(expires)]).encode();
    let raw = api
        .socket_call::<r::PutMemberTimeout>(&[&c, &u], Some(body), Some(request.to_vec()), true)
        .await?
        .body;
    let v = decode(&raw)?;
    let a = at_least(&v, 2).map_err(bad)?;
    if bin16(&a[0]).map_err(bad)? != request {
        return Err(refusal(
            "E_CBOR_SHAPE",
            "timeout response request id mismatch",
        ));
    }
    if uint(&a[1]).map_err(bad)? != expires {
        return Err(refusal("E_CBOR_SHAPE", "timeout response expiry mismatch"));
    }
    Ok(Some(expires))
}

fn bad(e: DecodeError) -> ApiError {
    ApiError::local(0, "E_DECODE", e.0)
}

fn decode(raw: &[u8]) -> Result<Value, ApiError> {
    Value::decode(raw).map_err(|_| refusal("E_DECODE", "not CBOR"))
}

/// routes.ts `banRow`: `[user_id, reason, by_user, created, expires|null, username?, display?]`.
fn decode_bans(raw: &[u8]) -> Result<Vec<BanSummary>, DecodeError> {
    let rows = Rows::of(raw)?;
    if rows.iter().len() > BANS_MAX {
        return Err(DecodeError("too many bans"));
    }
    rows.iter()
        .map(|row| {
            let a = at_least(row, 5)?;
            let username = a.get(5).map(text).transpose()?.unwrap_or_default();
            let display = a.get(6).map(text).transpose()?.unwrap_or_default();
            Ok(BanSummary {
                user_id: UserId(bin16(&a[0])?),
                name: if display.is_empty() {
                    username
                } else {
                    display
                },
                reason: text(&a[1])?,
                by_user: UserId(bin16(&a[2])?),
                created: uint(&a[3])?,
                expires: match &a[4] {
                    Value::Null => None,
                    v => Some(uint(v)?),
                },
            })
        })
        .collect()
}

/// The members area's handle for moderation: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Moderation {
    inner: Arc<Inner>,
    /// See [`Moderation::telling`].
    accepted: Option<Arc<dyn Fn([u8; 16]) + Send + Sync>>,
}

impl Moderation {
    /// The handle of the client `inner` (for another area's own use; the `/kick` and `/ban` commands run through it).
    pub(crate) fn of(inner: &Arc<Inner>) -> Self {
        Self {
            inner: inner.clone(),
            accepted: None,
        }
    }
}

impl Client {
    /// The [`Moderation`] handle.
    pub fn moderation(&self) -> Moderation {
        Moderation::of(self.inner())
    }
}

impl Moderation {
    /// Runs `job` (built from this handle) on the client's runtime and answers its result, so a view on another
    /// executor can await it: `client.moderation().run(|m| async move { m.kick(c, u).await })`.
    pub fn run<T: Send + 'static, F, J: FnOnce(Moderation) -> F>(
        &self,
        job: J,
    ) -> impl std::future::Future<Output = Result<T, ApiError>> + use<T, F, J>
    where
        F: std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        crate::features::roles::on_runtime(&self.inner, job(self.clone()))
    }

    fn listed(&self, community: CommunityId) -> Result<(), ApiError> {
        if self
            .inner
            .snapshot()
            .communities
            .iter()
            .any(|c| c.id == community)
        {
            Ok(())
        } else {
            Err(refusal("E_BAD_INPUT", "unknown community"))
        }
    }

    /// A refusal of a member command: a 403 means the view's access and member list are stale; both are read again.
    async fn stale(&self, community: CommunityId, e: &ApiError) {
        // E_ code: E_FORBIDDEN (matched on the status, as controller.ts `guarded` does).
        if e.status == 403 {
            let _ = load_access(&self.inner, community).await;
            let _ = reload_members(&self.inner, community).await;
        }
    }

    /// After a kick, a ban or an unban: the member list and the caller's access, read again. A failed read does not
    /// undo the change.
    async fn after(&self, community: CommunityId) {
        let _ = reload_members(&self.inner, community).await;
        let _ = load_access(&self.inner, community).await;
    }

    /// controller.ts `kickMember`: `DELETE .../members/{user}`. A 404 surfaces (the view says the member is already
    /// gone); the member list is read again either way.
    pub async fn kick(&self, community: CommunityId, user: UserId) -> Result<(), ApiError> {
        self.listed(community)?;
        let (c, u) = (community.hex(), user.hex());
        if let Err(e) = call::<r::KickMember>(&self.inner, &[&c, &u], None, None).await {
            // E_ code: E_NOT_FOUND (the member already left or was removed).
            if e.status == 404 {
                let _ = reload_members(&self.inner, community).await;
            } else {
                self.stale(community, &e).await;
            }
            return Err(e);
        }
        self.after(community).await;
        Ok(())
    }

    /// controller.ts `banMember`: `PUT .../bans/{user}` with `[reason, expires|null]`; `seconds` is the length (`None`
    /// for ever), checked here as the worker checks it.
    pub async fn ban(
        &self,
        community: CommunityId,
        user: UserId,
        reason: &str,
        seconds: Option<u64>,
    ) -> Result<(), ApiError> {
        if seconds.is_some_and(|s| !(BAN_SECONDS_MIN..=BAN_SECONDS_MAX).contains(&s)) {
            return Err(refusal("E_BAD_INPUT", "seconds is out of range"));
        }
        if reason.len() > REASON_MAX_BYTES {
            return Err(refusal("E_BAD_INPUT", "reason is too long"));
        }
        self.listed(community)?;
        let expires = seconds.map(|s| self.ends_in(s));
        let body = Value::Array(vec![
            Value::Text(reason.to_owned()),
            expires.map_or(Value::Null, Value::Uint),
        ])
        .encode();
        let (c, u) = (community.hex(), user.hex());
        if let Err(e) = call::<r::PutBan>(&self.inner, &[&c, &u], Some(body), None).await {
            self.stale(community, &e).await;
            return Err(e);
        }
        self.after(community).await;
        if self.inner.snapshot().people.bans.contains_key(&community) {
            let _ = self.load_bans(community).await;
        }
        Ok(())
    }

    /// controller.ts `unbanMember`: a 404 is success (the request was retried after the first one went through).
    pub async fn unban(&self, community: CommunityId, user: UserId) -> Result<(), ApiError> {
        self.listed(community)?;
        let (c, u) = (community.hex(), user.hex());
        match call::<r::DeleteBan>(&self.inner, &[&c, &u], None, None).await {
            // E_ code: E_NOT_FOUND (no such ban: already lifted).
            Err(e) if e.status != 404 => {
                self.stale(community, &e).await;
                return Err(e);
            }
            _ => {}
        }
        self.after(community).await;
        let _ = self.load_bans(community).await;
        Ok(())
    }

    /// controller.ts `loadBans`: published into `PeopleState::bans`.
    pub async fn load_bans(&self, community: CommunityId) -> Result<Vec<BanSummary>, ApiError> {
        self.listed(community)?;
        let c = community.hex();
        let raw = match call::<r::ListBans>(&self.inner, &[&c], None, None).await {
            Ok(raw) => raw,
            Err(e) => {
                self.stale(community, &e).await;
                return Err(e);
            }
        };
        let rows = decode_bans(&raw).map_err(bad)?;
        let published = rows.clone();
        self.inner.publish(move |s| {
            if s.communities.iter().any(|c| c.id == community) {
                s.people.bans.insert(community, published);
            }
        });
        Ok(rows)
    }

    /// The member's timeout: its expiry in Unix seconds, or `None`.
    pub async fn timeout_of(
        &self,
        community: CommunityId,
        user: UserId,
    ) -> Result<Option<u64>, ApiError> {
        self.listed(community)?;
        let (c, u) = (community.hex(), user.hex());
        let raw = call::<r::GetMemberTimeout>(&self.inner, &[&c, &u], None, None).await?;
        let v = decode(&raw)?;
        let a = at_least(&v, 1).map_err(bad)?;
        let expires = match &a[0] {
            Value::Null => None,
            v => Some(uint(v).map_err(bad)?),
        };
        self.publish_timeout(community, user, expires).await;
        Ok(expires)
    }

    /// This account's own timeout in `community`, as [`Self::timeout_of`]; `None` too when nobody is signed in.
    pub(crate) async fn own_timeout(
        &self,
        community: CommunityId,
    ) -> Result<Option<u64>, ApiError> {
        match self.inner.snapshot().account.user_id {
            Some(me) => self.timeout_of(community, me).await,
            None => Ok(None),
        }
    }

    /// Puts the member's timeout in this device's copy (`people.timeouts`), answered once the snapshot carrying it is
    /// published: a delete right after [`Self::timeout_of`] or [`Self::timeout_for`] takes its path from the copy
    /// ([`crate::features::messages::delete_path`]), and with a plain publish it could still read the copy without the
    /// timeout and go as a fold the instance refuses. A stopped client has no copy left to show it in.
    async fn publish_timeout(&self, community: CommunityId, user: UserId, expires: Option<u64>) {
        let _ = self
            .inner
            .publish_settled(move |s| {
                let map = s.people.timeouts.entry(community).or_default();
                match expires {
                    Some(at) => {
                        map.insert(user, at);
                    }
                    None => {
                        map.remove(&user);
                    }
                }
            })
            .await;
    }

    /// The Unix time `seconds` from now by the instance's clock, which decides when a ban or a timeout ends. By this
    /// device's own, an hour fast, ten minutes would be seventy.
    pub fn ends_in(&self, seconds: u64) -> u64 {
        self.inner.api().server_now_s() + seconds
    }

    /// worker `setMemberTimeout` / `clearMemberTimeout`: `length` from now, or lifted with [`TimeoutLength::Clear`].
    /// The request id is stable across the retries of this one request.
    pub async fn timeout(
        &self,
        community: CommunityId,
        user: UserId,
        length: TimeoutLength,
    ) -> Result<(), ApiError> {
        self.timeout_for(
            community,
            user,
            request_id(),
            length.seconds().map(|s| self.ends_in(s)),
        )
        .await
    }

    /// [`Self::timeout`] with the caller's `request` id and absolute expiry (Unix seconds; `None` lifts it): `/timeout`
    /// passes a new id, and a remembered attempt sends its own again (builtin.ts:236-240).
    pub async fn timeout_for(
        &self,
        community: CommunityId,
        user: UserId,
        request: [u8; 16],
        expires: Option<u64>,
    ) -> Result<(), ApiError> {
        self.listed(community)?;
        match send_timeout(self.inner.api(), community, user, request, expires).await {
            Ok(expires) => {
                self.publish_timeout(community, user, expires).await;
                Ok(())
            }
            Err(e) => {
                self.stale(community, &e).await;
                Err(e)
            }
        }
    }

    /// worker `warnMember`: the reason is staged in the core first (bound to its request id), the warning is posted
    /// (the request carries no reason), and on the instance's receipt the case, which is the reason, goes to the Bot
    /// like a removal's evidence. [`Evidence::Pending`]: the case is still owed, and the resume after each ready sends
    /// it again.
    ///
    /// `request` is the caller's id for this warning: the same id again (a retry after a lost answer, in this session)
    /// is the same warning; while it is held, the same id with another reason or member is refused (E_CONFLICT). A
    /// warning the instance refuses is dropped, so the next try with its id is a new one.
    ///
    /// `logged` is what the person was told of the reason, as in [`Self::remove_shown`]. What they were told last holds.
    pub async fn warn(
        &self,
        community: CommunityId,
        user: UserId,
        request: [u8; 16],
        reason: &str,
        logged: bool,
    ) -> Result<WarnReceipt, ApiError> {
        if reason.trim().is_empty() || reason_problem(reason).is_some() {
            return Err(refusal("E_BAD_INPUT", "manual warning reason is invalid"));
        }
        self.listed(community)?;
        // Before it is staged: a resume that runs meanwhile takes it for this session's.
        self.inner.session_warnings().add(request);
        let staged = Zeroizing::new(reason.to_owned());
        on_core(&self.inner, move |c| {
            let words = logged.then_some(staged.as_str());
            let mut held = c.manual_warning_evidence().map_err(core_err)?;
            let same = held.iter().find(|r| r.request_id == request).map(|r| {
                let reason = !(r.logged && logged) || r.reason == *staged;
                r.community_id == community.0 && r.target_user_id == user.0 && reason
            });
            held.iter_mut().for_each(|r| r.reason.zeroize());
            match same {
                Some(true) => c
                    .say_manual_reason(ManualCase::Warning, &request, words)
                    .map_err(core_err),
                Some(false) => Err(refusal(
                    "E_CONFLICT",
                    "warning request id is already bound to another reason or member",
                )),
                None => {
                    let (now, evidence) = (now_s(), request_id());
                    c.prepare_manual_warning_evidence(
                        &request,
                        &evidence,
                        &community.0,
                        &user.0,
                        words,
                        now,
                        now,
                    )
                    .map_err(core_err)
                }
            }
        })
        .await?;
        let body = Value::Array(vec![Value::Bytes(request.to_vec())]).encode();
        let (c, u) = (community.hex(), user.hex());
        let raw =
            match call::<r::WarnMember>(&self.inner, &[&c, &u], Some(body), Some(request.to_vec()))
                .await
            {
                Ok(raw) => raw,
                Err(e) => {
                    // A 403 says that no earlier post landed either: the instance looks for this request's receipt
                    // before it checks the permission (internal/api/warnings.go; servers up to 0.5.5 did not). A 404
                    // may hide a receipt from someone who is no member any more, who cannot send the Bot a case. The
                    // core keeps a warning this device knows to be recorded in any event.
                    if retires(&e, OnRefusal::Retire) {
                        let _ = Case::Warning(request).refused(&self.inner).await;
                    }
                    self.stale(community, &e).await;
                    return Err(e);
                }
            };
        let v = decode(&raw)?;
        let a = at_least(&v, 4).map_err(bad)?;
        if bin16(&a[0]).map_err(bad)? != request {
            return Err(refusal(
                "E_CBOR_SHAPE",
                "warning response request id mismatch",
            ));
        }
        let action_id = bin16(&a[1]).map_err(bad)?;
        let revision = u53(&a[2]).map_err(bad)?;
        let accepted_at = u53(&a[3]).map_err(bad)?;
        let marked = on_core(&self.inner, move |c| {
            c.mark_manual_warning_accepted(&request, &action_id, revision, accepted_at)
                .map_err(core_err)
        })
        .await;
        let filed = match marked {
            Ok(()) => {
                let (case, words) = (Case::Warning(request), logged.then_some(reason));
                let filed = file_case(&self.inner, community, case, words, None, false).await;
                match filed.evidence {
                    // The Bot keys the case by the warning's id, so one that may have been stored is safe to send again,
                    // and is.
                    Evidence::Unknown => Evidence::Pending.into(),
                    _ => filed,
                }
            }
            Err(_) => Evidence::Unknown.into(),
        };
        Ok(WarnReceipt {
            request_id: request,
            action_id,
            revision,
            accepted_at,
            evidence: filed.evidence,
            refused: filed.refused,
        })
    }
}

/// `channel`'s community and its active text group, which a removal's proof names.
async fn text_group(
    inner: &Inner,
    snapshot: &AppState,
    channel: ChannelId,
) -> Result<(CommunityId, [u8; 16]), ApiError> {
    let Some(known) = snapshot.channel(channel).cloned() else {
        return Err(refusal(
            "E_BAD_INPUT",
            "moderation removal needs a community channel",
        ));
    };
    let community = known.community_id;
    let groups = on_core(inner, |c| {
        let raw = c.groups().map_err(core_err)?;
        GroupRow::decode_all(&raw).map_err(bad)
    })
    .await?;
    groups
        .iter()
        .filter(|g| g.kind == 0 && g.target_id == channel.0)
        .find(|g| known.text_group_id.is_none_or(|t| t.0 == g.group_id))
        .filter(|g| g.state == 2 && g.community_id == Some(community.0))
        .map(|g| (community, g.group_id))
        .ok_or_else(|| {
            refusal(
                "E_NOT_READY",
                "the active community text group is unavailable",
            )
        })
}

#[cfg(feature = "testing")]
impl Moderation {
    /// Feature `testing`: this client takes the instance's clock for `ahead` seconds ahead of its own from here on.
    pub fn pin_server_ahead_s(&self, ahead: i64) {
        self.inner.api().pin_server_ahead_s(ahead);
    }

    /// Feature `testing`: as [`Self::pin_server_ahead_s`], until the next HTTP answer says the instance's time: a
    /// device whose clock was set while it was connected.
    pub fn set_server_ahead_s(&self, ahead: i64) {
        self.inner.api().set_server_ahead_s(ahead);
    }

    /// Feature `testing`: leaves both outboxes full of actions that were sent and never answered: 32 warnings of
    /// `user`, then 32 removals of messages nobody wrote in `channel`.
    pub async fn leave_unanswered(&self, channel: ChannelId, user: UserId) -> Result<(), ApiError> {
        let snapshot = self.inner.snapshot();
        let (community, group) = text_group(&self.inner, &snapshot, channel).await?;
        let now = self.inner.api().server_now_s();
        on_core(&self.inner, move |c| {
            for _ in 0..32 {
                c.prepare_manual_warning_evidence(
                    &request_id(),
                    &request_id(),
                    &community.0,
                    &user.0,
                    Some("test"),
                    now,
                    now,
                )
                .map_err(core_err)?;
            }
            for _ in 0..32 {
                let proof = request_id();
                c.prepare_manual_removal_evidence(
                    &proof,
                    &request_id(),
                    &community.0,
                    &group,
                    &channel.0,
                    &request_id(),
                    1,
                    Some("test"),
                    now,
                    now + PROOF_LIFETIME_S,
                    now,
                )
                .map_err(core_err)?;
                c.mark_manual_removal_submitted(&proof).map_err(core_err)?;
            }
            Ok(())
        })
        .await
    }
}

/// The warnings this session asked for, by request id. The core keeps a warning whose post had no answer; only the
/// session that asked may send it again, so the resume drops any other ([`resume_warning_evidence`]).
#[derive(Clone, Default)]
pub(crate) struct SessionWarnings(Arc<Mutex<HashSet<[u8; 16]>>>);

impl SessionWarnings {
    fn add(&self, request: [u8; 16]) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(request);
    }

    fn ids(&self) -> Vec<[u8; 16]> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        held.iter().copied().collect()
    }
}

// ---- moderated message removal (worker/controller.ts `moderateRemoveMessage`) ----

/// The removal reason's budget in UTF-8 bytes (controller.ts `moderateRemoveMessage`, the dialog's Remove gate).
pub const REMOVAL_REASON_MAX_BYTES: usize = 1024;
/// How long a proof lives ([`dilla_core::client::REMOVAL_PROOF_LIFETIME_SECS`]).
const PROOF_LIFETIME_S: u64 = dilla_core::client::REMOVAL_PROOF_LIFETIME_SECS;
/// How long after an action the Bot takes its evidence (internal/bot/moderation/evidence_access.go
/// `withinEvidenceRetention`; the core keeps a warning's case as long).
const EVIDENCE_LIFETIME_S: u64 = 90 * 24 * 60 * 60;
/// How long the answer to an action waits for the Bot's catalog to be read, before the reason follows by itself.
const CATALOG_PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);
/// The v1 operation of moderation evidence (sealed as 161).
const EVIDENCE_OPERATION: u64 = 61;

/// MessageItem.tsx: "remove for everyone" is offered on another person's stored message to a reader whose bits over
/// that message ([`bits_over_message`]: the channel's resolved bits, with `manage_messages` only where the reader also
/// ranks above the author) are known and hold `manage_messages`. Unknown bits offer nothing.
pub fn may_remove_for_everyone(mine: bool, stored: bool, bits: Option<u64>) -> bool {
    !mine && stored && bits.is_some_and(|b| b & u64::from(perm::MANAGE_MESSAGES) != 0)
}

/// Whether the viewer ranks above the author of a message in `community`, as the instance decides it for a removal
/// (internal/api/moderation_removal.go `authorizeMessageRemoval`): the owner is above everyone and nobody is above the
/// owner; anyone else, an administrator included, needs a highest role strictly above the author's, so someone who
/// holds no role is above nobody. An author the member list does not hold is not a member (they left or were removed)
/// and ranks 0, as on the instance: the list is every page of one read, never a part of it. `false` while something
/// that decides is not read: the community, the author, and for anyone but the owner the access, the roles or the
/// member list. An author's role with no row here ranks just under the owner ([`rank::top_of`]).
pub fn outranks_author(state: &AppState, community: CommunityId, author: Option<UserId>) -> bool {
    let (Some(me), Some(author)) = (state.account.user_id, author) else {
        return false;
    };
    let Some(owner) = state
        .communities
        .iter()
        .find(|c| c.id == community)
        .map(|c| c.owner)
    else {
        return false;
    };
    if me == owner {
        return author != me;
    }
    let (Some(access), Some(roles), Some(members)) = (
        state.roles.access.get(&community).filter(|a| a.loaded),
        state.roles.roles.get(&community),
        state.members.get(&community),
    ) else {
        return false;
    };
    let theirs = members
        .iter()
        .find(|m| m.user_id == author)
        .map_or(0, |m| rank::top_of(&m.role_ids, roles));
    rank::can_moderate(me.0, author.0, owner.0, access.top, theirs)
}

/// The viewer's resolved bits in `channel` ([`viewer_channel_bits`]) as they apply to a message `author` sent: the
/// channel's bits, without `manage_messages` unless the viewer also ranks above the author ([`outranks_author`]). The
/// instance refuses a removal by someone who holds the permission in the channel and does not rank above the author, so
/// the app does not offer one ([`may_remove_for_everyone`]). No other bit depends on the author. `None` while the
/// channel's bits are not read.
pub fn bits_over_message(
    state: &AppState,
    channel: ChannelId,
    author: Option<UserId>,
) -> Option<u64> {
    let bits = viewer_channel_bits(state, channel)?;
    let community = state.channel(channel)?.community_id;
    Some(if outranks_author(state, community, author) {
        bits
    } else {
        bits & !u64::from(perm::MANAGE_MESSAGES)
    })
}

/// Conversation.tsx: the dialog's Remove acts only on a reason that is not blank and fits 1024 bytes.
pub fn removal_reason_ok(reason: &str) -> bool {
    !reason.trim().is_empty() && reason.len() <= REMOVAL_REASON_MAX_BYTES
}

/// What the instance made of a removal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Removal {
    Accepted,
    /// The request may have landed (a timeout, a 5xx, a dropped link): the same proof is checked or sent again, never a
    /// new removal.
    Unknown,
    /// The instance refused it for good (a 4xx it gives only when the removal did not land): nothing was removed.
    Rejected(Refusal),
}

/// Why a removal was refused, as far as a person can act on it. It carries none of the server's text and no
/// id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// 403: the right in the channel or the rank above the author is missing.
    NotAllowed,
    /// 404: the message is already removed, or the channel is closed or hidden from this person.
    Gone,
    /// This device's own refusal: the message reads differently by now than the person was shown.
    Changed,
    /// This device's own refusal (the core's `E_REMOVAL_CLOCK`): its clock was ahead when it signed in, and until the
    /// instance's clock is past that time no member could verify its removal, and one on an older client would lose the
    /// channel over it.
    Clock,
    /// 403 `E_NOT_UPLOADER`, for one file: the message's author did not upload it, so it stays.
    NotTheAuthors,
    /// This device's own refusal, for one file: another message shows it, and the instance has one copy for both.
    ShownElsewhere,
    /// Every other definite refusal (an expired proof, a conflict).
    Other,
}

impl Refusal {
    fn of(e: &ApiError) -> Self {
        match e.status {
            403 if e.code == "E_NOT_UPLOADER" => Self::NotTheAuthors,
            403 => Self::NotAllowed,
            404 => Self::Gone,
            _ => Self::Other,
        }
    }

    /// The `strings.rs` key of the line that says it: in the removal's dialog, and in a command's answer.
    pub fn key(self) -> &'static str {
        match self {
            Self::NotAllowed => "shell.moderation.refusedNotAllowed",
            Self::Gone => "shell.moderation.refusedGone",
            Self::Changed => "shell.moderation.changed",
            Self::Clock => "shell.moderation.refusedClock",
            Self::NotTheAuthors => "shell.moderation.refusedNotTheAuthors",
            Self::ShownElsewhere => "shell.moderation.refusedShownElsewhere",
            Self::Other => "shell.moderation.refusedOther",
        }
    }
}

/// The answer of [`Moderation::remove_message`] and [`Moderation::resolve_removal`] (the worker's result object).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemovalOutcome {
    pub removal: Removal,
    pub proof_request_id: [u8; 16],
    pub evidence_request_id: Option<[u8; 16]>,
    pub evidence: Evidence,
}

impl RemovalOutcome {
    fn new(
        removal: Removal,
        proof: [u8; 16],
        evidence_request_id: Option<[u8; 16]>,
        evidence: Evidence,
    ) -> Self {
        Self {
            removal,
            proof_request_id: proof,
            evidence_request_id,
            evidence,
        }
    }
}

/// How the last removals this session settled ended, by proof id. The core lets a settled row go, and the resume after
/// a ready often settles an unconfirmed removal before the person presses "Check again": the dialog's proof
/// is answered from here then. In memory only, dropped with the client (a sign-out); the dialog does not outlive it
/// either. Ids and verdicts, never a reason.
#[derive(Default)]
pub(crate) struct SettledRemovals(Mutex<VecDeque<(RemovalOutcome, Option<LogPlace>)>>);

/// A message's place: its group, its id and its sequence.
type LogPlace = ([u8; 16], [u8; 16], u64);

impl SettledRemovals {
    /// Twice the unsettled removals the core holds (32): one resume that settles them all pushes none of its own out.
    const MAX: usize = 64;

    /// Keeps `outcome`, over an earlier one of the same proof, except that a refusal never replaces an accepted one (a
    /// removal that landed is final); the oldest goes at [`Self::MAX`]. `gone` is the message a
    /// removal that landed took away; a verdict noted without it keeps the one its proof had (the resume and the dialog
    /// may both upload the evidence, and the second finds the core's row settled).
    fn note(&self, outcome: RemovalOutcome, gone: Option<LogPlace>) {
        let mut held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let proof = outcome.proof_request_id;
        let earlier = held.iter().position(|(o, _)| o.proof_request_id == proof);
        let earlier = earlier.and_then(|at| held.remove(at));
        let (outcome, gone) = match earlier {
            Some((landed, place))
                if landed.removal == Removal::Accepted
                    && matches!(outcome.removal, Removal::Rejected(_)) =>
            {
                (landed, place)
            }
            earlier => (
                outcome,
                gone.or_else(|| earlier.and_then(|(_, place)| place)),
            ),
        };
        if held.len() == Self::MAX {
            held.pop_front();
        }
        held.push_back((outcome, gone));
    }

    fn of(&self, proof: [u8; 16]) -> Option<RemovalOutcome> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = held.iter().find(|(o, _)| o.proof_request_id == proof);
        found.map(|(o, _)| *o)
    }

    /// The removal of this person's that took the message at `place` away.
    fn that_removed(&self, place: LogPlace) -> Option<RemovalOutcome> {
        let held = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let found = held.iter().find(|(_, gone)| *gone == Some(place));
        found.map(|(o, _)| *o)
    }
}

/// The verdict on a removal the instance (or its expiry, unsent) refused.
fn refused(proof: [u8; 16], why: Refusal) -> RemovalOutcome {
    RemovalOutcome::new(Removal::Rejected(why), proof, None, Evidence::Rejected)
}

fn core_err(e: CoreError) -> ApiError {
    ApiError::local(0, e.code, &e.detail)
}

/// Runs `f` on the core; a stopped or poisoned core is E_CORE_STATE.
async fn on_core<T: Send + 'static>(
    inner: &Inner,
    f: impl FnOnce(&mut ClientCore) -> Result<T, ApiError> + Send + 'static,
) -> Result<T, ApiError> {
    try_core(inner.engine().core(), f)
        .await
        .map_err(|_| refusal("E_CORE_STATE", "the client core stopped"))?
}

fn wipe(row: &mut ManualRemovalEvidence) {
    row.reason.zeroize();
    row.signed_body.zeroize();
}

/// The core's unresolved removal that `pick` chooses; the plaintext of every other row read is wiped.
async fn removal_row(
    inner: &Inner,
    pick: impl Fn(&ManualRemovalEvidence) -> bool + Send + 'static,
) -> Result<Option<ManualRemovalEvidence>, ApiError> {
    on_core(inner, move |c| {
        let rows = c.manual_removal_evidence().map_err(core_err)?;
        let mut found = None;
        for mut row in rows {
            if found.is_none() && pick(&row) {
                found = Some(row);
            } else {
                wipe(&mut row);
            }
        }
        Ok(found)
    })
    .await
}

/// Drops the accepted removals so old that the Bot no longer takes their evidence, with the reason, as
/// `retire_stale_manual_warnings` does for warnings. A row does not keep when it was accepted: at most 30 seconds after
/// it was made.
async fn retire_stale_removals(inner: &Inner) {
    let now = inner.api().server_now_s();
    let _ = on_core(inner, move |c| {
        for mut row in c.manual_removal_evidence().map_err(core_err)? {
            wipe(&mut row);
            if row.state == 2 && row.created_at.saturating_add(EVIDENCE_LIFETIME_S) < now {
                // Settled, and a settled row this old is deleted at once.
                c.complete_manual_removal_evidence(&row.proof_request_id, now)
                    .map_err(core_err)?;
            }
        }
        Ok(())
    })
    .await;
}

/// The core's unresolved removals as `(proof, group, community, state)`, with no plaintext kept.
async fn removal_ids(inner: &Inner) -> Result<Vec<([u8; 16], [u8; 16], [u8; 16], u8)>, ApiError> {
    on_core(inner, |c| {
        let rows = c.manual_removal_evidence().map_err(core_err)?;
        Ok(rows
            .into_iter()
            .map(|mut r| {
                wipe(&mut r);
                (r.proof_request_id, r.group_id, r.community_id, r.state)
            })
            .collect())
    })
    .await
}

/// controller.ts `definiteManualRemovalRefusal`: a 4xx other than 408 is the instance's verdict; a 408, a 5xx and every
/// transport failure may have raced its write, so they stay unknown.
fn definite_refusal(e: &ApiError) -> bool {
    (400..500).contains(&e.status) && e.status != 408
}

/// What the Bot is owed about an action the instance accepted, named by the action's request id: a removal's proof, or
/// a warning. All are uploaded, settled and given up the same way ([`file_case`]), each from an outbox of the core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    Removal([u8; 16]),
    File([u8; 16]),
    Warning([u8; 16]),
}

impl Case {
    fn action(self) -> [u8; 16] {
        let (Self::Removal(id) | Self::File(id) | Self::Warning(id)) = self;
        id
    }

    fn kind(self) -> ManualCase {
        match self {
            Self::Removal(_) => ManualCase::Removal,
            Self::File(_) => ManualCase::File,
            Self::Warning(_) => ManualCase::Warning,
        }
    }

    /// The upload's own request id, stable while its reservation is fresh.
    async fn reserve(self, inner: &Inner) -> Result<[u8; 16], ApiError> {
        let (fresh, now) = (request_id(), now_s());
        on_core(inner, move |c| {
            c.reserve_manual_evidence(self.kind(), &self.action(), &fresh, now)
                .map(|(request, _expires)| request)
                .map_err(core_err)
        })
        .await
    }

    /// The instance refused the action, or never got it. A row it accepted before stays: its evidence is still owed.
    async fn refused(self, inner: &Inner) -> Result<(), ApiError> {
        on_core(inner, move |c| {
            match self {
                Self::Removal(id) => c.reject_manual_removal(&id, now_s()),
                Self::File(id) => c.drop_file_removal(&id),
                Self::Warning(id) => c.reject_manual_warning(&id),
            }
            .map_err(core_err)
        })
        .await
    }

    /// Nothing is owed to the Bot any more: it has the reason (`evidence` is accepted), or it never gets it, and then the
    /// reason leaves this device. A removal's verdict is kept for the dialog that asks after it.
    async fn close(self, inner: &Inner, request: Option<[u8; 16]>, evidence: Evidence) {
        let stored = evidence == Evidence::Accepted;
        let verdict = |proof| RemovalOutcome::new(Removal::Accepted, proof, request, evidence);
        match self {
            Self::Removal(proof) => {
                let row = removal_row(inner, move |r| r.proof_request_id == proof).await;
                let gone = row.ok().flatten().map(|mut r| {
                    wipe(&mut r);
                    (r.group_id, r.message_id, r.target_sequence)
                });
                inner.settled_removals().note(verdict(proof), gone);
                let _ = on_core(inner, move |c| {
                    if !stored {
                        c.say_manual_reason(ManualCase::Removal, &proof, None)
                            .map_err(core_err)?;
                    }
                    c.complete_manual_removal_evidence(&proof, now_s())
                        .map_err(core_err)
                })
                .await;
                tell_reason(inner, proof, evidence);
            }
            Self::File(proof) => {
                inner.settled_removals().note(verdict(proof), None);
                let _ = on_core(inner, move |c| {
                    c.drop_file_removal(&proof).map_err(core_err)
                })
                .await;
                tell_reason(inner, proof, evidence);
            }
            Self::Warning(id) => {
                let _ = on_core(inner, move |c| {
                    if stored {
                        c.complete_manual_warning_evidence(&id, now_s())
                    } else {
                        c.retire_manual_warning(&id)
                    }
                    .map_err(core_err)
                })
                .await;
            }
        }
    }
}

/// Says what became of the reason of the removal with `proof`, for a dialog that was answered before it.
fn tell_reason(inner: &Inner, proof: [u8; 16], evidence: Evidence) {
    inner.publish(move |s| {
        let told = &mut s.messages.reasons;
        told.retain(|r| r.proof != proof);
        if told.len() == SettledRemovals::MAX {
            told.remove(0);
        }
        told.push(ReasonEnd { proof, evidence });
    });
}

/// What became of one upload, and the Bot's code when it refused it.
#[derive(Clone, Copy)]
struct Filed {
    evidence: Evidence,
    /// The upload's request, when there was one.
    request: Option<[u8; 16]>,
    refused: Option<&'static str>,
}

impl From<Evidence> for Filed {
    fn from(evidence: Evidence) -> Self {
        Self {
            evidence,
            request: None,
            refused: None,
        }
    }
}

/// controller.ts `sealedEvidence`: the evidence as the sealed app operation 161 (v1 61, revision 0) to the community's
/// Bot. Its excerpt is always empty (protocol/10, operation 61): the Bot is told why, never what the message said.
/// Accepted only on the Bot's own success; a refusal of the Bot's (1 invalid, 2 forbidden) is rejected; a Bot that did
/// not take it (offline, no catalog yet) leaves it pending; no answer leaves it unknown. The operations handle is made
/// for this one request and dropped, so it keeps no copy of the plaintext for a resend.
async fn sealed_evidence(
    inner: &Arc<Inner>,
    community: CommunityId,
    request_id: [u8; 16],
    action: [u8; 16],
    reason: &str,
) -> Filed {
    let ops = BotOperations::new(community, default_transport(inner));
    let answer = ops
        .request(BotRequest {
            operation: EVIDENCE_OPERATION,
            channel: None,
            args: vec![
                BotArg::Text(hex(&action)),
                BotArg::Text(reason.to_owned()),
                BotArg::Text(String::new()),
            ],
            revision: Some(0),
            request_id: Some(request_id),
        })
        .await;
    drop(ops);
    let refused = |code| Filed {
        evidence: Evidence::Rejected,
        request: None,
        refused: Some(code),
    };
    match answer {
        Ok(r) if r.status == 0 => Evidence::Accepted.into(),
        Ok(r) if r.status == 1 => refused("E_INVALID"),
        Ok(r) if r.status == 2 => refused("E_FORBIDDEN"),
        Ok(_) | Err(OpError::Refused { .. }) => Evidence::Pending.into(),
        // An answer that cannot be read is deliberately unknown (Task 30, R30): the web says `unknown` for a decode
        // throw but `pending` for a malformed shape (manual-removal.ts:49, controller.ts:5501); here both may have been
        // stored, and unknown is the conservative reading.
        Err(_) => Evidence::Unknown.into(),
    }
}

/// Reads `community`'s catalog, the first time a resume (`read` is its own) meets the community. At a start the Bot's
/// verified key is not read yet (the catalog sync runs beside the resume): read here, the owed evidence can be sealed
/// now instead of waiting for another ready. Answers whether that read worked.
async fn catalog_once(
    inner: &Arc<Inner>,
    read: &mut HashMap<CommunityId, bool>,
    community: CommunityId,
) -> bool {
    if let Some(worked) = read.get(&community) {
        return *worked;
    }
    let bot = crate::features::bot::Bot::of(inner);
    let worked = bot.sync_catalog(community).await.is_ok();
    read.insert(community, worked);
    worked
}

/// Whether the held catalog of `community` has a Bot that takes cases; `false` while none is read.
fn takes_cases(inner: &Arc<Inner>, community: CommunityId) -> bool {
    let sealed = crate::features::bot::sealed_for(inner);
    sealed.view(community).is_some_and(|b| b.takes_cases())
}

/// Reads the catalog of `community` for `case`, and answers whether that worked. A read that takes longer goes on without
/// the caller, and files the case when it ends.
async fn catalog_soon(inner: &Arc<Inner>, community: CommunityId, case: Case) -> bool {
    let sealed = crate::features::bot::sealed_for(inner);
    let mut read = inner.spawn(async move { Ok(sealed.refresh(community).await.is_ok()) });
    if let Ok(done) = tokio::time::timeout(CATALOG_PATIENCE, &mut read).await {
        return matches!(done, Ok(Ok(true)));
    }
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        if matches!(read.await, Ok(Ok(true)))
            && let Some(inner) = weak.upgrade()
        {
            file_owed(inner, community, case).await;
        }
        Ok(())
    }));
    false
}

/// Files the case of `case` with what the core holds, once the catalog was read. Boxed: [`file_case`] is what starts it.
fn file_owed(
    inner: Arc<Inner>,
    community: CommunityId,
    case: Case,
) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(async move {
        if let Some(words) = owed_words(&inner, case).await {
            let words = words.as_ref().map(|r| r.as_str());
            file_again(&inner, community, case, words).await;
        }
    })
}

/// [`file_case`] without anybody who waits for it. When the answer was lost the Bot may have the case, and whoever was told
/// that it did not arrive hears that.
async fn file_again(inner: &Arc<Inner>, community: CommunityId, case: Case, words: Words<'_>) {
    let filed = file_case(inner, community, case, words, None, true).await;
    let sent = filed.request.is_some() && filed.evidence == Evidence::Unknown;
    if let (true, Case::Removal(proof) | Case::File(proof)) = (sent, case) {
        tell_reason(inner, proof, Evidence::Unknown);
    }
}

/// What the core holds for the log of an accepted action; the outer `None` when nothing is owed any more.
async fn owed_words(inner: &Inner, case: Case) -> Option<OwnedWords> {
    let of =
        |logged: bool, reason: &mut String| logged.then(|| Zeroizing::new(std::mem::take(reason)));
    let held = on_core(inner, move |c| {
        Ok(match case {
            Case::Removal(id) => {
                let mut rows = c.manual_removal_evidence().map_err(core_err)?;
                let row = rows.iter_mut().find(|r| r.proof_request_id == id);
                let row = row.filter(|r| r.state == 2);
                let words = row.map(|r| of(r.logged, &mut r.reason));
                rows.iter_mut().for_each(wipe);
                words
            }
            Case::File(id) => {
                files::held(c, |r| r.proof_request_id == id && r.accepted)?.map(|a| a.reason)
            }
            Case::Warning(id) => {
                let mut rows = c.manual_warning_evidence().map_err(core_err)?;
                let row = rows.iter_mut().find(|r| r.request_id == id);
                let row = row.filter(|r| r.state == 1);
                let words = row.map(|r| of(r.logged, &mut r.reason));
                rows.iter_mut().for_each(|r| r.reason.zeroize());
                words
            }
        })
    });
    held.await.ok().flatten()
}

type OwnedWords = Option<Zeroizing<String>>;

/// What goes to the moderation log with a case: the reason. `None` when the person was told that no log
/// keeps the reason: that holds, whatever Bot there is by now.
type Words<'a> = Option<&'a str>;

/// Files the case of an accepted action, the one way there is to the moderation log: uploads it (as `request`, else as the
/// one reserved), or gives it up when the Bot will never take it (`E_INVALID`), when there is no Bot for it, and when there
/// are no `words`. Only a catalog read for this says that there is no Bot (`read`: the caller read it just now), as the one
/// held may miss a Bot installed since. Anything else leaves it owed: the Bot's `E_FORBIDDEN` too, which it answers to a
/// moderator who is timed out, and that passes.
///
/// Whoever waits for this waits to hear that the action itself is done, so a slow catalog leaves the reason owed after
/// [`CATALOG_PATIENCE`], and it follows by itself ([`tell_reason`]).
async fn file_case(
    inner: &Arc<Inner>,
    community: CommunityId,
    case: Case,
    words: Words<'_>,
    request: Option<[u8; 16]>,
    read: bool,
) -> Filed {
    let filed = match words {
        None => Evidence::NoBot.into(),
        Some(_)
            if !(read
                || takes_cases(inner, community)
                || catalog_soon(inner, community, case).await) =>
        {
            Evidence::Pending.into()
        }
        Some(_) if !takes_cases(inner, community) => Evidence::NoBot.into(),
        Some(reason) => {
            let request = match request {
                None => case.reserve(inner).await.ok(),
                given => given,
            };
            match request {
                None => Evidence::Unknown.into(),
                Some(request) => Filed {
                    request: Some(request),
                    ..sealed_evidence(inner, community, request, case.action(), reason).await
                },
            }
        }
    };
    match (filed.evidence, filed.refused) {
        (Evidence::Accepted | Evidence::NoBot, _) | (_, Some("E_INVALID")) => {
            case.close(inner, filed.request, filed.evidence).await;
            filed
        }
        (Evidence::Rejected, _) => Filed {
            evidence: Evidence::Pending,
            refused: None,
            ..filed
        },
        _ => filed,
    }
}

/// [`file_case`] for a resume, which read the catalog of each community once: without a fresh one, "no Bot" may be an old
/// answer that misses one installed since, and the next ready tries again. The read also fails when only the Bot's channels
/// or its pin did, which says nothing of the catalog.
async fn resume_case(
    inner: &Arc<Inner>,
    catalogs: &mut HashMap<CommunityId, bool>,
    community: CommunityId,
    case: Case,
    words: Words<'_>,
) {
    if words.is_none()
        || catalog_once(inner, catalogs, community).await
        || takes_cases(inner, community)
    {
        file_again(inner, community, case, words).await;
    }
}

/// Whether the instance answers `e` before it looks for a proof's receipt, whatever the proof: a refused session, an
/// owed second factor, an old version, a rate limit. The socket layer writes a lost request again by itself and does
/// not say so, so even on a first post such an answer may belong to a second write, and says nothing of the first.
fn before_the_receipt(e: &ApiError) -> bool {
    [401, 426, 429].contains(&e.status) || e.is(403, "E_FACTOR_REQUIRED")
}

/// What a definite refusal of a proof's post does to the core's row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OnRefusal {
    /// The page's retry of a proof that was never submitted: the refusal is the instance's verdict, and the row is
    /// retired, unless the answer can come before the receipt ([`before_the_receipt`]). A post that was never written
    /// leaves the row as it is.
    Retire,
    /// The page's retry of a proof that was submitted before, or the resume's once it expired ([`on_resume`]). Its
    /// first post may have landed: only a refusal the instance gives after it looked for that post's receipt and found
    /// none retires the row ([`refused_without_receipt`]).
    Reposted,
    /// The removal's own first post: as [`OnRefusal::Retire`], and a post that was never written retires the row too.
    RetireUnsent,
    /// The resume's post of a fresh proof (controller.ts `resumeManualRemovalEvidence`, `catch { continue; }`): the row
    /// stays as it is, an explicit unknown, retried at the next ready (review A I1).
    Keep,
}

/// What a refusal of the page's retry does to a row in `state` (1: submitted before, so that post may have landed).
fn on_retry(state: u8) -> OnRefusal {
    if state == 0 {
        OnRefusal::Retire
    } else {
        OnRefusal::Reposted
    }
}

/// What a refusal of the resume's post does to its row. While the proof is fresh the row stays, whatever the refusal.
/// Once the proof is `stale` a refusal given after the receipt was looked for settles it: the instance takes no expired
/// proof (one it still takes, because the clocks differ by a second or two, is accepted and not refused). Without that
/// a removal that did not land would be held for good, and 32 of them fill the core's outbox.
fn on_resume(stale: bool) -> OnRefusal {
    if stale {
        OnRefusal::Reposted
    } else {
        OnRefusal::Keep
    }
}

/// Retires a removal whose proof expired before it was ever posted: it is known not to have landed.
async fn retire_unsent(inner: &Inner, proof: [u8; 16], now: u64) {
    inner
        .settled_removals()
        .note(refused(proof, Refusal::Other), None);
    let _ = on_core(inner, move |c| {
        c.reject_unsubmitted_manual_removal(&proof, now)
            .map_err(core_err)
    })
    .await;
}

/// Whether `e` says that the instance holds no receipt for the proof, so that no earlier post of it landed
/// (internal/api/moderation_removal.go `accept`): the expired proof, the permission, the rank and another's file are answered after the
/// receipt was looked for. (Two 403s come before it, a proof of another session or group and a session of another
/// scope; neither can meet the app's own stored proof on its own enrolled session.) Every other refusal can come before
/// that: a 404 for an actor who lost the view of the channel or for a closed group, a rate limit, a session or an
/// account that is refused on every route.
fn refused_without_receipt(e: &ApiError) -> bool {
    e.is(400, "E_REMOVAL_PROOF_EXPIRED") || e.is(403, "E_FORBIDDEN") || e.is(403, "E_NOT_UPLOADER")
}

/// Whether the refusal `e` of a proof's post retires its row.
fn retires(e: &ApiError, on: OnRefusal) -> bool {
    match on {
        OnRefusal::Retire | OnRefusal::RetireUnsent => {
            definite_refusal(e) && !before_the_receipt(e)
        }
        OnRefusal::Reposted => refused_without_receipt(e),
        OnRefusal::Keep => false,
    }
}

/// Why a proof's post did not end accepted: the outcome to answer, and, when the post never reached the instance, why.
struct PostFailure {
    removal: Removal,
    /// The post was never written (a socket request fails `E_NETWORK` only then; a written one that lost its answer is
    /// `E_OUTCOME_UNKNOWN`): a dialog's request that waited out its deadline (`crate::waited`) is one.
    unsent: Option<ApiError>,
}

impl From<Removal> for PostFailure {
    fn from(removal: Removal) -> Self {
        Self {
            removal,
            unsent: None,
        }
    }
}

/// POSTs a signed proof the core holds: marked submitted first (a restart then knows it may have landed), accepted on
/// the instance's answer, retired on its refusal when `on` says so. `Err` carries the outcome to answer.
async fn post_proof(
    inner: &Arc<Inner>,
    group: [u8; 16],
    proof: [u8; 16],
    signed: Zeroizing<Vec<u8>>,
    on: OnRefusal,
) -> Result<(), PostFailure> {
    on_core(inner, move |c| {
        c.mark_manual_removal_submitted(&proof).map_err(core_err)
    })
    .await
    .map_err(|_| PostFailure::from(Removal::Unknown))?;
    let posted = inner
        .api()
        .socket_mutation::<r::PostModerationRemoval>(&[&hex(&group)], Some(signed.to_vec()))
        .await;
    match posted {
        Ok(_) => {
            on_core(inner, move |c| {
                c.mark_manual_removal_accepted(&proof).map_err(core_err)
            })
            .await
            .map_err(|_| PostFailure::from(Removal::Unknown))?;
            // The tombstone: the group's feed is read now (the worker's `refreshTimeline`), not at the next ready.
            inner.engine().request_removal_read(group);
            files::message_removed(inner, proof).await;
            Ok(())
        }
        Err(e) if retires(&e, on) => {
            let why = Refusal::of(&e);
            inner.settled_removals().note(refused(proof, why), None);
            let _ = Case::Removal(proof).refused(inner).await;
            if on == OnRefusal::RetireUnsent && e.is(400, "E_REMOVAL_PROOF_EXPIRED") {
                // A proof signed just now: this device's clock was set since the instance last told it the time. "Try
                // again" signs by the right one.
                inner.api().read_server_clock().await;
            }
            Err(Removal::Rejected(why).into())
        }
        Err(e) if on == OnRefusal::RetireUnsent && e.status == 0 && e.code == "E_NETWORK" => {
            // Never written (a socket request fails `E_NETWORK` only then). The row is retired HERE, before the failure
            // leaves, so no resume can post a row the person is about to be told was not sent. A row that cannot be
            // retired stays as it is: the removal is unknown, with its check-or-retry.
            let retired = Case::Removal(proof).refused(inner).await;
            Err(match retired {
                Ok(_) => PostFailure {
                    removal: Removal::Unknown,
                    unsent: Some(e),
                },
                Err(_) => Removal::Unknown.into(),
            })
        }
        Err(_) => Err(Removal::Unknown.into()),
    }
}

/// The text of the message `msg`, stored at `seq` of the group. `None` when another message is there, or none that can be
/// read. A place alone does not say which message is meant: each channel has its own message at it.
fn text_of(
    c: &ClientCore,
    group: &[u8; 16],
    msg: MessageId,
    seq: u64,
) -> Result<Option<Zeroizing<String>>, ApiError> {
    let raw = Zeroizing::new(c.message_at(group, seq).map_err(core_err)?);
    let mut text = None;
    for r in decode_timeline(&raw).map_err(bad)? {
        let body = Zeroizing::new(r.body);
        if (r.seq, r.msg_id, r.status) == (seq, Some(msg.0), 0) {
            text = Some(body);
        }
    }
    Ok(text)
}

/// A removal this device refuses itself, before a proof is signed: there is no request to name, so its id is zero.
fn refused_here(why: Refusal) -> RemovalOutcome {
    refused([0; 16], why)
}

impl Moderation {
    /// This handle, which calls `accepted` with the proof's id as soon as the instance took a removal. The answer of the
    /// removal itself comes only after its reason was dealt with, which can take a while.
    pub fn telling(self, accepted: impl Fn([u8; 16]) + Send + Sync + 'static) -> Self {
        Self {
            accepted: Some(Arc::new(accepted)),
            ..self
        }
    }

    fn tell_accepted(&self, proof: [u8; 16]) {
        if let Some(accepted) = &self.accepted {
            accepted(proof);
        }
    }

    /// controller.ts `moderateRemoveMessage`: removes another person's message `msg` (stored at `seq`) of the community
    /// channel `channel` for everyone, with `reason` for the moderation log. The message's words never go there.
    ///
    /// Checked first, as the worker checks: the bounds of the reason, the channel's active community text
    /// group, the stored row (still readable, still `msg`), and the reader's `manage_messages` in this channel through
    /// the one resolver (rights not read yet are E_NOT_READY). A message that is gone and a missing right are answered
    /// as the instance's refusal is, with nothing sent. Before those: a removal of this message already waiting in the
    /// core is resolved instead of signing another, unless its proof expired unsent, and one of this person's that
    /// landed this session is the answer. Then the core signs the proof and keeps it with the
    /// evidence before anything is sent; the proof is posted; and on its acceptance the evidence goes to the Bot. The
    /// instance checks the proof and the right again.
    pub async fn remove_message(
        &self,
        channel: ChannelId,
        msg: MessageId,
        seq: u64,
        reason: &str,
    ) -> Result<RemovalOutcome, ApiError> {
        self.remove(channel, msg, seq, None, reason, true).await
    }

    /// [`Self::remove_message`] for a person who was shown the message with the text `shown` (`TimelineItem::body`): one
    /// that reads differently by now is not removed ([`Refusal::Changed`]). An edit that this device hears of later than this
    /// look does not stop it, nor does one stop a removal that waited already and is sent again: a proof names the message,
    /// not its text. `logged` is what the person was told of the reason: when it is `false` they need not give one, and what
    /// `reason` holds is not kept and goes nowhere, whatever Bot there is by then.
    pub async fn remove_shown(
        &self,
        channel: ChannelId,
        msg: MessageId,
        seq: u64,
        shown: Zeroizing<String>,
        reason: &str,
        logged: bool,
    ) -> Result<RemovalOutcome, ApiError> {
        self.remove(channel, msg, seq, Some(shown), reason, logged)
            .await
    }

    async fn remove(
        &self,
        channel: ChannelId,
        msg: MessageId,
        seq: u64,
        shown: Option<Zeroizing<String>>,
        reason: &str,
        logged: bool,
    ) -> Result<RemovalOutcome, ApiError> {
        let reason = Zeroizing::new(reason.to_owned());
        if seq == 0 {
            return Err(refusal("E_BAD_INPUT", "invalid target sequence"));
        }
        if logged && !removal_reason_ok(&reason) {
            return Err(refusal(
                "E_BAD_INPUT",
                "moderation reason is outside its allowed bounds",
            ));
        }
        let reason = logged.then_some(reason);
        let snapshot = self.inner.snapshot();
        let (community, group) = text_group(&self.inner, &snapshot, channel).await?;
        // First: a message this person's own unconfirmed removal took away is not "already gone".
        let waiting = removal_row(&self.inner, move |r| {
            r.group_id == group && r.message_id == msg.0 && r.target_sequence == seq
        })
        .await?;
        // The instance's clock, which decides whether the proof expired: this device's own may be wrong.
        let now = self.inner.api().server_now_s();
        if let Some(mut row) = waiting {
            let proof = row.proof_request_id;
            let never_sent = row.state == 0 && row.expires <= now;
            wipe(&mut row);
            if !never_sent {
                // Whatever was said the first time, this is what the person was told last.
                on_core(&self.inner, move |c| {
                    let reason = reason.as_ref().map(|r| r.as_str());
                    c.say_manual_reason(ManualCase::Removal, &proof, reason)
                        .map_err(core_err)
                })
                .await?;
                return self.resolve_removal(proof).await;
            }
            retire_unsent(&self.inner, proof, now).await;
        }
        // Or it settled meanwhile: a removal that landed is final, whether or not the feed read has taken the message
        // out of this device's log yet.
        let settled = self.inner.settled_removals();
        if let Some(own) = settled.that_removed((group, msg.0, seq)) {
            return Ok(own);
        }
        let refused = on_core(&self.inner, move |c| {
            Ok(match (text_of(c, &group, msg, seq)?, &shown) {
                (None, _) => Some(Refusal::Gone),
                (Some(text), Some(shown)) if text != *shown => Some(Refusal::Changed),
                (Some(_), _) => None,
            })
        })
        .await?;
        if let Some(why) = refused {
            return Ok(refused_here(why));
        }
        let Some(bits) = viewer_channel_bits(&snapshot, channel) else {
            return Err(refusal(
                "E_NOT_READY",
                "current channel permissions are unavailable",
            ));
        };
        if bits & u64::from(perm::MANAGE_MESSAGES) == 0 {
            return Ok(refused_here(Refusal::NotAllowed));
        }
        let (proof, evidence_request) = (request_id(), request_id());
        let sign = async |now: u64| {
            let reason = reason.clone();
            on_core(&self.inner, move |c| {
                c.prepare_manual_removal_evidence(
                    &proof,
                    &evidence_request,
                    &community.0,
                    &group,
                    &channel.0,
                    &msg.0,
                    seq,
                    reason.as_ref().map(|r| r.as_str()),
                    now,
                    now + PROOF_LIFETIME_S,
                    now,
                )
                .map(Zeroizing::new)
                .map_err(core_err)
            })
            .await
        };
        let mut signed = sign(now).await;
        if signed.as_ref().is_err_and(|e| e.code == "E_REMOVAL_CLOCK") {
            // What this device knows of the instance's time may be old (its own clock was set since): asked for once more.
            self.inner.api().read_server_clock().await;
            signed = sign(self.inner.api().server_now_s()).await;
        }
        let signed = match signed {
            Err(e) if e.code == "E_REMOVAL_CLOCK" => return Ok(refused_here(Refusal::Clock)),
            signed => signed?,
        };
        if let Err(failed) =
            post_proof(&self.inner, group, proof, signed, OnRefusal::RetireUnsent).await
        {
            if let Some(unsent) = failed.unsent {
                // Never written and already retired by `post_proof`: the person is told the server could not be
                // reached.
                return Err(unsent);
            }
            let removal = failed.removal;
            let (evidence_request_id, evidence) = match removal {
                Removal::Rejected(_) => (None, Evidence::Rejected),
                _ => (Some(evidence_request), Evidence::Unknown),
            };
            return Ok(RemovalOutcome::new(
                removal,
                proof,
                evidence_request_id,
                evidence,
            ));
        }
        self.tell_accepted(proof);
        let words = reason.as_ref().map(|r| r.as_str());
        let case = Case::Removal(proof);
        let filed = file_case(&self.inner, community, case, words, None, false).await;
        Ok(RemovalOutcome::new(
            Removal::Accepted,
            proof,
            Some(evidence_request),
            filed.evidence,
        ))
    }

    /// controller.ts `resolveManualRemoval`: settles a removal the core still holds (the dialog's "Check again").
    /// One whose post may have landed is first looked for in the group's verified removal feed; one not yet
    /// accepted is posted again with the same proof; an accepted one has its evidence sent again. An expired proof is
    /// posted again too when it was submitted before: the instance looks for its receipt first, so its answer says
    /// whether that post landed, and it can carry out nothing new. One that was never submitted is retired instead.
    /// One this session settled meanwhile (the resume) answers with that verdict ([`SettledRemovals`]); E_NOT_FOUND
    /// when nothing is known of it.
    pub async fn resolve_removal(&self, proof: [u8; 16]) -> Result<RemovalOutcome, ApiError> {
        if let Some(of_a_file) = self.resolve_file_of(proof).await? {
            return Ok(of_a_file);
        }
        // Asked only once the core holds the row no more, so a verdict is never older than the row.
        let settled = || {
            let gone = || refusal("E_NOT_FOUND", "manual removal request is no longer pending");
            self.inner.settled_removals().of(proof).ok_or_else(gone)
        };
        let held = removal_row(&self.inner, move |r| r.proof_request_id == proof);
        let Some(mut row) = held.await? else {
            return settled();
        };
        if row.state == 1 {
            // Only an authenticated feed entry of this actor, device, group and sequence promotes it; a failed read
            // proves nothing.
            let _ = Arc::clone(self.inner.engine())
                .recover_removals_of(vec![row.group_id])
                .await;
            wipe(&mut row);
            let held = removal_row(&self.inner, move |r| r.proof_request_id == proof);
            row = match held.await? {
                Some(r) => r,
                None => return settled(),
            };
            if row.state == 2 {
                files::message_removed(&self.inner, proof).await;
            }
        }
        if row.state < 2 {
            let now = self.inner.api().server_now_s();
            let (group, evidence_request) = (row.group_id, row.evidence_request_id);
            let on = on_retry(row.state);
            if row.state == 0 && row.expires <= now {
                retire_unsent(&self.inner, proof, now).await;
                wipe(&mut row);
                return Ok(RemovalOutcome::new(
                    Removal::Rejected(Refusal::Other),
                    proof,
                    Some(evidence_request),
                    Evidence::Unknown,
                ));
            }
            let signed = Zeroizing::new(std::mem::take(&mut row.signed_body));
            wipe(&mut row);
            // A retry that was never written says nothing of the attempt before it, which may have landed: the row
            // stays.
            if let Err(PostFailure { removal, .. }) =
                post_proof(&self.inner, group, proof, signed, on).await
            {
                let (evidence_request_id, evidence) = match removal {
                    Removal::Rejected(_) => (None, Evidence::Rejected),
                    _ => (Some(evidence_request), Evidence::Unknown),
                };
                return Ok(RemovalOutcome::new(
                    removal,
                    proof,
                    evidence_request_id,
                    evidence,
                ));
            }
            match removal_row(&self.inner, move |r| r.proof_request_id == proof).await? {
                Some(r) if r.state == 2 => row = r,
                None if let Ok(outcome) = settled() => return Ok(outcome),
                other => {
                    let evidence_request = other.map_or([0; 16], |mut r| {
                        wipe(&mut r);
                        r.evidence_request_id
                    });
                    return Ok(RemovalOutcome::new(
                        Removal::Unknown,
                        proof,
                        Some(evidence_request),
                        Evidence::Unknown,
                    ));
                }
            }
        }
        let community = CommunityId(row.community_id);
        let evidence_request = row.evidence_request_id;
        let reason = Zeroizing::new(std::mem::take(&mut row.reason));
        wipe(&mut row);
        self.tell_accepted(proof);
        let words = row.logged.then_some(reason.as_str());
        let case = Case::Removal(proof);
        let filed = file_case(&self.inner, community, case, words, None, false).await;
        Ok(RemovalOutcome::new(
            Removal::Accepted,
            proof,
            Some(evidence_request),
            filed.evidence,
        ))
    }

    /// manual-removal.ts `sendManualRemovalEvidence`: the dialog's "Try again" for an accepted removal. A fresh
    /// request id (an earlier reservation's expiry is fixed); the Bot keys the evidence by the proof's id and takes the
    /// same reason again, so a late duplicate is safe. It refuses the same proof with another, so what the core holds
    /// for the proof is what is sent: `reason` is for one it holds no more, `None` when the person was told that no log
    /// keeps it. Answers the request id and the outcome.
    pub async fn send_removal_evidence(
        &self,
        community: CommunityId,
        proof: [u8; 16],
        reason: Option<&str>,
    ) -> ([u8; 16], Evidence) {
        // The resume after a ready may have filed it, or given it up, while the dialog still said pending. The core's row is
        // closed then, and the dialog's own reason could be another than the filed one, which the Bot refuses for good.
        let fresh = request_id();
        let closed = |o: &RemovalOutcome| {
            let ends = [Evidence::Accepted, Evidence::NoBot, Evidence::Rejected];
            o.removal == Removal::Accepted && ends.contains(&o.evidence)
        };
        if let Some(o) = (self.inner.settled_removals().of(proof)).filter(closed) {
            return (o.evidence_request_id.unwrap_or(fresh), o.evidence);
        }
        if let Ok(Some(o)) = self.resolve_file_of(proof).await {
            return (o.evidence_request_id.unwrap_or(fresh), o.evidence);
        }
        let held = removal_row(&self.inner, move |r| r.proof_request_id == proof).await;
        let filed = match held {
            Ok(Some(mut row)) => {
                let filed = Zeroizing::new(std::mem::take(&mut row.reason));
                wipe(&mut row);
                row.logged.then_some(filed)
            }
            _ => reason.map(|r| Zeroizing::new(r.to_owned())),
        };
        let words = filed.as_ref().map(|r| r.as_str());
        let case = Case::Removal(proof);
        let filed = file_case(&self.inner, community, case, words, Some(fresh), false).await;
        (fresh, filed.evidence)
    }
}

/// controller.ts `resumeManualRemovalEvidence`, run after each ready: every removal the core still holds for an active
/// group of its community is reconciled (a maybe-landed one against the verified feed), posted again, and its evidence
/// sent; whatever fails waits for the next ready. Evidence too old for the Bot is dropped first. One whose post may
/// have landed stays unknown until the feed says, or until its proof expired and the instance says that it did not land
/// ([`on_resume`]).
pub(crate) async fn resume_removal_evidence(inner: Arc<Inner>) {
    retire_stale_removals(&inner).await;
    let Ok(saved) = removal_ids(&inner).await else {
        return;
    };
    if saved.is_empty() {
        return;
    }
    let groups = inner.engine().groups().await;
    let mut catalogs = HashMap::new();
    for (proof, group, community, state) in saved {
        if inner.engine().stopped() {
            return;
        }
        let active = groups.iter().any(|g| {
            g.group_id == group && g.kind == 0 && g.state == 2 && g.community_id == Some(community)
        });
        if !active {
            continue;
        }
        if state == 1 {
            let _ = Arc::clone(inner.engine())
                .recover_removals_of(vec![group])
                .await;
        }
        let Ok(Some(mut row)) = removal_row(&inner, move |r| r.proof_request_id == proof).await
        else {
            continue;
        };
        if state == 1 && row.state == 2 {
            files::message_removed(&inner, proof).await;
        }
        if row.state < 2 {
            let now = inner.api().server_now_s();
            let stale = row.expires <= now;
            if row.state == 0 && stale {
                retire_unsent(&inner, proof, now).await;
                wipe(&mut row);
                continue;
            }
            let on = on_resume(stale);
            let signed = Zeroizing::new(std::mem::take(&mut row.signed_body));
            wipe(&mut row);
            if post_proof(&inner, group, proof, signed, on).await.is_err() {
                continue;
            }
            match removal_row(&inner, move |r| r.proof_request_id == proof).await {
                Ok(Some(r)) => row = r,
                _ => continue,
            }
        }
        if row.state != 2 {
            wipe(&mut row);
            continue;
        }
        let reason = Zeroizing::new(std::mem::take(&mut row.reason));
        wipe(&mut row);
        let community = CommunityId(community);
        let words = row.logged.then_some(reason.as_str());
        resume_case(
            &inner,
            &mut catalogs,
            community,
            Case::Removal(proof),
            words,
        )
        .await;
    }
}

pub mod files;
pub use files::may_remove_file;

/// controller.ts `resumeManualWarningEvidence`, run after each ready: drops the warnings nothing can come of any more
/// (`retire_stale_manual_warnings`), then sends the case of every accepted one. Unlike the web's, it never posts a
/// warning: one that an earlier session left without an answer would be issued late.
pub(crate) async fn resume_warning_evidence(inner: Arc<Inner>) {
    let session = inner.session_warnings().clone();
    let owed = on_core(&inner, move |c| {
        c.retire_stale_manual_warnings(&session.ids(), now_s())
            .map_err(core_err)?;
        let held = c.manual_warning_evidence().map_err(core_err)?;
        let owed = |mut r: ManualWarningEvidence| {
            let reason = Zeroizing::new(std::mem::take(&mut r.reason));
            let reason = r.logged.then_some(reason);
            (r.state == 1).then_some((CommunityId(r.community_id), r.request_id, reason))
        };
        Ok(held.into_iter().filter_map(owed).collect::<Vec<_>>())
    })
    .await;
    let mut catalogs = HashMap::new();
    for (community, request, reason) in owed.unwrap_or_default() {
        if inner.engine().stopped() {
            return;
        }
        let case = Case::Warning(request);
        let words = reason.as_ref().map(|r| r.as_str());
        resume_case(&inner, &mut catalogs, community, case, words).await;
    }
}

#[cfg(test)]
mod warning_tests;

#[cfg(test)]
mod removal_tests {
    use super::*;

    const MANAGE: u64 = perm::MANAGE_MESSAGES as u64;

    /// MessageItem.tsx: another person's stored message, to a reader whose known channel bits hold manage_messages.
    #[test]
    fn remove_for_everyone_needs_known_manage_messages_on_another_persons_stored_message() {
        assert!(may_remove_for_everyone(false, true, Some(MANAGE)));
        assert!(may_remove_for_everyone(
            false,
            true,
            Some(u64::from(perm::PERM_ALL))
        ));
        // Unknown bits offer nothing (unlike pin, which unknown bits offer).
        assert!(!may_remove_for_everyone(false, true, None));
        let read_send_pin = 0b11 | u64::from(perm::PIN_MESSAGES);
        assert!(!may_remove_for_everyone(false, true, Some(read_send_pin)));
        // The own message is deleted, not removed; a message not stored yet has no seq to remove.
        assert!(!may_remove_for_everyone(true, true, Some(MANAGE)));
        assert!(!may_remove_for_everyone(false, false, Some(MANAGE)));
    }

    /// Conversation.tsx: Remove acts on a non-blank reason of at most 1024 bytes.
    #[test]
    fn the_reason_is_not_blank_and_fits_1024_bytes() {
        assert!(removal_reason_ok("spam"));
        assert!(!removal_reason_ok(""));
        assert!(!removal_reason_ok(" \n\t "));
        assert!(removal_reason_ok(&"x".repeat(1024)));
        assert!(!removal_reason_ok(&"x".repeat(1025)));
        // Bytes, not characters: 512 two-byte characters fit, 513 do not.
        assert!(removal_reason_ok(&"ä".repeat(512)));
        assert!(!removal_reason_ok(&"ä".repeat(513)));
    }

    /// Review A I1 (controller.ts `resumeManualRemovalEvidence`: `catch { continue; }`): a removal's own post retires
    /// it on a definite refusal, but the resume after a ready never does while the proof is fresh. The instance answers
    /// some 4xx before its replay check (a closed group's 404, a 429), so a removal that may have landed stays an
    /// explicit unknown, retried at the next ready, and its evidence still reaches the Bot once the feed says it
    /// landed.
    #[test]
    fn the_resume_never_retires_a_fresh_removal_on_a_refusal() {
        let e = |status| ApiError::local(status, "E_X", "");
        assert!(retires(&e(403), OnRefusal::Retire));
        assert!(!retires(&e(503), OnRefusal::Retire));
        for status in [404, 429, 403, 409, 503] {
            assert!(!retires(&e(status), OnRefusal::Keep), "{status}");
        }
        assert_eq!(on_resume(false), OnRefusal::Keep);
        // The instance takes no expired proof, so there a refusal after the receipt is the end of it.
        assert_eq!(on_resume(true), OnRefusal::Reposted);
    }

    /// Honest labels Task 9, review M7. The instance answers an actor who lost the view of the channel as it answers an
    /// unknown group, before it looks for the receipt, and so do a closed group, a rate limit and a refused session. On
    /// the retry of a proof that was submitted before, such a refusal says nothing about the first post, which may have
    /// landed: the row stays an explicit unknown, and the page says the outcome could not be confirmed instead of going
    /// back to the reason as if nothing had been removed. An expired proof, the permission and the rank are answered
    /// after no receipt was found. A first post is decided by any definite refusal but those the socket layer's own
    /// re-write of a lost request can meet first ([`before_the_receipt`], review m1).
    #[test]
    fn a_refusal_before_the_receipt_is_no_verdict_on_a_submitted_proof() {
        let e = |status, code| ApiError::local(status, code, "");
        assert_eq!(on_retry(1), OnRefusal::Reposted);
        assert_eq!(on_retry(0), OnRefusal::Retire);
        let early = [
            (404, "E_NOT_FOUND"),
            (429, "E_RATE_LIMITED"),
            (401, "E_UNAUTHENTICATED"),
            (403, "E_FACTOR_REQUIRED"),
            (426, "E_UPGRADE_REQUIRED"),
        ];
        for (status, code) in early {
            assert!(!retires(&e(status, code), OnRefusal::Reposted), "{code}");
            let decides = status == 404;
            for first in [OnRefusal::Retire, OnRefusal::RetireUnsent] {
                assert_eq!(retires(&e(status, code), first), decides, "{code}");
            }
        }
        for (status, code) in [(400, "E_REMOVAL_PROOF_EXPIRED"), (403, "E_FORBIDDEN")] {
            assert!(retires(&e(status, code), OnRefusal::Reposted), "{code}");
        }
        assert!(!retires(&e(503, "E_UNAVAILABLE"), OnRefusal::Reposted));
    }

    /// controller.ts `definiteManualRemovalRefusal`.
    #[test]
    fn only_a_4xx_other_than_408_is_a_definite_refusal() {
        let e = |status| ApiError::local(status, "E_X", "");
        for status in [400, 403, 409, 499] {
            assert!(definite_refusal(&e(status)), "{status}");
        }
        // A 408, a 5xx and a local failure (no answer) prove nothing.
        for status in [408, 500, 503, 0] {
            assert!(!definite_refusal(&e(status)), "{status}");
        }
    }
}

/// A first post the instance refuses, through the whole of [`Moderation::remove_message`]: a scripted socket answers
/// it.
#[cfg(test)]
mod removal_refusal_tests {
    use super::*;
    use crate::client::tests::{
        SEED_ADDED, SEED_CHANNEL, SEED_COMMUNITY, SEED_GROUP, offline_inner,
        seeded_community_store, seeded_state,
    };
    use crate::sync::requests::script::{Script, refusal as body, response};

    type Removing = tokio::task::JoinHandle<Result<RemovalOutcome, ApiError>>;
    /// What an offline client is built over, held until the test ends.
    type Keep = (crate::client::tests::Published, tempfile::TempDir);

    /// An offline client over the seeded community and `state`, its scripted socket up, and the seeded message's id.
    fn scripted(state: AppState) -> (Arc<Script>, Arc<Inner>, [u8; 16], Keep) {
        let (store, root) = seeded_community_store();
        let (inner, published, dir) = offline_inner(store, state);
        let script = Arc::new(Script::default());
        let socket = inner.api().socket();
        socket.attach_sink(Some(script.clone()));
        socket.on_ready("incarnation".into());
        // Nobody can say whether there is a Bot: what a case owes stays owed.
        let fake = crate::features::bot::sealed::tests::ready_fake();
        *fake.catalog_failures.lock().unwrap() = u32::MAX;
        let sealed = crate::features::bot::sealed::Sealed::new(fake);
        crate::features::bot::seal_with(&inner, sealed);
        (script, inner, root, (published, dir))
    }

    /// The owner removes the seeded message, and its proof is written (request 0), not answered.
    async fn removing() -> (Removing, Arc<Script>, Arc<Inner>, Keep) {
        let (script, inner, root, keep) = scripted(seeded_state());
        let moderation = Moderation::of(&inner);
        let removing = tokio::spawn(async move {
            moderation
                .remove_message(ChannelId(SEED_CHANNEL), MessageId(root), 1, "spam")
                .await
        });
        script.request(0).await;
        assert!(
            script.route(0).ends_with("/moderation/removals"),
            "the proof is posted"
        );
        (removing, script, inner, keep)
    }

    /// The moderation log keeps no word of a removed message: what the core holds for the Bot, and sends again after a
    /// restart, has the reason only.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_words_of_the_message_are_not_kept_for_the_log() {
        let (removing, _script, inner, _keep) = removing().await;
        let row = removal_row(&inner, |_| true).await.unwrap().unwrap();
        assert_eq!(row.reason.as_str(), "spam");
        removing.abort();
    }

    /// The person is told that the message went before the Bot has the reason.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_removal_is_told_before_its_reason_is_filed() {
        for (status, code) in [(200, ""), (403, "E_FORBIDDEN")] {
            let (script, inner, root, _keep) = scripted(seeded_state());
            let told = Arc::new(std::sync::Mutex::new(Vec::new()));
            let (list, at) = (told.clone(), inner.clone());
            let moderation = Moderation::of(&inner).telling(move |proof| {
                let filed = at.settled_removals().of(proof).is_some();
                list.lock().unwrap().push((proof, filed));
            });
            let removing = tokio::spawn(async move {
                moderation
                    .remove_message(ChannelId(SEED_CHANNEL), MessageId(root), 1, "spam")
                    .await
            });
            let (outcome, _) = answering(removing, &script, &inner, (status, code)).await;
            let outcome = outcome.unwrap();
            let expected = match outcome.removal {
                Removal::Accepted => vec![(outcome.proof_request_id, false)],
                _ => Vec::new(),
            };
            assert_eq!(status == 200, outcome.removal == Removal::Accepted);
            assert_eq!(*told.lock().unwrap(), expected, "{status}");
        }
    }

    /// Where the person was told that nothing keeps a reason, none is asked for.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_removal_without_a_log_needs_no_reason() {
        for logged in [false, true] {
            let (script, inner, root, _keep) = scripted(seeded_state());
            let raw = on_core(&inner, |c| c.timeline(&SEED_GROUP, 2, 1).map_err(core_err));
            let reads = decode_timeline(&raw.await.unwrap()).unwrap()[0]
                .body
                .clone();
            let moderation = Moderation::of(&inner);
            let removing = tokio::spawn(async move {
                let (channel, msg) = (ChannelId(SEED_CHANNEL), MessageId(root));
                let shown = Zeroizing::new(reads);
                moderation
                    .remove_shown(channel, msg, 1, shown, "", logged)
                    .await
            });
            let (outcome, posts) = answering(removing, &script, &inner, (200, "")).await;
            let accepted = outcome.is_ok_and(|o| o.removal == Removal::Accepted);
            assert_eq!((accepted, posts), (!logged, usize::from(!logged)));
        }
    }

    /// A reply in a thread is no row of its channel's log.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_reply_in_a_thread_is_removed_like_any_message() {
        let (script, inner, root, _keep) = scripted(seeded_state());
        let raw = on_core(&inner, move |c| {
            c.thread_timeline(&SEED_GROUP, &root, 0, 1)
                .map_err(core_err)
        });
        let raw = raw.await.unwrap();
        let mut thread = crate::features::threads::decode_thread(&raw).unwrap();
        let reply = thread.rows.remove(0);
        let moderation = Moderation::of(&inner);
        let removing = tokio::spawn(async move {
            let (channel, msg) = (ChannelId(SEED_CHANNEL), MessageId(reply.msg_id.unwrap()));
            let shown = Zeroizing::new(reply.body);
            moderation
                .remove_shown(channel, msg, reply.seq, shown, "", false)
                .await
        });
        let (outcome, posts) = answering(removing, &script, &inner, (200, "")).await;
        assert_eq!(outcome.unwrap().removal, Removal::Accepted);
        assert_eq!(posts, 1);
    }

    /// The dialog hands over the text it drew. A message edited meanwhile stays, and nothing is asked of the instance.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_message_that_reads_differently_by_now_is_not_removed() {
        let (script, inner, root, _keep) = scripted(seeded_state());
        let raw = on_core(&inner, |c| c.timeline(&SEED_GROUP, 2, 1).map_err(core_err))
            .await
            .unwrap();
        let reads = decode_timeline(&raw).unwrap()[0].body.clone();
        assert!(!reads.is_empty());
        let moderation = Moderation::of(&inner);
        let remove = |shown: &str| {
            let (moderation, shown) = (moderation.clone(), Zeroizing::new(shown.to_owned()));
            tokio::spawn(async move {
                moderation
                    .remove_shown(
                        ChannelId(SEED_CHANNEL),
                        MessageId(root),
                        1,
                        shown,
                        "spam",
                        true,
                    )
                    .await
            })
        };
        let quick = std::time::Duration::from_secs(5);
        let outcome = tokio::time::timeout(quick, remove("as it read before the edit"))
            .await
            .expect("it is not sent")
            .unwrap()
            .unwrap();
        assert_eq!(outcome.removal, Removal::Rejected(Refusal::Changed));
        assert_eq!(script.written(), 0, "nothing is asked");
        let sent = remove(&reads);
        script.request(0).await;
        sent.abort();
    }

    /// The first post is answered `status` and `code`: what the page is told, and how many removals the core still
    /// holds.
    async fn answered(status: u16, code: &str) -> (Result<RemovalOutcome, ApiError>, usize) {
        let (removing, script, inner, _keep) = removing().await;
        let (id, _) = script.request(0).await;
        let answer = response(id, status, &body(code, None));
        inner.api().socket().on_response(&answer);
        let answer = removing.await.unwrap();
        (answer, removal_ids(&inner).await.unwrap().len())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_refused_first_post_says_which_refusal_it_was() {
        for (status, code, why) in [
            (403, "E_FORBIDDEN", Refusal::NotAllowed),
            (404, "E_NOT_FOUND", Refusal::Gone),
            (400, "E_REMOVAL_PROOF_EXPIRED", Refusal::Other),
            (409, "E_CONFLICT", Refusal::Other),
        ] {
            let (answer, held) = answered(status, code).await;
            let outcome = answer.unwrap_or_else(|e| panic!("{status}: {e}"));
            assert_eq!(outcome.removal, Removal::Rejected(why), "{status}");
            assert_eq!(held, 0, "{status}: the refused proof is retired");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_answer_that_is_no_verdict_stays_unknown() {
        for (status, code) in [(408, "E_TIMEOUT"), (500, "E_INTERNAL"), (502, "E_HTTP")] {
            let (answer, held) = answered(status, code).await;
            assert_eq!(answer.unwrap().removal, Removal::Unknown, "{status}");
            assert_eq!(held, 1, "{status}: the proof is kept for the retry");
        }
    }

    /// Review m1: the socket layer writes a lost request again by itself, and does not say so. The instance answers
    /// these before it looks for the proof's receipt, so one may be the answer to a second write of a removal that
    /// landed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_answer_before_the_receipt_is_no_verdict_on_a_first_post() {
        for (status, code) in [
            (401, "E_UNAUTHENTICATED"),
            (403, "E_FACTOR_REQUIRED"),
            (426, "E_UPGRADE_REQUIRED"),
        ] {
            let (answer, held) = answered(status, code).await;
            assert_eq!(answer.unwrap().removal, Removal::Unknown, "{code}");
            assert_eq!(held, 1, "{code}: the proof is kept for the retry");
        }
    }

    /// The case itself: the post's answer is lost with its socket, and the re-write on the next one is refused early.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lost_post_written_again_and_refused_early_stays_unknown() {
        let (removing, script, inner, _keep) = removing().await;
        let socket = inner.api().socket().clone();
        socket.on_down();
        socket.on_ready("incarnation".into());
        let (id, _) = script.request(1).await;
        assert_eq!(script.body(1), script.body(0), "the same proof");
        socket.on_response(&response(id, 403, &body("E_FACTOR_REQUIRED", None)));
        assert_eq!(removing.await.unwrap().unwrap().removal, Removal::Unknown);
        assert_eq!(removal_ids(&inner).await.unwrap().len(), 1);
    }

    /// Review m5: the page's retry of a submitted proof goes by [`on_retry`]: a 404 says nothing about the first post,
    /// the rank's 403 does.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retry_of_a_submitted_proof_is_refused_only_after_the_receipt() {
        for (status, code, expected, held) in [
            (404, "E_NOT_FOUND", Removal::Unknown, 1),
            (
                403,
                "E_FORBIDDEN",
                Removal::Rejected(Refusal::NotAllowed),
                0,
            ),
        ] {
            let (removing, script, inner, _keep) = removing().await;
            let socket = inner.api().socket().clone();
            let (id, _) = script.request(0).await;
            socket.on_response(&response(id, 500, &body("E_INTERNAL", None)));
            let first = removing.await.unwrap().unwrap();
            assert_eq!(first.removal, Removal::Unknown);
            let moderation = Moderation::of(&inner);
            let retry =
                tokio::spawn(
                    async move { moderation.resolve_removal(first.proof_request_id).await },
                );
            // The feed is read first, and says nothing here; then the same proof is posted again.
            let mut n = 1;
            loop {
                let (id, _) = script.request(n).await;
                if script.method(n) == "POST" {
                    socket.on_response(&response(id, status, &body(code, None)));
                    break;
                }
                socket.on_response(&response(id, 500, &body("E_INTERNAL", None)));
                n += 1;
            }
            assert_eq!(retry.await.unwrap().unwrap().removal, expected, "{code}");
            assert_eq!(removal_ids(&inner).await.unwrap().len(), held, "{code}");
        }
    }

    /// A removal of message `msg` at `seq` whose proof expired a while ago: `submitted` when its post was sent and its
    /// answer never came, else signed and never sent.
    async fn expired(inner: &Arc<Inner>, msg: [u8; 16], seq: u64, submitted: bool) -> [u8; 16] {
        signed_at(inner, msg, seq, submitted, now_s() - 100).await
    }

    /// [`expired`], of a proof signed at `then`.
    async fn signed_at(
        inner: &Arc<Inner>,
        msg: [u8; 16],
        seq: u64,
        submitted: bool,
        then: u64,
    ) -> [u8; 16] {
        let proof = request_id();
        on_core(inner, move |c| {
            c.prepare_manual_removal_evidence(
                &proof,
                &request_id(),
                &SEED_COMMUNITY,
                &SEED_GROUP,
                &SEED_CHANNEL,
                &msg,
                seq,
                Some("spam"),
                then,
                then + PROOF_LIFETIME_S,
                then,
            )
            .map_err(core_err)?;
            if submitted {
                c.mark_manual_removal_submitted(&proof).map_err(core_err)?;
            }
            Ok(())
        })
        .await
        .unwrap();
        proof
    }

    /// Runs `task`, answering every post of a proof with `status` and `code` and everything else (the feed's reads)
    /// with a 500: what it returned, and how many proofs were posted.
    async fn answering<T>(
        task: tokio::task::JoinHandle<T>,
        script: &Script,
        inner: &Arc<Inner>,
        (status, code): (u16, &str),
    ) -> (T, usize) {
        tokio::pin!(task);
        let (mut n, mut posts) = (0, 0);
        loop {
            let id = tokio::select! {
                done = &mut task => return (done.unwrap(), posts),
                (id, _) = script.request(n) => id,
            };
            let answer = if script.route(n).ends_with("/moderation/removals") {
                posts += 1;
                let refused = if status < 300 {
                    Vec::new()
                } else {
                    body(code, None)
                };
                response(id, status, &refused)
            } else {
                response(id, 500, &body("E_INTERNAL", None))
            };
            inner.api().socket().on_response(&answer);
            n += 1;
        }
    }

    /// What the instance asks of a posted proof's expiry (internal/bot/protocol/codec.go `ValidateRemovalContext`), by
    /// its own clock: still ahead, and by at most 30 seconds.
    fn instance_takes(posted: &[u8], now: u64) -> bool {
        let signed = Value::decode(posted).unwrap();
        let proof = signed.as_array().unwrap()[0].as_bytes().unwrap();
        let expires = Value::decode(proof).unwrap().as_array().unwrap()[7]
            .as_uint()
            .unwrap();
        now < expires && expires <= now + 30
    }

    /// Final review CLIENT-MOD-I1: a proof expires by the instance's clock, so a device whose own clock is wrong can
    /// remove a message. Before an answer told the instance's time (0 here), the device's own is all there is, never no
    /// time.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_proof_is_signed_by_the_instances_clock() {
        for ahead in [0, -3600, -6, 25, 3600] {
            let (script, inner, root, _keep) = scripted(seeded_state());
            inner.api().set_server_ahead_s(ahead);
            let moderation = Moderation::of(&inner);
            let removing = tokio::spawn(async move {
                moderation
                    .remove_message(ChannelId(SEED_CHANNEL), MessageId(root), 1, "spam")
                    .await
            });
            let (id, _) = script.request(0).await;
            let now = now_s().saturating_add_signed(ahead);
            assert!(instance_takes(&script.body(0), now), "{ahead} s ahead");
            let refused = response(id, 403, &body("E_FORBIDDEN", None));
            inner.api().socket().on_response(&refused);
            removing.await.unwrap().unwrap();
        }
    }

    /// Final re-review RC-C1: until the instance's clock is past the time this device's signed list gives it, every
    /// member would refuse its removal and lose the channel over it. Nothing is signed, kept or sent, and the person is
    /// told why; past that time the proof is posted.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_device_added_after_the_instances_time_removes_nothing_yet() {
        for (past_added, posted) in [(-3600, false), (0, false), (6, true)] {
            let (script, inner, root, _keep) = scripted(seeded_state());
            let ahead = SEED_ADDED + past_added - i64::try_from(now_s()).unwrap();
            inner.api().set_server_ahead_s(ahead);
            let moderation = Moderation::of(&inner);
            let removing = tokio::spawn(async move {
                moderation
                    .remove_message(ChannelId(SEED_CHANNEL), MessageId(root), 1, "spam")
                    .await
            });
            if posted {
                script.request(0).await;
                removing.abort();
                continue;
            }
            let outcome = removing.await.unwrap().unwrap();
            assert_eq!(outcome.removal, Removal::Rejected(Refusal::Clock));
            assert_eq!(outcome.proof_request_id, [0; 16], "no proof was signed");
            assert_eq!(script.written(), 0, "nothing is sent");
            assert!(removal_ids(&inner).await.unwrap().is_empty());
        }
    }

    /// Final re-review RC-M3: the instance ends a timeout and a ban by its own clock, so their ends are counted from it.
    /// On a device an hour fast ten minutes were seventy, and on one an hour slow they were refused as over already.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_timeout_and_a_ban_end_by_the_instances_clock() {
        let (c, u) = (CommunityId(SEED_COMMUNITY), UserId([9; 16]));
        for ahead in [-3600, 0, 3600] {
            let (script, inner, _, _keep) = scripted(seeded_state());
            inner.api().set_server_ahead_s(ahead);
            let ends_in = |body: Vec<u8>| {
                let body = Value::decode(&body).unwrap();
                let ends = body.as_array().unwrap()[1].as_uint().unwrap();
                ends.saturating_sub(now_s().saturating_add_signed(ahead))
            };
            let moderation = Moderation::of(&inner);
            let timing =
                tokio::spawn(
                    async move { moderation.timeout(c, u, TimeoutLength::TenMinutes).await },
                );
            script.request(0).await;
            assert!((598..=600).contains(&ends_in(script.body(0))), "{ahead}");
            timing.abort();
            let moderation = Moderation::of(&inner);
            let banning = tokio::spawn(async move { moderation.ban(c, u, "", Some(3600)).await });
            script.request(1).await;
            assert!((3598..=3600).contains(&ends_in(script.body(1))), "{ahead}");
            banning.abort();
        }
    }

    /// The other half of CLIENT-MOD-I1: whether a kept proof expired is decided by the same clock. By the clock of a
    /// device an hour ahead these fresh proofs are long gone: one never sent would be thrown away, and one whose post
    /// may have landed settled by a refusal that says nothing yet.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_kept_proof_expires_by_the_instances_clock() {
        let refusal = (403, "E_FORBIDDEN");
        for (submitted, resumed, posted, held) in [
            (false, false, 1, 0),
            (false, true, 1, 1),
            (true, true, 1, 1),
        ] {
            let (script, inner, root, _keep) = scripted(seeded_state());
            inner.api().set_server_ahead_s(-3600);
            let then = inner.api().server_now_s();
            let proof = signed_at(&inner, root, 1, submitted, then).await;
            let posts = if resumed {
                let resume = tokio::spawn(resume_removal_evidence(inner.clone()));
                answering(resume, &script, &inner, refusal).await.1
            } else {
                let moderation = Moderation::of(&inner);
                let retry = tokio::spawn(async move { moderation.resolve_removal(proof).await });
                answering(retry, &script, &inner, refusal).await.1
            };
            let left = removal_ids(&inner).await.unwrap().len();
            let case = format!("submitted {submitted}, resumed {resumed}");
            assert_eq!((posts, left), (posted, held), "{case}");
        }
    }

    /// Final review CLIENT-MOD-M4: the Bot takes no evidence of an action older than 90 days, so the reason of an
    /// accepted removal leaves this device then.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evidence_no_bot_takes_any_more_leaves_the_device() {
        const DAY: u64 = 86_400;
        let (_script, inner, root, _keep) = scripted(seeded_state());
        for (seq, age) in [(1, 89 * DAY), (2, 91 * DAY)] {
            let proof = signed_at(&inner, root, seq, true, now_s() - age).await;
            on_core(&inner, move |c| {
                c.mark_manual_removal_accepted(&proof).map_err(core_err)
            })
            .await
            .unwrap();
        }
        // No Bot answers here, so the resume is not waited for: it drops the old one before it sends anything.
        let resume = tokio::spawn(resume_removal_evidence(inner.clone()));
        let mut left = Vec::new();
        for _ in 0..500 {
            let rows = on_core(&inner, |c| c.manual_removal_evidence().map_err(core_err)).await;
            left = rows.unwrap().iter().map(|r| r.target_sequence).collect();
            if left.len() < 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        resume.abort();
        assert_eq!(left, [1]);
    }

    /// Fix round 1, I1: once its proof expired, a removal whose first answer was lost is still settled by the instance:
    /// the same proof is posted again, and the answer comes after the receipt was looked for.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_expired_proof_that_was_submitted_is_posted_again_and_settled() {
        for (answer, expected, held) in [
            (
                (400, "E_REMOVAL_PROOF_EXPIRED"),
                Removal::Rejected(Refusal::Other),
                None,
            ),
            ((200, ""), Removal::Accepted, Some(2)),
            // No verdict: the row is kept, as while the proof was fresh.
            ((404, "E_NOT_FOUND"), Removal::Unknown, Some(1)),
        ] {
            let (script, inner, root, _keep) = scripted(seeded_state());
            let proof = expired(&inner, root, 1, true).await;
            let moderation = Moderation::of(&inner);
            let retry = tokio::spawn(async move { moderation.resolve_removal(proof).await });
            let (outcome, posts) = answering(retry, &script, &inner, answer).await;
            assert_eq!(outcome.unwrap().removal, expected, "{answer:?}");
            assert_eq!(posts, 1, "{answer:?}");
            let state = removal_ids(&inner).await.unwrap().first().map(|r| r.3);
            assert_eq!(state, held, "{answer:?}");
        }
    }

    /// The other half: a proof that was never sent is not sent once it expired, and the person's next removal of the
    /// message signs a fresh one at once.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_expired_proof_that_was_never_sent_makes_way_for_a_fresh_one() {
        let (script, inner, root, _keep) = scripted(seeded_state());
        let old = expired(&inner, root, 1, false).await;
        let moderation = Moderation::of(&inner);
        let again = tokio::spawn(async move {
            moderation
                .remove_message(ChannelId(SEED_CHANNEL), MessageId(root), 1, "spam")
                .await
        });
        let (outcome, posts) = answering(again, &script, &inner, (200, "")).await;
        let outcome = outcome.unwrap();
        assert_eq!((outcome.removal, posts), (Removal::Accepted, 1));
        assert_ne!(outcome.proof_request_id, old);
    }

    /// Fix round 1, I1 and m3: the core holds at most 32 unsettled removals, and expired ones whose answer was lost
    /// filled it for good. The resume after a ready settles them, and removing works again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_resume_settles_expired_removals_that_did_not_land() {
        let (script, inner, root, _keep) = scripted(seeded_state());
        for n in 0..32u8 {
            expired(&inner, [100 + n; 16], 100 + u64::from(n), true).await;
        }
        let remove = |inner: &Arc<Inner>| {
            let moderation = Moderation::of(inner);
            tokio::spawn(async move {
                moderation
                    .remove_message(ChannelId(SEED_CHANNEL), MessageId(root), 1, "spam")
                    .await
            })
        };
        let full = remove(&inner).await.unwrap().unwrap_err();
        assert_eq!(full.code, "E_CORE_LIMIT");

        let resume = tokio::spawn(resume_removal_evidence(inner.clone()));
        let ((), posts) =
            answering(resume, &script, &inner, (400, "E_REMOVAL_PROOF_EXPIRED")).await;
        assert_eq!(posts, 32);
        assert_eq!(removal_ids(&inner).await.unwrap().len(), 0);

        let written = script.written();
        let removing = remove(&inner);
        let (id, _) = script.request(written).await;
        assert!(script.route(written).ends_with("/moderation/removals"));
        let refused = response(id, 403, &body("E_FORBIDDEN", None));
        inner.api().socket().on_response(&refused);
        let outcome = removing.await.unwrap().unwrap();
        assert_eq!(outcome.removal, Removal::Rejected(Refusal::NotAllowed));
    }

    /// Fix round 2, R1: the resume often settles an unconfirmed removal before the person presses "Check again". One
    /// that did not land is then answered as refused, from what the resume learned, and the person can ask again.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retry_after_the_resume_found_it_did_not_land_says_so() {
        let (script, inner, root, _keep) = scripted(seeded_state());
        let proof = expired(&inner, root, 1, true).await;
        let resume = tokio::spawn(resume_removal_evidence(inner.clone()));
        answering(resume, &script, &inner, (400, "E_REMOVAL_PROOF_EXPIRED")).await;
        assert!(removal_ids(&inner).await.unwrap().is_empty());

        let written = script.written();
        let moderation = Moderation::of(&inner);
        for _ in 0..2 {
            let outcome = moderation.resolve_removal(proof).await.expect("a verdict");
            assert_eq!(outcome.removal, Removal::Rejected(Refusal::Other));
            assert_eq!(outcome.proof_request_id, proof);
        }
        assert_eq!(script.written(), written, "nothing is asked again");
        // A fresh removal is a new proof.
        let again = tokio::spawn(async move {
            moderation
                .remove_message(ChannelId(SEED_CHANNEL), MessageId(root), 1, "spam")
                .await
        });
        let (id, _) = script.request(written).await;
        let refused = response(id, 403, &body("E_FORBIDDEN", None));
        inner.api().socket().on_response(&refused);
        assert_ne!(again.await.unwrap().unwrap().proof_request_id, proof);
        // A proof nobody settled here is still not known.
        let unknown = Moderation::of(&inner).resolve_removal([9; 16]).await;
        assert_eq!(unknown.unwrap_err().code, "E_NOT_FOUND");
    }

    /// The other verdict: the resume found that it landed and its evidence was stored, so the retry says it was
    /// removed.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_retry_after_the_resume_found_it_landed_says_removed() {
        let (script, inner, root, _keep) = scripted(seeded_state());
        let proof = expired(&inner, root, 1, true).await;
        let resume = tokio::spawn(resume_removal_evidence(inner.clone()));
        let mut n = 0;
        while removal_ids(&inner).await.unwrap()[0].3 != 2 {
            if script.written() == n {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                continue;
            }
            let (id, _) = script.request(n).await;
            let status = if script.method(n) == "POST" { 200 } else { 500 };
            inner.api().socket().on_response(&response(id, status, &[]));
            n += 1;
        }
        resume.abort();
        // No Bot runs here: its answer is given by hand, as the upload hears it.
        Case::Removal(proof)
            .close(&inner, Some([4; 16]), Evidence::Accepted)
            .await;
        assert!(removal_ids(&inner).await.unwrap().is_empty());
        let outcome = Moderation::of(&inner).resolve_removal(proof).await;
        let stored = Evidence::Accepted;
        assert_eq!(
            outcome.expect("a verdict"),
            RemovalOutcome::new(Removal::Accepted, proof, Some([4; 16]), stored)
        );
    }

    /// Fix round 2, r1: asked again for a message their own unconfirmed removal took away, the person hears that it was
    /// removed, not that nothing was.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn asking_again_settles_the_waiting_removal_before_the_message_is_looked_for() {
        let (script, inner, _, _keep) = scripted(seeded_state());
        let gone = [77; 16];
        let proof = expired(&inner, gone, 1, true).await;
        let moderation = Moderation::of(&inner);
        let again = tokio::spawn(async move {
            moderation
                .remove_message(ChannelId(SEED_CHANNEL), MessageId(gone), 1, "spam")
                .await
        });
        let (outcome, _) = answering(again, &script, &inner, (200, "")).await;
        let outcome = outcome.unwrap();
        assert_eq!(
            (outcome.removal, outcome.proof_request_id),
            (Removal::Accepted, proof)
        );
    }

    /// Follow-up to r1: the resume settled that removal before the person asked again. The verdict it kept is for that
    /// message only.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn asking_again_after_the_resume_settled_it_says_removed() {
        let (script, inner, _, _keep) = scripted(seeded_state());
        let gone = [77; 16];
        let proof = expired(&inner, gone, 1, true).await;
        on_core(&inner, move |c| {
            c.mark_manual_removal_accepted(&proof).map_err(core_err)
        })
        .await
        .unwrap();
        Case::Removal(proof)
            .close(&inner, Some([4; 16]), Evidence::Accepted)
            .await;
        // One that did not land says nothing of a message that is gone.
        let refused = [78; 16];
        let unsent = expired(&inner, refused, 2, false).await;
        retire_unsent(&inner, unsent, now_s()).await;
        assert!(removal_ids(&inner).await.unwrap().is_empty());
        let moderation = Moderation::of(&inner);
        for (msg, seq, expected) in [
            (gone, 1, Removal::Accepted),
            (gone, 2, Removal::Rejected(Refusal::Gone)),
            (refused, 2, Removal::Rejected(Refusal::Gone)),
            ([79; 16], 1, Removal::Rejected(Refusal::Gone)),
        ] {
            let outcome = moderation
                .remove_message(ChannelId(SEED_CHANNEL), MessageId(msg), seq, "spam")
                .await
                .unwrap();
            assert_eq!(outcome.removal, expected);
        }
        assert_eq!(script.written(), 0, "nothing is asked");
    }

    /// Follow-up 2: the evidence was stored before the feed read took the message out of the core's log. Asking again
    /// answers the kept verdict; a second proof would be answered 404, and read "Nothing was removed".
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn asking_again_before_the_feed_took_the_message_away_says_removed() {
        let (script, inner, stored, _keep) = scripted(seeded_state());
        let proof = expired(&inner, stored, 1, true).await;
        on_core(&inner, move |c| {
            c.mark_manual_removal_accepted(&proof).map_err(core_err)
        })
        .await
        .unwrap();
        Case::Removal(proof)
            .close(&inner, Some([4; 16]), Evidence::Accepted)
            .await;
        let moderation = Moderation::of(&inner);
        let again = tokio::spawn(async move {
            moderation
                .remove_message(ChannelId(SEED_CHANNEL), MessageId(stored), 1, "spam")
                .await
        });
        let (outcome, posts) = answering(again, &script, &inner, (404, "E_NOT_FOUND")).await;
        assert_eq!(outcome.unwrap().removal, Removal::Accepted);
        assert_eq!(posts, 0, "no second proof");
    }

    /// Follow-up 2: the resume and the dialog uploaded the evidence at the same time. The second finds the core's row
    /// settled and knows no message; the verdict still answers for the one it took away.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn evidence_stored_twice_keeps_the_message_it_was_for() {
        let (script, inner, _, _keep) = scripted(seeded_state());
        let gone = [77; 16];
        let proof = expired(&inner, gone, 1, true).await;
        on_core(&inner, move |c| {
            c.mark_manual_removal_accepted(&proof).map_err(core_err)
        })
        .await
        .unwrap();
        Case::Removal(proof)
            .close(&inner, Some([4; 16]), Evidence::Accepted)
            .await;
        Case::Removal(proof)
            .close(&inner, Some([4; 16]), Evidence::Accepted)
            .await;
        let outcome = Moderation::of(&inner)
            .remove_message(ChannelId(SEED_CHANNEL), MessageId(gone), 1, "spam")
            .await
            .unwrap();
        assert_eq!(outcome.removal, Removal::Accepted);
        assert_eq!(script.written(), 0, "nothing is asked");
    }

    /// The kept verdicts: the 65th pushes out the one noted longest ago, whose dialog then reads "could not be
    /// confirmed" (E_NOT_FOUND) and never a wrong verdict; and a later verdict of a proof replaces its earlier one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_oldest_verdict_makes_way_and_a_later_one_replaces_its_own() {
        let (_script, inner, _, _keep) = scripted(seeded_state());
        let settled = inner.settled_removals();
        let last = SettledRemovals::MAX as u8;
        for n in 1..=last {
            settled.note(refused([n; 16], Refusal::Other), None);
        }
        let moderation = Moderation::of(&inner);
        let first = moderation.resolve_removal([1; 16]).await.unwrap();
        assert_eq!(first.removal, Removal::Rejected(Refusal::Other));
        // The same proof again takes no second place: nothing is pushed out, and the later verdict is the answer.
        let landed = RemovalOutcome::new(Removal::Accepted, [2; 16], None, Evidence::Accepted);
        settled.note(landed, None);
        assert_eq!(moderation.resolve_removal([2; 16]).await.unwrap(), landed);
        assert!(moderation.resolve_removal([1; 16]).await.is_ok());

        settled.note(refused([last + 1; 16], Refusal::Other), None);
        let gone = moderation.resolve_removal([1; 16]).await.unwrap_err();
        assert_eq!(gone.code, "E_NOT_FOUND");
        for n in 2..=last + 1 {
            assert!(moderation.resolve_removal([n; 16]).await.is_ok(), "{n}");
        }
    }

    /// A removal that landed is final: a refusal noted later for the same proof changes neither its verdict nor the
    /// message it answers for. The other way round the later verdict stands.
    #[test]
    fn a_refusal_never_replaces_an_accepted_verdict() {
        let settled = SettledRemovals::default();
        let place = ([1; 16], [2; 16], 3);
        let landed = RemovalOutcome::new(Removal::Accepted, [4; 16], None, Evidence::Accepted);
        settled.note(refused([4; 16], Refusal::Other), None);
        settled.note(landed, Some(place));
        assert_eq!(settled.of([4; 16]), Some(landed), "it landed after all");
        settled.note(refused([4; 16], Refusal::Gone), None);
        assert_eq!(settled.of([4; 16]), Some(landed));
        assert_eq!(settled.that_removed(place), Some(landed));
    }

    /// Fix round 2, n5: a post refused with a 429 may already have been written twice, the first landing. A next try
    /// that is never written then says nothing of it: the row stays for the repost.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_post_never_written_after_a_429_stays_unknown() {
        let (removing, script, inner, _keep) = removing().await;
        let socket = inner.api().socket().clone();
        let (id, _) = script.request(0).await;
        socket.on_response(&response(id, 429, &body("E_RATE_LIMITED", Some(1))));
        socket.on_stopped(ApiError::local(0, "E_NETWORK", "the socket stopped"));
        let outcome = removing.await.unwrap().expect("an outcome");
        assert_eq!(outcome.removal, Removal::Unknown);
        assert_eq!(removal_ids(&inner).await.unwrap().len(), 1);
    }

    /// Fix round 1, I2: what this device already knows is said as the instance's own refusal is, and nothing is sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_removal_this_device_refuses_says_why_like_the_instance() {
        use crate::state::roles::{CommunityAccess, RoleSummary};
        let community = CommunityId(SEED_COMMUNITY);
        let mut member = seeded_state();
        member.communities[0].owner = UserId([9; 16]);
        let everyone = RoleSummary {
            id: [3; 16],
            name: String::new(),
            color: 0,
            position: 0,
            hoist: false,
            mentionable: false,
            allow: perm::VIEW_CHANNEL,
            deny: 0,
            members: 0,
        };
        member.roles.roles.insert(community, vec![everyone]);
        member.roles.access.insert(
            community,
            CommunityAccess {
                loaded: true,
                everyone_id: Some([3; 16]),
                ..CommunityAccess::default()
            },
        );
        member.roles.overwrites.entry(community).or_default();
        let me = crate::state::Member {
            user_id: UserId([2; 16]),
            username: "dag".into(),
            display: String::new(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        member.members.insert(community, vec![me]);
        for (state, other, why) in [
            (member, None, Refusal::NotAllowed),
            (seeded_state(), Some([77; 16]), Refusal::Gone),
        ] {
            let (script, inner, root, _keep) = scripted(state);
            let msg = MessageId(other.unwrap_or(root));
            let outcome = Moderation::of(&inner)
                .remove_message(ChannelId(SEED_CHANNEL), msg, 1, "spam")
                .await
                .unwrap_or_else(|e| panic!("{why:?}: {e}"));
            assert_eq!(outcome.removal, Removal::Rejected(why));
            assert_eq!(outcome.evidence, Evidence::Rejected);
            assert_eq!(script.written(), 0, "{why:?}: nothing is sent");
        }
    }
}

/// Honest labels Task 9, review M6: "remove for everyone" is offered where the instance would accept the removal, which
/// asks for `manage_messages` in the channel and for a rank above the author's (internal/api/moderation_removal.go
/// `authorizeMessageRemoval`).
#[cfg(test)]
mod removal_rank_tests {
    use super::*;
    use crate::state::Member;
    use crate::state::channels::{Channel, ChannelGroupState, Community};
    use crate::state::roles::{CommunityAccess, OverwriteSummary, RoleSummary};

    const COMMUNITY: CommunityId = CommunityId([1; 16]);
    const CHANNEL: ChannelId = ChannelId([2; 16]);
    const ME: UserId = UserId([3; 16]);
    const OWNER: UserId = UserId([4; 16]);
    const AUTHOR: UserId = UserId([5; 16]);
    const EVERYONE: [u8; 16] = [10; 16];
    /// Position 3, no permission of its own.
    const HELPERS: [u8; 16] = [11; 16];
    /// Position 5, `manage_messages`.
    const MODS: [u8; 16] = [12; 16];
    /// Position 5 as well, no permission of its own.
    const PEERS: [u8; 16] = [13; 16];
    /// Position 7, no permission of its own.
    const SENIORS: [u8; 16] = [14; 16];
    /// Position 2, `administrator`.
    const JUNIOR_ADMINS: [u8; 16] = [15; 16];
    /// Position 9, `administrator`.
    const ADMINS: [u8; 16] = [16; 16];
    const MANAGE: u32 = perm::MANAGE_MESSAGES;
    const OPEN: u32 = perm::VIEW_CHANNEL | 1 << 1;

    fn role(id: [u8; 16], position: u32, allow: u32) -> RoleSummary {
        RoleSummary {
            id,
            name: String::new(),
            color: 0,
            position,
            hoist: false,
            mentionable: false,
            allow,
            deny: 0,
            members: 0,
        }
    }

    fn person(user: UserId, role_ids: &[[u8; 16]]) -> Member {
        Member {
            user_id: user,
            username: String::new(),
            display: String::new(),
            kind: 0,
            role_ids: role_ids.to_vec(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    /// A server whose @everyone may read and send, with one text channel, as the viewer (`ME`) holds it once everything
    /// is read: the viewer holds `mine` and the author `theirs`.
    fn world(mine: &[[u8; 16]], theirs: &[[u8; 16]]) -> AppState {
        let roles = vec![
            role(EVERYONE, 0, OPEN),
            role(HELPERS, 3, 0),
            role(MODS, 5, MANAGE),
            role(PEERS, 5, 0),
            role(SENIORS, 7, 0),
            role(JUNIOR_ADMINS, 2, perm::ADMINISTRATOR),
            role(ADMINS, 9, perm::ADMINISTRATOR),
        ];
        // What `GET …/permissions` answers the viewer: the roles' bits and the highest position held.
        let wide = roles
            .iter()
            .filter(|r| r.id == EVERYONE || mine.contains(&r.id))
            .fold(0, |bits, r| bits | u64::from(r.allow));
        let top = rank::top_of(mine, &roles);
        let mut s = AppState::default();
        s.account.user_id = Some(ME);
        s.communities.push(Community {
            id: COMMUNITY,
            name: String::new(),
            owner: OWNER,
            policy_version: 0,
        });
        s.channels.push(Channel {
            id: CHANNEL,
            community_id: COMMUNITY,
            kind: 0,
            mode: 0,
            name: String::new(),
            topic: String::new(),
            parent_id: None,
            position: 0,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        });
        s.roles.roles.insert(COMMUNITY, roles);
        s.roles.access.insert(
            COMMUNITY,
            CommunityAccess {
                everyone_id: Some(EVERYONE),
                ..rank::access_of(wide, top, false)
            },
        );
        s.roles.overwrites.entry(COMMUNITY).or_default();
        s.members.insert(
            COMMUNITY,
            vec![person(OWNER, &[]), person(ME, mine), person(AUTHOR, theirs)],
        );
        s
    }

    /// The channel allows `target` (a role, kind 0, or a member, kind 1) `manage_messages`.
    fn allow_in_channel(s: &mut AppState, kind: u8, target: [u8; 16]) {
        s.roles
            .overwrites
            .entry(COMMUNITY)
            .or_default()
            .entry(CHANNEL)
            .or_default()
            .push(OverwriteSummary {
                kind,
                target_id: target,
                allow: MANAGE,
                deny: 0,
            });
    }

    /// Whether the viewer holds `manage_messages` in the channel at all, whoever the author is.
    fn holds(s: &AppState) -> bool {
        viewer_channel_bits(s, CHANNEL).is_some_and(|b| b & u64::from(MANAGE) != 0)
    }

    /// Whether "remove for everyone" is offered on a stored message of `author`.
    fn offered_on(s: &AppState, author: UserId) -> bool {
        may_remove_for_everyone(
            author == ME,
            true,
            bits_over_message(s, CHANNEL, Some(author)),
        )
    }

    fn offered(s: &AppState) -> bool {
        offered_on(s, AUTHOR)
    }

    #[test]
    fn a_moderator_above_the_author_is_offered_the_removal() {
        assert!(offered(&world(&[MODS], &[HELPERS])));
        assert!(offered(&world(&[MODS], &[])));
        // The highest role held counts, on both sides.
        assert!(offered(&world(&[HELPERS, MODS], &[HELPERS])));
        assert!(offered(&world(&[MODS, SENIORS], &[MODS, HELPERS])));
    }

    #[test]
    fn a_moderator_of_equal_rank_or_below_the_author_is_not_offered_it() {
        for theirs in [&[MODS][..], &[PEERS], &[SENIORS], &[HELPERS, SENIORS]] {
            let s = world(&[MODS], theirs);
            assert!(holds(&s), "the permission is held; the rank refuses");
            assert!(!offered(&s), "{theirs:?}");
        }
    }

    /// The instance's rank for someone who holds no role is 0, and nobody is below it: a channel's allow of the member,
    /// or of @everyone, gives the permission there and still no removal.
    #[test]
    fn a_member_with_a_channel_allow_and_no_role_is_not_offered_it() {
        for (kind, target) in [(1, ME.0), (0, EVERYONE)] {
            let mut s = world(&[], &[]);
            assert!(!holds(&s));
            allow_in_channel(&mut s, kind, target);
            assert!(holds(&s), "the channel's allow gives the permission there");
            assert!(!offered(&s), "kind {kind}");
        }
        // With a role above the author's, the same allow is a removal.
        let mut s = world(&[HELPERS], &[]);
        assert!(!offered(&s));
        allow_in_channel(&mut s, 0, HELPERS);
        assert!(offered(&s));
        // And not on a peer's message.
        let mut s = world(&[HELPERS], &[HELPERS]);
        allow_in_channel(&mut s, 0, HELPERS);
        assert!(holds(&s) && !offered(&s));
    }

    /// The owner is above every role, and needs nobody's roles to be read.
    #[test]
    fn the_owner_is_offered_it_on_every_message_but_their_own() {
        let mut s = world(&[], &[SENIORS, ADMINS]);
        s.communities[0].owner = ME;
        assert!(offered(&s));
        // An author who is no longer a member.
        assert!(offered_on(&s, UserId([99; 16])));
        assert!(!offered_on(&s, ME));
        // Before anything but the server list is read, too.
        s.roles = Default::default();
        s.members.clear();
        assert!(offered(&s));
    }

    /// Nobody removes the owner's message, an administrator included.
    #[test]
    fn nobody_is_offered_it_on_the_owners_message() {
        for mine in [&[MODS][..], &[ADMINS], &[SENIORS, MODS]] {
            let s = world(mine, &[]);
            assert!(holds(&s));
            assert!(!offered_on(&s, OWNER), "{mine:?}");
        }
    }

    /// An administrator holds the permission in every channel and is ranked by their roles like anyone else, as on the
    /// instance.
    #[test]
    fn an_administrator_is_ranked_by_their_roles() {
        assert!(offered(&world(&[ADMINS], &[SENIORS])));
        assert!(!offered(&world(&[ADMINS], &[ADMINS])));
        let s = world(&[JUNIOR_ADMINS], &[HELPERS]);
        assert!(holds(&s) && !offered(&s));
        assert!(offered(&world(&[JUNIOR_ADMINS], &[])));
    }

    /// The instance ranks an author who is not a member 0, so a moderator with a role can remove what someone who left
    /// or was banned wrote, and one without a role cannot.
    #[test]
    fn an_author_who_left_is_below_every_role() {
        let gone = UserId([99; 16]);
        assert!(offered_on(&world(&[MODS], &[]), gone));
        let mut s = world(&[], &[]);
        allow_in_channel(&mut s, 1, ME.0);
        assert!(holds(&s) && !offered_on(&s, gone));
    }

    /// Without what decides the rank there is no offer: an author this client cannot name, an author's role with no row
    /// here, and a member list or access that is not read.
    #[test]
    fn it_is_not_offered_while_the_rank_cannot_be_decided() {
        let s = world(&[MODS], &[]);
        assert!(offered(&s));
        assert!(
            !may_remove_for_everyone(false, true, bits_over_message(&s, CHANNEL, None)),
            "no author"
        );
        assert!(
            !offered(&world(&[MODS], &[[77; 16]])),
            "a role with no row ranks just under the owner"
        );
        let mut unread = world(&[MODS], &[]);
        unread.members.remove(&COMMUNITY);
        assert!(!offered(&unread), "the member list is not read");
        let mut unread = world(&[MODS], &[]);
        unread.roles.access.remove(&COMMUNITY);
        assert!(!offered(&unread), "the access is not read");
    }

    /// Only `manage_messages` depends on the author: every other bit of the channel stays as the resolver gave it.
    #[test]
    fn the_rank_takes_nothing_but_manage_messages_from_the_bits() {
        let s = world(&[MODS], &[MODS]);
        let bits = viewer_channel_bits(&s, CHANNEL).unwrap();
        assert_eq!(
            bits_over_message(&s, CHANNEL, Some(AUTHOR)),
            Some(bits & !u64::from(MANAGE))
        );
        let s = world(&[MODS], &[]);
        assert_eq!(
            bits_over_message(&s, CHANNEL, Some(AUTHOR)),
            viewer_channel_bits(&s, CHANNEL)
        );
        // A channel that is not listed has no bits at all.
        assert_eq!(
            bits_over_message(&s, ChannelId([9; 16]), Some(AUTHOR)),
            None
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::sync::api::Api;
    use crate::sync::requests::SocketRequests;
    use crate::sync::requests::script::{Script, response, up};

    /// An [`Api`] whose socket is `script`'s (up), and that socket to answer on.
    fn scripted(script: &Arc<Script>) -> (Arc<Api>, Arc<SocketRequests>) {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let core = Arc::new(Mutex::new(
            ClientCore::open(Arc::new(Mutex::new(conn))).unwrap(),
        ));
        let auth = crate::auth::AuthToken::new("token");
        let http = crate::http::ReqwestHttp::new(
            url::Url::parse(crate::http::UNREACHABLE).unwrap(),
            auth.clone(),
        )
        .unwrap();
        let socket = up(script);
        let api = Api::new(http, socket.clone(), auth, core, Arc::new(|_: &str| {}));
        (Arc::new(api), socket)
    }

    const C: CommunityId = CommunityId([1; 16]);
    const U: UserId = UserId([2; 16]);

    fn path() -> String {
        format!("/v1/communities/{}/members/{}/timeout", C.hex(), U.hex())
    }

    /// builtin.ts:236-240: the caller's request id and absolute expiry are what is sent (Task 30 sends a remembered
    /// attempt's again), the request id as the idempotency key too; the answer must echo both.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn timeout_for_sends_the_given_request_and_expiry() {
        let script = Arc::new(Script::default());
        let (api, socket) = scripted(&script);
        let (request, expires) = ([7; 16], 1_900_000_000);
        let call =
            tokio::spawn(async move { send_timeout(&api, C, U, request, Some(expires)).await });
        let (id, idem) = script.request(0).await;
        let echo =
            Value::Array(vec![Value::Bytes(request.to_vec()), Value::Uint(expires)]).encode();
        assert_eq!(
            (script.method(0), script.route(0)),
            ("PUT".to_owned(), path())
        );
        assert_eq!(script.body(0), echo);
        assert_eq!(idem, Some(request.to_vec()));
        socket.on_response(&response(id, 200, &echo));
        assert_eq!(call.await.unwrap().unwrap(), Some(expires));
    }

    /// `expires: None` lifts the timeout: the DELETE route, with the caller's request id.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn timeout_for_none_clears() {
        let script = Arc::new(Script::default());
        let (api, socket) = scripted(&script);
        let request = [9; 16];
        let call = tokio::spawn(async move { send_timeout(&api, C, U, request, None).await });
        let (id, idem) = script.request(0).await;
        assert_eq!(
            (script.method(0), script.route(0)),
            ("DELETE".to_owned(), path())
        );
        assert_eq!(
            script.body(0),
            Value::Array(vec![Value::Bytes(request.to_vec())]).encode()
        );
        assert_eq!(idem, Some(request.to_vec()));
        socket.on_response(&response(id, 204, b""));
        assert_eq!(call.await.unwrap().unwrap(), None);
    }
}
