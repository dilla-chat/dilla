use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

const C: CommunityId = CommunityId([1; 16]);
const ALICE: UserId = UserId([0xa1; 16]);
const BOB: UserId = UserId([0xb0; 16]);

fn api(status: u16, code: &str) -> ApiError {
    ApiError::local(status, code, "")
}

fn row(user: UserId, op_play: Option<AssetId>, play_id: u8, recv_ts: u64) -> PlayRow {
    PlayRow {
        sender_user: user.0,
        sender_device: [0xd0; 16],
        op: u8::from(op_play.is_none()),
        play_id: [play_id; 16],
        asset: op_play.map(|a| a.0),
        recv_ts,
        community: C.0,
    }
}

fn live_ctx(now: Instant) -> PlayContext {
    PlayContext {
        live: true,
        moderated: 0,
        now,
        instance_now_ms: 1_000_000 + 500,
        in_catalog: true,
    }
}

struct Counting(AtomicUsize);

#[async_trait::async_trait]
impl AssetFetch for Counting {
    async fn get(&self, _: CommunityId, _: [u8; 32], _: u64) -> Result<Option<Vec<u8>>, ApiError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(None)
    }
}

#[test]
fn add_error_maps_each_code() {
    assert_eq!(
        add_error_of_api(&api(409, "E_ASSET_LIMIT")),
        AddError::Limit
    );
    assert_eq!(
        add_error_of_api(&api(409, "E_GROUP_EXISTS")),
        AddError::Other
    );
    assert_eq!(
        add_error_of_api(&api(413, "E_TOO_LARGE")),
        AddError::TooLarge
    );
    assert_eq!(
        add_error_of_api(&api(403, "E_FORBIDDEN")),
        AddError::Forbidden
    );
    assert_eq!(
        add_error_of_api(&api(403, "E_TIMED_OUT")),
        AddError::Forbidden
    );
    assert_eq!(add_error_of_api(&api(500, "E_INTERNAL")), AddError::Other);
    assert_eq!(add_error_of_core("E_ASSET_NAME_TAKEN"), AddError::NameTaken);
    assert_eq!(add_error_of_core("E_CORE_LIMIT"), AddError::TooLarge);
    // Final review I2: the own record would be refused by every receiver.
    assert_eq!(add_error_of_core("E_ASSET_CLOCK"), AddError::Clock);
    assert_eq!(add_error_of_core("E_ASSET_META"), AddError::Other);
    for code in BLOCK_CODES {
        assert_eq!(add_error_of_core(code), AddError::Blocked(code));
    }
    assert_eq!(
        play_refused_of_api(&ApiError {
            retry_after_ms: Some(1_200),
            ..api(429, "E_RATE_LIMITED")
        }),
        PlayRefused::Cooldown {
            retry_after_ms: 1_200
        }
    );
    assert_eq!(
        play_refused_of_api(&api(403, "E_FORBIDDEN")),
        PlayRefused::Forbidden
    );
}

/// The instance's 403, its other refusals and the core's refusals are each their own cause, with codes only: a test
/// failure or a log tells them apart. A code neither list knows is named by its side alone.
#[test]
fn play_refusals_keep_their_cause() {
    assert_eq!(
        play_refused_of_api(&api(403, "E_LEAF_NOT_CURRENT")),
        PlayRefused::Forbidden
    );
    assert_eq!(
        play_refused_of_api(&api(422, "E_COMMIT_INVALID")),
        PlayRefused::Refused {
            status: 422,
            code: "E_COMMIT_INVALID"
        }
    );
    assert_eq!(
        play_refused_of_api(&api(425, "E_COMMIT_REQUIRED")),
        PlayRefused::Refused {
            status: 425,
            code: "E_COMMIT_REQUIRED"
        }
    );
    assert_eq!(
        play_refused_of_api(&api(500, "E_SOMETHING_NEW")),
        PlayRefused::Refused {
            status: 500,
            code: "E_OTHER"
        }
    );
    assert_eq!(
        play_refused_of_core("E_DEVICE_LIST_STALE"),
        PlayRefused::Core("E_DEVICE_LIST_STALE")
    );
    assert_eq!(
        play_refused_of_core("E_CORE_STATE"),
        PlayRefused::Core("E_CORE_STATE")
    );
    assert_eq!(
        play_refused_of_core("E_SOMETHING_NEW"),
        PlayRefused::Core("E_CORE_OTHER")
    );
    assert_eq!(play_refused_of_core("E_CORE_INPUT"), PlayRefused::NotInCall);
    assert_eq!(
        play_refused_of_core("E_CORE_NOT_FOUND"),
        PlayRefused::NotInCall
    );
    for code in call_send::CORE_CODES {
        assert!(
            !matches!(play_refused_of_core(code), PlayRefused::Forbidden),
            "{code}"
        );
    }
}

/// A play's and a stop's refused send keep their cause: only a call left is "not in a call".
#[test]
fn a_refused_send_keeps_its_cause() {
    use call_send::SendError;
    assert_eq!(
        play_refused_of_send(&SendError::Core("E_DEVICE_LIST_STALE".into())),
        PlayRefused::Core("E_DEVICE_LIST_STALE")
    );
    assert_eq!(
        play_refused_of_send(&SendError::Api(api(422, "E_COMMIT_INVALID"))),
        PlayRefused::Refused {
            status: 422,
            code: "E_COMMIT_INVALID"
        }
    );
    assert_eq!(
        play_refused_of_send(&SendError::Api(api(403, "E_FORBIDDEN"))),
        PlayRefused::Forbidden
    );
    assert_eq!(
        play_refused_of_send(&SendError::Undecodable),
        PlayRefused::Core("E_CORE_OTHER")
    );
    assert_eq!(
        play_refused_of_send(&SendError::Left),
        PlayRefused::NotInCall
    );
}

#[test]
fn sound_entry_carries_its_uploader() {
    let rows = vec![CatalogRow {
        asset: AssetId([7; 16]),
        blob: [8; 32],
        size: 100,
        name: "airhorn".into(),
        icon: "📯".into(),
        duration_ms: 1_500,
        uploader: BOB,
        suffix: 2,
        edit_rev: 0,
        editor: None,
    }];
    let cached: HashSet<AssetId> = [AssetId([7; 16])].into();
    let entries = entries_of(&rows, &cached, &HashSet::new(), |_| true);
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.uploader, BOB);
    assert_eq!(
        (e.suffix, e.cached, e.bad, e.favourite),
        (2, true, false, true)
    );
    assert_eq!(e.duration_ms, 1_500);
}

#[test]
fn catalog_rows_decode_the_core_answer() {
    let raw = Value::Array(vec![Value::Array(vec![
        Value::Bytes(vec![7; 16]),
        Value::Bytes(vec![8; 32]),
        Value::Bytes(vec![9; 32]),
        Value::Bytes(vec![3; 12]),
        Value::Uint(100),
        Value::Text("airhorn".into()),
        Value::Text("📯".into()),
        Value::Uint(1_500),
        Value::Bytes(BOB.0.to_vec()),
        Value::Uint(1_700_000_000),
        Value::Uint(0),
        Value::Uint(3),
        Value::Null,
    ])])
    .encode();
    let rows = catalog_rows(&raw).unwrap();
    assert_eq!(rows[0].uploader, BOB);
    assert_eq!(rows[0].size, 100);
    assert_eq!(
        sealing_of(&raw, AssetId([7; 16])),
        Some(([9; 32], [3; 12], [8; 32], 100))
    );
    assert_eq!(sealing_of(&raw, AssetId([6; 16])), None);
}

#[test]
fn a_stop_matches_sender_and_play_id() {
    let rt = Runtime::new(ClipStore::memory());
    let a = AssetId([7; 16]);
    rt.clips.put(C, a, Arc::from(vec![0i16; 10])).unwrap();
    let now = Instant::now();
    let play = rt.receive_play(&row(ALICE, Some(a), 1, 1_000), live_ctx(now));
    assert!(matches!(play, Some(SoundEvent::Play { user: ALICE, .. })));
    // Bob stopping Alice's play_id stops nothing: a stop names its sender too.
    assert_eq!(
        rt.receive_play(&row(BOB, None, 1, 1_000), live_ctx(now)),
        None
    );
    // Alice stopping another play of hers stops nothing.
    assert_eq!(
        rt.receive_play(&row(ALICE, None, 2, 1_000), live_ctx(now)),
        None
    );
    // A stop not counted live (this device is not in the call) is not applied; `on_play` counts a caught-up stop in the
    // call as live (`a_caught_up_stop_ends_the_play_that_sounds`).
    let mut old = live_ctx(now);
    old.live = false;
    assert_eq!(rt.receive_play(&row(ALICE, None, 1, 1_000), old), None);
    assert_eq!(
        rt.receive_play(&row(ALICE, None, 1, 1_000), live_ctx(now)),
        Some(SoundEvent::Stop {
            user: ALICE,
            play_id: PlayId([1; 16])
        })
    );
    // Once only.
    assert_eq!(
        rt.receive_play(&row(ALICE, None, 1, 1_000), live_ctx(now)),
        None
    );
}

/// Task 1 ruling I2, literally: receiving plays of sounds not cached makes no fetch call and leaves the prefetcher's
/// order as it was. Only the catalog-driven prefetcher downloads.
#[test]
fn plays_of_uncached_sounds_fetch_nothing_and_keep_the_prefetch_order() {
    let rt = Runtime::new(ClipStore::memory());
    let counting = Arc::new(Counting(AtomicUsize::new(0)));
    rt.set_fetcher(counting.clone());
    let (a, b, c) = (AssetId([1; 16]), AssetId([2; 16]), AssetId([3; 16]));
    lock(&rt.st).plan_rows.insert(
        C,
        vec![(a, [1; 32], 10), (b, [2; 32], 10), (c, [3; 32], 10)],
    );
    let now = Instant::now();
    let before = rt.plan(now);
    assert_eq!(
        before.iter().map(|p| p.1).collect::<Vec<_>>(),
        vec![a, b, c]
    );
    // Plays of the last sound, then the middle one, from two senders: skipped (rule 5), nothing fetched.
    assert_eq!(
        rt.receive_play(&row(ALICE, Some(c), 1, 1_000), live_ctx(now)),
        None
    );
    assert_eq!(
        rt.receive_play(&row(BOB, Some(b), 2, 1_000), live_ctx(now)),
        None
    );
    assert_eq!(counting.0.load(Ordering::SeqCst), 0);
    assert_eq!(rt.plan(now), before);
    // A skipped play raised no cooldown mark: once cached, the same sender's next play passes.
    rt.clips.put(C, c, Arc::from(vec![0i16; 10])).unwrap();
    assert!(
        rt.receive_play(&row(ALICE, Some(c), 3, 1_000), live_ctx(now))
            .is_some()
    );
}

#[test]
fn leaving_a_community_drops_its_catalog_and_clips() {
    let rt = Runtime::new(ClipStore::memory());
    let other = CommunityId([2; 16]);
    let (a, b) = (AssetId([1; 16]), AssetId([2; 16]));
    rt.clips.put(C, a, Arc::from(vec![1i16; 4])).unwrap();
    rt.clips.put(other, b, Arc::from(vec![1i16; 4])).unwrap();
    {
        let mut st = lock(&rt.st);
        st.plan_rows.insert(C, vec![(a, [1; 32], 4)]);
        st.plan_rows.insert(other, vec![(b, [2; 32], 4)]);
        st.playing.insert(ALICE, (PlayId([9; 16]), a));
        st.reconciled.insert(C);
    }
    let keys = vec![
        favourite_key(C, a),
        favourite_key(other, b),
        "notify.default".to_owned(),
    ];
    let (gone, tombstones) = rt.forget_community(C, &keys, || {});
    assert!(gone.contains(&a) && !gone.contains(&b));
    assert_eq!(tombstones, vec![favourite_key(C, a)]);
    assert!(rt.clips.get(a).is_none());
    assert!(rt.clips.get(b).is_some());
    let st = lock(&rt.st);
    assert!(!st.plan_rows.contains_key(&C) && st.plan_rows.contains_key(&other));
    assert!(st.playing.is_empty());
    assert!(!st.reconciled.contains(&C));
}

#[test]
fn removing_a_playing_sound_stops_it_here() {
    let rt = Runtime::new(ClipStore::memory());
    let a = AssetId([1; 16]);
    rt.clips.put(C, a, Arc::from(vec![1i16; 4])).unwrap();
    {
        let mut st = lock(&rt.st);
        st.playing.insert(BOB, (PlayId([4; 16]), a));
        st.own = Some(OwnPlay {
            play_id: PlayId([5; 16]),
            asset: a,
            group: [0; 16],
        });
    }
    let events = rt.drop_entries(C, &[a], true);
    assert!(events.contains(&SoundEvent::Stop {
        user: BOB,
        play_id: PlayId([4; 16])
    }));
    assert!(events.contains(&SoundEvent::OwnStop));
    assert!(rt.clips.get(a).is_none());
}

#[test]
fn new_mute_of_a_playing_user_emits_stop_user() {
    let old: BTreeMap<UserId, u8> = [(BOB, 1)].into();
    let new: BTreeMap<UserId, u8> = [(ALICE, 1), (BOB, 1)].into();
    // Alice is newly muted and playing; Bob was muted before.
    assert_eq!(
        newly_moderated(Some(&old), &new, [ALICE, BOB].into_iter()),
        vec![ALICE]
    );
    // A deafen on top of a mute is new.
    let deaf: BTreeMap<UserId, u8> = [(BOB, 3)].into();
    assert_eq!(
        newly_moderated(Some(&old), &deaf, [BOB].into_iter()),
        vec![BOB]
    );
    // No list held before: anything set is new; a lift is not.
    assert_eq!(
        newly_moderated(None, &new, [ALICE].into_iter()),
        vec![ALICE]
    );
    assert!(newly_moderated(Some(&old), &BTreeMap::new(), [BOB].into_iter()).is_empty());
    // And the gate refuses that user's next play (rule 3).
    let rt = Runtime::new(ClipStore::memory());
    let a = AssetId([7; 16]);
    rt.clips.put(C, a, Arc::from(vec![0i16; 10])).unwrap();
    let mut ctx = live_ctx(Instant::now());
    ctx.moderated = 1;
    assert_eq!(rt.receive_play(&row(ALICE, Some(a), 1, 1_000), ctx), None);
}

#[test]
fn repeat_requests_back_off_unless_joining_and_reset_on_change() {
    let t0 = Instant::now();
    let mut b = RequestBackoff::default();
    // Joining: always, and nothing recorded.
    assert!(b.allow(t0, true));
    assert!(b.allow(t0, true));
    assert_eq!(b, RequestBackoff::default());
    // Not joining: the first goes; the next waits 60 s, then 120 s, ... up to 30 min.
    assert!(b.allow(t0, false));
    assert!(!b.allow(t0 + Duration::from_secs(59), false));
    let mut t = t0 + REQUEST_BACKOFF_MIN;
    assert!(b.allow(t, false));
    assert!(!b.allow(t + Duration::from_secs(119), false));
    t += Duration::from_secs(120);
    assert!(b.allow(t, false));
    for _ in 0..10 {
        t += REQUEST_BACKOFF_MAX;
        assert!(b.allow(t, false));
    }
    assert_eq!(b.interval, REQUEST_BACKOFF_MAX);
    assert!(!b.allow(t + REQUEST_BACKOFF_MAX - Duration::from_secs(1), false));
    // A catalog change: the next due request goes at once.
    b.reset();
    assert!(b.allow(t + Duration::from_secs(1), false));
}

#[test]
fn failed_downloads_wait_out_their_backoff_in_the_plan() {
    let rt = Runtime::new(ClipStore::memory());
    let (a, b) = (AssetId([1; 16]), AssetId([2; 16]));
    let now = Instant::now();
    {
        let mut st = lock(&rt.st);
        st.plan_rows
            .insert(C, vec![(a, [1; 32], 4), (b, [2; 32], 4)]);
        st.fetch.insert(
            a,
            FetchBackoff {
                failures: 1,
                next: now + FETCH_BACKOFF_MIN,
            },
        );
        st.in_flight.insert(b);
    }
    assert!(rt.plan(now).is_empty());
    assert_eq!(rt.plan(now + FETCH_BACKOFF_MIN).len(), 1);
    rt.clips.mark_bad(C, a).unwrap();
    assert!(rt.plan(now + FETCH_BACKOFF_MIN).is_empty());
}

#[test]
fn favourite_keys_are_80_bytes() {
    let k = favourite_key(C, AssetId([0xab; 16]));
    assert_eq!(k.len(), 80);
    assert!(k.starts_with(FAV_PREFIX));
}

#[test]
fn a_synced_favourite_applies_here() {
    use crate::features::sync::{Change, change_of};
    let k = favourite_key(C, AssetId([0xab; 16]));
    assert_eq!(
        change_of(&k, Some("1")),
        Some(Change::Favourite {
            key: k.clone(),
            on: true
        })
    );
    assert_eq!(
        change_of(&k, None),
        Some(Change::Favourite {
            key: k.clone(),
            on: false
        })
    );
    assert_eq!(change_of(&k, Some("yes")), None);
    assert_eq!(change_of("soundboard.fav.zz.yy", Some("1")), None);
}

/// Round 1, I1: a failed add keeps its outbox row (and so the 24 h reference deletion) unless no reference can be left.
#[test]
fn failed_add_frees_its_name_only_when_no_reference_is_left() {
    // The PUT refused (4xx): no reference was made.
    assert!(failed_add_frees_name(Some(409), None));
    assert!(failed_add_frees_name(Some(413), None));
    assert!(failed_add_frees_name(Some(403), None));
    // The PUT's answer lost or a 5xx: a reference may be left; freed only once its DELETE answered Ok.
    assert!(!failed_add_frees_name(Some(0), None));
    assert!(!failed_add_frees_name(Some(0), Some(false)));
    assert!(!failed_add_frees_name(Some(503), Some(false)));
    assert!(failed_add_frees_name(Some(0), Some(true)));
    assert!(failed_add_frees_name(Some(502), Some(true)));
    // The confirm failed (its answer may be lost): the same.
    assert!(!failed_add_frees_name(None, None));
    assert!(!failed_add_frees_name(None, Some(false)));
    assert!(failed_add_frees_name(None, Some(true)));
}

/// Round 1, I2: prefetch calls racing on the runtime never run more than four downloads, nor one sound twice.
#[test]
fn concurrent_prefetch_claims_never_exceed_four_downloads() {
    let rt = Arc::new(Runtime::new(ClipStore::memory()));
    let rows: Vec<(AssetId, [u8; 32], u64)> =
        (1..=8u8).map(|i| (AssetId([i; 16]), [i; 32], 10)).collect();
    lock(&rt.st).plan_rows.insert(C, rows);
    let now = Instant::now();
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let (rt, barrier) = (rt.clone(), barrier.clone());
            std::thread::spawn(move || {
                let plan = rt.plan(now);
                barrier.wait();
                rt.claim(plan)
            })
        })
        .collect();
    let claimed: Vec<AssetId> = handles
        .into_iter()
        .flat_map(|h| h.join().unwrap())
        .map(|c| c.1)
        .collect();
    let distinct: HashSet<AssetId> = claimed.iter().copied().collect();
    assert_eq!(distinct.len(), claimed.len(), "a sound downloads once");
    assert!(
        claimed.len() <= MAX_DOWNLOADS,
        "{} downloads at once",
        claimed.len()
    );
    assert_eq!(lock(&rt.st).in_flight.len(), claimed.len());
    // The same plan, taken again while they run, adds nothing.
    let plan: Vec<_> = (1..=8u8)
        .map(|i| (C, AssetId([i; 16]), [i; 32], 10))
        .collect();
    assert!(rt.claim(plan).is_empty());
    // Below the cap: a plan read before another call claimed its sounds starts none of them again.
    let rt = Runtime::new(ClipStore::memory());
    lock(&rt.st).plan_rows.insert(
        C,
        vec![
            (AssetId([1; 16]), [1; 32], 10),
            (AssetId([2; 16]), [2; 32], 10),
        ],
    );
    let (first, second) = (rt.plan(now), rt.plan(now));
    assert_eq!(rt.claim(first).len(), 2);
    assert!(rt.claim(second).is_empty(), "each sound downloads once");
}

/// Round 1, I3: an entry a list read drops plays out where it plays (spec: "A sound playing when its entry is dropped
/// plays out; the cached file is deleted after"); no stop is emitted.
#[test]
fn a_list_drop_emits_no_stop_and_the_sound_plays_out() {
    let rt = Runtime::new(ClipStore::memory());
    let a = AssetId([1; 16]);
    rt.clips.put(C, a, Arc::from(vec![1i16; 4])).unwrap();
    {
        let mut st = lock(&rt.st);
        st.playing.insert(BOB, (PlayId([4; 16]), a));
        st.own = Some(OwnPlay {
            play_id: PlayId([5; 16]),
            asset: a,
            group: [0; 16],
        });
    }
    assert!(rt.drop_entries(C, &[a], false).is_empty());
    assert!(rt.clips.get(a).is_none(), "the cached file is deleted");
    let st = lock(&rt.st);
    assert!(st.playing.contains_key(&BOB), "bob's sound plays out");
    assert!(st.own.is_some(), "the own sound plays out");
}

/// Round 1, I4: the clips and favourite keys of communities this account left while the client was closed are purged
/// once the community list is read.
#[test]
fn a_community_left_while_closed_is_purged() {
    let rt = Runtime::new(ClipStore::memory());
    let other = CommunityId([2; 16]);
    let (a, b) = (AssetId([1; 16]), AssetId([2; 16]));
    rt.clips.put(C, a, Arc::from(vec![1i16; 4])).unwrap();
    rt.clips.put(other, b, Arc::from(vec![1i16; 4])).unwrap();
    rt.clips.mark_bad(C, AssetId([3; 16])).unwrap();
    let keys = vec![
        favourite_key(C, a),
        favourite_key(other, b),
        favourite_key(CommunityId([9; 16]), AssetId([9; 16])),
    ];
    let present: HashSet<CommunityId> = [other].into();
    let mut tombstones = rt.purge_absent(&present, &keys);
    tombstones.sort();
    let mut want = vec![
        favourite_key(C, a),
        favourite_key(CommunityId([9; 16]), AssetId([9; 16])),
    ];
    want.sort();
    assert_eq!(tombstones, want);
    assert!(rt.clips.get(a).is_none());
    assert!(!rt.clips.is_bad(AssetId([3; 16])));
    assert!(rt.clips.get(b).is_some());
}

/// Round 1, I4: a download that finishes after its community was forgotten keeps nothing.
#[test]
fn a_download_finishing_after_forget_keeps_nothing() {
    let rt = Runtime::new(ClipStore::memory());
    let a = AssetId([1; 16]);
    lock(&rt.st).plan_rows.insert(C, vec![(a, [1; 32], 4)]);
    let claimed = rt.claim(rt.plan(Instant::now()));
    assert_eq!(claimed.len(), 1);
    let generation = claimed[0].4;
    let _ = rt.forget_community(C, &[], || {});
    let nothing = || panic!("a clip that is not kept is not published");
    let pcm = || -> Arc<[i16]> { Arc::from(vec![1i16; 4]) };
    assert_eq!(rt.keep_download(C, a, pcm(), generation, nothing), None);
    assert!(rt.clips.get(a).is_none());
    // A community the list no longer names keeps nothing either.
    let b = AssetId([2; 16]);
    let other = CommunityId([2; 16]);
    lock(&rt.st).known = Some(HashSet::new());
    assert_eq!(rt.keep_download(other, b, pcm(), 0, nothing), None);
    lock(&rt.st).known = Some([other].into());
    let published = AtomicUsize::new(0);
    let kept = rt.keep_download(other, b, pcm(), 0, || {
        published.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(kept, Some(false), "kept, with no catalog read in flight");
    assert_eq!(
        published.load(Ordering::SeqCst),
        1,
        "a kept clip is published once"
    );
}

/// A catalog read and a download's own publish never end with the older one last: a read that looked at the clip
/// store before a download wrote it either lands before the download publishes, or does not land at all, and then the
/// download says the catalog is to be read again. Published in the other order, the read's older `cached = false`
/// came after the download's `cached = true`, and the sound stayed shown as not downloaded although its clip was held
/// (likely the `timed_out_member_cannot_add_or_play` timeout of the client tests: the race is proven, its part in that
/// failure is inferred); a blob that failed validation stayed shown as still loading the same way.
#[test]
fn a_catalog_publish_never_overwrites_the_download_it_did_not_see() {
    let rt = Arc::new(Runtime::new(ClipStore::memory()));
    for round in 0..2_000u32 {
        // A community and a sound of their own each round, so every read of the store is as short as the first.
        let community = CommunityId(std::array::from_fn(|i| round.to_be_bytes()[i % 4]));
        let a = AssetId(community.0);
        let fails = round % 2 == 1;
        // Every publish of what the store holds of the sound (cached, bad), in order.
        let published = Arc::new(Mutex::new(Vec::new()));
        // The catalog read is under way when the download ends.
        let read = rt.start_read(community).seq;
        let start = Arc::new(std::sync::Barrier::new(2));
        let download = {
            let (rt, log, start) = (rt.clone(), published.clone(), start.clone());
            std::thread::spawn(move || {
                start.wait();
                if fails {
                    rt.mark_bad_download(community, a, || lock(&log).push((false, true)))
                } else {
                    let pcm: Arc<[i16]> = Arc::from(vec![1i16; 4]);
                    rt.keep_download(community, a, pcm, 0, || lock(&log).push((true, false)))
                        .expect("the clip is kept")
                }
            })
        };
        start.wait();
        let (cached, bad) = rt.clips.status(community);
        let seen = (cached.contains(&a), bad.contains(&a));
        let landed = rt.end_read(community, read, |_| lock(&published).push(seen));
        let again = download.join().expect("the download ends");
        let held = (rt.clips.get(a).is_some(), rt.clips.is_bad(a));
        assert_eq!(held, (!fails, fails));
        let published = lock(&published).clone();
        assert_eq!(
            published.last(),
            Some(&held),
            "round {round}: the last publish is older than the store: {published:?}"
        );
        assert!(
            landed || again,
            "round {round}: the catalog read did not land and nothing reads the catalog again"
        );
    }
}

/// Of the catalog reads running beside each other, one that ends after a newer one has landed publishes nothing and
/// changes nothing; nor does one whose community was forgotten while it read.
#[test]
fn a_catalog_read_ending_after_a_newer_one_does_not_land() {
    let rt = Runtime::new(ClipStore::memory());
    let (older, newer) = (rt.start_read(C).seq, rt.start_read(C).seq);
    assert!(rt.end_read(C, newer, |st| {
        st.plan_rows.insert(C, vec![(AssetId([1; 16]), [1; 32], 4)]);
    }));
    assert!(!rt.end_read(C, older, |_| panic!("the older read publishes nothing")));
    assert_eq!(lock(&rt.st).plan_rows[&C].len(), 1, "the newer rows stay");
    // In order, every read lands; another community's reads are its own.
    let (first, second) = (rt.start_read(C).seq, rt.start_read(C).seq);
    assert!(rt.end_read(C, first, |_| {}));
    assert!(rt.end_read(C, second, |_| {}));
    let other = CommunityId([2; 16]);
    let (theirs, ours) = (rt.start_read(other).seq, rt.start_read(C).seq);
    assert!(rt.end_read(C, ours, |_| {}));
    assert!(rt.end_read(other, theirs, |_| {}));
    // A read in flight when its community is forgotten does not land after that; the next read of it does.
    let late = rt.start_read(C).seq;
    let _ = rt.forget_community(C, &[], || {});
    assert!(!rt.end_read(C, late, |_| panic!(
        "a forgotten community's catalog is not published"
    )));
    let next = rt.start_read(C).seq;
    assert!(rt.end_read(C, next, |_| {}));
}

/// Review M8: a community forgotten and joined again at once shows the catalog read after the join. That read runs
/// beside the forgetting, and its catalog queues behind the removal of the old one: in the other order the removal
/// would take the new catalog away, and the picker would stay empty until the next read.
#[test]
fn a_catalog_read_beside_a_forget_is_shown_after_the_removal() {
    let rt = Arc::new(Runtime::new(ClipStore::memory()));
    // What is published, in order: the catalog a person sees is the last.
    let published = Arc::new(Mutex::new(Vec::new()));
    let mut read = None;
    let remove = || {
        // The next read starts while the removal is being queued, and gets time to publish before it if it can.
        // The time counts from where the thread runs, which on a loaded machine may be long after it was made.
        let (running, runs) = std::sync::mpsc::channel();
        let (done, ended) = std::sync::mpsc::channel();
        let (rt, log) = (rt.clone(), published.clone());
        read = Some(std::thread::spawn(move || {
            let _ = running.send(());
            let seq = rt.start_read(C).seq;
            let landed = rt.end_read(C, seq, |_| lock(&log).push("the new catalog"));
            let _ = done.send(());
            landed
        }));
        runs.recv().expect("the read's thread runs");
        let _ = ended.recv_timeout(Duration::from_millis(200));
        lock(&published).push("no catalog");
    };
    let _ = rt.forget_community(C, &[], remove);
    let landed = read.expect("a read ran").join().expect("the read ends");
    assert!(
        landed,
        "a read started after the community was forgotten lands"
    );
    assert_eq!(*lock(&published), ["no catalog", "the new catalog"]);
}

/// A favourite written to the prefs makes the catalog reads in flight older, as a download's write does: one that
/// read the prefs before the write does not land over the star, and its community's catalog is read again. Only the
/// written community's reads for a star pressed here; every community's for a synced key.
#[test]
fn a_favourite_written_makes_the_catalog_reads_in_flight_older() {
    let rt = Runtime::new(ClipStore::memory());
    let other = CommunityId([2; 16]);
    let (ours, theirs) = (rt.start_read(C).seq, rt.start_read(other).seq);
    let published = AtomicUsize::new(0);
    let again = rt.favourites_written(Some(C), || {
        published.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(again, vec![C], "the read in flight is read again");
    assert_eq!(published.load(Ordering::SeqCst), 1);
    assert!(!rt.end_read(C, ours, |_| panic!(
        "a read from before the star publishes nothing"
    )));
    assert!(rt.end_read(other, theirs, |_| {}));
    // With no read in flight, nothing is read again; a read started after the write lands.
    assert!(rt.favourites_written(Some(C), || {}).is_empty());
    let after = rt.start_read(C).seq;
    assert!(rt.end_read(C, after, |_| {}));
    // A synced key: the reads in flight of every community.
    let (ours, theirs) = (rt.start_read(C).seq, rt.start_read(other).seq);
    let again: HashSet<CommunityId> = rt.favourites_written(None, || {}).into_iter().collect();
    assert_eq!(again, [C, other].into());
    assert!(!rt.end_read(C, ours, |_| panic!("an older read landed")));
    assert!(!rt.end_read(other, theirs, |_| panic!("an older read landed")));
}

/// How long a call made on the UI thread may take while a clip write is held open. A free lock, a preference written
/// and a queued publish take a few milliseconds, and the bound leaves a loaded runner room; a call that waits for the
/// held write never returns within it.
const UI_BOUND: Duration = Duration::from_secs(5);

/// `f` on a thread of its own, as a click handler runs on the UI thread: its answer, if it returned within
/// [`UI_BOUND`].
fn within_bound<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(UI_BOUND).ok()
}

/// A download of `asset` of `community` at the end of its fetch, on a thread of its own: it has the state lock and
/// waits in the clip store, whose connection the caller holds ([`ClipStore::busy`]). Answers what
/// [`Runtime::keep_download`] answers once the caller lets the store go.
fn download_held_in_the_store(
    rt: &Arc<Runtime>,
    community: CommunityId,
    asset: AssetId,
) -> std::thread::JoinHandle<Option<bool>> {
    let download = {
        let rt = rt.clone();
        std::thread::spawn(move || {
            rt.keep_download(community, asset, Arc::from(vec![1i16; 4]), 0, || {})
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.st.try_lock().is_ok() {
        assert!(
            Instant::now() < deadline,
            "the download never took the state lock"
        );
        std::thread::yield_now();
    }
    download
}

/// An offline client's `Inner`, what it publishes, and the state that is applied to: `community`'s catalog lists
/// `asset`, not downloaded and not starred.
fn offline_listing(
    community: CommunityId,
    asset: AssetId,
) -> (
    Arc<Inner>,
    crate::client::tests::Published,
    crate::state::AppState,
    tempfile::TempDir,
) {
    let rows = vec![CatalogRow {
        asset,
        blob: [8; 32],
        size: 100,
        name: "airhorn".into(),
        icon: "📯".into(),
        duration_ms: 1_500,
        uploader: BOB,
        suffix: 0,
        edit_rev: 0,
        editor: None,
    }];
    let mut state = crate::state::AppState::default();
    state.soundboard.catalogs.insert(
        community,
        Catalog {
            entries: entries_of(&rows, &HashSet::new(), &HashSet::new(), |_| false),
            complete: true,
            live_refs: 1,
            editable: false,
            removed: Default::default(),
        },
    );
    let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let (inner, published, dir) = crate::client::tests::offline_inner(store, state.clone());
    (inner, published, state, dir)
}

/// PR #341 review: a catch-up that reads a stop while its frame still waits on the group's lane (the frame is then
/// skipped, its seq read already) stops the play that sounds now; a play it reads is still never played (rule 1).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_caught_up_stop_ends_the_play_that_sounds() {
    const G: [u8; 16] = [0x33; 16];
    let a = AssetId([7; 16]);
    let (_, _, mut state, _dir) = offline_listing(C, a);
    state.voice.call.phase = crate::calls::CallPhase::In;
    state.voice.call.group_id = Some(G);
    state.voice.call.community = Some(C);
    let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    let (inner, _published, _dir) = crate::client::tests::offline_inner(store, state);
    let rt = inner.soundboard();
    rt.clips.put(C, a, Arc::from(vec![0i16; 10])).unwrap();
    let now_s = inner.api().server_now_s();
    let sounds = |rt: &Runtime| lock(&rt.st).playing.get(&ALICE).map(|(p, _)| *p);
    on_play(&inner, G, row(ALICE, Some(a), 1, now_s), Source::CatchUp);
    assert_eq!(sounds(rt), None, "a play read late is not played");
    on_play(&inner, G, row(ALICE, Some(a), 2, now_s), Source::Frame);
    assert_eq!(sounds(rt), Some(PlayId([2; 16])), "a live play is");
    on_play(&inner, G, row(ALICE, None, 2, now_s), Source::CatchUp);
    assert_eq!(sounds(rt), None, "its stop, read by a catch-up, ends it");
}

/// Review I1: a star is pressed on the UI thread. It does not wait for a clip write: a download holds the state lock
/// across its write to the clip store, which waits up to 10 s for the core's writes to the same database file. Nor
/// does the publish of a synced favourite's star ([`favourites_changed`]), which ran under the lock every synced
/// setter takes on the UI thread. The star shows while the clip is still being written.
#[test]
fn a_star_pressed_during_a_clip_write_does_not_wait_for_it() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let _entered = runtime.enter();
    let a = AssetId([7; 16]);
    let (inner, mut published, mut state, _dir) = offline_listing(C, a);
    let rt = inner.soundboard().clone();
    let busy = rt.clips.busy();
    let download = download_held_in_the_store(&rt, C, a);
    let pressed = {
        let soundboard = Soundboard {
            inner: inner.clone(),
        };
        within_bound(move || soundboard.set_favourite(C, a, true)).is_some()
    };
    let synced = {
        let inner = inner.clone();
        within_bound(move || favourites_changed(&inner)).is_some()
    };
    published.apply(&mut state);
    let starred = state.soundboard.catalogs[&C].entries[0].favourite;
    drop(busy);
    assert_eq!(
        download.join().expect("the download ends"),
        Some(false),
        "the clip is kept, with no catalog read in flight"
    );
    assert!(pressed, "a star press waited for a clip write");
    assert!(synced, "a synced favourite waited for a clip write");
    assert!(
        starred,
        "the star does not show while the clip is being written"
    );
}

/// A catalog read that starts while a download writes its clip is counted before the write is: it does not land over
/// the download's own publish, and the download says the catalog is to be read again. Its start does not wait for the
/// write either.
#[test]
fn a_catalog_read_started_during_a_clip_write_is_read_again() {
    let rt = Arc::new(Runtime::new(ClipStore::memory()));
    let a = AssetId([1; 16]);
    let busy = rt.clips.busy();
    let download = download_held_in_the_store(&rt, C, a);
    let started = {
        let rt = rt.clone();
        within_bound(move || rt.start_read(C).seq)
    };
    drop(busy);
    let again = download.join().expect("the download ends");
    let read = started.expect("a catalog read's start waited for a clip write");
    assert_eq!(
        again,
        Some(true),
        "the read started before the write was counted: the catalog is read again"
    );
    assert!(!rt.end_read(C, read, |_| panic!(
        "a read counted before the clip write publishes nothing"
    )));
    let next = rt.start_read(C).seq;
    assert!(rt.end_read(C, next, |_| {}));
}

/// An offline client's `Inner` and what it publishes: no catalog is published, and its core answers an empty catalog
/// for every community.
fn offline() -> (
    Arc<Inner>,
    crate::client::tests::Published,
    tempfile::TempDir,
) {
    let store = Arc::new(Mutex::new(rusqlite::Connection::open_in_memory().unwrap()));
    crate::client::tests::offline_inner(store, crate::state::AppState::default())
}

/// Waits until what `published` holds, applied to `state`, shows a catalog of `community`: only a catalog read that
/// landed publishes one.
async fn catalog_published(
    published: &mut crate::client::tests::Published,
    state: &mut crate::state::AppState,
    community: CommunityId,
    what: &str,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        published.apply(state);
        if state.soundboard.catalogs.contains_key(&community) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Review M1: a batch of favourites another device set publishes the stars once, not once per key. Every publish is
/// counted in the read order ([`Runtime::favourites_written`]), so the count is the numbers it used up. The batches
/// go through the sync area's worker, which applies them one at a time: once the last batch's star shows, every publish
/// of the batch before it has been made. The star may show before the last batch's own publish is counted (a queued
/// publish reads the prefs when it is applied), so the test waits for that count too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_of_synced_favourites_is_published_once() {
    const SETTINGS_SECTION: u8 = 4;
    let last = AssetId([9; 16]);
    let (inner, mut published, mut state, _dir) = offline_listing(C, last);
    let rt = inner.soundboard();
    let first = rt.start_read(C).seq;
    assert!(rt.end_read(C, first, |_| {}), "no read is in flight");
    let batch = [1u8, 2, 3].map(|i| favourite_key(C, AssetId([i; 16])));
    for keys in [&batch[..], &[favourite_key(C, last)][..]] {
        {
            let mut core = lock(inner.engine().core());
            for key in keys {
                core.sync_setting_record(key, Some("1"), now_ms())
                    .expect("the account's record holds the favourite");
            }
        }
        let rows = keys
            .iter()
            .map(|k| Value::Array(vec![Value::Text(k.clone()), Value::Text("1".into())]))
            .collect();
        crate::features::sync::on_applied(&inner, SETTINGS_SECTION, Value::Array(rows).encode());
    }
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        published.apply(&mut state);
        let starred = state.soundboard.catalogs[&C].entries[0].favourite;
        // A write counts every number up to its own as shown.
        if starred && lock(&rt.order)[&C].superseded(first + 2) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the last star shows: {starred}; the second publish is not counted"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    for key in &batch {
        assert_eq!(inner.prefs().get::<String>(key).as_deref(), Some("1"));
    }
    let publishes = rt.start_read(C).seq - first - 1;
    assert_eq!(publishes, 2, "one publish for each of the two batches");
}

/// Review M5: a favourite written while a catalog read is in flight has that community's catalog read again
/// ([`publish_favourites`]). The read in flight does not land, and it may have carried another change than the star:
/// here only the second read publishes the community's catalog. A star pressed here reads its own community again, a
/// synced favourite every community with a read in flight.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_favourite_written_beside_a_catalog_read_reads_the_catalog_again() {
    let (inner, mut published, _dir) = offline();
    let rt = inner.soundboard();
    let mut state = crate::state::AppState::default();
    let other = CommunityId([2; 16]);
    let soundboard = Soundboard {
        inner: inner.clone(),
    };
    let in_flight = rt.start_read(C).seq;
    soundboard.set_favourite(C, AssetId([7; 16]), true);
    assert!(!rt.end_read(C, in_flight, |_| panic!(
        "a read from before the star publishes nothing"
    )));
    catalog_published(
        &mut published,
        &mut state,
        C,
        "the catalog was not read again after the star",
    )
    .await;
    assert!(
        !state.soundboard.catalogs.contains_key(&other),
        "a star reads only its own community again"
    );
    let in_flight = rt.start_read(other).seq;
    favourites_changed(&inner);
    assert!(!rt.end_read(other, in_flight, |_| panic!(
        "a read from before the synced favourite publishes nothing"
    )));
    catalog_published(
        &mut published,
        &mut state,
        other,
        "the catalog was not read again after the synced favourite",
    )
    .await;
}

/// Review M5: a download that ends while a catalog read is in flight reads the catalog again ([`downloaded`]), for a
/// clip kept and for a blob that failed validation. The read in flight does not land, and it may have carried another
/// change than the clip: here only the second read publishes the community's catalog. With no read in flight nothing
/// is read again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_ending_beside_a_catalog_read_reads_the_catalog_again() {
    let (inner, mut published, _dir) = offline();
    let rt = inner.soundboard();
    let mut state = crate::state::AppState::default();
    let clip = || -> Option<Arc<[i16]>> { Some(Arc::from(vec![1i16; 4])) };
    for (community, pcm) in [(C, clip()), (CommunityId([2; 16]), None)] {
        let a = AssetId(community.0);
        downloaded(&inner, community, a, 0, pcm.clone()).await;
        published.apply(&mut state);
        assert!(
            !state.soundboard.catalogs.contains_key(&community),
            "no catalog read was in flight: nothing is read again"
        );
        let in_flight = rt.start_read(community).seq;
        downloaded(&inner, community, a, 0, pcm.clone()).await;
        assert!(!rt.end_read(community, in_flight, |_| panic!(
            "a read from before the download's write publishes nothing"
        )));
        // The download waits for its own second read, so that read's publish is queued by now.
        published.apply(&mut state);
        assert!(
            state.soundboard.catalogs.contains_key(&community),
            "the catalog was not read again after the download (kept: {})",
            pcm.is_some()
        );
        assert_eq!(
            (rt.clips.get(a).is_some(), rt.clips.is_bad(a)),
            (pcm.is_some(), pcm.is_none())
        );
    }
}

/// Round 1, m2: a join that keeps failing backs off (10 s doubling to 10 min) and stops on a final refusal.
#[test]
fn join_retry_backs_off_and_stops_on_terminal_codes() {
    assert_eq!(next_join_retry(None), JOIN_RETRY);
    assert_eq!(next_join_retry(Some(JOIN_RETRY)), JOIN_RETRY * 2);
    let mut d = None;
    for _ in 0..20 {
        d = Some(next_join_retry(d));
    }
    assert_eq!(d, Some(JOIN_RETRY_MAX));
    assert!(join_error_terminal(403));
    assert!(join_error_terminal(404));
    for s in [0, 409, 429, 500, 503] {
        assert!(!join_error_terminal(s), "{s}");
    }
}

#[test]
fn an_icon_list_error_is_not_a_complete_read() {
    assert_eq!(read_outcome(&[Err(Some(503)), Ok(()), Ok(())]), Read::Retry);
    assert_eq!(read_outcome(&[Ok(()), Ok(()), Err(None)]), Read::Retry);
    assert_eq!(read_outcome(&[Ok(()), Ok(()), Ok(())]), Read::Done);
}

#[test]
fn a_refused_list_is_final() {
    assert_eq!(read_outcome(&[Ok(()), Err(Some(403)), Ok(())]), Read::Final);
    assert_eq!(
        read_outcome(&[Err(Some(503)), Err(Some(404)), Ok(())]),
        Read::Final
    );
}

/// A failed read is run again after the join backoff, until it completes.
#[tokio::test]
async fn a_failed_icon_list_read_is_retried_until_the_catalog_completes() {
    let reads = AtomicUsize::new(0);
    let waits = std::sync::Mutex::new(Vec::new());
    let done = read_until_complete(
        || async {
            if reads.fetch_add(1, Ordering::SeqCst) >= 1 {
                Read::Done
            } else {
                Read::Retry
            }
        },
        |d| {
            waits.lock().unwrap().push(d);
            async {}
        },
    )
    .await;
    assert_eq!(done, Read::Done);
    assert_eq!(reads.load(Ordering::SeqCst), 2);
    assert_eq!(*waits.lock().unwrap(), vec![JOIN_RETRY]);
}

/// A list that never reads stops after three tries; nothing re-arms it until the next ready or op 54 (the caller keeps
/// the community in `reconciled`, which the tick consults).
#[tokio::test]
async fn a_list_that_always_fails_stops_after_three_tries() {
    let reads = AtomicUsize::new(0);
    let waits = std::sync::Mutex::new(Vec::new());
    let done = read_until_complete(
        || async {
            reads.fetch_add(1, Ordering::SeqCst);
            Read::Retry
        },
        |d| {
            waits.lock().unwrap().push(d);
            async {}
        },
    )
    .await;
    assert_eq!(done, Read::Retry);
    assert_eq!(reads.load(Ordering::SeqCst), 3);
    assert_eq!(*waits.lock().unwrap(), vec![JOIN_RETRY, JOIN_RETRY * 2]);
}

/// A refusal (403/404) ends the tries at once.
#[tokio::test]
async fn a_refused_list_is_not_retried() {
    let reads = AtomicUsize::new(0);
    let done = read_until_complete(
        || async {
            reads.fetch_add(1, Ordering::SeqCst);
            Read::Final
        },
        |_| async { panic!("no wait after a refusal") },
    )
    .await;
    assert_eq!(done, Read::Final);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

/// A signed-up client over a scripted socket (up) in a community of its own, whose reads the test answers.
fn scripted() -> Scripted {
    scripted_as(crate::state::AppState::default())
}

type Scripted = (
    Arc<Inner>,
    crate::client::tests::Published,
    Arc<crate::sync::requests::script::Script>,
    CommunityId,
    tempfile::TempDir,
);

/// [`scripted`], showing `state`.
fn scripted_as(state: crate::state::AppState) -> Scripted {
    let (store, _) = crate::client::tests::seeded_community_store();
    let (inner, published, dir) = crate::client::tests::offline_inner(store, state);
    let script = Arc::new(crate::sync::requests::script::Script::default());
    // The offline client's API has a socket of its own.
    let socket = inner.api().socket().clone();
    socket.attach_sink(Some(
        script.clone() as Arc<dyn crate::sync::requests::RequestSink>
    ));
    socket.on_ready("one".into());
    let community = CommunityId(crate::client::tests::SEED_COMMUNITY);
    (inner, published, script, community, dir)
}

/// Answers the `n`th request of `script`, which asks for the list `path`.
async fn answer(
    inner: &Arc<Inner>,
    script: &crate::sync::requests::script::Script,
    n: usize,
    path: &str,
    status: u16,
    body: &[u8],
) {
    let (id, _) = script.request(n).await;
    assert!(script.route(n).ends_with(path), "request {n} asks {path}");
    inner
        .api()
        .socket()
        .on_response(&crate::sync::requests::script::response(id, status, body));
}

/// `[]`, an empty list.
const EMPTY: &[u8] = &[0x80];

/// The number of lines about an instance without the edit routes in the log so far. Only
/// [`an_older_host_has_no_edits`] causes any.
fn too_old_lines() -> usize {
    let logs = crate::features::avatars::tests::capture();
    let lines = logs.0.lock().unwrap();
    lines
        .iter()
        .filter(|l| l.contains("too old for edits"))
        .count()
}

/// An instance older than the edit routes answers `404` without an error body: no sound can be edited, which is said in
/// the log once and not at every read, and the sounds are there as before. The instance's own `404` (no such community,
/// or not a member) says nothing about its age.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_host_has_no_edits() {
    let _ = too_old_lines();
    let (inner, mut published, script, c, _dir) = scripted();
    let mut state = crate::state::AppState::default();
    // One reference, whose record is still on its way.
    let refs = Value::Array(vec![Value::Array(vec![
        Value::Bytes(vec![8; 32]),
        Value::Bytes(vec![0xb0; 16]),
        Value::Bytes(vec![0xd0; 16]),
        Value::Uint(1_800_000_000),
        Value::Uint(4_016),
        Value::Uint(1),
    ])])
    .encode();
    let not_found = crate::sync::requests::script::refusal("E_NOT_FOUND", None);
    let rounds: [(u16, &[u8], bool, usize); 6] = [
        (404, b"404 page not found\n", false, 1),
        (404, b"404 page not found\n", false, 1),
        (404, &not_found, false, 1),
        // The instance was upgraded.
        (200, EMPTY, true, 1),
        (404, &not_found, true, 1),
        // An answer the core refuses whole holds up nothing either.
        (200, b"no list", true, 1),
    ];
    for (round, (status, body, editable, lines)) in rounds.into_iter().enumerate() {
        let read = {
            let inner = inner.clone();
            tokio::spawn(async move { refresh_list(&inner, c).await })
        };
        let n = round * 4;
        answer(&inner, &script, n, "/assets?kind=1", 200, EMPTY).await;
        answer(&inner, &script, n + 1, "/assets?kind=3", 200, EMPTY).await;
        answer(&inner, &script, n + 2, "/assets?kind=0", 200, &refs).await;
        answer(&inner, &script, n + 3, "/asset-edits?kind=0", status, body).await;
        assert_eq!(read.await.unwrap(), Read::Done, "round {round}");
        published.apply(&mut state);
        let catalog = &state.soundboard.catalogs[&c];
        assert_eq!(catalog.live_refs, 1, "round {round}: the sounds");
        assert_eq!(catalog.editable, editable, "round {round}");
        assert_eq!(too_old_lines(), lines, "round {round}: said once");
    }
}

/// Reads of one list run beside each other: an answer asked for earlier does not go in over a later one, for the
/// references and for the edits, and one the core refused does not stand in an earlier one's way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_list_never_goes_in_over_a_newer_one() {
    let rt = Runtime::new(ClipStore::memory());
    for list in [SoundList::References, SoundList::Edits] {
        let (first, second) = (rt.list_asked(C, list), rt.list_asked(C, list));
        let other = rt.list_asked(CommunityId([2; 16]), list);
        assert_eq!(
            rt.list_in(C, list, second, || Err::<(), _>("bad")),
            Err("bad")
        );
        let third = rt.list_asked(C, list);
        assert_eq!(rt.list_in(C, list, first, || Ok::<_, ()>(1)), Ok(Some(1)));
        assert_eq!(rt.list_in(C, list, third, || Ok::<_, ()>(3)), Ok(Some(3)));
        assert_eq!(
            rt.list_in(C, list, second, || -> Result<i32, ()> {
                panic!("an older answer went in")
            }),
            Ok(None)
        );
        assert_eq!(
            rt.list_in(CommunityId([2; 16]), list, other, || Ok::<_, ()>(4)),
            Ok(Some(4)),
            "another community's reads are its own"
        );
    }
    // And through the reads themselves: the edit list asked for last is answered first.
    let (inner, _published, script, c, _dir) = scripted();
    let read = |inner: &Arc<Inner>| {
        let inner = inner.clone();
        tokio::spawn(async move { read_edits(&inner, c).await })
    };
    let older = read(&inner);
    script.request(0).await;
    let newer = read(&inner);
    script.request(1).await;
    answer(&inner, &script, 1, "/asset-edits?kind=0", 200, EMPTY).await;
    assert!(newer.await.unwrap().is_ok());
    // Not even decoded: it would be refused.
    answer(&inner, &script, 0, "/asset-edits?kind=0", 200, b"older").await;
    assert!(older.await.unwrap().is_ok());
}

/// Who removed a sound: a hint counts once the list no longer names the sound, the first one, and is forgotten when the
/// sound is listed again.
#[test]
fn a_remove_hint_names_somebody_only_for_a_sound_that_is_gone() {
    let rt = Runtime::new(ClipStore::memory());
    let (a, b) = (AssetId([1; 16]), AssetId([2; 16]));
    assert!(!rt.hinted(C, &[(a.0, ALICE.0)]), "still listed");
    let none = HashSet::new();
    rt.sounds_listed(C, &none, &[a, b]);
    assert_eq!(rt.gone(C, a), Some(None), "the hint before was not kept");
    assert!(rt.hinted(C, &[(a.0, ALICE.0), (a.0, BOB.0)]));
    assert!(!rt.hinted(C, &[(a.0, BOB.0)]), "the first one says it");
    assert_eq!(rt.gone(C, a), Some(Some(ALICE)));
    assert_eq!(rt.gone(C, b), Some(None));
    // This device's own remove names its account, also when the list was read first.
    let before = rt.list_asked(C, SoundList::References);
    rt.removed_here(C, b, Some(BOB));
    assert_eq!(rt.gone(C, b), Some(Some(BOB)));
    // A list asked for before the remove can still name the sound: it does not go in.
    let older = rt.list_in(C, SoundList::References, before, || Ok::<_, ()>(()));
    assert_eq!(older, Ok(None));
    // A list without them says nothing new, another community's says nothing here, and one with the sound does.
    rt.sounds_listed(C, &none, &[]);
    rt.sounds_listed(CommunityId([2; 16]), &[a, b].into(), &[]);
    assert_eq!(rt.removers(C), BTreeMap::from([(a, ALICE), (b, BOB)]));
    rt.sounds_listed(C, &[b].into(), &[]);
    assert_eq!((rt.gone(C, b), rt.gone(C, a)), (None, Some(Some(ALICE))));
    assert_eq!(rt.gone(CommunityId([2; 16]), a), None);
    rt.forget_community(C, &[], || {});
    assert_eq!(rt.gone(C, a), None);
}

/// An edit is saved only when the lists show it, whatever the instance answered; a refusal is told only when they do
/// not, and "offline" never once the edit went out.
#[test]
fn what_became_of_an_edit_is_what_the_lists_say() {
    use EditError::*;
    let row = |edit_rev, editor| {
        Ok(CatalogRow {
            asset: AssetId([7; 16]),
            blob: [8; 32],
            size: 100,
            name: "airhorn".into(),
            icon: "📯".into(),
            duration_ms: 1_500,
            uploader: BOB,
            suffix: 0,
            edit_rev,
            editor,
        })
    };
    let (me, bob) = (Some(ALICE), Some(BOB));
    // `(PUT, the sound listed since, this edit's words by this account, the outcome)`, of an edit made on 4.
    let cases = [
        (Ok(5), row(5, me), true, Ok(())),
        // The first answer was lost, or nothing answers but the lists; the second try was refused.
        (Err(409), row(5, me), true, Ok(())),
        (Err(0), row(5, me), true, Ok(())),
        (Err(429), row(5, me), true, Ok(())),
        (Err(403), row(5, me), true, Ok(())),
        // The words were there before: nothing was saved.
        (Err(500), row(4, me), true, Err(Other)),
        (Ok(5), row(4, me), true, Err(Other)),
        // A 200 for an edit nobody takes, one whose number is somebody else's edit, one for nothing at all.
        (Ok(5), row(5, None), false, Err(Other)),
        (Ok(5), row(5, bob), false, Err(Changed { by: bob })),
        (Ok(1), row(4, None), false, Err(Other)),
        (Ok(0), row(4, bob), false, Err(Other)),
        // Another edit came first, or at once after this one; it may wait for its editor's history.
        (Err(409), row(5, bob), false, Err(Changed { by: bob })),
        (Err(409), row(5, None), false, Err(Changed { by: None })),
        (Ok(5), row(6, bob), false, Err(Changed { by: bob })),
        (Err(403), row(5, bob), false, Err(Forbidden)),
        (Err(429), row(4, None), false, Err(Other)),
        (Err(403), Err(Offline), false, Err(Forbidden)),
        (
            Err(404),
            Err(Removed { by: bob }),
            false,
            Err(Removed { by: bob }),
        ),
        (Ok(5), Err(Offline), false, Err(Other)),
    ];
    for (n, (put, after, own, want)) in cases.into_iter().enumerate() {
        let told = put_outcome(4, put, after, own);
        assert!(told == want, "case {n}: {told:?}");
    }
}

/// Whose history is fetched: each user once in a run, and one it was in vain for only with another list of theirs. The
/// one worker looks at a community once more if it was named meanwhile, however often.
#[test]
fn a_history_in_vain_is_not_fetched_again_with_the_same_list() {
    let other = CommunityId([2; 16]);
    let mut h = Histories::default();
    assert!(h.want(C), "the worker starts");
    assert_eq!(h.next(), Some(C));
    for _ in 0..3 {
        assert!(!h.want(C), "it runs");
    }
    assert!(!h.want(other));
    assert_eq!((h.next(), h.next(), h.next()), (Some(C), Some(other), None));
    assert!(h.want(C), "it had ended");

    let (alice, bob) = (ALICE.0, BOB.0);
    let mut tried = HashSet::new();
    let due = [(alice, None), (bob, Some(3))];
    assert_eq!(h.pick(&due, &tried), Some(due[0]));
    // A failure of this device's own store says nothing about the history.
    h.refused(alice, None, "E_CORE_STORAGE");
    assert_eq!(h.pick(&due, &tried), Some(due[0]));
    h.refused(alice, None, "E_DEVICE_LIST_STALE");
    assert_eq!(h.pick(&due, &tried), Some(due[1]));
    tried.insert(bob);
    assert_eq!(h.pick(&due, &tried), None);
    // A list of Alice's came.
    let due = [(alice, Some(1)), (bob, Some(3))];
    assert_eq!(h.pick(&due, &tried), Some(due[0]));
    h.refused(alice, Some(1), "E_CREDENTIAL");
    assert_eq!(h.pick(&due, &tried), None);
    assert_eq!(h.pick(&[(alice, Some(2))], &tried), Some((alice, Some(2))));
}

/// An edit list the instance is too busy or too broken to give is read again; one it has not is not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_edit_list_that_fails_for_now_is_read_again() {
    let (inner, _published, script, c, _dir) = scripted();
    let coded = |code| crate::sync::requests::script::refusal(code, None);
    let mut n = 0;
    for (status, body, told) in [
        (502, b"bad gateway".to_vec(), Read::Retry),
        (500, coded("E_INTERNAL"), Read::Retry),
        (429, b"slow down".to_vec(), Read::Retry),
        (404, coded("E_NOT_FOUND"), Read::Done),
    ] {
        let read = {
            let inner = inner.clone();
            tokio::spawn(async move { refresh_list(&inner, c).await })
        };
        for (list, answered) in [("kind=1", EMPTY), ("kind=3", EMPTY), ("kind=0", EMPTY)] {
            answer(
                &inner,
                &script,
                n,
                &format!("/assets?{list}"),
                200,
                answered,
            )
            .await;
            n += 1;
        }
        // However often the socket layer asks by itself before it gives up.
        while !read.is_finished() {
            let asked = tokio::time::timeout(Duration::from_millis(200), script.request(n)).await;
            if asked.is_ok() {
                answer(&inner, &script, n, "/asset-edits?kind=0", status, &body).await;
                n += 1;
            }
        }
        assert_eq!(read.await.unwrap(), told, "{status}");
    }
}

/// An edit whose lists the instance does not answer in time ends without a `PUT`, and is "offline" only if this device
/// is.
#[tokio::test(start_paused = true)]
async fn a_slow_instance_is_not_offline() {
    let mut state = crate::state::AppState::default();
    state.connection.status = crate::state::ConnectionStatus::Online;
    let (inner, _published, _script, c, _dir) = scripted_as(state);
    let started = tokio::time::Instant::now();
    let told = edit_flow(&inner, c, AssetId([7; 16]), 0, "Rimshot", "🥁".into()).await;
    assert_eq!(told, Err(EditError::Other));
    assert!(
        started.elapsed() >= EDIT_READ_MAX,
        "{:?}",
        started.elapsed()
    );
}

/// Neither an error nor what is logged of it says who.
#[test]
fn an_edit_error_names_nobody() {
    let shown = format!(
        "{:?} {:?}",
        EditError::Changed { by: Some(ALICE) },
        EditError::Removed { by: None }
    );
    assert_eq!(shown, "Changed { known: true } Removed { known: false }");
}
