package store

import (
	"context"
	"errors"
	"math"

	"github.com/dilla-chat/dilla/internal/id"
)

// MessageOrigin is where a stored end-to-end encrypted message came from: the franking tuple the instance stored at
// its upload, and who uploaded it. It holds nothing of the message's content, so it is known for as long as the
// message's fingerprint row is kept, long after retention has pruned the message itself.
type MessageOrigin struct {
	GroupID        id.ID
	Seq            uint64
	Epoch          uint64
	UploaderDevice id.ID
	CommitmentC    []byte
	FrankingTag    []byte
	RecvTS         int64
	FrankingKeyID  id.ID
	// Class is the class the uploader named (protocol/02), nil when none is on record.
	Class *uint8
	// DeletedAt is when the message was deleted, nil when the instance knows of no delete. For a pruned message only
	// a moderator's accepted removal is on record: an author's delete left nothing but the tombstone that was pruned.
	DeletedAt *int64
	// Pruned says that the message row is gone and the rest was read from the fingerprint row.
	Pruned bool
	// uploaderUser is the fingerprint row's; the message row names only the device.
	uploaderUser id.ID
}

// FindMessage answers the origin of a group's message seq: from the message row while there is one, and otherwise from
// the fingerprint row, which a prune leaves (protocol/02 § Retention). It is the one lookup of the routes that act on
// a message after its delivery: a report, a moderator's removal, the author's delete and a
// role panel's action. ErrNotFound means the
// instance holds neither row.
func FindMessage(ctx context.Context, repo Repository, groupID id.ID, seq uint64) (MessageOrigin, error) {
	m, err := repo.GetAppMessage(ctx, groupID, seq)
	if err == nil {
		return MessageOrigin{
			GroupID: m.GroupID, Seq: m.Seq, Epoch: m.Epoch, UploaderDevice: m.UploaderDevice, CommitmentC: m.CommitmentC,
			FrankingTag: m.FrankingTag, RecvTS: m.Created, FrankingKeyID: m.FrankingKeyID, Class: m.Class,
			DeletedAt: m.DeletedAt,
		}, nil
	}
	if !errors.Is(err, ErrNotFound) {
		return MessageOrigin{}, err
	}
	rows, err := repo.ListFingerprints(ctx, groupID, seq, math.MinInt64, 1)
	if err != nil {
		return MessageOrigin{}, err
	}
	// The list starts at seq; without a row there it answers the next one.
	if len(rows) == 0 || rows[0].Seq != seq {
		return MessageOrigin{}, ErrNotFound
	}
	f := rows[0]
	origin := MessageOrigin{
		GroupID: f.GroupID, Seq: f.Seq, Epoch: f.Epoch, UploaderDevice: f.UploaderDevice, CommitmentC: f.CommitmentC,
		FrankingTag: f.FrankingTag, RecvTS: f.RecvTS, FrankingKeyID: f.FrankingKeyID, Class: f.Class,
		Pruned: true, uploaderUser: f.UploaderUser,
	}
	removal, err := repo.GetModerationRemovalOfMessage(ctx, groupID, seq)
	switch {
	case err == nil:
		origin.DeletedAt = &removal.AcceptedAt
	case !errors.Is(err, ErrNotFound):
		return MessageOrigin{}, err
	}
	return origin, nil
}

// Author is the user who uploaded the message: the user the fingerprint row names, or else the uploading device's.
// A fingerprint row backfilled by migration 00061 after its device was gone names nobody, and then the author is
// ErrNotFound: a caller that decides by the author must refuse.
func (m MessageOrigin) Author(ctx context.Context, repo Repository) (id.ID, error) {
	if !m.uploaderUser.IsZero() {
		return m.uploaderUser, nil
	}
	device, err := repo.GetDevice(ctx, m.UploaderDevice)
	if err != nil {
		return id.ID{}, err
	}
	return device.UserID, nil
}
