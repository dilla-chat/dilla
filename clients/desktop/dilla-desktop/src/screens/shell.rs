//! The desktop shell (packages/ui AppShell, Signal §5.1): the top bar over the server rail, the sidebar (the channel
//! list above the user panel) and the main column (the channel header, the message log, the composer), with the aside a
//! slot guest draws on its right. The panes' widths are the person's (a splitter each; widths and folded categories are
//! kept in prefs, `layout.*`); the shell keeps the route history. Sizes come from the web CSS (AppShell.css, TopBar.css,
//! CommunityRail.css, UserPanel.css, ChannelHeader.css) and Task 6's components.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::notify;
use dilla_client::features::sending::Post;
use dilla_client::prefs::{LayoutPrefs, Prefs};
use dilla_client::state::{AppState, Channel, ChannelId, CommunityId, ConnectionStatus, MessageId};
use gpui::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, MouseButton, MouseMoveEvent, MouseUpEvent, ParentElement,
    Pixels, Point, Render, ScrollHandle, SharedString, Styled, Subscription, Window, div,
};

use dilla_desktop_ui::a11y::{Accessible, Role};
use dilla_desktop_ui::components::action_menu::{ActionMenu, MenuItem};
use dilla_desktop_ui::components::dialog::Dialog;
use dilla_desktop_ui::components::shell::panes::{
    ASIDE_DEFAULT_MEMBERS, ASIDE_DEFAULT_THREAD, COLUMN_FROM, SIDEBAR_DEFAULT, range,
};
use dilla_desktop_ui::components::shell::{
    Pane, PaneInput, Panes, Splitter, SplitterKey, clamp_panes,
};
use dilla_desktop_ui::tokens::{color, font, layout, text};

pub mod keys;
pub mod resize;
pub mod window;

/// A preference that could not be kept is logged (the layout still works for this run).
fn warn(what: &str, result: Result<(), dilla_client::prefs::PrefsError>) {
    if let Err(e) = result {
        log::warn!("dilla: {what} was not kept ({})", e.code());
    }
}

/// Shell.tsx `loadEarlier` (1029-1042): the log of `channel` is busy while the client reads its longer page; a failure is
/// the command error toast in `window` (the web's `report`). A shell without a client (fixtures) only redraws.
fn load_earlier(
    client: Option<Rc<Client>>,
    channel: ChannelId,
    ui: gpui::Entity<MessageUi>,
    window: gpui::WindowId,
) -> timeline::OnEarlier {
    Rc::new(move |cx| {
        let Some(client) = &client else {
            return;
        };
        ui.update(cx, |u, cx| {
            u.loading_earlier = Some(channel);
            cx.notify();
        });
        let answer = client.load_earlier(channel);
        let ui = ui.clone();
        cx.spawn(async move |cx| {
            let failed = crate::screens::messages::actions::failure_code(&answer.await);
            cx.update(|cx| {
                ui.update(cx, |u, cx| {
                    if u.loading_earlier == Some(channel) {
                        u.loading_earlier = None;
                    }
                    cx.notify();
                });
                crate::screens::messages::actions::report_failure(window, failed, cx);
            });
        })
        .detach();
    })
}

/// A button's handler: it gets the window and the app.
pub type Action = Rc<dyn Fn(&mut Window, &mut gpui::App)>;
/// A server tile's handler.
pub type PickServer = Rc<dyn Fn(CommunityId, &mut Window, &mut gpui::App)>;

use crate::router::{History, Route, UserSection};
use crate::screens::composer::{Composer, Sent};
use crate::screens::dms::names::dm_title;
use crate::screens::header::{self, AsideKind};
use crate::screens::messages::ui::MessageUi;
use crate::screens::search::{self, NavOutcome, Navigate, SearchEnv};
use crate::screens::settings_host::MessageAt;
use crate::screens::shell_parts::{Part, Parts};
use crate::screens::user_settings::devices::root_mismatch_line;
use crate::screens::voice::panel::{self, PanelLabel};
use crate::screens::{
    FocusNext, FocusPrevious, channel_list, dms, rail, server_settings, timeline, titlebar,
    user_panel,
};
use crate::slots::{self, SlotCx};
use crate::strings::{t, tf};

/// The clock and zone message times are drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clock {
    /// The system clock, the local zone.
    Local,
    /// A fixed `now` (unix seconds), in UTC or the local zone: fixtures and tests.
    Fixed { now: u64, utc: bool },
}

impl Clock {
    pub fn now(self) -> u64 {
        match self {
            Self::Local => std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            Self::Fixed { now, .. } => now,
        }
    }

    /// Now by the instance's clock, which decides when something ends that the instance set (a timeout). A fixture's frozen
    /// clock is the instance's too.
    pub fn instance_now(self, client: Option<&Client>) -> u64 {
        let ahead_s = match (self, client) {
            (Self::Local, Some(client)) => client.messages().server_ahead_s(),
            _ => 0,
        };
        self.now().saturating_add_signed(ahead_s)
    }

    /// The offset this clock's zone has at `secs`: UTC under a fixture's frozen clock, else the local zone's.
    pub fn offset(self, secs: i64) -> jiff::tz::Offset {
        match self {
            Self::Fixed { utc: true, .. } => jiff::tz::Offset::UTC,
            _ => crate::format::local_zone(secs),
        }
    }

    fn at(self, ts: u64) -> jiff::civil::DateTime {
        let secs = i64::try_from(ts).unwrap_or(i64::MAX);
        crate::format::wall_clock(secs, self.offset(secs))
    }

    /// The day `ts` falls on in this clock's zone, as a day count.
    pub fn day(self, ts: u64) -> i64 {
        crate::format::day_number(self.at(ts).date())
    }

    /// `ts` in this clock's zone, formatted by `f`.
    pub fn format(self, ts: u64, f: impl FnOnce(jiff::civil::DateTime) -> String) -> String {
        f(self.at(ts))
    }
}

/// Whether the viewer may edit `community`'s channels (Shell.tsx `canManageChannels`): the access read once it landed,
/// the owner's say until then.
/// The safety code of the call this device is in at `channel` (Shell.tsx `callCodeOf`), once the call is joined.
fn call_code_of(state: &AppState, channel: ChannelId) -> Option<String> {
    crate::screens::voice::joined(state, channel)
        .then(|| state.voice.call.code.clone())
        .flatten()
}

fn can_manage_channels(state: &AppState, community: CommunityId) -> bool {
    let access = dilla_client::state::server_admin::access_in(state, community);
    if access.loaded {
        return access.manage_channels;
    }
    state
        .communities
        .iter()
        .any(|k| k.id == community && Some(k.owner) == state.account.user_id)
}

/// A pane drag in progress: where the pointer went down and the width the pane had then.
#[derive(Clone, Copy, Debug)]
struct Drag {
    pane: Pane,
    start_x: f32,
    start_width: f32,
}

/// A hairline's width: the aside's border-left (`.d-app-shell__aside`).
const HAIRLINE_W: f32 = 1.0;
/// The Chat button has its word beside a stage at least this wide; the title needs the room on a narrower one.
const CHAT_WORD_FROM: f32 = 430.0;

/// The width a drag asks for: the pointer's travel since it went down, in the pane's own direction (the aside's splitter
/// is on its left edge, so moving left widens it).
fn dragged_width(drag: Drag, x: f32) -> f32 {
    let sign = if drag.pane == Pane::Sidebar {
        1.0
    } else {
        -1.0
    };
    drag.start_width + sign * (x - drag.start_x)
}

/// A row's context menu: which channel, and where it opens.
#[derive(Clone, Copy, Debug)]
struct ChannelMenu {
    channel: ChannelId,
    at: Point<Pixels>,
}

/// The shell went to `/settings/<section>` (the title bar's gear, Ctrl+,, a DM banner's Privacy or Devices): the app
/// opens the user settings host over the shell (Task 1b's `AppView::open_route`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSettings(pub Route);

impl gpui::EventEmitter<OpenSettings> for ShellView {}

/// The shell went to a settings route at an anchor (the sync prompt's Turn on sync: `/settings/sync`, Devices & sync at
/// its Sync group): the app opens the settings there (`AppView::open_route_at`, plan 2026-12-17 Task 6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenSettingsAt(pub Route, pub &'static str);

impl gpui::EventEmitter<OpenSettingsAt> for ShellView {}

/// The shell: the signed-in client's state and what the person has selected.
pub struct ShellView {
    state: Arc<AppState>,
    client: Option<Rc<Client>>,
    community: Option<CommunityId>,
    channel: Option<ChannelId>,
    clock: Clock,
    /// The open log's newest message already read out or already there when it opened (Package 11's arrivals).
    heard: Option<(ChannelId, String)>,
    /// The call as last read out (Package 11): where, and the microphone and sound switches.
    heard_call: Option<CallHeard>,
    /// Whether the recovery data that is not this account's has been read out (once, until it is right again).
    heard_root_mismatch: bool,
    composer: Entity<Composer>,
    log: ScrollHandle,
    /// The log follows its end (new messages scroll into view) until the person scrolls up.
    pinned: bool,
    focus: FocusHandle,
    /// The routes this window visited (router.ts's history).
    history: History,
    /// The instance's preferences; none while a fixture is drawn.
    prefs: Option<Prefs>,
    /// The pane widths the person chose (`layout.*`), shown clamped to the window.
    widths: LayoutPrefs,
    /// Hex ids of the folded categories (`layout.*`). Muted channels are the notify area's account setting
    /// (`notify.mute.channel.<id>`, Task 22), read from `prefs` on every draw.
    collapsed: HashSet<String>,
    drag: Option<Drag>,
    /// The aside that is open beside the main column.
    aside: Option<AsideKind>,
    /// The aside beside a voice channel's stage, closed at first. A text channel's keeps its own state.
    stage_aside: Option<AsideKind>,
    /// What had the focus when the stage's aside opened: it gets it back.
    aside_from: Option<gpui::WeakFocusHandle>,
    /// Around the stage's aside, as last drawn.
    aside_focus: FocusHandle,
    /// What had the keyboard before a press of the mouse on the aside or on its button in the title bar, and what the
    /// press gave it to.
    before_press: Option<[gpui::WeakFocusHandle; 2]>,
    /// The window was wide enough for a column aside at the last draw.
    was_wide: bool,
    /// The window got narrow with the stage's aside open: it closes, once nothing in it asks a question.
    narrow_due: bool,
    menu: Option<ChannelMenu>,
    /// The channel list head's server menu (the ⌄) is open.
    server_menu_open: bool,
    /// The user panel's status menu is open (UserPanel.tsx `menuOpen`).
    status_menu_open: bool,
    /// The last status choice was refused (UserPanel.tsx `error`: `presence.error` under the panel).
    status_error: bool,
    /// Something is drawn over the shell (the channel menu, a dialog or another overlay of `slots::overlays`), as of the
    /// last frame: Ctrl+K does not open the search palette over it (the web's guard; Task 23).
    overlay_open: bool,
    /// The Home/DMs view is shown (`/dm`, `/dm/<id>`): the sidebar is the DM list (13) and `channel` is the open DM.
    dm_view: bool,
    /// The mentions inbox is shown (`/activity`): the main column is the inbox and no conversation is open.
    activity_view: bool,
    /// Ctrl+Shift+Enter held down starts the DM call once (review L m3).
    call_key: keys::RepeatLatch,
    /// The same for the member list's chord.
    members_key: keys::RepeatLatch,
    /// And for the threads' and the chat's.
    threads_key: keys::RepeatLatch,
    /// This device's microphone and speakers, as the panel's buttons last set them (the voice area owns the call).
    mic_off: bool,
    deaf: bool,
    sidebar_splitter: FocusHandle,
    aside_splitter: FocusHandle,
    /// The header's Threads button, which the thread list and the thread pane give the focus back to when they close.
    threads_button: FocusHandle,
    /// The Members button, of a text channel's header and of a stage's title bar.
    members_button: FocusHandle,
    /// The Chat button of a stage's title bar.
    chat_button: FocusHandle,
    /// The shipping window: the title bar draws the window's own controls.
    controls: bool,
    /// The text channel last opened in each server: the AFK page's Come back returns there (Shell.tsx `lastText`).
    last_text: HashMap<CommunityId, ChannelId>,
    /// The servers whose access this shell asked the client to read (Shell.tsx's worker reads it on every community select;
    /// once per server here), so the row menu's Edit channel follows the permissions, not only the owner fallback.
    access_asked: HashSet<CommunityId>,
    /// The channel edit dialog a row menu's Edit channel opened: the server settings' own channel body, drawn over the
    /// conversation (Shell.tsx `ChannelEditFlow`). Dropped when its dialog closes.
    channel_edit: Option<Entity<server_settings::body::Body>>,
    /// The voice row whose call code is shown (Shell.tsx `codeFor`): the row menu's "call code" opens it, and it closes
    /// with the call.
    code_for: Option<ChannelId>,
    /// The window this shell is drawn in: the voice area keeps its state per window (one per instance).
    window_id: gpui::WindowId,
    /// The sidebar, the conversation and the stage as views of their own ([`crate::screens::shell_parts`]).
    parts: Parts,
    /// Every notify of the shell notifies its parts (set up at the first draw, where the shell's entity is alive).
    parts_observed: Option<Subscription>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ShellView {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ShellView {
    /// Writes the composer's draft now ([`Composer::flush_draft`]).
    pub fn flush_draft(&self, cx: &mut gpui::App) {
        self.composer
            .update(cx, |composer, cx| composer.flush_draft(cx));
    }

    /// Tests: the composer's field (Task 28's cross-area tests type into it as a person does).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn composer_focus(&self, cx: &gpui::App) -> FocusHandle {
        gpui::Focusable::focus_handle(self.composer.read(cx), cx)
    }

    /// Tests: the composer, whose `Sent` says what a send posts.
    #[cfg(feature = "test-hooks")]
    pub fn composer(&self) -> Entity<Composer> {
        self.composer.clone()
    }

    /// Tests: what the composer's field holds.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn composer_value(&self, cx: &gpui::App) -> String {
        self.composer.read(cx).value(cx).to_string()
    }

    /// Tests (the automation command `connection <status>`): the gateway's status as the shell draws it. `reconnecting` is
    /// the link that dropped and is being made again (`ConnectionStatus::Offline`: the link banner's "Offline.
    /// Reconnecting…", which the web draws when the browser loses its network); `connecting` and `online` are the others.
    #[cfg(feature = "test-hooks")]
    pub fn simulate_connection(
        &mut self,
        status: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let status = match status {
            "reconnecting" => ConnectionStatus::Offline,
            "connecting" => ConnectionStatus::Connecting,
            "online" => ConnectionStatus::Online,
            other => return Err(format!("unknown connection status `{other}`")),
        };
        let mut state = (*self.state).clone();
        state.connection.status = status;
        self.set_state(Arc::new(state), cx);
        Ok(())
    }

    /// Tests (the automation command `own-speaking on|off`): this device is in the voice slice's speaking set, so the user
    /// panel's avatar draws its speaking ring as while the microphone is heard.
    #[cfg(feature = "test-hooks")]
    pub fn simulate_own_speaking(
        &mut self,
        on: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let mut state = (*self.state).clone();
        // A fixture signs in no device: the call's own participant is this one.
        let own = state.voice.call.channel.and_then(|c| {
            state
                .voice
                .participants(c)
                .iter()
                .find(|p| p.own)
                .map(|p| p.device_id)
        });
        let device = state
            .account
            .device_id
            .or(own)
            .ok_or_else(|| "this window has no device".to_owned())?;
        state.account.device_id = Some(device);
        if on {
            state.voice.speaking.insert(device);
        } else {
            state.voice.speaking.remove(&device);
        }
        self.set_state(Arc::new(state), cx);
        Ok(())
    }

    /// Tests (the automation command `attach <name> <bytes>`): a file of `bytes` bytes joins the open channel's tray as the
    /// pick of a person would in a window with no client: a file over the cap (attachments `ATTACHMENT_CAP`) is refused in the
    /// tray (its card says "Over 25 MB") and raises the toast, as `attachments::ui::attach` does with a client. There is
    /// nothing in it to clean: a picture of a kind the app draws comes as cleaned, any other file as not.
    #[cfg(feature = "test-hooks")]
    pub fn simulate_attach(
        &mut self,
        window: gpui::WindowId,
        name: &str,
        bytes: u64,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        use dilla_client::features::attachments::{RENDERABLE_IMAGE, mime_of};
        use dilla_client::state::attachments::{Cleaning, TrayItem, TrayPhase};
        let channel = self
            .channel
            .ok_or_else(|| "no channel is open".to_owned())?;
        let over = crate::screens::attachments::over_the_cap(bytes);
        let in_tray = self.state.attachments.tray(channel).len();
        let mut state = (*self.state).clone();
        let tray = state.attachments.trays.entry(channel).or_default();
        let id = format!("fixture-{}", tray.len() + 1);
        tray.push(TrayItem {
            id,
            name: name.to_owned(),
            size: bytes,
            mime: mime_of(name).to_owned(),
            image: false,
            phase: if over {
                TrayPhase::Failed
            } else {
                TrayPhase::Ready
            },
            reason: if over {
                "E_ATTACHMENT_TOO_LARGE".to_owned()
            } else {
                String::new()
            },
            cleaning: (!over).then(|| match RENDERABLE_IMAGE.contains(&mime_of(name)) {
                true => Cleaning::Cleaned,
                false => Cleaning::NotCleaned { picture: false },
            }),
        });
        self.set_state(Arc::new(state), cx);
        if crate::screens::attachments::raises_over_cap_toast(&[bytes], in_tray) {
            dilla_desktop_ui::components::toast::show_error_toast_in(
                Some(window),
                crate::strings::t("shell.tray.overLimitToast"),
                cx,
            );
        }
        Ok(())
    }

    pub fn new(
        state: Arc<AppState>,
        client: Option<Rc<Client>>,
        channel: Option<ChannelId>,
        clock: Clock,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| Composer::new(window, cx));
        let sent = cx.subscribe(&composer, |this: &mut Self, _, sent: &Sent, cx| {
            this.send(sent, cx);
        });
        let prefs = client.as_ref().map(|c| c.prefs());
        let (widths, collapsed) = match &prefs {
            Some(p) => (
                LayoutPrefs::read(p),
                LayoutPrefs::ids(p, LayoutPrefs::COLLAPSED)
                    .into_iter()
                    .collect(),
            ),
            None => Default::default(),
        };
        let mut this = Self {
            state,
            client,
            community: None,
            channel,
            clock,
            composer,
            log: ScrollHandle::new(),
            pinned: true,
            focus: cx.focus_handle(),
            history: History::new(Route::Root),
            prefs,
            widths,
            collapsed,
            drag: None,
            aside: None,
            stage_aside: None,
            aside_from: None,
            aside_focus: cx.focus_handle(),
            before_press: None,
            was_wide: false,
            narrow_due: false,
            menu: None,
            server_menu_open: false,
            status_menu_open: false,
            status_error: false,
            overlay_open: false,
            dm_view: false,
            activity_view: false,
            call_key: keys::RepeatLatch::default(),
            members_key: keys::RepeatLatch::default(),
            threads_key: keys::RepeatLatch::default(),
            heard: None,
            heard_call: None,
            heard_root_mismatch: false,
            mic_off: false,
            deaf: false,
            sidebar_splitter: cx.focus_handle().tab_stop(true),
            aside_splitter: cx.focus_handle().tab_stop(true),
            threads_button: cx.focus_handle().tab_stop(true),
            members_button: cx.focus_handle().tab_stop(true),
            chat_button: cx.focus_handle().tab_stop(true),
            controls: false,
            last_text: HashMap::new(),
            access_asked: HashSet::new(),
            channel_edit: None,
            code_for: None,
            window_id: window.window_handle().window_id(),
            parts: Parts::new(cx.weak_entity(), cx),
            parts_observed: None,
            _subscriptions: vec![sent],
        };
        // The DM area (13) follows the instance from the shell's start (the DM list, the trust slice), whatever the shell
        // first shows: a person who never opens the DMs still has their list (the Home tile's counts, the ring gate).
        if let Some(client) = &this.client {
            client.dms().start();
        }
        this.settle_selection(cx);
        // The voice area's hooks read this state and client (17).
        crate::screens::voice::sync(this.window_id, this.state.clone(), this.client.as_ref(), cx);
        let route = this.current_route();
        this.history = History::new(route);
        this.log.scroll_to_bottom();
        this
    }

    /// The AFK page's Come back (Shell.tsx `onLeaveAfk`, `textChannelHere`): the server's text channel last opened when
    /// this person can send in it, else the first one in list order they can send in; with none the page stays.
    pub fn leave_afk(&mut self, cx: &mut Context<Self>) {
        let Some(community) = self.community else {
            return;
        };
        let state = self.state.clone();
        // Shell.tsx `canSendIn`: a plain text channel whose group is readable; unknown bits (a slice still loading)
        // behave as the composer does, sending is not refused here.
        let can_send = |c: &Channel| {
            c.kind == 0
                && c.mode == 0
                && c.group != dilla_client::state::ChannelGroupState::Unsupported
                && dilla_client::features::roles::viewer_channel_bits(&state, c.id)
                    .is_none_or(|b| b & dilla_client::state::threads::SEND_MESSAGES != 0)
        };
        let ordered = channel_list::ordered(&state, community);
        let last = self.last_text.get(&community).copied();
        let to = ordered
            .iter()
            .find(|c| Some(c.id) == last && can_send(c))
            .or_else(|| ordered.iter().find(|c| can_send(c)))
            .map(|c| c.id);
        if let Some(to) = to {
            self.select(to, cx);
        }
    }

    /// The running client this shell shows (`None` for a fixture).
    /// Test hook: how many times each part drew, `(sidebar, main)`; a stage counts as the main part
    /// ([`crate::screens::shell_parts`]).
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn part_renders(&self, cx: &gpui::App) -> (u64, u64) {
        self.parts.renders(cx)
    }

    /// Test hook: the sidebar alone is drawn again, as a hover in it or the voice dock's pulse does.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn redraw_sidebar_for_tests(&self, cx: &mut gpui::App) {
        cx.notify(self.parts.sidebar.entity_id());
    }

    /// Test hook: how many times this view drew.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn shell_renders(&self) -> u64 {
        self.parts.shell_renders()
    }

    /// Whether the message field has the focus.
    #[cfg(test)]
    pub(crate) fn composer_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        gpui::Focusable::focus_handle(self.composer.read(cx), cx).is_focused(window)
    }

    /// Test hook: the log's scroll.
    #[cfg(any(test, feature = "test-hooks"))]
    pub fn log_scroll(&self) -> ScrollHandle {
        self.log.clone()
    }

    pub fn client(&self) -> Option<&Rc<Client>> {
        self.client.as_ref()
    }

    /// Draws the window's own controls in the title bar (the shipping window; a fixture has none).
    pub fn with_controls(mut self, controls: bool) -> Self {
        self.controls = controls;
        self
    }

    /// Keeps and reads the layout (pane widths, folded categories, muted channels) in `prefs`: what a running client's own
    /// preferences do, for a shell built without a client.
    pub fn with_prefs(mut self, prefs: Prefs) -> Self {
        self.widths = LayoutPrefs::read(&prefs);
        self.collapsed = LayoutPrefs::ids(&prefs, LayoutPrefs::COLLAPSED)
            .into_iter()
            .collect();
        self.prefs = Some(prefs);
        self
    }

    /// A new state from the client.
    pub fn set_state(&mut self, state: Arc<AppState>, cx: &mut Context<Self>) {
        let grew = self.channel.is_some_and(|c| {
            let rows = |s: &AppState| (s.timelines.contains_key(&c), s.log_items(c).count());
            rows(&state) != rows(&self.state)
        });
        crate::screens::voice::sync(self.window_id, state.clone(), self.client.as_ref(), cx);
        raise_restore_gaps_toast(&self.state.restore, &state.restore, self.window_id, cx);
        self.state = state;
        self.settle_selection(cx);
        // Only a settle the state drove (the server list landing after a `Root` start, a deleted server) rewrites the
        // head: the member list draws on a channel route. The person's own navigation settles through `pick_community`
        // and `select`, which push the entry they came from, so those never replace. `replace`, so Back doesn't land
        // on an empty root.
        let settled = self.current_route();
        if matches!(self.history.current(), Route::Root | Route::Channel { .. })
            && *self.history.current() != settled
        {
            self.history.replace(settled);
        }
        if let Some(body) = &self.channel_edit {
            let (state, client) = (self.state.clone(), self.client.clone());
            body.update(cx, |b, cx| b.sync(state, client, cx));
        }
        if grew {
            self.pinned = true;
        }
        self.parts.notify(cx);
        cx.notify();
    }

    /// Keeps the selection valid: the first community, and its first text channel when none is chosen (the web opens a
    /// server on its first channel).
    fn settle_selection(&mut self, cx: &mut Context<Self>) {
        // The inbox opens no conversation under it.
        if self.activity_view {
            return;
        }
        // The DM view keeps its own selection (a DM is no channel of a server); the composer reads "Message {name}".
        if self.dm_view {
            let target: SharedString = self
                .channel
                .and_then(|c| self.state.dms.get(c))
                .map_or_else(String::new, |d| dm_title(&self.state, d))
                .into();
            let slots = self.slot_cx();
            self.composer.update(cx, |composer, cx| {
                composer.set_slots(slots);
                composer.set_target(target, cx);
            });
            return;
        }
        if let Some(channel) = self.channel.and_then(|c| self.state.channel(c)) {
            self.community = Some(channel.community_id);
        }
        if self
            .community
            .is_none_or(|c| !self.state.communities.iter().any(|k| k.id == c))
        {
            self.community = self.state.communities.first().map(|c| c.id);
        }
        self.read_access(cx);
        let valid = self
            .channel
            .and_then(|c| self.state.channel(c))
            .is_some_and(|c| Some(c.community_id) == self.community);
        if !valid {
            let first = self.community.and_then(|community| {
                channel_list::ordered(&self.state, community)
                    .into_iter()
                    .find(|c| c.is_text())
                    .map(|c| c.id)
            });
            self.show(None, cx);
            if let Some(first) = first {
                self.focus_channel(first, cx);
            }
        }
        let target = self.channel_target();
        let slots = self.slot_cx();
        self.composer.update(cx, |composer, cx| {
            composer.set_slots(slots);
            composer.set_target(target, cx);
        });
    }

    /// What the composer names for the channel shown (`#general`; nothing without one).
    fn channel_target(&self) -> SharedString {
        self.channel
            .and_then(|c| self.state.channel(c))
            .map_or_else(String::new, |c| format!("#{}", c.name))
            .into()
    }

    /// What the slots draw this shell's view with (the settings host opened over it takes it too).
    pub fn slot_cx(&self) -> SlotCx {
        SlotCx {
            state: self.state.clone(),
            client: self.client.clone(),
            community: self.community,
            channel: self.channel,
            clock: self.clock,
            workspace: None,
            composer: None,
        }
    }

    /// The route the selection stands on.
    fn current_route(&self) -> Route {
        match self.community {
            Some(community) => Route::Channel {
                community,
                channel: self.channel,
            },
            None => Route::Root,
        }
    }

    /// Home (the `@` tile, the DM list) is shown: a DM route, or an account in no server on any route but a channel's
    /// (Shell.tsx `homeSelected`: `noServer && base.name !== 'channel'`; flow 07, the sidebar stands on the DMs tab).
    pub fn home_shown(&self) -> bool {
        self.dm_view || (no_server(&self.state) && !matches!(self.route(), Route::Channel { .. }))
    }

    /// The account is in no server: the list was read and is empty (Shell.tsx `noServer`). Until the first read lands
    /// the shell draws nothing special, so an account with servers never flashes the empty view (review I-F1).
    pub fn in_no_server(&self) -> bool {
        no_server(&self.state)
    }

    /// The route the shell shows (the head of its history).
    pub fn route(&self) -> &Route {
        self.history.current()
    }

    /// Goes to `route`: a channel route selects its channel (and server), a direct-message route only marks the `@` tile
    /// (the DM list and conversations are the DM area's), and every route is an entry of the history.
    pub fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        // Settings are the app's host over the shell, not a place in its history: the app's Close never takes an
        // entry off, so a pushed one would leave the shell on a route with no channel (no member list).
        if route.is_settings() {
            cx.emit(OpenSettings(route));
            return;
        }
        self.history.push(route.clone());
        self.apply(&route, cx);
    }

    /// [`ShellView::navigate`] at an anchor: a settings route opens at that row or group (`Route::parse_with_anchor`).
    pub fn navigate_at(
        &mut self,
        route: Route,
        anchor: Option<&'static str>,
        cx: &mut Context<Self>,
    ) {
        match anchor {
            Some(anchor) if route.is_settings() => {
                cx.emit(OpenSettingsAt(route, anchor));
            }
            _ => self.navigate(route, cx),
        }
    }

    /// The sync prompt's **Turn on sync**: Settings -> Devices & sync, scrolled to and focused on its Sync group.
    pub fn open_sync(&mut self, cx: &mut Context<Self>) {
        let (route, anchor) = crate::screens::user_settings::sync::open_target();
        self.navigate_at(route, anchor, cx);
    }

    fn apply(&mut self, route: &Route, cx: &mut Context<Self>) {
        self.dm_view = matches!(route, Route::Dms | Route::Dm(_));
        self.activity_view = matches!(route, Route::Activity);
        match route {
            // The inbox is no conversation: the one open is closed, and the inbox is read afresh.
            Route::Activity => {
                self.show(None, cx);
                if let Some(client) = &self.client {
                    let loaded = client.mentions().load();
                    cx.background_spawn(async move {
                        let _ = loaded.await;
                    })
                    .detach();
                }
            }
            Route::Dm(dm) => self.focus_dm(*dm, cx),
            Route::Dms => {
                self.show(None, cx);
                // The list opens no conversation: the channel left must not go on reading itself.
                self.settle_selection(cx);
            }
            Route::Channel { community, channel } => {
                if self.community != Some(*community) {
                    self.community = Some(*community);
                    self.show(None, cx);
                }
                match channel {
                    Some(c) => self.focus_channel(*c, cx),
                    None => self.settle_selection(cx),
                }
            }
            Route::Root => self.settle_selection(cx),
            // The user settings are the app's settings host over this shell (Task 1b): the app opens it.
            Route::Settings(_) | Route::ServerSettings { .. } | Route::HostSettings(_) => {
                cx.emit(OpenSettings(route.clone()))
            }
            _ => {}
        }
        cx.notify();
    }

    /// One step back in the history (Alt+Left); the route now shown, or `None` at the first entry.
    pub fn back(&mut self, cx: &mut Context<Self>) -> Option<Route> {
        let route = self.history.back()?.clone();
        self.apply(&route, cx);
        Some(route)
    }

    /// One step forward (Alt+Right).
    pub fn forward(&mut self, cx: &mut Context<Self>) -> Option<Route> {
        let route = self.history.forward()?.clone();
        self.apply(&route, cx);
        Some(route)
    }

    /// The conversation this shell shows becomes `next` (Shell.tsx:855-860): the one it showed is closed and `next` is
    /// opened, so its page starts at one page again (Task 12).
    fn show(&mut self, next: Option<ChannelId>, cx: &mut Context<Self>) {
        if self.channel == next {
            return;
        }
        // The next page may draw no large view, and would not notice that one is open.
        crate::screens::attachments::ui::page_left(self.window_id, cx);
        if let Some(client) = &self.client {
            if let Some(prev) = self.channel {
                client.close_page(prev);
            }
            if let Some(next) = next {
                client.open_page(next);
            } else {
                // Nothing is shown, so nothing reads itself: the conversation left stays unread as messages come in.
                client.focus(None);
            }
        }
        self.channel = next;
    }

    /// Shows `channel`: its group is opened (joined) so its timeline is kept, and it is marked read while shown.
    fn focus_channel(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        if self.channel == Some(channel) {
            return;
        }
        self.show(Some(channel), cx);
        self.pinned = true;
        if let Some(c) = self.state.channel(channel).filter(|c| c.is_text()) {
            self.last_text.insert(c.community_id, channel);
        }
        // The composer names the channel at once, not when the next state publish lands (polish 1 docs-shot run: the
        // placeholder said "Message #Lounge" under #general's header).
        let (slots, target) = (self.slot_cx(), self.channel_target());
        self.composer.update(cx, |composer, cx| {
            composer.set_slots(slots);
            composer.set_target(target, cx);
        });
        if let Some(client) = &self.client {
            client.focus(Some(channel));
            let opened = client.open_channel(channel);
            cx.background_spawn(async move {
                let _ = opened.await;
            })
            .detach();
        }
        cx.notify();
    }

    /// Shows DM `dm` (13): its group is opened so its timeline is kept; the log and composer are the channel's (Task 9).
    fn focus_dm(&mut self, dm: ChannelId, cx: &mut Context<Self>) {
        if self.channel == Some(dm) {
            return;
        }
        self.show(Some(dm), cx);
        self.pinned = true;
        // The composer's slots and its "Message {name}".
        self.settle_selection(cx);
        if let Some(client) = &self.client {
            // Shown, so read (and read on as messages come in), as a channel is.
            client.focus(Some(dm));
            let opened = client.dms().open(dm);
            cx.background_spawn(async move {
                let _ = opened.await;
            })
            .detach();
        }
        cx.notify();
    }

    /// Shows `channel` as a new history entry.
    pub fn select(&mut self, channel: ChannelId, cx: &mut Context<Self>) {
        if self.channel == Some(channel) && !self.dm_view {
            return;
        }
        self.dm_view = false;
        self.activity_view = false;
        let community = self
            .state
            .channel(channel)
            .map(|c| c.community_id)
            .or(self.community);
        self.focus_channel(channel, cx);
        if let Some(community) = community {
            self.community = Some(community);
            self.history.push(Route::Channel {
                community,
                channel: Some(channel),
            });
        }
    }

    /// Opens a mention of the inbox: its channel (or DM) scrolled to the message, or its thread when it is a reply. It
    /// goes the way a search hit does, so the channel is opened as the person opening it opens it: the divider is
    /// captured and the channel marked read (Ruling R16).
    pub fn open_mention(
        &mut self,
        row: &dilla_client::state::MentionRow,
        ui: Option<gpui::Entity<MessageUi>>,
        cx: &mut Context<Self>,
    ) -> NavOutcome {
        // Without `pick_community`: it would open the server's first channel (and read it) before the channel is chosen.
        self.open_target(Navigate::Message(mention_hit(row)), ui, false, cx)
    }

    /// Opens what a search result names (Task 23). [`NavOutcome::Gone`] when it is gone, or is a screen the shell does not
    /// draw yet (the voice mute arrives with its area, which adds its arm here). A hit on a message is looked for in its
    /// conversation ([`Client::find_loaded`]) and answers later: `ui` is the log the row is brought into view in.
    fn open_search_result(
        &mut self,
        target: Navigate,
        ui: Option<gpui::Entity<MessageUi>>,
        cx: &mut Context<Self>,
    ) -> NavOutcome {
        self.open_target(target, ui, true, cx)
    }

    /// [`Self::open_search_result`]; `pick_server` first shows the target's server on its first channel, as a click on its
    /// rail tile does. A target that is going to a channel itself skips it: that first channel would be opened, and read,
    /// on the way.
    fn open_target(
        &mut self,
        target: Navigate,
        ui: Option<gpui::Entity<MessageUi>>,
        pick_server: bool,
        cx: &mut Context<Self>,
    ) -> NavOutcome {
        let open = |this: &mut Self,
                    community: CommunityId,
                    channel: ChannelId,
                    cx: &mut Context<Self>| {
            if this
                .state
                .channel(channel)
                .is_none_or(|c| c.community_id != community)
            {
                return false;
            }
            if pick_server {
                this.pick_community(community, cx);
            }
            this.select(channel, cx);
            true
        };
        let done = |opened: bool| {
            if opened {
                NavOutcome::Done
            } else {
                NavOutcome::Gone
            }
        };
        match target {
            Navigate::Channel { community, channel } => done(open(self, community, channel, cx)),
            Navigate::Message(hit) => {
                // The target must be known: a channel in the rail, or a DM in the DM list (Shell.tsx:1746-1748).
                let known = match hit.community {
                    Some(community) => open(self, community, hit.channel, cx),
                    None if self.state.dms.get(hit.channel).is_some() => {
                        self.navigate(Route::Dm(hit.channel), cx);
                        true
                    }
                    None => false,
                };
                if !known {
                    return NavOutcome::Gone;
                }
                // A reply is no row of the channel: its hit opens its thread (Shell.tsx, threads.spec.ts test 4).
                if let Some(root) = hit.thread_root {
                    crate::screens::threads::open_thread(hit.channel, root, &self.slot_cx(), cx);
                    return NavOutcome::Done;
                }
                // A shell without a client (a fixture) has no log to load.
                let Some(client) = self.client.clone() else {
                    return NavOutcome::Done;
                };
                let row = client.find_loaded(hit.channel, hit.seq);
                NavOutcome::Later(Self::when_loaded(
                    row,
                    hit.channel,
                    ui,
                    MessageUi::focus_row,
                    cx,
                ))
            }
            // A setting's result opens its section (search-settings.spec.ts): the app's settings host over the shell.
            Navigate::Settings(section) => {
                self.navigate(Route::Settings(Some(section)), cx);
                NavOutcome::Done
            }
            Navigate::HostSettings(section) => {
                if !self.state.reports.host_admin {
                    return NavOutcome::Gone;
                }
                self.navigate(Route::HostSettings(section), cx);
                NavOutcome::Done
            }
            // "Shake it off": the window's snow is knocked four times; the palette closes.
            Navigate::ShakeItOff => {
                crate::screens::effects::shake_off(self.window_id, cx);
                NavOutcome::Done
            }
            Navigate::ServerSettings { community, section } => {
                if !self.state.communities.iter().any(|c| c.id == community) {
                    return NavOutcome::Gone;
                }
                self.navigate(
                    Route::ServerSettings {
                        community,
                        section: Some(section),
                    },
                    cx,
                );
                NavOutcome::Done
            }
            _ => NavOutcome::Gone,
        }
    }

    /// Takes `ui` to the row that `found` names with `go`, once its pages are loaded, and answers whether it did.
    fn when_loaded<E: 'static>(
        found: impl Future<Output = Result<Option<String>, E>> + 'static,
        channel: ChannelId,
        ui: Option<gpui::Entity<MessageUi>>,
        go: fn(&mut MessageUi, String, &mut Context<MessageUi>),
        cx: &mut Context<Self>,
    ) -> tokio::sync::oneshot::Receiver<bool> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        cx.spawn(async move |this, cx| {
            let gone_to = match (found.await.ok().flatten(), ui) {
                (Some(key), Some(ui)) => this
                    .update(cx, |shell, cx| {
                        // The reader moved on while the pages loaded: nothing to scroll.
                        let here = shell.channel == Some(channel);
                        if here {
                            ui.update(cx, |u, cx| go(u, key, cx));
                        }
                        here
                    })
                    .unwrap_or(false),
                _ => false,
            };
            let _ = tx.send(gone_to);
        })
        .detach();
        rx
    }

    /// Brings a message of the conversation on show into view, where it flashes; a reply in its thread.
    pub fn show_message(&mut self, at: MessageAt, window: &Window, cx: &mut Context<Self>) {
        if self.channel != Some(at.channel) {
            return;
        }
        if let Some(root) = at.thread {
            return crate::screens::threads::open_thread(at.channel, root, &self.slot_cx(), cx);
        }
        // A shell without a client (a fixture) has no log to load.
        if let Some(client) = self.client.clone() {
            let ui = crate::screens::messages::ui::handle(window, cx);
            let row = client.find_loaded(at.channel, at.seq);
            Self::when_loaded(row, at.channel, ui, MessageUi::jump_to, cx);
        }
    }

    /// Opens `channel` at the message `msg` of a case in the moderation log. The conversation says so when its log does not
    /// hold the message, as with one in a thread.
    fn open_case(
        &mut self,
        channel: ChannelId,
        msg: MessageId,
        since: u64,
        ui: Option<gpui::Entity<MessageUi>>,
        cx: &mut Context<Self>,
    ) {
        if !timeline::may_open_channel(&self.state, channel) {
            return;
        }
        self.select(channel, cx);
        // A shell without a client (a fixture) has no log to find it in.
        let shown = self.client.clone().map(|client| {
            let row = client.find_message(channel, msg, since);
            Self::when_loaded(row, channel, ui.clone(), MessageUi::focus_row, cx)
        });
        cx.spawn(async move |this, cx| {
            if let Some(shown) = shown
                && shown.await.unwrap_or(false)
            {
                return;
            }
            let _ = this.update(cx, |shell, cx| {
                if let Some(ui) = ui.filter(|_| shell.channel == Some(channel)) {
                    ui.update(cx, |ui, cx| ui.case_not_found(channel, cx));
                }
            });
        })
        .detach();
    }

    /// The server on show (none on Home).
    pub fn community(&self) -> Option<CommunityId> {
        self.community.filter(|_| !self.dm_view)
    }

    /// Shows server `community` on its first text channel.
    pub fn pick_community(&mut self, community: CommunityId, cx: &mut Context<Self>) {
        if self.community == Some(community) && !self.dm_view && !self.activity_view {
            return;
        }
        self.dm_view = false;
        self.activity_view = false;
        self.community = Some(community);
        self.show(None, cx);
        self.settle_selection(cx);
        self.history.push(self.current_route());
        cx.notify();
    }

    /// Stops a search chord where the palette may not open ([`palette_refused`]).
    fn refuse_palette(&self, window: &Window, cx: &mut Context<Self>) {
        let open = self.overlay_open || self.server_menu_open;
        if palette_refused(open, &window.context_stack()) {
            cx.stop_propagation();
        }
    }

    /// Alt+Up and Alt+Down: the previous or next listed channel.
    pub fn step_channel(&mut self, delta: i32, cx: &mut Context<Self>) {
        let Some(community) = self.community.filter(|_| !self.dm_view) else {
            return;
        };
        if let Some(next) = channel_list::step_channel(&self.state, community, self.channel, delta)
        {
            self.select(next, cx);
        }
    }

    /// The log follows its newest message again (Ctrl+End, the present bar's "jump to present").
    pub fn jump_to_present(&mut self, cx: &mut Context<Self>) {
        self.pinned = true;
        cx.notify();
    }

    /// Whether the log follows its newest message (false while the person reads older ones).
    pub fn at_present(&self) -> bool {
        self.pinned
    }

    fn send(
        &mut self,
        Sent {
            posted,
            files,
            typed,
        }: &Sent,
        cx: &mut Context<Self>,
    ) {
        let (Some(client), Some(channel)) = (&self.client, self.channel) else {
            return;
        };
        // A post with files goes through the attachments area (12), which confirms each file first; an aimed reply goes
        // with it, in the same post (Shell.tsx: one `send` with `replyTo` and `attachments`). A reply without files goes
        // through the threads area (11), once. Otherwise a DM's message goes through the DM area (13), which opens the
        // DM's group; a channel's through the client.
        let reply = crate::screens::threads::take_reply(&self.slot_cx(), channel, cx);
        // The previews the composer made ready for this post (taken every time, so none outlives its send); a plain
        // post and a reply carry them (an attachment post does not).
        let previews = crate::screens::messages::previews::take_sent(self.window_id);
        // The channel is opened first, which can wait for the connection: until the outbox has the post, it is held.
        let held = client.messages().hold(&Post {
            channel,
            typed,
            body: posted,
            files,
            reply,
        });
        let text = posted.clone();
        let queued = held.run(|| {
            if !files.is_empty() {
                client
                    .attachments()
                    .send(channel, text, files.clone(), reply)
            } else if let Some(to) = reply {
                client
                    .threads()
                    .reply_with_previews(channel, to, text, previews)
            } else if self.dm_view {
                client
                    .dms()
                    .send_text_with_previews(channel, text, previews)
            } else {
                client.send_text_with_previews(channel, text, previews)
            }
        });
        self.pinned = true;
        // An error before the outbox took the post (too many files, a blob confirm refused, no group) is the command error
        // toast; once queued, a failure is the row's Failed state with Retry.
        let loss = crate::screens::messages::actions::Refused {
            held,
            files: !files.is_empty(),
            place: self.composer.read(cx).target().to_owned().into(),
        };
        crate::screens::messages::actions::report_send(self.window_id, client, loss, queued, cx);
    }

    // ---- panes ------------------------------------------------------------------------------------------------

    /// The aside column's default width: a thread and a call's chat are wider than the member list.
    fn aside_default(&self) -> f32 {
        let chat = self.stage_aside == Some(AsideKind::Chat) && self.stage_channel().is_some();
        if chat || self.aside == Some(AsideKind::Threads) {
            ASIDE_DEFAULT_THREAD
        } else {
            ASIDE_DEFAULT_MEMBERS
        }
    }

    /// What the panes' widths are limited by in a shell `width` wide, with a column aside or without.
    fn pane_input(&self, width: f32, aside_column: bool) -> PaneInput {
        PaneInput {
            shell: width,
            rail: f32::from(layout::RAIL),
            sidebar: self.widths.sidebar.unwrap_or(SIDEBAR_DEFAULT),
            aside: self.widths.aside.unwrap_or_else(|| self.aside_default()),
            aside_column,
        }
    }

    /// The widths shown in a window `width` wide.
    pub fn panes(&self, width: f32, aside_column: bool) -> Panes {
        clamp_panes(&self.pane_input(width, aside_column))
    }

    /// Sets a pane to `width` (the request is kept as asked; the shell shows it clamped), or back to its default.
    fn set_pane(
        &mut self,
        pane: Pane,
        width: Option<f32>,
        window_width: f32,
        cx: &mut Context<Self>,
    ) {
        let column = window_width >= COLUMN_FROM;
        let input = self.pane_input(window_width, column);
        let value = width.map(|w| {
            let other = match pane {
                Pane::Sidebar => self.panes(window_width, column).aside,
                Pane::Aside => self.panes(window_width, column).sidebar,
            };
            let (lo, hi) = range(pane, &input, other);
            w.clamp(lo, hi)
        });
        match pane {
            Pane::Sidebar => self.widths.sidebar = value,
            Pane::Aside => self.widths.aside = value,
        }
        cx.notify();
    }

    /// Keeps the widths (the drag ended, or a key moved a splitter).
    fn commit_widths(&self) {
        if let Some(prefs) = &self.prefs {
            warn(
                "the sidebar width",
                LayoutPrefs::write_sidebar(prefs, self.widths.sidebar),
            );
            warn(
                "the aside width",
                LayoutPrefs::write_aside(prefs, self.widths.aside),
            );
        }
    }

    fn begin_drag(&mut self, pane: Pane, x: f32, window_width: f32) {
        let panes = self.panes(window_width, window_width >= COLUMN_FROM);
        self.drag = Some(Drag {
            pane,
            start_x: x,
            start_width: match pane {
                Pane::Sidebar => panes.sidebar,
                Pane::Aside => panes.aside,
            },
        });
    }

    fn on_splitter_key(
        &mut self,
        pane: Pane,
        key: SplitterKey,
        window_width: f32,
        cx: &mut Context<Self>,
    ) {
        match key {
            SplitterKey::To(w) => self.set_pane(pane, Some(w), window_width, cx),
            SplitterKey::Reset => self.set_pane(pane, None, window_width, cx),
        }
        self.commit_widths();
    }

    /// The header's Threads and Members buttons: open the aside, or close it when it is the one open. The areas that draw
    /// the panes (11, 14) keep their own state and are told.
    pub(super) fn toggle_aside(
        &mut self,
        kind: AsideKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let wid = window.window_handle().window_id();
        if let Some(channel) = self.stage_channel() {
            if self.stage_aside == Some(kind) {
                self.close_stage_aside(Closed::ByHand, window, cx);
            } else {
                self.open_stage_aside(kind, &channel, window, cx);
            }
            return;
        }
        match kind {
            // There is a call to chat in beside a stage only.
            AsideKind::Chat => {}
            // The open thread and the thread list are the threads area's (11): the button closes what is shown, else
            // lists the channel's threads.
            AsideKind::Threads => crate::screens::threads::toggle_pane(&self.slot_cx(), window, cx),
            // The member list's open state is the members area's (Task 14: open by default, as the web's).
            // An open thread hides the member list, so the button closes the thread and shows the list: toggling the hidden
            // flag would look dead and leave the list in the wrong state once the thread closes.
            AsideKind::Members => {
                if crate::screens::threads::is_open(&self.slot_cx(), wid, cx) {
                    crate::screens::threads::close_aside(window, cx);
                    crate::screens::members::open_pane(wid, cx);
                } else {
                    crate::screens::members::toggle_pane(wid, cx);
                }
            }
        }
        cx.notify();
    }

    /// Opens an aside beside `channel`'s stage, in the place of the other if that is open. The keyboard goes into it: to
    /// the list, or to the chat's field. A chat that takes no text leaves it where it is.
    fn open_stage_aside(
        &mut self,
        kind: AsideKind,
        channel: &Channel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let had = self.had_focus(window, cx);
        // From the other pane: what that one would give the keyboard back to stays.
        let inside = self.stage_aside.is_some()
            && had
                .as_ref()
                .is_some_and(|f| self.aside_focus.contains(f, window));
        if !inside {
            self.aside_from = had.map(|f| f.downgrade());
        }
        if self.stage_aside == Some(AsideKind::Members) {
            crate::screens::members::put_away(self.window_id, cx);
        }
        self.stage_aside = Some(kind);
        self.narrow_due = false;
        if kind != AsideKind::Chat {
            crate::screens::members::take_focus(self.window_id, channel.id, cx);
        } else if !crate::screens::voice::chat::take_focus(channel, self.clock, window, cx)
            && inside
        {
            window.focus(&self.chat_button, cx);
        }
        cx.notify();
    }

    /// Test hook: what this device's clock says.
    #[cfg(test)]
    pub(super) fn set_clock_for_tests(&mut self, now: u64, cx: &mut Context<Self>) {
        self.clock = Clock::Fixed { now, utc: true };
        cx.notify();
    }

    /// Test hook: the aside's column, `width` wide.
    #[cfg(test)]
    pub(super) fn set_aside_width_for_tests(
        &mut self,
        width: f32,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let window = f32::from(window.viewport_size().width);
        self.set_pane(Pane::Aside, Some(width), window, cx);
    }

    /// The button of the aside beside the stage.
    fn stage_button(&self) -> FocusHandle {
        match self.stage_aside {
            Some(AsideKind::Chat) => self.chat_button.clone(),
            _ => self.members_button.clone(),
        }
    }

    /// The chord of the pane `kind`; Threads is a stage's Chat. The pane takes the keyboard as it opens, and gives it back
    /// as it closes, in a text channel as beside a stage. False where there is no pane to show: outside a server, on the
    /// AFK page, beside a tile that fills the window, and under a dialog.
    fn pane_by_key(
        &mut self,
        kind: AsideKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Route::Channel {
            channel: Some(_), ..
        } = self.route()
        else {
            return false;
        };
        let Some(channel) = self.open_channel_record() else {
            return false;
        };
        let stage = self.stage_channel().is_some();
        let full = crate::screens::voice::fullscreen_tile(self.window_id, cx).is_some();
        if self.overlay_open || self.server_menu_open || full || (channel.kind == 1 && !stage) {
            return false;
        }
        let threads = kind == AsideKind::Threads;
        if stage {
            let kind = if threads { AsideKind::Chat } else { kind };
            self.toggle_aside(kind, window, cx);
            return true;
        }
        let focused = window.focused(cx);
        let w = self.window_id;
        let inside = focused.as_ref().is_some_and(|f| {
            if threads {
                crate::screens::threads::holds(f, window)
            } else {
                crate::screens::members::holds(f, window)
            }
        });
        self.toggle_aside(kind, window, cx);
        let open = if threads {
            crate::screens::threads::is_open(&self.slot_cx(), w, cx)
        } else {
            crate::screens::members::is_open(w, cx)
        };
        if open {
            self.aside_from = focused.map(|f| f.downgrade());
            // The threads' list takes it by itself.
            if !threads {
                crate::screens::members::take_focus(w, channel.id, cx);
            }
        } else if inside {
            let button = if threads {
                &self.threads_button
            } else {
                &self.members_button
            };
            let to = self.back_from_aside(button.clone(), window);
            window.focus(&to, cx);
        } else if let Some(focused) = focused {
            // Closing the threads gives it to their button.
            window.focus(&focused, cx);
        }
        true
    }

    /// A press of the chord of the pane `kind`. A voice key that the person put on it has it for itself.
    fn on_pane_key(&mut self, kind: AsideKind, window: &mut Window, cx: &mut Context<Self>) {
        let (chord, latch) = match kind {
            AsideKind::Members => (keys::MEMBERS_CHORD, &mut self.members_key),
            _ => (keys::THREADS_CHORD, &mut self.threads_key),
        };
        if crate::screens::voice::keys::chord_is_taken(self.window_id, chord, cx) {
            cx.propagate();
            return;
        }
        if !latch.press(std::time::Instant::now()) {
            return;
        }
        use dilla_desktop_ui::components::dialog::{MENU_CONTEXT, MenuClose};
        let stack = window.context_stack();
        if stack.iter().any(|c| c.contains(MENU_CONTEXT)) {
            // An open menu closes first and gives the keyboard back to where it was opened.
            window.dispatch_action(Box::new(MenuClose), cx);
            let shell = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = shell.update(cx, |shell, cx| shell.pane_by_key(kind, window, cx));
            });
        } else if !self.pane_by_key(kind, window, cx) {
            cx.propagate();
        }
    }

    /// Opens the chat beside the own call's stage, from wherever the shell is, and gives its field the keyboard.
    fn open_call_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(own) = self.state.voice.call.channel else {
            return;
        };
        crate::screens::voice::exit_tile_fullscreen_to(self.window_id, cx);
        self.select(own, cx);
        let Some(channel) = self.stage_channel() else {
            return;
        };
        if self.stage_aside == Some(AsideKind::Chat) {
            crate::screens::voice::chat::take_focus(&channel, self.clock, window, cx);
        } else {
            self.open_stage_aside(AsideKind::Chat, &channel, window, cx);
        }
    }

    /// Where a keyboard that was in the aside goes: to where it came from, or to the pane's `button` when that is gone.
    fn back_from_aside(&mut self, button: FocusHandle, window: &Window) -> FocusHandle {
        let from = self.aside_from.take().and_then(|f| f.upgrade());
        from.filter(|f| Self::drawn(f, window)).unwrap_or(button)
    }

    /// Whether `f` is still drawn in the shell: its own actions reach it.
    fn drawn(f: &FocusHandle, window: &Window) -> bool {
        window.is_action_available_in(&keys::PreviousChannel, f)
    }

    /// The open voice channel, when it shows a stage (not the AFK page).
    fn stage_channel(&self) -> Option<Channel> {
        self.open_channel_record()
            .filter(|c| c.kind == 1 && !crate::screens::voice::shows_afk_page(&self.state, c))
    }

    /// Notes what a press of the mouse on the stage's aside, or on its button, takes the keyboard from.
    fn note_press(
        cx: &mut Context<Self>,
    ) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static {
        cx.listener(|shell, _, window, cx| {
            shell.before_press = None;
            let Some(before) = window.focused(cx) else {
                return;
            };
            let shell = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let after = window.focused(cx).filter(|after| *after != before);
                let noted = after.map(|after| [before, after].map(|f| f.downgrade()));
                let _ = shell.update(cx, |shell, _| shell.before_press = noted);
            });
        })
    }

    /// What has the keyboard, or had it before the mouse on the aside or its button moved it to where it still is.
    fn had_focus(&mut self, window: &Window, cx: &gpui::App) -> Option<FocusHandle> {
        let now = window.focused(cx);
        let noted = self.before_press.take();
        let [before, after] = noted.map_or([None, None], |n| n.map(|f| f.upgrade()));
        before.filter(|_| after == now).or(now)
    }

    /// Closes the aside beside the stage, whichever it is. A keyboard that was in it goes back to where it came from, or
    /// to the pane's button when that is gone or the window closed the pane. One that was elsewhere stays there.
    fn close_stage_aside(&mut self, why: Closed, window: &mut Window, cx: &mut Context<Self>) {
        let by_hand = why == Closed::ByHand;
        let had = if by_hand {
            self.had_focus(window, cx)
        } else {
            window.focused(cx)
        };
        let inside = |f: &FocusHandle| self.aside_focus.contains(f, window);
        let (kind, button) = (self.stage_aside, self.stage_button());
        let to = match had {
            Some(had) if !inside(&had) => Some(had).filter(|f| by_hand && Self::drawn(f, window)),
            Some(_) if by_hand => Some(self.back_from_aside(button, window)),
            Some(_) => Some(button),
            None => None,
        };
        self.aside_from = None;
        self.stage_aside = None;
        self.narrow_due = false;
        crate::screens::members::put_away(self.window_id, cx);
        if let Some(to) = to {
            window.focus(&to, cx);
        }
        if why == Closed::Narrow {
            let closed = match kind {
                Some(AsideKind::Chat) => "callChat.closed",
                _ => "members.closed",
            };
            window.defer(cx, move |window, cx| {
                dilla_desktop_ui::a11y::announce_once_polite(t(closed), window, cx);
            });
        }
        cx.notify();
    }

    /// Before a draw of a window `wide` enough for a column aside or not: the stage's aside closes itself once when the
    /// window gets narrow. One opened in a narrow window stays.
    fn settle_stage_aside(&mut self, wide: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.narrow_due = !wide && (self.narrow_due || self.was_wide) && self.stage_aside.is_some();
        self.was_wide = wide;
        if !self.narrow_due {
            return;
        }
        if self.stage_channel().is_none() {
            self.stage_aside = None;
        } else if self.stage_aside == Some(AsideKind::Chat)
            || !crate::screens::members::question_open(self.window_id, cx)
        {
            self.close_stage_aside(Closed::Narrow, window, cx);
        }
    }

    // ---- the channel row's menu -------------------------------------------------------------------------------

    /// Reads the open server's access once (controller.ts's worker does on every community select). Its result is ignored:
    /// a failure leaves the owner fallback of [`can_manage_channels`].
    fn read_access(&mut self, cx: &mut Context<Self>) {
        let (Some(client), Some(community)) = (self.client.clone(), self.community) else {
            return;
        };
        if dilla_client::state::server_admin::access_in(&self.state, community).loaded
            || !self.access_asked.insert(community)
        {
            return;
        }
        let reply = client.server_admin().load_access(community);
        cx.background_spawn(async move {
            let _ = reply.wait().await;
        })
        .detach();
    }

    /// Row menu Edit channel (Shell.tsx `edit`): the channel edit dialog over the conversation.
    fn open_channel_edit(
        &mut self,
        channel: ChannelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(community) = self.state.channel(channel).map(|c| c.community_id) else {
            return;
        };
        let (state, client, clock) = (self.state.clone(), self.client.clone(), self.clock);
        let body = cx.new(|cx| {
            server_settings::body::Body::new(community, state, client, clock, window, cx)
        });
        body.update(cx, |b, cx| b.open_edit(channel, window, cx));
        // "Set in Roles" in its permissions: the server's settings open there, in the dialog's place.
        cx.subscribe(&body, move |this, _, event, cx| {
            if let server_settings::BodyEvent::OpenSection(section) = event {
                this.navigate(
                    Route::ServerSettings {
                        community,
                        section: Some(*section),
                    },
                    cx,
                );
            }
        })
        .detach();
        self.channel_edit = Some(body);
    }

    fn open_menu(&mut self, channel: ChannelId, at: Point<Pixels>, cx: &mut Context<Self>) {
        // A row with no items opens no menu (a category head).
        if self.menu_items(channel).is_empty() {
            return;
        }
        self.menu = Some(ChannelMenu { channel, at });
        cx.notify();
    }

    /// The notify settings the rows and the menu read (Task 22): the instance's preferences, or none for a fixture.
    fn channel_muted(&self, channel: ChannelId) -> bool {
        self.prefs
            .as_ref()
            .is_some_and(|p| notify::is_muted(p, channel, None))
    }

    fn menu_items(&self, channel: ChannelId) -> Vec<MenuItem> {
        let muted = self.channel_muted(channel);
        // Ruling Z (Shell.tsx's DM `rowMenu`): a DM's call (`dmCallStart`: none while in it or while a block holds the
        // join) and its pins are in the DM row's menu, not in its header.
        if self.state.dms.get(channel).is_some() {
            let in_call = crate::screens::voice::joined(&self.state, channel);
            let live = crate::screens::voice::count(&self.state, channel) > 0;
            let call = crate::screens::ring::dm_call_start(&self.state, channel, in_call, live);
            return call
                .map(|label| MenuItem::new("call", label))
                .into_iter()
                .chain([
                    MenuItem::new("pins", t("shell.pins.open")),
                    MenuItem::new("mute", t("notify.mute")).check(muted),
                ])
                .chain(self.row_modes(channel))
                .collect();
        }
        let Some(kind) = self.state.channel(channel).map(|c| c.kind) else {
            return Vec::new();
        };
        // A voice row: Join or Leave call (and the call code in the call), then Edit channel for managers and Copy link.
        // A voice channel has no timeline, unread or notifications, so no Mute or notify modes. The AFK row has no join
        // (Go AFK and Come back are its entries): Edit channel for managers and Copy link only.
        if kind == 1 {
            let Some(c) = self.state.channel(channel) else {
                return Vec::new();
            };
            let mut items = Vec::new();
            if !channel_list::is_afk(&self.state, c) {
                if crate::screens::voice::joined(&self.state, channel) {
                    items.push(MenuItem::new("leave", t("call.leave")));
                    if call_code_of(&self.state, channel).is_some() {
                        items.push(MenuItem::new("code", t("voice.code")));
                    }
                } else if !crate::screens::ring::join_held(&self.state, channel) {
                    items.push(MenuItem::new("join", t("call.join")));
                }
            }
            let mut last = Vec::new();
            if can_manage_channels(&self.state, c.community_id) {
                last.push(MenuItem::new("edit", t("admin.channel.open")));
            }
            last.push(MenuItem::new("link", t("invite.copy")));
            let mut last = last.into_iter();
            if items.is_empty() {
                items.extend(last.next());
            } else {
                items.extend(last.next().map(MenuItem::sep));
            }
            items.extend(last);
            return items;
        }
        if kind != 0 {
            return Vec::new();
        }
        // Three groups (desktop polish 1, Task 9): Mark as read and Mute; the four notify modes; then Pinned messages,
        // Edit channel for managers and Copy link. Mark as read and Copy link are desktop only (Decision D6); Ruling X:
        // the row's menu holds the pins (the header has no pin button).
        let mut items = vec![
            MenuItem::new("read", t("shell.channels.markRead")),
            MenuItem::new("mute", t("notify.mute")).check(muted),
        ];
        let mut modes = self.row_modes(channel).into_iter();
        items.extend(modes.next().map(MenuItem::sep));
        items.extend(modes);
        items.push(MenuItem::new("pins", t("shell.pins.open")).sep());
        if self
            .state
            .channel(channel)
            .is_some_and(|c| can_manage_channels(&self.state, c.community_id))
        {
            items.push(MenuItem::new("edit", t("admin.channel.open")));
        }
        items.push(MenuItem::new("link", t("invite.copy")));
        items
    }

    /// The row menu's four notify modes, the stored one checked (none stored without preferences: a fixture).
    fn row_modes(&self, channel: ChannelId) -> Vec<MenuItem> {
        match &self.prefs {
            Some(prefs) => channel_list::row_mode_items(prefs, channel),
            None => channel_list::row_mode_items(&HashMap::<String, String>::new(), channel),
        }
    }

    fn choose(
        &mut self,
        channel: ChannelId,
        item: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match item {
            // Shell.tsx: the DM's call starts, and a DM that is not the open one opens.
            "call" => {
                start_dm_call(channel, window, cx);
                if !(self.dm_view && self.channel == Some(channel)) {
                    self.navigate(Route::Dm(channel), cx);
                }
            }
            "pins" => {
                crate::screens::messages::open_pins(channel, self.client.as_ref(), window, cx)
            }
            "read" => {
                if let Some(client) = &self.client {
                    let marked = client.mark_read(channel);
                    cx.background_spawn(async move {
                        let _ = marked.await;
                    })
                    .detach();
                }
            }
            "mute" => {
                // The account setting the web's channel menu writes (Task 22's `set_channel_muted`), not a layout key.
                let on = !self.channel_muted(channel);
                if let Some(client) = &self.client {
                    warn(
                        "the muted channels",
                        client.notify().set_channel_muted(channel, on),
                    );
                } else if let Some(prefs) = &self.prefs {
                    // A shell without a client (tests): the same key in the same preferences.
                    let key = notify::key_channel_mute(channel);
                    warn(
                        "the muted channels",
                        if on {
                            prefs.set(&key, &"1".to_owned())
                        } else {
                            prefs.remove(&key)
                        },
                    );
                }
            }
            // Shell.tsx `mode:<value>` (handled before the other items): the channel's own notify mode; `default` deletes it.
            mode if mode.starts_with(channel_list::ROW_MODE) => {
                let mode = notify::NotifyMode::parse(&mode[channel_list::ROW_MODE.len()..]);
                if let Some(client) = &self.client {
                    warn(
                        "the channel's notify mode",
                        client.notify().set_channel_mode(channel, mode),
                    );
                } else if let Some(prefs) = &self.prefs {
                    // A shell without a client (tests): the same key in the same preferences.
                    let key = notify::key_channel_mode(channel);
                    warn(
                        "the channel's notify mode",
                        match mode {
                            Some(m) => prefs.set(&key, &m.as_str().to_owned()),
                            None => prefs.remove(&key),
                        },
                    );
                }
            }
            // Shell.tsx `edit`: ChannelEditFlow opens over the conversation.
            "edit" => self.open_channel_edit(channel, window, cx),
            "join" => crate::screens::voice::join(channel, crate::screens::voice::wid(window), cx),
            "leave" => crate::screens::voice::leave(crate::screens::voice::wid(window), cx),
            // Shell.tsx `code`: the call's code in a dialog.
            "code" => self.code_for = Some(channel),
            "link" => {
                if let Some(community) = self.state.channel(channel).map(|c| c.community_id) {
                    let route = Route::Channel {
                        community,
                        channel: Some(channel),
                    };
                    cx.write_to_clipboard(ClipboardItem::new_string(route.path()));
                }
            }
            _ => {}
        }
        self.menu = None;
        cx.notify();
    }

    // ---- the user panel's status menu -----------------------------------------------------------------------------

    fn set_status_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.status_menu_open = open;
        cx.notify();
    }

    /// UserPanel.tsx `onChoose`: sends the account's presence choice; a refusal says `presence.error` under the panel until
    /// the next choice.
    fn choose_status(
        &mut self,
        choice: dilla_client::state::profile::PresenceChoice,
        cx: &mut Context<Self>,
    ) {
        self.status_menu_open = false;
        self.status_error = false;
        cx.notify();
        let Some(client) = &self.client else {
            return;
        };
        let reply = client.profile().set_presence_choice(choice);
        cx.spawn(async move |this, cx| {
            let failed = !matches!(reply.await, Ok(Ok(())));
            let _ = this.update(cx, |this, cx| {
                this.status_error = failed;
                cx.notify();
            });
        })
        .detach();
    }

    // ---- the channel list head's server menu ----------------------------------------------------------------------

    fn set_server_menu_open(&mut self, open: bool, cx: &mut Context<Self>) {
        self.server_menu_open = open;
        cx.notify();
    }

    /// The DM list head's menu (Shell.tsx `dmsMenu`): the device-wide default, which governs direct messages.
    fn choose_dm_default(&mut self, item: &str, cx: &mut Context<Self>) {
        let Some(choice) = notify::DefaultChoice::parse(item) else {
            return;
        };
        if let Some(client) = &self.client {
            warn("the notify default", client.notify().set_default(choice));
        } else if let Some(prefs) = &self.prefs {
            warn(
                "the notify default",
                prefs.set(notify::KEY_DEFAULT, &choice.as_str().to_owned()),
            );
        }
        self.server_menu_open = false;
        cx.notify();
    }

    /// Mute server and the server's notify mode (Shell.tsx `serverMenu`): the account settings Settings → Notifications
    /// writes (Task 22's `set_community_muted` and `set_community_mode`; `default` deletes the stored mode).
    fn choose_server_item(&mut self, community: CommunityId, item: &str, cx: &mut Context<Self>) {
        let mode_key = notify::key_community_mode(community);
        let mute_key = notify::key_community_mute(community);
        if item == channel_list::SERVER_MUTE {
            let on = self
                .prefs
                .as_ref()
                .and_then(|p| notify::SettingsSource::get(p, &mute_key))
                .is_none_or(|v| v != "1");
            if let Some(client) = &self.client {
                warn(
                    "the muted servers",
                    client.notify().set_community_muted(community, on),
                );
            } else if let Some(prefs) = &self.prefs {
                // A shell without a client (tests): the same key in the same preferences.
                warn(
                    "the muted servers",
                    if on {
                        prefs.set(&mute_key, &"1".to_owned())
                    } else {
                        prefs.remove(&mute_key)
                    },
                );
            }
        } else if let Some(value) = item.strip_prefix(channel_list::SERVER_MODE) {
            let mode = notify::NotifyMode::parse(value);
            if let Some(client) = &self.client {
                warn(
                    "the server's notify mode",
                    client.notify().set_community_mode(community, mode),
                );
            } else if let Some(prefs) = &self.prefs {
                warn(
                    "the server's notify mode",
                    match mode {
                        Some(m) => prefs.set(&mode_key, &m.as_str().to_owned()),
                        None => prefs.remove(&mode_key),
                    },
                );
            }
        }
        cx.notify();
    }

    fn toggle_category(&mut self, category: ChannelId, cx: &mut Context<Self>) {
        let on = !self.collapsed.contains(&category.hex());
        if on {
            self.collapsed.insert(category.hex());
        } else {
            self.collapsed.remove(&category.hex());
        }
        if let Some(prefs) = &self.prefs {
            warn(
                "the folded categories",
                LayoutPrefs::set_id(prefs, LayoutPrefs::COLLAPSED, &category.hex(), on),
            );
        }
        cx.notify();
    }

    // ---- the user panel ---------------------------------------------------------------------------------------

    /// The panel's mute and deafen as drawn: this device's own with a client ([`crate::screens::voice::own_switches`]),
    /// else the buttons' last press.
    fn mic_and_deaf(&self, cx: &gpui::App) -> (bool, bool) {
        if self.client.is_some() {
            let own = crate::screens::voice::own_switches(self.window_id, &self.state, cx);
            (own.muted, own.deafened)
        } else {
            (self.mic_off, self.deaf)
        }
    }

    /// A press on the panel's mute: the window's own ([`crate::screens::voice::toggle_mute_in`]) with a client. A
    /// moderator's mute leaves the microphone as it is and says why.
    fn set_mic(&mut self, cx: &mut Context<Self>) {
        use crate::screens::voice::{say_if_locked, toggle_mute_in};
        if self.client.is_some() {
            toggle_mute_in(self.window_id, cx);
        } else if !say_if_locked(&self.state, false, self.window_id, cx) {
            self.mic_off = !self.mic_off;
        }
        cx.notify();
    }

    /// As [`set_mic`](Self::set_mic), for the panel's deafen.
    fn set_deaf(&mut self, cx: &mut Context<Self>) {
        use crate::screens::voice::{say_if_locked, toggle_deafen_in};
        if self.client.is_some() {
            toggle_deafen_in(self.window_id, cx);
        } else if !say_if_locked(&self.state, true, self.window_id, cx) {
            self.deaf = !self.deaf;
        }
        cx.notify();
    }

    /// The panel's name and custom status (UserPanel.tsx `name`, `statusMsg`): the own member row's, else the account's.
    fn me(&self) -> (String, String) {
        let user = self.state.account.user_id;
        let me = self
            .community
            .and_then(|c| self.state.members.get(&c))
            .and_then(|m| m.iter().find(|m| Some(m.user_id) == user));
        let name = me.map_or_else(
            || self.state.account.username.clone(),
            |m| {
                if m.display.is_empty() {
                    m.username.clone()
                } else {
                    m.display.clone()
                }
            },
        );
        let status_msg = me.map_or_else(
            || {
                self.state
                    .profile
                    .me
                    .as_ref()
                    .map(|p| p.status_msg.clone())
                    .unwrap_or_default()
            },
            |m| m.status_msg.clone(),
        );
        (name, status_msg)
    }
}

/// The ⌘K / Ctrl K hint of the search field.
const SEARCH_HINT: &str = crate::key_labels::search_hint(crate::key_labels::IS_APPLE);

impl ShellView {
    /// The record of the open conversation: the channel, or an open DM drawn as a channel of no server.
    fn open_channel_record(&self) -> Option<Channel> {
        let state = &self.state;
        // An open DM is drawn with the channel's log, header and composer (Task 9's views on the DM's id, 13): a channel
        // record of no server, named as the DM is.
        let dm_channel = self
            .channel
            .filter(|_| self.dm_view)
            .and_then(|c| state.dms.get(c))
            .map(|d| Channel {
                id: d.id,
                community_id: CommunityId([0; 16]),
                kind: 0,
                mode: 0,
                name: dm_title(state, d),
                topic: String::new(),
                parent_id: None,
                position: 0,
                slowmode: 0,
                text_group_id: None,
                group: Default::default(),
                private: false,
            });
        if self.dm_view {
            dm_channel
        } else {
            self.channel.and_then(|c| state.channel(c)).cloned()
        }
    }

    /// The context the shell's slots draw with; a banner's action gives the focus back to the composer.
    fn part_ctx(&self, cx: &gpui::App) -> SlotCx {
        let mut ctx = self.slot_cx();
        ctx.composer = Some(gpui::Focusable::focus_handle(self.composer.read(cx), cx));
        ctx
    }

    /// One of the shell's cached panels ([`super::shell_parts`]).
    pub(super) fn render_part(
        &mut self,
        part: Part,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[cfg(feature = "test-hooks")]
        super::redraws::drew(
            self.window_id,
            match part {
                Part::Sidebar => super::redraws::Panel::Sidebar,
                Part::Main | Part::Stage => super::redraws::Panel::Main,
            },
            cx,
        );
        match part {
            Part::Sidebar => self.render_sidebar(window, cx),
            Part::Main | Part::Stage => self.render_main(window, cx),
        }
    }

    /// The rail and the sidebar: the channel or DM list, the voice panel and the user panel.
    fn render_sidebar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.state.clone();
        let wid = window.window_handle().window_id();
        let ctx = self.part_ctx(cx);
        let shell = cx.entity().downgrade();
        let window_width = f32::from(window.viewport_size().width);
        let column = window_width >= COLUMN_FROM;
        let panes = self.panes(window_width, column);
        let (me, status_msg) = self.me();
        // UserPanel.tsx: in a call the panel's line says where ("in {channel}"), else the presence.
        let in_room = crate::screens::voice::in_room(&state)
            .map(|room| crate::strings::tf("members.inChannel", &[("channel", &room)]));
        let weak = shell.clone();
        let on_pick = Rc::new(move |id, _: &mut Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |shell, cx| shell.pick_community(id, cx));
        });
        let weak = shell.clone();
        let on_home = Rc::new(move |_: &mut Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |shell, cx| shell.navigate(Route::Dms, cx));
        });
        let weak = shell.clone();
        let on_mentions = Rc::new(move |_: &mut Window, cx: &mut gpui::App| {
            let _ = weak.update(cx, |shell, cx| shell.navigate(Route::Activity, cx));
        });
        let no_settings = std::collections::HashMap::<String, String>::new();
        let settings: &dyn notify::SettingsSource = match &self.prefs {
            Some(p) => p,
            None => &no_settings,
        };
        // The rail's sums hide the unread of muted channels and servers (Task 22's `is_muted`).
        let muted: HashSet<String> = state
            .channels
            .iter()
            .filter(|c| notify::is_muted(settings, c.id, Some(c.community_id)))
            .map(|c| c.id.hex())
            // A DM belongs to no server: only its own mute counts.
            .chain(
                state
                    .dms
                    .all()
                    .iter()
                    .filter(|d| notify::is_muted(settings, d.id, None))
                    .map(|d| d.id.hex()),
            )
            .collect();
        let rail_view = rail::render(
            &rail::RailModel {
                state: &state,
                // On Home no server is selected (Shell.tsx: the rail's current is the `@` tile).
                selected: self.community().filter(|_| !self.activity_view),
                home_selected: self.home_shown() && !self.activity_view,
                activity_selected: self.activity_view,
                muted: &muted,
            },
            &rail::RailHandlers {
                on_pick,
                on_home,
                on_mentions,
                // The add-a-server dialog is the onboarding area's (Task 25).
                on_add: Rc::new(|window, cx| {
                    crate::screens::onboarding::open_add_server_in(window, cx)
                }),
            },
            window,
            cx,
        );

        let owner = self.community.is_some_and(|c| {
            state
                .communities
                .iter()
                .any(|k| k.id == c && Some(k.owner) == state.account.user_id)
        });
        let has_categories = self.community.is_some_and(|c| {
            state
                .channels
                .iter()
                .any(|ch| ch.community_id == c && ch.kind == 2)
        });
        let handlers = {
            let (w1, w2, w4) = (shell.clone(), shell.clone(), shell.clone());
            let community = self.community;
            channel_list::ListHandlers {
                on_select: Rc::new(move |id, _, cx| {
                    let _ = w1.update(cx, |shell, cx| shell.select(id, cx));
                }),
                on_toggle: Rc::new(move |id, _, cx| {
                    let _ = w2.update(cx, |shell, cx| shell.toggle_category(id, cx));
                }),
                on_add: Rc::new(move |_category, window, cx| {
                    // The create-channel flow is the onboarding area's (Task 25); its hook takes the server only. In
                    // this window, whichever is active (final review M11).
                    if let Some(community) = community {
                        crate::screens::create::open_create_channel_in(window, community, cx);
                    }
                }),
                on_menu: Rc::new(move |id, at, _, cx| {
                    let _ = w4.update(cx, |shell, cx| shell.open_menu(id, at, cx));
                }),
                on_server_menu_open: {
                    let w6 = shell.clone();
                    Rc::new(move |open, _, cx| {
                        let _ = w6.update(cx, |shell, cx| shell.set_server_menu_open(open, cx));
                    })
                },
                on_server_menu_pick: {
                    let w7 = shell.clone();
                    Rc::new(move |item, _, cx| {
                        if let Some(community) = community {
                            let _ = w7.update(cx, |shell, cx| {
                                shell.choose_server_item(community, item, cx)
                            });
                        }
                    })
                },
                on_server_settings: {
                    let w5 = shell.clone();
                    Rc::new(move |_, cx| {
                        if let Some(community) = community {
                            let _ = w5.update(cx, |shell, cx| {
                                shell.server_menu_open = false;
                                shell.navigate(
                                    Route::ServerSettings {
                                        community,
                                        section: None,
                                    },
                                    cx,
                                )
                            });
                        }
                    })
                },
            }
        };
        let list = if self.home_shown() {
            // Home: the DM list in place of a server's channels (13).
            if state.connection.status == ConnectionStatus::Online {
                let w = window.window_handle().window_id();
                let people = dms::home::peers(&state).collect();
                crate::screens::members::ensure_people(w, people, &state, self.client.as_ref(), cx);
            }
            dms::home::sidebar(
                &ctx,
                self.channel,
                dms::home::DmsMenu {
                    open: self.server_menu_open,
                    current: settings.get(notify::KEY_DEFAULT),
                    on_open: {
                        let w = shell.clone();
                        Rc::new(move |open, _, cx| {
                            let _ = w.update(cx, |shell, cx| shell.set_server_menu_open(open, cx));
                        })
                    },
                    on_pick: {
                        let w = shell.clone();
                        Rc::new(move |item, _, cx| {
                            let _ = w.update(cx, |shell, cx| shell.choose_dm_default(item, cx));
                        })
                    },
                    on_row_menu: {
                        let w = shell.clone();
                        Rc::new(move |id, at, _, cx| {
                            let _ = w.update(cx, |shell, cx| shell.open_menu(id, at, cx));
                        })
                    },
                },
                window,
                cx,
            )
        } else {
            // "{n} online" needs the read that the member list shares ([`members::ensure_access`]).
            if let Some(community) = self.community
                && state.connection.status == ConnectionStatus::Online
            {
                let w = window.window_handle().window_id();
                crate::screens::members::ensure_access(w, community, self.client.as_ref(), cx);
            }
            channel_list::render(
                &channel_list::ListModel {
                    state: &state,
                    community: self.community,
                    selected: self.channel,
                    online: self.community.and_then(|community| {
                        dilla_client::features::members::online_count(&state, community)
                    }),
                    // People in the server's voice calls (17); the people away are not in voice.
                    in_voice: self.community.map_or(0, |community| {
                        crate::screens::voice::in_voice(&state, community)
                    }),
                    can_add: owner && !has_categories,
                    can_add_in_category: owner && has_categories,
                    collapsed: &self.collapsed,
                    settings,
                    server_menu_open: self.server_menu_open,
                },
                &handlers,
                window,
                cx,
            )
            .into_any_element()
        };

        let (w_mic, w_deaf) = (shell.clone(), shell.clone());
        let (w_status_open, w_status_pick) = (shell.clone(), shell.clone());
        let (muted, deafened) = self.mic_and_deaf(cx);
        let own = crate::screens::voice::own_switches(self.window_id, &state, cx);
        let panel = user_panel::render(
            &user_panel::PanelModel {
                name: &me,
                choice: state.profile.presence_choice.unwrap_or_default(),
                shown: user_panel::shown_choice(&state, self.community),
                status_msg: &status_msg,
                status_menu_open: self.status_menu_open,
                in_room: in_room.as_deref(),
                muted,
                deafened,
                locked: dilla_client::features::voice_moderation::own_locked(&state),
                ptt: self.client.as_ref().and_then(|c| {
                    use dilla_client::features::voice_prefs::values::{InputMode, VoiceValues};
                    (VoiceValues::read(&c.prefs()).mode == InputMode::Ptt).then_some(own.ptt_held)
                }),
                // Task 5: this device is in the speaking set while its own ring is lit and its microphone sends
                // (voice/session.rs, `Call::local_speaking`).
                speaking: state
                    .account
                    .device_id
                    .is_some_and(|d| state.voice.speaking.contains(&d)),
                // Wire 9: the own picture is fetched first.
                picture: state.account.user_id.and_then(|u| {
                    super::avatars::user_picture(
                        wid,
                        u,
                        dilla_client::features::avatars::FetchPriority::Own,
                        cx,
                    )
                }),
            },
            &user_panel::PanelHandlers {
                on_mute: Rc::new(move |_, cx| {
                    let _ = w_mic.update(cx, |shell, cx| shell.set_mic(cx));
                }),
                on_deafen: Rc::new(move |_, cx| {
                    let _ = w_deaf.update(cx, |shell, cx| shell.set_deaf(cx));
                }),
                on_status_open: Rc::new(move |open, _, cx| {
                    let _ =
                        w_status_open.update(cx, |shell, cx| shell.set_status_menu_open(open, cx));
                }),
                on_status_pick: Rc::new(move |choice, _, cx| {
                    let _ = w_status_pick.update(cx, |shell, cx| shell.choose_status(choice, cx));
                }),
            },
        );
        let dock = slots::dock(window, cx);
        // `.d-app-shell__sidebar` is --bg-2 throughout; the voice panel draws its own `--surface` fill, flush on the user
        // panel (voice panel spec, Layout).
        let sidebar = div()
            .relative()
            .flex_none()
            .w(Pixels::from(panes.sidebar))
            .h_full()
            .bg(color::BG_2)
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(color::BG_2)
                    .border_r_1()
                    .border_color(color::HAIRLINE)
                    .id("sidebar-list")
                    .landmark(
                        Role::Navigation,
                        t(if self.home_shown() {
                            "shell.dms.label"
                        } else {
                            "shell.channels.label"
                        }),
                    )
                    .child(list),
            )
            // The voice panel, now playing on top of it (17, 21), flush on the user panel, on every route during a call (R13).
            .children(dock)
            .child(panel)
            .children(self.status_error.then(user_panel::status_error));
        #[cfg(feature = "automation")]
        let sidebar = sidebar.child(crate::automation::bounds_probe("shell-sidebar"));

        div()
            .size_full()
            .flex()
            .child(rail_view)
            .child(sidebar)
            .into_any_element()
    }

    /// The conversation (the header, the log, the composer and the aside) or what takes its place: a call's stage,
    /// the mentions inbox, an empty view.
    fn render_main(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        {
            // The seasonal layer sheds its piles when this changes, even if the new view has the same layout.
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (
                self.community,
                self.channel,
                self.dm_view,
                self.activity_view,
            )
                .hash(&mut h);
            crate::screens::effects::note_view(self.window_id, h.finish(), cx);
        }
        let state = self.state.clone();
        let ctx = self.part_ctx(cx);
        let channel_record = self.open_channel_record();
        let channel = channel_record.as_ref();
        let shell = cx.entity().downgrade();
        let window_width = f32::from(window.viewport_size().width);
        let column = window_width >= COLUMN_FROM;
        let panes = self.panes(window_width, column);
        // The header's count follows the member list: the people who can see the channel (Important 2, follow-ups 3).
        let members = self.community.map_or(0, |c| {
            crate::screens::members::header_count(
                &state,
                c,
                if self.dm_view { None } else { self.channel },
            )
        });
        let weak = shell.clone();
        let on_toggle: header::OnToggle = Rc::new(move |kind, window, cx| {
            // The pane's reaction grid goes with the pane, whichever way it is closed.
            if matches!(kind, AsideKind::Threads) {
                crate::screens::reactions::picker::close_thread_grid(window, cx, false);
            }
            let _ = weak.update(cx, |shell, cx| shell.toggle_aside(kind, window, cx));
        });
        let stage = self.stage_channel();
        let stage_aside = self.stage_aside.filter(|_| stage.is_some());
        let full = crate::screens::voice::fullscreen_tile(self.window_id, cx).is_some();
        let chat_open = stage_aside == Some(AsideKind::Chat);
        // What of the own call's chat this draw shows: with its pane open a line is read, else it is new.
        let own = stage
            .as_ref()
            .is_some_and(|c| crate::screens::voice::chat::is_own(&state, c));
        let shown = crate::screens::voice::chat::Shown {
            pane: own && chat_open && !full,
            button: own && !full,
        };
        crate::screens::voice::chat::set_shown(shown, window, cx);
        if let Some(c) = &stage {
            let count = crate::screens::members::count_beside(&state, c);
            let beside = if stage_aside.is_some() {
                panes.aside + HAIRLINE_W
            } else {
                0.0
            };
            let room = window_width - f32::from(layout::RAIL) - panes.sidebar - beside;
            let news = if own && !full {
                crate::screens::voice::chat::news(self.window_id, cx)
            } else {
                Default::default()
            };
            let buttons = vec![
                header::AsideButton::chat(
                    room >= CHAT_WORD_FROM,
                    news,
                    chat_open,
                    self.chat_button.clone(),
                ),
                header::AsideButton::members(
                    count,
                    stage_aside == Some(AsideKind::Members),
                    Some(self.members_button.clone()),
                ),
            ];
            let buttons = header::aside_buttons(buttons, &on_toggle)
                .capture_any_mouse_down(Self::note_press(cx))
                .into_any_element();
            crate::screens::voice::set_title_end(self.window_id, Some(buttons), cx);
        }
        // A voice channel has an aside of its own beside its stage, and none beside the AFK page or a full-screen tile.
        let aside = if channel.is_some_and(|c| c.kind == 1) {
            crate::screens::threads::forget_ledges(window.window_handle().window_id(), cx);
            stage
                .filter(|_| stage_aside.is_some() && !full)
                .and_then(|c| {
                    let (close, escape) = (shell.clone(), shell.clone());
                    let on_close = Rc::new(move |window: &mut Window, cx: &mut gpui::App| {
                        let _ = close.update(cx, |shell, cx| {
                            shell.close_stage_aside(Closed::ByHand, window, cx)
                        });
                    });
                    if chat_open {
                        let at = crate::screens::voice::chat::PaneIn {
                            channel: &c,
                            clock: self.clock,
                            width: panes.aside,
                            button: &self.chat_button,
                            on_close,
                        };
                        return crate::screens::voice::chat::pane(at, window, cx);
                    }
                    crate::screens::members::pane_beside(
                        &c,
                        on_close,
                        Rc::new(move |window, cx| {
                            let _ = escape.update(cx, |shell, cx| {
                                window.focus(&shell.members_button, cx);
                            });
                        }),
                        window,
                        cx,
                    )
                })
                .map(|pane| {
                    pane.track_focus(&self.aside_focus)
                        .capture_any_mouse_down(Self::note_press(cx))
                        .into_any_element()
                })
        } else {
            slots::aside(self.route(), window, cx)
        };
        // `.d-app-shell__aside`: the pane's width is its content's; its 1px border-left is outside it. The shell draws the
        // aside as a column beside main at every width (no guest draws an overlay of its own under 64rem), so the log is
        // narrower by it at every width too (Jonas 2026-12-06: under 64rem the rows ran under the members pane).
        let aside_width = if aside.is_some() {
            panes.aside + HAIRLINE_W
        } else {
            0.0
        };
        let log_width = window_width - f32::from(layout::RAIL) - panes.sidebar - aside_width;
        // The reaction bars wrap to the message column (10).
        crate::screens::reactions::set_log_width(window.window_handle().window_id(), log_width, cx);
        // A stage fills the same column: its tiles and its bar fit it.
        crate::screens::voice::set_stage_width(self.window_id, log_width, cx);
        // The threads pane fills the aside column: its rows wrap at the column's width, whatever it was dragged to.
        crate::screens::threads::set_pane_width(
            window.window_handle().window_id(),
            panes.aside,
            cx,
        );
        let ring = crate::screens::ring::ring_banner(window, cx);
        // Built after the stage's own setters above (`set_come_back`, `ring::provide`): the AFK stage reads them as it is made.
        // The log's "started music" cards read their players only while the log is on screen (Decision D10): a stage in its
        // place, or no channel, shows none.
        let takeover = channel.and_then(|c| slots::main_takeover(c, window, cx));
        if takeover.is_some() || channel.is_none() {
            // The log unmounts: it mounts anew (and enters again) when its conversation is back.
            crate::screens::messages::ui::ui(window, cx).update(cx, |u, _| u.unmount_log());
            crate::screens::bot_admin::player::cards_off_screen(
                window.window_handle().window_id(),
                cx,
            );
            // No log, no GIF card plays: their decodes go (Task 4).
            crate::screens::attachments::ui::gifs_off_screen(
                window.window_handle().window_id(),
                cx,
            );
        }
        let log = match channel {
            Some(_) if takeover.is_some() => div().into_any_element(),
            Some(c) => {
                let weak = shell.clone();
                let scroll = self.log.clone();
                let on_wheel: timeline::OnWheel = Rc::new(move |up, cx| {
                    // Up leaves the end; reaching the end again follows it.
                    let at_end = scroll.offset().y <= -scroll.max_offset().y + Pixels::from(1.0f32);
                    let _ = weak.update(cx, |shell, cx| {
                        shell.pinned = !up && at_end;
                        cx.notify();
                    });
                });
                let on_earlier = load_earlier(
                    self.client.clone(),
                    c.id,
                    crate::screens::messages::ui::ui(window, cx),
                    window.window_handle().window_id(),
                );
                // A `<#id>` pill in the log opens its channel as its row in the list does. The pill only opens a channel
                // the reader may see, checked again at the click: one gone, or hidden since it was drawn, opens nothing.
                let weak = shell.clone();
                let open_channel: crate::screens::messages::ui::OnOpenChannel =
                    Rc::new(move |id, cx| {
                        let _ = weak.update(cx, |shell, cx| {
                            if timeline::may_open_channel(&shell.state, id) {
                                shell.select(id, cx);
                            }
                        });
                    });
                let log = crate::screens::messages::ui::ui(window, cx);
                let (weak, at) = (shell.clone(), log.downgrade());
                let open_message: crate::screens::messages::ui::OnOpenMessage =
                    Rc::new(move |channel, msg, since, cx| {
                        let _ = weak.update(cx, |shell, cx| {
                            shell.open_case(channel, msg, since, at.upgrade(), cx);
                        });
                    });
                log.update(cx, |u, _| {
                    u.open_channel = Some(open_channel);
                    u.open_message = Some(open_message);
                });
                timeline::render(
                    &state,
                    c,
                    self.clock,
                    log_width,
                    &self.log,
                    self.pinned,
                    on_wheel,
                    on_earlier,
                    &ctx,
                    window,
                    cx,
                )
                .into_any_element()
            }
            // An account in no server: "Start a server" and "Join a server" (Shell.tsx `noServerState`, Task 25).
            None if no_server(&state) => crate::screens::create::empty_view(&ctx, window, cx),
            None => div().size_full().bg(color::BG).into_any_element(),
        };
        // A DM: the call's notice strip under the header while this device is not in its call. Its call is in the DM row's
        // menu (Ruling Z), not in the header.
        let dm_strip = channel
            .filter(|dm| self.dm_view && !crate::screens::voice::joined(&state, dm.id))
            .and_then(|dm| crate::screens::voice::ring_notice(&state, dm));
        // While this device is in the DM's call, its box sits over the log, at most 40 % of the conversation (17).
        let dm_box = channel
            .filter(|_| self.dm_view)
            .and_then(|dm| slots::dm_call(dm, window, cx));

        let main = div()
            .id("shell-main-region")
            .a11y_unnamed(Role::Main)
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(ring.map(|r| div().flex_none().child(r)));
        // An account in no server with no conversation open: the main column is the empty view alone (Shell.tsx `main =
        // noServerState`: no channel header, no composer).
        let no_server = takeover.is_none() && channel.is_none() && no_server(&state);
        let weak = shell.clone();
        let weak_more = shell.clone();
        let inbox = self.activity_view.then(|| {
            super::activity::view(
                &state,
                &super::activity::Handlers {
                    on_open: Rc::new(move |row, window, cx| {
                        let ui = crate::screens::messages::ui::handle(window, cx);
                        let _ = weak.update(cx, |shell, cx| shell.open_mention(row, ui, cx));
                    }),
                    on_more: Rc::new(move |_, cx| {
                        let _ = weak_more.update(cx, |shell, cx| {
                            if let Some(client) = &shell.client {
                                let more = client.mentions().more();
                                cx.background_spawn(async move {
                                    let _ = more.await;
                                })
                                .detach();
                            }
                        });
                    }),
                },
                window,
                cx,
            )
        });
        // Seasonal effects: the composer is a view of its own, drawn only by the last branch below; in every other one it
        // holds no ledge (a popover it opened included).
        let composer_gone = self.composer.entity_id();
        let this_window = window.window_handle().window_id();
        let main = match takeover {
            Some(stage) => {
                dilla_desktop_ui::ledge::forget(this_window, composer_gone, cx);
                main.child(div().flex_1().min_h_0().flex().flex_col().child(stage))
            }
            // Shell.tsx checks `noServerState` before it leaves `main` null, so the no-server view wins on `/dm` too.
            // The mentions inbox: the whole column, no header and no composer.
            None if self.activity_view => {
                dilla_desktop_ui::ledge::forget(this_window, composer_gone, cx);
                main.child(div().flex_1().min_h_0().children(inbox))
            }
            None if no_server => {
                dilla_desktop_ui::ledge::forget(this_window, composer_gone, cx);
                main.child(div().flex_1().min_h_0().relative().child(log))
            }
            // `/dm` with no conversation open: no header and no composer, and the column says what to do (Task 9; Shell.tsx
            // left it null).
            None if dm_home_is_empty(self.dm_view, channel.is_some()) => {
                dilla_desktop_ui::ledge::forget(this_window, composer_gone, cx);
                main.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .bg(color::BG)
                        .child(dms::home::empty_view(self.community, self.client.clone())),
                )
            }
            None => main
                .child(header::render(
                    &header::HeaderModel {
                        channel,
                        members,
                        privacy_unknown: channel
                            .is_some_and(|c| state.private_unread.contains(&c.id)),
                        // Members is pressed while the members area's pane is open (Task 14's `is_open`).
                        aside: self.aside.or_else(|| {
                            (aside.is_some()
                                && crate::screens::members::is_open(
                                    window.window_handle().window_id(),
                                    cx,
                                ))
                            .then_some(AsideKind::Members)
                        }),
                        threads_focus: Some(self.threads_button.clone()),
                        members_focus: Some(self.members_button.clone()),
                        dm: self.dm_view.then(|| {
                            channel
                                .and_then(|c| state.dms.get(c.id))
                                .and_then(|d| dms::home::dm_topic(&state, d))
                        }),
                    },
                    &on_toggle,
                ))
                .children(dm_strip.map(|s| div().flex_none().child(s)))
                .children(
                    crate::screens::messages::notice(channel.map(|c| c.id), window, cx)
                        .map(|n| div().flex_none().child(n)),
                )
                .child({
                    // MessageLog.tsx `present`: away from the newest message, a bar over the log's foot says so and
                    // offers the jump back.
                    let away = channel.is_some() && !self.pinned;
                    let weak = shell.clone();
                    let bar = away.then(|| {
                        let bar = dilla_desktop_ui::components::shell::present::PresentBar::new(
                            "log-jump",
                            t("layout.log.older"),
                            t("layout.log.jump"),
                        )
                        .on_jump(move |_, _, cx| {
                            let _ = weak.update(cx, |shell, cx| shell.jump_to_present(cx));
                        });
                        let wrapped = div().absolute().left_0().right_0().bottom_0().child(bar);
                        #[cfg(feature = "automation")]
                        let wrapped = wrapped.child(crate::automation::bounds_probe("log-present"));
                        wrapped
                    });
                    // After the log's rows: the GIFs no card saw this frame let go of their decodes (Task 4).
                    let log = div()
                        .flex_1()
                        .min_h_0()
                        .relative()
                        .child(log)
                        .children(bar)
                        .child(crate::screens::attachments::gifs_frame_end(
                            window.window_handle().window_id(),
                        ));
                    // The log's viewport, for a fixture's press on the log (`messages/log-earlier`).
                    #[cfg(feature = "automation")]
                    let log = log.child(crate::automation::bounds_probe("message-log"));
                    div()
                        .flex_1()
                        .min_h_0()
                        .flex()
                        .flex_col()
                        .children(dm_box)
                        .child(log)
                })
                .child(div().flex_none().child(self.composer.clone())),
        };
        #[cfg(feature = "automation")]
        let main = main
            .relative()
            .child(crate::automation::bounds_probe("shell-main"));

        // The aside is a column beside main at every width; from 64rem of window it also takes a splitter and counts in the
        // panes' clamps.
        let threads = self.aside == Some(AsideKind::Threads);
        let aside_column = aside.map(|a| {
            let column = div().id("shell-aside");
            let column = if threads {
                column.a11y_unnamed(Role::Complementary)
            } else {
                let name = if chat_open {
                    "callChat.region"
                } else {
                    "members.region"
                };
                column.landmark(Role::Complementary, t(name))
            };
            column
                .flex_none()
                .w(Pixels::from(panes.aside + HAIRLINE_W))
                .h_full()
                .overflow_hidden()
                .border_l_1()
                .border_color(color::HAIRLINE)
                .child(a)
        });

        let sidebar_input = self.pane_input(window_width, column);
        let aside_splitter = (aside_column.is_some() && column).then(|| {
            let (w_press, w_set) = (shell.clone(), shell.clone());
            let (lo, hi) = range(Pane::Aside, &sidebar_input, panes.sidebar);
            let splitter = Splitter::new("splitter-aside", Pane::Aside, &self.aside_splitter)
                .label(t("pane.resize.aside"))
                .at(window_width
                    - f32::from(layout::RAIL)
                    - panes.sidebar
                    - panes.aside
                    - HAIRLINE_W
                    - dilla_desktop_ui::components::shell::splitter::HIT / 2.0)
                .range(panes.aside, lo, hi)
                .dragging(self.drag.is_some_and(|d| d.pane == Pane::Aside))
                .on_press(move |x, _, cx| {
                    let _ = w_press.update(cx, |shell, _| {
                        shell.begin_drag(Pane::Aside, f32::from(x), window_width)
                    });
                })
                .on_set(move |key, _, cx| {
                    let _ = w_set.update(cx, |shell, cx| {
                        shell.on_splitter_key(Pane::Aside, key, window_width, cx)
                    });
                });
            #[cfg(feature = "automation")]
            let splitter = splitter.probe(
                div()
                    .absolute()
                    .size_full()
                    .child(crate::automation::bounds_probe("splitter-aside"))
                    .child(crate::automation::focus_probe(
                        "splitter-aside",
                        &self.aside_splitter,
                    )),
            );
            splitter
        });

        div()
            .size_full()
            .relative()
            .flex()
            .child(main)
            // The thread or members pane (11, 14).
            .children(aside_column)
            .children(aside_splitter)
            .into_any_element()
    }
}

/// Who closes the aside beside a stage.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Closed {
    /// Its button, or the one in its head.
    ByHand,
    /// The window, which got too narrow for a column aside.
    Narrow,
}

impl Render for ShellView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "test-hooks")]
        super::redraws::drew(self.window_id, super::redraws::Panel::Shell, cx);
        // Seasonal effects: a dialog or menu the shell draws leaves its ledges anew each draw.
        dilla_desktop_ui::ledge::begin(window, cx);
        // The composer says again where notices stand, if this draw has one. A draw of this view draws its cached parts
        // too (gpui draws a dirty view's children anew), so the conversation is never reused after this.
        dilla_desktop_ui::components::toast::forget_notice_column(
            window.window_handle().window_id(),
            cx,
        );
        self.parts.drew_shell();
        // Every notify of the shell draws its cached parts again (a call's frame redraws the video layer alone).
        if self.parts_observed.is_none() {
            self.parts_observed = Some(cx.observe_self(|this, cx| this.parts.notify(cx)));
        }
        // The last drawn frame keeps this view (and its composer) until the window draws again: release lets go of
        // their client at once (review M5).
        if let Some(client) = self.client.clone() {
            crate::release::hold(&client, &cx.entity(), |s: &mut Self, _| s.client = None, cx);
            crate::release::hold(&client, &self.composer, |c, cx| c.let_go(cx), cx);
        }
        let state = self.state.clone();
        // The pictures every avatar of this window draws are resolved against this render's state (wire 9).
        let wid = window.window_handle().window_id();
        if let Some(client) = &self.client {
            super::avatars::serve(client, wid, &state, cx);
            super::emoji_images::serve(client, wid, cx);
        }
        let channel_record = self.open_channel_record();
        let channel = channel_record.as_ref();
        // The call's changes are read out as useCall.tsx announces them: joined, left, the microphone and the sound.
        let (muted_now, deaf_now) = self.mic_and_deaf(cx);
        let call_now = CallHeard {
            room: heard_room(
                in_room_name(&state),
                &state.voice.call,
                self.heard_call.as_ref(),
            ),
            rejoining: (state.voice.call.phase == dilla_client::calls::CallPhase::WaitingForRemove)
                .then(|| crate::screens::voice::call_place(&state))
                .flatten(),
            muted: muted_now,
            deafened: deaf_now,
            label: panel::label_of(&state.voice.call),
            place: crate::screens::voice::call_place(&state),
        };
        if self.heard_call.as_ref() != Some(&call_now) {
            // The call's own stage speaks its paused notice itself (R9), so "Call paused." is not said there.
            let on_own_stage = panel::on_own_stage(&state.voice.call, self.route());
            if let Some(text) = self
                .heard_call
                .as_ref()
                .and_then(|before| call_announcement(before, &call_now, on_own_stage))
            {
                dilla_desktop_ui::a11y::announce(text, window, cx);
            }
            self.heard_call = Some(call_now);
        }
        // A message someone else just sent to the open log is read out (MessageLog.tsx's `aria-live`).
        if let Some(c) = channel
            && let Some((key, text)) = timeline::arrival(&state, c, self.clock, self.heard.as_ref())
        {
            self.heard = Some(key);
            if let Some(text) = text {
                dilla_desktop_ui::a11y::announce_once_polite(text, window, cx);
            }
        }
        // The recovery-data warning is read out as its state turns on, last, so nothing above replaces it. Once: the
        // banner is no alert, and holds the text for a reader's cursor when the line has left the live region.
        // After this draw: during one, no further frame can be asked for, and this one already has its live region.
        let mismatch = root_mismatch_line(&state);
        let turned_on = mismatch.is_some() && !self.heard_root_mismatch;
        self.heard_root_mismatch = mismatch.is_some();
        if let Some(line) = mismatch.filter(|_| turned_on) {
            window.defer(cx, move |window, cx| {
                dilla_desktop_ui::a11y::announce_once(line, window, cx);
            });
        }
        let mut ctx = self.slot_cx();
        // A banner's action (a dismissed removal notice) gives the focus back to the composer.
        ctx.composer = Some(gpui::Focusable::focus_handle(self.composer.read(cx), cx));
        // The threads area reads this shell's view (its pane, the header's toggle, the reply keys), and the Threads button
        // is pressed while a thread is open (11).
        crate::screens::threads::sync(&ctx, window, cx);
        crate::screens::threads::set_button(&self.threads_button, window, cx);
        let voice_channel = channel.is_some_and(|c| c.kind == 1);
        self.aside = (!voice_channel && crate::screens::threads::is_open(&ctx, self.window_id, cx))
            .then_some(AsideKind::Threads);
        let wide = f32::from(window.viewport_size().width) >= COLUMN_FROM;
        self.settle_stage_aside(wide, window, cx);
        // What the viewer may do in the open channel, from the roles slice (14), gates reply and thread (11); told only
        // when it changes, so the publish does not loop.
        if let (Some(client), Some(open)) = (&self.client, self.channel.filter(|_| !self.dm_view)) {
            let bits = dilla_client::features::roles::viewer_channel_bits(&state, open);
            if state.threads.channel_bits.get(&open).copied() != bits {
                client.threads().set_channel_bits(open, bits);
            }
        }
        let shell = cx.entity().downgrade();
        let window_width = f32::from(window.viewport_size().width);
        let column = window_width >= COLUMN_FROM;
        let panes = self.panes(window_width, column);
        // The DM area asks the shell to go somewhere through this (13).
        let nav = shell.clone();
        dms::set_navigator(
            window.window_handle().window_id(),
            Rc::new(move |to, _, cx| {
                let route = match to {
                    dms::Nav::Dm(dm) => Route::Dm(dm),
                    dms::Nav::Channel { community, channel } => Route::Channel {
                        community,
                        channel: Some(channel),
                    },
                    dms::Nav::Privacy => Route::Settings(Some(UserSection::SafetyNumbers)),
                    dms::Nav::Devices => Route::Settings(Some(UserSection::Devices)),
                    dms::Nav::SignIn => {
                        let _ = nav.update(cx, |shell, cx| {
                            shell.navigate_at(
                                Route::Settings(Some(UserSection::Signin)),
                                Some(crate::screens::factor::changes::ANCHOR),
                                cx,
                            );
                        });
                        return;
                    }
                };
                let _ = nav.update(cx, |shell, cx| shell.navigate(route, cx));
            }),
            cx,
        );
        // The members aside reads the slot context the shell holds (its hook takes none of its own; Task 14).
        crate::screens::members::sync(window.window_handle().window_id(), &ctx, cx);
        let mut banners = slots::banners(&ctx, window, cx);
        // The one-time prompt to turn sync on (Part C wave 2): its Turn on sync opens Settings -> Sync.
        let to_sync = shell.clone();
        banners.extend(crate::screens::user_settings::sync::banner(
            &ctx,
            Rc::new(move |_, cx| {
                let _ = to_sync.update(cx, |shell, cx| shell.open_sync(cx));
            }),
        ));
        // What the search palette (23) draws with, and how it opens a result.
        let host = cx.entity().downgrade();
        search::provide(
            window.window_handle().window_id(),
            SearchEnv {
                ctx: ctx.clone(),
                navigate: Rc::new(move |target, window, cx| {
                    let ui = crate::screens::messages::ui::handle(window, cx);
                    host.update(cx, |shell, cx| shell.open_search_result(target, ui, cx))
                        .unwrap_or(NavOutcome::Gone)
                }),
            },
            cx,
        );
        let mut overlays = slots::overlays(&ctx, window, cx);
        if let Some(menu) = self.menu {
            let (w_sel, w_open) = (shell.clone(), shell.clone());
            let name = state.channel(menu.channel).map_or_else(
                || {
                    state
                        .dms
                        .get(menu.channel)
                        .map_or_else(String::new, |d| dm_title(&state, d))
                },
                |c| c.name.clone(),
            );
            overlays.push(
                ActionMenu::new(
                    "channel-menu",
                    tf("nav.channel.menuOf", &[("name", name.as_str())]),
                    self.menu_items(menu.channel),
                )
                .open(true)
                .at(menu.at)
                .no_trigger(None)
                .on_select(move |item, window, cx| {
                    let id = menu.channel;
                    let _ = w_sel.update(cx, |shell, cx| shell.choose(id, item, window, cx));
                })
                .on_open_change(move |open, _, cx| {
                    if !open {
                        let _ = w_open.update(cx, |shell, cx| {
                            shell.menu = None;
                            cx.notify();
                        });
                    }
                })
                .into_any_element(),
            );
        }
        // The call code, from a voice row's menu; it goes with the call.
        if let Some(channel) = self.code_for {
            match call_code_of(&state, channel) {
                Some(code) => {
                    let close = shell.clone();
                    overlays.push(
                        Dialog::new("call-code-dialog", t("voice.code"), t("dialog.close"))
                            .body(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(crate::layout::CALL_CODE_HELP_GAP)
                                    .child(
                                        dilla_desktop_ui::text::line(
                                            crate::screens::voice::group_code(&code),
                                            text::MD,
                                            dilla_desktop_ui::text::line_height(text::MD, 1.3),
                                            color::FG,
                                        )
                                        .tracking(dilla_desktop_ui::metrics::LABEL_TRACKING),
                                    )
                                    .child(dilla_desktop_ui::text::flow_paragraph(
                                        t("voice.codeHelp"),
                                        text::XS,
                                        dilla_desktop_ui::text::line_height(text::XS, 1.3),
                                        color::FG_2,
                                    )),
                            )
                            .on_close(move |_, cx| {
                                let _ = close.update(cx, |shell, cx| {
                                    shell.code_for = None;
                                    cx.notify();
                                });
                            })
                            .into_any_element(),
                    );
                }
                None => self.code_for = None,
            }
        }
        // The channel edit dialog (and the private-channel question it can ask) sits over the shell until it closes.
        if let Some(body) = self.channel_edit.clone() {
            if body.read(cx).dialog_open() {
                overlays.extend(body.update(cx, |b, cx| b.edit_dialogs(window, cx)));
            } else {
                self.channel_edit = None;
            }
        }
        // The open palette is one of these too; a second Ctrl+K over it is ignored either way.
        self.overlay_open = !overlays.is_empty();
        // The ring banner (18) reads this window's view; it is the first thing in the main column (AppShell's `ring`), not
        // an overlay, so it never blocks Ctrl+K.
        crate::screens::ring::provide(
            crate::screens::ring::RingEnv { ctx: ctx.clone() },
            window,
            cx,
        );
        // A voice channel's stage takes over the conversation (17): its own header, the tiles and the controls.
        // The AFK page's Come back opens a text channel this person can send in (Shell.tsx `onLeaveAfk`).
        let back = shell.clone();
        crate::screens::voice::set_come_back(
            self.window_id,
            Rc::new(move |_, cx| {
                let _ = back.update(cx, |shell, cx| shell.leave_afk(cx));
            }),
            cx,
        );
        // The person menu's Move to opens the room it moved to (Shell.tsx `openVoice`).
        let open = shell.clone();
        crate::screens::voice::set_open_voice(
            self.window_id,
            Rc::new(move |id, cx| {
                let _ = open.update(cx, |shell, cx| shell.select(id, cx));
            }),
            cx,
        );
        // The call panel's name opens the call (its voice channel, or its DM).
        let to_call = shell.clone();
        crate::screens::voice::set_open_route(
            self.window_id,
            Rc::new(move |route, cx| {
                let _ = to_call.update(cx, |shell, cx| shell.navigate(route, cx));
            }),
            cx,
        );
        let to_chat = shell.clone();
        crate::screens::voice::chat::set_open(
            self.window_id,
            Rc::new(move |window, cx| {
                let _ = to_chat.update(cx, |shell, cx| shell.open_call_chat(window, cx));
            }),
            cx,
        );
        let (w_press, w_set) = (shell.clone(), shell.clone());
        let sidebar_input = self.pane_input(window_width, column);
        let (lo, hi) = range(Pane::Sidebar, &sidebar_input, panes.aside);
        let sidebar_splitter =
            Splitter::new("splitter-sidebar", Pane::Sidebar, &self.sidebar_splitter)
                .label(t("pane.resize.sidebar"))
                .at(f32::from(layout::RAIL) + panes.sidebar
                    - dilla_desktop_ui::components::shell::splitter::HIT / 2.0)
                .range(panes.sidebar, lo, hi)
                .dragging(self.drag.is_some_and(|d| d.pane == Pane::Sidebar))
                .on_press(move |x, _, cx| {
                    let _ = w_press.update(cx, |shell, _| {
                        shell.begin_drag(Pane::Sidebar, f32::from(x), window_width)
                    });
                })
                .on_set(move |key, _, cx| {
                    let _ = w_set.update(cx, |shell, cx| {
                        shell.on_splitter_key(Pane::Sidebar, key, window_width, cx)
                    });
                });
        #[cfg(feature = "automation")]
        let sidebar_splitter = sidebar_splitter.probe(
            div()
                .absolute()
                .size_full()
                .child(crate::automation::bounds_probe("splitter-sidebar"))
                .child(crate::automation::focus_probe(
                    "splitter-sidebar",
                    &self.sidebar_splitter,
                )),
        );
        let weak = shell.clone();
        // The bell's reminders popover (20): its badge, and the popover itself while open.
        let wid = window.window_handle().window_id();
        let reminders = crate::screens::commands::reminders::popover(&ctx, window, cx);
        let (reminders_due, reminders_open) =
            crate::screens::commands::reminders::bell_state(wid, &state, cx);
        let bell_focus = crate::screens::commands::reminders::bell_focus(wid, cx);
        if self.controls {
            titlebar::note_menu_window(window, cx);
            // After this frame, outside the borrows GPUI holds while it draws (the Wayland patch needs them free).
            crate::native::attach_menu_later(window, cx);
        }
        let titlebar = titlebar::render(
            &titlebar::TitlebarModel {
                controls: self.controls,
                maximized: window.is_maximized(),
                search_hint: SEARCH_HINT,
                reminders_due,
                reminders_open,
                bell_focus: Some(bell_focus),
                menu_open: titlebar::window_menu_open(window, cx),
                menu_button: crate::native::menu_button_shown(window, cx),
                instance: self
                    .client
                    .as_ref()
                    .map(|c| c.instance().server.to_string())
                    .unwrap_or_default(),
                seasonal: crate::screens::effects::button(cx).map(|(scene, on)| {
                    titlebar::SeasonalButton {
                        icon: crate::screens::effects::icon_of(scene),
                        on,
                    }
                }),
            },
            &titlebar::TitlebarHandlers {
                on_settings: Rc::new(move |_, cx| {
                    let _ = weak.update(cx, |shell, cx| shell.navigate(Route::Settings(None), cx));
                }),
                // The search field opens the palette (23).
                on_search: Rc::new(|window, cx| {
                    search::request_open_in(window.window_handle().window_id(), cx)
                }),
                on_reminders: Rc::new(|window, cx| {
                    crate::screens::commands::reminders::bell_pressed(window, cx)
                }),
                on_seasonal: Rc::new(|window, cx| {
                    let result = if crate::screens::effects::prefs::is_on(cx) {
                        crate::screens::effects::prefs::turn_off(cx).map(|_| ())
                    } else {
                        crate::screens::effects::prefs::turn_on(cx)
                    };
                    if result.is_err() {
                        dilla_desktop_ui::components::toast::show_error_toast_in(
                            Some(window.window_handle().window_id()),
                            t("effects.saveFailed"),
                            cx,
                        );
                    }
                }),
            },
            reminders,
            self.controls
                .then(|| titlebar::window_menu(window, cx))
                .flatten(),
            cx,
        );

        // A voice channel's stage takes the conversation's place (17): its own part, the call's frames repaint it.
        let stage_route = channel.is_some_and(|c| c.kind == 1);
        div()
            .id("shell")
            .key_context(keys::CONTEXT)
            .track_focus(&self.focus)
            // Ctrl+K (23) and Ctrl+F do not open the palette over the channel menu or another overlay (the web's guard).
            .capture_action(
                cx.listener(|this, _: &search::keys::OpenSearch, window, cx| {
                    this.refuse_palette(window, cx);
                }),
            )
            .capture_action(
                cx.listener(|this, _: &search::keys::OpenChannelSearch, window, cx| {
                    this.refuse_palette(window, cx);
                }),
            )
            .on_action(|_: &FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPrevious, window, cx| window.focus_prev(cx))
            // Escape on a message row goes to the composer (Conversation.tsx `rowKey`).
            .on_action(
                cx.listener(|this, _: &timeline::FocusComposer, window, cx| {
                    let field = gpui::Focusable::focus_handle(this.composer.read(cx), cx);
                    window.focus(&field, cx);
                }),
            )
            .on_action(
                cx.listener(|this, _: &keys::PreviousChannel, _, cx| this.step_channel(-1, cx)),
            )
            .on_action(cx.listener(|this, _: &keys::NextChannel, _, cx| this.step_channel(1, cx)))
            .on_action(cx.listener(|this, _: &keys::HistoryBack, _, cx| {
                this.back(cx);
            }))
            .on_action(cx.listener(|this, _: &keys::HistoryForward, _, cx| {
                this.forward(cx);
            }))
            .on_action(cx.listener(|this, _: &keys::OpenSettings, _, cx| {
                this.navigate(Route::Settings(None), cx);
            }))
            // Ctrl+End: only while the log is away from its newest message and no overlay is up; else the key goes on.
            .on_action(cx.listener(|this, _: &keys::JumpToPresent, _, cx| {
                if this.pinned
                    || this.channel.is_none()
                    || this.overlay_open
                    || this.server_menu_open
                {
                    cx.propagate();
                    return;
                }
                this.jump_to_present(cx);
            }))
            // Ctrl+Shift+Enter: the open DM's call, as its header button (none while in it, or while a block holds it).
            .on_action(cx.listener(|this, _: &keys::CallOpenDm, window, cx| {
                // Shell.tsx: a held chord's auto-repeats do nothing.
                if !this.call_key.press(std::time::Instant::now()) {
                    return;
                }
                let dm = this.channel.filter(|_| this.dm_view);
                let startable = dm.is_some_and(|id| {
                    let in_call = crate::screens::voice::joined(&this.state, id);
                    let live = crate::screens::voice::count(&this.state, id) > 0;
                    crate::screens::ring::dm_call_start(&this.state, id, in_call, live).is_some()
                });
                match dm {
                    Some(id) if startable && !this.overlay_open && !this.server_menu_open => {
                        start_dm_call(id, window, cx)
                    }
                    _ => cx.propagate(),
                }
            }))
            // Ctrl+Shift+P: the open channel's members. Ctrl+Shift+T: its threads, or the chat of the call.
            .on_action(cx.listener(|this, _: &keys::ToggleMembers, window, cx| {
                this.on_pane_key(AsideKind::Members, window, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::ToggleThreads, window, cx| {
                this.on_pane_key(AsideKind::Threads, window, cx);
            }))
            // The chord's own key going up opens its latch for the next press.
            .capture_key_up(cx.listener(|this, e: &gpui::KeyUpEvent, _, _| {
                match e.keystroke.key.as_str() {
                    "enter" => this.call_key.release(),
                    "p" => this.members_key.release(),
                    "t" => this.threads_key.release(),
                    _ => {}
                }
            }))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if let Some(drag) = this.drag
                    && e.dragging()
                {
                    this.set_pane(
                        drag.pane,
                        Some(dragged_width(drag, f32::from(e.position.x))),
                        window_width,
                        cx,
                    );
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| {
                    if this.drag.take().is_some() {
                        this.commit_widths();
                    }
                }),
            )
            .size_full()
            .bg(color::BG)
            .font_family(font::MONO)
            .flex()
            .flex_col()
            .child(titlebar)
            // The offline link and version banners (24): across the whole window, under the top bar.
            .children(banners)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    // The rail and the sidebar, and the conversation (or a call's stage): cached panels of their own
                    // (smooth video fix round 1), so a call's frame redraws its stage alone.
                    .child(
                        div()
                            .flex_none()
                            .w(Pixels::from(f32::from(layout::RAIL) + panes.sidebar))
                            .h_full()
                            .child(self.parts.cached(Part::Sidebar)),
                    )
                    .child(
                        div().flex_1().min_w_0().h_full().child(
                            self.parts
                                .cached(if stage_route { Part::Stage } else { Part::Main }),
                        ),
                    )
                    .child(sidebar_splitter),
            )
            // The search palette, the dialogs and the channel menu, over everything.
            .children(overlays)
    }
}

/// The web's M-01 guard (Shell.tsx): Ctrl+K never opens the palette under a modal: a modal overlay the shell drew last
/// frame (`overlay_open`: the channel menu, the palette itself, a DM dialog), or focus inside a dialog or the settings
/// frame (`contexts`, the focused path's key contexts, carry the ui crate's overlay context).
fn palette_refused(overlay_open: bool, contexts: &[gpui::KeyContext]) -> bool {
    use dilla_desktop_ui::components::dialog::{MENU_CONTEXT, OVERLAY_CONTEXT};
    // An open action menu (its items carry `MENU_CONTEXT` while focused) is an overlay too (review m2).
    overlay_open
        || contexts
            .iter()
            .any(|c| c.contains(OVERLAY_CONTEXT) || c.contains(MENU_CONTEXT))
}

/// Starts the call of the DM `id` from `window` (its row's menu, Ctrl+Shift+Enter): one call per device, so a call
/// another instance window is in is left first, and the DM's call is joined through the ring gate.
fn start_dm_call(id: ChannelId, window: &mut Window, cx: &mut gpui::App) {
    let w = crate::screens::voice::wid(window);
    let Some(client) = crate::screens::voice::client_of(w, cx) else {
        return;
    };
    crate::screens::voice::after_leaving_other_calls(
        w,
        client.voice(),
        id,
        move |voice| voice.join_dm(id),
        cx,
    );
}

/// A mention as the palette's message hit: opening it is opening a search result at that message.
fn mention_hit(row: &dilla_client::state::MentionRow) -> dilla_client::state::search::SearchHit {
    dilla_client::state::search::SearchHit {
        channel: row.channel,
        community: row.community,
        seq: row.seq,
        snippet: String::new(),
        author: None,
        ts: Some(row.ts),
        thread_root: row.thread_root,
    }
}

/// `/dm` with no conversation open draws no header and no composer, only the "Pick a conversation or start one" state.
/// The caller has already answered the no-server state, which Shell.tsx checks first.
fn dm_home_is_empty(dm_view: bool, has_channel: bool) -> bool {
    dm_view && !has_channel
}

/// Shell.tsx `noServer`: `communities !== undefined && communities.length === 0`.
pub(crate) fn no_server(state: &AppState) -> bool {
    state.communities_loaded && state.communities.is_empty()
}

/// What a screen reader was last told of the call: the place this device is in (`None` out of a call) and the two
/// switches.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CallHeard {
    room: Option<String>,
    /// The place a rejoin is waiting to get back into (`CallPhase::WaitingForRemove`), `None` otherwise.
    rejoining: Option<String>,
    muted: bool,
    deafened: bool,
    /// The voice panel's label (`panel::label_of`), `None` while the call is idle. The ping is not heard (R9).
    label: Option<PanelLabel>,
    /// Where the call is (`call_place`) while it is not idle, `None` otherwise; empty while not known yet.
    place: Option<String>,
}

/// The place this device's call is in, as useCall.tsx's `whereOf` names it, once it is in.
fn in_room_name(state: &AppState) -> Option<String> {
    crate::screens::voice::in_room(state)
}

/// The room a screen reader is told the call is in: `in_room` (the call's place once it is in), else, while the call is
/// on its way to a channel (`Idle` with the next one set, F2, then joining or waiting to rejoin), the room it was last
/// told, so a move or a rejoin is not said to be left and its end is: a move says "You joined {B}" when it lands, and a
/// rejoin that gives up (back to plain `Idle`) says "You left {A}" (review I1).
fn heard_room(
    in_room: Option<String>,
    call: &dilla_client::state::voice::OwnCall,
    before: Option<&CallHeard>,
) -> Option<String> {
    let on_the_way = call.phase != dilla_client::calls::CallPhase::Idle || call.next.is_some();
    in_room.or_else(|| {
        on_the_way
            .then(|| before.and_then(|b| b.room.clone()))
            .flatten()
    })
}

/// useCall.tsx's announcements for a change from `before` to `now`: a rejoin's wait as it starts (`voice.announce
/// .rejoining`), then joining or leaving a place (`.joined` / `.left`), then a change of the voice panel's label (R9:
/// [`label_announcement`]), else the sound (`deafened` / `undeafened`), else the microphone (`muted` / `unmuted`).
/// `on_own_stage`: the route is the call's own stage, whose paused notice speaks there, so "Call paused." is not said.
fn call_announcement(before: &CallHeard, now: &CallHeard, on_own_stage: bool) -> Option<String> {
    // useCall.tsx :1105: a rejoin's wait (up to 30 s) is said once as it starts, so a reader knows why nothing happens.
    // A place not known yet (empty) is waited for: the wait is said once, with the place (self-view review m4).
    if let Some(place) = now.rejoining.as_ref().filter(|p| !p.is_empty())
        && before.rejoining.as_ref() != Some(place)
    {
        return Some(tf("voice.announce.rejoining", &[("where", place)]));
    }
    // While a rejoin waits the call is not left: no "You left …", whether its place is known yet or not. A call on its
    // way through `Idle` to its next channel keeps its last room ([`heard_room`]), so it is not said to be left either.
    match (&before.room, &now.room) {
        _ if now.rejoining.is_some() => {}
        (_, Some(room)) if before.room.as_ref() != Some(room) => {
            return Some(tf("voice.announce.joined", &[("where", room)]));
        }
        (Some(room), None) => return Some(tf("voice.announce.left", &[("where", room)])),
        _ => {}
    }
    if let Some(text) = label_announcement(before, now, on_own_stage) {
        return Some(text);
    }
    if before.deafened != now.deafened {
        return Some(
            t(if now.deafened {
                "voice.announce.deafened"
            } else {
                "voice.announce.undeafened"
            })
            .to_owned(),
        );
    }
    (before.muted != now.muted).then(|| {
        t(if now.muted {
            "voice.announce.muted"
        } else {
            "voice.announce.unmuted"
        })
        .to_owned()
    })
}

/// The voice panel's label change, said once (R9): "Connecting to {where}." as a join starts (a rejoin's wait has its
/// own sentence, and a place not known yet is waited for), then "Weak connection.", "Bad connection.", "Voice connected."
/// (a recovery) and "Call paused." (not on the call's own stage), each as it happens, with no rate limit (Jonas
/// 2026-12-12: "Every change"). The first `In` is "You joined {where}.", said before this; a leave says nothing here.
fn label_announcement(before: &CallHeard, now: &CallHeard, on_own_stage: bool) -> Option<String> {
    let label = now.label?;
    if label == PanelLabel::Connecting {
        let place = now.place.as_deref().filter(|p| !p.is_empty())?;
        let unsaid = before.label != Some(PanelLabel::Connecting)
            || before.place.as_deref().is_none_or(str::is_empty);
        return (now.rejoining.is_none() && before.rejoining.is_none() && unsaid)
            .then(|| tf("voice.announce.connecting", &[("where", place)]));
    }
    if before.label == Some(label) {
        return None;
    }
    let key = match label {
        PanelLabel::Connected => "voice.announce.connected",
        PanelLabel::Weak => "voice.announce.weak",
        PanelLabel::Bad => "voice.announce.bad",
        PanelLabel::Paused if on_own_stage => return None,
        PanelLabel::Paused => "voice.announce.paused",
        PanelLabel::Connecting => return None,
    };
    Some(t(key).to_owned())
}

/// The one toast a restore that left gaps raises, in `window`, when `next` is the restore's end and `prev` was not
/// (`restore.gaps`; the gaps themselves are named in the sign-in's done step, never here).
fn raise_restore_gaps_toast(
    prev: &dilla_client::state::restore::RestoreState,
    next: &dilla_client::state::restore::RestoreState,
    window: gpui::WindowId,
    cx: &mut gpui::App,
) {
    use dilla_client::state::restore::RestoreState::Done;
    if matches!(next, Done { gaps } if !gaps.is_empty()) && !matches!(prev, Done { .. }) {
        dilla_desktop_ui::components::toast::show_error_toast_in(
            Some(window),
            crate::strings::t("restore.gaps"),
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use dilla_client::state::DeviceId;
    use dilla_client::state::restore::RestoreState;

    /// A restore that ends with gaps raises `restore.gaps` once: not while it runs, not for a clean end, and not again
    /// when the same end is told again.
    #[gpui::test]
    fn gaps_raise_one_toast(cx: &mut gpui::TestAppContext) {
        let window = gpui::WindowId::from(7u64);
        let gap = RestoreState::Done {
            gaps: vec![(DeviceId([1; 16]), 3)],
        };
        let running = RestoreState::Running { done: 2, total: 5 };
        let clean = RestoreState::Done { gaps: vec![] };
        let count = |cx: &mut gpui::TestAppContext| {
            cx.update(|cx| dilla_desktop_ui::components::toast::shown_count(cx))
        };
        cx.update(|cx| {
            raise_restore_gaps_toast(&RestoreState::Idle, &running, window, cx);
            raise_restore_gaps_toast(&running, &clean, window, cx);
        });
        assert_eq!(count(cx), 0, "no gaps, no toast");
        cx.update(|cx| raise_restore_gaps_toast(&running, &gap, window, cx));
        assert_eq!(count(cx), 1);
        assert_eq!(
            cx.update(|cx| dilla_desktop_ui::components::toast::current_in(window, cx))
                .as_deref(),
            Some("Some of your history couldn’t be restored.")
        );
        cx.update(|cx| raise_restore_gaps_toast(&gap, &gap, window, cx));
        assert_eq!(count(cx), 1, "once");
    }

    /// Package 11: the call's changes are read out as the web's useCall announces them.
    #[test]
    fn the_call_announces_joining_leaving_and_its_switches() {
        let at = |room: Option<&str>, muted, deafened| CallHeard {
            room: room.map(str::to_owned),
            rejoining: None,
            muted,
            deafened,
            label: None,
            place: None,
        };
        assert_eq!(
            call_announcement(
                &at(None, false, false),
                &at(Some("lounge"), false, false),
                false
            )
            .as_deref(),
            Some("You joined lounge.")
        );
        assert_eq!(
            call_announcement(
                &at(Some("lounge"), true, false),
                &at(None, true, false),
                false
            )
            .as_deref(),
            Some("You left lounge.")
        );
        assert_eq!(
            call_announcement(
                &at(Some("a"), false, false),
                &at(Some("a"), true, false),
                false
            )
            .as_deref(),
            Some("Microphone muted.")
        );
        assert_eq!(
            call_announcement(
                &at(Some("a"), true, false),
                &at(Some("a"), true, true),
                false
            )
            .as_deref(),
            Some("Sound off.")
        );
        assert_eq!(
            call_announcement(
                &at(Some("a"), true, true),
                &at(Some("a"), false, false),
                false
            )
            .as_deref(),
            Some("Sound on.")
        );
        assert_eq!(
            call_announcement(
                &at(Some("a"), false, false),
                &at(Some("a"), false, false),
                false
            ),
            None
        );
    }

    /// useCall.tsx :1105: a rejoin that waits for this device's earlier Remove is said once, with its place filled in
    /// (Jonas 2026-11-25: the dock showed the raw sentence instead).
    #[test]
    fn a_rejoin_is_announced_once_with_its_place() {
        let at = |room: Option<&str>, rejoining: Option<&str>| CallHeard {
            room: room.map(str::to_owned),
            rejoining: rejoining.map(str::to_owned),
            muted: false,
            deafened: false,
            label: None,
            place: None,
        };
        assert_eq!(
            call_announcement(&at(None, None), &at(None, Some("lounge")), false).as_deref(),
            Some("Rejoining lounge. This can take up to 30 seconds.")
        );
        assert_eq!(
            call_announcement(&at(None, Some("lounge")), &at(None, Some("lounge")), false),
            None,
            "once"
        );
        assert_eq!(
            call_announcement(&at(None, Some("lounge")), &at(Some("lounge"), None), false)
                .as_deref(),
            Some("You joined lounge.")
        );
    }

    /// Self-view review m4: a rejoin whose place is not known yet says nothing; it is said once, with the place, when
    /// the place resolves.
    #[test]
    fn a_rejoin_is_not_announced_with_an_empty_place() {
        let at = |rejoining: Option<&str>| CallHeard {
            room: None,
            rejoining: rejoining.map(str::to_owned),
            muted: false,
            deafened: false,
            label: None,
            place: None,
        };
        assert_eq!(call_announcement(&at(None), &at(Some("")), false), None);
        let was_in = CallHeard {
            room: Some("lounge".into()),
            ..at(None)
        };
        assert_eq!(
            call_announcement(&was_in, &at(Some("")), false),
            None,
            "a rejoin is not a leave"
        );
        assert_eq!(
            call_announcement(&at(Some("")), &at(Some("lounge")), false).as_deref(),
            Some("Rejoining lounge. This can take up to 30 seconds.")
        );
        assert_eq!(
            call_announcement(&at(Some("lounge")), &at(Some("lounge")), false),
            None
        );
    }

    /// The voice panel (R9): what the shell hears of a call in "lounge" whose panel says `label` (`None`: idle).
    fn heard(label: Option<PanelLabel>) -> CallHeard {
        let in_ = matches!(
            label,
            Some(PanelLabel::Connected | PanelLabel::Weak | PanelLabel::Bad | PanelLabel::Paused)
        );
        CallHeard {
            room: in_.then(|| "lounge".to_owned()),
            rejoining: None,
            muted: false,
            deafened: false,
            label,
            place: label.map(|_| "lounge".to_owned()),
        }
    }

    #[test]
    fn a_join_says_connecting_then_joined() {
        let idle = heard(None);
        let joining = heard(Some(PanelLabel::Connecting));
        let joined = heard(Some(PanelLabel::Connected));
        assert_eq!(
            call_announcement(&idle, &joining, false).as_deref(),
            Some("Connecting to lounge.")
        );
        assert_eq!(call_announcement(&joining, &joining, false), None, "once");
        assert_eq!(
            call_announcement(&joining, &joined, false).as_deref(),
            Some("You joined lounge."),
            "the first In keeps today's sentence and adds nothing"
        );
        // A join whose place is not known yet waits for it, then says it once.
        let unnamed = CallHeard {
            place: Some(String::new()),
            ..joining.clone()
        };
        assert_eq!(call_announcement(&idle, &unnamed, false), None);
        assert_eq!(
            call_announcement(&unnamed, &joining, false).as_deref(),
            Some("Connecting to lounge.")
        );
    }

    #[test]
    fn a_drop_to_weak_is_said_once_and_the_ping_never_is() {
        let ok = heard(Some(PanelLabel::Connected));
        let weak = heard(Some(PanelLabel::Weak));
        assert_eq!(
            call_announcement(&ok, &weak, false).as_deref(),
            Some("Weak connection.")
        );
        // A ping change on the same label is the same heard state: nothing is said.
        assert_eq!(call_announcement(&weak, &weak, false), None);
    }

    /// Jonas 2026-12-12: "Every change", with no rate limit.
    #[test]
    fn every_quality_change_is_said() {
        let steps = [
            PanelLabel::Connected,
            PanelLabel::Weak,
            PanelLabel::Connected,
            PanelLabel::Bad,
            PanelLabel::Connected,
        ]
        .map(|l| heard(Some(l)));
        let said: Vec<_> = steps
            .windows(2)
            .map(|w| call_announcement(&w[0], &w[1], false))
            .collect();
        assert_eq!(
            said,
            [
                Some("Weak connection.".to_owned()),
                Some("Voice connected.".to_owned()),
                Some("Bad connection.".to_owned()),
                Some("Voice connected.".to_owned()),
            ]
        );
        // A weak link that goes bad says so too.
        assert_eq!(
            call_announcement(
                &heard(Some(PanelLabel::Weak)),
                &heard(Some(PanelLabel::Bad)),
                false
            )
            .as_deref(),
            Some("Bad connection.")
        );
    }

    /// Jonas 2026-12-12 ("say it once"): the stage's paused notice speaks on the call's own stage.
    #[test]
    fn call_paused_is_not_said_on_the_call_s_own_stage() {
        let ok = heard(Some(PanelLabel::Connected));
        let paused = heard(Some(PanelLabel::Paused));
        assert_eq!(call_announcement(&ok, &paused, true), None);
        assert_eq!(
            call_announcement(&ok, &paused, false).as_deref(),
            Some("Call paused.")
        );
        // Every other sentence is said on the stage too.
        assert_eq!(
            call_announcement(&paused, &ok, true).as_deref(),
            Some("Voice connected.")
        );
        assert_eq!(
            call_announcement(&ok, &heard(Some(PanelLabel::Weak)), true).as_deref(),
            Some("Weak connection.")
        );
        // A switch that changes with the pause is still said there.
        let muted = CallHeard {
            muted: true,
            ..paused.clone()
        };
        assert_eq!(
            call_announcement(&ok, &muted, true).as_deref(),
            Some("Microphone muted.")
        );
    }

    /// What the shell hears for `call` after `before`, with `in_room` as `voice::in_room` reads it, the rest as
    /// [`heard`] with `label`.
    fn heard_after(
        before: &CallHeard,
        call: &dilla_client::state::voice::OwnCall,
        in_room: Option<&str>,
        label: Option<PanelLabel>,
    ) -> CallHeard {
        CallHeard {
            room: heard_room(in_room.map(str::to_owned), call, Some(before)),
            ..heard(label)
        }
    }

    fn own_call(
        phase: dilla_client::calls::CallPhase,
        next: bool,
    ) -> dilla_client::state::voice::OwnCall {
        dilla_client::state::voice::OwnCall {
            phase,
            next: next.then_some(dilla_client::state::ChannelId([9; 16])),
            ..Default::default()
        }
    }

    /// Controller ruling (Task 5): a move or rejoin through `Idle` (the next channel set) keeps the panel up, so "You
    /// left …" is not said on the way; the wait's own sentence follows as before.
    #[test]
    fn a_rejoin_through_idle_does_not_say_you_left() {
        use dilla_client::calls::CallPhase;
        let ok = heard(Some(PanelLabel::Connected));
        let between = heard_after(&ok, &own_call(CallPhase::Idle, true), None, None);
        assert_eq!(between.room.as_deref(), Some("lounge"), "the room is kept");
        assert_eq!(call_announcement(&ok, &between, false), None);
        let waiting = CallHeard {
            rejoining: Some("lounge".to_owned()),
            ..heard_after(
                &between,
                &own_call(CallPhase::WaitingForRemove, false),
                None,
                Some(PanelLabel::Connecting),
            )
        };
        assert_eq!(
            call_announcement(&between, &waiting, false).as_deref(),
            Some("Rejoining lounge. This can take up to 30 seconds.")
        );
        // A move lands in another room: it is joined, nothing said to be left.
        let mut landed = heard_after(
            &between,
            &own_call(CallPhase::In, false),
            Some("upstairs"),
            Some(PanelLabel::Connected),
        );
        landed.place = Some("upstairs".to_owned());
        assert_eq!(
            call_announcement(&between, &landed, false).as_deref(),
            Some("You joined upstairs.")
        );
    }

    /// Review I1: a rejoin that gives up (from `Idle` with the next channel set to plain `Idle`) is said to be left: a
    /// screen-reader user hears that the call ended.
    #[test]
    fn a_rejoin_that_gives_up_says_you_left() {
        use dilla_client::calls::CallPhase;
        let ok = heard(Some(PanelLabel::Connected));
        let between = heard_after(&ok, &own_call(CallPhase::Idle, true), None, None);
        assert_eq!(call_announcement(&ok, &between, false), None);
        let idle = heard_after(&between, &own_call(CallPhase::Idle, false), None, None);
        assert_eq!(idle.room, None);
        assert_eq!(
            call_announcement(&between, &idle, false).as_deref(),
            Some("You left lounge.")
        );
        // A plain leave from In says it at once.
        let left = heard_after(&ok, &own_call(CallPhase::Idle, false), None, None);
        assert_eq!(
            call_announcement(&ok, &left, false).as_deref(),
            Some("You left lounge.")
        );
    }

    #[test]
    fn a_rejoin_says_rejoining_not_connecting() {
        let ok = heard(Some(PanelLabel::Connected));
        let waiting = CallHeard {
            room: None,
            rejoining: Some("lounge".to_owned()),
            ..heard(Some(PanelLabel::Connecting))
        };
        assert_eq!(
            call_announcement(&ok, &waiting, false).as_deref(),
            Some("Rejoining lounge. This can take up to 30 seconds.")
        );
        // Through `Idle` (a move's `next`) as well.
        assert_eq!(
            call_announcement(&heard(None), &waiting, false).as_deref(),
            Some("Rejoining lounge. This can take up to 30 seconds.")
        );
        // A wait whose place is not known yet says nothing, not "Connecting".
        let unnamed = CallHeard {
            rejoining: Some(String::new()),
            place: Some(String::new()),
            ..waiting.clone()
        };
        assert_eq!(call_announcement(&heard(None), &unnamed, false), None);
        // The wait ends in a join, then the link reads: no "Connecting" on the way.
        let joining = heard(Some(PanelLabel::Connecting));
        assert_eq!(call_announcement(&waiting, &joining, false), None);
        assert_eq!(
            call_announcement(&joining, &ok, false).as_deref(),
            Some("You joined lounge.")
        );
    }

    #[test]
    fn paused_is_said() {
        assert_eq!(
            call_announcement(
                &heard(Some(PanelLabel::Weak)),
                &heard(Some(PanelLabel::Paused)),
                false
            )
            .as_deref(),
            Some("Call paused.")
        );
        // A leave while paused is a leave.
        assert_eq!(
            call_announcement(&heard(Some(PanelLabel::Paused)), &heard(None), false).as_deref(),
            Some("You left lounge.")
        );
        // A join given up while connecting says nothing new.
        assert_eq!(
            call_announcement(&heard(Some(PanelLabel::Connecting)), &heard(None), false),
            None
        );
    }

    use super::*;

    /// Review m2: focus inside an open action menu (the channel list head's ⌄, a toolbar's ⋯) refuses Ctrl+K, as the web's
    /// guard refuses it over any open menu.
    #[test]
    fn the_palette_is_refused_over_an_open_menu() {
        let menu =
            gpui::KeyContext::parse(dilla_desktop_ui::components::dialog::MENU_CONTEXT).unwrap();
        let plain = gpui::KeyContext::parse(keys::CONTEXT).unwrap();
        assert!(palette_refused(false, &[plain.clone(), menu]));
        assert!(!palette_refused(false, &[plain]));
    }

    #[test]
    fn a_drag_moves_the_sidebar_with_the_pointer_and_the_aside_against_it() {
        let side = Drag {
            pane: Pane::Sidebar,
            start_x: 300.0,
            start_width: 244.0,
        };
        assert_eq!(dragged_width(side, 380.0), 324.0);
        let aside = Drag {
            pane: Pane::Aside,
            start_x: 900.0,
            start_width: 232.0,
        };
        assert_eq!(
            dragged_width(aside, 860.0),
            272.0,
            "moving left widens the aside"
        );
    }

    use dilla_client::state::{ChannelGroupState, Community, UserId};
    use gpui::VisualContext as _;

    fn channel(n: u8, name: &str, position: u32) -> Channel {
        Channel {
            id: ChannelId([n; 16]),
            community_id: CommunityId([1; 16]),
            kind: 0,
            mode: 0,
            name: name.to_owned(),
            topic: String::new(),
            parent_id: None,
            position,
            slowmode: 0,
            text_group_id: None,
            group: ChannelGroupState::Active,
            private: false,
        }
    }

    fn world() -> Arc<AppState> {
        let mut s = AppState::default();
        s.communities.push(Community {
            id: CommunityId([1; 16]),
            name: "Midgard".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        s.channels = vec![channel(2, "general", 0), channel(3, "random", 1)];
        Arc::new(s)
    }

    fn scratch(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("dilla-shell-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// e2e/web/panes.spec.ts `the sidebar splitter drags and takes keys, the width survives a reload`: a width the splitter
    /// sets is kept in the instance's prefs, a new shell on them shows it again, and Enter forgets it.
    #[gpui::test]
    fn sidebar_splitter_drags_takes_keys_and_persists(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let dir = scratch("panes");
        let prefs = Prefs::instance(&dir);
        let state = world();
        let make = |prefs: Prefs, cx: &mut gpui::TestAppContext| {
            let state = state.clone();
            cx.add_window_view(move |window, cx| {
                ShellView::new(
                    state,
                    None,
                    None,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
                .with_prefs(prefs)
            })
            .0
        };
        let shell = make(prefs.clone(), cx);
        let vcx = &mut gpui::VisualTestContext::from_window(cx.windows()[0], cx);
        // A drag of +80 px, as the pointer's travel gives it, lands 80 wider and is kept.
        let drag = Drag {
            pane: Pane::Sidebar,
            start_x: 300.0,
            start_width: 244.0,
        };
        shell.update(vcx, |s, cx| {
            s.set_pane(Pane::Sidebar, Some(dragged_width(drag, 380.0)), 1280.0, cx);
            s.commit_widths();
            assert_eq!(s.panes(1280.0, true).sidebar, 324.0);
        });
        assert_eq!(LayoutPrefs::read(&prefs).sidebar, Some(324.0));
        // A new shell on the same preferences (the reload) shows it.
        let again = make(Prefs::instance(&dir), cx);
        let vcx = &mut gpui::VisualTestContext::from_window(cx.windows()[1], cx);
        again.update(vcx, |s, cx| {
            assert_eq!(s.panes(1280.0, true).sidebar, 324.0);
            // Keys: Enter resets to 244, ArrowRight twice is two rem, Home the minimum, End the maximum.
            s.on_splitter_key(Pane::Sidebar, SplitterKey::Reset, 1280.0, cx);
            assert_eq!(s.panes(1280.0, true).sidebar, 244.0);
            let sidebar = |s: &ShellView| s.panes(1280.0, true).sidebar;
            for _ in 0..2 {
                let now = sidebar(s);
                s.on_splitter_key(Pane::Sidebar, SplitterKey::To(now + 16.0), 1280.0, cx);
            }
            assert_eq!(sidebar(s), 276.0);
            s.on_splitter_key(Pane::Sidebar, SplitterKey::To(0.0), 1280.0, cx);
            assert_eq!(sidebar(s), 192.0, "Home: the 12rem minimum");
            s.on_splitter_key(Pane::Sidebar, SplitterKey::To(9999.0), 1280.0, cx);
            assert_eq!(sidebar(s), 384.0, "End: the 24rem maximum");
            s.on_splitter_key(Pane::Sidebar, SplitterKey::Reset, 1280.0, cx);
        });
        assert_eq!(LayoutPrefs::read(&Prefs::instance(&dir)).sidebar, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Review I-F1: a ready account whose server list has not been read yet is not "in no server": the shell selects
    /// no home and draws no empty view until the list lands (Shell.tsx `communities !== undefined`). Once it is read
    /// and empty, home is shown.
    #[gpui::test]
    fn the_no_server_view_waits_for_the_server_list(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let mut s = AppState::default();
        s.account.phase = dilla_client::state::AccountPhase::Ready;
        let unread = Arc::new(s.clone());
        s.communities_loaded = true;
        let read = Arc::new(s);
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                unread,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        vcx.run_until_parked();
        shell.read_with(vcx, |s, _| {
            assert!(!s.in_no_server(), "not read yet");
            assert!(!s.home_shown(), "no home before the list is read");
        });
        shell.update(vcx, |s, cx| s.set_state(read, cx));
        vcx.run_until_parked();
        shell.read_with(vcx, |s, _| {
            assert!(s.in_no_server());
            assert!(s.home_shown());
        });
    }

    /// A running client's first state has no servers yet: once the list lands and the shell opens the first text
    /// channel, that channel is the route, so the member list (open by default) is drawn and the Members toggle closes
    /// it.
    #[gpui::test]
    fn the_first_channel_opened_after_the_server_list_lands_is_the_route(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::install);
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                Arc::new(AppState::default()),
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        vcx.run_until_parked();
        shell.update(vcx, |s, cx| s.set_state(world(), cx));
        vcx.run_until_parked();
        let at = Route::Channel {
            community: CommunityId([1; 16]),
            channel: Some(ChannelId([2; 16])),
        };
        shell.read_with(vcx, |s, _| {
            assert_eq!(
                s.channel,
                Some(ChannelId([2; 16])),
                "the server opens on its first channel"
            );
            assert_eq!(s.route(), &at, "the settled channel is the route, not Root");
        });
        let drawn = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| {
                window.refresh();
                let route = shell.read(cx).route().clone();
                crate::slots::aside(&route, window, cx).is_some()
            })
        };
        vcx.run_until_parked();
        assert!(drawn(vcx), "the member list is open by default");
        vcx.update(|window, cx| {
            crate::screens::members::toggle_pane(window.window_handle().window_id(), cx);
        });
        assert!(!drawn(vcx), "Members closes it");
        shell.read_with(vcx, |s, _| {
            assert!(
                !s.history.can_back(),
                "no empty Root entry behind the startup channel"
            );
        });
    }

    /// Two servers: Midgard (channels 2, 3) and Asgard (channel 4).
    fn two_servers() -> Arc<AppState> {
        let mut s = (*world()).clone();
        s.communities.push(Community {
            id: CommunityId([5; 16]),
            name: "Asgard".into(),
            owner: UserId([9; 16]),
            policy_version: 0,
        });
        let mut hall = channel(4, "hall", 0);
        hall.community_id = CommunityId([5; 16]);
        s.channels.push(hall);
        Arc::new(s)
    }

    fn two_server_shell(
        cx: &mut gpui::TestAppContext,
    ) -> (gpui::Entity<ShellView>, &mut gpui::VisualTestContext) {
        cx.update(crate::install);
        let state = two_servers();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        vcx.run_until_parked();
        (shell, vcx)
    }

    /// Picking another server is the person's navigation: the entry they came from stays in the history, so Back
    /// returns to the channel they were on (the settle must not overwrite it).
    #[gpui::test]
    fn picking_another_server_keeps_the_origin_for_back(cx: &mut gpui::TestAppContext) {
        let (shell, vcx) = two_server_shell(cx);
        shell.update(vcx, |s, cx| {
            s.select(ChannelId([3; 16]), cx);
            s.pick_community(CommunityId([5; 16]), cx);
            assert_eq!(s.channel, Some(ChannelId([4; 16])));
            let back = s.back(cx);
            assert_eq!(
                back,
                Some(Route::Channel {
                    community: CommunityId([1; 16]),
                    channel: Some(ChannelId([3; 16])),
                })
            );
        });
    }

    /// A search hit in another server navigates like a click: Back returns to where the search started.
    #[gpui::test]
    fn a_search_hit_in_another_server_keeps_the_origin_for_back(cx: &mut gpui::TestAppContext) {
        let (shell, vcx) = two_server_shell(cx);
        shell.update(vcx, |s, cx| {
            let outcome = s.open_search_result(
                Navigate::Channel {
                    community: CommunityId([5; 16]),
                    channel: ChannelId([4; 16]),
                },
                None,
                cx,
            );
            assert!(matches!(outcome, NavOutcome::Done));
            assert_eq!(s.channel, Some(ChannelId([4; 16])));
            let back = s.back(cx);
            assert_eq!(
                back,
                Some(Route::Channel {
                    community: CommunityId([1; 16]),
                    channel: Some(ChannelId([2; 16])),
                })
            );
        });
    }

    fn mention(
        channel: u8,
        community: Option<u8>,
        root: Option<u8>,
    ) -> dilla_client::state::MentionRow {
        dilla_client::state::MentionRow {
            channel: ChannelId([channel; 16]),
            community: community.map(|c| CommunityId([c; 16])),
            seq: 3,
            msg_id: dilla_client::state::MessageId([9; 16]),
            thread_root: root.map(|r| dilla_client::state::MessageId([r; 16])),
            sender: dilla_client::state::UserId([7; 16]),
            ts: 3,
            unread: true,
            why: Default::default(),
            excerpt: "hi".into(),
            holds: None,
        }
    }

    /// The `@` tile opens the inbox: no conversation is open under it, and no server is the selected one.
    #[gpui::test]
    fn the_inbox_is_a_route_with_no_conversation_under_it(cx: &mut gpui::TestAppContext) {
        let (shell, vcx) = two_server_shell(cx);
        shell.update(vcx, |s, cx| {
            s.select(ChannelId([3; 16]), cx);
            s.navigate(Route::Activity, cx);
            assert!(s.activity_view && s.channel.is_none() && !s.dm_view);
        });
        vcx.run_until_parked();
        shell.update(vcx, |s, cx| {
            assert!(
                s.channel.is_none(),
                "the state settle opens no channel under it"
            );
            assert_eq!(
                s.back(cx).map(|r| matches!(r, Route::Channel { .. })),
                Some(true)
            );
            assert!(!s.activity_view && s.channel == Some(ChannelId([3; 16])));
        });
    }

    #[gpui::test]
    fn opening_a_channel_mention_routes_and_jumps(cx: &mut gpui::TestAppContext) {
        let (shell, vcx) = two_server_shell(cx);
        shell.update(vcx, |s, cx| {
            s.navigate(Route::Activity, cx);
            // A mention in the other server's #4: its channel opens through the search path (which scrolls to the message
            // once the log holds it; a fixture has no client to load it).
            let outcome = s.open_mention(&mention(4, Some(5), None), None, cx);
            assert!(matches!(outcome, NavOutcome::Done));
            assert!(!s.activity_view);
            assert_eq!(s.channel, Some(ChannelId([4; 16])));
            assert_eq!(
                s.route(),
                &Route::Channel {
                    community: CommunityId([5; 16]),
                    channel: Some(ChannelId([4; 16])),
                }
            );
        });
    }

    #[gpui::test]
    fn opening_a_thread_mention_opens_its_thread(cx: &mut gpui::TestAppContext) {
        let (shell, vcx) = two_server_shell(cx);
        shell.update(vcx, |s, cx| {
            s.navigate(Route::Activity, cx);
            let outcome = s.open_mention(&mention(4, Some(5), Some(8)), None, cx);
            assert!(matches!(outcome, NavOutcome::Done));
            assert_eq!(s.channel, Some(ChannelId([4; 16])));
            assert!(crate::screens::threads::is_open(
                &s.slot_cx(),
                s.window_id,
                cx
            ));
        });
    }

    /// A Host result of the search leads nowhere once the account does not run the host: it may still have been listed.
    #[gpui::test]
    fn a_host_result_leads_nowhere_once_the_right_went(cx: &mut gpui::TestAppContext) {
        let (shell, vcx) = two_server_shell(cx);
        shell.update(vcx, |s, cx| {
            let before = s.route().clone();
            let outcome = s.open_search_result(
                Navigate::HostSettings(crate::router::HostSection::Reports),
                None,
                cx,
            );
            assert!(matches!(outcome, NavOutcome::Gone));
            assert_eq!(*s.route(), before);
        });
    }

    /// `/dm` with no server draws the no-server state, not an empty column: the shell's main column asks the no-server
    /// view before the empty `/dm` one (Shell.tsx:1165), and with a server the DM home is empty.
    #[gpui::test]
    fn dm_home_without_a_server_is_the_no_server_state(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let mut s = AppState::default();
        s.account.phase = dilla_client::state::AccountPhase::Ready;
        s.communities_loaded = true;
        let state = Arc::new(s);
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        shell.update(vcx, |s, cx| s.navigate(Route::Dms, cx));
        vcx.run_until_parked();
        shell.read_with(vcx, |s, _| {
            assert!(s.dm_view && s.in_no_server());
            assert!(
                no_server(&s.state),
                "the no-server state is what is asked first"
            );
        });
        assert!(dm_home_is_empty(true, false));
        assert!(!dm_home_is_empty(true, true));
        assert!(!dm_home_is_empty(false, false));
    }

    /// Task 9: `/dm` with no conversation open says what to do ("Pick a conversation or start one") and offers the new
    /// message button, instead of an empty column.
    #[gpui::test]
    fn the_dm_home_says_what_to_do(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let mut owned = (*world()).clone();
        owned.communities_loaded = true;
        let state = Arc::new(owned);
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        shell.update(vcx, |s, cx| s.navigate(Route::Dms, cx));
        vcx.run_until_parked();
        shell.read_with(vcx, |s, _| assert!(s.dm_view && !no_server(&s.state)));
        assert!(vcx.debug_bounds("dms-empty").is_some(), "the empty state");
        assert!(vcx.debug_bounds("dms-empty-new").is_some(), "its button");
        assert_eq!(t("home.empty.title"), "Pick a conversation or start one");
        assert_eq!(t("shell.dms.new"), "Message someone");
    }

    /// Integration 3, step 1: Ctrl+, in the shell asks the app for the user settings host (`OpenSettings`).
    #[gpui::test]
    fn ctrl_comma_asks_for_the_settings_host(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = asked.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&shell, move |_, e: &OpenSettings, _| {
                log.borrow_mut().push(e.0.clone())
            })
            .detach();
        });
        let focus = shell.update(vcx, |s, _| s.focus.clone());
        vcx.update(|window, cx| focus.focus(window, cx));
        vcx.run_until_parked();
        vcx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-,"
        } else {
            "ctrl-,"
        });
        vcx.run_until_parked();
        assert_eq!(*asked.borrow(), vec![Route::Settings(None)]);
    }

    /// Integration-1 follow-up 6 (the web's M-01 guard): Ctrl+K opens the palette over the shell, but not over the
    /// channel menu (or another modal overlay) nor while focus is in a dialog or the settings frame (the ui crate's
    /// overlay key context); a non-modal surface (the ring banner) never blocks it.
    #[gpui::test]
    fn ctrl_k_is_refused_only_under_a_modal(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let open = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, cx| search::inspect(window, cx).is_some_and(|p| p.open))
        };
        let focus = shell.update(vcx, |s, _| s.focus.clone());
        vcx.update(|window, cx| focus.focus(window, cx));
        vcx.run_until_parked();
        // The channel menu is open: Ctrl+K is refused.
        shell.update(vcx, |s, cx| {
            s.open_menu(ChannelId([3; 16]), Point::default(), cx)
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| focus.focus(window, cx));
        vcx.simulate_keystrokes("ctrl-k");
        vcx.run_until_parked();
        assert!(!open(vcx), "no palette over the channel menu");
        shell.update(vcx, |s, cx| {
            s.menu = None;
            cx.notify();
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| focus.focus(window, cx));
        vcx.simulate_keystrokes("ctrl-k");
        vcx.run_until_parked();
        assert!(open(vcx), "Ctrl+K opens the palette over the bare shell");
        // Focus in a dialog or the settings frame (their panels carry the overlay key context) refuses it.
        let dialog =
            gpui::KeyContext::parse(dilla_desktop_ui::components::dialog::OVERLAY_CONTEXT).unwrap();
        let plain = gpui::KeyContext::parse(keys::CONTEXT).unwrap();
        assert!(palette_refused(false, &[plain.clone(), dialog]));
        assert!(palette_refused(true, std::slice::from_ref(&plain)));
        assert!(!palette_refused(false, &[plain]));
    }

    /// Ctrl+F (Cmd+F on macOS) from the composer opens the palette on the open channel: the text field's own binding of the
    /// chord passes it on. It is refused where Ctrl+K is.
    #[gpui::test]
    fn the_channel_search_chord_works_from_the_composer_and_not_under_a_modal(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let chord = if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        };
        let press = |vcx: &mut gpui::VisualTestContext| {
            vcx.simulate_keystrokes(chord);
            vcx.run_until_parked();
            vcx.update(|window, cx| {
                search::inspect(window, cx)
                    .filter(|p| p.open)
                    .map(|p| p.typed)
            })
        };
        shell.update(vcx, |s, cx| s.select(ChannelId([2; 16]), cx));
        vcx.run_until_parked();
        let focus = shell.update(vcx, |s, _| s.focus.clone());
        shell.update(vcx, |s, cx| {
            s.open_menu(ChannelId([2; 16]), Point::default(), cx)
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| focus.focus(window, cx));
        assert_eq!(press(vcx), None, "no palette over the channel menu");
        shell.update(vcx, |s, cx| {
            s.menu = None;
            cx.notify();
        });
        vcx.run_until_parked();
        let field = shell.read_with(vcx, |s, cx| {
            gpui::Focusable::focus_handle(s.composer.read(cx), cx)
        });
        vcx.update(|window, cx| field.focus(window, cx));
        vcx.run_until_parked();
        assert!(vcx.update(|window, _| field.is_focused(window)));
        assert_eq!(press(vcx).as_deref(), Some("in:#general "));
    }

    /// A folded category and a muted channel are kept per device, in the layout preferences.
    #[gpui::test]
    fn folds_and_mutes_persist(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let dir = scratch("folds");
        let state = world();
        let (shell, vcx) = cx.add_window_view({
            let (state, prefs) = (state.clone(), Prefs::instance(&dir));
            move |window, cx| {
                ShellView::new(
                    state,
                    None,
                    None,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
                .with_prefs(prefs)
            }
        });
        shell.update_in(vcx, |s, window, cx| {
            s.toggle_category(ChannelId([4; 16]), cx);
            s.choose(ChannelId([3; 16]), "mute", window, cx);
            assert!(s.channel_muted(ChannelId([3; 16])));
        });
        let prefs = Prefs::instance(&dir);
        assert_eq!(
            LayoutPrefs::ids(&prefs, LayoutPrefs::COLLAPSED),
            [ChannelId([4; 16]).hex()]
        );
        // The mute is the notify area's account setting (Task 22), not a layout key.
        assert!(prefs.get::<Vec<String>>("layout.mutedChannels").is_none());
        assert!(notify::is_muted(&prefs, ChannelId([3; 16]), None));
        shell.update_in(vcx, |s, window, cx| {
            s.choose(ChannelId([3; 16]), "mute", window, cx);
            s.toggle_category(ChannelId([4; 16]), cx);
        });
        let prefs = Prefs::instance(&dir);
        assert!(!notify::is_muted(&prefs, ChannelId([3; 16]), None));
        assert!(LayoutPrefs::ids(&prefs, LayoutPrefs::COLLAPSED).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A channel's row menu is three groups (Task 9): Mark as read and Mute, the four notify modes, then Pinned messages,
    /// Edit channel for managers and Copy link (Decision D6); a mode writes the channel's own key and `default` deletes
    /// it; a DM's menu has the modes and no edit.
    #[gpui::test]
    fn the_row_menu_sets_the_channel_notify_mode_and_offers_edit_to_managers(
        cx: &mut gpui::TestAppContext,
    ) {
        cx.update(crate::install);
        let dir = scratch("row-menu");
        let ch = ChannelId([3; 16]);
        let dm = ChannelId([9; 16]);
        let mut owned = (*world()).clone();
        owned.account.user_id = Some(UserId([9; 16]));
        owned.dms.list = Some(vec![dilla_client::state::dms::DmSummary {
            id: dm,
            kind: dilla_client::state::dms::DM_KIND_PAIR,
            members: Vec::new(),
            deleted: Vec::new(),
            group: ChannelGroupState::None,
        }]);
        let owned = Arc::new(owned);
        let (shell, vcx) = cx.add_window_view({
            let (state, prefs) = (owned.clone(), Prefs::instance(&dir));
            move |window, cx| {
                ShellView::new(
                    state,
                    None,
                    None,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
                .with_prefs(prefs)
            }
        });
        let ids = |s: &ShellView, c| -> Vec<String> {
            s.menu_items(c).iter().map(|i| i.id.to_string()).collect()
        };
        let modes = ["mode:default", "mode:all", "mode:mentions", "mode:nothing"];
        // A DM's menu keeps its own order: the call, pins, Mute, then the modes.
        let with = |head: &[&str], tail: &[&str]| -> Vec<String> {
            head.iter()
                .chain(modes.iter())
                .chain(tail.iter())
                .map(|i| (*i).to_owned())
                .collect()
        };
        shell.update_in(vcx, |s, window, cx| {
            assert_eq!(
                ids(s, ch),
                [
                    ["read", "mute"].as_slice(),
                    &modes,
                    &["pins", "edit", "link"]
                ]
                .concat()
            );
            assert_eq!(
                s.menu_items(ch)[0].label.as_ref(),
                t("shell.channels.markRead")
            );
            assert_eq!(t("shell.channels.markRead"), "Mark as read");
            assert_eq!(s.menu_items(ch)[2].checked, Some(true));
            s.choose(ch, "mode:mentions", window, cx);
            let prefs = Prefs::instance(&dir);
            assert_eq!(
                prefs
                    .get::<String>(&notify::key_channel_mode(ch))
                    .as_deref(),
                Some("mentions")
            );
            assert_eq!(s.menu_items(ch)[4].checked, Some(true));
            s.choose(ch, "mode:default", window, cx);
            let prefs = Prefs::instance(&dir);
            assert!(prefs.get::<String>(&notify::key_channel_mode(ch)).is_none());
            assert_eq!(s.menu_items(ch)[2].checked, Some(true));
            // A DM: the call to start (none while in it), pins, Mute and the modes; no edit, no Mark as read, no link.
            assert_eq!(ids(s, dm), with(&["call", "pins", "mute"], &[]));
        });
        // A viewer who is no owner and whose access has not been read: no Edit channel.
        let mut member = (*owned).clone();
        member.account.user_id = Some(UserId([5; 16]));
        let member = Arc::new(member);
        shell.update_in(vcx, |s, _, cx| {
            s.set_state(member.clone(), cx);
            assert_eq!(
                ids(s, ch),
                [["read", "mute"].as_slice(), &modes, &["pins", "link"]].concat()
            );
        });
        // The same viewer once the access read says they manage channels.
        let mut manager = (*member).clone();
        manager.roles.access.insert(
            CommunityId([1; 16]),
            dilla_client::state::roles::CommunityAccess {
                loaded: true,
                manage_channels: true,
                ..Default::default()
            },
        );
        shell.update_in(vcx, |s, _, cx| {
            s.set_state(Arc::new(manager), cx);
            assert_eq!(
                ids(s, ch),
                [
                    ["read", "mute"].as_slice(),
                    &modes,
                    &["pins", "edit", "link"]
                ]
                .concat()
            );
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Task 9: the channel row's menu breaks into three groups: a rule after Mute (index 1) and one after the last notify
    /// mode, and nowhere else.
    #[gpui::test]
    fn the_row_menu_has_three_groups(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let ch = ChannelId([3; 16]);
        let (shell, vcx) = cx.add_window_view({
            let state = world();
            move |window, cx| {
                ShellView::new(
                    state,
                    None,
                    None,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
            }
        });
        shell.update(vcx, |s, _| {
            let items = s.menu_items(ch);
            let breaks: Vec<usize> = items
                .iter()
                .enumerate()
                .filter(|(_, i)| i.sep)
                .map(|(n, _)| n)
                .collect();
            // Mark as read, Mute | four modes | Pinned messages, Copy link.
            assert_eq!(breaks, [2, 6], "a rule opens the modes and the last group");
            assert_eq!(items[1].id.as_ref(), "mute");
            assert_eq!(items[5].id.as_ref(), "mode:nothing");
            assert_eq!(items[6].label.as_ref(), "Pinned messages");
        });
    }

    /// Live bug (2026-12-05): a voice row's menu has the channel's actions: Join call, or Leave call then the call code;
    /// a rule; Edit channel for a manager and Copy link. No Mute or notify modes (a voice channel has no notifications).
    /// The AFK row has no join: Edit channel for a manager and Copy link. Choosing Edit opens the text row's dialog.
    #[gpui::test]
    fn a_voice_row_menu_has_the_channels_actions(cx: &mut gpui::TestAppContext) {
        use dilla_client::calls::CallPhase;
        use dilla_client::state::ring::{BlockWhen, CallBlock};
        cx.update(crate::install);
        let (voice, afk) = (ChannelId([6; 16]), ChannelId([7; 16]));
        let mut world = (*world()).clone();
        for (n, name) in [(6, "lobby"), (7, "AFK")] {
            world.channels.push(Channel {
                kind: 1,
                ..channel(n, name, 5)
            });
        }
        let mut manager = world.clone();
        manager.account.user_id = Some(UserId([9; 16]));
        let (shell, vcx) = cx.add_window_view({
            let state = Arc::new(world.clone());
            move |window, cx| {
                ShellView::new(
                    state,
                    None,
                    None,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
            }
        });
        let ids = |s: &ShellView, c| -> Vec<String> {
            s.menu_items(c).iter().map(|i| i.id.to_string()).collect()
        };
        let rules = |s: &ShellView, c| -> Vec<usize> {
            let items = s.menu_items(c);
            (0..items.len()).filter(|n| items[*n].sep).collect()
        };
        shell.update_in(vcx, |s, window, cx| {
            // A member outside the call: join, a rule, the link; no edit.
            assert_eq!(ids(s, voice), ["join", "link"]);
            assert_eq!(rules(s, voice), [1]);
            s.open_menu(voice, Point::default(), cx);
            assert!(s.menu.is_some(), "a voice row opens its menu");
            s.menu = None;

            // A manager outside the call: join | edit, link; no mute or modes.
            s.set_state(Arc::new(manager.clone()), cx);
            assert_eq!(ids(s, voice), ["join", "edit", "link"]);
            assert_eq!(rules(s, voice), [1], "a rule before edit");
            assert_eq!(s.menu_items(voice)[0].label.as_ref(), t("call.join"));

            // A join the ring area holds is not offered.
            let mut held = manager.clone();
            held.ring.blocked = Some(CallBlock {
                channel: voice,
                code: "E_UMK_CHANGED".into(),
                changed_user: None,
                when: BlockWhen::BeforeJoin,
            });
            s.set_state(Arc::new(held), cx);
            assert_eq!(ids(s, voice), ["edit", "link"]);
            assert!(rules(s, voice).is_empty());

            // Inside the call: Leave call and the code first.
            let mut joined = manager.clone();
            joined.voice.call.channel = Some(voice);
            joined.voice.call.phase = CallPhase::In;
            joined.voice.call.code = Some("0".repeat(30));
            s.set_state(Arc::new(joined), cx);
            assert_eq!(ids(s, voice), ["leave", "code", "edit", "link"]);
            assert_eq!(rules(s, voice), [2]);
            s.choose(voice, "code", window, cx);
            assert_eq!(s.code_for, Some(voice));

            // The AFK row: no join; Edit channel for a manager, the link for a member.
            s.set_state(Arc::new(manager.clone()), cx);
            assert_eq!(ids(s, afk), ["edit", "link"]);
            assert!(rules(s, afk).is_empty());
            s.choose(afk, "edit", window, cx);
            assert!(s.channel_edit.is_some(), "Edit opens the channel dialog");
            s.set_state(Arc::new(world.clone()), cx);
            assert_eq!(ids(s, afk), ["link"]);
        });
    }

    /// A DM route (13) shows the DM list and the DM: a new state keeps it (a DM is no server channel), and a server route
    /// leaves it.
    #[gpui::test]
    fn a_dm_route_keeps_its_dm_until_a_server_is_picked(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let dm = ChannelId([9; 16]);
        let mut with_dm = (*world()).clone();
        with_dm.dms.list = Some(vec![dilla_client::state::dms::DmSummary {
            id: dm,
            kind: dilla_client::state::dms::DM_KIND_PAIR,
            members: Vec::new(),
            deleted: Vec::new(),
            group: ChannelGroupState::None,
        }]);
        let state = Arc::new(with_dm);
        let (shell, vcx) = cx.add_window_view({
            let state = state.clone();
            move |window, cx| {
                ShellView::new(
                    state,
                    None,
                    None,
                    Clock::Fixed { now: 0, utc: true },
                    window,
                    cx,
                )
            }
        });
        shell.update(vcx, |s, cx| {
            s.navigate(Route::Dm(dm), cx);
            assert!(s.dm_view);
            assert_eq!(s.channel, Some(dm));
            s.set_state(state.clone(), cx);
            assert_eq!(s.channel, Some(dm), "a new state keeps the open DM");
            s.step_channel(1, cx);
            assert_eq!(
                s.channel,
                Some(dm),
                "Alt+Down steps no server list in the DM view"
            );
            s.pick_community(CommunityId([1; 16]), cx);
            assert!(!s.dm_view);
            assert_eq!(
                s.channel,
                Some(ChannelId([2; 16])),
                "the server opens on its first channel"
            );
            assert_eq!(s.back(cx), Some(Route::Dm(dm)));
            assert!(s.dm_view);
            assert_eq!(s.channel, Some(dm));
        });
    }

    /// Route history: selecting a channel is an entry, back and forward step through them, Alt+Up and Alt+Down step the list.
    #[gpui::test]
    fn route_history_and_channel_steps(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let at = |channel: u8| Route::Channel {
            community: CommunityId([1; 16]),
            channel: Some(ChannelId([channel; 16])),
        };
        shell.update(vcx, |s, cx| {
            assert_eq!(s.route(), &at(2), "a server opens on its first channel");
            s.step_channel(1, cx);
            assert_eq!(s.route(), &at(3));
            s.step_channel(1, cx);
            assert_eq!(s.route(), &at(3), "the list ends at its last channel");
            assert_eq!(s.back(cx), Some(at(2)));
            assert_eq!(s.channel, Some(ChannelId([2; 16])));
            assert_eq!(s.forward(cx), Some(at(3)));
            assert_eq!(s.channel, Some(ChannelId([3; 16])));
            s.navigate(Route::Settings(None), cx);
            assert_eq!(s.route(), &at(3), "settings are no history entry");
            assert_eq!(s.back(cx), Some(at(2)));
            assert_eq!(s.forward(cx), Some(at(3)));
        });
    }

    /// Jonas 2026-12-17: a visit to Settings left the shell on `Route::Settings`, so the member list was gone. Settings
    /// are asked of the app (`OpenSettings`); the route stays the channel and Back/Forward never re-open them.
    #[gpui::test]
    fn a_visit_to_settings_leaves_the_channel_the_route(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = asked.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&shell, move |_, e: &OpenSettings, _| {
                log.borrow_mut().push(e.0.clone())
            })
            .detach();
        });
        vcx.run_until_parked();
        let at = shell.read_with(vcx, |s, _| s.route().clone());
        assert!(matches!(
            at,
            Route::Channel {
                channel: Some(_),
                ..
            }
        ));
        let server = Route::ServerSettings {
            community: CommunityId([1; 16]),
            section: None,
        };
        shell.update(vcx, |s, cx| {
            s.navigate(Route::Settings(None), cx);
            s.navigate(server.clone(), cx);
            assert_eq!(s.route(), &at, "settings are the app's, not a shell route");
            let _ = s.back(cx);
            let _ = s.forward(cx);
            assert_eq!(s.route(), &at);
        });
        assert_eq!(*asked.borrow(), vec![Route::Settings(None), server]);
        let drawn = vcx.update(|window, cx| {
            let route = shell.read(cx).route().clone();
            crate::slots::aside(&route, window, cx).is_some()
        });
        assert!(drawn, "the member list is still drawn");
    }

    /// `#general` and `#random` with one own message each, the first in both; `#empty` with none.
    fn first_messages() -> Arc<AppState> {
        use dilla_client::state::messages::stored_key;
        use dilla_client::state::{MessageId, Timeline, TimelineItem, TimelineItemState};
        let mut s = (*world()).clone();
        s.channels.push(channel(4, "empty", 2));
        s.account.user_id = Some(UserId([7; 16]));
        for n in [2, 3, 4] {
            let id = ChannelId([n; 16]);
            let item = TimelineItem {
                provenance: Default::default(),
                previews: Vec::new(),
                key: stored_key(id, 1),
                state: TimelineItemState::Ok,
                reason: String::new(),
                sender_user: s.account.user_id,
                sender_device: None,
                own: false,
                bot: false,
                ts: 1,
                body: "a ||word|| here".into(),
                msg_id: Some(MessageId([n; 16])),
                seq: Some(1),
                edited: false,
                reply: None,
                reactions: Vec::new(),
                pinned: false,
                attachments: Vec::new(),
                mention: false,
                actions: Vec::new(),
            };
            s.timelines.insert(
                id,
                Timeline {
                    channel_id: id,
                    group: ChannelGroupState::Active,
                    items: if n == 4 { Vec::new() } else { vec![item] },
                    has_earlier: false,
                },
            );
        }
        Arc::new(s)
    }

    /// The shell on [`first_messages`], drawn with `#general` open, and the window's message state.
    fn first_messages_shell(
        cx: &mut gpui::TestAppContext,
    ) -> (
        Entity<ShellView>,
        Entity<crate::screens::messages::ui::MessageUi>,
        &mut gpui::VisualTestContext,
    ) {
        cx.update(crate::install);
        let state = first_messages();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        go(&shell, vcx, 2);
        let ui = vcx
            .update(|window, cx| crate::screens::messages::ui::handle(window, cx))
            .expect("the messages area");
        (shell, ui, vcx)
    }

    /// Opens channel `n` and draws it.
    fn go(shell: &Entity<ShellView>, vcx: &mut gpui::VisualTestContext, n: u8) {
        shell.update(vcx, |s, cx| s.select(ChannelId([n; 16]), cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        vcx.run_until_parked();
    }

    /// The key of the one message of channel `n`.
    fn first_key(n: u8) -> String {
        dilla_client::state::messages::stored_key(ChannelId([n; 16]), 1)
    }

    /// The menus of a message (the row's, and the "more" of its toolbar) close with its conversation.
    #[gpui::test]
    fn a_messages_menus_close_with_its_conversation(cx: &mut gpui::TestAppContext) {
        use crate::screens::messages::{row_menu, selection::Pane};
        let (shell, ui, vcx) = first_messages_shell(cx);
        vcx.update(|_, cx| {
            row_menu::open(&ui, Pane::Log, &first_key(2), Point::default(), false, cx)
        });
        vcx.run_until_parked();
        assert!(ui.read_with(vcx, |u, _| u.row_menu.is_some()), "it is open");
        go(&shell, vcx, 3);
        assert!(ui.read_with(vcx, |u, _| u.row_menu.is_none()), "the row's");
        go(&shell, vcx, 2);
        ui.update(vcx, |u, cx| u.set_menu(Some(first_key(2)), cx));
        go(&shell, vcx, 3);
        assert_eq!(ui.read_with(vcx, |u, _| u.menu.clone()), None, "the bar's");
    }

    /// The reaction grid of a message closes with its conversation.
    #[gpui::test]
    fn a_messages_reaction_grid_closes_with_its_conversation(cx: &mut gpui::TestAppContext) {
        use crate::screens::reactions::picker::{self, Target};
        let (shell, _, vcx) = first_messages_shell(cx);
        let target = |n| Target::Message { key: first_key(n) };
        let ctx = shell.read_with(vcx, |s, _| s.slot_cx());
        vcx.update(|window, cx| picker::open(target(2), &ctx, None, None, window, cx));
        vcx.run_until_parked();
        assert!(vcx.update(|window, cx| picker::is_open(&target(2), window, cx)));
        go(&shell, vcx, 3);
        for n in [2, 3] {
            assert!(!vcx.update(|window, cx| picker::is_open(&target(n), window, cx)));
        }
    }

    /// An open editor stays with its message: another conversation does not draw it, and what was typed is there on return.
    #[gpui::test]
    fn an_open_editor_stays_with_its_message(cx: &mut gpui::TestAppContext) {
        let (shell, ui, vcx) = first_messages_shell(cx);
        let ctx = shell.read_with(vcx, |s, _| s.slot_cx());
        let item = ctx.state.timelines[&ChannelId([2; 16])].items[0].clone();
        ui.update_in(vcx, |u, window, cx| {
            u.begin_edit(&ctx, &item, window, cx);
            let input = u
                .editing
                .get(&first_key(2))
                .expect("the editor")
                .input
                .clone();
            input.update(cx, |s, cx| s.set_value("typed", window, cx));
        });
        go(&shell, vcx, 2);
        assert!(vcx.debug_bounds("message-editor").is_some(), "it is drawn");
        go(&shell, vcx, 3);
        assert!(
            vcx.debug_bounds("message-editor").is_none(),
            "not on another"
        );
        go(&shell, vcx, 2);
        assert!(vcx.debug_bounds("message-editor").is_some(), "it is back");
        ui.read_with(vcx, |u, cx| {
            let e = u.editing.get(&first_key(2)).expect("the editor");
            assert_eq!(e.input.read(cx).value().as_ref(), "typed");
            assert_eq!(
                (e.channel, e.msg),
                (ChannelId([2; 16]), item.msg_id.unwrap())
            );
        });
    }

    /// Each message's edit is its own: one begun elsewhere leaves it open with what was typed, and so does Edit again on
    /// the message itself. An editor nothing was changed in closes.
    #[gpui::test]
    fn an_edit_begun_elsewhere_leaves_the_first(cx: &mut gpui::TestAppContext) {
        let (shell, ui, vcx) = first_messages_shell(cx);
        let edit = |vcx: &mut gpui::VisualTestContext, n: u8| {
            go(&shell, vcx, n);
            let ctx = shell.read_with(vcx, |s, _| s.slot_cx());
            let item = ctx.state.timelines[&ChannelId([n; 16])].items[0].clone();
            ui.update_in(vcx, |u, window, cx| u.begin_edit(&ctx, &item, window, cx));
        };
        let open = |vcx: &mut gpui::VisualTestContext| {
            ui.read_with(vcx, |u, cx| {
                let text = |e: &crate::screens::messages::ui::Editing| {
                    e.input.read(cx).value().to_string()
                };
                let all = u.editing.iter().map(|(key, e)| (key.clone(), text(e)));
                all.collect::<Vec<_>>()
            })
        };
        edit(vcx, 2);
        ui.update_in(vcx, |u, window, cx| {
            let input = u.editing[&first_key(2)].input.clone();
            input.update(cx, |s, cx| s.set_value("typed", window, cx));
        });
        edit(vcx, 3);
        let first = (first_key(2), "typed".to_owned());
        let untouched = (first_key(3), "a ||word|| here".to_owned());
        assert_eq!(open(vcx), [first.clone(), untouched]);
        edit(vcx, 2);
        assert_eq!(open(vcx), [first]);
        assert!(vcx.debug_bounds("message-editor").is_some());
        // Its message is deleted: the words stay, and there is nothing to save them to.
        assert!(ui.read_with(vcx, |u, cx| u.can_save(&first_key(2), cx)));
        shell.update(vcx, |s, cx| {
            let mut state = (*s.state).clone();
            let log = state.timelines.get_mut(&ChannelId([2; 16])).unwrap();
            log.items[0].state = dilla_client::state::TimelineItemState::Deleted;
            s.set_state(Arc::new(state), cx);
        });
        go(&shell, vcx, 2);
        assert!(vcx.debug_bounds("message-editor").is_some());
        assert!(!ui.read_with(vcx, |u, cx| u.can_save(&first_key(2), cx)));
        ui.update(vcx, |u, cx| u.cancel_edit(&first_key(2), cx));
        assert_eq!(open(vcx), []);
    }

    /// A message's menu is closed when its conversation comes back after a view without one.
    #[gpui::test]
    fn a_menu_does_not_come_back_with_its_conversation(cx: &mut gpui::TestAppContext) {
        use crate::screens::messages::{row_menu, selection::Pane};
        let (shell, ui, vcx) = first_messages_shell(cx);
        vcx.update(|_, cx| {
            row_menu::open(&ui, Pane::Log, &first_key(2), Point::default(), false, cx)
        });
        vcx.run_until_parked();
        shell.update(vcx, |s, cx| s.navigate(Route::Dms, cx));
        vcx.run_until_parked();
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        go(&shell, vcx, 2);
        assert!(ui.read_with(vcx, |u, _| u.row_menu.is_none()));
    }

    /// Unpin by keyboard, and the pin goes: the focus is on no other pin's button, and Enter moves it to none.
    #[gpui::test]
    fn the_pins_buttons_are_their_pins(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::MessageId;
        use dilla_client::state::messages::PinnedItem;
        let (shell, ui, vcx) = first_messages_shell(cx);
        let channel = ChannelId([2; 16]);
        let pin = |n: u8| PinnedItem {
            msg_id: MessageId([n; 16]),
            seq: u64::from(n),
            excerpt: "a word".into(),
            sender_user: None,
            ts: 1,
            pinned_by: UserId([7; 16]),
            pinned_seq: u64::from(n),
            thread_root: None,
        };
        let pinned = |vcx: &mut gpui::VisualTestContext, pins: Vec<PinnedItem>| {
            shell.update(vcx, |s, cx| {
                let mut state = (*s.state).clone();
                state.messages.pins.insert(channel, pins);
                s.set_state(Arc::new(state), cx);
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        ui.update(vcx, |u, cx| u.open_pins(channel, cx));
        pinned(vcx, vec![pin(1), pin(2)]);
        // The first pin's Jump, then its Unpin.
        vcx.simulate_keystrokes("tab tab");
        let focused = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|w, cx| w.focused(cx).map(|h| h.downgrade()))
        };
        let unpin = focused(vcx).expect("the first pin's Unpin");
        pinned(vcx, vec![pin(2)]);
        assert!(unpin.upgrade().is_none(), "it went with its pin");
        vcx.simulate_keystrokes("enter");
        assert!(focused(vcx).is_some(), "the dialog has the keyboard");
        assert!(
            ui.read_with(vcx, |u, _| u.pins == Some(channel)),
            "the dialog stays"
        );
    }

    /// While this device waits to be let back into a conversation, the end of its log says so and the empty field says
    /// why nothing can be written; another conversation says neither.
    #[gpui::test]
    fn a_conversation_waited_for_says_so(cx: &mut gpui::TestAppContext) {
        let (shell, _, vcx) = first_messages_shell(cx);
        let names = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, _| {
                window.activate_a11y_for_test();
                window.refresh();
            });
            vcx.run_until_parked();
            let tree = vcx.update(|window, _| window.a11y_tree_update());
            let nodes = tree.expect("a tree").nodes.into_iter();
            nodes
                .filter_map(|(_, n)| n.label().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let (title, body, why) = (
            t("conversation.waitingRejoin.title"),
            t("conversation.waitingRejoin.body"),
            t("conversation.waitingRejoin.field"),
        );
        let said = [
            format!("{title} {body}"),
            tf("shell.composer.unavailable", &[("why", why)]),
        ];
        assert!(!names(vcx).iter().any(|n| said.contains(n)));
        shell.update(vcx, |s, cx| {
            let mut state = (*s.state).clone();
            state.messages.waiting.insert(ChannelId([2; 16]));
            s.set_state(Arc::new(state), cx);
        });
        let shown = names(vcx);
        assert!(said.iter().all(|s| shown.contains(s)), "{shown:?}");
        assert!(vcx.debug_bounds("log-waiting").is_some());
        // The empty field says it itself; with a draft in it, the line under it does.
        assert!(vcx.debug_bounds("composer-paused").is_none());
        let input = shell.read_with(vcx, |s, cx| s.composer.read(cx).input.clone());
        input.update_in(vcx, |i, window, cx| i.set_value("a draft", window, cx));
        names(vcx);
        assert!(vcx.debug_bounds("composer-paused").is_some());
        go(&shell, vcx, 3);
        assert!(!names(vcx).iter().any(|n| said.contains(n)));
        assert!(vcx.debug_bounds("log-waiting").is_none());
    }

    /// The lists are not confirmed: the field says that sending waits. When this device waits to be let back in too, the
    /// field says that instead, and Enter sends nothing: what is typed stays.
    #[gpui::test]
    fn waiting_to_be_let_in_is_said_before_unconfirmed_lists(cx: &mut gpui::TestAppContext) {
        let (shell, _, vcx) = first_messages_shell(cx);
        let id = ChannelId([2; 16]);
        let label = |vcx: &mut gpui::VisualTestContext| {
            vcx.update(|window, _| {
                window.activate_a11y_for_test();
                window.refresh();
            });
            vcx.run_until_parked();
            let tree = vcx.update(|window, _| window.a11y_tree_update());
            let nodes = tree.expect("a tree").nodes.into_iter();
            nodes
                .filter_map(|(_, n)| n.label().map(str::to_owned))
                .collect::<Vec<_>>()
        };
        let set = |vcx: &mut gpui::VisualTestContext, change: &dyn Fn(&mut AppState)| {
            shell.update(vcx, |s, cx| {
                let mut state = (*s.state).clone();
                change(&mut state);
                s.set_state(Arc::new(state), cx);
            });
            label(vcx)
        };
        let node = t("shell.status.unknown");
        let unconfirmed = tf("nav.link.unconfirmedFieldLabel", &[("node", node)]);
        let read = t("nav.link.unconfirmedRead");
        let has = |shown: &[String], what: &str| shown.iter().any(|n| n.contains(what));
        set(vcx, &|s| {
            s.account.phase = dilla_client::state::AccountPhase::Ready;
            s.connection.status = dilla_client::state::ConnectionStatus::Online;
            s.communities_loaded = false;
        });
        vcx.executor()
            .advance_clock(std::time::Duration::from_secs(11));
        vcx.run_until_parked();
        let shown = label(vcx);
        assert!(has(&shown, &unconfirmed) && has(&shown, read), "{shown:?}");

        let why = t("conversation.waitingRejoin.field");
        let waits = tf("shell.composer.unavailable", &[("why", why)]);
        let shown = set(vcx, &|s| {
            s.messages.waiting.insert(id);
        });
        assert!(shown.contains(&waits), "{shown:?}");
        assert!(
            !has(&shown, &unconfirmed) && !has(&shown, read),
            "{shown:?}"
        );
        let composer = shell.read_with(vcx, |s, _| s.composer.clone());
        let input = composer.read_with(vcx, |c, _| c.input.clone());
        input.update_in(vcx, |i, window, cx| {
            i.set_value("a draft", window, cx);
            window.focus(&i.focus_handle(cx), cx);
        });
        vcx.simulate_keystrokes("enter");
        assert_eq!(
            shell.read_with(vcx, |s, cx| s.composer_value(cx)),
            "a draft"
        );
    }

    /// The log of a conversation is taken down and comes back with an older message before the one that was there: the
    /// editor and the revealed spoiler are still that message's, and the older one has neither.
    #[gpui::test]
    fn what_was_opened_is_still_its_messages_when_the_log_comes_back(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::screens::messages::spoilers::Revealed;
        use dilla_client::state::{MessageId, messages::stored_key};
        let (shell, ui, vcx) = first_messages_shell(cx);
        let id = ChannelId([2; 16]);
        let ctx = shell.read_with(vcx, |s, _| s.slot_cx());
        let mut log = ctx.state.timelines[&id].clone();
        let item = log.items[0].clone();
        ui.update_in(vcx, |u, window, cx| {
            u.begin_edit(&ctx, &item, window, cx);
            let input = u.editing[&item.key].input.clone();
            input.update(cx, |s, cx| s.set_value("typed", window, cx));
        });
        vcx.update(|_, cx| cx.default_global::<Revealed>().reveal(&item.key, 0));
        let show = |vcx: &mut gpui::VisualTestContext, log| {
            shell.update(vcx, |s, cx| {
                let mut state = (*s.state).clone();
                match log {
                    Some(log) => state.timelines.insert(id, log),
                    None => state.timelines.remove(&id),
                };
                s.set_state(Arc::new(state), cx);
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        show(vcx, None);
        assert!(vcx.debug_bounds("message-editor").is_none());
        let mut older = item.clone();
        older.key = stored_key(id, 0);
        older.seq = Some(0);
        older.msg_id = Some(MessageId([9; 16]));
        log.items.insert(0, older.clone());
        show(vcx, Some(log));
        assert!(vcx.debug_bounds("message-editor").is_some());
        ui.read_with(vcx, |u, cx| {
            assert_eq!(u.editing.len(), 1);
            let e = &u.editing[&item.key];
            assert_eq!(e.input.read(cx).value().as_ref(), "typed");
            assert_eq!(Some(e.msg), item.msg_id);
            assert!(u.can_save(&item.key, cx));
        });
        vcx.update(|_, cx| {
            let shown = |key: &str| crate::screens::timeline::log_revealed(key, cx).len();
            assert_eq!((shown(&item.key), shown(&older.key)), (1, 0));
        });
    }

    /// A revealed spoiler is its own message's.
    #[gpui::test]
    fn a_revealed_spoiler_is_its_own_messages(cx: &mut gpui::TestAppContext) {
        let (_, _, vcx) = first_messages_shell(cx);
        vcx.update(|_, cx| {
            cx.default_global::<crate::screens::messages::spoilers::Revealed>()
                .reveal(&first_key(2), 0);
            let shown = |n| crate::screens::timeline::log_revealed(&first_key(n), cx).len();
            assert_eq!((shown(2), shown(3)), (1, 0));
        });
    }

    /// The keyboard stays in the shell when a message's menu closes with its conversation: the focus is in the next one's
    /// log, also when that has no message.
    #[gpui::test]
    fn the_focus_goes_to_the_next_log_when_a_menu_closes(cx: &mut gpui::TestAppContext) {
        use crate::screens::messages::{row_menu, selection::Pane};
        for next in [3, 4] {
            let (shell, ui, vcx) = first_messages_shell(cx);
            vcx.update(|_, cx| {
                row_menu::open(&ui, Pane::Log, &first_key(2), Point::default(), true, cx)
            });
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
            let menu = vcx
                .update(|window, cx| window.focused(cx))
                .expect("the menu");
            go(&shell, vcx, next);
            let log = ui
                .read_with(vcx, |u, _| u.log_focus.clone())
                .expect("the log");
            vcx.update(|window, cx| {
                assert_ne!(window.focused(cx), Some(menu));
                assert!(log.contains_focused(window, cx), "channel {next}");
            });
            vcx.simulate_keystrokes("alt-up");
            let channel = shell.read_with(vcx, |s, _| s.channel);
            assert_eq!(channel, Some(ChannelId([next - 1; 16])), "the shell's keys");
        }
    }

    /// The docs-shot run (polish 1 Task 16): the composer said "Message #Lounge" under #general's header. A channel picked
    /// (a click, Alt+Down, Back) names itself in the composer at once, not only when the next state publish lands (a
    /// fixture has none; a client's comes later, so the old name showed until then).
    #[gpui::test]
    fn the_composer_names_the_channel_picked(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        shell.update(vcx, |s, cx| {
            let target = |s: &ShellView, cx: &gpui::App| s.composer.read(cx).target().to_owned();
            assert_eq!(target(s, cx), "#general");
            s.select(ChannelId([3; 16]), cx);
            assert_eq!(target(s, cx), "#random", "a click");
            s.back(cx);
            assert_eq!(target(s, cx), "#general", "Back");
            s.step_channel(1, cx);
            assert_eq!(target(s, cx), "#random", "Alt+Down");
        });
    }

    /// Alt+Up and Alt+Down step the listed channels from anywhere in the shell, Alt+Left and Alt+Right the route history,
    /// as keystrokes through the registered bindings.
    #[gpui::test]
    fn alt_arrows_step_channels_and_history(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
        });
        vcx.focus(&shell);
        let channel = |shell: &Entity<ShellView>, vcx: &mut gpui::VisualTestContext| {
            shell.read_with(vcx, |s, _| s.channel)
        };
        assert_eq!(channel(&shell, vcx), Some(ChannelId([2; 16])));
        vcx.simulate_keystrokes("alt-down");
        assert_eq!(channel(&shell, vcx), Some(ChannelId([3; 16])));
        vcx.simulate_keystrokes("alt-down");
        assert_eq!(
            channel(&shell, vcx),
            Some(ChannelId([3; 16])),
            "the last channel stops it"
        );
        vcx.simulate_keystrokes("alt-up");
        assert_eq!(channel(&shell, vcx), Some(ChannelId([2; 16])));
        // History: the two selections are entries; back goes to the one before, forward again.
        vcx.simulate_keystrokes("alt-left");
        assert_eq!(channel(&shell, vcx), Some(ChannelId([3; 16])));
        vcx.simulate_keystrokes("alt-left");
        assert_eq!(channel(&shell, vcx), Some(ChannelId([2; 16])));
        vcx.simulate_keystrokes("alt-right");
        assert_eq!(channel(&shell, vcx), Some(ChannelId([3; 16])));
    }

    /// A click on a title bar button reaches the button's handler: the bar's drag handler does not take the press
    /// (the web leaves `button, input, a` out of its drag region).
    #[cfg(not(target_os = "macos"))]
    #[gpui::test]
    fn a_click_on_a_title_bar_button_reaches_its_handler(cx: &mut gpui::TestAppContext) {
        cx.update(crate::install);
        let state = world();
        let (shell, vcx) = cx.add_window_view(move |window, cx| {
            ShellView::new(
                state,
                None,
                None,
                Clock::Fixed { now: 0, utc: true },
                window,
                cx,
            )
            .with_controls(true)
        });
        let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let log = asked.clone();
        vcx.update(|_, cx| {
            cx.subscribe(&shell, move |_, e: &OpenSettings, _| {
                log.borrow_mut().push(e.0.clone())
            })
            .detach();
        });
        let width = vcx.update(|window, _| f32::from(window.viewport_size().width));
        // The settings button is the fourth from the right: settings, minimise, maximise, close (28 wide, 8 apart, 12
        // from the edge); the bar is 44 high.
        let x = width - 12.0 - 3.0 * 36.0 - 14.0;
        vcx.simulate_click(
            gpui::point(Pixels::from(x), Pixels::from(22.0f32)),
            gpui::Modifiers::none(),
        );
        assert_eq!(*asked.borrow(), vec![Route::Settings(None)]);
    }
}
