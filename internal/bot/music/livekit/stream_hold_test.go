package livekit

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/runtime"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/media"
	"github.com/dilla-chat/dilla/internal/sframe"
)

// gpui13: the stream hold (stream_hold.go). The next track's start is made slower than the tail before it by a call
// catch-up that waits for the test (live: 1.74 s of call, provider, encoder and room stages against a 1 s tail).

// holdHarness is a drain pool whose next start can be held up in its catch-up, whose hold bound runs on a manual
// clock, whose call group hints are sent by the test, and whose switch lines are counted.
type holdHarness struct {
	p       *Pool
	backend *drainBackend
	call    client.Call
	group   id.ID
	ctx     context.Context

	mu       sync.Mutex
	gate     chan error // armed: the next start's catch-up waits for it and returns what it sends
	entered  chan struct{}
	bounds   []func()
	limits   []time.Duration
	watchers map[int]func()
	nextW    int
	watched  chan struct{}
	switches []map[string]any
	switched chan struct{}
}

type holdTimer struct {
	h  *holdHarness
	at int
}

func (t holdTimer) Stop() bool {
	t.h.mu.Lock()
	defer t.h.mu.Unlock()
	t.h.bounds[t.at] = nil
	return true
}

func newHoldHarness(t *testing.T, callID, groupID byte) *holdHarness {
	t.Helper()
	p, backend := newDrainPool(t)
	h := &holdHarness{p: p, backend: backend, watchers: map[int]func(){}, watched: make(chan struct{}, 16), switched: make(chan struct{}, 16)}
	h.call, h.group = poolCall(callID, groupID)
	p.holdAfter = func(d time.Duration, fn func()) music.Timer {
		h.mu.Lock()
		defer h.mu.Unlock()
		h.bounds, h.limits = append(h.bounds, fn), append(h.limits, d)
		return holdTimer{h: h, at: len(h.bounds) - 1}
	}
	p.SetCallGuards(CallGuards{
		CatchUp: func(ctx context.Context, _ id.ID) error {
			if !IsStartCatchUp(ctx) {
				return nil // the playing track's monitor tick
			}
			h.mu.Lock()
			gate, entered := h.gate, h.entered
			h.gate, h.entered = nil, nil
			h.mu.Unlock()
			if gate == nil {
				return nil
			}
			close(entered)
			return <-gate
		},
		Watch: func(_ id.ID, nudge func()) func() {
			h.mu.Lock()
			n := h.nextW
			h.nextW++
			h.watchers[n] = nudge
			h.mu.Unlock()
			h.watched <- struct{}{}
			return func() { h.mu.Lock(); delete(h.watchers, n); h.mu.Unlock() }
		},
	})
	h.ctx = music.WithPlaybackLogger(context.Background(), slog.New(&switchHandler{h: h}))
	return h
}

// switchHandler records the stream's switch lines.
type switchHandler struct{ h *holdHarness }

func (s *switchHandler) Enabled(context.Context, slog.Level) bool { return true }
func (s *switchHandler) WithAttrs([]slog.Attr) slog.Handler       { return s }
func (s *switchHandler) WithGroup(string) slog.Handler            { return s }
func (s *switchHandler) Handle(_ context.Context, r slog.Record) error {
	if r.Message != "bot music track switch" {
		return nil
	}
	attrs := map[string]any{}
	r.Attrs(func(a slog.Attr) bool { attrs[a.Key] = a.Value.Any(); return true })
	s.h.mu.Lock()
	s.h.switches = append(s.h.switches, attrs)
	s.h.mu.Unlock()
	s.h.switched <- struct{}{}
	return nil
}

func (h *holdHarness) start(t *testing.T, epochs EpochSource, source sourceLifecycle) *Session {
	t.Helper()
	s, err := h.p.startSource(h.ctx, h.call, h.group, epochs, source)
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func (h *holdHarness) hold(t *testing.T, s *Session) func() {
	t.Helper()
	release, ok := s.HoldStream()
	if !ok {
		t.Fatal("the track's stream could not be held")
	}
	return release
}

// slowStart starts source in the background with its catch-up held up; it returns once the start waits there. proceed
// lets the catch-up return err; result waits for the start's outcome.
func (h *holdHarness) slowStart(t *testing.T, epochs EpochSource, source sourceLifecycle) (proceed func(error), result func() (*Session, error)) {
	t.Helper()
	gate, entered := make(chan error, 1), make(chan struct{})
	h.mu.Lock()
	h.gate, h.entered = gate, entered
	h.mu.Unlock()
	type outcome struct {
		s   *Session
		err error
	}
	done := make(chan outcome, 1)
	go func() {
		s, err := h.p.startSource(h.ctx, h.call, h.group, epochs, source)
		done <- outcome{s, err}
	}()
	select {
	case <-entered:
	case <-time.After(time.Second):
		t.Fatal("the next start did not reach its catch-up")
	}
	return func(err error) { gate <- err }, func() (*Session, error) {
		t.Helper()
		select {
		case o := <-done:
			if o.s != nil {
				t.Cleanup(func() { _ = o.s.Close() })
			}
			return o.s, o.err
		case <-time.After(time.Second):
			t.Fatal("the next start did not return")
			return nil, nil
		}
	}
}

// hint sends a handshake or epoch hint for the call group to every watcher.
func (h *holdHarness) hint() {
	h.mu.Lock()
	var nudges []func()
	for _, n := range h.watchers {
		nudges = append(nudges, n)
	}
	h.mu.Unlock()
	for _, n := range nudges {
		n()
	}
}

// passBound runs every hold bound still armed: StreamHoldLimit passed on the pool's clock.
func (h *holdHarness) passBound() {
	h.mu.Lock()
	fns := append([]func(){}, h.bounds...)
	h.mu.Unlock()
	for _, fn := range fns {
		if fn != nil {
			fn()
		}
	}
}

func (h *holdHarness) waitWatch(t *testing.T) {
	t.Helper()
	select {
	case <-h.watched:
	case <-time.After(time.Second):
		t.Fatal("no call group watch was registered")
	}
}

func (h *holdHarness) waitSwitch(t *testing.T) map[string]any {
	t.Helper()
	select {
	case <-h.switched:
	case <-time.After(time.Second):
		t.Fatal("no track switch was logged")
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.switches[len(h.switches)-1]
}

func (h *holdHarness) switchCount() int {
	h.mu.Lock()
	defer h.mu.Unlock()
	return len(h.switches)
}

func waitTrackDone(t *testing.T, s *Session) {
	t.Helper()
	select {
	case <-s.Done():
	case <-time.After(time.Second):
		t.Fatal("the track did not end")
	}
}

// streamState is the pool's stream and its references (0 with no stream).
func streamState(p *Pool) (*liveStream, int) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.stream == nil {
		return nil, 0
	}
	return p.stream, p.stream.refs
}

func wantNoStream(t *testing.T, p *Pool) {
	t.Helper()
	if stream, refs := streamState(p); stream != nil || refs != 0 {
		t.Fatalf("the pool keeps a stream with %d references, want none", refs)
	}
}

func isTrackPacket(b []byte) bool { return len(b) == 3 && b[0] == 0xfc && b[2] == 0xaa }

// encryptSample is what the publication's frame encryptor does with a sample: its SFrame counter and KID.
func encryptSample(t *testing.T, sender *sframe.Sender, data []byte) (ctr, kid uint64) {
	t.Helper()
	frame, err := sender.Encrypt(sframe.Opus, sframe.Mic, 0, data)
	if err != nil {
		t.Fatal(err)
	}
	k, c, _, err := sframe.DecodeHeader(frame)
	if err != nil {
		t.Fatal(err)
	}
	return c, k
}

func wantEOF(t *testing.T, f *media.LiveOpusFeed) {
	t.Helper()
	if _, err := f.NextSample(context.Background()); !errors.Is(err, io.EOF) {
		t.Fatalf("the unpublished stream's NextSample = %v, want io.EOF (no frame after the unpublish)", err)
	}
}

// The first track ends on its own drain: its monitor lets go of the stream (and detaches it) as its last sample is
// handed out, racing the feed's booking of that sample. The feed hands it out and logs no cut either way
// (media.TestATrackDetachedWhileItsLastSampleIsInFlightHandsItOut).
func TestNextTrackSlowerThanTheTailKeepsOneStream(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 111, 112)
	first := h.start(t, epochs, drainTrack(t, 5))
	// The supervisor's advance: the hold, then the next start, which is slower than the whole tail.
	release := h.hold(t, first)
	defer release()
	proceed, result := h.slowStart(t, epochs, drainTrack(t, 3))

	feed, sender := streamFeed(t, h.backend), h.backend.senders[0]
	var counters []uint64
	take := func() []byte {
		data := feedSample(t, feed)
		ctr, _ := encryptSample(t, sender, data)
		counters = append(counters, ctr)
		return data
	}
	for i := range 5 {
		if got := sampleIndex(t, take()); got != i {
			t.Fatalf("tail sample %d = packet %d", i, got)
		}
	}
	if data := take(); isTrackPacket(data) {
		t.Fatal("after the drained tail the stream gave a track packet, want silence")
	}
	waitTrackDone(t, first) // the first track drained fully and let go of the stream
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes after the tail drained with the next start under way = %d, want 0", n)
	}
	for range 3 {
		if data := take(); isTrackPacket(data) {
			t.Fatal("the held stream gave a track packet, want silence")
		}
	}
	proceed(nil)
	second, err := result()
	if err != nil {
		t.Fatalf("the slow next start: %v", err)
	}
	if got := sampleIndex(t, take()); got != 0 {
		t.Fatalf("the held stream's next sample = packet %d, want the next track's first", got)
	}
	if n := h.backend.publishCount(); n != 1 {
		t.Fatalf("publications = %d, want the one stream", n)
	}
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes once the next track attached = %d, want 0", n)
	}
	if second.sender != sender {
		t.Fatal("the next track plays under another sender")
	}
	for i := 1; i < len(counters); i++ {
		if counters[i] <= counters[i-1] {
			t.Fatalf("SFrame counters %v do not strictly increase across the tail, the silence and the next track", counters)
		}
	}
	if cut, _ := h.waitSwitch(t)["cut"].(bool); cut {
		t.Fatal("the switch after a played-out tail logged cut=true")
	}
	if _, refs := streamState(h.p); refs != 1 {
		t.Fatalf("stream references with the next track attached = %d, want its 1 (the hold's went to it)", refs)
	}
	release() // the start joined: nothing left to release
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("a joined hold's release unpublished the stream (%d)", n)
	}
	_ = second.Close()
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after the next track ended = %d, want the stream's 1", n)
	}
	if n := h.switchCount(); n != 1 {
		t.Fatalf("track switch lines = %d, want 1", n)
	}
}

func TestSkipKeepsTheStream(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 113, 114)
	first := h.start(t, epochs, drainTrack(t, 50))
	feed := streamFeed(t, h.backend)
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("first sample = packet %d", got)
	}
	// The supervisor's skip (closeForNextLocked): the hold, then the skipped track's close, then the next start.
	release := h.hold(t, first)
	defer release()
	_ = first.Close()
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes after the skipped track closed = %d, want 0 (held)", n)
	}
	if data := feedSample(t, feed); isTrackPacket(data) {
		t.Fatal("the held stream gave a packet of the skipped track, want silence")
	}
	proceed, result := h.slowStart(t, epochs, drainTrack(t, 3))
	proceed(nil)
	if _, err := result(); err != nil {
		t.Fatal(err)
	}
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("after the skip the stream gave packet %d, want the next track's first", got)
	}
	if cut, _ := h.waitSwitch(t)["cut"].(bool); !cut {
		t.Fatal("the skip's switch did not log cut=true")
	}
	if n := h.backend.publishCount(); n != 1 {
		t.Fatalf("publications = %d, want 1", n)
	}
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes = %d, want 0", n)
	}
	if n := h.switchCount(); n != 1 {
		t.Fatalf("track switch lines = %d, want 1", n)
	}
}

func TestAHoldWhoseStartNeverJoinsUnpublishesAfterItsBound(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 115, 116)
	first := h.start(t, epochs, drainTrack(t, 2))
	release := h.hold(t, first)
	defer release()
	proceed, result := h.slowStart(t, epochs, drainTrack(t, 3))
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	feedSample(t, feed)
	feedSample(t, feed) // silence
	waitTrackDone(t, first)
	h.mu.Lock()
	limits := append([]time.Duration(nil), h.limits...)
	h.mu.Unlock()
	if len(limits) != 1 || limits[0] != 3*time.Second {
		t.Fatalf("hold bounds = %v, want one of 3 s", limits)
	}
	h.passBound() // the start still hangs 3 s on
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes once the hold's bound passed = %d, want 1", n)
	}
	wantNoStream(t, h.p)
	wantEOF(t, feed)
	// The start that finally comes publishes a stream of its own; the old release does nothing.
	release()
	proceed(nil)
	if _, err := result(); err != nil {
		t.Fatal(err)
	}
	if n := h.backend.publishCount(); n != 2 {
		t.Fatalf("publications = %d, want a new stream for the late start", n)
	}
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes = %d, want 1", n)
	}
}

func TestAnEpochChangeDuringAHoldSendsNothingUnderTheOldEpoch(t *testing.T) {
	epochs := &movingEpochs{epoch: epochAt(4, 4, 1, 2), state: &counterStateStub{}}
	h := newHoldHarness(t, 117, 118)
	first := h.start(t, epochs, drainTrack(t, 2))
	h.waitWatch(t) // the first track's monitor
	release := h.hold(t, first)
	defer release()
	h.waitWatch(t) // the hold's
	proceed, result := h.slowStart(t, epochs, drainTrack(t, 3))
	feed, sender := streamFeed(t, h.backend), h.backend.senders[0]
	for range 3 {
		if _, kid := encryptSample(t, sender, feedSample(t, feed)); kid != sframe.KID(1, 4) {
			t.Fatalf("a frame before the change under KID %d, want epoch 4's", kid)
		}
	}
	waitTrackDone(t, first)
	// A member leaves: the commit moves the call to epoch 5, and its hint arrives during the hold.
	epochs.set(epochAt(5, 5, 1), nil)
	h.hint()
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after the epoch hint = %d, want 1 (the hold ended)", n)
	}
	wantEOF(t, feed) // not one more frame under epoch 4
	proceed(nil)
	if _, err := result(); err != nil {
		t.Fatal(err)
	}
	if n := h.backend.publishCount(); n != 2 {
		t.Fatalf("publications = %d, want the next track's own stream", n)
	}
	h.backend.mu.Lock()
	next := h.backend.senders[1]
	h.backend.mu.Unlock()
	if kid := frameKID(t, next); kid != sframe.KID(1, 5) {
		t.Fatalf("the next track's frames under KID %d, want epoch 5's", kid)
	}
}

func TestAFailedStartReleasesTheHold(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 119, 120)
	first := h.start(t, epochs, drainTrack(t, 1))
	release := h.hold(t, first)
	proceed, result := h.slowStart(t, epochs, drainTrack(t, 3))
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	feedSample(t, feed)
	waitTrackDone(t, first)
	proceed(ErrCallCatchUpTerminal)
	if _, err := result(); err == nil {
		t.Fatal("the failing start succeeded")
	}
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes before the owner saw the failure = %d, want 0", n)
	}
	release() // the supervisor, once the start returned its error
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after the failed start's release = %d, want 1", n)
	}
	wantNoStream(t, h.p)
	wantEOF(t, feed)
}

// A start that took the hold's reference and then failed (here its key is refused: the same epoch under another key)
// lets the stream go: nothing is left published.
func TestAFailedStartAfterJoiningReleasesTheHold(t *testing.T) {
	epochs := &movingEpochs{epoch: epochAt(4, 4, 1), state: &counterStateStub{}}
	h := newHoldHarness(t, 121, 122)
	first := h.start(t, epochs, drainTrack(t, 1))
	release := h.hold(t, first)
	defer release()
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	feedSample(t, feed)
	waitTrackDone(t, first)
	epochs.set(epochAt(4, 9, 1), nil)
	if s, err := h.p.startSource(h.ctx, h.call, h.group, epochs, drainTrack(t, 3)); err == nil {
		_ = s.Close()
		t.Fatal("a start under the same epoch with another key joined the stream")
	}
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after the joined start failed = %d, want 1", n)
	}
	wantNoStream(t, h.p)
	release()
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("the adopted hold's release unpublished again (%d)", n)
	}
	wantEOF(t, feed)
}

// Review Focus 4: skip, then skip while the next track starts. One hold at a time, references balanced, one stream.
func TestSkipThenSkipKeepsOneHoldAndBalancedRefs(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 123, 124)
	first := h.start(t, epochs, drainTrack(t, 50))
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	release1 := h.hold(t, first)
	_ = first.Close()
	// The second skip arrives while nothing plays: it holds through the track before.
	release2 := h.hold(t, first)
	if _, refs := streamState(h.p); refs != 1 {
		t.Fatalf("references with two holds taken = %d, want the newest hold's 1", refs)
	}
	release1() // the first skip's start was cancelled: its hold is already replaced
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("a replaced hold's release unpublished the stream (%d)", n)
	}
	third := h.start(t, epochs, drainTrack(t, 3))
	release2()
	if _, refs := streamState(h.p); refs != 1 {
		t.Fatalf("references with the third track attached = %d, want 1", refs)
	}
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("after two skips the stream gave packet %d, want the third track's first", got)
	}
	_ = third.Close()
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes = %d, want 1", n)
	}
	if n := h.backend.publishCount(); n != 1 {
		t.Fatalf("publications = %d, want 1", n)
	}
	wantNoStream(t, h.p)
}

// Review Focus 3: /stop during a hold releases it: one unpublish, nothing more handed out.
func TestStopDuringAHoldUnpublishesOnce(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 125, 126)
	first := h.start(t, epochs, drainTrack(t, 50))
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	release := h.hold(t, first)
	_ = first.Close()
	release() // closePlaybackLocked
	release()
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after /stop during a hold = %d, want 1", n)
	}
	wantNoStream(t, h.p)
	wantEOF(t, feed)
}

// Review Focus 5: the call ends during a hold. The hold ends with the room, the stream is let go once, and the next
// start publishes nothing into the dead room.
func TestCallEndDuringAHoldPublishesNothingMore(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 127, 128)
	first := h.start(t, epochs, drainTrack(t, 1))
	release := h.hold(t, first)
	proceed, result := h.slowStart(t, epochs, drainTrack(t, 3))
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	feedSample(t, feed)
	waitTrackDone(t, first)
	h.backend.disconnectRoom(0) // dillad deleted the room
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes after the call ended during the hold = %d, want 1", n)
	}
	wantEOF(t, feed)
	release()
	proceed(nil)
	if _, err := result(); err == nil {
		t.Fatal("the next start published into the ended room")
	}
	if n := h.backend.publishCount(); n != 1 {
		t.Fatalf("publications = %d, want none after the call ended", n)
	}
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes = %d, want 1", n)
	}
	if _, ok := first.HoldStream(); ok {
		t.Fatal("a dead room's stream could be held")
	}
}

// Round 2 (item 1): production's Watch registers its watcher before its subscribe to dillad returns, so a hint can be
// delivered while Watch is still running, before the hold knows its stop. That hint still ends the hold, and the
// watch is stopped once Watch returns.
func TestAHintDuringTheHoldsWatchSetupEndsTheHold(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 129, 130)
	first := h.start(t, epochs, drainTrack(t, 50))
	h.waitWatch(t) // the first track's monitor
	stops := make(chan struct{}, 1)
	guards := h.p.guards()
	guards.Watch = func(_ id.ID, nudge func()) func() {
		nudge() // the hint arrived during the subscribe
		return func() { stops <- struct{}{} }
	}
	h.p.SetCallGuards(guards)
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	release := h.hold(t, first)
	defer release()
	select {
	case <-stops:
	case <-time.After(time.Second):
		t.Fatal("the hold's watch was not stopped after its hint ended the hold")
	}
	_ = first.Close()
	if n := h.backend.unpublishes(); n != 1 {
		t.Fatalf("unpublishes once the hinted hold's track closed = %d, want 1 (the hold ended)", n)
	}
	wantNoStream(t, h.p)
}

// endsWhenTold is a track whose own end the pool sees only once the test closes done: a skip can land after its queue
// ran dry but before its monitor saw it end.
type endsWhenTold struct {
	*runtime.Session
	done chan struct{}
}

func (s *endsWhenTold) Done() <-chan struct{} { return s.done }

// Round 3: a skip (Close) is a cut even when the skipped track's queue ran dry and its input closed: the feed is told
// it is cut, never left to take it for a track that played out.
func TestASkipOfATrackWhoseQueueRanDryIsACut(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 131, 132)
	first := h.start(t, epochs, &endsWhenTold{Session: drainTrack(t, 2), done: make(chan struct{})})
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	feedSample(t, feed) // its last sample: its provider drained, its EOF not read yet
	release := h.hold(t, first)
	defer release()
	_ = first.Close() // the skip
	h.start(t, epochs, drainTrack(t, 3))
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("after the skip the stream gave packet %d, want the next track's first", got)
	}
	if cut, _ := h.waitSwitch(t)["cut"].(bool); !cut {
		t.Fatal("the skip's switch did not log cut=true")
	}
}

// endedForOthers is a track whose own end its pooled monitor never sees (the first Done call, monitorPooled's, gets a
// channel that never closes) while every later caller sees it ended: production's session.Session wakes on the same
// end and closes the publisher before monitorPooled does.
type endedForOthers struct {
	*runtime.Session
	monitorDone chan struct{}
	ended       chan struct{}
	monitored   chan struct{} // closed once the monitor took its channel
	calls       atomic.Int32
}

func newEndedForOthers(s *runtime.Session) *endedForOthers {
	ended := make(chan struct{})
	close(ended)
	return &endedForOthers{Session: s, monitorDone: make(chan struct{}), ended: ended, monitored: make(chan struct{})}
}

func (s *endedForOthers) Done() <-chan struct{} {
	if s.calls.Add(1) == 1 {
		close(s.monitored)
		return s.monitorDone
	}
	return s.ended
}

// Round 4: a track that played to its end and is closed by its session wrapper (which saw the end first) is not a
// cut: the end decides, not who closes.
func TestATrackClosedAfterItsOwnEndIsNotACut(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 133, 134)
	track := newEndedForOthers(drainTrack(t, 2))
	first := h.start(t, epochs, track)
	<-track.monitored // the pooled monitor holds the channel that never closes
	feed := streamFeed(t, h.backend)
	feedSample(t, feed)
	feedSample(t, feed) // its last sample: its provider drained
	release := h.hold(t, first)
	defer release()
	_ = first.Close() // the session wrapper, woken by the end first
	h.start(t, epochs, drainTrack(t, 3))
	if got := sampleIndex(t, feedSample(t, feed)); got != 0 {
		t.Fatalf("after the end the stream gave packet %d, want the next track's first", got)
	}
	sw := h.waitSwitch(t)
	if cut, _ := sw["cut"].(bool); cut {
		t.Fatal("a track closed after its own end logged cut=true")
	}
	if n, _ := sw["old_samples"].(int64); n != 2 {
		t.Fatalf("the ended track's switch logged old_samples %v, want its 2", sw["old_samples"])
	}
}

// parkedRevalidation is a start's epochs whose second lookup, the room stage's revalidation just before the start
// takes its slot and the stream's hold, waits for the test: the start has passed every stage that checks its context.
type parkedRevalidation struct {
	*poolEpochs
	calls   atomic.Int32
	parked  chan struct{}
	proceed chan struct{}
}

func (e *parkedRevalidation) CallMediaEpoch(ctx context.Context, group id.ID) (native.CallMediaEpoch, error) {
	if e.calls.Add(1) == 2 {
		close(e.parked)
		<-e.proceed
	}
	return e.poolEpochs.CallMediaEpoch(ctx, group)
}

// Final-review fix wave (Minor 2): skip, then skip. The first skip's start is cancelled by the second after its last
// context-checking stage, and the second skip's hold is the one live by then. The cancelled start must leave that hold
// alone (never adopt it and then let go of what may be the stream's last reference), so the second skip's start
// joins the stream it kept published: one publication, no unpublish.
func TestACancelledStartLeavesTheNextSkipsHold(t *testing.T) {
	epochs := newPoolEpochs()
	h := newHoldHarness(t, 135, 136)
	first := h.start(t, epochs, drainTrack(t, 50))
	release1 := h.hold(t, first) // skip 1
	defer release1()
	_ = first.Close()

	gated := &parkedRevalidation{poolEpochs: epochs, parked: make(chan struct{}), proceed: make(chan struct{})}
	ctx1, cancel1 := context.WithCancel(h.ctx)
	defer cancel1()
	result := make(chan error, 1)
	go func() {
		s, err := h.p.startSource(ctx1, h.call, h.group, gated, drainTrack(t, 3))
		if s != nil {
			_ = s.Close()
		}
		result <- err
	}()
	select {
	case <-gated.parked:
	case <-time.After(time.Second):
		t.Fatal("skip 1's start did not reach its room revalidation")
	}
	release2 := h.hold(t, first) // skip 2: its hold replaces skip 1's
	defer release2()
	cancel1() // skip 2 cancels skip 1's start
	close(gated.proceed)
	select {
	case err := <-result:
		if err == nil {
			t.Fatal("skip 1's cancelled start succeeded")
		}
	case <-time.After(time.Second):
		t.Fatal("skip 1's cancelled start did not return")
	}
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes after the cancelled start = %d, want 0 (skip 2's hold keeps the stream)", n)
	}
	if stream, refs := streamState(h.p); stream == nil || refs != 1 {
		t.Fatalf("after the cancelled start the stream has %d references, want skip 2's hold", refs)
	}
	h.start(t, epochs, drainTrack(t, 3)) // skip 2's start
	_ = streamFeed(t, h.backend)         // one publication
	if n := h.backend.unpublishes(); n != 0 {
		t.Fatalf("unpublishes once skip 2's start joined = %d, want 0", n)
	}
}
