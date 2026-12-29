//! The midnight wake-up (Jonas 2026-12-23: "if someone has dilla open from one season to another, will it change
//! then?" → "yes i want it covered"). The seasonal scene, the title-bar season button and the switch's off days are
//! read at every draw, so a window that is drawing (a scene animating) changes at midnight by itself. An idle window
//! draws nothing at 00:00, so a scene's first day (and the button) would wait for an unrelated repaint. This task
//! redraws every window once the local date has moved on.
//!
//! The wait is the time to the next local midnight, capped at [`POLL`]: an executor timer runs on a monotonic clock
//! that may not count a suspended laptop's sleep, so a lid closed over midnight would otherwise hold the redraw back by
//! the length of the sleep. Each wake-up compares the date with the last one seen and redraws only when it changed, so
//! the capped polls cost a date read and nothing else. Nothing is logged.

use std::time::Duration;

use gpui::App;
use jiff::ZonedDateTime;

/// Past midnight by this much, so the wake-up reads the new date and not the last instant of the old one.
const MARGIN: Duration = Duration::from_secs(1);

/// The longest wait between two date reads: how late a midnight slept through can be drawn after the wake.
pub const POLL: Duration = Duration::from_secs(15 * 60);

/// The shortest wait, so a clock at the very edge of midnight never spins.
const MIN_WAIT: Duration = Duration::from_secs(1);

/// The longest day there is (a fall-back day is 25 h); a longer span means the zone data is odd, and the poll catches it.
const MAX_WAIT: Duration = Duration::from_secs(25 * 60 * 60);

/// The time from `now` to the next 00:00 in `now`'s zone, through the zone's real day: 23 h on a spring-forward day,
/// 25 h on a fall-back day (jiff's `tomorrow` and `start_of_day`, not 24 h of arithmetic; a zone whose midnight does not
/// exist starts its day at the first instant it has). Clamped to 1 s .. 25 h; [`POLL`] if the zone cannot say.
pub fn until_next_midnight(now: &ZonedDateTime) -> Duration {
    let next = now
        .date()
        .tomorrow()
        .and_then(|day| day.to_zoned_datetime(now.time_zone().clone()))
        .and_then(|day| day.start_of_day());
    let Ok(next) = next else {
        return POLL;
    };
    let span = next.timestamp().duration_since(now.timestamp());
    Duration::try_from(span)
        .unwrap_or(MIN_WAIT)
        .clamp(MIN_WAIT, MAX_WAIT)
}

/// How long the task sleeps from `now`: just past the next midnight, at most [`POLL`].
pub fn wait_from(now: &ZonedDateTime) -> Duration {
    (until_next_midnight(now) + MARGIN).min(POLL)
}

/// Starts the wake-up, once per app (next to `seasonal::install`).
pub fn install(cx: &mut App) {
    if cx.has_global::<Installed>() {
        return;
    }
    cx.set_global(Installed);
    let mut seen = super::active_date(cx);
    cx.spawn(async move |cx| {
        loop {
            let wait = cx.update(|cx| wait_from(&now(cx)));
            cx.background_executor().timer(wait).await;
            cx.update(|cx| {
                let day = super::active_date(cx);
                if day != seen {
                    seen = day;
                    cx.refresh_windows();
                }
            });
        }
    })
    .detach();
}

struct Installed;

impl gpui::Global for Installed {}

/// Now, in the local zone: the test clock if a test set one, else the real clock.
fn now(cx: &App) -> ZonedDateTime {
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(now) = super::clock_now(cx) {
        return now;
    }
    let _ = cx;
    ZonedDateTime::now()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> ZonedDateTime {
        s.parse().expect("a zoned time")
    }

    /// An ordinary evening: 30 s to midnight.
    #[test]
    fn an_ordinary_evening_waits_to_midnight() {
        let now = at("2026-12-30T23:59:30[Europe/Stockholm]");
        assert_eq!(until_next_midnight(&now), Duration::from_secs(30));
        assert_eq!(wait_from(&now), Duration::from_secs(31), "a second past it");
    }

    /// Just after midnight the next one is a whole day away, and the poll caps the wait.
    #[test]
    fn just_after_midnight_waits_a_day() {
        let now = at("2026-12-31T00:00:01[Europe/Stockholm]");
        assert_eq!(
            until_next_midnight(&now),
            Duration::from_secs(24 * 3600 - 1)
        );
        assert_eq!(wait_from(&now), POLL);
    }

    /// Europe/Stockholm springs forward on 28 March 2027 (02:00 → 03:00): that day is 23 h long.
    #[test]
    fn a_spring_forward_day_is_23_hours() {
        let now = at("2027-03-28T00:00:00[Europe/Stockholm]");
        assert_eq!(until_next_midnight(&now), Duration::from_secs(23 * 3600));
        let now = at("2027-03-28T01:30:00[Europe/Stockholm]");
        assert_eq!(
            until_next_midnight(&now),
            Duration::from_secs(21 * 3600 + 30 * 60),
            "an hour of the day is missing"
        );
    }

    /// Europe/Stockholm falls back on 31 October 2027 (03:00 → 02:00): that day is 25 h long.
    #[test]
    fn a_fall_back_day_is_25_hours() {
        let now = at("2027-10-31T00:00:00[Europe/Stockholm]");
        assert_eq!(until_next_midnight(&now), Duration::from_secs(25 * 3600));
        let now = at("2027-10-31T23:00:00[Europe/Stockholm]");
        assert_eq!(until_next_midnight(&now), Duration::from_secs(3600));
    }

    /// The last instant before midnight still waits the 1 s floor, so the loop never spins.
    #[test]
    fn the_wait_is_never_under_a_second() {
        let now = at("2026-12-30T23:59:59.999[Europe/Stockholm]");
        assert_eq!(until_next_midnight(&now), MIN_WAIT);
    }
}
