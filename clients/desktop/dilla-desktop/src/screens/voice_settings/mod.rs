//! Area **voice settings** (Task 19): the Voice section, the microphone test and the synthesised sounds.
//!
//! The hooks below are where `crate::slots` draws this area inside another area's view. The section ([`section`]) draws
//! packages/web/src/screens/settings/Voice.tsx; the microphone test ([`mic_test`]) and the sounds ([`sounds`]) run on
//! dilla-media's device audio through one [`AudioHost`], the system's unless a test gives a fake one ([`set_audio_host`]).

pub mod devices;
pub mod keys;
pub mod mic_test;
pub mod seasonal;
pub mod section;
pub mod sounds;
#[cfg(any(test, feature = "automation"))]
pub mod testing;

use std::sync::{Arc, Mutex};

use dilla_media::devices::AudioHost;
use gpui::{AnyElement, App, Entity, IntoElement, Window};

use crate::slots::{SectionId, SlotCx};

/// The Voice section's view, made on first use and kept while the section is drawn.
pub fn section_view(
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> Entity<section::VoiceSection> {
    let view = window.use_keyed_state("voice-settings-section", cx, |window, cx| {
        section::VoiceSection::new(ctx.clone(), window, cx)
    });
    view.update(cx, |v, _| v.ctx = ctx.clone());
    // Release lets go of this view's client at once (review M5), not when the window next draws.
    if let Some(client) = &ctx.client {
        crate::release::hold(
            client,
            &view,
            |v, cx| {
                v.ctx = SlotCx::default();
                v.cancel_capture(cx);
            },
            cx,
        );
    }
    view
}

/// Draws one of this area's settings sections (`slots::settings_sections` points here).
pub fn settings_section(
    _section: SectionId,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    section_view(ctx, window, cx).into_any_element()
}

/// Copy the web client has no counterpart of (it cannot lose a speaker: the browser plays on its own default): a speaker
/// that is gone with no default to take over (`MediaEvent::SpeakerLost`). The controller adds it to the generated strings
/// when the generator learns native-only copy (see the task report).
pub const SPEAKER_LOST: &str = "The speaker was disconnected and no other is available. Nothing is played until one is connected.";

/// Native-only copy: a saved microphone chosen under the old raw-ALSA list, reset once to System default (`AudioNotice::InputReset`).
pub const INPUT_RESET: &str = "Your saved microphone isn’t available any more, so Dilla uses System default. Choose another in the list above.";

/// Native-only copy: the same for a saved speaker (`AudioNotice::OutputReset`).
pub const OUTPUT_RESET: &str = "Your saved speaker isn’t available any more, so Dilla uses System default. Choose another in the list above.";

/// Native-only copy: the microphone went away and System default took over (`MediaEvent::DevicesChanged(Side::Input)`,
/// in a call and in the microphone test).
pub const MIC_SWITCHED: &str =
    "Your microphone was disconnected. Dilla switched to System default.";

/// Native-only copy: the same for the speaker (`MediaEvent::DevicesChanged(Side::Output)`).
pub const SPEAKER_SWITCHED: &str =
    "Your speaker was disconnected. Dilla switched to System default.";

/// Native-only copy: the speaker the person picked could not be opened, at a call's join or on a pick during the call,
/// and System default plays instead (`MediaEvent::SpeakerNotOpened`). Nothing was disconnected.
pub const SPEAKER_NOT_OPENED: &str =
    "Your speaker could not be opened. Dilla is using System default.";

/// App-wide by design (final review sweep): the audio host is the machine's devices, one per process; it holds no client.
static HOST: Mutex<Option<Arc<dyn AudioHost>>> = Mutex::new(None);

/// The audio host the section, the microphone test and the sounds use from now on (tests give a fake one).
pub fn set_audio_host(host: Arc<dyn AudioHost>) {
    *HOST
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(host);
}

/// Whether a host was given (the section watches the devices of a given host even without a client).
pub fn audio_host_is_set() -> bool {
    HOST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .is_some()
}

/// The audio host in use: the one given, else the system's.
pub fn audio_host() -> Arc<dyn AudioHost> {
    HOST.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .unwrap_or_else(dilla_media::devices::system)
}
