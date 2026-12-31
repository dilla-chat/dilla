//! The routes the sync engine calls, typed as routes.ts types them, with the pacing-free part of
//! `packages/client-core/src/http/client.ts` around them:
//!
//! - A socket route (the route table's `Socket` rows) goes only through [`SocketRequests`]; a route meter's 429 is
//!   waited out (Retry-After from the body, else 1 s, plus a jitter) for a budget of about 10 s unless the call opts out (`postMessage`).
//!   Every refusal reaches the caller decoded (`[code, detail, delay|null, ...extra]`, internal/server/errors.go). A 401
//!   there is the revocation of the connection's session and is never re-authenticated.
//! - An HTTP route (the rest) is retried as client.ts retries it: one re-authentication on a 401 (a new session from the
//!   device key: challenge, `session_sign`, `POST /sessions`), a 429 or 503 waited out (1 s: reqwest's answer carries no
//!   body here), and an idempotent call's network failure or 500 backed off `min(8 s, 500 ms * 2^(n-1)) + jitter`, at most
//!   five attempts. Only the status reaches the caller.
//! - Every refusal code is handed to the refusal hook: E_FACTOR_REQUIRED moves the client to its factor-setup state.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_core::client::ClientCore;
use zeroize::Zeroizing;

use crate::auth::AuthToken;
use crate::gateway::frames::Value;
use crate::http::ReqwestHttp;
use crate::http::fill_path;
use crate::http::routes::{self as r, NoBody, Raw};
use crate::seams::{Http, HttpError, Route};

use super::requests::{Answer, SocketRequests};
use super::value::{self, DecodeError, Page, arr, at_least, bin16, bin32, page, text, uint};

/// The store's client core, shared by the engine's lanes; every call runs on the blocking pool.
pub type CoreHandle = Arc<Mutex<ClientCore>>;

/// The core's lock is poisoned: a call panicked while it held the core, which may be left inconsistent. Nothing uses
/// it again; the client stops ([`crate::state::AccountPhase::Failed`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("E_CORE_POISONED: the local store's core panicked and is no longer used")]
pub struct CorePoisoned;

/// Runs `f` on the core off the async workers (MLS and SQLCipher work can take a while). A poisoned core is never
/// used: `f` is not run and the answer is [`CorePoisoned`], also when `f` itself panics (which poisons it).
pub async fn try_core<T: Send + 'static>(
    core: &CoreHandle,
    f: impl FnOnce(&mut ClientCore) -> T + Send + 'static,
) -> Result<T, CorePoisoned> {
    core_call(core, f).await.map_err(|_| CorePoisoned)
}

/// Why a core call did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CoreFailure {
    /// The lock is poisoned, or the call itself panicked.
    Poisoned,
    /// The runtime is shutting down (the client stops: `Client::stop`, Forget's close): the call never ran.
    Stopped,
}

async fn core_call<T: Send + 'static>(
    core: &CoreHandle,
    f: impl FnOnce(&mut ClientCore) -> T + Send + 'static,
) -> Result<T, CoreFailure> {
    let core = core.clone();
    core_outcome(
        tokio::task::spawn_blocking(move || {
            let mut guard = core.lock().map_err(|_| CorePoisoned)?;
            Ok(f(&mut guard))
        })
        .await,
    )
}

/// A blocking core call's outcome: a call cancelled by the runtime's shutdown is the client stopping, not a poisoned core
/// (review M1: Forget's close logged a false E_CORE_POISONED panic); a panic or a poisoned lock is.
pub(crate) fn core_outcome<T>(
    joined: Result<Result<T, CorePoisoned>, tokio::task::JoinError>,
) -> Result<T, CoreFailure> {
    match joined {
        Ok(Ok(v)) => Ok(v),
        Ok(Err(CorePoisoned)) => Err(CoreFailure::Poisoned),
        Err(e) if e.is_cancelled() => Err(CoreFailure::Stopped),
        Err(_) => Err(CoreFailure::Poisoned),
    }
}

/// [`try_core`] for the engine's jobs: a poisoned core ends the calling job (it unwinds; the engine reports itself
/// stopped from then on, see `Engine::stopped`) instead of running on a core a panic may have left inconsistent. A call
/// the runtime's shutdown cancelled ends the job quietly: it waits for the runtime to drop it.
pub async fn with_core<T: Send + 'static>(
    core: &CoreHandle,
    f: impl FnOnce(&mut ClientCore) -> T + Send + 'static,
) -> T {
    match core_call(core, f).await {
        Ok(v) => v,
        Err(CoreFailure::Stopped) => std::future::pending().await,
        Err(CoreFailure::Poisoned) => panic!("{CorePoisoned}"),
    }
}

/// http/errors.ts `DillaHttpError`: status 0 is a failure before any answer (E_NETWORK, E_OUTCOME_UNKNOWN).
#[derive(Clone, Debug, thiserror::Error)]
#[error("{code} ({status}){}", if detail.is_empty() { String::new() } else { format!(": {detail}") })]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub detail: String,
    pub retry_after_ms: Option<u64>,
    pub extra: Vec<Value>,
}

impl ApiError {
    /// How long the instance asked to be left alone.
    pub(crate) fn asked_wait(&self) -> Duration {
        Duration::from_millis(self.retry_after_ms.unwrap_or(0))
    }

    pub fn local(status: u16, code: &str, detail: &str) -> Self {
        Self {
            status,
            code: code.to_owned(),
            detail: detail.to_owned(),
            retry_after_ms: None,
            extra: Vec::new(),
        }
    }

    /// errors.ts `decodeErrorBody`: `[code, detail, delay|null, ...extra]`, else E_HTTP.
    pub fn from_body(status: u16, body: &[u8]) -> Self {
        let mut e = Self::local(status, "E_HTTP", "");
        let Ok(Value::Array(a)) = Value::decode(body) else {
            return e;
        };
        if a.len() < 3 {
            return e;
        }
        let code_ok = |c: &str| {
            c.len() > 2
                && c.len() <= 66
                && c.starts_with("E_")
                && c[2..]
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        };
        let (Some(code), Some(detail)) = (a[0].as_text(), a[1].as_text()) else {
            return e;
        };
        let delay = match &a[2] {
            Value::Null => None,
            Value::Uint(n) => Some(*n),
            _ => return e,
        };
        if !code_ok(code) {
            return e;
        }
        e.code = code.to_owned();
        e.detail = detail.to_owned();
        e.retry_after_ms = delay;
        e.extra = a[3..].to_vec();
        e
    }

    pub(crate) fn of_http(e: &HttpError) -> Self {
        match e {
            HttpError::Status {
                status,
                code,
                retry_after_ms,
                usage,
                ..
            } => {
                let mut e = Self::local(*status, code.as_deref().unwrap_or("E_HTTP"), "");
                e.retry_after_ms = *retry_after_ms;
                if let Some((used, quota)) = usage {
                    e.extra = vec![Value::Uint(*used), Value::Uint(*quota)];
                }
                e
            }
            HttpError::Transport(d) => Self::local(0, "E_NETWORK", d),
            HttpError::Decode(d) => Self::local(0, "E_DECODE", d),
            HttpError::Unanswered { code, detail } => Self::local(0, code, detail),
        }
    }

    /// `507 E_STORAGE_FULL`'s `[used, quota]` (an archive `PUT` over the account's archive quota, protocol/09 § Backups):
    /// both extra elements, as unsigned integers; `None` for any other refusal.
    pub fn storage_usage(&self) -> Option<(u64, u64)> {
        if self.code != "E_STORAGE_FULL" {
            return None;
        }
        match self.extra.as_slice() {
            [Value::Uint(used), Value::Uint(quota), ..] => Some((*used, *quota)),
            _ => None,
        }
    }

    fn decode(e: DecodeError) -> Self {
        Self::local(0, "E_DECODE", e.0)
    }

    pub fn is(&self, status: u16, code: &str) -> bool {
        self.status == status && self.code == code
    }
}

/// client.ts `RETRY`.
pub const RETRY_MAX_ATTEMPTS: u32 = 5;
const RETRY_BASE_MS: u64 = 500;
const RETRY_CAP_MS: u64 = 8_000;
const RETRY_JITTER_MS: u64 = 250;
/// session.ts `RENEW_MARGIN_S`.
pub const RENEW_MARGIN_S: u64 = 3600;

/// routes.ts `RowsPage` / `WelcomesPage`.
pub type RowsPage = Page;

/// `GET /v1/users/{id}/device-list`'s head.
pub struct DeviceListHead {
    pub version: u64,
    pub blob: Vec<u8>,
    pub raw: Vec<u8>,
}

/// routes.ts `GroupHealState`.
pub struct HealState {
    pub epoch: u64,
    pub next_seq: u64,
    pub generation: u64,
    pub needs_heal: bool,
}

/// What the client needs to know about a refusal right away (http client.ts `onRefusal`).
pub type RefusalHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Called when a session established again over HTTP meets an instance that fails the signer pin (final review I1): the
/// client stops its gateway and fails the account closed, as controller.ts `failInstanceSignerPin` does.
pub type PinRefusedHook = Arc<dyn Fn() + Send + Sync>;

/// Called when the instance refused this device's own proof as an HTTP call established its session again
/// ([`SessionError::Revoked`], [`SessionError::Deleted`]). No verdict yet: the client asks once more ([`crate::client::REVOKE_CONFIRM`]).
pub type DeviceRefusedHook = Arc<dyn Fn() + Send + Sync>;

/// The codes of a 401 to `POST /v1/devices/{id}/sessions` that are the instance's own word that this device may not sign
/// in again: it was removed, or its account was deleted. Any other 401 (a proxy's, a login page's, a code this client does
/// not know) says nothing about the device.
const DEVICE_REFUSED: [&str; 2] = ["E_UNAUTHENTICATED", ACCOUNT_DELETED];
const ACCOUNT_DELETED: &str = "E_ACCOUNT_DELETED";

pub(crate) fn device_refused(e: &HttpError) -> bool {
    DEVICE_REFUSED.iter().any(|code| e.is(401, code))
}

/// The instance refused this device's own proof ([`DEVICE_REFUSED`]).
struct DeviceRefused {
    /// It said that the account was deleted, which it says only to a device that proved its key.
    deleted: bool,
}

/// Why a session could not be established.
#[derive(Debug, Clone)]
pub enum SessionError {
    /// The store holds no ready identity (phase 2).
    NoIdentity,
    /// The instance refused this device's own proof ([`DEVICE_REFUSED`]), twice in a row; the stored session was cleared.
    /// A running client asks once more before it believes it ([`crate::client::REVOKE_CONFIRM`]).
    Revoked,
    /// As [`SessionError::Revoked`], and the instance said why: the account was deleted.
    Deleted,
    /// The answer's scope is not one this phase accepts (session.ts E_SESSION_SCOPE).
    Scope,
    /// The instance that issued the session, or refused one, is not the pinned one ([`Api::refuse_pin`]): final.
    OtherHost,
    /// The instance refuses this device and is of another generation than the one the device was last connected to: it was
    /// restored from a backup and does not know the device ([`Api::removal_stands`]). Final, and no removal.
    Restored,
    Api(ApiError),
    Core(String),
}

/// One instance's routes, over the device session in `auth`.
pub struct Api {
    http: ReqwestHttp,
    socket: Arc<SocketRequests>,
    auth: AuthToken,
    core: CoreHandle,
    on_refusal: RefusalHook,
    /// Set once by the client ([`Api::on_pin_refused`]).
    pin_refused: std::sync::OnceLock<PinRefusedHook>,
    /// Set once by the client ([`Api::on_device_refused`]).
    device_refused: std::sync::OnceLock<DeviceRefusedHook>,
    /// One session establishment at a time (session.ts `inflight`), with how the last one ended.
    establishing: tokio::sync::Mutex<Option<Established>>,
    /// How many establishments ended: a caller that waited sees by it that one did.
    established: std::sync::atomic::AtomicU64,
    #[cfg(any(test, feature = "testing"))]
    pub(crate) faults: Faults,
}

/// Tests and feature `testing`: what an instance may do to the requests of a sound's edit.
#[cfg(any(test, feature = "testing"))]
#[derive(Default)]
pub(crate) struct Faults {
    /// The statuses the next answers to an edit's `PUT` are replaced by, 0 for an answer that is lost. The instance has
    /// handled the request.
    pub(crate) edit_answers: Mutex<std::collections::VecDeque<u16>>,
    /// The user whose device-list history is held: a read of it (its head first, then the versions before) waits until
    /// it is not.
    pub(crate) held_history: tokio::sync::watch::Sender<Option<[u8; 16]>>,
    /// How many of these reads began, by user.
    pub(crate) history_reads: Mutex<std::collections::HashMap<[u8; 16], u32>>,
}

#[cfg(any(test, feature = "testing"))]
impl Faults {
    /// A read of `user`'s history begins: it is counted, and waits while it is held.
    pub(super) async fn history_read(&self, user: [u8; 16]) {
        let mut held = self.held_history.subscribe();
        *self.history_reads.lock().unwrap().entry(user).or_default() += 1;
        let _ = held.wait_for(|h| *h != Some(user)).await;
    }

    fn after<R: Route>(
        &self,
        answer: Result<R::Response, HttpError>,
    ) -> Result<R::Response, HttpError> {
        if R::PATH != <r::PutAssetEdit as Route>::PATH {
            return answer;
        }
        match self.edit_answers.lock().unwrap().pop_front() {
            None => answer,
            Some(0) => Err(HttpError::Transport("the answer was lost (test)".into())),
            Some(status) => Err(crate::http::refused(status, None)),
        }
    }
}

fn jitter(max: u64) -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::fill(&mut b);
    u64::from_le_bytes(b) % max.max(1)
}

/// The longest "ask again in" of the instance's that is waited out where it is met. A longer one is an answer to whoever
/// wants the session: they wait it out, or say so.
pub(crate) const SHORT_WAIT: Duration = Duration::from_secs(5);

/// The wait before a challenge is asked for again after the `attempt`th failed; `None`: no more. It is spread as every
/// wait for a session is, since a whole crowd can be asking.
fn challenge_wait(attempt: u32, e: &ApiError) -> Option<Duration> {
    let wait = match e.status {
        429 | 503 => Duration::from_secs(1),
        0 | 500 => Duration::from_millis(RETRY_CAP_MS.min(RETRY_BASE_MS << (attempt - 1))),
        _ => return None,
    };
    let again = attempt < RETRY_MAX_ATTEMPTS && e.asked_wait() <= SHORT_WAIT;
    again.then(|| super::requests::spread(wait.max(e.asked_wait())))
}

fn hex(b: &[u8]) -> String {
    crate::state::hex(b)
}

/// routes.ts `messageIdem`: SHA-256("dilla/message-idem/v1\0" || msg_id || body)[..16], so a send written again after a
/// lost socket or a restart is answered from the instance's replay record.
pub fn message_idem(msg_id: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let mut pre = Vec::with_capacity(22 + 16 + body.len());
    pre.extend_from_slice(b"dilla/message-idem/v1\0");
    pre.extend_from_slice(msg_id);
    pre.extend_from_slice(body);
    dilla_core::identity::sha256(&pre)[..16].to_vec()
}

impl Api {
    pub fn new(
        http: ReqwestHttp,
        socket: Arc<SocketRequests>,
        auth: AuthToken,
        core: CoreHandle,
        on_refusal: RefusalHook,
    ) -> Self {
        Self {
            http,
            socket,
            auth,
            core,
            on_refusal,
            pin_refused: std::sync::OnceLock::new(),
            device_refused: std::sync::OnceLock::new(),
            establishing: tokio::sync::Mutex::new(None),
            established: std::sync::atomic::AtomicU64::new(0),
            #[cfg(any(test, feature = "testing"))]
            faults: Faults::default(),
        }
    }

    /// What runs when a session established again over HTTP fails the instance signer pin (set once; a later call is
    /// ignored).
    pub fn on_pin_refused(&self, hook: PinRefusedHook) {
        let _ = self.pin_refused.set(hook);
    }

    /// What runs when the instance refuses this device to an HTTP call (set once; a later call is ignored).
    pub fn on_device_refused(&self, hook: DeviceRefusedHook) {
        let _ = self.device_refused.set(hook);
    }

    /// The host is not the pinned instance: nothing more is sent to it ([`AuthToken::close`]), and the next start does not
    /// send it the stored session.
    pub(crate) fn close(&self) {
        self.auth.close();
        self.forget_session();
    }

    /// The session goes, the shared token and the stored one.
    pub(crate) fn forget_session(&self) {
        self.auth.clear();
        let core = self.core.clone();
        tokio::spawn(async move {
            let _ = try_core(&core, |c| c.session_clear()).await;
        });
    }

    /// controller.ts `failInstanceSignerPin`, the HTTP half: the session goes and the host is asked nothing more
    /// ([`Api::close`]), the refusal is recorded, and the client is told, so it stops the gateway and fails the account
    /// closed. Answers the refusal to return.
    pub(crate) fn refuse_pin(&self, code: &str) -> ApiError {
        self.close();
        let refused = ApiError::local(
            0,
            code,
            "authenticated instance discovery does not match the pinned identity",
        );
        (self.on_refusal)(&refused.code);
        if let Some(hook) = self.pin_refused.get() {
            hook();
        }
        refused
    }

    pub fn socket(&self) -> &Arc<SocketRequests> {
        &self.socket
    }

    /// Unix seconds by the instance's clock, as its HTTP answers' `Date` headers said (Task 20: `sent_at`).
    pub fn server_now_s(&self) -> u64 {
        self.http.server_now_s()
    }

    /// How many seconds the instance's clock is ahead of this device's (negative: behind).
    pub fn server_ahead_s(&self) -> i64 {
        self.http.server_ahead_s()
    }

    /// Asks the instance for its time once more: any HTTP answer says it. For a device whose clock was set while it was
    /// connected, as the socket's answers say no time. Best effort, and at most five seconds.
    pub async fn read_server_clock(&self) {
        let read = self.http.call::<r::GetLimits>(&[], NoBody);
        let _ = tokio::time::timeout(Duration::from_secs(5), read).await;
    }

    /// Puts the instance's clock `ahead` seconds ahead of this device's.
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn set_server_ahead_s(&self, ahead: i64) {
        self.http.set_server_ahead_s(ahead);
    }

    /// Feature `testing`: [`ReqwestHttp::pin_server_ahead_s`].
    #[cfg(feature = "testing")]
    pub(crate) fn pin_server_ahead_s(&self, ahead: i64) {
        self.http.pin_server_ahead_s(ahead);
    }

    // ---- the transports ----

    /// One socket route: `R`'s table row names its path, method, accepted statuses and body bound.
    pub(crate) async fn socket_call<R: Route>(
        &self,
        args: &[&str],
        body: Option<Vec<u8>>,
        idem: Option<Vec<u8>>,
        retry429: bool,
    ) -> Result<Answer, ApiError> {
        self.socket_turns::<R>(args, body, idem, retry429, &mut false)
            .await
    }

    /// [`Self::socket_call`] of a mutation whose caller must know whether it may have landed. The socket layer writes a lost
    /// request again by itself, so a 429 may answer a second write of one that landed. Once a turn ended in a 429, a next
    /// turn that is never written is therefore `E_OUTCOME_UNKNOWN` here, and not the `E_NETWORK` that says "never sent".
    pub(crate) async fn socket_mutation<R: Route>(
        &self,
        args: &[&str],
        body: Option<Vec<u8>>,
    ) -> Result<Answer, ApiError> {
        let mut waited = false;
        let answer = self.socket_turns::<R>(args, body, None, true, &mut waited);
        answer.await.map_err(|mut e| {
            if waited && e.is(0, "E_NETWORK") {
                e.code = "E_OUTCOME_UNKNOWN".into();
            }
            e
        })
    }

    /// The turns of one socket route; `waited` says that a turn was answered 429 and waited out.
    async fn socket_turns<R: Route>(
        &self,
        args: &[&str],
        body: Option<Vec<u8>>,
        idem: Option<Vec<u8>>,
        retry429: bool,
        waited: &mut bool,
    ) -> Result<Answer, ApiError> {
        let entry = r::lookup(&R::METHOD, R::PATH)
            .ok_or_else(|| ApiError::local(0, "E_ROUTE", "the route is not in the table"))?;
        let route = fill_path(entry.path, args).map_err(|e| ApiError::of_http(&e))?;
        let method: &'static str = match R::METHOD {
            http::Method::GET => "GET",
            http::Method::POST => "POST",
            http::Method::PUT => "PUT",
            http::Method::PATCH => "PATCH",
            http::Method::DELETE => "DELETE",
            _ => return Err(ApiError::local(0, "E_ROUTE", "unsupported method")),
        };
        let idem = if method == "GET" {
            None
        } else {
            match idem.or_else(super::requests::random_idem) {
                Some(idem) => Some(idem),
                None => {
                    return Err(ApiError::local(
                        0,
                        "E_RANDOM",
                        "no OS randomness for an idempotency key",
                    ));
                }
            }
        };
        // One zeroizing path end to end (a body may carry a step-up token): the caller's buffer moves in, and every retry's
        // copy is a zeroizing one too.
        let body = Zeroizing::new(body.unwrap_or_default());
        let started = tokio::time::Instant::now();
        loop {
            let answer = self
                .socket
                .request_route(
                    method,
                    // The pattern without its query group: the diagnostics record only a path of literals and `{name}`s.
                    Some(format!(
                        "{method} {}",
                        entry.path.split('?').next().unwrap_or("")
                    )),
                    route.clone(),
                    body.clone(),
                    idem.clone(),
                )
                .await?;
            if entry.accepts(answer.status) {
                if let Some(cap) = entry.max_body
                    && answer.body.len() as u64 > cap
                {
                    return Err(ApiError::local(
                        answer.status,
                        "E_BODY_TOO_LARGE",
                        "the response body is too large",
                    ));
                }
                return Ok(answer);
            }
            let error = ApiError::from_body(answer.status, &answer.body);
            if error.status == 429
                && retry429
                && let Some(wait) = super::requests::rate_limit_wait(
                    error.retry_after_ms,
                    started.elapsed(),
                    !*waited,
                )
            {
                *waited = true;
                tokio::time::sleep(wait).await;
                continue;
            }
            (self.on_refusal)(&error.code);
            return Err(error);
        }
    }

    /// One HTTP route with client.ts's retries and its one re-authentication.
    pub(crate) async fn http_call<R: Route>(
        &self,
        args: &[&str],
        req: R::Request,
        idempotent: bool,
    ) -> Result<R::Response, ApiError>
    where
        R::Request: Clone,
    {
        self.http_call_bounded::<R>(args, req, idempotent, None, &[], true)
            .await
    }

    /// [`Self::http_call`] with request headers of the caller's, and with a 429 handed back at once (with its
    /// `retry_after_ms`) instead of waited out: an account section's compare-and-swap PUT, whose own daily budget the
    /// sync engine waits out on its tick (protocol/09 § Backups), never in a retry loop here.
    pub(crate) async fn http_call_with_headers<R: Route>(
        &self,
        args: &[&str],
        req: R::Request,
        idempotent: bool,
        headers: &[(&'static str, String)],
    ) -> Result<R::Response, ApiError>
    where
        R::Request: Clone,
    {
        self.http_call_bounded::<R>(args, req, idempotent, None, headers, false)
            .await
    }

    /// [`Self::http_call`] with an optional per-call success body bound (client.ts `maxBodyBytes`), request headers, and
    /// whether a 429 is waited out (`retry429`).
    async fn http_call_bounded<R: Route>(
        &self,
        args: &[&str],
        req: R::Request,
        idempotent: bool,
        cap: Option<u64>,
        headers: &[(&'static str, String)],
        retry429: bool,
    ) -> Result<R::Response, ApiError>
    where
        R::Request: Clone,
    {
        let route = crate::http::fill_path(R::PATH, args).unwrap_or_else(|_| R::PATH.to_owned());
        self.socket.permits(R::METHOD.as_str(), &route)?;
        let auth = r::lookup(&R::METHOD, R::PATH).is_some_and(|e| e.auth);
        let mut reauthenticated = false;
        for attempt in 1..=RETRY_MAX_ATTEMPTS {
            let answer = match cap {
                Some(cap) => self.http.call_capped::<R>(args, req.clone(), cap).await,
                None if headers.is_empty() => self.http.call::<R>(args, req.clone()).await,
                None => {
                    self.http
                        .call_with_headers::<R>(args, req.clone(), headers)
                        .await
                }
            };
            #[cfg(any(test, feature = "testing"))]
            let answer = self.faults.after::<R>(answer);
            let error = match answer {
                Ok(v) => return Ok(v),
                Err(e) => ApiError::of_http(&e),
            };
            if error.status == 401 && auth && !reauthenticated {
                reauthenticated = true;
                match self.establish_held().await {
                    Ok(Ok(())) if attempt < RETRY_MAX_ATTEMPTS => continue,
                    Ok(Err(PinFailed::Unread(refused) | PinFailed::Refused(refused))) => {
                        if refused.status != 0 {
                            (self.on_refusal)(&refused.code);
                        }
                        return Err(refused);
                    }
                    Err(SessionError::Revoked | SessionError::Deleted) => {
                        if let Some(hook) = self.device_refused.get() {
                            hook();
                        }
                    }
                    Ok(Ok(())) | Err(_) => {}
                }
            }
            if ((error.status == 429 && retry429) || error.status == 503)
                && attempt < RETRY_MAX_ATTEMPTS
            {
                tokio::time::sleep(Duration::from_millis(1000)).await;
                continue;
            }
            if idempotent
                && !self.auth.is_closed()
                && (error.status == 0 || error.status == 500)
                && attempt < RETRY_MAX_ATTEMPTS
            {
                let wait =
                    RETRY_CAP_MS.min(RETRY_BASE_MS << (attempt - 1)) + jitter(RETRY_JITTER_MS);
                tokio::time::sleep(Duration::from_millis(wait)).await;
                continue;
            }
            if error.status != 0 {
                (self.on_refusal)(&error.code);
            }
            return Err(error);
        }
        unreachable!("the loop returns on its last attempt")
    }

    // ---- the Wave 1 areas' routes (Task 12: blobs and GIFs) ----

    /// One HTTP row of the route table for an area feature, with [`Self::http_call`]'s retries and re-authentication.
    pub(crate) async fn http_route<R: Route>(
        &self,
        args: &[&str],
        req: R::Request,
        idempotent: bool,
    ) -> Result<R::Response, ApiError>
    where
        R::Request: Clone,
    {
        self.http_call::<R>(args, req, idempotent).await
    }

    /// [`Self::http_route`] with a success body bound of the caller's (routes.ts `getBlob(.., size + 16)`, `gifMedia`):
    /// a longer body is `E_BODY_TOO_LARGE`, refused before the rest is read.
    pub(crate) async fn http_route_capped<R: Route>(
        &self,
        args: &[&str],
        req: R::Request,
        idempotent: bool,
        cap: u64,
    ) -> Result<R::Response, ApiError>
    where
        R::Request: Clone,
    {
        self.http_call_bounded::<R>(args, req, idempotent, Some(cap), &[], true)
            .await
    }

    /// One gateway row of the route table for an area feature: the accepted answer's status and body.
    pub(crate) async fn socket_route<R: Route>(
        &self,
        args: &[&str],
        body: Option<Vec<u8>>,
    ) -> Result<(u16, Vec<u8>), ApiError> {
        let answer = self.socket_call::<R>(args, body, None, true).await?;
        Ok((answer.status, answer.body))
    }

    // ---- the device session (session.ts) ----

    /// session.ts `ensure`: a stored session that is not within an hour of either expiry is used as it is; otherwise a
    /// new one is established.
    pub async fn ensure_session(&self, now_s: u64) -> Result<(), SessionError> {
        let stored = with_core(&self.core, |c| c.session())
            .await
            .map_err(|e| SessionError::Core(e.to_string()))?;
        if let Some((token, expires, idle)) = decode_session(&stored)
            && expires.saturating_sub(now_s) > RENEW_MARGIN_S
            && idle.saturating_sub(now_s) > RENEW_MARGIN_S
        {
            self.auth.set(token.as_str());
            return Ok(());
        }
        self.establish().await
    }

    /// A new session for this device, over an instance that is the pinned one ([`Api::establish_held`]).
    pub async fn establish(&self) -> Result<(), SessionError> {
        self.establish_held().await?.map_err(|e| match e {
            PinFailed::Unread(e) => SessionError::Api(e),
            PinFailed::Refused(_) => SessionError::OtherHost,
        })
    }

    /// session.ts `establish`: challenge, sign with the device key (purpose 0), `POST /sessions`; a refusal of the device
    /// ([`DEVICE_REFUSED`]) is tried once more, and a second one clears the stored session (the device was revoked). Every
    /// other failure keeps it.
    ///
    /// Then, before anybody else can use the new session, the instance document is read over it and held to the pin
    /// (controller.ts `reauthenticate` → `checkInstanceSignerPin`, review HL m2). Until that has passed the token is
    /// neither shared nor stored: whoever answers at the address could else leave this one read hanging, or refuse it, and
    /// be sent whatever the app asks meanwhile. The inner answer is the check's: when it did not pass no session is held. A
    /// refused pin closes too ([`Api::refuse_pin`]).
    ///
    /// A caller that comes while this runs waits, and what comes of it is its answer as well: many calls are refused
    /// together, and behind a check that hangs each would else wait for all before it.
    async fn establish_held(&self) -> Established {
        use std::sync::atomic::Ordering::SeqCst;
        let before = self.established.load(SeqCst);
        let mut last = self.establishing.lock().await;
        if self.established.load(SeqCst) != before
            && let Some(outcome) = &*last
        {
            return outcome.clone();
        }
        let outcome = self.establish_once().await;
        *last = Some(outcome.clone());
        self.established.fetch_add(1, SeqCst);
        outcome
    }

    /// [`Api::establish_held`], for the one caller that holds the lock.
    async fn establish_once(&self) -> Established {
        if self.auth.is_closed() {
            let closed = ApiError::local(0, "E_CORE_STATE", "the host is not the pinned instance");
            return Ok(Err(PinFailed::Refused(closed)));
        }
        let identity = with_core(&self.core, |c| c.identity())
            .await
            .map_err(|e| SessionError::Core(e.to_string()))?;
        let id = Identity::decode(&identity).ok_or(SessionError::NoIdentity)?;
        let (Some(device), 2) = (id.device_id, id.phase) else {
            return Err(SessionError::NoIdentity);
        };
        let mut result = self.attempt_session(&device).await?;
        if result.is_err() {
            result = self.attempt_session(&device).await?;
        }
        let answer = match result {
            Ok(answer) => answer,
            Err(DeviceRefused { deleted }) => {
                let _ = with_core(&self.core, |c| c.session_clear()).await;
                self.auth.clear();
                return Err(match deleted {
                    true => SessionError::Deleted,
                    false => SessionError::Revoked,
                });
            }
        };
        // session.ts: past the publication of the own list only scope 0 is accepted; before it, a pending session too.
        let accepted: &[u8] = if id.list_published { &[0] } else { &[0, 1] };
        if !accepted.contains(&answer.scope) {
            return Err(SessionError::Scope);
        }
        let token = answer.token.clone();
        let over = self.http.over(AuthToken::new(token.as_str()));
        if let Err(failed) = self.read_pinned(&over).await {
            self.auth.clear();
            return Ok(Err(failed));
        }
        let (expires, idle) = (answer.expires, answer.idle_expires);
        let stored = token.clone();
        with_core(&self.core, move |c| c.session_store(&stored, expires, idle))
            .await
            .map_err(|e| SessionError::Core(e.to_string()))?;
        self.auth.set(token.as_str());
        if self.auth.is_closed() {
            // Closed while this one was stored.
            self.forget_session();
        }
        Ok(Ok(()))
    }

    async fn attempt_session(
        &self,
        device: &[u8; 16],
    ) -> Result<Result<r::SessionAnswer, DeviceRefused>, SessionError> {
        let device_hex = hex(device);
        let nonce = self
            .challenge(&device_hex)
            .await
            .map_err(SessionError::Api)?
            .nonce;
        let body = with_core(&self.core, move |c| c.session_sign(&nonce, 0))
            .await
            .map_err(|e| SessionError::Core(e.to_string()))?;
        match self
            .http
            .call::<r::PostSession>(&[&device_hex], Raw(body))
            .await
        {
            Ok(answer) => Ok(Ok(answer)),
            Err(e) if device_refused(&e) => Ok(Err(DeviceRefused {
                deleted: e.is(401, ACCOUNT_DELETED),
            })),
            Err(e) => Err(SessionError::Api(ApiError::of_http(&e))),
        }
    }

    /// `POST /sessions/challenge`, retried as an idempotent call; it takes no bearer, so it never re-authenticates (and
    /// so never re-enters [`Api::establish`]).
    async fn challenge(&self, device_hex: &str) -> Result<r::ChallengeAnswer, ApiError> {
        for attempt in 1..=RETRY_MAX_ATTEMPTS {
            let error = match self
                .http
                .call::<r::PostChallenge>(&[device_hex], Raw::empty_list())
                .await
            {
                Ok(v) => return Ok(v),
                Err(e) => ApiError::of_http(&e),
            };
            match challenge_wait(attempt, &error) {
                Some(wait) => tokio::time::sleep(wait).await,
                None => return Err(error),
            }
        }
        unreachable!("the loop returns on its last attempt")
    }

    // ---- HTTP routes ----

    /// routes.ts `getInstance`: `[.., .., .., instance_id, generation, name, mode, methods, policy_version, .., external_sender_pub]`.
    pub async fn get_instance(&self) -> Result<InstanceInfo, ApiError> {
        let Raw(raw) = self.http_call::<r::GetInstance>(&[], NoBody, true).await?;
        self.decode_checked(&raw)
    }

    /// [`decode_instance`] of the document a pin check reads. One that does not decode leaves the instance unchecked, so
    /// the token goes: the next request that wants one gets a new session, which is held to the pin first
    /// ([`Api::establish`]). The stored session stays.
    fn decode_checked(&self, raw: &[u8]) -> Result<InstanceInfo, ApiError> {
        let instance = decode_instance(raw);
        if instance.is_err() {
            self.auth.clear();
        }
        instance
    }

    /// What must hold before a confirmed refusal of this device ([`SessionError::Revoked`], [`SessionError::Deleted`],
    /// [`SessionError::Scope`]) counts as its removal. The instance that refuses must be the pinned one, or the refusal says nothing about this account;
    /// and of the generation this device was last connected to: an instance restored from a backup refuses every device
    /// younger than the backup, though nobody removed it. An answer that says neither (a fault, no answer) is an error to
    /// ask again after. An instance that shows its document to its members only refuses this read as well: its generation
    /// is then the one its other answers name.
    pub(crate) async fn removal_stands(&self) -> Result<(), SessionError> {
        // The session it refused, or the one of a scope this client cannot use.
        self.auth.clear();
        let bare = self.http.over(AuthToken::anonymous());
        let generation = match self.read_pinned(&bare).await {
            Ok(instance) => Some(instance.generation),
            Err(PinFailed::Unread(e))
                if e.status == 401 && DEVICE_REFUSED.contains(&e.code.as_str()) =>
            {
                self.http.server_generation()
            }
            Err(PinFailed::Unread(e)) => return Err(SessionError::Api(e)),
            Err(PinFailed::Refused(_)) => return Err(SessionError::OtherHost),
        };
        let last = with_core(&self.core, |c| c.instance_generation())
            .await
            .map_err(|e| SessionError::Core(e.to_string()))?;
        match (last, generation) {
            (Some(last), Some(now)) if last != now => Err(SessionError::Restored),
            _ => Ok(()),
        }
    }

    /// The instance document, read `over` once and straight (no retry and no second re-establish), with its signer key held to
    /// the pin ([`pin_after_establish`]). A refused pin closes ([`Api::refuse_pin`]): the client stops its gateway and
    /// fails the account.
    async fn read_pinned(&self, over: &ReqwestHttp) -> Result<InstanceInfo, PinFailed> {
        let read = match over.call::<r::GetInstance>(&[], NoBody).await {
            Ok(Raw(raw)) => decode_instance(&raw),
            Err(e) => Err(ApiError::of_http(&e)),
        };
        let pinned = match &read {
            Ok(instance) => {
                let (id, key) = (instance.instance_id, instance.external_sender_pub);
                Some(
                    with_core(&self.core, move |c| c.instance_signer_key_pin(&id, &key))
                        .await
                        .map_err(|e| e.code.to_string()),
                )
            }
            Err(_) => None,
        };
        match pin_after_establish(read.as_ref().map(|_| ()), pinned) {
            // The read's own refusal as it came (its status kept).
            PinAfter::Go => read.map_err(PinFailed::Unread),
            PinAfter::Fail(code) => {
                Err(PinFailed::Unread(read.err().unwrap_or_else(|| {
                    ApiError::local(0, &code, "the instance signer pin")
                })))
            }
            PinAfter::Refuse(code) => Err(PinFailed::Refused(self.refuse_pin(&code))),
        }
    }

    /// routes.ts `getDeviceList`: `None` on the instance's 404. Another's (a proxy's) says nothing about the list.
    pub async fn get_device_list(
        &self,
        user: &[u8; 16],
    ) -> Result<Option<DeviceListHead>, ApiError> {
        #[cfg(feature = "testing")]
        if let Some(e) = super::trust::faults::device_list_read(&self.core, user).await {
            return if e.is(404, "E_NOT_FOUND") {
                Ok(None)
            } else {
                Err(e)
            };
        }
        let reply = self
            .http_call::<r::GetDeviceList>(&[&hex(user)], NoBody, true)
            .await?;
        if reply.status == 404 {
            let refusal = ApiError::from_body(404, &reply.body);
            return if refusal.is(404, "E_NOT_FOUND") {
                Ok(None)
            } else {
                Err(refusal)
            };
        }
        let v = value::decode(&reply.body).map_err(ApiError::decode)?;
        let a = at_least(&v, 2).map_err(ApiError::decode)?;
        Ok(Some(DeviceListHead {
            version: uint(&a[0]).map_err(ApiError::decode)?,
            blob: value::bytes(&a[1]).map_err(ApiError::decode)?,
            raw: reply.body,
        }))
    }

    /// routes.ts `getDeviceListHistory`: at most 64 rows after `after`.
    pub async fn get_device_list_history(
        &self,
        user: &[u8; 16],
        after: u64,
    ) -> Result<(Vec<u8>, Vec<Value>), ApiError> {
        let Raw(raw) = self
            .http_call::<r::GetDeviceListHistory>(&[&hex(user), &after.to_string()], NoBody, true)
            .await?;
        let rows = match value::decode(&raw).map_err(ApiError::decode)? {
            Value::Array(rows) if rows.len() <= 64 => rows,
            _ => return Err(ApiError::decode(DecodeError("device-list history page"))),
        };
        Ok((raw, rows))
    }

    // ---- wire 8: the community asset references and the assets group ----
    // The reference list and the assets group id are socket routes, as every list the app reads with its socket up; the
    // asset bodies and their confirm and delete stay on HTTP, as the channel blob routes do.

    /// routes.ts `getAssetsGroup`: the community's assets group, `None` while it has none.
    pub async fn get_assets_group(
        &self,
        community: &[u8; 16],
    ) -> Result<Option<[u8; 16]>, ApiError> {
        let raw = self
            .socket_call::<r::GetAssetsGroup>(&[&hex(community)], None, None, true)
            .await?
            .body;
        let v = value::decode(&raw).map_err(ApiError::decode)?;
        let a = arr(&v, 1).map_err(ApiError::decode)?;
        value::opt(&a[0], bin16).map_err(ApiError::decode)
    }

    /// routes.ts `listAssets`: the raw reference list of kind 0, for the core's `asset_refs_ingest`.
    pub async fn list_assets(&self, community: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::ListAssets>(&[&hex(community)], None, None, true)
            .await?
            .body)
    }

    /// The raw list of the sounds' edits, for the core's `asset_edits_ingest`. An instance older than the route answers
    /// `404` with no error body (`E_HTTP`).
    pub async fn list_asset_edits(&self, community: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::ListAssetEdits>(&[&hex(community)], None, None, true)
            .await?
            .body)
    }

    /// Stores `body`, `[base_rev, sealed]`, as the newest edit of the sound `blob`: its `rev`. `409` when `base_rev` is
    /// not the newest, which a request sent again after its answer was lost gets for its own edit.
    pub async fn put_asset_edit(
        &self,
        community: &[u8; 16],
        blob: &[u8; 32],
        body: Vec<u8>,
    ) -> Result<u64, ApiError> {
        let Raw(raw) = self
            .http_call::<r::PutAssetEdit>(&[&hex(community), &hex(blob)], Raw(body), true)
            .await?;
        let v = value::decode(&raw).map_err(ApiError::decode)?;
        let a = arr(&v, 1).map_err(ApiError::decode)?;
        uint(&a[0]).map_err(ApiError::decode)
    }

    /// routes.ts `putAsset`: the sealed sound under its `blob_id`, as a pending reference of kind 0.
    pub async fn put_asset(
        &self,
        community: &[u8; 16],
        blob: &[u8; 32],
        stored: Vec<u8>,
    ) -> Result<(), ApiError> {
        self.http_call::<r::PutAsset>(&[&hex(community), &hex(blob)], Raw(stored), true)
            .await
            .map(|_| ())
    }

    /// routes.ts `confirmAsset`.
    pub async fn confirm_asset(
        &self,
        community: &[u8; 16],
        blob: &[u8; 32],
    ) -> Result<(), ApiError> {
        self.http_call::<r::ConfirmAsset>(&[&hex(community), &hex(blob)], NoBody, true)
            .await
    }

    /// routes.ts `getAsset(.., cap)`: the stored bytes, `None` on 404; a body over `cap` is refused unread.
    pub async fn get_asset(
        &self,
        community: &[u8; 16],
        blob: &[u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let reply = self
            .http_call_bounded::<r::GetAsset>(
                &[&hex(community), &hex(blob)],
                NoBody,
                true,
                Some(cap),
                &[],
                true,
            )
            .await?;
        Ok((reply.status == 200).then_some(reply.body))
    }

    /// routes.ts `deleteAsset`: `204` also when the reference is already gone.
    pub async fn delete_asset(
        &self,
        community: &[u8; 16],
        blob: &[u8; 32],
    ) -> Result<(), ApiError> {
        self.http_call::<r::DeleteAsset>(&[&hex(community), &hex(blob)], NoBody, true)
            .await
    }

    // ---- wire 9: server icons (kind 1) and profile pictures (protocol/09 § Profile pictures) ----

    /// routes.ts `listIcons`: the raw reference list of kind 1, for the core's `asset_refs_ingest`.
    pub async fn list_icons(&self, community: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::ListIcons>(&[&hex(community)], None, None, true)
            .await?
            .body)
    }

    /// routes.ts `listEmoji`: the raw reference list of kind 3 (custom emoji, wire 10), for the core's
    /// `asset_refs_ingest`.
    pub async fn list_emoji(&self, community: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::ListEmoji>(&[&hex(community)], None, None, true)
            .await?
            .body)
    }

    /// routes.ts `putIcon`: the sealed server icon under its `blob_id`, as a pending reference of kind 1.
    pub async fn put_icon(
        &self,
        community: &[u8; 16],
        blob: &[u8; 32],
        stored: Vec<u8>,
    ) -> Result<(), ApiError> {
        self.http_call::<r::PutIcon>(&[&hex(community), &hex(blob)], Raw(stored), true)
            .await
            .map(|_| ())
    }

    /// routes.ts `putEmoji`: the sealed custom emoji under its `blob_id`, as a pending reference of kind 3.
    pub async fn put_emoji(
        &self,
        community: &[u8; 16],
        blob: &[u8; 32],
        stored: Vec<u8>,
    ) -> Result<(), ApiError> {
        self.http_call::<r::PutEmoji>(&[&hex(community), &hex(blob)], Raw(stored), true)
            .await
            .map(|_| ())
    }

    /// routes.ts `putAvatar`: this account's sealed profile picture under its `blob_id`, as a pending reference.
    pub async fn put_avatar(&self, blob: &[u8; 32], stored: Vec<u8>) -> Result<(), ApiError> {
        self.http_call::<r::PutAvatar>(&[&hex(blob)], Raw(stored), true)
            .await
            .map(|_| ())
    }

    /// routes.ts `confirmAvatar`.
    pub async fn confirm_avatar(&self, blob: &[u8; 32]) -> Result<(), ApiError> {
        self.http_call::<r::ConfirmAvatar>(&[&hex(blob)], NoBody, true)
            .await
    }

    /// routes.ts `deleteAvatar`: `204` also when the reference is already gone.
    pub async fn delete_avatar(&self, blob: &[u8; 32]) -> Result<(), ApiError> {
        self.http_call::<r::DeleteAvatar>(&[&hex(blob)], NoBody, true)
            .await
    }

    /// routes.ts `listAvatar`: `user`'s raw reference list `[[blob_id, confirmed_ts, created_ts]]`, for the core's
    /// `avatar_refs_ingest`. A `404` (no picture, not visible to this account, or no such user: one body for all) is
    /// the empty list.
    pub async fn list_avatar(&self, user: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        let answer = self
            .socket_call::<r::ListAvatar>(&[&hex(user)], None, None, true)
            .await?;
        Ok(if answer.status == 404 {
            Value::Array(Vec::new()).encode()
        } else {
            answer.body
        })
    }

    /// routes.ts `getAvatar(.., cap)`: the stored picture of `user`, `None` on 404; a body over `cap` is refused unread.
    pub async fn get_avatar(
        &self,
        user: &[u8; 16],
        blob: &[u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let reply = self
            .http_call_bounded::<r::GetAvatar>(
                &[&hex(user), &hex(blob)],
                NoBody,
                true,
                Some(cap),
                &[],
                true,
            )
            .await?;
        Ok((reply.status == 200).then_some(reply.body))
    }

    /// `POST /v1/groups/{id}/message` of an upload the core built outside the outbox (an asset message, a sound play
    /// or stop): the raw answer `[seq, franking_tag, recv_ts]`. Its idempotency key is the body's own (the body names
    /// no message id), and a 429 comes back to the caller (`retry_after_ms`), never waited out here.
    pub async fn post_upload(&self, g: &[u8; 16], body: Vec<u8>) -> Result<Vec<u8>, ApiError> {
        let digest = dilla_core::identity::sha256(&body);
        let mut id = [0u8; 16];
        id.copy_from_slice(&digest[..16]);
        self.post_message(g, body, &id).await
    }

    // ---- socket routes ----

    pub async fn list_communities(&self) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::ListCommunities>(&[], None, None, true)
            .await?
            .body)
    }

    pub async fn list_channels(&self, community: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::ListChannels>(&[&hex(community)], None, None, true)
            .await?
            .body)
    }

    /// routes.ts `listMembers`: every page, as one list of raw pages.
    pub async fn list_members(&self, community: &[u8; 16]) -> Result<Vec<Vec<u8>>, ApiError> {
        let c = hex(community);
        let mut pages = Vec::new();
        let mut after: Option<[u8; 16]> = None;
        loop {
            let after_hex = after.map(|a| hex(&a));
            let args: Vec<&str> = match &after_hex {
                Some(a) => vec![c.as_str(), a.as_str()],
                None => vec![c.as_str()],
            };
            let body = self
                .socket_call::<r::ListMembers>(&args, None, None, true)
                .await?
                .body;
            let v = value::decode(&body).map_err(ApiError::decode)?;
            let rows = v
                .as_array()
                .ok_or_else(|| ApiError::decode(DecodeError("members")))?;
            let n = rows.len();
            let last = match rows.last() {
                Some(row) => Some(
                    bin16(&at_least(row, 1).map_err(ApiError::decode)?[0])
                        .map_err(ApiError::decode)?,
                ),
                None => None,
            };
            pages.push(body);
            if n < crate::state::members::MEMBERS_PAGE {
                return Ok(pages);
            }
            if let (Some(last), Some(prev)) = (last, after)
                && last <= prev
            {
                return Err(ApiError::decode(DecodeError(
                    "members page did not advance",
                )));
            }
            after = last;
        }
    }

    /// routes.ts `getChannel`'s text group: element 11 of the channel row.
    pub async fn get_channel_text_group(
        &self,
        channel: &[u8; 16],
    ) -> Result<Option<[u8; 16]>, ApiError> {
        let body = self
            .socket_call::<r::GetChannel>(&[&hex(channel)], None, None, true)
            .await?
            .body;
        let v = value::decode(&body).map_err(ApiError::decode)?;
        let a = at_least(&v, 12).map_err(ApiError::decode)?;
        value::opt(&a[11], bin16).map_err(ApiError::decode)
    }

    /// routes.ts `postGroup`: `[.., next_seq]`.
    pub async fn post_group(&self, body: Vec<u8>) -> Result<u64, ApiError> {
        let a = self
            .socket_call::<r::PostGroup>(&[], Some(body), None, true)
            .await?;
        let v = value::decode(&a.body).map_err(ApiError::decode)?;
        uint(&at_least(&v, 2).map_err(ApiError::decode)?[1]).map_err(ApiError::decode)
    }

    pub async fn get_group_info(&self, g: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::GetGroupInfo>(&[&hex(g)], None, None, true)
            .await?
            .body)
    }

    pub async fn get_group_tree(&self, g: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::GetGroupTree>(&[&hex(g)], None, None, true)
            .await?
            .body)
    }

    /// routes.ts `getGroupHealState`: `[epoch, next_seq, generation, need_from_seq, needs_heal]`.
    pub async fn get_group_heal_state(&self, g: &[u8; 16]) -> Result<HealState, ApiError> {
        let body = self
            .socket_call::<r::GetGroupHealState>(&[&hex(g)], None, None, true)
            .await?
            .body;
        let v = value::decode(&body).map_err(ApiError::decode)?;
        let a = arr(&v, 5).map_err(ApiError::decode)?;
        let needs = uint(&a[4]).map_err(ApiError::decode)?;
        if needs > 1 {
            return Err(ApiError::decode(DecodeError("needs_heal is 0 or 1")));
        }
        Ok(HealState {
            epoch: uint(&a[0]).map_err(ApiError::decode)?,
            next_seq: uint(&a[1]).map_err(ApiError::decode)?,
            generation: uint(&a[2]).map_err(ApiError::decode)?,
            needs_heal: needs == 1,
        })
    }

    /// routes.ts `postGroupHeal`: `[epoch, next_seq]`.
    pub async fn post_group_heal(
        &self,
        g: &[u8; 16],
        snapshot: Vec<u8>,
    ) -> Result<(u64, u64), ApiError> {
        let body = self
            .socket_call::<r::PostGroupHeal>(&[&hex(g)], Some(snapshot), None, true)
            .await?
            .body;
        seq_epoch(&body, 2)
    }

    pub async fn get_handshakes(
        &self,
        g: &[u8; 16],
        from: u64,
        limit: usize,
    ) -> Result<RowsPage, ApiError> {
        let body = self
            .socket_call::<r::GetHandshakes>(
                &[&hex(g), &from.to_string(), &limit.to_string()],
                None,
                None,
                true,
            )
            .await?
            .body;
        page(body).map_err(ApiError::decode)
    }

    pub async fn get_messages(
        &self,
        g: &[u8; 16],
        from: u64,
        limit: usize,
    ) -> Result<RowsPage, ApiError> {
        let body = self
            .socket_call::<r::GetMessages>(
                &[&hex(g), &from.to_string(), &limit.to_string()],
                None,
                None,
                true,
            )
            .await?
            .body;
        page(body).map_err(ApiError::decode)
    }

    pub async fn get_proposals(&self, g: &[u8; 16]) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::GetProposals>(&[&hex(g)], None, None, true)
            .await?
            .body)
    }

    /// routes.ts `postCommit`: `[seq, epoch]`.
    pub async fn post_commit(&self, g: &[u8; 16], body: Vec<u8>) -> Result<(u64, u64), ApiError> {
        let a = self
            .socket_call::<r::PostCommit>(&[&hex(g)], Some(body), None, true)
            .await?;
        seq_epoch(&a.body, 2)
    }

    /// routes.ts `postMessage`: the raw answer (the core's `send_confirm` reads it), idempotent per message and body, and
    /// a 429 handed back to the send lane (slow mode is the lane's to wait out).
    pub async fn post_message(
        &self,
        g: &[u8; 16],
        body: Vec<u8>,
        msg_id: &[u8; 16],
    ) -> Result<Vec<u8>, ApiError> {
        let idem = message_idem(msg_id, &body);
        let a = self
            .socket_call::<r::PostMessage>(&[&hex(g)], Some(body), Some(idem), false)
            .await?;
        let v = value::decode(&a.body).map_err(ApiError::decode)?;
        uint(&at_least(&v, 1).map_err(ApiError::decode)?[0]).map_err(ApiError::decode)?;
        Ok(a.body)
    }

    pub async fn post_cursor(&self, g: &[u8; 16], body: Vec<u8>) -> Result<(), ApiError> {
        self.socket_call::<r::PostCursor>(&[&hex(g)], Some(body), None, true)
            .await?;
        Ok(())
    }

    /// routes.ts `postResync`: `[seq, epoch]`.
    pub async fn post_resync(&self, g: &[u8; 16], body: Vec<u8>) -> Result<(u64, u64), ApiError> {
        let a = self
            .socket_call::<r::PostResync>(&[&hex(g)], Some(body), None, true)
            .await?;
        seq_epoch(&a.body, 2)
    }

    pub async fn get_welcomes(&self, after: u64) -> Result<RowsPage, ApiError> {
        let body = self
            .socket_call::<r::GetWelcomes>(&[&after.to_string()], None, None, true)
            .await?
            .body;
        page(body).map_err(ApiError::decode)
    }

    pub async fn delete_welcome(&self, id: u64) -> Result<(), ApiError> {
        self.socket_call::<r::DeleteWelcome>(&[&id.to_string()], None, None, true)
            .await?;
        Ok(())
    }

    // ---- account and devices (Task 16: Settings -> Profile and Devices) ----

    /// routes.ts `getAccountMe`: the raw `[user_id, username, display, kind, flags, presence, status, bio]`.
    pub async fn get_account_me(&self) -> Result<Vec<u8>, ApiError> {
        let Raw(raw) = self.http_call::<r::GetAccountMe>(&[], NoBody, true).await?;
        Ok(raw)
    }

    /// routes.ts `patchMe`: `[display|null, status_msg|null, bio|null]` -> 204.
    pub async fn patch_me(&self, body: Vec<u8>) -> Result<(), ApiError> {
        self.socket_call::<r::PatchMe>(&[], Some(body), None, true)
            .await?;
        Ok(())
    }

    /// routes.ts `setPresenceChoice`: `[choice]` (1 online, 2 idle, 3 dnd, 4 invisible) -> 204.
    pub async fn set_presence_choice(&self, choice: u8) -> Result<(), ApiError> {
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(1).uint(u64::from(choice));
        self.socket_call::<r::SetPresenceChoice>(&[], Some(e.into_vec()), None, true)
            .await?;
        Ok(())
    }

    /// routes.ts `listDevices`: the account's devices, raw.
    pub async fn list_devices(&self) -> Result<Vec<u8>, ApiError> {
        Ok(self
            .socket_call::<r::ListDevices>(&[], None, None, true)
            .await?
            .body)
    }

    /// routes.ts `patchDevice`: `[label|null]` -> 204.
    pub async fn patch_device(&self, device: &[u8; 16], body: Vec<u8>) -> Result<(), ApiError> {
        self.socket_call::<r::PatchDevice>(&[&hex(device)], Some(body), None, true)
            .await?;
        Ok(())
    }

    /// routes.ts `deleteDevice`: removes a device no signed list names (no recovery key).
    pub async fn delete_device(&self, device: &[u8; 16]) -> Result<(), ApiError> {
        self.socket_call::<r::DeleteDevice>(&[&hex(device)], None, None, true)
            .await?;
        Ok(())
    }

    /// routes.ts `getBackup`: `[object, created]`'s object, `None` on 404.
    pub async fn get_backup(&self, kind: u8) -> Result<Option<Vec<u8>>, ApiError> {
        let reply = self
            .http_call::<r::GetBackup>(&[&kind.to_string()], NoBody, true)
            .await?;
        if reply.status == 404 {
            return Ok(None);
        }
        let v = value::decode(&reply.body).map_err(ApiError::decode)?;
        let a = at_least(&v, 2).map_err(ApiError::decode)?;
        Ok(Some(value::bytes(&a[0]).map_err(ApiError::decode)?))
    }

    /// routes.ts `putBackup`: `[object]`.
    pub async fn put_backup(&self, kind: u8, object: &[u8]) -> Result<(), ApiError> {
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(1).bytes(object);
        self.http_call::<r::PutBackup>(&[&kind.to_string()], Raw(e.into_vec()), true)
            .await?;
        Ok(())
    }

    /// routes.ts `putDeviceList`: a 409 reaches the caller as [`ApiError::status`] 409 (a list race).
    pub async fn put_device_list(&self, user: &[u8; 16], body: Vec<u8>) -> Result<(), ApiError> {
        self.http_call::<r::PutDeviceList>(&[&hex(user)], Raw(body), false)
            .await
    }
}

fn seq_epoch(body: &[u8], n: usize) -> Result<(u64, u64), ApiError> {
    let v = value::decode(body).map_err(ApiError::decode)?;
    let a = at_least(&v, n).map_err(ApiError::decode)?;
    Ok((
        uint(&a[0]).map_err(ApiError::decode)?,
        uint(&a[1]).map_err(ApiError::decode)?,
    ))
}

/// routes.ts `Instance`, the part sync needs.
#[derive(Clone, Copy, Debug)]
pub struct InstanceInfo {
    pub instance_id: [u8; 16],
    /// Raised when the instance is restored from a backup.
    pub generation: u64,
    pub policy_version: u64,
    pub external_sender_pub: [u8; 32],
    pub features: crate::state::reports::Features,
}

/// core-port.ts `IdentityInfo`: `[phase, instance_id|null, user_id|null, device_id|null, username, list_published]`.
#[derive(Clone, Debug)]
pub struct Identity {
    pub phase: u8,
    pub instance_id: Option<[u8; 16]>,
    pub user_id: Option<[u8; 16]>,
    pub device_id: Option<[u8; 16]>,
    pub username: String,
    pub list_published: bool,
}

impl Identity {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        let v = value::decode(raw).ok()?;
        let a = arr(&v, 6).ok()?;
        let phase = uint(&a[0]).ok()?;
        if phase > 3 {
            return None;
        }
        Some(Self {
            phase: phase as u8,
            instance_id: value::opt(&a[1], bin16).ok()?,
            user_id: value::opt(&a[2], bin16).ok()?,
            device_id: value::opt(&a[3], bin16).ok()?,
            username: text(&a[4]).ok()?,
            list_published: uint(&a[5]).ok()? == 1,
        })
    }
}

/// core-port.ts `SessionRecord`: `[token, expires, idle_expires]` or null.
fn decode_session(raw: &[u8]) -> Option<(Zeroizing<String>, u64, u64)> {
    let v = value::decode(raw).ok()?;
    let a = arr(&v, 3).ok()?;
    Some((
        Zeroizing::new(text(&a[0]).ok()?),
        uint(&a[1]).ok()?,
        uint(&a[2]).ok()?,
    ))
}

/// How an establishment ended ([`Api::establish_held`]).
type Established = Result<Result<(), PinFailed>, SessionError>;

/// Why a new session is not used ([`Api::establish_held`]).
#[derive(Clone, Debug)]
enum PinFailed {
    /// The check could not run: nothing is known about the instance.
    Unread(ApiError),
    /// Another instance, or a changed key: closed.
    Refused(ApiError),
}

/// What a session established again comes to once held to the instance signer pin ([`pin_after_establish`]).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PinAfter {
    /// The pin holds: the call goes on.
    Go,
    /// The check could not run (the read failed or did not decode, a core error other than a pin refusal): this call fails
    /// with the code.
    Fail(String),
    /// The pin is refused (controller.ts `failInstanceSignerPin`, `E_CORE_STATE`): closed.
    Refuse(String),
}

/// controller.ts `checkInstanceSignerPin`'s verdict from the instance read (`Err`: its refusal) and, once read, the
/// core's pin check (`Err`: its code): a changed key or another instance (the core's `E_CORE_STATE` / `E_CORE_INPUT`)
/// refuse; anything else that failed rethrows, a document that does not decode (a login page's) included.
pub(crate) fn pin_after_establish(
    read: Result<(), &ApiError>,
    pinned: Option<Result<(), String>>,
) -> PinAfter {
    match (read, pinned) {
        (Err(e), _) => PinAfter::Fail(e.code.clone()),
        (Ok(()), Some(Ok(()))) => PinAfter::Go,
        (Ok(()), Some(Err(code))) if code == "E_CORE_STATE" || code == "E_CORE_INPUT" => {
            PinAfter::Refuse("E_CORE_STATE".into())
        }
        (Ok(()), Some(Err(code))) => PinAfter::Fail(code),
        (Ok(()), None) => PinAfter::Refuse("E_CORE_STATE".into()),
    }
}

/// routes.ts `getInstance`'s document: the instance id, the generation, the policy version and the external sender's key.
pub(crate) fn decode_instance(raw: &[u8]) -> Result<InstanceInfo, ApiError> {
    let v = value::decode(raw).map_err(ApiError::decode)?;
    let a = at_least(&v, 11).map_err(ApiError::decode)?;
    Ok(InstanceInfo {
        instance_id: bin16(&a[3]).map_err(ApiError::decode)?,
        generation: uint(&a[4]).map_err(ApiError::decode)?,
        policy_version: uint(&a[8]).map_err(ApiError::decode)?,
        external_sender_pub: bin32(&a[10]).map_err(ApiError::decode)?,
        features: crate::state::reports::Features::of(a.get(12)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Review HL m2 (controller.ts `reauthenticate` → `checkInstanceSignerPin`): a session established again over HTTP
    /// is held to the instance signer pin before the call goes on. A pin the core refuses (a changed key, another
    /// instance) refuses closed; a read that failed, a document that does not decode, or another core error fails the
    /// call (the web rethrows) without closing; a pin that holds lets it go on.
    #[test]
    fn a_reestablished_session_is_held_to_the_pin() {
        let network = ApiError::local(0, "E_NETWORK", "down");
        let garbled = ApiError::local(0, "E_DECODE", "a list");
        let held = |code: &str| Some(Err(code.to_owned()));
        assert_eq!(pin_after_establish(Ok(()), Some(Ok(()))), PinAfter::Go);
        assert_eq!(
            pin_after_establish(Ok(()), held("E_CORE_STATE")),
            PinAfter::Refuse("E_CORE_STATE".into())
        );
        assert_eq!(
            pin_after_establish(Ok(()), held("E_CORE_INPUT")),
            PinAfter::Refuse("E_CORE_STATE".into())
        );
        assert_eq!(
            pin_after_establish(Err(&garbled), None),
            PinAfter::Fail("E_DECODE".into())
        );
        assert_eq!(
            pin_after_establish(Err(&network), None),
            PinAfter::Fail("E_NETWORK".into())
        );
        assert_eq!(
            pin_after_establish(Ok(()), held("E_STORE")),
            PinAfter::Fail("E_STORE".into())
        );
    }

    #[test]
    fn error_bodies_decode_as_errors_ts() {
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(4)
            .text("E_COMMIT_INVALID")
            .text("stale")
            .uint(1500)
            .text("epoch");
        let err = ApiError::from_body(422, &e.into_vec());
        assert_eq!(
            (err.status, err.code.as_str(), err.detail.as_str()),
            (422, "E_COMMIT_INVALID", "stale")
        );
        assert_eq!(err.retry_after_ms, Some(1500));
        assert_eq!(err.extra, vec![Value::Text("epoch".into())]);
        // Anything else is E_HTTP with the status.
        assert_eq!(ApiError::from_body(500, b"\xff").code, "E_HTTP");
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(3).text("lower").text("").null();
        assert_eq!(ApiError::from_body(400, &e.into_vec()).code, "E_HTTP");
    }

    #[test]
    fn message_idem_is_the_ts_derivation() {
        // routes.ts messageIdem over msg id 0x01*16 and body "x": the first 16 bytes of SHA-256(domain || id || body).
        let mut pre = b"dilla/message-idem/v1\0".to_vec();
        pre.extend_from_slice(&[1; 16]);
        pre.push(b'x');
        assert_eq!(
            message_idem(&[1; 16], b"x"),
            dilla_core::identity::sha256(&pre)[..16].to_vec()
        );
        assert_eq!(message_idem(&[1; 16], b"x").len(), 16);
    }

    /// An [`Api`] over `script`'s socket (up), counting the refusals its hook is told of.
    fn scripted(
        script: &Arc<super::super::requests::script::Script>,
    ) -> (
        Arc<Api>,
        Arc<SocketRequests>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        scripted_at(script, crate::http::UNREACHABLE)
    }

    /// [`scripted`], its HTTP requests going to `base`.
    fn scripted_at(
        script: &Arc<super::super::requests::script::Script>,
        base: &str,
    ) -> (
        Arc<Api>,
        Arc<SocketRequests>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        scripted_on(script, base, Arc::new(Mutex::new(conn)))
    }

    /// [`scripted_at`] on the store `conn`.
    fn scripted_on(
        script: &Arc<super::super::requests::script::Script>,
        base: &str,
        conn: Arc<Mutex<rusqlite::Connection>>,
    ) -> (
        Arc<Api>,
        Arc<SocketRequests>,
        Arc<std::sync::atomic::AtomicUsize>,
    ) {
        let core = Arc::new(Mutex::new(ClientCore::open(conn).unwrap()));
        let auth = AuthToken::new("token");
        let http = ReqwestHttp::new(url::Url::parse(base).unwrap(), auth.clone()).unwrap();
        let socket = super::super::requests::script::up(script);
        let refused = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = refused.clone();
        let api = Api::new(
            http,
            socket.clone(),
            auth,
            core,
            Arc::new(move |_: &str| {
                count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            }),
        );
        (Arc::new(api), socket, refused)
    }

    /// Only the instance's own `E_NOT_FOUND` says that there is no such list: a proxy's 404 says nothing about it.
    #[tokio::test]
    async fn only_the_instances_404_says_there_is_no_list() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut own = dilla_core::cbor::Encoder::new();
        own.array(3).text("E_NOT_FOUND").text("").null();
        let bodies = [b"404 page not found".to_vec(), own.into_vec()];
        tokio::spawn(async move {
            for body in bodies {
                let (mut stream, _) = listener.accept().await.unwrap();
                let _ = stream.read(&mut [0; 4096]).await;
                let head = "HTTP/1.1 404 Not Found\r\nconnection: close\r\ncontent-length:";
                let head = format!("{head} {}\r\n\r\n", body.len());
                stream.write_all(head.as_bytes()).await.unwrap();
                stream.write_all(&body).await.unwrap();
            }
        });
        let script = Arc::new(super::super::requests::script::Script::default());
        let (api, ..) = scripted_at(&script, &base);
        let proxys = api.get_device_list(&[1; 16]).await.map(|l| l.is_none());
        assert_eq!(proxys.map_err(|e| e.status), Err(404));
        let own = api.get_device_list(&[1; 16]).await.map(|l| l.is_none());
        assert_eq!(own.map_err(|e| e.status), Ok(true));
    }

    /// Only the instance's own refusal says that a device was removed. A proxy's 401, a login page's, or another refusal
    /// of the instance's is a failed request: the stored session stays, and the caller tries again.
    #[tokio::test]
    async fn a_foreign_401_is_no_verdict() {
        use crate::client::tests::{challenge_answer, http_host, refusal, seeded_community_store};
        let own = || refusal("E_UNAUTHENTICATED");
        let page = || b"<html>Sign in to the network</html>".to_vec();
        let deleted = || refusal("E_ACCOUNT_DELETED");
        let other = || refusal("E_PASSKEY_UNKNOWN");
        // What each `POST /sessions` in turn answers, with a 401; and whether that is the instance's verdict.
        let cases = [
            (vec![page()], Err("E_HTTP")),
            (vec![Vec::new()], Err("E_HTTP")),
            (vec![other()], Err("E_PASSKEY_UNKNOWN")),
            (vec![own(), page()], Err("E_HTTP")),
            (vec![own(), other()], Err("E_PASSKEY_UNKNOWN")),
            (vec![deleted(), page()], Err("E_HTTP")),
            // The last word says whether the account was deleted.
            (vec![own(), own()], Ok(false)),
            (vec![deleted(), deleted()], Ok(true)),
            (vec![own(), deleted()], Ok(true)),
            (vec![deleted(), own()], Ok(false)),
        ];
        for (n, (bodies, verdict)) in cases.into_iter().enumerate() {
            let asked = bodies.len();
            let left = Arc::new(Mutex::new(bodies));
            let answers = left.clone();
            let base = http_host(move |r| {
                if r.path.ends_with("/challenge") {
                    return (201, challenge_answer());
                }
                let mut left = answers.lock().unwrap();
                assert!(!left.is_empty(), "case {n}: more than {asked} attempts");
                (401, left.remove(0))
            })
            .await;
            let script = Arc::new(super::super::requests::script::Script::default());
            let (store, _) = seeded_community_store();
            let (api, ..) = scripted_on(&script, base.as_str(), store);
            let session = || with_core(&api.core, |c| c.session().unwrap());
            with_core(&api.core, |c| c.session_store("stored", 1 << 40, 1 << 40))
                .await
                .unwrap();
            let stored = session().await;
            let refused = api.establish().await.expect_err("no session was issued");
            match verdict {
                Err(code) => {
                    assert!(
                        matches!(&refused, SessionError::Api(e) if e.is(401, code)),
                        "case {n}: {refused:?}"
                    );
                    assert_eq!(session().await, stored, "case {n}: the session is kept");
                    assert!(api.auth.is_set(), "case {n}");
                }
                Ok(gone) => {
                    match gone {
                        true => assert!(matches!(refused, SessionError::Deleted), "{refused:?}"),
                        false => assert!(matches!(refused, SessionError::Revoked), "{refused:?}"),
                    }
                    assert_ne!(session().await, stored, "the session is gone");
                    assert!(!api.auth.is_set());
                }
            }
            assert!(
                left.lock().unwrap().is_empty(),
                "case {n}: {asked} attempts"
            );
        }
    }

    /// While the read that checks the instance hangs, the new session is this read's alone. The calls that come meanwhile
    /// wait, and are never sent out over it; when the check then fails, no token is left anywhere, and that is their answer
    /// too: none waits for a check of its own.
    #[tokio::test]
    async fn an_unchecked_session_is_shared_with_nobody() {
        use crate::client::tests::{
            SILENT, challenge_answer, http_host, no_factor_owed, refusal, seeded_community_store,
            session_answer,
        };
        use crate::http::routes::GetFactors;
        let instance = Arc::new(Mutex::new((SILENT, Vec::new())));
        // Each request, and whether it carried a session.
        let asked = Arc::new(Mutex::new(Vec::new()));
        let arrived = Arc::new(tokio::sync::Notify::new());
        let (served, seen, news) = (instance.clone(), asked.clone(), arrived.clone());
        let base = http_host(move |r| {
            seen.lock().unwrap().push((r.path.clone(), r.bearer));
            news.notify_one();
            match r.path.as_str() {
                "/v1/instance" => served.lock().unwrap().clone(),
                "/v1/auth/factors" if r.bearer => (200, no_factor_owed()),
                "/v1/auth/factors" => (401, refusal("E_UNAUTHENTICATED")),
                p if p.ends_with("/challenge") => (201, challenge_answer()),
                _ => (201, session_answer()),
            }
        })
        .await;
        let script = Arc::new(super::super::requests::script::Script::default());
        let (store, _) = seeded_community_store();
        let (api, ..) = scripted_on(&script, base.as_str(), store);
        api.auth.clear();
        let call = || {
            let api = api.clone();
            tokio::spawn(async move {
                let call = api.http_call::<GetFactors>(&[], NoBody, true);
                call.await.map(|_| ()).map_err(|e| e.status)
            })
        };
        let count = |path: &str, bearer: bool| {
            let asked = asked.lock().unwrap();
            asked
                .iter()
                .filter(|(p, b)| p == path && *b == bearer)
                .count()
        };
        let reached = async |path: &str, bearer: bool, times: usize| {
            let there = async {
                while count(path, bearer) < times {
                    arrived.notified().await;
                }
            };
            let there = tokio::time::timeout(Duration::from_secs(20), there).await;
            there.unwrap_or_else(|_| panic!("{path} is asked for"));
        };
        let held = async || {
            let stored = with_core(&api.core, |c| c.session().unwrap()).await;
            api.auth.is_set() || stored != b"\xf6"
        };

        let first = call();
        reached("/v1/instance", true, 1).await;
        assert!(!held().await, "the session waits for its check");
        let waiting: Vec<_> = (0..4).map(|_| call()).collect();
        reached("/v1/auth/factors", false, 5).await;
        // It has its 401 and could go on now, if there were a session to go on with.
        for _ in 0..200 {
            tokio::task::yield_now().await;
        }
        assert!(waiting.iter().all(|c| !c.is_finished()), "they wait");
        assert_eq!(count("/v1/auth/factors", true), 0);

        // The document never comes. One time limit of a request ends them all.
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(31)).await;
        tokio::time::resume();
        assert!(first.await.unwrap().is_err());
        for call in waiting {
            let answer = tokio::time::timeout(Duration::from_secs(10), call).await;
            assert!(answer.expect("no second wait").unwrap().is_err());
        }
        assert!(!held().await, "no token is left");
        assert_eq!(count("/v1/instance", true), 1, "one check for them all");
        assert_eq!(
            count("/v1/auth/factors", true),
            0,
            "nothing went out over one"
        );
    }

    /// A crowd that asks for its challenges at once comes back spread out, and no sooner than the instance asked.
    #[test]
    fn a_challenge_is_asked_for_again_spread_out() {
        let failed = |status, asked: Option<u64>| {
            let mut e = ApiError::local(status, "E_BUSY", "");
            e.retry_after_ms = asked;
            e
        };
        for (e, attempt, least) in [
            (failed(429, None), 1, 1_000),
            (failed(503, Some(10)), 2, 1_000),
            (failed(429, Some(4_000)), 1, 4_000),
            (failed(500, None), 1, RETRY_BASE_MS),
            (failed(0, None), 2, RETRY_BASE_MS * 2),
        ] {
            let waits: std::collections::BTreeSet<_> = (0..200)
                .map(|_| challenge_wait(attempt, &e).expect("asked for again"))
                .collect();
            let least = Duration::from_millis(least);
            assert!(*waits.first().unwrap() >= least, "{e:?}");
            assert!(*waits.last().unwrap() <= least + least / 4, "{e:?}");
            assert!(waits.len() > 10, "{e:?}: {} different waits", waits.len());
        }
        // A long one is for whoever wants the session, and no refusal is asked about again here.
        assert_eq!(challenge_wait(1, &failed(429, Some(60_000))), None);
        assert_eq!(challenge_wait(1, &failed(401, None)), None);
        assert_eq!(challenge_wait(RETRY_MAX_ATTEMPTS, &failed(429, None)), None);
    }

    /// A session issued again is used only once the instance was read over it and is the pinned one. Whoever answers at
    /// its address could else refuse that one read and be sent everything else.
    #[tokio::test]
    async fn a_pin_that_could_not_be_read_keeps_no_session() {
        use crate::client::tests::{
            CUT, SILENT, challenge_answer, http_host, instance_document, no_factor_owed, refusal,
            seed_signer, seeded_community_store, session_answer,
        };
        use crate::http::routes::GetFactors;
        let document = || instance_document([1; 16], seed_signer());
        for (what, unread) in [
            ("a 503", (503, refusal("E_UNAVAILABLE"))),
            ("a 401", (401, refusal("E_UNAUTHENTICATED"))),
            ("no answer in time", (SILENT, Vec::new())),
            ("a cut body", (CUT, document())),
        ] {
            let silent = unread.0 == SILENT;
            let instance = Arc::new(Mutex::new(unread));
            let read = Arc::new(tokio::sync::Notify::new());
            // The factor reads that carried a session.
            let used = Arc::new(std::sync::atomic::AtomicU32::new(0));
            let (served, reading, over) = (instance.clone(), read.clone(), used.clone());
            let base = http_host(move |r| match r.path.as_str() {
                "/v1/instance" => {
                    reading.notify_one();
                    served.lock().unwrap().clone()
                }
                "/v1/auth/factors" if r.bearer => {
                    over.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    (200, no_factor_owed())
                }
                "/v1/auth/factors" => (401, refusal("E_UNAUTHENTICATED")),
                p if p.ends_with("/challenge") => (201, challenge_answer()),
                _ => (201, session_answer()),
            })
            .await;
            let script = Arc::new(super::super::requests::script::Script::default());
            let (store, _) = seeded_community_store();
            let (api, ..) = scripted_on(&script, base.as_str(), store);
            api.auth.clear();
            for _ in 0..2 {
                let calling = api.clone();
                let call = tokio::spawn(async move {
                    let call = calling.http_call::<GetFactors>(&[], NoBody, true);
                    call.await.map(|_| ()).map_err(|e| e.status)
                });
                if silent {
                    read.notified().await;
                    tokio::time::pause();
                    tokio::time::advance(Duration::from_secs(31)).await;
                    tokio::time::resume();
                }
                assert!(call.await.unwrap().is_err(), "{what}");
                assert!(!api.auth.is_set(), "{what}: no session is kept");
            }
            if !silent {
                // Nor is the one from before: a new one is only asked for when it is of no use any more.
                api.auth.set("an older session");
                assert!(api.establish().await.is_err(), "{what}");
                assert!(!api.auth.is_set(), "{what}: no older session is kept");
            }
            let used = || used.load(std::sync::atomic::Ordering::SeqCst);
            assert_eq!(used(), 0, "{what}: nothing went out over it");
            *instance.lock().unwrap() = (200, document());
            let call = api.http_call::<GetFactors>(&[], NoBody, true).await;
            assert!(call.is_ok(), "{what}: {:?}", call.err());
            assert_eq!(used(), 1);
        }
    }

    const GROUP: &str = "0123456789abcdef0123456789abcdef";

    async fn get(api: &Api, retry429: bool) -> Result<Answer, ApiError> {
        api.socket_call::<crate::http::routes::GetChannelCall>(&[GROUP], None, None, retry429)
            .await
    }

    /// The path the structure read takes: eight refusals of "wait 100 ms", then an answer, inside the budget.
    #[tokio::test(start_paused = true)]
    async fn socket_call_waits_out_eight_429s() {
        use super::super::requests::script::{Script, refusal, response};
        let script = Arc::new(Script::default());
        let (api, socket, refused) = scripted(&script);
        let call = tokio::spawn(async move { get(&api, true).await });
        for n in 0..8 {
            let (id, _) = script.request(n).await;
            socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(100))));
        }
        let (id, _) = script.request(8).await;
        socket.on_response(&response(id, 200, b"\x80"));
        assert_eq!(call.await.unwrap().expect("answered").status, 200);
        assert_eq!(refused.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    /// Callers refused together do not come back together.
    #[tokio::test(start_paused = true)]
    async fn socket_call_waits_differ_between_callers() {
        use super::super::requests::script::{Script, refusal, response};
        let script = Arc::new(Script::default());
        let (api, socket, _) = scripted(&script);
        let _calls: Vec<_> = (0..8)
            .map(|_| {
                let api = api.clone();
                tokio::spawn(async move { get(&api, true).await })
            })
            .collect();
        let mut ids = Vec::new();
        for n in 0..8 {
            ids.push(script.request(n).await.0);
        }
        for id in ids {
            socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(100))));
        }
        let mut steps = std::collections::BTreeSet::new();
        let mut seen = script.written();
        for ms in 1..=400u64 {
            tokio::time::advance(Duration::from_millis(1)).await;
            for _ in 0..16 {
                tokio::task::yield_now().await;
            }
            if script.written() != seen {
                seen = script.written();
                steps.insert(ms);
            }
        }
        assert_eq!(seen, 16, "every caller wrote again");
        assert!(steps.len() > 1, "all wrote again at {steps:?}");
    }

    /// A call that opts out of the retry gets the 429 at once, and the hook hears of it.
    #[tokio::test(start_paused = true)]
    async fn socket_call_without_retry429_returns_the_429_at_once() {
        use super::super::requests::script::{Script, refusal, response};
        let script = Arc::new(Script::default());
        let (api, socket, refused) = scripted(&script);
        let started = tokio::time::Instant::now();
        let call = tokio::spawn(async move { get(&api, false).await });
        let (id, _) = script.request(0).await;
        socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(100))));
        let error = call.await.unwrap().unwrap_err();
        assert!(error.is(429, "E_RATE_LIMITED"));
        assert_eq!(script.written(), 1);
        assert!(started.elapsed() < Duration::from_millis(50));
        assert_eq!(refused.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A 429 that stays: past the budget the refusal comes back and the hook is told once.
    #[tokio::test(start_paused = true)]
    async fn socket_call_gives_up_after_the_budget_and_tells_the_hook() {
        use super::super::requests::script::{Script, refusal, response};
        let script = Arc::new(Script::default());
        let (api, socket, refused) = scripted(&script);
        let started = tokio::time::Instant::now();
        let call = tokio::spawn(async move { get(&api, true).await });
        let mut n = 0;
        while !call.is_finished() {
            let (id, _) = script.request(n).await;
            socket.on_response(&response(id, 429, &refusal("E_RATE_LIMITED", Some(100))));
            n += 1;
            for _ in 0..16 {
                tokio::task::yield_now().await;
            }
        }
        assert!(call.await.unwrap().unwrap_err().is(429, "E_RATE_LIMITED"));
        let spent = started.elapsed();
        assert!(
            spent >= Duration::from_secs(5) && spent <= Duration::from_secs(11),
            "gave up after {spent:?}"
        );
        assert_eq!(refused.load(std::sync::atomic::Ordering::SeqCst), 1);
    }
}
