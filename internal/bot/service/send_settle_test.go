package service

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"log/slog"
	"strings"
	"testing"
	"testing/synctest"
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

func isHeld(in SendInput) bool {
	sendsHeld.mu.Lock()
	defer sendsHeld.mu.Unlock()
	return sendsHeld.held[[2]id.ID{in.OperationID, in.AttemptID}] > 0
}

// A post without an outcome is settled for the next one only when nobody makes it any more: to settle it closes it at
// the server, which would then refuse the upload that is under way, or that the server only put off.
func TestASendSettlesAPostWithoutAnOutcomeOnlyWhenNobodyMakesIt(t *testing.T) {
	c, n, s, in := sendFixture()
	left := native.WaitingSend{Group: in.GroupID, Operation: sendID(40), Attempt: sendID(41), Generation: 12, Epoch: 9, CiphertextSHA256: sha256.Sum256([]byte("ciphertext"))}
	n.waiting = []native.WaitingSend{left}
	closed := sendReceipt(left.Operation, left.Attempt, in.GroupID, 12, 9, protocol.ReceiptClosedNotAccepted)
	s.resolveReceipt = &closed
	var calls []id.ID
	c.native = refusingNative{sendNativeFake: n, refusals: 2, status: helperStatusBusy, calls: &calls}
	ps := postingSession{sendSessionFake: s, accepted: sendReceipt(in.OperationID, in.AttemptID, in.GroupID, in.ExpectedGeneration, 9, protocol.ReceiptAccepted)}

	release, _ := sendsHeld.hold(left.Operation, left.Attempt)
	c.settlePoll, c.settleWait = time.Millisecond, time.Microsecond
	var status *helper.StatusError
	if _, err := c.send(t.Context(), ps, in); !errors.As(err, &status) || s.resolves != 0 {
		t.Fatalf("beside a send under way: resolves=%d, %v", s.resolves, err)
	}
	release()
	got, err := c.send(t.Context(), ps, in)
	if err != nil || got.Outcome != protocol.ReceiptAccepted || s.resolves != 1 || s.resolutions[0].AttemptID != left.Attempt || n.confirmCalls != 2 || s.posts != 1 {
		t.Fatalf("after it: outcome=%d resolves=%d confirms=%d posts=%d, %v", got.Outcome, s.resolves, n.confirmCalls, s.posts, err)
	}
	if isHeld(in) {
		t.Fatal("a finished send is still held")
	}

	in.OperationID, in.AttemptID = sendID(50), sendID(51)
	s.postErr = client.ErrNoGateway
	if _, err := c.send(t.Context(), ps, in); !client.IsDeferred(err) || !isHeld(in) {
		t.Fatalf("a send that was put off is not held: %v", err)
	}
}

// A server that refuses to settle a post is not asked again each second, and the log says why it refused.
func TestARefusedSettleBacksOffAndSaysWhy(t *testing.T) {
	c, n, s, in := sendFixture()
	left := native.WaitingSend{Group: in.GroupID, Operation: id.New(), Attempt: id.New(), Generation: 12, Epoch: 9, CiphertextSHA256: sha256.Sum256([]byte("ciphertext"))}
	n.waiting = []native.WaitingSend{left}
	s.resolveErr = &client.APIError{Status: 403, Code: "E_FORBIDDEN", Outcome: client.OutcomeDefinitive}
	var calls []id.ID
	c.native = refusingNative{sendNativeFake: n, refusals: 1 << 30, status: helperStatusBusy, calls: &calls}
	c.settlePoll, c.settleWait = time.Millisecond, 50*time.Millisecond
	var logs bytes.Buffer
	previous := slog.Default()
	slog.SetDefault(slog.New(slog.NewTextHandler(&logs, nil)))
	t.Cleanup(func() { slog.SetDefault(previous) })
	if _, err := c.send(t.Context(), s, in); err == nil || len(calls) < 3 {
		t.Fatalf("the group did not stay busy: %d tries, %v", len(calls), err)
	}
	if lines := strings.Count(logs.String(), "not settled"); s.resolves != 1 || lines != 1 || !strings.Contains(logs.String(), "code=E_FORBIDDEN") {
		t.Fatalf("resolves=%d, log:\n%s", s.resolves, logs.String())
	}
	for _, secret := range []id.ID{left.Operation, left.Attempt, left.Group} {
		if strings.Contains(logs.String(), secret.String()) {
			t.Fatal("the log names an id")
		}
	}
}

func TestTheWaitBetweenRefusedSettlesGrowsToTenMinutes(t *testing.T) {
	h := heldSends{refused: map[[2]id.ID]settleRetry{}}
	operation, attempt := sendID(1), sendID(2)
	now := time.Unix(1_800_000_000, 0)
	for i, seconds := range []int{10, 20, 40, 80, 160, 320, 600, 600} {
		want := time.Duration(seconds) * time.Second
		if !h.mayAsk(operation, attempt, now) {
			t.Fatalf("not asked again before the wait of %v", want)
		}
		if warn := h.refusedAt(operation, attempt, now); warn != (i == 0) {
			t.Fatalf("refusal %d: warn=%v, want one warning", i, warn)
		}
		if h.mayAsk(operation, attempt, now.Add(want-time.Millisecond)) {
			t.Fatalf("asked again before %v", want)
		}
		now = now.Add(want)
	}
	warnings := 0
	for end := now.Add(48 * time.Hour); now.Before(end); now = now.Add(10 * time.Minute) {
		if h.refusedAt(operation, attempt, now) {
			warnings++
		}
	}
	if warnings != 2 {
		t.Fatalf("%d warnings in two more days, want one a day", warnings)
	}
	h.settled(operation, attempt)
	if len(h.refused) != 0 {
		t.Fatal("a settled post is still counted")
	}
}

// Where nobody posts any more, a post left without an outcome is settled at the maintenance tick: not at the start, when
// a feature may still take its own up again, but ten minutes later, and then every ten minutes. Whatever makes the tick's
// coordinator anew (each pass does) does not start the time again.
func TestTheTickSettlesPostsLeftWithoutAnOutcomeEveryTenMinutes(t *testing.T) {
	c, n, s, in := sendFixture()
	c.binding.Installation = id.New()
	left := func(at byte, group id.ID) native.WaitingSend {
		return native.WaitingSend{Group: group, Operation: sendID(at), Attempt: sendID(at + 1), Generation: 12, Epoch: 9, CiphertextSHA256: sha256.Sum256([]byte("ciphertext"))}
	}
	held, first, second := left(70, in.GroupID), left(72, sendID(90)), left(74, sendID(91))
	n.waiting = []native.WaitingSend{held, first}
	release, _ := sendsHeld.hold(held.Operation, held.Attempt)
	defer release()
	start := time.Unix(1_800_000_000, 0)
	tick := func(after time.Duration) int {
		t.Helper()
		before := s.resolves
		again := *c
		if err := again.SettleLeftDue(t.Context(), s, start.Add(after)); err != nil {
			t.Fatal(err)
		}
		return s.resolves - before
	}
	answer := func(w native.WaitingSend) {
		r := sendReceipt(w.Operation, w.Attempt, w.Group, 12, 9, protocol.ReceiptClosedNotAccepted)
		s.resolveReceipt = &r
	}
	answer(first)
	for _, early := range []time.Duration{0, 10 * time.Second, 10*time.Minute - time.Second} {
		if tick(early) != 0 {
			t.Fatalf("settled %v after the start", early)
		}
	}
	if tick(10*time.Minute) != 1 || s.resolutions[0].AttemptID != first.Attempt || s.resolutions[0].GroupID != first.Group || n.confirmCalls != 1 {
		t.Fatalf("after ten minutes: resolutions=%+v confirms=%d", s.resolutions, n.confirmCalls)
	}
	n.waiting = []native.WaitingSend{held}
	if tick(10*time.Minute+10*time.Second) != 0 {
		t.Fatal("asked about a post that is being made")
	}
	n.waiting = []native.WaitingSend{second}
	answer(second)
	if tick(11*time.Minute) != 0 || tick(21*time.Minute) != 1 || s.posts != 0 {
		t.Fatalf("the next ten minutes: resolves=%d posts=%d", s.resolves, s.posts)
	}
	n.waitingErr = helper.ErrClosed
	if err := c.SettleLeftDue(t.Context(), s, start.Add(22*time.Minute)); !errors.Is(err, helper.ErrClosed) {
		t.Fatalf("a helper that is gone is not reported: %v", err)
	}
}

// hangingSession takes the question about a post and never answers.
type hangingSession struct {
	*sendSessionFake
	asked []id.ID
}

func (s *hangingSession) ResolveBotMessage(ctx context.Context, _, _ id.ID, r client.BotMessageResolution) (protocol.SendReceipt, error) {
	s.asked = append(s.asked, r.AttemptID)
	<-ctx.Done()
	return protocol.SendReceipt{}, errors.New("request failed")
}

// The tick runs in the Bot's main loop, so a server that never answers holds it up for one short question at a time, and
// the posts after the first have their turn too.
func TestATickAsksAboutOnePostAndDoesNotWaitLong(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		c, n, s, _ := sendFixture()
		c.binding.Installation = id.New()
		for at := byte(100); at < 103; at++ {
			n.waiting = append(n.waiting, native.WaitingSend{Group: sendID(at), Operation: id.New(), Attempt: id.New(), Generation: 12, Epoch: 9, CiphertextSHA256: sha256.Sum256([]byte("ciphertext"))})
		}
		var logs bytes.Buffer
		previous := slog.Default()
		slog.SetDefault(slog.New(slog.NewTextHandler(&logs, nil)))
		defer slog.SetDefault(previous)
		hanging := &hangingSession{sendSessionFake: s}
		tick := func() time.Duration {
			t.Helper()
			before := time.Now()
			if err := c.SettleLeftDue(t.Context(), hanging, before); err != nil {
				t.Fatal(err)
			}
			return time.Since(before)
		}
		tick()
		for round := 1; round <= 2; round++ {
			time.Sleep(10 * time.Minute)
			hanging.asked = nil
			for i, w := range n.waiting {
				if took := tick(); took != 5*time.Second || len(hanging.asked) != i+1 || hanging.asked[i] != w.Attempt {
					t.Fatalf("round %d, tick %d: took %v, asked about %d posts", round, i, took, len(hanging.asked))
				}
				time.Sleep(10 * time.Second)
			}
			if tick() != 0 || len(hanging.asked) != 3 {
				t.Fatalf("round %d does not end: %d questions", round, len(hanging.asked))
			}
		}
		if got := logs.String(); strings.Count(got, "not settled") != 3 || strings.Count(got, "code=timeout") != 3 {
			t.Fatalf("want one line for each post:\n%s", got)
		}
	})
}
