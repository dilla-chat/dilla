package service

import (
	"context"
	"errors"
	"log/slog"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
)

// deferredSendHold is how long a send that the server deferred still counts as somebody's.
const deferredSendHold = 30 * time.Second

// A post whose settling failed is asked about again after settleRetryFirst, then after twice as long each time.
const settleRetryFirst, settleRetryMost = 10 * time.Second, 10 * time.Minute

// settleWarnEvery is how often the log says so of a post that the server keeps refusing to settle.
const settleWarnEvery = 24 * time.Hour

// settleLeftEvery is the time between two rounds of SettleLeftDue, and from the start to the first.
const settleLeftEvery = 10 * time.Minute

// The server has settleTickMost to answer about a post when the maintenance tick asks, which holds up the Bot's main
// loop, and settleSendMost when a send waits for it.
const settleTickMost, settleSendMost = 5 * time.Second, 30 * time.Second

// heldSends are the sends that somebody makes or is about to make again, counted by operation and attempt, and what
// settleLeft remembers of the others.
type heldSends struct {
	mu      sync.Mutex
	held    map[[2]id.ID]int
	refused map[[2]id.ID]settleRetry
	rounds  map[id.ID]settleRound
}

type settleRetry struct {
	wait   time.Duration
	at     time.Time
	warned time.Time
}

// settleRound is one installation's next round of SettleLeftDue, or the one under way: when it is or was due, and which
// posts it has asked about.
type settleRound struct {
	due   time.Time
	asked map[[2]id.ID]bool
}

// sendsHeld is the process's: every feature has a coordinator of its own, and one group.
var sendsHeld = heldSends{held: map[[2]id.ID]int{}, refused: map[[2]id.ID]settleRetry{}, rounds: map[id.ID]settleRound{}}

func (h *heldSends) hold(operation, attempt id.ID) (release func()) {
	key := [2]id.ID{operation, attempt}
	h.mu.Lock()
	defer h.mu.Unlock()
	h.held[key]++
	return func() {
		h.mu.Lock()
		defer h.mu.Unlock()
		if h.held[key]--; h.held[key] <= 0 {
			delete(h.held, key)
		}
	}
}

func (h *heldSends) has(operation, attempt id.ID) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.held[[2]id.ID{operation, attempt}] > 0
}

func (h *heldSends) mayAsk(operation, attempt id.ID, now time.Time) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	return !now.Before(h.refused[[2]id.ID{operation, attempt}].at)
}

// refusedAt counts a refusal, and answers whether the log should have it.
func (h *heldSends) refusedAt(operation, attempt id.ID, now time.Time) (warn bool) {
	key := [2]id.ID{operation, attempt}
	h.mu.Lock()
	defer h.mu.Unlock()
	r := h.refused[key]
	r.wait = min(max(2*r.wait, settleRetryFirst), settleRetryMost)
	r.at = now.Add(r.wait)
	if warn = r.warned.IsZero() || now.Sub(r.warned) >= settleWarnEvery; warn {
		r.warned = now
	}
	h.refused[key] = r
	return warn
}

func (h *heldSends) settled(operation, attempt id.ID) {
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.refused, [2]id.ID{operation, attempt})
}

// roundDue answers whether an installation's round is due or under way. The first is due settleLeftEvery after the first
// question.
func (h *heldSends) roundDue(installation id.ID, now time.Time) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	round, known := h.rounds[installation]
	if !known {
		h.rounds[installation] = settleRound{due: now.Add(settleLeftEvery), asked: map[[2]id.ID]bool{}}
	}
	return known && !now.Before(round.due)
}

// firstInRound answers whether the round has not asked about a post yet, and counts it as asked.
func (h *heldSends) firstInRound(installation, operation, attempt id.ID) bool {
	key := [2]id.ID{operation, attempt}
	h.mu.Lock()
	defer h.mu.Unlock()
	asked := h.rounds[installation].asked
	first := !asked[key]
	asked[key] = true
	return first
}

func (h *heldSends) endRound(installation id.ID, now time.Time) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.rounds[installation] = settleRound{due: now.Add(settleLeftEvery), asked: map[[2]id.ID]bool{}}
}

// SettleLeftDue settles the posts of every group that were left without an outcome, for a maintenance tick: most calls do
// nothing. The first round comes ten minutes after the start, when each feature has taken up its own posts again, and
// the next ten minutes after the end of the one before. A call asks about one post at most and does not wait long, since
// the tick holds up the Bot's main loop. An error is the helper's or the context's; a post that cannot be settled is in
// the log.
func (s *SendCoordinator) SettleLeftDue(ctx context.Context, session SendSession, now time.Time) error {
	installation := s.binding.Installation
	if !sendsHeld.roundDue(installation, now) {
		return nil
	}
	waiting, err := s.native.WaitingSends(ctx, nil)
	for _, w := range waiting {
		if !sendsHeld.has(w.Operation, w.Attempt) && sendsHeld.firstInRound(installation, w.Operation, w.Attempt) {
			_, err = s.settleOne(ctx, session, w, settleTickMost)
			return err
		}
	}
	sendsHeld.endRound(installation, now)
	return err
}

// settleLeft settles the group's post that was sealed and left without an outcome: its caller ran out of time before the
// server answered and makes it no more (a webhook delivery), or the Bot stopped then. The helper refuses the group's
// next post until it is settled. A post that somebody is still making is left alone. While the server refuses, it is
// asked more and more seldom. It answers whether it settled one.
func (s *SendCoordinator) settleLeft(ctx context.Context, session sendSession, group id.ID) bool {
	waiting, err := s.native.WaitingSends(ctx, &group)
	if err != nil {
		return false
	}
	settled := false
	for _, w := range waiting {
		if sendsHeld.has(w.Operation, w.Attempt) || !sendsHeld.mayAsk(w.Operation, w.Attempt, time.Now()) {
			continue
		}
		one, err := s.settleOne(ctx, session, w, settleSendMost)
		if err != nil {
			return settled
		}
		settled = settled || one
	}
	return settled
}

// settleOne asks the server about one post. It says for good whether it has the post; one that it does not have it never
// takes. So nothing is uploaded here, and nothing can be shown twice. The time limit is the server's alone: a call to the
// helper that is cut short ends the helper. The error is the context's.
func (s *SendCoordinator) settleOne(ctx context.Context, session sendSession, w native.WaitingSend, most time.Duration) (settled bool, err error) {
	resolution := client.BotMessageResolution{AttemptID: w.Attempt, PredecessorAttemptID: w.Predecessor, GroupID: w.Group, ExpectedGeneration: w.Generation, Epoch: w.Epoch, Class: w.Class, CiphertextSHA256: w.CiphertextSHA256}
	asking, stop := context.WithTimeout(ctx, most)
	receipt, err := session.ResolveBotMessage(asking, s.binding.Community, w.Operation, resolution)
	if err != nil && asking.Err() != nil {
		err = asking.Err()
	}
	stop()
	if err == nil {
		upload := client.BotMessageUpload{OperationID: w.Operation, AttemptID: w.Attempt, PredecessorAttemptID: w.Predecessor, ExpectedGeneration: w.Generation, Epoch: w.Epoch, Class: w.Class}
		receipt, err = s.confirm(ctx, w.Operation, receipt, upload, resolution)
	}
	if over := ctx.Err(); over != nil {
		// The caller's time is over, which says nothing about the post.
		return false, over
	}
	// ErrSendTerminal: after a restore the server cannot say. That is the outcome, and it is confirmed.
	if err != nil && !errors.Is(err, ErrSendTerminal) {
		if sendsHeld.refusedAt(w.Operation, w.Attempt, time.Now()) {
			slog.WarnContext(ctx, "bot send left without an outcome not settled", "code", failureClass(err))
		}
		return false, nil
	}
	sendsHeld.settled(w.Operation, w.Attempt)
	slog.InfoContext(ctx, "bot send left without an outcome settled", "outcome", receipt.Outcome)
	return true, nil
}
