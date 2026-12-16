//! The call-state payload (protocol/04 § Call state payload, wire 10): the codec only. A sharer's
//! device sends it into the call group, upload class 6 under the `authenticated_data`
//! `"dilla call state v1"`, to tell the call the quality its screen share is published at.
//! `client::calls` carries it through call groups; the assets vector suite checks it.

use super::AssetError;
use crate::cbor::{Encoder, decode_strict};

/// The call-state payload's `v`.
pub const CALL_STATE_V: u64 = 1;
/// The kind of a share-quality call state.
pub const CALL_STATE_SHARE_QUALITY: u64 = 1;
/// The highest share height a receiver takes (8K's 4320, doubled).
pub const MAX_SHARE_HEIGHT: u32 = 8640;
/// The highest share rate a receiver takes.
pub const MAX_SHARE_FPS: u32 = 240;

/// `[v, kind, stream, height, fps, seq]`: kind 1 (share quality) is the only kind; `stream` is the
/// screen track's key, the 16-byte device id of the device that publishes it; `seq` is the
/// sender's own counter, which only grows, so a receiver keeps the newest state of a stream.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CallState {
    pub kind: u64,
    pub stream: [u8; 16],
    pub height: u32,
    pub fps: u32,
    pub seq: u64,
}

pub fn encode_call_state(c: &CallState) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(6)
        .uint(CALL_STATE_V)
        .uint(c.kind)
        .bytes(&c.stream)
        .uint(u64::from(c.height))
        .uint(u64::from(c.fps))
        .uint(c.seq);
    e.into_vec()
}

/// `E_CALL_STATE_STRUCTURE` for anything but a six-element deterministic array of `v` 1, kind 1,
/// a 16-byte `stream`, a height of 1 to [`MAX_SHARE_HEIGHT`], an fps of 1 to [`MAX_SHARE_FPS`]
/// and a uint `seq`.
pub fn decode_call_state(b: &[u8]) -> Result<CallState, AssetError> {
    let (v, kind, stream, height, fps, seq) = decode_strict(b, |d| {
        d.array(6)?;
        Ok((
            d.uint()?,
            d.uint()?,
            d.bytes_exact::<16>()?,
            d.uint()?,
            d.uint()?,
            d.uint()?,
        ))
    })
    .map_err(|_| AssetError::CallState)?;
    if v != CALL_STATE_V
        || kind != CALL_STATE_SHARE_QUALITY
        || !(1..=u64::from(MAX_SHARE_HEIGHT)).contains(&height)
        || !(1..=u64::from(MAX_SHARE_FPS)).contains(&fps)
    {
        return Err(AssetError::CallState);
    }
    Ok(CallState {
        kind,
        stream,
        height: height as u32,
        fps: fps as u32,
        seq,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quality() -> CallState {
        CallState {
            kind: 1,
            stream: [7; 16],
            height: 1080,
            fps: 60,
            seq: 1_765_620_003_000,
        }
    }

    #[test]
    fn a_call_state_round_trips() {
        let c = quality();
        let b = encode_call_state(&c);
        assert_eq!(&b[..3], &[0x86, 0x01, 0x01], "[v = 1, kind = 1, ...]");
        assert_eq!(decode_call_state(&b), Ok(c));
    }

    #[test]
    fn garbage_is_refused() {
        let good = encode_call_state(&quality());
        let mut trailing = good.clone();
        trailing.push(0);
        let at = |c: CallState| encode_call_state(&c);
        let raw = |v: u64, stream: &[u8]| {
            let mut e = Encoder::new();
            e.array(6)
                .uint(v)
                .uint(1)
                .bytes(stream)
                .uint(1080)
                .uint(60)
                .uint(1);
            e.into_vec()
        };
        let five = {
            let mut e = Encoder::new();
            e.array(5)
                .uint(1)
                .uint(1)
                .bytes(&[7; 16])
                .uint(1080)
                .uint(60);
            e.into_vec()
        };
        let cases: Vec<Vec<u8>> = vec![
            vec![],
            vec![0xff],
            good[..good.len() - 1].to_vec(),
            trailing,
            five,
            raw(2, &[7; 16]),
            raw(1, &[7; 15]),
            // The play payload's shape is not a call state.
            vec![0xa1, 0x01, 0x01],
            at(CallState {
                kind: 2,
                ..quality()
            }),
            at(CallState {
                height: 8641,
                ..quality()
            }),
            at(CallState {
                fps: 241,
                ..quality()
            }),
            at(CallState {
                height: 0,
                ..quality()
            }),
            at(CallState {
                fps: 0,
                ..quality()
            }),
        ];
        for (i, c) in cases.iter().enumerate() {
            assert_eq!(
                decode_call_state(c),
                Err(AssetError::CallState),
                "case {i}: {c:02x?}"
            );
        }
        assert_eq!(AssetError::CallState.code(), "E_CALL_STATE_STRUCTURE");
    }

    #[test]
    fn the_limits_are_taken() {
        let c = CallState {
            height: MAX_SHARE_HEIGHT,
            fps: MAX_SHARE_FPS,
            seq: u64::MAX,
            ..quality()
        };
        assert_eq!(decode_call_state(&encode_call_state(&c)), Ok(c));
    }
}
