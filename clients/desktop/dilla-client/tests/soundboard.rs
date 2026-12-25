//! Soundboard plan Task 8's client tests against a real dillad (dilla-testhost): the assets group's lifecycle (created
//! lazily, the creation race's loser joining the winner, a new member and a new device joining it by external commit),
//! adding, the cap, removing, a timed-out member, and a play reaching the other device through the gate.
//!
//! Needs `target/dilla-testhost` and the WASI core; the tests are `#[ignore]`d:
//! `cargo test -p dilla-client --test soundboard -- --ignored --test-threads=1`.

use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::moderation::TimeoutLength;
use dilla_client::features::soundboard::clip::{MAX_SAMPLES, SAMPLE_RATE, canonical_wav};
use dilla_client::features::soundboard::{AddError, AssetId, NewSound, PlayRefused, SoundEvent};
use dilla_client::state::{AppState, ChannelId, CommunityId, UserId};
use dilla_client::testing::host::{
    Host, Person, advance_clock, clear_session, community_with, second_device, sign_up,
    sign_up_ahead, start, start_host, start_sfu_host, wait_for,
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
    let (d, root) = second_device(&host, &mut bob, tag).await;
    cached(&d, c, asset).await;
    drop(d);
    let _ = std::fs::remove_dir_all(root);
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
