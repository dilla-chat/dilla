//! Wire 10's custom emoji token (protocol/04 § Custom emoji): `<:name:id>` in a type 0 or 1 body,
//! and as the whole body of a reaction (types 3 and 4), which then folds by the id.

use super::MAX_BODY_SHORT;
use crate::assets::emoji_name_ok;
use crate::error::ProtocolError;

/// A reaction body that is one custom token is at most 68 bytes: `<:`, a 32-byte name, `:`, 32
/// hex digits and `>`.
pub const MAX_BODY_REACTION_TOKEN: usize = 68;

/// The fold key of a reaction in SQL, `reaction_key` over a column: a format whose `%c` the caller
/// replaces with the column's name. A token's last 33 bytes are its 32 hex digits and `>` (ruling
/// R2), and its key is `<:` and those digits, a namespace no plain body can reach (security review
/// of d3645e108). The whole token shape is checked before the slice, as `parse_token` checks it: a
/// legacy row that starts `<:` and is no token (ruling T2 m1) keys as its body. `GLOB` is
/// case-sensitive, so the digits are lower-case hex and the name `[A-Za-z0-9_]`, 2 to 32 of them.
pub const REACTION_KEY_SQL: &str = "CASE WHEN substr(%c,1,2)='<:' AND substr(%c,-1,1)='>' \
     AND length(%c) BETWEEN 38 AND 68 AND substr(%c,-34,1)=':' \
     AND substr(%c,-33,32) NOT GLOB '*[^0-9a-f]*' \
     AND substr(%c,3,length(%c)-36) NOT GLOB '*[^A-Za-z0-9_]*' \
     THEN '<:' || substr(%c,-33,32) ELSE %c END";

/// A `<:name:id>` token: `name` by the emoji name rule, `id` the custom emoji's `asset_id`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct EmojiToken<'a> {
    pub name: &'a str,
    pub id: [u8; 16],
}

/// Never prints the name or the id: a body is E2EE content.
impl core::fmt::Debug for EmojiToken<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EmojiToken").finish_non_exhaustive()
    }
}

/// `s` as a token, matched literally: exactly `<:`, a name of 2 to 32 of `[A-Za-z0-9_]`, `:`, the
/// 32 lower-case hex digits of the id and `>`. Any other spelling is text (`None`).
pub fn parse_token(s: &str) -> Option<EmojiToken<'_>> {
    let inner = s.strip_prefix("<:")?.strip_suffix('>')?;
    let (name, hex) = inner.split_once(':')?;
    if !emoji_name_ok(name) || hex.len() != 32 {
        return None;
    }
    let mut id = [0u8; 16];
    for (i, pair) in hex.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        id[i] = (lower_hex(pair[0])? << 4) | lower_hex(pair[1])?;
    }
    Some(EmojiToken { name, id })
}

fn lower_hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// The body rule of a reaction (types 3 and 4), in this order: over 68 bytes is
/// `E_ENVELOPE_LIMIT`; a body starting `<:` that is not one token is `E_ENVELOPE_SHAPE`; any other
/// body over 32 bytes is `E_ENVELOPE_LIMIT`; an empty body is `E_ENVELOPE_SHAPE`.
pub fn reaction_body_ok(body: &str) -> Result<(), ProtocolError> {
    if body.len() > MAX_BODY_REACTION_TOKEN {
        return Err(ProtocolError::EnvelopeLimit);
    }
    let token = parse_token(body).is_some();
    if body.starts_with("<:") && !token {
        return Err(ProtocolError::EnvelopeShape);
    }
    if body.len() > MAX_BODY_SHORT && !token {
        return Err(ProtocolError::EnvelopeLimit);
    }
    if body.is_empty() {
        return Err(ProtocolError::EnvelopeShape);
    }
    Ok(())
}

/// What reactions fold by (per user and key): a token's `<:` and 32 hex digits, so the name a
/// sender wrote never splits or forges a chip; any other body as it is. The `<:` prefix keeps the
/// two apart: a plain body of 32 hex digits is a valid reaction, and a plain body starting `<:`
/// is refused unless it is a token, so no plain body's key is ever a token's.
pub fn reaction_key(body: &str) -> String {
    match parse_token(body) {
        Some(_) => format!("<:{}", &body[body.len() - 33..body.len() - 1]),
        None => body.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "<:party_blob:0123456789abcdef0123456789abcdef>";

    #[test]
    fn tokens_match_literally() {
        let t = parse_token(TOKEN).expect("a token");
        assert_eq!(t.name, "party_blob");
        assert_eq!(
            t.id,
            [
                0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab,
                0xcd, 0xef
            ]
        );
        for bad in [
            "<:party:0123456789ABCDEF0123456789abcdef>",
            "<:p:0123456789abcdef0123456789abcdef>",
            "<:pärty:0123456789abcdef0123456789abcdef>",
            "<:party:0123>",
            "<: party:0123456789abcdef0123456789abcdef>",
            "<:party:0123456789abcdef0123456789abcdef> ",
            "<:party:0123456789abcdef0123456789abcdef0>",
            "<:party::0123456789abcdef0123456789abcdef>",
            ":party:0123456789abcdef0123456789abcdef>",
            "",
        ] {
            assert!(parse_token(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn reaction_bodies() {
        // A Unicode emoji of 32 bytes is the most a non-token body holds.
        let unicode_32 = "\u{1f44d}".repeat(8);
        assert_eq!(unicode_32.len(), 32);
        assert_eq!(reaction_body_ok(&unicode_32), Ok(()));
        let unicode_33 = format!("{unicode_32}a");
        assert_eq!(
            reaction_body_ok(&unicode_33),
            Err(ProtocolError::EnvelopeLimit)
        );
        // A token with a 32-byte name is 68 bytes.
        let token_68 = format!("<:{}:0123456789abcdef0123456789abcdef>", "n".repeat(32));
        assert_eq!(token_68.len(), MAX_BODY_REACTION_TOKEN);
        assert_eq!(reaction_body_ok(&token_68), Ok(()));
        // Any 69-byte body: a token with a 33-byte name, and plain text.
        let token_69 = format!("<:{}:0123456789abcdef0123456789abcdef>", "n".repeat(33));
        assert_eq!(token_69.len(), 69);
        assert_eq!(
            reaction_body_ok(&token_69),
            Err(ProtocolError::EnvelopeLimit)
        );
        assert_eq!(
            reaction_body_ok(&"a".repeat(69)),
            Err(ProtocolError::EnvelopeLimit)
        );
        // A body that starts `<:` but is no token is the wrong shape, short or long.
        assert_eq!(reaction_body_ok("<:x"), Err(ProtocolError::EnvelopeShape));
        assert_eq!(
            reaction_body_ok("<:party:0123456789ABCDEF0123456789abcdef>"),
            Err(ProtocolError::EnvelopeShape)
        );
        assert_eq!(
            reaction_body_ok("<:p:0123456789abcdef0123456789abcdef>"),
            Err(ProtocolError::EnvelopeShape)
        );
        // A 40-byte body that is not a token and does not start `<:`.
        assert_eq!(
            reaction_body_ok(&"a".repeat(40)),
            Err(ProtocolError::EnvelopeLimit)
        );
        assert_eq!(reaction_body_ok(""), Err(ProtocolError::EnvelopeShape));
        // The fold key: a token's id, else the body.
        assert_eq!(reaction_key(TOKEN), "<:0123456789abcdef0123456789abcdef");
        // A plain body of the same 32 hex digits is a valid reaction with a key of its own.
        let hex = "0123456789abcdef0123456789abcdef";
        assert_eq!(reaction_body_ok(hex), Ok(()));
        assert_ne!(reaction_key(hex), reaction_key(TOKEN));
        assert_eq!(
            reaction_key("<:other_name:0123456789abcdef0123456789abcdef>"),
            reaction_key(TOKEN)
        );
        assert_eq!(reaction_key("\u{1f44d}"), "\u{1f44d}");
    }

    /// `REACTION_KEY_SQL` is what `reaction_key` computes, in SQLite, for every body a reaction
    /// envelope admits (a body starting `<:` is a token, or the envelope was refused).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reaction_key_sql_matches_reaction_key() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        let sql = format!("SELECT {}", REACTION_KEY_SQL.replace("%c", "?1"));
        let token_68 = format!("<:{}:fedcba9876543210fedcba9876543210>", "n".repeat(32));
        for body in [
            TOKEN,
            token_68.as_str(),
            "\u{1f44d}",
            "x",
            "\u{1f44d}\u{1f3fd}",
            "0123456789abcdef0123456789abcdef",
        ] {
            assert_eq!(reaction_body_ok(body), Ok(()), "{body}");
            let got: String = conn.query_row(&sql, [body], |r| r.get(0)).unwrap();
            assert_eq!(got, reaction_key(body), "{body}");
        }
        // A legacy row (stored before wire 10 refused them) may start `<:` and be no token: its
        // key is its body, in SQL as in Rust (ruling T2 m1).
        let hex = "0123456789abcdef0123456789abcdef";
        for body in [
            "<:)".to_owned(),
            "<:".to_owned(),
            "<:>".to_owned(),
            format!("<:n:{hex}>"),
            format!("<:{}:{hex}>", "n".repeat(33)),
            format!("<:party:{hex}"),
            format!("<:party:{}>", hex.to_uppercase()),
            format!("<:party;{hex}>"),
            format!("<:pa-ty:{hex}>"),
            format!("<:pärty:{hex}>"),
            format!("<:party:{hex}>x"),
        ] {
            assert!(parse_token(&body).is_none(), "{body}");
            let got: String = conn.query_row(&sql, [&body], |r| r.get(0)).unwrap();
            assert_eq!(got, reaction_key(&body), "{body}");
        }
    }
}
