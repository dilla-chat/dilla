//! Server settings > Emoji (wire 10; spec `2026-12-16-emoji-and-link-previews-design.md` § 4, custom emoji): the server's
//! custom emoji as rows (the picture, `:shown:`, who added it, Remove), the count against the 250 a server may hold, and the
//! add dialog.
//!
//! Only a holder of Manage server adds or removes (the section is offered to no one else, and the buttons are drawn for no
//! one else): the uploader has no right of their own. The add flow follows the soundboard's: the system's file picker, the file
//! read (at most [`MAX_EMOJI_INPUT`] plus one byte) and processed off the UI thread, then a dialog that shows the processed
//! picture at 20, 28 and 48 px beside a name field filled from the file's name. Save hands the file and the name to the client
//! ([`dilla_client::features::emoji::Emoji::add`]); a refusal, the dialog's own or the client's, is one line in the dialog
//! ([`EmojiError::key`]). Duplicate names are allowed on the wire, so the dialog refuses a name the catalog holds already
//! (case-folded) itself. Remove asks first. Nothing here logs a name, an id, a path or a picture byte.

#[cfg(feature = "test-hooks")]
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::path::PathBuf;
#[cfg(feature = "test-hooks")]
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use dilla_client::features::avatars::{Picture, decode_stored};
use dilla_client::features::emoji::{
    EmojiError, MAX_EMOJI_INPUT, MAX_EMOJI_PER_COMMUNITY, default_name, emoji_name_ok,
    process_emoji,
};
use dilla_client::state::UserId;
use dilla_client::state::emoji::CustomEmoji;
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::a11y::{Accessible, Live, Role};
use dilla_desktop_ui::components::avatar::{bury, sweep};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind, InitialFocus};
use dilla_desktop_ui::components::server_settings::layout;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::{Leading, SettingsRow};
use dilla_desktop_ui::components::settings::states::EmptyCard;
use dilla_desktop_ui::components::text_field::TextField;
use dilla_desktop_ui::picture::rounded_picture;
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::settings;
use dilla_desktop_ui::tokens::{color, text};
use gpui::{
    AnyElement, Context, Entity, Focusable as _, ImageSource, InteractiveElement as _, IntoElement,
    ObjectFit, ParentElement as _, Pixels, RenderImage, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use zeroize::Zeroizing;

use super::body::draw::{act, act_click, alert, track_id};
use super::body::{Body, BodyEvent};
use crate::screens::emoji_images;
use crate::strings::{t, tf};

/// A row's picture, in px.
const ROW_IMAGE: f32 = 28.0;
/// The sizes the add dialog previews the processed picture at, in px: the composer's inline emoji, a row and a reaction's.
const PREVIEW_SIDES: [f32; 3] = [20.0, 28.0, 48.0];

/// What the section asked of the client (feature `test-hooks`: what [`TestEmoji`] records).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    /// An add: its name and the size of the file handed over.
    Add {
        name: String,
        bytes: usize,
    },
    Remove([u8; 16]),
}

/// Tests (feature `test-hooks`): the client stands in here. Every command is recorded; an add and a remove answer what is
/// set. `picked` is the file the system's picker would return (taken by the next Add emoji).
#[cfg(feature = "test-hooks")]
pub struct TestEmoji {
    pub ops: RefCell<Vec<Op>>,
    pub add: Cell<Result<(), EmojiError>>,
    pub remove: Cell<Result<(), EmojiError>>,
    pub picked: RefCell<Option<(String, Vec<u8>)>>,
}

#[cfg(feature = "test-hooks")]
impl Default for TestEmoji {
    fn default() -> Self {
        Self {
            ops: RefCell::new(Vec::new()),
            add: Cell::new(Ok(())),
            remove: Cell::new(Ok(())),
            picked: RefCell::new(None),
        }
    }
}

/// One row of the list as the section shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiRow {
    pub shown: String,
    pub uploader: String,
}

/// The picture of an emoji the dialog processed: the still, and an animation's frames.
struct Ready {
    /// The file as picked: what Save hands to the client.
    src: Zeroizing<Vec<u8>>,
    still: Arc<RenderImage>,
    frames: Option<Arc<RenderImage>>,
}

impl Drop for Ready {
    fn drop(&mut self) {
        bury(self.still.clone());
        if let Some(frames) = self.frames.take() {
            bury(frames);
        }
    }
}

enum Stage {
    /// The file is being read and processed.
    Reading,
    Ready(Box<Ready>),
    /// The file was refused: the strings key of its line.
    Refused(&'static str),
}

/// The add dialog.
struct AddDialog {
    file_name: String,
    stage: Stage,
    saving: bool,
    /// Why the last Save did not land: the strings key of its line.
    error: Option<&'static str>,
    /// Counts the files picked: a read that answers after a newer pick is dropped.
    seq: u64,
}

/// The section's state, kept by the [`Body`].
pub(super) struct Panel {
    name: Entity<InputState>,
    dialog: Option<AddDialog>,
    /// The emoji a Remove asks about.
    confirm: Option<[u8; 16]>,
    removing: bool,
    remove_error: Option<&'static str>,
    seq: u64,
    #[cfg(feature = "test-hooks")]
    test: Option<Rc<TestEmoji>>,
}

impl Panel {
    pub(super) fn new(name: Entity<InputState>) -> Self {
        Self {
            name,
            dialog: None,
            confirm: None,
            removing: false,
            remove_error: None,
            seq: 0,
            #[cfg(feature = "test-hooks")]
            test: None,
        }
    }

    /// The name field's text changed: the dialog's last refusal no longer holds, and a name the catalog holds is refused
    /// at once (`taken`), before any Save. True when the line changed.
    pub(super) fn typed(&mut self, taken: bool) -> bool {
        let Some(d) = self.dialog.as_mut() else {
            return false;
        };
        let next = taken.then(|| EmojiError::Taken.key());
        let changed = d.error != next;
        d.error = next;
        changed
    }

    /// Another section is shown: the dialogs go.
    pub(super) fn reset(&mut self) {
        if !self.removing && !self.dialog.as_ref().is_some_and(|d| d.saving) {
            self.dialog = None;
            self.confirm = None;
            self.remove_error = None;
        }
    }
}

/// The rows of `community`'s catalog, as the section lists them: the shown name and who added it (empty until the members
/// are read).
fn rows_of(
    state: &dilla_client::state::AppState,
    community: dilla_client::state::CommunityId,
) -> Vec<EmojiRow> {
    let members = state.members.get(&community);
    let who = |user: UserId| {
        members
            .and_then(|m| m.iter().find(|m| m.user_id == user))
            .map(crate::screens::access_chips::member_name)
            .unwrap_or_default()
    };
    state
        .emoji
        .catalogs
        .get(&community)
        .map(|list| {
            list.iter()
                .map(|e| EmojiRow {
                    shown: e.shown.clone(),
                    uploader: who(e.uploader),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Why `name` cannot be added to a catalog that holds `held`: the strings key of the line (the name is not an emoji name, or
/// the catalog holds it already, case-folded, or the catalog is full).
pub fn name_problem(name: &str, held: &[CustomEmoji]) -> Option<&'static str> {
    if held.len() >= MAX_EMOJI_PER_COMMUNITY {
        return Some(EmojiError::Limit.key());
    }
    if !emoji_name_ok(name) {
        return Some(EmojiError::BadName.key());
    }
    if is_taken(name, held) {
        return Some(EmojiError::Taken.key());
    }
    None
}

/// Whether the catalog holds `name` already, case-folded.
pub fn is_taken(name: &str, held: &[CustomEmoji]) -> bool {
    let folded = name.to_lowercase();
    held.iter().any(|e| e.name.to_lowercase() == folded)
}

/// The name the add dialog suggests for `base` (the file's name as an emoji name): `base` while the catalog does not hold
/// it, else the next free `base_2`, `base_3`, cut so the name stays within 32 characters.
pub fn free_name(base: &str, held: &[CustomEmoji]) -> String {
    if !is_taken(base, held) {
        return base.to_owned();
    }
    // Of `held.len() + 1` suffixes one is free.
    (2..)
        .map(|n| {
            let suffix = format!("_{n}");
            // `default_name` gives ASCII alone, so a byte cut is a character cut.
            let keep = base.len().min(MAX_NAME.saturating_sub(suffix.len()));
            format!("{}{suffix}", &base[..keep])
        })
        .find(|name| !is_taken(name, held))
        .unwrap_or_default()
}

/// An emoji name's longest length (`dilla_core::assets::emoji_name_ok`).
const MAX_NAME: usize = 32;

/// `frames` as GPUI draws them.
fn images_of(picture: &Picture) -> Option<(Arc<RenderImage>, Option<Arc<RenderImage>>)> {
    let still =
        crate::screens::picture_flow::render_image(&[(picture.still.clone(), Duration::ZERO)])?;
    let frames = picture
        .frames
        .as_ref()
        .and_then(|f| crate::screens::picture_flow::render_image(f));
    Some((still, frames))
}

/// What a file turned into off the UI thread: the file, and its processed picture decoded.
type Loaded = Result<(Zeroizing<Vec<u8>>, Picture), &'static str>;

/// Reads `path`, at most the cap plus one byte.
fn read_path(path: &PathBuf) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let file = std::fs::File::open(path).map_err(|_| EmojiError::Failed.key())?;
    let mut bytes = Zeroizing::new(Vec::new());
    file.take(MAX_EMOJI_INPUT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| EmojiError::Failed.key())?;
    Ok(bytes)
}

/// The cap, the image pipeline and the preview's decode, off the UI thread.
fn process(bytes: Zeroizing<Vec<u8>>) -> Loaded {
    if bytes.len() > MAX_EMOJI_INPUT {
        return Err(
            EmojiError::Refused(dilla_client::features::avatars::PictureRefused::TooLarge).key(),
        );
    }
    let processed = process_emoji(&bytes).map_err(|r| EmojiError::Refused(r).key())?;
    let picture = decode_stored(&processed.plain, &processed.picture)
        .map_err(|r| EmojiError::Refused(r).key())?;
    Ok((bytes, picture))
}

impl Body {
    /// The rows the section lists (tests, and what the section draws from).
    pub fn emoji_rows(&self) -> Vec<EmojiRow> {
        rows_of(&self.state, self.community)
    }

    /// Whether the add dialog is open.
    pub fn emoji_dialog_open(&self) -> bool {
        self.emoji.dialog.is_some()
    }

    /// The emoji a Remove is asking about, while the confirm shows.
    pub fn emoji_confirming(&self) -> Option<[u8; 16]> {
        self.emoji.confirm
    }

    /// The strings key of the add dialog's error line, when it shows one.
    pub fn emoji_error(&self) -> Option<&'static str> {
        let d = self.emoji.dialog.as_ref()?;
        match (&d.stage, d.error) {
            (_, Some(key)) => Some(key),
            (Stage::Refused(key), None) => Some(key),
            _ => None,
        }
    }

    /// The name field (tests type into it).
    pub fn emoji_name_field(&self) -> Entity<InputState> {
        self.emoji.name.clone()
    }

    /// The name field changed: its line follows, a held name refused as it is typed. True when the line changed.
    pub(super) fn emoji_typed(&mut self, cx: &mut Context<Self>) -> bool {
        let name = self.emoji.name.read(cx).value().trim().to_owned();
        let taken = is_taken(&name, self.emoji_held());
        self.emoji.typed(taken)
    }

    /// Tests (feature `test-hooks`): the section acts on `test` instead of a client.
    #[cfg(feature = "test-hooks")]
    pub fn set_test_emoji(&mut self, test: Rc<TestEmoji>) {
        self.emoji.test = Some(test);
    }

    fn manages_emoji(&self) -> bool {
        let access = self.access();
        access.loaded && access.manage_community
    }

    fn emoji_held(&self) -> &[CustomEmoji] {
        self.state
            .emoji
            .catalogs
            .get(&self.community)
            .map_or(&[][..], Vec::as_slice)
    }

    // ---- adding ----

    /// Add emoji pressed: the system's file picker, then the file is read into the dialog.
    pub fn emoji_choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.emoji.dialog.is_some() || self.emoji_held().len() >= MAX_EMOJI_PER_COMMUNITY {
            return;
        }
        #[cfg(feature = "test-hooks")]
        if let Some(test) = self.emoji.test.clone() {
            let picked = test.picked.borrow_mut().take();
            if let Some((name, bytes)) = picked {
                self.emoji_pick(name, Ok(Zeroizing::new(bytes)), window, cx);
            }
            return;
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            if let Some(path) = paths.into_iter().next() {
                let _ = this.update_in(cx, |this, window, cx| {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    this.emoji_pick_path(name, path, window, cx);
                });
            }
        })
        .detach();
    }

    /// A file picked by path: read off the UI thread with the rest of the work.
    fn emoji_pick_path(
        &mut self,
        name: String,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.emoji_open(name, move || read_path(&path), window, cx);
    }

    /// A file picked as `bytes` (already read); only the tests' picker hook hands it over.
    #[cfg(feature = "test-hooks")]
    fn emoji_pick(
        &mut self,
        name: String,
        bytes: Result<Zeroizing<Vec<u8>>, &'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.emoji_open(name, move || bytes, window, cx);
    }

    /// Opens the dialog on a file: `read` and the image pipeline run off the UI thread, and the name field is filled from the
    /// file's name.
    fn emoji_open(
        &mut self,
        file_name: String,
        read: impl FnOnce() -> Result<Zeroizing<Vec<u8>>, &'static str> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.emoji.seq += 1;
        let seq = self.emoji.seq;
        let suggested = free_name(&default_name(&file_name), self.emoji_held());
        self.emoji
            .name
            .update(cx, |s, cx| s.set_value(suggested, window, cx));
        self.emoji.dialog = Some(AddDialog {
            file_name,
            stage: Stage::Reading,
            saving: false,
            error: None,
            seq,
        });
        let task = cx
            .background_executor()
            .spawn(async move { read().and_then(process) });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, _, cx| this.emoji_read(seq, result, cx));
        })
        .detach();
        cx.notify();
    }

    fn emoji_read(&mut self, seq: u64, result: Loaded, cx: &mut Context<Self>) {
        let Some(d) = self.emoji.dialog.as_mut().filter(|d| d.seq == seq) else {
            return;
        };
        d.stage = match result {
            Err(key) => Stage::Refused(key),
            Ok((src, picture)) => match images_of(&picture) {
                Some((still, frames)) => Stage::Ready(Box::new(Ready { src, still, frames })),
                None => Stage::Refused(EmojiError::Failed.key()),
            },
        };
        cx.notify();
    }

    fn emoji_close(&mut self, cx: &mut Context<Self>) {
        if self.emoji.dialog.as_ref().is_some_and(|d| d.saving) {
            return;
        }
        self.emoji.dialog = None;
        sweep(cx);
        cx.notify();
    }

    /// Save pressed: the name is checked here (a taken one, a bad one), then the client adds the emoji.
    pub fn emoji_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.emoji.name.read(cx).value().trim().to_owned();
        let problem = name_problem(&name, self.emoji_held());
        let Some(d) = self.emoji.dialog.as_mut() else {
            return;
        };
        let Stage::Ready(ready) = &d.stage else {
            return;
        };
        if d.saving {
            return;
        }
        if let Some(key) = problem {
            d.error = Some(key);
            cx.notify();
            return;
        }
        d.error = None;
        d.saving = true;
        let src = ready.src.to_vec();
        let community = self.community;
        #[cfg(feature = "test-hooks")]
        if let Some(test) = self.emoji.test.clone() {
            test.ops.borrow_mut().push(Op::Add {
                name: name.clone(),
                bytes: src.len(),
            });
            let answer = test.add.get();
            self.emoji_added(name, answer, cx);
            return;
        }
        let Some(client) = self.client.clone() else {
            d.saving = false;
            return;
        };
        let reply = client.emoji().add(community, src, name.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.await.unwrap_or(Err(EmojiError::Failed));
            let _ = this.update_in(cx, |this, _, cx| this.emoji_added(name, result, cx));
        })
        .detach();
        cx.notify();
    }

    fn emoji_added(
        &mut self,
        name: String,
        result: Result<(), EmojiError>,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.emoji.dialog.as_mut() else {
            return;
        };
        d.saving = false;
        match result {
            Ok(()) => {
                self.emoji.dialog = None;
                sweep(cx);
                cx.emit(BodyEvent::Announce(tf("emoji.added", &[("name", &name)])));
            }
            Err(e) => d.error = Some(e.key()),
        }
        cx.notify();
    }

    // ---- removing ----

    /// Remove pressed on emoji `id`: the confirm asks first.
    pub fn emoji_ask_remove(&mut self, id: [u8; 16], cx: &mut Context<Self>) {
        if !self.manages_emoji() || self.emoji.removing {
            return;
        }
        self.emoji.confirm = Some(id);
        self.emoji.remove_error = None;
        cx.notify();
    }

    fn emoji_cancel_remove(&mut self, cx: &mut Context<Self>) {
        if self.emoji.removing {
            return;
        }
        self.emoji.confirm = None;
        self.emoji.remove_error = None;
        cx.notify();
    }

    /// The confirm's Remove: the client deletes the emoji (the reference first, then the hint).
    pub fn emoji_remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.emoji.confirm else {
            return;
        };
        if self.emoji.removing {
            return;
        }
        let shown = self
            .emoji_held()
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.shown.clone())
            .unwrap_or_default();
        self.emoji.removing = true;
        self.emoji.remove_error = None;
        #[cfg(feature = "test-hooks")]
        if let Some(test) = self.emoji.test.clone() {
            test.ops.borrow_mut().push(Op::Remove(id));
            let answer = test.remove.get();
            self.emoji_removed(shown, answer, cx);
            return;
        }
        let Some(client) = self.client.clone() else {
            self.emoji.removing = false;
            return;
        };
        let reply = client.emoji().remove(self.community, id);
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.await.unwrap_or(Err(EmojiError::Failed));
            let _ = this.update_in(cx, |this, _, cx| this.emoji_removed(shown, result, cx));
        })
        .detach();
        cx.notify();
    }

    fn emoji_removed(
        &mut self,
        shown: String,
        result: Result<(), EmojiError>,
        cx: &mut Context<Self>,
    ) {
        self.emoji.removing = false;
        match result {
            Ok(()) => {
                self.emoji.confirm = None;
                cx.emit(BodyEvent::Announce(tf(
                    "emoji.removedDone",
                    &[("name", &shown)],
                )));
            }
            Err(e) => self.emoji.remove_error = Some(e.key()),
        }
        cx.notify();
    }

    // ---- drawing ----

    /// Emoji & GIFs: the Custom emoji group (its count and Add emoji in the heading line, then a row per emoji) and the
    /// GIFs group, where `…/settings/gifs` lands (ruling R6).
    pub(super) fn emoji_section(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let manage = self.manages_emoji();
        let held: Vec<CustomEmoji> = self.emoji_held().to_vec();
        let rows = self.emoji_rows();
        let full = held.len() >= MAX_EMOJI_PER_COMMUNITY;

        // The heading's right slot: the count, and Add emoji (off at the limit).
        let mut right = div()
            .flex()
            .items_center()
            .gap(settings::HEADING_GAP)
            .child({
                let count = tf(
                    "settingsRedesign.emojiGifs.count",
                    &[("n", &held.len().to_string())],
                );
                crate::tracked_box(
                    "emoji-count",
                    div()
                        .id("emoji-count-text")
                        .a11y(Role::Paragraph, count.clone())
                        .child(line(
                            count,
                            text::XS,
                            root_line_height(text::XS),
                            color::FG_2,
                        )),
                )
            });
        if manage {
            right = right.child(crate::tracked_box(
                "emoji-add",
                Button::new("emoji-add-button", t("emoji.add"))
                    .icon(IconName::Plus)
                    .variant(ButtonVariant::Accent)
                    .size(ButtonSize::SettingsRow)
                    .disabled(full)
                    .on_click(act_click(cx, |this, window, cx| {
                        this.emoji_choose(window, cx)
                    })),
            ));
        }
        let mut group =
            SettingsGroup::new("emoji-custom", t("settingsRedesign.emojiGifs.group.emoji"))
                .right(right)
                .note(t("settingsRedesign.emojiGifs.emojiNote"));
        let mut empty = None;
        if held.is_empty() {
            empty = Some(EmptyCard::new("emoji-empty", t("emoji.empty")));
        } else {
            let wid = window.window_handle().window_id();
            let pictures: Vec<_> = {
                let resolve = emoji_images::resolver(wid, &self.state, self.community, cx);
                held.iter().map(|e| resolve(&e.name, &hex(&e.id))).collect()
            };
            let mut list: Vec<AnyElement> = Vec::new();
            for (i, ((emoji, row), shown)) in held.iter().zip(&rows).zip(pictures).enumerate() {
                let id = emoji.id;
                let mut r = SettingsRow::new(
                    SharedString::from(format!("emoji-row-view-{i}")),
                    format!(":{}:", row.shown),
                )
                .leading(Leading::Emoji(
                    div()
                        .relative()
                        .size_full()
                        .child(emoji_images::inline(&shown, 0.0, 0.0, ROW_IMAGE, None))
                        .into_any_element(),
                ));
                if !row.uploader.is_empty() {
                    r = r.hint(tf(
                        "settingsRedesign.emojiGifs.addedBy",
                        &[("name", &row.uploader)],
                    ));
                }
                if manage {
                    r = r.child(crate::tracked_box(
                        track_id(format!("emoji-remove-{i}")),
                        Button::new(
                            SharedString::from(format!("emoji-remove-button-{i}")),
                            t("settingsRedesign.emojiGifs.remove"),
                        )
                        .a11y_name(tf(
                            "settingsRedesign.emojiGifs.removeNamed",
                            &[("name", &row.shown)],
                        ))
                        .variant(ButtonVariant::Danger)
                        .size(ButtonSize::SettingsRow)
                        .disabled(self.emoji.removing)
                        .on_click(act_click(cx, move |this, _, cx| {
                            this.emoji_ask_remove(id, cx)
                        })),
                    ));
                }
                list.push(
                    crate::tracked_box(track_id(format!("emoji-row-{i}")), div().w_full().child(r))
                        .into_any_element(),
                );
            }
            group = group.card(list);
        }
        // The custom emoji group is the search anchor of Add emoji (`settings_index`).
        let mut emoji_block =
            div()
                .flex()
                .flex_col()
                .child(crate::screens::settings_reveal::anchored_block(
                    "emoji-add",
                    group,
                ));
        if let Some(empty) = empty {
            emoji_block = emoji_block.child(div().mt(settings::NOTE_TO_CARD).child(empty));
        }

        let mut gifs = self.gifs_section(window, cx).into_iter();
        let mut blocks = div()
            .flex()
            .flex_col()
            .gap(settings::GROUP_GAP)
            .child(emoji_block);
        if let Some(group) = gifs.next() {
            blocks = blocks.child(crate::screens::settings_reveal::RevealTarget::block(
                "gifs", group,
            ));
        }
        let mut out: Vec<AnyElement> = vec![
            Section::new(section_head(
                t("settingsRedesign.nav.group.server"),
                t("settingsRedesign.nav.emojiGifs"),
                t("settingsRedesign.emojiGifs.intro"),
            ))
            .block(blocks)
            .into_div()
            .into_any_element(),
        ];
        out.extend(gifs);
        out.push(self.emoji_dialog(window, cx));
        out.push(self.emoji_confirm(cx));
        out
    }

    /// The Remove confirm.
    fn emoji_confirm(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let id = self.emoji.confirm;
        let shown = id
            .and_then(|id| self.emoji_held().iter().find(|e| e.id == id))
            .map(|e| e.shown.clone())
            .unwrap_or_default();
        ConfirmDialog::new(
            "emoji-remove-dialog",
            tf(
                "settingsRedesign.emojiGifs.removeEmoji.title",
                &[("name", &shown)],
            ),
            t("settingsRedesign.emojiGifs.removeEmoji.body"),
            t("emoji.remove"),
            t("emoji.removeBusy"),
            t("emoji.dialog.cancel"),
        )
        .open(id.is_some())
        .tone(Tone::Danger)
        .busy(self.emoji.removing)
        .error(self.emoji.remove_error.map(|k| SharedString::from(t(k))))
        .confirm_wrap(|confirm| {
            crate::tracked_box("emoji-remove-confirm", confirm).into_any_element()
        })
        .on_confirm(act(cx, |this, window, cx| this.emoji_remove(window, cx)))
        .on_close(act(cx, |this, _, cx| this.emoji_cancel_remove(cx)))
        .into_any_element()
    }

    /// The add dialog: the file, the processed picture at three sizes, the name, the error line.
    fn emoji_dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(d) = self.emoji.dialog.as_ref() else {
            return div().into_any_element();
        };
        let reduce = cx.reduce_motion();
        let mut body = div()
            .flex()
            .flex_col()
            .gap(layout::SECTION_GAP)
            .child(div().child(line(
                d.file_name.clone(),
                text::XS,
                root_line_height(text::XS),
                color::FG_2,
            )));
        body = body.child(match &d.stage {
            Stage::Reading => div()
                .child(line(
                    t("emoji.dialog.reading"),
                    text::UI,
                    root_line_height(text::UI),
                    color::FG_2,
                ))
                .into_any_element(),
            Stage::Refused(_) => div().into_any_element(),
            Stage::Ready(ready) => {
                let image = match (&ready.frames, reduce) {
                    (Some(frames), false) => frames.clone(),
                    _ => ready.still.clone(),
                };
                let mut sizes = div()
                    .id("emoji-previews")
                    .flex()
                    .items_end()
                    .gap(layout::CHOICE_GAP)
                    .a11y(Role::Image, t("emoji.dialog.preview"));
                for (i, side) in PREVIEW_SIDES.into_iter().enumerate() {
                    sizes = sizes.child(crate::tracked_box(
                        track_id(format!("emoji-preview-{i}")),
                        div()
                            .flex_none()
                            .w(px(side))
                            .h(px(side))
                            .child(rounded_picture(
                                ImageSource::Render(image.clone()),
                                Pixels::ZERO,
                                Pixels::ZERO,
                                ObjectFit::Contain,
                            )),
                    ));
                }
                sizes.into_any_element()
            }
        });
        body = body.child(
            TextField::new("emoji-name", t("emoji.dialog.name"), &self.emoji.name)
                .hint(t("emoji.dialog.hint"))
                .hint_width(DialogKind::Form.body_width(f32::from(window.viewport_size().width)))
                .disabled(d.saving),
        );
        if let Some(key) = self.emoji_error() {
            body = body.child(crate::tracked_box(
                "emoji-error",
                div()
                    .id("emoji-error-line")
                    .a11y(Role::Alert, t(key))
                    .live(Live::Assertive)
                    .child(alert(t(key))),
            ));
        }
        let ready = matches!(d.stage, Stage::Ready(_));
        let saving = d.saving;
        let cancel = crate::tracked_box(
            "emoji-cancel",
            Button::new("emoji-cancel-button", t("emoji.dialog.cancel"))
                .size(ButtonSize::Dialog)
                .on_click(act_click(cx, |this, _, cx| this.emoji_close(cx))),
        );
        let save = crate::tracked_box(
            "emoji-save",
            Button::new(
                "emoji-save-button",
                if saving {
                    t("emoji.dialog.saving")
                } else {
                    t("emoji.dialog.save")
                },
            )
            .variant(ButtonVariant::Accent)
            .size(ButtonSize::Dialog)
            .disabled(!ready || saving)
            .on_click(act_click(cx, |this, window, cx| {
                this.emoji_save(window, cx)
            })),
        );
        Dialog::new(
            "emoji-add-dialog",
            t("emoji.dialog.title"),
            t("emoji.dialog.cancel"),
        )
        .kind(DialogKind::Form)
        .show_default_close(false)
        .initial_focus(InitialFocus::Handle(self.emoji.name.focus_handle(cx)))
        .can_close(!saving)
        .body(body)
        .footer(cancel)
        .footer(save)
        .on_close(act(cx, |this, _, cx| this.emoji_close(cx)))
        .into_any_element()
    }
}

fn hex(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(names: &[&str]) -> Vec<CustomEmoji> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| CustomEmoji {
                id: [i as u8; 16],
                name: (*n).to_owned(),
                shown: (*n).to_owned(),
                animated: false,
                uploader: UserId([0; 16]),
                ready: None,
                bad: false,
            })
            .collect()
    }

    /// The suggestion is never a held name: the next free `_<n>`, case-folded, within 32 characters.
    #[test]
    fn the_suggested_name_is_free() {
        assert_eq!(free_name("party", &held(&["wave"])), "party");
        assert_eq!(free_name("party", &held(&["PARTY"])), "party_2");
        assert_eq!(free_name("party", &held(&["party", "party_2"])), "party_3");
        let long = "a".repeat(32);
        let next = free_name(&long, &held(&[&long]));
        assert_eq!(next, format!("{}_2", "a".repeat(30)));
        assert!(emoji_name_ok(&next));
    }

    #[test]
    fn a_name_the_catalog_holds_is_taken_whatever_its_case() {
        let h = held(&["Party_Parrot"]);
        assert_eq!(name_problem("party_parrot", &h), Some("emoji.error.taken"));
        assert_eq!(name_problem("PARTY_PARROT", &h), Some("emoji.error.taken"));
        assert_eq!(name_problem("party_cat", &h), None);
    }

    #[test]
    fn a_bad_name_is_refused_before_it_is_compared() {
        let h = held(&[]);
        for bad in ["", "a", "has space", "dash-ed", &"x".repeat(33)] {
            assert_eq!(name_problem(bad, &h), Some("emoji.error.badName"), "{bad}");
        }
        assert_eq!(name_problem("ok", &h), None);
    }

    #[test]
    fn a_full_catalog_takes_no_more() {
        let names: Vec<String> = (0..MAX_EMOJI_PER_COMMUNITY)
            .map(|i| format!("e{i}"))
            .collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        assert_eq!(
            name_problem("fresh", &held(&refs)),
            Some("emoji.error.limit")
        );
    }
}
