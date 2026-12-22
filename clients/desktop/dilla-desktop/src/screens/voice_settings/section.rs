//! Settings -> Voice (packages/web/src/screens/settings/Voice.tsx, packages/ui VoiceSettings; flow 06, README §5.9):
//! devices and their volumes, the Mic test (Let's check, the sensitivity meter and automatic sensitivity), the input mode
//! with push to talk's key and release delay, and processing (noise suppression, echo cancellation, automatic gain), each
//! written to the device's preferences ([`dilla_client::features::voice_prefs`]).
//!
//! The view keeps the section's state itself (`local`): it starts from what the app state holds (a fixture's world, or
//! the stored preferences of a running client), applies every change at once and mirrors it to the client, so a slider
//! never waits for the state to come back. Push to talk's key is captured by the set-key button: the next accepted key
//! is saved without typing anything, a key that types text or operates the window is refused with a reason, and Escape,
//! Enter, Space, Tab or leaving cancels.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dilla_client::features::voice_prefs::ptt::{self, Capture, HeldModifiers};
use dilla_client::features::voice_prefs::values::NoisePreference as Noise;
use dilla_client::features::voice_prefs::{InputMode, Setting, VoiceError, VoiceValues};
use dilla_client::prefs::{OverlayCorner, OverlayPrefs};
use dilla_client::state::AppState;
use dilla_client::state::voice_prefs::{
    AudioDevices, AudioNotice, MicTestState, Processor, ProcessorNote, VoicePrefsState,
};
use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{RowStatus, SettingsRow};
use dilla_desktop_ui::components::toggle::{Fit, Toggle};
use dilla_desktop_ui::components::voice_settings::layout::{self, Heard, StatusPill};
use dilla_desktop_ui::components::voice_settings::sensitivity_meter::format_db;
use dilla_desktop_ui::components::voice_settings::{
    CheckButton, KeyCapture, SensitivityMeter, Slider,
};
use dilla_desktop_ui::tokens::settings;
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, IntoElement, ParentElement, Render,
    SharedString, Styled, Window, div, px,
};

use super::devices::{DeviceMonitor, POLL};
use super::mic_test::{MicTest, OnEvent, TestEvent, TestSettings};
use super::{
    INPUT_RESET, MIC_SWITCHED, OUTPUT_RESET, SPEAKER_LOST, SPEAKER_SWITCHED, audio_host,
    audio_host_is_set, sounds,
};
use crate::router::UserSection;
use crate::screens::notify::{self, Change};
use crate::screens::overlay::OverlaySupport;
use crate::screens::settings_reveal::RevealTarget;
use crate::screens::settings_status::{self, Retry};
use crate::screens::user_settings::keyboard;
use crate::screens::voice::keys::{self as voice_keys, Refusal, VoiceAction, VoiceKeys};
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};
use crate::tracked_box;

/// How often the section drains what the device threads reported.
const PUMP: Duration = Duration::from_millis(40);

type OnPick = Box<dyn Fn(Option<String>, &mut Window, &mut App)>;

/// The section's id in `settings_status`'s keys.
const SECTION: SectionId = SectionId::User(UserSection::Voice);

/// The device selects' width and the corner select's (METRICS.md: 150 / 160 / 170 / 220).
const DEVICE_SELECT_W: f32 = 220.0;
const CORNER_SELECT_W: f32 = 160.0;

/// The "Push to talk key" row's reveal anchor: Keyboard's "Voice & audio" button opens this section at it (Task 11).
pub const PTT_ANCHOR: &str = "voice-ptt-key";

/// The rows that keep a status, by id (the id of the row, and the key of its status).
const ROWS: [&str; 19] = [
    "voice-input",
    "voice-input-volume",
    "voice-output",
    "voice-output-volume",
    "voice-app-sounds-volume",
    "voice-test",
    "voice-auto",
    "voice-mode",
    "voice-ptt-key",
    "voice-release",
    "voice-noise",
    "voice-echo",
    "voice-agc",
    "voice-call-sounds",
    "voice-ring-sound",
    "voice-seasonal-sounds",
    "voice-seasonal-effects",
    "voice-overlay",
    "voice-corner",
];

/// What a row's control changes: one of the stored voice settings, the overlay's two device prefs, one of the two sounds
/// Notifications used to hold, or the seasonal sounds or effects switch (on or off).
#[derive(Clone)]
pub enum RowChange {
    Voice(Setting),
    OverlayOn(bool),
    Corner(OverlayCorner),
    Sound(Change),
    Seasonal(bool),
    Effects(bool),
}

/// What the device threads report to the view.
enum Inbound {
    Devices(AudioDevices),
    /// An event of the test started under this generation.
    Test(u64, TestEvent),
}

/// The focus handles of the controls that own one, so a test (and the automation `focused` query) can tell where the focus
/// is.
#[derive(Clone)]
pub struct Handles {
    pub input_volume: FocusHandle,
    pub output_volume: FocusHandle,
    pub app_sounds_volume: FocusHandle,
    pub check: FocusHandle,
    pub threshold: FocusHandle,
    pub release: FocusHandle,
    pub capture: FocusHandle,
}

/// The Voice section.
pub struct VoiceSection {
    pub ctx: SlotCx,
    /// What the section shows (see the module docs).
    pub local: VoicePrefsState,
    /// The set-key button listens for the next key.
    pub capturing: bool,
    /// The last captured key was refused (the prompt says why).
    refused: Option<Refusal>,
    /// The listening capture's token (`voice::keys::stop_listening`).
    capture_token: Option<u64>,
    /// A write was refused or failed: its E_ code.
    pub error: Option<&'static str>,
    test: Option<MicTest>,
    /// Which test is current: what a test that was stopped reports afterwards (its `Ended`) is not this one's.
    generation: u64,
    inbox: Arc<Mutex<Vec<Inbound>>>,
    _monitor: Option<DeviceMonitor>,
    pub handles: Handles,
    /// Whether a call holds the microphone ([`dilla_client::features::voice_prefs::in_call`]; a test injects its own).
    pub in_call: fn(&AppState) -> bool,
    /// The overlay switch and corner (the device's prefs, [`OverlayPrefs`]; a window without them keeps them here).
    overlay_on: bool,
    overlay_corner: OverlayCorner,
    /// The sounds' preferences while there is no client (a fixture's window), written as the client's would be.
    pub local_prefs: HashMap<String, String>,
    /// Tests (feature `test-hooks`): every write fails, as a device's prefs that cannot be written do.
    #[cfg(feature = "test-hooks")]
    pub refuse_writes: bool,
}

fn code_of(e: &VoiceError) -> &'static str {
    match e {
        VoiceError::Invalid => "E_INVALID",
        VoiceError::Prefs(_) => "E_UNAVAILABLE",
    }
}

fn mode_str(m: InputMode) -> &'static str {
    m.as_str()
}

/// Tests and fixtures (feature `test-hooks`): the Voice sections of a window refuse every write from the start.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
struct RefuseWrites(bool);

/// Tests and fixtures (feature `test-hooks`): window `window`'s Voice sections, made from now on, refuse every write
/// ([`VoiceSection::refuse_writes`]; a fixture's `settings.refuseVoiceWrites`).
#[cfg(feature = "test-hooks")]
pub fn refuse_writes_in(window: gpui::WindowId, cx: &mut App) {
    crate::per_window::get_mut::<RefuseWrites>(window, cx).0 = true;
}

impl VoiceSection {
    pub fn new(ctx: SlotCx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        #[cfg(feature = "test-hooks")]
        let refuse_writes =
            crate::per_window::get::<RefuseWrites>(window.window_handle().window_id(), cx)
                .is_some_and(|r| r.0);
        #[cfg(not(feature = "test-hooks"))]
        let _ = window;
        let mut local = ctx.state.voice_prefs.clone();
        let mut monitor = None;
        let inbox: Arc<Mutex<Vec<Inbound>>> = Arc::default();
        if let Some(client) = &ctx.client {
            // A running client: the stored preferences are the truth, and the device list is watched.
            local.values = client.voice_prefs().load();
        }
        if ctx.client.is_some() || audio_host_is_set() {
            let sink = inbox.clone();
            monitor = Some(DeviceMonitor::start(audio_host(), POLL, move |list| {
                sink.lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(Inbound::Devices(list));
            }));
        }
        sounds::set_output_device(local.values.output.clone());
        sounds::set_app_volume(local.values.app_sounds_volume as u8);
        // The device threads cannot wake the window: this task drains their reports on the foreground.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PUMP).await;
                if this.update(cx, |view, cx| view.pump(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let handles = Handles {
            input_volume: cx.focus_handle().tab_stop(true),
            output_volume: cx.focus_handle().tab_stop(true),
            app_sounds_volume: cx.focus_handle().tab_stop(true),
            check: cx.focus_handle().tab_stop(true),
            threshold: cx.focus_handle().tab_stop(true),
            release: cx.focus_handle().tab_stop(true),
            capture: cx.focus_handle().tab_stop(true),
        };
        let device = voice_keys::device(cx);
        let overlay_on = device.as_ref().is_some_and(OverlayPrefs::on);
        let overlay_corner = device
            .as_ref()
            .map(OverlayPrefs::corner)
            .unwrap_or_default();
        Self {
            ctx,
            local,
            overlay_on,
            overlay_corner,
            local_prefs: HashMap::new(),
            #[cfg(feature = "test-hooks")]
            refuse_writes,
            capturing: false,
            refused: None,
            capture_token: None,
            error: None,
            test: None,
            generation: 0,
            inbox,
            _monitor: monitor,
            handles,
            in_call: dilla_client::features::voice_prefs::in_call,
        }
    }

    /// The overlay switch: kept in the device's prefs, then drawn again. A write that fails leaves the switch where it
    /// was and returns false (the row says so, [`Self::change_row`]).
    pub fn set_overlay_on(&mut self, on: bool, cx: &mut Context<Self>) -> bool {
        let ok = match voice_keys::device(cx).map(|device| OverlayPrefs::set_on(&device, on)) {
            Some(Err(_)) => false,
            _ => {
                self.overlay_on = on;
                self.error = None;
                crate::screens::overlay::controller::OverlayController::sync(cx);
                true
            }
        };
        cx.notify();
        ok
    }

    /// The overlay's corner: kept in the device's prefs, then drawn again (a failed write: as [`Self::set_overlay_on`]).
    pub fn set_overlay_corner(&mut self, corner: OverlayCorner, cx: &mut Context<Self>) -> bool {
        let ok =
            match voice_keys::device(cx).map(|device| OverlayPrefs::set_corner(&device, corner)) {
                Some(Err(_)) => false,
                _ => {
                    self.overlay_corner = corner;
                    self.error = None;
                    crate::screens::overlay::controller::OverlayController::sync(cx);
                    true
                }
            };
        cx.notify();
        ok
    }

    /// The seasonal sounds switch (the device's, [`super::seasonal`]): false when the write was refused, the switch left
    /// as it was. The row's refusal seam is the section's `refuse_writes`; the switch's own writes read
    /// `seasonal::RefuseWrites`, so the two stay apart.
    fn set_seasonal(&mut self, on: bool, cx: &mut Context<Self>) -> bool {
        #[cfg(feature = "test-hooks")]
        if self.refuse_writes {
            return false;
        }
        let ok = if on {
            super::seasonal::turn_on(cx).is_ok()
        } else {
            super::seasonal::turn_off(cx).is_ok()
        };
        cx.notify();
        ok
    }

    /// The seasonal effects switch (the device's, `crate::screens::effects::prefs`): false when the write was refused, the
    /// switch left as it was. The row's refusal seam is the section's `refuse_writes`, as the sounds row's.
    fn set_effects(&mut self, on: bool, cx: &mut Context<Self>) -> bool {
        #[cfg(feature = "test-hooks")]
        if self.refuse_writes {
            return false;
        }
        let ok = if on {
            crate::screens::effects::prefs::turn_on(cx).is_ok()
        } else {
            crate::screens::effects::prefs::turn_off(cx).is_ok()
        };
        cx.notify();
        ok
    }

    /// A sound switch's write: the client's preferences, else this view's own (a window without a client).
    fn write_sound(&mut self, change: Change) -> bool {
        match &self.ctx.client {
            Some(client) => notify::apply(client, change).is_ok(),
            None => {
                notify::apply_local(&mut self.local_prefs, change);
                true
            }
        }
    }

    /// One change of a row's control, then what the row says about it ("Saved", or that the control is back to `previous`
    /// with "Try again", which sends the same change again).
    pub fn change_row(
        &mut self,
        row: &'static str,
        change: RowChange,
        previous: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ok = match change.clone() {
            RowChange::Voice(setting) => self.try_set(setting, cx).is_ok(),
            RowChange::OverlayOn(on) => self.set_overlay_on(on, cx),
            RowChange::Corner(corner) => self.set_overlay_corner(corner, cx),
            RowChange::Sound(change) => self.write_sound(change),
            RowChange::Seasonal(on) => self.set_seasonal(on, cx),
            RowChange::Effects(on) => self.set_effects(on, cx),
        };
        // The retry lives in the status store, which outlives this view: it holds the view weakly.
        let me = cx.weak_entity();
        let retry: Retry = {
            let previous = previous.clone();
            Rc::new(move |window, cx| {
                let (change, previous) = (change.clone(), previous.clone());
                me.update(cx, |this, cx| {
                    this.change_row(row, change, previous, window, cx);
                })
                .ok();
            })
        };
        let reply = if ok { Ok(()) } else { Err(()) };
        notify::follow(reply, (SECTION, row), previous, retry, window, cx);
    }

    fn in_call(&self) -> bool {
        (self.in_call)(&self.ctx.state)
    }

    /// Drains what the device threads reported.
    fn pump(&mut self, cx: &mut Context<Self>) {
        let drained = std::mem::take(
            &mut *self
                .inbox
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
        if drained.is_empty() {
            return;
        }
        for event in drained {
            match event {
                Inbound::Devices(list) => {
                    self.local.devices = list.clone();
                    if let Some(c) = &self.ctx.client {
                        let voice = c.voice_prefs();
                        let raised = voice.set_devices(list);
                        if !raised.is_empty() {
                            self.on_reset(voice.values(), raised);
                        }
                    }
                }
                Inbound::Test(generation, event) => {
                    if generation == self.generation {
                        self.on_test_event(event);
                    }
                }
            }
        }
        cx.notify();
    }

    /// A saved device of the old sound host was reset to System default: show what the client now holds and say so.
    pub fn on_reset(&mut self, values: VoiceValues, raised: Vec<AudioNotice>) {
        let before = TestSettings::of(&self.local.values);
        self.local.values = values;
        sounds::set_output_device(self.local.values.output.clone());
        for notice in raised {
            if !self.local.notices.contains(&notice) {
                self.local.notices.push(notice);
            }
        }
        if self.test.is_some() && !before.same_chain(&TestSettings::of(&self.local.values)) {
            self.stop_test();
        }
    }

    fn mirror_test(&self) {
        if let Some(c) = &self.ctx.client {
            c.voice_prefs().set_test(self.local.test.clone());
        }
    }

    fn note(&mut self, notice: AudioNotice) {
        if !self.local.notices.contains(&notice) {
            self.local.notices.push(notice);
        }
        if let Some(c) = &self.ctx.client {
            c.voice_prefs().note(notice);
        }
    }

    fn on_test_event(&mut self, event: TestEvent) {
        let test = &mut self.local.test;
        match event {
            TestEvent::Started(status) | TestEvent::Processor(status) => {
                test.testing = true;
                test.failed = false;
                test.processor = Some(status);
            }
            TestEvent::Level {
                db,
                threshold_db,
                open,
            } => {
                test.level_db = db;
                test.open = open;
                if self.local.values.sensitivity_auto {
                    test.auto_db = threshold_db;
                }
            }
            TestEvent::Failed => {
                *test = MicTestState {
                    failed: true,
                    ..MicTestState::default()
                };
                self.test = None;
            }
            TestEvent::Notice(notice) => {
                self.note(notice);
                return;
            }
            TestEvent::Ended => {
                *test = MicTestState {
                    failed: test.failed,
                    auto_db: test.auto_db,
                    ..MicTestState::default()
                };
                self.test = None;
            }
        }
        self.mirror_test();
    }

    /// Let's check / Stop testing.
    pub fn toggle_test(&mut self, cx: &mut Context<Self>) {
        if self.local.test.testing {
            self.stop_test();
            cx.notify();
            return;
        }
        if self.in_call() {
            return;
        }
        self.local.notices.retain(|n| {
            matches!(
                n,
                AudioNotice::SpeakerLost | AudioNotice::InputReset | AudioNotice::OutputReset
            )
        });
        self.local.test = MicTestState {
            testing: true,
            auto_db: self.local.test.auto_db,
            ..MicTestState::default()
        };
        self.mirror_test();
        self.generation += 1;
        let (inbox, generation) = (self.inbox.clone(), self.generation);
        let on_event: OnEvent = Arc::new(move |event| {
            inbox
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push(Inbound::Test(generation, event));
        });
        self.test = Some(MicTest::start(
            audio_host(),
            Arc::new(dilla_media::noise::embedded_model),
            TestSettings::of(&self.local.values),
            on_event,
        ));
        cx.notify();
    }

    /// Ends the test at once and releases the devices.
    pub fn stop_test(&mut self) {
        self.generation += 1;
        // Dropping the test joins its threads: the microphone and the speaker are closed before this returns.
        self.test = None;
        let auto_db = self.local.test.auto_db;
        self.local.test = MicTestState {
            auto_db,
            ..MicTestState::default()
        };
        self.mirror_test();
    }

    /// Writes one setting; a refused or failed one shows its code in the section's banner.
    pub fn set(&mut self, setting: Setting, cx: &mut Context<Self>) {
        if let Err(code) = self.try_set(setting, cx) {
            self.error = Some(code);
            cx.notify();
        }
    }

    /// [`Self::set`] without the banner: a row that reports its own write says how it went (`Err` is the E_ code).
    pub fn try_set(
        &mut self,
        setting: Setting,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let outcome = self.try_set_inner(setting.clone(), cx);
        if outcome.is_err() && matches!(setting, Setting::AppSoundsVolume(_)) {
            // The drag already moved the live gain: a value that did not save goes back to the saved one.
            sounds::set_app_volume(self.local.values.app_sounds_volume as u8);
        }
        outcome
    }

    fn try_set_inner(
        &mut self,
        setting: Setting,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        #[cfg(feature = "test-hooks")]
        if self.refuse_writes {
            return Err("E_UNAVAILABLE");
        }
        let result = match &self.ctx.client {
            Some(client) => client.voice_prefs().set(setting.clone()),
            None => self.local.values.with(&setting),
        };
        let outcome = match &result {
            Ok(_) => Ok(()),
            Err(e) => Err(code_of(e)),
        };
        if let Ok(values) = result {
            {
                self.error = None;
                let before = TestSettings::of(&self.local.values);
                self.local.values = values;
                let after = TestSettings::of(&self.local.values);
                if matches!(setting, Setting::AppSoundsVolume(_)) {
                    sounds::set_app_volume(self.local.values.app_sounds_volume as u8);
                }
                if matches!(setting, Setting::Output(_)) {
                    sounds::set_output_device(self.local.values.output.clone());
                    self.local.notices.retain(|n| {
                        !matches!(
                            n,
                            AudioNotice::SpeakerLost
                                | AudioNotice::OutputReset
                                | AudioNotice::SpeakerSwitched
                        )
                    });
                }
                if matches!(setting, Setting::Input(_)) {
                    self.local.notices.retain(|n| {
                        !matches!(n, AudioNotice::InputReset | AudioNotice::MicSwitched)
                    });
                }
                // A change of device or processing ends the test (the web closes it); volume, threshold and mode apply at
                // once.
                if self.test.is_some() {
                    if before.same_chain(&after) {
                        if let Some(test) = &self.test {
                            test.update(after);
                        }
                    } else {
                        self.stop_test();
                    }
                }
            }
        }
        cx.notify();
        outcome
    }

    /// The set-key button: start the capture (Settings -> Keyboard's: every key goes to it, bound chords included), or
    /// cancel it.
    pub fn toggle_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.capturing {
            self.cancel_capture(cx);
            return;
        }
        self.capturing = true;
        self.refused = None;
        let focus = self.handles.capture.clone();
        focus.focus(window, cx);
        let (me, me_cancel) = (cx.weak_entity(), cx.weak_entity());
        self.capture_token = Some(voice_keys::listen(
            window,
            &focus,
            std::rc::Rc::new(move |key, modifiers, window, cx| {
                me.update(cx, |this, cx| this.capture_key(key, modifiers, window, cx))
                    .is_ok()
            }),
            std::rc::Rc::new(move |cx| {
                // Another capture took over: this one shows it no longer listens.
                me_cancel
                    .update(cx, |this, cx| {
                        this.capture_token = None;
                        this.cancel_capture(cx);
                    })
                    .ok();
            }),
            cx,
        ));
        cx.notify();
    }

    /// The voice keys the push-to-talk key must not take: the device's mute and deafen keys, as bound.
    fn voice_keys(&self, cx: &App) -> VoiceKeys {
        voice_keys::bound(cx)
    }

    /// The next key of a capture: it binds, is refused (the capture goes on), or cancels.
    pub fn capture_key(
        &mut self,
        key: &str,
        modifiers: HeldModifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.capturing {
            return;
        }
        match ptt::capture(key, modifiers) {
            Capture::Cancel => self.cancel_capture(cx),
            Capture::Wait => {}
            Capture::Refused => self.refused = Some(Refusal::TypesText),
            Capture::Accepted(chord) => {
                let keys = self.voice_keys(cx);
                match voice_keys::check_chord(&chord, &keys, VoiceAction::PushToTalk, cx) {
                    Ok(()) => {
                        self.cancel_capture(cx);
                        let previous = self.ptt_label();
                        self.change_row(
                            PTT_ANCHOR,
                            RowChange::Voice(Setting::PttChord(Some(chord))),
                            previous,
                            window,
                            cx,
                        );
                    }
                    Err(refusal) => self.refused = Some(refusal),
                }
            }
        }
        cx.notify();
    }

    /// The push-to-talk key as the row prints it: the chord as Settings -> Keyboard prints it, or "No key set".
    fn ptt_label(&self) -> SharedString {
        ptt::stored_chord(self.local.values.ptt_chord.as_deref())
            .map(|c| keyboard::chord_keys(&c, keyboard::is_apple()).join("+"))
            .unwrap_or_else(|| t("settings.voice.pttNone").to_owned())
            .into()
    }

    /// The capture ends without a key (Escape, Tab left the button, another capture took over, or the section is let go).
    pub fn cancel_capture(&mut self, cx: &mut Context<Self>) {
        if let Some(token) = self.capture_token.take() {
            voice_keys::stop_listening(token, cx);
        }
        if self.capturing {
            self.capturing = false;
            self.refused = None;
            cx.notify();
        }
    }
}

/// `processorText` of Voice.tsx: what runs and why it fell back.
fn processor_line(test: &MicTestState) -> Option<String> {
    let status = test.processor?;
    let name = match status.effective {
        Processor::Off => t("settings.voice.processor.off").to_owned(),
        Processor::Standard => dilla_media::noise::NoiseMode::Standard
            .processor()
            .to_owned(),
        Processor::Enhanced => dilla_media::noise::NoiseMode::Enhanced
            .processor()
            .to_owned(),
    };
    let mut line = tf("settings.voice.processor", &[("processor", &name)]);
    if let Some(ProcessorNote::EnhancedUnavailable) = status.note {
        line.push(' ');
        line.push_str(t("settings.voice.fallback.enhanced-failed"));
    }
    Some(line)
}

/// What a notice says. The web's `fallback-failed` and `processor-error` copy says it for a microphone and a processor;
/// a lost speaker has native-only copy.
fn notice_text(notice: AudioNotice) -> &'static str {
    match notice {
        AudioNotice::MicLost => t("settings.voice.fallback.fallback-failed"),
        AudioNotice::EnhancedFailed => t("settings.voice.fallback.processor-error"),
        AudioNotice::SpeakerLost => SPEAKER_LOST,
        AudioNotice::InputReset => INPUT_RESET,
        AudioNotice::OutputReset => OUTPUT_RESET,
        AudioNotice::MicSwitched => MIC_SWITCHED,
        AudioNotice::SpeakerSwitched => SPEAKER_SWITCHED,
    }
}

impl Render for VoiceSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let me: Entity<Self> = cx.entity();
        let v = self.local.values.clone();
        let devices = self.local.devices.clone();
        let in_call = self.in_call();
        // A call that starts mid-test takes the microphone: the test stops and releases the devices.
        if in_call && self.local.test.testing {
            self.stop_test();
        }
        let test = self.local.test.clone();
        let handles = self.handles.clone();
        let wid = window.window_handle().window_id();
        let statuses: HashMap<&'static str, RowStatus> = ROWS
            .iter()
            .map(|row| {
                (
                    *row,
                    settings_status::status(wid, (SECTION, (*row).into()), cx),
                )
            })
            .collect();
        let status = |row: &str| statuses.get(row).cloned().unwrap_or(RowStatus::Idle);
        let on_off = |on: bool| -> SharedString {
            t(if on {
                "settingsRedesign.row.on"
            } else {
                "settingsRedesign.row.off"
            })
            .into()
        };

        // What a control reports: the change goes through `change_row`, which says in the row how it went.
        let owner = me.clone();
        let report = move |row: &'static str, change: RowChange, previous: SharedString| {
            let me = owner.clone();
            move |window: &mut Window, cx: &mut App| {
                let (change, previous) = (change.clone(), previous.clone());
                me.update(cx, |this, cx| {
                    this.change_row(row, change, previous, window, cx);
                });
            }
        };

        // ---- the head and what went wrong
        let head = section_head(
            t("settingsRedesign.nav.group.app"),
            t("settingsRedesign.nav.voiceAudio"),
            t("settingsRedesign.voice.intro"),
        );
        let mut section = Section::new(head);
        if let Some(code) = self.error {
            section = section.block(Banner::new(
                "voice-error",
                BannerTone::Danger,
                tf("settings.error.other", &[("code", code)]),
            ));
        }

        // ---- Devices
        let device_options = |list: &[dilla_client::state::voice_prefs::AudioDevice]| {
            let mut options = vec![("".to_owned(), t("settings.voice.systemDefault").to_owned())];
            options.extend(list.iter().map(|d| (d.id.clone(), d.name.clone())));
            options
        };
        let name_of = |options: &[(String, String)], value: &str| -> SharedString {
            options
                .iter()
                .find(|(v, _)| v == value)
                .map(|(_, l)| l.clone())
                .unwrap_or_default()
                .into()
        };
        let select = |id: &'static str,
                      label: &str,
                      options: &[(String, String)],
                      value: &str,
                      on_pick: OnPick| {
            let pairs: Vec<(&str, &str)> = options
                .iter()
                .map(|(v, l)| (v.as_str(), l.as_str()))
                .collect();
            Select::new(id, label.to_owned(), &pairs, value.to_owned())
                .settings(px(DEVICE_SELECT_W))
                .on_change(move |picked, window, cx| {
                    on_pick((!picked.is_empty()).then(|| picked.to_owned()), window, cx);
                })
        };
        let input_options = device_options(&devices.inputs);
        let output_options = device_options(&devices.outputs);
        let input_select = {
            let before = name_of(&input_options, v.input.as_deref().unwrap_or(""));
            let report = report.clone();
            select(
                "voice-input-select",
                t("settings.voice.input"),
                &input_options,
                v.input.as_deref().unwrap_or(""),
                Box::new(move |id, window, cx| {
                    report(
                        "voice-input",
                        RowChange::Voice(Setting::Input(id)),
                        before.clone(),
                    )(window, cx);
                }),
            )
        };
        let output_select = {
            let before = name_of(&output_options, v.output.as_deref().unwrap_or(""));
            let report = report.clone();
            select(
                "voice-output-select",
                t("settings.voice.output"),
                &output_options,
                v.output.as_deref().unwrap_or(""),
                Box::new(move |id, window, cx| {
                    report(
                        "voice-output",
                        RowChange::Voice(Setting::Output(id)),
                        before.clone(),
                    )(window, cx);
                }),
            )
        };
        let volume_slider = |id: &'static str, value: u32, handle: &FocusHandle, input: bool| {
            let report = report.clone();
            let before: SharedString = format!("{value}%").into();
            Slider::new(id, value as i32, 0, 200)
                .reverts_on_commit(true)
                .label(t(if input {
                    "settingsRedesign.voice.inputVolume"
                } else {
                    "settingsRedesign.voice.outputVolume"
                }))
                .focus_handle(handle)
                .on_change(move |value, commit, window, cx| {
                    // A volume saves on release (and on a key step), never while the pointer drags.
                    if commit {
                        let (row, setting) = if input {
                            ("voice-input-volume", Setting::InputVolume(value as u32))
                        } else {
                            ("voice-output-volume", Setting::OutputVolume(value as u32))
                        };
                        report(row, RowChange::Voice(setting), before.clone())(window, cx);
                    }
                })
        };
        let app_sounds_slider = {
            let report = report.clone();
            let value = v.app_sounds_volume;
            let before: SharedString = format!("{value}%").into();
            Slider::new("voice-app-sounds-volume-range", value as i32, 0, 100)
                .reverts_on_commit(true)
                .label(t("settingsRedesign.voice.appSoundsVolume"))
                .focus_handle(&handles.app_sounds_volume)
                .on_change(move |value, commit, window, cx| {
                    // The sounds follow the pointer while it drags; the value saves on release (and on a key step).
                    sounds::set_app_volume(value.clamp(0, 100) as u8);
                    if commit {
                        report(
                            "voice-app-sounds-volume",
                            RowChange::Voice(Setting::AppSoundsVolume(value as u32)),
                            before.clone(),
                        )(window, cx);
                    }
                })
        };
        let devices_rows = vec![
            crate::screens::settings_reveal::anchored(
                "voice-input",
                SettingsRow::new("voice-input", t("settings.voice.input"))
                    .hint(t("settingsRedesign.voice.inputHint"))
                    .status(status("voice-input"))
                    .child(tracked_box("voice-input-select", input_select)),
            ),
            crate::screens::settings_reveal::anchored(
                "voice-input-volume",
                SettingsRow::new(
                    "voice-input-volume",
                    t("settingsRedesign.voice.inputVolume"),
                )
                .status(status("voice-input-volume"))
                .child(tracked_box(
                    "voice-input-volume-box",
                    layout::slider_control(
                        volume_slider(
                            "voice-input-volume-range",
                            v.input_volume,
                            &handles.input_volume,
                            true,
                        ),
                        format!("{}%", v.input_volume),
                    ),
                )),
            ),
            crate::screens::settings_reveal::anchored(
                "voice-output",
                SettingsRow::new("voice-output", t("settings.voice.output"))
                    .hint(t("settingsRedesign.voice.outputHint"))
                    .status(status("voice-output"))
                    .child(tracked_box("voice-output-select", output_select)),
            ),
            crate::screens::settings_reveal::anchored(
                "voice-output-volume",
                SettingsRow::new(
                    "voice-output-volume",
                    t("settingsRedesign.voice.outputVolume"),
                )
                .status(status("voice-output-volume"))
                .child(tracked_box(
                    "voice-output-volume-box",
                    layout::slider_control(
                        volume_slider(
                            "voice-output-volume-range",
                            v.output_volume,
                            &handles.output_volume,
                            false,
                        ),
                        format!("{}%", v.output_volume),
                    ),
                )),
            ),
            crate::screens::settings_reveal::anchored(
                "voice-app-sounds-volume",
                SettingsRow::new(
                    "voice-app-sounds-volume",
                    t("settingsRedesign.voice.appSoundsVolume"),
                )
                .hint(t("settingsRedesign.voice.appSoundsVolumeHint"))
                .status(status("voice-app-sounds-volume"))
                .child(tracked_box(
                    "voice-app-sounds-volume-box",
                    layout::slider_control(app_sounds_slider, format!("{}%", v.app_sounds_volume)),
                )),
            ),
        ];

        // ---- Microphone: the test row, automatic sensitivity, the input mode, push to talk
        let heard = if test.testing {
            if test.open {
                Heard::Heard
            } else {
                Heard::Quiet
            }
        } else {
            Heard::Idle
        };
        let pill_text = match heard {
            Heard::Heard => t("signalSettings.voice.heard"),
            Heard::Quiet => t("signalSettings.voice.tooQuiet"),
            Heard::Idle => t("signalSettings.voice.notTesting"),
        };
        let threshold_db = if v.sensitivity_auto {
            test.auto_db
        } else {
            v.sensitivity_db as f32
        };
        let level_text = tf(
            "signalSettings.voice.levelValue",
            &[(
                "value",
                &if test.testing {
                    format_db(test.level_db)
                } else {
                    t("signalSettings.voice.noLevel").to_owned()
                },
            )],
        );
        let threshold_text = tf(
            "signalSettings.voice.thresholdValue",
            &[("value", &format_db(threshold_db))],
        );
        let mut hint = if test.failed {
            t("settings.voice.testFailed").to_owned()
        } else if in_call && !test.testing {
            t("settingsRedesign.voice.micTestInCall").to_owned()
        } else {
            t("settingsRedesign.voice.micTestHint").to_owned()
        };
        if !v.echo {
            hint.push(' ');
            hint.push_str(t("signalSettings.voice.testEchoOff"));
        }
        let check = {
            let me = me.clone();
            CheckButton::new(
                "voice-check-button",
                if test.testing {
                    t("signalSettings.voice.testStop")
                } else {
                    t("signalSettings.voice.testStart")
                },
                test.testing,
            )
            .focus_handle(&handles.check)
            .disabled(in_call && !test.testing)
            .on_click(move |_, _, cx| {
                me.update(cx, |this, cx| this.toggle_test(cx));
            })
        };
        let meter = {
            let report = report.clone();
            let before: SharedString = format_db(threshold_db).into();
            SensitivityMeter::new(
                "voice-threshold-meter",
                test.level_db,
                threshold_db,
                v.sensitivity_auto,
                test.testing,
            )
            .label(t("signalSettings.voice.threshold"))
            .focus_handle(&handles.threshold)
            .on_threshold(move |db, commit, window, cx| {
                if commit {
                    report(
                        "voice-test",
                        RowChange::Voice(Setting::Sensitivity(db)),
                        before.clone(),
                    )(window, cx);
                }
            })
        };
        let mic_test = layout::mic_test_row(
            t("settingsRedesign.voice.micTest"),
            StatusPill::new("voice-pill", heard, pill_text),
            hint,
            tracked_box("voice-check", check),
            tracked_box("voice-threshold", meter),
            layout::readout()
                .child(layout::stat(level_text))
                .child(layout::stat(threshold_text)),
            status("voice-test"),
        );
        let auto = {
            let report = report.clone();
            Toggle::new(
                "voice-auto-sensitivity",
                t("signalSettings.voice.auto"),
                v.sensitivity_auto,
            )
            .fit(Fit::Row)
            .on_change(move |on, window, cx| {
                report(
                    "voice-auto",
                    RowChange::Voice(Setting::SensitivityAuto(on)),
                    on_off(!on),
                )(window, cx);
            })
        };
        let mode = {
            let report = report.clone();
            let before: SharedString = t(if v.mode == InputMode::Ptt {
                "settings.voice.ptt"
            } else {
                "settings.voice.vad"
            })
            .into();
            Segmented::new(
                "voice-mode",
                &[
                    ("vad", t("settings.voice.vad")),
                    ("ptt", t("settings.voice.ptt")),
                ],
                mode_str(v.mode),
            )
            .settings()
            .label(t("signalSettings.voice.inputMode"))
            .on_change(move |picked, window, cx| {
                let mode = InputMode::parse(picked).unwrap_or_default();
                report(
                    "voice-mode",
                    RowChange::Voice(Setting::Mode(mode)),
                    before.clone(),
                )(window, cx);
            })
        };
        let mut mic_rows = vec![
            RevealTarget::block("voice-test", mic_test).into_any_element(),
            crate::screens::settings_reveal::anchored(
                "voice-auto",
                SettingsRow::new("voice-auto", t("signalSettings.voice.auto"))
                    .hint(if v.sensitivity_auto {
                        t("signalSettings.voice.autoHintOn")
                    } else {
                        t("signalSettings.voice.autoHintOff")
                    })
                    .status(status("voice-auto"))
                    .child(tracked_box("voice-auto-switch", auto)),
            ),
            crate::screens::settings_reveal::anchored(
                "voice-mode",
                SettingsRow::new("voice-mode", t("signalSettings.voice.inputMode"))
                    .hint(t("settingsRedesign.voice.modeHint"))
                    .status(status("voice-mode"))
                    .child(tracked_box("voice-mode-box", mode)),
            ),
        ];
        if v.mode == InputMode::Ptt {
            // The chord as Settings -> Keyboard prints it (`Ctrl+Space`, `F13`).
            let chord = ptt::stored_chord(v.ptt_chord.as_deref())
                .map(|c| keyboard::chord_keys(&c, keyboard::is_apple()).join("+"));
            let key_text = if self.capturing {
                t("signalSettings.voice.pttListening").to_owned()
            } else {
                chord
                    .clone()
                    .unwrap_or_else(|| t("settings.voice.pttNone").to_owned())
            };
            let capture = {
                let (me_click, me_tab) = (me.clone(), me.clone());
                KeyCapture::new(
                    "voice-ptt-key",
                    key_text,
                    if self.capturing {
                        t("signalSettings.voice.pttCancel")
                    } else if chord.is_some() {
                        t("settingsRedesign.voice.change")
                    } else {
                        t("settingsRedesign.voice.setKey")
                    },
                )
                .focus_handle(&handles.capture)
                .empty(chord.is_none())
                .listening(self.capturing)
                .on_click(move |_, window, cx| {
                    me_click.update(cx, |this, cx| this.toggle_capture(window, cx));
                })
                // The keys reach the capture through `voice::keys::listen`, before any binding sees them.
                .on_blur(move |_, cx| {
                    me_tab.update(cx, |this, cx| this.cancel_capture(cx));
                })
            };
            let prompt = self.capturing.then(|| match self.refused {
                Some(refusal) => keyboard::refusal_text(refusal),
                None => keyboard::ptt_prompt(cx).to_owned(),
            });
            let mut ptt_row = SettingsRow::new("voice-ptt-key", t("settingsRedesign.voice.pttKey"))
                .status(status("voice-ptt-key"));
            ptt_row = match prompt {
                Some(prompt) => ptt_row.hint(prompt),
                None => ptt_row.hint(keyboard::ptt_hint(cx)),
            };
            let ptt_row = ptt_row.child(tracked_box("voice-ptt", capture));
            mic_rows.push(
                RevealTarget::row(PTT_ANCHOR, move |ring| {
                    ptt_row.ring(ring).into_any_element()
                })
                .into_any_element(),
            );
            let release = {
                let report = report.clone();
                let before: SharedString = format!("{} ms", v.ptt_release_ms).into();
                Slider::new("voice-release-range", v.ptt_release_ms as i32, 0, 1000)
                    .reverts_on_commit(true)
                    .label(t("signalSettings.voice.release"))
                    .step(20)
                    .page(100)
                    .focus_handle(&handles.release)
                    .on_change(move |value, commit, window, cx| {
                        if commit {
                            report(
                                "voice-release",
                                RowChange::Voice(Setting::PttRelease(value as u32)),
                                before.clone(),
                            )(window, cx);
                        }
                    })
            };
            mic_rows.push(crate::screens::settings_reveal::anchored(
                "voice-release",
                SettingsRow::new("voice-release", t("signalSettings.voice.release"))
                    .hint(t("signalSettings.voice.releaseHint"))
                    .status(status("voice-release"))
                    .child(tracked_box(
                        "voice-release-box",
                        layout::slider_control(release, format!("{} ms", v.ptt_release_ms)),
                    )),
            ));
        }

        // ---- Processing
        let noise = {
            let report = report.clone();
            let before: SharedString = t(match v.noise {
                Noise::Automatic => "settings.voice.automatic",
                Noise::Lightweight => "settings.voice.lightweight",
                Noise::Off => "settings.voice.off",
            })
            .into();
            Segmented::new(
                "voice-noise",
                &[
                    ("automatic", t("settings.voice.automatic")),
                    ("lightweight", t("settings.voice.lightweight")),
                    ("off", t("settings.voice.off")),
                ],
                v.noise.as_str(),
            )
            .settings()
            .label(t("settings.voice.noise"))
            .on_change(move |picked, window, cx| {
                let noise = Noise::parse(picked).unwrap_or_default();
                report(
                    "voice-noise",
                    RowChange::Voice(Setting::Noise(noise)),
                    before.clone(),
                )(window, cx);
            })
        };
        let noise_hint = match v.noise {
            Noise::Automatic => t("signalSettings.voice.noiseHint.automatic"),
            Noise::Lightweight => t("signalSettings.voice.noiseHint.lightweight"),
            Noise::Off => t("signalSettings.voice.noiseHint.off"),
        };
        let echo = {
            let report = report.clone();
            Toggle::new("voice-echo-switch", t("signalSettings.voice.echo"), v.echo)
                .fit(Fit::Row)
                .on_change(move |on, window, cx| {
                    report(
                        "voice-echo",
                        RowChange::Voice(Setting::Echo(on)),
                        on_off(!on),
                    )(window, cx);
                })
        };
        let agc = {
            let report = report.clone();
            Toggle::new("voice-agc-switch", t("signalSettings.voice.agc"), v.agc)
                .fit(Fit::Row)
                .on_change(move |on, window, cx| {
                    report("voice-agc", RowChange::Voice(Setting::Agc(on)), on_off(!on))(
                        window, cx,
                    );
                })
        };
        let processing_rows = vec![
            crate::screens::settings_reveal::anchored(
                "voice-noise",
                SettingsRow::new("voice-noise", t("settings.voice.noise"))
                    .hint(noise_hint)
                    .status(status("voice-noise"))
                    .child(tracked_box("voice-noise-box", noise)),
            ),
            crate::screens::settings_reveal::anchored(
                "voice-echo",
                SettingsRow::new("voice-echo", t("signalSettings.voice.echo"))
                    .hint(t("signalSettings.voice.echoHint"))
                    .status(status("voice-echo"))
                    .child(tracked_box("voice-echo-box", echo)),
            ),
            crate::screens::settings_reveal::anchored(
                "voice-agc",
                SettingsRow::new("voice-agc", t("signalSettings.voice.agc"))
                    .hint(t("signalSettings.voice.agcHint"))
                    .status(status("voice-agc"))
                    .child(tracked_box("voice-agc-box", agc)),
            ),
        ];

        // ---- Sounds: the two switches Notifications used to hold, on the same stored keys
        let (call_sounds, ring_sound) = match &self.ctx.client {
            Some(client) => notify::sounds(&client.prefs()),
            None => notify::sounds(&self.local_prefs),
        };
        let call_switch = {
            let report = report.clone();
            Toggle::new(
                "voice-call-sounds-switch",
                t("settings.sound.voice"),
                call_sounds,
            )
            .fit(Fit::Row)
            .on_change(move |on, window, cx| {
                report(
                    "voice-call-sounds",
                    RowChange::Sound(Change::VoiceSounds(on)),
                    on_off(!on),
                )(window, cx);
            })
        };
        let ring_switch = {
            let report = report.clone();
            Toggle::new(
                "voice-ring-sound-switch",
                t("settings.sound.ring"),
                ring_sound,
            )
            .fit(Fit::Row)
            .on_change(move |on, window, cx| {
                report(
                    "voice-ring-sound",
                    RowChange::Sound(Change::RingSound(on)),
                    on_off(!on),
                )(window, cx);
            })
        };
        let seasonal_on = super::seasonal::is_on(cx);
        let seasonal_switch = {
            let report = report.clone();
            Toggle::new(
                "voice-seasonal-sounds-switch",
                t("seasonal.row.label"),
                seasonal_on,
            )
            .fit(Fit::Row)
            .on_change(move |on, window, cx| {
                report(
                    "voice-seasonal-sounds",
                    RowChange::Seasonal(on),
                    on_off(!on),
                )(window, cx);
            })
        };
        let seasonal_row = SettingsRow::new("voice-seasonal-sounds", t("seasonal.row.label"))
            .hint(super::seasonal::row_hint(cx))
            .status(status("voice-seasonal-sounds"))
            .child(tracked_box("voice-seasonal-sounds-box", seasonal_switch));
        let effects_switch = {
            let report = report.clone();
            Toggle::new(
                "voice-seasonal-effects-switch",
                t("effects.row.label"),
                crate::screens::effects::prefs::is_on(cx),
            )
            .fit(Fit::Row)
            .on_change(move |on, window, cx| {
                report(
                    "voice-seasonal-effects",
                    RowChange::Effects(on),
                    on_off(!on),
                )(window, cx);
            })
        };
        let effects_row = SettingsRow::new("voice-seasonal-effects", t("effects.row.label"))
            .hint(crate::screens::effects::prefs::row_hint(cx))
            .status(status("voice-seasonal-effects"))
            .child(tracked_box("voice-seasonal-effects-box", effects_switch));
        let call_row = SettingsRow::new("voice-call-sounds", t("settings.sound.voice"))
            .hint(t("settingsRedesign.voice.callSoundsHint"))
            .status(status("voice-call-sounds"))
            .child(tracked_box("voice-call-sounds-box", call_switch));
        let sounds_rows = vec![
            RevealTarget::row("voice-call-sounds", move |ring| {
                call_row.ring(ring).into_any_element()
            })
            .into_any_element(),
            crate::screens::settings_reveal::anchored(
                "voice-ring",
                SettingsRow::new("voice-ring-sound", t("settings.sound.ring"))
                    .hint(t("notify.ring.hint"))
                    .status(status("voice-ring-sound"))
                    .child(tracked_box("voice-ring-sound-box", ring_switch)),
            ),
            RevealTarget::row("voice-seasonal-sounds", move |ring| {
                seasonal_row.ring(ring).into_any_element()
            })
            .into_any_element(),
            RevealTarget::row("voice-seasonal-effects", move |ring| {
                effects_row.ring(ring).into_any_element()
            })
            .into_any_element(),
        ];

        // ---- Overlay
        let support = OverlaySupport::of(cx);
        let available = support == OverlaySupport::Available;
        let overlay_on = available && self.overlay_on;
        let overlay_toggle = {
            let report = report.clone();
            Toggle::new(
                "voice-overlay-switch",
                t("signalSettings.voice.overlayShow"),
                overlay_on,
            )
            .fit(Fit::Row)
            .disabled(!available)
            .on_change(move |on, window, cx| {
                report("voice-overlay", RowChange::OverlayOn(on), on_off(!on))(window, cx);
            })
        };
        let mut overlay_row =
            SettingsRow::new("voice-overlay", t("signalSettings.voice.overlayShow"))
                .status(status("voice-overlay"));
        overlay_row = match support {
            OverlaySupport::Available => overlay_row.hint(t("signalSettings.voice.overlayHelp")),
            OverlaySupport::Unavailable(key) => overlay_row.reason(t(key).into()),
        };
        let mut overlay_rows = vec![crate::screens::settings_reveal::anchored(
            "voice-overlay",
            overlay_row.child(tracked_box("voice-overlay-box", overlay_toggle)),
        )];
        if overlay_on {
            let corners = [
                (
                    OverlayCorner::TopLeft,
                    t("signalSettings.voice.overlayCorner.topLeft"),
                ),
                (
                    OverlayCorner::TopRight,
                    t("signalSettings.voice.overlayCorner.topRight"),
                ),
                (
                    OverlayCorner::BottomLeft,
                    t("signalSettings.voice.overlayCorner.bottomLeft"),
                ),
                (
                    OverlayCorner::BottomRight,
                    t("signalSettings.voice.overlayCorner.bottomRight"),
                ),
            ];
            let pairs: Vec<(&str, &str)> = corners.iter().map(|(c, l)| (c.as_str(), *l)).collect();
            let before: SharedString = corners
                .iter()
                .find(|(c, _)| *c == self.overlay_corner)
                .map(|(_, l)| *l)
                .unwrap_or_default()
                .into();
            let corner = {
                let report = report.clone();
                Select::new(
                    "voice-overlay-corner",
                    t("signalSettings.voice.overlayCornerLabel"),
                    &pairs,
                    self.overlay_corner.as_str(),
                )
                .settings(px(CORNER_SELECT_W))
                .on_change(move |picked, window, cx| {
                    let corner = OverlayCorner::parse(picked).unwrap_or_default();
                    report("voice-corner", RowChange::Corner(corner), before.clone())(window, cx);
                })
            };
            overlay_rows.push(crate::screens::settings_reveal::anchored(
                "voice-corner",
                SettingsRow::new("voice-corner", t("signalSettings.voice.overlayCornerLabel"))
                    .hint(t("settingsRedesign.voice.cornerHint"))
                    .status(status("voice-corner"))
                    .child(tracked_box("voice-overlay-corner-box", corner)),
            ));
        }

        let group = |id: &'static str, heading: &'static str, rows: Vec<AnyElement>| {
            SettingsGroup::new(id, t(heading)).card(rows)
        };
        let groups = div()
            .flex()
            .flex_col()
            .gap(settings::GROUP_GAP)
            .child(group(
                "voice-devices",
                "settingsRedesign.voice.group.devices",
                devices_rows,
            ))
            .child(group(
                "voice-microphone",
                "settingsRedesign.voice.group.mic",
                mic_rows,
            ))
            .child(group(
                "voice-processing",
                "settingsRedesign.voice.group.processing",
                processing_rows,
            ))
            .child(group(
                "voice-sounds",
                "settingsRedesign.voice.group.sounds",
                sounds_rows,
            ))
            .child(group(
                "voice-overlay-group",
                "settingsRedesign.voice.group.overlay",
                overlay_rows,
            ));
        section = section.block(groups);

        // The status line under the groups: what the microphone test runs on and why it fell back.
        if let Some(line) = processor_line(&test) {
            section = section.block(tracked_box(
                "voice-processor",
                layout::description(&line, layout::group_inner() + 34.0),
            ));
        }
        // What the audio devices did (never swallowed): a lost microphone or speaker, a processor that failed.
        for (i, notice) in self.local.notices.iter().enumerate() {
            section = section.block(tracked_box(
                match i {
                    0 => "voice-notice-0",
                    1 => "voice-notice-1",
                    _ => "voice-notice-2",
                },
                Banner::new(("voice-notice", i), BannerTone::Warn, notice_text(*notice)),
            ));
        }
        section.into_div()
    }
}
