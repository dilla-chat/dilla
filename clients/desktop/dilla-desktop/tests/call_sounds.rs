//! Live bug T9: the join and leave ticks of a call reach the speaker, with no window open, through the instance's state
//! observer (`ring::effects::watch_instance`) and the app's sounds player, on a fake audio host.
//!
//! The sounds' audio host is app-wide (`voice_settings::sounds::set_host`), so this binary keeps the tests that play to
//! it apart from the ring tests and runs them one at a time. The fake host is the automation build's.
#![cfg(feature = "automation")]

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::features::notify::SettingsSource;
use dilla_client::seams::InstanceId;
use dilla_client::state::voice::{OwnCall, VoiceParticipant, flags};
use dilla_client::state::{AppState, ChannelId, CommunityId, DeviceId, Member, UserId};
use dilla_desktop::screens::ring::effects;
use dilla_desktop::screens::voice_settings::sounds;
use dilla_desktop::screens::voice_settings::testing::FakeHost;
use dilla_media::noise::FRAME_SAMPLES;
use gpui::TestAppContext;

const ROOM: ChannelId = ChannelId([9; 16]);
const SERVER: CommunityId = CommunityId([1; 16]);
const ME: UserId = UserId([1; 16]);
const BOT: UserId = UserId([0xb0; 16]);

/// One test at a time plays to the app-wide host.
static SERIAL: Mutex<()> = Mutex::new(());

/// This device in the call of `ROOM`, with `(user, device)` in it; device 10 is this device. The Bot is a member of kind 1.
fn in_call(rows: &[(UserId, u8)]) -> Arc<AppState> {
    let mut s = AppState::default();
    s.account.user_id = Some(ME);
    s.account.device_id = Some(DeviceId([10; 16]));
    s.members.insert(
        SERVER,
        [(ME, 0), (UserId([2; 16]), 0), (BOT, 1)]
            .into_iter()
            .map(|(user_id, kind)| Member {
                user_id,
                username: String::new(),
                display: String::new(),
                kind,
                role_ids: Vec::new(),
                status_msg: String::new(),
                bio: String::new(),
            })
            .collect(),
    );
    s.voice.place(
        ROOM,
        Some(ROOM.0),
        rows.iter()
            .map(|(user_id, d)| VoiceParticipant {
                user_id: *user_id,
                device_id: DeviceId([*d; 16]),
                flags: flags::IN_CALL,
                own: *d == 10,
            })
            .collect(),
    );
    s.voice.call = OwnCall {
        phase: CallPhase::In,
        channel: Some(ROOM),
        community: Some(SERVER),
        call_id: Some(ROOM.0),
        ..OwnCall::default()
    };
    Arc::new(s)
}

/// A running instance with no window, its state set by the test, its preferences `prefs`.
fn instance(
    cx: &mut TestAppContext,
    prefs: HashMap<String, String>,
) -> tokio::sync::watch::Sender<Arc<AppState>> {
    let (tx, rx) = tokio::sync::watch::channel(Arc::new(AppState::default()));
    let prefs: Rc<dyn SettingsSource> = Rc::new(prefs);
    cx.update(|cx| effects::watch_instance(InstanceId(1), 1001, rx, prefs, cx));
    cx.run_until_parked();
    tx
}

/// What the speaker plays until `loud` samples over 1000 were heard (a tick has about 10 000), or 10 s passed.
fn hear_a_tick(host: &FakeHost) -> usize {
    let end = Instant::now() + Duration::from_secs(10);
    let mut loud = 0;
    while Instant::now() < end && loud <= 2000 {
        loud += host
            .pull(FRAME_SAMPLES)
            .iter()
            .filter(|s| s.abs() > 1000)
            .count();
        // The player feeds the speaker in real time, a frame every 10 ms.
        std::thread::sleep(Duration::from_millis(10));
    }
    loud
}

fn joining_ticks(
    cx: &mut TestAppContext,
    joiner: UserId,
    prefs: HashMap<String, String>,
) -> FakeHost {
    let _serial = SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cx.update(dilla_desktop::install);
    let host = FakeHost::new();
    sounds::set_host(Arc::new(host.clone()));
    // The app-wide speaker choice starts unset, as at a start where Settings was never opened.
    sounds::set_output_device(None);
    let tx = instance(cx, prefs);
    assert!(cx.windows().is_empty(), "no window is open");
    // The first look at the call: the people already there make no sound.
    tx.send_replace(in_call(&[(ME, 10), (UserId([2; 16]), 20)]));
    cx.run_until_parked();
    assert_eq!(
        host.outputs_opened(),
        0,
        "nothing plays for those already there"
    );
    tx.send_replace(in_call(&[(ME, 10), (UserId([2; 16]), 20), (joiner, 30)]));
    cx.run_until_parked();
    let loud = hear_a_tick(&host);
    assert!(loud > 2000, "the join tick is audible: {loud} loud samples");
    assert_eq!(host.outputs_opened(), 1);
    host
}

/// Another person joining the call this device is in plays the join tick, with every window closed.
#[gpui::test]
fn a_peer_joining_the_call_plays_a_tick_with_no_window(cx: &mut TestAppContext) {
    joining_ticks(cx, UserId([3; 16]), HashMap::new());
}

/// The Bot is a person here (Jonas, 2026-12-04; useSounds.tsx has no bot case): its join ticks.
#[gpui::test]
fn the_bot_joining_plays_a_tick(cx: &mut TestAppContext) {
    joining_ticks(cx, BOT, HashMap::new());
}

/// Fix round 1: the ticks play on the speaker Settings → Voice chose (`voice.output`), read from the instance's preferences
/// by its observer; no Settings window is ever built.
#[gpui::test]
fn the_tick_plays_on_the_chosen_speaker_with_no_settings_window(cx: &mut TestAppContext) {
    let prefs = HashMap::from([(
        dilla_client::features::voice_prefs::values::OUTPUT.to_owned(),
        "usb-headset".to_owned(),
    )]);
    let host = joining_ticks(cx, UserId([3; 16]), prefs);
    assert_eq!(
        host.playing_on().as_deref(),
        Some("usb-headset"),
        "the chosen speaker, not the system default (speakers)"
    );
}
