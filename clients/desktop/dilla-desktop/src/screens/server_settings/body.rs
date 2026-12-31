//! The sections of the server settings: their state ([`Body`]) and how each draws and acts. One [`Body`] belongs to one
//! server; it shows one section at a time ([`Body::show`]).
//!
//! Against the web: the Overview keeps a draft (name and AFK timeout, saved together by the frame's footer); every other
//! section acts at once and keeps no draft. Every request goes through `dilla_client::features::server_admin`; a
//! refusal reaches the section as its code and status ([`AdminError`]) and is worded as the web words it. With no client
//! (a fixture) a section only draws.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use dilla_client::Client;
use dilla_client::features::channel_access::{
    AccessDraft, AccessView, ChannelDraft, ChannelFields, ChipTarget, Held, HistoryChange,
    access_view, changes, chip_of, draft_of, over_again, own, save_plan,
};
use dilla_client::features::channel_save::Part;
use dilla_client::features::server_admin::PermContext;
use dilla_client::features::server_admin::{
    AFK_DEFAULT_TIMEOUT, AdminError, CHANNEL_NAME_MAX_BYTES, COMMUNITY_NAME_MAX_BYTES, Direction,
    NameProblem, Parent, Reply, TOPIC_MAX_BYTES, Tri, gif_key_valid, name_problem, nfc,
};
use dilla_client::state::roles::RoleId;
use dilla_client::state::server_admin::{AdminRole, GifRating, InviteId, Overwrite};
use dilla_client::state::{AppState, Channel, ChannelId, CommunityId, Member, UserId};

use crate::screens::access_chips;
use dilla_client::sync::api::ApiError;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, EventEmitter, IntoElement, ParentElement, Render,
    SharedString, Styled, Subscription, Window, div,
};
use gpui_component::input::{InputEvent, InputState, TextareaState};

use super::model;
use super::welcome::WelcomeDraft;
pub(super) mod draw;
mod grid;
mod partial;
use crate::router::ServerSection;
use crate::screens::messages::actions::failure_text;
use crate::screens::shell::Clock;
use crate::strings::{t, tf};

/// What a section tells its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BodyEvent {
    /// A success to say aloud (the shell's polite announcer).
    Announce(String),
    /// A failure or a partial result to say (the error toast).
    AnnounceError(String),
    /// The server was left, deleted or taken away: the settings close.
    Gone,
    /// A section asks the host to open another (Welcome's "Open Bot settings").
    OpenSection(ServerSection),
}

impl EventEmitter<BodyEvent> for Body {}

/// The Overview's draft (OverviewSection.tsx): the name and the AFK timeout, with their baselines, which stay independent
/// so a partial save retries only what failed.
#[derive(Clone, Debug)]
pub struct OverviewDraft {
    pub name_base: String,
    pub name: String,
    pub timeout: u64,
    /// `None` until the read lands.
    pub timeout_base: Option<u64>,
    pub busy: bool,
    pub error: Option<String>,
    /// The timeout's own save failed (its message sits under the timeout, not under the name).
    pub afk_failure: bool,
    /// Set by the workspace's `save`; [`Body::flush_save`] sends it.
    pub save_requested: bool,
    pub can_rename: bool,
}

impl OverviewDraft {
    fn new(name: &str) -> Self {
        Self {
            name_base: name.to_owned(),
            name: name.to_owned(),
            timeout: AFK_DEFAULT_TIMEOUT,
            timeout_base: None,
            busy: false,
            error: None,
            afk_failure: false,
            save_requested: false,
            can_rename: false,
        }
    }

    pub fn name_changed(&self) -> bool {
        self.can_rename && nfc(&self.name) != nfc(&self.name_base)
    }

    pub fn timeout_changed(&self) -> bool {
        self.timeout_base.is_some_and(|b| b != self.timeout)
    }

    pub fn dirty(&self) -> bool {
        self.name_changed() || self.timeout_changed()
    }

    /// Throws the draft away.
    pub fn reset(&mut self) {
        self.name = self.name_base.clone();
        if let Some(base) = self.timeout_base {
            self.timeout = base;
        }
        self.error = None;
        self.afk_failure = false;
    }
}

/// What the Join roles page read (BotSection.tsx `getBotJoinRole`): the role the Bot gives on join and the installation
/// it is set on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JoinRoleSetting {
    pub role: Option<RoleId>,
    pub installation: [u8; 16],
}

/// The Join roles page's draft (BotSection.tsx `joinRole`, `joinRoleValue`, `joinRoleLoadedFor`, `joinRoleError`): the
/// picked role against the saved one, saved by the frame's footer as the web's managed bot form is.
#[derive(Clone, Debug, Default)]
pub struct JoinRoleDraft {
    /// `None` until the read lands; `Some(None)`: the community has no Bot installation.
    pub loaded: Option<Option<JoinRoleSetting>>,
    /// The select's value (`None`: "No role").
    pub value: Option<RoleId>,
    pub busy: bool,
    /// The read's or the save's refusal, worded (`errorMessage`).
    pub error: Option<String>,
    /// The error is a refused draft bar Save, which the bar's failed state says (README §4): no alert. A refusal that
    /// says why (forbidden, installation changed) stays an alert.
    pub bar_failure: bool,
    /// Set by the workspace's `save`; [`Body::flush_save`] sends it.
    pub save_requested: bool,
    /// This person may read and save the page ([`join_role_permitted`]), as of the last frame.
    pub permitted: bool,
    /// A read is in flight.
    pub reading: bool,
    /// The last read answered with the permissions (it read the join role, or was refused doing so).
    pub read_permitted: bool,
}

/// What the Join roles read answered: `None` without the permissions (nothing read), else the join role read, or `None`
/// in it for a community with no Bot installation.
pub type JoinRoleRead = Result<Option<Option<(Option<RoleId>, [u8; 16])>>, ApiError>;

/// w2-bot-review I-D1: BotSection.tsx reads and saves Join roles only with Manage Server and Manage Roles both
/// (`manageCommunity && manageRoles`, `canSavePage`), once the permissions are read.
pub fn join_role_permitted(access: &dilla_client::state::server_admin::Access) -> bool {
    access.loaded && access.manage_community && access.manage_roles
}

impl JoinRoleDraft {
    /// w2-fix1 re-review (BotSection.tsx's join role effect, run again on every change of `access.loaded`,
    /// `manageCommunity` or `manageRoles`): whether the page reads again now, with `access` as it now is: permitted, no
    /// read in flight, and no read made with the permissions yet.
    pub fn needs_read(&self, access: &dilla_client::state::server_admin::Access) -> bool {
        join_role_permitted(access) && !self.reading && !self.read_permitted
    }

    /// The read answered. Without the permissions nothing was read: the page stays unread (the web's `joinRoleLoadedFor`
    /// unset), so it says nothing of a read, not "requires a Bot"; the permissions arriving read it again.
    pub fn answer(&mut self, result: JoinRoleRead) {
        self.reading = false;
        match result {
            Ok(None) => {
                self.permitted = false;
                self.read_permitted = false;
                self.loaded = None;
            }
            Ok(Some(found)) => {
                self.read_permitted = true;
                let setting =
                    found.map(|(role, installation)| JoinRoleSetting { role, installation });
                self.value = setting.and_then(|s| s.role);
                self.loaded = Some(setting);
            }
            Err(e) => {
                self.read_permitted = true;
                self.error = Some(bot_error(&e));
                self.loaded = Some(None);
            }
        }
    }

    /// The read setting, once it is there.
    pub fn setting(&self) -> Option<JoinRoleSetting> {
        self.loaded.flatten()
    }

    /// `joinRoleDirty`: the select differs from the saved role.
    pub fn dirty(&self) -> bool {
        self.setting().is_some_and(|s| s.role != self.value)
    }

    /// `canSavePage`: a pick that differs, no save in flight, and the permissions to save it.
    pub fn can_save(&self) -> bool {
        self.dirty() && !self.busy && self.permitted
    }

    /// w2-bot-review M-D4: Save found the installation changed since the page read it: nothing is sent, and the page
    /// says so (`admin.bot.error.conflict`) rather than staying dirty in silence.
    pub fn installation_changed(&mut self) {
        self.bar_failure = false;
        self.error = Some(t("admin.bot.error.conflict").to_owned());
    }

    /// Throws the pick away (`reset`: the saved role again).
    pub fn reset(&mut self) {
        if let Some(s) = self.setting() {
            self.value = s.role;
        }
        self.error = None;
        self.bar_failure = false;
    }
}

/// BotSection.tsx `errorMessage`.
pub fn bot_error(e: &ApiError) -> String {
    if e.code == "E_FORBIDDEN" || e.status == 403 {
        t("admin.bot.error.forbidden").to_owned()
    } else if e.status == 409 || e.code == "E_CONFLICT" {
        t("admin.bot.error.conflict").to_owned()
    } else {
        tf("admin.bot.error.other", &[("code", &e.code)])
    }
}

/// The Edit channel dialog's select choices as Save sends them: the parent, the slow-mode seconds and the history depth,
/// each `Keep`/`None` while it is the channel's own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EditChoices {
    pub parent: Parent,
    pub slowmode: Option<u32>,
    pub history: Option<HistoryChange>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Dialogue {
    None,
    Edit(ChannelId),
    Delete(ChannelId),
    Category,
    Leave,
    DeleteServer,
    Transfer,
    PrivateAsk(ChannelId, bool),
    /// Turning the releases channel off asks first.
    ReleasesOff,
    /// Revoking an invite link asks first (README §7).
    Revoke(InviteId),
    /// Removing the Giphy key asks first (README §7, O1).
    RemoveGifKey,
}

/// A link made and not yet copied (shown once).
struct Made {
    /// The invite the link opens: a revoke of it takes the card away with the row.
    id: InviteId,
    url: String,
    note: String,
}

/// The made link's card after `revoked` is revoked: gone when it showed that link, which no longer opens anything (the
/// "Active links" row and the card go together; beta.5's web left a dead link with a working Copy), else as it was.
fn after_revoke(made: Option<Made>, revoked: InviteId) -> Option<Made> {
    made.filter(|m| m.id != revoked)
}

/// What an open Edit channel dialog would lose.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unsaved {
    Nothing,
    /// Only who can see the channel, or what they may do there.
    Permissions,
    /// The channel's own fields too.
    Channel,
}

/// One Advanced permissions entry as the edit dialog's draft holds it: (kind, target) and its (allow, deny) masks.
type PermDraft = ((u8, [u8; 16]), (u32, u32));

pub struct Body {
    pub(super) community: CommunityId,
    pub(super) state: Arc<AppState>,
    pub(super) client: Option<Rc<Client>>,
    clock: Clock,
    section: ServerSection,
    pub overview: Rc<RefCell<OverviewDraft>>,
    /// The Join roles page's draft.
    pub join_role: Rc<RefCell<JoinRoleDraft>>,
    /// The Welcome page's draft, and its template field.
    pub welcome: Rc<RefCell<WelcomeDraft>>,
    /// New members' Welcome read on open is queued for after the frame that asked for it.
    pub(super) welcome_read_queued: bool,
    pub welcome_template: Entity<TextareaState>,
    pub name: Entity<InputState>,
    // The dialogs: one at a time, with their one action's state.
    dialogue: Dialogue,
    dialogue_busy: bool,
    dialogue_error: Option<SharedString>,
    /// The edit dialog's drafts that its Save sends (README §4): the Bot channel switch as changed (`None`: untouched),
    /// and the Advanced permissions entries as changed, in the order they were changed (both masks 0 removes one).
    bot_draft: Option<bool>,
    perm_draft: Vec<PermDraft>,
    /// The Channels section's "Releases channel" setting: its name field, the name the field shows untouched, a change in
    /// flight, and why the last one failed.
    pub(super) releases_name: Entity<InputState>,
    pub(super) releases_name_base: String,
    releases_busy: bool,
    releases_error: Option<String>,
    pub edit_name: Entity<InputState>,
    edit_topic: Entity<InputState>,
    edit_parent: String,
    /// The channel as the Edit channel dialog found it, with what its Saves wrote since: only what differs from this is
    /// sent, so an untouched field never goes over what somebody else wrote meanwhile.
    edit_from: Option<Channel>,
    edit_slow: String,
    /// Part C wave 4: the "History for new members" choice (a depth in days, -1 all); empty while the channel's own is
    /// shown as read ([`dilla_client::state::server_admin::ServerAdminState::history`]).
    edit_history: String,
    category_name: Entity<InputState>,
    typed: Entity<InputState>,
    transfer_to: Option<UserId>,
    // The Channels list.
    move_error: Option<SharedString>,
    moving: bool,
    // GIFs.
    gif_key: Entity<InputState>,
    gif_editing: bool,
    // Emoji (wire 10).
    pub(super) emoji: super::emoji::Panel,
    gif_busy: bool,
    /// The Leave server section's Leave button's focus (the automation id `server-settings-leave`).
    leave_focus: gpui::FocusHandle,
    // The open channel's own permissions: entries just added (empty until set), the one open, the Add choice.
    perm_added: Vec<(u8, [u8; 16])>,
    perm_open: Option<(u8, [u8; 16])>,
    perm_choice: Option<(u8, [u8; 16])>,
    perm_error: Option<SharedString>,
    /// The access picker's chips as the manager left them (Task 8): `None` while untouched, written by the edit view's
    /// Save ([`dilla_client::features::server_admin::ServerAdmin::save_channel`]).
    access_draft: Option<AccessDraft>,
    /// The entries of the open channel as they were at the first change of `access_draft` or `perm_draft`: what those are
    /// drawn, compared and saved over ([`ChannelDraft::seen`]), whatever the state says since.
    perm_seen: Option<(ChannelId, Vec<Overwrite>)>,
    /// A Save was refused as somebody else changed the entries: "Show the changes" is offered.
    perm_changed: bool,
    /// What "Show the changes" could not keep of the draft, by name: said until the Save is whole.
    perm_not_kept: Vec<String>,
    /// The roles, by name, whose exception went with them when they were deleted: said as long as `perm_not_kept`.
    perm_deleted: Vec<String>,
    /// The names of all roles since the dialog was opened: a role that is gone has none in the state.
    role_names: HashMap<[u8; 16], String>,
    /// The Advanced permissions disclosure (the grid and its Custom permissions list) is open.
    perm_advanced: bool,
    /// The grid's groups that mean nothing in this kind of channel and were opened all the same (`PERM_GROUPS` ids).
    perm_unfolded: Vec<String>,
    /// "Set in Roles" was pressed with something unsaved in this channel's dialog: the question is up, over the dialog.
    to_roles: Option<ChannelId>,
    gif_error: Option<SharedString>,
    // Invites.
    ttl: u64,
    uses: u64,
    made: Option<Made>,
    making: bool,
    invite_message: Option<(SharedString, bool)>,
    invite_load_error: Option<SharedString>,
    /// The code of the GIF settings' read that failed.
    gif_load_error: Option<String>,
    busy_invite: Option<InviteId>,
    host: String,
    requested: Vec<ServerSection>,
    /// Tests (feature `test-hooks`): the server admin calls go here instead of to a client.
    #[cfg(feature = "test-hooks")]
    pub(super) test_admin: Option<Rc<super::seam::TestAdmin>>,
    _subscriptions: Vec<Subscription>,
}

/// What the access picker reads of a server: its overwrites, roles and members, and who this account is.
pub(super) struct AccessInputs {
    pub rows: Vec<Overwrite>,
    pub everyone: [u8; 16],
    pub owner: bool,
    pub top: u64,
    pub community_owner: UserId,
    pub me: UserId,
    pub roles: Vec<AdminRole>,
    pub members: Vec<Member>,
}

impl AccessInputs {
    pub fn ctx(&self) -> PermContext<'_> {
        PermContext {
            everyone: self.everyone,
            owner: self.owner,
            top: self.top,
            community_owner: self.community_owner,
            me: self.me,
            roles: &self.roles,
            members: &self.members,
        }
    }
}

/// Makes `c` say what a Save wrote.
fn write_fields(c: &mut Channel, fields: ChannelFields) {
    if let Some(name) = fields.name {
        c.name = name;
    }
    if let Some(topic) = fields.topic {
        c.topic = topic;
    }
    if let Some(slowmode) = fields.slowmode {
        c.slowmode = slowmode;
    }
    match fields.parent {
        Parent::Keep => {}
        Parent::Top => c.parent_id = None,
        Parent::Category(id) => c.parent_id = Some(id),
    }
}

/// The overwrites `draft`'s Save would leave: `rows` with its [`changes`] (both masks 0 deletes).
fn drafted_rows(
    channel: ChannelId,
    rows: &[Overwrite],
    everyone: [u8; 16],
    draft: &ChannelDraft,
) -> Vec<Overwrite> {
    let mut out = rows.to_vec();
    for w in changes(channel, rows, everyone, draft) {
        out.retain(|o| !(o.channel == channel && o.kind == w.kind && o.target == w.target));
        if w.allow != 0 || w.deny != 0 {
            out.push(Overwrite {
                channel,
                kind: w.kind,
                target: w.target,
                allow: w.allow,
                deny: w.deny,
            });
        }
    }
    out
}

fn community_name(state: &AppState, community: CommunityId) -> String {
    state
        .communities
        .iter()
        .find(|c| c.id == community)
        .map_or_else(String::new, |c| c.name.clone())
}

impl Body {
    pub fn new(
        community: CommunityId,
        state: Arc<AppState>,
        client: Option<Rc<Client>>,
        clock: Clock,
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
        let name = field("", false, window, cx);
        let initial = community_name(&state, community);
        name.update(cx, |s, cx| s.set_value(initial.clone(), window, cx));
        let overview = Rc::new(RefCell::new(OverviewDraft::new(&initial)));
        let releases_name = field("", false, window, cx);
        let releases_name_base = model::releases_name_base(&state, community);
        releases_name.update(cx, |s, cx| {
            s.set_value(releases_name_base.clone(), window, cx)
        });
        let edit_name = field("", false, window, cx);
        let edit_topic = field("", false, window, cx);
        let category_name = field("", false, window, cx);
        let typed = field("", false, window, cx);
        let gif_key = field("", true, window, cx);
        let emoji_name = field("", false, window, cx);
        let mut subscriptions = Vec::new();
        {
            let draft = overview.clone();
            subscriptions.push(cx.subscribe_in(
                &name,
                window,
                move |this: &mut Self, input, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let value = input.read(cx).value().to_string();
                        let mut d = draft.borrow_mut();
                        if d.name != value {
                            d.name = value;
                            d.error = None;
                            d.afk_failure = false;
                        }
                        drop(d);
                        this.notify_flags(cx);
                    }
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &releases_name,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.releases_error = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.rename_releases(window, cx),
                _ => {}
            },
        ));
        subscriptions.push(cx.subscribe_in(
            &edit_name,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.slug_edit_name(window, cx);
                }
            },
        ));
        for input in [&edit_name, &edit_topic, &category_name, &typed, &gif_key] {
            subscriptions.push(cx.subscribe_in(
                input,
                window,
                |this: &mut Self, _, event: &InputEvent, _window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.dialogue_error = None;
                        this.gif_error = None;
                        cx.notify();
                    }
                },
            ));
        }
        subscriptions.push(cx.subscribe_in(
            &emoji_name,
            window,
            |this: &mut Self, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    if this.emoji_typed(cx) {
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => this.emoji_save(window, cx),
                _ => {}
            },
        ));
        let host = String::new();
        let welcome_template = cx.new(|cx| TextareaState::new(window, cx));
        let welcome = Rc::new(RefCell::new(WelcomeDraft::default()));
        {
            let draft = welcome.clone();
            subscriptions.push(cx.subscribe_in(
                &welcome_template,
                window,
                move |this: &mut Self, input, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        let mut value = input.read(cx).value().to_string();
                        // The template's `maxLength={2000}`: typing (or a paste) past the limit is cut.
                        if let Some(kept) = super::welcome::capped_typing(&value) {
                            value = kept.to_owned();
                            let again = value.clone();
                            input.update(cx, |s, cx| s.set_value(again, window, cx));
                        }
                        let mut d = draft.borrow_mut();
                        if d.template != value {
                            d.template = value;
                            d.error = None;
                        }
                        drop(d);
                        this.notify_flags(cx);
                    }
                },
            ));
        }
        // A fixture has no client: its Join roles page draws as an instance with no Bot installation answers it.
        let join_role = Rc::new(RefCell::new(JoinRoleDraft {
            loaded: client.is_none().then_some(None),
            ..JoinRoleDraft::default()
        }));
        let mut this = Self {
            community,
            state,
            client,
            clock,
            section: ServerSection::Overview,
            overview,
            join_role,
            welcome,
            welcome_read_queued: false,
            welcome_template,
            name,
            dialogue: Dialogue::None,
            dialogue_busy: false,
            dialogue_error: None,
            bot_draft: None,
            perm_draft: Vec::new(),
            releases_name,
            releases_name_base,
            releases_busy: false,
            releases_error: None,
            edit_name,
            edit_topic,
            edit_parent: "top".into(),
            edit_from: None,
            edit_slow: "0".into(),
            edit_history: String::new(),
            category_name,
            typed,
            transfer_to: None,
            move_error: None,
            moving: false,
            gif_key,
            gif_editing: false,
            emoji: super::emoji::Panel::new(emoji_name),
            gif_busy: false,
            leave_focus: cx.focus_handle().tab_stop(true),
            perm_added: Vec::new(),
            perm_open: None,
            perm_choice: None,
            perm_error: None,
            access_draft: None,
            perm_seen: None,
            perm_changed: false,
            perm_not_kept: Vec::new(),
            perm_deleted: Vec::new(),
            role_names: HashMap::new(),
            perm_advanced: false,
            perm_unfolded: Vec::new(),
            to_roles: None,
            gif_error: None,
            ttl: model::DEFAULT_TTL_S,
            uses: model::DEFAULT_USES,
            made: None,
            making: false,
            invite_message: None,
            invite_load_error: None,
            gif_load_error: None,
            busy_invite: None,
            host,
            requested: Vec::new(),
            #[cfg(feature = "test-hooks")]
            test_admin: None,
            _subscriptions: subscriptions,
        };
        // What the state already holds (a fixture's, or a running client's last snapshot) is the draft's baseline.
        let (state, client) = (this.state.clone(), this.client.clone());
        this.sync(state, client, cx);
        this.load_access(cx);
        this
    }

    /// The window's newest state and client. A renamed server shows its name in the Overview unless it is being edited.
    pub fn sync(
        &mut self,
        state: Arc<AppState>,
        client: Option<Rc<Client>>,
        cx: &mut Context<Self>,
    ) {
        let new_name = community_name(&state, self.community);
        let access = dilla_client::state::server_admin::access_in(&state, self.community);
        let afk = state.server_admin.afk.get(&self.community).copied();
        self.state = state;
        self.note_role_names();
        if self.client.is_none() && client.is_some() {
            self.client = client;
            self.load_access(cx);
        }
        // The permissions came while Join roles (New members' join-role group since the settings redesign) is open
        // (w2-fix1 re-review): it reads again, as the web's effect does.
        if self.section == ServerSection::NewMembers && self.join_role.borrow().needs_read(&access)
        {
            self.load_join_role(cx);
        }
        let mut d = self.overview.borrow_mut();
        d.can_rename = access.loaded && access.manage_community;
        if d.name_base != new_name {
            let was_untouched = d.name == d.name_base;
            d.name_base = new_name.clone();
            if was_untouched {
                d.name = new_name;
            }
        }
        if let Some(afk) = afk {
            let edited = d.timeout_changed();
            d.timeout_base = Some(afk.timeout_seconds);
            if !edited {
                d.timeout = afk.timeout_seconds;
            }
        }
    }

    /// Keeps the roles' names while a channel's dialog is open.
    fn note_role_names(&mut self) {
        let roles = self.state.server_admin.roles.get(&self.community);
        let names = roles.into_iter().flatten().map(|r| (r.id, r.name.clone()));
        self.role_names.extend(names);
    }

    /// The section on show; its data is read the first time it shows.
    pub fn show(&mut self, section: ServerSection) {
        if self.section != section {
            self.section = section;
            self.dialogue = Dialogue::None;
            self.emoji.reset();
        }
    }

    /// A dialogue is open (the shell's channel edit drops its body once this turns false).
    pub fn dialog_open(&self) -> bool {
        !matches!(self.dialogue, Dialogue::None)
    }

    pub fn current(&self) -> ServerSection {
        self.section
    }

    pub(super) fn notify_flags(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    pub(super) fn access(&self) -> dilla_client::state::server_admin::Access {
        dilla_client::state::server_admin::access_in(&self.state, self.community)
    }

    fn server_name(&self) -> String {
        community_name(&self.state, self.community)
    }

    fn channels(&self) -> Vec<&Channel> {
        self.state
            .channels
            .iter()
            .filter(|c| c.community_id == self.community)
            .collect()
    }

    fn afk_channel(&self) -> Option<ChannelId> {
        self.state
            .server_admin
            .afk
            .get(&self.community)
            .and_then(|a| a.channel)
    }

    // ---- requests ----

    /// Tests (feature `test-hooks`): this body's server admin calls are recorded by `test` instead of sent.
    #[cfg(feature = "test-hooks")]
    pub fn set_test_admin(&mut self, test: Rc<super::seam::TestAdmin>) {
        self.test_admin = Some(test);
    }

    /// Feature `test-hooks`: New members' drafts unread again, read anew from the test admin as on open (the Welcome
    /// read at the next frame, the join role's now).
    #[cfg(feature = "test-hooks")]
    pub fn read_new_members_again(&mut self, cx: &mut Context<Self>) {
        *self.welcome.borrow_mut() = super::welcome::WelcomeDraft::default();
        *self.join_role.borrow_mut() = JoinRoleDraft::default();
        self.load_join_role(cx);
        cx.notify();
    }

    /// Who the sections send to: the client, or a test's stand-in; `None` with neither (a fixture).
    pub(super) fn admin(&self) -> Option<super::seam::Admin> {
        #[cfg(feature = "test-hooks")]
        if let Some(test) = &self.test_admin {
            return Some(super::seam::Admin::Test(test.clone()));
        }
        super::seam::Admin::of(self.client.as_ref())
    }

    /// [`Self::run`] for an answer of [`super::seam::Admin`].
    fn run_answer<T: 'static>(
        &mut self,
        answer: super::seam::Answer<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, AdminError>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = answer.await;
            let _ = this.update_in(cx, |this, window, cx| then(this, result, window, cx));
        })
        .detach();
    }

    /// Runs `reply` and hands its answer to `then` on the UI thread.
    fn run<T: 'static>(
        &mut self,
        reply: Reply<T>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Result<T, AdminError>, &mut Window, &mut Context<Self>) + 'static,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let result = reply.wait().await;
            let _ = this.update_in(cx, |this, window, cx| then(this, result, window, cx));
        })
        .detach();
    }

    fn load_access(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let reply = client.server_admin().load_access(self.community);
        let afk = client.server_admin().load_afk(self.community);
        cx.spawn(async move |this, cx| {
            let access = reply.wait().await;
            let _ = afk.wait().await;
            let _ = this.update(cx, |this, cx| this.access_read(access, cx));
        })
        .detach();
    }

    /// The access read answered: a refusal is the permission panel's error (the section's own `perm_error`), worded as a
    /// refused save is, not silence.
    fn access_read<T>(&mut self, result: Result<T, AdminError>, cx: &mut Context<Self>) {
        if let Err(e) = result {
            self.perm_error = Some(permission_error(&e).into());
        }
        cx.notify();
    }

    /// Reads what `section` shows, once per opening.
    pub fn load_for(
        &mut self,
        section: ServerSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let community = self.community;
        // Emoji & GIFs (the settings redesign): the GIFs part's read, as the GIFs section's was.
        if section == ServerSection::Emoji
            && let Some(admin) = self.admin()
        {
            self.gif_load_error = None;
            cx.notify();
            let read = admin.load_gifs(community);
            return self.run_answer(read, window, cx, |this, result, _, cx| {
                this.gif_load_error = result.err().map(|e| e.code);
                cx.notify();
            });
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let admin = client.server_admin();
        match section {
            ServerSection::Invites => {
                self.invite_load_error = None;
                let reply = admin.load_invites(community, self.clock.now());
                self.run(reply, window, cx, |this, result, _, cx| {
                    if let Err(e) = result {
                        this.invite_load_error =
                            Some(tf("admin.invites.error.load", &[("code", &e.code)]).into());
                    }
                    cx.notify();
                });
            }
            ServerSection::Channels => {
                let reply = admin.load_access(community);
                self.run(reply, window, cx, |this, result, _, cx| {
                    this.access_read(result, cx)
                });
                // The Releases channel setting reads again each time the section opens (a failed read leaves what the
                // sign-in read, or the fixture, showed).
                let reply = admin.load_releases(community);
                self.run(reply, window, cx, |_, _, _, cx| cx.notify());
            }
            // New members (the settings redesign): the Welcome page reads on its Load button (what it depends on is the
            // installation, which this read refreshes, and the catalog); the join-role group reads at once, as Join roles
            // did (only with Manage server and Manage roles, `load_join_role`'s own gate).
            ServerSection::NewMembers => self.load_join_role(cx),
            _ => {}
        }
    }

    /// BotSection.tsx's two reads for Join roles: the installation (`getBotInstallation`, which the page's readiness and its
    /// Bot setup button follow) and the join role (`getBotJoinRole`), with the roles the select offers.
    fn load_join_role(&mut self, cx: &mut Context<Self>) {
        // A test's Bot answers at once, with the permissions the state holds.
        #[cfg(feature = "test-hooks")]
        if let Some(test) = self.test_admin.clone() {
            let access = dilla_client::state::server_admin::access_in(&self.state, self.community);
            let result = if join_role_permitted(&access) {
                test.calls
                    .borrow_mut()
                    .push(super::seam::AdminCall::ReadJoinRole);
                let installation = self
                    .state
                    .bot_admin
                    .installation
                    .get(&self.community)
                    .map(|i| i.id);
                Ok(Some(installation.map(|id| (test.join_role.get(), id))))
            } else {
                Ok(None)
            };
            self.join_role.borrow_mut().answer(result);
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        let community = self.community;
        {
            let mut d = self.join_role.borrow_mut();
            d.loaded = None;
            d.error = None;
            d.reading = true;
        }
        drop(client.bot_admin().refresh_installation(community));
        // w2-bot-review I-D1: read only with Manage Server and Manage Roles, as the permissions just read say.
        let state = client.state();
        let read = client.roles().run(move |r| async move {
            let _ = r.load_access(community).await;
            let access = dilla_client::state::server_admin::access_in(&state.borrow(), community);
            if !join_role_permitted(&access) {
                return Ok(None);
            }
            r.bot_join_role(community).await.map(Some)
        });
        let draft = self.join_role.clone();
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |_, cx| {
                draft.borrow_mut().answer(result);
                cx.notify();
            });
        })
        .detach();
    }

    /// Sends the Join roles page's save (the footer's Save; BotSection.tsx `saveJoinRole`): the picked role on the read
    /// installation, "No role" as the zero id. The installation must still be the one the page read.
    fn flush_join_role(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (role, installation) = {
            let mut d = self.join_role.borrow_mut();
            if !d.save_requested {
                return;
            }
            d.save_requested = false;
            let Some(setting) = d.setting() else {
                return;
            };
            if d.busy || !d.dirty() {
                return;
            }
            if !self.join_role_ready(&setting) {
                d.installation_changed();
                cx.notify();
                return;
            }
            // w2-bot-review I-D1: the permissions are checked again at save, as the web's `saveJoinRole` does; they may
            // have been taken while the page was open.
            #[allow(unused_mut)]
            let mut fresh = self.client.as_ref().map(|c| {
                dilla_client::state::server_admin::access_in(&c.state().borrow(), self.community)
            });
            #[cfg(feature = "test-hooks")]
            if self.test_admin.is_some() {
                fresh = Some(dilla_client::state::server_admin::access_in(
                    &self.state,
                    self.community,
                ));
            }
            if !fresh.is_some_and(|a| join_role_permitted(&a)) {
                d.permitted = false;
                d.bar_failure = false;
                d.error = Some(t("admin.bot.error.forbidden").to_owned());
                return;
            }
            d.busy = true;
            d.error = None;
            d.bar_failure = false;
            (d.value, setting.installation)
        };
        cx.notify();
        #[cfg(feature = "test-hooks")]
        if let Some(test) = self.test_admin.clone() {
            test.calls
                .borrow_mut()
                .push(super::seam::AdminCall::SetJoinRole(role));
            let mut d = self.join_role.borrow_mut();
            d.busy = false;
            if test.fail.get() {
                d.error = Some(tf("admin.bot.error.other", &[("code", "E_NETWORK")]));
                d.bar_failure = true;
            } else {
                test.join_role.set(role);
                d.loaded = Some(Some(JoinRoleSetting { role, installation }));
            }
            return;
        }
        let Some(client) = self.client.clone() else {
            self.join_role.borrow_mut().busy = false;
            return;
        };
        let community = self.community;
        let save = client.roles().run(move |r| async move {
            r.configure_bot_join_role(community, role, installation)
                .await
        });
        let draft = self.join_role.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = save.await;
            let _ = this.update_in(cx, |this, _, cx| {
                let mut d = draft.borrow_mut();
                d.busy = false;
                match result {
                    Ok(ack) if ack == installation => {
                        d.loaded = Some(Some(JoinRoleSetting { role, installation }));
                        drop(d);
                        this.say(t("admin.bot.joinRole.saved").to_owned(), cx);
                    }
                    // `bot installation changed`: worded as any other failure.
                    Ok(_) => {
                        d.error = Some(tf("admin.bot.error.other", &[("code", "E_CONFLICT")]));
                    }
                    Err(e) => {
                        d.error = Some(bot_error(&e));
                        d.bar_failure = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `joinRoleReady`: the installation the page read is the one the join role was read on.
    fn join_role_ready(&self, setting: &JoinRoleSetting) -> bool {
        self.state
            .bot_admin
            .installation
            .get(&self.community)
            .is_some_and(|i| i.id == setting.installation)
    }

    /// Opens a dialog that asks for the server's name typed again (hand over, delete).
    fn open_typed(&mut self, dialogue: Dialogue, window: &mut Window, cx: &mut Context<Self>) {
        self.typed.update(cx, |s, cx| s.set_value("", window, cx));
        self.transfer_to = None;
        self.dialogue_error = None;
        self.dialogue_busy = false;
        self.dialogue = dialogue;
        cx.notify();
    }

    fn say(&mut self, message: String, cx: &mut Context<Self>) {
        cx.emit(BodyEvent::Announce(message));
    }

    /// A failure or a partial result, said as the error toast.
    fn say_error(&mut self, message: String, cx: &mut Context<Self>) {
        cx.emit(BodyEvent::AnnounceError(message));
    }

    /// Sends the Overview's save (the footer's Save): the name first, then the timeout; a partial save retries only what
    /// failed (OverviewSection.tsx `save`).
    pub fn flush_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flush_join_role(window, cx);
        self.flush_welcome(cx);
        let (rename, timeout) = {
            let mut d = self.overview.borrow_mut();
            if !d.save_requested {
                return;
            }
            d.save_requested = false;
            if d.busy || !d.dirty() {
                return;
            }
            if d.name_changed() {
                let max = COMMUNITY_NAME_MAX_BYTES;
                if let Some(problem) = name_problem(&d.name, max) {
                    d.error = Some(
                        match problem {
                            NameProblem::Empty => t("admin.overview.error.empty"),
                            NameProblem::Long => t("admin.overview.error.long"),
                            NameProblem::Control => t("admin.overview.error.refused"),
                        }
                        .to_owned(),
                    );
                    cx.notify();
                    return;
                }
            }
            d.error = None;
            d.afk_failure = false;
            d.busy = true;
            (
                d.name_changed().then(|| d.name.trim().to_owned()),
                d.timeout_changed().then_some(d.timeout),
            )
        };
        cx.notify();
        let Some(admin) = self.admin() else {
            self.overview.borrow_mut().busy = false;
            return;
        };
        let community = self.community;
        let draft = self.overview.clone();
        cx.spawn_in(window, async move |this, cx| {
            let mut renamed = None;
            let mut failure: Option<(AdminError, bool)> = None;
            if let Some(name) = &rename {
                match admin.rename(community, name).await {
                    Ok(()) => renamed = Some(name.clone()),
                    Err(e) => failure = Some((e, false)),
                }
            }
            let mut saved_timeout = None;
            if failure.is_none()
                && let Some(seconds) = timeout
            {
                match admin.set_afk(community, seconds).await {
                    Ok(()) => saved_timeout = Some(seconds),
                    Err(e) => failure = Some((e, true)),
                }
            }
            let _ = this.update_in(cx, |this, _window, cx| {
                let mut d = draft.borrow_mut();
                d.busy = false;
                if let Some(name) = renamed.clone() {
                    d.name_base = name;
                }
                if let Some(seconds) = saved_timeout {
                    d.timeout_base = Some(seconds);
                }
                let mut partial = false;
                match failure {
                    None => {}
                    Some((e, in_timeout)) => {
                        let timeout_only = in_timeout && rename.is_none();
                        if renamed.is_some() {
                            partial = true;
                            d.afk_failure = true;
                            d.error = Some(tf("admin.afk.error", &[("code", &e.code)]));
                        } else if in_timeout {
                            d.afk_failure = true;
                            d.error = Some(if timeout_only {
                                tf("admin.afk.error", &[("code", &e.code)])
                            } else {
                                overview_error(&e)
                            });
                        } else {
                            d.error = Some(overview_error(&e));
                        }
                    }
                }
                drop(d);
                if partial {
                    this.say_error(t("workspace.overview.partial").to_owned(), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn leave(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One action at a time: a second press while the first is in flight is ignored.
        if self.dialogue_busy {
            return;
        }
        let Some(admin) = self.admin() else {
            return;
        };
        self.dialogue_busy = true;
        self.dialogue_error = None;
        let name = self.server_name();
        let reply = admin.leave(self.community);
        self.run_answer(reply, window, cx, move |this, result, _, cx| {
            this.dialogue_busy = false;
            match result {
                Ok(()) => {
                    this.dialogue = Dialogue::None;
                    this.say(tf("admin.left", &[("server", &name)]), cx);
                    cx.emit(BodyEvent::Gone);
                }
                Err(e) => {
                    this.dialogue_error = Some(
                        dialogue_failure(&e, || {
                            tf("admin.leave.error.other", &[("code", &e.code)])
                        })
                        .into(),
                    );
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn delete_server(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One action at a time: a second press while the first is in flight is ignored.
        if self.dialogue_busy {
            return;
        }
        let Some(admin) = self.admin() else {
            return;
        };
        self.dialogue_busy = true;
        self.dialogue_error = None;
        let name = self.server_name();
        let reply = admin.delete_community(self.community);
        self.run_answer(reply, window, cx, move |this, result, _, cx| {
            this.dialogue_busy = false;
            match result {
                Ok(()) => {
                    this.dialogue = Dialogue::None;
                    this.say(tf("admin.delete.done", &[("server", &name)]), cx);
                    cx.emit(BodyEvent::Gone);
                }
                Err(e) => {
                    this.dialogue_error = Some(
                        dialogue_failure(&e, || {
                            if e.forbidden() {
                                t("admin.delete.error.forbidden").to_owned()
                            } else {
                                tf("admin.delete.error.other", &[("code", &e.code)])
                            }
                        })
                        .into(),
                    );
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn transfer(
        &mut self,
        to: UserId,
        to_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // One action at a time: a second press while the first is in flight is ignored.
        if self.dialogue_busy {
            return;
        }
        let Some(admin) = self.admin() else {
            return;
        };
        self.dialogue_busy = true;
        self.dialogue_error = None;
        let name = self.server_name();
        let reply = admin.transfer_ownership(self.community, to);
        self.run_answer(reply, window, cx, move |this, result, _, cx| {
            this.dialogue_busy = false;
            match result {
                Ok(()) => {
                    this.dialogue = Dialogue::None;
                    this.say(
                        tf(
                            "admin.transfer.done",
                            &[("name", &to_name), ("server", &name)],
                        ),
                        cx,
                    );
                }
                Err(e) => {
                    this.dialogue_error = Some(
                        dialogue_failure(&e, || {
                            if e.status_is(404) {
                                tf("admin.transfer.error.gone", &[("server", &name)])
                            } else if e.forbidden() {
                                t("admin.transfer.error.forbidden").to_owned()
                            } else {
                                tf("admin.transfer.error.other", &[("code", &e.code)])
                            }
                        })
                        .into(),
                    );
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn move_channel(
        &mut self,
        channel: ChannelId,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(admin) = self.admin() else {
            return;
        };
        if self.moving {
            return;
        }
        self.moving = true;
        self.move_error = None;
        let name = self
            .state
            .channel(channel)
            .map_or_else(String::new, |c| c.name.clone());
        let reply = admin.move_channel(channel, direction);
        self.run_answer(reply, window, cx, move |this, result, _, cx| {
            this.moving = false;
            match result {
                Ok(()) => this.say(tf("admin.channels.moved", &[("name", &name)]), cx),
                Err(e) => {
                    this.move_error = Some(
                        tf(
                            "admin.channels.error.move",
                            &[("name", &name), ("code", &e.code)],
                        )
                        .into(),
                    );
                }
            }
            cx.notify();
        });
    }

    /// A text channel's new name is a slug as it is typed. The name it already has is left as it is until it is edited.
    fn slug_edit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Dialogue::Edit(channel) = self.dialogue else {
            return;
        };
        let Some(c) = self.state.channel(channel) else {
            return;
        };
        if c.kind != 0 {
            return;
        }
        let typed = self.edit_name.read(cx).value().to_string();
        let slug = dilla_client::features::signup::slug_while_typing(&typed);
        if slug != typed && typed != self.edited_from(c).name {
            self.edit_name
                .update(cx, |s, cx| s.set_value(slug, window, cx));
        }
    }

    pub fn open_edit(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.state.channel(channel).cloned() else {
            return;
        };
        let categories: Vec<ChannelId> = self
            .channels()
            .iter()
            .filter(|x| x.kind == 2)
            .map(|x| x.id)
            .collect();
        self.edit_name
            .update(cx, |s, cx| s.set_value(c.name.clone(), window, cx));
        self.edit_topic
            .update(cx, |s, cx| s.set_value(c.topic.clone(), window, cx));
        self.edit_parent = match c.parent_id {
            Some(p) if categories.contains(&p) => p.hex(),
            _ => "top".into(),
        };
        self.edit_slow = c.slowmode.to_string();
        self.edit_from = Some(c.clone());
        self.edit_history.clear();
        self.dialogue_error = None;
        self.dialogue_busy = false;
        self.perm_added.clear();
        self.perm_open = None;
        self.perm_choice = None;
        self.perm_error = None;
        self.access_draft = None;
        self.perm_seen = None;
        self.perm_changed = false;
        self.perm_not_kept.clear();
        self.perm_deleted.clear();
        self.role_names.clear();
        self.note_role_names();
        self.bot_draft = None;
        self.perm_draft.clear();
        self.perm_advanced = false;
        self.perm_unfolded.clear();
        self.to_roles = None;
        self.dialogue = Dialogue::Edit(channel);
        if let Some(client) = self.client.clone() {
            let reply = client.server_admin().load_access(self.community);
            self.run(reply, window, cx, |this, result, _, cx| {
                this.access_read(result, cx)
            });
            // Part C wave 4: the channel's history depth, read each time the editor opens (the setting shows once read;
            // a failed read leaves it out). The read needs only view_channel; the setting shows to who manages channels.
            if c.kind == 0 {
                let reply = client.server_admin().load_history_policy(channel);
                self.run(reply, window, cx, |_, _, _, cx| cx.notify());
            }
        }
        cx.notify();
    }

    /// The "Releases channel" switch: on at once (the instance makes the channel, and the same call names it as typed), off after
    /// the confirm.
    pub(super) fn switch_releases(
        &mut self,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.releases_busy {
            return;
        }
        if on {
            self.set_releases(true, window, cx);
        } else {
            self.dialogue = Dialogue::ReleasesOff;
            self.dialogue_error = None;
            cx.notify();
        }
    }

    /// Turns the setting on or off. On, the client names the channel with what the field holds, in the same call.
    pub(super) fn set_releases(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.releases_busy {
            return;
        }
        self.releases_busy = true;
        self.releases_error = None;
        let name = self.releases_name.read(cx).value().to_string();
        let reply = dilla_client::waited(|| {
            client
                .server_admin()
                .set_releases(self.community, on, &name)
        });
        self.run(reply, window, cx, move |this, result, _window, cx| {
            this.releases_busy = false;
            match result {
                Ok(()) => {
                    if this.dialogue == Dialogue::ReleasesOff {
                        this.dialogue = Dialogue::None;
                    }
                }
                Err(e) => {
                    this.fail_releases(&e.code, cx);
                    if this.dialogue == Dialogue::ReleasesOff {
                        this.dialogue_error = this.releases_error.clone().map(Into::into);
                    }
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Enter in the name field: a different name than the channel's renames it. Nothing
    /// happens while the setting is off (the instance names the channel it makes) or the name is the channel's.
    fn rename_releases(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.releases_busy {
            return;
        }
        // The client's own state: the answer that turned the setting on is newer than the snapshot this body holds. The
        // channel is renamed by the id the setting holds: it need not have reached the channel list yet.
        let rename = {
            let live = client.state();
            let live = live.borrow();
            let current = live
                .server_admin
                .releases
                .get(&self.community)
                .and_then(|s| s.channel)
                .and_then(|c| live.channel(c).map(|c| c.name.clone()));
            model::releases_rename(
                live.server_admin.releases.get(&self.community),
                current.as_deref(),
                self.releases_name.read(cx).value().as_ref(),
            )
        };
        let Some((channel, typed)) = rename else {
            return;
        };
        self.releases_busy = true;
        let reply =
            client
                .server_admin()
                .update_channel(channel, Some(&typed), None, Parent::Keep, None);
        cx.spawn(async move |this, cx| {
            let answer = reply.wait().await;
            let _ = this.update(cx, |this, cx| {
                this.releases_busy = false;
                match answer {
                    Ok(()) => this.releases_error = None,
                    Err(e) => this.fail_releases(&e.code, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A releases change was refused: the row's alert says so (a screen reader reads it as it appears).
    pub fn fail_releases(&mut self, code: &str, cx: &mut Context<Self>) {
        self.releases_error = Some(tf("admin.releases.error.other", &[("code", code)]));
        cx.notify();
    }

    /// The edit dialog's Bot channel switch: a change of the dialog's draft, sent by its Save (README §4).
    pub fn set_bot_channel(&mut self, channel: ChannelId, on: bool, cx: &mut Context<Self>) {
        let now = self
            .state
            .channel(channel)
            .is_some_and(|c| model::is_bot_channel(&self.state, c));
        self.bot_draft = (on != now).then_some(on);
        cx.notify();
    }

    /// The Bot channel switch as the dialog shows it: the draft, else the channel's own.
    pub(super) fn bot_channel_shown(&self, c: &Channel) -> bool {
        self.bot_draft
            .unwrap_or_else(|| model::is_bot_channel(&self.state, c))
    }

    /// The channel's overwrites with the dialog's Advanced permissions draft applied (an entry at both masks 0 is gone).
    pub(super) fn with_perm_draft(&self, channel: ChannelId, rows: &[Overwrite]) -> Vec<Overwrite> {
        let mut out: Vec<Overwrite> = rows
            .iter()
            .filter(|o| o.channel == channel)
            .copied()
            .collect();
        for ((kind, target), (allow, deny)) in &self.perm_draft {
            out.retain(|o| !(o.kind == *kind && o.target == *target));
            if *allow != 0 || *deny != 0 {
                out.push(Overwrite {
                    channel,
                    kind: *kind,
                    target: *target,
                    allow: *allow,
                    deny: *deny,
                });
            }
        }
        out
    }

    fn draft_perm(&mut self, entry: (u8, [u8; 16]), masks: (u32, u32)) {
        self.perm_draft.retain(|(e, _)| *e != entry);
        self.perm_draft.push((entry, masks));
    }

    /// ChannelEditFlow.tsx `submit`: only the fields that changed are sent; nothing changed closes the dialog.
    fn save_edit(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        // One action at a time: a second press while the first is in flight is ignored.
        if self.dialogue_busy {
            return;
        }
        let Some(c) = self.state.channel(channel).cloned() else {
            return;
        };
        let from = self.edited_from(&c).clone();
        let kind = c.kind;
        let typed_name = self.edit_name.read(cx).value().to_string();
        // An existing name that was not edited stays as it is, whatever its form.
        let shown = if typed_name == from.name {
            typed_name.clone()
        } else {
            channel_name(kind, &typed_name)
        };
        if let Some(problem) = name_problem(&shown, CHANNEL_NAME_MAX_BYTES) {
            self.dialogue_error = Some(
                match problem {
                    NameProblem::Empty => t("admin.channel.error.empty"),
                    NameProblem::Long => t("admin.channel.error.long"),
                    NameProblem::Control => t("create.name.control"),
                }
                .into(),
            );
            cx.notify();
            return;
        }
        let topic_text = self.edit_topic.read(cx).value().to_string();
        if kind == 0 {
            if topic_text.len() > TOPIC_MAX_BYTES {
                self.dialogue_error = Some(t("admin.channel.error.topicLong").into());
                cx.notify();
                return;
            }
            if topic_text
                .chars()
                .any(|ch| ch != '\n' && ch != '\t' && ch.is_control())
            {
                self.dialogue_error = Some(t("admin.channel.error.topicControl").into());
                cx.notify();
                return;
            }
        }
        let name = (shown != from.name).then_some(shown);
        let topic = (kind == 0 && topic_text != from.topic).then_some(topic_text);
        let EditChoices {
            parent,
            slowmode,
            history,
        } = self.choices_for(&c);
        // One Save of the picker's chips and Advanced permissions, when they change anything; a held one is not sent.
        let perms = self.permissions_change(channel);
        if self.access_held(channel).is_some() {
            return;
        }
        let fields = ChannelFields {
            name,
            topic,
            parent,
            slowmode,
        };
        let saved_perms = perms.is_some();
        let draft = ChannelDraft {
            fields: (!fields.change_nothing()).then_some(fields),
            history,
            bot: self.bot_draft,
            ..perms.unwrap_or_default()
        };
        if draft == ChannelDraft::default() {
            self.dialogue = Dialogue::None;
            cx.notify();
            return;
        }
        let Some(admin) = self.admin() else {
            return;
        };
        self.dialogue_busy = true;
        self.dialogue_error = None;
        self.perm_changed = false;
        let said = tf("chperm.saved", &[("name", &c.name)]);
        let parts = self.parts_of(channel, &draft);
        let written = draft.fields.clone();
        // One Save of all of it: the client puts its requests in an order that is safe wherever it stops
        // (`channel_access::save_plan`). What landed leaves the draft, so a Save after a stop sends only what is left.
        cx.spawn_in(window, async move |this, cx| {
            let answer = admin.save_channel(channel, draft).await;
            let done = answer.unwrap_or_else(|e| parts.unsent(e));
            let _ = this.update_in(cx, |this, _, cx| {
                this.dialogue_busy = false;
                let words = parts.words(&done);
                let whole = done.stopped.is_none() && !done.changed;
                if whole {
                    this.access_draft = None;
                    this.perm_draft.clear();
                    this.perm_seen = None;
                    this.perm_not_kept.clear();
                    this.perm_deleted.clear();
                } else if let Some(entries) = done.entries {
                    this.perm_seen = Some((channel, entries));
                }
                let stopped = done.stopped.as_ref();
                this.perm_changed =
                    done.changed || stopped.is_some_and(|(_, e)| e.code == "E_ENTRIES_CHANGED");
                if whole || done.saved.contains(&Part::Bot) {
                    this.bot_draft = None;
                }
                if done.saved.contains(&Part::Fields)
                    && let (Some(from), Some(fields)) = (&mut this.edit_from, written)
                {
                    write_fields(from, fields);
                }
                for user in done.gone {
                    this.forget(user);
                }
                match words {
                    None => {
                        this.dialogue = Dialogue::None;
                        if saved_perms {
                            this.say(said, cx);
                        }
                    }
                    Some(words) => this.dialogue_error = Some(words.into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Keeps the entries a first change of the permissions is made over.
    fn perm_draft_starts(&mut self, channel: ChannelId) {
        if self.perm_seen.is_none()
            && let Some(inputs) = self.access_inputs()
        {
            self.perm_seen = Some((channel, own(channel, &inputs.rows)));
        }
    }

    /// "Show the changes": reads the permissions again and lays over them what was changed here ([`over_again`]).
    fn show_changes(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialogue_busy {
            return;
        }
        let Some(admin) = self.admin() else {
            return;
        };
        self.dialogue_busy = true;
        let read = admin.load_access(self.community);
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await.is_ok_and(|access| access.overwrites_loaded);
            let _ = this.update_in(cx, |this, window, cx| {
                this.dialogue_busy = false;
                // The window's state may be older than the answer.
                if let Some(client) = this.client.clone() {
                    let state = client.state().borrow().clone();
                    this.sync(state, Some(client), cx);
                }
                if !read || !this.draft_over_again(channel) {
                    this.dialogue_error = Some(t("chperm.error.unread").into());
                    cx.notify();
                    return;
                }
                this.perm_changed = false;
                this.dialogue_error = None;
                // The button that had the focus is gone.
                this.edit_name.update(cx, |s, cx| s.focus(window, cx));
                this.say(t("chperm.changed.shown").to_owned(), cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Lays the draft of the permissions over the entries as the state has them now; false where it has none.
    fn draft_over_again(&mut self, channel: ChannelId) -> bool {
        let draft = self.channel_draft();
        let seen = self.perm_seen.take();
        let Some(inputs) = self.access_inputs() else {
            self.perm_seen = seen;
            return false;
        };
        let (next, left_out) = over_again(channel, &inputs.rows, &draft, &inputs.ctx());
        let private = |d: &ChannelDraft| d.access.as_ref().map(|a| a.private);
        // Rights of everyone, beside who sees the channel.
        let rights = |d: &ChannelDraft| d.entries.iter().any(|(e, _)| *e == (0, inputs.everyone));
        let name = |names: &mut Vec<String>, name: String| {
            if !names.contains(&name) {
                names.push(name);
            }
        };
        for chip in left_out.rights {
            let mut own_name = true;
            if chip == ChipTarget::Everyone && private(&draft) != private(&next) {
                let closed = private(&draft) == Some(true);
                let part = if closed {
                    "chperm.part.private"
                } else {
                    "chperm.part.open"
                };
                name(&mut self.perm_not_kept, t(part).to_owned());
                own_name = rights(&draft) && !rights(&next);
            }
            if own_name {
                let chip = self.target_name(chip, &inputs);
                name(&mut self.perm_not_kept, chip);
            }
        }
        for role in left_out.deleted {
            let label = self.role_names.get(&role).cloned().unwrap_or_default();
            name(
                &mut self.perm_deleted,
                access_chips::spoken_name(ChipTarget::Role(role), &label),
            );
        }
        self.access_draft = next.access;
        self.perm_draft = next.entries;
        self.perm_seen = Some((channel, next.seen));
        true
    }

    /// The names the dialog gives what `draft` changes, should its Save stop half way.
    fn parts_of(&self, channel: ChannelId, draft: &ChannelDraft) -> partial::Parts {
        let own = |on: bool, part, key| on.then(|| (part, t(key).to_owned()));
        let mut names: Vec<(Part, String)> = [
            own(draft.fields.is_some(), Part::Fields, "chperm.part.fields"),
            own(
                draft.history.is_some(),
                Part::History,
                "chperm.part.history",
            ),
        ]
        .into_iter()
        .flatten()
        .collect();
        let mut closes = false;
        if let Some(inputs) = self.access_inputs().filter(|_| draft.sets_permissions()) {
            let was_private = self.access_now(channel, &inputs).private;
            closes = !was_private && draft.access.as_ref().is_some_and(|a| a.private);
            let opens = was_private && draft.access.as_ref().is_some_and(|a| !a.private);
            for w in changes(channel, &inputs.rows, inputs.everyone, draft) {
                let chip = chip_of((w.kind, w.target), inputs.everyone);
                let name = match chip {
                    ChipTarget::Everyone if closes => t("chperm.part.private").to_owned(),
                    ChipTarget::Everyone if opens => t("chperm.part.open").to_owned(),
                    chip => self.target_name(chip, &inputs),
                };
                names.push((Part::Access(chip), name));
            }
        }
        names.extend(own(draft.bot.is_some(), Part::Bot, "chperm.part.bot"));
        partial::Parts { names, closes }
    }

    /// Takes a person who is no longer here out of what is left to save.
    fn forget(&mut self, user: UserId) {
        self.perm_draft
            .retain(|((kind, target), _)| (*kind, *target) != (1, user.0));
        if let Some(draft) = &mut self.access_draft {
            draft.access.retain(|c| *c != ChipTarget::Member(user));
            draft.except.retain(|c| *c != ChipTarget::Member(user));
        }
    }

    /// Removing an entry in Advanced permissions takes its chip too: the entry is gone as a whole, and a chip left behind
    /// would write it again. Not `@everyone`'s, whose chip is whether the channel is private.
    fn drop_chip(&mut self, channel: ChannelId, entry: (u8, [u8; 16])) {
        let Some(inputs) = self.access_inputs() else {
            return;
        };
        let chip = chip_of(entry, inputs.everyone);
        let mut draft = self
            .access_draft
            .clone()
            .unwrap_or_else(|| draft_of(&self.access_now(channel, &inputs)));
        if chip == ChipTarget::Everyone
            || !(draft.access.contains(&chip) || draft.except.contains(&chip))
        {
            return;
        }
        draft.access.retain(|c| *c != chip);
        draft.except.retain(|c| *c != chip);
        self.access_draft = Some(draft);
    }

    /// What the open Edit channel dialog compares `c` with: the channel as it found it.
    fn edited_from<'a>(&'a self, c: &'a Channel) -> &'a Channel {
        self.edit_from
            .as_ref()
            .filter(|f| f.id == c.id)
            .unwrap_or(c)
    }

    /// What the open Edit channel dialog's three selects would save (Category, Slow mode, History for new members), each
    /// only when it moved off the channel's own value; `None` without an open edit.
    pub fn edit_choices(&self) -> Option<EditChoices> {
        let Dialogue::Edit(channel) = self.dialogue else {
            return None;
        };
        Some(self.choices_for(self.state.channel(channel)?))
    }

    fn choices_for(&self, c: &Channel) -> EditChoices {
        let from = self.edited_from(c);
        let initial_parent = from
            .parent_id
            .filter(|p| {
                self.state
                    .channels
                    .iter()
                    .any(|x| x.id == *p && x.kind == 2)
            })
            .map_or_else(|| "top".to_owned(), |p| p.hex());
        let parent = if c.kind == 2 || self.edit_parent == initial_parent {
            Parent::Keep
        } else if self.edit_parent == "top" {
            Parent::Top
        } else {
            self.state
                .channels
                .iter()
                .find(|x| x.id.hex() == self.edit_parent)
                .map_or(Parent::Keep, |x| Parent::Category(x.id))
        };
        let slowmode = (c.kind == 0 && self.edit_slow != from.slowmode.to_string())
            .then(|| self.edit_slow.parse::<u32>().ok())
            .flatten();
        EditChoices {
            parent,
            slowmode,
            // Part C wave 4: the history setting, when it was offered and moved off the channel's own depth.
            history: self.history_change(c),
        }
    }

    /// The history depth to save for `c`: the editor's choice when the setting is offered, the channel's own depth is
    /// read, and the choice differs from it.
    fn history_change(&self, c: &Channel) -> Option<HistoryChange> {
        if !model::can_set_history(c, &self.access()) {
            return None;
        }
        let now = *self.state.server_admin.history.get(&c.id)?;
        let to = self.edit_history.parse::<i64>().ok()?;
        (to != now).then_some(HistoryChange { now, to })
    }

    /// The history setting's value as the editor shows it: the choice, else the channel's own depth once read.
    pub(super) fn history_value(&self, c: &Channel) -> Option<String> {
        let base = self.state.server_admin.history.get(&c.id)?;
        Some(if self.edit_history.is_empty() {
            base.to_string()
        } else {
            self.edit_history.clone()
        })
    }

    fn delete_channel(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        // One action at a time: a second press while the first is in flight is ignored.
        if self.dialogue_busy {
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.dialogue_busy = true;
        self.dialogue_error = None;
        let reply = dilla_client::waited(|| client.server_admin().delete_channel(channel));
        self.run(reply, window, cx, |this, result, _, cx| {
            this.dialogue_busy = false;
            match result {
                Ok(()) => this.dialogue = Dialogue::None,
                Err(e) => {
                    this.dialogue_error = Some(
                        dialogue_failure(&e, || {
                            tf("admin.channelDelete.error.other", &[("code", &e.code)])
                        })
                        .into(),
                    );
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn create_category(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // One action at a time: a second press while the first is in flight is ignored.
        if self.dialogue_busy {
            return;
        }
        let typed = self.category_name.read(cx).value().to_string();
        let value = channel_name(1, &typed);
        if let Some(problem) = name_problem(&value, CHANNEL_NAME_MAX_BYTES) {
            self.dialogue_error = Some(
                match problem {
                    NameProblem::Empty => t("admin.category.error.empty"),
                    NameProblem::Long => t("admin.channel.error.long"),
                    NameProblem::Control => t("create.name.control"),
                }
                .into(),
            );
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            return;
        };
        self.dialogue_busy = true;
        self.dialogue_error = None;
        let reply = client
            .server_admin()
            .create_category(self.community, &value);
        self.run(reply, window, cx, |this, result, window, cx| {
            this.dialogue_busy = false;
            match result {
                Ok(_) => {
                    this.dialogue = Dialogue::None;
                    this.category_name
                        .update(cx, |s, cx| s.set_value("", window, cx));
                }
                Err(e) => {
                    this.dialogue_error =
                        Some(tf("admin.category.error.other", &[("code", &e.code)]).into());
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    // ---- the access picker (Task 8): a draft of chips, written by the edit view's Save ----

    /// What the access picker reads of this server; `None` while the overwrites or `@everyone` are not read, or this
    /// account or the server's owner is unknown.
    pub(super) fn access_inputs(&self) -> Option<AccessInputs> {
        let access = self.access();
        let (Some(everyone), true) = (access.everyone, access.overwrites_loaded) else {
            return None;
        };
        let community_owner = self
            .state
            .communities
            .iter()
            .find(|x| x.id == self.community)
            .map(|x| x.owner)?;
        let me = self.state.account.user_id?;
        let mut rows =
            dilla_client::state::server_admin::overwrites_in(&self.state, self.community)
                .unwrap_or_default();
        if let Some((channel, seen)) = &self.perm_seen {
            rows.retain(|o| o.channel != *channel);
            rows.extend(seen);
        }
        Some(AccessInputs {
            rows,
            everyone,
            owner: access.owner,
            top: access.top,
            community_owner,
            me,
            roles: self
                .state
                .server_admin
                .roles
                .get(&self.community)
                .cloned()
                .unwrap_or_default(),
            members: self
                .state
                .members
                .get(&self.community)
                .cloned()
                .unwrap_or_default(),
        })
    }

    /// The channel's access as read.
    pub(super) fn access_now(&self, channel: ChannelId, inputs: &AccessInputs) -> AccessView {
        let afk = self.afk_channel() == Some(channel);
        access_view(channel, &inputs.rows, &inputs.ctx(), afk)
    }

    /// The channel's access as the draft would make it: the chips, counts and locks of the overwrites its Save would
    /// leave.
    pub(super) fn access_drafted(&self, channel: ChannelId, inputs: &AccessInputs) -> AccessView {
        let afk = self.afk_channel() == Some(channel);
        let rows = drafted_rows(
            channel,
            &inputs.rows,
            inputs.everyone,
            &self.channel_draft(),
        );
        access_view(channel, &rows, &inputs.ctx(), afk)
    }

    /// The picker's draft; `None` while no chip was changed.
    pub fn access_draft(&self) -> Option<AccessDraft> {
        self.access_draft.clone()
    }

    /// The channel's chips as read (what Save would change), `None` while they cannot be read.
    pub fn access_saved(&self, channel: ChannelId) -> Option<AccessDraft> {
        let inputs = self.access_inputs()?;
        Some(draft_of(&self.access_now(channel, &inputs)))
    }

    /// The private-channel question on show: the channel, and whether it asks to make it private.
    pub fn asking_private(&self) -> Option<(ChannelId, bool)> {
        match self.dialogue {
            Dialogue::PrivateAsk(c, on) => Some((c, on)),
            _ => None,
        }
    }

    /// The dialog's draft of the permissions, whole.
    fn channel_draft(&self) -> ChannelDraft {
        ChannelDraft {
            access: self.access_draft.clone(),
            seen: self.perm_seen.clone().map_or_else(Vec::new, |s| s.1),
            entries: self.perm_draft.clone(),
            ..ChannelDraft::default()
        }
    }

    /// The draft of the permissions, when saving it would write anything.
    fn permissions_change(&self, channel: ChannelId) -> Option<ChannelDraft> {
        let draft = self.channel_draft();
        let changed = match self.access_inputs() {
            Some(inputs) => !changes(channel, &inputs.rows, inputs.everyone, &draft).is_empty(),
            // Not readable any more: the Save says so, and the draft is not dropped without a word.
            None => draft.sets_permissions(),
        };
        changed.then_some(draft)
    }

    /// Why saving the draft would write nothing at all ([`save_plan`]): said over Save, which is off.
    pub fn access_held(&self, channel: ChannelId) -> Option<Held> {
        let inputs = self.access_inputs()?;
        save_plan(channel, &inputs.rows, &self.channel_draft(), &inputs.ctx()).err()
    }

    /// The name a target's announcement gives it.
    fn target_name(&self, target: ChipTarget, inputs: &AccessInputs) -> String {
        let label = match target {
            ChipTarget::Everyone => String::new(),
            ChipTarget::Role(id) => inputs
                .roles
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.name.clone())
                .unwrap_or_default(),
            ChipTarget::Member(user) => inputs
                .members
                .iter()
                .find(|m| m.user_id == user)
                .map_or_else(
                    || t("chperm.left.name").to_owned(),
                    access_chips::member_name,
                ),
        };
        access_chips::spoken_name(target, &label)
    }

    /// Changes the draft (made from the channel's chips as read the first time) and says what the change does.
    fn edit_access(
        &mut self,
        channel: ChannelId,
        target: ChipTarget,
        now_sees: bool,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut AccessDraft),
    ) {
        self.perm_draft_starts(channel);
        let Some(inputs) = self.access_inputs() else {
            return;
        };
        let mut draft = self
            .access_draft
            .take()
            .unwrap_or_else(|| draft_of(&self.access_now(channel, &inputs)));
        change(&mut draft);
        self.access_draft = Some(draft);
        let name = self.target_name(target, &inputs);
        let channel_name = self
            .state
            .channel(channel)
            .map_or_else(String::new, |c| c.name.clone());
        let left = matches!(target, ChipTarget::Member(user)
            if !inputs.members.iter().any(|m| m.user_id == user));
        let key = if left {
            "chperm.left.removed"
        } else if now_sees {
            "chperm.access.added"
        } else {
            "chperm.access.removed"
        };
        self.say(tf(key, &[("name", &name), ("channel", &channel_name)]), cx);
        cx.notify();
    }

    /// A chip's remove (its ×, or Delete or Backspace on it). The Everyone chip asks the make-private confirm first.
    pub fn access_remove(
        &mut self,
        channel: ChannelId,
        key: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = access_chips::target_of(key) else {
            return;
        };
        if self.dialogue_busy || self.afk_channel() == Some(channel) {
            return;
        }
        if target == ChipTarget::Everyone {
            self.dialogue = Dialogue::PrivateAsk(channel, true);
            self.dialogue_error = None;
            cx.notify();
            return;
        }
        let excepted = self
            .access_draft
            .clone()
            .or_else(|| self.access_saved(channel))
            .is_some_and(|d| d.except.contains(&target));
        self.edit_access(channel, target, excepted, cx, |d| {
            d.access.retain(|t| *t != target);
            d.except.retain(|t| *t != target);
        });
    }

    /// An Add choice: to the access row, or (`except`) to the Except row. Everyone, added back, asks the make-public
    /// confirm first; it is never an exception.
    pub fn access_add(
        &mut self,
        channel: ChannelId,
        key: &str,
        except: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = access_chips::target_of(key) else {
            return;
        };
        if self.dialogue_busy || self.afk_channel() == Some(channel) {
            return;
        }
        if target == ChipTarget::Everyone {
            if !except {
                self.dialogue = Dialogue::PrivateAsk(channel, false);
                self.dialogue_error = None;
                cx.notify();
            }
            return;
        }
        self.edit_access(channel, target, !except, cx, |d| {
            d.access.retain(|t| *t != target);
            d.except.retain(|t| *t != target);
            if except {
                d.except.push(target);
            } else {
                d.access.push(target);
            }
        });
    }

    /// The private-channel question's confirm: the Everyone chip goes (private) or comes back first (public), in the
    /// draft. Save writes it, with the rest of the draft.
    pub fn confirm_private(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Dialogue::PrivateAsk(channel, make_private) = self.dialogue else {
            return;
        };
        self.dialogue = Dialogue::Edit(channel);
        self.dialogue_error = None;
        self.edit_access(channel, ChipTarget::Everyone, !make_private, cx, |d| {
            d.private = make_private;
            d.access.retain(|t| *t != ChipTarget::Everyone);
            if !make_private {
                d.access.insert(0, ChipTarget::Everyone);
            }
        });
    }

    // ---- a channel's own permissions ----

    /// One cell of Advanced permissions: a change of the dialog's draft, sent by its Save (README §4). An entry whose
    /// overwrites are not read is never replaced (the web's `chperm.error.unread`).
    pub fn perm_set(
        &mut self,
        channel: ChannelId,
        entry: (u8, [u8; 16]),
        bit: u32,
        value: Tri,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The grid is off while the dialog saves: a change then would be lost.
        if self.dialogue_busy {
            return;
        }
        self.perm_draft_starts(channel);
        let Some(inputs) = self.access_inputs() else {
            self.perm_error = Some(t("chperm.error.unread").into());
            cx.notify();
            return;
        };
        let now = self
            .with_perm_draft(channel, &inputs.rows)
            .into_iter()
            .find(|o| o.kind == entry.0 && o.target == entry.1)
            .map(|o| (o.allow, o.deny));
        let masks = dilla_client::features::server_admin::after_change(now, bit, value);
        // With its last choice gone the entry stays on the page: only Remove takes the row from under the hand.
        if masks == (0, 0) && !self.perm_added.contains(&entry) {
            self.perm_added.push(entry);
        }
        self.draft_perm(entry, masks);
        self.perm_error = None;
        cx.notify();
    }

    /// ChannelPermissions.tsx `remove`: the entry leaves the draft's view; Save sends both masks 0, which deletes it.
    fn perm_remove(
        &mut self,
        channel: ChannelId,
        entry: (u8, [u8; 16]),
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.dialogue_busy {
            return;
        }
        self.perm_added.retain(|a| *a != entry);
        if self.perm_open == Some(entry) {
            self.perm_open = None;
        }
        self.perm_draft_starts(channel);
        self.drop_chip(channel, entry);
        self.draft_perm(entry, (0, 0));
        self.perm_error = None;
        cx.notify();
    }

    /// Opens a folded group of the grid, or folds it again.
    fn perm_fold(&mut self, group: &str, cx: &mut Context<Self>) {
        let open = self.perm_unfolded.len();
        self.perm_unfolded.retain(|g| g != group);
        if self.perm_unfolded.len() == open {
            self.perm_unfolded.push(group.to_owned());
        }
        cx.notify();
    }

    /// What the channel's dialog holds that its Save has not sent.
    fn unsaved(&self, channel: ChannelId, cx: &gpui::App) -> Unsaved {
        let Some(c) = self.state.channel(channel) else {
            return Unsaved::Nothing;
        };
        let EditChoices {
            parent,
            slowmode,
            history,
        } = self.choices_for(c);
        let from = self.edited_from(c);
        if self.edit_name.read(cx).value() != from.name.as_str()
            || (c.kind == 0 && self.edit_topic.read(cx).value() != from.topic.as_str())
            || parent != Parent::Keep
            || slowmode.is_some()
            || history.is_some()
            || self.bot_draft.is_some()
        {
            Unsaved::Channel
        } else if self.permissions_change(channel).is_some() {
            Unsaved::Permissions
        } else {
            Unsaved::Nothing
        }
    }

    /// "Set in Roles": the server's roles open in the dialog's place, after a question when something is unsaved.
    pub fn ask_roles(&mut self, channel: ChannelId, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialogue_busy {
            return;
        }
        if self.unsaved(channel, cx) == Unsaved::Nothing {
            self.go_to_roles(window, cx);
        } else {
            self.to_roles = Some(channel);
            cx.notify();
        }
    }

    /// The question's words: what Discard changes throws away.
    fn to_roles_body(&self, channel: ChannelId, cx: &gpui::App) -> String {
        let name = self.state.channel(channel).map_or("", |c| c.name.as_str());
        let key = match self.unsaved(channel, cx) {
            Unsaved::Permissions => "chperm.toRoles.permissions",
            Unsaved::Channel | Unsaved::Nothing => "chperm.toRoles.channel",
        };
        tf(key, &[("name", name)])
    }

    fn go_to_roles(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.to_roles = None;
        self.dialogue = Dialogue::None;
        self.dialogue_error = None;
        cx.emit(BodyEvent::OpenSection(ServerSection::Roles));
        cx.notify();
    }

    // ---- GIFs ----

    fn save_gif_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The key lives in a wiping buffer from the field on, and the field is emptied as soon as it is taken: a refusal
        // leaves nothing typed behind.
        let key = zeroize::Zeroizing::new(self.gif_key.read(cx).value().to_string());
        if !gif_key_valid(&key) {
            self.gif_error = Some(t("gif.settings.invalid").into());
            cx.notify();
            return;
        }
        let Some(admin) = self.admin() else {
            return;
        };
        if self.gif_busy {
            return;
        }
        self.gif_busy = true;
        self.gif_error = None;
        self.gif_key.update(cx, |s, cx| s.set_value("", window, cx));
        let reply = admin.set_gif_key(self.community, key);
        self.run_answer(reply, window, cx, |this, result, _window, cx| {
            this.gif_busy = false;
            match result {
                Ok(()) => {
                    this.gif_editing = false;
                    this.say(t("gif.settings.saved").to_owned(), cx);
                }
                Err(e) => this.gif_error = Some(gif_error(&e).into()),
            }
            cx.notify();
        });
        cx.notify();
    }

    /// The server these settings are of.
    pub fn community(&self) -> CommunityId {
        self.community
    }

    /// The Giphy key's Remove asks first (README §7, O1).
    pub(super) fn ask_remove_gif_key(&mut self, cx: &mut Context<Self>) {
        if !self.gif_busy {
            self.dialogue = Dialogue::RemoveGifKey;
            self.dialogue_error = None;
            cx.notify();
        }
    }

    pub(super) fn remove_gif_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(admin) = self.admin() else {
            return;
        };
        if self.gif_busy {
            return;
        }
        self.gif_busy = true;
        self.gif_error = None;
        self.dialogue_error = None;
        let reply = admin.clear_gif_key(self.community);
        self.run_answer(reply, window, cx, |this, result, _, cx| {
            this.gif_busy = false;
            match result {
                Ok(()) => {
                    this.gif_editing = false;
                    this.dialogue = Dialogue::None;
                    this.say(t("gif.settings.removed").to_owned(), cx);
                }
                Err(e) => this.dialogue_error = Some(gif_error(&e).into()),
            }
            cx.notify();
        });
        cx.notify();
    }

    /// Rating saves at once (README §4): the row says Saved, or that it is back where it was, with Try again.
    pub fn pick_rating(&mut self, rating: GifRating, window: &mut Window, cx: &mut Context<Self>) {
        let Some(admin) = self.admin() else {
            return;
        };
        if self.gif_busy {
            return;
        }
        let previous = self
            .state
            .server_admin
            .gifs
            .get(&self.community)
            .map(|g| g.rating)
            .unwrap_or_default();
        self.gif_busy = true;
        self.gif_error = None;
        let reply = admin.set_gif_rating(self.community, rating);
        let (tx, rx) = tokio::sync::oneshot::channel::<Result<(), ()>>();
        let this = cx.entity().downgrade();
        let retry: crate::screens::settings_status::Retry = Rc::new(move |window, cx| {
            let _ = this.update(cx, |b, cx| b.pick_rating(rating, window, cx));
        });
        crate::screens::settings_status::track(
            rx,
            (
                crate::slots::SectionId::Server(ServerSection::Emoji),
                "gif-rating".into(),
            ),
            SharedString::from(t(&format!("gif.rating.{}", previous.wire()))),
            retry,
            window,
            cx,
        );
        self.run_answer(reply, window, cx, move |this, result, _, cx| {
            this.gif_busy = false;
            let _ = tx.send(result.map_err(|_| ()));
            cx.notify();
        });
        cx.notify();
    }

    // ---- invites ----

    fn make_invite(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        if self.making {
            return;
        }
        self.making = true;
        self.invite_message = None;
        let (max_uses, ttl) = (self.uses, self.ttl);
        let note = model::made_note(max_uses, ttl);
        let reply = client
            .server_admin()
            .create_invite(self.community, max_uses, ttl);
        self.run(reply, window, cx, move |this, result, window, cx| {
            this.making = false;
            match result {
                Ok(created) => {
                    this.host = host_of(&created.url);
                    this.made = Some(Made {
                        id: created.id,
                        url: created.url,
                        note,
                    });
                    this.load_for(ServerSection::Invites, window, cx);
                }
                Err(e) => {
                    this.invite_message = Some((
                        if e.forbidden() {
                            t("invite.error.forbidden").to_owned()
                        } else {
                            tf("invite.error.other", &[("code", &e.code)])
                        }
                        .into(),
                        true,
                    ));
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn copy_invite(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.made.as_ref().map(|m| m.url.clone()) else {
            log::debug!("invite copy: pressed with no link shown");
            return;
        };
        // InvitesSection.tsx `copy`: the link goes away only once it is on the clipboard; a refused copy keeps it and
        // says so (`invite.blocked`).
        if copy_link(&url, cx) {
            self.made = None;
            self.say(t("serverSettings.invites.copied").to_owned(), cx);
        } else {
            self.invite_message = Some((t("invite.blocked").to_owned().into(), false));
        }
        cx.notify();
    }

    /// Revoke asks first (README §7): the confirm opens on the link.
    pub(super) fn ask_revoke(&mut self, invite: InviteId, cx: &mut Context<Self>) {
        if self.busy_invite.is_some() {
            return;
        }
        self.dialogue = Dialogue::Revoke(invite);
        self.dialogue_error = None;
        cx.notify();
    }

    /// The revoke confirm's Revoke: the link stops working; the confirm closes, or says why it did not.
    pub(super) fn revoke_invite(
        &mut self,
        invite: InviteId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy_invite.is_some() || self.dialogue_busy {
            return;
        }
        let Some(admin) = self.admin() else {
            return;
        };
        self.busy_invite = Some(invite);
        self.dialogue_busy = true;
        self.dialogue_error = None;
        self.invite_message = None;
        let reply = admin.revoke_invite(self.community, invite);
        self.run_answer(reply, window, cx, move |this, result, _, cx| {
            this.busy_invite = None;
            this.dialogue_busy = false;
            match result {
                Ok(()) => {
                    this.dialogue = Dialogue::None;
                    this.made = after_revoke(this.made.take(), invite);
                    this.say(t("admin.invites.revoked").to_owned(), cx);
                }
                Err(e) => {
                    this.dialogue_error = Some(
                        if e.forbidden() {
                            t("admin.invites.error.forbidden").to_owned()
                        } else {
                            tf("admin.invites.error.other", &[("code", &e.code)])
                        }
                        .into(),
                    );
                }
            }
            cx.notify();
        });
        cx.notify();
    }
}

fn overview_error(e: &AdminError) -> String {
    if e.status_is(409) {
        t("admin.overview.error.conflict").to_owned()
    } else if e.forbidden() {
        t("admin.overview.error.forbidden").to_owned()
    } else if e.refused() {
        t("admin.overview.error.refused").to_owned()
    } else {
        tf("admin.overview.error.other", &[("code", &e.code)])
    }
}

fn gif_error(e: &AdminError) -> String {
    if e.forbidden() {
        t("gif.settings.forbidden").to_owned()
    } else {
        tf("gif.settings.error", &[("code", &e.code)])
    }
}

/// What a refused dialogue request says: the unreachable-server copy for `E_NETWORK` (the request could not be sent in
/// time), else `otherwise` (the dialogue's own line by the refusal).
fn dialogue_failure(e: &AdminError, otherwise: impl FnOnce() -> String) -> String {
    if e.code == "E_NETWORK" {
        failure_text(&e.code)
    } else {
        otherwise()
    }
}

/// ChannelEditFlow.tsx `submit`'s refusal, for the fields and the history depth alike.
fn edit_failure(e: &AdminError) -> String {
    if e.forbidden() {
        t("admin.channel.error.forbidden").to_owned()
    } else if e.status_is(404) {
        t("admin.channel.error.gone").to_owned()
    } else if e.refused() {
        t("admin.channel.error.refused").to_owned()
    } else {
        tf("admin.channel.error.other", &[("code", &e.code)])
    }
}

/// ChannelPermissions.tsx `refusalText`.
fn permission_error(e: &AdminError) -> String {
    if e.code == "E_ENTRIES_CHANGED" {
        t("chperm.error.changed").to_owned()
    } else if e.code == "E_MEMBERS_UNREAD" {
        t("chperm.error.members").to_owned()
    } else if e.code == "E_SHOWS_NEW" {
        t("chperm.access.showsNew").to_owned()
    } else if e.forbidden() {
        t("chperm.error.forbidden").to_owned()
    } else if e.code == "E_WOULD_HIDE" {
        t("chperm.error.hidden").to_owned()
    } else if e.code == "E_BAD_INPUT" {
        t("chperm.error.unread").to_owned()
    } else if e.status_is(404) {
        t("chperm.error.gone").to_owned()
    } else {
        tf("chperm.error.other", &[("code", &e.code)])
    }
}

/// Create.tsx `channelName`: a text channel as a lower-case slug (`ship-talk`), a voice channel or category as typed, trimmed.
fn channel_name(kind: u8, raw: &str) -> String {
    if kind == 0 {
        dilla_client::features::signup::slug_channel_name(raw)
    } else {
        raw.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

/// The host of an invite link.
fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| {
            u.host_str().map(|h| {
                u.port()
                    .map_or_else(|| h.to_owned(), |p| format!("{h}:{p}"))
            })
        })
        .unwrap_or_default()
}

impl Render for Body {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dilla_desktop_ui::ledge::begin(window, cx);
        let section = self.section;
        if !self.requested.contains(&section) {
            self.requested.push(section);
            self.load_for(section, window, cx);
        }
        let content: Vec<AnyElement> = match section {
            ServerSection::Overview => self.overview_section(window, cx),
            ServerSection::Channels => self.channels_section(window, cx),
            // Emoji & GIFs (the settings redesign): the custom emoji, then the GIFs body, each as it was drawn (the
            // redesign's groups come later).
            ServerSection::Emoji => self.emoji_section(window, cx),
            ServerSection::Invites => self.invites_section(window, cx),
            ServerSection::NewMembers => self.new_members_page(window, cx),
            ServerSection::Danger => self.danger_section(window, cx),
            // Other areas' sections: their own hooks draw them.
            _ => Vec::new(),
        };
        let mut column = div().flex().flex_col().w_full();
        for part in content {
            column = column.child(part);
        }
        column.into_any_element()
    }
}

/// Puts `url` on the clipboard and reads it back: whether the clipboard now holds it (the web's `copied()` promise).
/// The debug line tells a press that never arrived (no line) from a clipboard that refused the text (`false`).
fn copy_link(url: &str, cx: &mut gpui::App) -> bool {
    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.to_owned()));
    let copied = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .is_some_and(|text| text == url);
    log::debug!("invite copy: pressed, the clipboard holds the link: {copied}");
    copied
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings → Invites → Copy puts the link on the clipboard and says so (Mac report, 2026-11-16).
    #[gpui::test]
    fn copy_puts_the_link_on_the_clipboard(cx: &mut gpui::TestAppContext) {
        let url = "https://chat.example/invite/Zk3x9QmT2vPLw8";
        assert!(cx.update(|cx| copy_link(url, cx)));
        assert_eq!(
            cx.read_from_clipboard().and_then(|i| i.text()).as_deref(),
            Some(url)
        );
    }

    fn refusal(status: u16, code: &str) -> ApiError {
        ApiError {
            status,
            code: code.into(),
            detail: String::new(),
            retry_after_ms: None,
            extra: Vec::new(),
        }
    }

    #[test]
    fn revoking_the_made_link_takes_its_card_away() {
        let made = || {
            Some(Made {
                id: InviteId([7; 16]),
                url: "https://dilla.chat/i/CODE".into(),
                note: String::new(),
            })
        };
        assert!(after_revoke(made(), InviteId([7; 16])).is_none());
        let other =
            after_revoke(made(), InviteId([8; 16])).expect("another link's revoke keeps the card");
        assert_eq!(other.url, "https://dilla.chat/i/CODE");
        assert!(after_revoke(None, InviteId([7; 16])).is_none());
    }

    /// BotSection.tsx `joinRoleDirty` and `reset`: dirty only once the setting is read and the pick differs from it;
    /// reset puts the saved role back. No installation is never dirty.
    #[test]
    fn the_join_role_draft_is_dirty_only_against_a_read_setting() {
        let crew = [7; 16];
        let mut d = JoinRoleDraft {
            value: Some(crew),
            ..JoinRoleDraft::default()
        };
        assert!(!d.dirty(), "nothing read yet");
        d.loaded = Some(None);
        assert!(!d.dirty(), "no installation");
        d.loaded = Some(Some(JoinRoleSetting {
            role: None,
            installation: [1; 16],
        }));
        assert!(d.dirty());
        d.error = Some("x".into());
        d.reset();
        assert_eq!((d.value, d.error.as_deref()), (None, None));
        assert!(!d.dirty());
    }

    /// w2-bot-review I-D1 (BotSection.tsx: the read with `manageCommunity && manageRoles`, `canSavePage`): the Join roles
    /// page needs both Manage Roles and Manage Server; Manage Roles alone neither reads nor saves.
    #[test]
    fn join_roles_need_manage_roles_and_manage_server() {
        use dilla_client::state::server_admin::Access;
        let access = |loaded, manage_community, manage_roles| Access {
            loaded,
            manage_community,
            manage_roles,
            ..Access::default()
        };
        assert!(join_role_permitted(&access(true, true, true)));
        assert!(
            !join_role_permitted(&access(true, false, true)),
            "a role manager"
        );
        assert!(!join_role_permitted(&access(true, true, false)));
        assert!(!join_role_permitted(&access(false, true, true)), "not read");
        let mut d = JoinRoleDraft {
            loaded: Some(Some(JoinRoleSetting {
                role: None,
                installation: [1; 16],
            })),
            value: Some([7; 16]),
            ..JoinRoleDraft::default()
        };
        assert!(d.dirty());
        assert!(!d.can_save(), "not permitted");
        d.permitted = true;
        assert!(d.can_save());
        d.busy = true;
        assert!(!d.can_save());
        d.installation_changed();
        assert_eq!(d.error.as_deref(), Some(t("admin.bot.error.conflict")));
    }

    /// w2-fix1 re-review (BotSection.tsx's join role effect runs again whenever `access.loaded`, `manageCommunity` or
    /// `manageRoles` change): a read made without the permissions (or with no access read at all) reads nothing and
    /// leaves the page unread, so it says neither "requires a Bot" nor anything else of a read; once the permissions are
    /// there, the page reads again, once.
    #[test]
    fn join_roles_are_read_again_once_the_permissions_come() {
        use dilla_client::state::server_admin::Access;
        let permitted = Access {
            loaded: true,
            manage_community: true,
            manage_roles: true,
            ..Access::default()
        };
        let mut d = JoinRoleDraft {
            reading: true,
            ..JoinRoleDraft::default()
        };
        assert!(!d.needs_read(&permitted), "a read in flight");
        d.answer(Ok(None));
        assert_eq!(d.loaded, None, "nothing read: no 'requires a Bot' note");
        assert!(!d.reading);
        assert!(!d.needs_read(&Access::default()), "still not permitted");
        assert!(d.needs_read(&permitted), "permitted now: read again");
        d.reading = true;
        d.answer(Ok(Some(Some(([7; 16].into(), [1; 16])))));
        assert_eq!(
            d.setting(),
            Some(JoinRoleSetting {
                role: Some([7; 16]),
                installation: [1; 16]
            })
        );
        assert!(!d.needs_read(&permitted), "read with the permissions");
        d.answer(Err(refusal(500, "E_BOOM")));
        assert_eq!(d.loaded, Some(None));
        assert!(d.error.is_some());
        assert!(
            !d.needs_read(&permitted),
            "a refused read is not retried by itself"
        );
    }

    /// BotSection.tsx `errorMessage`.
    #[test]
    fn a_bot_refusal_is_worded_as_the_web_words_it() {
        assert_eq!(
            bot_error(&refusal(403, "E_X")),
            t("admin.bot.error.forbidden")
        );
        assert_eq!(
            bot_error(&refusal(0, "E_FORBIDDEN")),
            t("admin.bot.error.forbidden")
        );
        assert_eq!(
            bot_error(&refusal(409, "E_X")),
            t("admin.bot.error.conflict")
        );
        assert_eq!(
            bot_error(&refusal(500, "E_BOOM")),
            tf("admin.bot.error.other", &[("code", "E_BOOM")])
        );
    }
}
