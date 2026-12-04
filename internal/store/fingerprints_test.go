package store_test

// Part C wave 1: message_fingerprints (053_history_prereqs.sql), each message's fingerprint row
// kept past the ciphertext until its channel is removed.

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"io/fs"
	"os"
	"strconv"
	"strings"
	"testing"

	"github.com/pressly/goose/v3"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
	sqlitemigrations "github.com/dilla-chat/dilla/internal/store/sqlite/migrations"
)

func fingerprintOf(group, channel id.ID, seq uint64, recvTS int64) store.FingerprintRow {
	return store.FingerprintRow{
		GroupID: group, Seq: seq, ChannelID: channel, Epoch: seq + 6, UploaderDevice: id.New(),
		CommitmentC: bytes.Repeat([]byte{byte(seq)}, 32), FrankingTag: bytes.Repeat([]byte{byte(seq) + 0x80}, 32),
		RecvTS: recvTS, FrankingKeyID: id.New(),
	}
}

func listFingerprints(ctx context.Context, t *testing.T, repo store.Repository, group id.ID) []store.FingerprintRow {
	t.Helper()
	rows, err := repo.ListFingerprints(ctx, group, 0, 0, 1000)
	if err != nil {
		t.Fatalf("ListFingerprints: %v", err)
	}
	return rows
}

// The rows round-trip with every value, and the list honours from_seq, since and the limit.
func TestFingerprintRowsRoundTrip(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			channel := seedChannel(ctx, t, repo)
			group, other := id.New(), id.New()
			var want []store.FingerprintRow
			for seq := uint64(1); seq <= 5; seq++ {
				f := fingerprintOf(group, channel, seq, 100+int64(seq))
				if err := repo.PutFingerprint(ctx, f); err != nil {
					t.Fatalf("PutFingerprint(%d): %v", seq, err)
				}
				want = append(want, f)
			}
			if err := repo.PutFingerprint(ctx, fingerprintOf(other, channel, 1, 1)); err != nil {
				t.Fatalf("PutFingerprint(other group): %v", err)
			}
			if err := repo.PutFingerprint(ctx, want[0]); !errors.Is(err, store.ErrConflict) {
				t.Fatalf("a second row for (group, seq) = %v, want ErrConflict", err)
			}
			got := listFingerprints(ctx, t, repo, group)
			if len(got) != len(want) {
				t.Fatalf("ListFingerprints = %d rows, want %d", len(got), len(want))
			}
			for i := range want {
				g, w := got[i], want[i]
				if g.GroupID != w.GroupID || g.Seq != w.Seq || g.ChannelID != w.ChannelID || g.Epoch != w.Epoch ||
					g.UploaderDevice != w.UploaderDevice || !bytes.Equal(g.CommitmentC, w.CommitmentC) ||
					!bytes.Equal(g.FrankingTag, w.FrankingTag) || g.RecvTS != w.RecvTS || g.FrankingKeyID != w.FrankingKeyID {
					t.Fatalf("row %d = %+v, want %+v", i, g, w)
				}
			}
			seqs := func(rows []store.FingerprintRow) []uint64 {
				out := make([]uint64, 0, len(rows))
				for _, r := range rows {
					out = append(out, r.Seq)
				}
				return out
			}
			for _, c := range []struct {
				from  uint64
				since int64
				limit int32
				want  []uint64
			}{
				{3, 0, 100, []uint64{3, 4, 5}},
				{0, 104, 100, []uint64{4, 5}},
				{2, 0, 2, []uint64{2, 3}},
				{6, 0, 100, []uint64{}},
			} {
				rows, err := repo.ListFingerprints(ctx, group, c.from, c.since, c.limit)
				if err != nil {
					t.Fatalf("ListFingerprints(%d, %d, %d): %v", c.from, c.since, c.limit, err)
				}
				if got := seqs(rows); len(got) != len(c.want) || (len(got) > 0 && !equalSeqs(got, c.want)) {
					t.Fatalf("ListFingerprints(%d, %d, %d) = %v, want %v", c.from, c.since, c.limit, got, c.want)
				}
			}
			// A channel that does not exist cannot hold a row.
			if err := repo.PutFingerprint(ctx, fingerprintOf(group, id.New(), 9, 1)); err == nil {
				t.Fatal("a fingerprint row naming no channel was stored")
			}
		})
	}
}

func equalSeqs(a, b []uint64) bool {
	if len(a) != len(b) {
		return false
	}
	for i := range a {
		if a[i] != b[i] {
			return false
		}
	}
	return true
}

// Neither a tombstone nor retention pruning touches a fingerprint row (the controller's call: a
// delete keeps the row).
func TestTombstoneAndPruneKeepTheFingerprint(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			channel := seedChannel(ctx, t, repo)
			g := seedGroup(ctx, t, repo, 1)
			for seq := uint64(1); seq <= 2; seq++ {
				putMessage(ctx, t, repo, g.GroupID, seq, 10, nil)
				if err := repo.PutFingerprint(ctx, fingerprintOf(g.GroupID, channel, seq, 10)); err != nil {
					t.Fatalf("PutFingerprint: %v", err)
				}
			}
			if err := repo.TombstoneAppMessage(ctx, g.GroupID, 1, 20); err != nil {
				t.Fatalf("TombstoneAppMessage: %v", err)
			}
			if n, err := repo.PruneAppMessages(ctx, g.GroupID, 2, 100, 100); err != nil || n != 2 {
				t.Fatalf("PruneAppMessages = %d, %v; want both rows", n, err)
			}
			if got := listFingerprints(ctx, t, repo, g.GroupID); len(got) != 2 {
				t.Fatalf("fingerprints after the tombstone and the prune = %d, want 2", len(got))
			}
		})
	}
}

// A channel's fingerprint rows go with it: its soft delete, its community's delete, and a hard
// delete (the cascade). Every other channel's rows stay.
func TestDeletingTheChannelDropsItsFingerprints(t *testing.T) {
	for engine, repo := range engines(t) {
		t.Run(engine, func(t *testing.T) {
			ctx := context.Background()
			cid := seedCommunity(ctx, t, repo)
			chans := map[string]store.ChannelRow{
				"a": channelIn(cid, 0, 0, 0, "a", 0),
				"b": channelIn(cid, 0, 0, 0, "b", 1),
				"c": channelIn(cid, 0, 0, 0, "c", 2),
			}
			other := channelIn(seedCommunity(ctx, t, repo), 0, 0, 0, "other", 0)
			chans["other"] = other
			chans["dm"] = dmChannel(3, 1)
			groups := map[string]id.ID{}
			for name, ch := range chans {
				if err := repo.CreateChannel(ctx, ch); err != nil {
					t.Fatalf("CreateChannel %s: %v", name, err)
				}
				groups[name] = id.New()
				for seq := uint64(1); seq <= 3; seq++ {
					if err := repo.PutFingerprint(ctx, fingerprintOf(groups[name], ch.ID, seq, 10)); err != nil {
						t.Fatalf("PutFingerprint %s: %v", name, err)
					}
				}
			}
			left := func(when string, want map[string]int) {
				t.Helper()
				for name, n := range want {
					if got := len(listFingerprints(ctx, t, repo, groups[name])); got != n {
						t.Fatalf("%s: channel %s has %d fingerprint rows, want %d", when, name, got, n)
					}
				}
			}
			left("before any delete", map[string]int{"a": 3, "b": 3, "c": 3, "other": 3, "dm": 3})

			if err := repo.DeleteChannel(ctx, chans["a"].ID, 50); err != nil {
				t.Fatalf("DeleteChannel: %v", err)
			}
			left("after the channel delete", map[string]int{"a": 0, "b": 3, "c": 3, "other": 3, "dm": 3})
			if err := repo.DeleteChannel(ctx, chans["a"].ID, 51); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("a second DeleteChannel = %v, want ErrNotFound", err)
			}

			// In a transaction that rolls back, the rows come back with the channel.
			rollback := errors.New("rollback")
			if err := repo.Tx(ctx, func(tx store.Repository) error {
				if err := tx.DeleteChannel(ctx, chans["b"].ID, 52); err != nil {
					return err
				}
				return rollback
			}); !errors.Is(err, rollback) {
				t.Fatalf("Tx = %v, want the rollback", err)
			}
			left("after a rolled-back delete", map[string]int{"b": 3})

			if n, err := repo.DeleteChannelsOfCommunity(ctx, cid, 60); err != nil || n != 2 {
				t.Fatalf("DeleteChannelsOfCommunity = %d, %v; want the two live channels", n, err)
			}
			left("after the community delete", map[string]int{"a": 0, "b": 0, "c": 0, "other": 3, "dm": 3})

			if err := repo.DeleteChannelFingerprints(ctx, chans["dm"].ID); err != nil {
				t.Fatalf("DeleteChannelFingerprints: %v", err)
			}
			left("after DeleteChannelFingerprints", map[string]int{"other": 3, "dm": 0})

			// A hard delete cascades.
			hard := `DELETE FROM channels WHERE id = ?`
			if engine == "postgres" {
				hard = `DELETE FROM channels WHERE id = $1`
			}
			rawMu.Lock()
			db := rawWriteDBs[repo]
			rawMu.Unlock()
			if _, err := db.ExecContext(ctx, hard, other.ID[:]); err != nil {
				t.Fatalf("hard delete: %v", err)
			}
			left("after the hard delete", map[string]int{"other": 0})
		})
	}
}

// The migration backfills message_fingerprints from the stored messages that have a commitment, in a
// text group whose channel is live; it skips a row without commitment_c, a call group, a
// soft-deleted channel and a group with no channel. A rerun of the backfill adds nothing, the Down
// drops the table and a second Up backfills again.
func TestTheMigrationBackfillsFingerprints(t *testing.T) {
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
			exec := func(s string, args ...any) {
				t.Helper()
				if _, err := l.db.ExecContext(ctx, q(s), args...); err != nil {
					t.Fatalf("%s: %v", s, err)
				}
			}
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.UpTo(ctx, 59); err != nil {
				t.Fatalf("up to 00059: %v", err)
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			live, deleted, absent := b(0x11, 16), b(0x12, 16), b(0x13, 16)
			exec(`INSERT INTO channels (id, kind, mode, visibility, name, created) VALUES (?, 3, 0, 0, '', 1)`, live)
			exec(`INSERT INTO channels (id, kind, mode, visibility, name, created, deleted_at) VALUES (?, 3, 0, 0, '', 1, 2)`, deleted)
			text, call, gone, orphan := b(0x21, 16), b(0x22, 16), b(0x23, 16), b(0x24, 16)
			for _, g := range []struct {
				id, target []byte
				kind       int
			}{{text, live, 0}, {call, live, 1}, {gone, deleted, 0}, {orphan, absent, 0}} {
				exec(`INSERT INTO mls_groups (group_id, binding, kind, target_id, external_sender_key_id, e2ee_version, media_version, policy_version, created)
				      VALUES (?, ?, ?, ?, ?, 1, 1, 1, 1)`, g.id, []byte{0x80}, g.kind, g.target, b(0x30, 16))
			}
			msg := `INSERT INTO mls_app_messages (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created, deleted_at, franking_key_id)
			        VALUES (?, ?, ?, ?, ?, ?, ?, 2, ?, ?, ?)`
			for _, r := range []struct {
				group   []byte
				seq     int64
				c       []byte
				deleted any
			}{
				{text, 1, b(0x41, 32), nil},
				{text, 2, nil, nil},              // no commitment: skipped
				{text, 3, b(0x43, 32), int64(9)}, // tombstoned: kept
				{call, 1, b(0x44, 32), nil},
				{gone, 1, b(0x45, 32), nil},
				{orphan, 1, b(0x46, 32), nil},
			} {
				var blob []byte
				if r.deleted == nil {
					blob = []byte("ct")
				}
				exec(msg, r.group, r.seq, r.seq+6, b(byte(0x50+r.seq), 16), blob, r.c, b(byte(0x60+r.seq), 32),
					100+r.seq, r.deleted, b(byte(0x70+r.seq), 16))
			}

			check := func(when string) {
				t.Helper()
				rows, err := l.db.QueryContext(ctx, `SELECT group_id, seq, channel_id, epoch, uploader_device, commitment_c,
				    franking_tag, recv_ts, franking_key_id FROM message_fingerprints ORDER BY group_id, seq`)
				if err != nil {
					t.Fatalf("%s: %v", when, err)
				}
				defer rows.Close()
				var got []int64
				for rows.Next() {
					var group, channel, uploader, c, tag, key []byte
					var seq, epoch, recv int64
					if err := rows.Scan(&group, &seq, &channel, &epoch, &uploader, &c, &tag, &recv, &key); err != nil {
						t.Fatal(err)
					}
					if !bytes.Equal(group, text) || !bytes.Equal(channel, live) || epoch != seq+6 ||
						!bytes.Equal(uploader, b(byte(0x50+seq), 16)) || !bytes.Equal(c, b(byte(0x40+seq), 32)) ||
						!bytes.Equal(tag, b(byte(0x60+seq), 32)) || recv != 100+seq || !bytes.Equal(key, b(byte(0x70+seq), 16)) {
						t.Fatalf("%s: row seq %d = group %x channel %x epoch %d uploader %x C %x T %x recv %d key %x",
							when, seq, group, channel, epoch, uploader, c, tag, recv, key)
					}
					got = append(got, seq)
				}
				if err := rows.Err(); err != nil {
					t.Fatal(err)
				}
				if len(got) != 2 || got[0] != 1 || got[1] != 3 {
					t.Fatalf("%s: backfilled seqs %v, want [1 3] of the live text channel", when, got)
				}
			}
			if _, err := p.UpTo(ctx, 60); err != nil {
				t.Fatalf("up to 00060: %v", err)
			}
			check("after 00060")

			// The backfill is idempotent: the migration's own statement, run again, adds nothing.
			body, err := fs.ReadFile(l.fs, "00060_history_prereqs.sql")
			if err != nil {
				t.Fatal(err)
			}
			start := strings.Index(string(body), "INSERT INTO message_fingerprints")
			if start < 0 {
				t.Fatal("the migration has no backfill statement")
			}
			end := strings.Index(string(body)[start:], ";")
			if end < 0 {
				t.Fatal("the backfill statement has no end")
			}
			if _, err := l.db.ExecContext(ctx, string(body)[start:start+end]); err != nil {
				t.Fatalf("the backfill again: %v", err)
			}
			check("after the backfill ran twice")

			if _, err := p.DownTo(ctx, 59); err != nil {
				t.Fatalf("down to 00059: %v", err)
			}
			if _, err := l.db.ExecContext(ctx, `SELECT 1 FROM message_fingerprints`); err == nil {
				t.Fatal("message_fingerprints survived the 00060 rollback")
			}
			if _, err := p.UpTo(ctx, 60); err != nil {
				t.Fatalf("up to 00060 again: %v", err)
			}
			check("after 00060 again")
		})
	}
}
