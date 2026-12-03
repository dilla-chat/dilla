package media

import (
	"context"
	"errors"
	"fmt"
	"io"
	"strings"
	"time"

	"github.com/livekit/server-sdk-go/v2/pkg/samplebuilder"
	"github.com/pion/rtp"
	"github.com/pion/rtp/codecs"
	"github.com/pion/webrtc/v4"
)

// maxLate is the SDK's own TrackDecryptor default: how many packets the sample builder waits for a
// late one.
const maxLate = 150

func depacketizer(mime string) (rtp.Depacketizer, error) {
	switch strings.ToLower(mime) {
	case strings.ToLower(webrtc.MimeTypeOpus):
		return &codecs.OpusPacket{}, nil
	case strings.ToLower(webrtc.MimeTypeVP8):
		return &codecs.VP8Packet{}, nil
	case strings.ToLower(webrtc.MimeTypeVP9):
		return &codecs.VP9Packet{}, nil
	case strings.ToLower(webrtc.MimeTypeH264):
		return &codecs.H264Packet{}, nil
	}
	return nil, fmt.Errorf("media: no depacketizer for %q", mime)
}

// frameJoiner keeps all samples with one RTP timestamp together. The last frame is flushed at EOF.
// started, not a nil frame, marks an open frame, so an empty sample is still finished as a frame. A
// frame with a truncated sample is incomplete: it is counted as such, never decrypted.
//
// With markerEnds (H.264), a frame is also incomplete when its last sample that carried media did not
// end at the marker bit (RFC 6184 §5.1: the marker is set on the access unit's last packet). An
// access unit is several samples (the sample builder starts one at every partition head: a STAP-A of
// SPS and PPS, then the IDR), so only the frame's last sample is held to the marker. Samples without
// media — padding, an emptied SIF frame, LiveKit's blank frame that closes a cut frame with its own
// timestamp — do not count.
type frameJoiner struct {
	decryptor  *FrameDecryptor
	markerEnds bool
	frame      []byte
	timestamp  uint32
	started    bool
	incomplete bool
	media      bool // a sample with media went into the frame
	ended      bool // the last such sample ended at the marker bit
}

func (j *frameJoiner) add(data []byte, timestamp uint32, marker bool) {
	if j.started && timestamp != j.timestamp {
		j.finish()
	}
	j.frame = append(j.frame, data...)
	j.timestamp = timestamp
	j.started = true
	if len(data) > 0 {
		j.media, j.ended = true, marker
	}
}

// addTruncated adds a sample that lost part of its frame (a cut FU-A run, a VP8 frame without its
// marker packet), which makes its whole frame incomplete.
func (j *frameJoiner) addTruncated(data []byte, timestamp uint32, marker bool) {
	j.add(data, timestamp, marker)
	j.incomplete = true
}

func (j *frameJoiner) finish() {
	if j.started {
		if j.incomplete || j.markerEnds && j.media && !j.ended {
			j.decryptor.dropIncomplete(j.frame)
		} else {
			_, _ = j.decryptor.DecryptFrame(j.frame) // a drop is counted inside; keep reading
		}
		j.frame, j.started, j.incomplete, j.media, j.ended = nil, false, false, false, false
	}
}

// newSampleBuilder is the track's sample builder. Its depacketiser only finds partition heads and
// tails: decryptPackets pops packets, not samples, and depacketizes each sample with a fresh one.
func newSampleBuilder(c webrtc.RTPCodecParameters) (*samplebuilder.SampleBuilder, error) {
	dep, err := depacketizer(c.MimeType)
	if err != nil {
		return nil, err
	}
	return samplebuilder.New(maxLate, dep, c.ClockRate), nil
}

// depacketize joins one sample's payloads with a fresh depacketiser (#220). The sample builder's own
// pion H264Packet keeps a half-filled FU-A buffer across samples: when an SFU forwards around the tail of
// a run (it renumbers what it sends, so the cut shows only as the next timestamp), the builder hands the
// half run on as a sample, the buffer keeps its bytes, and they prefix the next frame's first FU-A NAL —
// and the half frame itself comes out empty, E_SFRAME_MALFORMED_PREFIX of length 0
// (TestAnFUAWithALostTailNeverLeaksIntoTheNextFrame, and LiveKit's blank frames after a publisher left
// mid-frame in TestAnSFUInjectedBlankFrameInAStapAIsRecognisedAsSIF). truncated reports an H.264 sample
// whose FU-A runs do not each run from a start to an end packet, and a VP8 sample whose last packet
// lacks the marker bit; ok is false for a sample a payload of which does not parse, which is discarded
// as the sample builder discards it.
//
// A VP8 frame is one sample (its descriptor's S bit is set on the first packet only) ending at the
// marker, so a sample ending without it was cut: LiveKit closes a frame a departing publisher left half
// sent with a blank frame of the open frame's own timestamp (TestAVP8FrameCutByADepartingPublisherIsIncomplete).
func depacketize(mime string, packets []*rtp.Packet) (data []byte, truncated, ok bool) {
	dep, err := depacketizer(mime)
	if err != nil {
		return nil, false, false
	}
	if strings.EqualFold(mime, webrtc.MimeTypeVP8) && !packets[len(packets)-1].Marker {
		truncated = true
	}
	h264 := strings.EqualFold(mime, webrtc.MimeTypeH264)
	open := false
	for _, p := range packets {
		if h264 && len(p.Payload) >= 2 {
			if p.Payload[0]&0x1f == fuaNALUType {
				start, end := p.Payload[1]&0x80 != 0, p.Payload[1]&0x40 != 0
				if start == open { // a new run inside one, or a run's middle without its start
					truncated = true
				}
				open = !end
			} else if open {
				truncated, open = true, false
			}
		}
		buf, err := dep.Unmarshal(p.Payload)
		if err != nil {
			return nil, false, false
		}
		data = append(data, buf...)
	}
	return data, truncated || open, true
}

// fuaNALUType is the RTP payload type of an H.264 fragmentation unit A (RFC 6184 §5.8).
const fuaNALUType = 28

// DecryptLoop reassembles track's frames and hands each to d, which counts every drop; a drop never
// stops it (SP-15: the SDK's TrackDecryptor returns on the first decrypt error). It returns
// ctx.Err() once ctx ends and nil when the track ends.
//
// Two things the sample builder alone gets wrong, both measured against the pinned SFU:
//   - It starts a new sample at every partition head, and an H.264 STAP-A (SPS+PPS) and the IDR's
//     FU-A are separate heads with one RTP timestamp, so a key access unit came out as two samples
//     (E_SFRAME_NO_VCL_NAL, then E_SFRAME_AUTH: the IDR's AAD lacks the parameter sets). Samples
//     are therefore joined by RTP timestamp, and a frame is decrypted when the next timestamp
//     begins (one frame of latency, which a rig and a bot can afford).
//   - LiveKit's probe padding (livekit-server pkg/sfu/downtrack.go WritePaddingRTP) sets the
//     padding bit and also puts its 255 padding bytes in the payload, so after pion strips the
//     padding a 255-byte zero "payload" is left that parses as a VP8 frame (E_SFRAME_UNKNOWN_KID).
//     A padded packet carries no media; it still goes in, empty, because the sample builder needs
//     its sequence number.
//   - Its depacketiser carries a half FU-A run into the next sample, and it cannot parse LiveKit's
//     H.264 blank frame (#220): samples are depacketised fresh by depacketize, a frame with a cut
//     FU-A run, a VP8 frame without its marker or an H.264 access unit whose last packet lacks it
//     is counted incomplete, and a packet ending in the
//     SIF trailer is counted as sif and goes in empty.
//
// And one thing it cannot do: an Opus packet with an empty payload (the zero-byte audio DTX frame
// of protocol/05) fails pion's OpusPacket.Unmarshal, so the builder never emits it. Such a packet is
// handed to d as its own frame, which counts it as an empty frame on a microphone or screen-audio
// track (and as a drop on any other), and still goes into the builder for its sequence number.
func DecryptLoop(ctx context.Context, track *webrtc.TrackRemote, d *FrameDecryptor) error {
	stop := context.AfterFunc(ctx, func() { _ = track.SetReadDeadline(time.Now()) })
	defer stop()
	read := func() (*rtp.Packet, error) {
		pkt, _, err := track.ReadRTP()
		return pkt, err
	}
	return decryptPackets(ctx, read, track.Codec(), d)
}

// decryptPackets is DecryptLoop over any packet source: read returns io.EOF when the track ends.
func decryptPackets(ctx context.Context, read func() (*rtp.Packet, error), c webrtc.RTPCodecParameters, d *FrameDecryptor) error {
	sb, err := newSampleBuilder(c)
	if err != nil {
		return err
	}
	opus := strings.EqualFold(c.MimeType, webrtc.MimeTypeOpus)
	joiner := frameJoiner{decryptor: d, markerEnds: strings.EqualFold(c.MimeType, webrtc.MimeTypeH264)}
	drain := func(pop func() []*rtp.Packet) {
		for {
			packets := pop()
			if packets == nil {
				return
			}
			marker := packets[len(packets)-1].Marker
			switch data, truncated, ok := depacketize(c.MimeType, packets); {
			case !ok:
			case truncated:
				joiner.addTruncated(data, packets[0].Timestamp, marker)
			default:
				joiner.add(data, packets[0].Timestamp, marker)
			}
		}
	}
	for {
		pkt, err := read()
		if err != nil {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if errors.Is(err, io.EOF) {
				drain(sb.ForcePopPackets)
				joiner.finish()
				return nil
			}
			return err
		}
		switch {
		case pkt.Padding:
			pkt.Payload = nil
		case isSIF(pkt.Payload, d.sif):
			// LiveKit's injected frames are one packet each with the SIF trailer at the end of the
			// payload; its H.264 one is a STAP-A with the trailer after the last NAL, which no
			// depacketiser parses (#220). It is counted here and goes in empty, like padding.
			d.dropSIF()
			pkt.Payload = nil
		case opus && len(pkt.Payload) == 0:
			_, _ = d.DecryptFrame([]byte{}) // counted inside: an empty frame, or a drop off an audio slot
		}
		sb.Push(pkt)
		drain(sb.PopPackets)
	}
}
