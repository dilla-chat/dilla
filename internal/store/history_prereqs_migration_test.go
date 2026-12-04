package store_test

// Part C wave 1: migration 00060 (history prerequisites). Its backups part admits kinds 2 to 7 with
// a version column; its Down deletes the rows of kinds 3 to 7, marks their blobs unreferenced and
// restores the old table, leaving kinds 0 to 2 as they were.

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

func TestHistoryPrereqsMigrationUpDownUp(t *testing.T) {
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
			// q rewrites ? placeholders as $n for Postgres.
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
			if _, err := p.UpTo(ctx, 59); err != nil {
				t.Fatalf("up to 00059: %v", err)
			}
			user, device, zero := bytes.Repeat([]byte{1}, 16), bytes.Repeat([]byte{2}, 16), make([]byte, 16)
			blobOf := func(b byte) []byte { return bytes.Repeat([]byte{b}, 32) }
			if err := exec(`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (?, 'u', 'u', 0, ?, ?, ?, 1)`,
				user, make([]byte, 32), make([]byte, 32), make([]byte, 64)); err != nil {
				t.Fatalf("user: %v", err)
			}
			if err := exec(`INSERT INTO devices (id, user_id, dsk_pub, tier, signer_tier, credential_blob, last_seen, created) VALUES (?, ?, ?, 1, 1, ?, 1, 1)`,
				device, user, make([]byte, 32), []byte{1}); err != nil {
				t.Fatalf("device: %v", err)
			}
			for b := byte(0xa0); b <= 0xa7; b++ {
				if err := exec(`INSERT INTO blobs (blob_id, size, storage_ref, created) VALUES (?, 10, 'fs:x', 1)`, blobOf(b)); err != nil {
					t.Fatalf("blob %x: %v", b, err)
				}
			}
			old := `INSERT INTO backups (user_id, kind, device_id, chunk_seq, blob_id, created) VALUES (?, ?, ?, ?, ?, 1)`
			for _, r := range []struct {
				kind   int
				device []byte
				seq    int
				blob   byte
			}{{0, zero, 0, 0xa0}, {1, zero, 0, 0xa1}, {2, device, 1, 0xa2}} {
				if err := exec(old, user, r.kind, r.device, r.seq, blobOf(r.blob)); err != nil {
					t.Fatalf("kind %d before 00060: %v", r.kind, err)
				}
			}
			if err := exec(old, user, 3, zero, 0, blobOf(0xa3)); err == nil {
				t.Fatal("kind 3 was stored before 00060")
			}

			if _, err := p.UpTo(ctx, 60); err != nil {
				t.Fatalf("up to 00060: %v", err)
			}
			var version int64
			if err := l.db.QueryRowContext(ctx, q(`SELECT version FROM backups WHERE user_id = ? AND kind = 2`), user).Scan(&version); err != nil || version != 0 {
				t.Fatalf("a chunk stored before 00060: version %d, %v; want 0", version, err)
			}
			withVersion := `INSERT INTO backups (user_id, kind, device_id, chunk_seq, blob_id, created, version) VALUES (?, ?, ?, 0, ?, 1, 4)`
			for kind := 3; kind <= 7; kind++ {
				if err := exec(withVersion, user, kind, zero, blobOf(byte(0xa0+kind))); err != nil {
					t.Fatalf("kind %d after 00060: %v", kind, err)
				}
			}
			if err := exec(withVersion, user, 8, zero, blobOf(0xa0)); err == nil {
				t.Fatal("kind 8 was stored after 00060")
			}
			if err := exec(withVersion, user, 4, device, blobOf(0xa0)); err == nil {
				t.Fatal("a kind 4 row naming a device was stored after 00060")
			}

			if _, err := p.DownTo(ctx, 59); err != nil {
				t.Fatalf("down to 00059: %v", err)
			}
			kinds := func(when string, want ...int) {
				t.Helper()
				rows, err := l.db.QueryContext(ctx, q(`SELECT kind, blob_id FROM backups WHERE user_id = ? ORDER BY kind`), user)
				if err != nil {
					t.Fatalf("%s: %v", when, err)
				}
				defer rows.Close()
				var got []int
				for rows.Next() {
					var kind int
					var blobID []byte
					if err := rows.Scan(&kind, &blobID); err != nil {
						t.Fatal(err)
					}
					if !bytes.Equal(blobID, blobOf(byte(0xa0+kind))) {
						t.Fatalf("%s: kind %d names blob %x", when, kind, blobID[:1])
					}
					got = append(got, kind)
				}
				if err := rows.Err(); err != nil {
					t.Fatal(err)
				}
				if len(got) != len(want) {
					t.Fatalf("%s: kinds %v, want %v", when, got, want)
				}
				for i := range want {
					if got[i] != want[i] {
						t.Fatalf("%s: kinds %v, want %v", when, got, want)
					}
				}
			}
			kinds("after the 00060 rollback", 0, 1, 2)
			for b := byte(0xa0); b <= 0xa7; b++ {
				var unref sql.NullInt64
				if err := l.db.QueryRowContext(ctx, q(`SELECT unref_since FROM blobs WHERE blob_id = ?`), blobOf(b)).Scan(&unref); err != nil {
					t.Fatalf("blob %x: %v", b, err)
				}
				if marked := unref.Valid; marked != (b >= 0xa3) {
					t.Fatalf("blob %x after the rollback: marked unreferenced %v, want %v", b, marked, b >= 0xa3)
				}
			}
			// The two are proved apart: a kind the old table admits fails only for the version column,
			// and kind 3 fails without it.
			if err := exec(withVersion, user, 2, device, blobOf(0xa2)); err == nil {
				t.Fatal("the rolled-back table took a version column")
			}
			if err := exec(old, user, 2, device, 0, blobOf(0xa2)); err != nil {
				t.Fatalf("the same chunk row without a version after the rollback: %v", err)
			}
			if err := exec(`DELETE FROM backups WHERE user_id = ? AND kind = 2 AND chunk_seq = 0`, user); err != nil {
				t.Fatal(err)
			}
			if err := exec(old, user, 3, zero, 0, blobOf(0xa3)); err == nil {
				t.Fatal("the rolled-back table took kind 3")
			}

			if _, err := p.UpTo(ctx, 60); err != nil {
				t.Fatalf("up to 00060 again: %v", err)
			}
			kinds("after 00060 again", 0, 1, 2)
			if err := exec(withVersion, user, 7, zero, blobOf(0xa7)); err != nil {
				t.Fatalf("kind 7 after 00060 again: %v", err)
			}
		})
	}
}
