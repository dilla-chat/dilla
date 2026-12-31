package postgres

import (
	"context"
	"database/sql"
	"errors"
	"math"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// removalFeed is one feed of signed removals: its statements and the longest proof it takes. The removals of messages
// and those of files are two feeds of the same shape, each with revisions of its own. A request is looked up in its
// group, or with anyGroup on the whole instance.
type removalFeed struct {
	maxProof                                               int
	newHead, nextRevision, insert, request, anyGroup, page string
}

const removalColumns = `request_id,action_id,community_id,group_id,target_seq,revision,proof,signature,accepted_at`

var messageRemovals = removalFeed{
	maxProof:     105,
	newHead:      `INSERT INTO moderation_removal_heads(group_id,revision) VALUES($1,0) ON CONFLICT(group_id) DO NOTHING`,
	nextRevision: `UPDATE moderation_removal_heads SET revision=revision+1 WHERE group_id=$1 RETURNING revision`,
	insert:       `INSERT INTO moderation_removals(` + removalColumns + `) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)`,
	request:      `SELECT ` + removalColumns + ` FROM moderation_removals WHERE group_id=$1 AND request_id=$2`,
	anyGroup:     `SELECT ` + removalColumns + ` FROM moderation_removals WHERE request_id=$1`,
	page:         `SELECT ` + removalColumns + ` FROM moderation_removals WHERE group_id=$1 AND revision>$2 ORDER BY revision LIMIT $3`,
}

func (f removalFeed) valid(v store.ModerationRemovalRow) bool {
	return !v.RequestID.IsZero() && !v.ActionID.IsZero() && !v.CommunityID.IsZero() && !v.GroupID.IsZero() &&
		v.TargetSequence > 0 && v.TargetSequence <= math.MaxInt64 && v.Revision == 0 &&
		len(v.Proof) > 0 && len(v.Proof) <= f.maxProof && len(v.Signature) == 64 && v.AcceptedAt >= 0
}

// appendRemoval writes v to its group's feed at the feed's next revision, which the answer carries.
func (r *Repo) appendRemoval(ctx context.Context, feed removalFeed, v store.ModerationRemovalRow) (store.ModerationRemovalRow, error) {
	if _, err := r.tx.ExecContext(ctx, feed.newHead, v.GroupID); err != nil {
		return store.ModerationRemovalRow{}, err
	}
	if err := r.tx.QueryRowContext(ctx, feed.nextRevision, v.GroupID).Scan(&v.Revision); err != nil {
		return store.ModerationRemovalRow{}, wrap(err)
	}
	if _, err := r.tx.ExecContext(ctx, feed.insert,
		v.RequestID, v.ActionID, v.CommunityID, v.GroupID, int64(v.TargetSequence), int64(v.Revision), v.Proof, v.Signature, v.AcceptedAt); err != nil {
		return store.ModerationRemovalRow{}, wrap(err)
	}
	return v, nil
}

// removalReader is the transaction inside one, and the read handle outside.
func (r *Repo) removalReader() interface {
	QueryRowContext(context.Context, string, ...any) *sql.Row
	QueryContext(context.Context, string, ...any) (*sql.Rows, error)
} {
	if r.tx != nil {
		return r.tx
	}
	return r.db
}

func (r *Repo) removalByRequest(ctx context.Context, feed removalFeed, groupID, requestID id.ID) (store.ModerationRemovalRow, error) {
	return scanModerationRemoval(r.removalReader().QueryRowContext(ctx, feed.request, groupID, requestID))
}

func (r *Repo) AcceptModerationRemoval(ctx context.Context, v store.ModerationRemovalRow) (store.ModerationRemovalRow, error) {
	if !r.inTx {
		return store.ModerationRemovalRow{}, errors.New("store: accepting a moderation removal requires a transaction")
	}
	if !messageRemovals.valid(v) {
		return store.ModerationRemovalRow{}, store.ErrConflict
	}
	// A message is removed once. The tombstone says so while the message row is there; once that is pruned, only the
	// first removal does.
	if _, err := r.GetModerationRemovalOfMessage(ctx, v.GroupID, v.TargetSequence); err == nil {
		return store.ModerationRemovalRow{}, store.ErrNotFound
	} else if !errors.Is(err, store.ErrNotFound) {
		return store.ModerationRemovalRow{}, err
	}
	v, err := r.appendRemoval(ctx, messageRemovals, v)
	if err != nil {
		return store.ModerationRemovalRow{}, err
	}
	result, err := r.tx.ExecContext(ctx, `UPDATE mls_app_messages SET blob=NULL,deleted_at=$1 WHERE group_id=$2 AND seq=$3 AND deleted_at IS NULL`, v.AcceptedAt, v.GroupID, int64(v.TargetSequence))
	if err != nil {
		return store.ModerationRemovalRow{}, err
	}
	n, err := result.RowsAffected()
	if err != nil {
		return store.ModerationRemovalRow{}, err
	}
	if n == 1 {
		return v, nil
	}
	// Nothing to tombstone: the target was pruned, which its fingerprint row outlives, or it is a tombstone already, or
	// it never was.
	var pruned bool
	if err := r.tx.QueryRowContext(ctx, `SELECT EXISTS(SELECT 1 FROM message_fingerprints WHERE group_id=$1 AND seq=$2) AND NOT EXISTS(SELECT 1 FROM mls_app_messages WHERE group_id=$3 AND seq=$4)`,
		v.GroupID, int64(v.TargetSequence), v.GroupID, int64(v.TargetSequence)).Scan(&pruned); err != nil {
		return store.ModerationRemovalRow{}, err
	}
	if !pruned {
		return store.ModerationRemovalRow{}, store.ErrNotFound
	}
	return v, nil
}

func scanModerationRemoval(row interface{ Scan(...any) error }) (store.ModerationRemovalRow, error) {
	var out store.ModerationRemovalRow
	var seq, rev int64
	err := row.Scan(&out.RequestID, &out.ActionID, &out.CommunityID, &out.GroupID, &seq, &rev, &out.Proof, &out.Signature, &out.AcceptedAt)
	if err != nil {
		return out, wrap(err)
	}
	if seq <= 0 || rev <= 0 {
		return store.ModerationRemovalRow{}, store.ErrConflict
	}
	out.TargetSequence, out.Revision = uint64(seq), uint64(rev)
	return out, nil
}

func (r *Repo) GetModerationRemoval(ctx context.Context, groupID, requestID id.ID) (store.ModerationRemovalRow, error) {
	return r.removalByRequest(ctx, messageRemovals, groupID, requestID)
}

func (r *Repo) GetModerationRemovalByRequest(ctx context.Context, requestID id.ID) (store.ModerationRemovalRow, error) {
	return r.removalInAnyGroup(ctx, messageRemovals, requestID)
}

func (r *Repo) removalInAnyGroup(ctx context.Context, feed removalFeed, requestID id.ID) (store.ModerationRemovalRow, error) {
	if requestID.IsZero() {
		return store.ModerationRemovalRow{}, store.ErrConflict
	}
	return scanModerationRemoval(r.removalReader().QueryRowContext(ctx, feed.anyGroup, requestID))
}

func (r *Repo) GetModerationRemovalOfMessage(ctx context.Context, groupID id.ID, seq uint64) (store.ModerationRemovalRow, error) {
	if groupID.IsZero() || seq == 0 || seq > math.MaxInt64 {
		return store.ModerationRemovalRow{}, store.ErrConflict
	}
	return scanModerationRemoval(r.removalReader().QueryRowContext(ctx, `SELECT `+removalColumns+` FROM moderation_removals WHERE group_id=$1 AND target_seq=$2`, groupID, int64(seq)))
}

func (r *Repo) ListModerationRemovals(ctx context.Context, groupID id.ID, after uint64, limit int32) (store.ModerationRemovalPage, error) {
	return r.listRemovals(ctx, messageRemovals, groupID, after, limit)
}

func (r *Repo) listRemovals(ctx context.Context, feed removalFeed, groupID id.ID, after uint64, limit int32) (out store.ModerationRemovalPage, retErr error) {
	if groupID.IsZero() || after > math.MaxInt64 || limit < 1 || limit > 250 {
		return out, store.ErrConflict
	}
	rows, err := r.removalReader().QueryContext(ctx, feed.page, groupID, int64(after), limit)
	if err != nil {
		return out, err
	}
	defer func() { retErr = errors.Join(retErr, wrap(rows.Close())) }()
	out.NextRevision = after
	for rows.Next() {
		v, err := scanModerationRemoval(rows)
		if err != nil {
			return store.ModerationRemovalPage{}, err
		}
		out.Rows = append(out.Rows, v)
		out.NextRevision = v.Revision
	}
	return out, rows.Err()
}
