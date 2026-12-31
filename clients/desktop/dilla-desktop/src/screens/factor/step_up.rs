//! "Confirm it is you" (web `settings/StepUpDialog.tsx`): turns a second factor (a passkey in the system browser, the code
//! from the authenticator app or a backup code) into a step-up token, one use and short-lived, and hands it to the
//! caller, who spends it on exactly one change. Never the password: whoever knows only that must change nothing. The
//! typed secret goes once into `Factors::step_up` and the field is emptied the moment it is sent; the token is never
//! kept here.
//!
//! Each press is an attempt; Cancel, Escape or a newer press ends it, and a token that arrives for an ended attempt is
//! dropped, so closing the dialog grants nothing.

use dilla_client::features::browser_auth::{BrowserAuth, BrowserAuthError, Cancel, CeremonyKind};
use dilla_client::features::factors::{
    FactorError, Factors, StepUpMethod, StepUpToken, is_backup_code, is_six_digits,
    normalise_backup_code,
};
use dilla_client::state::factors::Factors as FactorsView;
use gpui::{
    AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle, Focusable as _,
    IntoElement, ParentElement, Render, Styled, Subscription, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use zeroize::Zeroizing;

use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::dialog::DialogKind;
use dilla_desktop_ui::components::text_field::TextField;

use super::frame::link;
use super::setup::dialog_refusal;
use crate::strings::{t, tf};

/// The space between the dialog's parts.
const GAP: f32 = 12.0;

/// Why the person is asked again (shown above the field until the next attempt).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    /// The last token ran out.
    Expired,
    /// An add that spent it ended without adding anything.
    Again,
}

/// What the dialog proves the person with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proof {
    /// The app's code or a backup code.
    Code,
    Passkey,
}

/// How the dialog opens for an account with these factors: on a passkey if there is one, else on a code. The other of
/// the two is a press away ([`offers_passkey`]).
pub fn opens_with(held: Option<&FactorsView>) -> Proof {
    match held {
        Some(f) if !f.passkeys.is_empty() => Proof::Passkey,
        _ => Proof::Code,
    }
}

/// Whether a passkey is offered at all: not to an account known to have none.
fn offers_passkey(held: Option<&FactorsView>) -> bool {
    held.is_none_or(|f| !f.passkeys.is_empty())
}

/// What was typed as a code: the app's six digits or a backup code. `None` for neither.
fn typed_code(typed: Zeroizing<String>) -> Option<(StepUpMethod, Zeroizing<String>)> {
    let digits: String = typed.chars().filter(|c| !c.is_whitespace()).collect();
    let digits = Zeroizing::new(digits);
    if is_six_digits(&digits) {
        Some((StepUpMethod::Totp, digits))
    } else if is_backup_code(&normalise_backup_code(&typed)) {
        Some((StepUpMethod::Backup, typed))
    } else {
        None
    }
}

/// What the dialog tells its host.
pub enum StepUpEvent {
    Token(StepUpToken),
    Close,
}

pub struct StepUpDialog {
    /// `None` only in a screen fixture (automation), which asks the instance nothing.
    factors: Option<Factors>,
    browser: BrowserAuth,
    server: url::Url,
    proof: Proof,
    passkey: bool,
    notice: Option<Notice>,
    field: Entity<InputState>,
    /// "Use passkey".
    button: FocusHandle,
    busy: bool,
    error: Option<String>,
    attempt: u64,
    /// The passkey ceremony waiting on the system browser: Cancel, Escape and the dialog going away end it.
    ceremony: Option<Cancel>,
    _subscription: Subscription,
}

impl EventEmitter<StepUpEvent> for StepUpDialog {}

/// StepUpDialog `say`: a refused step-up by status and code only.
fn say(e: &FactorError, proof: Proof) -> String {
    if e.is_step_up() {
        return t(match proof {
            Proof::Code => "factorSettings.stepUp.codeFailed",
            Proof::Passkey => "factorSettings.stepUp.passkeyFailed",
        })
        .to_owned();
    }
    dialog_refusal(e).unwrap_or_else(|| tf("factorSettings.error.other", &[("code", &e.code)]))
}

impl StepUpDialog {
    pub fn new(
        factors: Option<Factors>,
        server: url::Url,
        held: Option<&FactorsView>,
        notice: Option<Notice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        let subscription =
            cx.subscribe_in(&field, window, |this, _, e: &InputEvent, window, cx| {
                if matches!(e, InputEvent::PressEnter { .. }) {
                    this.submit(window, cx);
                }
            });
        let proof = opens_with(held);
        Self {
            factors,
            browser: BrowserAuth::default(),
            server,
            proof,
            passkey: offers_passkey(held),
            notice,
            field,
            button: cx.focus_handle().tab_stop(true),
            busy: false,
            error: None,
            attempt: 0,
            ceremony: None,
            _subscription: subscription,
        }
    }

    /// The system browser the passkey proof opens (tests give their own).
    pub fn with_browser(mut self, browser: BrowserAuth) -> Self {
        self.browser = browser;
        self
    }

    fn refused(&mut self, message: String, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = false;
        self.error = Some(message);
        // Not masked, so a password typed there by habit must not stay to be read.
        self.field.update(cx, |s, cx| s.set_value("", window, cx));
        self.keyboard(cx).focus(window, cx);
        cx.notify();
    }

    /// Where the person goes on: in the code's field, or on "Use passkey".
    fn keyboard(&self, cx: &gpui::App) -> FocusHandle {
        match self.proof {
            Proof::Code => self.field.focus_handle(cx),
            Proof::Passkey => self.button.clone(),
        }
    }

    /// The other way to prove it. A passkey asked for in the browser is let go; a code on its way is waited for.
    fn switch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.proof {
            Proof::Code if self.busy || !self.passkey => return,
            Proof::Code => self.proof = Proof::Passkey,
            Proof::Passkey => {
                self.let_go();
                self.proof = Proof::Code;
            }
        }
        self.error = None;
        self.field.update(cx, |s, cx| s.set_value("", window, cx));
        self.keyboard(cx).focus(window, cx);
        cx.notify();
    }

    /// Ends the attempt under way: its answer is dropped and its ceremony ends.
    fn let_go(&mut self) {
        self.attempt += 1;
        if let Some(c) = self.ceremony.take() {
            c.cancel();
        }
        self.busy = false;
    }

    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let factors = self.factors.clone();
        if self.proof == Proof::Passkey {
            if let Some(factors) = factors {
                self.passkey(factors, window, cx);
            }
            return;
        }
        let typed = Zeroizing::new(self.field.read(cx).value().to_string());
        if typed.is_empty() {
            return self.refused(t("factor.error.required").to_owned(), window, cx);
        }
        let Some((method, code)) = typed_code(typed) else {
            return self.refused(t("factorSettings.stepUp.codeFailed").to_owned(), window, cx);
        };
        let Some(factors) = factors else {
            return;
        };
        let reply = dilla_client::waited(|| factors.step_up(method, code));
        self.field.update(cx, |s, cx| s.set_value("", window, cx));
        self.notice = None;
        self.busy = true;
        self.error = None;
        self.attempt += 1;
        let attempt = self.attempt;
        cx.spawn_in(window, async move |this, cx| {
            let answer = reply.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let answer = answer.map_err(|e| say(&e, Proof::Code));
                this.ended(attempt, answer, window, cx);
            });
        })
        .detach();
    }

    /// `attempt` was answered. One that the person ended meanwhile grants nothing and says nothing.
    fn ended(
        &mut self,
        attempt: u64,
        answer: Result<StepUpToken, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.attempt != attempt {
            return;
        }
        match answer {
            Ok(token) => {
                self.busy = false;
                cx.emit(StepUpEvent::Token(token));
            }
            Err(message) => self.refused(message, window, cx),
        }
    }

    fn passkey(&mut self, factors: Factors, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        self.error = None;
        self.notice = None;
        self.attempt += 1;
        let attempt = self.attempt;
        let (browser, server) = (self.browser.clone(), self.server.clone());
        let cancel = Cancel::new();
        if let Some(old) = self.ceremony.replace(cancel.clone()) {
            old.cancel();
        }
        cx.spawn_in(window, async move |this, cx| {
            enum Ended {
                Instance(FactorError),
                Browser(BrowserAuthError),
            }
            let run = async {
                let finish_guard = cancel.clone();
                let ceremony = factors
                    .step_up_passkey_begin()
                    .await
                    .map_err(Ended::Instance)?;
                let (tx, rx) = tokio::sync::oneshot::channel();
                let options = ceremony.options.clone();
                std::thread::spawn(move || {
                    let result = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| BrowserAuthError::Network(e.to_string()))
                        .and_then(|rt| {
                            rt.block_on(browser.run_cancellable(
                                &server,
                                CeremonyKind::Get,
                                &options,
                                &cancel,
                            ))
                        });
                    let _ = tx.send(result);
                });
                let result = rx
                    .await
                    .unwrap_or(Err(BrowserAuthError::Unavailable))
                    .map_err(Ended::Browser)?;
                let response = result
                    .response
                    .ok_or(Ended::Browser(BrowserAuthError::Invalid(
                        "browser completion",
                    )))?;
                // A reply that landed just before a cancel is not applied.
                if finish_guard.is_cancelled() {
                    return Err(Ended::Browser(BrowserAuthError::Cancelled));
                }
                factors
                    .step_up_passkey_finish(ceremony.id, response)
                    .await
                    .map_err(Ended::Instance)
            };
            let answer = run.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let answer = answer.map_err(|e| match e {
                    Ended::Instance(e) => say(&e, Proof::Passkey),
                    Ended::Browser(e) => t(match e {
                        BrowserAuthError::Unsupported => "factorSettings.stepUp.passkeyUnsupported",
                        BrowserAuthError::RateLimited => "factor.error.rateLimited",
                        _ => "factorSettings.stepUp.passkeyFailed",
                    })
                    .to_owned(),
                });
                this.ended(attempt, answer, window, cx);
            });
        })
        .detach();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.let_go();
        cx.emit(StepUpEvent::Close);
    }
}

#[cfg(feature = "automation")]
impl StepUpDialog {
    /// What the dialog asks for now.
    pub fn proof(&self) -> Proof {
        self.proof
    }

    /// The code's field.
    pub fn field(&self) -> Entity<InputState> {
        self.field.clone()
    }

    /// The passkey asked for in the browser, as after a press on its button (a test has no browser).
    pub fn waits_for_the_browser(&mut self, cx: &mut Context<Self>) -> Cancel {
        let cancel = Cancel::new();
        self.ceremony = Some(cancel.clone());
        self.busy = true;
        cx.notify();
        cancel
    }

    /// The attempt under way is refused with `message`.
    pub fn is_refused(&mut self, message: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.refused(message.to_owned(), window, cx);
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }
}

impl Render for StepUpDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let (body, confirm) = match self.proof {
            Proof::Code => (
                "factorSettings.stepUp.codeBody",
                "factorSettings.stepUp.confirm",
            ),
            Proof::Passkey => (
                "factorSettings.stepUp.passkeyBody",
                "factorSettings.stepUp.usePasskey",
            ),
        };
        let mut fields = div().flex().flex_col().gap(px(GAP));
        if let Some(notice) = self.notice {
            fields = fields.child(Banner::new(
                "stepup-notice",
                BannerTone::Warn,
                t(match notice {
                    Notice::Again => "factorSettings.stepUp.again",
                    Notice::Expired => "factorSettings.stepUp.expired",
                }),
            ));
        }
        match self.proof {
            Proof::Code => {
                let whom = self.server.host_str().unwrap_or_default();
                fields = fields.child(crate::tracked_box(
                    "stepup-code",
                    TextField::new("stepup-code", t("factorSettings.stepUp.code"), &self.field)
                        .hint(tf("factorSettings.stepUp.neither", &[("instance", whom)]))
                        .hint_width(
                            DialogKind::Confirm.body_width(f32::from(window.viewport_size().width)),
                        ),
                ));
            }
            Proof::Passkey => {}
        }
        let keyboard = self.keyboard(cx);
        let other = match self.proof {
            Proof::Passkey => Some("factorSettings.stepUp.useCode"),
            Proof::Code if self.passkey => Some("factorSettings.stepUp.usePasskeyInstead"),
            Proof::Code => None,
        };
        // One control for both ways: it keeps the keyboard when what it offers changes.
        if let Some(label) = other {
            fields = fields.child(link(
                "stepup-other-way",
                t(label),
                false,
                cx.listener(|this, _: &ClickEvent, window, cx| this.switch(window, cx)),
            ));
        }
        let this = cx.entity().downgrade();
        let close = this.clone();
        ConfirmDialog::new(
            "stepup",
            t("factorSettings.stepUp.title"),
            t(body),
            t(confirm),
            t("factorSettings.stepUp.working"),
            t("factorSettings.cancel"),
        )
        .tone(Tone::Accent)
        .busy(self.busy)
        .error(self.error.clone().map(Into::into))
        .fields(fields, None)
        .confirm_focus(&self.button)
        .keyboard(&keyboard)
        .on_confirm(move |window, cx| {
            let _ = this.update(cx, |this, cx| this.submit(window, cx));
        })
        .on_close(move |_, cx| {
            let _ = close.update(cx, |this, cx| this.close(cx));
        })
    }
}

impl Drop for StepUpDialog {
    fn drop(&mut self) {
        if let Some(c) = self.ceremony.take() {
            c.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_the_apps_or_a_backup_code_as_a_person_types_it() {
        let backup = "ABCDEFGHIJKLM-nopqrstuvwxyz";
        for (typed, method) in [
            ("123456", Some(StepUpMethod::Totp)),
            (" 123 456 ", Some(StepUpMethod::Totp)),
            (backup, Some(StepUpMethod::Backup)),
            ("12345", None),
            ("my password 1", None),
            ("correct horse battery staple", None),
        ] {
            let read = typed_code(Zeroizing::new(typed.to_owned()));
            assert_eq!(read.map(|(method, _)| method), method, "{typed}");
        }
    }

    /// The dialog for an account with a passkey, and how many tokens it handed over.
    fn dialog(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<StepUpDialog>,
        std::rc::Rc<std::cell::Cell<u32>>,
        &mut gpui::VisualTestContext,
    ) {
        cx.update(crate::install);
        let (dialog, vcx) = cx.add_window_view(|window, cx| {
            let held = FactorsView {
                passkeys: vec![dilla_client::state::factors::PasskeyRow {
                    id: "a1".into(),
                    name: "Work laptop".into(),
                    created: 1,
                    last_used: None,
                }],
                ..FactorsView::default()
            };
            let server = url::Url::parse("https://dilla.test").unwrap();
            StepUpDialog::new(None, server, Some(&held), None, window, cx)
        });
        let tokens = std::rc::Rc::new(std::cell::Cell::new(0));
        let count = tokens.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&dialog, move |_, e: &StepUpEvent, _| {
                if matches!(e, StepUpEvent::Token(_)) {
                    count.set(count.get() + 1);
                }
            })
            .detach()
        });
        (dialog, tokens, vcx)
    }

    /// An attempt as [`StepUpDialog::submit`] starts one: its number, and its ceremony for a passkey.
    fn begins(d: &mut StepUpDialog) -> (u64, Cancel) {
        d.attempt += 1;
        d.busy = true;
        let cancel = Cancel::new();
        d.ceremony = (d.proof == Proof::Passkey).then(|| cancel.clone());
        (d.attempt, cancel)
    }

    fn token() -> Result<StepUpToken, String> {
        Ok(StepUpToken(Zeroizing::new("token".to_owned())))
    }

    /// A passkey confirmed in the browser, or a code answered, after the person went the other way or cancelled.
    #[gpui::test]
    fn a_confirmation_that_comes_late_grants_nothing(cx: &mut gpui::TestAppContext) {
        let (dialog, tokens, vcx) = dialog(cx);
        dialog.update_in(vcx, |d, window, cx| {
            let (late, _) = begins(d);
            d.switch(window, cx);
            d.ended(late, token(), window, cx);
            d.ended(late, Err("late".into()), window, cx);
            assert!(d.error.is_none(), "nor says anything");
            let (late, _) = begins(d);
            d.close(cx);
            d.ended(late, token(), window, cx);
        });
        vcx.run_until_parked();
        assert_eq!(tokens.get(), 0);
        dialog.update_in(vcx, |d, window, cx| {
            let (now, _) = begins(d);
            d.ended(now, token(), window, cx);
        });
        vcx.run_until_parked();
        assert_eq!(tokens.get(), 1, "the one under way does");
    }

    #[gpui::test]
    fn cancel_lets_go_of_the_passkey_in_the_browser(cx: &mut gpui::TestAppContext) {
        let (dialog, _, vcx) = dialog(cx);
        let (_, ceremony) = dialog.update(vcx, |d, _| begins(d));
        assert!(!ceremony.is_cancelled());
        dialog.update(vcx, |d, cx| d.close(cx));
        assert!(ceremony.is_cancelled());
    }
}
