package music

import (
	"context"
	"sync"
	"testing"
	"testing/synctest"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
)

// gpui13 round 2 (R4 item 2): a start that bails out before it calls the starter (a scheduled start that finds
// nothing to play, a start that waited for an earlier one and finds nothing left to do, a hand-off that schedules
// nothing) releases the stream hold at once. It never leaves the room's stream publishing silence until the
// publisher's 3 s bound. The tests run on synctest's clock: no time passes before the release.

type memQueueStore struct {
	mu       sync.Mutex
	state    State
	revision uint64
}

func (m *memQueueStore) Load(context.Context, id.ID) (State, uint64, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return cloneState(m.state), m.revision, nil
}

func (m *memQueueStore) Save(_ context.Context, _ id.ID, expected uint64, state State) (uint64, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if expected != m.revision {
		return 0, ErrRevisionConflict
	}
	m.state, m.revision = cloneState(state), state.Revision // the store's revision is the state's, as the helper's
	return m.revision, nil
}

type countingStarter struct {
	mu     sync.Mutex
	starts int
}

func (c *countingStarter) Start(context.Context, Track) (Playback, error) {
	c.mu.Lock()
	c.starts++
	c.mu.Unlock()
	return nil, context.Canceled
}

type bailRig struct {
	s        *Supervisor
	starter  *countingStarter
	released chan struct{}
	began    time.Time
}

func newBailRig(t *testing.T) *bailRig {
	t.Helper()
	starter := &countingStarter{}
	s, err := NewSupervisor(t.Context(), id.New(), &memQueueStore{}, starter)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	r := &bailRig{s: s, starter: starter, released: make(chan struct{}, 1), began: time.Now()}
	return r
}

// hold gives the supervisor a hold, as an advance or a skip takes one. Call with s.mu held.
func (r *bailRig) holdLocked() {
	r.s.streamHold = &heldStream{release: func() { r.released <- struct{}{} }}
}

func (r *bailRig) wantReleasedAtOnce(t *testing.T) {
	t.Helper()
	synctest.Wait()
	select {
	case <-r.released:
	default:
		t.Fatal("the bailed-out start left the stream held (until the publisher's bound)")
	}
	if waited := time.Since(r.began); waited != 0 {
		t.Fatalf("the hold was released after %v, want at once", waited)
	}
	r.s.mu.Lock()
	defer r.s.mu.Unlock()
	if r.s.streamHold != nil {
		t.Fatal("the supervisor still names a hold")
	}
}

func TestAScheduledStartThatBailsOutReleasesTheHold(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		r := newBailRig(t)
		r.s.mu.Lock()
		r.holdLocked()
		r.s.scheduleStartLocked() // the queue holds no current track by the time it runs
		r.s.mu.Unlock()
		r.wantReleasedAtOnce(t)
		if r.starter.starts != 0 {
			t.Fatal("the bailed-out start called the starter")
		}
	})
}

func TestAStartThatWaitedAndFindsNothingToStartReleasesTheHold(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		r := newBailRig(t)
		earlier := &startRun{done: make(chan struct{}), cancel: func() {}}
		r.s.mu.Lock()
		r.holdLocked()
		r.s.starting = earlier
		r.s.mu.Unlock()
		go func() {
			r.s.mu.Lock()
			defer r.s.mu.Unlock()
			_, _ = r.s.startLocked(r.s.ctx, false, nil)
		}()
		synctest.Wait() // it waits for the earlier start
		r.s.mu.Lock()
		r.s.starting = nil
		close(earlier.done) // the earlier start ended with nothing playing and nothing current
		r.s.mu.Unlock()
		r.wantReleasedAtOnce(t)
	})
}

func TestAHandOffThatSchedulesNoStartReleasesTheHold(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		r := newBailRig(t)
		r.s.mu.Lock()
		r.holdLocked()
		committed, revision := cloneState(r.s.state), r.s.revision
		r.s.mu.Unlock()
		// A hand-off of the revision the supervisor already runs on: it changes nothing and starts nothing.
		if _, err := r.s.SchedulePersistedSnapshot(t.Context(), committed, revision, true); err != nil {
			t.Fatal(err)
		}
		r.wantReleasedAtOnce(t)
	})
}
