//! The call-state payload (protocol/04 § Call state payload, wire 10): the codec only. A sharer's
//! device sends it into the call group, upload class 6 under the `authenticated_data`
//! `"dilla call state v1"`, to tell the call the quality its screen share is published at.
//! `client::calls` carries it through call groups.

use crate::cbor::{CborError, Decoder, Encoder, decode_strict};

/// The kind of a share-quality call state.
pub const CALL_STATE_SHARE_QUALITY: u64 = 1;
/// The highest share height a receiver takes (8K's 4320, doubled).
pub const MAX_SHARE_HEIGHT: u32 = 8640;
/// The highest share rate a receiver takes.
pub const MAX_SHARE_FPS: u32 = 240;

/// `{1: kind, 2: stream, 3: height, 4: fps}`: kind 1 (share quality) is the only kind; `stream` is
/// the screen track's key, the 16-byte device id of the device that publishes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CallState {
    pub kind: u64,
    pub stream: [u8; 16],
    pub height: u32,
    pub fps: u32,
}

/// Why a call-state payload is refused: the receiver drops it whole, silently.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CallStateError;

/// A deterministic map of four pairs, its uint keys ascending.
pub fn encode_call_state(c: &CallState) -> Vec<u8> {
    let mut e = Encoder::new();
    e.map(4)
        .uint(1)
        .uint(c.kind)
        .uint(2)
        .bytes(&c.stream)
        .uint(3)
        .uint(u64::from(c.height))
        .uint(4)
        .uint(u64::from(c.fps));
    e.into_vec()
}

/// Refused: anything but one deterministic map whose keys are uints in strictly ascending order;
/// a missing key 1 to 4; a kind other than 1; a `stream` that is not 16 bytes; a height of 0 or
/// above [`MAX_SHARE_HEIGHT`]; an fps of 0 or above [`MAX_SHARE_FPS`]. Any other key is skipped
/// with its value (a value that is itself a map is still refused).
pub fn decode_call_state(b: &[u8]) -> Result<CallState, CallStateError> {
    let (kind, stream, height, fps) = decode_strict(b, |d: &mut Decoder<'_>| {
        let n = d.map_len()?;
        let (mut kind, mut stream, mut height, mut fps) = (None, None, None, None);
        let mut last: Option<u64> = None;
        for _ in 0..n {
            let key = d.uint()?;
            if last.is_some_and(|l| key <= l) {
                return Err(CborError::MapKeyOrder);
            }
            last = Some(key);
            match key {
                1 => kind = Some(d.uint()?),
                2 => stream = Some(d.bytes_exact::<16>()?),
                3 => height = Some(d.uint()?),
                4 => fps = Some(d.uint()?),
                _ => {
                    d.skip()?;
                }
            }
        }
        Ok((kind, stream, height, fps))
    })
    .map_err(|_| CallStateError)?;
    let (Some(kind), Some(stream), Some(height), Some(fps)) = (kind, stream, height, fps) else {
        return Err(CallStateError);
    };
    if kind != CALL_STATE_SHARE_QUALITY
        || !(1..=u64::from(MAX_SHARE_HEIGHT)).contains(&height)
        || !(1..=u64::from(MAX_SHARE_FPS)).contains(&fps)
    {
        return Err(CallStateError);
    }
    Ok(CallState {
        kind,
        stream,
        height: height as u32,
        fps: fps as u32,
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
        }
    }

    #[test]
    fn a_call_state_round_trips() {
        let c = quality();
        let b = encode_call_state(&c);
        assert_eq!(b[0], 0xa4, "a four-pair map");
        assert_eq!(decode_call_state(&b), Ok(c));
    }

    #[test]
    fn unknown_keys_are_skipped() {
        let mut e = Encoder::new();
        e.map(6)
            .uint(1)
            .uint(1)
            .uint(2)
            .bytes(&[7; 16])
            .uint(3)
            .uint(720)
            .uint(4)
            .uint(30)
            .uint(5)
            .array(2)
            .uint(9)
            .text("later")
            .uint(900)
            .bytes(b"x");
        assert_eq!(
            decode_call_state(&e.into_vec()),
            Ok(CallState {
                height: 720,
                fps: 30,
                ..quality()
            })
        );
    }

    #[test]
    fn garbage_is_refused() {
        let good = encode_call_state(&quality());
        let mut trailing = good.clone();
        trailing.push(0);
        let at = |c: CallState| encode_call_state(&c);
        let mut cases: Vec<Vec<u8>> = vec![
            vec![],
            vec![0xff],
            good[..good.len() - 1].to_vec(),
            trailing,
            // An array of the same four values.
            {
                let mut e = Encoder::new();
                e.array(4).uint(1).bytes(&[7; 16]).uint(1080).uint(60);
                e.into_vec()
            },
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
        // A key missing, keys out of order, a key twice, a short stream, a nested map, a text key.
        let mut e = Encoder::new();
        e.map(3)
            .uint(1)
            .uint(1)
            .uint(2)
            .bytes(&[7; 16])
            .uint(3)
            .uint(1080);
        cases.push(e.into_vec());
        let mut e = Encoder::new();
        e.map(4)
            .uint(2)
            .bytes(&[7; 16])
            .uint(1)
            .uint(1)
            .uint(3)
            .uint(1080)
            .uint(4)
            .uint(60);
        cases.push(e.into_vec());
        let mut e = Encoder::new();
        e.map(5)
            .uint(1)
            .uint(1)
            .uint(2)
            .bytes(&[7; 16])
            .uint(3)
            .uint(1080)
            .uint(3)
            .uint(720)
            .uint(4)
            .uint(60);
        cases.push(e.into_vec());
        let mut e = Encoder::new();
        e.map(4)
            .uint(1)
            .uint(1)
            .uint(2)
            .bytes(&[7; 15])
            .uint(3)
            .uint(1080)
            .uint(4)
            .uint(60);
        cases.push(e.into_vec());
        let mut e = Encoder::new();
        e.map(5)
            .uint(1)
            .uint(1)
            .uint(2)
            .bytes(&[7; 16])
            .uint(3)
            .uint(1080)
            .uint(4)
            .uint(60)
            .uint(5)
            .map(0);
        cases.push(e.into_vec());
        let mut e = Encoder::new();
        e.map(1).text("a").uint(1);
        cases.push(e.into_vec());
        // A head claiming more pairs than there are bytes.
        cases.push(vec![0xb8, 0xff, 0x01]);
        for (i, c) in cases.iter().enumerate() {
            assert_eq!(
                decode_call_state(c),
                Err(CallStateError),
                "case {i}: {c:02x?}"
            );
        }
    }

    #[test]
    fn the_limits_are_taken() {
        let c = CallState {
            height: MAX_SHARE_HEIGHT,
            fps: MAX_SHARE_FPS,
            ..quality()
        };
        assert_eq!(decode_call_state(&encode_call_state(&c)), Ok(c));
    }
}
