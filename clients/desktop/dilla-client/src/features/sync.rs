//! Area **sync** (Part C wave 2, Task 8): the account record's settings applied on this device, and turning sync on.
//!
//! - **Recording.** A setter of a synced preference (protocol/06 § Account record: appearance, the notification
//!   default, sounds, modes and mutes, the voice keys) writes its preference at once and queues its record
//!   ([`write_recorded`], [`Sync::record_key`]; the appearance setters record in their own core call, [`record_in`]): a
//!   setter on the UI thread never waits for the core. The worker hands it to the core's `sync_setting_record`, on a
//!   device that syncs (holds K_backup) only, and only for a value the entry does not hold already. A device that does
//!   not sync records nothing; turning sync on seeds what it holds instead ([`Sync::turn_on`]).
//! - **Applying.** What the engine ([`crate::account::sync::SyncEngine`]) merged reaches the same ordered worker
//!   ([`on_applied`]). Each changed setting is applied with the value its entry holds **when it is written** (never the
//!   merge's older copy), checked ([`change_of`]) and written through the setters' own write path without being
//!   recorded again (no echo). A key with a local change whose record has not run yet is left alone
//!   (`Applier::pending`): that record carries the newer stamp. The mute and deafen keys are the app's: they are
//!   published ([`crate::state::voice_prefs::SyncedKeys`]) for the desktop to bind. A blocks merge publishes the block
//!   list again, a read-marker merge the badges, a verification merge the trust slice. Settings the core kept for a
//!   channel or server this device did not know yet are drained (`account_sync_take_applied`) when a group of it is
//!   first seen or rejoined.
//!
//! Nothing here logs a setting's value, a key, a user or a group: a failure is a stable code.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use crate::client::{Client, Inner};
use crate::features::devices::RECOVERY_KEY_LENGTH;
use crate::features::notify::{self, DefaultChoice, NotifyMode};
use crate::features::voice_prefs::{Setting, VoiceAction, VoiceKeys, values as voice};
use crate::gateway::frames::Value;
use crate::prefs::Prefs;
use crate::state::account::SyncStatus;
use crate::state::profile::{DensitySetting, KEY_DENSITY, KEY_REDUCE_MOTION, MotionSetting};
use crate::sync::api::try_core;
use dilla_core::client::{ClientCore, ClientError};

/// Why turning sync on did not finish. Each carries a stable code only, never the key typed.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SyncError {
    /// The key does not open this account's backup (or is not a recovery key at all).
    #[error("E_RECOVERY_KEY")]
    WrongKey,
    /// The key is not 52 characters long once spaces and dashes are dropped.
    #[error("E_KEY_LENGTH")]
    KeyLength,
    /// The instance could not be reached.
    #[error("E_NETWORK")]
    Network,
    /// Any other refusal, with its code (the core's, or the instance's).
    #[error("{0}")]
    Core(String),
}

/// The sync area's handle: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Sync {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Sync`] handle.
    pub fn sync(&self) -> Sync {
        Sync {
            inner: self.inner().clone(),
        }
    }
}

impl Sync {
    /// Whether this device syncs, and how its last pass went ([`SyncStatus::Off`] on a device without K_backup).
    pub fn status(&self) -> SyncStatus {
        self.inner.upkeep().sync_status()
    }

    /// Turns sync on with the recovery key typed (a device an older release enrolled): the instance's state object is
    /// fetched, the key checked against it and kept, the settings this device holds seeded under every newer one of the
    /// account, and the engine started, which fetches the account's record at once. A key typed while sync is already
    /// on is checked the same way and changes nothing.
    ///
    /// Once the key is kept, sync is on whatever follows: a seed that fails is logged by its code (that setting of this
    /// device's does not join the record until it is changed again) and the engine starts anyway, so a device never
    /// holds the key with sync stopped.
    ///
    /// The key lives only in `Zeroizing` buffers and never reaches an error or a log.
    pub fn turn_on(&self, typed_key: &str) -> oneshot::Receiver<Result<(), SyncError>> {
        let typed = Zeroizing::new(typed_key.to_owned());
        let (tx, rx) = oneshot::channel();
        let inner = self.inner.clone();
        drop(self.inner.spawn(async move {
            let _ = tx.send(turn_on(&inner, typed).await);
            Ok(())
        }));
        rx
    }

    /// The "Sync now" button: checks for other devices' changes (a fetch) and uploads this device's (an upload pass),
    /// at once (nothing while sync is off).
    pub fn sync_now(&self) {
        self.inner.upkeep().sync_now();
    }

    /// The desktop set the app's mute or deafen key ([`VoiceKeys::apply`] on the device's prefs; `None`: its default):
    /// recorded for the account on a device that syncs. Push to talk is the instance's and records through its own
    /// setter, so it is ignored here, as is a chord that names no key (`None`).
    ///
    /// Answers this set's mark: the client publishes it as the action's
    /// [`SyncedKey::set_here_seq`](crate::state::voice_prefs::SyncedKey) after every synced key that could have raced
    /// it, so the desktop holds synced keys of that action back until the state carries at least this mark.
    pub fn record_key(&self, action: VoiceAction, chord: Option<&str>) -> Option<u64> {
        if action == VoiceAction::PushToTalk {
            return None;
        }
        let Ok(keys) = VoiceKeys::default().with(action, chord) else {
            return None;
        };
        let value = keys
            .get(action)
            .filter(|c| Some(*c) != VoiceKeys::default_of(action))
            .map(str::to_owned);
        // The desktop wrote the device's prefs already; only the record is this client's.
        let key = VoiceKeys::pref_key(action);
        let set_ms = now_ms();
        let seq = mark_pending(&self.inner, key);
        made(&self.inner, key, seq);
        // After the mark: an apply that passed its pending check published its key before this (it publishes under the
        // pending lock), so the desktop sees this local set as the newer.
        self.inner.publish(move |s| {
            let keys = &mut s.voice_prefs.synced_keys;
            keys.revision += 1;
            let revision = keys.revision;
            let slot = match action {
                VoiceAction::Mute => &mut keys.mute,
                VoiceAction::Deafen => &mut keys.deafen,
                VoiceAction::PushToTalk => return,
            };
            slot.set_here_at = revision;
            slot.set_here_seq = slot.set_here_seq.max(seq);
        });
        enqueue(
            &self.inner,
            Job::Record(Record {
                key: key.to_owned(),
                value,
                set_ms,
                seq: Some(seq),
                order: seq,
                attempt: 1,
            }),
        );
        Some(seq)
    }

    /// Feature `testing`: answers once every apply asked for before it is done.
    #[cfg(feature = "testing")]
    pub fn settled(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        enqueue(&self.inner, Job::Settled(tx));
        rx
    }

    /// Feature `testing`: how many synced preference changes this client recorded (a value the entry held already is
    /// not one).
    #[cfg(feature = "testing")]
    pub fn setting_records(&self) -> u64 {
        self.inner.sync_applier().records.load(Ordering::Acquire)
    }
}

async fn turn_on(inner: &Arc<Inner>, typed: Zeroizing<String>) -> Result<(), SyncError> {
    let key = crate::signin::normalise_recovery_key(&typed);
    drop(typed);
    if key.chars().count() != RECOVERY_KEY_LENGTH {
        return Err(SyncError::KeyLength);
    }
    dilla_core::client::recovery_key_check(&key).map_err(|_| SyncError::WrongKey)?;
    let state = match inner.api().get_backup(1).await {
        Ok(Some(state)) => state,
        Ok(None) => return Err(SyncError::Core("E_NOT_FOUND".into())),
        Err(e) if e.status == 0 => return Err(SyncError::Network),
        Err(e) => return Err(SyncError::Core(e.code)),
    };
    let prefs = inner.prefs().clone();
    let device = device_prefs(&prefs);
    let seeded = try_core(inner.engine().core(), move |c| {
        c.k_backup_enable(&key, &state).map_err(|e| {
            if e.code == "E_RECOVERY_KEY" {
                SyncError::WrongKey
            } else {
                SyncError::Core(e.code.to_owned())
            }
        })?;
        drop(key);
        // The key is kept: sync is on from here, and a seed that fails only leaves these settings out.
        Ok(seed(c, &prefs, device.as_ref(), false))
    })
    .await
    .map_err(|_| SyncError::Core("E_CORE_POISONED".into()))??;
    if let Err(code) = seeded {
        log::warn!("sync: the device's settings were not all seeded: {code}");
    }
    inner
        .upkeep()
        .sync_turned_on(Arc::new(crate::client::AccountSyncSink::new(inner)));
    // Settings kept for channels this device knows now.
    queue_drain(inner);
    Ok(())
}

/// Seeds the synced settings this device holds under every value of the account (turning sync on never overwrites the
/// account's settings): appearance from the store, the rest from the instance's prefs, the mute and deafen keys from
/// the device's (`<root>/desktop.json`). With `once`, a store seeded before changes nothing (the engine's first start on
/// a device that already held K_backup); turning sync on seeds again.
fn seed(
    c: &mut ClientCore,
    prefs: &Prefs,
    device: Option<&Prefs>,
    once: bool,
) -> Result<(), String> {
    let held = c.settings().map_err(|e| e.code.to_owned())?;
    let mut local = prefs.text_values();
    if let Some(device) = device {
        local.extend(
            [voice::MUTE_CHORD, voice::DEAFEN_CHORD]
                .into_iter()
                .filter_map(|k| Some((k.to_owned(), device.get::<String>(k)?))),
        );
    }
    // Wire 9: the own picture's record, held in the core rather than the prefs (its key never sits in a plain file).
    if let Ok(Some(record)) = c.avatar_own_export() {
        local.push((
            crate::features::avatars::runtime::AVATAR_RECORD.to_owned(),
            record,
        ));
    }
    c.sync_settings_seed(&seeds(&text_rows(&held), &local), once)
        .map(|_| ())
        .map_err(|e| e.code.to_owned())
}

/// The engine's first start on this device ([`crate::account::sync::SyncSink::seed`]): the synced settings this device
/// holds are seeded once per store, as turning sync on seeds them. Runs under the core, off the UI thread.
pub(crate) fn seed_once(inner: &Inner, c: &mut ClientCore) -> Result<(), String> {
    let prefs = inner.prefs().clone();
    let device = device_prefs(&prefs);
    seed(c, &prefs, device.as_ref(), true)
}

/// The app's prefs (`<root>/desktop.json`) of the instance whose prefs are `instance` (`<root>/instances/<n>/prefs.json`),
/// where the desktop keeps the mute and deafen keys; `None` for a store outside that layout (a test's).
fn device_prefs(instance: &Prefs) -> Option<Prefs> {
    let instances = instance.path().parent()?.parent()?;
    if instances.file_name()? != "instances" {
        return None;
    }
    Some(Prefs::app(instances.parent()?))
}

/// The `[[key, value]…]` text rows of the core's `settings()`; anything else is skipped.
fn text_rows(raw: &[u8]) -> Vec<(String, String)> {
    let Ok(Value::Array(rows)) = Value::decode(raw) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|r| match r.as_array()? {
            [k, v] => Some((k.as_text()?.to_owned(), v.as_text()?.to_owned())),
            _ => None,
        })
        .collect()
}

/// Whether the account record carries preference `key`: the core's own predicate (every other key stays on this
/// device).
pub(crate) fn is_synced(key: &str) -> bool {
    dilla_core::client::synced_setting(key)
}

/// What turning sync on seeds: the synced settings this device holds, from the store's `app_settings` (appearance)
/// and its prefs (the rest), each only if it would apply here (a value [`change_of`] refuses is not sent).
pub(crate) fn seeds(
    store: &[(String, String)],
    prefs: &[(String, String)],
) -> Vec<(String, String)> {
    store
        .iter()
        .filter(|(k, _)| k == KEY_DENSITY || k == KEY_REDUCE_MOTION)
        .chain(
            prefs
                .iter()
                .filter(|(k, _)| k != KEY_DENSITY && k != KEY_REDUCE_MOTION),
        )
        .filter(|(k, v)| is_synced(k) && change_of(k, Some(v)).is_some())
        .cloned()
        .collect()
}

// ---- applying ------------------------------------------------------------------------------------------------------

/// One synced setting as this device applies it, checked. `None` values clear it (its default).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Density(Option<DensitySetting>),
    Motion(Option<MotionSetting>),
    /// A notification preference in the instance's prefs (`notify.*`).
    Notify {
        key: String,
        value: Option<String>,
    },
    /// The push-to-talk key.
    PttChord(Option<String>),
    /// The app's mute or deafen key, for the desktop to bind.
    DeviceKey(VoiceAction, Option<String>),
    /// A soundboard favourite (`soundboard.fav.<community>.<asset>`): `1` or cleared.
    Favourite {
        key: String,
        on: bool,
    },
    /// Wire 9: the own profile picture's record (`avatar.record`, ruling R2), or its tombstone. The core checks it
    /// when it is restored.
    AvatarRecord(Option<String>),
    /// Wire 10: the default skin tone (`emoji.tone`, `1` to `5`); `None` for none.
    EmojiTone(Option<dilla_emoji::Tone>),
    /// Wire 10: the recently picked emoji (`emoji.recent`); empty for a tombstone.
    EmojiRecent(Vec<crate::state::emoji::RecentEntry>),
}

/// A synced setting `key` at `value` as this device applies it; `None` when it does not apply here: a key this build
/// does not know, or a value its key does not admit.
pub(crate) fn change_of(key: &str, value: Option<&str>) -> Option<Change> {
    let notify = |ok: bool| {
        ok.then(|| Change::Notify {
            key: key.to_owned(),
            value: value.map(str::to_owned),
        })
    };
    let chord = || -> Option<Option<String>> {
        match value {
            None => Some(None),
            Some(v) => Some(Some(crate::features::voice_prefs::ptt::stored_chord(
                Some(v),
            )?)),
        }
    };
    match key {
        KEY_DENSITY => Some(Change::Density(match value {
            None => None,
            Some(v) => Some(DensitySetting::from_id(v)?),
        })),
        KEY_REDUCE_MOTION => Some(Change::Motion(match value {
            None => None,
            Some(v) => Some(MotionSetting::from_id(v)?),
        })),
        notify::KEY_DEFAULT => notify(value.is_none_or(|v| DefaultChoice::parse(v).is_some())),
        notify::KEY_SOUNDS | notify::KEY_SOUND_VOICE | notify::KEY_SOUND_RING => {
            notify(value.is_none_or(|v| v == "on" || v == "off"))
        }
        voice::PTT_CHORD => Some(Change::PttChord(chord()?)),
        voice::MUTE_CHORD => Some(Change::DeviceKey(VoiceAction::Mute, chord()?)),
        voice::DEAFEN_CHORD => Some(Change::DeviceKey(VoiceAction::Deafen, chord()?)),
        crate::features::avatars::runtime::AVATAR_RECORD => match value {
            Some("") => None,
            v => Some(Change::AvatarRecord(v.map(str::to_owned))),
        },
        crate::features::emoji::runtime::KEY_TONE => Some(Change::EmojiTone(match value {
            None => None,
            Some(v) => Some(dilla_emoji::Tone::from_key(v)?),
        })),
        crate::features::emoji::runtime::KEY_RECENT => Some(Change::EmojiRecent(match value {
            None => Vec::new(),
            Some(v) => crate::features::emoji::decode_recent(v)?,
        })),
        _ if favourite_key_shape(key) => match value {
            None => Some(Change::Favourite {
                key: key.to_owned(),
                on: false,
            }),
            Some("1") => Some(Change::Favourite {
                key: key.to_owned(),
                on: true,
            }),
            Some(_) => None,
        },
        _ => match scoped_kind(key)? {
            Scoped::Switch => notify(value.is_none_or(|v| v == "1")),
            Scoped::Mode => notify(value.is_none_or(|v| NotifyMode::parse(v).is_some())),
        },
    }
}

/// `soundboard.fav.<32 hex>.<32 hex>`, the ids as [`crate::state::hex`] writes them.
fn favourite_key_shape(key: &str) -> bool {
    let hexed =
        |s: &str| s.len() == 32 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    key.strip_prefix(crate::features::soundboard::FAV_PREFIX)
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(c, a)| hexed(c) && hexed(a))
}

/// What a per-channel or per-server notification key holds.
enum Scoped {
    /// A mute, or the server's @everyone switch: `1` or cleared.
    Switch,
    /// A channel's or a server's mode: `all`, `mentions` or `nothing`, or cleared.
    Mode,
}

/// The kind of a key under a synced prefix, `notify.<…>.<id>` with the id as [`crate::state::hex`] writes it (32
/// lowercase hex digits); `None` for any other key.
fn scoped_kind(key: &str) -> Option<Scoped> {
    const SCOPED: [(&str, Scoped); 5] = [
        ("notify.mute.channel.", Scoped::Switch),
        ("notify.mute.community.", Scoped::Switch),
        ("notify.everyone.community.", Scoped::Switch),
        ("notify.channel.", Scoped::Mode),
        ("notify.community.", Scoped::Mode),
    ];
    SCOPED.into_iter().find_map(|(prefix, kind)| {
        let id = key.strip_prefix(prefix)?;
        (id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then_some(kind)
    })
}

/// The keys of the changes a merge (or the core's queue of settings that became applicable) answered,
/// `[[key, value|null]…]`, in order. Each is applied with the value its entry holds when it is written; a row it
/// cannot read is skipped.
fn keys_of(changed: &[u8]) -> Vec<String> {
    let Ok(Value::Array(rows)) = Value::decode(changed) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|r| match r.as_array()? {
            [Value::Text(k), Value::Null | Value::Text(_)] => Some(k.clone()),
            _ => None,
        })
        .collect()
}

/// The ordered work of one client: records and applies run one at a time, in the order asked.
enum Job {
    /// Record a synced preference a setter wrote.
    Record(Record),
    /// The engine applied a section of `kind`; `changed` is its answer.
    Applied(u8, Vec<u8>),
    /// Apply the settings the core queued (a group appeared).
    Drain,
    #[cfg(feature = "testing")]
    Settled(oneshot::Sender<()>),
}

/// The client's sync worker and what it tracks ([`Inner::sync_applier`]).
#[derive(Default)]
pub(crate) struct Applier {
    tx: Mutex<Option<mpsc::UnboundedSender<Job>>>,
    /// The synced keys a setter wrote whose record has not run yet, each with the mark of its newest change. Held only
    /// around a mark, a check and a preference write, never around core work: a setter on the UI thread never waits
    /// for the core. A setter marks its key before it writes; an apply, after reading the entry (under the core),
    /// skips a marked key and writes the others under this lock, so it never writes over a change made since.
    pending: Mutex<PendingRecords>,
    /// Groups whose first sight asked for a drain.
    seen: Mutex<HashSet<[u8; 16]>>,
    /// A drain is queued and not begun: a burst of new groups (a session's first readies) asks for one drain.
    drain_queued: AtomicBool,
    /// Synced preference changes recorded.
    records: AtomicU64,
    /// Records the core refused, tried again on the next drain (at most [`RECORD_ATTEMPTS`] tries in all).
    retry: Mutex<Vec<Record>>,
}

/// A setter's change of synced preference `key` to `value`, waiting for its record.
#[derive(Clone)]
struct Record {
    key: String,
    value: Option<String>,
    /// When the person made it (ms): an entry stamped after it, merged meanwhile, is the newer change and wins.
    set_ms: u64,
    /// Its mark in [`Applier::pending`]; `None` for a retry, which marks nothing (a key never stays held back).
    seq: Option<u64>,
    /// Its mark, kept by a retry too: a newer change of the same key made here (a higher mark) supersedes it.
    order: u64,
    /// 1 for the first try.
    attempt: u32,
}

/// How many times a record that the core refused is tried (the first try and the retries on later drains).
const RECORD_ATTEMPTS: u32 = 3;

#[cfg(test)]
impl Applier {
    /// The refused records waiting for a drain.
    pub(crate) fn retries_waiting(&self) -> usize {
        lock(&self.retry).len()
    }
}

/// [`Applier::pending`]: the newest mark per key still waiting for its record, the newest mark per key of a change
/// actually made (its write succeeded), the wall of this device's own last record per key (both never cleared: one per
/// synced key this device changed), and the last mark handed out.
#[derive(Default)]
struct PendingRecords {
    keys: std::collections::HashMap<String, u64>,
    newest: std::collections::HashMap<String, u64>,
    own_wall: std::collections::HashMap<String, u64>,
    last: u64,
}

/// Marks a local change of `key` waiting for its record and answers its mark.
fn mark_pending(inner: &Inner, key: &str) -> u64 {
    let mut pending = lock(&inner.sync_applier().pending);
    pending.last += 1;
    let seq = pending.last;
    pending.keys.insert(key.to_owned(), seq);
    seq
}

/// The change marked `seq` of `key` was made (its write succeeded): an earlier change of the key is superseded by it.
fn made(inner: &Inner, key: &str, seq: u64) {
    let mut pending = lock(&inner.sync_applier().pending);
    let newest = pending.newest.entry(key.to_owned()).or_default();
    *newest = (*newest).max(seq);
}

/// The wall of this device's own last record of `key`, if it recorded one.
fn own_wall(inner: &Inner, key: &str) -> Option<u64> {
    lock(&inner.sync_applier().pending)
        .own_wall
        .get(key)
        .copied()
}

/// Whether a newer change of `key` than the one marked `order` was made here since.
fn changed_since(inner: &Inner, key: &str, order: u64) -> bool {
    lock(&inner.sync_applier().pending)
        .newest
        .get(key)
        .is_some_and(|newest| *newest > order)
}

/// The record marked `seq` ran (or its change was not made): `key` is no longer pending unless a newer change marked it.
fn clear_pending(inner: &Inner, key: &str, seq: u64) {
    let mut pending = lock(&inner.sync_applier().pending);
    if pending.keys.get(key) == Some(&seq) {
        pending.keys.remove(key);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn enqueue(inner: &Arc<Inner>, job: Job) {
    let applier = inner.sync_applier();
    let mut tx = lock(&applier.tx);
    // A worker that ended (its client stopping, or a panic) is started again.
    let job = match tx.as_ref() {
        None => job,
        Some(t) => match t.send(job) {
            Ok(()) => return,
            Err(mpsc::error::SendError(job)) => job,
        },
    };
    let (send, rx) = mpsc::unbounded_channel();
    let _ = send.send(job);
    *tx = Some(send);
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        work(weak, rx).await;
        Ok(())
    }));
}

async fn work(inner: Weak<Inner>, mut rx: mpsc::UnboundedReceiver<Job>) {
    while let Some(job) = rx.recv().await {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        match job {
            Job::Record(r) => record(&inner, r).await,
            Job::Applied(kind, changed) => applied(&inner, kind, &changed).await,
            Job::Drain => {
                // Cleared before the read: a group that appears during it queues another drain.
                inner
                    .sync_applier()
                    .drain_queued
                    .store(false, Ordering::Release);
                // Records the core refused earlier are tried again first.
                let retries = std::mem::take(&mut *lock(&inner.sync_applier().retry));
                for r in retries {
                    record(&inner, r).await;
                }
                drain(&inner).await;
            }
            #[cfg(feature = "testing")]
            Job::Settled(tx) => {
                let _ = tx.send(());
            }
        }
    }
}

pub(crate) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A setter's write of preference `key` in the instance's prefs, then its record for the account, queued: the write is
/// file I/O only, so a setter on the UI thread never waits for the core. The key is marked pending first, so no apply
/// writes over it before its record (which carries the newer stamp) has run. A key that does not sync is only written.
pub(crate) fn write_recorded<E>(
    inner: &Arc<Inner>,
    key: &str,
    write: impl FnOnce() -> Result<(), E>,
) -> Result<(), E> {
    if !is_synced(key) {
        return write();
    }
    let set_ms = now_ms();
    let seq = mark_pending(inner, key);
    let written = {
        // Under the lock an apply writes under: the value captured is the one this write left.
        let _pending = lock(&inner.sync_applier().pending);
        write().map(|()| inner.prefs().get::<String>(key))
    };
    match written {
        Ok(value) => {
            made(inner, key, seq);
            enqueue(
                inner,
                Job::Record(Record {
                    key: key.to_owned(),
                    value,
                    set_ms,
                    seq: Some(seq),
                    order: seq,
                    attempt: 1,
                }),
            );
            Ok(())
        }
        Err(e) => {
            clear_pending(inner, key, seq);
            Err(e)
        }
    }
}

/// Records a setter's change on the core, off the async workers, and clears its pending mark.
///
/// - A newer change of the same key made here since (a retry overtaken by a later set) supersedes it: nothing is
///   recorded; the newer change records itself.
/// - Another device's change made after it and merged meanwhile wins ([`record_in`]): nothing is recorded, and that
///   entry's value is applied here instead.
/// - A refusal by the core is kept and tried again on a later drain, at most [`RECORD_ATTEMPTS`] tries in all; after
///   the last it is logged by its code once and dropped (the preference stays written here; its next change records
///   again).
async fn record(inner: &Arc<Inner>, r: Record) {
    let me = inner.clone();
    let job = r.clone();
    let recorded = try_core(inner.engine().core(), move |c| {
        let recorded = if changed_since(&me, &job.key, job.order) {
            Ok(Recorded::No)
        } else {
            let own = own_wall(&me, &job.key);
            record_in(c, &job.key, job.value.as_deref(), job.set_ms, own).and_then(|r| {
                // The stamp of this device's own record, which never supersedes this device's next change.
                if r == Recorded::Yes
                    && let Some(wall) = c.sync_setting_wall(&job.key)?
                {
                    lock(&me.sync_applier().pending)
                        .own_wall
                        .insert(job.key.clone(), wall);
                }
                Ok(r)
            })
        };
        // Cleared while the core is held: an apply reads the entry under it, so it sees the record or the mark.
        if let Some(seq) = job.seq {
            clear_pending(&me, &job.key, seq);
        }
        recorded
    })
    .await;
    match recorded {
        Ok(Ok(Recorded::Yes)) => noted_record(inner),
        Ok(Ok(Recorded::No)) => {}
        Ok(Ok(Recorded::Superseded)) => apply(inner, vec![r.key]).await,
        // Waits for the next drain (a group seen or joined, sync turned on); nothing loops on it.
        Ok(Err(_)) if r.attempt < RECORD_ATTEMPTS => {
            lock(&inner.sync_applier().retry).push(Record {
                seq: None,
                attempt: r.attempt + 1,
                ..r
            });
        }
        Ok(Err(e)) => log::warn!("sync: a setting change was not recorded: {}", e.code),
        Err(_) => log::warn!("sync: a setting change was not recorded: E_CORE_POISONED"),
    }
}

/// Counts one recorded synced preference change.
pub(crate) fn noted_record(inner: &Inner) {
    inner.sync_applier().records.fetch_add(1, Ordering::AcqRel);
}

/// What [`record_in`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recorded {
    Yes,
    /// Nothing to record: the key does not sync, this device does not sync, or the entry holds the value already.
    No,
    /// The entry was stamped after the change was made and no later than now (another device's newer change): it
    /// stays.
    Superseded,
}

/// Records `key` at `value`, a change made at `set_ms`, in the core `c`, when it syncs, this device syncs and the entry
/// does not hold that value already (no entry reads as cleared). An entry stamped after `set_ms` but no later than now
/// is another device's later change, merged meanwhile: it wins ([`Recorded::Superseded`]). An entry stamped beyond now
/// is a skewed clock's (at most the 24 h the merge admits), not a later change: the change is recorded and wins (the
/// device clock ticks above that stamp, ruling R13), so a skewed device never reverts this one's changes. Nor does
/// this device's own last record of the key (its wall `own_wall`), stamped by a clock a merge raised ahead: that is an
/// earlier change of this device, not another device's later one. The appearance setters run it in the core call that
/// writes their setting.
pub(crate) fn record_in(
    c: &mut ClientCore,
    key: &str,
    value: Option<&str>,
    set_ms: u64,
    own_wall: Option<u64>,
) -> Result<Recorded, ClientError> {
    if !is_synced(key) || !c.k_backup_held()? || c.sync_setting_value(key)?.as_deref() == value {
        return Ok(Recorded::No);
    }
    let now = now_ms();
    if c.sync_setting_wall(key)?
        .is_some_and(|wall| set_ms < wall && wall <= now && Some(wall) != own_wall)
    {
        return Ok(Recorded::Superseded);
    }
    c.sync_setting_record(key, value, set_ms)?;
    Ok(Recorded::Yes)
}

/// What the engine applied (`account_section_apply`'s answer for section `kind`) reaches this client's worker.
pub(crate) fn on_applied(inner: &Arc<Inner>, kind: u8, changed: Vec<u8>) {
    enqueue(inner, Job::Applied(kind, changed));
}

/// A group changed: the first sight of one drains the settings the core kept for its channel or server. It runs
/// whether or not the engine runs yet (a merge before a restart may have kept some), and costs one read per group.
pub(crate) fn group_seen(inner: &Arc<Inner>, group: [u8; 16]) {
    if lock(&inner.sync_applier().seen).insert(group) {
        queue_drain(inner);
    }
}

/// A group became this device's again (a join, a rejoin): the settings the core kept for it are applied.
pub(crate) fn group_joined(inner: &Arc<Inner>) {
    queue_drain(inner);
}

/// Queues a drain of the core's applicable settings, unless one is queued and not begun.
fn queue_drain(inner: &Arc<Inner>) {
    if !inner
        .sync_applier()
        .drain_queued
        .swap(true, Ordering::AcqRel)
    {
        enqueue(inner, Job::Drain);
    }
}

const SETTINGS: u8 = 4;
const BLOCKS: u8 = 6;
const VERIFIED: u8 = 7;

async fn applied(inner: &Arc<Inner>, kind: u8, changed: &[u8]) {
    match kind {
        SETTINGS => apply(inner, keys_of(changed)).await,
        crate::account::sync::READ => {
            // Read markers moved: every group's badges, the tracked threads and the inbox are read again.
            for row in inner.engine().groups().await {
                inner.reread(row.group_id);
            }
            crate::features::threads::refresh_tracked(inner).await;
            let _ = crate::features::mentions::reload(inner).await;
        }
        BLOCKS => {
            if let Ok(Err(_)) = crate::features::blocks::reload(inner).await {
                log::warn!("sync: the block list was not read again");
            }
        }
        VERIFIED => crate::features::trust::after_merge(inner).await,
        _ => {}
    }
}

async fn drain(inner: &Arc<Inner>) {
    match try_core(inner.engine().core(), |c| c.account_sync_take_applied()).await {
        Ok(Ok(changed)) => apply(inner, keys_of(&changed)).await,
        Ok(Err(e)) => log::warn!("sync: the queued settings were not read: {}", e.code),
        Err(_) => log::warn!("sync: the queued settings were not read: E_CORE_POISONED"),
    }
}

/// Applies synced settings `keys` off the async workers (the core lock is blocking).
async fn apply(inner: &Arc<Inner>, keys: Vec<String>) {
    if keys.is_empty() {
        return;
    }
    let inner = inner.clone();
    let _ = tokio::task::spawn_blocking(move || {
        let mut favourites = false;
        for key in keys {
            match apply_key(&inner, &key) {
                Ok(favourite) => favourites |= favourite,
                Err(code) => log::warn!("sync: a synced setting was not applied: {code}"),
            }
        }
        // The stars are published once for the batch, after its last key and outside the pending lock: each publish
        // may read a community's catalog again.
        if favourites {
            crate::features::soundboard::favourites_changed(&inner);
        }
    })
    .await;
}

/// Applies the synced setting `key` with the value its entry holds now, through the setters' own write path, recording
/// nothing. A key with a local change still waiting for its record is left as it is: that record carries the newer
/// stamp. The check and the preference write run under the pending lock, so no setter's change lands between them.
/// Answers whether it wrote a soundboard favourite: the caller publishes the stars ([`apply`]).
fn apply_key(inner: &Arc<Inner>, key: &str) -> Result<bool, String> {
    let mut core = inner
        .engine()
        .core()
        .lock()
        .map_err(|_| "E_CORE_POISONED".to_owned())?;
    // A key whose entry is gone (pruned since it was queued) is not a cleared setting: its local effect stays.
    if core
        .sync_setting_wall(key)
        .map_err(|e| e.code.to_owned())?
        .is_none()
    {
        return Ok(false);
    }
    let value = core
        .sync_setting_value(key)
        .map_err(|e| e.code.to_owned())?;
    let Some(change) = change_of(key, value.as_deref()) else {
        return Ok(false);
    };
    let pending = lock(&inner.sync_applier().pending);
    if pending.keys.contains_key(key) {
        return Ok(false);
    }
    let favourite = matches!(change, Change::Favourite { .. });
    let appearance = |c: &mut ClientCore, k: &'static str, v: Option<&'static str>| {
        match v {
            Some(v) => c.setting_put(k, v),
            None => c.setting_delete(k),
        }
        .and_then(|()| c.settings())
        .map_err(|e| e.code.to_owned())
    };
    let raw = match change {
        // The appearance setters record in their own core call, which this one excludes; no lock is held over it.
        Change::Density(v) => {
            drop(pending);
            Some(appearance(
                &mut core,
                KEY_DENSITY,
                v.map(DensitySetting::id),
            )?)
        }
        Change::Motion(v) => {
            drop(pending);
            Some(appearance(
                &mut core,
                KEY_REDUCE_MOTION,
                v.map(MotionSetting::id),
            )?)
        }
        Change::Notify { key, value } => {
            drop(core);
            let _pending = pending;
            notify::write_pref(inner, &key, value.as_deref()).map_err(|_| "E_PREFS".to_owned())?;
            None
        }
        Change::Favourite { key, on } => {
            drop(core);
            let _pending = pending;
            let written = if on {
                inner.prefs().set(&key, &"1".to_owned())
            } else {
                inner.prefs().remove(&key)
            };
            written.map_err(|_| "E_PREFS".to_owned())?;
            None
        }
        Change::AvatarRecord(value) => {
            drop(core);
            drop(pending);
            crate::features::avatars::runtime::on_record_synced(inner, value);
            None
        }
        Change::EmojiTone(tone) => {
            drop(core);
            let _pending = pending;
            crate::features::emoji::runtime::write_tone(inner, tone)
                .map_err(|_| "E_PREFS".to_owned())?;
            None
        }
        Change::EmojiRecent(list) => {
            drop(core);
            let _pending = pending;
            crate::features::emoji::runtime::write_recent(inner, &list)
                .map_err(|_| "E_PREFS".to_owned())?;
            None
        }
        Change::PttChord(chord) => {
            drop(core);
            let _pending = pending;
            crate::features::voice_prefs::write(inner, &Setting::PttChord(chord))
                .map_err(|_| "E_PREFS".to_owned())?;
            None
        }
        Change::DeviceKey(action, chord) => {
            drop(core);
            // Published under the pending lock: a key set here marks its key after this, so its publish comes later.
            inner.publish(move |s| {
                let keys = &mut s.voice_prefs.synced_keys;
                keys.revision += 1;
                let revision = keys.revision;
                let slot = match action {
                    VoiceAction::Mute => &mut keys.mute,
                    VoiceAction::Deafen => &mut keys.deafen,
                    VoiceAction::PushToTalk => return,
                };
                slot.value = Some(chord);
                slot.synced_at = revision;
            });
            drop(pending);
            None
        }
    };
    if let Some(raw) = raw {
        let (density, motion) = crate::features::profile::appearance_of(&raw);
        inner.publish(move |s| {
            s.profile.density = density;
            s.profile.reduce_motion = motion;
        });
    }
    Ok(favourite)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CH: &str = "notify.mute.channel.00112233445566778899aabbccddeeff";
    const ID: &str = "00112233445566778899aabbccddeeff";

    fn notify(key: &str, value: Option<&str>) -> Option<Change> {
        Some(Change::Notify {
            key: key.into(),
            value: value.map(Into::into),
        })
    }

    #[test]
    fn each_synced_setting_applies_as_its_key_admits() {
        let community_mode = format!("notify.community.{ID}");
        let channel_mode = format!("notify.channel.{ID}");
        let everyone = format!("notify.everyone.community.{ID}");
        let community_mute = format!("notify.mute.community.{ID}");
        let cases: Vec<(&str, Option<&str>, Option<Change>)> = vec![
            (
                "density",
                Some("compact"),
                Some(Change::Density(Some(DensitySetting::Compact))),
            ),
            ("reduceMotion", None, Some(Change::Motion(None))),
            (
                "notify.default",
                Some("nothing"),
                notify("notify.default", Some("nothing")),
            ),
            (
                "notify.sound.ring",
                Some("off"),
                notify("notify.sound.ring", Some("off")),
            ),
            (CH, Some("1"), notify(CH, Some("1"))),
            (&community_mute, None, notify(&community_mute, None)),
            (
                &channel_mode,
                Some("mentions"),
                notify(&channel_mode, Some("mentions")),
            ),
            (&community_mode, None, notify(&community_mode, None)),
            (&everyone, Some("1"), notify(&everyone, Some("1"))),
            (
                "voice.pttChord",
                Some("ctrl-space"),
                Some(Change::PttChord(Some("ctrl-space".into()))),
            ),
            (
                "keys.mute",
                Some("ctrl-alt-f9"),
                Some(Change::DeviceKey(
                    VoiceAction::Mute,
                    Some("ctrl-alt-f9".into()),
                )),
            ),
            (
                "keys.deafen",
                None,
                Some(Change::DeviceKey(VoiceAction::Deafen, None)),
            ),
            (
                "avatar.record",
                Some("AAEC"),
                Some(Change::AvatarRecord(Some("AAEC".into()))),
            ),
            ("avatar.record", None, Some(Change::AvatarRecord(None))),
            ("avatar.record", Some(""), None),
        ];
        for (key, value, want) in cases {
            assert_eq!(change_of(key, value), want, "{key}");
        }
    }

    /// A value its key does not admit, a malformed id, a per-device key and an unknown key never apply.
    #[test]
    fn values_a_key_does_not_admit_are_skipped() {
        let channel_mode = format!("notify.channel.{ID}");
        let everyone = format!("notify.everyone.community.{ID}");
        for (key, value) in [
            ("density", "huge"),
            ("reduceMotion", ""),
            ("notify.default", "loud"),
            ("notify.sounds", "1"),
            (CH, "0"),
            ("notify.mute.channel.XYZ", "1"),
            ("notify.mute.channel.00112233445566778899AABBCCDDEEFF", "1"),
            (channel_mode.as_str(), "some"),
            ("notify.channel.0011", "all"),
            (everyone.as_str(), "0"),
            ("notify.desktop", "off"),
            ("voice.input", "mic"),
            ("keys.mute", "m"),
            ("keys.globalMute", "ctrl-f1"),
            ("voice.pttChord", "a"),
            ("layout.sidebarWidth", "1"),
        ] {
            assert_eq!(change_of(key, Some(value)), None, "{key}");
        }
    }

    #[test]
    fn a_merge_answer_names_its_keys_in_order() {
        let rows = Value::Array(vec![
            Value::Array(vec![
                Value::Text("density".into()),
                Value::Text("compact".into()),
            ]),
            Value::Array(vec![Value::Text("reduceMotion".into()), Value::Null]),
            Value::Array(vec![Value::Text("odd".into())]),
            Value::Uint(4),
            Value::Array(vec![Value::Uint(1), Value::Text("compact".into())]),
        ])
        .encode();
        assert_eq!(keys_of(&rows), vec!["density", "reduceMotion"]);
        assert_eq!(keys_of(b"\xff"), Vec::<String>::new());
    }

    /// Turning sync on seeds only the synced settings this device holds, and only values that would apply.
    #[test]
    fn turning_on_seeds_only_synced_settings() {
        let s = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect()
        };
        let store = s(&[
            ("density", "compact"),
            ("reduceMotion", "on"),
            ("other", "x"),
        ]);
        let prefs = s(&[
            ("notify.default", "everything"),
            ("notify.desktop", "off"),
            ("voice.input", "mic"),
            ("voice.pttChord", "ctrl-space"),
            (CH, "1"),
            ("notify.sound.voice", "maybe"),
            ("drafts.x", "hello"),
            ("density", "regular"),
            ("keys.mute", "ctrl-alt-f9"),
            ("keys.globalMute", "ctrl-f1"),
        ]);
        assert_eq!(
            seeds(&store, &prefs),
            s(&[
                ("density", "compact"),
                ("reduceMotion", "on"),
                ("notify.default", "everything"),
                ("voice.pttChord", "ctrl-space"),
                (CH, "1"),
                ("keys.mute", "ctrl-alt-f9"),
            ])
        );
    }

    /// The device's prefs are found beside the instances (`<root>/desktop.json`), and nowhere else.
    #[test]
    fn the_device_prefs_are_the_roots() {
        let root = std::path::Path::new("/data/Dilla");
        let instance = Prefs::instance(&root.join("instances").join("3"));
        assert_eq!(
            device_prefs(&instance).map(|p| p.path().to_path_buf()),
            Some(root.join("desktop.json"))
        );
        assert!(device_prefs(&Prefs::instance(std::path::Path::new("/tmp/x/3"))).is_none());
    }

    #[test]
    fn a_sync_error_carries_only_its_code() {
        assert_eq!(SyncError::WrongKey.to_string(), "E_RECOVERY_KEY");
        assert_eq!(SyncError::KeyLength.to_string(), "E_KEY_LENGTH");
        assert_eq!(SyncError::Network.to_string(), "E_NETWORK");
        assert_eq!(
            SyncError::Core("E_CORE_STATE".into()).to_string(),
            "E_CORE_STATE"
        );
    }

    #[test]
    fn the_synced_keys_are_the_cores() {
        for key in [
            "density",
            "notify.sound.voice",
            "voice.pttChord",
            "keys.mute",
            CH,
            "notify.channel.x",
        ] {
            assert!(is_synced(key), "{key}");
        }
        for key in [
            "notify.desktop",
            "voice.input",
            "notify.mute.channel.",
            "layout.x",
            "keys.globalMute",
        ] {
            assert!(!is_synced(key), "{key}");
        }
    }

    /// A batch of soundboard favourites another device set: each key is written to the prefs and every star shows
    /// (`a_batch_of_synced_favourites_is_published_once` counts the publishes).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_batch_of_synced_favourites_shows_every_star() {
        use crate::features::soundboard::{AssetId, favourite_key};
        use crate::state::soundboard::{Catalog, SoundEntry};
        use crate::state::{AppState, CommunityId, UserId};
        let community = CommunityId([1; 16]);
        let assets = [AssetId([1; 16]), AssetId([2; 16])];
        let mut state = AppState::default();
        state.soundboard.catalogs.insert(
            community,
            Catalog {
                entries: assets
                    .iter()
                    .map(|a| SoundEntry {
                        asset: *a,
                        name: String::new(),
                        icon: String::new(),
                        duration_ms: 100,
                        uploader: UserId([2; 16]),
                        suffix: 0,
                        edit_rev: 0,
                        editor: None,
                        cached: true,
                        bad: false,
                        favourite: false,
                    })
                    .collect(),
                complete: true,
                live_refs: 2,
                editable: true,
                removed: Default::default(),
            },
        );
        let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
        let (inner, mut published, _dir) =
            crate::client::tests::offline_inner(store, state.clone());
        let keys: Vec<String> = assets
            .iter()
            .map(|a| favourite_key(community, *a))
            .collect();
        {
            let mut core = lock(inner.engine().core());
            for key in &keys {
                core.sync_setting_record(key, Some("1"), now_ms())
                    .expect("the account's record holds the favourite");
            }
        }
        apply(&inner, keys.clone()).await;
        for key in &keys {
            assert_eq!(inner.prefs().get::<String>(key).as_deref(), Some("1"));
        }
        published.apply(&mut state);
        assert!(
            state.soundboard.catalogs[&community]
                .entries
                .iter()
                .all(|e| e.favourite),
            "every synced star shows once the batch is applied"
        );
    }
}
