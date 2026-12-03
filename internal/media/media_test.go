package media

import (
	"bytes"
	"context"
	"encoding/hex"
	"errors"
	"io"
	"maps"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/livekit/protocol/livekit"
	lksdk "github.com/livekit/server-sdk-go/v2"
	"github.com/pion/rtp"
	"github.com/pion/rtp/codecs"
	"github.com/pion/webrtc/v4"
	"github.com/pion/webrtc/v4/pkg/media/h264reader"

	"github.com/dilla-chat/dilla/internal/sframe"
	"github.com/dilla-chat/dilla/internal/sfu"
	"github.com/dilla-chat/dilla/internal/sfu/sfutest"
)

var (
	base  = [16]byte{0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a, 0x0a}
	alice = [16]byte{0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1, 0xa1}
	bob   = [16]byte{0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0, 0xb0}
	// roster is epoch 1 of a call alice (leaf 0) and bob (leaf 1) are in.
	roster = []sframe.RosterEntry{{Leaf: 0, Device: alice}, {Leaf: 1, Device: bob}}
)

// stableSPS is task 4's hand-built libwebrtc-stable SPS (internal/sframe/h264_test.go).
const stableSPS = "6742c01fda0280f68078442350"

func unhex(t *testing.T, s string) []byte {
	t.Helper()
	b, err := hex.DecodeString(s)
	if err != nil {
		t.Fatalf("hex %q: %v", s, err)
	}
	return b
}

func TestTheZeroValueOfCountersIsReadyToUse(t *testing.T) {
	var c Counters
	n, dropped := c.Snapshot()
	if n != 0 || dropped == nil || len(dropped) != 0 {
		t.Fatalf("zero Counters: %d %v, want 0 and an empty non-nil map", n, dropped)
	}
	c.addDropped("sif")
	c.addDecrypted()
	n, dropped = c.Snapshot()
	dropped["sif"] = 99 // the snapshot is a copy
	if again, d2 := c.Snapshot(); n != 1 || again != 1 || d2["sif"] != 1 {
		t.Fatalf("after one drop and one decrypt: %d, %v", again, d2)
	}
}

func TestEmptyAudioPassesAdaptersWithoutSpendingCounterOrTouchingKeyRing(t *testing.T) {
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	enc := NewFrameEncryptor(sender, sframe.Opus, sframe.Mic, 0)
	for _, input := range [][]byte{nil, {}} {
		out, err := enc.EncryptFrame(input)
		if err != nil || len(out) != 0 {
			t.Fatalf("empty encrypt = %x, %v", out, err)
		}
	}
	sealed, err := enc.EncryptFrame([]byte{0xfc})
	if err != nil {
		t.Fatal(err)
	}
	_, ctr, _, err := sframe.DecodeHeader(sealed)
	if err != nil || ctr != 0 {
		t.Fatalf("first real counter = %d, %v; want 0", ctr, err)
	}
	var counters Counters
	dec := NewFrameDecryptor(nil, sframe.Opus, alice, sframe.Mic, nil, &counters)
	out, err := dec.DecryptFrame([]byte{})
	if err != nil || out == nil || len(out) != 0 {
		t.Fatalf("empty decrypt = %x, %v; want non-nil empty", out, err)
	}
	if counters.EmptyFrames() != 1 {
		t.Fatalf("empty frames = %d; want 1", counters.EmptyFrames())
	}
	if n, dropped := counters.Snapshot(); n != 0 || len(dropped) != 0 {
		t.Fatalf("decrypted=%d dropped=%v", n, dropped)
	}
	video := NewFrameEncryptor(sender, sframe.VP8, sframe.Camera, 0)
	if out, err := video.EncryptFrame([]byte{}); err == nil && len(out) == 0 {
		t.Fatal("empty video passed through")
	}
	videoDec := NewFrameDecryptor(sframe.NewKeyRing(nil), sframe.VP8, alice, sframe.Camera, nil, &counters)
	if out, _ := videoDec.DecryptFrame([]byte{}); out != nil {
		t.Fatal("empty video decrypt passed through")
	}
}

// RIGS-05: each clause of the pass-through condition is pinned on its own. Only an empty Opus frame
// on an audio slot (microphone or screen audio) passes; an empty Opus frame on a video slot and an
// empty frame of another codec on an audio slot are encrypted, refused or dropped, never passed.
func TestEveryClauseOfTheEmptyAudioExceptionIsPinned(t *testing.T) {
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct {
		name   string
		codec  sframe.Codec
		slot   sframe.Slot
		passes bool
	}{
		{"opus on the microphone", sframe.Opus, sframe.Mic, true},
		{"opus on screen audio", sframe.Opus, sframe.ScreenAudio, true},
		{"opus on the camera", sframe.Opus, sframe.Camera, false},
		{"opus on screen video", sframe.Opus, sframe.ScreenVideo, false},
		{"vp8 on the microphone", sframe.VP8, sframe.Mic, false},
		{"h264 on screen audio", sframe.H264, sframe.ScreenAudio, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			out, err := NewFrameEncryptor(sender, tc.codec, tc.slot, 0).EncryptFrame([]byte{})
			if passed := err == nil && len(out) == 0; passed != tc.passes {
				t.Fatalf("encrypt of an empty frame = %x, %v; passed through %v, want %v", out, err, passed, tc.passes)
			}
			var counters Counters
			dec := NewFrameDecryptor(sframe.NewKeyRing(nil), tc.codec, alice, tc.slot, nil, &counters)
			got, err := dec.DecryptFrame([]byte{})
			if err != nil {
				t.Fatal(err)
			}
			if passed := got != nil; passed != tc.passes {
				t.Fatalf("decrypt of an empty frame = %x; passed through %v, want %v", got, passed, tc.passes)
			}
			if _, dropped := counters.Snapshot(); (counters.EmptyFrames() == 1) != tc.passes || (len(dropped) == 1) == tc.passes {
				t.Fatalf("empty frames %d, dropped %v", counters.EmptyFrames(), dropped)
			}
		})
	}
}

// Every codec through the two adapters and back; the replayed copy is dropped and counted, never an
// error the SDK would act on.
func TestAFrameRoundTripsThroughTheAdapters(t *testing.T) {
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	ring := sframe.NewKeyRing(nil)
	ring.InstallEpoch(1, base, roster, 1)
	for _, c := range []struct {
		name  string
		codec sframe.Codec
		slot  sframe.Slot
		frame []byte
	}{
		{"opus", sframe.Opus, sframe.Mic, []byte{0xfc, 1, 2, 3}},
		{"vp8 key", sframe.VP8, sframe.Camera, unhex(t, "5002009d012a8002e001ff00")},
		{"h264 idr", sframe.H264, sframe.ScreenVideo,
			unhex(t, "00000001"+stableSPS+"0000000168ce3c800000000165888421ff00000312345a5a5a5a")},
	} {
		sealed, err := NewFrameEncryptor(sender, c.codec, c.slot, 0).EncryptFrame(c.frame)
		if err != nil {
			t.Fatalf("%s: EncryptFrame: %v", c.name, err)
		}
		var counters Counters
		dec := NewFrameDecryptor(ring, c.codec, alice, c.slot, []byte("trailer-not-present-in-this-frame-0123456789"), &counters)
		out, err := dec.DecryptFrame(sealed)
		if err != nil || !bytes.Equal(out, c.frame) {
			t.Fatalf("%s: DecryptFrame = %x, %v, want %x", c.name, out, err, c.frame)
		}
		if out, err := dec.DecryptFrame(sealed); out != nil || err != nil {
			t.Fatalf("%s: the replayed frame = %x, %v, want nil, nil", c.name, out, err)
		}
		n, dropped := counters.Snapshot()
		if n != 1 || dropped["E_SFRAME_REPLAY"] != 1 || len(dropped) != 1 {
			t.Fatalf("%s: decrypted %d, dropped %v", c.name, n, dropped)
		}
	}
	// A frame on another device's track is a sender mismatch, on another source's track a slot
	// mismatch: both dropped and counted by their code.
	sealed, err := NewFrameEncryptor(sender, sframe.Opus, sframe.Mic, 0).EncryptFrame([]byte{0xfc, 9})
	if err != nil {
		t.Fatal(err)
	}
	var counters Counters
	if out, err := NewFrameDecryptor(ring, sframe.Opus, bob, sframe.Mic, nil, &counters).DecryptFrame(sealed); out != nil || err != nil {
		t.Fatalf("on bob's track: %x, %v", out, err)
	}
	if out, err := NewFrameDecryptor(ring, sframe.Opus, alice, sframe.ScreenAudio, nil, &counters).DecryptFrame(sealed); out != nil || err != nil {
		t.Fatalf("on the screen-audio track: %x, %v", out, err)
	}
	if _, dropped := counters.Snapshot(); dropped["E_SFRAME_SENDER_MISMATCH"] != 1 || dropped["E_SFRAME_SLOT_MISMATCH"] != 1 {
		t.Fatalf("dropped %v", dropped)
	}
}

func TestLastSampleIsDecryptedWhenTheTrackEnds(t *testing.T) {
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	sealed, err := NewFrameEncryptor(sender, sframe.Opus, sframe.Mic, 0).EncryptFrame([]byte{0xfc, 1})
	if err != nil {
		t.Fatal(err)
	}
	ring := sframe.NewKeyRing(nil)
	ring.InstallEpoch(1, base, roster, 1)
	var counters Counters
	joiner := frameJoiner{decryptor: NewFrameDecryptor(ring, sframe.Opus, alice, sframe.Mic, nil, &counters)}
	joiner.add(sealed, 123, true)
	if n, _ := counters.Snapshot(); n != 0 {
		t.Fatalf("decrypted before timestamp transition: %d, want 0", n)
	}
	joiner.finish()
	if n, dropped := counters.Snapshot(); n != 1 || len(dropped) != 0 {
		t.Fatalf("after EOF: decrypted %d, dropped %v; want one decrypted frame", n, dropped)
	}
}

// LiveKit's injected Opus silence ends in the room's SIF trailer and starts with f8, which parses as
// an SFrame config byte: the trailer is tested before any parse, so nothing else is counted.
func TestAFrameEndingInTheSIFTrailerIsDroppedBeforeItIsParsed(t *testing.T) {
	sif := []byte("Q2hlY2tUcmFpbGVyMDEyMzQ1Njc4OWFiY2RlZmdoaWprbG1u")
	var counters Counters
	dec := NewFrameDecryptor(sframe.NewKeyRing(nil), sframe.Opus, alice, sframe.Mic, sif, &counters)
	silence := append([]byte{0xf8, 0xff, 0xfe}, make([]byte, 77)...)
	if out, err := dec.DecryptFrame(append(silence, sif...)); out != nil || err != nil {
		t.Fatalf("a SIF frame = %x, %v, want nil, nil", out, err)
	}
	if _, dropped := counters.Snapshot(); dropped["sif"] != 1 || len(dropped) != 1 {
		t.Fatalf("dropped %v, want only sif", dropped)
	}
}

// nalTypes lists the NAL unit types of an access unit the builder made (4-byte start codes only).
func nalTypes(au []byte) []byte {
	var types []byte
	for _, nal := range bytes.Split(au, []byte{0, 0, 0, 1})[1:] {
		if len(nal) > 0 {
			types = append(types, nal[0]&0x1f)
		}
	}
	return types
}

func TestTheAccessUnitBuilderEmitsCanonicalAccessUnits(t *testing.T) {
	p, err := newH264AUProvider("testdata/bars.h264")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	keys := 0
	for i := range 150 { // 5 s at 30 fps; the fixture's GOP is 60
		s, err := p.NextSample(t.Context())
		if err != nil {
			t.Fatalf("sample %d: %v", i, err)
		}
		if !bytes.HasPrefix(s.Data, []byte{0, 0, 0, 1}) || s.Duration != time.Second/30 {
			t.Fatalf("sample %d: %x… lasting %s, want a start code and 1/30 s", i, s.Data[:min(8, len(s.Data))], s.Duration)
		}
		types := nalTypes(s.Data)
		switch types[0] {
		case 7:
			if len(types) < 3 || types[1] != 8 || types[2] != 5 {
				t.Fatalf("sample %d: key access unit types %v, want SPS, PPS, IDR…", i, types)
			}
			keys++
			sps := bytes.Split(s.Data, []byte{0, 0, 0, 1})[1]
			if err := sframe.CheckSPSVUI(sps); err != nil {
				t.Fatalf("sample %d: the builder's SPS %x: %v", i, sps, err)
			}
		case 1:
		default:
			t.Fatalf("sample %d: first NAL type %d", i, types[0])
		}
		for _, ty := range types {
			if ty == 6 || ty == 9 || ty == 12 {
				t.Fatalf("sample %d carries NAL type %d (SEI, AUD or filler)", i, ty)
			}
		}
		if _, err := sender.Encrypt(sframe.H264, sframe.ScreenVideo, 0, s.Data); err != nil {
			t.Fatalf("sample %d does not encrypt: %v", i, err)
		}
	}
	if keys < 2 {
		t.Fatalf("%d key access units in 150, want at least 2", keys)
	}
}

// SP-04's Go leg (deferred to this task): the raw x264 SPS of the fixture and the builder's rewrite,
// each with its verdict, on one line Step 12 copies into the SP-04 document.
func TestTheRawFixtureSPSVerdictIsRecorded(t *testing.T) {
	f, err := os.Open("testdata/bars.h264")
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	r, err := h264reader.NewReader(f)
	if err != nil {
		t.Fatal(err)
	}
	var raw []byte
	for raw == nil {
		nal, err := r.NextNAL()
		if err != nil {
			t.Fatalf("no SPS in the fixture: %v", err)
		}
		if nal.UnitType == h264reader.NalUnitTypeSPS {
			raw = bytes.Clone(nal.Data)
		}
	}
	verdict := func(sps []byte) string {
		if err := sframe.CheckSPSVUI(sps); err != nil {
			return err.Error()
		}
		return "ok"
	}
	rewritten, err := canonicalSPS(raw)
	if err != nil {
		t.Fatalf("canonicalSPS: %v", err)
	}
	t.Logf("SP-04-go raw_sps=%x raw_vui=%s rewritten_sps=%x rewritten_vui=%s", raw, verdict(raw), rewritten, verdict(rewritten))
	if verdict(rewritten) != "ok" {
		t.Fatal("the rewritten SPS fails the incoming VUI check")
	}
}

func TestCanonicalSPSAddsTheBitstreamRestriction(t *testing.T) {
	w := &bitWriter{}
	w.u(8, 66)   // profile_idc: Baseline
	w.u(8, 0xc0) // constraint_set0/1
	w.u(8, 31)   // level_idc 3.1
	w.ue(0)      // seq_parameter_set_id
	w.ue(0)      // log2_max_frame_num_minus4
	w.ue(2)      // pic_order_cnt_type
	w.ue(1)      // max_num_ref_frames
	w.u(1, 0)    // gaps_in_frame_num_value_allowed_flag
	w.ue(39)     // pic_width_in_mbs_minus1: 640
	w.ue(29)     // pic_height_in_map_units_minus1: 480
	w.u(1, 1)    // frame_mbs_only_flag
	w.u(1, 1)    // direct_8x8_inference_flag
	w.u(1, 0)    // frame_cropping_flag
	w.u(1, 0)    // vui_parameters_present_flag
	w.trailing()
	raw := append([]byte{0x67}, sframe.RBSPEscape(0, w.out)...)
	if err := sframe.CheckSPSVUI(raw); !errors.Is(err, sframe.ErrNonCanonicalSPS) {
		t.Fatalf("an SPS without a VUI: %v, want %v", err, sframe.ErrNonCanonicalSPS)
	}
	fixed, err := canonicalSPS(raw)
	if err != nil {
		t.Fatalf("canonicalSPS: %v", err)
	}
	if err := sframe.CheckSPSVUI(fixed); err != nil {
		t.Fatalf("the rewritten SPS %x: %v", fixed, err)
	}
	again, err := canonicalSPS(unhex(t, stableSPS))
	if err != nil {
		t.Fatalf("canonicalSPS(stable): %v", err)
	}
	if err := sframe.CheckSPSVUI(again); err != nil {
		t.Fatalf("the stable SPS rewritten: %x: %v", again, err)
	}
}

// codecSlot maps the publication names Publish* give their tracks to the codec and slot a
// subscriber's decryptor expects.
func codecSlot(name string) (sframe.Codec, sframe.Slot, bool) {
	switch name {
	case "opus":
		return sframe.Opus, sframe.Mic, true
	case "vp8":
		return sframe.VP8, sframe.Camera, true
	case "h264":
		return sframe.H264, sframe.ScreenVideo, true
	}
	return 0, 0, false
}

// publishRetrying tolerates the SDK's refusal of a publication while the previous one is still
// negotiating.
func publishRetrying(t *testing.T, publish func() (*lksdk.LocalTrackPublication, error)) {
	t.Helper()
	var err error
	for range 20 {
		if _, err = publish(); err == nil {
			return
		}
		time.Sleep(500 * time.Millisecond)
	}
	t.Fatalf("publish: %v", err)
}

// A Go publisher's Opus, VP8 and H.264 reach a Go subscriber through the real SFU and decrypt; the
// only drops are LiveKit's own SIF frames; LiveKit and the subscriber both see CUSTOM, so the NONE
// branch of a receiver is never reached.
func TestGoPublisherToGoSubscriberDecryptsThroughTheSFU(t *testing.T) {
	if raceEnabled {
		t.Skip("upstream livekit-server data race in updateRidsFromSDP; runs in the non-race step")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
	defer cancel()
	cfg := sfu.DefaultConfig()
	cfg.Port, cfg.UDPPort = sfutest.FreePorts(t)
	cfg.APISecret = strings.Repeat("g", 32)
	cfg.STUNServers = []string{"127.0.0.1:3478"} // RIGS-06: no third-party STUN host from a test
	srv, err := sfu.Start(ctx, cfg)
	if err != nil {
		t.Fatalf("sfu.Start: %v", err)
	}
	t.Cleanup(func() { _ = srv.Stop(context.Background()) })
	const room = "media-go-to-go"

	ring := sframe.NewKeyRing(nil)
	ring.InstallEpoch(1, base, roster, 1)
	counters := map[string]*Counters{"opus": {}, "vp8": {}, "h264": {}}
	var mu sync.Mutex
	seen := map[string]livekit.Encryption_Type{}
	ready := make(chan struct{})
	var bobRoom *lksdk.Room
	cb := &lksdk.RoomCallback{ParticipantCallback: lksdk.ParticipantCallback{
		OnTrackSubscribed: func(track *webrtc.TrackRemote, pub *lksdk.RemoteTrackPublication, _ *lksdk.RemoteParticipant) {
			codec, slot, ok := codecSlot(pub.Name())
			if !ok {
				return
			}
			mu.Lock()
			seen[pub.Name()] = pub.TrackInfo().GetEncryption()
			mu.Unlock()
			go func() {
				select {
				case <-ready:
				case <-ctx.Done():
					return
				}
				d := NewFrameDecryptor(ring, codec, alice, slot, bobRoom.SifTrailer(), counters[pub.Name()])
				_ = DecryptLoop(ctx, track, d)
			}()
		},
	}}
	if err := srv.CreateRoom(ctx, room); err != nil {
		t.Fatalf("CreateRoom: %v", err)
	}
	bobTok, err := srv.Token(room, hex.EncodeToString(bob[:]), sfu.PublishGrant(true, true, true), nil)
	if err != nil {
		t.Fatal(err)
	}
	bobRoom, err = lksdk.ConnectToRoomWithToken(srv.URL(), bobTok, cb)
	if err != nil {
		t.Fatalf("bob join: %v", err)
	}
	close(ready)
	t.Cleanup(bobRoom.Disconnect)

	aliceTok, err := srv.Token(room, hex.EncodeToString(alice[:]), sfu.PublishGrant(true, true, true), nil)
	if err != nil {
		t.Fatal(err)
	}
	aliceRoom, err := lksdk.ConnectToRoomWithToken(srv.URL(), aliceTok, &lksdk.RoomCallback{})
	if err != nil {
		t.Fatalf("alice join: %v", err)
	}
	t.Cleanup(aliceRoom.Disconnect)
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	publishRetrying(t, func() (*lksdk.LocalTrackPublication, error) {
		return PublishOpusOgg(aliceRoom, "testdata/tone.ogg", NewFrameEncryptor(sender, sframe.Opus, sframe.Mic, 0))
	})
	publishRetrying(t, func() (*lksdk.LocalTrackPublication, error) {
		return PublishVP8IVF(aliceRoom, "testdata/bars.ivf", NewFrameEncryptor(sender, sframe.VP8, sframe.Camera, 0), livekit.TrackSource_CAMERA)
	})
	publishRetrying(t, func() (*lksdk.LocalTrackPublication, error) {
		return PublishH264(aliceRoom, "testdata/bars.h264", NewFrameEncryptor(sender, sframe.H264, sframe.ScreenVideo, 0), livekit.TrackSource_SCREEN_SHARE)
	})

	deadline := time.Now().Add(30 * time.Second)
	for {
		done := true
		for _, c := range counters {
			if n, _ := c.Snapshot(); n < 25 {
				done = false
			}
		}
		if done {
			break
		}
		if time.Now().After(deadline) {
			for name, c := range counters {
				n, dropped := c.Snapshot()
				t.Logf("%s: decrypted %d, dropped %v", name, n, dropped)
			}
			t.Fatal("not every track decrypted 25 frames within 30 s")
		}
		time.Sleep(250 * time.Millisecond)
	}
	for name, c := range counters {
		n, dropped := c.Snapshot()
		t.Logf("SP-15 go-to-go %s: decrypted=%d dropped=%v", name, n, dropped)
		for reason := range dropped {
			if reason != "sif" {
				t.Errorf("%s: dropped %v; only LiveKit's SIF frames may be dropped", name, dropped)
			}
		}
	}
	mu.Lock()
	for name, enc := range seen {
		if enc != livekit.Encryption_CUSTOM {
			t.Errorf("the subscriber sees %s as %s, want CUSTOM", name, enc)
		}
	}
	mu.Unlock()
	res, err := lksdk.NewRoomServiceClient(srv.HTTPURL(), cfg.APIKey, cfg.APISecret).
		ListParticipants(ctx, &livekit.ListParticipantsRequest{Room: room})
	if err != nil {
		t.Fatalf("ListParticipants: %v", err)
	}
	custom := 0
	for _, p := range res.Participants {
		if p.Identity != hex.EncodeToString(alice[:]) {
			continue
		}
		for _, tr := range p.Tracks {
			if tr.Encryption != livekit.Encryption_CUSTOM {
				t.Errorf("LiveKit holds alice's %s as %s, want CUSTOM", tr.Name, tr.Encryption)
			}
			custom++
		}
	}
	if custom != 3 {
		t.Fatalf("LiveKit lists %d CUSTOM tracks for alice, want 3", custom)
	}
}

// h264Packets makes n real access units from the bars fixture, SFrame-encrypted and packetized as the
// publisher sends them: a key unit is one STAP-A (SPS+PPS) packet, then the IDR's FU-A run.
func h264Packets(t *testing.T, n int) [][]*rtp.Packet {
	t.Helper()
	p, err := newH264AUProvider("testdata/bars.h264")
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	pay := &codecs.H264Payloader{}
	var seq uint16 = 1000
	var out [][]*rtp.Packet
	for i := range n {
		s, err := p.NextSample(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		enc, err := sender.Encrypt(sframe.H264, sframe.ScreenVideo, 0, s.Data)
		if err != nil {
			t.Fatal(err)
		}
		payloads := pay.Payload(1188, enc)
		var pk []*rtp.Packet
		for j, pl := range payloads {
			pk = append(pk, &rtp.Packet{Header: rtp.Header{Version: 2, SequenceNumber: seq, Timestamp: uint32(3000 * (i + 1)), Marker: j == len(payloads)-1, PayloadType: 96}, Payload: pl})
			seq++
		}
		out = append(out, pk)
	}
	return out
}

// receiveH264 feeds the packets of frames, minus those skip names, to decryptPackets and answers what
// the decryptor counted.
func receiveH264(t *testing.T, frames [][]*rtp.Packet, skip func(frame, packet int) bool) (uint64, map[string]uint64) {
	t.Helper()
	var q []*rtp.Packet
	for f, pk := range frames {
		for j, p := range pk {
			if !skip(f, j) {
				q = append(q, p)
			}
		}
	}
	ring := sframe.NewKeyRing(nil)
	ring.InstallEpoch(1, base, roster, 1)
	var c Counters
	d := NewFrameDecryptor(ring, sframe.H264, alice, sframe.ScreenVideo, nil, &c)
	read := func() (*rtp.Packet, error) {
		if len(q) == 0 {
			return nil, io.EOF
		}
		p := q[0]
		q = q[1:]
		return p, nil
	}
	codec := webrtc.RTPCodecParameters{RTPCodecCapability: webrtc.RTPCodecCapability{MimeType: webrtc.MimeTypeH264, ClockRate: 90000}}
	if err := decryptPackets(t.Context(), read, codec, d); err != nil {
		t.Fatal(err)
	}
	return c.Snapshot()
}

func TestAKeyFrameMissingItsParameterSetsIsDroppedAsIncompleteNotAsAnAuthFailure(t *testing.T) {
	frames := h264Packets(t, 90)
	var keys []int
	for f, pk := range frames {
		if pk[0].Payload[0]&0x1f == 24 { // a STAP-A leads only a key unit
			keys = append(keys, f)
		}
	}
	if len(keys) < 2 || keys[0] != 0 {
		t.Fatalf("fixture key units at %v, want one at 0 and a later one", keys)
	}
	last := keys[len(keys)-1]
	want := map[string]uint64{"incomplete": 1}
	cases := []struct {
		name      string
		frames    [][]*rtp.Packet
		skip      func(f, p int) bool
		decrypted uint64
	}{
		{"mid-stream", frames, func(f, p int) bool { return f == last && p == 0 }, 89},
		{"first packet of the stream", frames, func(f, p int) bool { return f == 0 && p == 0 }, 89},
		{"end of stream", frames[:last+1], func(f, p int) bool { return f == last && p == 0 }, uint64(last)},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			n, dropped := receiveH264(t, tc.frames, tc.skip)
			if !maps.Equal(dropped, want) || n != tc.decrypted {
				t.Fatalf("decrypted %d, dropped %v; want %d and %v", n, dropped, tc.decrypted, want)
			}
		})
	}
	t.Run("a flipped ciphertext byte of a complete key frame still fails authentication", func(t *testing.T) {
		flipped := h264Packets(t, 90)
		pk := flipped[last]
		pk[len(pk)-1].Payload[len(pk[len(pk)-1].Payload)-2] ^= 0x01
		n, dropped := receiveH264(t, flipped, func(int, int) bool { return false })
		if want := map[string]uint64{"E_SFRAME_AUTH": 1}; !maps.Equal(dropped, want) || n != 89 {
			t.Fatalf("decrypted %d, dropped %v; want 89 and %v", n, dropped, want)
		}
	})
	t.Run("no loss drops nothing", func(t *testing.T) {
		n, dropped := receiveH264(t, frames, func(int, int) bool { return false })
		if n != 90 || len(dropped) != 0 {
			t.Fatalf("decrypted %d, dropped %v; want 90 and none", n, dropped)
		}
	})
}

// A drop keeps what a diagnosis needs and nothing sealed: the codec, the code, the frame's length and
// its first clear bytes (#220). A 9-byte VP8 key frame is shorter than its 10-byte clear prefix.
func TestADropKeepsItsCodecLengthAndPrefix(t *testing.T) {
	var c Counters
	frame := unhex(t, "5002009d012a8002e0")
	d := NewFrameDecryptor(sframe.NewKeyRing(nil), sframe.VP8, alice, sframe.Camera, nil, &c)
	if out, err := d.DecryptFrame(frame); out != nil || err != nil {
		t.Fatalf("DecryptFrame = %x, %v, want a drop", out, err)
	}
	got := c.DropSamples()
	if len(got) != 1 {
		t.Fatalf("%d samples, want 1: %+v", len(got), got)
	}
	s := got[0]
	if s.Codec != "vp8" || s.Code != "E_SFRAME_MALFORMED_PREFIX" || s.Len != 9 || s.PrefixLen != 9 || !bytes.Equal(s.Prefix[:s.PrefixLen], frame) {
		t.Fatalf("sample %+v, want vp8 E_SFRAME_MALFORMED_PREFIX len 9 prefix %x", s, frame)
	}
}

// An H.264 drop sample keeps only the frame's parsed clear prefix (start code, NAL header, slice header
// bytes), not the SFrame header or ciphertext after it; only a frame whose prefix does not parse keeps
// its first 16 bytes as they arrived.
func TestAnH264DropSampleStopsAtTheClearPrefix(t *testing.T) {
	frames := h264Packets(t, 2)
	if len(frames[1]) != 1 || frames[1][0].Payload[0]&0x1f != 1 {
		t.Fatal("frame 1 of the fixture is not one single-NAL packet")
	}
	frame := append([]byte{0, 0, 0, 1}, frames[1][0].Payload...)
	frame[len(frame)-1] ^= 0x01 // the tag no longer verifies
	p, err := sframe.PrefixLen(sframe.H264, frame)
	if err != nil || p >= 16 {
		t.Fatalf("clear prefix %d, %v; want one shorter than 16 bytes", p, err)
	}
	ring := sframe.NewKeyRing(nil)
	ring.InstallEpoch(1, base, roster, 1)
	var c Counters
	if out, _ := NewFrameDecryptor(ring, sframe.H264, alice, sframe.ScreenVideo, nil, &c).DecryptFrame(frame); out != nil {
		t.Fatal("a frame with a flipped tag decrypted")
	}
	got := c.DropSamples()
	if len(got) != 1 || got[0].Code != "E_SFRAME_AUTH" || got[0].PrefixLen != p || !bytes.Equal(got[0].Prefix[:p], frame[:p]) {
		t.Fatalf("samples %+v; want one E_SFRAME_AUTH sample of the %d-byte clear prefix", got, p)
	}
}

// testSIF stands in for a room's SIF trailer: LiveKit's is a random base62 secret (utils.RandomSecret).
var testSIF = []byte("Q2hlY2tUcmFpbGVyMDEyMzQ1Njc4OWFiY2RlZmdoaWprbG1u")

// receivePackets feeds q, in order, to decryptPackets as an H.264 screen track of alice with the SIF
// trailer testSIF, and answers the decryptor's counters.
func receivePackets(t *testing.T, q []*rtp.Packet) *Counters {
	t.Helper()
	return receiveTrack(t, webrtc.MimeTypeH264, sframe.H264, sframe.ScreenVideo, q)
}

// receiveTrack is receivePackets for any video codec and slot.
func receiveTrack(t *testing.T, mime string, cd sframe.Codec, slot sframe.Slot, q []*rtp.Packet) *Counters {
	t.Helper()
	ring := sframe.NewKeyRing(nil)
	ring.InstallEpoch(1, base, roster, 1)
	var c Counters
	d := NewFrameDecryptor(ring, cd, alice, slot, testSIF, &c)
	read := func() (*rtp.Packet, error) {
		if len(q) == 0 {
			return nil, io.EOF
		}
		p := q[0]
		q = q[1:]
		return p, nil
	}
	codec := webrtc.RTPCodecParameters{RTPCodecCapability: webrtc.RTPCodecCapability{MimeType: mime, ClockRate: 90000}}
	if err := decryptPackets(t.Context(), read, codec, d); err != nil {
		t.Fatal(err)
	}
	return &c
}

// renumber gives q consecutive sequence numbers from q[0]'s, as an SFU's sequence-number munger does
// over packets it did not forward.
func renumber(q []*rtp.Packet) []*rtp.Packet {
	out := make([]*rtp.Packet, len(q))
	for i, p := range q {
		c := *p
		c.SequenceNumber = q[0].SequenceNumber + uint16(i)
		out[i] = &c
	}
	return out
}

// livekitBlankH264 is LiveKit's injected H.264 frame (livekit-server v1.13.7 pkg/sfu/downtrack.go
// getH264BlankFrame): one STAP-A of its 2x2 SPS, PPS and IDR, with the room's SIF trailer appended raw
// after the last aggregated NAL, not as a NAL of its own.
func livekitBlankH264(t *testing.T, ts uint32) *rtp.Packet {
	t.Helper()
	payload := []byte{0x18}
	for _, nal := range []string{"6742c01f0fd91f888884000003000400000300c83c60c920", "6887cb83cb20", "6588840af2628000a7be"} {
		b := unhex(t, nal)
		payload = append(payload, byte(len(b)>>8), byte(len(b)))
		payload = append(payload, b...)
	}
	payload = append(payload, testSIF...)
	return &rtp.Packet{Header: rtp.Header{Version: 2, Timestamp: ts, Marker: true, PayloadType: 96}, Payload: payload}
}

// fuaRun reports whether a frame is two or more packets that end an FU-A run.
func fuaRun(pk []*rtp.Packet) bool {
	return len(pk) >= 2 && pk[len(pk)-1].Payload[0]&0x1f == 28
}

// #220: when a frame loses the tail of its FU-A run, the depacketiser must not keep the bytes it already
// buffered for the next frame, and the cut frame is a transport loss, never E_SFRAME_MALFORMED_PREFIX.
// An SFU forwards around a packet it did not send with consecutive sequence numbers, so that cut shows
// only as the next frame's timestamp, and the sample builder hands the half run on as a sample: the
// frame is counted incomplete. A plain loss leaves a sequence gap, and the sample builder discards the
// half run before it is depacketised, uncounted, as it always has. A run that lost its head is never a
// partition head, so the sample builder discards it too (depacketize guards it should one be popped).
func TestAnFUAWithALostTailNeverLeaksIntoTheNextFrame(t *testing.T) {
	frames := h264Packets(t, 90)
	f := -1
	for i := 1; i < len(frames)-1; i++ {
		if fuaRun(frames[i]) && fuaRun(frames[i+1]) && frames[i][0].Payload[0]&0x1f != 24 {
			f = i
			break
		}
	}
	if f < 0 {
		t.Fatal("the fixture has no delta frame in an FU-A run followed by another")
	}
	tail := func(pk []*rtp.Packet) []*rtp.Packet { return pk[:len(pk)-1] }
	head := func(pk []*rtp.Packet) []*rtp.Packet { return pk[1:] }
	for _, tc := range []struct {
		name       string
		cut        func([]*rtp.Packet) []*rtp.Packet
		renumbered bool
		want       map[string]uint64
	}{
		{"the SFU forwarded around the cut", tail, true, map[string]uint64{DropIncomplete: 1}},
		{"a sequence gap", tail, false, map[string]uint64{}},
		{"the SFU forwarded around a lost head", head, true, map[string]uint64{}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var q []*rtp.Packet
			for i, pk := range frames {
				if i == f {
					pk = tc.cut(pk)
				}
				q = append(q, pk...)
			}
			if tc.renumbered {
				q = renumber(q)
			}
			c := receivePackets(t, q)
			n, dropped := c.Snapshot()
			if !maps.Equal(dropped, tc.want) || n != 89 {
				t.Fatalf("decrypted %d, dropped %v, samples %+v; want 89 and %v", n, dropped, c.DropSamples(), tc.want)
			}
		})
	}
}

// #220: LiveKit packs its injected H.264 frame in one STAP-A and appends the SIF trailer after the last
// NAL. It is the SFU's frame, counted as sif, between real frames that all decrypt; sent to close a frame
// the publisher left half sent, it leaves that frame a transport loss.
func TestAnSFUInjectedBlankFrameInAStapAIsRecognisedAsSIF(t *testing.T) {
	frames := h264Packets(t, 30)
	t.Run("between real frames", func(t *testing.T) {
		var q []*rtp.Packet
		for i, pk := range frames {
			q = append(q, pk...)
			if i == 10 {
				q = append(q, livekitBlankH264(t, pk[0].Timestamp+1500))
			}
		}
		c := receivePackets(t, renumber(q))
		n, dropped := c.Snapshot()
		if want := map[string]uint64{"sif": 1}; !maps.Equal(dropped, want) || n != 30 {
			t.Fatalf("decrypted %d, dropped %v, samples %+v; want 30 and %v", n, dropped, c.DropSamples(), want)
		}
	})
	t.Run("after a publisher left mid-frame", func(t *testing.T) {
		f := len(frames) - 1
		for !fuaRun(frames[f]) {
			f--
		}
		var q []*rtp.Packet
		for _, pk := range frames[:f] {
			q = append(q, pk...)
		}
		q = append(q, frames[f][:len(frames[f])-1]...)
		for i := range 3 {
			// The first closes the open frame with its own timestamp (livekit-server v1.13.7
			// rtpmunger.go UpdateAndGetPaddingSnTs, useLastTSForFirst).
			q = append(q, livekitBlankH264(t, frames[f][0].Timestamp+uint32(3000*i)))
		}
		c := receivePackets(t, renumber(q))
		n, dropped := c.Snapshot()
		if want := map[string]uint64{"sif": 3, DropIncomplete: 1}; !maps.Equal(dropped, want) || n != uint64(f) {
			t.Fatalf("decrypted %d, dropped %v, samples %+v; want %d and %v", n, dropped, c.DropSamples(), f, want)
		}
	})
}

// #220, VP8: a publisher that leaves mid-frame has LiveKit close the open frame with a blank frame of
// that frame's own timestamp (livekit-server v1.13.7 rtpmunger.go, useLastTSForFirst), then more blank
// frames. Each blank frame is one packet: descriptor 0x10 (codecmunger/vp8.go), the 8x8 key frame
// (downtrack.go VP8KeyFrame8x8) and the SIF trailer. The cut frame is a transport loss: incomplete,
// never E_SFRAME_AUTH; the blank frames are sif; every whole frame decrypts.
func TestAVP8FrameCutByADepartingPublisherIsIncomplete(t *testing.T) {
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	pay := &codecs.VP8Payloader{}
	var q []*rtp.Packet
	var seq uint16 = 100
	const n = 5
	for i := range n {
		frame := make([]byte, 2000)
		frame[0] = 0x01 // an inter frame
		for j := 1; j < len(frame); j++ {
			frame[j] = byte(i + j)
		}
		sealed, err := sender.Encrypt(sframe.VP8, sframe.Camera, 0, frame)
		if err != nil {
			t.Fatal(err)
		}
		pls := pay.Payload(1188, sealed)
		if len(pls) < 2 {
			t.Fatalf("frame %d is %d packet(s), want two or more", i, len(pls))
		}
		if i == n-1 {
			pls = pls[:len(pls)-1] // the publisher left before the frame's last packet
		}
		for j, pl := range pls {
			q = append(q, &rtp.Packet{Header: rtp.Header{Version: 2, SequenceNumber: seq, Timestamp: uint32(3000 * (i + 1)), Marker: i < n-1 && j == len(pls)-1, PayloadType: 96}, Payload: pl})
			seq++
		}
	}
	blank := unhex(t, "10"+"1002009d012a080008000047088585888584880202000c0d6000feffab5080")
	blank = append(blank, testSIF...)
	for k := range 3 {
		q = append(q, &rtp.Packet{Header: rtp.Header{Version: 2, SequenceNumber: seq, Timestamp: uint32(3000 * (n + k)), Marker: true, PayloadType: 96}, Payload: blank})
		seq++
	}
	c := receiveTrack(t, webrtc.MimeTypeVP8, sframe.VP8, sframe.Camera, q)
	decrypted, dropped := c.Snapshot()
	if want := map[string]uint64{"sif": 3, DropIncomplete: 1}; !maps.Equal(dropped, want) || decrypted != n-1 {
		t.Fatalf("decrypted %d, dropped %v, samples %+v; want %d and %v", decrypted, dropped, c.DropSamples(), n-1, want)
	}
}

// sealH264 seals one H.264 access unit (Annex B) for alice's screen slot and packetises it as the publisher
// does, from sequence number seq, with the marker on its last packet only (RFC 6184 §5.1).
func sealH264(t *testing.T, au []byte, ts uint32, seq uint16) []*rtp.Packet {
	t.Helper()
	sender, err := sframe.NewSender(base, 0, 1, 1)
	if err != nil {
		t.Fatal(err)
	}
	enc, err := sender.Encrypt(sframe.H264, sframe.ScreenVideo, 0, au)
	if err != nil {
		t.Fatal(err)
	}
	payloads := (&codecs.H264Payloader{}).Payload(1188, enc)
	var pk []*rtp.Packet
	for j, pl := range payloads {
		pk = append(pk, &rtp.Packet{Header: rtp.Header{Version: 2, SequenceNumber: seq + uint16(j), Timestamp: ts,
			Marker: j == len(payloads)-1, PayloadType: 96}, Payload: pl})
	}
	return pk
}

// lastNAL is the last NAL unit of an Annex B access unit, with its start code.
func lastNAL(t *testing.T, au []byte) []byte {
	t.Helper()
	i := bytes.LastIndex(au, []byte{0, 0, 1})
	if i < 0 {
		t.Fatal("the access unit has no start code")
	}
	if i > 0 && au[i-1] == 0 {
		i--
	}
	return au[i:]
}

// #220, final wave (T2): an H.264 access unit ends at the packet with the marker bit (RFC 6184 §5.1), as a
// VP8 frame does. A publisher that leaves between two NAL units of one access unit leaves every FU-A run
// whole, so only the missing marker shows the cut: an IDR cut after its SPS/PPS STAP-A, and a multi-slice
// access unit cut before its slices (the only NAL boundary a sealed one shows), are each a transport loss
// (incomplete), never an E_SFRAME_* failure; LiveKit's blank frames that follow are sif, and a whole
// multi-slice access unit still decrypts.
func TestAnH264AccessUnitCutBetweenItsNALUnitsIsIncomplete(t *testing.T) {
	t.Run("an IDR cut after its SPS/PPS STAP-A", func(t *testing.T) {
		frames := h264Packets(t, 6)
		if frames[0][0].Payload[0]&0x1f != 24 || len(frames[0]) < 2 {
			t.Fatal("frame 0 of the fixture is not a STAP-A followed by the IDR")
		}
		q := []*rtp.Packet{frames[0][0], livekitBlankH264(t, frames[0][0].Timestamp)}
		for _, pk := range frames[1:] {
			q = append(q, pk...)
		}
		c := receivePackets(t, renumber(q))
		n, dropped := c.Snapshot()
		if want := map[string]uint64{"sif": 1, DropIncomplete: 1}; !maps.Equal(dropped, want) || n != 5 {
			t.Fatalf("decrypted %d, dropped %v, samples %+v; want 5 and %v", n, dropped, c.DropSamples(), want)
		}
	})
	t.Run("a multi-slice access unit cut before its slices", func(t *testing.T) {
		p, err := newH264AUProvider("testdata/bars.h264")
		if err != nil {
			t.Fatal(err)
		}
		defer p.Close()
		var aus [][]byte
		for range 3 {
			s, err := p.NextSample(t.Context())
			if err != nil {
				t.Fatal(err)
			}
			aus = append(aus, s.Data)
		}
		nalStarts := func(pk []*rtp.Packet) int {
			n := 0
			for _, p := range pk {
				if p.Payload[0]&0x1f != 28 || p.Payload[1]&0x80 != 0 {
					n++
				}
			}
			return n
		}
		// A sealed access unit keeps only its NAL headers up to the first slice header in the clear (protocol/05
		// H.264): every later slice travels inside the first slice's escaped ciphertext, so the slices of a
		// multi-slice unit show on the wire as one NAL unit, cut only inside its FU-A run. Its NAL boundaries on
		// the wire are the ones before its first slice: here an SEI ahead of it, the cut a departure can leave.
		twoSlices := append(append([]byte(nil), aus[1]...), lastNAL(t, aus[1])...)
		if got := nalStarts(sealH264(t, twoSlices, 3000, 100)); got != 1 {
			t.Fatalf("a sealed two-slice access unit starts %d NAL units on the wire, want 1", got)
		}
		sei := unhex(t, "0000000106060180"+"80")
		whole := sealH264(t, append(append([]byte(nil), sei...), twoSlices...), 3000, 100)
		cut := sealH264(t, append(append([]byte(nil), sei...), append(append([]byte(nil), aus[2]...), lastNAL(t, aus[2])...)...), 6000, 200)
		if got := nalStarts(cut); got != 2 || cut[0].Payload[0]&0x1f != 6 {
			t.Fatalf("the cut access unit starts %d NAL units on the wire (first type %d), want the SEI and the slices",
				got, cut[0].Payload[0]&0x1f)
		}
		// The publisher left after the SEI, before the slices.
		q := append(append([]*rtp.Packet(nil), whole...), cut[:1]...)
		q = append(q, livekitBlankH264(t, 6000), livekitBlankH264(t, 9000))
		c := receivePackets(t, renumber(q))
		n, dropped := c.Snapshot()
		if want := map[string]uint64{"sif": 2, DropIncomplete: 1}; !maps.Equal(dropped, want) || n != 1 {
			t.Fatalf("decrypted %d, dropped %v, samples %+v; want 1 and %v", n, dropped, c.DropSamples(), want)
		}
	})
}

// depacketize marks a sample truncated unless each FU-A run in it goes from its start packet to its end
// packet (#220), whatever the sample builder made of the packets around a loss.
func TestASampleWithABrokenFUARunIsTruncated(t *testing.T) {
	frames := h264Packets(t, 90)
	var a, b []*rtp.Packet
	for _, pk := range frames[1:] {
		if fuaRun(pk) && len(pk) == 2 {
			if a == nil {
				a = pk
			} else {
				b = pk
				break
			}
		}
	}
	if b == nil {
		t.Fatal("the fixture has no two delta frames in FU-A runs")
	}
	single := frames[1]
	if len(single) != 1 || single[0].Payload[0]&0x1f == 28 {
		t.Fatal("frame 1 of the fixture is not a single-NAL packet")
	}
	for _, tc := range []struct {
		name    string
		packets []*rtp.Packet
		want    bool
	}{
		{"a whole run", a, false},
		{"a key unit (STAP-A, then the IDR's run)", frames[0], false},
		{"a run without its end", a[:1], true},
		{"a run without its start", a[1:], true},
		{"a run cut by a new run", []*rtp.Packet{a[0], b[0], b[1]}, true},
		{"a run cut by a single NAL", []*rtp.Packet{a[0], single[0]}, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			_, truncated, ok := depacketize(webrtc.MimeTypeH264, tc.packets)
			if !ok || truncated != tc.want {
				t.Fatalf("truncated %v, ok %v; want %v, true", truncated, ok, tc.want)
			}
		})
	}
}
