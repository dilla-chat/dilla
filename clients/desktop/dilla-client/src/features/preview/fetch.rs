//! The fetch of one link preview (spec § Link previews, "Fetcher"). Every hop, the page's and the picture's, is held to
//! the same rules, in this order:
//!
//! 1. the URL qualifies ([`host::link_qualifies`]): `https`, default port, a public DNS name, not this instance;
//! 2. its host is looked up once, and **every** answer must be [`address::public`];
//! 3. the connection goes to the first checked answer only: the HTTP client is built for this hop with that address
//!    pinned (`resolve`), so it never looks the name up again (no rebinding between check and connect), through no
//!    proxy, with redirects off, no cookie store, no `Referer`, and only the generic `User-Agent` and
//!    `Accept-Language: en`;
//! 4. a 3xx is followed by hand, at most [`MAX_REDIRECTS`] times, each new URL starting again at 1;
//! 5. the page must be HTML and is read until `</head>` or [`MAX_HEAD_BYTES`]; the picture must be an image of at most
//!    [`MAX_IMAGE_BYTES`].
//!
//! Connect is bounded by [`CONNECT_TIMEOUT`] and the whole fetch, picture included, by [`FETCH_TIMEOUT`]. The card's
//! `url` stays the link the user wrote. Nothing here logs: the caller counts the [`Refused`] outcome.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use tokio::time::{Instant, timeout_at};
use url::Url;

use super::html::{clean, head_meta};
use super::{
    CONNECT_TIMEOUT, FETCH_TIMEOUT, LinkPreview, MAX_DESCRIPTION, MAX_HEAD_BYTES, MAX_IMAGE_BYTES,
    MAX_REDIRECTS, MAX_TITLE, Refused, Resolve, USER_AGENT, address, host,
};

/// The TLS trust a fetch uses: the platform's roots in the app; a test CA alone in the tests (verification is never
/// turned off). Always the explicit aws-lc-rs provider, never the process default (a binary that also links ring has
/// none).
#[derive(Clone)]
pub(crate) struct TlsRoots(Arc<rustls::ClientConfig>);

impl TlsRoots {
    /// The platform's trusted roots; a certificate rustls cannot parse is skipped, as the gateway skips it.
    /// On a phone, the phone's trust ([`crate::tls`]).
    pub(crate) fn platform() -> Result<TlsRoots, rustls::Error> {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        let config = crate::tls::config()?;
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        let config = {
            let mut roots = rustls::RootCertStore::empty();
            let (_added, _skipped) =
                roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
            Self::config_with(roots)?
        };
        Ok(Self::of(config))
    }

    /// Exactly `certs` as the roots (the unit tests, and the end-to-end tests' loopback double).
    #[cfg(any(test, feature = "testing"))]
    pub(crate) fn only(
        certs: Vec<rustls::pki_types::CertificateDer<'static>>,
    ) -> Result<TlsRoots, rustls::Error> {
        let mut roots = rustls::RootCertStore::empty();
        for cert in certs {
            roots.add(cert)?;
        }
        Ok(Self::of(Self::config_with(roots)?))
    }

    #[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
    fn config_with(roots: rustls::RootCertStore) -> Result<rustls::ClientConfig, rustls::Error> {
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        Ok(rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth())
    }

    /// A fetch speaks HTTP/1.1 only.
    fn of(mut config: rustls::ClientConfig) -> TlsRoots {
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        TlsRoots(Arc::new(config))
    }
}

/// Where a hop may connect: which answers pass, and the port. The app has one, [`Net::INTERNET`]; the tests reach a
/// loopback double through a policy of their own and never change the production one.
#[derive(Clone, Copy)]
pub(super) struct Net {
    pub(super) public: fn(IpAddr) -> bool,
    pub(super) port: u16,
}

impl Net {
    pub(super) const INTERNET: Net = Net {
        public: address::public,
        port: 443,
    };
}

/// Fetches the preview of `url` for a client of the instance at `own_host`, connecting as `net` allows (the app:
/// [`Net::INTERNET`]).
pub(super) async fn fetch_with(
    url: &Url,
    own_host: &str,
    r: &dyn Resolve,
    tls: &TlsRoots,
    net: Net,
) -> Result<LinkPreview, Refused> {
    let deadline = Instant::now() + FETCH_TIMEOUT;
    let page = timeout_at(deadline, get(url, own_host, r, tls, net, Want::Page))
        .await
        .map_err(|_| Refused::Timeout)??;
    let meta = head_meta(&page.body);
    let title = clean(meta.title.as_deref().unwrap_or(""), MAX_TITLE);
    let description = clean(meta.description.as_deref().unwrap_or(""), MAX_DESCRIPTION);
    if title.is_empty() && description.is_empty() {
        return Err(Refused::NoMetadata);
    }
    // The picture is resolved against the page as finally fetched, and shares what is left of the fetch's time: when
    // it fails in any way the card goes without it.
    let picture = meta
        .image
        .as_deref()
        .and_then(|src| page.url.join(src.trim()).ok());
    let image = match picture {
        Some(src) => timeout_at(deadline, async {
            let got = get(&src, own_host, r, tls, net, Want::Image).await.ok()?;
            tokio::task::spawn_blocking(move || super::image::preview_image(&got.body))
                .await
                .ok()
                .flatten()
        })
        .await
        .ok()
        .flatten(),
        None => None,
    };
    Ok(LinkPreview {
        url: url.as_str().to_owned(),
        title,
        description,
        image,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Want {
    Page,
    Image,
}

/// A fetched body and the URL it came from (after redirects).
pub(super) struct Got {
    pub(super) url: Url,
    pub(super) body: Vec<u8>,
}

/// One resource under the hop rules in this module's comment.
pub(super) async fn get(
    url: &Url,
    own_host: &str,
    r: &dyn Resolve,
    tls: &TlsRoots,
    net: Net,
    want: Want,
) -> Result<Got, Refused> {
    let mut current = url.clone();
    let mut redirects = 0;
    loop {
        if !host::link_qualifies(&current, own_host) {
            return Err(Refused::Address);
        }
        let name = current.host_str().ok_or(Refused::Address)?.to_owned();
        let answers = r.lookup(&name).await.map_err(|_| Refused::Other)?;
        let Some(&first) = answers.first() else {
            return Err(Refused::Other);
        };
        if !answers.iter().all(|ip| (net.public)(*ip)) {
            return Err(Refused::Address);
        }
        let client = client_for(&name, SocketAddr::new(first, net.port), tls)?;
        let accept = match want {
            Want::Page => "text/html,application/xhtml+xml",
            Want::Image => "image/*",
        };
        let mut response = client
            .get(current.clone())
            .header(http::header::ACCEPT, accept)
            .header(http::header::ACCEPT_LANGUAGE, "en")
            .send()
            .await
            .map_err(refused_by)?;
        let status = response.status();
        if status.is_redirection() {
            if redirects == MAX_REDIRECTS {
                return Err(Refused::Other);
            }
            let next = response
                .headers()
                .get(http::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|location| current.join(location).ok())
                .ok_or(Refused::Other)?;
            redirects += 1;
            current = next;
            continue;
        }
        if !status.is_success() {
            return Err(Refused::Other);
        }
        let mime = response
            .headers()
            .get(http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.split(';').next())
            .map(|v| v.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let body = match want {
            Want::Page => {
                if mime != "text/html" && mime != "application/xhtml+xml" {
                    return Err(Refused::NotHtml);
                }
                read_head(&mut response).await?
            }
            Want::Image => {
                if !mime.starts_with("image/") {
                    return Err(Refused::Other);
                }
                if response
                    .content_length()
                    .is_some_and(|n| n > MAX_IMAGE_BYTES as u64)
                {
                    return Err(Refused::TooLarge);
                }
                read_image(&mut response).await?
            }
        };
        return Ok(Got { url: current, body });
    }
}

/// The HTTP client of one hop: `host` pinned to the checked `addr`, nothing else of the platform's network setup.
fn client_for(host: &str, addr: SocketAddr, tls: &TlsRoots) -> Result<reqwest::Client, Refused> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .referer(false)
        .resolve(host, addr)
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(USER_AGENT)
        .https_only(true)
        .http1_only()
        .pool_max_idle_per_host(0)
        .tls_backend_preconfigured((*tls.0).clone())
        .build()
        .map_err(|_| Refused::Other)
}

fn refused_by(e: reqwest::Error) -> Refused {
    if e.is_timeout() {
        Refused::Timeout
    } else {
        Refused::Other
    }
}

/// The page up to and including `</head>`, or its first [`MAX_HEAD_BYTES`] when it has none that early; the rest is
/// never read.
async fn read_head(response: &mut reqwest::Response) -> Result<Vec<u8>, Refused> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(refused_by)? {
        let from = body.len().saturating_sub(b"</head".len());
        let take = chunk.len().min(MAX_HEAD_BYTES - body.len());
        body.extend_from_slice(&chunk[..take]);
        let closed = body[from..]
            .windows(b"</head".len())
            .any(|w| w.eq_ignore_ascii_case(b"</head"));
        if closed || body.len() >= MAX_HEAD_BYTES {
            break;
        }
    }
    Ok(body)
}

/// The whole picture, refused as soon as it passes [`MAX_IMAGE_BYTES`].
async fn read_image(response: &mut reqwest::Response) -> Result<Vec<u8>, Refused> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(refused_by)? {
        if body.len() + chunk.len() > MAX_IMAGE_BYTES {
            return Err(Refused::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}
