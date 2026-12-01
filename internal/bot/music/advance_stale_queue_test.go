package music_test

import (
	"testing"
	"testing/synctest"
	"time"

	music "github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/persistence"
	"github.com/dilla-chat/dilla/internal/bot/native"
)

// A track queued by a command commits to the durable store before the Supervisor adopts it (the command's hand-off
// follows its save). A track that ends in that window must still advance onto the queued one: its save conflicts
// with the newer revision, so the advance adopts the stored queue and completes again, instead of pausing the player
// and leaving the track that was just queued unplayed (the load-only flake of bot_next_queued_track_gap_is_under_150_ms).
func TestAdvanceFollowsAQueueCommittedBeforeItsHandOff(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		speaker := &drainSpeaker{queue: make(chan *drainPlayback, 4)}
		go speaker.run()
		defer close(speaker.queue)
		starter := &drainStarter{speaker: speaker}
		n := &supervisorNative{rows: map[string]native.StateValue{}, binding: native.Binding{Instance: tid(1), Community: tid(2), Installation: tid(3)}}
		store, err := persistence.New(n, tid(2))
		if err != nil {
			t.Fatal(err)
		}
		s, err := music.NewSupervisor(t.Context(), tid(4), supervisorStore{store}, starter)
		if err != nil {
			t.Fatal(err)
		}
		defer s.Close()
		a := music.Track{ID: "a", Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk", RequesterID: "member"}
		b := music.Track{ID: "b", Provider: music.ProviderYouTube, CanonicalID: "bcdefghijkl", RequesterID: "member"}
		state, err := s.Apply(t.Context(), 0, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{a}})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := s.Apply(t.Context(), state.Revision, music.Operation{Kind: music.OpResume}); err != nil {
			t.Fatal(err)
		}
		time.Sleep(500 * time.Millisecond) // a plays on (its input ends at 1 s)
		synctest.Wait()

		// The command's own save: read the store, append, commit. Its hand-off to the Supervisor has not run yet.
		stored, err := store.Load(t.Context(), tid(4))
		if err != nil {
			t.Fatal(err)
		}
		queued, err := music.Apply(stored.State, stored.Revision, music.Operation{Kind: music.OpEnqueue, Tracks: []music.Track{b}})
		if err != nil {
			t.Fatal(err)
		}
		saved, err := store.Save(t.Context(), tid(4), stored.Revision, queued)
		if err != nil {
			t.Fatal(err)
		}

		time.Sleep(10 * time.Second) // a ends with the Supervisor still on the older revision
		synctest.Wait()

		starter.mu.Lock()
		starts := len(starter.starts)
		starter.mu.Unlock()
		if starts != 2 {
			t.Fatalf("starts = %d, want 2 (the queued track plays after the one that ended)", starts)
		}

		// The late hand-off finds the advance already ahead of it and changes nothing.
		if _, err := s.ApplyPersistedSnapshot(t.Context(), saved.State, saved.Revision, false); err != nil {
			t.Fatalf("late hand-off: %v", err)
		}
		if cur := s.State().Current; cur != nil {
			t.Fatalf("current after both tracks ended = %q, want none", cur.ID)
		}
	})
}
