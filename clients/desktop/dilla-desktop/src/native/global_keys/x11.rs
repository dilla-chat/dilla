//! The X11 observer (D4): XInput2 raw key events on the root window, which any X client may read, on a connection and a
//! thread of its own. Nothing is grabbed: every key still reaches the window that has the focus. Each event's key code is
//! read through the server's keyboard mapping (the keysym of its first column, as the layout's unshifted key) and fed to
//! the [`Matcher`] right there; only the bound actions' edges leave the thread. The mapping is read again when the server
//! says it changed (`MappingNotify`). Nothing is logged.
//!
//! The connection is made on the observer's thread (review M2: the UI thread never waits on the X server). When the
//! observer ends, every action still pressed is released; when it ends on its own (the X connection lost, no XInput2)
//! the actions are reported unsupported, so push to talk is never left held and the rows say so (review I2).

use std::os::fd::{AsRawFd as _, RawFd};
use std::sync::{Arc, Mutex};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use super::{
    Backend, Event, Events, Generation, Matcher, Registration, Unsupported, VoiceAction, VoiceKeys,
};

/// XInput2's `XIAllMasterDevices`: the master keyboard's events, once each (a slave's would come twice).
const ALL_MASTER_DEVICES: u16 = 1;

/// The observer's thread, as [`X11::clear`] reaches it: the socket it reads (so a stop can end its blocking read) and
/// whether it was stopped (so its end is not reported as a failure).
#[derive(Default)]
struct Shared {
    fd: Option<RawFd>,
    stopped: bool,
}

type Running = Arc<Mutex<Shared>>;

fn lock(running: &Running) -> std::sync::MutexGuard<'_, Shared> {
    running
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub struct X11 {
    events: Events,
    running: Option<Running>,
}

impl X11 {
    pub fn new(events: Events) -> Self {
        Self {
            events,
            running: None,
        }
    }
}

/// The keysyms of the server's keyboard mapping: the first column of each key code from `min` on.
struct Mapping {
    min: u32,
    per: usize,
    keysyms: Vec<u32>,
}

impl Mapping {
    fn read(conn: &RustConnection) -> Option<Self> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = conn
            .get_keyboard_mapping(min, max - min + 1)
            .ok()?
            .reply()
            .ok()?;
        Some(Self {
            min: u32::from(min),
            per: usize::from(reply.keysyms_per_keycode),
            keysyms: reply.keysyms,
        })
    }

    fn keysym(&self, code: u32) -> u32 {
        code.checked_sub(self.min)
            .and_then(|i| self.keysyms.get(usize::try_from(i).ok()? * self.per))
            .copied()
            .unwrap_or(0)
    }
}

/// Connects, asks for XInput 2.2 and selects raw key events on the root window.
fn observe() -> Option<(RustConnection, Mapping)> {
    let (conn, screen) = x11rb::connect(None).ok()?;
    let version = conn.xinput_xi_query_version(2, 2).ok()?.reply().ok()?;
    // Raw events reach a client that grabs nothing from XInput 2.1 on.
    if (version.major_version, version.minor_version) < (2, 1) {
        return None;
    }
    let root = conn.setup().roots.get(screen)?.root;
    conn.xinput_xi_select_events(
        root,
        &[xinput::EventMask {
            deviceid: ALL_MASTER_DEVICES,
            mask: vec![xinput::XIEventMask::RAW_KEY_PRESS | xinput::XIEventMask::RAW_KEY_RELEASE],
        }],
    )
    .ok()?
    .check()
    .ok()?;
    let mapping = Mapping::read(&conn)?;
    Some((conn, mapping))
}

/// The actions unsupported: the observer could not start, or ended on its own.
fn failed(actions: &[VoiceAction], generation: Generation) -> Event {
    Event::Registered(
        generation,
        actions
            .iter()
            .map(|a| (*a, Registration::Unsupported(Unsupported::NoBackend)))
            .collect(),
    )
}

/// The thread: connects, then reads events until the connection ends ([`X11::clear`] shuts its socket down).
fn run(
    mut matcher: Matcher,
    actions: Vec<VoiceAction>,
    generation: Generation,
    events: Events,
    running: Running,
) {
    let Some((conn, mut mapping)) = observe() else {
        if !lock(&running).stopped {
            let _ = events.send(failed(&actions, generation));
        }
        return;
    };
    {
        let mut shared = lock(&running);
        if shared.stopped {
            return;
        }
        shared.fd = Some(conn.stream().as_raw_fd());
    }
    let mut out = Vec::new();
    while let Ok(event) = conn.wait_for_event() {
        let (e, down) = match event {
            XEvent::XinputRawKeyPress(e) => (e, true),
            XEvent::XinputRawKeyRelease(e) => (e, false),
            XEvent::MappingNotify(e) => {
                if e.request == xproto::Mapping::KEYBOARD
                    && let Some(m) = Mapping::read(&conn)
                {
                    mapping = m;
                }
                continue;
            }
            _ => continue,
        };
        let repeat = u32::from(e.flags) & u32::from(xinput::KeyEventFlags::KEY_REPEAT) != 0;
        matcher.feed(e.detail, mapping.keysym(e.detail), down, repeat, &mut out);
        // The app is gone when its end of the channel is: the observer stops.
        if out
            .drain(..)
            .any(|(action, edge)| events.send(Event::Key(action, edge)).is_err())
        {
            break;
        }
    }
    // Whatever ended it, nothing stays pressed.
    matcher.release_all(&mut out);
    for (action, edge) in out.drain(..) {
        let _ = events.send(Event::Key(action, edge));
    }
    // The socket is closed with the connection while `clear` cannot reach for it.
    let mut shared = lock(&running);
    if !shared.stopped {
        let _ = events.send(failed(&actions, generation));
    }
    shared.fd = None;
    drop(conn);
}

impl Backend for X11 {
    fn register(
        &mut self,
        keys: &VoiceKeys,
        generation: Generation,
    ) -> Vec<(VoiceAction, Registration)> {
        self.clear();
        let actions: Vec<VoiceAction> = super::bound_actions(keys).map(|(a, _)| a).collect();
        let running: Running = Arc::default();
        let (matcher, events, r, a) = (
            Matcher::new(keys),
            self.events.clone(),
            running.clone(),
            actions.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("dilla-global-keys".into())
            .spawn(move || run(matcher, a, generation, events, r));
        if spawned.is_err() {
            return actions
                .into_iter()
                .map(|a| (a, Registration::Unsupported(Unsupported::NoBackend)))
                .collect();
        }
        self.running = Some(running);
        // Observing needs no permission: the actions work unless the thread reports otherwise.
        actions
            .into_iter()
            .map(|a| (a, Registration::Active))
            .collect()
    }

    #[allow(unsafe_code)]
    fn clear(&mut self) {
        let Some(running) = self.running.take() else {
            return;
        };
        let mut shared = lock(&running);
        shared.stopped = true;
        if let Some(fd) = shared.fd {
            // SAFETY: the thread closes this socket only after taking the same lock (`run`), so while it is held here the
            // descriptor is still the observer's own; shutting it down ends the thread's blocking read.
            unsafe {
                libc::shutdown(fd, libc::SHUT_RDWR);
            }
        }
    }
}

impl Drop for X11 {
    fn drop(&mut self) {
        self.clear();
    }
}
