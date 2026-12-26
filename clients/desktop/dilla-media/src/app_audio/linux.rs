//! Application audio on Linux through PipeWire (beta.5 `native/linux.cpp`, in-process).
//!
//! Listing: the registry's `Stream/Output/Audio` nodes, each with its process (the node's `application.process.id`,
//! else its client's), one entry per process, Dilla's own process tree left out. The process is read from the node's
//! and its client's *info* props (each bound once, then dropped), never from the registry globals: a pipewire-pulse
//! client's global names only the pipewire-pulse daemon, the same for every pulse application. A node whose process is
//! not known yet is neither listed nor linked.
//!
//! Capture: a stream named `dilla-application-capture` that never autoconnects (so it is never linked to a microphone, a
//! sink or a monitor) takes 48 kHz stereo f32; each output port of the chosen process's playback nodes is linked to the
//! stream's input port of the same channel (a mono port to both), including nodes the process opens later. Links are
//! not lingering: they go with this client. The chosen stream (by serial) going away ends the capture, as beta.5.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use pipewire as pw;
use pw::spa;
use pw::types::ObjectType;

use super::{
    AppAudioError, AppCapture, AppSource, CHANNELS, PcmFrames, ProcFacts, RATE, in_tree,
    parent_from_stat,
};

const NODE_NAME: &str = "dilla-application-capture";

pub(crate) fn parent(pid: u32) -> Option<u32> {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|s| parent_from_stat(&s))
}

/// What [`super::app_of_wine_window`] reads of `pid` from `/proc`: its parent and command name (`stat`), whether its
/// executable is Wine's loader (`exe`), and its `WINEPREFIX` (`environ`). `None` when it is gone or not readable.
/// Nothing of it is logged.
pub(crate) fn facts(pid: u32) -> Option<ProcFacts> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let name = stat
        .find('(')
        .zip(stat.rfind(')'))
        .and_then(|(a, b)| stat.get(a + 1..b))
        .unwrap_or("")
        .to_owned();
    let wine = std::fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|exe| exe.file_name().map(|n| n.to_string_lossy().into_owned()))
        .is_some_and(|exe| wine_loader(&exe));
    let prefix = std::fs::read(format!("/proc/{pid}/environ"))
        .ok()
        .and_then(|env| wine_prefix(&env));
    Some(ProcFacts {
        parent: parent_from_stat(&stat),
        name,
        wine,
        prefix,
    })
}

/// Whether an executable's file name is Wine's loader (`wine`, `wine64`, `wine-preloader`, `wine64-preloader`): the
/// process runs Windows code.
fn wine_loader(exe: &str) -> bool {
    matches!(
        exe,
        "wine" | "wine64" | "wine-preloader" | "wine64-preloader"
    )
}

/// `WINEPREFIX` from a process's `environ` (NUL-separated `KEY=value` entries).
fn wine_prefix(environ: &[u8]) -> Option<String> {
    environ
        .split(|&b| b == 0)
        .find_map(|e| e.strip_prefix(b"WINEPREFIX="))
        .map(|v| String::from_utf8_lossy(v).into_owned())
}

fn excluded(pid: u32, root: u32) -> bool {
    in_tree(pid, root, parent)
}

#[derive(Clone, Debug, Default)]
struct Node {
    serial: u64,
    /// The node's process once its info props said it ([`Graph::resolve`]); 0 while unknown: never listed, never
    /// linked.
    pid: u32,
    client: u32,
    label: String,
    /// Whether the node's info event came (its registry global's props are not trusted for a process).
    info: bool,
    /// `application.process.id` from the node's info props.
    info_pid: Option<u32>,
    /// The node's info props say it came through pipewire-pulse.
    pulse: bool,
    /// The node's info props say it re-emits audio rather than being an application's own playback ([`routing_props`]):
    /// never part of a screen's sound.
    routing: bool,
}

/// Whether a playback node's info props mark it as routing or effects rather than an application's own sound: a virtual
/// node (`node.virtual`), half of a linked pair or group (`node.link-group`, `node.group`: pw-loopback, filter-chain,
/// pulse `module-loopback` and `module-combine-sink`, EasyEffects), a monitor or sink capture (`stream.monitor`,
/// `stream.capture.sink`), a smart filter (`filter.smart`), or a filter's media class (`media.class` containing
/// `Filter`). Seen live on 2026-12-16: pw-loopback's output stream carries `node.virtual = true`, `node.group` and
/// `node.link-group`; Firefox's and a Proton game's streams carry none of these.
fn routing_props(get: Get<'_>) -> bool {
    let truthy = |k: &str| get(k).is_some_and(|v| v == "true" || v == "1");
    truthy("node.virtual")
        || truthy("stream.monitor")
        || truthy("stream.capture.sink")
        || get("node.link-group").is_some()
        || get("node.group").is_some()
        || get("filter.smart").is_some()
        || get("media.class").is_some_and(|c| c.contains("Filter"))
}

/// Whether `pid` is one of the audio server's own daemons (`pipewire`, `pipewire-pulse`, `wireplumber`): what such a
/// process plays (a filter-chain, a loopback module) is routing, never an application's sound.
fn daemon(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .is_ok_and(|c| matches!(c.trim_end(), "pipewire" | "pipewire-pulse" | "wireplumber"))
}

/// What a client's info event said about its process.
#[derive(Clone, Copy, Debug, Default)]
struct ClientInfo {
    /// `application.process.id`.
    app: Option<u32>,
    /// `pipewire.sec.pid`: the socket peer, which is the pipewire-pulse daemon for every pulse client.
    sec: Option<u32>,
    /// `client.api = "pipewire-pulse"`.
    pulse: bool,
}

#[derive(Clone, Debug)]
struct Port {
    node: u32,
    output: bool,
    channel: String,
}

/// A props lookup: a registry global's or an info event's dict (a slice of pairs in the tests).
type Get<'a> = &'a dyn Fn(&str) -> Option<&'a str>;

fn num(get: Get<'_>, key: &str) -> Option<u32> {
    get(key).and_then(|v| v.parse::<u32>().ok())
}

const PULSE: &str = "pipewire-pulse";

/// What the registry and the info events said so far.
///
/// A node's process comes from the *info* props only: the node's `application.process.id`, else its client's. A
/// pipewire-pulse client's registry global carries none, and its `pipewire.sec.pid` is the pipewire-pulse daemon, the
/// same for every pulse client (a game and Dilla's own call playback would be one app). `pipewire.sec.pid` stands in
/// only for a native client, never for a pulse node or client.
#[derive(Default)]
struct Graph {
    nodes: HashMap<u32, Node>,
    ports: HashMap<u32, Port>,
    clients: HashMap<u32, ClientInfo>,
    /// Every node's client and media class from its registry global (sinks, sources, every stream), to tell a
    /// re-emitter ([`Graph::reemitting_clients`]).
    classes: HashMap<u32, (u32, String)>,
    /// Every link's output and input node (registry globals).
    links: HashMap<u32, (u32, u32)>,
    /// Tests: which pids are the audio server's daemons (else [`daemon`], reading `/proc`).
    daemon_of: Option<fn(u32) -> bool>,
}

impl Graph {
    fn global(&mut self, id: u32, kind: &ObjectType, props: &spa::utils::dict::DictRef) {
        self.global_with(id, kind, &|k| props.get(k));
    }

    fn global_with(&mut self, id: u32, kind: &ObjectType, get: Get<'_>) {
        if let ObjectType::Node = kind {
            self.classes.insert(
                id,
                (
                    num(get, "client.id").unwrap_or(0),
                    get("media.class").unwrap_or("").to_owned(),
                ),
            );
        }
        match kind {
            ObjectType::Link => {
                if let (Some(out), Some(input)) =
                    (num(get, "link.output.node"), num(get, "link.input.node"))
                {
                    self.links.insert(id, (out, input));
                }
            }
            ObjectType::Node if get("media.class") == Some("Stream/Output/Audio") => {
                let label = get("application.name")
                    .or_else(|| get("node.description"))
                    .unwrap_or("")
                    .to_owned();
                let serial = get("object.serial")
                    .and_then(|v| v.parse::<u64>().ok())
                    .unwrap_or(0);
                let n = self.nodes.entry(id).or_default();
                n.serial = serial;
                n.client = num(get, "client.id").unwrap_or(0);
                n.label = label;
                self.resolve(id);
            }
            ObjectType::Port => {
                if let Some(node) = num(get, "node.id") {
                    self.ports.insert(
                        id,
                        Port {
                            node,
                            output: get("port.direction") == Some("out"),
                            channel: get("audio.channel").unwrap_or("").to_owned(),
                        },
                    );
                }
            }
            _ => {}
        }
    }

    /// A playback node's info event.
    fn node_info(&mut self, id: u32, get: Get<'_>) {
        let Some(n) = self.nodes.get_mut(&id) else {
            return;
        };
        n.info = true;
        n.info_pid = num(get, "application.process.id").filter(|&p| p != 0);
        n.pulse = get("client.api") == Some(PULSE);
        n.routing = routing_props(get);
        self.resolve(id);
    }

    /// Forgets a global that went away (a node, port or link).
    fn remove(&mut self, id: u32) {
        self.nodes.remove(&id);
        self.ports.remove(&id);
        self.classes.remove(&id);
        self.links.remove(&id);
    }

    /// The clients that re-emit audio: any node they own, of any class, is fed by a sink's monitor or by another
    /// stream's playback (an effects app's capture, its own virtual `Audio/Sink` or null sink that other streams play
    /// into, a single duplex node, a recorder that plays back, a loopback). A node fed by a microphone (an
    /// `Audio/Source`) does not count. Hardware sinks belong to the audio server's daemon or session manager, whose own
    /// playback is left out anyway ([`Graph::routing_pids`]).
    fn reemitting_clients(&self) -> BTreeSet<u32> {
        self.links
            .values()
            .filter_map(|&(out, input)| {
                let (client, _) = self.classes.get(&input)?;
                let (_, from) = self.classes.get(&out)?;
                let fed = from == "Audio/Sink" || from.starts_with("Stream/Output");
                (fed && *client != 0).then_some(*client)
            })
            .collect()
    }

    /// The processes whose playback is never part of a screen's sound: the audio server's daemons, and every process one
    /// of whose playback nodes is routing ([`routing_props`]) or belongs to a re-emitting client. When unsure, out:
    /// missing sound is safer than an echo.
    fn routing_pids(&self) -> BTreeSet<u32> {
        let reemitting = self.reemitting_clients();
        let daemon_of = self.daemon_of.unwrap_or(daemon);
        let mut out = BTreeSet::new();
        for n in self.nodes.values() {
            for pid in self.claimed(n) {
                if n.routing || reemitting.contains(&n.client) || daemon_of(pid) {
                    out.insert(pid);
                }
            }
        }
        out
    }

    /// A playback node's client's info event.
    fn client_info(&mut self, id: u32, get: Get<'_>) {
        self.clients.insert(
            id,
            ClientInfo {
                app: num(get, "application.process.id").filter(|&p| p != 0),
                sec: num(get, "pipewire.sec.pid").filter(|&p| p != 0),
                pulse: get("client.api") == Some(PULSE),
            },
        );
        let ids: Vec<u32> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.client == id)
            .map(|(&i, _)| i)
            .collect();
        for i in ids {
            self.resolve(i);
        }
    }

    /// Every process the info props name for `n`, in order: its own, its client's, and a native client's socket peer.
    fn claimed(&self, n: &Node) -> impl Iterator<Item = u32> + use<> {
        let c = self.clients.get(&n.client).copied().unwrap_or_default();
        let sec = c.sec.filter(|_| !n.pulse && !c.pulse);
        [n.info_pid, c.app, sec].into_iter().flatten()
    }

    /// Sets `id`'s process: the first [`Graph::claimed`] once its info came, else 0.
    fn resolve(&mut self, id: u32) {
        let pid = match self.nodes.get(&id) {
            Some(n) if n.info => self.claimed(n).next().unwrap_or(0),
            _ => 0,
        };
        if let Some(n) = self.nodes.get_mut(&id) {
            n.pid = pid;
        }
    }

    /// Whether any process the info props name for `n` is in Dilla's tree (`root`), whatever the others say.
    fn own(&self, n: &Node, root: u32) -> bool {
        self.claimed(n).any(|p| excluded(p, root))
    }

    /// Forgets the playback nodes the info props place in Dilla's tree (`root`), and says which they were.
    fn drop_own(&mut self, root: u32) -> Vec<u32> {
        let own: Vec<u32> = self
            .nodes
            .iter()
            .filter(|(_, n)| (n.pid != 0 && excluded(n.pid, root)) || self.own(n, root))
            .map(|(&i, _)| i)
            .collect();
        for i in &own {
            self.nodes.remove(i);
        }
        own
    }

    /// Playback nodes whose process is not known yet.
    fn unresolved(&self) -> usize {
        self.nodes.values().filter(|n| n.pid == 0).count()
    }

    /// One source per process that plays, Dilla's tree (`root`) left out; the lowest serial names it.
    fn sources(&self, root: u32) -> Vec<AppSource> {
        let mut by_pid: HashMap<u32, AppSource> = HashMap::new();
        let mut excluded_pids = BTreeSet::new();
        for n in self.nodes.values() {
            if n.pid == 0 || excluded_pids.contains(&n.pid) {
                continue;
            }
            if excluded(n.pid, root) || self.own(n, root) {
                excluded_pids.insert(n.pid);
                continue;
            }
            let e = by_pid.entry(n.pid).or_insert_with(|| AppSource {
                serial: n.serial,
                pid: n.pid,
                label: n.label.clone(),
            });
            if n.serial < e.serial {
                e.serial = n.serial;
                if !n.label.is_empty() {
                    e.label = n.label.clone();
                }
            }
        }
        // A process one of whose streams claims Dilla's tree is left out whole, whichever node came first.
        by_pid.retain(|pid, _| !excluded_pids.contains(pid));
        let mut out: Vec<AppSource> = by_pid.into_values().collect();
        out.sort_by_key(|s| s.serial);
        out
    }

    /// The links to make from the chosen process's output ports (`pid`; `None`: every process's, a screen's
    /// [`AppSource::all_but_own`]) to our stream's input ports (`own`): same channel, a mono or unnamed port to every
    /// input. A node whose process is unknown, or which any info claim places in Dilla's tree (`root`), is never linked,
    /// whatever the caller settled before (defence in depth; the alpha.37 echo fix: Dilla's own call playback never).
    fn wanted_links(&self, pid: Option<u32>, own: u32, root: u32) -> Vec<(u32, u32, u32, u32)> {
        let inputs: Vec<(&u32, &Port)> = self
            .ports
            .iter()
            .filter(|(_, p)| !p.output && p.node == own)
            .collect();
        // A screen's sound (no one process chosen) takes applications' own playback only: no routing, effects or
        // loopback stream, which could carry Dilla's call back out (the alpha.37 echo) or play an application twice.
        let routing = pid.is_none().then(|| self.routing_pids());
        let mut out = Vec::new();
        for (out_id, port) in &self.ports {
            let Some(node) = self.nodes.get(&port.node) else {
                continue;
            };
            if !port.output
                || node.pid == 0
                || pid.is_some_and(|pid| node.pid != pid)
                || excluded(node.pid, root)
                || self.own(node, root)
                || routing
                    .as_ref()
                    .is_some_and(|r| node.routing || self.claimed(node).any(|p| r.contains(&p)))
            {
                continue;
            }
            for (in_id, input) in &inputs {
                if port.channel != input.channel
                    && port.channel != "MONO"
                    && !port.channel.is_empty()
                {
                    continue;
                }
                out.push((port.node, *out_id, own, **in_id));
            }
        }
        out.sort_unstable();
        out
    }
}

/// A proxy bound for its info event, kept until it came.
#[expect(
    dead_code,
    reason = "the proxy and its listener are held for their lifetime, never read"
)]
enum Bound {
    Node(pw::node::Node, pw::node::NodeListener),
    Client(pw::client::Client, pw::client::ClientListener),
}

/// Binds each playback node and its client for their info props (the true process, [`Graph`]) and drops each proxy
/// once its info came ([`Infos::tidy`]). Nothing else is bound.
struct Infos {
    registry: pw::registry::RegistryRc,
    graph: Rc<RefCell<Graph>>,
    /// Bound globals; `None` once the info came and the proxy went (never bound again until the id is removed).
    bound: RefCell<HashMap<u32, Option<Bound>>>,
    done: Rc<RefCell<Vec<u32>>>,
    /// Called after an info event changed the graph.
    changed: Rc<dyn Fn()>,
}

impl Infos {
    fn new(
        registry: pw::registry::RegistryRc,
        graph: Rc<RefCell<Graph>>,
        changed: Rc<dyn Fn()>,
    ) -> Rc<Self> {
        Rc::new(Self {
            registry,
            graph,
            bound: RefCell::default(),
            done: Rc::default(),
            changed,
        })
    }

    /// After [`Graph::global`]: a playback node is bound, and its client.
    fn global(&self, global: &pw::registry::GlobalObject<&spa::utils::dict::DictRef>) {
        let Some(client) = self.graph.borrow().nodes.get(&global.id).map(|n| n.client) else {
            return;
        };
        if !self.bound.borrow().contains_key(&global.id) {
            match self.registry.bind::<pw::node::Node, _>(global) {
                Ok(node) => {
                    let (graph, done, changed, id) = (
                        self.graph.clone(),
                        self.done.clone(),
                        self.changed.clone(),
                        global.id,
                    );
                    let listener = node
                        .add_listener_local()
                        .info(move |info| {
                            match info.props() {
                                Some(props) => graph.borrow_mut().node_info(id, &|k| props.get(k)),
                                None => graph.borrow_mut().node_info(id, &|_| None),
                            }
                            done.borrow_mut().push(id);
                            changed();
                        })
                        .register();
                    self.bound
                        .borrow_mut()
                        .insert(global.id, Some(Bound::Node(node, listener)));
                }
                Err(_) => log::debug!("app audio: a playback stream could not be bound"),
            }
        }
        if client != 0 && !self.bound.borrow().contains_key(&client) {
            let object = pw::registry::GlobalObject::<&spa::utils::dict::DictRef> {
                id: client,
                permissions: pw::permissions::PermissionFlags::empty(),
                type_: ObjectType::Client,
                version: 0,
                props: None,
            };
            match self.registry.bind::<pw::client::Client, _>(&object) {
                Ok(proxy) => {
                    let (graph, done, changed) =
                        (self.graph.clone(), self.done.clone(), self.changed.clone());
                    let listener = proxy
                        .add_listener_local()
                        .info(move |info| {
                            match info.props() {
                                Some(props) => {
                                    graph.borrow_mut().client_info(client, &|k| props.get(k));
                                }
                                None => graph.borrow_mut().client_info(client, &|_| None),
                            }
                            done.borrow_mut().push(client);
                            changed();
                        })
                        .register();
                    self.bound
                        .borrow_mut()
                        .insert(client, Some(Bound::Client(proxy, listener)));
                }
                Err(_) => log::debug!("app audio: a playback client could not be bound"),
            }
        }
    }

    /// Drops the proxies whose info came (outside their own callbacks).
    fn tidy(&self) {
        let done: Vec<u32> = self.done.borrow_mut().drain(..).collect();
        let mut bound = self.bound.borrow_mut();
        for id in done {
            if let Some(slot) = bound.get_mut(&id) {
                *slot = None;
            }
        }
    }

    /// A global went away: its proxy and its client record go too (ids are reused).
    fn remove(&self, id: u32) {
        self.bound.borrow_mut().remove(&id);
        self.graph.borrow_mut().clients.remove(&id);
    }
}

// The prebuilt libwebrtc linked into this binary carries weak stubs for the libpipewire functions its own screen capture
// uses (`pipewire_stubs.o`: `pw_init`, `pw_stream_*`, `pw_context_*`, ...), and the linker binds those names to the stubs,
// not to libpipewire: until libwebrtc loads libpipewire into them, calling one jumps to null. Its loader is called once
// before any PipeWire call here; the stubs then forward to the same libpipewire everything else of this module calls.
#[allow(unsafe_code)]
mod stubs {
    unsafe extern "C" {
        /// `bool webrtc::InitializePipeWire()` (modules/portal/pipewire_utils.cc): loads `libpipewire-0.3.so.0` into
        /// the stubs, once; false when it is not there.
        #[link_name = "_ZN6webrtc18InitializePipeWireEv"]
        fn webrtc_initialize_pipewire() -> bool;
    }

    pub(super) fn load() -> bool {
        // SAFETY: a C++ function of the linked libwebrtc taking nothing and returning `bool` (one byte, the C ABI's
        // `_Bool` on the Linux targets), thread-safe (a function-local static initialised once).
        unsafe { webrtc_initialize_pipewire() }
    }
}

/// libpipewire, loaded into libwebrtc's stubs and initialised (the KDE screen capture, `sources::desktop_kde`, too).
pub(crate) fn init() -> Result<(), AppAudioError> {
    static LOADED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*LOADED.get_or_init(stubs::load) {
        return Err(AppAudioError::Server(
            "libpipewire is not available".to_owned(),
        ));
    }
    pw::init();
    Ok(())
}

fn server(e: impl std::fmt::Display) -> AppAudioError {
    AppAudioError::Server(e.to_string())
}

/// Runs `mainloop` until the core answered everything asked so far, or 5 s.
fn roundtrip(
    mainloop: &pw::main_loop::MainLoopRc,
    core: &pw::core::CoreRc,
) -> Result<(), AppAudioError> {
    let done = Rc::new(Cell::new(false));
    let pending = core.sync(0).map_err(server)?;
    let (d, l) = (done.clone(), mainloop.clone());
    let _listener = core
        .add_listener_local()
        .done(move |id, seq| {
            if id == pw::core::PW_ID_CORE && seq == pending {
                d.set(true);
                l.quit();
            }
        })
        .register();
    let l = mainloop.clone();
    let timer = mainloop.loop_().add_timer(move |_| l.quit());
    let _ = timer.update_timer(Some(Duration::from_secs(5)), None);
    mainloop.run();
    if done.get() {
        Ok(())
    } else {
        Err(AppAudioError::Server("no answer".to_owned()))
    }
}

pub(super) fn sources(root: u32) -> Result<Vec<AppSource>, AppAudioError> {
    init()?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(server)?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(server)?;
    let core = context.connect_rc(None).map_err(server)?;
    let registry = core.get_registry_rc().map_err(server)?;
    let graph = Rc::new(RefCell::new(Graph::default()));
    let infos = Infos::new(registry.clone(), graph.clone(), Rc::new(|| {}));
    let (g, i) = (graph.clone(), infos.clone());
    let _listener = registry
        .add_listener_local()
        .global(move |global| {
            if let Some(props) = global.props {
                g.borrow_mut().global(global.id, &global.type_, props);
            }
            i.global(global);
        })
        .register();
    // The first roundtrip lists the graph (and binds the playback nodes and their clients); the second brings their
    // info events.
    roundtrip(&mainloop, &core)?;
    roundtrip(&mainloop, &core)?;
    let g = graph.borrow();
    let unresolved = g.unresolved();
    if unresolved > 0 {
        log::debug!("app audio: {unresolved} playback streams without a known process");
    }
    Ok(g.sources(root))
}

pub(super) fn start(
    source: &AppSource,
    root: u32,
    frames: Box<dyn FnMut(Vec<f32>) + Send>,
    ended: Box<dyn FnOnce() + Send>,
) -> Result<AppCapture, AppAudioError> {
    if excluded(source.pid, root) {
        return Err(AppAudioError::Gone);
    }
    let stop = Arc::new(AtomicBool::new(false));
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (source_c, stop_c) = (source.clone(), stop.clone());
    std::thread::Builder::new()
        .name("dilla-app-audio".to_owned())
        .spawn(move || {
            let mut started = false;
            let result = run(
                &source_c,
                root,
                frames,
                stop_c.clone(),
                &ready_tx,
                &mut started,
            );
            match after_run(result, started, stop_c.load(Ordering::Acquire)) {
                AfterRun::Refused(e) => {
                    let _ = ready_tx.send(Err(e));
                }
                AfterRun::Ended => ended(),
                AfterRun::Stopped => {}
            }
        })
        .map_err(server)?;
    // 15 s: the capture thread may spend two 5 s roundtrips (the graph, then the info events) plus the connect before
    // it answers, and a slower server must get its own "no answer" rather than this timeout.
    match ready_rx.recv_timeout(Duration::from_secs(15)) {
        Ok(Ok(())) => Ok(AppCapture::new(stop, source.label.clone())),
        Ok(Err(e)) => Err(e),
        Err(_) => {
            stop.store(true, Ordering::Release);
            Err(AppAudioError::Server(
                "the capture did not start".to_owned(),
            ))
        }
    }
}

/// What the capture thread does once [`run`] returns.
#[derive(Debug, PartialEq)]
enum AfterRun {
    /// It never started: `start` gets the error.
    Refused(AppAudioError),
    /// It started and then ended on its own (the stream went away, an invalid sample, a stream or link error):
    /// `ended`, once.
    Ended,
    /// The handle was dropped: nothing more.
    Stopped,
}

/// Before the capture started, an error goes to `start`; after, any end that was not asked for (`stopped`) is
/// `ended`, an error included (the `ready` channel is no longer read then).
fn after_run(result: Result<(), AppAudioError>, started: bool, stopped: bool) -> AfterRun {
    match result {
        Err(e) if !started => AfterRun::Refused(e),
        _ if stopped => AfterRun::Stopped,
        Err(e) => {
            log::warn!("application audio ended ({})", e.code());
            AfterRun::Ended
        }
        Ok(()) => AfterRun::Ended,
    }
}

/// The capture thread: until `stop`, the chosen stream going away, or an error.
fn run(
    source: &AppSource,
    root: u32,
    mut frames: Box<dyn FnMut(Vec<f32>) + Send>,
    stop: Arc<AtomicBool>,
    ready: &std::sync::mpsc::Sender<Result<(), AppAudioError>>,
    started: &mut bool,
) -> Result<(), AppAudioError> {
    init()?;
    let mainloop = pw::main_loop::MainLoopRc::new(None).map_err(server)?;
    let context = pw::context::ContextRc::new(&mainloop, None).map_err(server)?;
    let core = context.connect_rc(None).map_err(server)?;
    let registry = core.get_registry_rc().map_err(server)?;
    let graph = Rc::new(RefCell::new(Graph::default()));
    let own = Rc::new(Cell::new(None::<u32>));
    type Key = (u32, u32, u32, u32);
    let links: Rc<RefCell<HashMap<Key, pw::link::Link>>> = Rc::default();
    let failed = Rc::new(Cell::new(None::<AppAudioError>));
    let (pid, serial) = (source.pid, source.serial);
    // A screen's sound (every process but Dilla's): no one process is chosen, and no one stream's going ends it.
    let all = source.is_all_but_own();
    let chosen = (!all).then_some(pid);

    // Links every wanted (output, input) pair not linked yet.
    let link_all = {
        let (graph, own, links, core, failed, mainloop) = (
            graph.clone(),
            own.clone(),
            links.clone(),
            core.clone(),
            failed.clone(),
            mainloop.clone(),
        );
        Rc::new(move || {
            let Some(own) = own.get() else { return };
            let wanted = graph.borrow().wanted_links(chosen, own, root);
            // A link no longer wanted goes (a stream found later to re-emit, or routing): a non-lingering link goes
            // with its proxy.
            links.borrow_mut().retain(|key, _| wanted.contains(key));
            for key in wanted {
                if links.borrow().contains_key(&key) {
                    continue;
                }
                let (out_node, out_port, in_node, in_port) = key;
                let props = pw::properties::properties! {
                    "link.output.node" => out_node.to_string(),
                    "link.output.port" => out_port.to_string(),
                    "link.input.node" => in_node.to_string(),
                    "link.input.port" => in_port.to_string(),
                    "object.linger" => "false",
                };
                match core.create_object::<pw::link::Link>("link-factory", &props) {
                    Ok(link) => {
                        links.borrow_mut().insert(key, link);
                    }
                    Err(e) => {
                        failed.set(Some(server(e)));
                        mainloop.quit();
                        return;
                    }
                }
            }
        })
    };

    // A node the info props place in Dilla's own tree is never linked, whatever its registry global said, and a link
    // already made to it goes (a non-lingering link goes with its proxy); then every wanted link is made.
    let settle: Rc<dyn Fn()> = {
        let (graph, links, link_all) = (graph.clone(), links.clone(), link_all.clone());
        Rc::new(move || {
            let gone = graph.borrow_mut().drop_own(root);
            if !gone.is_empty() {
                links
                    .borrow_mut()
                    .retain(|(out_node, ..), _| !gone.contains(out_node));
            }
            link_all();
        })
    };
    let infos = Infos::new(registry.clone(), graph.clone(), settle.clone());

    let _registry_listener = {
        let (graph, settle, infos) = (graph.clone(), settle.clone(), infos.clone());
        let (graph_rm, mainloop_rm, infos_rm, settle_rm) = (
            graph.clone(),
            mainloop.clone(),
            infos.clone(),
            settle.clone(),
        );
        registry
            .add_listener_local()
            .global(move |global| {
                if let Some(props) = global.props {
                    graph.borrow_mut().global(global.id, &global.type_, props);
                }
                infos.global(global);
                infos.tidy();
                settle();
            })
            .global_remove(move |id| {
                {
                    let mut g = graph_rm.borrow_mut();
                    if !all && g.nodes.get(&id).is_some_and(|n| n.serial == serial) {
                        mainloop_rm.quit();
                    }
                    g.remove(id);
                }
                infos_rm.remove(id);
                // What is wanted now (a removed feeding link, a re-emitter gone) is linked or unlinked at once.
                settle_rm();
            })
            .register()
    };

    let stream = pw::stream::StreamRc::new(
        core.clone(),
        NODE_NAME,
        pw::properties::properties! {
            *pw::keys::MEDIA_TYPE => "Audio",
            *pw::keys::MEDIA_CATEGORY => "Capture",
            *pw::keys::MEDIA_ROLE => "Music",
            *pw::keys::NODE_NAME => NODE_NAME,
            "node.autoconnect" => "false",
            "node.dont-reconnect" => "true",
        },
    )
    .map_err(server)?;
    let pcm = Rc::new(RefCell::new(PcmFrames::default()));
    let _stream_listener = {
        let (own, link_all, failed, mainloop) = (
            own.clone(),
            link_all.clone(),
            failed.clone(),
            mainloop.clone(),
        );
        let (failed_p, mainloop_p) = (failed.clone(), mainloop.clone());
        stream
            .add_local_listener_with_user_data(())
            .state_changed(move |stream, _, _, state| match state {
                pw::stream::StreamState::Error(e) => {
                    failed.set(Some(AppAudioError::Server(e)));
                    mainloop.quit();
                }
                pw::stream::StreamState::Paused | pw::stream::StreamState::Streaming => {
                    own.set(Some(stream.node_id()));
                    link_all();
                }
                _ => {}
            })
            .process(move |stream, _| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let datas = buffer.datas_mut();
                let Some(data) = datas.first_mut() else {
                    return;
                };
                let (offset, size) = (data.chunk().offset() as usize, data.chunk().size() as usize);
                let Some(bytes) = data.data() else { return };
                let Some(chunk) = offset
                    .checked_add(size)
                    .and_then(|end| bytes.get(offset..end))
                else {
                    return;
                };
                if let Err(e) = pcm.borrow_mut().push(chunk, &mut frames) {
                    failed_p.set(Some(e));
                    mainloop_p.quit();
                }
            })
            .register()
            .map_err(server)?
    };

    let mut info = spa::param::audio::AudioInfoRaw::new();
    info.set_format(spa::param::audio::AudioFormat::F32LE);
    info.set_rate(RATE);
    info.set_channels(CHANNELS);
    let mut position = [0u32; 64];
    position[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    position[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(position);
    let values: Vec<u8> = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: info.into(),
        }),
    )
    .map_err(|e| AppAudioError::Server(format!("{e:?}")))?
    .0
    .into_inner();
    let mut params = [spa::pod::Pod::from_bytes(&values)
        .ok_or_else(|| AppAudioError::Server("format".to_owned()))?];
    stream
        .connect(
            spa::utils::Direction::Input,
            None,
            pw::stream::StreamFlags::MAP_BUFFERS,
            &mut params,
        )
        .map_err(server)?;

    // The chosen stream must be there, its process known: one roundtrip lists the graph (and binds the playback nodes
    // and their clients), a second brings their info events.
    roundtrip(&mainloop, &core)?;
    roundtrip(&mainloop, &core)?;
    infos.tidy();
    let present = graph
        .borrow()
        .nodes
        .values()
        .any(|n| n.pid == pid && n.serial == serial);
    if !all && !present {
        return Err(AppAudioError::Gone);
    }
    let _ = ready.send(Ok(()));
    *started = true;

    // Every 100 ms: drop the proxies whose info came, and stop when asked.
    let (l, i) = (mainloop.clone(), infos.clone());
    let timer = mainloop.loop_().add_timer(move |_| {
        i.tidy();
        if stop.load(Ordering::Acquire) {
            l.quit();
        }
    });
    let _ = timer.update_timer(
        Some(Duration::from_millis(100)),
        Some(Duration::from_millis(100)),
    );
    mainloop.run();
    let _ = stream.disconnect();
    links.borrow_mut().clear();
    match failed.take() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(node: u32, output: bool, channel: &str) -> Port {
        Port {
            node,
            output,
            channel: channel.to_owned(),
        }
    }

    fn node(serial: u64, pid: u32, label: &str) -> Node {
        Node {
            serial,
            pid,
            label: label.to_owned(),
            info: true,
            info_pid: Some(pid).filter(|&p| p != 0),
            ..Node::default()
        }
    }

    /// Feeds `pairs` to `f` as a props dict.
    fn with(pairs: &[(&str, &str)], f: impl FnOnce(Get<'_>)) {
        let get = |k: &str| pairs.iter().find(|(key, _)| *key == k).map(|(_, v)| *v);
        f(&get);
    }

    fn props<'a>(pairs: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        pairs.to_vec()
    }

    /// A pulse playback node's registry global: no `application.process.id`, as pipewire-pulse announces it.
    fn pulse_node(g: &mut Graph, id: u32, serial: u32, client: u32, name: &str) {
        let (serial, client) = (serial.to_string(), client.to_string());
        with(
            &props(&[
                ("media.class", "Stream/Output/Audio"),
                ("object.serial", &serial),
                ("client.id", &client),
                ("application.name", name),
            ]),
            |get| g.global_with(id, &ObjectType::Node, get),
        );
        for (port, channel) in [(id * 10, "FL"), (id * 10 + 1, "FR")] {
            let node = id.to_string();
            with(
                &props(&[
                    ("node.id", &node),
                    ("port.direction", "out"),
                    ("audio.channel", channel),
                ]),
                |get| g.global_with(port, &ObjectType::Port, get),
            );
        }
    }

    /// A pulse client's info: its true process, and the daemon's socket pid.
    fn pulse_client_info(g: &mut Graph, id: u32, pid: u32) {
        let pid = pid.to_string();
        with(
            &props(&[
                ("client.api", PULSE),
                ("application.process.id", &pid),
                ("pipewire.sec.pid", DAEMON),
            ]),
            |get| g.client_info(id, get),
        );
    }

    /// A pulse node's info: its true process.
    fn pulse_node_info(g: &mut Graph, id: u32, pid: u32) {
        let pid = pid.to_string();
        with(
            &props(&[("client.api", PULSE), ("application.process.id", &pid)]),
            |get| g.node_info(id, get),
        );
    }

    /// Our capture stream (node 99): two inputs.
    fn capture_inputs(g: &mut Graph) {
        g.ports.insert(7, port(99, false, "FL"));
        g.ports.insert(8, port(99, false, "FR"));
    }

    const DAEMON: &str = "2056";
    const GAME: u32 = 2_120_015;

    /// The reported bug: Path of Exile (Wine) and Dilla's own call playback both play through pipewire-pulse, whose
    /// registry globals carry no `application.process.id` and whose clients share the daemon's `pipewire.sec.pid`.
    /// The info props tell them apart: only the game is listed, and only its ports are linked.
    #[test]
    fn pulse_clients_are_told_apart_by_their_info_props() {
        let me = std::process::id();
        let mut g = Graph::default();
        pulse_node(&mut g, 107, 500, 104, "PathOfExileSteam.exe");
        pulse_node(&mut g, 190, 400, 175, "cpal-pulseaudio");
        // The registry globals alone name no process: nothing is listed yet.
        assert!(g.sources(me).is_empty());
        pulse_client_info(&mut g, 104, GAME);
        pulse_client_info(&mut g, 175, me);
        pulse_node_info(&mut g, 107, GAME);
        pulse_node_info(&mut g, 190, me);
        assert_eq!(
            g.sources(me),
            vec![AppSource {
                serial: 500,
                pid: GAME,
                label: "PathOfExileSteam.exe".to_owned()
            }]
        );
        assert!(
            g.sources(me).iter().all(|s| s.pid.to_string() != DAEMON),
            "never the pipewire-pulse daemon"
        );
        capture_inputs(&mut g);
        assert_eq!(
            g.wanted_links(Some(GAME), 99, me),
            vec![(107, 1070, 99, 7), (107, 1071, 99, 8)]
        );
        assert_eq!(g.drop_own(me), vec![190]);
        assert!(!g.nodes.contains_key(&190));
    }

    /// Fail closed: a node whose info has not come is neither listed nor linked, even when its client's info is known;
    /// a pulse client's `pipewire.sec.pid` (the daemon) never stands in for a process.
    #[test]
    fn a_node_without_info_is_neither_listed_nor_linked() {
        let me = std::process::id();
        let mut g = Graph::default();
        pulse_node(&mut g, 107, 500, 104, "Game");
        pulse_client_info(&mut g, 104, GAME);
        capture_inputs(&mut g);
        assert!(g.sources(me).is_empty());
        assert!(g.wanted_links(Some(GAME), 99, me).is_empty());
        assert_eq!(g.unresolved(), 1);
        // A pulse client whose info names no application: its daemon pid is not used.
        pulse_node(&mut g, 108, 501, 105, "Other");
        with(
            &props(&[("client.api", PULSE), ("pipewire.sec.pid", DAEMON)]),
            |get| g.client_info(105, get),
        );
        with(&props(&[("client.api", PULSE)]), |get| {
            g.node_info(108, get)
        });
        assert!(g.sources(me).is_empty());
        let daemon: u32 = DAEMON.parse().unwrap();
        assert!(g.wanted_links(Some(daemon), 99, me).is_empty());
        // The first node's info arrives: now it is listed and linked.
        pulse_node_info(&mut g, 107, GAME);
        assert_eq!(g.sources(me).len(), 1);
        assert_eq!(g.wanted_links(Some(GAME), 99, me).len(), 2);
        // A native client's socket pid still names its process when nothing else does.
        with(
            &props(&[
                ("media.class", "Stream/Output/Audio"),
                ("object.serial", "502"),
                ("client.id", "106"),
            ]),
            |get| g.global_with(109, &ObjectType::Node, get),
        );
        with(&props(&[]), |get| g.node_info(109, get));
        with(&props(&[("pipewire.sec.pid", "4242")]), |get| {
            g.client_info(106, get)
        });
        assert_eq!(g.nodes[&109].pid, 4242);
    }

    /// Belt and braces: a node whose info props name a process of Dilla's tree is left out of the list and dropped
    /// from the capture, even when the other claims (its client's) name another process.
    #[test]
    fn a_node_whose_info_names_dilla_is_excluded() {
        let me = std::process::id();
        let mut g = Graph::default();
        pulse_node(&mut g, 107, 500, 104, "Mixed");
        // Its client claims another process; the node's own info names this one.
        pulse_client_info(&mut g, 104, GAME);
        pulse_node_info(&mut g, 107, me);
        assert!(g.sources(me).is_empty());
        // The client's claim names Dilla while the node's names another process: still out.
        let mut g2 = Graph::default();
        pulse_node(&mut g2, 107, 500, 104, "Mixed");
        pulse_client_info(&mut g2, 104, me);
        pulse_node_info(&mut g2, 107, GAME);
        assert_eq!(g2.nodes[&107].pid, GAME);
        assert!(g2.sources(me).is_empty());
        capture_inputs(&mut g2);
        // M4: wanted_links refuses it on its own, before any drop_own.
        assert!(g2.wanted_links(Some(GAME), 99, me).is_empty());
        assert_eq!(g2.drop_own(me), vec![107]);
        assert!(g2.wanted_links(Some(GAME), 99, me).is_empty());
    }

    /// Only the chosen process's output ports are linked, channel to channel (a mono port to both inputs); another
    /// application's ports and our own outputs never are.
    #[test]
    fn only_the_chosen_processs_ports_are_linked_by_channel() {
        let mut g = Graph::default();
        g.nodes.insert(10, node(100, 4000, "Music"));
        g.nodes.insert(11, node(101, 4000, "Music"));
        g.nodes.insert(20, node(200, 5000, "Other"));
        g.ports.insert(1, port(10, true, "FL"));
        g.ports.insert(2, port(10, true, "FR"));
        g.ports.insert(3, port(11, true, "MONO"));
        g.ports.insert(4, port(20, true, "FL"));
        // Our stream (node 99): two inputs.
        g.ports.insert(7, port(99, false, "FL"));
        g.ports.insert(8, port(99, false, "FR"));
        let links = g.wanted_links(Some(4000), 99, std::process::id());
        assert_eq!(
            links,
            vec![
                (10, 1, 99, 7),
                (10, 2, 99, 8),
                (11, 3, 99, 7),
                (11, 3, 99, 8)
            ]
        );
        assert!(
            g.wanted_links(Some(4000), 98, std::process::id())
                .is_empty(),
            "no inputs, no links"
        );
    }

    /// A whole screen's sound (Jonas 2026-12-16, `AppSource::all_but_own`): every other process's output ports are
    /// linked, those of Dilla's own process never (the alpha.37 echo fix: its call playback is not sent back), nor one
    /// whose process is unknown or whose client's info claims Dilla's process.
    #[test]
    fn a_screen_s_sound_links_every_process_but_dilla_s_own() {
        let me = std::process::id();
        let mut g = Graph::default();
        g.nodes.insert(10, node(100, 4000, "Music"));
        g.nodes.insert(20, node(200, 5000, "Game"));
        g.nodes.insert(30, node(300, me, "Dilla's call"));
        g.nodes.insert(40, node(400, 0, "Unknown"));
        // A pulse node whose own info names another process while its client's claims Dilla's: still Dilla's.
        let mut claimed = node(500, 6000, "Dilla via pulse");
        claimed.client = 77;
        g.nodes.insert(50, claimed);
        g.clients.insert(
            77,
            ClientInfo {
                app: Some(me),
                sec: None,
                pulse: true,
            },
        );
        for (port_id, node_id) in [(1, 10), (2, 20), (3, 30), (4, 40), (5, 50)] {
            g.ports.insert(port_id, port(node_id, true, "FL"));
        }
        g.ports.insert(7, port(99, false, "FL"));
        g.ports.insert(8, port(99, false, "FR"));
        g.daemon_of = Some(|_| false);
        let links = g.wanted_links(None, 99, me);
        assert_eq!(links, vec![(10, 1, 99, 7), (20, 2, 99, 7)]);
        assert!(
            links.iter().all(|&(node, ..)| node != 30 && node != 50),
            "never Dilla's own playback"
        );
        assert!(AppSource::all_but_own().is_all_but_own());
        assert!(!g.sources(me).iter().any(AppSource::is_all_but_own));
    }

    /// Fix round 1, C1: a screen's sound never takes a routing or effects stream, which could carry Dilla's call back
    /// out. Not linked: a loopback node of the PipeWire daemon (its info: `node.virtual`, `node.group`,
    /// `node.link-group`, as pw-loopback's live), a daemon's stream without such props, and an effects app that captures
    /// a sink's monitor and plays it back. A game's own stream still is.
    #[test]
    fn a_screen_s_sound_skips_routing_and_effects_streams() {
        let me = std::process::id();
        let mut g = Graph {
            daemon_of: Some(|pid| pid == 7000),
            ..Graph::default()
        };
        let node_global = |g: &mut Graph, id: u32, client: &str, class: &str| {
            with(
                &props(&[("media.class", class), ("client.id", client)]),
                |get| g.global_with(id, &ObjectType::Node, get),
            );
        };
        // A game (client 20) plays.
        node_global(&mut g, 10, "20", "Stream/Output/Audio");
        with(&props(&[("application.process.id", "4000")]), |get| {
            g.node_info(10, get)
        });
        // A loopback of the PipeWire daemon (client 30).
        node_global(&mut g, 11, "30", "Stream/Output/Audio");
        with(
            &props(&[
                ("application.process.id", "7000"),
                ("node.virtual", "true"),
                ("node.group", "pw-loopback-1"),
                ("node.link-group", "loopback-1-20"),
            ]),
            |get| g.node_info(11, get),
        );
        // A filter-chain stream of the daemon without any routing prop: its process decides.
        node_global(&mut g, 12, "31", "Stream/Output/Audio");
        with(&props(&[("application.process.id", "7000")]), |get| {
            g.node_info(12, get)
        });
        // An effects app (client 40, process 8000): its capture stream (13) is fed by the speakers' monitor (sink 50),
        // and its playback stream (14) plays the result.
        node_global(&mut g, 50, "0", "Audio/Sink");
        node_global(&mut g, 13, "40", "Stream/Input/Audio");
        node_global(&mut g, 14, "40", "Stream/Output/Audio");
        with(&props(&[("application.process.id", "8000")]), |get| {
            g.node_info(14, get)
        });
        with(
            &props(&[("link.output.node", "50"), ("link.input.node", "13")]),
            |get| g.global_with(60, &ObjectType::Link, get),
        );
        // A voice app (client 41) capturing a microphone (source 51) and playing: not a re-emitter.
        node_global(&mut g, 51, "0", "Audio/Source");
        node_global(&mut g, 15, "41", "Stream/Input/Audio");
        node_global(&mut g, 16, "41", "Stream/Output/Audio");
        with(&props(&[("application.process.id", "8100")]), |get| {
            g.node_info(16, get)
        });
        with(
            &props(&[("link.output.node", "51"), ("link.input.node", "15")]),
            |get| g.global_with(61, &ObjectType::Link, get),
        );
        for (port_id, node_id) in [(1, 10), (2, 11), (3, 12), (4, 14), (5, 16)] {
            g.ports.insert(port_id, port(node_id, true, "FL"));
        }
        g.ports.insert(7, port(99, false, "FL"));
        let links = g.wanted_links(None, 99, me);
        assert_eq!(links, vec![(10, 1, 99, 7), (16, 5, 99, 7)]);
        // The effects app is a re-emitter; the voice app is not.
        assert_eq!(g.reemitting_clients(), BTreeSet::from([40]));
        // A chosen application is linked as before (the person chose it).
        assert_eq!(g.wanted_links(Some(8000), 99, me), vec![(14, 4, 99, 7)]);
        // The link that fed the effects app goes away: it plays its own sound again.
        g.remove(60);
        assert!(g.wanted_links(None, 99, me).contains(&(14, 4, 99, 7)));
    }

    /// Fix round 2, C1: any node a client owns, of any class, fed by a sink's monitor or another stream marks it a
    /// re-emitter. Not linked: an app whose own virtual `Audio/Sink` a stream plays into, playing the result through a
    /// plain output; an app with one duplex node fed by a monitor. A game is still linked.
    #[test]
    fn an_app_s_own_sink_or_duplex_node_fed_by_a_stream_marks_a_re_emitter() {
        let me = std::process::id();
        let mut g = Graph {
            daemon_of: Some(|_| false),
            ..Graph::default()
        };
        let node_global = |g: &mut Graph, id: u32, client: &str, class: &str| {
            with(
                &props(&[("media.class", class), ("client.id", client)]),
                |get| g.global_with(id, &ObjectType::Node, get),
            );
        };
        let info = |g: &mut Graph, id: u32, pid: &str| {
            with(&props(&[("application.process.id", pid)]), |get| {
                g.node_info(id, get)
            });
        };
        let link = |g: &mut Graph, id: u32, out: &str, input: &str| {
            with(
                &props(&[("link.output.node", out), ("link.input.node", input)]),
                |get| g.global_with(id, &ObjectType::Link, get),
            );
        };
        // A game (client 20) plays into the hardware sink 50 (the session manager's, client 1).
        node_global(&mut g, 10, "20", "Stream/Output/Audio");
        info(&mut g, 10, "4000");
        node_global(&mut g, 50, "1", "Audio/Sink");
        link(&mut g, 60, "10", "50");
        // A router app (client 40, process 8000): its own virtual sink 41 is fed by the game's stream, and its plain
        // output 42 plays the result.
        node_global(&mut g, 41, "40", "Audio/Sink");
        node_global(&mut g, 42, "40", "Stream/Output/Audio");
        info(&mut g, 42, "8000");
        link(&mut g, 61, "10", "41");
        // A duplex app (client 45, process 8500): one node, fed by the hardware sink's monitor, that also plays.
        node_global(&mut g, 46, "45", "Stream/Output/Audio");
        info(&mut g, 46, "8500");
        link(&mut g, 62, "50", "46");
        for (port_id, node_id) in [(1, 10), (2, 42), (3, 46)] {
            g.ports.insert(port_id, port(node_id, true, "FL"));
        }
        g.ports.insert(7, port(99, false, "FL"));
        assert_eq!(g.wanted_links(None, 99, me), vec![(10, 1, 99, 7)]);
        assert!(
            g.reemitting_clients()
                .is_superset(&BTreeSet::from([40, 45]))
        );
    }

    /// `/proc/<pid>/environ`'s `WINEPREFIX`, and Wine's loader by its file name.
    #[test]
    fn a_wine_process_is_known_by_its_loader_and_prefix() {
        assert_eq!(
            wine_prefix(b"HOME=/home/x\0WINEPREFIX=/pfx/a\0PATH=/bin\0"),
            Some("/pfx/a".to_owned())
        );
        assert_eq!(wine_prefix(b"HOME=/home/x\0NOTWINEPREFIX=/y\0"), None);
        assert!(wine_loader("wine64-preloader") && wine_loader("wine"));
        assert!(!wine_loader("firefox") && !wine_loader("winecfg"));
        // This test's own process runs no Wine code.
        let me = facts(std::process::id()).expect("our own /proc");
        assert!(!me.wine);
        assert_eq!(me.parent, parent(std::process::id()));
    }

    /// After the capture started, an invalid sample (or a stream or link error) ends it with `ended`, as the stream going
    /// away does; before, the error goes to `start`; after a drop, nothing.
    #[test]
    fn an_error_after_start_calls_ended() {
        let bad = || Err(AppAudioError::Invalid("sample"));
        assert_eq!(after_run(bad(), true, false), AfterRun::Ended);
        assert_eq!(after_run(Ok(()), true, false), AfterRun::Ended);
        assert_eq!(
            after_run(bad(), false, false),
            AfterRun::Refused(AppAudioError::Invalid("sample"))
        );
        assert_eq!(after_run(bad(), true, true), AfterRun::Stopped);
        assert_eq!(after_run(Ok(()), true, true), AfterRun::Stopped);
    }

    /// One source per process, named by its first stream; Dilla's own process (this test's) left out.
    #[test]
    fn sources_are_one_per_process_without_dilla() {
        let me = std::process::id();
        let mut g = Graph::default();
        g.nodes.insert(10, node(105, 4000, "Late"));
        g.nodes.insert(11, node(101, 4000, "Music"));
        g.nodes.insert(12, node(102, me, "Dilla"));
        g.nodes.insert(13, node(103, 0, "No pid"));
        let s = g.sources(me);
        assert_eq!(
            s,
            vec![AppSource {
                serial: 101,
                pid: 4000,
                label: "Music".to_owned()
            }]
        );
    }
}
