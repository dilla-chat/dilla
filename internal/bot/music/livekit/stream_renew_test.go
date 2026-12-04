package livekit

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"log/slog"
	"strings"
	"testing"

	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/counter"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/id"
	"github.com/dilla-chat/dilla/internal/sframe"
)

// Final fix wave A1: queued tracks share one stream and so one counter block while the epoch holds. A block that runs
// low is renewed for the same epoch from a fresh durable reservation, on the monitor tick and when a track attaches;
// the counters stay unique and move only forward. A failed renewal leaves the sender on what its block has left (fail
// closed: no plaintext, no reuse) and is logged as a warning, with numbers only.

// lowSender is a stream sender under epoch whose block has only left counters, the block before it reserved and spent:
// the durable cursor is past the sender's block, as after a long queue.
func lowSender(t *testing.T, state counter.State, group id.ID, epoch native.CallMediaEpoch, left uint64) *sframe.Sender {
	t.Helper()
	block, err := counter.Reserve(context.Background(), state, group, epoch.Epoch, uint16(epoch.OwnLeaf))
	if err != nil {
		t.Fatal(err)
	}
	sender, err := sframe.NewSenderRange(epoch.BaseKey, uint16(epoch.OwnLeaf), epoch.Epoch, block.End-left, block.End)
	if err != nil {
		t.Fatal(err)
	}
	return sender
}

func renewLogs() (context.Context, *bytes.Buffer) {
	var logs bytes.Buffer
	logger := slog.New(slog.NewJSONHandler(&logs, &slog.HandlerOptions{Level: slog.LevelDebug}))
	return music.WithPlaybackLogger(context.Background(), logger), &logs
}

func renewRows(t *testing.T, logs *bytes.Buffer, msg string) []map[string]any {
	t.Helper()
	var rows []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(logs.String()), "\n") {
		if line == "" {
			continue
		}
		var row map[string]any
		if err := json.Unmarshal([]byte(line), &row); err != nil {
			t.Fatal(err)
		}
		if row["msg"] == msg {
			rows = append(rows, row)
		}
	}
	return rows
}

func TestTheRenewMarginFitsABlock(t *testing.T) {
	// A margin at or above a block would renew on every tick and burn the counter space.
	if renewMargin == 0 || renewMargin >= counter.BlockSize/2 {
		t.Fatalf("renewMargin = %d, want well inside a block of %d", renewMargin, counter.BlockSize)
	}
}

// The monitor tick of a track whose epoch has not moved renews a block that runs low: the next frame takes the fresh
// block's first counter instead of running into ErrCounterExhausted; a block that does not run low reserves nothing.
func TestALongQueueRenewsItsBlockOnTheTick(t *testing.T) {
	group := testID(9)
	epochs := &movingEpochs{epoch: epochAt(4, 4, 1, 2), state: &counterStateStub{}}
	sender := lowSender(t, epochs, group, epochs.epoch, 5)
	spent := firstCounter(t, sender) // counter BlockSize-5
	s := streamSession(sender, group, epochs.epoch)
	ctx, logs := renewLogs()
	failures := 0
	if _, err := s.followEpoch(ctx, CallGuards{}, group, epochs, epochs.epoch, &failures); err != nil {
		t.Fatal(err)
	}
	next := firstCounter(t, sender)
	if next != counter.BlockSize || next <= spent {
		t.Fatalf("after the tick the counter is %d (before %d), want the fresh block's first, %d", next, spent, counter.BlockSize)
	}
	for i := range 10 {
		if _, err := sender.Encrypt(sframe.Opus, sframe.Mic, 0, []byte{0xfc, 1, 2}); err != nil {
			t.Fatalf("frame %d after the renewal: %v", i, err)
		}
	}
	if kid := frameKID(t, sender); kid != sframe.KID(1, 4) {
		t.Fatalf("after the renewal kid %d, want epoch 4's", kid)
	}
	rows := renewRows(t, logs, "bot music counter block renewed")
	if len(rows) != 1 || rows[0]["level"] != "INFO" || rows[0]["counters_left"] != float64(4) || rows[0]["epoch"] != float64(4) {
		t.Fatalf("renewal log rows = %v, want one INFO with counters_left 4 and epoch 4", rows)
	}
	commits := epochs.state.commits()
	if _, err := s.followEpoch(ctx, CallGuards{}, group, epochs, epochs.epoch, &failures); err != nil {
		t.Fatal(err)
	}
	if after := epochs.state.commits(); after != commits {
		t.Fatalf("a fresh block was renewed again (%d -> %d commits)", commits, after)
	}
}

// A renewal whose reservation fails leaves the sender on its block's last counters, then refuses (never reuses a
// counter, never sends plaintext), logs a warning and keeps the track: the next tick tries again.
func TestAFailedRenewalFailsClosed(t *testing.T) {
	group := testID(9)
	stub := &counterStateStub{}
	sender := lowSender(t, stub, group, epochAt(4, 4, 1, 2), 2)
	epochs := &failingEpochs{movingEpochs: &movingEpochs{epoch: epochAt(4, 4, 1, 2), state: stub}}
	s := streamSession(sender, group, epochs.epoch)
	ctx, logs := renewLogs()
	failures := 0
	if _, err := s.followEpoch(ctx, CallGuards{}, group, epochs, epochs.epoch, &failures); err != nil {
		t.Fatalf("a failed renewal stopped the track: %v", err)
	}
	for range 2 {
		if _, err := sender.Encrypt(sframe.Opus, sframe.Mic, 0, []byte{0xfc, 1, 2}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := sender.Encrypt(sframe.Opus, sframe.Mic, 0, []byte{0xfc, 1, 2}); !errors.Is(err, sframe.ErrCounterExhausted) {
		t.Fatalf("past the block = %v, want ErrCounterExhausted", err)
	}
	rows := renewRows(t, logs, "bot music counter block renewal failed")
	if len(rows) != 1 || rows[0]["level"] != "WARN" || rows[0]["counters_left"] != float64(2) {
		t.Fatalf("renewal failure rows = %v, want one WARN with counters_left 2", rows)
	}
	if strings.Contains(logs.String(), "helper unavailable") {
		t.Fatal("the renewal failure logged error text")
	}
}

// failingEpochs is movingEpochs whose reservations fail.
type failingEpochs struct{ *movingEpochs }

func (failingEpochs) StateTransaction(context.Context, id.ID, []native.StateChange) ([]uint64, error) {
	return nil, errors.New("helper unavailable")
}

// A track that attaches to a stream already under its epoch renews the stream's block when it runs low, before its
// first sample: the switch never lands on an exhausted sender.
func TestATrackAttachingToALowStreamRenewsIt(t *testing.T) {
	p, _ := newDrainPool(t)
	group := testID(9)
	epoch := epochAt(4, 4, 1, 2)
	state := &counterStateStub{}
	sender := lowSender(t, state, group, epoch, 3)
	stream := &liveStream{sender: sender, keyed: streamKey(group, epoch), refs: 2}
	ctx, logs := renewLogs()
	joined, err := p.joinStream(ctx, nil, 0, stream, group, epoch, nil, state, newPoolSource())
	if err != nil || joined != stream {
		t.Fatalf("joinStream = %v, %v", joined, err)
	}
	if next := firstCounter(t, sender); next != counter.BlockSize {
		t.Fatalf("after the attach the counter is %d, want the fresh block's first, %d", next, counter.BlockSize)
	}
	if rows := renewRows(t, logs, "bot music counter block renewed"); len(rows) != 1 {
		t.Fatalf("renewal log rows = %v, want one", rows)
	}
}
