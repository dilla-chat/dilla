package livekit

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"io"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/music/runtime"
	"github.com/dilla-chat/dilla/internal/media"
	"github.com/dilla-chat/dilla/internal/sframe"
)

// drainBackend is a fake participant: the stub records each published feed and sender, so the test consumes the
// feed's samples the way the SDK's write loop would, and counts unpublications.
type drainBackend struct{ *poolBackendStub }

func (b *drainBackend) unpublishes() int { _, _, n := b.counts(); return n }

// drainTrack starts a runtime session whose Ogg stream holds packets 20 ms Opus packets, all of which fit the queue,
// and waits for its input to end: the queue then holds the whole track.
func drainTrack(t *testing.T, packets int) *runtime.Session {
	t.Helper()
	session, err := runtime.StartOgg(context.Background(), io.NopCloser(bytes.NewReader(testOggStream(packets))), packets, runtime.Options{})
	if err != nil {
		t.Fatal(err)
	}
	select {
	case <-session.InputDone():
	case <-time.After(time.Second):
		t.Fatal("the encoder did not reach the end of its input")
	}
	if err := session.InputErr(); err != nil {
		t.Fatalf("input ended with %v, want a clean EOF", err)
	}
	return session
}

func nextSample(t *testing.T, s *runtime.Session) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	if _, err := s.Provider().NextSample(ctx); err != nil {
		t.Fatalf("NextSample: %v", err)
	}
}

func newDrainPool(t *testing.T) (*Pool, *drainBackend) {
	t.Helper()
	p, err := NewPool(time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = p.Close() })
	backend := &drainBackend{poolBackendStub: &poolBackendStub{}}
	p.backend = backend
	return p, backend
}

func TestPooledSessionUnpublishesOnlyAfterDrain(t *testing.T) {
	p, backend := newDrainPool(t)
	epochs := newPoolEpochs()
	call, group := poolCall(91, 92)
	source := drainTrack(t, 50)
	s, err := p.Start(context.Background(), call, group, epochs, source)
	if err != nil {
		t.Fatal(err)
	}
	for range 49 {
		nextSample(t, source)
	}
	time.Sleep(50 * time.Millisecond)
	if n := backend.unpublishes(); n != 0 {
		t.Fatalf("the track was unpublished %d times with one queued sample left", n)
	}
	select {
	case <-s.Done():
		t.Fatal("the pooled session ended with one queued sample left")
	default:
	}
	nextSample(t, source)
	select {
	case <-s.Done():
	case <-time.After(time.Second):
		t.Fatal("the pooled session did not end once its queue drained")
	}
	if err := s.Wait(); err != nil {
		t.Fatalf("drained session ended with %v, want a clean end", err)
	}
	if n := backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after the drain = %d, want 1", n)
	}
}

// streamFeed is the pool's one published feed: the stream every queued track plays through.
func streamFeed(t *testing.T, b *drainBackend) *media.LiveOpusFeed {
	t.Helper()
	b.mu.Lock()
	defer b.mu.Unlock()
	if len(b.feeds) != 1 {
		t.Fatalf("publications = %d, want the one stream", len(b.feeds))
	}
	return b.feeds[0]
}

// feedSample takes the stream's next sample as LiveKit's writer would.
func feedSample(t *testing.T, f *media.LiveOpusFeed) []byte {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	s, err := f.NextSample(ctx)
	if err != nil {
		t.Fatalf("NextSample: %v", err)
	}
	return s.Data
}

// sampleIndex is the packet index testOggStream wrote into a sample.
func sampleIndex(t *testing.T, b []byte) int {
	t.Helper()
	if len(b) != 3 || b[0] != 0xfc || b[2] != 0xaa {
		t.Fatalf("sample %v is not one of the track's packets", b)
	}
	return int(b[1])
}

func TestNextTrackJoinsTheDrainingTracksStreamBehindItsTail(t *testing.T) {
	p, backend := newDrainPool(t)
	epochs := newPoolEpochs()
	call, group := poolCall(93, 94)
	firstSource := drainTrack(t, 5)
	first, err := p.Start(context.Background(), call, group, epochs, firstSource)
	if err != nil {
		t.Fatal(err)
	}
	secondSource := drainTrack(t, 3)
	second, err := p.Start(context.Background(), call, group, epochs, secondSource)
	if err != nil {
		t.Fatalf("the next track could not start while the first drained: %v", err)
	}
	defer second.Close()
	feed := streamFeed(t, backend)
	// The first track's whole tail, then the next track's first sample: never overlapping, never a gap.
	for i := range 5 {
		if got := sampleIndex(t, feedSample(t, feed)); got != i {
			t.Fatalf("sample %d of the draining track = packet %d", i, got)
		}
	}
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("after the draining track's tail the stream gave packet %d, want the next track's first", got)
	}
	select {
	case <-first.Done():
	case <-time.After(time.Second):
		t.Fatal("the drained track did not end")
	}
	if n := backend.unpublishes(); n != 0 {
		t.Fatalf("the stream was unpublished %d times while the next track plays", n)
	}
	if n := backend.publishCount(); n != 1 {
		t.Fatalf("publications = %d, want 1", n)
	}
}

func TestSkipDuringDrainStopsAtOnce(t *testing.T) {
	p, backend := newDrainPool(t)
	epochs := newPoolEpochs()
	call, group := poolCall(95, 96)
	firstSource := drainTrack(t, 50)
	first, err := p.Start(context.Background(), call, group, epochs, firstSource)
	if err != nil {
		t.Fatal(err)
	}
	feed := streamFeed(t, backend)
	feedSample(t, feed)
	secondSource := drainTrack(t, 5)
	second, err := p.Start(context.Background(), call, group, epochs, secondSource)
	if err != nil {
		t.Fatalf("the next track could not start while the first drained: %v", err)
	}
	defer second.Close()
	// /skip (or /stop) closes the draining track: its tail is dropped at once and the next track plays, on the same
	// stream.
	closed := make(chan struct{})
	go func() { _ = first.Close(); close(closed) }()
	select {
	case <-closed:
	case <-time.After(time.Second):
		t.Fatal("closing the draining track waited for its tail")
	}
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("after the skip the stream gave packet %d, want the next track's first", got)
	}
	if n := backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes after the skip = %d, want 0 (the next track plays on the stream)", n)
	}
	if n := backend.publishCount(); n != 1 {
		t.Fatalf("publications = %d, want 1 (nothing published twice)", n)
	}
	_ = second.Close()
	if n := backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after stopping the next track = %d, want the stream's 1", n)
	}
	// The unpublished stream hands out nothing more.
	if _, err := feed.NextSample(context.Background()); !errors.Is(err, io.EOF) {
		t.Fatalf("the unpublished stream's NextSample = %v, want io.EOF", err)
	}
}

// /stop during a drain closes the playback, then the draining tail (the supervisor's closePlaybackLocked order): the
// stream hands out no sample of the next track and none of the tail after the stop, and is unpublished once.
func TestStopDuringDrainEndsTheStream(t *testing.T) {
	p, backend := newDrainPool(t)
	epochs := newPoolEpochs()
	call, group := poolCall(101, 102)
	first, err := p.Start(context.Background(), call, group, epochs, drainTrack(t, 50))
	if err != nil {
		t.Fatal(err)
	}
	feed := streamFeed(t, backend)
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("first sample = packet %d", got)
	}
	next, err := p.Start(context.Background(), call, group, epochs, drainTrack(t, 5))
	if err != nil {
		t.Fatalf("the next track could not start while the first drained: %v", err)
	}
	_ = next.Close()
	if n := backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes with the draining tail still attached = %d, want 0", n)
	}
	// Between the two closes the stream still plays the tail, never the closed next track.
	if got := sampleIndex(t, feedSample(t, feed)); got != 1 {
		t.Fatalf("after the next track's close the stream gave packet %d, want the tail's next", got)
	}
	_ = first.Close()
	if n := backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after /stop = %d, want the stream's 1", n)
	}
	if _, err := feed.NextSample(context.Background()); !errors.Is(err, io.EOF) {
		t.Fatalf("the stopped stream's NextSample = %v, want io.EOF (nothing more of either track)", err)
	}
}

// #214: across three queued tracks the Bot publishes one audio track once, its sender is never replaced, and the SFrame
// counter runs on across both switches: no new counter block, so no new replay window on the receiver.
func TestQueuedTracksShareOnePublication(t *testing.T) {
	p, backend := newDrainPool(t)
	epochs := newPoolEpochs()
	call, group := poolCall(97, 98)
	lengths := []int{4, 3, 5}
	sources := make([]*runtime.Session, len(lengths))
	sessions := make([]*Session, len(lengths))
	start := func(i int) {
		t.Helper()
		sources[i] = drainTrack(t, lengths[i])
		s, err := p.Start(context.Background(), call, group, epochs, sources[i])
		if err != nil {
			t.Fatalf("track %d: %v", i, err)
		}
		sessions[i] = s
	}
	start(0)
	waitForSpare(t, p) // the next block, reserved off the switch while the first track plays
	commits := epochs.state.commits()
	start(1)
	feed := streamFeed(t, backend)
	sender := backend.senders[0]
	var counters []uint64
	var kid uint64
	// playSamples plays samples [from, to) of track.
	playSamples := func(track, from, to int) {
		t.Helper()
		for i := from; i < to; i++ {
			data := feedSample(t, feed)
			if got := sampleIndex(t, data); got != i {
				t.Fatalf("track %d sample %d = packet %d", track, i, got)
			}
			// What the publication's frame encryptor does with the sample.
			frame, err := sender.Encrypt(sframe.Opus, sframe.Mic, 0, data)
			if err != nil {
				t.Fatal(err)
			}
			k, ctr, _, err := sframe.DecodeHeader(frame)
			if err != nil {
				t.Fatal(err)
			}
			if kid == 0 {
				kid = k
			} else if k != kid {
				t.Fatalf("track %d sample %d under KID %d, want %d", track, i, k, kid)
			}
			counters = append(counters, ctr)
		}
	}
	play := func(track int) { t.Helper(); playSamples(track, 0, lengths[track]) }
	play(0)
	<-sessions[0].Done()
	start(2) // the second track is active and drains; the third joins behind it
	play(1)
	// All of the third track but its last sample: it is still playing (its provider cannot drain, so it cannot end on
	// its own), so the stream must still be published. Its last sample is played once these checks are done.
	last := lengths[2] - 1
	playSamples(2, 0, last)
	if n := backend.publishCount(); n != 1 {
		t.Fatalf("publications = %d, want one for the three tracks", n)
	}
	if n := backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes while the third track plays = %d, want 0", n)
	}
	for i, s := range sessions {
		if s.sender != sender {
			t.Fatalf("track %d plays under another sender", i)
		}
	}
	// The queued tracks' starts reserved no block of their own, and took not even the spare.
	if got := epochs.state.commits(); got != commits {
		t.Fatalf("counter commits went %d -> %d across two switches, want none", commits, got)
	}
	if spare := waitForSpare(t, p); spare == nil {
		t.Fatal("the spare block was used by a switch")
	}
	select {
	case <-sessions[1].Done(): // the second track played out: only the third holds the stream
	case <-time.After(time.Second):
		t.Fatal("the second track did not end once it played out")
	}
	if n := backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes with the third track still playing = %d, want 0", n)
	}
	playSamples(2, last, lengths[2])
	for i := 1; i < len(counters); i++ {
		if counters[i] != counters[i-1]+1 {
			t.Fatalf("counters %v: a switch started a new block (a new replay window)", counters)
		}
	}
	select {
	case <-sessions[2].Done(): // the queue's last track played out
	case <-time.After(time.Second):
		t.Fatal("the third track did not end once it played out")
	}
	if n := backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after the queue ended = %d, want the stream's 1", n)
	}
}

// testOggStream is a checked Ogg Opus stream (48 kHz stereo) of packets 20 ms CELT packets, one per page.
func testOggStream(packets int) []byte {
	var out bytes.Buffer
	head := []byte{'O', 'p', 'u', 's', 'H', 'e', 'a', 'd', 1, 2, 0, 0, 0x80, 0xbb, 0, 0, 0, 0, 0}
	tags := []byte{'O', 'p', 'u', 's', 'T', 'a', 'g', 's', 0, 0, 0, 0, 0, 0, 0, 0}
	out.Write(testOggPage(0, 0x02, 0, head))
	out.Write(testOggPage(1, 0, 0, tags))
	for i := range packets {
		flags := byte(0)
		if i == packets-1 {
			flags = 0x04
		}
		out.Write(testOggPage(uint32(i+2), flags, uint64(i+1)*960, []byte{0xfc, byte(i), 0xaa}))
	}
	return out.Bytes()
}

func testOggPage(sequence uint32, flags byte, granule uint64, payload []byte) []byte {
	page := make([]byte, 27+1+len(payload))
	copy(page, "OggS")
	page[5] = flags
	binary.LittleEndian.PutUint64(page[6:14], granule)
	binary.LittleEndian.PutUint32(page[14:18], 7)
	binary.LittleEndian.PutUint32(page[18:22], sequence)
	page[26] = 1
	page[27] = byte(len(payload))
	copy(page[28:], payload)
	var crc uint32
	for _, v := range page {
		crc ^= uint32(v) << 24
		for range 8 {
			if crc&0x80000000 != 0 {
				crc = crc<<1 ^ 0x04c11db7
			} else {
				crc <<= 1
			}
		}
	}
	binary.LittleEndian.PutUint32(page[22:26], crc)
	return page
}
