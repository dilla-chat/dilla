package service

import (
	"bytes"
	"context"
	"errors"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
)

type releaseDestinationFake struct {
	group id.ID
	err   error
}

func (f releaseDestinationFake) ResolveTextGroup(context.Context, id.ID, id.ID) (id.ID, error) {
	return f.group, f.err
}

// releaseSenderFixture is a sender over the send fakes. The fake session accepts a post under the attempt the sender
// derives, so the receipt it answers carries that attempt.
func releaseSenderFixture(t *testing.T) (ReleaseSender, *sendNativeFake, *sendSessionFake, ReleaseSendRequest) {
	t.Helper()
	c, n, s, in := sendFixture()
	_ = c
	sender := ReleaseSender{Native: n, Authority: sendAuthorityFake{discovery: client.Discovery{InstanceID: n.binding.Instance, Generation: 12}}, Session: s,
		Destination: releaseDestinationFake{group: in.GroupID}, Community: n.binding.Community}
	return sender, n, s, ReleaseSendRequest{OperationID: in.OperationID, Channel: sendID(5), Text: "# v1\n\nnotes", OriginalNow: 100}
}

func TestAReleasePostReturnsItsMessageIDAndNeverPostsTwice(t *testing.T) {
	sender, n, s, req := releaseSenderFixture(t)
	attempt := releaseAttemptID(req.OperationID)
	accepted := sendReceipt(req.OperationID, attempt, n.group.ID, 12, 9, protocol.ReceiptAccepted)
	s.postReceipt = &accepted
	s.postErr = errors.New("the response was lost") // the fake answers through the recovery lookup
	got, err := sender.Send(context.Background(), req)
	if err != nil || got.MessageID != n.prepared.MessageID {
		t.Fatalf("Send = %+v, %v; want the sealed message id", got, err)
	}
	// The same operation again finds the server's receipt: nothing is sealed or posted.
	again, err := sender.Send(context.Background(), req)
	if err != nil || again.MessageID != (id.ID{}) || s.posts != 1 || n.prepareCalls != 1 {
		t.Fatalf("repeat = %+v, %v; posts=%d prepares=%d, want no second post", again, err, s.posts, n.prepareCalls)
	}
}

func TestAReleasePostRefusedByItsDestinationSealsNothing(t *testing.T) {
	sender, n, s, req := releaseSenderFixture(t)
	sender.Destination = releaseDestinationFake{err: ErrNeedsBotChannel}
	if _, err := sender.Send(context.Background(), req); !errors.Is(err, ErrNeedsBotChannel) {
		t.Fatalf("Send error = %v, want needs_bot_channel", err)
	}
	if n.prepareCalls != 0 || s.posts != 0 {
		t.Fatalf("a refused destination sealed %d and posted %d", n.prepareCalls, s.posts)
	}
}

func TestAReleasePostTheServerClosedIsNotAccepted(t *testing.T) {
	sender, n, s, req := releaseSenderFixture(t)
	closed := sendReceipt(req.OperationID, releaseAttemptID(req.OperationID), n.group.ID, 12, 9, protocol.ReceiptClosedNotAccepted)
	s.receipts[releaseAttemptID(req.OperationID)] = closed
	if _, err := sender.Send(context.Background(), req); !errors.Is(err, ErrReleaseNotAccepted) {
		t.Fatalf("Send error = %v, want ErrReleaseNotAccepted", err)
	}
}

// After the server closed attempt 0, attempt 1 is a different attempt that names attempt 0 as its predecessor.
func TestASuccessorReleaseAttemptNamesTheClosedOne(t *testing.T) {
	sender, n, s, req := releaseSenderFixture(t)
	first := releaseAttemptID(req.OperationID, 0)
	second := releaseAttemptID(req.OperationID, 1)
	if first == second || releaseAttemptID(req.OperationID, 2) == second {
		t.Fatal("attempt ids are not distinct")
	}
	s.receipts[first] = sendReceipt(req.OperationID, first, n.group.ID, 12, 9, protocol.ReceiptClosedNotAccepted)
	accepted := sendReceipt(req.OperationID, second, n.group.ID, 12, 9, protocol.ReceiptAccepted)
	accepted.PredecessorAttemptID = &first
	s.postReceipt = &accepted
	s.postErr = errors.New("the response was lost")
	req.Attempt = 1
	if _, err := sender.Send(context.Background(), req); err != nil {
		t.Fatalf("successor Send: %v", err)
	}
	if len(s.uploads) != 1 || s.uploads[0].AttemptID != second || s.uploads[0].PredecessorAttemptID == nil || *s.uploads[0].PredecessorAttemptID != first {
		t.Fatalf("uploads = %+v, want attempt 1 naming attempt 0", s.uploads)
	}
}

func TestAReleasePostBeyondTheLimitIsRefused(t *testing.T) {
	sender, _, _, req := releaseSenderFixture(t)
	req.Text = string(bytes.Repeat([]byte("a"), MaxReleaseText+1))
	if _, err := sender.Send(context.Background(), req); err == nil {
		t.Fatal("a post over 16 000 bytes was sent")
	}
}
