package livekit

import "context"

// A track whose input ended still plays the tail its bounded queue holds (up to a second). The pool keeps that track
// in a draining slot beside the active one until the tail has played out; the next track is saved and started
// meanwhile, and attached to the same stream behind it (stream.go): the stream's feed plays it right after the draining
// one's last sample, so the two never overlap, on the same publication and sender (#214).

// inputEnder is a source whose input can end before its audio does (runtime.Session).
type inputEnder interface{ InputDone() <-chan struct{} }

func inputEnded(source sourceLifecycle) bool {
	ender, ok := source.(inputEnder)
	if !ok {
		return false
	}
	select {
	case <-ender.InputDone():
		return true
	default:
		return false
	}
}

// demoteLocked moves the active track to the draining slot once its input ended (and it is not paused), when the
// slot is free.
func (p *Pool) demoteLocked() {
	a := p.active
	if a == nil || p.draining != nil || !inputEnded(a.source) || sourceIsPaused(a.source) {
		return
	}
	p.active, p.draining = nil, a
}

// waitSlotLocked returns with p.mu held once a new publication may take the active slot: nothing is active or
// starting, or the active track's input ended and it moved to the draining slot. When the draining slot is still
// taken by the track before it (a track shorter than its queue), it waits for that one to end, or for ctx. Anything
// else active is ErrPoolBusy.
func (p *Pool) waitSlotLocked(ctx context.Context) error {
	for {
		if p.closed || p.dead {
			return p.currentErrorLocked()
		}
		p.demoteLocked()
		if p.active == nil && !p.connecting {
			return nil
		}
		if p.connecting || p.draining == nil || !inputEnded(p.active.source) || sourceIsPaused(p.active.source) {
			return ErrPoolBusy
		}
		wait := p.draining.done
		p.mu.Unlock()
		select {
		case <-wait:
			p.mu.Lock()
		case <-ctx.Done():
			p.mu.Lock()
			return ctx.Err()
		}
	}
}
