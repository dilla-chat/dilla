//! Signing in on a new device, as the web client's sign-in screen drives `packages/client-core/src/account/enrol.ts`:
//! a password login (or a passkey, or the instance's OIDC sign-in), the second factor it owes (the authenticator code, a
//! passkey, or a backup code), then the device's registration and its recovery from the account's sealed backup with the
//! recovery key. The device ends with a ready identity (phase 2) in its store, its device list published and its sealed
//! state uploaded, so [`crate::Client::start`] can take over.
//!
//! web3.8 (R6) order: the login and the factor never register this device; the held, settled assertion waits for the
//! key step, which registers, fetches, completes and publishes back to back. A backup code waits in memory too and goes
//! only with the key ([`SignIn::add_device_with_backup`]), so an assertion that ran out meanwhile spends none.
//!
//! Every secret (the password, the code, the backup code, the recovery key, the assertion, the passkey response and the
//! session token) is held in [`Zeroizing`] buffers or the core and never printed. Narrowed against enrol.ts: the
//! device-list fork repair after a 409 (adoptServedList) is not ported; a 409 on the list is [`SignInError::ListRace`]
//! and the person signs in again.

use std::sync::{Arc, Mutex};

use dilla_core::client::ClientCore;
use zeroize::Zeroizing;

use crate::auth::AuthToken;
use crate::gateway::frames::Value;
use crate::http::ReqwestHttp;
use crate::http::routes::{self as r, NoBody, Raw};
use crate::instances::InstanceError;
use crate::seams::{Http, HttpError, InstanceConfig, Keychain};
use crate::store::{StoreError, open_store};

/// Why a sign-in step failed, in the web screen's terms (`signin.error.*`).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignInError {
    /// The username and password were refused.
    #[error("that username and password did not work")]
    LoginFailed,
    /// The code was refused; the assertion is spent, so the person signs in again.
    #[error("that code did not work")]
    CodeFailed,
    /// The step was taken out of order (no login, or a login that owes something else).
    #[error("sign in first")]
    NoAssertion,
    /// This login owes a passkey (or a backup code), and none was given.
    #[error("this account signs in with a passkey")]
    PasskeyOnly,
    /// The backup code was refused; the assertion is spent, so the person signs in again.
    #[error("that backup code did not work")]
    BackupFailed,
    /// The instance does not know this passkey (401 `E_PASSKEY_UNKNOWN`).
    #[error("the instance does not know this passkey")]
    PasskeyUnknown,
    /// A passkey of another account than the password login (403 `E_PASSKEY_OTHER_ACCOUNT`).
    #[error("that passkey belongs to another account")]
    PasskeyOtherAccount,
    /// The system browser's ceremony ended without a passkey or an OIDC assertion.
    #[error("the browser sign-in did not finish: {0}")]
    Browser(crate::features::browser_auth::BrowserAuthError),
    /// The account has as many devices as the instance allows (the registration's 403 `E_FORBIDDEN`).
    #[error("the account has as many devices as the instance allows")]
    DeviceCap,
    /// The held assertion ran out before the key step registered this device (enrol.ts E_SIGNIN_EXPIRED).
    #[error("the sign-in ran out")]
    Expired,
    /// The password was one that the host made: a new one is chosen first ([`SignIn::new_password`]), then the key step
    /// goes on (409 `E_NEW_PASSWORD`). Nothing is spent, and the login is still held.
    #[error("choose a new password first")]
    NewPassword,
    /// The new password is the one that the host made.
    #[error("that is the one-time password")]
    SamePassword,
    /// The account has no sealed backup on the instance (enrol.ts E_NO_BACKUP).
    #[error("the account has no recovery data on this instance")]
    NoBackup,
    /// The account's recovery data is on the instance but cannot be read: the core refuses the sealed state object (or
    /// the root, or the device list). A device that still holds the account repairs it when it is opened.
    #[error("the account's recovery data on this instance is damaged")]
    NoBackupState,
    /// The recovery key does not open the account's backup.
    #[error("this is not the recovery key of this account")]
    WrongKey,
    /// A recovery key is 52 characters (ignoring spaces and dashes).
    #[error("a recovery key has 52 characters")]
    KeyLength,
    /// The account's devices changed meanwhile (enrol.ts E_LIST_RACE).
    #[error("the account's devices changed while signing in")]
    ListRace,
    /// The registration was replaced by another (enrol.ts E_SIGNIN_EVICTED).
    #[error("someone else is signing in to this account")]
    Evicted,
    /// Too many attempts (429), with the instance's wait in ms when it named one.
    #[error("too many sign-in attempts")]
    TooMany(Option<u64>),
    /// The instance could not be reached.
    #[error("the connection dropped: {0}")]
    Network(String),
    /// The local store failed.
    #[error("the local store failed: {0}")]
    Store(String),
    /// The keychain would not delete the key of the store that this sign-in made and has to delete, after what is inside,
    /// or (`None`) before the next try, which deletes it first.
    #[error("the platform keychain could not delete the store's key")]
    KeyKept(Option<Box<SignInError>>),
    /// Anything else, with its code: a stable one ([`SignInError::code`] passes nothing else on), never a text.
    #[error("signing in did not work ({0})")]
    Other(String),
}

impl From<StoreError> for SignInError {
    fn from(e: StoreError) -> Self {
        Self::Store(e.to_string())
    }
}

fn http_error(e: &HttpError) -> SignInError {
    match e {
        HttpError::Status {
            status: 429,
            retry_after_ms,
            ..
        } => SignInError::TooMany(*retry_after_ms),
        HttpError::Status { code, .. } => {
            SignInError::Other(code.clone().unwrap_or_else(|| "E_HTTP".into()))
        }
        HttpError::Transport(t) => SignInError::Network(t.clone()),
        HttpError::Decode(_) => SignInError::Other("E_DECODE".into()),
        HttpError::Unanswered { code, detail } => SignInError::Network(format!("{code}: {detail}")),
    }
}

/// The core's code alone: its detail is a text for developers.
fn core_error(e: &dilla_core::client::ClientError) -> SignInError {
    SignInError::Other(e.code.to_owned())
}

/// The core's refusal of a key step ([`dilla_core::client::ClientCore::enrol_complete`]). It gives one code for each part
/// of what the instance serves that has lost its form, the state object, the root and the device list, and for an older
/// device list than the state names. A missing state object any device uploads again; a damaged one only the device whose
/// own copy carries the newest list, the one that changed the list last (`account::backups::repair_backup_state`).
fn complete_error(e: &dilla_core::client::ClientError) -> SignInError {
    match e.code {
        "E_RECOVERY_KEY" => SignInError::WrongKey,
        "E_CORE_INPUT" => {
            log::warn!("sign-in: the account's recovery data was refused (E_NO_BACKUP_STATE)");
            SignInError::NoBackupState
        }
        _ => core_error(e),
    }
}

/// What a password login still owes (enrol.ts `needs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owed {
    /// Nothing: the device can be added.
    Nothing,
    /// An authenticator code.
    Code,
    /// A passkey.
    Passkey,
}

impl SignInError {
    /// The web's refusal code for this error (`signin.error.other`'s `{code}`), never the instance's detail text.
    pub fn code(&self) -> String {
        match self {
            Self::LoginFailed | Self::CodeFailed | Self::BackupFailed => "E_UNAUTHENTICATED".into(),
            Self::NoAssertion => "E_NO_ASSERTION".into(),
            Self::PasskeyOnly => "E_PASSKEY_REQUIRED".into(),
            Self::PasskeyUnknown => "E_PASSKEY_UNKNOWN".into(),
            Self::PasskeyOtherAccount => "E_PASSKEY_OTHER_ACCOUNT".into(),
            Self::Browser(_) => "E_PASSKEY".into(),
            Self::DeviceCap => "E_FORBIDDEN".into(),
            Self::Expired => "E_SIGNIN_EXPIRED".into(),
            Self::NewPassword => "E_NEW_PASSWORD".into(),
            Self::SamePassword => "E_INVALID_REQUEST".into(),
            Self::NoBackup => "E_NO_BACKUP".into(),
            Self::NoBackupState => "E_NO_BACKUP_STATE".into(),
            Self::WrongKey => "E_RECOVERY_KEY".into(),
            Self::KeyLength => "E_KEY_LENGTH".into(),
            Self::ListRace => "E_LIST_RACE".into(),
            Self::Evicted => "E_SIGNIN_EVICTED".into(),
            Self::TooMany(_) => "E_RATE_LIMITED".into(),
            Self::Network(_) => "E_NETWORK".into(),
            Self::Store(_) | Self::KeyKept(_) => "E_STORE".into(),
            Self::Other(code) => crate::features::diagnostics::stable_code(code).to_owned(),
        }
    }
}

/// What a key step that wrote the enrolment answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Enrolled {
    /// Every step ran: the list is published, the session enrolled, the pin and the state backup written (the backup
    /// left for the ready only when the account owes a factor).
    Ready,
    /// The core wrote the enrolment and a later step failed with this code (a list publish, a session, the instance
    /// read, the signer pin, the state backup): controller.ts `enrolWithKey` goes on to `enterReady`, and so does the
    /// caller, to `Client::start`, which publishes and uploads what is missing and refuses a changed signer key.
    FinishAtStart(String),
}

/// How the key step ends, from `complete`'s result and whether the core wrote the enrolment (controller.ts
/// `enrolWithKey`).
#[derive(Debug)]
pub(crate) enum AfterComplete {
    Enrolled(Enrolled),
    /// A list race or an eviction after the write: the store is wiped and the sign-in starts over.
    Wipe(SignInError),
    /// The enrolment was not written: the sign-in's own error.
    Fail(SignInError),
}

pub(crate) fn after_complete(result: Result<(), SignInError>, written: bool) -> AfterComplete {
    match result {
        Ok(()) => AfterComplete::Enrolled(Enrolled::Ready),
        Err(e) if !written => AfterComplete::Fail(e),
        Err(e @ (SignInError::ListRace | SignInError::Evicted)) => AfterComplete::Wipe(e),
        Err(e) => AfterComplete::Enrolled(Enrolled::FinishAtStart(e.code())),
    }
}

/// The held server assertion and what it still owes.
struct Assertion {
    value: Zeroizing<String>,
    owes: Owed,
}

/// The status and code of a refused route.
fn refused(e: &HttpError) -> Option<(u16, &str)> {
    match e {
        HttpError::Status { status, code, .. } => {
            Some((*status, code.as_deref().unwrap_or("E_HTTP")))
        }
        _ => None,
    }
}

/// One element of a credential-carrying body.
enum Part<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
}

/// `[p0, p1, ...]`, encoded into one zeroizing buffer of its final size (no reallocation leaves a copy behind).
fn secret_body(parts: &[Part<'_>]) -> r::Secret {
    // Each head is at most 9 bytes, the array head 1.
    let size = 1 + parts
        .iter()
        .map(|p| {
            9 + match p {
                Part::Text(t) => t.len(),
                Part::Bytes(b) => b.len(),
            }
        })
        .sum::<usize>();
    let mut e = dilla_core::cbor::Encoder::with_capacity(size);
    e.array(parts.len());
    for p in parts {
        match p {
            Part::Text(t) => {
                e.text(t);
            }
            Part::Bytes(b) => {
                e.bytes(b);
            }
        }
    }
    r::Secret(Zeroizing::new(e.into_vec()))
}

/// `[assertion, ...]`: the new assertion of a recovery or passkey answer, read into a zeroizing buffer, and the
/// passkey answer's `needs` (0 or 1) when `with_needs`.
fn decode_assertion(raw: &[u8], with_needs: bool) -> Result<(Zeroizing<String>, u8), SignInError> {
    let raw = Zeroizing::new(raw.to_vec());
    dilla_core::cbor::decode_strict(&raw, |d| {
        let len = d.array_len()?;
        let want = if with_needs { 2 } else { 1 };
        if len < want {
            return Err(dilla_core::cbor::CborError::Truncated);
        }
        let assertion = Zeroizing::new(d.text()?.to_owned());
        let needs = if with_needs { d.uint()? } else { 0 };
        if needs > 1 {
            return Err(dilla_core::cbor::CborError::IntegerOverflow);
        }
        for _ in want..len {
            d.skip()?;
        }
        Ok((assertion, needs as u8))
    })
    .map_err(|_| SignInError::Other("E_DECODE".into()))
}

/// One sign-in on a new device of one instance. Each step is `async` (reqwest needs a tokio runtime); the store is
/// opened on the first call that needs it.
pub struct SignIn {
    cfg: InstanceConfig,
    kc: Arc<dyn Keychain>,
    auth: AuthToken,
    http: ReqwestHttp,
    core: Option<Arc<Mutex<ClientCore>>>,
    /// [`SignIn::wipe`] was refused: the store is still there, and goes before anything else is done with it.
    wipe_owed: bool,
    assertion: Option<Assertion>,
    username: String,
    /// The password login said the account holds a passkey (wave B task 3).
    holds_passkey: bool,
    /// The factor this ceremony signed in with so far: a passkey whose authenticator did not verify the person still
    /// owes a code (web `account.signIn.factor === 'passkey'`).
    used_passkey: bool,
    /// When the held assertion was issued.
    held_at: Option<std::time::Instant>,
    /// The held assertion is a first-factor login's (password or OIDC, still owing a factor): a passkey finish carries
    /// it (enrol.ts `boundFirstFactor`).
    bound_first_factor: bool,
    /// The login was made with a password, and the instance has not asked for a new one yet: it may, once.
    may_ask_password: bool,
    /// Feature `testing`: what goes wrong with this ceremony's own list PUT.
    #[cfg(feature = "testing")]
    list_put_fault: Option<ListPutFault>,
}

/// Feature `testing`: a fault of the key step's own device-list PUT, as a dropped connection leaves it.
#[cfg(feature = "testing")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListPutFault {
    /// The PUT landed on the instance, its answer was lost.
    AnswerLost,
    /// The PUT never reached the instance.
    NeverSent,
}

/// What the instance's document says about signing in (`GET /v1/instance`).
pub use crate::features::factors::InstanceDoc;

impl std::fmt::Debug for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignIn")
            .field("server", &self.cfg.server.as_str())
            .field("username", &self.username)
            .finish_non_exhaustive()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn cbor_list_of_bytes(object: &[u8]) -> Raw {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(1).bytes(object);
    Raw(e.into_vec())
}

/// trust.ts `chainRow`: a five- or eight-element device-list head is cut to its first four elements (the list body the
/// core decodes); anything else is passed as served.
pub fn chain_row(head: &[u8]) -> Vec<u8> {
    match Value::decode(head) {
        Ok(Value::Array(items)) if items.len() == 5 || items.len() == 8 => {
            Value::Array(items[..4].to_vec()).encode()
        }
        _ => head.to_vec(),
    }
}

/// A recovery key as typed: spaces and dashes dropped, upper-cased (client-core `normaliseRecoveryKey`).
/// The buffer is sized to the typed text up front (the result is never longer), so no partly filled copy of the key is
/// freed unwiped by a reallocation.
pub fn normalise_recovery_key(typed: &str) -> Zeroizing<String> {
    let mut key = Zeroizing::new(String::with_capacity(typed.len()));
    for c in typed.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        key.push(c.to_ascii_uppercase());
    }
    key
}

/// An enrolment that is not finished goes, with its pending session: it holds the keys of no account.
pub(crate) fn drop_enrolment(c: &mut ClientCore) -> Result<(), dilla_core::client::ClientError> {
    let id = c.identity()?;
    if crate::sync::api::Identity::decode(&id).is_some_and(|i| i.phase == 3) {
        c.enrol_reset()?;
        c.session_clear()?;
    }
    Ok(())
}

impl SignIn {
    /// A sign-in against `cfg`'s instance; nothing is sent yet.
    pub fn new(cfg: InstanceConfig, kc: Arc<dyn Keychain>) -> Result<Self, SignInError> {
        let auth = AuthToken::anonymous();
        let http = ReqwestHttp::new(cfg.server.clone(), auth.clone())
            .map_err(|e| SignInError::Network(e.to_string()))?;
        Ok(Self {
            cfg,
            kc,
            auth,
            http,
            core: None,
            wipe_owed: false,
            assertion: None,
            username: String::new(),
            holds_passkey: false,
            used_passkey: false,
            held_at: None,
            bound_first_factor: false,
            may_ask_password: false,
            #[cfg(feature = "testing")]
            list_put_fault: None,
        })
    }

    /// Feature `testing`: the instance's clock is `ahead` seconds ahead of this device's
    /// ([`ReqwestHttp::pin_server_ahead_s`]).
    #[cfg(feature = "testing")]
    pub fn pin_server_ahead_s(&self, ahead: i64) {
        self.http.pin_server_ahead_s(ahead);
    }

    /// Feature `testing`: the key step's own list PUT fails as `fault` says (a transport error, after the enrolment was
    /// written: the ceremony answers [`Enrolled::FinishAtStart`]).
    #[cfg(feature = "testing")]
    pub fn fault_list_put(&mut self, fault: ListPutFault) {
        self.list_put_fault = Some(fault);
    }

    /// The instance's name and its sign-in methods.
    pub async fn instance_doc(&self) -> Result<InstanceDoc, SignInError> {
        let Raw(doc) = self
            .http
            .call::<r::GetInstance>(&[], NoBody)
            .await
            .map_err(|e| http_error(&e))?;
        InstanceDoc::decode(&doc).map_err(|e| SignInError::Other(e.code))
    }

    /// The username of this ceremony's login (lower-cased as sent).
    pub fn username(&self) -> &str {
        &self.username
    }

    /// The login said the account holds a passkey, or the person just used one: the code step offers "Use a passkey".
    pub fn holds_passkey(&self) -> bool {
        self.holds_passkey || self.used_passkey
    }

    /// The passkey just used did not verify the person, so the code step says so (`factorSignin.passkey.needsCode`).
    pub fn used_passkey(&self) -> bool {
        self.used_passkey
    }

    /// What the held assertion still owes, if one is held.
    pub fn owes(&self) -> Option<Owed> {
        self.assertion.as_ref().map(|a| a.owes)
    }

    /// enrol.ts `signInBack`: the held assertion is dropped, so nothing half-signed-in survives; the login asks again.
    ///
    /// An enrolment this ceremony registered (a wrong key kept it, phase 3) is reset and its pending session dropped, as
    /// the web's signInBack and signInCancel do: the next login (possibly another account) starts clean.
    pub fn back(&mut self) {
        self.assertion = None;
        self.held_at = None;
        self.bound_first_factor = false;
        self.may_ask_password = false;
        self.used_passkey = false;
        if self.core.is_some() {
            let _ = self.with_core(drop_enrolment);
        }
        self.auth.clear();
    }

    /// `POST /v1/auth/passkey/login/begin` `[]`: a discoverable ceremony for the system browser.
    pub async fn passkey_begin(
        &mut self,
    ) -> Result<crate::features::factors::Ceremony, SignInError> {
        let Raw(raw) = self
            .http
            .call::<r::PasskeyLoginBegin>(&[], Raw::empty_list())
            .await
            .map_err(|e| http_error(&e))?;
        crate::features::factors::decode_ceremony(&raw).map_err(|e| SignInError::Other(e.code))
    }

    /// `POST /v1/auth/passkey/login/finish` `[ceremony_id, response, assertion?]`: bound to the held assertion when a
    /// password login owes its factor (wave B task 3), unbound on its own. Answers what is still owed: nothing, or a
    /// code when the authenticator did not verify the person.
    pub async fn passkey_finish(
        &mut self,
        ceremony: [u8; 16],
        response: &str,
    ) -> Result<Owed, SignInError> {
        // enrol.ts `passkey`: only a first-factor login's assertion (a password or OIDC login still owing a factor) is
        // bound, so the instance refuses a passkey of another account; the held assertion is not spent, and a refused
        // finish (unknown passkey, another account's, a dropped connection) leaves it as it was.
        let bound = match &self.assertion {
            Some(Assertion { value, owes })
                if self.bound_first_factor && *owes != Owed::Nothing =>
            {
                Some(value.clone())
            }
            _ => None,
        };
        let mut parts = vec![Part::Bytes(&ceremony), Part::Text(response)];
        if let Some(a) = &bound {
            parts.push(Part::Text(a));
        }
        let body = secret_body(&parts);
        let raw = match self.http.call::<r::PasskeyLoginFinish>(&[], body).await {
            Ok(Raw(raw)) => raw,
            Err(e) => {
                return Err(match refused(&e) {
                    Some((_, "E_PASSKEY_UNKNOWN")) => SignInError::PasskeyUnknown,
                    Some((_, "E_PASSKEY_OTHER_ACCOUNT")) => SignInError::PasskeyOtherAccount,
                    _ => http_error(&e),
                });
            }
        };
        let (assertion, needs) = decode_assertion(&raw, true)?;
        let owes = if needs == 1 {
            Owed::Code
        } else {
            Owed::Nothing
        };
        self.used_passkey = true;
        self.may_ask_password &= bound.is_some();
        // The passkey names the account: the typed username is not kept.
        self.username.clear();
        self.hold(assertion, owes);
        Ok(owes)
    }

    /// web `signInOIDC`: the identity provider's assertion from the system browser, and what it owes. The assertion
    /// names the account, so no username is kept (as for a passkey).
    pub fn oidc(&mut self, assertion: Zeroizing<String>, needs: u8) -> Owed {
        let owes = match needs {
            0 => Owed::Nothing,
            1 => Owed::Code,
            _ => Owed::Passkey,
        };
        self.hold(assertion, owes);
        self.bound_first_factor = owes != Owed::Nothing;
        self.may_ask_password = false;
        self.username.clear();
        owes
    }

    fn hold(&mut self, value: Zeroizing<String>, owes: Owed) {
        self.assertion = Some(Assertion { value, owes });
        self.held_at = Some(std::time::Instant::now());
        self.bound_first_factor = false;
    }

    /// The held assertion ran out (enrol.ts `ASSERTION_EXPIRED_MS`, five minutes on the instance).
    fn held_too_long(&self) -> bool {
        self.held_at
            .is_some_and(|t| t.elapsed() >= std::time::Duration::from_secs(5 * 60))
    }

    /// web3.8 (R6) `signInBackupCode`: the backup code the code or passkey step took, sent now with the key. dillad checks
    /// the assertion before the code: a 401 once the held assertion is past its five minutes spent no code
    /// ([`SignInError::Expired`]); inside them it is the refused code ([`SignInError::BackupFailed`]), and the person
    /// logs in again.
    pub async fn add_device_with_backup(
        &mut self,
        backup_code: &str,
        recovery_key: &str,
    ) -> Result<Enrolled, SignInError> {
        let key = normalise_recovery_key(recovery_key);
        if key.chars().count() != 52 {
            return Err(SignInError::KeyLength);
        }
        // The key's form is checked before the backup code is spent (controller.ts `checkKey`).
        dilla_core::client::recovery_key_check(&key).map_err(|_| SignInError::WrongKey)?;
        let code = crate::features::factors::normalise_backup_code(backup_code);
        if !crate::features::factors::is_backup_code(&code) {
            return Err(SignInError::BackupFailed);
        }
        let expired = self.held_too_long();
        let Some(Assertion {
            value,
            owes: Owed::Code | Owed::Passkey,
        }) = self.assertion.take()
        else {
            return Err(SignInError::NoAssertion);
        };
        let body = secret_body(&[Part::Text(&value), Part::Text(&code)]);
        let raw = match self.http.call::<r::RecoveryVerify>(&[], body).await {
            Ok(Raw(raw)) => raw,
            Err(e) => {
                return Err(match refused(&e) {
                    Some((401, _)) if expired => SignInError::Expired,
                    Some((s, _)) if (400..500).contains(&s) && s != 429 => {
                        SignInError::BackupFailed
                    }
                    _ => http_error(&e),
                });
            }
        };
        let (assertion, _) = decode_assertion(&raw, false)?;
        self.hold(assertion, Owed::Nothing);
        self.add_device(recovery_key).await
    }

    /// The instance this sign-in is for.
    pub fn config(&self) -> &InstanceConfig {
        &self.cfg
    }

    fn core(&mut self) -> Result<Arc<Mutex<ClientCore>>, SignInError> {
        if let Some(core) = &self.core {
            return Ok(core.clone());
        }
        let core = Arc::new(Mutex::new(open_store(&self.cfg, self.kc.as_ref())?));
        self.core = Some(core.clone());
        Ok(core)
    }

    fn with_core<T>(
        &mut self,
        f: impl FnOnce(&mut ClientCore) -> Result<T, dilla_core::client::ClientError>,
    ) -> Result<T, SignInError> {
        let core = self.core()?;
        let mut guard = core
            .lock()
            .map_err(|_| SignInError::Store("the store's lock is poisoned".into()))?;
        f(&mut guard).map_err(|e| core_error(&e))
    }

    /// enrol.ts `login`: answers what the login still owes.
    pub async fn login(&mut self, username: &str, password: &str) -> Result<Owed, SignInError> {
        self.assertion = None;
        self.used_passkey = false;
        self.holds_passkey = false;
        let answer = match self
            .http
            .call::<r::PasswordLogin>(&[], r::password_login_body(username, password))
            .await
        {
            Ok(a) => a,
            Err(HttpError::Status { status: s, .. }) if (400..500).contains(&s) && s != 429 => {
                return Err(SignInError::LoginFailed);
            }
            Err(e) => return Err(http_error(&e)),
        };
        let owes = match answer.needs {
            0 => Owed::Nothing,
            1 => Owed::Code,
            _ => Owed::Passkey,
        };
        self.holds_passkey = answer.passkey;
        self.hold(answer.assertion, owes);
        self.bound_first_factor = owes != Owed::Nothing;
        self.may_ask_password = true;
        username.clone_into(&mut self.username);
        Ok(owes)
    }

    /// enrol.ts `totp`: the authenticator code a login owes. A refused code spends the assertion.
    pub async fn code(&mut self, code: &str) -> Result<(), SignInError> {
        let Some(Assertion {
            value,
            owes: Owed::Code,
        }) = self.assertion.take()
        else {
            return Err(SignInError::NoAssertion);
        };
        let answer = match self
            .http
            .call::<r::TotpVerify>(&[], r::totp_verify_body(&value, code))
            .await
        {
            Ok(a) => a,
            Err(HttpError::Status { status: s, .. }) if (400..500).contains(&s) && s != 429 => {
                return Err(SignInError::CodeFailed);
            }
            Err(e) => return Err(http_error(&e)),
        };
        self.hold(answer.assertion, Owed::Nothing);
        Ok(())
    }

    /// enrol.ts `register`, `fetch` and `complete`: registers this device with the settled assertion, recovers the
    /// account from its sealed backup with `recovery_key`, publishes the device list that names this device, opens an
    /// enrolled session and uploads the resealed state. On success the store holds a ready identity: either every step
    /// ran ([`Enrolled::Ready`]), or the core wrote the enrolment and a later step failed ([`Enrolled::FinishAtStart`]),
    /// which `Client::start` finishes (or refuses, closed, on a changed instance signer key).
    pub async fn add_device(&mut self, recovery_key: &str) -> Result<Enrolled, SignInError> {
        if self.wipe_owed {
            self.wipe()?;
        }
        let key = normalise_recovery_key(recovery_key);
        if key.chars().count() != 52 {
            return Err(SignInError::KeyLength);
        }
        // REGISTRATION-DEVICES-02: the key's form is checked before anything is registered or spent.
        dilla_core::client::recovery_key_check(&key).map_err(|_| SignInError::WrongKey)?;
        // A wrong key keeps the registration (enrol.ts phase signin-key after it): the retry goes straight on to the
        // fetch with the same enrolment and session.
        let user_id = match self.registered()? {
            Some(user_id) if self.auth.is_set() => user_id,
            _ => self.register().await?,
        };
        let result = match self.fetch(&user_id).await {
            Ok(fetched) => self.complete(&key, &fetched).await,
            Err(e) => Err(e),
        };
        let written = result.is_err() && self.enrolment_written()?;
        let outcome = after_complete(result, written);
        if matches!(outcome, AfterComplete::Enrolled(_)) {
            // Part C wave 3: the account's history archive is restored once the device starts (its first ready). A
            // marker the store cannot hold is no reason to fail the sign-in: the device simply restores nothing.
            if let Err(e) = crate::account::archive::mark_restore_owed(&self.cfg.data_dir) {
                log::warn!(
                    "sign-in: the archive restore was not marked owed ({})",
                    e.kind()
                );
            }
        }
        match outcome {
            AfterComplete::Enrolled(Enrolled::Ready) => Ok(Enrolled::Ready),
            AfterComplete::Enrolled(finish) => {
                // The client's start establishes its own session from the device key.
                self.auth.clear();
                Ok(finish)
            }
            AfterComplete::Wipe(e) => {
                self.auth.clear();
                match self.wipe() {
                    Err(SignInError::KeyKept(_)) => Err(SignInError::KeyKept(Some(Box::new(e)))),
                    wiped => wiped.and(Err(e)),
                }
            }
            AfterComplete::Fail(e) => {
                if !matches!(e, SignInError::WrongKey) {
                    // enrol.ts `reset`: an enrolment cut short starts over on the next attempt.
                    let _ = self.with_core(|c| {
                        let id = c.identity()?;
                        if crate::sync::api::Identity::decode(&id).is_some_and(|i| i.phase == 3) {
                            c.enrol_reset()?;
                        }
                        Ok(())
                    });
                    self.auth.clear();
                }
                Err(e)
            }
        }
    }

    /// `POST /v1/auth/password/new` `[assertion, new]`: the new password after [`SignInError::NewPassword`]; the login
    /// that comes back takes the place of the held one. The held one stays when nothing was written, so the person can
    /// try again. [`SignInError::Expired`]: it ran out, or the one-time password is over or used up; it may have been by
    /// this very request, when its first answer was lost.
    pub async fn new_password(&mut self, password: &str) -> Result<(), SignInError> {
        let Some(Assertion {
            value,
            owes: Owed::Nothing,
        }) = &self.assertion
        else {
            return Err(SignInError::NoAssertion);
        };
        let body = secret_body(&[Part::Text(value), Part::Text(password)]);
        let raw = match self.http.call::<r::PasswordNew>(&[], body).await {
            Ok(Raw(raw)) => raw,
            Err(e) => {
                return Err(match refused(&e) {
                    Some((401, _)) => {
                        self.assertion = None;
                        SignInError::Expired
                    }
                    Some((400, _)) => SignInError::SamePassword,
                    _ => http_error(&e),
                });
            }
        };
        let (assertion, _) = decode_assertion(&raw, false)?;
        self.hold(assertion, Owed::Nothing);
        Ok(())
    }

    /// The core holds the enrolled identity (`enrol_complete` ran: phase 2, the ready identity with its user id).
    fn enrolment_written(&mut self) -> Result<bool, SignInError> {
        let identity = self.with_core(|c| c.identity())?;
        Ok(crate::sync::api::Identity::decode(&identity)
            .is_some_and(|i| i.phase == 2 && i.user_id.is_some()))
    }

    /// The user id of an enrolment this ceremony already registered (identity phase 3 with its user id).
    fn registered(&mut self) -> Result<Option<[u8; 16]>, SignInError> {
        let identity = self.with_core(|c| c.identity())?;
        Ok(crate::sync::api::Identity::decode(&identity)
            .filter(|i| i.phase == 3)
            .and_then(|i| i.user_id))
    }

    async fn register(&mut self) -> Result<[u8; 16], SignInError> {
        let expired = self.held_too_long();
        let assertion = match self.assertion.take() {
            Some(Assertion {
                value,
                owes: Owed::Nothing,
            }) => value,
            Some(Assertion {
                owes: Owed::Passkey,
                ..
            }) => return Err(SignInError::PasskeyOnly),
            _ => return Err(SignInError::NoAssertion),
        };
        let held = |value| {
            Some(Assertion {
                value,
                owes: Owed::Nothing,
            })
        };
        let (device_id, nonce) = match self.challenged().await {
            Ok(asked) => asked,
            Err(e) => {
                // The login was not sent yet, so it is as good as before.
                self.assertion = held(assertion);
                return Err(e);
            }
        };
        let device_hex = hex(&device_id);
        let login = Zeroizing::new(assertion.as_bytes().to_vec());
        let body = self.with_core(|c| c.enrol_session_sign(&nonce, &login))?;
        let session = match self
            .http
            .call::<r::PostSession>(&[&device_hex], Raw(body))
            .await
        {
            Ok(s) => s,
            Err(e) if refused(&e).is_some_and(|(_, code)| code == "E_NEW_PASSWORD") => {
                // An instance that says it again, or after no password, only collects what people type.
                if !std::mem::take(&mut self.may_ask_password) {
                    return Err(SignInError::Other("E_NEW_PASSWORD".into()));
                }
                self.assertion = held(assertion);
                return Err(SignInError::NewPassword);
            }
            // REGISTRATION-DEVICES-02: the registration's other 403 is the device cap.
            Err(HttpError::Status { status: 403, .. }) => return Err(SignInError::DeviceCap),
            Err(HttpError::Status { status: 401, .. }) if expired => {
                return Err(SignInError::Expired);
            }
            Err(HttpError::Status { status: 401, .. }) => return Err(SignInError::LoginFailed),
            Err(e) => return Err(http_error(&e)),
        };
        if session.scope != 1 {
            return Err(SignInError::Other("E_SESSION_SCOPE".into()));
        }
        let token = session.token.clone();
        let (expires, idle) = (session.expires, session.idle_expires);
        let user_id = session.user_id;
        self.with_core(|c| {
            c.session_store(&token, expires, idle)?;
            c.enrol_registered(&user_id)
        })?;
        self.auth.set(token.as_str());
        Ok(user_id)
    }

    /// The keys of the device that is about to be added, and the instance's challenge for them.
    async fn challenged(&mut self) -> Result<([u8; 16], [u8; 32]), SignInError> {
        let instance = self.instance().await?;
        let device_id = self
            .with_core(|c| {
                match crate::sync::api::Identity::decode(&c.identity()?) {
                    // An unregistered enrolment left by an earlier attempt is reused.
                    Some(i) if i.phase == 3 && i.user_id.is_none() => Ok(i.device_id),
                    // A registered one whose session this ceremony does not hold is of no use: the app was closed on it.
                    _ => {
                        drop_enrolment(c)?;
                        c.enrol_begin(&instance.0)
                            .map(|pair| decode_device_id(&pair))
                    }
                }
            })?
            .ok_or_else(|| SignInError::Other("E_CORE_DECODE".into()))?;
        let device_hex = hex(&device_id);
        let challenge = self
            .http
            .call::<r::PostChallenge>(&[&device_hex], Raw::empty_list())
            .await
            .map_err(|e| http_error(&e))?;
        Ok((device_id, challenge.nonce))
    }

    async fn fetch(&mut self, user_id: &[u8; 16]) -> Result<Fetched, SignInError> {
        let root = self.backup(0).await?.ok_or(SignInError::NoBackup)?;
        let state = self.backup(1).await?.unwrap_or_default();
        let list = self
            .http
            .call::<r::GetDeviceList>(&[&hex(user_id)], NoBody)
            .await
            .map_err(|e| http_error(&e))?;
        if list.status == 404 {
            return Err(SignInError::NoBackup);
        }
        Ok(Fetched {
            root,
            state,
            list_body: chain_row(&list.body),
        })
    }

    async fn backup(&self, kind: u8) -> Result<Option<Vec<u8>>, SignInError> {
        let reply = self
            .http
            .call::<r::GetBackup>(&[&kind.to_string()], NoBody)
            .await
            .map_err(|e| http_error(&e))?;
        if reply.status == 404 {
            return Ok(None);
        }
        match Value::decode(&reply.body) {
            Ok(Value::Array(a)) if a.len() >= 2 => match &a[0] {
                Value::Bytes(b) => Ok(Some(b.clone())),
                _ => Err(SignInError::Other("E_DECODE".into())),
            },
            _ => Err(SignInError::Other("E_DECODE".into())),
        }
    }

    async fn complete(&mut self, key: &str, fetched: &Fetched) -> Result<(), SignInError> {
        let username = self.username.clone();
        let core = self.core()?;
        // The other members hold the time this device was added against the instance's times: a fast clock of its own
        // would make them refuse what it signs.
        let now = self.http.server_now_s();
        let signed = {
            let mut c = core
                .lock()
                .map_err(|_| SignInError::Store("the store's lock is poisoned".into()))?;
            c.enrol_complete(
                key,
                &fetched.root,
                &fetched.state,
                &fetched.list_body,
                &username,
                now,
            )
            .map_err(|e| complete_error(&e))?
        };
        let (state_sealed, interrupted) = decode_signed_lists(&signed)
            .ok_or_else(|| SignInError::Other("E_CORE_DECODE".into()))?;
        let identity = self.with_core(|c| c.identity())?;
        let user_id = crate::sync::api::Identity::decode(&identity)
            .and_then(|i| i.user_id)
            .ok_or_else(|| SignInError::Other("E_CORE_NO_IDENTITY".into()))?;
        let user_hex = hex(&user_id);
        if let Some(body) = interrupted {
            // enrol.ts `publishInterrupted`: the list another device signed and did not publish goes first.
            match self
                .http
                .call::<r::PutDeviceList>(&[&user_hex], Raw(body))
                .await
            {
                Ok(()) | Err(HttpError::Status { status: 409, .. }) => {}
                Err(HttpError::Status { status: 401, .. }) => return Err(SignInError::Evicted),
                Err(_) => return Err(SignInError::ListRace),
            }
        }
        let list = self.with_core(|c| c.device_list_body())?;
        #[cfg(feature = "testing")]
        if self.list_put_fault == Some(ListPutFault::NeverSent) {
            return Err(SignInError::Network(
                "the list PUT was never sent (test)".into(),
            ));
        }
        let put = self
            .http
            .call::<r::PutDeviceList>(&[&user_hex], Raw(list))
            .await;
        #[cfg(feature = "testing")]
        if put.is_ok() && self.list_put_fault == Some(ListPutFault::AnswerLost) {
            return Err(SignInError::Network(
                "the list PUT's answer was lost (test)".into(),
            ));
        }
        match put {
            Ok(()) => {}
            Err(HttpError::Status { status: 409, .. }) => return Err(SignInError::ListRace),
            Err(HttpError::Status { status: 401, .. }) => return Err(SignInError::Evicted),
            Err(e) => return Err(http_error(&e)),
        }
        self.with_core(|c| c.device_list_published())?;
        // WORKER-WEB-01: the pending token is not kept past the list that names this device.
        self.with_core(|c| c.session_clear())?;
        self.auth.clear();
        self.establish().await?;
        let (instance_id, signer) = self.instance().await?;
        self.with_core(|c| c.instance_signer_key_pin(&instance_id, &signer))?;
        match self
            .http
            .call::<r::PutBackup>(&["1"], cbor_list_of_bytes(&state_sealed))
            .await
        {
            Ok(_) => {}
            // An account an operator reset owes a factor, and the instance refuses its backups until one is set up:
            // the state object stays unmarked, and the first ready past the forced set-up uploads it (ensure_backups).
            Err(e) if refused(&e) == Some((403, "E_FACTOR_REQUIRED")) => return Ok(()),
            Err(e) => return Err(http_error(&e)),
        }
        self.with_core(|c| c.state_sealed_uploaded())?;
        Ok(())
    }

    /// controller.ts `wipe` after a list race or an eviction: the store this ceremony wrote goes (its key deleted from the
    /// keychain, a crypto-erase, then its data dir), so the instance stays listed with an empty store and the next
    /// sign-in enrols afresh.
    fn wipe(&mut self) -> Result<(), SignInError> {
        // The last handle of the core: dropping it closes the store before its files go.
        self.core = None;
        self.wipe_owed = true;
        match crate::instances::erase_store(self.kc.as_ref(), &self.cfg) {
            Ok(true) => {
                self.wipe_owed = false;
                Ok(())
            }
            Err(InstanceError::Keychain) => Err(SignInError::KeyKept(None)),
            Ok(false) => Err(SignInError::Store("the data folder could not go".into())),
            Err(e) => Err(SignInError::Store(e.to_string())),
        }
    }

    /// session.ts `establish` for the device just listed: only an enrolled session (scope 0) is accepted.
    async fn establish(&mut self) -> Result<(), SignInError> {
        let identity = self.with_core(|c| c.identity())?;
        let device = crate::sync::api::Identity::decode(&identity)
            .and_then(|i| i.device_id)
            .ok_or_else(|| SignInError::Other("E_CORE_NO_IDENTITY".into()))?;
        let device_hex = hex(&device);
        let challenge = self
            .http
            .call::<r::PostChallenge>(&[&device_hex], Raw::empty_list())
            .await
            .map_err(|e| http_error(&e))?;
        let body = self.with_core(|c| c.session_sign(&challenge.nonce, 0))?;
        let session = match self
            .http
            .call::<r::PostSession>(&[&device_hex], Raw(body))
            .await
        {
            Ok(s) => s,
            Err(HttpError::Status { status: 401, .. }) => return Err(SignInError::Evicted),
            Err(e) => return Err(http_error(&e)),
        };
        if session.scope != 0 {
            return Err(SignInError::Other("E_SESSION_SCOPE".into()));
        }
        let token = session.token.clone();
        let (expires, idle) = (session.expires, session.idle_expires);
        self.with_core(|c| c.session_store(&token, expires, idle))?;
        self.auth.set(token.as_str());
        Ok(())
    }

    /// `GET /v1/instance`: its id (element 3) and external-sender key (element 10).
    async fn instance(&self) -> Result<([u8; 16], [u8; 32]), SignInError> {
        let Raw(doc) = self
            .http
            .call::<r::GetInstance>(&[], NoBody)
            .await
            .map_err(|e| http_error(&e))?;
        let bad = || SignInError::Other("E_DECODE".into());
        let Ok(Value::Array(a)) = Value::decode(&doc) else {
            return Err(bad());
        };
        let id = a
            .get(3)
            .and_then(Value::as_bytes)
            .and_then(|b| <[u8; 16]>::try_from(b).ok())
            .ok_or_else(bad)?;
        let signer = a
            .get(10)
            .and_then(Value::as_bytes)
            .and_then(|b| <[u8; 32]>::try_from(b).ok())
            .ok_or_else(bad)?;
        Ok((id, signer))
    }
}

struct Fetched {
    root: Vec<u8>,
    state: Vec<u8>,
    list_body: Vec<u8>,
}

/// `enrol_begin`'s `[device_id, dsk_pub]`.
fn decode_device_id(pair: &[u8]) -> Option<[u8; 16]> {
    match Value::decode(pair).ok()? {
        Value::Array(a) => a.first()?.as_bytes()?.try_into().ok(),
        _ => None,
    }
}

/// `enrol_complete`'s `[put, state, interrupted|null]`: the state object and the interrupted list.
fn decode_signed_lists(raw: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let Value::Array(a) = Value::decode(raw).ok()? else {
        return None;
    };
    let state = a.get(1)?.as_bytes()?.to_vec();
    let interrupted = match a.get(2)? {
        Value::Null => None,
        v => Some(v.as_bytes()?.to_vec()),
    };
    Some((state, interrupted))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keychain that refuses to delete the key of a store that has to go: it is said, and the next try deletes the store
    /// before it does anything else.
    #[tokio::test]
    async fn a_refused_wipe_is_said_and_done_at_the_next_try() {
        let root = crate::testing::scratch::ScratchDir::in_temp("refused-wipe");
        let mut list = crate::instances::Instances::load(&root).unwrap();
        let cfg = list
            .add(url::Url::parse("https://one.dilla.test/").unwrap())
            .unwrap();
        let kc = Arc::new(crate::keychain::MemoryKeychain::new());
        let mut signin = SignIn::new(cfg.clone(), kc.clone()).unwrap();
        signin.core().unwrap();
        kc.refuse_deletes(true);
        assert!(matches!(signin.wipe(), Err(SignInError::KeyKept(None))));
        let refused = signin.add_device("no key").await;
        assert!(
            matches!(refused, Err(SignInError::KeyKept(None))),
            "{refused:?}"
        );
        assert!(cfg.data_dir.exists());

        kc.refuse_deletes(false);
        let account = kc.accounts().remove(0);
        let old = kc.get(&account).unwrap();
        let next = signin.add_device("no key").await;
        assert!(matches!(next, Err(SignInError::KeyLength)), "{next:?}");
        assert!(!cfg.data_dir.exists());
        signin.core().unwrap();
        assert_ne!(kc.get(&account).unwrap(), old, "a new store's key");
    }

    /// Task 28 item 22: a 429's delay reaches the sign-in's "too many attempts" (the screen says how long to wait).
    #[test]
    fn too_many_attempts_carries_the_delay() {
        let st = |retry_after_ms| HttpError::Status {
            status: 429,
            code: Some("E_RATE_LIMITED".into()),
            retry_after_ms,
            rule: None,
            usage: None,
        };
        assert!(matches!(
            http_error(&st(Some(30_000))),
            SignInError::TooMany(Some(30_000))
        ));
        assert!(matches!(http_error(&st(None)), SignInError::TooMany(None)));
    }

    /// controller.ts `enrolWithKey`: before the core wrote the enrolment every failure is the sign-in's; after it a list
    /// race or an eviction wipes the store, and any other failed step is finished by the client's start, so the same
    /// screen never retries a key step the core already took.
    #[test]
    fn a_failure_after_the_enrolment_write_finishes_at_the_start() {
        assert!(matches!(
            after_complete(Ok(()), false),
            AfterComplete::Enrolled(Enrolled::Ready)
        ));
        for e in [
            SignInError::WrongKey,
            SignInError::NoBackup,
            SignInError::NoBackupState,
            SignInError::ListRace,
        ] {
            assert!(
                matches!(after_complete(Err(e), false), AfterComplete::Fail(_)),
                "nothing written: the sign-in's own error"
            );
        }
        for e in [SignInError::ListRace, SignInError::Evicted] {
            assert!(matches!(
                after_complete(Err(e), true),
                AfterComplete::Wipe(_)
            ));
        }
        for (e, code) in [
            (SignInError::Network("reset".into()), "E_NETWORK"),
            (SignInError::Other("E_CORE_STATE".into()), "E_CORE_STATE"),
            (SignInError::Other("E_HTTP".into()), "E_HTTP"),
        ] {
            match after_complete(Err(e), true) {
                AfterComplete::Enrolled(Enrolled::FinishAtStart(c)) => assert_eq!(c, code),
                other => panic!("{code}: expected a finish at the start, got {other:?}"),
            }
        }
    }

    /// The core's detail text is for its developers: a person and a log get the code.
    #[test]
    fn a_core_refusal_keeps_only_its_code() {
        let e = dilla_core::client::ClientError {
            code: "E_CORE_STORAGE",
            detail: "could not open /home/ada/dilla/store.db".into(),
        };
        let e = core_error(&e);
        assert_eq!(e, SignInError::Other("E_CORE_STORAGE".into()));
        assert_eq!(e.code(), "E_CORE_STORAGE");
        for text in [e.to_string(), format!("{e:?}")] {
            assert!(!text.contains("ada") && !text.contains("ClientError"));
        }
    }

    #[test]
    fn every_sign_in_error_has_a_stable_code() {
        use crate::features::browser_auth::BrowserAuthError;
        use crate::features::diagnostics::stable_code;
        let text = || "{ at /home/ada: 192.0.2.7 }".to_owned();
        let status = |code: Option<&str>| {
            http_error(&HttpError::Status {
                status: 502,
                code: code.map(str::to_owned),
                retry_after_ms: None,
                rule: None,
                usage: None,
            })
        };
        let all = [
            SignInError::LoginFailed,
            SignInError::CodeFailed,
            SignInError::NoAssertion,
            SignInError::PasskeyOnly,
            SignInError::BackupFailed,
            SignInError::PasskeyUnknown,
            SignInError::PasskeyOtherAccount,
            SignInError::Browser(BrowserAuthError::Failed(text())),
            SignInError::DeviceCap,
            SignInError::Expired,
            SignInError::NoBackup,
            SignInError::NoBackupState,
            SignInError::WrongKey,
            SignInError::KeyLength,
            SignInError::ListRace,
            SignInError::Evicted,
            SignInError::TooMany(None),
            SignInError::Network(text()),
            SignInError::Store(text()),
            SignInError::KeyKept(None),
            SignInError::Other(text()),
            SignInError::Other("HTTP 502".into()),
            SignInError::Other("E_DECODE backup".into()),
            status(Some("<html>")),
        ];
        for e in all {
            assert_eq!(stable_code(&e.code()), e.code(), "{e:?}");
        }
        assert_eq!(status(None).code(), "E_HTTP");
        assert_eq!(status(Some("E_UNAVAILABLE")).code(), "E_UNAVAILABLE");
        assert_eq!(http_error(&HttpError::Decode(text())).code(), "E_DECODE");
    }

    /// The core's own answers to a key step: only recovery data that it cannot read says that it is damaged.
    #[test]
    fn damaged_recovery_data_is_its_own_error() {
        use crate::sync::value;
        let logs = crate::features::avatars::tests::capture();
        let core = || {
            let store = rusqlite::Connection::open_in_memory().unwrap();
            ClientCore::open(Arc::new(Mutex::new(store))).unwrap()
        };
        let mut first = core();
        let key = first.signup_begin(&[1; 16]).unwrap();
        let list = first
            .signup_complete(
                &[2; 16],
                "dag",
                1_700_000_000,
                &crate::client::tests::seed_signer(),
            )
            .unwrap();
        let sealed = value::decode(&first.sealed_objects().unwrap()).unwrap();
        let sealed = value::arr(&sealed, 3).unwrap().to_vec();
        let (root, state) = (
            value::bytes(&sealed[0]).unwrap(),
            value::bytes(&sealed[1]).unwrap(),
        );
        let enrol = |key: &str, root: &[u8], state: &[u8], list: &[u8]| {
            let mut next = core();
            next.enrol_begin(&[1; 16]).unwrap();
            next.enrol_registered(&[2; 16]).unwrap();
            next.enrol_complete(key, root, state, list, "dag", 1_700_000_100)
                .map_err(|e| complete_error(&e))
        };
        // An account of one device needs no state object to recover.
        assert!(enrol(&key, &root, &[], &list).is_ok());
        // With a second one it does.
        let signed = enrol(&key, &root, &state, &list).unwrap();
        let put = value::decode(&signed).unwrap();
        let list = value::bytes(&value::arr(&put, 3).unwrap()[0]).unwrap();
        let (state, _) = decode_signed_lists(&signed).unwrap();
        assert!(enrol(&key, &root, &state, &list).is_ok());
        for damaged in [&[][..], b"not a state object"] {
            let e = enrol(&key, &root, damaged, &list);
            assert_eq!(e, Err(SignInError::NoBackupState), "the state");
        }
        // The person is told one cause of several, so the log keeps the code, and nothing else.
        let line = "sign-in: the account's recovery data was refused (E_NO_BACKUP_STATE)";
        assert!(logs.0.lock().unwrap().iter().any(|l| l == line));
        let e = enrol(&key, b"not a root object", &state, &list);
        assert_eq!(e, Err(SignInError::NoBackupState), "the root");
        assert_eq!(SignInError::NoBackupState.code(), "E_NO_BACKUP_STATE");
        let other_key = core().signup_begin(&[1; 16]).unwrap();
        let e = enrol(&other_key, &root, &state, &list);
        assert_eq!(e, Err(SignInError::WrongKey));
        let e = core()
            .enrol_complete(&key, &root, &state, &list, "dag", 1_700_000_100)
            .map_err(|e| complete_error(&e));
        assert_eq!(e, Err(SignInError::Other("E_CORE_STATE".into())));
    }

    /// A sign-in against a host that takes a new password, answers `sessions` in turn (then drops the line), and loses the
    /// first `lost` readings of its own document.
    async fn asked_for_a_password(
        sessions: Vec<Vec<u8>>,
        lost: usize,
    ) -> (SignIn, crate::testing::scratch::ScratchDir) {
        use crate::client::tests::{challenge_answer, http_host};
        let left = Mutex::new((sessions.into_iter(), lost));
        let mut document = dilla_core::cbor::Encoder::new();
        document.array(11).null().null().null().bytes(&[1; 16]);
        document.uint(1).text("home").uint(1).array(1).uint(0);
        document.uint(1).null();
        document.bytes(&crate::client::tests::seed_signer());
        let document = document.into_vec();
        let server = http_host(move |r| {
            let mut left = left.lock().unwrap();
            match r.path.as_str() {
                "/v1/instance" if left.1 > 0 => {
                    left.1 -= 1;
                    (502, Vec::new())
                }
                "/v1/instance" => (200, document.clone()),
                "/v1/auth/password/login" => (
                    200,
                    cbor(|e| {
                        e.array(2).text("login").uint(0);
                    }),
                ),
                "/v1/auth/passkey/login/finish" => (
                    200,
                    cbor(|e| {
                        e.array(2).text("passkey").uint(0);
                    }),
                ),
                "/v1/auth/password/new" => (
                    200,
                    cbor(|e| {
                        e.array(1).text("next");
                    }),
                ),
                p if p.ends_with("/sessions/challenge") => (200, challenge_answer()),
                _ => left.0.next().map_or((502, Vec::new()), |body| (409, body)),
            }
        })
        .await;
        // The temp folder's real path, as the app's root is (`instances::real_root`): the store opens through no link, and
        // a runner's temp folder may be behind one.
        let dir = crate::testing::scratch::ScratchDir::in_temp("new-password");
        let cfg = crate::instances::Instances::load(&dir)
            .unwrap()
            .add(server)
            .unwrap();
        let kc = Arc::new(crate::keychain::MemoryKeychain::new());
        (SignIn::new(cfg, kc).unwrap(), dir)
    }

    fn new_password_first() -> Vec<u8> {
        cbor(|e| {
            e.array(3).text("E_NEW_PASSWORD").text("").null();
        })
    }

    /// Nothing was sent with the login before the session is asked for, so a line that breaks before costs no sign-in: the
    /// new password already stands, and the person would have to guess which one is theirs.
    #[tokio::test]
    async fn a_line_that_breaks_before_the_session_keeps_the_login() {
        let (mut flow, _dir) = asked_for_a_password(vec![new_password_first()], 1).await;
        flow.login("ada", "one-time").await.unwrap();
        assert!(flow.register().await.is_err());
        assert_eq!(flow.owes(), Some(Owed::Nothing), "still held");
        assert_eq!(flow.register().await, Err(SignInError::NewPassword));
    }

    /// A right instance says it once in a sign-in, and only after a password. Another one could ask for passwords for ever.
    #[tokio::test]
    async fn a_new_password_is_asked_for_once_and_only_after_a_password() {
        let refused = || Err(SignInError::Other("E_NEW_PASSWORD".into()));
        let twice = vec![new_password_first(), new_password_first()];
        let (mut flow, _dir) =
            asked_for_a_password([twice, vec![new_password_first()]].concat(), 0).await;
        flow.login("ada", "one-time").await.unwrap();
        assert_eq!(flow.register().await, Err(SignInError::NewPassword));
        flow.new_password("a new password").await.unwrap();
        assert_eq!(flow.register().await, refused());
        assert_eq!(flow.owes(), None, "over");
        // The next sign-in may be asked again: the host reset it once more.
        flow.login("ada", "one-time").await.unwrap();
        assert_eq!(flow.register().await, Err(SignInError::NewPassword));

        let (mut flow, _dir) = asked_for_a_password(vec![new_password_first()], 0).await;
        flow.login("ada", "one-time").await.unwrap();
        flow.oidc(Zeroizing::new("provider".into()), 0);
        assert_eq!(flow.register().await, refused());
        // A passkey on its own, after a password login that was given up.
        let (mut flow, _dir) = asked_for_a_password(vec![new_password_first()], 0).await;
        flow.login("ada", "one-time").await.unwrap();
        flow.passkey_finish([1; 16], "{}").await.unwrap();
        assert_eq!(flow.register().await, refused());
    }

    /// The app was closed at the recovery key, with the device registered: the next sign-in registers it afresh at once.
    #[tokio::test]
    async fn a_sign_in_that_was_cut_short_starts_again() {
        use crate::client::tests::{challenge_answer, http_host};
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let mut document = dilla_core::cbor::Encoder::new();
        document.array(11).null().null().null().bytes(&[1; 16]);
        document.uint(1).text("home").uint(1).array(1).uint(0);
        document.uint(1).null();
        document.bytes(&crate::client::tests::seed_signer());
        let document = document.into_vec();
        let server = http_host(move |r| {
            seen.lock().unwrap().push(r.path.clone());
            match r.path.as_str() {
                "/v1/instance" => (200, document.clone()),
                p if p.ends_with("/sessions/challenge") => (200, challenge_answer()),
                _ => (502, Vec::new()),
            }
        })
        .await;
        let dir = crate::testing::scratch::ScratchDir::in_temp("signin");
        let cfg = crate::instances::Instances::load(&dir)
            .unwrap()
            .add(server)
            .unwrap();
        let kc = Arc::new(crate::keychain::MemoryKeychain::new());
        let mut flow = SignIn::new(cfg, kc).unwrap();
        let old = flow
            .with_core(|c| {
                let pair = c.enrol_begin(&[1; 16])?;
                c.enrol_registered(&[2; 16])?;
                c.session_store("pending", 1 << 40, 1 << 40)?;
                Ok(decode_device_id(&pair).unwrap())
            })
            .unwrap();
        flow.hold(Zeroizing::new("login".into()), Owed::Nothing);
        let refused = flow.register().await;
        assert_eq!(refused, Err(SignInError::Other("E_HTTP".into())));
        let asked = asked.lock().unwrap();
        let session = asked.iter().find(|p| p.ends_with("/sessions"));
        let session = session.expect("the device asks for its session");
        assert!(!session.contains(&hex(&old)), "with new keys");
    }

    #[test]
    fn chain_row_cuts_five_and_eight_element_heads() {
        let four = Value::Array(vec![
            Value::Uint(3),
            Value::Bytes(vec![1]),
            Value::Bytes(vec![2]),
            Value::Bytes(vec![3]),
        ]);
        let mut five = four.clone();
        if let Value::Array(a) = &mut five {
            a.push(Value::Bytes(vec![9]));
        }
        assert_eq!(chain_row(&five.encode()), four.encode());
        assert_eq!(chain_row(&four.encode()), four.encode());
        assert_eq!(chain_row(b"\xff"), b"\xff".to_vec());
    }

    #[test]
    fn recovery_keys_are_normalised() {
        assert_eq!(
            normalise_recovery_key(" abcd-efgh ijkl\n").as_str(),
            "ABCDEFGHIJKL"
        );
    }

    #[test]
    fn signed_lists_decode() {
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(3).bytes(b"put").bytes(b"state").null();
        assert_eq!(
            decode_signed_lists(&e.into_vec()),
            Some((b"state".to_vec(), None))
        );
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(2).bytes(b"id-16-bytes-long").bytes(&[0; 32]);
        assert_eq!(decode_device_id(&e.into_vec()), Some(*b"id-16-bytes-long"));
    }

    /// A scripted instance: each request gets the next (status, CBOR body); `None` closes the connection unanswered.
    async fn script(replies: Vec<Option<(u16, Vec<u8>)>>) -> url::Url {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            for reply in replies {
                let Ok((mut s, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = vec![0u8; 65536];
                let mut got = Vec::new();
                loop {
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).to_string();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text
                            .lines()
                            .find_map(|l| {
                                l.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .map(|v| v.trim().parse::<usize>().unwrap())
                            })
                            .unwrap_or(0);
                        if got.len() >= end + 4 + len {
                            break;
                        }
                    }
                }
                let Some((status, body)) = reply else {
                    drop(s);
                    continue;
                };
                let head = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/cbor\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                    body.len()
                );
                s.write_all(head.as_bytes()).await.unwrap();
                s.write_all(&body).await.unwrap();
                s.shutdown().await.ok();
            }
        });
        url::Url::parse(&format!("http://127.0.0.1:{port}/")).unwrap()
    }

    fn cbor(f: impl FnOnce(&mut dilla_core::cbor::Encoder)) -> Vec<u8> {
        let mut e = dilla_core::cbor::Encoder::new();
        f(&mut e);
        e.into_vec()
    }

    /// enrol.ts `passkey`: a refused finish (an unknown passkey, a dropped connection) leaves the password login's
    /// assertion held with what it owes, so the code step still works.
    #[tokio::test]
    async fn a_refused_passkey_keeps_the_password_login() {
        let refusal = cbor(|e| {
            e.array(3).text("E_PASSKEY_UNKNOWN").text("").null();
        });
        let server = script(vec![
            Some((
                200,
                cbor(|e| {
                    e.array(2).text("login-assertion").uint(1);
                }),
            )),
            Some((401, refusal)),
            None,
            Some((
                200,
                cbor(|e| {
                    e.array(1).text("settled-assertion");
                }),
            )),
        ])
        .await;
        let cfg = InstanceConfig {
            id: crate::seams::InstanceId(0),
            server,
            data_dir: std::env::temp_dir().join(format!("t26-signin-{}", std::process::id())),
        };
        let mut flow = SignIn::new(cfg, Arc::new(crate::keychain::MemoryKeychain::new())).unwrap();
        assert_eq!(flow.login("ada", "pw").await.unwrap(), Owed::Code);
        assert_eq!(
            flow.passkey_finish([1; 16], "{}").await.unwrap_err(),
            SignInError::PasskeyUnknown
        );
        assert_eq!(flow.owes(), Some(Owed::Code));
        assert!(flow.passkey_finish([1; 16], "{}").await.is_err());
        assert_eq!(flow.owes(), Some(Owed::Code));
        flow.code("123456").await.unwrap();
        assert_eq!(flow.owes(), Some(Owed::Nothing));
    }

    /// Whatever the instance answers to a new password, the person can go on: the login is held until it is over.
    #[tokio::test]
    async fn a_new_password_keeps_the_login_until_it_is_over() {
        let code = |code: &str| {
            cbor(|e| {
                e.array(3).text(code).text("").null();
            })
        };
        let one = |text: &str| {
            cbor(|e| {
                e.array(1).text(text);
            })
        };
        let server = script(vec![
            Some((
                200,
                cbor(|e| {
                    e.array(2).text("login-assertion").uint(0);
                }),
            )),
            None,
            Some((400, code("E_INVALID_REQUEST"))),
            Some((200, one("next-assertion"))),
            Some((401, code("E_UNAUTHENTICATED"))),
        ])
        .await;
        let cfg = InstanceConfig {
            id: crate::seams::InstanceId(0),
            server,
            data_dir: std::env::temp_dir().join(format!("5b-signin-{}", std::process::id())),
        };
        let mut flow = SignIn::new(cfg, Arc::new(crate::keychain::MemoryKeychain::new())).unwrap();
        let none = flow.new_password("a new password").await;
        assert_eq!(none.unwrap_err(), SignInError::NoAssertion);
        assert_eq!(flow.login("ada", "one-time").await.unwrap(), Owed::Nothing);
        let lost = flow.new_password("a new password").await.unwrap_err();
        assert!(matches!(lost, SignInError::Network(_)), "{lost:?}");
        let same = flow.new_password("one-time").await;
        assert_eq!(same.unwrap_err(), SignInError::SamePassword);
        assert_eq!(flow.owes(), Some(Owed::Nothing), "still held");
        flow.new_password("a new password").await.unwrap();
        assert_eq!(
            flow.assertion.as_ref().map(|a| a.value.as_str()),
            Some("next-assertion")
        );
        let over = flow.new_password("another password").await;
        assert_eq!(over.unwrap_err(), SignInError::Expired);
        assert_eq!(flow.owes(), None);
    }
}
