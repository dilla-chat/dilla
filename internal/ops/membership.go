package ops

import (
	"context"
	"errors"

	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/store"
)

// EndMembership takes user out of community inside tx: the leave event for the Bot, the member row, what the user's own
// overwrites allow, and their channel rows. An allow left behind would reopen a channel on a later rejoin; a deny stays,
// or leaving and joining again would escape it (EndUserAllows; of an account that is deleted, all its overwrites go). No
// channel may still list someone who is out (the readable audience, GET channel members, the sync). A timeout stays: it
// outlasts the membership, and only a ban ends it (the ban's handler).
//
// The caller holds the community lock (LockCommunity). was is false when there was no member row; allows and channel
// rows go either way. Groups follow after the commit, never inside it: the delivery service writes through the
// same single-connection pool.
func EndMembership(ctx context.Context, tx store.Repository, community, user id.ID, now int64) (was bool, err error) {
	member, err := tx.GetMember(ctx, community, user)
	switch {
	case err == nil:
		if err := AppendMemberEvent(ctx, tx, protocol.EventMemberLeave, community, user, member.EpisodeID, now); err != nil {
			return false, err
		}
		if err := tx.DeleteMember(ctx, community, user); err != nil {
			return false, err
		}
		was = true
	case !errors.Is(err, store.ErrNotFound):
		return false, err
	}
	if err := tx.EndUserAllows(ctx, community, user); err != nil {
		return false, err
	}
	if _, err := tx.DeleteCommunityChannelMembers(ctx, community, user); err != nil {
		return false, err
	}
	return was, nil
}

// AppendMemberEvent writes the membership event beside the membership row change. Its payload is only the opaque
// account id and the episode id; profile data stays out.
func AppendMemberEvent(ctx context.Context, tx store.Repository, kind protocol.EventKind, community, user, episode id.ID, at int64) error {
	if episode.IsZero() || at < 0 {
		return store.ErrConflict
	}
	_, err := tx.AppendBotStructuralEvent(ctx, protocol.Event{
		ID: id.New(), CommunityID: community, Timestamp: uint64(at), Kind: kind,
		Data: []any{user, episode},
	})
	return err
}
