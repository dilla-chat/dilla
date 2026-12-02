package media

import (
	"bytes"
	"errors"
	"maps"
	"slices"
	"sync"

	"github.com/dilla-chat/dilla/internal/sframe"
)

// Counters tracks decrypted frames, empty audio DTX markers, and drops by reason: an E_SFRAME_* code,
// "sif" for LiveKit's own injected frames, or "other". The zero value is ready to use, and one Counters may
// be shared by every decryptor of a participant.
type Counters struct {
	mu          sync.Mutex
	decrypted   uint64
	emptyFrames uint64
	dropped     map[string]uint64
	samples     []DropSample // the last maxDropSamples non-SIF drops, oldest first
}

// maxDropSamples is how many recent drops a Counters keeps for diagnosis.
const maxDropSamples = 8

// DropSample describes one dropped frame for diagnosis (#220): its codec, its drop code, its length and
// at most its first 16 bytes, cut to what the codec leaves clear (clearBound). Samples are never
// logged; the mediabot puts them in its report.
type DropSample struct {
	Codec     string
	Code      string
	Len       int
	Prefix    [16]byte
	PrefixLen int
}

func (c *Counters) addDecrypted() {
	c.mu.Lock()
	c.decrypted++
	c.mu.Unlock()
}

func (c *Counters) addEmptyFrame() {
	c.mu.Lock()
	c.emptyFrames++
	c.mu.Unlock()
}

// EmptyFrames returns the number of zero-byte audio DTX markers passed through.
func (c *Counters) EmptyFrames() uint64 {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.emptyFrames
}

func (c *Counters) addDropped(reason string) {
	c.mu.Lock()
	if c.dropped == nil {
		c.dropped = map[string]uint64{}
	}
	c.dropped[reason]++
	c.mu.Unlock()
}

// addDrop counts a drop of frame and keeps a sample of it.
func (c *Counters) addDrop(reason string, codec sframe.Codec, frame []byte) {
	s := DropSample{Codec: codecName(codec), Code: reason, Len: len(frame)}
	s.PrefixLen = copy(s.Prefix[:min(clearBound(codec, frame), len(s.Prefix))], frame)
	c.mu.Lock()
	if c.dropped == nil {
		c.dropped = map[string]uint64{}
	}
	c.dropped[reason]++
	if len(c.samples) == maxDropSamples {
		c.samples = append(c.samples[:0], c.samples[1:]...)
	}
	c.samples = append(c.samples, s)
	c.mu.Unlock()
}

// DropSamples copies the last eight non-SIF drops, oldest first.
func (c *Counters) DropSamples() []DropSample {
	c.mu.Lock()
	defer c.mu.Unlock()
	return slices.Clone(c.samples)
}

// clearBound is how many leading bytes of a received frame a sample may keep: only clear codec header
// bytes. VP8 and H.264 keep their clear prefix where it parses. Where it does not, VP8 keeps a key
// frame's (the larger), and H.264 keeps its bytes as they arrived (the caller caps them at 16): the
// NAL headers a malformed prefix is about. A received H.264 frame holds nothing in plaintext — clear
// headers, then the SFrame header and ciphertext. Opus and VP9 keep none.
func clearBound(codec sframe.Codec, frame []byte) int {
	switch codec {
	case sframe.VP8:
		if p, err := sframe.PrefixLen(codec, frame); err == nil {
			return p
		}
		return 10
	case sframe.H264:
		if p, err := sframe.PrefixLen(codec, frame); err == nil {
			return p
		}
		return len(frame)
	}
	return 0
}

func codecName(c sframe.Codec) string {
	switch c {
	case sframe.Opus:
		return "opus"
	case sframe.VP8:
		return "vp8"
	case sframe.VP9:
		return "vp9"
	case sframe.H264:
		return "h264"
	}
	return "unknown"
}

// Snapshot copies the counters; dropped is never nil.
func (c *Counters) Snapshot() (decrypted uint64, dropped map[string]uint64) {
	c.mu.Lock()
	defer c.mu.Unlock()
	dropped = maps.Clone(c.dropped)
	if dropped == nil {
		dropped = map[string]uint64{}
	}
	return c.decrypted, dropped
}

// DropIncomplete is the drop code of a video frame that lost part of itself in transport: an H.264 key
// frame whose parameter sets (SPS/PPS) never arrived, an H.264 frame whose FU-A run was cut, or a VP8
// frame or an H.264 access unit cut before its marker packet (#220). It is counted before decryption and is never an
// E_SFRAME_* code.
const DropIncomplete = "incomplete"

// isSIF reports whether payload — an RTP payload or a depacketised frame — ends in the room's SIF
// trailer, which LiveKit appends to every frame it injects (one packet each, whatever the codec; the
// H.264 one is a STAP-A with the trailer after its last NAL). An empty trailer matches nothing.
func isSIF(payload, sif []byte) bool {
	return len(sif) > 0 && bytes.HasSuffix(payload, sif)
}

// dropSIF counts one of LiveKit's injected frames. It keeps no sample: the frame is the SFU's own.
func (d *FrameDecryptor) dropSIF() {
	d.counters.addDropped("sif")
}

// dropIncomplete counts frame, which lost part of itself in transport, without decrypting it.
func (d *FrameDecryptor) dropIncomplete(frame []byte) {
	d.counters.addDrop(DropIncomplete, d.codec, frame)
}

// startsWithIDR reports whether the Annex-B frame's first NAL is an IDR slice (type 5), that is,
// the key frame has no SPS before it.
func startsWithIDR(frame []byte) bool {
	switch {
	case len(frame) >= 5 && frame[0] == 0 && frame[1] == 0 && frame[2] == 0 && frame[3] == 1:
		return frame[4]&0x1f == 5
	case len(frame) >= 4 && frame[0] == 0 && frame[1] == 0 && frame[2] == 1:
		return frame[3]&0x1f == 5
	}
	return false
}

// FrameDecryptor is one subscribed track's e2eetypes.FrameDecryptor: the participant's key ring,
// the track's codec, the device its identity names and the slot its source maps to.
type FrameDecryptor struct {
	ring     *sframe.KeyRing
	codec    sframe.Codec
	device   [16]byte
	slot     sframe.Slot
	sif      []byte
	counters *Counters
}

// NewFrameDecryptor makes a track's decryptor; a nil counters gets a private Counters.
func NewFrameDecryptor(r *sframe.KeyRing, c sframe.Codec, expectedDevice [16]byte, slot sframe.Slot, sif []byte, counters *Counters) *FrameDecryptor {
	if counters == nil {
		counters = &Counters{}
	}
	return &FrameDecryptor{ring: r, codec: c, device: expectedDevice, slot: slot, sif: bytes.Clone(sif), counters: counters}
}

// DecryptFrame answers P || plaintext, or (nil, nil) for a frame it drops — the SDK's "drop this
// frame" — after counting it. The SIF suffix is tested before anything is parsed (DEV-13): LiveKit's
// Opus silence begins with f8, which reads as an SFrame config byte.
func (d *FrameDecryptor) DecryptFrame(payload []byte) ([]byte, error) {
	if len(payload) == 0 && (d.slot == sframe.Mic || d.slot == sframe.ScreenAudio) && d.codec == sframe.Opus {
		d.counters.addEmptyFrame()
		return []byte{}, nil
	}
	if isSIF(payload, d.sif) {
		d.dropSIF()
		return nil, nil
	}
	if d.codec == sframe.H264 && startsWithIDR(payload) {
		// The sender's key access unit is SPS, PPS, IDR, and the parameter sets sit in the
		// authenticated prefix, so an IDR with none lost its STAP-A packet in transport. Decrypting
		// it would fail closed as E_SFRAME_AUTH, indistinguishable from a forgery. Only clear NAL
		// header bytes are read; no SFrame check is relaxed.
		d.counters.addDrop(DropIncomplete, d.codec, payload)
		return nil, nil
	}
	dec, err := d.ring.Decrypt(d.codec, payload, &d.device, d.slot)
	if err != nil {
		var code sframe.Error
		if errors.As(err, &code) {
			d.counters.addDrop(string(code), d.codec, payload)
		} else {
			d.counters.addDrop("other", d.codec, payload)
		}
		return nil, nil
	}
	d.counters.addDecrypted()
	return dec.Frame, nil
}
