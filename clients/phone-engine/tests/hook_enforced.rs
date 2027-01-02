//! G9 (phone voice plan, section 4): the phones' library links the same dilla-sframe hook as the desktop, so the glue's
//! guarantees hold in the phone engine's workspace too: no PeerConnection without an installed hook, and a hook that
//! passes frames unchanged puts no plaintext on the wire. The desktop's own test, run against this workspace's lock and
//! patches (its own binary: the hook is process-wide and installs once).

#![cfg(feature = "voice")]

#[path = "../../desktop/dilla-media/tests/hook_enforced.rs"]
mod enforced;
