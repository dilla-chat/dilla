package store_test

import (
	"bytes"
	"context"
	"errors"
	"slices"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// signInTables are the tables that hold what a person signs in with, each with a user_id column.
var signInTables = []string{
	"password_credentials", "totp_secrets", "recovery_codes", "webauthn_users", "webauthn_credentials",
	"webauthn_ceremonies", "oidc_identities",
}

// putSignInSecrets gives user two rows' worth of everything that can be held twice: passkeys and handles under a
// former domain of the instance count too.
func putSignInSecrets(ctx context.Context, t *testing.T, repo store.Repository, user id.ID) {
	t.Helper()
	putTOTP(ctx, t, repo, user, true)
	must := func(what string, err error) {
		t.Helper()
		if err != nil {
			t.Fatalf("%s: %v", what, err)
		}
	}
	must("PutPasswordCredential", repo.PutPasswordCredential(ctx, user, "phc", 1))
	must("PutRecoveryCodes", repo.PutRecoveryCodes(ctx, user, [][]byte{bytes.Repeat([]byte{1}, 32), bytes.Repeat([]byte{2}, 32)}, 1))
	for _, rp := range []string{"dilla.example", "old.example"} {
		handle := append(append([]byte{}, user[:]...), make([]byte, 48)...)
		must("PutWebauthnUser", repo.PutWebauthnUser(ctx, user, rp, handle, 1))
		putPasskey(ctx, t, repo, user, rp, append([]byte(rp), user[:]...))
		must("PutOIDCIdentity", repo.PutOIDCIdentity(ctx, "https://"+rp, user.String(), user, 1))
		must("PutCeremony", repo.PutCeremony(ctx, store.CeremonyRow{ID: id.New(), UserID: &user, SessionJSON: "{}", Created: 1, Expires: 1 << 40}))
	}
}

// TestDeleteSignInSecretsTakesEveryKindOfOnePerson: nothing the person signed in with is left in any table, under any
// domain, and nobody else's secrets go. It works by itself and inside a caller's transaction, which can still undo it.
func TestDeleteSignInSecretsTakesEveryKindOfOnePerson(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			gone, stays := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
			putSignInSecrets(ctx, t, repo, gone)
			putSignInSecrets(ctx, t, repo, stays)
			count := func(table string, user id.ID) (n int) {
				t.Helper()
				q := "SELECT COUNT(*) FROM " + table + " WHERE user_id = "
				if name == "postgres" {
					q += "$1"
				} else {
					q += "?"
				}
				if err := rawDB(t, repo).QueryRowContext(ctx, q, user).Scan(&n); err != nil {
					t.Fatalf("%s: %v", table, err)
				}
				return n
			}
			before := map[string]int{}
			for _, table := range signInTables {
				if before[table] = count(table, gone); before[table] == 0 {
					t.Fatalf("%s holds nothing to delete", table)
				}
			}

			undo := errors.New("undo")
			if err := repo.Tx(ctx, func(tx store.Repository) error {
				if _, err := tx.DeleteSignInSecrets(ctx, gone); err != nil {
					return err
				}
				return undo
			}); !errors.Is(err, undo) {
				t.Fatalf("Tx: %v", err)
			}
			for _, table := range signInTables {
				if n := count(table, gone); n != before[table] {
					t.Errorf("%s holds %d rows after a rollback, want %d", table, n, before[table])
				}
			}

			var held int64
			for _, n := range before {
				held += int64(n)
			}
			if n, err := repo.DeleteSignInSecrets(ctx, gone); err != nil || n != held {
				t.Fatalf("DeleteSignInSecrets = %d, %v; want the %d rows there were", n, err, held)
			}
			for _, table := range signInTables {
				if n := count(table, gone); n != 0 {
					t.Errorf("%s keeps %d rows of the person", table, n)
				}
				if n := count(table, stays); n != before[table] {
					t.Errorf("%s holds %d rows of another person, want %d", table, n, before[table])
				}
			}
			if n, err := repo.DeleteSignInSecrets(ctx, gone); err != nil || n != 0 {
				t.Errorf("a second time = %d, %v; want nothing left", n, err)
			}
		})
	}
}

// TestASignInAttemptIsKeptWithALiveAccountOnly: for an account that is gone, or an id nobody has, the address alone
// stays countable.
func TestASignInAttemptIsKeptWithALiveAccountOnly(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			live, gone, nobody := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID, id.New()
			if err := repo.TombstoneUser(ctx, gone, 5); err != nil {
				t.Fatalf("TombstoneUser: %v", err)
			}
			for _, user := range []*id.ID{&live, &gone, &nobody, nil} {
				if err := repo.RecordLoginAttempt(ctx, store.LoginAttemptRow{UserID: user, IP: "192.0.2.7", At: 1}); err != nil {
					t.Fatalf("RecordLoginAttempt: %v", err)
				}
			}
			var all, named int
			if err := rawDB(t, repo).QueryRowContext(ctx, "SELECT COUNT(*), COUNT(user_id) FROM login_attempts").Scan(&all, &named); err != nil {
				t.Fatal(err)
			}
			if n, err := repo.CountLoginFailures(ctx, live, 0); err != nil || n != 1 || all != 4 || named != 1 {
				t.Errorf("%d attempts, %d with an account, %d for the live one (%v); want 4, 1 and 1", all, named, n, err)
			}
		})
	}
}

// TestPruneLoginAttempts: the oldest go first, a step looks at no more than its limit, and an attempt for an unknown name
// goes like any other. An attempt at the very time stays. One that a clock ahead of its time wrote goes, or a step would
// find it first again and again, and never what was stored after it.
func TestPruneLoginAttempts(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			user := seedUser(ctx, t, repo).ID
			for i, at := range []int64{900, 901, 1, 2, 3, 4, 5, 6, 899} {
				who := &user
				if i%2 == 1 {
					who = nil
				}
				if err := repo.RecordLoginAttempt(ctx, store.LoginAttemptRow{UserID: who, IP: "192.0.2.7", At: at}); err != nil {
					t.Fatalf("RecordLoginAttempt: %v", err)
				}
			}
			left := func() (at []int64) {
				t.Helper()
				rows, err := rawDB(t, repo).QueryContext(ctx, "SELECT at FROM login_attempts ORDER BY at")
				if err != nil {
					t.Fatal(err)
				}
				defer func() { _ = rows.Close() }()
				for rows.Next() {
					var n int64
					if err := rows.Scan(&n); err != nil {
						t.Fatal(err)
					}
					at = append(at, n)
				}
				if err := rows.Err(); err != nil {
					t.Fatal(err)
				}
				return at
			}
			for _, step := range []struct {
				limit, deleted int64
				left           []int64
			}{{3, 3, []int64{2, 3, 4, 5, 6, 899}}, {2, 2, []int64{4, 5, 6, 899}}, {5, 1, []int64{5, 6, 899}}, {5, 0, []int64{5, 6, 899}}} {
				n, err := repo.PruneLoginAttempts(ctx, 5, 899, step.limit)
				if got := left(); err != nil || n != step.deleted || !slices.Equal(got, step.left) {
					t.Fatalf("a step of %d deleted %d (%v) and left %v, want %d and %v", step.limit, n, err, got, step.deleted, step.left)
				}
			}
		})
	}
}

// TestLockUserNeedsATransactionAndAUser: outside a transaction the lock would end with its statement. A deleted account
// can be held, since its deletion may still have to be finished.
func TestLockUserNeedsATransactionAndAUser(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			user := seedUser(ctx, t, repo).ID
			if err := repo.TombstoneUser(ctx, user, 5); err != nil {
				t.Fatalf("TombstoneUser: %v", err)
			}
			if err := repo.LockUser(ctx, user); err == nil {
				t.Error("LockUser outside a transaction was accepted")
			}
			lock := func(u id.ID) error {
				return repo.Tx(ctx, func(tx store.Repository) error { return tx.LockUser(ctx, u) })
			}
			if err := lock(user); err != nil {
				t.Errorf("LockUser of a deleted account: %v", err)
			}
			if err := lock(id.New()); !errors.Is(err, store.ErrNotFound) {
				t.Errorf("LockUser of nobody = %v, want ErrNotFound", err)
			}
		})
	}
}

// TestUnfinishedDeletions: a page by id of the people deleted by then who are not marked. A mark needs a deleted account.
// The query reads the index that holds those alone, so the accounts that are finished cost nothing, however many.
func TestUnfinishedDeletions(t *testing.T) {
	ctx := context.Background()
	for name, repo := range engines(t) {
		t.Run(name, func(t *testing.T) {
			var gone []id.ID
			for _, at := range []int64{5, 6, 7} {
				u := seedUser(ctx, t, repo).ID
				if err := repo.TombstoneUser(ctx, u, at); err != nil {
					t.Fatalf("TombstoneUser: %v", err)
				}
				gone = append(gone, u)
			}
			live := seedUser(ctx, t, repo).ID
			page := func(until int64, after id.ID, limit int64) []id.ID {
				t.Helper()
				ids, err := repo.ListUnfinishedDeletions(ctx, until, after, limit)
				if err != nil {
					t.Fatalf("ListUnfinishedDeletions: %v", err)
				}
				return ids
			}
			sorted := func(ids ...id.ID) []id.ID {
				slices.SortFunc(ids, func(a, b id.ID) int { return bytes.Compare(a[:], b[:]) })
				return ids
			}
			if got, want := page(6, id.ID{}, 10), sorted(gone[0], gone[1]); !slices.Equal(got, want) {
				t.Errorf("deleted until 6: %v, want %v", got, want)
			}
			all := sorted(slices.Clone(gone)...)
			if got := page(7, all[0], 1); !slices.Equal(got, all[1:2]) {
				t.Errorf("one after the first: %v, want %v", got, all[1:2])
			}
			if err := repo.SetDeletionFinished(ctx, gone[1], 9); err != nil {
				t.Fatalf("SetDeletionFinished: %v", err)
			}
			if got, want := page(7, id.ID{}, 10), sorted(gone[0], gone[2]); !slices.Equal(got, want) {
				t.Errorf("after the mark: %v, want %v", got, want)
			}
			for _, u := range []id.ID{live, id.New()} {
				if err := repo.SetDeletionFinished(ctx, u, 9); !errors.Is(err, store.ErrNotFound) {
					t.Errorf("marking an account that is not deleted = %v, want ErrNotFound", err)
				}
			}
			if name != "sqlite" {
				return // Postgres reads a small table whole
			}
			var a, b, c int
			var plan string
			if err := rawDB(t, repo).QueryRowContext(ctx, `EXPLAIN QUERY PLAN SELECT id FROM users
				WHERE kind = 0 AND deleted_at IS NOT NULL AND deletion_finished_at IS NULL AND id > ? AND deleted_at <= ? ORDER BY id LIMIT ?`,
				live, 7, 10).Scan(&a, &b, &c, &plan); err != nil || !strings.Contains(plan, "users_deletion_unfinished") {
				t.Errorf("the plan is %q (%v), want the index of unfinished deletions", plan, err)
			}
		})
	}
}
