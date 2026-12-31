//! Area **members** (Task 14): the member list's extras: presence, the grouping and the person menu, and the profile
//! card.
//!
//! Ports: packages/web/src/screens/admin/{members-model,member-card,role-palette}.ts, and the worker's presence
//! (worker/controller.ts `incomingPresence`, `loadPresence`).
//!
//! Receives op 48 `presence` from the gateway (`crate::sync::route`), through [`AreaFrames`].

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::client::{Client, Inner};
use crate::features::roles::{call, perm, rank, viewer_channel_bits};
use crate::features::server_admin::PermContext;
use crate::gateway::frames::{Frame, Value};
use crate::http::routes as r;
use crate::state::members::{Member, Presence, decode_members};
use crate::state::roles::{CommunityAccess, RoleSummary};
use crate::state::server_admin::Overwrite;
use crate::state::{AppState, ChannelId, CommunityId, UserId};
use crate::sync::api::ApiError;
use crate::sync::route::AreaFrames;
use crate::sync::value::{Rows, at_least, bin16, u53};

/// What came of a whole read of a server's presence ([`Members::load_presence`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenceRead {
    /// It is what the app shows, with the changes that came while it was out.
    Applied,
    /// A read asked for after it was here first. It changed nothing.
    Superseded,
}

/// The members area's handle for members: cheap to clone, no I/O on construction.
#[derive(Clone)]
pub struct Members {
    inner: Arc<Inner>,
}

impl Client {
    /// The [`Members`] handle.
    pub fn members(&self) -> Members {
        Members {
            inner: self.inner().clone(),
        }
    }
}

impl Members {
    /// The handle over `inner` alone.
    #[cfg(test)]
    pub(crate) fn of(inner: Arc<Inner>) -> Self {
        Self { inner }
    }

    /// Runs `job` (built from this handle) on the client's runtime; see [`crate::features::moderation::Moderation::run`].
    pub fn run<T: Send + 'static, F, J: FnOnce(Members) -> F>(
        &self,
        job: J,
    ) -> impl std::future::Future<Output = Result<T, ApiError>> + use<T, F, J>
    where
        F: std::future::Future<Output = Result<T, ApiError>> + Send + 'static,
    {
        crate::features::roles::on_runtime(&self.inner, job(self.clone()))
    }

    /// Reads the presence snapshot of `community` (the pane says loading until it lands).
    pub async fn load_presence(&self, community: CommunityId) -> Result<PresenceRead, ApiError> {
        load_presence(&self.inner, community).await
    }

    /// Reads the member list of `community` again.
    pub async fn reload(&self, community: CommunityId) -> Result<(), ApiError> {
        reload_members(&self.inner, community).await.map(drop)
    }

    /// Everything the members pane and the settings sections of `community` read: the presence, and the caller's access
    /// with the roles and the overwrites. A read of any of them that failed is the answer; the others are published.
    pub async fn open(&self, community: CommunityId) -> Result<(), ApiError> {
        let (presence, access) = tokio::join!(
            load_presence(&self.inner, community),
            crate::features::roles::load_access(&self.inner, community)
        );
        let overwrites =
            access.and_then(|read| read.map_or(Ok(()), |(_, _, overwrites)| overwrites));
        presence.map(|_| ()).and(overwrites)
    }
}

impl Members {
    /// Tells the instance the person is here (op 57 `presence.activity`, gateway.ts `sendPresenceActivity`): the
    /// instance shows an account idle once none of its devices reported input for 10 minutes (gateway presence.go), so
    /// a client that never reports shows its own person idle while they use it. Sent only while connected; the caller
    /// throttles ([`ActivityThrottle`]). The upkeep of the store hears it too. Whether the frame went out.
    pub fn presence_activity(&self) -> bool {
        self.inner.upkeep().in_use();
        if self.inner.snapshot().connection.status != crate::state::ConnectionStatus::Online {
            return false;
        }
        let frame = Frame {
            op: crate::gateway::frames::Op::PRESENCE_ACTIVITY,
            n: 0,
            group_id: None,
            payload: Vec::new(),
        };
        let Ok(bytes) = crate::gateway::frames::encode(&frame) else {
            return false;
        };
        self.inner.engine().send_gateway_frame(bytes)
    }
}

/// The presence the members views show for `user` in `community`. Anyone else: the instance's snapshot (op 48). This
/// account: its own presence choice, the one the user panel shows (`ProfileState::presence_choice`), so the panel and
/// the list never disagree, even before the instance's next presence frame: do not disturb and idle as chosen,
/// invisible as others see it (offline), and online as online unless the instance says idle (no input for 10 minutes,
/// gateway presence.go's auto-idle). With no choice read yet, the snapshot. `None`: not known.
pub fn shown_presence(
    state: &crate::state::AppState,
    community: CommunityId,
    user: UserId,
) -> Option<Presence> {
    use crate::state::profile::PresenceChoice;
    let snapshot = state.presence_of(community, user);
    if state.account.user_id != Some(user) {
        return snapshot;
    }
    Some(match state.profile.presence_choice {
        None => return snapshot,
        Some(PresenceChoice::Invisible) => Presence::Offline,
        Some(PresenceChoice::Dnd) => Presence::Dnd,
        Some(PresenceChoice::Idle) => Presence::Idle,
        Some(PresenceChoice::Online) if snapshot == Some(Presence::Idle) => Presence::Idle,
        Some(PresenceChoice::Online) => Presence::Online,
    })
}

/// Whether `user` counts as online in `community`: whoever the member list does not put under Offline. `None` while it is
/// not known: the presence there is not read under the last ready, or does not name them.
pub fn is_online(
    state: &crate::state::AppState,
    community: CommunityId,
    user: UserId,
) -> Option<bool> {
    shown_presence(state, community, user).map(|p| p != Presence::Offline)
}

/// How many people are online in `community`, by [`is_online`], Bots not counted. `None` while this device cannot know:
/// not connected, or the presence there not read.
pub fn online_count(state: &crate::state::AppState, community: CommunityId) -> Option<usize> {
    let connected = state.connection.status == crate::state::ConnectionStatus::Online;
    let current = connected && state.presence_in(community).is_some();
    let members = state.members.get(&community).filter(|_| current)?;
    let people = members.iter().filter(|m| m.kind != 1);
    Some(
        people
            .filter(|m| is_online(state, community, m.user_id) == Some(true))
            .count(),
    )
}

/// App.tsx's activity sampling: one report per 5 s of input at most (gateway.ts keeps the same 5 s).
#[derive(Clone, Copy, Debug, Default)]
pub struct ActivityThrottle {
    last: Option<std::time::Instant>,
}

impl ActivityThrottle {
    pub const EVERY: std::time::Duration = std::time::Duration::from_secs(5);

    /// Whether input at `now` is reported (and, if so, `now` is the last report).
    pub fn due(&mut self, now: std::time::Instant) -> bool {
        if self
            .last
            .is_some_and(|last| now.saturating_duration_since(last) < Self::EVERY)
        {
            return false;
        }
        self.last = Some(now);
        true
    }
}

#[cfg(test)]
mod activity_tests {
    use super::ActivityThrottle;
    use std::time::{Duration, Instant};

    #[test]
    fn your_own_row_follows_your_choice_and_auto_idle() {
        use super::shown_presence;
        use crate::state::members::Presence;
        use crate::state::profile::PresenceChoice;
        use crate::state::{AppState, CommunityId, UserId};
        let (c, me, ada) = (CommunityId([1; 16]), UserId([2; 16]), UserId([3; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        let snapshot = |s: &mut AppState, mine: Presence| {
            s.people
                .presence
                .insert(c, [(me, mine), (ada, Presence::Idle)].into_iter().collect());
        };
        // The panel says online (the choice); the instance's snapshot says idle only after 10 minutes without input.
        snapshot(&mut s, Presence::Online);
        s.profile.presence_choice = Some(PresenceChoice::Online);
        assert_eq!(shown_presence(&s, c, me), Some(Presence::Online));
        snapshot(&mut s, Presence::Idle);
        assert_eq!(shown_presence(&s, c, me), Some(Presence::Idle), "auto-idle");
        // A choice made here shows at once, before the instance's next presence frame.
        snapshot(&mut s, Presence::Online);
        s.profile.presence_choice = Some(PresenceChoice::Dnd);
        assert_eq!(shown_presence(&s, c, me), Some(Presence::Dnd));
        s.profile.presence_choice = Some(PresenceChoice::Idle);
        assert_eq!(shown_presence(&s, c, me), Some(Presence::Idle));
        s.profile.presence_choice = Some(PresenceChoice::Invisible);
        assert_eq!(shown_presence(&s, c, me), Some(Presence::Offline));
        // No choice read yet: the snapshot. Anyone else: always the snapshot.
        s.profile.presence_choice = None;
        assert_eq!(shown_presence(&s, c, me), Some(Presence::Online));
        s.profile.presence_choice = Some(PresenceChoice::Dnd);
        assert_eq!(shown_presence(&s, c, ada), Some(Presence::Idle));
    }

    /// Someone online, idle, do not disturb, offline, without a row, a Bot, and this account by its own choice.
    #[test]
    fn online_is_what_the_list_says() {
        use super::{GroupKind, is_online, member_groups, online_count};
        use crate::state::members::Presence;
        use crate::state::profile::PresenceChoice;
        use crate::state::{AppState, CommunityId, ConnectionStatus, UserId};
        let (c, me) = (CommunityId([1; 16]), UserId([0; 16]));
        let mut s = AppState::default();
        s.connection.status = ConnectionStatus::Online;
        s.account.user_id = Some(me);
        let person = |n: u8| crate::state::members::Member {
            user_id: UserId([n; 16]),
            username: format!("person{n}"),
            display: String::new(),
            kind: u8::from(n == 6),
            role_ids: Vec::new(),
            status_msg: String::new(),
            bio: String::new(),
        };
        s.members.insert(c, (0..7).map(person).collect());
        assert_eq!(online_count(&s, c), None, "not read");
        let read = [
            (0, Presence::Online),
            (1, Presence::Online),
            (2, Presence::Idle),
            (3, Presence::Dnd),
            (4, Presence::Offline),
            // 5 has no row: not known, and not counted.
            (6, Presence::Online),
        ];
        let read = read.into_iter().map(|(n, p)| (UserId([n; 16]), p));
        s.people.presence.insert(c, read.collect());
        let listed = |s: &AppState| {
            let known = |user| is_online(s, c, user);
            member_groups(&s.members[&c], &[], me, Some(me), Some(&known))
                .iter()
                .filter(|g| matches!(g.kind, GroupKind::Online | GroupKind::Role))
                .map(|g| g.members.len())
                .sum::<usize>()
        };
        for (choice, n) in [
            (None, 4),
            (Some(PresenceChoice::Online), 4),
            (Some(PresenceChoice::Invisible), 3),
        ] {
            s.profile.presence_choice = choice;
            assert_eq!(online_count(&s, c), Some(n), "{choice:?}");
            assert_eq!(listed(&s), n, "{choice:?}");
        }
        let there = s.people.presence.get_mut(&c).expect("read");
        there.insert(UserId([1; 16]), Presence::Offline);
        assert_eq!((online_count(&s, c), listed(&s)), (Some(2), 2));
        // Another server, and no connection.
        assert_eq!(online_count(&s, CommunityId([2; 16])), None);
        s.connection.status = ConnectionStatus::Connecting;
        assert_eq!(online_count(&s, c), None);
    }

    #[test]
    fn input_is_reported_at_most_every_five_seconds() {
        let t0 = Instant::now();
        let mut t = ActivityThrottle::default();
        assert!(t.due(t0), "the first input is reported");
        assert!(!t.due(t0 + Duration::from_secs(1)));
        assert!(!t.due(t0 + Duration::from_millis(4_999)));
        assert!(t.due(t0 + Duration::from_secs(5)));
        assert!(!t.due(t0 + Duration::from_secs(6)));
    }
}

impl AreaFrames for Members {
    /// controller.ts `incomingPresence`: `[user_id, status]`, status 0..=3; anything else is ignored. A community whose
    /// presence is not read yet reads it whole.
    fn on_frame(inner: &Arc<Inner>, f: &Frame) {
        let (Some(user), Some(status)) = (
            f.payload.first().and_then(Value::as_bytes),
            f.payload.get(1).and_then(Value::as_uint),
        ) else {
            return;
        };
        let (Ok(user), Some(status)) = (<[u8; 16]>::try_from(user), Presence::of_wire(status))
        else {
            return;
        };
        let user = UserId(user);
        let s = inner.snapshot();
        // controller.ts `incomingPresence`: this account's own presence changed (a choice made on another device, or
        // here): its choice is read again.
        if s.account.user_id == Some(user) {
            crate::features::profile::refresh_presence_choice(inner);
        }
        let mut unread = Vec::new();
        // Held until the change is published: a read that lands meanwhile is published before it or knows of it.
        let mut book = inner.presence_reads().lock();
        book.changed(user, status);
        for c in &s.communities {
            // Kept of whoever it is: somebody who joined a moment ago is not in the member list yet, and only who is in
            // it is shown.
            if s.people.presence.contains_key(&c.id) {
                let community = c.id;
                inner.publish(move |s| {
                    if let Some(map) = s.people.presence.get_mut(&community) {
                        map.insert(user, status);
                    }
                });
                continue;
            }
            let members = s.members.get(&c.id);
            if members.is_some_and(|m| m.iter().any(|m| m.user_id == user)) {
                unread.push(c.id);
            }
        }
        drop(book);
        for community in unread {
            let inner2 = Arc::clone(inner);
            drop(inner.spawn(async move {
                let _ = load_presence(&inner2, community).await;
                Ok(())
            }));
        }
    }
}

/// The whole presence reads that are out, and what changed since they were asked for. The instance tells a change once,
/// so an answer older than one must not undo it.
#[derive(Default)]
pub(crate) struct PresenceReads(Mutex<PresenceBook>);

/// Every read, change and ready has its number, in the order this device saw them.
#[derive(Default)]
struct PresenceBook {
    now: u64,
    /// How many reads are out.
    out: usize,
    /// The last ready. A read asked for before it may miss what changed while the connection was down.
    ready: u64,
    /// How many readies there were, as [`crate::state::ConnectionState::readies`] counts them.
    readies: u64,
    /// The last change of each person while a read was out.
    changes: HashMap<UserId, (u64, Presence)>,
    /// The newest read shown of each server.
    shown: HashMap<CommunityId, u64>,
}

impl PresenceBook {
    fn next(&mut self) -> u64 {
        self.now += 1;
        self.now
    }

    fn changed(&mut self, user: UserId, status: Presence) {
        if self.out > 0 {
            let now = self.next();
            self.changes.insert(user, (now, status));
        }
    }
}

impl PresenceReads {
    fn lock(&self) -> MutexGuard<'_, PresenceBook> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A ready, in its place among the changes.
    pub(crate) fn ready(&self) {
        let mut book = self.lock();
        book.ready = book.next();
        book.readies += 1;
    }

    fn ask(&self) -> PresenceAsked<'_> {
        let mut book = self.lock();
        book.out += 1;
        PresenceAsked {
            reads: self,
            at: book.next(),
        }
    }
}

/// One read that is out, until this drops.
struct PresenceAsked<'a> {
    reads: &'a PresenceReads,
    at: u64,
}

impl Drop for PresenceAsked<'_> {
    fn drop(&mut self) {
        let mut book = self.reads.lock();
        book.out -= 1;
        if book.out == 0 {
            book.changes.clear();
        }
    }
}

/// routes.ts `getPresenceSnapshot`: `[[user_id, status]]`, published whole with the changes that came while it was out.
/// Asked again when a ready came meanwhile.
pub(crate) async fn load_presence(
    inner: &Inner,
    community: CommunityId,
) -> Result<PresenceRead, ApiError> {
    loop {
        let asked = inner.presence_reads().ask();
        let read = read_presence(inner, community).await?;
        if let Some(done) = show_presence(inner, community, asked.at, read) {
            return Ok(done);
        }
    }
}

/// Shows `read`, asked for at `at`, unless a newer one is shown. `None`: a ready came since.
fn show_presence(
    inner: &Inner,
    community: CommunityId,
    at: u64,
    mut read: HashMap<UserId, Presence>,
) -> Option<PresenceRead> {
    // Held until it is published, as a change is.
    let mut book = inner.presence_reads().lock();
    if at < book.ready {
        return None;
    }
    let shown = book.shown.entry(community).or_default();
    if at < *shown {
        return Some(PresenceRead::Superseded);
    }
    *shown = at;
    let changes: Vec<_> = book.changes.iter().filter(|(_, (n, _))| *n > at).collect();
    let changes: Vec<_> = changes.into_iter().map(|(u, (_, p))| (*u, *p)).collect();
    let ready = book.readies;
    inner.publish(move |s| {
        if !s.communities.iter().any(|c| c.id == community) {
            return;
        }
        read.extend(changes);
        s.people.presence.insert(community, read);
        s.people.presence_ready.insert(community, ready);
    });
    Some(PresenceRead::Applied)
}

async fn read_presence(
    inner: &Inner,
    community: CommunityId,
) -> Result<HashMap<UserId, Presence>, ApiError> {
    let c = community.hex();
    let raw = call::<r::GetPresenceSnapshot>(inner, &[&c], None, None).await?;
    let bad = |e: crate::sync::value::DecodeError| ApiError::local(0, "E_DECODE", e.0);
    let mut map = HashMap::new();
    for row in Rows::of(&raw).map_err(bad)?.iter() {
        let a = at_least(row, 2).map_err(bad)?;
        let status = Presence::of_wire(u53(&a[1]).map_err(bad)?)
            .ok_or_else(|| ApiError::local(0, "E_DECODE", "presence status"))?;
        map.insert(UserId(bin16(&a[0]).map_err(bad)?), status);
    }
    Ok(map)
}

/// The worker's `reloadMembers`: the member list of `community` read again, every page, and the role counts with it.
/// Answers the list, which the window has only once this is published.
pub(crate) async fn reload_members(
    inner: &Inner,
    community: CommunityId,
) -> Result<Vec<Member>, ApiError> {
    let mut all = Vec::new();
    for page in inner.api().list_members(&community.0).await? {
        all.extend(decode_members(&page).map_err(|e| ApiError::local(0, "E_DECODE", e.0))?);
    }
    let read = all.clone();
    inner.publish(move |s| {
        if !s.communities.iter().any(|c| c.id == community) {
            return;
        }
        if let Some(rows) = s.roles.roles.remove(&community) {
            s.roles
                .roles
                .insert(community, crate::features::roles::with_counts(rows, &all));
        }
        s.set_members(community, all);
    });
    Ok(read)
}

/// When this account's timeout in `community` ends, if one this device has read (`people.timeouts`, advisory: the
/// instance decides) still lasts at `now_s`, in Unix seconds.
pub fn own_timeout(state: &AppState, community: CommunityId, now_s: u64) -> Option<u64> {
    let me = state.account.user_id?;
    let expires = *state.people.timeouts.get(&community)?.get(&me)?;
    (expires > now_s).then_some(expires)
}

// ---- members-model.ts ----

/// members-model.ts `memberName`: the display name, else the username.
pub fn member_name(m: &Member) -> &str {
    if m.display.is_empty() {
        &m.username
    } else {
        &m.display
    }
}

/// bot-name.ts `installationBotName` without its fallback: the community's own Bot (`bot_user`, never another Bot of the
/// community) by its member row's name, the display name its managers set with `PATCH /bot/profile`, else its username.
/// `None` while the Bot or its row is unknown or nameless (the caller shows its own fallback).
pub fn installation_bot_name(members: Option<&[Member]>, bot_user: Option<UserId>) -> Option<&str> {
    let user = bot_user?;
    members?
        .iter()
        .find(|m| m.user_id == user)
        .map(member_name)
        .filter(|n| !n.is_empty())
}

/// `localeCompare` as the web sorts names, in the viewer's locale ([`super::collate`]): case and accents only break ties.
pub fn by_name(a: &str, b: &str) -> Ordering {
    super::collate::by_default(a, b).then_with(|| a.cmp(b))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberTag {
    Owner,
    You,
    Bot,
}

/// members-model.ts `MemberRow`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberRow {
    pub user_id: UserId,
    pub name: String,
    pub tags: Vec<MemberTag>,
    /// The colour of the member's highest coloured role (any role, hoisted or not).
    pub color: Option<u32>,
}

/// What a group of the list is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupKind {
    /// A hoisted role.
    Role,
    /// Everyone who holds no hoisted role (and is online, when presence is known).
    Online,
    Bots,
    Offline,
    /// Whose presence is not known, while the others' is: said of nobody, so without a title.
    Unknown,
}

/// members-model.ts `MemberGroup`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberGroup {
    pub kind: GroupKind,
    /// The hoisted role of a [`GroupKind::Role`] group.
    pub role: Option<RoleSummary>,
    pub members: Vec<MemberRow>,
}

fn colour_of(member: &Member, roles: &[RoleSummary]) -> Option<u32> {
    roles
        .iter()
        .filter(|r| r.color != 0 && member.role_ids.contains(&r.id))
        .max_by_key(|r| r.position)
        .map(|r| r.color)
}

/// The `members` who can see `channel`, bots included (the resolver `channel_access` uses decides; the owner and admins
/// always do). `overwrites` are the community's channel overwrites as read; `None` while they, or the roles, are not
/// loaded: the caller shows its loading state, never the whole roster.
pub fn channel_viewers<'a>(
    members: &'a [Member],
    ctx: Option<&PermContext<'_>>,
    overwrites: Option<&[Overwrite]>,
    channel: ChannelId,
) -> Option<Vec<&'a Member>> {
    Some(crate::features::channel_access::viewers(
        ctx?,
        members,
        channel,
        overwrites?,
    ))
}

/// members-model.ts `memberGroups`: by each member's highest hoisted role (highest first), then everyone else, then the
/// Bots, then (with `online`, whether somebody is, `None` for somebody not known) the offline people and those not known. Names sort as `localeCompare` does; each row is tagged owner, you or
/// bot. Empty groups stay in the answer (the view draws only non-empty ones).
pub fn member_groups(
    members: &[Member],
    roles: &[RoleSummary],
    owner: UserId,
    me: Option<UserId>,
    online: Option<&dyn Fn(UserId) -> Option<bool>>,
) -> Vec<MemberGroup> {
    let mut hoisted: Vec<&RoleSummary> = roles.iter().filter(|r| r.hoist).collect();
    hoisted.sort_by_key(|r| std::cmp::Reverse(r.position));
    let mut buckets: HashMap<[u8; 16], Vec<MemberRow>> = HashMap::new();
    let (mut plain, mut bots, mut offline) = (Vec::new(), Vec::new(), Vec::new());
    let mut unknown = Vec::new();
    for m in members {
        let best = m
            .role_ids
            .iter()
            .filter_map(|id| hoisted.iter().find(|r| r.id == *id))
            .max_by_key(|r| r.position);
        let mut tags = Vec::new();
        if m.user_id == owner {
            tags.push(MemberTag::Owner);
        }
        if Some(m.user_id) == me {
            tags.push(MemberTag::You);
        }
        if m.kind == 1 {
            tags.push(MemberTag::Bot);
        }
        let row = MemberRow {
            user_id: m.user_id,
            name: member_name(m).to_owned(),
            tags,
            color: colour_of(m, roles),
        };
        let of_them = online.map(|online| online(m.user_id));
        if m.kind == 1 {
            bots.push(row);
        } else if of_them == Some(None) {
            unknown.push(row);
        } else if of_them == Some(Some(false)) {
            offline.push(row);
        } else if let Some(best) = best {
            buckets.entry(best.id).or_default().push(row);
        } else {
            plain.push(row);
        }
    }
    let sort = |mut rows: Vec<MemberRow>| {
        rows.sort_by(|a, b| by_name(&a.name, &b.name));
        rows
    };
    let mut groups: Vec<MemberGroup> = hoisted
        .iter()
        .filter_map(|r| {
            buckets.remove(&r.id).map(|rows| MemberGroup {
                kind: GroupKind::Role,
                role: Some((*r).clone()),
                members: sort(rows),
            })
        })
        .collect();
    groups.push(MemberGroup {
        kind: GroupKind::Online,
        role: None,
        members: sort(plain),
    });
    groups.push(MemberGroup {
        kind: GroupKind::Bots,
        role: None,
        members: sort(bots),
    });
    if online.is_some() {
        groups.push(MemberGroup {
            kind: GroupKind::Offline,
            role: None,
            members: sort(offline),
        });
        groups.push(MemberGroup {
            kind: GroupKind::Unknown,
            role: None,
            members: sort(unknown),
        });
    }
    groups
}

/// members-model.ts `MenuAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Message,
    Compare,
    Roles,
    Warn,
    Timeout,
    Kick,
    Ban,
    /// Block this person on this device ([`crate::features::blocks`]): never on oneself, never on a blocked person.
    Block,
    /// Lift the block: offered only on a blocked person.
    Unblock,
    /// Server mute, server unmute, server deafen and server undeafen (batch 4, Task 14): [`voice_actions`].
    ServerMute,
    ServerUnmute,
    ServerDeafen,
    ServerUndeafen,
}

/// Whether the caller's resolved bits in `channel` ([`viewer_channel_bits`]: the channel's overwrites applied, the owner
/// and an administrator holding everything) hold `bit`. Bits that are not read yet hold nothing, and neither does a
/// channel the caller cannot view.
fn holds_in(state: &AppState, channel: ChannelId, bit: u32) -> bool {
    viewer_channel_bits(state, channel).is_some_and(|bits| bits & u64::from(bit) != 0)
}

/// Whether the caller holds `mute_members` over `target` now, as the instance decides a server mute, a server deafen and
/// their undo (internal/api/voicemod.go `voiceModerationPut`). The mute follows the member into every channel, so only
/// the server-wide permission (`access.mute_members`) gives it: a channel's allow gives nothing. A channel can only take
/// it away, while the target is in the call of a voice channel the caller can view whose resolved bits
/// ([`viewer_channel_bits`]) leave the caller no `mute_members`. A channel the caller cannot view never decides, here
/// or on the instance. Bits that are not read yet offer nothing.
pub fn holds_mute_over(state: &AppState, community: CommunityId, target: UserId) -> bool {
    let wide = state
        .roles
        .access
        .get(&community)
        .is_some_and(|a| a.loaded && a.mute_members);
    let view = u64::from(perm::VIEW_CHANNEL);
    let mute = u64::from(perm::MUTE_MEMBERS);
    wide && !state.voice.calls.iter().any(|(channel, call)| {
        call.participants.iter().any(|p| p.user_id == target)
            && state
                .channel(*channel)
                .is_some_and(|c| c.community_id == community && c.kind == 1)
            && viewer_channel_bits(state, *channel)
                .is_none_or(|bits| bits & view != 0 && bits & mute == 0)
    })
}

/// Whether the caller holds `move_members` in `channel`, from their resolved bits there: what the instance asks in the
/// channel a move or a disconnect starts in, and again in a move's destination (internal/api/voicemod.go
/// `voiceModChannel`).
pub fn holds_move_in(state: &AppState, channel: ChannelId) -> bool {
    holds_in(state, channel, perm::MOVE_MEMBERS)
}

/// The voice moderation actions a caller may take on `member`, given the target's current `moderated` bits
/// ([`crate::state::voice::moderation`]): Server mute or its undo, Server deafen or its undo, each only with `mute`
/// (`mute_members` where the instance decides it: [`holds_mute_over`]) and a target ranking below the caller (never the
/// owner or oneself). Advisory: the instance decides.
pub fn voice_actions(
    member: &Member,
    access: Option<&CommunityAccess>,
    me: UserId,
    owner: UserId,
    roles: &[RoleSummary],
    moderated: u8,
    mute: bool,
) -> Vec<MenuAction> {
    use crate::state::voice::moderation::{DEAFENED, MUTED};
    let Some(access) = access.filter(|a| a.loaded && mute) else {
        return Vec::new();
    };
    if !rank::can_moderate(
        me.0,
        member.user_id.0,
        owner.0,
        access.top,
        rank::top_of(&member.role_ids, roles),
    ) {
        return Vec::new();
    }
    vec![
        if moderated & MUTED != 0 {
            MenuAction::ServerUnmute
        } else {
            MenuAction::ServerMute
        },
        if moderated & DEAFENED != 0 {
            MenuAction::ServerUndeafen
        } else {
            MenuAction::ServerDeafen
        },
    ]
}

/// Whether a caller may move or disconnect `member` from the voice channel they are in: `moves` (`move_members` in that
/// channel, [`holds_move_in`]) and rank. A move needs `move_members` in its destination as well, so the caller offers
/// only the rooms where [`holds_move_in`] holds. A managed Bot is not movable (R21: the instance answers 409
/// `E_BOT_NOT_MOVABLE`); the caller offers Disconnect for it all the same.
pub fn may_move(
    member: &Member,
    access: Option<&CommunityAccess>,
    me: UserId,
    owner: UserId,
    roles: &[RoleSummary],
    moves: bool,
) -> bool {
    let Some(a) = access.filter(|a| a.loaded && moves) else {
        return false;
    };
    rank::can_moderate(
        me.0,
        member.user_id.0,
        owner.0,
        a.top,
        rank::top_of(&member.role_ids, roles),
    )
}

/// The block action offered on `target` (the profile card, the member menu and the voice person menu share it): Block on
/// anyone this account has not blocked, Unblock on anyone it has, nothing on oneself. It does not depend on any
/// permission, and it acts at once (reversible).
pub fn block_action(state: &crate::state::AppState, target: UserId) -> Option<MenuAction> {
    if state.account.user_id == Some(target) {
        return None;
    }
    Some(if crate::features::blocks::is_blocked(state, target) {
        MenuAction::Unblock
    } else {
        MenuAction::Block
    })
}

/// members-model.ts `menuFor`: message and compare (never on oneself), roles with manage_roles, and warn, timeout, kick
/// and ban only when the loaded access allows it and the target ranks below the caller (never the owner or oneself).
/// With no access loaded nothing gated is offered. `mute` is [`voice_actions`]'s, for the undo of a server mute or
/// deafen. Advisory only: the instance decides again.
pub fn menu_for(
    member: &Member,
    access: Option<&CommunityAccess>,
    me: UserId,
    owner: UserId,
    roles: &[RoleSummary],
    moderated: u8,
    mute: bool,
) -> Vec<MenuAction> {
    let mut out = Vec::new();
    if member.user_id != me {
        out.extend([MenuAction::Message, MenuAction::Compare]);
    }
    let Some(access) = access.filter(|a| a.loaded) else {
        return out;
    };
    if access.manage_roles {
        out.push(MenuAction::Roles);
    }
    let may = rank::can_moderate(
        me.0,
        member.user_id.0,
        owner.0,
        access.top,
        rank::top_of(&member.role_ids, roles),
    );
    if may && access.moderate_members {
        out.extend([MenuAction::Warn, MenuAction::Timeout]);
    }
    if may && access.kick_members {
        out.push(MenuAction::Kick);
    }
    if may && access.ban_members {
        out.push(MenuAction::Ban);
    }
    // The undo of a server mute or deafen: offered from the card even once the target left voice (the offer to start
    // one is the voice person menu's, [`voice_actions`]).
    out.extend(
        voice_actions(member, Some(access), me, owner, roles, moderated, mute)
            .into_iter()
            .filter(|a| matches!(a, MenuAction::ServerUnmute | MenuAction::ServerUndeafen)),
    );
    out
}

/// member-card.ts `MemberCardData`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberCard {
    pub user_id: UserId,
    pub name: String,
    pub username: String,
    pub status: String,
    pub bio: String,
    pub is_owner: bool,
    pub is_you: bool,
    pub is_bot: bool,
    /// The member's roles (never @everyone), highest first: `(name, colour)`, colour 0 for none.
    pub roles: Vec<(String, u32)>,
    pub actions: Vec<MenuAction>,
}

/// member-card.ts `memberCardData`. `mute` is [`menu_for`]'s.
pub fn member_card(
    member: &Member,
    access: Option<&CommunityAccess>,
    me: UserId,
    owner: UserId,
    roles: &[RoleSummary],
    moderated: u8,
    mute: bool,
) -> MemberCard {
    let mut held: Vec<&RoleSummary> = roles
        .iter()
        .filter(|r| r.position != 0 && member.role_ids.contains(&r.id))
        .collect();
    held.sort_by_key(|r| std::cmp::Reverse(r.position));
    MemberCard {
        user_id: member.user_id,
        name: member_name(member).to_owned(),
        username: member.username.clone(),
        status: member.status_msg.clone(),
        bio: member.bio.clone(),
        is_owner: member.user_id == owner,
        is_you: member.user_id == me,
        is_bot: member.kind == 1,
        roles: held.iter().map(|r| (r.name.clone(), r.color)).collect(),
        actions: menu_for(member, access, me, owner, roles, moderated, mute),
    }
}

/// role-palette.ts `SIGNAL`: the role editor's six swatches and the name key of each (`roles.color.<key>`).
pub const SIGNAL_SWATCHES: [(u32, &str); 6] = [
    (0xE9_B6EC, "pink"),
    (0x5A_A8E6, "blue"),
    (0xFF_D16A, "amber"),
    (0x7C_FF8E, "green"),
    (0xFF_8A65, "orange"),
    (0xB0_BEC5, "grey"),
];

/// role-palette.ts `signalPalette`: the six swatches, plus the role's own colour as a seventh (`custom`) when it is set
/// and not among them.
pub fn signal_palette(current: u32) -> Vec<(u32, &'static str)> {
    let mut out = SIGNAL_SWATCHES.to_vec();
    if current != 0 && !SIGNAL_SWATCHES.iter().any(|(v, _)| *v == current) {
        out.push((current, "custom"));
    }
    out
}

#[cfg(test)]
mod block_tests {
    use super::{MenuAction, block_action};
    use crate::state::{AppState, UserId};

    /// Block is offered on anyone but oneself, Unblock replaces it on a blocked person, and nothing depends on a permission.
    #[test]
    fn block_follows_the_list_and_never_offers_oneself() {
        let (me, them) = (UserId([1; 16]), UserId([2; 16]));
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        assert_eq!(block_action(&s, me), None);
        assert_eq!(block_action(&s, them), Some(MenuAction::Block));
        s.blocked.insert(them);
        assert_eq!(block_action(&s, them), Some(MenuAction::Unblock));
        assert_eq!(block_action(&s, me), None);
    }
}
