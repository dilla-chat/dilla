//! What a channel's permission grid (Advanced permissions) says of each right in one entry: the choices it offers, whether
//! the stored one does anything, and why a row cannot be changed.
//!
//! Pure. The instance is the reference, and `protocol/vectors/permissions.json` ties the two: `channel_rights`,
//! `channel_choices` and `channel_locks` are tried at the instance's own gates (internal/api/channel_grid_test.go) and read
//! by this module's tests.

use crate::features::server_admin::{PERM_GROUPS, PermContext, PermEntry, Tri, perm, tri_of};
use crate::state::server_admin::AdminRole;

/// The choices a row offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// Allow gives the right in the channel, Deny takes it away.
    ThreeWay,
    /// Deny takes it away. Allow gives nothing, but it lifts the Deny of an entry that is applied before this one.
    LiftsDeny,
    /// As `LiftsDeny`, with no such Deny in the channel: Allow does nothing.
    DenyOnly,
    /// Neither does anything: only a role gives or takes the right.
    SetInRoles,
}

/// Why a row cannot be changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locked {
    /// The entry of a person who left can only be removed.
    Left,
    /// The entry is at or above this account's rank.
    Rank,
    /// In the releases channel only the Bot posts, whatever is set.
    Releases,
    /// This account does not hold the right in the channel.
    NotHeld,
    /// Nor here, but the choice that is stored may go back to Default.
    OnlyDefault,
    /// As `OnlyDefault`, in an entry that names this other such right too: the instance takes only both back at once.
    DefaultTogether(u32),
    /// The entry also names this other right, which this account does not hold: the instance takes an entry whole.
    EntryHolds(u32),
}

/// Whose entry it is, where that says more than the rows do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Head {
    /// The owner's, who keeps every right in every channel.
    Owner,
    /// Whom it is for keeps every right in every channel.
    Administrators,
    /// An Allow gives the Bot only what a Bot may hold.
    Bot,
}

/// One right in one entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub offer: Offer,
    pub stored: Tri,
    /// The stored choice changes nothing for anybody, so clearing it does not either.
    pub does_nothing: bool,
    pub locked: Option<Locked>,
}

/// One entry of a channel, beside the others.
pub struct Grid<'a> {
    pub entry: &'a PermEntry,
    /// Every entry of the channel, this one too, as a Save would leave them.
    pub entries: &'a [PermEntry],
    pub ctx: &'a PermContext<'a>,
    /// This account's own rights in the channel; `None` while they cannot be told.
    pub mine: Option<u32>,
    pub releases: bool,
}

impl Grid<'_> {
    pub fn row(&self, bit: u32) -> Row {
        let offer = match bit {
            // invites.go asks the server's right: an invite is to the whole server.
            perm::CREATE_INVITE => Offer::SetInRoles,
            // voicemod.go asks the server's right first, then whether the channel denies it.
            perm::MUTE_MEMBERS if self.denied_before(bit) => Offer::LiftsDeny,
            perm::MUTE_MEMBERS => Offer::DenyOnly,
            _ => Offer::ThreeWay,
        };
        let stored = tri_of(self.entry.allow, self.entry.deny, bit);
        Row {
            offer,
            stored,
            does_nothing: match offer {
                Offer::SetInRoles => stored != Tri::Inherit,
                Offer::DenyOnly => stored == Tri::Allow,
                Offer::ThreeWay | Offer::LiftsDeny => false,
            },
            locked: self.locked(bit, stored),
        }
    }

    /// Whether an entry that perm.go `ResolveChannel` applies before this one, to somebody this one is for, denies `bit`:
    /// the roles' entries go by rising position, then by id, and a person's own is the last.
    fn denied_before(&self, bit: u32) -> bool {
        let place = |e: &PermEntry| (e.rank, e.target);
        let held = |role: &PermEntry| {
            let person = self
                .ctx
                .members
                .iter()
                .find(|m| m.user_id.0 == self.entry.target);
            role.is_everyone || person.is_some_and(|m| m.role_ids.contains(&role.target))
        };
        self.entries.iter().any(|e| {
            e.kind == 0
                && e.deny & bit != 0
                && match self.entry.kind {
                    0 => place(e) < place(self.entry),
                    _ => held(e),
                }
        })
    }

    fn locked(&self, bit: u32, stored: Tri) -> Option<Locked> {
        let lacks = |bits: u32| self.mine.map_or(0, |mine| bits & !mine);
        let first = |bits: u32| 1 << bits.trailing_zeros();
        // roles.go `checkBits` asks for every right that the entry would name, changed or not.
        let others = lacks((self.entry.allow | self.entry.deny) & !bit);
        if self.entry.left {
            Some(Locked::Left)
        } else if !self.entry.editable {
            Some(Locked::Rank)
        } else if self.releases && bit == perm::SEND_MESSAGES {
            Some(Locked::Releases)
        } else if lacks(bit) != 0 {
            Some(match stored {
                Tri::Inherit => Locked::NotHeld,
                Tri::Allow | Tri::Deny if others != 0 => Locked::DefaultTogether(first(others)),
                Tri::Allow | Tri::Deny => Locked::OnlyDefault,
            })
        } else if others != 0 {
            Some(Locked::EntryHolds(first(others)))
        } else {
            None
        }
    }

    pub fn head(&self) -> Option<Head> {
        let admin = |r: &AdminRole| r.allow & perm::ADMINISTRATOR != 0;
        if self.entry.kind == 0 {
            let role = self.ctx.roles.iter().find(|r| r.id == self.entry.target);
            return role.filter(|r| admin(r)).map(|_| Head::Administrators);
        }
        if self.entry.target == self.ctx.community_owner.0 {
            return Some(Head::Owner);
        }
        let person = self
            .ctx
            .members
            .iter()
            .find(|m| m.user_id.0 == self.entry.target)?;
        let mut held = self
            .ctx
            .roles
            .iter()
            .filter(|r| person.role_ids.contains(&r.id));
        if person.kind == 1 {
            Some(Head::Bot)
        } else {
            held.any(admin).then_some(Head::Administrators)
        }
    }
}

/// Whether `bit` is asked for in a channel of `kind` ([`crate::state::Channel::kind`]): a voice channel has no messages and a
/// text channel no call. Music is a call's: the Bot reads the right in the call's channel, wherever the command came from.
pub fn asked_in(bit: u32, kind: u8) -> bool {
    let group = PERM_GROUPS
        .iter()
        .find(|(_, keys)| keys.iter().any(|(_, b)| *b == bit));
    match group {
        Some(("text", _)) => kind == 0,
        Some(("voice" | "music", _)) => kind == 1,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::server_admin::{channel_grid_bits, perm_entries};
    use crate::state::server_admin::Overwrite;
    use crate::state::{ChannelId, Member, UserId};
    use serde_json::Value;

    const EVERYONE: [u8; 16] = [0xe0; 16];
    const PERSON: UserId = UserId([0x01; 16]);
    const ME: UserId = UserId([0x02; 16]);
    const OWNER: UserId = UserId([0x03; 16]);

    fn vectors() -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../protocol/vectors/permissions.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    fn list<'a>(of: &'a Value, key: &str) -> &'a Vec<Value> {
        of[key].as_array().unwrap_or_else(|| panic!("{key}"))
    }

    fn text<'a>(of: &'a Value, key: &str) -> &'a str {
        of[key].as_str().unwrap_or_else(|| panic!("{key}"))
    }

    fn names(of: &Value) -> Vec<String> {
        let names = of.as_array().expect("names");
        names.iter().map(|n| n.as_str().unwrap().into()).collect()
    }

    /// The bits the vectors' names stand for.
    fn bits(v: &Value, of: &Value) -> u32 {
        let bit = |n: &String| u32::try_from(v["bits"][n.as_str()].as_u64().unwrap()).unwrap();
        names(of).iter().map(bit).sum()
    }

    fn bit(v: &Value, name: &str) -> u32 {
        bits(v, &Value::from(vec![name]))
    }

    /// The case's roles, by name.
    fn roles(v: &Value, case: &Value) -> Vec<AdminRole> {
        let mut out = vec![AdminRole {
            id: EVERYONE,
            name: "everyone".into(),
            position: 0,
            allow: perm::VIEW_CHANNEL,
            deny: 0,
        }];
        for (i, r) in list(case, "roles").iter().enumerate() {
            out.push(AdminRole {
                id: [0xa0 + u8::try_from(i).unwrap(); 16],
                name: text(r, "name").into(),
                position: r["position"].as_u64().unwrap(),
                allow: bits(v, &r["allow"]),
                deny: 0,
            });
        }
        out
    }

    fn ids(roles: &[AdminRole], names: &[String]) -> Vec<[u8; 16]> {
        let id = |n: &String| roles.iter().find(|r| r.name == *n).expect("a role").id;
        names.iter().map(id).collect()
    }

    fn member(user: UserId, held: Vec<[u8; 16]>, bot: bool) -> Member {
        Member {
            user_id: user,
            username: "someone".into(),
            display: String::new(),
            kind: u8::from(bot),
            role_ids: held,
            status_msg: String::new(),
            bio: String::new(),
        }
    }

    fn overwrites(v: &Value, case: &Value, roles: &[AdminRole]) -> Vec<Overwrite> {
        let entries = list(case, "entries").iter();
        entries
            .map(|e| {
                let whose = text(e, "for");
                Overwrite {
                    channel: ChannelId([9; 16]),
                    kind: u8::from(whose == "person"),
                    target: target(roles, whose),
                    allow: bits(v, &e["allow"]),
                    deny: bits(v, &e["deny"]),
                }
            })
            .collect()
    }

    fn target(roles: &[AdminRole], whose: &str) -> [u8; 16] {
        match whose {
            "person" => PERSON.0,
            name => ids(roles, &[name.to_owned()])[0],
        }
    }

    /// `then` with the case's grid as `me` sees it, who holds `held` (`None`: the owner).
    fn with_grid<T>(
        v: &Value,
        case: &Value,
        person: Member,
        held: Option<Vec<String>>,
        then: impl FnOnce(&Grid<'_>) -> T,
    ) -> T {
        let roles = roles(v, case);
        let rows = overwrites(v, case, &roles);
        let owner = held.is_none();
        let mine = ids(&roles, &held.unwrap_or_default());
        let me = if owner { OWNER } else { ME };
        let members = [person, member(me, mine.clone(), false)];
        let top = roles.iter().filter(|r| mine.contains(&r.id));
        let ctx = PermContext {
            everyone: EVERYONE,
            owner,
            top: top.map(|r| r.position).max().unwrap_or(0),
            community_owner: if case["actors"][0]["owner"] == true {
                PERSON
            } else {
                OWNER
            },
            me,
            roles: &roles,
            members: &members,
        };
        let entry = (
            u8::from(text(case, "entry") == "person"),
            target(&roles, text(case, "entry")),
        );
        let entries = perm_entries(&rows, &[entry], &ctx);
        let mine = crate::features::server_admin::my_channel_bits(&rows, &ctx);
        then(&Grid {
            entry: entries
                .iter()
                .find(|e| (e.kind, e.target) == entry)
                .expect("the entry"),
            entries: &entries,
            ctx: &ctx,
            mine,
            releases: text(case, "channel") == "releases",
        })
    }

    fn offer(name: &str) -> Offer {
        match name {
            "three_way" => Offer::ThreeWay,
            "lifts_deny" => Offer::LiftsDeny,
            "deny_only" => Offer::DenyOnly,
            "set_in_roles" => Offer::SetInRoles,
            other => panic!("no such offer: {other}"),
        }
    }

    /// Every right the grid shows is in the vectors, in the kinds of channel that ask for it and with the choices that count
    /// there while nothing else is stored.
    #[test]
    fn each_right_is_offered_as_the_instance_reads_it() {
        let v = vectors();
        let rights = list(&v, "channel_rights");
        let shown: Vec<u32> = PERM_GROUPS
            .iter()
            .flat_map(|(_, keys)| keys.iter().map(|(_, bit)| *bit))
            .filter(|bit| channel_grid_bits(*bit))
            .collect();
        let named: Vec<u32> = rights.iter().map(|r| bit(&v, text(r, "right"))).collect();
        assert_eq!(shown, named);
        let empty =
            serde_json::json!({"channel": "text", "roles": [], "entries": [], "entry": "person"});
        for r in rights {
            let (name, bit) = (text(r, "right"), bit(&v, text(r, "right")));
            let kinds = names(&r["in"]);
            for (kind, called) in [(0, "text"), (1, "voice")] {
                let want = kinds.iter().any(|k| k == called);
                assert_eq!(asked_in(bit, kind), want, "{name} in a {called} channel");
            }
            let person = member(PERSON, vec![], false);
            let row = with_grid(&v, &empty, person, None, |g| g.row(bit));
            assert_eq!(row.offer, offer(text(r, "choices")), "{name}");
        }
    }

    /// What is said of a stored choice, beside the channel's other entries.
    #[test]
    fn a_stored_choice_is_told_as_it_works() {
        let v = vectors();
        for case in list(&v, "channel_choices") {
            let name = text(case, "name");
            let actors = list(case, "actors");
            let roles = roles(&v, case);
            let held = ids(&roles, &names(&actors[0]["roles"]));
            let person = member(PERSON, held, actors[0]["bot"] == true);
            let bit = bit(&v, text(case, "right"));
            let (row, head) = with_grid(&v, case, person, None, |g| (g.row(bit), g.head()));
            assert_eq!(row.offer, offer(text(case, "choices")), "{name}: the offer");
            let nothing = text(case, "choice") == "does_nothing";
            assert_eq!(row.does_nothing, nothing, "{name}: does nothing");
            let want = match case["head"].as_str() {
                None => None,
                Some("administrators") => Some(Head::Administrators),
                Some("owner") => Some(Head::Owner),
                Some("bot") => Some(Head::Bot),
                Some(other) => panic!("no such head: {other}"),
            };
            assert_eq!(head, want, "{name}: the head");
            // The words hold for what the instance was seen to do.
            let differs = actors.iter().any(|a| a["stored"] != a["default"]);
            if nothing {
                assert!(!differs, "{name}: clearing it changes nothing");
            }
            if row.offer == Offer::LiftsDeny && row.stored == Tri::Allow {
                assert!(differs, "{name}: the Allow lifts something");
            }
        }
    }

    /// Which rows are closed, and why.
    #[test]
    fn a_row_is_closed_where_the_instance_takes_no_change_of_it() {
        let v = vectors();
        for case in list(&v, "channel_locks") {
            let name = text(case, "name");
            let held = case["author"].as_array().map(|_| names(&case["author"]));
            for (right, want) in case["rows"].as_object().unwrap() {
                let person = member(PERSON, vec![], false);
                let locked = with_grid(&v, case, person, held.clone(), |g| {
                    g.row(bit(&v, right)).locked
                });
                let said = locked.map(|l| match l {
                    Locked::Left => "left",
                    Locked::Rank => "rank",
                    Locked::Releases => "releases",
                    Locked::NotHeld => "not_held",
                    Locked::OnlyDefault => "only_default",
                    Locked::DefaultTogether(other) => {
                        assert_ne!(other, bit(&v, right), "{name}: the other one");
                        "default_together"
                    }
                    Locked::EntryHolds(_) => "entry_holds",
                });
                assert_eq!(said, want.as_str(), "{name}: {right}");
            }
        }
    }
}
