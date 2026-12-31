//! The history archive (Part C wave 3, protocol/06 § Archive and § Restore), as the UI reads it: how a restore on a new
//! device is going, and how full the account's archive is. Nothing here names a message, a group or a chunk's bytes:
//! a gap is the writing device and its chunk number only.

use super::DeviceId;

/// The restore of the account's history archive on this device, after a recovery-key sign-in
/// ([`crate::account::archive`]). Live sync runs beside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RestoreState {
    /// No restore is under way on this device (none was owed, or one will start at the next ready).
    #[default]
    Idle,
    /// The manifest was read and opened: `done` of its `total` chunks were downloaded and imported, newest first.
    Running { done: u32, total: u32 },
    /// Every chunk the manifest lists was tried. `gaps` are the chunks that could not be restored (missing on the
    /// instance, or failing a check: they do not open, or their `blob_id` disagrees), by writing device and
    /// `chunk_seq`; nothing of a gap was stored, and the rest was.
    Done { gaps: Vec<(DeviceId, u64)> },
    /// The instance stores no history archive for the account: nothing to restore. (A manifest that comes later, while the
    /// device follows it, is restored and reads `Done`.)
    NoArchive,
}

/// The account's archive storage: `used` bytes (the sizes of every stored archive chunk and the manifest, kinds 2
/// and 3, summed from the backup index the sync engine reads on every fetch, and replaced by the instance's own count
/// when it refuses an archive upload), of `quota` bytes when known. The quota is told only by a `507 E_STORAGE_FULL`
/// of an archive PUT (protocol/09 § Backups: it carries `[used, quota]`); `None` until one was met.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ArchiveUsage {
    pub used: u64,
    pub quota: Option<u64>,
}

/// The archive writer's progress on this device: counters a test or the diagnostics wait on (codes only).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ArchiveReport {
    /// Writer passes finished (one per upload tick of the sync engine).
    pub passes: u64,
    /// Chunks of this device that a manifest accepted by the instance lists (each confirmed to the core).
    pub chunks: u64,
    /// Manifest writes another device's write beat (`409`): fetched, merged and written again.
    pub conflicts: u64,
    /// This device's oldest chunks dropped from the manifest and deleted to make room under the quota.
    pub dropped: u64,
    /// This device's orphaned chunks (stored, listed by no manifest, not in hand) deleted.
    pub swept: u64,
    /// Times the copied edits without a message were removed.
    pub edit_passes: u64,
    /// The latest storage the instance reported.
    pub usage: Option<ArchiveUsage>,
    /// The last pass's failure (a stable code), cleared by a pass that finishes its work.
    pub failed: Option<String>,
    /// Archiving stopped until the next start, with the code (`E_CORE_LIMIT`, `E_CORE_STATE`, `E_CORE_ROLLBACK`,
    /// `E_STORAGE_FULL`; see [`crate::account::archive`]).
    pub stopped: Option<String>,
}
