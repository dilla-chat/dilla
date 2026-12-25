//! The store spike (a) is measured on: 50 groups and 100,000 messages, taken in as a client takes them.
//!
//! The senders and the other members are dilla-core's test fixtures and live in memory. The store under test is a file:
//! every message in it was encrypted by a sender and decrypted through `group_apply`. The key and the bodies are
//! throwaway; still, nothing here prints a key, an id or a body.

pub mod measure;

#[path = "../../../../../core/dilla-core/tests/client_support/mod.rs"]
mod support;

use dilla_core::cbor::decode_strict;
use dilla_core::client::ClientCore;
use dilla_core::envelope::{Envelope, EnvelopeType};
use dilla_core::ids::MsgId;
use dilla_core::mls::{ConnHandle, DillaGroup, DillaProvider};
use m0_core_ffi::{HeaderMode, LockMode, M0Core, open_connection};
use openmls::prelude::GroupId;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use support::{
    COMMUNITY, Core, INSTANCE, INSTANCE_SIGNER_PUB, Instance, NOW, RawPeer, Relay, dm_binding,
    fold_envelope, ingest_list_body, text_binding,
};

/// Rows in one catch-up answer, as the server pages them.
const APPLY_PAGE: usize = 256;
/// A group's state once it is joined (`STATE_ACTIVE`).
const ACTIVE: u64 = 2;
const OWN_USER: u8 = 250;
const CHANNELS: u8 = 29;
const DMS: u8 = 20;
const BIG_MEMBERS: usize = 200;
const CHANNEL_MEMBERS: usize = 20;
const SENDERS: usize = 8;
/// One message in 20 gets a reaction and one in 50 an edit: 5,000 and 2,000 of 100,000.
const REACTION_EVERY: u64 = 20;
const EDIT_EVERY: u64 = 50;

/// Messages for each group. The groups and their members are the same in every plan.
pub struct Plan {
    big: usize,
    channel: usize,
    /// The first `dms_with_one_less` direct messages hold `dm - 1`.
    dm: usize,
    dms_with_one_less: u8,
}

impl Plan {
    pub const FULL: Self = Self {
        big: 10_000,
        channel: 2_800,
        dm: 440,
        dms_with_one_less: 0,
    };
    /// 1 % of the messages, for tests.
    pub const SMALL: Self = Self {
        big: 100,
        channel: 28,
        dm: 5,
        dms_with_one_less: 12,
    };

    /// The shape the finished store must have.
    pub fn shape(&self) -> Shape {
        let dms = usize::from(DMS) * self.dm - usize::from(self.dms_with_one_less);
        Shape {
            groups: usize::from(1 + CHANNELS + DMS),
            messages: (self.big + usize::from(CHANNELS) * self.channel + dms) as u64,
            big_messages: self.big as u64,
            big_members: BIG_MEMBERS,
            server_channels: usize::from(1 + CHANNELS),
            dms: usize::from(DMS),
            median_members: CHANNEL_MEMBERS,
        }
    }
}

/// What a finished store holds. "Big" is the group with the most members.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shape {
    pub groups: usize,
    /// Messages alone, without reactions and edits.
    pub messages: u64,
    pub big_messages: u64,
    pub big_members: usize,
    pub server_channels: usize,
    pub dms: usize,
    pub median_members: usize,
}

/// A line for each count that is not as wanted. For printing, not for an assertion: once the binding has been called, its
/// panic hook swallows what an assertion would say.
pub fn wrong_counts(found: &Shape, wanted: &Shape) -> Vec<String> {
    // Named one by one, so that a new count cannot be forgotten here.
    let counts = |shape: &Shape| {
        let &Shape {
            groups,
            messages,
            big_messages,
            big_members,
            server_channels,
            dms,
            median_members,
        } = shape;
        [
            ("groups", groups as u64),
            ("messages", messages),
            ("big_messages", big_messages),
            ("big_members", big_members as u64),
            ("server_channels", server_channels as u64),
            ("dms", dms as u64),
            ("median_members", median_members as u64),
        ]
    };
    counts(found)
        .into_iter()
        .zip(counts(wanted))
        .filter_map(|((name, found), (_, wanted))| wrong_count(name, found, wanted))
        .collect()
}

/// `None` when the count is as wanted.
pub fn wrong_count(name: &str, found: u64, wanted: u64) -> Option<String> {
    let by = found.wrapping_sub(wanted) as i64;
    (by != 0).then(|| format!("{name}: {found}, wanted {wanted} ({by:+})"))
}

/// Where a seeded store is and what opens it.
pub struct Store {
    dir: PathBuf,
    key: [u8; 32],
    salt: [u8; 16],
    big_group: [u8; 16],
}

impl Store {
    pub fn path(&self) -> PathBuf {
        self.dir.join("store.db")
    }

    fn path_text(&self) -> String {
        self.path().to_str().expect("a path in UTF-8").to_owned()
    }

    /// Opens the store as a phone does.
    pub fn open(&self, lock: LockMode) -> Arc<M0Core> {
        M0Core::open(
            self.path_text(),
            self.key.to_vec(),
            Some(self.salt.to_vec()),
            HeaderMode::Readable,
            lock,
        )
        .expect("open the store")
    }

    /// A bare connection, to count with.
    pub fn connect(&self) -> ConnHandle {
        open_connection(
            &self.path_text(),
            &self.key,
            Some(&self.salt),
            HeaderMode::Readable,
        )
        .expect("connect to the store")
    }

    /// Writes `store.json`, which holds the key: for this user only.
    pub fn write_info(&self, shape: &Shape) {
        let (reactions, edits) = folds_of(&self.connect());
        let info = json!({
            "key": hex(&self.key),
            "salt": hex(&self.salt),
            "big_group": hex(&self.big_group),
            "counts": {
                "groups": shape.groups,
                "messages": shape.messages,
                "big_messages": shape.big_messages,
                "big_members": shape.big_members,
                "server_channels": shape.server_channels,
                "dms": shape.dms,
                "median_members": shape.median_members,
                "reactions": reactions,
                "edits": edits,
            },
        });
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(self.dir.join("store.json"))
            .expect("make store.json");
        writeln!(file, "{info:#}").expect("write store.json");
    }

    /// A store that is finished: only then does `store.json` exist. Answers its counts too.
    pub fn read(dir: &Path) -> Result<(Self, Value), &'static str> {
        let text = std::fs::read_to_string(dir.join("store.json")).map_err(|_| "E_NO_STORE")?;
        let info: Value = serde_json::from_str(&text).map_err(|_| "E_STORE_JSON")?;
        let store = Self {
            dir: dir.to_owned(),
            key: unhex(&info["key"]).ok_or("E_STORE_JSON")?,
            salt: unhex(&info["salt"]).ok_or("E_STORE_JSON")?,
            big_group: unhex(&info["big_group"]).ok_or("E_STORE_JSON")?,
        };
        Ok((store, info["counts"].clone()))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex<const N: usize>(value: &Value) -> Option<[u8; N]> {
    let text = value.as_str().filter(|t| t.is_ascii())?;
    let bytes: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    bytes.try_into().ok()
}

/// SplitMix64: the same bodies and message ids at every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[(self.next() % from.len() as u64) as usize]
    }

    fn msg_id(&mut self) -> [u8; 16] {
        let mut id = [0; 16];
        id[..8].copy_from_slice(&self.next().to_be_bytes());
        id[8..].copy_from_slice(&self.next().to_be_bytes());
        id
    }

    /// 20 to 400 characters of words, some with letters outside ASCII.
    fn body(&mut self) -> String {
        const WORDS: [&str; 24] = [
            "the", "server", "is", "back", "after", "lunch", "i", "think", "we", "should", "move",
            "it", "på", "fredag", "kväll", "så", "när", "alla", "release", "notes", "✅",
            "meeting", "again", "tomorrow",
        ];
        let length = 20 + (self.next() % 381) as usize;
        let mut words = String::new();
        while words.chars().count() < length {
            words.push_str(self.pick(&WORDS));
            words.push(' ');
        }
        // The last character is never a space, so the length stands whatever trims it.
        let mut body: String = words.chars().take(length - 1).collect();
        body.push('.');
        body
    }
}

/// Everyone the store talks to, and what is counted across groups.
struct Seeder {
    core: Core,
    instance: Instance,
    /// One device each, with the ids 1 to 199.
    peers: Vec<RawPeer>,
    rng: Rng,
    /// Messages sent so far, in all groups.
    sent: u64,
}

/// Makes a new folder with a store of `plan`'s messages in it. `store.json` is left to the caller, who first checks
/// the shape. Panics when anything goes wrong; what is there then is no store.
pub fn seed(dir: &Path, plan: &Plan) -> Store {
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(dir)
        .expect("a new folder for the store");
    let store = Store {
        dir: dir.to_owned(),
        key: random(),
        salt: random(),
        big_group: group_id(1, 0),
    };
    let conn = store.connect();
    // Seeding again is cheaper than a sync for each of 100,000 rows.
    execute(&conn, "PRAGMA synchronous = OFF");

    let mut seeder = Seeder {
        core: signed_up(Arc::clone(&conn)),
        instance: Instance::generate(),
        peers: (1..BIG_MEMBERS as u8).map(|n| RawPeer::new(n, n)).collect(),
        rng: Rng(0x6d30_5eed),
        sent: 0,
    };
    let all: Vec<usize> = (0..BIG_MEMBERS - 1).collect();
    seeder.group(store.big_group, Some(COMMUNITY), &all, plan.big);
    for n in 0..CHANNELS {
        // Another part of the 199 for each channel, so that members are shared as in a real server.
        let others: Vec<usize> = (0..CHANNEL_MEMBERS - 1)
            .map(|k| (usize::from(n) * 7 + k) % all.len())
            .collect();
        seeder.group(group_id(2, n), Some(COMMUNITY), &others, plan.channel);
    }
    for n in 0..DMS {
        let messages = plan.dm - usize::from(n < plan.dms_with_one_less);
        seeder.group(group_id(3, n), None, &[usize::from(n)], messages);
    }

    drop(seeder);
    execute(&conn, "PRAGMA synchronous = FULL");
    let busy: bool = conn
        .lock()
        .expect("the connection")
        .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))
        .expect("checkpoint");
    assert!(!busy, "the checkpoint was not whole");
    drop(conn);
    // Pages written before durability came back may still be on their way to the disk.
    sync(&store.path());
    store
}

/// Opens and closes the file, so only while this process has no connection to it: closing drops SQLite's locks.
fn sync(path: &Path) {
    std::fs::File::open(path)
        .and_then(|f| f.sync_all())
        .expect("sync the store");
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .expect("random bytes");
    bytes
}

/// `kind` is 1 for the big channel, 2 for a channel and 3 for a direct message.
fn group_id(kind: u8, n: u8) -> [u8; 16] {
    let mut id = [0x40 + kind; 16];
    id[15] = n;
    id
}

fn execute(conn: &ConnHandle, sql: &str) {
    conn.lock()
        .expect("the connection")
        .execute_batch(sql)
        .expect("a pragma");
}

/// The fixtures' `ready_core`, over the store's file.
fn signed_up(conn: ConnHandle) -> Core {
    let mut core = ClientCore::open(Arc::clone(&conn)).expect("open");
    let user = [OWN_USER; 16];
    core.signup_begin(&INSTANCE).expect("signup_begin");
    core.signup_complete(&user, "owner", NOW, &INSTANCE_SIGNER_PUB)
        .expect("signup_complete");
    let identity = core.identity().expect("identity");
    let device = decode_strict(&identity, |d| {
        d.array(6)?;
        d.skip()?;
        d.skip()?;
        d.skip()?;
        let device = d.bytes_exact::<16>()?;
        d.skip()?;
        d.skip()?;
        Ok(device)
    })
    .expect("a device id after sign-up");
    Core {
        core,
        probe: conn,
        user,
        device,
    }
}

impl Seeder {
    /// One group of the store's owner and `others` (places in `peers`), with its messages.
    fn group(
        &mut self,
        id: [u8; 16],
        community: Option<[u8; 16]>,
        others: &[usize],
        messages: usize,
    ) {
        let mut channel = id;
        channel[0] = 0x33;
        let binding = match community {
            Some(_) => text_binding(channel),
            None => dm_binding(channel),
        };
        let mut relay = Relay::new(id);
        let (senders, quiet) = others.split_at(others.len().min(SENDERS));
        let creator = senders[0];
        self.peers[creator].create_as(&mut relay, &self.instance, &binding);
        if !quiet.is_empty() {
            let packages: Vec<Vec<u8>> =
                quiet.iter().map(|p| self.peers[*p].key_package()).collect();
            let packages: Vec<&[u8]> = packages.iter().map(Vec::as_slice).collect();
            self.peers[creator].add(&mut relay, &packages);
        }
        for (joined, sender) in senders.iter().enumerate().skip(1) {
            let seq = self.peers[*sender].join_external_as(&mut relay, &binding);
            for earlier in &senders[..joined] {
                self.peers[*earlier].apply_commit(&relay, seq);
            }
        }
        self.core
            .join_external_in(&mut relay, community.as_ref(), &channel);
        for sender in senders {
            self.peers[*sender].apply_commit(&relay, relay.through());
        }
        // Before the first message, or its row waits as unverified.
        for other in others {
            let peer = &self.peers[*other];
            let list = peer.device_list_body();
            ingest_list_body(&mut self.core, &relay, peer.user, peer.device, &list);
        }
        for n in 0..messages {
            let author = senders[n % senders.len()];
            let msg_id = self.rng.msg_id();
            let body = self.rng.body();
            self.send(
                &mut relay,
                author,
                msg_id,
                EnvelopeType::Message,
                None,
                &body,
            );
            self.sent += 1;
            if self.sent.is_multiple_of(REACTION_EVERY) {
                let reactor = senders[(n + 1) % senders.len()];
                let emoji = *self.rng.pick(&["👍", "❤️", "😂", "🎉"]);
                let id = self.rng.msg_id();
                let kind = EnvelopeType::ReactionAdd;
                self.send(&mut relay, reactor, id, kind, Some(msg_id), emoji);
            }
            if self.sent.is_multiple_of(EDIT_EVERY) {
                let (id, body) = (self.rng.msg_id(), self.rng.body());
                let kind = EnvelopeType::Edit;
                self.send(&mut relay, author, id, kind, Some(msg_id), &body);
            }
        }
        self.apply(&mut relay);
    }

    fn send(
        &mut self,
        relay: &mut Relay,
        sender: usize,
        msg_id: [u8; 16],
        kind: EnvelopeType,
        target: Option<[u8; 16]>,
        body: &str,
    ) {
        let envelope = Envelope {
            msg_id: MsgId::from_bytes(msg_id),
            ..fold_envelope(msg_id, kind, target, body)
        };
        self.peers[sender].send_envelope(relay, &envelope);
        if relay.messages.len() == APPLY_PAGE {
            self.apply(relay);
        }
    }

    /// Gives the store what the relay holds, as one catch-up answer.
    fn apply(&mut self, relay: &mut Relay) {
        let applied = self.core.sync(relay);
        assert_eq!(applied.state, ACTIVE);
        assert_eq!(applied.next_seq, relay.through() + 1);
        relay.messages.clear();
    }
}

/// Counts the finished store: the groups through `core`, their members by loading each one's MLS state from `conn`,
/// the messages from the rows.
pub fn shape_of(core: &M0Core, conn: &ConnHandle) -> Shape {
    let groups = core.groups().expect("groups");
    let provider = DillaProvider::new(Arc::clone(conn));
    let messages = messages_by_group(conn);
    let mut members: Vec<(usize, u64)> = groups
        .iter()
        .map(|row| {
            assert_eq!(row.state, ACTIVE);
            let group = DillaGroup::load(&provider, &GroupId::from_slice(&row.group_id))
                .expect("load the group")
                .expect("the group is in the store");
            let messages = messages.get(&row.group_id).copied().unwrap_or(0);
            (group.member_count(), messages)
        })
        .collect();
    members.sort_unstable();
    let (big_members, big_messages) = *members.last().expect("a group");
    let of_server = groups.iter().filter(|g| g.community_id.is_some()).count();
    Shape {
        groups: groups.len(),
        messages: messages.values().sum(),
        big_messages,
        big_members,
        server_channels: of_server,
        dms: groups.len() - of_server,
        median_members: members[members.len() / 2].0,
    }
}

fn messages_by_group(conn: &ConnHandle) -> BTreeMap<Vec<u8>, u64> {
    let conn = conn.lock().expect("the connection");
    let mut query = conn
        .prepare("SELECT group_id, COUNT(*) FROM app_messages WHERE type = 0 GROUP BY group_id")
        .expect("count the messages");
    query
        .query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64)))
        .and_then(Iterator::collect)
        .expect("count the messages")
}

/// The reactions and the edited messages that show in the finished store.
pub fn folds_of(conn: &ConnHandle) -> (u64, u64) {
    let conn = conn.lock().expect("the connection");
    let count = |sql: &str| {
        conn.query_row(sql, [], |r| r.get::<_, i64>(0))
            .expect("count the folds") as u64
    };
    (
        count("SELECT COUNT(*) FROM app_reactions"),
        count("SELECT COUNT(*) FROM app_messages WHERE type = 0 AND edit_seq > 0"),
    )
}

/// Rows of every timeline that are not shown messages: undecrypted, unverified or deleted.
pub fn rows_with_status_other_than_shown(core: &M0Core) -> usize {
    const PAGE: u32 = 200;
    let mut others = 0;
    for group in core.groups().expect("groups") {
        let mut before = 0;
        loop {
            let rows = core
                .timeline(group.group_id.clone(), before, PAGE)
                .expect("timeline");
            others += rows.iter().filter(|r| r.status != 0).count();
            if rows.len() < PAGE as usize {
                break;
            }
            before = rows[0].seq;
        }
    }
    others
}
