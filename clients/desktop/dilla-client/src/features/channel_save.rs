//! The Save of a channel (docs/superpowers/specs/2026-12-06-channel-access-picker-design.md): it makes the requests of
//! [`save_plan`] in their order, and says what is so when it stops.

use std::sync::Arc;

use crate::client::Inner;
use crate::features::channel_access::{
    ChannelDraft, ChannelFields, ChipTarget, Held, OverwriteWrite, Request, apply, changes,
    chip_of, masks_of, own, plan_without_entries, same_entries, save_plan,
};
use crate::features::members::reload_members;
use crate::features::server_admin::{
    AdminError, Parent, PermContext, Reply, ServerAdmin, is_private, read_access_with, request_path,
};
use crate::state::channels::decode_channels;
use crate::state::server_admin::{Access, AdminRole, Overwrite};
use crate::state::{Channel, ChannelId, CommunityId, Member, UserId};
use crate::sync::requests::UNSENT_DEADLINE;
use crate::sync::value::{Rows, at_least, bin16};

/// What a Save writes and names by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The name, the topic, the category and the slow mode.
    Fields,
    History,
    Bot,
    Access(ChipTarget),
}

/// What a Save of a channel did, part by part.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChannelSaved {
    /// As the draft has them now.
    pub saved: Vec<Part>,
    /// Not, or not yet all, written: saving again tries these.
    pub left: Vec<Part>,
    /// The part whose answer was lost, when the channel could not be read again either.
    pub unknown: Option<Part>,
    /// No longer in the server, so nothing was saved for them.
    pub gone: Vec<UserId>,
    /// What stopped it, and at which part.
    pub stopped: Option<(Part, AdminError)>,
    /// The channel's entries as the draft saw them, with what was saved of it since: what its next Save starts from. `None`
    /// where the Save changed none, or sent nothing.
    pub entries: Option<Vec<Overwrite>>,
    /// The channel's entries, read after the Save, are not as it left them: somebody else changed them meanwhile. Not said where
    /// `stopped` says it (`E_ENTRIES_CHANGED`).
    pub changed: bool,
    /// Whether everybody can see the channel after a stop or a change, as read then; `None` where it could not be read.
    pub open: Option<bool>,
}

/// How one request ended.
#[derive(Clone, Debug)]
enum End {
    Saved,
    Gone(UserId),
    Unknown(AdminError),
    Stopped(AdminError),
}

fn part_of(request: &Request, everyone: [u8; 16]) -> Part {
    match request {
        Request::Entry(w) => Part::Access(chip_of((w.kind, w.target), everyone)),
        Request::Fields => Part::Fields,
        Request::History => Part::History,
        Request::Bot => Part::Bot,
    }
}

impl ChannelSaved {
    /// Reads how the requests of `plan` ended, one each until the one that stopped it.
    fn of(plan: &[Request], ends: Vec<End>, everyone: [u8; 16]) -> Self {
        let mut out = Self::default();
        let mut ends = ends.into_iter();
        for request in plan {
            let part = part_of(request, everyone);
            let list = match ends.next() {
                Some(End::Saved) => &mut out.saved,
                Some(End::Gone(user)) => {
                    if !out.gone.contains(&user) {
                        out.gone.push(user);
                    }
                    continue;
                }
                Some(End::Unknown(e)) => {
                    out.unknown = Some(part);
                    out.stopped = Some((part, e));
                    continue;
                }
                Some(End::Stopped(e)) => {
                    out.stopped = Some((part, e));
                    &mut out.left
                }
                None => &mut out.left,
            };
            if !list.contains(&part) {
                list.push(part);
            }
        }
        // A part of two requests is what its worse one says.
        out.left.retain(|p| Some(*p) != out.unknown);
        out.saved.retain(|p| {
            !out.left.contains(p)
                && Some(*p) != out.unknown
                && !matches!(p, Part::Access(ChipTarget::Member(u)) if out.gone.contains(u))
        });
        out
    }
}

/// The access, the overwrites (`None` where they could not be read) and the roles of the server.
type Permissions = (Access, Option<Vec<Overwrite>>, Vec<AdminRole>);

/// The instance, as a Save asks it.
trait Host {
    fn permissions(&self) -> impl Future<Output = Result<Permissions, AdminError>> + Send;
    /// Everybody in the server, read now.
    fn members(&self) -> impl Future<Output = Option<Vec<Member>>> + Send;
    /// `over` is what an entry is written over: the masks (allow, deny) that this Save knows to be there.
    fn send(
        &self,
        request: &Request,
        over: (u32, u32),
    ) -> impl Future<Output = Result<(), AdminError>> + Send;
    /// Whether the channel is as `request` makes it; `None` where that could not be read.
    fn is_so(&self, request: &Request) -> impl Future<Output = Option<bool>> + Send;
    /// The channel's entries as they are now; `None` where they could not be read.
    fn rows(&self) -> impl Future<Output = Option<Vec<Overwrite>>> + Send;
    /// Whether this account's channels still have it.
    fn is_here(&self) -> impl Future<Output = Option<bool>> + Send;
}

/// Whether `now` is `mine`, the entries as this Save left them. Whoever is `gone` does not count: what let them in goes with
/// them.
fn as_left(now: &[Overwrite], mine: &[Overwrite], gone: &[UserId]) -> bool {
    let here = |rows: &[Overwrite]| -> Vec<Overwrite> {
        let left = |o: &&Overwrite| o.kind == 0 || !gone.contains(&UserId(o.target));
        rows.iter().filter(left).copied().collect()
    };
    same_entries(&here(now), &here(mine))
}

/// Makes the requests of `plan` one after another. The first that is not done stops it; the order keeps that state safe.
///
/// Somebody who is no longer in the server does not stop it: nothing is owed to them, and the channel must not stay open for
/// their sake. A lost answer (`E_OUTCOME_UNKNOWN`: the instance may have done it) is never told as "not saved" unread.
async fn make(
    host: &(impl Host + Sync),
    plan: &[Request],
    everyone: [u8; 16],
    (channel, seen): (ChannelId, &[Overwrite]),
) -> ChannelSaved {
    let mut entries = seen.to_vec();
    let mut ends = Vec::new();
    let mut gone = Vec::new();
    for request in plan {
        let over = match request {
            Request::Entry(w) => masks_of(&entries, (w.kind, w.target)),
            _ => (0, 0),
        };
        let end = match host.send(request, over).await {
            Ok(()) => End::Saved,
            Err(e) if e.code == "E_OUTCOME_UNKNOWN" || e.status_is(503) => {
                match host.is_so(request).await {
                    Some(true) => End::Saved,
                    // A 503 is also what a request that was written again meets while the first one still runs.
                    Some(false) if !e.status_is(503) => {
                        End::Stopped(AdminError::local("E_NETWORK"))
                    }
                    _ => End::Unknown(e),
                }
            }
            // The instance says 404 of a channel, a role and a person alike.
            Err(e) if e.status_is(404) => {
                match (host.is_here().await, part_of(request, everyone)) {
                    (Some(true), Part::Access(ChipTarget::Member(user))) => End::Gone(user),
                    (Some(true), _) => End::Stopped(AdminError::local("E_NOT_FOUND")),
                    (Some(false), _) => End::Stopped(e),
                    (None, _) => End::Stopped(AdminError::local("E_NETWORK")),
                }
            }
            // Somebody else wrote this entry since the comparison. Only where all entries are as this Save leaves them does it
            // go on: the order of the rest was worked out from the old ones.
            Err(e) if e.status_is(409) && matches!(request, Request::Entry(_)) => {
                let mut mine = entries.clone();
                if let Request::Entry(w) = request {
                    apply(&mut mine, channel, w);
                }
                let changed = AdminError {
                    code: "E_ENTRIES_CHANGED".to_owned(),
                    ..e
                };
                match host.rows().await {
                    Some(now) if as_left(&now, &mine, &gone) => End::Saved,
                    Some(_) => End::Stopped(changed),
                    None => End::Unknown(changed),
                }
            }
            // The self-lockout rule (`keepsView`) is the one 400 that an entry of the plan can meet.
            Err(e) if e.status_is(400) && matches!(request, Request::Entry(_)) => {
                End::Stopped(AdminError {
                    code: "E_WOULD_HIDE".to_owned(),
                    ..e
                })
            }
            Err(e) => End::Stopped(e),
        };
        if let (Request::Entry(w), End::Saved) = (request, &end) {
            apply(&mut entries, channel, w);
        }
        if let End::Gone(user) = end {
            gone.push(user);
        }
        let stop = matches!(end, End::Unknown(_) | End::Stopped(_));
        ends.push(end);
        if stop {
            break;
        }
    }
    let entries = plan
        .iter()
        .any(|r| matches!(r, Request::Entry(_)))
        .then_some(entries);
    ChannelSaved {
        entries,
        ..ChannelSaved::of(plan, ends, everyone)
    }
}

/// `saved` with the entries as they are read now. Whoever is in the server no more does not count, also when nothing that
/// this Save wrote met it: what let them in went with them, and nobody changed the permissions.
async fn look_after(
    host: &(impl Host + Sync),
    saved: ChannelSaved,
    at: (ChannelId, [u8; 16]),
) -> ChannelSaved {
    let now = host.rows().await;
    let told = saved.clone().compared(now.clone(), at);
    if !told.changed {
        return told;
    }
    let Some(members) = host.members().await else {
        return told;
    };
    let mine = saved.entries.iter().flatten();
    let left = mine
        .filter(|o| o.kind == 1 && !members.iter().any(|m| m.user_id.0 == o.target))
        .map(|o| UserId(o.target));
    let mut without = saved.clone();
    without.gone.extend(left);
    ChannelSaved {
        gone: saved.gone,
        ..without.compared(now, at)
    }
}

impl ChannelSaved {
    /// With the entries as they are read after the Save. An instance that does not compare them before a write (before
    /// `?expect=`) lets one undo another without a word, and so does any where two write different entries: it is told here.
    fn compared(
        mut self,
        now: Option<Vec<Overwrite>>,
        (channel, everyone): (ChannelId, [u8; 16]),
    ) -> Self {
        let Some(now) = now else {
            return self;
        };
        let told = self.stopped.as_ref().is_some_and(|(_, e)| {
            // Of a channel that is gone nothing is read.
            e.code == "E_ENTRIES_CHANGED" || e.status_is(404)
        });
        self.changed = !told
            && self.unknown.is_none()
            && self
                .entries
                .as_ref()
                .is_some_and(|mine| !as_left(&now, mine, &self.gone));
        if self.stopped.is_some() || self.changed {
            self.open = Some(!is_private(&now, channel, everyone));
        }
        self
    }
}

/// The instance over this client's socket.
struct Live {
    admin: ServerAdmin,
    community: CommunityId,
    channel: ChannelId,
    draft: ChannelDraft,
}

/// `read`, given up after as long as a dialog waits for a socket that is not there.
async fn soon<T, E>(read: impl Future<Output = Result<T, E>>) -> Option<T> {
    let answer = tokio::time::timeout(UNSENT_DEADLINE, read).await;
    answer.ok().and_then(Result::ok)
}

impl Live {
    fn inner(&self) -> &Arc<Inner> {
        &self.admin.inner
    }

    async fn channels(&self) -> Option<Vec<Channel>> {
        let raw = soon(self.inner().api().list_channels(&self.community.0)).await?;
        decode_channels(self.community, &raw).ok()
    }

    /// Whether the channel is marked as a Bot channel.
    async fn marked(&self) -> Option<bool> {
        let path = format!("/v1/communities/{}/bot/channels", self.community.hex());
        let raw = soon(request_path(self.inner(), "GET", path, None)).await?;
        let rows = Rows::of(&raw).ok()?;
        let ids: Result<Vec<_>, _> = rows
            .iter()
            .map(|row| at_least(row, 1).and_then(|a| bin16(&a[0])))
            .collect();
        Some(ids.ok()?.contains(&self.channel.0))
    }
}

/// Whether `c` says what `fields` make it say.
fn says(c: &Channel, fields: &ChannelFields) -> bool {
    fields.name.as_ref().is_none_or(|n| c.name == n.trim())
        && fields.topic.as_ref().is_none_or(|t| c.topic == *t)
        && fields.slowmode.is_none_or(|s| c.slowmode == s)
        && match fields.parent {
            Parent::Keep => true,
            Parent::Top => c.parent_id.is_none(),
            Parent::Category(p) => c.parent_id == Some(p),
        }
}

impl Host for Live {
    async fn permissions(&self) -> Result<Permissions, AdminError> {
        read_access_with(self.inner(), self.community).await
    }

    async fn members(&self) -> Option<Vec<Member>> {
        soon(reload_members(self.inner(), self.community)).await
    }

    async fn send(&self, request: &Request, over: (u32, u32)) -> Result<(), AdminError> {
        let (admin, channel) = (&self.admin, self.channel);
        let nothing = || AdminError::local("E_BAD_INPUT");
        let reply = match request {
            Request::Entry(w) => admin.write_overwrite(self.community, channel, *w, Some(over)),
            Request::Fields => {
                let f = self.draft.fields.as_ref().ok_or_else(nothing)?;
                admin.update_channel(
                    channel,
                    f.name.as_deref(),
                    f.topic.as_deref(),
                    f.parent,
                    f.slowmode,
                )
            }
            Request::History => {
                admin.set_history_policy(channel, self.draft.history.ok_or_else(nothing)?.to)
            }
            Request::Bot => {
                let on = self.draft.bot.ok_or_else(nothing)?;
                admin.set_bot_channel(self.community, channel, on)
            }
        };
        reply.wait().await
    }

    async fn is_so(&self, request: &Request) -> Option<bool> {
        match request {
            Request::Entry(w) => {
                let rows = self.rows().await?;
                Some(masks_of(&rows, (w.kind, w.target)) == (w.allow, w.deny))
            }
            Request::Fields => {
                let channels = self.channels().await?;
                let c = channels.iter().find(|c| c.id == self.channel);
                Some(c.is_some_and(|c| self.draft.fields.as_ref().is_some_and(|f| says(c, f))))
            }
            Request::History => {
                let depth = soon(self.admin.load_history_policy(self.channel).wait()).await?;
                Some(self.draft.history.is_some_and(|h| h.to == depth))
            }
            Request::Bot => Some(Some(self.marked().await?) == self.draft.bot),
        }
    }

    async fn rows(&self) -> Option<Vec<Overwrite>> {
        let (_, rows, _) = soon(read_access_with(self.inner(), self.community)).await?;
        let mut rows = rows?;
        rows.retain(|o| o.channel == self.channel);
        Some(rows)
    }

    async fn is_here(&self) -> Option<bool> {
        Some(self.channels().await?.iter().any(|c| c.id == self.channel))
    }
}

/// Who saves, and whose server it is.
#[derive(Clone, Copy)]
struct Who {
    me: UserId,
    community_owner: UserId,
}

/// The requests of `draft`, over the access and the members as they are read now.
async fn plan(
    host: &(impl Host + Sync),
    who: Who,
    channel: ChannelId,
    draft: &ChannelDraft,
) -> Result<(Vec<Request>, [u8; 16]), AdminError> {
    let bad = || AdminError::local("E_BAD_INPUT");
    // The order of the writes hangs on who sees the channel now, so not the window's list, which may be older; and none read
    // is not nobody. Read first, as it takes the longest: nothing is waited for between the comparison and the first write.
    let members = host.members().await;
    let members = members.ok_or_else(|| AdminError::local("E_MEMBERS_UNREAD"))?;
    let (access, rows, roles) = host.permissions().await?;
    let rows = rows.ok_or_else(bad)?;
    let everyone = access.everyone.ok_or_else(bad)?;
    // What somebody else changes from here on, in an entry that this Save writes too, the instance notices (`make`); an
    // older one does not.
    let same = same_entries(&own(channel, &rows), &draft.seen);
    // A role that was deleted: its write would stop every Save half way.
    let role_gone = |w: &OverwriteWrite| w.kind == 0 && !roles.iter().any(|r| r.id == w.target);
    if !same
        || changes(channel, &rows, everyone, draft)
            .iter()
            .any(role_gone)
    {
        return Err(AdminError::local("E_ENTRIES_CHANGED"));
    }
    let ctx = PermContext {
        everyone,
        owner: access.owner,
        top: access.top,
        community_owner: who.community_owner,
        me: who.me,
        roles: &roles,
        members: &members,
    };
    let plan = save_plan(channel, &rows, draft, &ctx).map_err(|held| {
        AdminError::local(match held {
            Held::WouldHide => "E_WOULD_HIDE",
            Held::ShowsNew => "E_SHOWS_NEW",
        })
    })?;
    Ok((plan, everyone))
}

impl ServerAdmin {
    /// The Save of Edit channel: what the channel says, its history, its permissions (the picker's chips and Advanced
    /// permissions) and the Bot's mark, in the one order that is safe wherever it stops ([`save_plan`]). Reads the access, the
    /// members and the history depth again and refuses, before any write, overwrites or members it cannot read (`E_BAD_INPUT`,
    /// `E_MEMBERS_UNREAD`), entries that are not the ones the draft was made over (`E_ENTRIES_CHANGED`: laid over them, it
    /// would undo what somebody else did, and let people back in; the same for a role that is gone) and a draft that is held
    /// (`E_WOULD_HIDE`, `E_SHOWS_NEW`).
    ///
    /// The answer says what is saved and what is not; saving the same draft again writes only the rest.
    pub fn save_channel(&self, channel: ChannelId, mut draft: ChannelDraft) -> Reply<ChannelSaved> {
        let admin = self.clone();
        self.run(async move {
            let snapshot = admin.inner.snapshot();
            let Some(community) = snapshot.channel(channel).map(|c| c.community_id) else {
                return Err(AdminError::local("E_BAD_INPUT"));
            };
            if let Some(history) = &mut draft.history {
                history.now = admin.load_history_policy(channel).wait().await?;
            }
            let live = Live {
                admin,
                community,
                channel,
                draft,
            };
            let (plan, everyone) = if live.draft.sets_permissions() {
                let owner = snapshot.communities.iter().find(|c| c.id == community);
                let bad = || AdminError::local("E_BAD_INPUT");
                let who = Who {
                    me: snapshot.account.user_id.ok_or_else(bad)?,
                    community_owner: owner.ok_or_else(bad)?.owner,
                };
                plan(&live, who, channel, &live.draft).await?
            } else {
                (plan_without_entries(&live.draft), [0; 16])
            };
            let mut saved = make(&live, &plan, everyone, (channel, &live.draft.seen)).await;
            if live.draft.sets_permissions() {
                // Also what the settings show from here on.
                saved = look_after(&live, saved, (channel, everyone)).await;
            }
            Ok(saved)
        })
    }

    /// Feature `testing`: whether the instance has each of `requests` of `draft`, as a Save looks it up after a lost answer.
    #[cfg(feature = "testing")]
    pub fn has(
        &self,
        channel: ChannelId,
        draft: ChannelDraft,
        requests: Vec<Request>,
    ) -> Reply<Vec<Option<bool>>> {
        let admin = self.clone();
        self.run(async move {
            let community = admin
                .inner
                .snapshot()
                .channel(channel)
                .map(|c| c.community_id);
            let live = Live {
                community: community.ok_or_else(|| AdminError::local("E_BAD_INPUT"))?,
                admin,
                channel,
                draft,
            };
            let mut out = vec![live.is_here().await];
            for request in &requests {
                out.push(live.is_so(request).await);
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;
    use crate::features::channel_access::AccessDraft;
    use crate::features::server_admin::perm;

    const EVERYONE: [u8; 16] = [7; 16];
    const CREW: ChipTarget = ChipTarget::Role([8; 16]);
    const KIM: UserId = UserId([3; 16]);
    const VIEW: u32 = perm::VIEW_CHANNEL;

    fn entry(kind: u8, target: [u8; 16], allow: u32, deny: u32) -> Request {
        Request::Entry(OverwriteWrite {
            kind,
            target,
            allow,
            deny,
        })
    }

    /// Crew loses one right and gets another, in a channel that becomes private with Kim let in.
    fn requests() -> [Request; 5] {
        [
            entry(0, EVERYONE, 0, VIEW),
            entry(0, [8; 16], 0, 0),
            Request::Fields,
            entry(1, KIM.0, VIEW, 0),
            entry(0, [8; 16], VIEW, 0),
        ]
    }

    fn refusal(status: u16, code: &str) -> AdminError {
        AdminError {
            status,
            code: code.into(),
        }
    }

    /// An instance that answers `refuse.1` to request `refuse.0`, and what a look at it then finds.
    struct Fake {
        refuse: (usize, AdminError),
        so: Option<bool>,
        here: Option<bool>,
        /// The entries as they are read after a request, if they can be.
        now: Option<Vec<Overwrite>>,
        sent: Mutex<Vec<Request>>,
        /// The channel's entries, and who is in the server, as they are read now.
        rows: Vec<Overwrite>,
        members: Option<Vec<Member>>,
        /// What each request was sent over.
        over: Mutex<Vec<(u32, u32)>>,
        /// The entries once the members were read: somebody else saves meanwhile.
        meanwhile: Mutex<Option<Vec<Overwrite>>>,
        members_read: AtomicBool,
    }

    impl Host for Fake {
        async fn permissions(&self) -> Result<Permissions, AdminError> {
            let role = |id, position| AdminRole {
                id,
                name: String::new(),
                position,
                allow: if position == 0 { VIEW } else { 0 },
                deny: 0,
            };
            let access = Access {
                everyone: Some(EVERYONE),
                owner: true,
                ..Access::default()
            };
            let roles = vec![role(EVERYONE, 0), role([8; 16], 1), role(HIGH, 2)];
            let read = self.members_read.load(Ordering::Relaxed);
            let later = self.meanwhile.lock().unwrap().clone().filter(|_| read);
            Ok((
                access,
                Some(later.unwrap_or_else(|| self.rows.clone())),
                roles,
            ))
        }
        async fn members(&self) -> Option<Vec<Member>> {
            self.members_read.store(true, Ordering::Relaxed);
            self.members.clone()
        }
        async fn send(&self, request: &Request, over: (u32, u32)) -> Result<(), AdminError> {
            self.over.lock().unwrap().push(over);
            let mut sent = self.sent.lock().unwrap();
            sent.push(*request);
            if sent.len() == self.refuse.0 + 1 {
                return Err(self.refuse.1.clone());
            }
            Ok(())
        }
        async fn is_so(&self, _: &Request) -> Option<bool> {
            self.so
        }
        async fn rows(&self) -> Option<Vec<Overwrite>> {
            self.now.clone()
        }
        async fn is_here(&self) -> Option<bool> {
            self.here
        }
    }

    const CH: ChannelId = ChannelId([1; 16]);
    const OWNER: UserId = UserId([2; 16]);
    const HIGH: [u8; 16] = [9; 16];

    /// An instance with these entries and members that does whatever it is asked.
    fn asked(rows: Vec<Overwrite>, members: Option<Vec<Member>>) -> Fake {
        Fake {
            refuse: (usize::MAX - 1, refusal(500, "E_INTERNAL")),
            so: None,
            here: None,
            now: None,
            sent: Mutex::default(),
            rows,
            members,
            over: Mutex::default(),
            meanwhile: Mutex::default(),
            members_read: AtomicBool::new(false),
        }
    }

    fn row(kind: u8, target: [u8; 16], allow: u32, deny: u32) -> Overwrite {
        Overwrite {
            channel: CH,
            kind,
            target,
            allow,
            deny,
        }
    }

    fn person(user_id: UserId, role_ids: &[[u8; 16]]) -> Member {
        Member {
            user_id,
            username: String::new(),
            display: String::new(),
            kind: 0,
            role_ids: role_ids.to_vec(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    /// The owner's plan of `draft`, or the code of why there is none.
    async fn planned(host: &Fake, draft: &ChannelDraft) -> Result<Vec<Request>, String> {
        let who = Who {
            me: OWNER,
            community_owner: OWNER,
        };
        let plan = plan(host, who, CH, draft).await;
        plan.map(|(plan, _)| plan).map_err(|e| e.code)
    }

    /// Crew is let into a private channel, high is an exception, and the channel gets a new name.
    fn crew_but_not_high() -> (Vec<Overwrite>, ChannelDraft) {
        let seen = vec![row(0, EVERYONE, 0, VIEW)];
        let draft = ChannelDraft {
            access: Some(AccessDraft {
                private: true,
                access: vec![CREW],
                except: vec![ChipTarget::Role(HIGH)],
            }),
            seen: seen.clone(),
            fields: Some(ChannelFields {
                name: Some("new".into()),
                topic: None,
                parent: Parent::Keep,
                slowmode: None,
            }),
            ..ChannelDraft::default()
        };
        (seen, draft)
    }

    /// Lo sees the channel and has crew, so crew's way in goes first; not once Kim has got crew and high, which the window
    /// does not know yet: the plan is made from the members as they are now, and Kim never sees the channel on the way.
    #[tokio::test]
    async fn a_save_goes_by_the_members_as_they_are_now() {
        let lo = UserId([4; 16]);
        let (mut seen, mut draft) = crew_but_not_high();
        seen.push(row(1, lo.0, VIEW, 0));
        draft.seen.clone_from(&seen);
        let access = draft.access.as_mut().unwrap();
        access.access.push(ChipTarget::Member(lo));
        let old = vec![person(OWNER, &[]), person(lo, &[[8; 16]])];
        let mut now = old.clone();
        now.push(person(KIM, &[[8; 16], HIGH]));
        let (crew, high) = (entry(0, [8; 16], VIEW, 0), entry(0, HIGH, 0, VIEW));
        for (members, right) in [
            (old, [crew, high, Request::Fields]),
            (now, [high, Request::Fields, crew]),
        ] {
            let host = asked(seen.clone(), Some(members));
            assert_eq!(planned(&host, &draft).await.unwrap(), right);
        }
    }

    /// Who would see the channel can't be told: nothing is sent, for the owner too.
    #[tokio::test]
    async fn members_that_cannot_be_read_save_nothing() {
        let (seen, draft) = crew_but_not_high();
        let refused = planned(&asked(seen, None), &draft).await;
        assert_eq!(refused, Err("E_MEMBERS_UNREAD".to_owned()));
    }

    /// Somebody else took Kim out, or changed a right, while the dialog was open.
    #[tokio::test]
    async fn entries_that_changed_since_the_draft_save_nothing() {
        let pat = ChipTarget::Member(UserId([4; 16]));
        let seen = vec![row(0, EVERYONE, 0, VIEW), row(1, KIM.0, VIEW, 0)];
        let draft = ChannelDraft {
            access: Some(AccessDraft {
                private: true,
                access: vec![ChipTarget::Member(KIM), pat],
                except: vec![],
            }),
            seen: seen.clone(),
            ..ChannelDraft::default()
        };
        let people = || Some(vec![person(OWNER, &[]), person(KIM, &[])]);
        let taken_out = vec![seen[0]];
        let changed = vec![seen[0], row(1, KIM.0, VIEW, perm::SEND_MESSAGES)];
        for now in [taken_out, changed] {
            let refused = planned(&asked(now, people()), &draft).await;
            assert_eq!(refused, Err("E_ENTRIES_CHANGED".to_owned()));
        }
        // The same entries in another order are the same.
        let now = vec![seen[1], seen[0]];
        assert_eq!(
            planned(&asked(now, people()), &draft).await.unwrap(),
            [entry(1, [4; 16], VIEW, 0)]
        );
    }

    /// Reading a long list of members takes a while. Who takes Kim out in that time is not undone.
    #[tokio::test]
    async fn the_entries_are_compared_last() {
        let kim = row(1, KIM.0, VIEW, 0);
        let (mut seen, mut draft) = crew_but_not_high();
        seen.push(kim);
        draft.seen.clone_from(&seen);
        draft.entries = vec![((1, KIM.0), (VIEW, perm::SEND_MESSAGES))];
        let host = asked(seen, Some(vec![person(OWNER, &[]), person(KIM, &[])]));
        *host.meanwhile.lock().unwrap() = Some(vec![row(0, EVERYONE, 0, VIEW)]);
        let changed = Err("E_ENTRIES_CHANGED".to_owned());
        assert_eq!(planned(&host, &draft).await, changed);
    }

    /// A role that was deleted since, with no entry here: its write would be refused in the middle of every Save.
    #[tokio::test]
    async fn a_role_that_is_gone_saves_nothing() {
        let (seen, mut draft) = crew_but_not_high();
        let access = draft.access.as_mut().unwrap();
        access.access.push(ChipTarget::Role([90; 16]));
        let refused = planned(&asked(seen, Some(vec![person(OWNER, &[])])), &draft).await;
        assert_eq!(refused, Err("E_ENTRIES_CHANGED".to_owned()));
    }

    /// After a stop the draft starts from what it saw and what was saved of it, so the next Save tries the rest, and still
    /// sees what somebody else changed.
    #[tokio::test]
    async fn a_save_after_a_stop_tries_the_rest() {
        let (seen, draft) = crew_but_not_high();
        let people = || Some(vec![person(OWNER, &[]), person(KIM, &[[8; 16]])]);
        let host = Fake {
            refuse: (1, refusal(403, "E_FORBIDDEN")),
            ..asked(seen, people())
        };
        let plan = planned(&host, &draft).await.unwrap();
        let saved = make(&host, &plan, EVERYONE, (CH, &draft.seen)).await;
        assert_eq!(saved.saved, [Part::Access(ChipTarget::Role(HIGH))]);
        let now = saved.entries.unwrap();
        assert_eq!(now, [row(0, EVERYONE, 0, VIEW), row(0, HIGH, 0, VIEW)]);
        let next = ChannelDraft {
            seen: now.clone(),
            ..draft.clone()
        };
        assert_eq!(
            planned(&asked(now.clone(), people()), &next).await.unwrap(),
            [Request::Fields, entry(0, [8; 16], VIEW, 0)]
        );
        // The draft as it was, or another entry since: neither is this channel.
        let changed = Err("E_ENTRIES_CHANGED".to_owned());
        assert_eq!(
            planned(&asked(now.clone(), people()), &draft).await,
            changed
        );
        let mut other = now;
        other.push(row(1, KIM.0, VIEW, 0));
        assert_eq!(planned(&asked(other, people()), &next).await, changed);
    }

    async fn run(
        at: usize,
        error: AdminError,
        so: Option<bool>,
        here: Option<bool>,
    ) -> ChannelSaved {
        let host = Fake {
            refuse: (at, error),
            so,
            here,
            ..asked(vec![], None)
        };
        let saved = make(&host, &requests(), EVERYONE, (CH, &[])).await;
        let sent = host.sent.lock().unwrap().len();
        let whole = saved.stopped.is_none();
        assert_eq!(sent, if whole { 5 } else { at + 1 }, "nothing after a stop");
        saved
    }

    const OPEN: Part = Part::Access(ChipTarget::Everyone);

    /// A refusal stops it, and an entry whose second write is missing is not saved.
    #[tokio::test]
    async fn a_stopped_save_says_what_is_saved_and_what_is_not() {
        let (crew, kim) = (Part::Access(CREW), Part::Access(ChipTarget::Member(KIM)));
        let no = refusal(403, "E_FORBIDDEN");
        let saved = run(4, no.clone(), None, None).await;
        assert_eq!(saved.saved, [OPEN, Part::Fields, kim]);
        assert_eq!(saved.left, [crew]);
        assert_eq!(saved.stopped, Some((crew, no)));
        // The self-lockout rule's 400 has words of its own; the fields' 400 is not that one.
        let bad = refusal(400, "E_INVALID_REQUEST");
        let saved = run(0, bad.clone(), None, None).await;
        assert_eq!(saved.saved, []);
        assert_eq!(saved.stopped.unwrap().1.code, "E_WOULD_HIDE");
        let saved = run(2, bad.clone(), None, None).await;
        assert_eq!(saved.stopped, Some((Part::Fields, bad)));
    }

    /// A lost answer: the instance has it, so the Save goes on; it has not, so it is not saved; or nobody can tell.
    #[tokio::test]
    async fn a_lost_answer_is_looked_up() {
        let lost = || refusal(0, "E_OUTCOME_UNKNOWN");
        for at in 0..5 {
            let saved = run(at, lost(), Some(true), None).await;
            assert_eq!((saved.stopped, saved.left), (None, vec![]), "{at}");

            let part = part_of(&requests()[at], EVERYONE);
            let saved = run(at, lost(), Some(false), None).await;
            assert!(
                saved.left.contains(&part) && saved.unknown.is_none(),
                "{at}"
            );
            assert_eq!(saved.stopped.unwrap().1.code, "E_NETWORK");

            let saved = run(at, lost(), None, None).await;
            assert_eq!(saved.unknown, Some(part));
            assert!(!saved.left.contains(&part), "never \"not saved\": {at}");
            assert!(!saved.saved.contains(&part), "{at}");
        }
    }

    /// Every entry is written over what this Save saw or wrote itself. An instance that does not look at it does as it is told.
    #[tokio::test]
    async fn an_entry_names_what_it_is_written_over() {
        let host = asked(vec![], None);
        let seen = [row(0, [8; 16], perm::SEND_MESSAGES, perm::SPEAK)];
        let saved = make(&host, &requests(), EVERYONE, (CH, &seen)).await;
        assert_eq!(saved.stopped, None);
        let over = host.over.lock().unwrap().clone();
        let crew = (perm::SEND_MESSAGES, perm::SPEAK);
        // Private, crew without its entry, the fields, Kim, crew again.
        assert_eq!(over, [(0, 0), crew, (0, 0), (0, 0), (0, 0)]);
    }

    /// [`requests`] over an instance where Kim's entry meets a conflict, with the entries as they are then.
    async fn conflict_at_kim(now: Option<Vec<Overwrite>>) -> ChannelSaved {
        let host = Fake {
            refuse: (3, refusal(409, "E_CONFLICT")),
            // The entry alone would do.
            so: Some(true),
            now,
            ..asked(vec![], None)
        };
        make(&host, &requests(), EVERYONE, (CH, &[])).await
    }

    /// Somebody else wrote the same entry between the comparison and this write: the Save stops and says so. It goes on only
    /// if all entries are as it leaves them. Here Kim is as wanted, and somebody else took an exception away.
    #[tokio::test]
    async fn a_conflict_is_somebody_elses_change() {
        let kim = Part::Access(ChipTarget::Member(KIM));
        let (private, let_in) = (row(0, EVERYONE, 0, VIEW), row(1, KIM.0, VIEW, 0));
        for now in [vec![private], vec![private, let_in, row(0, HIGH, VIEW, 0)]] {
            let saved = conflict_at_kim(Some(now)).await;
            assert_eq!(saved.saved, [OPEN, Part::Fields]);
            assert_eq!(saved.left, [kim, Part::Access(CREW)]);
            let (part, e) = saved.stopped.unwrap();
            assert_eq!((part, e.code.as_str()), (kim, "E_ENTRIES_CHANGED"));
            assert_eq!(saved.unknown, None, "it was not written");
        }
        let saved = conflict_at_kim(Some(vec![let_in, private])).await;
        assert_eq!((saved.stopped, saved.left), (None, vec![]));
    }

    /// Somebody else may have written just that, and nobody can tell: not "not saved".
    #[tokio::test]
    async fn a_conflict_that_cannot_be_looked_at_is_not_known() {
        let kim = Part::Access(ChipTarget::Member(KIM));
        let saved = conflict_at_kim(None).await;
        assert_eq!(saved.unknown, Some(kim));
        assert_eq!(saved.left, [Part::Access(CREW)]);
        assert_eq!(saved.stopped.unwrap().1.code, "E_ENTRIES_CHANGED");
    }

    /// An instance that does not compare lets one Save undo another. The look after every Save tells it.
    #[tokio::test]
    async fn a_change_that_no_answer_told_is_seen_after_the_save() {
        let (private, kim) = (row(0, EVERYONE, 0, VIEW), row(1, KIM.0, VIEW, 0));
        let crew = row(0, [8; 16], VIEW, 0);
        let done = async |refuse| {
            let host = Fake {
                refuse,
                here: Some(true),
                ..asked(vec![], None)
            };
            make(&host, &requests(), EVERYONE, (CH, &[])).await
        };
        let never = || (usize::MAX - 1, refusal(500, "E_INTERNAL"));
        let whole = done(never()).await;
        let seen = |now: &[Overwrite]| {
            let saved = whole.clone().compared(Some(now.to_vec()), (CH, EVERYONE));
            (saved.changed, saved.open)
        };
        assert_eq!(seen(&[crew, kim, private]), (false, None));
        assert_eq!(seen(&[crew, kim]), (true, Some(true)), "opened again");
        assert_eq!(seen(&[crew, private]), (true, Some(false)));
        assert!(!whole.clone().compared(None, (CH, EVERYONE)).changed);

        // Kim left during the Save, and what let Kim in went too.
        let gone = done((3, refusal(404, "E_NOT_FOUND"))).await;
        assert_eq!(gone.gone, [KIM]);
        let muted = row(1, KIM.0, 0, VIEW);
        for now in [vec![crew, private], vec![crew, private, muted]] {
            assert!(!gone.clone().compared(Some(now), (CH, EVERYONE)).changed);
        }

        // Stopped by something else: both are told. Not where the answer already says it, or nobody knows what was written.
        let forbidden = done((4, refusal(403, "E_FORBIDDEN"))).await;
        let after =
            |saved: ChannelSaved| saved.compared(Some(vec![private]), (CH, EVERYONE)).changed;
        assert!(after(forbidden));
        assert!(!after(conflict_at_kim(Some(vec![])).await));
        assert!(!after(conflict_at_kim(None).await));
    }

    /// Kim leaves after Kim's entry was written: nobody else changed anything.
    #[tokio::test]
    async fn somebody_who_left_during_the_save_changed_nothing() {
        let (private, crew) = (row(0, EVERYONE, 0, VIEW), row(0, [8; 16], VIEW, 0));
        for (members, now, changed) in [
            (Some(vec![person(OWNER, &[])]), vec![crew, private], false),
            (Some(vec![person(OWNER, &[])]), vec![private], true),
            (Some(vec![person(KIM, &[])]), vec![crew, private], true),
            (None, vec![crew, private], true),
        ] {
            let host = Fake {
                now: Some(now),
                ..asked(vec![], members)
            };
            let saved = make(&host, &requests(), EVERYONE, (CH, &[])).await;
            let saved = look_after(&host, saved, (CH, EVERYONE)).await;
            assert_eq!(saved.changed, changed);
            assert_eq!(saved.gone, []);
        }
    }

    /// A 503 after the request was written again: the first write may still run, so a look that does not find it proves
    /// nothing.
    #[tokio::test]
    async fn a_503_is_a_lost_answer_too() {
        let busy = || refusal(503, "E_UNAVAILABLE");
        let saved = run(0, busy(), Some(true), None).await;
        assert_eq!(saved.stopped, None);
        for so in [Some(false), None] {
            let saved = run(0, busy(), so, None).await;
            assert_eq!(saved.unknown, Some(OPEN));
            assert!(!saved.left.contains(&OPEN), "never \"not saved\"");
        }
    }

    /// A 404 for a person is one who left only while the channel is there.
    #[tokio::test]
    async fn a_404_is_the_channel_or_the_person() {
        let none = || refusal(404, "E_NOT_FOUND");
        let saved = run(3, none(), None, Some(true)).await;
        assert_eq!((saved.stopped, saved.gone), (None, vec![KIM]));
        assert_eq!(saved.saved, [OPEN, Part::Access(CREW), Part::Fields]);

        let saved = run(3, none(), None, Some(false)).await;
        assert_eq!(saved.gone, []);
        assert!(
            saved.stopped.unwrap().1.status_is(404),
            "the channel is gone"
        );
        // A role that is gone stops it, and the channel is not said to be gone.
        let saved = run(1, none(), None, Some(true)).await;
        assert!(!saved.stopped.unwrap().1.status_is(404));
        let saved = run(3, none(), None, None).await;
        assert_eq!(
            (saved.gone, saved.stopped.unwrap().1.code),
            (vec![], "E_NETWORK".into())
        );
    }
}
