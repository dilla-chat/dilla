//! `assert_screen`: one screen fixture against its web reference.
//!
//! seed (the GPUI side draws the fixture's world; the web side drew it when the reference was shot) → launch the
//! automation build → replay the steps → shoot → build the R13 text mask from the app's `text-bounds` → compare with
//! `references/<os>/<name>-2x.png` under both gates and the committed tolerance (`tolerance.toml`, no per-fixture
//! setting).

use std::path::{Path, PathBuf};

use image::RgbaImage;

use crate::fixture::{self, LoadedFixture, Step};
use crate::text_check::{TextRule, compare_text, map_platform_labels, sidecar_of};
use crate::{
    Driver, ElementInfo, Os, ParityFailure, Rect, TextLine, TextMask, assert_parity_masked_with,
    chrome_difference_pct, colour_difference_pct, tolerance_for, tolerance_for_screen,
    whole_difference_pct,
};

/// Device pixels the mask grows every reported line box by. Measured (`text_fringe_is_the_measured_reach_of_glyphs`):
/// GPUI's own glyph pixels reach 0 px beyond the boxes the app reports, over both shell fixtures. The 2 px is the margin
/// for the other renderer: Chromium's anti-aliasing of the reference glyphs, which the chrome gate must not read as
/// chrome. The test fails if GPUI's glyphs ever reach past it. The one number of the mask, so no screen picks its own.
pub const TEXT_FRINGE_PX: f32 = 2.0;

/// Set, `assert_screen_with` prints a [`measure_line`] for the frame and skips the comparison: the macOS CI plan's
/// measurement run (gpui-proofs.yml `mac-parity-measure`), which picks an OS's tolerances. Test support only: no CI gate
/// may set it (desktop-gpui.yml never does).
pub const MEASURE_VAR: &str = "DILLA_PARITY_MEASURE";

/// The deltas a measurement scores the whole-frame and chrome gates at, beside the Linux ones (64 and 16), in case an
/// OS's anti-aliasing needs a wider delta.
const MEASURE_WHOLE_DELTAS: [u8; 3] = [64, 96, 128];
const MEASURE_CHROME_DELTAS: [u8; 2] = [16, 24];

/// One `MEASURE` line: `label`'s frame scored against `reference` the way each gate scores it, at the Linux deltas
/// (`whole` at 64, `chrome` at 16, `colour` at 2 within 2 px) and at the wider ones (`whole96`, `whole128`, `chrome24`).
pub fn measure_line(
    label: &str,
    shot: &RgbaImage,
    reference: &RgbaImage,
    mask: &TextMask,
) -> Result<String, ParityFailure> {
    let linux = tolerance_for(Os::Linux)?;
    let whole: Vec<f64> = MEASURE_WHOLE_DELTAS
        .iter()
        .map(|d| whole_difference_pct(shot, reference, *d))
        .collect::<Result<_, _>>()?;
    let chrome: Vec<f64> = MEASURE_CHROME_DELTAS
        .iter()
        .map(|d| chrome_difference_pct(shot, reference, *d, mask))
        .collect::<Result<_, _>>()?;
    let colour = colour_difference_pct(
        shot,
        reference,
        linux.colour_max_delta,
        linux.colour_radius,
        mask,
    )?;
    Ok(format!(
        "MEASURE {label} whole={:.4} chrome={:.4} colour={:.4} whole96={:.4} whole128={:.4} chrome24={:.4}",
        whole[0], chrome[0], colour, whole[1], whole[2], chrome[1]
    ))
}

/// The headless platform renders at scale 2.0 (`dilla-desktop/src/automation.rs`).
const SCALE: f32 = 2.0;

/// What a passing comparison measured.
#[derive(Clone, Debug)]
pub struct ScreenReport {
    pub name: String,
    /// SHA-256 of the fixture file.
    pub digest: String,
    /// The fixture line the app logged (`fixture <name> <digest> <ids>`).
    pub fixture_line: String,
    /// How many text lines the app reported.
    pub text_lines: usize,
    /// The share of unmasked pixels over the chrome delta.
    pub chrome_pct: f64,
    /// The GPUI frame, saved under `<target>/screen-parity/`.
    pub shot: PathBuf,
}

/// The device-pixel rectangle (scale 2) of a logical line box, grown by `grow` device pixels for the glyphs' fringe.
fn device_rect(e: &ElementInfo, grow: f32) -> Rect {
    let x0 = (e.x * SCALE - grow).floor().max(0.0);
    let y0 = (e.y * SCALE - grow).floor().max(0.0);
    let x1 = ((e.x + e.width) * SCALE + grow).ceil();
    let y1 = ((e.y + e.height) * SCALE + grow).ceil();
    Rect {
        x: x0 as u32,
        y: y0 as u32,
        w: (x1 - x0) as u32,
        h: (y1 - y0) as u32,
    }
}

/// The R13 mask of the frame the driver's app shows now: the line boxes of its `text-bounds` query, in device pixels,
/// each grown by `grow_px`. Nothing else: never the pixels of a reference.
pub fn text_mask(driver: &mut Driver, grow_px: f32) -> TextMask {
    let lines = driver.text_bounds();
    TextMask::from_rects(lines.iter().map(|e| device_rect(e, grow_px)))
}

/// Replays one step on the GPUI side. The `web` selectors are the web shooter's business; a `gpui` of `-` is a step with
/// no GPUI counterpart (the web side closes a pane the GPUI screen does not have yet) and is skipped.
pub fn replay(driver: &mut Driver, step: &Step) {
    match step {
        Step::Click { gpui, .. } | Step::Hover { gpui, .. } | Step::Type { gpui, .. }
            if gpui == "-" => {}
        Step::Click { gpui, .. } => driver.click(gpui),
        Step::Hover { gpui, .. } => driver.hover(gpui),
        Step::Key { chord } => driver.press(chord),
        Step::Type { gpui, text, .. } => driver.type_text(gpui, text),
        Step::Settle => {
            driver.wait_idle();
        }
        Step::Attach { name, bytes, .. } => driver.attach(name, *bytes),
        // The web shooter takes the browser offline; the link banner then says the connection is being re-established.
        Step::Offline => {
            let reply = driver.request("connection reconnecting");
            assert_eq!(reply, "ok", "connection reconnecting: {reply}");
        }
    }
}

fn fixture_failure(reason: impl Into<String>, path: &Path) -> ParityFailure {
    ParityFailure::Reference {
        path: path.display().to_string(),
        reason: reason.into(),
    }
}

/// Compares the screen of `fixture` (`fixtures/<area>/<state>[-b].json`) with its reference on this OS.
pub fn assert_screen(fixture: &Path) -> Result<ScreenReport, ParityFailure> {
    assert_screen_with(fixture, &[])
}

/// [`assert_screen`] with environment variables for the app: the negative controls' hook (the fallback font).
pub fn assert_screen_with(
    fixture: &Path,
    env: &[(&str, &str)],
) -> Result<ScreenReport, ParityFailure> {
    let os = Os::current();
    let loaded = fixture::load(fixture, os).map_err(|e| fixture_failure(e.to_string(), fixture))?;
    // A retired web frame: the screen is held to its GPUI golden instead (retired-web-frames.txt).
    if RETIRED_WEB_FRAMES
        .lines()
        .any(|l| l.trim() == loaded.fixture.name)
    {
        return assert_native_screen_of_fixture(fixture, &loaded.fixture.name.replace('/', "-"));
    }
    // The sidecar is what ties a reference to the fixture it was shot from; a reference without one is unchecked.
    let Some(shot) = &loaded.shot else {
        return Err(fixture_failure(
            "no sidecar (<state>.shot.json) beside the web reference: retire the frame (parity/TOLERANCES.md) and bless a native golden",
            fixture,
        ));
    };
    if shot.digest != loaded.digest {
        return Err(fixture_failure(
            format!(
                "the reference was shot from another version of this fixture (shot {}, fixture {}) and a web frame cannot be shot again: retire it (parity/TOLERANCES.md) and bless a native golden",
                shot.digest, loaded.digest
            ),
            fixture,
        ));
    }
    let tolerance = tolerance_for_screen(os, &loaded.fixture.name)?;
    let mut driver = Driver::launch_fixture(fixture, loaded.shot_path.as_deref(), env);
    let (shot, mask, text_lines, fixture_line) = capture(&mut driver, &loaded);
    let out = crate::target_dir().join("screen-parity");
    let shot_path = out.join(format!(
        "{}-gpui-2x.png",
        loaded.fixture.name.replace('/', "-")
    ));
    std::fs::create_dir_all(&out).expect("the screen-parity directory");
    shot.save(&shot_path).expect("the shot is saved");
    let reference = image::open(&loaded.reference)
        .map_err(|e| fixture_failure(e.to_string(), &loaded.reference))?
        .to_rgba8();
    if std::env::var_os(MEASURE_VAR).is_some() {
        println!(
            "{}",
            measure_line(&loaded.fixture.name, &shot, &reference, &mask)?
        );
        return Ok(ScreenReport {
            name: loaded.fixture.name.clone(),
            digest: loaded.digest.clone(),
            fixture_line,
            text_lines,
            chrome_pct: chrome_difference_pct(
                &shot,
                &reference,
                tolerance.chrome_max_delta,
                &mask,
            )?,
            shot: shot_path,
        });
    }
    assert_parity_masked_with(&shot, &loaded.reference, tolerance, &mask)?;
    let chrome_pct = chrome_difference_pct(&shot, &reference, tolerance.chrome_max_delta, &mask)?;
    Ok(ScreenReport {
        name: loaded.fixture.name.clone(),
        digest: loaded.digest.clone(),
        fixture_line,
        text_lines,
        chrome_pct,
        shot: shot_path,
    })
}

/// Set, [`assert_native_screen`] reads and blesses its goldens under this directory instead of
/// `references/linux/native/`. Test support only.
pub const NATIVE_ROOT_VAR: &str = "DILLA_PARITY_NATIVE_ROOT";

/// Compares the screen of a GPUI-only `fixture` with `references/linux/native/<golden>-2x.png`, the reference of a
/// surface the web client never had (macOS compares with the same Linux frames under its own tolerance, decision D-A).
/// The app launches with no sidecar, since there is no web shot to tie the fixture to. The fixture's own steps are not
/// replayed: `prepare` does what the screen needs, the steps with no web counterpart (`quit-dialog <state>`).
/// `DILLA_PARITY_BLESS` writes the golden from this frame and passes: look at it before committing it.
/// [`MEASURE_VAR`] prints the frame's [`measure_line`] and skips the comparison.
pub fn assert_native_screen(
    fixture: &Path,
    golden: &str,
    prepare: impl FnOnce(&mut Driver),
) -> Result<ScreenReport, ParityFailure> {
    let root = std::env::var_os(NATIVE_ROOT_VAR)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("references/linux/native"));
    let bless = match std::env::var("DILLA_PARITY_BLESS") {
        Err(_) => Bless::Off,
        Ok(v) if v == "text" => Bless::TextOnly,
        Ok(_) => Bless::All,
    };
    assert_native_screen_at(&root, bless, fixture, golden, prepare)
}

/// [`assert_native_screen`] with its references `root` and `bless` given, not read from the environment: the harness
/// test's entry, which cannot set variables (the workspace forbids `unsafe`).
pub fn assert_native_screen_at(
    root: &Path,
    bless: Bless,
    fixture: &Path,
    golden: &str,
    prepare: impl FnOnce(&mut Driver),
) -> Result<ScreenReport, ParityFailure> {
    let rule = text_rule_of(Os::current());
    native_screen(
        root,
        bless,
        fixture,
        golden,
        Run {
            env: &[],
            tag: "",
            rule,
            rest: true,
        },
        prepare,
    )
}

/// The fixtures whose web frame was retired (Jonas, 2026-12-02): one fixture name a line. [`assert_screen`] holds each to
/// the GPUI golden `native/<name with / as ->` instead ([`assert_native_screen_of_fixture`]).
const RETIRED_WEB_FRAMES: &str = include_str!("../retired-web-frames.txt");

/// [`assert_native_screen`] for a screen whose web frame was retired: the golden is the GPUI frame of the fixture's own
/// steps, replayed as [`assert_screen`] replays them, with the pointer resting before the frame under the same rule.
/// `DILLA_PARITY_BLESS` writes the golden: look at it before committing it.
pub fn assert_native_screen_of_fixture(
    fixture: &Path,
    golden: &str,
) -> Result<ScreenReport, ParityFailure> {
    let loaded = fixture::load(fixture, Os::current())
        .map_err(|e| fixture_failure(e.to_string(), fixture))?;
    let root = std::env::var_os(NATIVE_ROOT_VAR)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("references/linux/native"));
    let bless = match std::env::var("DILLA_PARITY_BLESS") {
        Err(_) => Bless::Off,
        Ok(v) if v == "text" => Bless::TextOnly,
        Ok(_) => Bless::All,
    };
    let rest = !loaded
        .fixture
        .steps
        .iter()
        .any(|s| matches!(s, Step::Hover { .. }));
    native_screen(
        &root,
        bless,
        fixture,
        golden,
        Run {
            env: &[],
            tag: "",
            rule: text_rule_of(Os::current()),
            rest,
        },
        |driver| {
            for step in &loaded.fixture.steps {
                replay(driver, step);
            }
        },
    )
}

/// [`assert_native_screen`] for a frame that shows a focused element: the focus `prepare` leaves is held for the shot
/// (the plain run rests the pointer and clears the focus before its frame). `prepare` rests the pointer itself if it
/// needs to ([`Driver::rest`] first, then the keys that move the focus).
pub fn assert_native_screen_focused(
    fixture: &Path,
    golden: &str,
    prepare: impl FnOnce(&mut Driver),
) -> Result<ScreenReport, ParityFailure> {
    let root = std::env::var_os(NATIVE_ROOT_VAR)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("references/linux/native"));
    let bless = match std::env::var("DILLA_PARITY_BLESS") {
        Err(_) => Bless::Off,
        Ok(v) if v == "text" => Bless::TextOnly,
        Ok(_) => Bless::All,
    };
    native_screen(
        &root,
        bless,
        fixture,
        golden,
        Run {
            env: &[],
            tag: "",
            rule: text_rule_of(Os::current()),
            rest: false,
        },
        prepare,
    )
}

/// [`assert_native_screen`] with environment variables for the app, against the same golden and never blessing it: the
/// control that a frame does not depend on the host's fonts ([`one_system_font`]). Its frame is saved as
/// `native-<golden>-<tag>-gpui-2x.png`, beside the plain run's.
pub fn assert_native_screen_with(
    fixture: &Path,
    golden: &str,
    env: &[(&str, &str)],
    tag: &str,
    prepare: impl FnOnce(&mut Driver),
) -> Result<ScreenReport, ParityFailure> {
    let root = std::env::var_os(NATIVE_ROOT_VAR)
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("references/linux/native"));
    // The host's fonts are another set than the ones that made the golden: wrap points and cuts may differ.
    native_screen(
        &root,
        Bless::Off,
        fixture,
        golden,
        Run {
            env,
            tag,
            rule: TextRule::WholeLines,
            rest: true,
        },
        prepare,
    )
}

/// How strictly a native frame's strings must equal the golden's sidecar on `os`: byte for byte on Linux, where the
/// goldens are made; wrap points and cuts free elsewhere (the fonts differ).
fn text_rule_of(os: Os) -> TextRule {
    match os {
        Os::Linux => TextRule::Exact,
        _ => TextRule::WholeLines,
    }
}

/// The sidecar of the golden `golden` under `root`.
fn sidecar_path(root: &Path, golden: &str) -> PathBuf {
    root.join(format!("{golden}-2x.txt"))
}

/// Compares the drawn strings with the golden's sidecar. A golden with no sidecar fails.
fn check_text(
    root: &Path,
    golden: &str,
    lines: &[TextLine],
    rule: TextRule,
    labels: &[(String, String)],
) -> Result<(), ParityFailure> {
    let path = sidecar_path(root, golden);
    let expected = std::fs::read_to_string(&path).map_err(|e| {
        fixture_failure(
            format!(
                "no text sidecar ({e}): bless it with DILLA_PARITY_BLESS=text, and look at it before committing it"
            ),
            &path,
        )
    })?;
    // The golden was made on Linux: its platform labels ("Ctrl K") are put through the app's own formatter for this platform.
    let expected = map_platform_labels(&expected, labels);
    compare_text(&expected, lines, rule).map_err(|diff| ParityFailure::Text {
        golden: golden.to_owned(),
        diff,
    })
}

/// A fontconfig file (for the app's `FONTCONFIG_FILE`) whose only font directory holds DejaVu Sans and nothing else
/// (`target/screen-parity/one-system-font/`): besides the faces the app embeds (JetBrains Mono, DM Serif Display), the
/// app sees one system face. A text run that names no embedded family is GPUI's `.SystemUIFont`, which on Linux resolves
/// through "IBM Plex Sans" and then a list of system families ("Adwaita Sans", "Cantarell", "Noto Sans", "DejaVu Sans",
/// ...), so the host's installed fonts decide that text's width and every column laid out around it. Under this file it
/// is DejaVu Sans, the face the CI runner resolves; a frame blessed on a host that resolves another face then differs.
/// (No system font at all is not possible: gpui-component resolves `.SystemUIFont` at startup and panics without one.
/// fontdb ignores a fontconfig file with no `<dir>` and scans the known font directories instead.)
///
/// Panics when the host has no DejaVu Sans (`DejaVuSans.ttf` under `/usr/share/fonts` or `/usr/local/share/fonts`;
/// Debian's fonts-dejavu-core, which fontconfig depends on).
pub fn one_system_font() -> String {
    fn find(dir: &Path, name: &str) -> Option<PathBuf> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        entries
            .iter()
            .find(|p| p.file_name().is_some_and(|n| n == name))
            .cloned()
            .or_else(|| {
                entries
                    .iter()
                    .filter(|p| p.is_dir())
                    .find_map(|p| find(p, name))
            })
    }
    let source = ["/usr/share/fonts", "/usr/local/share/fonts"]
        .iter()
        .find_map(|d| find(Path::new(d), "DejaVuSans.ttf"))
        .expect("DejaVu Sans (DejaVuSans.ttf) is installed: fonts-dejavu-core");
    let root = crate::target_dir()
        .join("screen-parity")
        .join("one-system-font");
    let fonts = root.join("fonts");
    std::fs::create_dir_all(&fonts).expect("the font directory");
    // Each file is written aside and renamed into place: parallel tests never read a half-written one.
    let staged = |name: &str| {
        root.join(format!(
            "{name}.{}.{:?}",
            std::process::id(),
            std::thread::current().id()
        ))
    };
    let face = staged("DejaVuSans.ttf");
    std::fs::copy(&source, &face).expect("DejaVu Sans is copied");
    std::fs::rename(&face, fonts.join("DejaVuSans.ttf")).expect("DejaVu Sans in place");
    let conf = root.join("fonts.conf");
    let staged = staged("fonts.conf");
    std::fs::write(
        &staged,
        format!(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE fontconfig SYSTEM \"fonts.dtd\">\n<fontconfig>\n  <dir>{}</dir>\n  <cachedir>{}</cachedir>\n</fontconfig>\n",
            fonts.display(),
            root.join("cache").display()
        ),
    )
    .expect("the fontconfig file");
    std::fs::rename(&staged, &conf).expect("the fontconfig file in place");
    conf.to_string_lossy().into_owned()
}

/// How one native run differs from the plain one: the app's environment, the tag its frame is saved under and how
/// strictly its strings must equal the sidecar's.
struct Run<'a> {
    env: &'a [(&'a str, &'a str)],
    tag: &'a str,
    rule: TextRule,
    /// The pointer goes off the content before the frame (not after a hover step, which keeps it where it put it).
    rest: bool,
}

fn native_screen(
    root: &Path,
    bless: Bless,
    fixture: &Path,
    golden: &str,
    Run {
        env,
        tag,
        rule,
        rest,
    }: Run<'_>,
    prepare: impl FnOnce(&mut Driver),
) -> Result<ScreenReport, ParityFailure> {
    let os = Os::current();
    let loaded = fixture::load(fixture, os).map_err(|e| fixture_failure(e.to_string(), fixture))?;
    // A native golden's own limits are keyed by the name its report carries, `native/<golden>`.
    let tolerance = tolerance_for_screen(os, &format!("native/{golden}"))?;
    let mut driver = Driver::launch_fixture(fixture, None, env);
    let fixture_line = driver
        .fixture_line()
        .expect("a fixture launch answers `fixture`");
    driver.wait_idle();
    prepare(&mut driver);
    if rest {
        driver.rest();
    }
    driver.wait_idle();
    let shot = driver.screenshot();
    let drawn = driver.text_lines();
    let text_lines = drawn.len();
    let mask = TextMask::from_rects(drawn.iter().map(|l| device_rect(&l.bounds, TEXT_FRINGE_PX)));
    let out = crate::target_dir().join("screen-parity");
    let tag = if tag.is_empty() {
        String::new()
    } else {
        format!("-{tag}")
    };
    let shot_path = out.join(format!(
        "native-{}{tag}-gpui-2x.png",
        golden.replace('/', "-")
    ));
    std::fs::create_dir_all(&out).expect("the screen-parity directory");
    shot.save(&shot_path).expect("the shot is saved");
    let path = root.join(format!("{golden}-2x.png"));
    let report = |chrome_pct| ScreenReport {
        name: format!("native/{golden}"),
        digest: loaded.digest.clone(),
        fixture_line: fixture_line.clone(),
        text_lines,
        chrome_pct,
        shot: shot_path.clone(),
    };
    if bless != Bless::Off {
        std::fs::create_dir_all(root).map_err(|e| fixture_failure(e.to_string(), root))?;
        if bless == Bless::All {
            shot.save(&path)
                .map_err(|e| fixture_failure(e.to_string(), &path))?;
        }
        let sidecar = sidecar_path(root, golden);
        std::fs::write(&sidecar, sidecar_of(&drawn))
            .map_err(|e| fixture_failure(e.to_string(), &sidecar))?;
        return Ok(report(0.0));
    }
    let reference = image::open(&path)
        .map_err(|e| fixture_failure(e.to_string(), &path))?
        .to_rgba8();
    let chrome_pct = chrome_difference_pct(&shot, &reference, tolerance.chrome_max_delta, &mask)?;
    if std::env::var_os(MEASURE_VAR).is_some() {
        println!(
            "{}",
            measure_line(&format!("native/{golden}"), &shot, &reference, &mask)?
        );
        return Ok(report(chrome_pct));
    }
    let labels = driver.platform_labels();
    let text = check_text(root, golden, &drawn, rule, &labels);
    let pixels = assert_parity_masked_with(&shot, &path, tolerance, &mask);
    // Wrong strings are the cause the pixels follow from, so they are what a failure says; a missing sidecar is only
    // reported once the pixels pass.
    match (pixels, text) {
        (Err(_), Err(text @ ParityFailure::Text { .. })) => Err(text),
        (Err(pixels), _) => Err(pixels),
        (Ok(()), Err(text)) => Err(text),
        (Ok(()), Ok(())) => Ok(report(chrome_pct)),
    }
}

/// What a native screen does with its golden.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bless {
    /// Compare.
    Off,
    /// Write the PNG and its text sidecar from this frame (`DILLA_PARITY_BLESS=1`).
    All,
    /// Write only the text sidecar (`DILLA_PARITY_BLESS=text`).
    TextOnly,
}

/// What the web shooter does before its frame: with no hover step the pointer goes off the content and the focus is
/// cleared; with one the pointer stays where the step put it.
pub fn rest_before_frame(driver: &mut Driver, fixture: &fixture::ScreenFixture) {
    if !fixture
        .steps
        .iter()
        .any(|s| matches!(s, Step::Hover { .. }))
    {
        driver.rest();
    }
}

/// Settles the screen, replays the steps, and takes the frame with its R13 mask.
fn capture(driver: &mut Driver, loaded: &LoadedFixture) -> (RgbaImage, TextMask, usize, String) {
    let line = driver
        .fixture_line()
        .expect("a fixture launch answers `fixture`");
    driver.wait_idle();
    for step in &loaded.fixture.steps {
        replay(driver, step);
    }
    // As the web shooter does before its frame: with no hover step the pointer goes off the content and the focus is
    // cleared; with one the pointer stays where the step put it.
    rest_before_frame(driver, &loaded.fixture);
    driver.wait_idle();
    let shot = driver.screenshot();
    let lines = driver.text_bounds().len();
    let mask = text_mask(driver, TEXT_FRINGE_PX);
    (shot, mask, lines, line)
}
