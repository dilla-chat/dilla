package media

import (
	"bytes"
	"context"
	"errors"
	"io"
	"testing"
	"testing/synctest"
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

// gpui13 round 2: a track that played to its end is detached by its owner once its provider drained (the pool's
// monitor ends it and lets go of the stream). That detach can land before the feed has read the track's EOF: the
// switch to the next track is still not a cut.
func TestATrackDetachedAfterItsLastSampleIsNotACut(t *testing.T) {
	f := NewLiveOpusFeed()
	switches := make(chan FeedSwitch, 2)
	f.OnSwitch(func(s FeedSwitch) { switches <- s })
	first := feedTrack(t, 1, 2)
	for _, p := range []*LiveOpusProvider{first, feedTrack(t, 2, 1)} {
		if err := f.Attach(p); err != nil {
			t.Fatal(err)
		}
	}
	feedNext(t, f)
	if got := feedNext(t, f); got[1] != 1 || got[2] != 1 {
		t.Fatalf("second sample %v, want the first track's last", got)
	}
	<-first.Drained()
	f.Detach(first) // its owner saw it drain, before the feed read its EOF
	if got := feedNext(t, f); got[1] != 2 {
		t.Fatalf("after the first track the feed gave %v, want the next track's first", got)
	}
	if s := <-switches; s.Detached || s.Samples != 2 {
		t.Fatalf("switch %+v, want a played-out track of 2 samples (not cut)", s)
	}
}

// The same detach while the feed is still handing out the track's last sample (the provider gave it, the feed has not
// booked it yet): the last sample is handed out, then the next track's first, with no cut. The test holds the feed's
// lock across that window, so the interleaving is exact.
func TestATrackDetachedWhileItsLastSampleIsInFlightHandsItOut(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		f := NewLiveOpusFeed()
		switches := make(chan FeedSwitch, 2)
		f.OnSwitch(func(s FeedSwitch) { switches <- s })
		first, err := NewLiveOpusProvider(2) // its encoder has not written the last sample yet
		if err != nil {
			t.Fatal(err)
		}
		if err := first.WriteSample(context.Background(), []byte{0xfc, 1, 0}); err != nil {
			t.Fatal(err)
		}
		for _, p := range []*LiveOpusProvider{first, feedTrack(t, 2, 1)} {
			if err := f.Attach(p); err != nil {
				t.Fatal(err)
			}
		}
		feedNext(t, f)
		got := make(chan []byte, 1)
		go func() {
			s, err := f.NextSample(context.Background())
			if err != nil {
				t.Error(err)
			}
			got <- s.Data
		}()
		synctest.Wait() // the writer waits in the head's NextSample, outside the feed's lock
		// Hold the feed's lock so the writer cannot book what it receives next.
		f.mu.Lock()
		if f.inflight != first {
			f.mu.Unlock()
			t.Fatal("the feed's writer is not waiting on its head")
		}
		if err := first.WriteSample(context.Background(), []byte{0xfc, 1, 1}); err != nil {
			f.mu.Unlock()
			t.Fatal(err)
		}
		_ = first.CloseInput()
		<-first.Drained() // the provider handed its last sample to the writer's call
		f.detachLocked(first)
		f.mu.Unlock()
		if b := <-got; b[1] != 1 || b[2] != 1 {
			t.Fatalf("the feed gave %v, want the first track's last sample", b)
		}
		if b := feedNext(t, f); b[1] != 2 {
			t.Fatalf("then %v, want the next track's first", b)
		}
		synctest.Wait()
		if s := <-switches; s.Detached || s.Samples != 2 {
			t.Fatalf("switch %+v, want a played-out track of 2 samples (not cut)", s)
		}
	})
}

// A skip still cuts: a track detached with samples left is never handed out again, and the switch says so.
func TestASkippedTrackIsStillACut(t *testing.T) {
	f := NewLiveOpusFeed()
	switches := make(chan FeedSwitch, 2)
	f.OnSwitch(func(s FeedSwitch) { switches <- s })
	first := feedTrack(t, 1, 3)
	for _, p := range []*LiveOpusProvider{first, feedTrack(t, 2, 1)} {
		if err := f.Attach(p); err != nil {
			t.Fatal(err)
		}
	}
	feedNext(t, f)
	f.Detach(first)
	if got := feedNext(t, f); got[1] != 2 {
		t.Fatalf("after the skip the feed gave %v, want the next track's first", got)
	}
	if s := <-switches; !s.Detached {
		t.Fatalf("switch %+v, want a cut", s)
	}
}

// Round 3: a skip or stop cuts even a track whose queue ran dry and whose input closed (its encoder was stopped first,
// or starved): Cut never takes it for a played-out track. Its in-flight call is cancelled and nothing of it is handed
// out after Cut returns.
func TestACutDrainedTrackIsACut(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		f := NewLiveOpusFeed()
		switches := make(chan FeedSwitch, 2)
		f.OnSwitch(func(s FeedSwitch) { switches <- s })
		first, err := NewLiveOpusProvider(2)
		if err != nil {
			t.Fatal(err)
		}
		if err := first.WriteSample(context.Background(), []byte{0xfc, 1, 0}); err != nil {
			t.Fatal(err)
		}
		for _, p := range []*LiveOpusProvider{first, feedTrack(t, 2, 1)} {
			if err := f.Attach(p); err != nil {
				t.Fatal(err)
			}
		}
		feedNext(t, f)
		got := make(chan []byte, 1)
		go func() {
			s, err := f.NextSample(context.Background())
			if err != nil {
				t.Error(err)
			}
			got <- s.Data
		}()
		synctest.Wait() // the writer waits in the head's NextSample
		f.mu.Lock()
		// The stop closes the encoder, which writes one last packet and closes its input; the writer takes it.
		if err := first.WriteSample(context.Background(), []byte{0xfc, 1, 1}); err != nil {
			f.mu.Unlock()
			t.Fatal(err)
		}
		_ = first.CloseInput()
		<-first.Drained()
		f.cutLocked(first)
		f.mu.Unlock()
		if b := <-got; b[1] != 2 {
			t.Fatalf("after the cut the feed gave %v, want the next track's first (nothing of the cut track)", b)
		}
		synctest.Wait()
		if s := <-switches; !s.Detached {
			t.Fatalf("switch %+v, want a cut", s)
		}
	})
}

// The played-out track holding the stream's last reference: its owner detaches it and the stream closes the feed
// while the writer's call still carries the track's last sample. That sample goes out, then the feed ends (gpui13
// round 4).
func TestClosingAfterAPlayedOutDetachKeepsItsLastSample(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		f := NewLiveOpusFeed()
		p, err := NewLiveOpusProvider(2)
		if err != nil {
			t.Fatal(err)
		}
		if err := f.Attach(p); err != nil {
			t.Fatal(err)
		}
		type result struct {
			data []byte
			err  error
		}
		got := make(chan result, 1)
		go func() {
			s, err := f.NextSample(context.Background())
			got <- result{s.Data, err}
		}()
		synctest.Wait() // the writer waits in the head's NextSample
		f.mu.Lock()
		if err := p.WriteSample(context.Background(), []byte{0xfc, 1, 9}); err != nil {
			f.mu.Unlock()
			t.Fatal(err)
		}
		_ = p.CloseInput()
		<-p.Drained()
		f.detachLocked(p)
		f.closeLocked()
		f.mu.Unlock()
		if r := <-got; r.err != nil || len(r.data) < 3 || r.data[2] != 9 {
			t.Fatalf("the writer's call gave %v, %v; want the played-out track's last sample", r.data, r.err)
		}
		if _, err := f.NextSample(context.Background()); !errors.Is(err, io.EOF) {
			t.Fatalf("after the last sample NextSample = %v, want io.EOF", err)
		}
	})
}
