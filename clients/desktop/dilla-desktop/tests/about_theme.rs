//! Seasonal sounds Task 6: the About theme (spec A1–A8). About & updates is drawn in a test window over the automation
//! build's fake audio host; what the app's player has in its loop slot is read after each of its frames
//! (`sounds::loop_seen`). The player is app-wide, so the tests run one at a time.
#![cfg(feature = "automation")]

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_client::state::AppState;
use dilla_client::state::voice::OwnCall;
use dilla_desktop::screens::user_settings::{about, about_theme};
use dilla_desktop::screens::voice::session::{SOUND_LEAD, SoundFeeder};
use dilla_desktop::screens::voice_settings::sounds::{self, LoopSeen};
use dilla_desktop::screens::voice_settings::testing::FakeHost;
use dilla_desktop::slots::SlotCx;
use dilla_media::playout::PlayoutSink;
use gpui::{
    Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext, VisualTestContext,
    Window, div,
};

/// One test at a time plays to the app-wide player.
static SERIAL: Mutex<()> = Mutex::new(());

/// About & updates, or (`about: false`) another section.
struct Host {
    ctx: SlotCx,
    about: bool,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.about {
            about::view(&self.ctx, window, cx)
        } else {
            div().child("Profile").into_any_element()
        };
        div().size_full().child(body)
    }
}

fn state(phase: CallPhase, output_volume: u32) -> Arc<AppState> {
    let mut s = AppState::default();
    s.voice.call = OwnCall {
        phase,
        ..OwnCall::default()
    };
    s.voice_prefs.values.output_volume = output_volume;
    Arc::new(s)
}

/// A fresh player on a fake host, then the window with About open (or not), over `state`.
fn open(
    cx: &mut TestAppContext,
    state: Arc<AppState>,
    about: bool,
) -> (Entity<Host>, &mut VisualTestContext) {
    cx.update(dilla_desktop::install);
    sounds::set_host(Arc::new(FakeHost::new()));
    sounds::set_output_device(None);
    let (host, vcx) = cx.add_window_view(|_, _| Host {
        ctx: SlotCx {
            state,
            ..SlotCx::default()
        },
        about,
    });
    vcx.simulate_resize(gpui::size(gpui::px(1280.0), gpui::px(900.0)));
    vcx.run_until_parked();
    (host, vcx)
}

fn show_about(host: &Entity<Host>, vcx: &mut VisualTestContext, about: bool) {
    host.update(vcx, |h, cx| {
        h.about = about;
        cx.notify();
    });
    vcx.run_until_parked();
}

fn set_state(host: &Entity<Host>, vcx: &mut VisualTestContext, state: Arc<AppState>) {
    host.update(vcx, |h, cx| {
        h.ctx.state = state;
        cx.notify();
    });
    vcx.run_until_parked();
}

/// Waits (in real time: the player feeds the fake speaker every 10 ms) until the loop slot satisfies `done`.
fn wait_for(
    vcx: &mut VisualTestContext,
    what: &str,
    done: impl Fn(Option<LoopSeen>) -> bool,
) -> Option<LoopSeen> {
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        // An update flushes the app's effects, which releases the entities the last frame let go of (an app update: the
        // window may be closed).
        vcx.cx.update(|_| {});
        vcx.run_until_parked();
        let seen = sounds::loop_seen();
        if done(seen) {
            return seen;
        }
        assert!(Instant::now() < end, "{what}: the slot holds {seen:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn playing(vcx: &mut VisualTestContext) -> LoopSeen {
    wait_for(vcx, "the theme plays", |s| s.is_some_and(|s| !s.fading)).expect("a loop")
}

fn silent(vcx: &mut VisualTestContext, what: &str) {
    wait_for(vcx, what, |s| s.is_none());
}

/// Nothing starts for `for_ms`: the slot stays empty.
fn stays_silent(vcx: &mut VisualTestContext, what: &str, for_ms: u64) {
    let end = Instant::now() + Duration::from_millis(for_ms);
    while Instant::now() < end {
        vcx.cx.update(|_| {});
        vcx.run_until_parked();
        assert_eq!(sounds::loop_seen(), None, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    SERIAL
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[gpui::test]
fn opening_about_plays_from_the_start(cx: &mut TestAppContext) {
    let _turn = lock();
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    let first = playing(vcx);
    assert!(first.played < 48_000, "from the start: {first:?}");
    assert_eq!(first.gain, about_theme::GAIN);
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// Open, close and open again at once: one loop, a new one, from sample 0.
#[gpui::test]
fn reopening_restarts_with_one_copy(cx: &mut TestAppContext) {
    let _turn = lock();
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    std::thread::sleep(Duration::from_millis(300));
    let first = playing(vcx);
    show_about(&host, vcx, false);
    show_about(&host, vcx, true);
    let again =
        wait_for(vcx, "the new loop", |s| s.is_some_and(|s| s.id != first.id)).expect("a loop");
    assert!(!again.fading);
    assert!(
        again.played < first.played.max(48_000),
        "from the start again: {again:?} after {first:?}"
    );
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// Another section, or the window closing: the theme fades to silence.
#[gpui::test]
fn leaving_about_by_any_route_stops_it(cx: &mut TestAppContext) {
    let _turn = lock();
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    playing(vcx);
    show_about(&host, vcx, false);
    let fading = wait_for(vcx, "a fade or silence", |s| s.is_none_or(|s| s.fading));
    assert!(fading.is_none_or(|s| s.fading));
    silent(vcx, "another section");

    show_about(&host, vcx, true);
    playing(vcx);
    vcx.update(|window, _| window.remove_window());
    vcx.run_until_parked();
    silent(vcx, "the window closed");
}

/// Samples ready at once (no decode delay), so a broken gate would start the loop immediately.
fn ready_samples(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.set_global(about_theme::TestSamples(Some(Arc::from(vec![
            1000i16;
            48_000
        ]))))
    });
}

#[gpui::test]
fn call_sounds_off_is_silent(cx: &mut TestAppContext) {
    let _turn = lock();
    ready_samples(cx);
    cx.update(|cx| cx.set_global(about_theme::LocalCallSounds(false)));
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    stays_silent(vcx, "Call sounds off", 300);
    show_about(&host, vcx, false);
}

/// Waits until the loop `id` plays at `gain` (a ramp has ended), still not fading.
fn at_gain(vcx: &mut VisualTestContext, id: u64, gain: f32) -> LoopSeen {
    wait_for(vcx, &format!("gain {gain}"), |s| {
        s.is_some_and(|s| s.id == id && !s.fading && (s.gain - gain).abs() < 1e-4)
    })
    .expect("a loop")
}

/// A4 (2026-12-19): About opened in a call plays at 0.4 times its gain.
#[gpui::test]
fn in_a_call_at_open_it_plays_at_0_4_gain(cx: &mut TestAppContext) {
    let _turn = lock();
    ready_samples(cx);
    let (host, vcx) = open(cx, state(CallPhase::In, 100), true);
    let seen = playing(vcx);
    assert!(
        (seen.gain - about_theme::GAIN * 0.4).abs() < 1e-6,
        "{seen:?}"
    );
    assert_eq!(about_theme::IN_CALL_GAIN_FACTOR, 0.4);
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// A call starting while it plays keeps the same loop playing (no restart) and ramps its gain down.
#[gpui::test]
fn a_call_starting_mid_play_lowers_the_gain_without_restarting(cx: &mut TestAppContext) {
    let _turn = lock();
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    let first = playing(vcx);
    assert_eq!(first.gain, about_theme::GAIN);
    set_state(&host, vcx, state(CallPhase::Joining, 100));
    let lowered = at_gain(vcx, first.id, about_theme::GAIN * 0.4);
    assert!(lowered.played >= first.played, "not restarted: {lowered:?}");
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// The call ending ramps the same loop back to full gain; the theme never restarted.
#[gpui::test]
fn the_call_ending_restores_full_gain(cx: &mut TestAppContext) {
    let _turn = lock();
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    let first = playing(vcx);
    set_state(&host, vcx, state(CallPhase::In, 100));
    let low = at_gain(vcx, first.id, about_theme::GAIN * 0.4);
    set_state(&host, vcx, state(CallPhase::Idle, 100));
    let back = at_gain(vcx, first.id, about_theme::GAIN);
    assert!(back.played >= low.played, "not restarted: {back:?}");
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// "Call sounds" off is silent, in a call or not.
#[gpui::test]
fn call_sounds_off_is_silent_in_a_call_too(cx: &mut TestAppContext) {
    let _turn = lock();
    ready_samples(cx);
    cx.update(|cx| cx.set_global(about_theme::LocalCallSounds(false)));
    let (host, vcx) = open(cx, state(CallPhase::In, 100), true);
    stays_silent(vcx, "Call sounds off, in a call", 300);
    show_about(&host, vcx, false);
}

#[gpui::test]
fn the_theme_is_decoded_once(cx: &mut TestAppContext) {
    let _turn = lock();
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    playing(vcx);
    for _ in 0..3 {
        show_about(&host, vcx, false);
        show_about(&host, vcx, true);
    }
    playing(vcx);
    assert_eq!(about_theme::decode_count(), 1);
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// A3: half the file's level, times the output volume: at 50 % a quarter.
#[gpui::test]
fn the_volume_halves_and_follows_output_volume(cx: &mut TestAppContext) {
    let _turn = lock();
    let (host, vcx) = open(cx, state(CallPhase::Idle, 50), true);
    let seen = playing(vcx);
    assert!((seen.gain - 0.25).abs() < 1e-6, "{seen:?}");
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// A6: a file that cannot be read leaves About drawn and silent.
#[gpui::test]
fn a_bad_about_file_opens_silently(cx: &mut TestAppContext) {
    let _turn = lock();
    assert!(about_theme::decode(b"junk").is_err());
    cx.update(|cx| cx.set_global(about_theme::TestSamples(None)));
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    assert!(
        vcx.debug_bounds("settings-row-about-updates-text")
            .is_some(),
        "About is drawn"
    );
    stays_silent(vcx, "no samples", 300);
    show_about(&host, vcx, false);
}

// ---- review I1: the shipping half of the call rule (other instances' calls, the instance's own preferences) ----

/// Another running instance, as a running client's state (`about_theme::TestCalls`).
fn other_instance(
    cx: &mut TestAppContext,
    phase: CallPhase,
) -> tokio::sync::watch::Sender<Arc<AppState>> {
    let (tx, rx) = tokio::sync::watch::channel(state(phase, 100));
    cx.update(|cx| cx.set_global(about_theme::TestCalls(vec![rx])));
    tx
}

/// A call already on another running instance when About opens: it plays at the in-call gain.
#[gpui::test]
fn a_call_on_another_instance_at_open_plays_lowered(cx: &mut TestAppContext) {
    let _turn = lock();
    ready_samples(cx);
    let _other = other_instance(cx, CallPhase::In);
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    let seen = playing(vcx);
    assert!(
        (seen.gain - about_theme::GAIN * 0.4).abs() < 1e-6,
        "{seen:?}"
    );
    show_about(&host, vcx, false);
}

/// A call starting, then ending, on another running instance moves the gain of the one loop.
#[gpui::test]
fn a_call_on_another_instance_lowers_then_restores_the_gain(cx: &mut TestAppContext) {
    let _turn = lock();
    let other = other_instance(cx, CallPhase::Idle);
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    let first = playing(vcx);
    other.send_replace(state(CallPhase::Joining, 100));
    at_gain(vcx, first.id, about_theme::GAIN * 0.4);
    other.send_replace(state(CallPhase::Idle, 100));
    at_gain(vcx, first.id, about_theme::GAIN);
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// "Call sounds" off in the instance's own preferences (a client's prefs source): silence.
#[gpui::test]
fn call_sounds_off_in_the_instance_prefs_is_silent(cx: &mut TestAppContext) {
    let _turn = lock();
    let prefs = std::collections::HashMap::from([(
        dilla_client::features::notify::KEY_SOUND_VOICE.to_owned(),
        "off".to_owned(),
    )]);
    ready_samples(cx);
    cx.update(|cx| cx.set_global(about_theme::TestPrefs(prefs)));
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    stays_silent(vcx, "Call sounds off in the prefs", 300);
    show_about(&host, vcx, false);
}

// ---- review I2: the decode is off the UI thread ----

/// About draws while the theme is still decoding; it starts once the decode ends.
#[gpui::test]
fn about_draws_before_the_decode_is_done(cx: &mut TestAppContext) {
    let _turn = lock();
    cx.update(|cx| {
        cx.set_global(about_theme::TestDecodeDelay(Duration::from_secs(30)));
        cx.set_global(about_theme::TestSamples(Some(Arc::from(vec![
            1000i16;
            48_000
        ]))));
    });
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    assert!(
        vcx.debug_bounds("settings-row-about-updates-text")
            .is_some(),
        "About is drawn"
    );
    stays_silent(vcx, "still decoding", 200);
    vcx.executor().advance_clock(Duration::from_secs(31));
    playing(vcx);
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// About closed before the decode ends: the theme never starts.
#[gpui::test]
fn closing_before_the_decode_ends_never_starts_it(cx: &mut TestAppContext) {
    let _turn = lock();
    cx.update(|cx| {
        cx.set_global(about_theme::TestDecodeDelay(Duration::from_secs(30)));
        cx.set_global(about_theme::TestSamples(Some(Arc::from(vec![
            1000i16;
            48_000
        ]))));
    });
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    show_about(&host, vcx, false);
    vcx.cx.update(|_| {});
    vcx.executor().advance_clock(Duration::from_secs(31));
    stays_silent(vcx, "closed while decoding", 300);
}

/// A call starting and ending in the window while the theme decodes: it starts at full gain once the decode ends; a
/// call still on then starts it lowered.
#[gpui::test]
fn a_call_while_decoding_sets_the_gain_it_starts_at(cx: &mut TestAppContext) {
    let _turn = lock();
    cx.update(|cx| {
        cx.set_global(about_theme::TestDecodeDelay(Duration::from_secs(30)));
        cx.set_global(about_theme::TestSamples(Some(Arc::from(vec![
            1000i16;
            48_000
        ]))));
    });
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    set_state(&host, vcx, state(CallPhase::Joining, 100));
    vcx.executor().advance_clock(Duration::from_secs(31));
    let seen = playing(vcx);
    assert!(
        (seen.gain - about_theme::GAIN * 0.4).abs() < 1e-6,
        "{seen:?}"
    );
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// "Call sounds" turned off while the theme decodes: it never starts (may_play must still hold when the decode ends).
#[gpui::test]
fn call_sounds_off_while_decoding_never_starts_it(cx: &mut TestAppContext) {
    let _turn = lock();
    let key = dilla_client::features::notify::KEY_SOUND_VOICE.to_owned();
    cx.update(|cx| {
        cx.set_global(about_theme::TestDecodeDelay(Duration::from_secs(30)));
        cx.set_global(about_theme::TestSamples(Some(Arc::from(vec![
            1000i16;
            48_000
        ]))));
        cx.set_global(about_theme::TestPrefs(std::collections::HashMap::from([(
            key.clone(),
            "on".to_owned(),
        )])));
    });
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    vcx.update(|_, cx| {
        cx.set_global(about_theme::TestPrefs(std::collections::HashMap::from([(
            key,
            "off".to_owned(),
        )])))
    });
    vcx.executor().advance_clock(Duration::from_secs(31));
    stays_silent(vcx, "Call sounds went off while decoding", 300);
    show_about(&host, vcx, false);
}

// ---- A4 (2026-12-20): in a call the theme plays in the call's speaker mix, so the call's echo canceller hears it ----

/// A call's feeder (as the call's loop makes one) over a speaker mix of its own, offered the app's loop.
fn call_feeder() -> (SoundFeeder, PlayoutSink) {
    let sink = PlayoutSink::default();
    let mut feeder = SoundFeeder::new(sink.clone());
    feeder.offer_theme(sounds::current_loop().borrow().clone());
    (feeder, sink)
}

/// Feeds the call's mix for `ms` (in real time, as the call's loop does every 10 ms) and returns what its speaker
/// played meanwhile.
fn call_plays(feeder: &mut SoundFeeder, sink: &PlayoutSink, ms: u64) -> Vec<i16> {
    let mut out = Vec::new();
    for _ in 0..ms / 10 {
        feeder.feed(Instant::now());
        let mut frame = [0i16; 480];
        sink.mix(&mut frame);
        out.extend(frame);
        std::thread::sleep(Duration::from_millis(10));
    }
    out
}

/// Joining a call while About plays moves the same loop into the call's mix (the player stops playing it), lowered;
/// leaving gives it back to the player, still the same loop, further on.
#[gpui::test]
fn in_a_call_the_theme_moves_into_the_call_mix_and_back(cx: &mut TestAppContext) {
    let _turn = lock();
    ready_samples(cx);
    let (host, vcx) = open(cx, state(CallPhase::Idle, 100), true);
    let first = playing(vcx);
    assert!(!first.in_call);
    set_state(&host, vcx, state(CallPhase::In, 100));
    let tune = sounds::current_loop()
        .borrow()
        .clone()
        .expect("the app's loop");
    let sink = PlayoutSink::default();
    let mut feeder = SoundFeeder::new(sink.clone());
    feeder.offer_theme(Some(tune.clone()));
    assert!(feeder.plays_theme(), "the call's mix takes it");
    let joined = tune.seen();
    assert!(joined.in_call);
    assert_eq!(joined.id, first.id, "not restarted");
    let heard = call_plays(&mut feeder, &sink, 600);
    // The call's mix first waits out what the player's stream still had queued (the fake speaker plays nothing, so
    // its whole cap), then plays the theme throughout.
    let pad = heard.iter().take_while(|s| **s == 0).count();
    assert!(pad <= 9_600, "at most the player's queue cap: {pad}");
    let low = (1000.0 * about_theme::GAIN * about_theme::IN_CALL_GAIN_FACTOR).round() as i16;
    assert_eq!(*heard.last().expect("samples"), low, "at 0.4 of its level");
    assert!(heard[pad..].iter().all(|s| *s > 0), "it plays throughout");
    // The claim took what fitted of the lead after the wait; the player plays none of it from now on.
    let at_join = joined.played - SOUND_LEAD.saturating_sub(pad) as u64;
    assert!(at_join >= first.played);
    feeder.release_theme();
    let back = tune.seen();
    drop(feeder);
    assert!(!back.in_call);
    assert_eq!(back.id, first.id, "not restarted");
    // Back on the player at the sample the call's speaker reached: the join's position plus the theme samples the
    // call's mix played (the player may have taken one frame since the release).
    let want = at_join + (heard.len() - pad) as u64;
    assert!(
        (want..=want + 480).contains(&back.played),
        "{back:?}: want {want} (+1 frame)"
    );
    set_state(&host, vcx, state(CallPhase::Idle, 100));
    assert_eq!(sink.sources(), 0, "the call's mix let it go");
    at_gain(vcx, first.id, about_theme::GAIN);
    show_about(&host, vcx, false);
    silent(vcx, "closed");
}

/// About opened during a call plays in the call's mix from its start; closing it fades it out there.
#[gpui::test]
fn about_opened_in_a_call_plays_in_the_call_mix(cx: &mut TestAppContext) {
    let _turn = lock();
    ready_samples(cx);
    let (host, vcx) = open(cx, state(CallPhase::In, 100), false);
    let sink = PlayoutSink::default();
    let mut feeder = SoundFeeder::new(sink.clone());
    let mut current = sounds::current_loop();
    feeder.offer_theme(current.borrow_and_update().clone());
    assert!(!feeder.plays_theme(), "nothing to play yet");
    show_about(&host, vcx, true);
    assert!(
        current.has_changed().unwrap_or(false),
        "About told the call"
    );
    feeder.offer_theme(current.borrow_and_update().clone());
    assert!(feeder.plays_theme());
    let seen =
        wait_for(vcx, "in the call's mix", |s| s.is_some_and(|s| s.in_call)).expect("a loop");
    assert!(seen.played < 48_000, "from the start: {seen:?}");
    assert!(call_plays(&mut feeder, &sink, 100).iter().any(|s| *s != 0));
    show_about(&host, vcx, false);
    // The fade plays out in the call's mix, and the source goes.
    let end = Instant::now() + Duration::from_secs(5);
    while feeder.plays_theme() {
        assert!(Instant::now() < end, "the fade ends");
        // An update releases the About state the last frame let go of (its drop stops the loop).
        vcx.cx.update(|_| {});
        vcx.run_until_parked();
        call_plays(&mut feeder, &sink, 10);
    }
    assert_eq!(sink.sources(), 0);
    silent(vcx, "closed");
}

/// "Call sounds" off: nothing reaches the call's mix either.
#[gpui::test]
fn call_sounds_off_reaches_no_call_mix(cx: &mut TestAppContext) {
    let _turn = lock();
    ready_samples(cx);
    cx.update(|cx| cx.set_global(about_theme::LocalCallSounds(false)));
    let (host, vcx) = open(cx, state(CallPhase::In, 100), true);
    let (mut feeder, sink) = call_feeder();
    assert!(call_plays(&mut feeder, &sink, 200).iter().all(|s| *s == 0));
    assert!(!feeder.plays_theme());
    assert_eq!(sink.sources(), 0);
    stays_silent(vcx, "Call sounds off, in a call", 100);
    show_about(&host, vcx, false);
}
