//go:build linux

package main

// Batch 4 Task 10: the voice moderation feed (kind 11) and the voice cases it seals.

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/coder/websocket"

	"github.com/dilla-chat/dilla/internal/bot/helper"
	"github.com/dilla-chat/dilla/internal/bot/native"
	"github.com/dilla-chat/dilla/internal/bot/service"
	"github.com/dilla-chat/dilla/internal/gateway"
	"github.com/dilla-chat/dilla/internal/id"
)

// voiceState is helper state holding what a VoiceCaseSink writes, any area, by key.
type voiceState struct {
	mu      sync.Mutex
	binding native.Binding
	rows    map[uint64]map[string]native.StateValue
}

func newVoiceState(community id.ID) *voiceState {
	return &voiceState{binding: native.Binding{Instance: id.New(), Community: community, Installation: id.New()}, rows: map[uint64]map[string]native.StateValue{}}
}

func (n *voiceState) Binding() native.Binding { return n.binding }

func (n *voiceState) StateGet(_ context.Context, area uint64, key []byte) (native.StateValue, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	return n.rows[area][string(key)], nil
}

func (n *voiceState) StateScan(context.Context, uint64, []byte, uint64) (native.StatePage, error) {
	return native.StatePage{}, errors.New("not scanned here")
}

func (n *voiceState) StateTransaction(_ context.Context, _ id.ID, changes []native.StateChange) ([]uint64, error) {
	n.mu.Lock()
	defer n.mu.Unlock()
	out := make([]uint64, 0, len(changes))
	for _, c := range changes {
		if n.rows[c.Area] == nil {
			n.rows[c.Area] = map[string]native.StateValue{}
		}
		old := n.rows[c.Area][string(c.Key)]
		if old.Revision != c.ExpectedRevision {
			return nil, errors.New("revision conflict")
		}
		n.rows[c.Area][string(c.Key)] = native.StateValue{Revision: old.Revision + 1, Value: c.Value, Tombstone: c.Value == nil}
		out = append(out, old.Revision+1)
	}
	return out, nil
}

// area is the keys and revisions written in one area.
func (n *voiceState) area(area uint64) map[string]uint64 {
	n.mu.Lock()
	defer n.mu.Unlock()
	out := map[string]uint64{}
	for k, v := range n.rows[area] {
		out[k] = v.Revision
	}
	return out
}

// voiceBody is a kind 11 body as dillad's feed encodes it.
func voiceBody(community, event, actor, target id.ID, action uint64, channel id.ID, to any, at uint64) []any {
	return []any{community, event, actor, target, action, channel, to, at}
}

// An older Bot meets a kind it does not know (as every Bot before this one meets kind 11): the feed refuses it,
// acknowledges it and skips it, and the event behind it applies. This Bot knows kind 11; kind 12 stands in for the
// next one.
func TestAnUnknownFeedKindIsAcknowledgedAndSkipped(t *testing.T) {
	if gateway.BotEventVoiceModeration != feedVoiceModeration {
		t.Fatal("the Bot and dillad disagree on the voice_moderation kind")
	}
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	community, event := feedID(1), feedID(2)
	h := &recordingFeed{}
	var d *fakeDillad
	d = newFakeDillad(t, func(ctx context.Context, ws *websocket.Conn, _ uint64, _ bool) {
		_ = d.sendRaw(ctx, ws, 2, botEventRaw(t, 12, []any{community, feedID(3)}))
		_ = d.sendRaw(ctx, ws, 3, botEventRaw(t, gateway.BotEventVoiceModeration,
			voiceBody(community, event, feedID(4), feedID(5), 6, feedID(6), nil, 1_800_000_000)))
		<-ctx.Done()
	})
	runFeed(ctx, botGatewayClient(t, d), community, h)
	waitFor(t, "both events acknowledged", 5*time.Second, func() bool { return d.ackedThrough() >= 3 })
	if got, want := h.appliedKeys(), []string{"voice:" + event.String()}; !slices.Equal(got, want) {
		t.Fatalf("applied %v, want only the voice event %v", got, want)
	}
}

// One voice action reaches the Bot live and again in its next snapshot (dillad replays the last 30 days): it is sealed
// as one voice case, in the voice area, under its event's key.
func TestAVoiceFeedEventBecomesOneSealedCase(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	community, installation, event := feedID(1), feedID(9), feedID(2)
	state := newVoiceState(community)
	sink, err := service.NewVoiceCaseSink(state, func() time.Time { return time.Unix(1_800_000_100, 0) })
	if err != nil {
		t.Fatal(err)
	}
	h := newInstallationFeed(installation, community, feedID(8), quietLogger(), func() {})
	h.setDeps(feedDeps{voice: sink})
	body := voiceBody(community, event, feedID(4), feedID(5), 1, id.ID{}, nil, 1_800_000_000)
	var d *fakeDillad
	d = newFakeDillad(t, func(ctx context.Context, ws *websocket.Conn, _ uint64, _ bool) {
		_ = d.sendRaw(ctx, ws, 2, botEventRaw(t, gateway.BotEventVoiceModeration, body))
		_ = d.sendRaw(ctx, ws, 0, botEventRaw(t, gateway.BotEventSnapshotBegin, []any{community}))
		_ = d.sendRaw(ctx, ws, 0, botEventRaw(t, gateway.BotEventVoiceModeration, body))
		_ = d.sendRaw(ctx, ws, 3, botEventRaw(t, gateway.BotEventSnapshotEnd, []any{community}))
		<-ctx.Done()
	})
	runFeed(ctx, botGatewayClient(t, d), community, h)
	waitFor(t, "the live event and the snapshot acknowledged", 5*time.Second, func() bool { return d.ackedThrough() >= 3 })
	cases := state.area(10)
	if len(cases) != 1 {
		t.Fatalf("one voice action live and replayed stored %d voice cases, want 1", len(cases))
	}
	for key, revision := range cases {
		if len(key) != 4+16+32 || key[:4] != "vc1-" || key[20:] != event.String() || revision != 1 {
			t.Fatalf("voice case key %q revision %d, want vc1-<inverted time><event id> written once", key, revision)
		}
	}
	if others := len(state.rows) - 1; others != 0 {
		t.Fatalf("the voice case touched %d other state areas", others)
	}
}

// refusingRecorder is a voice case store whose helper refuses every write with status.
type refusingRecorder struct {
	status uint64
	calls  atomic.Int64
}

func (r *refusingRecorder) Record(context.Context, service.VoiceCase) error {
	r.calls.Add(1)
	return fmt.Errorf("record voice case: %w", &helper.StatusError{Status: r.status})
}

// Fix round 1 (I2): a helper that refuses the voice area outright (an older dilla-bot-core answers invalid) is not a
// transient failure. Each voice event is tried once and given up (the next snapshot replays it), so the feed behind it
// is not held for a minute of retries per event.
func TestARefusedVoiceCaseIsNotRetried(t *testing.T) {
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	community, installation := feedID(1), feedID(9)
	rec := &refusingRecorder{status: 1}
	h := newInstallationFeed(installation, community, feedID(8), quietLogger(), func() {})
	h.setDeps(feedDeps{voice: rec})
	var d *fakeDillad
	d = newFakeDillad(t, func(ctx context.Context, ws *websocket.Conn, _ uint64, _ bool) {
		_ = d.sendRaw(ctx, ws, 2, botEventRaw(t, gateway.BotEventVoiceModeration,
			voiceBody(community, feedID(2), feedID(4), feedID(5), 1, id.ID{}, nil, 1_800_000_000)))
		_ = d.sendRaw(ctx, ws, 3, botEventRaw(t, gateway.BotEventVoiceModeration,
			voiceBody(community, feedID(3), feedID(4), feedID(5), 3, id.ID{}, nil, 1_800_000_001)))
		<-ctx.Done()
	})
	runFeed(ctx, botGatewayClient(t, d), community, h)
	waitFor(t, "both refused voice events acknowledged without retries", 5*time.Second, func() bool { return d.ackedThrough() >= 3 })
	if got := rec.calls.Load(); got != 2 {
		t.Fatalf("the refused helper was asked %d times for 2 events, want once each", got)
	}
}
