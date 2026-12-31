//! A real dillad (dilla-testhost) with accounts made the way the app makes them (feature `testing-host`). The sign-up
//! recipe is signup.ts `submit` from the client core's own identity (the bootstrap invite), the device list published, an
//! authenticator app enrolled over the real `/v1/auth/totp/*` routes and the sealed backups uploaded. Each person also
//! keeps the recovery key their sign-up showed, so a new device can sign in. Taken out of `tests/sync.rs` and the
//! desktop's `tests/support/world.rs`, which now both use this one.
//!
//! Needs `target/dilla-testhost` (`go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost`, or
//! `DILLA_TESTHOST`; the tag adds the releases feed seam, `-version` and `/debug/releases/…`) and the WASI core
//! (`DILLA_CORE_WASI`, else `target/wasm32-wasip1/release/dilla_core_wasi.wasm`).

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::Client;
use crate::http::routes::{self as r, NoBody, Raw};
use crate::http::{AuthToken, ReqwestHttp};
use crate::instances::Instances;
use crate::keychain::MemoryKeychain;
use crate::seams::{Http, InstanceConfig};
use crate::state::AppState;
use crate::store::open_store;
use crate::testing::scratch::ScratchDir;
use dilla_core::cbor::{Encoder, decode_strict};

pub mod bot;
pub mod music;

pub const PASSWORD: &str = "correct horse battery staple";

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("repo root")
}

pub struct Host {
    child: std::process::Child,
    pub public: String,
    pub control: String,
    pub invites: Vec<String>,
    /// Removed after the child is gone, by its own drop.
    data: ScratchDir,
    /// How it was started ([`Host::start_again`]).
    bin: PathBuf,
    args: Vec<std::ffi::OsString>,
    /// The Bot side of a [`start_bot_host`] host.
    bot: Option<bot::BotSide>,
}

impl Host {
    /// Stops the instance as a crash does. Its data stays.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// The instance's database (SQLite, in WAL mode: a test may read it beside the instance).
    pub fn database(&self) -> PathBuf {
        self.data.join("dilla.db")
    }

    /// Starts the instance again at the same address on the data it left ([`Host::kill`] first). Not with a Bot.
    pub fn start_again(&mut self) {
        assert!(self.bot.is_none(), "a Bot's host is not started again");
        let at = self.args.iter().position(|a| a == "-listen").unwrap() + 1;
        self.args[at] = self
            .public
            .split("//")
            .nth(1)
            .unwrap()
            .trim_end_matches('/')
            .into();
        self.child = std::process::Command::new(&self.bin)
            .args(&self.args)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("start dilla-testhost again");
        let (public, control, _) = greeting(&mut self.child);
        assert_eq!(public, self.public, "the same address");
        self.control = control;
    }
}

/// What a host says as it starts: its public address, its control address and its invites.
fn greeting(child: &mut std::process::Child) -> (String, String, Vec<String>) {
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
    (public.unwrap(), control.unwrap(), invites.unwrap())
}

impl Host {
    /// Whether `who` runs the host: the flag that `dillad admin` sets. Their app hears of it when it next connects.
    pub fn set_host_admin(&self, who: &Person, on: bool) {
        let db = rusqlite::Connection::open(self.data.join("dilla.db")).unwrap();
        db.busy_timeout(Duration::from_secs(10)).unwrap();
        let changed = db.execute(
            "UPDATE users SET flags = ?1 WHERE id = ?2",
            rusqlite::params![i64::from(on), who.user_id.as_slice()],
        );
        assert_eq!(changed.unwrap(), 1);
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        if let Some(b) = &self.bot {
            // The Bot stops first, while its instance still serves (dilla-testhost's own order): a killed host would
            // leave its supervised child behind.
            b.stop_on_drop(&self.control);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if self.bot.is_some() {
            // Under /tmp, which is memory on many machines: gone even when the test failed.
            let _ = std::fs::remove_dir_all(&self.data);
            let _ = std::fs::remove_dir_all(bot::socket_dir(&self.data));
        }
    }
}

/// Starts a test host listening on `listen`, with a control listener on a port of the host's own pick.
/// `web_root`: a directory the host serves at its public listener (`-web-root`), else none.
pub fn start_host(tag: &str, listen: &str, web_root: Option<&Path>) -> Host {
    launch_with(tag, listen, web_root, false, Sfu::Off)
}

/// [`start_host`] with dilla's real Bot supervised beside the instance (`-bot`, see [`bot`]): the Bot is started and
/// healthy when this answers, and the host's fake clock follows the wall clock. Blocking.
pub fn start_bot_host(tag: &str, listen: &str) -> Host {
    start_bot_host_with(tag, listen, &[])
}

/// [`start_bot_host`] with more host flags (`extra`), for example the `-version` of a `-tags dilla_testhost` host.
/// Blocking.
pub fn start_bot_host_with(tag: &str, listen: &str, extra: &[String]) -> Host {
    let host = launch_with_args(tag, listen, None, true, Sfu::Off, extra);
    host.start_bot();
    host
}

/// Task 28 wave 2 (lane C): [`start_bot_host`] whose Bot plays music into calls, as the retired browser bot-music spec started
/// its host (`botRuntime`, `advanceClockWithWall`, an SFU with a 90 s departure timeout): dilla-testhost's in-process
/// LiveKit SFU, reached by the Bot and by each device's media on the host's own listener (`ws://<listen>`, the `-web-root`
/// rule), and the music fixtures ([`music::write_fixtures`]) copied into the Bot's state directory before it starts, where
/// a `dilla_testhost` Bot plays them through the same ffmpeg as a real track. Blocking.
pub fn start_music_host(tag: &str) -> Host {
    let host = launch_with(tag, "127.0.0.1:0", None, true, Sfu::Music);
    let fixtures = music::write_fixtures(&repo_root().join("target/dilla-bot-music-fixtures"));
    host.copy_music_fixtures(&fixtures);
    host.start_bot();
    host
}

/// [`start_host`] with dilla-testhost's in-process LiveKit SFU on the host's own listener (as [`start_music_host`]
/// starts it), without the Bot: calls start and their media can connect. Blocking.
pub fn start_sfu_host(tag: &str) -> Host {
    launch_with(tag, "127.0.0.1:0", None, false, Sfu::Music)
}

/// [`start_sfu_host`] whose instance logs at `level` (debug, info, warn or error) instead of warn: a log check reads
/// everything the instance says (soundboard plan Task 11). The later `-log-level` wins over the default one.
pub fn start_sfu_host_logging(tag: &str, level: &str) -> Host {
    launch_with_args(
        tag,
        "127.0.0.1:0",
        None,
        false,
        Sfu::Music,
        &["-log-level".to_owned(), level.to_owned()],
    )
}

/// [`start_host`] whose instance logs at `level` (debug, info, warn or error) instead of warn, for a log check that reads
/// everything the instance says (the pictures' tests). Blocking.
pub fn start_host_logging(tag: &str, level: &str) -> Host {
    launch_with_args(
        tag,
        "127.0.0.1:0",
        None,
        false,
        Sfu::Off,
        &["-log-level".to_owned(), level.to_owned()],
    )
}

/// The host's in-process LiveKit SFU, if any.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sfu {
    /// None.
    Off,
    /// The music host's and [`start_sfu_host`]'s ([`music::sfu_args`]: its own one-page web root and a 90 s departure
    /// timeout).
    Music,
}

/// [`start_host`] whose account archive quota (`backups.archive_quota_bytes_per_user`) is `bytes`: an archive test
/// meets its `507 E_STORAGE_FULL` (Part C wave 3).
pub fn start_host_with_archive_quota(tag: &str, bytes: u64) -> Host {
    launch_with_args(
        tag,
        "127.0.0.1:0",
        None,
        false,
        Sfu::Off,
        &["-archive-quota".to_owned(), bytes.to_string()],
    )
}

fn launch_with(tag: &str, listen: &str, web_root: Option<&Path>, with_bot: bool, sfu: Sfu) -> Host {
    launch_with_args(tag, listen, web_root, with_bot, sfu, &[])
}

fn launch_with_args(
    tag: &str,
    listen: &str,
    web_root: Option<&Path>,
    with_bot: bool,
    sfu: Sfu,
    extra: &[String],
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
        "{} missing: go build -tags dilla_testhost -o target/dilla-testhost ./cmd/dilla-testhost",
        bin.display()
    );
    assert!(
        wasm.exists(),
        "{} missing: cargo build -p dilla-core-wasi --target wasm32-wasip1 --release",
        wasm.display()
    );
    let data = if with_bot {
        // The Bot's socket is `<data-dir>-bot/gateway.sock`: a Unix socket path holds 107 bytes, so it lives under a
        // short root (host.ts `DILLA_E2E_HOST_DATA_ROOT`, default /tmp/dw), not under a worktree's target/.
        ScratchDir::at(bot::data_dir(tag))
    } else {
        ScratchDir::in_target(&format!("slice-test-host-{tag}"))
    };
    #[cfg(unix)]
    if with_bot {
        // Private from the start (t28-bot-review M4), not only once the Bot starts.
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&*data, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut cmd = std::process::Command::new(&bin);
    cmd.args([
        "-listen",
        listen,
        "-control",
        "127.0.0.1:0",
        "-log-level",
        "warn",
        "-production-acl",
    ])
    .arg("-core")
    .arg(&wasm)
    .arg("-data-dir")
    .arg(&*data);
    cmd.args(extra);
    if let Some(web) = web_root {
        cmd.arg("-web-root").arg(web);
    }
    match sfu {
        Sfu::Off => {}
        Sfu::Music => music::sfu_args(&mut cmd, &data),
    }
    let bot_state = with_bot.then(|| {
        let (args, state) = bot::args(&data, &wasm);
        cmd.args(args);
        state
    });
    let args = cmd.get_args().map(ToOwned::to_owned).collect();
    let mut child = cmd
        .stdout(std::process::Stdio::piped())
        .stderr(if with_bot {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::inherit()
        })
        .spawn()
        .expect("start dilla-testhost");
    let bot = bot_state.map(|state| bot::watch(child.stderr.take().unwrap(), state));
    let (public, control, invites) = greeting(&mut child);
    if let Some(b) = &bot {
        bot::follow_wall_clock(control.clone(), b.stop_clock());
    }
    Host {
        child,
        public,
        control,
        invites,
        data,
        bin,
        args,
        bot,
    }
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// RFC 6238 (HMAC-SHA1, six digits) for a base32 secret.
pub fn totp_code(secret_b32: &str, counter: u64) -> String {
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

/// The host's fake clock, in unix seconds.
pub fn clock_now(host: &Host) -> u64 {
    clock_at(&host.control)
}

/// [`clock_now`] by the host's control listener.
fn clock_at(control: &str) -> u64 {
    let body = reqwest::blocking_get(&format!("{control}/debug/clock"));
    let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
    v["now"].as_u64().unwrap()
}

/// Moves the host's fake clock `seconds` forward.
pub fn advance_clock(host: &Host, seconds: u64) {
    advance_clock_at(&host.control, seconds);
}

/// [`advance_clock`] by the host's control listener.
fn advance_clock_at(control: &str, seconds: u64) {
    reqwest::blocking_post_json(
        &format!("{control}/debug/clock"),
        &format!("{{\"seconds\":{seconds}}}"),
    );
}

/// Tiny blocking HTTP helpers for the control listener, on a runtime of their own.
mod reqwest {
    pub fn blocking_get(url: &str) -> Vec<u8> {
        let url = url.to_owned();
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async {
                ::reqwest::get(url)
                    .await
                    .unwrap()
                    .bytes()
                    .await
                    .unwrap()
                    .to_vec()
            })
        })
        .join()
        .unwrap()
    }

    pub fn blocking_post_json(url: &str, body: &str) {
        let (url, body) = (url.to_owned(), body.to_owned());
        std::thread::spawn(move || {
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(async {
                let status = ::reqwest::Client::new()
                    .post(url)
                    .header("content-type", "application/json")
                    .body(body)
                    .send()
                    .await
                    .unwrap()
                    .status();
                assert!(status.is_success(), "clock post: {status}");
            });
        })
        .join()
        .unwrap();
    }
}

/// The authenticator app of one account. The person has it, and so has a test helper that is given only the person's
/// client ([`next_code_of`]): the instance takes no code twice, so both go on from the same counter.
struct Authenticator {
    control: String,
    secret: String,
    /// The last counter the instance accepted from this account.
    last: Mutex<u64>,
}

impl Authenticator {
    /// The next code the instance takes, moving the host's clock on when the replay guard needs it. Blocking.
    ///
    /// A host whose clock follows the wall clock ([`follows_wall_clock`]) is not moved: it would run ahead of the time its
    /// clients read from its `Date` (the wall clock's), and the proofs they sign by it (a removal's window is 30 s) would be
    /// refused as expired. The next step of the code is waited for there instead, at most 30 s.
    fn next_code(&self) -> String {
        let mut last = self.last.lock().unwrap();
        loop {
            let c = clock_at(&self.control) / 30;
            let want = c.saturating_sub(1).max(*last + 1);
            if want <= c + 1 {
                *last = want;
                return totp_code(&self.secret, want);
            }
            if follows_wall_clock(&self.control) {
                std::thread::sleep(std::time::Duration::from_millis(250));
            } else {
                advance_clock_at(&self.control, 30);
            }
        }
    }
}

/// The control listeners of the hosts whose fake clock follows the wall clock ([`bot::follow_wall_clock`]).
static FOLLOWING: Mutex<std::collections::BTreeSet<String>> =
    Mutex::new(std::collections::BTreeSet::new());

/// Whether the host at `control` follows the wall clock.
fn follows_wall_clock(control: &str) -> bool {
    FOLLOWING.lock().unwrap().contains(control)
}

/// From now on the host at `control` follows the wall clock (a test's own follower says so too).
pub fn now_follows_wall_clock(control: &str) {
    FOLLOWING.lock().unwrap().insert(control.to_owned());
}

/// The authenticators of the accounts this process signed up, by user id.
static AUTHENTICATORS: Mutex<BTreeMap<[u8; 16], Arc<Authenticator>>> = Mutex::new(BTreeMap::new());

/// [`Person::next_code`] for the account `user_id`, which this process signed up. Blocking.
fn next_code_of(user_id: [u8; 16]) -> String {
    let app = AUTHENTICATORS.lock().unwrap().get(&user_id).cloned();
    app.expect("an account made by this fixture").next_code()
}

/// One person on one device: the instance's data root, its keychain, and what sign-up answered and showed.
pub struct Person {
    pub username: String,
    pub cfg: InstanceConfig,
    pub kc: Arc<MemoryKeychain>,
    pub user_id: [u8; 16],
    pub device_id: [u8; 16],
    pub token: String,
    pub recovery_key: String,
    pub totp_secret: String,
    /// What the authenticator's confirmation answered. One works at once, where the authenticator's next code is 30 s away.
    pub backup_codes: Vec<String>,
    app: Arc<Authenticator>,
    /// The data root, which goes with the person and the clients [`start`] started for them; `None` when the caller owns
    /// it ([`sign_up_at`]).
    scratch: Option<Arc<ScratchDir>>,
}

impl Person {
    /// The next code the instance takes from this account, moving the host's clock on when the replay guard needs it.
    pub fn next_code(&mut self, host: &Host) -> String {
        debug_assert_eq!(host.control, self.app.control, "the person's own host");
        self.app.next_code()
    }
}

fn cbor(f: impl FnOnce(&mut Encoder)) -> Vec<u8> {
    let mut e = Encoder::new();
    f(&mut e);
    e.into_vec()
}

/// [`sign_up_at`] on a data root of its own under `target/`, deleted with the person and their clients.
pub async fn sign_up(
    host: &Host,
    invite: &str,
    username: &str,
    display: &str,
    tag: &str,
) -> Person {
    let root = ScratchDir::in_target(&format!("testing-client-{tag}-{username}"));
    let mut person = sign_up_at(
        &host.public,
        &host.control,
        &root,
        invite,
        username,
        display,
    )
    .await;
    person.scratch = Some(Arc::new(root));
    person
}

/// signup.ts `submit` from a fresh client core, then the device list, an authenticator app and the sealed backups.
/// `root` is the instance data root (the caller's to delete); `public` and `control` are the host's listeners. A
/// failing step panics with its name: this is test tooling.
pub async fn sign_up_at(
    public: &str,
    control: &str,
    root: &Path,
    invite: &str,
    username: &str,
    display: &str,
) -> Person {
    sign_up_with(
        public,
        control,
        root,
        invite,
        username,
        display,
        true,
        -ADDED_BEFORE_S.cast_signed(),
    )
    .await
}

/// [`sign_up`] on a device whose clock is `ahead` seconds ahead of this machine's, as its signed device list then says (0:
/// added at the present second). The other sign-ups date their device [`ADDED_BEFORE_S`] back.
pub async fn sign_up_ahead(
    host: &Host,
    invite: &str,
    username: &str,
    display: &str,
    tag: &str,
    ahead: u64,
) -> Person {
    let root = ScratchDir::in_target(&format!("testing-client-{tag}-{username}"));
    let mut person = sign_up_with(
        &host.public,
        &host.control,
        &root,
        invite,
        username,
        display,
        true,
        ahead.cast_signed(),
    )
    .await;
    person.scratch = Some(Arc::new(root));
    person
}

/// [`sign_up`], except that the store is never told its device list was published: the PUT landed on the instance but
/// its answer was lost, as a crash or a dropped connection right after it leaves a device.
pub async fn sign_up_answer_lost(
    host: &Host,
    invite: &str,
    username: &str,
    display: &str,
    tag: &str,
) -> Person {
    let root = ScratchDir::in_target(&format!("testing-client-{tag}-{username}"));
    let mut person = sign_up_with(
        &host.public,
        &host.control,
        &root,
        invite,
        username,
        display,
        false,
        -ADDED_BEFORE_S.cast_signed(),
    )
    .await;
    person.scratch = Some(Arc::new(root));
    person
}

/// How many seconds ago the device of every test harness was added (this one, and `tests/support`), as a person's was a
/// while ago: a device added in the last few seconds removes no message yet (the core's `E_REMOVAL_CLOCK`). A test about a
/// device added now or later asks for it with [`sign_up_ahead`].
pub const ADDED_BEFORE_S: u64 = 20;

/// `added` is the time the device's signed list gives it, in seconds from now.
#[allow(clippy::too_many_arguments)]
async fn sign_up_with(
    public: &str,
    control: &str,
    root: &Path,
    invite: &str,
    username: &str,
    display: &str,
    list_answered: bool,
    added: i64,
) -> Person {
    let mut instances = Instances::load(root).unwrap();
    let base = url::Url::parse(public).unwrap();
    let cfg = instances.add(base.clone()).unwrap();
    let kc = Arc::new(MemoryKeychain::new());
    let mut core = open_store(&cfg, kc.as_ref()).expect("store");

    let anon = ReqwestHttp::new(base.clone(), AuthToken::anonymous()).unwrap();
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
    let recovery_key = core.signup_begin(&instance_id).expect("signup begin");
    let body = core
        .signup_request(invite, username, display, Some(PASSWORD))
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
        .as_secs()
        .saturating_add_signed(added);
    core.signup_complete(&user_id, username, now, &signer)
        .expect("signup complete");

    let authed = ReqwestHttp::new(base.clone(), AuthToken::new(token.as_str())).unwrap();
    authed
        .call::<r::PutDeviceList>(&[&hex(&user_id)], Raw(core.device_list_body().unwrap()))
        .await
        .expect("device list");
    if list_answered {
        core.device_list_published().unwrap();
    }
    // An authenticator app, confirmed with the host's clock.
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
    let control = control.to_owned();
    let clock = tokio::task::spawn_blocking({
        let control = control.clone();
        move || clock_at(&control)
    })
    .await
    .unwrap();
    let counter = clock / 30;
    let code = totp_code(&secret, counter);
    let Raw(codes) = authed
        .call::<r::TotpConfirm>(
            &[],
            r::Secret(zeroize::Zeroizing::new(cbor(|e| {
                e.array(1).text(&code);
            }))),
        )
        .await
        .expect("totp confirm");
    let backup_codes = decode_strict(&codes, |d| {
        d.array(1)?;
        let n = d.array_len()?;
        (0..n).map(|_| Ok(d.text()?.to_owned())).collect()
    })
    .expect("the backup codes");
    // The sealed root and state objects, as the web worker uploads them on its first ready past the factor gate (ensureBackups; a factor owed refuses them): a new
    // device recovers from them.
    let sealed = core.sealed_objects().unwrap();
    let (root_obj, state) = decode_strict(&sealed, |d| {
        d.array(3)?;
        let root = d.bytes()?.to_vec();
        let state = d.bytes()?.to_vec();
        d.skip()?;
        Ok((root, state))
    })
    .expect("sealed objects");
    for (kind, object) in [("0", &root_obj), ("1", &state)] {
        authed
            .call::<r::PutBackup>(
                &[kind],
                Raw(cbor(|e| {
                    e.array(1).bytes(object);
                })),
            )
            .await
            .expect("backup");
    }
    core.state_sealed_uploaded().unwrap();

    drop(core);
    let app = Arc::new(Authenticator {
        control,
        secret: secret.clone(),
        last: Mutex::new(counter),
    });
    AUTHENTICATORS.lock().unwrap().insert(user_id, app.clone());
    Person {
        username: username.to_owned(),
        cfg,
        kc,
        user_id,
        device_id,
        token,
        recovery_key,
        totp_secret: secret,
        backup_codes,
        app,
        scratch: None,
    }
}

/// Forgets the sign-up session in the store, so the client establishes its own from the device key.
pub fn clear_session(p: &Person) {
    let mut core = open_store(&p.cfg, p.kc.as_ref()).unwrap();
    core.session_clear().unwrap();
}

/// The read marker this device's store holds for the text channel `channel` (its group's `target_id`): the sequence
/// number its next backlog is measured against. Open it only while no client runs on the store (after
/// [`crate::Client::stop`] and [`crate::client::StoreProbe::is_closed`]), so no write of the old runtime can follow.
pub fn read_marker(p: &Person, channel: [u8; 16]) -> u64 {
    let core = open_store(&p.cfg, p.kc.as_ref()).expect("the store opens");
    let rows =
        crate::sync::GroupRow::decode_all(&core.groups().expect("the groups")).expect("group rows");
    let g = rows
        .iter()
        .find(|r| r.kind == 0 && r.target_id == channel)
        .expect("the channel's group is in the store");
    core.read_marker(&g.group_id).expect("the read marker")
}

/// A community named `name` with one text channel, #general, owned by `owner`; every one of `members` joins it.
/// Answers the community id.
pub fn community(host: &Host, owner: &Person, name: &str, members: &[&Person]) -> [u8; 16] {
    community_with(host, owner, name, members, &[])
}

/// A channel to make: its kind (0 text, 1 voice, 2 category), its name and the name of the category it sits in.
pub type ChannelSpec<'a> = (u64, &'a str, Option<&'a str>);

/// [`community`] with more channels after #general, made in order (a category before the channels in it).
pub fn community_with(
    host: &Host,
    owner: &Person,
    name: &str,
    members: &[&Person],
    channels: &[ChannelSpec<'_>],
) -> [u8; 16] {
    let placed: Vec<PlacedChannel<'_>> = channels.iter().map(|c| (*c, None)).collect();
    community_placed(host, owner, name, members, &placed)
}

/// A channel to make at a position of its own (`None`: the instance's default).
pub type PlacedChannel<'a> = (ChannelSpec<'a>, Option<u64>);

/// [`community_with`], each channel at its position: a screen fixture's `position`s, which the web client orders by.
pub fn community_placed(
    host: &Host,
    owner: &Person,
    name: &str,
    members: &[&Person],
    channels: &[PlacedChannel<'_>],
) -> [u8; 16] {
    use dilla_core::ids::DeviceId;
    use dilla_testkit::HttpDs;
    let mut ds = HttpDs::with_session(
        &host.public,
        DeviceId::from_bytes(owner.device_id),
        owner.token.clone(),
    )
    .unwrap();
    let c = ds.create_community(name).unwrap();
    ds.create_text_channel(&c, "general").unwrap();
    let mut made: Vec<(&str, [u8; 16])> = Vec::new();
    for ((kind, channel, parent), position) in channels {
        let parent = parent.map(|parent| {
            made.iter()
                .find(|(n, _)| *n == parent)
                .expect("the category is made first")
                .1
        });
        let (id, _, _) = match (parent, position) {
            (parent, Some(at)) => ds
                .create_channel_at(&c, *kind, channel, parent.as_ref(), *at)
                .unwrap(),
            (Some(parent), None) => ds.create_channel_in(&c, *kind, channel, &parent).unwrap(),
            (None, None) => ds.create_channel(&c, *kind, channel).unwrap(),
        };
        made.push((channel, id));
    }
    let code = ds.create_invite(&c, 64, 3600).unwrap();
    drop(ds);
    for m in members {
        let mut ds = HttpDs::with_session(
            &host.public,
            DeviceId::from_bytes(m.device_id),
            m.token.clone(),
        )
        .unwrap();
        ds.join_community(&c, &code).unwrap();
    }
    c
}

/// `Client::start` blocks on its own runtime, so it is called off the caller's.
pub async fn start(p: &Person) -> Client {
    let (cfg, kc) = (p.cfg.clone(), p.kc.clone());
    let mut client =
        tokio::task::spawn_blocking(move || Client::start(cfg, kc).expect("client starts"))
            .await
            .unwrap();
    if let Some(dir) = &p.scratch {
        client.hold_scratch(dir.clone());
    }
    client
}

/// A new device of `person`'s account, signed in as the app does on a fresh install (password, authenticator code,
/// recovery key), on a data root of its own under `target/` (named by `tag`, deleted with the client), and started.
pub async fn second_device(host: &Host, person: &mut Person, tag: &str) -> Client {
    use crate::signin::{Owed, SignIn};
    let root = ScratchDir::in_target(&format!("testing-client-{tag}-{}-second", person.username));
    let cfg = Instances::load(&root)
        .expect("an instance list")
        .add(person.cfg.server.clone())
        .expect("an instance");
    let kc = Arc::new(MemoryKeychain::new());
    let mut sign_in = SignIn::new(cfg.clone(), kc.clone()).expect("a sign-in");
    let owed = sign_in
        .login(&person.username, PASSWORD)
        .await
        .expect("the password");
    assert_eq!(owed, Owed::Code);
    let code = person.next_code(host);
    sign_in.code(&code).await.expect("the code");
    sign_in
        .add_device(&person.recovery_key)
        .await
        .expect("the recovery key");
    drop(sign_in);
    let mut client =
        tokio::task::spawn_blocking(move || Client::start(cfg, kc).expect("the device starts"))
            .await
            .unwrap();
    client.hold_scratch(Arc::new(root));
    client
}

/// [`second_device`]'s sign-in with its own list PUT failing as `fault` says, not started: the key step answers that the
/// start must finish it. Answers the device's instance, keychain and data root (to hold until its client is gone).
pub async fn second_device_faulted(
    host: &Host,
    person: &mut Person,
    tag: &str,
    fault: crate::signin::ListPutFault,
) -> (InstanceConfig, Arc<MemoryKeychain>, ScratchDir) {
    use crate::signin::{Enrolled, Owed, SignIn};
    let root = ScratchDir::in_target(&format!("testing-client-{tag}-{}-faulted", person.username));
    let cfg = Instances::load(&root)
        .expect("an instance list")
        .add(person.cfg.server.clone())
        .expect("an instance");
    let kc = Arc::new(MemoryKeychain::new());
    let mut sign_in = SignIn::new(cfg.clone(), kc.clone()).expect("a sign-in");
    sign_in.fault_list_put(fault);
    let owed = sign_in
        .login(&person.username, PASSWORD)
        .await
        .expect("the password");
    assert_eq!(owed, Owed::Code);
    let code = person.next_code(host);
    sign_in.code(&code).await.expect("the code");
    let enrolled = sign_in
        .add_device(&person.recovery_key)
        .await
        .expect("the recovery key");
    assert!(
        matches!(enrolled, Enrolled::FinishAtStart(_)),
        "the faulted list PUT leaves the start to finish: {enrolled:?}"
    );
    drop(sign_in);
    (cfg, kc, root)
}

/// Tells the client's threads area what the viewer may do in `channel` (`Threads::set_channel_bits`) and waits (at most
/// 10 s) until the published snapshot carries `bits` for it, answering that snapshot. The setter only queues the change on
/// the client's update loop, so a snapshot read straight after it can still lack the bits (the commands' local permission
/// checks then refuse); a test builds what it reads from the answered snapshot.
pub async fn set_channel_bits_and_wait(
    client: &Client,
    channel: crate::state::ChannelId,
    bits: Option<u64>,
) -> Arc<AppState> {
    client.threads().set_channel_bits(channel, bits);
    wait_for(
        client,
        Duration::from_secs(10),
        "the channel's bits in the snapshot",
        |s| s.threads.channel_bits.get(&channel).copied() == bits,
    )
    .await
}

/// `PUT /v1/communities/{id}/releases` `[on, null]` as `client`, straight over the socket: the setting changes as the
/// instance answers it, without `ServerAdmin::set_releases`' own open of the channel, as when that open failed.
pub async fn put_releases_raw(client: &Client, community: crate::state::CommunityId, on: bool) {
    use crate::gateway::frames::Value;
    let body = Value::Array(vec![Value::Uint(u64::from(on)), Value::Null]).encode();
    let answer = client
        .inner()
        .socket_requests()
        .request(
            "PUT",
            format!("/v1/communities/{}/releases", community.hex()),
            zeroize::Zeroizing::new(body),
            crate::sync::requests::random_idem(),
        )
        .await
        .expect("PUT releases");
    assert_eq!(answer.status, 204, "PUT releases");
}

/// `GET /v1/channels/{id}/members` as `client` (a socket route the client's route table has no row for): the channel's
/// members as the instance derives them from its permissions, sorted.
pub async fn channel_members(client: &Client, channel: crate::state::ChannelId) -> Vec<[u8; 16]> {
    use crate::gateway::frames::Value;
    let answer = client
        .inner()
        .socket_requests()
        .request(
            "GET",
            format!("/v1/channels/{}/members", channel.hex()),
            zeroize::Zeroizing::new(Vec::new()),
            None,
        )
        .await
        .expect("GET channel members");
    assert_eq!(answer.status, 200, "GET channel members");
    let Ok(Value::Array(rows)) = Value::decode(&answer.body) else {
        panic!("channel members: not an array");
    };
    let mut out: Vec<[u8; 16]> = rows
        .iter()
        .map(|row| {
            row.as_array()
                .and_then(|a| a.first())
                .and_then(Value::as_bytes)
                .and_then(|b| <[u8; 16]>::try_from(b).ok())
                .expect("channel members: a 16-byte id")
        })
        .collect();
    out.sort_unstable();
    out
}

/// `GET /v1/communities/{id}/assets?kind=0` as `client`, over the socket (a socket route, wire 8): the `blob_id` of each
/// of the community's live sound references, in the instance's order.
pub async fn asset_blobs(client: &Client, community: crate::state::CommunityId) -> Vec<[u8; 32]> {
    use crate::gateway::frames::Value;
    let answer = client
        .inner()
        .socket_requests()
        .request(
            "GET",
            format!("/v1/communities/{}/assets?kind=0", community.hex()),
            zeroize::Zeroizing::new(Vec::new()),
            None,
        )
        .await
        .expect("GET asset references");
    assert_eq!(answer.status, 200, "GET asset references");
    let Ok(Value::Array(rows)) = Value::decode(&answer.body) else {
        panic!("asset references: not an array");
    };
    rows.iter()
        .map(|row| {
            row.as_array()
                .and_then(|a| a.first())
                .and_then(Value::as_bytes)
                .and_then(|b| <[u8; 32]>::try_from(b).ok())
                .expect("asset references: a 32-byte blob id")
        })
        .collect()
}

/// `DELETE /v1/communities/{id}/assets/{blob}` as `client` and nothing else: no remove hint is sent.
pub async fn delete_asset_as(
    client: &Client,
    community: crate::state::CommunityId,
    blob: [u8; 32],
) {
    client
        .inner()
        .api()
        .delete_asset(&community.0, &blob)
        .await
        .unwrap_or_else(|e| panic!("DELETE asset: status {} code {}", e.status, e.code));
}

/// Sends the remove hint of the sound `asset` as `client`, whose reference stays (any member can send one).
pub async fn send_remove_hint(
    client: &Client,
    community: crate::state::CommunityId,
    asset: crate::features::soundboard::AssetId,
) {
    let inner = client.inner();
    let raw = crate::features::soundboard::core_call(inner, move |core| {
        core.asset_send_remove(&community.0, &asset.0, dilla_core::assets::ASSET_KIND_SOUND)
    })
    .await
    .expect("the hint is sealed");
    let upload = crate::gateway::frames::Value::decode(&raw)
        .ok()
        .and_then(|v| crate::sync::assets::upload_of(&v).ok())
        .expect("an upload");
    let sent = inner.engine().post_uploads(vec![upload]).await.pop();
    assert!(matches!(sent, Some(Ok(_))), "the hint is posted");
}

/// `GET /v1/users/{user}/avatar/{blob}` as `client` (an HTTP route the client's own fetch uses): the stored picture, or
/// `None` on the instance's one `404` (no such picture, or nothing shared with its owner). Any other answer panics.
pub async fn get_avatar_as(client: &Client, user: [u8; 16], blob: [u8; 32]) -> Option<Vec<u8>> {
    client
        .inner()
        .api()
        .get_avatar(&user, &blob, crate::features::avatars::MAX_STORED)
        .await
        .unwrap_or_else(|e| panic!("GET avatar: status {} code {}", e.status, e.code))
}

/// `GET /v1/users/{user}/avatar` as `client` (a socket route): `user`'s reference list, CBOR; a `404` is the empty list.
pub async fn list_avatar_as(client: &Client, user: [u8; 16]) -> Vec<u8> {
    client
        .inner()
        .api()
        .list_avatar(&user)
        .await
        .unwrap_or_else(|e| panic!("GET avatar list: status {} code {}", e.status, e.code))
}

/// `PUT /v1/channels/{channel}/members/{user}` as `client` (a socket route): adds `user` to a group DM `client` is in.
pub async fn add_channel_member(client: &Client, channel: crate::state::ChannelId, user: [u8; 16]) {
    let answer = client
        .inner()
        .socket_requests()
        .request(
            "PUT",
            format!("/v1/channels/{}/members/{}", channel.hex(), hex(&user)),
            zeroize::Zeroizing::new(Vec::new()),
            crate::sync::requests::random_idem(),
        )
        .await
        .expect("PUT channel member");
    assert!(
        answer.status == 200 || answer.status == 204,
        "PUT channel member: status {}",
        answer.status
    );
}

/// Waits (at most `within`) until `pred` holds for the client's state, answering that state.
pub async fn wait_for(
    client: &Client,
    within: Duration,
    what: &str,
    pred: impl Fn(&AppState) -> bool,
) -> Arc<AppState> {
    let mut rx = client.state();
    let deadline = Instant::now() + within;
    loop {
        {
            let s = rx.borrow_and_update().clone();
            if pred(&s) {
                return s;
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            // Where the client stood: a wait that never ends tells a connection that never came from a slow one.
            let s = rx.borrow().clone();
            panic!(
                "timed out waiting for {what} ({:?}, phase {:?})",
                s.connection, s.account.phase
            );
        }
        let _ = tokio::time::timeout(left, rx.changed()).await;
    }
}
