package store_test

import (
	"bytes"
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// Invariant 10: a call's messages are deleted with the close of its group, on both engines.
func TestTheMessagesOfACallAreDeletedWhenItsGroupIsClosed(t *testing.T) {
	ctx := context.Background()
	group := func(t *testing.T, repo store.Repository, kind uint8) id.ID {
		t.Helper()
		g := store.GroupRow{
			GroupID: id.New(), Binding: []byte{0x80}, Kind: kind, TargetID: id.New(), Ciphersuite: 1,
			ExternalSenderKeyID: id.New(), E2EEVersion: 1, MediaVersion: 1, PolicyVersion: 1, Created: 1_000,
		}
		if kind == 1 {
			call := id.New()
			g.CallID = &call
		}
		if err := repo.CreateGroup(ctx, g); err != nil {
			t.Fatalf("CreateGroup: %v", err)
		}
		appendHandshake(ctx, t, repo, g.GroupID, 1, 1_000)
		for seq := uint64(2); seq <= 6; seq++ {
			putMessage(ctx, t, repo, g.GroupID, seq, 1_000, nil)
		}
		return g.GroupID
	}
	seqs := func(t *testing.T, repo store.Repository, g id.ID) []uint64 {
		t.Helper()
		rows, err := repo.ListAppMessages(ctx, g, 0, 100)
		if err != nil {
			t.Fatalf("ListAppMessages: %v", err)
		}
		out := make([]uint64, 0, len(rows))
		for _, r := range rows {
			out = append(out, r.Seq)
		}
		return out
	}
	last := func(t *testing.T, repo store.Repository, g id.ID, want uint64) {
		t.Helper()
		if got, err := repo.LastHandshakeSeq(ctx, g); err != nil || got != want {
			t.Errorf("LastHandshakeSeq = %d, %v; want %d", got, err, want)
		}
	}
	listed := func(t *testing.T, repo store.Repository, after id.ID, limit int32) map[id.ID]bool {
		t.Helper()
		ids, err := repo.ListEndedCallsWithMessages(ctx, after, limit)
		if err != nil {
			t.Fatalf("ListEndedCallsWithMessages: %v", err)
		}
		out := map[id.ID]bool{}
		for i, g := range ids {
			if bytes.Compare(g[:], after[:]) <= 0 || (i > 0 && bytes.Compare(ids[i-1][:], g[:]) >= 0) {
				t.Errorf("the list is not in group order after %v: %v", after, ids)
			}
			out[g] = true
		}
		return out
	}
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			t.Run("a close deletes the messages of that call alone", func(t *testing.T) {
				ended, live, text := group(t, repo, 1), group(t, repo, 1), group(t, repo, 0)
				last(t, repo, ended, 1)
				for _, g := range []id.ID{ended, text} {
					if err := repo.CloseGroup(ctx, g, 2_000); err != nil {
						t.Fatalf("CloseGroup: %v", err)
					}
				}
				if got := seqs(t, repo, ended); len(got) != 0 {
					t.Errorf("the ended call still holds %v", got)
				}
				for what, g := range map[string]id.ID{"the live call": live, "the closed text group": text} {
					if got := seqs(t, repo, g); len(got) != 5 {
						t.Errorf("%s holds %v, want all five", what, got)
					}
				}
				last(t, repo, ended, 1)
				last(t, repo, text, 1)
				last(t, repo, id.New(), 0)
				for what, g := range map[string]id.ID{"ended": ended, "live": live, "text": text} {
					if listed(t, repo, id.ID{}, 1000)[g] {
						t.Errorf("the %s group is listed as a call with messages", what)
					}
				}
				if below, _ := groupMarks(ctx, t, repo, ended); below != 0 {
					t.Errorf("pruned_below = %d, want 0: there is nothing to resync for", below)
				}
			})
			t.Run("a close that is rolled back deletes nothing", func(t *testing.T) {
				g := group(t, repo, 1)
				if err := repo.Tx(ctx, func(tx store.Repository) error {
					if err := tx.CloseGroup(ctx, g, 2_000); err != nil {
						t.Errorf("CloseGroup: %v", err)
					}
					return errors.New("rolled back")
				}); err == nil {
					t.Fatal("the transaction was committed")
				}
				if got := seqs(t, repo, g); len(got) != 5 {
					t.Errorf("the call holds %v, want all five", got)
				}
			})
			t.Run("the close of a long call deletes one portion, and the rest is listed", func(t *testing.T) {
				g := group(t, repo, 1)
				for seq := uint64(7); seq <= store.EndedCallPortion+7; seq++ {
					putMessage(ctx, t, repo, g, seq, 1_000, nil)
				}
				if err := repo.CloseGroup(ctx, g, 2_000); err != nil {
					t.Fatalf("CloseGroup: %v", err)
				}
				got := seqs(t, repo, g)
				// Seqs 2 to EndedCallPortion+7: the oldest EndedCallPortion go with the close, six are left.
				if len(got) != 6 || got[0] != store.EndedCallPortion+2 {
					t.Fatalf("after the close %d messages are left from %v, want the newest 6", len(got), got[:min(len(got), 3)])
				}
				if !listed(t, repo, id.ID{}, 1000)[g] {
					t.Error("a closed call that still holds messages is not listed")
				}
				if listed(t, repo, g, 1000)[g] {
					t.Error("the list does not start after `after`")
				}
				if n := len(listed(t, repo, id.ID{}, 1)); n != 1 {
					t.Errorf("a list of limit 1 has %d groups", n)
				}
				if n, err := repo.DeleteEndedCallMessages(ctx, g, 1000); err != nil || n != int64(len(got)) {
					t.Fatalf("the rest: %d, %v; want %d", n, err, len(got))
				}
				if listed(t, repo, id.ID{}, 1000)[g] {
					t.Error("a call whose messages are gone is still listed")
				}
			})
			t.Run("a call closed otherwise is deleted in portions, oldest first", func(t *testing.T) {
				g, text := group(t, repo, 1), group(t, repo, 0)
				if n, err := repo.DeleteEndedCallMessages(ctx, g, 3); err != nil || n != 0 {
					t.Fatalf("a live call: %d, %v; want nothing deleted", n, err)
				}
				if err := repo.EndAllVoiceSessions(ctx, 2_000); err != nil {
					t.Fatalf("EndAllVoiceSessions: %v", err)
				}
				if err := repo.CloseGroup(ctx, text, 2_000); err != nil {
					t.Fatalf("CloseGroup: %v", err)
				}
				if n, err := repo.DeleteEndedCallMessages(ctx, text, 3); err != nil || n != 0 {
					t.Fatalf("a closed text group: %d, %v; want nothing deleted", n, err)
				}
				for i, want := range []int64{3, 2, 0} {
					if n, err := repo.DeleteEndedCallMessages(ctx, g, 3); err != nil || n != want {
						t.Fatalf("portion %d: %d, %v; want %d", i, n, err, want)
					}
					if got := seqs(t, repo, g); i == 0 && (len(got) != 2 || got[0] != 5) {
						t.Fatalf("after the first portion %v is left, want 5 and 6", got)
					}
				}
			})
		})
	}
}
