package service

import (
	"context"
	"errors"
	"log/slog"
	"maps"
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

// heldSends are the sends that somebody makes or is about to make again, counted by operation and attempt, those that
// are being settled, and what settleLeft remembers of the others. A send is never held and claimed at the same time. Its
// lock is not held across a call to the helper or the server.
type heldSends struct {
	mu   sync.Mutex
	held map[[2]id.ID]int
	// claimed are the sends that are being settled. The channel is closed when the settling ends.
	claimed map[[2]id.ID]chan struct{}
	refused map[[2]id.ID]settleRetry
	rounds  map[id.ID]*settleRound
}

type settleRetry struct {
	wait   time.Duration
	at     time.Time
	warned time.Time
}

// settleRound is one installation's next round of SettleLeftDue, or the one under way: when it is or was due, and which
// posts it has asked about. wanted are the posts that a send ran into which could not wait: the next tick asks about
// them, also between two rounds.
type settleRound struct {
	due           time.Time
	asked, wanted map[[2]id.ID]bool
}

// sendsHeld is the process's: every feature has a coordinator of its own, and one group.
var sendsHeld = heldSends{held: map[[2]id.ID]int{}, claimed: map[[2]id.ID]chan struct{}{}, refused: map[[2]id.ID]settleRetry{}, rounds: map[id.ID]*settleRound{}}

// hold keeps a send from being settled until release. While it is being settled it is not held: then hold answers the
// channel that is closed when the settling ends.
func (h *heldSends) hold(operation, attempt id.ID) (release func(), claimed <-chan struct{}) {
	key := [2]id.ID{operation, attempt}
	h.mu.Lock()
	defer h.mu.Unlock()
	if settling, ok := h.claimed[key]; ok {
		return nil, settling
	}
	h.held[key]++
	return func() {
		h.mu.Lock()
		defer h.mu.Unlock()
		if h.held[key]--; h.held[key] <= 0 {
			delete(h.held, key)
		}
	}, nil
}

// claim takes a send to settle it, if nobody makes or settles it and its turn has come, which is asked under the same
// lock. Whoever makes the send again waits for release.
func (h *heldSends) claim(operation, attempt id.ID, turn func() bool) (release func(), ok bool) {
	key := [2]id.ID{operation, attempt}
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.held[key] > 0 || h.claimed[key] != nil || !turn() {
		return nil, false
	}
	ended := make(chan struct{})
	h.claimed[key] = ended
	return func() {
		h.mu.Lock()
		defer h.mu.Unlock()
		delete(h.claimed, key)
		close(ended)
	}, true
}

// mayAsk answers whether the wait after the last refusal is over. The caller holds the lock.
func (h *heldSends) mayAsk(operation, attempt id.ID, now time.Time) bool {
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

// round is an installation's round. The first is due settleLeftEvery after the first question. The caller holds the lock.
func (h *heldSends) round(installation id.ID, now time.Time) *settleRound {
	r := h.rounds[installation]
	if r == nil {
		r = &settleRound{due: now.Add(settleLeftEvery), asked: map[[2]id.ID]bool{}, wanted: map[[2]id.ID]bool{}}
		h.rounds[installation] = r
	}
	return r
}

// want has the next tick ask about a post, unless somebody makes or settles it, or the server refused it lately.
func (h *heldSends) want(installation, operation, attempt id.ID, now time.Time) {
	key := [2]id.ID{operation, attempt}
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.held[key] == 0 && h.claimed[key] == nil && h.mayAsk(operation, attempt, now) {
		h.round(installation, now).wanted[key] = true
	}
}

// beginTick answers whether an installation's round is due or under way, and which posts are wanted.
func (h *heldSends) beginTick(installation id.ID, now time.Time) (due bool, wanted map[[2]id.ID]bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	r := h.round(installation, now)
	return !now.Before(r.due), maps.Clone(r.wanted)
}

// turn answers whether a tick is to ask about a post: it is wanted, or the round that is due has not asked about it. It
// counts the post as asked. The caller holds the lock.
func (r *settleRound) turn(key [2]id.ID, due bool) bool {
	turn := r.wanted[key] || due && !r.asked[key]
	delete(r.wanted, key)
	if due {
		r.asked[key] = true
	}
	return turn
}

// endTick is for a tick that found nothing to ask: the round is over, and the posts that were wanted wait no more.
func (h *heldSends) endTick(installation id.ID, now time.Time, due bool, wanted map[[2]id.ID]bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	r := h.round(installation, now)
	maps.DeleteFunc(r.wanted, func(key [2]id.ID, _ bool) bool { return wanted[key] })
	if due {
		r.due, r.asked = now.Add(settleLeftEvery), map[[2]id.ID]bool{}
	}
}

// SettleLeftDue settles the posts of every group that were left without an outcome, for a maintenance tick: most calls do
// nothing. The first round comes ten minutes after the start, when each feature has taken up its own posts again, and
// the next ten minutes after the end of the one before. A post that keeps a send busy which must not wait (wantLeft) has
// its turn at the next call. A call asks about one post at most and does not wait long, since the tick holds up the
// Bot's main loop. An error is the helper's or the context's; a post that cannot be settled is in the log.
func (s *SendCoordinator) SettleLeftDue(ctx context.Context, session SendSession, now time.Time) error {
	installation := s.binding.Installation
	due, wanted := sendsHeld.beginTick(installation, now)
	if !due && len(wanted) == 0 {
		return nil
	}
	waiting, err := s.native.WaitingSends(ctx, nil)
	for _, w := range waiting {
		release, ok := sendsHeld.claim(w.Operation, w.Attempt, func() bool {
			return sendsHeld.round(installation, now).turn([2]id.ID{w.Operation, w.Attempt}, due)
		})
		if ok {
			_, err = s.settleClaimed(ctx, session, w, settleTickMost, release)
			return err
		}
	}
	sendsHeld.endTick(installation, now, due, wanted)
	return err
}

// settleLeft settles the group's post that was sealed and left without an outcome: its caller ran out of time before the
// server answered and makes it no more (a webhook delivery), or the Bot stopped then. The helper refuses the group's
// next post until it is settled. A post that somebody is still making is left alone. While the server refuses, it is
// asked more and more seldom. It answers whether it settled one. It waits for the server, up to settleSendMost: a send
// that must not wait calls wantLeft.
func (s *SendCoordinator) settleLeft(ctx context.Context, session sendSession, group id.ID) bool {
	waiting, err := s.native.WaitingSends(ctx, &group)
	if err != nil {
		return false
	}
	settled := false
	for _, w := range waiting {
		release, ok := sendsHeld.claim(w.Operation, w.Attempt, func() bool { return sendsHeld.mayAsk(w.Operation, w.Attempt, time.Now()) })
		if !ok {
			continue
		}
		one, err := s.settleClaimed(ctx, session, w, settleSendMost, release)
		if err != nil {
			return settled
		}
		settled = settled || one
	}
	return settled
}

// wantLeft is settleLeft for a send that must not wait: it asks the helper alone which post keeps the group busy, and
// the next maintenance tick asks the server about it.
func (s *SendCoordinator) wantLeft(ctx context.Context, group id.ID) {
	waiting, err := s.native.WaitingSends(ctx, &group)
	if err != nil {
		return
	}
	for _, w := range waiting {
		sendsHeld.want(s.binding.Installation, w.Operation, w.Attempt, time.Now())
	}
}

// settleClaimed is settleOne for a claimed post. The claim ends with it, whatever happens.
func (s *SendCoordinator) settleClaimed(ctx context.Context, session sendSession, w native.WaitingSend, most time.Duration, release func()) (settled bool, err error) {
	defer release()
	return s.settleOne(ctx, session, w, most)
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
