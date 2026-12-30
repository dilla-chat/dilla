//! The instance-signed account-kind attestation (protocol/03 § Account kind attestation, Task S1
//! part 2; Ruling AW: independent of the key).
//!
//! A leaf credential's `kind` is signed by its own user's SSK, so it is the user's claim. The
//! instance states each account's kind in an attestation signed with its external-sender key,
//! which this client pinned (`schema::INSTANCE_SIGNER_KEY`; a managed Bot's store pins the same
//! key as `schema::BOT_INSTANCE_KEY`, see `pinned_instance`):
//!
//! ```text
//! message     = "dilla account kind v1" || CBOR([1, instance_id(16), user_id(16), kind])
//! attestation = CBOR([1, key_id(16), kind, sig(64)])
//! ```
//!
//! An account's kind never changes, so the attestation binds the instance, the user and the kind,
//! not a key: it applies to every key of that user. Key trust (pins, UMK change detection, the
//! person's verification) is separate and unchanged.
//!
//! `account_kind_ingest` verifies an attestation against the pinned instance key, this store's
//! instance id and the user id, stores it (one row per user) and records that this client has seen
//! one from its instance. `leaf_kind_verdict`, called from `trust::leaf_verdict`, judges every leaf:
//! with a verifying stored attestation the credential's kind must be the attested kind; without
//! one, a client that has seen an attestation leaves the leaf pending (`E_DEVICE_LIST_STALE`) and a
//! client that has not keeps the earlier rule (the transition window `protocol/07` describes).

use super::error::{
    E_ACCOUNT_KIND_CHANGED, E_CORE_INPUT, E_CORE_STATE, E_CREDENTIAL, E_DEVICE_LIST_STALE,
};
use super::{ClientCore, ClientError, schema};
use crate::envelope::sender_allows;
pub use crate::identity::{AccountKindAttestation, account_kind_message};
use crate::identity::{CredentialIdentity, Kind};
use crate::mls::StorageError;
use ed25519_dalek::{Signature, VerifyingKey};
use rusqlite::{OptionalExtension, params};

/// `app_meta` key: this client has verified and stored an attestation from its instance (the
/// per-instance "attestation seen" flag, set by `account_kind_ingest` and never cleared; a store
/// holds one instance's identity).
pub(super) const ACCOUNT_KIND_SEEN: &str = "account_kind_seen";

/// `app_account_kinds` holds one verified attestation per user.
pub(super) const ACCOUNT_KINDS_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS app_account_kinds (
  user_id BLOB PRIMARY KEY CHECK(length(user_id)=16),
  kind INTEGER NOT NULL CHECK(kind IN (0,1)),
  key_id BLOB NOT NULL CHECK(length(key_id)=16),
  signature BLOB NOT NULL CHECK(length(signature)=64),
  instance_key BLOB NOT NULL CHECK(length(instance_key)=32),
  instance_id BLOB NOT NULL CHECK(length(instance_id)=16)
);
CREATE TABLE IF NOT EXISTS app_awaiting_kind (
  origin INTEGER NOT NULL CHECK(origin IN (1,2)),
  group_id BLOB NOT NULL CHECK(length(group_id)=16),
  seq INTEGER NOT NULL,
  user_id BLOB NOT NULL CHECK(length(user_id)=16),
  entry BLOB NOT NULL,
  sharer BLOB CHECK(sharer IS NULL OR length(sharer)=16),
  tag BLOB CHECK(tag IS NULL OR length(tag)=32),
  PRIMARY KEY(origin, group_id, seq)
);
CREATE INDEX IF NOT EXISTS app_awaiting_kind_by_user ON app_awaiting_kind(user_id);
";

/// `app_awaiting_kind.origin` of a restored archive entry (`archive.rs`).
pub(super) const AWAITING_RESTORED: i64 = 1;
/// `app_awaiting_kind.origin` of a verified shared-history entry (`history.rs`). It waits for its sender's kind, for the
/// signed list that names its device, or for both.
pub(super) const AWAITING_SHARED: i64 = 2;

/// What a stored entry's sender may send, judged from the instance's attestation alone (a shared
/// or restored entry carries no credential).
pub(super) enum StoredBody {
    /// Within the member's limit, or the attested Bot's.
    Allowed,
    /// The sender is attested as an account that may not send this body: dropped for good.
    Refused,
    /// A body only a Bot may send, and no attestation for the sender is held yet: the entry waits
    /// in `app_awaiting_kind`, never shown, until `account_kind_ingest` settles it.
    Unknown,
}

/// The sender rule of protocol/04 § Envelope limits for a shared or restored entry (ruling C6:
/// never shown on a claim; refused only on the instance's word).
pub(super) fn stored_body_verdict(
    c: &rusqlite::Connection,
    ty: crate::envelope::EnvelopeType,
    len: usize,
    user: &[u8; 16],
) -> Result<StoredBody, StorageError> {
    if sender_allows(ty, len, Kind::User) {
        return Ok(StoredBody::Allowed);
    }
    Ok(match attested_kind(c, user)? {
        None => StoredBody::Unknown,
        Some(k) if k == Kind::Bot.as_u8() && sender_allows(ty, len, Kind::Bot) => {
            StoredBody::Allowed
        }
        Some(_) => StoredBody::Refused,
    })
}

/// Keeps one entry whose sender's kind is not known yet (`StoredBody::Unknown`); a later copy of
/// the same `(origin, group, seq)` replaces it.
#[allow(clippy::too_many_arguments)] // One row of `app_awaiting_kind`, column by column.
pub(super) fn await_kind(
    c: &rusqlite::Connection,
    origin: i64,
    group: &[u8; 16],
    seq: u64,
    user: &[u8; 16],
    entry: &[u8],
    sharer: Option<&[u8; 16]>,
    tag: Option<&[u8; 32]>,
) -> Result<(), StorageError> {
    c.execute(
        "INSERT OR REPLACE INTO app_awaiting_kind(origin,group_id,seq,user_id,entry,sharer,tag) \
         VALUES(?1,?2,?3,?4,?5,?6,?7)",
        params![
            origin,
            group.as_slice(),
            i64::try_from(seq).unwrap_or(i64::MAX),
            user.as_slice(),
            entry,
            sharer.map(<[u8; 16]>::as_slice),
            tag.map(<[u8; 32]>::as_slice)
        ],
    )?;
    Ok(())
}

/// One waiting entry: origin, encoded entry, sharer, tag.
pub(super) type AwaitingRow = (i64, Vec<u8>, Option<Vec<u8>>, Option<Vec<u8>>);

/// Whether a shared entry of `user` waits, for their kind or their signed list.
pub(super) fn shared_waits(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<bool, StorageError> {
    Ok(
        c.prepare_cached("SELECT 1 FROM app_awaiting_kind WHERE user_id=?1 AND origin=?2 LIMIT 1")?
            .exists(params![user.as_slice(), AWAITING_SHARED])?,
    )
}

/// Takes every entry waiting for `user` out of `app_awaiting_kind`; a shared one that waits for more than what is known
/// now is put back by its release (`history::release_shared`).
pub(super) fn take_awaiting(
    c: &rusqlite::Connection,
    user: &[u8; 16],
    origins: std::ops::RangeInclusive<i64>,
) -> Result<Vec<AwaitingRow>, StorageError> {
    let which = params![user.as_slice(), origins.start(), origins.end()];
    let rows: Vec<AwaitingRow> = {
        let mut q = c.prepare(
            "SELECT origin,entry,sharer,tag FROM app_awaiting_kind WHERE user_id=?1 \
             AND origin BETWEEN ?2 AND ?3 ORDER BY origin,group_id,seq",
        )?;
        q.query_map(which, |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<Result<_, _>>()?
    };
    if !rows.is_empty() {
        c.execute(
            "DELETE FROM app_awaiting_kind WHERE user_id=?1 AND origin BETWEEN ?2 AND ?3",
            which,
        )?;
        // One may be refused now, and its restored edits stay.
        super::unlinked::owe(c)?;
    }
    Ok(rows)
}

/// The pinned instance key and the store's instance id.
type PinnedInstance = ([u8; 32], [u8; 16]);
/// A stored attestation row: kind, signature, instance key, instance id.
type StoredAttestation = (i64, Vec<u8>, Vec<u8>, Vec<u8>);

/// The pinned instance key and this store's instance id, or `None` before either exists.
fn pinned_instance(c: &rusqlite::Connection) -> Result<Option<PinnedInstance>, StorageError> {
    let key = match schema::meta_get(c, schema::INSTANCE_SIGNER_KEY)? {
        Some(k) => Some(k),
        None => schema::meta_get(c, schema::BOT_INSTANCE_KEY)?,
    };
    let Some(key) = key else { return Ok(None) };
    let key: [u8; 32] = key
        .try_into()
        .map_err(|_| StorageError::Codec("malformed pinned instance key".into()))?;
    let Some(identity) = schema::meta_get(c, schema::IDENTITY)? else {
        return Ok(None);
    };
    let record = super::identity::IdentityRecord::decode(&identity)
        .map_err(|_| StorageError::Codec("app_meta identity is malformed".into()))?;
    Ok(Some((key, record.instance_id)))
}

/// Whether `signature` is the instance's statement (under `key`, for `instance`) that `user`'s
/// account is of `kind`.
fn verifies(
    key: &[u8; 32],
    instance: &[u8; 16],
    user: &[u8; 16],
    kind: u8,
    signature: &[u8; 64],
) -> bool {
    VerifyingKey::from_bytes(key).is_ok_and(|k| {
        k.verify_strict(
            &account_kind_message(instance, user, kind),
            &Signature::from_bytes(signature),
        )
        .is_ok()
    })
}

/// The kind a stored row states, when it is the instance's statement about `user`.
fn stored_kind(stored: &StoredAttestation, user: &[u8; 16]) -> Option<u8> {
    let (kind, signature, key, instance) = stored;
    let signature = <[u8; 64]>::try_from(signature.as_slice()).ok()?;
    let key = <[u8; 32]>::try_from(key.as_slice()).ok()?;
    let instance = <[u8; 16]>::try_from(instance.as_slice()).ok()?;
    let kind = u8::try_from(*kind).ok()?;
    verifies(&key, &instance, user, kind, &signature).then_some(kind)
}

/// The one reader of a user's stored attestation row.
fn stored_row(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<Option<StoredAttestation>, StorageError> {
    c.query_row(
        "SELECT kind,signature,instance_key,instance_id FROM app_account_kinds WHERE user_id=?1",
        [user.as_slice()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()
    .map_err(Into::into)
}

/// The kind the instance attests for `user`: a stored attestation that verifies (`stored_kind`)
/// and was made under the currently pinned instance key for this store's instance id. `None`
/// when there is none, it does not verify, or it is under another key or instance. Unlike
/// `leaf_kind_verdict` there is no transition window: a caller that needs the kind fails closed
/// on `None` (sealed Bot commands: only an attested Bot account's command key is sealed to).
pub(super) fn attested_kind(
    c: &rusqlite::Connection,
    user: &[u8; 16],
) -> Result<Option<u8>, StorageError> {
    let Some((key, instance)) = pinned_instance(c)? else {
        return Ok(None);
    };
    let Some(row) = stored_row(c, user)? else {
        return Ok(None);
    };
    if row.2.as_slice() != key.as_slice() || row.3.as_slice() != instance.as_slice() {
        return Ok(None);
    }
    Ok(stored_kind(&row, user))
}

/// The sender rule of protocol/04 § Envelope limits on a received body: whether `user` may have
/// sent a type-`ty` body of `len` bytes. A type-0 body over 4 000 bytes needs the instance's
/// attestation that the account is a Bot and, on a live row, a credential that says Bot too
/// (`claimed`; `None` on a shared or restored entry, which carries no credential). Preflight
/// ruling C6: no attestation fails closed, with no transition window, as in `attested_kind`,
/// because a credential's kind is only its user's claim.
pub(super) fn body_allowed(
    c: &rusqlite::Connection,
    ty: crate::envelope::EnvelopeType,
    len: usize,
    user: &[u8; 16],
    claimed: Option<Kind>,
) -> Result<bool, StorageError> {
    if sender_allows(ty, len, Kind::User) {
        return Ok(true);
    }
    if claimed.is_some_and(|k| k != Kind::Bot) {
        return Ok(false);
    }
    let bot = attested_kind(c, user)? == Some(Kind::Bot.as_u8());
    Ok(bot && sender_allows(ty, len, Kind::Bot))
}

/// The leaf's account-kind verdict: `None` when it passes (or the transition window keeps the
/// earlier rule), else the code that refuses it.
pub(super) fn leaf_kind_verdict(
    c: &rusqlite::Connection,
    leaf: &CredentialIdentity,
) -> Result<Option<&'static str>, StorageError> {
    let user = leaf.user_id.as_bytes();
    let row = stored_row(c, user)?;
    if let Some(kind) = row.as_ref().and_then(|r| stored_kind(r, user)) {
        // The instance's statement of the account's kind, whatever key the leaf is under.
        return Ok(if kind == leaf.kind.as_u8() {
            None
        } else {
            Some(E_CREDENTIAL)
        });
    }
    // No verifying attestation: pending once this client has seen one from its instance (fail
    // closed); before that, the earlier rule.
    Ok(if schema::meta_get(c, ACCOUNT_KIND_SEEN)?.is_some() {
        Some(E_DEVICE_LIST_STALE)
    } else {
        None
    })
}

impl ClientCore {
    /// Store the instance's account-kind attestation for `user_id` (the fifth element of a wire-4
    /// device-list head) before that user's signed history is ingested. It is verified first,
    /// against the pinned instance key, this store's instance id and the user id; one that does
    /// not verify, or is malformed, is refused (`E_CORE_INPUT`) and stored nowhere, and it never
    /// replaces a verified one. A verified one sets the "attestation seen" flag; an identical one
    /// is no write (no trust-generation bump). Shared or restored entries that waited for this
    /// user's kind (`app_awaiting_kind`) are then stored (a Bot) or dropped (any other kind); a shared one whose sender's
    /// signed list is missing too waits on for that.
    pub fn account_kind_ingest(
        &mut self,
        user_id: &[u8; 16],
        attestation: &[u8],
    ) -> Result<(), ClientError> {
        if *user_id == [0; 16] {
            return Err(ClientError::new(E_CORE_INPUT, "user_id is all zero"));
        }
        // A malformed attestation is the server's input error (E_CORE_INPUT), never E_CREDENTIAL:
        // that code is the leaf verdict of a verified attestation of another kind, and a server must
        // not be able to steer a client into showing it.
        let a = AccountKindAttestation::decode(attestation)
            .map_err(|_| ClientError::new(E_CORE_INPUT, "malformed account-kind attestation"))?;
        self.write_beside_groups(|u| {
            let (key, instance) = u.with_conn(pinned_instance)?.ok_or_else(|| {
                ClientError::new(E_CORE_STATE, "instance signing key is not pinned")
            })?;
            if !verifies(&key, &instance, user_id, a.kind, &a.signature) {
                return Err(ClientError::new(
                    E_CORE_INPUT,
                    "account-kind attestation does not verify",
                ));
            }
            // An account's kind is final once stored (task 20 fix round 2, N3): a verifying attestation naming another
            // kind than a stored one that still verifies is refused and changes nothing. Without this the instance
            // could turn a human this device never pinned into a Bot and have `bot_device_list_pin` trust its keys.
            let stored = u.with_conn(|c| stored_row(c, user_id))?;
            if let Some(row) = stored.as_ref()
                && stored_kind(row, user_id).is_some_and(|k| k != a.kind)
            {
                return Err(ClientError::new(E_ACCOUNT_KIND_CHANGED, "an account's kind never changes"));
            }
            let last = u.with_conn(|c| {
                let held: Option<StoredAttestation> = c
                    .query_row(
                        "SELECT kind,signature,instance_key,instance_id FROM app_account_kinds WHERE user_id=?1",
                        [user_id.as_slice()],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let same = held.is_some_and(|(kind, sig, k, i)| {
                    kind == i64::from(a.kind) && sig == a.signature && k == key && i == instance
                });
                let mut changed = false;
                if !same {
                    c.execute(
                        "INSERT INTO app_account_kinds(user_id,kind,key_id,signature,instance_key,instance_id) \
                         VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(user_id) DO UPDATE SET kind=excluded.kind, \
                         key_id=excluded.key_id,signature=excluded.signature,instance_key=excluded.instance_key, \
                         instance_id=excluded.instance_id",
                        params![
                            user_id.as_slice(),
                            i64::from(a.kind),
                            a.key_id.as_slice(),
                            a.signature.as_slice(),
                            key.as_slice(),
                            instance.as_slice()
                        ],
                    )?;
                    changed = true;
                }
                if schema::meta_get(c, ACCOUNT_KIND_SEEN)?.is_none() {
                    schema::meta_put(c, ACCOUNT_KIND_SEEN, &[1])?;
                    changed = true;
                }
                if changed {
                    super::trust::bump_generation(c)?;
                }
                // The same kind again, with no list yet: nothing that is shared can settle, so it is left as it is.
                Ok(if same && super::trust::trusted_list(c, user_id)?.is_err() {
                    AWAITING_RESTORED
                } else {
                    AWAITING_SHARED
                })
            })?;
            // The entries that waited for this account's kind (protocol/04 § Envelope, the sender
            // rule) are settled now: shown from a Bot, dropped from anyone else.
            let waiting = u.with_conn(|c| take_awaiting(c, user_id, AWAITING_RESTORED..=last))?;
            if !waiting.is_empty() {
                let (restored, shared): (Vec<_>, Vec<_>) = waiting
                    .into_iter()
                    .partition(|row| row.0 == AWAITING_RESTORED);
                let mut settled = !restored.is_empty();
                if !restored.is_empty() {
                    let entries: Vec<Vec<u8>> = restored.into_iter().map(|row| row.1).collect();
                    super::archive::release_restored(u, &entries)?;
                }
                if !shared.is_empty() {
                    settled |= super::history::release_shared(u, &shared)?;
                }
                if settled {
                    u.with_conn(super::trust::bump_generation)?;
                }
            }
            Ok(())
        })
    }

    /// Whether this client has seen an account-kind attestation from its instance.
    pub fn account_kind_seen(&self) -> Result<bool, ClientError> {
        self.read(|c| Ok(schema::meta_get(c, ACCOUNT_KIND_SEEN)?.is_some()))
    }
}
