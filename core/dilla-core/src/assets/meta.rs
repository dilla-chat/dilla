//! The kind-specific `meta` of an asset record (protocol/04 § Asset envelope) and the name rules
//! the add dialog and every receiver share.

use super::AssetError;
use super::emoji::{ASSET_KIND_EMOJI, EmojiMeta};
use super::picture::{
    ASSET_KIND_AVATAR, ASSET_KIND_ICON, AvatarMeta, Part, PictureMeta, PictureMime,
};
use crate::cbor::{Decoder, Encoder};
use unicode_normalization::UnicodeNormalization as _;

/// Asset kind 0, a sound.
pub const ASSET_KIND_SOUND: u8 = 0;
/// A name is at most 96 bytes as it is on the wire, before any normalisation (R11).
pub const MAX_NAME_BYTES: usize = 96;
/// A name is 1 to 24 Unicode scalar values after NFC and trimming.
pub const MAX_NAME_SCALARS: usize = 24;
/// An icon name is at most 32 bytes.
pub const MAX_ICON_BYTES: usize = 32;
/// A clip is at most 10 s.
pub const MAX_DURATION_MS: u32 = 10_000;
/// Format 0: a WAV file, PCM 16-bit little-endian, mono, 48 kHz. Others are reserved.
pub const FORMAT_WAV_PCM16_MONO_48K: u8 = 0;

/// A record's `meta`, by asset kind: a sound (0), a server icon (1), a profile picture (2, wire 9)
/// or a custom emoji (3, wire 10). A record of another kind is refused at decoding
/// (`E_ASSET_KIND`), never carried.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum AssetMeta {
    Sound(SoundMeta),
    Icon(PictureMeta),
    Avatar(AvatarMeta),
    Emoji(EmojiMeta),
}

/// Sound meta (kind 0): `[name, icon, duration_ms, format]`. `name` and `icon` are the strings as
/// they are on the wire: the signature covers them byte for byte, so nothing here normalises them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SoundMeta {
    pub name: String,
    pub icon: String,
    pub duration_ms: u32,
    pub format: u8,
}

impl AssetMeta {
    pub(super) fn encode_into(&self, e: &mut Encoder) {
        match self {
            Self::Sound(m) => {
                e.array(4)
                    .text(&m.name)
                    .text(&m.icon)
                    .uint(u64::from(m.duration_ms))
                    .uint(u64::from(m.format));
            }
            Self::Icon(m) => m.encode_into(e),
            Self::Avatar(m) => {
                // `[user_id, …the picture meta's six elements in place]`.
                e.array(7).bytes(&m.user_id);
                m.picture.encode_fields(e);
            }
            Self::Emoji(m) => m.encode_into(e),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut e = Encoder::new();
        self.encode_into(&mut e);
        e.into_vec()
    }

    /// A meta on its own (a stored one, as `encode` wrote it) of a record of `kind` and `size`, with
    /// every decode and limit rule of an envelope's: `E_ASSET_STRUCTURE` for the wrong shape,
    /// `E_ASSET_KIND` for a kind wire 10 does not know, `E_ASSET_META` for a meta outside its limits.
    pub fn decode(kind: u8, size: u64, bytes: &[u8]) -> Result<Self, AssetError> {
        crate::cbor::decode_strict(bytes, |d| Ok(RawMeta::decode(u64::from(kind), d)))
            .map_err(|_| AssetError::Structure)??
            .into_checked(size)
    }

    /// The kind's limits (protocol/04, `E_ASSET_META`); a picture's parts lie inside `size`.
    pub fn check(&self, size: u64) -> Result<(), AssetError> {
        match self {
            Self::Sound(m) => m.check(),
            Self::Icon(m) => m.check(size),
            Self::Avatar(m) => m.picture.check(size),
            Self::Emoji(m) => m.check(size),
        }
    }

    /// The sound meta, when this is a sound's.
    pub fn sound(&self) -> Option<&SoundMeta> {
        match self {
            Self::Sound(m) => Some(m),
            Self::Icon(_) | Self::Avatar(_) | Self::Emoji(_) => None,
        }
    }

    /// The picture meta, when this is an icon's, a profile picture's or a custom emoji's.
    pub fn picture(&self) -> Option<&PictureMeta> {
        match self {
            Self::Sound(_) => None,
            Self::Icon(m) => Some(m),
            Self::Avatar(m) => Some(&m.picture),
            Self::Emoji(m) => Some(&m.picture),
        }
    }

    /// The emoji meta, when this is a custom emoji's.
    pub fn emoji(&self) -> Option<&EmojiMeta> {
        match self {
            Self::Emoji(m) => Some(m),
            Self::Sound(_) | Self::Icon(_) | Self::Avatar(_) => None,
        }
    }
}

impl SoundMeta {
    /// protocol/04 § Asset envelope, sound meta: the name rule (`normalise_name`), an icon of at
    /// most 32 bytes, a `duration_ms` of 1 to 10 000 and format 0.
    pub fn check(&self) -> Result<(), AssetError> {
        check_label(&self.name, &self.icon)?;
        if !(1..=MAX_DURATION_MS).contains(&self.duration_ms)
            || self.format != FORMAT_WAV_PCM16_MONO_48K
        {
            return Err(AssetError::Meta);
        }
        Ok(())
    }
}

/// The limits of a sound's name (`normalise_name`) and icon (at most 32 bytes), as its record gives
/// them and as an edit does (`E_ASSET_META`).
pub(super) fn check_label(name: &str, icon: &str) -> Result<(), AssetError> {
    if normalise_name(name).is_none() || icon.len() > MAX_ICON_BYTES {
        return Err(AssetError::Meta);
    }
    Ok(())
}

/// A record's meta as it is decoded, by the record's kind; a kind wire 10 does not know has its meta
/// skipped (`Other`), and is refused after the structure pass.
pub(super) enum RawMeta {
    Sound(RawSoundMeta),
    Icon(RawPictureMeta),
    Avatar([u8; 16], RawPictureMeta),
    Emoji(String, RawPictureMeta),
    Other,
}

impl RawMeta {
    /// The meta of a record of `kind`; the shape of a known kind's meta is structure.
    pub(super) fn decode(kind: u64, d: &mut Decoder<'_>) -> Result<Self, AssetError> {
        let s = |_| AssetError::Structure;
        Ok(if kind == u64::from(ASSET_KIND_SOUND) {
            Self::Sound(RawSoundMeta::decode(d)?)
        } else if kind == u64::from(ASSET_KIND_ICON) {
            d.array(6).map_err(s)?;
            Self::Icon(RawPictureMeta::decode(d)?)
        } else if kind == u64::from(ASSET_KIND_AVATAR) {
            d.array(7).map_err(s)?;
            let user = d.bytes_exact::<16>().map_err(s)?;
            Self::Avatar(user, RawPictureMeta::decode(d)?)
        } else if kind == u64::from(ASSET_KIND_EMOJI) {
            d.array(7).map_err(s)?;
            let name = d.text().map_err(s)?.to_owned();
            Self::Emoji(name, RawPictureMeta::decode(d)?)
        } else {
            // Still an array, and still well-formed CBOR.
            let n = d.array_len().map_err(s)?;
            for _ in 0..n {
                d.skip().map_err(s)?;
            }
            Self::Other
        })
    }

    /// The limits; a passing meta becomes the typed one. `Other` is `E_ASSET_KIND`.
    pub(super) fn into_checked(self, size: u64) -> Result<AssetMeta, AssetError> {
        match self {
            Self::Sound(m) => m.into_checked(),
            Self::Icon(m) => Ok(AssetMeta::Icon(m.into_checked(size)?)),
            Self::Avatar(user_id, m) => Ok(AssetMeta::Avatar(AvatarMeta {
                user_id,
                picture: m.into_checked(size)?,
            })),
            Self::Emoji(name, m) => {
                let meta = EmojiMeta {
                    name,
                    picture: m.into_unchecked()?,
                };
                meta.check(size)?;
                Ok(AssetMeta::Emoji(meta))
            }
            Self::Other => Err(AssetError::Kind),
        }
    }
}

/// A picture meta's six elements as they are decoded: the integers are kept as sent, so a value
/// too large for the struct, an unknown mime or an `animated` other than 0 or 1 is a limit failure
/// (`E_ASSET_META`), not a structure one.
pub(super) struct RawPictureMeta {
    mime: String,
    animated: u64,
    width: u64,
    height: u64,
    main: (u64, u64),
    still: Option<(u64, u64)>,
}

impl RawPictureMeta {
    /// `mime(tstr), animated(uint), w(uint), h(uint), [off, len], [off, len] | null`, after the
    /// caller read the array head.
    fn decode(d: &mut Decoder<'_>) -> Result<Self, AssetError> {
        let s = |_| AssetError::Structure;
        let part = |d: &mut Decoder<'_>| -> Result<(u64, u64), AssetError> {
            d.array(2).map_err(s)?;
            Ok((d.uint().map_err(s)?, d.uint().map_err(s)?))
        };
        let mime = d.text().map_err(s)?.to_owned();
        let animated = d.uint().map_err(s)?;
        let width = d.uint().map_err(s)?;
        let height = d.uint().map_err(s)?;
        let main = part(d)?;
        let still = if d.try_null().map_err(s)? {
            None
        } else {
            Some(part(d)?)
        };
        Ok(Self {
            mime,
            animated,
            width,
            height,
            main,
            still,
        })
    }

    fn into_checked(self, size: u64) -> Result<PictureMeta, AssetError> {
        let meta = self.into_unchecked()?;
        meta.check(size)?;
        Ok(meta)
    }

    /// The typed meta, before a kind's limits: a value that does not fit it is `E_ASSET_META`.
    fn into_unchecked(self) -> Result<PictureMeta, AssetError> {
        let m = |_| AssetError::Meta;
        let part = |(offset, len): (u64, u64)| -> Result<Part, AssetError> {
            Ok(Part {
                offset: u32::try_from(offset).map_err(m)?,
                len: u32::try_from(len).map_err(m)?,
            })
        };
        let meta = PictureMeta {
            mime: PictureMime::parse(&self.mime).ok_or(AssetError::Meta)?,
            animated: match self.animated {
                0 => false,
                1 => true,
                _ => return Err(AssetError::Meta),
            },
            width: u16::try_from(self.width).map_err(m)?,
            height: u16::try_from(self.height).map_err(m)?,
            main: part(self.main)?,
            still: self.still.map(part).transpose()?,
        };
        Ok(meta)
    }
}

/// A sound meta as it is decoded, before its limits are checked: the integers are kept as they
/// were sent, so a value too large for the struct is a limit failure (`E_ASSET_META`), not a
/// structure one, as the reference checker orders them.
pub(super) struct RawSoundMeta {
    name: String,
    icon: String,
    duration_ms: u64,
    format: u64,
}

impl RawSoundMeta {
    /// `[name(tstr), icon(tstr), duration_ms(uint), format(uint)]`; any other shape is
    /// `E_ASSET_STRUCTURE`.
    fn decode(d: &mut Decoder<'_>) -> Result<Self, AssetError> {
        d.array(4).map_err(|_| AssetError::Structure)?;
        Ok(Self {
            name: d.text().map_err(|_| AssetError::Structure)?.to_owned(),
            icon: d.text().map_err(|_| AssetError::Structure)?.to_owned(),
            duration_ms: d.uint().map_err(|_| AssetError::Structure)?,
            format: d.uint().map_err(|_| AssetError::Structure)?,
        })
    }

    /// The limits; a passing meta becomes the typed one.
    fn into_checked(self) -> Result<AssetMeta, AssetError> {
        let meta = SoundMeta {
            name: self.name,
            icon: self.icon,
            duration_ms: u32::try_from(self.duration_ms).map_err(|_| AssetError::Meta)?,
            format: u8::try_from(self.format).map_err(|_| AssetError::Meta)?,
        };
        meta.check()?;
        Ok(AssetMeta::Sound(meta))
    }
}

/// The name a sound is stored under, or `None` when the name breaks the rule of protocol/04
/// § Asset envelope: the 96-byte limit applies to the raw string (R11), a control character
/// (general category `Cc`) anywhere in it refuses it, and after NFC and trimming white space it
/// holds 1 to 24 Unicode scalar values. The result is the NFC, trimmed form.
pub fn normalise_name(s: &str) -> Option<String> {
    if s.len() > MAX_NAME_BYTES || s.chars().any(char::is_control) {
        return None;
    }
    let nfc: String = s.nfc().collect();
    let trimmed = nfc.trim();
    let scalars = trimmed.chars().count();
    (1..=MAX_NAME_SCALARS)
        .contains(&scalars)
        .then(|| trimmed.to_owned())
}

/// The key two names are compared under for uniqueness (spec § 3 rule 5): NFC, trimmed, then case
/// folded. Folding is the full case mapping round trip (`to_uppercase` then `to_lowercase`, which
/// folds "ß" to "ss" and the final sigma to "σ" as Unicode's full case folding does), normalised to
/// NFC again because a case mapping can leave a decomposed sequence ("İ").
pub fn name_key(s: &str) -> String {
    let nfc: String = s.nfc().collect();
    let folded: String = nfc.trim().to_uppercase().to_lowercase();
    folded.nfc().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(name: &str) -> SoundMeta {
        SoundMeta {
            name: name.to_owned(),
            icon: "megaphone".to_owned(),
            duration_ms: 2_500,
            format: 0,
        }
    }

    /// Review Focus 2: the byte limit is on the raw string, the scalar limit after NFC and
    /// trimming, and a control character anywhere refuses the name.
    #[test]
    fn sound_meta_limits_count_scalars_after_nfc() {
        // 24 four-byte emoji: 24 scalars, exactly 96 bytes.
        let emoji = "\u{1f389}".repeat(24);
        assert_eq!(emoji.len(), 96);
        assert_eq!(normalise_name(&emoji).as_deref(), Some(emoji.as_str()));
        assert_eq!(sound(&emoji).check(), Ok(()));
        // A 25th scalar value.
        assert_eq!(normalise_name(&"a".repeat(25)), None);
        assert_eq!(sound(&"a".repeat(25)).check(), Err(AssetError::Meta));
        // 24 scalars after NFC, but 97 bytes as sent: 8 decomposed Hangul syllables (three
        // three-byte jamo each), 3 four-byte emoji and 13 ASCII letters (R11).
        let decomposed =
            "\u{1100}\u{1161}\u{11a8}".repeat(8) + &"\u{1f50a}".repeat(3) + "abcdefghijklm";
        assert_eq!(decomposed.len(), 97);
        let composed: String = decomposed.nfc().collect();
        assert_eq!(composed.chars().count(), 24);
        assert_eq!(normalise_name(&decomposed), None);
        assert_eq!(sound(&decomposed).check(), Err(AssetError::Meta));
        // The composed form of the same name is 72 bytes and passes.
        assert!(normalise_name(&composed).is_some());
        // "A" and a combining ring compose to one scalar.
        assert_eq!(normalise_name("A\u{30a}").as_deref(), Some("\u{c5}"));
        assert_eq!(
            normalise_name("A\u{30a}").map(|n| n.chars().count()),
            Some(1)
        );
        // White space around a name is trimmed, and a name of white space only is empty.
        assert_eq!(normalise_name(" tada ").as_deref(), Some("tada"));
        assert_eq!(normalise_name("   "), None);
        assert_eq!(normalise_name(""), None);
        // A control character anywhere.
        assert_eq!(normalise_name("ta\u{7}da"), None);
        assert_eq!(normalise_name("\u{7}"), None);
        assert_eq!(sound("Ta\u{7}da").check(), Err(AssetError::Meta));
        // The other limits.
        let mut m = sound("Tada");
        m.icon = "i".repeat(32);
        assert_eq!(m.check(), Ok(()));
        m.icon = "i".repeat(33);
        assert_eq!(m.check(), Err(AssetError::Meta));
        let mut m = sound("Tada");
        for (ms, ok) in [(0, false), (1, true), (10_000, true), (10_001, false)] {
            m.duration_ms = ms;
            assert_eq!(m.check().is_ok(), ok, "duration_ms {ms}");
        }
        let mut m = sound("Tada");
        m.format = 1;
        assert_eq!(m.check(), Err(AssetError::Meta));
    }

    #[test]
    fn name_key_folds_case_and_nfc() {
        assert_eq!(name_key("Tada "), name_key("tada"));
        assert_eq!(name_key("  TADA"), name_key("tada"));
        // Composed and decomposed "Ä".
        assert_eq!(name_key("\u{c4}"), name_key("A\u{308}"));
        assert_eq!(name_key("\u{c4}"), name_key("a\u{308}"));
        // Full case folding, not only lower-casing.
        assert_eq!(name_key("STRASSE"), name_key("straße"));
        assert_ne!(name_key("tada"), name_key("tadaa"));
    }
}
