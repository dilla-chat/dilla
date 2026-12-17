package store_test

// Wire 10 (share quality badge Task 1b): migration 00071 lets mls_app_messages.class admit 6 (a call
// state). On SQLite the table is rebuilt in goose's transaction; on Postgres the CHECK is swapped in
// place. The Down deletes the rows of class 6 and restores (0 to 5).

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

func TestCallStateClassMigration(t *testing.T) {
	type leg struct {
		name    string
		db      *sql.DB
		dialect goose.Dialect
		fs      fs.FS
	}
	sqliteDB := openSQLite(t)
	sqliteDB.SetMaxOpenConns(1)
	legs := []leg{{name: "sqlite", db: sqliteDB, dialect: goose.DialectSQLite3, fs: sqlitemigrations.FS}}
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
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.UpTo(ctx, 70); err != nil {
				t.Fatalf("up to 00070: %v", err)
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			call := b(0x21, 16)
			if err := exec(`INSERT INTO mls_groups (group_id, binding, kind, community_id, target_id, external_sender_key_id,
			      e2ee_version, media_version, policy_version, epoch, seq, created)
			      VALUES (?, ?, 1, ?, ?, ?, 1, 0, 1, 3, 9, 1)`, call, []byte{0x88}, b(0x6a, 16), b(0x6b, 16), b(0x30, 16)); err != nil {
				t.Fatalf("a call group: %v", err)
			}
			// A class-3 to 6 row carries no franking commitment (protocol/02 § Upload class): NULL.
			insert := func(seq int, class int64) error {
				var commitment []byte
				if class <= 2 {
					commitment = b(0x41, 32)
				}
				return exec(`INSERT INTO mls_app_messages (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created, expires, franking_key_id, class)
				      VALUES (?, ?, 3, ?, ?, ?, ?, 2, 5, NULL, ?, ?)`, call, seq, b(0x51, 16), []byte("ct"), commitment, b(0x61, 32), b(0x71, 16), class)
			}
			for i, class := range []int64{0, 1, 3, 4, 5} {
				if err := insert(i+1, class); err != nil {
					t.Fatalf("class %d before 00071: %v", class, err)
				}
			}
			if insert(10, 6) == nil {
				t.Fatal("class 6 was stored before 00071")
			}
			count := func() (n int) {
				t.Helper()
				if err := l.db.QueryRowContext(ctx, q(`SELECT count(*) FROM mls_app_messages WHERE group_id = ?`), call).Scan(&n); err != nil {
					t.Fatal(err)
				}
				return n
			}
			if _, err := p.UpTo(ctx, 71); err != nil {
				t.Fatalf("up to 00071: %v", err)
			}
			if got := count(); got != 5 {
				t.Fatalf("00071 kept %d rows, want 5", got)
			}
			if err := insert(11, 6); err != nil {
				t.Fatalf("class 6 after 00071: %v", err)
			}
			if insert(12, 7) == nil {
				t.Fatal("class 7 was stored after 00071")
			}
			if _, err := p.DownTo(ctx, 70); err != nil {
				t.Fatalf("down to 00070: %v", err)
			}
			if got := count(); got != 5 {
				t.Fatalf("the Down left %d rows, want the 5 below class 6", got)
			}
			if insert(13, 6) == nil {
				t.Fatal("class 6 was stored after the Down")
			}
			if _, err := p.Up(ctx); err != nil {
				t.Fatalf("up again: %v", err)
			}
			if err := insert(14, 6); err != nil {
				t.Fatalf("class 6 after up, down, up: %v", err)
			}
			// The cascade from the group still reaches the rebuilt table.
			if err := exec(`DELETE FROM mls_groups WHERE group_id = ?`, call); err != nil {
				t.Fatal(err)
			}
			if got := count(); got != 0 {
				t.Fatalf("mls_app_messages after deleting its group: %d", got)
			}
		})
	}
}
