//! The second look at the entries of a group's two feeds of removals that this device could not check (protocol/10 § Recovery
//! feed). Such an entry only hides what it names. Once its signer's newest list is here, the core settles it
//! (`ClientCore::recheck_removals`): it removes for good, or hides nothing any more, or stays as it is.
//!
//! Whether that list is the newest is this module's to know. Whatever this device still holds of an older one settles
//! nothing: a device revoked as stolen could remove with it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dilla_core::client::{ClientError, RemovalFeedEntry};

use super::api::with_core;
use super::file_removals::Retries;
use super::removals::{self, Feed, Refreshed};
use super::{Engine, Gid};

/// What this connection was told of one person's newest list.
struct List {
    /// The core took it.
    taken: bool,
    /// The groups whose entries of theirs were judged by it.
    looked: HashSet<Gid>,
}

impl List {
    fn answered(taken: bool) -> Self {
        let looked = HashSet::new();
        Self { taken, looked }
    }
}

/// The engine's part of the second look. No `Debug`: it holds ids of people and groups.
#[derive(Default)]
pub(super) struct SecondLook {
    /// By signer. Each list is asked for until it is answered, once a connection.
    lists: HashMap<Gid, List>,
    /// The signers of each group's entries that were not checked at its last look, for the groups looked at since the last
    /// ready.
    unchecked: HashMap<Gid, HashSet<Gid>>,
    /// The groups whose last look could not be finished.
    retries: Retries,
    /// How often the core was asked to judge.
    #[cfg(test)]
    judged: usize,
}

impl SecondLook {
    pub(super) fn stop(&mut self) {
        self.retries.stop();
    }
}

/// One signer's unchecked entries in one feed.
struct Signed {
    feed: Feed,
    /// Some of them, for the request for the signer's list: those of the first page that has any. Each may cost a check of
    /// the whole history.
    entries: Vec<RemovalFeedEntry>,
    /// The last of them. A later one may be newer than the list that is asked for now.
    last: u64,
}

/// What this connection was told of a signer's newest list.
enum Newest {
    Taken,
    /// Nothing that settles an entry.
    No,
    /// It could not be asked for now.
    Later,
}

impl Engine {
    /// A ready came: every list is asked for again, and every group looked at.
    pub(super) fn second_look_ready(&self) {
        self.st().second_look = SecondLook::default();
    }

    /// `g`'s feed was read to its end, `ingested` entries of it now. The lists that brought may settle entries of any group.
    pub(super) async fn feed_was_read(self: &Arc<Self>, g: Gid, ingested: u64) {
        let taken = self.trust.lock().await.take_ingested();
        self.lists_taken(&taken);
        if ingested > 0 || !self.st().second_look.unchecked.contains_key(&g) {
            self.request_second_look(g);
        }
    }

    /// The core took the newest lists of `taken`: each group with entries of theirs is looked at again.
    pub(super) fn lists_taken(self: &Arc<Self>, taken: &HashSet<Gid>) {
        if taken.is_empty() {
            return;
        }
        // A history request that waited for one of these lists is answered again (the sharer's own wait).
        self.hooks.lists_taken(taken);
        let owed: Vec<Gid> = {
            let mut st = self.st();
            let look = &mut st.second_look;
            look.lists
                .extend(taken.iter().map(|user| (*user, List::answered(true))));
            let owed = look.unchecked.iter();
            owed.filter(|(_, signers)| !signers.is_disjoint(taken))
                .map(|(g, _)| *g)
                .collect()
        };
        for g in owed {
            self.request_second_look(g);
        }
    }

    /// Looks at `g` on a lane of its own: it may wait long for a list, and no message and no file waits for it.
    fn request_second_look(self: &Arc<Self>, g: Gid) {
        if self.stopped() {
            return;
        }
        let this = Arc::clone(self);
        let lane = format!("s:{}", crate::state::hex(&g));
        self.lane_coalesce(&lane, "second-look", async move {
            this.second_look(g).await;
        });
    }

    /// Settles what can be settled of `g`'s entries, once for each signer and each answer about their list. What could not
    /// be finished is tried again after a pause.
    async fn second_look(self: &Arc<Self>, g: Gid) {
        #[cfg(feature = "testing")]
        {
            let device = self.st().ready.as_ref().map(|r| r.device_id);
            if let Some(device) = device {
                crate::client::read_faults::second_look(device).await;
            }
        }
        let connection = self.st().ready_gen;
        let mut settled = 0;
        let finished = self.look_at(g, connection, &mut settled).await;
        if settled > 0 {
            self.files_changed(g);
        }
        if self.st().ready_gen != connection {
            // The new connection looks for itself.
            return;
        }
        if finished {
            self.st().second_look.retries.done(&g);
        } else {
            self.retry_group(
                g,
                |st| &mut st.second_look.retries,
                Self::request_second_look,
            );
        }
    }

    /// [`Self::second_look`]'s work. Counts what it settled, and answers whether it came to its end.
    async fn look_at(self: &Arc<Self>, g: Gid, connection: u64, settled: &mut u64) -> bool {
        match self.try_row(g).await {
            // A group that is not active is looked at when it is and its feeds are read.
            Some(row) if row.as_ref().is_none_or(|r| r.state != 2) => return true,
            Some(Some(row)) if !row.pending_commit => {}
            _ => return false,
        }
        let Some(unchecked) = self.unchecked_entries(g).await else {
            return false;
        };
        let signers = unchecked.keys().copied().collect();
        {
            let mut st = self.st();
            if st.ready_gen != connection {
                return true;
            }
            st.second_look.unchecked.insert(g, signers);
        }
        let mut finished = true;
        for (signer, signed) in unchecked {
            if self.stopped() {
                return true;
            }
            match self.newest_list_taken(g, signer, &signed).await {
                Newest::Taken => {}
                Newest::No => continue,
                Newest::Later => {
                    finished = false;
                    continue;
                }
            }
            // Marked before the look: an answer that comes meanwhile asks for another one.
            let first = {
                let mut st = self.st();
                let list = st.second_look.lists.get_mut(&signer);
                list.is_some_and(|list| list.looked.insert(g))
            };
            if !first {
                continue;
            }
            #[cfg(test)]
            {
                self.st().second_look.judged += 1;
            }
            if let Err(e) = self.judge(g, signer, &signed, settled).await {
                log::warn!("sync: a second look at removals failed: {}", e.code);
                if let Some(list) = self.st().second_look.lists.get_mut(&signer) {
                    list.looked.remove(&g);
                }
                finished = false;
            }
        }
        finished
    }

    /// The core judges `signed`, a page at a time, so that other work gets its turn between them.
    async fn judge(
        &self,
        g: Gid,
        signer: Gid,
        signed: &[Signed],
        settled: &mut u64,
    ) -> Result<(), ClientError> {
        for Signed { feed, last, .. } in signed {
            let (feed, last) = (*feed, *last);
            let mut next = Some(0);
            while let Some(after) = next.filter(|_| !self.stopped()) {
                let page = with_core(&self.core, move |c| {
                    feed.recheck(c, &g, &signer, after, last)
                })
                .await?;
                *settled += page.settled;
                next = page.next;
            }
        }
        Ok(())
    }

    /// The entries of both of `g`'s feeds that are not checked, by signer; `None` when the store could not be read.
    async fn unchecked_entries(&self, g: Gid) -> Option<HashMap<Gid, Vec<Signed>>> {
        let mut out: HashMap<Gid, Vec<Signed>> = HashMap::new();
        for feed in [Feed::Messages, Feed::Files] {
            let mut after = 0;
            while !self.stopped() {
                let page = with_core(&self.core, move |c| feed.unverified(c, &g, after)).await;
                let page = page.ok()?;
                let Some(last) = page.last() else { break };
                after = last.revision;
                for (signer, entries) in removals::actors_of(feed, &page).ok()? {
                    let last = entries.last().map_or(after, |e| e.revision);
                    let theirs = out.entry(signer).or_default();
                    match theirs.iter_mut().find(|s| s.feed == feed) {
                        Some(signed) => signed.last = last,
                        None => theirs.push(Signed {
                            feed,
                            entries,
                            last,
                        }),
                    }
                }
            }
        }
        Some(out)
    }

    /// Whether this connection brought `signer`'s newest list and the core took it; asked for unless it was answered
    /// already. A list from before an entry of theirs that met no list is an older one, and is asked for again.
    async fn newest_list_taken(self: &Arc<Self>, g: Gid, signer: Gid, signed: &[Signed]) -> Newest {
        let (connection, told) = {
            let st = self.st();
            let told = st.second_look.lists.get(&signer).map(|l| l.taken);
            (st.ready_gen, told)
        };
        match told {
            Some(false) => return Newest::No,
            Some(true) if !self.trust.lock().await.list_missed(g, signer) => return Newest::Taken,
            _ => {}
        }
        let mut answered = false;
        let mut taken = false;
        let asked_at = self.trust.lock().await.list_asked();
        for Signed { feed, entries, .. } in signed {
            let asked = removals::refresh_actor(*feed, &self.core, &self.api, g, signer, entries);
            match asked.await {
                Ok(Refreshed::Answered { taken: now }) => {
                    self.trust.lock().await.list_answered(&signer);
                    (answered, taken) = (true, now);
                    if now {
                        break;
                    }
                }
                Ok(Refreshed::Unanswered { later: true }) | Err(_) => return Newest::Later,
                Ok(Refreshed::Unanswered { later: false }) => {
                    answered = true;
                    break;
                }
                // Nobody was asked: a list this device trusts may come yet.
                Ok(Refreshed::NotAsked) => {}
            }
        }
        if !answered || self.st().ready_gen != connection {
            // Or it was another connection's question, which is still to be asked.
            return Newest::No;
        }
        if taken {
            self.trust.lock().await.list_newest(&signer, asked_at);
            self.lists_taken(&HashSet::from([signer]));
            return Newest::Taken;
        }
        // A trust pass may have brought it meanwhile, which looks at the group again.
        let mut st = self.st();
        let list = st.second_look.lists.entry(signer);
        list.or_insert_with(|| List::answered(false));
        Newest::No
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use dilla_core::bot::RemovalProof;
    use dilla_core::ids::{CommunityId, DeviceId, MsgId, UserId};

    use super::super::tests::{eventually, gated_engine_and_store};
    use super::*;

    const SIGNER: Gid = [0x77; 16];

    /// Each answer about a signer's list is used once for a group, and only a list that was taken since the entries came.
    #[tokio::test(start_paused = true)]
    async fn each_answer_is_used_once() {
        let (engine, _events, _sink, _store) = gated_engine_and_store(0).await;
        let groups = engine.groups().await;
        let row = groups.iter().find(|r| r.community_id.is_some()).unwrap();
        let g = row.group_id;
        let proof = RemovalProof {
            request_id: MsgId::from_bytes([1; 16]),
            actor_user: UserId::from_bytes(SIGNER),
            actor_device: DeviceId::from_bytes([2; 16]),
            community_id: CommunityId::from_bytes(row.community_id.unwrap()),
            group_id: MsgId::from_bytes(g),
            target_seq: 5,
            expires: 1_800_000_030,
        };
        let entry = RemovalFeedEntry {
            revision: 1,
            proof: proof.encode().unwrap(),
            signature: [0; 64],
            accepted_at: 1_800_000_000,
        };
        with_core(&engine.core, move |c| c.ingest_removals(&g, &[entry]))
            .await
            .unwrap();
        // Everything that was asked for has run, and no more comes of it.
        let judged = async |n: usize, what: &str| {
            let now = || engine.st().second_look.judged;
            assert!(
                eventually(Duration::from_secs(5), || now() == n).await,
                "{what}"
            );
            tokio::time::sleep(Duration::from_secs(60)).await;
            assert_eq!(now(), n, "{what}");
        };
        engine.feed_was_read(g, 1).await;
        judged(0, "no list was taken").await;
        engine.lists_taken(&HashSet::from([SIGNER]));
        judged(1, "the first answer").await;
        engine.feed_was_read(g, 0).await;
        engine.feed_was_read(g, 1).await;
        judged(1, "the same answer").await;
        engine.lists_taken(&HashSet::from([[0x78; 16]]));
        judged(1, "another one's").await;
        engine.lists_taken(&HashSet::from([SIGNER]));
        judged(2, "the next answer").await;

        // An entry of theirs met no answer: what was taken before is older.
        let now = tokio::time::Instant::now();
        engine
            .trust
            .lock()
            .await
            .list_wait_over(g, SIGNER, now, true);
        engine.lists_taken(&HashSet::from([SIGNER]));
        judged(2, "an older list").await;
        {
            let mut trust = engine.trust.lock().await;
            let asked = trust.list_asked();
            trust.list_taken(SIGNER, asked);
        }
        engine.feed_was_read(g, 0).await;
        judged(3, "the list that was taken since").await;

        // A new connection knows of no list, and counts anew.
        engine.second_look_ready();
        engine.feed_was_read(g, 0).await;
        judged(0, "a new connection").await;
        engine.stop();
    }

    /// An engine that holds its own account's list, and an entry of it that the account's device did not sign.
    async fn forged() -> (
        Arc<Engine>,
        Arc<super::super::tests::GateEvents>,
        Arc<std::sync::Mutex<rusqlite::Connection>>,
        Gid,
        Gid,
    ) {
        use dilla_core::cbor::{Encoder, decode_strict};
        let (engine, events, _sink, store) = gated_engine_and_store(0).await;
        let groups = engine.groups().await;
        let row = groups.iter().find(|r| r.community_id.is_some()).unwrap();
        let (g, community) = (row.group_id, row.community_id.unwrap());
        let user = with_core(&engine.core, move |c| {
            let body = c.device_list_body()?;
            let list = decode_strict(&body, |d| {
                d.array(4)?;
                d.uint()?;
                let blob = d.bytes()?.to_vec();
                d.bytes()?;
                d.bytes()?;
                Ok(blob)
            });
            let blob = list.unwrap();
            let list = dilla_core::identity::DeviceList::decode(&blob).unwrap();
            let user = *list.unsigned.user_id.as_bytes();
            let mut history = Encoder::new();
            history.array(1).raw(&body);
            let history = history.into_vec();
            c.device_list_ingest(&g, 0, &user, &history, &blob, 1_800_000_000)?;
            let proof = RemovalProof {
                request_id: MsgId::from_bytes([1; 16]),
                actor_user: UserId::from_bytes(user),
                actor_device: list.unsigned.entries[0].device_id,
                community_id: CommunityId::from_bytes(community),
                group_id: MsgId::from_bytes(g),
                target_seq: 5,
                expires: 1_800_000_030,
            };
            let entry = RemovalFeedEntry {
                revision: 1,
                proof: proof.encode().unwrap(),
                signature: [0; 64],
                accepted_at: 1_800_000_000,
            };
            c.ingest_removals(&g, &[entry])?;
            Ok::<_, dilla_core::client::ClientError>(user)
        })
        .await
        .unwrap();
        (engine, events, store, g, user)
    }

    async fn unchecked(engine: &Engine, g: Gid) -> usize {
        let owed = with_core(&engine.core, move |c| c.unverified_removals(&g, 0, 9));
        owed.await.unwrap().len()
    }

    /// What a look settled is shown at once: nothing else reports the channel.
    #[tokio::test(start_paused = true)]
    async fn a_settled_entry_is_shown() {
        let (engine, events, _store, g, user) = forged().await;
        engine.feed_was_read(g, 1).await;
        tokio::time::sleep(Duration::from_secs(60)).await;
        let reports = || events.seen().iter().filter(|e| **e == "changed").count();
        let before = reports();
        engine.lists_taken(&HashSet::from([user]));
        // A request for the list, which nobody answers here, may have to end first.
        assert!(
            eventually(Duration::from_secs(60), || reports() == before + 1).await,
            "{:?}",
            events.seen()
        );
        assert_eq!(unchecked(&engine, g).await, 0);
        engine.stop();
    }

    /// A commit is pending while a group is looked at: it is looked at again after a pause, with nothing new to read.
    #[tokio::test(start_paused = true)]
    async fn a_look_during_a_commit_is_taken_again() {
        let (engine, _events, store, g, user) = forged().await;
        let commit = |pending: bool| {
            let sql = "UPDATE app_groups SET pending_commit=?1";
            store.lock().unwrap().execute(sql, [pending]).unwrap();
        };
        // The list is known when the look is refused.
        commit(true);
        engine.feed_was_read(g, 1).await;
        engine.lists_taken(&HashSet::from([user]));
        tokio::time::sleep(Duration::from_secs(60)).await;
        commit(false);
        assert_eq!(unchecked(&engine, g).await, 1);
        // The pause is five minutes at most.
        tokio::time::sleep(Duration::from_secs(301)).await;
        assert_eq!(unchecked(&engine, g).await, 0);
        engine.stop();
    }
}
