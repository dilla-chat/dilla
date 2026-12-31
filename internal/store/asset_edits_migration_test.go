package store_test

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/pressly/goose/v3"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/postgres"
	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
	"github.com/dilla-chat/dilla/internal/store/sqlite"
	sqlitemigrations "github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

// numbered turns a statement's ? placeholders into Postgres's $1, $2, …
func numbered(q string) string {
	var b strings.Builder
	n := 0
	for _, r := range q {
		if r == '?' {
			n++
			b.WriteString("$" + strconv.Itoa(n))
			continue
		}
		b.WriteRune(r)
	}
	return b.String()
}

// Migration 00072 runs on a 00071 database that holds references: they stay, each takes one edit, an edit goes
// with its reference, and the Down drops the edits alone. Raw SQL only: the repository speaks the newest schema.
func TestAssetEditMigration(t *testing.T) {
	type leg struct {
		db      *sql.DB
		dialect goose.Dialect
		fs      fs.FS
		q       func(string) string
	}
	sqliteDB := openSQLite(t)
	sqliteDB.SetMaxOpenConns(1)
	legs := map[string]leg{"sqlite": {sqliteDB, goose.DialectSQLite3, sqlitemigrations.FS, func(q string) string { return q }}}
	if dsn := os.Getenv("DILLA_TEST_PG"); dsn != "" {
		db, err := sql.Open("pgx", freshPostgresDSN(t, dsn))
		if err != nil {
			t.Fatalf("open: %v", err)
		}
		t.Cleanup(func() { _ = db.Close() })
		legs["postgres"] = leg{db, goose.DialectPostgres, pgmigrations.FS, numbered}
	} else {
		t.Log("DILLA_TEST_PG is unset: the Postgres leg runs in CI's go-postgres jobs")
	}
	for name, l := range legs {
		t.Run(name, func(t *testing.T) {
			ctx := context.Background()
			exec := func(q string, args ...any) error {
				_, err := l.db.ExecContext(ctx, l.q(q), args...)
				return err
			}
			must := func(q string, args ...any) {
				t.Helper()
				if err := exec(q, args...); err != nil {
					t.Fatalf("%s: %v", q, err)
				}
			}
			count := func(table string) (n int) {
				t.Helper()
				if err := l.db.QueryRowContext(ctx, "SELECT count(*) FROM "+table).Scan(&n); err != nil {
					t.Fatal(err)
				}
				return n
			}
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.UpTo(ctx, 71); err != nil {
				t.Fatalf("up to 00071: %v", err)
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			user, community := b(0x01, 16), b(0x02, 16)
			must(`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (?, 'u', 'u', 0, ?, ?, ?, 1)`,
				user, b(0, 32), b(0, 32), b(0, 64))
			must(`INSERT INTO communities (id, owner, name, policy_json, policy_version, created) VALUES (?, ?, 'c', ?, 1, 1)`, community, user, `{}`)
			for _, sum := range [][]byte{b(0xa1, 32), b(0xa2, 32)} {
				must(`INSERT INTO blobs (blob_id, size, storage_ref, created) VALUES (?, 7, 'fs:x', 1)`, sum)
				must(`INSERT INTO community_blob_refs (blob_id, community_id, kind, uploader_user, uploader_device, size, created_at, confirmed_at)
				      VALUES (?, ?, 0, ?, ?, 7, 5, 6)`, sum, community, user, b(0x03, 16))
			}
			if _, err := p.UpTo(ctx, 72); err != nil {
				t.Fatalf("up to 00072: %v", err)
			}
			if n := count("community_blob_refs"); n != 2 {
				t.Fatalf("00072 kept %d references, want 2", n)
			}
			edit := func(sum []byte, rev int, sealed []byte) error {
				return exec(`INSERT INTO community_asset_edits (community_id, blob_id, rev, editor_user, editor_device, edited_at, sealed)
				      VALUES (?, ?, ?, ?, ?, 9, ?)`, community, sum, rev, b(0x04, 16), b(0x05, 16), sealed)
			}
			for what, bad := range map[string]error{
				"rev 0":             edit(b(0xa1, 32), 0, []byte{1}),
				"no bytes":          edit(b(0xa1, 32), 1, []byte{}),
				"513 bytes":         edit(b(0xa1, 32), 1, b(7, 513)),
				"without its sound": edit(b(0xa9, 32), 1, []byte{1}),
			} {
				if bad == nil {
					t.Errorf("an edit with %s was stored", what)
				}
			}
			for _, sum := range [][]byte{b(0xa1, 32), b(0xa2, 32)} {
				if err := edit(sum, 1, b(7, 512)); err != nil {
					t.Fatalf("an edit after 00072: %v", err)
				}
			}
			if edit(b(0xa1, 32), 2, []byte{1}) == nil {
				t.Fatal("a second row for one sound was stored")
			}
			must(`DELETE FROM community_blob_refs WHERE blob_id = ?`, b(0xa1, 32))
			if n := count("community_asset_edits"); n != 1 {
				t.Fatalf("%d edits after one reference went, want 1", n)
			}
			if _, err := p.DownTo(ctx, 71); err != nil {
				t.Fatalf("down to 00071: %v", err)
			}
			if n := count("community_blob_refs"); n != 1 {
				t.Fatalf("the Down left %d references, want 1", n)
			}
			if _, err := p.UpTo(ctx, 72); err != nil {
				t.Fatalf("up again: %v", err)
			}
			if n := count("community_asset_edits"); n != 0 {
				t.Fatalf("%d edits after down and up, want none", n)
			}
		})
	}
}

// A backup keeps the edits: SQLite's is VACUUM INTO, Postgres's is the logical dump and its load.
func TestAssetEditsSurviveADumpAndRestore(t *testing.T) {
	seed := func(ctx context.Context, t *testing.T, repo store.Repository) store.AssetEdit {
		cid := seedCommunity(ctx, t, repo)
		ada := seedUser(ctx, t, repo).ID
		sum := [32]byte(digest(0x73))
		seedSoundRef(ctx, t, repo, cid, ada, sum, 0)
		edit := store.AssetEdit{Community: cid, Blob: sum, Rev: 2, EditorUser: ada, EditorDevice: id.New(), EditedAt: 1_790_000_000_123,
			Sealed: bytes.Repeat([]byte{0xe7}, 512)}
		for base := range uint64(2) {
			if _, err := repo.PutAssetEdit(ctx, edit, base); err != nil {
				t.Fatalf("PutAssetEdit: %v", err)
			}
		}
		return edit
	}
	check := func(ctx context.Context, t *testing.T, repo store.Repository, want store.AssetEdit) {
		rows, err := repo.ListAssetEdits(ctx, want.Community, 0)
		if err != nil || len(rows) != 1 || !sameEdit(rows[0], want) {
			t.Fatalf("restored edits = %+v, %v; want %+v", rows, err, want)
		}
		if _, err := repo.PutAssetEdit(ctx, want, 1); !errors.Is(err, store.ErrConflict) {
			t.Fatalf("an edit on an old rev after the restore = %v, want ErrConflict", err)
		}
	}
	t.Run("sqlite", func(t *testing.T) {
		ctx := context.Background()
		dir := t.TempDir()
		open := func(path string) (*sql.DB, store.Repository) {
			w, err := sqlite.OpenWrite(path)
			if err != nil {
				t.Fatal(err)
			}
			r, err := sqlite.OpenRead(path)
			if err != nil {
				t.Fatal(err)
			}
			repo := sqlite.New(w, r)
			t.Cleanup(func() { _ = repo.Close() })
			return w, repo
		}
		w, src := open(filepath.Join(dir, "source.db"))
		p, err := goose.NewProvider(goose.DialectSQLite3, w, sqlitemigrations.FS)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := p.Up(ctx); err != nil {
			t.Fatal(err)
		}
		want := seed(ctx, t, src)
		copied := filepath.Join(dir, "copy.db")
		if err := store.VacuumInto(ctx, w, copied); err != nil {
			t.Fatalf("VacuumInto: %v", err)
		}
		_, dst := open(copied)
		check(ctx, t, dst, want)
	})
	t.Run("postgres", func(t *testing.T) {
		dsn := os.Getenv("DILLA_TEST_PG")
		if dsn == "" {
			t.Skip("DILLA_TEST_PG is unset: Postgres tests run in CI's service container")
		}
		ctx := context.Background()
		open := func() (string, *sql.DB, store.Repository) {
			d := freshPostgresDSN(t, dsn)
			db, err := postgres.Open(d, 4, time.Hour)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = db.Close() })
			p, err := goose.NewProvider(goose.DialectPostgres, db, pgmigrations.FS)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.Up(ctx); err != nil {
				t.Fatal(err)
			}
			return d, db, postgres.New(db)
		}
		srcDSN, _, src := open()
		want := seed(ctx, t, src)
		var dump bytes.Buffer
		if err := store.DumpPostgres(ctx, srcDSN, &dump); err != nil {
			t.Fatalf("DumpPostgres: %v", err)
		}
		_, dstDB, dst := open()
		if err := store.LoadPostgres(ctx, dstDB, &dump, nil); err != nil {
			t.Fatalf("LoadPostgres: %v", err)
		}
		check(ctx, t, dst, want)
	})
}
