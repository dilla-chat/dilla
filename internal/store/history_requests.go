package store

import (
	"context"

	"github.com/dilla-chat/dilla/internal/id"
)

// HistoryRequests is the part of the store whose table is history_requests (Part C wave 4, task 20;
// 00061_history_requests.sql, schema 054_history_requests.sql): one row per device that gained a
// channel and wants its recent history, claimed by one sharer (protocol/09 § History). It also reads
// channel_members.added, the membership a request belongs to.
type HistoryRequests interface {
	// GetChannelMemberAdded answers channel_members.added for (channel, user): when the user gained
	// the channel. ErrNotFound when the user holds no row for it.
	GetChannelMemberAdded(ctx context.Context, channelID, userID id.ID) (int64, error)
	// PutHistoryRequest inserts r as an open request unless (channel, joiner device, membership
	// added) already has one, whatever its state, and answers whether it inserted. r.State and the
	// claim fields are ignored.
	PutHistoryRequest(ctx context.Context, r HistoryRequestRow) (bool, error)
	// GetHistoryRequest answers ErrNotFound for an unknown request.
	GetHistoryRequest(ctx context.Context, requestID id.ID) (HistoryRequestRow, error)
	// ListJoinHistoryRequests is the open requests a group's commit to joinEpoch raised, by id.
	ListJoinHistoryRequests(ctx context.Context, groupID id.ID, joinEpoch uint64) ([]HistoryRequestRow, error)
	// ListOpenHistoryRequests is at most limit requests after `after` in id order that are open at
	// now: open, or claimed with a claim that lapsed at or before now.
	ListOpenHistoryRequests(ctx context.Context, now int64, after id.ID, limit int32) ([]HistoryRequestRow, error)
	// ClaimHistoryRequest claims an open request, or one whose claim lapsed at or before now, for the
	// user and device until expires, and answers whether it did: one statement, so of two racing
	// claims exactly one is answered true.
	ClaimHistoryRequest(ctx context.Context, requestID, user, device id.ID, now, expires int64) (bool, error)
	// FinishHistoryRequest marks done a request the device holds a claim on that has not lapsed at
	// now, with the bytes it reported, and answers whether it did.
	FinishHistoryRequest(ctx context.Context, requestID, device id.ID, partsBytes uint64, now int64) (bool, error)
	// CountLiveHistoryClaims answers how many claims in the channel have not lapsed at now, and the
	// earliest of their expiries (0 with none).
	CountLiveHistoryClaims(ctx context.Context, channelID id.ID, now int64) (int64, int64, error)
	// HistoryShareUsage is what user claimed in the channel since `since`: how many claims it took
	// (history_claims, so a claim that lapsed still counts), the bytes charged to those claims
	// (ChargeHistoryClaim: what the instance measured, never a size a client reported), and the
	// oldest counted claim.
	HistoryShareUsage(ctx context.Context, channelID, user id.ID, since int64) (HistoryShareUsage, error)
	// ChargeHistoryClaim adds bytes to the record of the claim the device took on the request at
	// `claimed` (Task 21), and answers whether that record exists.
	ChargeHistoryClaim(ctx context.Context, requestID, device id.ID, claimed int64, bytes uint64) (bool, error)
	// GetLiveHistoryClaim answers the device's oldest claimed request in the channel whose claim has
	// not lapsed at now (Task 21); ErrNotFound when it holds none.
	GetLiveHistoryClaim(ctx context.Context, channelID, device id.ID, now int64) (HistoryRequestRow, error)
	// PutHistoryBlobRef writes a history bundle part's reference (Task 21): confirmed, expiring at
	// expires, made by device. It answers false, writing nothing, when the channel already holds a
	// reference to the blob.
	PutHistoryBlobRef(ctx context.Context, blobID []byte, channelID, device id.ID, created, expires int64) (bool, error)
	// GetBlobRefHistoryExpires answers when the channel's reference to the blob expires as a history
	// blob's, nil for an attachment's; ErrNotFound with no reference.
	GetBlobRefHistoryExpires(ctx context.Context, blobID []byte, channelID id.ID) (*int64, error)
	// ListExpiredHistoryBlobRefs is at most limit history blob references that expired at or before
	// now, the oldest expiry first: what the blob sweeper drops.
	ListExpiredHistoryBlobRefs(ctx context.Context, now int64, limit int32) ([]BlobRefRow, error)
	// RenewHistoryBlobRef restamps a history blob reference device made in the channel as stored at
	// created and expiring at expires (final review I1: a part PUT again under a later claim), and
	// answers whether it did.
	RenewHistoryBlobRef(ctx context.Context, blobID []byte, channelID, device id.ID, created, expires int64) (bool, error)
	// ListLapsedHistoryBlobRefs is at most limit history blob references no claim stands behind at
	// now, the oldest first (final review I1): their device holds no live claim in their channel,
	// and no done request there was claimed by their device with them stored inside that claim.
	ListLapsedHistoryBlobRefs(ctx context.Context, now int64, limit int32) ([]BlobRefRow, error)
	// HistoryBlobRefLapsed answers whether the channel's reference to the blob is a history blob's
	// that ListLapsedHistoryBlobRefs would list at now.
	HistoryBlobRefLapsed(ctx context.Context, blobID []byte, channelID id.ID, now int64) (bool, error)
	// LockHistoryChannel serialises the claims of one channel for the rest of the transaction: the
	// claim's limit checks and its write are one step. It needs a transaction (SQLite's is BEGIN
	// IMMEDIATE already, so there it only checks that).
	LockHistoryChannel(ctx context.Context, channelID id.ID) error
	// PutHistoryClaim records a claim taken, for the daily share count.
	PutHistoryClaim(ctx context.Context, requestID, channelID, user, device id.ID, claimed int64) error
	// PruneHistoryClaims deletes the claim records taken before `before`, and answers how many.
	PruneHistoryClaims(ctx context.Context, before int64) (int64, error)
	// CountMembershipHistoryRequests answers how many requests, in any state, the user's membership
	// of the channel that started at membershipAdded raised.
	CountMembershipHistoryRequests(ctx context.Context, channelID, user id.ID, membershipAdded int64) (int64, error)
	// CountDeviceHistoryRequests answers how many requests, in any state, the device raised in the
	// channel for a membership added at or after since (Task 12, alpha.30: a returning device raises
	// one request per membership, so its resync raises nothing more).
	CountDeviceHistoryRequests(ctx context.Context, channelID, device id.ID, since int64) (int64, error)
	// ExpireChannelHistoryRequests expires every open or claimed request of the channel (its history
	// policy went to 0), and answers how many.
	ExpireChannelHistoryRequests(ctx context.Context, channelID id.ID) (int64, error)
	// ExpireHistoryRequest expires one open or claimed request; a done or expired one is left as is.
	ExpireHistoryRequest(ctx context.Context, requestID id.ID) error
	// ExpireHistoryRequests expires every open or claimed request created before `before`, and
	// answers how many.
	ExpireHistoryRequests(ctx context.Context, before int64) (int64, error)
	// ListPendingHistoryRequests is at most limit open or claimed requests after `after` in id order:
	// what the sweep re-checks the joiner of.
	ListPendingHistoryRequests(ctx context.Context, after id.ID, limit int32) ([]HistoryRequestRow, error)
	// ReopenLapsedHistoryClaims turns every claim that lapsed at or before now back into an open
	// request, and answers how many.
	ReopenLapsedHistoryClaims(ctx context.Context, now int64) (int64, error)
}

// HistoryRequestRow mirrors history_requests. A nil claim field is NULL: an open request has no
// claimant. JoinEpoch is the epoch of the commit that added the joiner's device.
type HistoryRequestRow struct {
	RequestID       id.ID
	ChannelID       id.ID
	GroupID         id.ID
	JoinerUser      id.ID
	JoinerDevice    id.ID
	JoinEpoch       uint64
	MembershipAdded int64
	Created         int64
	State           uint8
	ClaimantUser    *id.ID
	ClaimantDevice  *id.ID
	ClaimExpires    *int64
	Claimed         *int64
	PartsBytes      *uint64
}

// HistoryShareUsage is one sharer's recent claims in one channel (HistoryShareUsage).
type HistoryShareUsage struct {
	Shares int64
	Bytes  int64
	// Oldest is the unix second of the oldest counted claim, 0 with none.
	Oldest int64
}

// The history request states (history_requests.state).
const (
	HistoryRequestOpen    uint8 = 0
	HistoryRequestClaimed uint8 = 1
	HistoryRequestDone    uint8 = 2
	HistoryRequestExpired uint8 = 3
)
