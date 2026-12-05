// Package livekit joins a call as an audio-only LiveKit music publisher.
package livekit

import (
	"context"
	"crypto/subtle"
	"errors"
	"fmt"
	"sync"
	"sync/atomic"
	"time"

	lksdk "github.com/livekit/server-sdk-go/v2"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/music/counter"
	"github.com/dilla-chat/dilla/internal/bot/music/runtime"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/media"
	"github.com/dilla-chat/dilla/internal/sframe"
)

var (
	ErrBinding      = errors.New("music livekit: call media binding rejected")
	ErrEpochChanged = errors.New("music livekit: call media epoch changed")
	// ErrRoomConnection is a room that could not connect: a transport failure, not the track's (it matches
	// music.ErrConnectionEnded, so the track stays, paused).
	ErrRoomConnection error = &connectionEnded{text: "music livekit: room connection failed"}
	// ErrLeafMissing is an epoch whose roster does not hold the Bot's own leaf exactly once: its leaf was removed from
	// the call group. It matches ErrBinding.
	ErrLeafMissing = fmt.Errorf("music livekit: the Bot's own leaf is not in the call's roster: %w", ErrBinding)
)

// epochFailure names why a call's media epoch could not be used (music.EpochReason) and keeps its cause.
type epochFailure struct {
	error
	reason string
}

func (e *epochFailure) Unwrap() error       { return e.error }
func (e *epochFailure) EpochReason() string { return e.reason }
func (e *epochFailure) Is(target error) bool {
	return target == ErrLeafMissing && e.reason == "leaf_missing"
}

// epochFailureOf gives an epoch failure its reason: leaf_missing (the Bot's leaf left the roster), epoch_stale (the
// epoch went back or changed under the Bot) or, for a lookup the helper refused with a status, group_unknown. Any
// other error is returned as it is.
func epochFailureOf(err error, lookup bool) error {
	var status *helper.StatusError
	switch {
	case err == nil:
		return nil
	case errors.Is(err, ErrLeafMissing), errors.Is(err, native.ErrCallEpochOwnLeafMissing):
		return &epochFailure{error: err, reason: "leaf_missing"}
	case errors.Is(err, ErrEpochChanged):
		return &epochFailure{error: err, reason: "epoch_stale"}
	case lookup && errors.As(err, &status):
		return &epochFailure{error: err, reason: "group_unknown"}
	}
	return err
}

const epochPollInterval = 2 * time.Second
const maxPublisherLifetime = 30 * time.Minute

// EpochSource fetches the helper's current call media epoch. Implementations
// must return errors without including key material in diagnostics.
type EpochSource interface {
	CallMediaEpoch(context.Context, id.ID) (native.CallMediaEpoch, error)
}

type publisherRoom interface{ Disconnect() }

type sourceLifecycle interface {
	Done() <-chan struct{}
	Wait() error
	Close() error
}

// Session owns one LiveKit track publication and its bounded music encoder
// session. A standalone session also owns its room; a pooled session leaves
// the authorized room connected when the track completes.
type Session struct {
	room       publisherRoom
	source     sourceLifecycle
	cancel     context.CancelFunc
	done       chan struct{}
	unpublish  func() error
	stopParent func() bool
	pool       *Pool
	generation uint64
	sender     *sframe.Sender
	stream     *liveStream // a pooled track's stream (stream.go); sender is its sender
	// endedOnItsOwn marks a pooled track whose source ended by itself, played out or failed, before its finish: seen by
	// monitorPooled, or by finish itself when another closer (session.Session) woke on the same end first. Its unpublish
	// then detaches it (media.LiveOpusFeed.Detach): a cut unless its provider drained. A skip or stop closes the
	// publisher before the source ends, so it never sets it; a room end, epoch failure or lifetime bound that races a
	// natural end can.
	endedOnItsOwn atomic.Bool
	mu            sync.RWMutex
	err           error
	once          sync.Once
}

// Start validates the call/group binding, obtains the current MLS sender,
// connects with auto-subscribe disabled, and publishes the source's bounded
// Opus provider. lifetime is mandatory to bound credential and key exposure.
func Start(ctx context.Context, call client.Call, boundGroup id.ID, epochs EpochSource, source *runtime.Session, lifetime time.Duration) (*Session, error) {
	if ctx == nil || epochs == nil || source == nil || lifetime <= 0 || lifetime > maxPublisherLifetime || call.CallID.IsZero() || call.GroupID.IsZero() ||
		boundGroup.IsZero() || call.GroupID != boundGroup || call.LiveKitURL == "" || call.Token == "" {
		return nil, ErrBinding
	}
	ctx = client.WithoutCooperativeStop(client.WithBackground(ctx))
	epoch, err := epochs.CallMediaEpoch(ctx, boundGroup)
	if err == nil {
		err = validateSenderEpoch(epoch)
	}
	if err = startStage(ctx, "media_epoch", err); err != nil {
		_ = source.Close()
		return nil, err
	}
	state, ok := epochs.(counter.State)
	if !ok {
		_ = source.Close()
		return nil, startStage(ctx, "counter_reserve", ErrBinding)
	}
	sender, err := senderForReservedEpoch(ctx, state, boundGroup, epoch)
	if err = startStage(ctx, "counter_reserve", err); err != nil {
		_ = source.Close()
		return nil, err
	}

	if err := ctx.Err(); err != nil {
		_ = source.Close()
		return nil, startStage(ctx, "room_connect", err)
	}
	runCtx, cancel := context.WithCancel(ctx)
	callback := publisherRoomCallback(cancel)
	logger := newSDKLogger(ctx)
	room, err := lksdk.ConnectToRoomWithToken(call.LiveKitURL, call.Token, callback, lksdk.WithAutoSubscribe(false), lksdk.WithLogger(logger))
	if err != nil {
		cancel()
		_ = source.Close()
		return nil, startStage(ctx, "room_connect", connectionFailure(logger.wrap(err)))
	}
	if err := runCtx.Err(); err != nil {
		room.Disconnect()
		cancel()
		_ = source.Close()
		return nil, startStage(ctx, "room_connect", err)
	}
	if err := revalidateEpoch(runCtx, boundGroup, epochs, epoch); err != nil {
		room.Disconnect()
		cancel()
		_ = source.Close()
		return nil, startStage(ctx, "room_connect", err)
	}
	_ = startStage(ctx, "room_connect", nil)
	if _, err := media.PublishLiveOpus(room, source.Provider(), sender); err != nil {
		room.Disconnect()
		cancel()
		_ = source.Close()
		return nil, startStage(ctx, "track_publish", err)
	}
	if err := runCtx.Err(); err != nil {
		room.Disconnect()
		cancel()
		_ = source.Close()
		return nil, startStage(ctx, "track_publish", err)
	}
	_ = startStage(ctx, "track_publish", nil)
	s := &Session{room: room, source: source, cancel: cancel, done: make(chan struct{})}
	go s.monitor(runCtx, boundGroup, epochs, epoch, lifetime)
	return s, nil
}

func senderForReservedEpoch(ctx context.Context, state counter.State, group id.ID, epoch native.CallMediaEpoch) (*sframe.Sender, error) {
	if ctx == nil || state == nil || group.IsZero() {
		return nil, ErrBinding
	}
	if err := validateSenderEpoch(epoch); err != nil {
		return nil, err
	}
	// Keep the narrowing bound beside the conversion for the publisher's
	// authorization boundary, even though validateSenderEpoch checks it too.
	if epoch.OwnLeaf > uint64(^uint16(0)) {
		return nil, ErrBinding
	}
	leaf := uint16(epoch.OwnLeaf)
	reserved, err := counter.Reserve(ctx, state, group, epoch.Epoch, leaf)
	if err != nil {
		return nil, fmt.Errorf("music livekit: sender counter reservation failed: %w", err)
	}
	sender, err := sframe.NewSenderRange(epoch.BaseKey, leaf, epoch.Epoch, reserved.Start, reserved.End)
	if err != nil {
		return nil, fmt.Errorf("music livekit: sender range initialization failed: %w", err)
	}
	return sender, nil
}

func validateSenderEpoch(epoch native.CallMediaEpoch) error {
	if epoch.OwnLeaf > uint64(^uint16(0)) || allZero(epoch.BaseKey[:]) {
		return ErrBinding
	}
	found := false
	for _, member := range epoch.Roster {
		if member.Leaf == epoch.OwnLeaf {
			if found {
				return ErrLeafMissing
			}
			found = true
		}
	}
	if !found {
		return ErrLeafMissing
	}
	return nil
}

func (s *Session) monitor(ctx context.Context, groupID id.ID, epochs EpochSource, initial native.CallMediaEpoch, lifetime time.Duration) {
	defer close(s.done)
	ticker := time.NewTicker(epochPollInterval)
	defer ticker.Stop()
	timer := time.NewTimer(lifetime)
	defer timer.Stop()
	var terminal error
	finished := false
	sourceDone := s.source.Done()
	for !finished {
		select {
		case <-ctx.Done():
			terminal = ctx.Err()
			finished = true
		case <-timer.C:
			terminal = context.DeadlineExceeded
			finished = true
		case <-sourceDone:
			if sourceIsPaused(s.source) {
				sourceDone = nil
				continue
			}
			terminal = s.source.Wait()
			finished = true
		case <-ticker.C:
			terminal = revalidateEpoch(ctx, groupID, epochs, initial)
			finished = terminal != nil
		}
	}
	s.finish(terminal)
}

func revalidateEpoch(ctx context.Context, callID id.ID, epochs EpochSource, initial native.CallMediaEpoch) error {
	current, err := epochs.CallMediaEpoch(ctx, callID)
	if err != nil {
		return fmt.Errorf("music livekit: call media key lookup failed: %w", err)
	}
	return epochStillBound(current, initial)
}

func publisherRoomCallback(cancel context.CancelFunc) *lksdk.RoomCallback {
	return &lksdk.RoomCallback{OnDisconnected: cancel}
}

func epochStillBound(current, initial native.CallMediaEpoch) error {
	if current.Epoch != initial.Epoch || current.OwnLeaf != initial.OwnLeaf ||
		subtle.ConstantTimeCompare(current.BaseKey[:], initial.BaseKey[:]) != 1 {
		return ErrEpochChanged
	}
	if err := validateSenderEpoch(current); err != nil {
		return err
	}
	return nil
}

func (s *Session) finish(err error) {
	var unpublishErr error
	s.once.Do(func() {
		if sourceEnded(s.source) {
			// The source ended on its own before this finish, whoever runs it: session.Session wakes on the same
			// end and closes the publisher first about half the time. Read before s.cancel, which can end it too.
			s.endedOnItsOwn.Store(true)
		}
		s.mu.Lock()
		s.err = err
		s.mu.Unlock()
		s.cancel()
		if s.stopParent != nil {
			s.stopParent()
		}
		if s.unpublish != nil {
			unpublishErr = s.unpublish()
		}
		if s.room != nil {
			s.room.Disconnect()
		}
		_ = s.source.Close()
	})
	if unpublishErr != nil && s.pool != nil {
		// Known gap (final fix wave A4, follow-up): a /stop whose unpublish fails because the room is being torn down
		// (the last member left, dillad deleting the room) marks the pool dead here, first, with this cause. The room's
		// ROOM_DELETED disconnect that follows is then a no-op in markDead (already dead), so the room-ended report never
		// runs and the starter's CallEnded stays false until a member's play prepares a call again. The queue is already
		// stopped by the user and a dead pool waits for an explicit play's Reset, so what is lost is the call-end handling
		// the report drives (CallEnded), not audio. Not fixed here: letting a later call end override an earlier dead cause
		// changes markDead's once-per-generation contract.
		s.pool.markDead(s.generation, errors.New("music livekit: track unpublication failed"))
	}
}

// Done closes after room and encoder cleanup have completed.
func (s *Session) Done() <-chan struct{} { return s.done }

// Wait blocks until cleanup completes and returns the terminal reason.
func (s *Session) Wait() error {
	<-s.done
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.err
}

// Close immediately stops publishing and waits for cleanup.
func (s *Session) Close() error {
	s.finish(context.Canceled)
	<-s.done
	s.mu.RLock()
	defer s.mu.RUnlock()
	return s.err
}

func allZero(b []byte) bool {
	var v byte
	for _, x := range b {
		v |= x
	}
	return v == 0
}

// sourceEnded reports a source whose Done already closed while it was not paused: it ended by itself (played out, or
// its encoder failed). A skip or stop never closes it first: session.Session closes the publisher before the encoder.
func sourceEnded(source sourceLifecycle) bool {
	select {
	case <-source.Done():
		return !sourceIsPaused(source)
	default:
		return false
	}
}

func sourceIsPaused(source sourceLifecycle) bool {
	p, ok := source.(interface{ Paused() bool })
	return ok && p.Paused()
}
