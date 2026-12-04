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

/// The engine's progress: its status, and counters a test or the diagnostics wait on (a status alone can repeat).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub status: SyncStatus,
    /// Passes the engine finished (fetches and ticks).
    pub passes: u64,
    /// Readies whose backup pass decided whether this device syncs (the engine started or nudged, or sync is off).
    pub readies: u64,
}
