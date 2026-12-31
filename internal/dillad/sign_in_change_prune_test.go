package dillad

import (
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

func TestChangesGoAfterNinetyDays(t *testing.T) {
	ctx := t.Context()
	s, clk := sweepServer(t)
	user := store.UserRow{ID: id.New(), Username: "ada", Display: "Ada", UMKPub: make([]byte, 32), SSKPub: make([]byte, 32),
		SigUMKSSK: make([]byte, 64), Created: 1}
	if err := s.o.Repo.CreateUser(ctx, user); err != nil {
		t.Fatal(err)
	}
	change := func() {
		t.Helper()
		if _, err := s.o.Repo.AddSignInChange(ctx, store.SignInChangeRow{UserID: user.ID, Kind: store.SignInNewCodes, At: clk.Now().Unix()}); err != nil {
			t.Fatal(err)
		}
	}
	sweepLeaves := func(want int) {
		t.Helper()
		s.sweep(ctx)
		if rows, err := s.o.Repo.ListSignInChanges(ctx, user.ID, 100); err != nil || len(rows) != want {
			t.Fatalf("%d changes after the sweep (%v), want %d", len(rows), err, want)
		}
	}
	change()
	clk.Advance(24 * time.Hour)
	change()
	clk.Advance(89 * 24 * time.Hour)
	sweepLeaves(2) // ninety days to the second
	clk.Advance(time.Hour - time.Second)
	sweepLeaves(2) // old enough, and less than an hour since the last pass
	clk.Advance(time.Second)
	sweepLeaves(1)
	clk.Advance(24 * time.Hour)
	sweepLeaves(0)
}
