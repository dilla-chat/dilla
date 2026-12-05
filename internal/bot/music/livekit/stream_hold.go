package livekit

import (
	"errors"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/id"
)

// A stream hold keeps the pool's stream published across an advance or a skip (gpui13). The next track's start runs
// its call, provider, encoder, catch-up, epoch and room stages before it joins the stream, and that took 1.74 s live:
// longer than the tail the track before it still plays (at most a second). Without the hold the tail drains, the last
// reference goes and the stream is unpublished, so the next track publishes a new one and the listeners hear a gap.
//
// The supervisor takes a hold before it advances or closes the track for a skip. While the hold lives the stream keeps
// one reference of its own, and its empty feed sends encrypted silent frames, under the sender that keeps running, so
// the counters carry on. The hold ends at the first of:
//   - the next start joins the stream: the start takes the hold's reference over, so the count never falls to zero;
//   - its owner releases it (the start failed, was cancelled or found nothing to start, a stop, a pause or a leave);
//   - StreamHoldLimit passed on the pool's clock (a start that hangs never leaves an empty publication behind);
//   - a handshake or epoch hint for the stream's call group (the call's epoch may have moved: no silent frame goes
//     out under the old epoch's key after it; the next start publishes under the new epoch);
//   - the room ends or the pool is closed (no silence is published into a dead room).
//
// A pool holds at most one hold: a new one (skip, then skip) takes its own reference before the old one is ended.

// StreamHoldLimit bounds a stream hold: a next start slower than this publishes a new stream.
const StreamHoldLimit = 3 * time.Second

// streamHold is one hold of a pool's stream. ended and stopWatch are guarded by Pool.mu.
type streamHold struct {
	stream    *liveStream
	timer     music.Timer
	stopWatch func()
	ended     bool
}

// HoldStream holds the stream this track plays through (music.StreamHolder): it stays published, sending silence,
// until the next start joins it or release is called, for at most StreamHoldLimit. ok is false when there is no live
// stream to hold (it was unpublished, or the room ended). release is idempotent.
func (s *Session) HoldStream() (release func(), ok bool) {
	if s == nil || s.pool == nil {
		return nil, false
	}
	return s.pool.holdStream(s.generation)
}

var _ music.StreamHolder = (*Session)(nil)

func (p *Pool) holdStream(generation uint64) (func(), bool) {
	p.mu.Lock()
	stream := p.stream
	if p.closed || p.dead || p.generation != generation || stream == nil || stream.generation != generation {
		p.mu.Unlock()
		return nil, false
	}
	stream.refs++ // before the old hold lets go of its own
	h := &streamHold{stream: stream}
	endOld := p.endHoldLocked(p.hold)
	p.hold = h
	after := p.holdAfter
	if after == nil {
		after = func(d time.Duration, fn func()) music.Timer { return time.AfterFunc(d, fn) }
	}
	h.timer = after(StreamHoldLimit, func() { p.endHold(h, "bound") })
	watch := p.callGuards.Watch
	p.mu.Unlock()
	if endOld != nil {
		endOld()
	}
	if watch != nil {
		// Watch may subscribe to the group's hints on dillad first: it must not hold up the caller.
		go p.watchHold(h, watch)
	}
	return func() { p.endHold(h, "") }, true
}

// watchHold ends h on the first handshake or epoch hint for its stream's call group.
func (p *Pool) watchHold(h *streamHold, watch func(id.ID, func()) func()) {
	h.stream.mu.Lock()
	group := h.stream.keyed.group
	h.stream.mu.Unlock()
	stop := watch(group, func() { p.endHold(h, "epoch_hint") })
	p.mu.Lock()
	if h.ended {
		p.mu.Unlock()
		stop()
		return
	}
	h.stopWatch = stop
	p.mu.Unlock()
}

// endHold ends h, when it has not ended yet, and logs why it ended when reason is not empty.
func (p *Pool) endHold(h *streamHold, reason string) {
	p.mu.Lock()
	end := p.endHoldLocked(h)
	p.mu.Unlock()
	if end == nil {
		return
	}
	if reason != "" {
		if h.stream.logHoldEnded != nil {
			h.stream.logHoldEnded(reason)
		}
	}
	end()
}

// endHoldLocked marks h ended and returns what releases its reference, to run once p.mu is released; nil when h is nil
// or ended already.
func (p *Pool) endHoldLocked(h *streamHold) func() {
	if h == nil || h.ended {
		return nil
	}
	h.ended = true
	if p.hold == h {
		p.hold = nil
	}
	timer, stop := h.timer, h.stopWatch
	return func() {
		if timer != nil {
			timer.Stop()
		}
		if stop != nil {
			stop()
		}
		if err := p.releaseStream(h.stream, nil, false); err != nil {
			p.markDead(h.stream.generation, errors.New("music livekit: track unpublication failed"))
		}
	}
}

// adoptHoldLocked hands the hold's reference on stream to a joining start: the hold ends without releasing it. It
// returns what stops the hold's timer and watch, to run once p.mu is released, or nil when stream is not held.
func (p *Pool) adoptHoldLocked(stream *liveStream) (func(), bool) {
	h := p.hold
	if h == nil || h.ended || h.stream != stream {
		return nil, false
	}
	h.ended = true
	p.hold = nil
	timer, stop := h.timer, h.stopWatch
	return func() {
		if timer != nil {
			timer.Stop()
		}
		if stop != nil {
			stop()
		}
	}, true
}
