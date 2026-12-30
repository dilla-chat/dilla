//! One window and one `Client` per instance in one process (Task 27), and the manager window that lists them.
//!
//! The [`Registry`] (an app global) holds, per instance with a window or a running client, the hold on it
//! ([`InstanceGuard`]: a second window or another process cannot open it, and a removal refuses it), its window and
//! its client. Closing a window drops only the window: the client, and the hold, stay until the instance is removed
//! or the app quits, as the Electron shell keeps a closed window's client alive for background work
//! (the former Electron shell, tag desktop-v0.1.0-beta.5, `packages/desktop/test/electron/shell.spec.ts`, "closing a window keeps the client alive"). Opening the instance
//! again shows a new window on the running client.

use std::any::Any;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use dilla_client::features::drafts::Drafts;
use dilla_client::instances::{InstanceError, InstanceGuard, Instances, missing_folder, real_root};
use dilla_client::keychain::QuietKeychain;
use dilla_client::seams::{InstanceConfig, InstanceId, Keychain};
use dilla_client::store::StoreError;
use dilla_client::{Client, ClientError, StoreProbe};
use gpui::{
    App, AppContext as _, Bounds, Global, TitlebarOptions, WindowBounds, WindowHandle, WindowId,
    WindowOptions, px, size,
};

use crate::native::NativeShell;
use crate::screens::instances::copy;
use crate::screens::instances::model::Manager;
use crate::screens::instances::{ManagerEvent, ManagerView};
use crate::screens::overlay::controller::OverlayController;
use crate::{AppView, Launch};

/// The manager window's size, logical px (`showManager`: 720x760).
pub const MANAGER_SIZE: (f32, f32) = (720.0, 760.0);
/// The manager window's smallest width (`minWidth: 480`).
pub const MANAGER_MIN_WIDTH: f32 = 480.0;

/// Why an instance's window did not open.
#[derive(Debug)]
pub enum OpenError {
    /// It is open in another process, or its list or lock could not be read.
    Instance(InstanceError),
    /// The platform refused the window.
    Window(String),
    /// The data folder is back: no window opens here, the app starts again.
    StartsAgain,
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Instance(e) => e.fmt(f),
            Self::Window(e) => f.write_str(e),
            Self::StartsAgain => f.write_str("the app starts again"),
        }
    }
}

impl std::error::Error for OpenError {}

/// `launch` as a window opens on it. When its data folder was not there at the start and is now, the app starts again
/// ([`OpenError::StartsAgain`]): the lock, the instances and the keys are the folder's. If it cannot be started again, the
/// window opens on the folder as it is now.
fn with_folder(cx: &mut App, launch: &Launch) -> Result<Launch, OpenError> {
    let mut launch = launch.clone();
    if launch.folder_missing
        && let Some(root) = launch.root.take_if(|r| missing_folder(r).is_none())
    {
        // With an instance running, an earlier try failed, and it is not ended for another one.
        if Registry::of(cx).live.is_empty() && (launch.start_again)(cx).is_ok() {
            return Err(OpenError::StartsAgain);
        }
        launch.root = Some(real_root(root));
        launch.folder_missing = false;
    }
    Ok(launch)
}

struct Live {
    /// The instance's hold, kept while its window or its client exists.
    guard: InstanceGuard,
    window: Option<WindowHandle<AppView>>,
    client: Option<Rc<Client>>,
    /// Set while a window's `Client::start` runs; a window opened meanwhile waits for it instead of starting a second
    /// client. Only a `Weak`: the token is owned by the window's start task, so it dies when the start ends or the
    /// window closes mid-start (this never keeps a start alive by itself).
    starting: Option<Weak<()>>,
}

/// A released instance whose client has not stopped yet: its hold stays until `alive` is gone, so a removal or another
/// window never meets the old client's open store.
struct Retired {
    id: InstanceId,
    _guard: InstanceGuard,
    alive: Weak<dyn Any>,
}

/// The windows and clients of this process.
#[derive(Default)]
pub struct Registry {
    manager: Option<WindowHandle<ManagerView>>,
    live: HashMap<u8, Live>,
    retired: Vec<Retired>,
    closing_hook: bool,
}

impl Global for Registry {}

/// What a closed window was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Closed {
    Manager,
    Instance(InstanceId),
    Other,
}

impl Registry {
    fn of(cx: &mut App) -> &mut Self {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        cx.global_mut::<Self>()
    }

    /// Forgets the window `id` and says what it was. Its client stays.
    fn closed(&mut self, id: WindowId) -> Closed {
        if self.manager.is_some_and(|m| m.window_id() == id) {
            self.manager = None;
            return Closed::Manager;
        }
        for (n, live) in &mut self.live {
            if live.window.is_some_and(|w| w.window_id() == id) {
                live.window = None;
                return Closed::Instance(InstanceId(*n));
            }
        }
        Closed::Other
    }
}

/// The instances with a running client in this process.
pub fn running_instances(cx: &App) -> Vec<InstanceId> {
    cx.try_global::<Registry>().map_or_else(Vec::new, |r| {
        let mut ids: Vec<u8> = r
            .live
            .iter()
            .filter(|(_, l)| l.client.is_some())
            .map(|(n, _)| *n)
            .collect();
        ids.sort_unstable();
        ids.into_iter().map(InstanceId).collect()
    })
}

/// The client already running for `id`: a window opened again on an instance shows it, never starts a second one.
pub fn running_client(cx: &App, id: InstanceId) -> Option<Rc<Client>> {
    cx.try_global::<Registry>()
        .and_then(|r| r.live.get(&id.0))
        .and_then(|l| l.client.clone())
}

/// The app quits, asked or not, also when the system ends it: what is typed is kept, the calls are left and the clients
/// stop. All of it waits [`crate::screens::voice::QUIT_WAIT`] at most.
pub fn on_quit(cx: &mut App) {
    keep_drafts(cx);
    let _ = crate::screens::voice::on_quit(cx);
    for id in running_instances(cx) {
        if let Some(client) = running_client(cx, id) {
            client.halt();
        }
    }
}

/// The app is about to quit and every client is let go next: their stores have what is typed in the windows until now.
/// The calls are left first, and their leaves go on beside the wait for the stores.
pub fn keep_drafts(cx: &mut App) {
    let by = crate::screens::voice::begin_quit(cx);
    for window in cx.windows() {
        crate::screens::composer::keep_typed(window.window_id(), cx);
    }
    if !Drafts::flush_last(&all_drafts(cx), by) {
        log::warn!("dilla-desktop: unsent text could not be kept before the quit");
    }
}

/// The app may be about to quit: every client's store gets what it does not have yet, with one wait for all.
pub fn write_drafts(cx: &App) {
    Drafts::flush_all(&all_drafts(cx));
}

fn all_drafts(cx: &App) -> Vec<Drafts> {
    let clients = running_instances(cx).into_iter();
    clients
        .filter_map(|id| Some(running_client(cx, id)?.drafts()))
        .collect()
}

/// Re-review C: the instances whose store a Sign out still has to wipe (a holder kept the old client), and how often
/// each instance was started, so a wipe that waited never deletes a session started after it. Pending wipes are
/// counted (final review M6): two wipes of one instance keep it pending until both ended.
#[derive(Default)]
struct Wipes {
    pending: HashMap<InstanceId, u32>,
    starts: HashMap<InstanceId, u64>,
}

impl Global for Wipes {}

/// A wipe of `id` (a Sign out's or a Forget's) waits for the old client: a start of `id` is refused until
/// [`wipe_end`]. Answers the instance's start count now, for [`wipe_may_delete`].
pub fn wipe_begin(cx: &mut App, id: InstanceId) -> u64 {
    let w = cx.default_global::<Wipes>();
    *w.pending.entry(id).or_insert(0) += 1;
    w.starts.get(&id).copied().unwrap_or(0)
}

/// One pending wipe of `id` ended (done, or skipped).
pub fn wipe_end(cx: &mut App, id: InstanceId) {
    let w = cx.default_global::<Wipes>();
    if let Some(n) = w.pending.get_mut(&id) {
        *n = n.saturating_sub(1);
        if *n == 0 {
            w.pending.remove(&id);
        }
    }
}

/// A wipe of `id` is still pending: a start of it waits.
pub fn wipe_pending(cx: &App, id: InstanceId) -> bool {
    cx.try_global::<Wipes>()
        .is_some_and(|w| w.pending.contains_key(&id))
}

/// A client of `id` is starting (any window): a wipe that began before it may no longer delete anything.
pub fn note_start(cx: &mut App, id: InstanceId) {
    *cx.default_global::<Wipes>().starts.entry(id).or_insert(0) += 1;
}

/// Whether the wipe of `id` that began at start count `generation` may still delete the store: no client of `id` runs
/// or starts in this process and none started since (defence in depth behind the refused sign-in).
pub fn wipe_may_delete(cx: &App, id: InstanceId, generation: u64) -> bool {
    let starts = cx
        .try_global::<Wipes>()
        .and_then(|w| w.starts.get(&id).copied())
        .unwrap_or(0);
    running_client(cx, id).is_none() && !is_starting(cx, id) && starts == generation
}

/// The stores of clients that ended while they ran (`AppView::client_ended`): each is still open until the last job of its
/// client let go of it. On the App, since the window may close and another one open meanwhile.
#[derive(Default)]
struct Closing(HashMap<InstanceId, StoreProbe>);

impl Global for Closing {}

/// The client of `id` ended and was let go: nothing may open or delete its store before `probe` says it is closed.
pub fn store_closing(cx: &mut App, id: InstanceId, probe: StoreProbe) {
    cx.default_global::<Closing>().0.insert(id, probe);
}

/// The store of `id`'s ended client, while it is still open.
pub fn open_store_of(cx: &App, id: InstanceId) -> Option<StoreProbe> {
    cx.try_global::<Closing>()
        .and_then(|c| c.0.get(&id))
        .filter(|probe| !probe.is_closed())
        .cloned()
}

/// Hands the registry the client a window (or a hidden start, [`start_headless`]) started for `id`, so closing the
/// window does not stop it. Its rings are observed, and its messages notify, from here on, window or not (GPUI gaps
/// Task 3: `screens::ring::effects::watch_instance`; Task 3b: `native::notifier::start_engine`).
pub fn keep_client(cx: &mut App, id: InstanceId, client: Rc<Client>) {
    let Some(live) = Registry::of(cx).live.get_mut(&id.0) else {
        return;
    };
    let key = Rc::as_ptr(&client) as usize;
    let state = client.state();
    let windowless = live.window.is_none();
    live.client = Some(client.clone());
    live.starting = None;
    // Before any call reads the saved devices: a raw-ALSA choice from an older build resets now, not when Settings
    // opens. One way only: the sound server may not be up yet at login, and an ALSA list resets nothing
    // (`migrate_devices`).
    let voice = client.voice_prefs();
    // The saved app sounds volume, before the first cue or ring plays.
    crate::screens::voice_settings::sounds::set_app_volume(voice.load().app_sounds_volume as u8);
    drop(crate::screens::voice_settings::devices::check_saved(
        crate::screens::voice_settings::audio_host(),
        move |devices| voice.migrate_devices(&devices),
    ));
    let prefs: Rc<dyn dilla_client::features::notify::SettingsSource> = Rc::new(client.prefs());
    crate::screens::ring::effects::watch_instance(id, key, state, prefs, cx);
    // A window's client starts its engine on the window's first frame (`notifier::attach`), already knowing the
    // window's focus: started here, unfocused, a message could notify before that frame although the window is focused.
    // A window closed before such a frame starts it then (`install_close_hook`).
    if windowless {
        crate::native::notifier::start_engine(id, &client, cx);
    }
}

/// A hidden start (`--hidden`, the autostart at login) opens no window: this connects every listed instance instead
/// ([`start_headless`] with what `main.rs` handed the shell), so rings and messages notify from the tray, as beta.5's
/// hidden window did.
pub fn start_headless_clients(cx: &mut App) {
    if let Some(host) = NativeShell::host(cx) {
        start_headless(cx, &host.launch);
    }
}

/// Starts the client of every instance listed under `launch`'s data root, with no window, as a window's start does
/// (one client per instance: a window opened meanwhile waits for it, one opened later shows it). The database key is
/// read without asking the person ([`QuietKeychain`]): an instance whose key the keychain would have to ask for (a
/// locked keyring, no Secret Service) is skipped with a log line and starts when its window opens, as before. An
/// instance the start could not reach (the network may come up after the login) is tried again, every
/// [`HEADLESS_RETRY`] doubling to [`HEADLESS_RETRY_MAX`], until it starts or a window takes it over.
pub fn start_headless(cx: &mut App, launch: &Launch) {
    let Some(root) = launch.root.clone() else {
        return;
    };
    let listed = Instances::load(&root)
        .map(|list| list.list().to_vec())
        .unwrap_or_default();
    for cfg in listed {
        let launch = launch.clone();
        cx.spawn(async move |cx| {
            let mut wait = HEADLESS_RETRY;
            loop {
                let Some((rx, token)) = cx.update(|cx| begin_headless(cx, &launch, &cfg)) else {
                    return;
                };
                let result = rx
                    .await
                    .unwrap_or_else(|_| Err(ClientError::Runtime("the start thread ended".into())));
                if !cx.update(|cx| end_headless(cx, &cfg, result, token)) {
                    return;
                }
                cx.background_executor().timer(wait).await;
                wait = (wait * 2).min(HEADLESS_RETRY_MAX);
            }
        })
        .detach();
    }
}

/// The outcome of a `Client::start` on its thread.
type StartResult = tokio::sync::oneshot::Receiver<Result<Client, ClientError>>;

/// The first wait before a hidden start tries an unreachable instance again, and the longest.
pub const HEADLESS_RETRY: std::time::Duration = std::time::Duration::from_secs(5);
pub const HEADLESS_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(60);

/// Holds instance `cfg` and starts its client on a thread of its own, with the keychain that never asks. `None` when
/// there is nothing to start: the app quits, a window (or a client) has the instance, a wipe of it waits, it left the
/// list, or another process holds it. Answers the start's outcome and its token (see [`Live::starting`]).
fn begin_headless(
    cx: &mut App,
    launch: &Launch,
    cfg: &InstanceConfig,
) -> Option<(StartResult, Rc<()>)> {
    let id = cfg.id;
    if NativeShell::is_quitting(cx)
        || Registry::of(cx).live.contains_key(&id.0)
        || wipe_pending(cx, id)
    {
        return None;
    }
    let root = launch.root.as_deref()?;
    let guard = match Instances::load(root) {
        // Still listed as it was (a retry comes after a while).
        Ok(list)
            if list
                .get(id)
                .is_some_and(|now| now.server == cfg.server && now.data_dir == cfg.data_dir) =>
        {
            list.hold(id)
        }
        Ok(_) => return None,
        Err(e) => Err(InstanceError::from(e)),
    };
    let guard = match guard {
        Ok(guard) => guard,
        Err(_) => {
            log::info!("dilla-desktop: an instance was not started in the background");
            return None;
        }
    };
    Registry::of(cx).live.insert(
        id.0,
        Live {
            guard,
            window: None,
            client: None,
            starting: None,
        },
    );
    let Starting::Go(Some(token)) = mark_starting(cx, id) else {
        Registry::of(cx).live.remove(&id.0);
        return None;
    };
    note_start(cx, id);
    crate::screens::attachments::ui::instance_opened(&cfg.data_dir, cx);
    let keychain: Arc<dyn Keychain> = Arc::new(QuietKeychain::new(launch.keychain.clone()));
    let start = cfg.clone();
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("dilla-client-start".into())
        .spawn(move || {
            let _ = tx.send(Client::start(start, keychain));
        })
        .expect("a thread starts");
    Some((rx, token))
}

/// A hidden start of `cfg` ended: its client goes to the registry ([`keep_client`]), or the instance lets go of its
/// hold. Answers whether to try again (the instance could not be reached, and nothing else has it now).
fn end_headless(
    cx: &mut App,
    cfg: &InstanceConfig,
    result: Result<Client, ClientError>,
    token: Rc<()>,
) -> bool {
    let id = cfg.id;
    let again = match result {
        Ok(client) => {
            let client = Rc::new(client);
            if Registry::of(cx).live.contains_key(&id.0) {
                keep_client(cx, id, client.clone());
                // What a window's start does with its client besides: the Diagnostics node, and the DM area, which
                // the ring gate needs to know a DM's members (the shell starts it, `ShellView::new`).
                if let Some(host) = cfg.server.host_str() {
                    client.diagnostics().set_instance_name(host);
                }
                client.dms().start();
                log::info!("dilla-desktop: an instance connected in the background");
            } else {
                // Released meanwhile (a removal): the client stops here, before the hold goes with the token.
                client.halt();
                drop(client);
            }
            false
        }
        Err(e) => {
            log::info!(
                "dilla-desktop: an instance was not started in the background ({})",
                e.code()
            );
            finish_starting(cx, id);
            // Nothing of the instance is open: its hold goes. A window opened meanwhile keeps it, and starts its own
            // client now that this start ended (`ShellApp::start_client` waits for it).
            let registry = Registry::of(cx);
            if registry
                .live
                .get(&id.0)
                .is_some_and(|l| l.window.is_none() && l.client.is_none())
            {
                registry.live.remove(&id.0);
            }
            matches!(e, ClientError::Network(_)) && !registry.live.contains_key(&id.0)
        }
    };
    drop(token);
    again
}

/// Lets go of the client the registry keeps for `id` (Task 26's Forget closes its store): the window and the hold stay.
pub fn drop_client(cx: &mut App, id: InstanceId) {
    if let Some(live) = Registry::of(cx).live.get_mut(&id.0) {
        live.client = None;
    }
}

/// The instance's window is now `window`: the compact start window handed its client to a workspace window (Task 8's
/// window shapes) and closes, so the registry follows the new one.
pub fn moved_window(cx: &mut App, id: InstanceId, window: WindowHandle<AppView>) {
    if let Some(live) = Registry::of(cx).live.get_mut(&id.0) {
        let from = live.window.replace(window).map(|w| w.window_id());
        NativeShell::window_moved(from, window.window_id(), id, cx);
    }
}

/// What [`mark_starting`] found.
pub enum Starting {
    /// This window may start the client. The token (when the instance is registered) is kept alive until the start ends.
    Go(Option<Rc<()>>),
    /// Another window's start of the instance is running.
    Busy,
}

/// Marks a `Client::start` for `id` as running.
pub fn mark_starting(cx: &mut App, id: InstanceId) -> Starting {
    let Some(live) = Registry::of(cx).live.get_mut(&id.0) else {
        return Starting::Go(None);
    };
    if live.starting.as_ref().is_some_and(|w| w.strong_count() > 0) {
        return Starting::Busy;
    }
    let token = Rc::new(());
    live.starting = Some(Rc::downgrade(&token));
    Starting::Go(Some(token))
}

/// Whether a window's `Client::start` for `id` is running.
pub fn is_starting(cx: &App, id: InstanceId) -> bool {
    cx.try_global::<Registry>()
        .and_then(|r| r.live.get(&id.0))
        .is_some_and(|l| l.starting.as_ref().is_some_and(|w| w.strong_count() > 0))
}

/// Ends a failed start for `id`.
pub fn finish_starting(cx: &mut App, id: InstanceId) {
    if let Some(live) = Registry::of(cx).live.get_mut(&id.0) {
        live.starting = None;
    }
}

/// Whether this process holds instance `id` (a window or client of it exists, or its client is still stopping).
pub fn held_here(cx: &App, id: InstanceId) -> bool {
    cx.try_global::<Registry>()
        .is_some_and(|r| r.live.contains_key(&id.0) || r.retired.iter().any(|t| t.id == id))
}

/// Whether instance `id` has let go of everything: no window or client, and a released client has really stopped.
/// The hold of a released instance is dropped here, once its client is gone.
pub fn stopped(cx: &mut App, id: InstanceId) -> bool {
    let registry = Registry::of(cx);
    registry.retired.retain(|t| t.alive.upgrade().is_some());
    !registry.live.contains_key(&id.0)
        && !registry.retired.iter().any(|t| t.id == id)
        && open_store_of(cx, id).is_none()
}

/// Keeps `guard` (the hold of `id`) until `alive` is dropped: [`release_instance`] hands over the client it stops, and
/// tests hand over a stand-in.
pub fn retire_hold(cx: &mut App, id: InstanceId, guard: InstanceGuard, alive: Weak<dyn Any>) {
    Registry::of(cx).retired.push(Retired {
        id,
        _guard: guard,
        alive,
    });
    // Let go of the hold as soon as the client has stopped, whether or not a removal is waiting for it.
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(RETIRE_POLL).await;
            let pending = cx.update(|cx| {
                let registry = Registry::of(cx);
                registry.retired.retain(|t| t.alive.upgrade().is_some());
                registry.retired.iter().any(|t| t.id == id)
            });
            if !pending {
                break;
            }
        }
    })
    .detach();
}

/// How often a released instance's hold is checked for release.
const RETIRE_POLL: std::time::Duration = std::time::Duration::from_millis(250);

/// Called when a window has closed and none is left: opens the manager when a client still runs (so the app does not
/// vanish with work in the background and nothing to bring it back), else quits. Wire it from `main`'s
/// `on_window_closed`.
pub fn after_window_closed(cx: &mut App, launch: &Launch, allow_loopback: bool) {
    if !OverlayController::app_windows_empty(cx) || NativeShell::stays_in_background(cx) {
        return;
    }
    if running_instances(cx).is_empty() || open_manager(cx, launch, allow_loopback).is_err() {
        // Nothing runs: a plain quit, as before the shell (no client to release, and an instance window still
        // starting keeps its hold until its start ends).
        cx.quit();
    }
}

/// Records which window closed and says what it was.
fn note_closed(cx: &mut App, id: WindowId) -> Closed {
    Registry::of(cx).closed(id)
}

/// Opens the manager window, or brings the open one forward. Its "Open" requests open instance windows.
pub fn open_manager(
    cx: &mut App,
    launch: &Launch,
    allow_loopback: bool,
) -> Result<WindowHandle<ManagerView>, OpenError> {
    crate::install(cx);
    let launch = with_folder(cx, launch)?;
    install_close_hook(cx, launch.clone(), allow_loopback);
    if let Some(open) = Registry::of(cx).manager {
        if open
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return Ok(open);
        }
        Registry::of(cx).manager = None;
    }
    let model = match &launch.root {
        Some(root) => Manager::load(root, launch.keychain.clone(), allow_loopback),
        None => Err(StoreError::NoDataDir),
    };
    let bounds = Bounds::centered(None, size(px(MANAGER_SIZE.0), px(MANAGER_SIZE.1)), cx);
    let handle = cx
        .open_window(manager_options(bounds), move |window, cx| {
            window.set_window_title(copy::WINDOW_TITLE);
            let host = crate::screens::instances::view::Host {
                release: Rc::new(release_instance_in),
                held_here: Rc::new(|id, cx| held_here(cx, id)),
                stopped: Rc::new(|id, cx| stopped(cx, id)),
            };
            let unread = model.is_err();
            let view = cx.new(|cx| ManagerView::new(model, host, window, cx));
            if let Some(root) = launch.root.clone().filter(|_| unread) {
                let again = Rc::new(launch.start_again);
                view.update(cx, |v, cx| v.look_for_folder(root, again, window, cx));
            }
            let weak = view.downgrade();
            cx.subscribe(&view, move |_, event: &ManagerEvent, cx| {
                let ManagerEvent::Open { instance, invite } = event;
                if let Err(e) = open_from_manager(
                    cx,
                    &launch,
                    instance.clone(),
                    invite.clone(),
                    allow_loopback,
                ) {
                    let message = match &e {
                        OpenError::Instance(InstanceError::InUse) => {
                            crate::screens::instances::copy::ERROR_IN_USE.to_owned()
                        }
                        _ => crate::screens::instances::copy::ERROR_STORE.to_owned(),
                    };
                    weak.update(cx, |view, cx| view.show_error(message, cx))
                        .ok();
                }
            })
            .detach();
            view
        })
        .map_err(|e| OpenError::Window(e.to_string()))?;
    Registry::of(cx).manager = Some(handle);
    NativeShell::window_opened(handle.window_id(), None, cx);
    Ok(handle)
}

/// The manager's "Open": opens instance `cfg`'s window ([`open_instance`]) and, once it is open, closes the manager, as
/// beta.5's `dilla:manager` "connect" did (main.ts:522-526, "One window: the instance replaces the picker"; picker.spec.ts
/// "Connect closes the picker: exactly one window, the instance"). "Your instances…" in the tray and the app menu opens
/// a fresh one. A window that did not open keeps the manager, with its error.
pub fn open_from_manager(
    cx: &mut App,
    launch: &Launch,
    cfg: InstanceConfig,
    invite: Option<String>,
    allow_loopback: bool,
) -> Result<(), OpenError> {
    open_instance(cx, launch, cfg, invite, allow_loopback)?;
    if let Some(manager) = Registry::of(cx).manager {
        manager
            .update(cx, |_, window, _| window.remove_window())
            .ok();
    }
    Ok(())
}

/// beta.5 `windowChrome` `trafficLightPosition: { x: 12, y: 10 }`: the manager's macOS traffic lights, in its 32px bar.
pub const MANAGER_TRAFFIC_LIGHTS: (f32, f32) = (12.0, 10.0);

/// The manager window's options at `bounds`: no title through the options (the window sets it once, as the main
/// window does), the preview's app id, and a smallest width. Its title bar is its own (beta.5 `titleBarStyle:
/// 'hidden'`, manager.html's 32px `.titlebar`): on macOS the traffic lights sit in it at [`MANAGER_TRAFFIC_LIGHTS`];
/// elsewhere the window has no OS frame and draws its own buttons.
pub fn manager_options(bounds: Bounds<gpui::Pixels>) -> WindowOptions {
    #[cfg(target_os = "macos")]
    let lights = Some(gpui::point(
        px(MANAGER_TRAFFIC_LIGHTS.0),
        px(MANAGER_TRAFFIC_LIGHTS.1),
    ));
    #[cfg(not(target_os = "macos"))]
    let lights = None;
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(MANAGER_MIN_WIDTH), px(0.0))),
        titlebar: Some(TitlebarOptions {
            title: None,
            appears_transparent: true,
            traffic_light_position: lights,
        }),
        #[cfg(not(target_os = "macos"))]
        window_decorations: Some(gpui::WindowDecorations::Client),
        app_id: Some(crate::window_app_id().to_owned()),
        ..Default::default()
    }
}

/// Opens the window of instance `cfg`, on its running client if it has one, or brings its window forward. Another
/// window of the same instance, here or in another process, is refused ([`InstanceError::InUse`]): the store lock of
/// the instance is held while its window is open.
pub fn open_instance(
    cx: &mut App,
    launch: &Launch,
    cfg: InstanceConfig,
    invite: Option<String>,
    allow_loopback: bool,
) -> Result<(), OpenError> {
    let launch = &match with_folder(cx, launch) {
        Err(OpenError::StartsAgain) => return Ok(()),
        launch => launch?,
    };
    install_close_hook(cx, launch.clone(), allow_loopback);
    if let Some(live) = Registry::of(cx).live.get(&cfg.id.0) {
        if let Some(window) = live.window
            && window
                .update(cx, |_, window, _| window.activate_window())
                .is_ok()
        {
            return Ok(());
        }
    } else {
        let root = launch
            .root
            .as_deref()
            .ok_or(OpenError::Instance(InstanceError::Store(
                StoreError::NoDataDir,
            )))?;
        let guard = Instances::load(root)
            .map_err(InstanceError::from)
            .and_then(|instances| instances.hold(cfg.id))
            .map_err(OpenError::Instance)?;
        Registry::of(cx).live.insert(
            cfg.id.0,
            Live {
                guard,
                window: None,
                client: None,
                starting: None,
            },
        );
    }
    let mut for_instance = launch.clone();
    for_instance.instance = Some(cfg.id);
    for_instance.resume = true;
    for_instance.invite = invite;
    match crate::open_main_window_with(cx, for_instance) {
        Ok(window) => {
            if let Some(live) = Registry::of(cx).live.get_mut(&cfg.id.0) {
                live.window = Some(window);
            }
            NativeShell::window_opened(window.window_id(), Some(cfg.id), cx);
            Ok(())
        }
        Err(e) => {
            // No window, no client: let go of the hold again.
            let registry = Registry::of(cx);
            if registry
                .live
                .get(&cfg.id.0)
                .is_some_and(|l| l.client.is_none())
            {
                registry.live.remove(&cfg.id.0);
            }
            Err(OpenError::Window(e.to_string()))
        }
    }
}

/// Closes instance `id`'s window and drops its client. Its hold stays (retired) until the client has really stopped:
/// [`stopped`] says when. What removing an instance needs first.
pub fn release_instance(cx: &mut App, id: InstanceId) {
    let Some(live) = Registry::of(cx).live.remove(&id.0) else {
        return;
    };
    let Live {
        guard,
        window,
        client,
        starting,
    } = live;
    let alive: Weak<dyn Any> = match (&client, starting) {
        (Some(c), _) => {
            let any: Rc<dyn Any> = c.clone();
            Rc::downgrade(&any)
        }
        (None, Some(token)) => token,
        (None, None) => Weak::<()>::new(),
    };
    retire_hold(cx, id, guard, alive);
    let close = move |cx: &mut App| {
        if let Some(window) = window {
            window
                .update(cx, |_, window, _| window.remove_window())
                .ok();
        }
    };
    let Some(client) = client else {
        close(cx);
        return;
    };
    // Re-review N1: a call this device is in is left first, as Forget and Sign out do (its self-Remove goes to the
    // instance, so the others see the device leave at once), for at most LEAVE_WAIT. Then final review C1: the full
    // release path. The client stops syncing (its key is already erased), every app-wide area lets go of it and clears
    // what it decrypted, and the window goes, so its last handle goes with the window and the removal can delete its
    // data.
    let mut leave = crate::screens::voice::leave_call(&client, cx);
    cx.spawn(async move |cx| {
        let polls = LEAVE_WAIT.as_millis() / LEAVE_POLL.as_millis();
        for _ in 0..polls {
            match leave.try_recv() {
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    cx.background_executor().timer(LEAVE_POLL).await;
                }
                _ => break,
            }
        }
        cx.update(|cx| {
            client.halt();
            crate::release::release_client(&client, cx);
            close(cx);
        });
        // The client stops when the last reference goes: this one (here), then the shell view's with its window.
        drop(client);
    })
    .detach();
}

/// How long a removed instance's call leave may take before its client is stopped anyway, and how often it is asked.
const LEAVE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);
const LEAVE_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// [`release_instance`] with the argument order of the manager's host closures.
pub fn release_instance_in(id: InstanceId, cx: &mut App) {
    release_instance(cx, id);
}

/// Forgets every window and client, for a clean quit.
pub fn release_all(cx: &mut App) {
    let ids: Vec<u8> = Registry::of(cx).live.keys().copied().collect();
    for id in ids {
        release_instance(cx, InstanceId(id));
    }
}

/// What the areas keep per window, let go the moment `id` closes (the close hook's fan-out): its voice area leaves the
/// window's call at once (media cut, Idle published, the Remove sent) and drops its media session; its threads area
/// drops the pane and the view it held; the create flows, the factor area (step-ups, the Sign-in section) and the
/// attachments area (the composer target, the lightbox, the GIF picker and notice) drop the window's client.
pub fn on_closed(cx: &mut App, id: WindowId) {
    crate::screens::voice::window_closed(id, cx);
    crate::screens::threads::window_closed(id, cx);
    crate::screens::ring::window_closed(id, cx);
    crate::screens::create::window_closed(id, cx);
    crate::screens::factor::window_closed(id, cx);
    crate::screens::attachments::ui::window_closed(id, cx);
    crate::per_window::window_closed(id, cx);
    crate::screens::titlebar::forget_window(id, cx);
}

fn install_close_hook(cx: &mut App, launch: Launch, allow_loopback: bool) {
    let registry = Registry::of(cx);
    if registry.closing_hook {
        return;
    }
    registry.closing_hook = true;
    cx.on_window_closed(move |cx, id| {
        // The voice overlay's own close is no window of the app closing: no fan-out, and it never quits the app.
        if crate::screens::overlay::controller::OverlayController::closed(id, cx) {
            return;
        }
        // Its views are still there, and go with the end of this update.
        crate::screens::composer::keep_typed(id, cx);
        on_closed(cx, id);
        let closed = note_closed(cx, id);
        // The client stays in the background: its messages notify from the tray, even when the window closed before
        // its first frame started the engine (`keep_client`). Once per client, so a running engine is kept.
        if let Closed::Instance(instance) = closed
            && let Some(client) = running_client(cx, instance)
        {
            crate::native::notifier::start_engine(instance, &client, cx);
        }
        NativeShell::window_closed(id, cx);
        // With the tray up the app stays in the background (beta.5 `window-all-closed` does not quit). The overlay is
        // no window of the app here: the app quits, or falls back to the manager, as it would without it.
        if OverlayController::app_windows_empty(cx) && !NativeShell::stays_in_background(cx) {
            // The last window of a manager closes the app; the last window of an instance falls back to the manager
            // when its client keeps running.
            match closed {
                Closed::Instance(_) => after_window_closed(cx, &launch, allow_loopback),
                _ => NativeShell::quit_now(cx),
            }
        }
        // Last: the overlay goes with the call of the window that closed, and closes when it is the only window left.
        // Closed before the fallback above, it would be the last window and GPUI would quit the app inside its close
        // (Linux and Windows), before the manager opened.
        OverlayController::after_window_closed(cx);
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Re-review C: a deferred wipe of an instance deletes nothing once the instance started again (a new session on
    /// the same data dir); while it is pending, a sign-in for that instance is refused.
    #[gpui::test]
    fn a_deferred_wipe_never_deletes_a_new_session(cx: &mut gpui::TestAppContext) {
        let id = InstanceId(3);
        cx.update(|cx| {
            let generation = wipe_begin(cx, id);
            assert!(wipe_pending(cx, id), "pending: the sign-in is refused");
            assert!(
                wipe_may_delete(cx, id, generation),
                "nothing started meanwhile"
            );
            note_start(cx, id);
            assert!(
                !wipe_may_delete(cx, id, generation),
                "the instance started again: the old wipe deletes nothing"
            );
            wipe_end(cx, id);
            assert!(!wipe_pending(cx, id));
        });
    }

    /// Final review M6: two wipes of one instance pending at once keep it pending until both ended.
    #[gpui::test]
    fn two_pending_wipes_keep_the_instance_pending_until_both_end(cx: &mut gpui::TestAppContext) {
        let id = InstanceId(4);
        cx.update(|cx| {
            wipe_begin(cx, id);
            wipe_begin(cx, id);
            wipe_end(cx, id);
            assert!(wipe_pending(cx, id), "one wipe still waits");
            wipe_end(cx, id);
            assert!(!wipe_pending(cx, id));
            wipe_end(cx, id);
            assert!(!wipe_pending(cx, id), "an extra end never goes below none");
        });
    }
}
