//! The open share dialog drawn over its window: dilla-desktop-ui's `SharePicker` with the latest enumeration's tiles,
//! the sound others hear (always one choice: a window's own sound, a screen none unless an app is picked) and the
//! quality button with its popover. Where the system's own dialog picks the source it is the system-picks form: no
//! tabs and no grid, the same sound and quality, and Continue.

use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::quality_popover::{
    QualityButton, QualityChange, QualityOptions, quality_popover,
};
use dilla_desktop_ui::components::share_picker::{
    PickerLabels, PickerTile, PrimaryTexts, SharePicker, SystemPicks, TileKind,
};
use dilla_desktop_ui::components::sound_pills::{SoundChoice, SoundPills};
use dilla_media::sources::desktop::SourceKind;
use dilla_media::{ShareOptions, ShareResolution};
use gpui::{AnyElement, App, IntoElement, SharedString, Window, WindowId};

use super::{Form, Picker, Sound, Target};
use crate::strings::{t, tf};

/// The longest application or window name a sound pill shows: a name may be 512 characters (`app_audio::MAX_LABEL`),
/// and a pill wider than the dialog would run out of it.
const MAX_LABEL: usize = 48;

/// The frame rates the quality popover offers.
const FRAME_RATES: [u32; 3] = [15, 30, 60];

/// macOS's Screen Recording pane of System Settings.
const SCREEN_RECORDING_SETTINGS: &str =
    "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

/// `label` cut to [`MAX_LABEL`] characters with an ellipsis.
pub(super) fn short_label(label: &str) -> String {
    if label.chars().count() <= MAX_LABEL {
        return label.to_owned();
    }
    let mut cut: String = label.chars().take(MAX_LABEL - 1).collect();
    cut.push('…');
    cut
}

/// A resolution as the dialog names it: "Source" for the source's own size.
fn resolution_label(r: ShareResolution) -> &'static str {
    match r {
        ShareResolution::Source => t("callStage.share.source"),
        other => other.name(),
    }
}

/// The quality button's setting: "1080p · 30 fps".
pub fn quality_label(o: ShareOptions) -> String {
    tf(
        "callStage.share.qualityLabel",
        &[
            ("res", resolution_label(o.resolution)),
            ("fps", &o.fps.to_string()),
        ],
    )
}

/// What the quality popover shows for `o`, its estimate under the call's share cap (`cap`).
pub fn quality_options(o: ShareOptions, cap: Option<u64>) -> QualityOptions {
    let (mbps, heavy) = o.estimate(cap);
    QualityOptions {
        name: t("callStage.share.quality").into(),
        resolution_label: t("callStage.share.resolution").into(),
        frame_rate_label: t("callStage.share.frameRate").into(),
        resolutions: ShareResolution::ALL
            .iter()
            .map(|r| (r.name().into(), resolution_label(*r).into()))
            .collect(),
        resolution: o.resolution.name().into(),
        frame_rates: FRAME_RATES.to_vec(),
        frame_rate: o.fps,
        estimate: tf(
            if heavy {
                "callStage.share.estimateHeavy"
            } else {
                "callStage.share.estimate"
            },
            &[("mbps", &mbps)],
        )
        .into(),
        heavy,
    }
}

/// The dialog's quality popover: [`quality_options`], its estimate saying the choice is kept for next time.
pub fn dialog_quality_options(o: ShareOptions, cap: Option<u64>) -> QualityOptions {
    let mut options = quality_options(o, cap);
    options.estimate = tf(
        "callStage.share.estimateRemembers",
        &[("estimate", &options.estimate)],
    )
    .into();
    options
}

/// A sound choice's pill. `own` names the window whose sound [`Sound::Own`] is.
pub(super) fn pill(sound: &Sound, own: &str) -> SoundChoice {
    match sound {
        Sound::Own => SoundChoice::new(
            tf("callStage.share.soundOf", &[("name", &short_label(own))]),
            false,
        ),
        Sound::Off => SoundChoice::new(t("callStage.share.soundNone"), true),
        Sound::AllApps => SoundChoice::new(t("callStage.share.soundAll"), false),
        Sound::App(app) => SoundChoice::new(short_label(&app.label), false),
    }
}

/// The line under the pills for what is selected.
fn sound_note(target: &Target<'_>, own: bool) -> String {
    match target {
        Target::Nothing => t("callStage.share.soundNothing").to_owned(),
        Target::Window(tile) if own => tf(
            "callStage.share.soundOfWindow",
            &[("app", &short_label(&tile.source.title))],
        ),
        Target::Window(_) => t("callStage.share.soundUnsupported").to_owned(),
        Target::Screen(_) => t("callStage.share.soundOfScreen").to_owned(),
        Target::System => t("callStage.share.systemSound").to_owned(),
    }
}

/// The sound pills of `picker` (window `id`).
fn sound_pills(id: WindowId, picker: &Picker, cx: &App) -> SoundPills {
    let caps = super::caps(cx);
    let offered = super::offered(picker, caps);
    let target = super::target(picker);
    let own = match &target {
        Target::Window(tile) => tile.source.title.clone(),
        _ => String::new(),
    };
    let selected = offered
        .iter()
        .position(|s| *s == picker.sound.selected)
        .unwrap_or(0);
    let choices = offered.iter().map(|s| pill(s, &own)).collect();
    SoundPills::new("share-sound", choices, selected)
        .label(t("callStage.share.soundLabel"))
        .note(sound_note(&target, caps.own))
        .on_change(move |i, _, cx| {
            if let Some(sound) = offered.get(i) {
                super::choose_sound(id, sound.clone(), cx);
            }
        })
}

/// The open quality popover of `picker` (window `id`).
fn popover(id: WindowId, picker: &Picker, cx: &App) -> AnyElement {
    let cap = crate::screens::voice::share_cap(id, cx);
    quality_popover(
        "share-quality-popover",
        dialog_quality_options(picker.options, cap),
        move |change, _, cx| {
            let Some(o) = super::picker_of(id, cx).map(|p| p.options) else {
                return;
            };
            let next = match change {
                QualityChange::Resolution(v) => match ShareResolution::from_name(&v) {
                    Some(resolution) => ShareOptions { resolution, ..o },
                    None => return,
                },
                QualityChange::FrameRate(fps) => ShareOptions { fps, ..o },
            };
            super::set_quality(id, next, cx);
        },
    )
}

/// The picker of `window`, when it is open (the shell's overlays).
pub fn overlay(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let id = window.window_handle().window_id();
    let picker = super::picker_of(id, cx)?;
    let tiles: Vec<PickerTile> = picker
        .tiles
        .iter()
        .flatten()
        .map(|t| PickerTile {
            key: t.key.clone(),
            name: t.source.title.clone().into(),
            kind: match t.source.kind {
                SourceKind::Screen => TileKind::Screen,
                SourceKind::Window => TileKind::Window,
            },
            thumbnail: t.image.clone(),
        })
        .collect();
    let quality = QualityButton::new(
        "share-quality",
        quality_label(picker.options),
        t("callStage.share.quality"),
    )
    .expanded(picker.quality_open)
    .on_click(move |_, _, cx| super::toggle_quality(id, cx));
    let labels = PickerLabels {
        title: t("callStage.share.title").into(),
        screens: t("callStage.share.pickerScreens").into(),
        windows: t("callStage.share.pickerWindows").into(),
        windows_count: tiles.iter().filter(|t| t.kind == TileKind::Window).count(),
        screens_count: tiles.iter().filter(|t| t.kind == TileKind::Screen).count(),
        primary: super::primary_of(picker),
        primary_texts: PrimaryTexts {
            choose: t("callStage.share.choose").into(),
            // The template itself: the picker puts the name in, cut to `PRIMARY_NAME_MAX` characters.
            share: tf("callStage.share.shareName", &[("name", "{name}")]).into(),
            cont: t("callStage.share.continue").into(),
        },
        sound: Some(sound_pills(id, picker, cx)),
        quality: Some(quality),
        cancel: t("callStage.share.pickerCancel").into(),
        close: t("dialog.close").into(),
        // macOS without Screen Recording (Task 45, D22): the same empty state, saying how to allow it.
        empty: t(if picker.denied {
            "callStage.share.pickerPermission"
        } else {
            "callStage.share.pickerEmpty"
        })
        .into(),
    };
    let popover = picker.quality_open.then(|| popover(id, picker, cx));
    let system = (picker.form == Form::SystemPicks).then(|| SystemPicks {
        title: t("callStage.share.systemTitle").into(),
        body: t("callStage.share.systemBody").into(),
    });
    // The grid's place says how to allow Screen Recording, with the way there.
    let settings = picker.denied.then(|| {
        Button::new(
            "share-open-settings",
            SharedString::from(t("callStage.share.openSettings")),
        )
        .variant(ButtonVariant::Default)
        .size(ButtonSize::Dialog)
        .on_click(|_, _, cx| cx.open_url(SCREEN_RECORDING_SETTINGS))
        .into_any_element()
    });
    Some(
        SharePicker::new("share-picker", labels)
            .tiles(tiles)
            .tab(picker.tab)
            .selected(picker.selected.clone())
            .system_picks(system)
            .empty_action(settings)
            .quality_popover(popover)
            .on_quality_dismiss(move |_, cx| super::close_quality(id, cx))
            .on_tab(move |tab, _, cx| super::set_tab(id, tab, cx))
            .on_select(move |key, _, cx| super::select(id, key, cx))
            .on_share(move |key, _, cx| {
                super::share(id, &key, cx);
            })
            .on_continue(move |_, cx| super::continue_system(id, cx))
            .on_cancel(move |_, cx| super::cancel(id, cx))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// share.html's quality popover says the choice is kept: "About 4 Mb/s up. Dilla remembers this for next time."
    #[test]
    fn the_dialogs_estimate_says_it_is_remembered() {
        let o = ShareOptions::default();
        let plain = quality_options(o, None).estimate;
        let shown = dialog_quality_options(o, None).estimate;
        assert_eq!(
            shown.as_ref(),
            tf("callStage.share.estimateRemembers", &[("estimate", &plain)])
        );
        assert!(
            shown.ends_with(". Dilla remembers this for next time."),
            "{shown}"
        );
    }
}
