package store_test

import (
	"context"
	"database/sql"
	"errors"
	"io/fs"
	"os"
	"testing"

	"github.com/pressly/goose/v3"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
	sqlitemigrations "github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

// A server mute and deafen is one row per (community, user): an upsert sets both flags, the listing
// is by user id, and both flags false deletes the row.
func TestVoiceModerationRoundTrip(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			cid := seedCommunity(ctx, t, repo)
			a, b, mod := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
			if _, err := repo.GetVoiceModeration(ctx, cid, a); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("no row = %v, want ErrNotFound", err)
			}
			rowA := store.VoiceModerationRow{CommunityID: cid, UserID: a, ByUser: mod, Muted: true, Updated: 10}
			if err := repo.PutVoiceModeration(ctx, rowA); err != nil {
				t.Fatal(err)
			}
			if got, err := repo.GetVoiceModeration(ctx, cid, a); err != nil || got != rowA {
				t.Fatalf("get = %+v, %v; want %+v", got, err, rowA)
			}
			rowA.Deafened, rowA.Updated = true, 11
			if err := repo.PutVoiceModeration(ctx, rowA); err != nil {
				t.Fatal(err)
			}
			rowB := store.VoiceModerationRow{CommunityID: cid, UserID: b, ByUser: mod, Deafened: true, Updated: 12}
			if err := repo.PutVoiceModeration(ctx, rowB); err != nil {
				t.Fatal(err)
			}
			want := []store.VoiceModerationRow{rowA, rowB}
			if string(b[:]) < string(a[:]) {
				want = []store.VoiceModerationRow{rowB, rowA}
			}
			got, err := repo.ListVoiceModeration(ctx, cid)
			if err != nil || len(got) != 2 || got[0] != want[0] || got[1] != want[1] {
				t.Fatalf("list = %+v, %v; want %+v by user id", got, err, want)
			}
			if err := repo.PutVoiceModeration(ctx, store.VoiceModerationRow{CommunityID: cid, UserID: a, ByUser: mod, Updated: 13}); err != nil {
				t.Fatal(err)
			}
			if _, err := repo.GetVoiceModeration(ctx, cid, a); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("[0,0] left a row: %v", err)
			}
			if got, err := repo.ListVoiceModeration(ctx, cid); err != nil || len(got) != 1 || got[0] != rowB {
				t.Fatalf("list after [0,0] = %+v, %v", got, err)
			}
		})
	}
}

// The feed pages by Seq after a cursor and from a time, per community, and an append deletes the
// community's events older than 30 days before it, and nobody else's.
func TestVoiceModerationEventsPageBySeqAndExpireAfter30Days(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			cid, other := seedCommunity(ctx, t, repo), seedCommunity(ctx, t, repo)
			actor, target := seedUser(ctx, t, repo).ID, seedUser(ctx, t, repo).ID
			to := id.New()
			put := func(community id.ID, action uint8, at int64, toChannel *id.ID) store.VoiceModerationEventRow {
				t.Helper()
				r := store.VoiceModerationEventRow{EventID: id.New(), CommunityID: community, Actor: actor, Target: target,
					ChannelID: id.ID{}, ToChannelID: toChannel, Action: action, At: at}
				seq, err := repo.PutVoiceModerationEvent(ctx, r)
				if err != nil {
					t.Fatal(err)
				}
				r.Seq = seq
				return r
			}
			const day = 86400
			e1 := put(cid, 1, 1000, nil)
			o1 := put(other, 3, 1000, nil)
			e2 := put(cid, 5, 2000, &to)
			e3 := put(cid, 2, 3000, nil)
			if e1.Seq >= e2.Seq || e2.Seq >= e3.Seq {
				t.Fatalf("seqs %d %d %d do not grow", e1.Seq, e2.Seq, e3.Seq)
			}
			page, err := repo.ListVoiceModerationEvents(ctx, cid, 0, 0, 2)
			if err != nil || len(page) != 2 || page[0] != e1 || page[1].Seq != e2.Seq || page[1].ToChannelID == nil ||
				*page[1].ToChannelID != to || page[1].Action != 5 {
				t.Fatalf("first page = %+v, %v; want e1, e2", page, err)
			}
			page, err = repo.ListVoiceModerationEvents(ctx, cid, e2.Seq, 0, 2)
			if err != nil || len(page) != 1 || page[0] != e3 {
				t.Fatalf("after e2 = %+v, %v; want e3", page, err)
			}
			page, err = repo.ListVoiceModerationEvents(ctx, cid, 0, 2000, 10)
			if err != nil || len(page) != 2 || page[0].Seq != e2.Seq || page[1] != e3 {
				t.Fatalf("since 2000 = %+v, %v; want e2, e3", page, err)
			}
			// 30 days after e2: e1 is older than 30 days and goes; e2 is exactly 30 days old and stays.
			e4 := put(cid, 4, 2000+30*day, nil)
			page, err = repo.ListVoiceModerationEvents(ctx, cid, 0, 0, 10)
			if err != nil || len(page) != 3 || page[0].Seq != e2.Seq || page[1] != e3 || page[2] != e4 {
				t.Fatalf("after expiry = %+v, %v; want e2, e3, e4", page, err)
			}
			if page, err := repo.ListVoiceModerationEvents(ctx, other, 0, 0, 10); err != nil || len(page) != 1 || page[0] != o1 {
				t.Fatalf("the other community's feed = %+v, %v; its old event must stay", page, err)
			}
		})
	}
}

// Migration 00059 adds voice_moderation and voice_moderation_events; its Down removes them, and Up
// runs again on the rolled-back schema.
func TestVoiceModerationMigrationUpAndDown(t *testing.T) {
	tables := []string{"voice_moderation", "voice_moderation_events"}
	type leg struct {
		name    string
		db      *sql.DB
		dialect goose.Dialect
		fs      fs.FS
		exists  string
	}
	legs := []leg{{name: "sqlite", db: openSQLite(t), dialect: goose.DialectSQLite3, fs: sqlitemigrations.FS,
		exists: `SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = ?`}}
	if dsn := os.Getenv("DILLA_TEST_PG"); dsn != "" {
		db, err := sql.Open("pgx", freshPostgresDSN(t, dsn))
		if err != nil {
			t.Fatalf("open: %v", err)
		}
		t.Cleanup(func() { db.Close() })
		legs = append(legs, leg{name: "postgres", db: db, dialect: goose.DialectPostgres, fs: pgmigrations.FS,
			exists: `SELECT count(*) FROM information_schema.tables WHERE table_schema = current_schema() AND table_name = $1`})
	} else {
		t.Log("DILLA_TEST_PG is unset: the Postgres leg runs in CI's go-postgres jobs")
	}
	for _, l := range legs {
		t.Run(l.name, func(t *testing.T) {
			ctx := context.Background()
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			present := func(want int, when string) {
				t.Helper()
				for _, table := range tables {
					var n int
					if err := l.db.QueryRowContext(ctx, l.exists, table).Scan(&n); err != nil {
						t.Fatalf("%s: %v", table, err)
					}
					if n != want {
						t.Fatalf("%s: %d tables named so %s, want %d", table, n, when, want)
					}
				}
			}
			if _, err := p.UpTo(ctx, 58); err != nil {
				t.Fatalf("up to 00058: %v", err)
			}
			present(0, "before 00059")
			if _, err := p.UpTo(ctx, 59); err != nil {
				t.Fatalf("up to 00059: %v", err)
			}
			present(1, "after 00059")
			if _, err := p.DownTo(ctx, 58); err != nil {
				t.Fatalf("down to 00058: %v", err)
			}
			present(0, "after the 00059 rollback")
			if _, err := p.UpTo(ctx, 59); err != nil {
				t.Fatalf("up to 00059 again: %v", err)
			}
			present(1, "after 00059 again")
		})
	}
}
