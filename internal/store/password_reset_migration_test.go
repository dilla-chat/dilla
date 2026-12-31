package store_test

import (
	"database/sql"
	"io/fs"
	"os"
	"testing"

	"github.com/pressly/goose/v3"

	"github.com/dilla-chat/dilla/internal/auth"
	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
	sqlitemigrations "github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

// TestTheWayBackEndsAOneTimePassword: an older server knows no end of a password, so one that the host made would sign in
// there for good, an expired one too. The person's own stay.
func TestTheWayBackEndsAOneTimePassword(t *testing.T) {
	type leg struct {
		db      *sql.DB
		dialect goose.Dialect
		fs      fs.FS
	}
	legs := map[string]leg{"sqlite": {openSQLite(t), goose.DialectSQLite3, sqlitemigrations.FS}}
	if dsn := os.Getenv("DILLA_TEST_PG"); dsn != "" {
		db, err := sql.Open("pgx", freshPostgresDSN(t, dsn))
		if err != nil {
			t.Fatalf("open: %v", err)
		}
		t.Cleanup(func() { db.Close() })
		legs["postgres"] = leg{db, goose.DialectPostgres, pgmigrations.FS}
	} else {
		t.Log("DILLA_TEST_PG is unset: the Postgres leg runs in CI's go-postgres jobs")
	}
	params := auth.PasswordParams{MemoryKiB: 64, Iterations: 1, Parallelism: 1, SaltBytes: 16, KeyBytes: 32}
	for name, l := range legs {
		t.Run(name, func(t *testing.T) {
			ctx := t.Context()
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.UpTo(ctx, 76); err != nil {
				t.Fatalf("up to 00076: %v", err)
			}
			bytea := func(hex string) string {
				if l.dialect == goose.DialectPostgres {
					return `decode('` + hex + `', 'hex')`
				}
				return `x'` + hex + `'`
			}
			zeros := func(n int) string {
				out := ""
				for range n {
					out += "00"
				}
				return bytea(out)
			}
			works := map[string]string{"01": "a password of their own", "02": "one-time"}
			for nr, pw := range works {
				phc, err := auth.HashPassword(pw, params)
				if err != nil {
					t.Fatal(err)
				}
				id, end := bytea("000000000000000000000000000000"+nr), "NULL"
				if nr == "02" {
					end = "5"
				}
				for _, q := range []string{
					`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (` + id + `, 'u` + nr + `', 'u', 0, ` + zeros(32) + `, ` + zeros(32) + `, ` + zeros(64) + `, 1)`,
					`INSERT INTO password_credentials (user_id, phc, updated, reset_expires) VALUES (` + id + `, '` + phc + `', 1, ` + end + `)`,
				} {
					if _, err := l.db.ExecContext(ctx, q); err != nil {
						t.Fatalf("%s: %v", q, err)
					}
				}
			}
			if _, err := p.DownTo(ctx, 75); err != nil {
				t.Fatalf("down to 00075: %v", err)
			}
			for nr, pw := range works {
				var phc string
				if err := l.db.QueryRowContext(ctx, `SELECT phc FROM password_credentials WHERE user_id = `+bytea("000000000000000000000000000000"+nr)).Scan(&phc); err != nil {
					t.Fatal(err)
				}
				// The older server must read it as a wrong password, not as a broken row.
				ok, _, err := auth.VerifyPasswordWithPolicy(pw, phc, params)
				if want := nr == "01"; err != nil || ok != want {
					t.Errorf("%q signs in after the way back: %v (%v), want %v", pw, ok, err, want)
				}
			}
		})
	}
}
