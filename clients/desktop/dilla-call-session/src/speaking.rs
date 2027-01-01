//! Who is drawn speaking: the rings the call lit, this device's own only while its microphone sends, and the set
//! published to the voice state only when it changes what the state says.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use dilla_client::features::voice::Voice;
use dilla_client::state::{AppState, DeviceId};
use tokio::sync::watch;

/// The devices drawn speaking: the remote ones whose ring the call lit (`remote`, hex, [`Call::remote_speaking`](dilla_media::Call::remote_speaking): any
/// of their audio played over the line; this device's own entry, should the SFU ever send one back, is left out) and
/// this device while its own ring is lit and its microphone sends (`own_on`, [`Call::local_speaking`](dilla_media::Call::local_speaking) and
/// [`own_gate`](crate::own_gate)).
pub fn speaking_set(
    remote: &BTreeSet<String>,
    own: Option<DeviceId>,
    own_on: bool,
) -> BTreeSet<DeviceId> {
    let mut set: BTreeSet<DeviceId> = remote
        .iter()
        .filter_map(|h| unhex(h).map(DeviceId))
        .collect();
    set.retain(|d| Some(*d) != own);
    if let (Some(own), true) = (own, own_on) {
        set.insert(own);
    }
    set
}

/// Publishes the speaking set when it changes what the state says (re-review 3: every level, about 100 ms per remote
/// device, published the same set, and each publish redrew the shell's panels).
/// `sent` is the set this call's media last published; the state is read, and let go, before `voice` is told.
pub fn publish_speaking(
    sent: &Mutex<Option<BTreeSet<DeviceId>>>,
    states: &watch::Receiver<Arc<AppState>>,
    voice: &Voice,
    devices: BTreeSet<DeviceId>,
) {
    let mut sent = sent.lock().unwrap_or_else(|p| p.into_inner());
    if speaking_due(&states.borrow().voice, sent.as_ref(), &devices) {
        *sent = Some(devices.clone());
        voice.set_speaking(devices);
    }
}

/// Whether publishing `devices` changes the speaking set: what was last sent (`sent`, as the state it is read from may
/// not have caught up with it yet: a quick on and off publishes both) or the state's (nobody speaks while the call is
/// paused).
pub(crate) fn speaking_due(
    voice: &dilla_client::state::voice::VoiceState,
    sent: Option<&BTreeSet<DeviceId>>,
    devices: &BTreeSet<DeviceId>,
) -> bool {
    if voice.call.paused() {
        !voice.speaking.is_empty()
    } else {
        sent.is_some_and(|s| s != devices) || voice.speaking != *devices
    }
}

/// A device's 16 bytes as the media layer names it: 32 lowercase hex digits ([`unhex`] reads it back).
pub fn hex(b: &[u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A device the media layer names ([`hex`]), or `None` for a name that is not 32 hex digits.
pub fn unhex(h: &str) -> Option<[u8; 16]> {
    if h.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWN: DeviceId = DeviceId([7; 16]);

    /// Task 5: this device is drawn speaking while its own ring is lit, beside the remote devices whose ring the call
    /// lit; the remotes' own entry for this device never does.
    #[test]
    fn own_device_speaks_from_its_own_ring() {
        let remote = BTreeSet::from([hex(&[2; 16]), hex(&OWN.0)]);
        assert_eq!(
            speaking_set(&remote, Some(OWN), false),
            BTreeSet::from([DeviceId([2; 16])]),
            "the own device is never taken from the remote rings"
        );
        assert_eq!(
            speaking_set(&remote, Some(OWN), true),
            BTreeSet::from([DeviceId([2; 16]), OWN])
        );
    }

    /// Re-review 3: the remote levels arm runs about every 100 ms per device; a tick that leaves the speaking set as it is
    /// publishes nothing (each publish redraws the shell's panels). 50 ticks of one set publish it once.
    #[test]
    fn an_unchanged_speaking_set_is_not_published_again() {
        let mut voice = dilla_client::state::voice::VoiceState::default();
        let set: BTreeSet<DeviceId> = [DeviceId([7; 16])].into_iter().collect();
        let mut published = 0;
        let mut sent = None;
        for _ in 0..50 {
            if speaking_due(&voice, sent.as_ref(), &set) {
                published += 1;
                sent = Some(set.clone());
                voice.speaking = set.clone();
            }
        }
        assert_eq!(published, 1, "the set is published once, when it changes");
        assert!(!speaking_due(&voice, sent.as_ref(), &set));
        assert!(
            speaking_due(&voice, sent.as_ref(), &BTreeSet::new()),
            "a change is published"
        );
    }

    /// Re-review of 5f581b912: a quick on and off, before the state caught up with the on, publishes the off too (the
    /// state still reads off: compared with it alone, the off was skipped and the ring stayed lit).
    #[test]
    fn a_quick_on_and_off_publishes_both() {
        let voice = dilla_client::state::voice::VoiceState::default();
        let on: BTreeSet<DeviceId> = [DeviceId([7; 16])].into_iter().collect();
        let off = BTreeSet::new();
        assert!(speaking_due(&voice, None, &on), "on");
        // The state has not caught up: it still says nobody speaks.
        assert!(speaking_due(&voice, Some(&on), &off), "off");
        assert!(
            !speaking_due(&voice, Some(&off), &off),
            "off again: nothing"
        );
    }
}
