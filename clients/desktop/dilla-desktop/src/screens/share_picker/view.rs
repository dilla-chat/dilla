//! The open picker drawn over its window: dilla-desktop-ui's `SharePicker` with the latest enumeration's tiles. It asks
//! nothing about sound (Jonas 2026-12-16): what is shared brings its own.

use dilla_desktop_ui::components::share_picker::{
    PickerLabels, PickerTile, PrimaryLabel, PrimaryTexts, SharePicker, TileKind,
};
use dilla_media::app_audio::AppSource;
use dilla_media::sources::desktop::SourceKind;
use gpui::{AnyElement, App, IntoElement, SharedString, Window};

use crate::strings::t;

/// The portal pre-step's sound row key for No sound.
pub(super) const NO_SOUND: &str = "none";

/// The portal pre-step's sound row key for an application.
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
        windows_count: tiles.iter().filter(|t| t.kind == TileKind::Window).count(),
        screens_count: tiles.iter().filter(|t| t.kind == TileKind::Screen).count(),
        // Until the share flow is wired (Task 3) the button keeps its one word, disabled while nothing is selected.
        primary: match picker
            .selected
            .as_ref()
            .and_then(|k| tiles.iter().find(|t| &t.key == k && t.kind == picker.tab))
        {
            Some(tile) => PrimaryLabel::Share(tile.name.clone()),
            None => PrimaryLabel::Choose,
        },
        primary_texts: PrimaryTexts {
            choose: t("callStage.share.pickerShare").into(),
            share: t("callStage.share.pickerShare").into(),
            cont: t("callStage.share.pickerShare").into(),
        },
        sound: None,
        quality: None,
        cancel: t("callStage.share.pickerCancel").into(),
        // macOS without Screen Recording (Task 45, D22): the same empty state, saying how to allow it.
        empty: t(if picker.denied {
            "callStage.share.pickerPermission"
        } else {
            "callStage.share.pickerEmpty"
        })
        .into(),
    };
    Some(
        SharePicker::new("share-picker", labels)
            .tiles(tiles)
            .tab(picker.tab)
            .selected(picker.selected.clone())
            .on_tab(move |tab, _, cx| super::set_tab(id, tab, cx))
            .on_select(move |key, _, cx| super::select(id, key, cx))
            .on_share(move |key, _, cx| {
                super::share(id, &key, cx);
            })
            .on_cancel(move |_, cx| super::cancel(id, cx))
            .into_any_element(),
    )
}
