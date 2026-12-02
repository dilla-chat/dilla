package music_test

import (
	"context"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/persistence"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
)

// resumeOwedStore records every state written, in order, so a test reads the stored Paused as it was saved: Load
// reports every stored queue as paused (restart-safe), so it cannot tell a committed resume from a pause.
type resumeOwedStore struct {
	supervisorStore
	mu    sync.Mutex
	saves []music.State
	saved chan struct{}
}

func (s *resumeOwedStore) Save(ctx context.Context, channel id.ID, expected uint64, state music.State) (uint64, error) {
	revision, err := s.supervisorStore.Save(ctx, channel, expected, state)
	if err == nil {
		s.mu.Lock()
		s.saves = append(s.saves, state)
		s.mu.Unlock()
		s.saved <- struct{}{}
	}
	return revision, err
}

// latest is the state the store holds now, as it was written.
func (s *resumeOwedStore) latest(t *testing.T) music.State {
	t.Helper()
	s.mu.Lock()
	defer s.mu.Unlock()
	if len(s.saves) == 0 {
		t.Fatal("nothing was saved")
	}
	return s.saves[len(s.saves)-1]
}

func (s *resumeOwedStore) drain() {
	for {
		select {
		case <-s.saved:
		default:
			return
		}
	}
}

// commit is another component's revision-checked commit (the /play, /pause interaction): it reads the stored queue
// as the interaction service does and saves op on top of it.
func (s *resumeOwedStore) commit(t *testing.T, op music.OperationKind) (music.State, uint64) {
	t.Helper()
	stored, revision, err := s.Load(t.Context(), tid(4))
	if err != nil {
		t.Fatal(err)
	}
	next, err := music.Apply(stored, revision, music.Operation{Kind: op, NowMS: time.Now().UnixMilli()})
	if err != nil {
		t.Fatal(err)
	}
	saved, err := s.Save(t.Context(), tid(4), revision, next)
	if err != nil {
		t.Fatal(err)
	}
	return next, saved
}

// resumeOwedFixture queues a and b on a fresh supervisor; nothing plays yet.
func resumeOwedFixture(t *testing.T, starter music.TrackStarter, opts ...music.SupervisorOption) (*music.Supervisor, *resumeOwedStore) {
	t.Helper()
	n := &supervisorNative{rows: map[string]native.StateValue{}, binding: native.Binding{Instance: tid(1), Community: tid(2), Installation: tid(3)}}
	inner, err := persistence.New(n, tid(2))
	if err != nil {
		t.Fatal(err)
	}
	store := &resumeOwedStore{supervisorStore: supervisorStore{inner}, saved: make(chan struct{}, 64)}
	s, err := music.NewSupervisor(t.Context(), tid(4), store, starter, opts...)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	tracks := []music.Track{
		{ID: "a", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", RequesterID: "member"},
		{ID: "b", Provider: music.ProviderYouTube, CanonicalID: "bcdefghijkl", RequesterID: "member"},
	}
	if _, err := s.Apply(t.Context(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: tracks}); err != nil {
		t.Fatal(err)
	}
	return s, store
}

// The race (polish 3, item 4): a /play commits a resume at R while the Supervisor holds a local pause; a state read
// adopts R before the /play's hand-off and keeps the local pause (a read cannot tell a committed resume from a pause);
// the Supervisor then saves on its own on top of R. The hand-off must still resume: a committed /play resume is never
// lost to a Supervisor save.
func TestACommittedPlayResumeSurvivesAnAdoptAndASupervisorSave(t *testing.T) {
	t.Run("a user pause, then the paused track's end advances", func(t *testing.T) {
		st := &warmStarter{}
		s, store := resumeOwedFixture(t, st, music.WithPauseClock((&pauseClock{}).after))
		if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err != nil {
			t.Fatal(err)
		}
		held := st.current
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpPause}); err != nil {
			t.Fatal(err)
		}
		committed, r := store.commit(t, music.OpResume)
		if _, _, err := s.RefreshState(t.Context()); err != nil {
			t.Fatal(err)
		}
		store.drain()
		// The held track ends cleanly while paused: the Supervisor completes it and saves the successor, paused, at R+1.
		_ = held.Close()
		<-store.saved
		if got := s.State(); got.Revision != r+1 || !got.Paused || got.Current == nil || got.Current.ID != "b" {
			t.Fatalf("the Supervisor's own save: state=%+v R=%d", got, r)
		}
		_, err := s.ApplyPersistedSnapshot(t.Context(), committed, r, true)
		if got := s.State(); err != nil || got.Paused || !s.Playing() || st.starts != 2 {
			t.Fatalf("hand-off err=%v state=%+v playing=%v starts=%d", err, got, s.Playing(), st.starts)
		}
		if stored := store.latest(t); stored.Paused || stored.Current == nil || stored.Current.ID != "b" {
			t.Fatalf("stored=%+v", stored)
		}
	})
	t.Run("a user pause, then the pause bound closes the held track", func(t *testing.T) {
		st := &warmStarter{}
		clock := &pauseClock{}
		s, store := resumeOwedFixture(t, st, music.WithPauseClock(clock.after))
		if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err != nil {
			t.Fatal(err)
		}
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpPause}); err != nil {
			t.Fatal(err)
		}
		committed, r := store.commit(t, music.OpResume)
		if _, _, err := s.RefreshState(t.Context()); err != nil {
			t.Fatal(err)
		}
		clock.advance(11 * time.Minute)
		_, err := s.ApplyPersistedSnapshot(t.Context(), committed, r, true)
		if got := s.State(); err != nil || got.Paused || !s.Playing() || st.starts != 2 || st.offsets[1] != 42000 {
			t.Fatalf("hand-off err=%v state=%+v playing=%v starts=%d offsets=%v", err, got, s.Playing(), st.starts, st.offsets)
		}
		if stored := store.latest(t); stored.Paused {
			t.Fatalf("stored=%+v", stored)
		}
	})
	t.Run("a failed start's pause, then the room empties", func(t *testing.T) {
		starter := &supervisorStarter{fail: true}
		s, store := resumeOwedFixture(t, starter)
		if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err == nil {
			t.Fatal("the failing start succeeded")
		}
		if got := s.State(); !got.Paused || got.Current == nil || got.Current.ID != "a" {
			t.Fatalf("after the failed start: %+v", got)
		}
		starter.fail = false
		committed, r := store.commit(t, music.OpResume)
		if _, _, err := s.RefreshState(t.Context()); err != nil {
			t.Fatal(err)
		}
		if err := s.EmptyRoom(t.Context()); err != nil {
			t.Fatal(err)
		}
		if got := s.State(); got.Revision != r+1 || !got.Paused {
			t.Fatalf("the Supervisor's own save: state=%+v R=%d", got, r)
		}
		_, err := s.ApplyPersistedSnapshot(t.Context(), committed, r, true)
		if got := s.State(); err != nil || got.Paused || !s.Playing() || len(starter.starts) != 1 || starter.starts[0].ID != "a" {
			t.Fatalf("hand-off err=%v state=%+v playing=%v starts=%v", err, got, s.Playing(), starter.starts)
		}
		if stored := store.latest(t); stored.Paused || stored.Current == nil || stored.Current.ID != "a" {
			t.Fatalf("stored=%+v", stored)
		}
	})
}

// pausedThenCommittedResume runs steps 1–3 of the race on a non-held playback: a played, paused locally (P), a /play
// resume committed at R, and a state read that adopted R with the local pause kept.
func pausedThenCommittedResume(t *testing.T) (*music.Supervisor, *resumeOwedStore, *supervisorStarter, music.State, uint64) {
	t.Helper()
	starter := &supervisorStarter{}
	s, store := resumeOwedFixture(t, starter)
	if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpPause}); err != nil {
		t.Fatal(err)
	}
	committed, r := store.commit(t, music.OpResume)
	if got, revision, err := s.RefreshState(t.Context()); err != nil || revision != r || !got.Paused {
		t.Fatalf("adopt state=%+v revision=%d err=%v", got, revision, err)
	}
	return s, store, starter, committed, r
}

// Review Focus 4: a committed pause after the /play wins over the owed resume, whether the Supervisor adopted it or
// it sits unread on top of the Supervisor's own save.
func TestALaterCommittedPauseClearsTheOwedResume(t *testing.T) {
	t.Run("adopted", func(t *testing.T) {
		s, store, starter, committed, r := pausedThenCommittedResume(t)
		store.commit(t, music.OpPause)
		if _, _, err := s.RefreshState(t.Context()); err != nil {
			t.Fatal(err)
		}
		// The stale hand-off is answered as today: no error, nothing started (the /play then answers unavailable).
		_, err := s.ApplyPersistedSnapshot(t.Context(), committed, r, true)
		if got := s.State(); err != nil || !got.Paused || s.Playing() || len(starter.startsSnapshot()) != 1 {
			t.Fatalf("err=%v state=%+v playing=%v starts=%d", err, got, s.Playing(), len(starter.startsSnapshot()))
		}
		if stored := store.latest(t); !stored.Paused {
			t.Fatalf("stored=%+v", stored)
		}
	})
	t.Run("unread, on top of a Supervisor save", func(t *testing.T) {
		s, store, starter, committed, r := pausedThenCommittedResume(t)
		if err := s.EmptyRoom(t.Context()); err != nil {
			t.Fatal(err)
		}
		store.commit(t, music.OpPause)
		// The stale hand-off is answered as today: no error, nothing started (the /play then answers unavailable).
		_, err := s.ApplyPersistedSnapshot(t.Context(), committed, r, true)
		if got := s.State(); err != nil || !got.Paused || s.Playing() || len(starter.startsSnapshot()) != 1 {
			t.Fatalf("err=%v state=%+v playing=%v starts=%d", err, got, s.Playing(), len(starter.startsSnapshot()))
		}
		if stored := store.latest(t); !stored.Paused {
			t.Fatalf("stored=%+v", stored)
		}
	})
}

// Review Focus 4: the owed resume never starts audio by itself: not after the Supervisor's save, not on a later read,
// and not on a metadata-only hand-off of R.
func TestAnOwedResumeNeverStartsAudioWithoutItsHandOff(t *testing.T) {
	s, store, starter, committed, r := pausedThenCommittedResume(t)
	if err := s.EmptyRoom(t.Context()); err != nil {
		t.Fatal(err)
	}
	if _, _, err := s.RefreshState(t.Context()); err != nil {
		t.Fatal(err)
	}
	if _, err := s.ApplyPersistedSnapshot(t.Context(), committed, r, false); err != nil {
		t.Fatal(err)
	}
	if got := s.State(); !got.Paused || s.Playing() || len(starter.startsSnapshot()) != 1 {
		t.Fatalf("state=%+v playing=%v starts=%d", got, s.Playing(), len(starter.startsSnapshot()))
	}
	if stored := store.latest(t); !stored.Paused {
		t.Fatalf("stored=%+v", stored)
	}
}
