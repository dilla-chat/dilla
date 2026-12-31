package dillad

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The maintenance tick deletes a report that has been closed for 90 days, on the hourly turn it prunes old events on,
// and leaves an open one (protocol/09 § Reports).
func TestTheMaintenanceTickDeletesOldClosedReports(t *testing.T) {
	ctx := context.Background()
	s, clk := sweepServer(t)
	repo := s.o.Repo
	open, closed := id.New(), id.New()
	for _, r := range []id.ID{open, closed} {
		if _, err := repo.PutReport(ctx, store.ReportRow{ID: r, Reporter: id.New(), GroupID: id.New(), RevealedEnvelope: []byte{1},
			KF: make([]byte, 32), FrankingKeyID: id.New(), VerificationResult: "verified", Created: 1}); err != nil {
			t.Fatal(err)
		}
	}
	now := clk.Now().Unix()
	if err := repo.UpdateReportStatus(ctx, closed, id.New(), 0, 1, &now); err != nil {
		t.Fatal(err)
	}
	held := func(r id.ID) bool {
		_, err := repo.GetReport(ctx, r, id.Zero)
		if err != nil && !errors.Is(err, store.ErrNotFound) {
			t.Fatal(err)
		}
		return err == nil
	}
	s.sweep(ctx)
	clk.Advance(api.ReportRetention - time.Second)
	s.sweep(ctx)
	if !held(open) || !held(closed) {
		t.Fatal("a report went before its 90 days")
	}
	clk.Advance(time.Hour)
	s.sweep(ctx)
	if !held(open) || held(closed) {
		t.Fatalf("after 90 days the open report is held: %v, the closed one: %v; want only the open one", held(open), held(closed))
	}
}

// The hourly turn deletes a timeout that has ended, also that of somebody who left, and no other.
func TestTheMaintenanceTickDeletesEndedTimeouts(t *testing.T) {
	ctx := context.Background()
	s, clk := sweepServer(t)
	repo := s.o.Repo
	user := func(name string) id.ID {
		t.Helper()
		u := store.UserRow{ID: id.New(), Username: name, Display: name, UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: 1}
		if err := repo.CreateUser(ctx, u); err != nil {
			t.Fatal(err)
		}
		return u.ID
	}
	owner, short, long, community := user("owner"), user("short"), user("long"), id.New()
	if err := repo.CreateCommunity(ctx, store.CommunityRow{ID: community, Owner: owner, Name: "c", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: 1}); err != nil {
		t.Fatal(err)
	}
	now := clk.Now().Unix()
	for u, lasts := range map[id.ID]int64{short: 1800, long: 2 * 3600} {
		if err := repo.PutMemberTimeout(ctx, store.MemberTimeoutRow{CommunityID: community, UserID: u, ByUser: owner, Created: now, Expires: now + lasts}); err != nil {
			t.Fatal(err)
		}
	}
	s.sweep(ctx)
	clk.Advance(time.Hour)
	s.sweep(ctx)
	for u, want := range map[id.ID]bool{short: false, long: true} {
		// Read at the time it was given, so an ended row that is still stored is found.
		if _, err := repo.GetMemberTimeout(ctx, community, u, now); (err == nil) != want {
			t.Fatalf("after the sweep a timeout is held: %v (%v), want %v", err == nil, err, want)
		}
	}
}
