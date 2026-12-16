//! Wire 9's pictures (protocol/04 § Asset envelope, kinds 1 and 2): a server icon (kind 1,
//! community-authored) and a profile picture (kind 2, user-authored, signed with an empty
//! community). The picture meta and its limits, the user scope of the signature and the
//! `asset_id`, the picture blob's AES-256-GCM, and the pure rules that pick the current picture
//! from the server's reference list. The server's clock decides, never the uploader's: a record's
//! `created_ms` orders nothing here.

use super::record::{AssetRecord, encode_unsigned};
use super::{ASSET_ID_CONTEXT, AssetError, SIG_CONTEXT};
use crate::cbor::Encoder;

/// Asset kind 1, a server icon (community-authored).
pub const ASSET_KIND_ICON: u8 = 1;
/// Asset kind 2, a profile picture (user-authored).
pub const ASSET_KIND_AVATAR: u8 = 2;
/// The AES-256-GCM aad of a profile picture's blob.
pub const AAD_AVATAR: &[u8] = b"dilla avatar v1";
/// The AES-256-GCM aad of a server icon's blob.
pub const AAD_ICON: &[u8] = b"dilla icon v1";
/// The most ciphertext a picture reference may hold (3 MiB).
pub const MAX_PICTURE_STORED: usize = 3_145_728;
/// A still picture is at most 256 × 256.
pub const STILL_SIDE: u16 = 256;
/// An animated picture is at most 128 × 128.
pub const ANIMATED_SIDE: u16 = 128;
/// An op 4 records request names at most 48 users, and an op 5 carries at most 48 records.
pub const MAX_RECORDS_REQUEST: usize = 48;

/// The image format of a picture's main part. A still part is PNG or JPEG.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PictureMime {
    Png,
    Jpeg,
    Gif,
}

impl PictureMime {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "image/png" => Some(Self::Png),
            "image/jpeg" => Some(Self::Jpeg),
            "image/gif" => Some(Self::Gif),
            _ => None,
        }
    }
}

/// One part of a picture's plaintext: `[offset, len]`, in bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Part {
    pub offset: u32,
    pub len: u32,
}

impl Part {
    fn end(self) -> u64 {
        u64::from(self.offset) + u64::from(self.len)
    }
}

/// A picture's meta (kind 1 whole, kind 2 after its `user_id`): `[mime, animated, w, h, [off,
/// len], [off, len] | null]`. `animated` is a uint 0 or 1 (the CBOR subset has no boolean); `w`
/// and `h` are the main image's; `main` is the image and `still` the 256 × 256 first frame an
/// animated picture also carries.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PictureMeta {
    pub mime: PictureMime,
    pub animated: bool,
    pub width: u16,
    pub height: u16,
    pub main: Part,
    pub still: Option<Part>,
}

/// A profile picture's meta (kind 2): its owner, then the picture meta in place.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct AvatarMeta {
    pub user_id: [u8; 16],
    pub picture: PictureMeta,
}

/// Never prints the owner: a record is E2EE content.
impl core::fmt::Debug for AvatarMeta {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AvatarMeta")
            .field("picture", &self.picture)
            .finish_non_exhaustive()
    }
}

impl PictureMeta {
    /// protocol/04 § Asset envelope, picture meta (`E_ASSET_META`): only a GIF is animated, and
    /// only an animated picture carries a still part; a still is at most 256 × 256 and an
    /// animation at most 128 × 128, neither side 0; every part is non-empty and inside the
    /// record's `size`, and the two parts do not overlap.
    pub fn check(&self, size: u64) -> Result<(), AssetError> {
        let side = if self.animated {
            ANIMATED_SIDE
        } else {
            STILL_SIDE
        };
        self.check_within(size, side, MAX_PICTURE_STORED)
    }

    /// The picture rules under a kind's own bounds: both sides in `1..=side`, and the stored bytes
    /// (`size` and the 16-byte tag) at most `max_stored`. A custom emoji (kind 3) uses 128 and
    /// 262 144 for stills and animations alike.
    pub(super) fn check_within(
        &self,
        size: u64,
        side: u16,
        max_stored: usize,
    ) -> Result<(), AssetError> {
        let parts_ok = |p: Part| p.len > 0 && p.end() <= size;
        // The record's `size` is its owner's word: past the cap every picture is prepared under, no client would ever
        // fetch it, so the record is refused where it arrives.
        let fits = size.saturating_add(crate::attachment::TAG_LEN as u64) <= max_stored as u64;
        let ok = fits
            && self.animated == (self.mime == PictureMime::Gif)
            && self.still.is_some() == self.animated
            && (1..=side).contains(&self.width)
            && (1..=side).contains(&self.height)
            && parts_ok(self.main)
            && self.still.is_none_or(|s| {
                parts_ok(s)
                    && (s.end() <= u64::from(self.main.offset)
                        || self.main.end() <= u64::from(s.offset))
            });
        if ok { Ok(()) } else { Err(AssetError::Meta) }
    }

    /// The six-element meta alone, `[mime, animated, w, h, main, still]`: a kind-1 record's meta,
    /// and the form `ClientCore::icon_of` and `ClientCore::avatar_of` answer for either kind.
    pub fn encode(&self) -> Vec<u8> {
        let mut e = Encoder::new();
        self.encode_into(&mut e);
        e.into_vec()
    }

    /// The six-element meta `encode` wrote, of a picture of `size` plaintext bytes, with every
    /// decode and limit rule of a kind-1 record's meta.
    pub fn decode(bytes: &[u8], size: u64) -> Result<Self, AssetError> {
        match super::AssetMeta::decode(ASSET_KIND_ICON, size, bytes)? {
            super::AssetMeta::Icon(m) => Ok(m),
            _ => Err(AssetError::Kind),
        }
    }

    /// The kind-1 meta, `[mime, animated, w, h, main, still]`.
    pub(super) fn encode_into(&self, e: &mut Encoder) {
        e.array(6);
        self.encode_fields(e);
    }

    /// The six elements without their array head: a kind-2 meta carries them after its `user_id`.
    pub(super) fn encode_fields(&self, e: &mut Encoder) {
        e.text(self.mime.as_str())
            .uint(u64::from(self.animated))
            .uint(u64::from(self.width))
            .uint(u64::from(self.height));
        e.array(2)
            .uint(u64::from(self.main.offset))
            .uint(u64::from(self.main.len));
        match self.still {
            Some(s) => {
                e.array(2).uint(u64::from(s.offset)).uint(u64::from(s.len));
            }
            None => {
                e.null();
            }
        }
    }
}

/// Whose signature and `asset_id` a record carries: a community's (kinds 0 and 1) or its user's
/// own (kind 2, an empty community).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AssetScope {
    Community([u8; 16]),
    User,
}

impl AssetScope {
    fn community(&self) -> &[u8] {
        match self {
            Self::Community(c) => c,
            Self::User => &[],
        }
    }
}

/// What `sig` signs: the deterministic CBOR of `["dilla asset v1", community_id, the record's
/// first nine elements in place]`, with `community_id` the empty bstr in the user scope.
pub fn signing_bytes_in(scope: &AssetScope, r: &AssetRecord) -> Vec<u8> {
    let mut e = Encoder::with_capacity(256);
    e.array(11).text(SIG_CONTEXT).bytes(scope.community());
    encode_unsigned(r, &mut e);
    e.into_vec()
}

/// The first 16 bytes of SHA-256("dilla asset id v1" || community_id || blob_id); in the user
/// scope the community is absent, SHA-256("dilla asset id v1" || blob_id).
pub fn derive_asset_id_in(scope: &AssetScope, blob_id: &[u8; 32]) -> [u8; 16] {
    let mut input = Vec::with_capacity(ASSET_ID_CONTEXT.len() + 48);
    input.extend_from_slice(ASSET_ID_CONTEXT);
    input.extend_from_slice(scope.community());
    input.extend_from_slice(blob_id);
    let digest = crate::identity::sha256(&input);
    let mut id = [0; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

/// Whether `sig` over `signing_bytes_in(scope, r)` verifies under `dsk_pub` (strict Ed25519).
pub fn record_verifies_in(scope: &AssetScope, r: &AssetRecord, dsk_pub: &[u8; 32]) -> bool {
    crate::bot::command::verify_ed25519(dsk_pub, &signing_bytes_in(scope, r), &r.sig).is_ok()
}

/// `AES-256-GCM(key, nonce, aad)` over a picture's plaintext (its parts back to back): the
/// ciphertext followed by its 16-byte tag. `aad` is `AAD_AVATAR`, `AAD_ICON` or `AAD_EMOJI`.
pub fn seal_picture(aad: &[u8], key: &[u8; 32], nonce: &[u8; 12], plain: &[u8]) -> Vec<u8> {
    crate::attachment::seal(key, nonce, aad, plain)
}

/// Opens stored picture bytes as `open_sound` opens a sound: their SHA-256 must be `blob_id`
/// (`E_BLOB_HASH`), they must open under `key`, `nonce` and `aad`, and the plaintext must be `size`
/// bytes (`E_BLOB_OPEN`).
pub fn open_picture(
    aad: &[u8],
    key: &[u8; 32],
    nonce: &[u8; 12],
    blob_id: &[u8; 32],
    size: u64,
    stored: &[u8],
) -> Result<Vec<u8>, AssetError> {
    if crate::attachment::blob_id(stored) != *blob_id {
        return Err(AssetError::BlobHash);
    }
    let plain =
        crate::attachment::open(key, nonce, aad, stored).map_err(|_| AssetError::BlobOpen)?;
    if plain.len() as u64 != size {
        return Err(AssetError::BlobOpen);
    }
    Ok(plain)
}

/// One row of an owner's avatar reference list (`GET /v1/users/{id}/avatar`): the instance's
/// `created_ts` and `confirmed_ts` (0 while unconfirmed).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OwnerRef {
    pub blob_id: [u8; 32],
    pub created_ts: u64,
    pub confirmed_ts: u64,
}

/// The one "newest confirmed" rule both pickers share: of the references `confirmed` admits, the
/// greatest by `order` (a total order ending in `blob_id`, so every receiver of the same list
/// picks the same one whatever the list's order).
fn newest_confirmed<R, K: Ord>(
    refs: &[R],
    confirmed: impl Fn(&R) -> bool,
    order: impl Fn(&R) -> K,
) -> Option<&R> {
    refs.iter()
        .filter(|r| confirmed(r))
        .max_by_key(|r| order(r))
}

/// The owner's current picture: of the confirmed references, the greatest by `(confirmed_ts,
/// created_ts, blob_id)`, so every receiver of the same list picks the same one.
pub fn current_avatar(refs: &[OwnerRef]) -> Option<&OwnerRef> {
    newest_confirmed(
        refs,
        |r| r.confirmed_ts > 0,
        |r| (r.confirmed_ts, r.created_ts, r.blob_id),
    )
}

/// Whether a record counts: it is a profile picture and names the reference `current_avatar`
/// picks. The record's own `created_ms` plays no part.
///
/// `refs` must be the reference list of the record's own owner, `meta.user_id`
/// (`GET /v1/users/{meta.user_id}/avatar`): this function cannot tell whose list it is given, and
/// another user's list would let a record count under the wrong owner.
pub fn record_counts(record: &AssetRecord, refs: &[OwnerRef]) -> bool {
    record.kind == ASSET_KIND_AVATAR
        && current_avatar(refs).is_some_and(|r| r.blob_id == record.blob_id)
}

/// One kind-1 row of a community's reference list: it carries a confirmed flag, not a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct IconRef {
    pub blob_id: [u8; 32],
    pub created_ts: u64,
    pub confirmed: bool,
}

/// The community's current icon: the confirmed reference greatest by `(created_ts, blob_id)`.
pub fn current_icon(refs: &[IconRef]) -> Option<[u8; 32]> {
    newest_confirmed(refs, |r| r.confirmed, |r| (r.created_ts, r.blob_id)).map(|r| r.blob_id)
}

#[cfg(test)]
mod tests {
    use super::super::{AssetMeta, AssetOp, decode_op, encode_op};
    use super::*;

    fn picture() -> PictureMeta {
        PictureMeta {
            mime: PictureMime::Png,
            animated: false,
            width: 256,
            height: 256,
            main: Part {
                offset: 0,
                len: 1_000,
            },
            still: None,
        }
    }

    fn avatar_record(blob: u8, created_ms: u64) -> AssetRecord {
        let blob_id = [blob; 32];
        AssetRecord {
            asset_id: derive_asset_id_in(&AssetScope::User, &blob_id),
            kind: ASSET_KIND_AVATAR,
            blob_id,
            key: [3; 32],
            nonce: [4; 12],
            size: 1_000,
            meta: AssetMeta::Avatar(AvatarMeta {
                user_id: [0x11; 16],
                picture: picture(),
            }),
            uploader_device: [5; 16],
            created_ms,
            sig: [6; 64],
        }
    }

    #[test]
    fn same_second_confirms_pick_one_winner_everywhere() {
        let a = OwnerRef {
            blob_id: [1; 32],
            created_ts: 100,
            confirmed_ts: 200,
        };
        let b = OwnerRef {
            blob_id: [2; 32],
            created_ts: 100,
            confirmed_ts: 200,
        };
        assert_eq!(current_avatar(&[a, b]).unwrap().blob_id, [2; 32]);
        assert_eq!(current_avatar(&[b, a]).unwrap().blob_id, [2; 32]);
        let pending = OwnerRef {
            blob_id: [9; 32],
            created_ts: 999,
            confirmed_ts: 0,
        };
        assert_eq!(current_avatar(&[a, pending]).unwrap().blob_id, [1; 32]);
        assert_eq!(current_avatar(&[pending]), None);
        assert_eq!(current_avatar(&[]), None);
        // A later created_ts breaks a confirmed_ts tie before the blob_id does.
        let later = OwnerRef {
            blob_id: [0; 32],
            created_ts: 101,
            confirmed_ts: 200,
        };
        assert_eq!(current_avatar(&[a, b, later]).unwrap().blob_id, [0; 32]);
    }

    /// Ruling F4: a record with a later `created_ms` but an older instance `confirmed_ts` loses.
    #[test]
    fn created_ms_never_orders() {
        let old = avatar_record(1, u64::MAX / 2);
        let new = avatar_record(2, 0);
        let refs = [
            OwnerRef {
                blob_id: old.blob_id,
                created_ts: 100,
                confirmed_ts: 150,
            },
            OwnerRef {
                blob_id: new.blob_id,
                created_ts: 90,
                confirmed_ts: 160,
            },
        ];
        assert!(record_counts(&new, &refs), "the newer confirm wins");
        assert!(
            !record_counts(&old, &refs),
            "a far-future created_ms changes nothing"
        );
        // Swap the confirm times and the winner follows them, not created_ms.
        let swapped = [
            OwnerRef {
                confirmed_ts: 160,
                ..refs[0]
            },
            OwnerRef {
                confirmed_ts: 150,
                ..refs[1]
            },
        ];
        assert!(record_counts(&old, &swapped));
        assert!(!record_counts(&new, &swapped));
        // A record not of kind 2 never counts, even naming the winning blob.
        let mut sound = new.clone();
        sound.kind = 0;
        assert!(!record_counts(&sound, &refs));
        // A record whose blob is unconfirmed never counts.
        let pending = [OwnerRef {
            confirmed_ts: 0,
            ..refs[1]
        }];
        assert!(!record_counts(&new, &pending));
    }

    #[test]
    fn current_icon_is_the_newest_confirmed() {
        let r = |b: u8, created_ts: u64, confirmed: bool| IconRef {
            blob_id: [b; 32],
            created_ts,
            confirmed,
        };
        assert_eq!(current_icon(&[]), None);
        assert_eq!(
            current_icon(&[r(1, 10, true), r(2, 20, false)]),
            Some([1; 32])
        );
        assert_eq!(
            current_icon(&[r(1, 10, true), r(2, 20, true)]),
            Some([2; 32])
        );
        assert_eq!(
            current_icon(&[r(3, 20, true), r(2, 20, true)]),
            Some([3; 32])
        );
    }

    #[test]
    fn picture_meta_limits() {
        assert_eq!(picture().check(1_000), Ok(()));
        let mut m = picture();
        m.width = 257;
        assert_eq!(m.check(1_000), Err(AssetError::Meta));
        let mut m = picture();
        m.height = 0;
        assert_eq!(m.check(1_000), Err(AssetError::Meta));
        // An animated GIF with its still part, 128 × 128.
        let anim = PictureMeta {
            mime: PictureMime::Gif,
            animated: true,
            width: 128,
            height: 128,
            main: Part {
                offset: 0,
                len: 600,
            },
            still: Some(Part {
                offset: 600,
                len: 400,
            }),
        };
        assert_eq!(anim.check(1_000), Ok(()));
        // Animated without a still part.
        assert_eq!(
            PictureMeta {
                still: None,
                ..anim
            }
            .check(1_000),
            Err(AssetError::Meta)
        );
        // A still carrying a still part.
        let mut m = picture();
        m.still = anim.still;
        m.main.len = 600;
        assert_eq!(m.check(1_000), Err(AssetError::Meta));
        // A GIF that says it is not animated, and a PNG that says it is.
        assert_eq!(
            PictureMeta {
                animated: false,
                still: None,
                ..anim
            }
            .check(1_000),
            Err(AssetError::Meta)
        );
        assert_eq!(
            PictureMeta {
                mime: PictureMime::Png,
                ..anim
            }
            .check(1_000),
            Err(AssetError::Meta)
        );
        // Overlapping parts.
        assert_eq!(
            PictureMeta {
                still: Some(Part {
                    offset: 599,
                    len: 401
                }),
                ..anim
            }
            .check(1_000),
            Err(AssetError::Meta)
        );
        // A part past size.
        assert_eq!(anim.check(999), Err(AssetError::Meta));
        // An empty part.
        assert_eq!(
            PictureMeta {
                still: Some(Part {
                    offset: 600,
                    len: 0
                }),
                ..anim
            }
            .check(1_000),
            Err(AssetError::Meta)
        );
        // Animated 129 × 128.
        assert_eq!(
            PictureMeta { width: 129, ..anim }.check(1_000),
            Err(AssetError::Meta)
        );
        // An offset near u32::MAX does not wrap (and such a size is past the cap anyway).
        let mut m = picture();
        m.main = Part {
            offset: u32::MAX,
            len: u32::MAX,
        };
        assert_eq!(m.check(u64::MAX), Err(AssetError::Meta));
        assert_eq!(m.check(u64::from(u32::MAX)), Err(AssetError::Meta));
    }

    /// A record's `size` is its owner's word: one whose sealed blob (`size` plus the 16-byte tag)
    /// would pass `MAX_PICTURE_STORED` is refused where it arrives; one exactly at the cap is not.
    #[test]
    fn a_picture_past_the_stored_cap_is_refused() {
        let at_cap = (MAX_PICTURE_STORED - crate::attachment::TAG_LEN) as u64;
        assert_eq!(at_cap, 3_145_712);
        assert_eq!(picture().check(at_cap), Ok(()));
        assert_eq!(picture().check(at_cap + 1), Err(AssetError::Meta));
        assert_eq!(picture().check(u64::MAX), Err(AssetError::Meta));
        // Through the record decode, for both kinds.
        let mut avatar = avatar_record(1, 5);
        avatar.size = at_cap;
        assert_eq!(AssetRecord::decode(&avatar.encode()), Ok(avatar.clone()));
        avatar.size = at_cap + 1;
        assert_eq!(AssetRecord::decode(&avatar.encode()), Err(AssetError::Meta));
        let mut icon = avatar_record(1, 5);
        icon.kind = ASSET_KIND_ICON;
        icon.meta = AssetMeta::Icon(picture());
        icon.size = at_cap;
        assert_eq!(AssetRecord::decode(&icon.encode()), Ok(icon.clone()));
        icon.size = 1 << 40;
        assert_eq!(AssetRecord::decode(&icon.encode()), Err(AssetError::Meta));
        // And the stored meta the client decodes beside a size.
        let meta = picture().encode();
        assert_eq!(PictureMeta::decode(&meta, at_cap), Ok(picture()));
        assert_eq!(
            PictureMeta::decode(&meta, at_cap + 1),
            Err(AssetError::Meta)
        );
    }

    #[test]
    fn avatar_scope_signs_an_empty_community() {
        let r = avatar_record(1, 0);
        let user = signing_bytes_in(&AssetScope::User, &r);
        // 0x8b (eleven elements), 0x6e "dilla asset v1" (14 bytes), then the empty bstr.
        let head = 1 + 1 + SIG_CONTEXT.len();
        assert_eq!(user[0], 0x8b);
        assert_eq!(&user[2..head], SIG_CONTEXT.as_bytes());
        assert_eq!(user[head], 0x40);
        let community = signing_bytes_in(&AssetScope::Community([0x82; 16]), &r);
        assert_eq!(&community[head..head + 1], &[0x50]);
        assert_eq!(community, super::super::signing_bytes(&[0x82; 16], &r));
        assert_eq!(&user[head + 1..], &community[head + 17..]);

        let blob = [0x44; 32];
        let mut input = b"dilla asset id v1".to_vec();
        input.extend_from_slice(&blob);
        assert_eq!(
            derive_asset_id_in(&AssetScope::User, &blob).as_slice(),
            &crate::identity::sha256(&input)[..16]
        );
        assert_eq!(
            derive_asset_id_in(&AssetScope::Community([0x22; 16]), &blob),
            super::super::derive_asset_id(&[0x22; 16], &blob)
        );

        use ed25519_dalek::{Signer as _, SigningKey};
        let key = SigningKey::from_bytes(&[0x83; 32]);
        let mut signed = r.clone();
        signed.sig = key.sign(&user).to_bytes();
        let public = key.verifying_key().to_bytes();
        assert!(record_verifies_in(&AssetScope::User, &signed, &public));
        assert!(!record_verifies_in(
            &AssetScope::Community([0; 16]),
            &signed,
            &public
        ));
    }

    #[test]
    fn op4_op5_bounds() {
        let users = |n: usize| -> Vec<[u8; 16]> {
            (0..n)
                .map(|i| {
                    let mut u = [0; 16];
                    u[0] = i as u8;
                    u
                })
                .collect()
        };
        let request = |kind: u8, users: Vec<[u8; 16]>| {
            decode_op(&encode_op(&AssetOp::RecordsRequest { kind, users }))
        };
        assert_eq!(request(2, users(49)), Err(AssetError::Structure));
        assert_eq!(request(2, users(0)), Err(AssetError::Structure));
        assert_eq!(request(0, users(1)), Err(AssetError::Kind));
        assert_eq!(
            request(2, vec![[1; 16], [2; 16], [1; 16]]),
            Err(AssetError::Structure)
        );
        let full = AssetOp::RecordsRequest {
            kind: 2,
            users: users(48),
        };
        assert_eq!(decode_op(&encode_op(&full)), Ok(full));

        let records =
            |records: Vec<AssetRecord>| decode_op(&encode_op(&AssetOp::Records { records }));
        let mut sound = avatar_record(1, 0);
        sound.kind = 0;
        sound.meta = AssetMeta::Sound(super::super::SoundMeta {
            name: "Tada".into(),
            icon: "party-popper".into(),
            duration_ms: 10,
            format: 0,
        });
        assert_eq!(
            records(vec![avatar_record(1, 0), sound]),
            Err(AssetError::Kind)
        );
        assert_eq!(records(vec![]), Err(AssetError::Structure));
        let many: Vec<AssetRecord> = (0..48).map(|i| avatar_record(i as u8, i)).collect();
        assert_eq!(
            records([many.clone(), vec![avatar_record(0xff, 0)]].concat()),
            Err(AssetError::Structure)
        );
        let full = AssetOp::Records { records: many };
        assert_eq!(decode_op(&encode_op(&full)), Ok(full));
    }

    /// A snapshot carries sounds and the icon; a profile picture in one is refused.
    #[test]
    fn snapshots_carry_no_profile_picture() {
        let snapshot = |records| AssetOp::Snapshot {
            epoch: 1,
            part: 0,
            parts: 1,
            records,
        };
        let mut icon = avatar_record(1, 0);
        icon.kind = ASSET_KIND_ICON;
        icon.meta = AssetMeta::Icon(picture());
        let ok = snapshot(vec![icon.clone()]);
        assert_eq!(decode_op(&encode_op(&ok)), Ok(ok));
        assert_eq!(
            decode_op(&encode_op(&snapshot(vec![icon, avatar_record(2, 0)]))),
            Err(AssetError::Kind)
        );
    }

    #[test]
    fn remove_body_carries_user_for_kind_2_only() {
        let with_user = AssetOp::Remove {
            asset_id: [1; 16],
            kind: 2,
            user: Some([7; 16]),
        };
        assert_eq!(decode_op(&encode_op(&with_user)), Ok(with_user));
        // `encode_op` never builds these (it asserts so in debug builds): written by hand.
        let remove = |kind: u64, user: Option<[u8; 16]>| {
            let mut e = Encoder::new();
            e.array(3)
                .uint(1)
                .uint(1)
                .array(if user.is_some() { 3 } else { 2 })
                .bytes(&[1; 16])
                .uint(kind);
            if let Some(user) = user {
                e.bytes(&user);
            }
            e.into_vec()
        };
        assert_eq!(decode_op(&remove(2, None)), Err(AssetError::Structure));
        assert_eq!(
            decode_op(&remove(0, Some([7; 16]))),
            Err(AssetError::Structure)
        );
        // Wire 10: a custom emoji's (kind 3) remove names no user either.
        for kind in [0, 1, 3] {
            let op = AssetOp::Remove {
                asset_id: [1; 16],
                kind,
                user: None,
            };
            assert_eq!(decode_op(&encode_op(&op)), Ok(op));
        }
        let unknown = AssetOp::Remove {
            asset_id: [1; 16],
            kind: 4,
            user: None,
        };
        assert_eq!(decode_op(&encode_op(&unknown)), Err(AssetError::Kind));
    }

    #[test]
    fn pictures_open_only_under_their_aad() {
        let (key, nonce) = ([7u8; 32], [9u8; 12]);
        let plain = b"\x89PNG a picture".to_vec();
        let stored = seal_picture(AAD_AVATAR, &key, &nonce, &plain);
        let id = crate::attachment::blob_id(&stored);
        let size = plain.len() as u64;
        assert_eq!(
            open_picture(AAD_AVATAR, &key, &nonce, &id, size, &stored),
            Ok(plain.clone())
        );
        assert_eq!(
            open_picture(AAD_ICON, &key, &nonce, &id, size, &stored),
            Err(AssetError::BlobOpen)
        );
        assert_eq!(
            open_picture(AAD_AVATAR, &key, &nonce, &[0; 32], size, &stored),
            Err(AssetError::BlobHash)
        );
        assert_eq!(
            open_picture(AAD_AVATAR, &key, &nonce, &id, size + 1, &stored),
            Err(AssetError::BlobOpen)
        );
        let sound = super::super::seal_sound(&key, &nonce, &plain);
        let id = crate::attachment::blob_id(&sound);
        assert_eq!(
            open_picture(AAD_ICON, &key, &nonce, &id, size, &sound),
            Err(AssetError::BlobOpen)
        );
    }

    #[test]
    fn the_picture_constants_are_the_protocol_values() {
        assert_eq!(ASSET_KIND_ICON, 1);
        assert_eq!(ASSET_KIND_AVATAR, 2);
        assert_eq!(AAD_AVATAR, b"dilla avatar v1");
        assert_eq!(AAD_ICON, b"dilla icon v1");
        assert_eq!(MAX_PICTURE_STORED, 3 * 1024 * 1024);
        assert_eq!((STILL_SIDE, ANIMATED_SIDE), (256, 128));
        assert_eq!(MAX_RECORDS_REQUEST, 48);
        for m in [PictureMime::Png, PictureMime::Jpeg, PictureMime::Gif] {
            assert_eq!(PictureMime::parse(m.as_str()), Some(m));
        }
        assert_eq!(PictureMime::parse("image/webp"), None);
    }

    /// Kind-1 and kind-2 records round trip, and their meta shapes are the protocol's.
    #[test]
    fn picture_records_round_trip() {
        let avatar = avatar_record(1, 5);
        assert_eq!(AssetRecord::decode(&avatar.encode()), Ok(avatar.clone()));
        let mut icon = avatar.clone();
        icon.kind = ASSET_KIND_ICON;
        icon.meta = AssetMeta::Icon(picture());
        assert_eq!(AssetRecord::decode(&icon.encode()), Ok(icon.clone()));
        // A kind-1 record carrying an avatar meta is the wrong shape.
        let mut wrong = icon.clone();
        wrong.meta = avatar.meta.clone();
        assert_eq!(
            AssetRecord::decode(&wrong.encode()),
            Err(AssetError::Structure)
        );
        // A meta outside its limits.
        let mut big = icon.clone();
        big.meta = AssetMeta::Icon(PictureMeta {
            width: 300,
            ..picture()
        });
        assert_eq!(AssetRecord::decode(&big.encode()), Err(AssetError::Meta));
        // The meta bytes: [mime, animated, w, h, [off, len], null].
        assert_eq!(
            AssetMeta::Icon(picture()).encode(),
            [
                &[0x86, 0x69][..],
                b"image/png",
                &[
                    0x00, 0x19, 0x01, 0x00, 0x19, 0x01, 0x00, 0x82, 0x00, 0x19, 0x03, 0xe8, 0xf6
                ]
            ]
            .concat()
        );
        assert!(AssetMeta::Icon(picture()).sound().is_none());
    }
}
