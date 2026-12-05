package livekit

import (
	"context"
	"crypto/subtle"
	"fmt"
	"sync"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/counter"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/media"
	"github.com/dilla-chat/dilla/internal/sframe"
)

// One stream across queued tracks (#214, Jonas 2026-12-04). The pool keeps one audio publication and one SFrame sender
// for as long as tracks follow one another in its room: a track's start attaches its provider to the stream's feed, and
// a switch only changes what feeds the publication. A receiver keeps its stream, decoder and replay window, and the
// sender's counters carry on across the switch: no new counter block per track, so no frame of the next track can make
// the receiver refuse the old track's tail as a replay. The stream is unpublished once no track uses it (the last one
// ended, was skipped or stopped, and no start is under way), as the last track's publication was before.
//
// Keying stays fail-closed. The stream's sender is keyed for exactly one epoch (and key) at a time; a track start or an
// epoch change moves it forward with a fresh durable counter block (RekeyRange), never back: an older epoch than the
// stream's is ignored (the stream is already under a newer key), and the same epoch under another key is refused.

// renewMargin is how many counters the stream's block must still hold (final fix wave A1). The whole queue shares one
// block while the epoch holds, so a block that runs below it is renewed for the same epoch (renew). One room's lifetime
// of 20 ms frames: no stream outlives its room, so a block holding that many cannot run out under it, and a renewal
// needs only one tick to land (epochPollInterval, 2 s, is 100 frames). Today a stream starts on a fresh 2^20 block and
// lives at most maxPublisherLifetime (90,000 frames), so the renewal is the backstop for a longer room or a faster
// frame rate, never a per-track cost.
const renewMargin = uint64(maxPublisherLifetime / media.LiveOpusSampleDuration)

// liveStream is the pool's publication for the tracks of one room generation.
type liveStream struct {
	generation uint64
	feed       *media.LiveOpusFeed
	sender     *sframe.Sender
	unpublish  func() error
	refs       int // tracks attached or attaching, and a hold (stream_hold.go); guarded by Pool.mu
	// logHoldEnded logs why a hold of the stream ended on its own (its bound, an epoch hint): the reason only.
	logHoldEnded func(reason string)

	// keyed names the epoch the sender is under (group, epoch, leaf and the key's hash). The lock is never taken while
	// holding Pool.mu.
	mu    sync.Mutex
	keyed spareBlock
}

func streamKey(group id.ID, epoch native.CallMediaEpoch) spareBlock {
	return spareBlock{group: group, epoch: epoch.Epoch, leaf: epoch.OwnLeaf, keyHash: spareKeyHash(epoch)}
}

func (b *spareBlock) same(other spareBlock) bool {
	return b.group == other.group && b.epoch == other.epoch && b.leaf == other.leaf &&
		subtle.ConstantTimeCompare(b.keyHash[:], other.keyHash[:]) == 1
}

// keyedFor reports whether the sender is under exactly epoch for group.
func (s *liveStream) keyedFor(group id.ID, epoch native.CallMediaEpoch) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.keyed.same(streamKey(group, epoch))
}

// keyTo moves the sender to epoch for group, when it is newer than the sender's. block is a counter block already
// reserved for epoch (the start's), or nil: then reserve reserves one, only when a rekey is needed. A block that is not
// used is skipped (its durable cursor is already past it), never used again.
func (s *liveStream) keyTo(group id.ID, epoch native.CallMediaEpoch, block *counter.Range, reserve func() (counter.Range, error)) error {
	want := streamKey(group, epoch)
	s.mu.Lock()
	defer s.mu.Unlock()
	switch {
	case s.keyed.same(want):
		return nil
	case s.keyed.group != group || s.keyed.leaf != epoch.OwnLeaf:
		return ErrEpochChanged
	case epoch.Epoch < s.keyed.epoch:
		return nil // the stream is under a newer epoch already: never back
	case epoch.Epoch == s.keyed.epoch:
		return ErrEpochChanged // the same epoch under another key
	}
	if block == nil {
		reserved, err := reserve()
		if err != nil {
			return fmt.Errorf("music livekit: sender counter reservation failed: %w", err)
		}
		block = &reserved
	}
	if err := s.sender.RekeyRange(epoch.BaseKey, uint16(epoch.OwnLeaf), epoch.Epoch, block.Start, block.End); err != nil { //nolint:gosec // G115: validateSenderEpoch bounds OwnLeaf to uint16
		return err
	}
	s.keyed = want
	return nil
}

// renew gives the sender a fresh block of the epoch it is under, for group, when its block holds fewer than
// renewMargin counters (final fix wave A1). left is what the block held. A stream under another epoch is left alone
// (keyTo moves it). The new block comes from reserve, whose durable cursor is past every block before it, so the
// counters move only forward and RekeyRange refuses any that would not. On a failed reservation the sender keeps its
// block: it spends what is left, then refuses (ErrCounterExhausted), never a counter twice, never plaintext.
func (s *liveStream) renew(group id.ID, epoch native.CallMediaEpoch, reserve func() (counter.Range, error)) (left uint64, renewed bool, err error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if !s.keyed.same(streamKey(group, epoch)) {
		return 0, false, nil
	}
	left = s.sender.Remaining()
	if left >= renewMargin {
		return left, false, nil
	}
	block, err := reserve()
	if err != nil {
		return left, false, err
	}
	if err := s.sender.RekeyRange(epoch.BaseKey, uint16(epoch.OwnLeaf), epoch.Epoch, block.Start, block.End); err != nil { //nolint:gosec // G115: validateSenderEpoch bounds OwnLeaf to uint16
		return left, false, err
	}
	return left, true, nil
}

// renewStream renews stream's block when it runs low (renew) and logs the outcome: a renewal at INFO, a failed one at
// WARN, with counts and the helper's error class only. A renewal that took the spare reserves the next one, for as
// long as the room lives. p may be nil (a session outside a pool): its reservation is then fresh.
func (p *Pool) renewStream(ctx context.Context, stream *liveStream, generation uint64, state counter.State, group id.ID, epoch native.CallMediaEpoch) {
	if stream == nil || state == nil {
		return
	}
	left, renewed, err := stream.renew(group, epoch, func() (counter.Range, error) {
		return p.reserveFor(ctx, state, group, epoch)
	})
	logger := music.PlaybackLogger(ctx)
	switch {
	case err != nil:
		logger.WarnContext(ctx, "bot music counter block renewal failed", "group_id", group.String(), "epoch", epoch.Epoch,
			"counters_left", left, "error_class", helper.Class(err))
	case renewed:
		logger.InfoContext(ctx, "bot music counter block renewed", "group_id", group.String(), "epoch", epoch.Epoch,
			"counters_left", left, "block_size", counter.BlockSize)
		if roomCtx := p.roomContext(generation); roomCtx != nil {
			go p.prepareSpare(client.WithBackground(roomCtx), state, group, epoch, generation)
		}
	}
}

// currentStreamKeyedFor reports whether the pool holds a live stream already under exactly epoch for group: a start
// then needs no counter block of its own.
func (p *Pool) currentStreamKeyedFor(group id.ID, epoch native.CallMediaEpoch) bool {
	p.mu.Lock()
	stream := p.stream
	live := stream != nil && !p.closed && !p.dead && p.generation == stream.generation
	p.mu.Unlock()
	return live && stream.keyedFor(group, epoch)
}

// newStream publishes a new stream in room for the source, under a sender for epoch on block.
func (p *Pool) newStream(ctx context.Context, room poolRoom, generation uint64, group id.ID, epoch native.CallMediaEpoch, block counter.Range, source sourceLifecycle) (*liveStream, error) {
	sender, err := sframe.NewSenderRange(epoch.BaseKey, uint16(epoch.OwnLeaf), epoch.Epoch, block.Start, block.End) //nolint:gosec // G115: validateSenderEpoch bounds OwnLeaf to uint16
	if err != nil {
		return nil, fmt.Errorf("music livekit: sender range initialization failed: %w", err)
	}
	feed := media.NewLiveOpusFeed()
	feed.OnSwitch(switchLogger(ctx, group))
	if err := attachSource(feed, source); err != nil {
		return nil, err
	}
	unpublish, err := p.backend.publish(room, feed, sender)
	if err != nil {
		_ = feed.Close()
		p.markDead(generation, err)
		return nil, err
	}
	return &liveStream{generation: generation, feed: feed, sender: sender, unpublish: unpublish, refs: 1, keyed: streamKey(group, epoch),
		logHoldEnded: holdLogger(ctx, group)}, nil
}

// joinStream attaches source to stream (the caller holds one of its references) once the stream's sender is under
// epoch, or, with no stream, publishes a new one for it. block is the start's reserved counter block, or nil when the
// stream was already under epoch. On failure the reference is released; a failed publication ends the room.
func (p *Pool) joinStream(ctx context.Context, room poolRoom, generation uint64, stream *liveStream, group id.ID, epoch native.CallMediaEpoch, block *counter.Range, state counter.State, source sourceLifecycle) (*liveStream, error) {
	reserve := func() (counter.Range, error) {
		block, err := p.reserveFor(ctx, state, group, epoch)
		if err != nil {
			return counter.Range{}, &reserveFailure{err}
		}
		return block, nil
	}
	if stream != nil {
		err := stream.keyTo(group, epoch, block, reserve)
		if err == nil {
			// The queue shares the stream's block: it is renewed before this track's first sample when it runs low.
			p.renewStream(ctx, stream, generation, state, group, epoch)
			err = attachSource(stream.feed, source)
		}
		if err != nil {
			_ = p.releaseStream(stream, source, false)
			return nil, err
		}
		return stream, nil
	}
	if block == nil {
		// The stream this start expected to join ended meanwhile: the new one needs a block of its own.
		reserved, err := reserve()
		if err != nil {
			return nil, fmt.Errorf("music livekit: sender counter reservation failed: %w", err)
		}
		block = &reserved
	}
	stream, err := p.newStream(ctx, room, generation, group, epoch, *block, source)
	if err != nil {
		return nil, err
	}
	p.mu.Lock()
	if p.stream == nil && p.generation == generation && !p.closed && !p.dead {
		p.stream = stream
	}
	p.mu.Unlock()
	return stream, nil
}

// reserveFailure is a counter reservation that failed inside joinStream: the start reports it as its counter_reserve
// stage, not track_publish.
type reserveFailure struct{ error }

func (e *reserveFailure) Unwrap() error { return e.error }

// providerSource is a source that plays through a provider (runtime.Session). A source without one (a test's stub)
// attaches nothing.
type providerSource interface {
	Provider() *media.LiveOpusProvider
}

func attachSource(feed *media.LiveOpusFeed, source sourceLifecycle) error {
	if ps, ok := source.(providerSource); ok && ps.Provider() != nil {
		return feed.Attach(ps.Provider())
	}
	return nil
}

// detachSource takes source off feed: played (the track ended on its own) lets a played-out track's in-flight last
// sample out and logs no cut (media.LiveOpusFeed.Detach); otherwise it is a cut (a skip, stop, failure or room end).
func detachSource(feed *media.LiveOpusFeed, source sourceLifecycle, played bool) {
	if ps, ok := source.(providerSource); ok && ps.Provider() != nil {
		if played {
			feed.Detach(ps.Provider())
		} else {
			feed.Cut(ps.Provider())
		}
	}
}

// releaseStream detaches source from stream and, when it was the stream's last track (or hold), unpublishes the stream.
// played is a track that ended on its own (detachSource). Once it returns no sample of source is handed out any more,
// except, for a played track, the last sample its provider already handed to the writer: the track's own final audio,
// which the writer's call returns even when this release closes the feed (media.LiveOpusFeed.Close); its next call is
// io.EOF. A hold's release passes a nil source.
func (p *Pool) releaseStream(stream *liveStream, source sourceLifecycle, played bool) error {
	detachSource(stream.feed, source, played)
	p.mu.Lock()
	stream.refs--
	last := stream.refs == 0
	if last && p.stream == stream {
		p.stream = nil
	}
	p.mu.Unlock()
	if !last {
		return nil
	}
	_ = stream.feed.Close()
	return stream.unpublish()
}

// holdLogger logs a stream hold that ended without the next track joining (stream_hold.go): the reason (bound,
// epoch_hint) and the call group, no names or item ids.
func holdLogger(ctx context.Context, group id.ID) func(string) {
	logger, ctx := music.PlaybackLogger(ctx), context.WithoutCancel(ctx)
	return func(reason string) {
		logger.InfoContext(ctx, "bot music stream hold ended", "group_id", group.String(), "reason", reason)
	}
}

// switchLogger logs each switch of the stream's feed: when the old track's last sample and the next one's first were
// handed to the writer (wall-clock ms), the hand-off between them, the samples the old track handed out and whether it
// was cut (detached). The music timing test reads it as the Bot's leg of a switch; it carries no names or item ids.
func switchLogger(ctx context.Context, group id.ID) func(media.FeedSwitch) {
	logger, ctx := music.PlaybackLogger(ctx), context.WithoutCancel(ctx)
	return func(s media.FeedSwitch) {
		logger.InfoContext(ctx, "bot music track switch", "group_id", group.String(),
			"old_last_ms", s.Ended.UnixMilli(), "new_first_ms", s.Started.UnixMilli(),
			"handoff_ms", s.Started.Sub(s.Ended).Milliseconds(), "old_samples", s.Samples, "cut", s.Detached)
	}
}
