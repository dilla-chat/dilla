package ops_test

import (
	"bytes"
	"context"
	"errors"
	"log/slog"
	"reflect"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/ops"
	"github.com/dilla-chat/dilla/internal/store"
)

// onBothEngines runs test on SQLite and, in CI's service container, on Postgres.
func onBothEngines(t *testing.T, test func(t *testing.T, h *opsHarness)) {
	t.Run("sqlite", func(t *testing.T) { test(t, newOpsHarness(t)) })
	t.Run("postgres", func(t *testing.T) { test(t, newPostgresOpsHarness(t)) })
}

// passOf is a pass over h's accounts, with the log and the notices it gives.
func passOf(h *opsHarness, repo store.Repository) (pass *ops.DeletionPass, log *bytes.Buffer, told map[id.ID][]id.ID) {
	log, told = &bytes.Buffer{}, map[id.ID][]id.ID{}
	return &ops.DeletionPass{Repo: repo, Log: slog.New(slog.NewTextHandler(log, nil)),
		Deleted: func(_ context.Context, user id.ID, res ops.DeleteAccountResult) {
			told[user] = append(told[user], res.Communities...)
		},
	}, log, told
}

// deleteAs060 deletes the account as DELETE /v1/accounts/me did up to server 0.6.0: the devices and the sessions go, and
// the password, the authenticator and the memberships stay.
func deleteAs060(t *testing.T, h *opsHarness, user id.ID, at int64) {
	t.Helper()
	if _, err := ops.RevokeAllDevices(t.Context(), h.Repo, user, at); err != nil {
		t.Fatalf("RevokeAllDevices: %v", err)
	}
	if err := errors.Join(h.Repo.TombstoneUser(t.Context(), user, at), h.Repo.SetUserDisabled(t.Context(), user, &at)); err != nil {
		t.Fatalf("the deletion of 0.6.0: %v", err)
	}
}

func unfinished(t *testing.T, h *opsHarness) []id.ID {
	t.Helper()
	ids, err := h.Repo.ListUnfinishedDeletions(t.Context(), h.Clock.Now().Unix(), id.ID{}, 1000)
	if err != nil {
		t.Fatalf("ListUnfinishedDeletions: %v", err)
	}
	return ids
}

// An account deleted by server 0.6.0 is finished by one pass, right at the start. After that the pass never reads it
// again, and the live person beside it keeps everything.
func TestThePassFinishesAnAccountThat060Deleted(t *testing.T) {
	onBothEngines(t, func(t *testing.T, h *opsHarness) {
		l := seedLeaver(t, h)
		seedHome(t, h, l.id).settle(t, h, l.id, true) // 0.6.0 let an owner go too
		deleted := h.Clock.Now().Unix()
		deleteAs060(t, h, l.id, deleted)
		h.Clock.Advance(30 * 24 * time.Hour)
		if before := l.account(t, h); len(before.Secrets) == 0 || len(before.Communities) != 3 || before.AdminInvites == 0 {
			t.Fatalf("the account has nothing left to finish: %+v", before)
		}

		pass, log, told := passOf(h, h.Repo)
		pass.Step(t.Context(), h.Clock.Now())

		after := l.account(t, h)
		if len(after.Secrets) != 0 || len(after.Communities) != 0 || len(after.Held) != 0 || after.AdminInvites != 0 || after.DeleteRows != 1 {
			t.Errorf("not finished: %+v", after)
		}
		if *after.User.DeletedAt != deleted {
			t.Errorf("deleted_at moved from %d to %d", deleted, *after.User.DeletedAt)
		}
		if len(told[l.id]) != 3 {
			t.Errorf("told of the end of %d memberships, want 3", len(told[l.id]))
		}
		if left := unfinished(t, h); len(left) != 0 {
			t.Errorf("%d accounts are still to be finished", len(left))
		}
		if u, err := h.Repo.GetUser(t.Context(), l.otherOwner); err != nil || u.DeletedAt != nil {
			t.Errorf("the pass touched a live account (%v)", err)
		}

		// A finished account costs nothing, also when something is put there by hand.
		if err := h.Repo.PutPasswordCredential(t.Context(), l.id, "phc", 1); err != nil {
			t.Fatal(err)
		}
		h.Clock.Advance(2 * time.Hour)
		pass.Step(t.Context(), h.Clock.Now())
		if a := l.account(t, h); len(a.Secrets) == 0 {
			t.Error("the pass looked at a finished account again")
		}
		if log.Len() != 0 {
			t.Errorf("the pass logged: %s", log)
		}
	})
}

// A request that was under way during the deletion can leave a row. The pass waits an hour, so that it comes after the
// last of them.
func TestThePassTakesWhatALateRequestLeft(t *testing.T) {
	onBothEngines(t, func(t *testing.T, h *opsHarness) {
		l := seedLeaver(t, h)
		if _, err := ops.DeleteAccount(t.Context(), h.Repo, l.id, h.Clock.Now().Unix(), ops.DeleteAccountOptions{}); err != nil {
			t.Fatalf("DeleteAccount: %v", err)
		}
		if err := h.Repo.PutPasswordCredential(t.Context(), l.id, "phc", 1); err != nil {
			t.Fatal(err)
		}
		pass, _, _ := passOf(h, h.Repo)
		secrets := func() int { return len(l.account(t, h).Secrets) }

		pass.Step(t.Context(), h.Clock.Now())
		if secrets() == 0 || len(unfinished(t, h)) != 1 {
			t.Error("the pass came to an account that was deleted just now")
		}
		h.Clock.Advance(59 * time.Minute)
		pass.Step(t.Context(), h.Clock.Now())
		if secrets() == 0 {
			t.Error("a pass ran within the hour")
		}
		h.Clock.Advance(time.Minute)
		pass.Step(t.Context(), h.Clock.Now())
		if secrets() != 0 || len(unfinished(t, h)) != 0 {
			t.Error("the hour is over and the account is not finished")
		}
	})
}

// refusesOne fails the deletion of one account.
type refusesOne struct {
	store.Repository
	user *id.ID // nil: none any more
}

func (r refusesOne) Tx(ctx context.Context, fn func(store.Repository) error) error {
	return r.Repository.Tx(ctx, func(tx store.Repository) error { return fn(refusesOne{tx, r.user}) })
}

func (r refusesOne) LockUser(ctx context.Context, user id.ID) error {
	if r.user != nil && *r.user == user {
		return errors.New("refused")
	}
	return r.Repository.LockUser(ctx, user)
}

// The tick finishes a few accounts at a time and goes on at the next one. An account that cannot be finished is logged by
// its id, does not hold up the others, and is tried again an hour later.
func TestThePassGoesInStepsAndPastAFailure(t *testing.T) {
	onBothEngines(t, func(t *testing.T, h *opsHarness) {
		const accounts = 45
		var users []id.ID
		at := h.Clock.Now().Unix()
		for range accounts {
			u := store.UserRow{ID: id.New(), UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: at}
			u.Username = "gone-" + u.ID.String()
			if err := errors.Join(h.Repo.CreateUser(t.Context(), u), h.Repo.TombstoneUser(t.Context(), u.ID, at)); err != nil {
				t.Fatal(err)
			}
			users = append(users, u.ID)
		}
		slices.SortFunc(users, func(a, b id.ID) int { return bytes.Compare(a[:], b[:]) })
		stuck := users[0]
		pass, log, _ := passOf(h, refusesOne{h.Repo, &stuck})
		h.Clock.Advance(time.Hour)

		for i, want := range []int{accounts - 19, accounts - 39, 1, 1} {
			pass.Step(t.Context(), h.Clock.Now())
			if got := len(unfinished(t, h)); got != want {
				t.Fatalf("after step %d there are %d left, want %d", i+1, got, want)
			}
		}
		if n := strings.Count(log.String(), "finishing a deleted account failed"); n != 1 || !strings.Contains(log.String(), stuck.String()) {
			t.Errorf("the failure is logged %d times, want once and with the id:\n%s", n, log)
		}

		pass.Repo = h.Repo
		h.Clock.Advance(time.Hour)
		pass.Step(t.Context(), h.Clock.Now())
		if left := unfinished(t, h); len(left) != 0 {
			t.Errorf("an hour later %d are left", len(left))
		}
	})
}

// A Bot's account goes with its installation, and a live account cannot be marked.
func TestThePassLeavesBotsAndLiveAccountsAlone(t *testing.T) {
	onBothEngines(t, func(t *testing.T, h *opsHarness) {
		at := h.Clock.Now().Unix()
		row := func(kind uint8) id.ID {
			u := store.UserRow{ID: id.New(), Kind: kind, UMKPub: make([]byte, 32), SSKPub: make([]byte, 32), SigUMKSSK: make([]byte, 64), Created: at}
			u.Username = "u-" + u.ID.String()
			if err := h.Repo.CreateUser(t.Context(), u); err != nil {
				t.Fatal(err)
			}
			return u.ID
		}
		bot, live := row(1), row(0)
		if err := h.Repo.TombstoneUser(t.Context(), bot, at); err != nil {
			t.Fatal(err)
		}
		if left := unfinished(t, h); len(left) != 0 {
			t.Errorf("%d accounts to finish, want none", len(left))
		}
		if err := h.Repo.SetDeletionFinished(t.Context(), live, at); !errors.Is(err, store.ErrNotFound) {
			t.Errorf("marking a live account = %v, want ErrNotFound", err)
		}
	})
}

// listsALivePerson is a store whose list of accounts to finish is wrong.
type listsALivePerson struct {
	store.Repository
	user id.ID
}

func (r listsALivePerson) ListUnfinishedDeletions(context.Context, int64, id.ID, int64) ([]id.ID, error) {
	return []id.ID{r.user}, nil
}

// The pass asks nobody, so it must not depend on its list alone: a live account that gets into it keeps everything.
func TestThePassDeletesNoLiveAccount(t *testing.T) {
	onBothEngines(t, func(t *testing.T, h *opsHarness) {
		l := seedLeaver(t, h)
		before := l.account(t, h)
		pass, log, told := passOf(h, listsALivePerson{h.Repo, l.id})
		pass.Step(t.Context(), h.Clock.Now())
		if after := l.account(t, h); !reflect.DeepEqual(after, before) {
			t.Errorf("the pass changed a live account: deleted %v, %d sessions, %d communities",
				after.User.DeletedAt != nil, after.Sessions, len(after.Communities))
		}
		if len(told) != 0 {
			t.Error("the others heard that a live person left")
		}
		if n := strings.Count(log.String(), "finishing a deleted account failed"); n != 1 {
			t.Errorf("the mistake is logged %d times, want once", n)
		}
	})
}
