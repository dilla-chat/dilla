//go:build linux

package main

import (
	"bytes"
	"context"
	"encoding/json"
	"log"
	"log/slog"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dilla-chat/dilla/internal/bot/client"
	"github.com/dilla-chat/dilla/internal/bot/music"
	"github.com/dilla-chat/dilla/internal/bot/music/session"
	"github.com/dilla-chat/dilla/internal/id"
)

// syncBuffer is a log sink safe for the starts' goroutines.
type syncBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *syncBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *syncBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

// jsonRows decodes every line of logs, failing on any line that is not slog JSON.
func jsonRows(t *testing.T, logs string) []map[string]any {
	t.Helper()
	var rows []map[string]any
	for _, line := range strings.Split(strings.TrimSpace(logs), "\n") {
		if line == "" {
			continue
		}
		var row map[string]any
		if err := json.Unmarshal([]byte(line), &row); err != nil {
			t.Fatalf("a Bot log line is not slog JSON: %q", line)
		}
		if row["level"] == nil || row["msg"] == nil {
			t.Fatalf("a Bot log line has no level or msg: %q", line)
		}
		rows = append(rows, row)
	}
	return rows
}

func callGroupJoinRows(t *testing.T, logs string) []map[string]any {
	t.Helper()
	var out []map[string]any
	for _, row := range jsonRows(t, logs) {
		if row["stage"] == "call_group_join" {
			out = append(out, row)
		}
	}
	return out
}

// Live bugs 2026-12-04 (on a live instance): the Bot's journal mixed slog JSON with Go text-log lines (everything that fell back to
// slog.Default or the log package), and a warmed start logged call_group_join twice: once as text from the warm with the
// group, once as JSON from the start with the zero group. Every Bot line is now slog JSON, and each start logs
// call_group_join once, with the call's real group id.
func TestTheBotLogsInOneFormat(t *testing.T) {
	var logs syncBuffer
	previous, output, flags := slog.Default(), log.Writer(), log.Flags()
	logger := installBotLogger(&logs)
	t.Cleanup(func() {
		slog.SetDefault(previous)
		log.SetOutput(output)
		log.SetFlags(flags)
	})

	bot := id.New()
	// The fallbacks: the log package, slog's package functions, a playback logger nobody set.
	log.Print("a stdlib line")
	slog.WarnContext(t.Context(), "a package-level slog line")
	// dillad's redactor, in the same format: ids are eight characters whatever their key or type, addresses are masked.
	logger.Info("a redacted line", "installation_id", bot.String(), "user", bot, "error", "dial tcp 192.0.2.7:443: refused")
	music.PlaybackLogger(context.Background()).Info("a playback line without a logger")

	channel, community, group := id.New(), id.New(), id.New()
	newStarter := func() session.QueueStarter {
		t.Helper()
		calls := &runtimeCalls{call: client.Call{CallID: channel, GroupID: group, LiveKitURL: "wss://media.example", Token: "secret-token"}}
		starter, err := newMusicQueueStarter(musicRuntimeDeps{Community: community, Channel: channel, Calls: calls,
			JoinCallGroup: func(context.Context) error { return nil }, YouTubePCM: liveRuntimePCM{}, Encoder: liveRuntimeEncoderStarter{},
			Publisher: &liveRuntimePublisherStarter{starts: map[id.ID]int{}}, Epochs: runtimeEpochs{}, Lifetime: time.Minute})
		if err != nil {
			t.Fatal(err)
		}
		starter.Logger = logger.With("channel_id", channel.String())
		return starter
	}
	starter, warmed := newStarter(), newStarter()
	track := music.Track{Provider: music.ProviderYouTube, CanonicalID: "abcdefghijk"}
	start := func(name string, run func() (music.Playback, error)) {
		t.Helper()
		before := len(callGroupJoinRows(t, logs.String()))
		playback, err := run()
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		_ = playback.Close()
		rows := callGroupJoinRows(t, logs.String())[before:]
		if len(rows) != 1 {
			t.Fatalf("%s: call_group_join lines = %d, want 1: %v", name, len(rows), rows)
		}
		if rows[0]["group_id"] != group.String()[:8] || rows[0]["class"] != "ok" {
			t.Fatalf("%s: call_group_join = %v, want the call's group %s", name, rows[0], group)
		}
	}
	// A member's cold play: the start prepares the call itself.
	start("cold play", func() (music.Playback, error) { return starter.StartExplicit(t.Context(), track) })
	// A member's play warmed while its track resolved: the warm joins, the start takes what it prepared.
	start("warmed play", func() (music.Playback, error) {
		warmed.WarmCall(music.WithPlaybackGroup(context.Background(), group))
		return warmed.StartExplicit(t.Context(), track)
	})
	// The next queued track plays in the room the last one played in.
	start("automatic advance", func() (music.Playback, error) { return starter.Start(t.Context(), track) })

	rows := jsonRows(t, logs.String())
	for _, msg := range []string{"a stdlib line", "a package-level slog line", "a playback line without a logger"} {
		found := false
		for _, row := range rows {
			if row["msg"] == msg {
				found = true
			}
		}
		if !found {
			t.Fatalf("%q did not reach the Bot's JSON log: %s", msg, logs.String())
		}
	}
	if out := logs.String(); !strings.Contains(out, `"msg":"a redacted line","installation_id":"`+bot.String()[:8]+`","user":"`+
		bot.String()[:8]+`","error":"dial tcp [addr]: refused"}`) {
		t.Fatalf("the Bot's log is not redacted as dillad's is: %s", out)
	}
	if strings.Contains(logs.String(), "secret-token") {
		t.Fatalf("the call token reached the log: %s", logs.String())
	}
}
