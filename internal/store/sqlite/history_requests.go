package sqlite

import (
	"context"
	"database/sql"
	"math"

	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
	"github.com/dilla-chat/dilla/internal/store/sqlite/sqlitedb"
)

// history_requests (Part C wave 4, task 20; store.HistoryRequests).

func (r *Repo) GetChannelMemberAdded(ctx context.Context, channelID, userID id.ID) (int64, error) {
	added, err := r.r.GetChannelMemberAdded(ctx, sqlitedb.GetChannelMemberAddedParams{ChannelID: channelID, UserID: userID})
	return added, wrap(err)
}

func (r *Repo) PutHistoryRequest(ctx context.Context, h store.HistoryRequestRow) (bool, error) {
	if h.JoinEpoch > math.MaxInt64 {
		return false, store.ErrConflict
	}
	n, err := r.w.PutHistoryRequest(ctx, sqlitedb.PutHistoryRequestParams{
		RequestID: h.RequestID, ChannelID: h.ChannelID, GroupID: h.GroupID, JoinerUser: h.JoinerUser,
		JoinerDevice: h.JoinerDevice, JoinEpoch: int64(h.JoinEpoch), MembershipAdded: h.MembershipAdded, Created: h.Created,
	})
	return n == 1, wrap(err)
}

func (r *Repo) GetHistoryRequest(ctx context.Context, requestID id.ID) (store.HistoryRequestRow, error) {
	row, err := r.r.GetHistoryRequest(ctx, sqlitedb.GetHistoryRequestParams{RequestID: requestID})
	if err != nil {
		return store.HistoryRequestRow{}, wrap(err)
	}
	return historyRequestRow(row), nil
}

func (r *Repo) ListJoinHistoryRequests(ctx context.Context, groupID id.ID, joinEpoch uint64) ([]store.HistoryRequestRow, error) {
	if joinEpoch > math.MaxInt64 {
		return nil, nil
	}
	rows, err := r.r.ListJoinHistoryRequests(ctx, sqlitedb.ListJoinHistoryRequestsParams{GroupID: groupID, JoinEpoch: int64(joinEpoch)})
	if err != nil {
		return nil, wrap(err)
	}
	return historyRequestRows(rows), nil
}

func (r *Repo) ListOpenHistoryRequests(ctx context.Context, now int64, after id.ID, limit int32) ([]store.HistoryRequestRow, error) {
	rows, err := r.r.ListOpenHistoryRequests(ctx, sqlitedb.ListOpenHistoryRequestsParams{
		After: after, Now: sql.NullInt64{Int64: now, Valid: true}, MaxRows: int64(limit),
	})
	if err != nil {
		return nil, wrap(err)
	}
	return historyRequestRows(rows), nil
}

func (r *Repo) ClaimHistoryRequest(ctx context.Context, requestID, user, device id.ID, now, expires int64) (bool, error) {
	n, err := r.w.ClaimHistoryRequest(ctx, sqlitedb.ClaimHistoryRequestParams{
		ClaimantUser: &user, ClaimantDevice: &device, Now: sql.NullInt64{Int64: now, Valid: true},
		ClaimExpires: sql.NullInt64{Int64: expires, Valid: true}, RequestID: requestID,
	})
	return n == 1, wrap(err)
}

func (r *Repo) FinishHistoryRequest(ctx context.Context, requestID, device id.ID, partsBytes uint64, now int64) (bool, error) {
	if partsBytes > math.MaxInt64 {
		return false, store.ErrConflict
	}
	n, err := r.w.FinishHistoryRequest(ctx, sqlitedb.FinishHistoryRequestParams{
		PartsBytes: sql.NullInt64{Int64: int64(partsBytes), Valid: true}, RequestID: requestID,
		ClaimantDevice: &device, Now: sql.NullInt64{Int64: now, Valid: true},
	})
	return n == 1, wrap(err)
}

func (r *Repo) CountLiveHistoryClaims(ctx context.Context, channelID id.ID, now int64) (int64, int64, error) {
	row, err := r.r.CountLiveHistoryClaims(ctx, sqlitedb.CountLiveHistoryClaimsParams{
		ChannelID: channelID, Now: sql.NullInt64{Int64: now, Valid: true},
	})
	return row.Claims, row.FirstExpiry, wrap(err)
}

func (r *Repo) HistoryShareUsage(ctx context.Context, channelID, user id.ID, since int64) (store.HistoryShareUsage, error) {
	row, err := r.r.HistoryShareUsage(ctx, sqlitedb.HistoryShareUsageParams{ChannelID: channelID, ClaimantUser: user, Since: since})
	if err != nil {
		return store.HistoryShareUsage{}, wrap(err)
	}
	return store.HistoryShareUsage{Shares: row.Shares, Bytes: row.Bytes, Oldest: row.Oldest}, nil
}

func (r *Repo) ExpireHistoryRequest(ctx context.Context, requestID id.ID) error {
	_, err := r.w.ExpireHistoryRequest(ctx, sqlitedb.ExpireHistoryRequestParams{RequestID: requestID})
	return wrap(err)
}

func (r *Repo) ExpireHistoryRequests(ctx context.Context, before int64) (int64, error) {
	n, err := r.w.ExpireHistoryRequests(ctx, sqlitedb.ExpireHistoryRequestsParams{Before: before})
	return n, wrap(err)
}

func (r *Repo) ListPendingHistoryRequests(ctx context.Context, after id.ID, limit int32) ([]store.HistoryRequestRow, error) {
	rows, err := r.r.ListPendingHistoryRequests(ctx, sqlitedb.ListPendingHistoryRequestsParams{After: after, MaxRows: int64(limit)})
	if err != nil {
		return nil, wrap(err)
	}
	return historyRequestRows(rows), nil
}

func (r *Repo) ReopenLapsedHistoryClaims(ctx context.Context, now int64) (int64, error) {
	n, err := r.w.ReopenLapsedHistoryClaims(ctx, sqlitedb.ReopenLapsedHistoryClaimsParams{Now: sql.NullInt64{Int64: now, Valid: true}})
	return n, wrap(err)
}

func historyRequestRows(rows []sqlitedb.HistoryRequests) []store.HistoryRequestRow {
	out := make([]store.HistoryRequestRow, 0, len(rows))
	for _, row := range rows {
		out = append(out, historyRequestRow(row))
	}
	return out
}

func historyRequestRow(row sqlitedb.HistoryRequests) store.HistoryRequestRow {
	out := store.HistoryRequestRow{
		RequestID: row.RequestID, ChannelID: row.ChannelID, GroupID: row.GroupID, JoinerUser: row.JoinerUser,
		JoinerDevice: row.JoinerDevice, JoinEpoch: uint64(row.JoinEpoch),
		MembershipAdded: row.MembershipAdded, Created: row.Created,
		State:        uint8(row.State),
		ClaimantUser: row.ClaimantUser, ClaimantDevice: row.ClaimantDevice,
	}
	if row.ClaimExpires.Valid {
		v := row.ClaimExpires.Int64
		out.ClaimExpires = &v
	}
	if row.Claimed.Valid {
		v := row.Claimed.Int64
		out.Claimed = &v
	}
	if row.PartsBytes.Valid {
		v := uint64(row.PartsBytes.Int64)
		out.PartsBytes = &v
	}
	return out
}

func (r *Repo) LockHistoryChannel(ctx context.Context, channelID id.ID) error {
	if !r.inTx {
		return sql.ErrTxDone
	}
	return nil // BEGIN IMMEDIATE already holds the write lock
}

func (r *Repo) PutHistoryClaim(ctx context.Context, requestID, channelID, user, device id.ID, claimed int64) error {
	return wrap(r.w.PutHistoryClaim(ctx, sqlitedb.PutHistoryClaimParams{
		RequestID: requestID, ChannelID: channelID, ClaimantUser: user, ClaimantDevice: device, Claimed: claimed,
	}))
}

func (r *Repo) PruneHistoryClaims(ctx context.Context, before int64) (int64, error) {
	n, err := r.w.PruneHistoryClaims(ctx, sqlitedb.PruneHistoryClaimsParams{Before: before})
	return n, wrap(err)
}

func (r *Repo) CountMembershipHistoryRequests(ctx context.Context, channelID, user id.ID, membershipAdded int64) (int64, error) {
	n, err := r.r.CountMembershipHistoryRequests(ctx, sqlitedb.CountMembershipHistoryRequestsParams{
		ChannelID: channelID, JoinerUser: user, MembershipAdded: membershipAdded,
	})
	return n, wrap(err)
}

func (r *Repo) CountDeviceHistoryRequests(ctx context.Context, channelID, device id.ID, since int64) (int64, error) {
	n, err := r.r.CountDeviceHistoryRequests(ctx, sqlitedb.CountDeviceHistoryRequestsParams{
		ChannelID: channelID, JoinerDevice: device, Since: since,
	})
	return n, wrap(err)
}

func (r *Repo) ExpireChannelHistoryRequests(ctx context.Context, channelID id.ID) (int64, error) {
	n, err := r.w.ExpireChannelHistoryRequests(ctx, sqlitedb.ExpireChannelHistoryRequestsParams{ChannelID: channelID})
	return n, wrap(err)
}

// Task 21: the claim's measured bytes, the live claim of a device, and the history blob references.

func (r *Repo) ChargeHistoryClaim(ctx context.Context, requestID, device id.ID, claimed int64, bytes uint64) (bool, error) {
	if bytes > math.MaxInt64 {
		return false, store.ErrConflict
	}
	n, err := r.w.ChargeHistoryClaim(ctx, sqlitedb.ChargeHistoryClaimParams{
		Spent: int64(bytes), RequestID: requestID, ClaimantDevice: device, Claimed: claimed,
	})
	return n == 1, wrap(err)
}

func (r *Repo) GetLiveHistoryClaim(ctx context.Context, channelID, device id.ID, now int64) (store.HistoryRequestRow, error) {
	row, err := r.r.GetLiveHistoryClaim(ctx, sqlitedb.GetLiveHistoryClaimParams{
		ChannelID: channelID, ClaimantDevice: &device, Now: sql.NullInt64{Int64: now, Valid: true},
	})
	if err != nil {
		return store.HistoryRequestRow{}, wrap(err)
	}
	return historyRequestRow(row), nil
}

func (r *Repo) PutHistoryBlobRef(ctx context.Context, blobID []byte, channelID, device id.ID, created, expires int64) (bool, error) {
	n, err := r.w.PutHistoryBlobRef(ctx, sqlitedb.PutHistoryBlobRefParams{
		BlobID: blobID, ChannelID: channelID, UploaderDevice: device, Created: created, HistoryExpires: expires,
	})
	return n == 1, wrap(err)
}

func (r *Repo) GetBlobRefHistoryExpires(ctx context.Context, blobID []byte, channelID id.ID) (*int64, error) {
	v, err := r.r.GetBlobRefHistoryExpires(ctx, sqlitedb.GetBlobRefHistoryExpiresParams{BlobID: blobID, ChannelID: channelID})
	if err != nil {
		return nil, wrap(err)
	}
	if !v.Valid {
		return nil, nil
	}
	return &v.Int64, nil
}

func (r *Repo) ListExpiredHistoryBlobRefs(ctx context.Context, now int64, limit int32) ([]store.BlobRefRow, error) {
	rows, err := r.r.ListExpiredHistoryBlobRefs(ctx, sqlitedb.ListExpiredHistoryBlobRefsParams{Now: now, MaxRows: int64(limit)})
	if err != nil {
		return nil, wrap(err)
	}
	return blobRefRows(rows), nil
}

func (r *Repo) RenewHistoryBlobRef(ctx context.Context, blobID []byte, channelID, device id.ID, created, expires int64) (bool, error) {
	n, err := r.w.RenewHistoryBlobRef(ctx, sqlitedb.RenewHistoryBlobRefParams{
		Created: created, HistoryExpires: expires, BlobID: blobID, ChannelID: channelID, UploaderDevice: device,
	})
	return n == 1, wrap(err)
}

func (r *Repo) ListLapsedHistoryBlobRefs(ctx context.Context, now int64, limit int32) ([]store.BlobRefRow, error) {
	rows, err := r.r.ListLapsedHistoryBlobRefs(ctx, sqlitedb.ListLapsedHistoryBlobRefsParams{Now: now, MaxRows: int64(limit)})
	if err != nil {
		return nil, wrap(err)
	}
	return blobRefRows(rows), nil
}

func (r *Repo) HistoryBlobRefLapsed(ctx context.Context, blobID []byte, channelID id.ID, now int64) (bool, error) {
	n, err := r.r.CountLapsedHistoryBlobRef(ctx, sqlitedb.CountLapsedHistoryBlobRefParams{
		BlobID: blobID, ChannelID: channelID, Now: now,
	})
	return n > 0, wrap(err)
}
