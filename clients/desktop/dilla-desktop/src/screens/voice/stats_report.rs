//! What this device's coarse call statistics report says (op 58, protocol/09 § Voice, "Call stats"): the kind of path
//! the call goes by, its ping and loss, and the frames encrypted and refused since the report before. Pure: the call's
//! loop (`session.rs`) counts, reads the link and sends. A report holds no address, port or id, and nothing here logs.

use std::time::{Duration, Instant};

use dilla_client::features::voice::{CallStatsReport, STATS_EVERY};
use dilla_media::LinkRead;
use dilla_media::room::{IceCandidateType, IceServerTransportProtocol, LinkPath};

/// How often the call's loop makes a report: a little over [`STATS_EVERY`], the least time the client leaves between
/// two, so a tick that runs a moment early is not held back until the next one.
pub(super) const REPORT_EVERY: Duration = STATS_EVERY.saturating_add(Duration::from_millis(250));
/// The most a report's counter may say: the instance refuses the whole report above it.
const COUNTER_MAX: u64 = 1 << 20;
/// The longest ping a report may say, in ms.
const RTT_MAX_MS: u32 = 60_000;

/// What a call counted since its media started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Totals {
    pub encrypted: u64,
    pub failed: u64,
}

/// What one call has reported so far. A call starts with a new one.
#[derive(Debug, Default)]
pub(super) struct Reported {
    /// The part of the call's totals that the sent reports hold.
    totals: Totals,
    /// The link as the last sent report read it (before the first, the call's first read): loss is counted from it.
    link: Option<LinkRead>,
}

impl Reported {
    /// The link was read: the call's first read is where the first report's loss counts from.
    pub fn link_read(&mut self, link: &LinkRead) {
        if self.link.is_none() {
            self.link = Some(link.clone());
        }
    }

    /// The report to send now, or `None` while the path or its ping is not known: a report has no way to say
    /// "unknown", and what was counted meanwhile goes with the next one.
    pub fn report(&self, totals: Totals, link: &LinkRead) -> Option<CallStatsReport> {
        let (candidate_type, relay_protocol) = path_codes(&link.path?);
        let rtt_ms = u64::from(link.rtt_ms?.min(RTT_MAX_MS));
        let loss_pct = self.link.as_ref().map_or(0.0, |was| link.loss_since(was));
        Some(CallStatsReport {
            candidate_type,
            relay_protocol,
            rtt_ms,
            fraction_lost_permille: (loss_pct * 10.0).round().clamp(0.0, 1000.0) as u64,
            decrypt_failures: since(totals.failed, self.totals.failed),
            frames_encrypted: since(totals.encrypted, self.totals.encrypted),
        })
    }

    /// `report`, made of `totals` and `link`, went out: the next one counts from here. Never called for a report that
    /// was held back, so its counts are in the next one.
    pub fn sent(&mut self, report: &CallStatsReport, totals: Totals, link: &LinkRead) {
        // What a full counter left out stays to be reported; a total that went down is counted from where it is now.
        let reach = |was: u64, reported: u64, now: u64| was.saturating_add(reported).min(now);
        self.totals = Totals {
            encrypted: reach(
                self.totals.encrypted,
                report.frames_encrypted,
                totals.encrypted,
            ),
            failed: reach(self.totals.failed, report.decrypt_failures, totals.failed),
        };
        self.link = Some(link.clone());
    }
}

/// A counter's growth, at most what a report may say; 0 when it went down.
fn since(now: u64, was: u64) -> u64 {
    now.saturating_sub(was).min(COUNTER_MAX)
}

/// The last link read, unless it is older than a report's period: the reads since then failed, so it says nothing of
/// the link now.
pub(super) fn current(last: Option<&(Instant, LinkRead)>, now: Instant) -> Option<&LinkRead> {
    last.filter(|(at, _)| now.saturating_duration_since(*at) < STATS_EVERY)
        .map(|(_, link)| link)
}

/// A path as the report's candidate type and, for a relay only (the instance refuses it otherwise), its relay protocol.
fn path_codes(path: &LinkPath) -> (u64, Option<u64>) {
    match path.candidate {
        IceCandidateType::Host => (0, None),
        IceCandidateType::Srflx => (1, None),
        IceCandidateType::Prflx => (2, None),
        IceCandidateType::Relay => (
            3,
            path.relay.map(|protocol| match protocol {
                IceServerTransportProtocol::Udp => 0,
                IceServerTransportProtocol::Tcp => 1,
                IceServerTransportProtocol::Tls => 2,
            }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dilla_media::room::LinkProtocol;

    fn link(candidate: IceCandidateType, relay: Option<IceServerTransportProtocol>) -> LinkRead {
        LinkRead {
            rtt_ms: Some(42),
            path: Some(LinkPath {
                candidate,
                protocol: LinkProtocol::Udp,
                relay,
            }),
            ..LinkRead::default()
        }
    }

    fn direct() -> LinkRead {
        link(IceCandidateType::Host, None)
    }

    /// `link` with one inbound stream's packets received and lost so far.
    fn packets(received: u64, lost: i64) -> LinkRead {
        LinkRead {
            inbound_packets: [("in".to_owned(), (received, lost))].into(),
            ..direct()
        }
    }

    fn totals(encrypted: u64, failed: u64) -> Totals {
        Totals { encrypted, failed }
    }

    fn counters(r: &CallStatsReport) -> (u64, u64) {
        (r.frames_encrypted, r.decrypt_failures)
    }

    /// Makes the report of `now` and has it sent.
    fn send(reported: &mut Reported, now: Totals) -> CallStatsReport {
        let link = direct();
        let report = reported.report(now, &link).expect("a path is known");
        reported.sent(&report, now, &link);
        report
    }

    #[test]
    fn a_call_s_first_report_has_its_totals_and_the_next_the_difference() {
        let mut reported = Reported::default();
        assert_eq!(counters(&send(&mut reported, totals(500, 3))), (500, 3));
        assert_eq!(counters(&send(&mut reported, totals(1_010, 4))), (510, 1));
        assert_eq!(counters(&send(&mut reported, totals(1_010, 4))), (0, 0));
    }

    #[test]
    fn a_report_held_back_goes_with_the_next_one() {
        let mut reported = Reported::default();
        send(&mut reported, totals(500, 3));
        // Made, but the client held it back (its throttle, or offline): `sent` is not called.
        let held = reported.report(totals(1_000, 5), &direct()).unwrap();
        assert_eq!(counters(&held), (500, 2));
        assert_eq!(counters(&send(&mut reported, totals(1_500, 6))), (1_000, 3));
    }

    #[test]
    fn a_new_call_counts_from_zero() {
        let mut reported = Reported::default();
        send(&mut reported, totals(90_000, 40));
        let mut next = Reported::default();
        assert_eq!(counters(&send(&mut next, totals(20, 1))), (20, 1));
    }

    #[test]
    fn a_total_that_went_down_reports_zero_and_counts_on_from_there() {
        let mut reported = Reported::default();
        send(&mut reported, totals(5_000, 10));
        assert_eq!(counters(&send(&mut reported, totals(100, 12))), (0, 2));
        assert_eq!(counters(&send(&mut reported, totals(150, 12))), (50, 0));
    }

    #[test]
    fn no_report_while_the_path_or_its_ping_is_unknown() {
        let mut reported = Reported::default();
        let now = totals(500, 0);
        let no_path = LinkRead {
            path: None,
            ..direct()
        };
        assert_eq!(reported.report(now, &no_path), None);
        let no_ping = LinkRead {
            rtt_ms: None,
            ..direct()
        };
        assert_eq!(reported.report(now, &no_ping), None);
        // What was counted meanwhile is in the first report.
        assert_eq!(counters(&send(&mut reported, totals(900, 0))), (900, 0));
    }

    /// protocol/09: 0 host, 1 srflx, 2 prflx, 3 relay; the relay's transport 0 udp, 1 tcp, 2 tls, null otherwise.
    #[test]
    fn the_path_is_said_in_the_protocol_s_codes() {
        use IceCandidateType as T;
        use IceServerTransportProtocol as P;
        for (candidate, relay, codes) in [
            (T::Host, None, (0, None)),
            (T::Srflx, None, (1, None)),
            (T::Prflx, None, (2, None)),
            (T::Relay, Some(P::Udp), (3, Some(0))),
            (T::Relay, Some(P::Tcp), (3, Some(1))),
            (T::Relay, Some(P::Tls), (3, Some(2))),
            (T::Relay, None, (3, None)),
            // A relay protocol beside another type is not sent: the instance would refuse the report.
            (T::Srflx, Some(P::Tcp), (1, None)),
        ] {
            let report = Reported::default()
                .report(Totals::default(), &link(candidate, relay))
                .unwrap();
            assert_eq!((report.candidate_type, report.relay_protocol), codes);
        }
    }

    #[test]
    fn the_ping_is_the_link_s_and_within_the_bound() {
        let rtt = |ms| {
            let link = LinkRead {
                rtt_ms: Some(ms),
                ..direct()
            };
            Reported::default()
                .report(Totals::default(), &link)
                .unwrap()
                .rtt_ms
        };
        assert_eq!(rtt(42), 42);
        assert_eq!(rtt(90_000), 60_000);
    }

    #[test]
    fn loss_is_counted_since_the_report_before_in_thousandths() {
        let mut reported = Reported::default();
        let loss = |reported: &Reported, link: &LinkRead| {
            reported
                .report(Totals::default(), link)
                .unwrap()
                .fraction_lost_permille
        };
        // The first report counts from the call's first read, and a later read does not move that.
        reported.link_read(&packets(100, 0));
        reported.link_read(&packets(150, 40));
        let first = packets(195, 5);
        assert_eq!(loss(&reported, &first), 50, "5 of 100");
        let report = reported.report(Totals::default(), &first).unwrap();
        reported.sent(&report, Totals::default(), &first);
        assert_eq!(loss(&reported, &packets(1_194, 6)), 1, "1 of 1000");
        // The far end's own figure, when it is the worse one, never above the bound.
        let remote = LinkRead {
            remote_fraction_lost: Some(1.5),
            ..packets(1_194, 6)
        };
        assert_eq!(loss(&reported, &remote), 1_000);
    }

    /// The bound is `internal/gateway/callstats.go` `Validate`, which `internal/api/callstats.go` runs on every report:
    /// `q.DecryptFailures > 1<<20 || q.FramesEncrypted > 1<<20` is refused.
    #[test]
    fn a_seven_hour_call_stays_under_the_instance_s_bound() {
        const BOUND: u64 = 1 << 20;
        const FRAMES_PER_SECOND: u64 = 50;
        let mut reported = Reported::default();
        let mut sum = 0;
        let end = 7 * 3600;
        for second in (10..=end).step_by(10) {
            let report = send(&mut reported, totals(second * FRAMES_PER_SECOND, 0));
            assert_eq!(report.frames_encrypted, 500);
            sum += report.frames_encrypted;
        }
        assert!(sum > BOUND, "the running total alone would be refused");
        assert_eq!(
            sum,
            end * FRAMES_PER_SECOND,
            "the reports add up to the call"
        );
    }

    #[test]
    fn a_count_over_the_bound_is_spread_over_the_next_reports() {
        const BOUND: u64 = 1 << 20;
        let mut reported = Reported::default();
        // Nothing could be sent for hours.
        let now = totals(2 * BOUND + 7, 5);
        assert_eq!(counters(&send(&mut reported, now)), (BOUND, 5));
        assert_eq!(counters(&send(&mut reported, now)), (BOUND, 0));
        assert_eq!(counters(&send(&mut reported, now)), (7, 0));
    }

    #[test]
    fn a_link_read_older_than_a_report_s_period_is_not_reported() {
        let read_at = Instant::now();
        let last = (read_at, direct());
        assert_eq!(current(None, read_at), None, "no read yet");
        let soon = read_at + Duration::from_secs(4);
        assert_eq!(current(Some(&last), soon), Some(&last.1));
        assert_eq!(current(Some(&last), read_at + STATS_EVERY), None);
    }
}
