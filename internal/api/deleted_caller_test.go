package api_test

import (
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"errors"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"sync"
	"testing"
	"time"

	"github.com/pquerna/otp/totp"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/ds"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// lateCaller is a person whose session a request has passed the middleware with. send makes the request, after calling
// arm where the next transaction is the one under test.
type lateCaller struct {
	h     http.Handler
	deps  api.Deps
	hook  *beforeTx
	user  store.UserRow
	token string
}

func newLateCaller(t *testing.T) *lateCaller {
	t.Helper()
	h, deps, hook := newPasskeyAPIHooked(t)
	c := &lateCaller{h: h, deps: deps, hook: hook}
	c.user, _, c.token = seedAPISession(t, deps)
	return c
}

func (c *lateCaller) post(path string, body ...any) *httptest.ResponseRecorder {
	b, err := cborx.Marshal(body)
	if err != nil {
		panic(err)
	}
	return postCBORAuth(c.h, path, b, c.token)
}

// inner is the store without the hook.
func (c *lateCaller) inner() store.Repository { return c.hook.Repository }

func (c *lateCaller) delete(t *testing.T) {
	t.Helper()
	if _, err := ops.DeleteAccount(context.Background(), c.inner(), c.user.ID, c.deps.Clock.Now().Unix(), ops.DeleteAccountOptions{LeaveOwned: true}); err != nil {
		t.Errorf("DeleteAccount: %v", err)
	}
}

func (c *lateCaller) deletions(t *testing.T) (n int) {
	t.Helper()
	rows, err := c.inner().ListAudit(t.Context(), 0, 1000)
	if err != nil {
		t.Fatalf("ListAudit: %v", err)
	}
	for _, r := range rows {
		if r.Action == "user.delete" {
			n++
		}
	}
	return n
}

const latePassword = "correct horse battery staple"

// lateDoors are the requests that write something an account keeps. Each does what comes before, arms the hook and
// sends the request whose transaction is the one that has to look again.
var lateDoors = map[string]func(t *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder{
	"a new password": func(t *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder {
		seedPassword(t, c.deps, c.user, latePassword)
		arm()
		return c.post("/v1/auth/password", latePassword, "another horse battery staple")
	},
	"setting up an authenticator": func(_ *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder {
		arm()
		return c.post("/v1/auth/totp/enroll", nil)
	},
	"confirming an authenticator": func(t *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder {
		var out []any
		if err := cborx.Unmarshal(c.post("/v1/auth/totp/enroll", nil).Body.Bytes(), &out); err != nil {
			t.Fatalf("enroll: %v", err)
		}
		code, err := totp.GenerateCode(out[0].(string), c.deps.Clock.Now())
		if err != nil {
			t.Fatalf("GenerateCode: %v", err)
		}
		arm()
		return c.post("/v1/auth/totp/confirm", code)
	},
	"adding a passkey": func(t *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder {
		ceremony, options := ceremonyAndOptions(t, c.post("/v1/auth/passkey/register/begin", nil).Body.Bytes())
		response := newVirtualAuthenticator(t, c.deps.Domain, true).register(t, options)
		arm()
		return c.post("/v1/auth/passkey/register/finish", ceremony, response, "Laptop")
	},
	"new backup codes": func(t *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder {
		enrolTOTP(t, c.h, c.deps, c.token)
		step := codeStepUp(t, c.h, c.deps, c.token)
		arm()
		return c.post("/v1/auth/recovery/codes", step)
	},
	"a new device": func(t *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder {
		pub, priv, err := ed25519.GenerateKey(rand.Reader)
		if err != nil {
			t.Fatalf("GenerateKey: %v", err)
		}
		body := devicePostBody(t, c.deps, id.New(), pub, priv)
		arm()
		return c.post("/v1/devices", body...)
	},
	"a backup": func(t *testing.T, c *lateCaller, arm func()) *httptest.ResponseRecorder {
		body := mustCBOR(t, []any{rootObject(t, 1)})
		arm()
		return backupReq(t, c.h, http.MethodPut, "/v1/backups/0/0", c.token, body)
	},
}

// A request passes the session's check, the account is deleted, and then the request writes. It gets the answer that it
// would get a moment later, and leaves nothing: a second deletion finds nothing to take and records none.
func TestARequestThatOutlivesTheAccountWritesNothing(t *testing.T) {
	for name, send := range lateDoors {
		t.Run(name, func(t *testing.T) {
			if res := send(t, newLateCaller(t), func() {}); res.Code/100 != 2 {
				t.Fatalf("the control = %d (%x), want it to work", res.Code, res.Body.Bytes())
			}

			c := newLateCaller(t)
			res := send(t, c, func() { c.hook.arm(func() { c.delete(t) }) })
			if n := c.deletions(t); n != 1 {
				t.Fatalf("%d deletions before the write, want 1: the hook did not run where this test needs it", n)
			}
			if res.Code != http.StatusUnauthorized || errorCode(t, res) != "E_UNAUTHENTICATED" {
				t.Errorf("answered %d (%x), want 401 E_UNAUTHENTICATED", res.Code, res.Body.Bytes())
			}
			c.delete(t)
			if n := c.deletions(t); n != 1 {
				t.Error("a second deletion found something to take")
			}
			if _, err := c.inner().GetBackup(t.Context(), c.user.ID, 0, id.ID{}, 0); err == nil {
				t.Error("a backup was stored for the deleted account")
			}
		})
	}
}

// The same for a signed device list, which needs the real verifier.
func TestADeviceListThatOutlivesTheAccountIsNotStored(t *testing.T) {
	rt := wasiCore(t)
	var hook *beforeTx
	h, deps := newTestAPIWired(t, func(d *api.Deps) {
		d.DeviceLists = ds.NewDeviceLists(d.Repo, rt)
		hook = &beforeTx{Repository: d.Repo}
		d.Repo = hook
	})
	lu := seedListedUser(t, deps, 0x5a, 1)
	body, _ := signedListPut(t, lu.SSK, lu.User.ID, 1, nil, []apiListEntry{entryOf(lu, 0, nil)})
	hook.arm(func() {
		if _, err := ops.DeleteAccount(context.Background(), hook.Repository, lu.User.ID, deps.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
			t.Errorf("DeleteAccount: %v", err)
		}
	})
	rec := cborCall(t, h, http.MethodPut, "/v1/users/"+lu.User.ID.String()+"/device-list", lu.Tokens[0],
		body)
	wantRefusal(t, "a list for a deleted account", rec, http.StatusUnauthorized, "E_UNAUTHENTICATED")
	if _, err := deps.Repo.GetDeviceList(t.Context(), lu.User.ID); !errors.Is(err, store.ErrNotFound) {
		t.Errorf("GetDeviceList = %v, want no list", err)
	}
}

// The same for the member row of a server: one the person makes, and one they join. The control is the same request by
// somebody whose account stays.
func TestNoServerGetsAMemberWhoseAccountIsGone(t *testing.T) {
	for name, path := range map[string]func(community id.ID) string{
		"a new server": func(id.ID) string { return "/v1/communities" },
		"a join":       func(c id.ID) string { return "/v1/communities/" + c.String() + "/join" },
	} {
		t.Run(name, func(t *testing.T) {
			e := newEnv(t)
			hook := &beforeTx{Repository: e.Repo}
			api.NewCommunities(hook, e.DS, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)
			owner, _ := e.NewUser("owner")
			stays, staysTok := e.NewUser("stays")
			gone, goneTok := e.NewUser("gone")
			community := id.New()
			if err := e.Repo.CreateCommunity(t.Context(), store.CommunityRow{
				ID: community, Owner: owner, Name: "Home", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: 1,
			}); err != nil {
				t.Fatalf("CreateCommunity: %v", err)
			}
			body := []any{"Home", []byte("{}"), uint64(0), uint64(0)}
			if name == "a join" {
				body = []any{nil}
			}
			servers := func(user id.ID) int {
				list, err := e.Repo.ListCommunitiesForUser(t.Context(), user)
				if err != nil {
					t.Fatalf("ListCommunitiesForUser: %v", err)
				}
				return len(list)
			}

			if status, answer := e.Do(http.MethodPost, path(community), staysTok, body); status >= 300 || servers(stays) != 1 {
				t.Fatalf("the control = %d (%x) and %d servers, want a success and 1", status, answer, servers(stays))
			}
			hook.arm(func() {
				if _, err := ops.DeleteAccount(context.Background(), e.Repo, gone, e.Clk.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
					t.Errorf("DeleteAccount: %v", err)
				}
			})
			if status, answer := e.Do(http.MethodPost, path(community), goneTok, body); status != http.StatusUnauthorized || e.ErrCode(answer) != "E_UNAUTHENTICATED" {
				t.Errorf("answered %d (%x), want 401 E_UNAUTHENTICATED", status, answer)
			}
			if n := servers(gone); n != 0 {
				t.Errorf("the deleted account is in %d servers, want none", n)
			}
		})
	}
}

// afterRead calls run once, when the transaction has read the person.
type afterRead struct {
	store.Repository
	run func()
}

func (r *afterRead) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(&afterRead{tx, r.run}) })
}

func (r *afterRead) GetUser(ctx context.Context, user id.ID) (store.UserRow, error) {
	row, err := r.Repository.GetUser(ctx, user)
	r.run()
	return row, err
}

// The person deletes the account when the join has read it as a live one. The deletion does not know of this server, so
// only the person's row can make one wait for the other. SQLite has one writer, and there the deletion waits anyway.
func TestADeletionTakesAJoinThatIsUnderWay(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			e := newEnvOn(t, repo)
			owner, _ := e.NewUser("owner")
			gone, tok := e.NewUser("gone")
			community := id.New()
			if err := repo.CreateCommunity(t.Context(), store.CommunityRow{
				ID: community, Owner: owner, Name: "Home", PolicyJSON: []byte(`{}`), PolicyVersion: 1, Created: 1,
			}); err != nil {
				t.Fatalf("CreateCommunity: %v", err)
			}
			deleted := make(chan error, 1)
			hook := &afterRead{repo, sync.OnceFunc(func() {
				ended := make(chan struct{})
				go func() {
					defer close(ended)
					_, err := ops.DeleteAccount(context.Background(), repo, gone, e.Clk.Now().Unix(), ops.DeleteAccountOptions{})
					deleted <- err
				}()
				select {
				case <-ended: // nothing held it back
				case <-time.After(time.Second): // it waits for the join
				}
			})}
			api.NewCommunities(hook, e.DS, e.Clk, slog.New(slog.DiscardHandler)).Register(e.Mux)

			if status, body := join(e, community, tok, nil); status != http.StatusOK {
				t.Errorf("the join = %d (%x), want 200", status, body)
			}
			if err := <-deleted; err != nil {
				t.Fatalf("DeleteAccount: %v", err)
			}
			if list, err := repo.ListCommunitiesForUser(t.Context(), gone); err != nil || len(list) != 0 {
				t.Errorf("the deleted account is in %d servers (%v), want none", len(list), err)
			}
		})
	}
}
