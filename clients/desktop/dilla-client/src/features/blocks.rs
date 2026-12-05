//! Area **blocks** (batch 4): the people this account blocked, on this device only.
//!
//! The list lives in the core's local store ([`dilla_core::client::ClientCore::block_user`]); nothing of it is sent to the
//! instance or to the person blocked, and nothing of it is logged. The client reads it at sign-in into
//! [`AppState::blocked`]; each change here writes the core, then publishes the list again and re-reads every badge (the
//! core's `activity()` leaves a blocked sender's messages out of the counts).
//!
//! What a block does elsewhere: a ring from a blocked caller never enters the ring book ([`crate::features::ring`]),
//! a blocked sender's message never notifies ([`crate::features::notify::should_notify`]), and a two-person DM with a
//! blocked person leaves the DM list ([`crate::state::dms::listed_dms`]); group DMs stay. In a shared server voice channel
//! a blocked person is still heard: the voice tile reads [`is_blocked`] to mark them.

use std::collections::BTreeSet;
use std::sync::Arc;

use tokio::sync::oneshot;

use crate::client::{Client, ClientError, Inner};
use crate::state::{AppState, UserId};
use crate::sync::api::try_core;
use crate::sync::value::{DecodeError, Rows, at_least, bin16};

type Done<T> = oneshot::Receiver<Result<T, ClientError>>;

/// One change (or read) at a time: a change's list is published before the next change reads its own, so an older list
/// never replaces a newer one.
static ORDER: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The blocks area's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Blocks {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Blocks`] handle.
    pub fn blocks(&self) -> Blocks {
        Blocks {
            inner: self.inner().clone(),
        }
    }
}

/// Whether this account blocked `user` on this device.
pub fn is_blocked(state: &AppState, user: UserId) -> bool {
    state.blocked.contains(&user)
}

/// The core's `blocked_users`: `[[user_id, since]…]`; only the ids are kept.
pub(crate) fn decode_blocked(raw: &[u8]) -> Result<BTreeSet<UserId>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| Ok(UserId(bin16(&at_least(row, 2)?[0])?)))
        .collect()
}

/// The block list as the client starts with it, from the core's `blocked_users` read, and whether it could not be read
/// (final wave, T9). An unreadable list is not an empty one: the client starts with no blocks it cannot know, logs an
/// id-free warning and flags it ([`AppState::blocked_unreadable`]), which Settings → Privacy shows instead of the empty
/// line. The next read that succeeds (a block, an unblock, [`Blocks::load`]) clears the flag.
pub(crate) fn initial_blocked<E>(raw: Result<Vec<u8>, E>) -> (BTreeSet<UserId>, bool) {
    match raw.ok().map(|raw| decode_blocked(&raw)) {
        Some(Ok(blocked)) => (blocked, false),
        _ => {
            log::warn!(
                "blocks: the block list could not be read at start; no blocks apply until it is read"
            );
            (BTreeSet::new(), true)
        }
    }
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The block list read again and published after an account sync merge of the blocks section (`blocked_users` holds
/// the synced blocks with the local ones): a ring of a newly blocked caller ends, and every badge is read again.
pub(crate) fn reload(inner: &Arc<Inner>) -> Done<()> {
    Blocks {
        inner: inner.clone(),
    }
    .apply(Change::Read)
}

/// What a change writes to the core.
#[derive(Clone, Copy)]
enum Change {
    Read,
    Block(UserId),
    Unblock(UserId),
}

impl Blocks {
    /// Reads the block list from the core and publishes it.
    pub fn load(&self) -> Done<()> {
        self.apply(Change::Read)
    }

    /// Blocks `user` on this device: the core only, nothing is sent. A ring of theirs showing now ends; every badge is
    /// read again. Blocking oneself is refused (`E_CORE_INPUT`).
    pub fn block(&self, user: UserId) -> Done<()> {
        self.apply(Change::Block(user))
    }

    /// Lifts the block of `user` on this device: the core only, nothing is sent. Every badge is read again.
    pub fn unblock(&self, user: UserId) -> Done<()> {
        self.apply(Change::Unblock(user))
    }

    fn apply(&self, change: Change) -> Done<()> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let _order = ORDER.lock().await;
            let now = now_s();
            let raw = try_core(inner.engine().core(), move |c| {
                match change {
                    Change::Read => {}
                    Change::Block(u) => c.block_user(&u.0, now)?,
                    Change::Unblock(u) => c.unblock_user(&u.0, now)?,
                }
                c.blocked_users()
            })
            .await
            .map_err(|e| ClientError::Sync(e.to_string()))?
            .map_err(|e| ClientError::Sync(e.code.to_owned()))?;
            let blocked = decode_blocked(&raw)
                .map_err(|e| ClientError::Sync(format!("E_CORE_DECODE: {e}")))?;
            let before = inner.snapshot().blocked.clone();
            let changed = before != blocked;
            // Whoever is blocked now and was not: this change's user, or (a read after an account sync merge) a block
            // made on another device.
            let added: Vec<UserId> = blocked.difference(&before).copied().collect();
            inner
                .publish_settled(move |s| {
                    s.blocked = blocked;
                    s.blocked_unreadable = false;
                })
                .await?;
            if changed {
                for user in added {
                    crate::features::ring::drop_rings_of(&inner, user);
                }
                // Every badge: the core's counts leave a blocked sender's messages out.
                inner.reread([0; 16]);
                // The inbox and the open thread counts leave a blocked sender's rows out (or take them back): read them
                // again so a change shows at once. A failed read leaves what showed; the next read replaces it.
                let _ = crate::features::mentions::reload(&inner).await;
                crate::features::threads::refresh_tracked(&inner).await;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::frames::Value;

    #[test]
    fn the_block_list_decodes_to_its_ids() {
        let row =
            |b: u8, since: u64| Value::Array(vec![Value::Bytes(vec![b; 16]), Value::Uint(since)]);
        let raw = Value::Array(vec![row(0x10, 5), row(0x30, 7)]).encode();
        let got = decode_blocked(&raw).unwrap();
        assert_eq!(
            got.into_iter().collect::<Vec<_>>(),
            vec![UserId([0x10; 16]), UserId([0x30; 16])]
        );
        assert!(decode_blocked(&Value::Array(vec![Value::Uint(1)]).encode()).is_err());
    }

    /// Final wave (T9): a block list that cannot be read at start is not an empty one. The client starts with no blocks
    /// it cannot know, but says the list is unreadable, so Settings → Privacy shows it instead of "You haven’t blocked
    /// anyone."; a readable list (even an empty one) is not flagged.
    #[test]
    fn an_unreadable_block_list_at_start_is_flagged_not_empty() {
        let one = Value::Array(vec![Value::Array(vec![
            Value::Bytes(vec![7; 16]),
            Value::Uint(1),
        ])])
        .encode();
        let (got, unreadable) = initial_blocked::<()>(Ok(one));
        assert_eq!(got.into_iter().collect::<Vec<_>>(), vec![UserId([7; 16])]);
        assert!(!unreadable);
        let (got, unreadable) = initial_blocked::<()>(Ok(Value::Array(vec![]).encode()));
        assert!(got.is_empty() && !unreadable, "an empty list is readable");
        let (got, unreadable) = initial_blocked(Err("store unavailable"));
        assert!(got.is_empty() && unreadable, "a failed read is flagged");
        let (got, unreadable) =
            initial_blocked::<()>(Ok(Value::Array(vec![Value::Uint(1)]).encode()));
        assert!(
            got.is_empty() && unreadable,
            "an undecodable list is flagged"
        );
    }

    #[test]
    fn is_blocked_reads_the_published_list() {
        let mut s = AppState::default();
        assert!(!is_blocked(&s, UserId([1; 16])));
        s.blocked.insert(UserId([1; 16]));
        assert!(is_blocked(&s, UserId([1; 16])));
        assert!(!is_blocked(&s, UserId([2; 16])));
    }
}
