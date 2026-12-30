//! The one-line excerpt of a message: a reply's, a thread root's, a pin's, a mention's and a search hit's. It is made from
//! the whole message: what a cut or a joined line would do to a spoiler can no longer happen, since its text is gone
//! before either. Nobody who shows an excerpt pairs its `||` marks again.

use std::ops::Range;

/// The characters an excerpt keeps.
pub const EXCERPT_CHARS: usize = 120;
/// The characters a search hit's snippet keeps.
pub const SNIPPET_CHARS: usize = 160;

/// What stands in an excerpt for a spoiler (one private-use character, which a message's own text never brings along).
/// Whoever shows the excerpt puts a word there.
pub const SPOILER_MARK: char = '\u{E000}';

/// The first `max` characters of `body` on one line: each spoiler is a [`SPOILER_MARK`], each line break a space.
pub fn excerpt(body: &str, max: usize) -> String {
    let plain = |c: char| match c {
        '\n' | '\r' => ' ',
        SPOILER_MARK => char::REPLACEMENT_CHARACTER,
        c => c,
    };
    let mut out = String::new();
    let mut left = max;
    let mut at = 0;
    for r in spoiler_spans(body) {
        out.extend(body[at..r.start].chars().take(left).map(plain));
        left = max.saturating_sub(out.chars().count());
        if left == 0 {
            return out;
        }
        out.push(SPOILER_MARK);
        left -= 1;
        at = r.end;
    }
    out.extend(body[at..].chars().take(left).map(plain));
    out
}

/// The characters markdown lets a backslash escape (`markdown.rs`'s `escapable`).
const ESCAPABLE: &[u8] = b"\\`*_~>[]()<#|";

/// The byte ranges of `body` a reader might see as `||spoilers||`: from an opening `||` to its closing one on the same
/// line, a pipe after a backslash being no pipe. The markdown reads a spoiler as the first `||` after the opener's third
/// byte, left to right, code spans and links aside; this answers with every range that parse could make, so no spoiler it
/// makes can be left out. Without a backtick or a link in the body that is exactly its spoilers. With one, code or the
/// link may take pipes out of the pairing, and every `||` is taken as an opener (a preview then hides a little more than
/// the log does, never less).
pub fn spoiler_spans(body: &str) -> Vec<Range<usize>> {
    let mut spans: Vec<Range<usize>> = Vec::new();
    if !body.contains("||") {
        return spans;
    }
    let lower = body.to_ascii_lowercase();
    let union = ["`", "://", "mailto:"].iter().any(|n| lower.contains(n));
    let mut base = 0;
    for line in body.split('\n') {
        let b = line.as_bytes();
        // The unescaped pipes, then the places two of them sit together.
        let mut pipe = vec![false; b.len()];
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'\\' && b.get(i + 1).is_some_and(|n| ESCAPABLE.contains(n)) {
                i += 2;
                continue;
            }
            pipe[i] = b[i] == b'|';
            i += 1;
        }
        let pairs: Vec<usize> = (0..b.len().saturating_sub(1))
            .filter(|&i| pipe[i] && pipe[i + 1])
            .collect();
        let closer = |o: usize| {
            let at = pairs.partition_point(|&p| p < o + 3);
            pairs.get(at).copied()
        };
        let mut k = 0;
        while k < pairs.len() {
            let o = pairs[k];
            match closer(o) {
                Some(c) => {
                    spans.push(base + o..base + c + 2);
                    // The markdown goes on after the closer; with code or a link every pair is tried.
                    k = if union {
                        k + 1
                    } else {
                        pairs.partition_point(|&p| p < c + 2)
                    };
                }
                None => k += 1,
            }
        }
        base += line.len() + 1;
    }
    // Overlapping ranges are one.
    spans.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in spans {
        match merged.last_mut() {
            Some(last) if r.start < last.end => last.end = last.end.max(r.end),
            _ => merged.push(r),
        }
    }
    merged
}

/// `finalPollMarker`: the poll id a post's last line names, or `None`.
pub fn final_poll_marker(body: &str) -> Option<[u8; 16]> {
    let last = body.rsplit('\n').next()?.trim_end_matches('\r');
    let hex = last.strip_prefix("[dilla-poll:v1:")?.strip_suffix(']')?;
    if hex.len() != 32 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}
