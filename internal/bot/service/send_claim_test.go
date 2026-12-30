package service

import (
	"context"
	"crypto/sha256"
	"errors"
	"testing"
	"testing/synctest"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/protocol"
	"github.com/dilla-chat/dilla/internal/id"
)

// slowSession answers an upload, and the question about a post, a second after it was asked. Like a real connection it
// answers nothing once the caller's time is over.
type slowSession struct {
	*sendSessionFake
	accepted protocol.SendReceipt
	panics   bool
}

func (s *slowSession) wait(ctx context.Context) error {
	select {
	case <-time.After(time.Second):
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (s *slowSession) ResolveBotMessage(ctx context.Context, community, operation id.ID, r client.BotMessageResolution) (protocol.SendReceipt, error) {
	if err := s.wait(ctx); err != nil {
		return protocol.SendReceipt{}, err
	}
	if s.panics {
		panic("the connection broke")
	}
	return s.sendSessionFake.ResolveBotMessage(ctx, community, operation, r)
}

func (s *slowSession) PostBotMessage(ctx context.Context, community, group id.ID, upload client.BotMessageUpload) (protocol.SendReceipt, error) {
	if err := s.wait(ctx); err != nil {
		return protocol.SendReceipt{}, err
	}
	_, err := s.sendSessionFake.PostBotMessage(ctx, community, group, upload)
	return s.accepted, err
}

// claimFixture has one post that waits without an outcome, which `in` makes again, and which the server would close.
func claimFixture() (*SendCoordinator, *sendNativeFake, *slowSession, SendInput) {
	c, n, s, in := sendFixture()
	c.binding.Installation = id.New()
	in.OperationID, in.AttemptID = id.New(), id.New()
	n.waiting = []native.WaitingSend{{Group: in.GroupID, Operation: in.OperationID, Attempt: in.AttemptID, Generation: 12, Epoch: 9, CiphertextSHA256: sha256.Sum256([]byte("ciphertext"))}}
	closed := sendReceipt(in.OperationID, in.AttemptID, in.GroupID, 12, 9, protocol.ReceiptClosedNotAccepted)
	s.resolveReceipt = &closed
	return c, n, &slowSession{sendSessionFake: s, accepted: sendReceipt(in.OperationID, in.AttemptID, in.GroupID, 12, 9, protocol.ReceiptAccepted)}, in
}

// tickInTenMinutes runs the tick that is due ten minutes after the first.
func tickInTenMinutes(t *testing.T, c *SendCoordinator, s SendSession) {
	t.Helper()
	if err := c.SettleLeftDue(t.Context(), s, time.Now()); err != nil {
		t.Error(err)
	}
	time.Sleep(settleLeftEvery)
	if err := c.SettleLeftDue(t.Context(), s, time.Now()); err != nil {
		t.Error(err)
	}
}

// While the server is asked about a post, the same post made again waits for the answer and finds it: it is not closed
// under its own upload. One that must not wait is told that the group is busy, and one whose time ends stops then.
func TestAPostMadeAgainWhileItIsSettledWaitsForTheOutcome(t *testing.T) {
	for _, tc := range []struct {
		name   string
		noWait bool
		most   time.Duration
		want   error
		after  time.Duration
	}{
		{name: "it waits", most: time.Minute, after: 500 * time.Millisecond},
		{name: "it must not wait", noWait: true, most: time.Minute, want: ErrGroupBusy},
		{name: "its time ends", most: 100 * time.Millisecond, want: context.DeadlineExceeded, after: 100 * time.Millisecond},
	} {
		t.Run(tc.name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				c, n, s, in := claimFixture()
				ended := make(chan struct{})
				go func() {
					defer close(ended)
					tickInTenMinutes(t, c, s)
				}()
				time.Sleep(settleLeftEvery + 500*time.Millisecond) // the server has the question
				again := c
				if tc.noWait {
					again = c.WithoutSettleWait()
				}
				ctx, cancel := context.WithTimeout(t.Context(), tc.most)
				defer cancel()
				before := time.Now()
				got, err := again.send(ctx, s, in)
				if took := time.Since(before); !errors.Is(err, tc.want) || took != tc.after {
					t.Errorf("the post made again: outcome %d after %v, %v; want %v after %v", got.Outcome, took, err, tc.want, tc.after)
				}
				<-ended
				if tc.want == nil && got.Outcome != protocol.ReceiptClosedNotAccepted {
					t.Errorf("outcome %d, want the one that the settling brought", got.Outcome)
				}
				if s.posts != 0 || s.resolves != 1 || n.prepareCalls != 0 {
					t.Errorf("posts=%d resolves=%d prepares=%d, want the one question alone", s.posts, s.resolves, n.prepareCalls)
				}
				// Nobody settles it any more, so it is free again.
				if _, err = c.WithoutSettleWait().send(t.Context(), s, in); err != nil {
					t.Errorf("after the settling: %v", err)
				}
			})
		})
	}
}

// The other way round: a post that is being made is never settled.
func TestAPostThatIsBeingMadeIsNotSettled(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		c, _, s, in := claimFixture()
		if err := c.SettleLeftDue(t.Context(), s, time.Now()); err != nil {
			t.Fatal(err)
		}
		time.Sleep(settleLeftEvery)
		ended := make(chan struct{})
		go func() {
			defer close(ended)
			if got, err := c.send(t.Context(), s, in); err != nil || got.Outcome != protocol.ReceiptAccepted {
				t.Errorf("outcome %d, %v", got.Outcome, err)
			}
		}()
		time.Sleep(500 * time.Millisecond) // the server has the upload
		if err := c.SettleLeftDue(t.Context(), s, time.Now()); err != nil {
			t.Error(err)
		}
		<-ended
		if s.posts != 1 || s.resolves != 0 {
			t.Errorf("posts=%d resolves=%d", s.posts, s.resolves)
		}
	})
}

// A settling that fails, runs out of time or panics leaves the post free.
func TestASettlingThatFailsLeavesThePostFree(t *testing.T) {
	for _, how := range []string{"an error", "its time ends", "a panic"} {
		t.Run(how, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				c, _, s, in := claimFixture()
				if err := c.SettleLeftDue(t.Context(), s, time.Now()); err != nil {
					t.Fatal(err)
				}
				time.Sleep(settleLeftEvery)
				ctx, cancel := t.Context(), context.CancelFunc(func() {})
				switch how {
				case "an error":
					s.resolveErr = errors.New("refused")
				case "its time ends":
					ctx, cancel = context.WithTimeout(ctx, time.Millisecond)
				case "a panic":
					s.panics = true
				}
				func() {
					defer cancel()
					defer func() { _ = recover() }()
					_ = c.SettleLeftDue(ctx, s, time.Now())
				}()
				if got, err := c.WithoutSettleWait().send(t.Context(), s, in); err != nil || got.Outcome != protocol.ReceiptAccepted {
					t.Fatalf("outcome %d, %v", got.Outcome, err)
				}
			})
		})
	}
}

// busyWhileLeft refuses every other post while the group's left one waits, as the helper does.
type busyWhileLeft struct {
	*sendNativeFake
	left    id.ID
	refuser refusingNative
}

func (n busyWhileLeft) PrepareSend(ctx context.Context, operation, attempt, group id.ID, body []byte, now, generation uint64) (native.PreparedSend, error) {
	n.mu.Lock()
	busy := attempt != n.left && n.confirmCalls == 0
	n.mu.Unlock()
	if busy {
		return n.refuser.PrepareSend(ctx, operation, attempt, group, body, now, generation)
	}
	return n.sendNativeFake.PrepareSend(ctx, operation, attempt, group, body, now, generation)
}

func newBusyWhileLeft(n *sendNativeFake, left id.ID) busyWhileLeft {
	return busyWhileLeft{sendNativeFake: n, left: left, refuser: refusingNative{sendNativeFake: n, refusals: 1 << 30, status: helperStatusBusy, calls: new([]id.ID)}}
}

// Two features post to one group: one settles the post that the other makes again. Neither waits for the other for good.
func TestTwoSendsToOneGroupDoNotWaitForEachOther(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		c, n, s, in := claimFixture()
		c.native = newBusyWhileLeft(n, in.AttemptID)
		next := in
		next.OperationID, next.AttemptID = id.New(), id.New()
		ended := make(chan struct{})
		go func() {
			defer close(ended)
			answers := &slowSession{sendSessionFake: s.sendSessionFake, accepted: sendReceipt(next.OperationID, next.AttemptID, in.GroupID, 12, 9, protocol.ReceiptAccepted)}
			if got, err := c.send(t.Context(), answers, next); err != nil || got.Outcome != protocol.ReceiptAccepted {
				t.Errorf("the next post: outcome %d, %v", got.Outcome, err)
			}
		}()
		time.Sleep(500 * time.Millisecond) // it settles the left one
		if got, err := c.send(t.Context(), s, in); err != nil || got.Outcome != protocol.ReceiptClosedNotAccepted {
			t.Errorf("the left post made again: outcome %d, %v", got.Outcome, err)
		}
		<-ended
		if s.posts != 1 || s.resolves != 1 {
			t.Errorf("posts=%d resolves=%d", s.posts, s.resolves)
		}
	})
}

// A send that must not wait asks the server nothing about the left post that keeps its group busy. The next tick does,
// not the round ten minutes later, and after a refusal it is asked about as seldom as any other.
func TestASendThatMustNotWaitLeavesTheQuestionToTheNextTick(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		c, n, s, in := claimFixture()
		c.native = newBusyWhileLeft(n, in.AttemptID)
		other := n.waiting[0]
		other.Group, other.Operation, other.Attempt = sendID(90), id.New(), id.New()
		n.waiting = append([]native.WaitingSend{other}, n.waiting...)
		next := in
		next.OperationID, next.AttemptID = id.New(), id.New()
		welcome := func(want error) {
			t.Helper()
			before, asked := time.Now(), s.resolves
			if _, err := c.WithoutSettleWait().send(t.Context(), s, next); !errors.Is(err, want) || s.resolves != asked || want != nil && time.Since(before) != 0 {
				t.Fatalf("after %v, %d questions: %v", time.Since(before), s.resolves-asked, err)
			}
		}
		tick := func(want int) {
			t.Helper()
			time.Sleep(time.Second)
			asked := s.resolves
			if err := c.SettleLeftDue(t.Context(), s, time.Now()); err != nil || s.resolves-asked != want {
				t.Fatalf("%d questions, want %d, %v", s.resolves-asked, want, err)
			}
		}
		tick(0)
		welcome(ErrGroupBusy)
		answer := s.resolveErr
		s.resolveErr = errors.New("refused")
		tick(1)
		if s.resolutions[0].AttemptID != in.AttemptID {
			t.Fatal("asked about a post that nobody waits for")
		}
		s.resolveErr = answer
		welcome(ErrGroupBusy)
		tick(0)
		time.Sleep(settleRetryFirst)
		welcome(ErrGroupBusy)
		tick(1)
		tick(0)
		n.waiting = n.waiting[:1]
		s.accepted = sendReceipt(next.OperationID, next.AttemptID, in.GroupID, 12, 9, protocol.ReceiptAccepted)
		welcome(nil)
		// The round still comes at its own time.
		time.Sleep(settleLeftEvery)
		s.resolveErr = errors.New("refused")
		tick(1)
		if s.resolutions[2].AttemptID != other.Attempt {
			t.Fatal("the round did not ask about the other post")
		}
	})
}
