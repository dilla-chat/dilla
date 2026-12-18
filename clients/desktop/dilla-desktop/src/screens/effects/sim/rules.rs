//! Pure rules: mode, pauses, the frame budget and platform support.
use super::Scene;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Off,
    Still,
    Moving,
}

pub fn mode(scene: Option<Scene>, reduce_motion: bool) -> Mode {
    match (scene, reduce_motion) {
        (None, _) => Mode::Off,
        (Some(_), true) => Mode::Still,
        (Some(_), false) => Mode::Moving,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PauseReason {
    Hidden,
    Inactive,
    BatterySaver,
    OwnMediaFull,
    /// An image or video is shown full screen in the window: it is always on top, and nothing of the snow is drawn.
    ViewerOpen,
    /// A box covers the whole window below the top bar (a full-screen card): no flake can be seen, none is moved.
    Covered,
}

pub struct PauseInputs {
    pub visible: bool,
    pub inactive_for_ms: Option<u64>,
    pub low_power: bool,
    pub own_media_full: bool,
    pub viewer_open: bool,
    pub covered: bool,
}

pub const INACTIVE_MS: u64 = 30_000;

pub fn pause_reason(p: &PauseInputs) -> Option<PauseReason> {
    if !p.visible {
        Some(PauseReason::Hidden)
    } else if p.inactive_for_ms.is_some_and(|ms| ms >= INACTIVE_MS) {
        Some(PauseReason::Inactive)
    } else if p.low_power {
        Some(PauseReason::BatterySaver)
    } else if p.own_media_full {
        Some(PauseReason::OwnMediaFull)
    } else if p.viewer_open {
        Some(PauseReason::ViewerOpen)
    } else if p.covered {
        Some(PauseReason::Covered)
    } else {
        None
    }
}

const SLOW_FRAME_MS: f32 = 20.0;
const SLOW_FRAMES_TO_HALVE: u8 = 3;

#[derive(Default)]
pub struct FrameBudget {
    slow_in_row: u8,
    halved: bool,
}

impl FrameBudget {
    /// True once: on the third consecutive frame over 20 ms.
    pub fn frame(&mut self, frame_ms: f32) -> bool {
        if self.halved {
            return false;
        }
        if frame_ms > SLOW_FRAME_MS {
            self.slow_in_row += 1;
        } else {
            self.slow_in_row = 0;
        }
        if self.slow_in_row >= SLOW_FRAMES_TO_HALVE {
            self.halved = true;
            return true;
        }
        false
    }

    /// A frame that was not measured (a stall, a resume) breaks the run of slow ones.
    pub fn reset(&mut self) {
        self.slow_in_row = 0;
    }

    pub fn halved(&self) -> bool {
        self.halved
    }
}

/// Shake works only where the compositor reports window moves (§13.5).
pub fn shake_supported(compositor_name: &str) -> bool {
    compositor_name != "Wayland"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_table() {
        assert_eq!(mode(None, false), Mode::Off);
        assert_eq!(mode(None, true), Mode::Off);
        assert_eq!(mode(Some(Scene::Winter), true), Mode::Still);
        assert_eq!(mode(Some(Scene::Winter), false), Mode::Moving);
    }

    fn ok() -> PauseInputs {
        PauseInputs {
            visible: true,
            inactive_for_ms: None,
            low_power: false,
            own_media_full: false,
            viewer_open: false,
            covered: false,
        }
    }

    #[test]
    fn each_pause_reason() {
        assert_eq!(pause_reason(&ok()), None);
        let p = |f: &dyn Fn(&mut PauseInputs)| {
            let mut i = ok();
            f(&mut i);
            pause_reason(&i)
        };
        assert_eq!(p(&|i| i.visible = false), Some(PauseReason::Hidden));
        assert_eq!(p(&|i| i.inactive_for_ms = Some(29_999)), None);
        assert_eq!(
            p(&|i| i.inactive_for_ms = Some(30_000)),
            Some(PauseReason::Inactive)
        );
        assert_eq!(p(&|i| i.low_power = true), Some(PauseReason::BatterySaver));
        assert_eq!(
            p(&|i| i.own_media_full = true),
            Some(PauseReason::OwnMediaFull)
        );
        assert_eq!(p(&|i| i.viewer_open = true), Some(PauseReason::ViewerOpen));
        assert_eq!(p(&|i| i.covered = true), Some(PauseReason::Covered));
        // A viewer outranks a cover.
        assert_eq!(
            p(&|i| {
                i.covered = true;
                i.viewer_open = true;
            }),
            Some(PauseReason::ViewerOpen)
        );
    }

    #[test]
    fn the_budget_halves_after_three_slow_frames_not_two() {
        let mut b = FrameBudget::default();
        for ms in [21.0, 21.0, 15.0, 21.0, 21.0] {
            assert!(!b.frame(ms));
        }
        assert!(!b.halved());
        let mut b = FrameBudget::default();
        assert!(!b.frame(21.0));
        assert!(!b.frame(21.0));
        assert!(b.frame(21.0));
        assert!(b.halved());
        assert!(!b.frame(21.0), "true once");
        assert!(b.halved());
    }

    #[test]
    fn an_unmeasured_frame_breaks_the_run_of_slow_ones() {
        let mut b = FrameBudget::default();
        assert!(!b.frame(21.0));
        assert!(!b.frame(21.0));
        b.reset();
        assert!(!b.frame(21.0));
        assert!(!b.halved());
    }

    #[test]
    fn wayland_cannot_shake() {
        assert!(!shake_supported("Wayland"));
        assert!(shake_supported("X11"));
        assert!(shake_supported(""));
    }
}
