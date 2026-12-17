//! Test hook (feature `test-hooks`): how many times each of a window's panels drew, so a test sees that a call's video
//! frames redraw the video alone (smooth video: tests/share.rs `a_60_fps_share_reaches_the_viewer_at_60_fps`).

use std::collections::HashMap;
use std::sync::Mutex;

use gpui::WindowId;

/// A panel whose draws are counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Panel {
    /// The shell's own render (`ShellView`).
    Shell,
    /// The shell's sidebar part.
    Sidebar,
    /// The shell's main part (the conversation, or the stage in its place).
    Main,
    /// A channel's or DM's log (`timeline::render`).
    Timeline,
    /// The voice panel over the user panel.
    VoicePanel,
    /// The members list (the aside).
    Members,
}

static DRAWS: Mutex<Option<HashMap<(WindowId, Panel), u64>>> = Mutex::new(None);

/// `panel` of `window` drew once more.
pub fn drew(window: WindowId, panel: Panel) {
    let mut d = DRAWS.lock().unwrap_or_else(|p| p.into_inner());
    *d.get_or_insert_default()
        .entry((window, panel))
        .or_default() += 1;
}

/// How many times `panel` of `window` drew so far.
pub fn draws(window: WindowId, panel: Panel) -> u64 {
    DRAWS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|d| d.get(&(window, panel)).copied())
        .unwrap_or(0)
}
