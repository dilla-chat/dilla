//! What this device's coarse call statistics report says (op 58, protocol/09 § Voice, "Call stats"): the kind of path
//! the call goes by, its ping and loss, and since the report before the frames it encrypted and
//! those of the others it could not decrypt. Pure: the call's
//! loop (`session.rs`) counts, reads the link and sends. A report holds no address, port or id, and nothing here logs.

use std::collections::HashMap;

use dilla_client::features::voice::CallStatsReport;
use dilla_media::LinkRead;
use dilla_media::room::{IceCandidateType, IceServerTransportProtocol, LinkPath};

/// The most a report's counter may say: the instance refuses the whole report above it.
const COUNTER_MAX: u64 = 1 << 20;
/// The longest ping a report may say, in ms.
const RTT_MAX_MS: u32 = 60_000;

/// What a call counted since its media started.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Totals {
    /// The frames this device encrypted.
    pub encrypted: u64,
    /// The others' frames it could not decrypt.
    pub undecrypted: u64,
}

/// What one call has reported so far. A call starts with a new one.
#[derive(Debug, Default)]
pub(super) struct Reported {
    /// The part of the call's totals that the sent reports hold.
    totals: Totals,
    /// Each inbound stream's packets received and lost when the last report was sent.
    inbound: HashMap<String, (u64, i64)>,
}

impl Reported {
    /// Offers `send` the report of `totals` and `link`. The next report counts from here only if `send` answers that it
    /// went out; one held back (throttled, offline) is counted in the next.
    pub fn offer(
        &mut self,
        totals: Totals,
        link: &LinkRead,
        send: impl FnOnce(CallStatsReport) -> bool,
    ) {
        if let Some(report) = self.report(totals, link)
            && send(report)
        {
            self.sent(&report, totals, link);
        }
    }

    /// `None` while the path or its ping is not known: a report has no way to say "unknown", and what was counted
    /// meanwhile goes with the next one.
    fn report(&self, totals: Totals, link: &LinkRead) -> Option<CallStatsReport> {
        let (candidate_type, relay_protocol) = path_codes(&link.path?);
        let rtt_ms = u64::from(link.rtt_ms?.min(RTT_MAX_MS));
        Some(CallStatsReport {
            candidate_type,
            relay_protocol,
            rtt_ms,
            fraction_lost_permille: self.loss_permille(link),
            decrypt_failures: since(totals.undecrypted, self.totals.undecrypted),
            frames_encrypted: since(totals.encrypted, self.totals.encrypted),
        })
    }

    /// The loss since the last report ([`LinkRead::loss_since`]). A stream that began after it counts from its start. The
    /// far end's own figure covers its latest interval only, which may be shorter.
    fn loss_permille(&self, link: &LinkRead) -> u64 {
        let mut before = LinkRead {
            inbound_packets: self.inbound.clone(),
            ..LinkRead::default()
        };
        for id in link.inbound_packets.keys() {
            before.inbound_packets.entry(id.clone()).or_default();
        }
        (link.loss_since(&before) * 10.0).round().clamp(0.0, 1000.0) as u64
    }

    fn sent(&mut self, report: &CallStatsReport, totals: Totals, link: &LinkRead) {
        // What a full counter left out stays to be reported; a total that went down is counted from where it is now.
        let reach = |was: u64, reported: u64, now: u64| was.saturating_add(reported).min(now);
        self.totals = Totals {
            encrypted: reach(
                self.totals.encrypted,
                report.frames_encrypted,
                totals.encrypted,
            ),
            undecrypted: reach(
                self.totals.undecrypted,
                report.decrypt_failures,
                totals.undecrypted,
            ),
        };
        self.inbound = link.inbound_packets.clone();
    }
}

/// A counter's growth, at most what a report may say; 0 when it went down.
fn since(now: u64, was: u64) -> u64 {
    now.saturating_sub(was).min(COUNTER_MAX)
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

    fn totals(encrypted: u64, undecrypted: u64) -> Totals {
        Totals {
            encrypted,
            undecrypted,
        }
    }

    fn counters(r: &CallStatsReport) -> (u64, u64) {
        (r.frames_encrypted, r.decrypt_failures)
    }

    /// Offers the report of `now` to a client that takes it (`sends`) or holds it back: the report it was offered.
    fn offered(reported: &mut Reported, now: Totals, sends: bool) -> CallStatsReport {
        let mut seen = None;
        reported.offer(now, &direct(), |report| {
            seen = Some(report);
            sends
        });
        seen.expect("a report is offered")
    }

    fn send(reported: &mut Reported, now: Totals) -> CallStatsReport {
        offered(reported, now, true)
    }

    #[test]
    fn a_call_s_first_report_has_its_totals_and_the_next_the_difference() {
        let mut reported = Reported::default();
        assert_eq!(counters(&send(&mut reported, totals(500, 3))), (500, 3));
        assert_eq!(counters(&send(&mut reported, totals(1_010, 4))), (510, 1));
        assert_eq!(counters(&send(&mut reported, totals(1_010, 4))), (0, 0));
    }

    /// The client takes one report about every 10 s and is offered one every 2 s: those it holds back move nothing, and
    /// the next one it takes has all that was counted since the last it took.
    #[test]
    fn a_refused_offer_goes_with_the_next_report() {
        let mut reported = Reported::default();
        send(&mut reported, totals(500, 3));
        assert_eq!(
            counters(&offered(&mut reported, totals(600, 4), false)),
            (100, 1)
        );
        assert_eq!(
            counters(&offered(&mut reported, totals(700, 5), false)),
            (200, 2)
        );
        assert_eq!(counters(&send(&mut reported, totals(1_000, 6))), (500, 3));
        assert_eq!(counters(&send(&mut reported, totals(1_100, 6))), (100, 0));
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
        // A stream the last report did not know counts from its start.
        let first = packets(95, 5);
        assert_eq!(loss(&reported, &first), 50, "5 of 100");
        reported.offer(Totals::default(), &first, |_| false);
        assert_eq!(loss(&reported, &first), 50, "a refused offer moves nothing");
        reported.offer(Totals::default(), &first, |_| true);
        assert_eq!(loss(&reported, &packets(1_094, 6)), 1, "1 of 1000");
        // The far end's own figure, when it is the worse one, never above the bound.
        let remote = LinkRead {
            remote_fraction_lost: Some(1.5),
            ..packets(1_094, 6)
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
}
