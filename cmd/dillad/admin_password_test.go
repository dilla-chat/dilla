package main

import (
	"bytes"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"regexp"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/pressly/goose/v3"

	"github.com/dilla-chat/dilla/internal/auth"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/config"
	"github.com/dilla-chat/dilla/internal/dillad"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/postgres"
	pgmigrations "github.com/dilla-chat/dilla/internal/store/postgres/migrations"
)

var printedPassword = regexp.MustCompile(`\b[0-9a-hjkmnp-tv-z]{4}(?:-[0-9a-hjkmnp-tv-z]{4}){4}\b`)

// passwordOf is the one password that the command printed.
func passwordOf(t *testing.T, stdout string) string {
	t.Helper()
	found := printedPassword.FindAllString(stdout, -1)
	if len(found) != 1 {
		t.Fatalf("stdout has %d one-time passwords, want 1", len(found))
	}
	return found[0]
}

// hashFor is password hashed as the harness's instance hashes one.
func (h *cliHarness) hashFor(t *testing.T, password string) string {
	t.Helper()
	phc, err := auth.NewHasher(auth.ParamsFromConfig(h.cfg.Auth.Password), 1).Hash(t.Context(), password)
	if err != nil {
		t.Fatalf("Hash: %v", err)
	}
	return phc
}

func (h *cliHarness) seedPassword(t *testing.T, uid id.ID, password string) {
	t.Helper()
	if err := h.Repo(t).PutPasswordCredential(t.Context(), uid, h.hashFor(t, password), h.Now()); err != nil {
		t.Fatalf("PutPasswordCredential: %v", err)
	}
}

func TestResetPasswordPrintsAPasswordOnceAndKeepsIt(t *testing.T) {
	h := newCLIHarness(t)
	alice, bob := h.SeedUser(t, "alice"), h.SeedUser(t, "bob")
	h.seedPassword(t, alice, "alice's own")
	h.seedPassword(t, bob, "bob's own")
	h.seedEveryFactor(t, alice)
	token := h.SeedSession(t, alice)

	var printed []string
	for _, by := range []string{"--username=alice", "--id=" + alice.String()} {
		code, stdout, stderr := h.Run3(t, "admin", "user", "reset-password", by, "--yes", "--config="+h.ConfigPath)
		if code != 0 {
			t.Fatalf("reset-password %s = %d: %s", by, code, stderr)
		}
		for _, words := range []string{
			"shown once", "scrollback", "recording", "24 hours", "signs in once", "not in a dilla message", "second factor and the recovery key as always",
			"stay signed in", "does not shorten", "0.2.0-alpha.53",
			"admin user show --id=" + alice.String(), "admin device revoke --id=", "admin user disable --id=" + alice.String(),
		} {
			if !strings.Contains(stdout, words) {
				t.Errorf("the command does not say %q:\n%s", words, printedPassword.ReplaceAllString(stdout, "…"))
			}
		}
		printed = append(printed, passwordOf(t, stdout))
	}
	if printed[0] == printed[1] {
		t.Error("two resets made one password")
	}
	hasher := auth.NewHasher(auth.ParamsFromConfig(h.cfg.Auth.Password), 1)
	repo := h.Repo(t)
	row, err := repo.GetPassword(t.Context(), alice)
	if err != nil || row.ResetExpires == nil || *row.ResetExpires != h.Now()+24*3600 {
		t.Fatalf("the stored password ends at %v (%v), want in 24 hours", row.ResetExpires, err)
	}
	for password, want := range map[string]bool{printed[1]: true, printed[0]: false, "alice's own": false} {
		if ok, _, err := hasher.Verify(t.Context(), password, row.PHC); err != nil || ok != want {
			t.Errorf("a password is taken = %v (%v), want %v", ok, err, want)
		}
	}
	for where, text := range map[string]string{"the log": h.LogOutput(t), "the database": string(h.RawDB(t))} {
		for _, password := range printed {
			if strings.Contains(text, password) || strings.Contains(text, strings.ReplaceAll(password, "-", "")) {
				t.Errorf("%s has the one-time password", where)
			}
		}
	}
	if _, err := repo.GetSessionByHash(t.Context(), auth.TokenHash(token), h.Now()); err != nil {
		t.Errorf("the session did not survive: %v", err)
	}
	if _, err := repo.GetTOTP(t.Context(), alice); err != nil {
		t.Errorf("the second factor did not survive: %v", err)
	}
	audit, err := repo.ListAudit(t.Context(), 0, 100)
	if err != nil {
		t.Fatalf("ListAudit: %v", err)
	}
	if n := len(slices.DeleteFunc(audit, func(a store.AuditRow) bool {
		return a.Action != "user.password_reset" || a.Target != alice.String()
	})); n != 2 {
		t.Errorf("%d audit rows, want one for each reset", n)
	}
	if row, err := repo.GetPassword(t.Context(), bob); err != nil || row.ResetExpires != nil {
		t.Errorf("bob's password was reset too (%v)", err)
	}
}

func TestResetPasswordSaysThatTheAccountIsDisabled(t *testing.T) {
	h := newCLIHarness(t)
	alice := h.SeedUser(t, "alice")
	h.seedPassword(t, alice, "alice's own")
	const words = "This account is disabled: it cannot sign in until you enable it"
	for _, disabled := range []bool{false, true} {
		if now := h.Now(); disabled {
			if err := h.Repo(t).SetUserDisabled(t.Context(), alice, &now); err != nil {
				t.Fatalf("SetUserDisabled: %v", err)
			}
		}
		code, stdout, stderr := h.Run3(t, "admin", "user", "reset-password", "--username=alice", "--yes", "--config="+h.ConfigPath)
		if code != 0 || strings.Contains(stdout, words) != disabled {
			t.Errorf("disabled %v = %d %s, and says so: %v", disabled, code, stderr, !disabled)
		}
	}
}

func TestResetPasswordRefusals(t *testing.T) {
	h := newCLIHarness(t)
	alice := h.SeedUser(t, "alice")
	h.seedPassword(t, alice, "alice's own")
	h.SeedUser(t, "outside") // signs in through a provider: no password
	bot := store.UserRow{ID: id.New(), Username: "robot", Display: "Robot", Kind: 1,
		UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: h.Now()}
	if err := h.Repo(t).CreateUser(t.Context(), bot); err != nil {
		t.Fatalf("CreateUser: %v", err)
	}
	gone := h.SeedUser(t, "gone")
	h.seedPassword(t, gone, "gone's own")
	if err := h.Repo(t).TombstoneUser(t.Context(), gone, h.Now()); err != nil {
		t.Fatalf("TombstoneUser: %v", err)
	}
	before, err := h.Repo(t).GetPassword(t.Context(), alice)
	if err != nil {
		t.Fatalf("GetPassword: %v", err)
	}
	for _, tc := range []struct {
		what string
		args []string
		code int
		says string
	}{
		{"without --yes", []string{"--username=alice"}, 2, "be sure that the person asks for it"},
		{"without an account", []string{"--yes"}, 2, "one of --id and --username"},
		{"an unknown account", []string{"--username=nobody", "--yes"}, 65, ""},
		{"an account without a password", []string{"--username=outside", "--yes"}, 65, "has no password"},
		{"a bot", []string{"--username=robot", "--yes"}, 65, "bot account"},
		{"a deleted account", []string{"--id=" + gone.String(), "--yes"}, 65, ""},
	} {
		code, stdout, stderr := h.Run3(t, append([]string{"admin", "user", "reset-password", "--config=" + h.ConfigPath}, tc.args...)...)
		if code != tc.code || !strings.Contains(stderr, tc.says) {
			t.Errorf("%s = %d %q, want %d and %q", tc.what, code, stderr, tc.code, tc.says)
		}
		if printedPassword.MatchString(stdout + stderr) {
			t.Errorf("%s printed a password", tc.what)
		}
	}
	if after, err := h.Repo(t).GetPassword(t.Context(), alice); err != nil || after != before {
		t.Errorf("a refusal changed alice's password (%v)", err)
	}
}

// onPostgres moves the harness's instance to a database of its own on dsn: the verbs read the same configuration file.
func (h *cliHarness) onPostgres(t *testing.T, dsn string) {
	t.Helper()
	admin, err := postgres.Open(dsn, 1, time.Hour)
	if err != nil {
		t.Fatalf("postgres Open: %v", err)
	}
	name := "dilla_t_" + id.New().String()[:16]
	if _, err := admin.ExecContext(t.Context(), `CREATE DATABASE `+name); err != nil {
		_ = admin.Close()
		t.Fatalf("CREATE DATABASE: %v", err)
	}
	t.Cleanup(func() {
		_, _ = admin.Exec(`DROP DATABASE IF EXISTS ` + name + ` WITH (FORCE)`) //nolint:noctx // the test's context has ended
		_ = admin.Close()
	})
	u, err := url.Parse(dsn)
	if err != nil {
		t.Fatal("DILLA_TEST_PG is not a URL")
	}
	u.Path = "/" + name
	db, err := postgres.Open(u.String(), 8, time.Hour)
	if err != nil {
		t.Fatalf("postgres Open: %v", err)
	}
	p, err := goose.NewProvider(goose.DialectPostgres, db, pgmigrations.FS)
	if err != nil {
		t.Fatalf("provider: %v", err)
	}
	if _, err := p.Up(t.Context()); err != nil {
		t.Fatalf("up: %v", err)
	}
	lite := h.repo(t)
	instance, err := lite.GetInstance(t.Context())
	_ = lite.Close()
	if err != nil {
		t.Fatalf("GetInstance: %v", err)
	}
	h.shared = postgres.New(db)
	t.Cleanup(func() { _ = h.shared.Close() })
	if err := h.shared.CreateInstance(t.Context(), instance); err != nil {
		t.Fatalf("CreateInstance: %v", err)
	}
	h.cfg.DB.Driver, h.cfg.DB.DSN, h.cfg.DB.Path = "postgres", u.String(), ""
	var text bytes.Buffer
	if err := h.cfg.WriteConfig(&text); err != nil {
		t.Fatalf("WriteConfig: %v", err)
	}
	if err := os.WriteFile(h.ConfigPath, text.Bytes(), 0o600); err != nil {
		t.Fatalf("write the configuration: %v", err)
	}
	if h.cfg, err = config.Load(h.ConfigPath); err != nil || h.cfg.DB.Driver != "postgres" || h.cfg.DB.DSN != u.String() {
		t.Fatalf("the configuration does not name the new database (%v)", err)
	}
}

// The command is a process of its own, and the person may be choosing their new password at that moment. A reset
// after the write replaces the chosen one, and a reset before it ends that sign-in: the newest reset works, alone.
func TestResetPasswordWhileTheNewOneIsBeingChosen(t *testing.T) {
	for _, engine := range []string{"sqlite", "postgres"} {
		t.Run(engine, func(t *testing.T) {
			h := newCLIHarness(t)
			if engine == "postgres" {
				dsn := os.Getenv("DILLA_TEST_PG")
				if dsn == "" {
					t.Skip("DILLA_TEST_PG is not set")
				}
				h.onPostgres(t, dsn)
			}
			alice := h.SeedUser(t, "alice")
			srv, err := dillad.New(t.Context(), dillad.Options{Config: h.cfg, Repo: h.Repo(t), Clock: h.clk})
			if err != nil {
				t.Fatalf("dillad.New: %v", err)
			}
			t.Cleanup(func() { _ = srv.Shutdown(t.Context()) })
			ts := httptest.NewServer(srv.Handler())
			t.Cleanup(ts.Close)
			post := func(path string, body ...any) (int, []any, error) {
				raw, err := cborx.Marshal(body)
				if err != nil {
					return 0, nil, err
				}
				req, err := http.NewRequestWithContext(t.Context(), http.MethodPost, ts.URL+path, bytes.NewReader(raw))
				if err != nil {
					return 0, nil, err
				}
				req.Header.Set("Content-Type", "application/cbor")
				res, err := ts.Client().Do(req)
				if err != nil {
					return 0, nil, err
				}
				defer func() { _ = res.Body.Close() }()
				var buf bytes.Buffer
				if _, err := buf.ReadFrom(res.Body); err != nil {
					return 0, nil, err
				}
				var out []any
				return res.StatusCode, out, cborx.Unmarshal(buf.Bytes(), &out)
			}
			reset := func() (string, error) {
				var stdout, stderr bytes.Buffer
				err := dispatch([]string{"admin", "user", "reset-password", "--username=alice", "--yes", "--config=" + h.ConfigPath}, &stdout, &stderr)
				return stdout.String(), err
			}
			works := func(password string) bool {
				h.clk.Advance(time.Hour) // the limiter has forgotten the last try
				code, _, err := post("/v1/auth/password/login", "alice", password)
				if err != nil || code != http.StatusOK && code != http.StatusUnauthorized {
					t.Fatalf("a sign-in = %d (%v)", code, err)
				}
				return code == http.StatusOK
			}
			var before, after int
			for round := range 12 {
				const own, chosen = "the forgotten one, long enough", "the chosen one, long enough"
				h.seedPassword(t, alice, own)
				out, err := reset()
				if err != nil {
					t.Fatalf("the first reset: %v", err)
				}
				first := passwordOf(t, out)
				h.clk.Advance(time.Hour)
				code, answer, err := post("/v1/auth/password/login", "alice", first)
				if err != nil || code != http.StatusOK {
					t.Fatalf("the sign-in with the one-time password = %d (%v)", code, err)
				}
				type result struct {
					code int
					err  error
				}
				done := make(chan result, 1)
				go func() {
					time.Sleep(time.Duration(max(0, round-6)) * 5 * time.Millisecond)
					code, _, err := post("/v1/auth/password/new", answer[0], chosen)
					done <- result{code, err}
				}()
				time.Sleep(time.Duration(max(0, 6-round)) * 8 * time.Millisecond)
				out, err = reset()
				if err != nil {
					t.Fatalf("the second reset: %v", err)
				}
				second := passwordOf(t, out)
				choice := <-done
				if choice.err != nil || choice.code != http.StatusOK && choice.code != http.StatusUnauthorized {
					t.Fatalf("choosing = %d (%v)", choice.code, choice.err)
				}
				if !works(second) || works(chosen) || works(own) || works(first) {
					t.Fatalf("round %d (choosing = %d): want the newest reset to work and nothing else", round, choice.code)
				}
				if choice.code == http.StatusOK {
					before++
				} else {
					after++
				}
			}
			t.Logf("the new password was written %d times before the reset and refused %d times after it", before, after)
		})
	}
}
