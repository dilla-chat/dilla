package store_test

import (
	"bytes"
	"context"
	"database/sql"
	"errors"
	"io/fs"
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

// migrationLeg is one engine's empty database with its migrations. Raw SQL is written with ? and goes through q.
type migrationLeg struct {
	db      *sql.DB
	dialect goose.Dialect
	fs      fs.FS
	q       func(string) string
}

// migrationLegs is SQLite, and Postgres when DILLA_TEST_PG names one.
func migrationLegs(t *testing.T) map[string]migrationLeg {
	t.Helper()
	sqliteDB := openSQLite(t)
	sqliteDB.SetMaxOpenConns(1)
	legs := map[string]migrationLeg{"sqlite": {sqliteDB, goose.DialectSQLite3, sqlitemigrations.FS, func(q string) string { return q }}}
	if dsn := os.Getenv("DILLA_TEST_PG"); dsn != "" {
		db, err := sql.Open("pgx", freshPostgresDSN(t, dsn))
		if err != nil {
			t.Fatalf("open: %v", err)
		}
		t.Cleanup(func() { _ = db.Close() })
		legs["postgres"] = migrationLeg{db, goose.DialectPostgres, pgmigrations.FS, numbered}
	} else {
		t.Log("DILLA_TEST_PG is unset: the Postgres leg runs in CI's go-postgres jobs")
	}
	return legs
}

// Migration 00073 on a 00072 database that holds reports: each gets the author the instance can still name and NULL
// where it cannot, a closed one gets its 90 days from the migration, and the audit rows learn whom they are about
// while that account exists. The Down gives back the old columns with every row. Raw SQL only: the repository speaks
// the newest schema.
func TestReportAuthorMigration(t *testing.T) {
	for name, l := range migrationLegs(t) {
		t.Run(name, func(t *testing.T) {
			ctx := context.Background()
			must := func(q string, args ...any) {
				t.Helper()
				if _, err := l.db.ExecContext(ctx, l.q(q), args...); err != nil {
					t.Fatalf("%s: %v", q, err)
				}
			}
			p, err := goose.NewProvider(l.dialect, l.db, l.fs)
			if err != nil {
				t.Fatal(err)
			}
			if _, err := p.UpTo(ctx, 72); err != nil {
				t.Fatalf("up to 00072: %v", err)
			}
			b := func(v byte, n int) []byte { return bytes.Repeat([]byte{v}, n) }
			// ada has a device; ben is known from a fingerprint only; cas wrote in a readable channel; dee's account is deleted.
			ada, ben, cas, dee := b(0x01, 16), b(0x02, 16), b(0x03, 16), b(0x04, 16)
			for i, u := range [][]byte{ada, ben, cas, dee} {
				must(`INSERT INTO users (id, username, display, kind, umk_pub, ssk_pub, sig_umk_ssk, created) VALUES (?, ?, 'u', 0, ?, ?, ?, 1)`,
					u, string(rune('a'+i)), b(0, 32), b(0, 32), b(0, 64))
			}
			must(`UPDATE users SET deleted_at = 5 WHERE id = ?`, dee)
			community, channel, group := b(0x10, 16), b(0x11, 16), b(0x12, 16)
			must(`INSERT INTO communities (id, owner, name, policy_json, policy_version, created) VALUES (?, ?, 'c', ?, 1, 1)`, community, ada, `{}`)
			must(`INSERT INTO channels (id, community_id, kind, mode, visibility, name, created) VALUES (?, ?, 0, 1, 2, 'r', 1)`, channel, community)
			must(`INSERT INTO mls_groups (group_id, binding, kind, target_id, external_sender_key_id, e2ee_version, media_version, policy_version, created)
			      VALUES (?, ?, 0, ?, ?, 1, 1, 1, 1)`, group, []byte{0x80}, channel, b(0x13, 16))
			device := func(of []byte) []byte {
				d := b(of[0]+0x20, 16)
				must(`INSERT INTO devices (id, user_id, dsk_pub, tier, signer_tier, credential_blob, last_seen, created) VALUES (?, ?, ?, 0, 0, ?, 1, 1)`, d, of, b(0, 32), []byte{1})
				return d
			}
			adaDevice, deeDevice, unknownDevice := device(ada), device(dee), b(0x7f, 16)
			message := func(seq int, uploader []byte) {
				must(`INSERT INTO mls_app_messages (group_id, seq, epoch, uploader_device, blob, commitment_c, franking_tag, size, created)
				      VALUES (?, ?, 1, ?, ?, ?, ?, 1, 1)`, group, seq, uploader, []byte{0}, b(0, 32), b(0, 32))
			}
			fingerprint := func(seq int, uploader, user []byte) {
				must(`INSERT INTO message_fingerprints (group_id, seq, channel_id, epoch, uploader_device, commitment_c, franking_tag, recv_ts, franking_key_id, uploader_user)
				      VALUES (?, ?, ?, 1, ?, ?, ?, 1, ?, ?)`, group, seq, channel, uploader, b(0, 32), b(0, 32), b(0, 16), user)
			}
			message(1, adaDevice)
			fingerprint(2, unknownDevice, ben)
			message(3, adaDevice) // a fingerprint that names nobody falls back to the device
			fingerprint(3, adaDevice, b(0, 16))
			message(4, unknownDevice)
			message(5, deeDevice)
			must(`INSERT INTO readable_messages (channel_id, channel_hex, seq, sender, envelope, body, franking_tag, franking_key_id, created)
			      VALUES (?, 'x', 1, ?, ?, 'b', ?, ?, 1)`, channel, cas, []byte{0x80}, b(0, 32), b(0, 16))
			type report struct {
				in     []byte
				seq    int
				status int
				author []byte
				about  []byte
				folded bool // an open one filed again: the Up dismisses it
			}
			reports := map[byte]report{
				0xa0: {group, 1, 1, ada, ada, false}, // closed, so no twin of the next
				0xa1: {group, 1, 0, ada, ada, false},
				0xa2: {group, 2, 1, ben, ben, false},
				0xa3: {group, 3, 2, ada, ada, false},
				0xa4: {group, 4, 1, nil, nil, false},
				0xa5: {group, 5, 1, dee, nil, false},
				0xa6: {channel, 1, 0, cas, cas, false},
				0xa7: {group, 99, 0, nil, nil, false}, // neither row is left
				0xa8: {group, 1, 0, ada, ada, true},
				0xa9: {group, 1, 0, ada, ada, true},
			}
			audit := func(action string, target string) {
				must(`INSERT INTO audit_log (actor, action, target, detail, at) VALUES (?, ?, ?, 'note', 1)`, ada, action, target)
			}
			for v, r := range reports {
				must(`INSERT INTO reports (id, reporter, group_id, seq, revealed_envelope, k_f, franking_key_id, verification_result, status, created)
				      VALUES (?, ?, ?, ?, ?, ?, ?, 'verified', ?, 7)`, b(v, 16), b(0x55, 16), r.in, r.seq, b(v, 300), b(v, 32), b(0x56, 16), r.status)
				audit("report.resolve", id.ID(b(v, 16)).String())
			}
			// A row of another action is about nobody, whatever its target.
			audit("user.disable", id.ID(b(0xa1, 16)).String())

			start := time.Now().Unix()
			if _, err := p.UpTo(ctx, 73); err != nil {
				t.Fatalf("up to 00073: %v", err)
			}
			check := func(when string, withNew bool) {
				t.Helper()
				for v, r := range reports {
					if r.folded {
						r.status = 2
					}
					var envelope, kf []byte
					var seq, status, created int
					if err := l.db.QueryRowContext(ctx, l.q(`SELECT revealed_envelope, k_f, seq, status, created FROM reports WHERE id = ?`), b(v, 16)).
						Scan(&envelope, &kf, &seq, &status, &created); err != nil {
						t.Fatalf("%s: report %x: %v", when, v, err)
					}
					if !bytes.Equal(envelope, b(v, 300)) || !bytes.Equal(kf, b(v, 32)) || seq != r.seq || status != r.status || created != 7 {
						t.Fatalf("%s: report %x changed", when, v)
					}
					if !withNew {
						continue
					}
					var author, about []byte
					var closed sql.NullInt64
					if err := l.db.QueryRowContext(ctx, l.q(`SELECT author_user, closed_at FROM reports WHERE id = ?`), b(v, 16)).Scan(&author, &closed); err != nil {
						t.Fatal(err)
					}
					if err := l.db.QueryRowContext(ctx, l.q(`SELECT about_user FROM audit_log WHERE action = 'report.resolve' AND target = ?`), id.ID(b(v, 16)).String()).Scan(&about); err != nil {
						t.Fatal(err)
					}
					if !bytes.Equal(author, r.author) || !bytes.Equal(about, r.about) {
						t.Errorf("%s: report %x is about %x and its audit row about %x, want %x and %x", when, v, author, about, r.author, r.about)
					}
					if closed.Valid != (r.status != 0) || closed.Valid && (closed.Int64 < start || closed.Int64 > time.Now().Unix()) {
						t.Errorf("%s: report %x of status %d is closed at %v, want the migration's own time or none", when, v, r.status, closed)
					}
				}
				var others int
				if err := l.db.QueryRowContext(ctx, `SELECT count(*) FROM audit_log`).Scan(&others); err != nil || others != len(reports)+1 {
					t.Fatalf("%s: %d audit rows, %v", when, others, err)
				}
			}
			check("up", true)
			if _, err := l.db.ExecContext(ctx, l.q(`UPDATE reports SET status = 0 WHERE id = ?`), b(0xa8, 16)); err == nil {
				t.Fatal("a second open report of one reporter, message and result was stored")
			}
			var others int
			if err := l.db.QueryRowContext(ctx, `SELECT count(*) FROM audit_log WHERE action = 'user.disable' AND about_user IS NOT NULL`).Scan(&others); err != nil || others != 0 {
				t.Fatalf("another action's row is about somebody: %d, %v", others, err)
			}
			if _, err := p.DownTo(ctx, 72); err != nil {
				t.Fatalf("down to 00072: %v", err)
			}
			check("down", false)
			if _, err := l.db.ExecContext(ctx, `SELECT author_user FROM reports`); err == nil {
				t.Fatal("the Down left author_user")
			}
			if _, err := p.UpTo(ctx, 73); err != nil {
				t.Fatalf("up again: %v", err)
			}
			check("up again", true)
		})
	}
}

// A backup keeps whom a report and its audit rows are about and when it was closed: SQLite's is VACUUM INTO,
// Postgres's is the logical dump and its load.
func TestReportsSurviveADumpAndRestore(t *testing.T) {
	const closedAt = int64(1_790_000_000)
	type seeded struct{ author, open, closed id.ID }
	seed := func(ctx context.Context, t *testing.T, repo store.Repository) seeded {
		s := seeded{author: seedUser(ctx, t, repo).ID, open: id.New(), closed: id.New()}
		for _, r := range []id.ID{s.open, s.closed} {
			if _, err := repo.PutReport(ctx, store.ReportRow{ID: r, Reporter: id.New(), AuthorUser: &s.author, GroupID: id.New(), RevealedEnvelope: []byte{1},
				KF: make([]byte, 32), FrankingKeyID: id.New(), VerificationResult: "verified", Created: 5}); err != nil {
				t.Fatalf("PutReport: %v", err)
			}
		}
		at := closedAt
		if err := repo.UpdateReportStatus(ctx, s.closed, id.New(), 0, 1, &at); err != nil {
			t.Fatalf("UpdateReportStatus: %v", err)
		}
		if err := repo.Audit(ctx, store.AuditRow{Action: "report.resolve", Target: s.closed.String(), Detail: "note", At: at, AboutUser: &s.author}); err != nil {
			t.Fatalf("Audit: %v", err)
		}
		return s
	}
	check := func(ctx context.Context, t *testing.T, repo store.Repository, s seeded) {
		for _, r := range []id.ID{s.open, s.closed} {
			if _, err := repo.GetReport(ctx, r, s.author); !errors.Is(err, store.ErrNotFound) {
				t.Fatalf("the author reads a restored report: %v", err)
			}
		}
		if err := repo.UpdateReportStatus(ctx, s.open, s.author, 0, 1, nil); !errors.Is(err, store.ErrNotFound) {
			t.Fatalf("the author closes a restored report: %v", err)
		}
		if rows, err := repo.ListAuditFor(ctx, s.author, 0, 10); err != nil || len(rows) != 0 {
			t.Fatalf("the author reads %d restored audit rows, %v", len(rows), err)
		}
		if due, err := repo.ListReportsClosedBefore(ctx, closedAt-1, 10); err != nil || len(due) != 0 {
			t.Fatalf("a second early %d reports are due, %v", len(due), err)
		}
		if gone, err := repo.DeleteReportClosedBefore(ctx, s.closed, closedAt-1); err != nil || gone {
			t.Fatalf("a second early the closed report goes: %v, %v", gone, err)
		}
		due, err := repo.ListReportsClosedBefore(ctx, closedAt, 10)
		if err != nil || len(due) != 1 || due[0].ID != s.closed || due[0].Author == nil || *due[0].Author != s.author {
			t.Fatalf("at its time %+v is due, %v; want the closed report and its author", due, err)
		}
		if gone, err := repo.DeleteReportClosedBefore(ctx, s.closed, closedAt); err != nil || !gone {
			t.Fatalf("at its time the closed report goes: %v, %v", gone, err)
		}
		if rows, err := repo.ListReports(ctx, wholeQueue(id.Zero, 10)); err != nil || len(rows) != 1 || rows[0].ID != s.open {
			t.Fatalf("what stays is %d reports, %v; want the open one", len(rows), err)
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
