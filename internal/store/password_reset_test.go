package store_test

import (
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// Migration 00076: a password that the host made has an end, which the person's sessions read with their row, and every
// password that the person writes has none.
func TestAResetPasswordHasAnEndUntilThePersonWritesOne(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := t.Context()
			user, other := seedUser(ctx, t, repo), seedUser(ctx, t, repo)
			if err := repo.ResetPasswordCredential(ctx, user.ID, "made", 10, 20); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a reset without a password = %v, want ErrNotFound", err)
			}
			if _, err := repo.GetPassword(ctx, user.ID); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("no password: %v, want ErrNotFound", err)
			}
			for _, u := range []id.ID{user.ID, other.ID} {
				if err := repo.PutPasswordCredential(ctx, u, "own", 1); err != nil {
					t.Fatal(err)
				}
			}
			device := id.New()
			if err := repo.CreateDevice(ctx, store.DeviceRow{ID: device, UserID: user.ID, DSKPub: make([]byte, 32), CredentialBlob: []byte{1}, LastSeen: 1, Created: 1}); err != nil {
				t.Fatal(err)
			}
			hash := make([]byte, 32)
			copy(hash, device[:])
			if err := repo.CreateSession(ctx, store.SessionRow{TokenHash: hash, DeviceID: device, UserID: user.ID, Scope: 1, Created: 1, Expires: 1000, IdleExpires: 1000}); err != nil {
				t.Fatal(err)
			}
			expect := func(what, phc string, end int64) {
				t.Helper()
				same := func(p *int64) bool { return p == nil && end == 0 || p != nil && *p == end }
				if row, err := repo.GetPassword(ctx, user.ID); err != nil || row.PHC != phc || !same(row.ResetExpires) {
					t.Errorf("%s: %q until %v (%v), want %q until %d", what, row.PHC, row.ResetExpires, err, phc, end)
				}
				if s, err := repo.GetSessionByHash(ctx, hash, 5); err != nil || !same(s.PasswordReset) {
					t.Errorf("%s: the session reads %v (%v), want %d", what, s.PasswordReset, err, end)
				}
			}
			expect("their own", "own", 0)
			reset := func(phc string, end int64) {
				t.Helper()
				if err := repo.ResetPasswordCredential(ctx, user.ID, phc, 10, end); err != nil {
					t.Fatal(err)
				}
			}
			reset("made", 20)
			expect("a reset", "made", 20)
			reset("made again", 30)
			expect("a second reset", "made again", 30)
			if err := repo.ChangePasswordCredential(ctx, user.ID, "chosen", 12); err != nil {
				t.Fatal(err)
			}
			expect("a new one", "chosen", 0)
			reset("made", 40)
			if err := repo.PutPasswordCredential(ctx, user.ID, "put", 13); err != nil {
				t.Fatal(err)
			}
			expect("one that is put", "put", 0)
			if row, err := repo.GetPassword(ctx, other.ID); err != nil || row.PHC != "own" || row.ResetExpires != nil {
				t.Errorf("another account's password was reset too (%v)", err)
			}
		})
	}
}

func TestAResetPasswordExpiresAtItsEnd(t *testing.T) {
	end := int64(20)
	for now, want := range map[int64]bool{19: false, 20: true, 21: true} {
		if got := (store.PasswordRow{ResetExpires: &end}).Expired(now); got != want {
			t.Errorf("at %d expired = %v, want %v", now, got, want)
		}
	}
	if (store.PasswordRow{}).Expired(1 << 40) {
		t.Error("a password without an end expired")
	}
}
