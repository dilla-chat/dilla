//! Test hook (feature `test-hooks`): how many times each of a window's panels drew, so a test sees that a call's video
//! frames redraw the video alone (smooth video: tests/share.rs `a_60_fps_share_reaches_the_viewer_at_60_fps`).
//!
//! The counts are the `App`'s own (a gpui global), not the process's: every `#[gpui::test]` has an `App` of its own,
//! and each `App` numbers its windows from the same first id, so a process-wide map keyed by `WindowId` summed every
//! parallel test's first window into one count. tests/voice_stats.rs
//! `the_popover_redraws_each_second_while_open_and_not_before` read another test's voice panel draw as its own closed
//! panel ticking (desktop-gpui run 50611225824: 617 against 616).

use std::collections::HashMap;

use gpui::{App, Global, WindowId};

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

/// This `App`'s counts.
#[derive(Default)]
struct Draws(HashMap<(WindowId, Panel), u64>);

impl Global for Draws {}

/// `panel` of `window` drew once more.
pub fn drew(window: WindowId, panel: Panel, cx: &mut App) {
    *cx.default_global::<Draws>()
        .0
        .entry((window, panel))
        .or_default() += 1;
}

/// How many times `panel` of `window` drew so far.
pub fn draws(window: WindowId, panel: Panel, cx: &App) -> u64 {
    cx.try_global::<Draws>()
        .and_then(|d| d.0.get(&(window, panel)).copied())
        .unwrap_or(0)
}
