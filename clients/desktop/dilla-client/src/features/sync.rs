//! Area **sync** (Part C wave 2, Task 8): the account record's settings applied on this device, and turning sync on.
//!
//! - **Recording.** A setter of a synced preference (protocol/06 § Account record: appearance, the notification default
//!   and sounds, mutes, the voice keys) writes its preference, then records it ([`record_pref`]): one ordered worker
//!   per client reads the value the preference holds then and hands it to the core's `sync_setting_record`, on a device
//!   that syncs (holds K_backup) only. A device that does not sync records nothing; turning sync on seeds what it holds
//!   instead ([`Sync::turn_on`]).
//! - **Applying.** What the engine ([`crate::account::sync::SyncEngine`]) merged reaches the same worker
//!   ([`on_applied`]): changed settings are checked ([`plan`]) and written through the setters' own write path, never
//!   recorded again (no echo); a blocks merge publishes the block list again, a read-marker merge the badges, a
//!   verification merge the trust slice. Mutes the core kept for a channel this device did not know yet are drained
//!   (`account_sync_take_applied`) when a group appears.
//!
//! Nothing here logs a setting's value, a key, a user or a group: a failure is a stable code.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

use crate::client::{Client, Inner};
use crate::features::devices::RECOVERY_KEY_LENGTH;
use crate::features::notify::{self, DefaultChoice};
use crate::features::voice_prefs::{Setting, values as voice};
use crate::gateway::frames::Value;
use crate::state::account::SyncStatus;
use crate::state::profile::{DensitySetting, KEY_DENSITY, KEY_REDUCE_MOTION, MotionSetting};
use crate::sync::api::try_core;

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

    /// An upload pass now, as the next tick would run it (nothing while sync is off).
    pub fn sync_now(&self) {
        self.inner.upkeep().sync_tick_now();
    }

    /// Feature `testing`: answers once every recording and applying asked for before it is done.
    #[cfg(feature = "testing")]
    pub fn settled(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        enqueue(&self.inner, Job::Settled(tx));
        rx
    }

    /// Feature `testing`: how many synced preference changes this client recorded.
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
    try_core(inner.engine().core(), move |c| {
        c.k_backup_enable(&key, &state).map_err(|e| {
            if e.code == "E_RECOVERY_KEY" {
                SyncError::WrongKey
            } else {
                SyncError::Core(e.code.to_owned())
            }
        })?;
        drop(key);
        // Seeded under every value of the account: turning sync on never overwrites the account's settings.
        let held = c
            .settings()
            .map_err(|e| SyncError::Core(e.code.to_owned()))?;
        for (k, v) in seeds(&text_rows(&held), &prefs.text_values()) {
            match c.sync_setting_seed(&k, &v) {
                Ok(()) => {}
                // A value past the cap stays on this device.
                Err(e) if e.code == "E_CORE_INPUT" => {}
                Err(e) => return Err(SyncError::Core(e.code.to_owned())),
            }
        }
        Ok(())
    })
    .await
    .map_err(|_| SyncError::Core("E_CORE_POISONED".into()))??;
    inner
        .upkeep()
        .sync_turned_on(Arc::new(crate::client::AccountSyncSink::new(inner)));
    // Mutes kept for channels this device knows now.
    queue_drain(inner);
    Ok(())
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

/// Whether the account record carries preference `key` (the core's list; every other key stays on this device).
pub(crate) fn is_synced(key: &str) -> bool {
    dilla_core::client::SYNCED_SETTINGS.contains(&key)
        || dilla_core::client::SYNCED_SETTING_PREFIXES
            .iter()
            .any(|p| key.len() > p.len() && key.starts_with(p))
}

/// What turning sync on seeds: the synced settings this device holds, from the store's `app_settings` (appearance)
/// and the instance's prefs (the rest), each only if it would apply here (a value [`plan`] refuses is not sent).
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
}

/// A synced setting `key` at `value` as this device applies it; `None` when it does not apply here: a key this build
/// does not know, a value its key does not admit, or a key kept on the device (`keys.mute` and `keys.deafen` are the
/// app's, not the instance's: the desktop binds them).
pub(crate) fn change_of(key: &str, value: Option<&str>) -> Option<Change> {
    let checked = |ok: bool| ok.then(|| value.map(str::to_owned));
    match key {
        KEY_DENSITY => Some(Change::Density(match value {
            None => None,
            Some(v) => Some(DensitySetting::from_id(v)?),
        })),
        KEY_REDUCE_MOTION => Some(Change::Motion(match value {
            None => None,
            Some(v) => Some(MotionSetting::from_id(v)?),
        })),
        notify::KEY_DEFAULT => checked(value.is_none_or(|v| DefaultChoice::parse(v).is_some()))
            .map(|value| Change::Notify {
                key: key.to_owned(),
                value,
            }),
        notify::KEY_SOUNDS | notify::KEY_SOUND_VOICE | notify::KEY_SOUND_RING => {
            checked(value.is_none_or(|v| v == "on" || v == "off")).map(|value| Change::Notify {
                key: key.to_owned(),
                value,
            })
        }
        voice::PTT_CHORD => Some(Change::PttChord(match value {
            None => None,
            Some(v) => Some(crate::features::voice_prefs::ptt::stored_chord(Some(v))?),
        })),
        _ if is_mute_key(key) => {
            checked(value.is_none_or(|v| v == "1")).map(|value| Change::Notify {
                key: key.to_owned(),
                value,
            })
        }
        _ => None,
    }
}

/// `notify.mute.channel.<id>` or `notify.mute.community.<id>`, the id as [`crate::state::hex`] writes it.
fn is_mute_key(key: &str) -> bool {
    ["notify.mute.channel.", "notify.mute.community."]
        .iter()
        .any(|p| {
            key.strip_prefix(p).is_some_and(|id| {
                id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            })
        })
}

/// The changes a merge (or the core's queue of settings that became applicable) answered, `[[key, value|null]…]`,
/// as this device applies them, in order. Rows it cannot read or apply are skipped.
pub(crate) fn plan(changed: &[u8]) -> Vec<Change> {
    let Ok(Value::Array(rows)) = Value::decode(changed) else {
        return Vec::new();
    };
    rows.iter()
        .filter_map(|r| match r.as_array()? {
            [Value::Text(k), Value::Null] => change_of(k, None),
            [Value::Text(k), Value::Text(v)] => change_of(k, Some(v)),
            _ => None,
        })
        .collect()
}

/// The ordered work of one client: recordings and applies run one at a time, in the order asked.
enum Job {
    /// Record preference `key` as the instance's prefs hold it now.
    Record(String),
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
    /// Groups whose first sight asked for a drain.
    seen: Mutex<HashSet<[u8; 16]>>,
    /// A drain is queued and not begun: a burst of new groups (a session's first readies) asks for one drain.
    drain_queued: AtomicBool,
    /// Synced preference changes recorded.
    records: AtomicU64,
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
            Job::Record(key) => record_now(&inner, key).await,
            Job::Applied(kind, changed) => applied(&inner, kind, &changed).await,
            Job::Drain => {
                // Cleared before the read: a group that appears during it queues another drain.
                inner
                    .sync_applier()
                    .drain_queued
                    .store(false, Ordering::Release);
                drain(&inner).await;
            }
            #[cfg(feature = "testing")]
            Job::Settled(tx) => {
                let _ = tx.send(());
            }
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A setter changed preference `key` in the instance's prefs: it is recorded for the account, when it syncs and this
/// device syncs. The value is read when the record runs, so the newest of quick changes is the one recorded.
pub(crate) fn record_pref(inner: &Arc<Inner>, key: &str) {
    if is_synced(key) {
        enqueue(inner, Job::Record(key.to_owned()));
    }
}

async fn record_now(inner: &Arc<Inner>, key: String) {
    let prefs = inner.prefs().clone();
    let recorded = try_core(inner.engine().core(), move |c| {
        if !c.k_backup_held()? {
            return Ok(false);
        }
        let value = prefs.get::<String>(&key);
        c.sync_setting_record(&key, value.as_deref(), now_ms())
            .map(|()| true)
    })
    .await;
    match recorded {
        Ok(Ok(true)) => noted_record(inner),
        Ok(Ok(false)) => {}
        Ok(Err(e)) => log::warn!("sync: a setting change was not recorded: {}", e.code),
        Err(_) => log::warn!("sync: a setting change was not recorded: E_CORE_POISONED"),
    }
}

/// Counts one recorded synced preference change (the appearance setters record in their own core call).
pub(crate) fn noted_record(inner: &Inner) {
    inner.sync_applier().records.fetch_add(1, Ordering::AcqRel);
}

/// Records `key` at `value` in the core `c` when this device syncs, at the time now: the appearance setters' half of
/// [`record_pref`], run in the same core call as their write. Whether it was recorded.
pub(crate) fn record_in(
    c: &mut dilla_core::client::ClientCore,
    key: &str,
    value: &str,
) -> Result<bool, dilla_core::client::ClientError> {
    if !is_synced(key) || !c.k_backup_held()? {
        return Ok(false);
    }
    c.sync_setting_record(key, Some(value), now_ms())?;
    Ok(true)
}

/// What the engine applied (`account_section_apply`'s answer for section `kind`) reaches this client's worker.
pub(crate) fn on_applied(inner: &Arc<Inner>, kind: u8, changed: Vec<u8>) {
    enqueue(inner, Job::Applied(kind, changed));
}

/// A group changed: the first sight of one, on a device that syncs, drains the settings the core kept for it.
pub(crate) fn group_seen(inner: &Arc<Inner>, group: [u8; 16]) {
    if inner.upkeep().sync_status() == SyncStatus::Off {
        return;
    }
    if lock(&inner.sync_applier().seen).insert(group) {
        queue_drain(inner);
    }
}

/// A group became this device's again (a join, a rejoin): the settings the core kept for it are applied.
pub(crate) fn group_joined(inner: &Arc<Inner>) {
    if inner.upkeep().sync_status() != SyncStatus::Off {
        queue_drain(inner);
    }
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
        SETTINGS => apply(inner, plan(changed)).await,
        crate::account::sync::READ => {
            // Read markers moved: every group's badges, the tracked threads and the inbox are read again.
            for row in inner.engine().groups().await {
                inner.reread(row.group_id);
            }
            crate::features::threads::refresh_tracked(inner).await;
            let _ = crate::features::mentions::reload(inner).await;
        }
        BLOCKS => {
            if let Ok(Err(e)) = crate::features::blocks::reload(inner).await {
                log::warn!("sync: the block list was not read again: {e}");
            }
        }
        VERIFIED => crate::features::trust::after_merge(inner).await,
        _ => {}
    }
}

async fn drain(inner: &Arc<Inner>) {
    match try_core(inner.engine().core(), |c| c.account_sync_take_applied()).await {
        Ok(Ok(changed)) => apply(inner, plan(&changed)).await,
        Ok(Err(e)) => log::warn!("sync: the queued settings were not read: {}", e.code),
        Err(_) => log::warn!("sync: the queued settings were not read: E_CORE_POISONED"),
    }
}

/// Applies synced changes through the setters' own write paths, recording none of them.
async fn apply(inner: &Arc<Inner>, changes: Vec<Change>) {
    for change in changes {
        let outcome = match change {
            Change::Density(v) => crate::features::profile::apply_synced(
                inner,
                KEY_DENSITY,
                v.map(DensitySetting::id),
            )
            .await
            .map_err(|e| e.to_string()),
            Change::Motion(v) => crate::features::profile::apply_synced(
                inner,
                KEY_REDUCE_MOTION,
                v.map(MotionSetting::id),
            )
            .await
            .map_err(|e| e.to_string()),
            Change::Notify { key, value } => {
                notify::write_pref(inner, &key, value.as_deref()).map_err(|_| "E_PREFS".into())
            }
            Change::PttChord(chord) => {
                crate::features::voice_prefs::write(inner, &Setting::PttChord(chord))
                    .map(drop)
                    .map_err(|_| "E_PREFS".into())
            }
        };
        if let Err(code) = outcome {
            log::warn!("sync: a synced setting was not applied: {code}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: &[(&str, Option<&str>)]) -> Vec<u8> {
        Value::Array(
            rows.iter()
                .map(|(k, v)| {
                    Value::Array(vec![
                        Value::Text((*k).into()),
                        v.map_or(Value::Null, |v| Value::Text(v.into())),
                    ])
                })
                .collect(),
        )
        .encode()
    }

    const CH: &str = "notify.mute.channel.00112233445566778899aabbccddeeff";

    #[test]
    fn a_merge_answer_plans_the_changes_it_can_apply() {
        let got = plan(&rows(&[
            ("density", Some("compact")),
            ("reduceMotion", None),
            ("notify.default", Some("nothing")),
            ("notify.sound.ring", Some("off")),
            (CH, Some("1")),
            (
                "notify.mute.community.00112233445566778899aabbccddeeff",
                None,
            ),
            ("voice.pttChord", Some("ctrl-space")),
        ]));
        assert_eq!(
            got,
            vec![
                Change::Density(Some(DensitySetting::Compact)),
                Change::Motion(None),
                Change::Notify {
                    key: "notify.default".into(),
                    value: Some("nothing".into())
                },
                Change::Notify {
                    key: "notify.sound.ring".into(),
                    value: Some("off".into())
                },
                Change::Notify {
                    key: CH.into(),
                    value: Some("1".into())
                },
                Change::Notify {
                    key: "notify.mute.community.00112233445566778899aabbccddeeff".into(),
                    value: None
                },
                Change::PttChord(Some("ctrl-space".into())),
            ]
        );
    }

    /// A value its key does not admit, a malformed mute id, a per-device key, the app's own voice keys and an
    /// unreadable row never apply.
    #[test]
    fn values_a_key_does_not_admit_are_skipped() {
        let got = plan(&rows(&[
            ("density", Some("huge")),
            ("reduceMotion", Some("")),
            ("notify.default", Some("loud")),
            ("notify.sounds", Some("1")),
            (CH, Some("0")),
            ("notify.mute.channel.XYZ", Some("1")),
            (
                "notify.mute.channel.00112233445566778899AABBCCDDEEFF",
                Some("1"),
            ),
            ("notify.desktop", Some("off")),
            ("voice.input", Some("mic")),
            ("keys.mute", Some("ctrl-shift-m")),
            ("voice.pttChord", Some("a")),
            ("layout.sidebarWidth", Some("1")),
        ]));
        assert_eq!(got, vec![]);
        let odd = Value::Array(vec![
            Value::Array(vec![Value::Text("density".into())]),
            Value::Uint(4),
            Value::Array(vec![Value::Uint(1), Value::Text("compact".into())]),
        ])
        .encode();
        assert_eq!(plan(&odd), vec![]);
        assert_eq!(plan(b"\xff"), vec![]);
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
        ]);
        assert_eq!(
            seeds(&store, &prefs),
            s(&[
                ("density", "compact"),
                ("reduceMotion", "on"),
                ("notify.default", "everything"),
                ("voice.pttChord", "ctrl-space"),
                (CH, "1"),
            ])
        );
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
        ] {
            assert!(is_synced(key), "{key}");
        }
        for key in [
            "notify.desktop",
            "voice.input",
            "notify.mute.channel.",
            "layout.x",
        ] {
            assert!(!is_synced(key), "{key}");
        }
    }
}
