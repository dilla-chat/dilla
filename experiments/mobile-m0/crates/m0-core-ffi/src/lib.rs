//! `dilla-core` behind UniFFI, for Swift and Kotlin.
//!
//! A failure crosses as a code and nothing else: no text, id, path or key. Every exported body runs in [`guard`], so a
//! panic is a code too. The rows a screen reads are records; every other answer is the core's own CBOR.
//!
//! A call's key never crosses: `call_media_epoch` is for Rust only, through [`M0Core::with_client`]. Neither do
//! `signup_begin` and `signup_complete`, which no phone needs in this wave.

mod records;
#[cfg(feature = "selftest")]
mod selftest;
mod store;

pub use records::{
    ActivityRow, AttachmentSummary, GroupRow, IdentityState, Preview, PushedList, Reaction,
    RemovalEntry, Reply, SessionState, SessionToken, ThreadSummary, TimelineRow,
};
#[cfg(feature = "selftest")]
pub use selftest::{SelfTest, selftest_group_round};
pub use store::{HeaderMode, LockMode, SALT_LEN, open_connection};

use dilla_core::client::{ClientCore, ClientError};
use dilla_core::mls::ConnHandle;
use sha2::{Digest, Sha256};
use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, Once, PoisonError};
use store::{Key, Lock, sql_error};

uniffi::setup_scaffolding!();

/// A code and nothing else.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Error)]
pub enum M0Error {
    Core { code: String },
}

impl M0Error {
    fn new(code: &str) -> Self {
        Self::Core { code: code.into() }
    }
}

impl std::fmt::Display for M0Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Core { code } = self;
        f.write_str(code)
    }
}

impl std::error::Error for M0Error {}

/// The detail stays behind: it may name what is in the store.
impl From<ClientError> for M0Error {
    fn from(e: ClientError) -> Self {
        Self::new(e.code)
    }
}

/// Runs an exported body. A panic is `E_PANICKED`, and its text, which may hold data, is printed nowhere: the hook that
/// would print it is replaced for the whole process at the first call.
fn guard<T>(body: impl FnOnce() -> Result<T, M0Error>) -> Result<T, M0Error> {
    static HOOK: Once = Once::new();
    // `eprintln!` would panic in turn, and so abort, where nothing can be written.
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|_| {
            let _ = writeln!(std::io::stderr(), "E_PANICKED");
        }))
    });
    // A half-changed handle is not used again: the panic poisons its mutex.
    catch_unwind(AssertUnwindSafe(body)).unwrap_or_else(|_| Err(M0Error::new("E_PANICKED")))
}

fn input() -> ClientError {
    ClientError {
        code: "E_INPUT",
        detail: String::new(),
    }
}

/// An id, key or nonce of exactly `N` bytes, else `E_INPUT`.
fn exact<const N: usize>(bytes: &[u8]) -> Result<&[u8; N], ClientError> {
    bytes.try_into().map_err(|_| input())
}

fn exact_or_none<const N: usize>(bytes: &Option<Vec<u8>>) -> Result<Option<&[u8; N]>, ClientError> {
    bytes.as_deref().map(exact).transpose()
}

/// Dropped in this order: the lock is freed last.
struct Open {
    core: ClientCore,
    conn: ConnHandle,
    _lock: Option<Lock>,
}

/// One open store.
#[derive(uniffi::Object)]
pub struct M0Core(Mutex<Option<Open>>);

impl M0Core {
    /// Runs `f` on the open client. After a panic every call answers `E_CORE_POISONED`, after `shut` `E_CORE_SHUT`.
    /// The store is locked for the whole of `f`: a call from inside it to this handle would wait for itself.
    pub fn with_client<T>(
        &self,
        f: impl FnOnce(&mut ClientCore) -> Result<T, ClientError>,
    ) -> Result<T, M0Error> {
        guard(|| {
            let mut open = self.0.lock().map_err(|_| M0Error::new("E_CORE_POISONED"))?;
            let open = open.as_mut().ok_or_else(|| M0Error::new("E_CORE_SHUT"))?;
            f(&mut open.core).map_err(M0Error::from)
        })
    }
}

#[uniffi::export]
impl M0Core {
    /// Opens the store, or makes an empty one. `E_STORE_LOCKED` while another open store holds the lock, in this
    /// process or another; `E_STORE_KEY` when the key does not decrypt the file, or an encrypted header is opened as a
    /// readable one; `E_STORE_SQL` when a readable header is opened as an encrypted one.
    #[uniffi::constructor]
    pub fn open(
        path: String,
        key: Vec<u8>,
        salt: Option<Vec<u8>>,
        header: HeaderMode,
        lock: LockMode,
    ) -> Result<Arc<Self>, M0Error> {
        guard(|| {
            let key = Key::take(key)?;
            let salt = store::salt(salt)?;
            let lock = match lock {
                LockMode::None => None,
                LockMode::Held => Some(Lock::take(&store::located(&path)?)?),
            };
            let conn = open_connection(&path, &key.0, salt.as_ref(), header)?;
            let core = ClientCore::open(Arc::clone(&conn))?;
            Ok(Arc::new(Self(Mutex::new(Some(Open {
                core,
                conn,
                _lock: lock,
            })))))
        })
    }

    /// Checkpoints the WAL, closes the file, then frees the lock. Works after a panic too, and a second call does
    /// nothing. The store is closed whatever this answers; `E_STORE_BUSY` says that another connection kept the WAL
    /// from being emptied.
    pub fn shut(&self) -> Result<(), M0Error> {
        guard(|| {
            let mut open = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(Open { core, conn, _lock }) = open.take() else {
                return Ok(());
            };
            drop(core);
            let conn = Arc::into_inner(conn).ok_or_else(|| M0Error::new("E_STORE_BUSY"))?;
            let conn = conn.into_inner().unwrap_or_else(PoisonError::into_inner);
            let busy = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| {
                r.get::<_, bool>(0)
            });
            let closed = conn.close().map_err(|(_, e)| sql_error(&e));
            if busy.map_err(|e| sql_error(&e))? {
                return Err(M0Error::new("E_STORE_BUSY"));
            }
            closed
        })
    }

    /// At most `limit` (1 to 200) rows below `before_seq` (0: from the newest), oldest first.
    pub fn timeline(
        &self,
        group: Vec<u8>,
        before_seq: u64,
        limit: u32,
    ) -> Result<Vec<TimelineRow>, M0Error> {
        let rows = self.with_client(|c| c.timeline(exact(&group)?, before_seq, limit))?;
        guard(|| records::decode(&rows, |d| records::list(d, records::timeline_row)))
    }

    pub fn groups(&self) -> Result<Vec<GroupRow>, M0Error> {
        let rows = self.with_client(|c| c.groups())?;
        guard(|| records::decode(&rows, |d| records::list(d, records::group_row)))
    }

    pub fn activity(&self) -> Result<Vec<ActivityRow>, M0Error> {
        let rows = self.with_client(|c| c.activity())?;
        guard(|| records::decode(&rows, |d| records::list(d, records::activity_row)))
    }

    pub fn identity(&self) -> Result<IdentityState, M0Error> {
        let state = self.with_client(|c| c.identity())?;
        guard(|| records::decode(&state, records::identity))
    }

    pub fn session(&self) -> Result<Option<SessionState>, M0Error> {
        let state = self.with_client(|c| c.session())?;
        guard(|| records::decode(&state, records::session))
    }
}

/// Signing in.
#[uniffi::export]
impl M0Core {
    pub fn enrol_begin(&self, instance_id: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.enrol_begin(exact(&instance_id)?))
    }

    pub fn enrol_session_sign(&self, nonce: Vec<u8>, login: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.enrol_session_sign(exact(&nonce)?, &login))
    }

    pub fn enrol_registered(&self, user_id: Vec<u8>) -> Result<(), M0Error> {
        self.with_client(|c| c.enrol_registered(exact(&user_id)?))
    }

    pub fn enrol_complete(
        &self,
        recovery_key: String,
        root_sealed: Vec<u8>,
        state_sealed: Vec<u8>,
        list_body: Vec<u8>,
        username: String,
        now: u64,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| {
            c.enrol_complete(
                &recovery_key,
                &root_sealed,
                &state_sealed,
                &list_body,
                &username,
                now,
            )
        })
    }

    pub fn device_list_body(&self) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.device_list_body())
    }

    pub fn device_list_published(&self) -> Result<(), M0Error> {
        self.with_client(|c| c.device_list_published())
    }

    pub fn sealed_objects(&self) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.sealed_objects())
    }

    pub fn state_sealed_uploaded(&self) -> Result<(), M0Error> {
        self.with_client(|c| c.state_sealed_uploaded())
    }

    pub fn session_sign(&self, nonce: Vec<u8>, purpose: u8) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.session_sign(exact(&nonce)?, purpose))
    }

    pub fn session_store(
        &self,
        token: String,
        expires: u64,
        idle_expires: u64,
    ) -> Result<(), M0Error> {
        self.with_client(|c| c.session_store(&token, expires, idle_expires))
    }

    pub fn session_clear(&self) -> Result<(), M0Error> {
        self.with_client(|c| c.session_clear())
    }

    pub fn key_packages(&self, count: u32, last_resort: bool) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.key_packages(count, last_resort))
    }

    pub fn instance_signer_key_pin(
        &self,
        instance_id: Vec<u8>,
        observed_key: Vec<u8>,
    ) -> Result<(), M0Error> {
        self.with_client(|c| c.instance_signer_key_pin(exact(&instance_id)?, exact(&observed_key)?))
    }
}

/// Groups.
#[uniffi::export]
impl M0Core {
    pub fn group_row(&self, group: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.group_row(exact(&group)?))
    }

    pub fn group_create(
        &self,
        group: Vec<u8>,
        community: Option<Vec<u8>>,
        channel: Vec<u8>,
        policy: u64,
        external_sender: Vec<u8>,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| {
            c.group_create(
                exact(&group)?,
                exact_or_none(&community)?,
                exact(&channel)?,
                policy,
                exact(&external_sender)?,
            )
        })
    }

    pub fn group_registered(&self, group: Vec<u8>, next_seq: u64) -> Result<(), M0Error> {
        self.with_client(|c| c.group_registered(exact(&group)?, next_seq))
    }

    pub fn group_join_external(
        &self,
        group: Vec<u8>,
        community: Option<Vec<u8>>,
        channel: Vec<u8>,
        policy: u64,
        info_body: Vec<u8>,
        tree_body: Vec<u8>,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| {
            c.group_join_external(
                exact(&group)?,
                exact_or_none(&community)?,
                exact(&channel)?,
                policy,
                &info_body,
                &tree_body,
            )
        })
    }

    pub fn group_joined(&self, group: Vec<u8>, seq: u64) -> Result<(), M0Error> {
        self.with_client(|c| c.group_joined(exact(&group)?, seq))
    }

    /// Gives up a join that was staged and not confirmed: without it a phone killed in between never joins.
    pub fn group_discard(&self, group: Vec<u8>) -> Result<(), M0Error> {
        self.with_client(|c| c.group_discard(exact(&group)?))
    }

    pub fn welcomes_apply(
        &self,
        welcomes_body: Vec<u8>,
        expected: Vec<u8>,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.welcomes_apply(&welcomes_body, &expected))
    }

    pub fn group_heal_snapshot(&self, group: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.group_heal_snapshot(exact(&group)?))
    }

    pub fn commit_build(
        &self,
        group: Vec<u8>,
        proposals_body: Vec<u8>,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.commit_build(exact(&group)?, &proposals_body))
    }

    pub fn commit_confirm(&self, group: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.commit_confirm(exact(&group)?))
    }

    pub fn commit_abort(&self, group: Vec<u8>) -> Result<(), M0Error> {
        self.with_client(|c| c.commit_abort(exact(&group)?))
    }

    pub fn group_apply(
        &self,
        group: Vec<u8>,
        handshakes: Vec<u8>,
        messages: Vec<u8>,
        through: u64,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.group_apply(exact(&group)?, &handshakes, &messages, through))
    }

    pub fn cursor_body(&self, group: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.cursor_body(exact(&group)?))
    }

    pub fn cursor_acked(
        &self,
        group: Vec<u8>,
        last_seq: u64,
        last_epoch: u64,
    ) -> Result<(), M0Error> {
        self.with_client(|c| c.cursor_acked(exact(&group)?, last_seq, last_epoch))
    }

    pub fn message_deleted(&self, group: Vec<u8>, seq: u64) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.message_deleted(exact(&group)?, seq))
    }
}

/// Trust.
#[uniffi::export]
impl M0Core {
    /// `[version, published, [[id, dsk_pub, tier, added_at, revoked_at | null], …]]`
    pub fn own_device_list(&self) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.own_device_list())
    }

    pub fn own_device_list_update(&self, history_body: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.own_device_list_update(&history_body))
    }

    pub fn removal_actor_history_version(
        &self,
        group: Vec<u8>,
        entry: RemovalEntry,
    ) -> Result<u64, M0Error> {
        self.with_client(|c| {
            let entry = entry.into_core().ok_or_else(input)?;
            c.removal_actor_history_version(exact(&group)?, &entry)
        })
    }

    pub fn refresh_removal_actor_history(
        &self,
        group: Vec<u8>,
        entry: RemovalEntry,
        history_body: Vec<u8>,
        head_list: Vec<u8>,
    ) -> Result<u64, M0Error> {
        self.with_client(|c| {
            let entry = entry.into_core().ok_or_else(input)?;
            c.refresh_removal_actor_history(exact(&group)?, &entry, &history_body, &head_list)
        })
    }

    pub fn proposed_adds(
        &self,
        group: Vec<u8>,
        proposals_body: Vec<u8>,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.proposed_adds(exact(&group)?, &proposals_body))
    }

    #[allow(clippy::too_many_arguments)] // The core's own arguments, one for one.
    pub fn device_list_ingest_add(
        &self,
        group: Vec<u8>,
        proposals_body: Vec<u8>,
        index: u64,
        requested_user: Vec<u8>,
        history_body: Vec<u8>,
        head_list: Vec<u8>,
        now: u64,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| {
            c.device_list_ingest_add(
                exact(&group)?,
                &proposals_body,
                index,
                exact(&requested_user)?,
                &history_body,
                &head_list,
                now,
            )
        })
    }

    pub fn pending_leaves(&self) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.pending_leaves())
    }

    pub fn device_list_ingest(
        &self,
        group: Vec<u8>,
        leaf_index: u32,
        requested_user: Vec<u8>,
        history_body: Vec<u8>,
        head_list: Vec<u8>,
        now: u64,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| {
            c.device_list_ingest(
                exact(&group)?,
                leaf_index,
                exact(&requested_user)?,
                &history_body,
                &head_list,
                now,
            )
        })
    }

    /// Releases at most `limit` messages that were held until the leaf's list was read. Answers how many.
    pub fn revalidate_pending(
        &self,
        group: Vec<u8>,
        leaf_index: u32,
        limit: u32,
    ) -> Result<u32, M0Error> {
        self.with_client(|c| c.revalidate_pending(exact(&group)?, leaf_index, limit))
    }

    pub fn ingest_device_list(
        &self,
        user: Vec<u8>,
        body: Vec<u8>,
        now: u64,
    ) -> Result<PushedList, M0Error> {
        self.with_client(|c| {
            c.ingest_device_list(exact(&user)?, &body, now)
                .map(Into::into)
        })
    }

    pub fn account_kind_ingest(
        &self,
        user_id: Vec<u8>,
        attestation: Vec<u8>,
    ) -> Result<(), M0Error> {
        self.with_client(|c| c.account_kind_ingest(exact(&user_id)?, &attestation))
    }

    pub fn authority_set(
        &self,
        group: Vec<u8>,
        pinners: Vec<u8>,
        broadcasters: Vec<u8>,
        mentionable: Vec<u8>,
    ) -> Result<(), M0Error> {
        self.with_client(|c| c.authority_set(exact(&group)?, &pinners, &broadcasters, &mentionable))
    }

    pub fn ingest_removals(
        &self,
        group: Vec<u8>,
        entries: Vec<RemovalEntry>,
    ) -> Result<u64, M0Error> {
        self.with_client(|c| {
            let entries: Option<Vec<_>> =
                entries.into_iter().map(RemovalEntry::into_core).collect();
            c.ingest_removals(exact(&group)?, &entries.ok_or_else(input)?)
        })
    }
}

/// Sending.
#[uniffi::export]
impl M0Core {
    pub fn send_prepare(
        &self,
        group: Vec<u8>,
        request: Vec<u8>,
        now: u64,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.send_prepare(exact(&group)?, &request, now))
    }

    pub fn send_encrypt(&self, msg_id: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.send_encrypt(exact(&msg_id)?))
    }

    pub fn send_confirm(&self, msg_id: Vec<u8>, response: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.send_confirm(exact(&msg_id)?, &response))
    }

    pub fn send_requeue(&self, msg_id: Vec<u8>) -> Result<(), M0Error> {
        self.with_client(|c| c.send_requeue(exact(&msg_id)?))
    }

    pub fn send_fail(&self, msg_id: Vec<u8>, error: String) -> Result<(), M0Error> {
        self.with_client(|c| c.send_fail(exact(&msg_id)?, &error))
    }

    pub fn outbox(&self, group: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.outbox(exact(&group)?))
    }
}

/// Calls: the group behind a call, never its key.
#[uniffi::export]
impl M0Core {
    pub fn call_group_create(
        &self,
        group: Vec<u8>,
        community: Option<Vec<u8>>,
        channel: Vec<u8>,
        policy: u64,
        external_sender: Vec<u8>,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| {
            c.call_group_create(
                exact(&group)?,
                exact_or_none(&community)?,
                exact(&channel)?,
                policy,
                exact(&external_sender)?,
            )
        })
    }

    pub fn call_group_join_external(
        &self,
        group: Vec<u8>,
        community: Option<Vec<u8>>,
        channel: Vec<u8>,
        policy: u64,
        info_body: Vec<u8>,
        tree_body: Vec<u8>,
    ) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| {
            c.call_group_join_external(
                exact(&group)?,
                exact_or_none(&community)?,
                exact(&channel)?,
                policy,
                &info_body,
                &tree_body,
            )
        })
    }

    pub fn call_join_check(&self, group: Vec<u8>) -> Result<(), M0Error> {
        self.with_client(|c| c.call_join_check(exact(&group)?))
    }

    pub fn call_leave_proposal(&self, group: Vec<u8>) -> Result<Vec<u8>, M0Error> {
        self.with_client(|c| c.call_leave_proposal(exact(&group)?))
    }

    pub fn call_group_forget(&self, group: Vec<u8>) -> Result<(), M0Error> {
        self.with_client(|c| c.call_group_forget(exact(&group)?))
    }
}

/// Copies a store with the desktop's header into a new file with a readable one. `E_STORE_EXISTS` when `to` is there
/// (or its log or journal), `E_STORE_LOCKED` when either store is open with the lock. `from` keeps its rows; a log left
/// beside it is written into it. Any other failure leaves no `to`.
#[uniffi::export]
pub fn convert_store(
    from: String,
    from_key: Vec<u8>,
    to: String,
    key: Vec<u8>,
    salt: Vec<u8>,
) -> Result<(), M0Error> {
    guard(|| {
        // Both are taken, and so wiped, before either is refused.
        let (from_key, key) = (Key::take(from_key), Key::take(key));
        store::convert(&from, &from_key?, &to, &key?, exact(&salt)?)
    })
}

/// The first 8 bytes of SHA-256: what a ledger may hold of an id.
#[uniffi::export]
pub fn short_hash(bytes: Vec<u8>) -> Result<Vec<u8>, M0Error> {
    guard(|| Ok(Sha256::digest(&bytes)[..8].to_vec()))
}

/// The text of [`M0Core::panic_now`]'s panic.
#[cfg(feature = "panic-test")]
pub const PANIC_TEXT: &str = "the-text-of-a-panic-may-hold-a-message";

#[cfg(feature = "panic-test")]
#[uniffi::export]
impl M0Core {
    /// Panics while it holds the store.
    pub fn panic_now(&self) -> Result<(), M0Error> {
        self.with_client(|_| panic!("{PANIC_TEXT}"))
    }
}
