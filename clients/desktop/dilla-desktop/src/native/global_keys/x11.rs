//! The X11 observer (D4): XInput2 raw key events on the root window, which any X client may read, on a connection and a
//! thread of its own. Nothing is grabbed: every key still reaches the window that has the focus. Each event's key code is
//! read through the server's keyboard mapping (the keysym of its first column, as the layout's unshifted key) and fed to
//! the [`Matcher`] right there; only the bound actions' edges leave the thread. The mapping is read again when the server
//! says it changed (`MappingNotify`). Nothing is logged.

use std::os::fd::{AsRawFd as _, RawFd};
use std::sync::{Arc, Mutex};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use super::{Backend, Event, Events, Matcher, Registration, Unsupported, VoiceAction, VoiceKeys};

/// XInput2's `XIAllMasterDevices`: the master keyboard's events, once each (a slave's would come twice).
const ALL_MASTER_DEVICES: u16 = 1;

/// The observer's thread, while it runs: the socket it reads, so [`X11::clear`] can end its blocking read.
type Running = Arc<Mutex<Option<RawFd>>>;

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

/// The thread: reads events until the connection ends ([`X11::clear`] shuts its socket down).
fn run(
    conn: RustConnection,
    mut mapping: Mapping,
    mut matcher: Matcher,
    events: Events,
    running: Running,
) {
    let mut out = Vec::new();
    while let Ok(event) = conn.wait_for_event() {
        let (code, down) = match event {
            XEvent::XinputRawKeyPress(e) => (e.detail, true),
            XEvent::XinputRawKeyRelease(e) => (e.detail, false),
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
        matcher.feed(code, mapping.keysym(code), down, &mut out);
        // The app is gone when its end of the channel is: the observer stops.
        if out
            .drain(..)
            .any(|(action, edge)| events.send(Event::Key(action, edge)).is_err())
        {
            break;
        }
    }
    // The socket is closed with the connection while `clear` cannot reach for it.
    let mut fd = running
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *fd = None;
    drop(conn);
}

impl Backend for X11 {
    fn register(&mut self, keys: &VoiceKeys) -> Vec<(VoiceAction, Registration)> {
        self.clear();
        let actions: Vec<VoiceAction> = super::bound_actions(keys).map(|(a, _)| a).collect();
        let Some((conn, mapping)) = observe() else {
            return actions
                .into_iter()
                .map(|a| (a, Registration::Unsupported(Unsupported::NoBackend)))
                .collect();
        };
        let running: Running = Arc::new(Mutex::new(Some(conn.stream().as_raw_fd())));
        let (matcher, events, r) = (Matcher::new(keys), self.events.clone(), running.clone());
        let spawned = std::thread::Builder::new()
            .name("dilla-global-keys".into())
            .spawn(move || run(conn, mapping, matcher, events, r));
        if spawned.is_err() {
            return actions
                .into_iter()
                .map(|a| (a, Registration::Unsupported(Unsupported::NoBackend)))
                .collect();
        }
        self.running = Some(running);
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
        let fd = running
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(fd) = *fd {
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
