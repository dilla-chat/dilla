package store_test

import (
	"context"
	"slices"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// TestAPrunedListNeverUsesAnIdTwice: a device remembers the newest id its owner has seen. A change under an id at or below
// it would never be shown.
func TestAPrunedListNeverUsesAnIdTwice(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			user := seedUser(ctx, t, repo).ID
			var last int64
			add := func(at int64) {
				t.Helper()
				n, err := repo.AddSignInChange(ctx, store.SignInChangeRow{UserID: user, Kind: store.SignInNewCodes, At: at})
				if err != nil || n <= last {
					t.Fatalf("a change after %d got the id %d (%v), want a higher one", last, n, err)
				}
				last = n
			}
			for at := range int64(3) {
				add(at)
			}
			for _, step := range []struct {
				before int64
				left   int
			}{{2, 1}, {1000, 0}} { // the newest stays, then nobody has any
				if _, err := repo.PruneSignInChanges(ctx, step.before); err != nil {
					t.Fatalf("PruneSignInChanges: %v", err)
				}
				if rows, err := repo.ListSignInChanges(ctx, user, 10); err != nil || len(rows) != step.left {
					t.Fatalf("%d changes are left (%v), want %d", len(rows), err, step.left)
				}
				add(2)
			}
		})
	}
}

// TestNewCodesPushNoOtherChangeOut: one backup code buys a set of new ones, so rows of that kind cost next to nothing. They
// take only the places that the other kinds leave.
func TestNewCodesPushNoOtherChangeOut(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			user, other := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
			add := func(who id.ID, kind store.SignInChange) int64 {
				t.Helper()
				n, err := repo.AddSignInChange(ctx, store.SignInChangeRow{UserID: who, Kind: kind, At: 1})
				if err != nil {
					t.Fatalf("AddSignInChange: %v", err)
				}
				return n
			}
			list := func(limit int64) []int64 {
				t.Helper()
				rows, err := repo.ListSignInChanges(ctx, user, limit)
				if err != nil {
					t.Fatalf("ListSignInChanges: %v", err)
				}
				ids := make([]int64, 0, len(rows))
				for _, r := range rows {
					ids = append(ids, r.ID)
				}
				return ids
			}
			passkey := add(user, store.SignInPasskeyAdded)
			var codes []int64 // the newest first
			for range 100 {
				codes = append([]int64{add(user, store.SignInNewCodes)}, codes...)
				add(other, store.SignInPasskeyAdded)
			}
			if got, want := list(100), append(slices.Clone(codes[:99]), passkey); !slices.Equal(got, want) {
				t.Errorf("100 of 101 are %v, want the newest 99 sets of codes and then the passkey, %v", got, want)
			}
			password := add(user, store.SignInPasswordChanged)
			if got, want := list(3), []int64{password, codes[0], passkey}; !slices.Equal(got, want) {
				t.Errorf("3 of 102 are %v, want %v, in the order of their ids", got, want)
			}
			if got, want := list(1), []int64{password}; !slices.Equal(got, want) {
				t.Errorf("1 of 102 is %v, want %v", got, want)
			}
		})
	}
}
