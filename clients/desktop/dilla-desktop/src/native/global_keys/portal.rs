//! The Wayland backend (D7): the xdg-desktop-portal GlobalShortcuts portal through `ashpd`, as Discord does. Wayland gives
//! no client the keys of other apps; the compositor owns them, shows its own dialog where the person confirms or assigns
//! the trigger, and reports `Activated`/`Deactivated` for the shortcut ids `mute`, `deafen` and `push-to-talk`.
//!
//! On its own thread and its own D-Bus connection: the app id ([`crate::window_app_id`], the desktop file's id) is
//! registered with `org.freedesktop.host.portal.Registry` first (it must come before any other portal call on the
//! connection), then a session is created and its listed shortcuts compared with the set to bind ([`super::needs_bind`]):
//! only a changed set is bound again, so the dialog shows once per change, not on every launch. The set bound is kept in
//! the device's prefs. The session ends with the connection when the switch goes off ([`Portal::clear`]).
//!
//! The parent window is not passed: GPUI does not export its Wayland surface (xdg-foreign), as `crate::print` passes none
//! either; the compositor shows its dialog on its own. Nothing is logged here.

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut, Shortcut};
use dilla_client::prefs::{GlobalKeysPrefs, Prefs};
use futures_lite::StreamExt as _;
use tokio::sync::oneshot;

/// What the session's signals say: a shortcut's press or release, or the shortcuts as the system's settings now have them.
enum Signal {
    Edge(String, Edge),
    Changed(Vec<Shortcut>),
}

use super::{
    Backend, Edge, Event, Events, Generation, Registration, Unsupported, VoiceAction, VoiceKeys,
    action_of, bound_set, needs_bind, portal_shortcuts, shortcut_id,
};
use crate::strings::t;

pub struct Portal {
    events: Events,
    device: Option<Prefs>,
    /// Dropping it ends the running session (its thread's future finishes, and the connection closes).
    stop: Option<oneshot::Sender<()>>,
}

impl Portal {
    pub fn new(events: Events, device: Option<Prefs>) -> Self {
        Self {
            events,
            device,
            stop: None,
        }
    }
}

/// Whether the portal offers GlobalShortcuts, off the UI thread: the answer comes back as [`Event::Support`].
pub fn probe(events: Events) {
    let spawned = std::thread::Builder::new()
        .name("dilla-global-keys-probe".into())
        .spawn(move || {
            let support = futures_lite::future::block_on(async {
                let conn = zbus::Connection::session()
                    .await
                    .map_err(|_| Unsupported::NoPortal)?;
                GlobalShortcuts::with_connection(conn)
                    .await
                    .map(|_| ())
                    .map_err(|_| Unsupported::NoPortal)
            });
            let _ = events.send(Event::Support(support));
        });
    if spawned.is_err() {
        log::warn!("global_keys: unsupported");
    }
}

/// The registrations of a bound (or listed) set: each wanted action's trigger as the system shows it, or refused.
fn assigned(
    wanted: &[(VoiceAction, String)],
    shortcuts: &[Shortcut],
) -> Vec<(VoiceAction, Registration)> {
    wanted
        .iter()
        .map(|(a, _)| {
            let r = shortcuts.iter().find(|s| s.id() == shortcut_id(*a)).map_or(
                Registration::Unsupported(Unsupported::PortalRefused),
                |s| Registration::Assigned {
                    trigger: s.trigger_description().to_owned(),
                },
            );
            (*a, r)
        })
        .collect()
}

fn all(wanted: &[(VoiceAction, String)], r: Registration) -> Vec<(VoiceAction, Registration)> {
    wanted.iter().map(|(a, _)| (*a, r.clone())).collect()
}

/// The session: registers, binds when the set changed, then forwards the bound shortcuts' presses until the switch goes
/// off. Answers why it ended early. `pressed` has the actions that are pressed when it ends or is dropped.
async fn session(
    wanted: Vec<(VoiceAction, String)>,
    device: Option<Prefs>,
    generation: Generation,
    events: &Events,
    pressed: &mut Vec<VoiceAction>,
) -> Result<(), Unsupported> {
    let conn = zbus::Connection::session()
        .await
        .map_err(|_| Unsupported::NoPortal)?;
    if let Ok(app_id) = ashpd::AppID::try_from(crate::window_app_id()) {
        // An older portal has no Registry: the app id is then the one the portal finds itself.
        let _ = ashpd::register_host_app_with_connection(conn.clone(), app_id).await;
    }
    let portal = GlobalShortcuts::with_connection(conn)
        .await
        .map_err(|_| Unsupported::NoPortal)?;
    let session = portal
        .create_session(Default::default())
        .await
        .map_err(|_| Unsupported::PortalRefused)?;
    let listed: Vec<Shortcut> = match portal.list_shortcuts(&session, Default::default()).await {
        Ok(request) => request
            .response()
            .map(|l| l.shortcuts().to_vec())
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let ids: Vec<&str> = listed.iter().map(Shortcut::id).collect();
    let stored = device.as_ref().and_then(GlobalKeysPrefs::bound);
    let shortcuts = if needs_bind(stored.as_deref(), &wanted, &ids) {
        let _ = events.send(Event::Registered(
            generation,
            all(&wanted, Registration::NeedsPermission),
        ));
        let new: Vec<NewShortcut> = wanted
            .iter()
            .map(|(a, trigger)| {
                NewShortcut::new(
                    shortcut_id(*a),
                    t(crate::screens::voice::keys::action_name(*a)),
                )
                .preferred_trigger(trigger.as_str())
            })
            .collect();
        let bound = portal
            .bind_shortcuts(&session, &new, None, Default::default())
            .await
            .and_then(|request| request.response())
            .map_err(|_| Unsupported::PortalRefused)?;
        if let Some(device) = &device
            && GlobalKeysPrefs::set_bound(device, &bound_set(&wanted)).is_err()
        {
            log::warn!("global_keys: the bound set was not kept");
        }
        bound.shortcuts().to_vec()
    } else {
        listed
    };
    let _ = events.send(Event::Registered(generation, assigned(&wanted, &shortcuts)));
    let activated = portal
        .receive_activated()
        .await
        .map_err(|_| Unsupported::PortalRefused)?
        .map(|a| Signal::Edge(a.shortcut_id().to_owned(), Edge::Pressed));
    let deactivated = portal
        .receive_deactivated()
        .await
        .map_err(|_| Unsupported::PortalRefused)?
        .map(|d| Signal::Edge(d.shortcut_id().to_owned(), Edge::Released));
    // Re-review N2: a trigger changed or cleared in the system's settings while the session runs updates the rows and
    // the suspended in-window bindings at once (a cleared one brings Dilla's own chord back).
    let changed = portal
        .receive_shortcuts_changed()
        .await
        .map_err(|_| Unsupported::PortalRefused)?
        .map(|c| Signal::Changed(c.shortcuts().to_vec()));
    let mut signals = activated.or(deactivated).or(changed);
    let mut current = shortcuts;
    while let Some(signal) = signals.next().await {
        let (id, edge) = match signal {
            Signal::Edge(id, edge) => (id, edge),
            Signal::Changed(changed) => {
                // The signal may name only the shortcuts that changed: each replaces its own entry.
                for s in changed {
                    current.retain(|c| c.id() != s.id());
                    current.push(s);
                }
                let answer = Event::Registered(generation, assigned(&wanted, &current));
                if events.send(answer).is_err() {
                    return Ok(());
                }
                continue;
            }
        };
        let Some(action) = action_of(&id) else {
            continue;
        };
        match edge {
            Edge::Pressed if !pressed.contains(&action) => pressed.push(action),
            Edge::Released => pressed.retain(|a| *a != action),
            Edge::Pressed => {}
        }
        if events.send(Event::Key(action, edge)).is_err() {
            return Ok(());
        }
    }
    // The portal's signals ended (the portal or the bus went away): the rows say it stopped.
    drop(session);
    Err(Unsupported::PortalRefused)
}

impl Backend for Portal {
    fn register(
        &mut self,
        keys: &VoiceKeys,
        generation: Generation,
    ) -> Vec<(VoiceAction, Registration)> {
        self.clear();
        let wanted = portal_shortcuts(keys);
        let (stop, stopped) = oneshot::channel::<()>();
        let (events, device, w) = (self.events.clone(), self.device.clone(), wanted.clone());
        let spawned = std::thread::Builder::new()
            .name("dilla-global-keys".into())
            .spawn(move || {
                let mut pressed = Vec::new();
                let ended = futures_lite::future::block_on(futures_lite::future::or(
                    session(w.clone(), device, generation, &events, &mut pressed),
                    async {
                        let _ = stopped.await;
                        Ok(())
                    },
                ));
                // However it ended, nothing stays pressed (review I2): a press can still be on its way to the UI thread.
                for action in pressed {
                    let _ = events.send(Event::Key(action, Edge::Released));
                }
                if let Err(why) = ended {
                    let _ = events.send(Event::Registered(
                        generation,
                        all(&w, Registration::Unsupported(why)),
                    ));
                }
            });
        if spawned.is_err() {
            return all(&wanted, Registration::Unsupported(Unsupported::NoBackend));
        }
        self.stop = Some(stop);
        // The portal answers later (its dialog may be open): until then the actions wait.
        all(&wanted, Registration::NeedsPermission)
    }

    fn clear(&mut self) {
        self.stop.take();
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        self.clear();
    }
}
