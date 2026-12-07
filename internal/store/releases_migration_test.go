package store_test

// Migration 00062 (the releases channel): community_releases and release_posts. Up from 00061, down
// to 00061 (both tables gone, nothing else touched), up again. Both engines; the Postgres leg needs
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

func TestReleasesMigrationUpAndDown(t *testing.T) {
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
			count := func(table string) int64 {
				t.Helper()
				var n int64
				if err := l.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM `+table).Scan(&n); err != nil {
					t.Fatal(err)
				}
				return n
			}
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.UpTo(ctx, 61); err != nil {
				t.Fatalf("up to 00061: %v", err)
			}
			if exec(`SELECT 1 FROM community_releases`) == nil || exec(`SELECT 1 FROM release_posts`) == nil {
				t.Fatal("the releases tables exist before 00062")
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			user, community, channel := b(1, 16), b(0x11, 16), b(0x21, 16)
			must(`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (?, 'u', 'u', 0, ?, ?, ?, 1)`,
				user, make([]byte, 32), make([]byte, 32), make([]byte, 64))
			must(`INSERT INTO communities (id, owner, name, policy_json, policy_version, created) VALUES (?, ?, 'c', ?, 1, 1)`,
				community, user, `{}`)

			up := func(when string) {
				t.Helper()
				if _, err := p.UpTo(ctx, 62); err != nil {
					t.Fatalf("%s: %v", when, err)
				}
				setting := `INSERT INTO community_releases (community_id, enabled, channel_id, enabled_at, updated_by, updated_at)
				            VALUES (?, ?, ?, 1, ?, 1)`
				must(setting, community, int64(1), channel, user)
				if exec(setting, community, int64(1), channel, user) == nil {
					t.Fatalf("%s: a second setting row for a community was stored", when)
				}
				must(`DELETE FROM community_releases`)
				if exec(setting, community, int64(2), channel, user) == nil {
					t.Fatalf("%s: enabled 2 was stored", when)
				}
				if exec(setting, b(0x12, 16), int64(0), nil, user) == nil {
					t.Fatalf("%s: a setting for no community was stored", when)
				}
				must(setting, community, int64(0), nil, user)
				post := `INSERT INTO release_posts (community_id, channel_id, tag, event, kind, created_at) VALUES (?, ?, ?, ?, ?, 1)`
				must(post, community, channel, "v1", int64(0), int64(0))
				if exec(post, community, channel, "v1", int64(0), int64(1)) == nil {
					t.Fatalf("%s: a second post for one key was stored", when)
				}
				must(post, community, channel, "v1", int64(1), int64(1))
				for name, args := range map[string][]any{
					"an empty tag": {community, channel, "", int64(0), int64(0)},
					"a long tag":   {community, channel, strings.Repeat("x", 65), int64(0), int64(0)},
					"event 2":      {community, channel, "v2", int64(2), int64(0)},
					"kind 2":       {community, channel, "v2", int64(0), int64(2)},
					"no community": {b(0x13, 16), channel, "v2", int64(0), int64(0)},
				} {
					if exec(post, args...) == nil {
						t.Fatalf("%s: %s was stored", when, name)
					}
				}
				if got := count("release_posts"); got != 2 {
					t.Fatalf("%s: %d posts, want 2", when, got)
				}
				// Both go with their community.
				must(`DELETE FROM communities WHERE id = ?`, community)
				if count("community_releases") != 0 || count("release_posts") != 0 {
					t.Fatalf("%s: rows survived their community's delete", when)
				}
				must(`INSERT INTO communities (id, owner, name, policy_json, policy_version, created) VALUES (?, ?, 'c', ?, 1, 1)`,
					community, user, `{}`)
			}
			up("up to 00062")

			if _, err := p.DownTo(ctx, 61); err != nil {
				t.Fatalf("down to 00061: %v", err)
			}
			if exec(`SELECT 1 FROM community_releases`) == nil || exec(`SELECT 1 FROM release_posts`) == nil {
				t.Fatal("the releases tables survived the rollback")
			}
			if got := count("communities"); got != 1 {
				t.Fatalf("the rollback touched communities: %d rows", got)
			}
			up("up to 00062 again")
		})
	}
}
