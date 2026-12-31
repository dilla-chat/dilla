//! The asset edit (protocol/04 § Asset edit): a sound's new name and icon, signed by the editor's
//! device and sealed under a key derived from the record's. The instance keeps the sealed bytes and
//! numbers them (`rev`); a receiver shows an edit over the record, which itself never changes. Pure
//! codec and cryptography: which rows of the instance's list are taken is `client::assets::edits`'.

use super::AssetError;
use super::meta::check_label;
use crate::cbor::{CborError, Decoder, Encoder};
use zeroize::Zeroizing;

/// The edit's context string: of the key derivation, of the aad and of the signature.
pub const EDIT_CONTEXT: &str = "dilla asset edit v1";
/// The bytes of a sealed edit: the nonce (12), the padded plaintext (256) and the tag (16).
pub const EDIT_SEALED_LEN: usize = NONCE_LEN + PLAINTEXT_LEN + crate::attachment::TAG_LEN;
const NONCE_LEN: usize = 12;
const PLAINTEXT_LEN: usize = 256;
/// The greatest `rev` and `edited_ts` of the list: 2^63 − 1.
pub const MAX_EDIT_REV: u64 = i64::MAX as u64;

/// What an edit is bound to beside its editor: the community of the assets group's binding, the
/// record's `asset_id`, and the edit's number in the instance's list.
#[derive(Clone, Copy)]
pub struct EditPlace {
    pub community: [u8; 16],
    pub asset_id: [u8; 16],
    pub rev: u64,
}

/// The sealed content: the name and icon exactly as they are signed, and the signature.
#[derive(Clone, PartialEq, Eq)]
pub struct AssetEdit {
    pub name: String,
    pub icon: String,
    pub sig: [u8; 64],
}

/// Never prints the name or the icon: an edit is E2EE content.
impl core::fmt::Debug for AssetEdit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("AssetEdit").finish_non_exhaustive()
    }
}

/// What `sig` signs: the deterministic CBOR of the seven-element array `["dilla asset edit v1",
/// community_id, asset_id, rev, name, icon, editor_device]`, the name and icon as they stand.
pub fn edit_signing_bytes(
    place: &EditPlace,
    name: &str,
    icon: &str,
    editor_device: &[u8; 16],
) -> Vec<u8> {
    let mut e = Encoder::new();
    e.array(7)
        .text(EDIT_CONTEXT)
        .bytes(&place.community)
        .bytes(&place.asset_id)
        .uint(place.rev)
        .text(name)
        .text(icon)
        .bytes(editor_device);
    e.into_vec()
}

/// Whether `edit`'s signature in `place` verifies as `editor_device`'s under `dsk_pub` (strict
/// Ed25519). That a list names the device with that key is the caller's to check.
pub fn edit_verifies(
    place: &EditPlace,
    edit: &AssetEdit,
    editor_device: &[u8; 16],
    dsk_pub: &[u8; 32],
) -> bool {
    let signed = edit_signing_bytes(place, &edit.name, &edit.icon, editor_device);
    crate::bot::command::verify_ed25519(dsk_pub, &signed, &edit.sig).is_ok()
}

/// The first rule for a row of the edit list, which needs no record: `rev` and `edited_ts` are 1 to
/// 2^63 − 1 and `sealed` is 284 bytes.
pub fn edit_row_in_range(rev: u64, edited_ts: u64, sealed: &[u8]) -> bool {
    let counted = 1..=MAX_EDIT_REV;
    counted.contains(&rev) && counted.contains(&edited_ts) && sealed.len() == EDIT_SEALED_LEN
}

/// The edit's own key: `HKDF-SHA256(salt "", the record's key, "dilla asset edit v1" || asset_id)`.
/// The record's key has already sealed the clip.
fn derive_key(record_key: &[u8; 32], asset_id: &[u8; 16]) -> Zeroizing<[u8; 32]> {
    let info = [EDIT_CONTEXT.as_bytes(), asset_id].concat();
    let mut k = Zeroizing::new([0; 32]);
    crate::identity::hkdf_sha256(Some(&[]), record_key, &info, k.as_mut_slice())
        .expect("32 bytes is within the HKDF limit");
    k
}

fn aad(place: &EditPlace) -> Vec<u8> {
    [
        EDIT_CONTEXT.as_bytes(),
        &place.community,
        &place.asset_id,
        &place.rev.to_be_bytes(),
    ]
    .concat()
}

/// Seals a signed edit for its place under the record's `key`: `nonce || AES-256-GCM(…)`, always
/// 284 bytes, so the length says nothing about the name. `nonce` is random and new for every edit.
/// A name or an icon outside the sound meta's limits is `E_ASSET_META`.
pub fn seal_edit(
    key: &[u8; 32],
    nonce: &[u8; 12],
    place: &EditPlace,
    edit: &AssetEdit,
) -> Result<Vec<u8>, AssetError> {
    check_label(&edit.name, &edit.icon)?;
    let mut e = Encoder::new();
    e.array(3)
        .text(&edit.name)
        .text(&edit.icon)
        .bytes(&edit.sig);
    // At most 199 bytes within the limits just checked.
    let mut plain = e.into_vec();
    plain.resize(PLAINTEXT_LEN, 0);
    let mut sealed = nonce.to_vec();
    sealed.extend(crate::attachment::seal(
        &derive_key(key, &place.asset_id),
        nonce,
        &aad(place),
        &plain,
    ));
    Ok(sealed)
}

/// Opens a sealed edit in its place, refusing in protocol/04's order: bytes that are not 284 or do
/// not open there (`E_BLOB_OPEN`), a plaintext that is not the three-element array followed by zero
/// bytes only (`E_ASSET_STRUCTURE`), a name or an icon outside the sound meta's limits
/// (`E_ASSET_META`). The signature is not checked here: `edit_verifies` needs the editor's list.
pub fn open_edit(
    key: &[u8; 32],
    place: &EditPlace,
    sealed: &[u8],
) -> Result<AssetEdit, AssetError> {
    if sealed.len() != EDIT_SEALED_LEN {
        return Err(AssetError::BlobOpen);
    }
    let (nonce, ciphertext) = sealed
        .split_first_chunk::<NONCE_LEN>()
        .ok_or(AssetError::BlobOpen)?;
    let plain = crate::attachment::open(
        &derive_key(key, &place.asset_id),
        nonce,
        &aad(place),
        ciphertext,
    )
    .map_err(|_| AssetError::BlobOpen)?;
    let mut d = Decoder::new(&plain);
    let edit = decode_content(&mut d).map_err(|_| AssetError::Structure)?;
    if plain[d.position()..].iter().any(|b| *b != 0) {
        return Err(AssetError::Structure);
    }
    check_label(&edit.name, &edit.icon)?;
    Ok(edit)
}

fn decode_content(d: &mut Decoder<'_>) -> Result<AssetEdit, CborError> {
    d.array(3)?;
    Ok(AssetEdit {
        name: d.text()?.to_owned(),
        icon: d.text()?.to_owned(),
        sig: d.bytes_exact()?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer as _, SigningKey};

    const KEY: [u8; 32] = [0x07; 32];
    const NONCE: [u8; 12] = [0x09; 12];
    const DEVICE: [u8; 16] = [0x87; 16];
    const PLACE: EditPlace = EditPlace {
        community: [0x82; 16],
        asset_id: [0x33; 16],
        rev: 7,
    };

    fn signer() -> SigningKey {
        SigningKey::from_bytes(&[0x83; 32])
    }

    fn public() -> [u8; 32] {
        signer().verifying_key().to_bytes()
    }

    fn edit(name: &str, icon: &str) -> AssetEdit {
        AssetEdit {
            name: name.to_owned(),
            icon: icon.to_owned(),
            sig: signer()
                .sign(&edit_signing_bytes(&PLACE, name, icon, &DEVICE))
                .to_bytes(),
        }
    }

    /// Seals `plaintext` as it is, for the content no honest client seals.
    fn seal_raw(plaintext: &[u8]) -> Vec<u8> {
        let mut out = NONCE.to_vec();
        out.extend(crate::attachment::seal(
            &derived(&PLACE.asset_id),
            &NONCE,
            &aad(),
            plaintext,
        ));
        out
    }

    /// `k`, written out from protocol/04 and not taken from the code under test.
    fn derived(asset_id: &[u8; 16]) -> [u8; 32] {
        let mut info = b"dilla asset edit v1".to_vec();
        info.extend_from_slice(asset_id);
        let mut k = [0; 32];
        crate::identity::hkdf_sha256(Some(&[]), &KEY, &info, &mut k).expect("32 bytes");
        k
    }

    fn aad() -> Vec<u8> {
        let mut aad = b"dilla asset edit v1".to_vec();
        aad.extend_from_slice(&[0x82; 16]);
        aad.extend_from_slice(&[0x33; 16]);
        aad.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 7]);
        aad
    }

    fn padded(item: &[u8]) -> Vec<u8> {
        let mut plain = item.to_vec();
        plain.resize(256, 0);
        plain
    }

    fn item(name: &str, icon: &str, sig: &[u8]) -> Vec<u8> {
        let mut e = Encoder::new();
        e.array(3).text(name).text(icon).bytes(sig);
        e.into_vec()
    }

    #[test]
    fn an_edit_round_trips() {
        let made = edit("Rimshot", "drum");
        let sealed = seal_edit(&KEY, &NONCE, &PLACE, &made).expect("seals");
        assert_eq!(sealed.len(), 284);
        assert_eq!(&sealed[..12], &NONCE);
        // Byte for byte what protocol/04 describes.
        assert_eq!(
            sealed,
            seal_raw(&padded(&item("Rimshot", "drum", &made.sig)))
        );
        let opened = open_edit(&KEY, &PLACE, &sealed).expect("opens");
        assert_eq!(opened, made);
        assert!(edit_verifies(&PLACE, &opened, &DEVICE, &public()));
        // The longest name and icon there are fill the same 284 bytes.
        let long = edit(&"\u{1f389}".repeat(24), &"i".repeat(32));
        let sealed = seal_edit(&KEY, &NONCE, &PLACE, &long).expect("seals");
        assert_eq!(sealed.len(), 284);
        assert_eq!(open_edit(&KEY, &PLACE, &sealed), Ok(long));
    }

    /// The signed bytes are the seven-element array of protocol/04.
    #[test]
    fn the_signing_bytes_are_seven_elements() {
        let mut e = Encoder::new();
        e.array(7)
            .text("dilla asset edit v1")
            .bytes(&[0x82; 16])
            .bytes(&[0x33; 16])
            .uint(7)
            .text(" Rimshot")
            .text("drum")
            .bytes(&DEVICE);
        assert_eq!(
            edit_signing_bytes(&PLACE, " Rimshot", "drum", &DEVICE),
            e.into_vec()
        );
    }

    #[test]
    fn an_edit_is_bound_to_its_place() {
        let made = edit("Rimshot", "drum");
        let sealed = seal_edit(&KEY, &NONCE, &PLACE, &made).expect("seals");
        assert!(open_edit(&KEY, &PLACE, &sealed).is_ok());
        let elsewhere = [
            EditPlace {
                community: [0x81; 16],
                ..PLACE
            },
            EditPlace {
                asset_id: [0x34; 16],
                ..PLACE
            },
            EditPlace { rev: 8, ..PLACE },
        ];
        for place in &elsewhere {
            assert_eq!(
                open_edit(&KEY, place, &sealed),
                Err(AssetError::BlobOpen),
                "another community, asset or rev"
            );
            assert!(!edit_verifies(place, &made, &DEVICE, &public()));
        }
        assert_eq!(
            open_edit(&[0x08; 32], &PLACE, &sealed),
            Err(AssetError::BlobOpen),
            "another key"
        );
        // The signature names the editor's device, and holds under its key alone.
        assert!(edit_verifies(&PLACE, &made, &DEVICE, &public()));
        assert!(!edit_verifies(&PLACE, &made, &[0x88; 16], &public()));
        let other = SigningKey::from_bytes(&[0x84; 32]).verifying_key();
        assert!(!edit_verifies(&PLACE, &made, &DEVICE, &other.to_bytes()));
        // One changed byte of the signature, name or icon.
        let mut bad = made.clone();
        bad.sig[5] ^= 1;
        assert!(!edit_verifies(&PLACE, &bad, &DEVICE, &public()));
        let mut bad = made.clone();
        bad.name = "Rimshut".to_owned();
        assert!(!edit_verifies(&PLACE, &bad, &DEVICE, &public()));
        let mut bad = made.clone();
        bad.icon = "drun".to_owned();
        assert!(!edit_verifies(&PLACE, &bad, &DEVICE, &public()));
        // One changed byte anywhere in the sealed bytes.
        for i in [0, 11, 12, 100, 283] {
            let mut bad = sealed.clone();
            bad[i] ^= 1;
            assert_eq!(open_edit(&KEY, &PLACE, &bad), Err(AssetError::BlobOpen));
        }
    }

    #[test]
    fn only_the_padded_three_element_array_opens() {
        let sig = [0x55; 64];
        let good = item("Rimshot", "drum", &sig);
        assert!(open_edit(&KEY, &PLACE, &seal_raw(&padded(&good))).is_ok());
        let structure = |plain: &[u8], what: &str| {
            assert_eq!(
                open_edit(&KEY, &PLACE, &seal_raw(plain)),
                Err(AssetError::Structure),
                "{what}"
            );
        };
        // Padding that is not zero, right after the item and at the end.
        for at in [good.len(), 255] {
            let mut plain = padded(&good);
            plain[at] = 1;
            structure(&plain, "padding other than zero");
        }
        structure(&padded(&item("Rimshot", "drum", &sig[..63])), "a sig of 63");
        let mut e = Encoder::new();
        e.array(4).text("Rimshot").text("drum").bytes(&sig).uint(0);
        structure(&padded(&e.into_vec()), "four elements");
        let mut e = Encoder::new();
        e.array(3).bytes(b"Rimshot").text("drum").bytes(&sig);
        structure(&padded(&e.into_vec()), "a name that is no text");
        // The name's length in two bytes: not the shortest form.
        let mut long_head = vec![0x83, 0x78, 0x07];
        long_head.extend_from_slice(&good[2..]);
        structure(&padded(&long_head), "not deterministic CBOR");
        structure(&[0; 256], "zeros alone");
        // Sealed right, but not 284 bytes.
        for len in [good.len(), 255, 257] {
            let mut plain = good.clone();
            plain.resize(len, 0);
            assert_eq!(
                open_edit(&KEY, &PLACE, &seal_raw(&plain)),
                Err(AssetError::BlobOpen),
                "a plaintext of {len} bytes"
            );
        }
        assert_eq!(open_edit(&KEY, &PLACE, &[]), Err(AssetError::BlobOpen));
    }

    /// The limits are the sound meta's, both ways.
    #[test]
    fn the_name_and_icon_keep_the_sound_metas_limits() {
        for (name, icon) in [
            ("a".repeat(25), "drum".to_owned()),
            (String::new(), "drum".to_owned()),
            ("  ".to_owned(), "drum".to_owned()),
            ("Rim\u{7}shot".to_owned(), "drum".to_owned()),
            ("Rimshot".to_owned(), "i".repeat(33)),
        ] {
            let made = edit(&name, &icon);
            assert_eq!(
                seal_edit(&KEY, &NONCE, &PLACE, &made),
                Err(AssetError::Meta)
            );
            assert_eq!(
                open_edit(
                    &KEY,
                    &PLACE,
                    &seal_raw(&padded(&item(&name, &icon, &made.sig)))
                ),
                Err(AssetError::Meta)
            );
        }
    }

    #[test]
    fn a_rows_range_is_checked_without_a_record() {
        const TOP: u64 = (1 << 63) - 1;
        let sealed = [0u8; 284];
        for (rev, ts, ok) in [
            (1, 1, true),
            (TOP, TOP, true),
            (0, 1, false),
            (1, 0, false),
            (TOP + 1, 1, false),
            (1, TOP + 1, false),
        ] {
            assert_eq!(edit_row_in_range(rev, ts, &sealed), ok, "{rev} {ts}");
        }
        assert!(!edit_row_in_range(1, 1, &sealed[..283]));
        assert!(!edit_row_in_range(1, 1, &[0; 285]));
    }

    #[test]
    fn an_edit_never_prints_its_content() {
        let shown = format!("{:?}", edit("Rimshot", "drum"));
        assert_eq!(shown, "AssetEdit { .. }");
    }
}
