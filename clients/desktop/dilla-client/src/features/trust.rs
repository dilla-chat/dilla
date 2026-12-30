//! Area **dms** (Task 13): the E_UMK_CHANGED, E_CREDENTIAL and E_DEVICE_* blocks, compare by safety number and QR, verify, remove the changed device.
//!
//! Ports: packages/client-core/src/state/trust.ts and the trust half of controller.ts (`publishTrust`,
//! `publishSendBlocks`, `noteChangedLeaves`, `sharedUser`, `verifyContact`, `safetyNumber`).
//!
//! Every verdict comes from the core: [`AppState::trust`] is read again from `trust_state`, `send_block_code` and
//! `send_block_own` whenever anything may have moved them (a group changed, a member list or the DM list landed, a ready,
//! a trust refresh pass, a verification), and never kept from an earlier read when the core cannot answer (R3: every
//! contact then reads as history pending, not verified). The only things kept here are what the core stores nothing for
//! and the web keeps in its worker too: which groups held a contact's changed leaf (so a validated Remove of it can be
//! named, `removedIn`).
//!
//! "Remove the changed device" is the validated Remove of protocol/01: the changed device leaves (or is removed by a
//! member with the right), and this device commits the Remove as any member does (the sync engine's proposal and commit
//! path). The core then clears only that group's send block; the contact stays changed and unverified elsewhere, and the
//! conversation says so (`privacy.removed`).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use tokio::sync::{oneshot, watch};

use crate::client::{Client, ClientError, Inner};
use crate::state::channels::channel_group_state;
use crate::state::messages::{build_timeline, decode_outbox, decode_timeline};
use crate::state::trust::{OwnTrust, SendBlock, TrustBlock, TrustState, TrustSummary};
use crate::state::{AppState, Channel, ChannelGroupState, ChannelId, TIMELINE_PAGE, UserId, hex};
use crate::sync::GroupRow;
use crate::sync::api::try_core;
use crate::sync::trust::{
    Annotations, MAX_REPLY_ROWS, annotations_of, decode_pending_leaves, decode_trust_state,
};

/// The dms area's handle for trust: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Trust {
    inner: Arc<Inner>,
    state: watch::Receiver<Arc<AppState>>,
}

impl Client {
    /// The [`Trust`] handle.
    pub fn trust(&self) -> Trust {
        Trust {
            inner: self.inner().clone(),
            state: self.state(),
        }
    }
}

/// What the dms area keeps per client between reads (controller.ts `changedLeafGroups`, `removedGroups`, the DM rows
/// and the watcher), shared by [`Trust`] and [`super::dms::Dms`].
#[derive(Default)]
pub(crate) struct AreaMemory {
    /// user → the groups that held a changed leaf of theirs on the last read.
    changed_leaf_groups: HashMap<[u8; 16], HashSet<[u8; 16]>>,
    /// user → the groups whose validated Remove took their changed leaf, while the key stays changed.
    removed_groups: HashMap<[u8; 16], HashSet<[u8; 16]>>,
    /// The DMs the instance lists: channel → (kind, members, text group once known).
    pub(crate) dms: Vec<super::dms::KnownDm>,
    /// DMs whose group an open is in flight for (one at a time per DM).
    pub(crate) opening: HashSet<[u8; 16]>,
    /// How far the DM list's poll has backed off (`dms::poll_interval`); 0 after a ready or while the DM view shows.
    pub(crate) poll_step: u32,
    /// When each DM whose text group is unknown was last looked up (`dms::should_look_up`).
    pub(crate) looked_up: HashMap<[u8; 16], std::time::Instant>,
}

type Registry = Mutex<Vec<(Weak<Inner>, Arc<tokio::sync::Mutex<AreaMemory>>)>>;

/// The area's memory of `inner`'s client (made on first use; a dropped client's entry is swept).
pub(crate) fn memory(inner: &Arc<Inner>) -> Arc<tokio::sync::Mutex<AreaMemory>> {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    let mut all = REGISTRY
        .get_or_init(Registry::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    all.retain(|(w, _)| w.strong_count() > 0);
    if let Some((_, m)) = all
        .iter()
        .find(|(w, _)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(inner)))
    {
        return m.clone();
    }
    let m = Arc::new(tokio::sync::Mutex::new(AreaMemory::default()));
    all.push((Arc::downgrade(inner), m.clone()));
    m
}

fn sync_err(e: impl std::fmt::Display) -> ClientError {
    ClientError::Sync(e.to_string())
}

fn core_code(e: &dilla_core::client::ClientError) -> ClientError {
    ClientError::Sync(e.code.to_owned())
}

/// 64 lower-case hex digits as the 32 bytes they spell.
fn key_of(hex64: &str) -> Option<[u8; 32]> {
    if !crate::state::trust::is_key_hex(hex64) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex64[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Trust {
    /// Starts the area's watcher once per client: the DM list and the trust slice are read again on every ready and
    /// whenever something they derive from changes. Idempotent; the UI calls it when it first draws the client.
    pub fn start(&self) {
        start(&self.inner, &self.state);
    }

    /// Reads the trust slice from the core now.
    pub fn refresh(&self) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move { publish_trust(&inner).await })
    }

    /// controller.ts `safetyNumber`: the twelve groups of five digits for exactly `umk` (the comparison key the dialog
    /// shows, 64 lower-case hex digits), for a contact a current group is shared with. The core refuses any other key
    /// (`E_DEVICE_LIST_STALE`); no shared group is `E_CORE_NOT_FOUND`.
    pub fn safety_number(
        &self,
        user: UserId,
        umk: String,
    ) -> oneshot::Receiver<Result<Vec<String>, ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let key = key_of(&umk).ok_or_else(|| ClientError::Sync("E_BAD_INPUT".into()))?;
            if !shared_user(&inner, user).await {
                return Err(ClientError::Sync("E_CORE_NOT_FOUND".into()));
            }
            let core = inner.engine().core().clone();
            let digits = try_core(&core, move |c| c.safety_number_for(&user.0, &key))
                .await
                .map_err(sync_err)?
                .map_err(|e| core_code(&e))?;
            let groups = crate::state::trust::safety_groups(&digits);
            if groups.len() != 12 {
                return Err(ClientError::Sync("E_CORE_INPUT".into()));
            }
            Ok(groups)
        })
    }

    /// controller.ts `verifyContact`: approves exactly `umk` for `user` in the core (which refuses any key but its
    /// comparison key, and a key whose signed list no longer names a current leaf). The approval re-judges the user's
    /// leaves and releases what they held; the trust slice and the open timelines are read again, and the user's leaves
    /// are fetched again on the next refresh.
    pub fn verify(&self, user: UserId, umk: String) -> oneshot::Receiver<Result<(), ClientError>> {
        let inner = self.inner.clone();
        self.inner.spawn(async move {
            let key = key_of(&umk).ok_or_else(|| ClientError::Sync("E_BAD_INPUT".into()))?;
            if !shared_user(&inner, user).await {
                return Err(ClientError::Sync("E_CORE_NOT_FOUND".into()));
            }
            let core = inner.engine().core().clone();
            try_core(&core, move |c| {
                c.trust_verify(&user.0, &key, crate::client::now_s())
            })
            .await
            .map_err(sync_err)?
            .map_err(|e| core_code(&e))?;
            crate::sync::trust::forget_user(inner.engine(), &user.0).await;
            publish_trust(&inner).await?;
            republish_timelines(&inner).await;
            let engine = inner.engine().clone();
            let again = inner.clone();
            inner.spawn(async move {
                engine.refresh_trust().await;
                publish_trust(&again).await
            });
            Ok(())
        })
    }
}

/// The clients whose watcher runs ([`start`]).
static STARTED: Mutex<Vec<Weak<Inner>>> = Mutex::new(Vec::new());

/// Feature `testing`: whether `inner`'s watcher (the DM list and the trust slice) runs.
#[cfg(feature = "testing")]
pub(crate) fn started(inner: &Arc<Inner>) -> bool {
    STARTED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(inner)))
}

/// Starts the watcher of `inner`'s client once (the UI calls this on every frame that draws the area).
pub(crate) fn start(inner: &Arc<Inner>, state: &watch::Receiver<Arc<AppState>>) {
    {
        let mut started = STARTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        started.retain(|w| w.strong_count() > 0);
        if started
            .iter()
            .any(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(inner)))
        {
            return;
        }
        started.push(Arc::downgrade(inner));
    }
    let (inner, state) = (inner.clone(), state.clone());
    inner.clone().spawn(async move {
        watch_loop(inner, state).await;
        Ok(())
    });
}

/// The parts of the snapshot the trust slice and the DM list derive from (not the dms and trust slices themselves, so the
/// area's own publishes do not wake it).
fn fingerprint(s: &AppState) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.account.user_id.hash(&mut h);
    s.connection.readies.hash(&mut h);
    (s.connection.status as u8).hash(&mut h);
    for c in &s.channels {
        (c.id, c.text_group_id, c.group as u8).hash(&mut h);
    }
    let mut communities: Vec<_> = s.members.iter().collect();
    communities.sort_by_key(|(c, _)| **c);
    for (c, members) in communities {
        c.hash(&mut h);
        for m in members {
            (m.user_id, &m.username, &m.display).hash(&mut h);
        }
    }
    let mut timelines: Vec<_> = s.timelines.iter().collect();
    timelines.sort_by_key(|(c, _)| **c);
    for (c, t) in timelines {
        c.hash(&mut h);
        t.items.len().hash(&mut h);
        for item in &t.items {
            (&item.key, item.state as u8).hash(&mut h);
        }
    }
    h.finish()
}

async fn watch_loop(inner: Arc<Inner>, mut state: watch::Receiver<Arc<AppState>>) {
    let mut revisions = crate::sync::trust::revisions_of(inner.engine());
    let mut last_print = None;
    let mut last_readies = 0u64;
    let area = memory(&inner);
    // The DM list's poll (`dms::poll_interval`): from the last read, backing off until a ready or the DM view resets it.
    let mut last_poll = tokio::time::Instant::now();
    loop {
        let mut polled = false;
        let mut trust_moved = false;
        let step = area.lock().await.poll_step;
        let due = last_poll + super::dms::poll_interval(step);
        tokio::select! {
            changed = state.changed() => if changed.is_err() { return },
            _ = revisions.changed() => {
                last_print = None;
                trust_moved = true;
            }
            _ = tokio::time::sleep_until(due) => polled = true,
        }
        // A trust pass changed what the trust slice shows: the rings and the call block are checked again (Task 18's
        // onSendBlocks, m8), without a pass of their own.
        if trust_moved {
            let checked = inner.clone();
            inner.spawn(async move {
                super::ring::recheck_blocks(&checked).await;
                Ok(())
            });
        }
        // Coalesce a burst of snapshots.
        tokio::time::sleep(Duration::from_millis(30)).await;
        let s = state.borrow_and_update().clone();
        let online = s.connection.status == crate::state::ConnectionStatus::Online;
        let ready = s.connection.readies != last_readies;
        if online && (ready || polled) {
            last_readies = s.connection.readies;
            {
                let mut m = area.lock().await;
                m.poll_step = if ready {
                    0
                } else {
                    m.poll_step.saturating_add(1)
                };
            }
            last_poll = tokio::time::Instant::now();
            let _ = super::dms::reload(&inner).await;
            last_print = None;
        } else if polled {
            last_poll = tokio::time::Instant::now();
        }
        let print = fingerprint(&s);
        if last_print != Some(print) {
            last_print = Some(print);
            // controller.ts refreshes trust on every group change (`onGroupChanged`), a join's activation included, so a
            // contact's key is pinned when this device joins their group, not only when they next write. The engine runs
            // its refresh only for applied rows or a new epoch; the refresh skips leaves it already fetched.
            let engine = inner.engine().clone();
            inner.spawn(async move {
                engine.refresh_trust().await;
                Ok(())
            });
            super::dms::publish_dms(&inner).await;
            let _ = publish_trust(&inner).await;
        }
    }
}

/// derive.ts `channelGroupState` for a DM, which is a text channel in mode 0 of no community.
pub(crate) fn dm_group_state(channel: ChannelId, groups: &[GroupRow]) -> ChannelGroupState {
    let pseudo = Channel {
        id: channel,
        community_id: crate::state::CommunityId([0; 16]),
        kind: 0,
        mode: 0,
        name: String::new(),
        topic: String::new(),
        parent_id: None,
        position: 0,
        slowmode: 0,
        text_group_id: None,
        group: ChannelGroupState::None,
        private: false,
    };
    channel_group_state(&pseudo, groups, &|_| false, &|_| false)
}

/// controller.ts `nameOf`: a member's display name (else username) from the first loaded member list that has them, else
/// the first 8 hex characters.
pub(crate) fn name_of(s: &AppState, user: UserId) -> String {
    let mut communities: Vec<_> = s.communities.iter().map(|c| c.id).collect();
    communities.dedup();
    for c in communities {
        if let Some(m) = s
            .members
            .get(&c)
            .and_then(|list| list.iter().find(|m| m.user_id == user))
        {
            let name = visible(if m.display.is_empty() {
                &m.username
            } else {
                &m.display
            });
            if !name.is_empty() {
                return name;
            }
        }
    }
    user.hex()[..8].to_owned()
}

/// A name as the trust surfaces show it: without control characters and without the invisible format characters
/// (Unicode Cf: bidi embeddings, overrides and isolates, zero-width marks, the BOM, the soft hyphen) that could make one
/// contact's name read as another's beside a security alert.
pub(crate) fn visible(name: &str) -> String {
    let format = |c: char| {
        matches!(c,
            '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}'
            | '\u{0600}'..='\u{0605}' | '\u{06DD}' | '\u{070F}' | '\u{110BD}' | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0001}' | '\u{E0020}'..='\u{E007F}')
    };
    name.chars()
        .filter(|&c| !c.is_control() && !format(c))
        .collect()
}

/// controller.ts `sharedUser`: a DM with `user` whose group is active here, or a community whose member list has them
/// and one of whose groups is active here.
fn shared_with(
    s: &AppState,
    dms: &[super::dms::KnownDm],
    groups: &[GroupRow],
    user: UserId,
) -> bool {
    let active = |g: &GroupRow| g.state == 2;
    if dms.iter().any(|dm| {
        dm.members.contains(&user.0)
            && groups
                .iter()
                .any(|g| active(g) && g.target_id == dm.channel)
    }) {
        return true;
    }
    s.communities.iter().any(|c| {
        s.members
            .get(&c.id)
            .is_some_and(|list| list.iter().any(|m| m.user_id == user))
            && groups
                .iter()
                .any(|g| active(g) && g.community_id == Some(c.id.0))
    })
}

async fn shared_user(inner: &Arc<Inner>, user: UserId) -> bool {
    let s = inner.snapshot();
    let groups = inner.engine().groups().await;
    let dms = memory(inner).lock().await.dms.clone();
    shared_with(&s, &dms, &groups, user)
}

/// controller.ts `noteChangedLeaves`: a group that had a changed leaf of a user, is still active here and has none now
/// lost it to a validated Remove.
fn note_changed_leaves(
    memory: &mut AreaMemory,
    leaves: &[crate::sync::trust::PendingLeaf],
    groups: &[GroupRow],
) {
    let mut now: HashMap<[u8; 16], HashSet<[u8; 16]>> = HashMap::new();
    for leaf in leaves.iter().filter(|l| l.reason == "changed") {
        now.entry(leaf.user_id).or_default().insert(leaf.group_id);
    }
    let active: HashSet<[u8; 16]> = groups
        .iter()
        .filter(|g| g.state == 2)
        .map(|g| g.group_id)
        .collect();
    for (user, before) in &memory.changed_leaf_groups {
        for group in before {
            if now.get(user).is_some_and(|g| g.contains(group)) || !active.contains(group) {
                continue;
            }
            memory
                .removed_groups
                .entry(*user)
                .or_default()
                .insert(*group);
        }
    }
    for (user, removed) in &mut memory.removed_groups {
        removed.retain(|g| active.contains(g) && !now.get(user).is_some_and(|n| n.contains(g)));
    }
    memory.removed_groups.retain(|_, r| !r.is_empty());
    memory.changed_leaf_groups = now;
}

/// controller.ts only notes the changed leaves of a pending-leaves read that answered (`refreshTrustOnce` throws on a
/// failed `pendingLeaves` before it notes anything): a failed read keeps what the last good read saw, so it can never
/// read as "every changed leaf left" and name a validated Remove that did not happen.
fn note_read(
    memory: &mut AreaMemory,
    leaves: &Result<Vec<crate::sync::trust::PendingLeaf>, ()>,
    groups: &[GroupRow],
) {
    if let Ok(leaves) = leaves {
        note_changed_leaves(memory, leaves, groups);
    }
}

/// What one read of the core answered.
struct CoreRead {
    records: Result<Vec<crate::sync::trust::TrustRecord>, ()>,
    /// `Err` when the core could not answer: then nothing is said about where the changed leaves are.
    leaves: Result<Vec<crate::sync::trust::PendingLeaf>, ()>,
    blocks: Vec<([u8; 16], Option<&'static str>, bool)>,
}

/// controller.ts `publishTrust` and `publishSendBlocks`: the trust slice from the core, published.
pub(crate) async fn publish_trust(inner: &Arc<Inner>) -> Result<(), ClientError> {
    let s = inner.snapshot();
    let groups = inner.engine().groups().await;
    let memory = memory(inner);
    let dms = memory.lock().await.dms.clone();
    let known = |channel: &[u8; 16]| {
        s.channel(ChannelId(*channel)).is_some() || dms.iter().any(|d| d.channel == *channel)
    };
    let blocked_groups: Vec<[u8; 16]> = groups
        .iter()
        .filter(|g| g.kind == 0 && g.state == 2 && known(&g.target_id))
        .map(|g| g.group_id)
        .collect();
    let core = inner.engine().core().clone();
    let read = try_core(&core, move |c| {
        let pages = c.trust_state_pages(MAX_REPLY_ROWS).map_err(|_| ());
        let records = pages.and_then(|pages| {
            let mut records = Vec::new();
            for page in pages {
                records.extend(decode_trust_state(&page).map_err(|_| ())?);
            }
            Ok(records)
        });
        let leaves = c
            .pending_leaves()
            .map_err(|_| ())
            .and_then(|raw| decode_pending_leaves(&raw).map_err(|_| ()));
        // A group whose gate the core cannot read is blocked (fail closed).
        let blocks = blocked_groups
            .iter()
            .map(|g| match (c.send_block_code(g), c.send_block_own(g)) {
                (Ok(code), Ok(own)) => (*g, code, own),
                _ => (*g, Some("E_CREDENTIAL"), false),
            })
            .collect();
        CoreRead {
            records,
            leaves,
            blocks,
        }
    })
    .await
    .map_err(sync_err)?;
    let annotations: Annotations = annotations_of(inner.engine()).await;
    let removed = {
        let mut m = memory.lock().await;
        note_read(&mut m, &read.leaves, &groups);
        m.removed_groups.clone()
    };
    let own = s.account.user_id;
    // The page learns the channel a Remove unblocked, never the group id.
    let channel_of: HashMap<[u8; 16], ChannelId> = groups
        .iter()
        .filter(|g| g.kind == 0 && known(&g.target_id))
        .map(|g| (g.group_id, ChannelId(g.target_id)))
        .collect();
    let mut send_blocks = HashMap::new();
    for (g, code, own_block) in &read.blocks {
        if let (Some(code), Some(channel)) = (code, channel_of.get(g)) {
            send_blocks.insert(
                *channel,
                SendBlock {
                    code: TrustBlock::of(code),
                    own: *own_block,
                },
            );
        }
    }
    let Ok(records) = read.records else {
        // R3: a trust state the core cannot read never leaves an earlier verified view standing: every contact reads as
        // history pending (not verified, no compare) until the core answers again; the gate is read as it is.
        inner.publish(move |state| {
            for c in &mut state.trust.contacts {
                c.verified = false;
                c.unlisted = true;
            }
            state.trust.failed = true;
            state.trust.loaded = true;
            state.trust.send_blocks = send_blocks;
        });
        return Ok(());
    };
    let own_row = records.iter().find(|r| Some(UserId(r.user_id)) == own);
    let own_blocked = own_row.and_then(|r| r.blocked.as_deref().map(TrustBlock::of));
    let own_trust = if own_blocked == Some(TrustBlock::UmkChanged) || annotations.own_refused {
        Some(OwnTrust::Changed)
    } else if own_blocked.is_some() || own.is_some_and(|o| annotations.unlisted.contains(&o.0)) {
        Some(OwnTrust::Unlisted)
    } else {
        None
    };
    let contacts: Vec<TrustSummary> = records
        .iter()
        .filter(|r| Some(UserId(r.user_id)) != own)
        .map(|r| {
            let user = UserId(r.user_id);
            let blocked = r.blocked.as_deref().map(TrustBlock::of);
            // An approved key ends the changed state everywhere, so no group is left to call removed.
            let mut removed_in: Vec<ChannelId> = if r.changed_umk.is_none() {
                Vec::new()
            } else {
                removed
                    .get(&r.user_id)
                    .map(|gs| {
                        gs.iter()
                            .filter_map(|g| channel_of.get(g).copied())
                            .collect()
                    })
                    .unwrap_or_default()
            };
            removed_in.sort();
            removed_in.dedup();
            let unlisted = blocked.is_some_and(|b| b != TrustBlock::UmkChanged)
                || annotations.unlisted.contains(&r.user_id)
                || annotations.pending.contains(&r.user_id);
            TrustSummary {
                user_id: user,
                name: name_of(&s, user),
                shared: shared_with(&s, &dms, &groups, user),
                umk: hex(&r.umk),
                first_seen: r.first_seen,
                // F4: never verified while the core holds a failed or changed verdict for one of the contact's leaves.
                verified: r.verified && blocked.is_none(),
                changed_umk: r.changed_umk.map(|k| hex(&k)),
                unlisted,
                removed_in,
                blocked,
            }
        })
        .collect();
    {
        let mut m = memory.lock().await;
        for r in &records {
            if r.changed_umk.is_none() {
                m.removed_groups.remove(&r.user_id);
            }
        }
    }
    let next = TrustState {
        loaded: true,
        contacts,
        send_blocks,
        own: own_trust,
        failed: false,
    };
    inner.publish(move |state| {
        if state.trust != next {
            state.trust = next;
        }
    });
    Ok(())
}

/// An account sync merge of the verifications section changed what the core holds verified (a verification made on
/// another device, or a key change that un-verified): the trust slice and the open timelines are read again, as after
/// [`Trust::verify`].
pub(crate) async fn after_merge(inner: &Arc<Inner>) {
    if let Err(e) = publish_trust(inner).await {
        log::warn!("sync: the trust slice was not read again ({})", e.code());
    }
    republish_timelines(inner).await;
}

/// After a verification the core released what the user's leaves held: every timeline this device shows is read again
/// from the core (controller.ts reads every open timeline again when the trust generation moved).
async fn republish_timelines(inner: &Arc<Inner>) {
    let s = inner.snapshot();
    let (Some(own_user), Some(own_device)) = (s.account.user_id, s.account.device_id) else {
        return;
    };
    let groups = inner.engine().groups().await;
    let core = inner.engine().core().clone();
    let mut fresh = Vec::new();
    let mut held = Vec::new();
    for (channel, timeline) in &s.timelines {
        // Only a timeline whose stored messages may be shown is read again ([`Inner::stored_access`]); a held one is
        // taken down, one waiting for a ready's read is left as it is.
        let Some(row) = crate::state::channels::channel_group(*channel, &groups) else {
            continue;
        };
        match inner.stored_access(row) {
            crate::client::StoredAccess::Read => {}
            crate::client::StoredAccess::Wait => continue,
            crate::client::StoredAccess::Held => {
                held.push(*channel);
                continue;
            }
        }
        let g = row.group_id;
        let Ok((rows, outbox)) = try_core(&core, move |c| {
            (c.timeline(&g, 0, TIMELINE_PAGE), c.outbox(&g))
        })
        .await
        else {
            continue;
        };
        let Some(rows) = rows.ok().and_then(|raw| decode_timeline(&raw).ok()) else {
            continue;
        };
        let outbox = outbox
            .ok()
            .and_then(|raw| decode_outbox(&raw).ok())
            .unwrap_or_default();
        fresh.push(build_timeline(
            *channel,
            timeline.group,
            &rows,
            &outbox,
            own_user.0,
            own_device.0,
            TIMELINE_PAGE,
        ));
    }
    // Inserted only if each group may still be shown on the publisher's loop; a held one is taken down.
    inner.publish_checked(groups.clone(), move |state, readable| {
        for channel in held {
            crate::client::take_down_stored(state, channel);
        }
        for t in fresh {
            let still = crate::state::channels::channel_group(t.channel_id, &groups)
                .is_some_and(|g| readable(&g.group_id));
            if still {
                state.timelines.insert(t.channel_id, t);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::trust::PendingLeaf;

    fn group(id: u8, state: u8) -> GroupRow {
        GroupRow {
            group_id: [id; 16],
            kind: 0,
            community_id: None,
            target_id: [id + 100; 16],
            state,
            epoch: 1,
            next_seq: 1,
            proposals_pending: 0,
            pending_commit: false,
        }
    }

    fn changed(user: u8, g: u8) -> PendingLeaf {
        PendingLeaf {
            group_id: [g; 16],
            leaf_index: 1,
            user_id: [user; 16],
            cached_version: 1,
            reason: "changed".into(),
        }
    }

    // controller.ts noteChangedLeaves: a validated Remove names the group; it is forgotten once the group is gone or the
    // changed leaf is back.
    #[test]
    fn a_validated_remove_is_noted_per_group() {
        let mut m = AreaMemory::default();
        let groups = [group(1, 2), group(2, 2)];
        note_changed_leaves(&mut m, &[changed(9, 1), changed(9, 2)], &groups);
        assert!(m.removed_groups.is_empty());
        // The leaf left group 1 only.
        note_changed_leaves(&mut m, &[changed(9, 2)], &groups);
        assert_eq!(
            m.removed_groups.get(&[9; 16]).cloned(),
            Some(HashSet::from([[1; 16]]))
        );
        // Group 1 is gone here: nothing to name.
        note_changed_leaves(&mut m, &[changed(9, 2)], &[group(1, 4), group(2, 2)]);
        assert!(m.removed_groups.is_empty());
    }

    // Review fix 1: a pending-leaves read that fails says nothing about where the changed leaves are; it must never read
    // as "every changed leaf left" (which would name a validated Remove that did not happen).
    #[test]
    fn a_failed_leaves_read_never_names_a_remove() {
        let mut m = AreaMemory::default();
        let groups = [group(1, 2)];
        note_read(&mut m, &Ok(vec![changed(9, 1)]), &groups);
        note_read(&mut m, &Err(()), &groups);
        assert!(m.removed_groups.is_empty(), "a failed read names no Remove");
        assert_eq!(
            m.changed_leaf_groups.get(&[9; 16]).cloned(),
            Some(HashSet::from([[1; 16]])),
            "and keeps what the last good read saw"
        );
        // A good read without the leaf still names it.
        note_read(&mut m, &Ok(vec![]), &groups);
        assert_eq!(
            m.removed_groups.get(&[9; 16]).cloned(),
            Some(HashSet::from([[1; 16]]))
        );
    }

    // Review fix 6: a name never carries control or invisible format characters (bidi overrides, zero-width).
    #[test]
    fn names_lose_control_and_format_characters() {
        assert_eq!(
            visible("A\u{202E}da\u{200B}\u{0007}\u{FEFF}\u{2066}!"),
            "Ada!"
        );
        assert_eq!(visible("Björn Ásgeir"), "Björn Ásgeir");
    }

    #[test]
    fn keys_parse_only_as_lower_hex() {
        assert_eq!(key_of(&"ab".repeat(32)), Some([0xab; 32]));
        assert_eq!(key_of(&"AB".repeat(32)), None);
        assert_eq!(key_of("ab"), None);
    }

    #[test]
    fn a_dm_group_state_follows_its_core_group() {
        let g = group(1, 2);
        assert_eq!(
            dm_group_state(ChannelId([101; 16]), std::slice::from_ref(&g)),
            ChannelGroupState::Active
        );
        assert_eq!(
            dm_group_state(ChannelId([102; 16]), &[g]),
            ChannelGroupState::None
        );
    }

    /// Fix round 5 (the privacy rule app-wide): a trust republish reads no timeline of a community group whose removal
    /// feed is held, and takes down the one shown; once the feed is read, it reads it again.
    #[tokio::test]
    async fn a_trust_republish_skips_a_held_group() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, clear_removals, hold_removals, offline_inner,
            seeded_community_store, seeded_state,
        };
        let channel = crate::state::ChannelId(SEED_CHANNEL);
        let mut shown = seeded_state();
        shown.timelines.insert(
            channel,
            crate::state::messages::Timeline {
                channel_id: channel,
                group: Default::default(),
                items: Vec::new(),
                has_earlier: false,
            },
        );
        let (store, _) = seeded_community_store();
        let (inner, mut published, _dir) = offline_inner(store, shown.clone());
        hold_removals(&inner, SEED_GROUP);
        republish_timelines(&inner).await;
        let mut state = shown.clone();
        published.apply(&mut state);
        assert!(!state.timelines.contains_key(&channel), "held: taken down");

        clear_removals(&inner, SEED_GROUP);
        republish_timelines(&inner).await;
        let mut state = shown.clone();
        published.apply(&mut state);
        assert_eq!(
            state.timelines.get(&channel).map(|t| t.bodies()),
            Some(vec!["the root message"]),
            "read again once the feed is in"
        );
    }

    /// Above 4,096 people nobody read as verified, and every changed key went unsaid: the core refused the whole trust
    /// state. Now each person is published, the last one with their changed key.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_trust_of_more_than_4096_people_is_published() {
        use crate::client::tests::{offline_inner, seeded_community_store};
        let (store, _) = seeded_community_store();
        let changed = [0xfe; 16];
        {
            let mut db = store.lock().unwrap();
            let tx = db.transaction().unwrap();
            let pin = "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified,changed_umk) \
                       VALUES(?1,?2,1,?3,?4)";
            for n in 0..4096u32 {
                let mut user = [0x11; 16];
                user[12..].copy_from_slice(&n.to_be_bytes());
                let row = rusqlite::params![&user[..], &[1u8; 32][..], 1, None::<Vec<u8>>];
                tx.execute(pin, row).unwrap();
            }
            let row = rusqlite::params![&changed[..], &[1u8; 32][..], 0, &[2u8; 32][..]];
            tx.execute(pin, row).unwrap();
            tx.commit().unwrap();
        }
        let mut shown = AppState::default();
        let (inner, mut published, _dir) = offline_inner(store, shown.clone());
        publish_trust(&inner).await.unwrap();
        published.apply(&mut shown);
        assert!(shown.trust.loaded && !shown.trust.failed);
        let ours = |c: &&TrustSummary| c.user_id.0[0] == 0x11 || c.user_id.0 == changed;
        let people: Vec<&TrustSummary> = shown.trust.contacts.iter().filter(ours).collect();
        assert_eq!(people.len(), 4097);
        assert_eq!(people.iter().filter(|c| c.verified).count(), 4096);
        let new = people.last().unwrap();
        assert_eq!(new.changed_umk, Some(hex(&[2; 32])));
        // What a call and a direct message ask of the same state.
        let raw = crate::sync::api::with_core(inner.engine().core(), |c| c.trust_state());
        let raw = raw.await.unwrap();
        let named = crate::features::ring::decode_changed(&raw).unwrap();
        assert_eq!(named, [UserId(changed)]);
    }
}
