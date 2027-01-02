//! Task 17's client tests for the voice area (standard procedure S2), against a real dillad: the roster (op 50 and the
//! snapshot reads), join and leave through `Client::voice`, the own `voice_self`, and that no key reaches a slice.
//!
//! The media of each device runs in a `call-peer` process of its own (the frame hook is process-wide), fed the
//! `MediaLink` the voice area hands out. `#[ignore]`d: they need `target/dilla-testhost` and the WASI core:
//! `cargo test -p dilla-client --test voice -- --ignored`.

#[path = "support/call_world.rs"]
mod world;

use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::ClientError;
use dilla_client::calls::CallPhase;
use dilla_client::calls::CallRoutes as _;
use dilla_client::features::call_chat::{self, CallLine, ChatRefused, LineState};
use dilla_client::features::moderation::TimeoutLength;
use dilla_client::features::notify::{DefaultChoice, NotifyEnv, Presence, RecordingNotifier};
use dilla_client::features::voice::MediaLink;
use dilla_client::features::voice_moderation::moderated;
use dilla_client::state::voice::{flags, moderation};
use dilla_client::state::{AppState, ChannelId, CommunityId, DeviceId, UserId};
use dilla_client::sync::GroupRow;
use dilla_client::sync::trust::faults::{fail_device_list_reads, fail_device_list_reads_with};
use dilla_client::testing::host as people;
use world::{Host, MediaPeer, Person, hex};

const WAIT: Duration = Duration::from_secs(45);

/// Waits until `pred` holds for the client's state, answering that state.
async fn until(client: &Client, what: &str, pred: impl Fn(&AppState) -> bool) -> Arc<AppState> {
    let mut rx = client.state();
    let deadline = Instant::now() + WAIT;
    loop {
        let s = rx.borrow_and_update().clone();
        if pred(&s) {
            return s;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            world::never(client, what);
        }
        let _ = tokio::time::timeout(left.min(Duration::from_millis(500)), rx.changed()).await;
    }
}

struct World {
    host: Host,
    alice: Person,
    bob: Person,
    voice: ChannelId,
}

async fn world(tag: &'static str) -> World {
    world_on(tag, false).await
}

/// [`world`] on a host whose rooms are `wss://` ([`world::start_host_wss`]) when `wss`.
async fn world_on(tag: &'static str, wss: bool) -> World {
    let host = tokio::task::spawn_blocking(move || {
        if wss {
            world::start_host_wss(tag)
        } else {
            world::start_host(tag)
        }
    })
    .await
    .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = world::sign_up(&host, &invite, "alice", tag).await;
    let bob = world::sign_up(&host, &invite, "bob", tag).await;
    tokio::task::spawn_blocking(move || {
        let (_, v) = world::voice_community(&host, &alice, &[&bob]);
        world::clear_session(&alice);
        world::clear_session(&bob);
        World {
            host,
            alice,
            bob,
            voice: ChannelId(v),
        }
    })
    .await
    .unwrap()
}

/// A started client, its voice area following the instance.
async fn client(p: &Person) -> Client {
    let c = world::start(p).await;
    world::connected(&c).await;
    c.voice().start();
    c
}

/// Waits until the client lists the voice channel (its structure read landed).
async fn listed(c: &Client, voice: ChannelId) {
    until(c, "the voice channel is listed", |s| {
        s.channel(voice).is_some()
    })
    .await;
}

/// Joins `voice` and connects the device's media in a `call-peer` playing `tone`.
async fn join_with_media(host: &Host, c: &Client, voice: ChannelId, tone: u32) -> MediaPeer {
    join_with_media_args(host, c, voice, tone, &[]).await
}

/// [`join_with_media`] with more `call-peer` arguments.
async fn join_with_media_args(
    host: &Host,
    c: &Client,
    voice: ChannelId,
    tone: u32,
    extra: &'static [&'static str],
) -> MediaPeer {
    // Built before the join (MediaPeer::build): a cold build must not leave the member in the call with no media.
    tokio::task::spawn_blocking(MediaPeer::build).await.unwrap();
    listed(c, voice).await;
    c.voice()
        .join(voice)
        .await
        .unwrap()
        .expect("the join succeeds");
    let link: Arc<MediaLink> = c.voice().media().borrow().clone().expect("a media link");
    let url = host.rtc_url(&link.url);
    let token = link.token.to_string();
    let first = link.epochs.borrow().clone().expect("the join epoch");
    tokio::task::spawn_blocking(move || {
        let mut m = MediaPeer::start_with(&url, &token, tone, extra);
        m.epoch(&first);
        m.next("connected", Duration::from_secs(30));
        m
    })
    .await
    .unwrap()
}

/// The call `c` joined, once its state shows it. The join answers before the snapshot that carries the call is published
/// (the publisher applies it a moment later: `a_join_right_after_a_leave_joins`), and a busy publisher can take longer
/// than the media takes to connect, so the state is waited for, never read at once.
async fn in_own_call(c: &Client) -> [u8; 16] {
    let s = until(c, "the call is shown", |s| {
        s.voice.call.phase == CallPhase::In && s.voice.call.call_id.is_some()
    })
    .await;
    s.voice.call.call_id.expect("the call's id")
}

fn in_call(s: &AppState, voice: ChannelId, device: [u8; 16], bits: u8) -> bool {
    s.voice
        .participants(voice)
        .iter()
        .any(|p| p.device_id == DeviceId(device) && p.flags & bits == bits)
}

/// e2e/voice/join-talk.spec.ts: two devices join one voice channel, each sees the other in the roster and hears the
/// other's tone under the call group's keys; no key and no token is in any slice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_clients_join_see_and_hear_no_key_in_state() {
    two_clients_join_see_and_hear(world("voice-talk").await).await;
}

/// [`two_clients_join_see_and_hear_no_key_in_state`] in a `wss://` room, as every real instance hands out: LiveKit's
/// signalling over TLS, under the test CA. The macOS voice join of 2026-11-16 failed here ("Could not join voice"): the
/// livekit build had no TLS, and every `ws://` test passed.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn two_clients_join_see_and_hear_in_a_wss_room() {
    two_clients_join_see_and_hear(world_on("voice-wss", true).await).await;
}

async fn two_clients_join_see_and_hear(w: World) {
    let a = client(&w.alice).await;
    let b = client(&w.bob).await;
    let mut a_media = join_with_media(&w.host, &a, w.voice, 440).await;
    let s = until(&a, "alice is in", |s| s.voice.call.phase == CallPhase::In).await;
    assert_eq!(s.voice.call.channel, Some(w.voice));
    let b_media = join_with_media(&w.host, &b, w.voice, 660).await;
    // Bob's join commit moves alice's keys; her media gets the new epoch.
    let b_epoch = until(&b, "bob is in", |s| s.voice.call.phase == CallPhase::In)
        .await
        .voice
        .call
        .epoch
        .unwrap();
    until(&a, "alice reaches bob's epoch", |s| {
        s.voice.call.epoch.is_some_and(|e| e >= b_epoch)
    })
    .await;
    let a_link = a.voice().media().borrow().clone().unwrap();
    let now = a_link.epochs.borrow().clone().unwrap();
    let (ad, bd) = (w.alice.device_id, w.bob.device_id);
    let (a_hex, b_hex) = (hex(&ad), hex(&bd));
    let (a_media, b_media) = tokio::task::spawn_blocking(move || {
        a_media.epoch(&now);
        a_media.hears(&b_hex, 660.0, Duration::from_secs(30));
        let mut b_media = b_media;
        b_media.hears(&a_hex, 440.0, Duration::from_secs(30));
        (a_media, b_media)
    })
    .await
    .unwrap();
    for c in [&a, &b] {
        let s = until(c, "both in the roster", |s| {
            in_call(s, w.voice, ad, flags::IN_CALL) && in_call(s, w.voice, bd, flags::IN_CALL)
        })
        .await;
        let shown = format!("{s:?}");
        let link = c.voice().media().borrow().clone().unwrap();
        let key = link.epochs.borrow().clone().unwrap();
        assert!(
            !shown.contains(&hex(&*key.base_key)),
            "a media key in a slice"
        );
        assert!(
            !shown.contains(link.token.as_str()),
            "the LiveKit token in a slice"
        );
        // A Debug of the key bytes is an array (`[1, 2, ...]`), not hex: both forms are absent, from the slice and from
        // the link's own Debug, and so is every ICE credential.
        let as_array = format!("{:?}", *key.base_key);
        let link_shown = format!("{link:?}");
        for (what, needle) in [
            ("the key as hex", hex(&*key.base_key)),
            ("the key as an array", as_array),
            ("the token", link.token.to_string()),
        ] {
            assert!(!shown.contains(&needle), "{what} in a slice");
            assert!(!link_shown.contains(&needle), "{what} in the link's Debug");
        }
        for (_, _, credential) in &link.ice_servers {
            if !credential.is_empty() {
                assert!(
                    !shown.contains(credential.as_str()),
                    "an ICE credential in a slice"
                );
                assert!(
                    !link_shown.contains(credential.as_str()),
                    "an ICE credential in the link's Debug"
                );
            }
        }
    }
    // The own device is marked in each roster.
    let s = a.state().borrow().clone();
    assert!(
        s.voice
            .participants(w.voice)
            .iter()
            .any(|p| p.own && p.device_id == DeviceId(ad))
    );
    tokio::task::spawn_blocking(move || {
        a_media.quit();
        b_media.quit();
    })
    .await
    .unwrap();
}

/// e2e/voice/join-muted.spec.ts (the client half): mute pressed before the join, the join starts muted and the others'
/// roster carries the device's self_mute (the `voice_self` re-sent until the instance's `voice_state` shows it).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn muted_join_shows_glyph_and_self_mute() {
    let w = world("voice-muted").await;
    let a = client(&w.alice).await;
    let b = client(&w.bob).await;
    a.voice().set_muted(true);
    until(&a, "muted before the join", |s| s.voice.self_mute).await;
    let a_media = join_with_media(&w.host, &a, w.voice, 440).await;
    let ad = w.alice.device_id;
    until(&b, "bob sees alice muted", |s| {
        in_call(s, w.voice, ad, flags::IN_CALL | flags::SELF_MUTE)
    })
    .await;
    // Deafen shows both bits, undeafen restores the mute it had.
    a.voice().set_deafened(true);
    until(&b, "bob sees alice deafened", |s| {
        in_call(s, w.voice, ad, flags::SELF_MUTE | flags::SELF_DEAF)
    })
    .await;
    a.voice().set_deafened(false);
    until(&b, "bob sees alice muted only", |s| {
        s.voice
            .participants(w.voice)
            .iter()
            .any(|p| p.device_id == DeviceId(ad) && p.muted() && !p.deafened())
    })
    .await;
    a.voice().set_muted(false);
    until(&b, "bob sees alice unmuted", |s| {
        s.voice
            .participants(w.voice)
            .iter()
            .any(|p| p.device_id == DeviceId(ad) && !p.muted())
    })
    .await;
    tokio::task::spawn_blocking(move || a_media.quit())
        .await
        .unwrap();
}

/// e2e/web/channel-list.spec.ts (the client half): a device that never joined sees who is in a voice channel from the
/// community read and the frames; the people leave the roster when they leave, and the call ends with the last one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn voice_roster_follows_join_and_leave() {
    let w = world("voice-roster").await;
    let a = client(&w.alice).await;
    let a_media = join_with_media(&w.host, &a, w.voice, 440).await;
    // Bob starts after alice is in: his community read lists her.
    let b = client(&w.bob).await;
    let ad = w.alice.device_id;
    until(&b, "bob's read lists alice", |s| {
        in_call(s, w.voice, ad, flags::IN_CALL)
    })
    .await;
    a.voice().leave().await.unwrap().expect("alice leaves");
    assert!(
        a.voice().media().borrow().is_none(),
        "the link goes with the call"
    );
    let s = until(&a, "alice is out", |s| {
        s.voice.call.phase == CallPhase::Idle
    })
    .await;
    assert!(s.voice.call.call_id.is_none());
    tokio::task::spawn_blocking(move || a_media.quit())
        .await
        .unwrap();
    until(&b, "the call is gone for bob", |s| {
        s.voice.participants(w.voice).is_empty()
    })
    .await;
}

/// A join right after the leave of the same call is a join, also while the state still shows the call that was left: it
/// follows a moment later, and its publisher is busy here.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_join_right_after_a_leave_joins() {
    let w = world("voice-rejoin").await;
    let a = client(&w.alice).await;
    listed(&a, w.voice).await;
    let voice = a.voice();
    voice.join(w.voice).await.unwrap().expect("she joins");
    until(&a, "she is in the call", |s| s.voice.in_call()).await;

    let busy = a.hold_publisher();
    voice.leave().await.unwrap().expect("she leaves");
    assert!(a.state().borrow().voice.in_call(), "not shown yet");
    voice.join(w.voice).await.unwrap().expect("she joins again");
    assert!(voice.media().borrow().is_some(), "she is in the call again");
    // In it already: nothing changes.
    let link = voice.media().borrow().clone();
    voice.join(w.voice).await.unwrap().expect("she is in it");
    let same = voice.media().borrow().clone();
    assert!(Arc::ptr_eq(&link.unwrap(), &same.unwrap()));
    let _ = busy.send(());
    a.stop();
}

/// The same with another member in the call whose signed device list this device was still reading when it left: that
/// read has no leaf to judge any more, and it does not keep the join after it from reading the list.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_join_after_a_leave_reads_the_list_the_leave_interrupted() {
    let w = world("voice-rejoin-list").await;
    let unread = fail_device_list_reads(w.alice.device_id, w.bob.user_id);
    unread.hold_trust_reads();
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    listed(&a, w.voice).await;
    listed(&b, w.voice).await;
    let voice = a.voice();
    voice.join(w.voice).await.unwrap().expect("she joins");
    b.voice()
        .join(w.voice)
        .await
        .unwrap()
        .expect("bob joins her");
    assert!(unread.trust_read_waiting(WAIT).await, "she reads his list");
    voice.leave().await.unwrap().expect("she leaves");
    // The read is answered now, for a call she is not in. The next pass waits until she holds the call's group again: one
    // that finds it gone would clean up after the read.
    let (hold, ()) = tokio::join!(a.hold_trust_passes(), async { unread.lift() });
    let joining = voice.join(w.voice);
    call_group_held(&a).await;
    drop(hold);
    joining.await.unwrap().expect("she joins again");
    in_call_with(&a, &w.bob).await;
    a.stop();
    b.stop();
}

/// A member's signed list that cannot be read: the join is refused and this device gets no key of the call. Once the list
/// reads again a join is a join, also right after the failed read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_join_is_refused_while_a_members_list_cannot_be_read() {
    let w = world("voice-unread-list").await;
    let unread =
        fail_device_list_reads_with(w.alice.device_id, w.bob.user_id, 503, "E_UNAVAILABLE");
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    listed(&a, w.voice).await;
    listed(&b, w.voice).await;
    b.voice().join(w.voice).await.unwrap().expect("bob joins");
    let voice = a.voice();
    for _ in 0..2 {
        let refused = voice.join(w.voice).await.unwrap();
        assert!(
            matches!(&refused, Err(ClientError::Sync(c)) if c == "E_DEVICE_LIST_STALE"),
            "{refused:?}"
        );
        assert!(voice.media().borrow().is_none(), "no key of the call");
    }
    assert!(unread.trust_failures() > 0, "the list was asked for");
    unread.lift();
    voice.join(w.voice).await.unwrap().expect("she joins");
    in_call_with(&a, &w.bob).await;
    a.stop();
    b.stop();
}

/// Waits until `c` holds the group of a call it is joining.
async fn call_group_held(c: &Client) {
    let core = c.core_handle();
    let deadline = Instant::now() + WAIT;
    loop {
        let rows = core.lock().unwrap().groups().unwrap();
        let rows = GroupRow::decode_all(&rows).unwrap();
        if rows.iter().any(|g| g.kind == 1 && g.state == 1) {
            return;
        }
        assert!(Instant::now() < deadline, "no call group is joined");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Waits until `c`'s call has `other`'s device in it, by the call's own keys.
async fn in_call_with(c: &Client, other: &Person) {
    until(c, "the other is in the call", |s| {
        let mut roster = s.voice.call.roster.iter();
        s.voice.call.phase == CallPhase::In && roster.any(|r| r.1.0 == other.device_id)
    })
    .await;
}

/// session.ts `reportRtt` → controller.ts `rtt` (Signal task 8c, ported in the final cleanup): this device's RTT to the
/// SFU goes to the instance (`POST /v1/calls/{id}/rtt`), which stores it as the device's `dilla.rtt` attribute; a clear
/// goes the same way. Stored: `true`. With no call there is nothing to report on (`E_NO_CALL`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_rtt_is_reported_to_the_instance() {
    let w = world("voice-rtt").await;
    let a = client(&w.alice).await;
    let refused = a.voice().report_rtt(Some(42)).await.unwrap();
    assert!(
        matches!(&refused, Err(dilla_client::ClientError::Sync(code)) if code == "E_NO_CALL"),
        "{refused:?}"
    );
    let a_media = join_with_media(&w.host, &a, w.voice, 440).await;
    let stored = a.voice().report_rtt(Some(42)).await.unwrap();
    assert!(stored.expect("the report is taken"), "stored");
    let cleared = a.voice().report_rtt(None).await.unwrap();
    assert!(cleared.is_ok(), "a clear is taken too: {cleared:?}");
    a.voice().leave().await.unwrap().expect("alice leaves");
    tokio::task::spawn_blocking(move || a_media.quit())
        .await
        .unwrap();
}

/// e2e/voice/share.spec.ts (the media half): a screen share and a camera, published under the call's keys, reach the
/// other device verified (its decoded frames are the test pattern), the roster shows the device's `screen` and `video`
/// bits, and both stop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn share_and_camera_reach_peer_verified_and_stop() {
    use dilla_client::state::voice::LocalShare;
    let w = world("voice-share").await;
    let a = client(&w.alice).await;
    let b = client(&w.bob).await;
    let a_media = join_with_media(&w.host, &a, w.voice, 440).await;
    let b_media = join_with_media(&w.host, &b, w.voice, 660).await;
    let b_epoch = until(&b, "bob is in", |s| s.voice.call.phase == CallPhase::In)
        .await
        .voice
        .call
        .epoch
        .unwrap();
    until(&a, "alice reaches bob's epoch", |s| {
        s.voice.call.epoch.is_some_and(|e| e >= b_epoch)
    })
    .await;
    let link = a.voice().media().borrow().clone().unwrap();
    let now = link.epochs.borrow().clone().unwrap();
    a.voice()
        .set_share(LocalShare {
            camera: true,
            screen: true,
            screen_audio: false,
        })
        .await
        .unwrap()
        .expect("the instance gives alice a sharing slot");
    let ad = w.alice.device_id;
    let a_hex = hex(&ad);
    let (a_media, b_media) = tokio::task::spawn_blocking(move || {
        let (mut a_media, mut b_media) = (a_media, b_media);
        a_media.epoch(&now);
        for kind in ["screen", "camera"] {
            a_media.send(&format!("share {kind}"));
            let r = a_media.next("share", Duration::from_secs(20));
            assert!(r["error"].is_null(), "{r}");
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            b_media.send("videos");
            let v = b_media.next("videos", Duration::from_secs(5));
            let ok = |kind: &str| {
                let s = &v["videos"][format!("{a_hex}:{kind}")];
                s["frames"].as_u64().is_some_and(|n| n >= 5) && s["bars"] == true
            };
            if ok("Screen") && ok("Camera") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "bob never saw alice's shares: {v}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
        (a_media, b_media)
    })
    .await
    .unwrap();
    // Task 2 Step 4b's VIDEO numbers: over ten seconds of both shares (320x180 at 15 fps each), the CPU of both
    // media processes (this test's children) and the frames bob did not get of the 300 sent.
    let a_hex2 = hex(&ad);
    let b_media = tokio::task::spawn_blocking(move || {
        let mut b_media = b_media;
        let frames = |m: &mut MediaPeer| -> u64 {
            m.send("videos");
            let v = m.next("videos", Duration::from_secs(5));
            ["Screen", "Camera"]
                .iter()
                .map(|k| v["videos"][format!("{a_hex2}:{k}")]["frames"].as_u64().unwrap_or(0))
                .sum()
        };
        let ticks = || -> u64 {
            let me = std::process::id().to_string();
            std::fs::read_dir("/proc")
                .into_iter()
                .flatten()
                .flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("stat")).ok())
                .filter_map(|stat| {
                    let rest = stat.rsplit_once(") ")?.1.to_owned();
                    let f: Vec<&str> = rest.split_whitespace().collect();
                    (f.get(1) == Some(&me.as_str())).then(|| {
                        f.get(11).and_then(|u| u.parse::<u64>().ok()).unwrap_or(0)
                            + f.get(12).and_then(|u| u.parse::<u64>().ok()).unwrap_or(0)
                    })
                })
                .sum()
        };
        let (f0, t0, at) = (frames(&mut b_media), ticks(), Instant::now());
        std::thread::sleep(Duration::from_secs(10));
        let (f1, t1) = (frames(&mut b_media), ticks());
        let secs = at.elapsed().as_secs_f64();
        let hz = 100.0; // USER_HZ on Linux
        // The ticks are summed over this process's children: one that exits between the samples (a cargo or helper
        // process) takes its ticks with it, so the second sum can be the smaller one (it overflowed and flaked).
        let cpu = t1.saturating_sub(t0) as f64 / hz / secs * 100.0;
        let expected = (2.0 * 15.0 * secs).round() as u64;
        let dropped = expected.saturating_sub(f1.saturating_sub(f0));
        println!("VIDEO linux {cpu:.1}% {dropped} (of {expected} frames, two media processes, 2 streams 320x180@15)");
        b_media
    })
    .await
    .unwrap();
    until(&b, "bob's roster shows alice sharing", |s| {
        in_call(s, w.voice, ad, flags::SCREEN | flags::VIDEO)
    })
    .await;
    // Both stop: the streams leave bob's view and the bits leave the roster.
    let a_hex = hex(&ad);
    let (a_media, b_media) = tokio::task::spawn_blocking(move || {
        let (mut a_media, mut b_media) = (a_media, b_media);
        for kind in ["screen", "camera"] {
            a_media.send(&format!("unshare {kind}"));
            a_media.next("unshare", Duration::from_secs(10));
        }
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            b_media.send("videos");
            let v = b_media.next("videos", Duration::from_secs(5));
            if !v["videos"]
                .as_object()
                .is_some_and(|m| m.keys().any(|k| k.starts_with(&a_hex)))
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "alice's streams never stopped for bob: {v}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
        (a_media, b_media)
    })
    .await
    .unwrap();
    a.voice()
        .set_share(LocalShare::default())
        .await
        .unwrap()
        .expect("the slot is freed");
    until(&b, "the bits leave bob's roster", |s| {
        s.voice
            .participants(w.voice)
            .iter()
            .any(|p| p.device_id == DeviceId(ad) && !p.screen() && !p.video())
    })
    .await;
    tokio::task::spawn_blocking(move || {
        a_media.quit();
        b_media.quit();
    })
    .await
    .unwrap();
}

/// e2e/voice/join-muted.spec.ts (the media half): a join that starts muted never sends the person's voice: the other
/// device hears nothing of alice's tone until she unmutes, then hears it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn mute_before_join_mutes_every_sender() {
    let w = world("voice-muted-media").await;
    let a = client(&w.alice).await;
    let b = client(&w.bob).await;
    let b_media = join_with_media(&w.host, &b, w.voice, 660).await;
    a.voice().set_muted(true);
    let a_media = join_with_media_args(&w.host, &a, w.voice, 440, &["--muted", "1"]).await;
    let a_epoch = until(&a, "alice is in", |s| s.voice.call.phase == CallPhase::In)
        .await
        .voice
        .call
        .epoch
        .unwrap();
    until(&b, "bob reaches alice's epoch", |s| {
        s.voice.call.epoch.is_some_and(|e| e >= a_epoch)
    })
    .await;
    let now = b
        .voice()
        .media()
        .borrow()
        .clone()
        .unwrap()
        .epochs
        .borrow()
        .clone()
        .unwrap();
    let a_hex = hex(&w.alice.device_id);
    tokio::task::spawn_blocking(move || {
        let (mut a_media, mut b_media) = (a_media, b_media);
        b_media.epoch(&now);
        // Four seconds of a muted join: never a 440 Hz peak from alice.
        let until = Instant::now() + Duration::from_secs(4);
        while Instant::now() < until {
            let s = b_media.stats();
            let peak = s["peaks"][a_hex.as_str()].as_f64();
            assert!(
                peak.is_none_or(|p| (p - 440.0).abs() > 20.0),
                "bob heard alice's voice before she unmuted: {s}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
        a_media.send("mute 0");
        a_media.next("muted", Duration::from_secs(5));
        b_media.hears(&a_hex, 440.0, Duration::from_secs(30));
        a_media.quit();
        b_media.quit();
    })
    .await
    .unwrap();
}

/// e2e/voice/realtime-transport.spec.ts, "a live call sends coarse reports over the existing socket and defers an update
/// until the call ends" (its report half; the update half is the updater's, the next plan's): with alice and bob in a
/// call, alice's coarse report is one op 58 frame on the open gateway socket (`n` 0, at most 1 KiB even at its largest,
/// never a request), at most one per 10 s; the instance takes it (the socket and the call stay up).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn coarse_reports_go_over_the_socket_in_a_live_call() {
    use dilla_client::features::voice::{CallStatsReport, stats_frame};
    use dilla_client::gateway::frames::{Op, decode};
    use dilla_client::state::ConnectionStatus;
    let w = world("voice-reports").await;
    let a = client(&w.alice).await;
    let b = client(&w.bob).await;
    for c in [&a, &b] {
        listed(c, w.voice).await;
        c.voice()
            .join(w.voice)
            .await
            .unwrap()
            .expect("the join succeeds");
        until(c, "in the call", |s| s.voice.call.phase == CallPhase::In).await;
    }
    let call = a
        .state()
        .borrow()
        .voice
        .call
        .call_id
        .expect("the call's id");
    // The frame: op 58 with no request number, a small fixed shape whatever the counts.
    let largest = CallStatsReport {
        candidate_type: u64::MAX,
        relay_protocol: Some(u64::MAX),
        rtt_ms: u64::MAX,
        fraction_lost_permille: u64::MAX,
        decrypt_failures: u64::MAX,
        frames_encrypted: u64::MAX,
    };
    for report in [CallStatsReport::default(), largest] {
        let bytes = stats_frame(call, &report).unwrap();
        assert!(bytes.len() <= 1024, "{} bytes", bytes.len());
        let frame = decode(&bytes).unwrap();
        assert_eq!((frame.op, frame.n), (Op::CALL_STATS, 0));
    }
    let report = CallStatsReport {
        candidate_type: 1,
        rtt_ms: 40,
        frames_encrypted: 500,
        ..CallStatsReport::default()
    };
    assert!(
        !a.voice().send_stats([0xee; 16], report),
        "a report of another call"
    );
    assert!(
        a.voice().send_stats(call, report),
        "a report goes on the open socket"
    );
    assert!(
        !a.voice().send_stats(call, report),
        "at most one report per 10 s"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    let s = a.state().borrow().clone();
    assert_eq!(
        s.connection.status,
        ConnectionStatus::Online,
        "the instance took the frame"
    );
    assert_eq!(s.voice.call.phase, CallPhase::In, "the call stays");
    let _ = a.voice().leave().await;
    assert!(!a.voice().send_stats(call, report), "no call, no report");
    drop(b);
}

/// The voice channel `name` of `community` once the client lists it.
async fn room_named(c: &Client, community: [u8; 16], name: &str) -> ChannelId {
    use dilla_client::state::CommunityId;
    let s = until(c, "the room is listed", |s| {
        s.channel_named(CommunityId(community), name).is_some()
    })
    .await;
    s.channel_named(CommunityId(community), name).unwrap().id
}

/// e2e/voice/bot-music.spec.ts "a new device uses /play within its first session", the trust half: alice is in a call
/// with bob, and bob's NEW device (its list published on sign-in, which alice has not read yet) joins it. Alice's cached
/// list of bob predates the device, so the core's gate first judges its leaf `E_DEVICE_UNLISTED`; the epoch follower
/// reads the group's leaves again (controller.ts `sendWithTrustRetry`'s rule) and the new list admits it. Alice stays in
/// the call and keys the new epoch, its roster naming the new device; no block is recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_known_contacts_new_device_joining_keeps_the_call() {
    use dilla_client::testing::host as th;
    let tag = "voice-newdev";
    let host = tokio::task::spawn_blocking(move || th::start_sfu_host(tag))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = th::sign_up(&host, &invite, "alice", "alice", tag).await;
    let bob = th::sign_up(&host, &invite, "bob", "bob", tag).await;
    let (host, alice, mut bob, community) = tokio::task::spawn_blocking(move || {
        let c = th::community_with(&host, &alice, "calls", &[&bob], &[(1, "room", None)]);
        th::clear_session(&alice);
        th::clear_session(&bob);
        (host, alice, bob, c)
    })
    .await
    .unwrap();
    let a = th::start(&alice).await;
    a.voice().start();
    let b = th::start(&bob).await;
    b.voice().start();
    let voice = room_named(&a, community, "room").await;
    room_named(&b, community, "room").await;
    a.voice().join(voice).await.unwrap().expect("alice joins");
    b.voice().join(voice).await.unwrap().expect("bob joins");
    let bob_first = DeviceId(bob.device_id);
    until(&a, "alice keys bob's first device", |s| {
        s.voice.call.roster.iter().any(|r| r.1 == bob_first)
    })
    .await;
    // Bob's new device: signed in and started, its own list published; alice has not read it.
    let d = th::second_device(&host, &mut bob, tag).await;
    d.voice().start();
    room_named(&d, community, "room").await;
    d.voice()
        .join(voice)
        .await
        .unwrap()
        .expect("the new device joins");
    let mine = d.state().borrow().account.device_id.expect("its id");
    let s = until(&a, "alice keys the new device's epoch, or leaves", |s| {
        s.voice.call.phase != CallPhase::In || s.voice.call.roster.iter().any(|r| r.1 == mine)
    })
    .await;
    assert_eq!(
        s.voice.call.phase,
        CallPhase::In,
        "alice stays in the call: {:?}; ring {:?}",
        s.voice.call,
        s.ring
    );
    assert_eq!(s.voice.call.error, None);
    // It holds: no refusal follows (the follower reads the gate every 250 ms).
    tokio::time::sleep(Duration::from_secs(2)).await;
    let s = a.state().borrow().clone();
    assert_eq!(s.voice.call.phase, CallPhase::In, "ring {:?}", s.ring);
    assert_eq!(s.voice.call.error, None);
    drop((a, b, d));
}

/// Alice's call routes, with one step in: her call's start waits until the test lets it go, and says when it got there
/// (the join has registered and joined the call group by then: something to tear down).
struct HoldStart {
    inner: Arc<dilla_client::calls::SocketCallRoutes<dilla_client::calls::NoHttp>>,
    reached: std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>,
    release: tokio::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
}

#[async_trait::async_trait]
impl dilla_client::calls::CallRoutes for HoldStart {
    async fn get_channel_call(
        &self,
        c: &[u8; 16],
    ) -> Result<dilla_client::calls::ChannelCall, dilla_client::calls::RouteError> {
        self.inner.get_channel_call(c).await
    }
    async fn post_group(&self, b: Vec<u8>) -> Result<u64, dilla_client::calls::RouteError> {
        self.inner.post_group(b).await
    }
    async fn get_group_info(
        &self,
        g: &[u8; 16],
    ) -> Result<Vec<u8>, dilla_client::calls::RouteError> {
        self.inner.get_group_info(g).await
    }
    async fn get_group_tree(
        &self,
        g: &[u8; 16],
    ) -> Result<Vec<u8>, dilla_client::calls::RouteError> {
        self.inner.get_group_tree(g).await
    }
    async fn post_resync(
        &self,
        g: &[u8; 16],
        b: Vec<u8>,
    ) -> Result<u64, dilla_client::calls::RouteError> {
        self.inner.post_resync(g, b).await
    }
    async fn post_commit(
        &self,
        g: &[u8; 16],
        b: Vec<u8>,
        idem: [u8; 16],
    ) -> Result<u64, dilla_client::calls::RouteError> {
        self.inner.post_commit(g, b, idem).await
    }
    async fn post_proposal(
        &self,
        g: &[u8; 16],
        b: Vec<u8>,
    ) -> Result<u64, dilla_client::calls::RouteError> {
        self.inner.post_proposal(g, b).await
    }
    async fn get_handshakes(
        &self,
        g: &[u8; 16],
        from: u64,
        limit: u64,
    ) -> Result<dilla_client::calls::HandshakePage, dilla_client::calls::RouteError> {
        self.inner.get_handshakes(g, from, limit).await
    }
    async fn start_call(
        &self,
        c: &[u8; 16],
        v: &str,
    ) -> Result<dilla_client::calls::CallStarted, dilla_client::calls::RouteError> {
        let reached = self.reached.lock().unwrap().take();
        if let Some(reached) = reached {
            let _ = reached.send(());
            if let Some(release) = self.release.lock().await.take() {
                let _ = release.await;
            }
        }
        self.inner.start_call(c, v).await
    }
    async fn end_call_if_alone(
        &self,
        c: &[u8; 16],
    ) -> Result<bool, dilla_client::calls::RouteError> {
        self.inner.end_call_if_alone(c).await
    }
    async fn decline_call(
        &self,
        c: &[u8; 16],
        t: u64,
    ) -> Result<(), dilla_client::calls::RouteError> {
        self.inner.decline_call(c, t).await
    }
}

/// w2-fix2 re-review (controller.ts `leave`: `await joining.done`): a leave while the join is in flight answers only once
/// the join has torn down what it holds. Alice's join has registered and joined the call group and its start is in
/// flight when she leaves; the leave does not answer while the start is held, and once it answers, her cancelled join
/// has answered and left the call it started (alone: the call is ended), so nothing of it is left at the instance.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_leave_while_joining_answers_after_the_joins_teardown() {
    use dilla_client::state::CommunityId;
    let tag = "voice-leave-joining";
    let host = tokio::task::spawn_blocking(move || world::start_host(tag))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = world::sign_up(&host, &invite, "alice", tag).await;
    let (host, alice, community, voice) = tokio::task::spawn_blocking(move || {
        let (c, v) = world::voice_community(&host, &alice, &[]);
        world::clear_session(&alice);
        (host, alice, c, ChannelId(v))
    })
    .await
    .unwrap();
    let a = client(&alice).await;
    listed(&a, voice).await;

    let (reached_tx, reached) = tokio::sync::oneshot::channel();
    let (release, release_rx) = tokio::sync::oneshot::channel();
    let gated = a
        .ring()
        .join_through(voice, CommunityId(community), move |inner| HoldStart {
            inner,
            reached: std::sync::Mutex::new(Some(reached_tx)),
            release: tokio::sync::Mutex::new(Some(release_rx)),
        });
    let mut joined = a
        .voice()
        .join_gated(voice, Some(CommunityId(community)), gated);
    tokio::time::timeout(WAIT, reached)
        .await
        .expect("the join reaches its start")
        .unwrap();

    let mut left = a.voice().leave();
    assert!(
        tokio::time::timeout(Duration::from_secs(2), &mut left)
            .await
            .is_err(),
        "the leave waits for the join's teardown, which waits for the held start"
    );
    let _ = release.send(());
    tokio::time::timeout(WAIT, &mut left)
        .await
        .expect("the leave answers once the join tore down")
        .unwrap()
        .expect("the leave is acknowledged");
    let answer = joined
        .try_recv()
        .expect("the join answered before the leave did");
    assert!(answer.is_err(), "the join was cancelled");

    // The started call was left (alone, so ended) before the leave answered.
    let read = a
        .calls()
        .routes()
        .get_channel_call(&voice.0)
        .await
        .expect("the call read");
    assert!(
        read.participants.is_empty(),
        "nobody is in the call: {:?}",
        read.call_id
    );
    until(&a, "alice is out", |s| {
        s.voice.call.phase == CallPhase::Idle
    })
    .await;
    drop(a);
    drop(host);
}

/// Round 1 of the removal fix (I1): a rejoin while the leave is still in flight waits for that leave. The leave's
/// self-Remove (built again after a catch-up when refused for its epoch) and its forget work on the call group by id; a
/// rejoin of the same call landing meanwhile would get a self-Remove of its new leaf and lose its group to the forget.
/// Alice's leave is held after it left the call here and before its self-Remove; her rejoin does not get in while it is
/// held, and once the leave finished, the rejoin lands and stays in the call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_rejoin_waits_for_the_leave_in_flight() {
    let tag = "voice-rejoin-leaving";
    let host = tokio::task::spawn_blocking(move || world::start_host(tag))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = world::sign_up(&host, &invite, "alice", tag).await;
    let (host, alice, voice) = tokio::task::spawn_blocking(move || {
        let (_, v) = world::voice_community(&host, &alice, &[]);
        world::clear_session(&alice);
        (host, alice, ChannelId(v))
    })
    .await
    .unwrap();
    let a = client(&alice).await;
    listed(&a, voice).await;
    tokio::time::timeout(WAIT, a.voice().join(voice))
        .await
        .expect("the first join answers")
        .unwrap()
        .expect("alice joins");
    until(&a, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    })
    .await;

    let (reached, release) = a.voice().hold_next_leave();
    let mut left = a.voice().leave();
    tokio::time::timeout(WAIT, reached)
        .await
        .expect("the leave reaches its self-Remove")
        .unwrap();
    // The leave has left the call here (its Idle is published before the hold), so the rejoin is a fresh join.
    until(&a, "the leave left the call here", |s| {
        s.voice.call.phase == CallPhase::Idle
    })
    .await;
    let mut rejoined = a.voice().join(voice);
    if let Ok(early) = tokio::time::timeout(Duration::from_secs(3), &mut rejoined).await {
        panic!("the rejoin waits for the leave in flight; it answered {early:?}");
    }
    assert_ne!(
        a.state().borrow().voice.call.phase,
        CallPhase::In,
        "the rejoin did not get in while the leave was held"
    );
    let _ = release.send(());
    let _ = tokio::time::timeout(WAIT, &mut left)
        .await
        .expect("the leave answers once let go");
    tokio::time::timeout(WAIT, &mut rejoined)
        .await
        .expect("the rejoin answers after the leave")
        .unwrap()
        .expect("alice rejoins");
    let s = until(&a, "alice is in the call again", |s| {
        s.voice.call.phase == CallPhase::In
    })
    .await;
    let group = s.voice.call.group_id.expect("the rejoined call's group");
    // The rejoined call keeps its group and leaf (no forget, no self-Remove of the new leaf): it still derives its
    // media keys a while later.
    tokio::time::sleep(Duration::from_secs(1)).await;
    a.calls()
        .media_epoch(&group)
        .expect("the rejoined call's group is held and keyed");
    assert_eq!(a.state().borrow().voice.call.phase, CallPhase::In);
    drop(a);
    drop(host);
}

/// Round 2 of the removal fix (R1-I1): a second leave while the first is still in flight (a double click, a window
/// handover beside the voice screen's leave, sign-out) finds no call; a rejoin after it still waits for the first
/// leave's self-Remove and forget, and the second leave answers only after the first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_rejoin_after_a_second_leave_waits_for_the_first() {
    let tag = "voice-rejoin-two-leaves";
    let host = tokio::task::spawn_blocking(move || world::start_host(tag))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = world::sign_up(&host, &invite, "alice", tag).await;
    let (host, alice, voice) = tokio::task::spawn_blocking(move || {
        let (_, v) = world::voice_community(&host, &alice, &[]);
        world::clear_session(&alice);
        (host, alice, ChannelId(v))
    })
    .await
    .unwrap();
    let a = client(&alice).await;
    listed(&a, voice).await;
    tokio::time::timeout(WAIT, a.voice().join(voice))
        .await
        .expect("the first join answers")
        .unwrap()
        .expect("alice joins");
    until(&a, "alice is in the call", |s| {
        s.voice.call.phase == CallPhase::In
    })
    .await;

    let (reached, release) = a.voice().hold_next_leave();
    let mut first = a.voice().leave();
    tokio::time::timeout(WAIT, reached)
        .await
        .expect("the first leave reaches its self-Remove")
        .unwrap();
    until(&a, "the first leave left the call here", |s| {
        s.voice.call.phase == CallPhase::Idle
    })
    .await;
    // The second leave finds no call. It answers only after the first (the chain); either way it has installed its own
    // `leave_done` by the end of this wait.
    let mut second = a.voice().leave();
    let second_early = tokio::time::timeout(Duration::from_secs(1), &mut second)
        .await
        .is_ok();
    let mut rejoined = a.voice().join(voice);
    if let Ok(early) = tokio::time::timeout(Duration::from_secs(3), &mut rejoined).await {
        panic!("the rejoin waits for the first leave still in flight; it answered {early:?}");
    }
    assert_ne!(a.state().borrow().voice.call.phase, CallPhase::In);
    assert!(
        !second_early,
        "the second leave answers only after the first"
    );
    let _ = release.send(());
    let _ = tokio::time::timeout(WAIT, &mut first)
        .await
        .expect("the first leave answers once let go");
    let _ = tokio::time::timeout(WAIT, &mut second)
        .await
        .expect("the second leave answers after the first");
    tokio::time::timeout(WAIT, &mut rejoined)
        .await
        .expect("the rejoin answers after the leaves")
        .unwrap()
        .expect("alice rejoins");
    let s = until(&a, "alice is in the call again", |s| {
        s.voice.call.phase == CallPhase::In
    })
    .await;
    let group = s.voice.call.group_id.expect("the rejoined call's group");
    tokio::time::sleep(Duration::from_secs(1)).await;
    a.calls()
        .media_epoch(&group)
        .expect("the rejoined call's group is held and keyed");
    assert_eq!(a.state().borrow().voice.call.phase, CallPhase::In);
    drop(a);
    drop(host);
}

// ---- Batch 4, Task 12: voice moderation ----

/// [`world`] with a second voice channel "target" in the community, and the community's id.
async fn moderated_world(tag: &'static str) -> (World, CommunityId, ChannelId) {
    let host = tokio::task::spawn_blocking(move || world::start_host(tag))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let alice = world::sign_up(&host, &invite, "alice", tag).await;
    let bob = world::sign_up(&host, &invite, "bob", tag).await;
    tokio::task::spawn_blocking(move || {
        let (community, voice) = world::voice_community(&host, &alice, &[&bob]);
        let (target, _, _) = world::ds_of(&host, &alice)
            .create_channel(&community, 1, "target")
            .unwrap();
        world::clear_session(&alice);
        world::clear_session(&bob);
        (
            World {
                host,
                alice,
                bob,
                voice: ChannelId(voice),
            },
            CommunityId(community),
            ChannelId(target),
        )
    })
    .await
    .unwrap()
}

/// A mutes B: B's moderation list shows `MUTED` once the op 54 nudge made it read the route again (R9: never op 50).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn the_moderation_list_reloads_on_community_changed() {
    let (w, community, _) = moderated_world("voice-mod-list").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    listed(&b, w.voice).await;
    let bob = UserId(w.bob.user_id);
    a.voice_moderation()
        .set(community, bob, true, false)
        .await
        .unwrap()
        .expect("alice mutes bob");
    until(&b, "bob's list shows him muted", |s| {
        moderated(s, community, bob) == moderation::MUTED
    })
    .await;
    a.voice_moderation()
        .set(community, bob, true, true)
        .await
        .unwrap()
        .expect("alice deafens bob");
    until(&b, "bob's list shows him muted and deafened", |s| {
        moderated(s, community, bob) == moderation::MUTED | moderation::DEAFENED
    })
    .await;
    a.voice_moderation()
        .set(community, bob, false, false)
        .await
        .unwrap()
        .expect("alice clears bob");
    until(&b, "bob's list is empty", |s| {
        moderated(s, community, bob) == 0
    })
    .await;
}

/// A server-muted member cannot unmute: the toggle answers `E_MODERATOR_MUTED` and `self_mute` stays as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_moderator_muted_member_cannot_unmute() {
    let (w, community, _) = moderated_world("voice-mod-unmute").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    let b_media = join_with_media(&w.host, &b, w.voice, 440).await;
    b.voice().set_muted(false);
    until(&b, "bob is unmuted", |s| !s.voice.self_mute).await;
    let bob = UserId(w.bob.user_id);
    a.voice_moderation()
        .set(community, bob, true, false)
        .await
        .unwrap()
        .expect("alice mutes bob");
    until(&b, "bob's list shows him muted", |s| {
        moderated(s, community, bob) == moderation::MUTED
    })
    .await;
    match b.voice().toggle_mute() {
        Err(ClientError::Sync(code)) => assert_eq!(code, "E_MODERATOR_MUTED"),
        other => panic!("the toggle answered {other:?}, want E_MODERATOR_MUTED"),
    }
    assert!(
        !b.state().borrow().voice.self_mute,
        "self_mute is unchanged"
    );
    // Muting himself is still his; unmuting again is refused.
    b.voice().set_muted(true);
    until(&b, "bob muted himself", |s| s.voice.self_mute).await;
    b.voice().set_muted(false);
    assert!(
        b.state().borrow().voice.self_mute,
        "the unmute changed nothing"
    );
    tokio::task::spawn_blocking(move || b_media.quit())
        .await
        .unwrap();
}

/// A moves B to another voice channel: B's call ends the way a media room end ends it (the desktop's session reports it
/// as `lost`), and B joins the target's call (AFK reason 4 with `moved_to`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_moderator_move_rejoins_the_new_channel() {
    let (w, _, target) = moderated_world("voice-mod-move").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    listed(&b, target).await;
    let b_media = join_with_media(&w.host, &b, w.voice, 440).await;
    let call = in_own_call(&b).await;
    a.voice_moderation()
        .move_member(w.voice, UserId(w.bob.user_id), target)
        .await
        .unwrap()
        .expect("alice moves bob");
    drop(b.voice().lost(call, "E_REMOVED"));
    let s = until(&b, "bob is in the target's call", |s| {
        s.voice.call.channel == Some(target) && s.voice.call.phase == CallPhase::In
    })
    .await;
    assert_eq!(s.voice.call.channel, Some(target));
    tokio::task::spawn_blocking(move || b_media.quit())
        .await
        .unwrap();
}

/// The /rtc gate refuses a deafened member's old token even on a signalling resume: the room gives up for good
/// (`E_DISCONNECTED`, which the media session reports as `lost`), and the call is started again at once with a token
/// of the grant as it is now.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_deafened_members_call_restarts_when_its_room_gives_up() {
    let (w, community, _) = moderated_world("voice-mod-restart").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    let b_media = join_with_media(&w.host, &b, w.voice, 440).await;
    let first = in_own_call(&b).await;
    a.voice_moderation()
        .set(community, UserId(w.bob.user_id), false, true)
        .await
        .unwrap()
        .expect("alice deafens bob");
    // `lost` answers once the call is started again (the join runs inside it).
    b.voice()
        .lost(first, "E_DISCONNECTED")
        .await
        .unwrap()
        .expect("lost answers");
    let s = until(&b, "bob is in the call again", |s| {
        s.voice.call.phase == CallPhase::In
    })
    .await;
    assert_eq!(s.voice.call.channel, Some(w.voice));
    assert_eq!(s.voice.call.error, None, "no error: the call restarted");
    tokio::task::spawn_blocking(move || b_media.quit())
        .await
        .unwrap();
}

/// The `(phase, next)` of every state the client publishes from now on (T16: a pending move sounds no leave).
type CallLog = Arc<std::sync::Mutex<Vec<(CallPhase, Option<ChannelId>)>>>;

fn record_calls(c: &Client) -> CallLog {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (log, mut rx) = (seen.clone(), c.state());
    tokio::spawn(async move {
        loop {
            let call = rx.borrow_and_update().voice.call.clone();
            {
                let mut log = log.lock().unwrap();
                if log.last() != Some(&(call.phase, call.next)) {
                    log.push((call.phase, call.next));
                }
            }
            if rx.changed().await.is_err() {
                break;
            }
        }
    });
    seen
}

/// A room that gave up for any reason but `E_DISCONNECTED` is a plain leave: its Idle never says "a move follows", so
/// the leave sounds at once, not after the network reads of the give-up path.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_given_up_room_that_may_not_restart_is_a_plain_idle() {
    let w = world("voice-lost-plain").await;
    let b = client(&w.bob).await;
    let b_media = join_with_media(&w.host, &b, w.voice, 440).await;
    let call = in_own_call(&b).await;
    let seen = record_calls(&b);
    b.voice()
        .lost(call, "E_CALL_ENDED")
        .await
        .unwrap()
        .expect("lost answers");
    until(&b, "bob is idle", |s| s.voice.call.phase == CallPhase::Idle).await;
    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.iter().all(|(_, next)| next.is_none()),
        "no pending move at any point: {seen:?}"
    );
    tokio::task::spawn_blocking(move || b_media.quit())
        .await
        .unwrap();
}

/// A room that gave up with `E_DISCONNECTED` may start the call again, so its Idle says a move follows; once the
/// decision is "no rejoin" (bob is not deafened) the move is settled and the leave sounds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_disconnected_room_that_is_not_restarted_settles_its_move() {
    let w = world("voice-lost-settle").await;
    let b = client(&w.bob).await;
    let b_media = join_with_media(&w.host, &b, w.voice, 440).await;
    let call = in_own_call(&b).await;
    let seen = record_calls(&b);
    b.voice()
        .lost(call, "E_DISCONNECTED")
        .await
        .unwrap()
        .expect("lost answers");
    let last = until(&b, "bob is idle", |s| {
        s.voice.call.phase == CallPhase::Idle && s.voice.call.next.is_none()
    })
    .await;
    assert_eq!(last.voice.call.channel, None);
    // The recorder runs on its own task and may not have logged the settled state yet: a bounded poll for it.
    for _ in 0..100 {
        if seen.lock().unwrap().last() == Some(&(CallPhase::Idle, None)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.contains(&(CallPhase::Idle, Some(w.voice))),
        "the give-up first says a restart may follow: {seen:?}"
    );
    assert_eq!(
        seen.last(),
        Some(&(CallPhase::Idle, None)),
        "and settles it: {seen:?}"
    );
    tokio::task::spawn_blocking(move || b_media.quit())
        .await
        .unwrap();
}

// ---- Voice room, Task 3.3: the chat of a call ----

fn line_in(s: &AppState, text: &str) -> Option<CallLine> {
    let lines = &s.voice.chat.lines;
    lines.iter().find(|l| l.text.as_str() == text).cloned()
}

fn texts(c: &Client) -> Vec<String> {
    let s = c.state().borrow().clone();
    let lines = s.voice.chat.lines.iter();
    lines.map(|l| l.text.as_str().to_owned()).collect()
}

/// `c` joins the call of `voice`, without media (so no device takes voice over from another of its person's).
async fn enter(c: &Client, voice: ChannelId) {
    c.voice().start();
    listed(c, voice).await;
    c.voice().join(voice).await.unwrap().expect("the join");
}

/// Waits until the call groups of all `clients` have the same `n` devices: each can read the others' next lines.
async fn together(clients: &[&Client], n: usize) {
    for c in clients {
        until(c, "everyone is in the call group", |s| {
            s.voice.call.roster.len() == n
        })
        .await;
    }
}

/// Mira owns the server; Ada has two devices. Lines reach whoever is in the call when they are sent, are nobody's
/// message, go with the call, and are refused by the host from a person in a timeout.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_line_reaches_the_others_and_no_joiner() {
    let tag = "voice-lines";
    let host = tokio::task::spawn_blocking(move || people::start_sfu_host(tag))
        .await
        .unwrap();
    let invite = host.invites.last().unwrap().clone();
    let mut mira = people::sign_up(&host, &invite, "mira", "mira", tag).await;
    let mut ada = people::sign_up(&host, &invite, "ada", "ada", tag).await;
    let sam = people::sign_up(&host, &invite, "sam", "sam", tag).await;
    let (host, mira_, ada_, sam, community) = tokio::task::spawn_blocking(move || {
        let rooms = [(0, "general", None), (1, "Lounge", None)];
        let c = people::community_with(&host, &mira, "home", &[&ada, &sam], &rooms);
        people::advance_clock(&host, 300);
        people::clear_session(&mira);
        people::clear_session(&ada);
        people::clear_session(&sam);
        (host, mira, ada, sam, CommunityId(c))
    })
    .await
    .unwrap();
    (mira, ada) = (mira_, ada_);
    let (m, a, s) = (
        people::start(&mira).await,
        people::start(&ada).await,
        people::start(&sam).await,
    );
    let a2 = people::second_device(&host, &mut ada, tag).await;
    // Mira's other device is online and in no call.
    let m2 = people::second_device(&host, &mut mira, tag).await;
    let shown = RecordingNotifier::new();
    let _notices = m2
        .notify()
        .start(&m2, Arc::new(shown.clone()), Arc::new(Nowhere), {
            Arc::new(|key, _| key.to_owned())
        });
    m2.notify().set_default(DefaultChoice::Everything).unwrap();
    let lounge = until(&m, "Lounge is listed", |s| {
        s.channel_named(community, "Lounge").is_some()
    })
    .await;
    let lounge = lounge.channel_named(community, "Lounge").unwrap().id;
    enter(&m, lounge).await;
    let began = until(&m, "mira is in", |s| s.voice.call.phase == CallPhase::In).await;
    assert!(!began.voice.chat.joined_late, "she began it");
    enter(&a, lounge).await;
    until(&a, "ada joined late", |s| s.voice.chat.joined_late).await;
    enter(&a2, lounge).await;
    together(&[&m, &a, &a2], 3).await;

    let quiet = m.state().borrow().clone();
    let listed = until(&m2, "mira's other device has the channels", |s| {
        s.channel(lounge).is_some() && s.channel_named(community, "general").is_some()
    })
    .await;
    let general = listed.channel_named(community, "general").unwrap().id;
    for c in [&a, &m2] {
        c.open_channel(general).await.unwrap().expect("opened");
    }
    m2.focus(None);
    let beside = until(&m2, "its empty timeline", |s| {
        s.timelines.contains_key(&general)
    })
    .await;
    let first = say(&a, "supper is ready").expect("sent");
    let taken = until(&a, "ada's line is sent", |s| {
        line_in(s, "supper is ready").is_some_and(|l| l.state == LineState::Sent)
    })
    .await;
    let mine = line_in(&taken, "supper is ready").unwrap();
    for other in [&m, &a2] {
        let s = until(other, "ada's line arrives", |s| {
            line_in(s, "supper is ready").is_some()
        })
        .await;
        let got = line_in(&s, "supper is ready").unwrap();
        assert_eq!(got.id, first);
        assert_eq!(got.user, UserId(ada.user_id));
        assert_eq!((got.log_seq, got.ts_ms), (mine.log_seq, mine.ts_ms));
    }
    let now = m.state().borrow().clone();
    assert_eq!(now.unread, quiet.unread, "no unread count");
    assert_eq!(now.timelines, quiet.timelines, "no history");

    // Sam has media: the instance can only disconnect whom its room lists. Built first, as in join_with_media.
    tokio::task::spawn_blocking(MediaPeer::build).await.unwrap();
    enter(&s, lounge).await;
    let link: Arc<MediaLink> = s.voice().media().borrow().clone().expect("a media link");
    let room = link.url.split_once("://").unwrap().1;
    let path = room.find('/').map_or("", |i| &room[i..]);
    let public = host.public.split_once("://").unwrap().1;
    let url = format!("ws://{}{path}", public.trim_end_matches('/'));
    let token = link.token.to_string();
    let epoch = link.epochs.borrow().clone().expect("the join epoch");
    let media = tokio::task::spawn_blocking(move || {
        let mut m = MediaPeer::start_with(&url, &token, 440, &[]);
        m.epoch(&epoch);
        m.next("connected", Duration::from_secs(30));
        m
    })
    .await
    .unwrap();
    until(&m, "sam is listed", |s| {
        in_call(s, lounge, sam.device_id, flags::IN_CALL)
    })
    .await;
    together(&[&m, &a, &a2, &s], 4).await;
    say(&m, "coming").expect("sent");
    until(&s, "sam reads the next line", |s| {
        line_in(s, "coming").is_some()
    })
    .await;
    assert_eq!(texts(&s), ["coming"], "and no earlier one");

    m.voice_moderation()
        .disconnect(lounge, UserId(sam.user_id))
        .await
        .unwrap()
        .expect("sam is disconnected");
    // What the desktop's session reports when the room ends.
    let call = s.state().borrow().voice.call.call_id;
    if let Some(call) = call {
        drop(s.voice().lost(call, "E_REMOVED"));
    }
    until(&s, "sam is out, and the lines with them", |s| {
        s.voice.call.phase == CallPhase::Idle && s.voice.chat.lines.is_empty()
    })
    .await;
    tokio::task::spawn_blocking(move || media.quit())
        .await
        .unwrap();
    together(&[&m, &a, &a2], 3).await;
    say(&m, "sam has left").expect("sent");
    until(&a, "ada reads it", |s| line_in(s, "sam has left").is_some()).await;
    assert_eq!(say(&s, "hello?"), Err(ChatRefused::NotInCall), "nor writes");
    assert!(texts(&s).is_empty());

    // Ada's device has not heard of the timeout: the host refuses, and the device then knows why.
    m.moderation()
        .timeout(community, UserId(ada.user_id), TimeoutLength::TenMinutes)
        .await
        .expect("the timeout lands");
    say(&a, "one more thing").expect("tried");
    until(&a, "the host refuses it", |s| {
        line_in(s, "one more thing").is_some_and(|l| l.state == LineState::Failed)
    })
    .await;
    until(&a, "ada's device knows of the timeout", |s| {
        let of = s.people.timeouts.get(&community);
        of.is_some_and(|t| t.contains_key(&UserId(ada.user_id)))
    })
    .await;
    assert_eq!(say(&a, "hm"), Err(ChatRefused::TimedOut));
    m.moderation()
        .timeout(community, UserId(ada.user_id), TimeoutLength::Clear)
        .await
        .expect("it is lifted");
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(line_in(&m.state().borrow(), "one more thing").is_none());

    let other = m2.state().borrow().clone();
    assert!(
        other.voice.chat.lines.is_empty(),
        "no line outside the call"
    );
    assert_eq!(other.unread, beside.unread);
    assert_eq!(other.timelines, beside.timelines);
    assert!(shown.shown().is_empty(), "nor a notification");
    assert_eq!(say(&m2, "hello?"), Err(ChatRefused::NotInCall));
    for line in ["supper is ready", "coming", "sam has left"] {
        assert!(!dilla_client::testing::holds_text(&other, line), "{line}");
    }
    // It would have been told: what is written in a text channel arrives.
    a.send_text(general, "in the channel".into())
        .await
        .unwrap()
        .unwrap();
    until(&m2, "a message of a text channel arrives", |s| {
        s.unread_of(general) == beside.unread_of(general) + 1
    })
    .await;
    tokio::time::timeout(Duration::from_secs(20), async {
        while shown.shown().is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("and is told");
    drop((m, m2, a, a2, s));
}

/// A window that is behind others and shows no channel.
struct Nowhere;

impl NotifyEnv for Nowhere {
    fn visible(&self) -> bool {
        false
    }
    fn on_screen(&self) -> Option<ChannelId> {
        None
    }
    fn presence(&self) -> Presence {
        Presence::Online
    }
}

/// A line that waits goes with the call it was written in: neither the same call, left and joined again, nor the next call
/// of the channel gets it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_waiting_line_reaches_no_later_call() {
    let w = world("voice-waiting").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    enter(&a, w.voice).await;
    enter(&b, w.voice).await;
    let of = |s: &AppState, state| {
        let lines = s.voice.chat.lines.iter().filter(|l| l.state == state);
        lines
            .map(|l| l.text.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    let group = |c: &Client| c.state().borrow().voice.call.group_id;
    for ends in [false, true] {
        together(&[&a, &b], 2).await;
        for n in 0..call_chat::MAX_QUEUED {
            say(&b, &format!("early {n}")).expect("written");
        }
        // The host's clock stands still, so its limit gives nothing back: the last ones wait.
        until(&b, "the first lines are sent", |s| {
            !of(s, LineState::Sent).is_empty()
        })
        .await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let waiting = of(&b.state().borrow(), LineState::Pending);
        assert!(!waiting.is_empty(), "some wait");
        let was = group(&b);
        assert!(was.is_some());

        if ends {
            // Who leaves alone ends the call.
            a.voice().leave().await.unwrap().expect("alice leaves");
            until(&b, "bob is alone", |s| s.voice.call.roster.len() == 1).await;
            let still = of(&b.state().borrow(), LineState::Pending);
            assert_eq!(still, waiting, "they wait until he leaves");
        }
        b.voice().leave().await.unwrap().expect("bob leaves");
        // The leave answers before its Idle is published: that snapshot is waited for, and the lines end with the call
        // in it (`end_call`), not later.
        let out = until(&b, "bob is out", |s| s.voice.call.phase == CallPhase::Idle).await;
        assert!(
            out.voice.chat.lines.is_empty(),
            "the lines go with the call"
        );
        let control = w.host.control.clone();
        tokio::task::spawn_blocking(move || world::advance_clock(&control, 60, false))
            .await
            .unwrap();
        enter(&b, w.voice).await;
        if ends {
            enter(&a, w.voice).await;
        }
        together(&[&a, &b], 2).await;
        assert_eq!(group(&b) == was, !ends, "the same call, or a new one");
        let later = format!("later {ends}");
        say(&b, &later).expect("written");
        until(&a, "alice reads the later line", |s| {
            line_in(s, &later).is_some()
        })
        .await;
        // As long as a line may wait, and more.
        tokio::time::sleep(call_chat::KEPT_FOR + Duration::from_secs(2)).await;
        assert_eq!(texts(&b), std::slice::from_ref(&later));
        let read = texts(&a);
        assert!(!read.iter().any(|l| waiting.contains(l)), "{ends}");
        if ends {
            assert_eq!(read, [later]);
        }
        let control = w.host.control.clone();
        tokio::task::spawn_blocking(move || world::advance_clock(&control, 60, false))
            .await
            .unwrap();
    }
}

/// The commit of a leaver's Remove that the instance refuses for its epoch (422, rule `"epoch"`: another commit took the
/// epoch first) is built again once the group is read, not left to the instance's next election: that comes only after
/// its watchdog's interval, which the test host's clock never reaches, and until then the call shows the leaver.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_remove_commit_refused_for_its_epoch_is_made_again() {
    remove_commit_refused_once(
        dilla_client::sync::faults::Lost::RefusedForEpoch,
        "voice-commit-epoch",
    )
    .await;
}

/// The same for a commit that lost its epoch to another one (409 `E_COMMIT_CONFLICT`): the refused commit is dropped
/// before it is built again, or a call group, whose log's end settles no staged commit, refuses the rebuild
/// (`E_CORE_STATE`) and the call keeps showing the leaver.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_remove_commit_that_lost_its_epoch_is_made_again() {
    remove_commit_refused_once(
        dilla_client::sync::faults::Lost::RefusedAsConflict,
        "voice-commit-conflict",
    )
    .await;
}

/// A 409 is no proof that a commit was refused: bob's commit of alice's Remove lands, its answer is not kept, and the
/// same commit sent again is answered `409 E_COMMIT_CONFLICT` (this commit won). Bob reads the group before he drops
/// anything, finds his own commit there, and stays in the call one epoch on: no rejoin, no removal of himself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_remove_commit_that_landed_and_is_answered_409_is_kept() {
    landed_commit_answered_409(false, "voice-commit-landed").await;
}

/// The same, and the read the 409 asks for fails partway: it proves nothing either, so the commit stays staged and the
/// next read finds it. Bob stays in the call.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_landed_commit_answered_409_survives_a_failed_read() {
    landed_commit_answered_409(true, "voice-commit-landed-read").await;
}

/// Alice leaves; bob's commit of her Remove lands and is answered 409 on its re-send (and then, with `read_fails`, his
/// next read of the group fails). Bob ends alone in the call one epoch on.
async fn landed_commit_answered_409(read_fails: bool, tag: &'static str) {
    use dilla_client::sync::faults::{Lost, commit_lost, lose_commit};
    let w = world(tag).await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    enter(&a, w.voice).await;
    enter(&b, w.voice).await;
    together(&[&a, &b], 2).await;
    let before = b.state().borrow().voice.call.epoch.expect("bob's epoch");
    let group = b
        .state()
        .borrow()
        .voice
        .call
        .group_id
        .expect("bob's call group");
    lose_commit(group, Lost::LandedThenResent);
    if read_fails {
        dilla_client::sync::faults::then_fail_read(group, w.bob.device_id);
    }
    a.voice().leave().await.unwrap().expect("alice leaves");
    assert!(
        commit_lost(group, WAIT).await,
        "bob's commit lands and its re-send is answered"
    );
    let alone = until(&b, "bob is alone", |s| s.voice.call.roster.len() == 1).await;
    assert_eq!(
        alone.voice.call.epoch,
        Some(before + 1),
        "his own commit, once"
    );
    // He stays: his commit is his, not one to rejoin over or to be removed by.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let s = b.state().borrow().clone();
    assert_eq!(
        s.voice.call.phase,
        CallPhase::In,
        "bob is still in the call"
    );
    assert_eq!(s.voice.call.group_id, Some(group));
    assert_eq!(s.voice.call.error, None);
    assert_eq!(
        s.voice.call.epoch,
        Some(before + 1),
        "no rejoin moved it again"
    );
}

/// A commit staged while a refused one waits to be settled is not the refused one (Opus review of e52212998). Bob's
/// commit of alice's Remove lands, its re-send is answered 409, and the read after it fails; before the delayed settle
/// decides, another commit is staged at the new epoch, as the call's hourly rotation stages its own off the lane. The
/// settle drops only a commit of the epoch the refused one was built on: the rotation's stays staged.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_commit_staged_while_a_refused_one_settles_is_kept() {
    use dilla_client::client::read_faults;
    use dilla_client::sync::faults::{
        Lost, commit_lost, commit_staged_during_settle, lose_commit, stage_during_settle,
        then_fail_read,
    };
    let w = world("voice-commit-settle-stage").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    enter(&a, w.voice).await;
    enter(&b, w.voice).await;
    together(&[&a, &b], 2).await;
    let group = b
        .state()
        .borrow()
        .voice
        .call
        .group_id
        .expect("bob's call group");
    lose_commit(group, Lost::LandedThenResent);
    then_fail_read(group, w.bob.device_id);
    stage_during_settle(group);
    a.voice().leave().await.unwrap().expect("alice leaves");
    assert!(
        commit_lost(group, WAIT).await,
        "bob's commit lands and its re-send is answered"
    );
    until(&b, "bob is alone", |s| s.voice.call.roster.len() == 1).await;
    assert!(
        commit_staged_during_settle(group, WAIT).await,
        "the other commit is staged during the settle"
    );
    let deadline = Instant::now() + WAIT;
    while !read_faults::lane_idle(&b, group) {
        assert!(Instant::now() < deadline, "the settle ends");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        read_faults::commit_staged(&b, group).await,
        "the rotation's commit is still staged"
    );
}

/// [`remove_commit_refused`] with one refusal.
async fn remove_commit_refused_once(how: dilla_client::sync::faults::Lost, tag: &'static str) {
    remove_commit_refused(&[how], false, tag).await;
}

/// PR #343 review: the read a timing refusal asks for fails before it reads anything. Nothing new is in the group's
/// log then, so the read owed after it applies nothing and arms no volunteer: the rebuild waits for a read that reaches
/// the end, rather than for the instance's next election, and bob's roster drops alice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_remove_commit_refused_for_its_epoch_survives_a_failed_read() {
    use dilla_client::sync::faults::Lost;
    remove_commit_refused(&[Lost::RefusedForEpoch], true, "voice-commit-epoch-read").await;
}

/// PR #343 review: each cause has its own bound. A conflict's rebuild (attempt 1) refused for its epoch is still built
/// once more, not taken for a second timing refusal.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_conflict_then_an_epoch_refusal_are_each_built_again() {
    use dilla_client::sync::faults::Lost;
    let how = [Lost::RefusedAsConflict, Lost::RefusedForEpoch];
    remove_commit_refused(&how, false, "voice-commit-conflict-epoch").await;
}

/// Alice leaves the call; bob's first commits of her Remove are answered `how`, in turn (and then, with `read_fails`,
/// his next read of the group fails); bob's roster drops her all the same.
async fn remove_commit_refused(
    how: &[dilla_client::sync::faults::Lost],
    read_fails: bool,
    tag: &'static str,
) {
    use dilla_client::sync::faults::{commit_lost, lose_commits};
    let w = world(tag).await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    enter(&a, w.voice).await;
    enter(&b, w.voice).await;
    together(&[&a, &b], 2).await;
    let group = b
        .state()
        .borrow()
        .voice
        .call
        .group_id
        .expect("bob's call group");
    lose_commits(group, how);
    if read_fails {
        dilla_client::sync::faults::then_fail_read(group, w.bob.device_id);
    }
    a.voice().leave().await.unwrap().expect("alice leaves");
    assert!(
        commit_lost(group, WAIT).await,
        "bob's commit of her Remove is refused"
    );
    until(&b, "bob is alone", |s| s.voice.call.roster.len() == 1).await;
}

/// A line written the moment somebody joined is delivered, to the joiner too: the writer's call gate may still hold the
/// joiner's leaf pending (`E_DEVICE_LIST_STALE`, their device list not read yet), or the line be sealed for the epoch
/// before the join (422, rule `"epoch"`), and the send is built again once per cause rather than failed for good. Three
/// joins, each as close to the line as a person could be.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_line_just_after_a_join_is_delivered() {
    let w = world("voice-line-join").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    enter(&a, w.voice).await;
    until(&a, "alice is in", |s| s.voice.call.phase == CallPhase::In).await;
    listed(&b, w.voice).await;
    // Three lines from one device, each within the instance's limit (four call states per ten seconds). A line refused
    // for its epoch spends one of those too (the limit is taken before the epoch is checked) and the host's clock
    // stands still, so each join is given a window of its own: the clock moves ten seconds after it.
    for n in 0..3 {
        together(&[&a], 1).await;
        b.voice().join(w.voice).await.unwrap().expect("bob joins");
        let text = format!("just now {n}");
        // As soon as the window lets her: while her call's gate holds bob's leaf pending her call is paused, and the
        // chat refuses to be written into (the published state a writer sees). A line written before the pause is
        // published is the one the rebuild carries.
        if say(&a, &text) == Err(ChatRefused::Paused) {
            until(&a, "alice's call is not paused", |s| !s.voice.call.paused()).await;
            say(&a, &text).expect("written");
        }
        let ended = until(&a, "alice's line is answered", |s| {
            line_in(s, &text)
                .is_some_and(|l| matches!(l.state, LineState::Sent | LineState::Failed))
        })
        .await;
        let state = line_in(&ended, &text).unwrap().state;
        assert_eq!(state, LineState::Sent, "line {n}");
        until(&b, "bob reads it", |s| line_in(s, &text).is_some()).await;
        b.voice().leave().await.unwrap().expect("bob leaves");
        until(&b, "bob is out", |s| s.voice.call.phase == CallPhase::Idle).await;
        let control = w.host.control.clone();
        tokio::task::spawn_blocking(move || world::advance_clock(&control, 10, false))
            .await
            .unwrap();
    }
    drop((a, b));
}

/// Writes `text` into the chat of the call `client` is in.
fn say(client: &Client, text: &str) -> Result<[u8; 16], ChatRefused> {
    let call = client.state().borrow().voice.call.group_id;
    call_chat::send(client, call.unwrap_or_default(), text)
}

/// Lines share a limit with the other call states and with nothing else: however many wait, a mute is told to the call at
/// once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
async fn a_flood_of_lines_holds_back_no_mute() {
    let w = world("voice-flood").await;
    let (a, b) = (client(&w.alice).await, client(&w.bob).await);
    let a_media = join_with_media(&w.host, &a, w.voice, 440).await;
    let b_media = join_with_media(&w.host, &b, w.voice, 660).await;
    until(&a, "bob is listed", |s| {
        in_call(s, w.voice, w.bob.device_id, flags::IN_CALL)
    })
    .await;
    // Bob's own state carries the call `say` writes into: the join answered before it was shown.
    in_own_call(&b).await;
    let mut flood = 0;
    while flood < 50 && say(&b, &format!("flood {flood}")).is_ok() {
        flood += 1;
    }
    assert!(flood >= call_chat::MAX_QUEUED);
    b.voice().set_muted(true);
    until(&a, "alice sees the mute", |s| {
        in_call(s, w.voice, w.bob.device_id, flags::SELF_MUTE)
    })
    .await;
    let waits = |s: &AppState| {
        let lines = s.voice.chat.lines.iter();
        lines.filter(|l| l.state == LineState::Pending).count()
    };
    assert!(waits(&b.state().borrow()) > 0, "lines still wait");
    // The host's clock stands still, so its limit gives nothing back: it answers 429, and the lines wait.
    tokio::time::sleep(Duration::from_secs(6)).await;
    let sent = |s: &AppState| {
        let lines = s.voice.chat.lines.iter();
        lines.filter(|l| l.state == LineState::Sent).count()
    };
    assert_eq!(sent(&b.state().borrow()), 4, "the limit");
    let control = w.host.control.clone();
    tokio::task::spawn_blocking(move || world::advance_clock(&control, 60, false))
        .await
        .unwrap();
    until(&b, "the lines are settled", |s| waits(s) == 0).await;
    let all = sent(&b.state().borrow());
    assert_eq!(all, call_chat::MAX_QUEUED, "none was lost to the limit");
    tokio::task::spawn_blocking(move || {
        a_media.quit();
        b_media.quit();
    })
    .await
    .unwrap();
}
