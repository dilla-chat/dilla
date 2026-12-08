//! `dms`: Task 13's slice of [`super::AppState`]: the DM list and the open DM.
//!
//! types.ts `DmSummary`, read from `GET /v1/dms` (routes.ts `listDms`) and named from the member lists the way
//! controller.ts `publishDms` names them. A DM's timeline is `AppState::timelines` under its channel id, as a channel's;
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
    /// The other members' names joined by ", " (this account's own name in a DM with itself).
    pub name: String,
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
}

/// routes.ts `listDms`: `[[channel_id, kind 3|4, members|null, ...]]`.
pub(crate) fn decode_dms(raw: &[u8]) -> Result<Vec<DmRow>, DecodeError> {
    Rows::of(raw)?
        .iter()
        .map(|row| {
            let a = at_least(row, 3)?;
            let kind = u53(&a[1])?;
            if kind != 3 && kind != 4 {
                return Err(DecodeError("dm kind"));
            }
            let members = match &a[2] {
                Value::Null => Vec::new(),
                Value::Array(list) => list.iter().map(bin16).collect::<Result<_, _>>()?,
                _ => return Err(DecodeError("dm members")),
            };
            Ok(DmRow {
                channel_id: bin16(&a[0])?,
                kind: kind as u8,
                members,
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

/// This device's history opt-in that it queued and the instance has not stored yet: the latest type 8 of the group's
/// outbox that is queued or in flight (`Some(true)` for "on"), `None` when there is none. The core's `history_opt_ins`
/// knows a type 8 only once the instance stored it, so until then this is the account's latest word. A failed row is
/// left out: the switch shows the core's word again, so the person sees that the press did not take.
pub(crate) fn queued_opt_in(outbox: &[super::messages::OutboxRow]) -> Option<bool> {
    outbox
        .iter()
        .rev()
        .find(|r| r.kind == 8 && r.state != 2)
        .map(|r| r.body == "on")
}

/// The DM's name (controller.ts `publishDms`): the other members' names joined by ", ", else `own_name` (a DM with
/// oneself).
pub fn dm_name(
    members: &[UserId],
    own: Option<UserId>,
    own_name: &str,
    name_of: impl Fn(UserId) -> String,
) -> String {
    let others: Vec<String> = members
        .iter()
        .filter(|m| Some(**m) != own)
        .map(|m| name_of(*m))
        .collect();
    if others.is_empty() {
        own_name.to_owned()
    } else {
        others.join(", ")
    }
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
            name: String::new(),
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

    /// The latest type 8 this device queued or has in flight is its word until the instance stores it; a failed one is
    /// not, and other rows never are.
    #[test]
    fn the_queued_opt_in_is_the_latest_unsent_type_8() {
        let row = |kind: u8, state: u8, body: &str| crate::state::messages::OutboxRow {
            msg_id: [0; 16],
            state,
            error: String::new(),
            created: 0,
            body: body.to_owned(),
            kind,
            reply_to: None,
            attachments: Vec::new(),
            blobs: Vec::new(),
        };
        assert_eq!(queued_opt_in(&[]), None);
        assert_eq!(queued_opt_in(&[row(0, 0, "off")]), None, "a post");
        assert_eq!(queued_opt_in(&[row(8, 0, "off")]), Some(false), "queued");
        assert_eq!(queued_opt_in(&[row(8, 1, "off")]), Some(false), "in flight");
        assert_eq!(queued_opt_in(&[row(8, 2, "off")]), None, "failed");
        assert_eq!(
            queued_opt_in(&[row(8, 0, "on"), row(8, 0, "off"), row(0, 0, "on")]),
            Some(false),
            "the latest type 8"
        );
        assert_eq!(
            queued_opt_in(&[row(8, 0, "off"), row(8, 1, "on"), row(8, 2, "off")]),
            Some(true),
            "the latest that is not failed"
        );
    }

    #[test]
    fn names_are_the_others_or_oneself() {
        let me = UserId([1; 16]);
        let name = |u: UserId| format!("u{}", u.0[0]);
        assert_eq!(
            dm_name(
                &[me, UserId([2; 16]), UserId([3; 16])],
                Some(me),
                "me",
                name
            ),
            "u2, u3"
        );
        assert_eq!(dm_name(&[me], Some(me), "me", name), "me");
        let dm = DmSummary {
            id: ChannelId([9; 16]),
            kind: DM_KIND_PAIR,
            members: vec![me, UserId([2; 16])],
            name: "u2".into(),
            group: ChannelGroupState::None,
        };
        assert_eq!(dm.peer(Some(me)), Some(UserId([2; 16])));
    }
}
