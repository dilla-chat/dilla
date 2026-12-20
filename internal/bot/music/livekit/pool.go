package livekit

import (
	"context"
	"errors"
	"fmt"
	"sync"
	"time"

	lkproto "github.com/livekit/protocol/livekit"
	lksdk "github.com/livekit/server-sdk-go/v2"
	"github.com/pion/webrtc/v4"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/counter"
	"github.com/dilla-chat/dilla/internal/bot/music/runtime"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/media"
	"github.com/dilla-chat/dilla/internal/sframe"
)

var (
	// ErrPoolCallEnded, ErrPoolDead, ErrPoolIdle and ErrRoomLifetime are the connection ending under a track, not the
	// track failing: they match music.ErrConnectionEnded, so the track stays in the queue, paused (v0.1.0-bot2.2).
	ErrPoolCallEnded error = &namedConnectionEnd{connectionEnded{text: "music livekit: server call ended"}, "call_ended"}
	ErrPoolClosed          = errors.New("music livekit: publisher pool is closed")
	ErrPoolDead      error = &namedConnectionEnd{connectionEnded{text: "music livekit: publisher room ended; explicit reset required"}, "pool_dead"}
	ErrPoolBusy            = errors.New("music livekit: publisher track is already active")
	// ErrCallCatchUpTerminal marks a catch-up failure no retry can mend (the group is gone or needs a resync): the
	// track stops at once.
	ErrCallCatchUpTerminal error = &callCheckFailed{text: "music livekit: the call group cannot be caught up", class: "call_catch_up"}
	// ErrCallBehind stops a track whose call group could not be caught up: its media might not be under the call's
	// current epoch (fail closed).
	ErrCallBehind error = &callCheckFailed{text: "music livekit: the call group is behind its current epoch", class: "call_behind"}
)

// callCheckFailed is a failed call-group check under a playing track (music.ErrCallCheckFailed): the track is removed
// unless the Bot was not admitted, whatever transient dillad error caused it (ruling R7d). Its class names the check
// in both classifiers (live bugs 2026-12-04), never the catch-all "invalid".
type callCheckFailed struct{ text, class string }

func (e *callCheckFailed) Error() string        { return e.text }
func (e *callCheckFailed) Is(target error) bool { return target == music.ErrCallCheckFailed }
func (e *callCheckFailed) FailureClass() string { return e.class }

// ErrRoomLifetime ends a track whose room reached its absolute connection lifetime (protocol/10: a transient
// "connection lifetime expiry"). The track's error also keeps context.DeadlineExceeded.
var ErrRoomLifetime error = &namedConnectionEnd{connectionEnded{text: "music livekit: room connection lifetime expired"}, "lifetime"}

// connectionEnded is a connection end that is not the track's failure (music.ErrConnectionEnded).
type connectionEnded struct{ text string }

func (e *connectionEnded) Error() string        { return e.text }
func (e *connectionEnded) Is(target error) bool { return target == music.ErrConnectionEnded }

// namedConnectionEnd is a connection end with a fixed class for both classifiers (live bugs 2026-12-04): a server call
// end logs call_ended, not the catch-all "invalid". A failed room connection (ErrRoomConnection) has none, so its
// transport class (tls, ice, dns, ...) still decides.
type namedConnectionEnd struct {
	connectionEnded
	class string
}

func (e *namedConnectionEnd) FailureClass() string { return e.class }

// maxCatchUpFailures is how many monitor ticks in a row may fail to catch the call group up before the track stops.
const maxCatchUpFailures = 3

// catchUpDeadline bounds one monitor catch-up, so "maxCatchUpFailures failed ticks, then stop" stays near
// maxCatchUpFailures * (epochPollInterval + catchUpDeadline) whatever dillad's latency (fix round 2, N2).
var catchUpDeadline = 3 * time.Second

// followEpochDeadline bounds one whole detached epoch check, the helper client's priority-gate wait included. The
// helper applies its call timeout (15 s) only once a call holds the gate, so under ongoing higher-priority helper
// traffic a detached call would queue without end, past the track's and the Bot's stop. A var so tests can shorten it.
var followEpochDeadline = 15 * time.Second

// CallGuards keep a published track under the call's current epoch and current authority (Bot v2 Task 19 fix round
// 1, C1, I2, M4). Each is optional.
type CallGuards struct {
	// CatchUp applies the call group's newer handshakes and messages (the members' commits) to the helper, so the
	// helper's epoch is the call's current one. It runs before every publication and on every monitor tick or nudge.
	CatchUp func(context.Context, id.ID) error
	// Admit refuses publishing under an epoch: a held user in its roster, the Bot no longer allowed to connect and
	// speak, an installation that is not ready. It runs before every publication and at every re-key.
	Admit func(context.Context, native.CallMediaEpoch) error
	// Watch calls nudge on the group's handshake or epoch hints until stop is called.
	Watch func(group id.ID, nudge func()) (stop func())
	// FreshJoin reports a group the Bot joined moments ago (its own commit accepted at the head): its first
	// publication needs no catch-up. It never mutes the monitor's ticks and hints (fix round 2, N1).
	FreshJoin func(id.ID) bool
}

// SetCallGuards installs the guards for every later publication.
func (p *Pool) SetCallGuards(g CallGuards) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.callGuards = g
}

func (p *Pool) guards() CallGuards {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.callGuards
}

type startCatchUpKey struct{}

// WithStartCatchUp marks ctx as a track start's (or a call join's) catch-up, before the first key of the track is
// derived (Task 3): it may trust the gateway's hinted group head. The monitor tick and a hint's nudge never carry it,
// so they always read dillad's head: the tick is the backstop for a hint dillad never sent.
func WithStartCatchUp(ctx context.Context) context.Context {
	return context.WithValue(ctx, startCatchUpKey{}, true)
}

// IsStartCatchUp reports a ctx marked by WithStartCatchUp.
func IsStartCatchUp(ctx context.Context) bool {
	v, _ := ctx.Value(startCatchUpKey{}).(bool)
	return v
}

type poolRoom interface{ Disconnect() }

type poolBackend interface {
	connect(context.Context, client.Call, func()) (poolRoom, error)
	// publish publishes the feed of a stream (stream.go) as one encrypted music track under sender.
	publish(poolRoom, *media.LiveOpusFeed, *sframe.Sender) (func() error, error)
}

type liveKitPoolBackend struct{}

func (liveKitPoolBackend) connect(ctx context.Context, call client.Call, disconnected func()) (poolRoom, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	logger := newSDKLogger(ctx)
	room, err := lksdk.ConnectToRoomWithToken(call.LiveKitURL, call.Token,
		&lksdk.RoomCallback{OnDisconnected: disconnected}, lksdk.WithAutoSubscribe(false), lksdk.WithLogger(logger))
	if err != nil {
		return nil, logger.wrap(err)
	}
	return room, nil
}

func (liveKitPoolBackend) publish(room poolRoom, feed *media.LiveOpusFeed, sender *sframe.Sender) (func() error, error) {
	liveRoom, ok := room.(*lksdk.Room)
	if !ok || feed == nil || sender == nil {
		return nil, ErrBinding
	}
	publication, err := media.PublishLiveOpusFeed(liveRoom, feed, sender)
	if err != nil {
		return nil, err
	}
	return func() error { return liveRoom.LocalParticipant.UnpublishTrack(publication.SID()) }, nil
}

type poolBinding struct {
	callID id.ID
	group  id.ID
	url    string
}

func bindingFor(call client.Call, group id.ID) poolBinding {
	return poolBinding{callID: call.CallID, group: group, url: call.LiveKitURL}
}

type poolConnection struct {
	room poolRoom
	once sync.Once
}

func (c *poolConnection) disconnect() {
	if c != nil && c.room != nil {
		c.once.Do(c.room.Disconnect)
	}
}

// Pool reuses one authorized room across consecutive track publications. Its
// lifetime begins when the room connection starts and is never extended by
// track restarts or idle time.
type Pool struct {
	mu       sync.Mutex
	lifetime time.Duration
	backend  poolBackend

	closed      bool
	dead        bool
	deadReason  error
	connecting  bool
	bound       *poolBinding
	roomCtx     context.Context
	roomCancel  context.CancelFunc
	connection  *poolConnection
	active      *Session
	draining    *Session    // the track before active, playing its queued tail beside it (draining.go); at most one
	stream      *liveStream // the one publication every track of the room plays through (stream.go)
	connectDone chan struct{}
	startDone   chan struct{}
	closeDone   chan struct{}
	generation  uint64
	roomEnded   func()

	// rtt reports the room's RTT for the stage (Signal task 8c: the bot's "63 ms"); nil reports nothing. roomRTT reads it
	// from a room (lksdkRoomRTT by default; a test's fake), rttEvery is the read cadence.
	rtt      func(context.Context, id.ID, uint32) error
	roomRTT  func(poolRoom) (time.Duration, bool)
	rttEvery time.Duration

	callGuards CallGuards

	// reserveSem admits one counter reservation of the pool at a time (spare.go, lockReserve); spare is the next
	// track's block, reserved while the current one plays. Both guarded by mu.
	reserveSem chan struct{}
	spare      *spareBlock

	// hold keeps stream published across an advance or a skip (stream_hold.go); at most one, guarded by mu. holdAfter is
	// the clock that bounds it (nil: time.AfterFunc).
	hold      *streamHold
	holdAfter func(time.Duration, func()) music.Timer
}

// RTTStep is how far the room's RTT must move before it is reported again.
const RTTStep = 5 * time.Millisecond

// SetRTTReporter makes every room the pool connects report its RTT to the SFU through report (client.Session.ReportCallRTT:
// dillad writes it as this device's dilla.rtt attribute) every 2 s while it changes by RTTStep or more. A refused report is
// dropped; the next read tries again.
func (p *Pool) SetRTTReporter(report func(context.Context, id.ID, uint32) error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.rtt = report
}

// SetRoomEndedReporter reports an explicit idle leave or definitive server call
// end once per generation.
// Transport disconnects, lifetime expiry and epoch changes may reconnect to the
// same call and retain its registration. Reports run outside the pool lock.
func (p *Pool) SetRoomEndedReporter(report func()) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.roomEnded = report
}

// lksdkRoomRTT is the selected ICE candidate pair's current round-trip time on the room's publisher connection (the
// subscriber's when there is none), as the web reads its own (the transport's selected pair).
func lksdkRoomRTT(room poolRoom) (time.Duration, bool) {
	r, ok := room.(*lksdk.Room)
	if !ok || r.LocalParticipant == nil {
		return 0, false
	}
	pc := r.LocalParticipant.GetPublisherPeerConnection()
	if pc == nil {
		pc = r.LocalParticipant.GetSubscriberPeerConnection()
	}
	if pc == nil {
		return 0, false
	}
	for _, st := range pc.GetStats() {
		pair, ok := st.(webrtc.ICECandidatePairStats)
		if ok && pair.Nominated && pair.State == webrtc.StatsICECandidatePairStateSucceeded && pair.CurrentRoundTripTime > 0 {
			return time.Duration(pair.CurrentRoundTripTime * float64(time.Second)), true
		}
	}
	return 0, false
}

// reportRTT reads room's RTT every rttEvery until ctx ends and reports it when it moved by RTTStep or more.
func (p *Pool) reportRTT(ctx context.Context, callID id.ID, room poolRoom, report func(context.Context, id.ID, uint32) error) {
	read, every := p.roomRTT, p.rttEvery
	if read == nil {
		read = lksdkRoomRTT
	}
	if every <= 0 {
		every = 2 * time.Second
	}
	tick := time.NewTicker(every)
	defer tick.Stop()
	sent := time.Duration(-1)
	for {
		select {
		case <-ctx.Done():
			return
		case <-tick.C:
		}
		rtt, ok := read(room)
		if !ok {
			continue
		}
		rtt = min(rtt.Round(time.Millisecond), 5*time.Second)
		if sent >= 0 && (rtt-sent).Abs() < RTTStep {
			continue
		}
		rctx, cancel := context.WithTimeout(ctx, every)
		err := report(rctx, callID, uint32(rtt/time.Millisecond)) //nolint:gosec // G115: at most 5000
		cancel()
		if err == nil {
			sent = rtt
		}
	}
}

// NewPool creates a publisher room pool whose absolute connection lifetime is
// bounded to at most 30 minutes.
func NewPool(lifetime time.Duration) (*Pool, error) {
	if lifetime <= 0 || lifetime > maxPublisherLifetime {
		return nil, ErrBinding
	}
	return &Pool{lifetime: lifetime, backend: liveKitPoolBackend{}, closeDone: make(chan struct{})}, nil
}

// Start publishes one encoder session into the retained room. A completed
// track leaves the room connected; only explicit Reset can replace a dead room.
func (p *Pool) Start(ctx context.Context, call client.Call, boundGroup id.ID, epochs EpochSource, source *runtime.Session) (*Session, error) {
	if source == nil {
		return nil, ErrBinding
	}
	return p.startSource(ctx, call, boundGroup, epochs, source)
}

func (p *Pool) startSource(ctx context.Context, call client.Call, boundGroup id.ID, epochs EpochSource, source sourceLifecycle) (*Session, error) {
	// The token may be absent: a later track of a connected room carries none (Bot v2 Task 19 fix round 1, I2);
	// acquireRoom refuses to connect without one.
	if ctx == nil || source == nil || epochs == nil || call.CallID.IsZero() || call.GroupID.IsZero() || boundGroup.IsZero() ||
		call.GroupID != boundGroup || call.LiveKitURL == "" {
		if source != nil {
			_ = source.Close()
		}
		return nil, ErrBinding
	}
	guards := p.guards()
	// A retry after the Bot's own leaf was missing (music.ForcedRejoin) catches up although its join was just made: a
	// group whose own leaf was missing is never taken as fresh (v0.1.0-bot2.2).
	if guards.CatchUp != nil && (guards.FreshJoin == nil || music.ForcedRejoin(ctx) || !guards.FreshJoin(boundGroup)) {
		// The helper's epoch must be the call's current one before any key is derived (C1).
		if err := startStage(ctx, "call_catch_up", guards.CatchUp(WithStartCatchUp(ctx), boundGroup)); err != nil {
			_ = source.Close()
			return nil, err
		}
	}
	initial, err := epochs.CallMediaEpoch(ctx, boundGroup)
	if err != nil {
		err = epochFailureOf(err, true)
	} else if err = validateSenderEpoch(initial); err != nil {
		err = epochFailureOf(err, false)
	}
	if err == nil && guards.Admit != nil {
		err = guards.Admit(ctx, initial)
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
	// A track that joins a stream already under this epoch needs no block (stream.go). Otherwise the block reserved
	// while the last track played, when it is for this very epoch; else a fresh one (spare.go).
	var block *counter.Range
	if !p.currentStreamKeyedFor(boundGroup, initial) {
		reserved, err := p.reserveFor(ctx, state, boundGroup, initial)
		if err != nil {
			err = fmt.Errorf("music livekit: sender counter reservation failed: %w", err)
		}
		if err = startStage(ctx, "counter_reserve", err); err != nil {
			_ = source.Close()
			return nil, err
		}
		block = &reserved
	}
	// Without a block the counter_reserve result waits for joinStream: the stream may have ended or moved meanwhile, and
	// then the start reserves there. Every boundary still has exactly one result.
	binding := bindingFor(call, boundGroup)
	roomCtx, conn, generation, err := p.acquireRoom(ctx, call, binding)
	if err == nil {
		err = revalidateEpoch(roomCtx, boundGroup, epochs, initial)
		if err != nil {
			p.markDead(generation, err)
		}
	}
	if err = startStage(ctx, "room_connect", err); err != nil {
		_ = source.Close()
		return nil, err
	}

	trackCtx, trackCancel := context.WithCancel(roomCtx)
	if item, restored, ok := music.PlaybackItem(ctx); ok {
		// The track's checks name its queue item; the room outlives it, so only the track's context carries it.
		trackCtx = music.WithPlaybackItem(trackCtx, item, restored)
	}
	stopParent := context.AfterFunc(ctx, trackCancel)
	p.mu.Lock()
	if p.closed || p.dead || p.generation != generation || p.connection != conn {
		p.mu.Unlock()
		stopParent()
		trackCancel()
		_ = source.Close()
		return nil, startStage(ctx, "track_publish", p.currentError())
	}
	if err := p.waitSlotLocked(ctx); err != nil {
		p.mu.Unlock()
		stopParent()
		trackCancel()
		_ = source.Close()
		return nil, startStage(ctx, "track_publish", err)
	}
	if p.closed || p.dead || p.generation != generation || p.connection != conn {
		p.mu.Unlock()
		stopParent()
		trackCancel()
		_ = source.Close()
		return nil, startStage(ctx, "track_publish", p.currentError())
	}
	p.connecting = true // reserves the single publication slot during PublishTrack.
	startDone := make(chan struct{})
	p.startDone = startDone
	// A track started while the one before it drains (or plays) joins its stream: the feed plays it right after that
	// one's last sample, on the same publication and sender. The reference keeps the stream published until the track
	// is attached or its start failed. A held stream (stream_hold.go) hands this start the hold's reference: the stream
	// stayed published, sending silence, while the start ran its stages, however long the tail before it was.
	//
	// A cancelled start takes nothing: waitSlotLocked returns at once with a free slot, so a skip that cancelled this
	// start after its last context-checking stage is only seen here, under p.mu. That skip's own hold must stay for its
	// own start; adopting it and then letting it go could drop the stream's last reference. trackCtx follows ctx only
	// through an AfterFunc goroutine, so ctx is checked too.
	cancelled := ctx.Err()
	if cancelled == nil {
		cancelled = trackCtx.Err()
	}
	stream := p.stream
	var stopHold func()
	if cancelled == nil && stream != nil && stream.generation == generation {
		var adopted bool
		if stopHold, adopted = p.adoptHoldLocked(stream); !adopted {
			stream.refs++
		}
	} else {
		stream = nil
	}
	p.mu.Unlock()
	if stopHold != nil {
		stopHold()
	}
	if cancelled == nil {
		cancelled = trackCtx.Err()
	}
	if err := cancelled; err != nil {
		if stream != nil {
			_ = p.releaseStream(stream, source, false)
		}
		stopParent()
		trackCancel()
		_ = source.Close()
		terminal := p.lifecycleError(err)
		p.finishStarting(generation, startDone)
		return nil, startStage(ctx, "track_publish", terminal)
	}

	stream, err = p.joinStream(ctx, conn.room, generation, stream, boundGroup, initial, block, state, source)
	var reserveErr *reserveFailure
	reserveFailed := errors.As(err, &reserveErr)
	if block == nil && !reserveFailed {
		_ = startStage(ctx, "counter_reserve", nil)
	}
	if err != nil {
		stopParent()
		trackCancel()
		_ = source.Close()
		p.finishStarting(generation, startDone)
		if reserveFailed {
			return nil, startStage(ctx, "counter_reserve", err)
		}
		return nil, startStage(ctx, "track_publish", err)
	}
	if err := trackCtx.Err(); err != nil {
		_ = p.releaseStream(stream, source, false)
		stopParent()
		trackCancel()
		_ = source.Close()
		p.markDead(generation, err)
		terminal := p.lifecycleError(err)
		p.finishStarting(generation, startDone)
		return nil, startStage(ctx, "track_publish", terminal)
	}
	s := &Session{
		source: source, cancel: trackCancel, done: make(chan struct{}),
		pool: p, generation: generation, sender: stream.sender, stream: stream,
		stopParent: stopParent,
	}
	// Only a track that ended on its own is let off the stream as played out; a skip, stop, failure or room end cuts it
	// (stream.go detachSource), whatever its provider holds by then.
	s.unpublish = func() error { return p.releaseStream(stream, source, s.endedOnItsOwn.Load()) }
	p.mu.Lock()
	if p.closed || p.dead || p.generation != generation || p.connection != conn {
		p.mu.Unlock()
		s.finish(ErrPoolDead)
		terminal := p.lifecycleError(ErrPoolDead)
		close(s.done)
		p.finishStarting(generation, startDone)
		return nil, startStage(ctx, "track_publish", terminal)
	}
	p.active = s
	p.finishStartingLocked(generation, startDone)
	p.mu.Unlock()
	_ = startStage(ctx, "track_publish", nil)
	// The next track's block, reserved now and off its switch; it lives as long as the room, not this track.
	go p.prepareSpare(client.WithBackground(roomCtx), state, boundGroup, initial, generation)
	go s.monitorPooled(trackCtx, boundGroup, epochs, initial)
	return s, nil
}

// Dead reports whether the room ended and waits for an explicit Reset.
func (p *Pool) Dead() bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.dead && !p.closed
}

// Holds reports whether the pool's room is connected, alive and bound to call: a track for call can be published
// into it without connecting again.
func (p *Pool) Holds(call client.Call) bool {
	p.mu.Lock()
	defer p.mu.Unlock()
	return !p.closed && !p.dead && p.connection != nil && p.bound != nil && *p.bound == bindingFor(call, call.GroupID)
}

// Warm connects the room for call before its first track, publishing nothing (Bot v2 Task 19: a cold /play connects
// while its track resolves, so the start finds the room ready). It is called for an explicit /play only, so like an
// explicit start it may replace a dead room or one bound to an earlier call. A pool that is connected, connecting or
// publishing is left as it is.
func (p *Pool) Warm(ctx context.Context, call client.Call) error {
	if ctx == nil || call.CallID.IsZero() || call.GroupID.IsZero() || call.LiveKitURL == "" || call.Token == "" {
		return ErrBinding
	}
	binding := bindingFor(call, call.GroupID)
	for attempt := 0; ; attempt++ {
		p.mu.Lock()
		closed, dead := p.closed, p.dead
		idle := p.connection == nil && !p.connecting && p.active == nil && p.connectDone == nil && p.startDone == nil
		rebind := p.bound != nil && *p.bound != binding && p.active == nil && !p.connecting
		p.mu.Unlock()
		switch {
		case closed:
			return ErrPoolClosed
		case (dead || rebind) && attempt == 0:
			if rebind && !dead {
				p.mu.Lock()
				gen := p.generation
				p.mu.Unlock()
				p.markDead(gen, ErrBinding)
			}
			if err := p.Reset(); err != nil {
				return err
			}
			continue
		case !idle || dead:
			return nil
		}
		_, _, _, err := p.acquireRoom(ctx, call, binding)
		if errors.Is(err, ErrPoolBusy) {
			return nil
		}
		return err
	}
}

func (p *Pool) acquireRoom(ctx context.Context, call client.Call, binding poolBinding) (context.Context, *poolConnection, uint64, error) {
	p.mu.Lock()
	if p.closed {
		p.mu.Unlock()
		return nil, nil, 0, ErrPoolClosed
	}
	if p.dead {
		p.mu.Unlock()
		return nil, nil, 0, ErrPoolDead
	}
	if p.bound != nil && *p.bound != binding {
		gen := p.generation
		p.mu.Unlock()
		p.markDead(gen, ErrBinding)
		return nil, nil, 0, ErrBinding
	}
	if err := p.waitSlotLocked(ctx); err != nil {
		p.mu.Unlock()
		return nil, nil, 0, err
	}
	if p.closed || p.dead {
		p.mu.Unlock()
		return nil, nil, 0, p.currentErrorLocked()
	}
	if p.connection != nil {
		ctx := p.roomCtx
		conn := p.connection
		gen := p.generation
		p.mu.Unlock()
		return ctx, conn, gen, nil
	}
	if call.Token == "" {
		// Only a fresh call prepared by a member's play may connect a room.
		p.mu.Unlock()
		return nil, nil, 0, ErrBinding
	}
	if p.bound == nil {
		b := binding
		p.bound = &b
	}
	roomCtx, cancel := context.WithTimeout(detachedLoggerContext(ctx), p.lifetime)
	p.roomCtx, p.roomCancel = roomCtx, cancel
	p.generation++
	gen := p.generation
	p.connecting = true
	connectDone := make(chan struct{})
	p.connectDone = connectDone
	p.mu.Unlock()

	connectCtx, cancelConnect := context.WithCancel(roomCtx)
	stopParentCancel := context.AfterFunc(ctx, cancelConnect)
	room, err := p.backend.connect(connectCtx, call, func() { p.markDead(gen, ErrPoolDead) })
	connectErr := connectCtx.Err()
	stopParentCancel()
	cancelConnect()
	p.mu.Lock()
	if err != nil {
		if p.generation == gen {
			p.connecting = false
		}
		p.finishConnectLocked(gen, connectDone)
		p.mu.Unlock()
		err = connectionFailure(err)
		p.markDead(gen, err)
		return nil, nil, 0, err
	}
	conn := &poolConnection{room: room}
	if p.closed || p.dead || p.generation != gen || roomCtx.Err() != nil || connectErr != nil {
		p.connecting = false
		p.mu.Unlock()
		conn.disconnect()
		p.mu.Lock()
		p.finishConnectLocked(gen, connectDone)
		p.mu.Unlock()
		if connectErr != nil {
			if lifecycleErr := p.lifecycleError(connectErr); !errors.Is(lifecycleErr, connectErr) {
				return nil, nil, 0, lifecycleErr
			}
			p.markDead(gen, connectErr)
			return nil, nil, 0, connectErr
		}
		return nil, nil, 0, p.currentError()
	}
	p.connection = conn
	p.connecting = false
	p.finishConnectLocked(gen, connectDone)
	report := p.rtt
	p.mu.Unlock()
	if report != nil {
		go p.reportRTT(roomCtx, call.CallID, room, report)
	}
	go func() {
		<-roomCtx.Done()
		p.markDead(gen, roomCtx.Err())
	}()
	return roomCtx, conn, gen, nil
}

func (p *Pool) finishConnectLocked(generation uint64, done chan struct{}) {
	if p.generation == generation && p.connectDone == done {
		p.connectDone = nil
		close(done)
	}
}

func (p *Pool) finishStarting(generation uint64, done chan struct{}) {
	p.mu.Lock()
	p.finishStartingLocked(generation, done)
	p.mu.Unlock()
}

func (p *Pool) finishStartingLocked(generation uint64, done chan struct{}) {
	if p.generation == generation && p.startDone == done {
		p.startDone = nil
		p.connecting = false
		close(done)
	}
}

func (p *Pool) markDead(generation uint64, cause error) {
	p.mu.Lock()
	if p.generation != generation || p.closed || p.dead {
		p.mu.Unlock()
		return
	}
	if errors.Is(cause, ErrPoolDead) && p.connection != nil {
		if room, ok := p.connection.room.(interface {
			DisconnectReason() lkproto.DisconnectReason
		}); ok {
			switch room.DisconnectReason() {
			case lkproto.DisconnectReason_ROOM_DELETED, lkproto.DisconnectReason_ROOM_CLOSED:
				cause = ErrPoolCallEnded
			}
		}
	}
	conn, cancel, report, endHold := p.markDeadLocked(cause)
	ctx := p.roomCtx
	p.mu.Unlock()
	logRoomEnded(ctx, cause)
	if report != nil {
		report()
	}
	teardown(conn, cancel)
	if endHold != nil {
		endHold()
	}
}

// markDeadLocked marks the pool dead and hands back what the caller must tear down once it has
// released p.mu. A stream hold ends with the room (endHold): nothing more is published into it.
func (p *Pool) markDeadLocked(cause error) (conn *poolConnection, cancel context.CancelFunc, report, endHold func()) {
	p.dead = true
	p.deadReason = cause
	p.spare = nil
	if errors.Is(cause, ErrPoolIdle) || errors.Is(cause, ErrPoolCallEnded) {
		report = p.roomEnded
	}
	return p.connection, p.roomCancel, report, p.endHoldLocked(p.hold)
}

func teardown(conn *poolConnection, cancel context.CancelFunc) {
	if cancel != nil {
		cancel()
	}
	if conn != nil {
		conn.disconnect()
	}
}

func (p *Pool) currentError() error {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.currentErrorLocked()
}

func (p *Pool) currentErrorLocked() error {
	if p.closed {
		return ErrPoolClosed
	}
	return ErrPoolDead
}

func (p *Pool) lifecycleError(fallback error) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.closed {
		return ErrPoolClosed
	}
	if p.dead {
		return ErrPoolDead
	}
	return fallback
}

// ErrPoolIdle is the reason a room was left because nothing played for the idle-leave time.
var ErrPoolIdle error = &namedConnectionEnd{connectionEnded{text: "music room left after idle timeout"}, "idle"}

// LeaveIdle disconnects a retained room that has no active or starting track (Task 10c: the
// Music page's "Leave voice when idle"). The next explicit Start connects a fresh room; automatic
// EOF advancement cannot, exactly as after any other disconnect. A busy, connecting or already
// empty pool is left alone.
func (p *Pool) LeaveIdle() error {
	p.mu.Lock()
	if p.closed {
		p.mu.Unlock()
		return ErrPoolClosed
	}
	if p.dead || p.connection == nil || p.active != nil || p.draining != nil || p.hold != nil || p.connecting || p.connectDone != nil || p.startDone != nil {
		p.mu.Unlock()
		return nil
	}
	// Fix round 1 (I4): the idle check and the dead mark share one critical section, so a Start
	// that begins after the check finds the pool dead and waits for Reset rather than racing a
	// disconnect of the room it just reused. The disconnect itself runs outside the lock.
	conn, cancel, report, _ := p.markDeadLocked(ErrPoolIdle) // no hold: checked above
	ctx := p.roomCtx
	p.mu.Unlock()
	logRoomEnded(ctx, ErrPoolIdle)
	if report != nil {
		report()
	}
	teardown(conn, cancel)
	return p.Reset()
}

// Reset is deliberately a no-op while the room is healthy. A dead or expired
// room is fully torn down before the next explicit Start may connect again.
func (p *Pool) Reset() error {
	for {
		p.mu.Lock()
		if p.closed {
			p.mu.Unlock()
			return ErrPoolClosed
		}
		if !p.dead {
			p.mu.Unlock()
			return nil
		}
		if pending := p.connectDone; pending != nil {
			p.mu.Unlock()
			<-pending
			continue
		}
		if pending := p.startDone; pending != nil {
			p.mu.Unlock()
			<-pending
			continue
		}
		gen, active, draining, conn, cancel := p.generation, p.active, p.draining, p.connection, p.roomCancel
		p.mu.Unlock()
		if cancel != nil {
			cancel()
		}
		if draining != nil {
			_ = draining.Close()
		}
		if active != nil {
			_ = active.Close()
		}
		if conn != nil {
			conn.disconnect()
		}
		p.mu.Lock()
		if p.closed {
			p.mu.Unlock()
			return ErrPoolClosed
		}
		if p.generation == gen && p.dead && p.connectDone == nil {
			p.connection, p.roomCtx, p.roomCancel, p.bound = nil, nil, nil, nil
			p.active, p.draining, p.connecting, p.dead, p.deadReason = nil, nil, false, false, nil
			p.spare, p.stream = nil, nil
			// Invalidate the old room's deadline watcher and disconnect callback.
			p.generation++
		}
		p.mu.Unlock()
	}
}

// Close permanently closes the pool and waits for any active track cleanup.
func (p *Pool) Close() error {
	p.mu.Lock()
	if p.closed {
		done := p.closeDone
		p.mu.Unlock()
		if done != nil {
			<-done
		}
		return nil
	}
	p.closed, p.dead = true, true
	p.spare = nil
	endHold := p.endHoldLocked(p.hold)
	active, draining, cancel, connectDone, startDone := p.active, p.draining, p.roomCancel, p.connectDone, p.startDone
	p.mu.Unlock()
	if cancel != nil {
		cancel()
	}
	if endHold != nil {
		endHold()
	}
	if draining != nil {
		_ = draining.Close()
	}
	if active != nil {
		_ = active.Close()
	}
	if connectDone != nil {
		<-connectDone
	}
	if startDone != nil {
		<-startDone
	}
	p.mu.Lock()
	active, draining, conn := p.active, p.draining, p.connection
	p.mu.Unlock()
	if draining != nil {
		_ = draining.Close()
	}
	if active != nil {
		_ = active.Close()
	}
	if conn != nil {
		conn.disconnect()
	}
	close(p.closeDone)
	return nil
}

func (p *Pool) releaseTrack(s *Session) {
	p.mu.Lock()
	if p.generation == s.generation {
		if p.active == s {
			p.active = nil
		}
		if p.draining == s {
			p.draining = nil
		}
	}
	p.mu.Unlock()
}

func (s *Session) monitorPooled(ctx context.Context, groupID id.ID, epochs EpochSource, initial native.CallMediaEpoch) {
	sourceDone := s.source.Done()
	defer close(s.done)
	defer s.pool.releaseTrack(s)
	ticker := time.NewTicker(epochPollInterval)
	defer ticker.Stop()
	guards := s.pool.guards()
	nudge := make(chan struct{}, 1)
	if guards.Watch != nil {
		stop := guards.Watch(groupID, func() {
			select {
			case nudge <- struct{}{}:
			default:
			}
		})
		defer stop()
	}
	active, failures := initial, 0
	for {
		select {
		case <-ctx.Done():
			cause := s.pool.deadCause(s.generation, ctx.Err())
			if errors.Is(cause, context.DeadlineExceeded) {
				// The track's context has no deadline of its own: only the room's absolute lifetime ends it this way.
				cause = fmt.Errorf("%w: %w", ErrRoomLifetime, cause)
			}
			s.finish(cause)
			return
		case <-sourceDone:
			if sourceIsPaused(s.source) {
				sourceDone = nil
				continue
			}
			s.endedOnItsOwn.Store(true)
			s.finish(s.source.Wait())
			return
		case <-ticker.C:
		case <-nudge:
		}
		next, err := s.followEpoch(ctx, guards, groupID, epochs, active, &failures)
		if err != nil {
			if ctx.Err() != nil {
				continue // the ctx case ends the track with its own cause
			}
			s.pool.markDead(s.generation, err)
			s.finish(err)
			return
		}
		active = next
	}
}

// followEpoch keeps the track under the call's current epoch (Bot v2 Task 19 fix round 1, C1). It catches the call
// group up, reads the helper's epoch and, when the epoch moved, admits it and moves the sender to the new key with a
// fresh durable counter range, in place: the next frame is under the new epoch's key, and a member removed by the
// commit cannot decrypt it. An epoch the Bot's own leaf left, a refused admission, a failed reservation or a call
// group that stays behind stop the track (fail closed); the room is left, and only a member's play joins again.
//
// Every failed check is logged once (v0.1.0-bot2.2) with its attempt (the catch-up's consecutive failures; 1 for a
// check that stops the track at once), its error_class and stage, and for a media_epoch failure its epoch_reason.
//
// The check runs detached from the track's cancellation. Its helper calls (the catch-up's group apply, the epoch read,
// the counter reservation) go to the installation's one helper, and a helper call whose context is cancelled
// mid-request has an unknown outcome, so the helper client kills the helper. A track that ended while its check was in
// flight (its input reached EOF at a queued-track switch) took the helper down, and with it the next track and the
// room. Each call stays bounded: the catch-up by catchUpDeadline, the others by the helper's call timeout; the monitor
// sees the track's end once the check returns. followEpochDeadline bounds the whole check, a call still waiting in the
// helper client's priority gate included; the gate takes one context, so a call queued there is not abandoned at the
// track's end, only at that deadline.
func (s *Session) followEpoch(ctx context.Context, guards CallGuards, group id.ID, epochs EpochSource, active native.CallMediaEpoch, failures *int) (native.CallMediaEpoch, error) {
	ctx, cancelCheck := context.WithTimeout(context.WithoutCancel(ctx), followEpochDeadline)
	defer cancelCheck()
	failed := func(stage string, err error) (native.CallMediaEpoch, error) {
		logCallGroupCheckFailed(ctx, 1, stage, err)
		return active, err
	}
	if guards.CatchUp != nil {
		catchCtx, cancel := context.WithTimeout(ctx, catchUpDeadline)
		err := guards.CatchUp(catchCtx, group)
		cancel()
		if err != nil {
			*failures++
			logCallGroupCheckFailed(ctx, *failures, "catch_up", err)
			if errors.Is(err, ErrCallCatchUpTerminal) || *failures >= maxCatchUpFailures {
				return active, fmt.Errorf("%w: %w", ErrCallBehind, err)
			}
			return active, nil
		}
		*failures = 0
	}
	current, err := epochs.CallMediaEpoch(ctx, group)
	if err != nil {
		return failed("media_epoch", epochFailureOf(fmt.Errorf("music livekit: call media key lookup failed: %w", err), true))
	}
	if err := epochStillBound(current, active); err == nil {
		// The epoch is unchanged, but the Bot's rights, the installation and the roster's holds may have moved: each
		// tick admits it again, in memory (fix round 2, N3).
		if guards.Admit != nil {
			if err := guards.Admit(ctx, current); err != nil {
				return failed("admit", err)
			}
		}
		// The epoch holds, so the queue still shares the stream's block, paused silence included: it is renewed when it
		// runs low (final fix wave A1). A failed renewal is logged and retried on the next tick.
		if state, ok := epochs.(counter.State); ok {
			s.pool.renewStream(ctx, s.stream, s.generation, state, group, active)
		}
		return active, nil
	} else if !errors.Is(err, ErrEpochChanged) {
		return failed("media_epoch", epochFailureOf(err, false))
	}
	if current.Epoch < active.Epoch || current.OwnLeaf != active.OwnLeaf {
		return failed("media_epoch", epochFailureOf(ErrEpochChanged, false))
	}
	if err := validateSenderEpoch(current); err != nil {
		return failed("media_epoch", epochFailureOf(err, false))
	}
	if guards.Admit != nil {
		if err := guards.Admit(ctx, current); err != nil {
			return failed("admit", err)
		}
	}
	state, ok := epochs.(counter.State)
	if !ok || s.stream == nil {
		return failed("counter_reserve", ErrBinding)
	}
	// The stream's sender is shared by every track it plays: the first of them to see the new epoch moves it (with a
	// fresh durable block), the others find it there already.
	reserveFailed := false
	if err := s.stream.keyTo(group, current, nil, func() (counter.Range, error) {
		reserved, err := s.pool.reserveFor(ctx, state, group, current)
		reserveFailed = err != nil
		return reserved, err
	}); err != nil {
		if reserveFailed {
			return failed("counter_reserve", err)
		}
		return failed("rekey", err)
	}
	// The spare reserved under the old epoch is stale: the next track's block is reserved under this one, for as long as
	// the room lives (a rekey near a track's end must not cancel it).
	if roomCtx := s.pool.roomContext(s.generation); roomCtx != nil {
		go s.pool.prepareSpare(client.WithBackground(roomCtx), state, group, current, s.generation)
	}
	return current, nil
}

// logCallGroupCheckFailed logs one failed check of a playing track's call group: never error text, only the attempt,
// the helper error class, the stage and (media_epoch) the epoch reason, with the track's queue item.
func logCallGroupCheckFailed(ctx context.Context, attempt int, stage string, err error) {
	logger := music.PlaybackLogger(ctx)
	if attrs := music.PlaybackItemAttrs(ctx); attrs != nil {
		logger = logger.With(attrs...)
	}
	if reason := music.EpochReason(err); reason != "" {
		logger = logger.With("epoch_reason", reason)
	}
	logger.WarnContext(ctx, "bot music call group check failed", "group_id", music.PlaybackGroup(ctx).String(), "attempt", attempt, "error_class", helper.Class(err), "stage", stage)
}

func (p *Pool) deadCause(generation uint64, fallback error) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.generation == generation && p.deadReason != nil {
		return p.deadReason
	}
	return fallback
}
