//! [`ServerSettingsView`]: the server side of the redesigned settings frame (plan 2026-12-17 Task 5): the server's
//! identity block, the audience switch, the server's nav alone (the section map's groups, gated by the person's access),
//! the return-to-call bar, the open section, the floating draft bar and the unsaved-changes prompt.
//!
//! The view owns the one dirty-draft guard of these settings ([`SettingsWorkspace`], `Workspace<Dest>`) and hands it to
//! every section, its own and the slot sections (Roles, Bot, Music) alike. Every way out (a nav item, closing, Escape,
//! the switch, Return to call, a link inside a section, a search result) goes through [`Workspace::request`], which asks
//! first. "You" on the switch hands the app a [`SettingsEvent::OpenUser`]. The search field searches both audiences, as
//! the user settings host's does (`settings_host`, README §8).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::state::{AppState, ChannelId, CommunityId};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, Styled, Subscription, Window, div,
};

use dilla_desktop_ui::components::settings::frame::SettingsFrame;
use dilla_desktop_ui::components::settings::nav::{Audience, SettingsNav};

use super::body::{Body, BodyEvent, JoinRoleDraft, OverviewDraft};
use super::model;
use super::welcome::{WelcomeDraft, WelcomeInputs, welcome_inputs};
use crate::edit_state::{Flags, Nav, Section, Workspace};
use crate::router::{HostSection, Route, ServerSection, UserSection};
use crate::screens::search::settings_index::{Access as SearchAccess, Found};
use crate::screens::settings_host::{
    self as host, Dest, FrameSearch, SavedFlash, SearchKey, SettingsWorkspace,
};
use crate::screens::settings_map;
use crate::screens::shell::Clock;
use crate::slots::{SectionId, SlotCx};
use crate::strings::t;

/// What the settings tell the window they sit in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsEvent {
    /// The settings close (Escape, the close button, a server left or deleted).
    Close,
    /// The person's own settings, on this section (the audience switch's "You").
    OpenUser(UserSection),
    /// Out of the settings to this route (Return to call), or to another server's settings.
    Navigate(Route),
    /// A success to say aloud.
    Announce(String),
    /// A failure or a partial result to say aloud (the error toast).
    AnnounceError(String),
}

impl EventEmitter<SettingsEvent> for ServerSettingsView {}

/// The Overview's draft as the workspace's section: Save only marks the request, [`Body::flush_save`] sends it.
struct OverviewSection(Rc<RefCell<OverviewDraft>>);

impl Section for OverviewSection {
    fn save(&mut self) -> bool {
        self.0.borrow_mut().save_requested = true;
        true
    }

    fn reset(&mut self) {
        self.0.borrow_mut().reset();
    }
}

/// The Join roles page's draft as the workspace's section (BotSection.tsx `botEditState`): Save marks the request.
struct JoinRoleSection(Rc<RefCell<JoinRoleDraft>>);

impl Section for JoinRoleSection {
    fn save(&mut self) -> bool {
        self.0.borrow_mut().save_requested = true;
        true
    }

    fn reset(&mut self) {
        self.0.borrow_mut().reset();
    }
}

/// The Welcome page's draft as the workspace's section (WelcomeSettingsPanel.tsx `editState`): Save marks the request;
/// Reset puts the saved settings back, with the first Bot channel as the fallback pick (kept current by every frame).
struct WelcomeSection {
    draft: Rc<RefCell<WelcomeDraft>>,
    fallback: Rc<std::cell::Cell<Option<ChannelId>>>,
}

impl Section for WelcomeSection {
    fn save(&mut self) -> bool {
        self.draft.borrow_mut().save_requested = true;
        true
    }

    fn reset(&mut self) {
        self.draft.borrow_mut().reset(self.fallback.get());
    }
}

/// What each of New members' two drafts holds, as of the last frame: whether it can be saved now and whether it is a
/// change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct NewMembersParts {
    welcome_save: bool,
    join_save: bool,
    welcome_dirty: bool,
    join_dirty: bool,
}

impl NewMembersParts {
    /// The footer's Save: something to save, and no part holding a change it cannot save (nothing is half saved).
    fn can_save(self) -> bool {
        (self.welcome_save || self.join_save)
            && (!self.welcome_dirty || self.welcome_save)
            && (!self.join_dirty || self.join_save)
    }
}

/// New members (the settings redesign: Welcome messages and Join roles in one section) as the workspace's one section:
/// each part keeps its own draft and its own save, as when they were two sections. Save sends each part that can be
/// saved; Reset puts back the parts as their sections' Reset did.
struct NewMembersSection {
    welcome: WelcomeSection,
    join: JoinRoleSection,
    parts: Rc<std::cell::Cell<NewMembersParts>>,
}

impl Section for NewMembersSection {
    fn save(&mut self) -> bool {
        let p = self.parts.get();
        // A never-configured Welcome's filled-in default can be saved but is no change of the person's: it is sent only
        // when Save is for it (nothing else changed), never as a side effect of a join-role save.
        if p.welcome_save && (p.welcome_dirty || !p.join_dirty) {
            self.welcome.save();
        }
        if p.join_save {
            self.join.save();
        }
        true
    }

    fn reset(&mut self) {
        let p = self.parts.get();
        // The Welcome page resets as its own section's Reset did, unless only the join role is a change (its reset
        // would put an unsaved default form back to unread).
        if p.welcome_dirty || !p.join_dirty {
            self.welcome.reset();
        }
        // The saved role again, as Join roles' Reset did (nothing changes for an untouched pick).
        self.join.reset();
    }
}

pub struct ServerSettingsView {
    community: CommunityId,
    state: Arc<AppState>,
    client: Option<Rc<Client>>,
    clock: Clock,
    requested: Option<ServerSection>,
    body: Entity<Body>,
    /// The one dirty-draft guard of these settings, handed to every section they draw.
    workspace: SettingsWorkspace,
    /// The guard the last render handed a slot section (always this view's own).
    handed: Option<SettingsWorkspace>,
    /// The section the last render showed: another one lets go of its draft.
    shown: Option<ServerSection>,
    /// The section whose draft (Overview, New members) this view attached to the workspace.
    attached: Option<ServerSection>,
    /// The first Bot channel, for the Welcome page's reset.
    welcome_fallback: Rc<std::cell::Cell<Option<ChannelId>>>,
    /// New members' two drafts as of the last frame (its workspace section reads them).
    new_members: Rc<std::cell::Cell<NewMembersParts>>,
    /// The settings' root: it holds the focus when they open, so Tab and Escape reach them.
    focus: gpui::FocusHandle,
    /// The section on show at the last state (ServerSettings.tsx `previousActive`), and the requested section whose loss
    /// was already said (`announcedLossFor`).
    last_active: Option<ServerSection>,
    announced_loss: Option<ServerSection>,
    /// `settingsRedesign.access.changed`, waiting for the next frame to be read to a screen reader (polite).
    pending_announce: bool,
    /// The access-changed info banner at the top of the first allowed section, until the next navigation.
    access_banner: bool,
    /// The way out that is being taken was the switch: the side that opens has the keyboard on its tab.
    by_switch: bool,
    saved: SavedFlash,
    pointer: host::FocusMemory,
    search: FrameSearch,
    /// The window the view draws in (its first frame records it): a row is opened there.
    window: Option<gpui::AnyWindowHandle>,
    _subscriptions: Vec<Subscription>,
}

/// What a change of the person's access does to open server settings (ServerSettings.tsx's access effect).
#[derive(Debug, Default, PartialEq, Eq)]
pub struct AccessChange {
    /// The section on show went (or the access is no longer read): the unsaved draft is dropped.
    pub clear: bool,
    /// `workspace.permissionChanged` is said: the access is no longer read, or the requested section is no longer
    /// allowed (once per section).
    pub announce: bool,
}

/// ServerSettings.tsx: compares the section on show before (`previous`) with what `access` allows now, for the
/// `requested` section whose loss was said already (`announced`).
pub fn access_change(
    previous: Option<ServerSection>,
    requested: Option<ServerSection>,
    announced: Option<ServerSection>,
    access: &dilla_client::state::server_admin::Access,
) -> AccessChange {
    if !access.loaded {
        return AccessChange {
            clear: previous.is_some(),
            announce: previous.is_some(),
        };
    }
    let allowed = |s: ServerSection| model::active_of(Some(s), access) == Some(s);
    let lost = previous.is_some_and(|p| !allowed(p));
    let requested_loss = requested.is_some_and(|r| !allowed(r) && announced != Some(r));
    AccessChange {
        clear: lost || requested_loss,
        announce: requested_loss,
    }
}

impl gpui::Focusable for ServerSettingsView {
    fn focus_handle(&self, _cx: &App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

impl ServerSettingsView {
    pub fn new(
        community: CommunityId,
        state: Arc<AppState>,
        client: Option<Rc<Client>>,
        clock: Clock,
        requested: Option<ServerSection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        // Settings opened anew: the Roles accordions start from their default (README §5, never persisted).
        crate::screens::members::roles::reset_open(window.window_handle().window_id(), cx);
        let body =
            cx.new(|cx| Body::new(community, state.clone(), client.clone(), clock, window, cx));
        let subscription = cx.subscribe_in(
            &body,
            window,
            |this: &mut Self, _, event: &BodyEvent, window, cx| match event {
                BodyEvent::Announce(message) => cx.emit(SettingsEvent::Announce(message.clone())),
                BodyEvent::AnnounceError(message) => {
                    cx.emit(SettingsEvent::AnnounceError(message.clone()))
                }
                BodyEvent::Gone => {
                    this.workspace.borrow_mut().clear();
                    cx.emit(SettingsEvent::Close);
                }
                // A link inside a section is a way out like the nav's (review focus 1): Keep editing hands the focus back.
                BodyEvent::OpenSection(section) => {
                    this.ask(Dest::Section(SectionId::Server(*section)), window, cx)
                }
            },
        );
        let last_active = {
            let access = dilla_client::state::server_admin::access_in(&state, community);
            access
                .loaded
                .then(|| model::active_of(requested, &access))
                .flatten()
        };
        // Opened with no section (the server menu, the switch): the section shown once the access is read is the one asked
        // for, so a later grant that orders an earlier section first never moves the view (review focus 4).
        let requested = requested.or(last_active);
        Self {
            community,
            state,
            client,
            clock,
            requested,
            body,
            workspace: Rc::new(RefCell::new(Workspace::new())),
            handed: None,
            shown: None,
            attached: None,
            welcome_fallback: Rc::default(),
            new_members: Rc::default(),
            focus: cx.focus_handle(),
            last_active,
            announced_loss: None,
            pending_announce: false,
            access_banner: false,
            by_switch: false,
            saved: SavedFlash::default(),
            pointer: host::FocusMemory::default(),
            search: FrameSearch::default(),
            window: None,
            _subscriptions: vec![subscription],
        }
    }

    /// The window's newest state (the client's snapshot).
    pub fn set_state(&mut self, state: Arc<AppState>, cx: &mut Context<Self>) {
        self.state = state.clone();
        // Saved role bits the state now shows (or whose role went) are forgotten at once.
        crate::screens::members::roles::follow_state(&state, cx);
        self.follow_access(cx);
        let client = self.client.clone();
        self.body.update(cx, |b, cx| b.sync(state, client, cx));
        cx.notify();
    }

    /// ServerSettings.tsx's access effect: the person's access changed while the settings are open. A section that went
    /// takes its unsaved draft with it, without asking (ruling R5); the view moves on to the first allowed section, which
    /// shows the access-changed banner at its top until the next navigation; and a lost requested section or a lost read
    /// says `settingsRedesign.access.changed` once, politely (ruling F8).
    fn follow_access(&mut self, cx: &mut Context<Self>) {
        let access = dilla_client::state::server_admin::access_in(&self.state, self.community);
        // Settings opened from the server menu or the switch requested no section: the one on show is what the person
        // is in, and losing it is said as loudly as losing a requested one (review finding 2).
        let open = self.requested.or(self.last_active);
        let change = access_change(self.last_active, open, self.announced_loss, &access);
        if change.clear {
            let mut ws = self.workspace.borrow_mut();
            ws.clear();
            ws.detach();
            drop(ws);
            self.attached = None;
        }
        if change.announce {
            if access.loaded {
                self.announced_loss = open;
                // The person is moved on, not shown a fallback: access given back later changes nothing here.
                self.requested = model::active_of(None, &access);
                self.access_banner = true;
            }
            self.pending_announce = true;
            cx.notify();
        } else if open.is_none_or(|r| model::active_of(Some(r), &access) == Some(r)) {
            self.announced_loss = None;
        }
        self.last_active = access
            .loaded
            .then(|| model::active_of(self.requested, &access))
            .flatten();
        self.pin_requested();
    }

    /// Settings opened with no section show the first allowed one once the access is read: that one becomes the section
    /// asked for (review focus 4), so a later grant never moves the view on its own.
    fn pin_requested(&mut self) {
        if self.requested.is_none() {
            let access = dilla_client::state::server_admin::access_in(&self.state, self.community);
            if access.loaded {
                self.requested = model::active_of(None, &access);
            }
        }
    }

    /// The server the settings are for.
    pub fn community(&self) -> CommunityId {
        self.community
    }

    /// The section on show, once the permissions are read.
    pub fn active(&self) -> Option<ServerSection> {
        let access = dilla_client::state::server_admin::access_in(&self.state, self.community);
        model::active_of(self.requested, &access)
    }

    /// The section asked for (a route's, or a nav item's), before the access says whether it shows.
    pub fn requested(&self) -> Option<ServerSection> {
        self.requested
    }

    /// Close, as the frame's close button and Escape ask it (an unsaved draft asks first).
    pub fn request_close(&mut self, cx: &mut Context<Self>) {
        self.request(Dest::Close, cx);
    }

    /// Tests (feature `test-hooks`): the sections' own body (its server admin calls can be recorded).
    #[cfg(feature = "test-hooks")]
    pub fn body(&self) -> Entity<Body> {
        self.body.clone()
    }

    /// The guard of these settings, as their sections see it.
    pub fn workspace(&self) -> SettingsWorkspace {
        self.workspace.clone()
    }

    /// The guard the last render handed a slot section in `SlotCx::workspace` (`None` before one was drawn).
    pub fn handed_workspace(&self) -> Option<SettingsWorkspace> {
        self.handed.clone()
    }

    /// Whether the access-changed banner shows (until the next navigation).
    pub fn access_banner(&self) -> bool {
        self.access_banner
    }

    /// A request to leave the open section: nothing to lose goes at once, an unsaved draft asks first.
    pub fn request(&mut self, to: Dest, cx: &mut Context<Self>) {
        let outcome = self.workspace.borrow_mut().request(to);
        match outcome {
            Nav::Go(to) => self.go(to, cx),
            Nav::Prompt => cx.notify(),
        }
    }

    /// What the search field holds.
    pub fn search_query(&self) -> &str {
        self.search.query()
    }

    /// Whether this account runs the host, as the host last said: the switch and the search then have the Host side.
    fn runs_host(&self) -> bool {
        self.state.reports.host_admin
    }

    /// The person's access here, as the search reads it, under the server's name.
    fn search_server(&self) -> Option<(String, SearchAccess)> {
        Some((
            host::server_name(&self.state, self.community)?,
            crate::screens::search::settings_access(&self.state, self.community),
        ))
    }

    /// What the search finds now, in every audience (empty while the field is).
    pub fn search_results(&self) -> Vec<Found> {
        let server = self.search_server();
        self.search.results(
            server.as_ref().map(|(n, a)| (n.as_str(), a)),
            self.runs_host(),
        )
    }

    fn search_input(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.search.query() == query {
            return;
        }
        self.search.set(query);
        if self.search.active() {
            dilla_desktop_ui::a11y::announce(
                host::results_said(&self.search_results()),
                window,
                cx,
            );
        }
        cx.notify();
    }

    /// A key in the search field: Escape clears it (a second one closes, through the frame), Enter opens the first result.
    fn search_key(&mut self, key: SearchKey, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            SearchKey::Escape => {
                let used = self.search.clear();
                cx.notify();
                used
            }
            SearchKey::Enter => match self.search_results().first() {
                Some(f) => {
                    let dest = host::dest_of(f);
                    self.ask(dest, window, cx);
                    true
                }
                None => false,
            },
        }
    }

    /// A result was chosen (a click, or Enter on it): its section, through the guard.
    fn open_result(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = self
            .search_results()
            .iter()
            .find(|f| host::result_id(f) == id)
        {
            let dest = host::dest_of(f);
            self.ask(dest, window, cx);
        }
    }

    /// Opens `anchor`'s row once its section draws (scroll, focus, ring).
    fn reveal(&self, section: SectionId, anchor: &'static str, cx: &mut Context<Self>) {
        if let Some(window) = self.window {
            host::prepare_anchor(section, anchor, window.window_id(), cx);
            crate::screens::settings_reveal::request(window, anchor, cx);
        }
    }

    /// A way out the frame offers (nav, switch, close, call bar, a link in a section, a search result): `request`, and
    /// when the prompt holds it, the focus the click took goes back to where the person was editing
    /// (`host::FocusMemory`).
    fn ask(&mut self, to: Dest, window: &mut Window, cx: &mut Context<Self>) {
        self.request(to, cx);
        let held = self.workspace.borrow().prompt().is_some();
        self.pointer.answered(held, window, cx);
    }

    /// Discard changes (the prompt's confirm): the draft resets and the oldest waiting way out goes through.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        let waiting = self.workspace.borrow_mut().discard();
        if let Some(dest) = waiting.into_iter().next() {
            // The right to the Host side may have gone while the question was open: these settings stay, and say so.
            if host::leads_to_host_side(&dest) && !self.runs_host() {
                self.access_banner = true;
                self.pending_announce = true;
            } else {
                self.go(dest, cx);
            }
        }
        cx.notify();
    }

    /// Lets go of the open section's draft: another section, or another host, takes over.
    fn let_go(&mut self) {
        self.workspace.borrow_mut().detach();
        self.attached = None;
        // The banner belongs to the section the access change moved to: the first navigation clears it.
        self.access_banner = false;
    }

    /// Whether the way out these settings just took was the switch (the app asks when it opens the other side).
    pub fn left_by_switch(&self) -> bool {
        self.by_switch
    }

    fn go(&mut self, to: Dest, cx: &mut Context<Self>) {
        self.by_switch = matches!(to, Dest::Audience(_));
        match to {
            Dest::Section(SectionId::Server(section)) => {
                self.let_go();
                self.requested = Some(section);
            }
            Dest::Section(SectionId::User(section)) => {
                self.let_go();
                cx.emit(SettingsEvent::OpenUser(section));
            }
            Dest::Audience(Audience::You) => {
                self.let_go();
                cx.emit(SettingsEvent::OpenUser(UserSection::Profile));
            }
            Dest::Audience(Audience::Server) => {}
            Dest::Audience(Audience::Host) => self.open_host_side(HostSection::Reports, cx),
            Dest::Section(SectionId::Host(section)) => self.open_host_side(section, cx),
            Dest::Server(community) if community == self.community => {
                self.let_go();
                self.requested = None;
            }
            Dest::Server(community) => {
                self.let_go();
                cx.emit(SettingsEvent::Navigate(Route::ServerSettings {
                    community,
                    section: None,
                }));
            }
            Dest::ServerSection(community, section) if community == self.community => {
                self.let_go();
                self.requested = Some(section);
            }
            Dest::ServerSection(community, section) => {
                self.let_go();
                cx.emit(SettingsEvent::Navigate(Route::ServerSettings {
                    community,
                    section: Some(section),
                }));
            }
            // Only the Reports page leads to a message, and it is not drawn here.
            Dest::Message(_) => {}
            Dest::Call => {
                if let Some(route) = crate::screens::voice::call_route(&self.state) {
                    self.let_go();
                    cx.emit(SettingsEvent::Navigate(route));
                }
            }
            Dest::Close => {
                self.let_go();
                cx.emit(SettingsEvent::Close);
            }
            Dest::Anchor(section, anchor) => {
                self.reveal(section, anchor, cx);
                return self.go(Dest::Section(section), cx);
            }
        }
        cx.notify();
    }

    /// The user settings draw the Host side; only the people who run the host get there.
    fn open_host_side(&mut self, section: HostSection, cx: &mut Context<Self>) {
        if self.runs_host() {
            self.let_go();
            cx.emit(SettingsEvent::Navigate(Route::HostSettings(section)));
        }
    }

    fn nav(&self, active: Option<ServerSection>, cx: &mut Context<Self>) -> AnyElement {
        let access = dilla_client::state::server_admin::access_in(&self.state, self.community);
        let entries = settings_map::server_entries(&access, access.owner);
        let active_id: SharedString = active
            .map(|s| host::item_id(SectionId::Server(s)))
            .unwrap_or_default()
            .into();
        let view = cx.entity().downgrade();
        let nav = SettingsNav::new(
            "server-settings-nav",
            host::nav_items_of(&entries, access.owner),
            active_id,
        )
        .label(t("settings.nav.label"))
        .on_select(move |id: &str, window: &mut Window, app: &mut App| {
            if let Some(to) = host::section_of(id) {
                let _ = view.update(app, |this, cx| this.ask(Dest::Section(to), window, cx));
            }
        });
        // While the field has text the results replace the nav (or the empty sentence does).
        if !self.search.active() {
            return nav.into_any_element();
        }
        let results = self.search_results();
        if results.is_empty() {
            return host::search_empty();
        }
        let view = cx.entity().downgrade();
        host::nav_results(nav, &results)
            .on_result(move |id, window, app| {
                let _ = view.update(app, |this, cx| this.open_result(id, window, cx));
            })
            .into_any_element()
    }

    fn draft_bar(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let saved = {
            let ws = self.workspace.borrow();
            self.saved.follow(&ws, |v: &mut Self| &mut v.saved, cx)
        };
        let state = host::draft_state(&self.workspace.borrow(), saved)?;
        let view = cx.entity().downgrade();
        let (save_view, reset_view) = (view.clone(), view);
        let bar = host::draft_bar(
            "server-settings-draft",
            state,
            move |_window, app| {
                let _ = reset_view.update(app, |this, cx| {
                    this.workspace.borrow_mut().reset();
                    cx.notify();
                });
            },
            move |window, app| {
                let _ = save_view.update(app, |this, cx| {
                    this.workspace.borrow_mut().save();
                    let body = this.body.clone();
                    body.update(cx, |b, cx| b.flush_save(window, cx));
                    cx.notify();
                });
            },
        );
        // Automation finds Save where it is drawn (`settings-save`), as it found the old footer's.
        #[cfg(feature = "automation")]
        let bar = bar.save_overlay(crate::automation::bounds_probe("settings-save"));
        Some(bar.into_any_element())
    }

    fn prompt(&self, cx: &mut Context<Self>) -> AnyElement {
        let (keep_view, discard_view) = (cx.entity().downgrade(), cx.entity().downgrade());
        host::leave_prompt(
            "unsaved-changes",
            &self.workspace.borrow(),
            move |_window, app| {
                let _ = keep_view.update(app, |this, cx| {
                    this.workspace.borrow_mut().keep_editing();
                    cx.notify();
                });
            },
            move |_window, app| {
                let _ = discard_view.update(app, |this, cx| this.discard(cx));
            },
        )
        .into_any_element()
    }
}

/// Each window's open server settings, for a section drawn through a slot (Task 21's Bot and Music pages) that leads to
/// another section of the same settings.
#[derive(Default)]
struct OpenHosts(std::collections::HashMap<gpui::WindowId, gpui::WeakEntity<ServerSettingsView>>);

impl gpui::Global for OpenHosts {}

/// Shows `section` in this window's server settings, as the nav does (an unsaved draft asks first): the Bot page's
/// "Edit in Roles", the Music page's "Open Bot settings" (BotSection.tsx's `navigate`). `false`: no settings are open
/// in this window.
pub fn open_section(section: ServerSection, window: &mut Window, cx: &mut gpui::App) -> bool {
    let id = window.window_handle().window_id();
    let host = cx
        .try_global::<OpenHosts>()
        .and_then(|h| h.0.get(&id))
        .and_then(gpui::WeakEntity::upgrade);
    match host {
        // A way out like the nav's (review focus 1): Keep editing hands the focus back to where the person was.
        Some(host) => {
            host.update(cx, |v, cx| {
                v.ask(Dest::Section(SectionId::Server(section)), window, cx)
            });
            true
        }
        None => false,
    }
}

/// The "Releases channel" row (and its confirm) of this window's server settings on `community`, for the Bot page
/// (Task 20): it left Channels. `None`: no settings of that server are open in this window (or none have drawn yet).
///
/// It reads and updates the host [`ServerSettingsView`]'s body entity, so call it from the render of a child entity
/// (the Bot page's own view), never synchronously inside `ServerSettingsView::render`, where the host is already being
/// updated and reading it would panic.
pub fn releases_row(
    community: CommunityId,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Option<gpui::AnyElement> {
    let id = window.window_handle().window_id();
    let host = cx
        .try_global::<OpenHosts>()
        .and_then(|h| h.0.get(&id))
        .and_then(gpui::WeakEntity::upgrade)?;
    let body = host.read(cx).body.clone();
    if body.read(cx).community() != community {
        return None;
    }
    Some(body.update(cx, |b, cx| {
        b.follow_releases_name(window, cx);
        gpui::div()
            .child(b.releases_row(cx))
            .child(b.releases_dialog(cx))
            .into_any_element()
    }))
}

/// Automation (`emoji-sim pick`): the Emoji section of this window's server settings takes `bytes` as the file the system's
/// picker returned, named `name`, and opens its add dialog on it. Its Save then records, as a test's does: a fixture has
/// no client.
#[cfg(feature = "automation")]
pub fn simulate_emoji_pick(
    name: String,
    bytes: Vec<u8>,
    window: &mut Window,
    cx: &mut gpui::App,
) -> Result<(), String> {
    let id = window.window_handle().window_id();
    let host = cx
        .try_global::<OpenHosts>()
        .and_then(|h| h.0.get(&id))
        .and_then(gpui::WeakEntity::upgrade)
        .ok_or("no server settings are open")?;
    let body = host.read(cx).body.clone();
    body.update(cx, |b, cx| {
        let test = Rc::new(super::emoji::TestEmoji::default());
        *test.picked.borrow_mut() = Some((name, bytes));
        b.set_test_emoji(test);
        b.emoji_choose(window, cx);
    });
    Ok(())
}

impl Render for ServerSettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        if std::mem::take(&mut self.pending_announce) {
            dilla_desktop_ui::a11y::announce(t("settingsRedesign.access.changed"), window, cx);
        }
        let me = cx.entity().downgrade();
        let hosts = &mut cx.default_global::<OpenHosts>().0;
        hosts.retain(|_, h| h.upgrade().is_some());
        hosts.insert(window.window_handle().window_id(), me);
        // The last drawn frame keeps these settings until the window draws again: release lets go of their client at
        // once (review M5).
        if let Some(client) = self.client.clone() {
            crate::release::hold(
                &client,
                &cx.entity(),
                |v: &mut Self, cx| {
                    v.client = None;
                    v.body.update(cx, |b, cx| b.sync(Arc::default(), None, cx));
                },
                cx,
            );
        }
        self.window = Some(window.window_handle());
        self.pin_requested();
        let active = self.active();
        // Another section on show lets go of the last one's draft, whoever attached it (this view or a slot section).
        if self.shown != active {
            self.workspace.borrow_mut().detach();
            self.attached = None;
            self.shown = active;
        }
        // The Overview and New members keep drafts: each registers with the workspace while it is open.
        let mut ws = self.workspace.borrow_mut();
        match active {
            Some(ServerSection::Overview) => {
                let draft = self.body.read(cx).overview.clone();
                if self.attached.is_none() {
                    ws.attach(Box::new(OverviewSection(draft.clone())));
                    self.attached = active;
                }
                let d = draft.borrow();
                ws.publish(Flags {
                    dirty: d.dirty(),
                    busy: d.busy,
                    can_save: d.dirty(),
                });
            }
            // New members: the Welcome page's draft and the Join role page's, each as its section had it, in one
            // workspace section ([`NewMembersSection`]).
            Some(ServerSection::NewMembers) => {
                let (welcome, join) = {
                    let b = self.body.read(cx);
                    (b.welcome.clone(), b.join_role.clone())
                };
                let (enabled, can_manage, channels, name) =
                    welcome_inputs(&self.state, self.community);
                self.welcome_fallback.set(channels.first().map(|c| c.0));
                if self.attached.is_none() {
                    ws.attach(Box::new(NewMembersSection {
                        welcome: WelcomeSection {
                            draft: welcome.clone(),
                            fallback: self.welcome_fallback.clone(),
                        },
                        join: JoinRoleSection(join.clone()),
                        parts: self.new_members.clone(),
                    }));
                    self.attached = active;
                }
                let inputs = WelcomeInputs {
                    enabled,
                    can_manage,
                    channels: &channels,
                    server_name: &name,
                };
                let (w, j) = (welcome.borrow(), join.borrow());
                let parts = NewMembersParts {
                    welcome_save: w.can_save(&inputs),
                    join_save: j.can_save(),
                    welcome_dirty: w.dirty(&name),
                    join_dirty: j.dirty(),
                };
                self.new_members.set(parts);
                // A save that came back refused is the draft bar's failed state, which stands for the old status lines
                // (ignored unless a save of this section is landing). An unanswered one is not: the Bot may have
                // applied it, so the page says so beside its Retry, and the bar goes back to the draft.
                if w.pending.is_none() && !j.busy && (w.error.is_some() || j.error.is_some()) {
                    ws.save_failed();
                }
                ws.publish(Flags {
                    dirty: parts.welcome_dirty || parts.join_dirty,
                    busy: w.pending.is_some() || j.busy,
                    can_save: parts.can_save(),
                });
            }
            _ => {}
        }
        drop(ws);

        let access = dilla_client::state::server_admin::access_in(&self.state, self.community);
        let nav = self.nav(active, cx);
        let search_view = cx.entity().downgrade();
        let (input_view, key_view) = (search_view.clone(), search_view.clone());
        let field = host::search_field(
            self.search.query(),
            move |q, window, app| {
                let _ = input_view.update(app, |this, cx| this.search_input(q, window, cx));
            },
            move |key, window, app| {
                SearchKey::of(key).is_some_and(|k| {
                    key_view
                        .update(app, |this, cx| this.search_key(k, window, cx))
                        .unwrap_or(false)
                })
            },
        );
        let draft = self.draft_bar(cx);
        let view = cx.entity().downgrade();
        let (close_view, switch_view, call_view, escape_view) =
            (view.clone(), view.clone(), view.clone(), view);
        let server = host::server_name(&self.state, self.community);
        let mut frame = SettingsFrame::new("server-settings", t("settings.close"))
            .title(active.map_or_else(
                || t("admin.title").to_owned(),
                |s| settings_map::label(SectionId::Server(s), access.owner).to_owned(),
            ))
            .top_inset(host::side_top_inset(window, cx))
            .identity(host::server_identity(
                &self.state,
                self.community,
                window,
                cx,
            ))
            .audience(host::audience_switch(
                server.is_some(),
                self.runs_host(),
                Audience::Server,
                move |a, window, app| {
                    let _ =
                        switch_view.update(app, |this, cx| this.ask(Dest::Audience(a), window, cx));
                },
            ))
            .search(field)
            .nav(nav)
            .wide(active.is_some_and(model::wide))
            .on_close(move |window, app| {
                let _ = close_view.update(app, |this, cx| this.ask(Dest::Close, window, cx));
            })
            .on_escape(move |window, app| {
                escape_view
                    .update(app, |this, cx| {
                        let used = host::escape_search(&mut this.search, window, cx);
                        cx.notify();
                        used
                    })
                    .unwrap_or(false)
            });
        if let Some(bar) = host::call_bar(&self.state, move |window, app| {
            let _ = call_view.update(app, |this, cx| this.ask(Dest::Call, window, cx));
        }) {
            frame = frame.call_bar(bar);
        }
        if let Some(draft) = draft {
            frame = frame.draft_bar(draft);
        }
        // Design §9 "Access changed": the info banner at the top of the first section still allowed.
        if self.access_banner && active.is_some() {
            frame = frame.child(host::access_changed());
        }
        match active {
            None => {
                frame = frame.child(
                    div()
                        .child(dilla_desktop_ui::text::line(
                            t("admin.loading"),
                            dilla_desktop_ui::tokens::text::SM,
                            dilla_desktop_ui::text::root_line_height(
                                dilla_desktop_ui::tokens::text::SM,
                            ),
                            dilla_desktop_ui::tokens::color::FG_3,
                        ))
                        .into_any_element(),
                );
            }
            Some(section) if owned(section) => {
                self.body.update(cx, |b, _| b.show(section));
                frame = frame.child(self.body.clone().into_any_element());
            }
            Some(section) => {
                // A slot section (Members, Roles, Bot, Music, …) gets this view's guard, as the user host's sections get
                // theirs: its drafts are held behind the same prompt.
                let ctx = SlotCx {
                    state: self.state.clone(),
                    client: self.client.clone(),
                    community: Some(self.community),
                    channel: None,
                    clock: self.clock,
                    workspace: Some(self.workspace.clone()),
                    composer: None,
                };
                self.handed = ctx.workspace.clone();
                let view = crate::slots::settings_sections()
                    .into_iter()
                    .find(|e| e.id == SectionId::Server(section))
                    .map(|e| (e.view)(SectionId::Server(section), &ctx, window, cx));
                if let Some(view) = view {
                    frame = frame.child(view);
                }
            }
        }
        div()
            .id("server-settings-root")
            .track_focus(&self.focus)
            .size_full()
            .child(host::FocusMemory::watch(cx.entity(), |v: &mut Self| {
                &mut v.pointer
            }))
            .capture_key_down(cx.listener(|v, _: &gpui::KeyDownEvent, _, _| v.pointer.key_down()))
            // Tab and Shift+Tab walk the settings as they walk the shell (`crate::screens::bind_keys`).
            .on_action(|_: &crate::screens::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::screens::FocusPrevious, window, cx| window.focus_prev(cx))
            .child(frame)
            .child(self.prompt(cx))
    }
}

/// The sections this area draws itself.
fn owned(section: ServerSection) -> bool {
    matches!(
        section,
        ServerSection::Overview
            | ServerSection::Channels
            | ServerSection::Emoji
            | ServerSection::Invites
            | ServerSection::NewMembers
            | ServerSection::Danger
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    type Parts = (
        NewMembersSection,
        Rc<RefCell<WelcomeDraft>>,
        Rc<RefCell<JoinRoleDraft>>,
    );

    fn section(parts: NewMembersParts) -> Parts {
        let welcome: Rc<RefCell<WelcomeDraft>> = Rc::default();
        let join: Rc<RefCell<JoinRoleDraft>> = Rc::default();
        let s = NewMembersSection {
            welcome: WelcomeSection {
                draft: Rc::clone(&welcome),
                fallback: Rc::default(),
            },
            join: JoinRoleSection(Rc::clone(&join)),
            parts: Rc::new(std::cell::Cell::new(parts)),
        };
        (s, welcome, join)
    }

    /// The settings redesign's New members holds the Welcome and Join role drafts: Save sends each part that can be
    /// saved, as its own section did, and nothing while a changed part cannot be (no half save).
    #[test]
    fn new_members_saves_each_part_on_its_own_draft() {
        let join_only = NewMembersParts {
            join_save: true,
            join_dirty: true,
            ..NewMembersParts::default()
        };
        assert!(join_only.can_save());
        let (mut s, welcome, join) = section(join_only);
        assert!(s.save());
        assert!(join.borrow().save_requested, "the join role is sent");
        assert!(
            !welcome.borrow().save_requested,
            "the untouched Welcome is not"
        );

        let both = NewMembersParts {
            welcome_save: true,
            welcome_dirty: true,
            ..join_only
        };
        let (mut s, welcome, join) = section(both);
        s.save();
        assert!(welcome.borrow().save_requested && join.borrow().save_requested);

        // A changed Welcome that cannot be saved (no channel, say) holds Save for both.
        let held = NewMembersParts {
            welcome_save: false,
            welcome_dirty: true,
            ..join_only
        };
        assert!(!held.can_save());
        assert!(!NewMembersParts::default().can_save(), "nothing to save");

        // Review fix 1: a never-configured Welcome's filled-in default (savable, no change of the person's) is not sent
        // when only the join role changed ...
        let default_welcome = NewMembersParts {
            welcome_save: true,
            welcome_dirty: false,
            ..join_only
        };
        assert!(default_welcome.can_save());
        let (mut s, welcome, join) = section(default_welcome);
        s.save();
        assert!(join.borrow().save_requested, "the join role is sent");
        assert!(
            !welcome.borrow().save_requested,
            "no Welcome config the person never asked for"
        );
        // ... but is, as before the merge, when Save is for it alone.
        let (mut s, welcome, _) = section(NewMembersParts {
            welcome_save: true,
            ..NewMembersParts::default()
        });
        s.save();
        assert!(welcome.borrow().save_requested);
    }

    /// Reset with only the join role changed puts the saved role back and leaves the Welcome page as it is (an unsaved
    /// default form stays read); with the Welcome changed too, the Welcome page resets as its own Reset did.
    #[test]
    fn new_members_reset_with_only_the_join_role_changed() {
        use dilla_client::state::roles::RoleId;

        use super::super::body::JoinRoleSetting;
        let saved: Option<RoleId> = Some([5; 16]);
        let seed = |welcome: &Rc<RefCell<WelcomeDraft>>, join: &Rc<RefCell<JoinRoleDraft>>| {
            let mut w = welcome.borrow_mut();
            w.loaded = true;
            w.template = "typed".to_owned();
            let mut j = join.borrow_mut();
            j.loaded = Some(Some(JoinRoleSetting {
                role: saved,
                installation: [4; 16],
            }));
            j.value = None;
        };
        let join_only = NewMembersParts {
            join_save: true,
            join_dirty: true,
            ..NewMembersParts::default()
        };
        let (mut s, welcome, join) = section(join_only);
        seed(&welcome, &join);
        s.reset();
        assert_eq!(join.borrow().value, saved, "the saved role again");
        assert!(welcome.borrow().loaded, "the Welcome form stays read");
        assert_eq!(welcome.borrow().template, "typed", "and untouched");

        let (mut s, welcome, join) = section(NewMembersParts {
            welcome_dirty: true,
            ..join_only
        });
        seed(&welcome, &join);
        s.reset();
        assert_eq!(join.borrow().value, saved);
        assert_ne!(welcome.borrow().template, "typed", "the Welcome page reset");
    }
}
