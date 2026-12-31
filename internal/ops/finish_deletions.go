package ops

import (
	"context"
	"log/slog"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

const (
	// deletionSettles is how long after a deletion the pass comes to the account. What was under way then has ended.
	deletionSettles = time.Hour
	// deletionEvery is the time between two passes.
	deletionEvery = time.Hour
	// deletionStep is how many accounts one step finishes. The maintenance tick that runs it also closes dead connections.
	deletionStep = 20
)

// DeletionPass deletes what is still there of deleted accounts: a row that a request wrote while the deletion ran, and
// everything a server up to 0.6.0 left behind (the password, the authenticator, the memberships). It runs when the
// server starts and then every hour. Each account that it has been over is marked and not looked at again.
type DeletionPass struct {
	Repo store.Repository
	Log  *slog.Logger
	// Deleted is called with what was ended for an account, so that the others hear of it.
	Deleted func(ctx context.Context, user id.ID, res DeleteAccountResult)

	next  time.Time // when the next pass begins
	after id.ID     // the last account this pass has come to
}

// Step finishes the next few accounts, or does nothing when no pass is due. An account that fails is logged, does not
// hold up the ones after it, and is tried again in the next pass.
func (p *DeletionPass) Step(ctx context.Context, now time.Time) {
	if now.Before(p.next) {
		return
	}
	users, err := p.Repo.ListUnfinishedDeletions(ctx, now.Add(-deletionSettles).Unix(), p.after, deletionStep)
	if err != nil {
		p.Log.WarnContext(ctx, "listing the deleted accounts to finish failed", "err", err)
	}
	for _, user := range users {
		p.after = user
		if err := p.finish(ctx, user, now.Unix()); err != nil {
			p.Log.WarnContext(ctx, "finishing a deleted account failed", "user", user.String(), "err", err)
		}
	}
	if len(users) < deletionStep {
		p.next, p.after = now.Add(deletionEvery), id.ID{}
	}
}

func (p *DeletionPass) finish(ctx context.Context, user id.ID, now int64) error {
	// The account is gone already, so that it owns a community is no reason to keep the rest of it.
	res, err := DeleteAccount(ctx, p.Repo, user, now, DeleteAccountOptions{LeaveOwned: true, OnlyDeleted: true})
	if err != nil {
		return err
	}
	p.Deleted(ctx, user, res)
	return p.Repo.SetDeletionFinished(ctx, user, now)
}
