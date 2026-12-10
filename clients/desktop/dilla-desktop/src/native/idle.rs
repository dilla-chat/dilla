//! Presence follows the computer (alpha.30 Task 20, Jonas 2026-12-10): someone is active while the computer has had
//! input in the last minutes, anywhere and not only in Dilla, or while they are in a call. [`system_idle`] asks the OS
//! how long ago the last input was; [`should_report`] decides from that, the call and this window's own input whether
//! the instance reports activity (op 57) on its 30 s poll (`app.rs`).
//!
//! Per platform: Windows `GetLastInputInfo`, macOS CoreGraphics' HID event source, X11's screensaver extension, and
//! on Wayland the compositor's ext-idle-notify-v1 watch (KDE refuses the freedesktop `GetSessionIdleTime` call there),
//! then D-Bus (`org.freedesktop.ScreenSaver`, GNOME's `org.gnome.Mutter.IdleMonitor`).
//!
//! The probe reads only a duration. The server learns nothing new: it already receives op 57.

use std::time::Duration;

/// How often an instance polls, and so the most it reports from the poll.
pub const POLL: Duration = Duration::from_secs(30);
/// Input (anywhere, or in the window when the OS cannot say) this recent counts as being here.
pub const RECENT_INPUT: Duration = Duration::from_secs(60);

/// Whether the poll reports activity: recent input anywhere on the computer, or a call. When the OS cannot say how long
/// the computer has been idle, input in this window stands in for it.
pub fn should_report(
    idle: Option<Duration>,
    in_call: bool,
    window_input_ago: Option<Duration>,
) -> bool {
    if in_call {
        return true;
    }
    match idle {
        Some(idle) => idle < RECENT_INPUT,
        None => window_input_ago.is_some_and(|ago| ago < RECENT_INPUT),
    }
}

/// Each probe gets this long; a slow or hung one counts as "the OS cannot say".
const PROBE_BOUND: Duration = Duration::from_secs(1);

/// The time since the last input anywhere on the computer, or `None` if the OS can't say (no probe for this desktop, or
/// it took longer than 1 s). It blocks for at most 1 s, so callers run it off the UI thread.
///
/// The probe runs on its own short-lived thread. One probe at a time: while an earlier one still hangs, the next call
/// answers `None` at once instead of piling up threads.
pub fn system_idle() -> Option<Duration> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::AcqRel) {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new()
        .name("idle-probe".into())
        .spawn(move || {
            let idle = platform::probe();
            RUNNING.store(false, Ordering::Release);
            let _ = tx.send(idle);
        });
    if spawned.is_err() {
        RUNNING.store(false, Ordering::Release);
        return None;
    }
    rx.recv_timeout(PROBE_BOUND).ok().flatten()
}

/// Says once per run that a platform's probe gave no answer (never a path, a name or a bus address).
fn unavailable(probe: &str) {
    use std::sync::Mutex;
    static SAID: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let Ok(mut said) = SAID.lock() else { return };
    if said.iter().any(|s| s == probe) {
        return;
    }
    said.push(probe.to_owned());
    log::info!("presence: the {probe} idle probe gave no answer; window input stands in for it");
}

#[cfg(target_os = "linux")]
mod platform {
    use std::time::Duration;

    use super::{PROBE_BOUND, unavailable};

    /// On Wayland the X server (XWayland) sees only its own windows' input, so the compositor is asked: its
    /// ext-idle-notify watch first, then D-Bus. On X11 the screensaver extension knows, with D-Bus as the fallback.
    pub fn probe() -> Option<Duration> {
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return wayland::idle().or_else(dbus);
        }
        x11().or_else(dbus)
    }

    /// ext-idle-notify-v1 (KDE, wlroots compositors, GNOME 48 and later). It only says "no input for N ms since the
    /// watch was made", so one watch lives for the whole run on its own thread, at a 10 s grain: under 10 s since the
    /// last input reads as zero, and after that the idle time is 10 s plus the time since the compositor said idle.
    mod wayland {
        use std::sync::{Arc, Mutex, OnceLock};
        use std::time::{Duration, Instant};

        use wayland_client::globals::{GlobalListContents, registry_queue_init};
        use wayland_client::protocol::{wl_registry, wl_seat};
        use wayland_client::{Connection, Dispatch, Proxy as _, QueueHandle};
        use wayland_protocols::ext::idle_notify::v1::client::{
            ext_idle_notification_v1, ext_idle_notifier_v1,
        };

        const GRAIN: Duration = Duration::from_secs(10);

        #[derive(Default)]
        struct Seen {
            /// The watch's thread still runs (the compositor connection is up).
            live: bool,
            /// When the compositor said the seat went idle (`GRAIN` after the last input); `None` while it is in use.
            idled_at: Option<Instant>,
        }

        struct Watch(Arc<Mutex<Seen>>);

        static WATCH: OnceLock<Option<Arc<Mutex<Seen>>>> = OnceLock::new();

        pub fn idle() -> Option<Duration> {
            let seen = WATCH.get_or_init(start).as_ref()?.lock().ok()?;
            if !seen.live {
                return None;
            }
            Some(
                seen.idled_at
                    .map_or(Duration::ZERO, |at| GRAIN + at.elapsed()),
            )
        }

        /// Connects, binds the seat and the notifier, and makes the watch; `None` (said once) when the compositor
        /// has no ext-idle-notify.
        fn start() -> Option<Arc<Mutex<Seen>>> {
            let shared = (|| {
                let conn = Connection::connect_to_env().ok()?;
                let (globals, mut queue) = registry_queue_init::<Watch>(&conn).ok()?;
                let qh = queue.handle();
                let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=1, ()).ok()?;
                let notifier: ext_idle_notifier_v1::ExtIdleNotifierV1 =
                    globals.bind(&qh, 1..=2, ()).ok()?;
                let grain = GRAIN.as_millis() as u32;
                // Version 2 counts only input, not a video's idle inhibitor: presence is about the person.
                let notification = if notifier.version() >= 2 {
                    notifier.get_input_idle_notification(grain, &seat, &qh, ())
                } else {
                    notifier.get_idle_notification(grain, &seat, &qh, ())
                };
                let shared = Arc::new(Mutex::new(Seen {
                    live: true,
                    idled_at: None,
                }));
                let mut watch = Watch(shared.clone());
                queue.roundtrip(&mut watch).ok()?;
                std::thread::Builder::new()
                    .name("idle-watch".into())
                    .spawn(move || {
                        let _held = (seat, notifier, notification, conn);
                        while queue.blocking_dispatch(&mut watch).is_ok() {}
                        if let Ok(mut seen) = watch.0.lock() {
                            seen.live = false;
                        }
                        super::unavailable("Wayland");
                    })
                    .ok()?;
                Some(shared)
            })();
            if shared.is_none() {
                super::unavailable("Wayland");
            }
            shared
        }

        impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, ()> for Watch {
            fn event(
                state: &mut Self,
                _: &ext_idle_notification_v1::ExtIdleNotificationV1,
                event: ext_idle_notification_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                let Ok(mut seen) = state.0.lock() else { return };
                match event {
                    ext_idle_notification_v1::Event::Idled => seen.idled_at = Some(Instant::now()),
                    ext_idle_notification_v1::Event::Resumed => seen.idled_at = None,
                    _ => {}
                }
            }
        }

        impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Watch {
            fn event(
                _: &mut Self,
                _: &wl_registry::WlRegistry,
                _: wl_registry::Event,
                _: &GlobalListContents,
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<wl_seat::WlSeat, ()> for Watch {
            fn event(
                _: &mut Self,
                _: &wl_seat::WlSeat,
                _: wl_seat::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<ext_idle_notifier_v1::ExtIdleNotifierV1, ()> for Watch {
            fn event(
                _: &mut Self,
                _: &ext_idle_notifier_v1::ExtIdleNotifierV1,
                _: ext_idle_notifier_v1::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    }

    fn x11() -> Option<Duration> {
        use x11rb::connection::Connection as _;
        use x11rb::protocol::screensaver::ConnectionExt as _;
        let answer = (|| {
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots.get(screen)?.root;
            let reply = conn.screensaver_query_info(root).ok()?.reply().ok()?;
            Some(Duration::from_millis(u64::from(reply.ms_since_user_input)))
        })();
        if answer.is_none() {
            unavailable("X11");
        }
        answer
    }

    /// KDE (and the freedesktop screensaver interface), then GNOME's Mutter. Both answer milliseconds.
    fn dbus() -> Option<Duration> {
        let answer = (|| {
            let conn = zbus::blocking::connection::Builder::session()
                .ok()?
                .method_timeout(PROBE_BOUND)
                .build()
                .ok()?;
            let ask = |dest: &str, path: &str, iface: &str, method: &str| -> Option<u64> {
                let reply = conn
                    .call_method(Some(dest), path, Some(iface), method, &())
                    .ok()?;
                reply
                    .body()
                    .deserialize::<u64>()
                    .ok()
                    .or_else(|| reply.body().deserialize::<u32>().ok().map(u64::from))
            };
            ask(
                "org.freedesktop.ScreenSaver",
                "/org/freedesktop/ScreenSaver",
                "org.freedesktop.ScreenSaver",
                "GetSessionIdleTime",
            )
            .or_else(|| {
                ask(
                    "org.gnome.Mutter.IdleMonitor",
                    "/org/gnome/Mutter/IdleMonitor/Core",
                    "org.gnome.Mutter.IdleMonitor",
                    "GetIdletime",
                )
            })
            .map(Duration::from_millis)
        })();
        if answer.is_none() {
            unavailable("D-Bus");
        }
        answer
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::time::Duration;

    #[allow(unsafe_code)]
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        /// `CGEventSourceSecondsSinceLastEventType(CGEventSourceStateID, CGEventType) -> CFTimeInterval`.
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
    }

    /// `kCGEventSourceStateHIDSystemState`: input from the hardware, whichever app had it.
    const HID_SYSTEM_STATE: i32 = 1;
    /// `kCGAnyInputEventType` (`~0`).
    const ANY_INPUT: u32 = !0;

    pub fn probe() -> Option<Duration> {
        // SAFETY: a pure query with two plain integers by value; it returns a double and keeps no pointer.
        #[allow(unsafe_code)]
        let secs = unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) };
        let answer = Duration::try_from_secs_f64(secs).ok();
        if answer.is_none() {
            super::unavailable("macOS");
        }
        answer
    }
}

#[cfg(windows)]
mod platform {
    use std::time::Duration;

    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};

    pub fn probe() -> Option<Duration> {
        let mut info = LASTINPUTINFO {
            cbSize: size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        // SAFETY: `info` is a live, writable LASTINPUTINFO with `cbSize` set, as GetLastInputInfo requires; the call
        // only writes `dwTime` and keeps no pointer.
        #[allow(unsafe_code)]
        let ok = unsafe { GetLastInputInfo(&mut info) } != 0;
        if !ok {
            super::unavailable("Windows");
            return None;
        }
        // SAFETY: no arguments, no pointers: it reads the tick count.
        #[allow(unsafe_code)]
        let now = unsafe { GetTickCount() };
        // Both are 32-bit millisecond ticks that wrap every 49.7 days; the wrapping difference is still right.
        Some(Duration::from_millis(u64::from(
            now.wrapping_sub(info.dwTime),
        )))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    pub fn probe() -> Option<std::time::Duration> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECS: fn(u64) -> Duration = Duration::from_secs;

    #[test]
    fn input_elsewhere_keeps_you_online() {
        assert!(should_report(Some(SECS(5)), false, None));
        assert!(should_report(Some(SECS(59)), false, Some(SECS(600))));
        assert!(!should_report(Some(SECS(60)), false, None));
    }

    #[test]
    fn a_call_keeps_you_online_with_no_input() {
        assert!(should_report(Some(SECS(3600)), true, None));
        assert!(should_report(None, true, None));
    }

    #[test]
    fn no_input_and_no_call_lets_you_go_idle() {
        assert!(!should_report(Some(SECS(600)), false, None));
        // The OS knows: an old window input does not override it, and neither does a recent one it already counted.
        assert!(!should_report(Some(SECS(600)), false, Some(SECS(700))));
    }

    /// A hands-on check of this machine's probe: `cargo test -p dilla-desktop --lib idle::tests::probe_answers --
    /// --ignored --nocapture` prints only the duration (or that there is none), now and again 12 s later: without input
    /// meanwhile the second is over 10 s (Wayland's watch starts at zero).
    #[test]
    #[ignore = "asks this machine's OS; run by hand"]
    fn probe_answers() {
        println!("system_idle() = {:?}", system_idle());
        std::thread::sleep(SECS(12));
        println!("system_idle() 12 s later = {:?}", system_idle());
    }

    #[test]
    fn unknown_system_idle_falls_back_to_window_input() {
        assert!(should_report(None, false, Some(SECS(10))));
        assert!(!should_report(None, false, Some(SECS(61))));
        assert!(!should_report(None, false, None));
    }
}
