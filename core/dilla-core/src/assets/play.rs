//! The play payload (protocol/04 § Play payload): the codec only. The assets vector suite checks
//! it here; Task 4 carries it through call groups.

use super::AssetError;
use crate::cbor::{Encoder, decode_strict};

/// The play payload's `v`.
pub const PLAY_V: u64 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PlayOp {
    /// Op 0, upload class 3.
    Play,
    /// Op 1, upload class 4.
    Stop,
}

impl PlayOp {
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Play => 0,
            Self::Stop => 1,
        }
    }

    /// The upload class a payload of this op travels as (protocol/02 § Upload class).
    pub const fn upload_class(self) -> u64 {
        match self {
            Self::Play => 3,
            Self::Stop => 4,
        }
    }
}

/// `[v, op, play_id, asset_id, sent_ms]`: a play names its asset, a stop names none.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PlayPayload {
    pub op: PlayOp,
    pub play_id: [u8; 16],
    pub asset_id: Option<[u8; 16]>,
    pub sent_ms: u64,
}

pub fn encode_play(p: &PlayPayload) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(5)
        .uint(PLAY_V)
        .uint(u64::from(p.op.as_u8()))
        .bytes(&p.play_id)
        .opt_bytes(p.asset_id.as_ref().map(|a| a.as_slice()))
        .uint(p.sent_ms);
    e.into_vec()
}

/// `E_PLAY_STRUCTURE` for anything but a five-element deterministic array of `v` 1, an op of 0
/// with a 16-byte `asset_id` or of 1 with a null one, a 16-byte `play_id` and a uint `sent_ms`.
pub fn decode_play(b: &[u8]) -> Result<PlayPayload, AssetError> {
    decode_strict(b, |d| {
        d.array(5)?;
        let v = d.uint()?;
        let op = d.uint()?;
        let play_id = d.bytes_exact::<16>()?;
        let asset_id = d.opt_bytes_exact::<16>()?;
        let sent_ms = d.uint()?;
        Ok((v, op, play_id, asset_id, sent_ms))
    })
    .map_err(|_| AssetError::Play)
    .and_then(|(v, op, play_id, asset_id, sent_ms)| {
        let op = match (v, op, asset_id.is_some()) {
            (PLAY_V, 0, true) => PlayOp::Play,
            (PLAY_V, 1, false) => PlayOp::Stop,
            _ => return Err(AssetError::Play),
        };
        Ok(PlayPayload {
            op,
            play_id,
            asset_id,
            sent_ms,
        })
    })
}
