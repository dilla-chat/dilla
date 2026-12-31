//! Which certificates a phone trusts. A desktop reads its system's list (`rustls-native-certs`, and reqwest's own
//! verifier); neither phone has one that a program can read as files.
//!
//! - **Android:** the app reads the system's certificate store (`KeyStore.getInstance("AndroidCAStore")`) and hands in
//!   the system's roots alone, the entries whose alias begins with `system:`: no certificate the person added, unless the
//!   app's network security configuration trusts user certificates. A system root the person switched off is not in
//!   that store. The app hands them in ([`set_roots`]) before the first connection and again whenever it reads them anew;
//!   each time they replace the last ones. Until then every connection fails at once ([`NO_ROOTS`]).
//! - **iPhone:** the list cannot be read at all, so the system judges each certificate (`rustls-platform-verifier`).
//!
//! Either way the certificate must be for the name the connection is made to, and nothing is trusted that the system
//! does not trust: no verifier here accepts what the roots do not vouch for.
//!
//! Built for the phones, and for this crate's own tests, which go the Android way against a test CA.

use std::sync::Arc;

use rustls::ClientConfig;

/// Why a phone makes no connection: no root that parses was handed in ([`set_roots`]). The whole error, as the HTTP
/// transport's and the gateway's failure show it: a connection problem, never a fallback to other roots.
#[cfg(not(target_os = "ios"))]
pub const NO_ROOTS: &str = "E_TLS_NO_ROOTS";

#[cfg(not(target_os = "ios"))]
static ROOTS: std::sync::RwLock<Vec<rustls::pki_types::CertificateDer<'static>>> =
    std::sync::RwLock::new(Vec::new());

/// The system's roots, each certificate as its DER bytes (`X509Certificate.getEncoded()`), in any order. Each call
/// replaces what the last one handed in. A certificate that does not parse is left out, and the others count; if none
/// is left, no connection is made ([`NO_ROOTS`]). A client already running keeps the roots it started with.
#[cfg(not(target_os = "ios"))]
pub fn set_roots(der: Vec<Vec<u8>>) {
    let mut roots = ROOTS
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *roots = der.into_iter().map(Into::into).collect();
}

/// The configuration of every TLS connection on a phone (the instance's HTTP and gateway, the browser sign-in, a link
/// preview's fetch), always with the explicit aws-lc-rs provider: a binary that also links ring has no single default.
pub(crate) fn config() -> Result<ClientConfig, rustls::Error> {
    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    #[cfg(target_os = "ios")]
    let verifier = Arc::new(rustls_platform_verifier::Verifier::new(provider.clone())?);
    let builder =
        ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions()?;
    #[cfg(target_os = "ios")]
    let builder = builder
        .dangerous()
        .with_custom_certificate_verifier(verifier);
    #[cfg(not(target_os = "ios"))]
    let builder = {
        let mut roots = rustls::RootCertStore::empty();
        let given = ROOTS
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (_added, _skipped) = roots.add_parsable_certificates(given.iter().cloned());
        if roots.is_empty() {
            return Err(rustls::Error::General(NO_ROOTS.into()));
        }
        builder.with_root_certificates(roots)
    };
    Ok(builder.with_no_client_auth())
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
    use tokio::net::{TcpListener, TcpStream};

    use super::*;

    fn fixture(name: &str) -> Vec<u8> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tls");
        std::fs::read(dir.join(name)).unwrap()
    }

    /// A TLS server with the test leaf (`tests/fixtures/tls`: IP 127.0.0.1 and `localhost`, under the throwaway test CA).
    async fn server() -> SocketAddr {
        let leaf = CertificateDer::from(fixture("server.der"));
        let key = PrivateKeyDer::Pkcs8(fixture("server.key.der").into());
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![leaf], key)
            .unwrap();
        let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let acceptor = acceptor.clone();
                tokio::spawn(async move { drop(acceptor.accept(tcp).await) });
            }
        });
        addr
    }

    /// A handshake through [`config`] to `addr` for the name `name`: why the certificate was refused, if it was.
    async fn refused(addr: SocketAddr, name: &'static str) -> Option<rustls::CertificateError> {
        let connector = tokio_rustls::TlsConnector::from(Arc::new(config().unwrap()));
        let tcp = TcpStream::connect(addr).await.unwrap();
        let name = ServerName::try_from(name).unwrap();
        let e = connector.connect(name, tcp).await.err()?;
        match e.get_ref().and_then(|e| e.downcast_ref::<rustls::Error>()) {
            Some(rustls::Error::InvalidCertificate(why)) => Some(why.clone()),
            _ => panic!("the handshake failed, but not for its certificate: {e}"),
        }
    }

    fn no_roots() -> bool {
        matches!(config(), Err(rustls::Error::General(code)) if code == NO_ROOTS)
    }

    /// One test, as the roots are the process's: nothing connects before the app hands them in; then exactly what it
    /// hands in is trusted, and only for the names the certificate is for.
    #[tokio::test]
    async fn a_phone_trusts_what_it_is_handed_and_only_for_its_name() {
        use rustls::CertificateError::{NotValidForName, NotValidForNameContext, UnknownIssuer};
        let addr = server().await;
        assert!(no_roots(), "nothing before the roots");
        set_roots(vec![b"not a certificate".to_vec()]);
        assert!(no_roots(), "none that parses");
        set_roots(vec![b"not a certificate".to_vec(), fixture("ca.der")]);
        assert_eq!(
            refused(addr, "localhost").await,
            None,
            "the CA, beside one that does not parse"
        );
        assert_eq!(refused(addr, "127.0.0.1").await, None);
        let other = refused(addr, "example.com").await;
        let for_another_name =
            matches!(other, Some(NotValidForName | NotValidForNameContext { .. }));
        assert!(for_another_name, "another name is refused: {other:?}");
        set_roots(vec![fixture("server.der")]);
        assert_eq!(
            refused(addr, "localhost").await,
            Some(UnknownIssuer),
            "replaced, not added to"
        );
        set_roots(Vec::new());
        assert!(no_roots());
    }
}
