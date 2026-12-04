package media

import (
	"bytes"
	"context"
	"errors"
	"io"
	"testing"
	"time"
)

// feedTrack is a provider holding n samples, each tagged with id and its index, its input closed: a whole track.
func feedTrack(t *testing.T, id byte, n int) *LiveOpusProvider {
	t.Helper()
	p, err := NewLiveOpusProvider(n)
	if err != nil {
		t.Fatal(err)
	}
	for i := range n {
		if err := p.WriteSample(context.Background(), []byte{0xfc, id, byte(i)}); err != nil {
			t.Fatal(err)
		}
	}
	if err := p.CloseInput(); err != nil {
		t.Fatal(err)
	}
	return p
}

func feedNext(t *testing.T, f *LiveOpusFeed) []byte {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	s, err := f.NextSample(ctx)
	if err != nil {
		t.Fatalf("NextSample: %v", err)
	}
	if s.Duration != LiveOpusSampleDuration {
		t.Fatalf("sample duration %v, want %v", s.Duration, LiveOpusSampleDuration)
	}
	return s.Data
}

func isSilence(b []byte) bool { return bytes.Equal(b, silentOpusFrame[:]) }

// Queued tracks play through one feed back to back: the next track's first sample follows the last one's last sample
// in the same NextSample call that found the last one ended, and each switch is reported with the samples the ended
// track handed out.
func TestAFeedPlaysQueuedTracksBackToBack(t *testing.T) {
	f := NewLiveOpusFeed()
	switches := make(chan FeedSwitch, 4)
	f.OnSwitch(func(s FeedSwitch) { switches <- s })
	for id := byte(1); id <= 3; id++ {
		if err := f.Attach(feedTrack(t, id, 3)); err != nil {
			t.Fatal(err)
		}
	}
	for id := byte(1); id <= 3; id++ {
		for i := range 3 {
			if got := feedNext(t, f); got[1] != id || got[2] != byte(i) {
				t.Fatalf("sample %d of track %d = %v", i, id, got)
			}
		}
	}
	for range 2 {
		select {
		case s := <-switches:
			if s.Samples != 3 || s.Detached || s.Started.Before(s.Ended) {
				t.Fatalf("switch %+v, want 3 samples handed out by a track that ended, started after it ended", s)
			}
		case <-time.After(time.Second):
			t.Fatal("a switch was not reported")
		}
	}
	// Nothing attached: the feed keeps its pace with silence rather than blocking the writer (which would burst later).
	if got := feedNext(t, f); !isSilence(got) {
		t.Fatalf("an empty feed gave %v, want the silent frame", got)
	}
}

// A detached source hands out nothing more, even one blocked waiting for its encoder: the next source takes over at
// once (a skip of a draining track).
func TestADetachedSourceHandsOutNothingMore(t *testing.T) {
	f := NewLiveOpusFeed()
	waiting, err := NewLiveOpusProvider(4) // its encoder has not written yet: NextSample blocks
	if err != nil {
		t.Fatal(err)
	}
	next := feedTrack(t, 2, 1)
	for _, p := range []*LiveOpusProvider{waiting, next} {
		if err := f.Attach(p); err != nil {
			t.Fatal(err)
		}
	}
	got := make(chan []byte, 1)
	go func() {
		s, err := f.NextSample(context.Background())
		if err != nil {
			t.Error(err)
		}
		got <- s.Data
	}()
	select {
	case b := <-got:
		t.Fatalf("the feed handed out %v while its head waited for its encoder", b)
	case <-time.After(20 * time.Millisecond):
	}
	f.Detach(waiting)
	// A sample the detached source receives afterwards never reaches the feed.
	_ = waiting.WriteSample(context.Background(), []byte{0xfc, 9, 9})
	select {
	case b := <-got:
		if b[1] != 2 {
			t.Fatalf("after the detach the feed gave %v, want the next track's sample", b)
		}
	case <-time.After(time.Second):
		t.Fatal("the feed stayed blocked on a detached source")
	}
}

// A paused head plays silence, and the track queued behind it waits: a pause never lets the next track through.
func TestAPausedHeadHoldsTheQueuedTrack(t *testing.T) {
	f := NewLiveOpusFeed()
	head := feedTrack(t, 1, 2)
	head.Pause()
	if err := f.Attach(head); err != nil {
		t.Fatal(err)
	}
	if err := f.Attach(feedTrack(t, 2, 2)); err != nil {
		t.Fatal(err)
	}
	for range 3 {
		if got := feedNext(t, f); !isSilence(got) {
			t.Fatalf("a paused head gave %v, want silence", got)
		}
	}
	_ = head.Resume()
	if got := feedNext(t, f); got[1] != 1 || got[2] != 0 {
		t.Fatalf("after resume the feed gave %v, want the head's first sample", got)
	}
}

func TestAClosedFeedEndsTheWriterAndRefusesSources(t *testing.T) {
	f := NewLiveOpusFeed()
	waiting, err := NewLiveOpusProvider(1)
	if err != nil {
		t.Fatal(err)
	}
	if err := f.Attach(waiting); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { _, err := f.NextSample(context.Background()); done <- err }()
	if err := f.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case err := <-done:
		if !errors.Is(err, io.EOF) {
			t.Fatalf("NextSample after Close = %v, want io.EOF", err)
		}
	case <-time.After(time.Second):
		t.Fatal("Close did not wake the writer")
	}
	if err := f.Attach(feedTrack(t, 1, 1)); !errors.Is(err, ErrLiveOpusClosed) {
		t.Fatalf("Attach after Close = %v, want ErrLiveOpusClosed", err)
	}
}
