package store_test

// Wire 8 (soundboard Task 7): migration 00067 lets mls_app_messages.class admit 3 (a sound play), 4 (a
// sound stop) and 5 (an asset message). On SQLite the table is rebuilt in goose's transaction (nothing
// references it); on Postgres the CHECK is swapped in place. The Down deletes the rows of class 3 to 5
// and restores (0, 1, 2).

import (
	"bytes"
	"context"
	"database/sql"
	"fmt"
	"io/fs"
	"os"
	"strconv"
	"strings"
	"testing"

	"github.com/pressly/goose/v3"

	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
	sqlitemigrations "github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

func TestSoundUploadClassesMigration(t *testing.T) {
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
			if _, err := p.UpTo(ctx, 66); err != nil {
				t.Fatalf("up to 00066: %v", err)
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			call := b(0x21, 16)
			if err := exec(`INSERT INTO mls_groups (group_id, binding, kind, community_id, target_id, external_sender_key_id,
			      e2ee_version, media_version, policy_version, epoch, seq, created)
			      VALUES (?, ?, 1, ?, ?, ?, 1, 0, 1, 3, 9, 1)`, call, []byte{0x88}, b(0x6a, 16), b(0x6b, 16), b(0x30, 16)); err != nil {
				t.Fatalf("a call group: %v", err)
			}
			// A class-3 to 5 row carries no franking commitment (protocol/02 § Upload class): NULL.
			insert := func(seq int, class int64) error {
				var commitment []byte
				if class <= 2 {
					commitment = b(0x41, 32)
				}
				return exec(`INSERT INTO mls_app_messages (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created, expires, franking_key_id, class)
				      VALUES (?, ?, 3, ?, ?, ?, ?, 2, 5, NULL, ?, ?)`, call, seq, b(0x51, 16), []byte("ct"), commitment, b(0x61, 32), b(0x71, 16), class)
			}
			for i, class := range []int64{0, 1, 2} {
				if err := insert(i+1, class); err != nil {
					t.Fatalf("class %d before 00067: %v", class, err)
				}
			}
			for _, class := range []int64{3, 4, 5} {
				if insert(10+int(class), class) == nil {
					t.Fatalf("class %d was stored before 00067", class)
				}
			}
			snapshot := func() string {
				t.Helper()
				rows, err := l.db.QueryContext(ctx, `SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created, expires, deleted_at, franking_key_id, class FROM mls_app_messages ORDER BY group_id, seq`)
				if err != nil {
					t.Fatal(err)
				}
				defer rows.Close()
				var out strings.Builder
				for rows.Next() {
					vals := make([]any, 13)
					ptrs := make([]any, 13)
					for i := range vals {
						ptrs[i] = &vals[i]
					}
					if err := rows.Scan(ptrs...); err != nil {
						t.Fatal(err)
					}
					fmt.Fprintf(&out, "%v\n", vals)
				}
				if err := rows.Err(); err != nil {
					t.Fatal(err)
				}
				return out.String()
			}
			before := snapshot()

			if _, err := p.UpTo(ctx, 67); err != nil {
				t.Fatalf("up to 00067: %v", err)
			}
			if after := snapshot(); after != before {
				t.Fatalf("00067 changed the stored rows:\nbefore\n%s\nafter\n%s", before, after)
			}
			for _, class := range []int64{3, 4, 5} {
				if err := insert(10+int(class), class); err != nil {
					t.Fatalf("class %d after 00067: %v", class, err)
				}
			}
			if insert(16, 6) == nil {
				t.Fatal("class 6 was stored after 00067")
			}
			if l.dialect == goose.DialectSQLite3 {
				var idx int
				if err := l.db.QueryRowContext(ctx, `SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'mls_app_messages_expiry'`).Scan(&idx); err != nil || idx != 1 {
					t.Fatalf("mls_app_messages_expiry after 00067: %d (%v)", idx, err)
				}
				var on int
				if err := l.db.QueryRowContext(ctx, `PRAGMA foreign_keys`).Scan(&on); err != nil || on != 1 {
					t.Fatalf("PRAGMA foreign_keys after 00067 = %d (%v), want 1", on, err)
				}
			}

			if _, err := p.DownTo(ctx, 66); err != nil {
				t.Fatalf("down to 00066: %v", err)
			}
			if after := snapshot(); after != before {
				t.Fatalf("the Down left other than the class 0 to 2 rows:\nbefore\n%s\nafter\n%s", before, after)
			}
			if insert(13, 3) == nil {
				t.Fatal("class 3 was stored after the Down")
			}
			if _, err := p.Up(ctx); err != nil {
				t.Fatalf("up again: %v", err)
			}
			if after := snapshot(); after != before {
				t.Fatalf("up, down, up changed the rows:\nbefore\n%s\nafter\n%s", before, after)
			}
			if err := insert(15, 5); err != nil {
				t.Fatalf("class 5 after up, down, up: %v", err)
			}
			// The cascade from the group still reaches the rebuilt table.
			if err := exec(`DELETE FROM mls_groups WHERE group_id = ?`, call); err != nil {
				t.Fatal(err)
			}
			var n int
			if err := l.db.QueryRowContext(ctx, q(`SELECT count(*) FROM mls_app_messages WHERE group_id = ?`), call).Scan(&n); err != nil || n != 0 {
				t.Fatalf("mls_app_messages after deleting its group: %d (%v)", n, err)
			}
		})
	}
}
