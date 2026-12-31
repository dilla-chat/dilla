package service

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"errors"
	"log/slog"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
)

// sendMaxAttempts bounds the attempts of one send operation while the Bot catches up with its group.
const sendMaxAttempts = 16

// joinTiming is how long a request waits for the Bot to be in a group, and how often it looks, with the
// defaults 45 s and 1 s.
func joinTiming(wait, poll time.Duration) (time.Duration, time.Duration) {
	if wait <= 0 {
		wait = 45 * time.Second
	}
	if poll <= 0 {
		poll = time.Second
	}
	return wait, poll
}

// notInYet reports whether a group's refusal is temporary: the Bot has not joined a newly marked channel yet, is being
// added to it again, or has not learned the Bot channels yet.
func notInYet(err error) bool {
	return errors.Is(err, ErrBotNotJoined) || errors.Is(err, ErrBotChannelsUnknown)
}

// waitUntil answers whether another poll still ends before the deadline.
func waitUntil(deadline time.Time, poll time.Duration) (mayWait func() bool) {
	return func() bool { return time.Now().Add(poll).Before(deadline) }
}

// resolveJoinedGroup resolves the channel's group for a feature, waiting (as long as mayWait) while the refusal is
// temporary. The post is then sent as soon as the Bot is in.
func resolveJoinedGroup(ctx context.Context, destination rolePanelDestination, feature string, community, channel id.ID,
	mayWait func() bool, poll time.Duration) (id.ID, error) {
	for logged := false; ; {
		group, err := destination.ResolveTextGroup(ctx, community, channel)
		if !notInYet(err) {
			return group, err
		}
		if !logged { // once per post: the wait polls every second
			logRefusal(ctx, feature, channel, err)
			logged = true
		}
		if !mayWait() {
			return id.ID{}, err
		}
		if err := pause(ctx, poll); err != nil {
			return id.ID{}, err
		}
	}
}

// sendUntilAccepted sends in, and after an attempt that was closed its successor, until one is accepted or it
// may not wait any more; the last receipt then says closed.
//
// A Bot that has just joined from its kept Welcome sits at that Welcome's epoch until it has applied the
// commits since, and one that is being added again after its leaf ended has none for a moment. A post sealed
// meanwhile is closed, not accepted, and a closed attempt allows a successor (protocol/10 "Send attempts and
// resolution"). successor names the n-th one, n >= 1. It must follow from the operation alone, so that a
// replayed request walks the same chain and posts at most once.
func sendUntilAccepted(ctx context.Context, sender rolePanelSender, session *client.Session, in SendInput, community id.ID,
	successor func(n uint64) id.ID, mayWait func() bool, poll time.Duration) (protocol.SendReceipt, error) {
	for n := uint64(1); ; {
		receipt, err := sender.Send(ctx, session, in)
		if errors.Is(err, errSendGroupLeft) && mayWait() {
			if err := pause(ctx, poll); err != nil {
				return protocol.SendReceipt{}, err
			}
			continue // the same attempt
		}
		if err != nil {
			return protocol.SendReceipt{}, err
		}
		if receipt.OperationID != in.OperationID || receipt.AttemptID != in.AttemptID || receipt.CommunityID != community ||
			receipt.GroupID != in.GroupID || receipt.ExpectedGeneration != in.ExpectedGeneration {
			return protocol.SendReceipt{}, client.ErrProtocol
		}
		if receipt.Outcome != protocol.ReceiptClosedNotAccepted || n >= sendMaxAttempts || !mayWait() {
			return receipt, nil
		}
		slog.InfoContext(ctx, "bot send attempt closed; sending a successor", "attempt", n)
		closed := in.AttemptID
		in.PredecessorAttemptID, in.AttemptID = &closed, successor(n)
		n++
		if err := pause(ctx, poll); err != nil {
			return protocol.SendReceipt{}, err
		}
	}
}

func pause(ctx context.Context, d time.Duration) error {
	select {
	case <-time.After(d):
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

// posted reports whether the receipt says where in the group the message is.
func posted(r protocol.SendReceipt) bool {
	return r.Outcome == protocol.ReceiptAccepted && r.SendResponse != nil && r.SendResponse.Sequence != 0
}

// sendSuccessorID is the n-th successor attempt of an operation, under the domain of its feature.
func sendSuccessorID(domain string, operation id.ID, n uint64) id.ID {
	digest := sha256.Sum256(binary.BigEndian.AppendUint64(append([]byte(domain), operation[:]...), n))
	return id.ID(digest[:id.Size])
}
