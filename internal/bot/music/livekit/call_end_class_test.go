package livekit

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"strings"
	"testing"
	"time"

	lkproto "github.com/livekit/protocol/livekit"

	"github.com/dilla-chat/dilla/internal/bot/music"
)

// Live bugs 2026-12-04: a server call end (the room deleted or closed) is the ordinary end of a call. The room-ended
// line names it call_ended at INFO, never the catch-all "invalid" at WARN.
func TestPoolServerCallEndLogsCallEnded(t *testing.T) {
	for _, reason := range []lkproto.DisconnectReason{lkproto.DisconnectReason_ROOM_DELETED, lkproto.DisconnectReason_ROOM_CLOSED} {
		t.Run(reason.String(), func(t *testing.T) {
			p, err := NewPool(time.Minute)
			if err != nil {
				t.Fatal(err)
			}
			defer p.Close()
			var logs bytes.Buffer
			p.connection = &poolConnection{room: reasonPoolRoom{reason: reason}}
			p.generation = 1
			p.roomCtx = music.WithPlaybackLogger(context.Background(), slog.New(slog.NewJSONHandler(&logs, nil)))
			p.markDead(1, ErrPoolDead)
			p.markDead(1, ErrPoolDead)
			var ended []map[string]any
			for _, line := range strings.Split(strings.TrimSpace(logs.String()), "\n") {
				var row map[string]any
				if err := json.Unmarshal([]byte(line), &row); err != nil {
					t.Fatalf("log line %q: %v", line, err)
				}
				if row["reason"] == "invalid" || row["class"] == "invalid" {
					t.Fatalf("a server call end logged invalid: %s", line)
				}
				if row["msg"] == "bot music room ended" {
					ended = append(ended, row)
				}
			}
			if len(ended) != 1 {
				t.Fatalf("room ended lines = %d, want 1: %s", len(ended), logs.String())
			}
			if row := ended[0]; row["reason"] != "call_ended" || row["class"] != "call_ended" || row["level"] != "INFO" {
				t.Fatalf("room ended = %v, want reason and class call_ended at INFO", row)
			}
		})
	}
}

// The connection ends and the call-group check failures each have a named class in both classifiers, never the
// catch-all "invalid"; a server call end is call_ended, and the two check failures are told apart.
func TestCallBehindAndCatchUpTerminalHaveTheirOwnClass(t *testing.T) {
	for _, tc := range []struct {
		err   error
		class string
	}{
		{ErrPoolCallEnded, "call_ended"},
		{ErrPoolDead, "pool_dead"},
		{ErrPoolIdle, "idle"},
		{ErrRoomLifetime, "lifetime"},
		{ErrCallBehind, "call_behind"},
		{ErrCallCatchUpTerminal, "call_catch_up"},
		{fmt.Errorf("%w: %w", ErrCallBehind, ErrCallCatchUpTerminal), "call_behind"},
	} {
		if got := failureClass(tc.err); got != tc.class {
			t.Errorf("failureClass(%v) = %s, want %s", tc.err, got, tc.class)
		}
		if got := music.FailureClass(tc.err); got != tc.class {
			t.Errorf("music.FailureClass(%v) = %s, want %s", tc.err, got, tc.class)
		}
	}
	// A failed room connection keeps its transport class: it is not one of the named ends.
	if got := failureClass(fmt.Errorf("%w: %w", ErrRoomConnection, fmt.Errorf("dial: tls: bad record"))); got != "tls" {
		t.Errorf("room connection class = %s, want tls", got)
	}
}
