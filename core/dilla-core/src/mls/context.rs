//! What every dilla group and leaf is made of: the ciphersuite, the GroupContext extensions and the
//! leaf capabilities. Target-agnostic, because the delivery service compares a group with them too.

use super::{DILLA_BINDING, DillaBinding};
use openmls::extensions::ExternalSendersExtension;
use openmls::prelude::*;

/// The mandatory-to-implement suite, the only one at v1 (protocol/01-groups.md).
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;

/// The three GroupContext extensions, in this order:
///   1. `RequiredCapabilities` naming only `ExtensionType::Unknown(0xF001)` (D2)
///   2. `ExternalSenders`, only when `ext_senders` is `Some`
///   3. `Unknown(0xF001, UnknownExtension(binding.encode()))` - the payload
///
/// `Extensions` preserves insertion order and rejects duplicate types, so this order is the wire
/// order; do not build a second set and expect byte-identity unless you preserve it.
pub(crate) fn context_extensions(
    binding: &DillaBinding,
    ext_senders: Option<ExternalSendersExtension>,
) -> Result<Extensions<GroupContext>, InvalidExtensionError> {
    let mut items = vec![Extension::RequiredCapabilities(
        RequiredCapabilitiesExtension::new(&[DILLA_BINDING], &[], &[CredentialType::Basic]),
    )];
    if let Some(senders) = ext_senders {
        items.push(Extension::ExternalSenders(senders));
    }
    items.push(binding.to_extension());
    Extensions::try_from(items)
}

/// Every dilla leaf advertises 0xF001. A KeyPackage that does not is rejected on Add with
/// `ProposalValidationError::InsufficientCapabilities` (gap-4 section 5).
///
/// It also advertises `last_resort` (type 10). RFC 9420 section 10.1 requires every extension a
/// KeyPackage carries to be listed in its leaf's capabilities, and `last_resort` is not one of the
/// default types exempt from that (gap-5 section 4.2): without it `KeyPackageIn::validate` refuses
/// every package `build_key_package(.., true)` builds with `UnsupportedExtension`, and each device
/// must keep one last-resort package on the instance (protocol/01, "Joining").
pub fn leaf_capabilities() -> Capabilities {
    Capabilities::new(
        None,
        // Preserve the three suites advertised by OpenMLS 0.9.0's default list on the wire.
        // Dilla creates groups with CIPHERSUITE; the other two remain capability declarations.
        Some(&[
            CIPHERSUITE,
            Ciphersuite::MLS_128_DHKEMP256_AES128GCM_SHA256_P256,
            Ciphersuite::MLS_128_DHKEMX25519_CHACHA20POLY1305_SHA256_Ed25519,
        ]),
        Some(&[DILLA_BINDING, ExtensionType::LastResort]),
        None,
        Some(&[CredentialType::Basic]),
    )
}
