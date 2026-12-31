//! Area **attachments** (Task 12): the attachment tray, cards, the image grid, the lightbox, the media player and the GIF picker.
//!
//! The hooks below are where `crate::slots` draws this area inside another area's view; their signatures are Task 1's.
//! The state and the work are in [`ui`]; decoding and playback in [`media`]; the components in
//! `dilla_desktop_ui::components::attachments`. The overlays (the lightbox, the GIF picker, the drop overlay) are drawn
//! from [`composer_buttons`], which every open conversation draws, as deferred elements over the window.

pub mod file_menu;
pub mod keys;
pub mod media;
pub mod ui;
pub mod video;

/// Whether an image or a video is shown full screen in `window` (the lightbox, or a video's full-screen view): the snow
/// draws nothing then, it is always on top.
pub fn viewer_open(window: gpui::WindowId, cx: &gpui::App) -> bool {
    cx.try_global::<ui::AttachmentsUi>().is_some_and(|u| {
        u.lightbox.as_ref().is_some_and(|l| l.owner == window)
            || u.fullscreen.as_ref().is_some_and(|f| f.owner == window)
    })
}

use std::rc::Rc;

use dilla_client::features::attachments::{
    ATTACHMENT_CAP, AttachmentKind, GIF_AUTOPLAY_MAX, MAX_ATTACHMENTS, attachment_kind, safe_name,
};
use dilla_client::features::gifs::{GifScope, gif_scope};
use dilla_client::state::messages::{FileState, Gone};
use dilla_client::state::{
    TimelineItem,
    attachments::{TrayItem, TrayPhase},
};
use dilla_desktop_ui::components::attachments::card::{
    self, FILE_W, GIF_W, IMAGE_W, STATE_GAP, file_card, file_card_height, image_tile, state_line,
    state_line_height, tile_height, too_large_image,
};
use dilla_desktop_ui::components::attachments::player::{MediaCardProps, PlayerState, media_card};
use dilla_desktop_ui::components::attachments::tray::{NotCleaned, Preview, Step, TrayEntry};
use dilla_desktop_ui::components::attachments::video::{
    MenuView, PipMode, VideoView, video_fullscreen, video_pip_window,
};
use dilla_desktop_ui::components::attachments::{
    OnClick, drop_overlay, gif_picker, lightbox, removed, tray as tray_view,
};
use dilla_desktop_ui::tokens::{color, layout, radius, text};
use dilla_desktop_ui::{Icon, IconName};
use gpui::{
    AnyElement, App, AppContext, ExternalPaths, Focusable, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred,
    div, point, px,
};

use crate::screens::messages::anew::shown_message;
use crate::screens::messages::row_menu::Run;
use crate::slots::{Extra, SlotCx};
use crate::strings::{t, tf};
use file_menu::{FileActions, Picture};
use ui::{CardKey, CardStatus, ImageKey, Player, Slot, TrayPreview};

/// The area's sizes, logical px, named after the packages/ui CSS they come from (R21: no literal `px(..)` in screens).
mod m {
    /// Composer.css `.d-composer__tool`: 26x24, 2px apart, the 14px glyph; the GIF tool's 6px side padding.
    pub const TOOL_H: f32 = 24.0;
    pub const TOOL_W: f32 = 26.0;
    pub const TOOL_GAP: f32 = 2.0;
    pub const TOOL_GLYPH: f32 = 14.0;
    pub const GIF_PAD_X: f32 = 6.0;
    /// The GIF-in-a-DM notice: 12px in, 8px between its rows and its buttons.
    pub const NOTICE_PAD: f32 = 12.0;
    pub const NOTICE_GAP: f32 = 8.0;
    /// The GIF picker sits 8px over the composer.
    pub const PICKER_LIFT: f32 = 8.0;
    /// GifPicker.css search field: 30px tall, 10px in.
    pub const SEARCH_H: f32 = 30.0;
    pub const SEARCH_PAD_X: f32 = 10.0;
}

fn click(f: impl Fn(&mut Window, &mut App) + 'static) -> OnClick {
    Rc::new(move |_, w, cx| f(w, cx))
}

fn pressed(run: Run) -> OnClick {
    click(move |w, cx| run(w, cx))
}

/// One card and its box.
struct Card {
    element: Box<dyn FnOnce(f32) -> AnyElement>,
    width: f32,
    /// Its own height; `None` for a file card, which stretches to its line (`height: 100%` in a wrapping flex row).
    height: Option<f32>,
}

/// Lays `cards` out as app.css `.dw-attachments` does (a wrapping row, `--row-gap` both ways: `gap`, the window's
/// density) in `width`: answers the lines' elements and the total height.
fn wrap(cards: Vec<Card>, width: f32, gap: f32) -> (AnyElement, f32) {
    let mut lines: Vec<Vec<Card>> = Vec::new();
    let mut used = 0.0;
    for c in cards {
        let fits = lines
            .last()
            .is_some_and(|l| !l.is_empty() && used + gap + c.width <= width);
        if fits {
            used += gap + c.width;
            lines.last_mut().expect("a line").push(c);
        } else {
            used = c.width;
            lines.push(vec![c]);
        }
    }
    let mut total = 0.0;
    let mut column = div().flex().flex_col().gap(px(gap));
    for (i, line) in lines.into_iter().enumerate() {
        let h = line
            .iter()
            .map(|c| c.height.unwrap_or_else(file_card_height))
            .fold(0.0, f32::max);
        total += h + if i > 0 { gap } else { 0.0 };
        column = column.child(
            div()
                .flex()
                .gap(px(gap))
                .h(px(h))
                .children(line.into_iter().map(|c| (c.element)(h))),
        );
    }
    (column.into_any_element(), total)
}

/// Why a file did not open or was not saved, in words: never the code. The host's own answer that it has no such file
/// (`E_ATTACHMENT_MISSING`) is the one failure that another try does not mend.
pub(crate) fn file_failure(code: &str) -> &'static str {
    match code {
        "E_ATTACHMENT_MISSING" => t("shell.attachment.gone"),
        "E_SAVE" => t("shell.attachment.notSaved"),
        _ => t("shell.attachment.failed"),
    }
}

/// A card's state line, and whether it is a failure: too large to open, opening, or why an open stopped. A file
/// of a shared row is referenced, not copied (Part C wave 4): once it is past the server's retention the open stops with
/// `E_ATTACHMENT_MISSING` and the card says so here; the row itself still shows.
pub(crate) fn card_state_text(
    status: Option<&CardStatus>,
    too_large: bool,
    shared: bool,
) -> Option<(String, bool)> {
    match (status, too_large) {
        (_, true) => Some((t("shell.attachment.tooLarge").to_owned(), false)),
        // Expected, not a fault: the file of a shared row outlived its retention. Muted, and no code on screen.
        (Some(CardStatus::Failed(code)), _) if shared && code == "E_ATTACHMENT_MISSING" => {
            Some((t("history.attachmentExpired").to_owned(), false))
        }
        (Some(CardStatus::Loading), _) => Some((t("shell.attachment.opening").to_owned(), false)),
        (Some(CardStatus::Failed(code)), _) => Some((file_failure(code).to_owned(), true)),
        (None, false) => None,
    }
}

/// A card with its state line under it.
fn with_state(element: AnyElement, width: f32, height: f32, state: Option<(String, bool)>) -> Card {
    match state {
        None => Card {
            element: Box::new(move |_| element),
            width,
            height: Some(height),
        },
        Some((text_, failed)) => Card {
            element: Box::new(move |_| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(STATE_GAP))
                    .child(element)
                    .child(state_line(text_, failed))
                    .into_any_element()
            }),
            width,
            height: Some(height + STATE_GAP + state_line_height()),
        },
    }
}

/// Measures, as the GIF card `key` paints, whether at least half of it is visible in its scroll viewport (the content
/// mask it paints under: the timeline's list and the window), as the web's IntersectionObserver at 0.5 did; a change
/// asks for one more frame, which plays or stills the GIF. A card drawn playing (`plays`) that paints at least half
/// visible keeps its decode for this frame ([`ui::gif_seen`]); the frame's end ([`gifs_frame_end`]) drops `window`'s
/// sighting of the others. Both are per window: a card stays visible and keeps its decode while any window shows it.
fn gif_visibility(key: CardKey, window_id: gpui::WindowId, plays: bool) -> gpui::Canvas<()> {
    gpui::canvas(
        move |bounds, window, cx| {
            let seen = bounds.intersect(&window.content_mask().bounds);
            let area =
                |b: gpui::Bounds<gpui::Pixels>| f32::from(b.size.width) * f32::from(b.size.height);
            let half = area(bounds) > 0.0 && 2.0 * area(seen) >= area(bounds);
            if ui::set_gif_visible(key, window_id, half, cx) {
                window.request_animation_frame();
            }
            if half && plays {
                ui::gif_seen(ui::whole_of(key), window_id, cx);
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Copilot on #286: an image card asks for its sharp picture ([`ui::card_drawn`]) only as it paints at least partly
/// inside the log's visible area, never for a row built but scrolled away; the box it is made for is the card's picture
/// box in this window's device pixels.
fn sharp_in_view(
    thumb: ImageKey,
    mime: String,
    size: u64,
    client: Rc<dilla_client::Client>,
) -> gpui::Canvas<()> {
    gpui::canvas(
        move |bounds, window, cx| {
            let seen = bounds.intersect(&window.content_mask().bounds);
            if seen.size.width <= gpui::Pixels::ZERO || seen.size.height <= gpui::Pixels::ZERO {
                return;
            }
            let (bw, bh) = card::picture_box(IMAGE_W);
            let scale = window.scale_factor();
            let target = ((bw * scale).ceil() as u32, (bh * scale).ceil() as u32);
            ui::card_drawn(
                thumb,
                (&mime, size),
                target,
                move || {
                    client
                        .attachments()
                        .open_for_card(thumb.channel, thumb.seq, thumb.index)
                },
                cx,
            );
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
}

/// Placed after `window`'s message log, so it paints after every row: the playing GIFs of `window` that no card saw
/// this frame let go of their decodes ([`ui::gifs_frame_done`]). It draws nothing.
pub fn gifs_frame_end(window_id: gpui::WindowId) -> gpui::Canvas<()> {
    gpui::canvas(
        move |_, _, cx| ui::gifs_frame_done(window_id, cx),
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

/// A message's attachment cards and image grid (`slots::message_extras`, after the reply chip).
pub fn attachment_cards(
    item: &TimelineItem,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> Option<Extra> {
    if item.attachments.is_empty() {
        return None;
    }
    let channel = ctx.channel?;
    let live = ctx.client.is_some();
    // Review M2: what this window's client opened, never another account's of the same channel.
    let owner = ctx.client.as_deref().map_or(0, ui::owner_of);
    let seq = item.seq;
    let images: Vec<(u32, String, u64)> = item
        .attachments
        .iter()
        .filter(|a| {
            a.state == FileState::Present
                && attachment_kind(&a.mime) == AttachmentKind::Image
                && a.size <= ATTACHMENT_CAP
        })
        .map(|a| {
            (
                a.index,
                safe_name(&a.name, t("shell.attachment.unnamed")),
                a.size,
            )
        })
        .collect();
    // A drawn fixture's whole pictures of this message's images, by index (empty with a client): shared, not copied, on
    // each render (review IJ m4).
    let fixture_pictures: FixturePictures = std::rc::Rc::new(if live {
        Vec::new()
    } else {
        item.attachments
            .iter()
            .filter_map(|a| {
                ctx.state
                    .attachments
                    .fixture_pictures
                    .get(&(a.name.clone(), a.size))
                    .map(|b| (a.index, b.clone()))
            })
            .collect()
    });
    let mut cards = Vec::new();
    let row = Rc::new(item.clone());
    for a in &item.attachments {
        if a.state != FileState::Present {
            // The places after the cards say it. What may be shown yet keeps what this device has of it.
            if let Some(seq) = seq.filter(|_| a.state != FileState::Waiting) {
                let index = a.index;
                ui::forget_file(
                    CardKey {
                        client: owner,
                        channel,
                        seq,
                        index,
                    },
                    cx,
                );
            }
            continue;
        }
        let name = safe_name(&a.name, t("shell.attachment.unnamed"));
        // The save dialog's suggested name (review L m7: it asks before anything is opened).
        let save_name = name.clone();
        let size = ui::format_size(a.size);
        let too_large = a.size > ATTACHMENT_CAP;
        let kind = attachment_kind(&a.mime);
        let key = seq.map(|seq| CardKey {
            client: owner,
            channel,
            seq,
            index: a.index,
        });
        let status = key.and_then(|k| ui::ui(cx).cards.get(&k).cloned());
        let state_text = card_state_text(
            status.as_ref(),
            too_large,
            matches!(
                item.provenance,
                dilla_client::state::Provenance::Shared { .. }
            ),
        );
        let id = format!("attachment-{}-{}", item.key, a.index);
        match kind {
            AttachmentKind::Image if too_large => {
                let (el, h) = too_large_image(name, size);
                let el = match FileActions::of(ctx, ctx.channel, &row, a, (None, None), window, cx)
                {
                    Some(actions) => actions.around(el, true, window, cx),
                    None => el,
                };
                cards.push(with_state(el, IMAGE_W, h, state_text));
            }
            AttachmentKind::Image => {
                let gif = a.mime == "image/gif";
                // Attachments.tsx's autoplay rules: a GIF plays in its card (the whole file, GPUI animates it) only up to
                // 8 MB, never under reduced motion, while at least half of it is visible (measured as it paints, below)
                // and for five minutes from its first play; else, and until then, the still. Its whole picture is
                // decoded only while it plays on screen (Task 4): scrolled off, it lets go and the still shows.
                let playable = gif && a.size <= GIF_AUTOPLAY_MAX && live && !cx.reduce_motion();
                let thumb_key = key.map(|k| ImageKey {
                    client: owner,
                    channel,
                    seq: k.seq,
                    index: k.index,
                    thumb: true,
                });
                // Jonas 2026-12-18: an image up to 10 MB then opens its whole file for the card, scaled to its picture box
                // in device pixels, once the card is painted in view (`sharp_in_view`); the preview shows until the sharp
                // picture is decoded (a GIF keeps its own rules).
                let sharp_probe = match (&ctx.client, thumb_key) {
                    (Some(c), Some(k)) => {
                        ui::ensure_image(c, k, cx);
                        if let Some(made) = ui::sharp_waiting(k, cx)
                            && made.use_render_image(window, cx).is_some()
                        {
                            ui::promote_sharp(k, cx);
                        }
                        ui::sharpens(&a.mime, a.size)
                            .then(|| sharp_in_view(k, a.mime.clone(), a.size, c.clone()))
                    }
                    _ => None,
                };
                let here = ui::window_id(window);
                let (plays, moving) = match key.filter(|_| playable) {
                    Some(k) => ui::gif_frames(
                        k,
                        here,
                        std::time::Instant::now(),
                        |whole, cx| {
                            if let Some(c) = &ctx.client {
                                ui::ensure_image(c, whole, cx);
                            }
                        },
                        cx,
                    ),
                    None => (false, None),
                };
                let ready = |k: Option<ImageKey>, cx: &mut App| match k
                    .and_then(|k| ui::ui(cx).images.get(&k).cloned())
                {
                    Some(Slot::Ready(i)) => Some(i),
                    _ => None,
                };
                let fixture = (!live)
                    .then(|| {
                        ctx.state
                            .attachments
                            .fixture_thumbs
                            .get(&(a.name.clone(), a.size))
                    })
                    .flatten()
                    .and_then(|b| ui::picture(b));
                let shown = moving.clone().or_else(|| ready(thumb_key, cx)).or(fixture);
                // Every GIF card carries its mark, playing or still (the Signal prototype; Jonas 2026-11-30).
                let badge = gif.then(|| SharedString::from(t("shell.attachment.gif")));
                let w = if gif { GIF_W } else { IMAGE_W };
                let open: Option<Run> = key.map(|k| {
                    let images = images.clone();
                    let client = ctx.client.clone();
                    let pictures = fixture_pictures.clone();
                    Rc::new(move |w: &mut Window, cx: &mut App| {
                        // A drawn fixture has no client: its whole pictures go in as the opens' answers would.
                        for (index, bytes) in pictures.iter() {
                            if let Some(image) = ui::picture(bytes) {
                                ui::ui(cx).images.insert(
                                    ImageKey {
                                        client: k.client,
                                        channel: k.channel,
                                        seq: k.seq,
                                        index: *index,
                                        thumb: false,
                                    },
                                    Slot::Ready(image),
                                );
                            }
                        }
                        if client.is_some() || !pictures.is_empty() {
                            ui::open_lightbox(
                                client.clone(),
                                k.channel,
                                k.seq,
                                images.clone(),
                                k.index,
                                w,
                                cx,
                            )
                        }
                    }) as Run
                });
                let save = key.map(|k| saving(ctx, k, save_name.clone()));
                let actions =
                    FileActions::of(ctx, ctx.channel, &row, a, (open.clone(), save), window, cx);
                let focus = actions.as_ref().map(|a| a.focus.picture.clone());
                // The tile's automation probe (`attachment-<key>-<index>`), which the lightbox fixtures click.
                let probe = crate::screens::messages::probe(crate::screens::messages::id_of(
                    &format!("attachment-{}", item.key),
                    a.index as usize,
                ));
                let el = div()
                    .relative()
                    .child(image_tile(
                        id,
                        w,
                        shown.as_ref().and_then(|i| ui::dimensions(i)),
                        shown,
                        badge,
                        moving.is_some(),
                        open.map(|o| {
                            let label = tf("shell.attachment.open", &[("name", &name)]);
                            (label.into(), pressed(o), focus)
                        }),
                    ))
                    .child(probe)
                    .children(sharp_probe)
                    .children(
                        key.filter(|_| playable)
                            .map(|k| gif_visibility(k, here, plays)),
                    )
                    .into_any_element();
                let el = match actions {
                    Some(actions) => actions.around(el, true, window, cx),
                    None => el,
                };
                cards.push(with_state(el, w, tile_height(w), state_text));
            }
            AttachmentKind::Audio | AttachmentKind::Video if !too_large && key.is_some() => {
                let k = key.expect("checked");
                // A fixture (no client) draws the card; its buttons do nothing.
                let client = ctx.client.clone();
                let save = saving(ctx, k, save_name.clone());
                let actions = FileActions::of(
                    ctx,
                    ctx.channel,
                    &row,
                    a,
                    (None, Some(save.clone())),
                    window,
                    cx,
                );
                let video = kind == AttachmentKind::Video;
                let state = match ui::ui(cx).players.get(&k) {
                    None => PlayerState::Idle,
                    Some(Player::Loading) => PlayerState::Loading,
                    Some(Player::Error) => PlayerState::Error,
                    Some(Player::Ready(p)) => PlayerState::Ready {
                        playing: !p.is_paused() && !p.ended(),
                        position: p.position(),
                        duration: p.duration(),
                    },
                    Some(Player::Video(v)) => PlayerState::Ready {
                        playing: !v.playback.is_paused() && !v.playback.ended(),
                        position: v.playback.position(),
                        duration: v.playback.duration(),
                    },
                };
                let in_pip = ui::ui(cx).pip.as_ref().is_some_and(|p| p.key == k);
                let video_view = match ui::ui(cx).players.get_mut(&k) {
                    Some(Player::Video(v)) => {
                        // The ⋮ menu's Download is this card's save.
                        let (c, n) = (ctx.client.clone(), save_name.clone());
                        v.save = Some(Rc::new(move |cx: &mut App| {
                            if let Some(c) = &c {
                                ui::save(c, k, &n, cx)
                            }
                        }));
                        let pip = if in_pip {
                            PipMode::Elsewhere {
                                notice: t("media.control.pipActive").into(),
                            }
                        } else {
                            PipMode::Inline
                        };
                        Some(video_view(k, v, false, &name, pip))
                    }
                    _ => None,
                };
                let mime = a.mime.clone();
                let props = MediaCardProps {
                    id: id.into(),
                    video,
                    name: name.clone().into(),
                    size: size.into(),
                    state,
                    play_label: t("media.play").replace("{name}", &name).into(),
                    loading_label: t("media.loading").into(),
                    error_label: t("media.error").into(),
                    save_text: t("media.save").into(),
                    on_play: click(move |_, cx| {
                        if let Some(c) = &client {
                            ui::play(c, k, video, mime.clone(), cx)
                        }
                    }),
                    on_toggle: click(move |_, cx| ui::toggle(k, cx)),
                    on_save: Some(pressed(save)),
                    more: (actions.as_ref()).map(|a| a.button(false, &a.focus.more, cx)),
                    video_view,
                };
                let width =
                    dilla_desktop_ui::components::attachments::player::media_card_width(&props);
                let (el, h) = media_card(props);
                let el = match actions {
                    Some(actions) => actions.around(el, false, window, cx),
                    None => el,
                };
                cards.push(Card {
                    element: Box::new(move |_| el),
                    width,
                    height: Some(h),
                });
            }
            _ => {
                let meta = card::file_meta(&name, &size);
                let save_label: SharedString =
                    tf("shell.attachment.save", &[("name", &name)]).into();
                let save = (key.filter(|_| !too_large)).map(|k| saving(ctx, k, save_name));
                let actions =
                    FileActions::of(ctx, ctx.channel, &row, a, (None, save.clone()), window, cx);
                let more = (actions.as_ref()).map(|a| a.button(false, &a.focus.more, cx));
                let state = state_text.clone();
                // AttachmentCard.css:14: the file card rises in once, from its first draw.
                // (Remembered by `motion::entered_age`, which bounds what it keeps and forgets it when the log mounts anew.)
                let entered = dilla_desktop_ui::motion::entered_age(
                    cx,
                    dilla_desktop_ui::motion::scoped(
                        &dilla_desktop_ui::motion::scope(cx),
                        &format!("file-card-{id}"),
                    ),
                    dilla_desktop_ui::tokens::motion::SLOW,
                );
                if entered.is_some() {
                    window.request_animation_frame();
                }
                let menu = actions.map(|a| a.around_later(window, cx));
                let element: Box<dyn FnOnce(f32) -> AnyElement> = Box::new(move |line_h| {
                    let own = line_h
                        - state
                            .as_ref()
                            .map_or(0.0, |_| STATE_GAP + state_line_height());
                    let save = save.map(|s| (save_label, pressed(s)));
                    let own = own.max(file_card_height());
                    let el = file_card(id, name, meta, save, more, own, entered);
                    let el = match menu {
                        Some(around) => around(el),
                        None => el,
                    };
                    match state {
                        None => el,
                        Some((s, failed)) => div()
                            .flex()
                            .flex_col()
                            .gap(px(STATE_GAP))
                            .child(el)
                            .child(state_line(s, failed))
                            .into_any_element(),
                    }
                });
                let height =
                    state_text.map(|_| file_card_height() + STATE_GAP + state_line_height());
                cards.push(Card {
                    element,
                    width: FILE_W,
                    height,
                });
            }
        }
    }
    // The cards wrap where the log's rows do, whichever pane is open beside it.
    let room = crate::screens::reactions::column_width(window, cx);
    let places = file_menu::places(item);
    // Two places are never beside each other.
    let whole = places.len() > 1;
    for p in places {
        let (place, width) = removed::placeholder(p.icon, p.words, p.checking, room);
        cards.push(Card {
            element: Box::new(move |_| place),
            width: if whole { room } else { width },
            height: Some(removed::HEIGHT),
        });
    }
    let gap = f32::from(dilla_desktop_ui::metrics::Density::of(window, cx).row_gap());
    let (element, height) = wrap(cards, room, gap);
    Some(Extra { element, height })
}

/// Saves the file `key` where the person says.
fn saving(ctx: &SlotCx, key: CardKey, name: String) -> Run {
    let client = ctx.client.clone();
    Rc::new(move |_, cx| {
        if let Some(c) = &client {
            ui::save(c, key, &name, cx)
        }
    })
}

/// Whether a file of `size` bytes is over the cap (Attachments.tsx: `file.size > BROWSER_ATTACHMENT_CAP`, 25 MB): the tray
/// refuses its card ("Over 25 MB") and a toast says so.
pub fn over_the_cap(size: u64) -> bool {
    size > ATTACHMENT_CAP
}

/// Attachments.tsx `attachFiles`: whether a pick of files of `sizes` raises the over-the-cap toast: one of them is over the
/// cap and the batch still fits the tray (`in_tray` cards are there already; a batch that does not fit is refused by the
/// tray itself, which says so).
pub fn raises_over_cap_toast(sizes: &[u64], in_tray: usize) -> bool {
    sizes.iter().any(|&s| over_the_cap(s)) && in_tray + sizes.len() <= MAX_ATTACHMENTS
}

/// The most of a window's height the tray's cards take.
const TRAY_SHARE: f32 = 0.5;

/// What the tray tells of its files that could not be cleaned.
#[derive(Debug, PartialEq, Eq)]
struct Told {
    /// Read out once, whole also where the line under the cards is cut.
    said: SharedString,
    /// Under the cards, where there are several: one card has room for the sentence itself.
    under: Option<SharedString>,
}

/// A card with its sentence, as a screen reader names it.
fn not_cleaned_label(item: &TrayItem) -> String {
    let size = ui::format_size(item.size);
    format!("{}, {size}. {}", item.name, t("shell.tray.notCleaned"))
}

/// B6 (Claude Design, 2026-12-29): the pictures and videos that go out as they are, or in part so. It blocks nothing.
fn not_cleaned(items: &[TrayItem]) -> Option<Told> {
    let names: Vec<String> = items
        .iter()
        .filter(|i| i.may_say_where())
        .map(|i| i.name.clone())
        .collect();
    if names.is_empty() {
        return None;
    }
    if let [one] = items {
        return Some(Told {
            said: not_cleaned_label(one).into(),
            under: None,
        });
    }
    let all: SharedString = tf(
        "shell.tray.notCleanedMany",
        &[
            ("n", &names.len().to_string()),
            ("names", &crate::format::list_and(&names)),
        ],
    )
    .into();
    Some(Told {
        said: all.clone(),
        under: Some(all),
    })
}

/// The attachment tray over the composer's box (`slots::composer_tray`, after the reply bar), under the "Sending GIF…"
/// line while a picked GIF of this client goes to this channel ([`gif_status`]).
pub fn tray(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let channel = ctx.channel?;
    let client = ctx.client.clone();
    let sending = client
        .as_deref()
        .is_some_and(|c| ui::gif_sending(c, channel, cx));
    let items = ctx.state.attachments.tray(channel).to_vec();
    let told = not_cleaned(&items);
    let owner = client.as_deref().map_or(0, ui::owner_of);
    if !items.iter().any(|i| i.phase == TrayPhase::Reading) {
        let files = items.iter().filter(|i| i.may_say_where());
        let files = files.map(|i| i.id.clone()).collect();
        let said = told.as_ref().map(|t| t.said.clone());
        ui::say_not_cleaned((owner, channel), files, said, window, cx);
    }
    let entries = items
        .into_iter()
        .map(|item| {
            let step = match item.phase {
                TrayPhase::Reading => Step::Reading,
                TrayPhase::Preparing => Step::Preparing,
                TrayPhase::Uploading => Step::Uploading,
                TrayPhase::Ready => Step::Ready,
                TrayPhase::Failed => Step::Failed,
            };
            let phase = match item.phase {
                TrayPhase::Failed if item.reason == "E_ATTACHMENT_TOO_LARGE" => {
                    t("shell.tray.overLimit").to_owned()
                }
                TrayPhase::Failed => tf("shell.tray.failed", &[("code", &item.reason)]),
                p => t(&format!("shell.tray.{}", p.as_str())).to_owned(),
            };
            let preview = match ui::ui(cx)
                .tray_previews
                .get(&(owner, channel, item.id.clone()))
            {
                Some(TrayPreview::Image(i)) => Preview::Image(i.clone()),
                Some(TrayPreview::Gif) => Preview::Gif,
                None => Preview::None,
            };
            let id = item.id.clone();
            let client = client.clone();
            TrayEntry {
                not_cleaned: item.may_say_where().then(|| NotCleaned {
                    sentence: t("shell.tray.notCleaned").into(),
                    label: not_cleaned_label(&item).into(),
                }),
                id: item.id.clone().into(),
                name: item.name.clone().into(),
                size: ui::format_size(item.size).into(),
                phase: phase.into(),
                step,
                preview,
                remove_label: tf("shell.tray.remove", &[("name", &item.name)]).into(),
                on_remove: click(move |_, cx| {
                    if let Some(c) = &client {
                        ui::discard(c, channel, id.clone(), cx)
                    }
                }),
            }
        })
        .collect();
    let tray = tray_view::tray(
        entries,
        told.and_then(|t| t.under),
        window.viewport_size().height * TRAY_SHARE,
        cx,
    );
    if !sending {
        return tray;
    }
    Some(
        div()
            .flex()
            .flex_col()
            .child(gif_status())
            .children(tray)
            .into_any_element(),
    )
}

/// Jonas 2026-11-26 ("Show sending GIF"): the small line over the composer while a picked GIF is sealed and uploaded
/// (`gif.sending`). It is read out politely once, as it starts ([`ui::send_gif`]); it never blocks typing or sending.
fn gif_status() -> AnyElement {
    let h = dilla_desktop_ui::text::root_line_height(text::SM).max(20.0);
    div()
        .id("composer-gif-sending")
        .debug_selector(|| "composer-gif-sending".to_owned())
        .pb(px(tray_view::GAP))
        .child(dilla_desktop_ui::text::line(
            t("gif.sending"),
            text::SM,
            h,
            color::FG_2,
        ))
        .into_any_element()
}

/// A 26x24 tool of the composer's foot (`.d-composer__tool`).
fn tool(id: &'static str, label: &'static str, f: OnClick) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(m::TOOL_H))
        .min_w(px(m::TOOL_W))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(radius::SM)
        .text_color(color::FG_3)
        .cursor_pointer()
        .hover(|s| s.bg(color::SURFACE_HI).text_color(color::FG))
        .tooltip(dilla_desktop_ui::components::tooltip::tooltip(
            t(label),
            &[],
        ))
        .on_click(move |e, w, cx| f(e, w, cx))
}

/// A drawn fixture's whole pictures of one message, by attachment index.
type FixturePictures = std::rc::Rc<Vec<(u32, std::sync::Arc<[u8]>)>>;

/// use-gif-community.ts `peer`: the other member of an active two-person DM this account is in.
fn dm_gif_peer(
    state: &dilla_client::state::AppState,
    channel: dilla_client::state::ChannelId,
) -> Option<dilla_client::state::UserId> {
    let own = state.account.user_id?;
    let dm = state.dms.get(channel)?;
    (dm.kind == dilla_client::state::dms::DM_KIND_PAIR
        && dm.group == dilla_client::state::ChannelGroupState::Active
        && dm.members.len() == 2
        && dm.members.contains(&own))
    .then(|| dm.peer(Some(own)))
    .flatten()
}

/// use-gif-community.ts `available` for a DM: some server's member list is not read yet, or a server holds both.
fn dm_gifs_available(
    state: &dilla_client::state::AppState,
    peer: dilla_client::state::UserId,
) -> bool {
    let Some(own) = state.account.user_id else {
        return false;
    };
    state
        .communities
        .iter()
        .any(|c| !state.members.contains_key(&c.id))
        || !dilla_client::features::gifs::dm_gif_candidates(state, own, peer).is_empty()
}

/// The composer's attach button (`slots::composer_buttons`, first), and the area's overlays.
pub fn composer_buttons(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    ui::track(window, ctx.client.clone(), ctx.channel, cx);
    let mut row = div().flex().items_center().gap(px(m::TOOL_GAP)).child(
        tool(
            "composer-attach",
            "shell.composer.attach",
            click(|w, cx| ui::pick_files(w, cx)),
        )
        .child(
            Icon::new(IconName::Paperclip)
                .size(px(m::TOOL_GLYPH))
                .color(color::FG_3),
        ),
    );
    for overlay in overlays(ctx, window, cx) {
        row = row.child(overlay);
    }
    Some(row.into_any_element())
}

/// The composer's GIF button (`slots::composer_buttons`, after the emoji button as Composer.tsx's foot orders them), or
/// nothing where GIFs are not offered.
pub fn gif_button(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    // use-gif-community.ts: a server channel's own server; a 1:1 DM's shared servers, found only on the press; never
    // a thread (the thread pane's composer has no tools slot).
    let peer = ctx.channel.and_then(|c| dm_gif_peer(&ctx.state, c));
    let scope = match peer {
        Some(peer) => gif_scope(None, Some(peer), false),
        None => gif_scope(ctx.community, None, false),
    };
    let action: Option<OnClick> = match (scope, ctx.channel, ctx.client.clone()) {
        (GifScope::Server(community), Some(channel), Some(client))
            if ui::gif_on(&client, community, cx) =>
        {
            Some(click(move |w, cx| {
                let owner = ui::window_id(w);
                ui::toggle_gifs(client.clone(), owner, channel, community, cx)
            }))
        }
        // use-gif-community.ts `available` for a DM: a member list not read yet, or a server shared with the peer;
        // nothing is asked of the instance until the press.
        (GifScope::Direct(peer), Some(channel), client) if dm_gifs_available(&ctx.state, peer) => {
            Some(click(move |w, cx| {
                if let Some(client) = &client {
                    let owner = ui::window_id(w);
                    ui::open_dm_gifs(client.clone(), owner, channel, peer, cx)
                }
            }))
        }
        _ => None,
    };
    let action = action?;
    {
        let here = ui::window_id(window);
        let open = ui::ui(cx)
            .gif
            .as_ref()
            .is_some_and(|g| g.owner == Some(here));
        Some(
            tool("composer-gif", "gif.button", action)
                .px(px(m::GIF_PAD_X))
                .when_open(open)
                .child(
                    dilla_desktop_ui::text::line(
                        "GIF",
                        text::BTN,
                        18.0,
                        if open { color::ACCENT } else { color::FG_3 },
                    )
                    .weight(dilla_desktop_ui::tokens::font::WEIGHT_LABEL),
                )
                .into_any_element(),
        )
    }
}

trait OpenTool {
    fn when_open(self, open: bool) -> Self;
}

impl OpenTool for gpui::Stateful<gpui::Div> {
    fn when_open(self, open: bool) -> Self {
        if open {
            self.bg(color::ACCENT_SOFT)
        } else {
            self
        }
    }
}

/// The lightbox, the GIF picker and the drop overlay, each over everything else.
fn overlays(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    ui::stop_removed(ctx, cx);
    let mut out = Vec::new();
    let viewport = window.viewport_size();
    let here = ui::window_id(window);
    // Files dragged over the window: the overlay over the main pane, which takes the drop into this window's channel.
    let to = ui::target(window, cx);
    if cx.has_active_drag() && to.channel.is_some() && to.client.is_some() {
        let left = layout::RAIL + layout::SIDEBAR;
        let top = layout::TOPBAR;
        let pane = div()
            .id("attachments-drop")
            .relative()
            .w(viewport.width - left)
            .h(viewport.height - top)
            .on_drop(move |paths: &ExternalPaths, _, cx| {
                let paths = paths.paths().to_vec();
                let to = to.clone();
                cx.spawn(async move |cx| ui::attach_paths(to, paths, cx).await)
                    .detach();
            })
            .child(drop_overlay::drop_overlay(
                t("shell.drop.title"),
                t("shell.drop.body"),
                cx,
            ));
        out.push(
            deferred(anchored().position(point(left, top)).child(pane))
                .with_priority(1)
                .into_any_element(),
        );
    }
    if let Some(element) = fullscreen_overlay(here, window, cx) {
        out.push(
            deferred(anchored().position(gpui::Point::default()).child(element))
                .with_priority(4)
                .into_any_element(),
        );
    }
    if let Some(element) = lightbox_overlay(ctx, here, window, cx) {
        let full = div()
            .w(viewport.width)
            .h(viewport.height)
            .relative()
            .child(element);
        out.push(
            deferred(anchored().position(gpui::Point::default()).child(full))
                .with_priority(3)
                .into_any_element(),
        );
    }
    if let Some(n) = ui::dm_notice(here, cx) {
        let notice = div()
            .id("gif-dm-notice")
            .flex()
            .flex_col()
            .gap(px(m::NOTICE_GAP))
            .w(px(gif_picker::WIDTH))
            .p(px(m::NOTICE_PAD))
            .bg(color::SURFACE_2)
            .border_1()
            .border_color(color::LINE_STRONG)
            .rounded(radius::XL)
            .occlude()
            // Seasonal effects: the notice is over the page, and a box for the snow (its ledge is the last child, below).
            .child(dilla_desktop_ui::ledge::occluder(2))
            .child(dilla_desktop_ui::text::line(
                t("gif.dm.title"),
                text::MD,
                21.0,
                color::FG,
            ))
            .child(
                div()
                    .text_size(text::SM)
                    .text_color(color::FG_2)
                    .child(tf("gif.dm.notice", &[("server", &n.server)])),
            )
            .child(
                div()
                    .flex()
                    .gap(px(m::NOTICE_GAP))
                    .child(
                        dilla_desktop_ui::components::button::Button::new(
                            "gif-dm-use",
                            t("gif.dm.use"),
                        )
                        .variant(dilla_desktop_ui::components::button::ButtonVariant::Accent)
                        .on_click(move |_, _, cx| ui::accept_dm_notice(here, cx)),
                    )
                    .child(
                        dilla_desktop_ui::components::button::Button::new(
                            "gif-dm-not-now",
                            t("gif.dm.notNow"),
                        )
                        .variant(dilla_desktop_ui::components::button::ButtonVariant::Ghost)
                        .on_click(move |_, _, cx| ui::dismiss_dm_notice(here, cx)),
                    ),
            )
            // The notice's top edge: its pile is painted by this last child, over the notice.
            .child(dilla_desktop_ui::ledge::ledge(
                dilla_desktop_ui::ledge::LedgeKind::Popover,
                dilla_desktop_ui::ledge::LedgeShape::Rounded(radius::XL),
                gpui::Pixels::ZERO,
                2,
            ));
        out.push(
            deferred(anchored().snap_to_window().child(notice))
                .with_priority(2)
                .into_any_element(),
        );
    }
    if let Some(picker) = gif_overlay(here, window, cx) {
        out.push(
            deferred(
                anchored().snap_to_window().child(
                    div()
                        .mb(px(m::PICKER_LIFT))
                        .child(picker)
                        // Seasonal effects: the picker is over the page, and a box for the snow.
                        .child(dilla_desktop_ui::ledge::occluder(2))
                        .child(dilla_desktop_ui::ledge::ledge(
                            dilla_desktop_ui::ledge::LedgeKind::Popover,
                            dilla_desktop_ui::ledge::LedgeShape::Rounded(radius::XL),
                            gpui::Pixels::ZERO,
                            2,
                        )),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        );
    }
    out
}

/// A ready video's picture and controls, wired to its card's player.
fn video_view(
    key: CardKey,
    v: &ui::VideoState,
    fullscreen: bool,
    name: &str,
    pip: PipMode,
) -> VideoView {
    let p = &v.playback;
    let frame = p.frame();
    let place = match (&pip, fullscreen) {
        (PipMode::Window { .. }, _) => "-pip",
        (_, true) => "-full",
        _ => "",
    };
    VideoView {
        id: format!(
            "video-{}-{}-{}-{}{place}",
            key.client, key.channel, key.seq, key.index,
        )
        .into(),
        image: frame.image.clone(),
        picture: (frame.width, frame.height),
        playing: !p.is_paused() && !p.ended(),
        position: p.position(),
        duration: p.duration(),
        volume: p.volume(),
        muted: p.muted(),
        sound: p.has_audio(),
        controls: v.controls(),
        fullscreen,
        label: name.to_owned().into(),
        play_label: t("media.control.play").into(),
        pause_label: t("media.control.pause").into(),
        mute_label: t("media.control.mute").into(),
        unmute_label: t("media.control.unmute").into(),
        fullscreen_label: t("media.control.fullscreen").into(),
        exit_fullscreen_label: t("media.control.exitFullscreen").into(),
        on_toggle: click(move |_, cx| ui::toggle(key, cx)),
        on_mute: click(move |_, cx| ui::toggle_video_mute(key, cx)),
        on_fullscreen: click(move |w, cx| ui::toggle_video_fullscreen(key, w, cx)),
        on_seek: Rc::new(move |f, _, cx| ui::seek_video(key, f, cx)),
        on_volume: Rc::new(move |f, _, cx| ui::set_video_volume(key, f, cx)),
        on_motion: Rc::new(move |_, cx| ui::video_motion(key, cx)),
        menu: MenuView {
            open: v.menu.open,
            at: v.menu.at,
            speed_page: v.menu.speed_page,
            speed: p.speed(),
            more_label: t("media.control.more").into(),
            download_label: t("media.control.download").into(),
            speed_label: t("media.control.speed").into(),
            normal_label: t("media.control.speedNormal").into(),
            pip_label: t("media.control.pip").into(),
            on_open: Rc::new(move |open, at, _, cx| ui::open_video_menu(key, open, at, cx)),
            on_pick: Rc::new(move |id, _, cx| ui::pick_video_menu(key, id, cx)),
        },
        pip,
    }
}

/// The picture-in-picture window's view: the card's video filling the window, with play or pause, back to the card and
/// close; it closes itself when the player goes (a released client, a replaced player).
pub struct PipView {
    pub key: CardKey,
}

impl gpui::Render for PipView {
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        // A window of its own: regular, whatever the last drawn window had (no account draws in it).
        dilla_desktop_ui::metrics::Density::enter(window, cx);
        let key = self.key;
        let size = window.viewport_size();
        let view = match ui::ui(cx).players.get(&key) {
            Some(Player::Video(v)) => Some(video_view(
                key,
                v,
                true,
                "",
                PipMode::Window {
                    back_label: t("media.control.backToTab").into(),
                    close_label: t("media.control.closePip").into(),
                    on_back: click(|_, cx| ui::close_pip(cx)),
                    on_close: click(move |_, cx| {
                        with_paused(key, cx);
                        ui::close_pip(cx)
                    }),
                },
            )),
            _ => None,
        };
        let Some(view) = view else {
            if ui::ui(cx).pip.as_ref().is_some_and(|p| p.key == key) {
                ui::ui(cx).pip = None;
            }
            window.remove_window();
            return div().into_any_element();
        };
        // Dragging the picture moves the window (`video_pip_window`, the window's drag area).
        video_pip_window(view, f32::from(size.width), f32::from(size.height))
    }
}

/// Chromium's close of the picture-in-picture window pauses the video; back to tab does not.
fn with_paused(key: CardKey, cx: &mut App) {
    if let Some(Player::Video(v)) = ui::ui(cx).players.get_mut(&key) {
        v.playback.pause();
    }
}

/// The video shown full screen in this window: the whole window, Escape goes back to the card.
fn fullscreen_overlay(
    here: gpui::WindowId,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let (key, focus) = {
        let f = ui::ui(cx).fullscreen.as_ref().filter(|f| f.owner == here)?;
        (f.key, f.focus.clone())
    };
    let view = match ui::ui(cx).players.get(&key) {
        Some(Player::Video(v)) => video_view(key, v, true, "", PipMode::Inline),
        // The player went (released, or its client signed out): full screen ends with it, and the window with it.
        _ => {
            ui::end_video_fullscreen(cx);
            return None;
        }
    };
    let size = window.viewport_size();
    Some(
        div()
            .id("video-fullscreen")
            .track_focus(&focus)
            .w(size.width)
            .h(size.height)
            .on_key_down(|e: &gpui::KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    ui::exit_video_fullscreen(w, cx);
                }
            })
            .child(video_fullscreen(
                view,
                f32::from(size.width),
                f32::from(size.height),
            ))
            .into_any_element(),
    )
}

fn lightbox_overlay(
    ctx: &SlotCx,
    here: gpui::WindowId,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let l = ui::ui(cx).lightbox.as_ref().filter(|l| l.owner == here)?;
    let (channel, seq, at, count) = (l.channel, l.seq, l.at, l.images.len());
    if ctx.channel != Some(channel) {
        ui::lightbox_left_behind(window, cx);
        return None;
    }
    let client = l.client.clone();
    let (index, name, size) = l.images.get(at)?.clone();
    let focus = l.close_focus.clone();
    // A drawn fixture (no client) has its whole pictures in `images` already, under owner 0.
    let owner = client.as_deref().map_or(0, ui::owner_of);
    let whole = |index| ImageKey {
        client: owner,
        channel,
        seq,
        index,
        thumb: false,
    };
    let keys: Vec<ImageKey> = l.images.iter().map(|(i, _, _)| whole(*i)).collect();
    let key = whole(index);
    let card = CardKey {
        client: owner,
        channel,
        seq,
        index,
    };
    let item = shown_message(&ctx.state, channel, |i| i.seq == Some(seq));
    let now = file_menu::picture_now(item, index);
    if now != Picture::Here {
        if let Some(item) = item {
            ui::lightbox_gone(item, window, cx);
        }
        ui::forget_file(card, cx);
        const LAST: &str = "shell.lightbox.gone.body";
        let (title, body): (_, &[&str]) = match now {
            Picture::Gone(Gone::ByModerator) => ("shell.lightbox.removed", &[LAST]),
            Picture::Gone(Gone::Unverified) => (
                "shell.lightbox.gone",
                &["shell.lightbox.gone.unchecked", LAST],
            ),
            Picture::Gone(Gone::ByAuthor) => ("shell.lightbox.gone", &[LAST]),
            Picture::Unread | Picture::Here => {
                ("shell.lightbox.unshown", &["shell.message.cannotRead"])
            }
        };
        let body = body.iter().map(|k| t(k)).collect::<Vec<_>>().join(" ");
        return Some(lightbox::lightbox_removed(
            lightbox::RemovedProps {
                title: t(title).into(),
                body: body.into(),
                close_label: t("shell.lightbox.close").into(),
                on_close: click(ui::leave_lightbox),
                close_focus: focus,
            },
            cx,
        ));
    }
    // The lightbox holds what it shows and its neighbours (opened ahead, so a step is instant), inside the display
    // budget; a GIF whose card plays one shares that one decode.
    ui::lightbox_showing(&keys, at, cx);
    let image = match ui::ui(cx).images.get(&key) {
        Some(Slot::Ready(i)) => Some(i.clone()),
        _ => None,
    };
    let save: Run = {
        let name = name.clone();
        Rc::new(move |_, cx| {
            if let Some(c) = &client {
                ui::save(c, card, &name, cx)
            }
        })
    };
    let more = item.and_then(|item| {
        let item = Rc::new(item.clone());
        let file = item.attachments.iter().find(|a| a.index == index)?;
        let does = (None, Some(save.clone()));
        let actions = FileActions::of(ctx, Some(channel), &item, file, does, window, cx)?;
        let focus = ui::lightbox_more(cx)?;
        let button = actions.button(true, &focus, cx).on_bar();
        let menu = actions.menu(true, cx);
        Some(div().child(button).children(menu).into_any_element())
    });
    if more.is_none() {
        ui::end_lightbox_menu(window, cx);
    }
    Some(lightbox::lightbox(
        lightbox::LightboxProps {
            label: tf(
                "shell.lightbox.label",
                &[("name", &name), ("size", &ui::format_size(size))],
            )
            .into(),
            image,
            save_label: t("shell.lightbox.save").into(),
            on_save: pressed(save),
            more,
            close_label: t("shell.lightbox.close").into(),
            on_close: click(ui::leave_lightbox),
            close_focus: focus,
            previous: (at > 0).then(|| {
                (
                    t("shell.lightbox.previous").into(),
                    click(|_, cx| ui::step_lightbox(-1, cx)),
                )
            }),
            next: (at + 1 < count).then(|| {
                (
                    t("shell.lightbox.next").into(),
                    click(|_, cx| ui::step_lightbox(1, cx)),
                )
            }),
        },
        cx,
    ))
}

fn gif_overlay(here: gpui::WindowId, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    ui::ui(cx).gif.as_ref().filter(|g| g.owner == Some(here))?;
    if ui::ui(cx).gif.as_ref().is_some_and(|g| g.search.is_none()) {
        let input = cx.new(|cx| {
            gpui_component::input::InputState::new(window, cx)
                .placeholder(t("gif.search.placeholder"))
        });
        // `/giphy cats` opens the picker with its query ([`ui::open_gifs`]): the field starts with it, so it is not
        // searched again as if the person had cleared it.
        let query = ui::ui(cx)
            .gif
            .as_ref()
            .map(|g| g.query.clone())
            .unwrap_or_default();
        if !query.is_empty() {
            input.update(cx, |s, cx| s.set_value(query, window, cx));
        }
        // The focus the picker took it from (the message box): a pick gives it back.
        let back = window.focused(cx);
        let focus = input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        if let Some(g) = ui::ui(cx).gif.as_mut() {
            g.search = Some(input);
            g.return_focus = back;
        }
    }
    let input = ui::ui(cx).gif.as_ref()?.search.clone()?;
    let typed = input.read(cx).value().to_string();
    let (query, loading) = ui::ui(cx)
        .gif
        .as_ref()
        .map(|g| (g.query.clone(), g.loading))?;
    if typed != query && !loading {
        ui::search_gifs(typed, false, cx);
    }
    let g = ui::ui(cx).gif.as_ref()?;
    let tiles = g
        .items
        .iter()
        .enumerate()
        .map(|(i, item)| gif_picker::GifTile {
            id: item.id.clone().into(),
            width: item.width,
            height: item.height,
            image: g.previews.get(&item.id).cloned(),
            on_pick: click(move |_, cx| ui::pick_gif(i, cx)),
        })
        .collect();
    let status = if g.loading {
        Some((t("gif.loading").into(), false))
    } else if g.error {
        Some((t("gif.error").into(), true))
    } else if g.items.is_empty() {
        Some((t("gif.empty").into(), false))
    } else {
        None
    };
    let more = g.next.map(|_| {
        (
            SharedString::from(t("gif.more")),
            click(|_, cx| {
                let q = ui::ui(cx)
                    .gif
                    .as_ref()
                    .map(|g| g.query.clone())
                    .unwrap_or_default();
                ui::search_gifs(q, true, cx);
            }),
        )
    });
    Some(gif_picker::gif_picker(
        gif_picker::GifPickerProps {
            search: div()
                .h(px(m::SEARCH_H))
                .px(px(m::SEARCH_PAD_X))
                .flex()
                .items_center()
                .bg(color::BG_2)
                .border_1()
                .border_color(color::HAIRLINE_2)
                .rounded(radius::MD)
                .text_size(text::INPUT)
                .child(
                    gpui_component::input::Input::new(&input)
                        .aria_label(t("gif.search"))
                        .appearance(false),
                )
                .into_any_element(),
            powered: t("gif.powered").into(),
            tiles,
            active: g.active,
            picking: g.picking.clone().map(Into::into),
            status,
            more,
        },
        cx,
    ))
}

/// The DM GIF privacy setting (settings/DmGifPrivacySetting.tsx), drawn inside the Privacy section. Task 13's Privacy
/// section calls it; Task 12 implements it. Fixed signature: change it only with the controller.
///
/// A redesign row of Privacy's "What leaves this device" card (settings redesign Task 12): the switch saves at once and
/// the row says Saved, or that it is back where it was, with Try again (`settings_status`).
pub fn dm_gif_privacy(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let client = ctx.client.clone()?;
    let on = client.gifs().dm_consent();
    let w = window.window_handle().window_id();
    let status = crate::screens::settings_status::status(w, dm_gifs_row(), cx);
    Some(crate::screens::settings_reveal::anchored(
        "privacy-dm-gifs",
        dilla_desktop_ui::components::settings::row::SettingsRow::new(
            "privacy-dm-gifs",
            t("gif.dm.title"),
        )
        .hint(t("gif.dm.hint"))
        .status(status)
        .child(
            div()
                .debug_selector(|| "privacy-dm-gifs-toggle".to_owned())
                .child(
                    dilla_desktop_ui::components::toggle::Toggle::new(
                        "privacy-dm-gifs-toggle",
                        t("gif.dm.title"),
                        on,
                    )
                    .fit(dilla_desktop_ui::components::toggle::Fit::Row)
                    .on_change(move |v, window, cx| set_dm_gifs(client.clone(), v, window, cx)),
                ),
        ),
    ))
}

/// The GIFs row's key in `settings_status` (a fixed name, never a value).
fn dm_gifs_row() -> crate::screens::settings_status::RowKey {
    (
        crate::slots::SectionId::User(crate::router::UserSection::Privacy),
        "dm-gifs".into(),
    )
}

/// Turns DM GIFs on or off. DmGifPrivacySetting.tsx: enabling here is "on", which still asks with the server named on
/// next use. A failed write leaves the consent as it was, so the switch is back where it was and the row says so.
fn set_dm_gifs(client: Rc<dilla_client::Client>, on: bool, window: &mut Window, cx: &mut App) {
    use crate::screens::settings_status::{mark_failed, mark_saved};
    let w = window.window_handle().window_id();
    if client.gifs().set_dm_consent(on.then_some("on")).is_ok() {
        mark_saved(w, dm_gifs_row(), cx);
    } else {
        let previous = t(if on {
            "settingsRedesign.row.off"
        } else {
            "settingsRedesign.row.on"
        });
        mark_failed(
            w,
            dm_gifs_row(),
            previous.into(),
            Rc::new(move |window, cx| set_dm_gifs(client.clone(), on, window, cx)),
            cx,
        );
    }
    cx.refresh_windows();
}

/// Whether a tray file is still working (the composer's send waits: `shell.tray.notReady`).
pub fn tray_busy(ctx: &SlotCx) -> bool {
    ctx.channel.is_some_and(|c| {
        ctx.state
            .attachments
            .tray(c)
            .iter()
            .any(|e| e.phase != TrayPhase::Ready)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, cleaning: Option<dilla_client::state::attachments::Cleaning>) -> TrayItem {
        TrayItem {
            id: name.into(),
            name: name.into(),
            size: 2048,
            mime: dilla_client::features::attachments::mime_of(name).into(),
            image: false,
            phase: TrayPhase::Ready,
            reason: String::new(),
            cleaning,
        }
    }

    /// B6: one file's sentence is on its card; of several, one sentence says how many and which, pictures and videos only.
    #[test]
    fn the_tray_tells_which_pictures_and_videos_were_not_cleaned() {
        use dilla_client::state::attachments::Cleaning::{Cleaned, NotCleaned, Nothing};
        let not = |name: &str| file(name, Some(NotCleaned { picture: false }));
        let sentence = "Dilla could not take the place, camera and date out of this file. They may still be in it.";
        let one = not_cleaned(&[not("IMG_2041.heic")]).unwrap();
        assert_eq!(one.said, format!("IMG_2041.heic, 2.0 KB. {sentence}"));
        assert_eq!(one.under, None);
        let mut items = vec![
            file("bridge.jpg", Some(Cleaned)),
            not("IMG_2041.heic"),
            file("troll.png", Some(Nothing)),
            not("route.pdf"),
            not("raid-clip.mkv"),
            not("loot-list.txt"),
            not("war-drums.wav"),
            file("camp.jpg", None),
        ];
        let several = not_cleaned(&items).unwrap();
        let line = "Dilla could not take the place, camera and date out of 2 of these files: IMG_2041.heic and raid-clip.mkv. They may still be in them.";
        assert_eq!(several.said, line);
        assert_eq!(several.under.as_deref(), Some(line));
        // A file that failed is not sent.
        items[1].phase = TrayPhase::Failed;
        items[4].phase = TrayPhase::Failed;
        assert_eq!(not_cleaned(&items), None);
        assert_eq!(not_cleaned(&[not("route.pdf")]), None);
        assert_eq!(not_cleaned(&[]), None);
    }

    /// Part C wave 4 (Task 29): the attachments of shared history are referenced, not copied. One past the server's
    /// retention is gone for everyone: its open stops with `E_ATTACHMENT_MISSING`, and its card shows that as a failed
    /// state under it (never a spinner for good, never an open row without a word); the others show nothing or opening.
    #[test]
    fn an_attachment_past_its_retention_shows_unavailable() {
        let gone = CardStatus::Failed("E_ATTACHMENT_MISSING".to_owned());
        let (text, failed) = card_state_text(Some(&gone), false, true).expect("a state line");
        assert!(
            !failed,
            "expiry is expected, so the muted tone, not the danger one"
        );
        assert_eq!(text, t("history.attachmentExpired"));
        assert_eq!(text, "This file is no longer available.");
        assert!(!text.contains("E_ATTACHMENT"), "never the raw code");
        // A file that is missing from a row nobody shared is a failure, said in words.
        let (other, failed) = card_state_text(Some(&gone), false, false).expect("a state line");
        assert!(failed);
        assert_eq!(other, "This file is no longer on the host.");
        for (code, words) in [
            ("E_BLOB_HASH", "Could not open this file. Try again."),
            ("E_NETWORK", "Could not open this file. Try again."),
            ("E_SAVE", "Could not save this file. Try again."),
        ] {
            let status = CardStatus::Failed(code.to_owned());
            let (text, failed) = card_state_text(Some(&status), false, false).expect("a line");
            assert_eq!((text.as_str(), failed), (words, true));
        }
        // Another failure of a shared row is still a failure.
        let broken = CardStatus::Failed("E_BLOB_HASH".to_owned());
        assert!(card_state_text(Some(&broken), false, true).is_some_and(|(_, f)| f));
        assert_eq!(
            card_state_text(Some(&CardStatus::Loading), false, true),
            Some((t("shell.attachment.opening").to_owned(), false))
        );
        assert_eq!(card_state_text(None, false, true), None);
        assert_eq!(
            card_state_text(None, true, false),
            Some((t("shell.attachment.tooLarge").to_owned(), false))
        );
    }

    #[test]
    fn a_file_is_over_the_cap_only_past_25_mb() {
        assert!(!over_the_cap(25 * 1024 * 1024));
        assert!(over_the_cap(25 * 1024 * 1024 + 1));
    }

    /// Attachments.tsx `attachFiles`: the toast needs a file over the cap and a batch the tray still takes.
    #[test]
    fn the_over_the_cap_toast_needs_a_batch_that_fits_the_tray() {
        let big = ATTACHMENT_CAP + 1;
        assert!(raises_over_cap_toast(&[big], 0));
        assert!(!raises_over_cap_toast(&[1, 2], 0), "nothing over the cap");
        assert!(!raises_over_cap_toast(&[big], MAX_ATTACHMENTS), "no room");
        assert!(raises_over_cap_toast(&[big], MAX_ATTACHMENTS - 1));
    }

    fn fixed(width: f32, height: f32) -> Card {
        Card {
            element: Box::new(|_| div().into_any_element()),
            width,
            height: Some(height),
        }
    }

    /// The regular density's `--row-gap`.
    const GAP: f32 = 2.0;

    #[test]
    fn cards_wrap_like_a_flex_row_with_the_row_gap() {
        // An image and a file card fit one 870px line; the file card stretches to the image's 210px.
        let (_, h) = wrap(
            vec![
                fixed(IMAGE_W, 210.0),
                Card {
                    element: Box::new(|_| div().into_any_element()),
                    width: FILE_W,
                    height: None,
                },
            ],
            870.0,
            GAP,
        );
        assert_eq!(h, 210.0);
        // Nine images at 870px: three a line (3 * 280 + 2 * 2 = 844), three lines.
        let (_, h) = wrap((0..9).map(|_| fixed(IMAGE_W, 210.0)).collect(), 870.0, GAP);
        assert_eq!(h, 3.0 * 210.0 + 2.0 * GAP);
        // Task 19b: the compact density's `--row-gap` is 0, so the lines touch.
        let compact = f32::from(dilla_desktop_ui::metrics::Density::Compact.row_gap());
        let (_, h) = wrap(
            (0..9).map(|_| fixed(IMAGE_W, 210.0)).collect(),
            870.0,
            compact,
        );
        assert_eq!(h, 3.0 * 210.0);
        // A file card alone is its own height.
        let (_, h) = wrap(
            vec![Card {
                element: Box::new(|_| div().into_any_element()),
                width: FILE_W,
                height: None,
            }],
            870.0,
            GAP,
        );
        assert_eq!(h, file_card_height());
    }
}
