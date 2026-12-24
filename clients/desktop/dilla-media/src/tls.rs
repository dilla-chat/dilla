//! TLS for LiveKit's signalling socket. dillad hands out `wss://<host>` rooms; LiveKit's native transport
//! (livekit-net, tokio-tungstenite 0.29) opens them with rustls, built here with the `rustls-tls-native-roots` feature
//! (the OS's roots). Its `ClientConfig::builder()` takes the process-wide rustls provider, and rustls is built with both
//! ring and aws-lc-rs in this binary, so none is chosen on its own: [`ensure_provider`] installs aws-lc-rs (the one the
//! gateway socket uses, dilla-client gateway) before a room is entered.

/// Installs aws-lc-rs as the process's rustls provider unless one is installed already. Idempotent and cheap.
pub fn ensure_provider() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        // Another thread may install one first: either provider is fine, so that error is ignored.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    /// The regression of the macOS report "Could not join voice": a `wss://` room failed before any byte left the
    /// machine because the signalling socket had no TLS. Here the socket reaches a local listener that is no TLS server:
    /// the attempt must get as far as a TLS handshake (and fail it), never "TLS support not compiled in", and never
    /// panic for want of a rustls provider.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn wss_rooms_reach_a_tls_handshake() {
        super::ensure_provider();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let _ = s.write_all(b"HTTP/1.1 400 Not TLS\r\n\r\n");
            }
        });
        let ws = livekit_net::ws_client().expect("the native transport");
        let res = ws
            .connect(format!("wss://127.0.0.1:{port}/rtc"), Vec::new(), 5_000)
            .await;
        let err = match res {
            Ok(_) => panic!("a plain TCP listener completed a TLS handshake"),
            Err(e) => e.to_string(),
        };
        assert!(
            !err.contains("TLS support not compiled in"),
            "the signalling socket has no TLS: {err}"
        );
        let _ = server.join();
    }
}
