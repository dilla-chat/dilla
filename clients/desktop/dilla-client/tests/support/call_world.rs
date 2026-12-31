//! A real dillad (dilla-testhost with its in-process LiveKit) and the people, peers and media
//! processes the call tests need: `tests/calls.rs` here and `dilla-media/tests/e2e_call.rs` (which
//! includes this file by path). Every account is made the way the app makes one (tests/sync.rs):
//! a sign-up from the client core's own identity, its device list, an authenticator app over the
//! real `/v1/auth/totp/*` routes; each `Client` then establishes its own session from its device
//! key.
//!
//! - [`Driver`] is the testkit's native peer (`dilla-testkit web-driver`, the process the web e2e
//!   specs drive): it joins a call group without entering the room and commits only when told.
//! - [`MediaPeer`] is one desktop media participant (`dilla-media`'s `call-peer` example, one
//!   process each: the frame hook is process-wide): a LiveKit connection with the call group's
//!   keys, playing a tone and reporting what it hears.
//!
//! Needs `target/dilla-testhost` (or `DILLA_TESTHOST`) and the WASI core (`DILLA_CORE_WASI`, else
//! `target/wasm32-wasip1/release/dilla_core_wasi.wasm`).

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dilla_client::Client;
use dilla_client::calls::MediaEpoch;
use dilla_client::http::routes::{self as r, NoBody, Raw};
use dilla_client::http::{AuthToken, ReqwestHttp};
use dilla_client::instances::{Instances, MAX_INSTANCES};
use dilla_client::keychain::MemoryKeychain;
use dilla_client::seams::{Http, InstanceConfig, Keychain as _};
use dilla_client::store::open_store;
use dilla_client::testing::host::ADDED_BEFORE_S;
use dilla_client::testing::scratch::ScratchDir;
use dilla_core::cbor::{Encoder, decode_strict};
use serde_json::{Value, json};

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root")
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex16(s: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("hex");
    }
    out
}

/// Builds `args` once per process (an example or a binary the test spawns), in this build's profile, and returns
/// where cargo put the executable named `target_name` (asked of cargo, not guessed from this test's own path).
fn cargo_build(
    once: &'static std::sync::OnceLock<PathBuf>,
    args: &[&str],
    target_name: &str,
) -> PathBuf {
    once.get_or_init(|| {
        let mut args = args.to_vec();
        if !cfg!(debug_assertions) {
            args.push("--release");
        }
        dilla_testkit::nested_cargo::build_executable(args, target_name)
    })
    .clone()
}

// ---- the instance ----

pub struct Host {
    child: Child,
    pub public: String,
    pub control: String,
    pub invites: Vec<String>,
    data: ScratchDir,
    /// The room is reached over TLS ([`start_host_wss`]): call starts answer `wss://`, kept as is by [`Host::rtc_url`].
    wss: bool,
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// dilla-testhost with production's ACL and its in-process LiveKit.
pub fn start_host(tag: &str) -> Host {
    start_host_with(tag, false, false, None, false)
}

/// [`start_host`] whose in-process LiveKit closes an empty room `secs` after its last participant leaves
/// (`-sfu-departure-timeout`; the instance default is 20 s): a test that needs a call to outlast an empty room says so
/// by keeping someone in it, and this host makes a test that forgets fail at once rather than on a slow runner.
pub fn start_host_departing(tag: &str, secs: u32) -> Host {
    start_host_with(tag, false, false, Some(secs), false)
}

/// [`start_host`] whose call starts name its own listener as the LiveKit URL (`ws://127.0.0.1:<port>`, dilla-testhost's
/// `-web-root` rule), so a client's own media layer (the desktop's media session) reaches the SFU unchanged.
pub fn start_host_reachable(tag: &str) -> Host {
    start_host_with(tag, true, false, None, false)
}

/// [`start_host_reachable`] whose first invite makes an instance admin, who may read its diagnostics.
pub fn start_host_admin(tag: &str) -> Host {
    start_host_with(tag, true, false, None, true)
}

/// [`start_host_reachable`] whose call starts name a TLS listener of the host as the LiveKit URL
/// (`wss://127.0.0.1:<port>`, dilla-testhost's `-rtc-tls-*` flags), as a real instance's `wss://` room is: LiveKit's
/// signalling then needs TLS on this side (the macOS voice join failed on 2026-11-16 with no TLS in the livekit build,
/// and every ws:// test passed). Its leaf is `tests/fixtures/tls/server.der` (IP 127.0.0.1), under the throwaway test
/// CA `ca.der`, which this process and its children trust through `SSL_CERT_FILE` ([`trust_test_ca`]).
pub fn start_host_wss(tag: &str) -> Host {
    trust_test_ca();
    start_host_with(tag, true, true, None, false)
}

/// `tests/fixtures/tls/<name>` (DER) as PEM `label`.
fn fixture_pem(name: &str, label: &str) -> String {
    let der = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../dilla-client/tests/fixtures/tls")
            .join(name),
    )
    .expect("the TLS test fixture");
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut b64 = String::new();
    for chunk in der.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            b64.push(if i <= chunk.len() {
                B64[(n >> (18 - 6 * i)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    let lines: Vec<&str> = b64
        .as_bytes()
        .chunks(64)
        .map(|l| std::str::from_utf8(l).unwrap())
        .collect();
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        lines.join("\n")
    )
}

/// Points `SSL_CERT_FILE` at the test CA, once per process, before any TLS connection: rustls-native-certs (the roots
/// of tokio-tungstenite's and LiveKit's `rustls-tls-native-roots`) then loads exactly that file on every OS, and the
/// `call-peer` children inherit it.
#[allow(unsafe_code)]
pub fn trust_test_ca() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let path = std::env::temp_dir().join(format!("dilla-test-ca-{}.pem", std::process::id()));
        std::fs::write(&path, fixture_pem("ca.der", "CERTIFICATE")).unwrap();
        // SAFETY: set once, before this test binary's first TLS connection reads the environment; nothing else in
        // these tests writes it.
        unsafe { std::env::set_var("SSL_CERT_FILE", &path) };
    });
}

fn start_host_with(
    tag: &str,
    reachable: bool,
    wss: bool,
    departure: Option<u32>,
    admin: bool,
) -> Host {
    let root = repo_root();
    let bin = std::env::var_os("DILLA_TESTHOST")
        .map_or_else(|| root.join("target/dilla-testhost"), PathBuf::from);
    let wasm = std::env::var_os("DILLA_CORE_WASI").map_or_else(
        || root.join("target/wasm32-wasip1/release/dilla_core_wasi.wasm"),
        PathBuf::from,
    );
    assert!(
        bin.exists(),
        "{} missing: go build -o target/dilla-testhost ./cmd/dilla-testhost",
        bin.display()
    );
    assert!(
        wasm.exists(),
        "{} missing: cargo build -p dilla-core-wasi --target wasm32-wasip1 --release",
        wasm.display()
    );
    let data = ScratchDir::in_target(&format!("calls-test-host-{tag}"));
    // Every port is the host's own pick, never one probed here and released: a parallel test could take it before the
    // host binds it (CI run 44520186466, "bind: address already in use"). The host binds its listeners before it names
    // one as the LiveKit URL, and prints them (`public …`); with `-sfu-any-port` it leases the SFU's signalling and
    // ICE ports below every OS's ephemeral range (internal/testports), held until it stops, so no :0 bind takes them.
    let listen = "127.0.0.1:0";
    let mut cmd = Command::new(bin);
    if reachable {
        // A one-page client tree its manifest describes (dillad verifies the tree it serves).
        let web = data.join("web");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::write(web.join("index.html"), "<!doctype html>").unwrap();
        std::fs::write(
            web.join("dilla-manifest.json"),
            r#"{"v":1,"files":[{"path":"index.html","sha256":"fe26c59e91ac8de694b2531dc3bdc1b7faf471d3d7e4e00870af60f5f22897cb","size":15}]}"#,
        )
        .unwrap();
        cmd.arg("-web-root").arg(web);
    }
    if wss {
        let (cert, key) = (data.join("rtc-tls.pem"), data.join("rtc-tls.key"));
        std::fs::write(&cert, fixture_pem("server.der", "CERTIFICATE")).unwrap();
        std::fs::write(&key, fixture_pem("server.key.der", "PRIVATE KEY")).unwrap();
        cmd.args(["-rtc-tls-listen", "127.0.0.1:0"])
            .arg("-rtc-tls-cert")
            .arg(&cert)
            .arg("-rtc-tls-key")
            .arg(&key);
    }
    if admin {
        cmd.arg("-admin-invite");
    }
    if let Some(secs) = departure {
        cmd.args(["-sfu-departure-timeout", &secs.to_string()]);
    }
    let mut child = cmd
        .args(["-listen", listen, "-control", "127.0.0.1:0"])
        .args(["-log-level", "warn", "-production-acl", "-sfu"])
        .arg("-sfu-any-port")
        .arg("-core")
        .arg(&wasm)
        .arg("-data-dir")
        .arg(&*data)
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("start dilla-testhost");
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let (mut public, mut control, mut invites) = (None, None, None);
    while public.is_none() || control.is_none() || invites.is_none() {
        let line = lines.next().expect("dilla-testhost exited").unwrap();
        if let Some(rest) = line.strip_prefix("public ") {
            public = Some(rest.trim().to_owned());
        } else if let Some(rest) = line.strip_prefix("control ") {
            control = Some(rest.trim().to_owned());
        }
        if let Some(codes) = line.split("DILLA_TESTKIT_INVITE=").nth(1) {
            let codes = codes.split_whitespace().next().unwrap_or_default();
            invites = Some(codes.split(',').map(str::to_owned).collect::<Vec<_>>());
        }
    }
    std::thread::spawn(move || for _ in lines {});
    Host {
        child,
        public: public.unwrap(),
        control: control.unwrap(),
        invites: invites.unwrap(),
        data,
        wss,
    }
}

impl Host {
    /// The LiveKit URL a call start answered, reached on loopback through dillad's own `/rtc` gate (its protocol,
    /// token, leaf and grant checks): dillad hands the instance domain's `wss://` URL,
    /// whose `/rtc` gate this host serves on its own listener, and that name resolves to nothing here. dilla-testhost
    /// itself hands a browser `ws://<listen>` for the same reason (its `LiveKitURL` with a web root); the path is kept.
    ///
    /// A [`start_host_wss`] host answers its own TLS listener (`wss://127.0.0.1:<port>`), reachable as it is.
    pub fn rtc_url(&self, answered: &str) -> String {
        if self.wss {
            assert!(
                answered.starts_with("wss://"),
                "a TLS host answers a wss:// room, not {answered}"
            );
            return answered.to_owned();
        }
        let rest = answered.split_once("://").map_or(answered, |(_, r)| r);
        let path = rest.find('/').map_or("", |i| &rest[i..]);
        let authority = self
            .public
            .split_once("://")
            .map_or(self.public.as_str(), |(_, r)| r)
            .trim_end_matches('/');
        format!("ws://{authority}{path}")
    }
}

/// `GET <control>/debug/clock`'s `now`: the host's fake clock, for the authenticator code.
fn host_now(control: &str) -> u64 {
    let addr = control.trim_start_matches("http://");
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "GET /debug/clock HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    let body = answer.split_once("\r\n\r\n").expect("an HTTP answer").1;
    let (start, end) = (body.find('{').unwrap(), body.rfind('}').unwrap());
    let v: Value = serde_json::from_str(&body[start..=end]).unwrap();
    v["now"].as_u64().unwrap()
}

/// `POST <control><path>` with a JSON body: the status and the JSON answer (`null` when there is none).
pub fn control_post(control: &str, path: &str, body: &Value) -> (u16, Value) {
    let addr = control.trim_start_matches("http://");
    let body = body.to_string();
    let mut s = TcpStream::connect(addr).unwrap();
    write!(
        s,
        "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut answer = String::new();
    s.read_to_string(&mut answer).unwrap();
    let status = answer
        .split_whitespace()
        .nth(1)
        .and_then(|c| c.parse().ok())
        .expect("an HTTP status");
    let rest = answer.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    let json = match (rest.find('{'), rest.rfind('}')) {
        (Some(a), Some(b)) => serde_json::from_str(&rest[a..=b]).unwrap_or(Value::Null),
        _ => Value::Null,
    };
    (status, json)
}

/// Moves the host's fake clock forward `seconds` (`POST /debug/clock`, with the delivery service's sweep).
pub fn advance_clock(control: &str, seconds: u64, sweep: bool) {
    let (status, _) = control_post(
        control,
        "/debug/clock",
        &json!({"seconds": seconds, "sweep": sweep}),
    );
    assert_eq!(status, 204, "advance the clock");
}

/// The LiveKit room a token admits to: its `video.room` grant. The token is only decoded, never verified.
pub fn room_of(token: &str) -> String {
    let payload = token.split('.').nth(1).expect("a JWT");
    let mut bits = 0u32;
    let mut n = 0;
    let mut out = Vec::new();
    for c in payload.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => continue,
        };
        bits = (bits << 6) | u32::from(v);
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((bits >> n) as u8);
        }
    }
    let claims: Value = serde_json::from_slice(&out).expect("the JWT's claims");
    claims["video"]["room"]
        .as_str()
        .expect("a room grant")
        .to_owned()
}

fn totp_code(secret_b32: &str, counter: u64) -> String {
    use hmac::{Hmac, KeyInit, Mac};
    let mut key = Vec::new();
    let (mut buf, mut bits) = (0u32, 0u32);
    for c in secret_b32.trim_end_matches('=').chars() {
        let v = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"
            .find(c.to_ascii_uppercase())
            .expect("base32") as u32;
        buf = (buf << 5) | v;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            key.push((buf >> bits) as u8);
        }
    }
    let mut mac = Hmac::<sha1::Sha1>::new_from_slice(&key).unwrap();
    mac.update(&counter.to_be_bytes());
    let d = mac.finalize().into_bytes();
    let o = usize::from(d[d.len() - 1] & 0x0f);
    let word = u32::from_be_bytes([d[o] & 0x7f, d[o + 1], d[o + 2], d[o + 3]]);
    format!("{:06}", word % 1_000_000)
}

// ---- people ----

/// One person on one device: the instance's data root, its keychain, and what sign-up answered.
pub struct Person {
    pub cfg: InstanceConfig,
    pub kc: Arc<MemoryKeychain>,
    pub user_id: [u8; 16],
    pub device_id: [u8; 16],
    pub token: String,
    /// The data root: it goes with the person and the clients started for them.
    scratch: Arc<ScratchDir>,
}

fn cbor(f: impl FnOnce(&mut Encoder)) -> Vec<u8> {
    let mut e = Encoder::new();
    f(&mut e);
    e.into_vec()
}

/// signup.ts `submit` from a fresh client core, then the device list and an authenticator app.
pub async fn sign_up(host: &Host, invite: &str, username: &str, tag: &str) -> Person {
    let root = ScratchDir::in_target(&format!("calls-test-client-{tag}-{username}"));
    let mut instances = Instances::load(&root).unwrap();
    // Each person's client a number of its own: it names the client's threads, and so whose warnings are whose
    // ([`never`]). A new instance takes the lowest number without a folder.
    static PEOPLE: AtomicUsize = AtomicUsize::new(0);
    for taken in 0..PEOPLE.fetch_add(1, Ordering::Relaxed) % MAX_INSTANCES {
        std::fs::create_dir_all(root.join(format!("instances/{taken}"))).unwrap();
    }
    let cfg = instances.add(host.public.parse().unwrap()).unwrap();
    let kc = Arc::new(MemoryKeychain::new());
    let mut core = open_store(&cfg, kc.as_ref()).expect("store");

    let anon = ReqwestHttp::new(cfg.server.clone(), AuthToken::anonymous()).unwrap();
    let Raw(doc) = anon
        .call::<r::GetInstance>(&[], NoBody)
        .await
        .expect("instance");
    let (instance_id, signer) = decode_strict(&doc, |d| {
        let len = d.array_len()?;
        for _ in 0..3 {
            d.skip()?;
        }
        let id = d.bytes_exact::<16>()?;
        for _ in 4..10 {
            d.skip()?;
        }
        let signer = d.bytes_exact::<32>()?;
        for _ in 11..len {
            d.skip()?;
        }
        Ok((id, signer))
    })
    .expect("instance document");
    core.signup_begin(&instance_id).expect("signup begin");
    let body = core
        .signup_request(
            invite,
            username,
            username,
            Some("correct horse battery staple"),
        )
        .expect("signup request");
    let Raw(created) = anon
        .call::<r::PostAccount>(&[], Raw(body))
        .await
        .expect("account");
    let (user_id, device_id, token, expires) = decode_strict(&created, |d| {
        let len = d.array_len()?;
        let u = d.bytes_exact::<16>()?;
        let dev = d.bytes_exact::<16>()?;
        let t = d.text()?.to_owned();
        let e = d.uint()?;
        for _ in 4..len {
            d.skip()?;
        }
        Ok((u, dev, t, e))
    })
    .expect("account answer");
    core.session_store(&token, expires, expires).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    core.signup_complete(&user_id, username, now - ADDED_BEFORE_S, &signer)
        .expect("signup complete");

    let authed = ReqwestHttp::new(cfg.server.clone(), AuthToken::new(token.as_str())).unwrap();
    authed
        .call::<r::PutDeviceList>(&[&hex(&user_id)], Raw(core.device_list_body().unwrap()))
        .await
        .expect("device list");
    core.device_list_published().unwrap();

    let Raw(enrol) = authed
        .call::<r::TotpEnroll>(
            &[],
            r::Secret(zeroize::Zeroizing::new(cbor(|e| {
                e.array(1).null();
            }))),
        )
        .await
        .expect("totp enroll");
    let secret = decode_strict(&enrol, |d| {
        let len = d.array_len()?;
        let s = d.text()?.to_owned();
        for _ in 1..len {
            d.skip()?;
        }
        Ok(s)
    })
    .unwrap();
    let control = host.control.clone();
    let now = tokio::task::spawn_blocking(move || host_now(&control))
        .await
        .unwrap();
    let code = totp_code(&secret, now / 30);
    authed
        .call::<r::TotpConfirm>(
            &[],
            r::Secret(zeroize::Zeroizing::new(cbor(|e| {
                e.array(1).text(&code);
            }))),
        )
        .await
        .expect("totp confirm");
    drop(core);
    Person {
        cfg,
        kc,
        user_id,
        device_id,
        token,
        scratch: Arc::new(root),
    }
}

/// Forgets the sign-up session in the store, so the client establishes its own from the device key.
pub fn clear_session(p: &Person) {
    let mut core = open_store(&p.cfg, p.kc.as_ref()).unwrap();
    core.session_clear().unwrap();
}

/// The testkit's delivery-service client on `p`'s sign-up session (blocking).
pub fn ds_of(host: &Host, p: &Person) -> dilla_testkit::HttpDs {
    dilla_testkit::HttpDs::with_session(
        &host.public,
        dilla_core::ids::DeviceId::from_bytes(p.device_id),
        p.token.clone(),
    )
    .unwrap()
}

/// A community of `owner` with one voice channel, joined by `members` with an invite (blocking). Answers the community
/// and the voice channel.
pub fn voice_community(host: &Host, owner: &Person, members: &[&Person]) -> ([u8; 16], [u8; 16]) {
    let mut ds = ds_of(host, owner);
    let c = ds.create_community("gpui calls").unwrap();
    ds.create_text_channel(&c, "general").unwrap();
    let (voice, _, _) = ds.create_channel(&c, 1, "voice").unwrap();
    let code = ds.create_invite(&c, 10, 3600).unwrap();
    drop(ds);
    for m in members {
        ds_of(host, m).join_community(&c, &code).unwrap();
    }
    (c, voice)
}

/// `Client::start` blocks on its own runtime, so it is called off the test's.
pub async fn start(p: &Person) -> Client {
    keep_warnings();
    let (cfg, kc) = (p.cfg.clone(), p.kc.clone());
    let mut client =
        tokio::task::spawn_blocking(move || Client::start(cfg, kc).expect("client starts"))
            .await
            .unwrap();
    client.hold_scratch(p.scratch.clone());
    client
}

/// The columns (`table.column`) of `p`'s own encrypted store that hold one of `words`, read with the store's key.
pub fn store_columns_with(p: &Person, words: &[&str]) -> Vec<String> {
    let account = dilla_client::store::store_keychain_account(&p.cfg).unwrap();
    let key = p.kc.get(&account).unwrap().expect("the store's key");
    let key = key.as_slice().try_into().unwrap();
    let path = p.cfg.data_dir.join(dilla_client::store::DB_FILE);
    let store = dilla_core::native_store::open_keyed(&path, Default::default(), key, |conn| {
        conn.busy_timeout(Duration::from_secs(10))
    })
    .expect("the store opens");
    let names = |sql: &str| -> Vec<String> {
        let mut q = store.conn.prepare(sql).unwrap();
        let rows = q.query_map([], |r| r.get(0)).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let mut found = Vec::new();
    for table in names("SELECT name FROM sqlite_schema WHERE type = 'table'") {
        for column in names(&format!("SELECT name FROM pragma_table_info('{table}')")) {
            let holds = |word: &&str| {
                let sql = format!(
                    "SELECT count(*) FROM \"{table}\" WHERE instr(CAST(\"{column}\" AS BLOB), CAST(?1 AS BLOB)) > 0"
                );
                let n: i64 = store.conn.query_row(&sql, [*word], |r| r.get(0)).unwrap();
                n > 0
            };
            if words.iter().any(holds) {
                found.push(format!("{table}.{column}"));
            }
        }
    }
    found
}

/// Waits until the client's gateway is ready (its socket carries requests).
pub async fn connected(client: &Client) {
    let mut rx = client.state();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if rx.borrow_and_update().connection.status == dilla_client::state::ConnectionStatus::Online
        {
            return;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        assert!(!left.is_zero(), "the gateway never became ready");
        let _ = tokio::time::timeout(left, rx.changed()).await;
    }
}

// ---- what a wait that never ended says ----

/// The warnings and errors of this process's own crates, each with the name of the thread that logged it: a client's
/// threads bear its number.
static WARNINGS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

fn warnings() -> std::sync::MutexGuard<'static, Vec<(String, String)>> {
    WARNINGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Words that no log line may hold, and the level and target of each line that did ([`watch_the_log`]).
#[derive(Default)]
struct Watch {
    words: Vec<String>,
    said: Vec<String>,
}

static WATCH: Mutex<Watch> = Mutex::new(Watch {
    words: Vec::new(),
    said: Vec::new(),
});

fn watch() -> std::sync::MutexGuard<'static, Watch> {
    WATCH
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// From now on every log line of this process is searched for `words`, at every level, printed or not
/// ([`log_lines_with_them`]). After [`keep_warnings`].
pub fn watch_the_log(words: &[&str]) {
    watch().words = words.iter().map(|w| (*w).to_owned()).collect();
    log::set_max_level(log::LevelFilter::Trace);
}

/// The level and target of each log line that held one of the watched words.
pub fn log_lines_with_them() -> Vec<String> {
    watch().said.clone()
}

/// Keeps this process's own warnings and errors for [`never`], and prints everybody's to stderr (a test shows them when
/// it fails): the app's media layer says why a call's media did not start only in its log.
pub fn keep_warnings() {
    struct Warnings;
    impl log::Log for Warnings {
        fn enabled(&self, m: &log::Metadata<'_>) -> bool {
            m.level() <= log::Level::Warn
        }
        fn log(&self, r: &log::Record<'_>) {
            let line = format!("[{} {}] {}", r.level(), r.target(), r.args());
            let mut watch = watch();
            if watch.words.iter().any(|w| line.contains(w.as_str())) {
                watch.said.push(format!("{} {}", r.level(), r.target()));
            }
            drop(watch);
            if !self.enabled(r.metadata()) {
                return;
            }
            eprintln!("{line}");
            if r.target().starts_with("dilla") {
                let thread = std::thread::current().name().unwrap_or("").to_owned();
                warnings().push((thread, line));
            }
        }
        fn flush(&self) {}
    }
    if log::set_logger(&Warnings).is_ok() {
        log::set_max_level(log::LevelFilter::Warn);
    }
}

/// What `client` warned of since [`start`] made the first client of this process.
pub fn warned(client: &Client) -> Vec<String> {
    let thread = format!("dilla-client-{}", client.instance().id.0);
    warnings()
        .iter()
        .filter(|(t, _)| *t == thread)
        .map(|(_, line)| line.clone())
        .collect()
}

/// Fails a test whose wait on `client`'s state ended without `what`: which of the test's clients waited, where its call
/// stood and what it warned of. No id: they say nothing here.
pub fn never(client: &Client, what: &str) -> ! {
    let s = client.state().borrow().clone();
    let call = &s.voice.call;
    let warned = warned(client);
    panic!(
        "{what}: never; {}'s client waited: call {:?}, error {:?}, epoch {:?}, {} in its roster; it warned: {warned:#?}",
        s.account.username,
        call.phase,
        call.error,
        call.epoch,
        call.roster.len(),
    );
}

// ---- the testkit's native peer ----

/// `dilla-testkit web-driver`: one JSON request per line, one answer per line.
pub struct Driver {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Value>,
    next: u64,
}

impl Driver {
    pub fn start(host: &Host) -> Driver {
        static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        let bin = cargo_build(
            &BUILT,
            &["-p", "dilla-testkit", "--bin", "dilla-testkit"],
            "dilla-testkit",
        );
        let mut child = Command::new(bin)
            .args(["web-driver", "--ds", &host.public, "--seed"])
            .arg((std::process::id() & 0xff_ffff).to_string())
            .env("DILLA_TESTKIT_INVITE", host.invites.join(","))
            .env("DILLA_TESTKIT_CONTROL", &host.control)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("dilla-testkit web-driver");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && tx.send(v).is_err()
                {
                    break;
                }
            }
        });
        Driver {
            child,
            stdin,
            lines,
            next: 1,
        }
    }

    /// One request, its answer (blocking; a refusal panics).
    pub fn request(&mut self, op: &str, mut args: Value) -> Value {
        let id = self.next;
        self.next += 1;
        args["id"] = json!(id);
        args["op"] = json!(op);
        writeln!(self.stdin, "{args}").unwrap();
        self.stdin.flush().unwrap();
        let answer = self
            .lines
            .recv_timeout(Duration::from_secs(120))
            .unwrap_or_else(|_| panic!("no answer to {op}"));
        assert_eq!(answer["id"], json!(id), "{answer}");
        assert_eq!(answer["ok"], json!(true), "{op}: {answer}");
        answer
    }
}

impl Drop for Driver {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---- one desktop media participant ----

/// `dilla-media`'s `call-peer` example: a LiveKit connection publishing a tone (examples/call-peer.rs).
pub struct MediaPeer {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<Value>,
    seen: Vec<Value>,
}

impl MediaPeer {
    pub fn start(url: &str, token: &str, tone: u32) -> MediaPeer {
        Self::start_with(url, token, tone, &[])
    }

    /// Builds `call-peer` (once per process). A test calls it before its call starts: a cold build takes minutes on
    /// CI, and a member that is in the call's signalling all that while with no room presence is one the instance
    /// acts on, so the build must not fall between a join and its media.
    pub fn build() -> PathBuf {
        static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
        cargo_build(
            &BUILT,
            &["-p", "dilla-media", "--example", "call-peer"],
            "call-peer",
        )
    }

    /// [`MediaPeer::start`] with more `call-peer` arguments (`--muted 1`).
    pub fn start_with(url: &str, token: &str, tone: u32, extra: &[&str]) -> MediaPeer {
        let tone = tone.to_string();
        let mut args = vec!["--tone", tone.as_str()];
        args.extend_from_slice(extra);
        Self::spawn(url, token, &args)
    }

    /// A participant that publishes nothing (no `--tone`): in the room, listening only, as the managed Bot is between
    /// tracks. With no track it has nothing the instance could strike (F11) without the call group's keys.
    pub fn listen(url: &str, token: &str) -> MediaPeer {
        Self::spawn(url, token, &[])
    }

    fn spawn(url: &str, token: &str, args: &[&str]) -> MediaPeer {
        let bin = Self::build();
        let mut child = Command::new(bin)
            .args(["--url", url, "--token", token])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for line in stdout.lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && tx.send(v).is_err()
                {
                    break;
                }
            }
        });
        MediaPeer {
            child,
            stdin,
            lines,
            seen: Vec::new(),
        }
    }

    pub fn send(&mut self, line: &str) {
        writeln!(self.stdin, "{line}").unwrap();
        self.stdin.flush().unwrap();
    }

    pub fn next(&mut self, event: &str, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(v) if v["event"] == event => return v,
                Ok(v) => {
                    assert_ne!(v["event"], "failed", "{v}");
                    self.seen.push(v);
                }
                Err(_) => panic!("no {event} within {timeout:?}; saw {:?}", self.seen),
            }
        }
    }

    /// Hands the call group's epoch keys to the participant (what `dilla_media::EpochFeed::publish` takes).
    pub fn epoch(&mut self, e: &MediaEpoch) {
        let roster: Vec<String> = e
            .roster
            .iter()
            .map(|(l, d, _)| format!("{l}:{}", hex(d)))
            .collect();
        self.send(&format!(
            "epoch {} {} {} {}",
            e.epoch,
            hex(&*e.base_key),
            e.own_leaf,
            roster.join(",")
        ));
        self.next("epoch", Duration::from_secs(5));
    }

    pub fn stats(&mut self) -> Value {
        self.send("stats");
        self.next("stats", Duration::from_secs(5))
    }

    /// Waits until this participant has decoded audio from `device` peaking at `hz`.
    pub fn hears(&mut self, device: &str, hz: f64, timeout: Duration) -> Value {
        let deadline = Instant::now() + timeout;
        loop {
            let s = self.stats();
            if s["peaks"][device]
                .as_f64()
                .is_some_and(|p| (p - hz).abs() <= 20.0)
            {
                return s;
            }
            assert!(
                Instant::now() < deadline,
                "no {hz} Hz from {device} within {timeout:?}: {s}"
            );
            std::thread::sleep(Duration::from_millis(250));
        }
    }

    /// Leaves the room cleanly (the page's pagehide leave) and waits for the process to end.
    pub fn quit(mut self) {
        self.send("quit");
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for MediaPeer {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "quit");
        let _ = self.stdin.flush();
        std::thread::sleep(Duration::from_millis(200));
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
