//! Area **members** (Task 14): the members aside, the profile card, the person menu, moderation dialogs, the Roles, Self
//! roles, Members, Bans and Moderation log sections.
//!
//! Ports packages/web/src/screens/admin/{MemberPane,MemberCardHost,MemberRolesFlow,Moderation,ModerationLog,BansSection,
//! RolesSection,SelfRolesSection,MembersSection}.tsx. What the views offer comes from the client's
//! `features::members::menu_for` and the loaded `CommunityAccess`; that gate is advisory, and every refusal the instance
//! answers is said by its code in the dialog that sent it.
//!
//! The view's own state (open pane, open card or menu, the dialog in flight) is one app global, [`MembersUi`]. The aside
//! hook (`slots::aside`) receives no state of its own, so the host hands the slot context in with [`sync`] each frame.

pub mod keys;
pub mod modlog;
mod pages;
pub mod roles;
pub mod self_roles;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dilla_client::Client;
use dilla_client::ClientError;
use dilla_client::features::avatars::FetchPriority;
use dilla_client::features::members::block_action;
use dilla_client::features::members::channel_viewers;
use dilla_client::features::members::{
    GroupKind as Kind, MemberCard, MenuAction, is_online, member_card, member_groups, member_name,
    shown_presence,
};
use dilla_client::features::moderation::{
    BanLength, Evidence, ReasonProblem, TimeoutLength, WarnReceipt, reason_problem,
};
use dilla_client::features::roles::perm::{PermKey, ROLE_PERM_GROUPS};
use dilla_client::features::roles::rank;
use dilla_client::features::roles::{
    AssignLock, AssignRefusal, PermLock, assign_lock, assign_refusal, assignable, held_bits,
    permission_lock, request_id,
};
use dilla_client::features::server_admin::PermContext;
use dilla_client::features::voice::MicAsk;
use dilla_client::state::members::{BanSummary, Member, Presence as Wire};
use dilla_client::state::roles::{RoleId, RoleSummary};
use dilla_client::state::server_admin::{AdminRole, Overwrite};
use dilla_client::state::{AppState, Channel, ChannelId, CommunityId, MessageId, UserId};
use dilla_client::sync::api::ApiError;
use gpui::{
    AnyElement, App, AppContext, Bounds, Entity, FocusHandle, InteractiveElement, IntoElement,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, Window, WindowId, anchored,
    deferred, div, point, prelude::FluentBuilder as _,
};
use gpui_component::input::InputState;

use dilla_desktop_ui::IconName;
use dilla_desktop_ui::components::avatar::{AvatarPicture, Presence, colour_of};
use dilla_desktop_ui::components::button::{Button, ButtonSize};
use dilla_desktop_ui::components::check_list::{CheckList, CheckListItem};
use dilla_desktop_ui::components::confirm_dialog::{ConfirmDialog, Tone};
use dilla_desktop_ui::components::dialog::{Dialog, DialogKind};
use dilla_desktop_ui::components::members::{
    CardAction, GroupKind, ListGroup, ListKeys, ListMember, MemberList, ProfileCard, space,
};
use dilla_desktop_ui::components::select::Select;
use dilla_desktop_ui::components::settings::states::CouldNotLoad;
use dilla_desktop_ui::components::text_field::TextField;
use dilla_desktop_ui::components::toast::{show_error_toast_in, show_toast_in};
use dilla_desktop_ui::text::line;
use dilla_desktop_ui::tokens::{color, text};

use crate::router::{Route, ServerSection};
use crate::screens::messages::actions::failure_text;
use crate::screens::messages::log_said::LogSaid;
use crate::screens::person_menu::{self, Origin, PersonAt};
use crate::screens::voice;
use crate::slots::{SectionId, SlotCx};
use crate::strings::{t, tf};

/// A moderation dialog's kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModKind {
    Kick,
    Ban,
    Timeout,
    Warn,
    Unban,
}

/// The dialog in flight: its target, and the warning's request id (stable across a retry of the same warning). Its Debug
/// names only the kind and the community: the member it acts on is moderation content.
#[derive(Clone)]
pub struct ModDialog {
    pub kind: ModKind,
    pub community: CommunityId,
    pub target: UserId,
    pub name: String,
    pub server: String,
    request: [u8; 16],
}

impl std::fmt::Debug for ModDialog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModDialog")
            .field("kind", &self.kind)
            .field("community", &self.community)
            .finish_non_exhaustive()
    }
}

/// The members area's view state (one per app).
#[derive(Default)]
pub struct MembersUi {
    /// The aside is open.
    pub open: bool,
    /// The host's slot context, handed in by [`sync`].
    pub ctx: Option<SlotCx>,
    /// The member whose card is open, and where.
    pub card: Option<(UserId, Point<Pixels>)>,
    /// The open card was opened from a message (a mention or an author): the community it is for. Such a card is drawn
    /// over the whole window ([`floating_card`]), so it shows with the member list closed or the thread pane open; the
    /// member list draws no card of this kind.
    card_host: Option<CommunityId>,
    /// The card's focus: its own handle and one per button in tab order (Message, the glyph actions, the close ×).
    card_focus: Option<(FocusHandle, Vec<FocusHandle>)>,
    /// What held the focus when the card opened: it gets it back when the card closes with the focus inside
    /// (ProfileCard.tsx `opener`).
    card_opener: Option<FocusHandle>,
    /// What held the focus when the person menu opened (its row, from the keyboard): the card its Profile opens gives
    /// the focus back there, not to the menu item that is gone by then (final review R4c).
    menu_opener: Option<FocusHandle>,
    /// The open card's row as last laid out: a press on it is the row's own (it toggles), not a press outside.
    open_row: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The member whose person menu is open, and where.
    pub menu: Option<(UserId, Point<Pixels>)>,
    pub dialog: Option<ModDialog>,
    pub busy: bool,
    pub error: Option<String>,
    pub ban_length: Option<BanLength>,
    pub timeout_length: Option<TimeoutLength>,
    reason: Option<Entity<InputState>>,
    /// What the open warning says of its reason.
    log_said: LogSaid,
    /// What the last warning's request says of the log.
    #[cfg(test)]
    sent_logged: Option<bool>,
    /// The role open in the Roles section.
    pub role: Option<[u8; 16]>,
    /// What this view asked the client to read already (a section reads once per community).
    asked: HashSet<(&'static str, CommunityId)>,
    /// A failed read's code, by what was read and its community (BansSection.tsx `loadError`). Its `asked` entry stays, so
    /// the views do not read again on every draw, until the retry, the next ready or (for "people") a role change; for
    /// "people" a timer asks too.
    failed: HashMap<(&'static str, CommunityId), String>,
    /// How often the connection had been ready when [`sync`] last looked.
    readies: u64,
    /// The servers whose presence [`sync`] last saw.
    present: HashSet<CommunityId>,
    /// The newest read of each community's people.
    people_reads: HashMap<CommunityId, PeopleRead>,
    /// How many reads of people this window has asked.
    people_serial: u64,
    /// Around the open question ([`floating_question`]), and what had the keyboard when it was asked.
    question_from: Option<(FocusHandle, Option<gpui::WeakFocusHandle>)>,
    /// The list's keyboard and scroll, kept while it is closed.
    list_keys: Rc<std::cell::RefCell<ListKeys>>,
    /// The DeleteRole confirmation: the role and its name, and the request in flight.
    role_delete: Option<(CommunityId, RoleId, String)>,
    role_delete_busy: bool,
    role_delete_error: Option<String>,
    /// MemberRolesFlow: the member whose roles are being given or taken, by id.
    assign: Option<(CommunityId, UserId)>,
    assign_name: String,
    assign_busy: Option<RoleId>,
    assign_problem: Option<String>,
    /// What each community's role-bearing slices looked like when its access was last read (see [`sync`]).
    access_seen: std::collections::HashMap<CommunityId, u64>,
    /// Server settings -> Members' and Bans' search fields.
    member_search: Option<Entity<InputState>>,
    /// Where each member's menu in Server settings -> Members opened, and what had the focus then (the `⋯` button, or
    /// the row): the profile card anchors there and gives the focus back to it.
    menu_opened: std::collections::HashMap<UserId, (Point<Pixels>, Option<FocusHandle>)>,
    ban_search: Option<Entity<InputState>>,
}

/// The members area's state of window `w` (final review sweep: per window, so one window's card, menu, dialogs, slot
/// context and its client never reach another window).
fn ui(w: WindowId, cx: &mut App) -> &mut MembersUi {
    if crate::per_window::get::<MembersUi>(w, cx).is_none() {
        // Shell.tsx: the pane starts open in the wide column (min-width 64rem, every desktop workspace window).
        crate::per_window::set(
            w,
            Some(MembersUi {
                open: true,
                ..MembersUi::default()
            }),
            cx,
        );
    }
    crate::per_window::get_mut::<MembersUi>(w, cx)
}

/// Lets go of `client` (Forget, sign-out: `crate::release::release_client`): the slot context it was handed and the
/// card, menu and dialog drawn for it go.
pub fn release(client: &Rc<Client>, cx: &mut App) {
    // The moderation log's decrypted pages this client read go with it, in every window (final review I4).
    modlog::release_reader(Rc::as_ptr(client) as usize, cx);
    crate::per_window::each_mut::<MembersUi>(cx, |_, u| {
        if u.ctx
            .as_ref()
            .is_some_and(|ctx| ctx.client.as_ref().is_some_and(|c| Rc::ptr_eq(c, client)))
        {
            u.ctx = None;
            u.card = None;
            u.menu = None;
            u.dialog = None;
            u.busy = false;
            u.assign = None;
            u.role_delete = None;
            u.stop_people();
        }
    });
}

/// The host hands its slot context in before it draws the aside (the aside hook takes none of its own).
///
/// The web reads the access again on every community change (op 54: a role, a grant or an overwrite changed). The sync
/// engine consumes op 54 and reads the member list again; when a community's members, their roles or its owner change
/// here, its access is read again too.
pub fn sync(w: WindowId, ctx: &SlotCx, cx: &mut App) {
    let signatures: Vec<(CommunityId, u64)> = ctx
        .state
        .communities
        .iter()
        .map(|c| (c.id, role_signature(&ctx.state, c.id)))
        .collect();
    let u = ui(w, cx);
    u.ctx = Some(ctx.clone());
    // A read that failed because the connection dropped is asked again on the new one, without a press. So are the
    // people: who came and went meanwhile was told to nobody.
    let readies = ctx.state.connection.readies;
    if std::mem::replace(&mut u.readies, readies) != readies {
        let people = u.asked.iter().filter(|(what, _)| *what == "people");
        let again: Vec<_> = u.failed.keys().chain(people).copied().collect();
        for (what, community) in again {
            u.forget_read(what, community);
        }
    }
    // A presence that was there and is gone went with a leave, which no draw need have shown: joined again, it is asked
    // again. Once, since it is no longer among those seen.
    let present: HashSet<_> = ctx.state.people.presence.keys().copied().collect();
    let gone = std::mem::replace(&mut u.present, present);
    for community in gone.difference(&u.present.clone()) {
        u.forget_read("people", *community);
    }
    // Of a server that was left nothing is held.
    let listed = |id: &CommunityId| signatures.iter().any(|(c, _)| c == id);
    let left: Vec<_> = u
        .access_seen
        .keys()
        .copied()
        .filter(|c| !listed(c))
        .collect();
    for community in left {
        u.access_seen.remove(&community);
        u.forget_read("people", community);
        u.people_reads.remove(&community);
    }
    for (community, sig) in signatures {
        let before = u.access_seen.insert(community, sig);
        if before.is_some_and(|b| b != sig) {
            u.forget_read("people", community);
        }
    }
}

/// A digest of what decides `community`'s access: its owner, and each member's roles.
fn role_signature(state: &AppState, community: CommunityId) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    state
        .communities
        .iter()
        .find(|c| c.id == community)
        .map(|c| c.owner)
        .hash(&mut h);
    if let Some(members) = state.members.get(&community) {
        for m in members {
            m.user_id.hash(&mut h);
            m.role_ids.hash(&mut h);
        }
    }
    h.finish()
}

/// Whether the aside is open.
pub fn is_open(w: WindowId, cx: &App) -> bool {
    crate::per_window::get::<MembersUi>(w, cx).is_none_or(|u| u.open)
}

fn presence_of(p: Wire) -> Presence {
    match p {
        Wire::Online => Presence::Online,
        Wire::Idle => Presence::Idle,
        Wire::Dnd => Presence::Dnd,
        Wire::Offline => Presence::Offline,
    }
}

fn presence_word(p: Wire) -> &'static str {
    t(match p {
        Wire::Online => "presence.online",
        Wire::Idle => "presence.idle",
        Wire::Dnd => "presence.dnd",
        Wire::Offline => "presence.offline",
    })
}

/// Asks the client once per community for what the members views read: the presence, and the access with the roles
/// and the overwrites.
/// Reads `community`'s presence and this account's access there once per window (the command picker lists the
/// permission-gated built-ins, `/kick` and `/ban`, only once the access is known).
pub fn ensure_access(
    w: WindowId,
    community: CommunityId,
    client: Option<&Rc<Client>>,
    cx: &mut App,
) {
    ensure_loaded(w, "people", community, client, cx);
}

/// [`ensure_access`] for as few servers as `people` are in together: whoever is in a server this window has asked for
/// already needs no other, so a further draw asks nothing.
pub fn ensure_people(
    w: WindowId,
    mut people: HashSet<UserId>,
    state: &AppState,
    client: Option<&Rc<Client>>,
    cx: &mut App,
) {
    let of = |c: &CommunityId| {
        state
            .members
            .get(c)
            .into_iter()
            .flatten()
            .map(|m| m.user_id)
    };
    for (_, c) in ui(w, cx).asked.iter().filter(|(what, _)| *what == "people") {
        of(c).for_each(|user| _ = people.remove(&user));
    }
    while !people.is_empty() {
        let found = |c: &CommunityId| of(c).filter(|user| people.contains(user)).count();
        // The first of those that have the most.
        let servers = state.communities.iter().rev().map(|c| (found(&c.id), c.id));
        let Some((1.., most)) = servers.max_by_key(|(n, _)| *n) else {
            // The rest are in none.
            return;
        };
        of(&most).for_each(|user| _ = people.remove(&user));
        ensure_access(w, most, client, cx);
    }
}

fn ensure_loaded(
    w: WindowId,
    what: &'static str,
    community: CommunityId,
    client: Option<&Rc<Client>>,
    cx: &mut App,
) {
    #[cfg(any(test, feature = "automation"))]
    if what == "people" && cx.has_global::<FailingReads>() {
        if ui(w, cx).asked.insert((what, community)) {
            cx.global_mut::<FailingReads>().0 += 1;
            let failed = ApiError::local(0, "offline", "");
            read(w, what, community, Box::pin(async { Err(failed) }), cx);
        }
        return;
    }
    let Some(client) = client else { return };
    let u = ui(w, cx);
    if !u.asked.insert((what, community)) {
        return;
    }
    let job = match what {
        "bans" => {
            let j = client
                .moderation()
                .run(move |m| async move { m.load_bans(community).await.map(|_| ()) });
            Box::pin(j) as Read
        }
        "self" => Box::pin(
            client
                .roles()
                .run(move |r| async move { r.load_self_roles(community).await.map(|_| ()) }),
        ),
        _ => Box::pin(
            client
                .members()
                .run(move |m| async move { m.open(community).await }),
        ),
    };
    read(w, what, community, job, cx);
}

/// A read under way.
type Read = std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), ApiError>>>>;

/// When a read was asked: how often the connection had been ready, and which read of the community's people it is.
#[derive(Clone, Copy)]
struct Asked {
    readies: u64,
    serial: u64,
}

/// The newest read of a community's people.
#[derive(Default)]
struct PeopleRead {
    /// Which of the window's reads it is ([`MembersUi::people_serial`]): an older one's answer, or its timer, does
    /// nothing any more.
    serial: u64,
    under_way: bool,
    /// How often reading has failed in a row.
    tries: u32,
}

/// Waits for `job` and keeps what came of it.
fn read(w: WindowId, what: &'static str, community: CommunityId, job: Read, cx: &mut App) {
    let u = ui(w, cx);
    let mut asked = Asked {
        readies: u.readies,
        serial: 0,
    };
    if what == "people" {
        u.people_serial += 1;
        asked.serial = u.people_serial;
        let read = u.people_reads.entry(community).or_default();
        read.serial = asked.serial;
        read.under_way = true;
    }
    cx.spawn(async move |cx| {
        let failed = job.await.err();
        cx.update(|cx| read_ended(w, what, community, asked, failed, cx));
    })
    .detach();
}

/// Test hook: the servers whose people window `w` has asked for.
#[cfg(test)]
pub(crate) fn asked_for_tests(
    w: WindowId,
    cx: &mut App,
) -> std::collections::BTreeSet<CommunityId> {
    let asked = ui(w, cx).asked.iter();
    asked
        .filter(|(what, _)| *what == "people")
        .map(|(_, c)| *c)
        .collect()
}

/// Every read of a community's people fails, and how often one was asked: for tests and pictures.
#[cfg(any(test, feature = "automation"))]
#[derive(Default)]
pub struct FailingReads(pub u32);

#[cfg(any(test, feature = "automation"))]
impl gpui::Global for FailingReads {}

/// How long after the `tries`th failure in a row the people are asked for again.
fn wait_after(tries: u32) -> std::time::Duration {
    std::time::Duration::from_secs((5 << tries.saturating_sub(1).min(4)).min(60))
}

/// Asks for `community`'s people again after a failure, unless a read is under way. The failure is said until a read
/// succeeds.
fn retry_people(w: WindowId, community: CommunityId, cx: &mut App) {
    let u = ui(w, cx);
    if u.people_under_way(community) {
        return;
    }
    u.asked.remove(&("people", community));
    let client = u.ctx.as_ref().and_then(|ctx| ctx.client.clone());
    ensure_loaded(w, "people", community, client.as_ref(), cx);
    let u = ui(w, cx);
    if !u.people_under_way(community) {
        // Nobody to ask: the next draw that has a client does.
        u.forget_read("people", community);
        cx.refresh_windows();
    }
}

/// The read of `what` came to its end. The people's failure is said in the list, and a timer asks again.
fn read_ended(
    w: WindowId,
    what: &'static str,
    community: CommunityId,
    asked: Asked,
    failed: Option<ApiError>,
    cx: &mut App,
) {
    let u = ui(w, cx);
    let mut tries = 0;
    if what == "people" {
        let read = u.people_reads.get_mut(&community);
        let Some(read) = read.filter(|r| r.serial == asked.serial) else {
            // A newer one was asked, and its answer counts; or the server was left.
            return;
        };
        read.under_way = false;
        read.tries = if failed.is_some() { read.tries + 1 } else { 0 };
        tries = read.tries;
    }
    let Some(e) = failed else {
        if u.failed.remove(&(what, community)).is_some() {
            cx.refresh_windows();
        }
        return;
    };
    u.read_failed(what, community, e.code, asked.readies);
    cx.refresh_windows();
    if what != "people" {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor().timer(wait_after(tries)).await;
        cx.update(|cx| {
            // "Try again", a new ready or a role change may have asked meanwhile, or the server was left: this failure is
            // over then.
            let u = crate::per_window::get::<MembersUi>(w, cx);
            let still = u.is_some_and(|u| {
                let read = u.people_reads.get(&community);
                read.is_some_and(|r| r.serial == asked.serial)
                    && u.failed.contains_key(&(what, community))
            });
            if still {
                retry_people(w, community, cx);
            }
        });
    })
    .detach();
}

/// Why the read of `what` ("people", "self", "bans") for `community` failed, until it is asked again: its code.
fn failure(
    w: WindowId,
    what: &'static str,
    community: CommunityId,
    cx: &mut App,
) -> Option<String> {
    ui(w, cx).failed.get(&(what, community)).cloned()
}

/// "Try again": the next draw reads `what` once more. The people are asked for here, unless a read is under way.
fn retry(w: WindowId, what: &'static str, community: CommunityId, cx: &mut App) {
    if what == "people" {
        retry_people(w, community, cx);
        return;
    }
    ui(w, cx).forget_read(what, community);
    cx.refresh_windows();
}

/// Whether the members views of `community` have nothing to show because their read failed. The members themselves come
/// with the structure, whose read has its own retry: while they are on their way nothing has failed.
fn people_failed(w: WindowId, state: &AppState, community: CommunityId, cx: &mut App) -> bool {
    state.members.contains_key(&community) && failure(w, "people", community, cx).is_some()
}

/// "Could not load members." with Try again.
fn members_not_loaded(id: &'static str, w: WindowId, community: CommunityId) -> CouldNotLoad {
    CouldNotLoad::new(
        id,
        t("settingsRedesign.state.couldNotLoad.members"),
        t("settingsRedesign.state.retry"),
        move |_w, cx| retry(w, "people", community, cx),
    )
}

/// "Could not load the roles" with Try again, while the read of `what` that a roles page waits for has failed.
fn roles_not_loaded(
    id: &'static str,
    w: WindowId,
    what: &'static str,
    community: CommunityId,
    cx: &mut App,
) -> Option<CouldNotLoad> {
    let code = failure(w, what, community, cx)?;
    Some(CouldNotLoad::new(
        id,
        tf("roles.error.load", &[("code", &code)]),
        t("settingsRedesign.state.retry"),
        move |_w, cx| retry(w, what, community, cx),
    ))
}

impl MembersUi {
    /// The read of `what` failed with `code`; it was asked when the connection had been ready `readies` times. A read from
    /// before the newest ready failed with the old connection: the next draw asks again, as [`sync`] does for the others.
    fn read_failed(
        &mut self,
        what: &'static str,
        community: CommunityId,
        code: String,
        readies: u64,
    ) {
        if self.readies == readies {
            self.failed.insert((what, community), code);
        } else {
            self.forget_read(what, community);
        }
    }

    /// The next draw reads `what` again, whatever came of the last read.
    fn forget_read(&mut self, what: &'static str, community: CommunityId) {
        self.failed.remove(&(what, community));
        self.asked.remove(&(what, community));
        if what == "people"
            && let Some(read) = self.people_reads.get_mut(&community)
        {
            read.tries = 0;
        }
    }

    /// Nothing of a community's people is waited for or asked again.
    fn stop_people(&mut self) {
        self.people_reads.clear();
        self.asked.retain(|(what, _)| *what != "people");
        self.failed.retain(|(what, _), _| *what != "people");
    }

    fn people_under_way(&self, community: CommunityId) -> bool {
        let read = self.people_reads.get(&community);
        read.is_some_and(|r| r.under_way)
    }
}

/// Tests (feature `test-hooks`): how many member menus of window `w` hold where they opened (one while a menu is open,
/// none once it closed).
#[cfg(feature = "test-hooks")]
pub fn menu_openers_for_tests(w: WindowId, cx: &mut App) -> usize {
    ui(w, cx).menu_opened.len()
}

/// Tests (feature `test-hooks`): the read of `what` ("people", "self", "bans") of `community` in window `w` failed with
/// `code`.
#[cfg(feature = "test-hooks")]
pub fn fail_read_for_tests(
    w: WindowId,
    what: &'static str,
    community: CommunityId,
    code: &str,
    cx: &mut App,
) {
    let u = ui(w, cx);
    u.asked.insert((what, community));
    u.read_failed(what, community, code.to_owned(), u.readies);
    cx.refresh_windows();
}

/// The members of `community` who can see `channel`, by the resolver Server settings' access picker uses. `None` while
/// the roles, `@everyone`'s id or the channel overwrites are not read.
fn channel_viewers_of(
    state: &AppState,
    community: CommunityId,
    channel: ChannelId,
) -> Option<Vec<Member>> {
    let members = state.members.get(&community)?;
    let access = state.roles.access.get(&community)?;
    let everyone = access.everyone_id.filter(|_| access.loaded)?;
    let by_channel = state.roles.overwrites.get(&community)?;
    let owner = state.communities.iter().find(|c| c.id == community)?.owner;
    let me = state.account.user_id?;
    let roles: Vec<AdminRole> = state
        .roles
        .roles
        .get(&community)?
        .iter()
        .map(|r| AdminRole {
            id: r.id,
            name: r.name.clone(),
            position: u64::from(r.position),
            allow: r.allow,
            deny: r.deny,
        })
        .collect();
    let own: Vec<Overwrite> = by_channel
        .get(&channel)
        .map(|rows| {
            rows.iter()
                .map(|o| Overwrite {
                    channel,
                    kind: o.kind,
                    target: o.target_id,
                    allow: o.allow,
                    deny: o.deny,
                })
                .collect()
        })
        .unwrap_or_default();
    let ctx = PermContext {
        everyone,
        owner: owner == me,
        top: u64::from(access.top),
        community_owner: owner,
        me,
        roles: &roles,
        members,
    };
    channel_viewers(members, Some(&ctx), Some(&own), channel)
        .map(|v| v.into_iter().cloned().collect())
}

/// The channel header's member count: as the list, the people who can see `channel`, or the whole roster without a
/// channel or while the roles or overwrites are not read (the list is loading then; its count follows once read).
pub fn header_count(state: &AppState, community: CommunityId, channel: Option<ChannelId>) -> usize {
    let roster = || state.members.get(&community).map_or(0, Vec::len);
    channel
        .and_then(|channel| channel_viewers_of(state, community, channel))
        .map_or_else(roster, |v| v.len())
}

/// The member count beside `channel`'s stage: the people who can see it, once that is known.
pub fn count_beside(state: &AppState, channel: &Channel) -> Option<usize> {
    channel_viewers_of(state, channel.community_id, channel.id).map(|v| v.len())
}

/// Whether the server's own list is there beside a call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Roster {
    Read,
    Loading,
    Failed,
}

/// The list beside `channel`'s stage: the people of its call first, in the sidebar's order, then the server's other
/// people as in a text channel. The call is known before the server's list is, and stays when that fails. `own`: this
/// device's switches; `failed`: the last read of the server's people failed.
pub(super) fn groups_beside(
    state: &AppState,
    channel: &Channel,
    own: MicAsk,
    failed: bool,
    picture_of: &mut dyn FnMut(UserId, bool) -> Option<AvatarPicture>,
) -> (Vec<ListGroup>, Roster) {
    let community = channel.community_id;
    let people = voice::people(state, channel);
    let roster = roster_of(state, community);
    let known = groups(state, community, Some(channel.id), &roster, picture_of)
        .filter(|_| state.presence_in(community).is_some());
    let read = match known {
        Some(_) => Roster::Read,
        None if failed => Roster::Failed,
        None => Roster::Loading,
    };
    let mut rest = known.unwrap_or_default();
    let me = state
        .account
        .user_id
        .filter(|_| state.voice.call.channel == Some(channel.id));
    let calling: HashSet<SharedString> = people.iter().map(|p| p.user.hex().into()).collect();
    let mut listed = HashMap::new();
    for g in &mut rest {
        let (there, others) = std::mem::take(&mut g.members)
            .into_iter()
            .partition(|m| calling.contains(&m.id));
        let there: Vec<ListMember> = there;
        g.members = others;
        listed.extend(there.into_iter().map(|m| (m.id.clone(), m)));
    }
    let mut in_call = Vec::new();
    for mut p in people {
        let id: SharedString = p.user.hex().into();
        let listed = listed.remove(&id);
        if me == Some(p.user) {
            (p.muted, p.deafened) = (own.muted || own.deafened, own.deafened);
        }
        let marks = voice::marks_of_person(&p);
        let mut m = listed.unwrap_or_else(|| {
            let owner = state.communities.iter().find(|c| c.id == community);
            ListMember {
                id,
                name: p.name.clone().into(),
                is_owner: owner.is_some_and(|c| c.owner == p.user),
                is_bot: p.bot,
                status: status_of(state, community, p.user, &roster),
                color: None,
                presence: shown_presence(state, community, p.user).map(presence_of),
                picture: picture_of(p.user, p.bot),
                voice: None,
                in_channel: None,
                said: SharedString::default(),
            }
        });
        m.voice = Some(marks);
        m.said = said(&m);
        in_call.push(m);
    }
    let elsewhere = elsewhere(state, channel);
    for m in rest.iter_mut().flat_map(|g| &mut g.members) {
        m.in_channel = elsewhere.get(&m.id).cloned();
        if m.in_channel.is_some() {
            m.said = said(m);
        }
    }
    let call = ListGroup {
        id: "voice".into(),
        kind: GroupKind::Voice,
        title: tf("members.inChannel", &[("channel", &channel.name)]).into(),
        color: None,
        members: in_call,
    };
    let groups = std::iter::once(call)
        .chain(rest)
        .filter(|g| !g.members.is_empty())
        .collect();
    (groups, read)
}

/// Who is in another voice channel of `beside`'s server that the reader may see: "in Upstairs", by the member's id.
fn elsewhere(state: &AppState, beside: &Channel) -> HashMap<SharedString, SharedString> {
    let community = beside.community_id;
    let mut out = HashMap::new();
    let others = state.channels.iter();
    for c in others.filter(|c| c.community_id == community && c.kind == 1 && c.id != beside.id) {
        let there = state.voice.participants(c.id);
        if there.is_empty() {
            continue;
        }
        let name = dilla_client::features::notify::visible_channel_name(
            state,
            Some(community),
            &hex(&c.id.0),
        );
        let Some(name) = name else { continue };
        let place: SharedString = tf("members.inChannel", &[("channel", &name)]).into();
        for p in there {
            out.entry(p.user_id.hex().into())
                .or_insert_with(|| place.clone());
        }
    }
    out
}

/// The members of `community` by who they are, for one draw.
type Members<'a> = HashMap<UserId, &'a Member>;

fn roster_of(state: &AppState, community: CommunityId) -> Members<'_> {
    let members = state.members.get(&community).into_iter().flatten();
    members.map(|m| (m.user_id, m)).collect()
}

/// A row's accessible name: "Björn, online, in Upstairs", "Lin, idle, speaking, muted, deafened, sharing".
fn said(m: &ListMember) -> SharedString {
    let marks = m.voice.unwrap_or_default();
    let status = (!m.status.is_empty()).then(|| m.status.as_ref());
    std::iter::once(m.name.as_ref())
        .chain(status)
        .chain(m.in_channel.as_deref())
        .chain(voice::mark_words(&marks))
        .chain(marks.live.then(|| t("members.sharing")))
        .collect::<Vec<_>>()
        .join(", ")
        .into()
}

/// The line under a member's name: their custom status, else the presence word when it is known (your own row has no
/// custom status).
fn status_of(
    state: &AppState,
    community: CommunityId,
    user: UserId,
    roster: &Members,
) -> SharedString {
    let custom = roster
        .get(&user)
        .filter(|_| Some(user) != state.account.user_id)
        .map_or("", |m| m.status_msg.as_str());
    if custom.is_empty() {
        let known = shown_presence(state, community, user);
        known.map_or_else(SharedString::default, |p| presence_word(p).into())
    } else {
        custom.to_owned().into()
    }
}

/// The list's groups for `community` (MemberPane.tsx): the client's grouping, the status line (a custom status, else
/// the presence word; your own row has no custom status).
/// With a `channel`, only the people who can see it are listed (`None` while the roles or overwrites are not read).
fn groups(
    state: &AppState,
    community: CommunityId,
    channel: Option<ChannelId>,
    roster: &Members,
    picture_of: &mut dyn FnMut(UserId, bool) -> Option<AvatarPicture>,
) -> Option<Vec<ListGroup>> {
    let members = state.members.get(&community)?;
    let viewers: Vec<Member>;
    let listed: &[Member] = match channel {
        Some(channel) => {
            viewers = channel_viewers_of(state, community, channel)?;
            &viewers
        }
        None => members,
    };
    let known = state.presence_in(community).is_some();
    let online = |user| is_online(state, community, user);
    let roles = state.roles.roles_of(community);
    let owner = state.communities.iter().find(|c| c.id == community)?.owner;
    let me = state.account.user_id;
    Some(
        member_groups(
            listed,
            roles,
            owner,
            me,
            known.then_some(&online as &dyn Fn(UserId) -> Option<bool>),
        )
        .into_iter()
        .map(|g| ListGroup {
            id: g.role.as_ref().map_or_else(
                || {
                    match g.kind {
                        Kind::Online => "online",
                        Kind::Bots => "bots",
                        Kind::Offline => "offline",
                        Kind::Unknown => "unknown",
                        Kind::Role => "role",
                    }
                    .into()
                },
                |r| hex(&r.id).into(),
            ),
            kind: match g.kind {
                Kind::Role => GroupKind::Role,
                Kind::Online => GroupKind::Online,
                Kind::Bots => GroupKind::Bots,
                Kind::Offline => GroupKind::Offline,
                Kind::Unknown => GroupKind::Unknown,
            },
            title: g.role.as_ref().map_or_else(
                || {
                    if g.kind == Kind::Unknown {
                        return SharedString::default();
                    }
                    t(match g.kind {
                        Kind::Offline => "layout.members.offline",
                        Kind::Bots => "layout.members.bots",
                        _ => "layout.members.online",
                    })
                    .into()
                },
                |r| r.name.clone().into(),
            ),
            color: g.role.as_ref().map(|r| r.color),
            members: g
                .members
                .iter()
                .map(|row| {
                    let is_bot = roster.get(&row.user_id).is_some_and(|m| m.kind == 1);
                    let mut m = ListMember {
                        id: row.user_id.hex().into(),
                        name: row.name.clone().into(),
                        is_owner: row.user_id == owner,
                        is_bot,
                        status: status_of(state, community, row.user_id, roster),
                        color: row.color,
                        presence: shown_presence(state, community, row.user_id).map(presence_of),
                        picture: picture_of(row.user_id, is_bot),
                        voice: None,
                        in_channel: None,
                        said: SharedString::default(),
                    };
                    m.said = said(&m);
                    m
                })
                .collect(),
        })
        .collect(),
    )
}

/// The automation registry keys on `&'static str`: each row id is leaked once and lives as long as the process (as
/// `channel_list::row_probe` does).
#[cfg(feature = "automation")]
fn probe_id(id: &str) -> &'static str {
    use std::sync::Mutex;
    // App-wide by design (final review sweep): interned automation ids (element names, never a client handle).
    static IDS: Mutex<Option<HashMap<String, &'static str>>> = Mutex::new(None);
    let mut ids = IDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ids.get_or_insert_with(HashMap::new)
        .entry(id.to_owned())
        .or_insert_with(|| Box::leak(id.to_owned().into_boxed_str()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn user_of(hex: &str) -> Option<UserId> {
    id_of(hex).map(UserId)
}

fn id_of(hex: &str) -> Option<[u8; 16]> {
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// What a pane's close button, or its Escape, does.
pub type PaneAct = Rc<dyn Fn(&mut Window, &mut App)>;

/// The member list, its card, its person menu and the dialog in flight, for `community`. With `on_close` it is a pane,
/// under a head with a close button.
fn list_with_overlays(
    ctx: &SlotCx,
    community: CommunityId,
    channel: Option<ChannelId>,
    on_close: Option<PaneAct>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = window.window_handle().window_id();
    ensure_loaded(w, "people", community, ctx.client.as_ref(), cx);
    let state = ctx.state.clone();
    #[cfg(feature = "test-hooks")]
    let state = voice::with_sim(w, state, cx);
    // Said while the server's members are unknown too, unlike on a page of Server settings ([`people_failed`]): beside a
    // stage the people of the call are there meanwhile.
    let failed = failure(w, "people", community, cx).is_some();
    let keys = ui(w, cx).list_keys.clone();
    let beside = channel
        .and_then(|id| state.channel(id))
        .filter(|c| c.kind == 1);
    let own = voice::own_switches(w, &state, cx);
    let mut picture =
        |u, bot| crate::screens::avatars::person_picture(w, u, bot, FetchPriority::Visible, cx);
    let (groups, roster) = match beside {
        Some(channel) => groups_beside(&state, channel, own, failed, &mut picture),
        None => {
            let known = groups(
                &state,
                community,
                channel,
                &roster_of(&state, community),
                &mut picture,
            )
            .filter(|_| state.presence_in(community).is_some());
            match known {
                Some(groups) => (groups, Roster::Read),
                None if failed => (Vec::new(), Roster::Failed),
                None => (Vec::new(), Roster::Loading),
            }
        }
    };
    let alone = roster == Roster::Read
        && beside.is_some()
        && state.members.get(&community).is_some_and(|m| m.len() == 1);
    let open_id = ui(w, cx).card.map(|(u, _)| SharedString::from(u.hex()));
    let open_row = ui(w, cx).open_row.clone();
    let opening = ctx.clone();
    let mut list = MemberList::new("members-list", groups)
        .loading(roster == Roster::Loading, t("members.loading"))
        .alone(alone)
        .mark_label(voice::mark_label)
        .empty_label(t("members.empty"))
        .bot_label(t("layout.profile.bot"))
        .open_id(open_id)
        .open_row_bounds(open_row)
        .on_open_from(move |id, row, window, cx| {
            let Some(user) = user_of(id) else { return };
            // The open member's row toggles its card (the press on it did not close it: see `card_overlay`).
            if ui(w, cx).card.is_some_and(|(c, _)| c == user) {
                close_card(w, window, cx);
                return;
            }
            // A click places the card by the pointer; Enter by the row (final review R4b).
            let at = row.map_or_else(|| window.mouse_position(), key_anchor);
            let opener = window.focused(cx);
            open_card(w, &opening, community, user, at, opener, window, cx);
        })
        .on_menu(move |id, at, window, cx| {
            let Some(user) = user_of(id) else { return };
            let opener = window.focused(cx);
            let u = ui(w, cx);
            u.card = None;
            u.menu = Some((user, at));
            u.menu_opener = opener;
            cx.refresh_windows();
        });
    if roster == Roster::Failed {
        // Beside a stage the people of the call are there: the rest is missing.
        let failed = if beside.is_some() {
            "members.failed"
        } else {
            "settingsRedesign.state.couldNotLoad.members"
        };
        list = list.trouble(
            t(failed),
            t("members.failedNote"),
            t("members.retry"),
            move |_, _, cx| retry_people(w, community, cx),
        );
    }
    #[cfg(feature = "automation")]
    {
        list = list.probe(Rc::new(|id: &str| {
            crate::automation::bounds_probe(probe_id(id)).into_any_element()
        }));
    }
    if let Some(on_close) = on_close {
        list = list
            .keys(keys, hex(&channel.map_or(community.0, |c| c.0)))
            .head(t("members.toggle"), Some(t("members.close").into()))
            .on_close(move |window, cx| on_close(window, cx));
    } else {
        // Without its head the list is Server settings -> Members, inside a settings section.
        list = list.in_settings_section();
    }
    let mut root = div().flex().flex_col().size_full().child(list);
    if let Some(card) = card_overlay(ctx, community, window, cx) {
        root = root.child(card);
    }
    if let Some(menu) = menu_overlay(w, ctx, community, cx) {
        root = root.child(menu);
    }
    root.into_any_element()
}

/// A button of the profile card: what [`person_menu::choose`] knows it by, its words and its icon. The rest of what a
/// moderator may do is in the person's menu.
fn card_action(a: MenuAction) -> Option<(&'static str, &'static str, IconName)> {
    Some(match a {
        MenuAction::Message => ("message", "members.menu.message", IconName::MessageSquare),
        MenuAction::Compare => ("compare", "members.menu.compare", IconName::Shield),
        MenuAction::Roles => ("roles", "layout.profile.manageRoles", IconName::SquarePen),
        MenuAction::Block => ("block", "block.block", IconName::Ban),
        MenuAction::Unblock => ("unblock", "block.unblock", IconName::Eye),
        // Task 14: the undo of a server mute or deafen shows on the card, so it works after the person left voice.
        MenuAction::ServerUnmute => ("server-unmute", "voiceMod.unmute", IconName::Mic),
        MenuAction::ServerUndeafen => {
            ("server-undeafen", "voiceMod.undeafen", IconName::Headphones)
        }
        _ => return None,
    })
}

/// The card's focus handles, at least `n` buttons' worth (they live as long as the window's members area).
fn card_focus(w: WindowId, n: usize, cx: &mut App) -> (FocusHandle, Vec<FocusHandle>) {
    let have = ui(w, cx).card_focus.as_ref().map_or(0, |(_, v)| v.len());
    let root = ui(w, cx)
        .card_focus
        .is_none()
        .then(|| cx.focus_handle().tab_stop(true));
    let fresh: Vec<FocusHandle> = (have..n)
        .map(|_| cx.focus_handle().tab_stop(true))
        .collect();
    let u = ui(w, cx);
    if let Some(root) = root {
        u.card_focus = Some((root, Vec::new()));
    }
    let (root, items) = u.card_focus.as_mut().expect("set above");
    items.extend(fresh);
    (root.clone(), items[..n].to_vec())
}

/// Test hook: the open card's focus handles (its own, then its buttons in tab order).
#[doc(hidden)]
pub fn card_focus_for_tests(w: WindowId, cx: &mut App) -> Option<(FocusHandle, Vec<FocusHandle>)> {
    let u = ui(w, cx);
    u.card?;
    u.card_focus.clone()
}

/// Where a card opened from the keyboard is placed for its row laid out at `row`: [`card_overlay`] puts the card
/// beside an anchor and [`space::POINTER_RISE`] above it, so this anchor puts it level with the row's top, beside it.
pub fn key_anchor(row: Bounds<Pixels>) -> Point<Pixels> {
    point(row.left(), row.top() + space::POINTER_RISE)
}

/// Opens `user`'s card at `at` (ProfileCard.tsx): the person menu closes, and the focus moves into the card, to its first
/// button (else the card itself), remembering `opener` (what held the focus before: the row) to give it back.
#[allow(clippy::too_many_arguments)]
fn open_card(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    user: UserId,
    at: Point<Pixels>,
    opener: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) {
    let buttons = profile_card(w, ctx, community, user, cx).map_or(0, |c| c.focusables());
    let (root, items) = card_focus(w, buttons.max(1), cx);
    let u = ui(w, cx);
    u.menu = None;
    u.menu_opener = None;
    u.card = Some((user, at));
    u.card_host = None;
    u.card_opener = opener;
    window.focus(if buttons > 0 { &items[0] } else { &root }, cx);
    cx.refresh_windows();
}

/// Opens the profile card of `user`, a member of `community`, for a message's mention or author, at `at` (the pointer, or
/// [`key_anchor`] of what was pressed from the keyboard). The card is the member list's own, with its placement, actions
/// and focus rules, and gives the focus back to `opener` when it closes. It is drawn over the whole window
/// ([`floating_card`]). Answers whether a card opened: it does not for a person who is not a member of `community`, or
/// before the shell has handed this area its context.
pub fn open_card_for(
    w: WindowId,
    community: CommunityId,
    user: UserId,
    at: Point<Pixels>,
    opener: Option<FocusHandle>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(ctx) = ui(w, cx).ctx.clone() else {
        return false;
    };
    if profile_card(w, &ctx, community, user, cx).is_none() {
        return false;
    }
    open_card(w, &ctx, community, user, at, opener, window, cx);
    ui(w, cx).card_host = Some(community);
    true
}

/// The card [`open_card_for`] opened, over the whole window (it is drawn by `messages::overlays`).
pub fn floating_card(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let w = window.window_handle().window_id();
    let u = crate::per_window::get::<MembersUi>(w, cx)?;
    let (community, ctx) = (u.card_host?, u.ctx.clone()?);
    u.card?;
    card_overlay_of(&ctx, community, window, cx)
}

/// Whether the open card in window `w` is the one [`open_card_for`] opened, for `user`.
#[doc(hidden)]
pub fn floating_card_of(w: WindowId, cx: &App) -> Option<UserId> {
    let u = crate::per_window::get::<MembersUi>(w, cx)?;
    u.card_host.and(u.card.map(|(user, _)| user))
}

/// Closes window `w`'s card, if one is open (a press outside, Escape, the ×, an action, the row again); the focus goes
/// back to what held it before when it was inside the card (ProfileCard.tsx's unmount). Answers whether one was open.
pub fn close_card(w: WindowId, window: &mut Window, cx: &mut App) -> bool {
    if crate::per_window::get::<MembersUi>(w, cx).is_none_or(|u| u.card.is_none()) {
        return false;
    }
    let u = ui(w, cx);
    u.card = None;
    u.card_host = None;
    u.open_row.set(None);
    let opener = u.card_opener.take();
    let root = u.card_focus.as_ref().map(|(r, _)| r.clone());
    let inside =
        window.focused(cx).is_none() || root.is_some_and(|r| r.contains_focused(window, cx));
    if inside && let Some(opener) = opener {
        window.focus(&opener, cx);
    }
    cx.refresh_windows();
    true
}

/// Message (Shell.tsx `startDm`): the DM with `user`, made when there is none, then opened. A DM already listed opens
/// at once.
pub fn message(
    state: &AppState,
    client: Option<Rc<Client>>,
    user: UserId,
    window: &mut Window,
    cx: &mut App,
) {
    use crate::screens::dms::{Nav, navigate};
    if let Some(dm) = state.dms.with(user, state.account.user_id) {
        navigate(Nav::Dm(dm.id), window, cx);
        return;
    }
    let Some(client) = client else { return };
    open_dm(&client, user, window, cx);
}

/// Opens (or makes) the DM with `user` and goes there once it answers (Shell.tsx `startDm`; the member card's and the
/// stage's Message).
pub fn open_dm(client: &Client, user: UserId, window: &mut Window, cx: &mut App) {
    let answer = client.dms().open_dm(user);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let answer = answer.await;
        let _ = cx.update_window(handle, |_, window, cx| {
            dm_opened(handle.window_id(), answer, window, cx);
        });
    })
    .detach();
}

/// What [`open_dm`] does with the client's answer in window `w`: an opened DM is gone to; a refusal is a toast.
#[doc(hidden)]
pub fn dm_opened(
    w: WindowId,
    answer: Result<Result<ChannelId, ClientError>, tokio::sync::oneshot::error::RecvError>,
    window: &mut Window,
    cx: &mut App,
) {
    let code = match answer {
        Ok(Ok(channel)) => {
            crate::screens::dms::navigate(crate::screens::dms::Nav::Dm(channel), window, cx);
            return;
        }
        Ok(Err(ClientError::Sync(code))) => code,
        Ok(Err(_)) => "E_NETWORK".to_owned(),
        Err(_) => "E_STOPPED".to_owned(),
    };
    // Final review R4e: a DM that could not be opened says so, as every failed command does.
    show_error_toast_in(
        Some(w),
        tf("shell.banner.commandError", &[("code", &code)]),
        cx,
    );
}

/// Compare (Shell.tsx `onCompare`): the safety-number comparison with `user`, from the trust record the window holds;
/// with none held yet, Settings -> Privacy, as the web goes there.
pub fn compare(
    w: WindowId,
    state: &AppState,
    client: Option<Rc<Client>>,
    user: UserId,
    window: &mut Window,
    cx: &mut App,
) {
    use crate::screens::dms::{Nav, compare, navigate};
    match state.trust.contact(user) {
        Some(record) => compare::open(w, record, client, cx),
        None => navigate(Nav::Privacy, window, cx),
    }
}

/// A person's name for a toast or a list row: the display name of a server member, else a contact's, else the app's own
/// words for somebody who is gone, else a short stand-in (the first bytes of the id), so that a blocked person whom this
/// device never met still reads as someone.
pub fn person_name(state: &AppState, user: UserId) -> String {
    crate::screens::dms::names::person_name(state, user)
}

/// Blocks (`block`) or unblocks `user` on this device and says so once the core has it (T15): at once, reversible, nothing
/// sent. A refusal is a toast with its code.
pub fn set_blocked(
    client: Option<&Client>,
    state: &AppState,
    user: UserId,
    block: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(client) = client else {
        return;
    };
    let name = person_name(state, user);
    let answer = if block {
        client.blocks().block(user)
    } else {
        client.blocks().unblock(user)
    };
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let answer = answer.await;
        let _ = cx.update_window(handle, |_, _, cx| {
            let (text, ok) = match answer {
                Ok(Ok(())) => (
                    tf(
                        if block {
                            "block.blocked"
                        } else {
                            "block.unblocked"
                        },
                        &[("name", &name)],
                    ),
                    true,
                ),
                Ok(Err(ClientError::Sync(code))) => {
                    (tf("shell.banner.commandError", &[("code", &code)]), false)
                }
                Ok(Err(_)) => (
                    tf("shell.banner.commandError", &[("code", "E_NETWORK")]),
                    false,
                ),
                Err(_) => (
                    tf("shell.banner.commandError", &[("code", "E_STOPPED")]),
                    false,
                ),
            };
            if ok {
                show_toast_in(Some(handle.window_id()), text, cx);
            } else {
                show_error_toast_in(Some(handle.window_id()), text, cx);
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// A server mute, unmute, deafen or undeafen of `user` (`id` is the action's id) in `community`, from the profile card and
/// the voice person menu (Task 14): the flags it sends are the current ones with this action's bit changed. A refusal is
/// a toast, as every failed command ([`report_when_done`](crate::screens::messages::actions::report_when_done)).
pub fn set_server_moderation(
    w: WindowId,
    client: Option<&Client>,
    state: &AppState,
    community: CommunityId,
    user: UserId,
    id: &str,
    cx: &mut App,
) {
    use dilla_client::state::voice::moderation::{DEAFENED, MUTED};
    let Some(client) = client else {
        return;
    };
    let bits = dilla_client::features::voice_moderation::moderated(state, community, user);
    let (mut muted, mut deafened) = (bits & MUTED != 0, bits & DEAFENED != 0);
    match id {
        "server-mute" => muted = true,
        "server-unmute" => muted = false,
        "server-deafen" => deafened = true,
        "server-undeafen" => deafened = false,
        _ => return,
    }
    crate::screens::messages::actions::report_when_done(
        w,
        client
            .voice_moderation()
            .set(community, user, muted, deafened),
        cx,
    );
}

/// Closes the list's person menu, if it is open.
pub fn close_menu(w: WindowId, cx: &mut App) {
    if crate::per_window::get::<MembersUi>(w, cx).is_some_and(|u| u.menu.is_some()) {
        let u = ui(w, cx);
        u.menu = None;
        u.menu_opener = None;
        cx.refresh_windows();
    }
}

/// Opens the question of `kind` about `user`, a member of `community`: [`floating_question`] draws it.
pub fn ask(
    w: WindowId,
    ctx: &SlotCx,
    kind: ModKind,
    community: CommunityId,
    user: UserId,
    cx: &mut App,
) {
    let Some(card) = card_of(&ctx.state, community, user) else {
        return;
    };
    let mut all = ctx.state.communities.iter();
    let server = all.find(|c| c.id == community);
    let server = server.map_or_else(String::new, |c| c.name.clone());
    let u = ui(w, cx);
    u.ctx.get_or_insert_with(|| ctx.clone());
    u.error = None;
    u.busy = false;
    u.ban_length = Some(BanLength::Day);
    u.timeout_length = Some(TimeoutLength::TenMinutes);
    u.reason = None;
    u.dialog = Some(ModDialog {
        kind,
        community,
        target: user,
        name: card.name,
        server,
        request: request_id(),
    });
    cx.refresh_windows();
}

/// The open question of window `w`, a moderation dialog or a member's roles, over the whole window: whatever it was asked
/// from, it is drawn once, and stays when that closes. `messages::overlays` draws it over the shell, and Server
/// settings (which stands in the shell's place) in its own pages.
pub fn floating_question(window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let w = window.window_handle().window_id();
    let ctx = crate::per_window::get::<MembersUi>(w, cx)?.ctx.clone()?;
    let question = dialog_overlay(&ctx, window, cx).or_else(|| assign_dialog(w, &ctx, cx));
    let asked = ui(w, cx).question_from.take();
    let Some(question) = question else {
        // It closed: the keyboard goes back to what had it, unless it went elsewhere meanwhile.
        if let Some((around, from)) = asked
            && (window.focused(cx).is_none() || around.contains_focused(window, cx))
            && let Some(from) = from.and_then(|f| f.upgrade())
        {
            window.defer(cx, move |window, cx| window.focus(&from, cx));
        }
        return None;
    };
    let (around, from) = asked.unwrap_or_else(|| {
        let from = window.focused(cx).map(|f| f.downgrade());
        (cx.focus_handle(), from)
    });
    ui(w, cx).question_from = Some((around.clone(), from));
    Some(
        div()
            .track_focus(&around)
            .child(question)
            .into_any_element(),
    )
}

/// The member list's own card (one opened from a message is [`floating_card`]).
fn card_overlay(
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let w = window.window_handle().window_id();
    if ui(w, cx).card_host.is_some() {
        return None;
    }
    card_overlay_of(ctx, community, window, cx)
}

fn card_overlay_of(
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let w = window.window_handle().window_id();
    let (user, at) = ui(w, cx).card?;
    // Escape (also `keys`' interceptor, wherever the focus is) and the keyboard's close × close it.
    let view = profile_card(w, ctx, community, user, cx)?.on_close(
        t("layout.profile.close"),
        move |window, cx| {
            close_card(w, window, cx);
        },
    );
    let (root, items) = card_focus(w, view.focusables(), cx);
    let view = view.focus(root, items);
    let open_row = ui(w, cx).open_row.clone();
    // ProfileCard.tsx (the prototype's rule): right of the pointer by 14px, else left of it; 24px above it; 8px from the
    // window's edges.
    let viewport = window.viewport_size();
    let mut x = at.x + space::POINTER_GAP;
    if x + space::CARD_OUTER_W > viewport.width - space::CARD_EDGE {
        x = at.x - space::CARD_OUTER_W - space::POINTER_GAP;
    }
    let x = x.max(space::CARD_EDGE);
    let y = (at.y - space::POINTER_RISE).max(space::CARD_EDGE);
    // The bottom clamp uses the card's laid-out height, as the web's `box.height - h - GAP`: anchored snaps it inside
    // the window, 8px from its edges.
    Some(
        deferred(
            anchored()
                .position(point(x, y))
                .snap_to_window_with_margin(space::CARD_EDGE)
                .child({
                    // ProfileCard.tsx: a press outside the card closes it, except on its own row, whose click
                    // toggles it (so that press neither closes it nor lets the click open it again).
                    let wrap = div()
                        .id("members-profile-card")
                        .debug_selector(|| "members-profile-card".into())
                        .relative()
                        .on_mouse_down_out(move |e: &MouseDownEvent, window, cx| {
                            if open_row.get().is_some_and(|b| b.contains(&e.position)) {
                                return;
                            }
                            close_card(w, window, cx);
                        })
                        .child(view)
                        // Seasonal effects: the card is over the page, and a box for the snow.
                        .child(dilla_desktop_ui::ledge::occluder(1))
                        .child(dilla_desktop_ui::ledge::ledge(
                            dilla_desktop_ui::ledge::LedgeKind::Popover,
                            dilla_desktop_ui::ledge::LedgeShape::Rounded(
                                dilla_desktop_ui::tokens::radius::XL,
                            ),
                            gpui::Pixels::ZERO,
                            1,
                        ));
                    #[cfg(feature = "automation")]
                    let wrap = wrap.child(crate::automation::bounds_probe("members-profile-card"));
                    wrap
                }),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

/// What this account may know of and do to `user`, a member of `community`: the profile card and the person menu read it.
pub fn card_of(state: &AppState, community: CommunityId, user: UserId) -> Option<MemberCard> {
    let mut all = state.members.get(&community)?.iter();
    let member = all.find(|m| m.user_id == user)?;
    let me = state.account.user_id?;
    let owner = state.communities.iter().find(|c| c.id == community)?.owner;
    Some(member_card(
        member,
        state.roles.access.get(&community),
        me,
        owner,
        state.roles.roles_of(community),
        dilla_client::features::voice_moderation::moderated(state, community, user),
        dilla_client::features::members::holds_mute_over(state, community, user),
    ))
}

/// `user`'s profile card in `community` (MemberCardHost.tsx), for a host that places it: the member list beside its
/// row, the stage's person menu under the tile (Profile). Its actions are this area's.
pub fn profile_card(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    user: UserId,
    cx: &mut App,
) -> Option<ProfileCard> {
    let state = &ctx.state;
    let card = card_of(state, community, user)?;
    let acting = ctx.clone();
    let at = PersonAt::listed(state, community, user, Origin::Members);
    let presence = shown_presence(state, community, user);
    let sub = match presence {
        _ if !card.status.is_empty() => format!("@{} · {}", card.username, card.status),
        Some(p) => format!("@{} · {}", card.username, presence_word(p)),
        None => format!("@{}", card.username),
    };
    let actions: Vec<CardAction> = card
        .actions
        .iter()
        .copied()
        .chain(block_action(state, user))
        .filter(|a| *a != MenuAction::Message)
        .filter_map(|a| {
            let (id, label, icon) = card_action(a)?;
            Some(CardAction {
                id: id.into(),
                label: t(label).into(),
                icon,
                danger: false,
            })
        })
        .collect();
    let mut view = ProfileCard::new(
        "profile-card",
        card.name.clone(),
        sub,
        colour_of(&card.name).0,
    )
    .bio(card.bio.clone())
    .picture(crate::screens::avatars::person_picture(
        w,
        user,
        card.is_bot,
        FetchPriority::Visible,
        cx,
    ))
    .owner(card.is_owner)
    .bot(card.is_bot)
    .roles(
        card.roles
            .iter()
            .map(|(n, c)| (n.clone().into(), *c))
            .collect(),
    )
    .actions(actions)
    .on_action(move |id, window, cx| {
        person_menu::choose(w, &acting, community, &at, id, window, cx);
    });
    // The web card tags a person with the client it runs in (`WEB`). The native app knows no other person's client, so it
    // draws the tag only in a fixture drawn against a web reference (`fixture_browser`, the shooter's browser).
    if !card.is_bot && state.profile.fixture_browser.is_some() {
        view = view.client(t("layout.profile.web"));
    }
    if card.actions.contains(&MenuAction::Message) {
        view = view.message(t("members.menu.message"));
    }
    Some(view)
}

/// Profile in a person menu that opened at `place`: `at.user`'s card there, and the focus goes `back` when it closes. For
/// the member list and Server settings the card is theirs; from anywhere else it floats ([`floating_card`]).
pub fn open_profile(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    at: &PersonAt,
    (place, back): (Point<Pixels>, Option<FocusHandle>),
    window: &mut Window,
    cx: &mut App,
) {
    let (ctx, user) = (ctx.clone(), at.user);
    let floats = at.from == Origin::Sidebar;
    // Once the menu has closed and given the focus back: the card takes it.
    window.defer(cx, move |window, cx| {
        if floats {
            ui(w, cx).ctx.get_or_insert_with(|| ctx.clone());
            open_card_for(w, community, user, place, back, window, cx);
        } else {
            open_card(w, &ctx, community, user, place, back, window, cx);
        }
    });
}

/// The person menu a row of the list opened, at the pointer of the right click, else under the row.
fn menu_overlay(
    w: WindowId,
    ctx: &SlotCx,
    community: CommunityId,
    cx: &mut App,
) -> Option<AnyElement> {
    let u = ui(w, cx);
    let ((user, place), back) = (u.menu?, u.menu_opener.clone());
    let state = &ctx.state;
    let at = PersonAt::listed(state, community, user, Origin::Members);
    let popup = voice::menu::popup(w, ctx, community, at, (place, back), cx);
    if popup.is_none() {
        // The person is gone: it does not come back with them.
        close_menu(w, cx);
    }
    popup
}

/// The refusal's words, by its E_ code (Moderation.tsx).
fn refusal_text(kind: ModKind, e: &ApiError, name: &str, server: &str) -> String {
    let vars = [("name", name), ("server", server)];
    match (kind, e.code.as_str(), e.status) {
        (ModKind::Kick, "E_FORBIDDEN", _) => tf("mod.kick.error.forbidden", &vars),
        (ModKind::Kick, "E_NOT_FOUND", _) => tf("mod.kick.error.gone", &vars),
        (ModKind::Ban, "E_FORBIDDEN", _) => tf("mod.ban.error.forbidden", &vars),
        (ModKind::Ban, "E_INVALID_REQUEST", 400) => t("mod.ban.error.clock").to_owned(),
        (ModKind::Timeout, "E_FORBIDDEN", _) => tf("mod.timeout.error.forbidden", &vars),
        (ModKind::Timeout, "E_INVALID_REQUEST", 400) => t("mod.timeout.error.clock").to_owned(),
        (ModKind::Warn, "E_FORBIDDEN", _) => tf("mod.warn.error.forbidden", &vars),
        (_, code @ ("E_NETWORK" | "E_UNAVAILABLE"), _) => failure_text(code),
        (_, code, _) => tf("mod.error.other", &[("code", code)]),
    }
}

/// What a moderator is told about a warning the instance recorded: where its case went. The dialog's toast and `/warn`'s
/// result.
pub(crate) fn warned_text(receipt: &WarnReceipt, name: &str) -> String {
    let key = match receipt.evidence {
        Evidence::Accepted => "mod.warn.done",
        Evidence::NoBot => "mod.warn.doneNoBot",
        Evidence::Rejected => "mod.warn.caseRefused",
        Evidence::Pending | Evidence::Unknown => "mod.warn.evidencePending",
    };
    let code = receipt.refused.unwrap_or_default();
    tf(key, &[("name", name), ("code", code)])
}

/// The open moderation dialog of `w`, for the integration tests: whether its confirm is busy, and the refusal it shows.
pub fn moderation_dialog(w: WindowId, cx: &mut App) -> Option<(bool, Option<String>)> {
    let u = ui(w, cx);
    u.dialog.as_ref()?;
    Some((u.busy, u.error.clone()))
}

/// Sends the open dialog's command; the error and the end of busy land together (ConfirmDialog's contract). The
/// dialog's confirm button calls it.
pub fn confirm(w: WindowId, cx: &mut App) {
    let u = ui(w, cx);
    let Some(d) = u.dialog.clone() else { return };
    if u.busy {
        return;
    }
    let input = u.reason.clone();
    let reason = input
        .map(|r| r.read(cx).value().to_string())
        .unwrap_or_default();
    let u = ui(w, cx);
    let local = match d.kind {
        ModKind::Ban => reason_problem(&reason).map(|p| match p {
            ReasonProblem::Long => t("mod.ban.error.reasonLong"),
            ReasonProblem::Control => t("mod.ban.error.reasonControl"),
        }),
        ModKind::Warn => match reason_problem(&reason) {
            Some(ReasonProblem::Long) => Some(t("mod.warn.error.reasonLong")),
            Some(ReasonProblem::Control) => Some(t("mod.warn.error.reasonControl")),
            None if reason.trim().is_empty() => Some(t("mod.warn.error.reasonEmpty")),
            None => None,
        },
        _ => None,
    };
    if let Some(problem) = local {
        u.error = Some(problem.to_owned());
        cx.refresh_windows();
        return;
    }
    let logged = u.log_said.logged();
    #[cfg(test)]
    {
        u.sent_logged = Some(logged);
    }
    let Some(client) = u.ctx.as_ref().and_then(|c| c.client.clone()) else {
        return;
    };
    let (ban, timeout) = (
        u.ban_length.unwrap_or(BanLength::Day),
        u.timeout_length.unwrap_or(TimeoutLength::TenMinutes),
    );
    u.busy = true;
    u.error = None;
    cx.refresh_windows();
    let (c, user, request) = (d.community, d.target, d.request);
    // The dialog's request opts in to the unsent deadline: a socket that cannot take it fails it `E_NETWORK` after 15 s.
    let job = dilla_client::waited(|| {
        client.moderation().run(move |m| async move {
            match d.kind {
                ModKind::Kick => m.kick(c, user).await.map(|()| None),
                ModKind::Ban => m.ban(c, user, &reason, ban.seconds()).await.map(|()| None),
                ModKind::Unban => m.unban(c, user).await.map(|()| None),
                ModKind::Timeout => m.timeout(c, user, timeout).await.map(|()| None),
                ModKind::Warn => m.warn(c, user, request, &reason, logged).await.map(Some),
            }
        })
    });
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| {
            let u = ui(w, cx);
            // A dialog closed or replaced meanwhile keeps its own state.
            if u.dialog.as_ref().is_none_or(|now| now.request != d.request) {
                return;
            }
            u.busy = false;
            match answer {
                Ok(warned) => {
                    u.dialog = None;
                    let vars = [("name", d.name.as_str()), ("server", d.server.as_str())];
                    let done = match d.kind {
                        ModKind::Kick => tf("mod.kick.done", &vars),
                        ModKind::Ban => tf("mod.ban.done", &vars),
                        ModKind::Unban => tf("admin.bans.unbanned", &vars),
                        ModKind::Timeout => tf("mod.timeout.done", &vars),
                        ModKind::Warn => warned
                            .map_or_else(String::new, |receipt| warned_text(&receipt, &d.name)),
                    };
                    show_toast_in(Some(w), done, cx);
                }
                Err(e) => u.error = Some(refusal_text(d.kind, &e, &d.name, &d.server)),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// Whether the warning's sentence promises the log. It stays as it was read while the warning is on its way.
fn log_said(
    bot: &dilla_client::state::bot::BotState,
    community: CommunityId,
    u: &mut MembersUi,
) -> bool {
    if u.busy {
        u.log_said.logged()
    } else {
        u.log_said.say(bot, community)
    }
}

fn dialog_overlay(ctx: &SlotCx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let w = window.window_handle().window_id();
    let d = ui(w, cx).dialog.clone()?;
    let vars = [("name", d.name.as_str()), ("server", d.server.as_str())];
    let (title, body, ok, busy) = match d.kind {
        ModKind::Kick => (
            "mod.kick.title",
            "mod.kick.body",
            "mod.kick.confirm",
            "mod.kick.busy",
        ),
        ModKind::Ban => (
            "mod.ban.title",
            "mod.ban.body",
            "mod.ban.confirm",
            "mod.ban.busy",
        ),
        ModKind::Timeout => (
            "mod.timeout.title",
            "mod.timeout.body",
            "mod.timeout.confirm",
            "mod.timeout.busy",
        ),
        ModKind::Warn => (
            "mod.warn.title",
            if log_said(&ctx.state.bot, d.community, ui(w, cx)) {
                "mod.warn.body"
            } else {
                "mod.warn.bodyNoBot"
            },
            "mod.warn.confirm",
            "mod.warn.busy",
        ),
        ModKind::Unban => (
            "admin.bans.unbanTitle",
            "admin.bans.unbanBody",
            "admin.bans.unbanConfirm",
            "admin.bans.unbanBusy",
        ),
    };
    if matches!(d.kind, ModKind::Ban | ModKind::Warn) && ui(w, cx).reason.is_none() {
        let input = cx.new(|cx| InputState::new(window, cx));
        ui(w, cx).reason = Some(input);
    }
    let u = ui(w, cx);
    let (is_busy, error, reason) = (u.busy, u.error.clone(), u.reason.clone());
    let (ban, timeout) = (u.ban_length, u.timeout_length);
    let fields: Option<AnyElement> = match d.kind {
        ModKind::Ban => {
            let reason = reason?;
            let options: Vec<(&str, String)> = BanLength::ALL
                .iter()
                .map(|l| {
                    (
                        l.key(),
                        t(&format!("mod.ban.duration.{}", l.key())).to_owned(),
                    )
                })
                .collect();
            let pairs: Vec<(&str, &str)> = options.iter().map(|(k, l)| (*k, l.as_str())).collect();
            Some(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::S12)
                    .child(
                        TextField::new(
                            "mod-ban-reason",
                            t("settingsRedesign.bans.reason"),
                            &reason,
                        )
                        .hint(tf("mod.ban.reasonHint", &[("name", &d.name)]))
                        .hint_width(
                            DialogKind::Confirm.body_width(f32::from(window.viewport_size().width)),
                        )
                        .disabled(is_busy),
                    )
                    .child(
                        Select::new(
                            "mod-ban-duration",
                            t("mod.ban.duration"),
                            &pairs,
                            ban.unwrap_or(BanLength::Day).key(),
                        )
                        .disabled(is_busy)
                        .on_change(move |v, _w, cx| {
                            ui(w, cx).ban_length =
                                BanLength::ALL.into_iter().find(|l| l.key() == v);
                            cx.refresh_windows();
                        }),
                    )
                    .into_any_element(),
            )
        }
        ModKind::Warn => Some(
            TextField::new("mod-warn-reason", t("mod.warn.reason"), &reason?)
                .disabled(is_busy)
                .into_any_element(),
        ),
        ModKind::Timeout => {
            let options: Vec<(&str, String)> = TimeoutLength::ALL
                .iter()
                .map(|l| {
                    let label = if *l == TimeoutLength::Clear {
                        t("settingsRedesign.timeout.clear").to_owned()
                    } else {
                        t(&format!("mod.timeout.duration.{}", l.key())).to_owned()
                    };
                    (l.key(), label)
                })
                .collect();
            let pairs: Vec<(&str, &str)> = options.iter().map(|(k, l)| (*k, l.as_str())).collect();
            Some(
                Select::new(
                    "mod-timeout-duration",
                    t("settingsRedesign.timeout.length"),
                    &pairs,
                    timeout.unwrap_or(TimeoutLength::TenMinutes).key(),
                )
                .disabled(is_busy)
                .on_change(move |v, _w, cx| {
                    ui(w, cx).timeout_length =
                        TimeoutLength::ALL.into_iter().find(|l| l.key() == v);
                    cx.refresh_windows();
                })
                .into_any_element(),
            )
        }
        _ => None,
    };
    let mut dialog = ConfirmDialog::new(
        "mod-dialog",
        tf(title, &vars),
        tf(body, &vars),
        t(ok),
        t(busy),
        t("mod.cancel"),
    )
    // README §7 rule 2: what one click undoes (Unban, Warn, a timeout) is the accent confirm; Kick and Ban are danger.
    .tone(match d.kind {
        ModKind::Unban | ModKind::Warn | ModKind::Timeout => Tone::Accent,
        _ => Tone::Danger,
    })
    .person(d.name.clone())
    .person_picture(crate::screens::avatars::user_picture(
        w,
        d.target,
        FetchPriority::Visible,
        cx,
    ))
    .busy(is_busy)
    .error(error.map(SharedString::from))
    .on_confirm(move |_w, cx| confirm(w, cx))
    .on_close(move |_w, cx| {
        let u = ui(w, cx);
        u.dialog = None;
        u.busy = false;
        u.error = None;
        cx.refresh_windows();
    });
    if let Some(fields) = fields {
        dialog = dialog.fields(fields, None);
    }
    Some(dialog.into_any_element())
}

/// This area's aside (`slots::aside`): `None` while it is closed.
pub fn pane(route: &Route, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let w = window.window_handle().window_id();
    #[cfg(feature = "test-hooks")]
    crate::screens::redraws::drew(w, crate::screens::redraws::Panel::Members, cx);
    let Route::Channel { community, channel } = route else {
        return None;
    };
    let u = ui(w, cx);
    if !u.open {
        return None;
    }
    let close: PaneAct = Rc::new(move |_, cx| {
        ui(w, cx).open = false;
        cx.refresh_windows();
    });
    Some(pane_of(*community, *channel, close, None, window, cx)?.into_any_element())
}

/// The list beside `channel`'s stage. The shell opens and closes it: `on_close` is the head's button, `on_escape` an
/// Escape that closes nothing in here.
pub fn pane_beside(
    channel: &Channel,
    on_close: PaneAct,
    on_escape: PaneAct,
    window: &mut Window,
    cx: &mut App,
) -> Option<gpui::Stateful<gpui::Div>> {
    let w = window.window_handle().window_id();
    #[cfg(feature = "test-hooks")]
    crate::screens::redraws::drew(w, crate::screens::redraws::Panel::Members, cx);
    let (community, id) = (channel.community_id, Some(channel.id));
    pane_of(community, id, on_close, Some(on_escape), window, cx)
}

fn pane_of(
    community: CommunityId,
    channel: Option<ChannelId>,
    on_close: PaneAct,
    on_escape: Option<PaneAct>,
    window: &mut Window,
    cx: &mut App,
) -> Option<gpui::Stateful<gpui::Div>> {
    let w = window.window_handle().window_id();
    let ctx = ui(w, cx).ctx.clone()?;
    let pane = div()
        .id("members-pane")
        .debug_selector(|| "members-pane".into())
        // The shell's aside column is the pane's width and draws its border-left (`.d-app-shell__aside`).
        .size_full()
        .bg(color::BG_2)
        .key_context("MembersPane")
        .on_action(move |_: &keys::CloseCard, window, cx| {
            let card = close_card(w, window, cx);
            let u = ui(w, cx);
            let (menu, opener) = (u.menu.take().is_some(), u.menu_opener.take());
            if menu && !card {
                // The menu's own Escape comes after this one, so its focus goes back here.
                if let Some(opener) = opener {
                    window.focus(&opener, cx);
                }
                cx.refresh_windows();
            }
            if card || menu {
                return;
            }
            match &on_escape {
                Some(on_escape) => on_escape(window, cx),
                // Nothing here took the key: it goes on.
                None => cx.propagate(),
            }
        })
        .child(list_with_overlays(
            &ctx,
            community,
            channel,
            Some(on_close),
            window,
            cx,
        ));
    #[cfg(feature = "automation")]
    let pane = pane.child(crate::automation::bounds_probe("members-pane"));
    Some(pane)
}

/// Whether one of the list's questions is open in window `w`: a moderation dialog, or a member's roles.
pub fn question_open(w: WindowId, cx: &App) -> bool {
    crate::per_window::get::<MembersUi>(w, cx)
        .is_some_and(|u| u.dialog.is_some() || u.assign.is_some())
}

/// Test hook: a question about `target` is open, or none is.
#[cfg(test)]
pub(crate) fn ask_for_tests(w: WindowId, target: Option<(CommunityId, UserId)>, cx: &mut App) {
    ui(w, cx).dialog = target.map(|(community, target)| ModDialog {
        kind: ModKind::Kick,
        community,
        target,
        name: "Person 1".into(),
        server: "Midgard".into(),
        request: [0; 16],
    });
    cx.refresh_windows();
}

/// Whether the keyboard on `f` is in the member list's pane: the pane's own action reaches it.
pub fn holds(f: &gpui::FocusHandle, window: &Window) -> bool {
    window.is_action_available_in(&keys::CloseCard, f)
}

/// The list of `channel` takes the keyboard at its next draw.
pub fn take_focus(w: WindowId, channel: ChannelId, cx: &mut App) {
    let mut keys = ui(w, cx).list_keys.borrow_mut();
    keys.take_focus(hex(&channel.0));
}

/// The pane beside a stage goes: what is open in it goes too.
pub fn put_away(w: WindowId, cx: &mut App) {
    let u = ui(w, cx);
    u.menu = None;
    if u.card_host.is_none() {
        u.card = None;
    }
}

/// Opens or closes this area's aside. The channel header's button (Task 8) calls it. Fixed signature.
pub fn toggle_pane(w: WindowId, cx: &mut App) {
    let u = ui(w, cx);
    u.open = !u.open;
    if !u.open {
        u.card = None;
        u.menu = None;
    }
    cx.refresh_windows();
}

/// Opens this area's aside (never closes it): the header's Members button, pressed over an open thread.
pub fn open_pane(w: WindowId, cx: &mut App) {
    ui(w, cx).open = true;
    cx.refresh_windows();
}

// ---- settings sections ----

fn note(s: impl Into<SharedString>) -> AnyElement {
    line(
        s.into(),
        text::UI,
        dilla_desktop_ui::text::root_line_height(text::UI),
        color::FG_3,
    )
    .into_any_element()
}

/// A line of a case, which wraps: a reason may be long.
fn case_line(s: impl Into<SharedString>) -> AnyElement {
    let words = s.into();
    let height = dilla_desktop_ui::text::root_line_height(text::UI);
    let drawn =
        dilla_desktop_ui::text::flow_paragraph(words.clone(), text::UI, height, color::FG_2);
    dilla_desktop_ui::a11y::paragraph(words, drawn).into_any_element()
}

fn sorted_roles(state: &AppState, community: CommunityId) -> Vec<RoleSummary> {
    let mut roles: Vec<RoleSummary> = state.roles.roles_of(community).to_vec();
    roles.sort_by(|a, b| b.position.cmp(&a.position).then(a.id.cmp(&b.id)));
    roles
}

/// BansSection.tsx `SOON_S`: a ban that ends within this many seconds says the time as well as the date.
const BAN_SOON_S: u64 = 2 * 86_400;

/// A ban row's detail lines (BansSection.tsx `rows[].detail`), each drawn as its own line: who banned and when (only once
/// `members` is read; a banner who is no longer a member is `admin.member.former`), how long the ban lasts (`lastsLine`:
/// for ever, lapsed on a day, or until a day, with the time when it ends within [`BAN_SOON_S`]), and the reason.
pub fn ban_details(ban: &BanSummary, members: Option<&[Member]>, now: u64) -> Vec<String> {
    ban_details_in(ban, members, now, &crate::format::local_zone)
}

/// [`ban_details`] with its dates in `zone`: the section draws them in its clock's zone (UTC under a fixture's frozen
/// clock, as the web reference is shot).
fn ban_details_in(
    ban: &BanSummary,
    members: Option<&[Member]>,
    now: u64,
    zone: crate::format::Zone,
) -> Vec<String> {
    let locale = crate::format::date_locale();
    let day = |ts| crate::format::day_in(ts, zone, &locale);
    let mut lines = Vec::with_capacity(3);
    if let Some(members) = members {
        let by = members
            .iter()
            .find(|m| m.user_id == ban.by_user)
            .map_or_else(
                || t("admin.member.former").to_owned(),
                |m| member_name(m).to_owned(),
            );
        lines.push(tf(
            "admin.bans.by",
            &[("name", &by), ("date", &day(ban.created))],
        ));
    }
    lines.push(match ban.expires {
        None => t("admin.bans.forever").to_owned(),
        Some(at) if at <= now => tf("admin.bans.lapsed", &[("date", &day(at))]),
        Some(at) => {
            let date = if at - now <= BAN_SOON_S {
                crate::format::day_time_in(at, zone, &locale)
            } else {
                day(at)
            };
            tf("admin.bans.until", &[("date", &date)])
        }
    });
    lines.push(if ban.reason.is_empty() {
        t("admin.bans.noReason").to_owned()
    } else {
        ban.reason.clone()
    });
    lines
}

/// Reads one page of the log (ModerationLog.tsx `load`): a sealed Bot read through Task 21's
/// `BotAdmin::moderation_page`, on the client of the section that asked (`ctx`, its own window's: final review I4); its
/// answer lands in that window's [`modlog::Log`] unless a later load or another community came first.
fn load_log(
    window: gpui::WindowId,
    ctx: &SlotCx,
    source: modlog::Source,
    after: Option<String>,
    cx: &mut App,
) {
    #[cfg(feature = "test-hooks")]
    if let (Some(pages), Some(community)) = (modlog::test_pages(window, cx), ctx.community) {
        let Some((generation, after)) = modlog::with_log(window, cx, |log| {
            log.show(community);
            log.begin(source, after)
        }) else {
            return;
        };
        let answer = pages(source, after);
        modlog::with_log(window, cx, |log| log.land(generation, answer));
        cx.refresh_windows();
        return;
    }
    let (Some(client), Some(community)) = (ctx.client.clone(), ctx.community) else {
        return;
    };
    modlog::set_reader(window, Rc::as_ptr(&client) as usize, cx);
    let Some((generation, after)) = modlog::with_log(window, cx, |log| {
        log.show(community);
        log.begin(source, after)
    }) else {
        return;
    };
    let rx = client
        .bot_admin()
        .moderation_page(community, source.operation(), after);
    cx.refresh_windows();
    cx.spawn(async move |cx| {
        let answer = rx
            .await
            .unwrap_or_else(|_| Err(dilla_client::ClientError::Sync("E_DROPPED".into())));
        cx.update(|cx| {
            modlog::with_log(window, cx, |log| log.land(generation, answer));
            cx.refresh_windows();
        });
    })
    .detach();
}

/// ModerationLog.tsx's date: the stamp, or "Date unavailable" for one that is no unix second count.
fn log_date(seconds: &str) -> String {
    match seconds.parse::<u64>() {
        Ok(ts) if ts <= 8_640_000_000 => crate::format::day_time(ts),
        _ => t("admin.bot.moderationLog.unknownDate").to_owned(),
    }
}

/// How long before its case a message may have been sent, for the search of it: an edit can bring a case on later.
const CASE_AGE_S: u64 = 24 * 60 * 60;

/// Whose message an automatic case is about, where, and the way to it while this account can see the channel.
fn case_where(
    case: &dilla_client::state::bot_admin::ModerationCase,
    ctx: &SlotCx,
    community: CommunityId,
    window: gpui::WindowId,
) -> Vec<AnyElement> {
    let state = &ctx.state;
    let channel = id_of(&case.channel_id).map(ChannelId);
    let visible = channel.filter(|&c| {
        crate::screens::timeline::may_open_channel(state, c)
            && state
                .channel(c)
                .is_some_and(|c| c.community_id == community)
    });
    let person = match user_of(&case.actor_id) {
        Some(user) => crate::screens::dms::names::name_at(state, Some(community), user),
        None => t("admin.bot.moderationLog.unknownPerson").to_owned(),
    };
    // An id that does not read as one names no channel.
    let place = channel.unwrap_or(ChannelId([0; 16]));
    let place = modlog::channel_named(state, community, place);
    let at = [("person", person.as_str()), ("channel", place.as_str())];
    let said = case_line(crate::strings::tf("admin.bot.moderationLog.caseWhere", &at));
    let since = case.received_at.parse::<u64>().unwrap_or(0);
    let go = visible.zip(id_of(&case.message_id)).map(|(channel, msg)| {
        let id = SharedString::from(format!("modlog-go-{}", case.key));
        Button::new(id, t("admin.bot.moderationLog.goTo"))
            .size(ButtonSize::Row)
            .a11y_name(crate::strings::tf("admin.bot.moderationLog.goToNamed", &at))
            .on_click(move |_, w, cx| {
                let open = crate::screens::messages::ui::handle(w, cx)
                    .and_then(|ui| ui.read(cx).open_message.clone());
                let Some(open) = open else { return };
                crate::screens::commands::modlog_dialog::close(window, cx);
                let since = since.saturating_sub(CASE_AGE_S);
                open(channel, MessageId(msg), since, cx);
            })
    });
    let go = go.map(|go| {
        div()
            .flex()
            .pt(space::S4)
            .child(div().debug_selector(|| "modlog-go".into()).child(go))
            .into_any_element()
    });
    [Some(said), go].into_iter().flatten().collect()
}

/// The body of the `/modlog` dialog (`ModerationLog.tsx`); the dialog's title is its heading. The settings page is
/// [`pages::moderation_log_page`].
pub(crate) fn moderation_log_section(
    ctx: &SlotCx,
    community: CommunityId,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let wid = window.window_handle().window_id();
    let access = ctx.state.roles.access_of(community);
    modlog::with_log(wid, cx, |log| log.show(community));
    let log = modlog::log_of(wid, cx);
    let sending = log.phase == modlog::Phase::Sending;
    let label = |source: modlog::Source, idle: &'static str| {
        if sending && log.source == source {
            t("admin.bot.moderationLog.loading")
        } else {
            t(idle)
        }
    };
    let mut root = div()
        .id("settings-moderation-log")
        .flex()
        .flex_col()
        .gap(space::S10)
        .child(
            div()
                .flex()
                // The two load buttons sit side by side, 8px apart.
                .gap(space::S8)
                .child(
                    Button::new(
                        "modlog-automatic",
                        label(
                            modlog::Source::Automatic,
                            "admin.bot.moderationLog.loadAutomatic",
                        ),
                    )
                    .disabled(sending)
                    .on_click({
                        let ctx = ctx.clone();
                        move |_, _w, cx| load_log(wid, &ctx, modlog::Source::Automatic, None, cx)
                    }),
                )
                .child(crate::tracked_box(
                    "modlog-manual",
                    Button::new(
                        "modlog-manual",
                        label(modlog::Source::Manual, "admin.bot.moderationLog.load"),
                    )
                    .disabled(sending)
                    .on_click({
                        let ctx = ctx.clone();
                        move |_, _w, cx| load_log(wid, &ctx, modlog::Source::Manual, None, cx)
                    }),
                ))
                // Batch 4: the server's voice moderation actions, unless the Bot does not offer them.
                .when(!log.voice_hidden, |row| {
                    row.child(
                        Button::new(
                            "modlog-voice",
                            label(modlog::Source::Voice, "admin.bot.moderationLog.loadVoice"),
                        )
                        .disabled(sending)
                        .on_click({
                            let ctx = ctx.clone();
                            move |_, _w, cx| load_log(wid, &ctx, modlog::Source::Voice, None, cx)
                        }),
                    )
                }),
        );
    if access.loaded && !access.view_audit_log && log.phase == modlog::Phase::Idle {
        root = root.child(note(t("admin.bot.moderationLog.denied")));
    }
    if let Some(key) = log.notice() {
        root = root.child(note(t(key)));
    }
    if log.empty() {
        root = root.child(note(t(if log.source == modlog::Source::Voice {
            "admin.bot.moderationLog.voiceEmpty"
        } else {
            "admin.bot.moderationLog.empty"
        })));
    }
    // Two that read alike are two: a row has a name of its own, and its lines are in it.
    for (n, row) in log.voice.iter().enumerate() {
        let line = modlog::voice_line(
            row,
            |user| crate::screens::dms::names::name_at(&ctx.state, Some(community), user),
            |channel| modlog::channel_named(&ctx.state, community, channel),
        );
        root = root.child(
            div()
                .id(("modlog-voice-row", n))
                .flex()
                .flex_col()
                .child(note(line))
                .child(note(log_date(&row.at.to_string()))),
        );
    }
    for (n, row) in log.cases.iter().enumerate() {
        let meta = crate::strings::tf(
            "admin.bot.moderationLog.caseMeta",
            &[
                ("action", row.action.as_str()),
                ("reason", row.reason.as_str()),
                ("date", log_date(&row.received_at).as_str()),
            ],
        );
        // Older Bots, and removals from before, still send some of the message's words. They are not drawn.
        root = root.child(
            div()
                .id(("modlog-row", n))
                .flex()
                .flex_col()
                .child(case_line(meta))
                .when(log.source == modlog::Source::Automatic, |case| {
                    case.children(case_where(row, ctx, community, wid))
                }),
        );
    }
    if let Some(cursor) = log.more() {
        let (cursor, source) = (cursor.to_owned(), log.source);
        root = root.child(
            Button::new("modlog-more", t("admin.bot.moderationLog.more")).on_click({
                let ctx = ctx.clone();
                move |_, _w, cx| load_log(wid, &ctx, source, Some(cursor.clone()), cx)
            }),
        );
    }
    if log.phase == modlog::Phase::Ready && log.automatic_more {
        root = root.child(note(t("admin.bot.moderationLog.automaticMore")));
    }
    root.into_any_element()
}

/// Draws one of this area's settings sections (`slots::settings_sections` points here).
pub fn settings_section(
    section: SectionId,
    ctx: &SlotCx,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let w = window.window_handle().window_id();
    let Some(community) = ctx.community else {
        return div().into_any_element();
    };
    ui(w, cx).ctx = Some(ctx.clone());
    match section {
        SectionId::Server(ServerSection::Members) => {
            pages::members_page(ctx, community, window, cx)
        }
        SectionId::Server(ServerSection::Roles) => roles::section(w, ctx, community, window, cx),
        SectionId::Server(ServerSection::SelfRoles) => {
            self_roles::section(w, ctx, community, window, cx)
        }
        SectionId::Server(ServerSection::Bans) => pages::bans_page(ctx, community, window, cx),
        SectionId::Server(ServerSection::ModerationLog) => {
            pages::moderation_log_page(ctx, community, window, cx)
        }
        _ => div().into_any_element(),
    }
}

/// Whether `me` may act on `target` at all (the person menu's gated items), for tests and hosts: the client's rank rule.
pub fn may_moderate(state: &AppState, community: CommunityId, target: UserId) -> bool {
    let Some(me) = state.account.user_id else {
        return false;
    };
    let Some(owner) = state
        .communities
        .iter()
        .find(|c| c.id == community)
        .map(|c| c.owner)
    else {
        return false;
    };
    let access = state.roles.access_of(community);
    let roles = state.roles.roles_of(community);
    let target_roles = state
        .members
        .get(&community)
        .and_then(|m| m.iter().find(|m| m.user_id == target))
        .map(|m| m.role_ids.clone())
        .unwrap_or_default();
    access.loaded
        && rank::can_moderate(
            me.0,
            target.0,
            owner.0,
            access.top,
            rank::top_of(&target_roles, roles),
        )
}

/// RolesSection.tsx `mine`: the bits I hold in `community` (everything for the owner and administrators).
pub fn my_bits(state: &AppState, community: CommunityId) -> u32 {
    let access = state.roles.access_of(community);
    let (Some(me), Some(server)) = (
        state.account.user_id,
        state.communities.iter().find(|c| c.id == community),
    ) else {
        return 0;
    };
    let held = state
        .members
        .get(&community)
        .and_then(|m| m.iter().find(|m| m.user_id == me))
        .map(|m| m.role_ids.clone())
        .unwrap_or_default();
    held_bits(
        access.owner,
        server.owner.0,
        access.everyone_id.unwrap_or_default(),
        state.roles.roles_of(community),
        &held,
        me.0,
    )
}

/// Whether I may edit `role` at all: roles are mine to manage and it sits below my rank (or I own the server).
fn role_editable(state: &AppState, community: CommunityId, role: &RoleSummary) -> bool {
    let access = state.roles.access_of(community);
    access.loaded && access.manage_roles && (access.owner || role.position < access.top)
}

/// The role editor's permission rows of `role`, in ROLE_PERM_GROUPS order, each with its lock (`None`: may toggle).
pub fn permission_locks(
    state: &AppState,
    community: CommunityId,
    role: &RoleSummary,
) -> Vec<(PermKey, Option<PermLock>)> {
    let editable = role_editable(state, community, role);
    let mine = my_bits(state, community);
    ROLE_PERM_GROUPS
        .iter()
        .flat_map(|(_, keys)| keys.iter())
        .map(|k| (*k, permission_lock(editable, mine, k.bit())))
        .collect()
}

/// MemberRolesFlow.tsx's list for `user`: each assignable role, whether the member holds it, and its lock; `None` once
/// the member has left (the dialog closes and says so).
pub fn assign_items(
    state: &AppState,
    community: CommunityId,
    user: UserId,
) -> Option<Vec<(RoleSummary, bool, Option<AssignLock>)>> {
    let target = state
        .members
        .get(&community)?
        .iter()
        .find(|m| m.user_id == user)?;
    let access = state.roles.access_of(community);
    let mine = my_bits(state, community);
    Some(
        assignable(state.roles.roles_of(community), access.everyone_id)
            .into_iter()
            .map(|r| {
                let held = target.role_ids.contains(&r.id);
                let lock = assign_lock(&r, &access, mine);
                (r, held, lock)
            })
            .collect(),
    )
}

/// Opens the DeleteRole confirmation for `role` (nothing is sent until it is confirmed).
pub fn request_role_delete(
    w: WindowId,
    community: CommunityId,
    role: RoleId,
    name: String,
    cx: &mut App,
) {
    let u = ui(w, cx);
    u.role_delete = Some((community, role, name));
    u.role_delete_busy = false;
    u.role_delete_error = None;
    cx.refresh_windows();
}

/// The role whose deletion awaits its confirmation.
pub fn pending_role_delete(w: WindowId, cx: &App) -> Option<(CommunityId, RoleId)> {
    crate::per_window::get::<MembersUi>(w, cx)
        .and_then(|u| u.role_delete.as_ref().map(|(c, r, _)| (*c, *r)))
}

/// Closes the DeleteRole confirmation (not while its request is in flight).
pub fn cancel_role_delete(w: WindowId, cx: &mut App) {
    let u = ui(w, cx);
    if !u.role_delete_busy {
        u.role_delete = None;
        u.role_delete_error = None;
        cx.refresh_windows();
    }
}

/// Sends the confirmed deletion; the refusal and the end of busy land together.
fn confirm_role_delete(w: WindowId, cx: &mut App) {
    let u = ui(w, cx);
    let Some((community, role, name)) = u.role_delete.clone() else {
        return;
    };
    let Some(client) = u.ctx.as_ref().and_then(|c| c.client.clone()) else {
        return;
    };
    if u.role_delete_busy {
        return;
    }
    u.role_delete_busy = true;
    u.role_delete_error = None;
    cx.refresh_windows();
    let job = dilla_client::waited(|| {
        client
            .roles()
            .run(move |r| async move { r.delete_role(community, role).await })
    });
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| {
            let u = ui(w, cx);
            if u.role_delete.as_ref().is_none_or(|(_, r, _)| *r != role) {
                return;
            }
            u.role_delete_busy = false;
            match answer {
                Ok(()) => {
                    u.role_delete = None;
                    if u.role == Some(role) {
                        u.role = None;
                    }
                    show_toast_in(Some(w), tf("roles.deleted", &[("name", &name)]), cx);
                }
                Err(e) => {
                    u.role_delete_error = Some(if e.code == "E_NETWORK" {
                        failure_text(&e.code)
                    } else {
                        tf("roles.error.delete", &[("name", &name), ("code", &e.code)])
                    });
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

/// The DeleteRole confirmation, while one is open.
fn role_delete_dialog(w: WindowId, cx: &mut App) -> Option<AnyElement> {
    let u = ui(w, cx);
    let (_, _, name) = u.role_delete.clone()?;
    Some(
        ConfirmDialog::new(
            "role-delete-dialog",
            tf("roles.deleteTitle", &[("name", &name)]),
            t("roles.deleteBody"),
            t("roles.deleteConfirm"),
            t("roles.deleteBusy"),
            t("roles.editor.cancel"),
        )
        .tone(Tone::Danger)
        .busy(u.role_delete_busy)
        .error(u.role_delete_error.clone().map(SharedString::from))
        .on_confirm(move |_w, cx| confirm_role_delete(w, cx))
        .on_close(move |_w, cx| cancel_role_delete(w, cx))
        .into_any_element(),
    )
}

/// Opens MemberRolesFlow for `user`: [`floating_question`] draws it.
pub fn open_assign(w: WindowId, ctx: &SlotCx, community: CommunityId, user: UserId, cx: &mut App) {
    let Some(card) = card_of(&ctx.state, community, user) else {
        return;
    };
    let u = ui(w, cx);
    u.ctx.get_or_insert_with(|| ctx.clone());
    u.assign = Some((community, user));
    u.assign_name = card.name;
    u.assign_busy = None;
    u.assign_problem = None;
    cx.refresh_windows();
}

/// One tick of the assign dialog: a grant or a revoke, one at a time, each said when it lands or is refused.
fn assign_toggle(w: WindowId, role: RoleId, on: bool, cx: &mut App) {
    let u = ui(w, cx);
    let Some((community, user)) = u.assign else {
        return;
    };
    if u.assign_busy.is_some() {
        return;
    }
    let Some(ctx) = u.ctx.clone() else { return };
    let Some(client) = ctx.client.clone() else {
        return;
    };
    let Some(items) = assign_items(&ctx.state, community, user) else {
        return;
    };
    // The gate the dialog draws is checked again here: a locked role is never sent.
    let Some((r, _, None)) = items.into_iter().find(|(r, _, _)| r.id == role) else {
        return;
    };
    let u = ui(w, cx);
    let name = u.assign_name.clone();
    u.assign_busy = Some(role);
    u.assign_problem = None;
    cx.refresh_windows();
    let job = client.roles().run(move |h| async move {
        if on {
            h.grant_role(community, user, role).await
        } else {
            h.revoke_role(community, user, role).await
        }
    });
    cx.spawn(async move |cx| {
        let answer = job.await;
        cx.update(|cx| {
            if ui(w, cx).assign != Some((community, user)) {
                return;
            }
            ui(w, cx).assign_busy = None;
            match answer {
                Ok(()) => {
                    let key = if on {
                        "roles.assign.given"
                    } else {
                        "roles.assign.taken"
                    };
                    show_toast_in(Some(w), tf(key, &[("role", &r.name), ("name", &name)]), cx);
                }
                Err(e) => {
                    let listed = ui(w, cx).ctx.as_ref().is_some_and(|c| {
                        c.state
                            .roles
                            .roles_of(community)
                            .iter()
                            .any(|x| x.id == role)
                    });
                    let message = match assign_refusal(&e, listed) {
                        AssignRefusal::TwoFactor => {
                            tf("roles.assign.error.twoFactor", &[("name", &name)])
                        }
                        AssignRefusal::Forbidden => {
                            tf("roles.assign.error.forbidden", &[("role", &r.name)])
                        }
                        AssignRefusal::RoleGone => t("roles.error.gone").to_owned(),
                        AssignRefusal::MemberGone => {
                            tf("roles.assign.error.gone", &[("name", &name)])
                        }
                        AssignRefusal::Other(code) => {
                            tf("roles.assign.error.other", &[("code", &code)])
                        }
                    };
                    ui(w, cx).assign_problem = Some(message);
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

fn close_assign(w: WindowId, cx: &mut App) {
    let u = ui(w, cx);
    u.assign = None;
    u.assign_busy = None;
    u.assign_problem = None;
    cx.refresh_windows();
}

/// MemberRolesFlow: a dialog over a check list keyed by role id; it closes, and says so, when the member leaves.
fn assign_dialog(w: WindowId, ctx: &SlotCx, cx: &mut App) -> Option<AnyElement> {
    let (community, user) = ui(w, cx).assign?;
    let name = ui(w, cx).assign_name.clone();
    let Some(items) = assign_items(&ctx.state, community, user) else {
        if ctx.state.members.contains_key(&community) {
            close_assign(w, cx);
            show_error_toast_in(
                Some(w),
                tf("roles.assign.error.gone", &[("name", &name)]),
                cx,
            );
        }
        return None;
    };
    let mut all = ctx.state.communities.iter();
    let server = all.find(|c| c.id == community);
    let server = server.map_or("", |c| c.name.as_str());
    let title = tf("roles.assign.title", &[("name", &name), ("server", server)]);
    let u = ui(w, cx);
    let busy = u.assign_busy.map(|r| SharedString::from(hex(&r)));
    let problem = u.assign_problem.clone();
    let list = items
        .into_iter()
        .map(|(r, held, lock)| {
            let item = CheckListItem::new(hex(&r.id), r.name.clone(), held)
                .color(r.color)
                .disabled(lock.is_some());
            match lock {
                Some(AssignLock::Rank) => {
                    item.detail(tf("roles.assign.locked", &[("role", &r.name)]))
                }
                Some(AssignLock::NotHeld) => item.detail(t("roles.editor.notHeld")),
                None => item,
            }
        })
        .collect();
    let mut body = div()
        .flex()
        .flex_col()
        .gap(space::S10)
        .child(note(tf("roles.assign.body", &[("name", &name)])))
        .child(note(t("roles.access")))
        .child(
            CheckList::new("assign-roles", title.clone(), list, t("roles.assign.none"))
                .busy(busy)
                .on_toggle(move |id, on, _w, cx| {
                    if let Some(role) = user_of(id) {
                        assign_toggle(w, role.0, on, cx);
                    }
                }),
        );
    if let Some(problem) = problem {
        body = body.child(line(
            problem,
            text::UI,
            dilla_desktop_ui::text::root_line_height(text::UI),
            color::DANGER,
        ));
    }
    Some(
        Dialog::new("assign-dialog", title, t("roles.assign.close"))
            .body(body)
            .on_close(move |_w, cx| close_assign(w, cx))
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_desktop_ui::components::server_settings::layout as settings_layout;

    /// The centre of the button named `name` (the accessibility tree's bounds, in the window's points).
    fn button_at(
        vcx: &mut gpui::VisualTestContext,
        name: &str,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        // The test window has no screen reader to turn the tree on: turn it on, then draw a frame that builds it.
        vcx.update(|window, cx| {
            window.activate_a11y_for_test();
            window.draw(cx).clear(cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, _| {
            let scale = f64::from(window.scale_factor());
            window
                .a11y_tree_update()
                .expect("accessibility is on")
                .nodes
                .iter()
                .find(|(_, n)| n.role() == gpui::accesskit::Role::Button && n.label() == Some(name))
                .and_then(|(_, n)| n.bounds())
                .map(|r| {
                    gpui::Bounds::from_corners(
                        gpui::point(
                            gpui::px((r.x0 / scale) as f32),
                            gpui::px((r.y0 / scale) as f32),
                        ),
                        gpui::point(
                            gpui::px((r.x1 / scale) as f32),
                            gpui::px((r.y1 / scale) as f32),
                        ),
                    )
                })
        })
    }
    use crate::format::{day, day_time};

    const T: u64 = 1_794_481_738;

    fn ada() -> Member {
        Member {
            user_id: UserId([1; 16]),
            username: "ada".to_owned(),
            display: "Ada".to_owned(),
            kind: 0,
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    /// A private channel's list (@everyone denied, one role allowed): only the holders and the owner, with the section
    /// headings and counts following; unloaded overwrites give no list at all.
    #[test]
    fn a_private_channels_list_has_only_who_can_see_it() {
        use dilla_client::features::roles::perm::VIEW_CHANNEL;
        use dilla_client::state::channels::Community;
        use dilla_client::state::roles::{CommunityAccess, OverwriteSummary};
        let c = CommunityId([7; 16]);
        let channel = ChannelId([9; 16]);
        let (everyone, randy) = ([0xab; 16], [20; 16]);
        let person = |n: u8, name: &str, roles: &[RoleId], kind: u8| Member {
            user_id: UserId([n; 16]),
            username: name.to_owned(),
            display: name.to_owned(),
            kind,
            role_ids: roles.to_vec(),
            status_msg: String::new(),
            bio: String::new(),
        };
        let role = |id: RoleId, name: &str, position: u32, allow: u32| RoleSummary {
            id,
            name: name.to_owned(),
            color: 0,
            position,
            hoist: position > 0,
            mentionable: false,
            allow,
            deny: 0,
            members: 0,
        };
        let mut state = AppState::default();
        state.account.user_id = Some(UserId([1; 16]));
        state.communities.push(Community {
            id: c,
            name: "dilla".to_owned(),
            owner: UserId([1; 16]),
            policy_version: 0,
        });
        state.members.insert(
            c,
            vec![
                person(1, "olof", &[], 0),
                person(6, "ron", &[randy], 0),
                person(7, "rob", &[randy], 0),
                person(8, "barlesh", &[], 0),
                person(9, "nina", &[], 0),
                person(5, "mrkim", &[], 1),
            ],
        );
        state.people.presence.insert(
            c,
            [(1, Wire::Online), (6, Wire::Online), (7, Wire::Offline)]
                .into_iter()
                .map(|(n, p)| (UserId([n; 16]), p))
                .collect(),
        );
        state.roles.roles.insert(
            c,
            vec![
                role(everyone, "@everyone", 0, VIEW_CHANNEL),
                role(randy, "randy", 3, 0),
            ],
        );
        state.roles.access.insert(
            c,
            CommunityAccess {
                loaded: true,
                everyone_id: Some(everyone),
                ..CommunityAccess::default()
            },
        );
        assert!(
            groups(
                &state,
                c,
                Some(channel),
                &roster_of(&state, c),
                &mut |_, _| None
            )
            .is_none(),
            "no list while the overwrites are not read"
        );
        assert_eq!(
            header_count(&state, c, Some(channel)),
            6,
            "the header counts the roster until the overwrites are read"
        );
        let own = |target, allow, deny| OverwriteSummary {
            kind: 0,
            target_id: target,
            allow,
            deny,
        };
        state.roles.overwrites.insert(
            c,
            [(
                channel,
                vec![own(everyone, 0, VIEW_CHANNEL), own(randy, VIEW_CHANNEL, 0)],
            )]
            .into_iter()
            .collect(),
        );
        let listed = groups(
            &state,
            c,
            Some(channel),
            &roster_of(&state, c),
            &mut |_, _| None,
        )
        .expect("the list");
        let shape: Vec<(SharedString, usize)> = listed
            .iter()
            .filter(|g| !g.members.is_empty())
            .map(|g| (g.title.clone(), g.members.len()))
            .collect();
        assert_eq!(
            shape,
            [
                (SharedString::from("randy"), 1),
                (t("layout.members.online").into(), 1),
                (t("layout.members.offline").into(), 1),
            ]
        );
        assert_eq!(listed.iter().map(|g| g.members.len()).sum::<usize>(), 3);
        assert_eq!(
            header_count(&state, c, Some(channel)),
            3,
            "the header's count is the list's"
        );
        assert_eq!(header_count(&state, c, None), 6);
        // Without a channel (Server settings) the whole roster stays.
        let all =
            groups(&state, c, None, &roster_of(&state, c), &mut |_, _| None).expect("the roster");
        assert_eq!(all.iter().map(|g| g.members.len()).sum::<usize>(), 6);
    }

    /// Lounge with a call of `in_call`, and Upstairs, in a server of Mira (1), Ada (2, who reads), Björn (3), Sam (4)
    /// and Glenn (5, a Bot), all of it read.
    fn beside(in_call: &[u8]) -> (AppState, Channel) {
        use dilla_client::features::roles::perm::VIEW_CHANNEL;
        use dilla_client::state::channels::Community;
        use dilla_client::state::roles::CommunityAccess;
        let c = CommunityId([7; 16]);
        let everyone = [0xab; 16];
        let mut state = AppState::default();
        state.account.user_id = Some(UserId([2; 16]));
        state.communities.push(Community {
            id: c,
            name: "dilla".to_owned(),
            owner: UserId([1; 16]),
            policy_version: 0,
        });
        let names = ["Mira", "Ada", "Björn", "Sam", "Glenn"];
        let people = (1u8..).zip(names).map(|(n, name)| Member {
            user_id: UserId([n; 16]),
            username: name.to_owned(),
            display: name.to_owned(),
            kind: u8::from(n == 5),
            ..ada()
        });
        state.members.insert(c, people.collect());
        let online = (1..=5).map(|n| (UserId([n; 16]), Wire::Online)).collect();
        state.people.presence.insert(c, online);
        state.roles.roles.insert(
            c,
            vec![RoleSummary {
                id: everyone,
                name: "@everyone".to_owned(),
                color: 0,
                position: 0,
                hoist: false,
                mentionable: false,
                allow: VIEW_CHANNEL,
                deny: 0,
                members: 0,
            }],
        );
        let access = CommunityAccess {
            loaded: true,
            everyone_id: Some(everyone),
            ..CommunityAccess::default()
        };
        state.roles.access.insert(c, access);
        state.roles.overwrites.insert(c, Default::default());
        let voice = |id: u8, name: &str| Channel {
            id: ChannelId([id; 16]),
            community_id: c,
            kind: 1,
            mode: 0,
            name: name.to_owned(),
            topic: String::new(),
            parent_id: None,
            position: u32::from(id),
            slowmode: 0,
            text_group_id: None,
            group: dilla_client::state::ChannelGroupState::None,
            private: false,
        };
        state.channels = vec![voice(20, "Lounge"), voice(21, "Upstairs")];
        call(&mut state, 20, in_call);
        let lounge = state.channels[0].clone();
        (state, lounge)
    }

    /// `people` are in the call of the channel `id`.
    fn call(state: &mut AppState, id: u8, people: &[u8]) {
        use dilla_client::state::voice::{VoiceParticipant, flags};
        let there = people.iter().map(|n| VoiceParticipant {
            user_id: UserId([*n; 16]),
            device_id: dilla_client::state::DeviceId([100 + n; 16]),
            flags: flags::IN_CALL,
            own: *n == 2,
        });
        state
            .voice
            .place(ChannelId([id; 16]), Some([id; 16]), there.collect());
    }

    /// Each section's title with its people.
    fn shape(groups: &[ListGroup]) -> Vec<(String, Vec<String>)> {
        let names = |g: &ListGroup| g.members.iter().map(|m| m.name.to_string()).collect();
        groups
            .iter()
            .map(|g| (g.title.to_string(), names(g)))
            .collect()
    }

    fn list(state: &AppState, channel: &Channel, failed: bool) -> (Vec<ListGroup>, Roster) {
        groups_beside(state, channel, MicAsk::default(), failed, &mut |_, _| None)
    }

    #[test]
    fn the_call_comes_first_and_nobody_twice() {
        let (state, lounge) = beside(&[1, 2, 5]);
        let (groups, roster) = list(&state, &lounge, false);
        assert_eq!(roster, Roster::Read);
        assert_eq!(groups[0].kind, GroupKind::Voice);
        assert_eq!(groups[0].title, "in Lounge");
        let order: Vec<String> = voice::people(&state, &lounge)
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(shape(&groups)[0].1, order, "the sidebar's order");
        assert!(groups[0].members.iter().all(|m| m.voice.is_some()));
        // The rest: no one twice, and no section of the Bot who is in the call.
        assert_eq!(groups.len(), 2, "{:?}", shape(&groups));
        assert_eq!(groups[1].kind, GroupKind::Online);
        assert_eq!(shape(&groups)[1].1, ["Björn", "Sam"]);
    }

    #[test]
    fn an_empty_call_has_no_section() {
        let (state, lounge) = beside(&[]);
        let (groups, _) = list(&state, &lounge, false);
        assert!(groups.iter().all(|g| g.kind != GroupKind::Voice));
        assert_eq!(groups.iter().map(|g| g.members.len()).sum::<usize>(), 5);
    }

    #[test]
    fn someone_in_another_channel_says_where() {
        use dilla_client::features::roles::perm::VIEW_CHANNEL;
        use dilla_client::state::roles::OverwriteSummary;
        let (mut state, lounge) = beside(&[1]);
        call(&mut state, 21, &[3]);
        let bjorn = |state: &AppState| {
            let (groups, _) = list(state, &lounge, false);
            let mut all = groups.into_iter().flat_map(|g| g.members);
            all.find(|m| m.name == "Björn").expect("listed")
        };
        let seen = bjorn(&state);
        assert_eq!(seen.in_channel.as_deref(), Some("in Upstairs"));
        assert_eq!(seen.said, "Björn, online, in Upstairs");
        // A channel the reader may not see is not named.
        let hidden = OverwriteSummary {
            kind: 0,
            target_id: [0xab; 16],
            allow: 0,
            deny: VIEW_CHANNEL,
        };
        let upstairs = ChannelId([21; 16]);
        let rows = state.roles.overwrites.get_mut(&CommunityId([7; 16]));
        rows.unwrap().insert(upstairs, vec![hidden]);
        let seen = bjorn(&state);
        assert_eq!(seen.in_channel, None);
        assert_eq!(seen.said, "Björn, online");
    }

    #[test]
    fn a_row_says_the_marks_it_shows() {
        let (mut state, lounge) = beside(&[1, 2]);
        state.voice.call.channel = Some(lounge.id);
        state
            .voice
            .speaking
            .insert(dilla_client::state::DeviceId([101; 16]));
        let own = MicAsk {
            muted: true,
            deafened: true,
            ..MicAsk::default()
        };
        let (groups, _) = groups_beside(&state, &lounge, own, false, &mut |_, _| None);
        let said = |name: &str| {
            let mut all = groups[0].members.iter();
            all.find(|m| m.name == name)
                .expect("in the call")
                .said
                .clone()
        };
        assert_eq!(said("Mira"), "Mira, online, speaking");
        // Your own are your switches, before the call says them.
        assert_eq!(said("Ada"), "Ada, online, muted, deafened");
    }

    #[test]
    fn the_roster_failing_keeps_the_call() {
        let (mut state, lounge) = beside(&[1, 2]);
        let c = CommunityId([7; 16]);
        state.roles.access.clear();
        for (failed, roster) in [(true, Roster::Failed), (false, Roster::Loading)] {
            let (groups, now) = list(&state, &lounge, failed);
            assert_eq!(now, roster);
            assert_eq!(groups.len(), 1, "no other name: {:?}", shape(&groups));
            assert_eq!(groups[0].kind, GroupKind::Voice);
        }
        // Someone the roster does not name yet is called as in the sidebar.
        state.members.remove(&c);
        let (groups, _) = list(&state, &lounge, true);
        assert_eq!(groups[0].members.len(), 2);
    }

    /// Your own switches are closed and a moderator's hand is on you: one mark, the moderator's, as on the tile.
    #[test]
    fn a_moderator_s_mark_covers_your_own() {
        use dilla_client::state::voice::moderation::{DEAFENED, MUTED};
        let (mut state, lounge) = beside(&[2]);
        state.voice.call.channel = Some(lounge.id);
        let own = MicAsk {
            muted: true,
            ..MicAsk::default()
        };
        let mut said = |own: MicAsk, moderated: u8| {
            let bits = [(UserId([2; 16]), moderated)].into_iter().collect();
            state.voice.moderation.insert(CommunityId([7; 16]), bits);
            let (groups, _) = groups_beside(&state, &lounge, own, false, &mut |_, _| None);
            groups[0].members[0].said.to_string()
        };
        assert_eq!(said(own, 0), "Ada, online, muted");
        assert_eq!(said(own, MUTED), "Ada, online, muted by a moderator");
        assert_eq!(said(own, DEAFENED), "Ada, online, deafened by a moderator");
        let own = MicAsk {
            deafened: true,
            ..own
        };
        assert_eq!(
            said(own, MUTED),
            "Ada, online, muted by a moderator, deafened"
        );
        assert_eq!(said(own, DEAFENED), "Ada, online, deafened by a moderator");
    }

    /// Who is online is not read yet, or could not be: nobody in the call is called offline.
    #[test]
    fn nobody_in_the_call_is_offline_while_that_is_not_known() {
        let (mut state, lounge) = beside(&[1, 2]);
        state.people.presence.clear();
        for failed in [true, false] {
            let (groups, _) = list(&state, &lounge, failed);
            let said: Vec<_> = groups[0].members.iter().map(|m| m.said.as_ref()).collect();
            assert_eq!(said, ["Mira", "Ada"]);
            assert!(groups[0].members.iter().all(|m| m.status.is_empty()));
        }
        // Your own choice is known here.
        state.profile.presence_choice = Some(dilla_client::state::profile::PresenceChoice::Dnd);
        let (groups, _) = list(&state, &lounge, true);
        assert_ne!(groups[0].members[1].status, "");
    }

    /// The list as it is drawn, 232px wide: the section's speaker, a long heading that is cut, the speaker of someone in
    /// another channel, a moderator's mark, and the note under your own row when nobody else is a member.
    #[gpui::test]
    fn the_list_beside_a_call_as_drawn(cx: &mut gpui::TestAppContext) {
        use dilla_client::state::voice::moderation::MUTED;
        struct Drawn(Vec<ListGroup>, bool);
        impl gpui::Render for Drawn {
            fn render(
                &mut self,
                _: &mut gpui::Window,
                _: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                let list = MemberList::new("members-list", self.0.clone()).alone(self.1);
                div().w(gpui::Pixels::from(232.0)).child(list)
            }
        }
        cx.update(|cx| {
            dilla_desktop_ui::theme::install(cx);
            gpui_component::init(cx);
        });
        let hex = |n: u8| UserId([n; 16]).hex();
        let (mut state, mut lounge) = beside(&[1]);
        lounge.name = "The very long name of a voice channel".into();
        call(&mut state, 21, &[3]);
        let bits = [(UserId([1; 16]), MUTED)].into_iter().collect();
        state.voice.moderation.insert(CommunityId([7; 16]), bits);
        let (groups, _) = list(&state, &lounge, false);
        let (view, vcx) = cx.add_window_view(move |_, _| Drawn(groups, false));
        vcx.run_until_parked();
        let mut at = |s: String| vcx.debug_bounds(Box::leak(s.into_boxed_str()));
        let glyph = at("members-voice-glyph".into()).expect("the speaker");
        let heading = at("members-heading-0".into()).expect("the heading");
        assert_eq!(glyph.size.width, gpui::Pixels::from(11.0));
        assert_eq!(heading.left() - glyph.right(), gpui::Pixels::from(6.0));
        assert!(
            heading.right() <= gpui::Pixels::from(232.0 - 8.0),
            "{heading:?}"
        );
        assert!(at(format!("member-voice-moderated-{}", hex(1))).is_some());
        assert!(at(format!("member-elsewhere-{}", hex(3))).is_some());
        assert!(at(format!("member-elsewhere-{}", hex(4))).is_none());
        assert!(at("members-note".into()).is_none());

        let me = UserId([2; 16]);
        let members = state.members.get_mut(&CommunityId([7; 16])).unwrap();
        members.retain(|m| m.user_id == me);
        call(&mut state, 20, &[]);
        let (groups, _) = list(&state, &lounge, false);
        vcx.update(|_, cx| {
            view.update(cx, |v, cx| {
                *v = Drawn(groups, true);
                cx.notify();
            })
        });
        vcx.run_until_parked();
        let row = vcx.debug_bounds(Box::leak(format!("member-row-{}", hex(2)).into_boxed_str()));
        let note = vcx.debug_bounds("members-note").expect("the note");
        assert!(note.top() >= row.expect("your own row").bottom());
    }

    /// Someone who moves from the server's list into the call's section takes their role's colour along.
    #[test]
    fn a_role_s_colour_goes_along_into_the_call() {
        let c = CommunityId([7; 16]);
        let (mut state, lounge) = beside(&[1]);
        let role = [0xcd; 16];
        let roles = state.roles.roles.get_mut(&c).unwrap();
        roles.push(RoleSummary {
            id: role,
            name: "Crew".to_owned(),
            color: 0x00ff_8800,
            position: 1,
            hoist: true,
            mentionable: false,
            allow: 0,
            deny: 0,
            members: 1,
        });
        state.members.get_mut(&c).unwrap()[0].role_ids = vec![role];
        let (groups, _) = list(&state, &lounge, false);
        assert_eq!(groups[0].members[0].name, "Mira");
        assert_eq!(groups[0].members[0].color, Some(0x00ff_8800));
    }

    #[test]
    fn who_shares_is_said_to_share() {
        let (mut state, lounge) = beside(&[1]);
        let device = dilla_client::state::DeviceId([101; 16]);
        let there = dilla_client::state::voice::VoiceParticipant {
            user_id: UserId([1; 16]),
            device_id: device,
            flags: dilla_client::state::voice::flags::IN_CALL
                | dilla_client::state::voice::flags::SCREEN,
            own: false,
        };
        state.voice.place(lounge.id, Some(lounge.id.0), vec![there]);
        let (groups, _) = list(&state, &lounge, false);
        assert_eq!(groups[0].members[0].said, "Mira, online, sharing");
    }

    #[test]
    fn an_unread_roster_gives_no_count() {
        let (mut state, lounge) = beside(&[1]);
        assert_eq!(count_beside(&state, &lounge), Some(5));
        state.roles.overwrites.clear();
        assert_eq!(count_beside(&state, &lounge), None);
    }

    /// A read that fails is asked again by a timer, never by a draw.
    #[gpui::test]
    fn a_failed_read_waits_before_the_next(cx: &mut gpui::TestAppContext) {
        use std::time::Duration;
        let c = CommunityId([7; 16]);
        let w = WindowId::from(1u64);
        cx.update(|cx| cx.set_global(FailingReads::default()));
        let asked = |cx: &mut gpui::TestAppContext| {
            // As many draws as may be.
            for _ in 0..100 {
                cx.update(|cx| ensure_loaded(w, "people", c, None, cx));
            }
            cx.run_until_parked();
            cx.update(|cx| cx.global::<FailingReads>().0)
        };
        let mut n = 1;
        assert_eq!(asked(cx), n);
        for wait in [5u64, 10, 20, 40, 60, 60] {
            cx.executor()
                .advance_clock(Duration::from_millis(wait * 1000 - 30));
            assert_eq!(asked(cx), n, "before {wait} s");
            cx.executor().advance_clock(Duration::from_millis(30));
            n += 1;
            assert_eq!(asked(cx), n, "after {wait} s");
        }
        // "Try again" asks at once, and the timer it overtook does not ask too.
        // A second press while that read is under way asks nothing.
        cx.update(|cx| {
            retry_people(w, c, cx);
            assert!(ui(w, cx).people_under_way(c));
            retry_people(w, c, cx);
        });
        n += 1;
        assert_eq!(asked(cx), n);
        cx.update(|cx| assert!(!ui(w, cx).people_under_way(c)));
        cx.executor().advance_clock(Duration::from_secs(59));
        assert_eq!(asked(cx), n);
        cx.update(|cx| assert!(failure(w, "people", c, cx).is_some()));
        // A new connection and a change of the server ask at once, and the waits start from the first again. The long
        // wait from before runs out meanwhile and asks nothing.
        for (readies, owner) in [(0u64, 1u8), (1, 1), (1, 2)] {
            let mut state = AppState::default();
            state.connection.readies = readies;
            state
                .communities
                .push(dilla_client::state::channels::Community {
                    id: c,
                    owner: UserId([owner; 16]),
                    name: String::new(),
                    policy_version: 0,
                });
            let ctx = SlotCx {
                state: std::sync::Arc::new(state),
                ..SlotCx::default()
            };
            cx.update(|cx| sync(w, &ctx, cx));
            if (readies, owner) == (0, 1) {
                assert_eq!(asked(cx), n, "nothing changed");
                continue;
            }
            n += 1;
            assert_eq!(asked(cx), n);
            cx.executor().advance_clock(Duration::from_millis(4970));
            assert_eq!(asked(cx), n);
            cx.executor().advance_clock(Duration::from_millis(30));
            n += 1;
            assert_eq!(asked(cx), n);
        }
        // A server that was left is not asked for any more.
        let ctx = SlotCx::default();
        cx.update(|cx| sync(w, &ctx, cx));
        cx.executor().advance_clock(Duration::from_secs(120));
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(cx.global::<FailingReads>().0, n);
            assert!(failure(w, "people", c, cx).is_none());
        });
    }

    /// Two servers whose people cannot be read: a press and a change of the one leave the other's failure and wait alone. A
    /// server that was left and joined again starts no serial over.
    #[gpui::test]
    fn one_server_s_failure_is_not_another_s(cx: &mut gpui::TestAppContext) {
        use std::time::Duration;
        let (a, b) = (CommunityId([7; 16]), CommunityId([8; 16]));
        let w = WindowId::from(1u64);
        let of = |servers: &[(CommunityId, u8)]| {
            let mut state = AppState::default();
            for (id, owner) in servers {
                state
                    .communities
                    .push(dilla_client::state::channels::Community {
                        id: *id,
                        owner: UserId([*owner; 16]),
                        name: String::new(),
                        policy_version: 0,
                    });
            }
            SlotCx {
                state: std::sync::Arc::new(state),
                ..SlotCx::default()
            }
        };
        let tries = |cx: &mut gpui::TestAppContext| {
            cx.run_until_parked();
            cx.update(|cx| {
                [a, b].map(|c| {
                    assert!(failure(w, "people", c, cx).is_some());
                    ui(w, cx).people_reads[&c].tries
                })
            })
        };
        cx.update(|cx| {
            cx.set_global(FailingReads::default());
            sync(w, &of(&[(a, 1), (b, 1)]), cx);
            ensure_loaded(w, "people", a, None, cx);
            ensure_loaded(w, "people", b, None, cx);
        });
        assert_eq!(tries(cx), [1, 1]);
        cx.update(|cx| retry_people(w, a, cx));
        assert_eq!(tries(cx), [2, 1], "a press");
        cx.update(|cx| {
            sync(w, &of(&[(a, 2), (b, 1)]), cx);
            assert!(failure(w, "people", b, cx).is_some());
            ensure_loaded(w, "people", a, None, cx);
        });
        assert_eq!(tries(cx), [1, 1], "a change of the server");
        cx.executor().advance_clock(Duration::from_secs(5));
        assert_eq!(tries(cx), [2, 2], "each has its own wait");
        // Left: it is forgotten, and its timer asks nothing.
        let last = cx.update(|cx| {
            let last = ui(w, cx).people_reads[&a].serial;
            sync(w, &of(&[(b, 1)]), cx);
            last
        });
        cx.executor().advance_clock(Duration::from_secs(10));
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(!ui(w, cx).people_reads.contains_key(&a));
            assert!(failure(w, "people", a, cx).is_none());
            sync(w, &of(&[(a, 1), (b, 1)]), cx);
            ensure_loaded(w, "people", a, None, cx);
            assert!(ui(w, cx).people_reads[&a].serial > last, "joined again");
        });
    }

    /// Two reads of the same people under way: the newer one's answer counts, whichever comes last.
    #[gpui::test]
    fn an_older_read_says_nothing_of_a_newer_one(cx: &mut gpui::TestAppContext) {
        let c = CommunityId([7; 16]);
        let w = WindowId::from(1u64);
        let (old, old_job) = tokio::sync::oneshot::channel::<Result<(), ApiError>>();
        let (new, new_job) = tokio::sync::oneshot::channel::<Result<(), ApiError>>();
        cx.update(|cx| {
            for job in [old_job, new_job] {
                ui(w, cx).asked.insert(("people", c));
                read(w, "people", c, Box::pin(async { job.await.unwrap() }), cx);
            }
        });
        assert!(new.send(Ok(())).is_ok());
        cx.run_until_parked();
        assert!(old.send(Err(ApiError::local(0, "offline", ""))).is_ok());
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(failure(w, "people", c, cx).is_none());
            assert!(!ui(w, cx).people_under_way(c));
        });
    }

    fn ban(expires: Option<u64>) -> BanSummary {
        BanSummary {
            user_id: UserId([2; 16]),
            name: "Björn".to_owned(),
            reason: String::new(),
            by_user: UserId([1; 16]),
            created: T,
            expires,
        }
    }

    #[test]
    fn a_ban_row_names_who_banned_and_when_it_ends() {
        let now = T + 60;
        let members = [ada()];
        let soon = ban(Some(T + 3600));
        let until_soon = tf("admin.bans.until", &[("date", &day_time(T + 3600))]);
        assert_eq!(
            ban_details(&soon, Some(&members), now),
            vec![
                tf("admin.bans.by", &[("name", "Ada"), ("date", &day(T))]),
                until_soon.clone(),
                t("admin.bans.noReason").to_owned(),
            ]
        );
        // Until the members are read, the clause naming the banner is left out.
        assert_eq!(
            ban_details(&soon, None, now),
            vec![until_soon, t("admin.bans.noReason").to_owned()]
        );
        // A banner who left is a former member.
        assert_eq!(
            ban_details(&soon, Some(&[]), now)[0],
            tf(
                "admin.bans.by",
                &[("name", t("admin.member.former")), ("date", &day(T))]
            )
        );
        // Further off than two days: the day alone.
        assert_eq!(
            ban_details(&ban(Some(T + 3 * 86_400)), None, now)[0],
            tf("admin.bans.until", &[("date", &day(T + 3 * 86_400))])
        );
        assert_eq!(
            ban_details(&ban(Some(now - 1)), None, now)[0],
            tf("admin.bans.lapsed", &[("date", &day(now - 1))])
        );
        assert_eq!(
            ban_details(&ban(None), None, now)[0],
            t("admin.bans.forever")
        );
    }

    /// R20: a moderation dialog in flight prints its kind and community, never the member it acts on.
    #[test]
    fn a_moderation_dialog_keeps_its_member_out_of_debug() {
        let dialog = ModDialog {
            kind: ModKind::Ban,
            community: CommunityId([7; 16]),
            target: UserId([2; 16]),
            name: "Bjornsson".to_owned(),
            server: "Midgard".to_owned(),
            request: [9; 16],
        };
        let user = format!("{:?}", UserId([2; 16]));
        for shown in [format!("{dialog:?}"), format!("{dialog:#?}")] {
            assert!(shown.contains("Ban"), "the kind shows");
            assert!(!shown.contains("Bjornsson"), "a name");
            assert!(!shown.contains(&user), "the member's id");
            assert!(!shown.contains("Midgard"), "the server's name");
            assert!(!shown.contains("9, 9"), "the request id");
        }
    }

    /// BansSection.tsx `loadError`: a failed read keeps its `asked` entry, so no draw asks again, and records its code; the
    /// retry clears both.
    #[test]
    fn a_failed_read_waits_for_the_retry() {
        let c = CommunityId([7; 16]);
        for what in ["people", "self", "bans"] {
            let mut u = MembersUi::default();
            assert!(u.asked.insert((what, c)), "the first draw asks");
            u.read_failed(what, c, "E_FORBIDDEN".to_owned(), 0);
            for _ in 0..3 {
                assert!(!u.asked.insert((what, c)), "{what}: a draw asks nothing");
            }
            assert_eq!(u.failed.get(&(what, c)).unwrap(), "E_FORBIDDEN");
            u.forget_read(what, c);
            assert!(u.failed.is_empty());
            assert!(u.asked.insert((what, c)), "{what}: the retry asks again");
        }
    }

    /// The reads of a window whose slot context [`sync`] gets, failed: which are to be asked again.
    fn asks_again(cx: &mut gpui::VisualTestContext, c: CommunityId) -> Vec<&'static str> {
        cx.update(|window, cx| {
            let u = ui(window.window_handle().window_id(), cx);
            let all = ["people", "self", "bans"].into_iter();
            all.filter(|what| !u.asked.contains(&(*what, c)) && !u.failed.contains_key(&(*what, c)))
                .collect()
        })
    }

    fn sync_state(cx: &mut gpui::VisualTestContext, state: &AppState) {
        let ctx = SlotCx {
            state: std::sync::Arc::new(state.clone()),
            ..SlotCx::default()
        };
        cx.update(|window, cx| sync(window.window_handle().window_id(), &ctx, cx));
    }

    fn fail_all(cx: &mut gpui::VisualTestContext, c: CommunityId, asked_at: u64) {
        cx.update(|window, cx| {
            let u = ui(window.window_handle().window_id(), cx);
            for what in ["people", "self", "bans"] {
                u.asked.insert((what, c));
                u.read_failed(what, c, "E_NETWORK".to_owned(), asked_at);
            }
        });
    }

    #[gpui::test]
    fn a_new_ready_forgets_failed_reads(cx: &mut gpui::TestAppContext) {
        let c = CommunityId([7; 16]);
        let cx = cx.add_empty_window();
        let mut state = AppState::default();
        state.connection.readies = 1;
        sync_state(cx, &state);
        fail_all(cx, c, 1);
        sync_state(cx, &state);
        assert!(asks_again(cx, c).is_empty(), "the same connection");
        state.connection.readies = 2;
        sync_state(cx, &state);
        assert_eq!(asks_again(cx, c), ["people", "self", "bans"]);
        // One asked on the old connection whose failure comes after the new ready.
        fail_all(cx, c, 1);
        assert_eq!(asks_again(cx, c), ["people", "self", "bans"]);
    }

    /// Who came and went while the connection was gone was told to nobody: a read that went well is asked again too.
    #[gpui::test]
    fn a_new_ready_reads_the_people_again(cx: &mut gpui::TestAppContext) {
        let c = CommunityId([7; 16]);
        let cx = cx.add_empty_window();
        let mut state = AppState::default();
        state.connection.readies = 1;
        sync_state(cx, &state);
        cx.update(|window, cx| {
            let u = ui(window.window_handle().window_id(), cx);
            u.asked.extend([("people", c), ("bans", c)]);
        });
        sync_state(cx, &state);
        assert_eq!(asks_again(cx, c), ["self"], "the same connection");
        state.connection.readies = 2;
        sync_state(cx, &state);
        assert_eq!(asks_again(cx, c), ["people", "self"]);
    }

    /// Left and joined again between two draws: the client let the presence go, and only that says so here.
    #[gpui::test]
    fn a_presence_that_is_gone_is_read_again_once(cx: &mut gpui::TestAppContext) {
        let c = CommunityId([7; 16]);
        let cx = cx.add_empty_window();
        let mut state = AppState::default();
        state.communities.push(dilla_client::state::Community {
            id: c,
            name: String::new(),
            owner: UserId([1; 16]),
            policy_version: 0,
        });
        let ask = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                let u = ui(window.window_handle().window_id(), cx);
                u.asked.insert(("people", c));
            });
        };
        let again = |cx: &mut gpui::VisualTestContext| asks_again(cx, c).contains(&"people");
        sync_state(cx, &state);
        ask(cx);
        sync_state(cx, &state);
        assert!(!again(cx), "not there yet");
        state.people.presence.insert(c, Default::default());
        sync_state(cx, &state);
        assert!(!again(cx), "there");
        state.people.presence.clear();
        sync_state(cx, &state);
        assert!(again(cx), "gone");
        ask(cx);
        sync_state(cx, &state);
        assert!(!again(cx), "once");
    }

    /// The second read succeeds: the failure is over, and nothing is asked again. Let go of, or with
    /// the server left, the window waits for nothing.
    #[gpui::test]
    fn a_read_that_succeeds_ends_the_asking(cx: &mut gpui::TestAppContext) {
        use std::time::Duration;
        let c = CommunityId([7; 16]);
        let w = WindowId::from(1u64);
        let asked = |cx: &mut gpui::TestAppContext| {
            cx.run_until_parked();
            cx.update(|cx| cx.global::<FailingReads>().0)
        };
        cx.update(|cx| {
            cx.set_global(FailingReads::default());
            ensure_loaded(w, "people", c, None, cx);
        });
        assert_eq!(asked(cx), 1);
        cx.executor().advance_clock(Duration::from_secs(5));
        assert_eq!(asked(cx), 2);
        cx.update(|cx| {
            assert!(failure(w, "people", c, cx).is_some());
            read(w, "people", c, Box::pin(async { Ok(()) }), cx);
        });
        cx.run_until_parked();
        cx.update(|cx| assert!(failure(w, "people", c, cx).is_none()));
        cx.executor().advance_clock(Duration::from_secs(120));
        assert_eq!(asked(cx), 2);
        cx.update(|cx| {
            // Pressed and drawn twice, while the read is under way: one read.
            for _ in 0..2 {
                retry(w, "people", c, cx);
                ensure_loaded(w, "people", c, None, cx);
            }
        });
        assert_eq!(asked(cx), 3);
        cx.update(|cx| ui(w, cx).stop_people());
        cx.executor().advance_clock(Duration::from_secs(120));
        assert_eq!(asked(cx), 3);
        // A server that is left while its read fails is not asked for any more, on the same connection.
        let mut state = AppState::default();
        state.communities.push(dilla_client::state::Community {
            id: c,
            name: String::new(),
            owner: UserId([1; 16]),
            policy_version: 0,
        });
        let of = |state: AppState| SlotCx {
            state: std::sync::Arc::new(state),
            ..SlotCx::default()
        };
        cx.update(|cx| {
            sync(w, &of(state), cx);
            ensure_loaded(w, "people", c, None, cx);
        });
        assert_eq!(asked(cx), 4);
        cx.update(|cx| {
            sync(w, &of(AppState::default()), cx);
            assert!(failure(w, "people", c, cx).is_none());
        });
        cx.executor().advance_clock(Duration::from_secs(120));
        assert_eq!(asked(cx), 4);
    }

    /// Somebody who has just joined, whom the read has not named yet: at the end, under no heading, without a mark and
    /// without a word, and not among the offline.
    #[test]
    fn who_is_not_known_is_not_called_offline() {
        let c = CommunityId([7; 16]);
        let (new, off) = (UserId([8; 16]), UserId([9; 16]));
        let mut state = AppState::default();
        state.communities.push(dilla_client::state::Community {
            id: c,
            name: String::new(),
            owner: ada().user_id,
            policy_version: 0,
        });
        let named = |user_id| Member { user_id, ..ada() };
        let all = vec![named(new), ada(), named(off)];
        state.members.insert(c, all);
        let there = [(ada().user_id, Wire::Online), (off, Wire::Offline)];
        state.people.presence.insert(c, there.into());
        let shown = |state: &AppState| -> Vec<_> {
            let all = groups(state, c, None, &roster_of(state, c), &mut |_, _| None).unwrap();
            all.into_iter()
                .filter(|g| !g.members.is_empty())
                .map(|g| {
                    let m = &g.members[0];
                    let said = (m.presence, m.status.to_string());
                    (g.kind, g.title.to_string(), g.members.len(), said)
                })
                .collect()
        };
        let before = shown(&state);
        let kinds: Vec<_> = before.iter().map(|g| (g.0, g.2)).collect();
        let (online, offline) = ((GroupKind::Online, 1), (GroupKind::Offline, 1));
        assert_eq!(kinds, [online, offline, (GroupKind::Unknown, 1)]);
        assert_eq!(before[2].1, "");
        assert_eq!(before[2].3, (None, String::new()));
        let there = state.people.presence.get_mut(&c).unwrap();
        there.insert(new, Wire::Offline);
        let kinds: Vec<_> = shown(&state).iter().map(|g| (g.0, g.2)).collect();
        assert_eq!(kinds, [online, (GroupKind::Offline, 2)]);
    }

    #[gpui::test]
    fn a_role_change_forgets_a_failed_read(cx: &mut gpui::TestAppContext) {
        let c = CommunityId([7; 16]);
        let cx = cx.add_empty_window();
        let mut state = AppState::default();
        state.communities.push(dilla_client::state::Community {
            id: c,
            name: "crew".into(),
            owner: ada().user_id,
            policy_version: 0,
        });
        state.members.insert(c, vec![ada()]);
        sync_state(cx, &state);
        fail_all(cx, c, 0);
        sync_state(cx, &state);
        assert!(asks_again(cx, c).is_empty());
        let mut changed = ada();
        changed.role_ids = vec![[3; 16]];
        state.members.insert(c, vec![changed]);
        sync_state(cx, &state);
        assert_eq!(asks_again(cx, c), ["people"]);
    }

    /// The Bans section drawn in a window: `community`'s state, in a column `width` wide.
    struct BansHost {
        ctx: SlotCx,
        community: CommunityId,
    }

    impl gpui::Render for BansHost {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div().w(settings_layout::BAN_TEST_W).child(pages::bans_page(
                &self.ctx,
                self.community,
                window,
                cx,
            ))
        }
    }

    fn host(state: AppState, community: CommunityId) -> BansHost {
        BansHost {
            ctx: SlotCx {
                state: std::sync::Arc::new(state),
                community: Some(community),
                clock: crate::screens::shell::Clock::Fixed {
                    now: T + 60,
                    utc: true,
                },
                ..SlotCx::default()
            },
            community,
        }
    }

    /// ManageList.css `overflow-wrap: anywhere`: a reason far longer than the row (here one unbroken run) wraps inside
    /// the text column, which ends where the Unban button begins; it never runs under the button.
    #[gpui::test]
    fn a_long_ban_reason_wraps_left_of_unban(cx: &mut gpui::TestAppContext) {
        let c = CommunityId([7; 16]);
        let mut state = AppState::default();
        state.members.insert(c, vec![ada()]);
        let mut long = ban(Some(T + 3600));
        long.reason = "x".repeat(400);
        let hex = long.user_id.hex();
        state.people.bans.insert(c, vec![long]);
        // The component library's theme only (`crate::install` would pin the locale for the whole test binary).
        cx.update(|cx| {
            dilla_desktop_ui::theme::install(cx);
            gpui_component::init(cx);
        });
        let (_view, vcx) = cx.add_window_view(move |_, _| host(state, c));
        vcx.run_until_parked();
        let text = vcx
            .debug_bounds(Box::leak(
                format!("settings-row-ban-{hex}-text").into_boxed_str(),
            ))
            .expect("the row's text is drawn");
        let unban = button_at(vcx, t("settingsRedesign.bans.unban"))
            .expect("Unban is offered on every row");
        assert!(text.right() <= unban.left(), "the text ends left of Unban");
        // The hint (who, then the reason) takes several lines.
        let hint = vcx
            .debug_bounds(Box::leak(
                format!("settings-row-ban-{hex}-hint").into_boxed_str(),
            ))
            .expect("the hint is drawn");
        // Unwrapped, the hint is one line; the 400-character reason adds at least one more.
        let one_line = dilla_desktop_ui::tokens::settings::HINT_LINE;
        assert!(hint.size.height >= one_line + one_line, "the reason wraps");
    }

    /// BansSection.tsx: a failed read shows `admin.bans.error.load` and a retry instead of the list; the retry clears the
    /// failure and the read, so the next draw reads the list once more.
    #[gpui::test]
    fn a_failed_ban_read_shows_the_alert_and_the_retry_clears_it(cx: &mut gpui::TestAppContext) {
        let c = CommunityId([7; 16]);
        let mut state = AppState::default();
        state.people.bans.insert(c, vec![ban(None)]);
        // The component library's theme only (`crate::install` would pin the locale for the whole test binary).
        cx.update(|cx| {
            dilla_desktop_ui::theme::install(cx);
            gpui_component::init(cx);
        });
        let (_view, vcx) = cx.add_window_view(move |_, _| host(state, c));
        let w = vcx.update(|window, _| window.window_handle().window_id());
        vcx.update(|_, cx| {
            let u = ui(w, cx);
            u.asked.insert(("bans", c));
            u.read_failed("bans", c, "E_FORBIDDEN".to_owned(), 0);
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert!(
            button_at(vcx, t("settingsRedesign.state.retry")).is_some(),
            "Could not load shows with Try again"
        );
        let hex = UserId([2; 16]).hex();
        let row = |vcx: &mut gpui::VisualTestContext| {
            vcx.debug_bounds(Box::leak(
                format!("settings-row-ban-{hex}-text").into_boxed_str(),
            ))
        };
        assert!(row(vcx).is_none(), "the alert takes the list's place");
        let retry = button_at(vcx, t("settingsRedesign.state.retry"))
            .expect("the retry shows")
            .center();
        vcx.simulate_click(retry, gpui::Modifiers::none());
        vcx.run_until_parked();
        vcx.update(|_, cx| {
            let u = ui(w, cx);
            assert!(u.failed.is_empty(), "the failure is forgotten");
            assert!(!u.asked.contains(&("bans", c)), "the list is read again");
        });
        vcx.update(|window, _| window.refresh());
        vcx.run_until_parked();
        assert!(button_at(vcx, t("settingsRedesign.state.retry")).is_none());
        assert!(row(vcx).is_some(), "the list is back");
    }

    /// An instance that cannot act right now says so in words, as anywhere else, and not by its code.
    #[test]
    fn a_refusal_by_an_unavailable_instance_says_try_again() {
        for code in ["E_UNAVAILABLE", "E_NETWORK"] {
            let e = ApiError::local(503, code, "");
            for kind in [ModKind::Warn, ModKind::Timeout, ModKind::Kick] {
                assert_eq!(refusal_text(kind, &e, "Bea", "Midgard"), failure_text(code));
            }
        }
    }

    /// Where a warning's case went, in the words of the dialog's toast and of `/warn`.
    #[test]
    fn a_warning_says_where_its_case_went() {
        let said = |evidence, refused| {
            let receipt = WarnReceipt {
                request_id: [1; 16],
                action_id: [2; 16],
                revision: 1,
                accepted_at: T,
                evidence,
                refused,
            };
            warned_text(&receipt, "Bea")
        };
        for (evidence, refused, text) in [
            (
                Evidence::Accepted,
                None,
                "Warning sent to the moderation log for Bea.",
            ),
            (
                Evidence::Pending,
                None,
                "Warning accepted for Bea; case delivery is pending and will retry.",
            ),
            (Evidence::NoBot, None, "Warning recorded for Bea."),
            (
                Evidence::Rejected,
                Some("E_INVALID"),
                "Warning recorded for Bea, but the Bot refused its case (E_INVALID).",
            ),
        ] {
            assert_eq!(said(evidence, refused), text);
        }
    }

    /// The open moderation dialog, alone in a window.
    struct DialogHost(SlotCx);

    impl gpui::Render for DialogHost {
        fn render(
            &mut self,
            window: &mut Window,
            cx: &mut gpui::Context<Self>,
        ) -> impl IntoElement {
            div()
                .size_full()
                .children(dialog_overlay(&self.0, window, cx))
        }
    }

    /// The warning's question says what becomes of its reason: the moderation log, or nothing without a Bot that keeps
    /// one. The longer of the two still leaves the confirm button inside the smallest window.
    #[gpui::test]
    fn the_warning_dialog_says_what_becomes_of_the_reason(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            dilla_desktop_ui::theme::install(cx);
            gpui_component::init(cx);
        });
        let c = CommunityId([7; 16]);
        let mut without = AppState::default();
        without
            .bot
            .catalogs
            .insert(c, crate::screens::messages::removal::tests::no_bot());
        for (state, body) in [
            (AppState::default(), "mod.warn.body"),
            (without, "mod.warn.bodyNoBot"),
        ] {
            let ctx = host(state, c).ctx;
            let (view, vcx) = cx.add_window_view(move |_, _| DialogHost(ctx));
            let w = vcx.update(|window, _| window.window_handle().window_id());
            vcx.update(|window, cx| {
                ui(w, cx).dialog = Some(ModDialog {
                    kind: ModKind::Warn,
                    community: c,
                    target: UserId([1; 16]),
                    name: "Ada".to_owned(),
                    server: "Midgard".to_owned(),
                    request: [9; 16],
                });
                window.refresh();
            });
            vcx.simulate_resize(gpui::size(
                gpui::px(crate::WORKSPACE_MIN.0),
                gpui::px(crate::WORKSPACE_MIN.1),
            ));
            vcx.run_until_parked();
            let button = button_at(vcx, t("mod.warn.confirm")).expect("the confirm is drawn");
            assert!(button.bottom() <= gpui::px(crate::WORKSPACE_MIN.1));
            let wanted = tf(body, &[("name", "Ada")]);
            let said = |vcx: &mut gpui::VisualTestContext| {
                vcx.update(|window, _| {
                    let tree = window.a11y_tree_update().expect("accessibility is on");
                    let mut nodes = tree.nodes.iter();
                    nodes.any(|(_, n)| n.description() == Some(wanted.as_str()))
                })
            };
            assert!(said(vcx), "{body}");
            // What it says is what a press sends, though a Bot came or went since.
            let kept = body == "mod.warn.body";
            let mut other = AppState::default();
            if kept {
                let none = crate::screens::messages::removal::tests::no_bot();
                other.bot.catalogs.insert(c, none);
            }
            let other = host(other, c).ctx;
            vcx.update(|window, cx| {
                let reason = ui(w, cx).reason.clone().expect("the reason's field");
                reason.update(cx, |r, cx| r.set_value("rude", window, cx));
                ui(w, cx).ctx = Some(other.clone());
                confirm(w, cx);
                assert_eq!(ui(w, cx).sent_logged, Some(kept), "{body}");
                // On its way: the sentence stays.
                ui(w, cx).busy = true;
            });
            view.update(vcx, |v, cx| {
                v.0 = other;
                cx.notify();
            });
            vcx.run_until_parked();
            assert!(said(vcx), "{body}: it is being sent");
            vcx.update(|window, cx| {
                ui(w, cx).busy = false;
                window.refresh();
            });
            vcx.run_until_parked();
            assert!(!said(vcx), "{body}: it is asked again");
        }
    }
}
