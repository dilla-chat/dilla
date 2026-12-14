package music_test

import (
	"context"
	"log/slog"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/helper"
	music "github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/livekit"
	"github.com/dilla-chat/dilla/internal/bot/music/persistence"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
)

// Live bugs 2026-12-04 (on a live instance): when the last member leaves, dillad deletes the room and the Bot's track ends under
// it. That end is the call's ordinary end: it is logged call_ended (never invalid), the track stays current and the
// queue paused (Jonas: no auto-resume, no queue clearing), and no automatic start fetches the next track from the
// provider only to be refused at call_group_join with a WARN pair.

// callEndStarter is an itemStarter that knows whether the call its room played in has ended (the pool's room-ended
// report). Every Start is a provider fetch in production (provider_check, provider_pcm, encoder run first).
type callEndStarter struct {
	*itemStarter
	ended atomic.Bool
}

func (s *callEndStarter) CallEnded() bool { return s.ended.Load() }

// pauseStore signals every saved paused state, so a test waits on the supervisor's own save rather than polling.
type pauseStore struct {
	supervisorStore
	paused chan music.State
}

func (s pauseStore) Save(ctx context.Context, channel id.ID, expected uint64, state music.State) (uint64, error) {
	revision, err := s.supervisorStore.Save(ctx, channel, expected, state)
	if err == nil && state.Paused {
		select {
		case s.paused <- state:
		default:
		}
	}
	return revision, err
}

type callEndRig struct {
	sup       *music.Supervisor
	starter   *callEndStarter
	store     pauseStore
	log       *lockedLog
	ctx       context.Context
	mu        sync.Mutex
	skipped   []string
	skipSeen  chan struct{} // signalled after each skip notice is recorded
	automatic int
}

// newCallEndRig seeds Current=first, Queue=[second] and resumes it, so first plays.
func newCallEndRig(t *testing.T, firstDurationMS int64) *callEndRig {
	t.Helper()
	n := &supervisorNative{rows: map[string]native.StateValue{}, binding: native.Binding{Instance: tid(1), Community: tid(2), Installation: tid(3)}}
	inner, err := persistence.New(n, tid(2))
	if err != nil {
		t.Fatal(err)
	}
	r := &callEndRig{starter: &callEndStarter{itemStarter: newItemStarter()}, log: &lockedLog{}, skipSeen: make(chan struct{}, 16)}
	r.store = pauseStore{supervisorStore: supervisorStore{inner: inner}, paused: make(chan music.State, 16)}
	logger := slog.New(slog.NewJSONHandler(r.log, nil))
	r.ctx = music.WithPlaybackLogger(t.Context(), logger)
	first, second := fixtureTrack("first"), fixtureTrack("second")
	first.DurationMS = firstDurationMS
	seed := music.InitialState()
	seed.Current = &first
	seed.Queue = []music.Track{second}
	seed.Revision = 1
	if _, err := r.store.supervisorStore.Save(r.ctx, tid(4), 0, seed); err != nil {
		t.Fatal(err)
	}
	r.sup, err = music.NewSupervisor(r.ctx, tid(4), r.store, r.starter, music.WithPlaybackLog(logger),
		music.WithSkippedTrack(func(_ context.Context, skips []music.SkippedTrack) {
			r.mu.Lock()
			defer r.mu.Unlock()
			for _, skip := range skips {
				r.skipped = append(r.skipped, skip.Track.ID)
			}
			select {
			case r.skipSeen <- struct{}{}:
			default:
			}
		}),
		music.WithAutomaticPlaybackFailure(func(context.Context, error) {
			r.mu.Lock()
			defer r.mu.Unlock()
			r.automatic++
		}))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = r.sup.Close() })
	if _, err := r.sup.Apply(r.ctx, r.sup.State().Revision, music.Operation{Kind: music.OpResume}); err != nil {
		t.Fatal(err)
	}
	if r.starter.startCount("first") != 1 {
		t.Fatal("first did not start")
	}
	return r
}

// waitPaused waits for the supervisor's paused save.
func (r *callEndRig) waitPaused(t *testing.T) music.State {
	t.Helper()
	select {
	case state := <-r.store.paused:
		return state
	case <-time.After(5 * time.Second):
		t.Fatal("the queue was never saved paused")
		return music.State{}
	}
}

// waitSkipNotice waits for the skip notice. The supervisor saves the paused state under its lock and reports the
// skips only after releasing it (reportSkipped), so the paused save can be seen before the notice is recorded.
func (r *callEndRig) waitSkipNotice(t *testing.T) {
	t.Helper()
	select {
	case <-r.skipSeen:
	case <-time.After(5 * time.Second):
		t.Fatal("the skip notice never arrived")
	}
}

// assertQuiet checks that nothing visible happened: no skip, no automatic-playback failure, no WARN and no invalid.
func (r *callEndRig) assertQuiet(t *testing.T) {
	t.Helper()
	r.mu.Lock()
	skipped, automatic := slices.Clone(r.skipped), r.automatic
	r.mu.Unlock()
	if len(skipped) != 0 || automatic != 0 {
		t.Fatalf("skipped=%v automatic failures=%d after the call ended", skipped, automatic)
	}
	for _, row := range logRows(t, r.log) {
		if row["level"] == "WARN" || row["level"] == "ERROR" || row["class"] == "invalid" {
			t.Fatalf("a call end logged %v", row)
		}
	}
}

func TestPlaybackEndedAfterCallEndIsCallEnded(t *testing.T) {
	for _, tc := range []struct {
		name  string
		err   error
		ended bool
	}{
		// The publisher's end carries the pool's cause.
		{"the server's call end", livekit.ErrPoolCallEnded, true},
		{"the server's call end without the starter's report", livekit.ErrPoolCallEnded, false},
		// The encoder's input closes as the room is torn down, and can win the race with the publisher's end.
		{"the encoder's cancelled input after the call ended", context.Canceled, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r := newCallEndRig(t, 0)
			r.starter.ended.Store(tc.ended)
			r.starter.end(t, "first", tc.err)
			state := r.waitPaused(t)
			if state.Current == nil || state.Current.ID != "first" || !slices.Equal(queueIDs(state), []string{"second"}) {
				t.Fatalf("state = %+v, want first kept paused with second queued", state)
			}
			rows := r.log.rows(t, "bot music playback ended")
			if len(rows) != 1 {
				t.Fatalf("playback ended lines = %d", len(rows))
			}
			if row := rows[0]; row["class"] != "call_ended" || row["detail"] != "connection" || row["level"] != "INFO" {
				t.Fatalf("playback ended = %v, want class call_ended, detail connection, INFO", row)
			}
			if r.starter.startCount("second") != 0 || r.starter.startCount("first") != 1 {
				t.Fatalf("starts = %v", r.starter.starts)
			}
			r.assertQuiet(t)
		})
	}
}

// Review Focus 5: the call ends during the Bot's automatic advance. The advance checks the call first: with the call
// ended it fetches nothing (no start of the next track), logs no WARN, and the queue stays paused on its current track.
func TestAnAutomaticAdvanceAfterTheCallEndedFetchesNothing(t *testing.T) {
	r := newCallEndRig(t, 0)
	r.starter.ended.Store(true)
	r.starter.end(t, "first", nil) // first reached its end just as the call ended
	state := r.waitPaused(t)
	if state.Current == nil || state.Current.ID != "second" || len(state.Queue) != 0 {
		t.Fatalf("state = %+v, want second current and paused", state)
	}
	if got := r.sup.State(); !got.Paused || got.Current == nil || got.Current.ID != "second" {
		t.Fatalf("supervisor state = %+v", got)
	}
	if r.starter.startCount("second") != 0 {
		t.Fatalf("the advance fetched the next track after the call ended: starts = %v", r.starter.starts)
	}
	checks := r.log.rows(t, "bot music advance")
	found := false
	for _, row := range checks {
		if row["stage"] == "call_check" {
			found = true
			if row["class"] != "call_ended" || row["level"] != "INFO" {
				t.Fatalf("call check = %v", row)
			}
		}
	}
	if !found {
		t.Fatalf("no call_check line: %s", r.log.String())
	}
	r.assertQuiet(t)
}

// Final fix wave A3 (ruling L4's exclusions): a helper failure under the track is the track's own failure even when
// the call ended at the same time. The track is removed with its skip notice and a WARN keeping the helper's class;
// the next track becomes current, paused (the call ended, so nothing is fetched).
func TestAHelperFailureAtCallEndStillRemovesTheTrack(t *testing.T) {
	for _, tc := range []struct {
		name string
		err  error
	}{
		{"a closed helper", helper.ErrClosed},
		{"a helper outcome unknown", helper.ErrOutcomeUnknown},
	} {
		t.Run(tc.name, func(t *testing.T) {
			r := newCallEndRig(t, 0)
			r.starter.ended.Store(true)
			r.starter.end(t, "first", tc.err)
			state := r.waitPaused(t)
			if state.Current == nil || state.Current.ID != "second" || len(state.Queue) != 0 {
				t.Fatalf("state = %+v, want first removed and second current, paused", state)
			}
			r.waitSkipNotice(t)
			r.mu.Lock()
			skipped := slices.Clone(r.skipped)
			r.mu.Unlock()
			if !slices.Equal(skipped, []string{"first"}) {
				t.Fatalf("skip notices = %v, want first's", skipped)
			}
			rows := r.log.rows(t, "bot music playback ended")
			if len(rows) != 1 || rows[0]["level"] != "WARN" || rows[0]["class"] == "call_ended" {
				t.Fatalf("playback ended = %v, want one WARN with the helper's class", rows)
			}
			if r.starter.startCount("second") != 0 {
				t.Fatalf("the next track was fetched after the call ended: starts = %v", r.starter.starts)
			}
		})
	}
}
