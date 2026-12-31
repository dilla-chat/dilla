//! The channel access picker's model (docs/superpowers/specs/2026-12-06-channel-access-picker-design.md): a channel's
//! permission overwrites read as chips (who can see the channel, and the exceptions), and a draft of chips turned back
//! into the overwrite writes that make it so.
//!
//! Pure: no I/O. Counts come from the one resolver ([`resolve::channel`]), the lock from [`perm_entries`]'s rank rule,
//! privacy from [`privacy_plan`]. Only `view_channel` is ever touched; every other bit of an overwrite survives.

use std::fmt;

use crate::features::server_admin::{
    Parent, PermContext, is_private, perm, perm_entries, privacy_plan, resolve, shown_name,
};
use crate::state::server_admin::Overwrite;
use crate::state::{ChannelId, Member, UserId};

/// How many names a chip's hover lists before "and N more".
pub const HOVER_NAMES: usize = 10;

/// Who a chip is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChipTarget {
    Everyone,
    Role([u8; 16]),
    Member(UserId),
}

/// Never the id: only the kind of target.
impl fmt::Debug for ChipTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ChipTarget::Everyone => "Everyone",
            ChipTarget::Role(_) => "Role(..)",
            ChipTarget::Member(_) => "Member(..)",
        })
    }
}

/// Why one of a chip's members still can't see the channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hidden {
    /// The member's server-wide bits lack `view_channel`.
    ServerRole,
    /// A role overwrite of the channel takes it away again (a higher role's deny, or the chip's own exception).
    HigherRole,
    /// A member overwrite of the channel denies it.
    MemberDenied,
}

/// One chip of the access row or the Except row.
#[derive(Clone, PartialEq, Eq)]
pub struct AccessChip {
    pub target: ChipTarget,
    /// The role's or person's name; empty for Everyone (the screen says it in its own words).
    pub label: String,
    /// The chip's members who see the channel.
    pub sees: u32,
    /// The chip's members who don't, and why.
    pub cant_see: Vec<(UserId, Hidden)>,
    /// At or above this account's rank: shown without remove.
    pub locked: bool,
    /// [`crate::features::server_admin::PermEntry::left`]
    pub left: bool,
}

impl fmt::Debug for AccessChip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessChip")
            .field("target", &self.target)
            .field("label_len", &self.label.len())
            .field("sees", &self.sees)
            .field("cant_see", &self.cant_see.len())
            .field("locked", &self.locked)
            .field("left", &self.left)
            .finish()
    }
}

/// The muted chip that can't be removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    /// "Owner and admins · always".
    OwnerAndAdmins,
    /// The AFK channel's "Everyone · always": it accepts no overwrites.
    AfkEveryone,
}

/// The picker as the channel's overwrites have it now.
#[derive(Clone, PartialEq, Eq)]
pub struct AccessView {
    pub private: bool,
    pub fixed: Fixed,
    pub access: Vec<AccessChip>,
    pub except: Vec<AccessChip>,
    pub can_add: bool,
}

impl fmt::Debug for AccessView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessView")
            .field("private", &self.private)
            .field("fixed", &self.fixed)
            .field("access", &self.access.len())
            .field("except", &self.except.len())
            .field("can_add", &self.can_add)
            .finish()
    }
}

/// The chips as the manager left them, before Save. `private` decides `@everyone`; an [`ChipTarget::Everyone`] in
/// either row is the screen's own and the plan ignores it.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct AccessDraft {
    pub private: bool,
    pub access: Vec<ChipTarget>,
    pub except: Vec<ChipTarget>,
}

impl fmt::Debug for AccessDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessDraft")
            .field("private", &self.private)
            .field("access", &self.access.len())
            .field("except", &self.except.len())
            .finish()
    }
}

/// One overwrite to write: `kind` 0 a role, 1 a member; `allow` and `deny` both 0 deletes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct OverwriteWrite {
    pub kind: u8,
    pub target: [u8; 16],
    pub allow: u32,
    pub deny: u32,
}

impl fmt::Debug for OverwriteWrite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OverwriteWrite")
            .field("kind", &self.kind)
            .field("allow", &self.allow)
            .field("deny", &self.deny)
            .finish()
    }
}

const VIEW: u32 = perm::VIEW_CHANNEL;

/// `channel`'s own overwrites out of a community's.
pub fn own(channel: ChannelId, overwrites: &[Overwrite]) -> Vec<Overwrite> {
    overwrites
        .iter()
        .filter(|o| o.channel == channel)
        .copied()
        .collect()
}

/// The chip's members: everyone, a role's holders, or the one person.
fn admitted(target: ChipTarget, members: &[Member]) -> impl Iterator<Item = &Member> {
    members.iter().filter(move |m| match target {
        ChipTarget::Everyone => true,
        ChipTarget::Role(id) => m.role_ids.contains(&id),
        ChipTarget::Member(user) => m.user_id == user,
    })
}

/// The one resolver ([`resolve`]) over the context's roles.
struct Resolver<'a> {
    ctx: &'a PermContext<'a>,
    roles: Vec<resolve::Role>,
}

impl<'a> Resolver<'a> {
    fn new(ctx: &'a PermContext<'a>) -> Self {
        let roles = ctx
            .roles
            .iter()
            .map(|r| resolve::Role {
                id: r.id,
                position: r.position,
                allow: r.allow,
                deny: r.deny,
            })
            .collect();
        Resolver { ctx, roles }
    }

    fn input<'b>(&'b self, m: &'b Member) -> resolve::Input<'b> {
        resolve::Input {
            owner: self.ctx.community_owner.0,
            everyone: self.ctx.everyone,
            roles: &self.roles,
            held: &m.role_ids,
        }
    }

    fn community(&self, m: &Member) -> u32 {
        resolve::community(&self.input(m), m.user_id.0)
    }

    fn channel(&self, m: &Member, own: &[Overwrite]) -> u32 {
        resolve::channel(&self.input(m), own, m.user_id.0)
    }

    /// Why `m` can't see the channel: the server-wide bits first, then a member deny, else a role's overwrite.
    fn hidden(&self, m: &Member, own: &[Overwrite]) -> Hidden {
        if self.community(m) & VIEW == 0 {
            Hidden::ServerRole
        } else if own
            .iter()
            .any(|o| o.kind == 1 && o.target == m.user_id.0 && o.deny & VIEW != 0)
        {
            Hidden::MemberDenied
        } else {
            Hidden::HigherRole
        }
    }

    fn chip(
        &self,
        target: ChipTarget,
        label: String,
        (locked, left): (bool, bool),
        own: &[Overwrite],
    ) -> AccessChip {
        let mut sees = 0;
        let mut cant_see = Vec::new();
        for m in admitted(target, self.ctx.members) {
            if self.channel(m, own) & VIEW != 0 {
                sees += 1;
            } else {
                cant_see.push((m.user_id, self.hidden(m, own)));
            }
        }
        AccessChip {
            target,
            label,
            sees,
            cant_see,
            locked,
            left,
        }
    }
}

/// The `members` who resolve `view_channel` in `channel`, by the one resolver (the owner and admins always do). The
/// members list reads it so a private channel lists only who can see it.
pub fn viewers<'a>(
    ctx: &PermContext<'_>,
    members: &'a [Member],
    channel: ChannelId,
    overwrites: &[Overwrite],
) -> Vec<&'a Member> {
    let own = own(channel, overwrites);
    let resolver = Resolver::new(ctx);
    members
        .iter()
        .filter(|m| resolver.channel(m, &own) & VIEW != 0)
        .collect()
}

/// The picker for `channel` as `overwrites` (the community's or the channel's own) have it now. The access row is the
/// Everyone chip (public only), then every role or member overwrite allowing `view_channel`; the Except row is every one
/// denying it other than `@everyone`'s. Chips come in [`perm_entries`]'s order and take its lock (its `editable`); counts
/// and who can't see come from the resolver. The AFK channel accepts no overwrites: a fixed Everyone, nothing to add.
pub fn access_view(
    channel: ChannelId,
    overwrites: &[Overwrite],
    ctx: &PermContext<'_>,
    afk: bool,
) -> AccessView {
    if afk {
        return AccessView {
            private: false,
            fixed: Fixed::AfkEveryone,
            access: Vec::new(),
            except: Vec::new(),
            can_add: false,
        };
    }
    let own = own(channel, overwrites);
    let private = is_private(&own, channel, ctx.everyone);
    let resolver = Resolver::new(ctx);
    let mut access = Vec::new();
    let mut except = Vec::new();
    // `@everyone` is added so its rank rule applies even with no overwrite of its own.
    for e in perm_entries(&own, &[(0, ctx.everyone)], ctx) {
        let target = if e.is_everyone {
            ChipTarget::Everyone
        } else if e.kind == 0 {
            ChipTarget::Role(e.target)
        } else {
            ChipTarget::Member(UserId(e.target))
        };
        let row = if e.is_everyone {
            (!private).then_some(&mut access)
        } else if e.allow & VIEW != 0 {
            Some(&mut access)
        } else if e.deny & VIEW != 0 {
            Some(&mut except)
        } else {
            None
        };
        if let Some(row) = row {
            row.push(resolver.chip(target, e.name, (!e.editable, e.left), &own));
        }
    }
    AccessView {
        private,
        fixed: Fixed::OwnerAndAdmins,
        access,
        except,
        can_add: true,
    }
}

/// The draft a view starts from: its chips, unchanged.
pub fn draft_of(view: &AccessView) -> AccessDraft {
    AccessDraft {
        private: view.private,
        access: view.access.iter().map(|c| c.target).collect(),
        except: view.except.iter().map(|c| c.target).collect(),
    }
}

/// An entry of a channel's permissions: the kind of its target (0 a role, 1 a member) and the target.
pub type Entry = (u8, [u8; 16]);

/// What a channel says of itself, where a Save changes it: one request.
#[derive(Clone, PartialEq, Eq)]
pub struct ChannelFields {
    pub name: Option<String>,
    pub topic: Option<String>,
    pub parent: Parent,
    pub slowmode: Option<u32>,
}

impl ChannelFields {
    pub fn change_nothing(&self) -> bool {
        self.name.is_none()
            && self.topic.is_none()
            && self.parent == Parent::Keep
            && self.slowmode.is_none()
    }
}

/// Never the name or the topic.
impl fmt::Debug for ChannelFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChannelFields")
            .field("name", &self.name.is_some())
            .field("topic", &self.topic.is_some())
            .field("parent", &(self.parent != Parent::Keep))
            .field("slowmode", &self.slowmode)
            .finish()
    }
}

/// How far back somebody who joins can read, in days (0: nothing, -1: all).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HistoryChange {
    pub now: i64,
    pub to: i64,
}

impl HistoryChange {
    fn is_less(self) -> bool {
        let reach = |days: i64| if days < 0 { i64::MAX } else { days };
        reach(self.to) < reach(self.now)
    }
}

/// What a Save of Edit channel is to leave. All of it is one Save, so that its requests have one order ([`save_plan`]).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ChannelDraft {
    /// `None` while no chip changed: who sees the channel stays as it is.
    pub access: Option<AccessDraft>,
    /// The channel's entries as they were when the first of its permissions was changed. A Save over others is refused.
    pub seen: Vec<Overwrite>,
    /// The entries that changed, with the `(allow, deny)` each is to have. Their `view_channel` is not read: it is the
    /// chips' alone.
    pub entries: Vec<(Entry, (u32, u32))>,
    pub fields: Option<ChannelFields>,
    pub history: Option<HistoryChange>,
    /// The Bot channel mark.
    pub bot: Option<bool>,
}

impl ChannelDraft {
    /// Whether it changes an entry of the channel, for which the entries must be read.
    pub fn sets_permissions(&self) -> bool {
        self.access.is_some() || !self.entries.is_empty()
    }
}

impl fmt::Debug for ChannelDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChannelDraft")
            .field("access", &self.access)
            .field("seen", &self.seen.len())
            .field("entries", &self.entries.len())
            .field("fields", &self.fields)
            .field("history", &self.history)
            .field("bot", &self.bot)
            .finish()
    }
}

/// One request of a Save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    Entry(OverwriteWrite),
    Fields,
    History,
    Bot,
}

/// Why a draft is not saved at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// It would take the channel from this account.
    WouldHide,
    /// On the way this account would lose the channel, which the instance refuses: it will see it only through an entry of this
    /// same Save, and that entry can't go first, as it would show the channel to somebody who can't see it now.
    ShowsNew,
}

/// The entry a chip stands for.
pub fn entry_of(target: ChipTarget, everyone: [u8; 16]) -> Entry {
    match target {
        ChipTarget::Everyone => (0, everyone),
        ChipTarget::Role(id) => (0, id),
        ChipTarget::Member(user) => (1, user.0),
    }
}

/// The chip an entry stands for.
pub fn chip_of((kind, target): Entry, everyone: [u8; 16]) -> ChipTarget {
    match kind {
        0 if target == everyone => ChipTarget::Everyone,
        0 => ChipTarget::Role(target),
        _ => ChipTarget::Member(UserId(target)),
    }
}

pub(super) fn masks_of(rows: &[Overwrite], (kind, target): Entry) -> (u32, u32) {
    rows.iter()
        .find(|o| o.kind == kind && o.target == target)
        .map_or((0, 0), |o| (o.allow, o.deny))
}

/// `rows` after `write` landed (both masks 0 deletes).
pub(super) fn apply(rows: &mut Vec<Overwrite>, channel: ChannelId, write: &OverwriteWrite) {
    rows.retain(|o| (o.kind, o.target) != (write.kind, write.target));
    if (write.allow, write.deny) != (0, 0) {
        rows.push(Overwrite {
            channel,
            kind: write.kind,
            target: write.target,
            allow: write.allow,
            deny: write.deny,
        });
    }
}

/// The entries of `channel` that `draft` changes, each as it is to be: one an entry, `@everyone` first. An entry left with
/// no bits is deleted.
pub fn changes(
    channel: ChannelId,
    overwrites: &[Overwrite],
    everyone: [u8; 16],
    draft: &ChannelDraft,
) -> Vec<OverwriteWrite> {
    let own = own(channel, overwrites);
    let chips = draft
        .access
        .iter()
        .flat_map(|a| a.access.iter().chain(&a.except));
    let named = std::iter::once((0, everyone))
        .chain(own.iter().map(|o| (o.kind, o.target)))
        .chain(draft.entries.iter().map(|(entry, _)| *entry))
        .chain(chips.map(|chip| entry_of(*chip, everyone)));
    let mut entries: Vec<Entry> = Vec::new();
    for entry in named {
        if !entries.contains(&entry) {
            entries.push(entry);
        }
    }
    entries
        .into_iter()
        .filter_map(|entry| {
            let now = masks_of(&own, entry);
            let mut next = draft
                .entries
                .iter()
                .find(|(e, _)| *e == entry)
                .map_or(now, |(_, (allow, deny))| {
                    (allow & !VIEW | now.0 & VIEW, deny & !VIEW | now.1 & VIEW)
                });
            if let Some(access) = &draft.access {
                let chip = chip_of(entry, everyone);
                if chip == ChipTarget::Everyone {
                    next = privacy_plan(Some(next), access.private).unwrap_or(next);
                } else {
                    let allowed = access.access.contains(&chip);
                    let denied = !allowed && access.except.contains(&chip);
                    next = (
                        next.0 & !VIEW | if allowed { VIEW } else { 0 },
                        next.1 & !VIEW | if denied { VIEW } else { 0 },
                    );
                }
            }
            (next != now).then_some(OverwriteWrite {
                kind: entry.0,
                target: entry.1,
                allow: next.0,
                deny: next.1,
            })
        })
        .collect()
}

/// Whether `a` and `b` are the same entries, in whatever order they were read.
pub fn same_entries(a: &[Overwrite], b: &[Overwrite]) -> bool {
    a.len() == b.len() && a.iter().all(|o| b.contains(o))
}

/// What [`over_again`] could not keep of a draft, for the person to see before the next Save.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Whose change was left out for want of rights.
    pub rights: Vec<ChipTarget>,
    /// The roles that are gone and from which the draft, or the channel as it was seen, took a right away: whoever had one is
    /// no longer kept out by it.
    pub deleted: Vec<[u8; 16]>,
}

/// Counts only.
impl fmt::Debug for LeftOut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LeftOut")
            .field("rights", &self.rights.len())
            .field("deleted", &self.deleted.len())
            .finish()
    }
}

/// `draft` over the channel's entries as they are now: what it changed since it saw them it still changes, and all else is as
/// somebody else left it. What can't be set any more is left out: a role that is gone, a person who left (but to remove
/// them), whatever is out of this account's reach, and an entry with a right that this account does not hold: the instance
/// takes an entry whole, and would refuse it.
///
/// Also answers what a restriction may be lost with ([`LeftOut`]). Not a person who left: nobody is left to be kept out.
pub fn over_again(
    channel: ChannelId,
    overwrites: &[Overwrite],
    draft: &ChannelDraft,
    ctx: &PermContext<'_>,
) -> (ChannelDraft, LeftOut) {
    let now = own(channel, overwrites);
    let mut shown = own(channel, &draft.seen);
    for write in changes(channel, &draft.seen, ctx.everyone, draft) {
        apply(&mut shown, channel, &write);
    }
    let gone = |o: &&Overwrite| {
        o.kind == 0 && o.target != ctx.everyone && !ctx.roles.iter().any(|r| r.id == o.target)
    };
    let deleted = shown
        .iter()
        .filter(gone)
        .filter(|o| o.deny != 0)
        .map(|o| o.target)
        .collect();
    let mut left_out = Vec::new();
    let out_of_reach = |entry: Entry| {
        let here = entry.0 != 0 || ctx.roles.iter().any(|r| r.id == entry.1);
        here && perm_entries(&[], &[entry], ctx).iter().any(|e| !e.editable)
    };
    let place =
        |of: &AccessDraft, chip: &ChipTarget| (of.access.contains(chip), of.except.contains(chip));
    let can_set = |entry: Entry, removes: bool| {
        let here = entry.0 != 0 || ctx.roles.iter().any(|r| r.id == entry.1);
        let row = perm_entries(&[], &[entry], ctx);
        here && row.iter().all(|e| e.editable && (removes || !e.left))
    };
    let access = draft.access.as_ref().map(|mine| {
        let chips = |rows| draft_of(&access_view(channel, rows, ctx, false));
        let (before, mut next) = (chips(&draft.seen), chips(&now));
        let mut touched = [&mine.access, &mine.except, &before.access, &before.except]
            .into_iter()
            .flatten()
            .filter(|chip| place(mine, chip) != place(&before, chip))
            .fold(Vec::new(), |mut all, chip| {
                if !all.contains(chip) {
                    all.push(*chip);
                }
                all
            });
        left_out.extend(touched.iter().filter(|chip| {
            let entry = entry_of(**chip, ctx.everyone);
            **chip != ChipTarget::Everyone
                && out_of_reach(entry)
                && place(mine, chip) != place(&next, chip)
        }));
        touched.retain(|chip| {
            let removes = place(mine, chip) == (false, false);
            *chip == ChipTarget::Everyone || can_set(entry_of(*chip, ctx.everyone), removes)
        });
        for chip in touched {
            put_chip(&mut next, chip, place(mine, &chip));
        }
        if mine.private != before.private {
            next.private = mine.private;
        }
        next
    });
    let entries = draft
        .entries
        .iter()
        .filter_map(|(entry, (allow, deny))| {
            let (seen, now) = (masks_of(&draft.seen, *entry), masks_of(&now, *entry));
            // `view_channel` is the chips' alone.
            let mine = ((allow ^ seen.0) | (deny ^ seen.1)) & !VIEW;
            let next = (now.0 & !mine | allow & mine, now.1 & !mine | deny & mine);
            (next != now).then_some((*entry, next))
        })
        .collect::<Vec<_>>();
    left_out.extend(
        entries
            .iter()
            .filter(|(entry, _)| out_of_reach(*entry))
            .map(|(entry, _)| chip_of(*entry, ctx.everyone)),
    );
    let removed = |entry: &Entry| draft.entries.contains(&(*entry, (0, 0)));
    let entries = entries
        .into_iter()
        .filter(|(entry, _)| can_set(*entry, removed(entry)))
        .collect();
    let mut again = ChannelDraft {
        access,
        entries,
        seen: now,
        ..draft.clone()
    };
    for entry in beyond(channel, &again, ctx) {
        left_out.push(chip_of(entry, ctx.everyone));
        again.entries.retain(|(e, _)| *e != entry);
        if let Some(access) = &mut again.access {
            let as_is = draft_of(&access_view(channel, &again.seen, ctx, false));
            let chip = chip_of(entry, ctx.everyone);
            if chip == ChipTarget::Everyone {
                access.private = as_is.private;
            }
            put_chip(access, chip, place(&as_is, &chip));
        }
    }
    let mut named = Vec::new();
    left_out.retain(|chip| {
        let new = !named.contains(chip);
        named.push(*chip);
        new
    });
    let rights = left_out;
    (again, LeftOut { rights, deleted })
}

/// The entries that `draft` writes with a right in them that this account does not hold in the channel.
fn beyond(channel: ChannelId, draft: &ChannelDraft, ctx: &PermContext<'_>) -> Vec<Entry> {
    let Some(me) = ctx.members.iter().find(|m| m.user_id == ctx.me) else {
        return Vec::new();
    };
    let held = Resolver::new(ctx).channel(me, &draft.seen);
    if held & VIEW == 0 {
        // Shut out meanwhile: every write is refused, whatever is in it, so the draft stays as this person made it.
        return Vec::new();
    }
    // Of somebody who left only a removal is written, which names no right.
    let here =
        |w: &OverwriteWrite| w.kind == 0 || ctx.members.iter().any(|m| m.user_id.0 == w.target);
    changes(channel, &draft.seen, ctx.everyone, draft)
        .into_iter()
        .filter(|w| here(w) && (w.allow | w.deny) & !held != 0)
        .map(|w| (w.kind, w.target))
        .collect()
}

/// Puts `chip` where it is `(allowed, denied)`, in place of where it was.
fn put_chip(access: &mut AccessDraft, chip: ChipTarget, (allowed, denied): (bool, bool)) {
    access.access.retain(|c| *c != chip);
    access.except.retain(|c| *c != chip);
    match chip {
        ChipTarget::Everyone if allowed => access.access.insert(0, chip),
        ChipTarget::Everyone => {}
        _ if allowed => access.access.push(chip),
        _ if denied => access.except.push(chip),
        _ => {}
    }
}

/// `wanted` from `rows` on, in two halves: first every write that only takes away (`@everyone` first), then every one that
/// only gives (`@everyone` last). An entry that does both is written twice.
fn take_then_give(
    rows: &[Overwrite],
    wanted: &[OverwriteWrite],
) -> (Vec<OverwriteWrite>, Vec<OverwriteWrite>) {
    let mut taking = Vec::new();
    let mut giving = Vec::new();
    for w in wanted {
        let now = masks_of(rows, (w.kind, w.target));
        let less = OverwriteWrite {
            allow: now.0 & w.allow,
            deny: now.1 | w.deny,
            ..*w
        };
        if (less.allow, less.deny) != now {
            taking.push(less);
        }
        if less != *w {
            giving.push(*w);
        }
    }
    giving.reverse();
    (taking, giving)
}

/// The writes of the entries, by when they are made.
#[derive(Default)]
struct EntryWrites {
    /// The ways in that show the channel to nobody new.
    staying: Vec<OverwriteWrite>,
    taking: Vec<OverwriteWrite>,
    giving: Vec<OverwriteWrite>,
    /// The old ways in of people who stay, whose end shuts nobody out.
    leaving: Vec<OverwriteWrite>,
}

/// Sorts the writes that make `rows` into `wanted`.
///
/// The instance takes whoever can't see the channel out of its group and its call at once, and their devices must join again.
/// So an entry that is to show the channel shows it first, where somebody it is for sees the channel now and nobody new sees it
/// by that; and one that is to stop showing it stops last, where it keeps nobody in who is to go. Where neither can be, somebody
/// who stays is out in between: that nobody else sees the channel comes first.
///
/// Accepted: somebody who is given a role, or an entry, between the read of the members and the write is not known here.
fn entry_writes(
    channel: ChannelId,
    rows: &[Overwrite],
    wanted: &[OverwriteWrite],
    ctx: &PermContext<'_>,
) -> EntryWrites {
    let resolver = Resolver::new(ctx);
    let sees = |m: &Member, rows: &[Overwrite]| resolver.channel(m, rows) & VIEW != 0;
    // Whether somebody the entry is for sees the channel by `rows`: else it keeps nobody in. Never `@everyone`, which is also
    // whoever joins the server meanwhile.
    let keeps = |w: &OverwriteWrite, rows: &[Overwrite]| {
        let chip = chip_of((w.kind, w.target), ctx.everyone);
        chip != ChipTarget::Everyone && admitted(chip, ctx.members).any(|m| sees(m, rows))
    };
    let mut staying = Vec::new();
    let mut start = rows.to_vec();
    for w in wanted.iter().filter(|w| keeps(w, rows)) {
        let now = masks_of(rows, (w.kind, w.target));
        // Only what opens: an Allow it gets, a Deny it loses.
        let (allow, deny) = (now.0 | w.allow & VIEW, now.1 & (w.deny | !VIEW));
        let first = OverwriteWrite { allow, deny, ..*w };
        let mut then = start.clone();
        apply(&mut then, channel, &first);
        let shows_new = |m: &Member| sees(m, &then) && !sees(m, rows);
        if (allow, deny) != now && !ctx.members.iter().any(shows_new) {
            staying.push(first);
            start = then;
        }
    }

    let mut end = rows.to_vec();
    wanted.iter().for_each(|w| apply(&mut end, channel, w));
    let mut leaving = Vec::new();
    let mut until_then = wanted.to_vec();
    for w in until_then.iter_mut().filter(|w| keeps(w, &end)) {
        let shown = masks_of(&start, (w.kind, w.target)).0 & VIEW;
        let old = OverwriteWrite {
            allow: w.allow | shown,
            ..*w
        };
        let mut then = end.clone();
        apply(&mut then, channel, &old);
        let stays = |m: &Member| !sees(m, &then) || sees(m, &end);
        if old != *w && w.deny & VIEW == 0 && ctx.members.iter().all(stays) {
            leaving.push(std::mem::replace(w, old));
        }
    }
    let (taking, giving) = take_then_give(&start, &until_then);
    EntryWrites {
        staying,
        taking,
        giving,
        leaving,
    }
}

/// The order of every Save of a channel. Wherever it stops, the channel is as closed as before, or more, or as open as it is to
/// be; and what it says never reaches somebody whom the same Save shuts out:
///
/// 1. `view_channel` for people who see the channel now, so that "private" throws nobody out who stays;
/// 2. everything that closes: "private", a Deny, an Allow taken away, less history for people who join, the Bot's mark off;
/// 3. what the channel says: its name, topic, category and slow mode;
/// 4. everything that opens: more history, then new roles and people, then "public", then the Bot's mark on. An old way in
///    that shuts nobody out goes after them.
fn in_order(draft: &ChannelDraft, entries: EntryWrites) -> Vec<Request> {
    let less = draft.history.map(HistoryChange::is_less);
    let write = |writes: Vec<OverwriteWrite>| writes.into_iter().map(Request::Entry);
    let when = |now: bool, request| now.then_some(request);
    write(entries.staying)
        .chain(write(entries.taking))
        .chain(when(less == Some(true), Request::History))
        .chain(when(draft.bot == Some(false), Request::Bot))
        .chain(when(draft.fields.is_some(), Request::Fields))
        .chain(when(less == Some(false), Request::History))
        .chain(write(entries.giving))
        .chain(when(draft.bot == Some(true), Request::Bot))
        .chain(write(entries.leaving))
        .collect()
}

/// The requests that save a draft that changes no permission.
pub fn plan_without_entries(draft: &ChannelDraft) -> Vec<Request> {
    in_order(draft, EntryWrites::default())
}

/// The requests that make the channel, whose entries are among `overwrites`, into what `draft` says, in the order they are to
/// be made ([`in_order`]), or why nothing is sent.
///
/// The instance refuses any write that would hide the channel from its author (`keepsView`, internal/api/roles.go; never
/// for the owner or an administrator). A Save on whose way that would happen is held whole.
pub fn save_plan(
    channel: ChannelId,
    overwrites: &[Overwrite],
    draft: &ChannelDraft,
    ctx: &PermContext<'_>,
) -> Result<Vec<Request>, Held> {
    let mut rows = own(channel, overwrites);
    let wanted = changes(channel, &rows, ctx.everyone, draft);
    let plan = in_order(draft, entry_writes(channel, &rows, &wanted, ctx));
    if wanted.is_empty() || ctx.owner || ctx.me == ctx.community_owner {
        return Ok(plan);
    }
    // Missing from the members, it can't be told what this account would still see.
    let me = ctx.members.iter().find(|m| m.user_id == ctx.me);
    let me = me.ok_or(Held::WouldHide)?;
    let resolver = Resolver::new(ctx);
    if resolver.community(me) & perm::ADMINISTRATOR != 0 {
        return Ok(plan);
    }
    let mut hidden = false;
    for request in &plan {
        if let Request::Entry(w) = request {
            apply(&mut rows, channel, w);
            hidden |= resolver.channel(me, &rows) & VIEW == 0;
        }
    }
    if resolver.channel(me, &rows) & VIEW == 0 {
        Err(Held::WouldHide)
    } else if hidden {
        Err(Held::ShowsNew)
    } else {
        Ok(plan)
    }
}

/// A chip's hover: the names of its members who see the channel, sorted, at most [`HOVER_NAMES`], and how many more.
pub fn hover_names(chip: &AccessChip, members: &[Member]) -> (Vec<String>, usize) {
    let mut names: Vec<String> = admitted(chip.target, members)
        .filter(|m| !chip.cant_see.iter().any(|(user, _)| *user == m.user_id))
        .map(shown_name)
        .collect();
    names.sort_by_cached_key(|n| n.to_lowercase());
    let rest = names.len().saturating_sub(HOVER_NAMES);
    names.truncate(HOVER_NAMES);
    (names, rest)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::server_admin::AdminRole;

    const V: u32 = perm::VIEW_CHANNEL;
    const EVERYONE: [u8; 16] = [7; 16];
    const MUTED: [u8; 16] = [10; 16];
    const CREW: [u8; 16] = [8; 16];
    const MODS: [u8; 16] = [9; 16];
    const HIGH: [u8; 16] = [11; 16];
    const ADMINS: [u8; 16] = [12; 16];
    const CH: ChannelId = ChannelId([1; 16]);
    const OWNER: UserId = UserId([1; 16]);
    const ME: UserId = UserId([2; 16]);
    const KIM: UserId = UserId([3; 16]);
    const PAT: UserId = UserId([8; 16]);

    fn role(id: [u8; 16], name: &str, position: u64, allow: u32, deny: u32) -> AdminRole {
        AdminRole {
            id,
            name: name.into(),
            position,
            allow,
            deny,
        }
    }

    fn roles() -> Vec<AdminRole> {
        vec![
            role(EVERYONE, "@everyone", 0, V | perm::SEND_MESSAGES, 0),
            role(MUTED, "muted", 1, 0, 0),
            role(CREW, "crew", 2, 0, 0),
            role(MODS, "mods", 5, perm::MANAGE_CHANNELS, 0),
            role(HIGH, "high", 6, 0, 0),
            role(ADMINS, "admins", 7, perm::ADMINISTRATOR, 0),
        ]
    }

    fn member(id: UserId, display: &str, roles: &[[u8; 16]]) -> Member {
        Member {
            user_id: id,
            username: format!("user{}", id.0[0]),
            display: display.into(),
            kind: 0,
            role_ids: roles.to_vec(),
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    /// 8 members: the owner, me (mods, rank 5), five crew (Kim first), Pat (muted).
    fn members() -> Vec<Member> {
        vec![
            member(OWNER, "Owner", &[]),
            member(ME, "Me", &[MODS]),
            member(KIM, "Kim", &[CREW]),
            member(UserId([4; 16]), "Lo", &[CREW]),
            member(UserId([5; 16]), "Mo", &[CREW]),
            member(UserId([6; 16]), "Ny", &[CREW]),
            member(UserId([7; 16]), "Oz", &[CREW]),
            member(PAT, "Pat", &[MUTED]),
        ]
    }

    fn ctx<'a>(roles: &'a [AdminRole], members: &'a [Member]) -> PermContext<'a> {
        PermContext {
            everyone: EVERYONE,
            owner: false,
            top: 5,
            community_owner: OWNER,
            me: ME,
            roles,
            members,
        }
    }

    fn ow(kind: u8, target: [u8; 16], allow: u32, deny: u32) -> Overwrite {
        Overwrite {
            channel: CH,
            kind,
            target,
            allow,
            deny,
        }
    }

    fn w(kind: u8, target: [u8; 16], allow: u32, deny: u32) -> OverwriteWrite {
        OverwriteWrite {
            kind,
            target,
            allow,
            deny,
        }
    }

    /// A Save of the chips alone.
    fn chips(access: &AccessDraft) -> ChannelDraft {
        ChannelDraft {
            access: Some(access.clone()),
            ..ChannelDraft::default()
        }
    }

    /// The owner's plan: nothing holds it back.
    fn owners_plan(rows: &[Overwrite], draft: &ChannelDraft) -> Vec<OverwriteWrite> {
        let (roles, members) = (roles(), members());
        let owner = PermContext {
            owner: true,
            me: OWNER,
            ..ctx(&roles, &members)
        };
        entries_of(&save_plan(CH, rows, draft, &owner).expect("the owner's Save is never held"))
    }

    fn entries_of(plan: &[Request]) -> Vec<OverwriteWrite> {
        plan.iter()
            .filter_map(|r| match r {
                Request::Entry(w) => Some(*w),
                _ => None,
            })
            .collect()
    }

    /// A manager's plan of entries.
    fn my_plan(
        rows: &[Overwrite],
        draft: &ChannelDraft,
        ctx: &PermContext<'_>,
    ) -> Result<Vec<OverwriteWrite>, Held> {
        save_plan(CH, rows, draft, ctx).map(|plan| entries_of(&plan))
    }

    fn targets(chips: &[AccessChip]) -> Vec<ChipTarget> {
        chips.iter().map(|c| c.target).collect()
    }

    #[test]
    fn a_public_channel_shows_one_everyone_chip_with_its_count() {
        let (roles, members) = (roles(), members());
        // Another channel's overwrite is not this one's.
        let other = Overwrite {
            channel: ChannelId([2; 16]),
            ..ow(0, EVERYONE, 0, V)
        };
        let view = access_view(CH, &[other], &ctx(&roles, &members), false);
        assert!(!view.private);
        assert_eq!(view.fixed, Fixed::OwnerAndAdmins);
        assert!(view.can_add);
        assert!(view.except.is_empty());
        assert_eq!(targets(&view.access), [ChipTarget::Everyone]);
        assert_eq!(view.access[0].sees, 8);
        assert!(view.access[0].cant_see.is_empty());
        assert!(view.access[0].label.is_empty());
    }

    #[test]
    fn a_private_channel_lists_role_and_member_allows() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0), ow(1, PAT.0, V, 0)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        assert!(view.private);
        assert_eq!(
            targets(&view.access),
            [ChipTarget::Role(CREW), ChipTarget::Member(PAT)]
        );
        assert_eq!(view.access[0].label, "crew");
        assert_eq!(view.access[0].sees, 5);
        assert_eq!(view.access[1].label, "Pat");
        assert_eq!(view.access[1].sees, 1);
        assert!(view.except.is_empty());
    }

    #[test]
    fn a_chip_count_is_who_actually_sees_it() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0), ow(1, KIM.0, 0, V)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        assert_eq!(view.access[0].target, ChipTarget::Role(CREW));
        assert_eq!(view.access[0].sees, 4);
        assert_eq!(view.access[0].cant_see, [(KIM, Hidden::MemberDenied)]);
        assert_eq!(targets(&view.except), [ChipTarget::Member(KIM)]);
    }

    #[test]
    fn a_server_wide_deny_is_named_as_the_reason() {
        let mut roles = roles();
        roles[1].deny = V; // muted: no viewing anywhere.
        let members = members();
        let rows = [ow(0, EVERYONE, 0, V), ow(1, PAT.0, V, 0)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        assert_eq!(view.access[0].target, ChipTarget::Member(PAT));
        assert_eq!(view.access[0].sees, 0);
        assert_eq!(view.access[0].cant_see, [(PAT, Hidden::ServerRole)]);
    }

    #[test]
    fn a_higher_role_deny_is_named_as_the_reason() {
        let roles = roles();
        let mut members = members();
        members[3].role_ids.push(HIGH); // Lo holds crew and high.
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0), ow(0, HIGH, 0, V)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        assert_eq!(view.access[0].sees, 4);
        assert_eq!(
            view.access[0].cant_see,
            [(UserId([4; 16]), Hidden::HigherRole)]
        );
    }

    #[test]
    fn a_public_deny_shows_under_except() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, MUTED, 0, V | perm::SEND_MESSAGES)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        assert!(!view.private);
        assert_eq!(targets(&view.access), [ChipTarget::Everyone]);
        assert_eq!(view.access[0].sees, 7);
        assert_eq!(targets(&view.except), [ChipTarget::Role(MUTED)]);
        assert_eq!(view.except[0].sees, 0);
        assert_eq!(view.except[0].cant_see, [(PAT, Hidden::HigherRole)]);
    }

    #[test]
    fn a_role_allow_beside_everyone_stays_in_the_access_row() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, CREW, V, 0)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        assert!(!view.private);
        assert_eq!(
            targets(&view.access),
            [ChipTarget::Everyone, ChipTarget::Role(CREW)]
        );
    }

    #[test]
    fn a_chip_at_or_above_my_top_role_is_locked() {
        let (roles, members) = (roles(), members());
        let rows = [
            ow(0, EVERYONE, 0, V),
            ow(0, HIGH, V, 0),
            ow(0, MODS, V, 0),
            ow(0, CREW, V, 0),
            ow(1, OWNER.0, V, 0),
            ow(1, KIM.0, V, 0),
        ];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        let locked = |t: ChipTarget| view.access.iter().find(|c| c.target == t).unwrap().locked;
        assert!(locked(ChipTarget::Role(HIGH)));
        assert!(locked(ChipTarget::Role(MODS)));
        assert!(!locked(ChipTarget::Role(CREW)));
        assert!(locked(ChipTarget::Member(OWNER)));
        assert!(!locked(ChipTarget::Member(KIM)));
        // The owner may change every chip but the server owner's own.
        let owner = PermContext {
            owner: true,
            me: OWNER,
            ..ctx(&roles, &members)
        };
        let view = access_view(CH, &rows, &owner, false);
        assert!(
            !view
                .access
                .iter()
                .find(|c| c.target == ChipTarget::Role(HIGH))
                .unwrap()
                .locked
        );
    }

    #[test]
    fn the_afk_channel_has_a_fixed_everyone_and_no_add() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, MUTED, 0, V)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), true);
        assert_eq!(view.fixed, Fixed::AfkEveryone);
        assert!(!view.private);
        assert!(view.except.is_empty());
        assert!(!view.can_add);
    }

    #[test]
    fn removing_a_chip_clears_only_view_channel() {
        let (roles, members) = (roles(), members());
        let rows = [
            ow(0, EVERYONE, 0, V),
            ow(0, CREW, V | perm::SEND_MESSAGES, 0),
        ];
        let mut draft = draft_of(&access_view(CH, &rows, &ctx(&roles, &members), false));
        assert_eq!(draft.access, [ChipTarget::Role(CREW)]);
        draft.access.clear();
        assert_eq!(
            owners_plan(&rows, &chips(&draft)),
            [w(0, CREW, perm::SEND_MESSAGES, 0)]
        );
    }

    #[test]
    fn removing_a_chip_with_no_other_bits_deletes_the_overwrite() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, MUTED, 0, V)];
        let mut draft = draft_of(&access_view(CH, &rows, &ctx(&roles, &members), false));
        assert_eq!(draft.except, [ChipTarget::Role(MUTED)]);
        draft.except.clear();
        assert_eq!(owners_plan(&rows, &chips(&draft)), [w(0, MUTED, 0, 0)]);
    }

    /// A Send deny already on `@everyone` stays when the picker makes the channel private, which adds the VIEW deny beside
    /// it.
    #[test]
    fn making_private_keeps_a_send_deny_on_everyone() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, EVERYONE, 0, perm::SEND_MESSAGES)];
        let mut draft = draft_of(&access_view(CH, &rows, &ctx(&roles, &members), false));
        draft.private = true;
        draft.access.retain(|t| *t != ChipTarget::Everyone);
        assert_eq!(
            owners_plan(&rows, &chips(&draft)),
            [w(0, EVERYONE, 0, perm::SEND_MESSAGES | V)]
        );
    }

    #[test]
    fn an_unchanged_draft_writes_nothing() {
        let (roles, members) = (roles(), members());
        let rows = [
            ow(0, EVERYONE, perm::SEND_MESSAGES, V),
            ow(0, CREW, V, 0),
            ow(1, KIM.0, 0, V),
        ];
        let draft = draft_of(&access_view(CH, &rows, &ctx(&roles, &members), false));
        assert!(owners_plan(&rows, &chips(&draft)).is_empty());
    }

    /// Who can see the channel now and stays has the way in before private, and everybody else after it; opening a channel is
    /// the other way round.
    #[test]
    fn the_plan_takes_away_before_it_gives() {
        let (lo, mo) = (UserId([4; 16]), UserId([5; 16]));
        // Public; crew and Kim allowed, muted denied.
        let rows = [ow(0, CREW, V, 0), ow(1, KIM.0, V, 0), ow(0, MUTED, 0, V)];
        let draft = AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(CREW), ChipTarget::Member(lo)],
            except: vec![ChipTarget::Member(mo)],
        };
        assert_eq!(
            owners_plan(&rows, &chips(&draft)),
            [
                w(1, lo.0, V, 0),
                w(0, EVERYONE, 0, V),
                w(1, mo.0, 0, V),
                w(0, MUTED, 0, 0),
                w(1, KIM.0, 0, 0), // Kim stays, as crew.
            ]
        );
        // Opened, with an exception: the exception is there before everybody comes in.
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0)];
        let draft = AccessDraft {
            private: false,
            access: vec![ChipTarget::Everyone],
            except: vec![ChipTarget::Role(MUTED)],
        };
        assert_eq!(
            owners_plan(&rows, &chips(&draft)),
            [w(0, MUTED, 0, V), w(0, EVERYONE, 0, 0), w(0, CREW, 0, 0)]
        );
    }

    /// One Save of both parts: the grid's change and the chips' land in the one write of their entry, and the grid never
    /// decides who sees the channel.
    #[test]
    fn the_grid_and_the_chips_are_one_plan() {
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0)];
        let send = perm::SEND_MESSAGES;
        // Every choice of @everyone taken out in Advanced permissions: the channel stays private.
        let emptied = ChannelDraft {
            entries: vec![((0, EVERYONE), (0, 0)), ((0, CREW), (0, send))],
            ..ChannelDraft::default()
        };
        assert_eq!(owners_plan(&rows, &emptied), [w(0, CREW, V, send)]);
        // Crew loses the channel and gains writing: first without it, then with the rest.
        let both = ChannelDraft {
            access: Some(AccessDraft {
                private: true,
                access: vec![],
                except: vec![],
            }),
            entries: vec![((0, CREW), (V | send, 0))],
            ..ChannelDraft::default()
        };
        assert_eq!(
            owners_plan(&rows, &both),
            [w(0, CREW, 0, 0), w(0, CREW, send, 0)]
        );
    }

    /// A manager with crew too, in a public channel.
    fn me_in_crew() -> Vec<Member> {
        let mut members = members();
        members[1].role_ids.push(CREW);
        members
    }

    fn private_to(role: [u8; 16]) -> ChannelDraft {
        chips(&AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(role)],
            except: vec![],
        })
    }

    /// Everybody in crew sees the channel now, so crew goes before private though its author has another way in: nobody in
    /// crew is out in between (the Go probe of review 2.1b: a Remove, and no Add).
    #[test]
    fn who_stays_has_the_way_in_before_private() {
        let (roles, members) = (roles(), me_in_crew());
        let rows = [ow(0, MODS, V, 0)];
        let draft = chips(&AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(MODS), ChipTarget::Role(CREW)],
            except: vec![],
        });
        assert_eq!(
            my_plan(&rows, &draft, &ctx(&roles, &members)),
            Ok(vec![w(0, CREW, V, 0), w(0, EVERYONE, 0, V)])
        );
    }

    /// Whether somebody who is in no member list sees the channel now can't be told: they are let in after private.
    #[test]
    fn a_person_nobody_knows_waits_for_private() {
        let stranger = ChipTarget::Member(UserId([99; 16]));
        let draft = AccessDraft {
            private: true,
            access: vec![stranger],
            except: vec![],
        };
        assert_eq!(
            owners_plan(&[], &chips(&draft)),
            [w(0, EVERYONE, 0, V), w(1, [99; 16], V, 0)]
        );
    }

    /// Nobody who sees the channel now holds high: there is nobody to keep in, and whoever gets the role a moment later
    /// would see what this Save takes away first.
    #[test]
    fn a_way_in_for_nobody_who_sees_it_goes_with_what_opens() {
        let (roles, mut members) = (roles(), members());
        let draft = ChannelDraft {
            fields: Some(topic()),
            history: Some(HistoryChange { now: -1, to: 0 }),
            ..private_to(HIGH)
        };
        let owner = |members: &[Member]| {
            let ctx = PermContext {
                owner: true,
                me: OWNER,
                ..ctx(&roles, members)
            };
            save_plan(CH, &[ow(0, EVERYONE, 0, V)], &draft, &ctx).unwrap()
        };
        let right = [
            Request::History,
            Request::Fields,
            Request::Entry(w(0, HIGH, V, 0)),
        ];
        assert_eq!(owner(&members), right, "nobody holds it");
        members[2].role_ids.push(HIGH);
        assert_eq!(owner(&members), right, "Kim holds it and sees nothing");
        assert_eq!(owner(&[]), right);
    }

    /// The draft `mine`, made over `seen`, once somebody else made the entries `now`.
    fn again(seen: &[Overwrite], now: &[Overwrite], mine: ChannelDraft) -> ChannelDraft {
        again_without(seen, now, mine).0
    }

    /// [`again`], and what was left out of it.
    fn again_without(
        seen: &[Overwrite],
        now: &[Overwrite],
        mine: ChannelDraft,
    ) -> (ChannelDraft, LeftOut) {
        let (mut roles, members) = (roles(), members());
        roles[3].allow |= perm::ATTACH_FILES | perm::SPEAK;
        let draft = ChannelDraft {
            seen: seen.to_vec(),
            ..mine
        };
        let (again, left_out) = over_again(CH, now, &draft, &ctx(&roles, &members));
        assert_eq!(again.seen, now);
        (again, left_out)
    }

    /// The other moderator took Kim out while this one let Pat in and excepted muted: Kim stays out, and the rest is still
    /// to be saved.
    #[test]
    fn a_draft_over_new_entries_keeps_only_what_it_changed() {
        let private = ow(0, EVERYONE, 0, V);
        let seen = [private, ow(1, KIM.0, V, 0)];
        let mine = AccessDraft {
            private: true,
            access: vec![ChipTarget::Member(KIM), ChipTarget::Member(PAT)],
            except: vec![ChipTarget::Role(MUTED)],
        };
        let now = [private, ow(0, CREW, V, 0)];
        let draft = again(&seen, &now, chips(&mine));
        assert_eq!(
            draft.access,
            Some(AccessDraft {
                private: true,
                access: vec![ChipTarget::Role(CREW), ChipTarget::Member(PAT)],
                except: vec![ChipTarget::Role(MUTED)],
            })
        );
        // "Public" was this one's choice, and the chip taken away too.
        let mine = AccessDraft {
            private: false,
            access: vec![ChipTarget::Everyone],
            except: vec![],
        };
        let draft = again(&seen, &[private, ow(1, KIM.0, V, 0), now[1]], chips(&mine));
        let access = draft.access.unwrap();
        assert!(!access.private);
        assert_eq!(
            access.access,
            [ChipTarget::Everyone, ChipTarget::Role(CREW)]
        );
    }

    /// One right of an entry was changed on each side: both changes stay, and neither undoes the other.
    #[test]
    fn a_draft_over_new_entries_changes_its_own_rights_only() {
        let (send, attach, speak) = (perm::SEND_MESSAGES, perm::ATTACH_FILES, perm::SPEAK);
        let seen = [ow(0, CREW, 0, attach)];
        let mine = ChannelDraft {
            entries: vec![((0, CREW), (0, attach | send))],
            ..ChannelDraft::default()
        };
        let draft = again(&seen, &[ow(0, CREW, speak, 0)], mine.clone());
        assert_eq!(draft.entries, [((0, CREW), (speak, send))]);
        // The other one made the same change: nothing is left to save.
        let draft = again(&seen, &[ow(0, CREW, 0, attach | send)], mine);
        assert_eq!(draft.entries, []);
        // Removed here, and given a right there: that right stays.
        let removed = ChannelDraft {
            entries: vec![((0, CREW), (0, 0))],
            ..ChannelDraft::default()
        };
        let draft = again(&seen, &[ow(0, CREW, speak, attach)], removed);
        assert_eq!(draft.entries, [((0, CREW), (speak, 0))]);
    }

    /// A role that is gone, a role that now ranks above this account and somebody who left can't be set any more; somebody
    /// who left can still be removed.
    #[test]
    fn a_draft_over_new_entries_leaves_out_what_can_not_be_set() {
        let (gone, left) = ([90; 16], UserId([91; 16]));
        let send = perm::SEND_MESSAGES;
        let seen = [ow(1, left.0, V, send)];
        let mine = |left_chip: Vec<ChipTarget>, masks| ChannelDraft {
            access: Some(AccessDraft {
                private: false,
                access: vec![ChipTarget::Everyone, ChipTarget::Role(gone)],
                except: [vec![ChipTarget::Role(HIGH)], left_chip].concat(),
            }),
            entries: vec![
                ((0, gone), (0, send)),
                ((0, HIGH), (0, send)),
                ((1, left.0), masks),
            ],
            ..ChannelDraft::default()
        };
        let now = [ow(1, left.0, V, send), ow(0, CREW, 0, send)];
        let (set, left_out) =
            again_without(&seen, &now, mine(vec![ChipTarget::Member(left)], (send, 0)));
        assert_eq!(left_out.rights, [ChipTarget::Role(HIGH)], "not who is gone");
        assert_eq!(left_out.deleted, [gone], "it took a right away");
        assert_eq!(set.entries, []);
        let chips = |draft: &ChannelDraft| draft.access.clone().unwrap();
        assert_eq!(
            chips(&set).access,
            [ChipTarget::Everyone, ChipTarget::Member(left)]
        );
        assert_eq!(chips(&set).except, []);
        let removed = again(&seen, &now, mine(vec![], (0, 0)));
        assert_eq!(chips(&removed).access, [ChipTarget::Everyone]);
        assert_eq!(changes(CH, &now, EVERYONE, &removed), [w(1, left.0, 0, 0)]);
    }

    /// The channel is opened to everyone but a role, and the role is deleted: the people who had it are still here, and would
    /// see the channel. So its exception is named, whether it was put there now or before. One that only let in is not.
    #[test]
    fn an_exception_goes_with_its_role_and_is_named() {
        let gone = [90; 16];
        let private = ow(0, EVERYONE, 0, V);
        let open = |except| {
            chips(&AccessDraft {
                private: false,
                access: vec![ChipTarget::Everyone],
                except,
            })
        };
        let excepted = vec![ChipTarget::Role(gone)];
        for (seen, mine) in [
            (vec![private], open(excepted.clone())),
            (vec![private, ow(0, gone, 0, V)], open(excepted)),
        ] {
            let (draft, left_out) = again_without(&seen, &[private], mine);
            let access = draft.access.unwrap();
            assert_eq!((access.private, access.except), (false, vec![]));
            assert_eq!((left_out.rights, left_out.deleted), (vec![], vec![gone]));
        }
        let seen = [private, ow(0, gone, V, 0)];
        let (_, left_out) = again_without(&seen, &[private], open(vec![]));
        assert_eq!(left_out, LeftOut::default());
    }

    /// The instance takes an entry whole. One that somebody else gave a right which this account does not hold would be
    /// refused at every Save, so it is left as it is, chip and all; what takes the entry away is not refused.
    #[test]
    fn a_draft_over_new_entries_leaves_out_rights_not_held_here() {
        let (send, moves) = (perm::SEND_MESSAGES, perm::MOVE_MEMBERS);
        let mine = |private, crew| ChannelDraft {
            access: Some(AccessDraft {
                private,
                access: vec![ChipTarget::Member(KIM)],
                except: vec![],
            }),
            entries: vec![((0, CREW), crew), ((1, KIM.0), (0, send))],
            ..ChannelDraft::default()
        };
        // This account sees the private channel by its own role.
        let private = [ow(0, EVERYONE, 0, V), ow(0, MODS, V, 0)];
        let now = [private[0], private[1], ow(0, CREW, V | moves, 0)];
        let (draft, left_out) = again_without(&private, &now, mine(true, (0, send)));
        // Mods rank as high as this account: that their chip was taken away is not kept either.
        let roles = [MODS, CREW].map(ChipTarget::Role);
        assert_eq!(left_out.rights, roles);
        assert_eq!(changes(CH, &now, EVERYONE, &draft), [w(1, KIM.0, V, send)]);
        // Taken away here: nothing of it is named.
        let seen = [private[0], private[1], ow(0, CREW, V, 0)];
        let (removed, left_out) = again_without(&seen, &seen, mine(true, (0, 0)));
        assert_eq!(left_out.rights, [ChipTarget::Role(MODS)]);
        let removed = changes(CH, &seen, EVERYONE, &removed);
        assert!(removed.contains(&w(0, CREW, 0, 0)));
        // "Private" too is a write of the whole entry.
        let now = [ow(0, EVERYONE, 0, moves)];
        let (draft, left_out) = again_without(&[], &now, mine(true, (0, 0)));
        assert_eq!(left_out.rights, [ChipTarget::Everyone]);
        assert!(!draft.access.as_ref().unwrap().private);
        assert_eq!(changes(CH, &now, EVERYONE, &draft), [w(1, KIM.0, V, send)]);
    }

    /// Nobody holds high, so its way in keeps nobody: taking it away closes the channel, and comes before Kim is let in.
    #[test]
    fn a_way_in_that_nobody_uses_is_closed_first() {
        let rows = [ow(0, EVERYONE, 0, V), ow(0, HIGH, V, 0)];
        let draft = AccessDraft {
            private: true,
            access: vec![ChipTarget::Member(KIM)],
            except: vec![],
        };
        assert_eq!(
            owners_plan(&rows, &chips(&draft)),
            [w(0, HIGH, 0, 0), w(1, KIM.0, V, 0)]
        );
    }

    /// Only crew, let in by this Save, keeps the channel for this account, and everybody in crew sees it now.
    #[test]
    fn my_own_way_in_goes_before_private_when_it_shows_nobody_new() {
        let (roles, members) = (roles(), me_in_crew());
        assert_eq!(
            my_plan(&[], &private_to(CREW), &ctx(&roles, &members)),
            Ok(vec![w(0, CREW, V, 0), w(0, EVERYONE, 0, V)])
        );
        // Only the viewing goes first: what else the entry gives waits for its turn.
        let send = perm::SEND_MESSAGES;
        let more = ChannelDraft {
            entries: vec![((0, CREW), (send, 0))],
            ..private_to(CREW)
        };
        assert_eq!(
            my_plan(&[], &more, &ctx(&roles, &members)),
            Ok(vec![
                w(0, CREW, V, 0),
                w(0, EVERYONE, 0, V),
                w(0, CREW, V | send, 0)
            ])
        );
    }

    /// Kim is in crew but can't see the channel now (muted is denied), and would, before it is private.
    #[test]
    fn my_own_way_in_is_held_when_it_shows_somebody_new() {
        let (roles, mut members) = (roles(), me_in_crew());
        members[2].role_ids.push(MUTED);
        let rows = [ow(0, MUTED, 0, V)];
        let mut draft = private_to(CREW);
        if let Some(access) = &mut draft.access {
            access.except.push(ChipTarget::Role(MUTED));
        }
        let ctx = ctx(&roles, &members);
        assert_eq!(save_plan(CH, &rows, &draft, &ctx), Err(Held::ShowsNew));
        // Let in by a Save of its own, crew keeps the channel for this account and nothing is held.
        let rows = [ow(0, MUTED, 0, V), ow(0, CREW, V, 0)];
        assert_eq!(my_plan(&rows, &draft, &ctx), Ok(vec![w(0, EVERYONE, 0, V)]));
    }

    fn topic() -> ChannelFields {
        ChannelFields {
            name: None,
            topic: Some("new".into()),
            parent: Parent::Keep,
            slowmode: None,
        }
    }

    /// The four steps around what has no entry: closing goes before the new topic, opening after it.
    #[test]
    fn a_new_topic_waits_for_what_closes_and_goes_before_what_opens() {
        let (roles, members) = (roles(), members());
        let owner = PermContext {
            owner: true,
            me: OWNER,
            ..ctx(&roles, &members)
        };
        let (private, crew) = (w(0, EVERYONE, 0, V), w(0, CREW, V, 0));
        let closing = ChannelDraft {
            fields: Some(topic()),
            history: Some(HistoryChange { now: -1, to: 7 }),
            bot: Some(false),
            ..private_to(CREW)
        };
        assert_eq!(
            save_plan(CH, &[], &closing, &owner).unwrap(),
            [
                Request::Entry(crew),
                Request::Entry(private),
                Request::History,
                Request::Bot,
                Request::Fields,
            ]
        );
        let opening = ChannelDraft {
            fields: Some(topic()),
            history: Some(HistoryChange { now: 0, to: 7 }),
            bot: Some(true),
            ..chips(&AccessDraft {
                private: false,
                access: vec![ChipTarget::Everyone],
                except: vec![ChipTarget::Role(MUTED)],
            })
        };
        assert_eq!(
            save_plan(CH, &[ow(0, EVERYONE, 0, V)], &opening, &owner).unwrap(),
            [
                Request::Entry(w(0, MUTED, 0, V)),
                Request::Fields,
                Request::History,
                Request::Entry(w(0, EVERYONE, 0, 0)),
                Request::Bot,
            ]
        );
        let none = ChannelDraft {
            access: None,
            ..closing
        };
        assert_eq!(
            plan_without_entries(&none),
            [Request::History, Request::Bot, Request::Fields]
        );
    }

    /// "All" is -1 days on this side.
    #[test]
    fn less_history_is_what_reaches_less_far() {
        let less = |now, to| HistoryChange { now, to }.is_less();
        assert!(less(-1, 30) && less(30, 7) && less(7, 0) && less(-1, 0));
        assert!(!less(30, -1) && !less(7, 30) && !less(0, 7));
    }

    /// Every way from one set of choices to another, each with a new topic, another history depth and the Bot's mark, stopped
    /// after every single request: nobody can do anything there that neither the old choice nor the new one lets them, the
    /// author never loses the channel on the way, what the channel says and its history never reach somebody whom the Save
    /// shuts out, and nobody who stays is thrown out.
    ///
    /// One pair does not hold the last of these: a person whose new way in, put first, would also show the channel to somebody
    /// who can't see it now, and whose old one, taken last, to somebody who can't see it then. The assertion lets no other
    /// pass.
    #[test]
    fn a_save_that_stops_anywhere_is_safe() {
        let (roles, mut members) = (roles(), me_in_crew());
        members[2].role_ids.push(MUTED); // Kim: crew and muted.
        // Somebody who joins the server meanwhile, whom the plan can't know of.
        let mut people = members.clone();
        people.push(member(UserId([50; 16]), "New", &[]));
        let send = perm::SEND_MESSAGES;
        let choices = |n: usize| -> (bool, Vec<Overwrite>) {
            let view = |n: usize| [(0, 0), (V, 0), (0, V)][n % 3];
            let sends = [(0, 0), (send, 0), (0, send)][(n / 7) % 3];
            let row = |kind, target, n| {
                let (allow, deny) = view(n);
                ow(kind, target, allow | sends.0, deny | sends.1)
            };
            let private = n.is_multiple_of(2);
            let rows = vec![
                ow(0, EVERYONE, 0, if private { V } else { 0 }),
                row(0, CREW, n / 2),
                row(0, MUTED, n / 6),
                row(1, KIM.0, n / 18),
            ];
            (private, rows)
        };
        let (mut held, mut stops, mut thrown) = (0, 0, 0);
        let me = ctx(&roles, &members);
        let owner = PermContext {
            owner: true,
            me: OWNER,
            ..ctx(&roles, &members)
        };
        for author in [&me, &owner] {
            let resolver = Resolver::new(author);
            let all = |rows: &[Overwrite]| -> Vec<u32> {
                people.iter().map(|m| resolver.channel(m, rows)).collect()
            };
            for (from, to) in (0..54).flat_map(|a| (0..54).map(move |b| (a, b))) {
                let (_, before) = choices(from);
                let (private, end) = choices(to);
                let old = all(&before);
                let new = all(&end);
                if !author.owner && old[1] & V == 0 {
                    continue; // This account can't open the channel's settings.
                }
                let chips_with = |allowed: bool| -> Vec<ChipTarget> {
                    end.iter()
                        .filter(|o| (if allowed { o.allow } else { o.deny }) & V != 0)
                        .map(|o| chip_of((o.kind, o.target), EVERYONE))
                        .collect()
                };
                let more = (from + to).is_multiple_of(2);
                let draft = ChannelDraft {
                    seen: before.clone(),
                    access: Some(AccessDraft {
                        private,
                        access: chips_with(true),
                        except: chips_with(false),
                    }),
                    entries: end
                        .iter()
                        .map(|o| ((o.kind, o.target), (o.allow, o.deny)))
                        .collect(),
                    fields: Some(topic()),
                    history: Some(HistoryChange {
                        now: 7,
                        to: if more { 30 } else { 0 },
                    }),
                    bot: Some(more),
                };
                let Ok(plan) = save_plan(CH, &before, &draft, author) else {
                    held += 1;
                    continue;
                };
                // Whether every way in that `of` has for member `i`, put into `base`, shows the channel to somebody beyond it.
                let shows_beyond = |i: usize, of: &[Overwrite], base: &[Overwrite]| {
                    let than = all(base);
                    let mut ways = of
                        .iter()
                        .filter(|o| {
                            let chip = chip_of((o.kind, o.target), EVERYONE);
                            let open = chip == ChipTarget::Everyone && o.deny & V == 0;
                            (open || o.allow & V != 0)
                                && admitted(chip, &people).any(|m| m.user_id == people[i].user_id)
                        })
                        .peekable();
                    ways.peek().is_some()
                        && ways.all(|o| {
                            let mut with = base.to_vec();
                            apply(&mut with, CH, &w(o.kind, o.target, o.allow, o.deny));
                            all(&with).iter().zip(&than).any(|(a, b)| a & !b & V != 0)
                        })
                };
                let mut rows = before.clone();
                let (mut said, mut history, mut bot) = (false, false, false);
                for request in &plan {
                    match request {
                        Request::Entry(write) => apply(&mut rows, CH, write),
                        Request::Fields => said = true,
                        Request::History => history = true,
                        Request::Bot => bot = true,
                    }
                    let now = all(&rows);
                    let at = || format!("from {from} to {to}: {plan:?}");
                    let (mut newcomer, mut leaver) = (false, false);
                    for (i, bits) in now.iter().enumerate() {
                        assert_eq!(bits & !(old[i] | new[i]), 0, "member {i}, {}", at());
                        newcomer |= bits & !old[i] & V != 0;
                        leaver |= bits & !new[i] & V != 0;
                        if old[i] & new[i] & !bits & V != 0 {
                            assert!(
                                shows_beyond(i, &end, &before) && shows_beyond(i, &before, &end),
                                "member {i} is thrown out, {}",
                                at()
                            );
                            thrown += 1;
                        }
                    }
                    assert!(!(said && leaver), "the topic, {}", at());
                    if more {
                        assert!(!(history && leaver), "more history, {}", at());
                        assert!(!(bot && leaver), "the Bot, {}", at());
                    } else {
                        assert!(history || !newcomer, "less history, {}", at());
                        assert!(bot || !newcomer, "the Bot's mark, {}", at());
                    }
                    assert!(author.owner || now[1] & V != 0, "the author, {}", at());
                    stops += 1;
                }
                assert!(said && history && bot);
                assert_eq!(all(&rows), new, "the end, from {from} to {to}");
            }
        }
        assert!(held > 0 && stops > 10_000, "{held} held, {stops} stops");
        assert!(
            thrown > 0,
            "the pair the rule cannot hold for is in the table"
        );
    }

    #[test]
    fn making_private_denies_view_on_everyone_and_keeps_its_other_bits() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, EVERYONE, V | perm::SEND_MESSAGES, perm::ATTACH_FILES)];
        let mut draft = draft_of(&access_view(CH, &rows, &ctx(&roles, &members), false));
        assert!(!draft.private);
        assert_eq!(draft.access, [ChipTarget::Everyone]);
        draft.private = true;
        draft.access.clear();
        assert_eq!(
            owners_plan(&rows, &chips(&draft)),
            [w(0, EVERYONE, perm::SEND_MESSAGES, perm::ATTACH_FILES | V)]
        );
        // With no @everyone overwrite yet, one is written.
        assert_eq!(owners_plan(&[], &chips(&draft)), [w(0, EVERYONE, 0, V)]);
    }

    #[test]
    fn a_save_that_hides_the_channel_from_its_author_is_held() {
        let (roles, members) = (roles(), members());
        let ctx = ctx(&roles, &members);
        let private_to_crew = AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(CREW)],
            except: vec![],
        };
        assert_eq!(
            save_plan(CH, &[], &chips(&private_to_crew), &ctx),
            Err(Held::WouldHide)
        );
        // A chip for my role, or for me, admits me.
        let with_mods = AccessDraft {
            access: vec![ChipTarget::Role(CREW), ChipTarget::Role(MODS)],
            ..private_to_crew.clone()
        };
        assert!(save_plan(CH, &[], &chips(&with_mods), &ctx).is_ok());
        let with_me = AccessDraft {
            access: vec![ChipTarget::Member(ME)],
            ..private_to_crew.clone()
        };
        assert!(save_plan(CH, &[], &chips(&with_me), &ctx).is_ok());
        // An exception on my own role hides a public channel from me.
        let except_mods = AccessDraft {
            private: false,
            access: vec![ChipTarget::Everyone],
            except: vec![ChipTarget::Role(MODS)],
        };
        assert_eq!(
            save_plan(CH, &[], &chips(&except_mods), &ctx),
            Err(Held::WouldHide)
        );
        // So does dropping the chip that admitted me.
        let rows = [ow(0, EVERYONE, 0, V), ow(0, MODS, V, 0), ow(0, CREW, V, 0)];
        assert_eq!(
            save_plan(CH, &rows, &chips(&private_to_crew), &ctx),
            Err(Held::WouldHide)
        );
        // A manager missing from the members can't be told: refuse.
        let strangers = [members[0].clone()];
        let blind = PermContext {
            members: &strangers,
            ..ctx
        };
        assert_eq!(
            save_plan(CH, &[], &chips(&with_mods), &blind),
            Err(Held::WouldHide)
        );
    }

    #[test]
    fn the_owner_and_administrators_are_never_held() {
        let (roles, mut members) = (roles(), members());
        let draft = AccessDraft {
            private: true,
            access: vec![],
            except: vec![],
        };
        let owner = PermContext {
            owner: true,
            me: OWNER,
            ..ctx(&roles, &members)
        };
        assert!(save_plan(CH, &[], &chips(&draft), &owner).is_ok());
        members[1].role_ids.push(ADMINS);
        let admin = PermContext {
            top: 7,
            ..ctx(&roles, &members)
        };
        assert!(save_plan(CH, &[], &chips(&draft), &admin).is_ok());
    }

    #[test]
    fn hover_lists_ten_names_then_the_rest() {
        let roles = roles();
        let mut members: Vec<Member> = (20..33)
            .map(|n| member(UserId([n; 16]), &format!("crew {n}"), &[CREW]))
            .collect();
        // One of them can't see: not listed among those who see.
        members.push(member(KIM, "Kim", &[CREW]));
        members.push(member(ME, "Me", &[MODS]));
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0), ow(1, KIM.0, 0, V)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        let chip = &view.access[0];
        assert_eq!(chip.sees, 13);
        let (names, rest) = hover_names(chip, &members);
        assert_eq!(names.len(), 10);
        assert_eq!(rest, 3);
        assert_eq!(names[0], "crew 20");
        assert!(!names.iter().any(|n| n == "Kim"));
        let (few, none) = hover_names(&view.except[0], &members);
        assert!(few.is_empty());
        assert_eq!(none, 0);
    }

    #[test]
    fn debug_prints_counts_never_names_or_ids() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0), ow(1, KIM.0, 0, V)];
        let view = access_view(CH, &rows, &ctx(&roles, &members), false);
        let draft = draft_of(&view);
        let plan = owners_plan(&rows, &chips(&AccessDraft::default()));
        let said = ChannelDraft {
            fields: Some(ChannelFields {
                name: Some("crew".into()),
                topic: Some("Kim".into()),
                parent: Parent::Category(CH),
                slowmode: None,
            }),
            ..chips(&draft)
        };
        let out = format!("{view:?} {:?} {said:?} {plan:?}", view.access);
        for leak in ["crew", "Kim"] {
            assert!(!out.contains(leak), "{leak} in {out}");
        }
        // An id in either form it could print in: hex, or the byte array's own Debug.
        for id in [CREW, MODS, EVERYONE, KIM.0, ME.0, CH.0] {
            let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
            for leak in [hex, format!("{id:?}")] {
                assert!(!out.contains(&leak), "an id in the Debug output");
            }
        }
    }
}
