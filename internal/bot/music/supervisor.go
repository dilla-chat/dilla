package music

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"sync"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/music/encode"
	"github.com/dilla-chat/dilla/internal/id"
)

var ErrSupervisorClosed = errors.New("music supervisor is closed")

// Playback is the owned lifetime of one provider/encoder/LiveKit track.
type Playback interface {
	Done() <-chan struct{}
	Wait() error
	Close() error
}

// DrainingPlayback is a playback whose input can end before its audio does: InputDone closes when the encoder has
// read the track to its end (InputErr is then its terminal error), while up to a second of queued audio still plays
// until Done. The supervisor advances to the next track on a clean InputDone, so the next track's save, start and
// publication overlap the old track's tail.
type DrainingPlayback interface {
	Playback
	InputDone() <-chan struct{}
	InputErr() error
}

// StreamHolder is a playback whose publication can be held for the next track (gpui13): HoldStream keeps the stream it
// plays through published, sending encrypted silence, until the next start joins it, release is called or the
// publisher's bound passes. ok is false when there is no live stream to hold. release is idempotent. Any started
// playback of a voice room's publisher holds that room's stream, so a skip while the next track starts can hold it
// through the track before.
type StreamHolder interface {
	HoldStream() (release func(), ok bool)
}

// TrackStarter composes provider PCM, the bounded Opus encoder, call credentials,
// MLS epoch source and encrypted LiveKit publisher for one track.
type TrackStarter interface {
	Start(context.Context, Track) (Playback, error)
}

type QueueStore interface {
	Load(context.Context, id.ID) (State, uint64, error)
	Save(context.Context, id.ID, uint64, State) (uint64, error)
}

// Supervisor owns the persisted queue and at most one active track for a voice
// channel. Loading restores metadata only; audio begins only on OpResume.
type Supervisor struct {
	mu                         sync.Mutex
	ctx                        context.Context
	channel                    id.ID
	store                      QueueStore
	starter                    TrackStarter
	state                      State
	revision                   uint64
	playback                   Playback
	draining                   Playback // the playback before playback, playing its queued tail (DrainingPlayback)
	closed                     bool
	changed                    chan struct{}
	emptyTimer                 Timer
	grace                      time.Duration
	afterFunc                  func(time.Duration, func()) Timer
	onEmpty                    func()
	stopLifetime               func() bool
	onAutomaticPlaybackFailure func(context.Context, error)
	onSkipped                  func(context.Context, []SkippedTrack)
	starting                   *startRun
	startRequest               uint64
	logger                     *slog.Logger
	pausedPlayback             bool
	pauseTimer                 Timer
	pauseGen                   uint64
	pauseAfter                 func(time.Duration, func()) Timer
	// Task 10c: leave the voice room after nothing has played for idleFor() (read when the
	// supervisor goes idle, so a changed setting applies to the next idle period).
	idleFor   func() time.Duration
	idleTimer Timer
	idleGen   uint64
	// Bot v2 task 18: stage timings of the last 20 starts, and the timer that pre-buffers the next track.
	timings       []StartTiming
	prefetch      *prefetchPlan
	prefetchAfter func(time.Duration, func()) Timer
	// noticeAfter schedules an advance's notice limit (advance_notice.go); nil is time.AfterFunc.
	noticeAfter func(time.Duration, func()) Timer
	// v0.1.0-bot2.2: the queue items loaded from storage when the supervisor was made (restored=true in the logs; at
	// most QueueLimit), and the item of the playback now published.
	restored    map[string]bool
	playingItem string
	// onRemoveFailed is told when a failed item's removal could not be saved (final review I1): the queue is stored on
	// the helper, so a helper that died under the track cannot save its removal, and the owner removes it on the
	// replacement (RemoveFailedItem).
	onRemoveFailed func(ctx context.Context, item string, err error)
	// resumeOwed is the revision R a durable read adopted (adoptLocked) before R's own hand-off arrived; 0 when none.
	// Polish 3 item 4: a /play commits a resume at R, a state read adopts R first and keeps the local pause (Load
	// reports every stored queue as paused, so the read cannot see the resume), then the Supervisor saves on its own on
	// top of R (an advance, a failed start's pause, an empty room); the hand-off for R found a newer revision and the
	// player stayed paused (TestACommittedPlayResumeSurvivesAnAdoptAndASupervisorSave). The mark survives only the
	// Supervisor's own saves: every committed change after R (an adopt, a revision-checked Apply, an applied hand-off)
	// replaces or clears it, so a committed pause, stop or skip after R wins. It never starts audio by itself: only R's
	// hand-off with startPlayback consults it.
	resumeOwed uint64
	// holder is the last started playback that can hold its stream (StreamHolder); streamHold is the hold taken for an
	// advance or a skip, released once the next start returns, or by a stop, pause or close. At most one.
	holder     StreamHolder
	streamHold *heldStream
	// pendingStarts counts starts on their way: scheduleStartLocked goroutines that have not taken the lock yet, and
	// starts waiting for the one before them to end. A hold is kept while one is (settleStreamHoldLocked).
	pendingStarts int
}

// heldStream is one hold of the room's stream (StreamHolder); its identity tells the start it was taken for.
type heldStream struct{ release func() }

// TrackRemovedError is an explicit start whose track failed and was removed from the queue and from persistence
// (v0.1.0-bot2.2): the waiting command answers that it was removed, so no channel notice is sent for it. Playing is
// the queued track that started in its place, or nil.
type TrackRemovedError struct {
	ItemID  string
	Playing *Track
	Cause   error
}

func (e *TrackRemovedError) Error() string {
	return "music: the track failed to start and was removed from the queue"
}
func (e *TrackRemovedError) Unwrap() error { return e.Cause }

// trackFailed reports an error that is the track's own failure, so its item leaves the queue (v0.1.0-bot2.2, owner
// rule "failed track is removed"; controller ruling, fix round 1). A track is removed when its own playback broke:
// an item-specific provider refusal, a helper closed under it (the production wrong-track case), a media epoch still
// without the Bot's leaf after the one rejoin, failed call-group checks, an encoder or publish failure. It is kept,
// paused, when there is nobody to play to (ErrNeedsExplicitPlay), when the provider as a whole is unavailable
// (ErrPlayerUnavailable) or when the connection merely ended or expired (ErrConnectionEnded: a server-ended call,
// an idle leave, a transport death, the room's lifetime). A user's pause or stop never reaches this check.
//
// Final review I2: it is also kept when the Bot was not admitted to publish (ErrNotAdmitted: the installation not
// ready, a Bot permission change, a held user, trust not available yet) and when a dillad request failed for a
// passing reason: a retry-safe refusal or cooperative stop (client.IsDeferred), or a 5xx, 409 or 429 answer.
//
// Residual round: a helper failure (helper.ErrClosed, helper.ErrOutcomeUnknown) anywhere in the error wins over every
// keep reason, so a dead helper joined with a dillad 503 or an admission refusal still removes the track. A failed
// call-group check during playback (ErrCallCheckFailed) is kept only when the Bot was not admitted (ruling R7d): the
// dillad keep reasons apply to start stages only, and keeping a track whose checks fail would bring back the loop
// where it stops, stays paused and the next /play resumes it.
func trackFailed(err error) bool {
	if err == nil {
		return false
	}
	if errors.Is(err, helper.ErrClosed) || errors.Is(err, helper.ErrOutcomeUnknown) {
		return true
	}
	if errors.Is(err, ErrNeedsExplicitPlay) || errors.Is(err, ErrPlayerUnavailable) || errors.Is(err, ErrConnectionEnded) || errors.Is(err, ErrNotAdmitted) {
		return false
	}
	if errors.Is(err, ErrCallCheckFailed) {
		return true
	}
	return !client.IsDeferred(err) && !transientServerError(err)
}

// transientServerError is a dillad answer that says nothing about the track: a server error, a conflict, a rate limit.
func transientServerError(err error) bool {
	var api *client.APIError
	if !errors.As(err, &api) {
		return false
	}
	return api.Status >= 500 || api.Status == 409 || api.Status == 429
}

// startFailed reports a start that failed at one of its stages for the track's own reason.
func startFailed(err error) bool {
	var stage *StartError
	return errors.As(err, &stage) && trackFailed(err)
}

// removeCurrentLocked durably drops the current item after its failure. Repeat never queues it again; the next item
// becomes current (paused only when the queue was paused).
func (s *Supervisor) removeCurrentLocked(ctx context.Context) error {
	originalRepeat := s.state.Repeat
	base := cloneState(s.state)
	base.Repeat = RepeatOff
	next, err := Apply(base, s.state.Revision, Operation{Kind: OpSkip, NowMS: time.Now().UnixMilli()})
	if err != nil {
		return err
	}
	next.Repeat = originalRepeat
	revision, err := s.store.Save(ctx, s.channel, s.revision, next)
	if err != nil {
		if s.onRemoveFailed != nil && s.state.Current != nil {
			s.onRemoveFailed(ctx, s.state.Current.ID, err)
		}
		return err
	}
	s.state, s.revision = next, revision
	return nil
}

// WithRemoveFailed reports a failed item whose removal could not be saved (final review I1). report runs with the
// supervisor's lock held: it must not call back into the supervisor or take a lock held while calling it.
func WithRemoveFailed(report func(ctx context.Context, item string, err error)) SupervisorOption {
	return func(s *Supervisor) { s.onRemoveFailed = report }
}

// ErrFailedItemBusy is RemoveFailedItem on an item that is current but playing or starting (residual round, item 3).
var ErrFailedItemBusy = errors.New("music: the failed item is playing or starting")

// RemoveFailedItem removes item, a track that failed under a helper that could not save its removal, when it is still
// the current track and nothing plays or starts (final review I1). It is removed as a failed start removes it: repeat
// never queues it again, and the next item becomes current, paused when the queue is paused. removed is false when item
// is no longer current (nothing is changed then). While item is current but playing or starting, nothing is changed
// and the error is ErrFailedItemBusy: the caller keeps it and looks again later.
func (s *Supervisor) RemoveFailedItem(ctx context.Context, item string) (removed bool, err error) {
	if ctx == nil || item == "" {
		return false, errors.New("invalid failed item removal")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return false, ErrSupervisorClosed
	}
	if s.state.Current == nil || s.state.Current.ID != item {
		return false, nil
	}
	if s.playback != nil || s.starting != nil {
		return false, ErrFailedItemBusy
	}
	if err := s.removeCurrentLocked(ctx); err != nil {
		return false, err
	}
	s.signalLocked()
	return true, nil
}

// withoutItem takes item's skip out of skips (its command answers for it).
func withoutItem(skips []SkippedTrack, item string) ([]SkippedTrack, *SkippedTrack) {
	for i := range skips {
		if skips[i].Track.ID == item {
			removed := skips[i]
			return append(skips[:i:i], skips[i+1:]...), &removed
		}
	}
	return skips, nil
}

// IdleLeaver is a TrackStarter that can leave its retained voice room while nothing plays.
type IdleLeaver interface{ LeaveIdle() error }

// CallEndWatcher is a TrackStarter that knows when the call its room played in has ended (dillad deleted or closed
// the room: the pool's room-ended report), until a member's play prepares a call again (live bugs 2026-12-04).
type CallEndWatcher interface{ CallEnded() bool }

// callEndedLocked reports whether the starter saw the room's call end.
func (s *Supervisor) callEndedLocked() bool {
	watcher, ok := s.starter.(CallEndWatcher)
	return ok && watcher.CallEnded()
}

// callEndedError is a playback end that surfaced as some other error (the encoder's input closing as the room is torn
// down can win the race with the publisher's own end) while the call had ended: it is the connection's end, so the
// track stays, paused (ErrConnectionEnded). Its cause stays visible to errors.Is.
type callEndedError struct{ error }

func (e callEndedError) Unwrap() error        { return e.error }
func (e callEndedError) Is(target error) bool { return target == ErrConnectionEnded }

// playbackEndLocked is how a playback's end err is logged and treated: its class, its detail and the error the
// supervisor acts on. An end while the call has ended is the call's end (class call_ended), unless the Bot's helper
// failed: that still removes the track (trackFailed) and keeps its own class.
//
// Once the call ended, the end overrides every other reading of err (final fix wave A3): an item-specific provider
// refusal, a failed call-group check that ruling R7d would remove, and an Ogg stream cut short (encode.ErrInvalidOpus)
// all become the call's end, so the track stays, paused. The monitor's ErrInvalidOpus end-of-track check then sees
// detail "connection", not "invalid", and does not treat the cut as the track's end. That is benign: an error at the
// moment the room is torn down is almost always the teardown's (the input closing under it), and a call that ended
// starts nothing anyway (automaticStartLocked pauses), so the only cost is that the next /play resumes the same track,
// where a real item failure then fails its start and removes it, and a track at its very end finishes at once.
func (s *Supervisor) playbackEndLocked(err error) (class, detail string, end error) {
	if err != nil && !errors.Is(err, ErrConnectionEnded) && !errors.Is(err, helper.ErrClosed) && !errors.Is(err, helper.ErrOutcomeUnknown) && s.callEndedLocked() {
		return "call_ended", "connection", callEndedError{err}
	}
	return FailureClass(err), endDetail(err), err
}

// logPlaybackEnd logs a playback's end with an error. A call end that keeps the track is the call's ordinary end
// (Info); every other error is a Warn with its helper class.
func (s *Supervisor) logPlaybackEnd(logger *slog.Logger, err error, class, detail string) {
	if class == "call_ended" && !trackFailed(err) {
		logger.InfoContext(s.ctx, "bot music playback ended", "class", class, "detail", detail)
		return
	}
	logger.WarnContext(s.ctx, "bot music playback ended", "class", class, "detail", detail, "error_class", helper.Class(err))
}

// automaticStartLocked is the supervisor's own start of the current track: the advance after a track's end, the
// successor of a removed track and a source restart. It checks the call first (live bugs 2026-12-04, Review Focus 5):
// once the call ended, nothing is fetched from the provider (only a member's play joins a call again); the queue is
// saved paused on its current track, with one Info line and no failure.
func (s *Supervisor) automaticStartLocked(budget *startBudget) ([]SkippedTrack, error) {
	if s.callEndedLocked() {
		logger := s.logger
		if logger == nil {
			logger = slog.Default()
		}
		logger.InfoContext(s.ctx, "bot music advance", "stage", "call_check", "class", "call_ended")
		return nil, s.pauseLocked(s.ctx)
	}
	return s.startLocked(s.ctx, false, budget)
}

// CallWarmer is a TrackStarter that can join its voice room ahead of the first start (Bot v2 Task 19): an authorised
// /play begins the call-group join and the room connection while its track resolves. WarmCall must not block; the
// start that follows uses what it prepared.
type CallWarmer interface{ WarmCall(context.Context) }

// WarmCall asks the starter to join the voice room for a /play that was just opened, unless a track is already
// playing, paused in place or starting (the room is joined then) or the supervisor is closed. group is the room's
// current call group as the /play saw it (PlaybackGroup of the warm's context). It never starts audio and never
// blocks.
func (s *Supervisor) WarmCall(group id.ID) {
	s.mu.Lock()
	warmer, ok := s.starter.(CallWarmer)
	busy := s.closed || s.playback != nil || s.starting != nil
	ctx := s.ctx
	if s.logger != nil {
		// The warm's lines (a failed join, a failed room connection) carry the queue's log fields.
		ctx = WithPlaybackLogger(ctx, s.logger)
	}
	s.mu.Unlock()
	if ok && !busy {
		warmer.WarmCall(WithPlaybackGroup(ctx, group))
	}
}

// PlayAbandoned tells the starter that a /play whose warm it began ended without starting a track (Bot v2 Task 19
// fix round 1, M3): the call prepared for it is dropped and the room, if nothing plays in it, is left.
func (s *Supervisor) PlayAbandoned() {
	s.mu.Lock()
	abandoner, ok := s.starter.(interface{ AbandonWarm() })
	busy := s.closed || s.playback != nil || s.starting != nil
	s.mu.Unlock()
	if ok && !busy {
		abandoner.AbandonWarm()
	}
}

// Playing reports whether a track is playing now (published and not paused).
func (s *Supervisor) Playing() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return !s.closed && s.playback != nil && !s.pausedPlayback
}

// InCall reports whether the Bot has an active call session in this voice room: a track plays, is paused in place,
// drains or starts, or the starter holds the room or is joining it (a warmed /play, the time between two tracks).
func (s *Supervisor) InCall() bool {
	s.mu.Lock()
	closed := s.closed
	busy := s.playback != nil || s.draining != nil || s.starting != nil || s.pendingStarts > 0
	holder, ok := s.starter.(interface{ HoldsCall() bool })
	s.mu.Unlock()
	return !closed && (busy || ok && holder.HoldsCall())
}

// WithIdleLeave makes the supervisor leave the voice room once nothing has played for idleFor()
// (paused, stopped or the queue finished). Playing again cancels the timer; the next explicit
// play reconnects. A non-positive duration disables it.
func WithIdleLeave(idleFor func() time.Duration, afterFunc func(time.Duration, func()) Timer) SupervisorOption {
	return func(s *Supervisor) {
		s.idleFor = idleFor
		if afterFunc != nil {
			s.afterFunc = afterFunc
		}
	}
}

// idleCheckLocked starts the idle-leave timer when nothing plays and stops it when something
// does. It runs after every state change.
func (s *Supervisor) idleCheckLocked() {
	s.prefetchCheckLocked()
	if s.idleFor == nil {
		return
	}
	if (s.playback != nil && !s.pausedPlayback) || s.starting != nil || s.closed {
		if s.idleTimer != nil {
			s.idleTimer.Stop()
			s.idleTimer = nil
		}
		return
	}
	if s.idleTimer != nil {
		return
	}
	d := s.idleFor()
	if d <= 0 {
		return
	}
	s.idleGen++
	gen := s.idleGen
	s.idleTimer = s.afterFunc(d, func() { s.leaveIdle(gen) })
}

func (s *Supervisor) leaveIdle(gen uint64) {
	s.mu.Lock()
	if s.closed || s.idleTimer == nil || s.idleGen != gen || (s.playback != nil && !s.pausedPlayback) || s.starting != nil {
		s.mu.Unlock()
		return
	}
	s.idleTimer = nil
	s.closePlaybackLocked()
	leaver, ok := s.starter.(IdleLeaver)
	s.mu.Unlock()
	if ok {
		_ = leaver.LeaveIdle()
	}
}

type Timer interface{ Stop() bool }

type SupervisorOption func(*Supervisor)

// WithAutomaticPlaybackFailure reports startup failures during EOF advancement.
// Explicit starts return their errors to the interaction handler for logging.
func WithAutomaticPlaybackFailure(report func(context.Context, error)) SupervisorOption {
	return func(s *Supervisor) { s.onAutomaticPlaybackFailure = report }
}

// WithEmptyRoomGrace schedules onEmpty after grace. onEmpty is only a callback;
// the caller must perform the actual call leave operation.
func WithEmptyRoomGrace(grace time.Duration, afterFunc func(time.Duration, func()) Timer, onEmpty func()) SupervisorOption {
	return func(s *Supervisor) {
		if grace > 0 {
			s.grace = grace
		}
		if afterFunc != nil {
			s.afterFunc = afterFunc
		}
		s.onEmpty = onEmpty
	}
}

func NewSupervisor(ctx context.Context, channel id.ID, store QueueStore, starter TrackStarter, options ...SupervisorOption) (*Supervisor, error) {
	if ctx == nil || channel.IsZero() || store == nil || starter == nil {
		return nil, errors.New("invalid music supervisor configuration")
	}
	ctx = client.WithoutCooperativeStop(client.WithBackground(ctx))
	state, revision, err := store.Load(ctx, channel)
	if err != nil {
		return nil, err
	}
	s := &Supervisor{ctx: ctx, channel: channel, store: store, starter: starter, state: state, revision: revision, changed: make(chan struct{}), grace: 5 * time.Minute, afterFunc: func(d time.Duration, fn func()) Timer { return time.AfterFunc(d, fn) }}
	s.restored = make(map[string]bool, len(state.Queue)+1)
	if state.Current != nil {
		s.restored[state.Current.ID] = true
	}
	for _, track := range state.Queue {
		s.restored[track.ID] = true
	}
	for _, option := range options {
		if option != nil {
			option(s)
		}
	}
	// Retained call resources belong to this supervisor even while playback is paused.
	s.mu.Lock()
	s.stopLifetime = context.AfterFunc(ctx, func() { _ = s.Close() })
	s.mu.Unlock()
	return s, nil
}

func (s *Supervisor) State() State { s.mu.Lock(); defer s.mu.Unlock(); return cloneState(s.state) }

// Apply persists a revision-checked operation before starting or stopping
// resources. Resume is the only operation that can start restored state.
func (s *Supervisor) Apply(ctx context.Context, expected uint64, op Operation) (State, error) {
	if ctx == nil {
		return State{}, errors.New("nil music operation context")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.applyLocked(ctx, expected, op, false)
}

// ApplyImmediate serializes a pause or skip with automatic queue advancement.
// The caller has already authorized this action against the current call.
func (s *Supervisor) ApplyImmediate(ctx context.Context, op Operation) (State, error) {
	if ctx == nil || (op.Kind != OpPause && op.Kind != OpSkip) {
		return State{}, ErrInvalidOperation
	}
	if _, _, err := s.RefreshState(ctx); err != nil {
		return State{}, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.applyLocked(ctx, s.revision, op, true)
}

func (s *Supervisor) applyLocked(ctx context.Context, expected uint64, op Operation, async bool) (State, error) {
	defer s.settleStreamHoldLocked()
	var skipped []SkippedTrack
	defer func() {
		if len(skipped) > 0 {
			s.mu.Unlock()
			s.reportSkipped(skipped)
			s.mu.Lock()
		}
	}()
	if s.closed {
		return State{}, ErrSupervisorClosed
	}
	if expected != s.state.Revision {
		return cloneState(s.state), ErrRevisionConflict
	}
	if op.Kind == OpSkip && op.ExpectedCurrentItemID != nil {
		currentID := ""
		if s.state.Current != nil {
			currentID = s.state.Current.ID
		}
		if currentID != *op.ExpectedCurrentItemID {
			return cloneState(s.state), nil
		}
	}
	if op.NowMS == 0 {
		op.NowMS = time.Now().UnixMilli()
	}
	before := cloneState(s.state)
	wasPaused := s.pausedPlayback
	if op.Kind == OpPause {
		if s.canHoldPlaybackLocked() {
			s.pausePlaybackLocked()
		}
	}
	base := cloneState(s.state)
	next, err := Apply(base, expected, op)
	if err != nil {
		var rollbackErr error
		skipped, rollbackErr = s.rollbackPauseLocked(before, wasPaused, async)
		return cloneState(s.state), errors.Join(err, rollbackErr)
	}
	revision, err := s.store.Save(ctx, s.channel, s.revision, next)
	if err != nil {
		var rollbackErr error
		skipped, rollbackErr = s.rollbackPauseLocked(before, wasPaused, async)
		return cloneState(s.state), errors.Join(err, rollbackErr)
	}
	s.state, s.revision = next, revision
	s.resumeOwed = 0
	if op.Kind == OpResume {
		s.startRequest++
	}
	switch op.Kind {
	case OpPause:
		s.pausePlaybackLocked()
	case OpStop, OpClear:
		s.closePlaybackLocked()
	case OpSkip:
		if !s.state.Paused && s.state.Current != nil {
			s.closeForNextLocked()
		} else {
			s.closePlaybackLocked()
		}
	case OpResume:
		s.resumePlaybackLocked()
	}
	if !s.state.Paused && s.state.Current != nil && s.playback == nil && async {
		s.scheduleStartLocked()
	} else if !s.state.Paused && s.state.Current != nil && s.playback == nil {
		var startErr error
		skipped, startErr = s.startLocked(ctx, op.Kind == OpResume || op.Kind == OpSkip, nil)
		if err := startErr; err != nil {
			_ = s.pauseLocked(ctx)
			s.signalLocked()
			return cloneState(s.state), err
		}
	}
	s.idleCheckLocked()
	s.signalLocked()
	return cloneState(s.state), nil
}

// ApplyPersistedSnapshot adopts a revision committed by another authorized
// component. It never writes that mutation again. It writes one resume of its own only when R's mark is owed
// (resumeOwed: a read adopted R first, then one or more of this Supervisor's own revision-checked saves and nothing
// else moved past R, the store still holding the revision it last saved), startPlayback is set (or
// SchedulePersistedSnapshot's start), the committed state plays a track, the Supervisor's own saves left a track to
// resume, and nothing plays or starts yet: that save puts Paused = false over the Supervisor's stale pause before the
// start, so the stored Paused matches the playback. startPlayback must be true only for a live, explicit Resume or a
// Skip from an already-playing queue; restored or metadata-only snapshots cannot start audio. A failed start is
// skipped for a provider failure, or durably paused at a new CAS revision so the persisted queue cannot claim
// playback is active. Because the external mutation is already committed, the request context does not own runtime
// adoption; bounded reads and playback use the supervisor's lifetime context instead.
func (s *Supervisor) ApplyPersistedSnapshot(ctx context.Context, committed State, expected uint64, startPlayback bool) (uint64, error) {
	applied, _, err := s.applyPersistedSnapshot(ctx, committed, expected, startPlayback, false)
	return applied, err
}

// applyPersistedSnapshot is ApplyPersistedSnapshot. deferStart is SchedulePersistedSnapshot's start: an owed resume
// (resumeOwed) is taken as for startPlayback, durably resumed but not started; owedTaken reports it, and the caller
// schedules the start off the interaction drain.
func (s *Supervisor) applyPersistedSnapshot(ctx context.Context, committed State, expected uint64, startPlayback, deferStart bool) (applied uint64, owedTaken bool, err error) {
	if ctx == nil {
		return 0, false, errors.New("nil persisted music snapshot context")
	}
	loadCtx, cancelLoad := context.WithTimeout(s.ctx, 5*time.Second)
	stored, revision, err := s.store.Load(loadCtx, s.channel)
	cancelLoad()
	s.mu.Lock()
	var skipped []SkippedTrack
	defer func() {
		if deferStart {
			// SchedulePersistedSnapshot's start is on its way: the hold this hand-off took (a committed skip) stays
			// until its second half took the lock again and scheduled the start, or settled (scheduleAfterHandOff).
			// A start that ends while the lock is free between the halves leaves it alone.
			s.pendingStarts++
		} else {
			s.settleStreamHoldLocked()
		}
		s.mu.Unlock()
		s.reportSkipped(skipped)
	}()
	if s.closed {
		return s.revision, false, ErrSupervisorClosed
	}
	if err != nil {
		return s.revision, false, err
	}
	if committed.Revision != expected {
		return s.revision, false, ErrRevisionConflict
	}
	// R's hand-off spends R's mark whichever way it goes (resumeOwed). It is owed only while the store still holds the
	// revision this Supervisor runs on: then every revision after R is one of its own revision-checked saves.
	owed := s.resumeOwed == expected && revision == s.revision && expected <= s.revision
	if s.resumeOwed == expected {
		s.resumeOwed = 0
	}
	state := cloneState(committed)
	// The owed save resumes the state the Supervisor's own saves left (expected < s.revision): when they ended the queue
	// there is no track to resume, and the hand-off is answered as a stale one, saving nothing.
	resumable := expected == s.revision || s.state.Current != nil
	if owed && resumable && (startPlayback || deferStart) && !committed.Paused && committed.Current != nil {
		// A read adopted this committed resume before its hand-off and kept the local pause: the resume still owns its
		// start. A track that plays or starts already needs nothing.
		if !s.state.Paused && ((s.playback != nil && !s.pausedPlayback) || s.starting != nil) {
			return s.revision, false, nil
		}
		if expected < s.revision {
			// The Supervisor's own saves wrote the stale pause over R: resume the state they left, durably first. That
			// state is what plays: after a paused track's end advanced (advanceLocked) it is the next track, after a
			// failed item's removal the one after it, and after EmptyRoom (no production caller today) the same track,
			// even in the empty room. A committed /pause, /stop or /skip after R never gets here (owed is false).
			next, err := Apply(cloneState(s.state), s.state.Revision, Operation{Kind: OpResume, NowMS: time.Now().UnixMilli()})
			if err != nil {
				return s.revision, false, err
			}
			saveCtx, cancel := context.WithTimeout(client.WithInteractive(s.ctx), 5*time.Second)
			saved, err := s.store.Save(saveCtx, s.channel, s.revision, next)
			cancel()
			if err != nil {
				return s.revision, false, err
			}
			state, revision = next, saved
		}
		owedTaken = true
	} else {
		if revision != expected {
			if revision > s.revision {
				s.adoptLocked(stored, revision)
			}
			return s.revision, false, nil
		}
		if expected < s.revision && (!startPlayback || s.playback != nil) {
			// The Supervisor saved on top of this committed revision while the hand-off waited for the lock (an advance
			// that adopted it, advanceLocked): every Supervisor save sits on the revision it last saw, so the snapshot is
			// already included. A /play that found nothing playing answers unavailable either way (it needs the start
			// below).
			return s.revision, owedTaken, nil
		}
		if expected <= s.revision {
			if expected == s.revision && !startPlayback {
				return s.revision, owedTaken, nil
			}
			return s.revision, false, ErrRevisionConflict
		}
	}
	if state.Current == nil || s.state.Current == nil || state.Current.ID != s.state.Current.ID {
		if (startPlayback || deferStart) && !state.Paused && state.Current != nil && s.state.Current != nil {
			// A committed skip: the next track starts on the stream the skipped one played through.
			s.closeForNextLocked()
		} else {
			s.closePlaybackLocked()
		}
	}
	s.state, s.revision = cloneState(state), revision
	s.resumeOwed = 0
	if state.Paused {
		s.pausePlaybackLocked()
	}
	if startPlayback {
		s.resumePlaybackLocked()
		s.startRequest++
	}
	if startPlayback && !state.Paused && state.Current != nil && s.playback == nil {
		requested := state.Current.ID
		var startErr error
		skipped, startErr = s.startLocked(s.ctx, true, nil)
		// The requested track failed and left the queue: its command answers for it, not a channel notice.
		var removed *SkippedTrack
		skipped, removed = withoutItem(skipped, requested)
		if err := startErr; err != nil {
			pauseCtx, cancel := context.WithTimeout(context.WithoutCancel(s.ctx), 5*time.Second)
			_ = s.pauseLocked(pauseCtx)
			cancel()
			s.signalLocked()
			if removed != nil {
				return s.revision, owedTaken, &TrackRemovedError{ItemID: requested, Cause: removed.Failure}
			}
			return s.revision, owedTaken, err
		}
		if removed != nil {
			var playing *Track
			if s.playback != nil && s.state.Current != nil {
				current := *s.state.Current
				playing = &current
			}
			s.idleCheckLocked()
			s.signalLocked()
			return s.revision, owedTaken, &TrackRemovedError{ItemID: requested, Playing: playing, Cause: removed.Failure}
		}
	}
	s.idleCheckLocked()
	s.signalLocked()
	return s.revision, owedTaken, nil
}

// RefreshState repairs a missed hand-off from durable state without starting audio.
// The native read runs outside the state mutex; a newer runtime revision wins a racing read.
func (s *Supervisor) RefreshState(ctx context.Context) (State, uint64, error) {
	stored, revision, err := s.store.Load(ctx, s.channel)
	if err != nil {
		return State{}, 0, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return State{}, s.revision, ErrSupervisorClosed
	}
	if revision > s.revision {
		s.adoptLocked(stored, revision)
	}
	return cloneState(s.state), s.revision, nil
}

func (s *Supervisor) adoptLocked(state State, revision uint64) {
	state = cloneState(state)
	if state.Current != nil && s.state.Current != nil && state.Current.ID == s.state.Current.ID {
		// Durable reads are restart-safe (paused), not a live playback command.
		// Metadata adoption must retain both a live track and an in-flight start.
		state.Paused = s.state.Paused
		if !state.Paused && s.playback != nil {
			// Load clears a playing snapshot's stale playhead for restart safety.
			// A live metadata refresh must keep this process's playback position.
			state.PositionMS = s.state.PositionMS
			state.PositionAtMS = s.state.PositionAtMS
		}
		if state.Paused && !s.pausedPlayback {
			s.pausePlaybackLocked()
		}
		if s.pausedPlayback {
			state.PositionMS = s.state.PositionMS
			state.PositionAtMS = 0
		}
	} else {
		s.closePlaybackLocked()
		state.Paused = true
	}
	s.state, s.revision = state, revision
	s.resumeOwed = revision
	s.idleCheckLocked()
	s.signalLocked()
}

// SchedulePersistedSnapshot adopts first, then schedules provider work off the
// interaction drain. A later pause/skip invalidates the scheduled start.
func (s *Supervisor) SchedulePersistedSnapshot(ctx context.Context, state State, revision uint64, start bool) (uint64, error) {
	if ctx == nil {
		return 0, errors.New("nil persisted music snapshot context")
	}
	adopted, owed, err := s.applyPersistedSnapshot(ctx, state, revision, false, start)
	return s.scheduleAfterHandOff(state, revision, start, adopted, owed, err)
}

// scheduleAfterHandOff is SchedulePersistedSnapshot's second half, once applyPersistedSnapshot released the lock: it
// schedules the committed start, or settles the hold when there is none to schedule. With start, the first half
// counted the hand-off as a pending start (applyPersistedSnapshot with deferStart); it is uncounted here, under the
// lock, before anything settles.
func (s *Supervisor) scheduleAfterHandOff(state State, revision uint64, start bool, adopted uint64, owed bool, err error) (uint64, error) {
	if err != nil || !start {
		if start {
			s.mu.Lock()
			s.pendingStarts--
			s.settleStreamHoldLocked()
			s.mu.Unlock()
		}
		return adopted, err
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	s.pendingStarts--
	defer s.settleStreamHoldLocked() // a hand-off that schedules no start lets the skip's hold go
	if s.closed {
		return s.revision, ErrSupervisorClosed
	}
	if owed && s.revision == adopted {
		// The committed resume was owed (resumeOwed) and is now durable on the state the Supervisor's own saves left;
		// nothing changed while the lock was free. Its start runs off the drain, as below.
		s.resumePlaybackLocked()
		if !s.state.Paused && s.state.Current != nil && s.playback == nil {
			s.scheduleStartLocked()
		}
		return s.revision, nil
	}
	if s.revision == revision && !state.Paused && state.Current != nil {
		// A concurrent read may already have adopted this revision from the
		// restart-safe store view (paused). This explicit, committed Resume
		// still owns its hand-off; a newer Pause/Skip revision would fail the
		// revision check above instead of reviving an obsolete start.
		if s.state.Paused {
			s.state = cloneState(state)
			s.signalLocked()
		}
		s.resumePlaybackLocked()
		if !s.state.Paused && s.state.Current != nil && s.playback == nil {
			s.scheduleStartLocked()
		}
	}
	return s.revision, nil
}

func (s *Supervisor) scheduleStartLocked() {
	s.startRequest++
	request := s.startRequest
	s.pendingStarts++
	go func() {
		s.mu.Lock()
		s.pendingStarts--
		if s.closed || request != s.startRequest || s.state.Paused || s.state.Current == nil {
			// A newer request that is still scheduled or running keeps the hold; with none, it goes now.
			s.settleStreamHoldLocked()
			s.mu.Unlock()
			return
		}
		skips, err := s.startLocked(s.ctx, true, nil)
		if err != nil && request == s.startRequest && !s.closed {
			pauseCtx, cancel := context.WithTimeout(context.WithoutCancel(s.ctx), 5*time.Second)
			_ = s.pauseLocked(pauseCtx)
			cancel()
		}
		s.idleCheckLocked()
		s.signalLocked()
		s.mu.Unlock()
		s.reportSkipped(skips)
		if err != nil && s.onAutomaticPlaybackFailure != nil {
			s.onAutomaticPlaybackFailure(s.ctx, err)
		}
	}()
}

// WithSkippedTrack reports a failed item only after its removal is durable.
func WithSkippedTrack(report func(context.Context, []SkippedTrack)) SupervisorOption {
	return func(s *Supervisor) { s.onSkipped = report }
}
func WithPlaybackLog(logger *slog.Logger) SupervisorOption {
	return func(s *Supervisor) { s.logger = logger }
}

const maxConsecutiveStartSkips = 2
const maxTotalStartSkips = 5
const maxStartDuration = 45 * time.Second

type startRun struct {
	request     uint64
	interrupted bool
	cancel      context.CancelFunc
	done        chan struct{}
}
type startBudget struct {
	skipped, consecutive int
	deadline             time.Time
}

func (b *startBudget) succeeded() { b.consecutive = 0 }

func (b *startBudget) exhausted(now time.Time) bool {
	return b.consecutive >= maxConsecutiveStartSkips || b.skipped >= maxTotalStartSkips || !now.Before(b.deadline)
}

func (s *Supervisor) reportSkipped(skips []SkippedTrack) {
	if len(skips) > 0 && s.onSkipped != nil {
		s.onSkipped(s.ctx, skips)
	}
}

// startLocked returns with s.mu held, but provider startup runs without it.
// State changes cancel the pending run; no stale result can publish into it.
func (s *Supervisor) startLocked(ctx context.Context, explicit bool, budget *startBudget) ([]SkippedTrack, error) {
	// Whatever way this start ends (played, failed, cancelled, or it found nothing to start), a hold that no other start
	// is running or scheduled for is let go at once, not at the publisher's bound.
	defer s.settleStreamHoldLocked()
	for s.starting != nil {
		pending := s.starting.done
		s.pendingStarts++
		s.mu.Unlock()
		select {
		case <-pending:
		case <-ctx.Done():
		}
		s.mu.Lock()
		s.pendingStarts--
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		if s.closed || s.state.Paused || s.state.Current == nil || s.playback != nil {
			return nil, nil
		}
	}
	if explicit {
		ctx = client.WithInteractive(ctx)
	} else {
		ctx = client.WithBackground(ctx)
	}
	runCtx, cancelCause := context.WithCancelCause(ctx)
	cancel := func() { cancelCause(context.Canceled) }
	timeout := time.AfterFunc(maxStartDuration, func() { cancelCause(context.DeadlineExceeded) })
	successful := false
	run := &startRun{request: s.startRequest, cancel: cancel, done: make(chan struct{})}
	s.starting = run
	defer func() {
		timeout.Stop()
		if !successful {
			cancel()
		}
		if s.starting == run {
			s.starting = nil
		}
		close(run.done)
	}()
	if budget == nil {
		budget = &startBudget{}
	}
	// EOF successors share skip totals with their playing chain. Each startup
	// callback gets its own deadline; time spent successfully playing is free.
	budget.deadline = time.Now().Add(maxStartDuration)
	var skips []SkippedTrack
	for !s.closed && !s.state.Paused && s.state.Current != nil {
		if err := runCtx.Err(); err != nil {
			if run.interrupted || run.request != s.startRequest {
				return skips, nil
			}
			return skips, context.Cause(runCtx)
		}
		if budget.exhausted(time.Now()) {
			return skips, s.pauseLocked(ctx)
		}
		if s.atTrackEndLocked() {
			// A cold start at the end produces no audio: the track has finished.
			next, applyErr := Apply(cloneState(s.state), s.state.Revision, Operation{Kind: OpComplete, NowMS: time.Now().UnixMilli()})
			if applyErr != nil {
				return skips, applyErr
			}
			revision, saveErr := s.store.Save(runCtx, s.channel, s.revision, next)
			if saveErr != nil {
				return skips, saveErr
			}
			s.state, s.revision = next, revision
			continue
		}
		track := *s.state.Current
		startCtx, startTimer := withStartTimer(WithPlaybackItem(WithStartAtMS(runCtx, s.state.PositionMS), track.ID, s.restored[track.ID]))
		startBegan := time.Now()
		held := s.streamHold
		s.mu.Unlock()
		var p Playback
		var err error
		if starter, ok := s.starter.(interface {
			StartExplicit(context.Context, Track) (Playback, error)
		}); explicit && ok {
			p, err = starter.StartExplicit(startCtx, track)
		} else {
			p, err = s.starter.Start(startCtx, track)
		}
		s.mu.Lock()
		if held != nil && s.streamHold == held {
			// The start joined the held stream (the hold's reference went to its track), or it failed, was cancelled
			// or returned nothing: the hold has done its work either way. A skip during the start took a new one.
			s.releaseStreamHoldLocked()
		}
		if run.interrupted || s.closed || s.state.Paused || s.state.Current == nil || s.state.Current.ID != track.ID {
			if p != nil {
				s.mu.Unlock()
				_ = p.Close()
				s.mu.Lock()
			}
			return skips, nil
		}
		if runCtx.Err() != nil {
			if p != nil {
				s.mu.Unlock()
				_ = p.Close()
				s.mu.Lock()
			}
			if run.interrupted || run.request != s.startRequest || s.closed || s.state.Paused || s.state.Current == nil || s.state.Current.ID != track.ID {
				return skips, nil
			}
			return skips, context.Cause(runCtx)
		}
		if err != nil {
			if run.request != s.startRequest {
				return skips, nil
			}
			// v0.1.0-bot2.2: a track that failed to start leaves the queue and persistence (not only a permanent
			// provider failure), so a later /play never resumes it; the next queued track starts.
			if !startFailed(err) {
				return skips, err
			}
			if removeErr := s.removeCurrentLocked(runCtx); removeErr != nil {
				return skips, removeErr
			}
			skips = append(skips, SkippedTrack{Track: track, Failure: err})
			budget.skipped++
			budget.consecutive++
			if budget.exhausted(time.Now()) && s.state.Current != nil {
				return skips, s.pauseLocked(ctx)
			}
			continue
		}
		if p == nil || p.Done() == nil {
			if p != nil {
				_ = p.Close()
			}
			return skips, errors.New("music track starter returned invalid playback")
		}
		s.recordTimingLocked(startTimer.finish(track.ID, startBegan, time.Now()))
		budget.succeeded()
		successful = true
		timeout.Stop()
		go func() { <-p.Done(); cancel() }()
		s.playback = p
		s.playingItem = track.ID
		if holder, ok := p.(StreamHolder); ok {
			s.holder = holder
		}
		s.state.PositionAtMS = time.Now().UnixMilli()
		go s.monitor(p, budget)
		return skips, nil
	}
	return skips, nil
}

// endTolerance is how close to the known duration an unclassified stream end still counts as the track's own end.
const endTolerance = 3 * time.Second

// endDetail is the fixed verdict logged on a playback end: eof, cancelled, connection, helper or invalid.
func endDetail(err error) string {
	switch {
	case err == nil:
		return "eof"
	case errors.Is(err, context.Canceled):
		return "cancelled"
	case errors.Is(err, ErrConnectionEnded), errors.Is(err, ErrNotAdmitted), errors.Is(err, ErrPlayerUnavailable), errors.Is(err, ErrNeedsExplicitPlay):
		return "connection"
	case errors.Is(err, helper.ErrClosed), errors.Is(err, helper.ErrOutcomeUnknown), errors.Is(err, helper.ErrLaunch):
		return "helper"
	}
	return "invalid"
}

// endedAtDurationLocked reports whether the playing track ran to within endTolerance of its known duration.
func (s *Supervisor) endedAtDurationLocked(p Playback) bool {
	c := s.state.Current
	if c == nil || c.ID != s.playingItem || c.DurationMS <= 0 {
		return false
	}
	var elapsed int64
	if source, ok := p.(Pausable); ok {
		elapsed = source.PositionMS()
	} else if s.state.PositionAtMS > 0 {
		elapsed = s.state.PositionMS + time.Now().UnixMilli() - s.state.PositionAtMS
	} else {
		return false
	}
	return elapsed >= c.DurationMS-endTolerance.Milliseconds()
}

func (s *Supervisor) monitor(p Playback, budget *startBudget) {
	if s.advanceOnInputEnd(p, budget) {
		return
	}
	<-p.Done()
	err := p.Wait()
	s.mu.Lock()
	var skipped []SkippedTrack
	defer func() { s.mu.Unlock(); s.reportSkipped(skipped) }()
	if s.closed || s.playback != p {
		return
	}
	s.playback = nil
	wasPaused := s.pausedPlayback
	if wasPaused {
		s.cancelPauseLocked()
		if err != nil {
			s.signalLocked()
			s.idleCheckLocked()
			return
		}
	}
	logger := s.logger
	if logger == nil {
		logger = slog.Default()
	}
	logger = logger.With("item_id", s.playingItem, "restored", s.restored[s.playingItem])
	class, detail, err := s.playbackEndLocked(err)
	if errors.Is(err, encode.ErrInvalidOpus) && detail == "invalid" && s.endedAtDurationLocked(p) {
		// The Ogg stream stopped without its closing page at the track's own end: a normal end, not a failure.
		// The Bot decides this from the known duration and logs only the verdict, never the duration.
		logger.InfoContext(s.ctx, "bot music playback ended", "class", "eof", "detail", "eof")
		err = nil
	} else if err != nil {
		s.logPlaybackEnd(logger, err, class, detail)
	} else {
		logger.InfoContext(s.ctx, "bot music playback ended", "class", "eof", "detail", detail)
	}
	defer s.idleCheckLocked()
	if err != nil {
		if errors.Is(err, ErrSourceGone) && s.state.Current != nil && s.state.Current.Provider == ProviderYouTube {
			if source, ok := p.(Pausable); ok {
				s.state.PositionMS = s.playbackPositionLocked(source)
				s.state.PositionAtMS = 0
				var startErr error
				skipped, startErr = s.automaticStartLocked(budget)
				if startErr != nil {
					_ = s.pauseLocked(s.ctx)
					if s.onAutomaticPlaybackFailure != nil {
						s.onAutomaticPlaybackFailure(s.ctx, startErr)
					}
				}
				s.signalLocked()
				return
			}
		}
		// v0.1.0-bot2.2: a track that ended on an error leaves the queue (a channel notice says so; no command waits)
		// and the next queued one starts. A user's pause or stop never reaches here.
		if trackFailed(err) && s.state.Current != nil && s.state.Current.ID == s.playingItem {
			track := *s.state.Current
			if removeErr := s.removeCurrentLocked(s.ctx); removeErr == nil {
				skipped = append(skipped, SkippedTrack{Track: track, Failure: err})
				if !s.state.Paused && s.state.Current != nil {
					var skips []SkippedTrack
					var startErr error
					skips, startErr = s.automaticStartLocked(budget)
					skipped = append(skipped, skips...)
					if startErr != nil {
						if s.onAutomaticPlaybackFailure != nil {
							s.onAutomaticPlaybackFailure(s.ctx, startErr)
						}
						_ = s.pauseLocked(s.ctx)
					}
				}
				s.signalLocked()
				return
			}
		}
		_ = s.pauseLocked(s.ctx)
		s.signalLocked()
		return
	}
	// A clean EOF that won the race with Pause still owns its advance.
	skipped = s.advanceLocked(budget, wasPaused)
}

// advanceLocked completes the current track after its clean end and starts the next one. Complete runs against a
// playing base; wasPaused (an EOF that won the race with Pause) keeps the successor paused.
func (s *Supervisor) advanceLocked(budget *startBudget, wasPaused bool) []SkippedTrack {
	// The save's notice (DeferNotice) goes out once the next track's start returns, or after advanceNoticeLimit if that
	// is sooner: the listeners' reads it sets off would otherwise run on the Bot's helper between the start's own calls
	// (advance_notice.go). The save is on the audible path (the next track waits for it), so it is interactive on the
	// helper's gate, not background work.
	saveCtx, flushNotices := withDeferredNotices(client.WithInteractive(s.ctx))
	defer flushNotices()
	var next State
	var revision uint64
	for attempt := 0; ; attempt++ {
		base := cloneState(s.state)
		if wasPaused {
			base.Paused = false
		}
		var applyErr error
		next, applyErr = Apply(base, s.state.Revision, Operation{Kind: OpComplete, NowMS: time.Now().UnixMilli()})
		if applyErr != nil {
			_ = s.pauseLocked(s.ctx)
			s.signalLocked()
			return nil
		}
		if wasPaused {
			next.Paused = true
			next.PositionAtMS = 0
		}
		saveBegan := time.Now()
		var saveErr error
		revision, saveErr = s.store.Save(saveCtx, s.channel, s.revision, next)
		s.logAdvanceSave(saveErr, time.Since(saveBegan))
		if saveErr == nil {
			break
		}
		// A command's enqueue commits to the store before its hand-off reaches this Supervisor, so a track that ends in
		// that window finds the store ahead of s.revision. The queue it holds is the user's: adopt it and complete
		// again, rather than pausing the player and leaving the track that was just queued unplayed.
		if attempt >= advanceSaveRetries || !s.adoptNewerStoredLocked() {
			_ = s.pauseLocked(s.ctx)
			s.signalLocked()
			return nil
		}
	}
	s.state, s.revision = next, revision
	var skipped []SkippedTrack
	if !s.state.Paused && s.state.Current != nil {
		after := s.noticeAfter
		if after == nil {
			after = func(d time.Duration, fn func()) Timer { return time.AfterFunc(d, fn) }
		}
		limit := after(advanceNoticeLimit, flushNotices)
		var startErr error
		skipped, startErr = s.automaticStartLocked(budget)
		limit.Stop()
		flushNotices()
		if err := startErr; err != nil {
			if s.onAutomaticPlaybackFailure != nil {
				s.onAutomaticPlaybackFailure(s.ctx, err)
			}
			_ = s.pauseLocked(s.ctx)
		}
	}
	s.signalLocked()
	return skipped
}

// advanceSaveRetries bounds how many newer stored revisions one advance adopts before it gives up and pauses.
const advanceSaveRetries = 2

// adoptNewerStoredLocked adopts the stored state when the store holds a newer revision than the one this Supervisor
// runs on, and reports whether it did. A failed read adopts nothing.
func (s *Supervisor) adoptNewerStoredLocked() bool {
	loadCtx, cancel := context.WithTimeout(client.WithInteractive(s.ctx), 5*time.Second)
	defer cancel()
	stored, revision, err := s.store.Load(loadCtx, s.channel)
	if err != nil || revision <= s.revision {
		return false
	}
	s.adoptLocked(stored, revision)
	return true
}

// logAdvanceSave logs the advance's durable save: its stage, class and duration only.
func (s *Supervisor) logAdvanceSave(err error, took time.Duration) {
	logger := s.logger
	if logger == nil {
		logger = slog.Default()
	}
	class := "ok"
	if err != nil {
		class = helper.Class(err)
	}
	logger.InfoContext(s.ctx, "bot music advance", "stage", "advance_save", "class", class, "duration_ms", took.Milliseconds())
}

// advanceOnInputEnd advances to the next track as soon as p's input ended cleanly, while p still plays the tail its
// queue holds: p moves to the draining slot, the next track is saved and started beside it, and its publication
// holds its first sample until p played out. It reports whether it took over p's end; otherwise (no input signal, a
// failed or paused input, p replaced or closed) monitor handles p's Done as before.
func (s *Supervisor) advanceOnInputEnd(p Playback, budget *startBudget) bool {
	input, ok := p.(DrainingPlayback)
	if !ok || input.InputDone() == nil {
		return false
	}
	select {
	case <-input.InputDone():
	case <-p.Done():
		return false
	}
	inputErr := input.InputErr()
	s.mu.Lock()
	if s.closed || s.playback != p || s.pausedPlayback ||
		(inputErr != nil && (!errors.Is(inputErr, encode.ErrInvalidOpus) || endDetail(inputErr) != "invalid" || !s.endedAtDurationLocked(p))) {
		s.mu.Unlock()
		return false
	}
	logger := s.logger
	if logger == nil {
		logger = slog.Default()
	}
	logger = logger.With("item_id", s.playingItem, "restored", s.restored[s.playingItem])
	s.playback, s.draining = nil, p
	// The next start may be slower than p's tail: the hold keeps the stream published until it joins (gpui13).
	s.holdStreamLocked()
	skipped := s.advanceLocked(budget, false)
	s.settleStreamHoldLocked() // nothing started (the queue ended, a save failed): the hold is not needed
	s.idleCheckLocked()
	s.mu.Unlock()
	s.reportSkipped(skipped)

	<-p.Done()
	err := p.Wait()
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.draining == p {
		s.draining = nil
	}
	if err == nil || (inputErr != nil && errors.Is(err, inputErr)) {
		logger.InfoContext(s.ctx, "bot music playback ended", "class", "eof", "detail", "eof")
	} else {
		class, detail, err := s.playbackEndLocked(err)
		s.logPlaybackEnd(logger, err, class, detail)
	}
	return true
}

func (s *Supervisor) pauseLocked(ctx context.Context) error {
	next, err := Apply(s.state, s.state.Revision, Operation{Kind: OpPause, NowMS: time.Now().UnixMilli()})
	if err != nil {
		s.state.Paused = true
		return err
	}
	revision, err := s.store.Save(ctx, s.channel, s.revision, next)
	if err != nil {
		s.state.Paused = true
		return err
	}
	s.state, s.revision = next, revision
	return nil
}

// EmptyRoom pauses the queue, closes the per-track provider, and schedules the
// caller's leave action after the configured grace. Position remains the last
// persisted value; this supervisor is not ready for production until providers
// can pause and report the current position accurately.
func (s *Supervisor) EmptyRoom(ctx context.Context) error {
	if ctx == nil {
		return errors.New("nil music operation context")
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed {
		return ErrSupervisorClosed
	}
	next, err := Apply(s.state, s.state.Revision, Operation{Kind: OpPause, NowMS: time.Now().UnixMilli()})
	if err != nil {
		return err
	}
	revision, err := s.store.Save(ctx, s.channel, s.revision, next)
	if err != nil {
		return err
	}
	s.state, s.revision = next, revision
	s.closePlaybackLocked()
	if s.emptyTimer != nil {
		s.emptyTimer.Stop()
	}
	if s.onEmpty != nil {
		s.emptyTimer = s.afterFunc(s.grace, s.onEmpty)
	}
	s.idleCheckLocked()
	s.signalLocked()
	return nil
}

// RoomOccupied cancels a pending leave callback when someone returns.
func (s *Supervisor) RoomOccupied() {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.emptyTimer != nil {
		s.emptyTimer.Stop()
		s.emptyTimer = nil
	}
}

// interruptStartLocked cancels the start still running, if any; its result is discarded when it returns.
func (s *Supervisor) interruptStartLocked() {
	if s.starting != nil {
		s.starting.interrupted = true
		s.starting.cancel()
	}
}

func (s *Supervisor) closePlaybackLocked() {
	s.cancelPauseLocked()
	s.startRequest++
	s.interruptStartLocked()
	// The playback closes before the draining tail: the tail's end opens the playback's first-sample gate, so the
	// other order could publish one sample of the next track after a stop or skip.
	if s.playback != nil {
		p := s.playback
		s.playback = nil
		_ = p.Close()
	}
	s.closeDrainingLocked()
	s.releaseStreamHoldLocked()
}

// closeForNextLocked closes the playing and draining tracks for a skip whose next track starts: the stream they play
// through is held first, so it stays published until the next start joins it (gpui13, ruling R2). A start still running
// (skip, then skip) is cancelled before the hold is taken: the pool's start adopts a hold only while its context is
// live, so the cancelled start can never adopt this hold and then let go of it.
func (s *Supervisor) closeForNextLocked() {
	s.interruptStartLocked()
	s.holdStreamLocked()
	held := s.streamHold
	s.streamHold = nil
	s.closePlaybackLocked()
	s.streamHold = held
}

// holdStreamLocked takes a new hold of the room's stream through the last started playback, replacing the one held
// (a skip while the next track starts): the publisher takes the new reference before it lets go of the old one. When
// nothing can be held, the old hold is released.
func (s *Supervisor) holdStreamLocked() {
	var release func()
	ok := false
	if s.holder != nil {
		release, ok = s.holder.HoldStream()
	}
	old := s.streamHold
	s.streamHold = nil
	if ok {
		s.streamHold = &heldStream{release: release}
	}
	if old != nil {
		old.release()
	}
}

// settleStreamHoldLocked releases the hold when no start is running or scheduled to take it: an advance or skip whose
// start bailed out, or that had nothing to start.
func (s *Supervisor) settleStreamHoldLocked() {
	if s.streamHold != nil && s.starting == nil && s.pendingStarts == 0 {
		s.releaseStreamHoldLocked()
	}
}

func (s *Supervisor) releaseStreamHoldLocked() {
	if h := s.streamHold; h != nil {
		s.streamHold = nil
		h.release()
	}
}

// closeDrainingLocked ends the draining track's tail at once (a stop, skip, pause or leave). Close or pause the
// playback first: the tail's end opens its first-sample gate.
func (s *Supervisor) closeDrainingLocked() {
	if d := s.draining; d != nil {
		s.draining = nil
		_ = d.Close()
	}
}
func (s *Supervisor) signalLocked() { close(s.changed); s.changed = make(chan struct{}) }

// WaitForChange waits until persisted state or playback status changes.
func (s *Supervisor) WaitForChange(ctx context.Context) error {
	if ctx == nil {
		return errors.New("nil music wait context")
	}
	s.mu.Lock()
	changed := s.changed
	s.mu.Unlock()
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-changed:
		return nil
	}
}

func (s *Supervisor) Close() error {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil
	}
	s.closed = true
	if s.stopLifetime != nil {
		s.stopLifetime()
	}
	if s.emptyTimer != nil {
		s.emptyTimer.Stop()
		s.emptyTimer = nil
	}
	if s.idleTimer != nil {
		s.idleTimer.Stop()
		s.idleTimer = nil
	}
	s.closePlaybackLocked()
	s.cancelPrefetchLocked()
	var pending <-chan struct{}
	if s.starting != nil {
		pending = s.starting.done
	}
	s.mu.Unlock()
	if pending != nil {
		<-pending
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	var err error
	if closer, ok := s.starter.(io.Closer); ok {
		err = closer.Close()
	}
	s.signalLocked()
	return err
}
