//! Test hook (feature `testing`, never in a shipping build): every remote video frame as it is decoded, so a test sees
//! the decoder's own pace (dilla-desktop tests/share.rs `a_60_fps_share_reaches_the_viewer_at_60_fps`). The probe is
//! process-wide and runs on the decoding thread: it should only note the frame and return.

use std::sync::{Arc, Mutex};

use crate::RemoteFrame;

/// What a test does with each decoded frame.
pub type Probe = Arc<dyn Fn(&RemoteFrame) + Send + Sync>;

static PROBE: Mutex<Option<Probe>> = Mutex::new(None);

/// Sets (or, with `None`, removes) the probe every decoded remote frame is handed to.
pub fn set_decoded(probe: Option<Probe>) {
    *PROBE.lock().unwrap_or_else(|p| p.into_inner()) = probe;
}

/// A remote frame was just decoded and converted.
pub(crate) fn decoded(frame: &RemoteFrame) {
    let probe = PROBE.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(p) = probe {
        p(frame);
    }
}
