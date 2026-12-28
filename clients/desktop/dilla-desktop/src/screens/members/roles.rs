//! Server settings → Roles: packages/web/src/screens/admin/RolesSection.tsx. The role list beside the selected role's
//! editor (`RoleEditor`), as the settings redesign draws it (README §8b, Task 18): the list highest first, the editor's
//! header with Move up, Move down and Delete role, and five accordions (Name and display, then the four permission
//! groups). The name is a draft held by the settings guard; every other change saves at once through the client's roles
//! API, one after another, and says so in its row.
//!
//! The gates are the web's, and advisory (the instance decides every request again): a role at or above my highest role
//! (when I am not the owner) shows but cannot change, and a permission I do not hold, as the one resolver
//! (`features::roles::perm::resolve_community`, through `held_bits`) answers it, cannot be given or taken.

use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::rc::Rc;

use dilla_client::Client;
use dilla_client::features::roles::perm::{self, PermKey, ROLE_PERM_GROUPS};
use dilla_client::features::roles::{
    Direction, PermLock, ROLE_NAME_MAX_BYTES, RolePatch, permission_lock,
};
use dilla_client::state::roles::{RoleId, RoleSummary};
use dilla_client::state::{AppState, CommunityId};
use dilla_client::sync::api::ApiError;
use gpui::{
    AnyElement, App, AppContext, Entity, FocusHandle, InteractiveElement, IntoElement,
    ParentElement, SharedString, Styled, Subscription, Window, WindowId, div,
};
use gpui_component::input::{InputEvent, InputState};

use dilla_desktop_ui::components::button::{Button, ButtonSize, ButtonVariant};
use dilla_desktop_ui::components::icon_button::{IconButton, IconButtonSize};
use dilla_desktop_ui::components::members::role_editor::{
    EditorLabels, EditorRole, RoleEditor, swatches,
};
use dilla_desktop_ui::components::settings::accordion::Accordion;
use dilla_desktop_ui::components::settings::frame::{Section as Page, section_head};
use dilla_desktop_ui::components::settings::row::{RowStatus, SettingsRow};
use dilla_desktop_ui::components::settings::states::Skeleton;
use dilla_desktop_ui::components::tag::TagTone;
use dilla_desktop_ui::components::text_field::TextField;
use dilla_desktop_ui::components::toggle::Toggle;
use dilla_desktop_ui::icon_names::IconName;
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, font, radius, settings, text};

use crate::router::ServerSection;
use crate::screens::settings_host::Dest;
use crate::screens::settings_reveal::RevealTarget;
use crate::screens::settings_status;
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};

use super::{ensure_loaded, hex, my_bits, request_role_delete, role_delete_dialog, ui};

/// The four permission groups (Expand all acts on these only).
const PERM_GROUPS: [&str; 4] = ["general", "moderation", "voice", "music"];

/// RolesSection.tsx `NEW_ROLE_COLOR`: a new role is grey, with View channels and Send messages.
pub const NEW_ROLE_COLOR: u32 = 0xB0_BEC5;
pub const NEW_ROLE_ALLOW: u32 = perm::VIEW_CHANNEL | perm::SEND_MESSAGES;

/// The settings redesign's order (README §4, "highest first, @everyone last"): the roles from the highest down (ties by
/// id), then @everyone.
pub fn order_roles(all: &[RoleSummary], everyone: Option<RoleId>) -> Vec<RoleSummary> {
    let is_everyone = |r: &RoleSummary| Some(r.id) == everyone || r.position == 0;
    let mut rest: Vec<RoleSummary> = all.iter().filter(|r| !is_everyone(r)).cloned().collect();
    rest.sort_by(|a, b| b.position.cmp(&a.position).then(a.id.cmp(&b.id)));
    rest.into_iter()
        .chain(all.iter().filter(|r| is_everyone(r)).cloned())
        .collect()
}

/// The role editor's five accordions (README §8b), in order: Name and display, then the four permission groups.
pub const GROUPS: [&str; 5] = ["display", "general", "moderation", "voice", "music"];

/// The groups open when the settings open: Name and display, and General.
pub fn default_open() -> BTreeSet<&'static str> {
    ["display", "general"].into_iter().collect()
}

/// The permissions that neither the server nor the apps act on: still switchable, tagged "No effect yet" with the hint
/// "Kept for later. It changes nothing in this version.". A permission with any enforcement is not listed here: its own
/// hint (`perm.<key>.hint`) says what it lets a member do.
pub const NO_EFFECT: [PermKey; 1] = [PermKey::Nicknames];

/// A permission group's summary: "6 of 9 on".
pub fn summary(on: usize, total: usize) -> String {
    tf(
        "settingsRedesign.roles.summary",
        &[("on", &on.to_string()), ("total", &total.to_string())],
    )
}

/// The search anchor of a permission row: `role-perm-<key>`.
pub fn perm_anchor(key: PermKey) -> &'static str {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    // App-wide by design: one fixed name per permission, made once.
    static ANCHORS: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
    ANCHORS
        .get_or_init(|| {
            PermKey::ALL
                .iter()
                .map(|k| {
                    let name: &'static str =
                        Box::leak(format!("role-perm-{}", k.key()).into_boxed_str());
                    (k.key(), name)
                })
                .collect()
        })
        .get(key.key())
        .copied()
        .unwrap_or("role-perm")
}

/// The permission group that holds `key`.
fn group_of(key: PermKey) -> Option<&'static str> {
    ROLE_PERM_GROUPS
        .iter()
        .find(|(_, keys)| keys.contains(&key))
        .map(|(g, _)| *g)
}

/// A permission row's save status key: the role's own (a failure on Crew is never shown on Deck's row).
pub fn row_key(role: &RoleId, key: PermKey) -> settings_status::RowKey {
    (
        SectionId::Server(ServerSection::Roles),
        SharedString::from(format!("perm-{}-{}", hex(role), key.key())),
    )
}

/// One permission row of the editor: the key, whether the role allows it, and its lock (`None`: may toggle).
pub type PermRow = (PermKey, bool, Option<PermLock>);

/// What the section draws for the viewer, from the state alone (RolesSection.tsx's derived values).
#[derive(Clone, Debug)]
pub struct RolesView {
    pub ordered: Vec<RoleSummary>,
    /// The role open in the editor: the chosen one while it is listed, else the top role below @everyone, else @everyone.
    pub role: Option<RoleSummary>,
    pub everyone: Option<RoleId>,
    pub owner: bool,
    pub top: u32,
    /// The access is read and carries manage_roles.
    pub can_manage: bool,
    /// The open role may change: I may manage roles, it is below my rank, and no new role is awaited (fix round 1, M4).
    pub editable: bool,
    /// The bits I hold community-wide (everything for the owner and administrators).
    pub mine: u32,
}

/// Why a typed name is not saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameProblem {
    Empty,
    Long,
}

/// A role's context-menu entry (RolesSection.tsx `menuItems`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RoleMenu {
    Up,
    Down,
    Hoist(bool),
    Mentionable(bool),
    Delete,
}

/// The open role's two display options as the editor draws them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoleOptions {
    /// "Show separately in the member list".
    pub hoist: bool,
    /// "Anyone can mention this role".
    pub mentionable: bool,
    /// They may be changed (else drawn read-only).
    pub editable: bool,
}

impl RolesView {
    /// The view of `community` with `chosen` asked for, while `awaiting` (a role New role made) is not listed yet.
    pub fn of(
        state: &AppState,
        community: CommunityId,
        chosen: Option<RoleId>,
        awaiting: Option<RoleId>,
    ) -> Self {
        let access = state.roles.access_of(community);
        let everyone = access.everyone_id.or_else(|| {
            state
                .roles
                .roles_of(community)
                .iter()
                .find(|r| r.position == 0)
                .map(|r| r.id)
        });
        let ordered = order_roles(state.roles.roles_of(community), everyone);
        let role = chosen
            .and_then(|id| ordered.iter().find(|r| r.id == id))
            .or_else(|| ordered.iter().find(|r| Some(r.id) != everyone))
            .or_else(|| ordered.first())
            .cloned();
        let awaiting = awaiting.filter(|id| !ordered.iter().any(|r| r.id == *id));
        let can_manage = access.loaded && access.manage_roles;
        let mut view = Self {
            ordered,
            role: None,
            everyone,
            owner: access.owner,
            top: access.top,
            can_manage,
            editable: false,
            mine: my_bits(state, community),
        };
        view.editable = role
            .as_ref()
            .is_some_and(|r| can_manage && !view.locked(r) && awaiting.is_none_or(|a| a == r.id));
        view.role = role;
        view
    }

    /// RolesSection.tsx `locked`: at or above my highest role, unless I own the server.
    pub fn locked(&self, r: &RoleSummary) -> bool {
        !self.owner && r.position >= self.top
    }

    pub fn is_everyone(&self, r: &RoleSummary) -> bool {
        Some(r.id) == self.everyone || r.position == 0
    }

    /// The open role's permission rows in the prototype's groups: on, and the lock (`None`: may toggle).
    pub fn permission_rows(&self, allow: u32) -> Vec<(&'static str, Vec<PermRow>)> {
        ROLE_PERM_GROUPS
            .iter()
            .map(|(group, keys)| {
                (
                    *group,
                    keys.iter()
                        .map(|k| {
                            (
                                *k,
                                allow & k.bit() != 0,
                                permission_lock(self.editable, self.mine, k.bit()),
                            )
                        })
                        .collect(),
                )
            })
            .collect()
    }

    /// A toggle of `key` to `on` on the open role, from its current `allow`: the patch to save, or `None` when the gate
    /// refuses it (the screen checks it again before anything is sent).
    pub fn permission_patch(&self, allow: u32, key: PermKey, on: bool) -> Option<RolePatch> {
        if permission_lock(self.editable, self.mine, key.bit()).is_some() {
            return None;
        }
        let next = if on {
            allow | key.bit()
        } else {
            allow & !key.bit()
        };
        (next != allow).then(|| RolePatch {
            allow: Some(next),
            ..RolePatch::default()
        })
    }

    /// A colour picked for the open role (@everyone has none).
    pub fn color_patch(&self, current: u32, chosen: u32) -> Option<RolePatch> {
        let role = self.role.as_ref()?;
        (self.editable && !self.is_everyone(role) && chosen != current).then(|| RolePatch {
            color: Some(chosen),
            ..RolePatch::default()
        })
    }

    /// RolesSection.tsx `commitName`: the typed name, NFC and trimmed. `Ok(None)` when nothing changes (or it may not).
    pub fn name_patch(&self, typed: &str) -> Result<Option<RolePatch>, NameProblem> {
        let Some(role) = self.role.as_ref() else {
            return Ok(None);
        };
        if !self.editable || self.is_everyone(role) {
            return Ok(None);
        }
        let shown = dilla_client::features::server_admin::nfc(typed)
            .trim()
            .to_owned();
        if shown == role.name {
            return Ok(None);
        }
        if shown.is_empty() {
            return Err(NameProblem::Empty);
        }
        if shown.len() > ROLE_NAME_MAX_BYTES {
            return Err(NameProblem::Long);
        }
        Ok(Some(RolePatch {
            name: Some(shown),
            ..RolePatch::default()
        }))
    }

    /// Whether the two display options of `r` may be changed: not on @everyone, not without manage_roles, not on a
    /// locked role. The context menu and the editor's check boxes both go by it.
    fn options_open(&self, r: &RoleSummary) -> bool {
        !self.is_everyone(r) && self.can_manage && !self.locked(r)
    }

    /// The open role's display options with `hoist` and `mentionable` as shown (the optimistic values); `None` for
    /// @everyone, which has none. Read-only when the role is locked or I may not manage roles.
    pub fn options(&self, hoist: bool, mentionable: bool) -> Option<RoleOptions> {
        let role = self.role.as_ref()?;
        (!self.is_everyone(role)).then_some(RoleOptions {
            hoist,
            mentionable,
            editable: self.editable,
        })
    }

    /// Setting display option `option` (`"hoist"` or `"mentionable"`) of role `id` to `on`: the patch to save, or
    /// `None` when the gate refuses it (the menu's gate: not @everyone, manage_roles, not locked).
    pub fn option_patch(&self, id: RoleId, option: &str, on: bool) -> Option<RolePatch> {
        let r = self.ordered.iter().find(|r| r.id == id)?;
        if !self.options_open(r) {
            return None;
        }
        match option {
            "hoist" => Some(RolePatch {
                hoist: Some(on),
                ..RolePatch::default()
            }),
            "mentionable" => Some(RolePatch {
                mentionable: Some(on),
                ..RolePatch::default()
            }),
            _ => None,
        }
    }

    /// The context menu of `id`: empty for @everyone, without manage_roles, or for a locked role.
    pub fn menu(&self, id: RoleId) -> Vec<RoleMenu> {
        let Some(r) = self.ordered.iter().find(|r| r.id == id) else {
            return Vec::new();
        };
        if !self.options_open(r) {
            return Vec::new();
        }
        let movable: Vec<&RoleSummary> = self
            .ordered
            .iter()
            .filter(|x| !self.is_everyone(x) && !self.locked(x))
            .collect();
        let at = movable.iter().position(|x| x.id == id);
        let mut items = Vec::new();
        if at.is_some_and(|i| i > 0) {
            items.push(RoleMenu::Up);
        }
        if at.is_some_and(|i| i + 1 < movable.len()) {
            items.push(RoleMenu::Down);
        }
        items.extend([
            RoleMenu::Hoist(r.hoist),
            RoleMenu::Mentionable(r.mentionable),
            RoleMenu::Delete,
        ]);
        items
    }
}

/// A change saved after the ones before it (a fast run of toggles applies in order).
#[derive(Clone)]
struct Save {
    community: CommunityId,
    role: RoleId,
    what: Change,
}

/// What a queued save changes.
#[derive(Clone)]
enum Change {
    /// A whole patch (the name, the colour, a display option).
    Patch(RolePatch),
    /// One permission bit set to `on`: the patch is made when it is sent, from the role's allow then (with the bits
    /// saved since and not yet in the state), so a retry or a save queued behind a failure carries no other bit. Its
    /// row says Saved, or that it is back to on or off with Try again.
    Perm { key: PermKey, on: bool },
}

/// An optimistic change, shown until the instance's own answer replaces the role (or the save fails).
#[derive(Clone)]
struct Override {
    base: RoleSummary,
    allow: u32,
    color: u32,
    hoist: bool,
    mentionable: bool,
}

impl Override {
    /// The role as shown (allow, colour, hoist, mentionable): the optimistic change over `role`, which it was made on.
    fn shown(over: Option<&Self>, role: &RoleSummary) -> (u32, u32, bool, bool) {
        over.map_or(
            (role.allow, role.color, role.hoist, role.mentionable),
            |o| (o.allow, o.color, o.hoist, o.mentionable),
        )
    }
}

/// The section's state of one window.
#[derive(Default)]
pub struct RolesUi {
    name: Option<Entity<InputState>>,
    _name_events: Option<Subscription>,
    /// The role the name field shows, and the text the section last put in it.
    field: Option<(CommunityId, RoleId, String)>,
    /// The role whose name is being typed (its draft is the field's text).
    draft: Option<RoleId>,
    name_error: Option<String>,
    status: Option<(String, bool)>,
    over: Option<Override>,
    awaiting: Option<RoleId>,
    queue: VecDeque<Save>,
    saving: bool,
    /// Permission bits saved and not yet in the state's role (its event is on its way): a later patch is made on top.
    applied: Vec<Applied>,
    /// The permission save on its way, and whether the state has shown its bit since it went: an ack for a bit the
    /// state already showed (and someone may have flipped since) lays nothing over the state.
    in_flight: Option<(Applied, bool)>,
    /// The line a failed move put up: a move that lands takes this one away, never another alert.
    move_line: Option<String>,
    /// A move is on its way: another press waits for it.
    moving: bool,
    /// A New role is on its way: another click is ignored until it answers, so one click makes one role (review I-E1).
    creating: bool,
    focus: Vec<FocusHandle>,
    /// Which accordions are open: kept while the settings stay open, the default again when they open anew
    /// ([`reset_open`]). Never persisted.
    open: Option<BTreeSet<&'static str>>,
    /// The name draft's link to the settings guard: Save and Reset ask here, the next draw does it.
    name_asks: Rc<RefCell<NameAsks>>,
    /// A role chosen while the name had a draft: opened once the draft is discarded.
    pending_role: Option<RoleId>,
    #[cfg(feature = "test-hooks")]
    calls: Option<Rc<RefCell<Vec<String>>>>,
    /// Tests: the role saves sent and waiting for the test's answer.
    #[cfg(feature = "test-hooks")]
    saves: Option<VecDeque<SaveAnswer>>,
}

/// A permission bit saved and not yet shown by the state: its community, role, permission and value.
type Applied = (CommunityId, RoleId, PermKey, bool);

/// Forgets the saved bits `state` shows, and those of roles it no longer has.
fn prune(applied: &mut Vec<Applied>, state: &AppState) {
    applied.retain(|(community, role, key, on)| {
        state
            .roles
            .roles_of(*community)
            .iter()
            .find(|r| r.id == *role)
            .is_some_and(|r| (r.allow & key.bit() != 0) != *on)
    });
}

/// Whether `state` shows `entry`'s bit.
fn shows(state: &AppState, (community, role, key, on): &Applied) -> bool {
    state
        .roles
        .roles_of(*community)
        .iter()
        .find(|r| r.id == *role)
        .is_some_and(|r| (r.allow & key.bit() != 0) == *on)
}

impl RolesUi {
    /// A state seen: the saved bits it shows (or whose role it lost) are forgotten, and a save on its way notes that the
    /// state showed its bit.
    fn follow(&mut self, state: &AppState) {
        prune(&mut self.applied, state);
        if let Some((entry, seen)) = self.in_flight.as_mut()
            && shows(state, entry)
        {
            *seen = true;
        }
    }
}

/// A new state: every window forgets the saved bits it shows and the roles it lost (an outside change after them is
/// never undone by a later save).
pub fn follow_state(state: &AppState, cx: &mut App) {
    crate::per_window::each_mut::<RolesUi>(cx, |_, r| r.follow(state));
}

/// Tests (feature `test-hooks`): how many saved bits window `w` still lays over the state.
#[cfg(feature = "test-hooks")]
pub fn applied_for_tests(w: WindowId, cx: &mut App) -> usize {
    roles_ui(w, cx).applied.len()
}

/// What finishes a save once its answer is in.
#[cfg(feature = "test-hooks")]
type SaveAnswer = Box<dyn FnOnce(Result<(), ApiError>, &mut App)>;

/// What the settings guard asked of the role name's draft.
#[derive(Default)]
struct NameAsks {
    save: bool,
    reset: bool,
}

/// The role name's draft as the settings guard's open section.
struct NameDraft(Rc<RefCell<NameAsks>>);

impl crate::edit_state::Section for NameDraft {
    fn save(&mut self) -> bool {
        self.0.borrow_mut().save = true;
        true
    }

    fn reset(&mut self) {
        self.0.borrow_mut().reset = true;
    }
}

/// Tests (feature `test-hooks`): window `w`'s role moves are written to `calls` ("up <hex>", "down <hex>"), and its role
/// saves too ("save <hex> allow=<n>", "save <hex> patch"), each waiting for [`answer_save_for_tests`].
#[cfg(feature = "test-hooks")]
pub fn record_calls_for_tests(w: WindowId, calls: Rc<RefCell<Vec<String>>>, cx: &mut App) {
    let r = roles_ui(w, cx);
    r.calls = Some(calls);
    r.saves = Some(VecDeque::new());
}

/// Tests (feature `test-hooks`): answers the oldest role save of window `w` sent while recording (`Err` with `code`).
/// Returns whether one was waiting.
#[cfg(feature = "test-hooks")]
pub fn answer_save_for_tests(w: WindowId, failed: Option<&str>, cx: &mut App) -> bool {
    let Some(finish) = roles_ui(w, cx).saves.as_mut().and_then(VecDeque::pop_front) else {
        return false;
    };
    let answer = match failed {
        None => Ok(()),
        Some(code) => Err(ApiError {
            status: 500,
            code: code.to_owned(),
            detail: String::new(),
            retry_after_ms: None,
            extra: Vec::new(),
        }),
    };
    finish(answer, cx);
    true
}

/// Tests (feature `test-hooks`): the moves of window `w` answer at once, `failed` with that code.
#[cfg(feature = "test-hooks")]
pub fn finish_move_for_tests(w: WindowId, failed: Option<&str>, name: &str, cx: &mut App) {
    match failed {
        None => moved(w, cx),
        Some(code) => move_failed(w, name, code, cx),
    }
}

/// Settings opened anew in window `w`: the accordions are the default again.
pub fn reset_open(w: WindowId, cx: &mut App) {
    roles_ui(w, cx).open = None;
}

fn roles_ui(w: WindowId, cx: &mut App) -> &mut RolesUi {
    crate::per_window::get_mut::<RolesUi>(w, cx)
}

/// The section's status line in window `w` (its text, and whether it is a refusal): what the editor draws under the
/// permissions.
pub fn status(w: WindowId, cx: &App) -> Option<(String, bool)> {
    crate::per_window::get::<RolesUi>(w, cx).and_then(|r| r.status.clone())
}

/// The role open in window `w` (the members area's own choice).
pub fn selected_role(w: WindowId, cx: &App) -> Option<RoleId> {
    crate::per_window::get::<super::MembersUi>(w, cx).and_then(|u| u.role)
}

/// Opens `role` in the editor (RolesSection.tsx `select`): the draft, the refusal and the status line go.
pub fn select_role(w: WindowId, role: RoleId, cx: &mut App) {
    ui(w, cx).role = Some(role);
    let r = roles_ui(w, cx);
    r.draft = None;
    r.name_error = None;
    r.status = None;
    cx.refresh_windows();
}

/// Opens whatever closed group of the role editor holds `anchor` in window `w`, so a search result or a link inside it can
/// be scrolled to and ringed (README §8b): `role-perm-<key>` opens that permission's group.
pub fn open_for_anchor(w: WindowId, anchor: &str, cx: &mut App) {
    let Some(group) = PermKey::ALL
        .iter()
        .find(|k| perm_anchor(**k) == anchor)
        .and_then(|k| group_of(*k))
    else {
        return;
    };
    let r = roles_ui(w, cx);
    r.open.get_or_insert_with(default_open).insert(group);
    cx.refresh_windows();
}

/// The open accordions of window `w`: the default since the settings opened.
fn open_groups(w: WindowId, cx: &mut App) -> BTreeSet<&'static str> {
    roles_ui(w, cx)
        .open
        .get_or_insert_with(default_open)
        .clone()
}

fn set_open(w: WindowId, groups: &[&'static str], open: bool, cx: &mut App) {
    let r = roles_ui(w, cx);
    let set = r.open.get_or_insert_with(default_open);
    for g in groups {
        if open {
            set.insert(g);
        } else {
            set.remove(g);
        }
    }
    cx.refresh_windows();
}

fn unhex16(s: &str) -> Option<RoleId> {
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// RolesSection.tsx `refuse`.
fn refusal(e: &ApiError) -> String {
    match e.status {
        403 => t("roles.error.forbidden").to_owned(),
        409 => t("roles.error.conflict").to_owned(),
        404 => t("roles.error.gone").to_owned(),
        _ => tf("roles.error.other", &[("code", &e.code)]),
    }
}

fn say(w: WindowId, text: String, alert: bool, cx: &mut App) {
    roles_ui(w, cx).status = Some((text, alert));
    cx.refresh_windows();
}

fn client_of(w: WindowId, cx: &mut App) -> Option<(Rc<Client>, std::sync::Arc<AppState>)> {
    let ctx = ui(w, cx).ctx.clone()?;
    Some((ctx.client?, ctx.state))
}

/// Queues `patch` of `role` and starts the queue.
fn save(w: WindowId, community: CommunityId, role: RoleId, patch: RolePatch, cx: &mut App) {
    enqueue(
        w,
        Save {
            community,
            role,
            what: Change::Patch(patch),
        },
        cx,
    );
}

fn enqueue(w: WindowId, change: Save, cx: &mut App) {
    roles_ui(w, cx).queue.push_back(change);
    pump(w, cx);
}

/// The allow of `role` a permission save starts from: the state's, with the bits saved since that the state does not
/// show yet (those it shows are forgotten).
fn allow_now(
    w: WindowId,
    state: &AppState,
    community: CommunityId,
    role: RoleId,
    cx: &mut App,
) -> Option<u32> {
    let mut allow = state
        .roles
        .roles_of(community)
        .iter()
        .find(|r| r.id == role)?
        .allow;
    let r = roles_ui(w, cx);
    r.follow(state);
    for (_, id, k, on) in &r.applied {
        if *id == role {
            allow = if *on {
                allow | k.bit()
            } else {
                allow & !k.bit()
            };
        }
    }
    Some(allow)
}

/// Sends the next queued change once the one before it has answered.
fn pump(w: WindowId, cx: &mut App) {
    #[cfg(feature = "test-hooks")]
    let testing = roles_ui(w, cx).saves.is_some();
    #[cfg(not(feature = "test-hooks"))]
    let testing = false;
    let ctx = ui(w, cx).ctx.clone();
    let client = ctx.as_ref().and_then(|c| c.client.clone());
    let Some(state) = ctx.map(|c| c.state).filter(|_| client.is_some() || testing) else {
        let r = roles_ui(w, cx);
        r.queue.clear();
        r.status = None;
        return;
    };
    let r = roles_ui(w, cx);
    if r.saving {
        return;
    }
    let Some(next) = r.queue.pop_front() else {
        return;
    };
    let (community, role) = (next.community, next.role);
    let patch = match &next.what {
        Change::Patch(p) => p.clone(),
        Change::Perm { key, on } => {
            let Some(allow) = allow_now(w, &state, community, role, cx) else {
                // The role is gone: its change goes nowhere, and says nothing.
                let r = roles_ui(w, cx);
                if r.over.as_ref().is_some_and(|o| o.base.id == role) {
                    r.over = None;
                }
                settings_status::clear(w, row_key(&role, *key), cx);
                cx.refresh_windows();
                return pump(w, cx);
            };
            let to = if *on {
                allow | key.bit()
            } else {
                allow & !key.bit()
            };
            RolePatch {
                allow: Some(to),
                ..RolePatch::default()
            }
        }
    };
    let r = roles_ui(w, cx);
    r.saving = true;
    r.in_flight = match &next.what {
        Change::Perm { key, on } => Some(((community, role, *key, *on), false)),
        Change::Patch(_) => None,
    };
    let finish = move |answer: Result<(), ApiError>, cx: &mut App| finish_save(w, next, answer, cx);
    #[cfg(feature = "test-hooks")]
    if testing {
        let what = patch
            .allow
            .map_or_else(|| "patch".to_owned(), |a| format!("allow={a}"));
        let r = roles_ui(w, cx);
        if let Some(calls) = &r.calls {
            calls
                .borrow_mut()
                .push(format!("save {} {what}", hex(&role)));
        }
        if let Some(saves) = r.saves.as_mut() {
            saves.push_back(Box::new(finish));
        }
        return;
    }
    let Some(client) = client else { return };
    let job = client
        .roles()
        .run(move |h| async move { h.update_role(community, role, patch).await });
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| finish(answer, cx));
    })
    .detach();
}

/// A queued change answered: its row (a permission's) or the status line says so, and the next one goes.
fn finish_save(w: WindowId, done: Save, answer: Result<(), ApiError>, cx: &mut App) {
    // A failed bit goes back to what the state (with the saves since) holds now.
    let now = match (&answer, ui(w, cx).ctx.clone()) {
        (Err(_), Some(ctx)) => allow_now(w, &ctx.state, done.community, done.role, cx),
        _ => None,
    };
    let state = ui(w, cx).ctx.as_ref().map(|c| c.state.clone());
    let r = roles_ui(w, cx);
    r.saving = false;
    // The state showed this bit while it was on its way: it is the state's now (and may have been flipped since).
    let seen = r.in_flight.take().is_some_and(|(_, seen)| seen);
    let more = !r.queue.is_empty();
    match (answer, &done.what) {
        (Ok(()), Change::Perm { key, on }) => {
            let (community, role, key, on) = (done.community, done.role, *key, *on);
            r.applied.retain(|(_, id, k, _)| *id != role || *k != key);
            if !seen {
                r.applied.push((community, role, key, on));
            }
            if let Some(state) = &state {
                prune(&mut r.applied, state);
            }
            settings_status::mark_saved(w, row_key(&role, key), cx);
        }
        (Ok(()), Change::Patch(_)) => r.status = None,
        (Err(_), Change::Perm { key, on }) => {
            // Only this bit goes back: the shown role keeps the changes queued after it (no flicker while they go).
            if let Some(o) = r.over.as_mut().filter(|o| o.base.id == done.role) {
                let was = now.unwrap_or(o.base.allow) & key.bit() != 0;
                o.allow = if was {
                    o.allow | key.bit()
                } else {
                    o.allow & !key.bit()
                };
            } else if !more {
                r.over = None;
            }
            let previous = t(if *on {
                "settingsRedesign.row.off"
            } else {
                "settingsRedesign.row.on"
            });
            let again = done.clone();
            let (role, key, on) = (done.role, *key, *on);
            let retry: settings_status::Retry = Rc::new(move |_w, cx| {
                // Tried again: shown as asked, and sent after what is queued.
                if let Some(o) = roles_ui(w, cx).over.as_mut().filter(|o| o.base.id == role) {
                    o.allow = if on {
                        o.allow | key.bit()
                    } else {
                        o.allow & !key.bit()
                    };
                }
                enqueue(w, again.clone(), cx);
            });
            settings_status::mark_failed(w, row_key(&done.role, key), previous.into(), retry, cx);
        }
        (Err(e), Change::Patch(_)) => {
            if !more {
                r.over = None;
            }
            say(w, refusal(&e), true, cx);
        }
    }
    cx.refresh_windows();
    pump(w, cx);
}

/// Saves the typed name of the open role (on Enter and when the field loses focus).
fn commit_name(w: WindowId, cx: &mut App) {
    let Some(ctx) = ui(w, cx).ctx.clone() else {
        return;
    };
    let Some((community, role, _)) = roles_ui(w, cx).field.clone() else {
        return;
    };
    if roles_ui(w, cx).draft != Some(role) {
        return;
    }
    let Some(input) = roles_ui(w, cx).name.clone() else {
        return;
    };
    let typed = input.read(cx).value().to_string();
    let awaiting = roles_ui(w, cx).awaiting;
    let view = RolesView::of(&ctx.state, community, Some(role), awaiting);
    if view.role.as_ref().is_none_or(|r| r.id != role) {
        return;
    }
    match view.name_patch(&typed) {
        Ok(None) => {}
        Err(p) => {
            roles_ui(w, cx).name_error = Some(
                match p {
                    NameProblem::Empty => t("roles.error.empty"),
                    NameProblem::Long => t("roles.error.long"),
                }
                .to_owned(),
            );
            cx.refresh_windows();
        }
        Ok(Some(patch)) => {
            roles_ui(w, cx).name_error = None;
            save(w, community, role, patch, cx);
        }
    }
}

/// RolesSection.tsx `newRole`: makes "new role" and opens it once the list carries it.
fn new_role(w: WindowId, community: CommunityId, cx: &mut App) {
    let Some((client, _)) = client_of(w, cx) else {
        return;
    };
    if std::mem::replace(&mut roles_ui(w, cx).creating, true) {
        return;
    }
    say(w, t("serverSettings.roles.saving").to_owned(), false, cx);
    let name = t("serverSettings.roles.newName");
    let job = client.roles().run(move |h| async move {
        h.create_role(
            community,
            name,
            NEW_ROLE_COLOR,
            false,
            false,
            NEW_ROLE_ALLOW,
        )
        .await
    });
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| roles_ui(w, cx).creating = false);
        cx.update(|cx| match answer {
            Ok(id) => {
                roles_ui(w, cx).awaiting = Some(id);
                select_role(w, id, cx);
                say(w, tf("roles.editor.created", &[("name", name)]), false, cx);
            }
            Err(e) => {
                let text = match e.status {
                    403 => t("roles.error.forbidden").to_owned(),
                    400 => t("roles.error.full").to_owned(),
                    _ => tf("roles.error.other", &[("code", &e.code)]),
                };
                say(w, text, true, cx);
            }
        });
    })
    .detach();
}

/// Moves `role` one step (the editor header's Move up and Move down): one at a time; a success clears a failed move's
/// line.
fn move_role(
    w: WindowId,
    community: CommunityId,
    role: RoleSummary,
    direction: Direction,
    cx: &mut App,
) {
    if roles_ui(w, cx).moving {
        return;
    }
    #[cfg(feature = "test-hooks")]
    if let Some(calls) = roles_ui(w, cx).calls.clone() {
        let way = if matches!(direction, Direction::Up) {
            "up"
        } else {
            "down"
        };
        calls.borrow_mut().push(format!("{way} {}", hex(&role.id)));
        roles_ui(w, cx).moving = true;
        return;
    }
    let Some((client, _)) = client_of(w, cx) else {
        return;
    };
    roles_ui(w, cx).moving = true;
    let id = role.id;
    let job = client
        .roles()
        .run(move |h| async move { h.move_role(community, id, direction).await });
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| match answer {
            Ok(()) => moved(w, cx),
            Err(e) => move_failed(w, &role.name, &e.code, cx),
        });
    })
    .detach();
}

/// A move answered: the next press may go, and a failed move's line is gone.
fn moved(w: WindowId, cx: &mut App) {
    let r = roles_ui(w, cx);
    r.moving = false;
    if let Some(line) = r.move_line.take()
        && r.status.as_ref().is_some_and(|(text, _)| *text == line)
    {
        r.status = None;
    }
    cx.refresh_windows();
}

fn move_failed(w: WindowId, name: &str, code: &str, cx: &mut App) {
    let line = tf("roles.error.move", &[("name", name), ("code", code)]);
    let r = roles_ui(w, cx);
    r.moving = false;
    r.move_line = Some(line.clone());
    say(w, line, true, cx);
}

/// Sets display option `option` (`"hoist"` or `"mentionable"`) of role `id` to `on`: the one path the role's menu and
/// the editor's check boxes share. The change is shown at once and saved through the queue, after the ones before it;
/// a refusal puts the old value back (the queue's answer clears the optimistic change).
fn set_option(
    w: WindowId,
    community: CommunityId,
    view: &RolesView,
    id: RoleId,
    option: &str,
    on: bool,
    cx: &mut App,
) {
    let Some(patch) = view.option_patch(id, option, on) else {
        return;
    };
    let Some(role) = view.ordered.iter().find(|r| r.id == id).cloned() else {
        return;
    };
    let live = roles_ui(w, cx).over.clone().filter(|o| o.base == role);
    let (allow, color, mut hoist, mut mentionable) = Override::shown(live.as_ref(), &role);
    if option == "hoist" {
        hoist = on;
    } else {
        mentionable = on;
    }
    roles_ui(w, cx).over = Some(Override {
        base: role,
        allow,
        color,
        hoist,
        mentionable,
    });
    save(w, community, id, patch, cx);
}

/// The name a role is shown by (@everyone's is the copy's).
fn shown_name(view: &RolesView, r: &RoleSummary) -> String {
    if view.is_everyone(r) {
        t("roles.everyone").to_owned()
    } else {
        r.name.clone()
    }
}

/// The name field of window `w`, made once; Enter and losing focus save the typed name.
fn name_input(w: WindowId, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    if let Some(input) = roles_ui(w, cx).name.clone() {
        return input;
    }
    let input = cx.new(|cx| InputState::new(window, cx));
    let sub = cx.subscribe(&input, move |input, event: &InputEvent, cx| match event {
        InputEvent::Change => {
            let value = input.read(cx).value().to_string();
            let r = roles_ui(w, cx);
            // A change the section made itself (a role opened) is not a draft.
            if let Some((_, role, set)) = &r.field
                && *set != value
            {
                r.draft = Some(*role);
                r.name_error = None;
            }
        }
        // The name is a draft (README §4): Enter is the draft bar's Save; leaving the field keeps the draft.
        InputEvent::PressEnter { .. } => commit_name(w, cx),
        InputEvent::Blur | InputEvent::Focus => {}
    });
    let r = roles_ui(w, cx);
    r.name = Some(input.clone());
    r._name_events = Some(sub);
    input
}

/// The Roles section (`slots::settings_sections` → `members::settings_section`), as the settings redesign draws it
/// (README §8b): the list (highest first, @everyone last) with its note, and the open role's editor: its header (Move
/// up, Move down, Delete role), Name and display, then the "Permissions" bar and the four permission groups, each an
/// accordion. The name is a draft held by the settings guard; every other change saves at once and says so in its row.
pub fn section(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    ensure_loaded(w, "people", community, ctx.client.as_ref(), cx);
    let state = ctx.state.clone();
    roles_ui(w, cx).follow(&state);
    take_name_asks(w, cx);
    let chosen = ui(w, cx).role;
    let awaiting = roles_ui(w, cx).awaiting;
    let view = RolesView::of(&state, community, chosen, awaiting);
    if awaiting.is_some_and(|a| view.ordered.iter().any(|r| r.id == a)) {
        roles_ui(w, cx).awaiting = None;
    }
    let head = section_head(
        t("settingsRedesign.nav.group.people"),
        crate::screens::settings_map::label(SectionId::Server(ServerSection::Roles), false),
        t("settingsRedesign.roles.intro"),
    );
    let Some(role) = view.role.clone() else {
        let page = Page::new(head);
        let page = match super::roles_not_loaded("roles-error", w, "people", community, cx) {
            Some(failed) => page.block(failed),
            None => page.block(Skeleton::new("roles-loading", 3, t("roles.loading"))),
        };
        return page.into_div().id("settings-roles").into_any_element();
    };

    // The optimistic change holds while the role is as it was when it was made.
    let over = roles_ui(w, cx).over.clone();
    let over = match over {
        Some(o) if o.base == role => Some(o),
        Some(_) => {
            roles_ui(w, cx).over = None;
            None
        }
        None => None,
    };
    let (allow, colour, hoist, mentionable) = Override::shown(over.as_ref(), &role);
    let is_everyone = view.is_everyone(&role);

    // The name field shows the open role's name unless it is being typed.
    let input = name_input(w, window, cx);
    let shown = shown_name(&view, &role);
    let (draft, field) = {
        let r = roles_ui(w, cx);
        (r.draft, r.field.clone())
    };
    let typing = draft == Some(role.id)
        && field
            .as_ref()
            .is_some_and(|(c, id, _)| *c == community && *id == role.id);
    if !typing {
        let current = input.read(cx).value().to_string();
        let r = roles_ui(w, cx);
        r.draft = None;
        r.field = Some((community, role.id, shown.clone()));
        if current != shown {
            input.update(cx, |s, cx| s.set_value(shown.clone(), window, cx));
        }
    }
    let read_only = is_everyone || !view.editable;
    input.update(cx, |s, cx| s.set_disabled(read_only, cx));
    let typed = input.read(cx).value().to_string();
    let dirty = typing && typed != shown;
    let saving_name = roles_ui(w, cx).saving;
    publish_name(
        w,
        ctx,
        dirty,
        saving_name,
        view.name_patch(&typed).is_ok(),
        cx,
    );

    let rows: Vec<EditorRole> = view
        .ordered
        .iter()
        .map(|r| EditorRole {
            id: hex(&r.id).into(),
            name: shown_name(&view, r).into(),
            color: r.color,
            count: r.members,
        })
        .collect();
    let n = rows.len() + usize::from(view.can_manage);
    let focus = {
        let have = roles_ui(w, cx).focus.len();
        let more: Vec<FocusHandle> = (have..n).map(|_| cx.focus_handle()).collect();
        let r = roles_ui(w, cx);
        r.focus.extend(more);
        r.focus[..n].to_vec()
    };
    // The automation build names each row's focus by its element id.
    #[cfg(feature = "automation")]
    let focus_probes: Vec<AnyElement> = view
        .ordered
        .iter()
        .map(|r| format!("role-{}", hex(&r.id)))
        .chain(view.can_manage.then(|| "role-new".to_owned()))
        .zip(focus.iter())
        .map(|(id, h)| crate::automation::focus_probe(super::probe_id(&id), h).into_any_element())
        .collect();

    let open = open_groups(w, cx);
    let bot = crate::screens::bot_admin::community_bot_name(&state, community);
    let mut editor = div().flex().flex_col().min_w_0();
    editor = editor.child(editor_header(w, &view, &role, &shown, community));

    // Name and display.
    let colour_name = (!is_everyone).then(|| {
        dilla_client::features::members::signal_palette(colour)
            .into_iter()
            .find(|(v, _)| *v == colour)
            .map_or_else(String::new, |(_, key)| {
                t(&format!("roles.color.{key}")).to_owned()
            })
    });
    let display_summary = match &colour_name {
        Some(name) if hoist => format!("{name}, {}", t("settingsRedesign.roles.shownSeparately")),
        Some(name) => name.clone(),
        None => shown.clone(),
    };
    let mut display = Accordion::new(
        "roles-display",
        t("settingsRedesign.roles.group.display"),
        display_summary,
    )
    .open(open.contains("display"))
    .on_toggle(move |on, _w, cx| set_open(w, &["display"], on, cx));
    if open.contains("display") {
        let name_error = roles_ui(w, cx).name_error.clone().map(SharedString::from);
        let mut field =
            TextField::new("role-name-field", t("roles.editor.name"), &input).disabled(read_only);
        if let Some(e) = name_error {
            field = field.error(e);
        }
        #[cfg(feature = "automation")]
        {
            // The typed name's line box for the R13 text mask.
            field = field.text_overlay(crate::screens::composer::typed_line(
                div().size_full(),
                &input.read(cx).value(),
                dilla_desktop_ui::text::root_line_height(text::INPUT),
            ));
        }
        let name_row = div()
            .px(settings::ROW_PAD_X)
            .py(settings::ROW_PAD_Y)
            .relative()
            .child(field);
        #[cfg(feature = "automation")]
        let name_row = name_row.child(crate::automation::bounds_probe(super::probe_id(
            "role-name",
        )));
        display = display.child(crate::screens::settings_reveal::anchored_block(
            "role-name",
            name_row,
        ));
        if !is_everyone {
            // The six swatches (and a seventh for a colour of none of them), then "no colour" (server-05b).
            let colours: Vec<(u32, SharedString)> =
                dilla_client::features::members::signal_palette(colour)
                    .into_iter()
                    .chain(std::iter::once((0, "none")))
                    .map(|(value, key)| {
                        (value, SharedString::from(t(&format!("roles.color.{key}"))))
                    })
                    .collect();
            let colour_view = Rc::new(view.clone());
            let base = role.clone();
            let on_colour = view.editable.then_some({
                move |c: u32, _w: &mut Window, cx: &mut App| {
                    if let Some(patch) = colour_view.color_patch(colour, c) {
                        roles_ui(w, cx).over = Some(Override {
                            base: base.clone(),
                            allow,
                            color: c,
                            hoist,
                            mentionable,
                        });
                        save(w, community, base.id, patch, cx);
                    }
                }
            });
            display = display.child(crate::screens::settings_reveal::anchored(
                "role-colour",
                SettingsRow::new("role-colour", t("roles.editor.color"))
                    .hint(t("settingsRedesign.roles.colourHint"))
                    .child(swatches(colours, colour, on_colour)),
            ));
            if let Some(o) = view.options(hoist, mentionable) {
                for (key, label, hint, on) in [
                    ("hoist", t("serverSettings.roles.menu.hoist"), None, o.hoist),
                    (
                        "mentionable",
                        t("serverSettings.roles.menu.mentionable"),
                        Some(t("roles.editor.mentionableHint")),
                        o.mentionable,
                    ),
                ] {
                    let option_view = Rc::new(view.clone());
                    let id = role.id;
                    let mut row =
                        SettingsRow::new(SharedString::from(format!("role-opt-{key}")), label);
                    if let Some(hint) = hint {
                        row = row.hint(hint);
                    }
                    let row = row.child(
                        Toggle::new(
                            SharedString::from(format!("role-opt-{key}-switch")),
                            label,
                            on,
                        )
                        .disabled(!o.editable)
                        .on_change(move |next, _w, cx| {
                            set_option(w, community, &option_view, id, key, next, cx);
                        }),
                    );
                    #[cfg(feature = "automation")]
                    let row = {
                        // The automation build names each option row, with `-on` while on and `-locked` while read-only
                        // (as the permission rows below it).
                        let name = format!("role-opt-{key}");
                        let mut wrap = div()
                            .relative()
                            .child(row)
                            .child(crate::automation::bounds_probe(super::probe_id(&name)));
                        if on {
                            wrap = wrap.child(crate::automation::bounds_probe(super::probe_id(
                                &format!("{name}-on"),
                            )));
                        }
                        if !o.editable {
                            wrap = wrap.child(crate::automation::bounds_probe(super::probe_id(
                                &format!("{name}-locked"),
                            )));
                        }
                        wrap
                    };
                    display = display.child(row);
                }
            }
        }
    }
    editor = editor.child(display);

    // The "Permissions" bar: Expand all while a permission group is closed, else Collapse all.
    let all_open = PERM_GROUPS.iter().all(|g| open.contains(g));
    let bar_label = if all_open {
        t("settingsRedesign.roles.collapseAll")
    } else {
        t("settingsRedesign.roles.expandAll")
    };
    editor = editor.child(
        div()
            .mt(settings::PERM_BAR_ABOVE)
            .mb(settings::PERM_BAR_BELOW)
            .flex()
            .items_center()
            .justify_between()
            .child(dilla_desktop_ui::a11y::heading(
                3,
                t("roles.editor.permissions"),
                line(
                    t("roles.editor.permissions").to_uppercase(),
                    text::MICRO,
                    dilla_desktop_ui::text::root_line_height(text::MICRO),
                    color::FG_3,
                )
                .weight(font::WEIGHT_LABEL),
            ))
            .child({
                let button = div().relative().child(
                    Button::new("roles-expand-all", bar_label)
                        .size(ButtonSize::SettingsRow)
                        .variant(ButtonVariant::Ghost)
                        .on_click(move |_, _w, cx| set_open(w, &PERM_GROUPS, !all_open, cx)),
                );
                #[cfg(feature = "automation")]
                let button = button.child(crate::automation::bounds_probe("roles-expand-all"));
                button
            }),
    );

    let perm_view = Rc::new(view.clone());
    let mut groups = div().flex().flex_col().gap(settings::ACCORDION_GAP);
    for (group, keys) in view.permission_rows(allow) {
        let is_open = open.contains(group);
        let on = keys.iter().filter(|(_, on, _)| *on).count();
        let failed = keys
            .iter()
            .filter(|(k, _, _)| {
                matches!(
                    settings_status::status(w, row_key(&role.id, *k), cx),
                    RowStatus::Failed { .. }
                )
            })
            .count();
        let failed = (!is_open && failed > 0).then(|| {
            SharedString::from(if failed == 1 {
                t("settingsRedesign.roles.summary.failed").to_owned()
            } else {
                tf(
                    "settingsRedesign.roles.summary.failedOther",
                    &[("n", &failed.to_string())],
                )
            })
        });
        let mut accordion = Accordion::new(
            SharedString::from(format!("roles-perm-{group}")),
            t(&format!("settingsRedesign.roles.group.{group}")),
            summary(on, keys.len()),
        )
        .open(is_open)
        .failed(failed)
        .on_toggle(move |next, _w, cx| set_open(w, &[group], next, cx));
        if is_open {
            for (k, on, lock) in keys {
                let label = t(&format!("perm.{}", k.key()));
                let no_effect = NO_EFFECT.contains(&k);
                let hint = if no_effect {
                    t("settingsRedesign.roles.noEffectHint").to_owned()
                } else {
                    crate::screens::bot_admin::perm_hint(k.key(), &bot)
                };
                let status = settings_status::status(w, row_key(&role.id, k), cx);
                let (view, base) = (perm_view.clone(), role.clone());
                let anchor = perm_anchor(k);
                let build = move |ring: bool| {
                    let mut row =
                        SettingsRow::new(SharedString::from(format!("perm-{}", k.key())), label)
                            .hint(hint)
                            .status(status)
                            .ring(ring);
                    if no_effect {
                        row = row
                            .tag(t("settingsRedesign.roles.noEffect"))
                            .tag_tone(TagTone::Neutral);
                    }
                    // RolesSection.tsx: the reason is drawn only on a role I may edit (a bit I do not hold).
                    if lock == Some(PermLock::NotHeld) {
                        row = row.reason(t("roles.editor.notHeld").into());
                    }
                    let row = row.child(
                        Toggle::new(
                            SharedString::from(format!("perm-{}-switch", k.key())),
                            label,
                            on,
                        )
                        .disabled(lock.is_some())
                        .on_change(move |next, _w, cx| {
                            if let Some(patch) = view.permission_patch(allow, k, next) {
                                roles_ui(w, cx).over = Some(Override {
                                    base: base.clone(),
                                    allow: patch.allow.unwrap_or(allow),
                                    color: colour,
                                    hoist,
                                    mentionable,
                                });
                                enqueue(
                                    w,
                                    Save {
                                        community,
                                        role: base.id,
                                        what: Change::Perm { key: k, on: next },
                                    },
                                    cx,
                                );
                            }
                        }),
                    );
                    let wrap = div().relative().child(row);
                    #[cfg(feature = "automation")]
                    let wrap = {
                        let id = format!("perm-{}", k.key());
                        let mut wrap =
                            wrap.child(crate::automation::bounds_probe(super::probe_id(&id)));
                        if on {
                            wrap = wrap.child(crate::automation::bounds_probe(super::probe_id(
                                &format!("{id}-on"),
                            )));
                        }
                        if lock.is_some() {
                            wrap = wrap.child(crate::automation::bounds_probe(super::probe_id(
                                &format!("{id}-locked"),
                            )));
                        }
                        wrap
                    };
                    wrap.into_any_element()
                };
                accordion = accordion.child(RevealTarget::row(anchor, build));
            }
        }
        // The automation build names each group (`roles-group-<group>`); closed, it is only its header.
        let wrap = div().relative().child(accordion);
        #[cfg(feature = "automation")]
        let wrap = wrap.child(crate::automation::bounds_probe(super::probe_id(&format!(
            "roles-group-{group}"
        ))));
        groups = groups.child(wrap);
    }
    editor = editor.child(groups);
    if let Some((status, true)) = roles_ui(w, cx).status.clone() {
        editor = editor.child(div().mt(settings::NOTE_GAP).child(
            dilla_desktop_ui::a11y::paragraph(
                status.clone(),
                line(
                    status,
                    text::XS,
                    dilla_desktop_ui::text::root_line_height(text::XS),
                    color::DANGER,
                ),
            ),
        ));
    }

    let labels = EditorLabels {
        new_role: t("serverSettings.roles.new").into(),
        name: t("roles.editor.name").into(),
        color: t("roles.editor.color").into(),
        hoist: t("serverSettings.roles.menu.hoist").into(),
        mentionable: t("serverSettings.roles.menu.mentionable").into(),
        mentionable_hint: t("roles.editor.mentionableHint").into(),
    };
    let mut list = RoleEditor::new("role-editor", rows, hex(&role.id), &input, labels)
        .focus(focus)
        .on_select(move |id, _w, cx| {
            if let Some(id) = unhex16(id) {
                choose_role(w, id, cx);
            }
        })
        .redesign(t("settingsRedesign.roles.listNote"), editor);
    if view.can_manage {
        list = list.on_new(move |_w, cx| new_role(w, community, cx));
    }
    #[cfg(feature = "automation")]
    {
        list = list.probe(Rc::new(|id: &str| {
            crate::automation::bounds_probe(super::probe_id(id)).into_any_element()
        }));
    }

    let mut root = Page::new(head)
        .block(list)
        .into_div()
        .id("settings-roles")
        .relative();
    #[cfg(feature = "automation")]
    {
        root = root.children(focus_probes);
    }
    if let Some(dialog) = role_delete_dialog(w, cx) {
        root = root.child(dialog);
    }
    root.into_any_element()
}

/// The open role's header: its colour dot and name, then Move up, Move down and Delete role, each visible (no
/// @everyone: it neither moves nor goes).
fn editor_header(
    w: WindowId,
    view: &RolesView,
    role: &RoleSummary,
    shown: &str,
    community: CommunityId,
) -> AnyElement {
    let dot = if role.color == 0 {
        color::FG_2
    } else {
        gpui::rgb(role.color).into()
    };
    let mut header = div()
        .mb(settings::ROLE_HEAD_BELOW)
        .flex()
        .items_center()
        .gap(settings::ROLE_HEAD_GAP)
        .child(
            div()
                .flex_none()
                .size(settings::ROLE_HEAD_DOT)
                .rounded(radius::PILL)
                .bg(dot),
        )
        .child(
            div().flex_1().min_w_0().flex().child(
                line(
                    shown.to_owned(),
                    text::MD,
                    dilla_desktop_ui::text::root_line_height(text::MD),
                    color::FG,
                )
                .weight(font::WEIGHT_LABEL)
                .ellipsis(),
            ),
        );
    if view.is_everyone(role) {
        return header.into_any_element();
    }
    let items = view.menu(role.id);
    let has = |m: RoleMenu| items.contains(&m);
    for (key, icon, label, direction) in [
        (
            "up",
            IconName::ArrowUp,
            tf("settingsRedesign.roles.moveUpNamed", &[("name", shown)]),
            Direction::Up,
        ),
        (
            "down",
            IconName::ArrowDown,
            tf("settingsRedesign.roles.moveDownNamed", &[("name", shown)]),
            Direction::Down,
        ),
    ] {
        let allowed = has(if key == "up" {
            RoleMenu::Up
        } else {
            RoleMenu::Down
        });
        let r = role.clone();
        header = header.child(
            IconButton::new(SharedString::from(format!("role-move-{key}")), icon, label)
                .size(IconButtonSize::S30)
                .disabled(!allowed)
                .on_click(move |_, _w, cx| move_role(w, community, r.clone(), direction, cx)),
        );
    }
    let (id, name) = (role.id, role.name.clone());
    header = header.child(
        // server-05b-roles-all-open.png: "Delete role", beside the role's own name in the header; a screen reader hears
        // which role it deletes.
        Button::new("role-delete", t("settingsRedesign.roles.delete"))
            .a11y_name(tf(
                "settingsRedesign.roles.deleteNamed",
                &[("name", &role.name)],
            ))
            .size(ButtonSize::SettingsRow)
            .variant(ButtonVariant::Danger)
            .disabled(!has(RoleMenu::Delete))
            .on_click(move |_, _w, cx| request_role_delete(w, community, id, name.clone(), cx)),
    );
    header.into_any_element()
}

/// A role chosen in the list: opened at once, unless the name has a draft, which the settings guard asks about first
/// (the role opens once the draft is discarded).
fn choose_role(w: WindowId, id: RoleId, cx: &mut App) {
    let dirty_draft = roles_ui(w, cx).draft.is_some();
    let workspace = ui(w, cx).ctx.as_ref().and_then(|c| c.workspace.clone());
    if dirty_draft && let Some(ws) = workspace {
        let held = ws
            .borrow_mut()
            .request(Dest::Section(SectionId::Server(ServerSection::Roles)));
        if matches!(held, crate::edit_state::Nav::Prompt) {
            roles_ui(w, cx).pending_role = Some(id);
            cx.refresh_windows();
            return;
        }
    }
    select_role(w, id, cx);
}

/// Hands the name draft's flags to the settings guard (while Roles is the open section).
fn publish_name(w: WindowId, ctx: &SlotCx, dirty: bool, busy: bool, valid: bool, cx: &mut App) {
    let Some(ws) = ctx.workspace.as_ref() else {
        return;
    };
    let asks = roles_ui(w, cx).name_asks.clone();
    let mut ws = ws.borrow_mut();
    ws.attach(Box::new(NameDraft(asks)));
    ws.publish(crate::edit_state::Flags {
        dirty,
        busy: dirty && busy,
        can_save: dirty && valid,
    });
}

/// What the settings guard asked since the last draw: Save sends the typed name; Reset (or Discard) puts the role's
/// name back and opens the role chosen meanwhile.
fn take_name_asks(w: WindowId, cx: &mut App) {
    let asks = roles_ui(w, cx).name_asks.clone();
    let (save_asked, reset_asked) = {
        let mut a = asks.borrow_mut();
        (std::mem::take(&mut a.save), std::mem::take(&mut a.reset))
    };
    if save_asked {
        commit_name(w, cx);
        // Saved from the prompt: the role chosen meanwhile opens (a name refused keeps the draft and its role).
        if roles_ui(w, cx).name_error.is_none()
            && let Some(id) = roles_ui(w, cx).pending_role.take()
        {
            select_role(w, id, cx);
        }
    }
    if reset_asked {
        let r = roles_ui(w, cx);
        r.draft = None;
        r.name_error = None;
        if let Some(id) = r.pending_role.take() {
            select_role(w, id, cx);
        }
        cx.refresh_windows();
    } else {
        // Keep editing dropped the waiting role.
        let prompt = ui(w, cx)
            .ctx
            .as_ref()
            .and_then(|c| c.workspace.clone())
            .is_some_and(|ws| ws.borrow().prompt_open());
        if !prompt {
            roles_ui(w, cx).pending_role = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The "No effect yet" tag is for a permission that neither the server nor the apps act on. Manage nicknames is the
    /// only one: no route changes another member's nickname. The server refuses a message removal without Manage
    /// messages, server mute and deafen without Mute members, a move or a disconnect without Move members, and the Bot
    /// refuses the moderation log without View audit log, so those four carry their own hints.
    #[test]
    fn no_effect_lists_only_permissions_nothing_enforces() {
        assert_eq!(NO_EFFECT.as_slice(), [PermKey::Nicknames]);
    }

    /// Part C wave 4 (Task 28): the role editor lists Share history beside Read message history, with its own copy and
    /// hint; toggling it on a role I may edit patches exactly that bit, and without it held it is locked.
    #[test]
    fn the_role_editor_lists_share_history() {
        let view = |mine: u32| RolesView {
            ordered: Vec::new(),
            role: None,
            everyone: None,
            owner: false,
            top: 10,
            can_manage: true,
            editable: true,
            mine,
        };
        let editor = view(perm::PERM_ALL);
        let rows = editor.permission_rows(perm::SHARE_HISTORY);
        let (group, row) = rows
            .iter()
            .find_map(|(g, keys)| {
                keys.iter()
                    .find(|(k, _, _)| *k == PermKey::ShareHistory)
                    .map(|r| (*g, *r))
            })
            .expect("a Share history row");
        assert_eq!(group, "general");
        assert_eq!(row, (PermKey::ShareHistory, true, None));
        let general: Vec<PermKey> = rows[0].1.iter().map(|(k, _, _)| *k).collect();
        let at = general.iter().position(|k| *k == PermKey::History).unwrap();
        assert_eq!(
            general[at + 1],
            PermKey::ShareHistory,
            "beside Read message history"
        );
        assert_eq!(
            t(&format!("perm.{}", PermKey::ShareHistory.key())),
            "Share history"
        );
        assert_eq!(
            crate::screens::bot_admin::perm_hint(PermKey::ShareHistory.key(), "Bot"),
            "Their devices can send a channel’s history to new members."
        );
        let patch = editor
            .permission_patch(0, PermKey::ShareHistory, true)
            .expect("a patch");
        assert_eq!(patch.allow, Some(perm::SHARE_HISTORY));
        let lacking = view(perm::PERM_ALL & !perm::SHARE_HISTORY);
        assert_eq!(
            lacking.permission_patch(0, PermKey::ShareHistory, true),
            None,
            "a bit I do not hold"
        );
    }

    fn summary(id: u8, position: u32, hoist: bool, mentionable: bool) -> RoleSummary {
        RoleSummary {
            id: [id; 16],
            name: format!("role {id}"),
            color: 0,
            position,
            hoist,
            mentionable,
            allow: 0,
            deny: 0,
            members: 0,
        }
    }

    /// Role 1 (below me), role 9 (above me, my top is 5) and @everyone; `manage` is whether I hold manage_roles.
    fn display_view(manage: bool, open: u8) -> RolesView {
        let ordered = vec![
            summary(0, 0, false, false),
            summary(9, 9, false, true),
            summary(1, 1, true, false),
        ];
        let role = ordered.iter().find(|r| r.id == [open; 16]).cloned();
        let mut view = RolesView {
            ordered,
            role: None,
            everyone: Some([0; 16]),
            owner: false,
            top: 5,
            can_manage: manage,
            editable: false,
            mine: perm::PERM_ALL,
        };
        view.editable = role.as_ref().is_some_and(|r| manage && !view.locked(r));
        view.role = role;
        view
    }

    #[test]
    fn editor_shows_display_options_for_a_role() {
        let view = display_view(true, 1);
        let r = view.role.clone().unwrap();
        assert_eq!(
            view.options(r.hoist, r.mentionable),
            Some(RoleOptions {
                hoist: true,
                mentionable: false,
                editable: true
            })
        );
    }

    #[test]
    fn editor_hides_display_options_for_everyone() {
        let view = display_view(true, 0);
        assert_eq!(view.options(false, false), None);
    }

    #[test]
    fn editor_display_options_are_read_only_when_locked() {
        let view = display_view(true, 9);
        let r = view.role.clone().unwrap();
        assert_eq!(
            view.options(r.hoist, r.mentionable),
            Some(RoleOptions {
                hoist: false,
                mentionable: true,
                editable: false
            })
        );
        // Without manage_roles a role below me is read-only too.
        let view = display_view(false, 1);
        let r = view.role.clone().unwrap();
        assert!(!view.options(r.hoist, r.mentionable).unwrap().editable);
        assert_eq!(view.option_patch([9; 16], "hoist", true), None);
        assert_eq!(view.option_patch([1; 16], "hoist", true), None);
    }

    #[test]
    fn toggling_hoist_in_the_editor_saves_a_hoist_patch() {
        let view = display_view(true, 1);
        assert_eq!(
            view.option_patch([1; 16], "hoist", true),
            Some(RolePatch {
                hoist: Some(true),
                ..RolePatch::default()
            })
        );
        assert_eq!(
            view.option_patch([1; 16], "mentionable", true),
            Some(RolePatch {
                mentionable: Some(true),
                ..RolePatch::default()
            })
        );
        assert_eq!(view.option_patch([1; 16], "colour", true), None);
        assert_eq!(view.option_patch([0; 16], "hoist", true), None, "@everyone");
        assert_eq!(view.option_patch([9; 16], "hoist", true), None, "locked");
        // The menu offers the same two entries for the same roles.
        assert!(view.menu([1; 16]).contains(&RoleMenu::Hoist(true)));
        assert!(view.menu([9; 16]).is_empty());
    }
}
