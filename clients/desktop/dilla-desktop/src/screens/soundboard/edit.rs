//! The edit dialog (voice room handoff, Sound-Edit and Sound-Refusals): a sound's new name and icon, for its uploader and
//! holders of Manage sounds, from the tile menu or F2 on the tile. The clip stays as it is; its row says how long it is
//! and who added it, and previews it to this device only.
//!
//! The edit is made on the version the dialog opened with. A newer one is told when "Save" is pressed, never while a
//! person types, and a refusal keeps the dialog: with what was typed, with the newer version, or with nothing left but
//! "Close". That the sound was removed, or that this account may not change it any more, is told as soon as the state
//! says so. A name in these words is what another client calls somebody: it is shown and nothing follows from it.
//!
//! Closed, the focus goes back to the sound's tile ([`Back`]). When the call it was opened in is over, the dialog stays
//! if something in it is not saved, and goes if nothing is ([`super::follow_call`]).

use dilla_client::features::soundboard::{AssetId, EditError};
use dilla_client::state::soundboard::{Catalog, SoundEntry};
use dilla_client::state::{AppState, CommunityId, UserId};
use dilla_desktop_ui::a11y::{Accessible, Role, announce};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::dialog::InitialFocus;
use dilla_desktop_ui::components::toast::show_toast_in;
use dilla_desktop_ui::text::{flow_paragraph, line, root_line_height};
use dilla_desktop_ui::tokens::{color, text};
use gpui::{
    AnyElement, App, FocusHandle, Focusable, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, Styled, Subscription, Window, WindowId, div, px,
};
use gpui_component::input::InputEvent;

use super::fields::{NameProblem, SoundFields, alert, dialog_frame, fit, round_play};
use super::picker::PickerView;
use super::{m, ui_mut, ui_of, waveform};
use crate::strings::{t, tf};

/// Where the focus goes when the dialog closes. `favourites`: in the favourites section, not the server's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Back {
    /// The sound's tile, wherever its name puts it now.
    Tile { asset: AssetId, favourites: bool },
    /// The sound is gone: the tile now at its place in its section.
    Place { favourites: bool, index: usize },
}

/// Why the sound was not saved, or cannot be saved any more. A name is somebody other than this account, as their client
/// calls them.
#[derive(Clone, PartialEq, Eq)]
enum Told {
    /// The name the instance's other sound has.
    Taken(String),
    Offline,
    TimedOut,
    /// It is not known whether the edit was saved.
    Unsure,
    /// An earlier save of this account came first. What was typed stays, on that version.
    Mine,
    /// Somebody changed it; the fields show their version.
    Changed(Option<String>),
    /// Somebody changed it to the name `sound`, which was learnt while the person was typing: what was typed stays.
    Under {
        by: String,
        sound: String,
    },
    Forbidden,
    Removed(Option<String>),
}

impl Told {
    /// Nothing can be saved any more: the dialog can only be closed.
    fn is_final(&self) -> bool {
        matches!(self, Self::Forbidden | Self::Removed(_))
    }

    /// The same edit may work when it is tried again.
    fn may_retry(&self) -> bool {
        matches!(
            self,
            Self::Offline | Self::TimedOut | Self::Unsure | Self::Mine
        )
    }

    /// The words of the box at the top; a taken name is said under the fields.
    fn words(&self, server: &str) -> Option<String> {
        Some(match self {
            Self::Taken(_) => return None,
            Self::Offline => t("soundboard.edit.offline").to_owned(),
            Self::TimedOut => t("soundboard.edit.timedOut").to_owned(),
            Self::Unsure => t("soundboard.edit.unsure").to_owned(),
            Self::Mine | Self::Changed(None) => t("soundboard.edit.failed").to_owned(),
            Self::Changed(Some(name)) => tf("soundboard.edit.changedBy", &[("name", name)]),
            Self::Under { by, sound } => tf(
                "soundboard.edit.changedUnder",
                &[("name", by), ("sound", sound)],
            ),
            Self::Forbidden => tf("soundboard.edit.forbidden", &[("server", server)]),
            Self::Removed(Some(name)) => tf("soundboard.edit.removedBy", &[("name", name)]),
            Self::Removed(None) => t("soundboard.edit.removed").to_owned(),
        })
    }

    fn tone(&self) -> Hsla {
        match self {
            Self::Offline | Self::TimedOut | Self::Changed(Some(_)) | Self::Under { .. } => {
                color::WARN
            }
            _ => color::DANGER,
        }
    }
}

/// The edit dialog's state.
pub struct EditDialog {
    community: CommunityId,
    /// Its name ([`super::still_in`]).
    server: String,
    /// Whose edit it is.
    pub(super) owner: super::Owner,
    call_id: Option<[u8; 16]>,
    /// That call is over, and the dialog stayed.
    outlived: bool,
    asset: AssetId,
    /// Its tile's section, and its place in that section while it was last there.
    favourites: bool,
    index: usize,
    /// The version the fields started from.
    base_rev: u64,
    name: String,
    icon: String,
    duration_ms: u32,
    uploader: UserId,
    pub fields: SoundFields,
    _name_events: Subscription,
    /// The clip's bars, once it is read.
    bars: Vec<f32>,
    previewed: bool,
    saving: bool,
    /// Counts the saves: the same refusal of another one is a new alert.
    saves: usize,
    /// The save that "Saving…" was read out for: the button that says it has no focus.
    announced: usize,
    told: Option<Told>,
    /// An earlier save may have landed, and nothing said since whether it did.
    unsure: bool,
    /// A refusal told of a newer version, which the dialog has not taken from the state yet.
    unseen: bool,
    /// The focus moves at the next draw: to the name (all selected) after a name was refused or changed, else to `act`.
    refocus: bool,
    /// "Save", "Try again" or "Close".
    pub act: FocusHandle,
    preview: FocusHandle,
    /// Which dialog this is ([`super::next_number`]).
    nr: u64,
}

fn dialog(w: WindowId, cx: &App) -> Option<&EditDialog> {
    ui_of(w, cx)?.edit.as_ref()
}

fn dialog_mut(w: WindowId, cx: &mut App) -> Option<&mut EditDialog> {
    ui_mut(w, cx).edit.as_mut()
}

fn state_of(w: WindowId, cx: &App) -> Option<std::sync::Arc<AppState>> {
    crate::screens::voice::ui_of(w, cx).map(|u| u.state.clone())
}

fn entry_of(state: &AppState, community: CommunityId, asset: AssetId) -> Option<&SoundEntry> {
    let catalog = state.soundboard.catalogs.get(&community)?;
    catalog.entries.iter().find(|e| e.asset == asset)
}

/// Who `user` is to a reader: nobody for this account itself (it did it on another device) and for somebody whose name
/// this device does not know.
fn somebody(state: &AppState, user: Option<UserId>) -> Option<String> {
    let user = user.filter(|u| state.account.user_id != Some(*u))?;
    dilla_client::features::search::name_of(state, user)
}

/// Who changed the sound, to a reader: as [`somebody`], and "Somebody" for a person whose name this device does not know.
fn changer(state: &AppState, by: Option<UserId>) -> Option<String> {
    let other = by.is_some_and(|u| state.account.user_id != Some(u));
    other.then(|| somebody(state, by).unwrap_or_else(|| t("soundboard.edit.somebody").to_owned()))
}

impl EditDialog {
    /// The name or the icon is not the version's any more.
    fn differs(&self, cx: &App) -> bool {
        self.fields.name(cx) != self.name || self.fields.icon() != self.icon
    }

    /// What the fields hold cannot be a sound's name beside the server's other sounds.
    fn problem(&self, state: &AppState, cx: &App) -> Option<NameProblem> {
        let empty = Catalog::default();
        let catalog = state.soundboard.catalogs.get(&self.community);
        self.fields
            .problem(catalog.unwrap_or(&empty), Some(self.asset), cx)
    }

    /// What stands against the name, in words, once something was changed.
    fn trouble(&self, state: &AppState, cx: &App) -> Option<String> {
        let taken = |name: &str| tf("soundboard.add.taken", &[("name", name)]);
        if let Some(Told::Taken(name)) = &self.told {
            return Some(taken(name));
        }
        if self.told.as_ref().is_some_and(Told::is_final) || !self.differs(cx) {
            return None;
        }
        match self.problem(state, cx)? {
            NameProblem::Empty => Some(t("soundboard.edit.empty").to_owned()),
            NameProblem::Taken => Some(taken(&self.fields.name(cx))),
            // Only while an input method composes: the field is cut when the word is chosen.
            NameProblem::TooLong => None,
        }
    }

    fn can_save(&self, state: &AppState, cx: &App) -> bool {
        !self.saving
            && !self.told.as_ref().is_some_and(Told::is_final)
            && self.differs(cx)
            && self.trouble(state, cx).is_none()
            && self.problem(state, cx).is_none()
    }

    fn unsaved(&self, cx: &App) -> bool {
        self.saving || self.differs(cx)
    }

    fn tell(&mut self, told: Told) {
        self.fields.set_enabled(!told.is_final());
        self.told = Some(told);
        self.saving = false;
        self.refocus = true;
    }
}

/// Opens the edit dialog of `asset` over `window`'s picker, on the tile the picker has selected.
pub fn open(
    w: WindowId,
    community: CommunityId,
    asset: AssetId,
    window: &mut Window,
    cx: &mut App,
) {
    let (Some(state), Some(owner)) = (state_of(w, cx), super::owner_of(w, cx)) else {
        return;
    };
    let Some(e) = entry_of(&state, community, asset) else {
        return;
    };
    let Some(ui) = ui_of(w, cx) else {
        return;
    };
    if !super::can_edit(&state, community, e) {
        return;
    }
    let view = PickerView::of(&state, &ui.query, std::time::Instant::now());
    let favourites = view
        .and_then(|v| v.tiles.get(ui.selected).cloned())
        .is_some_and(|t| t.favourite_section && t.entry.asset == asset);
    let fields = SoundFields::new(&e.name, &e.icon, window, cx);
    fields.name.update(cx, |s, cx| s.select_all(window, cx));
    let events = cx.subscribe(&fields.name, move |_, event: &InputEvent, cx| match event {
        InputEvent::Change => {
            if let Some(d) = dialog_mut(w, cx)
                && matches!(d.told, Some(Told::Taken(_)))
            {
                d.told = None;
            }
            cx.refresh_windows();
        }
        InputEvent::PressEnter { .. } => submit(w, cx),
        _ => {}
    });
    let (act, preview) = (
        cx.focus_handle().tab_stop(true),
        cx.focus_handle().tab_stop(true),
    );
    let ui = ui_mut(w, cx);
    let nr = super::next_number();
    ui.menu = None;
    ui.edit = Some(EditDialog {
        community,
        server: String::new(),
        owner,
        call_id: state.voice.call.call_id,
        outlived: false,
        asset,
        favourites,
        index: 0,
        base_rev: e.edit_rev,
        name: e.name.clone(),
        icon: e.icon.clone(),
        duration_ms: e.duration_ms,
        uploader: e.uploader,
        fields,
        _name_events: events,
        bars: vec![0.0; m::CLIP_BARS],
        previewed: false,
        saving: false,
        saves: 0,
        announced: 0,
        told: None,
        unsure: false,
        unseen: false,
        refocus: false,
        act,
        preview,
        nr,
    });
    let bars = super::clip_bars(w, asset, m::CLIP_BARS, cx);
    cx.spawn(async move |cx| {
        let Some(bars) = bars.await else {
            return;
        };
        cx.update(|cx| {
            if let Some(d) = dialog_mut(w, cx).filter(|d| d.nr == nr) {
                d.bars = bars;
                cx.refresh_windows();
            }
        });
    })
    .detach();
    cx.refresh_windows();
}

/// Closes the dialog; the focus goes back at the next draw. Not while it saves.
fn close(w: WindowId, cx: &mut App) {
    if dialog(w, cx).is_none_or(|d| d.saving) {
        return;
    }
    finish(w, cx);
}

fn finish(w: WindowId, cx: &mut App) {
    let Some(d) = drop_dialog(w, cx) else {
        return;
    };
    // Without a call there is no panel to give the focus back to, and the next call's must not take it.
    if super::call_of(w, cx).is_none() {
        return;
    }
    ui_mut(w, cx).back = Some(match d.told {
        Some(Told::Removed(_)) => Back::Place {
            favourites: d.favourites,
            index: d.index,
        },
        _ => Back::Tile {
            asset: d.asset,
            favourites: d.favourites,
        },
    });
}

/// The dialog goes, and what plays from it stops.
fn drop_dialog(w: WindowId, cx: &mut App) -> Option<EditDialog> {
    let d = ui_mut(w, cx).edit.take()?;
    if d.previewed {
        super::stop_preview(w, cx);
    }
    cx.refresh_windows();
    Some(d)
}

/// The call the dialog was opened in is over in `state`: it closes, unless there is something unsaved in it.
pub(super) fn follow_call(w: WindowId, state: &AppState, cx: &mut App) {
    let Some(d) = dialog(w, cx) else {
        return;
    };
    if d.outlived || super::in_call(state, d.community, d.call_id) {
        return;
    }
    if !d.unsaved(cx) {
        drop_dialog(w, cx);
    } else if let Some(d) = dialog_mut(w, cx) {
        d.outlived = true;
        // The picker under it was the other call's.
        ui_mut(w, cx).shut();
    }
}

/// "Save" or "Try again".
fn submit(w: WindowId, cx: &mut App) {
    super::drop_foreign(w, cx);
    let Some(state) = state_of(w, cx) else {
        return;
    };
    let Some(d) = dialog(w, cx).filter(|d| d.can_save(&state, cx)) else {
        return;
    };
    let (community, asset, base_rev, nr) = (d.community, d.asset, d.base_rev, d.nr);
    let name = d.fields.name(cx);
    let new = (name.clone(), d.fields.icon().to_owned());
    if let Some(d) = dialog_mut(w, cx) {
        d.saving = true;
        d.saves += 1;
        d.told = None;
        d.fields.set_enabled(false);
    }
    cx.refresh_windows();
    let answer = super::edit_sound(w, community, asset, base_rev, new, cx);
    cx.spawn(async move |cx| {
        let result = answer.await;
        cx.update(|cx| answered(w, nr, name, result, cx));
    })
    .detach();
}

/// The edit's answer. For a dialog that is not there any more it changes and says nothing; none closes while it saves.
fn answered(w: WindowId, nr: u64, name: String, result: Result<(), EditError>, cx: &mut App) {
    let Some(state) = state_of(w, cx) else {
        return;
    };
    let Some(d) = dialog_mut(w, cx).filter(|d| d.nr == nr) else {
        return;
    };
    // Offline, nothing was sent and nothing asked. Every other answer comes after the sound was read again, so an earlier
    // save that landed is known by it.
    d.unsure = match result {
        Err(EditError::Other) => true,
        Err(EditError::Offline) => d.unsure,
        _ => false,
    };
    match result {
        Ok(()) => {
            finish(w, cx);
            let saved = tf("soundboard.edit.saved", &[("name", &name)]);
            show_toast_in(Some(w), saved, cx);
        }
        Err(EditError::NameTaken) => d.tell(Told::Taken(name)),
        Err(EditError::Offline) if d.unsure => d.tell(Told::Unsure),
        Err(EditError::Offline) => d.tell(Told::Offline),
        Err(EditError::TimedOut) => d.tell(Told::TimedOut),
        Err(EditError::Forbidden) => d.tell(Told::Forbidden),
        Err(EditError::Removed { by }) => d.tell(Told::Removed(somebody(&state, by))),
        Err(EditError::Changed { by }) => {
            d.unseen = true;
            d.tell(if by.is_some() && by == state.account.user_id {
                Told::Mine
            } else {
                Told::Changed(changer(&state, by))
            });
        }
        Err(EditError::Other) => d.tell(Told::Unsure),
    }
    cx.refresh_windows();
}

/// Brings the dialog up to `state` before it is drawn: its place among the tiles, a removal or a right that is gone, and
/// the newer version a refusal told of.
fn follow(w: WindowId, state: &AppState, window: &mut Window, cx: &mut App) {
    let Some(d) = dialog(w, cx) else {
        return;
    };
    let (community, asset, favourites) = (d.community, d.asset, d.favourites);
    let entry = entry_of(state, community, asset);
    let query = ui_of(w, cx).map(|u| u.query.clone()).unwrap_or_default();
    let index = entry
        .and_then(|_| PickerView::of(state, &query, std::time::Instant::now()))
        .and_then(|v| {
            let mut section = v.tiles.iter().filter(|t| t.favourite_section == favourites);
            section.position(|t| t.entry.asset == asset)
        });
    let catalog = state.soundboard.catalogs.get(&community);
    let by = catalog.and_then(|c| c.removed.get(&asset).copied());
    let Some(d) = dialog_mut(w, cx) else {
        return;
    };
    d.index = index.unwrap_or(d.index);
    let member = super::still_in(state, community, &mut d.server);
    // The answer says what became of an edit that is out.
    if !d.saving {
        match (&d.told, entry) {
            // Who removed it became known after that it was: said once, then the words stay.
            (Some(Told::Removed(None)), _) => {
                if let Some(name) = somebody(state, by) {
                    d.told = Some(Told::Removed(Some(name)));
                }
            }
            (Some(told), _) if told.is_final() => {}
            // Without the server nothing is known of the sound, only that it cannot be edited from here.
            _ if !member => d.tell(Told::Forbidden),
            (_, None) if catalog.is_some() => d.tell(Told::Removed(somebody(state, by))),
            (_, Some(e)) if !super::can_change(state, community, e) => d.tell(Told::Forbidden),
            _ => {}
        }
    }
    if let Some(e) = entry {
        take_newer(w, state, e, window, cx);
    }
    let Some(d) = dialog_mut(w, cx) else {
        return;
    };
    if !std::mem::take(&mut d.refocus) {
        return;
    }
    let mut target = d.act.clone();
    if matches!(d.told, Some(Told::Taken(_) | Told::Changed(_))) {
        let name = d.fields.name.clone();
        name.update(cx, |s, cx| s.select_all(window, cx));
        target = name.read(cx).focus_handle(cx);
    }
    window.defer(cx, move |window, cx| target.focus(window, cx));
}

/// After a refusal told of a newer version, the next save is made on that one, and the fields show it unless it is this
/// account's own. One this device could not judge yet has its number first and its name a moment later: the fields take
/// that too, while nothing was typed since; else what was typed stays and the words say what it would replace. Any later
/// version is told at the next save.
fn take_newer(w: WindowId, state: &AppState, e: &SoundEntry, window: &mut Window, cx: &mut App) {
    let Some(d) = dialog(w, cx) else {
        return;
    };
    let nameless = d.told == Some(Told::Changed(None));
    let typed = !d.unseen && d.differs(cx);
    // Typed over, only the version the next save is made on is told, once it is known who made it.
    let due = d.unseen || (nameless && (!typed || e.edit_rev == d.base_rev && e.editor.is_some()));
    if !due || (e.edit_rev, &e.name, &e.icon) == (d.base_rev, &d.name, &d.icon) {
        return;
    }
    let mine = e.editor.is_some() && e.editor == state.account.user_id;
    let Some(d) = dialog_mut(w, cx) else {
        return;
    };
    d.unseen = false;
    d.base_rev = e.edit_rev;
    d.name = e.name.clone();
    d.icon = e.icon.clone();
    if typed {
        if let Some(by) = changer(state, e.editor) {
            let sound = e.name.clone();
            d.told = Some(Told::Under { by, sound });
        }
        return;
    }
    if d.told == Some(Told::Mine) {
        if mine {
            return;
        }
        // Somebody else was faster still.
        d.told = Some(Told::Changed(None));
    }
    if d.told == Some(Told::Changed(None)) {
        d.told = Some(Told::Changed(changer(state, e.editor)));
    }
    d.fields.set_icon(&e.icon);
    let input = d.fields.name.clone();
    input.update(cx, |s, cx| {
        // Undo brings back what was typed.
        s.replace_all(e.name.clone(), window, cx);
        s.select_all(window, cx);
    });
}

/// Moves the focus where the closed dialog left word to, and keeps the selection on the tile it came back to while the
/// list changes. Drawn before the picker, which reads the selection.
pub(super) fn settle(w: WindowId, state: &AppState, window: &mut Window, cx: &mut App) {
    let Some(ui) = ui_of(w, cx) else {
        return;
    };
    let (returning, Some(back)) = (ui.back.is_some(), ui.back.or(ui.held)) else {
        return;
    };
    if !ui.open {
        let button = ui.button_focus.clone().filter(|_| returning);
        let ui = ui_mut(w, cx);
        (ui.back, ui.held) = (None, None);
        if let Some(button) = button {
            window.defer(cx, move |window, cx| button.focus(window, cx));
        }
        return;
    }
    let found = |query: &str| {
        let view = PickerView::of(state, query, std::time::Instant::now())?;
        place(&view, back)
    };
    let mut at = found(&ui.query);
    let (grid, search) = (ui.grid_focus.clone(), ui.search.clone());
    if at.is_none() && returning && matches!(back, Back::Tile { .. }) {
        // The search hides the sound's new name.
        at = found("");
        if at.is_some() {
            ui_mut(w, cx).query.clear();
            if let Some(search) = &search {
                search.update(cx, |s, cx| s.set_value("", window, cx));
            }
        }
    }
    let ui = ui_mut(w, cx);
    ui.back = None;
    if let Some(i) = at {
        ui.selected = i;
        ui.held = matches!(back, Back::Tile { .. }).then_some(back);
    }
    if !returning {
        return;
    }
    // The empty card has no search field, and holds the focus where the tiles did.
    let empty = PickerView::of(state, "", std::time::Instant::now()).is_none_or(|v| v.empty);
    let target = if at.is_some() || empty {
        grid
    } else {
        search.map(|s| s.read(cx).focus_handle(cx))
    };
    if let Some(target) = target {
        window.defer(cx, move |window, cx| target.focus(window, cx));
    }
}

/// The tile `back` means, if `view` shows one: the sound in its section, else wherever it is; or the one at the place.
fn place(view: &PickerView, back: Back) -> Option<usize> {
    let tiles = view.tiles.iter();
    match back {
        Back::Tile { asset, favourites } => {
            let mine = |t: &super::picker::Tile| t.entry.asset == asset;
            tiles
                .clone()
                .position(|t| mine(t) && t.favourite_section == favourites)
                .or_else(|| view.tiles.iter().position(mine))
        }
        Back::Place { favourites, index } => {
            let (first, len) = if favourites {
                (0, view.favourites)
            } else {
                (view.favourites, tiles.len() - view.favourites)
            };
            (index < len).then_some(first + index)
        }
    }
}

/// The clip: its preview, its bars, how long it is and who added it.
fn clip_row(w: WindowId, state: &AppState, d: &EditDialog, cx: &App) -> AnyElement {
    let asset = d.asset;
    let length = waveform::seconds(d.duration_ms);
    let words = match dilla_client::features::search::name_of(state, d.uploader) {
        Some(name) => tf(
            "soundboard.edit.clip",
            &[("length", &length), ("name", &name)],
        ),
        None => tf("soundboard.edit.length", &[("length", &length)]),
    };
    let bars = d.bars.iter().map(|b| {
        div()
            .flex_none()
            .w(px(m::BAR_W))
            .h(px(m::CLIP_BAR_MIN + b * (m::CLIP_H - m::CLIP_BAR_MIN)))
            .rounded(px(m::BAR_W / 2.0))
            .bg(color::CONTROL_EDGE_KEY)
    });
    div()
        .flex()
        .items_center()
        .gap(px(m::CLIP_GAP))
        .child(round_play(
            "edit-sound-preview",
            t("soundboard.preview"),
            &d.preview,
            (m::CLIP_BTN, m::CLIP_GLYPH, color::CONTROL_EDGE),
            super::call_of(w, cx).is_some(),
            move |cx| {
                if let Some(d) = dialog_mut(w, cx) {
                    d.previewed = true;
                }
                super::preview_sound(w, asset, cx);
            },
        ))
        .child(
            div()
                .flex()
                .flex_1()
                .min_w(px(
                    m::CLIP_BARS as f32 * (m::BAR_W + m::CLIP_BAR_GAP) - m::CLIP_BAR_GAP
                ))
                .items_center()
                .gap(px(m::CLIP_BAR_GAP))
                .h(px(m::CLIP_H))
                .children(bars),
        )
        .child(
            div()
                .id("edit-sound-clip")
                .a11y(Role::Label, words.clone())
                .min_w_0()
                .child(line(words, text::BTN, root_line_height(text::BTN), color::FG_2).ellipsis()),
        )
        .into_any_element()
}

/// The dialog of `window`, while open.
pub fn draw(
    w: WindowId,
    state: &AppState,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    follow(w, state, window, cx);
    let name = dialog(w, cx)?.fields.name.clone();
    name.update(cx, |s, cx| fit(s, window, cx));
    if let Some(d) = dialog_mut(w, cx).filter(|d| d.saving && d.announced != d.saves) {
        d.announced = d.saves;
        window.defer(cx, |window, cx| {
            announce(t("soundboard.edit.saving"), window, cx);
        });
    }
    let d = dialog(w, cx)?;
    let trouble = d.trouble(state, cx).map(SharedString::from);
    let over = d.told.as_ref().is_some_and(Told::is_final);
    let words = d.told.as_ref().and_then(|told| {
        let words = told.words(&d.server)?;
        Some(alert("edit-sound-alert", d.saves, words, told.tone(), true))
    });
    let under = match &trouble {
        Some(words) => alert(
            "edit-sound-trouble",
            0,
            words.to_string(),
            color::DANGER,
            false,
        ),
        None => div()
            .id("edit-sound-hint")
            .a11y(Role::Note, t("soundboard.edit.hint"))
            .child(flow_paragraph(
                t("soundboard.edit.hint"),
                text::META,
                m::HINT_LH,
                color::FG_3,
            ))
            .into_any_element(),
    };
    let body = div()
        .debug_selector(|| "edit-sound-dialog".to_owned())
        .flex()
        .flex_col()
        .gap(px(m::EDIT_GAP))
        .children(words)
        .child(clip_row(w, state, d, cx))
        .child(d.fields.draw(w, trouble, window, cx))
        .child(under);
    let label = if over {
        t("soundboard.edit.close")
    } else if d.saving {
        t("soundboard.edit.saving")
    } else if d.told.as_ref().is_some_and(Told::may_retry) {
        t("soundboard.edit.retry")
    } else {
        t("soundboard.edit.save")
    };
    let act = Button::new("edit-sound-act-button", label)
        .variant(ButtonVariant::Accent)
        .size(ButtonSize::Dialog)
        .focus_handle(&d.act)
        .disabled(!over && !d.can_save(state, cx))
        .on_click(move |_, _, cx| if over { close(w, cx) } else { submit(w, cx) });
    let lead = tf("soundboard.edit.lead", &[("server", &d.server)]);
    let saving = d.saving;
    Some(
        dialog_frame(
            w,
            ("edit-sound-dialog", "edit-sound-close"),
            t("soundboard.edit.title"),
            t("soundboard.edit.cancel"),
            saving,
            close,
        )
        .show_default_close(!over)
        .initial_focus(InitialFocus::Handle(if over {
            d.act.clone()
        } else {
            d.fields.name.read(cx).focus_handle(cx)
        }))
        .description(flow_paragraph(
            lead.clone(),
            text::UI,
            root_line_height(text::UI),
            color::FG_2,
        ))
        .a11y_description(lead)
        .body(body)
        .footer(
            div()
                .debug_selector(|| "edit-sound-act".to_owned())
                .child(act),
        )
        .into_any_element(),
    )
}

/// The sound the pictures edit (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
pub(super) const SAMPLE: &str = "ba dum tss";

/// The sound called `name`: its tile in the server's section and its asset (feature `test-hooks`).
#[cfg(feature = "test-hooks")]
pub(super) fn sample(w: WindowId, name: &str, cx: &App) -> Result<(usize, AssetId), String> {
    let view = state_of(w, cx)
        .and_then(|s| PickerView::of(&s, "", std::time::Instant::now()))
        .ok_or("no picker")?;
    let mut tiles = view.tiles.iter().enumerate().skip(view.favourites);
    let (index, tile) = tiles
        .find(|(_, t)| t.entry.name == name)
        .ok_or_else(|| format!("no sound called {name}"))?;
    Ok((index, tile.entry.asset))
}

/// The automation build's `sound-sim edit-<what>` (feature `test-hooks`): puts the open dialog in the state `what` names, with
/// a drawn clip. Nothing is sent.
#[cfg(feature = "test-hooks")]
pub(super) fn simulate(
    w: WindowId,
    what: &str,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    if what == "icons" {
        super::fields::set_icon_open(w, true, window, cx);
        return Ok(());
    }
    let d = dialog_mut(w, cx).ok_or("the edit dialog did not open")?;
    d.bars = (0..m::CLIP_BARS)
        .map(|i| (i as f32 * 1.9).sin().abs() * (1.0 - i as f32 / 40.0))
        .collect();
    let mira = || Some("Mira".to_owned());
    let (name, told) = match what {
        "" => (None, None),
        "empty" => (Some(""), None),
        "taken" => (Some("rimshot"), Some(Told::Taken("rimshot".to_owned()))),
        "full" => (Some("Alla ska lyda på mig nu!"), None),
        "ready" => (Some("rimshot"), None),
        "saving" => {
            d.saving = true;
            d.fields.set_enabled(false);
            (Some("rimshot"), None)
        }
        "offline" => (Some("rimshot"), Some(Told::Offline)),
        "timed-out" => (Some("rimshot"), Some(Told::TimedOut)),
        "forbidden" => (Some("rimshot"), Some(Told::Forbidden)),
        "removed" => (Some("rimshot"), Some(Told::Removed(mira()))),
        "removed-unnamed" => (Some("rimshot"), Some(Told::Removed(None))),
        "changed" => (None, Some(Told::Changed(mira()))),
        "unsure" => (Some("rimshot"), Some(Told::Unsure)),
        "failed" => (Some("rimshot"), Some(Told::Mine)),
        other => return Err(format!("`edit-{other}` is no state of the edit dialog")),
    };
    if let Some(told) = told {
        d.tell(told);
    }
    let input = d.fields.name.clone();
    if let Some(name) = name {
        input.update(cx, |s, cx| s.set_value(name, window, cx));
    }
    Ok(())
}
