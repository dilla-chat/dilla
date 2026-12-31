//! The ordering half of the engine (engine.ts `throughOf`, `frameJob`'s row building, channel.ts `welcomeFrame`): how a
//! live frame or a catch-up page becomes the `group_apply(handshakes, messages, through)` call the core orders and
//! de-duplicates by seq. Pure functions, unit-tested against engine.test.ts's cases.

use crate::gateway::frames::{Frame, Op, Value};

use super::value::{DecodeError, arr, at_least, bin16, opt, uint};
use crate::features::call_chat::ChatText;

/// engine.ts `SYNC`.
pub const HANDSHAKE_PAGE: usize = 512;
pub const MESSAGE_PAGE: usize = 256;

/// routes.ts `PageInfo`: a page's row count and its last row's seq.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageInfo {
    pub count: usize,
    pub last_seq: Option<u64>,
}

/// engine.ts `throughOf`: how far a catch-up step may apply. A full page bounds the step at its own last row (more may
/// follow); a short message page lets the handshakes' carry from the previous step raise it, and a short handshake page
/// is bounded by the messages, so a handshake is never applied past a message the server still has to send.
pub fn through_of(ms: PageInfo, hs: PageInfo, carry: Option<u64>) -> u64 {
    let m = ms.last_seq.unwrap_or(0);
    let h = hs.last_seq.unwrap_or(0);
    let bound_m = if ms.count == MESSAGE_PAGE {
        m
    } else {
        m.max(carry.unwrap_or(0))
    };
    let bound_h = if hs.count == HANDSHAKE_PAGE {
        h
    } else {
        h.max(m)
    };
    bound_m.min(bound_h)
}

/// What a live frame hands the core: one handshake row or one message row, encoded as a one-row page, and its seq.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveRow {
    pub seq: u64,
    /// The epoch the group is at with this row: the row's own, or the next one after a commit.
    pub epoch: u64,
    pub handshakes: Vec<u8>,
    pub messages: Vec<u8>,
}

fn empty() -> Vec<u8> {
    Value::Array(Vec::new()).encode()
}

/// engine.ts `frameJob`'s shape checks and row building. A `handshake` (op 16) payload is
/// `[seq, epoch, kind, sender_leaf|null, mls_message]` and becomes the handshake page `[payload]`. A `message.ct` (op 19)
/// payload is `[seq, epoch, sender_device, mls_message, msg_hash, recv_ts]` (a 7th element, the upload class 0, 1 or
/// null, since web3.7, and 2 since wire 7) and becomes the message row `[seq, epoch, sender, ct, null, hash, recv_ts,
/// 0(, class)]`.
pub fn live_row(f: &Frame) -> Result<LiveRow, DecodeError> {
    let p = &f.payload;
    if f.op == Op::HANDSHAKE {
        if p.len() != 5 {
            return Err(DecodeError("a handshake has 5 elements"));
        }
        let seq = uint(&p[0])?;
        // The kinds: 0 a proposal, 1 a commit, 2 an external commit.
        let epoch = uint(&p[1])?.saturating_add(u64::from(matches!(uint(&p[2])?, 1 | 2)));
        if !matches!(p[3], Value::Null) {
            uint(&p[3])?;
        }
        p[4].as_bytes().ok_or(DecodeError("handshake message"))?;
        return Ok(LiveRow {
            seq,
            epoch,
            handshakes: Value::Array(vec![Value::Array(p.clone())]).encode(),
            messages: empty(),
        });
    }
    if f.op != Op::MESSAGE_CT {
        return Err(DecodeError("not a group row"));
    }
    if p.len() != 6 && p.len() != 7 {
        return Err(DecodeError("message.ct has 6 or 7 elements"));
    }
    let seq = uint(&p[0])?;
    let epoch = uint(&p[1])?;
    if p[2].as_bytes().is_none_or(|b| b.len() != 16)
        || p[3].as_bytes().is_none()
        || p[4].as_bytes().is_none_or(|b| b.len() != 32)
    {
        return Err(DecodeError("message.ct fields"));
    }
    uint(&p[5])?;
    let mut row = vec![
        p[0].clone(),
        p[1].clone(),
        p[2].clone(),
        p[3].clone(),
        Value::Null,
        p[4].clone(),
        p[5].clone(),
        Value::Uint(0),
    ];
    if let Some(class) = p.get(6) {
        // 3 to 5 (wire 8): sound plays and stops in a call group, asset messages; 6 (wire 10): a call state; the core
        // decides them.
        if !matches!(class, Value::Null | Value::Uint(0..=6)) {
            return Err(DecodeError("class is 0 to 6 or null"));
        }
        row.push(class.clone());
    }
    Ok(LiveRow {
        seq,
        epoch,
        handshakes: empty(),
        messages: Value::Array(vec![Value::Array(row)]).encode(),
    })
}

/// channel.ts `welcomeFrame`: a `welcome` (op 20) payload `[id, epoch, seq, blob, tree, hash]` as the one-row welcomes
/// page `[[id, group_id, epoch, seq, blob, tree, hash]]`.
pub fn welcome_page(f: &Frame) -> Result<Vec<u8>, DecodeError> {
    let g = f.group_id.ok_or(DecodeError("a welcome names its group"))?;
    let p = arr_of(&f.payload, 6)?;
    uint(&p[0])?;
    uint(&p[1])?;
    uint(&p[2])?;
    p[3].as_bytes().ok_or(DecodeError("welcome blob"))?;
    p[4].as_bytes().ok_or(DecodeError("welcome tree"))?;
    if p[5].as_bytes().is_none_or(|b| b.len() != 32) {
        return Err(DecodeError("welcome hash"));
    }
    Ok(Value::Array(vec![Value::Array(vec![
        p[0].clone(),
        Value::Bytes(g.to_vec()),
        p[1].clone(),
        p[2].clone(),
        p[3].clone(),
        p[4].clone(),
        p[5].clone(),
    ])])
    .encode())
}

fn arr_of(p: &[Value], n: usize) -> Result<&[Value], DecodeError> {
    if p.len() == n {
        Ok(p)
    } else {
        Err(DecodeError("wrong payload length"))
    }
}

/// core-port.ts `ApplyResult`: `[state, epoch, next_seq, new_seqs, proposals_pending, flags]` (flags: 1 the epoch changed,
/// 2 an own upload was adopted). Wire 8 appends, for an assets group, a seventh element (its catalog changes,
/// [`AssetsApply`]) and, for a person's call group, a null seventh and an eighth (the accepted plays, [`PlayRow`]). Both
/// are optional: every other group's result keeps its six elements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApplyResult {
    pub state: u8,
    pub epoch: u64,
    pub next_seq: u64,
    pub new_seqs: Vec<u64>,
    pub proposals_pending: u64,
    pub epoch_changed: bool,
    pub own_adopted: bool,
    /// Element 6: an assets group's changes.
    pub assets: Option<AssetsApply>,
    /// Element 7: a call group's accepted plays and stops.
    pub plays: Option<Vec<PlayRow>>,
    /// Element 8 (wire 10): a call group's accepted call states.
    pub call_states: Option<Vec<CallStateRow>>,
}

/// One accepted call state of a call group (wire 10), by its kind:
/// - kind 1, `[sender_user, sender_device, 1, stream, height, fps, seq, recv_ts]`: a share's quality, which the core
///   accepted only from the stream's owner;
/// - kind 2, `[sender_user, sender_device, 2, streams, seq, recv_ts]`: the streams the sender watches;
/// - kind 3, `[sender_user, sender_device, 3, line, text, seq, recv_ts, log_seq]`: a line of the call's chat.
///
/// `seq` is the sender's own counter. What it does is the share quality, watching and call chat areas' to decide. Its
/// `Debug` names no sender: it may be somebody's line.
#[derive(Clone, PartialEq, Eq)]
pub struct CallStateRow {
    pub sender_user: [u8; 16],
    pub sender_device: [u8; 16],
    pub body: CallStateBody,
    /// The sender's counter: it only grows, so a stream's (or a watcher's) newest call state wins.
    pub seq: u64,
    pub recv_ts: u64,
}

impl std::fmt::Debug for CallStateRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallStateRow")
            .field("body", &self.body)
            .finish_non_exhaustive()
    }
}

/// What a call state says ([`CallStateRow`]).
#[derive(Clone, PartialEq, Eq)]
pub enum CallStateBody {
    /// Kind 1: the screen stream's device, and the quality it is published at.
    Quality {
        stream: [u8; 16],
        height: u64,
        fps: u64,
    },
    /// Kind 2: the screen streams (their devices) the sender is watching, at most 16.
    Watching { streams: Vec<[u8; 16]> },
    /// Kind 3: a line of the call's chat, and its place in the group's log.
    Chat {
        line: [u8; 16],
        text: ChatText,
        log_seq: u64,
    },
}

impl std::fmt::Debug for CallStateBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Quality { .. } => "Quality",
            Self::Watching { .. } => "Watching",
            Self::Chat { .. } => "Chat",
        })
    }
}

impl CallStateRow {
    fn read(v: &Value) -> Result<Self, DecodeError> {
        let a = v.as_array().ok_or(DecodeError("a call state"))?;
        match a.get(2).map(uint).transpose()? {
            Some(1) => {
                let a = arr(v, 8)?;
                let height = uint(&a[4])?;
                let fps = uint(&a[5])?;
                if height > 8640 || fps > 240 {
                    return Err(DecodeError("a call state's quality is out of range"));
                }
                Ok(Self {
                    sender_user: bin16(&a[0])?,
                    sender_device: bin16(&a[1])?,
                    body: CallStateBody::Quality {
                        stream: bin16(&a[3])?,
                        height,
                        fps,
                    },
                    seq: uint(&a[6])?,
                    recv_ts: uint(&a[7])?,
                })
            }
            Some(2) => {
                let a = arr(v, 6)?;
                let streams = a[3].as_array().ok_or(DecodeError("watched streams"))?;
                if streams.len() > crate::features::watching::MAX_STREAMS {
                    return Err(DecodeError("too many watched streams"));
                }
                Ok(Self {
                    sender_user: bin16(&a[0])?,
                    sender_device: bin16(&a[1])?,
                    body: CallStateBody::Watching {
                        streams: streams.iter().map(bin16).collect::<Result<_, _>>()?,
                    },
                    seq: uint(&a[4])?,
                    recv_ts: uint(&a[5])?,
                })
            }
            Some(3) => {
                let a = arr(v, 8)?;
                let text = a[4].as_text().ok_or(DecodeError("a line's text"))?;
                Ok(Self {
                    sender_user: bin16(&a[0])?,
                    sender_device: bin16(&a[1])?,
                    body: CallStateBody::Chat {
                        line: bin16(&a[3])?,
                        text: ChatText::new(text.to_owned()),
                        log_seq: uint(&a[7])?,
                    },
                    seq: uint(&a[5])?,
                    recv_ts: uint(&a[6])?,
                })
            }
            _ => Err(DecodeError("a call state's kind")),
        }
    }
}

/// An assets group's apply element (the core's `ApplyAssets`): `[community, added, hint_remove, requests,
/// snapshot_seen_epoch|null, needs_history, removes]`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetsApply {
    pub community: [u8; 16],
    /// The `asset_id`s accepted into the catalog.
    pub added: Vec<[u8; 16]>,
    /// A remove hint was read: the reference list is read again.
    pub hint_remove: bool,
    /// The devices whose snapshot requests were read (the core schedules the answer).
    pub requests: Vec<[u8; 16]>,
    pub snapshot_seen_epoch: Option<u64>,
    /// The uploaders whose device-list history the core needs to judge parked records.
    pub needs_history: Vec<[u8; 16]>,
    /// `(asset, sender_user)` of each remove hint of a sound: who says it is gone. The list decides whether it is.
    pub removes: Vec<([u8; 16], [u8; 16])>,
}

/// One accepted play or stop of a call group: `[sender_user, sender_device, op, play_id, asset_id|null, recv_ts,
/// community_id]`. Whether it is played is the app's to decide (`features::soundboard::gate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlayRow {
    pub sender_user: [u8; 16],
    pub sender_device: [u8; 16],
    /// 0 play, 1 stop.
    pub op: u8,
    pub play_id: [u8; 16],
    pub asset: Option<[u8; 16]>,
    /// The instance's receive time, Unix seconds.
    pub recv_ts: u64,
    pub community: [u8; 16],
}

fn ids(v: &Value) -> Result<Vec<[u8; 16]>, DecodeError> {
    v.as_array()
        .ok_or(DecodeError("a list of ids"))?
        .iter()
        .map(bin16)
        .collect()
}

impl AssetsApply {
    fn read(v: &Value) -> Result<Self, DecodeError> {
        let a = arr(v, 7)?;
        let hint = uint(&a[2])?;
        if hint > 1 {
            return Err(DecodeError("hint_remove is 0 or 1"));
        }
        Ok(Self {
            community: bin16(&a[0])?,
            added: ids(&a[1])?,
            hint_remove: hint == 1,
            requests: ids(&a[3])?,
            snapshot_seen_epoch: opt(&a[4], uint)?,
            needs_history: ids(&a[5])?,
            removes: a[6]
                .as_array()
                .ok_or(DecodeError("a list of removes"))?
                .iter()
                .map(|r| {
                    let r = arr(r, 2)?;
                    Ok((bin16(&r[0])?, bin16(&r[1])?))
                })
                .collect::<Result<_, _>>()?,
        })
    }
}

impl PlayRow {
    fn read(v: &Value) -> Result<Self, DecodeError> {
        let a = arr(v, 7)?;
        let op = uint(&a[2])?;
        let asset = opt(&a[4], bin16)?;
        if op > 1 || (op == 0) != asset.is_some() {
            return Err(DecodeError("a play names its sound, a stop none"));
        }
        Ok(Self {
            sender_user: bin16(&a[0])?,
            sender_device: bin16(&a[1])?,
            op: op as u8,
            play_id: bin16(&a[3])?,
            asset,
            recv_ts: uint(&a[5])?,
            community: bin16(&a[6])?,
        })
    }
}

impl ApplyResult {
    pub fn decode(raw: &[u8]) -> Result<Self, DecodeError> {
        let v = super::value::decode(raw)?;
        let a = at_least(&v, 6)?;
        if a.len() > 9 {
            return Err(DecodeError("an apply result has 6 to 9 elements"));
        }
        let state = uint(&a[0])?;
        if state > 4 {
            return Err(DecodeError("group state"));
        }
        let flags = uint(&a[5])?;
        let assets = match a.get(6) {
            None => None,
            Some(v) => opt(v, AssetsApply::read)?,
        };
        let plays = match a.get(7) {
            None => None,
            Some(v) => Some(
                v.as_array()
                    .ok_or(DecodeError("plays"))?
                    .iter()
                    .map(PlayRow::read)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        };
        let call_states = match a.get(8) {
            None => None,
            Some(v) => Some(
                v.as_array()
                    .ok_or(DecodeError("call states"))?
                    .iter()
                    .map(CallStateRow::read)
                    .collect::<Result<Vec<_>, _>>()?,
            ),
        };
        Ok(Self {
            assets,
            plays,
            call_states,
            state: state as u8,
            epoch: uint(&a[1])?,
            next_seq: uint(&a[2])?,
            new_seqs: a[3]
                .as_array()
                .ok_or(DecodeError("new seqs"))?
                .iter()
                .map(uint)
                .collect::<Result<_, _>>()?,
            proposals_pending: super::value::u53(&a[4])?,
            epoch_changed: flags & 1 != 0,
            own_adopted: flags & 2 != 0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(count: usize, last: Option<u64>) -> PageInfo {
        PageInfo {
            count,
            last_seq: last,
        }
    }

    #[test]
    fn through_follows_engine_ts() {
        // Both pages short: everything served is applied (the handshakes bounded by the messages' last seq).
        assert_eq!(through_of(p(3, Some(12)), p(1, Some(10)), None), 12);
        // A handshake past the last message waits for the next step, which the carry then lets through.
        assert_eq!(through_of(p(1, Some(5)), p(1, Some(9)), None), 5);
        assert_eq!(through_of(p(0, None), p(1, Some(9)), Some(9)), 9);
        // A full message page: never past its own last row.
        assert_eq!(
            through_of(p(MESSAGE_PAGE, Some(300)), p(1, Some(400)), None),
            300
        );
        // A full handshake page: never past its last row, even when messages go further.
        assert_eq!(
            through_of(p(2, Some(900)), p(HANDSHAKE_PAGE, Some(700)), None),
            700
        );
        // An empty message page after a step whose handshakes went further: the carry lets the next step finish them.
        assert_eq!(through_of(p(0, None), p(0, None), Some(42)), 0);
        assert_eq!(through_of(p(0, None), p(1, Some(43)), Some(42)), 42);
        // Nothing at all.
        assert_eq!(through_of(p(0, None), p(0, None), None), 0);
    }

    fn frame(op: u8, payload: Vec<Value>) -> Frame {
        Frame {
            op,
            n: 7,
            group_id: Some([3; 16]),
            payload,
        }
    }

    #[test]
    fn message_frames_become_one_message_row() {
        let base = vec![
            Value::Uint(5),
            Value::Uint(2),
            Value::Bytes(vec![9; 16]),
            Value::Bytes(vec![1, 2, 3]),
            Value::Bytes(vec![4; 32]),
            Value::Uint(1_700_000_000),
        ];
        let row = live_row(&frame(Op::MESSAGE_CT, base.clone())).unwrap();
        assert_eq!((row.seq, row.epoch), (5, 2));
        assert_eq!(row.handshakes, Value::Array(vec![]).encode());
        let want = Value::Array(vec![Value::Array(vec![
            Value::Uint(5),
            Value::Uint(2),
            Value::Bytes(vec![9; 16]),
            Value::Bytes(vec![1, 2, 3]),
            Value::Null,
            Value::Bytes(vec![4; 32]),
            Value::Uint(1_700_000_000),
            Value::Uint(0),
        ])]);
        assert_eq!(row.messages, want.encode());
        // The web3.7 class rides along as the row's 9th element; anything but 0, 1, 2 (wire 7's history envelope) or
        // null is refused.
        let mut seven = base.clone();
        seven.push(Value::Uint(1));
        let row = live_row(&frame(Op::MESSAGE_CT, seven.clone())).unwrap();
        assert_eq!(
            Value::decode(&row.messages).unwrap().as_array().unwrap()[0]
                .as_array()
                .unwrap()
                .len(),
            9
        );
        seven[6] = Value::Uint(2);
        assert!(live_row(&frame(Op::MESSAGE_CT, seven.clone())).is_ok());
        // Wire 8: 3 to 5 reach the core, which decides them; wire 10: 6 too; 7 names no class.
        seven[6] = Value::Uint(5);
        assert!(live_row(&frame(Op::MESSAGE_CT, seven.clone())).is_ok());
        seven[6] = Value::Uint(6);
        assert!(live_row(&frame(Op::MESSAGE_CT, seven.clone())).is_ok());
        seven[6] = Value::Uint(7);
        assert!(live_row(&frame(Op::MESSAGE_CT, seven)).is_err());
        let mut short = base;
        short[4] = Value::Bytes(vec![4; 31]);
        assert!(live_row(&frame(Op::MESSAGE_CT, short)).is_err());
    }

    #[test]
    fn handshake_frames_become_one_handshake_row() {
        let payload = vec![
            Value::Uint(8),
            Value::Uint(3),
            Value::Uint(1),
            Value::Null,
            Value::Bytes(vec![7; 10]),
        ];
        let row = live_row(&frame(Op::HANDSHAKE, payload.clone())).unwrap();
        assert_eq!((row.seq, row.epoch), (8, 4), "past its commit");
        let mut proposal = payload.clone();
        proposal[2] = Value::Uint(0);
        let proposal = live_row(&frame(Op::HANDSHAKE, proposal)).unwrap();
        assert_eq!(proposal.epoch, 3);
        assert_eq!(row.messages, Value::Array(vec![]).encode());
        assert_eq!(
            row.handshakes,
            Value::Array(vec![Value::Array(payload)]).encode()
        );
    }

    #[test]
    fn apply_results_read_their_flags() {
        let raw = Value::Array(vec![
            Value::Uint(2),
            Value::Uint(4),
            Value::Uint(11),
            Value::Array(vec![Value::Uint(9), Value::Uint(10)]),
            Value::Uint(0),
            Value::Uint(3),
        ])
        .encode();
        let r = ApplyResult::decode(&raw).unwrap();
        assert_eq!(
            (r.state, r.epoch, r.next_seq, r.new_seqs.clone()),
            (2, 4, 11, vec![9, 10])
        );
        assert!(r.epoch_changed && r.own_adopted);
    }

    /// Pre-flight F21 and Task 8: a six-element result still decodes with neither element; an assets group's seventh
    /// and a call group's null seventh with its eighth are read; fewer than six elements, or a malformed seventh or
    /// eighth, do not.
    #[test]
    fn apply_result_reads_assets_and_plays() {
        let six = || {
            vec![
                Value::Uint(2),
                Value::Uint(4),
                Value::Uint(11),
                Value::Array(vec![Value::Uint(9)]),
                Value::Uint(0),
                Value::Uint(1),
            ]
        };
        let r = ApplyResult::decode(&Value::Array(six()).encode()).unwrap();
        assert_eq!((r.assets.clone(), r.plays.clone()), (None, None));

        let mut seven = six();
        seven.push(Value::Array(vec![
            Value::Bytes(vec![0x11; 16]),
            Value::Array(vec![Value::Bytes(vec![0x22; 16])]),
            Value::Uint(1),
            Value::Array(vec![Value::Bytes(vec![0x33; 16])]),
            Value::Uint(7),
            Value::Array(vec![Value::Bytes(vec![0x44; 16])]),
            Value::Array(vec![Value::Array(vec![
                Value::Bytes(vec![0x55; 16]),
                Value::Bytes(vec![0x66; 16]),
            ])]),
        ]));
        let r = ApplyResult::decode(&Value::Array(seven).encode()).unwrap();
        assert_eq!(
            (r.state, r.epoch, r.next_seq, r.new_seqs.clone()),
            (2, 4, 11, vec![9])
        );
        assert!(r.epoch_changed && !r.own_adopted);
        assert_eq!(
            r.assets,
            Some(AssetsApply {
                community: [0x11; 16],
                added: vec![[0x22; 16]],
                hint_remove: true,
                requests: vec![[0x33; 16]],
                snapshot_seen_epoch: Some(7),
                needs_history: vec![[0x44; 16]],
                removes: vec![([0x55; 16], [0x66; 16])],
            })
        );
        assert_eq!(r.plays, None);

        let play = |op: u64, asset: Value| {
            Value::Array(vec![
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![2; 16]),
                Value::Uint(op),
                Value::Bytes(vec![3; 16]),
                asset,
                Value::Uint(1_700_000_000),
                Value::Bytes(vec![5; 16]),
            ])
        };
        let mut eight = six();
        eight.push(Value::Null);
        eight.push(Value::Array(vec![
            play(0, Value::Bytes(vec![4; 16])),
            play(1, Value::Null),
        ]));
        let r = ApplyResult::decode(&Value::Array(eight).encode()).unwrap();
        assert_eq!(r.assets, None);
        let plays = r.plays.unwrap();
        assert_eq!(plays.len(), 2);
        assert_eq!(plays[0].asset, Some([4; 16]));
        assert_eq!((plays[1].op, plays[1].asset), (1, None));
        assert_eq!(plays[0].recv_ts, 1_700_000_000);
        assert_eq!(plays[0].community, [5; 16]);

        // A play without its sound is refused, and so is a short seventh element.
        let mut bad = six();
        bad.push(Value::Null);
        bad.push(Value::Array(vec![play(0, Value::Null)]));
        assert!(ApplyResult::decode(&Value::Array(bad).encode()).is_err());
        let mut short_assets = six();
        short_assets.push(Value::Array(vec![Value::Bytes(vec![0x11; 16])]));
        assert!(ApplyResult::decode(&Value::Array(short_assets).encode()).is_err());
        let mut five = six();
        five.pop();
        assert!(ApplyResult::decode(&Value::Array(five).encode()).is_err());
    }

    /// Wire 10: a call group's ninth element, its call states, after the null seventh and the plays; a malformed one,
    /// and a tenth element, are refused.
    #[test]
    fn apply_result_reads_call_states() {
        let base = || {
            vec![
                Value::Uint(2),
                Value::Uint(4),
                Value::Uint(11),
                Value::Array(vec![]),
                Value::Uint(0),
                Value::Uint(0),
                Value::Null,
                Value::Array(vec![]),
            ]
        };
        let state = |height: u64| {
            Value::Array(vec![
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![2; 16]),
                Value::Uint(1),
                Value::Bytes(vec![2; 16]),
                Value::Uint(height),
                Value::Uint(60),
                Value::Uint(1_765_620_003_000),
                Value::Uint(1_700_000_000),
            ])
        };
        let r = ApplyResult::decode(&Value::Array(base()).encode()).unwrap();
        assert_eq!(r.call_states, None);
        let mut nine = base();
        nine.push(Value::Array(vec![state(1080)]));
        let r = ApplyResult::decode(&Value::Array(nine.clone()).encode()).unwrap();
        assert_eq!(r.plays, Some(vec![]));
        assert_eq!(
            r.call_states,
            Some(vec![CallStateRow {
                sender_user: [1; 16],
                sender_device: [2; 16],
                body: CallStateBody::Quality {
                    stream: [2; 16],
                    height: 1080,
                    fps: 60,
                },
                seq: 1_765_620_003_000,
                recv_ts: 1_700_000_000,
            }])
        );
        // Kind 2, a watched set: `[sender_user, sender_device, 2, streams, seq, recv_ts]`.
        let watching = |streams: Vec<Value>, len: usize| {
            let mut w = vec![
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![2; 16]),
                Value::Uint(2),
                Value::Array(streams),
                Value::Uint(7),
                Value::Uint(1_700_000_000),
            ];
            w.resize(len, Value::Uint(0));
            Value::Array(w)
        };
        let mut kind2 = base();
        kind2.push(Value::Array(vec![watching(
            vec![Value::Bytes(vec![3; 16]), Value::Bytes(vec![4; 16])],
            6,
        )]));
        let r = ApplyResult::decode(&Value::Array(kind2).encode()).unwrap();
        assert_eq!(
            r.call_states,
            Some(vec![CallStateRow {
                sender_user: [1; 16],
                sender_device: [2; 16],
                body: CallStateBody::Watching {
                    streams: vec![[3; 16], [4; 16]],
                },
                seq: 7,
                recv_ts: 1_700_000_000,
            }])
        );
        // Kind 3, a line: `[sender_user, sender_device, 3, line, text, seq, recv_ts, log_seq]`.
        let line = |text: Value, len: usize| {
            let mut l = vec![
                Value::Bytes(vec![1; 16]),
                Value::Bytes(vec![2; 16]),
                Value::Uint(3),
                Value::Bytes(vec![5; 16]),
                text,
                Value::Uint(7),
                Value::Uint(1_700_000_000),
                Value::Uint(42),
            ];
            l.truncate(len);
            Value::Array(l)
        };
        let supper = || Value::Text("supper is ready".into());
        let mut kind3 = base();
        kind3.push(Value::Array(vec![line(supper(), 8), state(720)]));
        let r = ApplyResult::decode(&Value::Array(kind3).encode()).unwrap();
        let rows = r.call_states.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows[0],
            CallStateRow {
                sender_user: [1; 16],
                sender_device: [2; 16],
                body: CallStateBody::Chat {
                    line: [5; 16],
                    text: ChatText::new("supper is ready".into()),
                    log_seq: 42,
                },
                seq: 7,
                recv_ts: 1_700_000_000,
            }
        );
        for bad in [
            line(supper(), 7),
            line(Value::Uint(1), 8),
            watching(vec![Value::Bytes(vec![3; 15])], 6),
            watching(vec![], 8),
            watching(vec![Value::Bytes(vec![3; 16]); 17], 6),
        ] {
            let mut b = base();
            b.push(Value::Array(vec![bad]));
            assert!(ApplyResult::decode(&Value::Array(b).encode()).is_err());
        }
        let mut bad = base();
        bad.push(Value::Array(vec![Value::Array(vec![Value::Uint(1)])]));
        assert!(ApplyResult::decode(&Value::Array(bad).encode()).is_err());
        let mut tall = base();
        tall.push(Value::Array(vec![state(70_000)]));
        assert!(ApplyResult::decode(&Value::Array(tall).encode()).is_err());
        nine.push(Value::Null);
        assert!(ApplyResult::decode(&Value::Array(nine).encode()).is_err());
    }
}
