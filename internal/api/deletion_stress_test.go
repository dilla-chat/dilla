package api_test

import (
	"bytes"
	"context"
	"log/slog"
	"math/rand/v2"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// People delete their accounts while they, their friends and the owners of their servers do something that names them.
// Two transactions that take the same rows in different orders wait for each other, and Postgres ends one of them with
// 40P01. The order that keeps that from happening is written at ops.deleteAccount. SQLite has one writer, so it is left
// out here.
func TestDeletionsAmongOtherRequestsNeverDeadlock(t *testing.T) {
	const (
		howLong = 3 * time.Second
		atMost  = time.Minute // on a slow machine, until every request below has got through once
		people  = 4           // deleted at the same time
	)
	dsn := os.Getenv("DILLA_TEST_PG")
	if dsn == "" {
		t.Skip("DILLA_TEST_PG is unset: Postgres tests run in CI's service container")
	}
	server, err := url.Parse(dsn)
	if err != nil {
		t.Fatalf("DILLA_TEST_PG is not a URL: %v", err)
	}
	query := server.Query()
	query.Set("synchronous_commit", "off") // many more turns in the same time, and the locks are the same
	server.RawQuery = query.Encode()
	repo := postgresRepo(t, server.String(), 24)
	e := newEnvOn(t, repo)
	var logs bytes.Buffer // slog writes one record at a time
	log := slog.New(slog.NewTextHandler(&logs, nil))
	api.NewCommunities(repo, e.DS, e.Clk, log).Register(e.Mux)
	api.NewBans(repo, e.DS, e.Clk, log).Register(e.Mux)
	api.NewDMs(repo, e.DS, e.Clk, id.New(), 10, log).Register(e.Mux)
	channels := api.NewChannels(repo, e.DS, e.Clk, 10, log)
	channels.Register(e.Mux)
	channels.RegisterMembers(e.Mux)
	api.NewInvites(repo, e.Clk, "https://dilla.example", log).Register(e.Mux)
	now := e.Clk.Now().Unix()

	_, owner := e.NewUser("owner")
	friend, friendToken := e.NewUser("friend")
	_, other := e.NewUser("other")

	type leaver struct {
		id    id.ID
		token string
		own   id.ID // the server this person owns
	}
	var worked sync.Map // name of a request to whether it has got through
	missing := func() (names []string) {
		worked.Range(func(name, ok any) bool {
			if !ok.(bool) {
				names = append(names, name.(string))
			}
			return true
		})
		return names
	}
	began, deletions := time.Now(), 0
	for ; !t.Failed() && (time.Since(began) < howLong || len(missing()) > 0 && time.Since(began) < atMost); deletions += people {
		left, banned, joined := createCommunity(t, e, owner), createCommunity(t, e, owner), createCommunity(t, e, owner)
		group, status := openDM(t, e, friendToken, friend, e.sess[other].UserID, e.sess[owner].UserID)
		if status != http.StatusCreated {
			t.Fatalf("the group DM = %d", status)
		}
		leavers := make([]leaver, people)
		for i := range leavers {
			l := &leavers[i]
			l.id = id.New()
			l.token = l.id.String()
			row, device := newAPITestUser(l.id, "leaver", now), newAPITestDevice(id.New(), l.id, now)
			row.Flags = store.UserFlagInstanceAdmin
			if err := repo.CreateUser(t.Context(), row); err != nil {
				t.Fatalf("CreateUser: %v", err)
			}
			if err := repo.CreateDevice(t.Context(), device); err != nil {
				t.Fatalf("CreateDevice: %v", err)
			}
			e.signIn(l.token, l.id, device.ID)
			l.own = createCommunity(t, e, l.token)
			for _, c := range []id.ID{left, banned} {
				if status, body := join(e, c, l.token, nil); status != http.StatusOK {
					t.Fatalf("join = %d (%x)", status, body)
				}
			}
		}

		start := make(chan struct{})
		var all sync.WaitGroup
		// The person's requests are refused after the deletion, so that one comes a little later than most of them.
		run := func(earliest, latest time.Duration, work func()) {
			after := earliest + rand.N(latest-earliest)
			all.Go(func() {
				<-start
				time.Sleep(after)
				work()
			})
		}
		send := func(name, method, path, token string, body ...any) {
			encoded, err := cborx.Marshal(body)
			if err != nil {
				t.Fatal(err)
			}
			r := httptest.NewRequestWithContext(context.Background(), method, path, bytes.NewReader(encoded))
			r.Header.Set("Content-Type", "application/cbor")
			r.Header.Set("Authorization", "Bearer "+token)
			worked.LoadOrStore(name, false)
			run(0, 20*time.Millisecond, func() {
				w := httptest.NewRecorder()
				e.Srv.Config.Handler.ServeHTTP(w, r)
				if w.Code >= http.StatusInternalServerError {
					t.Errorf("%s = %d", name, w.Code)
				}
				if w.Code/100 == 2 {
					worked.Store(name, true)
				}
			})
		}
		for i, l := range leavers {
			next := leavers[(i+1)%people].id
			run(5*time.Millisecond, 50*time.Millisecond, func() {
				if _, err := ops.DeleteAccount(context.Background(), repo, l.id, now, ops.DeleteAccountOptions{LeaveOwned: true}); err != nil {
					t.Errorf("DeleteAccount: %v", err)
				}
			})
			if i == 0 {
				run(5*time.Millisecond, 50*time.Millisecond, func() {
					if _, err := ops.RevokeAllDevices(context.Background(), repo, l.id, now); err != nil {
						t.Errorf("RevokeAllDevices: %v", err)
					}
				})
			}
			at := func(community id.ID, rest string) string { return "/v1/communities/" + community.String() + rest }
			send("join", http.MethodPost, at(joined, "/join"), l.token, nil)
			send("leave", http.MethodPost, at(left, "/leave"), l.token)
			send("kick", http.MethodDelete, at(left, "/members/"+l.id.String()), owner)
			send("ban", http.MethodPut, at(banned, "/bans/"+l.id.String()), owner, "spam", nil)
			send("new server", http.MethodPost, "/v1/communities", l.token, "c", []byte("{}"), uint64(0), uint64(0))
			send("admin invite", http.MethodPost, at(l.own, "/invites"), l.token, uint64(1), uint64(3600), uint64(1))
			send("DM to", http.MethodPost, "/v1/dms", friendToken, []id.ID{l.id})
			send("DM from", http.MethodPost, "/v1/dms", l.token, []id.ID{friend})
			send("DM among them", http.MethodPost, "/v1/dms", l.token, []id.ID{next})
			send("group DM", http.MethodPost, "/v1/dms", l.token, []id.ID{friend, next})
			send("added to a group DM", http.MethodPut, "/v1/channels/"+group.String()+"/members/"+l.id.String(), friendToken)
		}
		close(start)
		all.Wait()

		for _, l := range leavers {
			in, err := repo.ListCommunitiesForUser(t.Context(), l.id)
			if err != nil || len(in) != 0 {
				t.Errorf("a deleted account is in %d servers (%v)", len(in), err)
			}
			invites, err := repo.ListInvites(t.Context(), &l.own)
			if err != nil {
				t.Fatal(err)
			}
			for _, invite := range invites {
				if invite.GrantsAdmin == 1 && invite.RevokedAt == nil {
					t.Error("an admin invite of a deleted account is live")
				}
			}
		}
	}
	if strings.Contains(logs.String(), "40P01") {
		t.Errorf("Postgres ended a deadlock:\n%s", logs.String())
	}
	if names := missing(); len(names) > 0 {
		t.Errorf("in %d deletions these never got through, so nothing was raced: %q", deletions, names)
	}
	t.Logf("%d deletions", deletions)
}
