//! Soundboard plan Task 8's client tests against a real dillad (dilla-testhost): the assets group's lifecycle (created
//! lazily, the creation race's loser joining the winner, a new member and a new device joining it by external commit),
//! adding, the cap, removing, a timed-out member, and a play reaching the other device through the gate.
//!
//! Needs `target/dilla-testhost` and the WASI core; the tests are `#[ignore]`d:
//! `cargo test -p dilla-client --test soundboard -- --ignored --test-threads=1`.

use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::moderation::TimeoutLength;
use dilla_client::features::roles::{RolePatch, perm};
use dilla_client::features::soundboard::clip::{MAX_SAMPLES, SAMPLE_RATE, canonical_wav};
use dilla_client::features::soundboard::{
    AddError, AssetId, EditError, NewSound, PlayRefused, SoundEvent,
};
use dilla_client::state::soundboard::SoundEntry;
use dilla_client::state::voice::ShareSetting;
use dilla_client::state::{AppState, ChannelId, CommunityId, ConnectionStatus, UserId};
use dilla_client::testing::host::{
    Host, Person, advance_clock, asset_blobs, clear_session, community_with, delete_asset_as,
    second_device, send_remove_hint, sign_up, sign_up_ahead, start, start_host, start_sfu_host,
    wait_for,
};

const WAIT: Duration = Duration::from_secs(60);

fn sound(name: &str) -> NewSound {
    NewSound {
        clip: canonical_wav(&vec![1000i16; 4_800]),
        name: name.to_owned(),
        icon: "🔔".to_owned(),
        duration_ms: 100,
    }
}

/// A sound as long as a clip may be (10 s), for a test that stops a play: a play is only stoppable while it plays. Each
/// client's soundboard tick (`TICK`, 1 s) ages a play out after its length — the sender forgets its own play, so `stop()`
/// sends nothing, and the receiver forgets it, so a late stop matches nothing. With [`sound`]'s 100 ms, any tick between
/// the play and the stop ate the stop.
fn long_sound(name: &str) -> NewSound {
    NewSound {
        clip: canonical_wav(&vec![1000i16; MAX_SAMPLES]),
        name: name.to_owned(),
        icon: "🔔".to_owned(),
        duration_ms: (MAX_SAMPLES as u64 * 1000 / u64::from(SAMPLE_RATE)) as u32,
    }
}

/// `host` with alice (the owner) and bob in one community with a voice channel, `room`.
async fn people(tag: &'static str, sfu: bool) -> (Host, Person, Person, CommunityId) {
    people_with(tag, sfu, None).await
}

/// [`people`]; with `bob_ahead`, bob's device signed up with its clock that many seconds ahead, and the host's clock stays
/// before that time: his device-list entry is dated after every reference he makes.
async fn people_with(
    tag: &'static str,
    sfu: bool,
    bob_ahead: Option<u64>,
) -> (Host, Person, Person, CommunityId) {
    let host = tokio::task::spawn_blocking(move || {
        if sfu {
            start_sfu_host(tag)
        } else {
            start_host(tag, "127.0.0.1:0", None)
        }
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = sign_up(&host, &invite, "alice", "alice", tag).await;
    let bob = match bob_ahead {
        None => sign_up(&host, &invite, "bob", "bob", tag).await,
        Some(ahead) => sign_up_ahead(&host, &invite, "bob", "bob", tag, ahead).await,
    };
    tokio::task::spawn_blocking(move || {
        let c = community_with(&host, &alice, "sounds", &[&bob], &[(1, "room", None)]);
        if bob_ahead.is_none() {
            past_sign_ups(&host);
        }
        clear_session(&alice);
        clear_session(&bob);
        (host, alice, bob, CommunityId(c))
    })
    .await
    .unwrap()
}

/// The host's clock stands still at its start (dilladtest's fake clock) while the devices date their device-list
/// entries by the wall clock: it is moved past the sign-ups, so a reference made now is dated after its uploader's
/// device was added (a receiver judges an add by that).
fn past_sign_ups(host: &Host) {
    advance_clock(host, 300);
}

/// Waits until `c` publishes `community`'s catalog, complete (its assets group held and all three lists read), so an
/// add made next is not parked behind a list still arriving.
async fn catalog_read(c: &Client, community: CommunityId) -> std::sync::Arc<AppState> {
    wait_for(c, WAIT, "the catalog is read", |s| {
        s.soundboard
            .catalogs
            .get(&community)
            .is_some_and(|k| k.complete)
    })
    .await
}

/// What `community`'s published catalog shows of `asset`: whether it is listed, shown cached and shown bad, then
/// whether the catalog is complete and its live references. `None`: no catalog is published. No id and no name.
fn shown(
    s: &AppState,
    community: CommunityId,
    asset: AssetId,
) -> Option<(bool, bool, bool, bool, u32)> {
    s.soundboard.catalogs.get(&community).map(|k| {
        let e = k.entries.iter().find(|e| e.asset == asset);
        (
            e.is_some(),
            e.is_some_and(|e| e.cached),
            e.is_some_and(|e| e.bad),
            k.complete,
            k.live_refs,
        )
    })
}

/// Waits until `c` lists `asset` in `community`, its clip cached. A wait that ends unmet says what the catalog showed
/// and whether the clip was held: a sound never listed, one listed and never downloaded, and one downloaded but still
/// shown as not cached are three different faults, and a timeout that names none of them cannot be told apart in CI.
async fn cached(c: &Client, community: CommunityId, asset: AssetId) {
    let mut state = c.state();
    let met = tokio::time::timeout(WAIT, async {
        loop {
            let s = state.borrow_and_update().clone();
            if matches!(shown(&s, community, asset), Some((true, true, ..))) {
                return;
            }
            if state.changed().await.is_err() {
                // The client is gone: nothing more is published, and the wait runs out.
                std::future::pending::<()>().await;
            }
        }
    })
    .await;
    if met.is_err() {
        let s = c.state().borrow().clone();
        panic!(
            "timed out waiting for the sound to be listed and cached: the catalog shows (listed, cached, bad, \
             complete, live references) {:?}, the clip is held: {} ({:?}, phase {:?})",
            shown(&s, community, asset),
            c.soundboard().clip(asset).is_some(),
            s.connection,
            s.account.phase
        );
    }
    assert!(c.soundboard().clip(asset).is_some(), "the clip is held");
}

/// One step of a held catalog read ([`dilla_client::features::soundboard::CatalogHold`]): it reached the hold, or it
/// ended. A read that never takes the hold, or never ends, fails here within [`WAIT`] instead of hanging the job.
async fn held<T>(step: tokio::sync::oneshot::Receiver<T>, what: &str) -> T {
    tokio::time::timeout(WAIT, step)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
        .unwrap_or_else(|_| panic!("{what}: the held read is gone"))
}

async fn room(c: &Client, community: CommunityId) -> ChannelId {
    let s = wait_for(c, WAIT, "the room is listed", |s| {
        s.channel_named(community, "room").is_some()
    })
    .await;
    s.channel_named(community, "room").unwrap().id
}

/// Two devices that start together race to create the assets group: one wins (`POST /v1/groups`), the other's `409
/// E_GROUP_EXISTS` makes it join the winner's. A sound added on one then reaches the other, online, entry and clip,
/// with its uploader.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn assets_group_created_lazily_and_race_joins_winner() {
    let (_host, alice, bob, c) = people("sb-race", false).await;
    let (a, b) = tokio::join!(start(&alice), start(&bob));
    let (sa, sb) = tokio::join!(catalog_read(&a, c), catalog_read(&b, c));
    assert!(sa.soundboard.catalogs[&c].entries.is_empty());
    assert!(sb.soundboard.catalogs[&c].entries.is_empty());
    let asset = a
        .soundboard()
        .add(c, sound("bell"))
        .await
        .expect("the add lands");
    cached(&b, c, asset).await;
    let s = b.state().borrow().clone();
    let e = s.soundboard.catalogs[&c]
        .entries
        .iter()
        .find(|e| e.asset == asset)
        .unwrap()
        .clone();
    assert_eq!(e.name, "bell");
    assert_eq!(e.uploader, UserId(alice.user_id));
    // The uploader never downloads its own sound: it holds it from the add.
    cached(&a, c, asset).await;
}

/// An add from one online device reaches another online device: the entry, the clip, and the live-reference count the
/// "48 of 48" line reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn add_then_other_online_device_has_entry_and_clip() {
    let (_host, alice, bob, c) = people("sb-add", false).await;
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    catalog_read(&b, c).await;
    let asset = b
        .soundboard()
        .add(c, sound("horn"))
        .await
        .expect("the add lands");
    cached(&a, c, asset).await;
    wait_for(&a, WAIT, "one live reference", |s| {
        s.soundboard
            .catalogs
            .get(&c)
            .is_some_and(|k| k.live_refs == 1)
    })
    .await;
    // A second add of the same name (after folding) is refused before anything is uploaded.
    assert_eq!(
        b.soundboard().add(c, sound(" HORN ")).await,
        Err(AddError::NameTaken)
    );
}

/// Final review I2 and M4: bob's device entry is dated after the reference his add makes (his clock ran ahead when he
/// signed in), so every other member would refuse the record. The add is refused as [`AddError::Clock`] before
/// anything is sent, the reference is deleted (no live reference on either device, no entry anywhere) and the unsent
/// add with it: once the clocks agree, the same name adds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn clock_ahead_add_is_refused_and_leaves_nothing() {
    let (host, alice, bob, c) = people_with("sb-clock", false, Some(60)).await;
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    catalog_read(&b, c).await;
    assert_eq!(
        b.soundboard().add(c, sound("horn")).await,
        Err(AddError::Clock)
    );
    for (who, client) in [("alice", &a), ("bob", &b)] {
        wait_for(client, WAIT, &format!("{who} holds no reference"), |s| {
            s.soundboard
                .catalogs
                .get(&c)
                .is_some_and(|k| k.entries.is_empty() && k.live_refs == 0)
        })
        .await;
    }
    // The clocks agree again (the host is borrowed, not moved: dropping it stops dillad).
    tokio::task::block_in_place(|| past_sign_ups(&host));
    let asset = b
        .soundboard()
        .add(c, sound("horn"))
        .await
        .expect("the name is free again and the add lands");
    cached(&a, c, asset).await;
}

/// Carried item (a): a member who joins the community after a sound was added, and a newly enrolled device, get no
/// Add from the instance; each joins the assets group by external commit and gets the catalog by a snapshot request
/// an online member answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn joiner_gets_snapshot_from_committer() {
    let tag = "sb-join";
    let host = tokio::task::spawn_blocking(move || start_host(tag, "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = sign_up(&host, &invite, "alice", "alice", tag).await;
    let mut bob = sign_up(&host, &invite, "bob", "bob", tag).await;
    let carol = sign_up(&host, &invite, "carol", "carol", tag).await;
    // The community, and an invite kept for later (made while the owner's session is still held here).
    let (host, alice, c, code) = tokio::task::spawn_blocking(move || {
        use dilla_core::ids::DeviceId;
        let c = community_with(&host, &alice, "sounds", &[], &[]);
        let mut ds = dilla_testkit::HttpDs::with_session(
            &host.public,
            DeviceId::from_bytes(alice.device_id),
            alice.token.clone(),
        )
        .unwrap();
        let code = ds.create_invite(&c, 64, 3600).unwrap();
        drop(ds);
        past_sign_ups(&host);
        clear_session(&alice);
        (host, alice, CommunityId(c), code)
    })
    .await
    .unwrap();
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let asset = a
        .soundboard()
        .add(c, sound("chime"))
        .await
        .expect("the add lands");
    // Bob and carol join the community now, after the add.
    let public = host.public.clone();
    let joins: Vec<([u8; 16], String)> = vec![
        (bob.device_id, bob.token.clone()),
        (carol.device_id, carol.token.clone()),
    ];
    tokio::task::spawn_blocking(move || {
        use dilla_core::ids::DeviceId;
        for (device, token) in joins {
            let mut ds =
                dilla_testkit::HttpDs::with_session(&public, DeviceId::from_bytes(device), token)
                    .unwrap();
            ds.join_community(&c.0, &code).unwrap();
        }
    })
    .await
    .unwrap();
    clear_session(&carol);
    let k = start(&carol).await;
    cached(&k, c, asset).await;
    // Bob's new device (enrolled after the add) joins the group itself too.
    clear_session(&bob);
    let d = second_device(&host, &mut bob, tag).await;
    cached(&d, c, asset).await;
    drop(d);
}

/// The 49th live reference is refused: `409 E_ASSET_LIMIT`, "This server already has 48 sounds."
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn cap_49th_add_is_limit_error() {
    let (host, alice, _bob, c) = people("sb-cap", false).await;
    let host = std::sync::Arc::new(host);
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    for i in 0..48 {
        // The upload routes' rate limit runs on the host's clock, which stands still: it is moved past it when hit.
        let mut tries = 0;
        loop {
            match a.soundboard().add(c, sound(&format!("s{i}"))).await {
                Ok(_) => break,
                Err(AddError::Other) if tries < 3 => {
                    tries += 1;
                    let h = host.clone();
                    tokio::task::spawn_blocking(move || advance_clock(&h, 120))
                        .await
                        .unwrap();
                }
                Err(e) => panic!("add {i}: {e:?}"),
            }
        }
    }
    wait_for(&a, WAIT, "48 live references", |s| {
        s.soundboard
            .catalogs
            .get(&c)
            .is_some_and(|k| k.live_refs == 48)
    })
    .await;
    assert_eq!(
        a.soundboard().add(c, sound("one too many")).await,
        Err(AddError::Limit)
    );
}

/// A remove drops the entry and the clip on both devices (the hint, and the list read the op 54 asks for).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn remove_drops_entry_and_clip_on_both() {
    let (_host, alice, bob, c) = people("sb-remove", false).await;
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    catalog_read(&b, c).await;
    let asset = b
        .soundboard()
        .add(c, sound("gong"))
        .await
        .expect("the add lands");
    cached(&a, c, asset).await;
    a.soundboard().set_favourite(c, asset, true);
    // The owner (Manage sounds) removes bob's sound.
    a.soundboard()
        .remove(c, asset)
        .await
        .expect("the remove lands");
    for (who, client) in [("alice", &a), ("bob", &b)] {
        wait_for(client, WAIT, &format!("{who} drops the entry"), |s| {
            s.soundboard
                .catalogs
                .get(&c)
                .is_some_and(|k| k.entries.iter().all(|e| e.asset != asset) && k.live_refs == 0)
        })
        .await;
        assert!(
            client.soundboard().clip(asset).is_none(),
            "{who} drops the clip"
        );
    }
}

/// Reconciles of one community run beside each other (a ready's, an op 54's, an assets message's, a remove's). One
/// held once it has read the catalog, while a newer one lists and downloads a sound added since, publishes nothing
/// when it is let go: published, its older catalog (without the sound) would stay until the next ready or op 54.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_older_reconcile_never_publishes_over_a_newer_one() {
    let (_host, alice, bob, c) = people("sb-order", false).await;
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    catalog_read(&b, c).await;
    // Bob's next reconcile is held once it has read the catalog, empty still. A remove of a sound he does not hold
    // reads the lists and reconciles: that is the held one, unless one of his own came first (it read the same catalog).
    let hold = b.soundboard().hold_next_catalog_read(c);
    let older = {
        let b = b.soundboard();
        tokio::spawn(async move { b.remove(c, AssetId([0; 16])).await })
    };
    held(hold.reached, "a reconcile to read the catalog and be held").await;
    // Alice adds a sound: bob's newer reconciles list it, and it is downloaded.
    let asset = a
        .soundboard()
        .add(c, sound("late"))
        .await
        .expect("the add lands");
    cached(&b, c, asset).await;
    // The older reconcile is let go, with the catalog it read before the sound was there.
    hold.release
        .send(())
        .expect("the held reconcile still waits");
    assert!(
        !held(hold.landed, "the held reconcile to end").await,
        "the older reconcile published over a newer one"
    );
    older.await.unwrap().expect("the remove answers");
    // Every publish queued before the volume's is applied by the time the volume shows.
    b.soundboard().set_volume(37);
    let s = wait_for(&b, WAIT, "the volume is published", |s| {
        s.soundboard.volume == 37
    })
    .await;
    assert!(
        matches!(shown(&s, c, asset), Some((true, true, ..))),
        "the sound is still listed and cached: {:?}",
        shown(&s, c, asset)
    );
}

/// A reconcile reads the favourites from the prefs before it lands. One held after that read, while its sound is
/// starred, publishes nothing when it is let go: published, its older "not starred" would undo the press on screen
/// until the next reconcile or press.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_reconcile_that_read_before_a_favourite_toggle_does_not_undo_it() {
    let (_host, alice, bob, c) = people("sb-star", false).await;
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    catalog_read(&b, c).await;
    let asset = a
        .soundboard()
        .add(c, sound("star"))
        .await
        .expect("the add lands");
    cached(&b, c, asset).await;
    let starred = |s: &AppState| {
        s.soundboard
            .catalogs
            .get(&c)
            .is_some_and(|k| k.entries.iter().any(|e| e.asset == asset && e.favourite))
    };
    // The reconciles the add set off on bob have started theirs by the time one asked for now has ended (a remove of
    // a sound he does not hold reads the lists and reconciles).
    b.soundboard()
        .remove(c, AssetId([0; 16]))
        .await
        .expect("the list read answers");
    // Bob's next reconcile is held once it has read the catalog, the clip store and the favourites: no star yet. Only
    // his tick starts one now, for an op 54: the add's, if its reconcile has not run yet, else the one alice's timeout
    // of bob sends him. While that one is held the tick starts no other, so it stays the newest read.
    let hold = b.soundboard().hold_next_catalog_read(c);
    a.moderation()
        .timeout(c, UserId(bob.user_id), TimeoutLength::TenMinutes)
        .await
        .expect("the timeout lands");
    held(
        hold.reached,
        "a reconcile to read the favourites and be held",
    )
    .await;
    // Bob stars the sound.
    b.soundboard().set_favourite(c, asset, true);
    wait_for(&b, WAIT, "the star shows", starred).await;
    // The held reconcile is let go, with the favourites it read before the press.
    hold.release
        .send(())
        .expect("the held reconcile still waits");
    assert!(
        !held(hold.landed, "the held reconcile to end").await,
        "the reconcile that read the favourites before the press published over it"
    );
    // Every publish queued before the volume's is applied by the time the volume shows.
    b.soundboard().set_volume(37);
    let s = wait_for(&b, WAIT, "the volume is published", |s| {
        s.soundboard.volume == 37
    })
    .await;
    assert!(starred(&s), "the star still shows");
}

/// A timed-out member can neither add nor play (`403`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn timed_out_member_cannot_add_or_play() {
    let (_host, alice, bob, c) = people("sb-timeout", true).await;
    let a = start(&alice).await;
    a.voice().start();
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    b.voice().start();
    catalog_read(&b, c).await;
    let asset = a
        .soundboard()
        .add(c, sound("buzz"))
        .await
        .expect("the add lands");
    cached(&b, c, asset).await;
    let voice = room(&b, c).await;
    b.voice().join(voice).await.unwrap().expect("bob joins");
    a.moderation()
        .timeout(c, UserId(bob.user_id), TimeoutLength::TenMinutes)
        .await
        .expect("the timeout lands");
    // Bob's copy of his timeout may lag: the instance refuses either way.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        b.soundboard().add(c, sound("nope")).await,
        Err(AddError::Forbidden)
    );
    match b.soundboard().play(asset).await {
        Err(PlayRefused::Forbidden) | Err(PlayRefused::NotInCall) => {}
        other => panic!("a timed-out member's play: {other:?}"),
    }
}

/// The instance takes no call state from a person in a timeout (voice room Task 3.2): what they share and watch is not
/// told to the call. Their device asks why, sends nothing more, and says both once the timeout is lifted, well before
/// the minute after which it would ask again by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_timed_out_persons_call_states_wait_for_its_end() {
    let (_host, alice, bob, c) = people("sb-states", true).await;
    let a = start(&alice).await;
    a.voice().start();
    let b = start(&bob).await;
    b.voice().start();
    let voice = room(&a, c).await;
    room(&b, c).await;
    a.voice().join(voice).await.unwrap().expect("alice joins");
    b.voice().join(voice).await.unwrap().expect("bob joins");
    let (me, him) = (UserId(alice.user_id), UserId(bob.user_id));
    let device = |s: &AppState, u: UserId| {
        let row = s.voice.call.roster.iter().find(|r| r.0 == u);
        row.map(|r| r.1)
    };
    let there = wait_for(&a, WAIT, "alice keys bob in the call", |s| {
        device(s, him).is_some() && device(s, me).is_some()
    })
    .await;
    wait_for(&b, WAIT, "bob keys alice in the call", |s| {
        device(s, me).is_some()
    })
    .await;
    let hers = device(&there, me).unwrap();
    let his = device(&there, him).unwrap();
    a.moderation()
        .timeout(c, him, TimeoutLength::TenMinutes)
        .await
        .expect("the timeout lands");
    let quality = ShareSetting {
        height: 1080,
        fps: 60,
    };
    b.voice().set_share_quality(Some(quality));
    b.voice().set_watching(&[hers].into());
    // The refusal made his device read his timeout.
    let own = |s: &AppState| {
        s.people
            .timeouts
            .get(&c)
            .is_some_and(|t| t.contains_key(&him))
    };
    wait_for(&b, WAIT, "bob's device knows of the timeout", own).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    let s = a.state().borrow().clone();
    assert!(!s.voice.watching.contains_key(&his) && !s.voice.share_settings.contains_key(&his));
    a.moderation()
        .timeout(c, him, TimeoutLength::Clear)
        .await
        .expect("it is lifted");
    wait_for(&a, Duration::from_secs(20), "alice is told both", |s| {
        s.voice.watching.contains_key(&his)
            && s.voice
                .share_settings
                .get(&his)
                .is_some_and(|q| q.setting == quality)
    })
    .await;
}

/// A play reaches the other device in the call as a [`SoundEvent::Play`]; a second press inside the 3 s cooldown is
/// `429` and maps to [`PlayRefused::Cooldown`]; a stop reaches it as a [`SoundEvent::Stop`] of that play.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn play_reaches_other_client_as_event_and_cooldown_429_maps() {
    let (_host, alice, bob, c) = people("sb-play", true).await;
    let a = start(&alice).await;
    a.voice().start();
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    b.voice().start();
    catalog_read(&b, c).await;
    let asset = a
        .soundboard()
        .add(c, long_sound("pop"))
        .await
        .expect("the add lands");
    cached(&b, c, asset).await;
    let voice = room(&a, c).await;
    room(&b, c).await;
    a.voice().join(voice).await.unwrap().expect("alice joins");
    b.voice().join(voice).await.unwrap().expect("bob joins");
    let me = UserId(alice.user_id);
    wait_for(&b, WAIT, "bob keys alice in the call", |s| {
        s.voice.call.roster.iter().any(|r| r.0 == me)
    })
    .await;
    let mut events = b.sound_events();
    let mut own = a.sound_events();
    let pressed = std::time::Instant::now();
    let play_id = a.soundboard().play(asset).await.expect("the play lands");
    assert_eq!(
        tokio::time::timeout(WAIT, own.recv())
            .await
            .unwrap()
            .unwrap(),
        SoundEvent::Own { asset, play_id }
    );
    let got = tokio::time::timeout(WAIT, events.recv())
        .await
        .unwrap()
        .unwrap();
    match got {
        SoundEvent::Play {
            community,
            user,
            asset: played,
            play_id: id,
            ..
        } => {
            assert_eq!((community, user, played, id), (c, me, asset, play_id));
        }
        other => panic!("bob heard {other:?}"),
    }
    match a.soundboard().play(asset).await {
        Err(PlayRefused::Cooldown { retry_after_ms }) => assert!(retry_after_ms <= 3_000),
        other => panic!("a press inside the cooldown: {other:?}"),
    }
    // The stop is only owed while the sound still plays: one tick short of its 10 s, either side may age it out.
    assert!(
        pressed.elapsed() < Duration::from_secs(9),
        "the stop comes {:?} after the press, past the sound's length: nothing is left to stop",
        pressed.elapsed()
    );
    a.soundboard().stop().await.expect("the stop lands");
    assert_eq!(
        tokio::time::timeout(WAIT, events.recv())
            .await
            .unwrap()
            .unwrap(),
        SoundEvent::Stop { user: me, play_id }
    );
}

// ---------------------------------------------------------------------------------------------------------------------
// Editing a sound's name and icon.

/// `community`'s `asset` as `s` lists it.
fn entry(s: &AppState, community: CommunityId, asset: AssetId) -> Option<&SoundEntry> {
    let catalog = s.soundboard.catalogs.get(&community)?;
    catalog.entries.iter().find(|e| e.asset == asset)
}

/// `(name, edit_rev, editor)` of `asset` as `c` shows it now.
fn shown_edit(
    c: &Client,
    community: CommunityId,
    asset: AssetId,
) -> Option<(String, u64, Option<UserId>)> {
    let s = c.state().borrow().clone();
    entry(&s, community, asset).map(|e| (e.name.clone(), e.edit_rev, e.editor))
}

/// Waits until `c` shows `asset` under `name`.
async fn named(c: &Client, community: CommunityId, asset: AssetId, name: &str) {
    wait_for(c, WAIT, "the sound's name", |s| {
        entry(s, community, asset).is_some_and(|e| e.name == name)
    })
    .await;
}

async fn edit(
    c: &Client,
    community: CommunityId,
    asset: AssetId,
    base_rev: u64,
    name: &str,
) -> Result<(), EditError> {
    c.soundboard()
        .edit(community, asset, base_rev, name.to_owned(), "🥁".to_owned())
        .await
}

/// `alice` and `bob` online in one community with `alice`'s sound "horn", held by both.
async fn with_horn(tag: &'static str) -> (Host, [Person; 2], [Client; 2], CommunityId, AssetId) {
    let (host, alice, bob, c) = people(tag, false).await;
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    catalog_read(&b, c).await;
    let asset = a
        .soundboard()
        .add(c, sound("horn"))
        .await
        .expect("the add lands");
    cached(&b, c, asset).await;
    (host, [alice, bob], [a, b], c, asset)
}

/// An edit reaches another online device with the op 54 it causes: the new name and icon, who made it, the star kept,
/// and the clip the device had, which is not downloaded again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_edit_reaches_the_other_client_and_keeps_its_star_and_clip() {
    let (_host, [alice, _bob], [a, b], c, asset) = with_horn("sb-edit").await;
    b.soundboard().set_favourite(c, asset, true);
    wait_for(&b, WAIT, "the star shows", |s| {
        entry(s, c, asset).is_some_and(|e| e.favourite)
    })
    .await;
    assert_eq!(b.soundboard().downloads_started(), 1);
    assert_eq!(edit(&a, c, asset, 0, " Rimshot ").await, Ok(()));
    let me = Some(UserId(alice.user_id));
    let saved = Some(("Rimshot".to_owned(), 1, me));
    assert_eq!(shown_edit(&a, c, asset), saved, "shown when it is answered");
    named(&b, c, asset, "Rimshot").await;
    assert_eq!(shown_edit(&b, c, asset), saved);
    let s = b.state().borrow().clone();
    let e = entry(&s, c, asset).unwrap();
    assert_eq!(e.icon, "🥁");
    assert!(e.favourite && e.cached && !e.bad);
    assert!(s.soundboard.catalogs[&c].editable);
    assert!(b.soundboard().clip(asset).is_some(), "the clip is held");
    // A tick later still: the prefetcher looks at every tick.
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    assert_eq!(b.soundboard().downloads_started(), 1, "no second download");
    // The same words again are an edit like any other: how a sound whose editor has left gets one who has not.
    assert_eq!(edit(&a, c, asset, 1, "Rimshot").await, Ok(()));
    assert_eq!(
        shown_edit(&a, c, asset),
        Some(("Rimshot".to_owned(), 2, me))
    );
    // A name another sound shows is refused before anything is sent.
    let other = b
        .soundboard()
        .add(c, sound("horn"))
        .await
        .expect("the old name is free");
    assert_eq!(
        edit(&b, c, other, 0, "rimshot").await,
        Err(EditError::NameTaken)
    );
    assert_eq!(shown_edit(&b, c, other), Some(("horn".to_owned(), 0, None)));
}

/// Takes Manage sounds from everyone in `c` (its owner keeps it).
async fn nobody_manages_sounds(owner: &Client, c: CommunityId) {
    owner.roles().load_access(c).await.expect("the roles");
    let s = wait_for(owner, WAIT, "the roles are read", |s| {
        s.roles.access.get(&c).is_some_and(|a| a.loaded)
    })
    .await;
    let everyone = s.roles.access[&c].everyone_id.expect("@everyone");
    let allow = s.roles.roles[&c]
        .iter()
        .find(|r| r.id == everyone)
        .expect("@everyone is listed")
        .allow;
    let patch = RolePatch {
        allow: Some(allow & !perm::MANAGE_SOUNDS),
        ..RolePatch::default()
    };
    owner
        .roles()
        .update_role(c, everyone, patch)
        .await
        .expect("the role is changed");
}

/// Neither the uploader nor a holder of Manage sounds: the instance refuses, and nothing changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_member_without_the_right_is_refused() {
    let (_host, _people, [a, b], c, asset) = with_horn("sb-edit-right").await;
    nobody_manages_sounds(&a, c).await;
    assert_eq!(
        edit(&b, c, asset, 0, "Rimshot").await,
        Err(EditError::Forbidden)
    );
    assert_eq!(shown_edit(&b, c, asset), Some(("horn".to_owned(), 0, None)));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_manager_edits_someone_elses_sound() {
    let (_host, [_alice, bob], [a, b], c, asset) = with_horn("sb-edit-manager").await;
    nobody_manages_sounds(&a, c).await;
    let role = a
        .roles()
        .create_role(c, "Sounds", 0, false, false, perm::MANAGE_SOUNDS)
        .await
        .expect("the role is made");
    a.roles()
        .grant_role(c, UserId(bob.user_id), role)
        .await
        .expect("the role is granted");
    assert_eq!(edit(&b, c, asset, 0, "Rimshot").await, Ok(()));
    named(&a, c, asset, "Rimshot").await;
    let by = Some(UserId(bob.user_id));
    assert_eq!(
        shown_edit(&a, c, asset),
        Some(("Rimshot".to_owned(), 1, by))
    );
}

/// A member who joins after the edit gets the record, with the first name, from a member and the edit from the
/// instance's list, in whichever order, and shows the new name.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_joiner_after_an_edit_sees_the_new_name() {
    let tag = "sb-edit-join";
    let host = tokio::task::spawn_blocking(move || start_host(tag, "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = sign_up(&host, &invite, "alice", "alice", tag).await;
    let bob = sign_up(&host, &invite, "bob", "bob", tag).await;
    let (host, alice, c, code) = tokio::task::spawn_blocking(move || {
        use dilla_core::ids::DeviceId;
        let c = community_with(&host, &alice, "sounds", &[], &[]);
        let mut ds = dilla_testkit::HttpDs::with_session(
            &host.public,
            DeviceId::from_bytes(alice.device_id),
            alice.token.clone(),
        )
        .unwrap();
        let code = ds.create_invite(&c, 64, 3600).unwrap();
        drop(ds);
        past_sign_ups(&host);
        clear_session(&alice);
        (host, alice, CommunityId(c), code)
    })
    .await
    .unwrap();
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let asset = a
        .soundboard()
        .add(c, sound("horn"))
        .await
        .expect("the add lands");
    assert_eq!(edit(&a, c, asset, 0, "Rimshot").await, Ok(()));
    let public = host.public.clone();
    let (device, token) = (bob.device_id, bob.token.clone());
    tokio::task::spawn_blocking(move || {
        use dilla_core::ids::DeviceId;
        let mut ds =
            dilla_testkit::HttpDs::with_session(&public, DeviceId::from_bytes(device), token)
                .unwrap();
        ds.join_community(&c.0, &code).unwrap();
    })
    .await
    .unwrap();
    clear_session(&bob);
    let b = start(&bob).await;
    cached(&b, c, asset).await;
    named(&b, c, asset, "Rimshot").await;
    assert_eq!(
        shown_edit(&b, c, asset),
        Some(("Rimshot".to_owned(), 1, Some(UserId(alice.user_id))))
    );
}

/// `alice` with "horn", edited by carol, who has left since, and "gong"; bob joins only now, and carol's keys never reach
/// him. His client has just started, and its reads of carol's history are held.
async fn after_an_editor_left(tag: &'static str) -> (Host, [Person; 3], [Client; 2], CommunityId) {
    let host = tokio::task::spawn_blocking(move || start_host(tag, "127.0.0.1:0", None))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = sign_up(&host, &invite, "alice", "alice", tag).await;
    let bob = sign_up(&host, &invite, "bob", "bob", tag).await;
    let carol = sign_up(&host, &invite, "carol", "carol", tag).await;
    let (host, people, c, code) = tokio::task::spawn_blocking(move || {
        let c = community_with(&host, &alice, "sounds", &[&carol], &[]);
        let mut ds = dilla_testkit::HttpDs::with_session(
            &host.public,
            dilla_core::ids::DeviceId::from_bytes(alice.device_id),
            alice.token.clone(),
        )
        .unwrap();
        let code = ds.create_invite(&c, 64, 3600).unwrap();
        drop(ds);
        past_sign_ups(&host);
        clear_session(&alice);
        clear_session(&carol);
        (host, [alice, bob, carol], CommunityId(c), code)
    })
    .await
    .unwrap();
    let a = start(&people[0]).await;
    catalog_read(&a, c).await;
    let left = start(&people[2]).await;
    catalog_read(&left, c).await;
    for name in ["horn", "gong"] {
        let asset = a.soundboard().add(c, sound(name)).await;
        let asset = asset.expect("the add lands");
        cached(&left, c, asset).await;
        if name == "horn" {
            assert_eq!(edit(&left, c, asset, 0, "Rimshot").await, Ok(()));
            named(&a, c, asset, "Rimshot").await;
        }
    }
    drop(left);
    let carol = UserId(people[2].user_id);
    a.moderation().kick(c, carol).await.expect("carol is out");
    let public = host.public.clone();
    let (device, token) = (people[1].device_id, people[1].token.clone());
    tokio::task::spawn_blocking(move || {
        let device = dilla_core::ids::DeviceId::from_bytes(device);
        let mut ds = dilla_testkit::HttpDs::with_session(&public, device, token).unwrap();
        ds.join_community(&c.0, &code).unwrap();
    })
    .await
    .unwrap();
    clear_session(&people[1]);
    let b = start(&people[1]).await;
    b.soundboard().hold_history_of(Some(carol));
    (host, people, [a, b], c)
}

/// The asset called `name` in what `c` shows.
fn asset_named(c: &Client, community: CommunityId, name: &str) -> AssetId {
    let s = c.state().borrow().clone();
    let entries = &s.soundboard.catalogs[&community].entries;
    entries.iter().find(|e| e.name == name).expect(name).asset
}

/// An editor who left before this device joined is nobody it can check: their history is asked for once and beside
/// everything else. While the instance holds it, the sounds are there and an edit is saved, and other members' edits
/// cost no second request. Answered, it is in vain, and no later read of the lists asks again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_edit_waits_for_nobodys_history() {
    let (_host, [_alice, bob, carol], [a, b], c) = after_an_editor_left("sb-edit-left").await;
    let carol = UserId(carol.user_id);
    wait_for(&b, WAIT, "bob has the sounds", |s| {
        let k = s.soundboard.catalogs.get(&c);
        k.is_some_and(|k| k.complete && k.entries.iter().any(|e| e.edit_rev == 1))
    })
    .await;
    let (horn, gong) = (asset_named(&b, c, "horn"), asset_named(&b, c, "gong"));
    let unproven = Some(("horn".to_owned(), 1, None));
    assert_eq!(shown_edit(&b, c, horn), unproven, "with its first name");
    let saved = tokio::time::timeout(Duration::from_secs(5), edit(&b, c, gong, 0, "Cymbal")).await;
    assert_eq!(saved.expect("it waits for no history"), Ok(()));
    let by = Some(UserId(bob.user_id));
    assert_eq!(shown_edit(&b, c, gong), Some(("Cymbal".to_owned(), 1, by)));
    named(&a, c, gong, "Cymbal").await;
    for base in 1..4 {
        let name = format!("gong {base}");
        assert_eq!(edit(&a, c, gong, base, &name).await, Ok(()));
        named(&b, c, gong, &name).await;
    }
    assert_eq!(b.soundboard().history_reads(carol), 1, "one, still held");
    b.soundboard().hold_history_of(None);
    for _ in 0..4 {
        // Time for the answer to be judged, and for a second request if there were one.
        tokio::time::sleep(Duration::from_millis(1_000)).await;
        let read = b.soundboard().remove(c, AssetId([0; 16])).await;
        read.expect("the lists are read");
    }
    assert_eq!(b.soundboard().history_reads(carol), 1, "never again");
    assert_eq!(shown_edit(&b, c, horn), unproven);
    // Saved again by somebody who is there, it shows.
    assert_eq!(edit(&a, c, horn, 1, "Rimshot").await, Ok(()));
    named(&b, c, horn, "Rimshot").await;
}

/// An edit by a device whose owner's new list this one has not got yet waits, and shows once the list comes: nothing
/// else has to happen for that.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_edit_shows_once_its_editors_list_comes() {
    let tag = "sb-edit-list";
    let (host, [mut alice, bob], [_a, b], c, asset) = with_horn(tag).await;
    let withheld =
        dilla_client::sync::trust::faults::fail_device_list_reads(bob.device_id, alice.user_id);
    let second = second_device(&host, &mut alice, tag).await;
    cached(&second, c, asset).await;
    assert_eq!(edit(&second, c, asset, 0, "Rimshot").await, Ok(()));
    wait_for(&b, WAIT, "bob read of the edit", |s| {
        entry(s, c, asset).is_some_and(|e| e.edit_rev == 1)
    })
    .await;
    // The requests for the history made meanwhile fail too.
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert_eq!(shown_edit(&b, c, asset), Some(("horn".to_owned(), 1, None)));
    drop(withheld);
    named(&b, c, asset, "Rimshot").await;
    let by = Some(UserId(alice.user_id));
    assert_eq!(
        shown_edit(&b, c, asset),
        Some(("Rimshot".to_owned(), 1, by))
    );
    drop(second);
}

/// Two edits made on the same version: the instance keeps one, and the other is told whose, with the catalog showing
/// that version by then. The loser's words are nowhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn two_edits_at_once_leave_one_and_tell_the_other() {
    let (_host, [alice, bob], [a, b], c, asset) = with_horn("sb-edit-two").await;
    // Several rounds: which of the two is first, and whether the other learns it from its own read or from the
    // instance's 409, differs from one to the next.
    for base in 0..4 {
        let names = [format!("alice {base}"), format!("bob {base}")];
        let (first, second) = tokio::join!(
            edit(&a, c, asset, base, &names[0]),
            edit(&b, c, asset, base, &names[1])
        );
        let (winner, name, loser, told) = match (first, second) {
            (Ok(()), told) => (&alice, &names[0], &b, told),
            (told, Ok(())) => (&bob, &names[1], &a, told),
            other => panic!("one lands: {other:?}"),
        };
        let by = Some(UserId(winner.user_id));
        assert!(told == Err(EditError::Changed { by }), "told: {told:?}");
        let want = Some((name.clone(), base + 1, by));
        assert!(shown_edit(loser, c, asset) == want, "shown to the loser");
        for client in [&a, &b] {
            named(client, c, asset, name).await;
        }
    }
}

/// The answer of an edit the instance stored is lost. The request goes out again and meets its own edit (409), and the
/// list says whose it is: saved, once. So does a press of Save made again on the old version, and an edit none of
/// whose answers came back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_retry_of_an_edit_that_landed_is_saved() {
    let (_host, [alice, _bob], [a, b], c, asset) = with_horn("sb-edit-retry").await;
    let me = Some(UserId(alice.user_id));
    a.soundboard().lose_edit_answers(1);
    assert_eq!(edit(&a, c, asset, 0, "Rimshot").await, Ok(()));
    let saved = Some(("Rimshot".to_owned(), 1, me));
    assert_eq!(shown_edit(&a, c, asset), saved);
    assert_eq!(edit(&a, c, asset, 0, "Rimshot").await, Ok(()), "Save again");
    assert_eq!(shown_edit(&a, c, asset), saved, "and it is not sent again");
    a.soundboard()
        .lose_edit_answers(dilla_client::sync::api::RETRY_MAX_ATTEMPTS);
    assert_eq!(edit(&a, c, asset, 1, "Cymbal").await, Ok(()));
    assert_eq!(shown_edit(&a, c, asset), Some(("Cymbal".to_owned(), 2, me)));
    // Other words on the old version are not that edit, and nor are the same words of somebody else.
    named(&b, c, asset, "Cymbal").await;
    for (client, name) in [(&a, "Gong"), (&b, "Cymbal")] {
        let told = edit(client, c, asset, 1, name).await;
        assert!(told == Err(EditError::Changed { by: me }), "{told:?}");
    }
}

/// The answer of an edit the instance stored is lost, and the next try is refused: for how often it was sent, or because
/// the right was taken away meanwhile. The list says it is saved.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_refused_second_try_of_a_stored_edit_is_saved() {
    let (_host, [alice, _bob], [a, _b], c, asset) = with_horn("sb-edit-again").await;
    let me = Some(UserId(alice.user_id));
    let refusals: [(&str, &[u16]); 2] =
        [("Rimshot", &[0, 429, 429, 429, 429]), ("Cymbal", &[0, 403])];
    for (base, (name, answers)) in (0..).zip(refusals) {
        a.soundboard().replace_edit_answers(answers);
        assert_eq!(edit(&a, c, asset, base, name).await, Ok(()), "{answers:?}");
        let saved = Some((name.to_owned(), base + 1, me));
        assert_eq!(shown_edit(&a, c, asset), saved);
    }
}

/// A timeout passes; a missing right does not. The member is told which of the two it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn a_member_under_a_timeout_is_told_so() {
    let (_host, [_alice, bob], [a, b], c, asset) = with_horn("sb-edit-timeout").await;
    let bob = UserId(bob.user_id);
    for (length, told) in [
        (TimeoutLength::TenMinutes, Err(EditError::TimedOut)),
        (TimeoutLength::Clear, Ok(())),
    ] {
        let set = a.moderation().timeout(c, bob, length).await;
        set.expect("the timeout is set");
        assert_eq!(edit(&b, c, asset, 0, "Rimshot").await, told);
    }
}

/// Offline nothing is sent and nothing is kept to be sent: after the reconnect the sound is as it was, here and on the
/// other device, which has everything sent since.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_edit_offline_is_not_queued() {
    let (_host, _people, [a, b], c, asset) = with_horn("sb-edit-offline").await;
    a.disconnect();
    wait_for(&a, WAIT, "alice is offline", |s| {
        s.connection.status != ConnectionStatus::Online
    })
    .await;
    let told = tokio::time::timeout(Duration::from_secs(5), edit(&a, c, asset, 0, "Rimshot")).await;
    assert_eq!(
        told.expect("it does not wait for the connection"),
        Err(EditError::Offline)
    );
    a.reconnect();
    wait_for(&a, WAIT, "alice is online", |s| {
        s.connection.status == ConnectionStatus::Online
    })
    .await;
    let later = a
        .soundboard()
        .add(c, sound("later"))
        .await
        .expect("the add lands");
    cached(&b, c, later).await;
    // Reads the list the instance holds now.
    for client in [&a, &b] {
        client
            .soundboard()
            .remove(c, AssetId([0; 16]))
            .await
            .expect("the list read answers");
        assert_eq!(
            shown_edit(client, c, asset),
            Some(("horn".to_owned(), 0, None))
        );
    }
}

/// Every member refuses an edit the instance dates before the editor's device was added (bob's clock ran ahead when he
/// signed in). The instance's 200 does not make it saved: bob's own device judges it as they do.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_edit_no_member_takes_is_not_saved() {
    let (host, alice, bob, c) = people_with("sb-edit-clock", false, Some(3_600)).await;
    tokio::task::block_in_place(|| past_sign_ups(&host));
    let a = start(&alice).await;
    catalog_read(&a, c).await;
    let b = start(&bob).await;
    catalog_read(&b, c).await;
    let asset = a
        .soundboard()
        .add(c, sound("horn"))
        .await
        .expect("the add lands");
    cached(&b, c, asset).await;
    assert_eq!(
        edit(&b, c, asset, 0, "Rimshot").await,
        Err(EditError::Other)
    );
    // The number is the instance's: the next edit is made on it.
    let refused = Some(("horn".to_owned(), 1, None));
    assert_eq!(shown_edit(&b, c, asset), refused);
    wait_for(&a, WAIT, "alice read the list", |s| {
        entry(s, c, asset).is_some_and(|e| e.edit_rev == 1)
    })
    .await;
    assert_eq!(shown_edit(&a, c, asset), refused);
    let told = edit(&a, c, asset, 0, "Gong").await;
    assert!(told == Err(EditError::Changed { by: None }), "{told:?}");
    assert_eq!(edit(&a, c, asset, 1, "Gong").await, Ok(()));
    named(&b, c, asset, "Gong").await;
}

/// An edit of a sound that is gone says who removed it, when a remove hint said so.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_edit_of_a_removed_sound_says_who() {
    let (_host, [alice, _bob], [a, b], c, asset) = with_horn("sb-edit-gone").await;
    let other = a
        .soundboard()
        .add(c, sound("gong"))
        .await
        .expect("the add lands");
    cached(&b, c, other).await;
    let gone = |asset| move |s: &AppState| entry(s, c, asset).is_none();
    // Alice removes it: the hint names her, whether the list or the hint is read first.
    a.soundboard()
        .remove(c, asset)
        .await
        .expect("the remove lands");
    let by = Some(UserId(alice.user_id));
    for client in [&a, &b] {
        wait_for(client, WAIT, "the state says who removed it", |s| {
            gone(asset)(s) && s.soundboard.catalogs[&c].removed.get(&asset).copied() == by
        })
        .await;
        let told = edit(client, c, asset, 0, "Rimshot").await;
        assert!(told == Err(EditError::Removed { by }), "{told:?}");
    }
    // Bob's hint for a sound that is still there names nobody, then or later.
    send_remove_hint(&b, c, other).await;
    let fence = b
        .soundboard()
        .add(c, sound("fence"))
        .await
        .expect("the add lands");
    cached(&a, c, fence).await;
    assert_eq!(edit(&a, c, other, 0, "Rimshot").await, Ok(()));
    let blobs = asset_blobs(&a, c).await;
    assert_eq!(blobs.len(), 2);
    let blob = blobs
        .into_iter()
        .find(|b| dilla_core::assets::derive_asset_id(&c.0, b) == other.0)
        .expect("the sound's reference");
    delete_asset_as(&a, c, blob).await;
    let told = edit(&a, c, other, 1, "Cymbal").await;
    assert!(told == Err(EditError::Removed { by: None }), "{told:?}");
    let s = a.state().borrow().clone();
    assert!(gone(other)(&s) && !s.soundboard.catalogs[&c].removed.contains_key(&other));
}

/// Who removed a sound is not forgotten by a read of the catalog that began while the sound was there and lands once the
/// reference list no longer names it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core"]
async fn an_older_catalog_read_does_not_forget_a_removal() {
    let (_host, [alice, _bob], [a, b], c, asset) = with_horn("sb-gone-late").await;
    let older = b.soundboard().hold_next_catalog_read(c);
    let reading = {
        let b = b.soundboard();
        tokio::spawn(async move { b.remove(c, AssetId([0; 16])).await })
    };
    held(older.reached, "a read with the sound in it").await;
    let newer = b.soundboard().hold_next_catalog_read(c);
    let blobs = asset_blobs(&a, c).await;
    delete_asset_as(&a, c, blobs[0]).await;
    held(newer.reached, "the read after the list without it").await;
    older.release.send(()).expect("it still waits");
    assert!(
        held(older.landed, "the older read").await,
        "it is the newest that ended"
    );
    newer.release.send(()).expect("it still waits");
    assert!(held(newer.landed, "the newer read").await);
    reading.await.unwrap().expect("the lists are read");
    send_remove_hint(&a, c, asset).await;
    let by = Some(UserId(alice.user_id));
    wait_for(&b, WAIT, "the hint names alice", |s| {
        s.soundboard.catalogs[&c].removed.get(&asset).copied() == by
    })
    .await;
}
