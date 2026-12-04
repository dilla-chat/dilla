//! Parity harness for the native desktop client: [`Driver`] runs the automation build of `dilla-desktop`,
//! [`assert_parity`] compares a screenshot with a reference image, and [`screen::assert_screen`] does the whole screen
//! round: a fixture JSON both shooters read, the GPUI side drawn from it, the R13 text mask from the app's own text
//! bounds, the committed tolerance.

pub mod a11y;
mod diff;
mod driver;
pub mod fixture;
pub mod glyphs;
pub mod screen;
pub mod text_check;

pub use diff::{
    Os, ParityFailure, Rect, TextMask, Tolerance, assert_parity, assert_parity_masked,
    assert_parity_masked_with, assert_parity_with, chrome_difference_pct, colour_difference_pct,
    tolerance_for, tolerance_for_screen, whole_difference_pct,
};
pub use driver::{
    Driver, ElementInfo, NoReply, TextLine, automation_binary, nested_cargo, target_dir,
};
pub use glyphs::{GlyphCoverage, glyph_coverage};
pub use image::RgbaImage;
pub use screen::{Bless, ScreenReport, assert_screen, text_mask};
pub use text_check::{TextRule, compare_text, map_platform_labels, sidecar_of};
