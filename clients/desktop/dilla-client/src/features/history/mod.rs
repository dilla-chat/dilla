//! Part C wave 4: new-member history (protocol/09 § History, protocol/04 § History envelopes).
//!
//! [`share`] is the sharer: when someone gains a channel, the instance raises a history request and signals the devices
//! that may answer it (op 22), and a device that was offline reads the open requests after its next ready. This device
//! decides whether it may and will answer, claims the request, seals a bundle of what it holds, uploads the parts and
//! sends the type-7 envelope that points at them. A "no" at any step drops the request silently: only an outcome code
//! and a count reach the diagnostics slice ([`crate::state::diagnostics::DiagnosticsState::history_shares`]), never an
//! id, a name or content.

//!
//! [`receive`] is the joiner: a type 7 naming this device is verified against the request's claimant, downloaded within
//! the bundle bound, checked against the instance's fingerprint rows and imported as shared history (Task 26).

pub mod receive;
pub mod share;

use std::sync::Arc;

use crate::client::{Client, Inner};

/// The history area's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct History {
    #[cfg_attr(
        not(feature = "testing"),
        allow(dead_code, reason = "the testing hold is its only reader")
    )]
    inner: Arc<Inner>,
}

impl Client {
    /// The [`History`] handle.
    pub fn history(&self) -> History {
        History {
            inner: self.inner().clone(),
        }
    }
}

impl History {
    /// Feature `testing`: from now on, a share that has uploaded its parts waits before it reads the opt-ins again and
    /// queues its type 7, until the answered [`share::Hold`] is released (a test withdraws an opt-in meanwhile).
    #[cfg(feature = "testing")]
    pub fn hold_before_send(&self) -> share::Hold {
        self.inner.sharer().hold()
    }

    /// Feature `testing`: from now on, a share whose type 7 was stored waits before it reports the request done, until
    /// the answered [`share::Hold`] is released (a test lets the claim lapse meanwhile).
    #[cfg(feature = "testing")]
    pub fn hold_before_done(&self) -> share::Hold {
        self.inner.sharer().hold_done()
    }

    /// Feature `testing`: from now on, this device's import of a held type 7 waits before it reads the request, until
    /// the answered [`share::Hold`] is released.
    #[cfg(feature = "testing")]
    pub fn hold_before_receive(&self) -> share::Hold {
        self.inner.receiver().hold.set()
    }

    /// Feature `testing`: from now on, this device's import of a held type 7 waits once it ended (its rows imported and
    /// read again, when it imported) and before it publishes its progress and counts its outcome, until the answered
    /// [`share::Hold`] is released.
    #[cfg(feature = "testing")]
    pub fn hold_before_outcome(&self) -> share::Hold {
        self.inner.receiver().outcome_hold.set()
    }

    /// Feature `testing`: holds offers to `bytes` of plaintext (plus each part's tag) instead of 64 MiB, so a test's small
    /// bundle counts as oversized.
    #[cfg(feature = "testing")]
    pub fn set_import_limit(&self, bytes: u64) {
        *self
            .inner
            .receiver()
            .limit
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(bytes);
    }

    /// Feature `testing`: the receiver's bookkeeping, published as each scan ends.
    #[cfg(feature = "testing")]
    pub fn receiver_stats(&self) -> tokio::sync::watch::Receiver<receive::ReceiverStats> {
        self.inner.receiver().stats.subscribe()
    }

    /// Feature `testing`: the bundle parts this device downloaded so far.
    #[cfg(feature = "testing")]
    pub fn parts_fetched(&self) -> u64 {
        self.inner
            .receiver()
            .fetched
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    /// Feature `testing`: answers `wanted` as if op 22 had named it: a test plays a server that names whom it likes as
    /// the joiner, which an honest instance never does.
    #[cfg(feature = "testing")]
    pub fn inject_wanted(&self, wanted: crate::gateway::frames::HistoryWantedFrame) {
        share::on_wanted(&self.inner, wanted);
    }

    /// Feature `testing`: one socket request on this client's session (no 429 retry), answering its status and body: a
    /// test reads a request's state as the joiner, or adds a group DM participant, through the app's own connection.
    #[cfg(feature = "testing")]
    pub fn socket_request(
        &self,
        method: &'static str,
        path: String,
        body: Option<Vec<u8>>,
    ) -> tokio::sync::oneshot::Receiver<Result<(u16, Vec<u8>), crate::ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            share::socket(&inner, method, path, body)
                .await
                .ok_or_else(|| crate::ClientError::Sync("E_NETWORK".into()))
        })
    }
}
