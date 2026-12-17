//! What a screen share's quality badge says (share quality badge plan, Task 2): the sharer's chosen quality
//! (`1080p60`), with what this device gets added once that is lower (`1080p60 · now 720p15`), or what arrives alone
//! when the sharer's device sent no setting (an older version). The same words, spoken, go into the share tile's
//! accessible name. The badge is drawn by the window's video layer, with the share's picture ([`super::layer`]): a
//! change of it redraws the layer alone.

use dilla_media::StreamKey;
use gpui::{App, WindowId};

use super::frames::{ShareBadge, ShareQuality};
use crate::strings::tf;

/// `1080p60`.
fn quality(q: ShareQuality) -> String {
    tf(
        "callStage.badge.quality",
        &[
            ("height", &q.height.to_string()),
            ("fps", &q.fps.to_string()),
        ],
    )
}

/// `1080p 60 frames per second`.
fn spoken(q: ShareQuality) -> String {
    tf(
        "callStage.badge.spoken",
        &[
            ("height", &q.height.to_string()),
            ("fps", &q.fps.to_string()),
        ],
    )
}

/// The badge's text: the setting (with `· now {live}` while what arrives is lower), or, with no setting, what arrives.
/// `None` while there is nothing to say (no setting, and no second measured yet).
pub fn text(b: &ShareBadge) -> Option<String> {
    match (b.setting, b.live) {
        (Some(setting), Some(live)) if b.lower => Some(tf(
            "callStage.badge.now",
            &[("setting", &quality(setting)), ("live", &quality(live))],
        )),
        (Some(setting), _) => Some(quality(setting)),
        (None, live) => live.map(quality),
    }
}

/// The badge as a screen reader says it: `1080p 60 frames per second, lowered`. A lowered share's live numbers are not
/// said: the tile's name is redrawn only when the share starts or stops reading lower, so they would go stale.
pub fn words(b: &ShareBadge) -> Option<String> {
    match (b.setting, b.live) {
        (Some(setting), Some(_)) if b.lower => Some(tf(
            "callStage.badge.spokenLowered",
            &[("setting", &spoken(setting))],
        )),
        (Some(setting), _) => Some(spoken(setting)),
        (None, live) => live.map(spoken),
    }
}

/// The badge text of the screen tile of stream `key` in `window` now (`None`: a camera, no frame yet, nothing to say).
pub fn of(window: WindowId, key: &StreamKey, cx: &App) -> Option<String> {
    text(&super::share_badge(window, key, cx)?)
}

/// A screen tile's accessible name: `screen` ("Ada’s screen", "Your screen"), then its badge as spoken, if any.
pub fn tile_name(screen: String, window: WindowId, key: &StreamKey, cx: &App) -> String {
    match super::share_badge(window, key, cx).and_then(|b| words(&b)) {
        Some(quality) => tf(
            "callStage.tile.screenQuality",
            &[("screen", &screen), ("quality", &quality)],
        ),
        None => screen,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use dilla_media::{RemoteFrame, ShareKind, ShareOptions, StreamKey};

    use super::super::frames::{FrameFeed, ShareBadge, ShareQuality};
    use super::{text, words};

    fn q(height: u16, fps: u8) -> ShareQuality {
        ShareQuality { height, fps }
    }

    fn key() -> StreamKey {
        StreamKey {
            device: "bb".into(),
            kind: ShareKind::Screen,
        }
    }

    fn sized(frames: u64, height: u32) -> RemoteFrame {
        RemoteFrame {
            width: 2,
            height: 2,
            bgra: Arc::new(vec![0; 16]),
            frames,
            stream_height: height,
        }
    }

    /// `secs` seconds of `fps` frames a second at `height`, from `t0 + from`; the counter after the last.
    fn seconds(
        feed: &Arc<FrameFeed>,
        t0: Instant,
        from: u64,
        (secs, fps, height): (u64, u64, u32),
        start: u64,
    ) -> u64 {
        let mut n = start;
        for i in 0..secs * fps {
            n += 1;
            let at = t0
                + Duration::from_secs(from)
                + Duration::from_secs_f64((i + 1) as f64 / fps as f64);
            feed.set_remote_at(&[(key(), sized(n, height))].into_iter().collect(), at);
        }
        n
    }

    fn shown(feed: &FrameFeed) -> Option<String> {
        text(&feed.badge(&key()).expect("a screen share has a badge"))
    }

    #[test]
    fn the_badge_reads_the_setting() {
        let b = ShareBadge {
            setting: Some(q(1080, 60)),
            live: Some(q(1080, 60)),
            lower: false,
        };
        assert_eq!(text(&b).as_deref(), Some("1080p60"));
        assert_eq!(
            text(&ShareBadge {
                setting: Some(q(720, 30)),
                ..ShareBadge::default()
            })
            .as_deref(),
            Some("720p30"),
            "before a second is measured"
        );
        // "Source": the source's real height.
        assert_eq!(
            text(&ShareBadge {
                setting: Some(q(1440, 60)),
                ..ShareBadge::default()
            })
            .as_deref(),
            Some("1440p60")
        );
    }

    /// A rate under 90 % of the setting's is added only on the third slow second in a row; a lower height at once.
    #[test]
    fn a_lower_live_value_is_added_after_three_seconds() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_share_setting(&key(), Some(q(1080, 60)));
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        let mut n = seconds(&feed, t0, 0, (1, 15, 1080), 0);
        assert_eq!(shown(&feed).as_deref(), Some("1080p60"), "one slow second");
        n = seconds(&feed, t0, 1, (1, 15, 1080), n);
        assert_eq!(shown(&feed).as_deref(), Some("1080p60"), "two");
        n = seconds(&feed, t0, 2, (1, 15, 1080), n);
        assert_eq!(
            shown(&feed).as_deref(),
            Some("1080p60 · now 1080p15"),
            "three slow seconds in a row"
        );
        // The low simulcast layer: lower at once, and back when the layer goes up again.
        n = seconds(&feed, t0, 3, (1, 15, 720), n);
        assert_eq!(shown(&feed).as_deref(), Some("1080p60 · now 720p15"));
        seconds(&feed, t0, 4, (1, 60, 1080), n);
        assert_eq!(shown(&feed).as_deref(), Some("1080p60"), "recovered");
    }

    #[test]
    fn one_slow_second_does_not_flicker() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_share_setting(&key(), Some(q(1080, 60)));
        feed.set_remote_at(&[(key(), sized(0, 1080))].into_iter().collect(), t0);
        let mut n = 0;
        for (s, fps) in [60, 30, 60, 30, 60, 60].into_iter().enumerate() {
            n = seconds(&feed, t0, s as u64, (1, fps, 1080), n);
            assert_eq!(
                shown(&feed).as_deref(),
                Some("1080p60"),
                "second {s} at {fps} fps"
            );
        }
    }

    /// A sharer whose device sends no setting: the tile reads what arrives, and nothing before a second is measured.
    #[test]
    fn an_older_sharer_shows_the_live_value_only() {
        let feed = FrameFeed::inline();
        let t0 = Instant::now();
        feed.set_remote_at(&[(key(), sized(0, 720))].into_iter().collect(), t0);
        assert_eq!(shown(&feed), None, "nothing measured yet");
        seconds(&feed, t0, 0, (1, 15, 720), 0);
        assert_eq!(shown(&feed).as_deref(), Some("720p15"));
        assert_eq!(
            words(&feed.badge(&key()).expect("badge")).as_deref(),
            Some("720p 15 frames per second")
        );
    }

    /// The own preview reads the chosen setting only, whatever it sends.
    #[test]
    fn the_own_preview_shows_only_the_setting() {
        let feed = FrameFeed::inline();
        feed.set_own_setting(ShareOptions {
            fps: 60,
            ..ShareOptions::default()
        });
        feed.set_local(&[(ShareKind::Screen, sized(1, 1080))].into_iter().collect());
        let own = feed.own_badge().expect("the own share's badge");
        assert_eq!(own.live, None);
        assert_eq!(text(&own).as_deref(), Some("1080p60"));
    }

    /// `voice-sim quality`'s states, as the GPUI-only goldens hold them still.
    #[cfg(feature = "test-hooks")]
    #[test]
    fn the_simulated_badge_reads_each_state() {
        let shown = |spec: &str| super::super::sim_badge(spec).and_then(|b| text(&b));
        assert_eq!(shown("1080p60").as_deref(), Some("1080p60"));
        assert_eq!(
            shown("1080p60/720p15").as_deref(),
            Some("1080p60 · now 720p15")
        );
        assert_eq!(shown("/720p15").as_deref(), Some("720p15"));
        assert_eq!(super::super::sim_badge("fast"), None);
    }

    #[test]
    /// Final fixes D14: a lowered share says "{setting}, lowered", never the live numbers (they go stale in the name).
    fn the_spoken_badge_says_frames_per_second_and_lowered() {
        let b = ShareBadge {
            setting: Some(q(1080, 60)),
            live: Some(q(720, 15)),
            lower: true,
        };
        assert_eq!(
            words(&b).as_deref(),
            Some("1080p 60 frames per second, lowered"),
            "no live numbers: the name changes only when the share is lowered or not"
        );
        assert_eq!(text(&b).as_deref(), Some("1080p60 · now 720p15"));
        assert_eq!(
            words(&ShareBadge { lower: false, ..b }).as_deref(),
            Some("1080p 60 frames per second")
        );
    }
}
