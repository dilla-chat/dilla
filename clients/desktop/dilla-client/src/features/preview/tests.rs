//! The link-preview fetcher against a local double: a `tokio-rustls` HTTPS listener on loopback with a throwaway test
//! CA (`tests/fixtures/preview-tls/`: `ca.der`, its key discarded, and a leaf for `example.com`, `example.org`,
//! `example.net` and their subdomains, made by `openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256` and
//! `openssl x509 -req`), and a fake resolver. Nothing reaches the internet: the production address check refuses
//! loopback, so the fetches that must connect run under a test policy that also admits 127/8 ([`loopback_too`]); the
//! production policy itself is proven to refuse it.

use std::collections::HashMap;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use super::address::public;
use super::fetch::{Net, Want, fetch_with, get};
use super::host::link_qualifies;
use super::html::{clean, head_meta};
use super::image::preview_image;
use super::*;

const OWN_HOST: &str = "chat.example.net";

fn ip(s: &str) -> IpAddr {
    s.parse().unwrap()
}

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

// ---- the address rule ----

#[test]
fn every_refused_range_is_refused() {
    let refused = [
        // 0/8, 10/8, 100.64/10, 127/8, 169.254/16, 172.16/12, 192.0.0/24, 192.0.2/24, 192.168/16, 198.18/15,
        // 198.51.100/24, 203.0.113/24, 224/4, 240/4
        "0.0.0.0",
        "0.1.2.3",
        "10.0.0.1",
        "10.255.255.255",
        "100.64.0.1",
        "100.127.255.254",
        "127.0.0.1",
        "127.9.9.9",
        "169.254.169.254",
        "172.16.0.1",
        "172.31.255.255",
        "192.0.0.1",
        "192.0.2.1",
        "192.168.1.1",
        "198.18.0.1",
        "198.19.255.255",
        "198.51.100.7",
        "203.0.113.9",
        "224.0.0.1",
        "239.255.255.250",
        "240.0.0.1",
        "255.255.255.255",
        // ::, ::1, fc00::/7, fe80::/10, ff00::/8, 2001:db8::/32, 100::/64
        "::",
        "::1",
        "fc00::1",
        "fd12:3456::1",
        "fe80::1",
        "febf::1",
        "ff02::1",
        "2001:db8::1",
        "100::1",
        // v4-mapped, v4-compatible, NAT64 and 6to4 judged by the IPv4 they carry
        "::ffff:10.0.0.1",
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "::10.0.0.1",
        "64:ff9b::a00:1",
        "64:ff9b::7f00:1",
        "2002:a00:1::",
        "2002:7f00:1::1",
    ];
    for a in refused {
        assert!(!public(ip(a)), "{a} must be refused");
    }
    let open = [
        "1.1.1.1",
        "8.8.8.8",
        "11.0.0.1",
        "100.63.255.255",
        "100.128.0.1",
        "172.15.255.255",
        "172.32.0.1",
        "192.0.1.1",
        "198.20.0.1",
        "223.255.255.255",
        "2606:4700::1111",
        "2a00:1450:4001::1",
        "::ffff:1.1.1.1",
        "64:ff9b::101:101",
        "2002:101:101::",
    ];
    for a in open {
        assert!(public(ip(a)), "{a} is on the open internet");
    }
}

/// IPv6 is an allowlist (fix round 1): an embedded IPv4 is unwrapped and judged as IPv4; otherwise only global unicast
/// `2000::/3` passes, less `2001::/23` (Teredo, ORCHID and the other IETF assignments), `2001:db8::/32` and `3fff::/20`.
#[test]
fn ipv6_is_an_allowlist() {
    for a in [
        "64:ff9b:1::a00:1",
        "64:ff9b:1::101:101",
        "fec0::1",
        "2001:0:4136:e378:8000:63bf:3fff:fdd2",
        "2001::1",
        "::ffff:0:a00:1",
        "::ffff:0:7f00:1",
        "3fff::1",
        "3fff:fff::1",
        "2001:10::1",
        "2001:20::1",
        "2001:1ff::1",
        "5f00::1",
        "4000::1",
        "e000::1",
        "100:0:0:1::1",
        "2002:a00:1:1234::1",
        "2002:c0a8:101::1",
    ] {
        assert!(!public(ip(a)), "{a} must be refused");
    }
    for a in [
        "2a00:1450::1",
        "2a00:1450:4001::1",
        "2606:4700::1111",
        "2001:200::1",
        "3ffe::1",
        "::ffff:0:101:101",
        "2002:101:101:1234::1",
    ] {
        assert!(public(ip(a)), "{a} is on the open internet");
    }
}

#[test]
fn hosts_that_never_qualify() {
    let never = [
        "http://example.com/",
        "https://example.com:8443/",
        "https://example.com:443x/",
        "https://192.0.2.1/",
        "https://1.1.1.1/",
        "https://[::1]/",
        "https://[2606:4700::1111]/",
        "https://0x7f000001/",
        "https://localhost/",
        "https://a.localhost/",
        "https://a.local/",
        "https://a.internal/",
        "https://a.lan/",
        "https://x.home.arpa/",
        "https://x.onion/",
        "https://x.test/",
        "https://x.invalid/",
        "https://x.example/",
        "https://intranet/",
        "https://chat.example.net/",
        "https://CHAT.example.net/x",
        "https://a.notasuffix/",
        "https://co.uk/",
        "https://example.com./",
        "https://user:pw@example.com/",
        "ftp://example.com/",
    ];
    for u in never {
        let Ok(parsed) = Url::parse(u) else {
            continue;
        };
        assert!(!link_qualifies(&parsed, OWN_HOST), "{u} must not qualify");
    }
    // A link longer than the envelope's url limit makes no card: the send must never fail on it.
    let long = format!("https://example.com/{}", "a".repeat(MAX_URL));
    assert!(link_qualifies(&url(&long), OWN_HOST));
    assert!(wanted(&long, OWN_HOST).is_none());
    let edge = format!("https://example.com/{}", "a".repeat(MAX_URL - 20));
    assert_eq!(edge.len(), MAX_URL);
    assert!(wanted(&edge, OWN_HOST).is_some());
    assert!(wanted("not a url", OWN_HOST).is_none());
    assert!(wanted("https://chat.example.net/x", OWN_HOST).is_none());
    for u in [
        "https://example.com/",
        "https://example.com:443/page",
        "https://www.bbc.co.uk/news?x=1#y",
        "https://sub.example.org/a/b",
        "https://example.net/",
    ] {
        assert!(link_qualifies(&url(u), OWN_HOST), "{u} qualifies");
    }
}

// ---- the double ----

/// A request as the double saw it.
#[derive(Clone, Debug)]
struct Seen {
    /// The double's own address the connection arrived on.
    local: IpAddr,
    path: String,
    headers: HashMap<String, String>,
}

/// What the double answers.
struct Reply {
    head: String,
    body: Vec<u8>,
    /// Waits this long before answering.
    stall: Duration,
}

fn reply(status: &str, headers: &[(&str, &str)], body: impl Into<Vec<u8>>) -> Reply {
    let body = body.into();
    let mut head = format!("HTTP/1.1 {status}\r\nconnection: close\r\n");
    for (k, v) in headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!("content-length: {}\r\n\r\n", body.len()));
    Reply {
        head,
        body,
        stall: Duration::ZERO,
    }
}

fn html(body: &str) -> Reply {
    reply(
        "200 OK",
        &[("content-type", "text/html; charset=utf-8")],
        body,
    )
}

fn redirect(to: &str) -> Reply {
    reply(
        "302 Found",
        &[("location", to), ("set-cookie", "sid=1")],
        "",
    )
}

type Handler = Arc<dyn Fn(&str) -> Reply + Send + Sync>;

struct Double {
    port: u16,
    seen: Arc<Mutex<Vec<Seen>>>,
    /// Whether a second listener on 127.0.0.2 (same port) runs: not every platform routes all of 127/8.
    second: bool,
}

impl Double {
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    fn net(&self) -> Net {
        Net {
            public: loopback_too,
            port: self.port,
        }
    }
}

/// The tests' policy: the production rule, and also 127/8, where the double listens.
fn loopback_too(ip: IpAddr) -> bool {
    matches!(ip, IpAddr::V4(v4) if v4.octets()[0] == 127) || public(ip)
}

fn fixture(name: &str) -> Vec<u8> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/preview-tls");
    std::fs::read(dir.join(name)).unwrap()
}

fn roots() -> TlsRoots {
    TlsRoots::only(vec![rustls::pki_types::CertificateDer::from(fixture(
        "ca.der",
    ))])
    .unwrap()
}

async fn double(handler: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Double {
    let handler: Handler = Arc::new(handler);
    let leaf = rustls::pki_types::CertificateDer::from(fixture("server.der"));
    let key = rustls::pki_types::PrivateKeyDer::Pkcs8(fixture("server.key.der").into());
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![leaf], key)
    .unwrap();
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(server));
    let first = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = first.local_addr().unwrap().port();
    let second = TcpListener::bind(("127.0.0.2", port)).await.ok();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let has_second = second.is_some();
    for listener in std::iter::once(first).chain(second) {
        let (acceptor, handler, seen) = (acceptor.clone(), handler.clone(), seen.clone());
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let local = tcp.local_addr().unwrap().ip();
                let (acceptor, handler, seen) = (acceptor.clone(), handler.clone(), seen.clone());
                tokio::spawn(async move {
                    let Ok(mut tls) = acceptor.accept(tcp).await else {
                        return;
                    };
                    let mut buf = Vec::new();
                    let mut chunk = [0u8; 4096];
                    while !buf.windows(4).any(|w| w == b"\r\n\r\n") && buf.len() < 65_536 {
                        match tls.read(&mut chunk).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => buf.extend_from_slice(&chunk[..n]),
                        }
                    }
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    let mut lines = text.split("\r\n");
                    let path = lines
                        .next()
                        .and_then(|l| l.split(' ').nth(1))
                        .unwrap_or("")
                        .to_owned();
                    let headers = lines
                        .take_while(|l| !l.is_empty())
                        .filter_map(|l| l.split_once(':'))
                        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
                        .collect();
                    seen.lock().unwrap().push(Seen {
                        local,
                        path: path.clone(),
                        headers,
                    });
                    let r = handler(&path);
                    tokio::time::sleep(r.stall).await;
                    let _ = tls.write_all(r.head.as_bytes()).await;
                    let _ = tls.write_all(&r.body).await;
                    let _ = tls.shutdown().await;
                });
            }
        });
    }
    Double {
        port,
        seen,
        second: has_second,
    }
}

/// Answers each host from a script: the n-th lookup of a host gets its n-th answer, the last one again after that.
#[derive(Default)]
struct FakeResolver {
    answers: HashMap<String, Vec<Vec<IpAddr>>>,
    lookups: Mutex<HashMap<String, usize>>,
    total: AtomicUsize,
}

impl FakeResolver {
    fn with(mut self, host: &str, answers: &[&[&str]]) -> Self {
        self.answers.insert(
            host.to_owned(),
            answers
                .iter()
                .map(|a| a.iter().map(|s| ip(s)).collect())
                .collect(),
        );
        self
    }

    fn lookups(&self, host: &str) -> usize {
        self.lookups.lock().unwrap().get(host).copied().unwrap_or(0)
    }
}

#[async_trait::async_trait]
impl Resolve for FakeResolver {
    async fn lookup(&self, host: &str) -> io::Result<Vec<IpAddr>> {
        self.total.fetch_add(1, Ordering::SeqCst);
        let n = {
            let mut l = self.lookups.lock().unwrap();
            let n = l.entry(host.to_owned()).or_default();
            *n += 1;
            *n - 1
        };
        let script = self
            .answers
            .get(host)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such host"))?;
        Ok(script[n.min(script.len() - 1)].clone())
    }
}

const PAGE: &str = "<html><head><title>Hello</title>\
    <meta name=\"description\" content=\"A page\"></head><body>x</body></html>";

// ---- the fetcher ----

#[tokio::test]
async fn any_private_answer_refuses_and_the_connect_uses_the_checked_address() {
    let d = double(|_| html(PAGE)).await;
    let tls = roots();

    // One public answer and one private one: refused before any connection, under the production rule and the tests'.
    let mixed = FakeResolver::default().with("example.com", &[&["1.1.1.1", "10.0.0.1"]]);
    let got = fetch_with(
        &url("https://example.com/"),
        OWN_HOST,
        &mixed,
        &tls,
        Net::INTERNET,
    )
    .await;
    assert_eq!(got, Err(Refused::Address));
    let mixed = FakeResolver::default().with("example.com", &[&["127.0.0.1", "10.0.0.1"]]);
    let got = fetch_with(
        &url("https://example.com/"),
        OWN_HOST,
        &mixed,
        &tls,
        d.net(),
    )
    .await;
    assert_eq!(got, Err(Refused::Address));
    for private in ["::ffff:10.0.0.1", "64:ff9b::a00:1", "2002:a00:1::"] {
        let r = FakeResolver::default().with("example.com", &[&["127.0.0.1", private]]);
        let got = fetch_with(&url("https://example.com/"), OWN_HOST, &r, &tls, d.net()).await;
        assert_eq!(got, Err(Refused::Address), "{private}");
    }
    // The production rule refuses the loopback double itself.
    let looped = FakeResolver::default().with("example.com", &[&["127.0.0.1"]]);
    let got = fetch_with(
        &url("https://example.com/"),
        OWN_HOST,
        &looped,
        &tls,
        Net {
            port: d.port,
            ..Net::INTERNET
        },
    )
    .await;
    assert_eq!(got, Err(Refused::Address));
    assert!(d.seen().is_empty(), "no refused fetch reached the double");

    // A resolver that would answer differently the second time: the hop looks up once and connects to what it checked.
    let rebinding = FakeResolver::default().with(
        "example.com",
        &[&["127.0.0.1"], &["127.0.0.2"], &["127.0.0.2"]],
    );
    let card = fetch_with(
        &url("https://example.com/"),
        OWN_HOST,
        &rebinding,
        &tls,
        d.net(),
    )
    .await
    .expect("a card from the checked address");
    assert_eq!(card.title, "Hello");
    assert_eq!(
        rebinding.lookups("example.com"),
        1,
        "one lookup, no second resolution"
    );
    let seen = d.seen();
    assert_eq!(seen.len(), 1);
    assert!(
        seen.iter()
            .all(|s| s.local == IpAddr::V4(Ipv4Addr::LOCALHOST)),
        "only the checked address was connected to (second listener running: {})",
        d.second
    );
}

#[tokio::test]
async fn redirects_are_rechecked_and_capped() {
    let d = double(|path| match path {
        "/to-ip" => redirect("https://127.0.0.1/"),
        "/to-http" => redirect("http://example.com/page"),
        "/to-mapped" => redirect("https://mapped.example.com/"),
        "/to-nat64" => redirect("https://nat64.example.com/"),
        "/to-6to4" => redirect("https://sixtofour.example.com/"),
        "/to-own" => redirect("https://chat.example.net/"),
        "/r4" => redirect("/r3"),
        "/r3" => redirect("https://www.example.org/r2"),
        "/r2" => redirect("/r1"),
        "/r1" => redirect("/page"),
        "/page" => html(PAGE),
        _ => reply("404 Not Found", &[], ""),
    })
    .await;
    let tls = roots();
    let r = || {
        FakeResolver::default()
            .with("example.com", &[&["127.0.0.1"]])
            .with("www.example.org", &[&["127.0.0.1"]])
            .with("mapped.example.com", &[&["::ffff:10.0.0.1"]])
            .with("nat64.example.com", &[&["64:ff9b::a00:1"]])
            .with("sixtofour.example.com", &[&["2002:a00:1::"]])
            .with("chat.example.net", &[&["127.0.0.1"]])
    };
    for path in [
        "/to-ip",
        "/to-http",
        "/to-mapped",
        "/to-nat64",
        "/to-6to4",
        "/to-own",
    ] {
        let resolver = r();
        let got = fetch_with(
            &url(&format!("https://example.com{path}")),
            OWN_HOST,
            &resolver,
            &tls,
            d.net(),
        )
        .await;
        assert_eq!(got, Err(Refused::Address), "{path}");
        assert_eq!(resolver.lookups("chat.example.net"), 0);
    }
    // Three redirects are followed, each hop looked up and checked again; the card keeps the written link.
    let resolver = r();
    let written = url("https://example.com/r3");
    let card = fetch_with(&written, OWN_HOST, &resolver, &tls, d.net())
        .await
        .expect("three redirects are followed");
    assert_eq!(card.url, written.as_str());
    assert_eq!(card.title, "Hello");
    // /r3 on example.com, then /r2, /r1 and /page on www.example.org: every hop is looked up and checked again.
    assert_eq!(resolver.lookups("example.com"), 1);
    assert_eq!(
        resolver.lookups("www.example.org"),
        3,
        "each hop is checked again"
    );
    // A fourth is not.
    let resolver = r();
    let before = d.seen().len();
    let got = fetch_with(
        &url("https://example.com/r4"),
        OWN_HOST,
        &resolver,
        &tls,
        d.net(),
    )
    .await;
    assert_eq!(got, Err(Refused::Other));
    let paths: Vec<String> = d.seen()[before..].iter().map(|s| s.path.clone()).collect();
    assert_eq!(
        paths,
        ["/r4", "/r3", "/r2", "/r1"],
        "the fourth hop is never asked for"
    );
}

#[tokio::test]
async fn limits_trip_quietly() {
    let late = format!(
        "<html><head><title>Big</title>{}<meta property=\"og:title\" content=\"Late\"></head>",
        "<!-- filler -->".repeat(600 * 1024 / 15)
    );
    let d = double(move |path| match path {
        "/slow" => Reply {
            stall: FETCH_TIMEOUT + Duration::from_secs(1),
            ..html(PAGE)
        },
        "/big" => html(&late),
        "/plain" => reply("200 OK", &[("content-type", "text/plain")], "Hello"),
        "/bare" => html("<html><head><meta charset=utf-8></head><body><h1>Hi</h1></body></html>"),
        "/with-huge-image" => html(
            "<html><head><title>T</title><meta property=\"og:image\" content=\"/huge.png\"></head>",
        ),
        "/huge.png" => reply(
            "200 OK",
            &[("content-type", "image/png")],
            vec![0u8; MAX_IMAGE_BYTES + 1],
        ),
        _ => reply("404 Not Found", &[], ""),
    })
    .await;
    let tls = roots();
    let r = FakeResolver::default().with("example.com", &[&["127.0.0.1"]]);
    let at = |p: &str| url(&format!("https://example.com{p}"));

    let started = tokio::time::Instant::now();
    let got = fetch_with(&at("/slow"), OWN_HOST, &r, &tls, d.net()).await;
    let took = started.elapsed();
    assert_eq!(got, Err(Refused::Timeout));
    assert!(
        took >= FETCH_TIMEOUT && took < FETCH_TIMEOUT + Duration::from_secs(1),
        "the whole fetch stops at 8 s: {took:?}"
    );

    let head = get(&at("/big"), OWN_HOST, &r, &tls, d.net(), Want::Page)
        .await
        .expect("a page without </head> is read up to the cap");
    assert_eq!(head.body.len(), MAX_HEAD_BYTES);
    let card = fetch_with(&at("/big"), OWN_HOST, &r, &tls, d.net())
        .await
        .expect("parsed from the first 512 KiB");
    assert_eq!(card.title, "Big", "nothing past the cap is read");

    assert_eq!(
        fetch_with(&at("/plain"), OWN_HOST, &r, &tls, d.net()).await,
        Err(Refused::NotHtml)
    );
    assert_eq!(
        fetch_with(&at("/bare"), OWN_HOST, &r, &tls, d.net()).await,
        Err(Refused::NoMetadata)
    );
    assert_eq!(
        get(&at("/huge.png"), OWN_HOST, &r, &tls, d.net(), Want::Image)
            .await
            .err(),
        Some(Refused::TooLarge)
    );
    let card = fetch_with(&at("/with-huge-image"), OWN_HOST, &r, &tls, d.net())
        .await
        .expect("a picture over 2 MiB drops only the picture");
    assert_eq!((card.title.as_str(), card.image), ("T", None));
}

#[tokio::test]
async fn requests_carry_no_identity() {
    let d = double(|path| match path {
        "/start" => redirect("/page"),
        "/page" => html(
            "<html><head><meta property=\"og:title\" content=\"T\">\
             <meta property=\"og:image\" content=\"https://img.example.org/p.png\"></head>",
        ),
        "/p.png" => reply("200 OK", &[("content-type", "image/png")], tiny_png()),
        _ => reply("404 Not Found", &[], ""),
    })
    .await;
    let r = FakeResolver::default()
        .with("example.com", &[&["127.0.0.1"]])
        .with("img.example.org", &[&["127.0.0.1"]]);
    let card = fetch_with(
        &url("https://example.com/start"),
        OWN_HOST,
        &r,
        &roots(),
        d.net(),
    )
    .await
    .expect("a card");
    let image = card.image.expect("the picture, re-encoded");
    assert!(image.starts_with(&[0xff, 0xd8, 0xff]));
    let seen = d.seen();
    assert_eq!(
        seen.iter().map(|s| s.path.as_str()).collect::<Vec<_>>(),
        ["/start", "/page", "/p.png"]
    );
    for s in &seen {
        assert_eq!(
            s.headers.get("user-agent").map(String::as_str),
            Some(USER_AGENT)
        );
        assert_eq!(
            s.headers.get("accept-language").map(String::as_str),
            Some("en")
        );
        for never in [
            "cookie",
            "referer",
            "authorization",
            "proxy-authorization",
            "origin",
        ] {
            assert!(!s.headers.contains_key(never), "{never} on {}", s.path);
        }
        let names: Vec<&String> = s.headers.keys().collect();
        assert!(
            s.headers
                .keys()
                .all(|k| ["host", "user-agent", "accept", "accept-language"].contains(&k.as_str())),
            "only the four headers: {names:?}"
        );
    }
}

// ---- the picture ----

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn tiny_png() -> Vec<u8> {
    let img = ::image::RgbaImage::from_pixel(8, 8, ::image::Rgba([10, 200, 30, 128]));
    let mut out = Vec::new();
    ::image::DynamicImage::ImageRgba8(img)
        .write_to(&mut io::Cursor::new(&mut out), ::image::ImageFormat::Png)
        .unwrap();
    out
}

#[test]
fn a_lying_image_header_is_refused_before_decode() {
    // A real 8 x 8 PNG whose IHDR then claims 60 000 x 60 000 (with a valid CRC): 14 GB of RGBA if anything believed it.
    let mut png = tiny_png();
    assert_eq!(&png[12..16], b"IHDR");
    png[16..20].copy_from_slice(&60_000u32.to_be_bytes());
    png[20..24].copy_from_slice(&60_000u32.to_be_bytes());
    let crc = crc32(&png[12..29]);
    png[29..33].copy_from_slice(&crc.to_be_bytes());
    let started = std::time::Instant::now();
    assert_eq!(preview_image(&png), None);
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "refused from the header alone"
    );
    // 4097 on one side is refused too; 4096 is the limit, not the refusal.
    let mut wide = tiny_png();
    wide[16..20].copy_from_slice(&4097u32.to_be_bytes());
    let crc = crc32(&wide[12..29]);
    wide[29..33].copy_from_slice(&crc.to_be_bytes());
    assert_eq!(preview_image(&wide), None);
    assert_eq!(preview_image(b"not a picture"), None);
}

#[test]
fn the_image_shrinks_to_16_kib() {
    // Noise over a gradient: hard to compress, so the ladder has to walk down.
    let mut seed = 0x1234_5678u32;
    let img = ::image::RgbImage::from_fn(2000, 1500, |x, y| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let n = (seed >> 24) as u8;
        ::image::Rgb([
            ((x / 8) as u8).wrapping_add(n / 2),
            ((y / 6) as u8).wrapping_add(n / 3),
            n,
        ])
    });
    let mut jpeg = Vec::new();
    ::image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 40)
        .encode_image(&img)
        .unwrap();
    // Metadata the re-encode must drop: an EXIF segment right after SOI.
    let secret = b"Exif\0\0GPS 57.70N 11.97E SECRET";
    let mut app1 = vec![0xff, 0xe1];
    app1.extend_from_slice(&((secret.len() + 2) as u16).to_be_bytes());
    app1.extend_from_slice(secret);
    jpeg.splice(2..2, app1);
    assert!(
        jpeg.len() <= MAX_IMAGE_BYTES,
        "the input is a legal download: {}",
        jpeg.len()
    );
    let out = preview_image(&jpeg).expect("a preview picture");
    assert!(out.len() <= MAX_PREVIEW_IMAGE, "{} bytes", out.len());
    assert!(out.starts_with(&[0xff, 0xd8, 0xff]), "a JPEG");
    assert!(!out.windows(4).any(|w| w == b"Exif"), "no EXIF survives");
    assert!(!out.windows(6).any(|w| w == b"SECRET"));
    let back = ::image::load_from_memory(&out).unwrap();
    assert!(back.width() <= 256 && back.height() <= 256);
    assert!(
        back.width() >= 128,
        "the aspect is kept: {}x{}",
        back.width(),
        back.height()
    );
}

// ---- the page ----

#[test]
fn parse_order_and_cleaning() {
    let all = head_meta(
        b"<html><HEAD><title>Plain &amp; simple</title>\
          <meta name=\"twitter:title\" content=\"Tweet\">\
          <META PROPERTY='og:title' CONTENT='Graph'>\
          <meta name=description content=Described>\
          <meta property=\"og:description\" content=\"Open &quot;graph&quot; &#x263A; &#9731;\">\
          <meta property=\"og:image\" content=\"/i.png\"></head>",
    );
    assert_eq!(all.title.as_deref(), Some("Graph"));
    assert_eq!(
        all.description.as_deref(),
        Some("Open \"graph\" \u{263a} \u{2603}")
    );
    assert_eq!(all.image.as_deref(), Some("/i.png"));
    let twitter = head_meta(
        b"<head><title>Plain</title><meta name=\"twitter:title\" content=\"Tweet\">\
          <meta name=\"description\" content=\"Described\"></head>",
    );
    assert_eq!(twitter.title.as_deref(), Some("Tweet"));
    assert_eq!(twitter.description.as_deref(), Some("Described"));
    let plain = head_meta(b"<head><title>Plain &amp; simple</title></head>");
    assert_eq!(plain.title.as_deref(), Some("Plain & simple"));
    assert_eq!(plain.description, None);

    // What is not the head's own metadata is not read: comments, scripts, anything after </head>.
    let hidden = head_meta(
        b"<head><!-- <meta property=\"og:title\" content=\"Comment\"> -->\
          <script>var s = '<meta property=\"og:title\" content=\"Script\">';</script>\
          <title>Real</title></head><body><meta property=\"og:title\" content=\"Body\"></body>",
    );
    assert_eq!(hidden.title.as_deref(), Some("Real"));

    // Bidi controls, zero-width characters and controls go; white space collapses.
    assert_eq!(
        clean(
            "  a\u{202e}b\u{200b}c\u{2066}d\u{feff}\u{0007}e \n\t f\u{00a0} ",
            MAX_TITLE
        ),
        "abcde f"
    );
    // A 301-byte title is cut at a character boundary, at most 256 bytes.
    let long = format!("a{}", "\u{e9}".repeat(150));
    assert_eq!(long.len(), 301);
    let cut = clean(&long, MAX_TITLE);
    assert!(cut.len() <= MAX_TITLE);
    assert_eq!(cut.len(), 255, "a and 127 two-byte characters");
    assert!(long.starts_with(&cut));
    // Hostile markup ends the scan; nothing panics.
    for junk in [
        &b"<head><title>open"[..],
        b"<meta content=\"unterminated",
        b"<!-- never closed",
        b"<<<>>><meta>",
        b"&#xFFFFFFFF; &#0; &bogus; &",
        b"\xff\xfe<title>\xc3</title>",
    ] {
        let _ = head_meta(junk);
    }
    assert_eq!(
        head_meta(b"<title>&#xD800;x&#0;</title>")
            .title
            .map(|t| clean(&t, 64)),
        Some("\u{fffd}x".to_owned())
    );
}

// ---- privacy ----

#[test]
fn no_log_line_names_the_link() {
    // The module logs nothing at all: the counters are its only trace.
    for (name, source) in [
        ("mod.rs", include_str!("mod.rs")),
        ("fetch.rs", include_str!("fetch.rs")),
        ("host.rs", include_str!("host.rs")),
        ("html.rs", include_str!("html.rs")),
        ("image.rs", include_str!("image.rs")),
        ("address.rs", include_str!("address.rs")),
    ] {
        for word in [
            "log::",
            "tracing::",
            "println!",
            "eprintln!",
            "print!(",
            "eprint!(",
            "dbg!",
            "info!(",
            "warn!(",
            "debug!(",
            "error!(",
            "trace!(",
        ] {
            assert!(!source.contains(word), "{name} uses {word}");
        }
    }
    let card = LinkPreview {
        url: "https://secret.example.com/path".into(),
        title: "Secret title".into(),
        description: "Secret description".into(),
        image: Some(vec![0xff, 0xd8, 0xff]),
    };
    let printed = format!("{card:?} {:?}", head_meta(b"<title>Secret title</title>"));
    assert!(!printed.contains("ecret"), "{printed}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_runtime_counts_once_and_answers_from_memory() {
    let runtime = Arc::new(Runtime::default());
    let r: Arc<FakeResolver> =
        Arc::new(FakeResolver::default().with("example.com", &[&["127.0.0.1"]]));
    let resolver: Arc<dyn Resolve> = r.clone();
    let rt = tokio::runtime::Handle::current();
    let written = "https://example.com/x".to_owned();
    let mut first = runtime.want(
        written.clone(),
        url(&written),
        OWN_HOST.into(),
        &rt,
        resolver.clone(),
        Some(roots()),
    );
    let answer = first.wait_for(Option::is_some).await.unwrap().clone();
    // The app's fetch runs under the production rule: the loopback answer is refused and counted.
    assert_eq!(answer, Some(None));
    assert_eq!(
        runtime.counters(),
        PreviewCounters {
            refused_address: 1,
            ..PreviewCounters::default()
        }
    );
    let again = runtime.want(
        written.clone(),
        url(&written),
        OWN_HOST.into(),
        &rt,
        resolver,
        Some(roots()),
    );
    assert_eq!(*again.borrow(), Some(None), "answered from memory");
    assert_eq!(r.total.load(Ordering::SeqCst), 1, "no second fetch");
    assert_eq!(runtime.counters().refused_address, 1);
    runtime.clear();
    assert!(runtime.lock().is_empty());
}
