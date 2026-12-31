package dillad

import (
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// TestTheMaintenanceTickPrunesOldSignInAttempts: attempts go after 30 days, but never before the lockout could still look
// at them. Every hour is enough, and a pile larger than one step goes in one pass.
func TestTheMaintenanceTickPrunesOldSignInAttempts(t *testing.T) {
	const day = 24 * time.Hour
	for name, c := range map[string]struct {
		window config.Duration
		kept   time.Duration
	}{
		"the usual window":               {"15m", 30 * day},
		"a window longer than retention": {"1440h", 60 * day},
	} {
		t.Run(name, func(t *testing.T) {
			ctx := t.Context()
			s, clk := sweepServer(t)
			s.o.Config.Auth.Lockout.ObservationWindow = c.window
			user := store.UserRow{ID: id.New(), Username: "ada", Display: "Ada", UMKPub: make([]byte, 32), SSKPub: make([]byte, 32),
				SigUMKSSK: make([]byte, 64), Created: 1}
			if err := s.o.Repo.CreateUser(ctx, user); err != nil {
				t.Fatal(err)
			}
			const attempts = loginAttemptStep + 5
			if err := s.o.Repo.Tx(ctx, func(tx store.Repository) error {
				for range attempts {
					if err := tx.RecordLoginAttempt(ctx, store.LoginAttemptRow{UserID: &user.ID, IP: "192.0.2.7", At: clk.Now().Unix()}); err != nil {
						return err
					}
				}
				return nil
			}); err != nil {
				t.Fatal(err)
			}
			sweepFinds := func(want int64) {
				t.Helper()
				s.sweep(ctx)
				if n, err := s.o.Repo.CountLoginFailures(ctx, user.ID, 0); err != nil || n != want {
					t.Fatalf("%d attempts after the sweep (%v), want %d", n, err, want)
				}
			}
			clk.Advance(c.kept)
			sweepFinds(attempts)
			clk.Advance(time.Hour - time.Second)
			sweepFinds(attempts) // old enough, and less than an hour since the last pass
			clk.Advance(time.Second)
			sweepFinds(0)
		})
	}
}

// An attempt that a clock far ahead of its time wrote goes at the next pass. It would stand before all that comes after it.
func TestTheSweepDeletesAttemptsOfAClockThatRanAhead(t *testing.T) {
	ctx := t.Context()
	s, clk := sweepServer(t)
	user := store.UserRow{ID: id.New(), Username: "ada", Display: "Ada", UMKPub: make([]byte, 32), SSKPub: make([]byte, 32),
		SigUMKSSK: make([]byte, 64), Created: 1}
	if err := s.o.Repo.CreateUser(ctx, user); err != nil {
		t.Fatal(err)
	}
	for _, ahead := range []time.Duration{365 * 24 * time.Hour, 2 * time.Minute, 0} {
		at := clk.Now().Add(ahead).Unix()
		if err := s.o.Repo.RecordLoginAttempt(ctx, store.LoginAttemptRow{UserID: &user.ID, IP: "192.0.2.7", At: at}); err != nil {
			t.Fatal(err)
		}
	}
	s.sweep(ctx)
	if n, err := s.o.Repo.CountLoginFailures(ctx, user.ID, 0); err != nil || n != 2 {
		t.Fatalf("%d attempts after the sweep (%v), want 2: those of a right clock, or nearly", n, err)
	}
}
