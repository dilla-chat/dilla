//! Link previews made by the sender's own app (spec § Link previews; Jonas: the sender fetches, off by default).
//!
//! Settings › Privacy › Link previews turns them on for this device (`preview.links`, a per-instance device pref,
//! default off). While on, the composer asks [`Previews::want`] for each qualifying link it settles on; the fetch runs
//! here under the SSRF rules of [`fetch`], at most [`IN_FLIGHT`] at once, and its result is kept in memory for
//! [`CACHE_TTL`] (never on disk). A preview ready at send rides in the message's envelope (`previews`, at most two);
//! receivers never fetch anything, they draw the card from the message alone.
//!
//! Nothing here logs: no URL, host, address, title, description or image reaches a log line at any level. The outcome
//! of each fetch is counted ([`PreviewCounters`]) and nothing else is kept.

pub mod address;
pub(crate) mod fetch;
pub mod host;
pub mod html;
pub mod image;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tokio::sync::{Semaphore, watch};
use url::Url;

use crate::client::{Client, Inner};

pub(crate) use fetch::TlsRoots;

/// Connecting to a page or picture.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// The whole fetch of one preview, its picture included.
pub const FETCH_TIMEOUT: Duration = Duration::from_secs(8);
/// The most of a page read looking for `</head>` (512 KiB).
pub const MAX_HEAD_BYTES: usize = 524_288;
/// The most a preview's picture may be, downloaded (2 MiB).
pub const MAX_IMAGE_BYTES: usize = 2_097_152;
/// The longest side a preview's picture may claim in its header.
pub const MAX_IMAGE_SIDE: u32 = 4096;
/// Redirects followed by hand, each hop checked again.
pub const MAX_REDIRECTS: usize = 3;
/// Fetches running at once.
pub const IN_FLIGHT: usize = 2;
/// How long a result is kept in memory.
pub const CACHE_TTL: Duration = Duration::from_secs(600);
/// The only identification a fetch sends (answer 6: naming the app would tell every site who uses Dilla).
pub const USER_AGENT: &str = "Mozilla/5.0 (compatible; LinkPreview/1.0)";
/// A preview's title, in bytes, cut at a character boundary (the envelope's limit).
pub const MAX_TITLE: usize = dilla_core::envelope::MAX_TITLE;
/// A preview's description, in bytes, cut at a character boundary (the envelope's limit).
pub const MAX_DESCRIPTION: usize = dilla_core::envelope::MAX_DESCRIPTION;
/// The longest link a preview is made for, in bytes (the envelope's url limit): a longer one gets no card, so a post
/// carrying it never fails the envelope's check.
pub const MAX_URL: usize = dilla_core::envelope::MAX_URL;
/// A preview's JPEG, in bytes (the envelope's limit).
pub const MAX_PREVIEW_IMAGE: usize = dilla_core::envelope::MAX_PREVIEW_IMAGE;

/// The device pref that turns link previews on; absent means off.
pub const PREF_KEY: &str = "preview.links";

/// The most results kept at once; the oldest goes first.
const MAX_CACHED: usize = 128;

/// A preview as the sender's app made it, as it rides in the envelope: `url` is the link as written, `title` and
/// `description` cleaned and cut, `image` a JPEG of at most 16 384 bytes.
#[derive(Clone, PartialEq, Eq)]
pub struct LinkPreview {
    pub url: String,
    pub title: String,
    pub description: String,
    pub image: Option<Vec<u8>>,
}

/// Prints nothing of the preview: all four fields are message content.
impl std::fmt::Debug for LinkPreview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("LinkPreview { .. }")
    }
}

/// Why a fetch made no preview. The counters take it; nothing logs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// A hop's URL does not qualify, or one of its host's answers is not a public address.
    Address,
    /// The connect or the whole fetch ran out of time.
    Timeout,
    /// The picture is over 2 MiB.
    TooLarge,
    /// The page is not HTML.
    NotHtml,
    /// The page has neither a title nor a description.
    NoMetadata,
    /// Anything else: a lookup or connection failure, a TLS failure, an HTTP error status, too many redirects.
    Other,
}

/// How the fetches of this session ended, by outcome (the only trace a fetch leaves).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PreviewCounters {
    pub made: u64,
    pub refused_address: u64,
    pub timeout: u64,
    pub too_large: u64,
    pub no_metadata: u64,
}

/// Looks a host name up. The app's is the system's; the tests answer what they need.
#[async_trait::async_trait]
pub(crate) trait Resolve: Send + Sync {
    async fn lookup(&self, host: &str) -> io::Result<Vec<IpAddr>>;
}

/// The platform's resolver, through `tokio::net::lookup_host`.
pub(crate) struct SystemResolver;

#[async_trait::async_trait]
impl Resolve for SystemResolver {
    async fn lookup(&self, host: &str) -> io::Result<Vec<IpAddr>> {
        Ok(tokio::net::lookup_host((host, 443))
            .await?
            .map(|a| a.ip())
            .collect())
    }
}

type Slot = watch::Sender<Option<Option<LinkPreview>>>;

struct Entry {
    at: Instant,
    slot: Slot,
}

/// What every [`Previews`] handle of a client shares.
pub(crate) struct Runtime {
    cache: Mutex<HashMap<String, Entry>>,
    slots: Arc<Semaphore>,
    tls: OnceLock<Option<TlsRoots>>,
    made: AtomicU64,
    refused_address: AtomicU64,
    timeout: AtomicU64,
    too_large: AtomicU64,
    no_metadata: AtomicU64,
}

impl Default for Runtime {
    fn default() -> Self {
        Runtime {
            cache: Mutex::default(),
            slots: Arc::new(Semaphore::new(IN_FLIGHT)),
            tls: OnceLock::new(),
            made: AtomicU64::new(0),
            refused_address: AtomicU64::new(0),
            timeout: AtomicU64::new(0),
            too_large: AtomicU64::new(0),
            no_metadata: AtomicU64::new(0),
        }
    }
}

impl Runtime {
    fn count(&self, outcome: &Result<LinkPreview, Refused>) {
        let counter = match outcome {
            Ok(_) => &self.made,
            Err(Refused::Address) => &self.refused_address,
            Err(Refused::Timeout) => &self.timeout,
            Err(Refused::TooLarge) => &self.too_large,
            Err(Refused::NoMetadata) => &self.no_metadata,
            Err(Refused::NotHtml | Refused::Other) => return,
        };
        counter.fetch_add(1, Ordering::Relaxed);
    }

    fn counters(&self) -> PreviewCounters {
        PreviewCounters {
            made: self.made.load(Ordering::Relaxed),
            refused_address: self.refused_address.load(Ordering::Relaxed),
            timeout: self.timeout.load(Ordering::Relaxed),
            too_large: self.too_large.load(Ordering::Relaxed),
            no_metadata: self.no_metadata.load(Ordering::Relaxed),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Entry>> {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The slot of `written`: a fresh cached one, or a new one whose fetch starts on `rt` with `resolver` and the
    /// trust `tls` gives (the platform's roots, read once, in the app).
    fn want(
        self: &Arc<Self>,
        written: String,
        url: Url,
        own_host: String,
        rt: &tokio::runtime::Handle,
        resolver: Arc<dyn Resolve>,
        tls: Option<TlsRoots>,
    ) -> watch::Receiver<Option<Option<LinkPreview>>> {
        self.want_on(
            written,
            url,
            own_host,
            rt,
            resolver,
            tls,
            fetch::Net::INTERNET,
        )
    }

    /// [`Runtime::want`] under the connect policy `net`: the app's is [`fetch::Net::INTERNET`]; only the end-to-end
    /// tests' loopback double ([`Previews::want_through`]) has another.
    #[allow(clippy::too_many_arguments)]
    fn want_on(
        self: &Arc<Self>,
        written: String,
        url: Url,
        own_host: String,
        rt: &tokio::runtime::Handle,
        resolver: Arc<dyn Resolve>,
        tls: Option<TlsRoots>,
        net: fetch::Net,
    ) -> watch::Receiver<Option<Option<LinkPreview>>> {
        let mut cache = self.lock();
        cache.retain(|_, e| e.at.elapsed() < CACHE_TTL);
        if let Some(entry) = cache.get(&written) {
            return entry.slot.subscribe();
        }
        if cache.len() >= MAX_CACHED
            && let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, e)| e.at)
                .map(|(k, _)| k.clone())
        {
            cache.remove(&oldest);
        }
        let (slot, rx) = watch::channel(None);
        cache.insert(
            written.clone(),
            Entry {
                at: Instant::now(),
                slot: slot.clone(),
            },
        );
        drop(cache);
        let me = Arc::clone(self);
        rt.spawn(async move {
            let Ok(_turn) = Arc::clone(&me.slots).acquire_owned().await else {
                return;
            };
            let tls = match tls {
                Some(tls) => Some(tls),
                None => me.platform_tls().await,
            };
            let outcome = match tls {
                Some(tls) => fetch::fetch_with(&url, &own_host, resolver.as_ref(), &tls, net).await,
                None => Err(Refused::Other),
            };
            me.count(&outcome);
            let card = outcome.ok().map(|mut p| {
                p.url = written;
                p
            });
            slot.send_replace(Some(card));
        });
        rx
    }

    /// The platform's roots, read once (on a blocking thread: the platform store is files and system calls).
    async fn platform_tls(self: &Arc<Self>) -> Option<TlsRoots> {
        if let Some(tls) = self.tls.get() {
            return tls.clone();
        }
        let read = tokio::task::spawn_blocking(|| TlsRoots::platform().ok())
            .await
            .ok()
            .flatten();
        self.tls.get_or_init(|| read).clone()
    }

    fn clear(&self) {
        self.lock().clear();
    }
}

/// The parsed link when `written` may be previewed at all for a client of the instance at `own_host`.
pub(crate) fn wanted(written: &str, own_host: &str) -> Option<Url> {
    // The card's url is `written` itself; one over the envelope's limit would fail the whole send.
    if written.len() > MAX_URL {
        return None;
    }
    let parsed = Url::parse(written).ok()?;
    host::link_qualifies(&parsed, own_host).then_some(parsed)
}

/// `Client::previews()`: this device's link previews.
#[derive(Clone)]
pub struct Previews {
    inner: Arc<Inner>,
}

impl Client {
    pub fn previews(&self) -> Previews {
        Previews {
            inner: self.inner().clone(),
        }
    }
}

impl Previews {
    /// Whether this device makes previews of the links its user writes (default off).
    pub fn enabled(&self) -> bool {
        self.inner.prefs().get::<bool>(PREF_KEY).unwrap_or(false)
    }

    /// Turns previews on or off for this device. Off also forgets every result held.
    pub fn set_enabled(&self, on: bool) {
        // A pref that cannot be written leaves the setting as it was; the switch reads `enabled` again.
        let _ = self.inner.prefs().set(PREF_KEY, &on);
        if !on {
            self.inner.previews().clear();
        }
    }

    /// The preview of `url`, a link as the user wrote it: `None` while it is fetched, then `Some(Some(card))`, or
    /// `Some(None)` when there is no card (previews off, a link that does not qualify, any refusal). Asking again
    /// within ten minutes answers from memory; at most two fetches run at once.
    pub fn want(&self, url: String) -> watch::Receiver<Option<Option<LinkPreview>>> {
        let none = || watch::channel(Some(None)).1;
        if !self.enabled() {
            return none();
        }
        let own_host = self.inner.instance_host().to_owned();
        let Some(parsed) = wanted(&url, &own_host) else {
            return none();
        };
        self.inner.previews().want(
            url,
            parsed,
            own_host,
            self.inner.runtime(),
            Arc::new(SystemResolver),
            None,
        )
    }

    /// How this session's fetches ended.
    pub fn counters(&self) -> PreviewCounters {
        self.inner.previews().counters()
    }

    /// [`Previews::want`] with the internet replaced by `double` (feature `testing`; the end-to-end tests): every host
    /// name resolves to 127.0.0.1, a loopback answer passes the address rule, the fetch connects to the double's port,
    /// and only the double's CA is trusted. Everything else (the setting, the qualifying link, the cache, the counters)
    /// is the app's.
    #[cfg(feature = "testing")]
    pub fn want_through(
        &self,
        url: String,
        double: &LoopbackDouble,
    ) -> watch::Receiver<Option<Option<LinkPreview>>> {
        let none = || watch::channel(Some(None)).1;
        if !self.enabled() {
            return none();
        }
        let own_host = self.inner.instance_host().to_owned();
        let Some(parsed) = wanted(&url, &own_host) else {
            return none();
        };
        let Ok(tls) = TlsRoots::only(vec![rustls::pki_types::CertificateDer::from(
            double.ca_der.clone(),
        )]) else {
            return none();
        };
        self.inner.previews().want_on(
            url,
            parsed,
            own_host,
            self.inner.runtime(),
            Arc::new(Loopback),
            Some(tls),
            fetch::Net {
                public: loopback_or_public,
                port: double.port,
            },
        )
    }
}

/// An HTTPS double on 127.0.0.1 that [`Previews::want_through`] fetches from (feature `testing`).
#[cfg(feature = "testing")]
#[derive(Clone, Debug)]
pub struct LoopbackDouble {
    /// The port it listens on.
    pub port: u16,
    /// The DER of the CA that signed its certificate (`tests/fixtures/preview-tls/ca.der`).
    pub ca_der: Vec<u8>,
}

/// Every name is 127.0.0.1 (feature `testing`).
#[cfg(feature = "testing")]
struct Loopback;

#[cfg(feature = "testing")]
#[async_trait::async_trait]
impl Resolve for Loopback {
    async fn lookup(&self, _host: &str) -> io::Result<Vec<IpAddr>> {
        Ok(vec![IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)])
    }
}

/// The production address rule, and also 127/8 where the double listens (feature `testing`).
#[cfg(feature = "testing")]
fn loopback_or_public(ip: IpAddr) -> bool {
    ip.is_loopback() || address::public(ip)
}
