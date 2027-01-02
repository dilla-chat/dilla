//! The phones' engine: the desktop's `dilla-client` behind UniFFI, for Kotlin and Swift. What may be called, and how, is
//! SURFACE.md. Everything is synchronous and blocks for its answer, each call with its own time limit; state is pulled by
//! one loop per client (`PhoneClient::next_change`), never pushed; errors carry a code and nothing else.

#[cfg(target_os = "android")]
mod android;
mod changes;
mod client;
mod engine;
#[cfg(all(feature = "voice", feature = "testing"))]
pub mod silent_audio;
mod slot;
mod views;
#[cfg(feature = "voice")]
mod voice;

use std::sync::Arc;
use std::time::Duration;

use dilla_client::seams::{Keychain, KeychainError};
use zeroize::Zeroizing;

pub use client::PhoneClient;
pub use engine::{Engine, Enrolled, InstanceRow, Owed, SignInFlow};
pub use views::*;
#[cfg(feature = "voice")]
pub use voice::*;

uniffi::setup_scaffolding!();

/// How long any call may take before it answers `E_TIMEOUT`.
pub(crate) const CALL_LIMIT: Duration = Duration::from_secs(30);

/// A code and nothing else: no text of the instance, no secret, no message text. `seconds` only for `E_RATE_LIMITED`.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Error)]
pub enum EngineError {
    Refused { code: String, seconds: Option<u32> },
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Refused { code, .. } = self;
        f.write_str(code)
    }
}

impl std::error::Error for EngineError {}

pub(crate) fn refused(code: impl Into<String>) -> EngineError {
    EngineError::Refused {
        code: code.into(),
        seconds: None,
    }
}

/// The phone's key store failed.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Error)]
pub enum KeyStoreError {
    Unavailable,
}

impl std::fmt::Display for KeyStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("E_KEYSTORE")
    }
}

impl std::error::Error for KeyStoreError {}

impl From<uniffi::UnexpectedUniFFICallbackError> for KeyStoreError {
    fn from(_: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Unavailable
    }
}

/// The phone's key store (Android: Keystore-wrapped files; iPhone: Keychain), written in Kotlin or Swift.
#[uniffi::export(with_foreign)]
pub trait KeyStore: Send + Sync {
    fn get(&self, account: String) -> Result<Option<Vec<u8>>, KeyStoreError>;
    fn set(&self, account: String, secret: Vec<u8>) -> Result<(), KeyStoreError>;
    /// A missing entry is no error.
    fn delete(&self, account: String) -> Result<(), KeyStoreError>;
}

/// The phone's key store as the client's keychain.
pub(crate) struct Keys(pub(crate) Arc<dyn KeyStore>);

impl Keychain for Keys {
    fn get(&self, account: &str) -> Result<Option<Zeroizing<Vec<u8>>>, KeychainError> {
        let read = self.0.get(account.to_owned());
        read.map(|s| s.map(Zeroizing::new))
            .map_err(|_| KeychainError::Unavailable)
    }

    fn set(&self, account: &str, secret: &[u8]) -> Result<(), KeychainError> {
        self.0
            .set(account.to_owned(), secret.to_vec())
            .map_err(|_| KeychainError::Unavailable)
    }

    fn delete(&self, account: &str) -> Result<(), KeychainError> {
        self.0
            .delete(account.to_owned())
            .map_err(|_| KeychainError::Unavailable)
    }
}

/// Android only: the system's trusted certificates, each one DER, before the first sign-in or start. Each call replaces the
/// last. Without it, a TLS connection fails with `E_TLS_NO_ROOTS` (`dilla_client::tls::NO_ROOTS`).
/// Elsewhere the system's own roots are used, and this does nothing: the tests on Linux, and the iPhone, where the
/// client verifies with the system's own verifier (rustls-platform-verifier) and has no roots to take.
#[uniffi::export]
pub fn set_roots(roots: Vec<Vec<u8>>) {
    #[cfg(target_os = "android")]
    dilla_client::tls::set_roots(roots);
    #[cfg(not(target_os = "android"))]
    drop(roots);
}

/// The instance's address as the engine keeps it, or `E_ADDRESS`.
#[uniffi::export]
pub fn canonical_address(text: String, allow_loopback: bool) -> Result<String, EngineError> {
    let url = dilla_client::instances::address::canonical_instance(&text, allow_loopback);
    url.map(|u| u.to_string()).map_err(|_| refused("E_ADDRESS"))
}

/// A malformed id is `E_BAD_ID`.
pub(crate) fn id(text: &str) -> Result<[u8; 16], EngineError> {
    views::id16(text).ok_or_else(|| refused("E_BAD_ID"))
}

/// A client error as an `E_*` code: the client's own labels (`network`, `stopped`, …) are written `E_NETWORK`, `E_STOPPED`.
pub(crate) fn client_code(code: &str) -> String {
    if code.starts_with("E_") {
        code.to_owned()
    } else {
        format!("E_{}", code.to_ascii_uppercase())
    }
}

/// A build with the test hooks says so (scripts/check-engine-so.sh refuses a phone library that exports it): this crate's
/// `testing` feature is on. Never called.
#[cfg(feature = "testing")]
#[unsafe(no_mangle)]
pub extern "C" fn dilla_testing_build_phone_engine() {}

/// The same in an iPhone app, which links with dead-stripping and exports nothing, so the marker above is gone from it: a string in
/// a section Apple's linker keeps whatever refers to it (`no_dead_strip`). clients/ios/scripts/check-release.sh refuses an app
/// that holds it (R1's M3).
#[cfg(feature = "testing")]
#[used]
#[cfg_attr(
    target_vendor = "apple",
    unsafe(link_section = "__DATA,__dilla_testing,regular,no_dead_strip")
)]
static TESTING_BUILD_KEPT: [u8; 40] = *b"DILLA_TESTING_BUILD phone-engine testing";

#[cfg(test)]
mod tests {
    use super::client_code;

    #[test]
    fn every_code_is_an_e_code() {
        assert_eq!(client_code("network"), "E_NETWORK");
        assert_eq!(client_code("unknown_channel"), "E_UNKNOWN_CHANNEL");
        assert_eq!(client_code("E_TOO_LONG"), "E_TOO_LONG");
    }
}
