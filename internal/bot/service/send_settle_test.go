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
