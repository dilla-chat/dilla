use std::path::Path;

use image::{Rgba, RgbaImage};
use serde::Deserialize;

/// The operating systems with their own tolerance (text rasterisation differs per OS).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOs,
    Windows,
}

impl Os {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(target_os = "windows") {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// How far an actual image may stray from its reference.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Tolerance {
    /// Largest per-channel difference (0..=255) at which a pixel still counts as equal.
    pub max_delta: u8,
    /// Share of pixels, in percent (0..=100), allowed to differ by more than `max_delta`.
    pub max_pct: f64,
    /// Chrome gate, applied only to pixels outside the text mask (see [`assert_parity_masked`]):
    /// largest per-channel difference at which a non-text pixel still counts as equal. It is far
    /// tighter than `max_delta`, because borders differ from their background by only ~40.
    pub chrome_max_delta: u8,
    /// Share of non-text (unmasked) pixels, in percent, allowed to differ by more than `chrome_max_delta`.
    pub chrome_max_pct: f64,
    /// Colour gate, applied only to pixels outside the text mask: a pixel counts as right when its colour is within
    /// `colour_max_delta` (per channel) of some reference pixel within `colour_radius` device pixels of it. It tolerates
    /// a line or an edge a pixel out of place (the chrome gate sees those) but not a wrong colour: a fill or a border
    /// one design-token step off is further than any neighbour's colour. Far tighter than `chrome_max_delta`, which
    /// must be wide for glyph fringes and edge anti-aliasing.
    #[serde(default)]
    pub colour_max_delta: u8,
    /// How far, in device pixels, the colour gate looks for the pixel's colour in the reference.
    #[serde(default)]
    pub colour_radius: u32,
    /// Share of non-text (unmasked) pixels, in percent, allowed to have no such neighbour.
    #[serde(default)]
    pub colour_max_pct: f64,
}

/// A rectangle in pixel coordinates of the reference (images are never rescaled, so also of the capture).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// The areas where text is drawn. Glyph anti-aliasing differs between renderers, so the chrome
/// gate ignores these pixels; the whole-frame gate still covers them.
///
/// Where screens get it from: the automation interface reports each text element's bounds
/// ([`crate::ElementInfo`]); a screen test converts them to device pixels (logical x scale) and
/// calls [`TextMask::from_rects`]. Screen tests must use `from_rects`; the bright-pixel constructor
/// exists only for the pixel-proof fixture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextMask {
    rects: Vec<Rect>,
}

impl TextMask {
    pub fn from_rects(rects: impl IntoIterator<Item = Rect>) -> Self {
        Self {
            rects: rects.into_iter().collect(),
        }
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects
    }

    /// FIXTURE ONLY. Masks everything within `grow` pixels of a `reference` pixel whose brightest
    /// channel is at least `min_channel`. That is "text" only in a fixture whose non-text colours are
    /// all dimmer than `min_channel` (the pixel-proof fixture: borders and fills peak at ~58).
    /// Any bright non-text chrome (Signal accent, brand, ok/warn/danger fills, focus rings, avatar
    /// fills, selected rows, icons) is masked too, together with its fringe, and so is NOT checked by
    /// the chrome gate. Real screens must pass text bounds from the automation interface to
    /// [`TextMask::from_rects`].
    pub fn from_bright_pixels_fixture_only(
        reference: &RgbaImage,
        min_channel: u8,
        grow: u32,
    ) -> Self {
        let mut rects = Vec::new();
        let (w, h) = reference.dimensions();
        let max_gap = grow.max(1) * 2;
        for y in 0..h {
            let mut run: Option<(u32, u32)> = None; // first and last bright x of the current run
            let mut push = |(a, b): (u32, u32)| {
                rects.push(Rect {
                    x: a.saturating_sub(grow),
                    y: y.saturating_sub(grow),
                    w: b - a + 1 + 2 * grow,
                    h: 1 + 2 * grow,
                });
            };
            for x in 0..w {
                let p = reference.get_pixel(x, y).0;
                if p[0].max(p[1]).max(p[2]) < min_channel {
                    continue;
                }
                run = match run {
                    Some((a, last)) if x - last <= max_gap => Some((a, x)),
                    Some(done) => {
                        push(done);
                        Some((x, x))
                    }
                    None => Some((x, x)),
                };
            }
            if let Some(done) = run {
                push(done);
            }
        }
        Self { rects }
    }

    fn covered(&self, (w, h): (u32, u32)) -> Vec<bool> {
        let mut covered = vec![false; w as usize * h as usize];
        for r in &self.rects {
            let (a, b) = (r.x.min(w) as usize, r.x.saturating_add(r.w).min(w) as usize);
            for y in r.y.min(h)..r.y.saturating_add(r.h).min(h) {
                let row = y as usize * w as usize;
                covered[row + a..row + b].fill(true);
            }
        }
        covered
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ParityFailure {
    /// The capture and the reference differ by a whole-number factor: they were taken at different
    /// display scales. Nothing is rescaled; capture at the reference's scale.
    #[error(
        "scale mismatch: capture is {actual:?} px, reference is {reference:?} px (scale ratio {ratio})"
    )]
    Scale {
        actual: (u32, u32),
        reference: (u32, u32),
        ratio: f64,
    },
    #[error("size mismatch: capture is {actual:?} px, reference is {reference:?} px")]
    Size {
        actual: (u32, u32),
        reference: (u32, u32),
    },
    #[error(
        "{differing} of {total} pixels ({pct:.4} %) differ by more than {max_delta}; \
         allowed {allowed_pct} %; largest channel delta {largest_delta}"
    )]
    Pixels {
        differing: u64,
        total: u64,
        pct: f64,
        largest_delta: u8,
        max_delta: u8,
        allowed_pct: f64,
    },
    /// Non-text pixels (borders, fills, shapes) moved or changed colour.
    #[error(
        "chrome (non-text) pixels: {pct:.4} % differ by more than {max_delta}; allowed {max_pct} %"
    )]
    Chrome {
        pct: f64,
        max_pct: f64,
        max_delta: u8,
    },
    /// The strings a native screen drew differ from its golden's text sidecar (`<golden>-2x.txt`).
    #[error("text of native golden {golden} differs (- golden, + drawn):\n{diff}")]
    Text { golden: String, diff: String },
    /// Non-text pixels whose colour no reference pixel nearby has: a fill or border of the wrong colour.
    #[error(
        "colour (non-text) pixels: {pct:.4} % have no reference pixel within {radius} px and delta {max_delta}; allowed {max_pct} %"
    )]
    Colour {
        pct: f64,
        max_pct: f64,
        max_delta: u8,
        radius: u32,
    },
    /// The mask covers more than half of the frame, so the chrome gate would pass vacuously.
    #[error(
        "text mask covers {covered_pct:.1} % of the frame (limit 50 %): the chrome gate would be vacuous"
    )]
    Mask { covered_pct: f64 },
    #[error("reference image {path}: {reason}")]
    Reference { path: String, reason: String },
    #[error("tolerance file: {0}")]
    Tolerance(String),
}

#[derive(Deserialize)]
struct ToleranceFile {
    linux: Tolerance,
    macos: Tolerance,
    windows: Tolerance,
    /// Per-screen macOS limits (decision D-A of the macOS CI plan: measured per-screen tolerances), by fixture name:
    /// each value replaces the `[macos]` one it names. Only where a screen's honest macOS score sits over half the
    /// shared limit; every entry carries its measurement in TOLERANCES.md.
    #[serde(default)]
    macos_screens: std::collections::BTreeMap<String, ToleranceOverride>,
    /// Per-screen Linux limits, as `macos_screens` but for the picture and emoji screens whose raster resampling Skia and
    /// GPUI do otherwise (Jonas 2026-11-19, "fix crop, tolerate emoji"); each entry carries its measurement in
    /// TOLERANCES.md "Linux per-screen".
    #[serde(default)]
    linux_screens: std::collections::BTreeMap<String, ToleranceOverride>,
}

/// One screen's own macOS limits ([`tolerance_for_screen`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ToleranceOverride {
    max_pct: Option<f64>,
    chrome_max_pct: Option<f64>,
    colour_max_pct: Option<f64>,
}

fn read_tolerance_file() -> Result<ToleranceFile, ParityFailure> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tolerance.toml");
    let text = std::fs::read_to_string(&path)
        .map_err(|e| ParityFailure::Tolerance(format!("{}: {e}", path.display())))?;
    toml::from_str(&text).map_err(|e| ParityFailure::Tolerance(e.to_string()))
}

/// The tolerance of the screen fixture `name` on `os`: [`tolerance_for`], with the screen's own limits
/// (`[macos_screens."<name>"]` or `[linux_screens."<name>"]` in `tolerance.toml`) in place on macOS and Linux.
pub fn tolerance_for_screen(os: Os, name: &str) -> Result<Tolerance, ParityFailure> {
    Ok(screen_tolerance(read_tolerance_file()?, os, name))
}

fn screen_tolerance(file: ToleranceFile, os: Os, name: &str) -> Tolerance {
    let (mut t, own) = match os {
        Os::Linux => (file.linux, file.linux_screens.get(name).copied()),
        Os::MacOs => (file.macos, file.macos_screens.get(name).copied()),
        Os::Windows => (file.windows, None),
    };
    if let Some(o) = own {
        t.max_pct = o.max_pct.unwrap_or(t.max_pct);
        t.chrome_max_pct = o.chrome_max_pct.unwrap_or(t.chrome_max_pct);
        t.colour_max_pct = o.colour_max_pct.unwrap_or(t.colour_max_pct);
    }
    t
}

/// Reads `tolerance.toml` (next to this crate's manifest) for `os`.
pub fn tolerance_for(os: Os) -> Result<Tolerance, ParityFailure> {
    let file = read_tolerance_file()?;
    Ok(match os {
        Os::Linux => file.linux,
        Os::MacOs => file.macos,
        Os::Windows => file.windows,
    })
}

/// Compares `actual` with the reference PNG at `reference`, using the tolerance recorded for `os`
/// in `tolerance.toml`. The reference's scale is its pixel size; the images are never rescaled.
/// Whole-frame gate only; see [`assert_parity_masked`] for the chrome gate.
pub fn assert_parity(actual: &RgbaImage, reference: &Path, os: Os) -> Result<(), ParityFailure> {
    assert_parity_with(actual, reference, tolerance_for(os)?)
}

/// [`assert_parity`] with an explicit tolerance.
pub fn assert_parity_with(
    actual: &RgbaImage,
    reference: &Path,
    tolerance: Tolerance,
) -> Result<(), ParityFailure> {
    compare(actual, &load(reference)?, tolerance, None)
}

/// [`assert_parity`] plus the chrome gate: the whole-frame gate covers every pixel, then pixels
/// outside `mask` must also stay within `chrome_max_delta` / `chrome_max_pct`. This catches what
/// the whole-frame gate cannot, such as a 1px border shift.
pub fn assert_parity_masked(
    actual: &RgbaImage,
    reference: &Path,
    os: Os,
    mask: &TextMask,
) -> Result<(), ParityFailure> {
    assert_parity_masked_with(actual, reference, tolerance_for(os)?, mask)
}

/// [`assert_parity_masked`] with an explicit tolerance.
pub fn assert_parity_masked_with(
    actual: &RgbaImage,
    reference: &Path,
    tolerance: Tolerance,
    mask: &TextMask,
) -> Result<(), ParityFailure> {
    compare(actual, &load(reference)?, tolerance, Some(mask))
}

fn load(reference: &Path) -> Result<RgbaImage, ParityFailure> {
    Ok(image::open(reference)
        .map_err(|e| ParityFailure::Reference {
            path: reference.display().to_string(),
            reason: e.to_string(),
        })?
        .to_rgba8())
}

fn pixel_delta(p: &Rgba<u8>, q: &Rgba<u8>) -> u8 {
    p.0.iter()
        .zip(q.0)
        .map(|(x, y)| x.abs_diff(y))
        .max()
        .unwrap_or(0)
}

fn percent(part: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        part as f64 * 100.0 / total as f64
    }
}

fn compare(
    actual: &RgbaImage,
    reference: &RgbaImage,
    tolerance: Tolerance,
    mask: Option<&TextMask>,
) -> Result<(), ParityFailure> {
    let (a, r) = (actual.dimensions(), reference.dimensions());
    if a != r {
        let ratio_w = f64::from(a.0) / f64::from(r.0);
        let ratio_h = f64::from(a.1) / f64::from(r.1);
        return Err(if (ratio_w - ratio_h).abs() < 1e-9 {
            ParityFailure::Scale {
                actual: a,
                reference: r,
                ratio: ratio_w,
            }
        } else {
            ParityFailure::Size {
                actual: a,
                reference: r,
            }
        });
    }
    let (mut differing, mut largest) = (0u64, 0u8);
    for (p, q) in actual.pixels().zip(reference.pixels()) {
        let delta = pixel_delta(p, q);
        largest = largest.max(delta);
        if delta > tolerance.max_delta {
            differing += 1;
        }
    }
    let total = u64::from(a.0) * u64::from(a.1);
    let pct = percent(differing, total);
    if differing > 0 && pct > tolerance.max_pct {
        return Err(ParityFailure::Pixels {
            differing,
            total,
            pct,
            largest_delta: largest,
            max_delta: tolerance.max_delta,
            allowed_pct: tolerance.max_pct,
        });
    }
    if let Some(mask) = mask {
        let chrome_pct =
            chrome_difference_pct(actual, reference, tolerance.chrome_max_delta, mask)?;
        if chrome_pct > tolerance.chrome_max_pct {
            return Err(ParityFailure::Chrome {
                pct: chrome_pct,
                max_pct: tolerance.chrome_max_pct,
                max_delta: tolerance.chrome_max_delta,
            });
        }
        let colour_pct = colour_difference_pct(
            actual,
            reference,
            tolerance.colour_max_delta,
            tolerance.colour_radius,
            mask,
        )?;
        if colour_pct > tolerance.colour_max_pct {
            return Err(ParityFailure::Colour {
                pct: colour_pct,
                max_pct: tolerance.colour_max_pct,
                max_delta: tolerance.colour_max_delta,
                radius: tolerance.colour_radius,
            });
        }
    }
    Ok(())
}

/// Share (percent) of the pixels outside `mask` whose colour is within `max_delta` of no reference pixel in the
/// `(2 * radius + 1)` square around them. Both images must have the same size. Fails with [`ParityFailure::Mask`] when
/// the mask covers more than half of the frame.
pub fn colour_difference_pct(
    actual: &RgbaImage,
    reference: &RgbaImage,
    max_delta: u8,
    radius: u32,
    mask: &TextMask,
) -> Result<f64, ParityFailure> {
    let (w, h) = actual.dimensions();
    let covered = mask.covered((w, h));
    let masked = covered.iter().filter(|&&c| c).count() as u64;
    let masked_pct = percent(masked, covered.len() as u64);
    if masked_pct > 50.0 {
        return Err(ParityFailure::Mask {
            covered_pct: masked_pct,
        });
    }
    let r = i64::from(radius);
    let (w, h) = (i64::from(w), i64::from(h));
    let (mut total, mut missing) = (0u64, 0u64);
    for y in 0..h {
        for x in 0..w {
            if covered[(y * w + x) as usize] {
                continue;
            }
            total += 1;
            let p = actual.get_pixel(x as u32, y as u32);
            // The pixel's own place first: nearly every pixel matches there.
            let mut found = pixel_delta(p, reference.get_pixel(x as u32, y as u32)) <= max_delta;
            'search: for dy in -r..=r {
                if found {
                    break;
                }
                for dx in -r..=r {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w || ny >= h {
                        continue;
                    }
                    if pixel_delta(p, reference.get_pixel(nx as u32, ny as u32)) <= max_delta {
                        found = true;
                        break 'search;
                    }
                }
            }
            if !found {
                missing += 1;
            }
        }
    }
    Ok(percent(missing, total))
}

/// Share (percent) of all pixels whose largest channel delta exceeds `max_delta`: the whole-frame gate's score. Both
/// images must have the same size.
pub fn whole_difference_pct(
    actual: &RgbaImage,
    reference: &RgbaImage,
    max_delta: u8,
) -> Result<f64, ParityFailure> {
    let (a, r) = (actual.dimensions(), reference.dimensions());
    if a != r {
        return Err(ParityFailure::Size {
            actual: a,
            reference: r,
        });
    }
    let differing = actual
        .pixels()
        .zip(reference.pixels())
        .filter(|(p, q)| pixel_delta(p, q) > max_delta)
        .count() as u64;
    Ok(percent(differing, u64::from(a.0) * u64::from(a.1)))
}

/// Share (percent) of the pixels outside `mask` whose largest channel delta exceeds `max_delta`.
/// Both images must have the same size. Fails with [`ParityFailure::Mask`] when the mask covers
/// more than half of the frame.
pub fn chrome_difference_pct(
    actual: &RgbaImage,
    reference: &RgbaImage,
    max_delta: u8,
    mask: &TextMask,
) -> Result<f64, ParityFailure> {
    let covered = mask.covered(actual.dimensions());
    let masked = covered.iter().filter(|&&c| c).count() as u64;
    let masked_pct = percent(masked, covered.len() as u64);
    if masked_pct > 50.0 {
        return Err(ParityFailure::Mask {
            covered_pct: masked_pct,
        });
    }
    let (mut total, mut differing) = (0u64, 0u64);
    for ((p, q), &is_text) in actual.pixels().zip(reference.pixels()).zip(&covered) {
        if !is_text {
            total += 1;
            if pixel_delta(p, q) > max_delta {
                differing += 1;
            }
        }
    }
    Ok(percent(differing, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"
[linux]
max_delta = 64
max_pct = 0.5
chrome_max_delta = 16
chrome_max_pct = 0.2
colour_max_delta = 2
colour_radius = 2
colour_max_pct = 0.3
[macos]
max_delta = 96
max_pct = 0.8
chrome_max_delta = 16
chrome_max_pct = 0.4
colour_max_delta = 2
colour_radius = 2
colour_max_pct = 0.3
[windows]
max_delta = 0
max_pct = 0.0
chrome_max_delta = 0
chrome_max_pct = 0.0
colour_max_delta = 0
colour_radius = 0
colour_max_pct = 0.0
[linux_screens."a/b"]
chrome_max_pct = 0.9
"#;

    fn parsed() -> ToleranceFile {
        toml::from_str(FILE).expect("the test tolerance file parses")
    }

    #[test]
    fn linux_screen_override_applies() {
        let own = screen_tolerance(parsed(), Os::Linux, "a/b");
        assert_eq!(own.chrome_max_pct, 0.9);
        // The other limits stay the shared Linux ones, and another screen keeps all of them.
        assert_eq!((own.max_pct, own.colour_max_pct), (0.5, 0.3));
        assert_eq!(
            screen_tolerance(parsed(), Os::Linux, "a/c").chrome_max_pct,
            0.2
        );
        // A Linux entry does not leak onto the other systems.
        assert_eq!(
            screen_tolerance(parsed(), Os::MacOs, "a/b").chrome_max_pct,
            0.4
        );
    }

    #[test]
    fn a_native_golden_finds_its_own_limit_under_native_slash_its_name() {
        // `native_screen` looks a golden up as `native/<golden>`; the shipped file's camera tile entry must match it.
        let mac =
            tolerance_for_screen(Os::MacOs, "native/voice-camera-tile").expect("tolerance.toml");
        assert_eq!(mac.colour_max_pct, 0.72);
        let linux =
            tolerance_for_screen(Os::Linux, "native/voice-camera-tile").expect("tolerance.toml");
        assert_eq!(linux.colour_max_pct, 0.3);
    }
}
