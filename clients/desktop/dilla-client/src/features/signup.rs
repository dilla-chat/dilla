//! Area **onboarding** (Task 25): sign-up (invite, name, recovery key, then the account), and the running client's
//! create and join flows (start a server, add a channel, make an invite, join by invite).
//!
//! Ports: packages/client-core/src/account/signup.ts, packages/client-core/src/recovery-key.ts, the worker's
//! `signupBegin`, `signupSubmit`, `signupReset`, `factorSetupDone`'s pending join, `joinCommunity`, `createCommunity`,
//! `createChannel` and `createInvite` (packages/client-core/src/worker/controller.ts), packages/web/src/invite.ts,
//! packages/web/src/screens/recovery-file.ts and the name rules of packages/web/src/screens/{Onboarding,Create}.tsx.
//!
//! [`Signup`] runs before a [`crate::Client`] exists (like [`crate::signin`]), so it has no `Client` accessor. Its steps:
//! [`Signup::instance`] reads what the instance takes, [`Signup::begin`] makes the keys and answers the recovery key
//! (shown once, then dropped: a step back or a refused creation discards it with [`Signup::reset`]), and
//! [`Signup::submit`] creates the account, signs the device list and publishes it. The account then owes its second
//! factor (web3.6): the client starts in `FactorSetup`, and the invite's server is joined by
//! [`Onboarding::finish_signup`] once the factor is in place, as the worker's `factorSetupDone` joins it.
//!
//! **Secrets.** The recovery key, the password and the session token live only in [`Zeroizing`] buffers (or the core),
//! never in the state, a log, an error or a `Debug`. The recovery key is never written anywhere by this module: the
//! person writes it down (the screen's "Save as file" is their own act, into a file they choose).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_core::client::ClientCore;
use unicode_normalization::UnicodeNormalization as _;
use zeroize::Zeroizing;

use crate::auth::AuthToken;
use crate::client::{Client, ClientError, Inner, REVOKE_CONFIRM};
use crate::gateway::frames::Value;
use crate::http::ReqwestHttp;
use crate::http::routes::{self as r, NoBody, Raw, Secret};
use crate::instances::{
    InstanceError, InstanceGuard, Instances, erase_store, remove_erased_folder,
};
use crate::seams::{Http, HttpError, InstanceConfig, Keychain, Route};
use crate::signin::drop_enrolment;
use crate::state::{ChannelId, CommunityId, UserId};
use crate::store::{StoreError, open_store};
use crate::sync::api::{ApiError, Identity, device_refused};

// ---- the rules the screens check before anything is sent ----

/// A new password has at least this many characters (code points); the instance refuses fewer (protocol/09).
pub const PASSWORD_MIN: usize = 12;
/// internal/api `maxCommunityNameBytes`.
pub const SERVER_NAME_MAX_BYTES: usize = 255;
/// internal/api `maxChannelNameBytes`.
pub const CHANNEL_NAME_MAX_BYTES: usize = 100;
/// An invite link made by the create flow works this many times (Create.tsx `INVITE_MAX_USES`).
pub const INVITE_MAX_USES: u64 = 10;
/// ... and for this many days (Create.tsx `INVITE_TTL_DAYS`).
pub const INVITE_TTL_DAYS: u64 = 7;
/// The built-in AFK channel's position (admin/afk.ts `AFK_BUILTIN_POSITION`): never counted for the next position.
pub const AFK_BUILTIN_POSITION: u64 = 1 << 30;
/// The store setting a sign-up keeps its join in until the factor is paid (state/settings.ts `PENDING_JOIN_KEY`).
pub const PENDING_JOIN_KEY: &str = "signup.pendingJoin";
/// The store's note about the account request of this device's keys, whose device id it ends with: [`NOT_SENT`], or
/// [`SENT`] before it goes out. From then on the instance may have made the account, and the keys are the only way into
/// it. Pending keys without a note (an app before desktop alpha.51 made them) count as sent. [`SENT_AGAIN`]: an earlier
/// one may have made it. While the note says "sent", the account is this sign-up's and not finished; it goes when the
/// account is finished, here or by the client's start.
pub(crate) const ACCOUNT_SENT_KEY: &str = "signup.accountSent";
const NOT_SENT: &str = "0";
const SENT: &str = "1";
const SENT_AGAIN: &str = "2";
/// How long nothing is asked after a "too many attempts" that names no wait.
const RATE_WAIT: Duration = Duration::from_secs(60);

/// `send_messages` (admin/perm.ts `PERM.sendMessages`).
const PERM_VIEW_CHANNEL: u64 = 1 << 0;
const PERM_SEND_MESSAGES: u64 = 1 << 1;
const PERM_MANAGE_CHANNELS: u64 = 1 << 14;
const PERM_MANAGE_ROLES: u64 = 1 << 15;
const PERM_ADMINISTRATOR: u64 = 1 << 20;

/// internal/auth/handle.go: 3 to 32 of a-z 0-9 . _ - after case mapping, no leading or trailing dot (Onboarding.tsx
/// `USERNAME`, applied to the trimmed, lower-cased name).
pub fn username_ok(raw: &str) -> bool {
    let name = raw.trim().to_lowercase();
    let n = name.chars().count();
    (3..=32).contains(&n)
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
        && !name.starts_with('.')
        && !name.ends_with('.')
}

/// The name the account is created with: trimmed and lower-cased (Onboarding.tsx `keysNext`).
pub fn username_of(raw: &str) -> String {
    raw.trim().to_lowercase()
}

/// At least [`PASSWORD_MIN`] code points.
pub fn password_ok(password: &str) -> bool {
    password.chars().count() >= PASSWORD_MIN
}

/// invite.ts `extractInviteCode`: the path segment after `/i/`, else the `invite` query value, else the trimmed input.
pub fn extract_invite_code(input: &str) -> String {
    let trimmed = input.trim();
    let stops = |c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace();
    if let Some(at) = trimmed.find("/i/") {
        let rest = &trimmed[at + 3..];
        let end = rest.find(stops).unwrap_or(rest.len());
        if end > 0 {
            return percent_decoded(&rest[..end]);
        }
    }
    for (at, _) in trimmed.match_indices("invite=") {
        let before = trimmed[..at].chars().last();
        if matches!(before, Some('?' | '&')) {
            let rest = &trimmed[at + 7..];
            let end = rest
                .find(|c: char| c == '&' || c == '#' || c.is_whitespace())
                .unwrap_or(rest.len());
            return percent_decoded(&rest[..end].replace('+', " "));
        }
    }
    trimmed.to_owned()
}

/// An invite link as the desktop takes it: the instance it names (canonical, `scheme://host[:port]/`) and its code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InviteLink {
    pub instance: url::Url,
    pub code: String,
}

/// Why a pasted invite link is refused before anything is stored or sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum InviteLinkError {
    /// Not a link of the form `https://host/i/<code>` (a bare code, another page, a bad code or encoding).
    #[error("not an invite link")]
    Invalid,
    /// Not https (http only to the loopback, and only in a debug build).
    #[error("an HTTPS instance is required")]
    Insecure,
    /// It carries a user name, a password, a query or a fragment.
    #[error("instance links cannot contain credentials, queries or fragments")]
    Credentials,
}

/// The desktop's `policy.ts canonicalInstance` and invite route, for a pasted invite link: one implementation, Task 27's
/// [`crate::instances::address::invite_link`] (the strictest checks of the two ports: at most 2048 characters with no
/// white space, backslash or control character, no `%2f`, `%5c`, `%00` or `%2e`; no user info and no `?` or `#`; https,
/// or http to `127.0.0.1`, `[::1]` or `localhost` when `allow_loopback` (debug builds); a host not ending in a dot; the
/// path exactly `/i/<code>` with the code `[A-Za-z0-9_-]{1,128}`), its refusals in the sign-up's terms.
pub fn parse_invite_link(input: &str, allow_loopback: bool) -> Result<InviteLink, InviteLinkError> {
    use crate::instances::address;
    let parsed = address::invite_link(input, allow_loopback).map_err(|e| match e.0 {
        address::CREDENTIALS => InviteLinkError::Credentials,
        address::INSECURE => InviteLinkError::Insecure,
        _ => InviteLinkError::Invalid,
    })?;
    Ok(InviteLink {
        instance: parsed.instance,
        code: parsed.invite.ok_or(InviteLinkError::Invalid)?,
    })
}

/// Writes the recovery key file the person chose: a new temporary file in the same directory (created exclusively,
/// mode 0600, never through a symlink), synced, then renamed over `path`. A file already at `path` is replaced (its
/// old mode does not carry over), and a symlink there is replaced, never followed. The temporary file is removed on
/// any failure.
pub fn write_key_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let mut salt = [0u8; 8];
    getrandom::fill(&mut salt).map_err(|e| std::io::Error::other(e.to_string()))?;
    let temp = dir.join(format!(".dilla-key-{}.tmp", hex(&salt)));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let written = (|| {
        let mut file = options.open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// `decodeURIComponent`, or the raw text when it is not valid percent-encoding of UTF-8.
fn percent_decoded(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = bytes
                .get(i + 1..i + 3)
                .and_then(|h| std::str::from_utf8(h).ok());
            match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                Some(b) => {
                    out.push(b);
                    i += 3;
                    continue;
                }
                None => return raw.to_owned(),
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_owned())
}

/// Why a server or channel name would be refused (Create.tsx `nameProblem`), on the trimmed name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    Long,
    Control,
}

/// Create.tsx `nameProblem`: empty, longer than `max_bytes` UTF-8 bytes, or holding a control character.
pub fn name_problem(raw: &str, max_bytes: usize) -> Option<NameProblem> {
    let name = raw.trim();
    if name.is_empty() {
        Some(NameProblem::Empty)
    } else if name.len() > max_bytes {
        Some(NameProblem::Long)
    } else if name.chars().any(char::is_control) {
        Some(NameProblem::Control)
    } else {
        None
    }
}

/// The kinds a new channel takes (Create.tsx `NewChannelKind`, plus the channel list's category).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NewChannelKind {
    Text,
    Voice,
    /// A text channel whose @everyone may not send (an announcement channel, read-only from birth).
    Announcement,
    /// A category (kind 2), which holds channels.
    Category,
}

impl NewChannelKind {
    /// The channel row's kind on the wire: 0 text, 1 voice, 2 category.
    pub fn wire(self) -> u64 {
        match self {
            Self::Text | Self::Announcement => 0,
            Self::Voice => 1,
            Self::Category => 2,
        }
    }

    /// Whether its name is a lower-case slug (`ship-talk`) rather than kept as typed.
    pub fn slugged(self) -> bool {
        !matches!(self, Self::Voice | Self::Category)
    }
}

/// Create.tsx `channelName`: how a typed name is stored. Text and announcement channels as a lower-case slug, the
/// others as typed, trimmed, with runs of white space as one space.
pub fn channel_name(kind: NewChannelKind, raw: &str) -> String {
    if kind.slugged() {
        slug_channel_name(raw)
    } else {
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// A text channel's name: lower case, runs of white space as one `-`, only letters, digits, `-` and `_` kept, no
/// leading or trailing `-` and no repeated one ("Jimbo's Guns" is `jimbos-guns`).
pub fn slug_channel_name(raw: &str) -> String {
    let mut slug = slug_while_typing(raw);
    while slug.ends_with('-') {
        slug.pop();
    }
    slug
}

/// [`slug_channel_name`] for a field being typed in: the same, but one trailing `-` stays so that a space just typed
/// is not taken back before the next word.
pub fn slug_while_typing(raw: &str) -> String {
    let mut slug = String::new();
    // NFC first, so a decomposed "café" is the same name as a composed one; marks that remain (the vowel signs of
    // Devanagari, Thai and Arabic) are part of the word and stay.
    for c in raw.nfc().flat_map(char::to_lowercase) {
        if c.is_whitespace() || c == '-' {
            if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        } else if c.is_alphanumeric()
            || c == '_'
            || (!slug.is_empty()
                && !slug.ends_with('-')
                && unicode_normalization::char::is_combining_mark(c))
        {
            slug.push(c);
        }
    }
    slug
}

/// admin/controller.ts `nextPosition`: one past the highest position below the AFK reservation.
pub fn next_position(positions: impl IntoIterator<Item = u64>) -> u64 {
    positions
        .into_iter()
        .filter(|p| *p < AFK_BUILTIN_POSITION)
        .map(|p| p + 1)
        .max()
        .unwrap_or(0)
}

/// recovery-file.ts `instanceSlug`: lower case, every run of characters outside a-z 0-9 . - as one hyphen, no leading
/// or trailing dot or hyphen, at most 64 characters; "dilla" when nothing is left. (NFKC is not applied: a name that
/// needs it slugs its compatibility characters to hyphens instead.)
pub fn instance_slug(name: &str) -> String {
    const SLUG_MAX: usize = 64;
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-' {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut collapsed = String::with_capacity(slug.len());
    for c in slug.chars() {
        if !(c == '-' && collapsed.ends_with('-')) {
            collapsed.push(c);
        }
    }
    let trim = |s: &str| s.trim_matches(|c| c == '.' || c == '-').to_owned();
    let capped = trim(&trim(&collapsed).chars().take(SLUG_MAX).collect::<String>());
    if capped.is_empty() {
        "dilla".into()
    } else {
        capped
    }
}

// ---- the recovery key ----

/// A recovery key as the core made it: 52 Crockford base32 characters, shown as 13 groups of 4. Held in a zeroizing
/// buffer; its `Debug` names only its length.
#[derive(Clone)]
pub struct RecoveryKey(Zeroizing<String>);

impl std::fmt::Debug for RecoveryKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RecoveryKey({} characters)", self.0.chars().count())
    }
}

impl RecoveryKey {
    fn new(text: Zeroizing<String>) -> Result<Self, SignupError> {
        if text.len() != 52 || !text.is_ascii() {
            return Err(SignupError::Other("E_CORE_DECODE".into()));
        }
        Ok(Self(text))
    }

    /// A key of 52 ASCII characters for a screen fixture (the automation build draws the key step offline; the web's own
    /// key is a fresh one, and both are masked as text in the comparison). Never in a shipping build.
    #[cfg(feature = "testing")]
    pub fn for_fixture(text: &str) -> Option<Self> {
        Self::new(Zeroizing::new(text.to_owned())).ok()
    }

    /// signup.ts `begin`: the key's 13 groups of 4.
    pub fn groups(&self) -> impl Iterator<Item = &str> {
        (0..13).map(move |i| &self.0[i * 4..i * 4 + 4])
    }

    /// The groups joined by hyphens, as the file and the clipboard carry it, in a zeroizing buffer.
    pub fn hyphenated(&self) -> Zeroizing<String> {
        let mut out = Zeroizing::new(String::with_capacity(64));
        for (i, g) in self.groups().enumerate() {
            if i > 0 {
                out.push('-');
            }
            out.push_str(g);
        }
        out
    }
}

/// recovery-key.ts `normaliseRecoveryKey` (the core's `recovery_key_normalise` is authoritative): white space and the
/// hyphen, en and em dashes dropped, a-z upper-cased, I and L read as 1 and O as 0. Zeroizing.
pub fn normalise_recovery_key(text: &str) -> Zeroizing<String> {
    let mut out = Zeroizing::new(String::with_capacity(text.len()));
    for c in text.chars() {
        if matches!(c, ' ' | '\t' | '\n' | '\r' | '-' | '\u{2013}' | '\u{2014}') {
            continue;
        }
        let up = c.to_ascii_uppercase();
        out.push(match up {
            'I' | 'L' => '1',
            'O' => '0',
            other => other,
        });
    }
    out
}

/// The file "Save as file" offers (recovery-file.ts `recoveryKeyFile`): its suggested name and its body. The caller
/// writes it only where the person chose, and drops the body at once.
pub struct RecoveryKeyFile {
    pub name: String,
    pub text: Zeroizing<String>,
}

/// recovery-file.ts `recoveryKeyFile`. `file_name` is `onboarding.keys.fileName` for the instance's slug and `intro`
/// `onboarding.keys.fileBody` for its name (the caller's strings).
pub fn recovery_key_file(file_name: String, intro: &str, key: &RecoveryKey) -> RecoveryKeyFile {
    let groups = key.hyphenated();
    let mut text = Zeroizing::new(String::with_capacity(intro.len() + groups.len() + 4));
    text.push_str(intro);
    text.push_str("\n\n");
    text.push_str(&groups);
    text.push('\n');
    RecoveryKeyFile {
        name: file_name,
        text,
    }
}

// ---- the instance ----

/// `GET /v1/instance`'s `registrationMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegistrationMode {
    /// An invite is required.
    InviteOnly,
    /// Open to new accounts; an invite is optional.
    Open,
    /// Not taking new accounts.
    Closed,
}

/// What a sign-up needs to know of the instance (controller.ts `instanceStateOf`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceInfo {
    pub id: [u8; 16],
    pub name: String,
    pub registration_mode: RegistrationMode,
    /// `auth_methods` holds 0: a new account has a password.
    pub password_signup: bool,
    pub totp: bool,
    pub passkeys: bool,
    pub external_sender: [u8; 32],
}

impl InstanceInfo {
    /// routes.ts `getInstance`: `[.., .., .., id, generation, name, mode, methods, policy_version, .., signer]`.
    pub fn decode(raw: &[u8]) -> Option<Self> {
        let Value::Array(a) = Value::decode(raw).ok()? else {
            return None;
        };
        if a.len() < 11 {
            return None;
        }
        let id = <[u8; 16]>::try_from(a[3].as_bytes()?).ok()?;
        let name = a[5].as_text()?.to_owned();
        let registration_mode = match a[6].as_uint()? {
            0 => RegistrationMode::InviteOnly,
            1 => RegistrationMode::Open,
            2 => RegistrationMode::Closed,
            _ => return None,
        };
        let methods: Vec<u64> = a[7]
            .as_array()?
            .iter()
            .map(Value::as_uint)
            .collect::<Option<_>>()?;
        let external_sender = <[u8; 32]>::try_from(a[10].as_bytes()?).ok()?;
        Some(Self {
            id,
            name,
            registration_mode,
            password_signup: methods.contains(&0),
            totp: methods.contains(&1),
            passkeys: methods.contains(&2),
            external_sender,
        })
    }
}

// ---- refusals ----

/// Why a sign-up step failed: Onboarding.tsx `refusalView`'s rows, in its order. Read from the code, the status and
/// the wait only, never from the instance's detail text (protocol/02).
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignupError {
    /// E_INVITE_INVALID: back to the invite step, on the invite field.
    #[error("the invite is expired, used up or unknown")]
    InviteInvalid,
    /// E_INVALID_REQUEST with 409: on the username field.
    #[error("the username is taken")]
    UsernameTaken,
    /// Any other E_INVALID_REQUEST: the account step's banner.
    #[error("the instance did not accept these details")]
    DetailsRefused,
    /// E_FORBIDDEN: the instance takes no new accounts (the closed frame).
    #[error("the instance takes no new accounts")]
    Closed,
    /// E_RATE_LIMITED, with the instance's wait when it gave one.
    #[error("too many attempts")]
    RateLimited { retry_after_ms: Option<u64> },
    /// The account request went out, and whether the instance made the account is not known: the keys stay, and
    /// [`Signup::resume`] asks.
    #[error("whether the account was made is not known")]
    Stalled,
    /// The address answers as another instance than the one the pending keys were made for.
    #[error("another instance is at this address")]
    OtherInstance,
    /// The instance could not be reached before anything was created.
    #[error("the instance could not be reached")]
    Network,
    /// Another window has the instance open: its store stays.
    #[error("the instance is open in another window")]
    InUse,
    /// The keychain would not delete the key: nothing is gone.
    #[error("the keychain kept the key")]
    Keychain,
    /// The local store failed.
    #[error("the local store failed: {0}")]
    Store(String),
    /// Anything else, by its code.
    #[error("the account could not be created ({0})")]
    Other(String),
}

impl SignupError {
    /// The code the `onboarding.error.other` text names.
    pub fn code(&self) -> &str {
        match self {
            Self::InviteInvalid => "E_INVITE_INVALID",
            Self::UsernameTaken | Self::DetailsRefused => "E_INVALID_REQUEST",
            Self::Closed => "E_FORBIDDEN",
            Self::RateLimited { .. } => "E_RATE_LIMITED",
            Self::Stalled | Self::Network => "E_NETWORK",
            Self::OtherInstance => "E_CORE_STATE",
            Self::InUse => "E_IN_USE",
            Self::Keychain => "E_KEYCHAIN",
            Self::Store(_) => "E_STORE",
            Self::Other(code) => code,
        }
    }
}

impl From<StoreError> for SignupError {
    fn from(e: StoreError) -> Self {
        Self::Store(e.to_string())
    }
}

impl From<InstanceError> for SignupError {
    fn from(e: InstanceError) -> Self {
        match e {
            InstanceError::InUse => Self::InUse,
            InstanceError::Keychain => Self::Keychain,
            e => Self::Store(e.to_string()),
        }
    }
}

/// refusalView over an instance's answer. `creating`: the account POST was sent, so any answer that is not the instance's
/// own word, one with a dilla code (none, half of one, a proxy's), stalls.
fn refusal(e: &HttpError, creating: bool) -> SignupError {
    match e {
        HttpError::Status {
            status,
            code,
            retry_after_ms,
            ..
        } => match (code.as_deref(), *status) {
            (None, _) if creating => SignupError::Stalled,
            (Some("E_INVITE_INVALID"), _) => SignupError::InviteInvalid,
            (Some("E_INVALID_REQUEST"), 409) => SignupError::UsernameTaken,
            (Some("E_INVALID_REQUEST"), _) => SignupError::DetailsRefused,
            (Some("E_FORBIDDEN"), _) => SignupError::Closed,
            (Some("E_RATE_LIMITED"), _) | (_, 429) => SignupError::RateLimited {
                retry_after_ms: *retry_after_ms,
            },
            (_, s) if s >= 500 && creating => SignupError::Stalled,
            (_, s) if s >= 500 => SignupError::Network,
            (code, s) => {
                SignupError::Other(code.map_or_else(|| format!("HTTP {s}"), str::to_owned))
            }
        },
        _ if creating => SignupError::Stalled,
        HttpError::Transport(_) | HttpError::Unanswered { .. } => SignupError::Network,
        HttpError::Decode(_) => SignupError::Other("E_DECODE".into()),
    }
}

/// The code of a 401 to a session: it ran out, or something on the way took it.
const SESSION_REFUSED: &str = "E_SESSION_REVOKED";

/// [`refusal`] of what is asked with a session while the account is being finished.
fn session_refusal(e: &HttpError) -> SignupError {
    match e {
        HttpError::Status { status: 401, .. } => SignupError::Other(SESSION_REFUSED.into()),
        e => refusal(e, true),
    }
}

/// What went wrong while the instance was asked about an account that may exist. Only these say more than "try again".
fn unsettled(e: SignupError) -> SignupError {
    match e {
        SignupError::Store(_) | SignupError::OtherInstance | SignupError::RateLimited { .. } => e,
        _ => SignupError::Stalled,
    }
}

fn core_error(e: &dilla_core::client::ClientError) -> SignupError {
    SignupError::Other(e.code.to_string())
}

// ---- the sign-up ----

/// `POST /v1/accounts` with the body as a [`Secret`]: it carries the password, so the one copy the transport takes is
/// the only one besides this zeroizing buffer (the table's `PostAccount` row; the request type is the credential one).
struct PostAccountSecret;

impl Route for PostAccountSecret {
    const METHOD: http::Method = http::Method::POST;
    const PATH: &'static str = "/v1/accounts";
    type Request = Secret;
    type Response = Raw;
}

/// What a finished [`Signup::submit`] or [`Signup::resume`] answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submitted {
    /// The account's username, as created.
    pub username: String,
    /// The server the invite names, kept in the store for [`Onboarding::finish_signup`].
    pub pending_join: Option<CommunityId>,
    /// More than one request went out, and which of them made the account is not known: its name and password may be other
    /// ones than those given last. Said once.
    pub sent_again: bool,
}

/// What [`Signup::resume`] found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resumed {
    /// No account on this device: a sign-up starts afresh. Keys of an attempt that was never sent are gone.
    Fresh,
    /// The instance does not know this device, as far as it says. The keys stay: [`Signup::submit`] sends the request again
    /// with them, so the recovery key that was shown stays the right one.
    NotKnown,
    /// The account exists and its device list is published: the client can start.
    Done(Submitted),
}

/// The keys that a sign-up holds on this device.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Held {
    /// None, or those of an account that is finished.
    #[default]
    Nothing,
    /// Pending keys that no account has: [`Signup::reset`] forgets them.
    Keys,
    /// Pending keys that an account may have: only [`Signup::start_over`] forgets them.
    Unsure,
    /// The keys of an account that was made and is not finished, so no other device can open it: only
    /// [`Signup::start_over`] forgets them.
    Unfinished,
}

/// One sign-up on a new device of one instance. Each network step is `async` (reqwest needs a tokio runtime); the
/// store opens on the first step that needs it.
pub struct Signup {
    cfg: InstanceConfig,
    kc: Arc<dyn Keychain>,
    auth: AuthToken,
    http: ReqwestHttp,
    core: Option<Arc<Mutex<ClientCore>>>,
    instance: Option<InstanceInfo>,
    /// The instance asked to be left alone until then ([`Signup::prove`]).
    wait_until: Option<Instant>,
    /// The window of this sign-up holds the instance ([`Signup::window_holds_it`]).
    held_here: bool,
    /// [`Signup::drop_account`] erased the key, and the folder could not go: it does before the store is opened again.
    folder_left: bool,
    #[cfg(feature = "testing")]
    fault_account_decode: bool,
    #[cfg(feature = "testing")]
    fault_account_lost: bool,
    #[cfg(feature = "testing")]
    fault_list_lost: bool,
}

impl std::fmt::Debug for Signup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signup")
            .field("server", &self.cfg.server.as_str())
            .finish_non_exhaustive()
    }
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn hex(bytes: &[u8]) -> String {
    crate::state::hex(bytes)
}

fn unhex16(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// routes.ts `getInvite`: `[.., community_id|null, expires, community_name|null]`; the community id.
fn invite_community(raw: &[u8]) -> Result<Option<[u8; 16]>, ()> {
    let Ok(Value::Array(a)) = Value::decode(raw) else {
        return Err(());
    };
    match a.get(1) {
        Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_bytes()
            .and_then(|b| <[u8; 16]>::try_from(b).ok())
            .map(Some)
            .ok_or(()),
        None => Err(()),
    }
}

impl Signup {
    /// A sign-up against `cfg`'s instance; nothing is sent yet.
    pub fn new(cfg: InstanceConfig, kc: Arc<dyn Keychain>) -> Result<Self, SignupError> {
        let auth = AuthToken::anonymous();
        let http =
            ReqwestHttp::new(cfg.server.clone(), auth.clone()).map_err(|_| SignupError::Network)?;
        Ok(Self {
            cfg,
            kc,
            auth,
            http,
            core: None,
            instance: None,
            wait_until: None,
            held_here: false,
            folder_left: false,
            #[cfg(feature = "testing")]
            fault_account_decode: false,
            #[cfg(feature = "testing")]
            fault_account_lost: false,
            #[cfg(feature = "testing")]
            fault_list_lost: false,
        })
    }

    /// Whether the window that runs this sign-up is the one that holds the instance ([`Instances::hold`]). Any other
    /// holder keeps [`Signup::start_over`] from emptying the store.
    pub fn window_holds_it(&mut self, held_here: bool) {
        self.held_here = held_here;
    }

    /// The instance this sign-up is for.
    pub fn config(&self) -> &InstanceConfig {
        &self.cfg
    }

    fn core(&mut self) -> Result<Arc<Mutex<ClientCore>>, SignupError> {
        if let Some(core) = &self.core {
            return Ok(core.clone());
        }
        if self.folder_left {
            // Somebody else may have set the instance up since.
            let _hold = self.hold()?;
            remove_erased_folder(self.kc.as_ref(), &self.cfg)?;
            self.folder_left = false;
        }
        let core = Arc::new(Mutex::new(open_store(&self.cfg, self.kc.as_ref())?));
        self.core = Some(core.clone());
        Ok(core)
    }

    fn with_core<T>(
        &mut self,
        f: impl FnOnce(&mut ClientCore) -> Result<T, dilla_core::client::ClientError>,
    ) -> Result<T, SignupError> {
        let core = self.core()?;
        let mut guard = core
            .lock()
            .map_err(|_| SignupError::Store("the store's lock is poisoned".into()))?;
        f(&mut guard).map_err(|e| core_error(&e))
    }

    fn identity(&mut self) -> Result<Identity, SignupError> {
        let raw = self.with_core(|c| c.identity())?;
        Identity::decode(&raw).ok_or_else(|| SignupError::Other("E_CORE_DECODE identity".into()))
    }

    /// `GET /v1/instance`: its name, whether it takes new accounts and how. Read once, then kept.
    pub async fn instance(&mut self) -> Result<InstanceInfo, SignupError> {
        if let Some(info) = &self.instance {
            return Ok(info.clone());
        }
        let Raw(doc) = self
            .http
            .call::<r::GetInstance>(&[], NoBody)
            .await
            .map_err(|e| refusal(&e, false))?;
        let info = InstanceInfo::decode(&doc)
            .ok_or_else(|| SignupError::Other("E_DECODE instance".into()))?;
        self.instance = Some(info.clone());
        Ok(info)
    }

    /// signup.ts `begin` (the worker's `signupBegin`): the device's keys, and the recovery key to show. Keys an earlier
    /// attempt left pending (never registered) are reset first, so a key that was shown is never shown again.
    pub async fn begin(&mut self) -> Result<RecoveryKey, SignupError> {
        let instance = self.instance().await?;
        self.reset()?;
        let key = self.with_core(|c| c.signup_begin(&instance.id).map(Zeroizing::new))?;
        self.note(NOT_SENT)?;
        RecoveryKey::new(key)
    }

    /// The worker's `signupReset`: the pending keys (and with them the shown recovery key) are forgotten, and the kept
    /// join with them. Refused ([`SignupError::Stalled`]) while an account may have them.
    pub fn reset(&mut self) -> Result<(), SignupError> {
        match self.held()? {
            Held::Nothing => Ok(()),
            Held::Keys => self.drop_keys(),
            Held::Unsure | Held::Unfinished => Err(SignupError::Stalled),
        }
    }

    /// The person's own decision, after a question: the pending keys go although an account may have them. Nobody can open
    /// that account then.
    pub fn start_over(&mut self) -> Result<(), SignupError> {
        match self.held()? {
            Held::Nothing => Ok(()),
            Held::Keys | Held::Unsure => self.drop_keys(),
            Held::Unfinished => self.drop_account(),
        }
    }

    /// What this device holds of a sign-up. Also after a restart.
    pub fn held(&mut self) -> Result<Held, SignupError> {
        let id = self.identity()?;
        let noted = self.noted()?;
        Ok(match (id.phase, noted.as_deref()) {
            (1, Some(NOT_SENT)) => Held::Keys,
            (1, _) => Held::Unsure,
            // An open device list alone says nothing: a finished account has one after a failed removal of a device, and
            // after a sign-in whose last step failed.
            (2, Some(SENT | SENT_AGAIN)) if !id.list_published => Held::Unfinished,
            _ => Held::Nothing,
        })
    }

    /// What [`ACCOUNT_SENT_KEY`] says of the keys on this device; `None` without a note, or with one of other keys.
    fn noted(&mut self) -> Result<Option<String>, SignupError> {
        let own = self.identity()?.device_id.map(|id| hex(&id));
        let settings = self.with_core(|c| c.settings())?;
        let note = stored_setting(&settings, ACCOUNT_SENT_KEY);
        Ok(own
            .zip(note)
            .and_then(|(own, note)| note.strip_suffix(&own).map(str::to_owned)))
    }

    fn note(&mut self, what: &str) -> Result<(), SignupError> {
        let own = self.identity()?.device_id.ok_or(SignupError::Stalled)?;
        self.with_core(|c| c.setting_put(ACCOUNT_SENT_KEY, &format!("{what}{}", hex(&own))))
    }

    /// A stop in between leaves keys that are asked about, never keys that count as not sent.
    fn drop_keys(&mut self) -> Result<(), SignupError> {
        self.auth.clear();
        // The next keys are for the instance that is there then.
        self.instance = None;
        self.with_core(|c| {
            c.setting_delete(PENDING_JOIN_KEY)?;
            c.session_clear()?;
            c.signup_reset()?;
            c.setting_delete(ACCOUNT_SENT_KEY)
        })
    }

    /// The core never gives up the keys of an account, so its whole store goes. Refused for any account but the one that
    /// this sign-up made and never finished, whoever asks, and while another window has the instance open.
    fn drop_account(&mut self) -> Result<(), SignupError> {
        let _hold = self.hold()?;
        // What is on the disk now decides, not what this sign-up opened earlier.
        self.core = None;
        if self.held()? != Held::Unfinished {
            return Err(SignupError::Stalled);
        }
        // The last handle of the core: dropping it closes the store before its files go.
        self.core = None;
        self.folder_left = !erase_store(self.kc.as_ref(), &self.cfg)?;
        self.auth.clear();
        self.instance = None;
        Ok(())
    }

    /// Holds the instance, unless this sign-up's window does, once it is listed as the one this sign-up is for.
    fn hold(&self) -> Result<Option<InstanceGuard>, SignupError> {
        let root = (self.cfg.data_dir.ancestors().nth(2))
            .ok_or_else(|| SignupError::Store("an instance outside its root".into()))?;
        let instances = Instances::load(root)?;
        let guard = match self.held_here {
            true => None,
            false => Some(instances.hold(self.cfg.id)?),
        };
        let listed = instances.get(self.cfg.id);
        if listed.is_none_or(|c| c.server != self.cfg.server) {
            return Err(InstanceError::Changed.into());
        }
        Ok(guard)
    }

    /// The worker's `signupSubmit` and signup.ts `submit`: the invite is read first (a refused one is
    /// [`SignupError::InviteInvalid`] before anything is created), then the account is created with the keys of
    /// [`Signup::begin`], the device list signed and published, and the invite's server kept for the join after the
    /// factor. `invite` is a code (already extracted from a link); `password` is `None` for an instance with no
    /// password sign-up. There is no display name at sign-up (Jonas, task 3b).
    ///
    /// The keys stay after every refusal, for the next try. What is refused may be the repeat of a request that worked (an
    /// earlier one, or one that a proxy sent twice), so the device's key asks first. They go to no other instance than the
    /// one they were made for.
    pub async fn submit(
        &mut self,
        invite: &str,
        username: &str,
        password: Option<&str>,
    ) -> Result<Submitted, SignupError> {
        let held = self.held()?;
        if held == Held::Unfinished {
            return Err(SignupError::Stalled);
        }
        match self.authenticated_signer().await {
            Ok(_) => {}
            // Nothing went out, and nothing is in doubt.
            Err(SignupError::Stalled) if held != Held::Unsure => return Err(SignupError::Network),
            Err(e) => return Err(e),
        }
        let invite = invite.trim();
        let username = username_of(username);
        let mut community = None;
        if !invite.is_empty() {
            match self.http.call::<r::GetInvite>(&[invite], NoBody).await {
                Ok(Raw(raw)) => community = invite_community(&raw).ok().flatten(),
                Err(HttpError::Status { code: Some(c), .. }) if c == "E_INVITE_INVALID" => {
                    let refused = SignupError::InviteInvalid;
                    return match held {
                        Held::Unsure => self.own_account_or(refused, held).await,
                        _ => Err(refused),
                    };
                }
                // Any other failure of this read: the instance stays the authority at registration.
                Err(_) => {}
            }
        }
        let body = self.with_core(|c| {
            c.signup_request(invite, &username, "", password)
                .map(Zeroizing::new)
        })?;
        // Kept before the POST, so an account whose later steps stall still joins after its factor; a refused POST
        // forgets it with the keys (`reset`).
        self.keep_pending_join(community, invite)?;
        let note = match held {
            Held::Unsure => SENT_AGAIN,
            _ => SENT,
        };
        self.note(note)?;
        #[cfg(feature = "testing")]
        if std::mem::take(&mut self.fault_account_lost) {
            return Err(SignupError::Stalled);
        }
        let answer = self
            .http
            .call::<PostAccountSecret>(&[], Secret(body))
            .await
            .map_err(|e| refusal(&e, true));
        let answer = match answer {
            Ok(answer) => answer,
            Err(SignupError::Stalled) => return Err(SignupError::Stalled),
            Err(refused) => return self.own_account_or(refused, held).await,
        };
        #[cfg(feature = "testing")]
        let answer = if std::mem::take(&mut self.fault_account_decode) {
            Raw(b"\xff".to_vec())
        } else {
            answer
        };
        let finished = async {
            let (user_id, token, expires) =
                decode_account(&answer.0).ok_or(SignupError::Stalled)?;
            // This request made it, whatever went out before.
            self.note(SENT)?;
            self.with_core(|c| c.session_store(&token, expires, expires))?;
            self.auth.set(token.as_str());
            drop(token);
            let signer = self.authenticated_signer().await?;
            let name = username.clone();
            // By the instance's clock, as signin.rs `complete` says.
            let now = self.http.server_now_s();
            self.complete(&user_id, &name, now, &signer)?;
            self.publish_device_list().await
        }
        .await;
        finished.map_err(|_| SignupError::Stalled)?;
        self.submitted()
    }

    /// The instance refused the account: it is there all the same when the device's key opens it. Otherwise `refused` holds.
    async fn own_account_or(
        &mut self,
        refused: SignupError,
        before: Held,
    ) -> Result<Submitted, SignupError> {
        if self.prove().await? {
            self.adopt().await.map_err(|_| SignupError::Stalled)?;
            return self.submitted();
        }
        // Keys that were in doubt before this request stay in doubt.
        if before != Held::Unsure {
            self.note(NOT_SENT)?;
        }
        Err(refused)
    }

    /// Feature `testing`: the instance's clock is `ahead` seconds ahead of this device's ([`ReqwestHttp::pin_server_ahead_s`]).
    #[cfg(feature = "testing")]
    pub fn pin_server_ahead_s(&self, ahead: i64) {
        self.http.pin_server_ahead_s(ahead);
    }

    /// Feature `testing`: what a sign-up at the instance `id` holds, made without asking it.
    #[cfg(feature = "testing")]
    pub fn hold_for_test(&mut self, id: [u8; 16], held: Held) {
        let note = if held == Held::Keys { NOT_SENT } else { SENT };
        self.with_core(|c| c.signup_begin(&id)).expect("keys");
        self.note(note).expect("a note");
        if held == Held::Unfinished {
            let mut signer = [0x66; 32];
            signer[0] = 0x58;
            self.with_core(|c| c.session_store("opened", 1 << 40, 1 << 40))
                .expect("a session");
            self.complete(&[2; 16], "ada", 1, &signer)
                .expect("an account");
        }
        assert_eq!(self.held(), Ok(held));
    }

    /// Test fault (feature `testing`): the next account POST's answer reads as undecodable, as a garbled answer would.
    #[cfg(feature = "testing")]
    pub fn fail_next_account_decode(&mut self) {
        self.fault_account_decode = true;
    }

    /// Test fault (feature `testing`): the next account POST is lost before it reaches the instance.
    #[cfg(feature = "testing")]
    pub fn lose_next_account_request(&mut self) {
        self.fault_account_lost = true;
    }

    /// Test fault (feature `testing`): the next device list is lost before it reaches the instance.
    #[cfg(feature = "testing")]
    pub fn lose_next_device_list(&mut self) {
        self.fault_list_lost = true;
    }

    /// signup.ts `resume`: an account registered but not finished (the answer was lost, the app closed) is finished
    /// with the stored session, or with one that the device's key opens ([`Signup::prove`]); keys that were never sent
    /// are dropped, and so is a sign-in that was cut short. An account that is not a sign-up's to finish is
    /// [`Resumed::Done`]: the client's start sees to its device list.
    pub async fn resume(&mut self) -> Result<Resumed, SignupError> {
        let id = self.identity()?;
        match id.phase {
            0 => return Ok(Resumed::Fresh),
            1 if self.held()? == Held::Keys => {
                self.drop_keys()?;
                return Ok(Resumed::Fresh);
            }
            2 if self.held()? != Held::Unfinished => return Ok(Resumed::Done(self.submitted()?)),
            1 | 2 => {}
            _ => {
                self.with_core(drop_enrolment)?;
                return Ok(Resumed::Fresh);
            }
        }
        // A refusal does not unmake an account that was made.
        let refused = || match id.phase {
            1 => Ok(Resumed::NotKnown),
            _ => Err(SignupError::Stalled),
        };
        let proved = match self.stored_session()? {
            Some(token) => {
                self.auth.set(token.as_str());
                false
            }
            None if self.prove().await? => true,
            None => return refused(),
        };
        // A session that ran out says nothing about the device, whose key opens another. One that was just opened is not
        // asked about again.
        if let Err(e) = self.adopt().await {
            if e != SignupError::Other(SESSION_REFUSED.into()) {
                return Err(unsettled(e));
            }
            self.auth.clear();
            self.with_core(|c| c.session_clear())?;
            if proved {
                return Err(SignupError::Stalled);
            }
            if !self.prove().await? {
                return refused();
            }
            self.adopt().await.map_err(|_| SignupError::Stalled)?;
        }
        Ok(Resumed::Done(self.submitted()?))
    }

    /// The account that the held session opens is finished here: its keys are pending no more, its device list published.
    async fn adopt(&mut self) -> Result<(), SignupError> {
        if self.identity()?.phase == 1 {
            let Raw(me) = self
                .http
                .call::<r::GetAccountMe>(&[], NoBody)
                .await
                .map_err(|e| session_refusal(&e))?;
            let (user_id, username) =
                decode_me(&me).ok_or_else(|| SignupError::Other("E_DECODE account".into()))?;
            let signer = self.authenticated_signer().await?;
            // Keys of an app that wrote no note: they have made an account now.
            if self.noted()?.is_none() {
                self.note(SENT)?;
            }
            let now = self.http.server_now_s();
            self.complete(&user_id, &username, now, &signer)?;
        }
        self.publish_device_list().await
    }

    /// The finished account, as this device has it. Its request is pending no more.
    fn submitted(&mut self) -> Result<Submitted, SignupError> {
        let sent_again = self.noted()?.as_deref() == Some(SENT_AGAIN);
        let settings = self.with_core(|c| c.settings())?;
        let submitted = Submitted {
            username: self.identity()?.username,
            pending_join: stored_pending_join(&settings).map(|(c, _)| c),
            sent_again,
        };
        self.with_core(|c| c.setting_delete(ACCOUNT_SENT_KEY))?;
        Ok(submitted)
    }

    /// Whether the instance made the account of these keys, asked with the device's own key: only the account that these
    /// keys were sent with has this device, whoever holds the name. Then its session is held. `false` when the instance
    /// that the keys were made for refuses the device, and again [`REVOKE_CONFIRM`] later. Anything else says nothing
    /// ([`SignupError::Stalled`]); it is asked again only when the person asks, and not before a wait the instance named.
    async fn prove(&mut self) -> Result<bool, SignupError> {
        if let Some(until) = self.wait_until {
            let left = until.saturating_duration_since(Instant::now());
            if !left.is_zero() {
                let ms = u64::try_from(left.as_millis()).unwrap_or(u64::MAX);
                return Err(SignupError::RateLimited {
                    retry_after_ms: Some(ms),
                });
            }
        }
        let answer = match self.ask_twice().await {
            Err(SignupError::RateLimited { retry_after_ms }) => {
                let wait = retry_after_ms.map_or(RATE_WAIT, Duration::from_millis);
                self.wait_until = Instant::now().checked_add(wait);
                return Err(SignupError::RateLimited { retry_after_ms });
            }
            Err(e) => return Err(unsettled(e)),
            Ok(answer) => answer,
        };
        let Some(answer) = answer else {
            return Ok(false);
        };
        self.with_core(|c| c.session_store(&answer.token, answer.expires, answer.idle_expires))?;
        self.auth.set(answer.token.as_str());
        Ok(true)
    }

    /// The session this device's key opens at the instance the keys were made for; `None` when it was refused twice.
    async fn ask_twice(&mut self) -> Result<Option<r::SessionAnswer>, SignupError> {
        self.authenticated_signer().await?;
        let own = self.identity()?.device_id.ok_or(SignupError::Stalled)?;
        let device = hex(&own);
        for again in [false, true] {
            if again {
                tokio::time::sleep(REVOKE_CONFIRM).await;
            }
            let nonce = self
                .http
                .call::<r::PostChallenge>(&[&device], Raw::empty_list())
                .await
                .map_err(|e| refusal(&e, true))?
                .nonce;
            let proof = self.with_core(|c| c.session_sign(&nonce, 0))?;
            match self
                .http
                .call::<r::PostSession>(&[&device], Raw(proof))
                .await
            {
                // A session of another kind or for another device is no answer to this proof.
                Ok(answer) if answer.scope == 0 && answer.device_id == own => {
                    return Ok(Some(answer));
                }
                Ok(_) => return Err(SignupError::Stalled),
                Err(e) if device_refused(&e) => {}
                Err(e) => return Err(refusal(&e, true)),
            }
        }
        Ok(None)
    }

    /// The account is this device's: the keys are pending no more.
    fn complete(
        &mut self,
        user_id: &[u8; 16],
        username: &str,
        now: u64,
        signer: &[u8; 32],
    ) -> Result<(), SignupError> {
        self.with_core(|c| c.signup_complete(user_id, username, now, signer))?;
        Ok(())
    }

    fn stored_session(&mut self) -> Result<Option<Zeroizing<String>>, SignupError> {
        let raw = Zeroizing::new(self.with_core(|c| c.session())?);
        let Ok(Value::Array(a)) = Value::decode(&raw) else {
            return Ok(None);
        };
        Ok(a.first()
            .and_then(Value::as_text)
            .map(|t| Zeroizing::new(t.to_owned())))
    }

    /// signup.ts `authenticatedInstanceSigner`: the instance read again on the new session must be the one the keys
    /// were made for; its external-sender key is pinned by `signup_complete`.
    async fn authenticated_signer(&mut self) -> Result<[u8; 32], SignupError> {
        let Raw(doc) = self
            .http
            .call::<r::GetInstance>(&[], NoBody)
            .await
            .map_err(|e| refusal(&e, true))?;
        let read = InstanceInfo::decode(&doc)
            .ok_or_else(|| SignupError::Other("E_DECODE instance".into()))?;
        let identity = self.identity()?;
        let made_for = match identity.instance_id {
            Some(id) => Some(id),
            None => self.instance.as_ref().map(|i| i.id),
        };
        if made_for != Some(read.id) {
            return Err(SignupError::OtherInstance);
        }
        Ok(read.external_sender)
    }

    /// signup.ts `publishDeviceList`: a 409 whose served list already names this device is adopted as published.
    async fn publish_device_list(&mut self) -> Result<(), SignupError> {
        let id = self.identity()?;
        if id.list_published {
            return Ok(());
        }
        let user = id
            .user_id
            .ok_or_else(|| SignupError::Other("E_CORE_NO_IDENTITY".into()))?;
        let body = self.with_core(|c| c.device_list_body())?;
        let candidate = list_version(&body);
        #[cfg(feature = "testing")]
        if std::mem::take(&mut self.fault_list_lost) {
            return Err(SignupError::Stalled);
        }
        match self
            .http
            .call::<r::PutDeviceList>(&[&hex(&user)], Raw(body))
            .await
        {
            Ok(()) => {}
            Err(HttpError::Status { status: 409, .. }) => {
                // signup.ts: a 409 whose served list is already at this list's version is the PUT applied with its
                // answer lost (a new account has no other device that could have written it).
                let served = self
                    .http
                    .call::<r::GetDeviceList>(&[&hex(&user)], NoBody)
                    .await
                    .map_err(|e| refusal(&e, true))?;
                if served.status == 404
                    || candidate.is_none()
                    || list_version(&served.body) < candidate
                {
                    return Err(SignupError::Other("E_LIST_RACE".into()));
                }
            }
            Err(e) => return Err(session_refusal(&e)),
        }
        self.with_core(|c| c.device_list_published())
    }

    fn keep_pending_join(
        &mut self,
        community: Option<[u8; 16]>,
        invite: &str,
    ) -> Result<(), SignupError> {
        match community {
            Some(c) if !invite.is_empty() => {
                let row =
                    serde_json::json!({ "communityId": hex(&c), "invite": invite }).to_string();
                self.with_core(|core| core.setting_put(PENDING_JOIN_KEY, &row))
            }
            _ => self.with_core(|core| core.setting_delete(PENDING_JOIN_KEY)),
        }
    }
}

/// The version of a device-list PUT body or a served head: element 0 of the array.
fn list_version(raw: &[u8]) -> Option<u64> {
    match Value::decode(raw).ok()? {
        Value::Array(a) => a.first()?.as_uint(),
        _ => None,
    }
}

/// routes.ts `postAccount`: `[user_id, device_id, token, expires, ...]`.
fn decode_account(raw: &[u8]) -> Option<([u8; 16], Zeroizing<String>, u64)> {
    let Value::Array(a) = Value::decode(raw).ok()? else {
        return None;
    };
    if a.len() < 4 {
        return None;
    }
    let user = <[u8; 16]>::try_from(a[0].as_bytes()?).ok()?;
    let token = Zeroizing::new(a[2].as_text()?.to_owned());
    let expires = a[3].as_uint()?;
    Some((user, token, expires))
}

/// routes.ts `getAccountMe`: `[user_id, username, ...]`.
fn decode_me(raw: &[u8]) -> Option<([u8; 16], String)> {
    let Value::Array(a) = Value::decode(raw).ok()? else {
        return None;
    };
    let user = <[u8; 16]>::try_from(a.first()?.as_bytes()?).ok()?;
    let username = a.get(1)?.as_text()?.to_owned();
    Some((user, username))
}

/// The text that `settings`, the core's `[[k, v], ...]`, holds under `key`.
fn stored_setting(settings: &[u8], key: &str) -> Option<String> {
    let Value::Array(rows) = Value::decode(settings).ok()? else {
        return None;
    };
    rows.iter().find_map(|row| match row.as_array()? {
        [k, v] if k.as_text() == Some(key) => v.as_text().map(str::to_owned),
        _ => None,
    })
}

/// The worker's `storedPendingJoin`: the stored join, or `None` when there is none or the row is not one this module
/// wrote.
fn stored_pending_join(settings: &[u8]) -> Option<(CommunityId, String)> {
    let v = stored_setting(settings, PENDING_JOIN_KEY)?;
    let json: serde_json::Value = serde_json::from_str(&v).ok()?;
    let community = unhex16(json.get("communityId")?.as_str()?)?;
    let invite = json.get("invite")?.as_str()?.to_owned();
    (!invite.is_empty()).then_some((CommunityId(community), invite))
}

// ---- the running client's flows ----

/// Why a create or join failed, by the instance's (or this client's) code: the screens word it by code only.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{code} ({status})")]
pub struct FlowError {
    pub code: String,
    pub status: u16,
}

impl FlowError {
    fn local(code: &str) -> Self {
        Self {
            code: code.into(),
            status: 0,
        }
    }
}

impl From<ApiError> for FlowError {
    fn from(e: ApiError) -> Self {
        Self {
            code: e.code,
            status: e.status,
        }
    }
}

impl From<HttpError> for FlowError {
    fn from(e: HttpError) -> Self {
        match e {
            HttpError::Status { status, code, .. } => Self {
                code: code.unwrap_or_else(|| "E_HTTP".into()),
                status,
            },
            HttpError::Transport(_) => Self::local("E_NETWORK"),
            HttpError::Decode(_) => Self::local("E_DECODE"),
            HttpError::Unanswered { code, .. } => Self::local(&code),
        }
    }
}

impl From<ClientError> for FlowError {
    fn from(e: ClientError) -> Self {
        match e {
            ClientError::Network(_) => Self::local("E_NETWORK"),
            ClientError::Stopped => Self::local("E_STOPPED"),
            ClientError::Sync(code) => Self::local(&code),
            _ => Self::local("E_CLIENT"),
        }
    }
}

/// An invite made by [`Onboarding::create_invite`] (routes.ts `createInvite`): the instance's link, its code and its
/// expiry (unix seconds, 0 for never).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MadeInvite {
    pub url: String,
    pub code: String,
    pub expires: u64,
}

/// What a sign-up's join after the factor came to (Onboarding.tsx `SignupResult`): the server joined, or why the join
/// was refused (a refused join is a result, never a failed sign-up: ruling 34).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SignupResult {
    pub community: Option<CommunityId>,
    pub join_error: Option<FlowError>,
    /// The invite code the join was tried with: a refused join is offered again in the join dialog (App.tsx).
    pub invite: Option<String>,
}

/// The onboarding area's handle on a running client: create and join. Cheap to clone, no I/O on construction. A
/// created or joined server reaches the state with the client's next structure read ([`Client::refresh`], which the
/// screens call after each of these).
#[derive(Clone)]
pub struct Onboarding {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Onboarding`] handle.
    pub fn onboarding(&self) -> Onboarding {
        Onboarding {
            inner: self.inner().clone(),
        }
    }
}

impl Onboarding {
    fn run<T: Send + 'static>(
        &self,
        f: impl std::future::Future<Output = Result<T, FlowError>> + Send + 'static,
    ) -> tokio::sync::oneshot::Receiver<Result<Result<T, FlowError>, ClientError>> {
        self.inner.spawn(async move { Ok(f.await) })
    }

    /// The worker's `joinCommunity`: the invite (a code or a link) is read, then its server joined.
    /// `E_INVITE_NOT_COMMUNITY` for an instance invite.
    pub async fn join(&self, invite: &str) -> Result<CommunityId, FlowError> {
        let code = extract_invite_code(invite);
        if code.is_empty() {
            return Err(FlowError::local("E_BAD_INPUT"));
        }
        let inner = self.inner.clone();
        let rx = self.run(async move {
            let api = inner.api().clone();
            let Raw(raw) = api
                .http_call::<r::GetInvite>(&[&code], NoBody, true)
                .await?;
            let community = invite_community(&raw)
                .map_err(|()| FlowError::local("E_DECODE"))?
                .ok_or_else(|| FlowError::local("E_INVITE_NOT_COMMUNITY"))?;
            join_path(&api, community, &code).await?;
            // controller.ts 3155-3165: a server joined is no longer self-removed, and its notice goes.
            let joined = CommunityId(community);
            inner.self_removed().joined(joined);
            inner.publish(move |s| s.removal_notices.retain(|n| n.community != joined));
            Ok(joined)
        });
        flatten(rx.await)
    }

    /// The worker's `factorSetupDone` join: the server a sign-up kept (in the store, so a restart at the factor step
    /// still joins it), else none. Spent once tried: a refused join is the result, never tried again. Call it once the
    /// account is ready (its factor in place).
    pub async fn finish_signup(&self) -> SignupResult {
        let inner = self.inner.clone();
        let rx = self.run(async move {
            let api = inner.api().clone();
            let core = inner.engine().core().clone();
            let settings = crate::sync::api::try_core(&core, |c| c.settings()).await;
            let pending = settings
                .ok()
                .and_then(Result::ok)
                .as_deref()
                .and_then(stored_pending_join);
            let _ = crate::sync::api::try_core(&core, |c| c.setting_delete(PENDING_JOIN_KEY)).await;
            let Some((community, invite)) = pending else {
                return Ok(SignupResult::default());
            };
            Ok(match join_path(&api, community.0, &invite).await {
                Ok(()) => SignupResult {
                    community: Some(community),
                    join_error: None,
                    invite: Some(invite),
                },
                Err(e) => SignupResult {
                    community: None,
                    join_error: Some(e),
                    invite: Some(invite),
                },
            })
        });
        match flatten(rx.await) {
            Ok(result) => result,
            Err(e) => SignupResult {
                community: None,
                join_error: Some(e),
                invite: None,
            },
        }
    }

    /// Whether a sign-up's join is kept in the store, waiting for the account's factor ([`Onboarding::finish_signup`]).
    /// The app asks at every start of a client that is not ready yet, so a restart at the factor step still joins.
    ///
    /// The store is read on the client's own runtime, as every other call here: the app awaits this on its UI executor,
    /// which has no Tokio reactor for the core's blocking call.
    pub async fn has_pending_join(&self) -> bool {
        let inner = self.inner.clone();
        let rx = self.run(async move {
            let core = inner.engine().core().clone();
            Ok(crate::sync::api::try_core(&core, |c| c.settings())
                .await
                .ok()
                .and_then(Result::ok)
                .as_deref()
                .and_then(stored_pending_join)
                .is_some())
        });
        flatten(rx.await).unwrap_or(false)
    }

    /// The worker's `createCommunity`: `POST /v1/communities [name, policy "{}"... ]`. The name is checked first
    /// ([`name_problem`]); the instance checks it again.
    pub async fn create_server(&self, name: &str) -> Result<CommunityId, FlowError> {
        let name = name.trim().to_owned();
        if name_problem(&name, SERVER_NAME_MAX_BYTES).is_some() {
            return Err(FlowError::local("E_BAD_INPUT"));
        }
        let inner = self.inner.clone();
        let rx = self.run(async move {
            let mut e = dilla_core::cbor::Encoder::new();
            e.array(4).text(&name).bytes(&[]).uint(0).uint(0);
            let answer = inner
                .api()
                .socket_call::<r::CreateCommunity>(&[], Some(e.into_vec()), None, false)
                .await?;
            let id = first_id(&answer.body).ok_or_else(|| FlowError::local("E_DECODE"))?;
            Ok(CommunityId(id))
        });
        flatten(rx.await)
    }

    /// The worker's `createChannel` (and `createCategory`): a channel of `kind` named `name` (already in its stored form,
    /// [`channel_name`]) at the position after the server's last one, top level or inside the category `parent`. An
    /// announcement channel carries its overwrites from birth: @everyone may not send, the roles in `announce_roles` may
    /// (and so may the creator, unless the owner or an administrator).
    pub async fn create_channel(
        &self,
        community: CommunityId,
        kind: NewChannelKind,
        name: &str,
        parent: Option<ChannelId>,
        announce_roles: &[[u8; 16]],
    ) -> Result<ChannelId, FlowError> {
        self.create_channel_with(community, kind, name, parent, announce_roles, None)
            .await
    }

    /// [`Self::create_channel`], private from birth when `private` is given (Create.tsx `private: { roleIds }`,
    /// controller.ts `privateOverwrites`, and the access picker's people): @everyone may not view it, each listed role
    /// and person may, and so may the creator when she is neither the owner nor an administrator, all in the one create
    /// request. An announcement channel is never private (its own overwrites win, as the worker refuses both).
    pub async fn create_channel_with(
        &self,
        community: CommunityId,
        kind: NewChannelKind,
        name: &str,
        parent: Option<ChannelId>,
        announce_roles: &[[u8; 16]],
        private: Option<&PrivateAccess>,
    ) -> Result<ChannelId, FlowError> {
        if private.is_some()
            && matches!(
                kind,
                NewChannelKind::Announcement | NewChannelKind::Category
            )
        {
            return Err(FlowError::local("E_BAD_INPUT"));
        }
        let private = private.cloned();
        if name_problem(name, CHANNEL_NAME_MAX_BYTES).is_some()
            || (kind == NewChannelKind::Category && parent.is_some())
        {
            return Err(FlowError::local("E_BAD_INPUT"));
        }
        let name = name.to_owned();
        let roles = announce_roles.to_vec();
        let inner = self.inner.clone();
        let rx = self.run(async move {
            let api = inner.api().clone();
            let position = {
                let state = inner.snapshot();
                next_position(
                    state
                        .channels
                        .iter()
                        .filter(|c| c.community_id == community)
                        .map(|c| u64::from(c.position)),
                )
            };
            let overwrites = if kind == NewChannelKind::Announcement {
                Some(announcement_overwrites(&inner, &api, community, &roles).await?)
            } else if let Some(private) = &private {
                Some(private_overwrites(&inner, &api, community, private).await?)
            } else {
                None
            };
            let mut e = dilla_core::cbor::Encoder::new();
            e.array(if overwrites.is_some() { 9 } else { 8 })
                .uint(kind.wire())
                .uint(0)
                .uint(0);
            match parent {
                Some(p) => {
                    e.bytes(&p.0);
                }
                None => {
                    e.null();
                }
            }
            e.text(&name).text("").uint(position).uint(0);
            if let Some(list) = &overwrites {
                e.array(list.len());
                for (target_kind, target, allow, deny) in list {
                    e.array(4)
                        .uint(*target_kind)
                        .bytes(target)
                        .uint(*allow)
                        .uint(*deny);
                }
            }
            let answer = api
                .socket_call::<r::CreateChannel>(
                    &[&community.hex()],
                    Some(e.into_vec()),
                    None,
                    false,
                )
                .await?;
            let id = ChannelId(first_id(&answer.body).ok_or_else(|| FlowError::local("E_DECODE"))?);
            // A new server's starter channels come through here as well (Create.tsx:160 and :368).
            inner.publish(move |s| remember_made(s, id));
            Ok(id)
        });
        flatten(rx.await)
    }

    /// Whether this account may create an announcement channel in `community` (`canCreateAnnouncement`: the owner, an
    /// administrator, or someone who may both manage channels and manage roles). Advisory: the instance decides again.
    pub async fn can_announce(&self, community: CommunityId) -> bool {
        let inner = self.inner.clone();
        let rx = self.run(async move {
            if is_owner(&inner, community) {
                return Ok(true);
            }
            let bits = permission_bits(inner.api(), community).await?;
            Ok(bits & PERM_ADMINISTRATOR != 0
                || (bits & PERM_MANAGE_CHANNELS != 0 && bits & PERM_MANAGE_ROLES != 0))
        });
        flatten(rx.await).unwrap_or(false)
    }

    /// The worker's `createInvite`: [`INVITE_MAX_USES`] uses over [`INVITE_TTL_DAYS`] days.
    pub async fn create_invite(&self, community: CommunityId) -> Result<MadeInvite, FlowError> {
        let inner = self.inner.clone();
        let rx = self.run(async move {
            let mut e = dilla_core::cbor::Encoder::new();
            e.array(3)
                .uint(INVITE_MAX_USES)
                .uint(INVITE_TTL_DAYS * 24 * 3600)
                .uint(0);
            let answer = inner
                .api()
                .socket_call::<r::CreateInvite>(
                    &[&community.hex()],
                    Some(e.into_vec()),
                    None,
                    false,
                )
                .await?;
            decode_invite(&answer.body).ok_or_else(|| FlowError::local("E_DECODE"))
        });
        let made = flatten(rx.await)?;
        let (url, code, expires) = (made.url.clone(), made.code.clone(), made.expires);
        self.inner.publish(move |s| {
            s.onboarding.invites.insert(
                community,
                crate::state::onboarding::HeldInvite {
                    url,
                    code,
                    expires,
                    made_at: now_s(),
                },
            );
        });
        Ok(made)
    }
}

fn flatten<T>(
    r: Result<Result<Result<T, FlowError>, ClientError>, tokio::sync::oneshot::error::RecvError>,
) -> Result<T, FlowError> {
    match r {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => Err(e.into()),
        Err(_) => Err(FlowError::local("E_STOPPED")),
    }
}

/// The worker's `joinPath`: `POST /v1/communities/{id}/join [code]`.
async fn join_path(
    api: &crate::sync::api::Api,
    community: [u8; 16],
    invite: &str,
) -> Result<(), FlowError> {
    let mut e = dilla_core::cbor::Encoder::new();
    e.array(1).text(invite);
    api.socket_call::<r::JoinCommunity>(&[&hex(&community)], Some(e.into_vec()), None, false)
        .await?;
    Ok(())
}

fn is_owner(inner: &Inner, community: CommunityId) -> bool {
    let state = inner.snapshot();
    let me = state.account.user_id;
    state
        .communities
        .iter()
        .any(|c| c.id == community && Some(c.owner) == me)
}

async fn permission_bits(
    api: &crate::sync::api::Api,
    community: CommunityId,
) -> Result<u64, FlowError> {
    let answer = api
        .socket_call::<r::GetPermissions>(&[&community.hex()], None, None, true)
        .await?;
    match Value::decode(&answer.body) {
        Ok(Value::Array(a)) => a
            .first()
            .and_then(Value::as_uint)
            .ok_or_else(|| FlowError::local("E_DECODE")),
        _ => Err(FlowError::local("E_DECODE")),
    }
}

/// roles.ts `announcementOverwrites`: `(kind, target, allow, deny)` rows; kind 0 a role, 1 a user.
async fn announcement_overwrites(
    inner: &Inner,
    api: &crate::sync::api::Api,
    community: CommunityId,
    roles: &[[u8; 16]],
) -> Result<Vec<(u64, [u8; 16], u64, u64)>, FlowError> {
    let answer = api
        .socket_call::<r::ListRoles>(&[&community.hex()], None, None, true)
        .await?;
    let everyone = everyone_role(&answer.body).ok_or_else(|| FlowError::local("E_DECODE"))?;
    let mut out = vec![(0, everyone, 0, PERM_SEND_MESSAGES)];
    for role in roles {
        if *role != everyone && !out.iter().any(|(_, t, _, _)| t == role) {
            out.push((0, *role, PERM_SEND_MESSAGES, 0));
        }
    }
    if !is_owner(inner, community) {
        let bits = permission_bits(api, community).await?;
        if bits & PERM_ADMINISTRATOR == 0
            && let Some(me) = inner.snapshot().account.user_id
        {
            out.push((1, me.0, PERM_SEND_MESSAGES, 0));
        }
    }
    check_overwrite_count(out.len())?;
    Ok(out)
}

/// Who a channel created private admits besides the owner and administrators: roles and people, each a `view_channel`
/// allow of its own in the create request.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PrivateAccess {
    pub roles: Vec<[u8; 16]>,
    pub members: Vec<UserId>,
}

/// Never the ids: only how many.
impl std::fmt::Debug for PrivateAccess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrivateAccess")
            .field("roles", &self.roles.len())
            .field("members", &self.members.len())
            .finish()
    }
}

/// controller.ts `privateOverwrites`: @everyone denied viewing, each chosen role allowed to view (@everyone skipped),
/// then each chosen person (kind 1), deduplicated, and the creator allowed to view when she holds neither ownership nor
/// administrator and is not already listed, so she keeps the channel she made.
async fn private_overwrites(
    inner: &Inner,
    api: &crate::sync::api::Api,
    community: CommunityId,
    private: &PrivateAccess,
) -> Result<Vec<(u64, [u8; 16], u64, u64)>, FlowError> {
    let answer = api
        .socket_call::<r::ListRoles>(&[&community.hex()], None, None, true)
        .await?;
    let everyone = everyone_role(&answer.body).ok_or_else(|| FlowError::local("E_DECODE"))?;
    let mut out = vec![(0, everyone, 0, PERM_VIEW_CHANNEL)];
    let listed = |out: &[(u64, [u8; 16], u64, u64)], kind: u64, target: &[u8; 16]| {
        out.iter().any(|(k, t, _, _)| *k == kind && t == target)
    };
    for role in &private.roles {
        if *role != everyone && !listed(&out, 0, role) {
            out.push((0, *role, PERM_VIEW_CHANNEL, 0));
        }
    }
    for member in &private.members {
        if !listed(&out, 1, &member.0) {
            out.push((1, member.0, PERM_VIEW_CHANNEL, 0));
        }
    }
    if !is_owner(inner, community) {
        let bits = permission_bits(api, community).await?;
        if bits & PERM_ADMINISTRATOR == 0
            && let Some(me) = inner.snapshot().account.user_id
            && !listed(&out, 1, &me.0)
        {
            out.push((1, me.0, PERM_VIEW_CHANNEL, 0));
        }
    }
    check_overwrite_count(out.len())?;
    Ok(out)
}

/// routes.ts `OVERWRITES_PER_CREATE_MAX`: a create carries at most this many overwrites.
pub const OVERWRITES_PER_CREATE_MAX: usize = 100;

fn check_overwrite_count(n: usize) -> Result<(), FlowError> {
    if n > OVERWRITES_PER_CREATE_MAX {
        return Err(FlowError::local("E_BAD_INPUT"));
    }
    Ok(())
}

/// `GET /v1/communities/{id}/roles`: the @everyone role is the one at position 0.
fn everyone_role(raw: &[u8]) -> Option<[u8; 16]> {
    let Value::Array(rows) = Value::decode(raw).ok()? else {
        return None;
    };
    rows.iter().find_map(|row| {
        let a = row.as_array()?;
        (a.get(3)?.as_uint()? == 0)
            .then(|| <[u8; 16]>::try_from(a.first()?.as_bytes()?).ok())
            .flatten()
    })
}

/// `encodeURIComponent` for one path segment, as the transport encodes its arguments.
fn path_segment(arg: &str) -> String {
    let mut out = String::with_capacity(arg.len());
    for b in arg.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A create's answer: its first element, a 16-byte id.
fn first_id(raw: &[u8]) -> Option<[u8; 16]> {
    match Value::decode(raw).ok()? {
        Value::Array(a) => <[u8; 16]>::try_from(a.first()?.as_bytes()?).ok(),
        _ => None,
    }
}

/// routes.ts `createInvite`: `[invite_id, code, url, expires]`; the url must be the landing of the answered code.
fn decode_invite(raw: &[u8]) -> Option<MadeInvite> {
    let Value::Array(a) = Value::decode(raw).ok()? else {
        return None;
    };
    if a.len() < 4 {
        return None;
    }
    let code = a[1].as_text()?.to_owned();
    let url = a[2].as_text()?.to_owned();
    let parsed = url::Url::parse(&url).ok()?;
    let landing = format!("/i/{}", path_segment(&code));
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.path() != landing
        || parsed.query().is_some()
        || parsed.fragment().is_some()
    {
        return None;
    }
    Some(MadeInvite {
        url,
        code,
        expires: a[3].as_uint()?,
    })
}

/// Create.tsx `rememberMade`: this session made `channel`.
fn remember_made(state: &mut crate::state::AppState, channel: ChannelId) {
    state.made_channels.insert(channel);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A channel this client made is remembered (Create.tsx `madeHere`), and only that one.
    #[test]
    fn a_made_channel_is_remembered() {
        let mut s = crate::state::AppState::default();
        remember_made(&mut s, ChannelId([1; 16]));
        assert!(s.made_channels.contains(&ChannelId([1; 16])));
        assert!(!s.made_channels.contains(&ChannelId([2; 16])));
    }

    /// Integration 3, step 0 item 4: an instance served under a base path mints `<base URL>/i/<code>` (dillad
    /// invites.go `NewInvites`): the link names that instance, base path included, when the base is the instance's own
    /// canonical base path; nothing else is loosened.
    #[test]
    fn a_base_path_invite_names_its_instance() {
        let ok = parse_invite_link("https://host.example/dilla/i/AB_12-x", false).unwrap();
        assert_eq!(ok.instance.as_str(), "https://host.example/dilla/");
        assert_eq!(ok.code, "AB_12-x");
        let deep = parse_invite_link("https://host.example/a/b/i/AB/", false).unwrap();
        assert_eq!(deep.instance.as_str(), "https://host.example/a/b/");
        use InviteLinkError::*;
        for (link, why) in [
            // A base the instance check refuses or rewrites is no instance's own base.
            ("https://host.example/assets/i/AB", Invalid),
            ("https://host.example/welcome/i/AB", Invalid),
            (
                "https://host.example/c/0123456789abcdef0123456789abcdef/i/AB",
                Invalid,
            ),
            ("https://host.example/i/AB/i/CD", Invalid),
            ("https://host.example/dilla/i/AB?", Credentials),
            ("https://host.example/dilla/i/AB#", Credentials),
            ("https://host.example/dil%2fla/i/AB", Invalid),
            ("https://host.example/dilla/i/A%2fB", Invalid),
            ("http://host.example/dilla/i/AB", Insecure),
            ("https://host.example/dilla/x/AB", Invalid),
        ] {
            assert_eq!(parse_invite_link(link, false), Err(why), "{link}");
        }
    }

    #[test]
    fn invite_links_follow_canonical_instance() {
        let ok = parse_invite_link(" https://dilla.example/i/AB_12-x ", false).unwrap();
        assert_eq!(ok.instance.as_str(), "https://dilla.example/");
        assert_eq!(ok.code, "AB_12-x");
        assert_eq!(
            parse_invite_link("https://dilla.example:8443/i/AB/", false)
                .unwrap()
                .instance
                .as_str(),
            "https://dilla.example:8443/"
        );
        use InviteLinkError::*;
        for (link, why) in [
            ("http://dilla.example/i/AB", Insecure),
            ("http://127.0.0.1:8453/i/AB", Insecure),
            ("https://evil@dilla.example/i/AB", Credentials),
            ("https://user:pw@dilla.example/i/AB", Credentials),
            ("https://dilla.example/i/AB?x=1", Credentials),
            ("https://dilla.example/i/AB#x", Credentials),
            ("https://dilla.example/i/A%2fB", Invalid),
            ("https://dilla.example/%2e%2e/i/AB", Invalid),
            ("https://dilla.example/i/A B", Invalid),
            ("https://dilla.example./i/AB", Invalid),
            ("https://dilla.example/welcome", Invalid),
            ("https://dilla.example/i/", Invalid),
            ("https://dilla.example/i/a.b", Invalid),
            ("AB12", Invalid),
            ("javascript:alert(1)", Invalid),
        ] {
            assert_eq!(parse_invite_link(link, false), Err(why), "{link}");
        }
        let long = format!("https://dilla.example/i/{}", "a".repeat(129));
        assert_eq!(parse_invite_link(&long, false), Err(Invalid));
        // Loopback http only when allowed (debug builds).
        for host in ["127.0.0.1:8453", "[::1]:8453", "localhost"] {
            assert!(
                parse_invite_link(&format!("http://{host}/i/AB"), true).is_ok(),
                "{host}"
            );
        }
        assert_eq!(
            parse_invite_link("http://10.0.0.1/i/AB", true),
            Err(Insecure)
        );
    }

    #[cfg(unix)] // its one caller is the Unix key-file test
    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
            "../../../target/t25-unit-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn the_key_file_is_private_and_never_follows_a_link() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = scratch("keyfile");
        // An existing world-readable file ends up 0600 with only the key.
        let path = dir.join("key.txt");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_key_file(&path, b"KEY").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"KEY");
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        // A symlink at the path is replaced, and its target is untouched.
        let target = dir.join("target.txt");
        std::fs::write(&target, b"target").unwrap();
        let link = dir.join("link.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();
        write_key_file(&link, b"KEY").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"target");
        assert!(
            !std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::metadata(&link).unwrap().mode() & 0o777, 0o600);
        // No temporary file is left behind.
        let left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(left.is_empty());
        // A failure (no such directory) is an error, not silence.
        assert!(write_key_file(&dir.join("missing/key.txt"), b"KEY").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_create_carries_at_most_100_overwrites() {
        assert!(check_overwrite_count(100).is_ok());
        assert_eq!(check_overwrite_count(101).unwrap_err().code, "E_BAD_INPUT");
    }

    #[test]
    fn usernames_follow_handle_go() {
        for ok in ["ada", "Ada", " a.b_c-d ", "abc", &"a".repeat(32)] {
            assert!(username_ok(ok), "{ok}");
        }
        for bad in ["ab", ".ada", "ada.", "a b", "ådå", &"a".repeat(33), ""] {
            assert!(!username_ok(bad), "{bad}");
        }
        assert_eq!(username_of("  Ada "), "ada");
    }

    #[test]
    fn passwords_count_code_points() {
        assert!(!password_ok("elevenchars"));
        assert!(password_ok("twelve chars"));
        assert!(password_ok("ååååååååååå å"));
        assert!(!password_ok("åååååå"));
    }

    // invite.test.ts
    #[test]
    fn invite_codes_come_out_of_links() {
        assert_eq!(extract_invite_code("  abc123 "), "abc123");
        assert_eq!(extract_invite_code("https://dilla.test/i/Z4RS?x=1"), "Z4RS");
        assert_eq!(extract_invite_code("https://dilla.test/i/a%20b"), "a b");
        assert_eq!(
            extract_invite_code("https://dilla.test/welcome?invite=xyz&a=1"),
            "xyz"
        );
        assert_eq!(
            extract_invite_code("https://dilla.test/welcome?a=1&invite=x+y"),
            "x y"
        );
        assert_eq!(
            extract_invite_code("https://dilla.test/i/%E0%A4%A"),
            "%E0%A4%A"
        );
        assert_eq!(extract_invite_code(""), "");
    }

    // Create.test.ts nameProblem, channelName
    #[test]
    fn names_are_checked_and_slugged() {
        assert_eq!(name_problem("  ", 255), Some(NameProblem::Empty));
        assert_eq!(name_problem(&"x".repeat(256), 255), Some(NameProblem::Long));
        assert_eq!(name_problem(&"å".repeat(50), 100), None);
        assert_eq!(name_problem(&"å".repeat(51), 100), Some(NameProblem::Long));
        assert_eq!(name_problem("a\tb", 255), Some(NameProblem::Control));
        assert_eq!(name_problem(" Midgard ", 255), None);
        assert_eq!(
            channel_name(NewChannelKind::Text, "  Ship  Talk "),
            "ship-talk"
        );
        assert_eq!(
            channel_name(NewChannelKind::Announcement, "News Desk"),
            "news-desk"
        );
        assert_eq!(
            channel_name(NewChannelKind::Voice, "  Late   Night "),
            "Late Night"
        );
        assert_eq!(
            channel_name(NewChannelKind::Category, " Text Channels "),
            "Text Channels"
        );
    }

    #[test]
    fn text_channel_names_are_slugs() {
        assert_eq!(slug_channel_name("Jimbo's Guns"), "jimbos-guns");
        assert_eq!(slug_channel_name("  a  b  "), "a-b");
        assert_eq!(slug_channel_name("--x--"), "x");
        assert_eq!(slug_channel_name("a - - b"), "a-b");
        assert_eq!(slug_channel_name("Café_2"), "café_2");
        assert_eq!(slug_channel_name("😀🎉"), "");
        // Marks stay: a decomposed "café" is the composed one, and vowel signs are part of their word.
        assert_eq!(slug_channel_name("cafe\u{301} Bar"), "caf\u{e9}-bar");
        assert_eq!(slug_channel_name("नमस्ते दुनिया"), "नमस्ते-दुनिया");
        assert_eq!(slug_channel_name("สวัสดี"), "สวัสดี");
        // Typing keeps the hyphen a space just made, and a leading one never starts.
        assert_eq!(slug_while_typing("jimbo "), "jimbo-");
        assert_eq!(slug_while_typing(" -a"), "a");
        // The stored form of the empty slug is refused as an empty name.
        assert_eq!(
            name_problem(&channel_name(NewChannelKind::Text, "😀"), 100),
            Some(NameProblem::Empty)
        );
        assert_eq!(
            channel_name(NewChannelKind::Voice, "Jimbo's Pond"),
            "Jimbo's Pond"
        );
        assert_eq!(
            channel_name(NewChannelKind::Category, "Jimbo's Pond"),
            "Jimbo's Pond"
        );
    }

    #[test]
    fn next_position_skips_the_afk_reservation() {
        assert_eq!(next_position([]), 0);
        assert_eq!(next_position([0, 3, 1]), 4);
        assert_eq!(next_position([2, AFK_BUILTIN_POSITION]), 3);
    }

    // recovery-file.test.ts instanceSlug
    #[test]
    fn instance_slugs() {
        assert_eq!(instance_slug("Midgard Crew"), "midgard-crew");
        assert_eq!(instance_slug("dilla.test"), "dilla.test");
        assert_eq!(instance_slug("..--a//b--.."), "a-b");
        assert_eq!(instance_slug("///"), "dilla");
        assert_eq!(instance_slug(&"a".repeat(80)).len(), 64);
        assert_eq!(instance_slug("\u{202e}evil"), "evil");
    }

    #[test]
    fn recovery_keys_group_and_never_print() {
        let key = RecoveryKey::new(Zeroizing::new("ABCD".repeat(13))).unwrap();
        assert_eq!(key.groups().count(), 13);
        assert!(key.groups().all(|g| g == "ABCD"));
        assert_eq!(format!("{key:?}"), "RecoveryKey(52 characters)");
        assert_eq!(key.hyphenated().matches('-').count(), 12);
        let file = recovery_key_file("k.txt".into(), "Intro", &key);
        assert_eq!(
            file.text.as_str(),
            format!("Intro\n\n{}\n", key.hyphenated().as_str())
        );
        assert!(RecoveryKey::new(Zeroizing::new("ABC".into())).is_err());
    }

    // recovery-key.test.ts
    #[test]
    fn typed_keys_normalise_as_the_core() {
        assert_eq!(
            normalise_recovery_key(" ab-cd\u{2013}ef\u{2014}gh\n").as_str(),
            "ABCDEFGH"
        );
        assert_eq!(normalise_recovery_key("iIlLoO").as_str(), "111100");
        assert_eq!(
            normalise_recovery_key("abcd-efgh").as_str(),
            dilla_core::identity::recovery_key_normalise("abcd-efgh")
        );
    }

    #[test]
    fn refusals_follow_refusal_view() {
        let st = |status, code: &str| HttpError::Status {
            status,
            code: Some(code.into()),
            retry_after_ms: None,
            rule: None,
            usage: None,
        };
        assert_eq!(
            refusal(&st(404, "E_INVITE_INVALID"), true),
            SignupError::InviteInvalid
        );
        assert_eq!(
            refusal(&st(409, "E_INVALID_REQUEST"), true),
            SignupError::UsernameTaken
        );
        assert_eq!(
            refusal(&st(400, "E_INVALID_REQUEST"), true),
            SignupError::DetailsRefused
        );
        assert_eq!(refusal(&st(403, "E_FORBIDDEN"), true), SignupError::Closed);
        assert!(matches!(
            refusal(&st(429, "E_RATE_LIMITED"), true),
            SignupError::RateLimited { .. }
        ));
        // Task 28 item 22: the refusal's delay comes through.
        assert_eq!(
            refusal(
                &HttpError::Status {
                    status: 429,
                    code: Some("E_RATE_LIMITED".into()),
                    retry_after_ms: Some(2500),
                    rule: None,
                    usage: None,
                },
                true
            ),
            SignupError::RateLimited {
                retry_after_ms: Some(2500)
            }
        );
        assert_eq!(refusal(&st(503, "E_HTTP"), true), SignupError::Stalled);
        // A proxy's "too many attempts" is not the instance's: the account may exist.
        let proxy = HttpError::Status {
            status: 429,
            code: None,
            retry_after_ms: Some(2500),
            rule: None,
            usage: None,
        };
        assert_eq!(refusal(&proxy, true), SignupError::Stalled);
        assert!(matches!(
            refusal(&proxy, false),
            SignupError::RateLimited { .. }
        ));
        assert_eq!(
            refusal(&HttpError::Transport("x".into()), true),
            SignupError::Stalled
        );
        assert_eq!(
            refusal(&HttpError::Transport("x".into()), false),
            SignupError::Network
        );
        assert_eq!(
            refusal(&st(418, "E_TEAPOT"), true),
            SignupError::Other("E_TEAPOT".into())
        );
    }

    #[test]
    fn pending_joins_round_trip_through_settings() {
        let row = serde_json::json!({ "communityId": "00".repeat(15) + "0a", "invite": "abc" })
            .to_string();
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(2);
        e.array(2).text("other").text("x");
        e.array(2).text(PENDING_JOIN_KEY).text(&row);
        let mut id = [0u8; 16];
        id[15] = 10;
        assert_eq!(
            stored_pending_join(&e.into_vec()),
            Some((CommunityId(id), "abc".to_owned()))
        );
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(1)
            .array(2)
            .text(PENDING_JOIN_KEY)
            .text("{\"communityId\":\"zz\"}");
        assert_eq!(stored_pending_join(&e.into_vec()), None);
    }

    #[test]
    fn instance_documents_decode() {
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(11)
            .uint(1)
            .uint(1)
            .uint(1)
            .bytes(&[7; 16])
            .uint(3)
            .text("dilla.test")
            .uint(0);
        e.array(2).uint(0).uint(1);
        e.uint(1).null().bytes(&[9; 32]);
        let info = InstanceInfo::decode(&e.into_vec()).unwrap();
        assert_eq!(info.name, "dilla.test");
        assert_eq!(info.registration_mode, RegistrationMode::InviteOnly);
        assert!(info.password_signup && info.totp && !info.passkeys);
        assert_eq!(info.external_sender, [9; 32]);
    }

    #[test]
    fn invite_answers_must_land_on_their_code() {
        let enc = |url: &str| {
            let mut e = dilla_core::cbor::Encoder::new();
            e.array(4).bytes(&[1; 16]).text("AB12").text(url).uint(99);
            e.into_vec()
        };
        assert_eq!(
            decode_invite(&enc("https://dilla.test/i/AB12")),
            Some(MadeInvite {
                url: "https://dilla.test/i/AB12".into(),
                code: "AB12".into(),
                expires: 99
            })
        );
        assert_eq!(decode_invite(&enc("https://dilla.test/i/OTHER")), None);
        assert_eq!(decode_invite(&enc("javascript:alert(1)")), None);
        assert_eq!(decode_invite(&enc("https://dilla.test/i/AB12#x")), None);
    }

    use crate::testing::scratch::ScratchDir;

    /// An instance whose answers a test sets, and a sign-up there that [`Asking::app`] opens as a new start of the app does.
    struct Asking {
        cfg: InstanceConfig,
        kc: Arc<crate::keychain::MemoryKeychain>,
        answers: Arc<Mutex<Answers>>,
        _dir: ScratchDir,
    }

    struct Answers {
        instance: [u8; 16],
        account: (u16, Vec<u8>),
        list: (u16, Vec<u8>),
        /// What the device's proof gets; `(200, _)` is a session for the device that asks.
        session: (u16, Vec<u8>),
        /// The scope of that session, and whether it names another device.
        scope: u64,
        for_another: bool,
        /// So many of the next questions that carry a session are answered with a 401.
        sessions_refused: usize,
        asked: Vec<(String, Instant)>,
    }

    impl Asking {
        async fn new() -> Self {
            use crate::client::tests::{SILENT, challenge_answer, http_host, refusal};
            let answers = Arc::new(Mutex::new(Answers {
                instance: [1; 16],
                account: (502, Vec::new()),
                list: (200, Vec::new()),
                session: (401, refusal("E_UNAUTHENTICATED")),
                scope: 0,
                for_another: false,
                sessions_refused: 0,
                asked: Vec::new(),
            }));
            let of = answers.clone();
            let server = http_host(move |r| {
                let mut a = of.lock().unwrap();
                a.asked
                    .push((format!("{} {}", r.method, r.path), Instant::now()));
                match r.path.as_str() {
                    "/v1/instance" => (200, document(a.instance)),
                    "/v1/accounts" => a.account.clone(),
                    p if p.ends_with("/sessions/challenge") => (200, challenge_answer()),
                    p if p.ends_with("/sessions") && a.session.0 == 200 => {
                        let mut device = unhex16(p.split('/').nth(3).unwrap()).unwrap();
                        device[0] ^= u8::from(a.for_another);
                        let mut e = dilla_core::cbor::Encoder::new();
                        e.array(7).text("opened").uint(a.scope).bytes(&[2; 16]);
                        e.bytes(&device).uint(1 << 40).uint(1 << 40).uint(1);
                        (200, e.into_vec())
                    }
                    p if p.ends_with("/sessions") => a.session.clone(),
                    _ if r.bearer && a.sessions_refused > 0 => {
                        a.sessions_refused -= 1;
                        (401, Vec::new())
                    }
                    "/v1/accounts/me" => {
                        let mut e = dilla_core::cbor::Encoder::new();
                        e.array(2).bytes(&[2; 16]).text("ada");
                        (200, e.into_vec())
                    }
                    p if p.ends_with("/device-list") => a.list.clone(),
                    _ => (SILENT, Vec::new()),
                }
            })
            .await;
            let dir = ScratchDir::in_temp("signup");
            let cfg = crate::instances::Instances::load(&dir)
                .unwrap()
                .add(server)
                .unwrap();
            Self {
                cfg,
                kc: Arc::new(crate::keychain::MemoryKeychain::new()),
                answers,
                _dir: dir,
            }
        }

        fn app(&self) -> Signup {
            Signup::new(self.cfg.clone(), self.kc.clone()).unwrap()
        }

        /// A sign-up whose request was sent and never answered; the app closes on it.
        async fn sent(&self) {
            let mut app = self.app();
            app.begin().await.expect("keys");
            let sent = app.submit("", "ada", Some("a long password")).await;
            assert_eq!(sent, Err(SignupError::Stalled));
        }

        /// The instance makes the account at the next request.
        fn makes_it(&self) {
            let mut e = dilla_core::cbor::Encoder::new();
            e.array(4).bytes(&[2; 16]).bytes(&[3; 16]).text("opened");
            e.uint(1 << 40);
            self.answers.lock().unwrap().account = (200, e.into_vec());
        }

        /// When `what` was asked.
        fn at(&self, what: &str) -> Vec<Instant> {
            let answers = self.answers.lock().unwrap();
            let asked = answers.asked.iter().filter(|(a, _)| a.ends_with(what));
            asked.map(|(_, at)| *at).collect()
        }
    }

    fn document(id: [u8; 16]) -> Vec<u8> {
        let mut e = dilla_core::cbor::Encoder::new();
        e.array(11).null().null().null().bytes(&id);
        e.uint(1).text("home").uint(1).array(1).uint(0);
        e.uint(1).null().bytes(&crate::client::tests::seed_signer());
        e.into_vec()
    }

    /// The answer was lost, and the instance says twice that it does not know the device: that is no proof, so the keys
    /// stay. The next request carries the same ones; only the person's own decision drops them.
    #[tokio::test]
    async fn keys_are_kept_when_the_instance_does_not_know_them() {
        let host = Asking::new().await;
        host.sent().await;
        let mut app = host.app();
        let keys = app.identity().unwrap().device_id;
        assert!(keys.is_some());
        assert_eq!(app.reset(), Err(SignupError::Stalled));
        assert_eq!(app.begin().await.err(), Some(SignupError::Stalled));

        assert_eq!(app.resume().await, Ok(Resumed::NotKnown));
        let asked = host.at("/sessions");
        assert_eq!(asked.len(), 2);
        assert!(asked[1] - asked[0] >= REVOKE_CONFIRM);
        drop(app);

        // Somebody else has the name, or the instance is wrong again: the doubt stays with the keys.
        for code in ["E_INVALID_REQUEST", "E_FORBIDDEN"] {
            let status = if code == "E_FORBIDDEN" { 403 } else { 409 };
            let answer = (status, crate::client::tests::refusal(code));
            host.answers.lock().unwrap().account = answer;
            let mut app = host.app();
            let refused = app.submit("", "ada", Some("a long password")).await;
            assert!(refused.is_err_and(|e| e != SignupError::Stalled), "{code}");
            assert_eq!(app.held(), Ok(Held::Unsure), "{code}");
            assert_eq!(app.identity().unwrap().device_id, keys, "{code}");
        }

        let mut app = host.app();
        app.start_over().expect("the person's own decision");
        assert_eq!(app.held(), Ok(Held::Nothing));
        app.begin().await.expect("new keys");
        assert_ne!(app.identity().unwrap().device_id, keys);
        app.reset().expect("never sent");
    }

    /// The first request made the account after all: the next one is refused for its own name, and the device's key finds
    /// the account.
    #[tokio::test]
    async fn a_name_that_is_ones_own_finishes_the_account() {
        let host = Asking::new().await;
        host.sent().await;
        {
            let mut answers = host.answers.lock().unwrap();
            answers.account = (409, crate::client::tests::refusal("E_INVALID_REQUEST"));
            answers.session.0 = 200;
        }
        let mut app = host.app();
        let done = app.submit("", "ada", Some("a long password")).await;
        assert_eq!(done.map(|s| s.username), Ok("ada".into()));
        assert_eq!(app.held(), Ok(Held::Nothing));
        let again = host.app().resume().await;
        assert!(matches!(again, Ok(Resumed::Done(_))), "{again:?}");
    }

    /// The session of an account that was found ran out before it was finished, in either half: the device's key opens
    /// another. A session that is refused as soon as it is opened is not asked about for ever.
    #[tokio::test]
    async fn a_session_that_ran_out_is_opened_again() {
        let host = Asking::new().await;
        host.sent().await;
        host.answers.lock().unwrap().session.0 = 200;
        let ran_out = |half: &'static str| {
            let mut app = host.app();
            app.with_core(|c| c.session_store("old", 1, 1)).unwrap();
            let phase = app.identity().unwrap().phase;
            assert_eq!(phase, if half == "keys" { 1 } else { 2 });
            host.answers.lock().unwrap().sessions_refused = 1;
            app
        };
        let mut app = ran_out("keys");
        host.answers.lock().unwrap().sessions_refused = 2;
        assert_eq!(app.resume().await, Err(SignupError::Stalled));
        assert_eq!(app.held(), Ok(Held::Unsure));
        drop(app);

        let mut app = ran_out("keys");
        assert!(matches!(app.resume().await, Ok(Resumed::Done(_))));
        drop(app);

        // The same after the account was finished and before its device list was published.
        let host = Asking::new().await;
        host.sent().await;
        let mut app = host.app();
        app.with_core(|c| c.session_store("old", 1, 1)).unwrap();
        let signer = crate::client::tests::seed_signer();
        app.complete(&[2; 16], "ada", 1, &signer).unwrap();
        host.answers.lock().unwrap().sessions_refused = 1;
        assert_eq!(app.resume().await, Err(SignupError::Stalled));
        assert_eq!(app.held(), Ok(Held::Unfinished));
        host.answers.lock().unwrap().session.0 = 200;
        let done = app.resume().await;
        assert!(matches!(done, Ok(Resumed::Done(_))), "{done:?}");
    }

    /// The instance made the account and refused its device list: the keys are the only way into it, so nothing but the
    /// person's own decision drops them, no second request goes out, and every refusal means "try again".
    #[tokio::test]
    async fn an_account_that_is_made_and_not_finished_is_held() {
        use crate::client::tests::refusal;
        let host = Asking::new().await;
        host.makes_it();
        host.answers.lock().unwrap().list = (403, refusal("E_FORBIDDEN"));
        let mut app = host.app();
        app.begin().await.expect("keys");
        for _ in 0..2 {
            let answer = app.submit("", "ada", Some("a long password")).await;
            assert_eq!(answer, Err(SignupError::Stalled));
            assert_eq!(app.held(), Ok(Held::Unfinished));
        }
        assert_eq!(host.at("/v1/accounts").len(), 1);
        assert_eq!(app.resume().await, Err(SignupError::Stalled));
        assert_eq!(app.reset(), Err(SignupError::Stalled));
        assert_eq!(app.begin().await.err(), Some(SignupError::Stalled));
        let keys = app.identity().unwrap().device_id;

        app.start_over().expect("the person's own decision");
        assert_eq!(app.held(), Ok(Held::Nothing));
        assert_eq!(app.resume().await, Ok(Resumed::Fresh));
        app.begin().await.expect("new keys");
        assert_ne!(app.identity().unwrap().device_id, keys);
        // The new keys are the ones that the next start of the app finds.
        let own = app.identity().unwrap().device_id;
        let cfg = app.config().clone();
        drop(app);
        let mut app = Signup::new(cfg, host.kc.clone()).unwrap();
        assert_eq!(app.identity().unwrap().device_id, own);
    }

    /// A store that is finished, or was never this sign-up's, is not emptied by "Start over", also not when the function
    /// that empties it is called directly: whatever the device list and an old note say.
    #[tokio::test]
    async fn no_finished_account_is_ever_dropped() {
        /// An account that is finished here.
        async fn finished(host: &Asking) -> Signup {
            host.makes_it();
            let mut app = host.app();
            app.begin().await.expect("keys");
            let made = app.submit("", "ada", Some("a long password")).await;
            assert_eq!(made.map(|s| s.username), Ok("ada".into()));
            app
        }
        /// A sign-in to another account on `app`'s store, whose device list was not published.
        fn signed_in(app: &mut Signup) {
            use crate::sync::value;
            let store = rusqlite::Connection::open_in_memory().unwrap();
            let mut other = ClientCore::open(Arc::new(Mutex::new(store))).unwrap();
            let key = other.signup_begin(&[1; 16]).unwrap();
            let signer = crate::client::tests::seed_signer();
            let list = other
                .signup_complete(&[2; 16], "dag", 1, &signer)
                .expect("the other account");
            let sealed = value::decode(&other.sealed_objects().unwrap()).unwrap();
            let sealed = value::arr(&sealed, 3).unwrap();
            let root = value::bytes(&sealed[0]).unwrap();
            app.with_core(|c| {
                c.enrol_begin(&[1; 16])?;
                c.enrol_registered(&[2; 16])?;
                c.enrol_complete(&key, &root, &[], &list, "dag", 2)
            })
            .expect("the sign-in");
        }
        async fn stays(mut app: Signup, case: &str) {
            let before = app.identity().unwrap();
            assert_eq!((before.phase, before.list_published), (2, false), "{case}");
            assert_eq!(app.held(), Ok(Held::Nothing), "{case}");
            assert_eq!(app.drop_account(), Err(SignupError::Stalled), "{case}");
            assert_eq!(app.start_over(), Ok(()), "{case}");
            let done = app.resume().await;
            assert!(matches!(done, Ok(Resumed::Done(_))), "{case}: {done:?}");
            let after = app.identity().unwrap();
            assert_eq!(after.device_id, before.device_id, "{case}");
        }

        let host = Asking::new().await;
        let mut app = finished(&host).await;
        app.with_core(|c| c.device_list_drop()).unwrap();
        stays(app, "a revocation failed").await;

        let host = Asking::new().await;
        host.makes_it();
        host.answers.lock().unwrap().list = (502, Vec::new());
        let mut app = host.app();
        app.begin().await.expect("keys");
        let made = app.submit("", "ada", Some("a long password")).await;
        assert_eq!(made, Err(SignupError::Stalled));
        app.with_core(|c| c.setting_delete(ACCOUNT_SENT_KEY))
            .unwrap();
        stays(app, "no note, as an app before alpha.51 leaves it").await;

        // Another account of the instance, on a store where the app was stopped while a sign-up was given up.
        for note in [None, Some(NOT_SENT), Some(SENT), Some(SENT_AGAIN)] {
            let host = Asking::new().await;
            host.sent().await;
            let mut app = host.app();
            let of_old = app.with_core(|c| c.settings()).unwrap();
            let of_old = stored_setting(&of_old, ACCOUNT_SENT_KEY).unwrap();
            app.with_core(|c| c.signup_reset()).unwrap();
            let note = note.map(|n| of_old.replacen(SENT, n, 1));
            app.with_core(|c| match &note {
                None => c.setting_delete(ACCOUNT_SENT_KEY),
                Some(note) => c.setting_put(ACCOUNT_SENT_KEY, note),
            })
            .unwrap();
            signed_in(&mut app);
            stays(app, &format!("a sign-in, with the note {note:?}")).await;
        }
    }

    /// The store is emptied where it is: the instance keeps its place in the list, also with a lower one free, and its
    /// window keeps its hold. An instance that another window holds is left alone.
    #[tokio::test]
    async fn starting_over_leaves_the_instance_in_its_window() {
        let host = Asking::new().await;
        let root = host.cfg.data_dir.ancestors().nth(2).unwrap().to_path_buf();
        let mut instances = crate::instances::Instances::load(&root).unwrap();
        let server = |n: u8| url::Url::parse(&format!("https://{n}.dilla.test/")).unwrap();
        let mine = instances.add(server(1)).unwrap();
        instances.remove(host.cfg.id).unwrap();
        assert!(host.cfg.id.0 < mine.id.0, "a lower place is free");
        let window = instances.hold(mine.id).unwrap();

        let mut app = Signup::new(mine.clone(), host.kc.clone()).unwrap();
        app.hold_for_test([1; 16], Held::Unfinished);
        let keys = app.identity().unwrap().device_id;
        assert_eq!(app.start_over(), Err(SignupError::InUse));
        assert_eq!(app.held(), Ok(Held::Unfinished));
        assert_eq!(app.identity().unwrap().device_id, keys);

        app.window_holds_it(true);
        assert_eq!(app.start_over(), Ok(()));
        assert_eq!(app.held(), Ok(Held::Nothing));
        assert_eq!(app.identity().unwrap().phase, 0);
        let listed = crate::instances::Instances::load(&root).unwrap();
        let [listed] = listed.list() else {
            panic!("one instance")
        };
        assert_eq!((listed.id, &listed.server), (mine.id, &mine.server));
        assert_eq!(app.config().id, mine.id);
        drop(window);
    }

    /// An unfinished account of `host` that was given up while its folder could not go. The answer lets it go again.
    #[cfg(unix)]
    fn given_up_with_a_stuck_folder(host: &Asking) -> (Signup, impl Fn()) {
        use std::os::unix::fs::PermissionsExt as _;
        let mut app = host.app();
        app.hold_for_test([1; 16], Held::Unfinished);
        let stuck = host.cfg.data_dir.join("stuck");
        std::fs::create_dir(&stuck).unwrap();
        std::fs::write(stuck.join("file"), b"x").unwrap();
        let mode = move |m| {
            std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(0o500);
        assert_eq!(app.start_over(), Ok(()));
        assert!(host.kc.accounts().is_empty(), "the key is gone");
        (app, move || mode(0o700))
    }

    /// The key is gone and the folder could not go: the account is given up all the same, and the rest goes before the
    /// store is opened again.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_that_stayed_goes_before_the_next_open() {
        let host = Asking::new().await;
        let (mut app, let_go) = given_up_with_a_stuck_folder(&host);
        assert!(matches!(app.held(), Err(SignupError::Store(_))));
        let_go();
        assert_eq!(app.held(), Ok(Held::Nothing));
        assert!(!host.cfg.data_dir.join("stuck").exists());
    }

    /// Until then another window may have set the instance up afresh: its key and its store stay, whether that window is
    /// still there or not.
    #[cfg(unix)]
    #[tokio::test]
    async fn what_is_set_up_after_a_folder_stayed_is_not_touched() {
        let host = Asking::new().await;
        let (mut app, let_go) = given_up_with_a_stuck_folder(&host);
        let_go();
        std::fs::remove_dir_all(&host.cfg.data_dir).unwrap();
        let root = host.cfg.data_dir.ancestors().nth(2).unwrap();
        let instances = crate::instances::Instances::load(root).unwrap();
        let window = instances.hold(host.cfg.id).unwrap();
        host.makes_it();
        let mut second = host.app();
        second.window_holds_it(true);
        second.begin().await.expect("keys");
        let made = second.submit("", "ada", Some("a long password")).await;
        made.expect("an account");
        let device = second.identity().unwrap().device_id;
        drop(second);
        let keys = host.kc.accounts();
        assert_eq!(keys.len(), 1);

        assert_eq!(app.resume().await, Err(SignupError::InUse));
        assert_eq!(host.kc.accounts(), keys);
        drop(window);
        let there = app.resume().await;
        assert!(matches!(there, Ok(Resumed::Done(_))), "{there:?}");
        assert_eq!(host.kc.accounts(), keys);
        assert_eq!(app.identity().unwrap().device_id, device);
    }

    /// The place in the list went to another server meanwhile: nothing of it is opened or deleted.
    #[tokio::test]
    async fn a_place_that_another_server_got_is_left_alone() {
        let host = Asking::new().await;
        let mut app = host.app();
        app.hold_for_test([1; 16], Held::Unfinished);
        // A folder whose store is open cannot go on Windows.
        app.core = None;
        let root = host.cfg.data_dir.ancestors().nth(2).unwrap();
        let mut instances = crate::instances::Instances::load(root).unwrap();
        instances.remove(host.cfg.id).unwrap();
        let other = url::Url::parse("https://other.dilla.test/").unwrap();
        let other = instances.add(other).unwrap();
        assert_eq!(other.id, host.cfg.id);
        drop(open_store(&other, host.kc.as_ref()).unwrap());
        let keys = host.kc.accounts();
        assert!(matches!(app.drop_account(), Err(SignupError::Store(_))));
        assert_eq!(host.kc.accounts(), keys);
        assert!(other.data_dir.join(crate::store::DB_FILE).exists());
    }

    /// A sign-in that was closed at the recovery key holds the key of no account: a sign-up starts afresh over it.
    #[tokio::test]
    async fn a_sign_in_that_was_cut_short_is_no_hindrance() {
        let host = Asking::new().await;
        let mut app = host.app();
        app.with_core(|c| {
            c.enrol_begin(&[1; 16])?;
            c.enrol_registered(&[2; 16])?;
            c.session_store("pending", 1 << 40, 1 << 40)
        })
        .unwrap();
        assert_eq!(app.resume().await, Ok(Resumed::Fresh));
        assert_eq!(app.identity().unwrap().phase, 0);
        assert_eq!(app.stored_session(), Ok(None));
        app.begin().await.expect("keys");
    }

    /// Which request made the account is not known once a second one went out, so the person is told the name it has: once,
    /// and not when there was only one, or when the last one is known to have made it.
    #[tokio::test]
    async fn an_account_found_after_a_second_request_says_so() {
        let again = |done: Result<Resumed, SignupError>| match done {
            Ok(Resumed::Done(s)) => s.sent_again,
            other => panic!("{other:?}"),
        };
        let host = Asking::new().await;
        host.sent().await;
        host.answers.lock().unwrap().session.0 = 200;
        assert!(!again(host.app().resume().await), "one request");

        let host = Asking::new().await;
        host.sent().await;
        let mut app = host.app();
        let lost = app.submit("", "other", Some("another password")).await;
        assert_eq!(lost, Err(SignupError::Stalled));
        host.answers.lock().unwrap().session.0 = 200;
        assert!(again(app.resume().await), "the second was lost too");
        assert!(!again(app.resume().await), "said once");

        let host = Asking::new().await;
        host.sent().await;
        {
            let mut answers = host.answers.lock().unwrap();
            answers.account = (409, crate::client::tests::refusal("E_INVALID_REQUEST"));
            answers.session.0 = 200;
        }
        let mut app = host.app();
        let found = app.submit("", "other", Some("another password")).await;
        let found = found.expect("the account of the first");
        assert_eq!((found.username.as_str(), found.sent_again), ("ada", true));

        let host = Asking::new().await;
        host.sent().await;
        host.makes_it();
        let mut app = host.app();
        let made = app.submit("", "other", Some("another password")).await;
        let made = made.expect("made by the second");
        assert_eq!((made.username.as_str(), made.sent_again), ("other", false));
    }

    /// The kept keys, the name and the password go to no other instance than the one the keys were made for.
    #[tokio::test]
    async fn kept_keys_go_to_their_own_instance_only() {
        let host = Asking::new().await;
        host.sent().await;
        host.answers.lock().unwrap().instance = [9; 16];
        let answer = host.app().submit("", "ada", Some("a long password")).await;
        assert_eq!(answer, Err(SignupError::OtherInstance));
        assert_eq!(host.at("/v1/accounts").len(), 1);
    }

    /// An app before desktop alpha.51 wrote no note: its keys are asked about.
    #[tokio::test]
    async fn keys_of_an_older_app_are_asked_about() {
        let host = Asking::new().await;
        let mut app = host.app();
        app.begin().await.expect("keys");
        app.with_core(|c| c.setting_delete(ACCOUNT_SENT_KEY))
            .unwrap();
        drop(app);
        let mut app = host.app();
        assert_eq!(app.reset(), Err(SignupError::Stalled));
        assert_eq!(app.resume().await, Ok(Resumed::NotKnown));
        assert_eq!(app.identity().unwrap().phase, 1);
    }

    /// Whatever is not the word of the instance the keys were made for says nothing about the account: the keys stay.
    #[tokio::test]
    async fn an_answer_that_says_nothing_keeps_the_keys() {
        use crate::client::tests::{CUT, refusal};
        let host = Asking::new().await;
        host.sent().await;
        for (instance, session) in [
            ([1; 16], (401, Vec::new())),
            ([1; 16], (404, b"<html>".to_vec())),
            ([1; 16], (500, refusal("E_INTERNAL"))),
            ([1; 16], (CUT, vec![0x80])),
        ] {
            let case = (instance[0], session.0);
            {
                let mut answers = host.answers.lock().unwrap();
                (answers.instance, answers.session) = (instance, session);
            }
            let mut app = host.app();
            assert_eq!(app.resume().await, Err(SignupError::Stalled), "{case:?}");
            assert_eq!(app.identity().unwrap().phase, 1, "{case:?}");
        }
        {
            let mut answers = host.answers.lock().unwrap();
            answers.session.0 = 200;
            answers.scope = 1;
        }
        assert_eq!(host.app().resume().await, Err(SignupError::Stalled));
        {
            let mut answers = host.answers.lock().unwrap();
            (answers.scope, answers.for_another) = (0, true);
        }
        assert_eq!(host.app().resume().await, Err(SignupError::Stalled));
        // Another instance at the address is certain, and still no reason to drop the keys.
        host.answers.lock().unwrap().instance = [9; 16];
        let mut app = host.app();
        assert_eq!(app.resume().await, Err(SignupError::OtherInstance));
        assert_eq!(app.held(), Ok(Held::Unsure));
        assert_eq!(host.at("/v1/accounts").len(), 1);
    }

    /// "Too many attempts" is waited out: asking again before that sends nothing.
    #[tokio::test]
    async fn the_wait_the_instance_names_is_kept() {
        let host = Asking::new().await;
        host.sent().await;
        let wait = crate::sync::requests::script::refusal("E_RATE_LIMITED", Some(30_000));
        host.answers.lock().unwrap().session = (429, wait);
        let mut app = host.app();
        for _ in 0..2 {
            let limited = app.resume().await;
            assert!(matches!(limited, Err(SignupError::RateLimited { .. })));
        }
        assert_eq!(host.at("/sessions").len(), 1);
        assert_eq!(
            host.at("/v1/instance").len(),
            3,
            "one for the keys, one before the request, one now"
        );
        assert_eq!(app.identity().unwrap().phase, 1);
    }

    /// Keys that were never sent are dropped without a question. After a refusal that is the instance's own they are kept
    /// for the next try, and nothing is in doubt once the device's key was refused too: a proxy may have sent the request
    /// twice, and the refusal be the second one's.
    #[tokio::test]
    async fn what_was_never_sent_starts_afresh_without_asking() {
        let host = Asking::new().await;
        host.app().begin().await.expect("keys");
        assert_eq!(host.app().resume().await, Ok(Resumed::Fresh));

        for (status, code, refused, asked) in [
            (403, "E_FORBIDDEN", SignupError::Closed, 2),
            (409, "E_INVALID_REQUEST", SignupError::UsernameTaken, 4),
            (410, "E_INVITE_INVALID", SignupError::InviteInvalid, 6),
        ] {
            host.answers.lock().unwrap().account = (status, crate::client::tests::refusal(code));
            let mut app = host.app();
            app.begin().await.expect("keys");
            let answer = app.submit("", "ada", Some("a long password")).await;
            assert_eq!(answer, Err(refused));
            assert_eq!(app.held(), Ok(Held::Keys), "{code}");
            assert_eq!(host.at("/sessions").len(), asked, "{code}");
        }

        // The key could not ask: the doubt stays.
        host.answers.lock().unwrap().session = (502, Vec::new());
        let mut app = host.app();
        app.begin().await.expect("keys");
        let answer = app.submit("", "ada", Some("a long password")).await;
        assert_eq!(answer, Err(SignupError::Stalled));
        assert_eq!(app.held(), Ok(Held::Unsure));
    }
}
