//! Setting a picture, for both rows that do it (spec 2026-12-15, Setting a picture): Settings > Profile's picture and Server
//! settings > Overview's icon. A person presses Change (the system's file picker) or drops an image file on the picture; the
//! file is read (at most [`MAX_INPUT_BYTES`] plus one byte), probed, and the crop dialog opens on it. Save crops it, and the
//! client processes, seals, uploads and shares it. A refusal of the file, or a failed save, lands on the row's error line.
//!
//! The state is the window's ([`crate::per_window`]): at most one crop dialog and one error line per window. The decoded
//! preview's images are buried for the GPU when the dialog goes ([`bury`]): GPUI frees a texture only through `drop_image`.
//! Nothing here logs a path, a name or any picture byte.

use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::Client;
use dilla_client::features::avatars::{
    AvatarError, Crop, MAX_INPUT_BYTES, PictureRefused, Probe, RgbaFrame, preview, probe,
};
use dilla_client::state::CommunityId;
use dilla_client::state::avatars::{OwnPicture, SaveStep};
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::avatar::{
    Animate, Avatar, AvatarPicture, AvatarShape, AvatarSize, bury, sweep,
};
use dilla_desktop_ui::components::button::{Button, ButtonVariant};
use dilla_desktop_ui::components::crop_dialog::{CropDialog, CropRect, CropState};
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, radius, text};
use gpui::{
    AnyElement, App, ExternalPaths, InteractiveElement, IntoElement, ParentElement, RenderImage,
    Styled, Window, WindowId, div, px,
};
use zeroize::Zeroizing;

use crate::strings::t;

/// The longest side of the crop view's picture: a still keeps the detail a deep zoom shows; an animation's frames are many,
/// so they are smaller (the stored animation is 128 pixels wide anyway).
const PREVIEW_STILL: u32 = 1024;
const PREVIEW_ANIMATED: u32 = 256;

/// The gap between the picture and its buttons, and between the buttons.
const ROW_GAP: f32 = 10.0;

/// Whose picture is being set.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureOwner {
    /// This account's profile picture.
    Me,
    /// A server's icon (Manage server).
    Server(CommunityId),
}

impl PictureOwner {
    pub fn shape(self) -> AvatarShape {
        match self {
            Self::Me => AvatarShape::Circle,
            Self::Server(_) => AvatarShape::Server,
        }
    }
}

/// The crop dialog's session: the file's bytes, the chosen square and the images the view draws.
struct Session {
    owner: PictureOwner,
    src: Rc<Zeroizing<Vec<u8>>>,
    state: CropState,
    /// The whole picture, still (an animation's first frame).
    still: Arc<RenderImage>,
    /// An animation's frames; drawn unless Reduce Motion is on.
    frames: Option<Arc<RenderImage>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        bury(self.still.clone());
        if let Some(frames) = self.frames.take() {
            bury(frames);
        }
    }
}

#[derive(Default)]
struct Flow {
    session: Option<Session>,
    /// A file is being read, or a save or a removal is running, for this owner.
    busy: Option<PictureOwner>,
    /// The line under the row: the strings key of the last refusal or failure.
    error: Option<(PictureOwner, &'static str)>,
    #[cfg(feature = "test-hooks")]
    test: Option<Rc<TestPictures>>,
}

/// What the flow asked of the client (feature `test-hooks`: what [`TestPictures`] records).
#[cfg(feature = "test-hooks")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    SetOwn {
        crop: CropRect,
        bytes: usize,
    },
    SetIcon {
        community: CommunityId,
        crop: CropRect,
        bytes: usize,
    },
    RemoveOwn,
    RemoveIcon(CommunityId),
}

/// Tests (feature `test-hooks`): the client stands in here. Every command is recorded and answers `answer`; `picked` is the
/// path the system's file picker would have returned (taken by the next Change).
#[cfg(feature = "test-hooks")]
pub struct TestPictures {
    pub ops: std::cell::RefCell<Vec<Op>>,
    pub answer: std::cell::Cell<Result<(), AvatarError>>,
    pub picked: std::cell::RefCell<Option<PathBuf>>,
    /// While set, a save or a removal does not answer until [`finish_held`] (a slow upload).
    pub hold: std::cell::Cell<bool>,
}

#[cfg(feature = "test-hooks")]
impl Default for TestPictures {
    fn default() -> Self {
        Self {
            ops: std::cell::RefCell::new(Vec::new()),
            answer: std::cell::Cell::new(Ok(())),
            picked: std::cell::RefCell::new(None),
            hold: std::cell::Cell::new(false),
        }
    }
}

/// Tests (feature `test-hooks`): `window`'s picture flow acts on `pictures` instead of a client and its picker.
#[cfg(feature = "test-hooks")]
pub fn set_test_pictures(window: WindowId, pictures: Rc<TestPictures>, cx: &mut App) {
    crate::per_window::get_mut::<Flow>(window, cx).test = Some(pictures);
}

/// The automation interface's `picture-sim <what> [arg]` (feature `test-hooks`): the window's picture flow acts on a
/// [`TestPictures`] of its own, so a fixture (which has no client and no system file picker) can be driven through Change, the
/// crop dialog, Save and Remove as a person would.
///
/// - `source`: the next Change picks a generated picture, a 640 x 400 landscape (written to a file of the session's own);
/// - `answer <ok|failed|forbidden|offline|limit|large>`: what a save or a removal answers;
/// - `crop`: the open dialog's chosen square and zoom, `<x> <y> <side> <zoom tenths>` (what the keys moved).
///
/// Answers what the reply carries after `ok` (empty for a setting).
#[cfg(feature = "test-hooks")]
pub fn simulate(
    w: WindowId,
    what: &str,
    arg: Option<&str>,
    cx: &mut App,
) -> Result<String, String> {
    let pictures = match flow(w, cx).and_then(|f| f.test.clone()) {
        Some(t) => t,
        None => {
            let t = Rc::new(TestPictures::default());
            set_test_pictures(w, t.clone(), cx);
            t
        }
    };
    match (what, arg) {
        ("source", None) => {
            let dir =
                std::env::temp_dir().join(format!("dilla-picture-sim-{}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(|e| format!("the picture's directory: {e}"))?;
            let path = dir.join("landscape.png");
            source_picture()
                .save(&path)
                .map_err(|e| format!("the picture: {e}"))?;
            *pictures.picked.borrow_mut() = Some(path);
            Ok(String::new())
        }
        ("crop", None) => {
            let s = flow(w, cx)
                .and_then(|f| f.session.as_ref())
                .ok_or("no crop dialog is open")?;
            let c = s.state.crop();
            Ok(format!(
                "{} {} {} {}",
                c.x,
                c.y,
                c.side,
                (s.state.zoom() * 10.0).round() as i32
            ))
        }
        ("answer", Some(answer)) => {
            pictures.answer.set(match answer {
                "ok" => Ok(()),
                "failed" => Err(AvatarError::Failed),
                "forbidden" => Err(AvatarError::Forbidden),
                "offline" => Err(AvatarError::Offline),
                "limit" => Err(AvatarError::Limit),
                "large" => Err(AvatarError::TooLarge),
                other => return Err(format!("`{other}` is no answer")),
            });
            Ok(String::new())
        }
        _ => Err(format!("`picture-sim {what}` is not a simulation")),
    }
}

/// The picture the simulated Change picks: a 640 x 400 landscape, a sky over a field with a sun, so a crop square (400 high)
/// shows what it keeps and what it drops at both sides.
#[cfg(feature = "test-hooks")]
fn source_picture() -> image::RgbaImage {
    const W: u32 = 640;
    const H: u32 = 400;
    image::RgbaImage::from_fn(W, H, |x, y| {
        let (dx, dy) = (x as f32 - 430.0, y as f32 - 140.0);
        if dx * dx + dy * dy < 60.0 * 60.0 {
            image::Rgba([255, 226, 120, 255])
        } else if y > 260 {
            let band = (x / 40 + y / 40) % 2;
            image::Rgba(if band == 0 {
                [34, 120, 84, 255]
            } else {
                [52, 150, 104, 255]
            })
        } else {
            let t = y as f32 / 260.0;
            image::Rgba([
                (90.0 + 120.0 * t) as u8,
                (140.0 + 60.0 * t) as u8,
                (230.0 - 60.0 * t) as u8,
                255,
            ])
        }
    })
}

fn flow_mut(w: WindowId, cx: &mut App) -> &mut Flow {
    crate::per_window::get_mut::<Flow>(w, cx)
}

fn flow(w: WindowId, cx: &App) -> Option<&Flow> {
    crate::per_window::get::<Flow>(w, cx)
}

enum Via {
    Client(Rc<Client>),
    #[cfg(feature = "test-hooks")]
    Test(Rc<TestPictures>),
}

fn via(w: WindowId, cx: &App) -> Option<Via> {
    #[cfg(feature = "test-hooks")]
    if let Some(t) = flow(w, cx).and_then(|f| f.test.clone()) {
        return Some(Via::Test(t));
    }
    crate::screens::voice::client_of(w, cx).map(Via::Client)
}

/// The key of the line under `owner`'s row, if it has one.
pub fn error_of(w: WindowId, owner: PictureOwner, cx: &App) -> Option<&'static str> {
    flow(w, cx)?
        .error
        .filter(|(o, _)| *o == owner)
        .map(|(_, k)| k)
}

/// Whether a read, a save or a removal of `owner`'s picture is running.
pub fn busy(w: WindowId, owner: PictureOwner, cx: &App) -> bool {
    flow(w, cx).is_some_and(|f| f.busy == Some(owner))
}

// ---- choosing a file --------------------------------------------------------------------------------------------------

/// Opens the system's file picker; the file picked opens the crop dialog (or says why not).
pub fn pick(owner: PictureOwner, window: &mut Window, cx: &mut App) {
    let w = window.window_handle().window_id();
    if flow(w, cx).is_some_and(|f| f.busy.is_some() || f.session.is_some()) {
        return;
    }
    #[cfg(feature = "test-hooks")]
    if let Some(t) = flow(w, cx).and_then(|f| f.test.clone()) {
        let path = t.picked.borrow_mut().take();
        if let Some(path) = path {
            load(w, owner, path, cx);
        }
        return;
    }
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
            cx.update(|cx| load(w, owner, path, cx));
        }
    })
    .detach();
}

/// An image file dropped on the picture: the same as choosing it.
pub fn dropped(owner: PictureOwner, paths: &ExternalPaths, window: &mut Window, cx: &mut App) {
    let w = window.window_handle().window_id();
    if flow(w, cx).is_some_and(|f| f.busy.is_some() || f.session.is_some()) {
        return;
    }
    if let Some(path) = paths.paths().first() {
        load(w, owner, path.clone(), cx);
    }
}

/// What a file turned into off the UI thread: its bytes, its probe and the preview's frames.
type Loaded = (Zeroizing<Vec<u8>>, Probe, Vec<(RgbaFrame, Duration)>);

/// Reads `path` (at most the cap plus one byte), probes it and decodes its preview, off the UI thread.
fn load(w: WindowId, owner: PictureOwner, path: PathBuf, cx: &mut App) {
    let f = flow_mut(w, cx);
    f.busy = Some(owner);
    f.error = None;
    let task = cx.background_executor().spawn(async move {
        let file = std::fs::File::open(&path).map_err(|_| PictureRefused::Undecodable)?;
        let mut bytes = Zeroizing::new(Vec::new());
        file.take(MAX_INPUT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| PictureRefused::Undecodable)?;
        let probed = probe(&bytes)?;
        let longest = if probed.animated {
            PREVIEW_ANIMATED
        } else {
            PREVIEW_STILL
        };
        let frames = preview(&bytes, &probed, longest)?;
        Ok::<Loaded, PictureRefused>((bytes, probed, frames))
    });
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| loaded(w, owner, result, cx));
    })
    .detach();
    cx.refresh_windows();
}

/// `frames` as GPUI draws them: BGRA, each with its delay.
pub(crate) fn render_image(frames: &[(RgbaFrame, Duration)]) -> Option<Arc<RenderImage>> {
    let all: Vec<image::Frame> = frames
        .iter()
        .filter_map(|(rgba, delay)| {
            let mut raw = rgba.rgba.to_vec();
            for px in raw.as_chunks_mut::<4>().0 {
                px.swap(0, 2);
            }
            image::RgbaImage::from_raw(rgba.w, rgba.h, raw).map(|buf| {
                image::Frame::from_parts(buf, 0, 0, image::Delay::from_saturating_duration(*delay))
            })
        })
        .collect();
    (!all.is_empty()).then(|| Arc::new(RenderImage::new(all)))
}

fn loaded(w: WindowId, owner: PictureOwner, result: Result<Loaded, PictureRefused>, cx: &mut App) {
    let made = result.and_then(|(bytes, probed, frames)| {
        let first = frames.first().ok_or(PictureRefused::Undecodable)?;
        let still = render_image(std::slice::from_ref(first)).ok_or(PictureRefused::Undecodable)?;
        let animation = (frames.len() > 1).then(|| render_image(&frames)).flatten();
        Ok(Session {
            owner,
            src: Rc::new(bytes),
            state: CropState::new(probed.w, probed.h),
            still,
            frames: animation,
        })
    });
    let f = flow_mut(w, cx);
    f.busy = None;
    match made {
        Ok(session) => f.session = Some(session),
        Err(refused) => f.error = Some((owner, refused.key())),
    }
    cx.refresh_windows();
}

// ---- the dialog -------------------------------------------------------------------------------------------------------

fn with_state(w: WindowId, cx: &mut App, f: impl FnOnce(&mut CropState)) {
    if let Some(s) = flow_mut(w, cx).session.as_mut() {
        f(&mut s.state);
    }
    cx.refresh_windows();
}

/// The crop dialog of `owner`, while it is open.
pub fn dialog(w: WindowId, owner: PictureOwner, cx: &App) -> Option<AnyElement> {
    let f = flow(w, cx)?;
    let s = f.session.as_ref().filter(|s| s.owner == owner)?;
    let image = match (&s.frames, cx.reduce_motion()) {
        (Some(frames), false) => frames.clone(),
        _ => s.still.clone(),
    };
    let title = match owner {
        PictureOwner::Me => t("avatar.crop.title"),
        PictureOwner::Server(_) => t("avatar.crop.titleIcon"),
    };
    let dialog = CropDialog::new("crop-dialog", title, image, s.state);
    // The automation build finds the dialog's view, slider and buttons, and knows which holds the focus.
    #[cfg(feature = "automation")]
    let dialog = dialog.probe(std::rc::Rc::new(|id, handle| {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .child(crate::automation::bounds_probe(id))
            .child(crate::automation::focus_probe(id, handle))
            .into_any_element()
    }));
    Some(
        dialog
            .shape(owner.shape())
            .busy(f.busy == Some(owner))
            .labels(
                t("avatar.crop.zoom"),
                t("avatar.crop.hint"),
                t("avatar.crop.save"),
                t("avatar.crop.cancel"),
            )
            .on_key(move |key, _, cx| with_state(w, cx, |s| s.key(key)))
            .on_drag(move |dx, dy, side, _, cx| with_state(w, cx, |s| s.drag(dx, dy, side)))
            .on_zoom(move |zoom, _, cx| with_state(w, cx, |s| s.set_zoom(zoom)))
            .on_save(move |_, cx| save(w, cx))
            .on_cancel(move |_, cx| cancel(w, cx))
            .into_any_element(),
    )
}

/// Closes the dialog without saving (Cancel, Escape, the scrim); a save in progress cannot be cancelled.
pub fn cancel(w: WindowId, cx: &mut App) {
    let f = flow_mut(w, cx);
    if f.busy.is_some() {
        return;
    }
    f.session = None;
    sweep(cx);
    cx.refresh_windows();
}

fn crop_of(c: CropRect) -> Crop {
    Crop {
        x: c.x,
        y: c.y,
        side: c.side,
    }
}

/// Save: crops the chosen square and hands it to the client; the row shows the progress and the dialog closes with the
/// answer. An error lands on the row's line.
pub fn save(w: WindowId, cx: &mut App) {
    let Some(via) = via(w, cx) else {
        let f = flow_mut(w, cx);
        if let Some(s) = f.session.take() {
            f.error = Some((s.owner, AvatarError::Failed.key()));
        }
        cx.refresh_windows();
        return;
    };
    let f = flow_mut(w, cx);
    if f.busy.is_some() {
        return;
    }
    // The dialog closes at once: the row under it shows the steps (Preparing, Uploading, Sharing) and the error line the
    // outcome, so a slow or hung upload never leaves a dialog that cannot be closed.
    let Some(s) = f.session.take() else { return };
    let (owner, src, crop) = (s.owner, s.src.to_vec(), s.state.crop());
    drop(s);
    f.busy = Some(owner);
    f.error = None;
    sweep(cx);
    match via {
        Via::Client(c) => {
            let avatars = c.avatars();
            let rx = match owner {
                PictureOwner::Me => avatars.set_own(src, crop_of(crop)),
                PictureOwner::Server(id) => avatars.set_icon(id, src, crop_of(crop)),
            };
            cx.spawn(async move |cx| {
                let answer = rx.await.unwrap_or(Err(AvatarError::Failed));
                cx.update(|cx| finished(w, owner, answer, cx));
            })
            .detach();
        }
        #[cfg(feature = "test-hooks")]
        Via::Test(t) => {
            t.ops.borrow_mut().push(match owner {
                PictureOwner::Me => Op::SetOwn {
                    crop,
                    bytes: src.len(),
                },
                PictureOwner::Server(community) => Op::SetIcon {
                    community,
                    crop,
                    bytes: src.len(),
                },
            });
            if !t.hold.get() {
                finished(w, owner, t.answer.get(), cx);
            }
        }
    }
    cx.refresh_windows();
}

/// Tests (feature `test-hooks`): answers the save or removal [`TestPictures::hold`] kept waiting.
#[cfg(feature = "test-hooks")]
pub fn finish_held(w: WindowId, owner: PictureOwner, cx: &mut App) {
    let answer = flow(w, cx)
        .and_then(|f| f.test.clone())
        .map_or(Ok(()), |t| t.answer.get());
    finished(w, owner, answer, cx);
}

/// Removes the picture (Remove): the row shows progress, and an error lands on its line.
pub fn remove(owner: PictureOwner, window: &mut Window, cx: &mut App) {
    let w = window.window_handle().window_id();
    if flow(w, cx).is_some_and(|f| f.busy.is_some() || f.session.is_some()) {
        return;
    }
    let Some(via) = via(w, cx) else { return };
    let f = flow_mut(w, cx);
    f.busy = Some(owner);
    f.error = None;
    match via {
        Via::Client(c) => {
            let avatars = c.avatars();
            let rx = match owner {
                PictureOwner::Me => avatars.remove_own(),
                PictureOwner::Server(id) => avatars.remove_icon(id),
            };
            cx.spawn(async move |cx| {
                let answer = rx.await.unwrap_or(Err(AvatarError::Failed));
                cx.update(|cx| finished(w, owner, answer, cx));
            })
            .detach();
        }
        #[cfg(feature = "test-hooks")]
        Via::Test(t) => {
            t.ops.borrow_mut().push(match owner {
                PictureOwner::Me => Op::RemoveOwn,
                PictureOwner::Server(id) => Op::RemoveIcon(id),
            });
            if !t.hold.get() {
                finished(w, owner, t.answer.get(), cx);
            }
        }
    }
    cx.refresh_windows();
}

fn finished(w: WindowId, owner: PictureOwner, answer: Result<(), AvatarError>, cx: &mut App) {
    let f = flow_mut(w, cx);
    f.busy = None;
    f.error = answer.err().map(|e| (owner, e.key()));
    sweep(cx);
    cx.refresh_windows();
}

// ---- the row ----------------------------------------------------------------------------------------------------------

/// What a picture row draws: its element ids (the automation interface's), whose picture it is and how it stands.
pub struct Row {
    /// The picture's drop target.
    pub drop_id: &'static str,
    pub change_id: &'static str,
    pub remove_id: &'static str,
    pub owner: PictureOwner,
    /// The person's or server's name: the picture's accessible name and its initials.
    pub name: String,
    pub picture: Option<AvatarPicture>,
    /// A picture is set (Remove shows).
    pub set: bool,
    /// The save step in progress, from the client's state (this account's own picture only).
    pub step: Option<SaveStep>,
}

/// The progress line's key for a save step.
pub fn step_key(step: SaveStep) -> &'static str {
    match step {
        SaveStep::Processing => "avatar.saving.processing",
        SaveStep::Uploading => "avatar.saving.uploading",
        SaveStep::Sending => "avatar.saving.sending",
    }
}

/// This account's own save step, as the client's state holds it.
pub fn own_step(own: &OwnPicture) -> Option<SaveStep> {
    match own {
        OwnPicture::Saving(step) => Some(*step),
        _ => None,
    }
}

impl Row {
    /// The control of a settings row: the picture (a drop target), Change, Remove when set, and the progress while a save
    /// runs. The crop dialog hangs from it.
    pub fn controls(self, w: WindowId, cx: &App) -> AnyElement {
        let owner = self.owner;
        let busy = busy(w, owner, cx) || self.step.is_some();
        let progress = self
            .step
            .map(step_key)
            .or_else(|| busy.then_some("avatar.saving.processing"))
            .map(t);
        let avatar = Avatar::new((gpui::ElementId::from(self.drop_id), "avatar"), self.name)
            .size(AvatarSize::Preview)
            .shape(owner.shape())
            .picture(self.picture)
            .animate(Animate::Always);
        // A file dropped on the picture counts as chosen; the target lights while one is over it.
        let target = div()
            .id((gpui::ElementId::from(self.drop_id), "target"))
            .flex_none()
            .rounded(match owner {
                PictureOwner::Me => radius::AVATAR,
                PictureOwner::Server(_) => radius::XL,
            })
            .drag_over::<ExternalPaths>(|s, _, _, _| s.bg(color::HOVER))
            .on_drop(move |paths: &ExternalPaths, window, cx| dropped(owner, paths, window, cx))
            .child(avatar);
        let change = crate::tracked_box(
            self.change_id,
            Button::new(self.change_id, t("avatar.change"))
                .disabled(busy)
                .on_click(move |_, window, cx| pick(owner, window, cx)),
        );
        let remove = self.set.then(|| {
            crate::tracked_box(
                self.remove_id,
                Button::new(self.remove_id, t("avatar.remove"))
                    .variant(ButtonVariant::Ghost)
                    .disabled(busy)
                    .on_click(move |_, window, cx| remove(owner, window, cx)),
            )
        });
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(ROW_GAP))
            .child(crate::tracked_box(self.drop_id, target))
            .child(change)
            .children(remove);
        if let Some(text_) = progress {
            row = row.child(
                div()
                    .id("picture-progress")
                    .debug_selector(|| "picture-progress".to_owned())
                    .a11y(Role::Label, text_)
                    .live(Live::Polite)
                    .child(line(
                        text_,
                        text::XS,
                        root_line_height(text::XS),
                        color::FG_3,
                    )),
            );
        }
        row.into_any_element()
    }
}
