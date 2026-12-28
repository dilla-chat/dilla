//! The seasonal calendar, shared by seasonal sounds and seasonal effects (seasonal sounds spec S6, S15): which holiday a
//! local date falls in, the one-holiday switch rule and whether a holiday's toast is due. The modules below are pure
//! (no clock, no I/O, no gpui), except `off_through`, the device-file glue both switches share.
//!
//! This file is the date seam (S13): the one place "today" is read. [`DateOverride`] replaces it, from a test or, in a
//! debug build without `test-hooks`, from `DILLA_SEASONAL_DATE=YYYY-MM-DD` read once by [`install`]. A test build
//! with no override has no [`active_date`], so it never goes seasonal by the real clock. A test may instead set a
//! [`TestClock`], whose date moves with the test executor's clock, to drive the midnight wake-up ([`midnight`]).

pub mod announce;
pub mod calendar;
pub mod midnight;
pub mod off_through;
pub mod switch;

use gpui::{App, Global};
use jiff::civil::Date;

/// The date that stands in for today. `from_env` marks the `DILLA_SEASONAL_DATE` audition, whose state is never
/// written to the device file (S7); a test sets it with `from_env: false`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateOverride {
    pub date: Option<Date>,
    pub from_env: bool,
}

impl Global for DateOverride {}

/// Reads `DILLA_SEASONAL_DATE` once, in a debug build that is neither a unit-test build nor `test-hooks` only; a
/// release build and every test build read no env var. A value that is not a date is ignored. An override already set (by a test) is kept.
pub fn install(cx: &mut App) {
    if !cfg!(debug_assertions)
        || cfg!(any(test, feature = "test-hooks"))
        || cx.has_global::<DateOverride>()
    {
        return;
    }
    let date = std::env::var("DILLA_SEASONAL_DATE")
        .ok()
        .and_then(|value| value.trim().parse::<Date>().ok());
    if let Some(date) = date {
        cx.set_global(DateOverride {
            date: Some(date),
            from_env: true,
        });
    }
}

/// A test's "now" (Jonas 2026-12-23: the season changes at midnight in a running app): `at` was the local time when the
/// executor's clock read `since`, and the time runs on with that clock (`advance_clock`), so a test can sleep through a
/// midnight. Its date is the seasonal date while no [`DateOverride`] has one. Test builds only, like the override.
#[cfg(any(test, feature = "test-hooks"))]
pub struct TestClock {
    pub at: jiff::ZonedDateTime,
    pub since: std::time::Instant,
}

#[cfg(any(test, feature = "test-hooks"))]
impl Global for TestClock {}

/// Tests: now is `at`, from this instant of the executor's clock on. Set it before `crate::install`: the midnight
/// wake-up reads its first wait at install, so a clock set later is first read up to `midnight::POLL` after.
#[cfg(any(test, feature = "test-hooks"))]
pub fn set_clock(at: jiff::ZonedDateTime, cx: &mut App) {
    let since = cx.background_executor().now();
    cx.set_global(TestClock { at, since });
}

/// The test clock's now, if a test set one.
#[cfg(any(test, feature = "test-hooks"))]
pub fn clock_now(cx: &App) -> Option<jiff::ZonedDateTime> {
    let clock = cx.try_global::<TestClock>()?;
    let run = cx
        .background_executor()
        .now()
        .saturating_duration_since(clock.since);
    clock.at.checked_add(run).ok()
}

/// The overriding date, if any: the override's, else (a test build) the test clock's.
pub fn date_override(cx: &App) -> Option<Date> {
    let date = cx.try_global::<DateOverride>().and_then(|o| o.date);
    #[cfg(any(test, feature = "test-hooks"))]
    let date = date.or_else(|| clock_now(cx).map(|now| now.date()));
    date
}

/// Today: the override, else the local date.
pub fn today(cx: &App) -> Date {
    date_override(cx).unwrap_or_else(|| jiff::ZonedDateTime::now().date())
}

/// The date the seasonal sets and toasts resolve on: the override; else `None` in a test build; else today.
pub fn active_date(cx: &App) -> Option<Date> {
    match date_override(cx) {
        Some(date) => Some(date),
        None if cfg!(any(test, feature = "test-hooks")) => None,
        None => Some(today(cx)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screens::voice_settings::seasonal::current_set;
    use crate::seasonal::calendar::Theme;
    use jiff::civil::date;

    /// A test's override is "today" for every reader, and the sounds play its set.
    #[gpui::test]
    fn the_override_replaces_today(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            cx.set_global(DateOverride {
                date: Some(date(2027, 12, 24)),
                from_env: false,
            });
            assert_eq!(today(cx), date(2027, 12, 24));
            assert_eq!(date_override(cx), Some(date(2027, 12, 24)));
            assert_eq!(active_date(cx), Some(date(2027, 12, 24)));
            assert_eq!(current_set(cx), Some(Theme::Christmas));
        });
    }

    /// S13: with no override a test build has no active date, so it plays the default set whatever the real day.
    #[gpui::test]
    fn tests_never_go_seasonal_by_the_real_clock(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            assert_eq!(date_override(cx), None);
            assert_eq!(active_date(cx), None);
            assert_eq!(current_set(cx), None);
            let before = jiff::ZonedDateTime::now().date();
            let real = today(cx);
            let after = jiff::ZonedDateTime::now().date();
            assert!(real == before || real == after, "today is the real date");
        });
    }

    const CHILD: &str = "DILLA_SEASONAL_TEST_CHILD";
    const THIS_TEST: &str = "seasonal::tests::install_reads_no_env_under_test_hooks";

    /// S13: under `test-hooks` `install` reads no env var. The env is set in a child process of this test binary, so
    /// no other test sees it.
    #[gpui::test]
    fn install_reads_no_env_under_test_hooks(cx: &mut gpui::TestAppContext) {
        if std::env::var_os(CHILD).is_some() {
            assert_eq!(
                std::env::var("DILLA_SEASONAL_DATE").as_deref(),
                Ok("2027-12-24")
            );
            cx.update(|cx| {
                install(cx);
                assert_eq!(date_override(cx), None);
                assert_eq!(active_date(cx), None);
            });
            return;
        }
        let out = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args([THIS_TEST, "--exact", "--nocapture", "--test-threads", "1"])
            .env(CHILD, "1")
            .env("DILLA_SEASONAL_DATE", "2027-12-24")
            .output()
            .expect("the child runs");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("1 passed"),
            "{stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
