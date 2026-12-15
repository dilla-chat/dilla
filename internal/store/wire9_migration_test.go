package store_test

// Migration 00068 (wire 9): sessions admit wire 9. Up from 00067, down to 00067 (a wire-9 session
// becomes wire 8 and 9 is refused again), up again. Both engines; the Postgres leg needs
// DILLA_TEST_PG.

import (
	"bytes"
	"context"
	"database/sql"
	"io/fs"
	"os"
	"strconv"
	"strings"
	"testing"

	"github.com/pressly/goose/v3"

	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
	sqlitemigrations "github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

func TestWire9SessionMigration(t *testing.T) {
	type leg struct {
		name    string
		db      *sql.DB
		dialect goose.Dialect
		fs      fs.FS
	}
	legs := []leg{{name: "sqlite", db: openSQLite(t), dialect: goose.DialectSQLite3, fs: sqlitemigrations.FS}}
	if dsn := os.Getenv("DILLA_TEST_PG"); dsn != "" {
		db, err := sql.Open("pgx", freshPostgresDSN(t, dsn))
		if err != nil {
			t.Fatalf("open: %v", err)
		}
		t.Cleanup(func() { db.Close() })
		legs = append(legs, leg{name: "postgres", db: db, dialect: goose.DialectPostgres, fs: pgmigrations.FS})
	} else {
		t.Log("DILLA_TEST_PG is unset: the Postgres leg runs in CI's go-postgres jobs")
	}
	for _, l := range legs {
		t.Run(l.name, func(t *testing.T) {
			ctx := context.Background()
			q := func(s string) string {
				if l.dialect != goose.DialectPostgres {
					return s
				}
				var b strings.Builder
				n := 0
				for _, r := range s {
					if r == '?' {
						n++
						b.WriteString("$" + strconv.Itoa(n))
						continue
					}
					b.WriteRune(r)
				}
				return b.String()
			}
			exec := func(s string, args ...any) error {
				_, err := l.db.ExecContext(ctx, q(s), args...)
				return err
			}
			must := func(s string, args ...any) {
				t.Helper()
				if err := exec(s, args...); err != nil {
					t.Fatalf("%s: %v", s, err)
				}
			}
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.UpTo(ctx, 67); err != nil {
				t.Fatalf("up to 00067: %v", err)
			}
			user, device, token := bytes.Repeat([]byte{1}, 16), bytes.Repeat([]byte{2}, 16), bytes.Repeat([]byte{3}, 32)
			must(`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (?, 'u', 'u', 0, ?, ?, ?, 1)`,
				user, make([]byte, 32), make([]byte, 32), make([]byte, 64))
			must(`INSERT INTO devices (id, user_id, dsk_pub, tier, signer_tier, credential_blob, last_seen, created) VALUES (?, ?, ?, 1, 1, ?, 1, 1)`,
				device, user, make([]byte, 32), []byte{1})
			must(`INSERT INTO sessions (token_hash, device_id, user_id, scope, tier, created, expires, idle_expires) VALUES (?, ?, ?, 0, 1, 1, 9, 9)`,
				token, device, user)
			must(`UPDATE sessions SET wire_version = 8, e2ee_version = 1, media_version = 1 WHERE token_hash = ?`, token)
			setWire := func(v int64) error {
				return exec(`UPDATE sessions SET wire_version = ? WHERE token_hash = ?`, v, token)
			}
			wire := func() int64 {
				t.Helper()
				var w int64
				if err := l.db.QueryRowContext(ctx, q(`SELECT wire_version FROM sessions WHERE token_hash = ?`), token).Scan(&w); err != nil {
					t.Fatal(err)
				}
				return w
			}
			if setWire(9) == nil {
				t.Fatal("wire 9 was accepted before 00068")
			}

			up := func(when string) {
				t.Helper()
				if _, err := p.UpTo(ctx, 68); err != nil {
					t.Fatalf("%s: %v", when, err)
				}
				if got := wire(); got != 8 {
					t.Fatalf("%s: a wire-8 session reads wire %d", when, got)
				}
				if err := setWire(9); err != nil {
					t.Fatalf("%s: wire 9 refused: %v", when, err)
				}
				if setWire(10) == nil {
					t.Fatalf("%s: wire 10 was accepted", when)
				}
				// A fresh session records wire 9 at insert too.
				must(`INSERT INTO sessions (token_hash, device_id, user_id, scope, tier, created, expires, idle_expires, wire_version, e2ee_version, media_version)
				      VALUES (?, ?, ?, 0, 1, 1, 9, 9, 9, 1, 1)`, bytes.Repeat([]byte{4}, 32), device, user)
			}
			up("first up")
			if _, err := p.DownTo(ctx, 67); err != nil {
				t.Fatalf("down to 00067: %v", err)
			}
			if got := wire(); got != 8 {
				t.Fatalf("after the down a wire-9 session reads wire %d, want 8", got)
			}
			if setWire(9) == nil {
				t.Fatal("wire 9 was accepted after the down")
			}
			must(`DELETE FROM sessions WHERE token_hash = ?`, bytes.Repeat([]byte{4}, 32))
			must(`UPDATE sessions SET wire_version = 8 WHERE token_hash = ?`, token)
			up("second up")
		})
	}
}
