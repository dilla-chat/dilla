//! Server settings, Bot (`packages/web/src/screens/admin/{BotSection,BotHealth,BotWebhooks}.tsx`): the managed Bot's card with
//! its Restart, the capability switches, the voice access row, then (while it is enabled) the health line with the command
//! key, the Bot channels, and the webhooks.
//!
//! The card's menu (its right click, Shift+F10, the Menu key, or the `⋯` beside Restart) renames the Bot, reads its status
//! again and disables it (BotSection.tsx `glennMenuItems`).
//!
//! A webhook's address carries its secret: it is shown once, in its dialog, from a [`Zeroizing`] string that is dropped
//! (and wiped) when the dialog closes; it is never kept in the slice and never logged. It is turned into text only inside
//! the dialog's render, as an element of its own. GPUI's text system keeps a shared copy of the shown string (a plain
//! `SharedString`, and its shaped-line cache) while the dialog is open and until the cache evicts it: that copy is not
//! wiped, which is what the web client's show-once leaves in its DOM as well. Enabling the Bot and saving its capabilities
//! need a fresh second factor: the step-up dialog is the factor area's (Task 26), which installs a [`StepUp`] the Save
//! button asks; without one the page says so (`admin.bot.stepUpMissing`), as the web does when the factors are unknown.

use std::rc::Rc;

use dilla_client::features::bot_admin::{BotAdmin, ReAdd};
use dilla_client::features::bot_admin::{clean_code, new_request_id, split_refusal};
use dilla_client::state::bot_admin::{BotWebhook, Installation, health_line};
use dilla_client::state::{ChannelId, CommunityId};
use dilla_client::{Client, ClientError};
use dilla_desktop_ui::a11y;
use dilla_desktop_ui::components::action_menu::MenuItem;
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::dialog::{Dialog, InitialFocus};
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::settings::frame::{Section, section_head};
use dilla_desktop_ui::components::settings::group::SettingsGroup;
use dilla_desktop_ui::components::settings::row::SettingsRow;
use dilla_desktop_ui::components::text_field::TextField;
use dilla_desktop_ui::components::toggle::Toggle;
use dilla_desktop_ui::components::{Button, ButtonSize, ButtonVariant};
use gpui::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, Global, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Styled, Window, div,
};
use gpui_component::input::InputState;
use zeroize::Zeroizing;

use crate::screens::messages::actions::failure_text;
use crate::slots::SlotCx;
use crate::strings::{t, tf};

/// The capability rows, in the Bot page's order (`CAPABILITY_OPTIONS`): the prototype's Music, Polls and Reminders first,
/// then dilla's others. `(name, bit)`.
pub const CAPABILITIES: [(&str, u64); 10] = [
    ("music", 1 << 0),
    ("polls", 1 << 8),
    ("reminders", 1 << 9),
    ("welcome", 1 << 1),
    ("roles", 1 << 2),
    ("announcements", 1 << 3),
    ("warnings", 1 << 4),
    ("removal", 1 << 5),
    ("kick", 1 << 6),
    ("ban", 1 << 7),
];

/// The search anchor of a capability's row (`settings_index`: `bot-cap-<name>`).
fn cap_anchor(name: &str) -> &'static str {
    match name {
        "music" => "bot-cap-music",
        "polls" => "bot-cap-polls",
        "reminders" => "bot-cap-reminders",
        "welcome" => "bot-cap-welcome",
        "roles" => "bot-cap-roles",
        "announcements" => "bot-cap-announcements",
        "warnings" => "bot-cap-warnings",
        "removal" => "bot-cap-removal",
        "kick" => "bot-cap-kick",
        _ => "bot-cap-ban",
    }
}

/// Polls and Reminders (bits 8 and 9) start on, as the prototype shows them: a first enable offers both switched on. A
/// disabled installation keeps the mask it was approved with.
pub const POLLS_AND_REMINDERS: u64 = (1 << 8) | (1 << 9);

/// The mask the switches start from.
pub fn starting_capabilities(installation: Option<&Installation>) -> u64 {
    installation.map_or(POLLS_AND_REMINDERS, |i| i.capabilities)
}

/// The installation state's status key (`stateKey`).
pub fn state_key(state: u8) -> &'static str {
    match state {
        0 | 1 => "admin.bot.status.pending",
        2 => "admin.bot.status.joining",
        3 => "admin.bot.status.ready",
        4 => "admin.bot.status.disabled",
        _ => "admin.bot.status.failed",
    }
}

/// The step-up the factor area installs (Task 26): asks the person for a fresh second factor and hands the token, in a
/// zeroizing buffer, to `then`. `then` is not called when the person cancels.
#[derive(Clone)]
pub struct StepUp(pub Rc<StepUpAsk>);

/// What [`StepUp`] runs: the callback that gets the token, then the window and the app.
pub type StepUpAsk =
    dyn Fn(Box<dyn FnOnce(Zeroizing<String>, &mut Window, &mut App)>, &mut Window, &mut App);

/// App-wide by design (final review sweep): the step-up is a function; the dialog it opens is the asking window's (`factor`'s
/// `PendingStepUps` is per window).
impl Global for StepUp {}

/// Tests (feature `test-hooks`): the Bot and Music pages' calls, written instead of sent, each answered at once as if it
/// landed (`configure <mask>`, `disable`, `restart`, `rename <name>`, `music <volume> <idle>`).
#[cfg(feature = "test-hooks")]
struct TestCalls(Rc<std::cell::RefCell<Vec<String>>>);

#[cfg(feature = "test-hooks")]
impl Global for TestCalls {}

/// Tests (feature `test-hooks`): the Bot and Music pages write their calls to `calls` instead of sending them, and each
/// lands at once.
#[cfg(feature = "test-hooks")]
pub fn record_calls_for_tests(calls: Rc<std::cell::RefCell<Vec<String>>>, cx: &mut App) {
    cx.set_global(TestCalls(calls));
}

/// Tests (feature `test-hooks`): what a recorded Restart answers: the counts `(requested, handled)`, or a failure with
/// `code`. Without it, a Restart the Bot picked up at once.
#[cfg(feature = "test-hooks")]
struct RestartAnswer(Result<(u64, u64), String>);

#[cfg(feature = "test-hooks")]
impl Global for RestartAnswer {}

/// Tests (feature `test-hooks`): recorded Restarts answer `answer` from now on.
#[cfg(feature = "test-hooks")]
pub fn answer_restart_for_tests(answer: Result<(u64, u64), &str>, cx: &mut App) {
    cx.set_global(RestartAnswer(answer.map_err(str::to_owned)));
}

/// What a recorded Restart answers.
fn restart_answer(
    cx: &App,
) -> Result<dilla_client::features::bot_admin::RestartCounts, ClientError> {
    #[cfg(feature = "test-hooks")]
    if let Some(RestartAnswer(answer)) = cx.try_global::<RestartAnswer>() {
        return answer
            .clone()
            .map(
                |(requested, handled)| dilla_client::features::bot_admin::RestartCounts {
                    requested,
                    handled,
                },
            )
            .map_err(ClientError::Sync);
    }
    let _ = cx;
    Ok(dilla_client::features::bot_admin::RestartCounts {
        requested: 1,
        handled: 1,
    })
}

/// Tests (feature `test-hooks`): recorded calls that start with one of these words fail with its code.
#[cfg(feature = "test-hooks")]
struct TestFailures(Vec<(String, String)>);

#[cfg(feature = "test-hooks")]
impl Global for TestFailures {}

/// Tests (feature `test-hooks`): from now on a recorded call starting with `word` fails with `code` (`(word, code)`
/// pairs; an empty list lets every call land again).
#[cfg(feature = "test-hooks")]
pub fn fail_calls_for_tests(failing: &[(&str, &str)], cx: &mut App) {
    cx.set_global(TestFailures(
        failing
            .iter()
            .map(|(w, c)| ((*w).to_owned(), (*c).to_owned()))
            .collect(),
    ));
}

/// `Some(answer)` when `call` was written for a test instead of sent (it lands, or fails as the test said); `None`
/// outside tests.
pub(super) fn recorded(call: impl FnOnce() -> String, cx: &App) -> Option<Result<(), ClientError>> {
    #[cfg(feature = "test-hooks")]
    if let Some(calls) = cx.try_global::<TestCalls>() {
        let call = call();
        calls.0.borrow_mut().push(call.clone());
        let failed = cx.try_global::<TestFailures>().and_then(|f| {
            f.0.iter()
                .find(|(word, _)| call.starts_with(word.as_str()))
                .map(|(_, code)| code.clone())
        });
        return Some(failed.map_or(Ok(()), |code| Err(ClientError::Sync(code))));
    }
    let _ = (call, cx);
    None
}

/// Clears the "asking" flag of a save waiting for its second factor when the step-up drops its callback uncalled (the
/// person cancelled, or there was nothing to ask with), and redraws the page so the draft leaves busy at once.
struct AskGuard {
    asking: Rc<std::cell::Cell<bool>>,
    page: gpui::WeakEntity<BotPage>,
    cx: gpui::AsyncApp,
}

impl Drop for AskGuard {
    fn drop(&mut self) {
        if !self.asking.replace(false) {
            return;
        }
        // The drop may come while the app is being updated: the redraw is asked once that update ends.
        let (page, mut cx) = (self.page.clone(), self.cx.clone());
        self.cx
            .foreground_executor()
            .spawn(async move {
                let _ = page.update(&mut cx, |_, cx| cx.notify());
            })
            .detach();
    }
}

/// When a pending restart's installation is read again, in seconds after the previous read (the first comes with the
/// reply): quickly at first, then every 10 s, for about a minute. After that the "pending" note stays as it is.
const RESTART_REREADS: &[u64] = &[2, 2, 4, 8, 10, 10, 10, 10];

/// What the card's last action came to, said in its hint beside the presence line.
#[derive(Clone, Debug)]
enum CardNote {
    /// A line said once (`error` in the assertive voice). An error is dropped once the installation's state or
    /// revision moves on from `at`.
    Line {
        text: String,
        error: bool,
        at: Option<(u8, u64)>,
    },
    /// A Restart was asked up to `requested`: "restarted" once the installation's handled count reaches it.
    Restart { requested: u64 },
}

/// What the settings guard asked of a page's draft since its last draw (the footer's Save, or Reset and Discard).
#[derive(Default)]
pub(super) struct DraftAsks {
    pub save: bool,
    pub reset: bool,
}

/// A page's draft as the settings guard's open section: the asks are taken on the page's next draw.
pub(super) struct PageDraft(pub Rc<std::cell::RefCell<DraftAsks>>);

impl crate::edit_state::Section for PageDraft {
    fn save(&mut self) -> bool {
        self.0.borrow_mut().save = true;
        true
    }

    fn reset(&mut self) {
        self.0.borrow_mut().reset = true;
    }
}

/// Hands a page's draft flags to the settings guard (`ctx.workspace`, while the page is the open section).
pub(super) fn publish_draft(
    ctx: &SlotCx,
    asks: &Rc<std::cell::RefCell<DraftAsks>>,
    dirty: bool,
    busy: bool,
    can_save: bool,
) {
    let Some(ws) = ctx.workspace.as_ref() else {
        return;
    };
    let mut ws = ws.borrow_mut();
    ws.attach(Box::new(PageDraft(asks.clone())));
    ws.publish(crate::edit_state::Flags {
        dirty,
        busy,
        can_save: dirty && can_save,
    });
}

/// The asks since the last draw: (save, reset).
pub(super) fn take_asks(asks: &Rc<std::cell::RefCell<DraftAsks>>) -> (bool, bool) {
    let mut a = asks.borrow_mut();
    (std::mem::take(&mut a.save), std::mem::take(&mut a.reset))
}

/// A save the guard sent failed: its footer says so.
pub(super) fn draft_failed(ctx: &SlotCx) {
    if let Some(ws) = ctx.workspace.as_ref() {
        ws.borrow_mut().save_failed();
    }
}

/// A request id for a mutation that is retried with the same id (the server binds it to actor, payload and result).
fn request_id() -> [u8; 16] {
    new_request_id()
}

/// 32 lower-case hex digits.
pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The refusal code of an error, as it may be shown (`[A-Z0-9_]{1,32}`, else `E_UNKNOWN`), and its HTTP status if it has one.
pub fn refusal_of(error: &ClientError) -> (String, Option<u16>) {
    match error {
        ClientError::Sync(text) => {
            let (code, status) = split_refusal(text);
            (clean_code(code), status)
        }
        ClientError::Network(_) => ("E_NETWORK".to_owned(), None),
        _ => ("E_UNKNOWN".to_owned(), None),
    }
}

/// An error line (BotSection.tsx `errorMessage`): `E_FORBIDDEN` or a 403 read as the manager's refusal, `E_CONFLICT` or a 409
/// as a stale page, the rest by code.
pub fn error_line(error: &ClientError) -> String {
    let (code, status) = refusal_of(error);
    if code == "E_FORBIDDEN" || status == Some(403) {
        t("admin.bot.error.forbidden").to_owned()
    } else if code == "E_CONFLICT" || status == Some(409) {
        t("admin.bot.error.conflict").to_owned()
    } else if code == "E_NETWORK" {
        failure_text(&code)
    } else {
        tf("admin.bot.error.other", &[("code", &code)])
    }
}

/// The webhook drafts and dialogs, and what a call in flight has not answered yet.
pub struct BotPage {
    ctx: SlotCx,
    requested: Option<CommunityId>,
    /// The capability switches (the mask a Save would send); `None` until edited.
    edited: Option<u64>,
    creating: bool,
    name: Entity<InputState>,
    channel: Option<ChannelId>,
    allow_everyone: bool,
    /// The one-time address and the webhook's name: held only while its dialog is open.
    shown: Option<(String, Zeroizing<String>)>,
    copied: bool,
    deleting: Option<BotWebhook>,
    busy: bool,
    error: Option<String>,
    status: Option<String>,
    re_adding: Option<ChannelId>,
    re_add_note: Option<(ChannelId, String)>,
    restarting: bool,
    /// The rename dialog: open, its field and its refusal.
    renaming: bool,
    bot_name: Entity<InputState>,
    name_error: Option<String>,
    /// The name a rename saved, for the Bot's account (BotSection.tsx `botNameOverride`): the member row keeps the
    /// community nickname the Bot joined with, so the page names the Bot by the saved name.
    name_override: Option<(dilla_client::state::UserId, String)>,
    /// A status read from the menu is in flight.
    refreshing: bool,
    /// What the card's last action (Restart, Enable, Disable, Rename, Refresh) came to.
    card_note: Option<CardNote>,
    /// A card outcome to announce on the next draw: (text, error).
    announce: Option<(String, bool)>,
    /// The restart note last read as done (so its flip to "restarted" is announced once).
    restart_done: bool,
    /// The run of re-reads a pending restart started; a new card action (or a new restart) moves it on, which stops
    /// the old run.
    rereads: u64,
    /// The Disable confirm is open.
    disabling: bool,
    /// The capabilities' save (the draft's Save, or Enable) is on its way.
    saving: bool,
    /// The capabilities' save waits for its second factor (cleared by the step-up's callback, or when it is dropped).
    asking: Rc<std::cell::Cell<bool>>,
    /// The mask the last save landed with and the revision it was sent at, until the state moves past that revision
    /// (the switches keep the mask meanwhile, with no frame of the old one).
    landed: Option<(u64, Option<u64>)>,
    /// What the settings guard asked of the capabilities' draft.
    asks: Rc<std::cell::RefCell<DraftAsks>>,
    /// Why the capabilities' last save failed (under the Capabilities card).
    caps_error: Option<String>,
}

/// The card menu's entries (BotSection.tsx `glennMenuItems`): Rename for a manager once the Bot is a member, Refresh
/// status once there is an installation, Disable (danger, after a separator) for a manager while it is enabled.
pub fn card_menu(
    bot_member: bool,
    manager: bool,
    installation: Option<&Installation>,
    bot: &str,
) -> Vec<MenuItem> {
    let enabled = installation.is_some_and(|i| i.state != 4);
    let mut items = Vec::new();
    if bot_member && manager {
        items.push(MenuItem::new("rename", t("serverSettings.bot.menu.rename")));
    }
    if installation.is_some() {
        items.push(MenuItem::new(
            "refresh",
            t("serverSettings.bot.menu.refresh"),
        ));
    }
    if enabled && manager {
        items.push(
            MenuItem::new(
                "disable",
                tf("serverSettings.bot.menu.disable", &[("bot", bot)]),
            )
            .danger()
            .sep(),
        );
    }
    items
}

impl BotPage {
    pub fn new(ctx: SlotCx, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            ctx,
            requested: None,
            edited: None,
            creating: false,
            name: cx.new(|cx| InputState::new(window, cx)),
            channel: None,
            allow_everyone: false,
            shown: None,
            copied: false,
            deleting: None,
            busy: false,
            error: None,
            status: None,
            re_adding: None,
            re_add_note: None,
            restarting: false,
            renaming: false,
            bot_name: cx.new(|cx| InputState::new(window, cx)),
            name_error: None,
            name_override: None,
            refreshing: false,
            card_note: None,
            announce: None,
            restart_done: false,
            rereads: 0,
            disabling: false,
            saving: false,
            asking: Rc::default(),
            landed: None,
            asks: Rc::default(),
            caps_error: None,
        }
    }

    pub fn set_ctx(&mut self, ctx: SlotCx) {
        self.ctx = ctx;
    }

    fn client(&self) -> Option<Rc<Client>> {
        self.ctx.client.clone()
    }

    fn admin(&self) -> Option<BotAdmin> {
        self.client().map(|c| c.bot_admin())
    }

    /// Reads what the page shows, once per community.
    fn ensure_loaded(&mut self) {
        let Some(community) = self.ctx.community else {
            return;
        };
        if self.requested == Some(community) {
            return;
        }
        self.requested = Some(community);
        if let Some(admin) = self.admin() {
            drop(admin.refresh_installation(community));
            drop(admin.refresh_webhooks(community));
            drop(admin.refresh_status(community));
        }
    }

    /// Awaits a client call and hands its answer to `then` on the UI thread.
    fn run<T: Send + 'static>(
        &mut self,
        rx: tokio::sync::oneshot::Receiver<Result<T, ClientError>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, ClientError>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let answer = rx.await.unwrap_or(Err(ClientError::Stopped));
            let _ = this.update_in(cx, |this, window, cx| {
                then(this, answer, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn fail(&mut self, error: &ClientError) {
        let (code, _) = refusal_of(error);
        self.error = Some(if code == "E_NETWORK" {
            failure_text(&code)
        } else {
            tf("bot.webhooks.error", &[("code", &code)])
        });
    }

    fn create_webhook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) else {
            return;
        };
        let bot_channels = self.bot_channels();
        let channel = self.channel.or_else(|| bot_channels.first().map(|c| c.0));
        let name = self.name.read(cx).value().trim().to_owned();
        let Some(channel) = channel else { return };
        if self.busy || name.is_empty() {
            return;
        }
        self.busy = true;
        self.error = None;
        let rx = dilla_client::waited(|| {
            admin.create_webhook(community, channel, name.clone(), self.allow_everyone)
        });
        self.run(rx, window, cx, move |this, answer, window, cx| {
            this.busy = false;
            match answer {
                Ok(made) => {
                    this.creating = false;
                    this.allow_everyone = false;
                    this.channel = None;
                    this.name
                        .update(cx, |input, cx| input.set_value("", window, cx));
                    this.copied = false;
                    this.shown = Some((name, made.url));
                }
                Err(e) => this.fail(&e),
            }
        });
    }

    fn rotate(&mut self, hook: &BotWebhook, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let (id, name) = (hook.webhook_id, hook.name.clone());
        let rx = dilla_client::waited(|| admin.rotate_webhook(community, id));
        self.run(rx, window, cx, move |this, answer, _, _| {
            this.busy = false;
            match answer {
                Ok(made) => {
                    this.copied = false;
                    this.shown = Some((name, made.url));
                }
                Err(e) => this.fail(&e),
            }
        });
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(admin), Some(community), Some(hook)) =
            (self.admin(), self.ctx.community, self.deleting.clone())
        else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let rx = dilla_client::waited(|| admin.delete_webhook(community, hook.webhook_id));
        self.run(rx, window, cx, |this, answer, _, _| {
            this.busy = false;
            match answer {
                Ok(()) => this.deleting = None,
                Err(e) => this.fail(&e),
            }
        });
    }

    fn re_add(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) else {
            return;
        };
        if self.re_adding.is_some() {
            return;
        }
        self.re_adding = Some(channel);
        self.re_add_note = None;
        let rx = admin.re_add(community, channel);
        self.run(rx, window, cx, move |this, answer, _, _| {
            this.re_adding = None;
            this.re_add_note = match answer {
                Ok(ReAdd::Pending) => Some((channel, t("bot.channels.reAddPending").to_owned())),
                Ok(ReAdd::Added) => {
                    this.status = Some(t("bot.channels.reAdding").to_owned());
                    None
                }
                Err(e) => {
                    let (code, _) = refusal_of(&e);
                    Some((channel, tf("bot.channels.reAddError", &[("code", &code)])))
                }
            };
        });
    }

    fn restart(
        &mut self,
        installation: &Installation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restarting {
            return;
        }
        self.stop_rereads();
        if recorded(|| "restart".to_owned(), cx).is_some() {
            self.restarted(restart_answer(cx), cx);
            cx.notify();
            return;
        }
        let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) else {
            return;
        };
        self.restarting = true;
        let rx = admin.restart(community, installation.id);
        self.run(rx, window, cx, |this, answer, _, cx| {
            this.restarted(answer, cx)
        });
    }

    /// A new card action: a pending restart's re-reads stop.
    fn stop_rereads(&mut self) {
        self.rereads += 1;
    }

    /// Reads the installation again (its restart counts).
    fn reread(&self, cx: &App) {
        if recorded(|| "reread".to_owned(), cx).is_some() {
            return;
        }
        if let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) {
            drop(admin.refresh_installation(community));
        }
    }

    /// Whether the run `run` still re-reads for `requested` in `community`: nothing newer started, the page is still on
    /// that community, and the Bot has not handled the restart yet.
    fn still_pending(&self, run: u64, community: CommunityId, requested: u64) -> bool {
        run == self.rereads
            && self.ctx.community == Some(community)
            && matches!(self.card_note, Some(CardNote::Restart { requested: r }) if r == requested)
            && !self.restart_text(requested).1
    }

    /// A restart the Bot has not picked up yet: the installation is read again now, then on [`RESTART_REREADS`]'s
    /// timer until its handled count reaches `requested`, for about a minute. It stops when the page goes (it is
    /// dropped), its community changes or a new card action starts.
    fn start_rereads(&mut self, requested: u64, cx: &mut Context<Self>) {
        let Some(community) = self.ctx.community else {
            return;
        };
        self.stop_rereads();
        let run = self.rereads;
        self.reread(cx);
        cx.spawn(async move |this, cx| {
            for secs in RESTART_REREADS {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(*secs))
                    .await;
                let more = this.update(cx, |page, cx| {
                    let more = page.still_pending(run, community, requested);
                    if more {
                        page.reread(cx);
                    }
                    more
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Restart answered. The instance answers the requests counted so far (this one included, or the pending one it
    /// joined) and the handled count from before it: the card says "pending" until the installation's own handled
    /// count reaches the requests (it is read again as the Bot acknowledges), then "restarted". A failure says why.
    fn restarted(
        &mut self,
        answer: Result<dilla_client::features::bot_admin::RestartCounts, ClientError>,
        cx: &mut Context<Self>,
    ) {
        self.restarting = false;
        match answer {
            Ok(c) => {
                self.card_note = Some(CardNote::Restart {
                    requested: c.requested,
                });
                let done = self.restart_text(c.requested);
                self.restart_done = done.1;
                self.announce = Some((done.0, false));
                if !done.1 {
                    self.start_rereads(c.requested, cx);
                }
            }
            Err(e) => self.note(error_line(&e), true),
        }
    }

    /// The restart note for `requested`: its text, and whether the Bot has handled it.
    fn restart_text(&self, requested: u64) -> (String, bool) {
        let bot = self.bot_name();
        let handled = self
            .installation()
            .is_some_and(|i| i.restart_handled >= requested);
        if handled {
            (tf("serverSettings.bot.restarted", &[("bot", &bot)]), true)
        } else {
            (
                tf("serverSettings.bot.restartPending", &[("bot", &bot)]),
                false,
            )
        }
    }

    /// The card says `text` beside its presence line (and it is announced, assertively for an error), until the
    /// installation's state or revision moves on.
    fn note(&mut self, text: String, error: bool) {
        let at = self.installation().map(|i| (i.state, i.revision));
        self.announce = Some((text.clone(), error));
        self.card_note = Some(CardNote::Line { text, error, at });
    }

    /// The Bot's member row (the installation's user), when the member list holds it.
    fn bot_member(&self) -> Option<&dilla_client::state::Member> {
        let community = self.ctx.community?;
        let user = self.installation()?.user_id?;
        self.ctx
            .state
            .members
            .get(&community)?
            .iter()
            .find(|m| m.user_id == user)
    }

    /// The card menu's pick.
    fn menu_pick(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "rename" => self.open_rename(window, cx),
            "refresh" => self.refresh(window, cx),
            "disable" => {
                self.disabling = true;
                cx.notify();
            }
            _ => {}
        }
    }

    /// Opens the rename dialog with the Bot's name in its field.
    fn open_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bot_member().is_none() {
            return;
        }
        let current = self.bot_name();
        self.name_error = None;
        self.renaming = true;
        self.bot_name
            .update(cx, |input, cx| input.set_value(current, window, cx));
        cx.notify();
    }

    /// BotSection.tsx `saveBotName`: a blank name is refused in place; the saved name closes the dialog.
    fn save_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.is_manager() || self.bot_member().is_none() {
            return;
        }
        let display = self.bot_name.read(cx).value().trim().to_owned();
        if display.is_empty() {
            self.name_error = Some(t("admin.bot.name.invalid").to_owned());
            cx.notify();
            return;
        }
        self.name_error = None;
        self.stop_rereads();
        let user = self.bot_member().map(|m| m.user_id);
        if let Some(answer) = recorded(|| format!("rename {display}"), cx) {
            self.renamed(answer.map(|()| display), user, window, cx);
            cx.notify();
            return;
        }
        let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) else {
            return;
        };
        self.busy = true;
        let rx = dilla_client::waited(|| admin.rename_bot(community, &display));
        self.run(rx, window, cx, move |this, answer, window, cx| {
            this.renamed(answer, user, window, cx);
        });
    }

    /// Rename answered: the dialog closes and the card says so, or the field says why not.
    fn renamed(
        &mut self,
        answer: Result<String, ClientError>,
        user: Option<dilla_client::state::UserId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.busy = false;
        match answer {
            Ok(saved) => {
                self.renaming = false;
                self.name_override = user.map(|u| (u, saved.clone()));
                self.note(t("admin.bot.name.saved").to_owned(), false);
                self.bot_name
                    .update(cx, |input, cx| input.set_value(saved, window, cx));
            }
            Err(e) => self.name_error = Some(error_line(&e)),
        }
    }

    /// BotSection.tsx `refreshStatus`: reads the installation and the Bot's status again; a failed read says why.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) else {
            return;
        };
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        self.stop_rereads();
        self.card_note = None;
        drop(admin.refresh_status(community));
        let rx = admin.refresh_installation(community);
        self.run(rx, window, cx, |this, answer, _, _| {
            this.refreshing = false;
            if let Err(e) = answer {
                this.note(error_line(&e), true);
            }
        });
    }

    /// BotSection.tsx `disable`, after its danger confirm: the installation is disabled at the revision the page holds,
    /// and the card says how it went.
    ///
    /// No second factor is asked here (coordinator ruling, Task 20): the instance's disable route takes no step-up token,
    /// so a client-only step-up would check nothing. Server-side step-up for Bot disable is parked as a follow-up for
    /// Jonas (an API and server change).
    fn disable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.is_manager() {
            return;
        }
        let Some(installation) = self.installation() else {
            return;
        };
        self.disabling = false;
        self.stop_rereads();
        if let Some(answer) = recorded(|| "disable".to_owned(), cx) {
            self.disabled(answer);
            cx.notify();
            return;
        }
        let (Some(admin), Some(community)) = (self.admin(), self.ctx.community) else {
            return;
        };
        self.busy = true;
        let rx = admin.disable_installation(community, request_id(), installation.revision);
        self.run(rx, window, cx, |page, answer, _, _| {
            page.disabled(answer.map(|_| ()));
        });
    }

    fn disabled(&mut self, answer: Result<(), ClientError>) {
        self.busy = false;
        match answer {
            Ok(()) => {
                self.edited = None;
                self.landed = None;
                self.note(t("admin.bot.disabledNotice").to_owned(), false);
            }
            Err(e) => self.note(error_line(&e), true),
        }
    }

    /// Saves the capability switches (the draft's Save, or Enable), behind a fresh second factor. `enable`: the card's
    /// Enable, which says how it went in the card; the draft's Save says it in the settings footer.
    fn save_capabilities(&mut self, enable: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mask = self
            .edited
            .unwrap_or_else(|| starting_capabilities(self.installation().as_ref()));
        let (revision, id) = (self.installation().map(|i| i.revision), request_id());
        let Some(step_up) = cx.try_global::<StepUp>().cloned() else {
            if enable {
                self.note(t("admin.bot.stepUpMissing").to_owned(), true);
            } else {
                self.caps_error = Some(t("admin.bot.stepUpMissing").to_owned());
                draft_failed(&self.ctx);
            }
            cx.notify();
            return;
        };
        let this = cx.entity();
        // The save is on its way from the request: the footer stays busy (and its Saved or failed state follows the
        // save) while the step-up is asked. A step-up the person cancels drops its callback uncalled, and the guard
        // lets the draft go back to editable.
        self.asking.set(true);
        if enable {
            self.stop_rereads();
        }
        let guard = AskGuard {
            asking: self.asking.clone(),
            page: cx.entity().downgrade(),
            cx: cx.to_async(),
        };
        // Asked once this update ends: the ask may come from the page's own draw (the footer's Save), and a step-up that
        // answers at once must find the page free to update.
        window.defer(cx, move |window, cx| {
            (step_up.0)(
                Box::new(move |token, window, cx| {
                    this.update(cx, |page, cx| {
                        page.saving = true;
                        drop(guard);
                        if let Some(answer) = recorded(|| format!("configure {mask}"), cx) {
                            page.capabilities_saved(enable, (mask, revision), answer);
                            cx.notify();
                            return;
                        }
                        let (Some(admin), Some(community)) = (page.admin(), page.ctx.community)
                        else {
                            page.capabilities_saved(
                                enable,
                                (mask, revision),
                                Err(ClientError::Stopped),
                            );
                            return;
                        };
                        let rx = admin.configure_installation(community, id, revision, mask, token);
                        page.run(rx, window, cx, move |page, answer, _, _| {
                            page.capabilities_saved(enable, (mask, revision), answer.map(|_| ()));
                        });
                    });
                }),
                window,
                cx,
            );
        });
    }

    /// The capabilities' save answered. A landed mask stays on the switches until the state shows it (no frame of the
    /// old mask in between).
    fn capabilities_saved(
        &mut self,
        enable: bool,
        sent: (u64, Option<u64>),
        answer: Result<(), ClientError>,
    ) {
        self.saving = false;
        match answer {
            Ok(()) => {
                self.landed = Some(sent);
                self.caps_error = None;
                if enable {
                    self.note(t("admin.bot.enabledNotice").to_owned(), false);
                }
            }
            Err(e) if enable => self.note(error_line(&e), true),
            Err(e) => {
                self.caps_error = Some(error_line(&e));
                draft_failed(&self.ctx);
            }
        }
    }

    fn installation(&self) -> Option<Installation> {
        let community = self.ctx.community?;
        self.ctx
            .state
            .bot_admin
            .installation
            .get(&community)
            .cloned()
    }

    /// The Bot channels this member can view, as text channels with their names.
    fn bot_channels(&self) -> Vec<(ChannelId, String)> {
        let Some(community) = self.ctx.community else {
            return Vec::new();
        };
        let marked = self
            .ctx
            .state
            .bot_admin
            .catalog
            .get(&community)
            .and_then(|c| c.bot_channels.clone())
            .unwrap_or_default();
        self.ctx
            .state
            .channels
            .iter()
            .filter(|c| c.community_id == community && c.kind == 0 && marked.contains(&c.id))
            .map(|c| (c.id, c.name.clone()))
            .collect()
    }

    fn is_manager(&self) -> bool {
        super::is_manager(&self.ctx)
    }

    fn bot_name(&self) -> String {
        let Some(community) = self.ctx.community else {
            return t("serverSettings.bot.fallbackName").to_owned();
        };
        let user = self.installation().and_then(|i| i.user_id);
        if let Some((saved_for, saved)) = &self.name_override
            && Some(*saved_for) == user
        {
            return saved.clone();
        }
        self.ctx
            .state
            .members
            .get(&community)
            .and_then(|m| m.iter().find(|m| Some(m.user_id) == user))
            .map(|m| {
                if m.display.is_empty() {
                    m.username.clone()
                } else {
                    m.display.clone()
                }
            })
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| t("serverSettings.bot.fallbackName").to_owned())
    }
}

impl Render for BotPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        self.ensure_loaded();
        let manager = self.is_manager();
        let community = self.ctx.community;
        let installation = self.installation();
        let bot = self.bot_name();
        let server = community
            .and_then(|id| self.ctx.state.communities.iter().find(|c| c.id == id))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let enabled = installation.as_ref().is_some_and(|i| i.state != 4);

        // The settings guard's asks first, so the flags published below are the page's after them.
        let (save_asked, reset_asked) = take_asks(&self.asks);
        if reset_asked {
            self.edited = None;
            self.landed = None;
            self.caps_error = None;
        }
        if save_asked {
            self.save_capabilities(false, window, cx);
        }
        // A landed save leaves the switches once the state moved past the revision it was sent at.
        if let Some((_, sent_at)) = self.landed
            && installation.as_ref().map(|i| i.revision) != sent_at
        {
            self.landed = None;
            self.edited = None;
        }
        let mask = self
            .edited
            .unwrap_or_else(|| starting_capabilities(installation.as_ref()));
        // A Bot that is installed and not disabled saves its switches through the settings footer; before it is
        // enabled the switches are what Enable sends.
        let drafted = installation.as_ref().is_some_and(|i| i.state <= 3);
        let dirty = drafted
            && self.landed.is_none_or(|(landed, _)| landed != mask)
            && installation
                .as_ref()
                .is_some_and(|i| mask != i.capabilities);
        let asking = self.asking.get();
        publish_draft(&self.ctx, &self.asks, dirty, self.saving || asking, manager);
        let busy = self.busy || self.saving || asking;

        // A card outcome is said once; a Line note goes once the installation moves on; a restart note is said again
        // when the Bot picks the restart up.
        // An error is about the installation as it was: it goes once the state or revision moves on. An outcome stays
        // beside the live presence line (the line itself shows the state that came of it).
        if let Some(CardNote::Line {
            at, error: true, ..
        }) = &self.card_note
            && *at != installation.as_ref().map(|i| (i.state, i.revision))
        {
            self.card_note = None;
        }
        if let Some(CardNote::Restart { requested }) = self.card_note {
            let (text, done) = self.restart_text(requested);
            if done && !self.restart_done {
                self.restart_done = true;
                self.announce = Some((text, false));
            }
        }
        if let Some((text, error)) = self.announce.take() {
            if error {
                a11y::announce_now(text, window, cx);
            } else {
                a11y::announce(text, window, cx);
            }
        }

        // `{bot}`: the card, then the health line.
        let presence = match installation.as_ref() {
            None => t("admin.bot.status.unavailable").to_owned(),
            Some(i) if i.state == 3 => t("serverSettings.bot.online").to_owned(),
            Some(i) if i.state == 4 => t("serverSettings.bot.offline").to_owned(),
            Some(i) => t(state_key(i.state)).to_lowercase(),
        };
        let presence_line = match installation.as_ref() {
            None => t("admin.bot.none").to_owned(),
            Some(i) => match &i.version {
                Some(v) => tf(
                    "serverSettings.bot.cardVersion",
                    &[("presence", &presence), ("version", v)],
                ),
                None => tf("serverSettings.bot.card", &[("presence", &presence)]),
            },
        };
        // The last action's outcome sits beside the live presence line, never in its place.
        let card_hint = match &self.card_note {
            None => presence_line,
            Some(CardNote::Line { text, .. }) => format!("{presence_line} · {text}"),
            Some(CardNote::Restart { requested }) => {
                format!("{presence_line} · {}", self.restart_text(*requested).0)
            }
        };
        let mut card_rows: Vec<AnyElement> = Vec::new();
        {
            let menu = card_menu(
                self.bot_member().is_some(),
                manager,
                installation.as_ref(),
                &bot,
            );
            let picker = cx.entity();
            let mut row = SettingsRow::new("bot-glenn", bot.clone())
                .tag(t("serverSettings.bot.tag"))
                .hint(card_hint);
            if !menu.is_empty() {
                row = row.menu(
                    tf("serverSettings.bot.menu", &[("bot", &bot)]),
                    menu,
                    Some(&tf("serverSettings.bot.moreActions", &[("bot", &bot)])),
                    move |id, window, cx| {
                        picker.update(cx, |page, cx| page.menu_pick(id, window, cx));
                    },
                );
            }
            let this = cx.entity();
            if enabled {
                let target = installation.clone();
                row = row.child(
                    Button::new(
                        "bot-restart",
                        if self.restarting {
                            t("serverSettings.bot.restarting")
                        } else {
                            t("serverSettings.bot.restart")
                        },
                    )
                    .size(ButtonSize::SettingsRow)
                    .disabled(self.restarting || !manager)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        if let Some(i) = &target {
                            this.update(cx, |page, cx| page.restart(i, window, cx));
                        }
                    }),
                );
            } else {
                row = row.child(
                    Button::new("bot-enable", t("serverSettings.bot.enable"))
                        .variant(ButtonVariant::Accent)
                        .size(ButtonSize::SettingsRow)
                        .disabled(busy || !manager)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            this.update(cx, |page, cx| page.save_capabilities(true, window, cx));
                        }),
                );
            }
            card_rows.push(row.into_any_element());
        }
        let health = community
            .and_then(|id| self.ctx.state.bot_admin.catalog.get(&id))
            .and_then(|c| health_line(c).map(|line| (c.clone(), line)));
        if enabled && let Some((catalog, (key, since))) = health {
            let label = match since {
                Some(ts) => tf(key, &[("time", &crate::format::day_time(ts))]),
                None => t(key).to_owned(),
            };
            let mut row = SettingsRow::new("bot-health", label);
            if let Some(fingerprint) = &catalog.fingerprint {
                row = row.hint(tf("bot.key.fingerprint", &[("fingerprint", fingerprint)]));
            }
            card_rows.push(crate::screens::settings_reveal::anchored("bot-health", row));
        }

        // Capabilities: a draft the settings footer saves.
        let held = !manager
            || busy
            || installation
                .as_ref()
                .is_some_and(|i| i.state > 3 && i.state != 4);
        let not_ready = installation
            .as_ref()
            .is_some_and(|i| i.state > 3 && i.state != 4);
        let caps: Vec<AnyElement> = CAPABILITIES
            .iter()
            .map(|&(name, bit)| {
                let this = cx.entity();
                let label = t(&format!("serverSettings.bot.cap.{name}"));
                let hint = if matches!(name, "ban" | "kick" | "removal" | "warnings") {
                    t(&format!("settingsRedesign.bot.capHint.{name}"))
                } else {
                    t(&format!("serverSettings.bot.cap.{name}.hint"))
                };
                let row = SettingsRow::new(format!("bot-capability-{name}"), label)
                    .hint(hint)
                    .child(
                        Toggle::new(
                            format!("bot-capability-{name}-switch"),
                            label,
                            mask & bit != 0,
                        )
                        .disabled(held)
                        .on_change(move |on, _, cx| {
                            this.update(cx, |page, cx| {
                                let base = page.edited.unwrap_or_else(|| {
                                    starting_capabilities(page.installation().as_ref())
                                });
                                page.edited = Some(if on { base | bit } else { base & !bit });
                                cx.notify();
                            });
                        }),
                    );
                crate::screens::settings_reveal::anchored(cap_anchor(name), row)
            })
            .collect();
        let mut caps_group = SettingsGroup::new("bot-caps", t("settingsRedesign.bot.group.caps"))
            .note(if not_ready {
                tf("settingsRedesign.bot.notReady", &[("bot", &bot)])
            } else if !drafted {
                // No installation yet, or a disabled one: the switches are not saved on their own, Enable sends them.
                tf("settingsRedesign.bot.capsOnEnable", &[("bot", &bot)])
            } else {
                t("settingsRedesign.bot.capsNote").to_owned()
            })
            .card(caps);
        if let Some(error) = &self.caps_error {
            caps_group = caps_group.footnote(error.clone());
        }

        // Voice.
        let voice = SettingsGroup::new("bot-voice-group", t("settingsRedesign.bot.group.voice"))
            .card(vec![crate::screens::settings_reveal::anchored(
                "bot-voice",
                SettingsRow::new("bot-voice", t("serverSettings.bot.voice"))
                    .hint(tf("serverSettings.bot.voiceHint", &[("bot", &bot)]))
                    .child(crate::tracked_box(
                        "bot-voice-roles",
                        Button::new("bot-voice-roles-b", t("settingsRedesign.bot.editInRoles"))
                            .size(ButtonSize::SettingsRow)
                            .on_click(|_: &ClickEvent, window, cx| {
                                crate::screens::server_settings::open_section(
                                    crate::router::ServerSection::Roles,
                                    window,
                                    cx,
                                );
                            }),
                    )),
            )]);

        let intro = tf(
            "settingsRedesign.bot.intro",
            &[("bot", &bot), ("server", &server)],
        );
        let mut page = Section::new(section_head(
            t("settingsRedesign.nav.group.bot"),
            crate::screens::settings_map::label(
                crate::slots::SectionId::Server(crate::router::ServerSection::Bot),
                false,
            ),
            intro,
        ))
        // Tracked: the automation interface scrolls the page over the card, which is always on screen first.
        .block(crate::tracked_box(
            "bot-card",
            SettingsGroup::new("bot-card-group", bot.clone()).card(card_rows),
        ))
        .block(caps_group)
        .block(voice)
        .block(self.channels_group(enabled, manager, window, cx));
        if enabled && manager {
            page = page.block(crate::screens::settings_reveal::anchored_block(
                "bot-webhooks",
                self.webhooks_group(cx),
            ));
        }
        if let Some(status) = &self.status {
            page = page.paragraph(a11y::paragraph(
                status.clone(),
                div().pt_3().child(SharedString::from(status.clone())),
            ));
        }
        page.into_div()
            .id("settings-bot")
            .child(self.dialogs(window, cx))
    }
}

impl BotPage {
    /// Channels: the Bot channels (while the Bot is enabled), then the Releases channel row, which left the server's
    /// Channels for here (drawn from this page's own render: it reads the host's body).
    fn channels_group(
        &mut self,
        enabled: bool,
        manager: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let community = self.ctx.community;
        let needs = community
            .and_then(|id| self.ctx.state.bot_admin.needs_re_add.get(&id))
            .cloned()
            .unwrap_or_default();
        let mut rows: Vec<AnyElement> = Vec::new();
        if enabled {
            for (id, name) in self.bot_channels() {
                let stale = needs.contains(&id);
                let note = self
                    .re_add_note
                    .as_ref()
                    .filter(|(c, _)| *c == id)
                    .map(|(_, text)| text.clone());
                let mut row =
                    SettingsRow::new(format!("bot-channel-{}", id.hex()), format!("#{name}"))
                        .tag(t("bot.channel.badge"));
                if stale {
                    row = row.hint(note.unwrap_or_else(|| t("bot.channels.needsReAdd").to_owned()));
                } else if let Some(note) = note {
                    row = row.hint(note);
                }
                if stale && manager {
                    let this = cx.entity();
                    let adding = self.re_adding == Some(id);
                    row = row.child(
                        Button::new(
                            format!("bot-channel-{}-readd", id.hex()),
                            if adding {
                                t("bot.channels.reAdding")
                            } else {
                                t("bot.channels.reAdd")
                            },
                        )
                        .size(ButtonSize::SettingsRow)
                        .disabled(self.re_adding.is_some())
                        .on_click(move |_: &ClickEvent, window, cx| {
                            this.update(cx, |page, cx| page.re_add(id, window, cx));
                        }),
                    );
                }
                rows.push(row.into_any_element());
            }
        }
        if let Some(community) = community
            && let Some(releases) =
                crate::screens::server_settings::releases_row(community, window, cx)
        {
            rows.push(releases);
        }
        let mut group =
            SettingsGroup::new("bot-channels", t("settingsRedesign.bot.group.channels"))
                .note(t("settingsRedesign.bot.channelsNote"));
        if !rows.is_empty() {
            group = group.card(rows);
        }
        group.into_any_element()
    }

    /// Webhooks: "Create webhook" in the heading, one webhook per row.
    fn webhooks_group(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(community) = self.ctx.community else {
            return div().into_any_element();
        };
        let hooks = self.ctx.state.bot_admin.webhooks.get(&community).cloned();
        let channels = self.bot_channels();
        let name_of = |id: ChannelId| {
            channels
                .iter()
                .find(|(c, _)| *c == id)
                .map(|(_, n)| n.clone())
                .unwrap_or_default()
        };
        let no_channel = channels.is_empty();
        let this = cx.entity();
        let create = Button::new("bot-webhook-create", t("bot.webhooks.create"))
            .size(ButtonSize::SettingsRow)
            .disabled(no_channel)
            .on_click(move |_: &ClickEvent, _, cx| {
                this.update(cx, |page, cx| {
                    page.creating = true;
                    cx.notify();
                });
            });
        let mut group =
            SettingsGroup::new("bot-webhooks", t("settingsRedesign.bot.group.webhooks"))
                .right(create);
        if no_channel {
            group = group.note(t("bot.webhooks.needsChannel"));
        } else if hooks.as_ref().is_some_and(Vec::is_empty) {
            group = group.note(t("bot.webhooks.empty"));
        }
        let busy = self.busy;
        let rows: Vec<AnyElement> = hooks
            .unwrap_or_default()
            .into_iter()
            .map(|hook| {
                let id_hex = hex(&hook.webhook_id);
                let (toggle_page, rotate_page, delete_page) =
                    (cx.entity(), cx.entity(), cx.entity());
                let (for_toggle, for_rotate, for_delete) =
                    (hook.clone(), hook.clone(), hook.clone());
                SettingsRow::new(format!("bot-hook-{id_hex}"), hook.name.clone())
                    .hint(tf(
                        "bot.webhooks.posts",
                        &[("channel", &name_of(hook.channel_id))],
                    ))
                    .child(
                        Toggle::new(
                            format!("bot-hook-{id_hex}-everyone"),
                            t("bot.webhooks.allowEveryone"),
                            hook.allow_everyone,
                        )
                        .on_change(move |on, _, cx| {
                            let Some(admin) = toggle_page.read(cx).admin() else {
                                return;
                            };
                            let Some(community) = toggle_page.read(cx).ctx.community else {
                                return;
                            };
                            drop(admin.set_webhook_everyone(community, for_toggle.webhook_id, on));
                        }),
                    )
                    .child(
                        Button::new(
                            format!("bot-hook-{id_hex}-rotate"),
                            t("bot.webhooks.rotate"),
                        )
                        .size(ButtonSize::SettingsRow)
                        .disabled(busy)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            rotate_page.update(cx, |page, cx| page.rotate(&for_rotate, window, cx));
                        }),
                    )
                    .child(
                        Button::new(
                            format!("bot-hook-{id_hex}-delete"),
                            t("bot.webhooks.delete"),
                        )
                        .size(ButtonSize::SettingsRow)
                        .variant(ButtonVariant::Danger)
                        .disabled(busy)
                        .on_click(move |_: &ClickEvent, _, cx| {
                            delete_page.update(cx, |page, cx| {
                                page.deleting = Some(for_delete.clone());
                                cx.notify();
                            });
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        if !rows.is_empty() {
            group = group.card(rows);
        }
        if let Some(error) = &self.error {
            group = group.footnote(error.clone());
        }
        group.into_any_element()
    }

    /// The create dialog, the one-time address and the delete confirmation.
    fn dialogs(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let channels = self.bot_channels();
        let selected = self.channel.or_else(|| channels.first().map(|c| c.0));
        let options: Vec<(String, String)> = channels
            .iter()
            .map(|(id, n)| (id.hex(), format!("#{n}")))
            .collect();
        let option_refs: Vec<(&str, &str)> = options
            .iter()
            .map(|(v, l)| (v.as_str(), l.as_str()))
            .collect();
        let busy = self.busy;
        let (close_create, submit, pick, every) =
            (cx.entity(), cx.entity(), cx.entity(), cx.entity());
        let name_empty = self.name.read(cx).value().trim().is_empty();
        let create = Dialog::new(
            "bot-webhook-new",
            t("bot.webhooks.newTitle"),
            t("admin.cancel"),
        )
        .open(self.creating)
        .can_close(!busy)
        .initial_focus(InitialFocus::Dialog)
        .body(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(TextField::new(
                    "bot-webhook-name",
                    t("bot.webhooks.name"),
                    &self.name,
                ))
                .child(
                    Select::new(
                        "bot-webhook-channel",
                        t("bot.webhooks.channel"),
                        &option_refs,
                        selected.map(|c| c.hex()).unwrap_or_default(),
                    )
                    .on_change(move |value, _, cx| {
                        let id = value
                            .as_bytes()
                            .chunks(2)
                            .filter_map(|p| {
                                u8::from_str_radix(std::str::from_utf8(p).ok()?, 16).ok()
                            })
                            .collect::<Vec<u8>>();
                        if let Ok(id) = <[u8; 16]>::try_from(id) {
                            pick.update(cx, |page, cx| {
                                page.channel = Some(ChannelId(id));
                                cx.notify();
                            });
                        }
                    }),
                )
                .child(
                    Toggle::new(
                        "bot-webhook-everyone",
                        t("bot.webhooks.allowEveryone"),
                        self.allow_everyone,
                    )
                    .show_label(true)
                    .on_change(move |on, _, cx| {
                        every.update(cx, |page, cx| {
                            page.allow_everyone = on;
                            cx.notify();
                        });
                    }),
                ),
        )
        .footer(
            Button::new("bot-webhook-submit", t("bot.webhooks.create"))
                .variant(ButtonVariant::Accent)
                .disabled(busy || name_empty)
                .on_click(move |_: &ClickEvent, window, cx| {
                    submit.update(cx, |page, cx| page.create_webhook(window, cx));
                }),
        )
        .on_close(move |_, cx| {
            close_create.update(cx, |page, cx| {
                if !page.busy {
                    page.creating = false;
                    cx.notify();
                }
            });
        });

        // The one-time address: held in a zeroizing string while the dialog is open, dropped when it closes.
        let (done, copy) = (cx.entity(), cx.entity());
        let shown = self
            .shown
            .as_ref()
            .map(|(name, url)| (name.clone(), url.clone()));
        let copied = self.copied;
        let address = Dialog::new(
            "bot-webhook-address",
            t("bot.webhooks.addressTitle"),
            t("admin.cancel"),
        )
        .open(shown.is_some())
        .show_default_close(false)
        .body(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .child(t("bot.webhooks.urlOnce"))
                .child(SharedString::from(
                    shown
                        .as_ref()
                        .map(|(name, _)| name.clone())
                        .unwrap_or_default(),
                ))
                // The secret in an element of its own, built straight from the zeroizing string (one shared copy, no
                // intermediate `String`); see the module doc for what that copy leaves behind.
                .child(
                    shown
                        .as_ref()
                        .map(|(_, url)| SharedString::from(url.as_str()))
                        .unwrap_or_default(),
                ),
        )
        .footer(
            Button::new(
                "bot-webhook-copy",
                if copied {
                    t("bot.webhooks.copied")
                } else {
                    t("bot.webhooks.copy")
                },
            )
            .on_click(move |_: &ClickEvent, _, cx| {
                let url = copy.read(cx).shown.as_ref().map(|(_, url)| url.clone());
                if let Some(url) = url {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.as_str().to_owned()));
                    copy.update(cx, |page, cx| {
                        page.copied = true;
                        cx.notify();
                    });
                }
            }),
        )
        .footer(
            Button::new("bot-webhook-done", t("bot.webhooks.done"))
                .variant(ButtonVariant::Accent)
                .on_click(move |_: &ClickEvent, _, cx| {
                    done.update(cx, |page, cx| {
                        page.shown = None;
                        cx.notify();
                    });
                }),
        )
        .on_close({
            let close = cx.entity();
            move |_, cx| {
                close.update(cx, |page, cx| {
                    page.shown = None;
                    cx.notify();
                });
            }
        });

        let (confirm, close) = (cx.entity(), cx.entity());
        let deleting_name = self
            .deleting
            .as_ref()
            .map(|h| h.name.clone())
            .unwrap_or_default();
        let delete = ConfirmDialog::new(
            "bot-webhook-delete",
            t("bot.webhooks.delete"),
            tf("bot.webhooks.deleteBody", &[("name", &deleting_name)]),
            t("bot.webhooks.delete"),
            t("bot.webhooks.delete"),
            t("admin.cancel"),
        )
        .tone(Tone::Danger)
        .open(self.deleting.is_some())
        .busy(busy)
        .on_confirm(move |window, cx| confirm.update(cx, |page, cx| page.remove(window, cx)))
        .on_close(move |_, cx| {
            close.update(cx, |page, cx| {
                if !page.busy {
                    page.deleting = None;
                    cx.notify();
                }
            });
        });
        // The rename dialog (BotSection.tsx: `serverSettings.bot.rename.title`, the display-name field, Save bot name).
        let (save, close_rename) = (cx.entity(), cx.entity());
        let mut field = TextField::new(
            "bot-display-name",
            t("admin.bot.name.label"),
            &self.bot_name,
        );
        if let Some(e) = &self.name_error {
            field = field.error(e.clone());
        }
        let draft_empty = self.bot_name.read(cx).value().trim().is_empty();
        let rename = Dialog::new(
            "bot-rename",
            tf(
                "serverSettings.bot.rename.title",
                &[("bot", &self.bot_name())],
            ),
            t("admin.cancel"),
        )
        .open(self.renaming)
        .initial_focus(InitialFocus::Handle(gpui::Focusable::focus_handle(
            &self.bot_name,
            cx,
        )))
        .body(field)
        .footer(
            Button::new("bot-rename-save", t("admin.bot.name.save"))
                .variant(ButtonVariant::Accent)
                .size(ButtonSize::Dialog)
                .disabled(busy || draft_empty)
                .on_click(move |_: &ClickEvent, window, cx| {
                    save.update(cx, |page, cx| page.save_name(window, cx));
                }),
        )
        .on_close(move |_, cx| {
            close_rename.update(cx, |page, cx| {
                page.renaming = false;
                page.name_error = None;
                cx.notify();
            });
        });
        // Disable confirms in the danger tone, then sends (no second factor: the instance's disable takes none).
        let (go, keep) = (cx.entity(), cx.entity());
        let server = self
            .ctx
            .community
            .and_then(|id| self.ctx.state.communities.iter().find(|c| c.id == id))
            .map(|c| c.name.clone())
            .unwrap_or_default();
        let disable = ConfirmDialog::new(
            "bot-disable",
            tf(
                "settingsRedesign.bot.disable.title",
                &[("bot", &self.bot_name())],
            ),
            tf("settingsRedesign.bot.disable.body", &[("server", &server)]),
            t("settingsRedesign.bot.disable.confirm"),
            t("settingsRedesign.bot.disable.confirm"),
            t("admin.cancel"),
        )
        .tone(Tone::Danger)
        .open(self.disabling)
        .busy(busy)
        .on_confirm(move |window, cx| go.update(cx, |page, cx| page.disable(window, cx)))
        .on_close(move |_, cx| {
            keep.update(cx, |page, cx| {
                if !page.busy {
                    page.disabling = false;
                    cx.notify();
                }
            });
        });
        div()
            .child(create)
            .child(address)
            .child(delete)
            .child(rename)
            .child(disable)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[test]
    fn the_capability_rows_are_the_ten_of_the_bot_page_in_its_order() {
        let names: Vec<&str> = CAPABILITIES.iter().map(|c| c.0).collect();
        assert_eq!(
            names,
            [
                "music",
                "polls",
                "reminders",
                "welcome",
                "roles",
                "announcements",
                "warnings",
                "removal",
                "kick",
                "ban"
            ]
        );
        let all = CAPABILITIES.iter().fold(0u64, |mask, c| mask | c.1);
        assert_eq!(
            all,
            (1 << 10) - 1,
            "ten distinct bits under the instance's mask bound"
        );
        assert_eq!(
            CAPABILITIES.iter().map(|c| c.1.count_ones()).sum::<u32>(),
            10
        );
        // Every row has its label and hint in the strings.
        for (name, _) in CAPABILITIES {
            assert!(
                crate::strings::try_t(&format!("serverSettings.bot.cap.{name}")).is_some(),
                "{name}"
            );
            assert!(
                crate::strings::try_t(&format!("serverSettings.bot.cap.{name}.hint")).is_some(),
                "{name}"
            );
        }
    }

    #[test]
    fn a_first_enable_offers_polls_and_reminders_on_and_an_installation_keeps_its_mask() {
        assert_eq!(starting_capabilities(None), (1 << 8) | (1 << 9));
        let installation = Installation {
            id: [1; 16],
            state: 4,
            revision: 2,
            user_id: None,
            capabilities: 0b11,
            updated_at: 0,
            restart_requested: 0,
            restart_handled: 0,
            version: None,
            music_volume: 50,
            music_idle_minutes: 15,
        };
        assert_eq!(starting_capabilities(Some(&installation)), 0b11);
    }

    #[test]
    fn the_status_names_follow_the_installation_state() {
        assert_eq!(state_key(0), "admin.bot.status.pending");
        assert_eq!(state_key(2), "admin.bot.status.joining");
        assert_eq!(state_key(3), "admin.bot.status.ready");
        assert_eq!(state_key(4), "admin.bot.status.disabled");
        assert_eq!(state_key(5), "admin.bot.status.failed");
    }

    #[test]
    fn http_statuses_and_hostile_codes_read_as_botsection_reads_them() {
        let forbidden = t("admin.bot.error.forbidden");
        let conflict = t("admin.bot.error.conflict");
        // BotSection.tsx errorMessage: a 403 is forbidden, a 409 a conflict, whatever the code.
        assert_eq!(
            error_line(&ClientError::Sync("E_WHATEVER (403)".into())),
            forbidden
        );
        assert_eq!(
            error_line(&ClientError::Sync("E_WHATEVER (409)".into())),
            conflict
        );
        // A code that is not `[A-Z0-9_]{1,32}` is shown as E_UNKNOWN.
        assert_eq!(
            error_line(&ClientError::Sync("<script>alert(1)</script>".into())),
            tf("admin.bot.error.other", &[("code", "E_UNKNOWN")])
        );
        let long = "E".repeat(33);
        assert_eq!(refusal_of(&ClientError::Sync(long)).0, "E_UNKNOWN");
        // A request that could not be sent reads as every dialog's unreachable-server copy.
        assert_eq!(
            error_line(&ClientError::Network("down".into())),
            "Couldn’t reach the server. Try again."
        );
    }

    #[test]
    fn a_refusal_reads_as_the_managers_not_the_codes() {
        assert_eq!(
            error_line(&ClientError::Sync("E_FORBIDDEN".into())),
            t("admin.bot.error.forbidden")
        );
        assert_eq!(
            error_line(&ClientError::Sync("E_CONFLICT".into())),
            t("admin.bot.error.conflict")
        );
        assert_eq!(
            error_line(&ClientError::Sync("E_SOMETHING".into())),
            tf("admin.bot.error.other", &[("code", "E_SOMETHING")])
        );
    }

    fn page(cx: &mut TestAppContext) -> (Entity<BotPage>, &mut gpui::VisualTestContext) {
        cx.update(crate::install);
        cx.add_window_view(|window, cx| BotPage::new(SlotCx::default(), window, cx))
    }

    /// The one-time address: held while its dialog is open and gone when it closes.
    #[gpui::test]
    fn the_webhook_address_is_dropped_when_its_dialog_closes(cx: &mut TestAppContext) {
        let (page, cx) = page(cx);
        page.update(cx, |p, cx| {
            p.shown = Some((
                "CI".to_owned(),
                Zeroizing::new("https://dilla.test/hooks/a/SECRET".to_owned()),
            ));
            cx.notify();
        });
        cx.run_until_parked();
        assert!(
            page.read_with(cx, |p, _| p.shown.is_some()),
            "the address shows once it is made"
        );
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        assert!(
            page.read_with(cx, |p, _| p.shown.is_none()),
            "Escape closes the dialog and drops the address"
        );
    }
}
