//! A phone-shaped call (phone voice plan, S2): the one call driver with no share and no sounds, push to talk not allowed
//! and a platform hold, joined against a real dillad (dilla-testhost with its in-process LiveKit) through
//! `Client::voice().join`, as the phones' engine will.

use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_call_session::{CallSession, Parts, Platform};
use dilla_client::calls::CallPhase;
use dilla_client::features::voice_prefs::values::VoiceValues;
use dilla_client::state::{AppState, ChannelId};
use dilla_media::gate::{InputConfig, SensitivityConfig};

#[path = "../../dilla-client/tests/support/call_world.rs"]
mod call_world;

#[path = "../../dilla-desktop/tests/support/media.rs"]
mod media_slot;

const CALL_WAIT: Duration = Duration::from_secs(45);

/// The phone's input stage: the input volume, the sensitivity gate as set (a phone has no push to talk to turn it off).
fn phone_stage(v: &VoiceValues) -> InputConfig {
    InputConfig {
        gain: v.input_volume.min(200) as f32 / 100.0,
        gate: SensitivityConfig {
            enabled: true,
            auto: v.sensitivity_auto,
            threshold_db: v.sensitivity_db as f32,
        },
    }
}

async fn until(client: &dilla_client::Client, what: &str, pred: impl Fn(&AppState) -> bool) {
    let mut rx = client.state();
    let deadline = Instant::now() + CALL_WAIT;
    loop {
        if pred(&rx.borrow_and_update()) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        let _ = tokio::time::timeout(Duration::from_millis(200), rx.changed()).await;
    }
}

fn wait(what: &str, pred: impl Fn() -> bool) {
    let deadline = Instant::now() + CALL_WAIT;
    while !pred() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "needs dillad: target/dilla-testhost and the wasi core (the desktop-gpui CI job runs it with --ignored on Linux)"]
fn a_phone_shaped_call_joins_and_a_hold_closes_it_at_the_media() {
    let _slot = media_slot::media_slot();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tag = "phone-call";
    let (_host, alice, voice) = rt.block_on(async {
        let host = tokio::task::spawn_blocking(move || call_world::start_host_reachable(tag))
            .await
            .unwrap();
        let invite = host.invites.last().unwrap().clone();
        let alice = call_world::sign_up(&host, &invite, "alice", tag).await;
        let (host, alice, voice) = tokio::task::spawn_blocking(move || {
            let (_, v) = call_world::voice_community(&host, &alice, &[]);
            call_world::clear_session(&alice);
            (host, alice, ChannelId(v))
        })
        .await
        .unwrap();
        let a = call_world::start(&alice).await;
        call_world::connected(&a).await;
        a.voice().start();
        until(&a, "the voice channel is listed", |s| {
            s.channel(voice).is_some()
        })
        .await;
        (host, a, voice)
    });
    // A push-to-talk mode synced from the desktop: on the phone it never mutes (the key is never held here).
    alice.prefs().set("voice.mode", &"ptt").unwrap();
    let (platform, controls) = Platform::new(
        Arc::new(|| false),
        false,
        phone_stage,
        Duration::from_secs(2),
    );
    let session = CallSession::start(
        &alice,
        Parts::audio(platform, dilla_media::devices::system()),
    )
    .expect("the session starts");
    let joined = alice.voice().join(voice);
    rt.block_on(async {
        joined.await.expect("an answer").expect("joined");
        until(&alice, "the call is joined", |s| {
            s.voice.call.phase == CallPhase::In
        })
        .await;
    });
    wait("the microphone opens, push to talk or not", || {
        session.mic_muted() == Some(false)
    });
    assert_eq!(session.speaker_deafened(), Some(false));
    assert!(session.media_live());

    // Another call takes the audio: the media is muted and deafened, the person's switches are left as they were.
    controls.hold(true);
    wait("the hold closes the media", || {
        session.mic_muted() == Some(true) && session.speaker_deafened() == Some(true)
    });
    let s = alice.state().borrow().clone();
    assert!(
        !s.voice.self_mute && !s.voice.self_deaf,
        "the person's own switches are untouched"
    );
    assert_eq!(s.voice.call.phase, CallPhase::In, "the call goes on");
    // A route change meanwhile reopens the devices and opens nothing.
    controls.route_changed();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(session.mic_muted(), Some(true), "still held");

    // Released: what the person chose comes back.
    controls.hold(false);
    wait("the release opens it again", || {
        session.mic_muted() == Some(false) && session.speaker_deafened() == Some(false)
    });

    // Leaving ends the media; the session's drop then has nothing live to wait for.
    let left = alice.voice().leave();
    rt.block_on(async {
        let _ = tokio::time::timeout(CALL_WAIT, left).await;
    });
    wait("the media ends with the leave", || !session.media_live());
    drop(session);
    alice.stop();
}
