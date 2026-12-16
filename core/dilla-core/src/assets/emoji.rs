//! Wire 10's custom server emoji (protocol/04 § Asset envelope, kind 3; § Custom emoji): a
//! community-authored picture with a name, signed and derived exactly as kinds 0 and 1. The emoji
//! meta and its limits; its blob is a picture blob under `AAD_EMOJI` (`seal_picture`).

use super::AssetError;
use super::picture::{PictureMeta, PictureMime};
use crate::cbor::Encoder;

/// Asset kind 3, a custom emoji (community-authored).
pub const ASSET_KIND_EMOJI: u8 = 3;
/// The AES-256-GCM aad of a custom emoji's blob.
pub const AAD_EMOJI: &[u8] = b"dilla emoji v1";
/// The most ciphertext an emoji reference may hold (256 KiB).
pub const MAX_EMOJI_STORED: usize = 262_144;
/// An emoji, still or animated, is at most 128 × 128.
pub const EMOJI_SIDE: u16 = 128;
/// The most live emoji references a community holds (`internal/api` `assetKinds[3]`).
pub const MAX_EMOJI_PER_COMMUNITY: usize = 250;
/// An emoji name is 2 to 32 bytes.
const NAME_BYTES: core::ops::RangeInclusive<usize> = 2..=32;

/// A custom emoji's meta (kind 3): `[name, mime, animated, w, h, main, still]`, its name followed
/// by the picture meta's six elements in place.
#[derive(Clone, PartialEq, Eq)]
pub struct EmojiMeta {
    pub name: String,
    pub picture: PictureMeta,
}

/// Never prints the name: a record is E2EE content.
impl core::fmt::Debug for EmojiMeta {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("EmojiMeta")
            .field("picture", &self.picture)
            .finish_non_exhaustive()
    }
}

/// The emoji name rule: 2 to 32 bytes, every one of `[A-Za-z0-9_]`. The same rule makes a
/// `<:name:id>` token's name (`crate::envelope::parse_token`).
pub fn emoji_name_ok(name: &str) -> bool {
    NAME_BYTES.contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl EmojiMeta {
    /// protocol/04 § Asset envelope, emoji meta (`E_ASSET_META`): the name rule; a PNG or a GIF
    /// only (ruling R5), the GIF animated and carrying a still part; both sides 1 to 128; every
    /// part non-empty, inside `size` and not overlapping; the stored bytes at most 262 144.
    pub fn check(&self, size: u64) -> Result<(), AssetError> {
        if !emoji_name_ok(&self.name) || self.picture.mime == PictureMime::Jpeg {
            return Err(AssetError::Meta);
        }
        self.picture
            .check_within(size, EMOJI_SIDE, MAX_EMOJI_STORED)
    }

    /// `[name, …the picture meta's six elements in place]`.
    pub(super) fn encode_into(&self, e: &mut Encoder) {
        e.array(7).text(&self.name);
        self.picture.encode_fields(e);
    }
}

#[cfg(test)]
mod tests {
    use super::super::picture::Part;
    use super::super::{AAD_ICON, AssetMeta, open_picture, seal_picture};
    use super::*;

    fn emoji(name: &str, picture: PictureMeta) -> EmojiMeta {
        EmojiMeta {
            name: name.to_owned(),
            picture,
        }
    }

    fn still() -> PictureMeta {
        PictureMeta {
            mime: PictureMime::Png,
            animated: false,
            width: 128,
            height: 128,
            main: Part {
                offset: 0,
                len: 1_000,
            },
            still: None,
        }
    }

    #[test]
    fn emoji_meta_limits() {
        assert_eq!(emoji("party_blob", still()).check(1_000), Ok(()));
        let wide = PictureMeta {
            width: 129,
            ..still()
        };
        assert_eq!(emoji("party", wide).check(1_000), Err(AssetError::Meta));
        let gif_without_still = PictureMeta {
            mime: PictureMime::Gif,
            animated: true,
            ..still()
        };
        assert_eq!(
            emoji("party", gif_without_still).check(1_000),
            Err(AssetError::Meta)
        );
        let animated = PictureMeta {
            mime: PictureMime::Gif,
            animated: true,
            main: Part {
                offset: 0,
                len: 600,
            },
            still: Some(Part {
                offset: 600,
                len: 400,
            }),
            ..still()
        };
        assert_eq!(emoji("party", animated).check(1_000), Ok(()));
        // Ruling R5: PNG or GIF only.
        let jpeg = PictureMeta {
            mime: PictureMime::Jpeg,
            ..still()
        };
        assert_eq!(emoji("party", jpeg).check(1_000), Err(AssetError::Meta));
        assert_eq!(emoji("a", still()).check(1_000), Err(AssetError::Meta));
        assert_eq!(emoji("ab", still()).check(1_000), Ok(()));
        assert_eq!(emoji(&"a".repeat(32), still()).check(1_000), Ok(()));
        assert_eq!(
            emoji(&"a".repeat(33), still()).check(1_000),
            Err(AssetError::Meta)
        );
        assert_eq!(
            emoji("smile-1", still()).check(1_000),
            Err(AssetError::Meta)
        );
        assert_eq!(emoji("pärty", still()).check(1_000), Err(AssetError::Meta));
        // The stored bytes are the plaintext plus the 16-byte tag, at most 262 144.
        let size = (MAX_EMOJI_STORED - 16) as u64;
        assert_eq!(emoji("party", still()).check(size), Ok(()));
        assert_eq!(
            emoji("party", still()).check(size + 1),
            Err(AssetError::Meta)
        );
    }

    #[test]
    fn emoji_opens_only_under_its_aad() {
        let (key, nonce) = ([7u8; 32], [9u8; 12]);
        let plain = b"\x89PNG an emoji".to_vec();
        let stored = seal_picture(AAD_EMOJI, &key, &nonce, &plain);
        let id = crate::attachment::blob_id(&stored);
        let size = plain.len() as u64;
        assert_eq!(
            open_picture(AAD_EMOJI, &key, &nonce, &id, size, &stored),
            Ok(plain)
        );
        assert_eq!(
            open_picture(AAD_ICON, &key, &nonce, &id, size, &stored),
            Err(AssetError::BlobOpen)
        );
    }

    #[test]
    fn kind_4_is_refused() {
        let meta = AssetMeta::Emoji(emoji("party", still())).encode();
        assert!(matches!(
            AssetMeta::decode(ASSET_KIND_EMOJI, 1_000, &meta),
            Ok(AssetMeta::Emoji(m)) if m.name == "party"
        ));
        assert_eq!(AssetMeta::decode(4, 1_000, &meta), Err(AssetError::Kind));
        // A kind-3 meta of the icon's six elements is the wrong shape.
        assert_eq!(
            AssetMeta::decode(ASSET_KIND_EMOJI, 1_000, &still().encode()),
            Err(AssetError::Structure)
        );
    }

    #[test]
    fn the_emoji_constants_are_the_protocol_values() {
        assert_eq!(ASSET_KIND_EMOJI, 3);
        assert_eq!(AAD_EMOJI, b"dilla emoji v1");
        assert_eq!(MAX_EMOJI_STORED, 256 * 1024);
        assert_eq!(EMOJI_SIDE, 128);
        assert_eq!(MAX_EMOJI_PER_COMMUNITY, 250);
    }

    #[test]
    fn debug_never_prints_the_name() {
        let shown = format!("{:?}", emoji("secret_name", still()));
        assert!(!shown.contains("secret_name"), "{shown}");
    }
}
