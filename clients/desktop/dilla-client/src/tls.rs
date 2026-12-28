//! Which certificates a phone trusts. A desktop reads its system's list (`rustls-native-certs`); neither phone has one a
//! program can read as files. Android's app reads the system's store itself and hands it in ([`set_roots`]), with what the
//! person added or switched off. The iPhone's list cannot be read at all: there the system judges each certificate.

use std::sync::Arc;

use rustls::ClientConfig;

#[cfg(target_os = "android")]
static ROOTS: std::sync::RwLock<Vec<rustls::pki_types::CertificateDer<'static>>> =
    std::sync::RwLock::new(Vec::new());

/// The certificates the system trusts, in DER, before the first client starts. Until then no connection is trusted.
#[cfg(target_os = "android")]
pub fn set_roots(der: Vec<Vec<u8>>) {
    let mut roots = ROOTS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *roots = der.into_iter().map(Into::into).collect();
}

/// The configuration of every TLS connection on a phone, always with the explicit aws-lc-rs provider.
pub(crate) fn config() -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone())
        .with_safe_default_protocol_versions()?;
    #[cfg(target_os = "android")]
    {
        let _ = provider;
        let mut roots = rustls::RootCertStore::empty();
        let given = ROOTS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        roots.add_parsable_certificates(given.iter().cloned());
        Ok(builder.with_root_certificates(roots).with_no_client_auth())
    }
    #[cfg(target_os = "ios")]
    {
        let verifier = Arc::new(rustls_platform_verifier::Verifier::new(provider)?);
        Ok(builder
            .dangerous()
            .with_custom_certificate_verifier(verifier)
            .with_no_client_auth())
    }
}
