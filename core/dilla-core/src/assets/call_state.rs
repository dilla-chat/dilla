//! The call-state payload (protocol/04 § Call state payload, wire 10): the codec only. A device in
//! a call sends it into the call group, upload class 6 under the `authenticated_data`
//! `"dilla call state v1"`: a sharer tells the call the quality its screen share is published at
//! (kind 1), any device tells it which screen shares it is watching (kind 2), and a person in a
//! community voice channel's call writes a line to the others (kind 3).
//! `client::calls` carries it through call groups; the assets vector suite checks it.

use super::AssetError;
use crate::cbor::{Encoder, decode_strict};
use crate::text::invisible;

/// The call-state payload's `v`.
pub const CALL_STATE_V: u64 = 1;
/// The kind of a share-quality call state.
pub const CALL_STATE_SHARE_QUALITY: u64 = 1;
/// The kind of a watched-set call state.
pub const CALL_STATE_WATCHING: u64 = 2;
/// The kind of a line of the call's chat.
pub const CALL_STATE_CHAT: u64 = 3;
/// The highest share height a receiver takes (8K's 4320, doubled).
pub const MAX_SHARE_HEIGHT: u32 = 8640;
/// The highest share rate a receiver takes.
pub const MAX_SHARE_FPS: u32 = 240;
/// The most screen streams one watched set names.
pub const MAX_WATCHED_STREAMS: usize = 16;
/// The most UTF-8 bytes a line's text holds. A full line, sealed, stays under the 1024 bytes the
/// instance takes for a call state; the next step of the padding would not.
pub const MAX_CHAT_BYTES: usize = 640;

/// Kind 1, `[v, 1, stream, height, fps, seq]`: `stream` is the screen track's key, the 16-byte
/// device id of the device that publishes it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ShareQuality {
    pub stream: [u8; 16],
    pub height: u32,
    pub fps: u32,
    pub seq: u64,
}

/// Kind 2, `[v, 2, streams, seq]`: the screen streams the sending device is watching now, at most
/// [`MAX_WATCHED_STREAMS`], strictly ascending (so no duplicate). One replaces the sender's last.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Watching {
    pub streams: Vec<[u8; 16]>,
    pub seq: u64,
}

/// Kind 3, `[v, 3, line, text, seq]`: a line of the call's chat. `line` is random and stays the
/// same when the line is sent again, so a receiver shows it once; `text` passes [`chat_text_ok`].
/// `seq` decides nothing here. The text is content: this type's `Debug` names its length only.
#[derive(Clone, PartialEq, Eq)]
pub struct ChatLine {
    pub line: [u8; 16],
    pub text: String,
    pub seq: u64,
}

impl core::fmt::Debug for ChatLine {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("ChatLine")
            .field("text_len", &self.text.len())
            .finish_non_exhaustive()
    }
}

/// A call state. `seq` is the sender's own counter, which only grows, so a receiver keeps the
/// newest of a stream's quality and of a device's watched set.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CallState {
    Quality(ShareQuality),
    Watching(Watching),
    Chat(ChatLine),
}

impl CallState {
    pub fn kind(&self) -> u64 {
        match self {
            Self::Quality(_) => CALL_STATE_SHARE_QUALITY,
            Self::Watching(_) => CALL_STATE_WATCHING,
            Self::Chat(_) => CALL_STATE_CHAT,
        }
    }

    pub fn seq(&self) -> u64 {
        match self {
            Self::Quality(q) => q.seq,
            Self::Watching(w) => w.seq,
            Self::Chat(c) => c.seq,
        }
    }
}

pub fn encode_call_state(c: &CallState) -> Vec<u8> {
    let mut e = Encoder::new();
    match c {
        CallState::Quality(q) => {
            e.array(6)
                .uint(CALL_STATE_V)
                .uint(CALL_STATE_SHARE_QUALITY)
                .bytes(&q.stream)
                .uint(u64::from(q.height))
                .uint(u64::from(q.fps))
                .uint(q.seq);
        }
        CallState::Watching(w) => {
            e.array(4)
                .uint(CALL_STATE_V)
                .uint(CALL_STATE_WATCHING)
                .array(w.streams.len());
            for s in &w.streams {
                e.bytes(s);
            }
            e.uint(w.seq);
        }
        CallState::Chat(c) => {
            // Room for all of it: a buffer that grew would leave a copy of the text behind.
            e = Encoder::with_capacity(c.text.len() + 32);
            e.array(5)
                .uint(CALL_STATE_V)
                .uint(CALL_STATE_CHAT)
                .bytes(&c.line)
                .text(&c.text)
                .uint(c.seq);
        }
    }
    e.into_vec()
}

/// A line may hold this text: 1 to [`MAX_CHAT_BYTES`] bytes, not only white space and other
/// characters that show nothing ([`invisible`]), and no control character but the line feed.
pub fn chat_text_ok(text: &str) -> bool {
    text.len() <= MAX_CHAT_BYTES
        && !text.chars().all(invisible)
        && !text.chars().any(|c| c.is_control() && c != '\n')
}

/// The streams are a valid watched set: at most [`MAX_WATCHED_STREAMS`], strictly ascending.
pub fn watched_set_ok(streams: &[[u8; 16]]) -> bool {
    streams.len() <= MAX_WATCHED_STREAMS && streams.windows(2).all(|w| w[0] < w[1])
}

/// `E_CALL_STATE_STRUCTURE` for anything but a deterministic array of `v` 1 that is, by its kind:
/// - kind 1, six elements: a 16-byte `stream`, a height of 1 to [`MAX_SHARE_HEIGHT`], an fps of 1
///   to [`MAX_SHARE_FPS`] and a uint `seq`;
/// - kind 2, four elements: an array of at most [`MAX_WATCHED_STREAMS`] 16-byte streams, strictly
///   ascending, and a uint `seq`;
/// - kind 3, five elements: a 16-byte `line`, a text that passes [`chat_text_ok`] and a uint `seq`.
///
/// Any other kind is refused.
pub fn decode_call_state(b: &[u8]) -> Result<CallState, AssetError> {
    let state = decode_strict(b, |d| {
        let len = d.array_len()?;
        if d.uint()? != CALL_STATE_V {
            return Ok(None);
        }
        match (d.uint()?, len) {
            (CALL_STATE_SHARE_QUALITY, 6) => {
                let stream = d.bytes_exact::<16>()?;
                let (height, fps, seq) = (d.uint()?, d.uint()?, d.uint()?);
                if !(1..=u64::from(MAX_SHARE_HEIGHT)).contains(&height)
                    || !(1..=u64::from(MAX_SHARE_FPS)).contains(&fps)
                {
                    return Ok(None);
                }
                Ok(Some(CallState::Quality(ShareQuality {
                    stream,
                    height: height as u32,
                    fps: fps as u32,
                    seq,
                })))
            }
            (CALL_STATE_WATCHING, 4) => {
                let n = d.array_len()?;
                if n > MAX_WATCHED_STREAMS {
                    return Ok(None);
                }
                let streams = (0..n)
                    .map(|_| d.bytes_exact::<16>())
                    .collect::<Result<Vec<_>, _>>()?;
                if !watched_set_ok(&streams) {
                    return Ok(None);
                }
                Ok(Some(CallState::Watching(Watching {
                    streams,
                    seq: d.uint()?,
                })))
            }
            (CALL_STATE_CHAT, 5) => {
                let line = d.bytes_exact::<16>()?;
                let text = d.text()?;
                if !chat_text_ok(text) {
                    return Ok(None);
                }
                let text = text.to_owned();
                let seq = d.uint()?;
                Ok(Some(CallState::Chat(ChatLine { line, text, seq })))
            }
            _ => Ok(None),
        }
    });
    state.ok().flatten().ok_or(AssetError::CallState)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn watching(streams: Vec<[u8; 16]>) -> CallState {
        CallState::Watching(Watching {
            streams,
            seq: 1_765_620_004_000,
        })
    }

    /// `[v = 1, kind, streams, seq, 0…]`, `len` elements.
    fn raw_watching(len: usize, kind: u64, streams: &[&[u8]]) -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(len).uint(1).uint(kind).array(streams.len());
        for s in streams {
            e.bytes(s);
        }
        e.uint(1);
        for _ in 4..len {
            e.uint(0);
        }
        e.into_vec()
    }

    #[test]
    fn a_watched_set_round_trips() {
        for c in [
            watching(vec![]),
            watching(vec![[1; 16], [2; 16]]),
            watching((0..16u8).map(|i| [i; 16]).collect()),
        ] {
            let b = encode_call_state(&c);
            assert_eq!(&b[..3], &[0x84, 0x01, 0x02], "[v = 1, kind = 2, ...]");
            assert_eq!(decode_call_state(&b), Ok(c));
        }
        assert_eq!(MAX_WATCHED_STREAMS, 16);
        assert_eq!(CALL_STATE_WATCHING, 2);
    }

    #[test]
    fn a_bad_watched_set_is_refused() {
        let a: &[u8] = &[1; 16];
        let b: &[u8] = &[2; 16];
        let seventeen: Vec<[u8; 16]> = (0..17u8).map(|i| [i; 16]).collect();
        let seventeen: Vec<&[u8]> = seventeen.iter().map(|s| s.as_slice()).collect();
        let cases: Vec<Vec<u8>> = vec![
            raw_watching(4, 2, &seventeen),
            raw_watching(4, 2, &[a, a]),
            raw_watching(4, 2, &[b, a]),
            raw_watching(4, 2, &[&[1; 15]]),
            raw_watching(5, 2, &[a]),
            raw_watching(3, 2, &[]),
            // Kind 1's six elements carry no set, nor do kind 3's five; a kind past 3 is unknown.
            raw_watching(6, 2, &[a]),
            raw_watching(4, 1, &[a]),
            raw_watching(4, 3, &[a]),
            raw_watching(4, 4, &[a]),
            raw_watching(4, 0, &[a]),
        ];
        for (i, c) in cases.iter().enumerate() {
            assert_eq!(
                decode_call_state(c),
                Err(AssetError::CallState),
                "case {i}: {c:02x?}"
            );
        }
    }

    fn chat(text: &str) -> CallState {
        CallState::Chat(ChatLine {
            line: [0x3c; 16],
            text: text.to_owned(),
            seq: 1_765_620_005_000,
        })
    }

    /// `[v = 1, kind, line, text, seq, 0…]`, `len` elements.
    fn raw_chat(len: usize, kind: u64, line: &[u8], text: &str) -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(len).uint(1).uint(kind).bytes(line).text(text);
        for _ in 4..len {
            e.uint(0);
        }
        e.into_vec()
    }

    #[test]
    fn a_line_round_trips() {
        let longest = "å".repeat(MAX_CHAT_BYTES / 2);
        assert_eq!(longest.len(), 640);
        // The last three hold invisible characters beside something to see.
        for text in [
            "supper is ready",
            " two\nlines ",
            "🎺",
            "a",
            &longest,
            "\u{200b}a",
            "👩\u{200d}🚀",
            "می\u{200c}خواهم",
        ] {
            let c = chat(text);
            let b = encode_call_state(&c);
            assert_eq!(&b[..3], &[0x85, 0x01, 0x03], "[v = 1, kind = 3, ...]");
            assert_eq!((c.kind(), c.seq()), (3, 1_765_620_005_000));
            assert_eq!(decode_call_state(&b), Ok(c));
        }
    }

    #[test]
    fn a_bad_line_is_refused() {
        let id: &[u8] = &[0x3c; 16];
        let mut bad_utf8 = raw_chat(5, 3, id, "ab");
        let at = bad_utf8.len() - 2;
        assert_eq!(bad_utf8[at], b'b');
        bad_utf8[at] = 0xff;
        // The same text as a byte string.
        let mut bytes = Encoder::new();
        bytes
            .array(5)
            .uint(1)
            .uint(3)
            .bytes(id)
            .bytes(b"ab")
            .uint(0);
        let too_long = "a".repeat(641);
        let cases: Vec<Vec<u8>> = vec![
            raw_chat(5, 3, id, ""),
            raw_chat(5, 3, id, " \n\u{2003}\u{a0}"),
            // Nothing a reader sees: zero-width, bidi and tag characters, the fillers, the empty Braille cell.
            raw_chat(5, 3, id, "\u{200b}"),
            raw_chat(5, 3, id, " \u{202e}\n\u{feff}\u{ad}\u{e0041}\u{fe0f}"),
            raw_chat(5, 3, id, "\u{3164}\u{115f}\u{2800}\u{fff9}"),
            raw_chat(5, 3, id, &too_long),
            // 321 characters of two bytes: the limit counts bytes.
            raw_chat(5, 3, id, &"å".repeat(321)),
            raw_chat(5, 3, id, "a\0b"),
            raw_chat(5, 3, id, "a\tb"),
            raw_chat(5, 3, id, "a\r\nb"),
            raw_chat(5, 3, id, "a\u{1b}[31m"),
            raw_chat(5, 3, id, "a\u{7f}"),
            raw_chat(5, 3, id, "a\u{85}b"),
            bad_utf8,
            bytes.into_vec(),
            raw_chat(5, 3, &[0x3c; 15], "ab"),
            raw_chat(5, 3, &[0x3c; 17], "ab"),
            raw_chat(4, 3, id, "ab"),
            raw_chat(6, 3, id, "ab"),
            raw_chat(5, 4, id, "ab"),
        ];
        for (i, c) in cases.iter().enumerate() {
            assert_eq!(
                decode_call_state(c),
                Err(AssetError::CallState),
                "case {i}: {c:02x?}"
            );
        }
        assert!(decode_call_state(&raw_chat(5, 3, id, "ab")).is_ok());
    }

    /// A line is content: its `Debug`, and that of the call state holding it, name the length only.
    #[test]
    fn a_line_never_prints() {
        let c = chat("supper is ready");
        let printed = format!("{c:?} {c:#?}");
        assert!(!printed.contains("supper"), "{printed}");
        assert!(printed.contains("15"), "{printed}");
    }

    fn q() -> ShareQuality {
        ShareQuality {
            stream: [7; 16],
            height: 1080,
            fps: 60,
            seq: 1_765_620_003_000,
        }
    }

    fn quality() -> CallState {
        CallState::Quality(q())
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
        let at = |c: ShareQuality| encode_call_state(&CallState::Quality(c));
        let raw = |v: u64, kind: u64, stream: &[u8]| {
            let mut e = Encoder::new();
            e.array(6)
                .uint(v)
                .uint(kind)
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
            raw(2, 1, &[7; 16]),
            raw(1, 1, &[7; 15]),
            // Kind 2 is four elements, kind 3 five.
            raw(1, 2, &[7; 16]),
            raw(1, 3, &[7; 16]),
            // The play payload's shape is not a call state.
            vec![0xa1, 0x01, 0x01],
            at(ShareQuality {
                height: 8641,
                ..q()
            }),
            at(ShareQuality { fps: 241, ..q() }),
            at(ShareQuality { height: 0, ..q() }),
            at(ShareQuality { fps: 0, ..q() }),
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
        let c = CallState::Quality(ShareQuality {
            height: MAX_SHARE_HEIGHT,
            fps: MAX_SHARE_FPS,
            seq: u64::MAX,
            ..q()
        });
        assert_eq!(decode_call_state(&encode_call_state(&c)), Ok(c));
    }
}
