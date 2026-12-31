//! Settings → Sign-in (web `settings/SignInFactors.tsx` and `PasswordDialog.tsx`; settings redesign README §5–§7): two
//! groups of redesign rows, Password, and Second factors (the authenticator app, the passkeys, each passkey an ordinary
//! row, and the backup codes) under its note. Every change that touches a factor asks "Confirm it is you" first
//! ([`StepUpDialog`]), then shows its own dialog, and spends the token on that one change; a refused token (spent,
//! expired) asks again, saying so. A password asks first too, a changed one also for the old password. New backup codes are shown once, in a dialog, from a zeroizing buffer.

use std::rc::Rc;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::factors::{
    BackupCodes, FactorError, FactorKind, InstanceDoc, StepUpToken,
};
use dilla_client::state::AppState;
use dilla_client::state::factors::{Factors as FactorsView, Standing};
use gpui::{
    AnyElement, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, Focusable as _,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Styled, Subscription,
    Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use zeroize::Zeroizing;

use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind};
use dilla_desktop_ui::components::factor::{CodeList, code_list_columns, copy_text};
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::SettingsRow;
use dilla_desktop_ui::components::text_field::TextField;
use dilla_desktop_ui::icon_names::IconName;

use super::changes;
use super::setup::{Choice, FactorSetupView, Lost, Origin, SetupEvent, dialog_refusal};
use super::step_up::{Notice, StepUpDialog, StepUpEvent};
use crate::screens::settings_reveal::RevealTarget;
use crate::strings::{t, tf};
use crate::tracked_box;

/// The password dialog's rhythm: 12px between its fields; the codes dialog's between its parts.
const GAP: f32 = 12.0;
/// Between "Not me" and "It was me" on a row of Recent changes.
const ANSWERS_GAP: f32 = 8.0;
/// A settings dialog's content width, for the code list's columns (`Dialog` form width less its padding).
const DIALOG_CONTENT: f32 = 432.0;
/// The shortest password the instance takes (`settings.password.error.short`).
const PASSWORD_MIN: usize = 12;

/// Whether `new`, typed twice, may be a password: the copy key of what is wrong with it.
pub(crate) fn new_password_problem(new: &str, again: &str) -> Option<&'static str> {
    if new.chars().count() < PASSWORD_MIN {
        Some("settings.password.error.short")
    } else if new != again {
        Some("settings.password.error.mismatch")
    } else {
        None
    }
}

/// What the person asked for, waiting for its step-up.
#[derive(Clone, Debug)]
enum Purpose {
    Totp,
    Passkey,
    Remove {
        kind: FactorKind,
        name: String,
    },
    Codes,
    /// A first or a changed password on an account that holds a factor.
    Password,
}

#[derive(Clone)]
enum Modal {
    None,
    /// "Confirm it is you", asked for the section's `purpose`.
    StepUp(Entity<StepUpDialog>),
    Confirm(Purpose),
    Add(Entity<FactorSetupView>),
    Codes,
    Password,
}

/// What the section first draws, before its own read: the factors slice of `state`, as the client holds it (a live
/// section) or as a screen fixture filled it. Both constructors read it here.
fn factors_of(state: &dilla_client::state::AppState) -> Option<FactorsView> {
    state.factors.factors.clone()
}

pub struct SignInSection {
    /// What the section was last drawn from: the changes and the devices of "Recent changes", and what the client read
    /// since this section's own read ([`Self::follow`]).
    state: Arc<AppState>,
    /// `None` only for a screen fixture (automation): the section draws the factors slice and asks nothing.
    client: Option<Rc<Client>>,
    server: url::Url,
    factors: Option<FactorsView>,
    instance: InstanceDoc,
    /// Whether `instance` is the instance's answer (a fixture's, or a read that came back), not the default before it.
    instance_known: bool,
    load_error: Option<String>,
    purpose: Option<Purpose>,
    token: Option<StepUpToken>,
    modal: Modal,
    busy: bool,
    error: Option<String>,
    status: Option<String>,
    codes: Zeroizing<Vec<String>>,
    old: Entity<InputState>,
    new: Entity<InputState>,
    again: Entity<InputState>,
    password_error: Option<String>,
    /// Why a first password was not set, said in the section: no fresh session, or one that got too old.
    password_refused: Option<String>,
    /// A first password waits for its fresh session, or for what became of it: the button says so and takes no press.
    waiting: bool,
    /// The open modal's subscription (the step-up dialog or the add dialog): one at a time, replaced.
    modal_sub: Option<Subscription>,
    /// The section is not on the screen ([`SignInSection::left`]).
    away: bool,
    /// Enter in any of the password dialog's fields submits it (README §7 rule 6).
    _enter: [Subscription; 3],
}

impl SignInSection {
    pub fn new(
        client: Rc<Client>,
        server: url::Url,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let factors = factors_of(&client.state().borrow());
        Self::build(Some(client), factors, server, window, cx)
    }

    /// The section comes on the screen: what it shows is read again, the devices too, whose names "Recent changes" says.
    pub fn arrived(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.away = false;
        if let Modal::Add(view) = &self.modal
            && !view.read(cx).may_bring_codes()
        {
            self.end(window, cx);
        }
        self.read_devices();
        self.refresh(window, cx);
    }

    /// The section left the screen, and is kept for the next time: nothing that was typed or confirmed waits there. New
    /// backup codes do: they are shown once, and are there when the person comes back. So does what the instance was asked
    /// already, until it answers: the answer may be the codes.
    pub fn left(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.away = true;
        let asked = match &self.modal {
            Modal::None | Modal::Codes => true,
            Modal::Add(view) => view.read(cx).may_bring_codes(),
            _ => self.busy,
        };
        if !asked {
            self.modal_sub = None;
            self.end(window, cx);
        }
    }

    /// Automation (screen fixtures, `fixture::factors`): the section with no client, drawn from the factors slice the
    /// fixture filled and the instance's document; it reads nothing again and a change asks nothing.
    #[cfg(feature = "automation")]
    pub fn fixture(
        state: &dilla_client::state::AppState,
        instance: InstanceDoc,
        server: url::Url,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self::build(None, factors_of(state), server, window, cx);
        this.instance = instance;
        this.instance_known = true;
        this
    }

    /// The section before its first read: [`Self::new`] and [`Self::fixture`] differ only in `client`.
    fn build(
        client: Option<Rc<Client>>,
        factors: Option<FactorsView>,
        server: url::Url,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let masked = |window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).masked(true))
        };
        let (old, new, again) = (masked(window, cx), masked(window, cx), masked(window, cx));
        let enter = |field: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>| {
            cx.subscribe_in(field, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. })
                    && matches!(this.modal, Modal::Password)
                {
                    this.save_password(window, cx);
                }
            })
        };
        let _enter = [
            enter(&old, window, cx),
            enter(&new, window, cx),
            enter(&again, window, cx),
        ];
        Self {
            state: Arc::default(),
            old,
            new,
            again,
            _enter,
            client,
            server,
            factors,
            instance: InstanceDoc::default(),
            instance_known: false,
            load_error: None,
            purpose: None,
            token: None,
            modal: Modal::None,
            busy: false,
            error: None,
            status: None,
            codes: Zeroizing::new(Vec::new()),
            password_error: None,
            password_refused: None,
            waiting: false,
            modal_sub: None,
            away: false,
        }
    }

    /// Draws from `state`. The factors that the client read since the last draw (another device changed them) are taken,
    /// but not under an open dialog, whose question they would change.
    pub fn follow(&mut self, state: &Arc<AppState>) {
        if !matches!(self.modal, Modal::None) || self.waiting {
            return;
        }
        let new = factors_of(state);
        if new.is_some() && new != factors_of(&self.state) {
            let listed = |f: &Option<FactorsView>| f.as_ref().map(|f| f.changes.clone());
            // A change by a device that is newer than the list of devices.
            if listed(&new) != listed(&self.factors) {
                self.read_devices();
            }
            self.factors = new;
        }
        self.state = state.clone();
    }

    /// The devices, for the names in "Recent changes"; without them a row says "another device".
    fn read_devices(&self) {
        if let Some(client) = &self.client {
            drop(client.devices().refresh());
        }
    }

    /// The section reads the factors again each time it opens.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_error = None;
        let Some(client) = &self.client else {
            return;
        };
        let read = client.factors().refresh();
        let doc = client.factors().instance();
        cx.spawn_in(window, async move |this, cx| {
            let (read, doc) = (read.await, doc.await);
            let _ = this.update(cx, |this, cx| {
                match read {
                    Ok(Some(f)) => this.factors = Some(f),
                    Ok(None) => {}
                    Err(e) => {
                        this.load_error =
                            Some(tf("factorSettings.error.load", &[("code", &e.code)]));
                    }
                }
                if let Ok(doc) = doc {
                    this.instance = doc;
                    this.instance_known = true;
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn ask(
        &mut self,
        purpose: Purpose,
        notice: Option<Notice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.purpose = Some(purpose);
        self.token = None;
        self.error = None;
        self.password_error = None;
        let dialog = cx.new(|cx| {
            StepUpDialog::new(
                self.client.as_ref().map(|c| c.factors()),
                self.server.clone(),
                self.factors.as_ref(),
                notice,
                window,
                cx,
            )
        });
        self.modal_sub = Some(cx.subscribe_in(
            &dialog,
            window,
            |this, _, e: &StepUpEvent, window, cx| match e {
                StepUpEvent::Token(token) => this.got_token(token.clone(), window, cx),
                StepUpEvent::Close => this.end(window, cx),
            },
        ));
        self.modal = Modal::StepUp(dialog);
        cx.notify();
    }

    fn got_token(&mut self, token: StepUpToken, window: &mut Window, cx: &mut Context<Self>) {
        let Some(purpose) = self.purpose.clone() else {
            return;
        };
        // Only a change this section makes itself keeps the token; an add hands it to its dialog.
        if matches!(
            purpose,
            Purpose::Remove { .. } | Purpose::Codes | Purpose::Password
        ) {
            self.token = Some(token.clone());
        }
        match purpose {
            Purpose::Totp | Purpose::Passkey => {
                let Some(client) = self.client.clone() else {
                    return;
                };
                let start = if matches!(purpose, Purpose::Totp) {
                    Choice::App
                } else {
                    Choice::Passkey
                };
                let username = client.state().borrow().account.username.clone();
                let server = self.server.clone();
                let view = cx.new(|cx| {
                    FactorSetupView::new(
                        client,
                        server,
                        Origin::Settings {
                            stepup: token,
                            start,
                        },
                        username,
                        window,
                        cx,
                    )
                });
                self.hold_setup(view, window, cx);
            }
            // README §7 rule 6: the step-up first, then the change's own confirm.
            Purpose::Remove { .. } | Purpose::Codes => self.modal = Modal::Confirm(purpose),
            Purpose::Password => self.open_password(window, cx),
        }
        cx.notify();
    }

    /// The dialog that adds a factor. Once the section has left the screen, it lasts only while an answer may still bring
    /// backup codes.
    fn hold_setup(
        &mut self,
        view: Entity<FactorSetupView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let events = cx.subscribe_in(
            &view,
            window,
            |this, _, e: &SetupEvent, window, cx| match e {
                SetupEvent::Done { added, name, .. } => {
                    this.status = Some(match (added, name) {
                        (super::setup::Added::Passkey, Some(name)) => tf(
                            "factorSettings.added.passkey",
                            &[("name", &changes::quoted(name))],
                        ),
                        _ => t("factorSettings.added.totp").to_owned(),
                    });
                    this.end(window, cx);
                    this.refresh(window, cx);
                }
                SetupEvent::StepUpLost(_) if this.away => this.end(window, cx),
                SetupEvent::StepUpLost(why) => {
                    let purpose = this.purpose.clone().unwrap_or(Purpose::Totp);
                    let notice = match why {
                        Lost::Expired => Notice::Expired,
                        Lost::Again => Notice::Again,
                    };
                    this.ask(purpose, Some(notice), window, cx);
                }
                SetupEvent::Close => this.end(window, cx),
            },
        );
        let ends = cx.observe_in(&view, window, |this, view, window, cx| {
            if this.away && matches!(this.modal, Modal::Add(_)) && !view.read(cx).may_bring_codes()
            {
                this.end(window, cx);
            }
        });
        self.modal_sub = Some(Subscription::join(events, ends));
        self.modal = Modal::Add(view);
    }

    fn empty_passwords(&self, window: &mut Window, cx: &mut Context<Self>) {
        for field in [&self.old, &self.new, &self.again] {
            field.update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    /// Whatever was open is over: nothing it held or was told stays.
    fn end(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.empty_passwords(window, cx);
        self.modal = Modal::None;
        self.purpose = None;
        self.token = None;
        self.busy = false;
        self.error = None;
        self.codes = Zeroizing::new(Vec::new());
        cx.notify();
    }

    /// SignInFactors `refusedChange`: by status and code, never by detail.
    fn refused(&mut self, e: &FactorError, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        if self.away {
            return self.refused_away(e, window, cx);
        }
        if e.is_step_up() {
            let purpose = self.purpose.clone().unwrap_or(Purpose::Codes);
            self.ask(purpose, Some(Notice::Expired), window, cx);
            return;
        }
        self.error = Some(if e.status == 409 {
            t("factorSettings.error.only").to_owned()
        } else if e.status == 404 || e.is(403, "E_FORBIDDEN") {
            t("factorSettings.error.changed").to_owned()
        } else {
            dialog_refusal(e)
                .unwrap_or_else(|| tf("factorSettings.error.other", &[("code", &e.code)]))
        });
        if e.status == 404 || e.status == 409 || e.is(403, "E_FORBIDDEN") {
            self.token = None;
            self.refresh(window, cx);
        }
        cx.notify();
    }

    /// A refusal for somebody who has left: no dialog waits for them, and what did not happen is said on the page.
    fn refused_away(&mut self, e: &FactorError, window: &mut Window, cx: &mut Context<Self>) {
        self.end(window, cx);
        self.status = Some(tf("factorSettings.error.other", &[("code", &e.code)]));
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Purpose::Remove { kind, name }) = self.purpose.clone() else {
            return;
        };
        let Some(token) = self.token.take() else {
            self.ask(Purpose::Remove { kind, name }, None, window, cx);
            return;
        };
        let Some(client) = &self.client else {
            return;
        };
        let reply = dilla_client::waited(|| client.factors().remove(token, kind.clone()));
        self.busy = true;
        cx.spawn_in(window, async move |this, cx| {
            let answer = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(()) => {
                    this.status = Some(match kind {
                        FactorKind::Totp => t("factorSettings.removed.totp").to_owned(),
                        FactorKind::Passkey(_) => tf(
                            "factorSettings.removed.passkey",
                            &[("name", &changes::quoted(&name))],
                        ),
                    });
                    this.end(window, cx);
                    this.refresh(window, cx);
                }
                Err(e) => this.refused(&e, window, cx),
            });
        })
        .detach();
    }

    fn regenerate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(token) = self.token.take() else {
            self.ask(Purpose::Codes, None, window, cx);
            return;
        };
        let Some(client) = &self.client else {
            return;
        };
        let reply = dilla_client::waited(|| client.factors().regenerate_backup_codes(token));
        // The confirm stays, saying "Making codes…", until the codes or a refusal come back.
        self.busy = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer: Result<BackupCodes, FactorError> = reply.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(codes) => {
                    this.busy = false;
                    this.error = None;
                    this.codes = codes.0;
                    this.modal = Modal::Codes;
                    this.status = Some(t("factorSettings.codesMade").to_owned());
                    this.refresh(window, cx);
                    cx.notify();
                }
                Err(e) => this.refused(&e, window, cx),
            });
        })
        .detach();
    }

    fn ask_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.waiting {
            return;
        }
        self.password_error = None;
        self.password_refused = None;
        self.status = None;
        self.empty_passwords(window, cx);
        if self.has_password() {
            return self.confirm_password(window, cx);
        }
        // A screen fixture has nobody to ask for a session.
        let Some(factors) = self.client.as_ref().map(|c| c.factors()) else {
            return self.confirm_password(window, cx);
        };
        let fresh = async move {
            factors.fresh_session().await?;
            factors.refresh().await
        };
        self.start_first_password(fresh, window, cx);
    }

    /// The instance takes a first password only on a session of the last few minutes, and a step-up belongs to its session:
    /// `fresh` comes first. It answers the factors, read again: another device may have set a password.
    fn start_first_password(
        &mut self,
        fresh: impl Future<Output = Result<Option<FactorsView>, FactorError>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.waiting = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let answer = fresh.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.waiting = false;
                let read = answer.map(|read| this.factors = read.or(this.factors.take()));
                match read {
                    Err(e) => this.password_refused = Some(password_refusal(&e)),
                    Ok(()) if this.has_password() => {
                        this.password_refused =
                            Some(t("settings.password.error.already").to_owned());
                    }
                    // The person opened something else meanwhile.
                    Ok(()) if !matches!(this.modal, Modal::None) => {}
                    Ok(()) => this.confirm_password(window, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// "Confirm it is you" before the password dialog, unless the account is known to have nothing to confirm it with.
    fn confirm_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.factors.as_ref().is_none_or(FactorsView::holds_factor) {
            self.ask(Purpose::Password, None, window, cx);
        } else {
            self.open_password(window, cx);
        }
    }

    /// The password dialog, with the keyboard in its first field (README §7 rule 3).
    fn open_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Modal::Password;
        let first = if self.has_password() {
            &self.old
        } else {
            &self.new
        };
        first.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Whether the account has a password (until the factors are read, it is taken to have one).
    fn has_password(&self) -> bool {
        self.factors.as_ref().is_none_or(|f| f.has_password)
    }

    fn save_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let has = self.has_password();
        let old = Zeroizing::new(self.old.read(cx).value().to_string());
        let new = Zeroizing::new(self.new.read(cx).value().to_string());
        let again = Zeroizing::new(self.again.read(cx).value().to_string());
        let problem = if has && old.is_empty() {
            Some("settings.password.error.oldRequired")
        } else {
            new_password_problem(&new, &again)
        };
        if let Some(p) = problem {
            self.password_error = Some(t(p).to_owned());
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.empty_passwords(window, cx);
        self.busy = true;
        // Kept until the change is made: a wrong old password does not spend it.
        let token = self.token.clone();
        let reply = dilla_client::waited(|| {
            client
                .factors()
                .change_password(has.then_some(old), new, token)
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.password_answered(has, answer, window, cx)
            });
        })
        .detach();
    }

    /// The instance answered a password change, or a first password (`has` is false: the account had none).
    fn password_answered(
        &mut self,
        has: bool,
        answer: Result<(), FactorError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        if let (true, Err(e)) = (self.away, &answer) {
            return self.refused_away(e, window, cx);
        }
        match answer {
            Ok(()) => {
                self.status = Some(
                    t(if has {
                        "settings.password.changed"
                    } else {
                        "settings.password.added"
                    })
                    .to_owned(),
                );
                if let Some(factors) = &mut self.factors {
                    factors.has_password = true;
                }
                self.end(window, cx);
                self.refresh(window, cx);
            }
            Err(e) if e.is(403, "E_FORBIDDEN") && has => {
                self.password_error = Some(t("settings.password.error.wrong").to_owned());
            }
            // It may have been set all the same.
            Err(e) if e.is(0, "E_OUTCOME_UNKNOWN") && has => {
                self.password_error = Some(t("settings.password.error.unsure").to_owned());
            }
            // The session got too old while the dialog was open, or there is a password by now; or no answer came. What
            // the instance holds decides what is said, and the next press starts on a new session.
            Err(e) if e.is(403, "E_FORBIDDEN") || e.is(0, "E_OUTCOME_UNKNOWN") => {
                self.end(window, cx);
                let read = self.client.as_ref().map(|c| c.factors().refresh());
                let read = async move {
                    match read {
                        Some(read) => read.await,
                        None => Ok(None),
                    }
                };
                self.look_for_password(e.status == 0, read, window, cx);
            }
            Err(e) if e.is_step_up() => {
                self.ask(Purpose::Password, Some(Notice::Expired), window, cx)
            }
            // The account holds a factor by now, which this device did not know.
            Err(e) if e.is(403, "E_STEP_UP_FACTOR") => {
                self.ask(Purpose::Password, None, window, cx);
                self.refresh(window, cx);
            }
            Err(e) => self.password_error = Some(password_refusal(&e)),
        }
        cx.notify();
    }

    /// Says what became of a first password that the instance refused, or left without an answer (`unanswered`), by the
    /// factors `read` now.
    fn look_for_password(
        &mut self,
        unanswered: bool,
        read: impl Future<Output = Result<Option<FactorsView>, FactorError>> + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.waiting = true;
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.waiting = false;
                let there = read.ok().flatten().map(|factors| {
                    let there = factors.has_password;
                    this.factors = Some(factors);
                    there
                });
                let says = match (there, unanswered) {
                    (Some(true), true) => {
                        this.status = Some(t("settings.password.added").to_owned());
                        None
                    }
                    (Some(true), false) => Some("settings.password.error.already"),
                    (Some(false), true) => Some("settings.password.error.noAnswer"),
                    (Some(false), false) => Some("settings.password.error.stale"),
                    (None, _) => Some("settings.password.error.unsure"),
                };
                this.password_refused = says.map(|key| t(key).to_owned());
                cx.notify();
            });
        })
        .detach();
    }

    /// The section's two groups (README §5): Password, then Second factors under its note. Each row the search names
    /// (`settings_index`: `signin-password`, `signin-totp`, `signin-passkeys`, `signin-codes`) is a reveal target.
    fn groups(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(f) = self.factors.clone() else {
            return div().child(t("factorSettings.loading")).into_any_element();
        };
        let only = (f.count() <= 1).then(|| t("factorSettings.only"));
        // The password.
        let detail = if !f.has_password {
            t("factorSettings.password.none").to_owned()
        } else {
            f.password_changed
                .map(|when| {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.as_secs());
                    tf(
                        "factorSettings.password.changed",
                        &[("when", &crate::format::relative(when, now))],
                    )
                })
                .unwrap_or_default()
        };
        let password = SettingsRow::new("signin-password", t("factorSettings.password"))
            .hint(detail)
            .child(tracked_box(
                "signin-password-action",
                Button::new(
                    "signin-password-action",
                    t(if self.waiting {
                        "factorSettings.stepUp.working"
                    } else if f.has_password {
                        "settings.password.change"
                    } else {
                        "settings.password.add"
                    }),
                )
                .size(ButtonSize::SettingsRow)
                .disabled(self.waiting)
                .on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| this.ask_password(window, cx)),
                ),
            ));
        let password_group = SettingsGroup::new(
            "signin-group-password",
            t("settingsRedesign.signin.group.password"),
        )
        .card(vec![
            RevealTarget::row("signin-password", move |ring| {
                password.ring(ring).into_any_element()
            })
            .into_any_element(),
        ]);

        let mut rows: Vec<AnyElement> = Vec::new();
        // The authenticator app.
        let totp = match f.totp {
            None => SettingsRow::new("signin-totp", t("factorSettings.totp"))
                .hint(t("factorSettings.totp.off"))
                .child(tracked_box(
                    "signin-totp-add",
                    Button::new("signin-totp-add", t("factorSettings.totp.add"))
                        .size(ButtonSize::SettingsRow)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask(Purpose::Totp, None, window, cx)
                        })),
                )),
            Some(at) => {
                let detail = tf(
                    "factorSettings.totp.on",
                    &[("date", &crate::format::day(at))],
                );
                let row = SettingsRow::new("signin-totp", t("factorSettings.totp"));
                let button = Button::new("signin-totp-remove", t("factorSettings.totp.remove"))
                    .variant(ButtonVariant::Danger)
                    .size(ButtonSize::SettingsRow);
                match only {
                    // README §9 "Off with a reason": the reason replaces the hint, in `--warn`; Remove stays, off.
                    Some(reason) => row
                        .reason(reason.into())
                        .child(tracked_box("signin-totp-remove", button.disabled(true))),
                    None => row.hint(detail).child(tracked_box(
                        "signin-totp-remove",
                        button.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.ask(
                                Purpose::Remove {
                                    kind: FactorKind::Totp,
                                    name: String::new(),
                                },
                                None,
                                window,
                                cx,
                            )
                        })),
                    )),
                }
            }
        };
        rows.push(
            RevealTarget::row("signin-totp", move |ring| {
                totp.ring(ring).into_any_element()
            })
            .into_any_element(),
        );
        // The passkeys: "Add passkey" at the head's right, one ordinary row per passkey below. An instance that does not
        // allow them says so where the hint was, in `--warn`, and the button stays, off (README §5).
        let mut head = SettingsRow::new("signin-passkeys", t("factorSettings.passkeys"));
        if f.passkeys.is_empty() {
            head = head.hint(t("factorSettings.passkeys.none"));
        }
        let refused = self.instance_known && !self.instance.passkeys;
        if refused {
            head = head.reason(t("settingsRedesign.signin.passkeyOff").into());
        }
        let add = Button::new("signin-passkey-add", t("factorSettings.passkeys.add"))
            .icon(IconName::Plus)
            .size(ButtonSize::SettingsRow);
        // Until the instance answers, Add passkey waits, off, with no reason.
        let add = if self.instance_known && self.instance.passkeys {
            add.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.ask(Purpose::Passkey, None, window, cx)
            }))
        } else {
            add.disabled(true)
        };
        let head = head.child(tracked_box("signin-passkey-add", add));
        rows.push(
            RevealTarget::row("signin-passkeys", move |ring| {
                head.ring(ring).into_any_element()
            })
            .into_any_element(),
        );
        for (i, p) in f.passkeys.iter().enumerate() {
            let name = p.name.clone();
            let id = p.id.clone();
            let detail = crate::format::day(p.created);
            let row = SettingsRow::new(
                gpui::ElementId::Name(format!("signin-passkey-{i}").into()),
                changes::plain(&p.name),
            );
            let selector = format!("signin-passkey-remove-{i}");
            let button = Button::new(
                gpui::ElementId::Name(selector.clone().into()),
                t("factorSettings.passkeys.remove"),
            )
            .a11y_name(tf(
                "factorSettings.passkeys.removeLabel",
                &[("name", &changes::quoted(&p.name))],
            ))
            .variant(ButtonVariant::Danger)
            .size(ButtonSize::SettingsRow);
            let (row, button) = match only {
                Some(reason) => (row.reason(reason.into()), button.disabled(true)),
                None => (
                    row.hint(detail),
                    button.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.ask(
                            Purpose::Remove {
                                kind: FactorKind::Passkey(id.clone()),
                                name: name.clone(),
                            },
                            None,
                            window,
                            cx,
                        )
                    })),
                ),
            };
            rows.push(
                row.child(
                    div()
                        .debug_selector(move || selector.clone())
                        .flex_none()
                        .child(button),
                )
                .into_any_element(),
            );
        }
        // The backup codes.
        let left = match f.backup_codes_left {
            0 => t("factorSettings.codes.none").to_owned(),
            1 => t("factorSettings.codes.one").to_owned(),
            n => tf("factorSettings.codes.other", &[("count", &n.to_string())]),
        };
        let codes = SettingsRow::new("signin-codes", t("factorSettings.codes"))
            .hint(left)
            .child(tracked_box(
                "signin-codes-make",
                Button::new("signin-codes-make", t("factorSettings.codes.make"))
                    .size(ButtonSize::SettingsRow)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.ask(Purpose::Codes, None, window, cx)
                    })),
            ));
        rows.push(
            RevealTarget::row("signin-codes", move |ring| {
                codes.ring(ring).into_any_element()
            })
            .into_any_element(),
        );
        let factors_group = SettingsGroup::new(
            "signin-group-factors",
            t("settingsRedesign.signin.group.factors"),
        )
        .note(t("settingsRedesign.signin.factors.note"))
        .card(rows);
        let changes = self.changes_group(&f);
        div()
            .flex()
            .flex_col()
            .w_full()
            .gap(dilla_desktop_ui::tokens::settings::GROUP_GAP)
            .child(password_group)
            .child(factors_group)
            .children(changes)
            .into_any_element()
    }

    /// "Recent changes": what the instance listed, newest first, and what to do about one that nobody here made. No
    /// group without a change (an older instance lists none).
    fn changes_group(&self, f: &FactorsView) -> Option<AnyElement> {
        if f.changes.is_empty() {
            return None;
        }
        let mut rows: Vec<AnyElement> = changes::rows(
            &self.state,
            self.server.host_str().unwrap_or_default(),
            &f.changes,
        )
        .into_iter()
        .enumerate()
        .map(|(i, row)| {
            let id = format!("signin-change-{i}");
            SettingsRow::new(gpui::ElementId::Name(id.into()), row.what.clone())
                .hint(row.detail.clone())
                .children(self.answers(i, &row))
                .into_any_element()
        })
        .collect();
        rows.push(
            SettingsRow::new("signin-not-you", t("factorSettings.changes.notYou"))
                .hint(t("factorSettings.changes.note"))
                .child(tracked_box(
                    "signin-changes-devices",
                    Button::new(
                        "signin-changes-devices",
                        t("factorSettings.changes.devices"),
                    )
                    .size(ButtonSize::SettingsRow)
                    .on_click(|_, window, cx| {
                        crate::screens::dms::navigate(
                            crate::screens::dms::Nav::Devices,
                            window,
                            cx,
                        );
                    }),
                ))
                .into_any_element(),
        );
        Some(
            RevealTarget::block(
                changes::ANCHOR,
                SettingsGroup::new("signin-group-changes", t("factorSettings.changes")).card(rows),
            )
            .into_any_element(),
        )
    }

    /// The answers to a change that the person still has to say something about: both, or after "Not me" only the other.
    fn answers(&self, i: usize, row: &changes::ChangeRow) -> Option<AnyElement> {
        let button = |name: &str, label: &'static str, mine: bool| {
            let selector = format!("signin-change-{i}-{name}");
            let (client, change) = (self.client.clone(), row.change);
            let button = Button::new(gpui::ElementId::Name(selector.clone().into()), t(label))
                .size(ButtonSize::SettingsRow)
                .variant(if mine {
                    ButtonVariant::Ghost
                } else {
                    ButtonVariant::Default
                })
                // Each says which change it is about.
                .a11y_name(format!("{}: {}", t(label), row.what))
                .on_click(move |_, _, cx| changes::answer(client.as_ref(), change, mine, cx));
            div()
                .debug_selector(move || selector.clone())
                .flex_none()
                .child(button)
        };
        let not_me = match row.standing {
            Standing::Settled => return None,
            Standing::New => Some(button("not-me", "factorSettings.change.notMe", false)),
            Standing::NotMine => None,
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(ANSWERS_GAP))
                .children(not_me)
                .child(button("me", changes::yes(row.own), true))
                .into_any_element(),
        )
    }

    fn modal(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let this = cx.entity().downgrade();
        match self.modal.clone() {
            Modal::None => None,
            Modal::StepUp(dialog) => Some(dialog.into_any_element()),
            Modal::Add(view) => Some(view.into_any_element()),
            Modal::Confirm(purpose) => {
                let (title, body, confirm, busy) = match &purpose {
                    Purpose::Remove {
                        kind: FactorKind::Totp,
                        ..
                    } => (
                        t("factorSettings.removeTitle.totp").to_owned(),
                        t("factorSettings.removeBody").to_owned(),
                        t("factorSettings.removeConfirm"),
                        t("factorSettings.removeBusy"),
                    ),
                    Purpose::Remove { name, .. } => (
                        tf(
                            "factorSettings.removeTitle.passkey",
                            &[("name", &changes::quoted(name))],
                        ),
                        t("factorSettings.removeBody").to_owned(),
                        t("factorSettings.removeConfirm"),
                        t("factorSettings.removeBusy"),
                    ),
                    // README §7: the title and the button are unchanged; the body counts the codes that stop working.
                    _ => (
                        t("factorSettings.codes.makeTitle").to_owned(),
                        new_codes_body(self.factors.as_ref().map_or(0, |f| f.backup_codes_left)),
                        t("factorSettings.codes.makeConfirm"),
                        t("factorSettings.codes.makeBusy"),
                    ),
                };
                let is_codes = matches!(purpose, Purpose::Codes);
                let (confirm_to, close) = (this.clone(), this);
                Some(
                    ConfirmDialog::new(
                        "signin-confirm",
                        title,
                        SharedString::from(body),
                        confirm,
                        busy,
                        t("factorSettings.cancel"),
                    )
                    // No fields: the focus starts on Cancel, never on the destructive button (README §7 rule 3).
                    .tone(confirm_tone(&purpose))
                    .busy(self.busy)
                    .error(self.error.clone().map(Into::into))
                    .on_confirm(move |window, cx| {
                        let _ = confirm_to.update(cx, |this, cx| {
                            if is_codes {
                                this.regenerate(window, cx)
                            } else {
                                this.remove(window, cx)
                            }
                        });
                    })
                    .on_close(move |window, cx| {
                        let _ = close.update(cx, |this, cx| this.end(window, cx));
                    })
                    .into_any_element(),
                )
            }
            Modal::Codes => {
                let all = copy_text(&self.codes);
                let close = this;
                Some(
                    Dialog::new(
                        "signin-codes-dialog",
                        t("factorSettings.codes.newTitle"),
                        t("dialog.close"),
                    )
                    .body(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(GAP))
                            .child(t("factorSettings.codes.newBody"))
                            .child(
                                CodeList::new(
                                    "signin-codes-list",
                                    t("factor.codes.label"),
                                    &self.codes,
                                )
                                .columns(code_list_columns(DIALOG_CONTENT))
                                .action(
                                    Button::new("signin-codes-copy", t("factor.codes.copy"))
                                        .on_click(move |_, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                all.clone(),
                                            ))
                                        }),
                                ),
                            ),
                    )
                    .on_close(move |window, cx| {
                        let _ = close.update(cx, |this, cx| this.end(window, cx));
                    })
                    .into_any_element(),
                )
            }
            Modal::Password => {
                let has = self.has_password();
                // The keyboard starts in the first field (README §7 rule 3); Enter in any field submits (`_enter`).
                let first = if has { &self.old } else { &self.new }.focus_handle(cx);
                let (save, close) = (this.clone(), this);
                let mut fields = div().flex().flex_col().gap(px(GAP));
                if has {
                    fields = fields.child(TextField::new(
                        "password-old",
                        t("settings.password.old"),
                        &self.old,
                    ));
                }
                fields = fields
                    .child(
                        TextField::new("password-new", t("settings.password.new"), &self.new)
                            .hint(t("settings.password.newHint"))
                            .hint_width(
                                DialogKind::Confirm
                                    .body_width(f32::from(window.viewport_size().width)),
                            ),
                    )
                    .child(TextField::new(
                        "password-again",
                        t("settings.password.confirm"),
                        &self.again,
                    ));
                Some(
                    ConfirmDialog::new(
                        "password-dialog",
                        t(if has {
                            "settings.password.titleChange"
                        } else {
                            "settings.password.titleSet"
                        }),
                        t(if has {
                            "settings.password.bodyChange"
                        } else {
                            "settings.password.bodySet"
                        }),
                        t(if has {
                            "settings.password.confirmChange"
                        } else {
                            "settings.password.confirmSet"
                        }),
                        t("settings.password.busy"),
                        t("settings.password.cancel"),
                    )
                    .tone(Tone::Accent)
                    .busy(self.busy)
                    .error(self.password_error.clone().map(Into::into))
                    .fields(fields, Some(&first))
                    .on_confirm(move |window, cx| {
                        let _ = save.update(cx, |this, cx| this.save_password(window, cx));
                    })
                    .on_close(move |window, cx| {
                        let _ = close.update(cx, |this, cx| this.end(window, cx));
                    })
                    .into_any_element(),
                )
            }
        }
    }
}

/// Automation: which change a step-up or a confirm is for, as a test names it.
#[cfg(feature = "automation")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    AddApp,
    AddPasskey,
    RemoveApp,
    RemovePasskey,
    NewCodes,
    Password,
}

/// Automation: what the section shows over its rows.
#[cfg(feature = "automation")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Showing {
    Nothing,
    /// "Confirm it is you", asked for this change.
    StepUp(Asked),
    /// The change's own confirm, in this tone.
    Confirm {
        asked: Asked,
        tone: Tone,
    },
    /// The add dialog (the authenticator app or a passkey).
    Add,
    /// The new backup codes.
    Codes,
    /// The password dialog.
    Password,
}

#[cfg(feature = "automation")]
impl Purpose {
    fn asked(&self) -> Asked {
        match self {
            Self::Totp => Asked::AddApp,
            Self::Passkey => Asked::AddPasskey,
            Self::Remove {
                kind: FactorKind::Totp,
                ..
            } => Asked::RemoveApp,
            Self::Remove { .. } => Asked::RemovePasskey,
            Self::Codes => Asked::NewCodes,
            Self::Password => Asked::Password,
        }
    }
}

#[cfg(feature = "automation")]
impl SignInSection {
    /// What the section shows over its rows.
    pub fn showing(&self) -> Showing {
        match &self.modal {
            Modal::None => Showing::Nothing,
            Modal::StepUp(_) => self
                .purpose
                .as_ref()
                .map_or(Showing::Nothing, |p| Showing::StepUp(p.asked())),
            Modal::Confirm(p) => Showing::Confirm {
                asked: p.asked(),
                tone: confirm_tone(p),
            },
            Modal::Add(_) => Showing::Add,
            Modal::Codes => Showing::Codes,
            Modal::Password => Showing::Password,
        }
    }

    /// The "Confirm it is you" on show.
    pub fn step_up(&self) -> Option<Entity<StepUpDialog>> {
        match &self.modal {
            Modal::StepUp(dialog) => Some(dialog.clone()),
            _ => None,
        }
    }

    /// The step-up answered with `token`, as the dialog's [`StepUpEvent::Token`] does.
    pub fn stepped_up(&mut self, token: StepUpToken, window: &mut Window, cx: &mut Context<Self>) {
        self.got_token(token, window, cx);
    }

    /// Whatever is open closes, as its Cancel does.
    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end(window, cx);
    }

    /// The password dialog's fields: the old password, the new one, the new one again.
    pub fn password_fields(&self) -> [Entity<InputState>; 3] {
        [self.old.clone(), self.new.clone(), self.again.clone()]
    }

    /// The password dialog's error.
    pub fn password_problem(&self) -> Option<&str> {
        self.password_error.as_deref()
    }

    /// What the section holds between a step-up and its change: whether a token is held, whether a change is waiting
    /// (its purpose), and how many new backup codes are kept. Never the values.
    pub fn holds(&self) -> (bool, bool, usize) {
        (
            self.token.is_some(),
            self.purpose.is_some(),
            self.codes.len(),
        )
    }
}

/// A password's refusal that has no sentence of its own.
fn password_refusal(e: &FactorError) -> String {
    dialog_refusal(e).unwrap_or_else(|| tf("settings.password.error.other", &[("code", &e.code)]))
}

/// A change's confirm tone (README §7 rule 2): `danger` for anything that removes or cannot be undone. Removing a factor
/// removes it; New codes ends the old codes (it was `accent` before the redesign).
fn confirm_tone(purpose: &Purpose) -> Tone {
    match purpose {
        Purpose::Remove { .. } | Purpose::Codes => Tone::Danger,
        // No confirm asks for these; an add or a password has its own dialog.
        Purpose::Totp | Purpose::Passkey | Purpose::Password => Tone::Accent,
    }
}

/// The New codes confirm's body: the codes that stop working, counted. With one or none left the count reads wrong
/// ("Your 1 remaining codes"), so it says the old codes stop working, as before.
fn new_codes_body(left: u32) -> String {
    if left >= 2 {
        tf(
            "settingsRedesign.signin.newCodes.body",
            &[("count", &left.to_string())],
        )
    } else {
        t("factorSettings.codes.makeBody").to_owned()
    }
}

impl Render for SignInSection {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let groups = self.groups(cx);
        let modal = self.modal(window, cx);
        let retry = cx.listener(|this, _: &ClickEvent, window, cx| this.refresh(window, cx));
        let mut section = Section::new(section_head(
            t("settingsRedesign.nav.group.account"),
            t("factorSettings.title"),
            t("settingsRedesign.signin.intro"),
        ));
        if let Some(e) = self.load_error.clone() {
            section = section.block(
                Banner::new("signin-load", BannerTone::Danger, e)
                    .action(t("factorSettings.retry"), retry),
            );
        }
        if let Some(e) = self.password_refused.clone() {
            section = section.block(Banner::new(
                "signin-password-refused",
                BannerTone::Danger,
                e,
            ));
        }
        section = section.block(groups);
        if let Some(s) = self.status.clone() {
            section = section.block(div().text_size(dilla_desktop_ui::tokens::text::SM).child(s));
        }
        div()
            .id("signin-section")
            .child(section.into_div())
            .children(modal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Task 2d: the live section and a fixture's start from the same read of the factors slice: what the client holds
    /// is drawn as it is (`None` until read, the instance's answer after), so the client path draws what it drew.
    #[test]
    fn the_section_starts_from_the_factors_slice() {
        let mut state = dilla_client::state::AppState::default();
        assert_eq!(factors_of(&state), None, "not read yet");
        state.factors.factors = Some(FactorsView {
            totp: Some(5),
            backup_codes_left: 3,
            has_password: true,
            ..FactorsView::default()
        });
        assert_eq!(factors_of(&state), state.factors.factors);
    }

    /// The section of an account with an authenticator app, and a password or none, with no client.
    fn section(
        cx: &mut gpui::TestAppContext,
        has_password: bool,
    ) -> (Entity<SignInSection>, &mut gpui::VisualTestContext) {
        cx.update(crate::install);
        let factors = FactorsView {
            totp: Some(5),
            has_password,
            ..FactorsView::default()
        };
        let server = url::Url::parse("https://chat.example.org").unwrap();
        cx.add_window_view(move |window, cx| {
            SignInSection::build(None, Some(factors), server, window, cx)
        })
    }

    /// What the section says of a password over its rows, after a draw.
    fn refused(view: &Entity<SignInSection>, vcx: &mut gpui::VisualTestContext) -> Option<String> {
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| v.password_refused.clone())
    }

    #[gpui::test]
    fn a_late_first_password_says_so(cx: &mut gpui::TestAppContext) {
        let late = || Err(FactorError::new(403, "E_FORBIDDEN"));
        let (view, vcx) = section(cx, false);
        view.update_in(vcx, |v, window, cx| {
            v.open_password(window, cx);
            v.busy = true;
            v.password_answered(false, late(), window, cx);
            assert!(matches!(v.modal, Modal::None), "the dialog closes");
            assert!(!v.busy && v.password_error.is_none());
            assert!(v.waiting, "the factors are read before anything is said");
        });
        let unsure = t("settings.password.error.unsure");
        assert_eq!(
            refused(&view, vcx).as_deref(),
            Some(unsure),
            "nobody to ask"
        );
        // The next press starts over, and takes the sentence away.
        view.update_in(vcx, |v, window, cx| v.ask_password(window, cx));
        assert_eq!(refused(&view, vcx), None);
        view.update_in(vcx, |v, window, cx| {
            v.end(window, cx);
            v.open_password(window, cx);
            v.password_answered(true, late(), window, cx);
            assert!(matches!(v.modal, Modal::Password), "the dialog stays");
            let wrong = t("settings.password.error.wrong");
            assert_eq!(v.password_error.as_deref(), Some(wrong));
        });
        assert_eq!(refused(&view, vcx), None);
    }

    /// Whether the password's button says that something is being waited for, and takes no press, after a draw.
    fn shows_waiting(vcx: &mut gpui::VisualTestContext) -> bool {
        vcx.update(|window, _| {
            window.activate_a11y_for_test();
            window.refresh();
        });
        vcx.run_until_parked();
        vcx.update(|window, _| {
            let tree = window.a11y_tree_update().expect("accessibility is on");
            let mut nodes = tree.nodes.iter();
            nodes.any(|(_, n)| {
                n.label() == Some(t("factorSettings.stepUp.working")) && n.is_disabled()
            })
        })
    }

    /// What the instance holds decides what is said of a first password it refused or did not answer.
    #[gpui::test]
    fn a_first_password_is_looked_for_before_anything_is_said(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = section(cx, false);
        let holds = |has_password| {
            Ok(Some(FactorsView {
                totp: Some(5),
                has_password,
                ..FactorsView::default()
            }))
        };
        let lost = || Err(FactorError::new(0, "E_NETWORK"));
        for (unanswered, read, says) in [
            (false, holds(false), Some("settings.password.error.stale")),
            (true, holds(false), Some("settings.password.error.noAnswer")),
            (false, lost(), Some("settings.password.error.unsure")),
            (true, lost(), Some("settings.password.error.unsure")),
            (false, holds(true), Some("settings.password.error.already")),
            (true, holds(true), None),
        ] {
            let there = matches!(&read, Ok(Some(f)) if f.has_password);
            let (answer, reply) = tokio::sync::oneshot::channel();
            view.update_in(vcx, |v, window, cx| {
                v.status = None;
                let read = async { reply.await.unwrap() };
                v.look_for_password(unanswered, read, window, cx);
            });
            assert!(shows_waiting(vcx));
            let _ = answer.send(read);
            assert_eq!(refused(&view, vcx).as_deref(), says.map(t));
            assert!(!shows_waiting(vcx));
            view.read_with(vcx, |v, _| {
                assert_eq!(v.has_password(), there);
                let added = says.is_none().then(|| t("settings.password.added"));
                assert_eq!(v.status.as_deref(), added);
            });
        }
    }

    /// Once set, the row offers a change: a second "Set password" could only be refused.
    #[gpui::test]
    fn a_set_password_is_there_to_change(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = section(cx, false);
        view.update_in(vcx, |v, window, cx| {
            v.open_password(window, cx);
            v.password_answered(false, Ok(()), window, cx);
            assert!(v.has_password() && matches!(v.modal, Modal::None));
            assert_eq!(v.status.as_deref(), Some(t("settings.password.added")));
            // A change without an answer may have been made: the dialog stays and does not claim that it was not.
            v.open_password(window, cx);
            let unknown = Err(FactorError::new(0, "E_OUTCOME_UNKNOWN"));
            v.password_answered(true, unknown, window, cx);
            let unsure = t("settings.password.error.unsure");
            assert_eq!(v.password_error.as_deref(), Some(unsure));
        });
    }

    #[gpui::test]
    fn set_password_asks_for_a_fresh_session_first(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = section(cx, false);
        let start = |vcx: &mut gpui::VisualTestContext| {
            let (answer, reply) = tokio::sync::oneshot::channel();
            view.update_in(vcx, |v, window, cx| {
                v.start_first_password(async { reply.await.unwrap() }, window, cx)
            });
            answer
        };
        let asks = |vcx: &mut gpui::VisualTestContext| {
            vcx.run_until_parked();
            view.read_with(vcx, |v, _| matches!(v.modal, Modal::StepUp(_)))
        };
        let answer = start(vcx);
        assert!(!asks(vcx), "not before the session");
        assert!(shows_waiting(vcx));
        view.update_in(vcx, |v, window, cx| v.ask_password(window, cx));
        assert!(!asks(vcx), "a second press while it waits does nothing");
        answer.send(Ok(None)).unwrap();
        assert!(asks(vcx));
        view.update_in(vcx, |v, window, cx| v.end(window, cx));
        for (error, says) in [
            (
                FactorError::new(0, "E_CORE_STATE"),
                tf("settings.password.error.other", &[("code", "E_CORE_STATE")]),
            ),
            (
                FactorError::new(0, "E_NETWORK"),
                crate::screens::messages::actions::failure_text("E_NETWORK"),
            ),
        ] {
            start(vcx).send(Err(error)).unwrap();
            assert!(!asks(vcx));
            assert_eq!(refused(&view, vcx), Some(says));
        }
    }

    /// A change needs no new session, so nothing is waited for: the factor is asked for at once. What it gave is kept
    /// for the next try when the old password is wrong, and asked for again, saying why, when it ran out.
    #[gpui::test]
    fn a_changed_password_keeps_its_proof_until_it_is_spent(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = section(cx, true);
        let token = || StepUpToken(Zeroizing::new("proof".to_owned()));
        view.update_in(vcx, |v, window, cx| {
            v.ask_password(window, cx);
            assert!(!v.waiting && matches!(v.modal, Modal::StepUp(_)));
            v.got_token(token(), window, cx);
            assert!(matches!(v.modal, Modal::Password) && v.token.is_some());
            let wrong = Err(FactorError::new(403, "E_FORBIDDEN"));
            v.password_answered(true, wrong, window, cx);
            assert!(matches!(v.modal, Modal::Password) && v.token.is_some());
            let expired = Err(FactorError::new(403, "E_STEP_UP"));
            v.password_answered(true, expired, window, cx);
            assert!(matches!(v.modal, Modal::StepUp(_)) && v.token.is_none());
            v.got_token(token(), window, cx);
            assert!(matches!(v.modal, Modal::Password));
            assert_eq!(v.password_error, None, "a new dialog");
            v.password_answered(true, Ok(()), window, cx);
            assert!(matches!(v.modal, Modal::None) && v.token.is_none());
        });
    }

    /// Codes that are shown once wait for somebody who left the page; a refusal waits as a line, not as a dialog.
    #[gpui::test]
    fn who_left_the_page_finds_the_codes_and_no_dialog(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = section(cx, true);
        view.update_in(vcx, |v, window, cx| {
            v.modal = Modal::Codes;
            v.codes = Zeroizing::new(vec!["code".into()]);
            v.left(window, cx);
            assert!(matches!(v.modal, Modal::Codes) && v.codes.len() == 1);
            v.end(window, cx);

            // The instance was asked: the answer is waited for.
            v.purpose = Some(Purpose::Codes);
            v.modal = Modal::Confirm(Purpose::Codes);
            v.busy = true;
            v.left(window, cx);
            assert!(matches!(v.modal, Modal::Confirm(_)));
            v.refused(&FactorError::new(403, "E_STEP_UP"), window, cx);
            assert!(matches!(v.modal, Modal::None) && !v.busy);
            assert!(v.status.as_ref().is_some_and(|s| s.contains("E_STEP_UP")));

            v.arrived(window, cx);
            v.purpose = Some(Purpose::Codes);
            v.refused(&FactorError::new(403, "E_STEP_UP"), window, cx);
            assert!(matches!(v.modal, Modal::StepUp(_)), "who is here is asked");
        });
    }

    /// Adding a factor was confirmed with "Confirm it is you": that lives on for nobody but the codes.
    #[gpui::test]
    fn a_dialog_that_adds_a_factor_waits_only_for_its_codes(cx: &mut gpui::TestAppContext) {
        use crate::screens::factor::setup::UnderWay;
        let (view, vcx) = section(cx, true);
        let open = |under_way, vcx: &mut gpui::VisualTestContext| {
            view.update_in(vcx, |v, window, cx| {
                v.arrived(window, cx);
                let setup = cx.new(|cx| FactorSetupView::under_way(under_way, window, cx));
                v.hold_setup(setup.clone(), window, cx);
                v.left(window, cx);
                setup
            })
        };
        let held = |vcx: &mut gpui::VisualTestContext| {
            vcx.run_until_parked();
            view.read_with(vcx, |v, _| matches!(v.modal, Modal::Add(_)))
        };
        // The setup key, the start of a passkey and the browser bring no codes.
        for nothing in [UnderWay::Nothing, UnderWay::Begin, UnderWay::Browser] {
            open(nothing, vcx);
            assert!(!held(vcx), "{nothing:?}");
        }
        for asked in [UnderWay::Confirm, UnderWay::Finish] {
            // The answer was no.
            let setup = open(asked, vcx);
            assert!(held(vcx), "{asked:?}");
            setup.update(vcx, |s, cx| s.answered(&[], cx));
            assert!(!held(vcx), "{asked:?}");
            // The answer brought codes, and they wait for the person.
            let setup = open(asked, vcx);
            setup.update(vcx, |s, cx| s.answered(&["code"], cx));
            assert!(held(vcx), "{asked:?}");
            view.update_in(vcx, |v, window, cx| v.arrived(window, cx));
            assert!(held(vcx), "{asked:?}");
            // Back before the answer: it is still waited for, and a no is said in the dialog.
            view.update_in(vcx, |v, window, cx| v.end(window, cx));
            let setup = open(asked, vcx);
            view.update_in(vcx, |v, window, cx| v.arrived(window, cx));
            setup.update(vcx, |s, cx| s.answered(&[], cx));
            assert!(held(vcx), "{asked:?}");
            view.update_in(vcx, |v, window, cx| v.end(window, cx));
        }
    }

    /// Who is known to hold no factor has nothing to confirm with; who is not yet known is asked.
    #[gpui::test]
    fn a_password_asks_for_what_the_account_has(cx: &mut gpui::TestAppContext) {
        let (view, vcx) = section(cx, true);
        view.update_in(vcx, |v, window, cx| {
            v.factors = None;
            v.ask_password(window, cx);
            assert!(matches!(v.modal, Modal::StepUp(_)));
            v.end(window, cx);
            v.factors = Some(FactorsView {
                has_password: true,
                ..FactorsView::default()
            });
            v.ask_password(window, cx);
            assert!(matches!(v.modal, Modal::Password));
        });
    }
}
