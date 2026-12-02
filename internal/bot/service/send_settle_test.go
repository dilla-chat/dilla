package service

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
)

// refusingNative refuses the first PrepareSend calls with a helper status, then prepares.
type refusingNative struct {
	*sendNativeFake
	refusals int
	status   uint64
	calls    *[]id.ID
}

func (n refusingNative) PrepareSend(ctx context.Context, operation, attempt, group id.ID, body []byte, now, generation uint64) (native.PreparedSend, error) {
	*n.calls = append(*n.calls, attempt)
	if len(*n.calls) <= n.refusals {
		return native.PreparedSend{}, &helper.StatusError{Status: n.status}
	}
	return n.sendNativeFake.PrepareSend(ctx, operation, attempt, group, body, now, generation)
}

// postingSession answers an upload with the accepted receipt.
type postingSession struct {
	*sendSessionFake
	accepted protocol.SendReceipt
}

func (s postingSession) PostBotMessage(ctx context.Context, community, group id.ID, upload client.BotMessageUpload) (protocol.SendReceipt, error) {
	_, err := s.sendSessionFake.PostBotMessage(ctx, community, group, upload)
	return s.accepted, err
}

// The helper answers busy (status 6) while the group has a proposal, an unmerged commit or an earlier message pending.
// A send, whichever feature makes it, waits for that and sends the same attempt again.
func TestSendWaitsOutTransientHelperRefusalsAndSendsTheSameAttempt(t *testing.T) {
	c, n, s, in := sendFixture()
	var calls []id.ID
	c.native = refusingNative{sendNativeFake: n, refusals: 2, status: helperStatusBusy, calls: &calls}
	c.settlePoll, c.settleWait = time.Millisecond, 5*time.Second
	ps := postingSession{sendSessionFake: s, accepted: sendReceipt(in.OperationID, in.AttemptID, in.GroupID, in.ExpectedGeneration, 9, protocol.ReceiptAccepted)}
	got, err := c.send(context.Background(), ps, in)
	if err != nil || got.Outcome != protocol.ReceiptAccepted {
		t.Fatalf("send=%+v err=%v", got, err)
	}
	if len(calls) != 3 || s.posts != 1 {
		t.Fatalf("prepares=%d posts=%d, want 3 and 1", len(calls), s.posts)
	}
	for i, a := range calls {
		if a != in.AttemptID {
			t.Fatalf("prepare %d was not the same attempt", i)
		}
	}
}

// A permanent refusal (status 4: a durable-intent or scope mismatch) fails at once, and a busy one that never clears
// ends with its own error after the wait.
func TestSendFailsAtOncePermanentRefusalAndBoundsTheTransientWait(t *testing.T) {
	for _, tc := range []struct {
		name      string
		status    uint64
		wantCalls func(int) bool
	}{
		{"conflict is final", 4, func(n int) bool { return n == 1 }},
		{"busy never clears", helperStatusBusy, func(n int) bool { return n > 1 }},
	} {
		t.Run(tc.name, func(t *testing.T) {
			c, n, s, in := sendFixture()
			var calls []id.ID
			c.native = refusingNative{sendNativeFake: n, refusals: 1 << 30, status: tc.status, calls: &calls}
			c.settlePoll, c.settleWait = time.Millisecond, 30*time.Millisecond
			_, err := c.send(context.Background(), s, in)
			var status *helper.StatusError
			if !errors.As(err, &status) || status.Status != tc.status || !tc.wantCalls(len(calls)) || s.posts != 0 {
				t.Fatalf("err=%v prepares=%d posts=%d", err, len(calls), s.posts)
			}
		})
	}
}

// epochAdvancingNative answers busy until the group's pending commit lands, which moves the group to the next epoch;
// the send that follows seals at that new epoch.
type epochAdvancingNative struct {
	refusingNative
}

func (n epochAdvancingNative) PrepareSend(ctx context.Context, operation, attempt, group id.ID, body []byte, now, generation uint64) (native.PreparedSend, error) {
	if len(*n.calls) == n.refusals {
		n.group.Epoch++
		n.prepared.Epoch = n.group.Epoch
	}
	return n.refusingNative.PrepareSend(ctx, operation, attempt, group, body, now, generation)
}

// A pending proposal or commit clears by moving the group to a new epoch. A send that waited it out posts the attempt
// at that epoch once; it is not mistaken for a crash recovery, which would close an attempt the server never saw.
func TestSendThatWaitedOutAnEpochChangePostsOnceAndResolvesNothing(t *testing.T) {
	c, n, s, in := sendFixture()
	var calls []id.ID
	c.native = epochAdvancingNative{refusingNative{sendNativeFake: n, refusals: 2, status: helperStatusBusy, calls: &calls}}
	c.settlePoll, c.settleWait = time.Millisecond, 5*time.Second
	ps := postingSession{sendSessionFake: s, accepted: sendReceipt(in.OperationID, in.AttemptID, in.GroupID, in.ExpectedGeneration, 10, protocol.ReceiptAccepted)}
	got, err := c.send(context.Background(), ps, in)
	if err != nil || got.Outcome != protocol.ReceiptAccepted {
		t.Fatalf("send=%+v err=%v", got, err)
	}
	if s.posts != 1 || s.resolves != 0 || len(s.uploads) != 1 || s.uploads[0].Epoch != 10 {
		t.Fatalf("posts=%d resolves=%d uploads=%d, want one post at epoch 10 and no resolve", s.posts, s.resolves, len(s.uploads))
	}
}

// A group that changed into something the Bot may not post to while the send waited is refused, not posted.
func TestSendThatWaitedRechecksTheGroupBeforePosting(t *testing.T) {
	c, n, s, in := sendFixture()
	var calls []id.ID
	c.native = groupLeavingNative{refusingNative{sendNativeFake: n, refusals: 1, status: helperStatusBusy, calls: &calls}}
	c.settlePoll, c.settleWait = time.Millisecond, 5*time.Second
	if _, err := c.send(context.Background(), s, in); err == nil {
		t.Fatal("send into a group that left the active state succeeded")
	}
	if s.posts != 0 || s.resolves != 0 {
		t.Fatalf("posts=%d resolves=%d, want none", s.posts, s.resolves)
	}
}

// groupLeavingNative leaves the active state while the send waits.
type groupLeavingNative struct {
	refusingNative
}

func (n groupLeavingNative) PrepareSend(ctx context.Context, operation, attempt, group id.ID, body []byte, now, generation uint64) (native.PreparedSend, error) {
	if len(*n.calls) == n.refusals {
		n.group.State = 3
	}
	return n.refusingNative.PrepareSend(ctx, operation, attempt, group, body, now, generation)
}

// A send that must not hold its caller (the Bot's welcome on a live join) stops at the first busy refusal: nothing is
// sealed or posted, the error is ErrGroupBusy, and the coordinator it was copied from still waits.
func TestANoSettleSendReturnsBusyAtOnce(t *testing.T) {
	c, n, s, in := sendFixture()
	var calls []id.ID
	c.native = refusingNative{sendNativeFake: n, refusals: 1 << 30, status: helperStatusBusy, calls: &calls}
	c.settlePoll, c.settleWait = time.Millisecond, time.Hour
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
	defer cancel()
	_, err := c.WithoutSettleWait().send(ctx, s, in)
	var status *helper.StatusError
	if !errors.Is(err, ErrGroupBusy) || !errors.As(err, &status) || status.Status != helperStatusBusy || ctx.Err() != nil {
		t.Fatalf("err=%v ctx=%v, want ErrGroupBusy before the deadline", err, ctx.Err())
	}
	if len(calls) != 1 || s.posts != 0 || s.resolves != 0 {
		t.Fatalf("prepares=%d posts=%d resolves=%d, want 1, 0 and 0", len(calls), s.posts, s.resolves)
	}
	if c.noSettle || c.settleWait != time.Hour {
		t.Fatalf("the original coordinator changed: noSettle=%v settleWait=%v", c.noSettle, c.settleWait)
	}
}
