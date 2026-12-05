package music_test

import (
	"context"
	"errors"
	"slices"
	"sync"
	"testing"
	"testing/synctest"

	music "github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/persistence"
	"github.com/dilla-chat/dilla/internal/bot/native"
)

// gpui13: the supervisor holds the room's stream (music.StreamHolder) across an advance and a skip, and lets it go once
// the next start returned, or on a stop. The pool's side (livekit/stream_hold_test.go) shows what the hold keeps
// published; these show when the supervisor takes and releases it.

// holdLog is the order of what the supervisor did to the fakes: "hold N", "release N", "close <track>",
// "start <track>", "started <track>".
type holdLog struct {
	mu     sync.Mutex
	events []string
	live   map[int]bool
	next   int
	// gated is the context of the last start that waited at a gate; cancelledAt marks the holds taken once it was
	// cancelled.
	gated       context.Context
	cancelledAt map[int]bool
}

func (l *holdLog) add(e string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.events = append(l.events, e)
}

func (l *holdLog) snapshot() ([]string, int) {
	l.mu.Lock()
	defer l.mu.Unlock()
	live := 0
	for _, on := range l.live {
		if on {
			live++
		}
	}
	return slices.Clone(l.events), live
}

func (l *holdLog) liveHolds() int { _, n := l.snapshot(); return n }

type holdPlayback struct {
	log       *holdLog
	track     string
	inputDone chan struct{}
	done      chan struct{}
	once      sync.Once
}

func (p *holdPlayback) Done() <-chan struct{}      { return p.done }
func (p *holdPlayback) Wait() error                { <-p.done; return nil }
func (p *holdPlayback) InputDone() <-chan struct{} { return p.inputDone }
func (p *holdPlayback) InputErr() error            { return nil }
func (p *holdPlayback) Close() error {
	p.once.Do(func() { p.log.add("close " + p.track); close(p.done) })
	return nil
}

func (p *holdPlayback) HoldStream() (func(), bool) {
	l := p.log
	l.mu.Lock()
	l.next++
	n := l.next
	l.live[n] = true
	if l.gated != nil && l.gated.Err() != nil {
		if l.cancelledAt == nil {
			l.cancelledAt = map[int]bool{}
		}
		l.cancelledAt[n] = true
	}
	l.events = append(l.events, "hold "+itoa(n))
	l.mu.Unlock()
	var once sync.Once
	return func() {
		once.Do(func() {
			l.mu.Lock()
			l.live[n] = false
			l.events = append(l.events, "release "+itoa(n))
			l.mu.Unlock()
		})
	}, true
}

var _ music.StreamHolder = (*holdPlayback)(nil)

func itoa(n int) string { return string(rune('0' + n)) }

// holdStarter starts holdPlaybacks. A track named in gates waits for its gate; one named in fails returns that error.
type holdStarter struct {
	log       *holdLog
	mu        sync.Mutex
	gates     map[string]chan struct{}
	fails     map[string]error
	playbacks map[string]*holdPlayback
	liveAt    map[string]int // live holds when each start began
}

func (s *holdStarter) Start(ctx context.Context, track music.Track) (music.Playback, error) {
	s.log.add("start " + track.ID)
	s.mu.Lock()
	s.liveAt[track.ID] = s.log.liveHolds()
	gate, fail := s.gates[track.ID], s.fails[track.ID]
	s.mu.Unlock()
	if gate != nil {
		s.log.mu.Lock()
		s.log.gated = ctx
		s.log.mu.Unlock()
		select {
		case <-gate:
		case <-ctx.Done():
		}
	}
	defer s.log.add("started " + track.ID)
	if fail != nil {
		return nil, fail
	}
	p := &holdPlayback{log: s.log, track: track.ID, inputDone: make(chan struct{}), done: make(chan struct{})}
	s.mu.Lock()
	s.playbacks[track.ID] = p
	s.mu.Unlock()
	return p, nil
}

func (s *holdStarter) playback(t *testing.T, track string) *holdPlayback {
	t.Helper()
	s.mu.Lock()
	defer s.mu.Unlock()
	p := s.playbacks[track]
	if p == nil {
		t.Fatalf("track %s did not start", track)
	}
	return p
}

func (s *holdStarter) liveWhenStarted(track string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.liveAt[track]
}

func newHoldSupervisor(t *testing.T, starter *holdStarter, ids ...string) *music.Supervisor {
	t.Helper()
	s, _ := newHoldSupervisorStore(t, starter, ids...)
	return s
}

func newHoldSupervisorStore(t *testing.T, starter *holdStarter, ids ...string) (*music.Supervisor, *persistence.Store) {
	t.Helper()
	n := &supervisorNative{rows: map[string]native.StateValue{}, binding: native.Binding{Instance: tid(1), Community: tid(2), Installation: tid(3)}}
	store, err := persistence.New(n, tid(2))
	if err != nil {
		t.Fatal(err)
	}
	s, err := music.NewSupervisor(t.Context(), tid(4), supervisorStore{store}, starter)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	canonical := []string{"abcdefghijk", "bcdefghijkl", "cdefghijklm", "defghijklmn"}
	var tracks []music.Track
	for i, id := range ids {
		tracks = append(tracks, music.Track{ID: id, Provider: music.ProviderYouTube, CanonicalID: canonical[i], RequesterID: "member"})
	}
	state, err := s.Apply(t.Context(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: tracks})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.Apply(t.Context(), state.Revision, music.Operation{Kind: music.OpResume}); err != nil {
		t.Fatal(err)
	}
	return s, store
}

func newHoldStarter() *holdStarter {
	return &holdStarter{log: &holdLog{live: map[int]bool{}}, gates: map[string]chan struct{}{}, fails: map[string]error{},
		playbacks: map[string]*holdPlayback{}, liveAt: map[string]int{}}
}

func wantEvents(t *testing.T, got []string, want ...string) {
	t.Helper()
	if !slices.Equal(got, want) {
		t.Fatalf("events = %q, want %q", got, want)
	}
}

func TestAdvanceHoldsTheStreamUntilTheNextStartReturns(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		next := make(chan struct{})
		starter.gates["b"] = next // the next start is slower than the tail
		s := newHoldSupervisor(t, starter, "a", "b")
		close(starter.playback(t, "a").inputDone)
		synctest.Wait()
		if starter.liveWhenStarted("b") != 1 {
			t.Fatal("the next start began without the stream held")
		}
		close(starter.playback(t, "a").done) // the tail played out while the next start runs
		synctest.Wait()
		if n := starter.log.liveHolds(); n != 1 {
			t.Fatalf("live holds while the slow start runs = %d, want 1", n)
		}
		close(next)
		synctest.Wait()
		events, live := starter.log.snapshot()
		wantEvents(t, events, "start a", "started a", "hold 1", "start b", "started b", "release 1")
		if live != 0 {
			t.Fatalf("live holds once the next track plays = %d, want 0", live)
		}
		if cur := s.State().Current; cur == nil || cur.ID != "b" {
			t.Fatal("the next track is not current")
		}
	})
}

// The queue's last track ends: the hold taken for the advance is let go once nothing is left to start.
func TestAnAdvanceWithNothingNextReleasesTheHold(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		newHoldSupervisor(t, starter, "a")
		close(starter.playback(t, "a").inputDone)
		synctest.Wait()
		events, live := starter.log.snapshot()
		wantEvents(t, events, "start a", "started a", "hold 1", "release 1")
		if live != 0 {
			t.Fatalf("live holds = %d, want 0", live)
		}
	})
}

func TestSkipHoldsTheStreamBeforeClosingThePlayback(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		s := newHoldSupervisor(t, starter, "a", "b")
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpSkip}); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		events, live := starter.log.snapshot()
		wantEvents(t, events, "start a", "started a", "hold 1", "close a", "start b", "started b", "release 1")
		if live != 0 {
			t.Fatalf("live holds = %d, want 0", live)
		}
	})
}

// A skip of the last track leaves nothing to start: no hold, the stream goes with the track.
func TestSkipOfTheLastTrackTakesNoHold(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		s := newHoldSupervisor(t, starter, "a")
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpSkip}); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		events, _ := starter.log.snapshot()
		wantEvents(t, events, "start a", "started a", "close a")
	})
}

func TestAFailedNextStartReleasesTheHold(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		starter.fails["b"] = errors.New("start failed")
		newHoldSupervisor(t, starter, "a", "b")
		close(starter.playback(t, "a").inputDone)
		synctest.Wait()
		events, live := starter.log.snapshot()
		wantEvents(t, events, "start a", "started a", "hold 1", "start b", "started b", "release 1")
		if live != 0 {
			t.Fatalf("live holds after the failed start = %d, want 0", live)
		}
	})
}

// Review Focus 3: /stop while the next start runs releases the hold at once, not when the start returns.
func TestStopDuringAHoldReleasesIt(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		next := make(chan struct{})
		starter.gates["b"] = next
		s := newHoldSupervisor(t, starter, "a", "b")
		close(starter.playback(t, "a").inputDone)
		synctest.Wait()
		if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpStop}); err != nil {
			t.Fatal(err)
		}
		events, live := starter.log.snapshot()
		if live != 0 || !slices.Contains(events, "release 1") {
			t.Fatalf("after /stop: events %q, live holds %d; want the hold released", events, live)
		}
		close(next)
		synctest.Wait()
		events, live = starter.log.snapshot()
		if live != 0 || slices.Contains(events, "hold 2") {
			t.Fatalf("after the cancelled start: events %q, live holds %d", events, live)
		}
	})
}

// Review Focus 4: skip, then skip while the next start runs. The second skip holds the stream anew and lets the first
// hold go; the cancelled start releases nothing; the last start's return releases the second hold.
func TestSkipThenSkipHoldsOnce(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		slow := make(chan struct{})
		starter.gates["b"] = slow
		s := newHoldSupervisor(t, starter, "a", "b", "c")
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpSkip}); err != nil {
			t.Fatal(err)
		}
		synctest.Wait() // b's start waits
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpSkip}); err != nil {
			t.Fatal(err)
		}
		synctest.Wait() // the second skip cancelled b's start; c started
		events, live := starter.log.snapshot()
		if live != 0 {
			t.Fatalf("live holds once c plays = %d, want 0 (events %q)", live, events)
		}
		// The new hold is taken before the old one goes; b's cancelled start releases nothing (its playback is closed);
		// c's start releases the second hold once it returns. b's start is cancelled before the second hold is taken,
		// so its fake's "started b" runs on its own goroutine alongside the hold: only that it comes before b's close
		// is fixed.
		at := slices.Index(events, "started b")
		if at < 0 || at > slices.Index(events, "close b") {
			t.Fatalf("events = %q, want b's cancelled start returned before b's close", events)
		}
		wantEvents(t, slices.Delete(slices.Clone(events), at, at+1), "start a", "started a", "hold 1", "close a",
			"start b", "hold 2", "release 1", "close b", "start c", "started c", "release 2")
		if starter.liveWhenStarted("c") != 1 {
			t.Fatal("c's start began without the stream held")
		}
		if cur := s.State().Current; cur == nil || cur.ID != "c" {
			t.Fatal("c is not current after two skips")
		}
	})
}

// Final-review fix wave (Minor 2): the second skip of skip, skip cancels the first skip's start before it takes its
// own hold. The pool's start adopts a hold only while its context is live (livekit startSource), so a start cancelled
// first can never adopt the new hold and then let go of it.
func TestSkipThenSkipCancelsTheStartBeforeItsHold(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		starter.gates["b"] = make(chan struct{})
		s := newHoldSupervisor(t, starter, "a", "b", "c")
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpSkip}); err != nil {
			t.Fatal(err)
		}
		synctest.Wait() // b's start waits
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpSkip}); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		starter.log.mu.Lock()
		cancelled := starter.log.cancelledAt[2]
		starter.log.mu.Unlock()
		if !cancelled {
			t.Fatal("the second skip took its hold while b's start was still live")
		}
	})
}

// A skip committed by another component (the helper's hand-off, ApplyPersistedSnapshot) holds the stream as the
// supervisor's own skip does.
func TestACommittedSkipHoldsTheStream(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		starter := newHoldStarter()
		s, store := newHoldSupervisorStore(t, starter, "a", "b")
		stored, err := store.Load(t.Context(), tid(4))
		if err != nil {
			t.Fatal(err)
		}
		base := stored.State
		base.Paused = false // Load reports a stored queue as paused (restart safety); it plays
		next, err := music.Apply(base, stored.Revision, music.Operation{Kind: music.OpSkip, NowMS: 1})
		if err != nil {
			t.Fatal(err)
		}
		saved, err := store.Save(t.Context(), tid(4), stored.Revision, next)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.ApplyPersistedSnapshot(t.Context(), saved.State, saved.Revision, true); err != nil {
			t.Fatal(err)
		}
		synctest.Wait()
		events, live := starter.log.snapshot()
		wantEvents(t, events, "start a", "started a", "hold 1", "close a", "start b", "started b", "release 1")
		if live != 0 {
			t.Fatalf("live holds = %d, want 0", live)
		}
	})
}
