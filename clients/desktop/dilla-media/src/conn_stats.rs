//! Connection statistics (2026-12-18, spec `2026-12-18-connection-stats-design.md`): pure readers over one
//! `get_stats` report for the voice panel's "Connection" popover. Nothing here logs, and nothing here goes to the
//! server: a read holds codec names, counters and sizes, no address, port, URL or identity.

use std::collections::HashMap;

use livekit::webrtc::stats::{QualityLimitationReason, RtcStats};

use crate::ShareKind;
use crate::room::{LinkPath, link_path_of, rtt_ms_of};

/// The local track ids of what this device sends, to tell the microphone's stream from a share's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalSources {
    pub mic: Option<String>,
    pub camera: Option<String>,
    pub screen: Option<String>,
}

/// What holds a video send back (the encoder's quality limitation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Limitation {
    None,
    Bandwidth,
    Cpu,
    Other,
}

/// The microphone's outbound stream.
#[derive(Clone, Debug, PartialEq)]
pub struct MicSend {
    /// The negotiated codec's mime type, `audio/opus`.
    pub mime: String,
    pub clock_hz: u32,
    pub bytes_sent: u64,
    pub packets_sent: u64,
    /// Packets the far end reports lost; `None` until its first report.
    pub remote_lost: Option<i64>,
}

/// One share's video send: its top active layer, with the bytes of all its layers.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoSend {
    pub source: ShareKind,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub limit: Limitation,
    pub mime: String,
    pub bytes_sent: u64,
}

/// One read of the connection. An entry the report does not have reads `None` (unread), never 0.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConnRead {
    pub rtt_ms: Option<u32>,
    pub jitter_ms: Option<u32>,
    pub mic: Option<MicSend>,
    /// Bytes received by inbound audio stream id.
    pub inbound_audio_bytes: HashMap<String, u64>,
    /// Screen first, then camera.
    pub videos: Vec<VideoSend>,
    pub path: Option<LinkPath>,
}

impl ConnRead {
    /// The read of the publisher's and the subscriber's reports: ping and path from the publisher's connection, else
    /// the subscriber's (as [`crate::Call::link`]).
    pub fn of(publisher: &[RtcStats], subscriber: &[RtcStats], sources: &LocalSources) -> ConnRead {
        ConnRead {
            rtt_ms: rtt_ms_of(publisher).or_else(|| rtt_ms_of(subscriber)),
            jitter_ms: jitter_ms_of(publisher, subscriber),
            mic: mic_send_of(publisher, sources.mic.as_deref()),
            // Every inbound audio stream, others' screen-share audio too: for the receive rate only. People are
            // counted from PeerSets::audio, never from streams.
            inbound_audio_bytes: subscriber
                .iter()
                .filter_map(|s| match s {
                    RtcStats::InboundRtp(i) if i.stream.kind == "audio" => {
                        Some((i.rtc.id.clone(), i.inbound.bytes_received))
                    }
                    _ => None,
                })
                .collect(),
            videos: video_sends_of(publisher, sources),
            path: link_path_of(publisher).or_else(|| link_path_of(subscriber)),
        }
    }
}

/// The largest audio jitter, inbound or as the far end reports it, in whole ms; `None` with no audio entry.
pub fn jitter_ms_of(publisher: &[RtcStats], subscriber: &[RtcStats]) -> Option<u32> {
    publisher
        .iter()
        .chain(subscriber)
        .filter_map(|s| match s {
            RtcStats::InboundRtp(i) if i.stream.kind == "audio" => Some(i.received.jitter),
            RtcStats::RemoteInboundRtp(r) if r.stream.kind == "audio" => Some(r.received.jitter),
            _ => None,
        })
        .reduce(f64::max)
        .map(|s| (s * 1000.0).round().clamp(0.0, f64::from(u32::MAX)) as u32)
}

/// The track id a stream's media source names, if the report has that source.
fn track_of<'a>(report: &'a [RtcStats], media_source_id: &str) -> Option<&'a str> {
    report.iter().find_map(|s| match s {
        RtcStats::MediaSource(m) if m.rtc.id == media_source_id => {
            Some(m.source.track_identifier.as_str())
        }
        _ => None,
    })
}

/// A stream's codec: its mime type and clock rate, empty and 0 when the report has no such codec.
fn codec_of(report: &[RtcStats], codec_id: &str) -> (String, u32) {
    report
        .iter()
        .find_map(|s| match s {
            RtcStats::Codec(c) if c.rtc.id == codec_id => {
                Some((c.codec.mime_type.clone(), c.codec.clock_rate))
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// The microphone's outbound audio stream: the one whose media source is the mic track, else the only audio stream.
pub fn mic_send_of(publisher: &[RtcStats], mic: Option<&str>) -> Option<MicSend> {
    let audio: Vec<_> = publisher
        .iter()
        .filter_map(|s| match s {
            RtcStats::OutboundRtp(o) if o.stream.kind == "audio" => Some(o),
            _ => None,
        })
        .collect();
    let out = match mic {
        Some(track) => audio
            .iter()
            .copied()
            .find(|o| track_of(publisher, &o.outbound.media_source_id) == Some(track)),
        None if audio.len() == 1 => Some(audio[0]),
        None => None,
    }?;
    let (mime, clock_hz) = codec_of(publisher, &out.stream.codec_id);
    let remote_lost = publisher.iter().find_map(|s| match s {
        RtcStats::RemoteInboundRtp(r) if r.remote_inbound.local_id == out.rtc.id => {
            Some(r.received.packets_lost)
        }
        _ => None,
    });
    Some(MicSend {
        mime,
        clock_hz,
        bytes_sent: out.sent.bytes_sent,
        packets_sent: out.sent.packets_sent,
        remote_lost,
    })
}

impl Limitation {
    fn of(reason: QualityLimitationReason) -> Self {
        match reason {
            QualityLimitationReason::None => Limitation::None,
            QualityLimitationReason::Bandwidth => Limitation::Bandwidth,
            QualityLimitationReason::Cpu => Limitation::Cpu,
            QualityLimitationReason::Other => Limitation::Other,
        }
    }
}

/// The camera's and the screen's video sends, screen first; a stream of an unknown track is skipped.
pub fn video_sends_of(publisher: &[RtcStats], sources: &LocalSources) -> Vec<VideoSend> {
    [
        (ShareKind::Screen, sources.screen.as_deref()),
        (ShareKind::Camera, sources.camera.as_deref()),
    ]
    .into_iter()
    .filter_map(|(kind, track)| {
        let track = track?;
        let layers: Vec<_> = publisher
            .iter()
            .filter_map(|s| match s {
                RtcStats::OutboundRtp(o)
                    if o.stream.kind == "video"
                        && track_of(publisher, &o.outbound.media_source_id) == Some(track) =>
                {
                    Some(o)
                }
                _ => None,
            })
            .collect();
        let top = layers
            .iter()
            // An active layer not yet encoded has no size: unread, never "0 × 0 · 0 fps".
            .filter(|o| o.outbound.active && o.outbound.frame_width > 0)
            .max_by_key(|o| o.outbound.frame_width)?;
        let (mime, _) = codec_of(publisher, &top.stream.codec_id);
        Some(VideoSend {
            source: kind,
            width: top.outbound.frame_width,
            height: top.outbound.frame_height,
            fps: top.outbound.frames_per_second,
            limit: Limitation::of(top.outbound.quality_limitation_reason),
            mime,
            bytes_sent: layers.iter().map(|o| o.sent.bytes_sent).sum(),
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use livekit::webrtc::stats::{self as st, IceCandidateType, IceServerTransportProtocol};

    fn media_source(id: &str, track: &str, kind: &str) -> RtcStats {
        let mut m = st::MediaSourceStats::default();
        m.rtc.id = id.into();
        m.source.track_identifier = track.into();
        m.source.kind = kind.into();
        RtcStats::MediaSource(m)
    }

    fn codec(id: &str, mime: &str, clock: u32) -> RtcStats {
        let mut c = st::CodecStats::default();
        c.rtc.id = id.into();
        c.codec.mime_type = mime.into();
        c.codec.clock_rate = clock;
        RtcStats::Codec(c)
    }

    fn audio_out(id: &str, source: &str, packets: u64, bytes: u64) -> RtcStats {
        let mut o = st::OutboundRtpStats::default();
        o.rtc.id = id.into();
        o.stream.kind = "audio".into();
        o.stream.codec_id = "c-opus".into();
        o.outbound.media_source_id = source.into();
        o.sent.packets_sent = packets;
        o.sent.bytes_sent = bytes;
        RtcStats::OutboundRtp(o)
    }

    struct Layer {
        width: u32,
        height: u32,
        active: bool,
        bytes: u64,
        limit: QualityLimitationReason,
    }

    fn layer(width: u32, height: u32, active: bool, bytes: u64) -> Layer {
        Layer {
            width,
            height,
            active,
            bytes,
            limit: QualityLimitationReason::None,
        }
    }

    fn video_out(id: &str, source: &str, l: Layer) -> RtcStats {
        let mut o = st::OutboundRtpStats::default();
        o.rtc.id = id.into();
        o.stream.kind = "video".into();
        o.stream.codec_id = "c-vp8".into();
        o.outbound.media_source_id = source.into();
        o.outbound.active = l.active;
        o.outbound.frame_width = l.width;
        o.outbound.frame_height = l.height;
        o.outbound.frames_per_second = 30.0;
        o.outbound.quality_limitation_reason = l.limit;
        o.sent.bytes_sent = l.bytes;
        RtcStats::OutboundRtp(o)
    }

    fn inbound(id: &str, kind: &str, jitter: f64, bytes: u64) -> RtcStats {
        let mut i = st::InboundRtpStats::default();
        i.rtc.id = id.into();
        i.stream.kind = kind.into();
        i.received.jitter = jitter;
        i.inbound.bytes_received = bytes;
        RtcStats::InboundRtp(i)
    }

    fn remote_inbound(local_id: &str, kind: &str, jitter: f64, lost: i64) -> RtcStats {
        let mut r = st::RemoteInboundRtpStats::default();
        r.rtc.id = format!("ri-{local_id}");
        r.stream.kind = kind.into();
        r.received.jitter = jitter;
        r.received.packets_lost = lost;
        r.remote_inbound.local_id = local_id.into();
        RtcStats::RemoteInboundRtp(r)
    }

    fn sources() -> LocalSources {
        LocalSources {
            mic: Some("TR_mic".into()),
            camera: Some("TR_cam".into()),
            screen: Some("TR_screen".into()),
        }
    }

    fn mic_report() -> Vec<RtcStats> {
        vec![
            codec("c-opus", "audio/opus", 48_000),
            media_source("ms-mic", "TR_mic", "audio"),
            media_source("ms-screen-audio", "TR_screen_audio", "audio"),
            audio_out("out-screen-audio", "ms-screen-audio", 900, 90_000),
            audio_out("out-mic", "ms-mic", 14_210, 1_420_000),
        ]
    }

    fn video_report(layers: Vec<(&str, &str, Layer)>) -> Vec<RtcStats> {
        let mut r = vec![
            codec("c-vp8", "video/VP8", 90_000),
            media_source("ms-cam", "TR_cam", "video"),
            media_source("ms-screen", "TR_screen", "video"),
            media_source("ms-other", "TR_other", "video"),
        ];
        r.extend(layers.into_iter().map(|(id, src, l)| video_out(id, src, l)));
        r
    }

    #[test]
    fn jitter_is_the_largest_audio_jitter_in_ms() {
        let subscriber = vec![
            inbound("in-a", "audio", 0.012, 10),
            inbound("in-v", "video", 0.300, 10),
        ];
        let publisher = vec![remote_inbound("out-mic", "audio", 0.041, 0)];
        assert_eq!(jitter_ms_of(&publisher, &subscriber), Some(41));
    }

    #[test]
    fn jitter_is_none_without_audio_entries() {
        let subscriber = vec![inbound("in-v", "video", 0.300, 10)];
        assert_eq!(jitter_ms_of(&[], &subscriber), None);
        assert_eq!(jitter_ms_of(&[], &[]), None);
    }

    #[test]
    fn mic_send_picks_the_mic_not_screen_audio() {
        let mic = mic_send_of(&mic_report(), Some("TR_mic")).unwrap();
        assert_eq!(mic.packets_sent, 14_210);
        assert_eq!(mic.bytes_sent, 1_420_000);
        assert_eq!(mic.mime, "audio/opus");
        assert_eq!(mic.clock_hz, 48_000);
    }

    #[test]
    fn without_a_mic_id_only_a_lone_audio_stream_is_the_mic() {
        assert_eq!(mic_send_of(&mic_report(), None), None);
        let lone = vec![
            codec("c-opus", "audio/opus", 48_000),
            audio_out("out-mic", "ms-mic", 7, 70),
        ];
        assert_eq!(mic_send_of(&lone, None).unwrap().packets_sent, 7);
    }

    #[test]
    fn mic_remote_lost_is_none_before_the_first_remote_report() {
        assert_eq!(
            mic_send_of(&mic_report(), Some("TR_mic"))
                .unwrap()
                .remote_lost,
            None
        );
    }

    #[test]
    fn mic_remote_lost_matches_by_local_id() {
        let mut report = mic_report();
        report.push(remote_inbound("out-screen-audio", "audio", 0.0, 9));
        report.push(remote_inbound("out-mic", "audio", 0.0, 441));
        assert_eq!(
            mic_send_of(&report, Some("TR_mic")).unwrap().remote_lost,
            Some(441)
        );
    }

    #[test]
    fn inbound_audio_bytes_skip_video() {
        let subscriber = vec![
            inbound("in-a", "audio", 0.0, 1_000),
            inbound("in-b", "audio", 0.0, 2_000),
            inbound("in-v", "video", 0.0, 9_000),
        ];
        let read = ConnRead::of(&[], &subscriber, &sources());
        assert_eq!(
            read.inbound_audio_bytes,
            HashMap::from([("in-a".to_owned(), 1_000), ("in-b".to_owned(), 2_000)])
        );
    }

    #[test]
    fn screen_share_reports_its_top_active_layer_and_summed_bytes() {
        let report = video_report(vec![
            ("l0", "ms-screen", layer(1280, 720, true, 100)),
            ("l1", "ms-screen", layer(1920, 1080, true, 900)),
        ]);
        let sends = video_sends_of(&report, &sources());
        assert_eq!(sends.len(), 1);
        let s = &sends[0];
        assert_eq!(
            (s.source, s.width, s.height, s.bytes_sent),
            (ShareKind::Screen, 1920, 1080, 1000)
        );
        assert_eq!(s.mime, "video/VP8");
        assert_eq!(s.fps, 30.0);
    }

    #[test]
    fn an_inactive_top_layer_is_skipped() {
        let report = video_report(vec![
            ("l0", "ms-screen", layer(1280, 720, true, 100)),
            ("l1", "ms-screen", layer(1920, 1080, false, 900)),
        ]);
        let s = &video_sends_of(&report, &sources())[0];
        assert_eq!((s.width, s.height, s.bytes_sent), (1280, 720, 1000));
    }

    #[test]
    fn camera_and_screen_are_two_sends_screen_first() {
        let report = video_report(vec![
            ("cam", "ms-cam", layer(640, 480, true, 50)),
            ("other", "ms-other", layer(320, 240, true, 5)),
            ("scr", "ms-screen", layer(1920, 1080, true, 500)),
        ]);
        let kinds: Vec<ShareKind> = video_sends_of(&report, &sources())
            .iter()
            .map(|s| s.source)
            .collect();
        assert_eq!(kinds, vec![ShareKind::Screen, ShareKind::Camera]);
        let sizes: Vec<(u32, u64)> = video_sends_of(&report, &sources())
            .iter()
            .map(|s| (s.width, s.bytes_sent))
            .collect();
        assert_eq!(sizes, vec![(1920, 500), (640, 50)]);
    }

    #[test]
    fn screen_layers_without_a_screen_track_are_not_a_send() {
        let report = video_report(vec![
            ("cam", "ms-cam", layer(640, 480, true, 50)),
            ("scr", "ms-screen", layer(1920, 1080, true, 500)),
        ]);
        let no_screen = LocalSources {
            screen: None,
            ..sources()
        };
        let kinds: Vec<ShareKind> = video_sends_of(&report, &no_screen)
            .iter()
            .map(|s| s.source)
            .collect();
        assert_eq!(kinds, vec![ShareKind::Camera]);
        let neither = LocalSources {
            mic: None,
            camera: None,
            screen: None,
        };
        assert!(video_sends_of(&report, &neither).is_empty());
    }

    #[test]
    fn a_screen_not_yet_encoded_leaves_the_camera_alone() {
        let report = video_report(vec![
            ("cam", "ms-cam", layer(640, 480, true, 50)),
            ("scr", "ms-screen", layer(0, 0, true, 0)),
        ]);
        let kinds: Vec<ShareKind> = video_sends_of(&report, &sources())
            .iter()
            .map(|s| s.source)
            .collect();
        assert_eq!(kinds, vec![ShareKind::Camera]);
    }

    #[test]
    fn an_active_send_not_yet_encoded_is_unread() {
        let report = video_report(vec![("cam", "ms-cam", layer(0, 0, true, 0))]);
        assert!(video_sends_of(&report, &sources()).is_empty());
    }

    #[test]
    fn limitation_maps_none_bandwidth_cpu_other() {
        for (reason, limit) in [
            (QualityLimitationReason::None, Limitation::None),
            (QualityLimitationReason::Bandwidth, Limitation::Bandwidth),
            (QualityLimitationReason::Cpu, Limitation::Cpu),
            (QualityLimitationReason::Other, Limitation::Other),
        ] {
            let mut l = layer(640, 480, true, 1);
            l.limit = reason;
            let report = video_report(vec![("cam", "ms-cam", l)]);
            assert_eq!(video_sends_of(&report, &sources())[0].limit, limit);
        }
    }

    #[test]
    fn no_video_means_no_sends() {
        assert!(video_sends_of(&mic_report(), &sources()).is_empty());
    }

    #[test]
    fn a_relayed_pair_reads_its_path() {
        let mut pair = st::CandidatePairStats::default();
        pair.rtc.id = "pair-1".into();
        pair.candidate_pair.local_candidate_id = "local-1".into();
        pair.candidate_pair.current_round_trip_time = 0.088;
        pair.candidate_pair.responses_received = 3;
        let mut transport = st::TransportStats::default();
        transport.transport.selected_candidate_pair_id = "pair-1".into();
        let mut local = st::LocalCandidateStats::default();
        local.rtc.id = "local-1".into();
        local.local_candidate.protocol = "udp".into();
        local.local_candidate.candidate_type = Some(IceCandidateType::Relay);
        local.local_candidate.relay_protocol = Some(IceServerTransportProtocol::Tcp);
        let publisher = vec![
            RtcStats::LocalCandidate(local),
            RtcStats::CandidatePair(pair),
            RtcStats::Transport(transport),
        ];
        let read = ConnRead::of(&publisher, &[], &sources());
        let path = read.path.unwrap();
        assert_eq!(path.candidate, IceCandidateType::Relay);
        assert_eq!(path.relay, Some(IceServerTransportProtocol::Tcp));
        assert_eq!(read.rtt_ms, Some(88));
    }

    #[test]
    fn an_empty_report_reads_all_unread() {
        let read = ConnRead::of(&[], &[], &sources());
        assert_eq!(
            (read.rtt_ms, read.jitter_ms, read.mic, read.path),
            (None, None, None, None)
        );
        assert!(read.videos.is_empty());
        assert!(read.inbound_audio_bytes.is_empty());
    }
}
