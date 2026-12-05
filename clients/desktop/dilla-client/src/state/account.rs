//! The account record's sync, as the UI reads it (Part C wave 2, protocol/06 § Account record): whether this device
//! syncs its settings, read positions, blocks and verifications, and how the last pass went. Nothing here names a
//! setting, a user or a group: a failure is a stable code only.

use std::time::SystemTime;

/// What the sync engine ([`crate::account::sync::SyncEngine`]) is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SyncStatus {
    /// This device does not hold K_backup (or is not signed in): nothing syncs.
    #[default]
    Off,
    /// The last pass ended with everything it could do done, at `last`.
    Idle { last: SystemTime },
    /// A pass is running.
    Syncing,
    /// The last pass left something undone: the stable code of the first failure (`E_NETWORK`, `E_RATE_LIMITED`, a
    /// core code such as `E_CORE_INPUT` for a section this device could not open). The next tick or nudge tries again.
    Failed(String),
}

/// The account record's sync as the app state carries it (ruling R22): published on every change of the engine's report,
/// so the Settings section and the turn-on prompt draw from the state and never poll.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncState {
    pub status: SyncStatus,
    /// A ready's backup pass has decided whether this device syncs (or sync is on): until then an `Off` status is "not
    /// known yet", not "off", so a device that syncs never flashes the prompt to turn it on.
    pub checked: bool,
}

impl SyncState {
    /// What the app state carries of the engine's `report`.
    pub fn of(report: &SyncReport) -> Self {
        Self {
            status: report.status.clone(),
            checked: report.readies > 0 || report.status != SyncStatus::Off,
        }
    }

    /// Sync is known to be off on this device (the prompt to turn it on may show).
    pub fn is_off(&self) -> bool {
        self.checked && self.status == SyncStatus::Off
    }
}

/// The engine's progress: its status, and counters a test or the diagnostics wait on (a status alone can repeat).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub status: SyncStatus,
    /// Passes the engine finished (fetches and ticks).
    pub passes: u64,
    /// Upload passes the engine finished (ticks, forced ones included), so a test waits for an upload and not for a
    /// fetch that ended first.
    pub uploads: u64,
    /// Upload passes the engine started. Passes run one at a time, so the upload pass numbered `n` (counted here when
    /// it starts) has ended once `uploads >= n`.
    pub uploads_started: u64,
    /// Readies whose backup pass decided whether this device syncs (the engine started or nudged, or sync is off).
    pub readies: u64,
}
