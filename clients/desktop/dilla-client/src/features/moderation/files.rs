//! Removes files at the instance (protocol/10 § Removing files of a message): one file of somebody's message, for everyone,
//! and the files of a message that this device removed.
//!
//! **One file** goes as a message does: a signed proof, the instance's verdict, and the reason to the Bot. The core keeps the
//! removal until both are known (`ClientCore::file_removals_held`), so a restart loses neither. Whether the file is gone, the
//! group's feed says to everybody.
//!
//! **The files of a removed message** are the core's queue (`ClientCore::files_to_remove`), written with the removal itself.
//! A run follows each accepted removal, over that message, and each ready, over every row. Each request has a new proof,
//! since one lives for 25 seconds, and a new request id. The message's own outcome never waits for a run. One run at a time;
//! what the instance refuses is left for the next ready, for seven days.
//!
//! Logs carry counts and a code, nothing that names a person, a message, a file or a channel.

use dilla_core::bot::FILE_REMOVAL_MAX_FILES;
use dilla_core::client::{ManualFileRemoval, QueuedFiles};

use super::*;
use crate::features::attachments::Descriptor;
use crate::features::purge::{AT_ONCE, PAUSE};
use crate::features::stored::Change;
use crate::state::messages::KeptFiles;

/// This client's runs over the queue.
#[derive(Default)]
pub(crate) struct Files {
    /// Held for the whole of a run. It guards no data, so nothing but another run waits on it.
    running: tokio::sync::Mutex<()>,
    /// The messages removed since the last run began, by group and place: the person is told once of which a file is held.
    removed: Mutex<Vec<Place>>,
}

/// A message, by its group and its place there.
type Place = ([u8; 16], u64);

/// One file whose removal has no answer yet, or whose reason the Bot is still owed: [`ManualFileRemoval`], its plaintext
/// wiped when it is dropped.
pub(super) struct Asked {
    proof: [u8; 16],
    community: CommunityId,
    group: [u8; 16],
    /// `None` when the person was told that no log keeps it.
    pub(super) reason: Option<Zeroizing<String>>,
    signed: Zeroizing<Vec<u8>>,
    accepted: bool,
    /// The first request of the evidence.
    evidence: [u8; 16],
}

impl From<ManualFileRemoval> for Asked {
    fn from(row: ManualFileRemoval) -> Self {
        Self {
            proof: row.proof_request_id,
            community: CommunityId(row.community_id),
            group: row.group_id,
            reason: row.reason.map(Zeroizing::new),
            signed: Zeroizing::new(row.signed_body),
            accepted: row.accepted,
            evidence: row.evidence_request_id,
        }
    }
}

/// The removal of a file that the core holds and `which` chooses.
pub(super) fn held(
    c: &ClientCore,
    which: impl Fn(&ManualFileRemoval) -> bool,
) -> Result<Option<Asked>, ApiError> {
    let mut found = None;
    for row in c.file_removals_held().map_err(core_err)? {
        let chosen = found.is_none() && which(&row);
        // The others are wiped here.
        let row = Asked::from(row);
        if chosen {
            found = Some(row);
        }
    }
    Ok(found)
}

/// Whether the viewer is offered to remove a file of `item` in `channel` for everyone: where they may remove the message
/// ([`may_remove_for_everyone`]) and the instance can do it.
pub fn may_remove_file(state: &AppState, channel: ChannelId, item: &TimelineItem) -> bool {
    state.reports.features.file_removals()
        && may_remove_for_everyone(
            item.mine(state.account.user_id),
            item.seq.is_some(),
            bits_over_message(state, channel, item.sender_user),
        )
}

/// The signed removal of `files` from the message at `seq`, as `request`. The instance's clock is asked once more where the
/// core says that this device was not there yet by the one it knows (`E_REMOVAL_CLOCK`).
async fn sign(
    inner: &Inner,
    request: [u8; 16],
    group: [u8; 16],
    seq: u64,
    files: &[[u8; 32]],
) -> Result<Zeroizing<Vec<u8>>, ApiError> {
    let at = async |now: u64| {
        let files = files.to_vec();
        on_core(inner, move |c| {
            c.sign_file_removal(&request, &group, seq, &files, now + PROOF_LIFETIME_S, now)
                .map(Zeroizing::new)
                .map_err(core_err)
        })
        .await
    };
    let signed = at(inner.api().server_now_s()).await;
    if signed.as_ref().is_err_and(|e| e.code == "E_REMOVAL_CLOCK") {
        inner.api().read_server_clock().await;
        return at(inner.api().server_now_s()).await;
    }
    signed
}

/// Posts a signed removal. `receipt_only`: only asks whether it was accepted before (404 when not).
async fn post(
    inner: &Inner,
    group: [u8; 16],
    signed: &[u8],
    receipt_only: bool,
) -> Result<(), ApiError> {
    #[cfg(feature = "testing")]
    faults::check(group, receipt_only).await?;
    let only = if receipt_only { "1" } else { "0" };
    let answer = inner
        .api()
        .socket_mutation::<r::PostFileRemoval>(&[&hex(&group), only], Some(signed.to_vec()))
        .await
        .map(drop);
    #[cfg(feature = "testing")]
    let answer = faults::answered(group, receipt_only, answer);
    answer
}

impl Moderation {
    /// Removes attachment `index` of somebody's message `msg` (stored at `seq`) in the community channel `channel` for everyone,
    /// with `reason` for the moderation log. The rest of the message stays. `logged` is what the person was told of it: when
    /// it is `false` they need not give one, and what `reason` holds is not kept and goes nowhere, whatever Bot there is by
    /// then.
    ///
    /// Refused here, with nothing sent: a reason outside its bounds, a file that is gone already or a place that is not
    /// `msg`'s ([`Refusal::Gone`]), a file that another message shows ([`Refusal::ShownElsewhere`]), a missing right
    /// ([`Refusal::NotAllowed`]) and an instance that cannot do it (`E_NOT_READY`). A removal of the same file that is still
    /// waiting for its answer is resolved instead ([`Self::resolve_removal`], which also takes this one's proof), with the
    /// reason given now.
    pub async fn remove_file(
        &self,
        channel: ChannelId,
        msg: MessageId,
        (seq, index): (u64, u32),
        reason: &str,
        logged: bool,
    ) -> Result<RemovalOutcome, ApiError> {
        let reason = Zeroizing::new(reason.to_owned());
        if seq == 0 || (logged && !removal_reason_ok(&reason)) {
            return Err(refusal("E_BAD_INPUT", "no such message, or no such reason"));
        }
        let reason = logged.then_some(reason);
        let inner = &self.inner;
        let snapshot = inner.snapshot();
        if !snapshot.reports.features.file_removals() {
            return Err(refusal(
                "E_NOT_READY",
                "the instance removes no single files",
            ));
        }
        let (community, group) = text_group(inner, &snapshot, channel).await?;
        let raw = on_core(inner, move |c| {
            if text_of(c, &group, msg, seq)?.is_none() {
                return Ok(None);
            }
            c.attachment_get(&group, seq, index)
                .map(|raw| Some(Zeroizing::new(raw)))
                .map_err(core_err)
        });
        let file = match raw.await {
            Ok(None) => return Ok(refused_here(Refusal::Gone)),
            Ok(Some(raw)) => {
                Descriptor::decode(&raw)
                    .map_err(|_| refusal("E_DECODE", "not an attachment"))?
                    .blob_id
            }
            Err(e) if ["E_FILE_REMOVED", "E_CORE_NOT_FOUND"].contains(&e.code.as_str()) => {
                return Ok(refused_here(Refusal::Gone));
            }
            Err(e) => return Err(e),
        };
        let said = reason.clone();
        let waiting = on_core(inner, move |c| {
            let same = |r: &ManualFileRemoval| {
                (r.group_id, r.target_sequence, r.blob_id) == (group, seq, file)
            };
            if let Some(asked) = held(c, same)? {
                let said = said.as_ref().map(|r| r.as_str());
                c.say_manual_reason(ManualCase::File, &asked.proof, said)
                    .map_err(core_err)?;
            }
            held(c, same)
        });
        if let Some(asked) = waiting.await? {
            return Ok(self.resolve_file(asked).await);
        }
        let Some(bits) = viewer_channel_bits(&snapshot, channel) else {
            return Err(refusal(
                "E_NOT_READY",
                "current channel permissions are unavailable",
            ));
        };
        if bits & u64::from(perm::MANAGE_MESSAGES) == 0 {
            return Ok(refused_here(Refusal::NotAllowed));
        }
        // The message is its author's word, and can name anybody's file.
        let elsewhere = on_core(inner, move |c| {
            c.file_shown_elsewhere(&group, seq, &file).map_err(core_err)
        });
        if elsewhere.await? {
            return Ok(refused_here(Refusal::ShownElsewhere));
        }
        let proof = request_id();
        let signed = match sign(inner, proof, group, seq, &[file]).await {
            Err(e) if e.code == "E_REMOVAL_CLOCK" => return Ok(refused_here(Refusal::Clock)),
            signed => signed?,
        };
        let asked = Asked {
            proof,
            community,
            group,
            reason,
            signed,
            accepted: false,
            evidence: request_id(),
        };
        let mut row = ManualFileRemoval {
            proof_request_id: proof,
            evidence_request_id: asked.evidence,
            community_id: community.0,
            group_id: group,
            target_sequence: seq,
            blob_id: file,
            reason: asked.reason.as_ref().map(|r| r.to_string()),
            signed_body: asked.signed.to_vec(),
            accepted: false,
            created_at: inner.api().server_now_s(),
        };
        // Before it is posted: a restart finds it.
        on_core(inner, move |c| {
            let kept = c.keep_file_removal(&row).map_err(core_err);
            row.reason.zeroize();
            row.signed_body.zeroize();
            kept
        })
        .await?;
        match post(inner, group, &asked.signed, false).await {
            Ok(()) => Ok(self.file_removed(&asked).await),
            Err(e) if retires(&e, OnRefusal::RetireUnsent) => {
                if e.is(400, "E_REMOVAL_PROOF_EXPIRED") {
                    // Signed just now, so the time this device knows is wrong: "Try again" signs by the right one.
                    inner.api().read_server_clock().await;
                }
                Ok(self.file_refused(proof, Refusal::of(&e)).await)
            }
            // Never sent.
            Err(e) if e.status == 0 && e.code == "E_NETWORK" => {
                let _ = Case::File(proof).refused(inner).await;
                Err(e)
            }
            Err(_) => Ok(unknown(&asked)),
        }
    }

    /// Settles a removal of a file: one without an answer is first looked for at the instance, and sent again only where that
    /// has no receipt of it; one that was accepted has its reason sent again.
    async fn resolve_file(&self, asked: Asked) -> RemovalOutcome {
        if !asked.accepted {
            let send = async |receipt_only| {
                post(&self.inner, asked.group, &asked.signed, receipt_only).await
            };
            let posted = match send(true).await {
                Err(e) if e.status == 404 => send(false).await,
                looked_up => looked_up,
            };
            match posted {
                Ok(()) => {}
                // The instance looked for a receipt before it said that.
                Err(e) if refused_without_receipt(&e) => {
                    return self.file_refused(asked.proof, Refusal::of(&e)).await;
                }
                Err(_) => return unknown(&asked),
            }
        }
        self.file_removed(&asked).await
    }

    async fn file_refused(&self, proof: [u8; 16], why: Refusal) -> RemovalOutcome {
        let outcome = refused(proof, why);
        let _ = Case::File(proof).refused(&self.inner).await;
        self.inner.settled_removals().note(outcome, None);
        outcome
    }

    /// The instance has it: the feed is read now, and the Bot is sent the reason.
    async fn file_removed(&self, asked: &Asked) -> RemovalOutcome {
        let (inner, proof) = (&self.inner, asked.proof);
        if !asked.accepted {
            let marked = on_core(inner, move |c| {
                c.mark_file_removal_accepted(&proof).map_err(core_err)
            });
            let _ = marked.await;
            inner.engine().files_removed(asked.group);
        }
        self.tell_accepted(proof);
        let words = asked.reason.as_ref().map(|r| r.as_str());
        let filed = file_case(
            inner,
            asked.community,
            Case::File(proof),
            words,
            None,
            false,
        )
        .await;
        RemovalOutcome::new(Removal::Accepted, proof, filed.request, filed.evidence)
    }

    /// The outcome of the removal of a file with `proof`, settled as far as it can be now; `None` when this client holds none.
    pub(super) async fn resolve_file_of(
        &self,
        proof: [u8; 16],
    ) -> Result<Option<RemovalOutcome>, ApiError> {
        let asked = on_core(&self.inner, move |c| {
            held(c, |r| r.proof_request_id == proof)
        });
        Ok(match asked.await? {
            Some(asked) => Some(self.resolve_file(asked).await),
            None => None,
        })
    }
}

impl Moderation {
    /// The person was told which files of the message at `seq` stay (`MessagesState::files_kept`).
    pub fn told_of_files(&self, channel: ChannelId, seq: u64) {
        let told = move |k: &KeptFiles| (k.channel, k.seq) == (channel, seq);
        self.inner
            .publish(move |s| s.messages.files_kept.retain(|k| !told(k)));
    }
}

fn unknown(asked: &Asked) -> RemovalOutcome {
    let request = Some(asked.evidence);
    RemovalOutcome::new(Removal::Unknown, asked.proof, request, Evidence::Unknown)
}

/// Every ready, once its list of channels is published: the whole queue, and the removals of single files that wait for an answer or for the Bot.
pub(crate) fn on_ready(inner: &Arc<Inner>) {
    request_run(inner, |_| true);
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        let Some(inner) = weak.upgrade() else {
            return Ok(());
        };
        let oldest = inner
            .api()
            .server_now_s()
            .saturating_sub(EVIDENCE_LIFETIME_S);
        let held = on_core(&inner, move |c| {
            let mut ids = Vec::new();
            for row in c.file_removals_held().map_err(core_err)? {
                let old = row.created_at < oldest;
                let row = Asked::from(row);
                if old {
                    // The Bot takes its reason no more, and the instance its proof.
                    c.drop_file_removal(&row.proof).map_err(core_err)?;
                } else {
                    ids.push((row.proof, row.community));
                }
            }
            Ok(ids)
        });
        let held = held.await.unwrap_or_default();
        drop(inner);
        let mut catalogs = HashMap::new();
        for (proof, community) in held {
            let Some(inner) = weak.upgrade().filter(|i| !i.engine().stopped()) else {
                break;
            };
            catalog_once(&inner, &mut catalogs, community).await;
            let _ = Moderation::of(&inner).resolve_file_of(proof).await;
        }
        Ok(())
    }));
}

/// This device is a member of `group` again: what waited for that is asked for now.
pub(crate) fn on_back_in(inner: &Arc<Inner>, group: [u8; 16]) {
    request_run(inner, move |row| row.group_id == group);
}

/// The messages of `what` read differently now. Of the removed ones that left a file because another message shows it, that
/// one may be gone: the file is asked for then, and nobody is told any more that it stays. The run after a removal cannot
/// know that by itself, as it may come before the removal is in this device's store.
pub(crate) fn stored_changed(inner: &Arc<Inner>, state: &AppState, what: Change) {
    let kept = state.messages.files_kept.iter();
    let held: Vec<u64> = kept.filter(|k| k.shown_elsewhere).map(|k| k.seq).collect();
    if held.is_empty() {
        return;
    }
    if let Change::Group(g) = what {
        // Named to the run, as the snapshot it reads may not tell of them yet.
        let files = inner.file_removals();
        let mut removed = files.removed.lock().unwrap_or_else(PoisonError::into_inner);
        removed.extend(held.iter().map(|seq| (g, *seq)));
    }
    request_run(inner, move |row| {
        let here = match what {
            Change::Group(g) => g == row.group_id,
            Change::Released => true,
        };
        here && held.contains(&row.seq)
    });
}

/// The instance accepted the removal of the message with `proof`: its files go too.
pub(super) async fn message_removed(inner: &Arc<Inner>, proof: [u8; 16]) {
    let row = removal_row(inner, move |r| r.proof_request_id == proof).await;
    if let Ok(Some(mut row)) = row {
        wipe(&mut row);
        let place = (row.group_id, row.target_sequence);
        let files = inner.file_removals();
        let mut removed = files.removed.lock().unwrap_or_else(PoisonError::into_inner);
        removed.push(place);
        drop(removed);
        request_run(inner, move |row| (row.group_id, row.seq) == place);
    }
}

fn request_run(inner: &Arc<Inner>, which: impl Fn(&QueuedFiles) -> bool + Send + 'static) {
    let weak = Arc::downgrade(inner);
    drop(inner.spawn(async move {
        if let Some(inner) = weak.upgrade() {
            let _one = inner.file_removals().running.lock().await;
            run(&inner, which).await;
        }
        Ok(())
    }));
}

/// Test-only (feature `testing`): one run over every row, after any run in flight.
#[cfg(feature = "testing")]
pub async fn run_once(client: &crate::Client) {
    let inner = client.inner();
    let _one = inner.file_removals().running.lock().await;
    run(inner, |_| true).await;
}

/// What the instance said to a request for some files of one message.
enum Answer {
    /// Nothing is left to ask for: their references are gone, now or before (404).
    Done,
    /// Nothing is left to ask for, and one of them is somebody else's: it stays.
    Anothers,
    /// Nothing that ends it: the row waits.
    Row(String),
    /// Nothing about this row: the next one would meet the same.
    Run(String),
}

async fn run(inner: &Inner, which: impl Fn(&QueuedFiles) -> bool) {
    // Taken before the queue is read: this run knows nothing of the files of a message that is removed from here on, and
    // leaves it to the next.
    let files = inner.file_removals();
    let lock = || files.removed.lock().unwrap_or_else(PoisonError::into_inner);
    let removed = std::mem::take(&mut *lock());
    let mut anothers = Vec::new();
    if sweep(inner, which, &mut anothers).await {
        tell(inner, removed, anothers).await;
    } else {
        lock().extend(removed);
    }
}

/// Publishes which removed messages left a file on the host: those in `anothers`, and those of `removed` of which another
/// message holds one. What nothing holds any more is taken back.
async fn tell(inner: &Inner, removed: Vec<Place>, anothers: Vec<Place>) {
    let snapshot = inner.snapshot();
    let told = &snapshot.messages.files_kept;
    if anothers.is_empty() && removed.is_empty() && told.is_empty() {
        return;
    }
    let groups = inner.engine().groups().await;
    let text = |g: &&crate::sync::GroupRow| g.state == 2 && g.kind == 0;
    let texts: Vec<_> = groups
        .iter()
        .filter(text)
        .map(|g| (g.group_id, ChannelId(g.target_id)))
        .collect();
    let still = told.iter().filter(|k| k.shown_elsewhere).filter_map(|k| {
        let (group, _) = texts.iter().find(|(_, channel)| *channel == k.channel)?;
        Some((*group, k.seq))
    });
    let mut places: Vec<Place> = removed.into_iter().chain(still).collect();
    places.extend(&anothers);
    places.sort_unstable();
    places.dedup();
    let mut kept = Vec::new();
    for (group, seq) in places {
        let Some((_, channel)) = texts.iter().find(|(g, _)| *g == group) else {
            continue;
        };
        let held = on_core(inner, move |c| c.files_held(&group, seq).map_err(core_err)).await;
        let Ok(shown_elsewhere) = held else {
            continue;
        };
        kept.push(KeptFiles {
            channel: *channel,
            seq,
            shown_elsewhere,
            anothers: anothers.contains(&(group, seq)),
        });
    }
    inner.publish(move |s| {
        let told = &mut s.messages.files_kept;
        for k in kept {
            match told
                .iter_mut()
                .find(|t| (t.channel, t.seq) == (k.channel, k.seq))
            {
                Some(t) => {
                    t.shown_elsewhere = k.shown_elsewhere;
                    t.anothers |= k.anothers;
                }
                None => told.push(k),
            }
        }
        told.retain(|t| t.shown_elsewhere || t.anothers);
    });
}

/// Asks for the files of the queue's rows, and puts the messages with somebody else's file into `anothers`. Answers whether
/// the queue was read.
async fn sweep(
    inner: &Inner,
    which: impl Fn(&QueuedFiles) -> bool,
    anothers: &mut Vec<Place>,
) -> bool {
    let snapshot = inner.snapshot();
    if inner.engine().stopped() || !snapshot.reports.features.file_removals() {
        return false;
    }
    let now = inner.api().server_now_s();
    let mut due = match on_core(inner, move |c| c.files_to_remove(now).map_err(core_err)).await {
        Ok(due) => due,
        Err(e) => {
            log::warn!("removed files: the queue could not be read: {}", e.code);
            return false;
        }
    };
    due.retain(which);
    if due.is_empty() {
        return true;
    }
    // Of a channel that this account does not see the instance says 404 to everything, which is no word on its files.
    let groups = inner.engine().groups().await;
    let due: Vec<_> = due
        .into_iter()
        .filter_map(|row| {
            let mut active = groups.iter().filter(|g| g.state == 2 && g.kind == 0);
            let group = active.find(|g| g.group_id == row.group_id)?;
            let channel = ChannelId(group.target_id);
            snapshot.channel(channel).map(|_| (channel, row))
        })
        .collect();
    let (mut done, mut waits, mut pace) = (0, None, Pace(0));
    for (channel, row) in &due {
        let mut stays = false;
        let answer = carry_out(inner, *channel, row, &mut pace, &mut stays).await;
        if stays {
            anothers.push((row.group_id, row.seq));
        }
        match answer {
            Answer::Done | Answer::Anothers => done += 1,
            Answer::Row(code) => waits = Some(code),
            Answer::Run(code) => {
                waits = Some(code);
                break;
            }
        }
    }
    match waits {
        Some(last) => log::warn!(
            "removed files: {done} of {} messages done, the last refusal: {last}",
            due.len()
        ),
        None => log::info!("removed files: {done} messages done"),
    }
    true
}

/// The requests of one run so far: they share the socket and its rate with the person's own.
struct Pace(usize);

impl Pace {
    async fn next(&mut self) {
        if self.0 >= AT_ONCE {
            tokio::time::sleep(PAUSE).await;
        }
        self.0 += 1;
    }
}

/// Removes the files of `row`, and takes from the queue what nothing is left to ask for. A 403 other than that for
/// another's file is about the person's right or the message's author, so about all of them. `stays`: one is another's.
async fn carry_out(
    inner: &Inner,
    channel: ChannelId,
    row: &QueuedFiles,
    pace: &mut Pace,
    stays: &mut bool,
) -> Answer {
    for part in row.files.chunks(FILE_REMOVAL_MAX_FILES) {
        match remove(inner, channel, row, part, pace).await {
            Answer::Done => {}
            Answer::Anothers => *stays = true,
            waits => return waits,
        }
        let (group, seq, part) = (row.group_id, row.seq, part.to_vec());
        let kept = on_core(inner, move |c| {
            c.files_removed(&group, seq, &part).map_err(core_err)
        });
        if let Err(e) = kept.await {
            return Answer::Run(e.code);
        }
    }
    Answer::Done
}

/// Removes `files` of `row`. The instance passes over somebody else's file and does not say so while it removed another
/// one, so several files are asked for once more: then it says 403 when one of them stays, and 404 when none is left.
async fn remove(
    inner: &Inner,
    channel: ChannelId,
    row: &QueuedFiles,
    files: &[[u8; 32]],
    pace: &mut Pace,
) -> Answer {
    let (mut again, mut removed) = (true, false);
    loop {
        pace.next().await;
        if inner.engine().stopped() {
            return Answer::Run("stopped".into());
        }
        let signed = match sign(inner, request_id(), row.group_id, row.seq, files).await {
            Ok(signed) => signed,
            Err(e) => return Answer::Row(e.code),
        };
        return match post(inner, row.group_id, &signed, false).await {
            Ok(()) if files.len() > 1 && !removed => {
                removed = true;
                continue;
            }
            Ok(()) => Answer::Done,
            // The channel may have been closed to this account since the run began: then this is no word on the files.
            Err(e) if e.status == 404 && inner.snapshot().channel(channel).is_none() => {
                Answer::Row(e.code)
            }
            Err(e) if e.status == 404 => Answer::Done,
            Err(e) if before_the_receipt(&e) => Answer::Run(e.code),
            Err(e) if e.is(403, "E_NOT_UPLOADER") => Answer::Anothers,
            Err(e) if e.is(400, "E_REMOVAL_PROOF_EXPIRED") => {
                // Signed just now, so the time this device knew is wrong: once more by the right one.
                inner.api().read_server_clock().await;
                if std::mem::take(&mut again) {
                    continue;
                }
                Answer::Row(e.code)
            }
            Err(e) if definite_refusal(&e) => Answer::Row(e.code),
            Err(e) => Answer::Run(e.code),
        };
    }
}

/// Test-only (feature `testing`): what becomes of the next removals of files in one group.
#[cfg(feature = "testing")]
pub mod faults {
    use std::collections::HashMap;
    use std::sync::{Mutex, MutexGuard, PoisonError};

    use crate::sync::api::ApiError;

    #[derive(Default)]
    struct Fault {
        /// How many requests get `answer` and are not sent.
        refuse: u32,
        answer: (u16, &'static str),
        /// How long such an answer takes.
        after: std::time::Duration,
        /// How many answers get lost on their way.
        lose: u32,
        /// The requests so far, whether each only asked for a receipt.
        asked: Vec<bool>,
    }

    static FAULTS: Mutex<Option<HashMap<[u8; 16], Fault>>> = Mutex::new(None);

    fn with<T>(group: [u8; 16], f: impl FnOnce(&mut Fault) -> T) -> T {
        let mut faults: MutexGuard<'_, _> = FAULTS.lock().unwrap_or_else(PoisonError::into_inner);
        f(faults
            .get_or_insert_with(HashMap::new)
            .entry(group)
            .or_default())
    }

    /// The next `n` requests for `group` are refused with `answer`, unsent.
    pub fn refuse_next(group: [u8; 16], n: u32, answer: (u16, &'static str)) {
        with(group, |f| (f.refuse, f.answer) = (n, answer));
    }

    /// The next request for `group` is refused with `answer` once `after` has passed, unsent.
    pub fn refuse_late(group: [u8; 16], after: std::time::Duration, answer: (u16, &'static str)) {
        with(group, |f| {
            (f.refuse, f.answer, f.after) = (1, answer, after);
        });
    }

    /// The instance answers the next `n` requests for `group`, and the answers get lost.
    pub fn lose_next(group: [u8; 16], n: u32) {
        with(group, |f| f.lose = n);
    }

    /// The requests for `group` so far: whether each only asked for a receipt.
    pub fn asked(group: [u8; 16]) -> Vec<bool> {
        with(group, |f| f.asked.clone())
    }

    pub(super) async fn check(group: [u8; 16], receipt_only: bool) -> Result<(), ApiError> {
        let refused = with(group, |f| {
            f.asked.push(receipt_only);
            if f.refuse == 0 {
                return None;
            }
            f.refuse -= 1;
            Some((std::mem::take(&mut f.after), f.answer))
        });
        let Some((after, (status, code))) = refused else {
            return Ok(());
        };
        tokio::time::sleep(after).await;
        Err(ApiError::local(status, code, "injected"))
    }

    pub(super) fn answered(
        group: [u8; 16],
        _receipt_only: bool,
        answer: Result<(), ApiError>,
    ) -> Result<(), ApiError> {
        with(group, |f| {
            if f.lose == 0 {
                return answer;
            }
            f.lose -= 1;
            Err(ApiError::local(0, "E_OUTCOME_UNKNOWN", "injected"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The run after a removal may read the store before the removal itself is in it, and find the file held still. Once it is,
    /// nobody is told any more that the file stays.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn what_stays_is_looked_at_again_when_the_channel_changes() {
        use crate::client::tests::{
            SEED_CHANNEL, SEED_GROUP, offline_inner, seeded_community_store, seeded_state,
        };
        let mut state = seeded_state();
        state.reports.features = crate::state::reports::Features::from_bits(2);
        state.messages.files_kept.push(KeptFiles {
            channel: ChannelId(SEED_CHANNEL),
            seq: 1,
            shown_elsewhere: true,
            anothers: false,
        });
        let (store, _) = seeded_community_store();
        // The snapshot is a moment behind the state: nobody was told there.
        let mut before = state.clone();
        before.messages.files_kept.clear();
        let (inner, mut published, _dir) = offline_inner(store, before);
        let change = crate::features::stored::Change::Group(SEED_GROUP);
        crate::features::stored::changed(&inner, &state, change);
        let told = async {
            while !state.messages.files_kept.is_empty() {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                published.apply(&mut state);
            }
        };
        let within = std::time::Duration::from_secs(20);
        let ended = tokio::time::timeout(within, told).await;
        ended.expect("still told that it stays");
    }

    /// A run asks for a few at once, and then for one in a while.
    #[tokio::test(start_paused = true)]
    async fn a_run_counts_every_request() {
        let began = tokio::time::Instant::now();
        let mut pace = Pace(0);
        for _ in 0..AT_ONCE {
            pace.next().await;
        }
        assert_eq!(began.elapsed(), std::time::Duration::ZERO);
        for _ in 0..3 {
            pace.next().await;
        }
        assert_eq!(began.elapsed(), 3 * PAUSE);
    }
}
