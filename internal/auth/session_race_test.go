package auth_test

import (
	"context"
	"database/sql"
	"net/http/httptest"
	"net/url"
	"os"
	"sync"
	"testing"
	"time"

	"github.com/pressly/goose/v3"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/clock"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/server"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/postgres"
	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
)

// A sign-in and a registration check the account and the device, and write later, in a transaction. These tests put an
// end of the account or of the device at every place between the two, on both engines. On Postgres the two transactions
// really overlap; SQLite has one writer, so there the second one waits before it starts.

// raceEngine is a store of the test's own. blocked reports whether a transaction waits for another.
type raceEngine struct {
	repo    store.Repository
	blocked func() bool
}

func eachRaceEngine(t *testing.T, run func(t *testing.T, e raceEngine)) {
	t.Run("sqlite", func(t *testing.T) {
		_, repo, _ := newSessions(t)
		run(t, raceEngine{repo, func() bool { return true }})
	})
	t.Run("postgres", func(t *testing.T) {
		dsn := os.Getenv("DILLA_TEST_PG")
		if dsn == "" {
			t.Skip("DILLA_TEST_PG is unset: Postgres tests run in CI's service container")
		}
		db := freshPostgres(t, dsn)
		run(t, raceEngine{postgres.New(db), func() bool {
			var n int
			if err := db.QueryRowContext(context.Background(),
				`SELECT COUNT(*) FROM pg_stat_activity WHERE datname = current_database() AND wait_event_type = 'Lock'`).Scan(&n); err != nil {
				t.Errorf("pg_stat_activity: %v", err)
			}
			return n > 0
		}})
	})
}

func freshPostgres(t *testing.T, dsn string) *sql.DB {
	t.Helper()
	admin, err := postgres.Open(dsn, 1, time.Hour)
	if err != nil {
		t.Fatalf("postgres Open: %v", err)
	}
	t.Cleanup(func() { _ = admin.Close() })
	name := "dilla_auth_" + id.New().String()[:12]
	if _, err := admin.ExecContext(t.Context(), `CREATE DATABASE `+name); err != nil {
		t.Fatalf("CREATE DATABASE: %v", err)
	}
	t.Cleanup(func() {
		_, _ = admin.ExecContext(context.Background(), `DROP DATABASE IF EXISTS `+name+` WITH (FORCE)`)
	})
	u, err := url.Parse(dsn)
	if err != nil {
		t.Fatalf("DILLA_TEST_PG is not a URL: %v", err)
	}
	u.Path = "/" + name
	db, err := postgres.Open(u.String(), 8, time.Hour)
	if err != nil {
		t.Fatalf("postgres Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	p, err := goose.NewProvider(goose.DialectPostgres, db, pgmigrations.FS)
	if err != nil {
		t.Fatalf("postgres provider: %v", err)
	}
	if _, err := p.Up(t.Context()); err != nil {
		t.Fatalf("postgres up: %v", err)
	}
	return db
}

// raceRepo calls before ahead of each transaction, and midway inside one: once it holds the device, has written its row
// or has deleted sessions, with nothing committed.
type raceRepo struct {
	store.Repository
	before, midway func()
}

func (r raceRepo) Tx(ctx context.Context, fn func(store.Repository) error) error {
	r.before()
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(raceRepo{tx, r.before, r.midway}) })
}

func (r raceRepo) then(err error) error {
	if err == nil {
		r.midway()
	}
	return err
}

func (r raceRepo) LockKeyPackageDevice(ctx context.Context, d id.ID) error {
	return r.then(r.Repository.LockKeyPackageDevice(ctx, d))
}

func (r raceRepo) CreateDevice(ctx context.Context, d store.DeviceRow) error {
	return r.then(r.Repository.CreateDevice(ctx, d))
}

func (r raceRepo) CreateSession(ctx context.Context, s store.SessionRow) error {
	return r.then(r.Repository.CreateSession(ctx, s))
}

func (r raceRepo) DeleteOldestSessionForDevice(ctx context.Context, d id.ID) error {
	return r.then(r.Repository.DeleteOldestSessionForDevice(ctx, d))
}

func (r raceRepo) DeleteSessionsByDevice(ctx context.Context, d id.ID) (int64, error) {
	n, err := r.Repository.DeleteSessionsByDevice(ctx, d)
	return n, r.then(err)
}

func (r raceRepo) DeleteSessionsByUser(ctx context.Context, u id.ID) (int64, error) {
	n, err := r.Repository.DeleteSessionsByUser(ctx, u)
	return n, r.then(err)
}

// racer is one person with one device, which has as many sessions as it may, so that the next one replaces the oldest.
// session is the newest.
type racer struct {
	raceEngine
	clk        clock.Clock
	lister     *staticLister
	assertions *fakeAssertions
	user, dev  id.ID
	session    auth.Session
	signIn     func(s *auth.Sessions, p auth.Purpose) error
}

func newRacer(t *testing.T, e raceEngine) *racer {
	t.Helper()
	r := &racer{raceEngine: e, clk: clock.NewFake(time.Date(2026, 9, 24, 12, 0, 0, 0, time.UTC)),
		lister: newStaticLister(), assertions: newFakeAssertions()}
	user, dev, priv := seedDevice(t, e.repo)
	r.user, r.dev = user, dev
	r.lister.list(user, entry(dev, pubOf(priv)))
	r.signIn = func(s *auth.Sessions, p auth.Purpose) error {
		_, err := establishOnce(t, s, dev, priv, p)
		return err
	}
	s := r.sessions(e.repo)
	for range config.Default().Auth.Session.MaxPerDevice {
		tok, err := establishOnce(t, s, dev, priv, auth.PurposeSession)
		if err != nil {
			t.Fatalf("Establish: %v", err)
		}
		if r.session, err = s.Resolve(t.Context(), tok.Token); err != nil {
			t.Fatalf("Resolve: %v", err)
		}
	}
	return r
}

func (r *racer) sessions(repo store.Repository) *auth.Sessions {
	s := auth.NewSessions(repo, r.clk, config.Default().Auth.Session, id.New(), 7)
	s.DeviceLists, s.Assertions = r.lister, r.assertions
	return s
}

// left is what the person has: sessions, and devices that are not revoked.
func (r *racer) left(t *testing.T) (sessions, live int64) {
	t.Helper()
	devices, err := r.repo.ListDevicesByUser(t.Context(), r.user)
	if err != nil {
		t.Fatalf("ListDevicesByUser: %v", err)
	}
	for _, d := range devices {
		n, err := r.repo.CountSessionsByDevice(t.Context(), d.ID)
		if err != nil {
			t.Fatalf("CountSessionsByDevice: %v", err)
		}
		sessions += n
		if d.RevokedAt == nil {
			live++
		}
	}
	return sessions, live
}

// requests are what writes a session or a device for an account that exists. Each runs over the repo it is given.
var requests = map[string]func(t *testing.T, r *racer, repo store.Repository) error{
	"signing in": func(_ *testing.T, r *racer, repo store.Repository) error {
		return r.signIn(r.sessions(repo), auth.PurposeSession)
	},
	"renewing": func(_ *testing.T, r *racer, repo store.Repository) error {
		return r.signIn(r.sessions(repo), auth.PurposeRenew)
	},
	"registering with a login": func(t *testing.T, r *racer, repo store.Repository) error {
		reg, priv := newRegistration(t)
		_, err := registerWith(t, r.sessions(repo), reg, priv, r.assertions.issue(r.user))
		return err
	},
	// The transaction of POST /v1/devices (internal/api), which the session's middleware comes before.
	"adding a device": func(t *testing.T, r *racer, repo store.Repository) error {
		reg, _ := newRegistration(t)
		s, now := r.sessions(repo), r.clk.Now().Unix()
		return repo.Tx(context.Background(), func(tx store.Repository) error {
			if err := s.AdmitEnrolledDevice(context.Background(), tx, r.session, nil, true, reg.DSKPub, now); err != nil {
				return err
			}
			return tx.CreateDevice(context.Background(), store.DeviceRow{ID: reg.DeviceID, UserID: r.user, DSKPub: reg.DSKPub,
				CredentialBlob: reg.Credential, LastSeen: now, Created: now})
		})
	},
}

// ends are what takes the right to do that away.
var ends = map[string]func(r *racer, repo store.Repository) error{
	"the account is deleted": func(r *racer, repo store.Repository) error {
		_, err := ops.DeleteAccount(context.Background(), repo, r.user, r.clk.Now().Unix(), ops.DeleteAccountOptions{})
		return err
	},
	"the account is disabled": func(r *racer, repo store.Repository) error {
		return r.sessions(repo).RevokeUser(context.Background(), r.user)
	},
	"the device is revoked": func(r *racer, repo store.Repository) error {
		return r.sessions(repo).RevokeDevice(context.Background(), r.dev)
	},
}

func eachRace(t *testing.T, run func(t *testing.T, r *racer, request, end string)) {
	eachRaceEngine(t, func(t *testing.T, e raceEngine) {
		for request := range requests {
			for end := range ends {
				if request == "registering with a login" && end == "the device is revoked" {
					continue // a login registers a device of its own; no other device vouches for it
				}
				t.Run(request+", "+end, func(t *testing.T) { run(t, newRacer(t, e), request, end) })
			}
		}
	})
}

// refusedAs checks that err has the answer the same request gets when it comes after the end, and that it left nothing.
func (r *racer) refusedAs(t *testing.T, request, end string, err error) {
	t.Helper()
	wire := func(err error) string {
		w := httptest.NewRecorder()
		server.WriteError(w, err)
		return w.Body.String()
	}
	if err == nil {
		t.Errorf("%s was accepted", request)
	} else if after := requests[request](t, r, r.repo); after == nil {
		t.Errorf("%s is accepted afterwards", request)
	} else if got, want := wire(err), wire(after); got != want {
		t.Errorf("answered %q, and a request that comes later %q", got, want)
	}
	sessions, live := r.left(t)
	if sessions != 0 {
		t.Errorf("%d sessions are left", sessions)
	}
	if want := int64(1); end == "the account is disabled" && live != want || end != "the account is disabled" && live != 0 {
		t.Errorf("%d live devices are left", live)
	}
}

func nothing() {}

// background runs fn in a goroutine once start is called. waiting waits until fn waits for another transaction;
// result is what fn returned.
type background struct {
	start, waiting func()
	result         func() error
}

func (r *racer) background(t *testing.T, fn func(repo store.Repository) error) background {
	inTx, done := make(chan struct{}), make(chan error, 1)
	start := sync.OnceFunc(func() {
		go func() { done <- fn(raceRepo{r.repo, sync.OnceFunc(func() { close(inTx) }), nothing}) }()
	})
	return background{
		start: start,
		waiting: sync.OnceFunc(func() {
			deadline := time.After(10 * time.Second)
			select {
			case <-inTx:
			case <-deadline:
				t.Error("the other transaction never started")
			}
			for !r.blocked() {
				select {
				case <-deadline:
					t.Error("the other transaction never waited")
					return
				case <-time.After(2 * time.Millisecond):
				}
			}
		}),
		result: func() error { start(); return <-done },
	}
}

// The end commits after the request has checked the account and before its transaction.
func TestAnEndBetweenTheCheckAndTheWriteIsSeen(t *testing.T) {
	eachRace(t, func(t *testing.T, r *racer, request, end string) {
		ended := sync.OnceFunc(func() {
			if err := ends[end](r, r.repo); err != nil {
				t.Errorf("%s: %v", end, err)
			}
		})
		r.refusedAs(t, request, end, requests[request](t, r, raceRepo{r.repo, ended, nothing}))
	})
}

// The end has been written and not committed when the request comes to its transaction: the request waits, then sees it.
func TestARequestWaitsForAnEndThatIsUnderWay(t *testing.T) {
	eachRace(t, func(t *testing.T, r *racer, request, end string) {
		other := r.background(t, func(repo store.Repository) error { return requests[request](t, r, repo) })
		if request == "adding a device" && end == "the device is revoked" {
			// Revoking one device leaves the others alone, so the two need not wait for each other: the new device
			// counts as added before.
			t.Skip("nothing to wait for")
		}
		if err := ends[end](r, raceRepo{r.repo, nothing, func() { other.start(); other.waiting() }}); err != nil {
			t.Fatalf("%s: %v", end, err)
		}
		r.refusedAs(t, request, end, other.result())
	})
}

// The request has written and not committed when the end comes: both succeed, and the end takes what was written.
func TestAnEndTakesWhatIsBeingWritten(t *testing.T) {
	eachRace(t, func(t *testing.T, r *racer, request, end string) {
		if request == "adding a device" && end == "the device is revoked" {
			t.Skip("nothing to wait for")
		}
		other := r.background(t, func(repo store.Repository) error { return ends[end](r, repo) })
		if err := requests[request](t, r, raceRepo{r.repo, nothing, func() { other.start(); other.waiting() }}); err != nil {
			t.Fatalf("%s: %v", request, err)
		}
		if err := other.result(); err != nil {
			t.Errorf("%s: %v", end, err)
		}
		sessions, live := r.left(t)
		if sessions != 0 {
			t.Errorf("%d sessions are left", sessions)
		}
		if end == "the account is deleted" && live != 0 {
			t.Errorf("%d live devices outlive the account", live)
		}
	})
}
