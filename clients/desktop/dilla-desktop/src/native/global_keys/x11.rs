//! The X11 observer (D4): XInput2 raw key events on the root window, which any X client may read, on a connection and a
//! thread of its own. Nothing is grabbed: every key still reaches the window that has the focus. Each event's key code is
//! read through XKB's key map as the unshifted keysym of the layout group in use ([`GroupMap`], spec §4) and fed to the
//! [`Matcher`] right there; only the bound actions' edges leave the thread. The chords are mapped again when the group
//! changes (XKB `StateNotify`) or the key map does (`NewKeyboardNotify`, `MapNotify`, `MappingNotify`): what was pressed
//! is released, and a chord whose key the layout in use does not have is reported [`Unsupported::NotOnLayout`]. Nothing
//! is logged: no key, keysym, chord or layout.
//!
//! A chord's character that no key of the group in use types unshifted is matched at the key where a US keyboard has it
//! (Jonas 2026-12-01, "Fall back to key position": Ctrl+Shift+M on Russian, Ctrl+1 on AZERTY): XKB's key code there is
//! the evdev code plus 8, and the evdev code of an ANSI key is its PC scan code ([`super::us_key`]). The chord takes
//! whatever keysym the group has on that key, so the key events keep being read one way. Every current X server (the
//! evdev and libinput drivers, Xwayland) numbers keys so, and the old `xfree86` key codes agree for these main-block
//! keys (the scan code plus 8 there too); they differ only on keys the table does not hold.
//!
//! The connection is made on the observer's thread (review M2: the UI thread never waits on the X server). When the
//! observer ends, every action still pressed is released; when it ends on its own (the X connection lost, no XInput2)
//! the actions are reported unsupported, so push to talk is never left held and the rows say so (review I2).

use std::os::fd::{AsRawFd as _, RawFd};
use std::sync::{Arc, Mutex};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xinput::{self, ConnectionExt as _};
use x11rb::protocol::xkb::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use super::{
    Backend, Edge, Event, Events, Generation, KeyAt, Matcher, Registration, Unsupported,
    VoiceAction, VoiceKeys, answer, modifier_of,
};

/// XKB's key code of an evdev key code, or of a main-block key's PC scan code (evdev, libinput and `xfree86` add 8).
const EVDEV_OFFSET: u32 = 8;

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

/// XKB's most groups (layouts) on one key.
const GROUPS: usize = 4;

/// The keyboard's layout groups, as XKB maps them: for each key code from `min` on, `per` keysyms, the unshifted
/// (level 0) keysym of each group, 0 where the key has no such group.
#[derive(PartialEq, Eq)]
struct GroupMap {
    min: u32,
    per: usize,
    keysyms: Vec<u32>,
}

impl GroupMap {
    /// The core keyboard's key symbols, through XKB (`GetMap`), each group's level 0.
    fn read(conn: &RustConnection) -> Option<Self> {
        let reply = conn
            .xkb_get_map(
                xkb::ID::USE_CORE_KBD.into(),
                xkb::MapPart::KEY_SYMS,
                xkb::MapPart::from(0u16),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                xkb::VMod::from(0u16),
                0,
                0,
                0,
                0,
                0,
                0,
            )
            .ok()?
            .reply()
            .ok()?;
        let keys = reply.map.syms_rtrn?;
        let mut keysyms = vec![0; keys.len() * GROUPS];
        for (i, key) in keys.iter().enumerate() {
            let width = usize::from(key.width);
            let groups = usize::from(key.group_info & 0x0f).min(GROUPS);
            for g in 0..groups {
                keysyms[i * GROUPS + g] = key.syms.get(g * width).copied().unwrap_or(0);
            }
        }
        Some(Self {
            min: u32::from(reply.first_key_sym),
            per: GROUPS,
            keysyms,
        })
    }

    /// The unshifted keysym of key `code` in `group`, or of its first group where the key has fewer groups (0: no key).
    fn keysym(&self, code: u32, group: u8) -> u32 {
        let Some(base) = code
            .checked_sub(self.min)
            .and_then(|i| usize::try_from(i).ok())
            .and_then(|i| i.checked_mul(self.per))
        else {
            return 0;
        };
        let at = |g: usize| {
            (g < self.per)
                .then(|| self.keysyms.get(base + g).copied())
                .flatten()
                .filter(|v| *v != 0)
        };
        at(usize::from(group)).or_else(|| at(0)).unwrap_or(0)
    }

    /// Whether some key types `keysym` unshifted in `group` (Shift and AltGr levels do not count: such chords are
    /// refused when captured, `ptt.rs`).
    fn types(&self, keysym: u32, group: u8) -> bool {
        let keys = self.keysyms.len() / self.per.max(1);
        keysym != 0
            && (0..keys)
                .filter_map(|i| u32::try_from(i).ok())
                .any(|i| self.keysym(self.min + i, group) == keysym)
    }
}

/// The layout seam ([`Matcher::with`]'s `key_of`): a chord's key as its keysym, when a key of `group` types it;
/// otherwise the keysym `group` has at the character's US key (Jonas 2026-12-01; see the module's comment). `None`
/// when neither is there: the chord is not on the layout.
fn key_of(map: &GroupMap, group: u8) -> impl Fn(&str) -> Option<KeyAt> + '_ {
    move |key| {
        super::keysym(key)
            .map(|(value, _)| value)
            .filter(|value| map.types(*value, group))
            .map(KeyAt::Char)
            .or_else(|| {
                let us = super::us_key(key)?;
                Some(map.keysym(us.scan + EVDEV_OFFSET, group))
                    .filter(|value| *value != 0)
                    .map(KeyAt::Us)
            })
    }
}

/// The keyboard as the observer reads it: its groups and the group in use.
#[derive(PartialEq, Eq)]
struct Layout {
    map: GroupMap,
    group: u8,
}

impl Layout {
    fn read(conn: &RustConnection) -> Option<Self> {
        let state = conn
            .xkb_get_state(xkb::ID::USE_CORE_KBD.into())
            .ok()?
            .reply()
            .ok()?;
        Some(Self {
            map: GroupMap::read(conn)?,
            group: u8::from(state.group),
        })
    }
}

/// Connects, asks for XInput 2.2 and XKB, selects raw key events on the root window and the keyboard's group and map
/// changes.
fn observe() -> Option<(RustConnection, Layout)> {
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
    let xkb = conn.xkb_use_extension(1, 0).ok()?.reply().ok()?;
    if !xkb.supported {
        return None;
    }
    // The group in use (StateNotify, its group only), a new keyboard and a changed key map: the chords are mapped again.
    let group = xkb::StatePart::GROUP_STATE;
    conn.xkb_select_events(
        xkb::ID::USE_CORE_KBD.into(),
        xkb::EventType::from(0u16),
        xkb::EventType::NEW_KEYBOARD_NOTIFY | xkb::EventType::MAP_NOTIFY,
        xkb::MapPart::KEY_SYMS,
        xkb::MapPart::KEY_SYMS,
        &xkb::SelectEventsAux::new().state_notify(xkb::SelectEventsAuxStateNotify {
            affect_state: group,
            state_details: group,
        }),
    )
    .ok()?
    .check()
    .ok()?;
    let layout = Layout::read(&conn)?;
    Some((conn, layout))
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

/// Whether XInput2 marks a key event as auto-repeat.
fn repeated(flags: xinput::KeyEventFlags) -> bool {
    u32::from(flags) & u32::from(xinput::KeyEventFlags::KEY_REPEAT) != 0
}

/// Sends the edges in `out`; false when the app is gone (its end of the channel is).
fn send_edges(out: &mut Vec<(VoiceAction, Edge)>, events: &Events) -> bool {
    !out.drain(..)
        .any(|(action, edge)| events.send(Event::Key(action, edge)).is_err())
}

/// The thread: connects, then reads events until the connection ends ([`X11::clear`] shuts its socket down).
fn run(
    keys: VoiceKeys,
    actions: Vec<VoiceAction>,
    generation: Generation,
    events: Events,
    running: Running,
) {
    let Some((conn, mut layout)) = observe() else {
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
    let mut matcher = Matcher::with(&keys, key_of(&layout.map, layout.group), modifier_of, false);
    // `register` answered every action active; a chord not on the layout in use is said so (spec §4).
    let mut answered: Vec<(VoiceAction, Registration)> =
        actions.iter().map(|a| (*a, Registration::Active)).collect();
    let mut out = Vec::new();
    let mut changed = true;
    loop {
        if changed {
            changed = false;
            if !answer(
                matcher.registrations(&actions),
                &mut answered,
                generation,
                &events,
            ) {
                break;
            }
        }
        let Ok(event) = conn.wait_for_event() else {
            break;
        };
        let key = match event {
            XEvent::XinputRawKeyPress(e) => Some((e.detail, true, repeated(e.flags))),
            XEvent::XinputRawKeyRelease(e) => Some((e.detail, false, repeated(e.flags))),
            // The group in use changed (a layout switch): the chords are mapped again.
            XEvent::XkbStateNotify(e) => {
                if u8::from(e.group) != layout.group {
                    layout.group = u8::from(e.group);
                    changed = true;
                }
                None
            }
            // A new keyboard or a changed key map: read again, and mapped again only when the layout differs (a held push
            // to talk is let go by a real change only).
            XEvent::XkbNewKeyboardNotify(_)
            | XEvent::XkbMapNotify(_)
            | XEvent::MappingNotify(_) => {
                if let Some(read) = Layout::read(&conn)
                    && read != layout
                {
                    layout = read;
                    changed = true;
                }
                None
            }
            _ => continue,
        };
        if changed {
            // Every pressed action is released (Review Focus 4: no microphone left open); held modifiers stay known.
            matcher.relayout(&keys, key_of(&layout.map, layout.group), &mut out);
        } else if let Some((code, down, repeat)) = key {
            matcher.feed(
                code,
                layout.map.keysym(code, layout.group),
                down,
                repeat,
                &mut out,
            );
        }
        // The app is gone when its end of the channel is: the observer stops.
        if !send_edges(&mut out, &events) {
            break;
        }
    }
    // Whatever ended it, nothing stays pressed.
    matcher.release_all(&mut out);
    let _ = send_edges(&mut out, &events);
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
        let (keys, events, r, a) = (
            keys.clone(),
            self.events.clone(),
            running.clone(),
            actions.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("dilla-global-keys".into())
            .spawn(move || run(keys, a, generation, events, r));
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

#[cfg(test)]
mod tests {
    use super::*;

    // Key codes of a test keyboard with two groups (US, then a Swedish-like one).
    const CTRL_L: u32 = 37;
    const D: u32 = 40;
    const SEMICOLON_KEY: u32 = 47;
    const M: u32 = 58;

    /// A two-group key map: `semicolon` in group 0 is `odiaeresis` in group 1; Ctrl and m have one group only.
    fn map() -> GroupMap {
        let min = 8;
        let per = 2;
        let mut keysyms = vec![0; (64 - min) * per];
        let mut set = |code: u32, groups: &[u32]| {
            let base = (code as usize - min) * per;
            keysyms[base..base + groups.len()].copy_from_slice(groups);
        };
        set(CTRL_L, &[0xffe3]);
        set(D, &[0x64, 0x64]);
        set(SEMICOLON_KEY, &[0x3b, 0xf6]);
        set(M, &[0x6d]);
        GroupMap {
            min: min as u32,
            per,
            keysyms,
        }
    }

    fn keys(mute: &str) -> VoiceKeys {
        VoiceKeys {
            mute: mute.into(),
            ..VoiceKeys::default()
        }
    }

    fn matcher(keys: &VoiceKeys, map: &GroupMap, group: u8) -> Matcher {
        Matcher::with(keys, key_of(map, group), modifier_of, false)
    }

    fn feed(
        m: &mut Matcher,
        map: &GroupMap,
        group: u8,
        code: u32,
        down: bool,
    ) -> Vec<(VoiceAction, Edge)> {
        let mut out = Vec::new();
        m.feed(code, map.keysym(code, group), down, false, &mut out);
        out
    }

    /// Spec §4: the keysym of the group in use is matched, not only the first group's.
    #[test]
    fn the_current_group_s_keysym_matches() {
        let map = map();
        let keys = keys("ctrl-ö");
        // The first group has no 'ö': mute is not on the layout.
        let mut m = matcher(&keys, &map, 0);
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        // The second group has it on keycode 47.
        let mut out = Vec::new();
        m.relayout(&keys, key_of(&map, 1), &mut out);
        assert!(m.unmapped().is_empty());
        assert_eq!(map.keysym(SEMICOLON_KEY, 1), 0xf6);
        assert!(
            feed(&mut m, &map, 1, CTRL_L, true).is_empty(),
            "Ctrl falls back to its one group"
        );
        assert_eq!(
            feed(&mut m, &map, 1, SEMICOLON_KEY, true),
            [(VoiceAction::Mute, Edge::Pressed)]
        );
    }

    /// Spec §4: a group switch maps the chords again: "ctrl-;" works in the first group and is not on the second.
    #[test]
    fn a_group_switch_remaps() {
        let map = map();
        let keys = keys("ctrl-;");
        let mut m = matcher(&keys, &map, 0);
        assert!(m.unmapped().is_empty());
        assert!(feed(&mut m, &map, 0, CTRL_L, true).is_empty());
        assert_eq!(
            feed(&mut m, &map, 0, SEMICOLON_KEY, true),
            [(VoiceAction::Mute, Edge::Pressed)]
        );
        assert_eq!(
            feed(&mut m, &map, 0, SEMICOLON_KEY, false),
            [(VoiceAction::Mute, Edge::Released)]
        );
        let mut out = Vec::new();
        m.relayout(&keys, key_of(&map, 1), &mut out);
        // No key of the second group types ';': it keeps its US key (Jonas 2026-12-01), which types 'ö' there.
        assert!(m.unmapped().is_empty());
        assert!(feed(&mut m, &map, 1, SEMICOLON_KEY, false).is_empty());
        assert_eq!(
            feed(&mut m, &map, 1, SEMICOLON_KEY, true),
            [(VoiceAction::Mute, Edge::Pressed)]
        );
    }

    /// A key map of `per` groups from `(key code, the groups' level-0 keysyms)`.
    fn map_of(per: usize, keys: &[(u32, &[u32])]) -> GroupMap {
        let min = 8;
        let mut keysyms = vec![0; (64 - min) * per];
        for (code, groups) in keys {
            let base = (*code as usize - min) * per;
            keysyms[base..base + groups.len()].copy_from_slice(groups);
        }
        GroupMap {
            min: min as u32,
            per,
            keysyms,
        }
    }

    /// Jonas 2026-12-01 ("Fall back to key position"): Ctrl+Shift+M works on a Cyrillic group at the US M key, Ctrl+1
    /// on an AZERTY group at the US 1 key; a Swedish group's 'å' is read by its character; 'å' on the US group is not
    /// on the layout.
    #[test]
    fn a_character_off_the_layout_keeps_its_us_key_on_x11() {
        const SHIFT_L: u32 = 50;
        const ONE: u32 = 10;
        const BRACKET_LEFT: u32 = 34;
        // Groups: US, Cyrillic (ь on the M key), AZERTY (& on the 1 key), Swedish (å on the [ key).
        let map = map_of(
            4,
            &[
                (CTRL_L, &[0xffe3]),
                (SHIFT_L, &[0xffe1]),
                // Deafen's default key, so only mute's chord is in question.
                (D, &[0x64]),
                (M, &[0x6d, 0x6f8, 0x2c, 0x6d]),
                (ONE, &[0x31, 0x31, 0x26, 0x31]),
                (BRACKET_LEFT, &[0x5b, 0x6c8, 0x2c6, 0xe5]),
            ],
        );
        let pressed = |chord: &str, group: u8, held: &[u32], code: u32| {
            let mut m = matcher(&keys(chord), &map, group);
            let mut out = Vec::new();
            for h in held {
                out.extend(feed(&mut m, &map, group, *h, true));
            }
            out.extend(feed(&mut m, &map, group, code, true));
            out == [(VoiceAction::Mute, Edge::Pressed)]
        };
        assert!(
            pressed("ctrl-shift-m", 1, &[CTRL_L, SHIFT_L], M),
            "Cyrillic"
        );
        assert!(pressed("ctrl-1", 2, &[CTRL_L], ONE), "AZERTY");
        assert!(pressed("ctrl-å", 3, &[CTRL_L], BRACKET_LEFT), "Swedish");
        let m = matcher(&keys("ctrl-å"), &map, 0);
        assert_eq!(m.unmapped(), [VoiceAction::Mute]);
        assert_eq!(
            m.registrations(&[VoiceAction::Mute]),
            [(
                VoiceAction::Mute,
                Registration::Unsupported(Unsupported::NotOnLayout)
            )]
        );
    }
}
