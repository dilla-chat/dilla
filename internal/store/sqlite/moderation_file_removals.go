package sqlite

import (
	"context"
	"errors"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

var fileRemovals = removalFeed{
	maxProof:     446,
	newHead:      `INSERT INTO moderation_file_removal_heads(group_id,revision) VALUES(?,0) ON CONFLICT(group_id) DO NOTHING`,
	nextRevision: `UPDATE moderation_file_removal_heads SET revision=revision+1 WHERE group_id=? RETURNING revision`,
	insert:       `INSERT INTO moderation_file_removals(` + removalColumns + `) VALUES(?,?,?,?,?,?,?,?,?)`,
	request:      `SELECT ` + removalColumns + ` FROM moderation_file_removals WHERE group_id=? AND request_id=?`,
	anyGroup:     `SELECT ` + removalColumns + ` FROM moderation_file_removals WHERE request_id=?`,
	page:         `SELECT ` + removalColumns + ` FROM moderation_file_removals WHERE group_id=? AND revision>? ORDER BY revision LIMIT ?`,
}

func (r *Repo) AcceptModerationFileRemoval(ctx context.Context, v store.ModerationRemovalRow) (store.ModerationRemovalRow, error) {
	if !r.inTx {
		return store.ModerationRemovalRow{}, errors.New("store: accepting a file removal requires a transaction")
	}
	if !fileRemovals.valid(v) {
		return store.ModerationRemovalRow{}, store.ErrConflict
	}
	return r.appendRemoval(ctx, fileRemovals, v)
}

func (r *Repo) GetModerationFileRemoval(ctx context.Context, groupID, requestID id.ID) (store.ModerationRemovalRow, error) {
	return r.removalByRequest(ctx, fileRemovals, groupID, requestID)
}

func (r *Repo) GetModerationFileRemovalByRequest(ctx context.Context, requestID id.ID) (store.ModerationRemovalRow, error) {
	return r.removalInAnyGroup(ctx, fileRemovals, requestID)
}

func (r *Repo) ListModerationFileRemovals(ctx context.Context, groupID id.ID, after uint64, limit int32) (store.ModerationRemovalPage, error) {
	return r.listRemovals(ctx, fileRemovals, groupID, after, limit)
}
