//! The add dialog (interface spec, Adding a sound; server spec § 6, Adding): the existing `Dialog`, 400px wide, titled
//! "Add sound" with the line "Everyone in {server} can play it in a call.", in two steps and one button row (Cancel and a
//! primary "Add sound", disabled until the sound can be added).
//!
//! 1. **Choose a file**: a dashed drop area (an upload glyph, "Drop an audio file here", "Choose file") and the formats
//!    line. A file dropped anywhere on the dialog counts. A file that cannot be read keeps this step and says so in
//!    `--danger` under the drop area.
//! 2. **Trim, icon and name**: the file row with "Replace", the [`super::waveform`], the play button with the range and
//!    the length against 10 s, the icon button with its popover of 24 icons, the name field (filled from the file's name
//!    without its extension, at most 24 characters, with a counter), and the note.
//!
//! The picked file stays in memory: it is read into a [`Zeroizing`] buffer, decoded off the UI thread, and the decoded
//! samples are zeroized when the dialog closes or the file is replaced. The canonical clip is made at the press of "Add sound", held in a
//! [`Zeroizing`] buffer and handed to the client. Nothing here logs.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use dilla_client::features::soundboard::{AddError, NewSound, name_key, normalise_name};
use dilla_client::state::{AppState, CommunityId};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::{Dialog, InitialFocus};
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::toast::show_toast_in;
use dilla_desktop_ui::icon::Icon;
use dilla_desktop_ui::metrics::{focus_ring, shadow_menu};
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, font, radius, text};
use gpui::{
    AnyElement, App, AppContext, Bounds, Entity, ExternalPaths, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Pixels, StatefulInteractiveElement, Styled,
    Subscription, Window, WindowId, anchored, deferred, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use zeroize::{Zeroize, Zeroizing};

use super::clip::{self, DecodeError, Decoded, MAX_INPUT_BYTES, Selection};
use super::waveform::{self, Drag, Handle, WaveHandlers, WaveView};
use super::{m, ui_mut, ui_of};
use crate::strings::{t, tf};

/// The 24 icons a sound may carry, in the popover's order (interface spec, Icon).
pub const ICONS: [&str; 24] = [
    "megaphone",
    "bell",
    "music",
    "drum",
    "zap",
    "flame",
    "star",
    "heart",
    "smile",
    "frown",
    "trophy",
    "thumbs-up",
    "thumbs-down",
    "clock",
    "crown",
    "gift",
    "sparkles",
    "bug",
    "wind",
    "disc",
    "arrow-up",
    "activity",
    "x",
    "check",
];

/// A new sound's icon: the megaphone, the picker's first (docs/design/signal/voice-panel/png/add-sound.png).
pub const DEFAULT_ICON: &str = "megaphone";

/// The icon named `name`, or the speaker for a name that is not one of the app's icons (what a tile shows for an icon
/// it does not know).
pub fn icon_of(name: &str) -> IconName {
    IconName::ALL
        .iter()
        .copied()
        .find(|i| i.name() == name)
        .unwrap_or(IconName::Volume2)
}

/// The longest name, in characters (spec § Limits).
pub const NAME_MAX: usize = 24;

/// The dialog's step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Choose,
    Trim,
}

/// The dialog's focus handles.
pub struct AddFocus {
    pub choose: FocusHandle,
    pub icon: FocusHandle,
    pub wave: FocusHandle,
    pub start: FocusHandle,
    pub end: FocusHandle,
    pub play: FocusHandle,
    pub cells: Vec<FocusHandle>,
}

/// The add dialog's state.
pub struct AddDialog {
    pub community: CommunityId,
    /// The call the dialog was opened in: a successful add opens the picker again only while this device is in it.
    call_id: Option<[u8; 16]>,
    pub step: Step,
    pub file_name: String,
    decoded: Option<Arc<Decoded>>,
    peaks: Vec<f32>,
    pub selection: Selection,
    pub duration_ms: u32,
    pub icon: &'static str,
    pub name: Entity<InputState>,
    _name_events: Subscription,
    /// The name the field is set to at the next draw (a decode answered off the window).
    pending_name: Option<String>,
    /// Focus moves to the name field at the next draw (step 2 opened).
    focus_name: bool,
    pub unreadable: bool,
    pub adding: bool,
    /// Why the last add did not land, in the spec's words.
    pub error: Option<String>,
    pub icon_open: bool,
    pub icon_sel: usize,
    drag: Option<Drag>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The preview of the selection: when it started, from where, for how long.
    playing: Option<(Instant, u32, u32)>,
    /// Counts the files picked: a decode that answers after a newer pick is dropped.
    seq: u64,
    pub focus: AddFocus,
}

impl Drop for AddDialog {
    fn drop(&mut self) {
        self.forget_samples();
    }
}

impl AddDialog {
    /// Zeroizes the decoded file and its bars and lets them go: at the close and at every replacement of the file (a
    /// newer decode, a failed one, "Replace"). The decoded samples are the plaintext of a sound that would become an
    /// end-to-end encrypted asset. A copy still held elsewhere (a preview being made) is zeroized by `Decoded`'s own
    /// drop when it goes.
    fn forget_samples(&mut self) {
        if let Some(d) = self.decoded.take()
            && let Ok(mut d) = Arc::try_unwrap(d)
        {
            d.mono.zeroize();
        }
        self.peaks.zeroize();
        self.peaks.clear();
    }

    /// The dialog holds decoded samples (tests: a replacement lets them go).
    pub fn has_samples(&self) -> bool {
        self.decoded.is_some()
    }

    /// The name as typed.
    pub fn name_value(&self, cx: &App) -> String {
        self.name.read(cx).value().to_string()
    }
}

/// The name check (Review Focus 2): `name` names a sound of `community`'s catalog already, compared after NFC, trimming
/// and case folding (`name_key`).
pub fn taken(state: &AppState, community: CommunityId, name: &str) -> bool {
    let key = name_key(name);
    state
        .soundboard
        .catalogs
        .get(&community)
        .is_some_and(|c| c.entries.iter().any(|e| name_key(&e.name) == key))
}

/// Whether the dialog's sound can be added now.
pub fn can_add(state: &AppState, d: &AddDialog, cx: &App) -> bool {
    let name = d.name_value(cx);
    d.step == Step::Trim
        && d.decoded.is_some()
        && !d.adding
        && !waveform::too_long(d.selection)
        && d.selection.end_ms.saturating_sub(d.selection.start_ms) >= clip::MIN_CLIP_MS
        && normalise_name(&name).is_some_and(|n| n.chars().count() <= NAME_MAX)
        && !taken(state, d.community, &name)
}

/// Opens the add dialog over `window`'s picker, for `community`.
pub fn open(w: WindowId, community: CommunityId, window: &mut Window, cx: &mut App) {
    let name = cx.new(|cx| InputState::new(window, cx));
    let events = cx.subscribe(&name, move |_, event: &InputEvent, cx| match event {
        InputEvent::Change => {
            if let Some(d) = ui_mut(w, cx).add.as_mut() {
                d.error = None;
            }
            cx.refresh_windows();
        }
        InputEvent::PressEnter { .. } => submit(w, cx),
        _ => {}
    });
    let focus = AddFocus {
        choose: cx.focus_handle().tab_stop(true),
        icon: cx.focus_handle().tab_stop(true),
        wave: cx.focus_handle().tab_stop(true),
        start: cx.focus_handle().tab_stop(true),
        end: cx.focus_handle().tab_stop(true),
        play: cx.focus_handle().tab_stop(true),
        cells: (0..ICONS.len()).map(|_| cx.focus_handle()).collect(),
    };
    let call_id = crate::screens::voice::ui_of(w, cx).and_then(|u| u.state.voice.call.call_id);
    ui_mut(w, cx).add = Some(AddDialog {
        community,
        call_id,
        step: Step::Choose,
        file_name: String::new(),
        decoded: None,
        peaks: Vec::new(),
        selection: Selection {
            start_ms: 0,
            end_ms: 0,
        },
        duration_ms: 0,
        icon: DEFAULT_ICON,
        name,
        _name_events: events,
        pending_name: None,
        focus_name: false,
        unreadable: false,
        adding: false,
        error: None,
        icon_open: false,
        icon_sel: 0,
        drag: None,
        bounds: Rc::new(Cell::new(None)),
        playing: None,
        seq: 0,
        focus,
    });
    cx.refresh_windows();
}

/// Closes the dialog (Cancel, Escape, the close button): the picker shows again. Its decoded samples are zeroized.
pub fn close(w: WindowId, cx: &mut App) {
    let was_playing = ui_of(w, cx)
        .and_then(|u| u.add.as_ref())
        .is_some_and(|d| d.playing.is_some());
    if ui_of(w, cx)
        .and_then(|u| u.add.as_ref())
        .is_some_and(|d| d.adding)
    {
        return;
    }
    if was_playing {
        super::stop_preview(w, cx);
    }
    ui_mut(w, cx).add = None;
    cx.refresh_windows();
}

/// The MIME type the decoders are hinted with, from the file's extension (they probe the bytes either way).
fn mime_of(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("mp3") => "audio/mpeg",
        Some("ogg" | "oga" | "opus") => "audio/ogg",
        Some("wav" | "wave") => "audio/wav",
        Some("flac") => "audio/flac",
        _ => "",
    }
}

/// Opens the system's file picker; the file picked is decoded into step 2.
fn choose(w: WindowId, cx: &mut App) {
    let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
        files: true,
        directories: false,
        multiple: false,
        prompt: None,
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(paths))) = rx.await else {
            return;
        };
        if let Some(path) = paths.into_iter().next() {
            cx.update(|cx| load_path(w, path, cx));
        }
    })
    .detach();
}

/// Reads `path` (refused over 50 MB before it is read) and decodes it off the UI thread.
fn load_path(w: WindowId, path: PathBuf, cx: &mut App) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mime = mime_of(&path);
    let read = move || -> Result<Zeroizing<Vec<u8>>, DecodeError> {
        let len = std::fs::metadata(&path)
            .map_err(|_| DecodeError::Unreadable)?
            .len();
        if len > MAX_INPUT_BYTES as u64 {
            return Err(DecodeError::TooLarge);
        }
        std::fs::read(&path)
            .map(Zeroizing::new)
            .map_err(|_| DecodeError::Unreadable)
    };
    decode(w, name, mime, Box::new(read), cx);
}

/// Tests (feature `test-hooks`): `bytes` picked as a file called `name`, through the same decode as a pick or a drop.
#[cfg(feature = "test-hooks")]
pub fn load_bytes(w: WindowId, name: &str, bytes: Vec<u8>, cx: &mut App) {
    let mime = mime_of(Path::new(name));
    let bytes = Zeroizing::new(bytes);
    decode(w, name.to_owned(), mime, Box::new(move || Ok(bytes)), cx);
}

type Read = Box<dyn FnOnce() -> Result<Zeroizing<Vec<u8>>, DecodeError> + Send>;

fn decode(w: WindowId, file_name: String, mime: &'static str, read: Read, cx: &mut App) {
    let Some(d) = ui_mut(w, cx).add.as_mut() else {
        return;
    };
    if d.adding {
        return;
    }
    d.seq += 1;
    let seq = d.seq;
    let task = cx.background_executor().spawn(async move {
        let bytes = read()?;
        let decoded = clip::decode_file(Arc::new(bytes), mime)?;
        let peaks = clip::waveform(&decoded, m::WAVE_BARS);
        Ok::<_, DecodeError>((decoded, peaks))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| decoded(w, seq, file_name, result, cx));
    })
    .detach();
}

/// The file's name without its extension, cut to [`NAME_MAX`] characters: the name the field starts with.
pub fn name_from_file(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    stem.trim().chars().take(NAME_MAX).collect()
}

fn decoded(
    w: WindowId,
    seq: u64,
    file_name: String,
    result: Result<(Decoded, Vec<f32>), DecodeError>,
    cx: &mut App,
) {
    let Some(d) = ui_of(w, cx).and_then(|u| u.add.as_ref()) else {
        return;
    };
    if d.seq != seq {
        return;
    }
    // The file this one replaces goes: its preview stops and its samples are zeroized.
    if d.playing.is_some() {
        super::stop_preview(w, cx);
    }
    let Some(d) = ui_mut(w, cx).add.as_mut() else {
        return;
    };
    d.playing = None;
    d.forget_samples();
    match result {
        Ok((decoded, mut peaks)) => {
            // The bars are drawn against the file's own loudest part.
            let top = peaks.iter().fold(0f32, |a, p| a.max(*p)).max(1e-6);
            d.peaks = peaks.iter().map(|p| p / top).collect();
            peaks.zeroize();
            d.duration_ms = decoded.duration_ms;
            d.selection = waveform::initial(decoded.duration_ms);
            d.decoded = Some(Arc::new(decoded));
            d.pending_name = Some(name_from_file(&file_name));
            d.file_name = file_name;
            d.step = Step::Trim;
            d.unreadable = false;
            d.error = None;
            d.focus_name = true;
        }
        Err(_) => {
            d.step = Step::Choose;
            d.unreadable = true;
        }
    }
    cx.refresh_windows();
}

/// "Replace": back to step 1; the decoded file goes (zeroized), and its preview stops.
fn replace(w: WindowId, cx: &mut App) {
    let Some(d) = ui_of(w, cx).and_then(|u| u.add.as_ref()) else {
        return;
    };
    if d.adding {
        return;
    }
    if d.playing.is_some() {
        super::stop_preview(w, cx);
    }
    if let Some(d) = ui_mut(w, cx).add.as_mut() {
        d.forget_samples();
        d.step = Step::Choose;
        d.unreadable = false;
        d.error = None;
        d.playing = None;
    }
    cx.refresh_windows();
}

/// The selection levelled, as 16-bit samples, for the preview (it sounds as the added sound will).
fn selection_samples(decoded: &Decoded, sel: Selection) -> Option<Arc<[i16]>> {
    let per_ms = (dilla_client::features::soundboard::clip::SAMPLE_RATE / 1000) as usize;
    let start = (sel.start_ms as usize * per_ms).min(decoded.mono.len());
    let end = (sel.end_ms as usize * per_ms).min(decoded.mono.len());
    if end <= start {
        return None;
    }
    let mut part = Zeroizing::new(decoded.mono[start..end].to_vec());
    clip::level(&mut part);
    Some(
        part.iter()
            .map(|s| (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16)
            .collect(),
    )
}

/// Plays the selection to this device only (the round button, Space on the waveform).
fn play_selection(w: WindowId, cx: &mut App) {
    let Some(d) = ui_of(w, cx).and_then(|u| u.add.as_ref()) else {
        return;
    };
    let Some(decoded) = d.decoded.clone() else {
        return;
    };
    let sel = d.selection;
    let Some(samples) = selection_samples(&decoded, sel) else {
        return;
    };
    super::preview_clip(w, samples, cx);
    if let Some(d) = ui_mut(w, cx).add.as_mut() {
        d.playing = Some((
            Instant::now(),
            sel.start_ms,
            sel.end_ms.saturating_sub(sel.start_ms),
        ));
    }
    cx.refresh_windows();
}

/// "Add sound": the canonical clip of the selection, levelled, then the client's add. Success closes the dialog, shows
/// the picker again with the new sound flashed once and toasts "Added {name}"; a failure keeps everything entered and
/// says why.
pub fn submit(w: WindowId, cx: &mut App) {
    let Some(state) = crate::screens::voice::ui_of(w, cx).map(|u| u.state.clone()) else {
        return;
    };
    let Some(d) = ui_of(w, cx).and_then(|u| u.add.as_ref()) else {
        return;
    };
    if !can_add(&state, d, cx) {
        return;
    }
    let Some(decoded) = d.decoded.clone() else {
        return;
    };
    let Some(name) = normalise_name(&d.name_value(cx)) else {
        return;
    };
    let (community, call_id, icon, sel) = (d.community, d.call_id, d.icon.to_owned(), d.selection);
    let (wav, duration_ms) = match clip::canonical(&decoded, sel) {
        Ok((wav, ms)) => (Zeroizing::new(wav), ms),
        Err(_) => {
            if let Some(d) = ui_mut(w, cx).add.as_mut() {
                d.error = Some(t("soundboard.add.tooLong").to_owned());
            }
            cx.refresh_windows();
            return;
        }
    };
    let mut wav = wav;
    let sound = NewSound {
        clip: std::mem::take(&mut *wav),
        name: name.clone(),
        icon,
        duration_ms,
    };
    if let Some(d) = ui_mut(w, cx).add.as_mut() {
        d.adding = true;
        d.error = None;
        d.icon_open = false;
    }
    cx.refresh_windows();
    let answer = super::add_sound(w, community, sound, cx);
    cx.spawn(async move |cx| {
        let result = answer.await;
        cx.update(|cx| added(w, (community, call_id), name, result, cx));
    })
    .detach();
}

/// The words of a failed add (server spec § 6).
pub fn add_error_text(e: AddError, name: &str) -> String {
    match e {
        AddError::Limit => t("soundboard.add.limit").to_owned(),
        AddError::TooLarge => t("soundboard.add.tooLarge").to_owned(),
        AddError::Forbidden => t("soundboard.add.forbidden").to_owned(),
        AddError::NameTaken => tf("soundboard.add.taken", &[("name", name)]),
        AddError::Clock => t("soundboard.add.clock").to_owned(),
        AddError::Blocked(_) | AddError::Other => t("privateResult.failed").to_owned(),
    }
}

/// The add's answer. `call`: the community and the call the dialog was opened in. On success the picker opens again (and
/// takes the focus, so Escape closes it) only while this device is still in that call of that community: an answer that
/// arrives after the call was left, or in another call, opens nothing there.
fn added(
    w: WindowId,
    call: (CommunityId, Option<[u8; 16]>),
    name: String,
    result: Result<dilla_client::features::soundboard::AssetId, AddError>,
    cx: &mut App,
) {
    match result {
        Ok(asset) => {
            let same_call = crate::screens::voice::ui_of(w, cx).is_some_and(|u| {
                let now = &u.state.voice.call;
                now.community == Some(call.0) && now.call_id.is_some() && now.call_id == call.1
            });
            let ui = ui_mut(w, cx);
            ui.add = None;
            // The picker stayed open under the dialog; in another call it closes with it.
            ui.open = same_call;
            ui.focus_picker = same_call;
            if same_call {
                ui.flash = Some((asset, Instant::now()));
            }
            show_toast_in(Some(w), tf("soundboard.add.added", &[("name", &name)]), cx);
        }
        Err(e) => {
            if let Some(d) = ui_mut(w, cx).add.as_mut() {
                d.adding = false;
                d.error = Some(add_error_text(e, &name));
            }
        }
    }
    cx.refresh_windows();
}

/// The icon popover's next cell for `key` from `i` (eight a row, no wrapping), or `None` when the key is not its.
pub fn icon_next(key: &str, i: usize) -> Option<usize> {
    let (n, cols) = (ICONS.len(), m::ICON_COLS);
    Some(match key {
        "right" => (i + 1).min(n - 1),
        "left" => i.saturating_sub(1),
        "down" if i + cols < n => i + cols,
        "up" if i >= cols => i - cols,
        "down" | "up" => i,
        "home" => 0,
        "end" => n - 1,
        _ => return None,
    })
}

fn set_icon_open(w: WindowId, open: bool, window: &mut Window, cx: &mut App) {
    let Some(d) = ui_mut(w, cx).add.as_mut() else {
        return;
    };
    d.icon_open = open;
    let target = if open {
        d.icon_sel = ICONS.iter().position(|i| *i == d.icon).unwrap_or(0);
        d.focus.cells[d.icon_sel].clone()
    } else {
        d.focus.icon.clone()
    };
    window.defer(cx, move |window, cx| target.focus(window, cx));
    cx.refresh_windows();
}

fn pick_icon(w: WindowId, i: usize, window: &mut Window, cx: &mut App) {
    if let Some(d) = ui_mut(w, cx).add.as_mut() {
        d.icon = ICONS[i.min(ICONS.len() - 1)];
    }
    set_icon_open(w, false, window, cx);
}

fn on_wave_key(
    w: WindowId,
    handle: Option<Handle>,
    e: &gpui::KeyDownEvent,
    window: &mut Window,
    cx: &mut App,
) {
    let k = &e.keystroke;
    match handle {
        Some(h) => {
            let step = if k.modifiers.shift {
                m::STEP_SHIFT_MS
            } else {
                m::STEP_MS
            };
            let delta = match k.key.as_str() {
                "right" | "up" => i64::from(step),
                "left" | "down" => -i64::from(step),
                _ => return,
            };
            cx.stop_propagation();
            if let Some(d) = ui_mut(w, cx).add.as_mut() {
                d.selection = waveform::nudge(d.selection, h, delta, d.duration_ms);
            }
            window.refresh();
        }
        None => {
            if k.key == "space" && !k.modifiers.modified() {
                cx.stop_propagation();
                play_selection(w, cx);
            }
        }
    }
}

/// The dialog of `window`, while open.
pub fn draw(
    w: WindowId,
    state: &AppState,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let d = ui_of(w, cx)?.add.as_ref()?;
    let server = state
        .communities
        .iter()
        .find(|c| c.id == d.community)
        .map(|c| c.name.clone())
        .unwrap_or_default();
    // What a decode answered off the window, applied now that there is one.
    let (pending, focus_name, name_input) = (d.pending_name.clone(), d.focus_name, d.name.clone());
    if let Some(name) = pending {
        name_input.update(cx, |s, cx| s.set_value(name, window, cx));
    }
    if focus_name {
        let target = name_input.read(cx).focus_handle(cx);
        window.defer(cx, move |window, cx| target.focus(window, cx));
    }
    if let Some(d) = ui_mut(w, cx).add.as_mut() {
        d.pending_name = None;
        d.focus_name = false;
        // The preview's playhead ends with the selection's length.
        if d.playing
            .is_some_and(|(at, _, len)| at.elapsed() >= Duration::from_millis(u64::from(len)))
        {
            d.playing = None;
        }
    }
    let d = ui_of(w, cx)?.add.as_ref()?;
    let can = can_add(state, d, cx);
    let adding = d.adding;
    let lh = |size| root_line_height(size);
    let lead = line(
        tf("soundboard.add.lead", &[("server", &server)]),
        text::UI,
        lh(text::UI),
        color::FG_2,
    );
    let body = match d.step {
        Step::Choose => choose_step(w, d),
        Step::Trim => trim_step(w, state, d, window, cx),
    };
    let mut body = div()
        .id("add-sound-body")
        .debug_selector(|| "add-sound-dialog".to_owned())
        .flex()
        .flex_col()
        .gap(px(m::DIALOG_GAP))
        .on_drop(move |paths: &ExternalPaths, _, cx| {
            if let Some(path) = paths.paths().first().cloned() {
                load_path(w, path, cx);
            }
        })
        .child(body);
    if let Some(error) = d.error.clone() {
        body = body.child(
            div()
                .id("add-sound-error")
                .debug_selector(|| "add-sound-error".to_owned())
                .a11y(Role::Alert, error.clone())
                .live(Live::Assertive)
                .child(line(error, text::UI, lh(text::UI), color::DANGER)),
        );
    }
    let label = if adding {
        t("soundboard.add.adding")
    } else {
        t("soundboard.add.title")
    };
    let mut submit_btn = Button::new("add-sound-submit-button", label)
        .variant(ButtonVariant::Accent)
        .size(ButtonSize::Dialog)
        .disabled(!can);
    if adding {
        submit_btn = submit_btn.icon(IconName::Loader);
    }
    let submit_btn = submit_btn.on_click(move |_, _, cx| submit(w, cx));
    let initial = match d.step {
        Step::Choose => InitialFocus::Handle(d.focus.choose.clone()),
        Step::Trim => InitialFocus::Handle(d.name.read(cx).focus_handle(cx)),
    };
    Some(
        Dialog::new(
            "add-sound-dialog",
            t("soundboard.add.title"),
            t("soundboard.add.cancel"),
        )
        .width(m::DIALOG_W)
        .can_close(!adding)
        .initial_focus(initial)
        .description(lead)
        // The header close button (add-sound.png): closes as Cancel and Escape do, and not while adding.
        .trail(
            div().debug_selector(|| "add-sound-close".to_owned()).child(
                IconButton::new("add-sound-close-button", IconName::X, t("dialog.close"))
                    .size(IconButtonSize::S28)
                    .disabled(adding)
                    .on_click(move |_, _, cx| close(w, cx)),
            ),
        )
        .body(body)
        .footer(
            div()
                .debug_selector(|| "add-sound-submit".to_owned())
                .child(submit_btn),
        )
        .on_close(move |_, cx| close(w, cx))
        .into_any_element(),
    )
}

fn choose_step(w: WindowId, d: &AddDialog) -> AnyElement {
    let lh = root_line_height;
    let drop = div()
        .id("add-sound-drop")
        .debug_selector(|| "add-sound-drop".to_owned())
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(m::DROP_GAP))
        .h(px(m::DROP_H))
        .border_1()
        .border_dashed()
        .border_color(color::LINE_STRONG)
        .rounded(radius::LG)
        .child(
            Icon::new(IconName::Upload)
                .size(px(m::DROP_GLYPH))
                .color(color::FG_2),
        )
        .child(
            line(t("soundboard.add.drop"), text::UI, lh(text::UI), color::FG)
                .weight(font::WEIGHT_LABEL),
        )
        .child(
            div()
                .id("add-sound-choose")
                .debug_selector(|| "add-sound-choose".to_owned())
                .track_focus(&d.focus.choose)
                .a11y(Role::Button, t("soundboard.add.choose"))
                .cursor_pointer()
                .px(px(m::ADD_PAD_X))
                .h(px(m::ADD_H))
                .flex()
                .items_center()
                .border_1()
                .border_color(color::CONTROL_EDGE_FIELD)
                .rounded(radius::MD)
                .hover(|s| s.bg(color::HOVER_ACTION))
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(line(
                    t("soundboard.add.choose"),
                    text::XS,
                    lh(text::XS),
                    color::FG_BODY,
                ))
                .on_click(move |_, _, cx| choose(w, cx))
                .on_key_down(move |e, _, cx| {
                    let k = &e.keystroke;
                    if matches!(k.key.as_str(), "enter" | "space") && !k.modifiers.modified() {
                        cx.stop_propagation();
                        choose(w, cx);
                    }
                }),
        );
    let mut col = div().flex().flex_col().gap(px(m::ROW_GAP)).child(drop);
    if d.unreadable {
        col = col.child(
            div()
                .id("add-sound-unreadable")
                .debug_selector(|| "add-sound-unreadable".to_owned())
                .a11y(Role::Alert, t("soundboard.add.unreadable"))
                .child(line(
                    t("soundboard.add.unreadable"),
                    text::UI,
                    lh(text::UI),
                    color::DANGER,
                )),
        );
    }
    col.child(line(
        t("soundboard.add.formats"),
        text::META,
        lh(text::META),
        color::FG_3,
    ))
    .into_any_element()
}

/// "m:ss" of `ms`, the file row's length.
fn length_of(ms: u32) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

fn trim_step(
    w: WindowId,
    state: &AppState,
    d: &AddDialog,
    window: &mut Window,
    cx: &App,
) -> AnyElement {
    let lh = root_line_height;
    let sel = d.selection;
    let long = waveform::too_long(sel);
    let file_row =
        div()
            .flex()
            .items_center()
            .gap(px(m::ROW_GAP))
            .child(
                Icon::new(IconName::File)
                    .size(px(m::FILE_GLYPH))
                    .color(color::FG_2),
            )
            .child(div().flex_1().min_w_0().child(
                line(d.file_name.clone(), text::UI, lh(text::UI), color::FG_BODY).ellipsis(),
            ))
            .child(line(
                length_of(d.duration_ms),
                text::META,
                lh(text::META),
                color::FG_3,
            ))
            .child(
                div()
                    .id("add-sound-replace")
                    .debug_selector(|| "add-sound-replace".to_owned())
                    .a11y(Role::Button, t("soundboard.add.replace"))
                    .tab_index(0)
                    .cursor_pointer()
                    .focus_visible(|s| s.shadow(focus_ring()))
                    .child(line(
                        t("soundboard.add.replace"),
                        text::META,
                        lh(text::META),
                        color::ACCENT,
                    ))
                    .on_click(move |_, _, cx| replace(w, cx)),
            );
    let playhead = d.playing.map(|(at, from, len)| {
        let gone = at.elapsed().as_millis().min(u128::from(len)) as u32;
        from + gone
    });
    if d.playing.is_some() && !cx.reduce_motion() {
        window.request_animation_frame();
    }
    let wave = waveform::draw(
        WaveView {
            peaks: &d.peaks,
            sel,
            duration_ms: d.duration_ms,
            playhead,
        },
        WaveHandlers {
            focus: d.focus.wave.clone(),
            start: d.focus.start.clone(),
            end: d.focus.end.clone(),
            bounds: d.bounds.clone(),
            on_press: Rc::new(move |ms, window, cx| {
                if let Some(d) = ui_mut(w, cx).add.as_mut() {
                    let slop = waveform::ms_at(
                        m::HANDLE_W,
                        d.bounds.get().map_or(1.0, |b| f32::from(b.size.width)),
                        d.duration_ms,
                    );
                    let grabbed = waveform::grab(d.selection, ms, slop);
                    d.selection = waveform::dragged(d.selection, grabbed, ms, d.duration_ms);
                    d.drag = Some(grabbed);
                }
                window.refresh();
            }),
            on_drag: Rc::new(move |ms, window, cx| {
                if let Some(d) = ui_mut(w, cx).add.as_mut()
                    && let Some(drag) = d.drag
                {
                    d.selection = waveform::dragged(d.selection, drag, ms, d.duration_ms);
                    window.refresh();
                }
            }),
            on_release: Rc::new(move |_, cx| {
                if let Some(d) = ui_mut(w, cx).add.as_mut() {
                    d.drag = None;
                }
            }),
            on_key: Rc::new(move |h, e, window, cx| on_wave_key(w, h, e, window, cx)),
            start_label: t("soundboard.add.start"),
            end_label: t("soundboard.add.end"),
        },
    );
    let length = sel.end_ms.saturating_sub(sel.start_ms);
    let under = div()
        .flex()
        .items_center()
        .gap(px(m::ROW_GAP))
        .child(
            div()
                .id("add-sound-play")
                .debug_selector(|| "add-sound-play".to_owned())
                .a11y(Role::Button, t("soundboard.add.playSelection"))
                .track_focus(&d.focus.play)
                .flex()
                .items_center()
                .justify_center()
                .size(px(m::PLAY_BTN))
                .rounded(radius::PILL)
                .border_1()
                .border_color(color::CONTROL_EDGE_FIELD)
                .cursor_pointer()
                .hover(|s| s.bg(color::HOVER_ACTION))
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(
                    Icon::new(IconName::Play)
                        .size(px(m::PLAY_GLYPH))
                        .color(color::FG),
                )
                .on_click(move |_, _, cx| play_selection(w, cx)),
        )
        .child(line(
            tf(
                "soundboard.add.range",
                &[
                    ("start", &waveform::clock(sel.start_ms)),
                    ("end", &waveform::clock(sel.end_ms)),
                ],
            ),
            text::UI,
            lh(text::UI),
            color::FG_BODY,
        ))
        .child(div().flex_1())
        .child(
            div()
                .debug_selector(|| "add-sound-length".to_owned())
                .child(line(
                    tf(
                        "soundboard.add.length",
                        &[("length", &waveform::seconds(length))],
                    ),
                    text::META,
                    lh(text::META),
                    if long { color::WARN } else { color::FG_3 },
                )),
        );
    let name = d.name_value(cx);
    let count = name.chars().count();
    let name_focused = d.name.read(cx).focus_handle(cx).is_focused(window);
    let icon_btn = div()
        .relative()
        .flex_none()
        .child(
            div()
                .id("add-sound-icon")
                .debug_selector(|| "add-sound-icon".to_owned())
                .a11y(Role::Button, t("soundboard.add.icon"))
                .aria_expanded(d.icon_open)
                .track_focus(&d.focus.icon)
                .flex()
                .items_center()
                .justify_center()
                .size(px(m::ICON_BTN))
                .rounded(radius::MD)
                .border_1()
                .border_color(if d.icon_open {
                    color::ACCENT
                } else {
                    color::CONTROL_EDGE_FIELD
                })
                .bg(color::BG_2)
                .cursor_pointer()
                .focus_visible(|s| s.shadow(focus_ring()))
                .child(
                    Icon::new(icon_of(d.icon))
                        .size(px(m::ICON_BTN_GLYPH))
                        .color(color::FG),
                )
                .on_click(move |_, window, cx| {
                    let open = ui_of(w, cx)
                        .and_then(|u| u.add.as_ref())
                        .is_some_and(|d| d.icon_open);
                    set_icon_open(w, !open, window, cx);
                })
                .on_key_down(move |e, window, cx| {
                    let k = &e.keystroke;
                    if matches!(k.key.as_str(), "enter" | "space" | "down")
                        && !k.modifiers.modified()
                    {
                        cx.stop_propagation();
                        set_icon_open(w, true, window, cx);
                    }
                }),
        )
        .children(d.icon_open.then(|| icon_popover(w, d)));
    let field = div()
        .id("add-sound-name")
        .debug_selector(|| "add-sound-name".to_owned())
        .flex()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap(px(m::ROW_GAP))
        .h(px(m::NAME_H))
        .px(px(m::NAME_PAD_X))
        .bg(color::BG_2)
        .border_1()
        .border_color(if name_focused {
            color::ACCENT
        } else {
            color::CONTROL_EDGE_FIELD
        })
        .rounded(radius::MD)
        .text_size(text::INPUT)
        .font_family(font::MONO)
        .text_color(color::FG)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(Input::new(&d.name).appearance(false)),
        )
        .child(line(
            format!("{count} / {NAME_MAX}"),
            text::META,
            lh(text::META),
            if count > NAME_MAX {
                color::DANGER
            } else {
                color::FG_3
            },
        ));
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(m::ROW_GAP))
        .child(file_row)
        .child(wave)
        .child(under)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(m::ROW_GAP))
                .child(icon_btn)
                .child(field),
        );
    if taken(state, d.community, &name) {
        let words = tf("soundboard.add.taken", &[("name", name.trim())]);
        col = col.child(
            div()
                .id("add-sound-taken")
                .debug_selector(|| "add-sound-taken".to_owned())
                .a11y(Role::Alert, words.clone())
                .child(line(words, text::UI, lh(text::UI), color::DANGER)),
        );
    }
    let (glyph, tint, words) = if long {
        (
            IconName::TriangleAlert,
            color::WARN,
            t("soundboard.add.tooLong"),
        )
    } else {
        (IconName::Check, color::OK, t("soundboard.add.levelled"))
    };
    col.child(
        div()
            .id("add-sound-note")
            .debug_selector(|| "add-sound-note".to_owned())
            .a11y(Role::Note, words)
            .flex()
            .items_center()
            .gap(px(m::NOTE_GAP))
            .child(Icon::new(glyph).size(px(m::NOTE_GLYPH)).color(tint))
            .child(line(
                words,
                text::UI,
                lh(text::UI),
                if long { color::WARN } else { color::FG_2 },
            )),
    )
    .into_any_element()
}

/// The icon popover under the icon button: 24 icons, eight a row in 30px cells; the chosen one `--accent` on
/// `--accent-soft` with a 1px ring. A press picks and closes; the arrows move, Enter picks, Escape closes.
fn icon_popover(w: WindowId, d: &AddDialog) -> AnyElement {
    let cells = ICONS.iter().enumerate().map(|(i, name)| {
        let chosen = *name == d.icon;
        let selector = format!("add-sound-icon-{name}");
        let mut cell = div()
            .id(("add-sound-icon-cell", i))
            .debug_selector(move || selector.clone())
            .a11y(Role::Button, *name)
            .toggled(chosen)
            .track_focus(&d.focus.cells[i])
            .flex()
            .items_center()
            .justify_center()
            .size(px(m::ICON_CELL))
            .rounded(radius::MD)
            .cursor_pointer()
            .focus_visible(|s| s.shadow(focus_ring()))
            .child(
                Icon::new(icon_of(name))
                    .size(px(m::ICON_CELL_GLYPH))
                    .color(if chosen { color::ACCENT } else { color::FG_2 }),
            )
            .on_click(move |_, window, cx| pick_icon(w, i, window, cx));
        cell = if chosen {
            cell.bg(color::ACCENT_SOFT)
                .border_1()
                .border_color(color::ACCENT)
        } else {
            cell.hover(|s| s.bg(color::HOVER_ACTION))
        };
        cell
    });
    let panel = div()
        .id("add-sound-icon-popover")
        .debug_selector(|| "add-sound-icon-popover".to_owned())
        .a11y(Role::Group, t("soundboard.add.icon"))
        .occlude()
        .p(px(m::ICON_POP_PAD))
        .bg(color::SURFACE_2)
        .border_1()
        .border_color(color::CARD_EDGE)
        .rounded(radius::XL)
        .shadow(shadow_menu())
        .grid()
        .grid_cols(m::ICON_COLS as u16)
        .gap(px(m::ICON_POP_GAP))
        .children(cells)
        // Seasonal effects: the popover is over the snow, at its deferred priority.
        .child(dilla_desktop_ui::ledge::occluder(6))
        .on_key_down(move |e, window, cx| {
            let k = &e.keystroke;
            if k.modifiers.modified() {
                return;
            }
            let Some(d) = ui_of(w, cx).and_then(|u| u.add.as_ref()) else {
                return;
            };
            let from = d.icon_sel;
            let cells = d.focus.cells.clone();
            match k.key.as_str() {
                "escape" => {
                    cx.stop_propagation();
                    set_icon_open(w, false, window, cx);
                }
                "enter" | "space" => {
                    cx.stop_propagation();
                    pick_icon(w, from, window, cx);
                }
                key => {
                    if let Some(next) = icon_next(key, from) {
                        cx.stop_propagation();
                        let target = cells[next].clone();
                        if let Some(d) = ui_mut(w, cx).add.as_mut() {
                            d.icon_sel = next;
                        }
                        target.focus(window, cx);
                        window.refresh();
                    }
                }
            }
        })
        .on_mouse_down_out(move |_, window, cx| set_icon_open(w, false, window, cx));
    div()
        .absolute()
        .top(px(m::ICON_BTN + m::ICON_POP_GAP))
        .left_0()
        .child(deferred(anchored().child(panel)).with_priority(6))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_starts_as_the_files_without_its_extension_and_at_most_24_characters() {
        assert_eq!(name_from_file("vuvuzela_long.mp3"), "vuvuzela_long");
        assert_eq!(
            name_from_file("a really very long sound file name.ogg"),
            "a really very long sound"
        );
    }

    #[test]
    fn the_icon_popover_moves_eight_a_row() {
        assert_eq!(icon_next("right", 0), Some(1));
        assert_eq!(icon_next("down", 0), Some(8));
        assert_eq!(icon_next("down", 20), Some(20));
        assert_eq!(icon_next("up", 3), Some(3));
        assert_eq!(icon_next("enter", 3), None);
    }

    #[test]
    fn every_icon_is_one_of_the_apps() {
        for name in ICONS.iter().chain([&DEFAULT_ICON]) {
            assert_eq!(icon_of(name).name(), *name, "{name}");
        }
    }
}
