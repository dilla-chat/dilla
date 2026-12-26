//! The device session's bearer token, one type for the HTTP transport and the gateway (re-exported from
//! [`crate::http`] and [`crate::gateway`]). Every clone shares the one slot, so a session the sync engine renews reaches
//! the next HTTP call and the next gateway connect. The token is zeroized when it is replaced, cleared or the last clone
//! drops, and it is never printed.

use std::sync::{Arc, RwLock};

use zeroize::Zeroizing;

#[derive(Clone, Default)]
pub struct AuthToken(Arc<RwLock<Held>>);

#[derive(Default)]
struct Held {
    token: Option<Zeroizing<String>>,
    /// The host is not the pinned instance ([`AuthToken::close`]).
    closed: bool,
}

impl AuthToken {
    /// A token as the instance issued it.
    pub fn new(token: impl Into<String>) -> Self {
        let this = Self::default();
        this.set(token);
        this
    }

    /// No session yet: only the routes that take no bearer are answered.
    pub fn anonymous() -> Self {
        Self::default()
    }

    fn held(&self) -> std::sync::RwLockReadGuard<'_, Held> {
        self.0
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn change(&self) -> std::sync::RwLockWriteGuard<'_, Held> {
        self.0
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Replaces the token (a new session). The old one is zeroized as it drops. A closed one takes none.
    pub fn set(&self, token: impl Into<String>) {
        let token = Zeroizing::new(token.into());
        let mut held = self.change();
        if !held.closed {
            held.token = Some(token);
        }
    }

    /// Forgets the token (sign-out).
    pub fn clear(&self) {
        self.change().token = None;
    }

    /// Forgets the token for good: the host was found not to be the pinned instance. Nothing that shares this token sends
    /// anything to it any more, and no token comes back.
    pub(crate) fn close(&self) {
        *self.change() = Held {
            token: None,
            closed: true,
        };
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.held().closed
    }

    /// Whether a token is held.
    pub fn is_set(&self) -> bool {
        self.held().token.is_some()
    }

    /// Runs `f` on the token without copying it out of its zeroizing buffer.
    pub(crate) fn with<R>(&self, f: impl FnOnce(Option<&str>) -> R) -> R {
        f(self.held().token.as_ref().map(|t| t.as_str()))
    }
}

impl std::fmt::Debug for AuthToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuthToken(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_one_slot_and_never_print() {
        let a = AuthToken::new("secret");
        let b = a.clone();
        b.set("renewed");
        assert_eq!(a.with(|t| t.map(str::to_owned)), Some("renewed".into()));
        assert_eq!(format!("{a:?}"), "AuthToken(<redacted>)");
        a.clear();
        assert!(!b.is_set());
    }

    /// Closed is for good and for every clone: a session that was on its way is not taken any more.
    #[test]
    fn a_closed_token_takes_no_other() {
        let a = AuthToken::new("secret");
        let shared = a.clone();
        a.close();
        shared.set("another");
        assert!(!a.is_set() && !shared.is_set() && shared.is_closed());
        shared.clear();
        assert!(a.is_closed(), "clearing does not open it");
    }
}
