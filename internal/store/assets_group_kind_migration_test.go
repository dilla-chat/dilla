package store_test

// Wire 8 (soundboard Task 6): migration 00066 lets mls_groups.kind admit 4, a community's assets
// group. On SQLite the table is rebuilt (a CHECK cannot be altered), and nine tables reference it
// with ON DELETE CASCADE under foreign_keys(ON): the rebuild must keep every child row exactly as
// it was, and leave the pragma on. The Down deletes the kind-4 groups (their rows cascade) and
// restores (0, 1, 2, 3).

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

func TestAssetsGroupKindMigration(t *testing.T) {
	type leg struct {
		name    string
		db      *sql.DB
		dialect goose.Dialect
		fs      fs.FS
	}
	sqliteDB := openSQLite(t)
	// The production write pool is one connection (sqlite.OpenWrite); the migration's PRAGMA holds
	// for that connection only, so the test runs it on one too.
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
			if _, err := p.UpTo(ctx, 65); err != nil {
				t.Fatalf("up to 00065: %v", err)
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			insertGroup := func(group []byte, kind int64) error {
				return exec(`INSERT INTO mls_groups (group_id, binding, kind, community_id, target_id, external_sender_key_id,
				      e2ee_version, media_version, policy_version, epoch, seq, created)
				      VALUES (?, ?, ?, ?, ?, ?, 1, 0, 1, 3, 9, 1)`, group, []byte{0x88}, kind, b(0x6a, 16), b(0x6a, 16), b(0x30, 16))
			}
			text := b(0x21, 16)
			if err := insertGroup(text, 0); err != nil {
				t.Fatalf("a kind-0 group before 00066: %v", err)
			}
			if insertGroup(b(0x22, 16), 4) == nil {
				t.Fatal("a kind-4 group was stored before 00066")
			}
			must(`INSERT INTO mls_app_messages (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created, expires, franking_key_id, class)
			      VALUES (?, 1, 3, ?, ?, ?, ?, 2, 5, 600, ?, 0)`, text, b(0x51, 16), []byte("ct"), b(0x41, 32), b(0x61, 32), b(0x71, 16))
			must(`INSERT INTO mls_handshakes (group_id, seq, epoch, kind, sender_leaf, sender_device, blob, created)
			      VALUES (?, 2, 3, 0, 0, ?, ?, 6)`, text, b(0x52, 16), []byte("commit"))
			must(`INSERT INTO mls_members (group_id, leaf_index, user_id, device_id, signature_key, added_epoch)
			      VALUES (?, 0, ?, ?, ?, 1)`, text, b(0x01, 16), b(0x02, 16), b(0x03, 32))
			must(`INSERT INTO pending_joins (group_id, device_id, queued) VALUES (?, ?, 7)`, text, b(0x04, 16))

			// Every child row of the kind-0 group, and the group row itself, as text.
			snapshot := func() string {
				t.Helper()
				var out strings.Builder
				for _, sel := range []string{
					`SELECT group_id, kind, community_id, target_id, epoch, seq, created FROM mls_groups ORDER BY group_id`,
					`SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created, expires, franking_key_id, class FROM mls_app_messages ORDER BY group_id, seq`,
					`SELECT group_id, seq, epoch, kind, sender_leaf, sender_device, blob, created FROM mls_handshakes ORDER BY group_id, seq`,
					`SELECT group_id, leaf_index, user_id, device_id, signature_key, added_epoch, removed_epoch FROM mls_members ORDER BY group_id, leaf_index`,
					`SELECT group_id, device_id, queued FROM pending_joins ORDER BY group_id, device_id`,
				} {
					// One closure per query, so its rows close before the next query takes a connection.
					n := func() int {
						rows, err := l.db.QueryContext(ctx, sel)
						if err != nil {
							t.Fatalf("%s: %v", sel, err)
						}
						defer rows.Close()
						cols, err := rows.Columns()
						if err != nil {
							t.Fatal(err)
						}
						n := 0
						for rows.Next() {
							vals := make([]any, len(cols))
							ptrs := make([]any, len(cols))
							for i := range vals {
								ptrs[i] = &vals[i]
							}
							if err := rows.Scan(ptrs...); err != nil {
								t.Fatal(err)
							}
							fmt.Fprintf(&out, "%v\n", vals)
							n++
						}
						if err := rows.Err(); err != nil {
							t.Fatal(err)
						}
						return n
					}()
					if n == 0 {
						t.Fatalf("%s: no row", sel)
					}
				}
				return out.String()
			}
			before := snapshot()

			if _, err := p.UpTo(ctx, 66); err != nil {
				t.Fatalf("up to 00066: %v", err)
			}
			if after := snapshot(); after != before {
				t.Fatalf("00066 changed the stored rows:\nbefore\n%s\nafter\n%s", before, after)
			}
			if l.dialect == goose.DialectSQLite3 {
				var on int
				if err := l.db.QueryRowContext(ctx, `PRAGMA foreign_keys`).Scan(&on); err != nil || on != 1 {
					t.Fatalf("PRAGMA foreign_keys after 00066 = %d (%v), want 1", on, err)
				}
				func() {
					rows, err := l.db.QueryContext(ctx, `PRAGMA foreign_key_check`)
					if err != nil {
						t.Fatal(err)
					}
					defer rows.Close()
					if rows.Next() {
						t.Fatal("foreign_key_check finds a violation after 00066")
					}
					if err := rows.Err(); err != nil {
						t.Fatalf("foreign_key_check after 00066: %v", err)
					}
				}()
				// The cascade still works: the rebuilt table is the one the children reference.
				var idx int
				if err := l.db.QueryRowContext(ctx, `SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name = 'mls_groups_by_target'`).Scan(&idx); err != nil || idx != 1 {
					t.Fatalf("mls_groups_by_target after 00066: %d (%v)", idx, err)
				}
			}
			assets := b(0x22, 16)
			if err := insertGroup(assets, 4); err != nil {
				t.Fatalf("a kind-4 group after 00066: %v", err)
			}
			if insertGroup(b(0x23, 16), 5) == nil {
				t.Fatal("kind 5 was stored after 00066")
			}
			must(`INSERT INTO mls_members (group_id, leaf_index, user_id, device_id, signature_key, added_epoch)
			      VALUES (?, 0, ?, ?, ?, 1)`, assets, b(0x01, 16), b(0x02, 16), b(0x03, 32))

			if _, err := p.DownTo(ctx, 65); err != nil {
				t.Fatalf("down to 00065: %v", err)
			}
			var n int
			if err := l.db.QueryRowContext(ctx, q(`SELECT count(*) FROM mls_members WHERE group_id = ?`), assets).Scan(&n); err != nil || n != 0 {
				t.Fatalf("the kind-4 group's members after the Down: %d (%v)", n, err)
			}
			if after := snapshot(); after != before {
				t.Fatalf("the Down changed the kind-0 group's rows:\nbefore\n%s\nafter\n%s", before, after)
			}
			if insertGroup(assets, 4) == nil {
				t.Fatal("a kind-4 group was stored after the Down")
			}
			if l.dialect == goose.DialectSQLite3 {
				var on int
				if err := l.db.QueryRowContext(ctx, `PRAGMA foreign_keys`).Scan(&on); err != nil || on != 1 {
					t.Fatalf("PRAGMA foreign_keys after the Down = %d (%v), want 1", on, err)
				}
			}
			if _, err := p.Up(ctx); err != nil {
				t.Fatalf("up again: %v", err)
			}
			if after := snapshot(); after != before {
				t.Fatalf("up, down, up changed the rows:\nbefore\n%s\nafter\n%s", before, after)
			}
			if err := insertGroup(assets, 4); err != nil {
				t.Fatalf("a kind-4 group after up, down, up: %v", err)
			}
			// The cascade survives the rebuild: deleting the kind-0 group takes its rows.
			must(`DELETE FROM mls_groups WHERE group_id = ?`, text)
			if err := l.db.QueryRowContext(ctx, q(`SELECT count(*) FROM mls_members WHERE group_id = ?`), text).Scan(&n); err != nil || n != 0 {
				t.Fatalf("mls_members after deleting its group: %d (%v)", n, err)
			}
		})
	}
}
