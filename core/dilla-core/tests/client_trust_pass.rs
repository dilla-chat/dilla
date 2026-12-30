//! One trust pass over many places (plan 2026-12-29, steps 3b and 3c): `device_list_ingest_places` judges a person once
//! for all the places (group and leaf) that person's devices hold, and must leave exactly what one `device_list_ingest` for
//! each place left. Each comparison runs both ways on two copies of one store and compares every table afterwards.
//!
//! The people Alice meets, in GROUP and OTHER_GROUP:
//! - Bob (UMK 0xb2, SSK 0xf2): `BOB` and `BOB2` listed, in both groups; `ROGUE` in no list; `GONE` revoked by v2; `OTHER`
//!   listed, but with a credential under keys that signed no list; `ROT` under a rotated SSK.
//!   `TIER` listed as another kind of device than its credential says.
//! - Cato: one device in both groups; Alice knows v1 already, and v2 is served.
//! - Dara: pinned under one key, and back under another one with a list of its own (`DARA2`).
//! - Eve: pinned under one key; the list she adds names a device under another one (`EVE2`) with the same SSK, so that one
//!   list speaks for both keys.
//! - a leaf that says it is Alice's under a key that is not (`FALSE`).
#![cfg(not(target_arch = "wasm32"))]
mod client_support;
use client_support::*;
use dilla_core::cbor::decode_strict;
use dilla_core::client::ClientCore;
use dilla_core::identity::{DeviceList, Tier};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const BOB: u8 = 0xb3;
const BOB2: u8 = 0xb4;
const ROGUE: u8 = 0xb5;
const OTHER: u8 = 0xb6;
const ROT: u8 = 0xb7;
const GONE: u8 = 0xb8;
const TIER: u8 = 0xb9;
const CATO: u8 = 0xc3;
const DARA: u8 = 0xd3;
const DARA2: u8 = 0xd4;
const EVE: u8 = 0xe5;
const EVE2: u8 = 0xe6;
const FALSE: u8 = 0xac;

type Place = ([u8; 16], u32);

struct World {
    instance: Instance,
    relays: [Relay; 2],
    alice: Core,
    /// By group (0 or 1) and device.
    peers: BTreeMap<(usize, u8), RawPeer>,
    /// By user: the signed lists served, the oldest first.
    lists: BTreeMap<u8, Vec<DeviceList>>,
    /// The copies' files ([`World::two`]), removed with the world.
    files: RefCell<Vec<PathBuf>>,
}

impl Drop for World {
    fn drop(&mut self) {
        for file in self.files.borrow().iter() {
            let _ = std::fs::remove_file(file);
        }
    }
}

fn first_list(peer: &RawPeer) -> DeviceList {
    let blob = decode_strict(&peer.device_list_body(), |d| {
        d.array(4)?;
        d.uint()?;
        let blob = d.bytes()?.to_vec();
        d.skip()?;
        d.skip()?;
        Ok(blob)
    })
    .unwrap();
    DeviceList::decode(&blob).unwrap()
}

impl World {
    fn new() -> World {
        let instance = Instance::generate();
        let mut relays = [Relay::new(GROUP), Relay::new(OTHER_GROUP)];
        let mut alice = ready_core(0xa1, "alice");
        alice.create_and_register(&mut relays[0], &instance);
        alice.create_and_register_in(&mut relays[1], &instance, Some(&COMMUNITY), &OTHER_CHANNEL);
        let keys = [
            (BOB, 0xb2, 0xb2, 0xf2),
            (BOB2, 0xb2, 0xb2, 0xf2),
            (ROGUE, 0xb2, 0xb2, 0xf2),
            (OTHER, 0xb2, 0xc1, 0xc2),
            (ROT, 0xb2, 0xb2, 0xf9),
            (GONE, 0xb2, 0xb2, 0xf2),
            (TIER, 0xb2, 0xb2, 0xf2),
            (CATO, 0xc3, 0xc3, 0x03),
            (DARA, 0xd3, 0xd3, 0x13),
            (DARA2, 0xd3, 0xe3, 0x23),
            (EVE, 0xe5, 0xe5, 0x25),
            (EVE2, 0xe5, 0xe7, 0x25),
            (FALSE, 0xa1, 0xaa, 0xe1),
        ];
        let mut world = World {
            instance,
            relays,
            alice,
            peers: BTreeMap::new(),
            lists: BTreeMap::new(),
            files: RefCell::default(),
        };
        let made: Vec<RawPeer> = keys
            .iter()
            .map(|(device, user, umk, ssk)| RawPeer::new_with_keys(*user, *device, *umk, *ssk))
            .collect();
        let of = |device: u8| made.iter().find(|p| p.device == [device; 16]).unwrap();
        // Alice met Cato, Dara and Eve before: v1 of each is known and pinned.
        for device in [CATO, DARA, EVE] {
            world.join(0, device, of(device).twin());
            world
                .lists
                .insert(of(device).user[0], vec![first_list(of(device))]);
            world.settle(0, device);
        }
        for (device, ..) in keys {
            for group in [0, 1] {
                let known = group == 0 && [CATO, DARA, EVE].contains(&device);
                let once = [ROGUE, OTHER, ROT, TIER, FALSE].contains(&device) && group == 1;
                if !known && !once {
                    world.join(group, device, of(device).twin());
                }
            }
        }
        let bob = first_list(of(BOB));
        let mut gone = sec_entry(of(GONE));
        gone.revoked_at = Some(NOW + 4);
        let mut tier = sec_entry(of(TIER));
        tier.tier = Tier::Browser;
        let entries = vec![
            bob.unsigned.entries[0].clone(),
            sec_entry(of(BOB2)),
            sec_entry(of(OTHER)),
            gone,
            tier,
        ];
        let second = sec_next(&bob, entries, 0xf2);
        world.lists.insert(0xb2, vec![bob, second]);
        let cato = world.lists[&0xc3][0].clone();
        let second = sec_next(&cato, cato.unsigned.entries.clone(), 0x03);
        world.lists.insert(0xc3, vec![cato, second]);
        let dara = world.lists[&0xd3][0].clone();
        let second = sec_next(&dara, vec![sec_entry(of(DARA2))], 0x23);
        world.lists.insert(0xd3, vec![dara, second]);
        let eve = world.lists[&0xe5][0].clone();
        let entries = vec![eve.unsigned.entries[0].clone(), sec_entry(of(EVE2))];
        let second = sec_next(&eve, entries, 0x25);
        world.lists.insert(0xe5, vec![eve, second]);
        world.lists.insert(0xa1, vec![first_list(of(FALSE))]);
        // Everybody writes in every group they are in, and Alice reads it: held, as nobody of them is judged there yet.
        let ids: Vec<(usize, u8)> = world.peers.keys().copied().collect();
        for (group, device) in ids {
            let peer = world.peers.get_mut(&(group, device)).unwrap();
            peer.send(
                &mut world.relays[group],
                &format!("comet {group} {device:x}"),
            );
        }
        for relay in &world.relays {
            world.alice.sync(relay);
        }
        // One of the revoked device's rows is of the time before a row kept its sender's key, when it was shown.
        let gone = [GONE; 16];
        let changed = world.alice.probe.lock().unwrap().execute(
            "UPDATE app_messages SET status=0,reason='',sender_sig_key=NULL,sender_user=?1,body='old' \
             WHERE group_id=?2 AND sender_device=?3",
            rusqlite::params![[0xb2_u8; 16].as_slice(), OTHER_GROUP.as_slice(), gone.as_slice()],
        );
        assert_eq!(changed.unwrap(), 1);
        world
    }

    fn join(&mut self, group: usize, device: u8, mut peer: RawPeer) {
        let relay = &mut self.relays[group];
        let channel = [CHANNEL, OTHER_CHANNEL][group];
        let seq = peer.join_external_as(relay, &text_binding(channel));
        for ((g, _), other) in &mut self.peers {
            if *g == group {
                other.apply_commit(relay, seq);
            }
        }
        self.alice.sync(relay);
        self.peers.insert((group, device), peer);
    }

    fn place(&self, group: usize, device: u8) -> Place {
        let relay = &self.relays[group];
        (relay.group_id, relay.leaf_of([device; 16]))
    }

    /// Alice ingests the lists of the person of `device` for this one place.
    fn settle(&mut self, group: usize, device: u8) {
        let place = self.place(group, device);
        let user = self.peers[&(group, device)].user;
        let (history, head) = served(&self.lists[&user[0]]);
        self.alice
            .core
            .device_list_ingest(&place.0, place.1, &user, &history, &head, NOW)
            .expect("a known person");
    }

    /// Alice's store as it is now, opened twice.
    fn two(&self) -> [Core; 2] {
        [(), ()].map(|()| copy(&self.alice, &self.files))
    }
}

fn served(lists: &[DeviceList]) -> (Vec<u8>, Vec<u8>) {
    let refs: Vec<&DeviceList> = lists.iter().collect();
    (sec_history(&refs), lists.last().unwrap().encode())
}

fn copy(of: &Core, files: &RefCell<Vec<PathBuf>>) -> Core {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = dir.join(format!("trust-pass-{}-{n}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    files.borrow_mut().push(path.clone());
    let name = path.to_str().unwrap();
    let from = of.probe.lock().unwrap();
    from.execute("VACUUM INTO ?1", [name]).expect("a copy");
    drop(from);
    let conn = Arc::new(Mutex::new(rusqlite::Connection::open(&path).unwrap()));
    let quick = "PRAGMA synchronous=OFF; PRAGMA journal_mode=MEMORY;";
    conn.lock().unwrap().execute_batch(quick).unwrap();
    Core {
        core: ClientCore::open(conn.clone()).expect("the copy opens"),
        probe: conn,
        user: of.user,
        device: of.device,
    }
}

/// Every row of every table, as text.
fn dump(core: &Core) -> BTreeMap<String, Vec<String>> {
    let db = core.probe.lock().unwrap();
    let mut stmt = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
        .unwrap();
    let names: Vec<String> = stmt
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut out = BTreeMap::new();
    for name in names {
        let mut stmt = db.prepare(&format!("SELECT * FROM \"{name}\"")).unwrap();
        let columns = stmt.column_count();
        let mut rows: Vec<String> = stmt
            .query_map([], |r| {
                let mut row = String::new();
                for i in 0..columns {
                    row += &format!("{:?}|", r.get_ref(i)?);
                }
                Ok(row)
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.sort();
        out.insert(name, rows);
    }
    out
}

fn assert_same(old: &Core, new: &Core, what: &str) {
    let (old_rows, new_rows) = (dump(old), dump(new));
    assert_eq!(
        old_rows.keys().collect::<Vec<_>>(),
        new_rows.keys().collect::<Vec<_>>()
    );
    for (table, rows) in &old_rows {
        assert!(rows == &new_rows[table], "{what}: {table} differs");
    }
    assert_eq!(
        old.core.trust_state().unwrap(),
        new.core.trust_state().unwrap()
    );
    assert_eq!(
        old.core.pending_leaves().unwrap(),
        new.core.pending_leaves().unwrap()
    );
}

/// The leaves by page are the leaves, whatever the page.
#[test]
fn the_pages_of_the_leaves_are_all_the_leaves() {
    let world = World::new();
    let core = &world.alice.core;
    type Row = ([u8; 16], u32, [u8; 16], u64, String);
    let rows = |raw: &[u8]| -> Vec<Row> {
        let decoded = decode_strict(raw, |d| {
            let n = d.array_len()?;
            let mut rows = Vec::new();
            for _ in 0..n {
                d.array(5)?;
                let place = (d.bytes_exact::<16>()?, d.uint()? as u32);
                rows.push((
                    place.0,
                    place.1,
                    d.bytes_exact::<16>()?,
                    d.uint()?,
                    d.text()?.to_owned(),
                ));
            }
            Ok(rows)
        });
        decoded.unwrap()
    };
    let all = rows(&core.pending_leaves().unwrap());
    assert!(all.len() > 20);
    for limit in [1, 2, 7, all.len(), all.len() + 1] {
        let mut paged: Vec<Row> = Vec::new();
        loop {
            let after = paged.last().map(|r| (r.0, r.1));
            let page = rows(&core.pending_leaves_page(after, limit).unwrap().leaves);
            assert!(page.len() <= limit);
            let last = page.len() < limit;
            paged.extend(page);
            if last {
                break;
            }
        }
        assert_eq!(paged, all, "pages of {limit}");
    }
}

/// Above 4,096 people the trust state was refused, and with it everybody's. Now everybody is in it, with the changed key
/// and the refused leaf of whoever comes last.
#[test]
fn the_trust_state_is_of_everybody_however_many() {
    let world = World::new();
    let core = &world.alice.core;
    let last = [0xfe; 16];
    let of = |raw: &[u8]| people(raw).into_iter().map(|p| p.0).collect::<Vec<_>>();
    let before = of(&core.trust_state().unwrap());
    {
        let mut db = world.alice.probe.lock().unwrap();
        let tx = db.transaction().unwrap();
        let pin = "INSERT INTO app_trust_pins(user_id,umk_pub,first_seen,verified,changed_umk) \
                   VALUES(?1,?2,1,0,?3)";
        for n in 0..4096u32 {
            let mut user = [0x11; 16];
            user[12..].copy_from_slice(&n.to_be_bytes());
            let row = rusqlite::params![&user[..], &[1u8; 32][..], None::<Vec<u8>>];
            tx.execute(pin, row).unwrap();
        }
        let row = rusqlite::params![&last[..], &[1u8; 32][..], &[2u8; 32][..]];
        tx.execute(pin, row).unwrap();
        tx.commit().unwrap();
    }
    let raw = core.trust_state().unwrap();
    let all = of(&raw);
    assert_eq!(all.len(), before.len() + 4097);
    assert!(before.iter().all(|user| all.contains(user)));
    assert_eq!(people(&raw).last(), Some(&(last, true, None)));
}

/// The trust state by page is the trust state, whatever the page, with the code of a refused leaf on its person's row.
#[test]
fn the_pages_of_the_trust_state_are_all_of_it() {
    let world = World::new();
    let core = &world.alice.core;
    let refused = [
        (GROUP, 0xc3u8, CATO, "E_DEVICE_UNLISTED"),
        // A changed key wins, whichever group comes first.
        (GROUP, 0xd3, DARA, "E_UMK_CHANGED"),
        (OTHER_GROUP, 0xd3, DARA, "E_DEVICE_UNLISTED"),
        (GROUP, 0xe5, EVE, "E_DEVICE_UNLISTED"),
        (OTHER_GROUP, 0xe5, EVE, "E_UMK_CHANGED"),
    ];
    {
        let db = world.alice.probe.lock().unwrap();
        db.execute("DELETE FROM app_quarantine", []).unwrap();
        for (group, user, device, code) in refused {
            let (user, device) = ([user; 16], [device; 16]);
            let row = rusqlite::params![&group[..], &user[..], &device[..], code];
            let add = "INSERT INTO app_quarantine(group_id,user_id,device_id,code) \
                       VALUES(?1,?2,?3,?4)";
            db.execute(add, row).unwrap();
        }
    }
    let all = people(&core.trust_state().unwrap());
    let code = |user: u8| all.iter().find(|p| p.0 == [user; 16]).unwrap().2.as_deref();
    assert_eq!(code(0xa1), None);
    assert_eq!(code(0xc3), Some("E_DEVICE_UNLISTED"));
    assert_eq!(code(0xd3), Some("E_UMK_CHANGED"));
    assert_eq!(code(0xe5), Some("E_UMK_CHANGED"));
    for limit in [1, 2, 3, all.len(), all.len() + 1] {
        let pages = core.trust_state_pages(limit).unwrap();
        let pages: Vec<_> = pages.iter().map(|page| people(page)).collect();
        assert_eq!(pages.len(), all.len().div_ceil(limit));
        assert!(pages.iter().all(|page| page.len() <= limit));
        assert_eq!(pages.concat(), all, "pages of {limit}");
    }
    let none = "DELETE FROM app_trust_pins";
    world.alice.probe.lock().unwrap().execute(none, []).unwrap();
    let pages = core.trust_state_pages(1).unwrap();
    assert_eq!(pages, [core.trust_state().unwrap()], "one empty page");
}

/// `trust_state`'s rows: who, whether a new key waits, and the code of a refused leaf.
fn people(raw: &[u8]) -> Vec<([u8; 16], bool, Option<String>)> {
    let decoded = decode_strict(raw, |d| {
        let mut rows = Vec::new();
        for _ in 0..d.array_len()? {
            d.array(6)?;
            let user = d.bytes_exact::<16>()?;
            d.skip()?;
            d.skip()?;
            d.skip()?;
            let changed = d.opt_bytes_exact::<32>()?.is_some();
            let code = match d.try_null()? {
                true => None,
                false => Some(d.text()?.to_owned()),
            };
            rows.push((user, changed, code));
        }
        Ok(rows)
    });
    decoded.unwrap()
}

/// Where the history a client asks for starts: at the version its core has cached.
fn known(core: &Core, user: [u8; 16], lists: &[DeviceList]) -> usize {
    let db = core.probe.lock().unwrap();
    let query = "SELECT version FROM app_device_lists WHERE user_id=?1";
    let version = db.query_row(query, [user.as_slice()], |r| r.get::<_, i64>(0));
    let at = |v: i64| lists.iter().position(|l| l.unsigned.version == v as u64);
    version.ok().and_then(at).unwrap_or(0)
}

/// The pass as `clients/desktop/dilla-client/src/sync/trust.rs` ran it before: one ingest for each place, the history cut
/// to start at the version the last accepted one cached, and the held rows of an accepted place released.
fn old_way(core: &mut Core, user: [u8; 16], lists: &[DeviceList], places: &[Place]) -> Outcomes {
    let lists = &lists[known(core, user, lists)..];
    let mut from = 0;
    let mut out = Vec::new();
    for (group, leaf) in places {
        // Each ingest went through the groups for itself then.
        core.core.unload();
        let (history, head) = served(&lists[from..]);
        let answer = core
            .core
            .device_list_ingest(group, *leaf, &user, &history, &head, NOW + 3);
        out.push(match answer {
            Ok(verdict) => {
                let version = decode_strict(&verdict, |d| {
                    d.array(3)?;
                    let version = d.uint()?;
                    d.uint()?;
                    d.uint()?;
                    Ok(version)
                })
                .unwrap();
                from = lists
                    .iter()
                    .position(|l| l.unsigned.version == version)
                    .unwrap();
                core.core.revalidate_pending(group, *leaf, 256).unwrap();
                Ok(version)
            }
            Err(e) => Err(e.code),
        });
    }
    out
}

fn new_way(core: &mut Core, user: [u8; 16], lists: &[DeviceList], places: &[Place]) -> Outcomes {
    let (history, head) = served(&lists[known(core, user, lists)..]);
    let answers: Vec<_> = calls(core, &user, places, history, &head).concat();
    let mut out = Vec::new();
    for ((group, leaf), answer) in places.iter().zip(answers) {
        if answer.is_ok() {
            core.core.revalidate_pending(group, *leaf, 256).unwrap();
        }
        out.push(answer);
    }
    out
}

/// The answers of `device_list_ingest_places` for all `places`, by call: one leaves the rest of them to the next.
fn calls(
    core: &mut Core,
    user: &[u8; 16],
    places: &[Place],
    mut history: Vec<u8>,
    head: &[u8],
) -> Vec<Outcomes> {
    let (mut out, mut done) = (Vec::new(), 0);
    while done < places.len() {
        let judged =
            core.core
                .device_list_ingest_places(&places[done..], user, &history, head, NOW + 3);
        assert!(!judged.answers.is_empty(), "each call comes further");
        done += judged.answers.len();
        history = judged.history;
        let answers = judged.answers.into_iter();
        out.push(answers.map(|a| a.map_err(|e| e.code)).collect());
    }
    assert_eq!(done, places.len(), "an answer for each place");
    out
}

type Outcomes = Vec<Result<u64, &'static str>>;

/// The pending places by person, in the order `pending_leaves` lists them.
fn pending(core: &Core) -> Vec<([u8; 16], Vec<Place>)> {
    let mut out: Vec<([u8; 16], Vec<Place>)> = Vec::new();
    decode_strict(&core.core.pending_leaves().unwrap(), |d| {
        for _ in 0..d.array_len()? {
            d.array(5)?;
            let group = d.bytes_exact::<16>()?;
            let leaf = d.uint()? as u32;
            let user = d.bytes_exact::<16>()?;
            d.uint()?;
            d.text()?;
            match out.iter_mut().find(|(u, _)| *u == user) {
                Some((_, places)) => places.push((group, leaf)),
                None => out.push((user, vec![(group, leaf)])),
            }
        }
        Ok(())
    })
    .unwrap();
    out
}

/// The readable, held and refused rows of Alice's, so that a world in which nothing happens does not pass for equal.
fn reasons(core: &Core) -> BTreeSet<String> {
    let rows = [GROUP, OTHER_GROUP].map(|g| core.timeline(&g));
    rows.into_iter().flatten().map(|r| r.reason).collect()
}

/// Every person of the world, their places in every second rotation (so that a refusal comes first, in the middle and last): the
/// same answer for each place, and the same store, after the pass and after a second one that finds the lists known.
#[test]
fn a_person_judged_once_for_all_places_ends_as_with_one_ingest_for_each() {
    let world = World::new();
    let [old, _] = world.two();
    let people = pending(&old);
    let most = people.iter().map(|(_, p)| p.len()).max().unwrap();
    assert_eq!(people.len(), 5);
    assert!(most >= 8, "Bob's places");
    let mut seen = BTreeSet::new();
    for turn in (0..most).step_by(2) {
        let [mut old, mut new] = world.two();
        assert!(reasons(&old).contains("E_DEVICE_LIST_STALE"));
        for pass in 0..2 {
            for (user, places) in &people {
                // Alice's own lists are her own device's; the leaf that says it is hers comes with its own.
                let lists = &world.lists[&user[0]];
                let mut places = places.clone();
                let by = turn % places.len();
                places.rotate_left(by);
                let was = old_way(&mut old, *user, lists, &places);
                let is = new_way(&mut new, *user, lists, &places);
                assert_eq!(was, is, "turn {turn}, pass {pass}, person {:x}", user[0]);
                seen.extend(is.into_iter().map(|o| o.err().unwrap_or("ok")));
            }
            assert_same(&old, &new, &format!("turn {turn}, pass {pass}"));
        }
        let left = reasons(&new);
        for reason in [
            "",
            "E_DEVICE_UNLISTED",
            "E_DEVICE_REVOKED",
            "E_CREDENTIAL",
            "E_UMK_CHANGED",
        ] {
            assert!(
                left.contains(reason),
                "turn {turn}: no row is {reason:?}: {left:?}"
            );
        }
    }
    for code in [
        "ok",
        "E_TIER_MISMATCH",
        "E_DEVICE_UNLISTED",
        "E_DEVICE_REVOKED",
        "E_CREDENTIAL",
        "E_UMK_CHANGED",
    ] {
        assert!(seen.contains(code), "no place was {code}: {seen:?}");
    }
}

/// A place that is not that person's any more (its leaf went, another person took its index, the group is not known) is
/// answered as before, and the places after it still get their verdict.
#[test]
fn a_place_that_moved_since_it_was_listed_is_refused_alone() {
    let world = World::new();
    let [mut old, mut new] = world.two();
    let user = [0xb2; 16];
    let places = [
        world.place(0, BOB),
        world.place(0, CATO),
        ([0x5f; 16], 1),
        (GROUP, 77),
        world.place(1, BOB2),
    ];
    let lists = &world.lists[&0xb2];
    let was = old_way(&mut old, user, lists, &places);
    assert_eq!(was, new_way(&mut new, user, lists, &places));
    let refused = |c| Err::<u64, _>(c);
    let expected = [
        Ok(2),
        refused("E_CREDENTIAL"),
        refused("E_CORE_NOT_FOUND"),
        refused("E_DEVICE_LIST_STALE"),
        Ok(2),
    ];
    assert_eq!(was, expected);
    assert_same(&old, &new, "after it");
}

/// A judgement that changes while the pass runs: between the ingest of a person's places and the release of what one of
/// them held, another reader ingests a list that revokes that device. Its rows stay shut, the others open.
#[test]
fn a_device_revoked_between_the_verdict_and_the_release_opens_nothing() {
    let world = World::new();
    let [_, mut alice] = world.two();
    let user = [0xb2; 16];
    let places = [world.place(0, BOB), world.place(0, BOB2)];
    let lists = &world.lists[&0xb2];
    let (history, head) = served(lists);
    let answers = alice
        .core
        .device_list_ingest_places(&places, &user, &history, &head, NOW + 3)
        .answers;
    assert_eq!(answers.len(), 2);
    assert!(answers.iter().all(Result::is_ok));
    let second = &lists[1];
    let mut entries = second.unsigned.entries.clone();
    entries[1].revoked_at = Some(NOW + 5);
    let third = sec_next(second, entries, 0xf2);
    let (history, head) = served(&[second.clone(), third]);
    alice
        .core
        .device_list_ingest(&places[0].0, places[0].1, &user, &history, &head, NOW + 5)
        .expect("the newer list");
    let mut release =
        |(group, leaf): Place| alice.core.revalidate_pending(&group, leaf, 256).unwrap();
    assert_eq!(release(places[1]), 0, "revoked meanwhile");
    assert_eq!(release(places[0]), 1);
}

/// The cost: a person whose list did not change is judged once, whatever the number of places; one with a new list twice.
#[test]
fn a_person_is_judged_once_and_not_for_each_place() {
    let world = World::new();
    let [_, mut alice] = world.two();
    let user = [0xb2; 16];
    let lists = &world.lists[&0xb2];
    let places = [(0, BOB), (0, BOB2), (1, BOB), (1, BOB2)].map(|(g, d)| world.place(g, d));
    new_way(&mut alice, user, lists, &places);
    let mut changes = |places: &[Place]| {
        let count = |c: &Core| c.probe.lock().unwrap().total_changes();
        let before = count(&alice);
        assert!(
            new_way(&mut alice, user, lists, places)
                .iter()
                .all(Result::is_ok)
        );
        count(&alice) - before
    };
    let one = changes(&places[..1]);
    let all = changes(&places);
    assert!(
        all <= one + 1,
        "{all} rows written for four places, {one} for one"
    );
}

/// One step of [`compare`]: what happens to the store before a pass, and which of a person's lists the pass is served.
struct Step<'a> {
    what: &'a str,
    before: &'a dyn Fn(&mut Core),
    lists: fn(&[DeviceList]) -> &[DeviceList],
}

fn all(lists: &[DeviceList]) -> &[DeviceList] {
    lists
}

/// Both ways through `steps` on two copies: the same answers and the same store after each. Answers what each step's places
/// were told.
fn compare(world: &World, steps: &[Step<'_>]) -> Vec<BTreeSet<&'static str>> {
    let mut told = vec![BTreeSet::new(); steps.len()];
    for turn in [0, 3] {
        let [mut old, mut new] = world.two();
        for (step, told) in steps.iter().zip(&mut told) {
            (step.before)(&mut old);
            (step.before)(&mut new);
            for (user, places) in &pending(&old) {
                let lists = (step.lists)(&world.lists[&user[0]]);
                let mut places = places.clone();
                let by = turn % places.len();
                places.rotate_left(by);
                let was = old_way(&mut old, *user, lists, &places);
                let is = new_way(&mut new, *user, lists, &places);
                assert_eq!(was, is, "{}, turn {turn}, person {:x}", step.what, user[0]);
                told.extend(is.into_iter().map(|o| o.err().unwrap_or("ok")));
            }
            assert_same(&old, &new, &format!("{}, turn {turn}", step.what));
        }
    }
    told
}

fn sql(core: &Core, sql: &str, values: &[&dyn rusqlite::ToSql]) -> usize {
    core.probe.lock().unwrap().execute(sql, values).expect(sql)
}

/// The instance serves the first list after the second one was accepted: refused for every place, and nothing changes.
#[test]
fn an_older_list_after_a_newer_one_ends_the_same_both_ways() {
    let world = World::new();
    let told = compare(
        &world,
        &[
            Step {
                what: "the newest",
                before: &|_| {},
                lists: all,
            },
            Step {
                what: "an older one",
                before: &|_| {},
                lists: |l| &l[..1],
            },
            Step {
                what: "the newest again",
                before: &|_| {},
                lists: all,
            },
        ],
    );
    assert!(told[1].contains("E_DEVICE_LIST_STALE"));
    assert!(told[2].contains("ok"));
}

/// The instance names Cato's account a Bot, which his credential denies, and Bob's a person; for the others it named none, and
/// this device has seen that it names them.
#[test]
fn an_attested_kind_ends_the_same_both_ways() {
    let world = World::new();
    let attest = |core: &mut Core| {
        for (user, kind) in [(0xb2, 0), (0xc3, 1)] {
            let user = [user; 16];
            core.core
                .account_kind_ingest(&user, &account_kind_attestation(&user, kind))
                .expect("attested");
        }
    };
    let told = compare(
        &world,
        &[
            Step {
                what: "attested before",
                before: &attest,
                lists: all,
            },
            Step {
                what: "a second pass",
                before: &|_| {},
                lists: all,
            },
        ],
    );
    assert!(told[0].contains("E_CREDENTIAL") && told[0].contains("ok"));
    let told = compare(
        &world,
        &[
            Step {
                what: "not attested",
                before: &|_| {},
                lists: all,
            },
            Step {
                what: "attested after",
                before: &attest,
                lists: all,
            },
        ],
    );
    assert!(told[1].contains("E_CREDENTIAL") && told[1].contains("ok"));
}

/// Dara's rows from the device that her new list no longer names, as a restore stored them, in both groups.
fn restored_rows(core: &mut Core) {
    let changed = sql(
        core,
        "UPDATE app_messages SET status=0,reason='',sender_sig_key=NULL,sender_user=?1,body='restored',provenance=1 \
         WHERE sender_device IN (?2, ?3)",
        &[
            &[0xd3_u8; 16].as_slice(),
            &[DARA; 16].as_slice(),
            &[DARA2; 16].as_slice(),
        ],
    );
    assert_eq!(changed, 4);
    let gone = "UPDATE app_messages SET provenance=1 WHERE sender_device=?1 AND body='old'";
    assert_eq!(sql(core, gone, &[&[GONE; 16].as_slice()]), 1);
    let mark = "INSERT OR REPLACE INTO app_meta(k,v) VALUES('archive_restored',x'01')";
    sql(core, mark, &[]);
}

/// Another device of Alice's compared safety numbers with Dara, and account sync brought its word.
fn synced_verification(core: &mut Core, key: [u8; 32]) {
    let mut value = key.to_vec();
    value.push(1);
    let put = "INSERT OR REPLACE INTO app_sync_keys(kind,key,hlc_wall_ms,hlc_counter,value,local) VALUES(7,?1,?2,0,?3,0)";
    let at = (NOW as i64 + 9) * 1000;
    sql(core, put, &[&[0xd3_u8; 16].as_slice(), &at, &value]);
}

fn rows_shown(core: &Core, device: u8) -> i64 {
    let count = "SELECT COUNT(*) FROM app_messages WHERE sender_device=?1 AND status=0";
    let db = core.probe.lock().unwrap();
    db.query_row(count, [[device; 16].as_slice()], |r| r.get(0))
        .unwrap()
}

/// The key Dara's second device brought, which a pass leaves to be confirmed.
fn daras_new_key(world: &World) -> [u8; 32] {
    let [_, mut core] = world.two();
    for (user, places) in &pending(&core) {
        new_way(&mut core, *user, &world.lists[&user[0]], places);
    }
    let db = core.probe.lock().unwrap();
    let query = "SELECT changed_umk FROM app_trust_pins WHERE user_id=?1";
    db.query_row(query, [[0xd3_u8; 16].as_slice()], |r| r.get(0))
        .expect("a key change that waits")
}

#[test]
fn restored_rows_and_a_synced_verification_end_the_same_both_ways() {
    let world = World::new();
    let key = daras_new_key(&world);
    let known_before = |core: &mut Core| {
        restored_rows(core);
        synced_verification(core, key);
    };
    compare(
        &world,
        &[
            Step {
                what: "restored",
                before: &restored_rows,
                lists: all,
            },
            Step {
                what: "restored, once more",
                before: &|_| {},
                lists: all,
            },
        ],
    );
    compare(
        &world,
        &[Step {
            what: "verified before",
            before: &known_before,
            lists: all,
        }],
    );
    // The verification comes when the list is known already and the key change waits.
    let verified = |core: &mut Core| synced_verification(core, key);
    compare(
        &world,
        &[
            Step {
                what: "restored",
                before: &restored_rows,
                lists: all,
            },
            Step {
                what: "verified after",
                before: &verified,
                lists: all,
            },
        ],
    );
}

/// Review M3: a list under a key change that nobody confirmed takes nothing back. Once another device's word confirms the
/// key, the list is that person's own: restored rows of a device it does not name go then, not at the next connection. Also
/// when the person has one place only, so that no later place could do it.
#[test]
fn a_synced_verification_takes_restored_rows_back_at_once() {
    let world = World::new();
    let key = daras_new_key(&world);
    let [_, mut alice] = world.two();
    restored_rows(&mut alice);
    let user = [0xd3; 16];
    let place = [world.place(0, DARA2)];
    let lists = &world.lists[&0xd3];
    new_way(&mut alice, user, lists, &place);
    assert_eq!(rows_shown(&alice, DARA), 2, "the key is not confirmed");
    synced_verification(&mut alice, key);
    new_way(&mut alice, user, lists, &place);
    assert_eq!(rows_shown(&alice, DARA), 0);
    assert_eq!(rows_shown(&alice, DARA2), 2, "of a device the list names");
}

/// Review I1: a person whose devices speak under two keys of one signing key costs an ingest for each place. One call makes
/// at most two, so that others get the store in between; every place is judged in the end, as before.
#[test]
fn one_call_judges_two_keys_in_turn_for_two_places_only() {
    let world = World::new();
    let [mut old, mut new] = world.two();
    let user = [0xe5; 16];
    let lists = &world.lists[&0xe5];
    let of = [(0, EVE), (0, EVE2), (1, EVE), (1, EVE2)].map(|(g, d)| world.place(g, d));
    let places: Vec<Place> = of.iter().copied().cycle().take(12).collect();
    let was = old_way(&mut old, user, lists, &places);
    let (history, head) = served(&lists[known(&new, user, lists)..]);
    let by_call = calls(&mut new, &user, &places, history, &head);
    assert!(by_call.iter().all(|c| c.len() <= 2), "{by_call:?}");
    assert_eq!(by_call.concat(), was);
    for ((group, leaf), answer) in places.iter().zip(&was) {
        if answer.is_ok() {
            new.core.revalidate_pending(group, *leaf, 256).unwrap();
        }
    }
    assert_same(&old, &new, "after it");
    // Anybody else is done in one call.
    let lists = &world.lists[&0xc3];
    let (history, head) = served(&lists[known(&new, [0xc3; 16], lists)..]);
    let places = [0, 1, 0, 1, 0, 1].map(|g| world.place(g, CATO));
    let by_call = calls(&mut new, &[0xc3; 16], &places, history, &head);
    assert_eq!(by_call.len(), 1);
}

/// All places of a person are judged before the first of them is released. Somebody met for the first time shows two keys in
/// one group: the first place alone would have opened its rows, but the second one brought the doubt, so they stay held.
#[test]
fn a_place_is_released_by_what_the_later_ones_brought() {
    let mut world = World::new();
    let (finn, finn2) = (0xf5_u8, 0xf6_u8);
    let first = RawPeer::new_with_keys(0xf4, finn, 0xf4, 0x34);
    let second = RawPeer::new_with_keys(0xf4, finn2, 0xf7, 0x34);
    let v1 = first_list(&first);
    let entries = vec![v1.unsigned.entries[0].clone(), sec_entry(&second)];
    let lists = [v1.clone(), sec_next(&v1, entries, 0x34)];
    for peer in [first, second] {
        world.join(0, peer.device[0], peer);
    }
    for device in [finn, finn2] {
        let peer = world.peers.get_mut(&(0, device)).unwrap();
        peer.send(&mut world.relays[0], "hello from finn");
    }
    world.alice.sync(&world.relays[0]);
    let places = [world.place(0, finn), world.place(0, finn2)];
    let [mut alone, mut both] = world.two();
    new_way(&mut alone, [0xf4; 16], &lists, &places[..1]);
    assert_eq!(rows_shown(&alone, finn), 1, "nothing in doubt");
    let told = new_way(&mut both, [0xf4; 16], &lists, &places);
    assert_eq!(told[0], Ok(2));
    assert_eq!(rows_shown(&both, finn), 0, "held");
    assert_eq!(rows_shown(&both, finn2), 0, "held");
}

/// The cost of a whole pass: the groups are read together once, and not for each person.
#[test]
fn a_pass_goes_through_the_groups_once() {
    let world = World::new();
    let [_, mut alice] = world.two();
    let before = alice.core.leaf_walks();
    for (user, places) in pending(&alice) {
        new_way(&mut alice, user, &world.lists[&user[0]], &places);
    }
    assert_eq!(alice.core.leaf_walks() - before, 1);
}

/// The trees change while the pass runs: after Cato's turn a device of Bob's that no list names joins, and another one is
/// removed. Bob's turn, with the places listed before, judges the leaves that are there now: the same as the old way.
#[test]
fn a_tree_that_changes_during_the_pass_counts_for_the_people_after_it() {
    const LATE: u8 = 0xba;
    let mut world = World::new();
    let [mut old, mut new] = world.two();
    let (cato, bob) = ([0xc3; 16], [0xb2; 16]);
    let of = |core: &Core, user| {
        pending(core)
            .into_iter()
            .find(|(u, _)| *u == user)
            .unwrap()
            .1
    };
    let (catos, bobs) = (of(&old, cato), of(&old, bob));
    old_way(&mut old, cato, &world.lists[&0xc3], &catos);
    new_way(&mut new, cato, &world.lists[&0xc3], &catos);
    world.join(1, LATE, RawPeer::new_with_keys(0xb2, LATE, 0xb2, 0xf2));
    let removed = world.place(1, BOB2);
    let peer = world.peers.get_mut(&(1, BOB)).unwrap();
    peer.remove(&mut world.relays[1], &world.instance, [BOB2; 16]);
    let late = world.place(1, LATE);
    for core in [&mut old, &mut new] {
        core.sync(&world.relays[1]);
    }
    let lists = &world.lists[&0xb2];
    let was = old_way(&mut old, bob, lists, &bobs);
    assert_eq!(was, new_way(&mut new, bob, lists, &bobs));
    let at = bobs.iter().position(|p| *p == removed).unwrap();
    assert_eq!(was[at], Err("E_DEVICE_LIST_STALE"), "nobody is there");
    // Each copy took the commit itself, and what OpenMLS stores of a group is not the same byte for byte then.
    let judgement = |core: &Core| {
        let mut all = dump(core);
        assert!(all.remove("openmls_group_data").is_some());
        all
    };
    for (table, rows) in judgement(&old) {
        assert_eq!(judgement(&new)[&table], rows, "{table}");
    }
    let judged = dump(&new).remove("app_quarantine").unwrap();
    let device = format!("{:?}", rusqlite::types::ValueRef::Blob(&[LATE; 16]));
    assert!(
        judged.iter().any(|row| row.contains(&device)),
        "{late:?} is judged"
    );
}

/// A group this device is put out of while the pass runs is not judged any more: a list that then revokes a device says
/// nothing in it, as the old way.
#[test]
fn a_group_lost_during_the_pass_is_not_judged() {
    let mut world = World::new();
    let [mut old, mut new] = world.two();
    let bob = [0xb2; 16];
    let (here, there) = (world.place(0, BOB), world.place(1, BOB));
    let lists = world.lists[&0xb2].clone();
    old_way(&mut old, bob, &lists, &[here, there]);
    new_way(&mut new, bob, &lists, &[here, there]);
    for core in [&mut old, &mut new] {
        core.core.group_membership_lost(&OTHER_GROUP).expect("lost");
    }
    let mut entries = lists[1].unsigned.entries.clone();
    entries[1].revoked_at = Some(NOW + 5);
    let third = sec_next(&lists[1], entries, 0xf2);
    world.lists.get_mut(&0xb2).unwrap().push(third);
    let lists = &world.lists[&0xb2];
    assert_eq!(old_way(&mut old, bob, lists, &[here]), [Ok(3)]);
    assert_eq!(new_way(&mut new, bob, lists, &[here]), [Ok(3)]);
    assert_same(&old, &new, "after it");
    let judged = dump(&new).remove("app_quarantine").unwrap();
    let revoked = |group: [u8; 16]| {
        let group = format!("{:?}", rusqlite::types::ValueRef::Blob(&group));
        let device = format!("{:?}", rusqlite::types::ValueRef::Blob(&[BOB2; 16]));
        judged
            .iter()
            .any(|row| row.contains(&group) && row.contains(&device))
    };
    assert!(revoked(GROUP) && !revoked(OTHER_GROUP));
}

/// Bob's list v2 revokes `GONE` while one of the groups that device is in does not load. The ingest cannot judge it there,
/// and what could not be read is unknown, never empty: the group blocks as one whose lists are not known, and once it
/// loads again its leaves are judged by the send gate itself, across a restart, until an audit has written the
/// verdicts down.
#[test]
fn a_device_revoked_while_its_group_did_not_load_is_refused_when_it_does() {
    let world = World::new();
    let [mut core, _] = world.two();
    let id: Vec<u8> = OTHER_GROUP.iter().flat_map(|b| [0x18, *b]).collect();
    let state = "data_type = 'group_state' AND instr(group_id, ?1) > 0";
    let of_group = |core: &Core, sql: &str| -> i64 {
        let db = core.probe.lock().unwrap();
        db.query_row(sql, [OTHER_GROUP.as_slice()], |r| r.get(0))
            .unwrap()
    };
    let marks = "SELECT count(*) FROM app_unjudged_groups WHERE group_id=?1";
    let verdicts =
        "SELECT count(*) FROM app_quarantine WHERE group_id=?1 AND code='E_DEVICE_REVOKED'";
    let block = |core: &Core| core.core.send_block_code(&OTHER_GROUP).unwrap();
    // The other keys of those Alice knows are refused there from the start: none of this test's verdicts.
    let forget = "DELETE FROM app_quarantine WHERE group_id=?1";
    let forgotten = core
        .probe
        .lock()
        .unwrap()
        .execute(forget, [OTHER_GROUP.as_slice()]);
    assert!(forgotten.unwrap() > 0);
    assert_eq!(block(&core), None, "nobody there is judged yet");

    let kept: Vec<u8> = {
        let db = core.probe.lock().unwrap();
        let read = format!("SELECT group_data FROM openmls_group_data WHERE {state}");
        let kept = db.query_row(&read, [&id], |r| r.get(0)).unwrap();
        let broken = format!("UPDATE openmls_group_data SET group_data=x'00' WHERE {state}");
        assert_eq!(db.execute(&broken, [&id]).unwrap(), 1);
        kept
    };
    core.core.unload();
    let (user, place) = ([0xb2; 16], world.place(0, BOB));
    let (history, head) = served(&world.lists[&0xb2]);
    core.core
        .device_list_ingest(&place.0, place.1, &user, &history, &head, NOW)
        .expect("the list is judged in the group that loads");
    assert_eq!(of_group(&core, marks), 1);
    assert_eq!(block(&core), Some("E_DEVICE_LIST_STALE"));

    let mended = format!("UPDATE openmls_group_data SET group_data=?2 WHERE {state}");
    let changed = core
        .probe
        .lock()
        .unwrap()
        .execute(&mended, rusqlite::params![id, kept]);
    assert_eq!(changed.unwrap(), 1);
    let mut core = core.reopen();
    assert_eq!(of_group(&core, verdicts), 0, "no verdict is written yet");
    assert_eq!(block(&core), Some("E_DEVICE_REVOKED"));

    // The next ingest of anybody goes through the groups and audits this one.
    let place = world.place(0, CATO);
    let (history, head) = served(&world.lists[&0xc3]);
    core.core
        .device_list_ingest(&place.0, place.1, &[0xc3; 16], &history, &head, NOW)
        .expect("Cato's list");
    assert_eq!((of_group(&core, marks), of_group(&core, verdicts)), (0, 1));
    assert_eq!(block(&core), Some("E_DEVICE_REVOKED"));
}
