package service

import (
	"context"
	"crypto/sha256"
	"encoding/binary"
	"errors"

	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/cborx"
	"github.com/dilla-chat/dilla/internal/id"
)

// MaxReleaseText is the longest release post the Bot sends: the 16 000 bytes a Bot-authored message may carry
// (native groups.go allows them when the sender kind is the Bot's). The caller cuts its text to fit; Send refuses more.
const MaxReleaseText = 16000

// ErrReleaseNotAccepted is a release post whose attempt the server closed without accepting it.
var ErrReleaseNotAccepted = errors.New("release post was not accepted")

// ReleaseSendRequest is one release post: the same operation, text, reply and time on every repeat.
type ReleaseSendRequest struct {
	OperationID, Channel id.ID
	// Text is already defanged and fitted. ReplyTo is the message the post answers, or nil.
	Text    string
	ReplyTo *id.ID
	// Attempt is how many attempts the server closed without accepting: 0 is the first, and attempt n > 0 names attempt
	// n-1 as its predecessor.
	Attempt     uint32
	OriginalNow uint64
}

// ReleaseSendResult is an accepted post. MessageID is the post's message id when this call sealed it; it is zero when
// the call only found the server's receipt of an earlier attempt (the id was not seen again).
type ReleaseSendResult struct{ MessageID id.ID }

// releaseDestination resolves a channel to the text group the Bot may post into.
type releaseDestination interface {
	ResolveTextGroup(context.Context, id.ID, id.ID) (id.ID, error)
}

// ReleaseSender posts release notes through SendCoordinator, which keeps the exact MLS ciphertext in the native outbox
// and settles an uncertain POST by the server's receipt. It never logs the text.
type ReleaseSender struct {
	Native      SendNative
	Authority   SendAuthority
	Session     SendSession
	Destination releaseDestination
	Community   id.ID
}

// releaseAttemptID is the operation's attempt n (0 when omitted): a repeat of the operation is a repeat of its current
// attempt, and a successor n >= 1 is the attempt that follows one the server closed. Attempt 0 hashes the v1 domain; a
// successor hashes the v2 domain, the operation and n as a big-endian uint32 (the welcome worker's scheme).
func releaseAttemptID(operation id.ID, n ...uint32) id.ID {
	h := sha256.Sum256(append([]byte("dilla.bot.release.attempt.v1\x00"), operation[:]...))
	if len(n) > 0 && n[0] > 0 {
		var counter [4]byte
		binary.BigEndian.PutUint32(counter[:], n[0])
		h = sha256.Sum256(append(append([]byte("dilla.bot.release.attempt.v2\x00"), operation[:]...), counter[:]...))
	}
	var out id.ID
	copy(out[:], h[:id.Size])
	if out.IsZero() {
		out[15] = 1
	}
	return out
}

// recordingNative notes the message id native sealed for the operation.
type recordingNative struct {
	SendNative
	message *id.ID
}

func (r recordingNative) PrepareSend(ctx context.Context, op, attempt, group id.ID, request []byte, now, generation uint64) (native.PreparedSend, error) {
	prepared, err := r.SendNative.PrepareSend(ctx, op, attempt, group, request, now, generation)
	if err == nil {
		*r.message = prepared.MessageID
	}
	return prepared, err
}

// Send posts req and returns once the server accepted it. A post into a channel that is not a Bot channel, or whose
// group the Bot has not joined, fails before anything is sealed (the caller keeps it pending). A closed or unknown
// receipt is an error, never a success.
func (s ReleaseSender) Send(ctx context.Context, req ReleaseSendRequest) (ReleaseSendResult, error) {
	if s.Native == nil || s.Authority == nil || s.Session == nil || s.Destination == nil || s.Community.IsZero() ||
		req.OperationID.IsZero() || req.Channel.IsZero() || req.Text == "" || len(req.Text) > MaxReleaseText ||
		req.ReplyTo != nil && req.ReplyTo.IsZero() {
		return ReleaseSendResult{}, errors.New("missing release sender prerequisite")
	}
	group, err := s.Destination.ResolveTextGroup(ctx, s.Community, req.Channel)
	if err != nil {
		return ReleaseSendResult{}, err
	}
	discovery, _, err := s.Authority.DiscoverObserved(ctx)
	if err != nil {
		return ReleaseSendResult{}, err
	}
	var reply any
	if req.ReplyTo != nil {
		reply = append([]byte(nil), req.ReplyTo[:]...)
	}
	body, err := cborx.Marshal([]any{uint64(0), reply, DefangMarkers(req.Text), []any{}, nil})
	if err != nil {
		return ReleaseSendResult{}, err
	}
	var message id.ID
	coordinator, err := NewSendCoordinatorWithAdapters(recordingNative{SendNative: s.Native, message: &message}, s.Authority)
	if err != nil {
		return ReleaseSendResult{}, err
	}
	var predecessor *id.ID
	if req.Attempt > 0 {
		previous := releaseAttemptID(req.OperationID, req.Attempt-1)
		predecessor = &previous
	}
	receipt, err := coordinator.WithoutSettleWait().send(ctx, s.Session, SendInput{OperationID: req.OperationID, AttemptID: releaseAttemptID(req.OperationID, req.Attempt),
		PredecessorAttemptID: predecessor, GroupID: group, RequestBody: body, OriginalNow: req.OriginalNow, ExpectedGeneration: discovery.Generation})
	if err != nil {
		return ReleaseSendResult{}, err
	}
	if receipt.Outcome != protocol.ReceiptAccepted {
		return ReleaseSendResult{}, ErrReleaseNotAccepted
	}
	return ReleaseSendResult{MessageID: message}, nil
}
