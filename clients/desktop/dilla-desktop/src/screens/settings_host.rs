//! The settings hosts' shared frame (plan 2026-12-17 Task 5, README §1–§4) and the user settings host.
//!
//! Two hosts draw the one redesigned frame: [`UserSettingsHost`] draws You (`/settings/<section>`) and, for the people who
//! run the host, the Host side (`/settings/host/<section>`); `server_settings::ServerSettingsView` draws one server. Both
//! put in the side column the identity block, the audience switch ("You" | "Server" | "Host": no "Server" with none open,
//! ruling R7, and no "Host" for everybody who does not run it), the nav of their audience alone (the section
//! map's groups, `settings_map`) and, for You, the version line; in the pane the return-to-call bar while a call runs,
//! the section, and the floating draft bar over it. The pieces both hosts draw live here.
//!
//! **The guard.** Each host owns one [`SettingsWorkspace`] (`Workspace<Dest>`) and hands it to every section it draws,
//! its own and the slot sections alike (`SlotCx::workspace` is always `Some` in a host). Every way out of the open
//! section (a nav item, the close button, Escape, the audience switch, Return to call, a settings route from the app)
//! goes through [`Workspace::request`], so a dirty draft asks "Discard unsaved changes?" first.
//!
//! **The Host side** is there while the host says that this account runs it (`AppState::reports.host_admin`). When it stops
//! saying so, the side goes at once with everything it showed, its unsaved draft included, and You is back; nothing is
//! asked, as in a server's settings when the access there goes (ruling R5). One case waits for the person: the host refused
//! the Reports page while it was open. The page then holds nothing and says so (board q04), and the side goes when it is left.
//!
//! **Search** (README §8). The field between the switch and the nav searches every audience at once
//! ([`settings_index::search_all`]): while it has text, the results replace the nav. Enter (in the field, on the first
//! result) or a chosen result opens its section through the guard and, for a row, brings the row into view, focuses its
//! control and rings it ([`settings_reveal`]). Escape in the field clears it; a second Escape closes the settings, through
//! the guard.
//!
//! **Routes.** The host does not own history: it emits [`SettingsEvent::Navigate`] with the route to show next (the
//! chosen section's `/settings/<id>`, the server's settings for the switch, this device's call, or the route the
//! settings were opened from on close), and the app applies it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext as _, Context, EventEmitter, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, div, px,
};

use dilla_client::features::reports::Held;
use dilla_client::state::{AccountPhase, AppState, ChannelId, CommunityId, MessageId};
use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::settings::footer::{DraftBar, DraftLabels, DraftState};
use dilla_desktop_ui::components::settings::frame::SettingsFrame;
use dilla_desktop_ui::components::settings::group::{Banner, BannerTone};
use dilla_desktop_ui::components::settings::nav::{
    Audience, AudienceSwitch, IdentityBlock, NavItem, NavResult, NavSearch, SettingsNav, side,
};
use dilla_desktop_ui::components::settings::states::SAVED_SHOWN;
use dilla_desktop_ui::components::{Avatar, AvatarShape, AvatarSize, Button, ButtonSize};
use dilla_desktop_ui::text::{line, root_line_height};
use dilla_desktop_ui::tokens::{color, text};

use crate::edit_state::{Nav, Workspace};
use crate::router::{HostSection, Route, ServerSection, UserSection};
use crate::screens::dms::names::dm_title;
use crate::screens::search::settings_index::{self, Access, Found, Section};
use crate::screens::settings_map::{self, NavEntry};
use crate::screens::settings_reveal;
use crate::slots::{self, SectionId, SlotCx};
use crate::strings::{t, tf};

/// Where a request to leave the open section is headed (both hosts).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Dest {
    /// Another section: of this host's audience, or of the other one (that host opens on it).
    Section(SectionId),
    /// Out of the settings, to the route they were opened from.
    Close,
    /// That server's settings, on its first allowed section.
    Server(CommunityId),
    /// That server's settings, on this section (a route from the app names its server).
    ServerSection(CommunityId, ServerSection),
    /// Out of the settings, to this device's call (`screens::voice::call_route`).
    Call,
    /// Out of the settings, to a message in its conversation ([`UserSettingsHost::take_message`]).
    Message(MessageAt),
    /// The audience switch: the other host, on its audience's first allowed section.
    Audience(Audience),
    /// A section opened at a row or a group (a search result, a route with an anchor): of this host's audience (a server
    /// section is the host's open server's), or of the other one (that host opens on it).
    Anchor(SectionId, &'static str),
}

/// A message this device shows, and the thread it is a reply in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageAt {
    pub channel: ChannelId,
    pub seq: u64,
    pub thread: Option<MessageId>,
}

impl MessageAt {
    /// Where a reported message is; `None` while it does not show there, or something else does.
    pub fn of(held: Held) -> Option<Self> {
        match held {
            Held::Shown {
                channel,
                seq,
                thread,
                ..
            }
            | Held::Edited {
                channel,
                seq,
                thread,
                ..
            } => Some(Self {
                channel,
                seq,
                thread,
            }),
            _ => None,
        }
    }
}

/// The guard of the open settings host, as the sections see it.
pub type SettingsWorkspace = Rc<RefCell<Workspace<Dest>>>;

/// Where Keep editing hands the focus back (review focus 1). A key or the app's route leaves the focus where it was, and
/// the prompt gives it back itself when it closes. A pointer click moves the focus to what it pressed (a nav item, the
/// close button, a tab) before its handler asks to leave, so a host remembers what had the focus when the pointer went
/// down and, when the request opens the prompt, focuses that again at once: the prompt then opens over the field the
/// person was typing in, and Keep editing hands the focus back to it.
#[derive(Default)]
pub struct FocusMemory {
    /// What had the focus when the pointer last went down; a key press forgets it (that way out moved nothing).
    pressed: Option<gpui::FocusHandle>,
}

impl FocusMemory {
    /// A window-level watch of pointer presses for `host`'s memory (`get` finds it), as a `canvas` for the host's root to
    /// add. Window-level, not the root's `capture_any_mouse_down`: the frame occludes the root, whose hitbox is then never
    /// hovered.
    pub fn watch<V: 'static>(
        host: gpui::Entity<V>,
        get: fn(&mut V) -> &mut FocusMemory,
    ) -> impl IntoElement {
        gpui::canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let host = host.clone();
                window.on_mouse_event(move |_: &gpui::MouseDownEvent, phase, window, cx| {
                    if phase == gpui::DispatchPhase::Capture {
                        let focused = window.focused(cx);
                        host.update(cx, |h, _| get(h).pressed = focused);
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_0()
    }

    /// A key went down: no press is in progress.
    pub fn key_down(&mut self) {
        self.pressed = None;
    }

    /// A request from the frame was answered: when the prompt holds it, the focus goes back to what the press took it
    /// from, before the prompt opens and remembers its opener.
    pub fn answered(&mut self, prompt_open: bool, window: &mut Window, cx: &mut App) {
        if let Some(handle) = self.pressed.take()
            && prompt_open
        {
            window.focus(&handle, cx);
        }
    }
}

/// What the host asks of the app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsEvent {
    Navigate(Route),
}

/// The section's nav glyph (design §2, the settings map's).
pub fn icon(section: UserSection) -> IconName {
    settings_map::you_entries()
        .iter()
        .find(|e| e.section == SectionId::User(section))
        .map_or(IconName::User, |e| e.icon)
}

/// The nav's label of a section (design §2: "Devices & sync", "Voice & audio", …).
pub fn label(section: UserSection) -> &'static str {
    settings_map::label(SectionId::User(section), false)
}

/// A nav item's id: a person's section by its own id, a server's as `server:<id>`, the host's as `host:<id>`.
pub fn item_id(section: SectionId) -> String {
    match section {
        SectionId::User(s) => s.id().to_owned(),
        SectionId::Server(s) => format!("server:{}", s.id()),
        SectionId::Host(s) => format!("host:{}", s.id()),
    }
}

/// The section a nav item's id names.
pub fn section_of(id: &str) -> Option<SectionId> {
    match id.split_once(':') {
        Some(("server", s)) => ServerSection::from_id(s).map(SectionId::Server),
        Some(("host", s)) => HostSection::from_id(s).map(SectionId::Host),
        _ => UserSection::from_id(id).map(SectionId::User),
    }
}

/// The route of a section of the You or the Host side; `None` for a server's, whose route names the server too.
pub fn route_of(section: SectionId) -> Option<Route> {
    match section {
        SectionId::User(s) => Some(Route::Settings(Some(s))),
        SectionId::Host(s) => Some(Route::HostSettings(s)),
        SectionId::Server(_) => None,
    }
}

/// One audience's nav items from the section map: each under its group's heading; the danger entry under none, so the
/// nav draws its rule instead.
pub fn nav_items_of(entries: &[NavEntry], is_owner: bool) -> Vec<NavItem> {
    entries
        .iter()
        .map(|e| {
            let item = NavItem::new(item_id(e.section), settings_map::label(e.section, is_owner))
                .icon(e.icon);
            if e.danger {
                item.danger()
            } else {
                item.group(t(e.group))
            }
        })
        .collect()
}

/// The You nav, in design §2's order and groups.
pub fn nav_items() -> Vec<NavItem> {
    nav_items_of(settings_map::you_entries(), false)
}

/// The server the settings were opened over, while the person is still in it (ruling R7: none, and the switch draws
/// "You" alone).
pub fn open_server(state: &AppState, opened_over: Option<CommunityId>) -> Option<CommunityId> {
    opened_over.filter(|c| state.communities.iter().any(|x| x.id == *c))
}

/// The server's name, as the switch and the identity block show it.
pub fn server_name(state: &AppState, community: CommunityId) -> Option<String> {
    state
        .communities
        .iter()
        .find(|c| c.id == community)
        .map(|c| c.name.clone())
}

/// The Host nav, with the number of open reports once a page of them was read (none open: no number, q02).
fn host_nav_items(open_reports: Option<usize>) -> Vec<NavItem> {
    let mut items = nav_items_of(settings_map::host_entries(), false);
    if let Some(n) = open_reports.filter(|n| *n > 0)
        && let Some(i) = items
            .iter()
            .position(|i| i.id == item_id(SectionId::Host(HostSection::Reports)))
    {
        let said = tf("settingsRedesign.nav.reportsOpen", &[("n", &n.to_string())]);
        items[i] = items[i].clone().count(n, said);
    }
    items
}

/// The host's identity block: its name (the address this app signs in at), and that the person runs it.
fn host_identity(state: &AppState) -> IdentityBlock {
    let name = state
        .diagnostics
        .instance_name
        .clone()
        .unwrap_or_else(|| t("settingsRedesign.audience.host").to_owned());
    IdentityBlock::host(name, t("settingsRedesign.identity.host"))
}

/// The version line under the You nav: "Dilla {version}".
pub fn version_line() -> String {
    tf(
        "settingsRedesign.version.line",
        &[("version", env!("CARGO_PKG_VERSION"))],
    )
}

/// Whose the server settings are, for the identity block's role line: the owner; a moderator (Manage server, Manage
/// roles, Ban, Kick or View audit log); else a member. The string key of the word.
pub fn role_of(state: &AppState, community: CommunityId) -> &'static str {
    let a = state.roles.access_of(community);
    let owner = a.owner
        || state
            .communities
            .iter()
            .any(|c| c.id == community && Some(c.owner) == state.account.user_id);
    if owner {
        "settingsRedesign.identity.role.owner"
    } else if a.administrator
        || a.manage_community
        || a.manage_roles
        || a.ban_members
        || a.kick_members
        || a.view_audit_log
    {
        "settingsRedesign.identity.role.moderator"
    } else {
        "settingsRedesign.identity.role.member"
    }
}

/// The identity block's second line on the server side: "Server settings · {Owner | Moderator | Member}".
pub fn role_line(state: &AppState, community: CommunityId) -> String {
    tf(
        "settingsRedesign.identity.server",
        &[("role", t(role_of(state, community)))],
    )
}

/// The person's identity block: avatar, display name (the own member row's, else the account name) and handle.
pub fn person_identity(state: &AppState, window: &Window, cx: &App) -> IdentityBlock {
    let user = state.account.user_id;
    let name = state
        .members
        .values()
        .flatten()
        .find(|m| Some(m.user_id) == user)
        .map(|m| {
            if m.display.is_empty() {
                m.username.clone()
            } else {
                m.display.clone()
            }
        })
        .unwrap_or_else(|| state.account.username.clone());
    let wid = window.window_handle().window_id();
    let avatar = Avatar::new("settings-identity-avatar", name.clone())
        .size(AvatarSize::Md)
        .picture(user.and_then(|u| {
            crate::screens::avatars::user_picture(
                wid,
                u,
                dilla_client::features::avatars::FetchPriority::Own,
                cx,
            )
        }));
    IdentityBlock::person(avatar, name, format!("@{}", state.account.username))
}

/// The server's identity block: its icon, name and role line.
pub fn server_identity(
    state: &AppState,
    community: CommunityId,
    window: &Window,
    cx: &App,
) -> IdentityBlock {
    let name = server_name(state, community).unwrap_or_default();
    let wid = window.window_handle().window_id();
    let icon = Avatar::new("settings-identity-icon", name.clone())
        .size(AvatarSize::Md)
        .shape(AvatarShape::Server)
        .fill(color::ACCENT)
        .picture(crate::screens::avatars::server_icon(wid, community, cx));
    IdentityBlock::server(icon, name, role_line(state, community))
}

/// The windows that draw the OS's own window buttons: the shipping workspace window, not a test's or a fixture's (which
/// match the web's frame, as the title bar does without `controls`).
#[derive(Default)]
struct ShippingWindows(std::collections::HashSet<gpui::WindowId>);

impl gpui::Global for ShippingWindows {}

/// Marks `window` as the shipping window, whose settings clear the macOS traffic lights ([`side_top_inset`]).
pub fn mark_shipping_window(window: &Window, cx: &mut App) {
    cx.default_global::<ShippingWindows>()
        .0
        .insert(window.window_handle().window_id());
}

/// Room at the side column's top for the macOS traffic lights (Jonas, 2026-12-18, the macOS release build: they covered
/// the identity block). The frame is drawn under the window's transparent title bar, so in the shipping window on macOS
/// the column starts one side gap under the lights ([`crate::MAC_TRAFFIC_LIGHTS`]). Linux and Windows draw their window
/// controls elsewhere, and a fixture draws none: 0.
pub fn side_top_inset(window: &Window, cx: &App) -> f32 {
    let shipping = cx
        .try_global::<ShippingWindows>()
        .is_some_and(|w| w.0.contains(&window.window_handle().window_id()));
    side_top_inset_on(cfg!(target_os = "macos") && shipping)
}

/// [`side_top_inset`] where `mac` says whether the window has the macOS traffic lights.
pub fn side_top_inset_on(mac: bool) -> f32 {
    if !mac {
        return 0.0;
    }
    let (_, top, _, height) = crate::MAC_TRAFFIC_LIGHTS;
    top + height + side::GAP
}

/// The audience switch: "You", "Server" when a server is open (Jonas, 2026-12-18: not its name), and "Host" for the people
/// who run the host; a choice goes through the settings host's guard.
pub fn audience_switch(
    has_server: bool,
    runs_host: bool,
    chosen: Audience,
    on_change: impl Fn(Audience, &mut Window, &mut App) + 'static,
) -> AudienceSwitch {
    AudienceSwitch::new(
        "settings-audience",
        t("settingsRedesign.audience.you"),
        has_server.then(|| SharedString::from(t("settingsRedesign.audience.server"))),
        runs_host.then(|| SharedString::from(t("settingsRedesign.audience.host"))),
        chosen,
    )
    .label(t("settingsRedesign.audience.label"))
    .on_change(on_change)
}

/// The gap between the call bar's dot, its line and its button (states.html `.callbar`: gap 10).
const CALL_BAR_GAP: f32 = 10.0;
/// The call bar's `--ok` dot (`.callbar i`: 7 x 7, round).
const CALL_BAR_DOT: f32 = 7.0;

/// The return-to-call bar's content while this device is in a call ("In a call in {channel}", Return to call); `None`
/// out of one. `on_return` is the host's `Dest::Call` request.
pub fn call_bar(
    state: &AppState,
    on_return: impl Fn(&mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    crate::screens::voice::call_route(state)?;
    let channel = state.voice.call.channel?;
    let place = state
        .channel(channel)
        .map(|c| c.name.clone())
        .or_else(|| state.dms.get(channel).map(|d| dm_title(state, d)))
        .unwrap_or_default();
    let said = tf("settingsRedesign.call.bar", &[("channel", &place)]);
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(CALL_BAR_GAP))
            .w_full()
            .child(
                div()
                    .debug_selector(|| "settings-call-dot".into())
                    .flex_none()
                    .size(px(CALL_BAR_DOT))
                    .rounded_full()
                    .bg(color::OK),
            )
            .child(
                div()
                    .debug_selector(|| "settings-call-text".into())
                    .flex_1()
                    .min_w_0()
                    .child(line(said, text::UI, root_line_height(text::UI), color::FG).ellipsis()),
            )
            .child(
                div()
                    .debug_selector(|| "settings-return-call".into())
                    .flex_none()
                    .child(
                        Button::new("settings-return-call", t("settingsRedesign.call.return"))
                            .size(ButtonSize::SettingsRow)
                            .on_click(move |_, window, cx| on_return(window, cx)),
                    ),
            )
            .into_any_element(),
    )
}

/// The draft bar's state from the guard (README §4): failed, saving or unsaved while the section has a draft; "Saved"
/// while `saved` shows (a save just landed and nothing is left to save); else no bar.
pub fn draft_state<T>(ws: &Workspace<T>, saved: bool) -> Option<DraftState> {
    match ws.footer() {
        Some(f) if f.failed => Some(DraftState::Failed),
        Some(f) if f.busy => Some(DraftState::Saving),
        Some(f) => Some(DraftState::Unsaved {
            can_save: f.save_enabled,
        }),
        None => saved.then_some(DraftState::Saved),
    }
}

/// The draft bar's words.
pub fn draft_labels() -> DraftLabels {
    DraftLabels {
        unsaved: t("settingsRedesign.draft.unsaved").into(),
        saving: t("settingsRedesign.draft.saving").into(),
        saved: t("settingsRedesign.draft.saved").into(),
        failed: t("settingsRedesign.draft.failed").into(),
        reset: t("settings.editing.reset").into(),
        save: t("settings.editing.save").into(),
    }
}

/// The draft bar's "Saved" moment, kept by a host: the save it showed, and whether it still shows.
#[derive(Default)]
pub struct SavedFlash {
    seen: Option<Instant>,
    showing: bool,
}

impl SavedFlash {
    /// Follows the guard each frame: a save that landed with nothing left to save shows "Saved" for [`SAVED_SHOWN`]; an
    /// edit after it hides it. `get` finds this flash in the host, for the timer that ends it. Nothing is announced here:
    /// the draft bar's status is a polite live region, and its change to "Saved" is the one time a reader says it
    /// (review finding 3).
    pub fn follow<V: 'static>(
        &mut self,
        ws: &Workspace<Dest>,
        get: fn(&mut V) -> &mut SavedFlash,
        cx: &mut Context<V>,
    ) -> bool {
        if ws.footer().is_some() {
            self.showing = false;
            return false;
        }
        if let Some(at) = ws.saved_at()
            && self.seen != Some(at)
        {
            self.seen = Some(at);
            self.showing = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(SAVED_SHOWN).await;
                let _ = this.update(cx, |host, cx| {
                    let flash = get(host);
                    if flash.seen == Some(at) {
                        flash.showing = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.showing
    }
}

/// The floating draft bar over the section for `state`, its Reset and Save the host's.
pub fn draft_bar(
    id: &'static str,
    state: DraftState,
    on_reset: impl Fn(&mut Window, &mut App) + 'static,
    on_save: impl Fn(&mut Window, &mut App) + 'static,
) -> DraftBar {
    DraftBar::new(id)
        .labels(draft_labels())
        .state(state)
        .on_reset(on_reset)
        .on_save(on_save)
}

/// Design §9 "Access changed": the info banner at the top of the section a person was moved to.
pub fn access_changed() -> Banner {
    moved_on(t("settingsRedesign.access.changed"))
}

/// [`access_changed`] with the words of what moved the person.
fn moved_on(words: &'static str) -> Banner {
    Banner::new("access-changed", BannerTone::Info, words)
}

/// Whether `dest` is the Host side, or a place on it.
pub fn leads_to_host_side(dest: &Dest) -> bool {
    matches!(
        dest,
        Dest::Audience(Audience::Host)
            | Dest::Section(SectionId::Host(_))
            | Dest::Anchor(SectionId::Host(_), _)
    )
}

/// The unsaved-changes prompt of a host's guard (always in the tree, so closing hands the focus back).
pub fn leave_prompt(
    id: &'static str,
    ws: &Workspace<Dest>,
    on_keep: impl Fn(&mut Window, &mut App) + 'static,
    on_discard: impl Fn(&mut Window, &mut App) + 'static,
) -> ConfirmDialog {
    let prompt = ws.prompt();
    ConfirmDialog::new(
        id,
        prompt.map_or(t("settings.editing.leaveTitle"), |p| p.title),
        prompt.map_or(t("settings.editing.leaveBody"), |p| p.body),
        prompt.map_or(t("settings.editing.discard"), |p| p.confirm_label),
        prompt.map_or(t("settings.editing.discard"), |p| p.confirm_label),
        prompt.map_or(t("settings.editing.keepEditing"), |p| p.cancel_label),
    )
    .open(prompt.is_some())
    .tone(Tone::Accent)
    .on_close(on_keep)
    .on_confirm(on_discard)
}

/// The search in the frame a host keeps (README §8): the query as typed.
#[derive(Default)]
pub struct FrameSearch {
    query: String,
}

impl FrameSearch {
    pub fn query(&self) -> &str {
        &self.query
    }

    /// Whether the field has text (the results replace the nav).
    pub fn active(&self) -> bool {
        !self.query.trim().is_empty()
    }

    /// The field's text changed.
    pub fn set(&mut self, query: &str) {
        query.clone_into(&mut self.query);
    }

    /// Escape in the field: clears it; `false` when it was empty already (the Escape then closes the settings).
    pub fn clear(&mut self) -> bool {
        let had = !self.query.is_empty();
        self.query.clear();
        had
    }

    /// What the query finds in every audience: `server` is the open server's name and the person's access there.
    pub fn results(&self, server: Option<(&str, &Access)>, runs_host: bool) -> Vec<Found> {
        settings_index::search_all(&self.query, server, runs_host)
    }
}

/// The count heading over the results: "1 result", "{n} results".
pub fn count_heading(n: usize) -> String {
    if n == 1 {
        t("settingsRedesign.search.results.one").to_owned()
    } else {
        tf(
            "settingsRedesign.search.results.other",
            &[("n", &n.to_string())],
        )
    }
}

/// A result's id in the nav: its audience, section and anchor (`user:voice:voice-test`).
pub fn result_id(f: &Found) -> String {
    let section = match f.section {
        Section::User(s) => format!("user:{}", s.id()),
        Section::Server(s) => format!("server:{}", s.id()),
        Section::Host(s) => format!("host:{}", s.id()),
    };
    format!("{section}:{}", f.anchor.unwrap_or(""))
}

/// Where opening a result goes: its section, at its row when it names one.
pub fn dest_of(f: &Found) -> Dest {
    let section = match f.section {
        Section::User(s) => SectionId::User(s),
        Section::Server(s) => SectionId::Server(s),
        Section::Host(s) => SectionId::Host(s),
    };
    match f.anchor {
        Some(anchor) => Dest::Anchor(section, anchor),
        None => Dest::Section(section),
    }
}

/// The results in the nav's place: the count heading and one link per result (label over breadcrumb).
pub fn nav_results(nav: SettingsNav, results: &[Found]) -> SettingsNav {
    nav.results(
        count_heading(results.len()),
        results
            .iter()
            .map(|f| NavResult {
                id: result_id(f).into(),
                label: f.label.clone().into(),
                crumb: f.breadcrumb.clone().into(),
            })
            .collect(),
    )
}

/// What the person hears when the results change: the count, or the empty sentence.
pub fn results_said(results: &[Found]) -> String {
    if results.is_empty() {
        t("settingsRedesign.search.empty").to_owned()
    } else {
        count_heading(results.len())
    }
}

/// The empty result (README §8): "No matching settings. Try a setting name, such as notifications or voice." in the
/// nav's place.
pub fn search_empty() -> AnyElement {
    let said = t("settingsRedesign.search.empty");
    div()
        .debug_selector(|| "settings-search-empty".to_owned())
        .px(px(SEARCH_EMPTY_PAD_X))
        .child(dilla_desktop_ui::a11y::paragraph(
            said,
            div()
                .flex()
                .flex_col()
                .children(dilla_desktop_ui::text::paragraph(
                    said,
                    text::SM,
                    dilla_desktop_ui::text::line_height(text::SM, 1.5),
                    color::FG_3,
                    side::WIDTH - 1.0 - 2.0 * side::PAD_X - 2.0 * SEARCH_EMPTY_PAD_X,
                )),
        ))
        .into_any_element()
}

/// The empty sentence's inset: the results' own (METRICS.md "Search result", 10).
const SEARCH_EMPTY_PAD_X: f32 = 10.0;

/// The search field (README §8, "Search settings"): `on_input` hears each edit, `on_key` each key (true: used).
pub fn search_field(
    query: &str,
    on_input: impl Fn(&str, &mut Window, &mut App) + 'static,
    on_key: impl Fn(&gpui::Keystroke, &mut Window, &mut App) -> bool + 'static,
) -> NavSearch {
    NavSearch::new(
        "settings-search",
        query.to_owned(),
        t("settingsRedesign.search.placeholder"),
    )
    .on_input(on_input)
    .on_key(on_key)
}

/// Escape that reached the frame (README §0: a menu first, then the search, then the settings): while the search has
/// text it is cleared and the focus goes back into its field (from a result, say); `false` otherwise, and the settings
/// close.
pub fn escape_search(search: &mut FrameSearch, window: &mut Window, cx: &mut App) -> bool {
    if !search.clear() {
        return false;
    }
    dilla_desktop_ui::components::settings::nav::focus_nav_search(window, cx);
    true
}

/// The keys the field uses: Escape (clear, when there is text) and Enter (open the first result).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchKey {
    Escape,
    Enter,
}

impl SearchKey {
    pub fn of(key: &gpui::Keystroke) -> Option<Self> {
        if key.modifiers.modified() {
            return None;
        }
        match key.key.as_str() {
            "escape" => Some(Self::Escape),
            "enter" => Some(Self::Enter),
            _ => None,
        }
    }
}

/// Opening a row of `section`: the roles editor first opens the group that holds it (README §8b, Task 18's hook).
pub fn prepare_anchor(section: SectionId, anchor: &str, window: gpui::WindowId, cx: &mut App) {
    if section == SectionId::Server(ServerSection::Roles) {
        crate::screens::members::roles::open_for_anchor(window, anchor, cx);
    }
}

/// The settings of You and, for the people who run the host, of the Host side.
pub struct UserSettingsHost {
    /// The You side's section: the one on show, or the one the Host side goes back to.
    section: UserSection,
    /// The Host side's section, while that side is on show. Only [`Self::show`] and [`Self::leave_host_side`] set it.
    host_section: Option<HostSection>,
    /// How many reports are open, as the Reports page read them; gone when the Host side is left.
    open_reports: Option<usize>,
    /// Why the Host side is not there any more: said at the top of the section, until the next one is opened.
    moved_on: Option<&'static str>,
    /// The Host side was taken away, or did not open, since the last frame: the next one says why and finds the focus.
    host_side_lost: bool,
    /// The message the settings were left for.
    message: Option<MessageAt>,
    /// The way out that is being taken was the switch: the side that opens has the keyboard on its tab.
    by_switch: bool,
    /// The route to return to on close (`/settings`'s `from`; the root when it was opened cold).
    from: Route,
    ctx: SlotCx,
    workspace: SettingsWorkspace,
    /// The host's root: it holds the focus when it opens, so Tab and the frame's keys reach it.
    focus: gpui::FocusHandle,
    /// The guard the last render handed its section in `SlotCx::workspace` (always this host's own).
    handed: Option<SettingsWorkspace>,
    /// The server the settings were opened over, if any: the switch's other audience.
    opened_over: Option<CommunityId>,
    saved: SavedFlash,
    pointer: FocusMemory,
    search: FrameSearch,
    /// The window the host draws in (its first frame records it): a row is opened there.
    window: Option<gpui::AnyWindowHandle>,
}

impl EventEmitter<SettingsEvent> for UserSettingsHost {}

impl gpui::Focusable for UserSettingsHost {
    fn focus_handle(&self, _cx: &gpui::App) -> gpui::FocusHandle {
        self.focus.clone()
    }
}

impl UserSettingsHost {
    /// `section` is `None` for `/settings`, which opens Profile (the You list's first).
    pub fn new(
        section: Option<UserSection>,
        from: Option<Route>,
        ctx: SlotCx,
        cx: &mut Context<Self>,
    ) -> Self {
        let workspace: SettingsWorkspace = Rc::new(RefCell::new(Workspace::new()));
        Self {
            section: section.unwrap_or(UserSection::Profile),
            host_section: None,
            open_reports: None,
            moved_on: None,
            host_side_lost: false,
            message: None,
            by_switch: false,
            from: from.unwrap_or(Route::Root),
            ctx,
            workspace,
            focus: cx.focus_handle(),
            handed: None,
            opened_over: None,
            saved: SavedFlash::default(),
            pointer: FocusMemory::default(),
            search: FrameSearch::default(),
            window: None,
        }
    }

    /// The server the settings were opened over: the switch offers it.
    pub fn set_opened_over(&mut self, community: Option<CommunityId>) {
        self.opened_over = community;
    }

    /// The You side's section, also while the Host side is on show ([`Self::shown`]).
    pub fn section(&self) -> UserSection {
        self.section
    }

    /// The section on show.
    pub fn shown(&self) -> SectionId {
        self.host_section
            .map_or(SectionId::User(self.section), SectionId::Host)
    }

    /// Whether this account runs the host, as the host last said.
    fn runs_host(&self) -> bool {
        self.ctx.state.reports.host_admin
    }

    /// The server the switch offers (the one the settings were opened over, while the person is in it).
    pub fn open_server(&self) -> Option<CommunityId> {
        open_server(&self.ctx.state, self.opened_over)
    }

    /// The open server's name and the person's access there, for the search.
    fn search_server(&self) -> Option<(String, Access)> {
        let community = self.open_server()?;
        Some((
            server_name(&self.ctx.state, community)?,
            crate::screens::search::settings_access(&self.ctx.state, community),
        ))
    }

    /// What the search field holds.
    pub fn search_query(&self) -> &str {
        self.search.query()
    }

    /// What the search finds now (empty while the field is).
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
            dilla_desktop_ui::a11y::announce(results_said(&self.search_results()), window, cx);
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
                    let dest = dest_of(f);
                    self.ask(dest, window, cx);
                    true
                }
                None => false,
            },
        }
    }

    /// A result was chosen (a click, or Enter on it): its section, through the guard.
    fn open_result(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(f) = self.search_results().iter().find(|f| result_id(f) == id) {
            let dest = dest_of(f);
            self.ask(dest, window, cx);
        }
    }

    /// Opens `anchor`'s row once its section draws (scroll, focus, ring).
    fn reveal(&self, section: SectionId, anchor: &'static str, cx: &mut Context<Self>) {
        if let Some(window) = self.window {
            prepare_anchor(section, anchor, window.window_id(), cx);
            settings_reveal::request(window, anchor, cx);
        }
    }

    /// The client's newest state, for the sections (the app hands each one in while the host shows).
    pub fn set_state(&mut self, state: std::sync::Arc<AppState>, cx: &mut Context<Self>) {
        self.ctx.state = state;
        let told =
            self.host_section == Some(HostSection::Reports) && self.ctx.state.reports.refused;
        if self.host_section.is_some() && !self.runs_host() && !told {
            self.leave_host_side(cx);
        }
        cx.notify();
    }

    /// The account does not run the host any more: You is back, and nothing that the Host side showed is left. A draft or
    /// a question that was open there goes unasked.
    fn leave_host_side(&mut self, cx: &mut Context<Self>) {
        {
            let mut ws = self.workspace.borrow_mut();
            ws.clear();
            ws.detach();
        }
        self.leave_section(cx);
        self.host_section = None;
        self.saved = SavedFlash::default();
        self.pointer = FocusMemory::default();
        self.say_why_no_host_side();
        cx.emit(SettingsEvent::Navigate(Route::Settings(Some(self.section))));
    }

    /// The Host side went, or is not there to open: the next frame says why, and looks after the focus. A device that was
    /// signed out says that; an account that stopped has nothing to say about its access.
    fn say_why_no_host_side(&mut self) {
        self.moved_on = match self.ctx.state.account.phase {
            AccountPhase::Revoked => Some(t("boot.revoked.status")),
            AccountPhase::Failed => None,
            _ => Some(t("settingsRedesign.access.changed")),
        };
        self.host_side_lost = true;
    }

    /// The section on show is left: the Reports page forgets its reports now, and the nav their number.
    fn leave_section(&mut self, cx: &mut Context<Self>) {
        if self.host_section == Some(HostSection::Reports) {
            self.open_reports = None;
            if let Some(window) = self.window {
                crate::screens::host_reports::forget(window.window_id(), cx);
            }
        }
    }

    /// The message the settings were just left for, once.
    pub fn take_message(&mut self) -> Option<MessageAt> {
        self.message.take()
    }

    /// Whether the way out this host just took was the switch (the app asks when it opens the other side).
    pub fn left_by_switch(&self) -> bool {
        self.by_switch
    }

    pub fn workspace(&self) -> SettingsWorkspace {
        self.workspace.clone()
    }

    /// The guard the last render put in its section's `SlotCx::workspace` (`None` before the first frame).
    pub fn handed_workspace(&self) -> Option<SettingsWorkspace> {
        self.handed.clone()
    }

    /// Leaves the open section for `dest` unless the guard holds it behind the prompt.
    pub fn request(&mut self, dest: Dest, cx: &mut Context<Self>) {
        let outcome = self.workspace.borrow_mut().request(dest);
        match outcome {
            Nav::Go(dest) => self.go(dest, cx),
            Nav::Prompt => cx.notify(),
        }
    }

    /// A way out the frame offers (nav, switch, close, call bar): `request`, and when the prompt holds it, the focus the
    /// click took goes back to where the person was editing.
    fn ask(&mut self, dest: Dest, window: &mut Window, cx: &mut Context<Self>) {
        self.request(dest, cx);
        let held = self.workspace.borrow().prompt().is_some();
        self.pointer.answered(held, window, cx);
    }

    /// Leaves for another host: the section's draft is let go and the app opens `route`.
    fn leave_for(&mut self, route: Route, cx: &mut Context<Self>) {
        self.leave_section(cx);
        self.workspace.borrow_mut().detach();
        cx.emit(SettingsEvent::Navigate(route));
    }

    /// Shows a section of You or of the Host side; the section before it lets go of its draft.
    fn show(&mut self, to: SectionId, cx: &mut Context<Self>) {
        let Some(route) = route_of(to).filter(|_| to != self.shown()) else {
            return;
        };
        match to {
            SectionId::User(section) => {
                self.leave_section(cx);
                self.section = section;
                self.host_section = None;
            }
            // Asked for before the flag went, or by a route: only the people who run the host get there.
            SectionId::Host(_) if !self.runs_host() => return,
            SectionId::Host(section) => self.host_section = Some(section),
            SectionId::Server(_) => return,
        }
        self.workspace.borrow_mut().detach();
        self.moved_on = None;
        cx.emit(SettingsEvent::Navigate(route));
    }

    fn go(&mut self, dest: Dest, cx: &mut Context<Self>) {
        self.by_switch = matches!(dest, Dest::Audience(_));
        match dest {
            Dest::Section(section @ (SectionId::User(_) | SectionId::Host(_))) => {
                self.show(section, cx)
            }
            Dest::Section(SectionId::Server(section)) => {
                if let Some(community) = open_server(&self.ctx.state, self.opened_over) {
                    self.leave_for(
                        Route::ServerSettings {
                            community,
                            section: Some(section),
                        },
                        cx,
                    );
                }
            }
            Dest::Close => self.leave_for(self.from.clone(), cx),
            Dest::Message(at) => {
                let state = &self.ctx.state;
                let route = match state.dms.get(at.channel) {
                    Some(_) => Some(Route::Dm(at.channel)),
                    None => state.channel(at.channel).map(|c| Route::Channel {
                        community: c.community_id,
                        channel: Some(c.id),
                    }),
                };
                if let Some(route) = route {
                    self.message = Some(at);
                    self.leave_for(route, cx);
                }
            }
            Dest::Call => {
                if let Some(route) = crate::screens::voice::call_route(&self.ctx.state) {
                    self.leave_for(route, cx);
                }
            }
            Dest::Server(community) => self.leave_for(
                Route::ServerSettings {
                    community,
                    section: None,
                },
                cx,
            ),
            Dest::ServerSection(community, section) => self.leave_for(
                Route::ServerSettings {
                    community,
                    section: Some(section),
                },
                cx,
            ),
            Dest::Audience(Audience::Server) => {
                if let Some(community) = open_server(&self.ctx.state, self.opened_over) {
                    self.leave_for(
                        Route::ServerSettings {
                            community,
                            section: None,
                        },
                        cx,
                    );
                }
            }
            Dest::Audience(Audience::You) => self.show(SectionId::User(self.section), cx),
            Dest::Audience(Audience::Host) => self.show(SectionId::Host(HostSection::Reports), cx),
            Dest::Anchor(section, anchor) => {
                // A row of another side opens only while that side is there (as the switch does).
                let there = match section {
                    SectionId::User(_) => true,
                    SectionId::Server(_) => self.open_server().is_some(),
                    SectionId::Host(_) => self.runs_host(),
                };
                if there {
                    self.reveal(section, anchor, cx);
                }
                return self.go(Dest::Section(section), cx);
            }
        }
        cx.notify();
    }

    /// Discard changes (the prompt's confirm): the draft resets and the oldest waiting way out goes through.
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        let waiting = self.workspace.borrow_mut().discard();
        // The oldest request wins, as in the web's `confirmation`.
        if let Some(dest) = waiting.into_iter().next() {
            // The right may have gone while the question was open.
            if leads_to_host_side(&dest) && !self.runs_host() {
                self.say_why_no_host_side();
            } else {
                self.go(dest, cx);
            }
        }
        cx.notify();
    }
}

/// The user settings host each window draws (the way `server_settings::open_section` finds its host).
#[derive(Default)]
struct OpenUserHosts(std::collections::HashMap<gpui::WindowId, gpui::WeakEntity<UserSettingsHost>>);

impl gpui::Global for OpenUserHosts {}

/// Shows `section` in this window's user settings, as the nav does: an unsaved draft asks first and Keep editing hands the
/// focus back to where the person was. A link inside a section uses this (Notifications' "Voice & audio", Task 11's
/// button). `false`: no user settings are open in this window.
pub fn open_user_section(section: UserSection, window: &mut Window, cx: &mut gpui::App) -> bool {
    match open_host(window, cx) {
        Some(host) => {
            host.update(cx, |h, cx| {
                h.ask(Dest::Section(SectionId::User(section)), window, cx);
            });
            true
        }
        None => false,
    }
}

/// Closes the settings of this window and shows a message in its conversation.
pub fn go_to_message(at: MessageAt, window: &mut Window, cx: &mut App) {
    if let Some(host) = open_host(window, cx) {
        host.update(cx, |h, cx| h.ask(Dest::Message(at), window, cx));
    }
}

/// The user settings host this window draws.
fn open_host(window: &Window, cx: &App) -> Option<gpui::Entity<UserSettingsHost>> {
    cx.try_global::<OpenUserHosts>()?
        .0
        .get(&window.window_handle().window_id())?
        .upgrade()
}

/// The Reports page of this window read its reports, and `open` of them are open: the nav says so ("Reports, 9 open").
/// `None`: not read. Nothing is kept once the page is no longer on show. Call it from the page's own answer or handler,
/// never from inside the settings host's render.
pub fn set_open_reports(open: Option<usize>, window: &Window, cx: &mut App) {
    if let Some(host) = open_host(window, cx) {
        host.update(cx, |h, cx| {
            if h.host_section == Some(HostSection::Reports) && h.open_reports != open {
                h.open_reports = open;
                cx.notify();
            }
        });
    }
}

impl Render for UserSettingsHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let me = cx.entity().downgrade();
        let hosts = &mut cx.default_global::<OpenUserHosts>().0;
        hosts.retain(|_, h| h.upgrade().is_some());
        hosts.insert(window.window_handle().window_id(), me);
        // The last drawn frame keeps this host until the window draws again: release lets go of its client at once
        // (review M5).
        if let Some(client) = self.ctx.client.clone() {
            crate::release::hold(
                &client,
                &cx.entity(),
                |h: &mut Self, _| {
                    h.ctx.client = None;
                    h.handed = None;
                },
                cx,
            );
        }
        self.window = Some(window.window_handle());
        if std::mem::take(&mut self.host_side_lost) {
            if let Some(words) = self.moved_on {
                dilla_desktop_ui::a11y::announce(words, window, cx);
            }
            // What had the focus may have gone with the side: the keyboard then goes on from the settings' start. Looked
            // at once this frame is drawn, and the question's own hand-back is done.
            let root = self.focus.clone();
            window.defer(cx, move |window, cx| {
                if !root.contains_focused(window, cx) {
                    window.focus(&root, cx);
                }
            });
        }
        let shown = self.shown();
        let on_host_side = self.host_section.is_some();
        let this = cx.entity();
        let (nav_id, items) = if on_host_side {
            ("host-settings-nav", host_nav_items(self.open_reports))
        } else {
            ("user-settings-nav", nav_items())
        };
        let nav = SettingsNav::new(nav_id, items, item_id(shown))
            .label(t("settings.nav.label"))
            .on_select({
                let this = this.clone();
                move |id, window, cx| {
                    if let Some(s) = section_of(id) {
                        this.update(cx, |h, cx| h.ask(Dest::Section(s), window, cx));
                    }
                }
            });
        // While the field has text the results replace the nav (or the empty sentence does).
        let nav = if self.search.active() {
            let results = self.search_results();
            if results.is_empty() {
                search_empty()
            } else {
                let this = this.clone();
                nav_results(nav, &results)
                    .on_result(move |id, window, cx| {
                        this.update(cx, |h, cx| h.open_result(id, window, cx))
                    })
                    .into_any_element()
            }
        } else {
            nav.into_any_element()
        };
        let field = search_field(
            self.search.query(),
            {
                let this = this.clone();
                move |q, window, cx| this.update(cx, |h, cx| h.search_input(q, window, cx))
            },
            {
                let this = this.clone();
                move |key, window, cx| {
                    SearchKey::of(key)
                        .is_some_and(|k| this.update(cx, |h, cx| h.search_key(k, window, cx)))
                }
            },
        );

        // Each host hands its own guard to its sections, so several windows never share one.
        let ctx = SlotCx {
            workspace: Some(self.workspace.clone()),
            ..self.ctx.clone()
        };
        self.handed = ctx.workspace.clone();
        let body = slots::settings_sections()
            .into_iter()
            .find(|s| s.id == shown)
            .map(|s| (s.view)(s.id, &ctx, window, cx));

        let saved = {
            let ws = self.workspace.borrow();
            self.saved.follow(&ws, |h: &mut Self| &mut h.saved, cx)
        };
        let draft = draft_state(&self.workspace.borrow(), saved);
        let has_server = open_server(&self.ctx.state, self.opened_over)
            .and_then(|c| server_name(&self.ctx.state, c))
            .is_some();
        let mut frame = SettingsFrame::new("user-settings", t("settings.close"))
            .top_inset(side_top_inset(window, cx))
            // The dialog is named by its open section (SettingsFrame.tsx `aria-labelledby` its title).
            .title(settings_map::label(shown, false))
            .identity(if on_host_side {
                host_identity(&self.ctx.state)
            } else {
                person_identity(&self.ctx.state, window, cx)
            })
            .audience(audience_switch(
                has_server,
                // The page that says why the side goes is still on it.
                self.runs_host() || on_host_side,
                if on_host_side {
                    Audience::Host
                } else {
                    Audience::You
                },
                {
                    let this = this.clone();
                    move |a, window, cx| {
                        this.update(cx, |h, cx| h.ask(Dest::Audience(a), window, cx))
                    }
                },
            ))
            .search(field)
            .nav(nav)
            .wide(settings_map::wide(shown))
            .fill(shown == SectionId::Host(HostSection::Reports))
            .on_close({
                let this = this.clone();
                move |window, cx| this.update(cx, |h, cx| h.ask(Dest::Close, window, cx))
            })
            .on_escape({
                let this = this.clone();
                move |window, cx| {
                    this.update(cx, |h, cx| {
                        let used = escape_search(&mut h.search, window, cx);
                        cx.notify();
                        used
                    })
                }
            });
        if !on_host_side {
            frame = frame.version_line(version_line());
        }
        if let Some(bar) = call_bar(&self.ctx.state, {
            let this = this.clone();
            move |window, cx| this.update(cx, |h, cx| h.ask(Dest::Call, window, cx))
        }) {
            frame = frame.call_bar(bar);
        }
        if let Some(state) = draft {
            let (reset, save) = (this.clone(), this.clone());
            frame = frame.draft_bar(draft_bar(
                "user-settings-draft",
                state,
                move |_, cx| {
                    reset.update(cx, |h, cx| {
                        h.workspace.borrow_mut().reset();
                        cx.notify();
                    })
                },
                move |_, cx| {
                    save.update(cx, |h, cx| {
                        h.workspace.borrow_mut().save();
                        cx.notify();
                    })
                },
            ));
        }
        if let Some(words) = self.moved_on {
            frame = frame.child(moved_on(words));
        }
        let frame = frame.child(body.unwrap_or_else(|| div().into_any_element()));

        let (keep, discard) = (this.clone(), this);
        let dialog = leave_prompt(
            "user-settings-leave",
            &self.workspace.borrow(),
            move |_, cx| {
                keep.update(cx, |h, cx| {
                    h.workspace.borrow_mut().keep_editing();
                    cx.notify();
                })
            },
            move |_, cx| discard.update(cx, |h, cx| h.discard(cx)),
        );
        let compare = crate::screens::dms::compare_overlay(&self.ctx.state, window, cx);
        div()
            .id("user-settings-host")
            .track_focus(&self.focus)
            .size_full()
            .child(FocusMemory::watch(cx.entity(), |h: &mut Self| {
                &mut h.pointer
            }))
            .capture_key_down(cx.listener(|h, _: &gpui::KeyDownEvent, _, _| h.pointer.key_down()))
            // Tab and Shift+Tab walk the settings as they walk the shell (`crate::screens::bind_keys`).
            .on_action(|_: &crate::screens::FocusNext, window, cx| window.focus_next(cx))
            .on_action(|_: &crate::screens::FocusPrevious, window, cx| window.focus_prev(cx))
            .child(frame)
            .child(dialog)
            // The host replaces the shell, whose overlays it does not draw: the comparison Privacy's Compare opens (13)
            // is drawn here, over everything of the settings.
            .children(compare)
    }
}

/// A host for the app to hold: `section` of `/settings/<section>`, closing back to `from`.
pub fn open(
    section: Option<UserSection>,
    from: Option<Route>,
    ctx: SlotCx,
    cx: &mut gpui::App,
) -> gpui::Entity<UserSettingsHost> {
    let host = cx.new(|cx| UserSettingsHost::new(section, from, ctx, cx));
    // Whatever ends the settings, the Reports page keeps nothing.
    cx.observe_release(&host, |h, cx| {
        if let Some(window) = h.window {
            crate::screens::host_reports::forget(window.window_id(), cx);
        }
    })
    .detach();
    host
}
