package gateway

import (
	"context"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/id"
)

// touchingStore is the harness's store double plus the one optional method the gateway calls to
// record a device as seen: TouchDevice, which writes the device's last_seen. It keeps the last
// value and counts the writes.
type touchingStore struct {
	*harness
	mu      sync.Mutex
	touched map[id.ID]int64
	writes  map[id.ID]int
}

func (s *touchingStore) TouchDevice(_ context.Context, device id.ID, lastSeen int64) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.touched[device] = lastSeen
	if s.writes == nil {
		s.writes = map[id.ID]int{}
	}
	s.writes[device]++
	return nil
}

// seen answers the device's recorded last_seen and how many times it was written.
func (s *touchingStore) seen(device id.ID) (lastSeen int64, writes int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.touched[device], s.writes[device]
}

// stallingStore is touchingStore over a database that can stop answering. While it is stalled a
// write does not return until its context ends, and then it has not landed, which is what
// database/sql answers a statement that is still waiting for the one write connection. It counts
// every attempt, landed or not, and says on `entered` when a stalled one has reached it.
type stallingStore struct {
	*touchingStore
	gate     sync.Mutex
	stalled  bool
	attempts int
	entered  chan struct{}
}

func (s *stallingStore) TouchDevice(ctx context.Context, device id.ID, lastSeen int64) error {
	s.gate.Lock()
	s.attempts++
	stalled := s.stalled
	s.gate.Unlock()
	if stalled {
		s.entered <- struct{}{}
		<-ctx.Done()
		return ctx.Err()
	}
	return s.touchingStore.TouchDevice(ctx, device, lastSeen)
}

func (s *stallingStore) stall(on bool) {
	s.gate.Lock()
	defer s.gate.Unlock()
	s.stalled = on
}

func (s *stallingStore) tried() int {
	s.gate.Lock()
	defer s.gate.Unlock()
	return s.attempts
}

// heartbeat is one decoded client heartbeat.
func heartbeat(t *testing.T) Inbound {
	t.Helper()
	p, err := payload(uint64(1), uint64(1))
	if err != nil {
		t.Fatalf("payload: %v", err)
	}
	in, err := Decode(mustEncode(t, Frame{Op: OpHeartbeat, Payload: p}, 0), 1<<20)
	if err != nil {
		t.Fatalf("Decode: %v", err)
	}
	return in
}

// protocol/01 § Cadence removes "a device that has not connected for 90 days", and the delivery
// service's sweep reads `devices.last_seen` for it (as does invariant 10's cursor eligibility). A
// connection that reaches `ready` IS the device connecting, so ready records it: without this
// last_seen stays at the device's creation and every device looks gone 90 days after it enrolled.
func TestReadyRecordsTheDeviceAsSeen(t *testing.T) {
	h := newHarness(t)
	store := &touchingStore{harness: h, touched: map[id.ID]int64{}}
	gw := New(Options{Clock: h.clk, Generation: 1, Store: store, Auth: h})
	t.Cleanup(func() { _ = gw.Shutdown(context.Background()) })

	h.clk.Advance(91 * 24 * time.Hour)
	device := id.New()
	if _, err := gw.register(context.Background(), session(device), newRecordingSink(64, false)); err != nil {
		t.Fatalf("register: %v", err)
	}
	store.mu.Lock()
	seen, ok := store.touched[device]
	store.mu.Unlock()
	if !ok {
		t.Fatal("ready did not record the device as seen")
	}
	if want := h.clk.Now().Unix(); seen != want {
		t.Fatalf("last_seen = %d, want the connection's own time %d", seen, want)
	}
}

// A store that cannot record it (the gateway's narrow Store interface does not require the
// method) still gets a working connection: the touch is best effort, never a refusal.
func TestReadyWithoutATouchingStoreStillConnects(t *testing.T) {
	h := newHarness(t)
	if c := h.connect(t, id.New()); c == nil {
		t.Fatal("no connection")
	}
}

// `last_seen` means SEEN, not "last identified" (Task 10 fix round 2). The prune floor and the
// 90-day inactivity removal both read it, and a write at `ready` alone lets a connection that
// outlives the horizon look gone while it is reading. So a resume writes it, and a connection that
// stays up writes it again from its heartbeat, at most once in seenEvery: a heartbeat arrives
// every 30 seconds, and it must not become a database write.
func TestAConnectionThatStaysUpKeepsItsDeviceSeen(t *testing.T) {
	connect := func(t *testing.T) (*harness, *touchingStore, *conn) {
		t.Helper()
		h := newHarness(t)
		store := &touchingStore{harness: h, touched: map[id.ID]int64{}}
		h.gw.opts.Store = store
		c := h.connect(t, id.New())
		if at, writes := store.seen(c.deviceID); writes != 1 || at != h.clk.Now().Unix() {
			t.Fatalf("after ready: last_seen = %d, written %d times; want now, once", at, writes)
		}
		return h, store, c
	}

	t.Run("a_resumed_connection_refreshes_last_seen", func(t *testing.T) {
		h, store, c := connect(t)
		h.clk.Advance(30 * time.Second)
		h.gw.suspend(c)
		h.clk.Advance(30 * time.Second) // inside the resume window

		p, err := payload(h.tokenFor(c.deviceID), c.resumeToken(), h.generation, uint64(0))
		if err != nil {
			t.Fatalf("payload: %v", err)
		}
		resume, err := Decode(mustEncode(t, Frame{Op: OpResume, Payload: p}, 0), 16384)
		if err != nil {
			t.Fatalf("Decode: %v", err)
		}
		if resumed, ok := h.gw.resumeConnection(context.Background(), newRecordingSink(64, false), resume); !ok || resumed != c {
			t.Fatal("the resume was refused")
		}
		at, writes := store.seen(c.deviceID)
		if want := h.clk.Now().Unix(); at != want {
			t.Fatalf("last_seen = %d, want the resume's own time %d: a resumed device is seen", at, want)
		}
		if writes != 2 {
			t.Fatalf("last_seen was written %d times, want 2: once at ready, once at resumed", writes)
		}
	})

	t.Run("a_long_lived_connection_refreshes_last_seen_once_a_day", func(t *testing.T) {
		h, store, c := connect(t)
		h.drainReady(t, c)
		// The client beats every 30 seconds for 49 hours and the connection never closes. Each
		// acknowledgement is read off the sink so the writer never backs up.
		beat := func() {
			t.Helper()
			h.clk.Advance(30 * time.Second)
			h.gw.handle(context.Background(), c, heartbeat(t))
			if ack := h.waitFrame(t, c.deviceID); ack.Op != OpHeartbeatAck {
				t.Fatalf("a heartbeat was answered with op %d", ack.Op)
			}
		}
		connected := h.clk.Now()
		for h.clk.Now().Sub(connected) < 24*time.Hour-30*time.Second {
			beat()
		}
		if at, writes := store.seen(c.deviceID); writes != 1 || at != connected.Unix() {
			t.Fatalf("inside the first day: last_seen = %d, written %d times; "+
				"want the ready's write alone, a heartbeat is not a database write", at, writes)
		}
		beat() // the beat that lands a day after ready
		if at, writes := store.seen(c.deviceID); writes != 2 || at != h.clk.Now().Unix() {
			t.Fatalf("a day after ready: last_seen = %d, written %d times; want now, twice", at, writes)
		}
		for h.clk.Now().Sub(connected) < 49*time.Hour {
			beat()
		}
		at, writes := store.seen(c.deviceID)
		if writes != 3 {
			t.Fatalf("after 49 hours of heartbeats last_seen was written %d times, want 3: "+
				"at ready, and once for each whole day since", writes)
		}
		if want := connected.Add(48 * time.Hour).Unix(); at != want {
			t.Fatalf("last_seen = %d, want %d, the beat two days after ready", at, want)
		}
	})

	// The daily write runs on the connection's read loop, which reads no further frame until it
	// returns. SQLite has one write connection, so the UPDATE queues behind any write in flight;
	// with no deadline a database stalled for longer than the heartbeat grace costs the
	// connection its next beat and the liveness sweep closes it 4009, which is not resumable
	// (Task 10 re-review, Minor 4). So the write has a deadline of its own, on the gateway's
	// clock. And the connection's stamp moves whether or not the write lands (Minor 3): a
	// database that is down costs one attempt a day, not one a beat with a warning each.
	t.Run("the_daily_last_seen_write_has_a_deadline_and_is_tried_again_a_day_later", func(t *testing.T) {
		h := newHarness(t)
		store := &stallingStore{
			touchingStore: &touchingStore{harness: h, touched: map[id.ID]int64{}},
			entered:       make(chan struct{}, 1),
		}
		h.gw.opts.Store = store
		c := h.connect(t, id.New())
		h.drainReady(t, c)
		connected := h.clk.Now()
		beat := func() {
			t.Helper()
			h.clk.Advance(30 * time.Second)
			h.gw.handle(context.Background(), c, heartbeat(t))
			if ack := h.waitFrame(t, c.deviceID); ack.Op != OpHeartbeatAck {
				t.Fatalf("a heartbeat was answered with op %d", ack.Op)
			}
		}
		for h.clk.Now().Sub(connected) < 24*time.Hour-30*time.Second {
			beat()
		}
		if n := store.tried(); n != 1 {
			t.Fatalf("inside the first day last_seen was tried %d times, want the ready's write alone", n)
		}

		// The database stops answering, and the beat a day after ready is due its write. The
		// read loop is this goroutine: handle returns when the loop may read its next frame.
		store.stall(true)
		h.clk.Advance(30 * time.Second)
		tried := h.clk.Now()
		ctx, cancel := context.WithCancel(context.Background())
		t.Cleanup(cancel) // the connection's own context, so a loop still held ends with the test
		in := heartbeat(t)
		handled := make(chan struct{})
		go func() {
			defer close(handled)
			h.gw.handle(ctx, c, in)
		}()
		if ack := h.waitFrame(t, c.deviceID); ack.Op != OpHeartbeatAck {
			t.Fatalf("the heartbeat was answered with op %d", ack.Op)
		}
		select {
		case <-store.entered:
		case <-time.After(2 * time.Second):
			t.Fatal("the beat a day after ready did not try to record the device as seen")
		}
		// The write's deadline passes on the gateway's clock, and the loop goes on.
		h.clk.Advance(seenWriteTimeout)
		select {
		case <-handled:
		case <-time.After(2 * time.Second):
			t.Fatalf("the read loop is still held by the last_seen write %s after it began: "+
				"the write has no deadline", seenWriteTimeout)
		}
		if at, writes := store.seen(c.deviceID); writes != 1 || at != connected.Unix() {
			t.Fatalf("last_seen = %d, written %d times; want the ready's write alone, "+
				"the stalled write did not land", at, writes)
		}

		// The database answers again. The stamp moved with the attempt that failed, so no beat of
		// the day that follows tries again.
		store.stall(false)
		for h.clk.Now().Add(30*time.Second).Sub(tried) < 24*time.Hour {
			beat()
		}
		if n := store.tried(); n != 2 {
			t.Fatalf("in the day after the failed write last_seen was tried %d times in all, want 2: "+
				"at ready and the one that failed. A write that did not land is tried again a day "+
				"later, not on the next beat", n)
		}
		beat() // the first beat a day after the failed try
		if n := store.tried(); n != 3 {
			t.Fatalf("a day after the failed write last_seen was tried %d times in all, want 3", n)
		}
		if at, writes := store.seen(c.deviceID); writes != 2 || at != h.clk.Now().Unix() {
			t.Fatalf("a day after the failed write: last_seen = %d, written %d times; want now, twice", at, writes)
		}
	})
}
