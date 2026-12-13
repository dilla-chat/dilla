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
    // A backfilled stop is never applied.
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
    let (gone, tombstones) = rt.forget_community(C, &keys);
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
    let events = rt.drop_entries(C, &[a]);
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
