//! What a device puts in its archive, read with the account's own key. Apart from `client_support`, which test suites of
//! crates without a cipher include too.
use crate::client_support::{Core, has_text};
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use dilla_core::cbor::decode_strict;

/// Whether the next archive chunk, opened with the account's own key, has `text`.
pub fn archives(own: &mut Core, text: &str) -> bool {
    let chunk = own.core.archive_chunk_build(4 << 20).expect("build");
    let Some(chunk) = chunk else {
        return false;
    };
    let (seq, stored) = decode_strict(&chunk, |d| {
        d.array(2)?;
        Ok((d.uint()?, d.bytes()?.to_vec()))
    })
    .expect("[chunk_seq, stored]");
    let (nonce, sealed) = decode_strict(&stored, |d| {
        d.array(3)?;
        d.uint()?;
        Ok((d.bytes_exact::<12>()?, d.bytes()?.to_vec()))
    })
    .expect("[1, nonce, ciphertext]");
    let key: Vec<u8> = own
        .probe
        .lock()
        .expect("lock")
        .query_row("SELECT v FROM app_meta WHERE k='k_backup'", [], |r| {
            r.get(0)
        })
        .expect("K_backup");
    let mut aad = b"dilla archive v2".to_vec();
    aad.extend_from_slice(&own.device);
    aad.extend_from_slice(&seq.to_be_bytes());
    let plain = Aes256Gcm::new_from_slice(&key)
        .expect("key")
        .decrypt(
            &Nonce::from(nonce),
            Payload {
                msg: &sealed,
                aad: &aad,
            },
        )
        .expect("the chunk opens");
    has_text(&plain, text)
}
