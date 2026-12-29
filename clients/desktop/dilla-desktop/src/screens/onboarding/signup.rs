//! The sign-up ceremony (web `screens/Onboarding.tsx`, the prototype's six steps): 1 the invite, 2 the account (Create
//! account makes the keys), 3 the recovery key (I saved it, once ticked, creates the account on the instance), then the
//! second factor's choice and code (Task 26's factor views, on the running client) and 6 done ([`super::done`]). The
//! account is created only after the key is confirmed, so leaving at any step before that leaves no account; a shown key
//! is never offered again (Back from the key step discards it, and the next Create account makes a new one). Once the
//! request was sent, the saved key stays the right one: after a refusal Create account sends the kept keys again, and
//! only "Start over" makes new ones, after a question when an account may have the old ones.
//!
//! The protocol is `dilla_client::features::signup`; each step runs on a thread of its own with a small runtime, so the
//! window never waits on the network.
//!
//! Against the web screen: a browser is already on its instance, the desktop is not, so step 1's invite link also names
//! the instance (its origin). A bare code needs the link; an open instance's sign-up without an invite is reached by the
//! instance manager (Task 27), which hands its address in as `server`.
//!
//! **Secrets.** The recovery key lives in a zeroizing buffer while step 3 shows; its text is drawn and never written
//! anywhere by the app ("Save as file" writes it only to the file the person picks, Print hands it to the system's print
//! dialog without touching the disk, `crate::print`). The password is read from its field
//! into a zeroizing buffer for the one submit, and the field is cleared on Back, on sign-in and after the account is
//! made. Drawing the key makes copies the app cannot zeroize: each frame builds a `SharedString` per group of four, and
//! GPUI's text system shapes (and may cache) those lines. They live only while step 3 is drawn; nothing else holds them.
//!
//! **The instance.** Step 1 checks the link (`parse_invite_link`, the desktop's `canonicalInstance`) and shows an
//! instance this device does not know yet for confirmation ("Connect to <host>?", main.ts `confirmInstance`) before it
//! is added to the device or asked anything.

use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;

use dilla_client::features::signup::{
    self as su, Held, InstanceInfo, RecoveryKey, RegistrationMode, Resumed, Signup, SignupError,
    Submitted,
};
use dilla_client::instances::Instances;
use dilla_client::seams::{InstanceConfig, InstanceId, Keychain};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement, IntoElement, ParentElement, Render, SharedString, Styled, Subscription,
    Window, div,
};
use gpui_component::input::{InputEvent, InputState};
use zeroize::Zeroizing;

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::banner::{Banner, BannerTone};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone, notice};
use dilla_desktop_ui::components::onboarding::recovery_key::COLUMNS;
use dilla_desktop_ui::components::onboarding::{
    KeyAck, KeyAction, KeyGroups, NavLink, OnboardingField, OnboardingFrame, PrimaryAction,
    RecoveryKeyLayout, frame,
};
use dilla_desktop_ui::tokens::color;

use super::keys::{Back, Submit};
use crate::screens::{FocusNext, FocusPrevious};
use crate::strings::{t, tf};
use crate::{tracked, tracked_box, tracked_focus};

/// A new account has six steps (Onboarding.tsx `TOTAL`).
pub const TOTAL: u8 = 6;

/// The account exists on the instance and its device list is published: the client can start (it owes its second
/// factor, so it starts in `FactorSetup`).
pub struct SignedUp {
    pub cfg: InstanceConfig,
    pub submitted: Submitted,
}

/// "Already have an account? Sign in".
pub struct WantsSignIn;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Connect,
    Identity,
    Keys,
    /// The instance takes no new accounts.
    Closed,
    /// "Connect to <host>?": an instance this device does not know yet, shown before anything is stored or sent.
    Confirm,
}

// main.ts `confirmInstance`'s copy: the desktop's own (not in the web strings `strings.rs` is generated from), kept with
// the instance manager's in one module (Task 27's `instances::copy`).
use crate::screens::instances::copy::{
    CANCEL as CONFIRM_CANCEL, CONFIRM_CONNECT, CONFIRM_DETAIL, CONFIRM_INSTANCE, CONFIRM_TITLE,
};

#[derive(Clone)]
struct BannerState {
    tone: BannerTone,
    text: SharedString,
    /// "Try again" in the banner: the only way on while the account may exist (`stalled`).
    reload: bool,
}

/// What the person pressed that forgets the keys: it goes on once they said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaving {
    StartOver,
    SignIn,
}

#[derive(Default)]
struct FieldErrors {
    invite: Option<SharedString>,
    username: Option<SharedString>,
    password: Option<SharedString>,
}

/// The focus handles of the step's pressable parts, for the automation build's `focused` and for focus moves.
struct Handles {
    next: FocusHandle,
    back: FocusHandle,
    sign_in: FocusHandle,
    print: FocusHandle,
    save: FocusHandle,
    ack: FocusHandle,
}

/// [`crate::print::system`], or what stands in for it in a test.
type Printer = Arc<dyn Fn(String, Zeroizing<Vec<u8>>) -> Printing + Send + Sync>;
type Printing =
    Pin<Box<dyn Future<Output = Result<crate::print::Printed, crate::print::PrintError>> + Send>>;

pub struct SignupView {
    root: Option<PathBuf>,
    /// The instance that this window holds.
    own: Option<InstanceId>,
    keychain: Arc<dyn Keychain>,
    step: Step,
    busy: bool,
    stalled: bool,
    /// The keys on this device, as the last step left them.
    held: Held,
    /// The instance said that it does not know the kept keys.
    not_known: bool,
    /// "Start over?" is asked before this goes on.
    leaving: Option<Leaving>,
    /// The account is there under a name that the person may not expect: said before the client starts.
    made: Option<SignedUp>,
    banner: Option<BannerState>,
    errors: FieldErrors,
    invite: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    flow: Option<Signup>,
    instance: Option<InstanceInfo>,
    key: Option<RecoveryKey>,
    acknowledged: bool,
    /// Where Print hands its document: the system's print dialog, or a test's stand-in.
    printer: Printer,
    /// The invite link step 1 checked, waiting for "Connect" (nothing stored or sent yet).
    confirming: Option<su::InviteLink>,
    handles: Handles,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<SignedUp> for SignupView {}
impl EventEmitter<WantsSignIn> for SignupView {}

/// The server an invite link names: its origin. `None` for a bare code.
pub fn server_of(invite: &str) -> Option<url::Url> {
    let url = url::Url::parse(invite.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    url::Url::parse(&url.origin().ascii_serialization()).ok()
}

/// `server`'s host as the person knows it, with its port when it has one of its own.
fn host_of(server: &url::Url) -> String {
    let host = server.host_str().unwrap_or_default();
    match server.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

/// refusalView's row for `e`: the step to show, the field error, the banner.
fn refusal_view(
    e: &SignupError,
    instance: &str,
) -> (Option<Step>, FieldErrors, Option<BannerState>) {
    let banner = |tone, text: String, reload| {
        Some(BannerState {
            tone,
            text: text.into(),
            reload,
        })
    };
    match e {
        SignupError::InviteInvalid => (
            Some(Step::Connect),
            FieldErrors {
                invite: Some(t("onboarding.error.inviteInvalid").into()),
                ..FieldErrors::default()
            },
            None,
        ),
        SignupError::UsernameTaken => (
            Some(Step::Identity),
            FieldErrors {
                username: Some(t("onboarding.error.usernameTaken").into()),
                ..FieldErrors::default()
            },
            None,
        ),
        SignupError::DetailsRefused => (
            Some(Step::Identity),
            FieldErrors::default(),
            banner(
                BannerTone::Danger,
                tf("onboarding.error.detailsRefused", &[("instance", instance)]),
                false,
            ),
        ),
        SignupError::Closed => (Some(Step::Closed), FieldErrors::default(), None),
        SignupError::RateLimited { retry_after_ms } => (
            None,
            FieldErrors::default(),
            banner(
                BannerTone::Warn,
                match retry_after_ms {
                    Some(ms) => tf(
                        "onboarding.error.rateLimited",
                        &[("seconds", &ms.div_ceil(1000).to_string())],
                    ),
                    None => t("onboarding.error.rateLimitedNoWait").to_owned(),
                },
                false,
            ),
        ),
        SignupError::Stalled | SignupError::OtherInstance | SignupError::Network => {
            let text = match e {
                SignupError::Stalled => t("onboarding.error.unsure").to_owned(),
                SignupError::OtherInstance => t("onboarding.error.otherInstance").to_owned(),
                _ => tf("onboarding.error.network", &[("instance", instance)]),
            };
            let banner = banner(BannerTone::Danger, text, true);
            (None, FieldErrors::default(), banner)
        }
        SignupError::InUse | SignupError::Keychain => {
            let text = match e {
                SignupError::InUse => "onboarding.error.inUse",
                _ => "onboarding.error.keychain",
            };
            let banner = banner(BannerTone::Danger, t(text).to_owned(), true);
            (None, FieldErrors::default(), banner)
        }
        other => (
            None,
            FieldErrors::default(),
            banner(
                BannerTone::Danger,
                tf("onboarding.error.other", &[("code", other.code())]),
                false,
            ),
        ),
    }
}

impl SignupView {
    /// `own`: the instance that the window holds. `invite`: an invite handed in (Task 27's `Launch.invite`, the GPUI form
    /// of `/welcome?invite=`), shown in step 1.
    pub fn new(
        root: Option<PathBuf>,
        own: Option<InstanceId>,
        keychain: Arc<dyn Keychain>,
        invite: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let field =
            |placeholder: &str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
                let placeholder = placeholder.to_owned();
                cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(placeholder)
                        .masked(masked)
                })
            };
        let invite_field = field(t("onboarding.connect.invitePlaceholder"), false, window, cx);
        let username = field("", false, window, cx);
        let password = field(
            t("onboarding.identity.passwordPlaceholder"),
            true,
            window,
            cx,
        );
        if let Some(code) = invite.filter(|i| !i.trim().is_empty()) {
            invite_field.update(cx, |s, cx| s.set_value(code, window, cx));
        }
        let mut subscriptions = Vec::new();
        for (input, which) in [(&invite_field, 0u8), (&username, 1), (&password, 2)] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                move |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.submit(window, cx),
                    InputEvent::Change => {
                        // Typing clears that field's refusal.
                        let slot = match which {
                            0 => &mut this.errors.invite,
                            1 => &mut this.errors.username,
                            _ => &mut this.errors.password,
                        };
                        if slot.take().is_some() {
                            cx.notify();
                        }
                    }
                    _ => {}
                },
            ));
        }
        invite_field.update(cx, |s, cx| s.focus(window, cx));
        Self {
            root,
            own,
            keychain,
            step: Step::Connect,
            busy: false,
            stalled: false,
            held: Held::Nothing,
            not_known: false,
            leaving: None,
            made: None,
            banner: None,
            errors: FieldErrors::default(),
            invite: invite_field,
            username,
            password,
            flow: None,
            instance: None,
            key: None,
            acknowledged: false,
            printer: Arc::new(|title, document| Box::pin(crate::print::system(title, document))),
            confirming: None,
            handles: Handles {
                next: cx.focus_handle().tab_stop(true),
                back: cx.focus_handle().tab_stop(true),
                sign_in: cx.focus_handle().tab_stop(true),
                print: cx.focus_handle().tab_stop(true),
                save: cx.focus_handle().tab_stop(true),
                ack: cx.focus_handle().tab_stop(true),
            },
            _subscriptions: subscriptions,
        }
    }

    pub fn step(&self) -> Step {
        self.step
    }

    /// `/welcome?signin=race|evicted` (Onboarding.tsx `RACE_BANNER`, `EVICTED_BANNER`): the welcome shown again after a
    /// sign-in's list race or eviction says why. No shipping path opens `/welcome?signin=` yet, so only the automation
    /// build's pre-account fixtures set it (wave 2 review, lane F minor).
    #[cfg(feature = "automation")]
    pub fn set_notice(
        &mut self,
        notice: Option<crate::router::SignInNotice>,
        cx: &mut Context<Self>,
    ) {
        use crate::router::SignInNotice;
        self.banner = notice.map(|n| match n {
            SignInNotice::Race => BannerState {
                tone: BannerTone::Warn,
                text: t("signin.error.listRace").into(),
                reload: false,
            },
            SignInNotice::Evicted => BannerState {
                tone: BannerTone::Danger,
                text: t("signin.error.evicted").into(),
                reload: false,
            },
        });
        cx.notify();
    }

    /// Automation (parity fixtures, `fixture::pre_account`): the step the instance's answers left the web on, drawn
    /// offline: `instance` is what step 1's instance read returned, `key` the keys Create account made.
    #[cfg(feature = "automation")]
    pub fn fixture_at(
        &mut self,
        step: Step,
        instance: InstanceInfo,
        key: Option<RecoveryKey>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.instance = Some(instance);
        self.key = key;
        self.go(step, window, cx);
    }

    /// The instance's own name, or its host before it has answered.
    fn instance_name(&self) -> String {
        match (&self.instance, &self.confirming) {
            (Some(instance), _) => instance.name.clone(),
            (None, Some(link)) => host_of(&link.instance),
            (None, None) => String::new(),
        }
    }

    fn blocked(&self) -> bool {
        self.busy || self.stalled
    }

    /// Runs one step of the flow off the UI thread and hands the flow back with its result.
    fn run<T: Send + 'static>(
        &mut self,
        flow: Signup,
        step: impl FnOnce(&mut Signup, &tokio::runtime::Runtime) -> Result<T, SignupError>
        + Send
        + 'static,
        then: impl FnOnce(&mut Self, Result<T, SignupError>, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = true;
        cx.notify();
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("dilla-sign-up".into())
            .spawn(move || {
                let mut flow = flow;
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| SignupError::Other("E_RUNTIME".into()))
                    .and_then(|rt| step(&mut flow, &rt));
                let held = flow.held().ok();
                let _ = tx.send((flow, held, result));
            })
            .expect("a thread starts");
        cx.spawn_in(window, async move |this, cx| {
            if let Ok((flow, held, result)) = rx.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.busy = false;
                    this.flow = Some(flow);
                    this.held = held.unwrap_or(this.held);
                    then(this, result, window, cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn apply_refusal(&mut self, e: &SignupError, window: &mut Window, cx: &mut Context<Self>) {
        let (mut step, errors, mut banner) = refusal_view(e, &self.instance_name());
        let unfinished = self.held == Held::Unfinished;
        let named = matches!(
            e,
            SignupError::OtherInstance
                | SignupError::RateLimited { .. }
                | SignupError::InUse
                | SignupError::Keychain
        );
        if unfinished && !named {
            // The account is there, whatever went wrong now.
            step = None;
            banner = Some(BannerState {
                tone: BannerTone::Danger,
                text: t("onboarding.error.unfinished").into(),
                reload: true,
            });
        }
        // Not at the invite: there the person can still go to another instance.
        if (unfinished || matches!(e, SignupError::Stalled | SignupError::OtherInstance))
            && matches!(self.step, Step::Identity | Step::Keys)
        {
            self.stalled = true;
        }
        if let Some(banner) = banner.as_mut().filter(|_| self.stalled) {
            banner.reload = true;
        }
        self.banner = banner;
        self.errors = errors;
        if let Some(step) = step.filter(|_| !self.stalled) {
            self.go(step, window, cx);
        }
        self.focus_first_error(window, cx);
        cx.notify();
    }

    fn focus_first_error(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.errors.invite.is_some() {
            self.invite.update(cx, |s, cx| s.focus(window, cx));
        } else if self.errors.username.is_some() {
            self.username.update(cx, |s, cx| s.focus(window, cx));
        } else if self.errors.password.is_some() {
            self.password.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn go(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        if self.step == Step::Keys && step != Step::Keys {
            // The shown key goes with the step.
            self.key = None;
            self.acknowledged = false;
        }
        self.step = step;
        match step {
            Step::Connect => self.invite.update(cx, |s, cx| s.focus(window, cx)),
            Step::Identity => self.username.update(cx, |s, cx| s.focus(window, cx)),
            Step::Keys => window.focus(&self.handles.ack, cx),
            Step::Closed => window.focus(&self.handles.sign_in, cx),
            Step::Confirm => window.focus(&self.handles.next, cx),
        }
        cx.notify();
    }

    /// Enter outside a field. In a field the field's own Enter (`PressEnter`) submits, and the frame's binding sees the
    /// same keystroke: it is ignored there, so one Enter never takes two steps (step 1 then straight past "Connect").
    fn submit_from_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.leaving.is_some() || self.made.is_some() {
            // The key is for the dialog's button.
            return cx.propagate();
        }
        let in_field = [&self.invite, &self.username, &self.password]
            .iter()
            .any(|f| f.focus_handle(cx).contains_focused(window, cx));
        if !in_field {
            self.submit(window, cx);
        }
    }

    /// Enter in a field, the step's action, or Enter anywhere in the frame.
    pub fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        match self.step {
            Step::Connect => self.connect_next(window, cx),
            Step::Identity => self.identity_next(window, cx),
            Step::Keys => self.keys_next(window, cx),
            Step::Confirm => self.connect_confirmed(window, cx),
            Step::Closed => {}
        }
    }

    fn flow_for(&mut self, server: url::Url) -> Result<Signup, SignupError> {
        if let Some(flow) = self.flow.take() {
            if flow.config().server == server {
                return Ok(flow);
            }
            // Another instance: keys left pending there wait for their own next sign-up.
            self.instance = None;
        }
        let root = self
            .root
            .as_deref()
            .ok_or_else(|| SignupError::Store("this system has no data directory".into()))?;
        let mut instances = Instances::load(root)?;
        let cfg = match instances.list().iter().find(|c| c.server == server) {
            Some(cfg) => cfg.clone(),
            None => instances.add(server)?,
        };
        let own = self.own == Some(cfg.id);
        let mut flow = Signup::new(cfg, self.keychain.clone())?;
        flow.window_holds_it(own);
        Ok(flow)
    }

    /// Step 1's Continue: the link is checked (`parse_invite_link`, policy.ts `canonicalInstance`) and nothing is stored
    /// or sent yet. An instance already on this device goes on at once; any other is shown for confirmation first
    /// (main.ts `confirmInstance`).
    fn connect_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.banner = None;
        let typed = self.invite.read(cx).value().to_string();
        let link = match su::parse_invite_link(&typed, cfg!(debug_assertions)) {
            Ok(link) => link,
            Err(e) => {
                let key = if typed.trim().is_empty()
                    || e == su::InviteLinkError::Invalid && server_of(&typed).is_none()
                {
                    "onboarding.error.inviteRequired"
                } else {
                    "onboarding.error.inviteInvalid"
                };
                self.errors.invite = Some(t(key).into());
                self.focus_first_error(window, cx);
                cx.notify();
                return;
            }
        };
        let known = self
            .root
            .as_deref()
            .and_then(|root| Instances::load(root).ok())
            .is_some_and(|list| list.list().iter().any(|c| c.server == link.instance));
        self.confirming = Some(link);
        if known {
            self.connect_confirmed(window, cx);
        } else {
            self.go(Step::Confirm, window, cx);
        }
    }

    /// "Connect": only now is the instance added to this device and asked anything.
    fn connect_confirmed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.confirming.clone() else {
            return self.go(Step::Connect, window, cx);
        };
        let (server, code) = (link.instance, link.code);
        // Keys that a refused sign-up here left are kept for the next try (another invite), not taken for forgotten ones.
        let kept = self.held == Held::Keys
            && (self.flow.as_ref()).is_some_and(|f| f.config().server == server);
        let flow = match self.flow_for(server) {
            Ok(flow) => flow,
            Err(e) => return self.apply_refusal(&e, window, cx),
        };
        self.run(
            flow,
            move |f, rt| {
                rt.block_on(async {
                    if kept {
                        return Ok((None, f.instance().await?));
                    }
                    let resumed = f.resume().await?;
                    Ok((Some(resumed), f.instance().await?))
                })
            },
            move |this, result, window, cx| match result {
                Ok((Some(Resumed::Done(submitted)), info)) => {
                    // A sign-up finished earlier on this device (its answer lost, the app closed): go on to the client.
                    this.instance = Some(info);
                    this.finish(submitted, cx);
                }
                Ok((Some(Resumed::NotKnown), info)) => {
                    this.instance = Some(info);
                    this.keys_kept(true, window, cx);
                }
                Ok((None, info)) => {
                    this.instance = Some(info);
                    this.keys_kept(false, window, cx);
                }
                Ok((Some(Resumed::Fresh), info)) => {
                    let closed = info.registration_mode == RegistrationMode::Closed;
                    let required = info.registration_mode == RegistrationMode::InviteOnly;
                    this.instance = Some(info);
                    if closed {
                        this.go(Step::Closed, window, cx);
                    } else if required && code.is_empty() {
                        this.errors.invite = Some(t("onboarding.error.inviteRequired").into());
                        this.focus_first_error(window, cx);
                    } else {
                        this.go(Step::Identity, window, cx);
                    }
                }
                Err(e) => this.apply_refusal(&e, window, cx),
            },
            window,
            cx,
        );
    }

    fn identity_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.banner = None;
        let username = self.username.read(cx).value().to_string();
        let password = Zeroizing::new(self.password.read(cx).value().to_string());
        let password_signup = self.instance.as_ref().is_some_and(|i| i.password_signup);
        self.errors = FieldErrors::default();
        if !su::username_ok(&username) {
            self.errors.username = Some(t("onboarding.error.usernameRule").into());
        }
        if password_signup && !su::password_ok(&password) {
            self.errors.password = Some(t("onboarding.error.passwordShort").into());
        }
        if self.errors.username.is_some() || self.errors.password.is_some() {
            self.focus_first_error(window, cx);
            cx.notify();
            return;
        }
        if self.held != Held::Nothing {
            // The key was shown and saved: it goes on with that one.
            return self.create(window, cx);
        }
        let Some(flow) = self.flow.take() else {
            return self.go(Step::Connect, window, cx);
        };
        self.run(
            flow,
            |f, rt| rt.block_on(f.begin()),
            |this, result, window, cx| match result {
                Ok(key) => {
                    this.key = Some(key);
                    this.acknowledged = false;
                    this.go(Step::Keys, window, cx);
                }
                Err(e) => this.apply_refusal(&e, window, cx),
            },
            window,
            cx,
        );
    }

    fn keys_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.acknowledged && self.key.is_some() {
            self.create(window, cx);
        }
    }

    /// Creates the account with the keys that this device holds. They stay after a refusal.
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.banner = None;
        let code = su::extract_invite_code(&self.invite.read(cx).value());
        let username = self.username.read(cx).value().to_string();
        let password_signup = self.instance.as_ref().is_some_and(|i| i.password_signup);
        let password = Zeroizing::new(self.password.read(cx).value().to_string());
        let Some(flow) = self.flow.take() else {
            return;
        };
        self.run(
            flow,
            move |f, rt| {
                let password = password_signup.then_some(password.as_str());
                rt.block_on(f.submit(&code, &username, password))
            },
            |this, result, window, cx| match result {
                Ok(submitted) => {
                    this.password
                        .update(cx, |s, cx| s.set_value("", window, cx));
                    this.finish(submitted, cx);
                }
                Err(SignupError::Stalled) => this.apply_refusal(&SignupError::Stalled, window, cx),
                Err(e) => {
                    this.not_known = false;
                    let (step, ..) = refusal_view(&e, &this.instance_name());
                    if step.is_none() {
                        this.go(Step::Identity, window, cx);
                    }
                    this.apply_refusal(&e, window, cx);
                }
            },
            window,
            cx,
        );
    }

    /// "Try again", after a stalled creation: `resume` finds out whether the account was made and finishes it (signup.ts
    /// `resume`); it sends no second request. Before the account step the link is gone through again, which does that too.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if matches!(self.step, Step::Connect | Step::Confirm) {
            self.banner = None;
            return self.connect_confirmed(window, cx);
        }
        if !self.stalled {
            // Nothing went out: the step's own action again, with the keys that are kept.
            return self.submit(window, cx);
        }
        let Some(flow) = self.flow.take() else { return };
        self.run(
            flow,
            |f, rt| rt.block_on(f.resume()),
            |this, result, window, cx| match result {
                Ok(Resumed::Done(submitted)) => {
                    this.stalled = false;
                    this.banner = None;
                    this.finish(submitted, cx);
                }
                Ok(Resumed::Fresh) => {
                    // Nothing was created: back to the account step, with a new key next time.
                    this.stalled = false;
                    this.banner = None;
                    this.go(Step::Identity, window, cx);
                }
                Ok(Resumed::NotKnown) => this.keys_kept(true, window, cx),
                Err(e) => this.apply_refusal(&e, window, cx),
            },
            window,
            cx,
        );
    }

    /// The account step again, and its Create account sends the kept keys. `not_known`: the instance said that it does not
    /// know them.
    fn keys_kept(&mut self, not_known: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stalled = false;
        self.not_known = not_known;
        self.banner = None;
        self.go(Step::Identity, window, cx);
    }

    /// Whether "Start over" is offered: a saved recovery key is waiting here for its account.
    /// At the invite only for the instance that its link names: the keys are for that one.
    fn can_start_over(&self, cx: &App) -> bool {
        match self.step {
            Step::Connect => {
                let named =
                    su::parse_invite_link(&self.invite.read(cx).value(), cfg!(debug_assertions));
                matches!(self.held, Held::Unsure | Held::Unfinished)
                    && (self.flow.as_ref().zip(named.ok()))
                        .is_some_and(|(flow, link)| flow.config().server == link.instance)
            }
            Step::Identity => self.held != Held::Nothing,
            Step::Keys => self.stalled,
            Step::Confirm | Step::Closed => false,
        }
    }

    /// Forgets the keys and goes on with `leaving`; asks first when an account may have them.
    fn leave(&mut self, leaving: Leaving, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let forgotten = self.flow.as_mut().map_or(Ok(()), Signup::reset);
        match forgotten {
            Err(SignupError::Stalled) => {
                self.leaving = Some(leaving);
                cx.notify();
            }
            Err(e) => self.apply_refusal(&e, window, cx),
            Ok(()) => self.left(leaving, window, cx),
        }
    }

    /// "Start over": the person's answer to the question.
    fn start_over(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(leaving) = self.leaving.take() else {
            return;
        };
        match self.flow.as_mut().map_or(Ok(()), Signup::start_over) {
            Ok(()) => self.left(leaving, window, cx),
            Err(e) => self.apply_refusal(&e, window, cx),
        }
    }

    /// The keys are gone.
    fn left(&mut self, leaving: Leaving, window: &mut Window, cx: &mut Context<Self>) {
        (self.held, self.not_known, self.stalled) = (Held::Nothing, false, false);
        self.banner = None;
        match leaving {
            Leaving::SignIn => {
                self.clear_password(window, cx);
                self.key = None;
                cx.emit(WantsSignIn);
            }
            Leaving::StartOver if self.step == Step::Keys => self.go(Step::Identity, window, cx),
            Leaving::StartOver => cx.notify(),
        }
    }

    fn finish(&mut self, submitted: Submitted, cx: &mut Context<Self>) {
        self.key = None;
        self.acknowledged = false;
        if let Some(flow) = self.flow.take() {
            let cfg = flow.config().clone();
            drop(flow);
            let done = SignedUp { cfg, submitted };
            if done.submitted.sent_again {
                self.made = Some(done);
                cx.notify();
            } else {
                cx.emit(done);
            }
        }
    }

    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.blocked() {
            return;
        }
        if self.step == Step::Keys {
            // The shown key is never offered again.
            self.clear_password(window, cx);
            return self.leave(Leaving::StartOver, window, cx);
        }
        self.banner = None;
        self.clear_password(window, cx);
        match self.step {
            Step::Identity => self.go(Step::Connect, window, cx),
            Step::Confirm => {
                self.confirming = None;
                self.go(Step::Connect, window, cx);
            }
            Step::Keys | Step::Connect | Step::Closed => {}
        }
    }

    fn clear_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.password
            .update(cx, |s, cx| s.set_value("", window, cx));
    }

    fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A sign-in starts only from a device that holds no pending keys.
        self.leave(Leaving::SignIn, window, cx);
    }

    fn toggle_ack(&mut self, cx: &mut Context<Self>) {
        if !self.blocked() {
            self.acknowledged = !self.acknowledged;
            cx.notify();
        }
    }

    /// Save as file: the key once, in the file the person picks (recovery-file.ts), never anywhere else.
    fn save_key(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(key) = &self.key else { return };
        let instance = self.instance_name();
        let file = su::recovery_key_file(
            tf(
                "onboarding.keys.fileName",
                &[("instance", &su::instance_slug(&instance))],
            ),
            &tf("onboarding.keys.fileBody", &[("instance", &instance)]),
            key,
        );
        let dir = std::env::home_dir()
            .map(|h| h.join("Downloads"))
            .filter(|d| d.is_dir())
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&dir, Some(&file.name));
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(path))) = chosen.await else {
                return;
            };
            // Off the UI thread: a temporary file beside it (0600, never through a link), synced, renamed over it.
            let written = cx
                .background_spawn(async move { su::write_key_file(&path, file.text.as_bytes()) })
                .await;
            if written.is_err() {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.key_action_failed(t(SAVE_FAILED).into(), window, cx);
                });
            }
        })
        .detach();
    }

    /// Print: the system's print dialog, given the key's document, as the backup codes' step prints its codes. A print that
    /// could not start says why; after a dropped connection its banner keeps Reload, the only way on.
    fn print_key(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(key) = &self.key else { return };
        let document = key_document(key, &self.instance_name());
        if !self.stalled {
            self.banner = None;
            cx.notify();
        }
        let printer = self.printer.clone();
        crate::print::start(
            t("onboarding.keys.label").to_owned(),
            document,
            move |title, document| printer(title, document),
            Self::key_action_failed,
            window,
            cx,
        );
    }

    /// Print or Save as file did not work: `line` (a fixed sentence, never the key) in the banner, and read out once.
    fn key_action_failed(
        &mut self,
        line: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The person went Back while the dialog was open: the step they are on now has nothing to say.
        if self.step != Step::Keys {
            return;
        }
        dilla_desktop_ui::a11y::announce_once(line.clone(), window, cx);
        self.banner = Some(BannerState {
            tone: BannerTone::Danger,
            text: line,
            reload: self.stalled,
        });
        cx.notify();
    }

    fn primary_label(&self) -> String {
        match self.step {
            Step::Connect => t("onboarding.next").into(),
            Step::Identity => t("onboarding.identity.submit").into(),
            Step::Keys if self.busy => t("onboarding.keys.submitting").into(),
            Step::Keys => t("onboarding.keys.submit").into(),
            Step::Closed => String::new(),
            Step::Confirm => CONFIRM_CONNECT.into(),
        }
    }
}

/// The document Print hands the dialog: what the key is and what it is for, the instance it belongs to, then the key in
/// the rows of groups the page shows.
fn key_document(key: &RecoveryKey, instance: &str) -> Zeroizing<Vec<u8>> {
    let groups: Vec<&str> = key.groups().collect();
    let rows: Zeroizing<Vec<String>> =
        Zeroizing::new(groups.chunks(COLUMNS).map(|row| row.join(" ")).collect());
    crate::print::key_pdf(
        t("onboarding.keys.label"),
        t("onboarding.keys.body"),
        instance,
        &rows,
    )
}

/// Automation: `id` is there while its field shows a refusal (a probe over the field); nothing otherwise.
fn error_probe(id: &'static str, refused: bool) -> Option<AnyElement> {
    #[cfg(feature = "automation")]
    if refused {
        return Some(crate::automation::bounds_probe(id).into_any_element());
    }
    let _ = (id, refused);
    None
}

/// The refusal a failed "Save as file" shows. The web has no `onboarding.keys.saveFailed` (its download cannot fail
/// in the page), so the generated strings carry none yet: the settings' save failure says it until one is added.
const SAVE_FAILED: &str = "settings.editing.saveFailed";

impl Render for SignupView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let name = self.instance_name();
        let step_label = |n: u8| {
            tf(
                "onboarding.step",
                &[("n", &n.to_string()), ("total", &TOTAL.to_string())],
            )
        };
        let kept = || {
            let text = if self.not_known {
                tf("onboarding.kept.notKnown", &[("instance", &name)])
            } else {
                t("onboarding.kept.refused").to_owned()
            };
            BannerState {
                tone: BannerTone::Info,
                text: text.into(),
                reload: false,
            }
        };
        let can_start_over = self.can_start_over(cx);
        let kept = (self.step == Step::Identity && can_start_over).then(kept);
        let banner = self.banner.clone().or(kept).map(|b| {
            let mut el = Banner::new("onboarding-banner", b.tone, b.text).wrapped();
            if can_start_over {
                el = el.secondary_action(
                    t("onboarding.startOver.confirm"),
                    cx.listener(|this, _, window, cx| this.leave(Leaving::StartOver, window, cx)),
                );
            }
            if b.reload {
                el = el.action(
                    t("onboarding.error.reload"),
                    cx.listener(|this, _, window, cx| this.reload(window, cx)),
                );
            }
            tracked_box("onboarding-banner", el)
        });
        let sign_in = (self.instance.as_ref().is_none_or(|i| i.password_signup)).then(|| {
            tracked_focus(
                "onboarding-signin",
                &self.handles.sign_in,
                NavLink::new("onboarding-signin", t("onboarding.connect.signIn"))
                    .focus(&self.handles.sign_in)
                    .on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx))),
            )
            .into_any_element()
        });
        let back_label = if self.step == Step::Confirm {
            CONFIRM_CANCEL
        } else {
            t("onboarding.back")
        };
        let back = matches!(self.step, Step::Identity | Step::Keys | Step::Confirm).then(|| {
            tracked_focus(
                "onboarding-back",
                &self.handles.back,
                NavLink::new("onboarding-back", back_label)
                    .back()
                    .focus(&self.handles.back)
                    .on_click(cx.listener(|this, _, window, cx| this.back(window, cx))),
            )
            .into_any_element()
        });
        let ready = !self.blocked() && (self.step != Step::Keys || self.acknowledged);
        let primary = tracked_focus(
            "onboarding-next",
            &self.handles.next,
            PrimaryAction::new("onboarding-next", self.primary_label())
                .ready(ready)
                .focus(&self.handles.next)
                .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
        );
        let frame_el: AnyElement = match self.step {
            Step::Confirm => {
                let (host, instance) = self
                    .confirming
                    .as_ref()
                    .map(|l| (host_of(&l.instance), l.instance.to_string()))
                    .unwrap_or_default();
                let mut f =
                    OnboardingFrame::new("onboarding", CONFIRM_TITLE.replace("{host}", &host))
                        .step(step_label(1))
                        .progress(1, TOTAL)
                        .child(frame::body_paragraph(
                            &CONFIRM_INSTANCE.replace("{instance}", &instance),
                            color::FG_2,
                        ))
                        .child(frame::body_paragraph(CONFIRM_DETAIL, color::FG_2));
                if let Some(b) = banner {
                    f = f.banner(b);
                }
                tracked("onboarding-confirm", f.primary(primary).nav(back, None)).into_any_element()
            }
            Step::Closed => OnboardingFrame::new(
                "onboarding",
                tf("onboarding.closed.title", &[("instance", &name)]),
            )
            .child(frame::body_paragraph(
                &tf("onboarding.closed.body", &[("instance", &name)]),
                color::FG_2,
            ))
            .nav(None, sign_in)
            .into_any_element(),
            Step::Connect => {
                let open = self
                    .instance
                    .as_ref()
                    .is_some_and(|i| i.registration_mode == RegistrationMode::Open);
                let body = if open {
                    tf("onboarding.connect.bodyOpen", &[("instance", &name)])
                } else {
                    t("onboarding.connect.body").to_owned()
                };
                let label = if open {
                    "onboarding.connect.inviteOptional"
                } else {
                    "onboarding.connect.invite"
                };
                let mut f = OnboardingFrame::new("onboarding", t("onboarding.connect.title"))
                    .step(step_label(1))
                    .progress(1, TOTAL)
                    .child(frame::body_paragraph(&body, color::FG_2));
                if let Some(b) = banner {
                    f = f.banner(b);
                }
                f.child(tracked_focus(
                    "onboarding-invite",
                    &self.invite.focus_handle(cx),
                    div()
                        .relative()
                        .child(
                            OnboardingField::new("onboarding-invite-field", t(label), &self.invite)
                                .error(self.errors.invite.clone()),
                        )
                        .children(error_probe(
                            "onboarding-invite-error",
                            self.errors.invite.is_some(),
                        )),
                ))
                .primary(primary)
                .nav(None, sign_in)
                .into_any_element()
            }
            Step::Identity => {
                let password_signup = self.instance.as_ref().is_none_or(|i| i.password_signup);
                let mut f = OnboardingFrame::new("onboarding", t("onboarding.identity.title"))
                    .step(step_label(2))
                    .progress(2, TOTAL)
                    .child(frame::body_paragraph(
                        t("onboarding.identity.body"),
                        color::FG_2,
                    ));
                if let Some(b) = banner {
                    f = f.banner(b);
                }
                f = f.child(tracked_focus(
                    "onboarding-username",
                    &self.username.focus_handle(cx),
                    div()
                        .relative()
                        .child(
                            OnboardingField::new(
                                "onboarding-username-field",
                                t("onboarding.identity.username"),
                                &self.username,
                            )
                            .error(self.errors.username.clone()),
                        )
                        .children(error_probe(
                            "onboarding-username-error",
                            self.errors.username.is_some(),
                        )),
                ));
                if password_signup {
                    f = f.child(tracked_focus(
                        "onboarding-password",
                        &self.password.focus_handle(cx),
                        div()
                            .relative()
                            .child(
                                OnboardingField::new(
                                    "onboarding-password-field",
                                    t("onboarding.identity.password"),
                                    &self.password,
                                )
                                .error(self.errors.password.clone()),
                            )
                            .children(error_probe(
                                "onboarding-password-error",
                                self.errors.password.is_some(),
                            )),
                    ));
                }
                f.primary(primary).nav(back, sign_in).into_any_element()
            }
            Step::Keys => {
                let groups: Vec<SharedString> = self
                    .key
                    .as_ref()
                    .map(|k| {
                        k.groups()
                            .map(|g| SharedString::from(g.to_owned()))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut f = OnboardingFrame::new("onboarding", t("onboarding.keys.title"))
                    .step(step_label(3))
                    .progress(3, TOTAL)
                    .child(frame::body_paragraph(
                        t("onboarding.keys.body"),
                        color::FG_2,
                    ));
                if let Some(b) = banner {
                    f = f.banner(b);
                }
                let print = tracked_focus(
                    "onboarding-print",
                    &self.handles.print,
                    KeyAction::new(
                        "onboarding-print",
                        IconName::Printer,
                        t("onboarding.keys.print"),
                    )
                    .focus(&self.handles.print)
                    .on_click(cx.listener(|this, _, window, cx| this.print_key(window, cx))),
                );
                let save = tracked_focus(
                    "onboarding-save",
                    &self.handles.save,
                    KeyAction::new(
                        "onboarding-save",
                        IconName::Download,
                        t("onboarding.keys.save"),
                    )
                    .focus(&self.handles.save)
                    .on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx))),
                );
                let ack = tracked_focus(
                    "onboarding-ack",
                    &self.handles.ack,
                    KeyAck::new(
                        "onboarding-ack",
                        t("onboarding.keys.acknowledge"),
                        self.acknowledged,
                    )
                    .focus(&self.handles.ack)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_ack(cx))),
                );
                // The key is never in the accessibility tree; "Read aloud" (a Tab stop, drawn while focused) reads it
                // out once on request (Jonas 2026-11-15).
                let spoken_key = self.key.as_ref().map(|k| k.hyphenated());
                let key_box = div()
                    .relative()
                    .child(tracked_box("onboarding-key", KeyGroups::new(groups)))
                    .children(spoken_key.map(|key| {
                        crate::screens::read_aloud::button(
                            "onboarding-read-key",
                            "readAloud.recoveryKey",
                            move || {
                                crate::screens::read_aloud::spoken(
                                    t("onboarding.keys.label"),
                                    key.as_str(),
                                )
                            },
                        )
                    }));
                f = f.child(RecoveryKeyLayout::new(key_box, print, save, ack));
                if self.busy {
                    f = f.child(frame::body_paragraph(
                        &tf("onboarding.keys.registering", &[("instance", &name)]),
                        color::FG_2,
                    ));
                }
                f.primary(primary).nav(back, sign_in).into_any_element()
            }
        };
        // What the app knows, then what is lost.
        let known = match self.held {
            Held::Unfinished => "onboarding.startOver.unfinished",
            _ => "onboarding.startOver.unsure",
        };
        // The one the keys are for: at the invite the link may name another.
        let keys_for =
            (self.flow.as_ref()).map_or_else(String::new, |f| host_of(&f.config().server));
        let known = tf(known, &[("instance", &keys_for)]);
        let (title, loss) = match self.leaving {
            Some(Leaving::SignIn) => (
                "onboarding.startOver.signInTitle",
                "onboarding.startOver.signInLoss",
            ),
            _ => ("onboarding.startOver.title", "onboarding.startOver.loss"),
        };
        let made = self.made.as_ref().map(|done| {
            let body = if self.instance.as_ref().is_none_or(|i| i.password_signup) {
                "onboarding.made.body"
            } else {
                "onboarding.made.bodyNoPassword"
            };
            let this = cx.weak_entity();
            notice(
                "onboarding-made",
                tf(
                    "onboarding.made.title",
                    &[("name", &done.submitted.username)],
                ),
                &tf(body, &[("instance", &name)]),
                t("onboarding.next"),
            )
            .on_close(move |_, cx| {
                let _ = this.update(cx, |this, cx| {
                    if let Some(done) = this.made.take() {
                        cx.emit(done);
                    }
                });
            })
        });
        tracked(
            "onboarding",
            div()
                .id("onboarding-root")
                .key_context(super::keys::CONTEXT)
                .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
                .on_action(
                    cx.listener(|this, _: &Submit, window, cx| this.submit_from_key(window, cx)),
                )
                .on_action(cx.listener(|this, _: &Back, window, cx| this.back(window, cx)))
                .size_full()
                .relative()
                .bg(color::BG)
                .child(frame_el)
                .child(
                    ConfirmDialog::new(
                        "onboarding-start-over",
                        t(title),
                        format!("{known} {}", t(loss)),
                        t("onboarding.startOver.confirm"),
                        t("onboarding.startOver.confirm"),
                        t("onboarding.startOver.keep"),
                    )
                    .tone(Tone::Danger)
                    .open(self.leaving.is_some())
                    .on_confirm({
                        let this = cx.weak_entity();
                        move |window, cx| {
                            let _ = this.update(cx, |this, cx| this.start_over(window, cx));
                        }
                    })
                    .on_close({
                        let this = cx.weak_entity();
                        move |_, cx| {
                            let _ = this.update(cx, |this, cx| {
                                this.leaving = None;
                                cx.notify();
                            });
                        }
                    }),
                )
                .children(made),
        )
    }
}

#[cfg(test)]
mod tests {
    use dilla_client::keychain::MemoryKeychain;
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::print::{PrintError, Printed};
    use crate::screens::testing::{Host, ReadOut};

    const KEY: &str = "ABCDEFGHJKMNPQRSTVWXYZ0123456789ABCDEFGHJKMNPQRSTVWX";

    /// What a stand-in printer was handed: the dialog's title and the document.
    type Handed = Arc<std::sync::Mutex<Vec<(String, Vec<u8>)>>>;

    /// Step 3 on the instance "home" with [`KEY`], its Print answered by `answer` instead of the system's dialog.
    fn key_step(
        cx: &mut TestAppContext,
        answer: fn() -> Result<Printed, PrintError>,
    ) -> (Entity<SignupView>, &mut VisualTestContext, Handed) {
        cx.update(crate::install);
        let handed = Handed::default();
        let seen = handed.clone();
        let (host, vcx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                let mut v = SignupView::new(
                    None,
                    None,
                    Arc::new(MemoryKeychain::new()),
                    None,
                    window,
                    cx,
                );
                v.instance = Some(InstanceInfo {
                    id: [1; 16],
                    name: "home".into(),
                    registration_mode: RegistrationMode::Open,
                    password_signup: true,
                    totp: true,
                    passkeys: true,
                    external_sender: [0; 32],
                });
                v.key = RecoveryKey::for_fixture(KEY);
                v.step = Step::Keys;
                v.printer = Arc::new(move |title, document| {
                    seen.lock().unwrap().push((title, document.to_vec()));
                    Box::pin(std::future::ready(answer()))
                });
                v
            });
            Host(view)
        });
        let view = host.read_with(vcx, |h, _| h.0.clone());
        vcx.run_until_parked();
        (view, vcx, handed)
    }

    fn click(vcx: &mut VisualTestContext, id: &'static str) {
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        let at = vcx.debug_bounds(id).unwrap_or_else(|| panic!("{id}"));
        vcx.simulate_click(at.center(), gpui::Modifiers::none());
        vcx.run_until_parked();
    }

    /// Print hands the system's dialog one document with the key in the rows the page shows, the instance it is for, and
    /// nothing in the job's title or on the clipboard.
    #[gpui::test]
    fn print_hands_the_dialog_the_recovery_key(cx: &mut TestAppContext) {
        let (view, vcx, handed) = key_step(cx, || Ok(Printed::Sent));
        click(vcx, "onboarding-print");
        let handed = handed.lock().unwrap();
        assert_eq!(handed.len(), 1, "one print");
        let (title, document) = &handed[0];
        assert_eq!(title, t("onboarding.keys.label"));
        let lines: Vec<String> = crate::print::runs(document)
            .iter()
            .map(|r| r.text.to_string())
            .collect();
        assert_eq!(
            lines,
            [
                t("onboarding.keys.label"),
                t("onboarding.keys.body"),
                "home",
                "ABCD EFGH JKMN PQRS",
                "TVWX YZ01 2345 6789",
                "ABCD EFGH JKMN PQRS",
                "TVWX",
            ]
        );
        assert!(vcx.read_from_clipboard().is_none());
        view.read_with(vcx, |v, _| assert!(v.banner.is_none()));
    }

    /// A print that could not start says so with its code (never the key), and keeps the Reload a dropped connection
    /// left as the only way on; a cancelled dialog says nothing.
    #[gpui::test]
    fn a_key_print_that_cannot_start_says_why(cx: &mut TestAppContext) {
        let (view, vcx, _) = key_step(cx, || Err(PrintError::Unsupported));
        click(vcx, "onboarding-print");
        view.read_with(vcx, |v, _| {
            let banner = v.banner.as_ref().expect("the refusal");
            assert!(banner.text.contains("E_PRINT_UNSUPPORTED"));
            assert!(!banner.reload);
        });
        view.update(vcx, |v, _| v.stalled = true);
        click(vcx, "onboarding-print");
        view.read_with(vcx, |v, _| {
            assert!(v.banner.as_ref().expect("the refusal").reload);
        });
    }

    /// A Save as file that fails after a dropped connection keeps the Reload that is the only way on.
    #[gpui::test]
    fn a_failed_key_save_keeps_reload_after_a_dropped_connection(cx: &mut TestAppContext) {
        let (view, vcx, _) = key_step(cx, || Ok(Printed::Sent));
        view.update(vcx, |v, _| v.stalled = true);
        click(vcx, "onboarding-save");
        vcx.simulate_new_path_selection(|_| Some("/nonexistent/dilla/key.txt".into()));
        vcx.run_until_parked();
        view.read_with(vcx, |v, _| {
            let banner = v.banner.as_ref().expect("the refusal");
            assert_eq!(banner.text, t(SAVE_FAILED));
            assert!(banner.reload);
        });
    }

    /// A print that fails after the person went back says nothing on the step they are on now.
    #[gpui::test]
    fn a_key_print_that_fails_after_back_says_nothing(cx: &mut TestAppContext) {
        let (view, vcx, handed) = key_step(cx, || Err(PrintError::Unsupported));
        view.update_in(vcx, |v, window, cx| {
            v.print_key(window, cx);
            v.step = Step::Identity;
        });
        vcx.run_until_parked();
        assert_eq!(handed.lock().unwrap().len(), 1);
        view.read_with(vcx, |v, _| assert!(v.banner.is_none()));
        let said = vcx.update(|window, cx| dilla_desktop_ui::a11y::announcement_seq(window, cx));
        assert_eq!(said, None);
    }

    /// A failed Print and a failed Save as file are read out once, at once, by the fixed sentence the banner shows: a
    /// redraw reads nothing, a second failure is read again, and nothing stays in the tree, nor any part of the key.
    #[gpui::test]
    fn a_failed_key_print_or_save_is_read_out_once(cx: &mut TestAppContext) {
        let (_view, vcx, _) = key_step(cx, || Err(PrintError::Unsupported));
        let print = |vcx: &mut VisualTestContext| click(vcx, "onboarding-print");
        let save = |vcx: &mut VisualTestContext| {
            click(vcx, "onboarding-save");
            vcx.simulate_new_path_selection(|_| Some("/nonexistent/dilla/key.txt".into()));
            vcx.run_until_parked();
        };
        let code = PrintError::Unsupported.code();
        let refused = crate::strings::tf("factor.error.other", &[("code", code)]);
        let mut read = ReadOut::new(vcx);
        for (line, fail) in [
            (refused, &print as &dyn Fn(&mut VisualTestContext)),
            (t(SAVE_FAILED).to_owned(), &save),
        ] {
            let groups = KEY.as_bytes().chunks(4);
            for group in groups.map(|g| std::str::from_utf8(g).unwrap()) {
                assert!(!line.contains(group), "no group of the key");
            }
            fail(vcx);
            read.once(&line, vcx);
            fail(vcx);
            read.once(&line, vcx);
        }
    }

    #[gpui::test]
    fn a_cancelled_key_print_says_nothing(cx: &mut TestAppContext) {
        let (view, vcx, handed) = key_step(cx, || Ok(Printed::Cancelled));
        click(vcx, "onboarding-print");
        assert_eq!(handed.lock().unwrap().len(), 1);
        view.read_with(vcx, |v, _| assert!(v.banner.is_none()));
    }

    /// The key is discarded with its step, so nothing is left to print.
    #[gpui::test]
    fn no_key_prints_nothing(cx: &mut TestAppContext) {
        let (view, vcx, handed) = key_step(cx, || Ok(Printed::Sent));
        view.update(vcx, |v, _| v.key = None);
        click(vcx, "onboarding-print");
        assert!(handed.lock().unwrap().is_empty());
    }

    #[test]
    fn the_invite_link_names_the_instance() {
        assert_eq!(
            server_of(" https://dilla.test/i/AB12 ").map(|u| u.to_string()),
            Some("https://dilla.test/".into())
        );
        assert_eq!(
            server_of("http://127.0.0.1:8453/welcome?invite=x").map(|u| u.to_string()),
            Some("http://127.0.0.1:8453/".into())
        );
        assert_eq!(server_of("AB12"), None);
        assert_eq!(server_of("javascript:alert(1)"), None);
    }

    /// While it is not known whether the account was made, every answer leaves the way on: the key stays in sight, and
    /// the banner has "Try again". At the invite nothing is held up.
    #[gpui::test]
    fn an_account_that_may_exist_can_always_be_asked_for_again(cx: &mut TestAppContext) {
        let (view, vcx, _) = key_step(cx, || Ok(Printed::Sent));
        let refuse = |vcx: &mut VisualTestContext, e: SignupError| {
            view.update_in(vcx, |v, window, cx| v.apply_refusal(&e, window, cx));
            view.read_with(vcx, |v, _| {
                let banner = v.banner.as_ref().expect("a banner");
                (v.step, v.key.is_some(), banner.reload, banner.text.clone())
            })
        };
        refuse(vcx, SignupError::OtherInstance);
        view.update(vcx, |v, _| {
            assert!(v.stalled, "another instance holds it up too");
            v.stalled = false;
        });
        let unsure = SharedString::from(t("onboarding.error.unsure"));
        assert_eq!(
            refuse(vcx, SignupError::Stalled),
            (Step::Keys, true, true, unsure.clone())
        );
        let wait = SignupError::RateLimited {
            retry_after_ms: Some(5000),
        };
        let store = SignupError::Store("x".into());
        for later in [wait, store, SignupError::OtherInstance] {
            let (step, key, again, _) = refuse(vcx, later);
            assert_eq!((step, key, again), (Step::Keys, true, true));
        }

        view.update(vcx, |v, _| {
            v.step = Step::Connect;
            v.stalled = false;
        });
        assert_eq!(refuse(vcx, SignupError::Stalled).3, unsure);
        view.read_with(vcx, |v, _| assert!(!v.blocked()));
    }

    /// A test's own folder, which goes with it.
    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Step 2 of a sign-up that has `kept` on this device, at an address where nothing answers. Answers whether the
    /// sign-in was asked for too.
    fn kept_keys(
        cx: &mut TestAppContext,
        kept: Held,
    ) -> (
        Entity<SignupView>,
        &mut VisualTestContext,
        Folder,
        Arc<std::sync::atomic::AtomicBool>,
    ) {
        let (view, vcx, _) = key_step(cx, || Ok(Printed::Sent));
        let tag = format!("dilla-kept-keys-{}-{kept:?}", std::process::id());
        let dir =
            Folder(std::env::temp_dir().join(format!("{tag}-{:?}", std::thread::current().id())));
        std::fs::create_dir_all(&dir.0).unwrap();
        // A port that was free a moment ago: refused at once.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = port.local_addr().unwrap();
        drop(port);
        let server = url::Url::parse(&format!("http://{at}/")).unwrap();
        let signing_in = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let seen = signing_in.clone();
        view.update_in(vcx, |v, window, cx| {
            v.root = Some(dir.0.clone());
            let mut flow = v.flow_for(server).unwrap();
            flow.hold_for_test([1; 16], kept);
            v.held = kept;
            v.flow = Some(flow);
            v.keys_kept(kept == Held::Unsure, window, cx);
            v.username
                .update(cx, |s, cx| s.set_value("ada", window, cx));
            v.password
                .update(cx, |s, cx| s.set_value("a long password", window, cx));
            cx.subscribe(&cx.entity(), move |_, _, _: &WantsSignIn, _| {
                seen.store(true, std::sync::atomic::Ordering::Relaxed);
            })
            .detach();
        });
        vcx.run_until_parked();
        (view, vcx, dir, signing_in)
    }

    fn held(view: &Entity<SignupView>, vcx: &mut VisualTestContext) -> Held {
        view.update(vcx, |v, _| v.flow.as_mut().unwrap().held().unwrap())
    }

    /// Runs the step under way until its answer is in.
    fn answered(view: &Entity<SignupView>, vcx: &mut VisualTestContext) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while view.read_with(vcx, |v, _| v.busy) {
            assert!(std::time::Instant::now() < deadline, "an answer");
            std::thread::yield_now();
            vcx.run_until_parked();
        }
    }

    /// Keys that an account has or may have go only after the question, whichever way the person leaves; "Keep trying"
    /// keeps them.
    #[gpui::test]
    fn starting_over_asks_first(cx: &mut TestAppContext) {
        use std::sync::atomic::Ordering::Relaxed;
        for kept in [Held::Unsure, Held::Unfinished] {
            let (view, vcx, _dir, signing_in) = kept_keys(cx, kept);
            for leave in ["onboarding-banner-secondary", "onboarding-signin"] {
                click(vcx, leave);
                view.read_with(vcx, |v, _| assert!(v.leaving.is_some(), "{leave}"));
                // The dialog's main button, which has the focus.
                vcx.simulate_keystrokes("escape");
                vcx.run_until_parked();
                view.read_with(vcx, |v, _| assert_eq!(v.leaving, None));
                assert_eq!(held(&view, vcx), kept, "{leave}");
            }
            assert!(!signing_in.load(Relaxed));

            click(vcx, "onboarding-banner-secondary");
            view.update_in(vcx, |v, window, cx| v.start_over(window, cx));
            vcx.run_until_parked();
            assert_eq!(held(&view, vcx), Held::Nothing);
            view.read_with(vcx, |v, cx| {
                assert_eq!((v.step, v.can_start_over(cx)), (Step::Identity, false));
            });
        }
    }

    /// The person who confirms on the way to the sign-in gets there. Keys that no account has are not asked about.
    #[gpui::test]
    fn signing_in_instead_forgets_the_keys(cx: &mut TestAppContext) {
        use std::sync::atomic::Ordering::Relaxed;
        for kept in [Held::Unsure, Held::Unfinished, Held::Keys] {
            let (view, vcx, _dir, signing_in) = kept_keys(cx, kept);
            click(vcx, "onboarding-signin");
            assert_eq!(signing_in.load(Relaxed), kept == Held::Keys);
            if kept != Held::Keys {
                view.update_in(vcx, |v, window, cx| v.start_over(window, cx));
                vcx.run_until_parked();
            }
            assert!(signing_in.load(Relaxed));
            assert_eq!(held(&view, vcx), Held::Nothing);
        }
    }

    /// Create account goes on with the kept keys, which stay in doubt when no answer comes. Without them it would ask the
    /// instance for new ones first.
    #[gpui::test]
    fn create_account_sends_the_kept_keys(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (view, vcx, _dir, _) = kept_keys(cx, Held::Unsure);
        view.update_in(vcx, |v, window, cx| v.submit(window, cx));
        answered(&view, vcx);
        assert_eq!(held(&view, vcx), Held::Unsure);
        view.read_with(vcx, |v, cx| {
            let banner = v.banner.as_ref().expect("a banner");
            assert_eq!(banner.text, t("onboarding.error.unsure"));
            assert!(v.stalled && banner.reload && v.can_start_over(cx));
        });
    }

    /// An instance that cannot be reached before anything went out leaves nothing in doubt: the banner says who did not
    /// answer, and "Try again" tries with the same keys.
    #[gpui::test]
    fn an_instance_out_of_reach_leaves_the_saved_key(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (view, vcx, _dir, _) = kept_keys(cx, Held::Keys);
        for again in [false, true] {
            view.update_in(vcx, |v, window, cx| match again {
                false => v.submit(window, cx),
                true => v.reload(window, cx),
            });
            answered(&view, vcx);
            assert_eq!(held(&view, vcx), Held::Keys);
            view.read_with(vcx, |v, _| {
                let banner = v.banner.as_ref().expect("a banner");
                let network = tf("onboarding.error.network", &[("instance", "home")]);
                assert_eq!(banner.text, network);
                assert!(!v.stalled && banner.reload);
            });
        }
    }

    /// An account that was made is never said to be unknown, whatever stopped its last step, and the only ways on are
    /// "Try again" and, after the question, "Start over".
    #[gpui::test]
    fn an_account_that_was_made_is_said_to_be_made(cx: &mut TestAppContext) {
        let (view, vcx, _dir, _) = kept_keys(cx, Held::Unfinished);
        for e in [
            SignupError::Stalled,
            SignupError::Closed,
            SignupError::Store("x".into()),
        ] {
            view.update_in(vcx, |v, window, cx| v.apply_refusal(&e, window, cx));
            view.read_with(vcx, |v, cx| {
                let banner = v.banner.as_ref().expect("a banner");
                assert_eq!(banner.text, t("onboarding.error.unfinished"), "{e}");
                assert!(v.stalled && banner.reload && v.can_start_over(cx));
                assert_eq!(v.step, Step::Identity);
            });
        }
        // Why "Start over" did not work is said.
        for (e, text) in [
            (SignupError::InUse, "onboarding.error.inUse"),
            (SignupError::Keychain, "onboarding.error.keychain"),
        ] {
            view.update_in(vcx, |v, window, cx| v.apply_refusal(&e, window, cx));
            view.read_with(vcx, |v, cx| {
                assert_eq!(v.banner.as_ref().expect("a banner").text, t(text));
                assert!(v.can_start_over(cx));
            });
        }
    }

    /// At the invite the keys are given up only for the instance that the link names.
    #[gpui::test]
    fn starting_over_at_the_invite_is_for_the_instance_in_the_link(cx: &mut TestAppContext) {
        let (view, vcx, _dir, _) = kept_keys(cx, Held::Unfinished);
        let offered = |vcx: &mut VisualTestContext, link: String| {
            view.update_in(vcx, |v, window, cx| {
                v.step = Step::Connect;
                v.invite.update(cx, |s, cx| s.set_value(link, window, cx));
                v.can_start_over(cx)
            })
        };
        let own = view.read_with(vcx, |v, _| v.flow.as_ref().unwrap().config().server.clone());
        assert!(offered(vcx, format!("{own}i/AB12")));
        assert!(!offered(vcx, "https://dilla.test/i/AB12".into()));
        assert!(!offered(vcx, String::new()));
    }

    /// After more than one request the person reads the name that the account has before the app goes on; after one it goes
    /// on at once.
    #[gpui::test]
    fn an_account_of_an_earlier_try_is_named(cx: &mut TestAppContext) {
        for sent_again in [true, false] {
            let (view, vcx, _dir, _) = kept_keys(cx, Held::Unsure);
            let went_on = Arc::new(std::sync::Mutex::new(None));
            let seen = went_on.clone();
            view.update(vcx, |v, cx| {
                cx.subscribe(&cx.entity(), move |_, _, done: &SignedUp, _| {
                    *seen.lock().unwrap() = Some(done.submitted.username.clone());
                })
                .detach();
                let submitted = Submitted {
                    username: "first".into(),
                    pending_join: None,
                    sent_again,
                };
                v.finish(submitted, cx);
            });
            vcx.run_until_parked();
            if sent_again {
                assert_eq!(*went_on.lock().unwrap(), None);
                // Down and up: a button acts when the key is let go.
                let keystroke = gpui::Keystroke::parse("enter").unwrap();
                vcx.simulate_event(gpui::KeyDownEvent {
                    keystroke: keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                });
                vcx.simulate_event(gpui::KeyUpEvent { keystroke });
            }
            assert_eq!(went_on.lock().unwrap().as_deref(), Some("first"));
        }
    }

    #[test]
    fn refusals_land_on_their_step() {
        assert_eq!(
            refusal_view(&SignupError::InviteInvalid, "x").0,
            Some(Step::Connect)
        );
        assert!(
            refusal_view(&SignupError::InviteInvalid, "x")
                .1
                .invite
                .is_some()
        );
        assert_eq!(
            refusal_view(&SignupError::UsernameTaken, "x").0,
            Some(Step::Identity)
        );
        assert_eq!(
            refusal_view(&SignupError::Closed, "x").0,
            Some(Step::Closed)
        );
        assert!(
            refusal_view(&SignupError::Stalled, "x")
                .2
                .is_some_and(|b| b.reload)
        );
        let (step, _, banner) = refusal_view(&SignupError::Other("E_TEAPOT".into()), "x");
        assert_eq!(step, None);
        assert!(banner.unwrap().text.contains("E_TEAPOT"));
    }
}
