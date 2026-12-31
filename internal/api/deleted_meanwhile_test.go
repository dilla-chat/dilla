package api_test

import (
	"context"
	"log/slog"
	"net/http"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/api"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// deletedMeanwhile deletes the account after the next request's checks and before it writes.
func deletedMeanwhile(t *testing.T, e *env, hook *beforeTx, user id.ID) {
	t.Helper()
	hook.arm(func() {
		if _, err := ops.DeleteAccount(context.Background(), e.Repo, user, e.Clk.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
			t.Errorf("DeleteAccount: %v", err)
		}
	})
}

// TestNoDirectMessageOpensWithAnAccountThatIsGone: neither with somebody whose account was deleted while the request was
// under way, nor by them. Nothing of it is left.
func TestNoDirectMessageOpensWithAnAccountThatIsGone(t *testing.T) {
	for name, c := range map[string]struct {
		callerGoes, group bool
		status            int
		code              string
	}{
		"a pair, the other goes":   {status: http.StatusForbidden, code: "E_FORBIDDEN"},
		"a pair, the caller goes":  {callerGoes: true, status: http.StatusUnauthorized, code: "E_UNAUTHENTICATED"},
		"a group, one of it goes":  {group: true, status: http.StatusForbidden, code: "E_FORBIDDEN"},
		"a group, the caller goes": {group: true, callerGoes: true, status: http.StatusUnauthorized, code: "E_UNAUTHENTICATED"},
	} {
		t.Run(name, func(t *testing.T) {
			e := newEnv(t)
			hook := &beforeTx{Repository: e.Repo}
			api.NewDMs(hook, &recordingDS{}, e.Clk, id.New(), 10, slog.New(slog.DiscardHandler)).Register(e.Mux)
			caller, tok := e.NewUser("caller")
			other, _ := e.NewUser("other")
			third, _ := e.NewUser("third")
			with, goes := []id.ID{other}, other
			if c.group {
				with = append(with, third)
			}
			if c.callerGoes {
				goes = caller
			}
			deletedMeanwhile(t, e, hook, goes)
			if status, body := e.Do(http.MethodPost, "/v1/dms", tok, []any{with}); status != c.status || e.ErrCode(body) != c.code {
				t.Errorf("answered %d (%x), want %d %s", status, body, c.status, c.code)
			}
			for _, u := range []id.ID{caller, other, third} {
				if list, err := e.Repo.ListChannelsForUser(t.Context(), u); err != nil || len(list) != 0 {
					t.Errorf("a conversation is left (%d, %v)", len(list), err)
				}
			}
		})
	}
}

// midDeletion calls run inside the deletion, when the person's rows are gone and nothing is committed.
type midDeletion struct {
	store.Repository
	run func()
}

func (r midDeletion) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(midDeletion{tx, r.run}) })
}

func (r midDeletion) DeletePersonalTraces(ctx context.Context, user id.ID) (int64, error) {
	r.run()
	return r.Repository.DeletePersonalTraces(ctx, user)
}

// TestADirectMessageWaitsForADeletionThatIsUnderWay: the request sees a live account in every read until it has to wait.
func TestADirectMessageWaitsForADeletionThatIsUnderWay(t *testing.T) {
	for engine, repo := range policyEngines(t) {
		t.Run(engine, func(t *testing.T) {
			e := newEnvOn(t, repo)
			api.NewDMs(repo, &recordingDS{}, e.Clk, id.New(), 10, slog.New(slog.DiscardHandler)).Register(e.Mux)
			caller, tok := e.NewUser("caller")
			gone, _ := e.NewUser("gone")
			status := make(chan int, 1)
			deletion := midDeletion{repo, func() {
				ended := make(chan struct{})
				go func() {
					defer close(ended)
					got, _ := e.Do(http.MethodPost, "/v1/dms", tok, []any{[]id.ID{gone}})
					status <- got
				}()
				select {
				case <-ended: // nothing held it back
				case <-time.After(time.Second): // it waits for the deletion
				}
			}}
			if _, err := ops.DeleteAccount(t.Context(), deletion, gone, e.Clk.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
				t.Fatalf("DeleteAccount: %v", err)
			}
			if got := <-status; got != http.StatusForbidden {
				t.Errorf("answered %d, want 403", got)
			}
			if list, err := repo.ListChannelsForUser(t.Context(), caller); err != nil || len(list) != 0 {
				t.Errorf("a conversation is left (%d, %v)", len(list), err)
			}
		})
	}
}

func TestNobodyWhoIsGoneIsAddedToAGroupDM(t *testing.T) {
	for name, callerGoes := range map[string]bool{"the one added goes": false, "the caller goes": true} {
		t.Run(name, func(t *testing.T) {
			e, dsvc := dmEnv(t)
			hook := &beforeTx{Repository: e.Repo}
			api.NewChannels(hook, dsvc, e.Clk, 10, slog.New(slog.DiscardHandler)).RegisterMembers(e.Mux)
			caller, tok := e.NewUser("caller")
			b, _ := e.NewUser("b")
			c, _ := e.NewUser("c")
			added, _ := e.NewUser("added")
			group, status := openDM(t, e, tok, b, c)
			if status != http.StatusCreated {
				t.Fatalf("the group = %d", status)
			}
			goes, want, code := added, http.StatusForbidden, "E_FORBIDDEN"
			if callerGoes {
				goes, want, code = caller, http.StatusUnauthorized, "E_UNAUTHENTICATED"
			}
			deletedMeanwhile(t, e, hook, goes)
			path := "/v1/channels/" + group.String() + "/members/" + added.String()
			if status, body := e.Do(http.MethodPut, path, tok, nil); status != want || e.ErrCode(body) != code {
				t.Errorf("answered %d (%x), want %d %s", status, body, want, code)
			}
			if members, err := e.Repo.ListChannelMembers(t.Context(), group); err != nil || len(members) != 3 {
				t.Errorf("the group has %d members (%v), want the 3 it had", len(members), err)
			}
		})
	}
}

// TestADeletedAdminMakesNoInvite: the deletion revokes the admin invites it finds, so none may come after it.
func TestADeletedAdminMakesNoInvite(t *testing.T) {
	e := newEnv(t)
	hook := &beforeTx{Repository: e.Repo}
	log := slog.New(slog.DiscardHandler)
	api.NewCommunities(e.Repo, e.DS, e.Clk, log).Register(e.Mux)
	api.NewInvites(hook, e.Clk, "https://dilla.example", log).Register(e.Mux)
	_, ownerTok := e.NewUser("owner")
	community := createCommunity(t, e, ownerTok)
	admin, tok := newInstanceAdmin(t, e)
	if status, _ := join(e, community, tok, nil); status != http.StatusOK {
		t.Fatalf("the join = %d", status)
	}
	path := "/v1/communities/" + community.String() + "/invites"
	body := []any{uint64(1), uint64(3600), uint64(1)}
	if status, answer := e.Do(http.MethodPost, path, tok, body); status != http.StatusCreated {
		t.Fatalf("the control = %d (%x), want 201", status, answer)
	}
	deletedMeanwhile(t, e, hook, admin)
	if status, answer := e.Do(http.MethodPost, path, tok, body); status != http.StatusUnauthorized || e.ErrCode(answer) != "E_UNAUTHENTICATED" {
		t.Errorf("answered %d (%x), want 401 E_UNAUTHENTICATED", status, answer)
	}
	invites, err := e.Repo.ListInvites(t.Context(), nil)
	if err != nil || len(invites) != 1 || invites[0].RevokedAt == nil {
		t.Errorf("%d invites (%v), want the first one, revoked", len(invites), err)
	}
}
