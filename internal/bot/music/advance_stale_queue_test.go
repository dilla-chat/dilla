package music_test

import (
	"context"
	"errors"
	"runtime"
	"sync"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	music "github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/persistence"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
)

// A track queued by a command commits to the durable store before the Supervisor adopts it (the command's hand-off
// follows its save). A track that ends in that window must still advance onto the queued one: its save conflicts
// with the newer revision, so the advance adopts the stored queue and completes again, instead of pausing the player
// and leaving the track that was just queued unplayed. This is a latent race of the queue path, not the cause of the
// load-only audio holes in bot_next_queued_track_gap_is_under_150_ms.

// hookStore runs before ahead of each Save (with the revision it expects); the hook may write to the store itself.
type hookStore struct {
	supervisorStore
	before func(expected uint64)
	loaded func()
}

func (s hookStore) Load(ctx context.Context, channel id.ID) (music.State, uint64, error) {
	state, revision, err := s.supervisorStore.Load(ctx, channel)
	if s.loaded != nil {
		s.loaded()
	}
	return state, revision, err
}

func (s hookStore) Save(ctx context.Context, channel id.ID, expected uint64, state music.State) (uint64, error) {
	if s.before != nil {
		s.before(expected)
	}
	return s.supervisorStore.Save(ctx, channel, expected, state)
}

type staleRig struct {
	s       *music.Supervisor
	store   *persistence.Store
	starter *drainStarter
}

func (r *staleRig) starts() int {
	r.starter.mu.Lock()
	defer r.starter.mu.Unlock()
	return len(r.starter.starts)
}

// commit is a command's own save: read the store, apply op, commit. Its hand-off has not run.
func (r *staleRig) commit(t *testing.T, op music.Operation) persistence.Snapshot {
	t.Helper()
	saved, err := r.tryCommit(t.Context(), op)
	if err != nil {
		t.Fatal(err)
	}
	return saved
}

// tryCommit is commit without t, for a store hook running on the Supervisor's goroutine.
func (r *staleRig) tryCommit(ctx context.Context, op music.Operation) (persistence.Snapshot, error) {
	stored, err := r.store.Load(ctx, tid(4))
	if err != nil {
		return persistence.Snapshot{}, err
	}
	next, err := music.Apply(stored.State, stored.Revision, op)
	if err != nil {
		return persistence.Snapshot{}, err
	}
	return r.store.Save(ctx, tid(4), stored.Revision, next)
}

// newStaleRig starts a Supervisor playing track a (a 2 s fixture whose input ends at 1 s). hook, if set, runs ahead of
// every Supervisor save.
func newStaleRig(t *testing.T, hook func(r *staleRig, expected uint64), loaded ...func()) *staleRig {
	t.Helper()
	speaker := &drainSpeaker{queue: make(chan *drainPlayback, 8)}
	go speaker.run()
	t.Cleanup(func() { close(speaker.queue) })
	r := &staleRig{starter: &drainStarter{speaker: speaker}}
	n := &supervisorNative{rows: map[string]native.StateValue{}, binding: native.Binding{Instance: tid(1), Community: tid(2), Installation: tid(3)}}
	store, err := persistence.New(n, tid(2))
	if err != nil {
		t.Fatal(err)
	}
	r.store = store
	var qs music.QueueStore = supervisorStore{store}
	if hook != nil {
		h := hookStore{supervisorStore: supervisorStore{store}, before: func(expected uint64) { hook(r, expected) }}
		if len(loaded) > 0 {
			h.loaded = loaded[0]
		}
		qs = h
	}
	r.s, err = music.NewSupervisor(t.Context(), tid(4), qs, r.starter)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = r.s.Close() })
	a := music.Track{ID: "a", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", RequesterID: "member"}
	state, err := r.s.Apply(t.Context(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{a}})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := r.s.Apply(t.Context(), state.Revision, music.Operation{Kind: music.OpResume}); err != nil {
		t.Fatal(err)
	}
	return r
}

func trackB() music.Track {
	return music.Track{ID: "b", Provider: music.ProviderYouTube, CanonicalID: "bcdefghijkl", RequesterID: "member"}
}

func TestAdvanceFollowsAQueueCommittedBeforeItsHandOff(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		r := newStaleRig(t, nil)
		time.Sleep(500 * time.Millisecond) // a plays on (its input ends at 1 s)
		synctest.Wait()
		saved := r.commit(t, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{trackB()}})

		time.Sleep(10 * time.Second) // both tracks end, the Supervisor on the older revision at a's end
		synctest.Wait()
		if got := r.starts(); got != 2 {
			t.Fatalf("starts = %d, want 2 (the queued track plays after the one that ended)", got)
		}
		// The Supervisor's own saves kept it level with the store, with no refresh to repair it.
		stored, err := r.store.Load(t.Context(), tid(4))
		if err != nil {
			t.Fatal(err)
		}
		if got := r.s.State().Revision; got != stored.Revision {
			t.Fatalf("supervisor revision %d, stored %d", got, stored.Revision)
		}
		// The late hand-off finds the advance already ahead of it and changes nothing.
		if _, err := r.s.ApplyPersistedSnapshot(t.Context(), saved.State, saved.Revision, false); err != nil {
			t.Fatalf("late hand-off: %v", err)
		}
		st := r.s.State()
		if st.Current != nil || len(st.Queue) != 0 {
			t.Fatalf("after both tracks ended: current %v, queue %d, want none (a duplicated track would remain)", st.Current != nil, len(st.Queue))
		}
	})
}

// The hand-off's Load reads the committed revision before the advance saves on top of it, then waits for the lock the
// advance holds: the hand-off must answer nil, not a revision conflict (the command would answer unavailable though its
// track was adopted and plays).
func TestHandOffThatLoadedBeforeTheAdvanceSavedIsNotAConflict(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var mu sync.Mutex
		var gate chan struct{}
		var committed uint64
		var loads atomic.Int32
		r := newStaleRig(t, func(_ *staleRig, expected uint64) {
			mu.Lock()
			g, c := gate, committed
			mu.Unlock()
			if g != nil && expected == c {
				<-g // the advance's save on top of the committed revision waits here, holding the lock
			}
		}, func() { loads.Add(1) })
		time.Sleep(500 * time.Millisecond)
		synctest.Wait()
		saved := r.commit(t, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{trackB()}})
		mu.Lock()
		gate, committed = make(chan struct{}), saved.Revision
		mu.Unlock()
		var once sync.Once
		releaseGate := func() { once.Do(func() { mu.Lock(); defer mu.Unlock(); close(gate) }) }
		t.Cleanup(releaseGate) // a failed run must not leave the advance holding the lock for Close

		time.Sleep(time.Second) // a's input ends: the advance conflicts, adopts, and blocks in its second save
		synctest.Wait()
		type result struct {
			rev uint64
			err error
		}
		done := make(chan result, 1)
		before := loads.Load()
		go func() {
			rev, err := r.s.ApplyPersistedSnapshot(t.Context(), saved.State, saved.Revision, false)
			done <- result{rev, err}
		}()
		// Blocking on the Supervisor's mutex is not durable in a synctest bubble, so wait for the Load by yielding.
		for loads.Load() == before {
			runtime.Gosched()
		}
		releaseGate()
		synctest.Wait()
		res := <-done
		defer func() { time.Sleep(10 * time.Second); synctest.Wait() }() // b plays out, whatever the checks say
		if res.err != nil {
			t.Fatalf("hand-off after the advance's save: %v", res.err)
		}
		if res.rev <= saved.Revision {
			t.Fatalf("revision %d, want the advance's save on top of %d", res.rev, saved.Revision)
		}
		time.Sleep(10 * time.Second) // b plays out
		synctest.Wait()
		if got := r.starts(); got != 2 {
			t.Fatalf("starts = %d, want 2", got)
		}
	})
}

// The adopted state has a different current track (a command stopped the player while a played): the advance does not replay a
// or start anything, it pauses.
func TestAdvanceAdoptingADifferentCurrentTrackPauses(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		r := newStaleRig(t, nil)
		time.Sleep(500 * time.Millisecond)
		synctest.Wait()
		r.commit(t, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{trackB()}})
		r.commit(t, music.Operation{Kind: music.OpStop})
		time.Sleep(10 * time.Second)
		synctest.Wait()
		if got := r.starts(); got != 1 {
			t.Fatalf("starts = %d, want 1 (nothing is started or duplicated by the adopt)", got)
		}
		st := r.s.State()
		if !st.Paused {
			t.Fatal("the player should be paused")
		}
		if st.Current != nil || len(st.Queue) != 1 || st.Queue[0].ID != "b" {
			t.Fatalf("state after adopting: current %v queue %d, want the stopped state (no current, b still queued once)", st.Current, len(st.Queue))
		}
	})
}

// A writer that commits before every save keeps the Supervisor behind: after the bounded retries the advance pauses.
func TestAdvanceGivesUpAfterTheRetries(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		var mu sync.Mutex
		armed := false
		var hookErr error
		r := newStaleRig(t, func(r *staleRig, _ uint64) {
			mu.Lock()
			a := armed
			mu.Unlock()
			if a {
				_, err := r.tryCommit(context.Background(), music.Operation{Kind: music.OpSetVolume, Volume: 50})
				mu.Lock()
				hookErr = errors.Join(hookErr, err)
				mu.Unlock()
			}
		})
		time.Sleep(500 * time.Millisecond)
		synctest.Wait()
		mu.Lock()
		armed = true
		mu.Unlock()
		time.Sleep(10 * time.Second)
		synctest.Wait()
		mu.Lock()
		err := hookErr
		mu.Unlock()
		if err != nil {
			t.Fatalf("the competing writer failed: %v", err)
		}
		if got := r.starts(); got != 1 {
			t.Fatalf("starts = %d, want 1", got)
		}
		if st := r.s.State(); !st.Paused {
			t.Fatal("the player should be paused after the retries ran out")
		}
	})
}
