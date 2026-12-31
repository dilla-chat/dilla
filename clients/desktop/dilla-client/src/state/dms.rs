//! `dms`: Task 13's slice of [`super::AppState`]: the DM list and the open DM.
//!
//! types.ts `DmSummary`, read from `GET /v1/dms` (routes.ts `listDms`) with the members the instance marks
//! as deleted accounts. Whoever draws a DM names it, from the member lists and those marks. A DM's timeline is `AppState::timelines` under its channel id, as a channel's;
//! its badge is `AppState::unread` under the same id. Nothing here holds key material.

use std::collections::HashMap;

use crate::gateway::frames::Value;
use crate::sync::value::{DecodeError, Rows, arr, at_least, bin16, u53, uint};

use super::{AppState, ChannelGroupState, ChannelId, UserId};

/// 3: a DM of two people; 4: a group DM.
pub const DM_KIND_PAIR: u8 = 3;
pub const DM_KIND_GROUP: u8 = 4;

/// types.ts `DmSummary`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmSummary {
    pub id: ChannelId,
    /// [`DM_KIND_PAIR`] or [`DM_KIND_GROUP`].
    pub kind: u8,
    /// Every member, this account included.
    pub members: Vec<UserId>,
    /// The members whose accounts are deleted, by the instance's word. An older instance names none.
    pub deleted: Vec<UserId>,
    pub group: ChannelGroupState,
}

impl DmSummary {
    /// The other member of a two-person DM.
    pub fn peer(&self, own: Option<UserId>) -> Option<UserId> {
        (self.kind == DM_KIND_PAIR)
            .then(|| self.members.iter().copied().find(|m| Some(*m) != own))
            .flatten()
    }
}

/// The slice.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DmState {
    /// `None` until the first list read answered.
    pub list: Option<Vec<DmSummary>>,
    /// Part C wave 4: each DM's history opt-ins as the core reads them (`history_opt_ins`, fail closed), one per member
    /// with an attributable type 8. Read again whenever the DM's group changes; a DM with no entry has not been read.
    pub opt_ins: HashMap<ChannelId, Vec<OptIn>>,
}

/// A member's latest history opt-in in a DM (the core's `history_opt_ins` row).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptIn {
    pub user: UserId,
    /// Accepted with "on" and nothing undecidable after it.
    pub on: bool,
    /// The group seq of that latest type 8.
    pub seq: u64,
}

impl DmState {
    /// Whether `user`'s latest history opt-in in the DM `id` is on: a member with none, or a DM not read yet, is off.
    pub fn opted_in(&self, id: ChannelId, user: Option<UserId>) -> bool {
        let Some(user) = user else {
            return false;
        };
        self.opt_ins
            .get(&id)
            .and_then(|rows| rows.iter().find(|r| r.user == user))
            .is_some_and(|r| r.on)
    }

    pub fn get(&self, id: ChannelId) -> Option<&DmSummary> {
        self.list.as_ref()?.iter().find(|d| d.id == id)
    }

    pub fn all(&self) -> &[DmSummary] {
        self.list.as_deref().unwrap_or_default()
    }

    /// Whether a DM of this account marks `user` as a deleted account.
    pub fn is_deleted(&self, user: UserId) -> bool {
        self.all().iter().any(|d| d.deleted.contains(&user))
    }

    /// The two-person DM with `user`, if any.
    pub fn with(&self, user: UserId, own: Option<UserId>) -> Option<&DmSummary> {
        self.all().iter().find(|d| d.peer(own) == Some(user))
    }
}

/// The DMs the list shows: every DM except a two-person DM whose peer this account blocked
/// ([`AppState::blocked`]); group DMs always stay. The DM itself is untouched (its group, its timeline, what arrives in it
/// meanwhile), so an unblock lists it again with everything sent since.
pub fn listed_dms(state: &AppState) -> impl Iterator<Item = &DmSummary> {
    let own = state.account.user_id;
    state.dms.all().iter().filter(move |d| {
        d.kind != DM_KIND_PAIR
            || d.peer(own)
                .is_none_or(|peer| !state.blocked.contains(&peer))
    })
}

/// routes.ts `DmRow`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DmRow {
    pub channel_id: [u8; 16],
    pub kind: u8,
    pub members: Vec<[u8; 16]>,
    pub deleted: Vec<[u8; 16]>,
}

/// routes.ts `listDms`: `[[channel_id, kind 3|4, members|null, deleted?, ...]]`. An older instance ends a row before
/// `deleted`.
pub(crate) fn decode_dms(raw: &[u8]) -> Result<Vec<DmRow>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = at_least(row, 3)?;
            let kind = u53(&a[1])?;
            if kind != 3 && kind != 4 {
                return Err(DecodeError("dm kind"));
            }
            let people = |v: Option<&Value>, what| match v {
                None | Some(Value::Null) => Ok(Vec::new()),
                Some(Value::Array(list)) => list.iter().map(bin16).collect(),
                Some(_) => Err(DecodeError(what)),
            };
            Ok(DmRow {
                channel_id: bin16(&a[0])?,
                kind: kind as u8,
                members: people(a.get(2), "dm members")?,
                deleted: people(a.get(3), "dm deleted")?,
            })
        })
        .collect()
}

/// routes.ts `postDm`'s answer: `[channel_id, ...]`.
pub(crate) fn decode_dm_opened(raw: &[u8]) -> Result<[u8; 16], DecodeError> {
    let v = crate::sync::value::decode(raw)?;
    bin16(&at_least(&v, 1)?[0])
}

/// The core's `history_opt_ins` answer, `[[user_id b16, on uint 0|1, seq uint]]`: each member with an attributable
/// type 8 and whether that latest one is on. Any other `on` is refused.
pub(crate) fn decode_opt_ins(raw: &[u8]) -> Result<Vec<OptIn>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = arr(row, 3)?;
            let on = match uint(&a[1])? {
                0 => false,
                1 => true,
                _ => return Err(DecodeError("opt-in on")),
            };
            Ok(OptIn {
                user: UserId(bin16(&a[0])?),
                on,
                seq: uint(&a[2])?,
            })
        })
        .collect()
}

/// What the DM's switch shows for this device's history opt-in that it queued and the instance has not stored yet: the
/// last type 8 of the group's outbox that is queued or in flight (`Some(true)` for "on"), `None` when there is none.
/// The core's `history_opt_ins` knows a type 8 only once the instance stored it. A failed row is left out: the switch
/// shows the core's word again, so the person sees that the press did not take. Display only: the sharer reads any
/// unsent "off" as off, whatever its order or state (`history::share::withdraw_unsent`).
pub(crate) fn queued_opt_in(outbox: &[super::messages::OutboxRow]) -> Option<bool> {
    outbox
        .iter()
        .rev()
        .find(|r| r.kind == 8 && r.state != 2)
        .map(|r| r.body == "on")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: u8, kind: u64, members: Option<Vec<u8>>) -> Value {
        Value::Array(vec![
            Value::Bytes(vec![id; 16]),
            Value::Uint(kind),
            members.map_or(Value::Null, |m| {
                Value::Array(m.into_iter().map(|b| Value::Bytes(vec![b; 16])).collect())
            }),
        ])
    }

    #[test]
    fn decodes_the_list_and_refuses_other_kinds() {
        let raw = Value::Array(vec![row(1, 3, Some(vec![7, 8])), row(2, 4, None)]).encode();
        let rows = decode_dms(&raw).unwrap();
        assert_eq!(rows[0].members, vec![[7; 16], [8; 16]]);
        assert_eq!(rows[1].kind, 4);
        assert!(rows[1].members.is_empty());
        let bad = Value::Array(vec![row(1, 0, None)]).encode();
        assert!(decode_dms(&bad).is_err());
    }

    #[test]
    fn blocking_hides_the_pair_dm_and_unblocking_brings_it_back() {
        let me = UserId([1; 16]);
        let x = UserId([2; 16]);
        let y = UserId([3; 16]);
        let dm = |id: u8, kind: u8, members: Vec<UserId>| DmSummary {
            id: ChannelId([id; 16]),
            kind,
            members,
            deleted: Vec::new(),
            group: ChannelGroupState::Active,
        };
        let mut s = AppState::default();
        s.account.user_id = Some(me);
        s.dms.list = Some(vec![
            dm(0xa0, DM_KIND_PAIR, vec![me, x]),
            dm(0xb0, DM_KIND_GROUP, vec![me, x, y]),
            dm(0xc0, DM_KIND_PAIR, vec![me, y]),
        ]);
        let listed = |s: &AppState| listed_dms(s).map(|d| d.id.0[0]).collect::<Vec<_>>();
        assert_eq!(listed(&s), vec![0xa0, 0xb0, 0xc0]);
        s.blocked.insert(x);
        assert_eq!(
            listed(&s),
            vec![0xb0, 0xc0],
            "the pair DM with X leaves; the group DM stays"
        );
        s.blocked.remove(&x);
        assert_eq!(
            listed(&s),
            vec![0xa0, 0xb0, 0xc0],
            "unblocked: the pair DM is back"
        );
    }

    /// Part C wave 4: the core's opt-in rows decode strictly, and a member reads as opted in only with an "on" row.
    #[test]
    fn opt_ins_decode_and_read_as_off_unless_on() {
        let row = |u: u8, on: u64, seq: u64| {
            Value::Array(vec![
                Value::Bytes(vec![u; 16]),
                Value::Uint(on),
                Value::Uint(seq),
            ])
        };
        let raw = Value::Array(vec![row(1, 1, 9), row(2, 0, 4)]).encode();
        let rows = decode_opt_ins(&raw).unwrap();
        assert_eq!(
            rows,
            vec![
                OptIn {
                    user: UserId([1; 16]),
                    on: true,
                    seq: 9
                },
                OptIn {
                    user: UserId([2; 16]),
                    on: false,
                    seq: 4
                },
            ]
        );
        assert!(decode_opt_ins(&Value::Array(vec![row(1, 2, 9)]).encode()).is_err());
        let mut s = DmState::default();
        let dm = ChannelId([5; 16]);
        assert!(!s.opted_in(dm, Some(UserId([1; 16]))), "not read yet");
        s.opt_ins.insert(dm, rows);
        assert!(s.opted_in(dm, Some(UserId([1; 16]))));
        assert!(!s.opted_in(dm, Some(UserId([2; 16]))), "an off row");
        assert!(!s.opted_in(dm, Some(UserId([3; 16]))), "no row");
        assert!(!s.opted_in(dm, None), "no account");
    }

    #[test]
    fn the_peer_is_the_other_of_two() {
        let (me, other) = (UserId([1; 16]), UserId([2; 16]));
        let mut dm = DmSummary {
            id: ChannelId([9; 16]),
            kind: DM_KIND_PAIR,
            members: vec![me, other],
            deleted: Vec::new(),
            group: ChannelGroupState::None,
        };
        assert_eq!(dm.peer(Some(me)), Some(other));
        dm.kind = DM_KIND_GROUP;
        assert_eq!(dm.peer(Some(me)), None);
    }

    /// A row of three elements is an older instance's: nobody is called deleted without the instance's word.
    #[test]
    fn an_older_hosts_row_marks_nobody() {
        let raw = Value::Array(vec![row(1, 3, Some(vec![7, 8]))]).encode();
        assert!(decode_dms(&raw).unwrap()[0].deleted.is_empty());
    }

    #[test]
    fn a_row_marks_its_deleted_members() {
        let marked = |mark: Value| {
            let Value::Array(mut a) = row(1, 4, Some(vec![7, 8, 9])) else {
                unreachable!()
            };
            a.push(mark);
            decode_dms(&Value::Array(vec![Value::Array(a)]).encode())
        };
        let id = |n: u8| Value::Bytes(vec![n; 16]);
        let rows = marked(Value::Array(vec![id(7), id(9)])).unwrap();
        assert_eq!(rows[0].members.len(), 3);
        assert_eq!(rows[0].deleted, vec![[7; 16], [9; 16]]);
        assert!(marked(Value::Array(vec![])).unwrap()[0].deleted.is_empty());
        assert!(marked(Value::Uint(1)).is_err());
    }
}
