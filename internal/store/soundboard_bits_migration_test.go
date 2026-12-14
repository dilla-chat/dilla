package store_test

import (
	"context"
	"os"
	"path/filepath"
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

// soundBits is api.PermManageSounds | api.PermUseSoundboard (bits 27 and 28), the value 00064 ORs in.
const soundBits uint64 = 402653184

// Migration 00064 gives every community's @everyone role (position 0) manage_sounds and use_soundboard,
// keeps their other bits, leaves every other role alone, and changes nothing when it runs again.
func TestSoundboardBitsMigration(t *testing.T) {
	ctx := context.Background()
	t.Run("sqlite", func(t *testing.T) {
		path := filepath.Join(t.TempDir(), "soundboard-bits.db")
		write, err := sqlite.OpenWrite(path)
		if err != nil {
			t.Fatal(err)
		}
		read, err := sqlite.OpenRead(path)
		if err != nil {
			t.Fatal(err)
		}
		p, err := goose.NewProvider(goose.DialectSQLite3, write, sqlitemigrations.FS)
		if err != nil {
			t.Fatal(err)
		}
		repo := sqlite.New(write, read)
		t.Cleanup(func() { repo.Close() })
		soundboardBitsMapping(ctx, t, p, repo)
	})
	t.Run("postgres", func(t *testing.T) {
		dsn := os.Getenv("DILLA_TEST_PG")
		if dsn == "" {
			t.Skip("DILLA_TEST_PG is not set")
		}
		db, err := postgres.Open(freshPostgresDSN(t, dsn), 4, time.Hour)
		if err != nil {
			t.Fatal(err)
		}
		p, err := goose.NewProvider(goose.DialectPostgres, db, pgmigrations.FS)
		if err != nil {
			t.Fatal(err)
		}
		repo := postgres.New(db)
		t.Cleanup(func() { repo.Close() })
		soundboardBitsMapping(ctx, t, p, repo)
	})
}

func soundboardBitsMapping(ctx context.Context, t *testing.T, p *goose.Provider, repo store.Repository) {
	t.Helper()
	if _, err := p.Up(ctx); err != nil {
		t.Fatalf("initial up: %v", err)
	}
	if _, err := p.DownTo(ctx, 63); err != nil {
		t.Fatalf("down to wire 8: %v", err)
	}
	role := func(cid id.ID, name string, position, allow uint64) id.ID {
		t.Helper()
		r := store.RoleRow{ID: id.New(), CommunityID: cid, Name: name, Position: position, Allow: allow, Created: 1}
		if err := repo.PutRole(ctx, r); err != nil {
			t.Fatalf("PutRole %s: %v", name, err)
		}
		return r.ID
	}
	const view, send, kick = uint64(1 << 0), uint64(1 << 1), uint64(1 << 12)
	first, second := seedCommunity(ctx, t, repo), seedCommunity(ctx, t, repo)
	everyone := role(first, "@everyone", 0, view|send)
	otherEveryone := role(second, "@everyone", 0, view|1<<27) // already holds manage_sounds
	mods := role(first, "mods", 1, view|kick)
	top := role(second, "top", 5, 0)
	want := map[id.ID]uint64{
		everyone:      view | send | soundBits,
		otherEveryone: view | soundBits,
		mods:          view | kick,
		top:           0,
	}
	for _, round := range []string{"first run", "second run"} {
		if round == "second run" {
			if _, err := p.DownTo(ctx, 63); err != nil {
				t.Fatalf("%s: down to wire 8: %v", round, err)
			}
		}
		if _, err := p.Up(ctx); err != nil {
			t.Fatalf("%s: apply 00064: %v", round, err)
		}
		for r, bits := range want {
			got, err := repo.GetRole(ctx, r)
			if err != nil {
				t.Fatalf("%s: GetRole: %v", round, err)
			}
			if got.Allow != bits {
				t.Fatalf("%s: role %q allow = %#x, want %#x", round, got.Name, got.Allow, bits)
			}
		}
	}
}
