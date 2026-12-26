package music_test

import (
	"context"
	"errors"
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

// awaitSave waits for the next save, failing (not hanging) when none comes.
func (s *resumeOwedStore) awaitSave(t *testing.T) {
	t.Helper()
	select {
	case <-s.saved:
	case <-time.After(5 * time.Second):
		t.Fatal("the Supervisor never saved")
	}
}

// count is how many saves the store took.
func (s *resumeOwedStore) count() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return len(s.saves)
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
		store.awaitSave(t)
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

// An owed resume needs a track: when the paused last track's end emptied the queue, the hand-off saves no revision
// of its own and starts nothing.
func TestAnOwedResumeOnAnEmptiedQueueSavesNothing(t *testing.T) {
	st := &warmStarter{}
	s, store := resumeOwedFixture(t, st, music.WithPauseClock((&pauseClock{}).after))
	if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpRemove, ItemID: "b"}); err != nil {
		t.Fatal(err)
	}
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
	_ = held.Close()
	store.awaitSave(t)
	if got := s.State(); got.Revision != r+1 || got.Current != nil {
		t.Fatalf("the Supervisor's own save: state=%+v R=%d", got, r)
	}
	saves := store.count()
	_, _ = s.ApplyPersistedSnapshot(t.Context(), committed, r, true)
	if got := s.State(); got.Current != nil || s.Playing() || st.starts != 1 || store.count() != saves || got.Revision != r+1 {
		t.Fatalf("hand-off state=%+v playing=%v starts=%d saves=%d, want %d", got, s.Playing(), st.starts, store.count(), saves)
	}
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

// commitOn is another component's commit of op on base (the interaction service's view of the queue).
func (s *resumeOwedStore) commitOn(t *testing.T, base music.State, op music.OperationKind) (music.State, uint64) {
	t.Helper()
	next, err := music.Apply(base, base.Revision, music.Operation{Kind: op, NowMS: time.Now().UnixMilli()})
	if err != nil {
		t.Fatal(err)
	}
	saved, err := s.Save(t.Context(), tid(4), base.Revision, next)
	if err != nil {
		t.Fatal(err)
	}
	return next, saved
}

// scheduledPlayback is a held (Pausable) playback that tells the test, by its start number, when its monitor runs:
// the Supervisor starts the monitor only after it published the playback, under the lock a later State or Playing
// call waits for. An earlier playback's monitor may report late, hence the number.
type scheduledPlayback struct {
	warmPlayback
	number    int
	monitored chan int
}

func (p *scheduledPlayback) InputDone() <-chan struct{} { p.monitored <- p.number; return nil }
func (p *scheduledPlayback) InputErr() error            { return nil }

// scheduledStarter starts held playbacks from any goroutine (SchedulePersistedSnapshot starts off the caller's).
type scheduledStarter struct {
	mu        sync.Mutex
	fail      bool
	starts    []music.Track
	offsets   []int64
	current   *scheduledPlayback
	monitored chan int
}

func newScheduledStarter() *scheduledStarter {
	return &scheduledStarter{monitored: make(chan int, 16)}
}

func (s *scheduledStarter) Start(ctx context.Context, track music.Track) (music.Playback, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.fail {
		return nil, errors.New("start failed")
	}
	s.starts = append(s.starts, track)
	s.offsets = append(s.offsets, music.StartAtMS(ctx))
	s.current = &scheduledPlayback{warmPlayback: warmPlayback{supervisorPlayback: supervisorPlayback{done: make(chan struct{})}}, number: len(s.starts), monitored: s.monitored}
	return s.current, nil
}

func (s *scheduledStarter) setFail(fail bool) { s.mu.Lock(); s.fail = fail; s.mu.Unlock() }
func (s *scheduledStarter) held() *scheduledPlayback {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.current
}
func (s *scheduledStarter) snapshot() ([]music.Track, []int64) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]music.Track(nil), s.starts...), append([]int64(nil), s.offsets...)
}

// awaitScheduledStart fails at once when the scheduled hand-off left the player paused (nothing was scheduled);
// otherwise it waits for start number to publish its playback.
func awaitScheduledStart(t *testing.T, s *music.Supervisor, starter *scheduledStarter, number int) {
	t.Helper()
	if got := s.State(); got.Paused {
		t.Fatalf("the scheduled hand-off left the player paused: %+v", got)
	}
	for published := false; !published; {
		select {
		case n := <-starter.monitored:
			published = n == number
		case <-time.After(5 * time.Second):
			t.Fatal("the scheduled start never published its playback")
		}
	}
	if !s.Playing() {
		t.Fatalf("not playing after the scheduled start: %+v", s.State())
	}
}

// R12: /resume and a playing /skip hand their committed revision to SchedulePersistedSnapshot, which starts off the
// interaction drain. The same race loses them: a read adopts R first, then the Supervisor saves on its own on top.
func TestAScheduledResumeSurvivesAnAdoptAndASupervisorSave(t *testing.T) {
	playThenPause := func(t *testing.T) (*music.Supervisor, *resumeOwedStore, *scheduledStarter, *pauseClock) {
		starter := newScheduledStarter()
		clock := &pauseClock{}
		s, store := resumeOwedFixture(t, starter, music.WithPauseClock(clock.after))
		if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err != nil {
			t.Fatal(err)
		}
		if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpPause}); err != nil {
			t.Fatal(err)
		}
		return s, store, starter, clock
	}
	t.Run("/resume after a user pause; the paused track's end advances", func(t *testing.T) {
		s, store, starter, _ := playThenPause(t)
		held := starter.held()
		committed, r := store.commit(t, music.OpResume)
		if _, _, err := s.RefreshState(t.Context()); err != nil {
			t.Fatal(err)
		}
		store.drain()
		_ = held.Close()
		store.awaitSave(t)
		if got := s.State(); got.Revision != r+1 || !got.Paused || got.Current == nil || got.Current.ID != "b" {
			t.Fatalf("the Supervisor's own save: state=%+v R=%d", got, r)
		}
		if _, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, true); err != nil {
			t.Fatal(err)
		}
		awaitScheduledStart(t, s, starter, 2)
		if starts, _ := starter.snapshot(); len(starts) != 2 || starts[1].ID != "b" {
			t.Fatalf("starts=%v", starts)
		}
		if stored := store.latest(t); stored.Paused || stored.Current == nil || stored.Current.ID != "b" {
			t.Fatalf("stored=%+v", stored)
		}
	})
	t.Run("/resume after a user pause; the pause bound closes the held track", func(t *testing.T) {
		s, store, starter, clock := playThenPause(t)
		committed, r := store.commit(t, music.OpResume)
		if _, _, err := s.RefreshState(t.Context()); err != nil {
			t.Fatal(err)
		}
		clock.advance(11 * time.Minute)
		if _, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, true); err != nil {
			t.Fatal(err)
		}
		awaitScheduledStart(t, s, starter, 2)
		if starts, offsets := starter.snapshot(); len(starts) != 2 || offsets[1] != 42000 {
			t.Fatalf("starts=%v offsets=%v", starts, offsets)
		}
		if stored := store.latest(t); stored.Paused {
			t.Fatalf("stored=%+v", stored)
		}
	})
	t.Run("/resume after a failed start's pause; the room empties", func(t *testing.T) {
		starter := newScheduledStarter()
		starter.setFail(true)
		s, store := resumeOwedFixture(t, starter)
		if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err == nil {
			t.Fatal("the failing start succeeded")
		}
		starter.setFail(false)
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
		if _, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, true); err != nil {
			t.Fatal(err)
		}
		awaitScheduledStart(t, s, starter, 1)
		if starts, _ := starter.snapshot(); len(starts) != 1 || starts[0].ID != "a" {
			t.Fatalf("starts=%v", starts)
		}
		if stored := store.latest(t); stored.Paused || stored.Current == nil || stored.Current.ID != "a" {
			t.Fatalf("stored=%+v", stored)
		}
	})
	playingSkip := func(t *testing.T) (*music.Supervisor, *resumeOwedStore, *scheduledStarter, music.State, uint64) {
		starter := newScheduledStarter()
		s, store := resumeOwedFixture(t, starter)
		if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err != nil {
			t.Fatal(err)
		}
		committed, r := store.commitOn(t, s.State(), music.OpSkip)
		if got, _, err := s.RefreshState(t.Context()); err != nil || !got.Paused || got.Current == nil || got.Current.ID != "b" {
			t.Fatalf("adopt state=%+v err=%v", got, err)
		}
		return s, store, starter, committed, r
	}
	t.Run("a playing /skip; adopted only", func(t *testing.T) {
		s, store, starter, committed, r := playingSkip(t)
		if _, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, true); err != nil {
			t.Fatal(err)
		}
		awaitScheduledStart(t, s, starter, 2)
		if starts, _ := starter.snapshot(); len(starts) != 2 || starts[1].ID != "b" {
			t.Fatalf("starts=%v", starts)
		}
		if stored := store.latest(t); stored.Paused {
			t.Fatalf("stored=%+v", stored)
		}
	})
	t.Run("a playing /skip; the room empties", func(t *testing.T) {
		s, store, starter, committed, r := playingSkip(t)
		if err := s.EmptyRoom(t.Context()); err != nil {
			t.Fatal(err)
		}
		if _, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, true); err != nil {
			t.Fatal(err)
		}
		awaitScheduledStart(t, s, starter, 2)
		if starts, _ := starter.snapshot(); len(starts) != 2 || starts[1].ID != "b" {
			t.Fatalf("starts=%v", starts)
		}
		if stored := store.latest(t); stored.Paused || stored.Current == nil || stored.Current.ID != "b" {
			t.Fatalf("stored=%+v", stored)
		}
	})
}

// R12 guards: on the scheduled path too, a committed pause after R wins, and the mark never starts audio by itself.
func TestAScheduledOwedResumeYieldsToALaterPauseAndNeverStartsAlone(t *testing.T) {
	t.Run("a committed pause on top of a Supervisor save", func(t *testing.T) {
		s, store, starter, committed, r := pausedThenCommittedResume(t)
		if err := s.EmptyRoom(t.Context()); err != nil {
			t.Fatal(err)
		}
		store.commit(t, music.OpPause)
		_, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, true)
		if got := s.State(); err != nil || !got.Paused || s.Playing() || len(starter.startsSnapshot()) != 1 {
			t.Fatalf("err=%v state=%+v playing=%v starts=%d", err, got, s.Playing(), len(starter.startsSnapshot()))
		}
		if stored := store.latest(t); !stored.Paused {
			t.Fatalf("stored=%+v", stored)
		}
	})
	t.Run("a metadata-only hand-off of R", func(t *testing.T) {
		s, store, starter, committed, r := pausedThenCommittedResume(t)
		if err := s.EmptyRoom(t.Context()); err != nil {
			t.Fatal(err)
		}
		if _, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, false); err != nil {
			t.Fatal(err)
		}
		// The mark is spent: a later start hand-off of R is stale and starts nothing.
		if _, err := s.SchedulePersistedSnapshot(t.Context(), committed, r, true); err != nil {
			t.Fatal(err)
		}
		if got := s.State(); !got.Paused || s.Playing() || len(starter.startsSnapshot()) != 1 {
			t.Fatalf("state=%+v playing=%v starts=%d", got, s.Playing(), len(starter.startsSnapshot()))
		}
		if stored := store.latest(t); !stored.Paused {
			t.Fatalf("stored=%+v", stored)
		}
	})
}

// InCall: a published track is an active call session, playing or paused in place, and a closed supervisor has none.
func TestAPublishedTrackIsAnActiveCallSession(t *testing.T) {
	s, _ := resumeOwedFixture(t, &warmStarter{}, music.WithPauseClock((&pauseClock{}).after))
	if s.InCall() {
		t.Fatal("in a call before anything played")
	}
	if _, err := s.Apply(t.Context(), s.State().Revision, music.Operation{Kind: music.OpResume}); err != nil || !s.InCall() {
		t.Fatalf("playing: %v, in a call %v", err, s.InCall())
	}
	if _, err := s.ApplyImmediate(t.Context(), music.Operation{Kind: music.OpPause}); err != nil || !s.InCall() {
		t.Fatalf("paused in place: %v, in a call %v", err, s.InCall())
	}
	if err := s.Close(); err != nil || s.InCall() {
		t.Fatalf("closed: %v, in a call %v; want none", err, s.InCall())
	}
}
