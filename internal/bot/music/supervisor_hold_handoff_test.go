package music

import (
	"context"
	"sync"
	"testing"
	"testing/synctest"

	"github.com/dilla-chat/dilla/internal/id"
)

// gpui13 round 3: production's /skip arrives as a committed hand-off (SchedulePersistedSnapshot). Its first half
// (applyPersistedSnapshot) holds the stream and interrupts the start that runs, then frees the lock; its second half
// takes the lock again and schedules the next start. A start that ends in that window must not let the hand-off's
// hold go: the next start joins the held stream.

type handOffStarter struct {
	mu     sync.Mutex
	gates  map[string]chan struct{}
	live   int
	liveAt map[string]int
}

type handOffPlayback struct {
	s    *handOffStarter
	done chan struct{}
	once sync.Once
}

func (p *handOffPlayback) Done() <-chan struct{} { return p.done }
func (p *handOffPlayback) Wait() error           { <-p.done; return nil }
func (p *handOffPlayback) Close() error          { p.once.Do(func() { close(p.done) }); return nil }

func (p *handOffPlayback) HoldStream() (func(), bool) {
	p.s.mu.Lock()
	p.s.live++
	p.s.mu.Unlock()
	var once sync.Once
	return func() {
		once.Do(func() {
			p.s.mu.Lock()
			p.s.live--
			p.s.mu.Unlock()
		})
	}, true
}

func (s *handOffStarter) Start(ctx context.Context, track Track) (Playback, error) {
	s.mu.Lock()
	s.liveAt[track.ID] = s.live
	gate := s.gates[track.ID]
	s.mu.Unlock()
	if gate != nil {
		select {
		case <-gate:
		case <-ctx.Done():
		}
	}
	return &handOffPlayback{s: s, done: make(chan struct{})}, nil
}

func (s *handOffStarter) liveHolds() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.live
}

func TestAStartEndingDuringASkipHandOffLeavesTheHoldForTheNextStart(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := &handOffStarter{gates: map[string]chan struct{}{"b": make(chan struct{})}, liveAt: map[string]int{}}
		store := &memQueueStore{state: InitialState()}
		channel := id.New()
		s, err := NewSupervisor(t.Context(), channel, store, starter)
		if err != nil {
			t.Fatal(err)
		}
		defer s.Close()
		var tracks []Track
		for i, item := range []string{"a", "b", "c"} {
			tracks = append(tracks, Track{ID: item, Provider: ProviderYouTube, CanonicalID: []string{"abcdefghijk", "bcdefghijkl", "cdefghijklm"}[i], RequesterID: "member"})
		}
		state, err := s.Apply(t.Context(), 0, Operation{Kind: OpEnqueue, Tracks: tracks})
		if err != nil {
			t.Fatal(err)
		}
		if state, err = s.Apply(t.Context(), state.Revision, Operation{Kind: OpResume}); err != nil {
			t.Fatal(err)
		}
		// A skip to b, whose start is slow: it runs, outside the lock.
		go func() { _, _ = s.Apply(context.Background(), state.Revision, Operation{Kind: OpSkip}) }()
		synctest.Wait()

		// The committed /skip to c: its first half holds the stream and interrupts b's start.
		stored, revision, err := store.Load(t.Context(), channel)
		if err != nil {
			t.Fatal(err)
		}
		next, err := Apply(stored, revision, Operation{Kind: OpSkip, NowMS: 1})
		if err != nil {
			t.Fatal(err)
		}
		saved, err := store.Save(t.Context(), channel, revision, next)
		if err != nil {
			t.Fatal(err)
		}
		adopted, owed, err := s.applyPersistedSnapshot(t.Context(), next, saved, false, true)
		synctest.Wait() // b's interrupted start returns and ends while the hand-off is between its halves
		if n := starter.liveHolds(); n != 1 {
			t.Fatalf("live holds while the hand-off is between its halves = %d, want its 1", n)
		}
		if _, err := s.scheduleAfterHandOff(next, saved, true, adopted, owed, err); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		starter.mu.Lock()
		atC := starter.liveAt["c"]
		starter.mu.Unlock()
		if atC != 1 {
			t.Fatalf("live holds when c's start began = %d, want 1 (c joins the held stream)", atC)
		}
		if n := starter.liveHolds(); n != 0 {
			t.Fatalf("live holds once c plays = %d, want 0", n)
		}
		if cur := s.State().Current; cur == nil || cur.ID != "c" {
			t.Fatal("c is not current")
		}
	})
}
