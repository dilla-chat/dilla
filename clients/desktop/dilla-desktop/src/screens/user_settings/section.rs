//! The entity behind the Profile, Devices and Appearance sections: the form's fields, the open dialog and what is in flight.
//! The views of each section are `impl UserSettings` in [`super::profile`], [`super::appearance`] and below (Devices).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Styled, Subscription, Window, div,
};
use gpui_component::input::{InputEvent, InputState, TextareaState};
use zeroize::Zeroizing;

use dilla_client::ClientError;
use dilla_client::features::profile::ProfilePatch;
use dilla_client::state::DeviceId;
use dilla_client::state::profile::DeviceEntry;
use dilla_client::state::profile::{DensitySetting, MotionSetting};
use dilla_desktop_ui::components::action_menu::MenuItem;
use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind, InitialFocus};
use dilla_desktop_ui::components::settings::frame::FIELD_AIR;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::{self, SettingsGroup};
use dilla_desktop_ui::components::settings::states::{CouldNotLoad, Skeleton};
use dilla_desktop_ui::components::text_field::{Frame, TextField};
use dilla_desktop_ui::components::toast::show_toast_in;
use dilla_desktop_ui::text::{flow_paragraph, line};
use dilla_desktop_ui::tokens::{color, text};

use super::device_row::DeviceRow;
use super::devices::{
    KeyDialogBody, KeyEntry, RowAction, action_of, can_rename, client_gone_line, key_dialog_body,
    meta_of, ordered, refusal_line, rename_label, rename_start, root_mismatch_line, short_id,
    title_of,
};
use super::draft::{Fields, ProfileDraft};
use crate::router::UserSection;
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// The gap a key dialog's body keeps around the box that says no key can work (board S09).
const BOX_AIR: f32 = 12.0;
/// `.d-recovery-key-field__input`: the recovery-key field's 40px input (2.5rem).
const KEY_FIELD: Frame = Frame {
    height: 40.0,
    pad_y: 0.0,
    line: 0.0,
};

/// The dialog open over Settings -> Devices or Settings -> Sync.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsDialog {
    Rename(DeviceId),
    /// A device the signed list names: removed with the recovery key.
    Revoke(DeviceId),
    /// A live device in no signed list: removed without a key.
    RemoveUnlisted(DeviceId),
    /// This device: sign out and remove it (with the recovery key).
    SignOut,
    /// Settings -> Sync: the recovery key, typed once to turn sync on on this device ([`super::sync`]).
    SyncKey,
}

/// What one recovery-key dialog says and does ([`UserSettings::recovery_key_dialog`]): Devices' remove and sign-out
/// dialogs, and Sync's turn-on dialog.
pub(super) struct KeyDialog {
    /// The element ids: the dialog, its key field, its refusal banner and its confirm button.
    pub ids: [&'static str; 4],
    pub open: bool,
    /// The line over the body (the device a removal names); none for the rest.
    pub subject: Option<AnyElement>,
    pub title: &'static str,
    pub body: &'static str,
    pub confirm: &'static str,
    pub variant: ButtonVariant,
}

pub struct UserSettings {
    pub(super) which: UserSection,
    pub(super) ctx: SlotCx,
    /// What was asked of the client when the section opened.
    requested: Vec<UserSection>,
    // Profile
    pub(super) draft: Rc<RefCell<ProfileDraft>>,
    pub(super) display: Entity<InputState>,
    pub(super) status: Entity<InputState>,
    pub(super) bio: Entity<TextareaState>,
    /// Set when the account's fields moved the draft, or the draft bar's Reset (or Discard) put the baseline back: the
    /// inputs take the draft's text at the next draw.
    sync_inputs: Rc<Cell<bool>>,
    /// The window this view draws in (its first frame records it).
    pub(super) wid: Option<gpui::WindowId>,
    // Devices
    pub(super) dialog: Option<SettingsDialog>,
    rename: Entity<InputState>,
    /// The recovery-key field of whichever key dialog is open (Devices' or Sync's): emptied whenever a dialog closes.
    pub(super) key: Entity<InputState>,
    pub(super) key_entry: KeyEntry,
    /// The open key dialog shows that no key can work, in place of the field.
    key_dead: bool,
    /// The Close button of the key dialogs.
    key_close: FocusHandle,
    rename_error: Option<String>,
    rename_busy: bool,
    plain_busy: bool,
    plain_error: Option<String>,
    /// The section whose read failed, and its code (Profile, Devices and Appearance each say so in a banner, their own
    /// only).
    pub(super) load_error: Option<(UserSection, String)>,
    /// The device list's read is in flight (Devices & sync shows its loading card).
    devices_loading: bool,
    // Appearance
    /// The density chosen in a window without a client (a fixture's), shown instead of the store's; `None` with a client.
    pub(super) local_density: Option<dilla_client::state::profile::DensitySetting>,
    /// The motion choice kept the same way as [`Self::local_density`].
    pub(super) local_motion: Option<dilla_client::state::profile::MotionSetting>,
    /// The draft bar's Save started a save of the Profile draft: its patch comes back here, where the client is
    /// (Profile registers with the host's `SlotCx::workspace`).
    save_requests: tokio::sync::mpsc::UnboundedSender<ProfilePatch>,
    _subscriptions: Vec<Subscription>,
}

/// What the Profile, Appearance and Devices & sync sections ask of the client: a Profile save, the density, the motion
/// choice, a device's name (`Devices::rename`), a sync pass (`Sync::sync_now`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProfileCall {
    Update(ProfilePatch),
    Density(DensitySetting),
    Motion(MotionSetting),
    /// `client.devices().rename(id, label)`: `None` clears the name.
    RenameDevice(DeviceId, Option<String>),
    /// `client.sync().sync_now()`, which answers nothing: its reply is `Ok` at once.
    SyncNow,
    /// `client.devices().refresh()`: the device list read again (on opening, and Try again).
    RefreshDevices,
}

/// The client's answer to a [`ProfileCall`].
pub(super) type Reply = tokio::sync::oneshot::Receiver<Result<(), ClientError>>;

/// Tests (feature `test-hooks`): the client stands in here for the Profile and Appearance sections of one window. Every
/// call is recorded and answers at once: `Ok`, or a refusal while `fail` is set.
#[cfg(feature = "test-hooks")]
#[derive(Default)]
pub struct TestProfile {
    pub calls: RefCell<Vec<ProfileCall>>,
    pub fail: Cell<bool>,
    /// While set, a call gets no answer yet: its sender waits in `held` (a read still loading).
    pub hold: Cell<bool>,
    pub held: RefCell<Vec<tokio::sync::oneshot::Sender<Result<(), ClientError>>>>,
}

#[cfg(feature = "test-hooks")]
#[derive(Default)]
struct Seam(Option<Rc<TestProfile>>);

/// Tests (feature `test-hooks`): `window`'s Profile and Appearance sections call `profile` instead of a client.
#[cfg(feature = "test-hooks")]
pub fn set_test_profile(window: gpui::WindowId, profile: Rc<TestProfile>, cx: &mut App) {
    crate::per_window::get_mut::<Seam>(window, cx).0 = Some(profile);
}

fn code_of(e: &ClientError) -> String {
    match e {
        ClientError::Revoked => "E_REVOKED".to_owned(),
        ClientError::AccountDeleted { .. } => "E_ACCOUNT_DELETED".to_owned(),
        ClientError::Network(_) => "E_NETWORK".to_owned(),
        // Never a text: it can hold a folder's path.
        other => other.code().to_owned(),
    }
}

impl UserSettings {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let display = cx.new(|cx| InputState::new(window, cx));
        let status = cx.new(|cx| {
            InputState::new(window, cx).placeholder(t("settingsRedesign.profile.statusPlaceholder"))
        });
        let bio = cx.new(|cx| TextareaState::new(window, cx));
        let rename = cx.new(|cx| InputState::new(window, cx));
        let key = cx.new(|cx| InputState::new(window, cx));
        let mut subs = Vec::new();
        for input in [&display, &status] {
            subs.push(cx.subscribe_in(
                input,
                window,
                |this: &mut Self, _, event: &InputEvent, _window, cx| match event {
                    InputEvent::Change => this.edited(cx),
                    // Enter in a one-line field is the draft bar's Save.
                    InputEvent::PressEnter { .. } => this.save_from_enter(cx),
                    _ => {}
                },
            ));
        }
        subs.push(cx.subscribe_in(
            &bio,
            window,
            |this: &mut Self, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.edited(cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &key,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let typed = this.key.read(cx).value();
                    this.key_entry.typed(&typed);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.confirm_key(window, cx),
                _ => {}
            },
        ));
        subs.push(cx.subscribe_in(
            &rename,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.save_rename(window, cx);
                }
            },
        ));
        let (save_requests, mut asked) = tokio::sync::mpsc::unbounded_channel::<ProfilePatch>();
        cx.spawn(async move |this, cx| {
            while let Some(patch) = asked.recv().await {
                if this
                    .update(cx, |this, cx| this.send_profile(patch, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            save_requests,
            which: UserSection::Profile,
            ctx: SlotCx::default(),
            requested: Vec::new(),
            draft: Rc::new(RefCell::new(ProfileDraft::default())),
            display,
            status,
            bio,
            sync_inputs: Rc::new(Cell::new(true)),
            wid: None,
            dialog: None,
            rename,
            key,
            key_entry: KeyEntry::default(),
            key_dead: false,
            key_close: cx.focus_handle().tab_stop(true),
            rename_error: None,
            rename_busy: false,
            plain_busy: false,
            plain_error: None,
            load_error: None,
            devices_loading: false,
            local_density: None,
            local_motion: None,
            _subscriptions: subs,
        }
    }

    /// The frame's view for this draw: the section to draw and what the client holds.
    pub fn show(&mut self, which: UserSection, ctx: SlotCx, cx: &mut Context<Self>) {
        self.which = which;
        let saved = Fields::saved(ctx.state.profile.me.as_ref(), &ctx.state.account.username);
        // Release lets go of this view's client at once (review M5), not when the window next draws.
        if let Some(client) = ctx.client.clone() {
            crate::release::hold(
                &client,
                &cx.entity(),
                |v: &mut Self, _| v.ctx = SlotCx::default(),
                cx,
            );
        }
        self.ctx = ctx;
        let moved = {
            let mut draft = self.draft.borrow_mut();
            let before = draft.fields.clone();
            if draft.saved == Fields::default() && draft.fields == Fields::default() {
                *draft = ProfileDraft::new(saved);
            } else {
                draft.follow_account(saved);
            }
            draft.fields != before
        };
        if moved {
            self.sync_inputs.set(true);
        }
        self.register(which);
        self.request(which, cx);
    }

    /// Profile's draft is the open section of the settings host's guard (`SlotCx::workspace`): attached once (the guard
    /// keeps the first), its flags published every draw and on every change, so the draft bar, the prompt and every way out
    /// follow it. Nothing is ever sent but by the draft bar's Save (or Enter, which is that Save).
    fn register(&self, which: UserSection) {
        let Some(ws) = self.ctx.workspace.as_ref() else {
            return;
        };
        if which != UserSection::Profile {
            return;
        }
        let (asked, sync) = (self.save_requests.clone(), self.sync_inputs.clone());
        ws.borrow_mut().attach(Box::new(super::draft::DraftSection {
            draft: self.draft.clone(),
            // The save was started: its patch is sent from the view, where the client is.
            send: Rc::new(move |patch| {
                let _ = asked.send(patch);
            }),
            // Reset or Discard put the baseline back in the draft: the inputs follow at the next draw.
            reset: Rc::new(move || sync.set(true)),
        }));
        self.publish_profile();
    }

    /// Hands the Profile draft's flags to the host's guard (while Profile is the open section).
    fn publish_profile(&self) {
        if self.which != UserSection::Profile {
            return;
        }
        let Some(ws) = self.ctx.workspace.as_ref() else {
            return;
        };
        let flags = self.draft.borrow().flags();
        // The guard may be in use (a Save it is running): the next draw's publish follows then.
        if let Ok(mut ws) = ws.try_borrow_mut() {
            ws.publish(flags);
        }
    }

    /// Sends `call` to the client (or, in a test window, to its [`TestProfile`]); `None` with neither (a fixture's window).
    pub(super) fn call(&self, call: ProfileCall, cx: &App) -> Option<Reply> {
        #[cfg(feature = "test-hooks")]
        if let Some(test) = self
            .wid
            .and_then(|w| crate::per_window::get::<Seam>(w, cx))
            .and_then(|s| s.0.clone())
        {
            test.calls.borrow_mut().push(call);
            let (tx, rx) = tokio::sync::oneshot::channel();
            if test.hold.get() {
                test.held.borrow_mut().push(tx);
                return Some(rx);
            }
            let _ = tx.send(if test.fail.get() {
                Err(ClientError::Sync("E_NETWORK".into()))
            } else {
                Ok(())
            });
            return Some(rx);
        }
        let _ = cx;
        let client = self.ctx.client.as_ref()?;
        let profile = client.profile();
        Some(match call {
            ProfileCall::Update(patch) => profile.update(patch),
            ProfileCall::Density(d) => profile.set_density(d),
            ProfileCall::Motion(m) => profile.set_reduce_motion(m),
            ProfileCall::RenameDevice(id, label) => {
                dilla_client::waited(|| client.devices().rename(id, label))
            }
            ProfileCall::RefreshDevices => client.devices().refresh(),
            ProfileCall::SyncNow => {
                client.sync().sync_now();
                let (tx, rx) = tokio::sync::oneshot::channel();
                let _ = tx.send(Ok(()));
                rx
            }
        })
    }

    /// What a section needs from the client, asked once per opening.
    fn request(&mut self, which: UserSection, cx: &mut Context<Self>) {
        if self.requested.contains(&which) {
            return;
        }
        if which == UserSection::Devices {
            // Through `call` (a test window records it); nothing without a client.
            let Some(rx) = self.call(ProfileCall::RefreshDevices, cx) else {
                return;
            };
            self.requested.push(which);
            if self.load_error.as_ref().is_some_and(|(s, _)| *s == which) {
                self.load_error = None;
            }
            self.devices_loading = true;
            cx.spawn(async move |this, cx| {
                let r = rx.await;
                let _ = this.update(cx, |this, cx| this.loaded(which, r, cx));
            })
            .detach();
            cx.notify();
            return;
        }
        let Some(client) = self.ctx.client.clone() else {
            return;
        };
        self.requested.push(which);
        // The read starts again: the banner of its last refusal goes (review I5).
        if self.load_error.as_ref().is_some_and(|(s, _)| *s == which) {
            self.load_error = None;
        }
        match which {
            UserSection::Profile => {
                let rx = client.profile().load();
                cx.spawn(async move |this, cx| {
                    let r = rx.await;
                    let _ = this.update(cx, |this, cx| this.loaded(which, r, cx));
                })
                .detach();
            }
            UserSection::Appearance => {
                let rx = client.profile().load_appearance();
                cx.spawn(async move |this, cx| {
                    let r = rx.await;
                    let _ = this.update(cx, |this, cx| this.loaded(which, r, cx));
                })
                .detach();
            }
            _ => {}
        }
    }

    /// Section `which`'s read answered: a refusal is that section's `load_error` (its banner), as the Devices list has
    /// always shown; a read that went well clears that section's (review I5: one section's refusal never shows on
    /// another, and never outlives a good read).
    pub(super) fn loaded<E>(
        &mut self,
        which: UserSection,
        r: Result<Result<(), ClientError>, E>,
        cx: &mut Context<Self>,
    ) {
        if which == UserSection::Devices {
            self.devices_loading = false;
        }
        match r {
            Ok(Err(e)) => self.load_error = Some((which, code_of(&e))),
            Ok(Ok(())) if self.load_error.as_ref().is_some_and(|(s, _)| *s == which) => {
                self.load_error = None;
            }
            _ => {}
        }
        cx.notify();
    }

    /// The banner of section `which`'s failed read, `id` its element id.
    pub(super) fn load_banner(&self, which: UserSection, id: &'static str) -> Option<Banner> {
        let code = self
            .load_error
            .as_ref()
            .filter(|(s, _)| *s == which)
            .map(|(_, code)| code)?;
        Some(Banner::new(
            id,
            BannerTone::Danger,
            tf("settings.error.other", &[("code", code)]),
        ))
    }

    /// The Profile form's three controls in tab order: display name, status message, bio (the keyboard test reads them).
    pub fn profile_focus_order(&self, cx: &App) -> Vec<gpui::FocusHandle> {
        use gpui::Focusable;
        vec![
            self.display.focus_handle(cx),
            self.status.focus_handle(cx),
            self.bio.focus_handle(cx),
        ]
    }

    // ---- Profile ----

    fn fields_of_inputs(&self, cx: &App) -> Fields {
        Fields {
            display: self.display.read(cx).value().to_string(),
            // A status is one line: line breaks become spaces.
            status_msg: self.status.read(cx).value().replace(['\r', '\n'], " "),
            bio: self.bio.read(cx).value().to_string(),
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let fields = self.fields_of_inputs(cx);
        if fields == self.draft.borrow().fields {
            return;
        }
        // The draft only: nothing is sent until Save.
        self.draft.borrow_mut().edit(fields);
        self.publish_profile();
        cx.notify();
    }

    /// Enter in the display name or the status message: the draft bar's Save, through the guard.
    fn save_from_enter(&mut self, cx: &mut Context<Self>) {
        if let Some(ws) = self.ctx.workspace.clone()
            && let Ok(mut ws) = ws.try_borrow_mut()
        {
            ws.save();
        }
        self.publish_profile();
        cx.notify();
    }

    /// Sends a started save's patch (the draft is pending until the answer).
    pub(super) fn send_profile(&mut self, patch: ProfilePatch, cx: &mut Context<Self>) {
        let Some(rx) = self.call(ProfileCall::Update(patch), cx) else {
            self.profile_save_failed("E_NETWORK");
            self.publish_profile();
            cx.notify();
            return;
        };
        cx.spawn(async move |this, cx| {
            let r = rx.await;
            let _ = this.update(cx, |this, cx| {
                match r {
                    Ok(Ok(())) => this.draft.borrow_mut().save_landed(),
                    Ok(Err(e)) => this.profile_save_failed(&code_of(&e)),
                    Err(_) => this.profile_save_failed("E_NETWORK"),
                }
                this.publish_profile();
                cx.notify();
            });
        })
        .detach();
        self.publish_profile();
        cx.notify();
    }

    /// The sent save failed: the draft keeps the text and the reason, and the draft bar shows its failed state (README §4).
    fn profile_save_failed(&mut self, code: &str) {
        self.draft.borrow_mut().save_failed(code);
        if let Some(ws) = self.ctx.workspace.as_ref()
            && let Ok(mut ws) = ws.try_borrow_mut()
        {
            ws.save_failed();
        }
    }

    // ---- Devices ----

    pub(super) fn open_dialog(
        &mut self,
        dialog: SettingsDialog,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plain_error = None;
        self.rename_error = None;
        self.key_entry = KeyEntry::default();
        if let SettingsDialog::Rename(id) = &dialog {
            let start = self
                .ctx
                .state
                .profile
                .devices
                .iter()
                .find(|d| d.id == *id)
                .map(|d| rename_start(d, self.ctx.state.profile.fixture_browser.as_deref()))
                .unwrap_or_default();
            self.rename
                .update(cx, |s, cx| s.set_value(start, window, cx));
        }
        self.dialog = Some(dialog);
        cx.notify();
    }

    /// Closing drops the key text and every error with it (a closed dialog keeps none).
    pub(super) fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.key_entry.busy || self.rename_busy || self.plain_busy {
            return;
        }
        self.dialog = None;
        self.key.update(cx, |s, cx| s.set_value("", window, cx));
        self.key_entry = KeyEntry::default();
        self.rename_error = None;
        self.plain_error = None;
        cx.notify();
    }

    fn name_of(&self, id: DeviceId) -> String {
        self.ctx
            .state
            .profile
            .devices
            .iter()
            .find(|d| d.id == id)
            .map_or_else(
                || id.hex().chars().take(8).collect(),
                |d| title_of(d, self.ctx.state.profile.fixture_browser.as_deref()),
            )
    }

    fn removed_toast(&self, name: &str, window: &Window, cx: &mut Context<Self>) {
        show_toast_in(
            Some(window.window_handle().window_id()),
            tf("devices.removed", &[("device", name)]),
            cx,
        );
    }

    /// A removal with the recovery key was refused with `code`. Where the stored root turns out not to be this
    /// account's, the next draw puts the reason in the field's place ([`Self::follow_key_dialog`]).
    fn key_refused(&mut self, code: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.key_entry.refused(code);
        self.read_out_refusal(window, cx);
    }

    /// Whether the open key dialog opens the recovery root. Turning sync on opens the state object only: the right key
    /// works whatever root the instance holds.
    fn needs_root(&self) -> bool {
        matches!(
            self.dialog,
            Some(SettingsDialog::Revoke(_) | SettingsDialog::SignOut)
        )
    }

    /// Keeps the open key dialog to [`key_dialog_body`] as the state changes under it, but not while a request is out:
    /// that one is answered first. When the key can no longer work, what was typed is dropped and Close takes the focus;
    /// when it can again, the field does.
    fn follow_key_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asks = matches!(
            self.dialog,
            Some(SettingsDialog::Revoke(_) | SettingsDialog::SignOut | SettingsDialog::SyncKey)
        );
        let dead = self.needs_root()
            && !self.key_entry.busy
            && matches!(
                key_dialog_body(&self.ctx.state),
                KeyDialogBody::CannotWork(_)
            );
        if dead == self.key_dead {
            return;
        }
        self.key_dead = dead;
        let focus = if dead {
            self.key.update(cx, |s, cx| s.set_value("", window, cx));
            self.key_entry = KeyEntry::default();
            self.key_close.clone()
        } else if asks {
            self.key.read(cx).focus_handle(cx)
        } else {
            return;
        };
        // The reason is read once, by the window's announcer: the box is silent. Not while this view draws.
        let reason = match key_dialog_body(&self.ctx.state) {
            KeyDialogBody::CannotWork(line) if dead => Some(line),
            _ => None,
        };
        window.defer(cx, move |window, cx| {
            focus.focus(window, cx);
            if let Some(line) = reason {
                dilla_desktop_ui::a11y::announce_once(line, window, cx);
            }
        });
    }

    /// Reads the open key dialog's new banner out, once: the banner is silent. A refusal at the field is the field's own
    /// alert.
    pub(super) fn read_out_refusal(&self, window: &mut Window, cx: &mut Context<Self>) {
        // A dialog that can take no key any more shows the reason for that, not this refusal.
        if self.needs_root()
            && matches!(
                key_dialog_body(&self.ctx.state),
                KeyDialogBody::CannotWork(_)
            )
        {
            return;
        }
        if let Some(line) = &self.key_entry.banner {
            dilla_desktop_ui::a11y::announce_once(line.clone(), window, cx);
        }
    }

    fn confirm_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(dialog) = self.dialog.clone() else {
            return;
        };
        // The unavailable button still takes a press; it sends nothing.
        if self.key_dead {
            return;
        }
        if dialog == SettingsDialog::SyncKey {
            self.confirm_sync_key(window, cx);
            return;
        }
        if !matches!(dialog, SettingsDialog::Revoke(_) | SettingsDialog::SignOut) {
            return;
        }
        if !self.key_entry.submit() {
            cx.notify();
            return;
        }
        let Some(client) = self.ctx.client.clone() else {
            self.key_refused("E_NETWORK", window, cx);
            cx.notify();
            return;
        };
        let key = Zeroizing::new(self.key.read(cx).value().to_string());
        let (rx, name) = match &dialog {
            SettingsDialog::Revoke(id) => (
                dilla_client::waited(|| client.devices().revoke(*id, Some(key))),
                Some(self.name_of(*id)),
            ),
            _ => {
                // A call this device is in is left first (re-review M3): its self-Remove reaches the server while the
                // device is still listed; then the device signs itself out and removes itself.
                let (tx, rx) = tokio::sync::oneshot::channel();
                let devices = client.devices();
                let left = crate::screens::voice::leave_call(&client, cx);
                cx.spawn(async move |_, _| {
                    let _ = left.await;
                    // Only the removal is the dialog's request: leaving the call above is not, and stays outside.
                    let removal = dilla_client::waited(|| devices.sign_out_and_remove(key));
                    if let Ok(r) = removal.await {
                        let _ = tx.send(r);
                    }
                })
                .detach();
                (rx, None)
            }
        };
        cx.spawn_in(window, async move |this, cx| {
            let r = rx.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.key_entry.busy = false;
                match r {
                    Ok(Ok(())) => {
                        if let Some(name) = &name {
                            this.removed_toast(name, window, cx);
                        }
                        this.close_dialog(window, cx);
                    }
                    Ok(Err(e)) => this.key_refused(&code_of(&e), window, cx),
                    Err(_) => this.key_refused("E_NETWORK", window, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn confirm_plain(&mut self, id: DeviceId, window: &mut Window, cx: &mut Context<Self>) {
        if self.plain_busy {
            return;
        }
        let Some(client) = self.ctx.client.clone() else {
            return;
        };
        self.plain_busy = true;
        self.plain_error = None;
        let name = self.name_of(id);
        let rx = dilla_client::waited(|| client.devices().revoke(id, None));
        cx.spawn_in(window, async move |this, cx| {
            let r = rx.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.plain_busy = false;
                match r {
                    Ok(Ok(())) => {
                        this.removed_toast(&name, window, cx);
                        this.close_dialog(window, cx);
                    }
                    Ok(Err(e)) => this.plain_error = Some(refusal_line(&code_of(&e))),
                    Err(_) => this.plain_error = Some(client_gone_line()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn save_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(SettingsDialog::Rename(id)) = self.dialog.clone() else {
            return;
        };
        if self.rename_busy {
            return;
        }
        let typed = self.rename.read(cx).value().to_string();
        let label = match rename_label(&typed) {
            Ok(l) => l,
            Err(_) => {
                self.rename_error = Some(tf("settings.error.other", &[("code", "E_BAD_INPUT")]));
                cx.notify();
                return;
            }
        };
        // `client.devices().rename(id, label)` (or, in a test window, its record); nothing without a client.
        let Some(rx) = self.call(ProfileCall::RenameDevice(id, label), cx) else {
            return;
        };
        self.rename_busy = true;
        self.rename_error = None;
        cx.spawn_in(window, async move |this, cx| {
            let r = rx.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.rename_busy = false;
                match r {
                    Ok(Ok(())) => this.close_dialog(window, cx),
                    Ok(Err(e)) => this.rename_error = Some(refusal_line(&code_of(&e))),
                    Err(_) => this.rename_error = Some(client_gone_line()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The device list, this device first. While the list is missing this device's own row is drawn from the local identity,
    /// so Sign out stays reachable.
    fn rows(&self) -> Vec<DeviceEntry> {
        let mut rows = ordered(&self.ctx.state.profile.devices);
        if !rows.iter().any(|d| d.own)
            && let Some(id) = self.ctx.state.account.device_id
        {
            rows.insert(
                0,
                DeviceEntry {
                    id,
                    tier: 1,
                    signer_tier: 1,
                    last_seen: 0,
                    revoked_at: None,
                    label: None,
                    listed: true,
                    own: true,
                },
            );
        }
        rows
    }

    /// One device's row: its name and tags, the meta line, the visible Rename (named by the device), its action (Sign out
    /// for this device, Remove for the others: each opens its own confirm, unchanged) and the context menu.
    fn device_row(&self, i: usize, d: &DeviceEntry, now: u64, cx: &mut Context<Self>) -> DeviceRow {
        let this = cx.entity();
        let id = d.id;
        let browser = self.ctx.state.profile.fixture_browser.as_deref();
        let name = title_of(d, browser);
        let meta = meta_of(d, now);
        let mut row = DeviceRow::new(("device", i), name.clone()).seen(meta.seen);
        if let Some(state) = meta.state {
            row = row.state(state);
        }
        // The automation build names the row's action (`device-<i>-action`, the fixtures' steps).
        #[cfg(feature = "automation")]
        {
            row = row.action_probe(crate::screens::channel_list::probe_id(
                "device",
                &format!("{i}-action"),
            ));
        }
        if d.own {
            // The prototype: only the "This device" tag (the platform tag is gone with the redesign).
            row = row.own_label(t("devices.thisBrowser"));
        }
        if can_rename(d) {
            let open = this.clone();
            row = row.rename(
                t("devices.rename"),
                tf("settingsRedesign.devices.renameNamed", &[("name", &name)]),
                move |_, window, cx| {
                    open.update(cx, |v, cx| {
                        v.open_dialog(SettingsDialog::Rename(id), window, cx);
                    });
                },
            );
            let open = this.clone();
            row = row.menu(
                tf("signalSettings.menu.device", &[("name", &name)]),
                vec![MenuItem::new("rename", t("devices.rename"))],
                move |_, window, cx| {
                    open.update(cx, |v, cx| {
                        v.open_dialog(SettingsDialog::Rename(id), window, cx);
                    });
                },
            );
        }
        if let Some(action) = action_of(d) {
            let label = match action {
                RowAction::SignOut => t("workspace.signOut"),
                RowAction::Revoke | RowAction::RemoveUnlisted => t("devices.revoke"),
            };
            row = row.action(label, move |_, window, cx| {
                this.update(cx, |v, cx| {
                    let dialog = match action {
                        RowAction::SignOut => SettingsDialog::SignOut,
                        RowAction::Revoke => SettingsDialog::Revoke(id),
                        RowAction::RemoveUnlisted => SettingsDialog::RemoveUnlisted(id),
                    };
                    v.open_dialog(dialog, window, cx);
                });
            });
        }
        row
    }

    /// Try again after the device list could not be read: the same read, once more.
    fn reread_devices(&mut self, cx: &mut Context<Self>) {
        self.requested.retain(|s| *s != UserSection::Devices);
        self.request(UserSection::Devices, cx);
    }

    /// Devices & sync (README §5, the `s_devices` prototype): This device, Other devices (with its note; drawn while there
    /// are any) and Sync, 28px apart under the section head. The Sync group is where `/settings/sync` opens (ruling R6).
    fn devices_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let now = self.ctx.clock.now();
        let mut this_rows = Vec::new();
        let mut other_rows = Vec::new();
        for (i, d) in self.rows().iter().enumerate() {
            let row = self.device_row(i, d, now, cx).into_any_element();
            if d.own {
                this_rows.push(row);
            } else {
                other_rows.push(row);
            }
        }
        let mut groups = div()
            .flex()
            .flex_col()
            .w_full()
            .gap(dilla_desktop_ui::tokens::settings::GROUP_GAP);
        if !this_rows.is_empty() {
            groups = groups.child(crate::screens::settings_reveal::anchored_block(
                "devices-this",
                div()
                    .debug_selector(|| "devices-group-this".to_owned())
                    .child(
                        SettingsGroup::new(
                            "devices-this",
                            t("settingsRedesign.devices.group.this"),
                        )
                        .card(this_rows),
                    ),
            ));
        }
        // README §9: while a list not yet known is read, a loading card; a read that failed, "Could not load devices."
        // with Try again (the code is never said), over the rows already known. This device's row stays above either,
        // so Sign out is always reachable.
        let failed = self
            .load_error
            .as_ref()
            .is_some_and(|(s, _)| *s == UserSection::Devices);
        if self.devices_loading && self.ctx.state.profile.devices.is_empty() {
            // states.png, the "Loading" cell: three rows.
            groups = groups.child(Skeleton::new(
                "devices-loading",
                3,
                t("settingsRedesign.state.loading.devices"),
            ));
        } else if failed {
            let this = cx.entity().downgrade();
            groups = groups.child(CouldNotLoad::new(
                "devices-load-error",
                t("settingsRedesign.state.couldNotLoad.devices"),
                t("settingsRedesign.state.retry"),
                move |_, cx| {
                    let _ = this.update(cx, |v, cx| v.reread_devices(cx));
                },
            ));
        }
        if !other_rows.is_empty() {
            groups = groups.child(
                div()
                    .debug_selector(|| "devices-group-other".to_owned())
                    .child(
                        SettingsGroup::new(
                            "devices-other",
                            t("settingsRedesign.devices.group.other"),
                        )
                        .note(t("settingsRedesign.devices.other.note"))
                        .card(other_rows),
                    ),
            );
        }
        groups = groups.child(crate::screens::settings_reveal::RevealTarget::block(
            "sync",
            self.sync_group(cx),
        ));

        let mut section = Section::new(section_head(
            t("settingsRedesign.nav.group.account"),
            t("settingsRedesign.nav.devicesSync"),
            t("settingsRedesign.devices.intro"),
        ));
        // Flow 03: first under the head, for as long as the state reports it.
        if let Some(line) = root_mismatch_line(&self.ctx.state) {
            section = section.block(group::Banner::new(
                "devices-root-mismatch",
                group::BannerTone::Danger,
                line,
            ));
        }
        section.block(groups).into_div().into_any_element()
    }

    /// The subject line of a remove dialog: the device's name and the first characters of its id (a label is the server's to
    /// change, so the id stays the identifier).
    fn subject(&self, id: Option<DeviceId>) -> AnyElement {
        let Some(id) = id else {
            return div().into_any_element();
        };
        let device = self.ctx.state.profile.devices.iter().find(|d| d.id == id);
        let (name, id8) = match device {
            Some(d) => (
                title_of(d, self.ctx.state.profile.fixture_browser.as_deref()),
                short_id(d, 8),
            ),
            None => (String::new(), id.hex().chars().take(8).collect()),
        };
        div()
            .flex()
            .child(line(
                format!("{name} "),
                text::BASE,
                dilla_desktop_ui::text::root_line_height(text::BASE),
                color::FG,
            ))
            .child(line(
                id8,
                text::BASE,
                dilla_desktop_ui::text::root_line_height(text::BASE),
                color::FG_3,
            ))
            .into_any_element()
    }

    fn dialogs(&mut self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let this = cx.entity();
        let close = {
            let this = this.clone();
            move |window: &mut Window, cx: &mut App| {
                this.update(cx, |v, cx| v.close_dialog(window, cx));
            }
        };
        let mut out: Vec<AnyElement> = Vec::new();

        // The name dialog.
        let renaming = matches!(self.dialog, Some(SettingsDialog::Rename(_)));
        let mut field = TextField::new(
            "devices-rename-name",
            t("devices.renameLabel"),
            &self.rename,
        )
        .hint(t("devices.renameBody"))
        .note(t("devices.renameServerReads"))
        .hint_width(DialogKind::Confirm.body_width(f32::from(window.viewport_size().width)));
        if let Some(error) = &self.rename_error {
            field = field.error(error.clone());
        }
        let save = {
            let this = this.clone();
            Button::new(
                "devices-rename-save",
                if self.rename_busy {
                    t("devices.working")
                } else {
                    t("devices.renameSave")
                },
            )
            .variant(ButtonVariant::Accent)
            .size(ButtonSize::Dialog)
            .on_click(move |_, window, cx| {
                this.update(cx, |v, cx| v.save_rename(window, cx));
            })
        };
        out.push(
            Dialog::new(
                "devices-rename",
                t("devices.renameTitle"),
                t("dialog.close"),
            )
            .open(renaming)
            .can_close(!self.rename_busy)
            // README §7.3: in a dialog with a field, the focus starts in the field.
            .initial_focus(InitialFocus::Handle(self.rename.read(cx).focus_handle(cx)))
            .body(field)
            .footer(save)
            .on_close(close.clone())
            .into_any_element(),
        );

        // The two key dialogs.
        let (open_key, subject_id, title, body, confirm) = match &self.dialog {
            Some(SettingsDialog::Revoke(id)) => (
                true,
                Some(*id),
                t("devices.revokeTitle"),
                t("devices.revokeBody"),
                t("devices.confirmRevoke"),
            ),
            Some(SettingsDialog::SignOut) => (
                true,
                None,
                t("devices.signOutTitle"),
                t("devices.signOutBody"),
                t("devices.confirmSignOut"),
            ),
            _ => (
                false,
                None,
                t("devices.revokeTitle"),
                t("devices.revokeBody"),
                t("devices.confirmRevoke"),
            ),
        };
        let subject = subject_id.map(|id| self.subject(Some(id)));
        out.push(self.recovery_key_dialog(
            window,
            KeyDialog {
                ids: [
                    "devices-key-dialog",
                    "devices-key",
                    "devices-key-banner",
                    "devices-key-confirm",
                ],
                open: open_key,
                subject,
                title,
                body,
                confirm,
                variant: ButtonVariant::Danger,
            },
            cx,
        ));

        // The plain removal of a device no signed list names.
        let unlisted = match &self.dialog {
            Some(SettingsDialog::RemoveUnlisted(id)) => Some(*id),
            _ => None,
        };
        out.push(
            ConfirmDialog::new(
                "devices-remove-unlisted",
                t("devices.removeUnlistedTitle"),
                t("devices.removeUnlistedBody"),
                t("devices.confirmRevoke"),
                t("devices.working"),
                // README §6: "Cancel" (was "Keep editing", which is the unsaved-changes prompt's alone).
                t("factorSettings.cancel"),
            )
            .open(unlisted.is_some())
            .tone(Tone::Danger)
            .busy(self.plain_busy)
            .error(self.plain_error.clone().map(SharedString::from))
            .fields(self.subject(unlisted), None)
            .on_confirm({
                let this = this.clone();
                move |window, cx| {
                    if let Some(id) = unlisted {
                        this.update(cx, |v, cx| v.confirm_plain(id, window, cx));
                    }
                }
            })
            .on_close(close)
            .into_any_element(),
        );
        out
    }

    /// KeyDialog.tsx: a form dialog (Close in its footer beside the confirm action, which is aria-disabled while the key is
    /// not whole), its body the subject, the text, a refusal and the recovery-key field with its length count. The typed
    /// key is read only when the action is confirmed, into `Zeroizing`; closing empties the field.
    pub(super) fn recovery_key_dialog(
        &self,
        window: &Window,
        d: KeyDialog,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this = cx.entity();
        let [dialog_id, field_id, banner_id, confirm_id] = d.ids;
        // While the key cannot work the reason stands where the field was, and the confirming button is unavailable.
        let cannot = match key_dialog_body(&self.ctx.state) {
            KeyDialogBody::CannotWork(line) if self.key_dead => Some(line),
            _ => None,
        };
        let mut fields = div().flex().flex_col();
        if let Some(subject) = d.subject {
            // Air under the device's line, before the box.
            let air = if cannot.is_some() { BOX_AIR } else { 0.0 };
            fields = fields.child(div().mb(gpui::px(air)).child(subject));
        }
        if let Some(line) = &cannot {
            fields = fields.child(
                group::Banner::new(banner_id, group::BannerTone::Danger, line.clone())
                    .flush()
                    .silent(),
            );
        } else {
            let mut key_field = TextField::new(field_id, t("devices.keyLabel"), &self.key)
                .frame(KEY_FIELD)
                .hint(self.key_entry.hint())
                .hint_width(
                    DialogKind::Confirm.body_width(f32::from(window.viewport_size().width)),
                );
            if let Some(e) = self.key_entry.field_error {
                key_field = key_field.error(t(e));
            }
            fields = fields.child(flow_paragraph(
                d.body.to_owned(),
                text::UI,
                dilla_desktop_ui::text::root_line_height(text::UI),
                color::FG_2,
            ));
            if let Some(banner) = &self.key_entry.banner {
                fields = fields
                    .child(Banner::new(banner_id, BannerTone::Danger, banner.clone()).wrapped());
            }
            // 12px of air over the label, and one length helper: the field's own count ("n of 52"), not a second line.
            fields = fields.child(div().mt(gpui::px(FIELD_AIR)).child(key_field));
        }
        let first = if cannot.is_some() {
            InitialFocus::Close
        } else {
            InitialFocus::Handle(self.key.read(cx).focus_handle(cx))
        };
        let confirm_button = {
            let this = this.clone();
            Button::new(
                confirm_id,
                if self.key_entry.busy {
                    t("devices.working")
                } else {
                    d.confirm
                },
            )
            .variant(d.variant)
            .size(ButtonSize::Dialog)
            .blocked(cannot.is_some() || self.key_entry.short() || self.key_entry.busy)
            .on_click(move |_, window, cx| {
                this.update(cx, |v, cx| v.confirm_key(window, cx));
            })
        };
        Dialog::new(dialog_id, d.title, t("dialog.close"))
            .open(d.open)
            .can_close(!self.key_entry.busy)
            .initial_focus(first)
            .close_handle(&self.key_close)
            .body(fields)
            .footer(confirm_button)
            .on_close(move |window, cx| {
                this.update(cx, |v, cx| v.close_dialog(window, cx));
            })
            .into_any_element()
    }
}

impl Render for UserSettings {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        self.wid = Some(window.window_handle().window_id());
        if self.sync_inputs.replace(false) {
            let f = self.draft.borrow().fields.clone();
            self.display
                .update(cx, |s, cx| s.set_value(f.display, window, cx));
            self.status
                .update(cx, |s, cx| s.set_value(f.status_msg, window, cx));
            self.bio.update(cx, |s, cx| s.set_value(f.bio, window, cx));
        }
        let body = match self.which {
            UserSection::Profile => self.profile_view(window, cx),
            // Devices & sync: the devices, then the Sync group (once its own section).
            UserSection::Devices => self.devices_view(cx),
            UserSection::Appearance => self.appearance_view(window, cx),
            _ => div().into_any_element(),
        };
        self.follow_key_dialog(window, cx);
        let dialogs = match self.which {
            UserSection::Devices => {
                let mut all = self.dialogs(window, cx);
                all.push(self.sync_dialog(window, cx));
                all
            }
            _ => Vec::new(),
        };
        div()
            .flex()
            .flex_col()
            .w_full()
            .child(body)
            .children(dialogs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::testing;

    /// Review of A7, M-1: a refusal's line on the screen holds a code, never a text that came with the error.
    #[test]
    fn a_refusal_says_a_code_and_no_folder() {
        let folder = "/home/x/.local/share";
        for e in [
            ClientError::Store(folder.into()),
            ClientError::Runtime(folder.into()),
            ClientError::Sync(folder.into()),
            ClientError::Network(folder.into()),
        ] {
            let code = code_of(&e);
            assert!(!code.contains('/') && !code.contains(' '), "{code}");
        }
        assert_eq!(code_of(&ClientError::Sync("E_TAKEN".into())), "E_TAKEN");
    }

    /// The paragraphs inside the open dialog, as last drawn.
    fn dialog_paragraphs(vcx: &mut gpui::VisualTestContext) -> Vec<String> {
        use gpui::accesskit::Role;
        let tree = vcx
            .update(|window, _| window.a11y_tree_update())
            .expect("accessibility is on");
        let nodes: std::collections::HashMap<_, _> = tree.nodes.into_iter().collect();
        let mut under: Vec<_> = nodes
            .values()
            .find(|n| matches!(n.role(), Role::Dialog | Role::AlertDialog))
            .expect("the dialog")
            .children()
            .to_vec();
        let mut found = Vec::new();
        while let Some(id) = under.pop() {
            let Some(node) = nodes.get(&id) else { continue };
            under.extend_from_slice(node.children());
            if node.role() == Role::Paragraph {
                found.extend(node.label().map(str::to_owned));
            }
        }
        found
    }

    /// Turning sync on opens the synced state, not the root: its banner says the other refusals. Such a line is read
    /// out once, and again when the person tried again and was refused again.
    #[gpui::test]
    fn the_turn_on_sync_dialog_reads_its_refusal_out_once(cx: &mut gpui::TestAppContext) {
        use dilla_client::features::sync::SyncError;
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (host, vcx) = cx.add_window_view(|window, cx| {
            testing::Host(cx.new(|cx| UserSettings::new(window, cx)))
        });
        let view = host.read_with(vcx, |h, _| h.0.clone());
        view.update_in(vcx, |v, window, cx| {
            v.which = UserSection::Devices;
            v.open_dialog(SettingsDialog::SyncKey, window, cx);
        });
        let line = refusal_line("E_NETWORK");
        let mut read = testing::ReadOut::new(vcx);
        for _ in 0..2 {
            view.update_in(vcx, |v, window, cx| {
                v.key_entry.typed(&"A".repeat(52));
                assert!(v.key_entry.submit());
                v.sync_turned_on(Ok(Err(SyncError::Network)), window, cx);
                assert_eq!(v.key_entry.banner.as_deref(), Some(line.as_str()), "shown");
                cx.notify();
            });
            read.once(&line, vcx);
            assert!(
                dialog_paragraphs(vcx).contains(&line),
                "still there for the reader's cursor"
            );
        }
    }

    /// A state whose recovery data is, or is not, this account's.
    fn rooted(mismatched: bool) -> std::sync::Arc<dilla_client::state::AppState> {
        let mut state = dilla_client::state::AppState::default();
        state.profile.root_mismatch = mismatched;
        state.diagnostics.instance_name = Some("home".into());
        std::sync::Arc::new(state)
    }

    /// The reason in a dialog that can take no key is read out once by the window's announcer, whether the dialog opens
    /// on it or the state turns under it; a refusal that arrives then is not read before it.
    #[gpui::test]
    fn the_reason_no_key_can_work_is_read_out_once(cx: &mut gpui::TestAppContext) {
        use crate::screens::user_settings::devices::root_mismatch_line;
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let line = root_mismatch_line(&rooted(true)).expect("a line");
        let revoke = SettingsDialog::Revoke(dilla_client::state::DeviceId([1; 16]));
        for dialog in [SettingsDialog::SignOut, revoke] {
            let (host, vcx) = cx.add_window_view(|window, cx| {
                testing::Host(cx.new(|cx| UserSettings::new(window, cx)))
            });
            let view = host.read_with(vcx, |h, _| h.0.clone());
            let mut read = testing::ReadOut::new(vcx);
            let set = |mismatched: bool, vcx: &mut gpui::VisualTestContext| {
                view.update(vcx, |v, cx| {
                    v.ctx.state = rooted(mismatched);
                    cx.notify();
                });
                vcx.run_until_parked();
            };
            // Opened on it.
            view.update_in(vcx, |v, window, cx| {
                v.which = UserSection::Devices;
                v.ctx.state = rooted(true);
                v.open_dialog(dialog.clone(), window, cx);
                cx.notify();
            });
            read.once(&line, vcx);
            // Turned under the open dialog, with a request's refusal arriving after the turn.
            set(false, vcx);
            view.update_in(vcx, |v, window, cx| {
                v.ctx.state = rooted(true);
                v.key_refused("E_NETWORK", window, cx);
                cx.notify();
            });
            read.once(&line, vcx);
        }
    }

    /// A key that does not open the account's data is said at the field, in words that claim no more than that.
    #[gpui::test]
    fn a_wrong_key_says_only_what_is_known(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        cx.update(|cx| cx.set_reduce_motion(true));
        let (host, vcx) = cx.add_window_view(|window, cx| {
            testing::Host(cx.new(|cx| UserSettings::new(window, cx)))
        });
        let view = host.read_with(vcx, |h, _| h.0.clone());
        view.update_in(vcx, |v, window, cx| {
            v.which = UserSection::Devices;
            v.open_dialog(SettingsDialog::SyncKey, window, cx);
            v.key_refused("E_RECOVERY_KEY", window, cx);
            cx.notify();
        });
        vcx.run_until_parked();
        let said = "This key does not open this account’s recovery data. Check every character.";
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.refresh();
            window.draw(cx).clear(cx);
            let tree = window.a11y_tree_update().expect("a tree");
            assert!(
                tree.nodes
                    .iter()
                    .any(|(_, n)| n.label() == Some(said) || n.value() == Some(said)),
                "at the field"
            );
        });
    }

    /// A refused key is the field's error; any other refusal is the banner.
    #[gpui::test]
    fn a_refused_key_is_the_fields_error(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (view, vcx) = cx.add_window_view(UserSettings::new);
        view.update_in(vcx, |v, window, cx| {
            v.key_refused("E_RECOVERY_KEY", window, cx);
            assert_eq!(v.key_entry.field_error, Some("devices.error.wrongKey"));
            assert_eq!(v.key_entry.banner, None);
            v.key_refused("E_NETWORK", window, cx);
            assert_eq!(v.key_entry.banner, Some(refusal_line("E_NETWORK")));
        });
    }

    /// The recovery data can turn out wrong while the key is on its way (the request's own answer): the request is
    /// answered first, then the reason stands in the field's place and the typed key is gone.
    #[gpui::test]
    fn a_key_on_its_way_keeps_its_dialog_until_it_is_answered(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (host, vcx) = cx.add_window_view(|window, cx| {
            testing::Host(cx.new(|cx| UserSettings::new(window, cx)))
        });
        let view = host.read_with(vcx, |h, _| h.0.clone());
        view.update_in(vcx, |v, window, cx| {
            v.which = UserSection::Devices;
            v.open_dialog(SettingsDialog::SignOut, window, cx);
            v.key
                .update(cx, |s, cx| s.set_value("A".repeat(52), window, cx));
            v.key_entry.typed(&"A".repeat(52));
            assert!(v.key_entry.submit());
            let mut state = dilla_client::state::AppState::default();
            state.profile.root_mismatch = true;
            v.ctx.state = std::sync::Arc::new(state);
            cx.notify();
        });
        vcx.run_until_parked();
        view.read_with(vcx, |v, cx| {
            assert!(!v.key_dead, "still asking: the request is out");
            assert_eq!(v.key.read(cx).value().len(), 52);
        });
        view.update_in(vcx, |v, window, cx| {
            v.key_refused("E_RECOVERY_KEY", window, cx);
            cx.notify();
        });
        vcx.run_until_parked();
        view.read_with(vcx, |v, cx| {
            assert!(v.key_dead);
            assert_eq!(v.key_entry.field_error, None, "the key is not blamed");
            assert_eq!(v.key.read(cx).value().as_ref(), "", "the typed key is gone");
        });
    }

    /// A Profile (or Appearance) read the instance refused is the section's `load_error`, shown in its banner, as the
    /// Devices list has always done; a read that went well leaves it clear.
    #[gpui::test]
    fn profile_load_failure_sets_load_error(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (view, vcx) = cx.add_window_view(|window, cx| {
            let mut v = UserSettings::new(window, cx);
            v.which = UserSection::Profile;
            v
        });
        let profile = UserSection::Profile;
        view.update(vcx, |v, cx| v.loaded(profile, Ok::<_, ()>(Ok(())), cx));
        assert_eq!(view.read_with(vcx, |v, _| v.load_error.clone()), None);
        view.update(vcx, |v, cx| {
            v.loaded(
                profile,
                Ok::<_, ()>(Err(ClientError::Sync("E_NETWORK".into()))),
                cx,
            )
        });
        assert_eq!(
            view.read_with(vcx, |v, _| v.load_error.clone()),
            Some((profile, "E_NETWORK".to_owned()))
        );
        assert!(view.read_with(vcx, |v, _| v.load_banner(profile, "x").is_some()));
    }

    /// Review I5: a section's refused read shows on that section only (a failed Devices refresh is no banner on Profile or
    /// Appearance), and a read of it that goes well clears it.
    #[gpui::test]
    fn a_later_good_read_clears_the_load_error(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let (view, vcx) = cx.add_window_view(UserSettings::new);
        let banner = |s: UserSection, vcx: &mut gpui::VisualTestContext| {
            view.read_with(vcx, |v, _| v.load_banner(s, "x").is_some())
        };
        view.update(vcx, |v, cx| {
            v.loaded(
                UserSection::Devices,
                Ok::<_, ()>(Err(ClientError::Sync("E_NETWORK".into()))),
                cx,
            );
        });
        assert!(banner(UserSection::Devices, vcx));
        assert!(!banner(UserSection::Profile, vcx), "not on Profile");
        assert!(!banner(UserSection::Appearance, vcx), "not on Appearance");
        // Another section's good read leaves it; its own clears it.
        view.update(vcx, |v, cx| {
            v.loaded(UserSection::Profile, Ok::<_, ()>(Ok(())), cx)
        });
        assert!(banner(UserSection::Devices, vcx));
        view.update(vcx, |v, cx| {
            v.loaded(UserSection::Devices, Ok::<_, ()>(Ok(())), cx)
        });
        assert!(!banner(UserSection::Devices, vcx));
    }
}
