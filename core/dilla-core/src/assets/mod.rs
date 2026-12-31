//! Wire 8's server assets (protocol/04 § Asset envelope, § Play payload): the asset envelope and
//! its signed records, sound meta and its name rules, the sound blob's AES-256-GCM, and the play
//! payload's codec. Wire 9 adds pictures (`picture`): server icons (kind 1) and profile pictures
//! (kind 2), ops 4 and 5, and the rules that pick the current picture. Wire 10 adds custom emoji
//! (`emoji`, kind 3), a named picture of the community's, and the call-state payload (`call_state`)
//! a screen share's quality travels in. An edit of a sound's name and icon (`edit`) is no envelope:
//! the instance keeps it, sealed. Pure codec and
//! cryptography: the catalog and the receiver rules are the client's (`client::assets`,
//! `client::avatars`), which has the store and the reference lists.

mod call_state;
mod edit;
mod emoji;
mod meta;
mod picture;
mod play;
mod record;

pub use call_state::{
    CALL_STATE_CHAT, CALL_STATE_SHARE_QUALITY, CALL_STATE_V, CALL_STATE_WATCHING, CallState,
    ChatLine, MAX_CHAT_BYTES, MAX_SHARE_FPS, MAX_SHARE_HEIGHT, MAX_WATCHED_STREAMS, ShareQuality,
    Watching, chat_text_ok, decode_call_state, encode_call_state, watched_set_ok,
};
pub use edit::{
    AssetEdit, EDIT_CONTEXT, EDIT_SEALED_LEN, EditPlace, MAX_EDIT_REV, edit_row_in_range,
    edit_signing_bytes, edit_verifies, open_edit, seal_edit,
};
pub use emoji::{
    AAD_EMOJI, ASSET_KIND_EMOJI, EMOJI_SIDE, EmojiMeta, MAX_EMOJI_PER_COMMUNITY, MAX_EMOJI_STORED,
    emoji_name_ok,
};
pub use meta::{
    ASSET_KIND_SOUND, AssetMeta, FORMAT_WAV_PCM16_MONO_48K, MAX_DURATION_MS, MAX_ICON_BYTES,
    MAX_NAME_BYTES, MAX_NAME_SCALARS, SoundMeta, name_key, normalise_name,
};
pub use picture::{
    AAD_AVATAR, AAD_ICON, ANIMATED_SIDE, ASSET_KIND_AVATAR, ASSET_KIND_ICON, AssetScope,
    AvatarMeta, IconRef, MAX_PICTURE_STORED, MAX_RECORDS_REQUEST, OwnerRef, Part, PictureMeta,
    PictureMime, STILL_SIDE, current_avatar, current_icon, derive_asset_id_in, open_picture,
    record_counts, record_verifies_in, seal_picture, signing_bytes_in,
};
pub use play::{PLAY_V, PlayOp, PlayPayload, decode_play, encode_play};
pub use record::{
    AssetOp, AssetRecord, ENVELOPE_V, MAX_PARTS, MAX_RECORDS_PER_PART, decode_op, encode_op,
    signing_bytes,
};

/// The AES-256-GCM aad of a sound blob (asset kind 0).
pub const AAD_SOUND: &[u8] = b"dilla sound v1";
/// The context string of the `asset_id` derivation (`derive_asset_id`).
pub const ASSET_ID_CONTEXT: &[u8] = b"dilla asset id v1";
/// The record signature's context string, the first element of `signing_bytes`.
pub const SIG_CONTEXT: &str = "dilla asset v1";
/// The MLS `authenticated_data` of every application message in an assets group (kind 4).
pub const AAD_ASSET_MLS: &[u8] = b"dilla asset v1";
/// The MLS `authenticated_data` of every play and stop in a call group (Task 4).
pub const AAD_PLAY_MLS: &[u8] = b"dilla play v1";
/// The MLS `authenticated_data` of every call-state message in a call group (wire 10).
pub const AAD_CALL_STATE_MLS: &[u8] = b"dilla call state v1";
/// The upload class of a call-state message (protocol/02 § Upload class).
pub const UPLOAD_CLASS_CALL_STATE: u64 = 6;
/// The upload class of every message into an assets group (protocol/02 § Upload class).
pub const UPLOAD_CLASS_ASSET: u64 = 5;
/// The most ciphertext a sound reference may hold (protocol/09 § Server assets).
pub const MAX_SOUND_STORED: usize = 2_097_152;

/// Why an asset envelope, a record, a sound blob, a play payload or a call state is refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum AssetError {
    /// `E_ASSET_STRUCTURE`: not deterministic CBOR, or the wrong shape.
    Structure,
    /// `E_ASSET_META`: a meta outside its kind's limits.
    Meta,
    /// `E_ASSET_KIND`: an asset kind wire 10 does not know (0 to 3), or one an op does not carry.
    Kind,
    /// `E_ASSET_SNAPSHOT`: a snapshot's part bounds.
    Snapshot,
    /// `E_ASSET_SIG`: a record or an edit whose signature does not verify (a receiver rule; never on
    /// the wire).
    Sig,
    /// `E_PLAY_STRUCTURE`: a play payload of the wrong shape.
    Play,
    /// `E_CALL_STATE_STRUCTURE` (wire 10): a call-state payload of the wrong shape or out of range.
    CallState,
    /// `E_BLOB_HASH`: stored bytes whose SHA-256 is not the record's `blob_id`.
    BlobHash,
    /// `E_BLOB_OPEN`: stored bytes that do not open under the record's key, nonce and size, or a
    /// sealed edit that does not open in its place.
    BlobOpen,
}

impl AssetError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Structure => "E_ASSET_STRUCTURE",
            Self::Meta => "E_ASSET_META",
            Self::Kind => "E_ASSET_KIND",
            Self::Snapshot => "E_ASSET_SNAPSHOT",
            Self::Sig => "E_ASSET_SIG",
            Self::Play => "E_PLAY_STRUCTURE",
            Self::CallState => "E_CALL_STATE_STRUCTURE",
            Self::BlobHash => "E_BLOB_HASH",
            Self::BlobOpen => "E_BLOB_OPEN",
        }
    }
}

impl core::fmt::Display for AssetError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.code())
    }
}

impl std::error::Error for AssetError {}

/// `AES-256-GCM(key, nonce, aad = "dilla sound v1")` over the canonical clip: the ciphertext
/// followed by its 16-byte tag, the bytes a community reference stores.
pub fn seal_sound(key: &[u8; 32], nonce: &[u8; 12], clip: &[u8]) -> Vec<u8> {
    crate::attachment::seal(key, nonce, AAD_SOUND, clip)
}

/// Opens stored sound bytes: their SHA-256 must be `blob_id` (`E_BLOB_HASH`), they must open
/// under `key` and `nonce` with the sound aad, and the clip must be `size` bytes (`E_BLOB_OPEN`).
pub fn open_sound(
    key: &[u8; 32],
    nonce: &[u8; 12],
    blob_id: &[u8; 32],
    size: u64,
    stored: &[u8],
) -> Result<Vec<u8>, AssetError> {
    if crate::attachment::blob_id(stored) != *blob_id {
        return Err(AssetError::BlobHash);
    }
    let clip =
        crate::attachment::open(key, nonce, AAD_SOUND, stored).map_err(|_| AssetError::BlobOpen)?;
    if clip.len() as u64 != size {
        return Err(AssetError::BlobOpen);
    }
    Ok(clip)
}

/// A record's `asset_id`: the first 16 bytes of SHA-256("dilla asset id v1" || community_id ||
/// blob_id) (protocol/04 § Asset envelope). It is never chosen by the uploader: a `blob_id` is bound to
/// one uploader's confirmed reference, so no member can claim another member's `asset_id`.
/// The community scope of `derive_asset_id_in`.
pub fn derive_asset_id(community: &[u8; 16], blob_id: &[u8; 32]) -> [u8; 16] {
    derive_asset_id_in(&AssetScope::Community(*community), blob_id)
}

/// The receiver's check that needs the community: a record whose `asset_id` is not
/// `derive_asset_id(community, blob_id)` is malformed (`E_ASSET_STRUCTURE`).
pub fn check_asset_id(community: &[u8; 16], record: &AssetRecord) -> Result<(), AssetError> {
    if derive_asset_id(community, &record.blob_id) == record.asset_id {
        Ok(())
    } else {
        Err(AssetError::Structure)
    }
}

/// Whether `sig` over `signing_bytes(community, record)` verifies under `dsk_pub` (strict
/// Ed25519, as every dilla signature). The community scope of `record_verifies_in`.
pub fn record_verifies(community: &[u8; 16], record: &AssetRecord, dsk_pub: &[u8; 32]) -> bool {
    record_verifies_in(&AssetScope::Community(*community), record, dsk_pub)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The derivation is SHA-256("dilla asset id v1" || community || blob_id), truncated to 16
    /// bytes; another community or another blob gives another id, which `check_asset_id` refuses.
    #[test]
    fn asset_id_is_derived_from_the_community_and_blob() {
        let mut input = b"dilla asset id v1".to_vec();
        input.extend_from_slice(&[0x22; 16]);
        input.extend_from_slice(&[0x01; 32]);
        let want = crate::identity::sha256(&input);
        let id = derive_asset_id(&[0x22; 16], &[0x01; 32]);
        assert_eq!(id.as_slice(), &want[..16]);
        assert_ne!(id, derive_asset_id(&[0x23; 16], &[0x01; 32]));
        assert_ne!(id, derive_asset_id(&[0x22; 16], &[0x02; 32]));
    }

    #[test]
    fn the_constants_are_the_protocol_values() {
        assert_eq!(AAD_SOUND, b"dilla sound v1");
        assert_eq!(SIG_CONTEXT, "dilla asset v1");
        assert_eq!(ASSET_ID_CONTEXT, b"dilla asset id v1");
        assert_eq!(AAD_ASSET_MLS, b"dilla asset v1");
        assert_eq!(AAD_PLAY_MLS, b"dilla play v1");
        assert_eq!(AAD_CALL_STATE_MLS, b"dilla call state v1");
        assert_eq!(UPLOAD_CLASS_ASSET, 5);
        assert_eq!(UPLOAD_CLASS_CALL_STATE, 6);
        assert_eq!(MAX_RECORDS_PER_PART, 48);
        assert_eq!(MAX_PARTS, 64);
        assert_eq!(MAX_SOUND_STORED, 2 * 1024 * 1024);
    }

    #[test]
    fn a_sound_seals_and_opens_and_its_tag_holds() {
        let (key, nonce) = ([7u8; 32], [9u8; 12]);
        let clip = b"RIFF a clip".to_vec();
        let stored = seal_sound(&key, &nonce, &clip);
        assert_eq!(stored.len(), clip.len() + 16);
        let id = crate::attachment::blob_id(&stored);
        assert_eq!(
            open_sound(&key, &nonce, &id, clip.len() as u64, &stored),
            Ok(clip.clone())
        );
        assert_eq!(
            open_sound(&key, &nonce, &[0; 32], clip.len() as u64, &stored),
            Err(AssetError::BlobHash)
        );
        assert_eq!(
            open_sound(&key, &nonce, &id, clip.len() as u64 + 1, &stored),
            Err(AssetError::BlobOpen)
        );
        // An attachment's aad never opens as a sound.
        let attachment = crate::attachment::seal_blob(&key, &nonce, &clip);
        let id = crate::attachment::blob_id(&attachment);
        assert_eq!(
            open_sound(&key, &nonce, &id, clip.len() as u64, &attachment),
            Err(AssetError::BlobOpen)
        );
    }

    fn record() -> AssetRecord {
        AssetRecord {
            asset_id: [1; 16],
            kind: 0,
            blob_id: [2; 32],
            key: [3; 32],
            nonce: [4; 12],
            size: 1004,
            meta: AssetMeta::Sound(SoundMeta {
                name: "Tada".into(),
                icon: "party-popper".into(),
                duration_ms: 10,
                format: 0,
            }),
            uploader_device: [5; 16],
            created_ms: 1_765_620_000_000,
            sig: [6; 64],
        }
    }

    #[test]
    fn every_op_round_trips() {
        let r = record();
        for op in [
            AssetOp::Add(r.clone()),
            AssetOp::Remove {
                asset_id: [1; 16],
                kind: 0,
                user: None,
            },
            AssetOp::Snapshot {
                epoch: 7,
                part: 0,
                parts: 1,
                records: vec![r.clone(), r.clone()],
            },
            AssetOp::Request {
                for_device: [8; 16],
            },
        ] {
            assert_eq!(decode_op(&encode_op(&op)), Ok(op));
        }
        assert_eq!(AssetRecord::decode(&r.encode()), Ok(r));
    }

    #[test]
    fn the_signing_bytes_are_eleven_elements_and_bind_the_community() {
        let r = record();
        let a = signing_bytes(&[0x82; 16], &r);
        assert_eq!(a[0], 0x8b, "an eleven-element array");
        assert_ne!(a, signing_bytes(&[0x83; 16], &r));
        // The signature is not covered by itself.
        let mut other = r.clone();
        other.sig = [9; 64];
        assert_eq!(a, signing_bytes(&[0x82; 16], &other));
    }

    #[test]
    fn a_record_verifies_under_its_signer_only() {
        use ed25519_dalek::{Signer as _, SigningKey};
        let key = SigningKey::from_bytes(&[0x83; 32]);
        let mut r = record();
        r.sig = key.sign(&signing_bytes(&[0x82; 16], &r)).to_bytes();
        let public = key.verifying_key().to_bytes();
        assert!(record_verifies(&[0x82; 16], &r, &public));
        assert!(!record_verifies(&[0x81; 16], &r, &public));
        let other = SigningKey::from_bytes(&[0x84; 32])
            .verifying_key()
            .to_bytes();
        assert!(!record_verifies(&[0x82; 16], &r, &other));
    }

    /// `assets.json` through the vector suite: every vector passes (pre-flight F7).
    #[cfg(feature = "vectors")]
    #[test]
    fn run_assets_passes_every_vector() {
        let report = crate::vectors::run_assets();
        assert!(!report.cases.is_empty());
        for c in &report.cases {
            assert!(
                c.ok,
                "{} {}: expected {} actual {}",
                c.case, c.field, c.expected, c.actual
            );
        }
    }
}
