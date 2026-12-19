//! The channel access picker's model (docs/superpowers/specs/2026-12-06-channel-access-picker-design.md): a channel's
//! permission overwrites read as chips (who can see the channel, and the exceptions), and a draft of chips turned back
//! into the overwrite writes that make it so.
//!
//! Pure: no I/O. Counts come from the one resolver ([`resolve::channel`]), the lock from [`perm_entries`]'s rank rule,
//! privacy from [`privacy_plan`]. Only `view_channel` is ever touched; every other bit of an overwrite survives.

use std::fmt;

use crate::features::server_admin::{
    PermContext, is_private, my_channel_bits, perm, perm_entries, privacy_plan, resolve, shown_name,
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
}

impl fmt::Debug for AccessChip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccessChip")
            .field("target", &self.target)
            .field("label_len", &self.label.len())
            .field("sees", &self.sees)
            .field("cant_see", &self.cant_see.len())
            .field("locked", &self.locked)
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
fn own(channel: ChannelId, overwrites: &[Overwrite]) -> Vec<Overwrite> {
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
        locked: bool,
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
            row.push(resolver.chip(target, e.name, !e.editable, &own));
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

/// The overwrite writes that turn `channel`'s overwrites into `draft`, touching only `view_channel` (an overwrite left
/// with no bits is deleted; its other bits survive otherwise). `@everyone` follows [`privacy_plan`]. Preflight P4's
/// order, so a save that stops part-way leaves access wider than it was, never narrower:
/// 1. allow adds (a chip moved from Except clears its deny in the same write);
/// 2. deny removals and the `@everyone` deny-clear;
/// 3. the `@everyone` deny-set and deny adds (a chip moved to Except clears its allow in the same write);
/// 4. allow removals.
pub fn save_plan(
    channel: ChannelId,
    overwrites: &[Overwrite],
    everyone: [u8; 16],
    draft: &AccessDraft,
) -> Vec<OverwriteWrite> {
    let own = own(channel, overwrites);
    let now = |kind: u8, target: [u8; 16]| {
        own.iter()
            .find(|o| o.kind == kind && o.target == target)
            .map(|o| (o.allow, o.deny))
    };
    let mut steps: [Vec<OverwriteWrite>; 4] = Default::default();

    let current = now(0, everyone);
    if let Some((allow, deny)) = privacy_plan(current, draft.private)
        && current.unwrap_or((0, 0)) != (allow, deny)
    {
        steps[if draft.private { 2 } else { 1 }].push(OverwriteWrite {
            kind: 0,
            target: everyone,
            allow,
            deny,
        });
    }

    // Every role or member the overwrites or the draft name, in that order, once; never `@everyone`.
    let mut targets: Vec<(u8, [u8; 16])> = Vec::new();
    let keys = own.iter().map(|o| (o.kind, o.target)).chain(
        draft
            .access
            .iter()
            .chain(&draft.except)
            .filter_map(|t| match *t {
                ChipTarget::Everyone => None,
                ChipTarget::Role(id) => Some((0, id)),
                ChipTarget::Member(user) => Some((1, user.0)),
            }),
    );
    for key in keys {
        if !(key.0 == 0 && key.1 == everyone) && !targets.contains(&key) {
            targets.push(key);
        }
    }

    for (kind, target) in targets {
        let chip = if kind == 0 {
            ChipTarget::Role(target)
        } else {
            ChipTarget::Member(UserId(target))
        };
        let want_allow = draft.access.contains(&chip);
        let want_deny = !want_allow && draft.except.contains(&chip);
        let (allow, deny) = now(kind, target).unwrap_or((0, 0));
        let next_allow = if want_allow {
            allow | VIEW
        } else {
            allow & !VIEW
        };
        let next_deny = if want_deny { deny | VIEW } else { deny & !VIEW };
        if (next_allow, next_deny) == (allow, deny) {
            continue;
        }
        let step = if next_allow & VIEW != 0 && allow & VIEW == 0 {
            0
        } else if next_deny & VIEW != 0 && deny & VIEW == 0 {
            2
        } else if deny & VIEW != 0 {
            1
        } else {
            3
        };
        steps[step].push(OverwriteWrite {
            kind,
            target,
            allow: next_allow,
            deny: next_deny,
        });
    }
    steps.into_iter().flatten().collect()
}

/// Whether saving `draft` would take `view_channel` from this account (`E_WOULD_HIDE`). The server's `keepsView`
/// (internal/api/roles.go) refuses each overwrite write that would, so the manager's view is resolved after every write
/// of [`save_plan`], in order, not only at the end (preflight P5/S6). Never for the owner or an Administrator holder;
/// always while this account is missing from the members (it can't be told).
pub fn would_hide(
    channel: ChannelId,
    overwrites: &[Overwrite],
    draft: &AccessDraft,
    ctx: &PermContext<'_>,
) -> bool {
    if ctx.owner || ctx.me == ctx.community_owner {
        return false;
    }
    let Some(me) = ctx.members.iter().find(|m| m.user_id == ctx.me) else {
        return true;
    };
    if Resolver::new(ctx).community(me) & perm::ADMINISTRATOR != 0 {
        return false;
    }
    let mut rows = own(channel, overwrites);
    for write in save_plan(channel, &rows.clone(), ctx.everyone, draft) {
        rows.retain(|o| !(o.kind == write.kind && o.target == write.target));
        if write.allow != 0 || write.deny != 0 {
            rows.push(Overwrite {
                channel,
                kind: write.kind,
                target: write.target,
                allow: write.allow,
                deny: write.deny,
            });
        }
        if my_channel_bits(&rows, ctx).is_none_or(|bits| bits & VIEW == 0) {
            return true;
        }
    }
    false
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
            save_plan(CH, &rows, EVERYONE, &draft),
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
        assert_eq!(save_plan(CH, &rows, EVERYONE, &draft), [w(0, MUTED, 0, 0)]);
    }

    /// The desktop's edit Save writes Advanced permissions before the access picker: a Send deny already on `@everyone`
    /// stays when the picker makes the channel private, which adds the VIEW deny beside it.
    #[test]
    fn making_private_keeps_a_send_deny_on_everyone() {
        let (roles, members) = (roles(), members());
        let rows = [ow(0, EVERYONE, 0, perm::SEND_MESSAGES)];
        let mut draft = draft_of(&access_view(CH, &rows, &ctx(&roles, &members), false));
        draft.private = true;
        draft.access.retain(|t| *t != ChipTarget::Everyone);
        assert_eq!(
            save_plan(CH, &rows, EVERYONE, &draft),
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
        assert!(save_plan(CH, &rows, EVERYONE, &draft).is_empty());
    }

    /// Preflight P4: the writes that widen access go first, so a save that stops part-way leaves access wider than it
    /// was, never narrower. (1) allow adds; (2) deny removals and `@everyone` deny-clears; (3) the `@everyone` deny-set
    /// and deny adds; (4) allow removals.
    #[test]
    fn the_plan_widens_before_it_narrows() {
        let lo = UserId([4; 16]);
        let mo = UserId([5; 16]);
        // Public; crew and Kim allowed, muted denied.
        let rows = [ow(0, CREW, V, 0), ow(1, KIM.0, V, 0), ow(0, MUTED, 0, V)];
        let draft = AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(CREW), ChipTarget::Member(lo)],
            except: vec![ChipTarget::Member(mo)],
        };
        assert_eq!(
            save_plan(CH, &rows, EVERYONE, &draft),
            [
                w(1, lo.0, V, 0),     // (1) allow add
                w(0, MUTED, 0, 0),    // (2) deny removal
                w(0, EVERYONE, 0, V), // (3) @everyone deny-set
                w(1, mo.0, 0, V),     // (3) deny add
                w(1, KIM.0, 0, 0),    // (4) allow removal
            ]
        );
        // Opening a channel clears @everyone's deny before any new deny lands.
        let rows = [ow(0, EVERYONE, 0, V), ow(0, CREW, V, 0)];
        let draft = AccessDraft {
            private: false,
            access: vec![ChipTarget::Everyone],
            except: vec![ChipTarget::Role(MUTED)],
        };
        assert_eq!(
            save_plan(CH, &rows, EVERYONE, &draft),
            [w(0, EVERYONE, 0, 0), w(0, MUTED, 0, V), w(0, CREW, 0, 0)]
        );
        // Moving a chip from Except to access is one widening write; the other way, one narrowing write.
        let rows = [ow(1, KIM.0, 0, V), ow(0, CREW, V, 0)];
        let draft = AccessDraft {
            private: false,
            access: vec![ChipTarget::Everyone, ChipTarget::Member(KIM)],
            except: vec![ChipTarget::Role(CREW)],
        };
        assert_eq!(
            save_plan(CH, &rows, EVERYONE, &draft),
            [w(1, KIM.0, V, 0), w(0, CREW, 0, V)]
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
            save_plan(CH, &rows, EVERYONE, &draft),
            [w(0, EVERYONE, perm::SEND_MESSAGES, perm::ATTACH_FILES | V)]
        );
        // With no @everyone overwrite yet, one is written.
        assert_eq!(save_plan(CH, &[], EVERYONE, &draft), [w(0, EVERYONE, 0, V)]);
    }

    #[test]
    fn would_hide_is_true_when_no_chip_admits_a_plain_manager() {
        let (roles, members) = (roles(), members());
        let ctx = ctx(&roles, &members);
        let private_to_crew = AccessDraft {
            private: true,
            access: vec![ChipTarget::Role(CREW)],
            except: vec![],
        };
        assert!(would_hide(CH, &[], &private_to_crew, &ctx));
        // A chip for my role, or for me, admits me.
        let with_mods = AccessDraft {
            access: vec![ChipTarget::Role(CREW), ChipTarget::Role(MODS)],
            ..private_to_crew.clone()
        };
        assert!(!would_hide(CH, &[], &with_mods, &ctx));
        let with_me = AccessDraft {
            access: vec![ChipTarget::Member(ME)],
            ..private_to_crew.clone()
        };
        assert!(!would_hide(CH, &[], &with_me, &ctx));
        // An exception on my own role hides a public channel from me.
        let except_mods = AccessDraft {
            private: false,
            access: vec![ChipTarget::Everyone],
            except: vec![ChipTarget::Role(MODS)],
        };
        assert!(would_hide(CH, &[], &except_mods, &ctx));
        // So does dropping the chip that admitted me.
        let rows = [ow(0, EVERYONE, 0, V), ow(0, MODS, V, 0), ow(0, CREW, V, 0)];
        assert!(would_hide(CH, &rows, &private_to_crew, &ctx));
        // A manager missing from the members can't be told: refuse.
        let strangers = [members[0].clone()];
        let blind = PermContext {
            members: &strangers,
            ..ctx
        };
        assert!(would_hide(CH, &[], &with_mods, &blind));
    }

    #[test]
    fn would_hide_is_false_for_the_owner_and_administrators() {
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
        assert!(!would_hide(CH, &[], &draft, &owner));
        members[1].role_ids.push(ADMINS);
        let admin = PermContext {
            top: 7,
            ..ctx(&roles, &members)
        };
        assert!(!would_hide(CH, &[], &draft, &admin));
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
        let plan = save_plan(CH, &rows, EVERYONE, &AccessDraft::default());
        let out = format!("{view:?} {:?} {draft:?} {plan:?}", view.access);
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
