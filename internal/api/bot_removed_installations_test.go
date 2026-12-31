//go:build linux

package api_test

import (
	"bytes"
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/bot/client"
	botruntime "github.com/dilla-chat/dilla/internal/bot/runtime"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// The host tells the Bot outright which of its installations were removed (protocol/10 § Installation and enrollment API): the id and
// the time, to the credential that owned it alone. A member removes the Bot here, as the app does.
func TestTheHostNamesRemovedInstallations(t *testing.T) {
	for _, engine := range lifecycleEngines(t) {
		t.Run(engine.name, func(t *testing.T) {
			ctx := t.Context()
			h, deps := newTestAPIFullWithRepoAndMount(t, engine.repo, nil, func(d *api.Deps) {
				d.StepUps = api.NewStepUps(d.Clock, time.Minute)
				d.BotRuntime = botruntime.New(d.Repo, d.Clock.Now)
			}, nil)
			h = viaSocket(t, h, deps)
			manager := botruntime.New(deps.Repo, deps.Clock.Now)
			newRuntime := func() (id.ID, string) {
				t.Helper()
				var token string
				runtime, err := manager.Create(ctx, func(_ id.ID, secret string) error { token = secret; return nil })
				if err != nil {
					t.Fatal(err)
				}
				return runtime, token
			}
			mine, token := newRuntime()
			_, otherToken := newRuntime()
			owner, _, humanToken := seedAPISession(t, deps)
			negotiate, _ := cborx.Marshal([]any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}})
			if rec := postCBORAuth(h, "/v1/sessions/negotiate", negotiate, humanToken); rec.Code != http.StatusOK {
				t.Fatalf("negotiate = %d", rec.Code)
			}
			now := deps.Clock.Now().Unix()
			install := func() (id.ID, id.ID) {
				t.Helper()
				community := seedBotCommunity(t, deps, owner.ID)
				row := store.BotInstallationRow{ID: id.New(), CommunityID: community, RuntimeID: &mine, State: store.BotInstallationReady, Revision: 1, ApprovedBy: owner.ID, ApprovedAt: now, Created: now, Updated: now}
				if err := deps.Repo.CreateBotInstallation(ctx, row); err != nil {
					t.Fatal(err)
				}
				return community, row.ID
			}
			removedFrom, removed := install()
			deletedServer, orphan := install()
			turnedOff, disabled := install()
			list := func(token string) (map[id.ID]uint64, map[id.ID]uint64) {
				t.Helper()
				document, _ := cborx.Marshal([]any{[]any{uint64(10)}, []any{uint64(1)}, []any{uint64(1)}, deps.Instance.InstanceID, deps.Instance.Generation, "x", uint64(0), []any{uint64(0)}, uint64(1), id.New(), make([]byte, 32)})
				c, err := client.New(client.Config{BaseURL: "https://example.invalid", InstanceID: deps.Instance.InstanceID,
					HTTPClient: &http.Client{Transport: handlerTransport(func(w http.ResponseWriter, r *http.Request) {
						if r.URL.Path == "/v1/instance" {
							w.Header().Set("Content-Type", "application/cbor")
							_, _ = w.Write(document)
							return
						}
						h.ServeHTTP(w, r)
					})}})
				if err != nil {
					t.Fatal(err)
				}
				if _, err := c.Discover(ctx); err != nil {
					t.Fatal(err)
				}
				runtime, err := c.Runtime(token)
				if err != nil {
					t.Fatal(err)
				}
				live, err := runtime.ListInstallations(ctx)
				if err != nil {
					t.Fatal(err)
				}
				states, times := map[id.ID]uint64{}, map[id.ID]uint64{}
				_, err = runtime.EachRemovedInstallation(ctx, func(x client.RemovedInstallation) { times[x.ID] = x.RemovedAt })
				if err != nil && !errors.Is(err, client.ErrNoRemovedList) {
					t.Fatal(err)
				}
				for _, x := range live {
					states[x.ID] = x.State
				}
				return states, times
			}
			live, gone := list(token)
			if len(live) != 3 || len(gone) != 0 {
				t.Fatalf("before: %d listed, %d removed; want 3 and none", len(live), len(gone))
			}
			state := func(method, path string, want int) {
				t.Helper()
				body, _ := cborx.Marshal([]any{id.New(), uint64(1)})
				if rec := doBotCBOR(h, method, path, body, "Bearer "+humanToken); rec.Code != want {
					t.Fatalf("%s = %d (%x), want %d", method, rec.Code, rec.Body.Bytes(), want)
				}
			}
			state(http.MethodDelete, "/v1/communities/"+removedFrom.String()+"/bot", http.StatusNoContent)
			state(http.MethodPost, "/v1/communities/"+turnedOff.String()+"/bot/disable", http.StatusOK)
			if err := deps.Repo.SoftDeleteCommunity(ctx, deletedServer, now+5); err != nil {
				t.Fatal(err)
			}
			live, gone = list(token)
			if len(live) != 1 || live[disabled] != uint64(store.BotInstallationDisabled) {
				t.Errorf("listed after: %v, want the disabled one alone", live)
			}
			if len(gone) != 2 || gone[removed] != uint64(now) || gone[orphan] != uint64(now)+5 {
				t.Errorf("removed after: %v, want the removed one and the deleted server's", gone)
			}
			if live, gone := list(otherToken); len(live) != 0 || len(gone) != 0 {
				t.Errorf("another Bot's credential sees %v and %v, want nothing", live, gone)
			}
			// The id and the time, nothing else; and nothing for a credential that is none.
			rec := doBotCBOR(h, http.MethodGet, "/v1/bot-runtime/installations?removed=1", nil, "Bearer "+token)
			var rows [][]any
			if err := cborx.Unmarshal(rec.Body.Bytes(), &rows); err != nil || len(rows) != 2 || len(rows[0]) != 2 || len(rows[1]) != 2 {
				t.Errorf("answer = %v, %v; want two pairs", rows, err)
			}
			for _, community := range []id.ID{removedFrom, deletedServer} {
				if bytes.Contains(rec.Body.Bytes(), community[:]) {
					t.Error("the answer names the server")
				}
			}
			for _, bearer := range []string{"", "Bearer " + humanToken} {
				if rec := doBotCBOR(h, http.MethodGet, "/v1/bot-runtime/installations?removed=1", nil, bearer); rec.Code != http.StatusUnauthorized {
					t.Errorf("without the Bot's credential = %d, want 401", rec.Code)
				}
			}
			// A Bot that does not ask gets the list as before.
			rec = doBotCBOR(h, http.MethodGet, "/v1/bot-runtime/installations", nil, "Bearer "+token)
			if err := cborx.Unmarshal(rec.Body.Bytes(), &rows); err != nil || len(rows) != 1 || len(rows[0]) != 8 {
				t.Errorf("an older Bot's list = %v, %v; want one installation of eight fields", rows, err)
			}
		})
	}
}

// handlerTransport answers a client's requests from a handler.
type handlerTransport http.HandlerFunc

func (h handlerTransport) RoundTrip(r *http.Request) (*http.Response, error) {
	rec := httptest.NewRecorder()
	h(rec, r.WithContext(context.WithoutCancel(r.Context())))
	res := rec.Result()
	res.Request = r
	return res, nil
}
