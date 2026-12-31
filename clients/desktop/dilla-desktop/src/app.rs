//! The main window's root: which screen shows (sign-in, starting, the shell), and the running [`Client`] behind the
//! shell. `Client::start` blocks until the device session stands, so it runs on a thread of its own; its state (a
//! tokio watch) is forwarded into the shell on the UI thread.
//!
//! **The routing table.** [`Screen`] is the one list of what the window can show, and [`Screen::mode`] says which window
//! shape each needs (the start window, the compact authentication window, the workspace; `screens/shell/window.rs`). A
//! screen of another area is added in three places, each marked `// ROUTE:` below: a variant of [`Screen`] (with its
//! mode), the `show_*` method that builds it, and its arm in `render`. The start and authentication windows resize in
//! place; the workspace has another minimum size, so the window is opened again in that mode and the client is handed
//! over ([`Launch::handoff`]).

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::features::drafts::Drafts;
use dilla_client::instances::{InstanceError, Instances, missing_folder};
use dilla_client::keychain::OsKeychain;
use dilla_client::seams::{InstanceConfig, InstanceId, Keychain};
use dilla_client::{Client, ClientError};
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    Render, Styled, Subscription, Window, div,
};

use dilla_desktop_ui::tokens::color;

use crate::screens::boot;
use crate::screens::shell::window::{SavedBounds, WindowMode, window_shape};
use dilla_client::features::factors::BackupCodes;
use dilla_client::features::signup::SignupResult;
use dilla_client::state::AccountPhase;

use crate::router::{Route, UserSection};
use crate::screens::create::Navigate;
use crate::screens::onboarding::{
    DoneView, OpenDilla, SignedUp, SignupCodes, SignupView, WantsSignIn,
};
use crate::screens::settings_host::{self, Dest, SettingsEvent, UserSettingsHost};
use crate::screens::shell::{Clock, OpenSettings, OpenSettingsAt, ShellView};
use crate::screens::sign_in::{CreateInstead, SignInView, SignedIn};
use crate::slots::{SectionId, SlotCx};
use crate::tracked;

/// Where the app keeps its instances and their keys, or the fixture it draws instead.
#[derive(Clone)]
pub struct Launch {
    /// The data root (`<OS data dir>/Dilla Preview`); `None` when the OS has none.
    pub root: Option<PathBuf>,
    /// The root's folder was not there at the start (`instances::missing_folder`): once it is, the app starts again.
    pub folder_missing: bool,
    /// Starts the app again (`updater::start_again`).
    pub start_again: fn(&mut gpui::App) -> std::io::Result<()>,
    pub keychain: Arc<dyn Keychain>,
    /// Start the first listed instance's client at launch (a device already signed in).
    pub resume: bool,
    /// The instance this window runs (`windows::open_instance`, Task 27); `None`: the first listed instance.
    pub instance: Option<InstanceId>,
    /// The code of an invite the person pasted into the manager: the window's welcome and join flow starts from it (the
    /// GPUI side of the shell's `/welcome?invite=<code>`). Read through [`AppView::pending_invite`].
    pub invite: Option<String>,
    /// The window's size, logical px (the workspace's, when the window opens in it).
    pub window: (f32, f32),
    /// The shipping window: it opens in the start shape (400x280), takes the authentication shape for the sign-in and
    /// the workspace shape for the shell, and draws the window's own controls. Tests and fixtures draw at `window`.
    pub shipping: bool,
    /// A client that is already running (the start or authentication window handing over to the workspace window).
    pub handoff: Option<Rc<Client>>,
    /// The handed-over client is a new account's from the sign-up (Task 25): the workspace window finishes its join and
    /// shows the done step.
    pub after_signup: bool,
    /// The sign-up's backup codes on their way to the done step, when a sign-up's window hands its client over.
    pub signup_codes: SignupCodes,
    /// The handed-over client's factor was just set up on the forced screen (`ForcedEvent::Completed`): the workspace
    /// window goes on to the shell, whatever phase the client still shows.
    pub factor_done: bool,
    #[cfg(feature = "automation")]
    pub fixture: Option<crate::fixture::Fixture>,
}

impl Launch {
    /// The shipping app: the OS data dir (the package's own folder in the Store package, `packaging::data_root`) and the
    /// OS keychain (service `dev.dilla.desktop.preview`).
    pub fn os() -> Self {
        Self::live(
            crate::native::packaging::data_root().ok(),
            Arc::new(OsKeychain::new()),
        )
    }

    /// A data root and a keychain of the caller's.
    pub fn live(root: Option<PathBuf>, keychain: Arc<dyn Keychain>) -> Self {
        Self {
            folder_missing: root.as_deref().and_then(missing_folder).is_some(),
            start_again: crate::updater::start_again,
            root,
            keychain,
            resume: true,
            instance: None,
            invite: None,
            window: (1280.0, 800.0),
            shipping: true,
            handoff: None,
            after_signup: false,
            signup_codes: SignupCodes::default(),
            factor_done: false,
            #[cfg(feature = "automation")]
            fixture: None,
        }
    }

    /// No data root at all: the sign-in screen, which cannot sign in (window tests).
    pub fn empty() -> Self {
        Self {
            root: None,
            folder_missing: false,
            start_again: crate::updater::start_again,
            keychain: Arc::new(dilla_client::keychain::MemoryKeychain::new()),
            resume: false,
            instance: None,
            invite: None,
            window: (1280.0, 800.0),
            shipping: false,
            handoff: None,
            after_signup: false,
            signup_codes: SignupCodes::default(),
            factor_done: false,
            #[cfg(feature = "automation")]
            fixture: None,
        }
    }

    /// The shell drawn from a fixture, without a network.
    #[cfg(feature = "automation")]
    pub fn fixture(fixture: crate::fixture::Fixture) -> Self {
        Self {
            window: fixture.window,
            fixture: Some(fixture),
            ..Self::empty()
        }
    }
}

/// The section of the user settings host that `route` names: of You (Profile when it names none) or of the Host side.
fn own_section(route: &Route) -> Option<SectionId> {
    match route {
        Route::Settings(section) => Some(SectionId::User(section.unwrap_or(UserSection::Profile))),
        Route::HostSettings(section) => Some(SectionId::Host(*section)),
        _ => None,
    }
}

/// Why a client's local data goes ([`AppView::wipe`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wipe {
    /// Forget this device: the call left and the session signed out first.
    Forget,
    /// The device signed itself out and removed itself (the server half is done).
    SignedOut,
}

/// What is said when an instance's local data could not go.
fn store_not_forgotten() -> String {
    crate::strings::tf("factor.error.other", &[("code", "E_FORGET_STORE")])
}

/// What the window shows. // ROUTE: a screen of another area is a variant here.
enum Screen {
    Starting,
    /// `Client::start` failed with something sign-in cannot answer: the fatal splash, with a retry (Task 24), or the
    /// revoked device's and the lost store's splash with its reset (Package 10d).
    Fatal(ClientError, InstanceConfig),
    /// A revoked device's Forget, or a lost store's Reset, is wiping the instance's data (`boot.resetting`).
    Resetting,
    /// A fixture's failed start (Package 10d): the splash `boot::fatal` draws for the error, with nothing behind it.
    #[cfg(feature = "automation")]
    FixtureBoot(ClientError),
    SignIn(Entity<SignInView>),
    /// The sign-up's steps 1 to 3 (Task 25).
    Signup(Entity<SignupView>),
    /// The sign-up's step 6, over the started client (Task 25).
    Done(Entity<DoneView>),
    Shell(Entity<ShellView>),
    /// Task 26: the account owes a second factor.
    Factor(Entity<crate::screens::factor::forced::ForcedFactorView>),
    /// The user settings over the screen they were opened from, which comes back on close.
    /// `behind` is authoritative for where Close goes: the host's own `from` is not used (it is `None`), and the
    /// route it emits on close is only the signal to take `behind` back. The host's subscription lives here, so it
    /// goes with the screen.
    Settings {
        host: Entity<UserSettingsHost>,
        behind: Box<Screen>,
        _subscription: Subscription,
    },
    /// A server's settings (Task 15's `ServerSettingsView`, the server settings host), over the screen they were opened
    /// from (none for a fixture), which comes back on close.
    ServerSettings {
        view: Entity<crate::screens::server_settings::ServerSettingsView>,
        behind: Option<Box<Screen>>,
        _subscription: Option<Subscription>,
    },
}

impl Screen {
    /// The window shape the screen needs.
    fn mode(&self) -> WindowMode {
        match self {
            Screen::Starting | Screen::Fatal(..) | Screen::Resetting => WindowMode::Starting,
            #[cfg(feature = "automation")]
            Screen::FixtureBoot(_) => WindowMode::Starting,
            Screen::SignIn(_) | Screen::Signup(_) | Screen::Factor(_) => WindowMode::Authentication,
            Screen::Shell(_) | Screen::Done(_) | Screen::ServerSettings { .. } => {
                WindowMode::Workspace
            }
            // Settings keeps the shape of the screen it was opened over.
            Screen::Settings { behind, .. } => behind.mode(),
        }
    }
}

/// The instance a window shows, while its client runs ([`AppView::running`]).
struct Running {
    /// `None` only for a test's stand-in instance.
    client: Option<Rc<Client>>,
    call_sounds_on: bool,
    in_call: bool,
}

/// The main window's root view.
pub struct AppView {
    launch: Launch,
    screen: Screen,
    /// The instance whose client this window shows (set when it starts; Task 27).
    instance: Option<InstanceId>,
    /// The workspace window's bounds are kept a moment after the last change.
    bounds_task: Option<gpui::Task<()>>,
    /// The card height the authentication window was last fitted to (beta.5 `window-mode` `height`).
    fitted_card: Option<f32>,
    bounds_sub: Option<Subscription>,
    /// The client about to start is a new account's: once its factor is in place, the invite's server is joined and
    /// the done step shows (Task 25).
    after_signup: bool,
    /// The backup codes the sign-up's factor step was given, held (zeroizing) until its done step shows them.
    signup_codes: Option<BackupCodes>,
    /// The forced screen's set-up just completed (`ForcedEvent::Completed`), for the shell it hands the client to. The
    /// client's own read of the factor is still out then: its phase shows `FactorSetup` for a while, then `Loading`, and
    /// may reach `Ready` before the shell looks at it. Neither is the shell's to read as "owed again" or "ready from the
    /// start": a kept sign-up join is looked for whatever the phase, and `FactorSetup` sends the shell back to the forced
    /// screen only once the client has left it.
    factor_done: bool,
    shell: Option<Entity<ShellView>>,
    /// The shell's way to the user settings (`ShellView`'s `OpenSettings`): the host opens over it.
    shell_sub: Option<Subscription>,
    /// The shell's way to the settings at an anchor (`OpenSettingsAt`, the sync prompt's Turn on sync).
    shell_sub_at: Option<Subscription>,
    /// The window's root: it takes the focus when nothing else holds it, so every key reaches the root's handlers
    /// (push to talk, review I1).
    root_focus: gpui::FocusHandle,
    /// Input in this window is reported to its instance at most every 5 s (App.tsx's presence activity).
    activity: dilla_client::features::members::ActivityThrottle,
    /// The last input in this window while it was active: the presence poll's stand-in when the OS cannot say how long
    /// the computer has been idle.
    window_input: Option<std::time::Instant>,
    /// alpha.30 Task 20: every 30 s, input anywhere on the computer or a call reports activity
    /// ([`AppView::poll_presence`]).
    _presence_poll: Option<gpui::Task<()>>,
    /// This window: the presence poll, which has no window, asks whether it is the active one (seasonal sounds S9).
    window_id: gpui::WindowId,
    /// The window going inactive lets push to talk go at once (review B); gaining focus is input, so the seasonal toast
    /// is considered (S9).
    _activation: Subscription,
    /// The focused control went away (a drawn frame no longer has it): push to talk lets go (review B, re-review B2).
    _focus_lost: Subscription,
    /// The window hidden, minimised or shown again: the seasonal layer looks again.
    _visibility: Subscription,
    _subscriptions: Vec<Subscription>,
    /// The seasonal layer's watch of the window's position (a shake).
    _move_sub: Option<Subscription>,
    /// The window's video layer (smooth video fix round 2): the call's pictures, drawn over the shell, which this view draws
    /// cached, so a frame redraws the pictures alone ([`crate::screens::voice::layer`]).
    video_layer: gpui::Entity<crate::screens::voice::layer::VideoLayer>,
    /// A notify of this view draws the cached shell and its own cached parts again (set up at the first draw, where this
    /// view's entity is alive).
    shell_observed: Option<Subscription>,
    /// Whether the shell was the screen at the last draw: a change of screen clears the window's ledges.
    ledge_shell: bool,
    /// Seasonal effects: this window's layer, while a scene is on (`screens::effects::child`).
    effects_layer: Option<Entity<crate::screens::effects::EffectsLayer>>,
    /// What this view draws, as two cached views (smooth video fix round 3): the screen with its chrome, under the video
    /// layer, and the quit question and toasts over it. A call's frame redraws neither: this view's own draw
    /// is the root's frame alone.
    body: gpui::Entity<AppPart>,
    top: gpui::Entity<AppPart>,
    /// How many times this view drew (tests).
    #[cfg(any(test, feature = "test-hooks"))]
    root_renders: u64,
    /// Task 26: why the last Forget did not finish, for the forced screen the client comes back to.
    forget_note: Option<String>,
    /// The failure splash's: why its Forget or Reset (or a Sign out's wipe) did not go through.
    boot_note: Option<String>,
    /// Package 10d: the failure splash's reset confirmation is open.
    boot_confirming: bool,
    /// The messages an ended client still had to send, with its instance: a new client of it can send them again.
    unsent_messages: Option<(InstanceId, Drafts, Vec<boot::Unsent>)>,
    /// The unsent text the failure splash offers to copy, and whether it was copied a moment ago. Only while it shows.
    unsent: Option<String>,
    unsent_copied: bool,
    /// Tests: the next shell waits for its client's ready before it looks at it ([`AppView::hold_shell_until_ready`]).
    #[cfg(feature = "test-hooks")]
    hold_shell: bool,
}

/// How long a button that copied says so.
const COPIED_FOR: std::time::Duration = std::time::Duration::from_millis(1600);

/// Asks `done` every 20 ms, for at most 5 s: how long the last holders of a client, or of its store, may take to let go.
async fn let_go<T>(
    cx: &gpui::AsyncWindowContext,
    mut done: impl FnMut() -> Option<T>,
) -> Option<T> {
    for _ in 0..250 {
        if let Some(t) = done() {
            return Some(t);
        }
        cx.background_executor()
            .timer(std::time::Duration::from_millis(20))
            .await;
    }
    done()
}

/// The client of `state` signed this device out, or cannot go on.
fn over(state: &dilla_client::state::AppState) -> bool {
    state.profile.signed_out || boot::ended(state).is_some()
}

/// The server's name for a person.
fn host_name(cfg: &InstanceConfig) -> String {
    cfg.server.host_str().unwrap_or_default().to_owned()
}

impl AppView {
    pub fn new(launch: Launch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self {
            instance: launch.instance,
            launch,
            screen: Screen::Starting,
            bounds_task: None,
            fitted_card: None,
            bounds_sub: None,
            after_signup: false,
            signup_codes: None,
            factor_done: false,
            shell: None,
            shell_sub: None,
            shell_sub_at: None,
            root_focus: cx.focus_handle(),
            activity: Default::default(),
            window_input: None,
            _presence_poll: None,
            window_id: window.window_handle().window_id(),
            _focus_lost: cx.on_focus_lost(window, |this: &mut Self, window, cx| {
                let root = this.root_focus.clone();
                crate::screens::voice::focus_lost(
                    crate::screens::voice::wid(window),
                    &root,
                    window,
                    cx,
                );
            }),
            _activation: cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                // The overlay hides while any window of the app has the focus.
                crate::screens::overlay::controller::OverlayController::sync(cx);
                let w = crate::screens::voice::wid(window);
                crate::screens::voice::window_active(w, window.is_window_active(), cx);
                if window.is_window_active() {
                    this.seasonal_check(cx);
                } else {
                    crate::screens::voice::window_deactivated(w, cx);
                }
                crate::screens::effects::note_active(w, window.is_window_active(), cx);
            }),
            _visibility: {
                let w = crate::screens::voice::wid(window);
                window.observe_window_visibility(move |visibility, _, cx| {
                    crate::screens::effects::note_visible(w, visibility.is_visible(), cx)
                })
            },
            _subscriptions: Vec::new(),
            _move_sub: None,
            video_layer: cx.new(|cx| crate::screens::voice::layer::VideoLayer::new(window, cx)),
            shell_observed: None,
            ledge_shell: false,
            effects_layer: None,
            body: AppPart::new(cx.weak_entity(), false, cx),
            top: AppPart::new(cx.weak_entity(), true, cx),
            #[cfg(any(test, feature = "test-hooks"))]
            root_renders: 0,
            forget_note: None,
            boot_note: None,
            boot_confirming: false,
            unsent_messages: None,
            unsent: None,
            unsent_copied: false,
            #[cfg(feature = "test-hooks")]
            hold_shell: false,
        };
        // The seasonal layer watches the window move (a shake); the same observer serves a test's and a fixture's window.
        let moves = {
            let w = crate::screens::voice::wid(window);
            cx.observe_window_bounds(window, move |_, window, cx| {
                let b = window.bounds();
                crate::screens::effects::input::moved(
                    w,
                    (f32::from(b.origin.x), f32::from(b.origin.y)),
                    (f32::from(b.size.width), f32::from(b.size.height)),
                    crate::screens::effects::input::now_ms(),
                    cx,
                );
            })
        };
        this._move_sub = Some(moves);
        if this.launch.shipping {
            crate::screens::settings_host::mark_shipping_window(window, cx);
            this.keep_bounds(window, cx);
            // Tests and fixtures do not ask the OS about its input.
            this.poll_presence(crate::screens::voice::wid(window), cx);
        }
        #[cfg(feature = "automation")]
        if let Some(fixture) = this.launch.fixture.clone() {
            // Task 36b: the web shoots its references with reduced motion, so a fixture draws still: no entrance, full bars.
            cx.set_reduce_motion(true);
            // Task 19b: a fixture draws at its own density (`"density"`), regular when it names none.
            crate::density::set(
                window,
                crate::fixture::appearance::density_of(&fixture.spec),
                cx,
            );
            // The window's pictures (wire 9): a fixture's people and servers with an `avatar` or an `icon` draw them.
            crate::fixture::avatars::serve(
                &Arc::new(fixture.state.clone()),
                window.window_handle().window_id(),
                cx,
            );
            // Wire 10: its servers' custom emoji draw their pictures, and a draft's links get the world's cards.
            cx.set_global(crate::fixture::factors::account_host(&fixture.spec.name));
            crate::fixture::emoji::serve(&fixture, window.window_handle().window_id(), cx);
            crate::fixture::members::hold(&fixture.spec, cx);
            crate::fixture::messages::serve(&fixture.spec.world);
            crate::fixture::host_reports::serve(&fixture.spec.world, &fixture.state);
            // The route decides the screen (`fixture::screen_of`): the fixture loader already refused any route the app
            // cannot draw, so this match is exhaustive over what it can.
            match fixture.screen {
                crate::fixture::FixtureScreen::Shell { channel } => {
                    let clock = Clock::Fixed {
                        now: fixture.now,
                        utc: true,
                    };
                    let state = Arc::new(fixture.state);
                    // A fixture has no client and so no state loop: its dock and stage player read the feed seeded here.
                    crate::screens::bot_admin::player::seed_fixture_feed(
                        window.window_handle().window_id(),
                        &state,
                        clock,
                        cx,
                    );
                    let shell = cx.new(|cx| {
                        ShellView::new(state, None, Some(channel), clock, window, cx)
                            .with_controls(crate::automation::fixture_window_controls())
                    });
                    this.attach_shell(&shell, window, cx);
                    this.focus_shell(&shell, window, cx);
                    this.screen = Screen::Shell(shell);
                }
                crate::fixture::FixtureScreen::ShellHome { community } => {
                    // The server's first text channel, by the list's own order.
                    let channel = crate::screens::channel_list::ordered(&fixture.state, community)
                        .into_iter()
                        .find(|c| c.is_text())
                        .map(|c| c.id);
                    let clock = Clock::Fixed {
                        now: fixture.now,
                        utc: true,
                    };
                    let shell = cx.new(|cx| {
                        ShellView::new(Arc::new(fixture.state), None, channel, clock, window, cx)
                    });
                    this.attach_shell(&shell, window, cx);
                    this.focus_shell(&shell, window, cx);
                    this.screen = Screen::Shell(shell);
                }
                crate::fixture::FixtureScreen::ShellDm { dm } => {
                    let clock = Clock::Fixed {
                        now: fixture.now,
                        utc: true,
                    };
                    let shell = cx.new(|cx| {
                        let mut shell =
                            ShellView::new(Arc::new(fixture.state), None, None, clock, window, cx);
                        shell.navigate(crate::router::Route::Dm(dm), cx);
                        shell
                    });
                    this.attach_shell(&shell, window, cx);
                    this.focus_shell(&shell, window, cx);
                    this.screen = Screen::Shell(shell);
                }
                crate::fixture::FixtureScreen::ShellDms => {
                    let clock = Clock::Fixed {
                        now: fixture.now,
                        utc: true,
                    };
                    let shell = cx.new(|cx| {
                        let mut shell =
                            ShellView::new(Arc::new(fixture.state), None, None, clock, window, cx);
                        shell.navigate(crate::router::Route::Dms, cx);
                        shell
                    });
                    this.attach_shell(&shell, window, cx);
                    this.focus_shell(&shell, window, cx);
                    this.screen = Screen::Shell(shell);
                }
                crate::fixture::FixtureScreen::ShellActivity => {
                    let clock = Clock::Fixed {
                        now: fixture.now,
                        utc: true,
                    };
                    let shell = cx.new(|cx| {
                        let mut shell =
                            ShellView::new(Arc::new(fixture.state), None, None, clock, window, cx);
                        shell.navigate(crate::router::Route::Activity, cx);
                        shell
                    });
                    this.attach_shell(&shell, window, cx);
                    this.focus_shell(&shell, window, cx);
                    this.screen = Screen::Shell(shell);
                }
                crate::fixture::FixtureScreen::Boot(phase) => {
                    use dilla_client::testing::spec::Phase;
                    this.screen = Screen::FixtureBoot(match phase {
                        Phase::StoreLost => ClientError::Store(
                            "the database key is missing from the keychain".into(),
                        ),
                        Phase::AccountDeleted => ClientError::AccountDeleted {
                            username: dilla_client::ScreenName(
                                fixture.state.account.username.clone(),
                            ),
                        },
                        _ => ClientError::Revoked,
                    });
                }
                crate::fixture::FixtureScreen::Welcome(start) => {
                    this.show_pre_account(start, &fixture, window, cx)
                }
                crate::fixture::FixtureScreen::Home => {
                    // `/`: the first server's first text channel (App.tsx), or, in no server, the empty view.
                    let channel = fixture.state.communities.first().and_then(|c| {
                        crate::screens::channel_list::ordered(&fixture.state, c.id)
                            .into_iter()
                            .find(|c| c.is_text())
                            .map(|c| c.id)
                    });
                    let clock = Clock::Fixed {
                        now: fixture.now,
                        utc: true,
                    };
                    let shell = cx.new(|cx| {
                        ShellView::new(Arc::new(fixture.state), None, channel, clock, window, cx)
                    });
                    this.attach_shell(&shell, window, cx);
                    this.focus_shell(&shell, window, cx);
                    this.screen = Screen::Shell(shell);
                }
                crate::fixture::FixtureScreen::Settings { section } => {
                    #[cfg(feature = "test-hooks")]
                    if let Some(settings) = &fixture.spec.settings {
                        crate::fixture::settings::hold(
                            settings,
                            window.window_handle().window_id(),
                            cx,
                        );
                    }
                    let ctx = SlotCx {
                        state: Arc::new(fixture.state),
                        clock: Clock::Fixed {
                            now: fixture.now,
                            utc: true,
                        },
                        ..SlotCx::default()
                    };
                    this.show_settings(section, ctx, window, cx);
                }
                crate::fixture::FixtureScreen::ServerSettings { community, section } => {
                    let clock = Clock::Fixed {
                        now: fixture.now,
                        utc: true,
                    };
                    let view = cx.new(|cx| {
                        crate::screens::server_settings::ServerSettingsView::new(
                            community,
                            Arc::new(fixture.state),
                            None,
                            clock,
                            section,
                            window,
                            cx,
                        )
                    });
                    this.screen = Screen::ServerSettings {
                        view,
                        behind: None,
                        _subscription: None,
                    };
                }
            }
            return this;
        }
        if let Some(client) = this.launch.handoff.take() {
            this.after_signup = std::mem::take(&mut this.launch.after_signup);
            this.signup_codes = this.launch.signup_codes.take();
            this.factor_done = std::mem::take(&mut this.launch.factor_done);
            // Task 26: the factor area follows the client into the workspace window.
            crate::screens::factor::register_window_client(&client, window, cx);
            // A client that still owes its factor shows the factor step first, as `started` does: for a new account
            // that is the sign-up's step 4 (`after_signup` is kept for it, and the shell after it finishes the join).
            // A factor the forced screen just set up is not owed: the client's read of it may still be out.
            if client.state().borrow().account.phase == AccountPhase::FactorSetup
                && !this.factor_done
            {
                this.show_factor(client, window, cx);
            } else {
                this.show_shell(client, window, cx);
            }
            return this;
        }
        let existing = this
            .launch
            .root
            .as_deref()
            .filter(|_| this.launch.resume)
            .and_then(|root| Instances::load(root).ok())
            .and_then(|list| match this.launch.instance {
                // An instance window runs its own instance (Task 27).
                Some(id) => list.get(id).cloned(),
                None => list.list().first().cloned(),
            });
        match existing {
            Some(cfg) => this.start_client(cfg, window, cx),
            // A device with no account opens on the sign-up, as the web's /welcome does; its link leads to sign-in.
            None => {
                let invite = this.launch.invite.clone();
                this.show_signup(invite, window, cx);
            }
        }
        this
    }

    /// The invite code this window was opened with, until the welcome and join flow takes it.
    pub fn pending_invite(&self) -> Option<&str> {
        self.launch.invite.as_deref()
    }

    /// The instance this window runs, once it has one.
    pub fn instance(&self) -> Option<InstanceId> {
        self.instance
    }

    /// The sign-up (Task 25), with the invite this window was opened with (Task 27's `Launch.invite`) in step 1.
    fn show_signup(&mut self, invite: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (root, keychain) = (self.launch.root.clone(), self.launch.keychain.clone());
        let own = self.launch.instance;
        let view = cx.new(|cx| SignupView::new(root, own, keychain, invite, window, cx));
        self._subscriptions = vec![
            cx.subscribe_in(&view, window, |this, _, done: &SignedUp, window, cx| {
                this.after_signup = true;
                this.start_client(done.cfg.clone(), window, cx);
            }),
            cx.subscribe_in(&view, window, |this, _, _: &WantsSignIn, window, cx| {
                this.show_sign_in(None, window, cx);
            }),
        ];
        self.screen = Screen::Signup(view);
        self.fit_window(window, cx);
        cx.notify();
    }

    /// Automation: a `signed_out` fixture's screen (`fixture::pre_account`). `/welcome` is the sign-up's first step, as on
    /// the web (its invite in the field, its `signin` notice as the banner); a later step starts where the instance's
    /// answers left the web's, fed offline through the views' own handlers.
    #[cfg(feature = "automation")]
    fn show_pre_account(
        &mut self,
        start: crate::fixture::pre_account::PreAccount,
        fixture: &crate::fixture::Fixture,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::fixture::pre_account::{self as pa, PreAccount};
        use crate::screens::onboarding::signup::Step;
        let (invite, notice) = match &fixture.route {
            crate::router::Route::Welcome { invite, signin } => (invite.clone(), *signin),
            _ => (None, None),
        };
        let pin = dilla_client::seams::InstanceConfig {
            id: dilla_client::seams::InstanceId(0),
            server: url::Url::parse(&format!("https://{}", pa::INSTANCE_NAME)).expect("a url"),
            data_dir: std::path::PathBuf::new(),
        };
        let info = || dilla_client::features::signup::InstanceInfo {
            id: [0; 16],
            name: pa::INSTANCE_NAME.to_owned(),
            registration_mode: dilla_client::features::signup::RegistrationMode::InviteOnly,
            password_signup: true,
            totp: true,
            passkeys: false,
            external_sender: [0; 32],
        };
        let doc = || dilla_client::features::factors::InstanceDoc {
            name: pa::INSTANCE_NAME.to_owned(),
            passkeys: false,
            oidc: false,
        };
        match start {
            PreAccount::SignUp | PreAccount::SignUpIdentity | PreAccount::SignUpKeys => {
                self.show_signup(invite, window, cx);
                let Screen::Signup(view) = &self.screen else {
                    return;
                };
                view.update(cx, |v, cx| v.set_notice(notice, cx));
                let step = match start {
                    PreAccount::SignUpIdentity => Some((Step::Identity, None)),
                    PreAccount::SignUpKeys => Some((
                        Step::Keys,
                        dilla_client::features::signup::RecoveryKey::for_fixture(
                            &"0123456789ABCDEFGHJKMNPQRSTVWXYZ".repeat(2)[..52],
                        ),
                    )),
                    _ => None,
                };
                if let Some((step, key)) = step {
                    view.update(cx, |v, cx| v.fixture_at(step, info(), key, window, cx));
                }
            }
            PreAccount::SignUpDone | PreAccount::SignUpRestoring => {
                let codes = dilla_client::features::factors::BackupCodes(zeroize::Zeroizing::new(
                    (0..pa::BACKUP_CODES)
                        .map(|i| format!("{:04}-{:04}", i * 1111 % 10000, i * 7))
                        .collect(),
                ));
                let result = SignupResult {
                    community: None,
                    join_error: None,
                    invite: None,
                };
                let restoring = start == PreAccount::SignUpRestoring;
                let view = cx.new(|cx| {
                    let mut done = DoneView::new(result, Some(codes), window, cx);
                    if restoring {
                        let state = dilla_client::state::AppState {
                            restore: dilla_client::state::restore::RestoreState::Running {
                                done: 3,
                                total: 10,
                            },
                            ..Default::default()
                        };
                        done.set_state(&state, cx);
                    }
                    done
                });
                self.screen = Screen::Done(view);
                cx.notify();
            }
            PreAccount::SignIn | PreAccount::SignInFactor | PreAccount::SignInError => {
                self.show_sign_in(None, window, cx);
                let Screen::SignIn(view) = &self.screen else {
                    return;
                };
                let username = pa::username(&fixture.spec);
                let (typed, answer) = match start {
                    PreAccount::SignInFactor => (
                        Some(username.as_str()),
                        Some(Ok(dilla_client::signin::Owed::Code)),
                    ),
                    PreAccount::SignInError => (
                        Some(username.as_str()),
                        Some(Err(dilla_client::signin::SignInError::LoginFailed)),
                    ),
                    _ => (None, None),
                };
                view.update(cx, |v, cx| {
                    v.fixture_answer(pin, doc(), typed, answer, window, cx)
                });
            }
            PreAccount::SignInNewPassword => {
                self.show_sign_in(None, window, cx);
                let Screen::SignIn(view) = &self.screen else {
                    return;
                };
                let username = pa::username(&fixture.spec);
                view.update(cx, |v, cx| {
                    v.fixture_answer(pin, doc(), Some(&username), None, window, cx);
                    v.fixture_new_password(window, cx);
                });
            }
            PreAccount::SignInDone => {
                self.show_sign_in(None, window, cx);
                let Screen::SignIn(view) = &self.screen else {
                    return;
                };
                let username = pa::username(&fixture.spec);
                view.update(cx, |v, cx| {
                    v.fixture_done(pin, doc(), &username, window, cx)
                });
            }
            PreAccount::SignUpFactor { app } => {
                // As `show_factor` draws a new account's factor: the sign-up's step 4 in the forced screen, here with
                // no client (`fixture::factors`: the owed slice, and the app step's fictional setup key).
                use crate::fixture::factors;
                use crate::screens::factor::forced::ForcedFactorView;
                use crate::screens::factor::setup::{FactorSetupView, Origin};
                use crate::screens::onboarding::signup::TOTAL;
                let name = fixture.spec.name.clone();
                let username = pa::username(&fixture.spec);
                let origin = Origin::Signup {
                    step: crate::strings::tf(
                        "onboarding.step",
                        &[("n", "4"), ("total", &TOTAL.to_string())],
                    ),
                    progress: (4, TOTAL),
                };
                let setup = cx.new(|cx| {
                    FactorSetupView::fixture(
                        factors::server(),
                        origin,
                        factors::instance_doc(),
                        factors::factors_of(&name, fixture.now),
                        app.then(|| factors::totp_key(&name, &username)).flatten(),
                        window,
                        cx,
                    )
                });
                if name == "onboarding/factor-password" {
                    setup.update(cx, |s, cx| s.wants_password(window, cx));
                }
                let view = cx.new(|cx| ForcedFactorView::fixture(setup, window, cx));
                self.screen = Screen::Factor(view);
                cx.notify();
            }
        }
    }

    /// The sign-up's done step, once the new account is ready and the invite's server joined (Task 25).
    fn show_done(
        &mut self,
        client: Rc<Client>,
        result: SignupResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let first = client.state().borrow().clone();
        let codes = self.signup_codes.take();
        let view = cx.new(|cx| {
            let mut done = DoneView::new(result, codes, window, cx);
            done.set_state(&first, cx);
            done
        });
        let weak = view.downgrade();
        let mut states = client.state();
        cx.spawn(async move |_, cx| {
            while states.changed().await.is_ok() {
                let next = states.borrow_and_update().clone();
                if weak
                    .update(cx, |done, cx| done.set_state(&next, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        self._subscriptions =
            vec![
                cx.subscribe_in(&view, window, |this, _, open: &OpenDilla, window, cx| {
                    if let Some(shell) = this.shell.clone() {
                        if let Some(community) = open.result.community {
                            shell.update(cx, |s, cx| s.pick_community(community, cx));
                        }
                        this.screen = Screen::Shell(shell);
                        // A join refused after the factor is offered again, with its invite and why (App.tsx).
                        crate::screens::create::offer_refused_join(window, &open.result, cx);
                        cx.notify();
                    }
                }),
            ];
        self.screen = Screen::Done(view);
        cx.notify();
    }

    /// The live route `Route::Settings(section)` or `Route::HostSettings(section)`: the user settings host over the current
    /// screen, or, when settings already shows, a switch of its section (Task 1b). Any other route is the shell's (Task 8,
    /// who owns history).
    pub fn open_route(&mut self, route: &Route, window: &mut Window, cx: &mut Context<Self>) {
        self.open_route_at(route, None, window, cx);
    }

    /// [`AppView::open_route`] at an anchor (`Route::parse_with_anchor`, ruling R6: `/settings/sync` is Devices & sync at
    /// its Sync group): once the section shows, the anchor's row or group is brought into view and focused, and ringed
    /// unless motion is reduced (plan 2026-12-17 Task 6, the path a search result takes).
    pub fn open_route_at(
        &mut self,
        route: &Route,
        anchor: Option<&'static str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The section a route names, at the anchor: `dest` when the route has no anchor (or names another server, whose
        // settings open on their own: then the anchor is asked for here, and the section it is in picks it up).
        let at = |section: SectionId,
                  dest: Dest,
                  same: bool,
                  window: &mut Window,
                  cx: &mut gpui::App| match anchor {
            Some(a) if same => Dest::Anchor(section, a),
            Some(a) => {
                crate::screens::settings_reveal::request(window.window_handle(), a, cx);
                dest
            }
            None => dest,
        };
        // A settings route while a server's settings show goes through their guard (plan 2026-12-17 Task 5): its own
        // sections switch in place, the person's own open the user settings, another server's its settings.
        if let Screen::ServerSettings { view, .. } = &self.screen {
            let view = view.clone();
            let here = view.read(cx).community();
            let dest = match route {
                Route::Settings(_) | Route::HostSettings(_) => {
                    own_section(route).map(|s| at(s, Dest::Section(s), true, window, cx))
                }
                // The route names its server: another server's section is kept (review finding 4).
                Route::ServerSettings { community, section } => Some(match section {
                    Some(s) => at(
                        SectionId::Server(*s),
                        Dest::ServerSection(*community, *s),
                        *community == here,
                        window,
                        cx,
                    ),
                    None => Dest::Server(*community),
                }),
                _ => None,
            };
            if let Some(dest) = dest {
                view.update(cx, |v, cx| v.request(dest, cx));
            }
            return;
        }
        if let Route::ServerSettings { community, section } = route {
            // Over the user settings the route goes through their guard, which hands it on to the app.
            if let Screen::Settings { host, .. } = &self.screen {
                let host = host.clone();
                let open = host.read(cx).open_server();
                // The route's own server, not the one the settings were opened over (review finding 4).
                let dest = match section {
                    Some(s) => at(
                        SectionId::Server(*s),
                        Dest::ServerSection(*community, *s),
                        open == Some(*community),
                        window,
                        cx,
                    ),
                    None => Dest::Server(*community),
                };
                host.update(cx, |host, cx| host.request(dest, cx));
                return;
            }
            if let Some(a) = anchor {
                crate::screens::settings_reveal::request(window.window_handle(), a, cx);
            }
            return self.show_server_settings(*community, *section, window, cx);
        }
        let Some(section) = own_section(route) else {
            return;
        };
        if let Screen::Settings { host, .. } = &self.screen {
            let host = host.clone();
            let dest = at(section, Dest::Section(section), true, window, cx);
            host.update(cx, |host, cx| host.request(dest, cx));
            return;
        }
        if let Some(a) = anchor {
            crate::screens::settings_reveal::request(window.window_handle(), a, cx);
        }
        // Over the shell, the host's sections draw with the shell's view (its state and client; Task 1b's merge item).
        let ctx = self
            .shell
            .as_ref()
            .map(|s| s.read(cx).slot_cx())
            .unwrap_or_default();
        self.show_settings(section, ctx, window, cx);
    }

    /// Integration 3 (Task 15): a server's settings over the shell, in Task 15's `ServerSettingsView` (THE server
    /// settings host: its own sections, Task 14's and Task 21's through the slots), with the shell's state and client.
    /// Close takes the shell back; a person's own section in its nav opens the user settings host over the shell.
    fn show_server_settings(
        &mut self,
        community: dilla_client::state::CommunityId,
        section: Option<crate::router::ServerSection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use crate::screens::server_settings::{ServerSettingsView, SettingsEvent as ServerEvent};
        let Some(shell) = self.shell.clone() else {
            return;
        };
        // One settings screen at a time: over the shell, never over another settings screen.
        if !matches!(self.screen, Screen::Shell(_)) {
            return;
        }
        let ctx = shell.read(cx).slot_cx();
        let view = cx.new(|cx| {
            ServerSettingsView::new(
                community,
                ctx.state.clone(),
                ctx.client.clone(),
                ctx.clock,
                section,
                window,
                cx,
            )
        });
        // A row asked for before these settings were built (a search result or a route into this server's section from
        // the shell, the user settings or another server's settings): building the view reset the section's open
        // groups, so the section prepares for the row now (the Roles editor opens the group that holds it).
        let wid = window.window_handle().window_id();
        if let (Some(s), Some(anchor)) =
            (section, crate::screens::settings_reveal::pending(wid, cx))
        {
            crate::screens::settings_host::prepare_anchor(SectionId::Server(s), anchor, wid, cx);
        }
        let subscription =
            cx.subscribe_in(&view, window, |this, view, e: &ServerEvent, window, cx| {
                match e {
                    ServerEvent::Announce(message) => {
                        dilla_desktop_ui::components::toast::show_toast_in(
                            Some(window.window_handle().window_id()),
                            message.clone(),
                            cx,
                        );
                        return;
                    }
                    ServerEvent::AnnounceError(message) => {
                        dilla_desktop_ui::components::toast::show_error_toast_in(
                            Some(window.window_handle().window_id()),
                            message.clone(),
                            cx,
                        );
                        return;
                    }
                    ServerEvent::Close | ServerEvent::OpenUser(_) | ServerEvent::Navigate(_) => {}
                }
                if let Screen::ServerSettings {
                    behind: Some(behind),
                    ..
                } = std::mem::replace(&mut this.screen, Screen::Starting)
                {
                    this.screen = *behind;
                }
                if let Screen::Shell(shell) = &this.screen {
                    let shell = shell.clone();
                    this.focus_shell(&shell, window, cx);
                }
                match e {
                    ServerEvent::OpenUser(section) => {
                        // The user settings replace the server's: no entrance (SettingsFrame.css:6).
                        dilla_desktop_ui::components::settings::frame::mark_handoff(window, cx);
                        this.open_route(&Route::Settings(Some(*section)), window, cx);
                    }
                    ServerEvent::Navigate(
                        route @ (Route::ServerSettings { .. } | Route::HostSettings(_)),
                    ) => {
                        dilla_desktop_ui::components::settings::frame::mark_handoff(window, cx);
                        this.open_route(route, window, cx);
                    }
                    // Return to call: the shell goes to the call.
                    ServerEvent::Navigate(route) => this.shell_to(route, cx),
                    _ => {}
                }
                this.focus_side(view.read(cx).left_by_switch(), window, cx);
                cx.notify();
            });
        let focus = gpui::Focusable::focus_handle(view.read(cx), cx);
        let behind = std::mem::replace(&mut self.screen, Screen::Starting);
        self.screen = Screen::ServerSettings {
            view,
            behind: Some(Box::new(behind)),
            _subscription: Some(subscription),
        };
        // The settings take the keyboard from their first frame (review M8).
        window.focus(&focus, cx);
        cx.notify();
    }

    /// The switch opened the settings on show: the keyboard goes to the chosen side's tab, where it would be had one view
    /// drawn both (keyboard board, "Whose settings").
    fn focus_side(&self, by_switch: bool, window: &gpui::Window, cx: &mut Context<Self>) {
        if by_switch
            && matches!(
                self.screen,
                Screen::Settings { .. } | Screen::ServerSettings { .. }
            )
        {
            dilla_desktop_ui::components::settings::nav::focus_chosen_side(window, cx);
        }
    }

    /// The route the app shows while settings is open (the host's section, live, so a section switch is reflected);
    /// `None` otherwise: the shell's route is Task 8's.
    pub fn settings_route(&self, cx: &gpui::App) -> Option<Route> {
        match &self.screen {
            Screen::Settings { host, .. } => settings_host::route_of(host.read(cx).shown()),
            _ => None,
        }
    }

    fn show_settings(
        &mut self,
        section: SectionId,
        ctx: SlotCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let own = match section {
            SectionId::User(s) => Some(s),
            _ => None,
        };
        let host = settings_host::open(own, None, ctx, cx);
        // The Host side opens from You, as the switch does it: for somebody who does not run the host, You stays.
        if own.is_none() {
            host.update(cx, |h, cx| h.request(Dest::Section(section), cx));
        }
        // A section switch is the host's own; any other route it emits is Close, which takes `behind` back.
        let subscription = cx.subscribe_in(
            &host,
            window,
            |this, host, SettingsEvent::Navigate(route), window, cx| {
                if matches!(route, Route::Settings(_) | Route::HostSettings(_)) {
                    cx.notify();
                    return;
                }
                if let Screen::Settings { behind, .. } =
                    std::mem::replace(&mut this.screen, Screen::Starting)
                {
                    this.screen = *behind;
                }
                // The shell the settings were opened over takes the keyboard back.
                if let Screen::Shell(shell) = &this.screen {
                    let shell = shell.clone();
                    this.focus_shell(&shell, window, cx);
                }
                // The switch's server opens that server's settings over the shell.
                if matches!(route, Route::ServerSettings { .. }) {
                    // The server settings replace the user's: no entrance (SettingsFrame.css:6).
                    dilla_desktop_ui::components::settings::frame::mark_handoff(window, cx);
                    this.open_route(route, window, cx);
                    this.focus_side(host.read(cx).left_by_switch(), window, cx);
                } else if matches!(route, Route::Channel { .. } | Route::Dm(_)) {
                    // Return to call: the shell goes to the call (Close brings back the screen behind, as it was). Or to a
                    // message.
                    this.shell_to(route, cx);
                    if let Some(at) = host.update(cx, |h, _| h.take_message()) {
                        this.shell_at(at, window, cx);
                    }
                }
                cx.notify();
            },
        );
        let focus = gpui::Focusable::focus_handle(host.read(cx), cx);
        let behind = std::mem::replace(&mut self.screen, Screen::Starting);
        if let Screen::Shell(shell) = &behind {
            let over = shell.read(cx).community();
            host.update(cx, |h, _| h.set_opened_over(over));
        }
        self.screen = Screen::Settings {
            host,
            behind: Box::new(behind),
            _subscription: subscription,
        };
        // The host holds the keyboard from its first frame (Tab walks its nav and its section).
        window.focus(&focus, cx);
        cx.notify();
    }

    fn show_sign_in(&mut self, error: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        // A sign-up that was given up is over: who signs in here has an account, and owes a factor as such.
        self.after_signup = false;
        self.signup_codes = None;
        let (root, keychain) = (self.launch.root.clone(), self.launch.keychain.clone());
        // An instance window's sign-in is pinned to its instance (Task 27, Task 26's `pin`): it signs in nowhere else.
        let pin = self.launch.instance.and_then(|id| {
            root.as_deref()
                .and_then(|r| Instances::load(r).ok())
                .and_then(|list| list.get(id).cloned())
        });
        let view = cx.new(|cx| SignInView::new(root, keychain, pin, error, window, cx));
        self._subscriptions = vec![
            cx.subscribe_in(
                &view,
                window,
                |this, _, SignedIn(cfg): &SignedIn, window, cx| {
                    this.start_client(cfg.clone(), window, cx);
                },
            ),
            // "Create an account instead": the sign-up (Task 25), with the window's invite.
            cx.subscribe_in(&view, window, |this, _, _: &CreateInstead, window, cx| {
                let invite = this.launch.invite.clone();
                this.show_signup(invite, window, cx);
            }),
        ];
        self.screen = Screen::SignIn(view);
        self.fit_window(window, cx);
        cx.notify();
    }

    fn start_client(&mut self, cfg: InstanceConfig, window: &mut Window, cx: &mut Context<Self>) {
        // An instance window runs its own instance only: a sign-in that ended on another one (the sign-in view takes
        // any server address) is refused here, so this window never starts, or holds, a different instance (Task 27).
        if self.launch.instance.is_some_and(|pinned| pinned != cfg.id) {
            let wrong = crate::screens::instances::copy::ERROR_WRONG_INSTANCE;
            return self.show_sign_in(Some(wrong.into()), window, cx);
        }
        // Re-review round 2, C: a Sign out's wipe of this instance still waits for its old client (whose store is
        // open): no start of it, the auto-start of a reopened window included. The sign-in says why, until the wipe
        // ends.
        if crate::windows::wipe_pending(cx, cfg.id) {
            return self.wait_for_wipe(cfg.id, window, cx);
        }
        // The client that ended here is still letting go of its store: two never run on one.
        if let Some(probe) = crate::windows::open_store_of(cx, cfg.id) {
            return self.wait_for_store(probe, cfg, window, cx);
        }
        // A wipe that waits for an older client of this instance deletes nothing once it starts again (re-review C).
        crate::windows::note_start(cx, cfg.id);
        self.instance = Some(cfg.id);
        // A window opened again on an instance whose client kept running shows that client (windows.rs).
        if let Some(client) = crate::windows::running_client(cx, cfg.id) {
            return self.started(cfg, Ok(client), window, cx);
        }
        self.screen = Screen::Starting;
        self.fit_window(window, cx);
        cx.notify();
        // Another window's start of this instance is running: wait for it instead of starting a second client.
        let crate::windows::Starting::Go(token) = crate::windows::mark_starting(cx, cfg.id) else {
            let id = cfg.id;
            cx.spawn_in(window, async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(100))
                        .await;
                    let done = this.update_in(cx, |this, window, cx| {
                        let over = !crate::windows::is_starting(cx, id);
                        if over {
                            this.start_client(cfg.clone(), window, cx);
                        }
                        over
                    });
                    if done.unwrap_or(true) {
                        break;
                    }
                }
            })
            .detach();
            return;
        };
        // The instance's played-video directory is wiped at open, and remembered for the wipe at quit (Task 12). Only
        // the window that starts the client wipes: a second window on a live instance (above) must not, while its
        // player may hold a file there.
        crate::screens::attachments::ui::instance_opened(&cfg.data_dir, cx);
        let retry = cfg.clone();
        let keychain = self.launch.keychain.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        std::thread::Builder::new()
            .name("dilla-client-start".into())
            .spawn(move || {
                let _ = tx.send(Client::start(cfg, keychain));
            })
            .expect("a thread starts");
        cx.spawn_in(window, async move |this, cx| {
            // Held until this start ends, or the window goes (a released instance waits on it).
            let _token = token;
            let result = rx
                .await
                .unwrap_or_else(|_| Err(ClientError::Runtime("the start thread ended".into())));
            let _ = this.update_in(cx, |this, window, cx| {
                this.started(retry, result.map(Rc::new), window, cx);
            });
        })
        .detach();
    }

    fn started(
        &mut self,
        cfg: InstanceConfig,
        result: Result<Rc<Client>, ClientError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if result.is_err()
            && let Some(id) = self.instance
        {
            crate::windows::finish_starting(cx, id);
        }
        let client = match result {
            // It ended while no window showed it (or before this one could).
            Ok(client) if let Some(e) = boot::ended(&client.state().borrow()) => {
                if let Some(id) = self.instance {
                    crate::windows::finish_starting(cx, id);
                }
                return self.client_ended(client, e, window, cx);
            }
            Ok(client) => client,
            // No account on this instance yet: the sign-up, as the web's /welcome (Task 25); an invite this window
            // was opened with names this instance, so step 1 gets its link.
            Err(ClientError::NoIdentity) => {
                let invite = self.launch.invite.clone().map(|code| {
                    cfg.server
                        .join(&format!("i/{code}"))
                        .map_or(code, |u| u.to_string())
                });
                return self.show_signup(invite, window, cx);
            }
            // A factor owed is the sign-in's to answer; a device the instance no longer accepts (the web's
            // `enterRevoked`) and a key lost from the keychain (an interrupted removal, a reset keychain; the web's
            // `store-lost`) get their splash and its reset (Package 10d); any other failed start is a splash with its
            // stable code (Task 24: `boot::classify`).
            // Task 26 (Task 2's note): with the start's error in the sign-in screen's words.
            Err(e) if boot::classify(&e) == boot::StartFailure::SignIn => {
                let copy = crate::screens::factor::start_error_copy(&e);
                return self.show_sign_in(Some(copy), window, cx);
            }
            Err(e) => {
                // The splash and the log show the stable code only (the macOS UI check's E_STORE); the cause's text may
                // carry a path.
                log::error!("dilla-desktop: the start failed ({})", boot::fatal_code(&e));
                return self.show_failure(e, cfg, window, cx);
            }
        };
        self.unsent_messages = None;
        // The registry keeps the client: closing the window does not stop it (Task 27).
        if let Some(id) = self.instance {
            crate::windows::keep_client(cx, id, client.clone());
        }
        // At launch the window is often active before its client runs, when there was nothing to check (S9).
        if window.is_window_active() {
            self.seasonal_check(cx);
        }
        // The Diagnostics section's instance fact and the connecting line's node: the server's host.
        if let Some(host) = cfg.server.host_str() {
            client.diagnostics().set_instance_name(host);
        }
        // Task 26: the factor area knows this window's client and its instance (the system-browser ceremony, step-up,
        // Forget this device).
        crate::screens::factor::register_window_client(&client, window, cx);
        if client.state().borrow().account.phase == dilla_client::state::AccountPhase::FactorSetup {
            return self.show_factor(client, window, cx);
        }
        if self.launch.shipping && self.screen.mode().is_compact() {
            return self.open_workspace(client, window, cx);
        }
        self.show_shell(client, window, cx);
    }

    /// The splash that says why no client runs on `cfg`.
    fn show_failure(
        &mut self,
        error: ClientError,
        cfg: InstanceConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.boot_confirming = false;
        self.boot_note = self.forget_note.take();
        // Forget this device deletes what is not sent, so it is offered where that is.
        let forgets = matches!(
            boot::classify(&error),
            boot::StartFailure::Revoked
                | boot::StartFailure::AccountDeleted
                | boot::StartFailure::HostRestored
        );
        self.unsent = forgets
            .then(|| match &self.unsent_messages {
                // Also what the store did not take.
                Some((id, drafts, messages)) if *id == cfg.id => {
                    boot::unsent_text(drafts.all(), messages)
                }
                _ => boot::unsent_text(Drafts::stored(&cfg, self.launch.keychain.as_ref()), &[]),
            })
            .flatten();
        self.unsent_copied = false;
        self.screen = Screen::Fatal(error, cfg);
        self.fit_window(window, cx);
        cx.notify();
    }

    /// The client of `state` is [`over`]. A device that signed itself out and removed itself (Task 16): its store is
    /// wiped (the one release path), then the sign-in. Any other end is said. So is a sign-out whose answer was lost and
    /// that turns out later to be done, if there is unsent text: the person went on writing, and the screen offers it.
    fn show_end(
        &mut self,
        client: Rc<Client>,
        state: &dilla_client::state::AppState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if state.profile.signed_out {
            if state.profile.sign_out_unanswered && self.holds_unsent(&client, state, cx) {
                self.client_ended(client, boot::refused(state), window, cx);
            } else {
                self.signed_out(client, window, cx);
            }
        } else if let Some(e) = boot::ended(state) {
            self.client_ended(client, e, window, cx);
        }
    }

    /// Whether the person wrote something that `client`'s instance does not hold.
    fn holds_unsent(
        &self,
        client: &Client,
        state: &dilla_client::state::AppState,
        cx: &mut Context<Self>,
    ) -> bool {
        let messages = self.unsent_in(state, cx);
        // One of files alone has no text to offer, but it is as unsent.
        !messages.is_empty()
            || !state.messages.sending.is_empty()
            || boot::unsent_text(client.drafts().all(), &messages).is_some()
    }

    /// The messages that wait in `state`. The composer's draft is written too: the views drop one that is not.
    fn unsent_in(
        &self,
        state: &dilla_client::state::AppState,
        cx: &mut Context<Self>,
    ) -> Vec<boot::Unsent> {
        if let Some(shell) = &self.shell {
            shell.update(cx, |shell, cx| shell.flush_draft(cx));
        }
        boot::unsent_messages(state)
    }

    /// The client this window shows ended for good while it ran ([`boot::ended`]): the window shows what its next start
    /// would show, and nothing of the client stays. Nothing on this device is deleted.
    fn client_ended(
        &mut self,
        client: Rc<Client>,
        error: ClientError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cfg = crate::screens::factor::instance_of(&client);
        // A Forget or a Sign out is letting go of it already, and shows its own screens.
        if crate::windows::wipe_pending(cx, cfg.id) {
            return;
        }
        log::error!(
            "dilla-desktop: the client ended ({})",
            boot::fatal_code(&error)
        );
        // Before the views go.
        let messages = self.unsent_in(&client.state().borrow().clone(), cx);
        self.unsent_messages = Some((cfg.id, client.drafts().clone(), messages));
        // Not waited for: the server may never answer. The call's media goes with the views, below.
        drop(crate::screens::voice::leave_call(&client, cx));
        self.release(&client, window, cx);
        client.halt();
        crate::windows::store_closing(cx, cfg.id, client.store_probe());
        drop(client);
        self.show_failure(error, cfg, window, cx);
    }

    /// Starts `cfg` once the store of the client that ended here is closed (`probe`). If something keeps it open, the
    /// splash comes back, whose button tries again.
    fn wait_for_store(
        &mut self,
        probe: dilla_client::StoreProbe,
        cfg: InstanceConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let back = match std::mem::replace(&mut self.screen, Screen::Starting) {
            Screen::Fatal(error, _) => error,
            _ => ClientError::Store("the ended client still holds it".into()),
        };
        self.unsent = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let closed = let_go(cx, || probe.is_closed().then_some(())).await;
            let _ = this.update_in(cx, |this, window, cx| match closed {
                Some(()) => this.start_client(cfg, window, cx),
                None => this.show_failure(back, cfg, window, cx),
            });
        })
        .detach();
    }

    /// The workspace has its own minimum size, which a window keeps from the day it opens: the compact window hands the
    /// running client to a new window in the workspace shape and closes.
    fn open_workspace(&mut self, client: Rc<Client>, window: &mut Window, cx: &mut Context<Self>) {
        let mut launch = self.launch.clone();
        launch.handoff = Some(client.clone());
        launch.after_signup = self.after_signup;
        launch.factor_done = self.factor_done;
        // The codes ride in the launch; this window keeps a handle on the same holder, so a window that does not open
        // (the launch dropped with it) hands them back instead of losing them.
        let codes = SignupCodes::new(self.signup_codes.take());
        launch.signup_codes = codes.clone();
        match crate::open_window_in(cx, launch, WindowMode::Workspace) {
            Ok(handle) => {
                // The instance's window is the workspace window from now on (Task 27's registry).
                if let Some(id) = self.instance {
                    crate::windows::moved_window(cx, id, handle);
                }
                // The automation session follows the client into the new window, as a person's eyes do.
                #[cfg(feature = "automation")]
                crate::automation::handed_over(window.window_handle(), handle.into());
                window.remove_window();
            }
            // The workspace window did not open: this one takes its place, in its shape. A sign-in here would throw away
            // the backup codes of a new account, which nobody has seen yet, and its join.
            Err(_) => {
                log::error!("dilla-desktop: the workspace window did not open (E_WINDOW)");
                self.signup_codes = codes.take();
                let shape = window_shape(WindowMode::Workspace, None, crate::work_area_height(cx));
                window.resize(gpui::size(
                    gpui::Pixels::from(shape.width),
                    gpui::Pixels::from(shape.height),
                ));
                crate::native::window_buttons::apply(window, WindowMode::Workspace);
                self.show_shell(client, window, cx);
            }
        }
    }

    /// Task 26: the forced-factor screen; it goes on to the shell once the factor is set, or forgets the device.
    fn show_factor(&mut self, client: Rc<Client>, window: &mut Window, cx: &mut Context<Self>) {
        use crate::screens::factor::forced::{ForcedEvent, ForcedFactorView};
        use crate::screens::factor::setup::Origin;
        let mut states = client.state();
        let first = states.borrow_and_update().clone();
        if over(&first) {
            return self.show_end(client, &first, window, cx);
        }
        let cfg = crate::screens::factor::instance_of(&client);
        // A new account's factor is the sign-up's step 4 (Task 25: its step line, dots and codes); any other owed factor
        // is the forced screen.
        let origin = if self.after_signup {
            use crate::screens::onboarding::signup::TOTAL;
            Origin::Signup {
                step: crate::strings::tf(
                    "onboarding.step",
                    &[("n", "4"), ("total", &TOTAL.to_string())],
                ),
                progress: (4, TOTAL),
            }
        } else {
            Origin::Required
        };
        let view = cx.new(|cx| {
            ForcedFactorView::new(client.clone(), cfg.server.clone(), origin, window, cx)
        });
        let held = client.clone();
        self._subscriptions = vec![cx.subscribe_in(
            &view,
            window,
            move |this, view, e: &ForcedEvent, window, cx| match e {
                ForcedEvent::Completed => {
                    // The sign-up's backup codes go on to its done step (Onboarding.tsx `finishFactor`).
                    if let Some(codes) = view.update(cx, |v, _| v.take_codes()) {
                        this.signup_codes = Some(codes);
                    }
                    this.factor_done = true;
                    let client = held.clone();
                    if this.launch.shipping && this.screen.mode().is_compact() {
                        this.open_workspace(client, window, cx);
                    } else {
                        this.show_shell(client, window, cx);
                    }
                }
                ForcedEvent::Forget => this.forget(held.clone(), cfg.clone(), window, cx),
            },
        )];
        if let Some(note) = self.forget_note.take() {
            view.update(cx, |v, cx| v.forget_failed(note, cx));
        }
        // While it shows, the client's end is said here too. Held weakly, as the shell's loop does.
        let (shown, held) = (view.entity_id(), Rc::downgrade(&client));
        cx.spawn_in(window, async move |this, cx| {
            while states.changed().await.is_ok() {
                let next = states.borrow_and_update().clone();
                let done = this.update_in(cx, |this, window, cx| {
                    let here = matches!(&this.screen, Screen::Factor(v) if v.entity_id() == shown);
                    if here
                        && over(&next)
                        && let Some(client) = held.upgrade()
                    {
                        this.show_end(client, &next, window, cx);
                        return true;
                    }
                    !here
                });
                if done.unwrap_or(true) {
                    break;
                }
            }
        })
        .detach();
        self.screen = Screen::Factor(view);
        self.fit_window(window, cx);
        cx.notify();
    }

    /// Task 26 (ForgetBrowser): the device signs out on the instance and forgets it, then the sign-in. Every view that
    /// held the client is dropped first; the client halts through the shared handle, so a clone left anywhere cannot
    /// keep it running. A refusal is shown on the forced screen's banner, never swallowed.
    fn forget(
        &mut self,
        client: Rc<Client>,
        cfg: InstanceConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.wipe(client, cfg, Wipe::Forget, window, cx);
    }

    /// The one way a client's local data goes (integration 3, step 0 item 1): Forget this device (Task 26: its call
    /// left and its session signed out first), or a device that signed itself out and removed itself (Task 16's Devices
    /// "Sign out", `profile.signed_out`: the server half is done). Both release the client everywhere
    /// ([`AppView::release`]), wait for the last handle, then close the store and wipe it.
    fn wipe(
        &mut self,
        client: Rc<Client>,
        cfg: InstanceConfig,
        how: Wipe,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (root, keychain) = (self.launch.root.clone(), self.launch.keychain.clone());
        // Re-review round 2, C (final review M1: a Forget's too): the wipe is pending from now until it ends: a start of
        // the instance (a sign-in, or a reopened window's auto-start) is refused meanwhile. The pending count, the start
        // count and the decision to delete live on the App, never on this window: the wipe ends, and the count goes
        // down, though the window closed while it waited.
        let generation = crate::windows::wipe_begin(cx, cfg.id);
        let id = cfg.id;
        // A call this device is in is left first (Task 17; review M3: a Sign out too): its media and its self-Remove go
        // before the session and the store do. After a Sign out the engine may already be stopped: the leave then ends
        // with an error, which is fine (the device is gone from the account anyway).
        let left = crate::screens::voice::leave_call(&client, cx);
        cx.spawn_in(window, async move |this, cx| {
            let _ = left.await;
            if how == Wipe::Forget
                && let Err(message) = crate::screens::factor::sign_out(&client).await
            {
                gpui::AsyncApp::update(cx, |cx| crate::windows::wipe_end(cx, id));
                let _ = this.update(cx, |this, cx| this.forget_failed(message, cx));
                return;
            }
            // Every view that held the client goes first; then the last handle stops it and the wipe waits for the
            // store to close.
            let released = this.update_in(cx, |this, window, cx| {
                this.release(&client, window, cx);
                cx.notify();
            });
            // The window went meanwhile (its views with it): every other holder still lets go.
            if released.is_err() {
                gpui::AsyncApp::update(cx, |cx| crate::release::release_client(&client, cx));
            }
            let mut held = Some(client);
            let owned = let_go(cx, || match Rc::try_unwrap(held.take()?) {
                Ok(owned) => Some(owned),
                Err(shared) => {
                    held = Some(shared);
                    None
                }
            })
            .await;
            let owned = match (owned, held) {
                (Some(owned), _) => Ok(owned),
                (None, Some(shared)) => Err(shared),
                (None, None) => unreachable!("the handle is owned or still held"),
            };
            let store = store_not_forgotten;
            // The pending wipe's end, and whether it may still delete: on the App, whether or not the window lives.
            let may_delete = |cx: &gpui::AsyncWindowContext, generation: u64| {
                gpui::AsyncApp::update(cx, |cx| crate::windows::wipe_may_delete(cx, id, generation))
            };
            let wipe_end = |cx: &gpui::AsyncWindowContext| {
                gpui::AsyncApp::update(cx, |cx| crate::windows::wipe_end(cx, id))
            };
            match owned {
                Ok(owned) => {
                    // Defence in depth: a client of the instance that started meanwhile keeps its store.
                    let result = if may_delete(cx, generation) {
                        crate::screens::factor::close_and_wipe(owned, cfg.clone(), root, keychain)
                            .await
                    } else {
                        drop(owned);
                        Err(store())
                    };
                    wipe_end(cx);
                    let _ = this.update_in(cx, |this, window, cx| match result {
                        Ok(()) => this.show_sign_in(None, window, cx),
                        // Never a halted client: it starts again on the forced screen, which says why and can retry
                        // (the sessions are gone, so the retry's sign-out is a 401, which counts as done). A device
                        // that removed itself starts on the sign-in, which says the device is gone. A wipe that took the
                        // key and not the folder starts on the lost key's splash, whose reset ends it without the key.
                        Err(message) => {
                            this.forget_note = Some(message);
                            this.start_client(cfg, window, cx);
                        }
                    });
                }
                // A view still holds the client: it was never stopped, nothing was wiped; back on the forced screen (a
                // device that removed itself: the sign-in, saying the store could not go).
                // A device that removed itself: the sign-in says the store has not gone yet (review M4), and the wipe is
                // tried again whenever the last other holder lets go (every second, for as long as the app runs), then
                // the sign-in's note goes. The halted client sends nothing meanwhile.
                Err(shared) if how == Wipe::SignedOut => {
                    shared.halt();
                    // Re-review C: until this wipe ends (its flag was set when it began), a start of the instance is
                    // refused (its old store is still open), and a start of it after the wipe began means it deletes
                    // nothing. The window may close meanwhile: the wipe goes on without it.
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.show_sign_in(Some(store()), window, cx);
                    });
                    let mut client = shared;
                    let owned = loop {
                        match Rc::try_unwrap(client) {
                            Ok(owned) => break owned,
                            Err(again) => {
                                client = again;
                                cx.background_executor()
                                    .timer(std::time::Duration::from_secs(1))
                                    .await;
                            }
                        }
                    };
                    // Defence in depth: a client of the instance runs, starts or started since this wipe began (a new
                    // session on the same data dir): the old client just goes, nothing is deleted.
                    let result = if may_delete(cx, generation) {
                        crate::screens::factor::close_and_wipe(owned, cfg.clone(), root, keychain)
                            .await
                    } else {
                        drop(owned);
                        Err(store())
                    };
                    wipe_end(cx);
                    let _ = this.update_in(cx, |this, window, cx| {
                        if this.shows_sign_in_screen() {
                            this.show_sign_in(result.err(), window, cx);
                        }
                    });
                }
                Err(shared) => {
                    // The Forget did not go through: nothing was wiped, and the client stays this window's.
                    wipe_end(cx);
                    let _ = this.update_in(cx, |this, window, cx| {
                        crate::screens::factor::register_window_client(&shared, window, cx);
                        if let Some(id) = this.instance {
                            crate::windows::keep_client(cx, id, shared.clone());
                        }
                        this.forget_note = Some(store());
                        shared.reconnect();
                        this.show_factor(shared, window, cx);
                    });
                }
            }
        })
        .detach();
    }

    /// Package 10d (Boot.tsx `forgetBrowser`, `resetDevice`): a device the instance no longer accepts, or whose store's key
    /// is gone, forgets the instance here after its confirmation. No client runs (its start failed, or it ended and its
    /// store is closed: waited for here), so the key, the data dir and the list entry go at once
    /// (`factors::forget_device`, the forced screen's Forget without its sign-out: the account's device list is not
    /// touched). Then the sign-in, where the instance is added again; after a refused
    /// wipe the splash comes back and says why, and its button tries again.
    fn reset_device(&mut self, cfg: InstanceConfig, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.launch.root.clone() else {
            return;
        };
        let keychain = self.launch.keychain.clone();
        self.boot_confirming = false;
        self.unsent = None;
        let before = std::mem::replace(&mut self.screen, Screen::Resetting);
        cx.notify();
        let id = cfg.id;
        let back = move |this: &mut Self, note, window: &mut Window, cx: &mut Context<Self>| {
            if let Screen::Fatal(error, cfg) = before {
                this.forget_note = note;
                this.show_failure(error, cfg, window, cx);
            }
        };
        crate::windows::wipe_begin(cx, id);
        let probe = crate::windows::open_store_of(cx, id);
        cx.spawn_in(window, async move |this, cx| {
            // The client that ended here is still letting go of its store. If something keeps it open, nothing is deleted
            // and the splash comes back, whose button tries again.
            if let Some(probe) = probe
                && let_go(cx, || probe.is_closed().then_some(()))
                    .await
                    .is_none()
            {
                gpui::AsyncApp::update(cx, |cx| crate::windows::wipe_end(cx, id));
                let _ = this.update_in(cx, |this, window, cx| back(this, None, window, cx));
                return;
            }
            let result = cx
                .background_spawn({
                    let cfg = cfg.clone();
                    async move {
                        dilla_client::features::factors::forget_device(
                            &root,
                            &cfg,
                            keychain.as_ref(),
                        )
                    }
                })
                .await;
            gpui::AsyncApp::update(cx, |cx| crate::windows::wipe_end(cx, id));
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(()) => {
                    this.unsent_messages = None;
                    this.show_sign_in(None, window, cx);
                }
                Err(InstanceError::Keychain) => {
                    let kept = crate::strings::t("boot.error.keychain").to_owned();
                    back(this, Some(kept), window, cx);
                }
                Err(_) => back(this, Some(store_not_forgotten()), window, cx),
            });
        })
        .detach();
    }

    /// The unsent text was copied: the button says so for a moment.
    fn note_copied(&mut self, cx: &mut Context<Self>) {
        self.unsent_copied = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |this, cx| {
                this.unsent_copied = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Tests: why the failure splash's Forget or Reset did not go through.
    #[cfg(feature = "test-hooks")]
    pub fn boot_note(&self) -> Option<&str> {
        self.boot_note.as_deref()
    }

    /// Tests: the unsent text the failure splash offers to copy.
    #[cfg(feature = "test-hooks")]
    pub fn unsent(&self) -> Option<&str> {
        self.unsent.as_deref()
    }

    /// Tests: the next shell this window shows waits (blocking this thread, at most 30 s) until its client is ready
    /// before it reads the client's phase: a window slow to draw its shell while the instance answers at once (a loaded
    /// machine), deterministically.
    #[cfg(feature = "test-hooks")]
    pub fn hold_shell_until_ready(&mut self) {
        self.hold_shell = true;
    }

    /// Tests: the failure splash's reset, confirmed (Package 10d).
    #[cfg(feature = "test-hooks")]
    pub fn confirm_boot_reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Fatal(_, cfg) = &self.screen {
            let cfg = cfg.clone();
            self.reset_device(cfg, window, cx);
        }
    }

    /// Tests: the failure splash's boot (what it says), while the window shows it.
    #[cfg(feature = "test-hooks")]
    pub fn failure_boot(&self) -> Option<boot::Boot> {
        match &self.screen {
            Screen::Fatal(e, cfg) => Some(boot::failure_boot(e, &host_name(cfg))),
            _ => None,
        }
    }

    /// Tests (feature `test-hooks`, review M6): the shell's client comes to owe a factor (the forced screen, as
    /// `show_shell`'s state loop shows it), and the person confirms Forget this device there.
    #[cfg(feature = "test-hooks")]
    pub fn forget_from_forced(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self
            .shell
            .as_ref()
            .and_then(|s| s.read(cx).client().cloned())
        else {
            return;
        };
        let cfg = crate::screens::factor::instance_of(&client);
        self.show_factor(client.clone(), window, cx);
        self.forget(client, cfg, window, cx);
    }

    /// Automation: the window shows the sign-in.
    #[cfg(feature = "test-hooks")]
    pub fn shows_sign_in(&self) -> bool {
        matches!(self.screen, Screen::SignIn(_))
    }

    /// Automation: the sign-in's banner (an error or a note), while the window shows the sign-in.
    #[cfg(feature = "test-hooks")]
    pub fn sign_in_banner(&self, cx: &gpui::App) -> Option<String> {
        match &self.screen {
            Screen::SignIn(view) => view.read(cx).banner_text().map(str::to_owned),
            _ => None,
        }
    }

    /// Tests: the failure splash's Reload or Try again.
    #[cfg(feature = "test-hooks")]
    pub fn retry_boot(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Fatal(_, cfg) = &self.screen {
            self.start_client(cfg.clone(), window, cx);
        }
    }

    /// Automation: what the window shows, by name (`settings` while the host is open, whatever is behind it).
    #[cfg(feature = "test-hooks")]
    pub fn screen_name(&self) -> &'static str {
        match &self.screen {
            Screen::Starting => "starting",
            Screen::Fatal(..) => "fatal",
            Screen::Resetting => "resetting",
            #[cfg(feature = "automation")]
            Screen::FixtureBoot(_) => "fatal",
            Screen::SignIn(_) => "sign-in",
            Screen::Signup(_) => "signup",
            Screen::Done(_) => "done",
            Screen::Shell(_) => "shell",
            Screen::Factor(_) => "factor",
            Screen::Settings { .. } => "settings",
            Screen::ServerSettings { .. } => "server-settings",
        }
    }

    /// Automation: the open server settings and whether they sit over a screen that comes back on close.
    #[cfg(feature = "test-hooks")]
    pub fn server_settings(
        &self,
    ) -> Option<(
        Entity<crate::screens::server_settings::ServerSettingsView>,
        bool,
    )> {
        match &self.screen {
            Screen::ServerSettings { view, behind, .. } => Some((view.clone(), behind.is_some())),
            _ => None,
        }
    }

    /// Tests: the shell this window drew last, with its client (Task 28's cross-area tests drive it).
    #[cfg(feature = "test-hooks")]
    pub fn shell(&self) -> Option<Entity<ShellView>> {
        self.shell.clone()
    }

    /// Tests: whether the next owed factor would be shown as a new account's.
    #[cfg(feature = "test-hooks")]
    pub fn is_after_signup(&self) -> bool {
        self.after_signup
    }

    /// Tests: the forced factor screen, while the window shows it.
    #[cfg(feature = "test-hooks")]
    pub fn factor(&self) -> Option<Entity<crate::screens::factor::forced::ForcedFactorView>> {
        match &self.screen {
            Screen::Factor(view) => Some(view.clone()),
            _ => None,
        }
    }

    /// Tests: the sign-up's done step, while the window shows it.
    #[cfg(feature = "test-hooks")]
    pub fn done(&self) -> Option<Entity<DoneView>> {
        match &self.screen {
            Screen::Done(view) => Some(view.clone()),
            _ => None,
        }
    }

    /// Automation: the data root this window works on.
    #[cfg(feature = "test-hooks")]
    pub fn data_root(&self) -> Option<&std::path::Path> {
        self.launch.root.as_deref()
    }

    /// Automation: the open settings host, and how many settings hosts are stacked (one at most).
    #[cfg(feature = "test-hooks")]
    pub fn settings_host(&self) -> Option<(Entity<UserSettingsHost>, usize)> {
        let Screen::Settings { host, behind, .. } = &self.screen else {
            return None;
        };
        let mut depth = 1;
        let mut under: &Screen = behind;
        while let Screen::Settings { behind, .. } = under {
            depth += 1;
            under = behind;
        }
        Some((host.clone(), depth))
    }

    /// Integration 3, step 0 item 1: the window and the app let go of `client` (Forget, sign-out), so the caller's
    /// handle is the last and its store can close: the shell this window kept (a shell shown earlier still held it
    /// behind the forced screen), the screen, the subscriptions, the instance registry's hold (Task 27) and every
    /// app-wide holder ([`crate::release::release_client`]).
    fn release(&mut self, client: &Rc<Client>, window: &Window, cx: &mut Context<Self>) {
        crate::screens::diagnostics::banner::left(window.window_handle().window_id(), cx);
        self.signup_codes = None;
        self.shell = None;
        self.shell_sub = None;
        self.shell_sub_at = None;
        self._subscriptions.clear();
        self.screen = Screen::Starting;
        // An instance window's registry holds the client too (Task 27): it lets go, so the store can close.
        if let Some(id) = self.instance {
            crate::windows::drop_client(cx, id);
        }
        crate::release::release_client(client, cx);
    }

    /// Task 16's Devices "Sign out" landed (`profile.signed_out`): the store goes through the one release path.
    fn signed_out(&mut self, client: Rc<Client>, window: &mut Window, cx: &mut Context<Self>) {
        let cfg = crate::screens::factor::instance_of(&client);
        self.wipe(client, cfg, Wipe::SignedOut, window, cx);
    }

    /// The start of instance `id` was refused while a Sign out's wipe of it is pending: the sign-in says why, and its
    /// note goes once the wipe ended (from whichever window it ran in, or none).
    fn wait_for_wipe(&mut self, id: InstanceId, window: &mut Window, cx: &mut Context<Self>) {
        self.show_sign_in(Some(store_not_forgotten()), window, cx);
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(250))
                    .await;
                let Ok(pending) = this.update(cx, |_, cx| crate::windows::wipe_pending(cx, id))
                else {
                    return;
                };
                if !pending {
                    break;
                }
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if this.shows_sign_in_screen() {
                    this.show_sign_in(None, window, cx);
                }
            });
        })
        .detach();
    }

    fn shows_sign_in_screen(&self) -> bool {
        matches!(self.screen, Screen::SignIn(_))
    }

    /// A Forget that did not go through: said on the forced screen.
    fn forget_failed(&mut self, message: String, cx: &mut Context<Self>) {
        if let Screen::Factor(view) = &self.screen {
            view.update(cx, |v, cx| v.forget_failed(message, cx));
        }
    }

    // ROUTE: the shell, for a running client.
    fn show_shell(&mut self, client: Rc<Client>, window: &mut Window, cx: &mut Context<Self>) {
        let factor_done = std::mem::take(&mut self.factor_done);
        let mut states = client.state();
        let first = states.borrow_and_update().clone();
        // Settled while no window showed it.
        if over(&first) {
            return self.show_end(client, &first, window, cx);
        }
        crate::density::follow(window, &first, cx);
        crate::motion::follow(&first, cx);
        let controls = self.launch.shipping;
        let shell = cx.new(|cx| {
            ShellView::new(first, Some(client.clone()), None, Clock::Local, window, cx)
                .with_controls(controls)
        });
        let weak = shell.downgrade();
        // Held weakly: a Forget or a sign-out releases the client while this loop waits (integration 3, step 0 item 1).
        let factor_client = Rc::downgrade(&client);
        // A factor just set up: the client's `FactorSetup` is its read of the factor still out, not a factor owed, until
        // the phase has left it once.
        let mut settling = factor_done;
        cx.spawn_in(window, async move |this, cx| {
            while states.changed().await.is_ok() {
                let next = states.borrow_and_update().clone();
                // Said at once, under the settings too.
                if over(&next) {
                    if let Some(client) = factor_client.upgrade() {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.show_end(client, &next, window, cx)
                        });
                    }
                    break;
                }
                // The device was removed, or the client cannot go on: said at once, under the settings too.
                if let Some(e) = boot::ended(&next) {
                    if let Some(client) = factor_client.upgrade() {
                        let _ = this.update_in(cx, |this, window, cx| {
                            this.client_ended(client, e, window, cx)
                        });
                    }
                    break;
                }
                // Task 26: a renewal or a refusal found a factor owed: the forced screen.
                settling &= next.account.phase == AccountPhase::FactorSetup;
                if next.account.phase == AccountPhase::FactorSetup && !settling {
                    if let Some(client) = factor_client.upgrade() {
                        let _ = this
                            .update_in(cx, |this, window, cx| this.show_factor(client, window, cx));
                    }
                    break;
                }
                // Task 19b: the window takes the density the account saved, at once (App.tsx:105).
                let _ = this.update_in(cx, |_, window, cx| {
                    crate::density::follow(window, &next, cx);
                    crate::motion::follow(&next, cx);
                });
                // The settings host over the shell draws its sections with the same state (Task 1b).
                let _ = this.update(cx, |this, cx| {
                    if let Screen::Settings { host, .. } = &this.screen {
                        let next = next.clone();
                        host.update(cx, |h, cx| h.set_state(next, cx));
                    }
                    if let Screen::ServerSettings { view, .. } = &this.screen {
                        let next = next.clone();
                        view.update(cx, |v, cx| v.set_state(next, cx));
                    }
                });
                if weak
                    .update(cx, |shell, cx| shell.set_state(next.clone(), cx))
                    .is_err()
                {
                    break;
                }
                // Task 21's dock player, for this window: fed while this device is in a call with the Bot in it. Only
                // while the shell still holds the client (final review M3: never after a release).
                if let Some(client) = factor_client.upgrade() {
                    let wid = cx.window_handle().window_id();
                    cx.update(|_, cx| {
                        crate::screens::bot_admin::player::follow(wid, &next, &client, cx)
                    })
                    .ok();
                }
            }
        })
        .detach();
        // Task 25: the create, join and invite dialogs act on this client and move the shell to what they made.
        let to_shell = shell.downgrade();
        crate::screens::create::attach(
            window,
            client.clone(),
            Rc::new(move |to: Navigate, _: &mut Window, cx: &mut gpui::App| {
                let _ = to_shell.update(cx, |s, cx| {
                    s.pick_community(to.community, cx);
                    if let Some(channel) = to.channel {
                        s.select(channel, cx);
                    }
                });
            }),
            cx,
        );
        self.attach_shell(&shell, window, cx);
        self.focus_shell(&shell, window, cx);
        self.screen = Screen::Shell(shell);
        self.fit_window(window, cx);
        let after_signup = std::mem::take(&mut self.after_signup);
        // An invite this window was opened with (Task 27), for a running client: the join dialog takes it (a sign-up's
        // own join is done by the sign-up).
        if !after_signup && let Some(invite) = self.launch.invite.take() {
            crate::screens::create::open_join_in(window, Some(invite), cx);
        }
        #[cfg(feature = "test-hooks")]
        if std::mem::take(&mut self.hold_shell) {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
            while client.state().borrow().account.phase != AccountPhase::Ready
                && std::time::Instant::now() < deadline
            {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let starts_ready = client.state().borrow().account.phase == AccountPhase::Ready;
        if after_signup || factor_done || !starts_ready {
            // A new account, or any client that starts before it is ready (the app closed at the factor step and opened
            // again): once its factor is in place (Task 26's screens) it is ready, and if a sign-up's join is kept in the
            // store, the invite's server is joined (a refused join is the result, not a failure) and the done step shows.
            // A factor the forced screen just set up looks too, whatever the phase says by now: the client's read of the
            // factor and its ready race this shell, and a client that is already ready still owes the kept join.
            let mut ready = client.state();
            // Held weakly while it waits: a Forget or a sign-out meanwhile releases the client (step 0 item 1).
            let held = Rc::downgrade(&client);
            cx.spawn_in(window, async move |this, cx| {
                let onboarding = match held.upgrade() {
                    Some(client) => client.onboarding(),
                    None => return,
                };
                let pending = onboarding.has_pending_join().await;
                drop(onboarding);
                if !after_signup && !pending {
                    return;
                }
                loop {
                    let phase = ready.borrow_and_update().account.phase;
                    if phase == AccountPhase::Ready {
                        break;
                    }
                    if ready.changed().await.is_err() {
                        return;
                    }
                }
                let Some(client) = held.upgrade() else {
                    return;
                };
                let result = client.onboarding().finish_signup().await;
                client.refresh();
                let _ = this.update_in(cx, |this, window, cx| {
                    this.show_done(client, result, window, cx)
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// The window's shell: kept, and its routes to the settings followed (the title bar's gear, Ctrl+, the DM banners'
    /// Privacy and Devices, the server menu: the user settings host of Task 1b, the server settings of Task 15).
    fn attach_shell(
        &mut self,
        shell: &Entity<ShellView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shell = Some(shell.clone());
        self.shell_sub = Some(cx.subscribe_in(
            shell,
            window,
            |this, _, OpenSettings(route), window, cx| this.open_route(route, window, cx),
        ));
        self.shell_sub_at = Some(cx.subscribe_in(
            shell,
            window,
            |this, _, OpenSettingsAt(route, anchor), window, cx| {
                this.open_route_at(route, Some(*anchor), window, cx)
            },
        ));
    }

    /// The keyboard works from the first frame: the shell's root holds the focus, so Tab and the shell's keys reach it.
    /// The shell, shown again after the settings, goes to `route` (Return to call).
    fn shell_to(&self, route: &Route, cx: &mut Context<Self>) {
        if let Screen::Shell(shell) = &self.screen {
            let route = route.clone();
            shell.update(cx, |s, cx| s.navigate(route, cx));
        }
    }

    /// Brings a message of the conversation the shell went to into view.
    fn shell_at(&self, at: settings_host::MessageAt, window: &mut Window, cx: &mut Context<Self>) {
        if let Screen::Shell(shell) = &self.screen {
            shell.update(cx, |s, cx| s.show_message(at, window, cx));
        }
    }

    fn focus_shell(&self, shell: &Entity<ShellView>, window: &mut Window, cx: &mut Context<Self>) {
        let handle = gpui::Focusable::focus_handle(shell.read(cx), cx);
        window.focus(&handle, cx);
    }

    /// A key, a click or a pointer move in this window, while it is the active one: the person is here, so the instance
    /// does not show them idle (App.tsx: `pointerdown`, `pointermove` and `keydown` while the page is visible).
    fn note_activity(&mut self, window: &Window, cx: &mut Context<Self>) {
        if !window.is_window_active() {
            return;
        }
        crate::screens::effects::wake(crate::screens::voice::wid(window), cx);
        let now = std::time::Instant::now();
        self.window_input = Some(now);
        if !self.activity.due(now) {
            return;
        }
        if let Some(client) = self
            .instance
            .and_then(|id| crate::windows::running_client(cx, id))
        {
            client.members().presence_activity();
        }
        self.seasonal_check(cx);
    }

    /// alpha.30 Task 20 (Jonas 2026-12-10): the person is here while the computer has had input in the last minute,
    /// anywhere and not only in this window, or while they are in a call. Every 30 s the OS is asked off the UI thread
    /// ([`crate::native::idle::system_idle`], at most 1 s), and [`crate::native::idle::should_report`] decides; so the
    /// poll reports at most once per 30 s. The window's own input path above stays as it is.
    fn poll_presence(&mut self, window: gpui::WindowId, cx: &mut Context<Self>) {
        self._presence_poll = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(crate::native::idle::POLL)
                    .await;
                let idle = cx
                    .background_spawn(async { crate::native::idle::system_idle() })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        // The seasonal layer looks again (a pause that may be over), as it does on input.
                        crate::screens::effects::wake(window, cx);
                        this.report_presence(idle, cx)
                    })
                    .is_err()
                {
                    return;
                }
            }
        }));
    }

    /// Tests: the presence poll runs in this window as it does in a shipping one.
    #[cfg(feature = "test-hooks")]
    pub fn start_presence_poll_for_tests(
        &mut self,
        window: gpui::WindowId,
        cx: &mut Context<Self>,
    ) {
        self.poll_presence(window, cx);
    }

    /// One presence poll: reports activity when the OS saw recent input, the account is in a call, or (the OS cannot
    /// say) this window had recent input.
    fn report_presence(&mut self, idle: Option<std::time::Duration>, cx: &mut Context<Self>) {
        let Some(running) = self.running(cx) else {
            return;
        };
        let now = std::time::Instant::now();
        let window_input_ago = self
            .window_input
            .map(|at| now.saturating_duration_since(at));
        if let Some(client) = &running.client
            && crate::native::idle::should_report(idle, running.in_call, window_input_ago)
        {
            client.members().presence_activity();
        }
        // The seasonal toast asks whether the person is here, call or not: someone idle in a call over midnight is not
        // (S9). And only in the active window: the poll has none of its own.
        if crate::native::idle::should_report(idle, false, window_input_ago)
            && cx.active_window().map(|w| w.window_id()) == Some(self.window_id)
        {
            crate::screens::voice_settings::seasonal::on_active(
                self.window_id,
                running.call_sounds_on,
                cx,
            );
        }
    }

    /// One presence poll with `idle` as the OS's answer (tests: the poll itself runs in shipping windows only).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn presence_tick(&mut self, idle: Option<std::time::Duration>, cx: &mut Context<Self>) {
        self.report_presence(idle, cx);
    }

    /// The instance this window shows, while its client runs: the client, its "Call sounds" and whether it is in a
    /// call.
    fn running(&self, cx: &gpui::App) -> Option<Running> {
        if let Some(client) = self
            .instance
            .and_then(|id| crate::windows::running_client(cx, id))
        {
            let call_sounds_on = crate::screens::notify::sounds(&client.prefs()).0;
            let in_call =
                client.state().borrow().voice.call.phase == dilla_client::calls::CallPhase::In;
            return Some(Running {
                client: Some(client),
                call_sounds_on,
                in_call,
            });
        }
        #[cfg(feature = "test-hooks")]
        if let Some(test) =
            cx.try_global::<crate::screens::voice_settings::seasonal::TestInstance>()
        {
            return Some(Running {
                client: None,
                call_sounds_on: test.call_sounds_on,
                in_call: test.in_call,
            });
        }
        None
    }

    /// The person is here in this window: the seasonal toast, if one is due (S9). Only a window that shows a running
    /// instance asks.
    fn seasonal_check(&self, cx: &mut gpui::App) {
        if let Some(running) = self.running(cx) {
            crate::screens::voice_settings::seasonal::on_active(
                self.window_id,
                running.call_sounds_on,
                cx,
            );
        }
    }

    /// Gives a compact screen its window shape (the start and authentication windows resize in place).
    fn fit_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mode = self.screen.mode();
        // The loading line is the moment between two screens: it draws in whatever compact shape the window has, so a
        // window opened in the authentication shape (`opening_mode`) is not shrunk to 400x280 and grown back.
        if !self.launch.shipping || !mode.is_compact() || matches!(self.screen, Screen::Starting) {
            return;
        }
        // A workspace window that signs out takes the compact chrome: on macOS its traffic lights go (beta.5
        // `setWindowMode`).
        crate::native::window_buttons::apply(window, mode);
        // The authentication window fits its card, once the card has drawn (render, below).
        let content = (mode == WindowMode::Authentication)
            .then(|| {
                dilla_desktop_ui::components::onboarding::frame::desktop_card_height(window, cx)
            })
            .flatten()
            .map(card_window_height);
        self.fitted_card = content;
        let shape = window_shape(mode, content, crate::work_area_height(cx));
        window.resize(gpui::size(
            gpui::Pixels::from(shape.width),
            gpui::Pixels::from(shape.height),
        ));
    }

    /// Whether the window saw a pointer move or a key while active (tests: a layer over it must not swallow the move).
    #[cfg(any(test, feature = "automation", feature = "test-hooks"))]
    pub fn saw_input(&self) -> bool {
        self.window_input.is_some()
    }

    /// Keeps the workspace window's bounds in the app's preferences, a moment after the last move or resize.
    fn keep_bounds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.launch.root.clone() else {
            return;
        };
        let close_root = root.clone();
        let subscription = cx.observe_window_bounds(window, move |this, window, cx| {
            if this.screen.mode() != WindowMode::Workspace || window.is_maximized() {
                return;
            }
            let bounds = window.bounds();
            let root = root.clone();
            this.bounds_task = Some(cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(400))
                    .await;
                SavedBounds {
                    x: f32::from(bounds.origin.x),
                    y: f32::from(bounds.origin.y),
                    width: f32::from(bounds.size.width),
                    height: f32::from(bounds.size.height),
                }
                .write(&dilla_client::prefs::Prefs::app(&root));
            }));
        });
        self.bounds_sub = Some(subscription);
        // The last bounds are kept at once when the window closes, not only after the debounce.
        window.on_window_should_close(cx, move |window, _| {
            if window.is_resizable() && !window.is_maximized() {
                let b = window.bounds();
                SavedBounds {
                    x: f32::from(b.origin.x),
                    y: f32::from(b.origin.y),
                    width: f32::from(b.size.width),
                    height: f32::from(b.size.height),
                }
                .write(&dilla_client::prefs::Prefs::app(&close_root));
            }
            true
        });
    }
}

/// The window height a card of `card` px asks for: beta.5's `Math.max(160, Math.min(1600, Math.ceil(card.offsetHeight)))`
/// (`window_shape` then keeps it within the work area and at least 220).
pub fn card_window_height(card: f32) -> f32 {
    card.ceil().clamp(160.0, 1600.0)
}

impl Render for AppView {
    /// The window's root: its frame alone. What it shows is drawn by its two cached parts ([`AppPart`]), the call's pictures
    /// by the video layer between them; a call's frame redraws the layer and this, and nothing of the screen.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.root_renders += 1;
        }
        // Task 19b: this window's frame draws at its density's root line height.
        dilla_desktop_ui::metrics::Density::enter(window, cx);
        // Seasonal effects: the layer opens the window's ledge store when it is made, so it comes before any `begin`.
        let effects = crate::screens::effects::child(&mut self.effects_layer, window, cx);
        // Seasonal effects: another screen holds none of the last one's ledges.
        // The clear comes first: it drops every owner, this view too, which `begin` then leaves anew.
        let on_shell = matches!(self.screen, Screen::Shell(_));
        if on_shell != self.ledge_shell {
            self.ledge_shell = on_shell;
            dilla_desktop_ui::ledge::clear(crate::screens::voice::wid(window), cx);
            if !on_shell {
                crate::screens::voice::chat::off_the_shell(crate::screens::voice::wid(window), cx);
            }
        }
        dilla_desktop_ui::ledge::begin(window, cx);
        if self.shell_observed.is_none() {
            self.shell_observed = Some(cx.observe_self(|this, cx| {
                if let Screen::Shell(shell) = &this.screen {
                    shell.update(cx, |_, cx| cx.notify());
                }
                this.body.update(cx, |_, cx| cx.notify());
                this.top.update(cx, |_, cx| cx.notify());
            }));
        }
        // Push to talk is heard at the root, whatever screen shows, and lets go when the screen is not the shell
        // (review I1: the settings replacing the shell's dock left a held key's microphone open).
        let w = crate::screens::voice::wid(window);
        if !matches!(self.screen, Screen::Shell(_)) {
            crate::screens::voice::release_ptt(w, cx);
        }
        // The call's pictures, over the shell alone: another screen (a lock, a gate, signed out) shows none.
        let video_layer = crate::screens::voice::layer::child(
            &self.video_layer,
            matches!(self.screen, Screen::Shell(_)),
            w,
            cx,
        );
        // The window's outermost element carries push to talk's keys: it is on every key's dispatch path (it takes the
        // focus itself when nothing holds it).
        // The focus outside the root (none, or a stale one on a control that went away) lets push to talk go and, while
        // the call is on, comes back to the root (review B; a stale focus is judged on the next frame, re-review B2).
        crate::screens::voice::guard_focus(w, &self.root_focus, window, cx);
        // A screen that holds no focus (a splash; a screen that focuses nothing when it opens, as the second-factor
        // choice after the sign-up's keys, whose view went away with its focus): the root takes it, so the keyboard's
        // Tab (bound on the root below) reaches the screen's controls (Package 11). With nothing focused, a key is
        // dispatched to the window's root view alone, which has no Tab handler: Tab would never move.
        if window.focused(cx).is_none() {
            let root = self.root_focus.clone();
            window.defer(cx, move |window, cx| root.focus(window, cx));
        }
        let announcer = dilla_desktop_ui::a11y::announcer(window, cx).into_any_element();
        // "Quit Dilla" from a focused window (the menu's key, Package 5) asks the quit guards first (the OS shell).
        crate::screens::voice::ptt_keys(
            w,
            div()
                .track_focus(&self.root_focus)
                .capture_key_down(cx.listener(|this, _: &gpui::KeyDownEvent, window, cx| {
                    this.note_activity(window, cx)
                }))
                .capture_any_mouse_down(cx.listener(
                    |this, _: &gpui::MouseDownEvent, window, cx| this.note_activity(window, cx),
                ))
                .on_mouse_move(cx.listener(|this, _: &gpui::MouseMoveEvent, window, cx| {
                    this.note_activity(window, cx)
                }))
                // Tab from nowhere (a splash with no focus yet) walks the screen's controls (Package 11): the screens'
                // own roots hold these too, for when the focus is inside them.
                .on_action(|_: &crate::screens::FocusNext, window, cx| window.focus_next(cx))
                .on_action(|_: &crate::screens::FocusPrevious, window, cx| window.focus_prev(cx))
                .on_action(|_: &crate::native::Quit, _, cx| {
                    crate::native::NativeShell::request_quit(cx)
                })
                .size_full()
                .child(
                    self.body
                        .clone()
                        .cached(gpui::StyleRefinement::default().size_full()),
                )
                // The call's pictures, over the shell and under what is drawn deferred (menus, dialogs, a tile's caption).
                // Only over the shell: another screen (a lock, a gate, signed out) shows no picture of a call.
                .children(video_layer)
                // Seasonal effects: at tree level over the pictures, under every deferred draw (menus, dialogs, the
                // palette) and under the top part (the toasts), with no hitbox, focus or a11y node.
                .children(effects)
                .child(
                    self.top.clone().cached(
                        gpui::StyleRefinement::default()
                            .absolute()
                            .top_0()
                            .left_0()
                            .size_full(),
                    ),
                )
                // The window's live region (Package 11): what `a11y::announce` reads out. In no cached part: a frame that
                // reused the part would leave the line out of the tree, and it would be read again when it came back.
                .child(announcer),
        )
    }
}

impl AppView {
    /// The screen with its chrome ([`AppPart`], under the video layer).
    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        // Any screen but the shell draws no message log: its "started music" cards are off screen (Decision D10).
        if !matches!(self.screen, Screen::Shell(_)) {
            dilla_desktop_ui::components::toast::forget_notice_column(
                window.window_handle().window_id(),
                cx,
            );
            crate::screens::bot_admin::player::cards_off_screen(
                window.window_handle().window_id(),
                cx,
            );
        }
        let body = match &self.screen {
            Screen::Starting => boot::loading(cx),
            Screen::Fatal(error, cfg) => {
                let (this, cfg) = (cx.entity().downgrade(), cfg.clone());
                let (retry, sign_in, confirming, reset) =
                    (this.clone(), this.clone(), this.clone(), this.clone());
                let reset_cfg = cfg.clone();
                let host = host_name(&cfg);
                let copy = self.unsent.clone().map(|text| {
                    let copied = this.clone();
                    boot::Copy {
                        copied: self.unsent_copied,
                        on_copy: Rc::new(move |_, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()));
                            let _ = copied.update(cx, |this, cx| this.note_copied(cx));
                        }),
                    }
                });
                boot::fatal(
                    error,
                    &host,
                    self.boot_confirming,
                    f32::from(window.viewport_size().width),
                    boot::FailureActions {
                        on_retry: Rc::new(move |window, cx| {
                            let _ = retry
                                .update(cx, |this, cx| this.start_client(cfg.clone(), window, cx));
                        }),
                        // "Switch instance": back to the sign-in screen, which lists the instances.
                        on_sign_in: Rc::new(move |window, cx| {
                            let _ = sign_in.update(cx, |this, cx| {
                                this.unsent = None;
                                this.unsent_messages = None;
                                this.show_sign_in(None, window, cx)
                            });
                        }),
                        on_confirming: Rc::new(move |open, _, cx| {
                            let _ = confirming.update(cx, |this, cx| {
                                this.boot_confirming = open;
                                cx.notify();
                            });
                        }),
                        on_reset: Rc::new(move |window, cx| {
                            let _ = reset.update(cx, |this, cx| {
                                this.reset_device(reset_cfg.clone(), window, cx);
                            });
                        }),
                        note: self.boot_note.clone(),
                        copy,
                    },
                    cx,
                )
            }
            Screen::Resetting => boot::resetting(cx),
            #[cfg(feature = "automation")]
            Screen::FixtureBoot(error) => {
                let noop: boot::Press = Rc::new(|_, _| {});
                let confirming = cx.weak_entity();
                boot::fatal(
                    error,
                    "chat.example.org",
                    self.boot_confirming,
                    f32::from(window.viewport_size().width),
                    boot::FailureActions {
                        on_retry: noop.clone(),
                        on_sign_in: noop.clone(),
                        on_confirming: Rc::new(move |open, _, cx| {
                            let _ = confirming.update(cx, |this, cx| {
                                this.boot_confirming = open;
                                cx.notify();
                            });
                        }),
                        on_reset: noop,
                        note: None,
                        copy: None,
                    },
                    cx,
                )
            }
            Screen::SignIn(view) => view.clone().into_any_element(),
            Screen::Signup(view) => view.clone().into_any_element(),
            Screen::Done(view) => view.clone().into_any_element(),
            // Cached: drawn again when it (or a view in it) changes, or this view does; not for a call's frame, which
            // redraws the video layer alone.
            Screen::Shell(view) => view
                .clone()
                .cached(gpui::StyleRefinement::default().size_full())
                .into_any_element(),
            Screen::Factor(view) => view.clone().into_any_element(),
            Screen::Settings { host, .. } => host.clone().into_any_element(),
            Screen::ServerSettings { view, .. } => view.clone().into_any_element(),
        };
        // A window that draws its own frame is resized from strips at its rim.
        let size = window.viewport_size();
        let strips = (self.launch.shipping
            && window.is_resizable()
            && !window.is_maximized()
            && matches!(
                window.window_decorations(),
                gpui::Decorations::Client { .. }
            ))
        .then(|| {
            crate::screens::shell::resize::render(f32::from(size.width), f32::from(size.height))
        });
        // The compact windows (start, sign-in, sign-up, factor) draw beta.5's own chrome on every platform: the drag
        // strip along the top and the close button (DesktopTitlebar.tsx in the starting/authentication modes).
        let compact_chrome = (self.launch.shipping && self.screen.mode().is_compact())
            .then(crate::screens::titlebar::compact_chrome);
        // The authentication window's card fills it (beta.5 DesktopTitlebar.css:24-26): the screens' frames read this
        // mark as they draw, after this view.
        let authentication =
            self.launch.shipping && self.screen.mode() == WindowMode::Authentication;
        dilla_desktop_ui::components::onboarding::frame::set_desktop_window(
            window,
            authentication,
            cx,
        );
        // beta.5 `startDesktopWindowLayout`: the authentication window is as tall as its card (a ResizeObserver there;
        // the card notes its height as it draws here).
        if authentication
            && let Some(card) =
                dilla_desktop_ui::components::onboarding::frame::desktop_card_height(window, cx)
            && self.fitted_card != Some(card_window_height(card))
        {
            let content = card_window_height(card);
            self.fitted_card = Some(content);
            let shape = window_shape(
                WindowMode::Authentication,
                Some(content),
                crate::work_area_height(cx),
            );
            window.defer(cx, move |window, _| {
                window.resize(gpui::size(
                    gpui::Pixels::from(shape.width),
                    gpui::Pixels::from(shape.height),
                ));
            });
        }
        tracked(
            "root",
            div()
                .size_full()
                .bg(color::BG)
                .child(body)
                .children(strips.into_iter().flatten())
                .children(compact_chrome)
                // Last: the screen has said where its message column is.
                .child(dilla_desktop_ui::components::toast::notice_column_check()),
        )
        .into_any_element()
    }

    /// What sits over the video layer ([`AppPart`]): the quit question and the toasts.
    fn render_top(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        div()
            .size_full()
            // The quit question, when this window carries it (Package 7).
            .children(crate::native::quit::overlay(window, cx))
            // The toast (Toast.tsx's `ToastHost`): last in the root, 24px over its bottom edge.
            .child(dilla_desktop_ui::components::toast::ToastHost::new(
                "toast-host",
                crate::strings::t("toast.from"),
            ))
            .children(root_focus_probe(&self.root_focus))
            .into_any_element()
    }

    /// Tests: how many times the window's root, its screen part and its top part drew.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn render_counts(&self, cx: &gpui::App) -> (u64, u64, u64) {
        (
            self.root_renders,
            self.body.read(cx).renders,
            self.top.read(cx).renders,
        )
    }

    /// Tests: the ids of the two cached parts (the screen with its chrome, and what sits over the video layer).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn parts_for_tests(&self) -> (gpui::EntityId, gpui::EntityId) {
        (self.body.entity_id(), self.top.entity_id())
    }

    /// Tests: the window shows `shell`, as a started client's shell is shown.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn show_shell_for_tests(&mut self, shell: Entity<ShellView>, cx: &mut Context<Self>) {
        self.shell = Some(shell.clone());
        self.screen = Screen::Shell(shell);
        cx.notify();
    }
}

/// A cached part of the window's root ([`AppView`]): its screen with the chrome, or what sits over the video layer. Drawn
/// again when the root changes (a notify of it), or a view in it does; a call's frame does neither.
pub struct AppPart {
    app: gpui::WeakEntity<AppView>,
    top: bool,
    renders: u64,
}

impl AppPart {
    fn new(
        app: gpui::WeakEntity<AppView>,
        top: bool,
        cx: &mut Context<AppView>,
    ) -> Entity<AppPart> {
        cx.new(|_| AppPart {
            app,
            top,
            renders: 0,
        })
    }
}

impl Render for AppPart {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.renders += 1;
        dilla_desktop_ui::ledge::begin(window, cx);
        let top = self.top;
        match self.app.upgrade() {
            Some(app) => app.update(cx, |app, cx| {
                if top {
                    app.render_top(window, cx)
                } else {
                    app.render_body(window, cx)
                }
            }),
            None => div().into_any_element(),
        }
    }
}

/// Automation: the root's own focus answers `focused` as `app-root` (it draws no ring), so a test can tell it from a
/// control's focus and from an unregistered one (`-`).
#[cfg(feature = "automation")]
fn root_focus_probe(root: &gpui::FocusHandle) -> Option<impl IntoElement> {
    Some(crate::automation::focus_probe("app-root", root))
}

#[cfg(not(feature = "automation"))]
fn root_focus_probe(_: &gpui::FocusHandle) -> Option<gpui::Empty> {
    None
}
