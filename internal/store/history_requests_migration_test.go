package store_test

// Part C wave 4 (Task 19): migration 00061 (history requests), its policy, class and wire parts.
// channel_history_policy holds a channel's depth (0 off, 7, 30, -1 all) and goes with its channel;
// mls_app_messages.class admits 2 (a history envelope) with every stored row kept as it was; sessions
// admit wire 7. The Down deletes the class-2 rows first, maps wire 7 back to 6 and drops the table,
// so a 00060 binary finds only what it knows.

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

func TestHistoryRequestsMigrationUpDownUp(t *testing.T) {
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
			if _, err := p.UpTo(ctx, 60); err != nil {
				t.Fatalf("up to 00060: %v", err)
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			user, device, token := b(1, 16), b(2, 16), b(3, 32)
			must(`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (?, 'u', 'u', 0, ?, ?, ?, 1)`,
				user, make([]byte, 32), make([]byte, 32), make([]byte, 64))
			must(`INSERT INTO devices (id, user_id, dsk_pub, tier, signer_tier, credential_blob, last_seen, created) VALUES (?, ?, ?, 1, 1, ?, 1, 1)`,
				device, user, make([]byte, 32), []byte{1})
			must(`INSERT INTO sessions (token_hash, device_id, user_id, scope, tier, created, expires, idle_expires) VALUES (?, ?, ?, 0, 1, 1, 9, 9)`,
				token, device, user)
			must(`UPDATE sessions SET wire_version = 6, e2ee_version = 1, media_version = 1 WHERE token_hash = ?`, token)
			channel, other := b(0x11, 16), b(0x12, 16)
			must(`INSERT INTO channels (id, kind, mode, visibility, name, created) VALUES (?, 3, 0, 0, '', 1)`, channel)
			must(`INSERT INTO channels (id, kind, mode, visibility, name, created) VALUES (?, 3, 0, 0, '', 1)`, other)
			group := b(0x21, 16)
			must(`INSERT INTO mls_groups (group_id, binding, kind, target_id, external_sender_key_id, e2ee_version, media_version, policy_version, created)
			      VALUES (?, ?, 0, ?, ?, 1, 1, 1, 1)`, group, []byte{0x80}, channel, b(0x30, 16))
			msg := `INSERT INTO mls_app_messages (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created, expires, deleted_at, franking_key_id, class)
			        VALUES (?, ?, ?, ?, ?, ?, ?, 2, ?, ?, ?, ?, ?)`
			insertMsg := func(seq int64, class any) error {
				var expires, deleted any
				if seq == 2 {
					expires = int64(500)
				}
				if seq == 3 {
					deleted = int64(9)
				}
				return exec(msg, group, seq, seq+6, b(byte(0x50+seq), 16), []byte("ct"+strconv.FormatInt(seq, 10)),
					b(byte(0x40+seq), 32), b(byte(0x60+seq), 32), 100+seq, expires, deleted, b(byte(0x70+seq), 16), class)
			}
			// Seqs 1 to 3 are classes 0, 1 and the legacy NULL; class 2 is refused before 00061.
			for seq, class := range map[int64]any{1: int64(0), 2: int64(1), 3: nil} {
				if err := insertMsg(seq, class); err != nil {
					t.Fatalf("seq %d before 00061: %v", seq, err)
				}
			}
			if insertMsg(4, int64(2)) == nil {
				t.Fatal("class 2 was stored before 00061")
			}
			if exec(`UPDATE sessions SET wire_version = 7 WHERE token_hash = ?`, token) == nil {
				t.Fatal("wire 7 was stored before 00061")
			}
			if exec(`SELECT 1 FROM channel_history_policy`) == nil {
				t.Fatal("channel_history_policy exists before 00061")
			}
			if exec(`SELECT 1 FROM history_claims`) == nil {
				t.Fatal("history_claims exists before 00061")
			}
			if exec(`SELECT 1 FROM history_requests`) == nil {
				t.Fatal("history_requests exists before 00061")
			}
			// Task 21: two fingerprint rows from before 00061, one by a device that exists and one by
			// a device that is gone.
			printRow := `INSERT INTO message_fingerprints (group_id, seq, channel_id, epoch, uploader_device, commitment_c,
			          franking_tag, recv_ts, franking_key_id) VALUES (?, ?, ?, 1, ?, ?, ?, 5, ?)`
			must(printRow, group, int64(1), channel, device, b(0x41, 32), b(0x61, 32), b(0x71, 16))
			must(printRow, group, int64(2), channel, b(0x99, 16), b(0x42, 32), b(0x62, 32), b(0x72, 16))
			prints := func() string {
				t.Helper()
				rows, err := l.db.QueryContext(ctx, `SELECT seq, uploader_user, class FROM message_fingerprints ORDER BY seq`)
				if err != nil {
					t.Fatal(err)
				}
				defer rows.Close()
				var out strings.Builder
				for rows.Next() {
					var seq int64
					var user []byte
					var class sql.NullInt64
					if err := rows.Scan(&seq, &user, &class); err != nil {
						t.Fatal(err)
					}
					fmt.Fprintf(&out, "%d %x %v;", seq, user, class)
				}
				if err := rows.Err(); err != nil {
					t.Fatal(err)
				}
				return out.String()
			}
			if exec(`SELECT history_expires FROM blob_refs`) == nil {
				t.Fatal("blob_refs.history_expires exists before 00061")
			}

			// dump reads every mls_app_messages row, every column, in key order.
			dump := func() string {
				t.Helper()
				rows, err := l.db.QueryContext(ctx, `SELECT group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag,
				    size, created, expires, deleted_at, franking_key_id, class FROM mls_app_messages ORDER BY group_id, seq`)
				if err != nil {
					t.Fatal(err)
				}
				defer rows.Close()
				var out strings.Builder
				for rows.Next() {
					var gid, uploader, blob, c, tag, key []byte
					var seq, epoch, size, created int64
					var expires, deleted, class sql.NullInt64
					if err := rows.Scan(&gid, &seq, &epoch, &uploader, &blob, &c, &tag, &size, &created, &expires, &deleted, &key, &class); err != nil {
						t.Fatal(err)
					}
					fmt.Fprintf(&out, "%x %d %d %x %x %x %x %d %d %v %v %x %v\n", gid, seq, epoch, uploader, blob, c, tag, size, created,
						expires, deleted, key, class)
				}
				if err := rows.Err(); err != nil {
					t.Fatal(err)
				}
				return out.String()
			}
			before := dump()
			wire := func() int64 {
				t.Helper()
				var w int64
				if err := l.db.QueryRowContext(ctx, q(`SELECT wire_version FROM sessions WHERE token_hash = ?`), token).Scan(&w); err != nil {
					t.Fatal(err)
				}
				return w
			}

			up := func(when string) {
				t.Helper()
				if _, err := p.UpTo(ctx, 61); err != nil {
					t.Fatalf("%s: %v", when, err)
				}
				if got := dump(); got != before {
					t.Fatalf("%s: the stored messages changed:\n%s\nwant\n%s", when, got, before)
				}
				if err := insertMsg(4, int64(2)); err != nil {
					t.Fatalf("%s: class 2 refused: %v", when, err)
				}
				if insertMsg(5, int64(3)) == nil {
					t.Fatalf("%s: class 3 was stored", when)
				}
				if got := wire(); got != 6 {
					t.Fatalf("%s: the stored wire is %d, want 6", when, got)
				}
				must(`UPDATE sessions SET wire_version = 7 WHERE token_hash = ?`, token)
				if exec(`UPDATE sessions SET wire_version = 8 WHERE token_hash = ?`, token) == nil {
					t.Fatalf("%s: wire 8 was stored", when)
				}
				policy := `INSERT INTO channel_history_policy (channel_id, depth_days, updated, by_user) VALUES (?, ?, 1, ?)`
				for _, depth := range []int64{5, 1, 31, -2, 365} {
					if exec(policy, channel, depth, user) == nil {
						t.Fatalf("%s: depth %d was stored", when, depth)
					}
				}
				for _, depth := range []int64{-1, 0, 7, 30} {
					must(`DELETE FROM channel_history_policy`)
					must(policy, channel, depth, user)
				}
				must(policy, other, int64(7), user)
				var optins int64
				if err := l.db.QueryRowContext(ctx, q(`SELECT dm_optins_required FROM channel_history_policy WHERE channel_id = ?`), channel).Scan(&optins); err != nil || optins != 1 {
					t.Fatalf("%s: dm_optins_required = %d, %v; want the default 1", when, optins, err)
				}
				if exec(policy, b(0x13, 16), int64(7), user) == nil {
					t.Fatalf("%s: a policy for no channel was stored", when)
				}
				// The row goes with its channel.
				must(`DELETE FROM channels WHERE id = ?`, other)
				var n int64
				if err := l.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM channel_history_policy`).Scan(&n); err != nil || n != 1 {
					t.Fatalf("%s: %d policy rows after the channel delete, %v; want 1", when, n, err)
				}
				must(`INSERT INTO channels (id, kind, mode, visibility, name, created) VALUES (?, 3, 0, 0, '', 1)`, other)
				// Task 20: history_requests, unique per (channel, joiner device, membership), its claim
				// fields required once claimed, and gone with its channel.
				request := `INSERT INTO history_requests (request_id, channel_id, group_id, joiner_user, joiner_device, join_epoch,
				            membership_added, created, state) VALUES (?, ?, ?, ?, ?, 3, ?, 1, ?)`
				must(request, b(0x81, 16), other, group, user, device, int64(5), int64(0))
				if exec(request, b(0x82, 16), other, group, user, device, int64(5), int64(0)) == nil {
					t.Fatalf("%s: a second request for one membership was stored", when)
				}
				must(request, b(0x82, 16), other, group, user, device, int64(6), int64(0))
				if exec(request, b(0x83, 16), other, group, user, device, int64(7), int64(1)) == nil {
					t.Fatalf("%s: a claimed request with no claimant was stored", when)
				}
				if exec(request, b(0x84, 16), other, group, user, device, int64(8), int64(4)) == nil {
					t.Fatalf("%s: state 4 was stored", when)
				}
				must(`DELETE FROM channels WHERE id = ?`, other)
				if err := l.db.QueryRowContext(ctx, `SELECT COUNT(*) FROM history_requests`).Scan(&n); err != nil || n != 0 {
					t.Fatalf("%s: %d history requests after their channel's delete, %v; want 0", when, n, err)
				}
				must(`INSERT INTO channels (id, kind, mode, visibility, name, created) VALUES (?, 3, 0, 0, '', 1)`, other)
				// Task 21: the fingerprint rows name their device's user, or the all-zero id when the
				// device is gone, and carry no class; a new row takes class 2 and nothing past it.
				if got, want := prints(), fmt.Sprintf("1 %x {0 false};2 %x {0 false};", user, make([]byte, 16)); got != want {
					t.Fatalf("%s: the fingerprint rows are %s, want %s", when, got, want)
				}
				classed := `INSERT INTO message_fingerprints (group_id, seq, channel_id, epoch, uploader_device, commitment_c,
				            franking_tag, recv_ts, franking_key_id, uploader_user, class) VALUES (?, 9, ?, 1, ?, ?, ?, 5, ?, ?, ?)`
				if exec(classed, group, channel, device, b(0x49, 32), b(0x69, 32), b(0x79, 16), user, int64(3)) == nil {
					t.Fatalf("%s: a fingerprint of class 3 was stored", when)
				}
				must(classed, group, channel, device, b(0x49, 32), b(0x69, 32), b(0x79, 16), user, int64(2))
				must(`DELETE FROM message_fingerprints WHERE seq = 9`)
				if err := exec(`SELECT history_expires FROM blob_refs`); err != nil {
					t.Fatalf("%s: blob_refs.history_expires: %v", when, err)
				}
				if err := exec(`SELECT bytes FROM history_claims`); err != nil {
					t.Fatalf("%s: history_claims.bytes: %v", when, err)
				}
			}
			up("up to 00061")

			if _, err := p.DownTo(ctx, 60); err != nil {
				t.Fatalf("down to 00060: %v", err)
			}
			if got := dump(); got != before {
				t.Fatalf("after the rollback the messages are:\n%s\nwant the class-2 row gone and the rest as before:\n%s", got, before)
			}
			if insertMsg(4, int64(2)) == nil {
				t.Fatal("class 2 was stored after the rollback")
			}
			if got := wire(); got != 6 {
				t.Fatalf("rollback: wire %d, want 7 rewritten to 6", got)
			}
			if exec(`UPDATE sessions SET wire_version = 7 WHERE token_hash = ?`, token) == nil {
				t.Fatal("wire 7 was stored after the rollback")
			}
			if exec(`SELECT 1 FROM channel_history_policy`) == nil {
				t.Fatal("channel_history_policy survived the rollback")
			}
			if exec(`SELECT 1 FROM history_claims`) == nil {
				t.Fatal("history_claims survived the rollback")
			}
			if exec(`SELECT 1 FROM history_requests`) == nil {
				t.Fatal("history_requests survived the rollback")
			}
			if exec(`SELECT uploader_user FROM message_fingerprints`) == nil || exec(`SELECT class FROM message_fingerprints`) == nil {
				t.Fatal("the fingerprint columns survived the rollback")
			}
			if exec(`SELECT history_expires FROM blob_refs`) == nil {
				t.Fatal("blob_refs.history_expires survived the rollback")
			}

			up("up to 00061 again")
		})
	}
}
