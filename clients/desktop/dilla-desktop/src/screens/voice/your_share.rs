//! "Your share" (share flow, 2026-12-16; docs/design/signal/share/share-stop.html, its last frame): while this window
//! shares its screen, the call bar's arrow (and the voice panel's share button, as an icon alone cannot say "stop")
//! opens this 320px popover. It shows what is shared, live, with "Change" (the share dialog again: the share switches
//! when a new source is shared, and keeps running if the dialog is cancelled), the sound others hear and the quality,
//! which apply to the running share at once ("Changes apply at once."), and Stop sharing.
//!
//! It is a dialog: focus goes into it as it opens, Escape or a press outside closes it, and focus goes back to the
//! control that opened it. It closes whenever the share ends, whoever ended it.

use std::sync::Arc;

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::segmented::Segmented;
use dilla_desktop_ui::components::sound_pills::SoundPills;
use dilla_desktop_ui::metrics::{css_shadow, focus_ring};
use dilla_desktop_ui::text::{line, line_height};
use dilla_desktop_ui::tokens::{color, font, radius, text};
use dilla_desktop_ui::{Icon, IconName};
use dilla_media::{ShareKind, ShareOptions, ShareResolution, StreamKey};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, App, FocusHandle, ImageSource, InteractiveElement, IntoElement, ParentElement,
    RenderImage, StatefulInteractiveElement, Styled, Window, WindowId, anchored, deferred, div, px,
};

use super::{
    CallPhase, SHARE_PANEL_EDGE, ShareSound, VoiceUi, live_tag, own_device, set_share_app,
    share_cap_of, share_panel_corner, ui_mut, ui_of, wid,
};
use crate::screens::share_picker::{self, Sound};
use crate::strings::{t, tf};

/// share-stop.html's popover, logical px.
mod m {
    pub const W: f32 = 320.0;
    pub const PAD: f32 = 14.0;
    pub const GAP: f32 = 12.0;
    /// The thumbnail is 16:9 of the inside width.
    pub const THUMB_RATIO: f32 = 16.0 / 9.0;
    /// The thumbnail's edge, inside which the picture's corners follow.
    pub const THUMB_EDGE: f32 = 1.0;
    /// The LIVE tag's inset from the thumbnail's corner.
    pub const TAG_INSET: f32 = 8.0;
    pub const NAME_GAP: f32 = 8.0;
    pub const NAME_GLYPH: f32 = 14.0;
    pub const SECTION_GAP: f32 = 6.0;
    pub const STOP_H: f32 = 32.0;
    pub const STOP_GAP: f32 = 8.0;
    pub const STOP_GLYPH: f32 = 13.0;
    /// The popover's shadow (`0 20px 50px rgba(0,0,0,.55)`), as the quality popover's.
    pub const SHADOW_Y: f32 = 20.0;
    pub const SHADOW_BLUR: f32 = 50.0;
    pub const SHADOW_ALPHA: f32 = 0.55;
}

/// The frame rates offered.
const FRAME_RATES: [&str; 3] = ["15", "30", "60"];

/// Where "Your share" hangs: above the call bar's Share control, or above the voice panel's share button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YourShareAt {
    Bar,
    Panel,
}

/// The name the running share goes by: the shared source's, or "your screen" where the system's dialog chose.
pub(super) fn share_name_of(ui: &VoiceUi) -> String {
    ui.share_name
        .as_ref()
        .map(|n| n.to_string())
        .unwrap_or_else(|| t("callStage.share.yourScreen").to_owned())
}

/// The arrow's, or the panel button's, press: "Your share" opens there, or closes when it is open there.
pub fn toggle_your_share(at: YourShareAt, window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let Some(ui) = ui_of(w, cx) else { return };
    if ui.your_share == Some(at) {
        close_your_share(w, window, cx);
        return;
    }
    let back = match at {
        YourShareAt::Bar => ui.share_bar_focus.as_ref().map(|(_, arrow)| arrow.clone()),
        YourShareAt::Panel => ui.dock_share_focus.clone(),
    };
    open_your_share(at, back, window, cx);
}

/// Opens "Your share" at `at` while the window shares its screen; focus goes into it, and back to `back` when it
/// closes.
pub fn open_your_share(
    at: YourShareAt,
    back: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    let w = wid(window);
    let Some(ui) = ui_of(w, cx) else { return };
    if !ui.state.voice.share.screen {
        return;
    }
    let list = ui.share_window.is_none() && ui.your_share.is_none();
    // One of three at a time (connection statistics spec): the statistics and the soundboard's picker close, and the focus
    // they held does not go back to their buttons.
    super::stats::close_quiet(w, cx);
    crate::screens::soundboard::picker::close_quiet(w, cx);
    let Some(ui) = ui_of(w, cx) else { return };
    if ui.your_share_focus.is_none() {
        let (change, panel) = (cx.focus_handle().tab_stop(true), cx.focus_handle());
        let ui = ui_mut(w, cx);
        ui.your_share_focus = Some(change);
        ui.your_share_panel = Some(panel);
    }
    let ui = ui_mut(w, cx);
    ui.your_share = Some(at);
    ui.your_share_back = back;
    if let Some(focus) = ui.your_share_focus.clone() {
        window.defer(cx, move |window, cx| focus.focus(window, cx));
    }
    // A screen's (or the system's pick's) sound choices: the applications that play, read off the UI thread.
    if list {
        list_apps(w, cx);
    }
    window.refresh();
}

/// Reads the applications that play, for a screen share's pills.
fn list_apps(w: WindowId, cx: &mut App) {
    ui_mut(w, cx).your_share_apps = None;
    if !share_picker::apps::available(cx) {
        ui_mut(w, cx).your_share_apps = Some(Vec::new());
        return;
    }
    let list = share_picker::apps::lister(cx);
    cx.spawn(async move |cx| {
        let found = cx.background_executor().spawn(async move { list() }).await;
        cx.update(|cx| {
            if ui_of(w, cx).is_some_and(|u| u.your_share.is_some()) {
                ui_mut(w, cx).your_share_apps = Some(found);
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

/// Closes "Your share" without moving the focus (another of the three popovers is opening and takes it).
pub fn close_your_share_quiet(w: WindowId, cx: &mut App) {
    if ui_of(w, cx).is_none_or(|ui| ui.your_share.is_none()) {
        return;
    }
    let ui = ui_mut(w, cx);
    ui.your_share = None;
    ui.your_share_back = None;
    cx.refresh_windows();
}

/// Closes "Your share"; focus goes back to the control that opened it.
pub fn close_your_share(w: WindowId, window: &mut Window, cx: &mut App) {
    if ui_of(w, cx).is_none() {
        return;
    }
    let ui = ui_mut(w, cx);
    ui.your_share = None;
    if let Some(back) = ui.your_share_back.take() {
        window.defer(cx, move |window, cx| back.focus(window, cx));
    }
    window.refresh();
}

/// The share ended (or the call did): "Your share" goes, with what it read for this share. When it was open, the focus
/// it may hold is to go back: to the bar's label (Share again) where the arrow opened it, else to what opened it.
pub(super) fn ended(ui: &mut VoiceUi) -> Option<FocusHandle> {
    let back = ui.your_share_back.take();
    let refocus = match ui.your_share.take() {
        // The arrow and the tile's Add sound go with the share: the label, now Share, stays.
        Some(YourShareAt::Bar) => ui.share_bar_focus.as_ref().map(|(label, _)| label.clone()),
        Some(YourShareAt::Panel) => back,
        None => None,
    };
    ui.your_share_apps = None;
    ui.share_hover = false;
    ui.share_was_red = false;
    refocus
}

/// Moves the focus of window `w` to `focus` once the current update is over (the window may be the one updating).
pub(super) fn focus_later(w: WindowId, focus: FocusHandle, cx: &mut App) {
    cx.defer(move |cx| {
        if let Some(handle) = cx.windows().into_iter().find(|h| h.window_id() == w) {
            let _ = handle.update(cx, |_, window, cx| {
                // Only focus that was inside "Your share" (as last drawn), or nowhere, moves: focus elsewhere stays.
                let inside = ui_of(w, cx)
                    .and_then(|u| u.your_share_panel.clone())
                    .is_some_and(|p| p.contains_focused(window, cx));
                if inside || window.focused(cx).is_none() {
                    focus.focus(window, cx);
                }
            });
        }
    });
}

/// Stop sharing (the call bar's label, "Your share"'s button): the screen share stops at once, "Your share" closes,
/// and a toast says "Stopped sharing {name}".
pub fn stop_share(window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let Some(ui) = ui_of(w, cx) else { return };
    if !ui.state.voice.share.screen {
        return;
    }
    let Some(session) = ui.session.clone() else {
        return;
    };
    let (options, call) = (ui.share_options, ui.state.voice.call.call_id);
    let name = share_name_of(ui);
    // The arrow goes with the share: from the bar, focus goes back to the label part, which becomes Share.
    let back = match ui.your_share {
        Some(YourShareAt::Bar) => ui.share_bar_focus.as_ref().map(|(label, _)| label.clone()),
        _ => ui.your_share_back.clone(),
    };
    if ui.your_share.is_some() {
        ui_mut(w, cx).your_share_back = back;
        close_your_share(w, window, cx);
    }
    ui_mut(w, cx).share_hover = false;
    session.share(ShareKind::Screen, false, options, call);
    dilla_desktop_ui::components::toast::show_toast_in(
        Some(w),
        tf("callStage.share.stoppedName", &[("name", &name)]),
        cx,
    );
    window.refresh();
}

/// "Change": "Your share" closes and the share dialog opens over the running share, which goes on until a new source
/// is shared (a Cancel leaves it as it was).
pub fn change_share(window: &mut Window, cx: &mut App) {
    let w = wid(window);
    let Some(options) = ui_of(w, cx).map(|u| u.share_options) else {
        return;
    };
    // The focus is the dialog's as it opens (not the opener's, which a later move would give it back to), and goes back
    // to the opener when the dialog closes ([`share_dialog_closed`]).
    let back = ui_mut(w, cx).your_share_back.take();
    close_your_share(w, window, cx);
    if share_picker::open(options, window, cx) {
        ui_mut(w, cx).share_dialog_back = back;
    }
}

/// The share dialog of window `w` closed (Cancel, or a share): when "Your share"'s Change opened it, the focus goes
/// back to the control that opened "Your share".
pub fn share_dialog_closed(w: WindowId, cx: &mut App) {
    let Some(back) = ui_of(w, cx).and_then(|u| u.share_dialog_back.clone()) else {
        return;
    };
    ui_mut(w, cx).share_dialog_back = None;
    cx.defer(move |cx| {
        if let Some(handle) = cx.windows().into_iter().find(|h| h.window_id() == w) {
            let _ = handle.update(cx, |_, window, cx| back.focus(window, cx));
        }
    });
}

/// A quality change in "Your share": the running share goes on at it at once (the same source), and it is remembered.
pub fn set_share_quality(w: WindowId, options: ShareOptions, cx: &mut App) {
    let Some(ui) = ui_of(w, cx) else { return };
    let (session, call, sharing) = (
        ui.session.clone(),
        ui.state.voice.call.call_id,
        ui.state.voice.share.screen,
    );
    ui_mut(w, cx).share_options = options;
    if sharing && let (Some(s), Some(call)) = (session, call) {
        // The own preview's badge follows the change (share quality badge Task 1).
        s.feed().set_own_setting(options);
        s.quality(options, call);
    }
    cx.refresh_windows();
}

/// The sound pills "Your share" offers for the running share, and which is chosen: a window its own sound and No
/// sound; a screen (or the system's pick) No sound, All apps where it exists, then each application that plays.
pub fn your_share_sounds(w: WindowId, cx: &App) -> (Vec<Sound>, usize) {
    let Some(ui) = ui_of(w, cx) else {
        return (Vec::new(), 0);
    };
    let caps = share_picker::caps(cx);
    let (offered, current) = if ui.share_window.is_some() {
        let offered = if caps.own {
            vec![Sound::Own, Sound::Off]
        } else {
            vec![Sound::Off]
        };
        let current = match &ui.share_sound {
            ShareSound::Person(None) => Sound::Off,
            _ if caps.own => Sound::Own,
            _ => Sound::Off,
        };
        (offered, current)
    } else {
        let current = match &ui.share_sound {
            ShareSound::Person(Some(app)) if app.is_all_but_own() => Sound::AllApps,
            ShareSound::Person(Some(app)) => Sound::App(app.clone()),
            _ => Sound::Off,
        };
        let mut offered = vec![Sound::Off];
        if caps.all {
            offered.push(Sound::AllApps);
        }
        offered.extend(ui.your_share_apps.iter().flatten().cloned().map(Sound::App));
        // The chosen application stays offered after it stopped playing.
        if !offered.contains(&current) {
            offered.push(current.clone());
        }
        (offered, current)
    };
    let at = offered.iter().position(|s| *s == current).unwrap_or(0);
    (offered, at)
}

/// A shared window whose sound this system cannot share: "Your share" says so under its one pill, No sound (the share
/// dialog's note, "This system can't share an app's sound").
pub fn sound_unsupported(w: WindowId, cx: &App) -> bool {
    ui_of(w, cx).is_some_and(|u| u.share_window.is_some()) && !share_picker::caps(cx).own
}

/// A press on one of "Your share"'s pills: the running share carries that sound at once. The window's own sound, after
/// it was switched off, is looked up again.
pub fn choose_share_sound(w: WindowId, sound: Sound, cx: &mut App) {
    let Some(ui) = ui_of(w, cx) else { return };
    if !your_share_sounds(w, cx).0.contains(&sound) {
        return;
    }
    match sound {
        Sound::Own => {
            if !matches!(ui.share_sound, ShareSound::Person(_)) {
                return;
            }
            let (Some(source), Some(find)) = (
                ui.share_window.clone(),
                share_picker::apps::window_sound(cx),
            ) else {
                return;
            };
            let seq = ui.share_seq;
            ui_mut(w, cx).share_sound = ShareSound::Unset;
            super::look_up_window_sound(w, seq, source, find, true, cx);
        }
        other => set_share_app(w, other.chosen().flatten(), cx),
    }
    cx.refresh_windows();
}

/// The newest frame of the own screen share, as the stage built it.
/// A test's prebuilt frame stands in while there is no media session, as on the stage (`voice-sim share`).
fn own_screen(ui: &VoiceUi) -> Option<Arc<RenderImage>> {
    let device = own_device(&ui.state)?.hex();
    let key = StreamKey {
        device,
        kind: ShareKind::Screen,
    };
    let built = ui.images.get(&key).map(|(_, image)| image.clone());
    #[cfg(feature = "test-hooks")]
    let built = built.or_else(|| ui.test_frame(&key));
    built
}

/// The thumbnail's picture of the own screen share: the window's video layer draws it, in its late pass over this
/// popover (fix round 3: the popover is drawn in a cached panel, and a frame redraws the layer alone), with the call's
/// check of what may be shown. Without a layer it is drawn in place.
fn own_thumb(ui: &VoiceUi) -> Option<AnyElement> {
    let image = own_screen(ui)?;
    let key = StreamKey {
        device: own_device(&ui.state)?.hex(),
        kind: ShareKind::Screen,
    };
    let make: super::layer::MakePicture = std::rc::Rc::new(|image, _: &App| {
        dilla_desktop_ui::picture::rounded_picture(
            ImageSource::Render(image),
            radius::MD,
            px(m::THUMB_EDGE),
            gpui::ObjectFit::Contain,
        )
        .into_any_element()
    });
    Some(
        super::layer::slot(key, ui.state.voice.call.channel, image, make)
            .late(super::layer::late::YOUR_SHARE)
            .into_any_element(),
    )
}

/// "Your share" of window `w` when it is open at `at`, hung from `anchor` (the control that opened it, as last drawn).
pub(super) fn popover(
    w: WindowId,
    at: YourShareAt,
    anchor: Option<gpui::Bounds<gpui::Pixels>>,
    viewport_w: gpui::Pixels,
    cx: &App,
) -> Option<AnyElement> {
    let ui = ui_of(w, cx)?;
    if ui.your_share != Some(at)
        || !ui.state.voice.share.screen
        || ui.state.voice.call.phase != CallPhase::In
    {
        return None;
    }
    let anchor = anchor?;
    let o = ui.share_options;
    let name = share_name_of(ui);
    // A share the system picked has no name: the heading reads "Your screen", not the running text's "your screen".
    let shown_name = ui
        .share_name
        .as_ref()
        .map(|n| n.to_string())
        .unwrap_or_else(|| t("callStage.screenYours").to_owned());
    let window_share = ui.share_window.is_some();
    // The instance's share cap (the call's `CallStarted::max_share_bitrate_bps`): what is sent stays under it.
    let (mbps, heavy) = o.estimate(share_cap_of(ui));
    let estimate = tf(
        if heavy {
            "callStage.share.estimateHeavy"
        } else {
            "callStage.share.estimate"
        },
        &[("mbps", &mbps)],
    );
    // share-stop.html: "About 4 Mb/s up. Changes apply at once." on one line.
    let estimate = tf("callStage.share.estimateAtOnce", &[("estimate", &estimate)]);
    let unsupported = sound_unsupported(w, cx);
    let (sounds, chosen) = your_share_sounds(w, cx);
    let pills: Vec<_> = sounds
        .iter()
        .map(|s| share_picker::sound_pill(s, &name))
        .collect();
    let resolutions: Vec<(&str, &str)> = ShareResolution::ALL
        .iter()
        .map(|r| {
            (
                r.name(),
                if *r == ShareResolution::Source {
                    t("callStage.share.source")
                } else {
                    r.name()
                },
            )
        })
        .collect();
    // "15 fps", "30 fps", "60 fps".
    let rate_names: Vec<String> = FRAME_RATES
        .iter()
        .map(|r| tf("callStage.share.fps", &[("fps", r)]))
        .collect();
    let rates: Vec<(&str, &str)> = FRAME_RATES
        .iter()
        .zip(&rate_names)
        .map(|(r, name)| (*r, name.as_str()))
        .collect();
    let heading = |key: &'static str| {
        line(t(key).to_uppercase(), text::MICRO, 14.0, color::FG_3).weight(font::WEIGHT_LABEL)
    };
    let thumb = div()
        .debug_selector(|| "voice-share-thumb".to_owned())
        .relative()
        .w_full()
        .aspect_ratio(m::THUMB_RATIO)
        .border_1()
        .border_color(color::HAIRLINE_2)
        .rounded(radius::MD)
        .bg(color::BG_2)
        .overflow_hidden()
        .children(own_thumb(ui))
        // Over the thumbnail, which the window's video layer draws in its late pass over this popover (fix round 3).
        .child(super::layer::overlay_at(
            div()
                .absolute()
                .left(px(m::TAG_INSET))
                .top(px(m::TAG_INSET))
                .child(live_tag()),
            super::layer::active(w, cx),
            super::layer::late::YOUR_SHARE,
        ))
        // Share quality badge Task 3, fix round 1: who watches the own share, over the thumbnail's top right.
        .children(super::own_watch_pill(w, 2, cx).map(|pill| {
            super::layer::overlay_at(
                pill,
                super::layer::active(w, cx),
                super::layer::late::YOUR_SHARE,
            )
        }));
    let focus = ui.your_share_focus.clone();
    let change = div()
        .id("voice-share-change-b")
        .debug_selector(|| "voice-share-change".to_owned())
        .a11y(Role::Button, t("callStage.share.change"))
        .when_some(focus, |d, f| d.track_focus(&f))
        .tab_stop(true)
        .flex_none()
        .rounded(radius::SM)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_click(|_, window, cx| change_share(window, cx))
        .child(line(
            t("callStage.share.change"),
            text::BTN,
            line_height(text::BTN, 1.3),
            color::ACCENT,
        ));
    let name_row = div()
        .flex()
        .items_center()
        .gap(px(m::NAME_GAP))
        .child(
            Icon::new(if window_share {
                IconName::AppWindow
            } else {
                IconName::Monitor
            })
            .size(px(m::NAME_GLYPH))
            .color(color::FG_3),
        )
        .child(
            div().flex_1().min_w_0().child(
                line(shown_name, text::UI, line_height(text::UI, 1.3), color::FG)
                    .weight(font::WEIGHT_LABEL)
                    .ellipsis(),
            ),
        )
        .child(change);
    let sound = div()
        .debug_selector(|| "voice-share-sound".to_owned())
        .flex()
        .flex_col()
        .gap(px(m::SECTION_GAP))
        .child(
            SoundPills::new("voice-share-sound-pills", pills, chosen)
                .label(t("callStage.share.soundLabel"))
                .on_change(move |i, _, cx| {
                    if let Some(s) = sounds.get(i) {
                        choose_share_sound(w, s.clone(), cx);
                    }
                }),
        )
        .when(unsupported, |d| {
            d.child(
                div()
                    .debug_selector(|| "voice-share-sound-unsupported".to_owned())
                    .child(line(
                        t("callStage.share.soundUnsupported"),
                        text::META,
                        line_height(text::META, 1.4),
                        color::FG_3,
                    )),
            )
        });
    let quality = div()
        .flex()
        .flex_col()
        .gap(px(m::SECTION_GAP))
        .child(heading("callStage.share.yoursQuality"))
        .child(
            div()
                .debug_selector(|| "voice-share-resolution".to_owned())
                .child(
                    Segmented::new("voice-share-resolution", &resolutions, o.resolution.name())
                        .label(t("callStage.share.resolution"))
                        // share-stop.html: 28px segments stretched across the row.
                        .tall(true)
                        .stretch(true)
                        .on_change(move |v, _, cx| {
                            if let Some(resolution) = ShareResolution::from_name(v) {
                                set_share_quality(w, ShareOptions { resolution, ..o }, cx);
                            }
                        }),
                ),
        )
        .child(
            div().debug_selector(|| "voice-share-fps".to_owned()).child(
                Segmented::new("voice-share-fps", &rates, o.fps.to_string())
                    .label(t("callStage.share.frameRate"))
                    .tall(true)
                    .stretch(true)
                    .on_change(move |v, _, cx| {
                        if let Ok(fps) = v.parse() {
                            set_share_quality(w, ShareOptions { fps, ..o }, cx);
                        }
                    }),
            ),
        )
        .child(
            div()
                .debug_selector(|| "voice-share-estimate".to_owned())
                .child(line(
                    estimate,
                    text::META,
                    line_height(text::META, 1.4),
                    if heavy { color::WARN } else { color::FG_3 },
                )),
        );
    let stop = div()
        .id("voice-share-stop-all-b")
        .debug_selector(|| "voice-share-stop-all".to_owned())
        .a11y(Role::Button, t("callStage.bar.stopShare"))
        .tab_stop(true)
        .h(px(m::STOP_H))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(m::STOP_GAP))
        .rounded(radius::MD)
        .bg(color::DANGER_SOFT)
        .cursor_pointer()
        .focus_visible(|s| s.shadow(focus_ring()))
        .on_click(|_, window, cx| stop_share(window, cx))
        .child(
            Icon::new(IconName::X)
                .size(px(m::STOP_GLYPH))
                .color(color::DANGER),
        )
        .child(
            line(
                t("callStage.bar.stopShare"),
                text::UI,
                line_height(text::UI, 1.3),
                color::DANGER,
            )
            .weight(font::WEIGHT_LABEL),
        );
    let panel = div()
        .id("voice-share-menu")
        .debug_selector(|| "voice-share-menu".to_owned())
        .modal_dialog(t("callStage.share.yours"))
        .when_some(ui.your_share_panel.clone(), |d, p| d.track_focus(&p))
        .occlude()
        .w(px(m::W))
        .p(px(m::PAD))
        .flex()
        .flex_col()
        .gap(px(m::GAP))
        .bg(color::SURFACE)
        .border_1()
        .border_color(color::CONTROL_EDGE_FIELD)
        .rounded(radius::XL)
        .shadow(css_shadow(
            gpui::hsla(0.0, 0.0, 0.0, m::SHADOW_ALPHA),
            m::SHADOW_Y,
            m::SHADOW_BLUR,
        ))
        .on_key_down(move |e, window, cx| {
            if e.keystroke.key == "escape" && !e.keystroke.modifiers.modified() {
                cx.stop_propagation();
                close_your_share(w, window, cx);
            }
        })
        // A press outside closes it; one on the control that opened it is that control's own toggle, and one on the tile's
        // Add sound opens it where it is (no close and open again).
        .on_mouse_down_out(move |e, window, cx| {
            let add_sound = ui_of(w, cx).and_then(|u| u.add_sound_at);
            if !anchor.contains(&e.position) && !add_sound.is_some_and(|b| b.contains(&e.position))
            {
                close_your_share(w, window, cx);
            }
        })
        .child(thumb)
        .child(name_row)
        .child(sound)
        .child(quality)
        .child(stop)
        // Seasonal effects: the panel is over the snow (and the call's pictures), at its deferred priority.
        .child(dilla_desktop_ui::ledge::occluder(1));
    let corner = share_panel_corner(anchor, viewport_w, px(m::W));
    Some(
        deferred(
            anchored()
                .anchor(gpui::Anchor::BottomRight)
                .position(corner)
                .snap_to_window_with_margin(px(SHARE_PANEL_EDGE))
                .child(panel),
        )
        .with_priority(1)
        .into_any_element(),
    )
}
