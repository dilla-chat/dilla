//! The call's video on the stage (smooth video Task 2): the repaint loop a frame wakes, and the images a stage draws.
//!
//! A new frame repaints only the view that draws the video: the loop notifies that view's entity (the shell's stage part,
//! `screens::shell_parts`), at most once per draw. The shell's cached panels (the sidebar, the conversation) are not
//! re-rendered for it. Images are built by the window's [`FrameFeed`] off the UI thread, and only while a stage draws.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::calls::CallPhase;
use dilla_media::StreamKey;
use gpui::{App, RenderImage, Window, WindowId};

use super::frames::FrameFeed;
use super::layer;
use super::{
    Tick, VoiceAreas, afk, afk_speech, measure_rate, stage_videos, ui_mut, ui_of, video_tick, wid,
};

/// How long after a stage last drew video its frames are still built: a window that moved on to a text channel stops
/// building them (fix round 1, I3). Well over a display frame, so a draw already asked for never misses its frame.
pub(super) const VIDEO_IDLE: Duration = Duration::from_millis(250);

/// Repaints `window`'s video when a new frame's image lands (woken by the frame, no poll) while video is drawn
/// ([`video_tick`]), for as long as its call is live and the window is open; then the loop ends and the images leave the
/// atlas. The repaint notifies the view that drew the video ([`refresh_images`]), not the window: gpui draws it once per
/// display frame however many frames landed, and cached views elsewhere stay as they are. While this device speaks, the
/// loop also wakes every [`afk::EVERY`] for Task 10's speech report ([`afk_speech`]); a change of its speaking wakes it
/// through the state sync.
pub(super) fn repaint_on_video(window: WindowId, cx: &mut App) {
    cx.default_global::<VoiceAreas>().loops += 1;
    cx.spawn(async move |cx| {
        loop {
            let Some((feed, wake, speaking)) = cx.update(|cx| {
                ui_of(window, cx)
                    .map(|ui| (ui.feed(), ui.wake.clone(), afk::own_speaking(&ui.state)))
            }) else {
                break;
            };
            let timer = speaking.then(|| cx.background_executor().timer(afk::EVERY));
            tokio::select! {
                biased;
                () = wake.notified() => {}
                () = async {
                    match &feed {
                        Some(f) => f.notified().await,
                        None => std::future::pending().await,
                    }
                } => {}
                () = async {
                    match timer {
                        Some(t) => t.await,
                        None => std::future::pending().await,
                    }
                } => {}
            }
            let tick = cx.update(|cx| {
                let open = cx.windows().iter().any(|w| w.window_id() == window);
                let Some(ui) = ui_of(window, cx) else {
                    return Tick::Stop;
                };
                if !open || ui.state.voice.call.phase == CallPhase::Idle {
                    ui_mut(window, cx).repainting = false;
                    return Tick::Stop;
                }
                match ui.feed() {
                    Some(f) => video_tick(f.seq(), ui.video_seq, ui.video_drawn),
                    None => Tick::Wait,
                }
            });
            if !matches!(tick, Tick::Stop) {
                cx.update(|cx| afk_speech(window, cx));
            }
            match tick {
                Tick::Stop => {
                    cx.update(|cx| let_go(window, cx));
                    break;
                }
                Tick::Wait => cx.update(|cx| idle(window, cx)),
                Tick::Repaint(seq) => cx.update(|cx| {
                    // A window with a video layer that draws the pictures (fix round 2): the frame redraws the layer
                    // alone; the stage draws again only when a stream came or went (its facts) or a picture is out of the
                    // layer's reach. A layer that is not drawn (another screen than the shell) is redrawn by nothing.
                    if layer::hidden(window, cx) {
                        ui_mut(window, cx).video_drawn = false;
                        return;
                    }
                    let layered = layer::drawing(window, cx);
                    let stale =
                        layered.is_some() && facts_now(window, cx) != layer::facts(window, cx);
                    let ui = ui_mut(window, cx);
                    ui.video_seq = seq;
                    // The draw sets it again while it still shows video; a window that moved on stops repainting.
                    ui.video_drawn = false;
                    if let Some((layer, unlayered)) = layered {
                        let views: Vec<gpui::EntityId> = if unlayered || stale {
                            ui.video_views.drain().collect()
                        } else {
                            Vec::new()
                        };
                        cx.notify(layer);
                        for view in views {
                            cx.notify(view);
                        }
                        return;
                    }
                    // The draws add their views again while they still show video.
                    let views: Vec<gpui::EntityId> = ui.video_views.drain().collect();
                    if views.is_empty()
                        && let Some(handle) =
                            cx.windows().into_iter().find(|w| w.window_id() == window)
                    {
                        let _ = handle.update(cx, |root, _, cx| cx.notify(root.entity_id()));
                    }
                    for view in views {
                        cx.notify(view);
                    }
                }),
            }
        }
        cx.update(|cx| {
            let a = cx.default_global::<VoiceAreas>();
            a.loops = a.loops.saturating_sub(1);
        });
    })
    .detach();
}

/// No stage drew video for [`VIDEO_IDLE`]: the feed stops building frames until one draws again.
fn idle(window: WindowId, cx: &mut App) {
    let Some(ui) = ui_of(window, cx) else {
        return;
    };
    let quiet = ui.video_draw_at.is_none_or(|at| at.elapsed() >= VIDEO_IDLE);
    if !ui.video_drawn
        && quiet
        && let Some(feed) = ui.feed()
    {
        feed.set_wanted(false);
    }
}

/// The call ended (or its window closed): its images leave the atlas, and its frames are no longer built.
fn let_go(window: WindowId, cx: &mut App) {
    let Some(ui) = cx
        .try_global::<VoiceAreas>()
        .and_then(|a| a.windows.get(&window))
    else {
        return;
    };
    if let Some(feed) = ui.feed() {
        feed.set_wanted(false);
    }
    let ui = ui_mut(window, cx);
    ui.video_views.clear();
    let images: Vec<Arc<RenderImage>> = ui.images.drain().map(|(_, (_, i))| i).collect();
    for image in images {
        cx.drop_image(image, None);
    }
}

/// The newest frames' images (the remote streams' and this device's own, [`stage_videos`]), built off the UI thread by
/// the window's feed ([`FrameFeed`]): a draw only takes each stream's newest image and copies no pixels. Drawing them
/// asks the feed to keep building ([`FrameFeed::set_wanted`]) and makes the drawing view one that a frame notifies. A
/// replaced or ended stream's image leaves the GPU atlas (`drop_image`): without that every frame would stay there. A
/// share that stops takes its own tile's picture with it.
pub(super) fn refresh_images(
    window: &mut Window,
    cx: &mut App,
) -> HashMap<StreamKey, Arc<RenderImage>> {
    refresh(window, cx, false)
}

/// The newest frames' images for the window's video layer ([`super::layer`]): as [`refresh_images`], but the layer is
/// what a frame notifies (the window's layer state names it), not the view drawing.
pub(super) fn layer_images(
    window: &mut Window,
    cx: &mut App,
) -> HashMap<StreamKey, Arc<RenderImage>> {
    refresh(window, cx, true)
}

/// The streams a stage shows a picture of: one that comes or goes redraws the stage (its tile gains or loses its
/// picture). Their stats are drawn by the video layer with the pictures ([`super::layer`]).
pub(super) fn facts_now(window: WindowId, cx: &App) -> Vec<StreamKey> {
    let Some(ui) = ui_of(window, cx) else {
        return Vec::new();
    };
    let fed = ui.feed().map(|f| f.images()).unwrap_or_default();
    let (videos, _) = stage_videos(&ui.state, fed.remote, fed.local);
    let mut keys: Vec<StreamKey> = videos.into_keys().collect();
    keys.sort();
    keys
}

fn refresh(
    window: &mut Window,
    cx: &mut App,
    for_layer: bool,
) -> HashMap<StreamKey, Arc<RenderImage>> {
    let w = wid(window);
    let Some(ui) = ui_of(w, cx) else {
        return HashMap::new();
    };
    let feed: Option<Arc<FrameFeed>> = ui.feed();
    if let Some(f) = &feed {
        f.set_wanted(true);
    }
    let fed = feed.map(|f| f.images()).unwrap_or_default();
    let (videos, mirrored) = stage_videos(&ui.state, fed.remote, fed.local);
    let mut stale: Vec<Arc<RenderImage>> = Vec::new();
    let view = window.current_view();
    let ui = ui_mut(w, cx);
    let now = Instant::now();
    // Video was drawn: the repaint loop goes on repainting this view for new frames ([`video_tick`]).
    ui.video_drawn = true;
    ui.video_draw_at = Some(now);
    if !for_layer {
        ui.video_views.insert(view);
    }
    #[cfg(feature = "test-hooks")]
    {
        ui.video_draws += 1;
    }
    ui.rates.retain(|k, _| videos.contains_key(k));
    for (k, f) in &videos {
        let rate = ui.rates.entry(k.clone()).or_insert((now, f.frames, 0));
        measure_rate(rate, f.frames, now);
    }
    ui.heights = videos
        .iter()
        .filter(|(k, _)| Some(*k) != mirrored.as_ref())
        // The stream's own height, what its stat says (a self-view frame is the sent frame at its own size).
        .map(|(k, f)| (k.clone(), f.stream_height))
        .collect();
    ui.images.retain(|k, (_, image)| {
        let keep = videos.contains_key(k);
        if !keep {
            stale.push(image.clone());
        }
        keep
    });
    for (k, f) in videos {
        if ui
            .images
            .get(&k)
            .is_some_and(|(_, i)| Arc::ptr_eq(i, &f.image))
        {
            continue;
        }
        if let Some((_, old)) = ui.images.insert(k, (f.frames, f.image)) {
            stale.push(old);
        }
    }
    let images = ui.images.iter().map(|(k, (_, i))| (k.clone(), i.clone()));
    // A test's prebuilt frames ([`super::VoiceUi::put_test_frame`]), drawn while there is no media session.
    #[cfg(feature = "test-hooks")]
    let images = images.chain(if ui.session.is_none() {
        ui.test_frames.clone()
    } else {
        HashMap::new()
    });
    let out: HashMap<StreamKey, Arc<RenderImage>> = images.collect();
    for image in stale {
        cx.drop_image(image, Some(window));
    }
    if !for_layer {
        let facts = facts_now(w, cx);
        layer::set_facts(w, facts, cx);
    }
    out
}
