//! The open picker drawn over its window: dilla-desktop-ui's `SharePicker` with the latest enumeration's tiles, and the
//! sound row (#37) once a tile is selected.

use dilla_desktop_ui::components::share_picker::{
    PickerLabels, PickerTile, SharePicker, SoundRow, TileKind,
};
use dilla_media::app_audio::AppSource;
use dilla_media::sources::desktop::SourceKind;
use gpui::{AnyElement, App, IntoElement, SharedString, Window, WindowId};

use crate::strings::t;

/// The sound row's key for No sound.
pub(super) const NO_SOUND: &str = "none";

/// The sound row's key for an application.
pub(super) fn app_key(app: &AppSource) -> SharedString {
    format!("app-{}-{}", app.pid, app.serial).into()
}

/// The longest application name a sound toggle shows: a name may be 512 characters (`app_audio::MAX_LABEL`), and a
/// toggle wider than the dialog would run out of it.
const MAX_LABEL: usize = 48;

/// `label` cut to [`MAX_LABEL`] characters with an ellipsis.
pub(super) fn short_label(label: &str) -> String {
    if label.chars().count() <= MAX_LABEL {
        return label.to_owned();
    }
    let mut cut: String = label.chars().take(MAX_LABEL - 1).collect();
    cut.push('…');
    cut
}

/// The picker of `window`, or its application chooser, when one is open (the shell's overlays).
pub fn overlay(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if let Some(chooser) = super::apps::overlay(window, cx) {
        return Some(chooser);
    }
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
    let labels = PickerLabels {
        title: t("callStage.share.title").into(),
        screens: t("callStage.share.pickerScreens").into(),
        windows: t("callStage.share.pickerWindows").into(),
        share: t("callStage.share.pickerShare").into(),
        cancel: t("callStage.share.pickerCancel").into(),
        // macOS without Screen Recording (Task 45, D22): the same empty state, saying how to allow it.
        empty: t(if picker.denied {
            "callStage.share.pickerPermission"
        } else {
            "callStage.share.pickerEmpty"
        })
        .into(),
    };
    let sound = sound_row(id, cx);
    let playing = picker.playing.clone().unwrap_or_default();
    Some(
        SharePicker::new("share-picker", labels)
            .tiles(tiles)
            .tab(picker.tab)
            .selected(picker.selected.clone())
            .sound(sound)
            .on_tab(move |tab, _, cx| super::set_tab(id, tab, cx))
            .on_select(move |key, _, cx| super::select(id, key, cx))
            .on_sound(move |key, _, cx| {
                if key.as_ref() == NO_SOUND {
                    super::choose_sound(id, None, cx);
                } else if let Some(app) = playing.iter().find(|a| app_key(a) == key) {
                    super::choose_sound(id, Some(app.clone()), cx);
                }
            })
            .on_share(move |key, _, cx| {
                super::share(id, &key, cx);
            })
            .on_cancel(move |_, cx| super::cancel(id, cx))
            .into_any_element(),
    )
}

/// The sound row of `window`'s picker: No sound and the applications that play, the choice made, and what it says under
/// them (a screen asks for a choice; a window brings its own sound; nothing plays).
fn sound_row(window: WindowId, cx: &App) -> Option<SoundRow> {
    if !super::shows_sound(window, cx) {
        return None;
    }
    let picker = super::picker_of(window, cx)?;
    let required = super::sound_required(window, cx);
    let playing = picker.playing.clone().unwrap_or_default();
    let chosen = picker.sound.as_ref().map(|s| match s {
        None => SharedString::from(NO_SOUND),
        Some(app) => app_key(app),
    });
    let note = if picker.playing.as_ref().is_some_and(Vec::is_empty) {
        Some("callStage.share.soundNoApps")
    } else if required && chosen.is_none() {
        Some("callStage.share.soundChoose")
    } else if !required && chosen.is_none() {
        Some("callStage.share.soundWindow")
    } else {
        None
    };
    Some(SoundRow {
        label: t("callStage.share.sound").into(),
        note: note.map(|k| t(k).into()),
        none: (NO_SOUND.into(), t("callStage.share.soundNone").into()),
        apps: playing
            .iter()
            .map(|a| (app_key(a), SharedString::from(short_label(&a.label))))
            .collect(),
        chosen,
        required,
    })
}
