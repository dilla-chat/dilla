//! The in-app updater (release plan Task 14b, decision D9: our own minimal updater on every OS, no Sparkle).
//!
//! - [`check`] reads the signed feed ([`FEED_URL`] and its `.sig`, at most 1 MiB and 128 bytes) and hands it to
//!   [`feed::verify`]: the signature under the pinned keys before anything parses it, then the channel, the expiry and
//!   a version strictly above this one ([`feed::select`]).
//! - [`download`] streams this platform's asset into a staging directory chosen by the platform (beside the AppImage or
//!   the app bundle, so the swap stays on one file system; the temporary directory on Windows), held to the feed's size
//!   and SHA-512 as it arrives ([`feed::Checked`]); anything else is deleted.
//! - The platform module prepares the download (`apply_linux`, `apply_mac`, `apply_win`) and applies it when the app
//!   quits for "Restart to update" ([`super::native::QuitReason::UpdateRestart`], which asks the quit guards first):
//!   an AppImage is renamed over itself and started again, a macOS bundle is checked against the Developer ID team and
//!   swapped in one step, and the Windows installer runs silently. An update that cannot be applied starts the old app
//!   again.
//! - **When:** at start and every [`CHECK_EVERY`] (a release build), and on "Check for updates"; only for a copy that
//!   [`checks_feed`].
//! - **The Microsoft Store** (Windows Store plan Task 3, `apply_win::decide`): a packaged copy ([`Installed::Store`]) is
//!   updated by the Store, and an installer copy once the Store listing is public ([`Installed::MovedToStore`], the
//!   bridge) no longer updates. Neither reads the feed or announces a version. Each has one update row that opens the
//!   Store page ("Updates come from the Microsoft Store", "Get Dilla from the Microsoft Store"); a moved copy also shows
//!   "Dilla for Windows moved to the Microsoft Store" [`MOVED_NOTICE_AFTER`] after each launch, whose click opens the
//!   Store page (routed by `native::notifier::respond` through [`is_moved_notice`]).
//!
//! **UI** (beta.5 `main.ts` `refreshMenu`: the update rows of the tray and the macOS application menu, its tooltip and
//! its dialogs): "Check for updates" / "Checking for updates…" / "Update failed — retry"; for a copy the updater does
//! not replace, "Dilla {version} is available…" with "Update using your package manager" or the release page; once an
//! update is ready, "Restart to update". beta.5's message boxes after a check the person asked for ("Dilla is up to
//! date.", "Could not update Dilla") are OS notifications here. The copy is in `clients/desktop/strings/desktopUpdate.ts`.

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub mod apply_linux;
pub mod apply_mac;
pub mod apply_win;
pub mod feed;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use apply_linux as platform;
#[cfg(target_os = "macos")]
use apply_mac as platform;
#[cfg(target_os = "windows")]
use apply_win as platform;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{App, Global, SharedString, SystemNotification, Task};
use jiff::Timestamp;
use semver::Version;
use tokio::sync::mpsc;

use crate::native::{NativeShell, QuitReason, TrayItem, TraySection, TraySlot};
use crate::strings::{t, tf};
use feed::{Checked, DownloadError, FeedError, Trust, Update};

/// The signed format-2 feed, whose document carries its release tag (release split Task 7).
pub const FEED_URL: &str = "https://dilla-chat.github.io/dilla/desktop/desktop-alpha.json";
/// How often a running app checks.
pub const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// The flag a launch started by the updater carries: it waits for the quitting app's single-instance lock
/// (`native::single_instance`).
pub const RELAUNCHED: &str = "--updated";
/// The name every staging directory starts with.
const STAGING_PREFIX: &str = ".dilla-update-";
/// The tag of the notice a copy moved to the Store shows at each launch.
pub const MOVED_TAG: &str = "dilla-moved-to-store";
/// How long after start a copy moved to the Store shows its notice.
pub const MOVED_NOTICE_AFTER: Duration = Duration::from_secs(10);

/// This platform's asset (release plan: `dilla-<v>-<os>-<arch>.<ext>`).
pub const ASSET_SUFFIX: &str = if cfg!(target_os = "macos") {
    "mac-arm64.zip"
} else if cfg!(target_os = "windows") {
    "win-x64-setup.exe"
} else {
    "linux-x64.AppImage"
};

/// The running version (the crate version equals the release tag's, release plan D1).
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the crate version is semver")
}

/// Why an update did not happen.
#[derive(Debug)]
pub enum Error {
    /// The feed or the download could not be fetched.
    Network(String),
    /// The feed did not pass its checks.
    Feed(FeedError),
    /// The download is not the feed's asset.
    Download(DownloadError),
    /// The staging directory could not be made: this copy cannot replace itself.
    NotWritable(std::io::Error),
    Io(std::io::Error),
    /// The platform step refused or failed.
    Apply(String),
}

impl Error {
    /// The code for a log line, never its text (a URL, a path or an OS message).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Network(_) => "network",
            Self::Feed(_) => "feed",
            Self::Download(_) => "download",
            Self::NotWritable(_) => "not-writable",
            Self::Io(_) => "io",
            Self::Apply(_) => "apply",
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Network(e) => write!(f, "network: {e}"),
            Self::Feed(e) => write!(f, "feed: {e}"),
            Self::Download(e) => write!(f, "download: {e}"),
            Self::NotWritable(e) => write!(f, "the staging directory: {e}"),
            Self::Io(e) => write!(f, "{e}"),
            Self::Apply(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<FeedError> for Error {
    fn from(e: FeedError) -> Self {
        Self::Feed(e)
    }
}

impl From<DownloadError> for Error {
    fn from(e: DownloadError) -> Self {
        Self::Download(e)
    }
}

impl Error {
    /// The person's message (a `desktop.update.error.*` key).
    fn message_key(&self) -> &'static str {
        match self {
            Self::Network(_) => "desktop.update.error.network",
            Self::Feed(_) | Self::Download(_) => "desktop.update.error.invalid",
            Self::NotWritable(_) | Self::Io(_) | Self::Apply(_) => "desktop.update.error.install",
        }
    }
}

/// How this copy of the app is installed, which decides what an update does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Installed {
    /// The app replaces itself; downloads are staged under `staging`.
    SelfUpdating { staging: PathBuf },
    /// A deb or rpm (or AUR) install: the package manager updates it (the feed still announces versions).
    PackageManager,
    /// A Microsoft Store package: the Store updates it; it never reads the feed.
    Store,
    /// An installer copy after the Store listing went public: it no longer updates and points to the Store.
    MovedToStore,
    /// Any other copy: the person downloads the new version.
    Manual,
}

/// How this copy is installed (the platform's rules).
pub fn installed() -> Installed {
    platform::installed()
}

/// Where a copy installed as `installed` sweeps the staging directories an earlier run left: its own staging parent,
/// and for a copy moved to the Store the temporary directory `temp` the bridge installer was staged in (Windows stages
/// under it). Other copies stage nothing.
pub fn leftover_staging(installed: &Installed, temp: &Path) -> Option<PathBuf> {
    match installed {
        Installed::SelfUpdating { staging } => Some(staging.clone()),
        Installed::MovedToStore => Some(temp.to_owned()),
        Installed::PackageManager | Installed::Store | Installed::Manual => None,
    }
}

/// Whether a copy installed as `installed` reads the feed: never for a Store copy or a copy moved to the Store.
pub fn checks_feed(installed: &Installed) -> bool {
    !matches!(installed, Installed::Store | Installed::MovedToStore)
}

/// Whether the Store page exists yet: until the listing is public nothing offers to open it.
pub fn store_listed() -> bool {
    crate::native::packaging::identity().listed
}

/// Opens the Store page of the Dilla product.
pub fn open_store_page(cx: &mut App) {
    cx.open_url(&crate::native::packaging::identity().store_page());
}

// ---------------------------------------------------------------------------------------------------------------------
// Check and download
// ---------------------------------------------------------------------------------------------------------------------

fn client(follow_redirects: bool) -> Result<reqwest::Client, Error> {
    let redirects = if follow_redirects {
        // GitHub's release downloads redirect to its asset host; the bytes are held to the signed hash either way.
        reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 {
                attempt.error("too many redirects")
            } else if attempt.url().scheme() != "https" {
                attempt.error("a redirect left https")
            } else {
                attempt.follow()
            }
        })
    } else {
        // GitHub Pages serves the feed itself.
        reqwest::redirect::Policy::none()
    };
    reqwest::Client::builder()
        .https_only(true)
        .redirect(redirects)
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| Error::Network(e.to_string()))
}

fn network(e: reqwest::Error) -> Error {
    Error::Network(e.without_url().to_string())
}

/// GETs `url` (status 200), refusing more than `max` bytes before reading them all.
async fn get_limited(client: &reqwest::Client, url: &str, max: usize) -> Result<Vec<u8>, Error> {
    let mut response = client.get(url).send().await.map_err(network)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(Error::Network(format!("HTTP {}", response.status())));
    }
    if response.content_length().is_some_and(|n| n > max as u64) {
        return Err(FeedError::Size.into());
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        if body.len() + chunk.len() > max {
            return Err(FeedError::Size.into());
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// Reads and checks the feed at `now`: the update for this platform when the feed offers a newer version.
pub async fn check(now: Timestamp) -> Result<Option<Update>, Error> {
    let client = client(false)?;
    let feed = get_limited(&client, FEED_URL, feed::MAX_FEED).await?;
    let sig = get_limited(&client, &format!("{FEED_URL}.sig"), feed::MAX_SIG).await?;
    let release = feed::verify(&feed, &sig, Trust::pinned(), now)?;
    Ok(feed::select(&release, &current_version(), ASSET_SUFFIX))
}

/// Downloads `update` into this copy's staging directory.
pub async fn download(update: &Update) -> Result<PathBuf, Error> {
    match installed() {
        Installed::SelfUpdating { staging } => download_into(update, &staging).await,
        _ => Err(Error::Apply("this copy does not replace itself".into())),
    }
}

/// A new private staging directory under `parent`.
fn staging_dir(parent: &Path) -> Result<PathBuf, Error> {
    let mut id = [0u8; 8];
    getrandom::fill(&mut id).map_err(|e| Error::Apply(e.to_string()))?;
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let dir = parent.join(format!("{STAGING_PREFIX}{hex}"));
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix sets the mode"))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir).map_err(Error::NotWritable)?;
    Ok(dir)
}

/// Streams `update` into a new staging directory under `parent`; on any failure the directory is removed.
pub async fn download_into(update: &Update, parent: &Path) -> Result<PathBuf, Error> {
    let dir = staging_dir(parent)?;
    let path = dir.join(&update.asset.name);
    let result = fetch_checked(update, &path).await;
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&dir);
    }
    result.map(|()| path)
}

async fn fetch_checked(update: &Update, path: &Path) -> Result<(), Error> {
    let client = client(true)?;
    let mut response = client.get(update.url()).send().await.map_err(network)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(Error::Network(format!("HTTP {}", response.status())));
    }
    if response
        .content_length()
        .is_some_and(|n| n != update.asset.size)
    {
        return Err(DownloadError::Size.into());
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    let mut checked = Checked::new(&update.asset);
    while let Some(chunk) = response.chunk().await.map_err(network)? {
        checked.push(&chunk)?;
        file.write_all(&chunk)?;
    }
    checked.finish()?;
    file.sync_all()?;
    Ok(())
}

/// Re-reads a staged file and holds it to the asset again (right before an AppImage or installer is used).
pub fn recheck(path: &Path, update: &Update) -> Result<(), Error> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut checked = Checked::new(&update.asset);
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        checked.push(&buf[..n])?;
    }
    Ok(checked.finish()?)
}

/// Removes the staging directories a previous run left (a crash, a refused update) under `parent`.
fn sweep(parent: &Path) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(STAGING_PREFIX)
            && e.file_type().is_ok_and(|t| t.is_dir())
        {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// Applies a staged update (the app is quitting): the platform's step, after the staged file is checked again where it
/// is a single file. When it fails, the app as it was starts again.
fn apply(staged: &Path, update: &Update) {
    let result = if cfg!(target_os = "macos") {
        // The bundle's code signature is checked again inside the platform step.
        platform::apply(staged)
    } else {
        recheck(staged, update).and_then(|()| platform::apply(staged))
    };
    if result.is_err() {
        log::error!("dilla-desktop: the update could not be applied");
        if let Err(e) = platform::relaunch_current() {
            not_started_again(&e);
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// The app's side: state, schedule, tray rows
// ---------------------------------------------------------------------------------------------------------------------

/// What the updater is doing (beta.5 `UpdateState`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    Downloading,
    /// A newer version this copy does not install itself.
    Available {
        version: String,
        /// The verified release tag: its release page is offered.
        tag: String,
        package_manager: bool,
    },
    /// Downloaded, checked and staged: "Restart to update".
    Ready {
        version: String,
    },
    /// The last check or download failed; `message` is a `desktop.update.error.*` key.
    Failed {
        message: &'static str,
    },
}

/// What the worker thread reports.
enum Event {
    Found(Update),
    Staged(PathBuf, Update),
    UpToDate,
    Failed(Error),
}

struct Updater {
    installed: Installed,
    phase: Phase,
    /// The staged update while [`Phase::Ready`].
    staged: Option<(PathBuf, Update)>,
    /// The check in progress was asked for ("Check for updates"): its result is told.
    manual: bool,
    /// The version and tag the last check found (kept while it downloads).
    found: Option<(String, String)>,
    /// A check (or its download) is running.
    running: bool,
    /// When the last check ended with nothing newer (unix milliseconds): About & updates says when it looked.
    checked_ms: Option<u64>,
    /// A test's updater: a check sets its phase and starts no worker.
    held: bool,
    _schedule: Option<Task<()>>,
}

impl Global for Updater {}

/// Puts the updater in place: its tray rows, the apply step at quit, and (a release build) the checks at start and
/// every [`CHECK_EVERY`].
pub fn install(cx: &mut App) {
    let installed = installed();
    if let Some(parent) = leftover_staging(&installed, &std::env::temp_dir()) {
        std::thread::spawn(move || sweep(&parent));
    }
    let checks = checks_feed(&installed);
    let moved = installed == Installed::MovedToStore;
    cx.set_global(Updater {
        installed,
        phase: Phase::Idle,
        staged: None,
        manual: false,
        found: None,
        running: false,
        checked_ms: None,
        held: false,
        _schedule: None,
    });
    NativeShell::add_tray_section(
        TraySection::new(TraySlot::Update, |cx| {
            cx.try_global::<Updater>()
                .map_or_else(Vec::new, |u| rows(&u.phase, &u.installed))
        }),
        cx,
    );
    cx.on_app_quit(|cx| {
        if NativeShell::quit_reason(cx) == Some(QuitReason::UpdateRestart)
            && let Some((staged, update)) =
                cx.try_global::<Updater>().and_then(|u| u.staged.clone())
        {
            apply(&staged, &update);
        }
        async {}
    })
    .detach();
    if moved {
        // Once per launch: the notice comes back until the old copy is uninstalled.
        let notice = cx.spawn(async move |cx| {
            cx.background_executor().timer(MOVED_NOTICE_AFTER).await;
            cx.update(|cx| {
                if !NativeShell::is_quitting(cx) {
                    cx.show_system_notification(moved_notice());
                }
            });
        });
        cx.global_mut::<Updater>()._schedule = Some(notice);
    } else if checks && !cfg!(debug_assertions) {
        let schedule = cx.spawn(async move |cx| {
            loop {
                cx.update(|cx| start_check(false, cx));
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        });
        cx.global_mut::<Updater>()._schedule = Some(schedule);
    }
}

/// The notice a copy moved to the Store shows once per launch; its click opens the Store page.
pub fn moved_notice() -> SystemNotification {
    SystemNotification {
        tag: SharedString::new_static(MOVED_TAG),
        title: SharedString::new_static(t("desktop.update.moved.title")),
        body: SharedString::new_static(t("desktop.update.moved.body")),
        actions: Vec::new(),
    }
}

/// Whether a notification response with `tag` is the moved notice's (`native::notifier::respond` opens the Store page).
pub fn is_moved_notice(tag: &str) -> bool {
    tag == MOVED_TAG
}

/// A Store copy's one row: while the listing is not public (`listed` false) it only says where updates come from, since
/// the Store page does not exist yet; once listed it opens the Store page.
fn store_row(listed: bool) -> TrayItem {
    let label = t("desktop.update.store");
    if listed {
        TrayItem::action(label, open_store_page)
    } else {
        TrayItem::Action {
            label: label.into(),
            enabled: false,
            run: Rc::new(|_| {}),
        }
    }
}

/// The tray rows for `phase` of a copy installed as `installed` (beta.5 `refreshMenu`). A Store copy and a copy moved to
/// the Store have one row and no "Check for updates"; a moved copy's row opens the Store page, and a Store copy's does once
/// the listing is public ([`store_row`]).
pub fn rows(phase: &Phase, installed: &Installed) -> Vec<TrayItem> {
    match installed {
        Installed::Store => return vec![store_row(store_listed())],
        Installed::MovedToStore => {
            return vec![TrayItem::action(
                t("desktop.update.moved.row"),
                open_store_page,
            )];
        }
        Installed::SelfUpdating { .. } | Installed::PackageManager | Installed::Manual => {}
    }
    let busy = matches!(phase, Phase::Checking | Phase::Downloading);
    let check = match phase {
        Phase::Checking => t("desktop.update.checking"),
        Phase::Failed { .. } => t("desktop.update.retry"),
        _ => t("desktop.update.check"),
    };
    let mut rows = vec![TrayItem::Action {
        label: check.into(),
        enabled: !busy,
        run: Rc::new(|cx| start_check(true, cx)),
    }];
    match phase {
        Phase::Available {
            version,
            tag,
            package_manager,
        } => {
            let (message, action) = if *package_manager {
                ("desktop.update.available", "desktop.update.packageManager")
            } else {
                (
                    "desktop.update.availableDownload",
                    "desktop.update.releasePage",
                )
            };
            let page = format!("{}/tag/{tag}", feed::RELEASES);
            rows.push(TrayItem::Action {
                label: tf(message, &[("version", version)]).into(),
                enabled: false,
                run: Rc::new(|_| {}),
            });
            rows.push(TrayItem::action(t(action), move |cx| cx.open_url(&page)));
        }
        Phase::Ready { .. } => rows.push(TrayItem::action(t("desktop.update.restart"), |cx| {
            NativeShell::request_quit_for(QuitReason::UpdateRestart, cx);
        })),
        _ => {}
    }
    rows
}

fn now_ms() -> u64 {
    u64::try_from(Timestamp::now().as_millisecond()).unwrap_or(0)
}

/// Whether this app has an updater: a fixture has none.
pub fn in_place(cx: &App) -> bool {
    cx.has_global::<Updater>()
}

/// Whether a check or its download runs. [`phase`] alone does not say it: a ready update stays [`Phase::Ready`].
pub fn is_running(cx: &App) -> bool {
    cx.try_global::<Updater>().is_some_and(|u| u.running)
}

/// What the updater is doing now (read-only; [`Phase::Idle`] before the updater is installed).
pub fn phase(cx: &App) -> Phase {
    cx.try_global::<Updater>()
        .map_or(Phase::Idle, |u| u.phase.clone())
}

/// How this copy is installed, as the updater holds it (what [`installed`] answered at start).
pub fn installed_now(cx: &App) -> Installed {
    cx.try_global::<Updater>()
        .map_or(Installed::Manual, |u| u.installed.clone())
}

/// When the last check found nothing newer, in unix milliseconds; `None` before one has.
pub fn last_checked_ms(cx: &App) -> Option<u64> {
    cx.try_global::<Updater>().and_then(|u| u.checked_ms)
}

/// Runs `f` each time the updater's state changes (a view that shows it draws again).
pub fn observe<T: 'static>(
    cx: &mut gpui::Context<T>,
    f: impl Fn(&mut T, &mut gpui::Context<T>) + 'static,
) -> gpui::Subscription {
    cx.observe_global::<Updater>(move |this, cx| f(this, cx))
}

/// "Restart to update": the quit the update applies at.
pub fn restart_to_update(cx: &mut App) {
    NativeShell::request_quit_for(QuitReason::UpdateRestart, cx);
}

/// Quits and starts this copy again: a start reads anew where the data folder is. When the new one cannot be started,
/// this one stays.
pub fn start_again(cx: &mut App) -> std::io::Result<()> {
    let started = platform::relaunch_current().and_then(|mut child| {
        // On macOS the child is `open`, which ends once the app was started, or refused.
        if cfg!(target_os = "macos") && !child.wait()?.success() {
            return Err(std::io::ErrorKind::Other.into());
        }
        Ok(())
    });
    quit_for(started, cx)
}

fn quit_for(started: std::io::Result<()>, cx: &mut App) -> std::io::Result<()> {
    match &started {
        Ok(()) => NativeShell::quit_now(cx),
        Err(e) => not_started_again(e),
    }
    started
}

fn not_started_again(e: &std::io::Error) {
    log::warn!(
        "dilla-desktop: the app could not be started again ({:?})",
        e.kind()
    );
}

/// Opens the release page of the version an update was found for.
pub fn open_release_page(tag: &str, cx: &mut App) {
    cx.open_url(&format!("{}/tag/{tag}", feed::RELEASES));
}

/// A test's updater: `installed` and `phase` as given, and no worker for a check.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn install_for_test(installed: Installed, phase: Phase, cx: &mut App) {
    cx.set_global(Updater {
        installed,
        phase,
        staged: None,
        manual: false,
        found: None,
        running: false,
        checked_ms: None,
        held: true,
        _schedule: None,
    });
}

/// A test's way to move the updater to `phase` (and, for an up-to-date answer, the time it looked).
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn set_phase_for_test(phase: Phase, checked_ms: Option<u64>, cx: &mut App) {
    let u = cx.global_mut::<Updater>();
    u.checked_ms = checked_ms;
    u.running = matches!(phase, Phase::Checking | Phase::Downloading);
    set_phase(phase, cx);
}

/// A test's check ends with nothing newer.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn end_check_for_test(cx: &mut App) {
    on_event(Event::UpToDate, cx);
}

/// Whether the check in progress is one the person is told the end of in a notification.
#[cfg(feature = "test-hooks")]
#[doc(hidden)]
pub fn check_is_manual_for_test(cx: &App) -> bool {
    cx.global::<Updater>().manual
}

fn set_phase(phase: Phase, cx: &mut App) {
    let failed = matches!(phase, Phase::Failed { .. });
    cx.global_mut::<Updater>().phase = phase;
    crate::native::tray::set_update_failed(failed, cx);
    NativeShell::refresh_tray(cx);
}

fn notify(title: &str, body: &str, cx: &mut App) {
    cx.show_system_notification(SystemNotification {
        tag: SharedString::new_static("dilla-update"),
        title: SharedString::from(title.to_owned()),
        body: SharedString::from(body.to_owned()),
        actions: Vec::new(),
    });
}

/// Starts a check (and, for a copy that replaces itself, the download) unless one is running. `manual`: the person
/// asked ("Check for updates"), so the result is told.
pub fn start_check(manual: bool, cx: &mut App) {
    let Some(u) = cx.try_global::<Updater>() else {
        return;
    };
    if u.running || !checks_feed(&u.installed) || NativeShell::is_quitting(cx) {
        return;
    }
    let installed = u.installed.clone();
    let staged_version = u.staged.as_ref().map(|(_, s)| s.version.clone());
    let previous = u.phase.clone();
    let u = cx.global_mut::<Updater>();
    u.manual = manual;
    u.running = true;
    // A ready update stays offered while the next check runs.
    if !matches!(previous, Phase::Ready { .. }) {
        set_phase(Phase::Checking, cx);
    }
    if cx.global::<Updater>().held {
        return;
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<Event>();
    let spawned = std::thread::Builder::new()
        .name("dilla-updater".into())
        .spawn(move || work(installed, staged_version, tx));
    if spawned.is_err() {
        cx.global_mut::<Updater>().running = false;
        set_phase(
            Phase::Failed {
                message: "desktop.update.error.install",
            },
            cx,
        );
        return;
    }
    cx.spawn(async move |cx| {
        while let Some(event) = rx.recv().await {
            cx.update(|cx| on_event(event, cx));
        }
    })
    .detach();
}

/// The worker thread: check, then (a copy that replaces itself, a version not staged yet) download and prepare.
fn work(installed: Installed, staged: Option<Version>, tx: mpsc::UnboundedSender<Event>) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _ = tx.send(Event::Failed(Error::Io(e)));
            return;
        }
    };
    let last = rt.block_on(async {
        let update = match check(Timestamp::now()).await {
            Err(e) => return Event::Failed(e),
            Ok(None) => return Event::UpToDate,
            Ok(Some(update)) => update,
        };
        let _ = tx.send(Event::Found(update.clone()));
        let Installed::SelfUpdating { staging } = installed else {
            return Event::UpToDate;
        };
        if staged.as_ref() == Some(&update.version) {
            return Event::UpToDate;
        }
        match download_into(&update, &staging).await {
            Ok(path) => match platform::prepare(&path) {
                Ok(prepared) => Event::Staged(prepared, update),
                Err(e) => {
                    remove_staging(&path);
                    Event::Failed(e)
                }
            },
            Err(e) => Event::Failed(e),
        }
    });
    // `UpToDate` after `Found` only ends the run; the UI keeps what `Found` set.
    let _ = tx.send(last);
}

/// The staging directory of a staged path (the asset's or the unpacked bundle's), found by its name.
fn remove_staging(path: &Path) {
    if let Some(dir) = path.ancestors().find(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(STAGING_PREFIX))
    }) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn on_event(event: Event, cx: &mut App) {
    if !matches!(event, Event::Found(_)) {
        // Every other event ends the run.
        cx.global_mut::<Updater>().running = false;
    }
    let u = cx.global::<Updater>();
    let manual = u.manual;
    let installed = u.installed.clone();
    let phase = u.phase.clone();
    let staged_version = u.staged.as_ref().map(|(_, s)| s.version.clone());
    match event {
        Event::Found(update) => {
            let version = update.version.to_string();
            cx.global_mut::<Updater>().found = Some((version.clone(), update.tag.clone()));
            match installed {
                Installed::SelfUpdating { .. } => {
                    if staged_version.as_ref() != Some(&update.version) {
                        set_phase(Phase::Downloading, cx);
                    }
                }
                Installed::PackageManager | Installed::Manual => set_phase(
                    Phase::Available {
                        version,
                        tag: update.tag,
                        package_manager: installed == Installed::PackageManager,
                    },
                    cx,
                ),
                // Never checks (`start_check`): nothing to announce.
                Installed::Store | Installed::MovedToStore => {}
            }
        }
        Event::Staged(path, update) => {
            let version = update.version.to_string();
            if let Some((old, _)) = cx.global_mut::<Updater>().staged.replace((path, update)) {
                remove_staging(&old);
            }
            set_phase(Phase::Ready { version }, cx);
        }
        Event::UpToDate => match phase {
            Phase::Checking => {
                cx.global_mut::<Updater>().checked_ms = Some(now_ms());
                set_phase(Phase::Idle, cx);
                if manual {
                    // Nothing newer, but a server refuses this version: it is not up to date.
                    let refused = crate::screens::diagnostics::banner::refused(cx);
                    let title = match refused {
                        true => "update.requiredUnavailable",
                        false => "desktop.update.upToDate",
                    };
                    notify(t(title), "", cx);
                }
            }
            // A staged update (or an available one) stays offered.
            _ => NativeShell::refresh_tray(cx),
        },
        Event::Failed(e) => {
            log::warn!("dilla-desktop: the update check failed ({})", e.code());
            if let (Error::NotWritable(_), Phase::Downloading) = (&e, &phase) {
                // This copy sits where this user cannot write: offer the release page instead.
                if let Some((version, tag)) = cx.global::<Updater>().found.clone() {
                    set_phase(
                        Phase::Available {
                            version,
                            tag,
                            package_manager: false,
                        },
                        cx,
                    );
                    return;
                }
            }
            if let Some(version) = staged_version {
                // A failed later check leaves the staged update offered.
                set_phase(
                    Phase::Ready {
                        version: version.to_string(),
                    },
                    cx,
                );
            } else {
                set_phase(
                    Phase::Failed {
                        message: e.message_key(),
                    },
                    cx,
                );
            }
            if manual {
                notify(t("desktop.update.failedTitle"), t(e.message_key()), cx);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(phase: &Phase) -> Vec<(String, bool)> {
        labels_for(phase, &Installed::Manual)
    }

    fn labels_for(phase: &Phase, installed: &Installed) -> Vec<(String, bool)> {
        rows(phase, installed)
            .into_iter()
            .map(|r| match r {
                TrayItem::Action { label, enabled, .. } => (label.to_string(), enabled),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    /// The app goes only when the new one was started.
    #[gpui::test]
    fn the_app_stays_when_it_cannot_be_started_again(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let refused = Err(std::io::ErrorKind::NotFound.into());
            assert!(quit_for(refused, cx).is_err());
            assert!(!NativeShell::is_quitting(cx));
            assert!(quit_for(Ok(()), cx).is_ok());
            assert!(NativeShell::is_quitting(cx));
        });
    }

    #[test]
    fn the_tray_rows_follow_beta5() {
        assert_eq!(labels(&Phase::Idle), [("Check for updates".into(), true)]);
        assert_eq!(
            labels(&Phase::Checking),
            [("Checking for updates…".into(), false)]
        );
        assert_eq!(
            labels(&Phase::Downloading),
            [("Check for updates".into(), false)]
        );
        assert_eq!(
            labels(&Phase::Failed {
                message: "desktop.update.error.network"
            }),
            [("Update failed — retry".into(), true)]
        );
        assert_eq!(
            labels(&Phase::Available {
                version: "0.2.0-alpha.2".into(),
                tag: "desktop-gpui-v0.2.0-alpha.2".into(),
                package_manager: true
            }),
            [
                ("Check for updates".into(), true),
                (
                    "Dilla 0.2.0-alpha.2 is available. Update using your package manager.".into(),
                    false
                ),
                ("Update using your package manager".into(), true),
            ]
        );
        assert_eq!(
            labels(&Phase::Ready {
                version: "0.2.0-alpha.2".into()
            }),
            [
                ("Check for updates".into(), true),
                ("Restart to update".into(), true)
            ]
        );
    }

    fn every_installed() -> [Installed; 5] {
        [
            Installed::SelfUpdating {
                staging: PathBuf::from("/tmp/staging"),
            },
            Installed::PackageManager,
            Installed::Store,
            Installed::MovedToStore,
            Installed::Manual,
        ]
    }

    /// Windows Store plan Task 3: the Store updates a packaged copy, and a copy moved to the Store no longer updates, so
    /// neither reads the feed or announces a version.
    #[test]
    fn store_copies_never_check_the_feed() {
        for installed in every_installed() {
            let store = matches!(installed, Installed::Store | Installed::MovedToStore);
            assert_eq!(checks_feed(&installed), !store, "{installed:?}");
        }
    }

    /// A Store copy and a moved copy show exactly one update row, whatever the phase, and never "Check for updates".
    #[test]
    fn moved_copy_rows() {
        let phases = [
            Phase::Idle,
            Phase::Checking,
            Phase::Downloading,
            Phase::Failed {
                message: "desktop.update.error.network",
            },
            Phase::Available {
                version: "0.2.0-alpha.2".into(),
                tag: "desktop-gpui-v0.2.0-alpha.2".into(),
                package_manager: false,
            },
            Phase::Ready {
                version: "0.2.0-alpha.2".into(),
            },
        ];
        for phase in &phases {
            assert_eq!(
                labels_for(phase, &Installed::MovedToStore),
                [("Get Dilla from the Microsoft Store".into(), true)],
                "{phase:?}"
            );
            assert_eq!(
                labels_for(phase, &Installed::Store),
                [(
                    "Updates come from the Microsoft Store".into(),
                    crate::native::packaging::identity().listed
                )],
                "{phase:?}"
            );
        }
        assert_eq!(
            t("desktop.update.moved.row"),
            "Get Dilla from the Microsoft Store"
        );
        assert_eq!(
            t("desktop.update.store"),
            "Updates come from the Microsoft Store"
        );
        // The other three keep "Check for updates".
        for installed in every_installed().into_iter().filter(checks_feed) {
            assert_eq!(
                labels_for(&Phase::Idle, &installed),
                [("Check for updates".into(), true)],
                "{installed:?}"
            );
        }
    }

    /// The spec's gate: a Store copy's row points to the Store page only once the listing is public. Not listed, it is
    /// a disabled label whose run opens nothing; listed, it is enabled and opens the Store page.
    #[gpui::test]
    fn the_store_row_links_only_when_listed(cx: &mut gpui::TestAppContext) {
        for listed in [false, true] {
            let TrayItem::Action {
                label,
                enabled,
                run,
            } = store_row(listed)
            else {
                panic!("an action row");
            };
            assert_eq!(label.as_ref(), "Updates come from the Microsoft Store");
            assert_eq!(enabled, listed);
            cx.update(|cx| run(cx));
            let expected = listed.then(|| crate::native::packaging::identity().store_page());
            assert_eq!(cx.opened_url(), expected, "listed {listed}");
        }
    }

    /// The staging left by an earlier run is swept for a self-updating copy and for a copy moved to the Store (the
    /// bridge installer was staged under the temporary directory), and nowhere else.
    #[test]
    fn leftover_staging_is_swept_for_self_updating_and_moved_copies() {
        let temp = Path::new("/tmp/t");
        let staging = PathBuf::from("/tmp/staging");
        assert_eq!(
            leftover_staging(
                &Installed::SelfUpdating {
                    staging: staging.clone()
                },
                temp
            ),
            Some(staging)
        );
        assert_eq!(
            leftover_staging(&Installed::MovedToStore, temp),
            Some(temp.to_owned())
        );
        for installed in [
            Installed::PackageManager,
            Installed::Store,
            Installed::Manual,
        ] {
            assert_eq!(leftover_staging(&installed, temp), None, "{installed:?}");
        }
    }

    /// The moved notice: its title and body, and the tag the notification handler routes to the Store page.
    #[test]
    fn the_moved_notice_names_the_store() {
        let notice = moved_notice();
        assert_eq!(notice.tag.as_ref(), MOVED_TAG);
        assert_eq!(
            notice.title.as_ref(),
            "Dilla for Windows moved to the Microsoft Store"
        );
        assert_eq!(
            notice.body.as_ref(),
            "This copy no longer updates. Get Dilla from the Microsoft Store to keep getting updates. The Store app \
             signs in as a new device."
        );
        assert!(notice.actions.is_empty());
        assert!(is_moved_notice(MOVED_TAG));
        assert!(!is_moved_notice("dilla-update"));
    }

    #[test]
    fn every_error_has_a_message() {
        for e in [
            Error::Network("x".into()),
            Error::Feed(FeedError::Signature),
            Error::Download(DownloadError::Hash),
            Error::Apply("x".into()),
        ] {
            assert!(crate::strings::try_t(e.message_key()).is_some(), "{e}");
        }
    }

    #[test]
    fn the_running_version_is_the_crate_version() {
        assert_eq!(current_version().to_string(), env!("CARGO_PKG_VERSION"));
        assert!(
            FEED_URL.starts_with("https://") && FEED_URL.ends_with("/desktop/desktop-alpha.json")
        );
    }

    #[test]
    fn staged_files_are_rechecked_and_left_over_staging_is_swept() {
        use sha2::{Digest as _, Sha512};
        let parent = crate::native::links::tests::temp_root("updater-staging");
        let dir = staging_dir(&parent).unwrap();
        let path = dir.join("dilla-0.2.0-alpha.2-linux-x64.AppImage");
        std::fs::write(&path, b"hello").unwrap();
        let update = Update {
            version: Version::parse("0.2.0-alpha.2").unwrap(),
            tag: "desktop-gpui-v0.2.0-alpha.2".into(),
            asset: feed::Asset {
                name: "dilla-0.2.0-alpha.2-linux-x64.AppImage".into(),
                size: 5,
                sha512: Sha512::digest(b"hello").into(),
            },
        };
        recheck(&path, &update).unwrap();
        std::fs::write(&path, b"jello").unwrap();
        assert!(matches!(
            recheck(&path, &update),
            Err(Error::Download(DownloadError::Hash))
        ));
        std::fs::write(&path, b"hello!").unwrap();
        assert!(matches!(
            recheck(&path, &update),
            Err(Error::Download(DownloadError::Size))
        ));
        let other = parent.join("keep-me");
        std::fs::create_dir(&other).unwrap();
        sweep(&parent);
        assert!(!dir.exists());
        assert!(other.exists());
    }
}
