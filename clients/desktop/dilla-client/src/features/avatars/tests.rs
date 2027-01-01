//! The pictures' runtime over a fake of [`Ports`]: the fetch plan, the bad and backoff rules, the stale-reference
//! cleanup, the offline refusal, delivery to every place, the answer delay, the op 54 debounce and the logging rule.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use dilla_core::assets::{MAX_PICTURE_STORED, OwnerRef, Part, PictureMeta, PictureMime};
use dilla_core::client::AvatarSend;

use super::cache::{Cached, ImageCache};
use super::fetch::*;
use super::image::{Crop, PictureRefused, Processed};
use super::runtime::*;
use super::{AvatarError, AvatarTarget, FetchPriority};
use crate::gateway::frames::Value;
use crate::state::avatars::{AvatarState, OwnPicture, PictureRef};
use crate::state::{CommunityId, UserId, hex};
use crate::sync::api::ApiError;

const ME: UserId = UserId([0x3e; 16]);
const ALICE: UserId = UserId([0xa1; 16]);
const BOB: UserId = UserId([0xb0; 16]);
const CAROL: UserId = UserId([0xc4; 16]);
const C1: CommunityId = CommunityId([0x51; 16]);
const C2: CommunityId = CommunityId([0x52; 16]);
const D1: [u8; 16] = [0xd1; 16];
const D2: [u8; 16] = [0xd2; 16];
const NEW: [u8; 32] = [0x77; 32];
const OLD: [u8; 32] = [0x01; 32];
const LIVE: [u8; 32] = [0x11; 32];
const STALE: [u8; 32] = [0x22; 32];
const B1: [u8; 32] = [0xb1; 32];
const B2: [u8; 32] = [0xb2; 32];

fn api(status: u16, code: &str) -> ApiError {
    ApiError::local(status, code, "")
}

fn name(blob: &[u8; 32]) -> &'static str {
    match *blob {
        NEW => "new",
        OLD => "old",
        LIVE => "live",
        STALE => "stale",
        B1 => "b1",
        B2 => "b2",
        _ => "?",
    }
}

fn place(p: &[u8; 16]) -> &'static str {
    match *p {
        x if x == C1.0 => "c1",
        x if x == C2.0 => "c2",
        D1 => "d1",
        D2 => "d2",
        _ => "?",
    }
}

fn r(blob: [u8; 32], confirmed_ts: u64, created_ts: u64) -> OwnerRef {
    OwnerRef {
        blob_id: blob,
        confirmed_ts,
        created_ts,
    }
}

fn list_of(refs: &[OwnerRef]) -> Vec<u8> {
    Value::Array(
        refs.iter()
            .map(|r| {
                Value::Array(vec![
                    Value::Bytes(r.blob_id.to_vec()),
                    Value::Uint(r.confirmed_ts),
                    Value::Uint(r.created_ts),
                ])
            })
            .collect(),
    )
    .encode()
}

fn still_meta(len: u32) -> PictureMeta {
    PictureMeta {
        mime: PictureMime::Png,
        animated: false,
        width: 8,
        height: 8,
        main: Part { offset: 0, len },
        still: None,
    }
}

/// An 8 x 8 PNG of one colour.
fn png() -> Vec<u8> {
    let img = ::image::RgbaImage::from_pixel(8, 8, ::image::Rgba([10, 200, 30, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, ::image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A record the core would hold, as `picture_of` answers it.
#[derive(Clone)]
struct FakeRecord {
    blob: [u8; 32],
    key: [u8; 32],
    nonce: [u8; 12],
    size: u64,
    meta: PictureMeta,
}

/// A place noted delivered, with the blob it was given (`None` a removal).
type Delivered = ([u8; 16], Option<[u8; 32]>);

/// The fake of everything beyond the runtime: the instance's own reference list of this account (`refs`), scripted
/// `PUT` answers, the core's records, the places and what is owed, and a log of every call that changes something.
struct Fake {
    online: AtomicBool,
    cache: ImageCache,
    state: Mutex<AvatarState>,
    log: Mutex<Vec<String>>,
    processed: AtomicUsize,
    puts: Mutex<VecDeque<Result<(), ApiError>>>,
    refs: Mutex<Vec<OwnerRef>>,
    others: Mutex<HashMap<UserId, Vec<OwnerRef>>>,
    list_reads: Mutex<HashMap<UserId, usize>>,
    records: Mutex<HashMap<AvatarTarget, FakeRecord>>,
    communities: Vec<CommunityId>,
    dms: Vec<[u8; 16]>,
    members: HashMap<CommunityId, Vec<UserId>>,
    owed: Mutex<HashSet<[u8; 16]>>,
    delivered: Mutex<Vec<Delivered>>,
    own: Mutex<Option<[u8; 32]>>,
    recorded: Mutex<Vec<Option<String>>>,
    /// The blobs this device prepared (the core's outbox): `confirmed` knows no other.
    prepared: Mutex<HashSet<[u8; 32]>>,
    /// The outbox rows restored from `avatar.record` (another device's, `confirmed_ts` 0).
    restored: Mutex<HashSet<[u8; 32]>>,
    /// How many of the next own-list reads and `confirmed` calls fail.
    own_list_fails: AtomicUsize,
    confirmed_fails: AtomicUsize,
    /// Set: the next read of another user's list reads the list, then waits until it is notified before it answers
    /// (what it read then is what it answers, as a read on the wire is).
    list_hold: Mutex<Option<Arc<tokio::sync::Notify>>>,
    /// Set: `refs_ingest` of a list that names nothing drops the user's record, as the core does.
    ingest_drops: AtomicBool,
}

impl Fake {
    fn new() -> Self {
        Self {
            online: AtomicBool::new(true),
            cache: ImageCache::memory(),
            state: Mutex::default(),
            log: Mutex::default(),
            processed: AtomicUsize::new(0),
            puts: Mutex::default(),
            refs: Mutex::default(),
            others: Mutex::default(),
            list_reads: Mutex::default(),
            records: Mutex::default(),
            communities: vec![C1, C2],
            dms: vec![D1, D2],
            members: HashMap::from([(C1, vec![ME, ALICE, BOB])]),
            owed: Mutex::default(),
            delivered: Mutex::default(),
            own: Mutex::default(),
            recorded: Mutex::default(),
            prepared: Mutex::default(),
            restored: Mutex::default(),
            own_list_fails: AtomicUsize::new(0),
            confirmed_fails: AtomicUsize::new(0),
            list_hold: Mutex::default(),
            ingest_drops: AtomicBool::new(false),
        }
    }

    /// Takes one of `counter`'s scripted failures, if any are left.
    fn fail(counter: &AtomicUsize) -> bool {
        counter
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok()
    }

    fn note(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }

    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn reads(&self, u: UserId) -> usize {
        self.list_reads
            .lock()
            .unwrap()
            .get(&u)
            .copied()
            .unwrap_or(0)
    }

    fn record(&self, target: AvatarTarget, blob: [u8; 32]) {
        self.records.lock().unwrap().insert(
            target,
            FakeRecord {
                blob,
                key: [9; 32],
                nonce: [8; 12],
                size: 100,
                meta: still_meta(100),
            },
        );
    }
}

#[async_trait::async_trait]
impl Ports for Fake {
    fn me(&self) -> Option<UserId> {
        Some(ME)
    }
    fn online(&self) -> bool {
        self.online.load(Ordering::SeqCst)
    }
    fn cache(&self) -> &ImageCache {
        &self.cache
    }
    fn publish(&self, f: Box<dyn FnOnce(&mut AvatarState) + Send>) {
        f(&mut self.state.lock().unwrap());
    }
    fn spawn(&self, job: Job) {
        tokio::spawn(job);
    }
    fn still_only(&self) -> bool {
        false
    }
    fn communities(&self) -> Vec<CommunityId> {
        self.communities.clone()
    }
    fn shared_communities(&self, user: UserId) -> Vec<CommunityId> {
        self.members
            .iter()
            .filter(|(_, m)| m.contains(&user))
            .map(|(c, _)| *c)
            .collect()
    }
    fn members_of(&self, community: CommunityId) -> Vec<UserId> {
        self.members.get(&community).cloned().unwrap_or_default()
    }
    async fn dm_groups(&self) -> Vec<[u8; 16]> {
        self.dms.clone()
    }
    async fn process(&self, src: Vec<u8>, _: Crop) -> Result<Processed, PictureRefused> {
        self.processed.fetch_add(1, Ordering::SeqCst);
        Ok(Processed {
            meta: still_meta(src.len() as u32),
            plain: src,
        })
    }
    async fn prepare(&self, _: Vec<u8>, _: PictureMeta) -> Result<([u8; 32], Vec<u8>), String> {
        self.prepared.lock().unwrap().insert(NEW);
        Ok((NEW, vec![1, 2, 3]))
    }
    async fn confirmed(&self, blob: [u8; 32], ts: u64) -> Result<(), String> {
        // As the core: only a prepared or this device's confirmed row; a restored one (confirmed_ts 0) is not found.
        if !self.prepared.lock().unwrap().contains(&blob)
            || self.restored.lock().unwrap().contains(&blob)
        {
            self.note(format!("confirmed-unknown:{}", name(&blob)));
            return Err("E_CORE_NOT_FOUND".into());
        }
        if Self::fail(&self.confirmed_fails) {
            self.note("confirmed-failed".into());
            return Err("E_CORE_STORAGE".into());
        }
        self.note(format!("confirmed:{}:{ts}", name(&blob)));
        *self.own.lock().unwrap() = Some(blob);
        // Every place is owed the new record.
        let mut owed = self.owed.lock().unwrap();
        owed.extend(self.communities.iter().map(|c| c.0));
        owed.extend(self.dms.iter().copied());
        Ok(())
    }
    async fn cleared(&self) -> Result<(), String> {
        self.note("cleared".into());
        *self.own.lock().unwrap() = None;
        let mut owed = self.owed.lock().unwrap();
        owed.extend(self.communities.iter().map(|c| c.0));
        owed.extend(self.dms.iter().copied());
        Ok(())
    }
    async fn refs_ingest(&self, user: UserId, list: Vec<u8>) -> Result<(bool, bool), String> {
        if self.ingest_drops.load(Ordering::SeqCst) && list == list_of(&[]) {
            self.records
                .lock()
                .unwrap()
                .remove(&AvatarTarget::User(user));
        }
        Ok((false, false))
    }
    async fn history_ingest(&self, _: UserId) {}
    async fn picture_of(&self, target: AvatarTarget) -> Option<Sealed> {
        let rec = self.records.lock().unwrap().get(&target).cloned()?;
        Some(Sealed {
            blob: rec.blob,
            key: rec.key,
            nonce: rec.nonce,
            size: rec.size,
            meta: rec.meta,
        })
    }
    async fn own_export(&self) -> Option<String> {
        self.own
            .lock()
            .unwrap()
            .map(|b| format!("export:{}", name(&b)))
    }
    async fn own_blob(&self) -> Option<[u8; 32]> {
        *self.own.lock().unwrap()
    }
    async fn own_restore(&self, _: String) -> Result<(), String> {
        Ok(())
    }
    async fn synced_record(&self) -> Option<String> {
        None
    }
    async fn record_setting(&self, value: Option<String>) {
        self.note(format!("record:{value:?}"));
        self.recorded.lock().unwrap().push(value);
    }
    async fn pending_places(&self, places: Vec<[u8; 16]>) -> Vec<[u8; 16]> {
        let owed = self.owed.lock().unwrap();
        places.into_iter().filter(|p| owed.contains(p)).collect()
    }
    async fn delivered(&self, place: [u8; 16], blob: Option<[u8; 32]>) {
        self.owed.lock().unwrap().remove(&place);
        self.delivered.lock().unwrap().push((place, blob));
    }
    async fn take_changes(&self) -> Option<Vec<u8>> {
        None
    }
    async fn send_community(
        &self,
        community: CommunityId,
        send: AvatarSend,
    ) -> Result<bool, String> {
        let what = match &send {
            AvatarSend::Current => "Current".to_owned(),
            AvatarSend::Remove => "Remove".to_owned(),
            AvatarSend::Records(u) => format!("Records{}", u.len()),
            AvatarSend::Request(u) => format!("Request{}", u.len()),
        };
        self.note(format!("post:{}:{what}", place(&community.0)));
        if let AvatarSend::Records(users) = send {
            for u in users {
                self.note(format!("answer:{}", user_name(UserId(u))));
            }
        }
        Ok(true)
    }
    async fn send_dm(&self, group: [u8; 16]) -> Result<bool, String> {
        self.note(format!("dm:{}", place(&group)));
        Ok(true)
    }
    async fn put_avatar(&self, blob: [u8; 32], _: Vec<u8>) -> Result<(), ApiError> {
        self.note("put".into());
        let answer = self.puts.lock().unwrap().pop_front().unwrap_or(Ok(()));
        if answer.is_ok() {
            self.refs.lock().unwrap().push(r(blob, 0, 300));
        }
        answer
    }
    async fn confirm_avatar(&self, blob: [u8; 32]) -> Result<(), ApiError> {
        self.note("confirm".into());
        for r in self.refs.lock().unwrap().iter_mut() {
            if r.blob_id == blob {
                r.confirmed_ts = 400;
            }
        }
        Ok(())
    }
    async fn delete_avatar(&self, blob: [u8; 32]) -> Result<(), ApiError> {
        self.note(format!("delete:{}", name(&blob)));
        self.refs.lock().unwrap().retain(|r| r.blob_id != blob);
        Ok(())
    }
    async fn list_avatar(&self, user: UserId) -> Result<Vec<u8>, ApiError> {
        *self.list_reads.lock().unwrap().entry(user).or_default() += 1;
        if user == ME {
            if Self::fail(&self.own_list_fails) {
                self.note("list-failed".into());
                return Err(api(0, "E_NETWORK"));
            }
            self.note("list".into());
            return Ok(list_of(&self.refs.lock().unwrap()));
        }
        let read = list_of(
            self.others
                .lock()
                .unwrap()
                .get(&user)
                .map(Vec::as_slice)
                .unwrap_or(&[]),
        );
        let hold = self.list_hold.lock().unwrap().take();
        if let Some(hold) = hold {
            hold.notified().await;
        }
        Ok(read)
    }
}

fn user_name(u: UserId) -> &'static str {
    match u {
        ME => "me",
        ALICE => "alice",
        BOB => "bob",
        CAROL => "carol",
        _ => "?",
    }
}

/// Answers whatever it is asked for, counting the gets.
struct Serving {
    gets: AtomicUsize,
    caps: Mutex<Vec<u64>>,
    body: Mutex<Option<Vec<u8>>>,
}

impl Serving {
    fn new(body: Option<Vec<u8>>) -> Self {
        Self {
            gets: AtomicUsize::new(0),
            caps: Mutex::default(),
            body: Mutex::new(body),
        }
    }
    fn gets(&self) -> usize {
        self.gets.load(Ordering::SeqCst)
    }
}

#[async_trait::async_trait]
impl PictureFetch for Serving {
    async fn get(
        &self,
        _: AvatarTarget,
        _: [u8; 32],
        cap: u64,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        self.caps.lock().unwrap().push(cap);
        self.gets.fetch_add(1, Ordering::SeqCst);
        Ok(self.body.lock().unwrap().clone())
    }
}

// ---- the fetch plan ----

fn user(n: u8) -> AvatarTarget {
    AvatarTarget::User(UserId([n; 16]))
}

#[test]
fn fetch_plan_puts_own_first_and_caps_at_four() {
    let mut wants: Vec<(AvatarTarget, FetchPriority, [u8; 32])> = (1..=6)
        .map(|n| (user(n), FetchPriority::Visible, [n; 32]))
        .collect();
    wants.insert(2, (AvatarTarget::User(ME), FetchPriority::Own, [0xee; 32]));
    let none = HashSet::new();
    let now = Instant::now();
    let plan = fetch_plan(&wants, &none, &none, &none, &HashMap::new(), now);
    assert_eq!(plan.len(), 4);
    assert_eq!(plan[0], (AvatarTarget::User(ME), [0xee; 32]));
    // Then the newest wants first.
    assert_eq!(
        plan[1..].iter().map(|(_, b)| b[0]).collect::<Vec<_>>(),
        vec![6, 5, 4]
    );
    // A call participant comes before what a list shows, after the own picture.
    wants.push((user(9), FetchPriority::Call, [9; 32]));
    let plan = fetch_plan(&wants, &none, &none, &none, &HashMap::new(), now);
    assert_eq!(
        plan.iter().map(|(_, b)| b[0]).collect::<Vec<_>>(),
        vec![0xee, 9, 6, 5]
    );
    // Downloads in flight take their slots: with three running, one more.
    let flying: HashSet<[u8; 32]> = [[0x40; 32], [0x41; 32], [0x42; 32]].into();
    let plan = fetch_plan(&wants, &none, &none, &flying, &HashMap::new(), now);
    assert_eq!(plan, vec![(AvatarTarget::User(ME), [0xee; 32])]);
    let full: HashSet<[u8; 32]> = [[0x40; 32], [0x41; 32], [0x42; 32], [0x43; 32]].into();
    assert!(fetch_plan(&wants, &none, &none, &full, &HashMap::new(), now).is_empty());
    assert_eq!(MAX_PICTURE_DOWNLOADS, 4);
}

#[test]
fn bad_and_backing_off_blobs_are_not_planned() {
    let wants = vec![
        (user(1), FetchPriority::Visible, [1; 32]),
        (user(2), FetchPriority::Visible, [2; 32]),
        (user(3), FetchPriority::Visible, [3; 32]),
        (user(4), FetchPriority::Visible, [4; 32]),
        // Two people sharing one blob plan it once.
        (user(5), FetchPriority::Visible, [4; 32]),
    ];
    let held: HashSet<[u8; 32]> = [[1; 32]].into();
    let bad: HashSet<[u8; 32]> = [[2; 32]].into();
    let now = Instant::now();
    let backoff = HashMap::from([([3; 32], now + Duration::from_secs(5))]);
    let plan = fetch_plan(&wants, &held, &bad, &HashSet::new(), &backoff, now);
    assert_eq!(plan, vec![(user(5), [4; 32])]);
    // Once the backoff is over, the blob is planned again; a bad one never is.
    let later = now + Duration::from_secs(5);
    let plan = fetch_plan(&wants, &held, &bad, &HashSet::new(), &backoff, later);
    assert_eq!(plan, vec![(user(5), [4; 32]), (user(3), [3; 32])]);
    // The backoff doubles from 5 s to its 600 s cap.
    assert_eq!(backoff_after(1), Duration::from_secs(5));
    assert_eq!(backoff_after(2), Duration::from_secs(10));
    assert_eq!(backoff_after(4), Duration::from_secs(40));
    assert_eq!(backoff_after(8), Duration::from_secs(600));
    assert_eq!(backoff_after(40), Duration::from_secs(600));
}

#[tokio::test]
async fn a_bad_blob_is_never_refetched_until_a_new_record() {
    let rt = Runtime::default();
    let fake = Fake::new();
    fake.others
        .lock()
        .unwrap()
        .insert(ALICE, vec![r(B1, 400, 300)]);
    fake.record(AvatarTarget::User(ALICE), B1);
    let garbage = Serving::new(Some(vec![0x5a; 116]));
    assert!(rt.want(AvatarTarget::User(ALICE), FetchPriority::Visible));
    let plan = pump(&rt, &fake).await;
    assert_eq!(
        plan,
        vec![Download {
            target: AvatarTarget::User(ALICE),
            blob: B1
        }]
    );
    run_download(&rt, &fake, &garbage, plan[0]).await;
    assert_eq!(garbage.gets(), 1);
    assert_eq!(fake.cache.get(&B1), Cached::Bad);
    assert_eq!(
        fake.state.lock().unwrap().users.get(&ALICE),
        Some(&PictureRef {
            blob: B1,
            animated: false,
            ready: false
        })
    );
    // Wanted again: nothing is fetched.
    assert!(!rt.want(AvatarTarget::User(ALICE), FetchPriority::Visible));
    assert!(pump(&rt, &fake).await.is_empty());
    assert_eq!(garbage.gets(), 1);
    // Alice's record now names another blob: that one is fetched.
    fake.record(AvatarTarget::User(ALICE), B2);
    publish_target(&rt, &fake, AvatarTarget::User(ALICE)).await;
    let plan = pump(&rt, &fake).await;
    assert_eq!(
        plan,
        vec![Download {
            target: AvatarTarget::User(ALICE),
            blob: B2
        }]
    );
    run_download(&rt, &fake, &garbage, plan[0]).await;
    assert_eq!(garbage.gets(), 2);
    assert_eq!(fake.cache.get(&B2), Cached::Bad);
}

#[tokio::test]
async fn a_fetched_picture_is_opened_checked_and_kept() {
    let rt = Runtime::default();
    let fake = Fake::new();
    let Processed { plain, meta } = super::image::process(
        &png(),
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .unwrap();
    let (key, nonce) = ([3u8; 32], [4u8; 12]);
    let stored =
        dilla_core::assets::seal_picture(dilla_core::assets::AAD_AVATAR, &key, &nonce, &plain);
    let blob = dilla_core::attachment::blob_id(&stored);
    fake.records.lock().unwrap().insert(
        AvatarTarget::User(ALICE),
        FakeRecord {
            blob,
            key,
            nonce,
            size: plain.len() as u64,
            meta,
        },
    );
    fake.others
        .lock()
        .unwrap()
        .insert(ALICE, vec![r(blob, 400, 300)]);
    // A 404 first: the blob waits out its backoff.
    let missing = Serving::new(None);
    rt.want(AvatarTarget::User(ALICE), FetchPriority::Visible);
    let plan = pump(&rt, &fake).await;
    run_download(&rt, &fake, &missing, plan[0]).await;
    assert_eq!(missing.gets(), 1);
    assert!(pump(&rt, &fake).await.is_empty());
    assert_eq!(fake.cache.get(&blob), Cached::Absent);
    // The same picture sealed as a server icon does not open as a profile picture, even under its own blob id and
    // key: the aad binds the kind.
    let as_icon =
        dilla_core::assets::seal_picture(dilla_core::assets::AAD_ICON, &key, &nonce, &plain);
    let icon_blob = dilla_core::attachment::blob_id(&as_icon);
    let rt2 = Runtime::default();
    let fake2 = Fake::new();
    fake2.records.lock().unwrap().insert(
        AvatarTarget::User(ALICE),
        FakeRecord {
            blob: icon_blob,
            key,
            nonce,
            size: plain.len() as u64,
            meta,
        },
    );
    rt2.want(AvatarTarget::User(ALICE), FetchPriority::Visible);
    let plan = pump(&rt2, &fake2).await;
    run_download(&rt2, &fake2, &Serving::new(Some(as_icon)), plan[0]).await;
    assert_eq!(fake2.cache.get(&icon_blob), Cached::Bad);
    // The real bytes open, decode and are kept: in the cache, in the LRU, and shown ready.
    let rt3 = Runtime::default();
    let fake3 = Fake::new();
    fake3.records.lock().unwrap().insert(
        AvatarTarget::User(ALICE),
        fake.records.lock().unwrap()[&AvatarTarget::User(ALICE)].clone(),
    );
    let good = Serving::new(Some(stored));
    rt3.want(AvatarTarget::User(ALICE), FetchPriority::Visible);
    let plan = pump(&rt3, &fake3).await;
    run_download(&rt3, &fake3, &good, plan[0]).await;
    assert_eq!(fake3.cache.get(&blob), Cached::Plain(plain));
    assert_eq!(
        fake3
            .state
            .lock()
            .unwrap()
            .users
            .get(&ALICE)
            .map(|r| r.ready),
        Some(true)
    );
    assert_eq!(fake3.state.lock().unwrap().decoded, 1);
    // Held now: never fetched again.
    assert!(pump(&rt3, &fake3).await.is_empty());
    assert_eq!(good.gets(), 1);
}

// ---- setting the own picture ----

#[tokio::test]
async fn a_stale_pending_reference_is_cleared_before_upload() {
    let rt = Runtime::default();
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(LIVE, 100, 90), r(STALE, 0, 95)];
    *fake.puts.lock().unwrap() = VecDeque::from([Err(api(409, "E_ASSET_LIMIT")), Ok(())]);
    let out = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    assert_eq!(out, Ok(()));
    let log = fake.log();
    let upload: Vec<&str> = log
        .iter()
        .map(String::as_str)
        .take_while(|s| *s != "confirm")
        .collect();
    assert_eq!(upload, vec!["put", "list", "delete:stale", "put"]);
    // The live picture was not touched until the new one was out; then it went as the old one.
    assert!(log.iter().any(|s| s == "delete:live"));
    assert_eq!(log.iter().filter(|s| *s == "delete:stale").count(), 1);

    // A second 409 after the cleanup is the limit.
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(LIVE, 100, 90), r(STALE, 0, 95)];
    *fake.puts.lock().unwrap() = VecDeque::from([
        Err(api(409, "E_ASSET_LIMIT")),
        Err(api(409, "E_ASSET_LIMIT")),
    ]);
    let out = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    assert_eq!(out, Err(AvatarError::Limit));
    assert_eq!(fake.log(), vec!["put", "list", "delete:stale", "put"]);
    assert_eq!(
        fake.state.lock().unwrap().own,
        OwnPicture::Failed("avatar.error.limit")
    );

    // Nothing stale to clear (the current picture and nothing else): the limit at once, nothing deleted.
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(LIVE, 100, 90), r(OLD, 50, 40)];
    *fake.puts.lock().unwrap() = VecDeque::from([Err(api(409, "E_ASSET_LIMIT")), Ok(())]);
    let out = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    // An older confirmed picture is not the current one: it is cleared too.
    assert_eq!(out, Ok(()));
    assert_eq!(fake.log()[..4], ["put", "list", "delete:old", "put"]);
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(LIVE, 100, 90)];
    *fake.puts.lock().unwrap() = VecDeque::from([Err(api(409, "E_ASSET_LIMIT"))]);
    let out = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    assert_eq!(out, Err(AvatarError::Limit));
    assert_eq!(fake.log(), vec!["put", "list"]);
    // The pure rule behind it.
    assert_eq!(
        stale_refs(&[r(LIVE, 100, 90), r(STALE, 0, 95), r(NEW, 0, 99)], &NEW),
        vec![STALE]
    );
}

#[tokio::test]
async fn offline_is_refused_before_processing() {
    let rt = Runtime::default();
    let fake = Fake::new();
    fake.online.store(false, Ordering::SeqCst);
    let out = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    assert_eq!(out, Err(AvatarError::Offline));
    assert_eq!(out.unwrap_err().key(), "avatar.error.offline");
    assert_eq!(fake.processed.load(Ordering::SeqCst), 0);
    assert!(fake.log().is_empty());
    assert_eq!(fake.state.lock().unwrap().own, OwnPicture::None);
    assert_eq!(remove_own_with(&rt, &fake).await, Err(AvatarError::Offline));
    assert!(fake.log().is_empty());
    // Online, the same call processes once.
    fake.online.store(true, Ordering::SeqCst);
    assert_eq!(
        set_own_with(
            &rt,
            &fake,
            vec![7; 40],
            Crop {
                x: 0,
                y: 0,
                side: 8
            }
        )
        .await,
        Ok(())
    );
    assert_eq!(fake.processed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn set_reaches_every_community_and_dm_then_deletes_the_old_blob() {
    let rt = Runtime::default();
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90)];
    let out = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    assert_eq!(out, Ok(()));
    let log = fake.log();
    let sends: Vec<&str> = log
        .iter()
        .map(String::as_str)
        .filter(|s| s.starts_with("post:") || s.starts_with("dm:") || s.starts_with("delete:"))
        .collect();
    assert_eq!(
        sends,
        vec![
            "post:c1:Current",
            "post:c2:Current",
            "dm:d1",
            "dm:d2",
            "delete:old"
        ]
    );
    // Confirmed with the instance's own time, before anything was sent.
    let confirmed = log.iter().position(|s| s == "confirmed:new:400").unwrap();
    assert!(confirmed < log.iter().position(|s| s == "post:c1:Current").unwrap());
    // Each place noted delivered with the new blob; then avatar.record recorded.
    let delivered: Vec<(&str, Option<&str>)> = fake
        .delivered
        .lock()
        .unwrap()
        .iter()
        .map(|(p, b)| (place(p), b.as_ref().map(name)))
        .collect();
    assert_eq!(
        delivered,
        vec![
            ("c1", Some("new")),
            ("c2", Some("new")),
            ("d1", Some("new")),
            ("d2", Some("new"))
        ]
    );
    assert_eq!(
        *fake.recorded.lock().unwrap(),
        vec![Some("export:new".to_owned())]
    );
    let set = PictureRef {
        blob: NEW,
        animated: false,
        ready: true,
    };
    assert_eq!(fake.state.lock().unwrap().own, OwnPicture::Set(set));
    // The uploader keeps its own picture: it never downloads it.
    assert_eq!(fake.cache.get(&NEW), Cached::Plain(vec![7; 40]));
    // A restart owes nothing: recovery resends nothing.
    assert_eq!(deliver(&fake).await, 0);
    // A crash before the records went: recovery sends them to the places still owed, and only those.
    fake.owed.lock().unwrap().extend([C2.0, D1]);
    recover(&rt, &fake).await;
    let tail: Vec<String> = fake.log().into_iter().skip(log.len()).collect();
    assert_eq!(
        tail.iter()
            .filter(|s| s.starts_with("post:") || s.starts_with("dm:"))
            .collect::<Vec<_>>(),
        vec!["post:c2:Current", "dm:d1"]
    );

    // Removing: the reference goes first, then the remove reaches every place, then avatar.record is tombstoned.
    let before = fake.log().len();
    assert_eq!(remove_own_with(&rt, &fake).await, Ok(()));
    let tail: Vec<String> = fake.log().into_iter().skip(before).collect();
    let steps: Vec<&str> = tail
        .iter()
        .map(String::as_str)
        .filter(|s| !s.starts_with("list"))
        .collect();
    assert_eq!(
        steps,
        vec![
            "delete:new",
            "cleared",
            "post:c1:Remove",
            "post:c2:Remove",
            "dm:d1",
            "dm:d2",
            "record:None"
        ]
    );
    assert_eq!(fake.state.lock().unwrap().own, OwnPicture::None);
}

#[test]
fn answer_delay_is_zero_for_the_owner_and_at_most_five_seconds_otherwise() {
    for draw in [0, 1, 4_999, 5_000, u64::MAX] {
        assert_eq!(answer_delay(true, draw), Duration::ZERO);
    }
    assert_eq!(answer_delay(false, 0), Duration::ZERO);
    assert_eq!(answer_delay(false, 1_234), Duration::from_millis(1_234));
    assert_eq!(answer_delay(false, 5_000), Duration::from_secs(5));
    assert_eq!(answer_delay(false, 5_001), Duration::ZERO);
    assert_eq!(
        answer_delay(false, u64::MAX),
        Duration::from_millis(u64::MAX % 5_001)
    );
    let mut longest = Duration::ZERO;
    for draw in (0..200_000u64).map(|i| i.wrapping_mul(0x9e37_79b9_7f4a_7c15)) {
        longest = longest.max(answer_delay(false, draw));
    }
    assert!(longest <= Duration::from_secs(5));
    assert!(longest >= Duration::from_millis(4_990));
}

#[tokio::test(start_paused = true)]
async fn requests_are_answered_after_the_delay_unless_someone_answers_first() {
    let rt = Arc::new(Runtime::default());
    let fake = Arc::new(Fake::new());
    let p: Arc<dyn Ports> = fake.clone();
    // A request naming this account and Alice: the own record goes at once, Alice's waits.
    let ch = Changes {
        requests: vec![(C1, vec![ME, ALICE])],
        ..Changes::default()
    };
    apply_changes(&rt, &p, ch).await;
    assert_eq!(fake.log(), vec!["post:c1:Records1", "answer:me"]);
    // Someone answers for Alice within the delay: nothing more goes.
    apply_changes(
        &rt,
        &p,
        Changes {
            answered: vec![ALICE],
            ..Changes::default()
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(5_100)).await;
    assert_eq!(fake.log(), vec!["post:c1:Records1", "answer:me"]);
    // Nobody answers this time: Alice's record goes within 5 s.
    apply_changes(
        &rt,
        &p,
        Changes {
            requests: vec![(C1, vec![ALICE, BOB])],
            ..Changes::default()
        },
    )
    .await;
    assert_eq!(fake.log().len(), 2);
    tokio::time::sleep(Duration::from_millis(5_100)).await;
    assert_eq!(
        fake.log()[2..],
        ["post:c1:Records2", "answer:alice", "answer:bob"]
    );
}

#[test]
fn the_changes_decode_as_the_core_writes_them() {
    let ids = |us: &[UserId]| Value::Array(us.iter().map(|u| Value::Bytes(u.0.to_vec())).collect());
    let raw = Value::Array(vec![
        ids(&[ALICE]),
        ids(&[BOB]),
        ids(&[CAROL]),
        Value::Array(vec![Value::Array(vec![
            Value::Bytes(C1.0.to_vec()),
            Value::Uint(7),
            ids(&[ME, ALICE]),
        ])]),
        ids(&[BOB, CAROL]),
    ])
    .encode();
    assert_eq!(
        changes_of(&raw),
        Some(Changes {
            changed: vec![ALICE],
            needs_list: vec![BOB],
            needs_history: vec![CAROL],
            requests: vec![(C1, vec![ME, ALICE])],
            answered: vec![BOB, CAROL],
        })
    );
    assert_eq!(changes_of(&Value::Array(vec![]).encode()), None);
    // The own export's blob: base64url of the record (a bad value names none).
    assert_eq!(export_blob("not base64!"), None);
    assert_eq!(export_blob("AAEC"), None);
}

#[test]
fn op54_debounce_holds_two_seconds_per_community() {
    let mut book = Reread::default();
    let t0 = Instant::now();
    assert_eq!(book.notice(C1, t0), RereadAt::Now);
    // Another community is its own.
    assert_eq!(book.notice(C2, t0), RereadAt::Now);
    let at = t0 + Duration::from_secs(2);
    assert_eq!(
        book.notice(C1, t0 + Duration::from_millis(500)),
        RereadAt::At(at)
    );
    assert_eq!(
        book.notice(C1, t0 + Duration::from_millis(1_900)),
        RereadAt::Folded
    );
    book.due(C1, at);
    assert_eq!(
        book.notice(C1, at + Duration::from_millis(1)),
        RereadAt::At(at + Duration::from_secs(2))
    );
    let mut book = Reread::default();
    assert_eq!(book.notice(C1, t0), RereadAt::Now);
    assert_eq!(book.notice(C1, t0 + Duration::from_secs(2)), RereadAt::Now);
}

#[tokio::test(start_paused = true)]
async fn op54_rereads_wanted_members_at_most_every_two_seconds() {
    let rt = Arc::new(Runtime::default());
    let fake = Arc::new(Fake::new());
    let p: Arc<dyn Ports> = fake.clone();
    // Alice is wanted and a member; Carol is wanted and not a member; Bob is a member nobody wants.
    rt.want(AvatarTarget::User(ALICE), FetchPriority::Visible);
    rt.want(AvatarTarget::User(CAROL), FetchPriority::Visible);
    let step = |ms: u64| tokio::time::sleep(Duration::from_millis(ms));
    notice(&rt, &p, C1);
    step(10).await;
    assert_eq!(
        (fake.reads(ALICE), fake.reads(BOB), fake.reads(CAROL)),
        (1, 0, 0)
    );
    step(490).await;
    notice(&rt, &p, C1);
    step(500).await;
    notice(&rt, &p, C1);
    step(500).await;
    notice(&rt, &p, C1);
    step(400).await;
    // 1.9 s: still one read.
    assert_eq!(fake.reads(ALICE), 1);
    step(200).await;
    // 2.1 s: the one trailing read, for every notice in the window.
    assert_eq!(
        (fake.reads(ALICE), fake.reads(BOB), fake.reads(CAROL)),
        (2, 0, 0)
    );
    step(3_000).await;
    assert_eq!(fake.reads(ALICE), 2);
    // After the window a notice reads at once again.
    notice(&rt, &p, C1);
    step(10).await;
    assert_eq!(fake.reads(ALICE), 3);
}

#[test]
fn records_are_asked_for_at_most_once_a_minute_in_batches_of_48() {
    let mut book = RequestBook::default();
    let t0 = Instant::now();
    let users: Vec<UserId> = (0..60u8).map(|n| UserId([n; 16])).collect();
    let first = book.take(&users, t0);
    assert_eq!(first.len(), 48);
    assert_eq!(first[0], UserId([0; 16]));
    let rest = book.take(&users, t0 + Duration::from_secs(1));
    assert_eq!(
        rest,
        (48..60u8).map(|n| UserId([n; 16])).collect::<Vec<_>>()
    );
    assert!(book.take(&users, t0 + Duration::from_secs(59)).is_empty());
    assert_eq!(
        book.take(&users[..2], t0 + Duration::from_secs(60)).len(),
        2
    );
    book.forget(UserId([5; 16]));
    assert_eq!(
        book.take(&[UserId([5; 16])], t0 + Duration::from_secs(61)),
        vec![UserId([5; 16])]
    );
}

#[tokio::test]
async fn a_missing_record_is_asked_for_in_a_shared_community() {
    let rt = Runtime::default();
    let fake = Fake::new();
    // Alice's list holds a picture, but no record of it is here; Bob has none; Carol shares no community.
    fake.others
        .lock()
        .unwrap()
        .insert(ALICE, vec![r(B1, 400, 300)]);
    fake.others
        .lock()
        .unwrap()
        .insert(CAROL, vec![r(B2, 400, 300)]);
    for u in [ALICE, BOB, CAROL] {
        rt.want(AvatarTarget::User(u), FetchPriority::Visible);
    }
    assert!(pump(&rt, &fake).await.is_empty());
    assert_eq!(fake.log(), vec!["post:c1:Request1"]);
    // Within the minute it is not asked again.
    assert!(pump(&rt, &fake).await.is_empty());
    assert_eq!(fake.log().len(), 1);
}

// ---- logging ----

pub(crate) struct Capture(pub(crate) Mutex<Vec<String>>);

impl log::Log for Capture {
    fn enabled(&self, _: &log::Metadata<'_>) -> bool {
        true
    }
    fn log(&self, record: &log::Record<'_>) {
        self.0.lock().unwrap().push(format!("{}", record.args()));
    }
    fn flush(&self) {}
}

pub(crate) fn capture() -> &'static Capture {
    static CAPTURE: OnceLock<&'static Capture> = OnceLock::new();
    CAPTURE.get_or_init(|| {
        let c: &'static Capture = Box::leak(Box::new(Capture(Mutex::default())));
        if log::set_logger(c).is_ok() {
            log::set_max_level(log::LevelFilter::Trace);
        }
        c
    })
}

#[tokio::test]
async fn no_log_line_names_ids() {
    let logs = capture();
    let rt = Runtime::default();
    // A failed set (the limit), a set refused by a confirm, a good set, then a bad and a failed fetch.
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(LIVE, 100, 90)];
    *fake.puts.lock().unwrap() = VecDeque::from([Err(api(409, "E_ASSET_LIMIT"))]);
    let _ = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90)];
    *fake.puts.lock().unwrap() = VecDeque::from([Err(api(500, "E_INTERNAL"))]);
    let _ = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    let fake = Fake::new();
    let _ = set_own_with(
        &rt,
        &fake,
        vec![7; 40],
        Crop {
            x: 0,
            y: 0,
            side: 8,
        },
    )
    .await;
    fake.record(AvatarTarget::User(ALICE), B1);
    rt.want(AvatarTarget::User(ALICE), FetchPriority::Visible);
    for d in pump(&rt, &fake).await {
        run_download(&rt, &fake, &Serving::new(Some(vec![1; 116])), d).await;
    }
    let rt = Runtime::default();
    fake.record(AvatarTarget::User(BOB), B2);
    rt.want(AvatarTarget::User(BOB), FetchPriority::Visible);
    for d in pump(&rt, &fake).await {
        run_download(&rt, &fake, &Serving::new(None), d).await;
    }
    let lines = logs.0.lock().unwrap().clone();
    let ours: Vec<&String> = lines.iter().filter(|l| l.starts_with("avatars:")).collect();
    assert!(
        ours.iter().any(|l| l.contains("marked bad")),
        "the bad fetch logged its line: {ours:?}"
    );
    assert!(ours.iter().any(|l| l.contains("avatar.error.limit")));
    let forbidden: Vec<String> = [
        hex(&ME.0),
        hex(&ALICE.0),
        hex(&BOB.0),
        hex(&C1.0),
        hex(&NEW),
        hex(&OLD),
        hex(&LIVE),
        hex(&B1),
        hex(&B2),
        format!("{:?}", ME.0),
        format!("{:?}", B1),
        format!("{:?}", NEW),
    ]
    .into();
    for line in &lines {
        for id in &forbidden {
            assert!(
                !line.contains(id.as_str()),
                "a log line names an id: {line}"
            );
        }
    }
    // The Debug forms never print an id either.
    let shown = format!(
        "{:?} {:?} {:?}",
        AvatarTarget::User(ALICE),
        PictureRef {
            blob: B1,
            animated: true,
            ready: false
        },
        fake.state.lock().unwrap()
    );
    assert!(!shown.contains(&hex(&B1)) && !shown.contains(&format!("{:?}", B1)));
    assert!(!shown.contains(&hex(&NEW)));
}

#[test]
fn every_error_has_its_line() {
    let keys: Vec<&str> = [
        AvatarError::Offline,
        AvatarError::Refused(PictureRefused::TooManyFrames),
        AvatarError::Limit,
        AvatarError::TooLarge,
        AvatarError::Forbidden,
        AvatarError::Failed,
    ]
    .iter()
    .map(AvatarError::key)
    .collect();
    assert_eq!(
        keys,
        vec![
            "avatar.error.offline",
            "avatar.error.frames",
            "avatar.error.limit",
            "avatar.error.serverTooLarge",
            "avatar.error.forbidden",
            "avatar.error.failed"
        ]
    );
    assert_eq!(api_error(&api(409, "E_ASSET_LIMIT")), AvatarError::Limit);
    assert_eq!(api_error(&api(413, "E_TOO_LARGE")), AvatarError::TooLarge);
    assert_eq!(api_error(&api(403, "E_FORBIDDEN")), AvatarError::Forbidden);
    assert_eq!(api_error(&api(0, "E_NETWORK")), AvatarError::Offline);
    assert_eq!(api_error(&api(500, "E_INTERNAL")), AvatarError::Failed);
    assert_eq!(core_error("E_CORE_LIMIT"), AvatarError::TooLarge);
    assert_eq!(core_error("E_ASSET_META"), AvatarError::Failed);
}

// ---- a confirmed picture never recorded ----

fn sends(log: &[String]) -> Vec<&str> {
    log.iter()
        .map(String::as_str)
        .filter(|s| s.starts_with("post:") || s.starts_with("dm:") || s.starts_with("delete:"))
        .collect()
}

#[tokio::test]
async fn a_picture_confirmed_on_the_server_before_a_crash_is_recovered() {
    let rt = Runtime::default();
    let fake = Fake::new();
    // The old picture is this device's record; the new one was prepared and confirmed, then the app died before
    // `avatar_confirmed`.
    *fake.own.lock().unwrap() = Some(OLD);
    fake.prepared.lock().unwrap().insert(NEW);
    *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90), r(NEW, 400, 300)];
    recover(&rt, &fake).await;
    let log = fake.log();
    assert!(log.iter().any(|s| s == "confirmed:new:400"), "{log:?}");
    assert_eq!(
        sends(&log),
        vec!["post:c1:Current", "post:c2:Current", "dm:d1", "dm:d2"]
    );
    assert_eq!(
        *fake.recorded.lock().unwrap(),
        vec![Some("export:new".to_owned())]
    );
    assert_eq!(*fake.own.lock().unwrap(), Some(NEW));
    // A second ready finds it current and adopts nothing more.
    let before = fake.log().len();
    recover(&rt, &fake).await;
    let tail: Vec<String> = fake.log().into_iter().skip(before).collect();
    assert!(!tail.iter().any(|s| s.starts_with("confirmed")), "{tail:?}");
    assert!(sends(&tail).is_empty());
    assert_eq!(fake.recorded.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn another_devices_current_picture_is_left_alone() {
    let rt = Runtime::default();
    let fake = Fake::new();
    // B1 is the current picture, set by another device of this account: this device never prepared it.
    *fake.own.lock().unwrap() = Some(OLD);
    *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90), r(B1, 400, 300)];
    recover(&rt, &fake).await;
    let log = fake.log();
    assert!(log.iter().any(|s| s == "confirmed-unknown:b1"), "{log:?}");
    assert!(
        sends(&log).is_empty(),
        "nothing sent, nothing deleted: {log:?}"
    );
    assert!(fake.recorded.lock().unwrap().is_empty());
    assert_eq!(*fake.own.lock().unwrap(), Some(OLD));
    assert_eq!(fake.refs.lock().unwrap().len(), 2);
    // Nothing current at all: nothing is tried.
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(STALE, 0, 95)];
    let list = list_of(&fake.refs.lock().unwrap());
    assert!(!adopt_confirmed(&fake, &list).await);
    assert!(fake.log().is_empty());
}

#[tokio::test]
async fn a_restored_record_is_never_adopted_as_this_devices_own() {
    // B1 is another device's picture, restored here from `avatar.record` (an outbox row, `confirmed_ts` 0). The own
    // blob this device read is stale (OLD) or missing (a core error read as none, or a restore racing the read).
    for own in [Some(OLD), None] {
        let rt = Runtime::default();
        let fake = Fake::new();
        *fake.own.lock().unwrap() = own;
        fake.prepared.lock().unwrap().insert(B1);
        fake.restored.lock().unwrap().insert(B1);
        *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90), r(B1, 400, 300)];
        recover(&rt, &fake).await;
        let log = fake.log();
        assert!(log.iter().any(|s| s == "confirmed-unknown:b1"), "{log:?}");
        assert!(!log.iter().any(|s| s.starts_with("confirmed:")), "{log:?}");
        assert!(sends(&log).is_empty(), "nothing sent or deleted: {log:?}");
        assert!(fake.recorded.lock().unwrap().is_empty());
        assert!(fake.delivered.lock().unwrap().is_empty());
        assert_eq!(*fake.own.lock().unwrap(), own);
        assert_eq!(fake.refs.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn a_failed_step_after_the_confirm_is_tried_again_or_undone() {
    let rt = Runtime::default();
    // The list read back fails once: the second read records the picture and the set goes on.
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90)];
    fake.own_list_fails.store(1, Ordering::SeqCst);
    let crop = Crop {
        x: 0,
        y: 0,
        side: 8,
    };
    assert_eq!(set_own_with(&rt, &fake, vec![7; 40], crop).await, Ok(()));
    let log = fake.log();
    let confirm = log.iter().position(|s| s == "confirm").unwrap();
    assert_eq!(
        log[confirm..confirm + 4],
        ["confirm", "list-failed", "list", "confirmed:new:400"]
    );
    assert_eq!(
        sends(&log),
        vec![
            "post:c1:Current",
            "post:c2:Current",
            "dm:d1",
            "dm:d2",
            "delete:old"
        ]
    );
    assert_eq!(
        *fake.recorded.lock().unwrap(),
        vec![Some("export:new".to_owned())]
    );

    // `avatar_confirmed` fails twice: the new reference is deleted, so the old picture stays current, and nothing
    // was sent.
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90)];
    fake.confirmed_fails.store(2, Ordering::SeqCst);
    assert_eq!(
        set_own_with(&rt, &fake, vec![7; 40], crop).await,
        Err(AvatarError::Failed)
    );
    let log = fake.log();
    assert_eq!(log.iter().filter(|s| *s == "confirmed-failed").count(), 2);
    assert_eq!(sends(&log), vec!["delete:new"]);
    assert_eq!(*fake.refs.lock().unwrap(), vec![r(OLD, 100, 90)]);
    assert!(fake.recorded.lock().unwrap().is_empty());
    assert_eq!(*fake.own.lock().unwrap(), None);

    // The list read back fails twice: the same undo.
    let fake = Fake::new();
    *fake.refs.lock().unwrap() = vec![r(OLD, 100, 90)];
    fake.own_list_fails.store(2, Ordering::SeqCst);
    assert_eq!(
        set_own_with(&rt, &fake, vec![7; 40], crop).await,
        Err(AvatarError::Offline)
    );
    assert_eq!(sends(&fake.log()), vec!["delete:new"]);
    assert_eq!(*fake.refs.lock().unwrap(), vec![r(OLD, 100, 90)]);
}

// ---- the download cap ----

#[test]
fn the_download_cap_is_the_sealed_size_up_to_the_stored_cap() {
    let at_cap = (MAX_PICTURE_STORED - 16) as u64;
    assert_eq!(download_cap(100), Some(116));
    assert_eq!(download_cap(at_cap), Some(MAX_PICTURE_STORED as u64));
    assert_eq!(download_cap(at_cap + 1), None);
    assert_eq!(download_cap(u64::MAX - 15), None);
    assert_eq!(download_cap(u64::MAX), None);
}

#[tokio::test]
async fn an_oversized_record_is_never_fetched_and_is_marked_bad() {
    let at_cap = (MAX_PICTURE_STORED - 16) as u64;
    for (size, fetched) in [(at_cap + 1, false), (u64::MAX, false), (at_cap, true)] {
        let rt = Runtime::default();
        let fake = Fake::new();
        fake.records.lock().unwrap().insert(
            AvatarTarget::User(ALICE),
            FakeRecord {
                blob: B1,
                key: [9; 32],
                nonce: [8; 12],
                size,
                meta: still_meta(100),
            },
        );
        let serving = Serving::new(Some(vec![0x5a; 116]));
        rt.want(AvatarTarget::User(ALICE), FetchPriority::Visible);
        let plan = pump(&rt, &fake).await;
        assert_eq!(plan.len(), 1);
        run_download(&rt, &fake, &serving, plan[0]).await;
        assert_eq!(fake.cache.get(&B1), Cached::Bad);
        if fetched {
            // At the cap the picture is fetched, bounded by the cap (the bytes here do not open, so it is bad).
            assert_eq!(
                *serving.caps.lock().unwrap(),
                vec![MAX_PICTURE_STORED as u64]
            );
        } else {
            assert_eq!(serving.gets(), 0);
        }
        // Bad either way: never planned again.
        assert!(pump(&rt, &fake).await.is_empty());
    }
}

/// CI on #338 (`removal_falls_back_to_initials_everywhere`): a read of Alice's list is under way (here it read her list
/// while she still had a picture, and its answer is slow) when her removal asks for the list again. The second ask is not
/// dropped: once the first read ends, the list is read once more, and the entry goes.
#[tokio::test]
async fn a_list_asked_for_while_one_is_read_is_read_again_after_it() {
    let rt = Arc::new(Runtime::default());
    let fake = Arc::new(Fake::new());
    fake.ingest_drops.store(true, Ordering::SeqCst);
    let p: Arc<dyn Ports> = fake.clone();
    fake.others.lock().unwrap().insert(ALICE, vec![r(B1, 5, 5)]);
    fake.record(AvatarTarget::User(ALICE), B1);
    let hold = Arc::new(tokio::sync::Notify::new());
    *fake.list_hold.lock().unwrap() = Some(hold.clone());
    let first = {
        let (rt, p) = (rt.clone(), p.clone());
        tokio::spawn(async move { refresh_user(&rt, p.as_ref(), ALICE).await })
    };
    while fake.reads(ALICE) == 0 {
        tokio::task::yield_now().await;
    }
    // Alice removes her picture while the first read's answer is on its way.
    fake.others.lock().unwrap().insert(ALICE, Vec::new());
    refresh_user(&rt, p.as_ref(), ALICE).await;
    hold.notify_one();
    first.await.unwrap();
    assert_eq!(fake.reads(ALICE), 2, "read again after the first");
    assert!(
        !fake.state.lock().unwrap().users.contains_key(&ALICE),
        "the entry is gone"
    );
}
